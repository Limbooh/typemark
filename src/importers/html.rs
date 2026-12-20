//! HTML → Markdown，交给 htmd。转之前认准编码，转之后把内嵌的 base64 图片解出来存成附件。
//! 网页（`typemark url`）走同一个转换器，只是多几条规则：只留正文，页头、侧栏、页脚不要（见 webpage.rs）。

use std::fmt::Write as _;

use htmd::element_handler::{Context, ContextKind, Element, HandlerResult, Handlers};
use htmd::node::Node;
use htmd::options::{BulletListMarker, HrStyle, Options as ConvertOptions};

use super::{Document, Options, finish, store_image};
use crate::tr;

pub(crate) fn import(bytes: &[u8], opts: &Options) -> Result<Document, String> {
    import_text(&decode(bytes), opts, false)
}

/// `text` 是 UTF-8 的 HTML 原文；`web` 为 true 时按网页处理。
pub(super) fn import_text(text: &str, opts: &Options, web: bool) -> Result<Document, String> {
    let converter = converter(web);
    let markdown = converter.convert(text).map_err(|err| tr!("HTML 转换失败：{}", err))?;
    let (markdown, warnings) = detach_images(&markdown, opts);
    finish(tidy(&markdown), warnings, "HTML")
}

/// 转换器：两种输入共用一套规则，网页再多几条。
pub(super) fn converter(web: bool) -> htmd::HtmlToMarkdown {
    let mut options = ConvertOptions::default();
    options.bullet_list_marker = BulletListMarker::Dash;
    options.hr_style = HrStyle::Dashes;
    options.ul_bullet_spacing = 1;
    options.ol_number_spacing = 1;
    options.pad_table_cells = false;
    let mut builder = htmd::HtmlToMarkdown::builder()
        .options(options)
        .skip_tags(vec!["head", "nav", "noscript", "template", "iframe", "canvas", "svg", "object", "embed", "script", "style"])
        .add_handler(vec!["sub", "sup", "u"], wrapped)
        .add_handler(vec!["kbd"], |handlers: &dyn Handlers, element: &Element| {
            let content = handlers.walk_children_content(element.node, inline(element));
            Some(if content.trim().is_empty() { content } else { format!("`{}`", content.trim()) }.into())
        })
        .add_handler(vec!["del", "s", "strike"], struck)
        .add_handler(vec!["input"], checkbox)
        .add_handler(vec!["math"], math)
        .add_handler(vec!["pre"], front_matter)
        .add_handler(vec!["a"], anchor)
        .add_handler(vec!["ol"], note_list);
    if web {
        builder = builder
            .skip_tags(vec!["aside", "footer", "form", "select", "button", "dialog"])
            .add_handler(vec!["body"], super::webpage::main_content)
            .add_handler(vec!["header"], super::webpage::site_header)
            .add_handler(vec!["div", "section", "ul", "ol", "dl", "table"], super::webpage::junk);
    }
    builder.build()
}

fn inline(element: &Element) -> Context {
    Context { kind: ContextKind::Inline, ..element.context }
}

fn classes(node: &Node) -> Vec<String> {
    node.attr("class").map(|class| class.split_whitespace().map(str::to_string).collect()).unwrap_or_default()
}

/// htmd 不认的行内标签（上下标、下划线）：里面的内容照常转，外面把标签原样包回去。
/// `<sup class="footnote-ref">` 只是脚注引用的外壳，不要。
fn wrapped(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let content = handlers.walk_children_content(element.node, inline(element));
    if element.tag == "sup" && classes(&element.node).iter().any(|name| name == "footnote-ref") {
        return Some(content.into());
    }
    Some(if content.trim().is_empty() { content } else { format!("<{}>{content}</{}>", element.tag, element.tag) }.into())
}

fn struck(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let content = handlers.walk_children_content(element.node, inline(element));
    let content = content.trim();
    Some(if content.is_empty() { String::new() } else { format!("~~{content}~~") }.into())
}

/// `<input type="checkbox">`：勾选框画成字符，之后换成任务列表的标记。
fn checkbox(_: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let is_checkbox = element.node.attr("type").is_some_and(|value| &*value == "checkbox");
    is_checkbox.then(|| if element.node.attr("checked").is_some() { "☑ " } else { "☐ " }.to_string()).map(HandlerResult::from)
}

