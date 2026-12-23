//! 导出：以 Markdown 的解析事件为唯一输入，分别生成 HTML、PDF、Word。三种格式各自排版，
//! 不追求与屏幕一致；公式在 HTML 里是 MathML，在 PDF 里沿用屏幕上的排版，在 Word 里是原生公式。

#[cfg(feature = "office")]
mod docx;
mod html;
mod omml;
#[cfg(feature = "pdf-io")]
mod pdf;
#[cfg(feature = "pdf-io")]
mod tdoc;

use std::ops::Range;
use std::path::{Path, PathBuf};

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

use crate::image::ImageKind;
use crate::tr;

#[cfg(feature = "pdf-io")]
#[cfg(feature = "pdf-io")]
pub(crate) use tdoc::MathSite;

/// 导出时要知道的环境：图片按它解析，标题与配色取自当前文档。
pub struct Options<'a> {
    /// 文档所在目录：相对路径的图片从这里找。
    pub base_dir: Option<&'a Path>,
    /// 附件目录（相对文档目录），文档目录里找不到图片时再按顺序找。
    pub attachments: &'a [String],
    /// 文档标题，一般是文件名。
    pub title: &'a str,
    /// 当前是不是深色主题（HTML 的默认配色）。
    pub dark: bool,
    /// 导出文件所在目录：HTML 里的本地图片改写成相对它的路径，HTML 挪走也不断图。
    pub out_dir: Option<&'a Path>,
    /// 应用当前的正文字体族名，PDF 导出优先用它。
    pub body_font: &'a str,
}

/// 导出成单个自包含的 HTML 文件。
pub fn html(source: &str, opts: &Options) -> String {
    html::render(source, opts)
}

/// 导出成 PDF（A4，页码在页脚居中）。失败时返回给用户看的原因。
/// lite 构建没有 PDF 导出：桩返回给用户看的原因，调用方（菜单/命令行/MCP）不用各自门控。
#[cfg(feature = "pdf-io")]
pub fn pdf(source: &str, opts: &Options) -> Result<Vec<u8>, String> {
    pdf::render(source, opts)
}

#[cfg(not(feature = "pdf-io"))]
pub fn pdf(_source: &str, _opts: &Options) -> Result<Vec<u8>, String> {
    Err(tr!("lite 构建不含 PDF 导出").to_string())
}

/// 导出成 Word 文档（.docx）。
#[cfg(feature = "office")]
pub fn docx(source: &str, opts: &Options) -> Result<Vec<u8>, String> {
    docx::render(source, opts)
}

/// lite 构建没有 Word 导入导出：桩同上。
#[cfg(not(feature = "office"))]
pub fn docx(_source: &str, _opts: &Options) -> Result<Vec<u8>, String> {
    Err(tr!("lite 构建不含 Word 导入导出").to_string())
}

/// 一条公式（不带 `$`）的 Word 原生写法（`m:oMath`，独立成块的包在 `m:oMathPara` 里）。
/// "复制为 Word 公式"、MCP 的公式工具和导入 Word 的测试用；转不了的公式返回 None。
pub fn omml(latex: &str, display: bool) -> Option<String> {
    omml::omml(latex, display)
}

/// 一条公式（不带 `$`）的 MathML。MCP 的公式工具用；转不了返回 None。
pub fn mathml(latex: &str, display: bool) -> Option<String> {
    crate::math::mathml(latex, display)
}

/// Markdown 里的图片地址对应的来源。
pub(crate) enum Image {
    Local(PathBuf),
    Remote(String),
    Missing,
}

pub(crate) fn resolve_image(url: &str, opts: &Options) -> Image {
    match ImageKind::classify(url, opts.base_dir, opts.attachments) {
        ImageKind::Local { path, .. } => Image::Local(path),
        ImageKind::Remote => Image::Remote(url.to_string()),
        ImageKind::Missing => Image::Missing,
    }
}

/// 一张要嵌进导出文件的位图。
pub(crate) struct Picture {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// 文件扩展名（png / jpg / gif）。
    pub extension: &'static str,
}

