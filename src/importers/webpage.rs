//! 网页 → Markdown：在 HTML 导入之上按网页的特点再收拾一遍。相对地址按页面地址补全，懒加载的图片换回真实地址，
//! 只留正文（导航、侧栏、页脚不要），标题等信息写进文档开头的属性区。

use std::cell::Cell;

use htmd::element_handler::{Context, Element, HandlerResult, Handlers};
use htmd::node::Node;
use url::Url;

use super::{Options, html};
use crate::tr;

pub struct Page {
    pub markdown: String,
    pub warnings: Vec<String>,
}

/// `text` 是已经解码成 UTF-8 的网页原文，`base` 是跟完重定向之后的页面地址。
pub fn convert(text: &str, base: &str, opts: &Options) -> Result<Page, String> {
    let mut page = Url::parse(base).map_err(|err| tr!("页面地址不对：{}", err))?;
    let text = absolutize(text, page.clone());
    drop_tracking(&mut page);
    let tree = html::converter(true).html_to_tree(&text).map_err(|err| tr!("HTML 解析失败：{}", err))?;
    let meta = metadata(&tree.root());
    let document = html::import_text(&text, opts, true)?;
    // htmd 把文字里的换行、制表符写成数字实体（链接文字里常见）：在行内它们就是空白
    let body = document.markdown.replace("&#10;", " ").replace("&#13;", " ").replace("&#9;", " ");
    let markdown = with_front_matter(&prepend_title(&body, meta.title.as_deref()), &meta, &page);
    Ok(Page { markdown, warnings: document.warnings })
}

/// `<meta http-equiv="refresh" content="0; url=…">` 指向的地址：有的站点用网页跳转代替 HTTP 重定向，
/// 而且常把这张标签放在 `<noscript>` 里，所以按文本找，不走 DOM。只认延时不超过 5 秒的，取延时最短的那个。
pub fn refresh_target(text: &str, base: &str) -> Option<String> {
    let page = Url::parse(base).ok()?;
    let clean = without_raw_text(text);
    let lowered = clean.to_ascii_lowercase();
    let mut best: Option<(f64, String)> = None;
    let mut at = 0;
    while let Some(offset) = lowered[at..].find("<meta") {
        let start = at + offset;
        at = start + 5;
        let Some((_, attrs)) = parse_tag(&clean[start..]) else { continue };
        let get = |name: &str| attrs.iter().find(|attr| attr.name == name).map(|attr| attr.value.trim().to_string());
        if !get("http-equiv").is_some_and(|value| value.eq_ignore_ascii_case("refresh")) {
            continue;
        }
        let Some(content) = get("content") else { continue };
        let (delay, url) = content.split_once(';').unwrap_or((content.trim(), ""));
        let Some(url) = url.trim().strip_prefix("url=").or_else(|| url.trim().strip_prefix("URL=")) else { continue };
        let delay: f64 = delay.trim().parse().unwrap_or(f64::MAX);
        if delay <= 5.0 && best.as_ref().is_none_or(|(current, _)| delay < *current) {
            best = Some((delay, url.trim().trim_matches(['"', '\'']).to_string()));
        }
    }
    let (_, url) = best?;
    page.join(&unescape(&url)).ok().map(|mut url| {
        drop_tracking(&mut url);
        url.to_string()
    })
}

/// 去掉注释和 script / style 这类原始文本元素之后的内容，只用来找标签。
fn without_raw_text(text: &str) -> String {
    let lowered = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(offset) = lowered[at..].find('<') {
        let start = at + offset;
        out.push_str(&text[at..start]);
        let rest = &lowered[start..];
        let raw = RAW_TEXT.iter().find(|tag| {
            rest.strip_prefix('<') == Some(**tag) && rest[tag.len() + 1..].starts_with(|c: char| c.is_whitespace() || c == '>')
        });
        let end = if rest.starts_with("<!--") {
            rest.find("-->").map_or(rest.len(), |at| at + 3)
        } else if let Some(tag) = raw {
            let close = format!("</{tag}");
            rest.find(&close).map_or(rest.len(), |at| at + close.len())
        } else {
            out.push('<');
            at = start + 1;
            continue;
        };
        at = start + end;
    }
    out.push_str(&text[at..]);
    out
}