/// `<math>`：带着 LaTeX 原文（`<annotation encoding="application/x-tex">`，KaTeX、MathJax、pandoc 和本应用
/// 导出的 HTML 都带）就取原文；没带的原样交给 htmd。
fn math(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let annotation = element
        .node
        .find(|node| node.tag_name() == Some("annotation") && node.attr("encoding").is_some_and(|value| &*value == "application/x-tex"))?;
    let Some(child) = annotation.first_child() else { return handlers.fallback(element) };
    let Some(text) = child.text() else { return handlers.fallback(element) };
    let tex = text.trim().to_string();
    drop(text);
    Some(if element.node.attr("display").is_some_and(|value| &*value == "block") { format!("\n\n$$\n{tex}\n$$\n\n") } else { format!("${tex}$") }.into())
}

/// 本应用导出的 HTML 把文档开头的属性信息放在 `<pre class="frontmatter">` 里：还原成 Markdown 的写法。
/// 别的 `<pre>` 交给 htmd。
fn front_matter(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    if !classes(&element.node).iter().any(|name| name == "frontmatter") {
        return handlers.fallback(element);
    }
    let text = plain_text(&element.node);
    let body = text.trim().trim_end_matches("---").trim_end();
    Some(format!("\n\n---\n{body}\n---\n\n").into())
}

/// 元素里所有文字节点接起来（不转义）。
fn plain_text(node: &Node) -> String {
    let mut out = node.text().map(|text| text.to_string()).unwrap_or_default();
    for child in node.children().iter() {
        out.push_str(&plain_text(&child));
    }
    out
}

/// 脚注引用 `<a class="footnote-ref" href="#fn-1">` → `[^1]`，脚注后面的回链去掉；其余的链接交给 htmd。
fn anchor(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let role = element.node.attr("role").map(|value| value.to_string());
    let class = classes(&element.node);
    let inside_ref = element.node.parent().is_some_and(|parent| classes(&parent).iter().any(|name| name == "footnote-ref"));
    if class.iter().any(|name| name == "footnote-backref") || role.as_deref() == Some("doc-backlink") {
        return Some(String::new().into());
    }
    let is_ref = inside_ref || role.as_deref() == Some("doc-noteref") || class.iter().any(|name| name == "footnote-ref");
    if is_ref {
        let href = element.node.attr("href").map(|value| value.to_string()).unwrap_or_default();
        if let Some(number) = note_number(&href) {
            return Some(format!("[^{number}]").into());
        }
    }
    handlers.fallback(element)
}

/// 脚注的编号：`#fn-1`、`#fn1`、`#fn:1` 里的 `1`。
fn note_number(target: &str) -> Option<&str> {
    let id = target.strip_prefix('#').unwrap_or(target);
    let rest = ["fn-", "fn:", "fn"].iter().find_map(|prefix| id.strip_prefix(prefix))?;
    (!rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())).then_some(rest)
}

/// 脚注清单 `<section class="footnotes"><ol><li id="fn-1">…` → `[^1]: …`；别的有序列表交给 htmd。
fn note_list(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let in_notes = element.node.parent().is_some_and(|parent| classes(&parent).iter().any(|name| name == "footnotes"))
        || classes(&element.node).iter().any(|name| name == "footnotes");
    let children = element.node.children();
    let items: Vec<Node> = children.iter().filter(|child| child.tag_name() == Some("li")).collect();
    let first_is_note = items.first().and_then(|item| item.attr("id").map(|id| id.to_string())).is_some_and(|id| note_number(&id).is_some());
    if !in_notes && !first_is_note {
        return handlers.fallback(element);
    }
    let mut out = String::new();
    for item in &items {
        let Some(number) = item.attr("id").map(|id| id.to_string()).and_then(|id| note_number(&id).map(str::to_string)) else { continue };
        let content = handlers.handle(item, Context::BLOCK).map(|result| result.content).unwrap_or_default();
        let _ = write!(out, "\n[^{number}]: {}\n", content.trim().replace('\n', "\n    "));
    }
    (!out.trim().is_empty()).then_some(out.into())
}