/// 读出一张本地图片。PNG / JPEG / GIF 原样嵌入，其它位图格式转成 PNG，SVG 光栅化。
pub(crate) fn load_image(path: &Path) -> Result<Picture, String> {
    let read = |err: std::io::Error| tr!("读取 {} 失败：{}", path.display(), err);
    if crate::image::is_svg(path) {
        let svg = std::fs::read_to_string(path).map_err(read)?;
        return rasterize_svg(&svg, 1600.0);
    }
    let bytes = std::fs::read(path).map_err(read)?;
    let format = image::guess_format(&bytes).map_err(|_| tr!("{} 不是能识别的图片", path.display()))?;
    let keep = |extension: &'static str| -> Result<Picture, String> {
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .map_err(|err| tr!("{} 解码失败：{}", path.display(), err))?;
        let (width, height) = reader.into_dimensions().map_err(|err| tr!("{} 解码失败：{}", path.display(), err))?;
        Ok(Picture { bytes: bytes.clone(), width, height, extension })
    };
    match format {
        image::ImageFormat::Png => keep("png"),
        image::ImageFormat::Jpeg => keep("jpg"),
        image::ImageFormat::Gif => keep("gif"),
        _ => {
            let image = image::load_from_memory(&bytes).map_err(|err| tr!("{} 解码失败：{}", path.display(), err))?;
            let (width, height) = (image.width(), image.height());
            Ok(Picture { bytes: encode_png(&image.to_rgba8())?, width, height, extension: "png" })
        }
    }
}

/// 把一段 mermaid 源码渲染成 PNG（与屏幕上同一套渲染）。
#[cfg(all(feature = "mermaid", feature = "office"))]
pub(crate) fn mermaid_png(source: &str) -> Result<Picture, String> {
    let bitmap = crate::mermaid::render_to_bitmap(source, 1600.0, 6000.0)?;
    let size = bitmap.size(0);
    let (width, height) = (size.width.0.max(0) as u32, size.height.0.max(0) as u32);
    let data = bitmap.as_bytes(0).ok_or(tr!("mermaid 图没有像素数据"))?;
    let rgba = image::RgbaImage::from_raw(width, height, data.to_vec()).ok_or(tr!("mermaid 图尺寸与像素数不符"))?;
    Ok(Picture { bytes: encode_png(&rgba)?, width, height, extension: "png" })
}

fn rasterize_svg(svg: &str, max_width: f32) -> Result<Picture, String> {
    let mut options = usvg::Options::default();
    options.fontdb = std::sync::Arc::new(crate::math::system_fontdb());
    let tree = usvg::Tree::from_str(svg, &options).map_err(|err| tr!("SVG 解析失败：{}", err))?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w > 0.0 && h > 0.0) {
        return Err(tr!("SVG 没有有效尺寸").into());
    }
    let scale = (max_width / w).clamp(0.05, 2.0);
    let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or(tr!("位图创建失败"))?;
    resvg::render(&tree, usvg::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia 给的是预乘 alpha 的像素，存成 PNG 要还原成直通的 alpha
    let mut pixels = pixmap.take();
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u32::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = if alpha == 0 { 0 } else { ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8 };
        }
    }
    let rgba = image::RgbaImage::from_raw(pw, ph, pixels).ok_or(tr!("位图尺寸与像素数不符"))?;
    Ok(Picture { bytes: encode_png(&rgba)?, width: pw, height: ph, extension: "png" })
}

fn encode_png(rgba: &image::RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    rgba.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|err| tr!("PNG 编码失败：{}", err))?;
    Ok(out)
}

/// 解析事件放进向量，转换器按下标来回走（脚注要先收集，容器要递归）。
pub(crate) struct Events<'a> {
    items: Vec<Event<'static>>,
    /// 各事件在源码里的区间（与 items 下标一一对应）。
    spans: Vec<Range<usize>>,
    at: usize,
    /// 最近一次取走的事件的源码区间。
    last_span: Range<usize>,
    source: &'a str,
}

impl<'a> Events<'a> {
    pub(crate) fn new(source: &'a str) -> Self {
        let mut items = Vec::new();
        let mut spans = Vec::new();
        for (event, span) in Parser::new_ext(source, crate::markdown::parser_options()).into_offset_iter() {
            items.push(event.into_static());
            spans.push(span);
        }
        Self { items, spans, at: 0, last_span: 0..0, source }
    }