/// 正文里没有一级标题时，把网页标题补在开头。
fn prepend_title(markdown: &str, title: Option<&str>) -> String {
    let Some(title) = title.filter(|_| markdown.lines().all(|line| !line.starts_with("# "))) else {
        return markdown.to_string();
    };
    let title = title.trim();
    if title.is_empty() {
        return markdown.to_string();
    }
    format!("# {title}\n\n{markdown}")
}

/// 属性区里的字符串按 JSON 的写法加引号转义（JSON 的字符串就是合法的 YAML 字符串）。
fn yaml_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn with_front_matter(markdown: &str, meta: &Metadata, base: &Url) -> String {
    let mut out = String::from("---\n");
    if let Some(title) = &meta.title {
        out.push_str("title: ");
        out.push_str(&yaml_string(title));
        out.push('\n');
    }
    out.push_str("source: ");
    out.push_str(&yaml_string(base.as_str()));
    out.push('\n');
    for (key, value) in [("author", &meta.author), ("published", &meta.published), ("description", &meta.description)] {
        if let Some(value) = value {
            out.push_str(key);
            out.push_str(": ");
            out.push_str(&yaml_string(value));
            out.push('\n');
        }
    }
    out.push_str("---\n\n");
    out.push_str(markdown);
    out
}

#[derive(Default)]
struct Metadata {
    title: Option<String>,
    description: Option<String>,
    author: Option<String>,
    published: Option<String>,
}

/// `<title>`、`og:title`、`description`、作者、发布时间。`og:title` 是文章自己的标题，`<title>` 常带着"｜ 网站名"的后缀。
fn metadata(root: &Node) -> Metadata {
    let (mut meta, mut og_title, mut document_title) = (Metadata::default(), None, None);
    visit(root, |node| {
        let Some(tag) = node.tag_name() else { return };
        if tag == "title" {
            if document_title.is_none() {
                document_title = Some(inner_text(node)).filter(|text| !text.trim().is_empty()).map(|text| text.trim().to_string());
            }
            return;
        }
        if tag != "meta" {
            return;
        }
        let key = node.attr("property").or_else(|| node.attr("name")).map(|value| value.trim().to_ascii_lowercase());
        let content = node.attr("content").map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
        if let (Some(key), Some(content)) = (key, content) {
            let slot = match key.as_str() {
                "og:title" if og_title.is_none() => &mut og_title,
                "og:description" | "description" if meta.description.is_none() => &mut meta.description,
                "author" | "article:author" if meta.author.is_none() => &mut meta.author,
                "article:published_time" | "publishdate" | "publish_date" | "pubdate" | "date" if meta.published.is_none() => &mut meta.published,
                _ => return,
            };
            *slot = Some(content);
        }
    });
    meta.title = og_title.or(document_title);
    meta
}

/// 元素里所有文字节点接起来（`<title>` 这样的元素自己不是文字节点）。
fn inner_text(node: &Node<'_>) -> String {
    let mut out = String::new();
    visit(node, |node| {
        if let Some(text) = node.text() {
            out.push_str(&text);
        }
    });
    out
}

/// 子树里的每个节点都过一遍 `visit`（借用 htmd 的子树遍历，自己迭代子节点拿不到同样长的生命周期）。
fn visit(root: &Node<'_>, mut visit: impl FnMut(&Node<'_>)) {
    let _ = root.find(|node| {
        visit(node);
        false
    });
}

// ---- 正文在哪：给候选容器打分，文字多、链接少的那个就是 ----