/// 列表项开头的勾选框换成任务列表的标记。
fn task(line: &str) -> String {
    let start = line.len() - line.trim_start().len();
    let rest = &line[start..];
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let marker = ["- ", "* "].iter().find_map(|marker| rest.strip_prefix(marker).map(|_| marker.len())).or_else(|| {
        (digits > 0).then(|| rest[digits..].strip_prefix(". ")).flatten().map(|_| digits + 2)
    });
    let Some(after) = marker else { return line.to_string() };
    let Some(mark) = [("[x] ", "☑ "), ("[ ] ", "☐ ")].iter().find_map(|(mark, checkbox)| rest[after..].strip_prefix(checkbox).map(|_| *mark)) else {
        return line.to_string();
    };
    format!("{}{mark}{}", &line[..start + after], &line[start + after + "☑ ".len()..])
}

/// 认出 HTML 的编码，转成 UTF-8：先看 BOM，再看 `<meta charset>`，都没有就按 UTF-8 读，读不了按 Windows-1252。
pub(super) fn decode(bytes: &[u8]) -> String {
    let body = |size: usize| -> &[u8] { &bytes[size.min(bytes.len())..] };
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(body(3)).into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return encoding_rs::UTF_16LE.decode(body(2)).0.into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return encoding_rs::UTF_16BE.decode(body(2)).0.into_owned();
    }
    // 编码声明都在文件开头；不是 UTF-8 的文件里这一段多半是纯 ASCII，按字节找也找得到
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let declared = ["charset=", "charset=\"", "charset='"]
        .iter()
        .filter_map(|marker| head.split(marker).nth(1))
        .map(|rest| rest.trim_start_matches(['"', '\'']))
        .filter_map(|rest| rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next())
        .find(|name| !name.is_empty())
        .and_then(|name| encoding_rs::Encoding::for_label(name.as_bytes()));
    match (std::str::from_utf8(bytes).is_ok(), declared) {
        (false, Some(encoding)) => encoding.decode_without_bom_handling(bytes).0.into_owned(),
        (false, None) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned(),
        (true, _) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `data:` 图片解出来存成附件，Markdown 里换成附件路径。存不了的照原样留着，提醒一句。
fn detach_images(markdown: &str, opts: &Options) -> (String, Vec<String>) {
    const MARKER: &str = "](data:image/";
    let (mut out, mut warnings) = (String::with_capacity(markdown.len()), Vec::new());
    let mut rest = markdown;
    let mut failed = 0usize;
    while let Some(at) = rest.find(MARKER) {
        let start = at + 2;
        let after = &rest[start..];
        let Some(end) = after.find(')') else { break };
        let (url, tail) = after.split_at(end);
        out.push_str(&rest[..start]);
        let stored = decode_data_url(url).and_then(|(extension, bytes)| store_image(opts, &bytes, extension));
        match stored {
            Some(path) => out.push_str(&path),
            None => {
                out.push_str(url);
                failed += 1;
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    if failed > 0 {
        warnings.push(tr!("有 {} 张内嵌图片没存成附件（没有打开文档、附件目录写不进去，或者格式认不出来），在 Markdown 里还是原来的一长串编码", failed));
    }
    (out, warnings)
}

/// `data:image/png;base64,…` → 扩展名、字节。
fn decode_data_url(url: &str) -> Option<(&'static str, Vec<u8>)> {
    let (media, payload) = url.strip_prefix("data:")?.split_once(',')?;
    let mut parts = media.split(';');
    let extension = match parts.next()?.strip_prefix("image/")? {
        "png" => "png",
        "jpeg" | "jpg" => "jpg",
        "gif" => "gif",
        "webp" => "webp",
        "bmp" => "bmp",
        "svg+xml" => "svg",
        _ => return None,
    };
    let bytes = if parts.any(|part| part == "base64") { base64(payload)? } else { unpercent(payload) };
    (!bytes.is_empty()).then_some((extension, bytes))
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.chars() {
        if c == '=' || c.is_whitespace() {
            continue;
        }
        let value = match c {
            'A'..='Z' => u32::from(c) - u32::from('A'),
            'a'..='z' => u32::from(c) - u32::from('a') + 26,
            '0'..='9' => u32::from(c) - u32::from('0') + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Some(out)
}

fn unpercent(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or(""), 16) {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

/// 连着的空行压成一个，开头结尾的空行去掉，分隔线统一写成 `---`。
fn tidy(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut blank = false;
    for line in markdown.lines() {
        if line.trim().is_empty() {
            if !out.is_empty() {
                blank = true;
            }
            continue;
        }
        if blank {
            out.push('\n');
            blank = false;
        }
        let line = match line.trim() {
            "- - -" | "* * *" | "_ _ _" => "---",
            _ => &task(line.trim_end()),
        };
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn options(dir: Option<&Path>) -> Options<'_> {
        Options { base_dir: dir, attachments_dir: "attachments" }
    }

    fn tiny_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(4, 3, image::Rgba([120, 40, 200, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let mut buffer = 0u32;
            for (at, byte) in chunk.iter().enumerate() {
                buffer |= u32::from(*byte) << (16 - 8 * at);
            }
            for at in 0..4 {
                if at <= chunk.len() {
                    out.push(ALPHABET[(buffer >> (18 - 6 * at)) as usize & 63] as char);
                }
            }
        }
        out
    }

    fn percent(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("%{byte:02X}")).collect()
    }

    #[test]
    fn common_elements_become_markdown() {
        let html = "<!DOCTYPE html><html><head><title>忽略</title><style>p{}</style><nav>导航</nav></head><body>\
            <h1>标题</h1><p>段落 <b>粗体</b>、<i>斜体</i>、<code>代码</code>、<a href=\"https://a.b\">链接</a>。</p>\
            <ul><li>项一</li><li>项二</li></ul><ol start=\"3\"><li>三</li></ol>\
            <pre><code class=\"language-rust\">fn main() {}\n</code></pre>\
            <table><tr><th>左</th><th>右</th></tr><tr><td>1</td><td>2</td></tr></table>\
            <blockquote><p>引用</p></blockquote><hr><script>alert(1)</script><p>a &lt; b &amp; c</p></body></html>";
        let markdown = import(html.as_bytes(), &options(None)).unwrap().markdown;
        assert!(markdown.starts_with("# 标题\n"), "{markdown}");
        assert!(markdown.contains("**粗体**、*斜体*、`代码`、[链接](https://a.b)。"), "{markdown}");
        assert!(markdown.contains("\n- 项一\n- 项二\n"), "{markdown}");
        assert!(markdown.contains("```rust\nfn main() {}\n```"), "{markdown}");
        assert!(markdown.contains("| 左 |") && markdown.contains("| 1 |"), "{markdown}");
        assert!(markdown.contains("> 引用") && markdown.contains("\n---\n"), "{markdown}");
        assert!(!markdown.contains("alert") && !markdown.contains("导航") && !markdown.contains("忽略") && !markdown.contains("p{}"), "{markdown}");
        assert!(markdown.contains("a < b") && markdown.contains("& c"), "{markdown}");
        assert!(!markdown.ends_with('\n'), "{markdown:?}");
    }

    #[test]
    fn the_declared_charset_is_honoured() {
        let (encoded, _, _) = encoding_rs::GBK.encode("标题段落");
        let mut bytes = b"<html><head><meta charset=\"gbk\"></head><body><p>".to_vec();
        bytes.extend_from_slice(&encoded);
        bytes.extend(b"</p></body></html>");
        assert_eq!(import(&bytes, &options(None)).unwrap().markdown, "标题段落");
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "<p>utf16 文本</p>".encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        assert_eq!(import(&bytes, &options(None)).unwrap().markdown, "utf16 文本");
        assert_eq!(import(b"<p>caf\xe9</p>", &options(None)).unwrap().markdown, "café");
        assert!(import(b"<html><head><meta charset=\"utf-8\"></head><body></body></html>", &options(None)).is_err());
    }

    #[test]
    fn embedded_images_are_saved_as_attachments() {
        let dir = std::env::temp_dir().join(format!("typemark-import-html-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = tiny_png();
        let html = format!(
            "<p><img src=\"data:image/png;base64,{}\" alt=\"图\"> 和 <img src=\"data:image/png;name=a%20b,{}\" alt=\"原始\"> 与 <img src=\"data:image/tiff;base64,AAAA\"></p>",
            base64_encode(&png),
            percent(&png)
        );
        let document = import(html.as_bytes(), &options(Some(&dir))).unwrap();
        let saved: Vec<_> = std::fs::read_dir(dir.join("attachments")).unwrap().map(|entry| entry.unwrap().path()).collect();
        assert_eq!(saved.len(), 2, "{:?}", saved);
        assert!(saved.iter().all(|path| std::fs::read(path).unwrap() == png));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(document.markdown.contains("![图](attachments/image-") && document.markdown.contains("![原始](attachments/image-"), "{}", document.markdown);
        assert_eq!(document.warnings.len(), 1, "{:?}", document.warnings);
        assert!(document.markdown.contains("data:image/tiff"), "{}", document.markdown);
        // 没有文档目录：图片没地方放，原文照留，提醒一句
        let document = import(html.as_bytes(), &options(None)).unwrap();
        assert!(document.markdown.contains("](data:image/png;base64,") && document.warnings.len() == 1, "{:?}", document.warnings);
    }

    #[test]
    fn sub_sup_strike_tasks_math_and_footnotes_survive() {
        let html = "<p>H<sub>2</sub>O、x<sup>2</sup>、<del>删除</del>、<u>下划线</u>、<kbd>Ctrl</kbd></p>\
            <ul><li><input type=\"checkbox\" disabled checked> 已完成</li><li><input type=\"checkbox\" disabled> 没做</li></ul>\
            <p>行内 <math display=\"inline\"><semantics><msup><mi>e</mi><mi>i</mi></msup><annotation encoding=\"application/x-tex\">e^i</annotation></semantics></math></p>\
            <p><math display=\"block\"><semantics><mi>x</mi><annotation encoding=\"application/x-tex\">x = 1</annotation></semantics></math></p>\
            <p>引用<sup class=\"footnote-ref\"><a href=\"#fn-1\" role=\"doc-noteref\">1</a></sup>，pandoc 写法<a href=\"#fn2\" class=\"footnote-ref\" role=\"doc-noteref\"><sup>2</sup></a>。</p>\
            <section class=\"footnotes\"><ol><li id=\"fn-1\"><p>脚注 <strong>内容</strong>。<a href=\"#fnref-1\" class=\"footnote-backref\">↩</a></p></li><li id=\"fn2\"><p>第二条。</p></li></ol></section>";
        let markdown = import(html.as_bytes(), &options(None)).unwrap().markdown;
        assert!(markdown.contains("H<sub>2</sub>O、x<sup>2</sup>、~~删除~~、<u>下划线</u>、`Ctrl`"), "{markdown}");
        assert!(markdown.contains("\n- [x] 已完成\n- [ ] 没做\n"), "{markdown}");
        assert!(markdown.contains("行内 $e^i$") && markdown.contains("\n$$\nx = 1\n$$\n"), "{markdown}");
        assert!(markdown.contains("引用[^1]，pandoc 写法[^2]。"), "{markdown}");
        assert!(markdown.ends_with("[^1]: 脚注 **内容**。\n\n[^2]: 第二条。"), "{markdown}");
        assert_eq!(task("  - ☐ 缩进的"), "  - [ ] 缩进的");
        assert_eq!(task("1. ☑ 有序的"), "1. [x] 有序的");
        assert_eq!(task("- 普通项"), "- 普通项");
    }

    #[test]
    fn base64_and_percent_coding_read_back() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("aGVs\nbG8").unwrap(), b"hello");
        assert_eq!(base64("-_8=").unwrap(), vec![0xFB, 0xFF]);
        assert!(base64("a*").is_none());
        assert_eq!(unpercent("a%20b%2Fc"), b"a b/c");
        assert_eq!(unpercent("100%"), b"100%");
        assert_eq!(tidy("\n\na\n\n\n\nb  \n\n"), "a\n\nb");
    }
}