    /// 最近一次 [`Self::next`] 取走的事件在源码里的区间。
    pub(crate) fn last_span(&self) -> Range<usize> {
        self.last_span.clone()
    }

    #[cfg(test)]
    pub(crate) fn peek(&self) -> Option<&Event<'static>> {
        self.items.get(self.at)
    }

    pub(crate) fn next(&mut self) -> Option<Event<'static>> {
        let event = self.items.get(self.at).cloned();
        if let Some(event) = &event {
            self.last_span = self.spans.get(self.at).cloned().unwrap_or(0..0);
            self.at += 1;
            // 与屏幕同一套货币守卫：闭合 `$` 之后紧跟数字的"公式"按文字输出（`$5-$10` 是价格区间）
            if let Event::InlineMath(text) = event
                && crate::markdown::currency_math_at(self.source, self.last_span.end)
            {
                let original = self.source.get(self.last_span.clone()).map(str::to_string).unwrap_or_else(|| text.to_string());
                return Some(Event::Text(original.into()));
            }
        }
        event
    }

    /// 一直取到与 `end` 配对的结束事件为止，取出的内容交给 `visit`。同类容器会嵌套，配对按开始 / 结束
    /// 的层数算；结束位置先定下来，`visit` 里再往下消费也不会把配对搞乱。
    pub(crate) fn until(&mut self, end: TagEnd, mut visit: impl FnMut(&mut Self, Event<'static>)) {
        let stop = self.matching(end);
        while self.at < stop {
            if let Some(event) = self.next() {
                visit(self, event);
            }
        }
        self.at = stop + 1;
    }

    /// 从当前位置往后，第一对配对的 `end` 的下标；找不到返回事件总数。
    fn matching(&self, end: TagEnd) -> usize {
        let mut depth = 0usize;
        for (at, event) in self.items[self.at..].iter().enumerate() {
            match event {
                Event::End(found) if *found == end => {
                    if depth == 0 {
                        return self.at + at;
                    }
                    depth -= 1;
                }
                Event::Start(tag) if tag.to_end() == end => depth += 1,
                _ => {}
            }
        }
        self.items.len()
    }

    /// 往后看到与 `end` 配对的结束事件为止（不动游标）：中间有没有满足条件的事件。
    pub(crate) fn any_until(&self, end: TagEnd, pred: impl Fn(&Event<'static>) -> bool) -> bool {
        let mut depth = 0usize;
        for event in &self.items[self.at..] {
            match event {
                Event::End(found) if *found == end => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                Event::Start(tag) if tag.to_end() == end => depth += 1,
                event if pred(event) => return true,
                _ => {}
            }
        }
        false
    }

    /// 往后看到与 `end` 配对的结束事件为止（不动游标）：这段里是不是只有一张图，图的外面没有别的内容。
    pub(crate) fn only_image_until(&self, end: TagEnd) -> bool {
        let (mut depth, mut images, mut in_image, mut other) = (0usize, 0usize, false, false);
        for event in &self.items[self.at..] {
            match event {
                Event::Start(tag) if tag.to_end() == end => depth += 1,
                Event::End(found) if *found == end => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                Event::Start(Tag::Image { .. }) if !in_image => {
                    in_image = true;
                    images += 1;
                }
                Event::End(TagEnd::Image) if in_image => in_image = false,
                Event::Text(text) if in_image || text.trim().is_empty() => {}
                _ => other = true,
            }
        }
        images == 1 && !other
    }

    /// 往后看到与 `end` 配对的结束事件为止（不动游标），把其中的文字、代码、公式拼成一段纯文本。
    pub(crate) fn text_until(&self, end: TagEnd) -> String {
        let mut depth = 0usize;
        let mut text = String::new();
        for event in &self.items[self.at..] {
            match event {
                Event::End(found) if *found == end => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                Event::Start(tag) if tag.to_end() == end => depth += 1,
                Event::Text(part) | Event::Code(part) | Event::InlineMath(part) | Event::DisplayMath(part) => {
                    text.push_str(part)
                }
                Event::SoftBreak | Event::HardBreak => text.push(' '),
                _ => {}
            }
        }
        text
    }
}

/// HTML 文本与属性值里的转义。
pub(crate) fn escape_html(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// 从 `from` 目录看 `target` 文件的相对路径；两者一个相对一个绝对时算不出来，返回 None。
pub(crate) fn relative_path(from: &Path, target: &Path) -> Option<String> {
    if from.is_absolute() != target.is_absolute() {
        return None;
    }
    let mut base = from.components();
    let mut rest = target.components();
    let mut common = 0;
    loop {
        match (base.clone().next(), rest.clone().next()) {
            (Some(a), Some(b)) if a == b => {
                base.next();
                rest.next();
                common += 1;
            }
            _ => break,
        }
    }
    let ups = from.components().count() - common;
    let mut parts: Vec<String> = Vec::new();
    parts.extend(std::iter::repeat_n("..".to_string(), ups));
    parts.extend(rest.map(|c| c.as_os_str().to_string_lossy().into_owned()));
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// 本地文件存在的地址 → `file://` 链接；相对路径按文档目录算，文件不存在返回 None。
pub(crate) fn local_file_url(url: &str, base_dir: Option<&Path>) -> Option<String> {
    let decoded = crate::image::percent_decode(url);
    let path = Path::new(&decoded);
    let path = if path.is_absolute() { path.to_path_buf() } else { base_dir?.join(path) };
    path.is_file().then(|| file_url(&path))
}

fn file_url(path: &Path) -> String {
    let mut out = String::from("file:///");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// 标题文字 → 页内锚点：小写，空白换成连字符，去掉标点（与常见 Markdown 工具的规则一致）。
pub(crate) fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || c == '-' || c == '_' {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    if out.is_empty() {
        out.push_str("heading");
    }
    out.trim_end_matches('-').to_string()
}

/// 按出现顺序给每个标题一个页内锚点，重名的依次加 -1、-2。
pub(crate) fn heading_anchors(source: &str) -> Vec<String> {
    let mut anchors: Vec<String> = Vec::new();
    let mut events = Events::new(source);
    while let Some(event) = events.next() {
        if let Event::Start(Tag::Heading { level, .. }) = event {
            let base = slug(&events.text_until(TagEnd::Heading(level)));
            let mut anchor = base.clone();
            let mut n = 1;
            while anchors.contains(&anchor) {
                anchor = format!("{base}-{n}");
                n += 1;
            }
            anchors.push(anchor);
            events.until(TagEnd::Heading(level), |_, _| {});
        }
    }
    anchors
}

/// 行内 HTML 标签归成的类。导出 PDF / Word 时没法把 HTML 原样放进去：常见的几个标签照它的意思排，
/// 注释丢掉，其余的当文字显示源码（屏幕上也是这样）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineTag {
    Break,
    Open(Style),
    Close(Style),
    Comment,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Bold,
    Italic,
    Strike,
    Underline,
    Code,
    Sub,
    Sup,
}

pub(crate) fn inline_tag(html: &str) -> InlineTag {
    let after = html.trim().strip_prefix('<').unwrap_or("").trim_start();
    if after.starts_with('!') || after.starts_with('?') {
        return InlineTag::Comment;
    }
    let closing = after.starts_with('/');
    let name: String = after.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphabetic() || *c == '-').collect();
    let style = match name.to_lowercase().as_str() {
        "br" => return InlineTag::Break,
        "b" | "strong" => Style::Bold,
        "i" | "em" => Style::Italic,
        "s" | "strike" | "del" => Style::Strike,
        "u" => Style::Underline,
        "code" | "kbd" | "tt" | "samp" => Style::Code,
        "sub" => Style::Sub,
        "sup" => Style::Sup,
        _ => return InlineTag::Other,
    };
    if closing { InlineTag::Close(style) } else { InlineTag::Open(style) }
}

/// 标签里一个属性的值：`<img src="a.png" width='50%'>`。
pub(crate) fn attribute<'a>(mut html: &'a str, name: &str) -> Option<&'a str> {
    loop {
        let at = html.find(name)?;
        let preceded_by_space = html[..at].ends_with(|c: char| c.is_whitespace());
        let rest = &html[at + name.len()..];
        html = rest;
        let mut value = rest.trim_start();
        if !preceded_by_space || !value.starts_with('=') {
            continue;
        }
        value = value[1..].trim_start();
        if let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') {
            let end = value[1..].find(quote)? + 1;
            return Some(&value[1..end]);
        }
        let end = value.find(|c: char| c.is_whitespace() || c == '>').unwrap_or(value.len());
        return Some(&value[..end]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_kind(url: &str, base: Option<&Path>, attachments: &[String]) -> &'static str {
        match resolve_image(url, &Options {
            base_dir: base,
            attachments,
            title: "",
            dark: false,
            out_dir: None,
            body_font: "",
        }) {
            Image::Local(_) => "local",
            Image::Remote(_) => "remote",
            Image::Missing => "missing",
        }
    }

    #[test]
    fn currency_math_exports_as_text() {
        let opts = Options { base_dir: None, attachments: &[], title: "", dark: false, out_dir: None, body_font: "" };
        let page = html("区间 $5-$10 元。\n", &opts);
        assert!(page.contains("$5-$10"), "{page}");
        assert!(!page.contains("MathML"), "货币不该变成公式：{page}");
        // 真公式照常输出 MathML
        let page = html("设 $x=1$。\n", &opts);
        assert!(page.contains("<math"), "{page}");
    }

    #[test]
    fn resolves_local_remote_and_missing_images() {
        let dir = std::env::temp_dir().join(format!("typemark-export-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("attachments")).unwrap();
        std::fs::write(dir.join("attachments/a.png"), [0u8; 8]).unwrap();
        let atts = vec!["attachments".to_string()];
        let base = dir.as_path();
        assert_eq!(image_kind("https://example.com/x.png", Some(base), &atts), "remote");
        assert_eq!(image_kind("attachments/a.png", Some(base), &atts), "local");
        assert_eq!(image_kind("a.png", Some(base), &atts), "local");
        assert_eq!(image_kind("nope.png", Some(base), &atts), "missing");
        assert_eq!(image_kind("attachments/a.png", None, &atts), "missing");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn relative_paths_point_from_the_export_folder() {
        let from = Path::new("/home/me/docs/notes");
        assert_eq!(relative_path(from, Path::new("/home/me/docs/attachments/a.png")).as_deref(), Some("../attachments/a.png"));
        assert_eq!(relative_path(from, Path::new("/home/me/docs/notes/a.png")).as_deref(), Some("a.png"));
        assert_eq!(relative_path(from, Path::new("/opt/x.png")).as_deref(), Some("../../../../opt/x.png"));
        assert_eq!(relative_path(Path::new("a/b"), Path::new("c/d.png")).as_deref(), Some("../../c/d.png"));
        assert_eq!(relative_path(Path::new(""), Path::new("c/d.png")).as_deref(), Some("c/d.png"));
        assert_eq!(relative_path(from, Path::new("relative.png")), None);
    }

    #[test]
    fn cursor_pairs_nested_containers() {
        let mut events = Events::new("- a\n- b\n  - c\n\ntext");
        assert!(matches!(events.next(), Some(Event::Start(pulldown_cmark::Tag::List(None)))));
        let mut seen = 0;
        events.until(TagEnd::List(false), |events, event| {
            seen += 1;
            if let Event::Start(pulldown_cmark::Tag::List(_)) = event {
                let mut inner = 0;
                events.until(TagEnd::List(false), |_, _| inner += 1);
                assert_eq!(inner, 3, "嵌套列表：一个列表项加它的文字");
            }
        });
        assert_eq!(seen, 7, "外层：两个列表项、嵌套列表的开始、两段文字");
        assert!(matches!(events.peek(), Some(Event::Start(pulldown_cmark::Tag::Paragraph))), "游标停在列表之后");
    }

    #[test]
    fn html_special_characters_are_escaped() {
        let mut out = String::new();
        escape_html("a & b <c> \"d\"", &mut out);
        assert_eq!(out, "a &amp; b &lt;c&gt; &quot;d&quot;");
    }
}