/// 明显是围着正文的零件：导航、分享、评论、推荐、页脚。class / id 里有这些词的容器整个不要。
const JUNK: &[&str] = &[
    "nav", "navbar", "navigation", "menu", "sidebar", "comment", "comments", "footer", "banner", "related", "share", "shares",
    "sharing", "social", "widget", "widgets", "promo", "breadcrumb", "breadcrumbs", "pagination", "pager", "subscribe",
    "tooltip", "popup", "modal", "search", "login", "signup", "advert", "advertisement", "ads", "sponsor",
];
/// 这些词也说明容器多半不是正文，但单独出现时不够肯定，只用来否决正文候选。
const AMBIGUOUS: &[&str] = &["header", "meta", "author", "bio"];
/// 候选容器的 class / id 里常见的词（按单词匹配）。
const LIKELY: &[&str] = &["article", "content", "entry", "post", "hentry", "story", "blog", "markdown", "documentation"];
/// 这些词要整个单词对上才算（`main` 不该被 `maintain` 这样的词碰上）。
const EXACT: &[&str] = &["main", "page", "document", "docs", "text"];
/// 正文至少要有这么多字；整个页面文字很少时不折腾，按原样全部保留。
const MIN_TEXT: usize = 120;

#[derive(Clone, Copy, Default)]
struct Stats {
    text: usize,
    link: usize,
}

impl Stats {
    fn of(node: &Node) -> Self {
        let mut stats = Self::default();
        measure(node, false, &mut stats);
        stats
    }

    /// 链接文字占全部文字的比例。
    fn link_ratio(self) -> f64 {
        self.link as f64 / self.text.max(1) as f64
    }
}

/// 数一数容器里有多少字（不算空白），其中多少在链接里。脚本、样式里的文字不算。
fn measure(node: &Node, mut in_link: bool, out: &mut Stats) {
    if let Some(tag) = node.tag_name() {
        if matches!(tag, "script" | "style" | "noscript" | "template") {
            return;
        }
        in_link |= tag == "a";
    }
    if let Some(text) = node.text() {
        let count = text.chars().filter(|c| !c.is_whitespace()).count();
        out.text += count;
        if in_link {
            out.link += count;
        }
        return;
    }
    let children = node.children();
    for child in &children {
        measure(&child, in_link, out);
    }
}

/// class / id 里的单词：`post-share`、`postShare`、`post_share` 都拆成 post、share。
fn words(node: &Node) -> Vec<String> {
    let names = format!(
        "{} {}",
        node.attr("id").map(|value| value.to_string()).unwrap_or_default(),
        node.attr("class").map(|value| value.to_string()).unwrap_or_default()
    );
    let (mut words, mut current, mut previous) = (Vec::new(), String::new(), ' ');
    for c in names.chars() {
        let boundary = !c.is_ascii_alphanumeric() || (previous.is_ascii_lowercase() && c.is_ascii_uppercase());
        if boundary {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current).to_ascii_lowercase());
            }
        } else {
            current.push(c);
        }
        previous = c;
    }
    if !current.is_empty() {
        words.push(current.to_ascii_lowercase());
    }
    words
}

/// 导航、分享、评论、推荐这类容器整个不要（只看 class / id 里的单词）。
pub(super) fn junk(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let words = words(&element.node);
    let is_comments = words.iter().any(|word| matches!(word.as_str(), "comment" | "comments"));
    let junk = words.iter().any(|word| JUNK.contains(&word.as_str()) || word.starts_with("nav") || word.starts_with("breadcrumb"));
    // 论坛帖子里评论就是正文：这一页的评论区占了文字的大半时留着（见 main_content）
    if junk && !(is_comments && KEEP_COMMENTS.with(Cell::get)) {
        return Some(String::new().into());
    }
    handlers.fallback(element)
}

thread_local! {
    /// 这一页的评论区占了文字的大半（论坛帖子），评论不当零件丢。
    static KEEP_COMMENTS: Cell<bool> = const { Cell::new(false) };
}

/// 最大的那块评论容器里有多少字。
fn largest_comments(root: &Node<'_>) -> usize {
    let mut largest = 0;
    visit(root, |node| {
        let is_block = node.tag_name().is_some_and(|tag| matches!(tag, "div" | "section" | "table" | "ul" | "ol"));
        if is_block && words(node).iter().any(|word| matches!(word.as_str(), "comment" | "comments")) {
            largest = largest.max(Stats::of(node).text);
        }
    });
    largest
}

/// 候选容器的得分；不是候选，或者太小，返回 None。
fn score(node: &Node, body: &Stats) -> Option<f64> {
    let tag = node.tag_name()?;
    let words = words(node);
    let unlikely = words.iter().any(|word| JUNK.contains(&word.as_str()) || AMBIGUOUS.contains(&word.as_str()));
    let likely = words.iter().any(|word| EXACT.contains(&word.as_str()) || LIKELY.iter().any(|good| word.contains(good)));
    if unlikely || !(matches!(tag, "article" | "main") || (matches!(tag, "div" | "section") && likely)) {
        return None;
    }
    let stats = Stats::of(node);
    // 占不到页面文字的十分之一就不是正文（评论多的页面上正文占比也不止这些）
    if stats.text < MIN_TEXT || stats.text * 10 < body.text {
        return None;
    }
    Some(stats.text as f64 * (1.0 - stats.link_ratio()).powi(2))
}

/// 子树里得分最高的候选。
fn pick<'a>(root: &Node<'a>, body: &Stats) -> Option<Node<'a>> {
    let mut best = f64::NEG_INFINITY;
    visit(root, |node| {
        if let Some(value) = score(node, body) {
            best = best.max(value);
        }
    });
    root.find(|node| score(node, body).is_some_and(|value| value == best))
}

/// `<body>`：找到像正文的容器就只转它；找不到按默认规则转整个页面。
pub(super) fn main_content(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let body = Stats::of(&element.node);
    let pick = pick(&element.node, &body);
    // 论坛帖子里评论就是正文：选中的容器（没选中就按整个页面）有一半以上的字在评论里时，评论不当零件丢
    let scope = pick.as_ref().map_or(body.text, |node| Stats::of(node).text);
    KEEP_COMMENTS.with(|flag| flag.set(largest_comments(&element.node) * 2 >= scope));
    match pick {
        Some(node) => handlers.handle(&node, Context::BLOCK),
        None => handlers.fallback(element),
    }
}

/// `<header>`：里面没有标题、文字三成以上是链接的，是网站的页头（标志、菜单），不要；文章自己的头部照常转。
pub(super) fn site_header(handlers: &dyn Handlers, element: &Element) -> Option<HandlerResult> {
    let is_heading = |tag: &str| matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
    let has_heading = element.node.find(|node| node.tag_name().is_some_and(is_heading)).is_some();
    let stats = Stats::of(&element.node);
    if !has_heading && stats.link_ratio() > 0.3 {
        return Some(String::new().into());
    }
    handlers.fallback(element)
}

// ---- 补全相对地址 ----

/// 真实地址放在这些属性里的图片是懒加载的。
const LAZY: &[&str] = &["data-src", "data-original", "data-lazy-src", "data-url", "data-echo", "data-lazyload"];
/// 这些属性里的地址按页面地址补全。
const LINKED: &[&str] = &["href", "src", "data-src", "data-original", "data-lazy-src", "data-url", "data-echo", "data-lazyload"];
/// 里面的文字不是标签的元素：原样抄过去。
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "xmp", "iframe"];
/// 统计来源的参数，存下来的链接里用不着。
const TRACKING: &[&str] = &["fbclid", "gclid", "spm", "yclid"];

/// 把 `href` / `src` 里的相对地址按页面地址补全，顺手去掉统计参数；懒加载的图片把 `src` 换成真实地址。
/// 只动真正的标签，脚本、样式、注释里的文字不碰。页面指定了 `<base href>` 就以它为准。
fn absolutize(text: &str, page: Url) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut base = page;
    let mut at = 0;
    while let Some(offset) = text[at..].find('<') {
        let start = at + offset;
        out.push_str(&text[at..start]);
        let rest = &text[start..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(rest.len(), |at| at + 3);
            out.push_str(&rest[..end]);
            at = start + end;
            continue;
        }
        let name_at = |from: usize| -> Option<String> {
            let name: String = bytes[start + from..].iter().take_while(|b| b.is_ascii_alphanumeric()).map(|b| b.to_ascii_lowercase() as char).collect();
            (!name.is_empty()).then_some(name)
        };
        let (name, opening) = match (name_at(1), name_at(2)) {
            (Some(name), _) => (Some(name), true),
            (None, Some(name)) if rest.starts_with("</") => (Some(name), false),
            _ => (None, true),
        };
        if let Some(name) = name.as_deref().filter(|name| RAW_TEXT.contains(name)) {
            if opening && !rest.starts_with("</") {
                let close = format!("</{name}");
                let end = rest.to_ascii_lowercase().find(&close).map_or(rest.len(), |at| at + close.len());
                out.push_str(&rest[..end]);
                at = start + end;
                continue;
            }
        }
        let Some(tag) = name else {
            out.push('<');
            at = start + 1;
            continue;
        };
        let Some((tag_end, attrs)) = parse_tag(rest) else {
            out.push('<');
            at = start + 1;
            continue;
        };
        if !opening {
            out.push_str(&rest[..tag_end]);
            at = start + tag_end;
            continue;
        }
        let mut attrs = attrs;
        if tag == "base" {
            if let Some(href) = attrs.iter().find(|attr| attr.name == "href") {
                if let Ok(href) = Url::parse(&href.value) {
                    base = href;
                }
            }
        }
        for attr in attrs.iter_mut() {
            if !LINKED.contains(&attr.name.as_str()) || attr.value.is_empty() || attr.value.starts_with("data:") {
                continue;
            }
            if let Ok(mut joined) = base.join(&unescape(&attr.value)) {
                drop_tracking(&mut joined);
                attr.value = joined.to_string();
                attr.escaped = true;
            }
        }
        if tag == "img" && attrs.iter().any(|attr| attr.name == "src" && (attr.value.is_empty() || attr.value.starts_with("data:"))) {
            let lazy = LAZY.iter().find_map(|name| attrs.iter().find(|attr| attr.name == *name).map(|attr| attr.value.clone()));
            if let Some(lazy) = lazy {
                if let Some(src) = attrs.iter_mut().find(|attr| attr.name == "src") {
                    src.value = lazy;
                }
            }
        }
        out.push_str(&rest[..1 + tag.len()]);
        for attr in &attrs {
            out.push(' ');
            out.push_str(&attr.name);
            if attr.has_value {
                // 补全过的地址是还原过实体的，写回时重新转义；别的属性原样抄
                let value = if attr.escaped { attr.value.replace('&', "&amp;").replace('"', "&quot;") } else { attr.value.replace('"', "&quot;") };
                out.push_str("=\"");
                out.push_str(&value);
                out.push('"');
            }
        }
        out.push_str(&rest[tag_end.saturating_sub(1)..tag_end]);
        at = start + tag_end;
    }
    out.push_str(&text[at..]);
    out
}

/// 去掉地址里统计来源用的参数（`utm_*` 等）。
fn drop_tracking(url: &mut Url) {
    if url.query().is_none() {
        return;
    }
    let kept: Vec<(String, String)> =
        url.query_pairs().filter(|(key, _)| !(key.starts_with("utm_") || TRACKING.contains(&key.as_ref()))).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        let mut query = String::new();
        for (key, value) in kept {
            if !query.is_empty() {
                query.push('&');
            }
            query.push_str(&key);
            query.push('=');
            query.push_str(&value);
        }
        url.set_query(Some(&query));
    }
}

struct Attr {
    name: String,
    value: String,
    has_value: bool,
    /// 值是补全过的地址（还原过实体）。
    escaped: bool,
}

/// 属性值里常见的实体：`&amp;`、`&lt;`、`&gt;`、`&quot;`、`&#39;`、`&#xNN;`、`&#NN;`。
fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        let (before, tail) = rest.split_at(at);
        out.push_str(before);
        let entity_end = tail[1..].find(';').filter(|end| *end <= 10).map(|end| end + 2);
        let Some(end) = entity_end else {
            out.push('&');
            rest = &tail[1..];
            break;
        };
        let (entity, after) = tail.split_at(end);
        let decoded = match entity {
            "&amp;" => Some('&'),
            "&lt;" => Some('<'),
            "&gt;" => Some('>'),
            "&quot;" => Some('"'),
            "&#39;" | "&apos;" => Some('\''),
            "&nbsp;" => Some(' '),
            _ => entity.strip_prefix("&#").and_then(|number| number.strip_suffix(';')).and_then(|number| {
                number.strip_prefix('x').or_else(|| number.strip_prefix('X')).map(|hex| u32::from_str_radix(hex, 16).ok()).unwrap_or_else(|| number.parse().ok())
            }).and_then(char::from_u32),
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(entity),
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 一个标签 `<name a="b" c=d>`：返回标签在原文里的结束位置（`>` 之后）和各个属性（名字转成小写）。
/// 括号没配上返回 None。
fn parse_tag(rest: &str) -> Option<(usize, Vec<Attr>)> {
    let bytes = rest.as_bytes();
    let len = rest.len();
    let mut at = 1;
    while at < len && !bytes[at].is_ascii_whitespace() && !matches!(bytes[at], b'>' | b'/') {
        at += 1;
    }
    let mut attrs = Vec::new();
    loop {
        while at < len && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= len {
            return None;
        }
        if bytes[at] == b'>' {
            return Some((at + 1, attrs));
        }
        if bytes[at] == b'/' {
            at += 1;
            continue;
        }
        let start = at;
        while at < len && !bytes[at].is_ascii_whitespace() && !matches!(bytes[at], b'=' | b'>' | b'/') {
            at += 1;
        }
        let name = rest[start..at].to_ascii_lowercase();
        while at < len && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let mut attr = Attr { name, value: String::new(), has_value: false, escaped: false };
        if at < len && bytes[at] == b'=' {
            attr.has_value = true;
            at += 1;
            while at < len && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if at >= len {
                return None;
            }
            if bytes[at] == b'"' || bytes[at] == b'\'' {
                let quote = bytes[at];
                at += 1;
                let start = at;
                while at < len && bytes[at] != quote {
                    at += 1;
                }
                if at >= len {
                    return None;
                }
                attr.value = rest[start..at].to_string();
                at += 1;
            } else {
                let start = at;
                while at < len && !bytes[at].is_ascii_whitespace() && bytes[at] != b'>' {
                    at += 1;
                }
                attr.value = rest[start..at].to_string();
            }
        }
        attrs.push(attr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert_html(html: &str) -> String {
        let opts = Options { base_dir: None, attachments_dir: "attachments" };
        convert(html, "https://example.com/posts/1.html?utm_source=x&id=7", &opts).unwrap().markdown
    }

    #[test]
    fn relative_links_and_lazy_images_become_absolute() {
        let html = "<!DOCTYPE html><html><head><title>文章</title></head><body>\
            <a href=\"../other.html?utm_medium=a\">别的</a> <img src=\"data:image/gif;base64,R0lGOD\" data-src=\"/img/a.png\" alt=\"图\">\
            <img src=\"pic.jpg\" srcset=\"pic.jpg 2x\" title='说\"好\"'> <a href=\"mailto:a@b.c\">信</a> <a href=\"javascript:void(0)\">点</a>\
            <script>\"<a href='x'>\"</script><p>href=\"raw\" 留着 &lt;img src=\"d.png\"&gt;</p><!-- <img src=\"c.png\"> --></BODY></html>";
        let markdown = convert_html(html);
        assert!(markdown.contains("[别的](https://example.com/other.html)"), "{markdown}");
        assert!(markdown.contains("![图](https://example.com/img/a.png)"), "{markdown}");
        assert!(markdown.contains("(https://example.com/posts/pic.jpg"), "{markdown}");
        assert!(markdown.contains("(mailto:a@b.c)") && markdown.contains("(javascript:void\\(0\\))"), "{markdown}");
        assert!(markdown.contains("href=\"raw\" 留着"), "{markdown}");
        assert!(!markdown.contains("c.png"), "{markdown}");
    }

    #[test]
    fn base_href_wins_over_the_page_address() {
        let html = "<head><base href=\"https://cdn.example.org/dir/\"></head><body><a href=\"a.html\">A</a><img src=\"b.png\"></body>";
        let markdown = convert_html(html);
        assert!(markdown.contains("(https://cdn.example.org/dir/a.html)") && markdown.contains("(https://cdn.example.org/dir/b.png)"), "{markdown}");
        assert!(markdown.contains("source: \"https://example.com/posts/1.html?id=7\""), "{markdown}");
    }

    #[test]
    fn front_matter_and_title() {
        let html = "<head><title>标题｜网站</title><meta property=\"og:title\" content=\"文章: 标题\"><meta name=\"description\" content=\"摘要\"><meta name=\"author\" content=\"张三\"><meta property=\"article:published_time\" content=\"2026-12-20T08:00:00+08:00\"></head><body><p>正文</p></body>";
        let markdown = convert_html(html);
        assert!(
            markdown.starts_with(
                "---\ntitle: \"文章: 标题\"\nsource: \"https://example.com/posts/1.html?id=7\"\nauthor: \"张三\"\n\
                 published: \"2026-12-20T08:00:00+08:00\"\ndescription: \"摘要\"\n---\n\n# 文章: 标题\n\n正文"
            ),
            "{markdown}"
        );
        // 已经有一级标题就不再补；没有标题也没有属性
        let markdown = convert_html("<head><title>不补</title></head><body><h1>自己的标题</h1><p>文</p></body>");
        assert!(markdown.ends_with("---\n\n# 自己的标题\n\n文"), "{markdown}");
        let markdown = convert_html("<body><p>没有标题的页面</p></body>");
        assert!(markdown.starts_with("---\nsource: "), "{markdown}");
    }

    #[test]
    fn main_content_wins_and_boilerplate_drops() {
        let filler = "这是一段足够长的正文".repeat(20);
        let html = format!(
            "<head><title>页</title></head><body>\
            <header><a href=\"/\">首页</a> <a href=\"/blog\">博客</a> <a href=\"/about\">关于</a></header>\
            <nav><a href=\"/a\">甲</a><a href=\"/b\">乙</a></nav>\
            <div id=\"main\" class=\"wrap\"><aside>侧栏</aside>\
              <div class=\"post-content\"><h1>真标题</h1><p>{filler}</p><p>结尾一句</p></div>\
              <div class=\"post-nav\"><a href=\"/prev\">上一篇</a><a href=\"/next\">下一篇</a></div>\
              <div class=\"postShare\"><a href=\"/tw\">分享</a></div><section class=\"comments\"><p>沙发</p></section>\
            </div><footer>版权所有</footer></body>"
        );
        let markdown = convert_html(&html);
        assert!(markdown.contains("结尾一句"), "{markdown}");
        for noise in ["首页", "侧栏", "上一篇", "版权所有", "分享", "沙发"] {
            assert!(!markdown.contains(noise), "{noise} 留下了：{markdown}");
        }
        // 文章自己的头部（带标题）要留着
        let html = format!(
            "<body><article><header><h1>带头的文章</h1><time>2026-12-20</time></header><p>{filler}</p></article></body>"
        );
        let markdown = convert_html(&html);
        assert!(markdown.contains("# 带头的文章") && markdown.contains("2026-12-20"), "{markdown}");
    }

    #[test]
    fn short_pages_are_kept_whole() {
        let html = "<body><header><a href=\"/\">首页</a> <a href=\"/x\">菜单项</a></header><p>很短的页面</p><footer>页脚</footer></body>";
        let markdown = convert_html(html);
        assert!(markdown.ends_with("---\n\n很短的页面"), "{markdown}");
    }

    #[test]
    fn tags_are_parsed_and_rebuilt() {
        let (_, attrs) = parse_tag("<a href=\"x.html\" class='b c' data-n=1 hidden>").unwrap();
        assert_eq!(attrs.iter().map(|attr| attr.name.as_str()).collect::<Vec<_>>(), ["href", "class", "data-n", "hidden"]);
        assert_eq!((attrs[0].value.as_str(), attrs[1].value.as_str(), attrs[3].has_value), ("x.html", "b c", false));
        assert_eq!(parse_tag("<br/>").unwrap().1.len(), 0);
        assert_eq!(parse_tag("<img src=a.png>").unwrap().0, "<img src=a.png>".len());
        assert!(parse_tag("<a href=\"没闭合>").is_none());
        assert!(parse_tag("<a").is_none());
    }

    #[test]
    fn entities_in_urls_are_decoded_and_meta_refresh_is_followed() {
        let html = "<body><a href=\"/search?a=1&amp;b=2&copy=3\">查</a><img src=\"/x.png?w=1&amp;h=2\"></body>";
        let markdown = convert_html(html);
        assert!(markdown.contains("(https://example.com/search?a=1\\&b=2\\&copy=3)") && markdown.contains("(https://example.com/x.png?w=1\\&h=2)"), "{markdown}");
        assert_eq!(unescape("a&amp;b&#65;&#x42;&nope;&copy;"), "a&bAB&nope;&copy;");
        assert_eq!(refresh_target("<head><meta http-equiv=\"refresh\" content=\"0; URL='/next/page.html\"></head><body>跳转</body>", "https://a.b/old.html").as_deref(), Some("https://a.b/next/page.html"));
        assert_eq!(refresh_target("<meta http-equiv=\"refresh\" content=\"30\">", "https://a.b/"), None);
        // 放在 noscript 里、实体写法不一的也算
        let nested = "<noscript><META http-equiv='refresh' content='0; url=\"https://a.b/x/?a=1&amp;b=2#top\"'></noscript><script>var s = '<meta http-equiv=refresh content=\"0;url=/bad\">';</script>";
        assert_eq!(refresh_target(nested, "https://a.b/").as_deref(), Some("https://a.b/x/?a=1&b=2#top"));
        let titled = convert_html("<head><title> 只有标题 </title></head><body><p>正文</p></body>");
        assert!(titled.contains("title: \"只有标题\"") && titled.ends_with("---\n\n# 只有标题\n\n正文"), "{titled}");
    }

    #[test]
    fn forum_threads_keep_their_comments() {
        // 论坛帖子：评论就是正文（占了页面文字的大半），不能当零件丢
        let comments = (1..=12).map(|i| format!("<div class=\"comment\"><p>第 {i} 楼：这个说法不太对，实际用下来瓶颈在网络而不是 CPU，附上我的测量数据。</p></div>")).collect::<String>();
        // 表格结构要写全：单元格外面的内容会被 HTML 解析器挪到表格前面去
        let html = format!(
            "<head><title>某个标题</title></head><body><span class=\"pagetop\"><a href=\"/new\">new</a> | <a href=\"/ask\">ask</a></span>\
            <h1>某个标题</h1><table class=\"comment-tree\"><tr><td>{comments}</td></tr></table><footer>Guidelines | FAQ</footer></body>"
        );
        let markdown = convert_html(&html);
        assert!(markdown.contains("第 12 楼") && markdown.contains("第 1 楼"), "{markdown}");
        // 博客文章后面的评论区只占一小部分：照旧丢掉
        let filler = "这是文章正文，讲一件事情的来龙去脉。".repeat(20);
        let blog = format!("<body><article><p>{filler}</p></article><section class=\"comments\"><p>沙发</p></section></body>");
        assert!(!convert_html(&blog).contains("沙发"));
    }

    #[test]
    fn whitespace_entities_in_link_text_become_spaces() {
        let markdown = convert_html("<body><p>看<a href=\"/next\">上一页\n\n下一页</a></p></body>");
        assert!(markdown.ends_with("---\n\n看[上一页 下一页](https://example.com/next)"), "{markdown}");
        assert!(!markdown.contains("&#10;"), "{markdown}");
    }

    #[test]
    fn tracking_parameters_are_dropped() {
        let html = "<body><p>文</p><a href=\"https://a.b/p?utm_source=x&b=1&fbclid=zz\">链接</a></body>";
        let markdown = convert_html(html);
        assert!(markdown.contains("(https://a.b/p?b=1)"), "{markdown}");
    }
}
