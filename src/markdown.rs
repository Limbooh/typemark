//! Markdown 解析：pulldown-cmark 事件流 → 与渲染无关的文档树。
//!
//! 要点：
//! - 解析结果是一个 `Vec<Block>`（块级）+ 嵌套 `Vec<Inline>`（行内），GPUI 渲染层只看这棵树；
//! - 嵌套结构（列表嵌列表、引用套段落）用显式栈帧构建，不递归解析器；
//! - 任务列表用行内文本 `☑ `/`☐ ` 前缀表达，渲染层据此隐藏项目符号。

use std::cell::RefCell;
use std::ops::Range;
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard};

use pulldown_cmark::{
    CodeBlockKind, Event, MetadataBlockKind, Options, Parser, Tag, TagEnd,
};

use crate::tr;

/// 行内文本节点的内容，连同它在源文本里的字节区间。
/// 渲染后的文字与源码不是逐字节对应的（`**粗**` 显示成 `粗`），
/// 原位编辑要靠这个区间在"屏幕上的字"和"源码里的位置"之间换算。
/// 相等性只比内容：手工构造的节点没有区间，也要能和解析结果对上。
#[derive(Debug, Clone, Default)]
pub struct Text {
    pub s: String,
    /// 在整篇源文本里的字节区间；手工构造时为 None。
    pub src: Option<Range<usize>>,
}

impl Text {
    pub fn new(s: impl Into<String>, src: Option<Range<usize>>) -> Self {
        Self { s: s.into(), src }
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self { s: s.to_string(), src: None }
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Self { s, src: None }
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.s == other.s
    }
}

impl std::ops::Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.s
    }
}

impl std::ops::DerefMut for Text {
    fn deref_mut(&mut self) -> &mut str {
        &mut self.s
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.s)
    }
}

/// 行内内容：渲染层会把它摊平成带样式的文本段（StyledText runs）。
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(Text),
    Code(Text),
    Strong(Vec<Inline>),
    Emphasis(Vec<Inline>),
    Strikethrough(Vec<Inline>),
    Link { url: String, children: Vec<Inline> },
    /// 图片：alt 文本 + 目标地址（本地路径或 URL）。`alt` 的区间是整段图片语法的范围。
    Image { alt: Text, url: String },
    /// 脚注引用：`[^名称]`。
    FootnoteRef(String),
    /// 行内公式 `$x^2$`，文本含定界符（渲染按原样带上）。
    Math(Text),
}

/// 块级内容。
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading { level: u8, inlines: Vec<Inline> },
    Paragraph(Vec<Inline>),
    Code { lang: Option<String>, lines: Vec<String> },
    Quote(Vec<Block>),
    /// Callout（`> [!NOTE]`）：Obsidian / GitHub 式提示块，从首段首行带标记的引用块改写而来。
    /// `kind` 是归一化的小写种类名（配色与图标按它取）；`title` 是同一行标题的行内内容，
    /// 没写标题时渲染层给种类默认名；`body` 是其余内容。`-`/`+` 折叠标记只识别不折叠
    /// （GitHub 式常开），不认识的种类保持普通引用。
    Callout { kind: &'static str, title: Vec<Inline>, body: Vec<Block> },
    /// `tight`: 项之间没有空行(紧凑列表)。项间距按它区分。
    List { ordered: bool, start: u64, tight: bool, items: Vec<Vec<Block>> },
    /// `cells` 装箱：四个 Vec 平铺会把 `Block` 撑到 96 字节，文档里每个块都跟着变大。
    Table { header: Vec<Vec<Inline>>, rows: Vec<Vec<Vec<Inline>>>, cells: Box<TableCells> },
    Rule,
    /// 块级 HTML 原样保留为灰色等宽文本，不做解析。
    RawHtml(String),
    /// 脚注定义体 `[^名称]: 内容`（渲染时在文末汇总，正文只留引用标）。
    FootnoteDefinition { label: String, blocks: Vec<Block> },
    /// 块级公式 `$$…$$`（含定界符，`src` 是它在全文里的区间：复制 LaTeX、Live Preview 靠它定位）。
    Math(Text),
}

/// 表格每个单元格在原文里的字节区间：从前一个竖线之后到下一个竖线/行尾，连两侧空白一起算。
/// 行里缺的单元格（少于表头列数时解析器补的空格）区间为空，位置在行尾；多出的单元格不记录。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableCells {
    /// 表头的各格。
    pub header: Vec<Range<usize>>,
    /// 数据行，每行各格。与 [`Block::Table`] 的 `rows` 逐格对应。
    pub rows: Vec<Vec<Range<usize>>>,
}

/// 一次解析的完整结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
    /// 各顶层块的源码字节区间（含块尾换行），与 `blocks` 下标一一对应。区间从块本身起算，
    /// 不含行首的缩进空白。
    pub ranges: Vec<Range<usize>>,
    /// 下标 i 的块是不是第 i-1 块所在段的后半截：段落里的 `$$…$$` 会把一段拆成几块，碎块的
    /// 区间是段落内部的碎片，单独解析对不上，要连着前一块整段解析。其余块都是 false。
    pub continues: Vec<bool>,
    /// YAML frontmatter 之后的位置；没有 frontmatter 时为 0。
    pub meta_end: usize,
}

/// 旧文档的块索引：增量解析按它定位受影响的窗口。整篇解析结果（扁平数组）和按块惰性解析的
/// 文档（分块区间表）各实现一份。
pub trait BlockIndex {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// 第 `ix` 块的源码区间。
    fn range(&self, ix: usize) -> Range<usize>;
    /// 第 `ix` 块是不是前一块所在段的后半截。
    fn continues(&self, ix: usize) -> bool;
    /// 起点不超过 `byte` 的块数。
    fn starts_until(&self, byte: usize) -> usize;
    /// 终点不超过 `byte` 的块数。
    fn ends_until(&self, byte: usize) -> usize;
    /// 各块起点整体挪动 `shift` 之后，起点小于 `byte` 的块数。
    fn starts_shifted_until(&self, shift: isize, byte: usize) -> usize;
    /// 第 `ix` 块的起点挪动 `shift` 之后的位置。
    fn shifted_start(&self, ix: usize, shift: isize) -> usize {
        (self.range(ix).start as isize).wrapping_add(shift) as usize
    }
}

impl BlockIndex for Document {
    fn len(&self) -> usize {
        self.ranges.len()
    }

    fn range(&self, ix: usize) -> Range<usize> {
        self.ranges[ix].clone()
    }

    fn continues(&self, ix: usize) -> bool {
        self.continues[ix]
    }

    fn starts_until(&self, byte: usize) -> usize {
        self.ranges.partition_point(|r| r.start <= byte)
    }

    fn ends_until(&self, byte: usize) -> usize {
        self.ranges.partition_point(|r| r.end <= byte)
    }

    fn starts_shifted_until(&self, shift: isize, byte: usize) -> usize {
        self.ranges.partition_point(|r| (r.start as isize).wrapping_add(shift) < byte as isize)
    }
}

/// 解析 Markdown 时打开的扩展：删除线、表格、任务列表、YAML frontmatter、脚注、公式。
/// 屏幕渲染与导入导出都用这一份，两边对同一篇文档的理解一致。
pub fn parser_options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_MATH);
    options
}

fn tag_end_footnote(event: &pulldown_cmark::Event) -> bool {
    matches!(event, pulldown_cmark::Event::End(pulldown_cmark::TagEnd::FootnoteDefinition))
}

/// 各顶层块在原文中的字节区间（与 parse 输出顺序一致）。
/// 这段代码块是否交给 mermaid 渲染(语言标记 mermaid / mmd)。lite 构建没有 mermaid
/// 渲染器,这个判定还服务于"mermaid 块的高度槽位"。
pub fn is_mermaid_lang(lang: &str) -> bool {
    matches!(lang.trim().to_ascii_lowercase().as_str(), "mermaid" | "mmd")
}

pub fn block_source_ranges(source: &str) -> Vec<Range<usize>> {
    parse_document(source).ranges
}

pub fn parse(source: &str) -> Vec<Block> {
    parse_document(source).blocks
}

/// 解析 markdown 源文本：文档树、顶层块区间、行内节点的源码区间在同一次事件流里产出，
/// 三者不可能对不上。解析器宽松处理未闭合结构，绝不 panic。
pub fn parse_document(source: &str) -> Document {
    parse_events(source, events(source))
}

/// 解析不在文档开头的一段：没有 frontmatter 可认，按普通 Markdown 解析。
fn parse_body(source: &str) -> Document {
    parse_events(
        source,
        Events {
        front: std::collections::VecDeque::new(),
            inner: Parser::new_ext(source, body_options()).into_offset_iter(),
            offset: 0,
        },
    )
}

/// 把事件流折成文档树。frontmatter 由事件流给成 MetadataBlock 事件（不产生块），这里只记它的终点。
fn parse_events(source: &str, events: Events) -> Document {
    let mut document: Vec<Block> = Vec::new();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut meta_end = 0usize;
    // 顶层块的起止：深度 0 的一对 Start/End 是一个块，Rule 是单个事件。
    // 脚注定义体当作黑盒：里面的段落不算顶层块，整个定义是一个块。
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut footnote_depth = 0usize;

    for (event, span) in events {
        match &event {
            Event::Start(tag) if !matches!(tag, Tag::MetadataBlock(_)) => {
                if matches!(tag, pulldown_cmark::Tag::FootnoteDefinition(_)) {
                    footnote_depth += 1;
                }
                if depth == 0 && footnote_depth == 0 {
                    start = span.start;
                }
                depth += 1;
            }
            Event::End(TagEnd::MetadataBlock(_)) => meta_end = span.end,
            Event::End(_) => {
                if tag_end_footnote(&event) {
                    footnote_depth = footnote_depth.saturating_sub(1);
                }
                depth = depth.saturating_sub(1);
                if depth == 0 && footnote_depth == 0 {
                    ranges.push(start..span.end);
                }
            }
            Event::Rule | Event::Html(_) => {
                if depth == 0 && footnote_depth == 0 {
                    ranges.push(span.clone());
                }
            }
            _ => {}
        }

        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => stack.push(Frame::Paragraph(Vec::new())),
                Tag::Heading { level, .. } => {
                    stack.push(Frame::Heading { level: level as u8, inlines: Vec::new() });
                }
                Tag::BlockQuote(_) => stack.push(Frame::Quote(Vec::new())),
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => info
                            .split([',', ' '])
                            .next()
                            .filter(|l| !l.is_empty())
                            .map(str::to_string),
                        _ => None,
                    };
                    stack.push(Frame::CodeBlock { lang, buf: String::new() });
                }
                // 一个 HTML 块会流出多条 Html 事件（每行一条），攒成一个块才和块区间一一对应
                Tag::HtmlBlock => stack.push(Frame::HtmlBlock { buf: String::new() }),
                Tag::List(start) => stack.push(Frame::List {
                    ordered: start.is_some(),
                    start: start.unwrap_or(1),
                    loose: false,
                    items: Vec::new(),
                }),
                Tag::Item => {
                    stack.push(Frame::Item { blocks: Vec::new(), inlines: Vec::new() });
                }
                Tag::Table(_) => stack.push(Frame::Table {
                    header: Vec::new(),
                    rows: Vec::new(),
                    row: Vec::new(),
                    cell: Vec::new(),
                    in_head: false,
                    spans: Vec::new(),
                    header_spans: Vec::new(),
                    row_spans: Vec::new(),
                }),
                Tag::TableHead => {
                    if let Some(Frame::Table { in_head, .. }) = stack.last_mut() {
                        *in_head = true;
                    }
                }
                Tag::TableRow => {
                    if let Some(Frame::Table { row, spans, .. }) = stack.last_mut() {
                        *row = Vec::new();
                        *spans = Vec::new();
                    }
                }
                Tag::TableCell => {
                    if let Some(Frame::Table { cell, spans, .. }) = stack.last_mut() {
                        *cell = Vec::new();
                        // 开始事件的区间就是整格:竖线之后到下一个竖线/行尾
                        spans.push(span.clone());
                    }
                }
                Tag::Emphasis => stack.push(Frame::Emphasis(Vec::new())),
                Tag::Strong => stack.push(Frame::Strong(Vec::new())),
                Tag::Strikethrough => stack.push(Frame::Strikethrough(Vec::new())),
                Tag::Link { dest_url, .. } => {
                    stack.push(Frame::Link { url: dest_url.to_string(), children: Vec::new() });
                }
                Tag::Image { dest_url, .. } => stack.push(Frame::Image {
                    alt: String::new(),
                    url: dest_url.to_string(),
                }),
                Tag::MetadataBlock(_) => stack.push(Frame::Metadata),
                Tag::FootnoteDefinition(label) => stack.push(Frame::FootnoteDefinition {
                    label: label.to_string(),
                    blocks: Vec::new(),
                }),
                _ => {}
            },
            Event::End(tag_end) => finish_tag(tag_end, span, &mut stack, &mut document, source),
            Event::Text(text) => match stack.last_mut() {
                Some(Frame::CodeBlock { buf, .. } | Frame::HtmlBlock { buf }) => buf.push_str(&text),
                _ => push_inline(Inline::Text(Text::new(text, Some(span))), &mut stack),
            },
            Event::Code(code) => {
                // 事件区间连两侧的反引号一起算;节点只记里面的代码,显示文本和源码才逐字节对应
                let pad = span.len().saturating_sub(code.len()) / 2;
                push_inline(Inline::Code(Text::new(code, Some(span.start + pad..span.end - pad))), &mut stack);
            }
            Event::Html(html) => match stack.last_mut() {
                Some(Frame::CodeBlock { buf, .. } | Frame::HtmlBlock { buf }) => buf.push_str(&html),
                _ => push_block(Block::RawHtml(html.to_string()), &mut stack, &mut document),
            },
            Event::InlineHtml(html) => {
                push_inline(Inline::Text(Text::new(html, Some(span))), &mut stack);
            }
            // 软换行/硬换行在源码里是换行符，显示成空格/换行；区间记下换行符本身
            Event::SoftBreak => push_inline(Inline::Text(Text::new(" ", Some(span))), &mut stack),
            Event::HardBreak => push_inline(Inline::Text(Text::new("\n", Some(span))), &mut stack),
            Event::Rule => push_block(Block::Rule, &mut stack, &mut document),
            // 任务列表标记：紧列表没有段落事件，直接当作行内文本落入列表项
            Event::TaskListMarker(checked) => push_inline(
                Inline::Text(Text::new(if checked { "☑ " } else { "☐ " }, Some(span))),
                &mut stack,
            ),
            Event::FootnoteReference(label) => {
                push_inline(Inline::FootnoteRef(label.to_string()), &mut stack);
            }
            Event::InlineMath(text) => {
                // 事件文本不含定界符，带上 $ 供原样展示
                push_inline(Inline::Math(Text::new(format!("${text}$"), Some(span))), &mut stack);
            }
            Event::DisplayMath(text) => {
                push_inline(Inline::Math(Text::new(format!("$${text}$$"), Some(span))), &mut stack);
            }
        }
    }

    document.extend(drain_frames(&mut stack));
    rewrite_wikilink_embeds(&mut document);
    // 先折 `<br>` 换行（`…$$<br>` 的尾部才会变成空白），再认 `\(...\)` / `\[...\]` 数学与货币，
    // 最后拆块级公式；几个改写互不影响
    hard_breaks_in_place(&mut document);
    math_brackets_in_place(&mut document, source);
    currency_guard_in_place(&mut document, source);
    let mut continues = vec![false; document.len()];
    split_display_math(&mut document, &mut ranges, &mut continues);
    // 最后认 callout:先跑完上面的改写,标记行与正文里的公式、`<br>` 都已是最终形态
    rewrite_callouts_in_place(&mut document, source);
    debug_assert_eq!(document.len(), ranges.len(), "块数与区间数在改写后必须一致");
    // 逐块 push 时容量翻倍增长，尾部多余的部分裁掉
    let (mut document, mut ranges) = (document, ranges);
    document.shrink_to_fit();
    ranges.shrink_to_fit();
    Document { blocks: document, ranges, continues, meta_end }
}

/// 文档开头的 YAML frontmatter 到哪里结束（含结尾换行）；没有 frontmatter 时为 0。
///
/// pulldown 自己的 metadata 识别不限于文档开头：空行之后的 `---` 行后面只要再有一条
/// `---` / `...` 行，中间的内容就整段被吞成 metadata——正文里拿 `---` 做分隔线、引用块里
/// 画横线都会丢字。所以正文解析时关掉它（见 [`events`]），开头的 frontmatter 在这里按
/// pulldown 的规矩单独认：顶格 `---` 开头，头一行内容不能空、也不能就是结尾，到顶格的
/// `---` / `...` 行为止。
pub fn frontmatter_end(source: &str) -> usize {
    let mut lines = source.split_inclusive('\n');
    let mut at = 0;
    // 开头允许空行
    loop {
        let Some(line) = lines.next() else { return 0 };
        if !is_blank_line(line) {
            if !is_delim_line(line, b'-', true) {
                return 0;
            }
            break;
        }
        at += line.len();
    }
    at += source[at..].find('\n').map_or(source.len() - at, |i| i + 1);
    let mut first = true;
    for line in lines {
        let end = at + line.len();
        if is_delim_line(line, b'-', false) || is_delim_line(line, b'.', false) {
            // 头一行就是结尾：不算 frontmatter
            return if first { 0 } else { end };
        }
        if first && is_blank_line(line) {
            return 0;
        }
        first = false;
        at = end;
    }
    0
}

/// 一行（带行尾换行）是不是空行：只含空格、制表符。
fn is_blank_line(line: &str) -> bool {
    line.trim_end_matches(['\n', '\r']).bytes().all(|b| matches!(b, b' ' | b'\t' | 0x0b | 0x0c))
}

/// 一行是不是 frontmatter 的定界线：`delim` 连着三个。开头那条后面只许跟空白，结尾那条
/// 后面只许跟空格。
fn is_delim_line(line: &str, delim: u8, opening: bool) -> bool {
    let bytes = line.as_bytes();
    bytes.len() >= 3
        && bytes[..3] == [delim; 3]
        && bytes[3..]
            .iter()
            .all(|&b| if opening { b.is_ascii_whitespace() } else { matches!(b, b' ' | b'\r' | b'\n') })
}

/// 屏幕与导出共用的解析事件流（带源码区间）：先交出文档开头的 YAML frontmatter（开始、
/// 内容文字、结束三个事件），再从它的终点起解析正文。正文按普通 Markdown 解析。
pub fn events(source: &str) -> Events<'_> {
    let meta_end = frontmatter_end(source);
    Events {
        front: frontmatter_events(source, meta_end),
        inner: Parser::new_ext(&source[meta_end..], body_options()).into_offset_iter(),
        offset: meta_end,
    }
}

/// 解析事件用的扩展：与 [`parser_options`] 相同，只是不认 metadata（frontmatter 由
/// [`frontmatter_end`] 单独认，只认文档开头那一段）。
fn body_options() -> Options {
    let mut options = parser_options();
    options.remove(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    options
}

/// 文档开头 frontmatter 的三个事件：MetadataBlock 的开始、内容文字、结束。
fn frontmatter_events(source: &str, meta_end: usize) -> std::collections::VecDeque<(Event<'_>, Range<usize>)> {
    use pulldown_cmark::CowStr;
    let mut front = std::collections::VecDeque::new();
    if meta_end == 0 {
        return front;
    }
    // 内容是两条定界线之间的各行；开头那条 `---` 前面可能还有空行
    let open = source[..meta_end].find("---").unwrap_or(0);
    let head = open + source[open..meta_end].find('\n').map_or(meta_end - open, |at| at + 1);
    let tail = source[..meta_end].trim_end_matches('\n').rfind('\n').map_or(head, |at| at + 1).max(head);
    let content = &source[head..tail];
    // 换行符统一成 `\n`，与解析器给出的正文一致
    let content = if content.contains("\r\n") {
        CowStr::Boxed(content.replace("\r\n", "\n").into_boxed_str())
    } else {
        CowStr::Borrowed(content)
    };
    front.push_back((Event::Start(Tag::MetadataBlock(MetadataBlockKind::YamlStyle)), open..meta_end));
    front.push_back((Event::Text(content), head..tail));
    front.push_back((Event::End(TagEnd::MetadataBlock(MetadataBlockKind::YamlStyle)), open..meta_end));
    front
}

/// [`events`] 的迭代器：先交出 frontmatter 的事件，再交出正文的事件；源码区间都是全文坐标。
pub struct Events<'a> {
    front: std::collections::VecDeque<(Event<'a>, Range<usize>)>,
    inner: pulldown_cmark::OffsetIter<'a>,
    offset: usize,
}

impl<'a> Iterator for Events<'a> {
    type Item = (Event<'a>, Range<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(item) = self.front.pop_front() {
            return Some(item);
        }
        let (event, span) = self.inner.next()?;
        Some((event, span.start + self.offset..span.end + self.offset))
    }
}

/// 文档里有没有全篇作用域的定义（脚注定义、引用式链接定义）。有就整篇解析：切片解析
/// 拿不到全篇定义，别块里的 `[^1]` / `[foo][bar]` 会解不出来。粗扫即可——误报只是退回
/// 整篇解析（内存回到从前），漏报才会渲染错。先查 `]:` 这个快速子串，绝大多数文档扫一次
/// 子串就返回。
pub fn has_global_definitions(source: &str) -> bool {
    source.contains("]:") && source.lines().any(is_definition_line)
}

/// 这一行是不是脚注定义 / 引用式链接定义的开头。定义从块的第一行起算，块可以在引用、
/// 列表项里，所以先剥掉缩进和容器前缀再比。
fn is_definition_line(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let mut t = line.trim_start_matches([' ', '\t']);
    // 顶格缩进超过 3 格是代码块；容器里的缩进跟着容器走，不限
    if indent > 3 && strip_container_prefix(t).is_none() {
        return false;
    }
    while let Some(rest) = strip_container_prefix(t) {
        t = rest;
    }
    if t.starts_with("[^") {
        return t.contains("]:");
    }
    // 引用式链接定义：`[label]: url`（label 里不能有内嵌 `[`——粗扫不较真）
    if !t.starts_with('[') {
        return false;
    }
    let Some(p) = t.find("]:") else { return false };
    if t[1..p].contains('[') {
        return false;
    }
    let rest = &t[p + 2..];
    rest.starts_with(' ') || rest.starts_with('\t') || rest.starts_with('(')
}

/// 剥掉一层容器前缀（引用的 `>`、列表标记）及其后的空白；没有返回 None。
fn strip_container_prefix(t: &str) -> Option<&str> {
    if let Some(rest) = t.strip_prefix('>') {
        return Some(rest.trim_start_matches([' ', '\t']));
    }
    let bytes = t.as_bytes();
    let marker = match bytes.first()? {
        b'-' | b'*' | b'+' => 1,
        c if c.is_ascii_digit() => {
            let digits = t.bytes().take_while(u8::is_ascii_digit).count();
            if matches!(bytes.get(digits), Some(b'.') | Some(b')')) { digits + 1 } else { return None }
        }
        _ => return None,
    };
    bytes.get(marker).is_some_and(|b| b.is_ascii_whitespace()).then(|| t[marker..].trim_start_matches([' ', '\t']))
}

/// 有没有独立成行的围栏定界符(``` / ~~~,≤3 空格缩进,3 个以上同字符)。
fn has_fence_line(text: &str) -> bool {
    text.lines().any(|line| {
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent > 3 {
            return false;
        }
        let t = &line[indent..];
        let Some(c) = t.chars().next() else { return false };
        (c == '`' || c == '~') && t.chars().take_while(|&ch| ch == c).count() >= 3
    })
}

/// 一行开头的围栏定界符（字符, 长度）：≤3 空格缩进、3 个以上同字符；反引号围栏的信息串里
/// 不能再有反引号。不是围栏行返回 `None`。
fn fence_of(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let t = &line[indent..];
    let c = t.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = t.chars().take_while(|&ch| ch == c).count();
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

/// 解析结果 `piece`（切在 `window` 上）的最后一块是不是没闭合的围栏代码块——伸到切片末尾、
/// 最后一行不是它的闭合围栏。是的话返回那个围栏（字符, 最短闭合长度）。
/// 按解析结果判断,不按文本逐行数围栏:HTML 注释、缩进代码里长得像围栏的行不是围栏。
fn code_open_at_end(piece: &Document, window: &str) -> Option<(char, usize)> {
    let (Some(Block::Code { .. }), Some(last)) = (piece.blocks.last(), piece.ranges.last()) else {
        return None;
    };
    if last.end != window.len() || last.is_empty() {
        return None;
    }
    // 区间不含行首空白，缩进代码块少了缩进就成了围栏行：从行首起看
    let block = &window[line_start(window, last.start)..last.end];
    let mut lines = block.lines();
    let fence @ (fence_char, fence_len) = fence_of(lines.next()?)?;
    // 闭合围栏在开头那一行之后：只有开头那一行的块（后面是空行或到头了）是没闭合的
    let closed = lines.next_back().is_some_and(|last_line| {
        fence_of(last_line).is_some_and(|(c, n)| c == fence_char && n >= fence_len)
            && last_line.trim_start_matches(' ').trim_start_matches(fence_char).trim().is_empty()
    });
    (!closed).then_some(fence)
}

/// 一次编辑后重解析出来的"受影响窗口"：旧文档下标 `[head, tail_start)` 的块换成了
/// `blocks`（源码区间已是编辑后全文的坐标）。窗口之后的块内容没变，只是整体平移了
/// `delta` 字节。
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub head: usize,
    pub tail_start: usize,
    pub blocks: Vec<Block>,
    /// 与 `blocks` 一一对应的源码区间。
    pub ranges: Vec<Range<usize>>,
    /// 与 `blocks` 一一对应的拆段标记（同 [`Document::continues`]）。
    pub continues: Vec<bool>,
    /// 这次编辑让全文长度变了多少（插入为正、删除为负）：窗口之后的块区间按它平移。
    pub delta: isize,
}

/// 全篇作用域的信息，增量解析按它决定走窗口还是退全量。打开文档时扫一遍全文得到，
/// 编辑后只看这次编辑碰到的行：定义只会被认成"多出来"而不是"没了"——删掉定义要等
/// 下一次全量解析才发现，在那之前多走几次全量，结果不会错。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocFlags {
    /// 文档里有脚注定义或引用式链接定义：切片解析拿不到全篇定义，只能整篇解析。
    pub global_definitions: bool,
}

impl DocFlags {
    pub fn scan(source: &str) -> Self {
        Self { global_definitions: has_global_definitions(source) }
    }

    /// 这次编辑之后更新：`source` 是编辑后的全文，`[edit_start, edit_end)` 是新插进来的文字。
    pub fn after_edit(&mut self, source: &str, edit_start: usize, edit_end: usize) {
        if self.global_definitions {
            return;
        }
        // 定义只能从行首开始：把编辑碰到的首尾两行整行拿出来查一遍就够了
        let start = source[..edit_start.min(source.len())].rfind('\n').map_or(0, |at| at + 1);
        let end = source[edit_end.min(source.len())..].find('\n').map_or(source.len(), |at| edit_end + at + 1);
        self.global_definitions = has_global_definitions(&source[start..end]);
    }
}

/// 块级增量解析的核心：编辑后只重解析"被编辑块及其相邻块"的切片，结果是一个 [`Window`]；
/// 拿不准（frontmatter 动了、全篇作用域定义、围栏吞到窗口外、切片没对上账）就返回
/// `None`，调用方退回全量。
///
/// `source` 是编辑后的全文；`edit_start / removed_len / inserted` 描述这次编辑（编辑前
/// `[edit_start, edit_start + removed_len)` 被替换成 `inserted`）；`old / old_meta_end`
/// 是编辑前的块索引与 frontmatter 位置；`flags` 是编辑前缓存的 [`DocFlags`]（调用方
/// 维护，省得每次编辑都把全文扫一遍）；`is_code` 回答旧文档第几块是不是围栏代码块
/// （块按需解析的文档不把整篇块传进来）。
#[allow(clippy::too_many_arguments)]
pub fn parse_window(
    source: &str,
    edit_start: usize,
    removed_len: usize,
    inserted: &str,
    old: &impl BlockIndex,
    old_meta_end: usize,
    flags: DocFlags,
    is_code: impl Fn(usize) -> bool,
) -> Option<Window> {
    // frontmatter 动了：meta 区结构特殊，退全量
    if edit_start < old_meta_end {
        return None;
    }
    // 全篇作用域定义在：切片解析拿不到全篇定义，退全量
    if flags.global_definitions {
        return None;
    }
    let old_count = old.len();
    if old_count == 0 {
        return None;
    }
    // 受影响窗口：起点 = 编辑点所在的块（编辑点落在块间空隙时取前一块——删空行会把
    // 相邻两块合并，窗口必须同时盖住两边）；终点 = 被删区域终点所在块
    let head = old.starts_until(edit_start).checked_sub(1)?;
    let removed_end = edit_start.saturating_add(removed_len);
    // 区间左闭右开:end == removed_end 的块其字节整个落在被删区域内,必须在窗口里
    let mut tail_start = old.ends_until(removed_end).min(old_count);
    if tail_start <= head {
        tail_start = head + 1;
    }
    if tail_start > old_count {
        tail_start = old_count;
    }
    let delta = inserted.len() as isize - removed_len as isize;
    // 窗口两侧各多盖一块:编辑区擦着块边界时(删掉块间空行、在块首插入),相邻块会
    // 跟着融合或拆开,只盖被编辑块本身不够。多解析一块的代价可以忽略
    let mut head = head.saturating_sub(1);
    let mut tail_start = (tail_start + 1).min(old_count);
    // 被拆开的段落整段进窗口：碎块单独解析对不上
    while head > 0 && old.continues(head) {
        head -= 1;
    }
    while tail_start < old_count && old.continues(tail_start) {
        tail_start += 1;
    }
    // 切片两端都取行首：块的区间不含行首空白，缩进代码块少了它就成了段落。终点取窗口后
    // 第一块的起点——它没被编辑碰到，只是整体平移了 delta；后面没有块就到全文末尾
    let window_start = line_start(source, old.range(head).start);
    let mut window_end = if tail_start < old_count {
        line_start(source, old.shifted_start(tail_start, delta))
    } else {
        source.len()
    };
    if !(window_start..=source.len()).contains(&window_end) {
        return None;
    }
    // 编辑动了围栏定界符(``` / ~~~ 行):围栏是"吞到闭合"的有状态结构,动一个定界符会
    // 翻转其后所有围栏的开/闭角色,窗口外的旧块全不可信,退全量。删掉的原文拿不到,
    // 用"窗口里有没有 Code 块被删除区域擦到首尾定界符"做保守代理;打字打在围栏内容
    // 中间不触发,代码块多的文档不受影响。删除区域整个在代码块前面(窗口多盖的前一块
    // 是代码块)不算擦到
    if tail_start < old_count {
        let removed_touches_fence = (head..tail_start).any(|ix| {
            let r = old.range(ix);
            is_code(ix)
                && ((r.start >= edit_start && r.start < removed_end)
                    || (removed_end > r.end.saturating_sub(4) && edit_start < r.end))
        });
        if has_fence_line(inserted) || removed_touches_fence {
            return None;
        }
    }
    // 切片解析：窗口起点必然在旧块边界上，围栏也不会开着进窗口（旧解析在此处是块起点），
    // 所以切片的解析结果与它在全文中的解析结果一致——除非有全篇定义（上面已守卫）
    let mut piece;
    loop {
        piece = parse_slice(&source[window_start..window_end], window_start);
        // 对账：首块必须从窗口头一块的旧位置开始；切片总得解析出块来
        let lead = old.range(head).start - window_start;
        if piece.ranges.first().is_none_or(|r| r.start != lead) || piece.blocks.is_empty() {
            return None;
        }
        // 窗口已经伸到文末：围栏没闭合也是全文的真相
        if tail_start == old_count {
            break;
        }
        // 切片最后一块是 HTML 块且一直伸到切片末尾：它可能还没结束（没闭合的注释、<script>），
        // 全文里会吞掉窗口外的内容，退全量
        if matches!(piece.blocks.last(), Some(Block::RawHtml(_))) && piece.ranges.last().is_some_and(|r| r.end == window_end - window_start) {
            return None;
        }
        // 切片最后一块是没闭合的围栏代码块:窗口外的内容会被吞进代码块,后面围栏的开/闭角色
        // 也会跟着翻转。按同一个围栏的规格往后找闭合行,窗口伸到那里再解析一遍(下一轮接着
        // 查);找不到就等于吞到全文,退全量。窗口每变一次长都要重查——伸进来一块就可能让
        // 末尾又停进围栏里
        if let Some((fence_char, fence_len)) = code_open_at_end(&piece, &source[window_start..window_end]) {
            let mut close = None;
            let mut at = window_end;
            for line in source[window_end..].lines() {
                at += line.len() + 1;
                let indent = line.len() - line.trim_start_matches(' ').len();
                if indent > 3 {
                    continue;
                }
                let t = &line[indent..];
                let n = t.chars().take_while(|&ch| ch == fence_char).count();
                if n >= fence_len && t[n..].trim().is_empty() {
                    close = Some(at);
                    break;
                }
            }
            // 闭合行所在的旧块整个进窗口（它可能在围栏后面还有内容），窗口终点照旧取其后
            // 第一块的行首
            let close = close?;
            tail_start = old.starts_shifted_until(delta, close);
            while tail_start < old_count && old.continues(tail_start) {
                tail_start += 1;
            }
            window_end = if tail_start < old_count {
                line_start(source, old.shifted_start(tail_start, delta))
            } else {
                source.len()
            };
            continue;
        }
        // 窗口最后一块"开着"（段落、列表、引用这类能接续行的块），后面又没有空行隔开：窗口外
        // 下一块的头一行可能被它接走（懒续行、松散列表项、Setext 标题的文字行）。把下一块
        // 连同它的拆段碎块收进来重解析，直到碰上闭合的块或空行为止。
        // 隔了空行的只有列表还接得走下一块（换了记号宽度，带缩进的内容行、同记号新列表项
        // 都可能并进来），脚注定义只接得走带缩进的续行；段落、引用、公式隔了空行就断
        let Some(last) = piece.blocks.last() else {
            break;
        };
        let open = matches!(
            last,
            Block::Paragraph(_) | Block::Math(_) | Block::List { .. } | Block::Quote(_) | Block::Callout { .. } | Block::FootnoteDefinition { .. }
        );
        if !open {
            break;
        }
        let end = window_start + piece.ranges.last()?.end;
        let gap = &source[end..window_end];
        // 区间含行尾换行：区间终点之后的那一行就是下一块前的空行；不含时先跳过本行剩下的部分
        let line_rest = if end > window_start && source.as_bytes()[end - 1] == b'\n' { 0 } else { gap.find('\n').map_or(gap.len(), |i| i + 1) };
        let blank = gap[line_rest..].lines().next().is_some_and(|line| line.trim().is_empty());
        let takes_next = match last {
            Block::List { .. } => true,
            Block::FootnoteDefinition { .. } => source[window_end..].starts_with([' ', '\t']),
            _ => false,
        };
        if blank && !takes_next {
            break;
        }
        tail_start += 1;
        while tail_start < old_count && old.continues(tail_start) {
            tail_start += 1;
        }
        window_end = if tail_start < old_count {
            line_start(source, old.shifted_start(tail_start, delta))
        } else {
            source.len()
        };
    }
    let shift = window_start as isize;
    let mut blocks = piece.blocks;
    shift_block_src_ranges(&mut blocks, shift);
    let ranges = piece
        .ranges
        .iter()
        .map(|r| (r.start as isize + shift) as usize..(r.end as isize + shift) as usize)
        .collect();
    Some(Window { head, tail_start, blocks, ranges, continues: piece.continues, delta })
}

/// `at` 所在行的行首。
fn line_start(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].rfind('\n').map_or(0, |i| i + 1)
}

/// 解析全文里从 `start` 开始的一段。frontmatter 只可能在文档开头，这段不在开头就不认。
fn parse_slice(slice: &str, start: usize) -> Document {
    if start == 0 {
        parse_document(slice)
    } else {
        parse_body(slice)
    }
}

/// 块级增量解析：在 [`parse_window`] 之上把窗口拼回整篇文档（前段原样 + 窗口 + 尾段平移）。
/// 要遍历全部块的场合用它；按块惰性解析的文档只要窗口本身。
pub fn parse_incremental(source: &str, edit_start: usize, removed_len: usize, inserted: &str, old: &Document) -> Option<Document> {
    let window = parse_window(
        source,
        edit_start,
        removed_len,
        inserted,
        old,
        old.meta_end,
        DocFlags::scan(source),
        |ix| matches!(old.blocks.get(ix), Some(Block::Code { .. })),
    )?;
    let Window { head, tail_start, mut blocks, ranges, continues, delta } = window;
    // 尾段克隆后平移 delta
    let mut tail = old.blocks[tail_start..].to_vec();
    shift_block_src_ranges(&mut tail, delta);
    let mut all = Vec::with_capacity(head + blocks.len() + tail.len());
    all.extend_from_slice(&old.blocks[..head]);
    all.append(&mut blocks);
    all.append(&mut tail);
    let shift = |r: &Range<usize>| (r.start as isize + delta) as usize..(r.end as isize + delta) as usize;
    let mut all_ranges = Vec::with_capacity(all.len());
    all_ranges.extend_from_slice(&old.ranges[..head]);
    all_ranges.extend(ranges);
    all_ranges.extend(old.ranges[tail_start..].iter().map(shift));
    let mut all_continues = Vec::with_capacity(all.len());
    all_continues.extend_from_slice(&old.continues[..head]);
    all_continues.extend(continues);
    all_continues.extend_from_slice(&old.continues[tail_start..]);
    Some(Document { blocks: all, ranges: all_ranges, continues: all_continues, meta_end: old.meta_end })
}

/// 把一块内容里所有源码区间（行内节点的 `Text.src`、表格单元格区间）整体平移 `by`。
/// 增量拼接后窗口块带的是切片本地坐标、尾块带的是旧全文坐标，都要挪到新全文坐标系里。
fn shift_block_src_ranges(blocks: &mut [Block], by: isize) {
    if by == 0 {
        return;
    }
    let shift_text = |t: &mut Text| {
        if let Some(r) = t.src.as_mut() {
            r.start = (r.start as isize + by) as usize;
            r.end = (r.end as isize + by) as usize;
        }
    };
    fn shift_inlines(inlines: &mut [Inline], shift_text: &impl Fn(&mut Text)) {
        for inline in inlines.iter_mut() {
            match inline {
                Inline::Text(t) | Inline::Code(t) | Inline::Math(t) => shift_text(t),
                Inline::Strong(children) | Inline::Emphasis(children) | Inline::Strikethrough(children) => {
                    shift_inlines(children, shift_text)
                }
                Inline::Link { children, .. } => shift_inlines(children, shift_text),
                Inline::Image { alt, .. } => shift_text(alt),
                Inline::FootnoteRef(_) => {}
            }
        }
    }
    fn shift_blocks(blocks: &mut [Block], by: isize, shift_text: &impl Fn(&mut Text)) {
        for block in blocks.iter_mut() {
            match block {
                Block::Heading { inlines, .. } | Block::Paragraph(inlines) => {
                    shift_inlines(inlines, shift_text)
                }
                Block::Quote(inner) => shift_blocks(inner, by, shift_text),
                Block::Callout { title, body, .. } => {
                    shift_inlines(title, shift_text);
                    shift_blocks(body, by, shift_text);
                }
                Block::List { items, .. } => {
                    items.iter_mut().for_each(|item| shift_blocks(item, by, shift_text))
                }
                Block::Table { header, rows, cells } => {
                    header.iter_mut().for_each(|cell| shift_inlines(cell, shift_text));
                    rows.iter_mut()
                        .for_each(|row| row.iter_mut().for_each(|cell| shift_inlines(cell, shift_text)));
                    let cells: &mut TableCells = cells;
                    for r in cells.header.iter_mut().chain(cells.rows.iter_mut().flatten()) {
                        r.start = (r.start as isize + by) as usize;
                        r.end = (r.end as isize + by) as usize;
                    }
                }
                Block::FootnoteDefinition { blocks: inner, .. } => shift_blocks(inner, by, shift_text),
                Block::Math(t) => shift_text(t),
                Block::Code { .. } | Block::Rule | Block::RawHtml(_) => {}
            }
        }
    }
    shift_blocks(blocks, by, &shift_text);
}

/// 把段落按其中的 `$$…$$` 拆开：pulldown-cmark 把 `$$…$$` 一律给成行内事件，夹在文字中间的
/// 多行公式不拆开就没法按块级公式排版。返回（块, 该块在源码里的区间）；段落里没有公式时
/// 就是原段落本身。
fn split_paragraph_pieces(inlines: Vec<Inline>, full: Range<usize>) -> Vec<(Block, Range<usize>)> {
    let mut pieces: Vec<(Block, Range<usize>)> = Vec::new();
    let mut text: Vec<Inline> = Vec::new();
    // 文字部分在源码里的范围（首尾行内的区间并起来），`$$` 前后只有空白时整段丢掉
    let mut span: Option<Range<usize>> = None;
    fn flush_text(
        text: &mut Vec<Inline>,
        span: &mut Option<Range<usize>>,
        pieces: &mut Vec<(Block, Range<usize>)>,
        full: &Range<usize>,
    ) {
        if text.iter().all(|inline| matches!(inline, Inline::Text(t) if t.s.trim().is_empty())) {
            text.clear();
            *span = None;
            return;
        }
        let range = span.take().unwrap_or_else(|| full.clone());
        pieces.push((Block::Paragraph(std::mem::take(text)), range));
    }
    for inline in inlines {
        match inline {
            Inline::Math(t) if t.s.starts_with("$$") => {
                flush_text(&mut text, &mut span, &mut pieces, &full);
                let range = t.src.clone().unwrap_or_else(|| full.clone());
                pieces.push((Block::Math(t), range));
            }
            other => {
                let inline_span = match &other {
                    Inline::Text(t) | Inline::Math(t) | Inline::Code(t) => t.src.clone(),
                    Inline::Image { alt, .. } => alt.src.clone(),
                    _ => None,
                };
                if let Some(s) = inline_span {
                    match &mut span {
                        Some(cur) => cur.end = cur.end.max(s.end),
                        None => span = Some(s),
                    }
                }
                text.push(other);
            }
        }
    }
    flush_text(&mut text, &mut span, &mut pieces, &full);
    pieces
}

/// 把段落里的 `$$…$$` 拆成独立的公式块。`ranges` 是与 `blocks` 一一对应的顶层块区间，
/// 拆开段落时区间也跟着拆（Live Preview 与点击定位都靠它们对上源码）；容器内部没有区间，
/// 递归进去只拆块。
fn split_display_math(blocks: &mut Vec<Block>, ranges: &mut Vec<Range<usize>>, continues: &mut Vec<bool>) {
    debug_assert_eq!(blocks.len(), ranges.len());
    debug_assert_eq!(blocks.len(), continues.len());
    let mut ix = 0;
    while ix < blocks.len() {
        match blocks.get_mut(ix) {
            Some(Block::Quote(inner) | Block::FootnoteDefinition { blocks: inner, .. }) => {
                split_display_math_in_place(inner);
            }
            Some(Block::List { items, .. }) => {
                items.iter_mut().for_each(split_display_math_in_place);
            }
            Some(Block::Paragraph(_)) => {}
            _ => {
                ix += 1;
                continue;
            }
        }
        let Block::Paragraph(inlines) = &mut blocks[ix] else {
            ix += 1;
            continue;
        };
        let full = ranges[ix].clone();
        let inlines = std::mem::take(inlines);
        let mut pieces = split_paragraph_pieces(inlines, full);
        match pieces.len() {
            0 => blocks[ix] = Block::Paragraph(Vec::new()),
            1 => {
                let (block, _) = pieces.pop().expect("pieces 不为空");
                // 还是普通段落时保持原块（区间不动）；整段只有公式时换成公式块
                blocks[ix] = block;
            }
            count => {
                // 第一块顶掉原段落（此刻它的行内已被 take 空），其余插在后面
                let (mut new_blocks, mut new_ranges): (Vec<_>, Vec<_>) = pieces.into_iter().unzip();
                blocks[ix] = new_blocks.remove(0);
                ranges[ix] = new_ranges.remove(0);
                let tail_blocks = blocks.split_off(ix + 1);
                let tail_ranges = ranges.split_off(ix + 1);
                blocks.extend(new_blocks);
                ranges.extend(new_ranges);
                blocks.extend(tail_blocks);
                ranges.extend(tail_ranges);
                let tail_continues = continues.split_off(ix + 1);
                continues.resize(ix + count, true);
                continues.extend(tail_continues);
                ix += count;
                continue;
            }
        }
        ix += 1;
    }
}

/// 容器（引用/列表项/脚注定义）内部的同款拆分：容器不记顶层区间，只拆块。
fn split_display_math_in_place(blocks: &mut Vec<Block>) {
    let mut ix = 0;
    while ix < blocks.len() {
        match blocks.get_mut(ix) {
            Some(Block::Quote(inner) | Block::FootnoteDefinition { blocks: inner, .. }) => {
                split_display_math_in_place(inner);
            }
            Some(Block::List { items, .. }) => {
                items.iter_mut().for_each(split_display_math_in_place);
                ix += 1;
                continue;
            }
            Some(Block::Paragraph(_)) => {}
            _ => {
                ix += 1;
                continue;
            }
        }
        let Block::Paragraph(inlines) = &mut blocks[ix] else {
            ix += 1;
            continue;
        };
        let inlines = std::mem::take(inlines);
        let mut pieces: Vec<Block> =
            split_paragraph_pieces(inlines, 0..0).into_iter().map(|(block, _)| block).collect();
        match pieces.len() {
            0 => blocks[ix] = Block::Paragraph(Vec::new()),
            1 => blocks[ix] = pieces.pop().expect("pieces 不为空"),
            count => {
                // 第一块顶掉原段落（此刻它的行内已被 take 空），其余插在后面
                blocks[ix] = pieces.remove(0);
                let tail = blocks.split_off(ix + 1);
                blocks.append(&mut pieces);
                blocks.extend(tail);
                ix += count;
                continue;
            }
        }
        ix += 1;
    }
}

// ──────────────────── Callout（> [!NOTE]）────────────────────

/// Callout 种类对照：写进标记的识别名 → 归一化的小写种类名。
/// Obsidian 的 12 种与常见别名都认；GitHub 只有前五种，其余按不认识处理。
pub fn callout_kind(raw: &str) -> Option<&'static str> {
    let name = match raw.trim().to_ascii_lowercase().as_str() {
        "note" => "note",
        "abstract" | "summary" | "tldr" => "abstract",
        "info" => "info",
        "todo" => "todo",
        "tip" | "hint" | "important" => "tip",
        "success" | "check" | "done" => "success",
        "question" | "help" | "faq" => "question",
        "warning" | "caution" | "attention" => "warning",
        "failure" | "fail" | "missing" => "failure",
        "danger" | "error" => "danger",
        "bug" => "bug",
        "example" => "example",
        "quote" | "cite" => "quote",
        _ => return None,
    };
    Some(name)
}

/// Callout 标题行首的标记：`[!种类]`、`[!种类]-`、`[!种类]+`，后面是同一行的标题。
/// 返回（归一化种类，标题文本在 `line` 里的起点，`-` 折叠标记）。
/// 折叠标记紧跟 `]`；`]` 之后必须到行尾或跟着空白，`[!foo]bar` 不算标记。
fn callout_marker(line: &str) -> Option<(&'static str, usize, bool)> {
    let rest = line.strip_prefix("[!")?;
    let end = rest.find(']')?;
    let kind = callout_kind(&rest[..end])?;
    let tail_whitespace = |tail: &str| tail.is_empty() || tail.starts_with([' ', '\t']);
    let after = &rest[end + 1..];
    let (after, folded) = match after.strip_prefix('-') {
        Some(tail) if tail_whitespace(tail) => (tail, true),
        _ => match after.strip_prefix('+') {
            Some(tail) if tail_whitespace(tail) => (tail, false),
            _ => (after, false),
        },
    };
    if !tail_whitespace(after) {
        return None;
    }
    // 2 是 "[!" 前缀;`after` 是 rest 的后缀,`rest.len() - after.len()` 是到它为止
    // 消费掉的字节(含折叠标记);标题从其后的空白之后取
    let consumed = rest.len() - after.len();
    let title_at = 2 + consumed + (after.len() - after.trim_start().len());
    Some((kind, title_at, folded))
}

/// 把行内内容在首个换行处拆成两段（标题 / 正文开头）。pulldown 把软换行折成空格并进
/// 相邻文本节点,合并后的显示文字里没有换行符:换行的位置从节点的源码区间里对齐回来
/// （见 [`align_display`]）。区间跟着拆开,Live Preview 的源码定位不错位。
fn split_first_line(inlines: Vec<Inline>, source: &str) -> (Vec<Inline>, Vec<Inline>) {
    for (ix, inline) in inlines.iter().enumerate() {
        let Inline::Text(text) = inline else { continue };
        let Some((display_at, src_at)) = align_display(text, source, |_, _| false) else { continue };
        let (Some(head_full), Some(after)) = (text.s.get(..display_at), text.s.get(display_at + 1..)) else { continue };
        let mut title: Vec<Inline> = inlines[..ix].to_vec();
        let mut rest: Vec<Inline> = Vec::new();
        // 行首空白留着(和前面的行内节点隔开),只去行尾的
        let head = head_full.trim_end();
        if !head.is_empty() {
            // 行尾在源码里的位置:行里有转义或实体时,源码和显示不逐字节对应
            let src = text.src.clone().map(|r| {
                let end = align_display(text, source, |d, _| d == head.len()).map_or(r.start + head.len(), |(_, a)| r.start + a);
                r.start..end
            });
            title.push(Inline::Text(Text::new(head.to_string(), src)));
        }
        let tail = after.trim_start();
        if !tail.is_empty() {
            let skip = after.len() - tail.len();
            let src = text.src.clone().map(|r| r.start + src_at + 1 + skip..r.end);
            rest.push(Inline::Text(Text::new(tail.to_string(), src)));
        }
        // 换行紧跟在加粗这类行内节点后面时,折成的空白自成下一个节点:它是换行不是内容,
        // 正文从它之后开始
        let mut next = ix + 1;
        if tail.is_empty() {
            next += inlines[next..]
                .iter()
                .take_while(|inline| {
                    matches!(inline, Inline::Text(t) if t.s.trim().is_empty()
                        && align_display(t, source, |_, _| false).is_some_and(|(display, _)| display == 0))
                })
                .count();
        }
        rest.extend(inlines[next..].iter().cloned());
        return (title, rest);
    }
    (inlines, Vec::new())
}

/// 把文本节点的源码区间和显示文字逐段对齐,返回(显示字节偏移, 源码区间内的字节偏移)。
/// pulldown 显示时会改写源码: `\*` 转义、`&amp;` 实体、`\r`、行尾空白不按原样显示,
/// 软换行折成空格、硬换行折成 `\n`。每走到一段的边界问一次 `reached`,它要 true 就停在
/// 这里;否则走到节点里的第一个换行处停下。显示文字和源码对不上、或节点里没有换行: `None`。
/// 没有源码区间的手工节点按显示内容算。
fn align_display(text: &Text, source: &str, mut reached: impl FnMut(usize, usize) -> bool) -> Option<(usize, usize)> {
    let Some(range) = text.src.clone() else {
        return text.s.find('\n').map(|at| (at, at));
    };
    let src = source.get(range)?;
    let bytes = src.as_bytes();
    let shown = text.s.as_bytes();
    let (mut display, mut at) = (0usize, 0usize);
    while !reached(display, at) {
        let literal = |shown: &[u8], expected: u8| shown.get(display) == Some(&expected);
        match bytes.get(at)? {
            b'\n' => return matches!(shown.get(display), Some(b' ' | b'\n')).then_some((display, at)),
            b'\r' => at += 1,
            // `\<换行>` 是硬换行: 反斜杠和换行一起显示成 `\n`
            b'\\' if bytes.get(at + 1) == Some(&b'\n') => {
                return matches!(shown.get(display), Some(b'\n')).then_some((display, at + 1));
            }
            // `\*` 转义: 源码两字节,显示一个
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                if !literal(shown, bytes[at + 1]) {
                    return None;
                }
                at += 2;
                display += 1;
            }
            b'&' => match entity_token(&src[at..]) {
                Some(token) => {
                    display += entity_display_len(token)?;
                    at += token.len();
                }
                None => {
                    if !literal(shown, b'&') {
                        return None;
                    }
                    at += 1;
                    display += 1;
                }
            },
            // 行尾空白不显示;它前面若是 `\`,那是硬换行,`\` 和这些空白照常显示
            b' ' | b'\t' => {
                let line_end = src[at..].find('\n').map_or(src.len(), |i| at + i);
                match src[at..line_end].trim_end_matches([' ', '\t']) {
                    "" => at = line_end,
                    "\\" => {
                        display += line_end - 1 - at;
                        at = line_end;
                    }
                    _ => {
                        if !literal(shown, bytes[at]) {
                            return None;
                        }
                        at += 1;
                        display += 1;
                    }
                }
            }
            _ => {
                let ch = src[at..].chars().next()?;
                if !text.s.is_char_boundary(display) || !text.s[display..].starts_with(ch) {
                    return None;
                }
                at += ch.len_utf8();
                display += ch.len_utf8();
            }
        }
    }
    Some((display, at))
}

/// `&` 开头的实体写法（`&amp;`、`&#20013;`、`&#x1f600;`）在 `src` 里的记号;不是这种写法返回 `None`。
fn entity_token(src: &str) -> Option<&str> {
    let bytes = src.as_bytes();
    let end = 1 + bytes[1..].iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'#').count();
    (end > 1 && bytes.get(end) == Some(&b';')).then(|| &src[..end + 1])
}

/// 实体解码后显示几个字节。实体表在 pulldown 手里,不另抄一份: 把这一个记号单独交给它解析,
/// 事件文本多长就显示多长（不认识的写法原样显示）。
fn entity_display_len(token: &str) -> Option<usize> {
    let mut len = 0;
    for event in pulldown_cmark::Parser::new(token) {
        match event {
            pulldown_cmark::Event::Text(text) => len += text.len(),
            pulldown_cmark::Event::Start(_) | pulldown_cmark::Event::End(_) => {}
            _ => return None,
        }
    }
    Some(len)
}

/// 把 `> [!NOTE]` 这类引用块改写成 Callout 块：首段的首个文本节点以标记开头才改，
/// 标记后的内容是标题，这段剩下的行与其后的块都归正文。嵌套与列表 / 脚注里同样识别；
/// 区间不变（Callout 占的还是整个引用块的区间）。
fn rewrite_callouts_in_place(blocks: &mut Vec<Block>, source: &str) {
    for block in blocks {
        match block {
            Block::Quote(inner) => {
                rewrite_callouts_in_place(inner, source);
                if let Some(callout) = callout_from_quote(inner, source) {
                    *block = callout;
                }
            }
            Block::List { items, .. } => items.iter_mut().for_each(|item| rewrite_callouts_in_place(item, source)),
            Block::FootnoteDefinition { blocks: inner, .. } => rewrite_callouts_in_place(inner, source),
            _ => {}
        }
    }
}

fn callout_from_quote(inner: &mut Vec<Block>, source: &str) -> Option<Block> {
    // 先确认首段首行真的是标记,确定要改写才动手;拿空之后发现改不了,引用块就毁了
    let Some(Block::Paragraph(inlines)) = inner.first_mut() else { return None };
    let Some(Inline::Text(text)) = inlines.first() else { return None };
    callout_marker(&text.s)?;
    // 先按首个换行把首行拆出来(软换行折成的空格并进了合并节点,从节点的源码区间里找)
    let first = std::mem::take(inlines);
    let (head_line, next_line) = split_first_line(first, source);
    // 首行首个文本节点是标记;标记之后到行尾是标题,首行其余行内(加粗等)也归标题
    let Some(Inline::Text(marker_node)) = head_line.first() else { return None };
    let (kind, title_at, _) = callout_marker(&marker_node.s)?;
    let raw_title = &marker_node.s[title_at.min(marker_node.s.len())..];
    // 标记后面还有别的行内（加粗等）时,标记文字的行尾空白是它与后文之间的间隔,留着
    let trimmed = if head_line.len() > 1 { raw_title.trim_start() } else { raw_title.trim() };
    let mut title = Vec::new();
    if !trimmed.is_empty() {
        let lead = raw_title.len() - raw_title.trim_start().len();
        let trail = raw_title.len() - trimmed.len() - lead;
        let src = marker_node.src.clone().map(|r| r.start + title_at + lead..r.end - trail);
        title.push(Inline::Text(Text::new(trimmed.to_string(), src)));
    }
    title.extend(head_line.into_iter().skip(1));
    let rest = inner.split_off(1);
    let mut body = Vec::with_capacity(rest.len() + 1);
    if next_line.iter().any(|inline| !is_blank_inline(inline)) {
        body.push(Block::Paragraph(next_line));
    }
    body.extend(rest);
    Some(Block::Callout { kind, title, body })
}

/// 全是空白的行内（软换行的空格之类）：决定正文的第一段是否要建。
fn is_blank_inline(inline: &Inline) -> bool {
    match inline {
        Inline::Text(t) => t.s.trim().is_empty(),
        _ => false,
    }
}


/// 与导出同一套口径（`export::inline_tag`）。Typora 同样在单元格里把 `<br>` 排成换行；
/// pulldown-cmark 只在行尾反斜杠处给硬换行，不认这些标签。
fn hard_breaks_in_place(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::Heading { inlines, .. } => {
                hard_breaks_in_inlines(inlines)
            }
            Block::Quote(inner) => hard_breaks_in_place(inner),
            Block::List { items, .. } => items.iter_mut().for_each(|item| hard_breaks_in_place(item)),
            Block::Table { header, rows, .. } => {
                header.iter_mut().for_each(hard_breaks_in_inlines);
                rows.iter_mut().for_each(|row| row.iter_mut().for_each(hard_breaks_in_inlines));
            }
            Block::FootnoteDefinition { blocks: inner, .. } => hard_breaks_in_place(inner),
            _ => {}
        }
    }
}

/// 源码里 `\(`…`\)`、`\[...\]` 定界符的数学。pulldown 把 `\(` 当转义括号，事件文本里反斜杠已经
/// 被吃掉，靠"文本节点源码区间的前一字节是反斜杠"认出定界符；公式内容取源码原文（LaTeX 的
/// `\%` 这类转义原样保留）。`\(...\)` 在一个节点内（行内公式），`\[...\]` 可以跨节点跨行
/// （块级公式，整段只有它时按块级排版）。pulldown-cmark 只认 `$`，这里补齐 OpenIDEA 那套写法。
fn math_brackets_in_place(blocks: &mut [Block], source: &str) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::Heading { inlines, .. } => {
                math_brackets_in_inlines(inlines, source)
            }
            Block::Quote(inner) => math_brackets_in_place(inner, source),
            Block::List { items, .. } => {
                items.iter_mut().for_each(|item| math_brackets_in_place(item, source))
            }
            Block::Table { header, rows, .. } => {
                header.iter_mut().for_each(|cell| math_brackets_in_inlines(cell, source));
                rows.iter_mut().for_each(|row| row.iter_mut().for_each(|cell| math_brackets_in_inlines(cell, source)));
            }
            Block::FootnoteDefinition { blocks: inner, .. } => math_brackets_in_place(inner, source),
            _ => {}
        }
    }
}

/// 源码字节偏移 → 节点显示串 `s` 的字节偏移。span 里每个转义序列 `\X`（反斜杠+ASCII 标点）
/// 在源码里占 2 字节、在 pulldown 给的 `s` 里只占 1 字节（X 本身），两者不能按差值换算，
/// 得逐字符走。对不上（越界或切在多字节字符中间）返回 `None`，调用方放弃尾段。
fn s_offset_of(source: &str, span_start: usize, s: &str, src_pos: usize) -> Option<usize> {
    let mut si = 0usize;
    let mut p = span_start;
    while p < src_pos {
        let ch = source[p..].chars().next()?;
        if ch == '\\' {
            let next = source[p + 1..].chars().next()?;
            if next.is_ascii_punctuation() {
                si += next.len_utf8();
                p += 1 + next.len_utf8();
                continue;
            }
        }
        si += ch.len_utf8();
        p += ch.len_utf8();
    }
    (p == src_pos && si <= s.len() && s.is_char_boundary(si)).then_some(si)
}

/// 起点定界符：节点源码区间开头是被转义的 `(` 或 `[`。返回（配对的终点字符，内容的源码起点）。
fn bracket_opener(inline: &Inline, source: &str) -> Option<(char, usize)> {
    let Inline::Text(text) = inline else { return None };
    let range = text.src.as_ref()?;
    let start = range.start;
    let first = source[start..].chars().next()?;
    let pair = match first {
        '(' => ')',
        '[' => ']',
        _ => return None,
    };
    (start > 0 && source.as_bytes()[start - 1] == b'\\').then_some((pair, start + first.len_utf8()))
}

/// 在 `range`（源码区间）里找被转义的 `pair`：返回（内容终点 = 反斜杠的位置，终点字符之后的字节）。
fn escaped_closer(source: &str, range: Range<usize>, pair: char) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let pair_bytes = pair.len_utf8();
    let mut at = range.start + 1;
    while at + pair_bytes <= range.end {
        if bytes[at] == b'\\' {
            // 反斜杠后面正好是配对字符才算终点；其余跳过反斜杠和它后面的字符
            if source[at + 1..].starts_with(pair) {
                return Some((at, at + 1 + pair_bytes));
            }
            at += 1 + source[at + 1..].chars().next()?.len_utf8();
            continue;
        }
        at += 1;
    }
    None
}

/// 把 `\(...\)` / `\[...\]` 折成行内公式。内容取源码原文，显示文本包上 `$` / `$$`。
fn math_brackets_in_inlines(inlines: &mut Vec<Inline>, source: &str) {
    let candidate = inlines.iter().any(|inline| match inline {
        Inline::Text(text) => text.src.clone().map_or(false, |r| {
            r.start > 0
                && matches!(source[r.start..].chars().next(), Some('(' | '['))
                && source.as_bytes()[r.start - 1] == b'\\'
        }),
        _ => false,
    });
    if !candidate {
        return;
    }
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    let mut ix = 0usize;
    while ix < inlines.len() {
        // 起点定界符：`开括号` 前一字节是反斜杠，内容从括号之后开始
        let Some((pair, content_start)) = bracket_opener(&inlines[ix], source) else {
            out.push(inlines[ix].clone());
            ix += 1;
            continue;
        };
        let Inline::Text(text) = &inlines[ix] else { unreachable!("bracket_opener 只认 Text") };
        let node_range = text.src.clone().unwrap_or(0..0);
        let open_backslash = node_range.start - 1;
        // 先看终点是否在同一个节点里
        if let Some((content_end, after_close)) = escaped_closer(source, node_range.clone(), pair) {
            let content = &source[content_start..content_end];
            let framing = if pair == ')' { ("$", "$") } else { ("$$", "$$") };
            let src_range = open_backslash..after_close;
            // 终点之后的显示文本：源码偏移要按转义序列折算成 s 的偏移（转义在 s 里只占 1 字节）
            let tail_src = after_close..node_range.end;
            out.push(Inline::Math(Text::new(format!("{}{}{}", framing.0, content, framing.1), Some(src_range))));
            if let Some(skip) = s_offset_of(source, node_range.start, &text.s, after_close) {
                let tail_text = &text.s[skip..];
                if !tail_text.is_empty() {
                    out.push(Inline::Text(Text::new(tail_text.to_string(), Some(tail_src))));
                }
            }
            ix += 1;
            continue;
        }
        // 跨节点（`\[...\]` 跨行，`\(...\)` 被 pulldown 切开）：终点是"源码区间开头那个配对字符
        // 前面带反斜杠"的文本节点；中间的内容节点跳过继续找，遇到强调/图片这类节点就放弃
        let mut end = None;
        for probe in ix + 1..inlines.len() {
            match &inlines[probe] {
                Inline::Text(t) => {
                    let is_closer_head = t.src.clone().map_or(false, |r| {
                        r.start > 0
                            && source[r.start..].starts_with(pair)
                            && source.as_bytes()[r.start - 1] == b'\\'
                    });
                    if is_closer_head {
                        let r = t.src.clone().unwrap_or(0..0);
                        // span 从配对字符本身开始(反斜杠在 span 外):内容到反斜杠为止,
                        // 终点之后是配对字符的长度
                        end = Some((probe, r.start - 1, r.start + pair.len_utf8()));
                    }
                }
                _ => break,
            }
            if end.is_some() {
                break;
            }
        }
        let Some((end_ix, content_end, after_close)) = end else {
            out.push(inlines[ix].clone());
            ix += 1;
            continue;
        };
        // 内容含中间节点的换行：直接切源码
        let content = source[content_start..content_end].to_string();
        let src_range = open_backslash..after_close;
        let framing = if pair == ')' { ("$", "$") } else { ("$$", "$$") };
        out.push(Inline::Math(Text::new(format!("{}{}{}", framing.0, content, framing.1), Some(src_range))));
        // 终点节点的剩余文本（`\]` 自成节点时它没有剩余）；源码偏移按转义折算成 s 偏移
        if let Inline::Text(t) = &inlines[end_ix] {
            let r = t.src.clone().unwrap_or(0..0);
            if after_close < r.end
                && let Some(skip) = s_offset_of(source, r.start, &t.s, after_close)
            {
                let tail_text = &t.s[skip..];
                if !tail_text.is_empty() {
                    out.push(Inline::Text(Text::new(tail_text.to_string(), Some(after_close..r.end))));
                }
            }
        }
        ix = end_ix + 1;
    }
    *inlines = out;
}

/// 闭合 `$` 之后紧跟数字的行内公式还原成文字：`$5-$10` 是价格区间不是数学
/// （pulldown 只挡了 `$5 and $10` 这种中间有空白的）。导出侧用同一判定（`currency_math_at`）。
fn currency_guard_in_place(blocks: &mut [Block], source: &str) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::Heading { inlines, .. } => {
                for inline in inlines.iter_mut() {
                    if let Inline::Math(t) = inline
                        && !t.s.starts_with("$$")
                        && t.src.clone().is_some_and(|r| currency_math_at(source, r.end))
                    {
                        *inline = Inline::Text(t.clone());
                    }
                }
            }
            Block::Quote(inner) => currency_guard_in_place(inner, source),
            Block::List { items, .. } => {
                items.iter_mut().for_each(|item| currency_guard_in_place(item, source))
            }
            Block::Table { header, rows, .. } => {
                let mut fix = |inlines: &mut Vec<Inline>| {
                    for inline in inlines.iter_mut() {
                        if let Inline::Math(t) = inline
                            && !t.s.starts_with("$$")
                            && t.src.clone().is_some_and(|r| currency_math_at(source, r.end))
                        {
                            *inline = Inline::Text(t.clone());
                        }
                    }
                };
                header.iter_mut().for_each(fix);
                rows.iter_mut().for_each(|row| row.iter_mut().for_each(&mut fix));
            }
            Block::FootnoteDefinition { blocks: inner, .. } => currency_guard_in_place(inner, source),
            _ => {}
        }
    }
}

/// `after_content` 是行内公式的内容终点（屏幕侧是闭合 `$` 之后，导出侧的事件区间是闭合 `$`
/// 之前），跳过一个 `$` 再看：下一个字符是数字就当货币文字。
pub(crate) fn currency_math_at(source: &str, after_content: usize) -> bool {
    source
        .get(after_content..)
        .and_then(|rest| Some(rest.strip_prefix('$').unwrap_or(rest)))
        .is_some_and(|next| next.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

/// ```math 围栏的内容行区间：跳过开头围栏行，到结尾围栏行之前。
fn math_fence_content_span(source: &str, span: Range<usize>) -> Range<usize> {
    let block = source.get(span.start..span.end).unwrap_or("");
    let start = span.start + block.find('\n').map_or(0, |at| at + 1);
    let end = span.start + block.rfind("```").unwrap_or(block.len());
    start..end.max(start)
}

/// 公式（带定界符）的源码原文去掉定界符：`$…$`、`$$…$$`、`\(...\)`、`\[...\]`、```math 的内容都适用。
pub fn strip_math_delimiters(raw: &str) -> &str {
    let s = raw.trim();
    let s = s.strip_prefix("$$").or_else(|| s.strip_prefix('$')).unwrap_or(s);
    let s = s.strip_suffix("$$").or_else(|| s.strip_suffix('$')).unwrap_or(s);
    let s = s.strip_prefix(r"\[").or_else(|| s.strip_prefix(r"\(")).unwrap_or(s);
    let s = s.strip_suffix(r"\]").or_else(|| s.strip_suffix(r"\)")).unwrap_or(s);
    s.trim()
}

fn hard_breaks_in_inlines(inlines: &mut Vec<Inline>) {    if !inlines.iter().any(|inline| match inline {
        Inline::Text(t) => t.s.contains('<'),
        _ => false,
    }) {
        return;
    }
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    // 刚改写过硬换行：紧随其后的软换行（源码换行折成的空格）不再保留
    let mut after_break = false;
    for inline in std::mem::take(inlines) {
        if after_break && matches!(&inline, Inline::Text(t) if t.s.chars().all(char::is_whitespace)) {
            continue;
        }
        after_break = false;
        match inline {
            Inline::Text(text) => {
                // 相邻文本先并起来（pulldown 会把 `a<br>b` 拆成几个节点），`src` 不相接的不并
                let append = |out: &mut Vec<Inline>, text: Text| {
                    if let Some(Inline::Text(prev)) = out.last_mut()
                        && merge_text(prev, &text)
                    {
                        return;
                    }
                    out.push(Inline::Text(text));
                };
                let mut rest: &str = &text;
                let base = text.src.clone();
                let mut consumed = 0usize;
                while let Some(at) = rest.find('<') {
                    let tag_end = rest[at..].find('>').map(|end| at + end + 1);
                    let Some(tag_end) = tag_end else { break };
                    let tag = &rest[at..tag_end];
                    if matches!(crate::export::inline_tag(tag), crate::export::InlineTag::Break) {
                        // `<` 之前的文字（去掉紧跟着的空格）先落进去
                        let head = &rest[..at];
                        let head = head.strip_suffix(' ').unwrap_or(head);
                        if !head.is_empty() {
                            let src = base.clone().map(|r| r.start + consumed..r.start + consumed + head.len());
                            append(&mut out, Text::new(head.to_string(), src));
                        }
                        // 换行符的源码区间取标签本身
                        let src = base.clone().map(|r| r.start + consumed + at..r.start + consumed + tag_end);
                        out.push(Inline::Text(Text::new("\n".to_string(), src)));
                        after_break = true;
                        // 标签后面同一行/下一行的行首空白按 HTML 语义折叠掉
                        let after = rest[tag_end..].trim_start();
                        consumed += tag_end + (rest[tag_end..].len() - after.len());
                        rest = after;
                    } else {
                        let head = &rest[..tag_end];
                        let src = base.clone().map(|r| r.start + consumed..r.start + consumed + head.len());
                        append(&mut out, Text::new(head.to_string(), src));
                        consumed += tag_end;
                        rest = &rest[tag_end..];
                    }
                }
                if !rest.is_empty() {
                    let src = base.clone().map(|r| r.start + consumed..r.start + consumed + rest.len());
                    append(&mut out, Text::new(rest.to_string(), src));
                }
            }
            Inline::Strong(children) => {
                let mut children = children;
                hard_breaks_in_inlines(&mut children);
                out.push(Inline::Strong(children));
            }
            Inline::Emphasis(children) => {
                let mut children = children;
                hard_breaks_in_inlines(&mut children);
                out.push(Inline::Emphasis(children));
            }
            Inline::Strikethrough(children) => {
                let mut children = children;
                hard_breaks_in_inlines(&mut children);
                out.push(Inline::Strikethrough(children));
            }
            Inline::Link { url, children } => {
                let mut children = children;
                hard_breaks_in_inlines(&mut children);
                out.push(Inline::Link { url, children });
            }
            other => out.push(other),
        }
    }
    // 末尾的换行标记不算内容：`行尾<br>` 不多出一行
    while matches!(out.last(), Some(Inline::Text(t)) if t.s == "\n") {
        out.pop();
    }
    *inlines = out;
}

/// 把行内文本里的 Obsidian 双链图片嵌入 `![[目标]]` 改写为图片元素。
/// pulldown-cmark 不认识这个语法，它只会以纯文本形式流出。
fn rewrite_wikilink_embeds(blocks: &mut [Block]) {
    for block in blocks {
        match block {
            Block::Paragraph(inlines) | Block::Heading { inlines, .. } => {
                rewrite_wikilink_in_inlines(inlines)
            }
            Block::Quote(inner) => rewrite_wikilink_embeds(inner),
            Block::List { items, .. } => {
                items.iter_mut().for_each(|item| rewrite_wikilink_embeds(item))
            }
            _ => {}
        }
    }
}

fn rewrite_wikilink_in_inlines(inlines: &mut Vec<Inline>) {
    if !may_embed(inlines) {
        merge_text_in_place(inlines);
        return;
    }
    // pulldown 会把 `![[目标]]` 拆成 "!"/"["/"目标"/"]"/"]" 多个文本节点，
    // 先合并相邻 Text 节点才能让 contains 检查命中
    let mut merged: Vec<Inline> = Vec::with_capacity(inlines.len());
    for inline in std::mem::take(inlines) {
        match inline {
            Inline::Text(t) => {
                let merged_in = match merged.last_mut() {
                    Some(Inline::Text(prev)) => merge_text(prev, &t),
                    _ => false,
                };
                if !merged_in {
                    merged.push(Inline::Text(t));
                }
            }
            other => merged.push(other),
        }
    }

    let mut rewritten = Vec::with_capacity(merged.len());
    for inline in std::mem::take(&mut merged) {
        match inline {
            Inline::Text(text) if text.contains("![[") => {
                rewritten.extend(split_wikilink_text(&text));
            }
            Inline::Text(text) => rewritten.push(Inline::Text(text)),
            Inline::Strong(c) => {
                let mut c = c;
                rewrite_wikilink_in_inlines(&mut c);
                rewritten.push(Inline::Strong(c));
            }
            Inline::Emphasis(c) => {
                let mut c = c;
                rewrite_wikilink_in_inlines(&mut c);
                rewritten.push(Inline::Emphasis(c));
            }
            Inline::Strikethrough(c) => {
                let mut c = c;
                rewrite_wikilink_in_inlines(&mut c);
                rewritten.push(Inline::Strikethrough(c));
            }
            Inline::Link { url, children } => {
                let mut children = children;
                rewrite_wikilink_in_inlines(&mut children);
                rewritten.push(Inline::Link { url, children });
            }
            other => rewritten.push(other),
        }
    }
    *inlines = rewritten;
}

/// 行内树里有没有 `![[` 的起点：只有文本节点带 `[` 才有可能，有的话要沿嵌套继续找。
fn may_embed(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(text) => text.contains('['),
        Inline::Strong(children) | Inline::Emphasis(children) | Inline::Strikethrough(children) => may_embed(children),
        Inline::Link { children, .. } => may_embed(children),
        _ => false,
    })
}

/// 原地合并首尾相接的文本节点（沿嵌套递归）并把向量收缩到实际长度，
/// 结果与下面重建的那条路径相同，只是不重新分配。
fn merge_text_in_place(inlines: &mut Vec<Inline>) {
    let mut ix = 0;
    while ix + 1 < inlines.len() {
        let (head, tail) = inlines.split_at_mut(ix + 1);
        let merged = match (head.last_mut(), tail.first()) {
            (Some(Inline::Text(prev)), Some(Inline::Text(next))) => merge_text(prev, next),
            _ => false,
        };
        if merged {
            inlines.remove(ix + 1);
        } else {
            ix += 1;
        }
    }
    inlines.shrink_to_fit();
    for inline in inlines.iter_mut() {
        match inline {
            Inline::Strong(children) | Inline::Emphasis(children) | Inline::Strikethrough(children) => {
                merge_text_in_place(children)
            }
            Inline::Link { children, .. } => merge_text_in_place(children),
            _ => {}
        }
    }
}

/// 把后一个文本节点并进前一个，返回是否并入。只有两个节点在源码里首尾相接才并：
/// 中间隔着语法符号(比如没配对的 `**`)的不并，并了就对应不上源码位置。
fn merge_text(prev: &mut Text, next: &Text) -> bool {
    match (prev.src.clone(), &next.src) {
        (Some(a), Some(b)) if a.end == b.start => prev.src = Some(a.start..b.end),
        (None, None) => {}
        _ => return false,
    }
    prev.s.push_str(&next.s);
    true
}

/// 把含 `![[目标]]`（可带 `|说明`）的文本拆成 文本 + 图片 混合序列。
/// 拆不出完整 `]]` 或不是图片语法的部分保持原文本。各片段的源码区间按原节点的区间推算。
fn split_wikilink_text(text: &Text) -> Vec<Inline> {
    let base = text.src.clone();
    let sub = |a: usize, b: usize| base.clone().map(|r| r.start + a..r.start + b);
    let plain = |s: &str, a: usize| Inline::Text(Text::new(s, sub(a, a + s.len())));
    let src: &str = text;
    let mut out: Vec<Inline> = Vec::new();
    // `rest` 在 `src` 里的起点
    let mut rest_start = 0usize;
    let mut rest = src;
    loop {
        let Some(at) = rest.find("![[") else {
            if !rest.is_empty() {
                out.push(plain(rest, rest_start));
            }
            break;
        };
        let after_marker = &rest[at + 3..];
        let Some(end) = after_marker.find("]]") else {
            out.push(plain(rest, rest_start));
            break;
        };
        if at > 0 {
            out.push(plain(&rest[..at], rest_start));
        }
        let inner = &after_marker[..end];
        // 目标可带 `|说明`；说明作为占位/alt 文本
        // `|说明` 或 `|宽度`（纯数字是 Obsidian 的缩放参数，忽略，alt 用目标名）
        let (target, alt) = match inner.split_once('|') {
            Some((t, note)) => {
                let target = t.trim().to_string();
                let note = note.trim();
                let alt = if note.is_empty() || note.chars().all(|c| c.is_ascii_digit()) {
                    target.clone()
                } else {
                    note.to_string()
                };
                (target, alt)
            }
            None => (inner.trim().to_string(), inner.trim().to_string()),
        };
        out.push(Inline::Image {
            alt: Text::new(alt, sub(rest_start + at, rest_start + at + 3 + end + 2)),
            url: target,
        });
        rest = &after_marker[end + 2..];
        rest_start += at + 3 + end + 2;
    }
    out
}

/// 栈帧：一个正在构建中的开标签。
enum Frame {
    Paragraph(Vec<Inline>),
    Heading { level: u8, inlines: Vec<Inline> },
    Quote(Vec<Block>),
    CodeBlock { lang: Option<String>, buf: String },
    HtmlBlock { buf: String },
    List { ordered: bool, start: u64, loose: bool, items: Vec<Vec<Block>> },
    /// 列表项兼任行内容器：紧列表没有段落事件，行内文本直接积累在 inlines 里
    Item { blocks: Vec<Block>, inlines: Vec<Inline> },
    Table {
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
        row: Vec<Vec<Inline>>,
        cell: Vec<Inline>,
        in_head: bool,
        /// 当前行各格的源码区间,与 `row` 逐格对应。
        spans: Vec<Range<usize>>,
        header_spans: Vec<Range<usize>>,
        row_spans: Vec<Vec<Range<usize>>>,
    },
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Strikethrough(Vec<Inline>),
    Link { url: String, children: Vec<Inline> },
    Image { alt: String, url: String },
    Metadata,
    FootnoteDefinition { label: String, blocks: Vec<Block> },
}

/// End 事件：从栈里弹出对应帧，折叠成 Block/Inline 挂到上层。`span` 是该 End 事件的源码区间。
fn finish_tag(tag_end: TagEnd, span: Range<usize>, stack: &mut Vec<Frame>, document: &mut Vec<Block>, source: &str) {
    match tag_end {
        TagEnd::Paragraph => {
            if let Some(Frame::Paragraph(inlines)) = stack.pop() {
                push_block(Block::Paragraph(compact(inlines)), stack, document);
            }
        }
        TagEnd::Heading(_) => {
            if let Some(Frame::Heading { level, inlines }) = stack.pop() {
                push_block(Block::Heading { level, inlines: compact(inlines) }, stack, document);
            }
        }
        TagEnd::BlockQuote(_) => {
            if let Some(Frame::Quote(blocks)) = stack.pop() {
                push_block(Block::Quote(blocks), stack, document);
            }
        }
        TagEnd::CodeBlock => {
            if let Some(Frame::CodeBlock { lang, buf }) = stack.pop() {
                // ```math 围栏是块级公式（内容行是 LaTeX 源码），不是代码块
                if lang.as_deref() == Some("math") {
                    let content = math_fence_content_span(source, span);
                    push_block(
                        Block::Math(Text::new(format!("$$\n{buf}$$"), Some(content))),
                        stack,
                        document,
                    );
                } else {
                    let lines = buf.lines().map(str::to_string).collect();
                    push_block(Block::Code { lang, lines }, stack, document);
                }
            }
        }
        TagEnd::HtmlBlock => {
            if let Some(Frame::HtmlBlock { buf }) = stack.pop() {
                push_block(Block::RawHtml(buf), stack, document);
            }
        }
        // pulldown 0.13 的这个布尔值表示"是否有序",不表达松紧;松紧在 push_block 里按结构判定
        TagEnd::List(_) => {
            if let Some(Frame::List { ordered, start, loose, items }) = stack.pop() {
                push_block(Block::List { ordered, start, tight: !loose, items }, stack, document);
            }
        }
        TagEnd::Item => {
            if let Some(Frame::Item { mut blocks, inlines }) = stack.pop() {
                // 先积累的行内文本折叠成段落在前，块级（嵌套列表等）在后
                if !inlines.is_empty() {
                    blocks.insert(0, Block::Paragraph(compact(inlines)));
                }
                match stack.last_mut() {
                    Some(Frame::List { items, .. }) => items.push(blocks),
                    _ => blocks.into_iter().for_each(|b| push_block(b, stack, document)),
                }
            }
        }
        TagEnd::Table => {
            if let Some(Frame::Table {
                mut header,
                mut rows,
                mut row,
                cell,
                in_head: _,
                mut spans,
                mut header_spans,
                mut row_spans,
            }) = stack.pop()
            {
                // 容错：最后未闭合的行/单元格内容并入结果，避免丢文本。
                if !cell.is_empty() {
                    if let Some(last) = row.last_mut() {
                        last.extend(cell);
                    }
                }
                // 没等到结束事件的那一格不在行里,区间也不留
                spans.truncate(row.len());
                if !row.is_empty() {
                    if header.is_empty() && rows.is_empty() {
                        header = row;
                        header_spans = spans;
                    } else {
                        rows.push(row);
                        row_spans.push(spans);
                    }
                }
                push_block(
                    Block::Table {
                        header: compact(header),
                        rows: compact(rows),
                        cells: Box::new(TableCells { header: header_spans, rows: row_spans }),
                    },
                    stack,
                    document,
                );
            }
        }
        TagEnd::TableHead => {
            if let Some(Frame::Table { header, row, in_head, spans, header_spans, .. }) = stack.last_mut() {
                *header = std::mem::take(row);
                *header_spans = std::mem::take(spans);
                *in_head = false;
            }
        }
        TagEnd::TableRow => {
            if let Some(Frame::Table { rows, row, spans, row_spans, .. }) = stack.last_mut() {
                let finished = std::mem::take(row);
                spans.truncate(finished.len());
                rows.push(finished);
                row_spans.push(std::mem::take(spans));
            }
        }
        TagEnd::TableCell => {
            if let Some(Frame::Table { row, cell, .. }) = stack.last_mut() {
                row.push(compact(std::mem::take(cell)));
            }
        }
        TagEnd::Emphasis => {
            if let Some(Frame::Emphasis(children)) = stack.pop() {
                push_inline(Inline::Emphasis(compact(children)), stack);
            }
        }
        TagEnd::Strong => {
            if let Some(Frame::Strong(children)) = stack.pop() {
                push_inline(Inline::Strong(compact(children)), stack);
            }
        }
        TagEnd::Strikethrough => {
            if let Some(Frame::Strikethrough(children)) = stack.pop() {
                push_inline(Inline::Strikethrough(compact(children)), stack);
            }
        }
        TagEnd::Link { .. } => {
            if let Some(Frame::Link { url, children }) = stack.pop() {
                push_inline(Inline::Link { url, children: compact(children) }, stack);
            }
        }
        TagEnd::Image => {
            if let Some(Frame::Image { alt, url }) = stack.pop() {
                // End 事件的区间覆盖整段 `![alt](url)` 语法
                push_inline(Inline::Image { alt: Text::new(alt, Some(span)), url }, stack);
            }
        }
        TagEnd::MetadataBlock(_) => {
            stack.pop();
        }
        TagEnd::FootnoteDefinition => {
            if let Some(Frame::FootnoteDefinition { label, blocks }) = stack.pop() {
                push_block(Block::FootnoteDefinition { label, blocks }, stack, document);
            }
        }
        _ => {}
    }
}

/// 向量按实际长度收尾。解析时逐个 push，首个容量就是 4：单行内的段落、单元格、链接文字
/// 白占几倍内存，长文档里这样的向量有几万个。
fn compact<T>(mut items: Vec<T>) -> Vec<T> {
    items.shrink_to_fit();
    items
}

/// 行内内容放入最内层的行内容器（含兼任行内容器的列表项）。
fn push_inline(inline: Inline, stack: &mut [Frame]) {
    for frame in stack.iter_mut().rev() {
        match frame {
            Frame::Paragraph(inlines)
            | Frame::Emphasis(inlines)
            | Frame::Strong(inlines)
            | Frame::Strikethrough(inlines) => {
                inlines.push(inline);
                return;
            }
            Frame::Heading { inlines, .. } => {
                inlines.push(inline);
                return;
            }
            Frame::Item { inlines, .. } => {
                inlines.push(inline);
                return;
            }
            Frame::Link { children, .. } => {
                children.push(inline);
                return;
            }
            Frame::Image { alt, .. } => {
                if let Inline::Text(text) = &inline {
                    alt.push_str(text);
                }
                return;
            }
            Frame::Table { cell, .. } => {
                cell.push(inline);
                return;
            }
            _ => {}
        }
    }
}

/// 块级内容放入最内层的块容器（引用/列表项），没有则直接放文档根。
fn push_block(block: Block, stack: &mut [Frame], document: &mut Vec<Block>) {
    let Some(target) = stack.iter().rposition(|frame| {
        matches!(frame, Frame::Quote(_) | Frame::Item { .. } | Frame::FootnoteDefinition { .. })
    }) else {
        document.push(block);
        return;
    };
    // 紧列表的项只有行内内容;带段落标签说明项之间有空行(松列表)
    if matches!(stack[target], Frame::Item { .. }) && matches!(block, Block::Paragraph(_)) {
        for frame in stack[..target].iter_mut().rev() {
            if let Frame::List { loose, .. } = frame {
                *loose = true;
                break;
            }
        }
    }
    match &mut stack[target] {
        Frame::Quote(blocks) | Frame::Item { blocks, .. } => blocks.push(block),
        Frame::FootnoteDefinition { blocks, .. } => blocks.push(block),
        _ => unreachable!("target 只会是引用、列表项或脚注定义"),
    }
}

/// 流结束后未闭合的帧（截断的表格/列表等）尽量折叠，不丢内容。
fn drain_frames(stack: &mut Vec<Frame>) -> Vec<Block> {
    let mut blocks = Vec::new();
    while let Some(frame) = stack.pop() {
        match frame {
            Frame::Paragraph(inlines) => blocks.push(Block::Paragraph(inlines)),
            Frame::Heading { level, inlines } => blocks.push(Block::Heading { level, inlines }),
            Frame::Quote(inner) => blocks.push(Block::Quote(inner)),
            Frame::CodeBlock { lang, buf } => blocks.push(Block::Code {
                lang,
                lines: buf.lines().map(str::to_string).collect(),
            }),
            Frame::HtmlBlock { buf } => blocks.push(Block::RawHtml(buf)),
            Frame::FootnoteDefinition { label, blocks: body } => {
                blocks.push(Block::FootnoteDefinition { label, blocks: body })
            }

            Frame::List { ordered, start, loose, items } => {
                blocks.push(Block::List { ordered, start, tight: !loose, items })
            }
            Frame::Item { blocks: mut item_blocks, inlines } => {
                if !inlines.is_empty() {
                    item_blocks.insert(0, Block::Paragraph(inlines));
                }
                blocks.append(&mut item_blocks);
            }
            Frame::Table { header, mut rows, mut row, cell, in_head: _, mut spans, header_spans, mut row_spans } => {
                if !cell.is_empty() {
                    row.push(cell);
                }
                spans.truncate(row.len());
                if !row.is_empty() {
                    rows.push(row);
                    row_spans.push(spans);
                }
                blocks.push(Block::Table {
                    header: compact(header),
                    rows: compact(rows),
                    cells: Box::new(TableCells { header: header_spans, rows: row_spans }),
                });
            }
            Frame::Emphasis(c) => blocks.push(Block::Paragraph(vec![Inline::Emphasis(c)])),
            Frame::Strong(c) => blocks.push(Block::Paragraph(vec![Inline::Strong(c)])),
            Frame::Strikethrough(c) => blocks.push(Block::Paragraph(vec![Inline::Strikethrough(c)])),
            Frame::Link { url, children } => {
                blocks.push(Block::Paragraph(vec![Inline::Link { url, children }]))
            }
            Frame::Image { alt, url } => {
                blocks.push(Block::Paragraph(vec![Inline::Image { alt: alt.into(), url }]))
            }
            Frame::Metadata => {}
        }
    }
    blocks.reverse();
    blocks
}

/// 把行内树压平成纯文本（用于字数统计与测试）。
pub fn flatten_inlines(inlines: &[Inline]) -> String {
    let mut out = String::new();
    fn walk(inlines: &[Inline], out: &mut String) {
        for inline in inlines {
            match inline {
                Inline::Text(t) => out.push_str(t),
                Inline::Code(c) => out.push_str(c),
                Inline::Strong(c) | Inline::Emphasis(c) | Inline::Strikethrough(c) => walk(c, out),
                Inline::Link { children, .. } => walk(children, out),
                Inline::Image { alt, .. } => out.push_str(&tr!("[图片:{}]", alt)),
                Inline::FootnoteRef(label) => {
                    out.push_str("[^");
                    out.push_str(label);
                    out.push(']');
                }
                // 公式给线性文本：目录标题、纯文本复制里读得懂
                Inline::Math(text) => out.push_str(&crate::math::linear(inline_math_source(&text.s))),
            }
        }
    }
    walk(inlines, &mut out);
    out
}

// ──────────────────── 高度表(滚动条坐标系) ────────────────────
//
// 变高虚拟化列表拿不到精确总高度(全量测量会把所有条目加载进内存,大文档内存暴涨),
// 运行时按"平均高度"估算又会让滑块长度随滚动位置伸缩。做法:打开文档时按排版度量
// 一次性算出每块高度,生成恒定高度表,滚动条全程基于它。
//
// 折行数由调用方注入:默认按字符宽度估算;渲染层可以传入基于真实字体整形的计数器,
// 与实际绘制逐行一致。两种方式共用这里的块结构高度(边距/行高/内边距),
// 数值全部取自 Metrics。

use crate::image::ImageBox;
use crate::metrics::{heading_spec, Metrics, BORDER};

/// 折行计数器:行内内容 + 字号(px) + 可用宽度(px) → 折行后的行数。
pub type LineCounter<'a> = &'a dyn Fn(&[Inline], f32, f32) -> f32;

/// 图片尺寸回调:文档里的图片地址 → 版面区域(渲染层用同一个回调,两边高度一致)。
pub type ImageSizer<'a> = &'a dyn Fn(&str) -> ImageBox;

/// 公式尺寸回调:带定界符的原文 + 可用宽度 → 整块的内容高度(px)。
/// 还没排出来返回 None(调用方按源码文字折行估算);排出来的是公式高度,排不出来的是源码行数加错误提示。
pub type MathSizer<'a> = &'a dyn Fn(&str, f32, &Metrics) -> Option<f32>;

/// 估算块高度需要的三个外部输入:折行计数、图片尺寸、公式尺寸。
#[derive(Clone, Copy)]
pub struct Sizer<'a> {
    pub lines: LineCounter<'a>,
    pub image: ImageSizer<'a>,
    pub math: MathSizer<'a>,
}

impl<'a> Sizer<'a> {
    /// 只提供折行计数,图片一律按说明框算、公式一律按源码算(手头没有这些信息的场合)。
    pub fn with_lines(lines: LineCounter<'a>) -> Self {
        Self { lines, image: &|_| ImageBox::Note, math: &|_, _, _| None }
    }

    /// 按字符宽度估算折行。
    pub fn estimated() -> Self {
        Self::with_lines(&|inlines, font_px, width| est_line_count(inlines, font_px, width))
    }
}

/// 估算上下文:首块无上边距;上一个兄弟块自带下边距时,本块上边距要扣掉它。
#[derive(Clone, Copy)]
struct EstCtx {
    first: bool,
    prev_gap: bool,
    /// 在引用/列表项内部:块自己不留下边距,间距由后一块的上边距提供。
    in_container: bool,
}

fn est_margins(ctx: EstCtx, m: &Metrics, space_above: f32) -> (f32, f32) {
    let mt = if ctx.first {
        0.0
    } else if ctx.prev_gap {
        (space_above - m.gap()).max(0.0)
    } else {
        space_above
    };
    (mt, if ctx.in_container { 0.0 } else { m.gap() })
}

/// 有序列表最大序号的位数(决定标记列宽度)。
pub fn marker_digits(ordered: bool, start: u64, item_count: usize) -> usize {
    if ordered {
        (start + item_count.saturating_sub(1) as u64).to_string().len()
    } else {
        1
    }
}

/// 段落里只有一条 `$$…$$`（整段是独立成块的公式）时返回带定界符的原文。
/// 夹在文字中间的 `$$…$$` 已在解析后拆成独立的公式块；段落尾部全是 `<br>` 折出的
/// 换行（外加空白）不算正文，`…$$<br>` 也按整块公式算。
pub fn display_math(inlines: &[Inline]) -> Option<&Text> {
    let math = match inlines {
        [Inline::Math(text)] => text,
        [Inline::Math(text), .., Inline::Text(trailing)] if is_blank_breaks(&trailing.s) => text,
        _ => return None,
    };
    math.s.starts_with("$$").then_some(math)
}

/// 全是换行与空白的文本：`<br>` 改写出的硬换行标记。
fn is_blank_breaks(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c == '\n' || c.is_whitespace())
}

/// `$…$`、`$$…$$` 里的 LaTeX 源码(去掉定界符)。
pub fn inline_math_source(text: &str) -> &str {
    text.trim_matches('$').trim()
}

/// `$$…$$` 里的 LaTeX 源码(去掉定界符)。
pub fn math_source(text: &str) -> &str {
    let inner = text.strip_prefix("$$").unwrap_or(text);
    inner.strip_suffix("$$").unwrap_or(inner).trim()
}

/// 含图片的段落高度:每张图片独占一块,其余内容按连续文本段折行,段间隔 gap。
/// 块级公式按 `math` 回调给的高度算(没排出来时也按源码折行)。
pub fn paragraph_height(inlines: &[Inline], m: &Metrics, width: f32, sizer: Sizer) -> f32 {
    let Sizer { lines: count, image, math } = sizer;
    if let Some(height) = display_math(inlines).and_then(|text| math(&text.s, width, m)) {
        return height;
    }
    let mut total = 0.0f32;
    let mut parts = 0usize;
    let mut text: Vec<Inline> = Vec::new();
    let flush = |text: &mut Vec<Inline>, total: &mut f32, parts: &mut usize| {
        if text.is_empty() {
            return;
        }
        if *parts > 0 {
            *total += m.gap();
        }
        *total += count(text, m.em(1.0), width).max(1.0) * m.line();
        *parts += 1;
        text.clear();
    };
    for inline in inlines {
        match inline {
            Inline::Image { url, .. } => {
                flush(&mut text, &mut total, &mut parts);
                if parts > 0 {
                    total += m.gap();
                }
                total += image(url).size(m).1;
                parts += 1;
            }
            // 夹在文字中间的 `$$…$$`（解析后已拆块的残留入口）：按块级公式算高度，
            // 还没排出来时按源码文字折行；`<br>` 折出的换行标记高度为 0
            Inline::Math(t) if t.s.starts_with("$$") => match math(&t.s, width, m) {
                Some(height) => {
                    flush(&mut text, &mut total, &mut parts);
                    if parts > 0 {
                        total += m.gap();
                    }
                    total += height;
                    parts += 1;
                }
                None => text.push(inline.clone()),
            },
            Inline::Text(t) if is_blank_breaks(&t.s) => {}
            other => text.push(other.clone()),
        }
    }
    flush(&mut text, &mut total, &mut parts);
    total
}

fn table_height(
    header: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    m: &Metrics,
    width: f32,
    sizer: Sizer,
) -> f32 {
    let count = sizer.lines;
    let cols = header
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .max(1);
    // 单元格等分宽度;减去左边线和内边距后是文字可用宽度
    let cell_text_w = ((width - 2.0 * BORDER) / cols as f32 - BORDER - 2.0 * m.table_pad_x()).max(1.0);
    let row_h = |cells: &[Vec<Inline>], top_border: bool| {
        let lines = cells
            .iter()
            .map(|cell| count(cell, m.table_font(), cell_text_w).max(1.0))
            .fold(0.0, f32::max);
        lines * m.table_line() + 2.0 * m.table_pad_y() + if top_border { BORDER } else { 0.0 }
    };
    let head = if header.is_empty() { 0.0 } else { row_h(header, false) };
    head + rows
        .iter()
        .enumerate()
        .map(|(ix, row)| row_h(row, ix > 0 || !header.is_empty()))
        .sum::<f32>()
        + 2.0 * BORDER
}

fn est_block_height(block: &Block, m: &Metrics, width: f32, ctx: EstCtx, sizer: Sizer) -> f32 {
    let (count, math) = (sizer.lines, sizer.math);
    match block {
        Block::Heading { level, inlines } => {
            let (mt, mb) = est_margins(ctx, m, m.heading_space_above(*level));
            let border = if heading_spec(*level).border { BORDER } else { 0.0 };
            let lines = count(inlines, m.heading_size(*level), width).max(1.0);
            mt + lines * m.heading_line(*level) + m.heading_pad_bottom(*level) + border + mb
        }
        Block::Paragraph(inlines) => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            mt + paragraph_height(inlines, m, width, sizer) + mb
        }
        Block::Code { lang: Some(lang), lines } if is_mermaid_lang(lang) => {
            // mermaid 块渲染成固定槽位的图,高度与渲染层一致
            let (mt, mb) = est_margins(ctx, m, m.gap());
            mt + 2.0 * BORDER + m.mermaid_height() + mb
        }
        Block::Code { lines, .. } => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            // 代码块不折行(横向滚动),行数就是源码行数;上下各 1px 边框(未选中时透明)
            mt + 2.0 * BORDER + 2.0 * m.code_pad_y() + lines.len().max(1) as f32 * m.code_line() + mb
        }
        Block::Quote(inner) => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            mt + est_blocks_height(inner, m, width - m.quote_pad(), true, sizer) + mb
        }
        Block::Callout { title, body, .. } => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            // 面板:上下边框各 1px,标题行 + 正文;正文宽度和渲染层一样减去左右内边距与边框
            let title_w = width - m.callout_pad() - 2.0 * m.callout_pad_x();
            let title_lines = if title.is_empty() {
                1.0
            } else {
                count(title, m.callout_title_font(), title_w).max(1.0)
            };
            let title_h = title_lines * m.callout_title_line()
                + m.callout_title_pad_y()
                + if body.is_empty() { m.callout_title_pad_y() } else { m.callout_body_pad_top() };
            let body_h =
                est_blocks_height(body, m, width - m.callout_pad() - 2.0 * m.callout_pad_x(), true, sizer);
            mt + 2.0 * BORDER
                + title_h
                + body_h
                + if body.is_empty() { 0.0 } else { m.callout_body_pad_bottom() }
                + mb
        }
        Block::List { ordered, start, tight, items } => {
            let digits = crate::markdown::marker_digits(*ordered, *start, items.len());
            let space_above = if *tight { m.list_item_gap() } else { m.gap() };
            let (mt, mb) = est_margins(ctx, m, space_above);
            let item_w = width - m.list_level_w(digits);
            let mut height = mt;
            for (item_ix, item) in items.iter().enumerate() {
                if item_ix > 0 {
                    height += if *tight { m.list_item_gap() } else { m.gap() };
                }
                height += est_blocks_height(item, m, item_w, true, sizer);
            }
            height + mb
        }
        Block::Table { header, rows, .. } => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            mt + table_height(header, rows, m, width, sizer) + mb
        }
        Block::FootnoteDefinition { blocks, .. } => {
            // 脚注定义体不直接显示在正文流里（文末汇总），正文估算只留一行占位
            let _ = blocks;
            m.gap()
        }
        Block::Math(text) => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            let content = math(&text.s, width, m)
                .unwrap_or_else(|| count(std::slice::from_ref(&Inline::Text(text.clone())), m.code_font(), width).max(1.0) * m.line());
            mt + content + mb
        }
        Block::Rule => {
            let (mt, _) = est_margins(ctx, m, m.rule_space());
            mt + 2.0 + if ctx.in_container { 0.0 } else { m.rule_space() }
        }
        Block::RawHtml(source) => {
            let (mt, mb) = est_margins(ctx, m, m.gap());
            let source = [Inline::Text(html_text(source).into())];
            mt + count(&source, m.html_font(), width).max(1.0) * m.html_line() + mb
        }
    }
}

/// HTML 块实际显示的文本：去掉块尾的换行（否则会多出一个空行）。
pub fn html_text(source: &str) -> &str {
    source.trim_end()
}

fn est_blocks_height(
    blocks: &[Block],
    m: &Metrics,
    width: f32,
    in_container: bool,
    sizer: Sizer,
) -> f32 {
    blocks
        .iter()
        .enumerate()
        .map(|(ix, block)| {
            est_block_height(
                block,
                m,
                width,
                EstCtx { first: ix == 0, prev_gap: !in_container && ix > 0, in_container },
                sizer,
            )
        })
        .sum()
}

// ──────────────────── 字符宽度估算(默认折行计数器) ────────────────────

/// 全宽字符:CJK、假名、谚文、全角符号、emoji。
fn is_wide_char(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x115F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F300..=0x1FAFF
            | 0x20000..=0x3FFFD
    )
}

/// 单个字符的宽度(em)。等宽字体按 0.6em。
fn char_em(c: char, mono: bool) -> f32 {
    if mono {
        return match c {
            '\t' => 2.0,
            c if is_wide_char(c) => 1.0,
            _ => 0.6,
        };
    }
    if c.is_ascii() {
        match c {
            ' ' => 0.26,
            'a'..='z' => 0.5,
            'A'..='Z' => 0.66,
            '0'..='9' => 0.57,
            _ => 0.3,
        }
    } else if is_wide_char(c) {
        1.0
    } else {
        0.65
    }
}

/// 按"硬行"(换行符分隔)累计:总宽度、空格数、西文字符宽度(用于折行损耗)。
/// 单行文本的宽度估算(em)。目录条目单行不折行,用它定内容宽度(横向滚动范围)。
pub fn est_text_em(text: &str) -> f32 {
    text.chars().map(|c| char_em(c, false)).sum()
}

#[derive(Default)]
struct LineAcc {
    lines: Vec<(f32, f32, f32)>,
    cur: (f32, f32, f32),
}

fn walk_width(inlines: &[Inline], mono: bool, acc: &mut LineAcc) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                for c in text.chars() {
                    if c == '\n' {
                        acc.lines.push(std::mem::take(&mut acc.cur));
                        continue;
                    }
                    acc.cur.0 += char_em(c, mono);
                    if c == ' ' || c == '\t' {
                        acc.cur.1 += 1.0;
                    }
                    if c.is_ascii() && !c.is_ascii_whitespace() && !mono {
                        acc.cur.2 += char_em(c, mono);
                    }
                }
            }
            Inline::Code(code) => walk_width(&[Inline::Text(code.clone())], true, acc),
            Inline::Strong(children) | Inline::Emphasis(children) | Inline::Strikethrough(children) => {
                walk_width(children, mono, acc)
            }
            Inline::Link { children, .. } => walk_width(children, mono, acc),
            Inline::Image { alt, .. } => {
                walk_width(&[Inline::Text(tr!("[图片:{}]", alt).into())], mono, acc)
            }
            Inline::FootnoteRef(label) => {
                walk_width(&[Inline::Text(format!("[^{label}]").into())], mono, acc)
            }
            Inline::Math(text) => walk_width(&[Inline::Text(text.clone())], true, acc),
        }
    }
}

/// 各硬行(换行符分隔)的估算宽度(px)。
fn hard_line_widths(inlines: &[Inline], font_px: f32) -> Vec<f32> {
    let mut acc = LineAcc::default();
    walk_width(inlines, false, &mut acc);
    acc.lines.push(acc.cur);
    acc.lines.into_iter().map(|(em, _, _)| em * font_px).collect()
}

/// 估算宽度远小于可用宽度时,每个硬行都必然放得下、不会折行:
/// 返回硬行数,调用方可以跳过真实整形。留 1.35 倍余量给字符宽度估算误差。
pub fn surely_unwrapped(inlines: &[Inline], font_px: f32, width: f32) -> Option<f32> {
    let widths = hard_line_widths(inlines, font_px);
    widths.iter().all(|px| px * 1.35 < width).then(|| widths.len() as f32)
}

/// 折行行数估算:CJK 逐字折行没有损耗;西文按词折行,每个折行处平均浪费半个词
/// (损耗按西文宽度占比折算,中文里夹少量英文时几乎不计)。
pub fn est_line_count(inlines: &[Inline], font_px: f32, width: f32) -> f32 {
    let mut acc = LineAcc::default();
    walk_width(inlines, false, &mut acc);
    acc.lines.push(acc.cur);
    let width = width.max(1.0);
    acc.lines
        .into_iter()
        .map(|(em, spaces, latin_em)| {
            let px = em * font_px;
            if px <= 0.0 {
                return 1.0;
            }
            let n = (px / width).ceil().max(1.0);
            let latin_px = latin_em * font_px;
            let avg_word_px = latin_px / (spaces + 1.0);
            let wasted = (n - 1.0) * (latin_px / px).min(1.0) * avg_word_px * 0.5;
            ((px + wasted) / width).ceil().max(1.0)
        })
        .sum()
}

// ──────────────────── 高度表 ────────────────────

/// 恒定高度表:每块高度 + 前缀和(prefix[i] = 前 i 块高度之和,len = n+1)。
#[derive(Clone)]
pub struct HeightTable {
    pub prefix: Vec<f32>,
    /// 每块的高度(含上下留白)。
    heights: Vec<f32>,
    /// 可滚动的总高度(内容高度 + 文末留白)。
    pub total: f32,
    content_total: f32,
    /// 文末留白(追加在最后一个块之后)。
    pub tail: f32,
}

/// 顶层块在版面里的高度：首块没有上边距，其余块带前距。
pub fn top_block_height(block: &Block, m: &Metrics, width: f32, ix: usize, sizer: Sizer) -> f32 {
    let ctx = EstCtx { first: ix == 0, prev_gap: ix > 0, in_container: false };
    est_block_height(block, m, width, ctx, sizer)
}

impl HeightTable {
    fn build_from(heights: Vec<f32>, tail: f32) -> Self {
        let mut prefix = Vec::with_capacity(heights.len() + 1);
        prefix.push(0.0);
        for h in &heights {
            prefix.push(prefix.last().copied().unwrap_or(0.0) + h);
        }
        let content_total = prefix.last().copied().unwrap_or(0.0);
        Self { prefix, heights, total: content_total + tail, content_total, tail }
    }

    /// 设置文末留白:最后一个章节也能滚到视口顶部。
    pub fn set_tail(&mut self, tail: f32) {
        self.tail = tail;
        self.total = self.content_total + tail;
    }

    /// 表里的条目数。
    pub fn len(&self) -> usize {
        self.heights.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    /// 按字符宽度估算:不依赖字体,任何大小的文档都瞬时完成。
    pub fn estimate(blocks: &[Block], m: &Metrics, width: f32) -> Self {
        Self::build(blocks, m, width, Sizer::estimated())
    }

    /// 按注入的折行计数器与图片尺寸建表。
    pub fn build(blocks: &[Block], m: &Metrics, width: f32, sizer: Sizer) -> Self {
        let heights = blocks.iter().enumerate().map(|(ix, block)| top_block_height(block, m, width, ix, sizer)).collect();
        Self::build_from(heights, 0.0)
    }

    /// 由逐块高度建表（`tail` 是文末留白）。
    pub fn from_heights(heights: Vec<f32>, tail: f32) -> Self {
        Self::build_from(heights, tail)
    }

    /// 只改其中几块的高度（公式排完了、图片尺寸读到了），其余照旧；前缀和重算一遍。
    pub fn with_heights(old: &HeightTable, mut set: impl FnMut(usize, &mut f32)) -> Self {
        let mut heights = old.heights.clone();
        for (ix, height) in heights.iter_mut().enumerate() {
            set(ix, height);
        }
        Self::build_from(heights, old.tail)
    }

    /// 编辑后增量重建:新旧文档逐块比较,头尾没变的块沿用旧高度,只重算中间变化的一段。
    /// 块高度只取决于块自身和它的下标(首块/是否带前距),所以按下标对齐是安全的。
    pub fn rebuild_around(
        old: &HeightTable,
        old_blocks: &[Block],
        new_blocks: &[Block],
        m: &Metrics,
        width: f32,
        sizer: Sizer,
    ) -> Self {
        let (n_old, n_new) = (old_blocks.len(), new_blocks.len());
        let mut head = 0;
        while head < n_old && head < n_new && old_blocks[head] == new_blocks[head] {
            head += 1;
        }
        let mut tail = 0;
        while tail < n_old - head
            && tail < n_new - head
            && old_blocks[n_old - 1 - tail] == new_blocks[n_new - 1 - tail]
        {
            tail += 1;
        }
        let mut heights = Vec::with_capacity(n_new);
        heights.extend_from_slice(&old.heights[..head]);
        for ix in head..n_new - tail {
            let ctx = EstCtx { first: ix == 0, prev_gap: ix > 0, in_container: false };
            heights.push(est_block_height(&new_blocks[ix], m, width, ctx, sizer));
        }
        heights.extend_from_slice(&old.heights[n_old - tail..]);
        Self::build_from(heights, old.tail)
    }

    /// 编辑后按窗口更新：旧文档 `[head, tail_start)` 的块换成了 `new_heights` 这些块，
    /// 其余块的内容没变、高度照旧。
    pub fn splice(old: &HeightTable, head: usize, tail_start: usize, new_heights: Vec<f32>) -> Self {
        let mut heights = Vec::with_capacity(old.heights.len() - (tail_start - head) + new_heights.len());
        heights.extend_from_slice(&old.heights[..head]);
        heights.extend(new_heights);
        heights.extend_from_slice(&old.heights[tail_start..]);
        Self::build_from(heights, old.tail)
    }

    /// 每行等高的表(目录列表用)。
    pub fn uniform(count: usize, row_h: f32) -> Self {
        Self::build_from(vec![row_h; count], 0.0)
    }

    /// 静态坐标里条目 ix 的起始高度。
    pub fn item_top(&self, ix: usize) -> f32 {
        self.prefix.get(ix.min(self.prefix.len().saturating_sub(1))).copied().unwrap_or(0.0)
    }

    /// 第 `ix` 块的高度（含上下留白）。
    pub fn item_height(&self, ix: usize) -> f32 {
        self.heights.get(ix).copied().unwrap_or(0.0)
    }

    /// 视口占总高的比例对应的滑块高度。
    pub fn thumb_height(&self, viewport: f32) -> f32 {
        if self.total <= viewport {
            return 0.0;
        }
        (viewport * viewport / self.total).clamp(40.0, viewport - 8.0)
    }

    /// 静态坐标所在的条目：最后一个起点不大于 `px` 的条目（都比它大时是第 0 条）。
    /// 前缀和单调不减,二分查找,不随条目数线性变慢。
    pub fn item_at(&self, px: f32) -> usize {
        self.prefix.partition_point(|&v| v <= px).saturating_sub(1)
    }

    /// 静态坐标 → (条目索引, 条目内偏移)。
    pub fn locate(&self, px: f32) -> (usize, f32) {
        let px = px.clamp(0.0, self.total);
        let ix = self.item_at(px).min(self.prefix.len().saturating_sub(2).max(0));
        (ix, px - self.item_top(ix))
    }
}

/// 目录大纲条目：记录标题所在的顶层块索引（用于滚动定位）与层级、文本。
#[derive(Debug, Clone, PartialEq)]
pub struct TocEntry {
    pub block_ix: usize,
    pub level: u8,
    pub text: String,
}

/// 目录句柄：渲染闭包、滚动回调各持一份，编辑路径原地改写，读者加读锁。
/// 锁只防并发读写；持锁时 panic 过（中毒）也照常读——目录是纯数据，最坏是旧了一帧。
pub type TocHandle = Arc<RwLock<Vec<TocEntry>>>;

pub fn toc_read(toc: &TocHandle) -> RwLockReadGuard<'_, Vec<TocEntry>> {
    toc.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn toc_write(toc: &TocHandle) -> RwLockWriteGuard<'_, Vec<TocEntry>> {
    toc.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 收集文档顶层的标题（引用/列表内嵌套标题不进目录）。
/// block_ix 是该标题在 `Vec<Block>` 里的下标，与滚动容器直接子元素一一对应。
pub fn collect_headings(blocks: &[Block]) -> Vec<TocEntry> {
    let is_heading = |block: &&Block| matches!(block, Block::Heading { .. });
    let mut toc = Vec::with_capacity(blocks.iter().filter(is_heading).count());
    for (block_ix, block) in blocks.iter().enumerate() {
        if let Block::Heading { level, inlines } = block {
            toc.push(TocEntry { block_ix, level: *level, text: flatten_inlines(inlines) });
        }
    }
    toc
}

/// 编辑后按窗口原地更新目录:窗口 `[head, tail_start)` 里的标题换成 `window` 这些块里的标题,
/// 窗口之后的条目块下标整体平移。返回 (换进来的条目在目录里的下标范围, 被换掉的条数);
/// 窗口里的标题没变、后面的条目也不用挪时返回 `None`(目录照旧,列表不动)。
///
/// 就地改写而不是整表换新:目录可能有几万条,整表克隆、释放都要逐条动字符串,
/// 每键几毫秒;原地只碰窗口里的那几条。
pub fn splice_headings_in_place(
    toc: &mut Vec<TocEntry>,
    head: usize,
    tail_start: usize,
    new_count: usize,
    window: &[Block],
) -> Option<(Range<usize>, usize)> {
    let delta = new_count as isize - (tail_start - head) as isize;
    let (first, last) = (
        toc.partition_point(|entry| entry.block_ix < head),
        toc.partition_point(|entry| entry.block_ix < tail_start),
    );
    let mut fresh = collect_headings(window);
    for entry in &mut fresh {
        entry.block_ix += head;
    }
    if delta == 0 && fresh.len() == last - first && fresh[..] == toc[first..last] {
        return None;
    }
    let fresh_len = fresh.len();
    toc.splice(first..last, fresh);
    if delta != 0 {
        for entry in &mut toc[first + fresh_len..] {
            entry.block_ix = (entry.block_ix as isize + delta) as usize;
        }
    }
    Some((first..first + fresh_len, last - first))
}

/// 这一块里有没有公式（块级公式，或文字、表格、容器里的行内公式）。
pub fn has_math(block: &Block) -> bool {
    fn in_inlines(inlines: &[Inline]) -> bool {
        inlines.iter().any(|inline| match inline {
            Inline::Math(_) => true,
            Inline::Strong(inner) | Inline::Emphasis(inner) | Inline::Strikethrough(inner) => in_inlines(inner),
            Inline::Link { children, .. } => in_inlines(children),
            _ => false,
        })
    }
    fn in_blocks(blocks: &[Block]) -> bool {
        blocks.iter().any(has_math)
    }
    match block {
        Block::Math(_) => true,
        Block::Heading { inlines, .. } | Block::Paragraph(inlines) => in_inlines(inlines),
        Block::Quote(inner) | Block::FootnoteDefinition { blocks: inner, .. } => in_blocks(inner),
        Block::Callout { title, body, .. } => in_inlines(title) || in_blocks(body),
        Block::List { items, .. } => items.iter().any(|item| in_blocks(item)),
        Block::Table { header, rows, .. } => {
            header.iter().chain(rows.iter().flatten()).any(|cell| in_inlines(cell))
        }
        Block::Code { .. } | Block::Rule | Block::RawHtml(_) => false,
    }
}

/// 编辑后按窗口更新"带某种特征的块"的下标表（带公式的块）：窗口 `[head, tail_start)` 里的
/// 块换成了 `window` 这些，窗口之后的下标整体平移。就地改，没变化就一个字节都不动。结果升序。
pub fn splice_marks(
    marks: &mut Vec<usize>,
    head: usize,
    tail_start: usize,
    window: &[Block],
    marked: impl Fn(&Block) -> bool,
) {
    let delta = window.len() as isize - (tail_start - head) as isize;
    let (first, last) = (
        marks.partition_point(|&ix| ix < head),
        marks.partition_point(|&ix| ix < tail_start),
    );
    let fresh: Vec<usize> = window
        .iter()
        .enumerate()
        .filter(|(_, block)| marked(block))
        .map(|(k, _)| head + k)
        .collect();
    if delta == 0 && fresh.len() == last - first && fresh[..] == marks[first..last] {
        return;
    }
    let fresh_len = fresh.len();
    marks.splice(first..last, fresh);
    if delta != 0 {
        for ix in &mut marks[first + fresh_len..] {
            *ix = (*ix as isize + delta) as usize;
        }
    }
}

// ──────────────────── 惰性文档:顶层块按需解析 ────────────────────

use crate::editor::SharedText;
use std::rc::Rc;

/// 分窗扫描时每个窗口的目标大小。窗口一解析完块就丢，打开大文档时的瞬时内存只有一个
/// 窗口的块。
const SCAN_WINDOW: usize = 256 * 1024;
/// 已解析的块最多留这么多块、这么多源码字节；超了把离当前块远的丢掉（用到再解析，
/// 一块几微秒）。
const CACHE_BLOCKS: usize = 768;
const CACHE_BYTES: usize = 4 << 20;
/// 缓存槽位数（2 的幂）：块下标取模落槽，槽位数不随块数增长。
const CACHE_SLOTS: usize = 1024;

/// 区间表一片最多装多少个块（2048 × 17 字节 ≈ 35 KB）。
const TABLE_CHUNK: usize = 2048;

/// 各块源码区间的表，按块分片。
///
/// 编辑时只有被碰到的那一片重建（几千个块，不随文档大小变）；它后面的片只改"片首块
/// 下标 / 片首起点"两个数字，片里的数据原样共享。片内存的是相对片首块起点的偏移。
#[derive(Clone, Default)]
pub struct RangeTable {
    chunks: Arc<[Chunk]>,
    len: usize,
}

#[derive(Clone)]
struct Chunk {
    /// 片首块的下标。
    first_ix: usize,
    /// 片首块在全文里的起点。
    start: usize,
    data: Arc<ChunkData>,
}

struct ChunkData {
    ranges: Box<[Range<usize>]>,
    continues: Box<[bool]>,
}

impl Chunk {
    /// `ranges` 是全文坐标，`first_ix` 是其中第一块的下标。
    fn new(first_ix: usize, ranges: &[Range<usize>], continues: &[bool]) -> Self {
        let start = ranges.first().map_or(0, |r| r.start);
        Self {
            first_ix,
            start,
            data: Arc::new(ChunkData {
                ranges: ranges.iter().map(|r| r.start - start..r.end - start).collect(),
                continues: continues.iter().copied().collect(),
            }),
        }
    }

    fn len(&self) -> usize {
        self.data.ranges.len()
    }

    fn range(&self, i: usize) -> Range<usize> {
        let r = &self.data.ranges[i];
        self.start + r.start..self.start + r.end
    }
}

/// 区间整体挪 `by`。
fn shift_range(r: Range<usize>, by: isize) -> Range<usize> {
    ((r.start as isize + by) as usize)..((r.end as isize + by) as usize)
}

impl RangeTable {
    /// 整张表一次建好（打开文档时用），按 [`TABLE_CHUNK`] 切片。
    pub fn from_parts(ranges: Vec<Range<usize>>, continues: Vec<bool>) -> Self {
        debug_assert_eq!(ranges.len(), continues.len());
        let len = ranges.len();
        let mut chunks = Vec::with_capacity(len.div_ceil(TABLE_CHUNK));
        let mut at = 0;
        for (part, flags) in ranges.chunks(TABLE_CHUNK).zip(continues.chunks(TABLE_CHUNK)) {
            chunks.push(Chunk::new(at, part, flags));
            at += part.len();
        }
        Self { chunks: chunks.into(), len }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn chunk_of_ix(&self, ix: usize) -> usize {
        self.chunks.partition_point(|c| c.first_ix <= ix) - 1
    }

    /// 第 `ix` 块的源码区间。
    pub fn get(&self, ix: usize) -> Option<Range<usize>> {
        if ix >= self.len {
            return None;
        }
        let c = &self.chunks[self.chunk_of_ix(ix)];
        Some(c.range(ix - c.first_ix))
    }

    pub fn first(&self) -> Option<Range<usize>> {
        self.get(0)
    }

    /// 第 `ix` 块是不是前一块所在段的后半截。
    pub fn continues(&self, ix: usize) -> Option<bool> {
        if ix >= self.len {
            return None;
        }
        let c = &self.chunks[self.chunk_of_ix(ix)];
        Some(c.data.continues[ix - c.first_ix])
    }

    /// 数块：`end` 为假数起点、为真数终点，各块整体挪 `shift` 之后与 `byte` 比较
    /// （`strict` 为真取小于，否则取不大于）。
    fn count_until(&self, byte: usize, shift: isize, end: bool, strict: bool) -> usize {
        let edge = |c: &Chunk, r: &Range<usize>| {
            let at = if end { r.end } else { r.start };
            c.start as isize + shift + at as isize
        };
        let before = |e: isize| if strict { e < byte as isize } else { e <= byte as isize };
        let ci = self.chunks.partition_point(|c| before(edge(c, c.data.ranges.last().unwrap())));
        let Some(c) = self.chunks.get(ci) else {
            return self.len;
        };
        c.first_ix + c.data.ranges.partition_point(|r| before(edge(c, r)))
    }

    /// 起点不超过 `byte` 的块数。
    pub fn starts_until(&self, byte: usize) -> usize {
        self.count_until(byte, 0, false, false)
    }

    /// 终点不超过 `byte` 的块数。
    pub fn ends_until(&self, byte: usize) -> usize {
        self.count_until(byte, 0, true, false)
    }

    /// 各块起点整体挪动 `shift` 之后，起点小于 `byte` 的块数。
    pub fn starts_shifted_until(&self, shift: isize, byte: usize) -> usize {
        self.count_until(byte, shift, false, true)
    }

    /// 末尾追加一块（空文档补占位块用）。
    fn push(&mut self, range: Range<usize>, continues: bool) {
        let mut chunks: Vec<Chunk> = self.chunks.to_vec();
        if let Some(last) = chunks.last_mut().filter(|c| c.len() < 2 * TABLE_CHUNK) {
            let mut ranges = (0..last.len()).map(|i| last.range(i)).collect::<Vec<_>>();
            let mut flags = last.data.continues.to_vec();
            ranges.push(range);
            flags.push(continues);
            *last = Chunk::new(last.first_ix, &ranges, &flags);
        } else {
            chunks.push(Chunk::new(self.len, &[range], &[continues]));
        }
        self.len += 1;
        self.chunks = chunks.into();
    }

    /// 把 `[head, tail_start)` 的旧块换成 `fresh`（新全文坐标），后面的块整体挪 `delta`。
    /// 没被碰到的片原样共享，只有窗口所在的片（太小的话连同相邻一片）重建。
    fn splice(
        &self,
        head: usize,
        tail_start: usize,
        fresh_ranges: Vec<Range<usize>>,
        fresh_continues: Vec<bool>,
        delta: isize,
    ) -> Self {
        debug_assert!(head <= tail_start && tail_start <= self.len);
        debug_assert_eq!(fresh_ranges.len(), fresh_continues.len());
        let removed = tail_start - head;
        let count_delta = fresh_ranges.len() as isize - removed as isize;
        let Some(last) = self.chunks.len().checked_sub(1) else {
            return Self::from_parts(fresh_ranges, fresh_continues);
        };
        let a = if head < self.len { self.chunk_of_ix(head) } else { last };
        let b = if tail_start > 0 { self.chunk_of_ix(tail_start - 1) } else { a };
        let (mut lo, mut hi) = (a, b.max(a));
        let merged_len = |lo: usize, hi: usize| {
            self.chunks[hi].first_ix + self.chunks[hi].len() - self.chunks[lo].first_ix - removed + fresh_ranges.len()
        };
        // 并出来不足半片就把相邻的一片也并进来，免得片越碎越小
        if merged_len(lo, hi) < TABLE_CHUNK / 2 && !(lo == 0 && hi == last) {
            if hi < last {
                hi += 1;
            } else {
                lo -= 1;
            }
        }
        let m = merged_len(lo, hi);
        // 合并区 = 首片中窗口前的部分 + 新块 + 末片中窗口后的部分（挪 delta）
        let (first, last_c) = (&self.chunks[lo], &self.chunks[hi]);
        let mut ranges = Vec::with_capacity(m);
        let mut flags = Vec::with_capacity(m);
        for i in 0..head - first.first_ix {
            ranges.push(first.range(i));
            flags.push(first.data.continues[i]);
        }
        ranges.extend_from_slice(&fresh_ranges);
        flags.extend_from_slice(&fresh_continues);
        for i in tail_start.saturating_sub(last_c.first_ix)..last_c.len() {
            ranges.push(shift_range(last_c.range(i), delta));
            flags.push(last_c.data.continues[i]);
        }
        debug_assert_eq!(ranges.len(), m);
        // 两片以内存成一片；更多就均分成几片，每片不超过一片的量
        let n = if m > 2 * TABLE_CHUNK { m.div_ceil(TABLE_CHUNK) } else { 1 };
        let size = m.div_ceil(n);
        let mut out = Vec::with_capacity(lo + n + (self.chunks.len() - hi - 1));
        out.extend_from_slice(&self.chunks[..lo]);
        let mut at = first.first_ix;
        for (part, part_flags) in ranges.chunks(size).zip(flags.chunks(size)) {
            out.push(Chunk::new(at, part, part_flags));
            at += part.len();
        }
        for c in &self.chunks[hi + 1..] {
            out.push(Chunk {
                first_ix: (c.first_ix as isize + count_delta) as usize,
                start: (c.start as isize + delta) as usize,
                data: c.data.clone(),
            });
        }
        Self { chunks: out.into(), len: (self.len as isize + count_delta) as usize }
    }

    /// 全部区间（测试对账用）。
    #[cfg(test)]
    fn all(&self) -> Vec<Range<usize>> {
        (0..self.len).map(|ix| self.get(ix).unwrap()).collect()
    }

    /// 全部拆段标记（测试对账用）。
    #[cfg(test)]
    fn all_continues(&self) -> Vec<bool> {
        self.chunks.iter().flat_map(|c| c.data.continues.iter().copied()).collect()
    }
}

impl BlockIndex for RangeTable {
    fn len(&self) -> usize {
        self.len
    }

    fn range(&self, ix: usize) -> Range<usize> {
        self.get(ix).expect("块下标越界")
    }

    fn continues(&self, ix: usize) -> bool {
        self.continues(ix).expect("块下标越界")
    }

    fn starts_until(&self, byte: usize) -> usize {
        RangeTable::starts_until(self, byte)
    }

    fn ends_until(&self, byte: usize) -> usize {
        RangeTable::ends_until(self, byte)
    }

    fn starts_shifted_until(&self, shift: isize, byte: usize) -> usize {
        RangeTable::starts_shifted_until(self, shift, byte)
    }
}

/// 能按下标取块区间的东西：扁平数组或分片的 [`RangeTable`]。
pub trait BlockRanges {
    fn get(&self, ix: usize) -> Option<Range<usize>>;
}

impl BlockRanges for [Range<usize>] {
    fn get(&self, ix: usize) -> Option<Range<usize>> {
        <[Range<usize>]>::get(self, ix).cloned()
    }
}

impl BlockRanges for RangeTable {
    fn get(&self, ix: usize) -> Option<Range<usize>> {
        RangeTable::get(self, ix)
    }
}

/// 文档的顶层块，按需解析。
///
/// 常驻的只有每块的源码区间（16 字节一块，分片存）和一个固定大小的解析缓存；块本身用到
/// 哪个才把哪一块从源码里解析出来，结果放进有界的缓存。顶层块各自独立解析与整篇解析逐块
/// 等价，前提是没有全篇作用域的定义（脚注、引用式链接）——有的话单独解析对不上，
/// 这类文档整篇常驻（[`Blocks::eager`] 为真），内存与从前一样。
///
/// 克隆很便宜，而且克隆之间共用缓存：渲染层每帧克隆一份交给列表，帧里解析出来的块
/// 留给后面的帧用，不会每帧把可视区的块重新解析一遍。
pub struct Blocks {
    source: SharedText,
    ranges: Arc<RangeTable>,
    meta_end: usize,
    /// 与缓存里的世代一致，缓存里的块才对得上这份区间表；克隆只在本帧内用，编辑
    /// 之后留下的旧克隆读不到缓存，也写不进去。
    generation: u64,
    /// 整篇常驻的块；惰性文档为 None。
    eager: Rc<RefCell<Option<Arc<Vec<Block>>>>>,
    cache: Rc<RefCell<Cache>>,
}

/// 缓存里的一格：块下标、源码字节数（淘汰时不必回查区间表）、块本身。
#[derive(Clone)]
struct Cached {
    ix: usize,
    bytes: u32,
    block: Arc<Block>,
}

/// 解析结果的环形缓存：块下标取模落槽，槽位数固定（[`CACHE_SLOTS`]），不随块数增长；
/// 下标相差槽位数整数倍的块共用一格，读的时候核对下标。
#[derive(Default)]
struct Cache {
    slots: Vec<Option<Cached>>,
    blocks: usize,
    bytes: usize,
    generation: u64,
}

impl Cache {
    fn lookup(&self, ix: usize) -> Option<Arc<Block>> {
        self.slots
            .get(ix & (CACHE_SLOTS - 1))?
            .as_ref()
            .filter(|c| c.ix == ix)
            .map(|c| c.block.clone())
    }

    /// 放一块进去，被它挤出去的那块返回给调用方（计数已经扣掉）。
    fn insert(&mut self, ix: usize, bytes: usize, block: Arc<Block>) -> Option<Cached> {
        if self.slots.is_empty() {
            self.slots = vec![None; CACHE_SLOTS];
        }
        let bytes = bytes.min(u32::MAX as usize) as u32;
        let prev = self.slots[ix & (CACHE_SLOTS - 1)].replace(Cached { ix, bytes, block });
        match &prev {
            Some(p) => self.bytes -= p.bytes as usize,
            None => self.blocks += 1,
        }
        self.bytes += bytes as usize;
        prev
    }

    /// 清空。
    fn clear(&mut self) {
        self.slots.clear();
        self.blocks = 0;
        self.bytes = 0;
    }
}

impl Clone for Blocks {
    fn clone(&self) -> Self {
        Self {
            source: self.source.clone(),
            ranges: self.ranges.clone(),
            meta_end: self.meta_end,
            generation: self.generation,
            eager: self.eager.clone(),
            cache: self.cache.clone(),
        }
    }
}

impl Default for Blocks {
    fn default() -> Self {
        Self::empty(SharedText::default())
    }
}

/// 不超过 `at` 的最大字符边界（`at` 可能落在多字节字符中间）。
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// `from` 所在的行起，第一处空行（只含空格、制表符或什么都没有）的行首；找不到返回 None。
fn blank_line_at(text: &str, from: usize) -> Option<usize> {
    let mut at = text[..floor_boundary(text, from)].rfind('\n').map_or(0, |i| i + 1);
    while at < text.len() {
        let end = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
        if text[at..end].trim_matches([' ', '\t', '\n', '\r']).is_empty() {
            return Some(at);
        }
        at = end;
    }
    None
}

/// `at` 所在行的下一行的行首；没有下一行返回 `text.len()`。
fn next_line(text: &str, at: usize) -> usize {
    let at = floor_boundary(text, at);
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

/// 按空行把全文切成若干窗口逐个解析，每个顶层块连同它的下标交给 `visit`，窗口解析完
/// 块就丢。返回各块的源码区间、拆段标记与 frontmatter 的终点。
///
/// 窗口之间在顶层块边界上衔接。切点先取一处空行，再用"把最后一块和后面一块连起来
/// 重解析一遍"核实最后一块还在原地结束——松散列表、缩进代码块、HTML 块里的空行不是
/// 边界，核实不过就把窗口往后延；实在切不开返回 `None`，调用方整篇解析。
fn scan_windows(
    text: &str,
    visit: &mut dyn FnMut(usize, &Block),
) -> Option<(Vec<Range<usize>>, Vec<bool>, usize)> {
    let (mut ranges, mut continues, mut meta_end, mut at, mut ix) = (Vec::new(), Vec::new(), 0, 0, 0);
    while at < text.len() {
        let mut end = blank_line_at(text, at + SCAN_WINDOW).filter(|blank| *blank > at).unwrap_or(text.len());
        let mut next = blank_line_at(text, next_line(text, end));
        let mut tries = 0;
        let piece = loop {
            let piece = parse_slice(&text[at..end], at);
            // 窗口开头到头一块之间只能有空白（文档开头还许有 frontmatter）
            let leading = piece.ranges.first().map_or(end - at, |r| r.start);
            let starts_clean = if at == 0 {
                text[piece.meta_end..leading].trim().is_empty()
            } else {
                text[at..at + leading].trim().is_empty()
            };
            // 窗口开头就有没认出来的东西：切点不是块边界
            if !starts_clean {
                return None;
            }
            if piece.ranges.is_empty() || end == text.len() {
                break piece;
            }
            // 核实切点：最后一块后面接上再一块解析，它还在原地结束才算真边界
            let Some(probe_end) = next else {
                end = text.len();
                continue;
            };
            let last = piece.ranges.last()?;
            // 与按需解析同一切法：从最后一块所在行的行首起
            let from = line_start(text, at + last.start);
            let indent = at + last.start - from;
            let probe = parse_slice(&text[from..probe_end], from);
            if probe.ranges.first() == Some(&(indent..indent + last.len())) {
                break piece;
            }
            tries += 1;
            end = if tries > 8 { text.len() } else { probe_end };
            next = blank_line_at(text, next_line(text, end));
        };
        if at == 0 {
            meta_end = piece.meta_end;
        }
        let Document { ranges: part, blocks: parsed, continues: flags, .. } = piece;
        for ((range, mut block), split) in part.into_iter().zip(parsed).zip(flags) {
            // 块里的行内源码区间是窗口内的坐标，换成全文坐标再交出去
            shift_block_src_ranges(std::slice::from_mut(&mut block), at as isize);
            ranges.push(at + range.start..at + range.end);
            continues.push(split);
            visit(ix, &block);
            ix += 1;
        }
        at = end;
    }
    Some((ranges, continues, meta_end))
}

impl Blocks {
    fn empty(source: SharedText) -> Self {
        Self {
            source,
            ranges: Arc::new(RangeTable::default()),
            meta_end: 0,
            generation: 0,
            eager: Rc::new(RefCell::new(None)),
            cache: Rc::new(RefCell::new(Cache::default())),
        }
    }

    /// 区间表换了：旧克隆按旧下标读不到缓存，也写不进来。
    fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cache.borrow_mut().generation = self.generation;
    }

    fn current(&self) -> bool {
        self.generation == self.cache.borrow().generation
    }

    /// 块整篇常驻的文档（带全篇定义时只能这样）。
    pub fn from_document(doc: Document, source: SharedText) -> Self {
        let mut blocks = Self::empty(source);
        blocks.meta_end = doc.meta_end;
        blocks.ranges = Arc::new(RangeTable::from_parts(doc.ranges, doc.continues));
        *blocks.eager.borrow_mut() = Some(Arc::new(doc.blocks));
        blocks
    }

    /// 打开文档：分窗扫一遍全文，边扫边把每个顶层块（连同下标）交给 `visit`（算高度、
    /// 收目录、找图片地址），扫完即丢。带全篇定义的文档整篇常驻。
    pub fn scan(source: SharedText, mut visit: impl FnMut(usize, &Block)) -> Self {
        if has_global_definitions(&source) {
            let doc = parse_document(&source);
            for (ix, block) in doc.blocks.iter().enumerate() {
                visit(ix, block);
            }
            return Self::from_document(doc, source);
        }
        let text = source.as_str();
        let (ranges, continues, meta_end) = scan_windows(text, &mut visit).unwrap_or_else(|| {
            let doc = parse_document(text);
            for (ix, block) in doc.blocks.iter().enumerate() {
                visit(ix, block);
            }
            (doc.ranges, doc.continues, doc.meta_end)
        });
        let mut blocks = Self::empty(source);
        blocks.ranges = Arc::new(RangeTable::from_parts(ranges, continues));
        blocks.meta_end = meta_end;
        blocks
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// 各块的源码区间，与下标一一对应。
    #[cfg(test)]
    pub fn ranges(&self) -> Vec<Range<usize>> {
        self.ranges.all()
    }

    /// 区间表的共享句柄（渲染层要用）。
    pub fn ranges_handle(&self) -> Arc<RangeTable> {
        self.ranges.clone()
    }

    /// 第 `ix` 块所在解析单元的头、尾下标：普通块就是它自己，被拆开的段落是连着的几块。
    fn unit(&self, ix: usize) -> Range<usize> {
        let mut first = ix;
        while first > 0 && self.ranges.continues(first) == Some(true) {
            first -= 1;
        }
        let mut last = ix + 1;
        while last < self.ranges.len() && self.ranges.continues(last) == Some(true) {
            last += 1;
        }
        first..last
    }

    pub fn meta_end(&self) -> usize {
        self.meta_end
    }

    pub fn source(&self) -> &SharedText {
        &self.source
    }

    /// 换一份全文（区间表与缓存不变）。编辑前先换成一个空的：全文的引用计数回到 1，
    /// 缓冲区才能原地改，不必整篇复制；编辑完再把新全文换回来。
    pub fn set_source(&mut self, source: SharedText) {
        self.source = source;
    }

    /// 块是否整篇常驻（带全篇定义的文档）。
    pub fn eager(&self) -> bool {
        self.eager.borrow().is_some()
    }

    /// 取第 `ix` 块（解析结果留在缓存里，反复取不重复解析）。下标越界返回 None。
    pub fn get(&self, ix: usize) -> Option<Arc<Block>> {
        if ix >= self.ranges.len() {
            return None;
        }
        let current = self.current();
        if current && let Some(block) = self.cache.borrow().lookup(ix) {
            return Some(block);
        }
        let eager = self.eager.borrow().clone();
        let block = match eager {
            Some(all) => Arc::new(all.get(ix)?.clone()),
            None => self.parse_block(ix)?,
        };
        self.put(ix, block.clone());
        Some(block)
    }

    /// 遍历全部块。整篇常驻的文档直接走一遍；惰性文档按窗口重新解析，不进缓存。
    pub fn for_each(&self, mut visit: impl FnMut(usize, &Block)) {
        if let Some(all) = self.eager.borrow().clone() {
            for (ix, block) in all.iter().enumerate() {
                visit(ix, block);
            }
            return;
        }
        // 空文档补的那个空段落块没有源码
        if self.ranges.len() == 1 && self.ranges.get(0).is_some_and(|r| r.is_empty()) {
            visit(0, &Block::Paragraph(Vec::new()));
            return;
        }
        let mut ix = 0;
        let _ = scan_windows(&self.source, &mut |_, block| {
            visit(ix, block);
            ix += 1;
        });
        debug_assert_eq!(ix, self.ranges.len(), "分窗扫描的块数应与区间数一致");
    }

    /// 编辑后把旧文档 `[head, tail_start)` 的块换成窗口里的新块；`source` 是编辑后的全文。
    pub fn replace_window(&mut self, source: SharedText, window: Window) {
        debug_assert!(self.eager.borrow().is_none(), "整篇常驻的文档不走窗口替换");
        let Window { head, tail_start, blocks, ranges, continues, delta } = window;
        self.ranges = Arc::new(self.ranges.splice(head, tail_start, ranges, continues, delta));
        self.source = source;
        // 缓存里的块按旧下标存：窗口前的原样留，窗口里的丢掉换成新解析的，窗口后的跟着
        // 块一起挪下标（块里的行内源码区间也要平移；文本没挪位就什么都不用动）
        let fresh = blocks.len();
        let mut cache = self.cache.borrow_mut();
        if cache.blocks > 0 {
            let count_delta = fresh as isize - (tail_start as isize - head as isize);
            let moved = std::mem::take(&mut cache.slots);
            cache.blocks = 0;
            cache.bytes = 0;
            for Cached { ix, bytes, mut block } in moved.into_iter().flatten() {
                // 旧下标换新下标：窗口里的丢掉，窗口前的原样留
                let (ix, after) = match ix {
                    ix if ix < head => (ix, false),
                    ix if ix >= tail_start => ((ix as isize + count_delta) as usize, true),
                    _ => continue,
                };
                if after && delta != 0 {
                    shift_block_src_ranges(std::slice::from_mut(Arc::make_mut(&mut block)), delta);
                }
                cache.insert(ix, bytes as usize, block);
            }
        }
        for (k, block) in blocks.into_iter().enumerate() {
            let bytes = self.ranges.get(head + k).map_or(0, |r| r.len());
            cache.insert(head + k, bytes, Arc::new(block));
        }
        drop(cache);
        self.invalidate();
    }

    /// 空文档补一个空段落块，光标才有地方落。
    pub fn ensure_nonempty(&mut self) {
        if !self.ranges.is_empty() {
            return;
        }
        if let Some(all) = self.eager.borrow_mut().as_mut() {
            Arc::make_mut(all).push(Block::Paragraph(Vec::new()));
        }
        Arc::make_mut(&mut self.ranges).push(self.source.len()..self.source.len(), false);
        {
            let mut cache = self.cache.borrow_mut();
            cache.clear();
            cache.insert(0, 0, Arc::new(Block::Paragraph(Vec::new())));
        }
        self.invalidate();
    }

    /// 把第 `ix` 块解析出来（源码区间换算到全文坐标）。解析单元是它所在的整段（见
    /// [`Blocks::unit`]）：从单元头一块所在行的行首起，到单元末一块的区间终点止——块的
    /// 区间不含行首空白，缩进代码块少了它就成了段落。单元一起解析出来的几块都进缓存。
    /// 切片解析出来与区间表对不上账时整篇解析一次，之后都从整篇里取。
    fn parse_block(&self, ix: usize) -> Option<Arc<Block>> {
        let unit = self.unit(ix);
        let (first, last) = (unit.start, unit.end - 1);
        let first_range = self.ranges.get(first)?;
        // 空文档补的空段落块没有源码
        if first_range.is_empty() {
            return Some(Arc::new(Block::Paragraph(Vec::new())));
        }
        let from = line_start(&self.source, first_range.start);
        let piece = parse_slice(&self.source[from..self.ranges.get(last)?.end], from);
        let same = piece.ranges.len() == unit.len()
            && piece.ranges.iter().zip(unit.clone()).all(|(got, k)| {
                self.ranges.get(k).is_some_and(|want| *got == (want.start - from..want.end - from))
            });
        if !same {
            let all = match self.eager.borrow().clone() {
                Some(all) => all,
                None => {
                    let parsed = Arc::new(parse_document(&self.source).blocks);
                    if self.current() {
                        *self.eager.borrow_mut() = Some(parsed.clone());
                    }
                    parsed
                }
            };
            return all.get(ix).cloned().map(Arc::new);
        }
        let blocks: Vec<Arc<Block>> = piece
            .blocks
            .into_iter()
            .map(|mut block| {
                shift_block_src_ranges(std::slice::from_mut(&mut block), from as isize);
                Arc::new(block)
            })
            .collect();
        for (k, block) in blocks.iter().enumerate() {
            self.put(first + k, block.clone());
        }
        blocks.get(ix - first).cloned()
    }

    /// 把解析出来的一块放进缓存；留的块太多就把离它远的都丢掉。编辑之后留下的旧克隆
    /// 不往里写（它手上的块对不上现在的区间表）。
    fn put(&self, ix: usize, block: Arc<Block>) {
        if !self.current() {
            return;
        }
        let mut cache = self.cache.borrow_mut();
        cache.insert(ix, self.ranges.get(ix).map_or(0, |r| r.len()), block);
        if cache.blocks <= CACHE_BLOCKS && cache.bytes <= CACHE_BYTES {
            return;
        }
        let keep = if cache.bytes > CACHE_BYTES { 16 } else { 64 };
        let Cache { slots, blocks, bytes, .. } = &mut *cache;
        for slot in slots.iter_mut() {
            if slot.as_ref().is_some_and(|c| c.ix.abs_diff(ix) > keep) && let Some(c) = slot.take() {
                *blocks -= 1;
                *bytes -= c.bytes as usize;
            }
        }
    }
}

impl BlockIndex for Blocks {
    fn len(&self) -> usize {
        self.ranges.len()
    }

    fn range(&self, ix: usize) -> Range<usize> {
        self.ranges.get(ix).expect("块下标越界")
    }

    fn continues(&self, ix: usize) -> bool {
        self.ranges.continues(ix).expect("块下标越界")
    }

    fn starts_until(&self, byte: usize) -> usize {
        self.ranges.starts_until(byte)
    }

    fn ends_until(&self, byte: usize) -> usize {
        self.ranges.ends_until(byte)
    }

    fn starts_shifted_until(&self, shift: isize, byte: usize) -> usize {
        self.ranges.starts_shifted_until(shift, byte)
    }
}

/// 把文档导出为纯文本（编辑菜单"复制全文"用）。
pub fn document_to_plain_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        push_plain_text(block, &mut out);
    }
    out.trim_end().to_string()
}

/// 一个顶层块的纯文本追加到 `out`（块按需解析的文档逐块调用）。
pub fn push_plain_text(block: &Block, out: &mut String) {
    {
        {
            match block {
            Block::Heading { inlines, .. } => {
                out.push_str(&flatten_inlines(inlines));
                out.push_str("\n\n");
            }
            Block::Paragraph(inlines) => {
                out.push_str(&flatten_inlines(inlines));
                out.push_str("\n\n");
            }
            Block::Code { lines, .. } => {
                out.push_str(&lines.join("\n"));
                out.push_str("\n\n");
            }
            Block::Quote(inner) => {
                for line in document_to_plain_text(inner).lines() {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::Callout { title, body, .. } => {
                let title_text = flatten_inlines(title);
                if !title_text.is_empty() {
                    out.push_str("> ");
                    out.push_str(&title_text);
                    out.push('\n');
                }
                for line in document_to_plain_text(body).lines() {
                    out.push_str("> ");
                    out.push_str(line);
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::List { items, .. } => {
                for item in items {
                    let text = document_to_plain_text(item);
                    let mut lines = text.lines();
                    if let Some(first) = lines.next() {
                        out.push_str("- ");
                        out.push_str(first);
                        out.push('\n');
                    }
                    for line in lines {
                        out.push_str("  ");
                        out.push_str(line);
                        out.push('\n');
                    }
                }
                out.push('\n');
            }
            Block::Table { header, rows, .. } => {
                out.push_str(&header.iter().map(|c| flatten_inlines(c)).collect::<Vec<_>>().join(" | "));
                out.push('\n');
                for row in rows {
                    out.push_str(&row.iter().map(|c| flatten_inlines(c)).collect::<Vec<_>>().join(" | "));
                    out.push('\n');
                }
                out.push('\n');
            }
            Block::FootnoteDefinition { label, blocks } => {
                out.push_str(&format!("[^{label}]: "));
                for b in blocks {
                    out.push_str(&document_to_plain_text(std::slice::from_ref(b)));
                }
                out.push_str("\n\n");
            }
            Block::Math(text) => {
                out.push_str(&text.s);
                out.push_str("\n\n");
            }
            Block::Rule => {
                out.push_str("———\n\n");
            }
            Block::RawHtml(source) => {
                out.push_str(source);
                out.push_str("\n\n");
            }
        }
    }
    }
}

#[cfg(test)]
mod span_tests {
    use super::*;

    #[test]
    fn block_ranges_match_parsed_blocks() {
        let src = "# 标题\n\n段落一。\n\n> 引用\n\n- 列表\n- 项二\n\n```rust\nfn x() {}\n```\n\n|a|b|\n|-|-|\n|1|2|\n\n---\n\n末段";
        let blocks = parse(src);
        let ranges = block_source_ranges(src);
        assert_eq!(blocks.len(), ranges.len(), "块数与区间数必须一致");
        let mut end = 0;
        for (i, r) in ranges.iter().enumerate() {
            assert!(r.start >= end && r.end <= src.len(), "区间无序越界: {r:?}");
            assert!(r.end > r.start);
            end = r.end;
            // 每个区间的内容还原后应包含块的核心特征
            let text = &src[r.clone()];
            match i {
                0 => assert!(text.contains("# 标题")),
                4 => assert!(text.contains("fn x")),
                7 => assert!(text.contains("末段")),
                _ => {}
            }
        }
    }

    #[test]
    fn frontmatter_is_skipped() {
        let src = "---\ntitle: x\n---\n\n正文一段";
        let blocks = parse(src);
        let ranges = block_source_ranges(src);
        assert_eq!(blocks.len(), 1);
        assert_eq!(ranges.len(), 1);
        assert!(!ranges[0].contains(&0usize)); // 不从 frontmatter 开始
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 块级增量解析审计：批量随机的插入/删除编辑，凡增量路径肯接的（返回 Some），
    /// 结果必须与全文解析完全一致（blocks 与 ranges 都相等）。
    #[test]
    fn incremental_matches_full_parse() {
        let corpus = [
            "段落一。\n\n段落二有 `代码` 和 **加粗**。\n\n段落三。",
            "# 标题\n\n- 列表项一\n- 列表项二\n  - 嵌套项\n\n另一段。",
            "1. 有序列表\n2. 第二项\n\n> 引用一行\n> 再一行\n\n---\n\n结尾段。",
            "```rust\nfn main() {\n    let x = 1;\n}\n```\n\n围栏后面的段落。",
            "| 列一 | 列二 |\n|---|---|\n| a | b |\n| c | d |\n\n表格后的段落。",
            "组标题\n======\n\n子标题\n------\n\nSetext 之后还有一段普通文字。",
            "---\ntitle: 示例\n---\n\nfrontmatter 之后的正文段落。\n\n再来一段。",
            "行内公式 $a+b$ 与 $5-$10 货币，块级公式：\n\n$$\nE = mc^2\n$$\n\n公式后的段落。",
            "- 项一\n\n- 项二\n\n空行隔开的松列表，删掉空行要合并，补回来要拆开。",
            "> [!NOTE]\n> 提示内容\n\n普通段落。\n\n```\n围栏里放一个空行\n\n围栏还在继续\n```\n\n尾段。",
            "段落，末尾有两个空格的硬换行  \n下一行内容。\n\n<span>原样 HTML</span> 混在段落里。",
            "- 外层\n  - 内层\n    1. 再嵌套\n       继续行\n\n外层之后的段落。",
        ];
        let inserts = [
            "x", "中", "\n", "# ", "- ", "1. ", "```", "\n```rust\n```\n", "\n> ", "\n\n\n",
            "|a|b|\n|-|-|\n", "$$y$$", "\\(z\\)", "$5-", "**粗**", "\n======", "  \n", "\n---\n",
        ];
        let removes = [0usize, 1, 2, 3, 6, 12];
        let mut state = 0x20261223u64;
        let mut rand = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % (1 << 30)
        };
        let (mut checked, mut incremental) = (0usize, 0usize);
        for before in corpus {
            let old = parse_document(before);
            // 采样编辑点:均摊 24 个,推进到字符边界
            let step = before.len().max(1) / 24 + 1;
            let mut start = 0;
            let positions: Vec<usize> = std::iter::from_fn(|| {
                if start > before.len() {
                    return None;
                }
                let p = start;
                start += step;
                let mut p = p;
                while p < before.len() && !before.is_char_boundary(p) {
                    p += 1;
                }
                Some(p)
            })
            .collect();
            for &start in &positions {
                for &rem in &removes {
                    if start + rem > before.len() || !before.is_char_boundary(start + rem) {
                        continue;
                    }
                    let ins = inserts[rand() % inserts.len()];
                    let after = format!(
                        "{}{}{}",
                        &before[..start],
                        ins,
                        &before[start + rem..]
                    );
                    let full = parse_document(&after);
                    if let Some(inc) = parse_incremental(
                        &after,
                        start,
                        rem,
                        ins,
                        &old,
                    ) {
                        assert_eq!(inc.blocks, full.blocks, "blocks 不一致（位置 {} 删 {} 插 {:?}）", start, rem, ins);
                        assert_eq!(inc.ranges, full.ranges, "ranges 不一致（位置 {} 删 {} 插 {:?}）", start, rem, ins);
                        assert_eq!(inc.meta_end, full.meta_end);
                        incremental += 1;
                    }
                    checked += 1;
                }
            }
        }
        // 守卫会让脚注/引用定义、frontmatter 一类编辑退全量,但整体命中率不该太低
        assert!(incremental * 5 > checked * 3, "增量命中率太低: {incremental}/{checked}");
    }

    #[test]
    fn incremental_guards_fall_back() {
        // 全篇定义在:脚注 / 引用式链接定义 → 退全量
        assert!(has_global_definitions("正文[^1]引用。\n\n[^1]: 脚注定义"));
        assert!(has_global_definitions("见 [文档][doc]\n\n[doc]: https://example.com"));
        assert!(!has_global_definitions("普通 [链接](https://example.com) 不算"));
        assert!(!has_global_definitions("纯文本没有任何定义"));
        // frontmatter 动了 → None
        let before = parse_document("---\ntitle: t\n---\n\n正文。");
        assert!(parse_incremental("---\ntitle: x\n---\n\n正文。", 4, 1, "x", &before).is_none());
        // 未闭合围栏吞到全文(没有闭合行) → None
        let text = "零段。\n\n前一段。\n\n另一段。\n\n尾段。\n\n末段。";
        let before = parse_document(text);
        assert!(parse_incremental("零段。\n\n前一段。\n\n```开另一段。\n\n尾段。\n\n末段。", text.find("另一段").unwrap(), 0, "```开", &before).is_none());
        // 窗口本来就盖到文末时,围栏没闭合也是全文的真相:按窗口解析的结果与全量一致
        let before = parse_document("前一段。\n\n另一段。");
        let after = "```开前一段。\n\n另一段。";
        let full = parse_document(after);
        if let Some(inc) = parse_incremental(after, 0, 0, "```开", &before) {
            assert_eq!(inc.blocks, full.blocks);
            assert_eq!(inc.ranges, full.ranges);
        }
        // 插入围栏行会翻转后面所有围栏的开/闭角色(奇偶性),末尾围栏变成未闭合 → 窗口
        // 扩到全文都找不到闭合,退全量——结果仍然正确,只是这一次击键慢
        let before = parse_document("前一段。\n\n```\ncode\n```\n\n尾段。");
        let after = "```开前一段。\n\n```\ncode\n```\n\n尾段。";
        let full = parse_document(after);
        assert!(parse_incremental(after, 0, 0, "```开", &before).is_none());
        // 后面还有一对围栏也一样:动了定界符就保守退全量(结果由全量保证正确)
        let before = parse_document("第一段\n\n```\n甲\n```\n\n```\n乙\n```\n\n尾段。");
        let after = "第```\n一段\n\n```\n甲\n```\n\n```\n乙\n```\n\n尾段。";
        assert!(parse_incremental(after, 3, 0, "```\n", &before).is_none());
        // 围栏内容里正常打字(不碰定界符) → 走增量,结果与全量一致
        let before = parse_document("前一段。\n\n```\ncode\n```\n\n尾段。");
        let after = "前一段。\n\n```\nmore code\n```\n\n尾段。";
        let full = parse_document(after);
        let inc = parse_incremental(after, 20, 0, "more ", &before)
            .expect("围栏内容里打字就该走增量");
        assert_eq!(inc.blocks, full.blocks);
        assert_eq!(inc.ranges, full.ranges);
    }

    fn block_kind(block: &Block) -> &'static str {
        match block {
            Block::Heading { .. } => "Heading",
            Block::Paragraph(_) => "Paragraph",
            Block::Code { .. } => "Code",
            Block::Quote(_) => "Quote",
            Block::Callout { .. } => "Callout",
            Block::List { .. } => "List",
            Block::Table { .. } => "Table",
            Block::Rule => "Rule",
            Block::RawHtml(_) => "RawHtml",
            Block::FootnoteDefinition { .. } => "FootnoteDefinition",
            Block::Math(_) => "Math",
        }
    }

    /// 与编辑器同一条路径维护的惰性文档：全文、块索引、全篇定义标记。
    struct Session {
        text: String,
        blocks: Blocks,
        flags: DocFlags,
    }

    impl Session {
        fn open(text: &str) -> Self {
            Self { text: text.into(), blocks: Blocks::scan(text.to_string().into(), |_, _| {}), flags: DocFlags::scan(text) }
        }

        /// 与整篇解析逐项对账：块数、区间、frontmatter 终点、每一块（取到的可能是缓存里
        /// 留下的那一块）、遍历顺序。
        fn check(&self, note: &str) {
            let full = parse_document(&self.text);
            assert_eq!(self.blocks.len(), full.blocks.len(), "块数 {note}");
            assert_eq!(self.blocks.meta_end(), full.meta_end, "frontmatter 终点 {note}");
            assert_eq!(self.blocks.ranges(), &full.ranges[..], "块区间 {note}");
            for (ix, expect) in full.blocks.iter().enumerate() {
                assert_eq!(self.blocks.get(ix).as_deref(), Some(expect), "第 {ix} 块 {note}\n{}", self.text);
            }
            let mut walked = Vec::new();
            self.blocks.for_each(|_, block| walked.push(block.clone()));
            assert_eq!(walked, full.blocks, "遍历顺序 {note}");
        }

        /// 与 `Viewer::edit` 同一条路径：能走窗口就只换窗口里的块（返回 true），拿不准退回
        /// 全量重扫。
        fn edit(&mut self, start: usize, removed: usize, inserted: &str) -> bool {
            let after = format!("{}{}{}", &self.text[..start], inserted, &self.text[start + removed..]);
            let before = self.flags;
            self.flags.after_edit(&after, start, start + inserted.len());
            let window = (before == self.flags && !self.blocks.eager()).then(|| {
                parse_window(
                    &after,
                    start,
                    removed,
                    inserted,
                    &self.blocks,
                    self.blocks.meta_end(),
                    self.flags,
                    |ix| matches!(self.blocks.get(ix).as_deref(), Some(Block::Code { .. })),
                )
            });
            self.text = after;
            match window.flatten() {
                Some(window) => {
                    self.blocks.replace_window(self.text.clone().into(), window);
                    true
                }
                None => {
                    self.blocks = Blocks::scan(self.text.clone().into(), |_, _| {});
                    self.flags = DocFlags::scan(&self.text);
                    false
                }
            }
        }

        /// 这次编辑会盖到的窗口 `[head, tail_start)`（走不了窗口返回 `None`），不动文档。
        fn window_span(&self, start: usize, removed: usize, inserted: &str) -> Option<(usize, usize)> {
            let after = format!("{}{}{}", &self.text[..start], inserted, &self.text[start + removed..]);
            let window = parse_window(
                &after,
                start,
                removed,
                inserted,
                &self.blocks,
                self.blocks.meta_end(),
                self.flags,
                |ix| matches!(self.blocks.get(ix).as_deref(), Some(Block::Code { .. })),
            )?;
            Some((window.head, window.tail_start))
        }
    }

    /// 渲染层每帧克隆一份文档：帧里按需解析出来的块要留在共用的缓存里，后面的帧直接
    /// 取；编辑之后还攥在手里的旧克隆读不到缓存、也写不进去，不会把旧块塞给新文档。
    #[test]
    fn block_cache_is_shared_between_clones() {
        let mut session = Session::open("# 标题\n\n第一段。\n\n第二段。\n\n第三段。");
        let frame = session.blocks.clone();
        let parsed = frame.get(1).expect("第 1 块该在");
        assert!(Arc::ptr_eq(&parsed, &session.blocks.get(1).unwrap()), "克隆里解析的块要留给原件");
        assert!(Arc::ptr_eq(&parsed, &session.blocks.clone().get(1).unwrap()), "下一帧不该重新解析");
        assert_eq!(frame.get(9), None, "越界返回 None");

        // 第一段开头插一个字：旧克隆还按旧区间表取块
        let stale = session.blocks.clone();
        let at = session.text.find("第一段").expect("找得到第一段");
        assert!(session.edit(at, 0, "改"));
        let old = stale.get(1).unwrap();
        let new = session.blocks.get(1).unwrap();
        assert_eq!(old, parsed, "旧克隆看到的是编辑前的块");
        assert_ne!(old, new, "原件看到的是编辑后的块");
        assert_eq!(session.blocks.get(1).unwrap(), new, "旧克隆取过的块不会盖掉新块");
        for ix in 0..session.blocks.len() {
            assert!(!Arc::ptr_eq(&old, &session.blocks.get(ix).unwrap()), "第 {ix} 块不该是旧克隆写进来的");
        }
        session.check("旧克隆取过块之后");
    }

    /// 分片区间表与扁平模型对账：逐块取、按起点/终点数块（含整体平移）、分片大小的不变量。
    #[test]
    fn range_table_matches_flat_model() {
        let src: String = (0..5200).map(|i| format!("段落 {i}。\n\n")).collect();
        let full = parse_document(&src);
        let table = RangeTable::from_parts(full.ranges.clone(), full.continues.clone());
        let flat_starts = |byte: usize| full.ranges.partition_point(|r| r.start <= byte);
        let flat_ends = |byte: usize| full.ranges.partition_point(|r| r.end <= byte);
        let mut bytes: Vec<usize> = vec![0, src.len() + 5];
        for r in &full.ranges {
            bytes.extend([r.start, r.start.saturating_sub(1), r.start + 1, r.end, r.end.saturating_sub(1)]);
        }
        for byte in bytes {
            assert_eq!(table.starts_until(byte), flat_starts(byte), "起点计数 byte={byte}");
            assert_eq!(table.ends_until(byte), flat_ends(byte), "终点计数 byte={byte}");
        }
        for shift in [-300isize, -1, 0, 7, 5000] {
            let flat = full.ranges.partition_point(|r| (r.start as isize + shift) < 12345isize);
            assert_eq!(table.starts_shifted_until(shift, 12345), flat, "平移 {shift}");
        }
        for ix in 0..=table.len() {
            assert_eq!(table.get(ix), full.ranges.get(ix).cloned(), "区间 {ix}");
            assert_eq!(table.continues(ix), full.continues.get(ix).copied(), "拆段 {ix}");
        }
        assert_eq!(table.first(), Some(full.ranges[0].clone()));
        check_chunks(&table);
        let empty = RangeTable::default();
        assert_eq!((empty.len(), empty.get(0), empty.first(), empty.starts_until(9), empty.ends_until(9)), (0, None, None, 0, 0));
    }

    /// 分片不变量：片首下标首尾相接，末片之前的片不小于半片、任何片不超过两片。
    fn check_chunks(table: &RangeTable) {
        let mut at = 0;
        for (i, c) in table.chunks.iter().enumerate() {
            assert_eq!(c.first_ix, at, "第 {i} 片的首下标");
            assert!(c.len() > 0, "没有空气片");
            assert!(c.len() <= 2 * TABLE_CHUNK, "第 {i} 片太大 {}", c.len());
            if i + 1 < table.chunks.len() {
                assert!(c.len() >= TABLE_CHUNK / 2, "第 {i} 片太小 {}", c.len());
            }
            at += c.len();
        }
        assert_eq!(at, table.len());
    }

    /// 随机差分：几千次 `splice`（窗口位置、新块数、文本增减都随机），每一步与扁平模型
    /// 逐块对账并查分片不变量；窗口后面的片必须原样共享（数据没有重建）。
    #[test]
    fn range_table_splice_matches_flat_model() {
        let src: String = (0..5200).map(|i| format!("段落 {i}。\n\n")).collect();
        let full = parse_document(&src);
        let mut table = RangeTable::from_parts(full.ranges.clone(), full.continues.clone());
        let (mut model, mut flags) = (full.ranges.clone(), full.continues.clone());
        let mut state = 0x20261226u64;
        let mut rand = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % (1 << 30)
        };
        let mut shared_tail_checks = 0;
        for step in 0..3000 {
            let len = model.len();
            let head = rand() % (len + 1);
            let tail_start = (head + rand() % 60).min(len);
            // 新块从窗口起点（或前一块的终点）接着排
            let mut at = model[..head].last().map_or(0, |r| r.end + 1);
            let mut fresh = Vec::new();
            for _ in 0..rand() % 70 {
                fresh.push(at..at + 1 + rand() % 40);
                at = fresh.last().unwrap().end + 1;
            }
            let mut fresh_flags: Vec<bool> = (0..fresh.len()).map(|_| rand() % 4 == 0).collect();
            // 窗口后面的块挪到新块后面
            let delta = if tail_start < len { at as isize - model[tail_start].start as isize } else { 0 };
            let shift = |r: &Range<usize>| shift_range(r.clone(), delta);
            let expect: Vec<Range<usize>> = model[..head]
                .iter()
                .cloned()
                .chain(fresh.iter().cloned())
                .chain(model[tail_start..].iter().map(shift))
                .collect();
            let expect_flags: Vec<bool> =
                flags[..head].iter().chain(fresh_flags.iter()).chain(&flags[tail_start..]).copied().collect();
            // 窗口整片在一块里、并出来够大：后面的片不该重建
            let b = if tail_start > 0 { table.chunk_of_ix(tail_start - 1) } else { 0 };
            let expect_shared = table.chunk_of_ix(head) == b
                && table.chunks[b].len() - (tail_start - head) + fresh.len() >= TABLE_CHUNK / 2
                && b + 1 < table.chunks.len();
            let count_delta = expect.len() as isize - len as isize;
            let next = table.splice(head, tail_start, std::mem::take(&mut fresh), std::mem::take(&mut fresh_flags), delta);
            assert_eq!(next.len(), expect.len(), "块数 step={step}");
            assert_eq!(next.all(), expect, "区间 step={step}");
            assert_eq!(next.all_continues(), expect_flags, "拆段 step={step}");
            check_chunks(&next);
            if expect_shared {
                let tail = table.chunks.len() - b - 1;
                for (o, n) in table.chunks[b + 1..].iter().zip(&next.chunks[next.chunks.len() - tail..]) {
                    assert!(Arc::ptr_eq(&o.data, &n.data), "窗口后面的片要原样共享 step={step}");
                    assert_eq!((n.first_ix, n.start), ((o.first_ix as isize + count_delta) as usize, (o.start as isize + delta) as usize));
                }
                shared_tail_checks += 1;
            }
            for _ in 0..8 {
                let byte = rand() % (at + 50);
                assert_eq!(next.starts_until(byte), expect.partition_point(|r| r.start <= byte), "起点 step={step}");
                assert_eq!(next.ends_until(byte), expect.partition_point(|r| r.end <= byte), "终点 step={step}");
                let ix = rand() % (expect.len() + 2);
                assert_eq!(next.get(ix), expect.get(ix).cloned(), "取块 step={step}");
            }
            table = next;
            model = expect;
            flags = expect_flags;
        }
        assert!(shared_tail_checks > 1000, "共享检查要真的覆盖到：{shared_tail_checks}");
        // 末尾追加（空文档补占位块的路径）
        let mut table = RangeTable::default();
        for i in 0..3 {
            table.push(i * 10..i * 10 + 5, i == 1);
        }
        assert_eq!(table.all(), vec![0..5, 10..15, 20..25]);
        assert_eq!(table.all_continues(), vec![false, true, false]);
    }

    /// 环形缓存：下标相差槽位数整数倍的块共用一格，取出来仍是对的块；解析过的块数有上界，
    /// 槽位数不随块数增长；编辑后窗口前后的块按新下标还能命中。
    #[test]
    fn block_cache_ring_is_bounded_and_correct() {
        let src: String = (0..3000).map(|i| format!("第 {i} 段：**加粗** `代码`。\n\n")).collect();
        let full = parse_document(&src);
        let mut session = Session::open(&src);
        for ix in (0..2000).chain([1024, 0, 2048, 1024, 1, 2999]) {
            assert_eq!(session.blocks.get(ix).as_deref(), Some(&full.blocks[ix]), "第 {ix} 块");
        }
        {
            let cache = session.blocks.cache.borrow();
            assert!(cache.blocks <= CACHE_BLOCKS, "留的块有上界：{}", cache.blocks);
            assert!(cache.bytes <= CACHE_BYTES, "留的字节有上界：{}", cache.bytes);
            assert!(cache.slots.len() <= CACHE_SLOTS, "槽位数不随块数增长");
            let live: Vec<_> = cache.slots.iter().flatten().collect();
            assert_eq!(live.len(), cache.blocks, "块数计数与槽里的一致");
            assert_eq!(live.iter().map(|c| c.bytes as usize).sum::<usize>(), cache.bytes, "字节计数与槽里的一致");
            assert!(live.iter().all(|c| c.ix < session.blocks.len()));
        }
        // 留几块在缓存里：窗口前的、窗口里的、窗口后的、离得远的各一个
        for ix in [1400, 1499, 1500, 1700, 2500] {
            session.blocks.get(ix);
        }
        let cached = |session: &Session, ix: usize| session.blocks.cache.borrow().lookup(ix);
        let before = |ix| cached(&session, ix).unwrap_or_else(|| panic!("第 {ix} 块该在缓存里"));
        let (old_1400, old_1499, old_1700) = (before(1400), before(1499), before(1700));
        let at = session.text.find("第 1500 段").unwrap();
        // 编辑后：窗口后面的块挪了 3 个字节，缓存里那些块的内联区间要跟着挪
        assert!(session.edit(at, 0, "新"), "要走到窗口路径");
        assert!(Arc::ptr_eq(&cached(&session, 1400).unwrap(), &old_1400), "窗口前的块原样留着");
        let fresh = cached(&session, 1499).expect("窗口里换成了新解析的块");
        assert!(!Arc::ptr_eq(&fresh, &old_1499), "窗口里的旧块丢掉了");
        let moved = cached(&session, 1700).expect("挪了位的块留在了缓存里");
        assert!(!Arc::ptr_eq(&moved, &old_1700), "挪了位的块换了新对象");
        assert!(Arc::ptr_eq(&moved, &session.blocks.get(1700).unwrap()), "第 1700 块直接命中缓存");
        assert!(cached(&session, 2500).is_some(), "更远的块也留下来了");
        let ix = session.blocks.starts_until(session.text.find("第 1700 段").unwrap()) - 1;
        assert_eq!(ix, 1700);
        assert_eq!(session.blocks.get(ix).as_deref(), Some(&full.blocks[1700]));
        session.check("环形缓存编辑后");
    }

    /// 窗口必须有界：空行隔开的块互不牵连，编辑点落在长文档中间时窗口只盖两侧相邻的几块，
    /// 不往后铺到全文末尾（否则每次击键都是全文的代价）。
    #[test]
    fn window_stops_at_blank_lines() {
        let src: String = (0..2000)
            .flat_map(|i| [format!("## 第 {i} 节\n\n"), format!("第 {i} 段：**加粗** `代码`。\n\n"), format!("- 第 {i} 项甲\n- 第 {i} 项乙\n\n")])
            .collect();
        let mut session = Session::open(&src);
        for (needle, insert) in [("第 1000 段", "新"), ("- 第 1000 项甲", "新"), ("## 第 1000 节", "新"), ("第 1000 段", "\n\n\n")] {
            let at = session.text.find(needle).unwrap();
            let (head, tail) = session.window_span(at, 0, insert).expect("要走到窗口路径");
            assert!(tail - head <= 5, "{needle} 插 {insert:?} 的窗口 [{head}, {tail}) 太大");
            assert!(session.edit(at, 0, insert), "要走到窗口路径");
        }
        session.check("长文档中间编辑后");
    }

    /// 代码块后面紧跟的那一块里打字必须走窗口：窗口多盖的前一块是代码块，围栏守卫不能把
    /// "删除区域整个在代码块前面"当成擦到了闭合围栏——技术文档里"代码块后面接一段文字"
    /// 到处都是，在那里打字每键都退全量的话，增量解析等于没有。
    #[test]
    fn typing_after_a_code_block_keeps_the_window() {
        let text = "前文一段。\n\n```rust\nfn a() {}\n```\n\n## 代码块后面的标题\n\n代码块后面的段落。\n\n> 后面的引用\n";
        let mut session = Session::open(text);
        for (needle, skip, name) in [("## 代码块后面的标题", 3, "标题"), ("代码块后面的段落", 3, "段落"), ("> 后面的引用", 2, "引用")] {
            let at = session.text.find(needle).unwrap();
            assert!(session.edit(at, 0, "x"), "在 {name}开头打字要走窗口");
            session.check(&format!("在 {name}开头打了一个字"));
            assert!(session.edit(at, 1, ""), "删掉 {name}开头的字要走窗口");
            session.check("删掉");
            assert!(session.edit(at + skip, 0, "y"), "在 {name}文字里打字要走窗口");
            session.check(&format!("在 {name}文字里打了一个字"));
            assert!(session.edit(at + skip, 1, ""), "删掉 {name}文字里的字要走窗口");
            session.check("删掉");
        }
        // 真的动到围栏才退全量：从代码块内容一路删过闭合行
        let close = session.text.find("```\n\n## 代码块后面的标题").unwrap();
        let inside = session.text.find("fn a() {}\n").unwrap() + "fn a() {}\n".len();
        assert!(!session.edit(inside, close + 3 - inside, ""), "删掉闭合围栏要退全量");
        session.check("删掉闭合围栏后");
    }

    /// 目录按窗口拼接的结果要与"编辑后整篇重新收集"逐条一致（文字和块下标），换进来的条目
    /// 范围要正好盖住窗口里的标题——目录宽度缓存按这个范围只重量那几条。
    #[test]
    fn toc_splice_matches_a_fresh_collect() {
        let mut state = 0x1226u64;
        let mut rand = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % (1 << 30)
        };
        let inserts = ["x", "中", "\n", "\n\n", "# ", "## ", "### ", "```\n", "- "];
        let (mut spliced, mut unchanged) = (0usize, 0usize);
        for doc_ix in 0..10 {
            let mut src = String::new();
            for i in 0..80 {
                src.push_str(&match rand() % 5 {
                    0 => format!("## 第 {i} 节：标题\n\n"),
                    1 => format!("段落 {i}，带 **粗** 和 `代码`。\n\n"),
                    2 => format!("- 项 {i}\n- 第二项\n\n"),
                    3 => format!("# 大标题 {i}\n\n"),
                    _ => format!("```\ncode {i}\n```\n\n"),
                });
            }
            for step in 0..150 {
                let doc = parse_document(&src);
                let toc = collect_headings(&doc.blocks);
                let mut start = rand() % (src.len() + 1);
                while !src.is_char_boundary(start) {
                    start += 1;
                }
                let inserted = inserts[rand() % inserts.len()];
                let after = format!("{}{}{}", &src[..start], inserted, &src[start..]);
                let note = format!("第 {doc_ix} 篇 第 {step} 步：位置 {start} 插 {inserted:?}");
                let window = parse_window(&after, start, 0, inserted, &doc, doc.meta_end, DocFlags::scan(&src), |ix| {
                    matches!(doc.blocks.get(ix), Some(Block::Code { .. }))
                });
                if let Some(window) = window {
                    let (head, count) = (window.head, window.blocks.len());
                    let mut in_window = collect_headings(&window.blocks);
                    for entry in &mut in_window {
                        entry.block_ix += head;
                    }
                    // 旧目录里落在窗口里的那一段
                    let (first, last) = (
                        toc.partition_point(|entry| entry.block_ix < head),
                        toc.partition_point(|entry| entry.block_ix < window.tail_start),
                    );
                    let mut spliced_toc = toc.clone();
                    match splice_headings_in_place(&mut spliced_toc, head, window.tail_start, count, &window.blocks) {
                        None => {
                            // 没变:窗口里的标题与旧目录里那一段逐条相同,块数也没变
                            assert_eq!(count as isize - (window.tail_start - head) as isize, 0, "{note}");
                            assert_eq!(in_window, toc[first..last], "{note}");
                            unchanged += 1;
                        }
                        Some((fresh, replaced)) => {
                            assert_eq!(spliced_toc, collect_headings(&parse_document(&after).blocks), "{note}");
                            assert!(in_window.iter().all(|entry| (head..head + count).contains(&entry.block_ix)), "{note}");
                            assert_eq!(&spliced_toc[fresh.clone()], &in_window[..], "{note}");
                            assert_eq!(replaced, last - first, "{note}: 被换掉的条数就是窗口里的旧条目数");
                            assert_eq!(spliced_toc.len() + replaced, toc.len() + fresh.len(), "{note}");
                            assert!(fresh.start.checked_sub(1).map_or(true, |i| spliced_toc[i].block_ix < head), "{note}");
                            assert!(spliced_toc.get(fresh.end).is_none_or(|entry| entry.block_ix >= head + count), "{note}");
                            spliced += 1;
                        }
                    }
                }
                src = after;
            }
        }
        assert!(spliced > 300 && unchanged > 100, "两种结果都要覆盖到：拼接 {spliced}，没变 {unchanged}");
    }

    /// 随机长文档上的窗口审计：各种块随机拼成几百块的文档，随机编辑几百步，每一步都与整篇
    /// 解析对账；走窗口的编辑窗口都不能大（窗口一旦失去上界，每次击键就都是全文的代价）。
    /// 插入围栏定界符的编辑除外：围栏是"吞到闭合"的，窗口按规矩要伸到闭合行。
    #[test]
    fn window_is_bounded_on_random_documents() {
        const LINES: [&str; 6] = [
            "段落文字 **加粗** `代码`。",
            "普通一行，带 [链接](https://a.b) 和 *斜体*。",
            "行尾两个空格  ",
            "$x^2$ 行内公式一行。",
            "第三行文字没有记号",
            "Setext 底下这行",
        ];
        let mut state = 0x20261227u64;
        let mut rand = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % (1 << 30)
        };
        let inserts = ["x", "中", "\n", "# ", "- ", "1. ", "```", "\n```\n", "> ", "\n\n", "  ", "\n  ", "**粗**", "---\n", "    ", "$$"];
        let (mut windows, mut biggest) = (0usize, 0usize);
        let (mut took_count, mut fell_count) = (0usize, 0usize);
        for doc in 0..24 {
            let mut src = String::new();
            for i in 0..240 {
                let piece = match rand() % 20 {
                    0..=2 => format!("## 第 {i} 节 标题\n"),
                    3..=9 => {
                        let lines = 1 + rand() % 4;
                        (0..lines).map(|_| LINES[rand() % LINES.len()]).collect::<Vec<_>>().join("\n")
                    }
                    10..=12 => "- 第一项\n- 第二项 **粗**\n  - 嵌套项\n    续行".to_owned(),
                    13..=14 => "- 松散甲\n\n- 松散乙\n\n   缩进三格的续行".to_owned(),
                    15..=16 => "1. 有序一\n2. 有序二\n3) 换个记号".to_owned(),
                    17 => "> 引用一行\n> 引用二行\n\n> 空行后的引用".to_owned(),
                    18 => "> [!NOTE] 提示标题\n> 提示内容 **粗**".to_owned(),
                    _ => [
                        "```rust\nfn x() {}\n```",
                        "| 列一 | 列二 |\n|---|---|\n| a | b |",
                        "---",
                        "$$\nx = 1\n$$",
                        "    缩进代码块",
                        "<!-- 注释 -->",
                    ][i % 6]
                    .to_owned(),
                };
                src.push_str(&piece);
                src.push_str("\n\n");
            }
            let mut session = Session::open(&src);
            session.check("打开");
            for step in 0..160 {
                let mut start = rand() % (session.text.len() + 1);
                while !session.text.is_char_boundary(start) {
                    start += 1;
                }
                let mut removed = [0, 1, 2, 3, 5, 9][rand() % 6].min(session.text.len() - start);
                while !session.text.is_char_boundary(start + removed) {
                    removed += 1;
                }
                let inserted = inserts[rand() % inserts.len()];
                let note = format!("第 {doc} 篇 第 {step} 步：位置 {start} 删 {removed} 插 {inserted:?}");
                let span = session.window_span(start, removed, inserted);
                // 围栏代码块、HTML 块是"吞到闭合"的整块：在里头编辑，窗口按规矩要伸到闭合处
                let inside = session.blocks.get(session.blocks.starts_until(start).checked_sub(1).unwrap_or(0));
                let swallowed = matches!(inside.as_deref(), Some(Block::Code { .. } | Block::RawHtml(_)));
                let took = session.edit(start, removed, inserted);
                assert_eq!(took, span.is_some(), "{note}");
                session.check(&note);
                if took { took_count += 1; } else { fell_count += 1; }
                if let Some((head, tail)) = span {
                    windows += 1;
                    if !swallowed && !inserted.contains("```") {
                        let around = session.text.get(start.saturating_sub(400)..(start + 600).min(session.text.len())).unwrap_or("");
                        assert!(tail - head <= 16, "窗口 [{head}, {tail}) 太大：{note}\n{around}");
                    }
                    biggest = biggest.max(tail - head);
                }
            }
        }
        // 退全量只能是少数:守卫写宽了(比如把"编辑点前面是代码块"当成擦到了围栏),常见的编辑
        // 就会每键全文重扫,而正确性测试照样全绿。2026-12-26 实测 88%
        assert!(took_count * 5 > (took_count + fell_count) * 4, "走窗口的太少了：{took_count} 对 {fell_count}");
        assert!(windows > 2000, "窗口路径要真的覆盖到：{windows}");
        assert!(biggest > 6, "大窗口（围栏伸到闭合行）也要覆盖到：{biggest}");
    }

    /// 惰性文档审计：打开时分窗扫描的块索引、逐块按需解析的结果与整篇解析一致；再做
    /// 一连串随机编辑（与编辑器同一条路径），每一步都对账。带全篇定义的文档整篇常驻，
    /// 编辑一律退回全量，也在其中。
    #[test]
    fn lazy_blocks_match_full_parse() {
        let corpus = [
            "段落一。\n\n段落二有 `代码` 和 **加粗**。\n\n段落三。",
            "# 标题\n\n- 列表项一\n- 列表项二\n  - 嵌套项\n\n另一段。",
            "1. 有序\n2. 第二项\n\n> 引用一行\n> 再一行\n\n---\n\n结尾段。",
            "```rust\nfn main() {\n    let x = 1;\n}\n```\n\n围栏后面的段落。",
            "| 列一 | 列二 |\n|---|---|\n| a | b |\n\n表格后的段落。",
            "---\ntitle: 示例\n---\n\nfrontmatter 之后的正文段落。\n\n再来一段。",
            "正文[^1]里带脚注。\n\n[^1]: 脚注定义\n\n[文档][doc]\n\n[doc]: https://example.com",
            "a\n\n---\n\ntitle: x\n\n---\n\nb",
            "   - 列表项甲\n\n  缩进段落\n\n    缩进四格\n\n后文段落。\n\n1. 有序\n\n2. 第二项\n\n- 换记号",
            "[^1]: 脚注\n\n    缩进续行\n\n正文[^1]。\n\n> 引用\n\n    代码",
        ];
        let inserts = [
            "x", "中", "\n", "# ", "- ", "1. ", "```", "\n```rust\n```\n", "\n> ", "\n\n\n", "|a|b|\n|-|-|\n",
            "$$y$$", "**粗**", "\n======", "  \n", "\n---\n", "[^1]: 注\n", "[d]: https://a.b\n", "\n...\n",
        ];
        let mut state = 0x20261225u64;
        let mut rand = move || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % (1 << 30)
        };
        let (mut windows, mut rescans) = (0usize, 0usize);
        for before in corpus {
            let mut session = Session::open(before);
            session.check("打开");
            assert_eq!(session.blocks.eager(), has_global_definitions(before), "带全篇定义的文档整篇常驻");
            for step in 0..240 {
                let mut start = rand() % (session.text.len() + 1);
                while !session.text.is_char_boundary(start) {
                    start += 1;
                }
                let mut removed = [0, 1, 2, 3, 6, 12][rand() % 6].min(session.text.len() - start);
                while !session.text.is_char_boundary(start + removed) {
                    removed += 1;
                }
                let inserted = inserts[rand() % inserts.len()];
                let note = format!("第 {step} 步：位置 {start} 删 {removed} 插 {inserted:?}");
                if session.edit(start, removed, inserted) {
                    windows += 1;
                } else {
                    rescans += 1;
                }
                session.check(&note);
            }
        }
        // 随机插入里有全篇定义，文档很快转成整篇常驻；在那之前窗口路径该被充分走到
        assert!(windows > 300 && rescans > 200, "窗口 {windows} 次、全量 {rescans} 次：两条路径都该被走到");
    }

    /// 分窗扫描的接缝：窗口切在空行上，但空行不一定是块边界（松散列表、缩进代码、围栏、
    /// `<pre>` 里的空行）。一份超过三个窗口的中英混排长文，把各种构造轮着放到接缝上，
    /// 扫出来的块索引和逐块解析都要与整篇解析一致。
    #[test]
    fn window_scan_joins_on_every_construct() {
        let units = [
            "中文段落，带 `行内代码` 和 **加粗**，还有 $a+b$ 公式。这一段要长一点才好占地方，多写几句。\n\n",
            "- 松散列表项一\n\n- 松散列表项二\n\n  - 嵌套项\n\n",
            "```rust\nfn main() {\n\n    let x = 1;\n}\n```\n\n",
            "    缩进代码第一行\n\n    缩进代码还是同一块\n\n",
            "<pre>\n\n预格式化里的空行\n\n</pre>\n\n",
            "> 引用一行\n>\n> 引用另一行\n\n",
            "| 列一 | 列二 | 列三 |\n|---|---|---|\n| a | b | c |\n\n",
            "Setext 标题\n==========\n\n",
            "$$\nE = mc^2\n$$\n\n",
            "English paragraph with some *emphasis* and a [link](https://example.com).\n\n",
            "---\n\n",
        ];
        let mut text = String::new();
        while text.len() < SCAN_WINDOW * 3 {
            for unit in &units {
                text.push_str(unit);
            }
        }
        for skip in 0..48 {
            let source = format!("{}{text}", "铺垫段落。\n\n".repeat(skip));
            let full = parse_document(&source);
            let mut visited = Vec::new();
            let blocks = Blocks::scan(source.clone().into(), |_, block| visited.push(block.clone()));
            assert!(!blocks.eager());
            assert!(full.ranges.len() > 300);
            assert_eq!(blocks.ranges(), &full.ranges[..], "接缝对不上（铺垫 {skip} 段）");
            assert_eq!(visited, full.blocks, "扫描时交出的块（铺垫 {skip} 段）");
            for ix in (0..blocks.len()).step_by(7) {
                assert_eq!(blocks.get(ix).as_deref(), Some(&full.blocks[ix]), "第 {ix} 块（铺垫 {skip} 段）");
            }
        }
    }

    /// frontmatter 只认文档开头：正文里成对的 `---` 是分隔线 / Setext 标题，中间的内容不丢。
    #[test]
    fn frontmatter_only_at_document_start() {
        let cases: [(&str, &[&str], &[&str]); 9] = [
            ("a\n\n---\ntitle: x\n---\n\nb\n", &["Paragraph", "Rule", "Heading", "Paragraph"], &["a", "title: x", "b"]),
            ("a\n\n---\n\nb\n\n---\n\nc\n", &["Paragraph", "Rule", "Paragraph", "Rule", "Paragraph"], &["a", "b", "c"]),
            ("> \n> ---\n> 被吞的文字\n\n---\n\nb\n", &["Quote", "Rule", "Paragraph"], &["被吞的文字", "b"]),
            ("---\ntitle: x\n---\n\n# h\n", &["Heading"], &["h"]),
            ("---\ntitle: x\n...\n\n# h\n", &["Heading"], &["h"]),
            ("\n\n---\ntitle: x\n---\n正文紧跟在后\n\nb", &["Paragraph", "Paragraph"], &["正文紧跟在后", "b"]),
            ("---\n---\n\nb\n", &["Rule", "Rule", "Paragraph"], &["b"]),
            ("----\ntitle: x\n----\n\nb\n", &["Rule", "Heading", "Paragraph"], &["title: x", "b"]),
            ("  ---\ntitle: x\n  ---\n\nb\n", &["Rule", "Heading", "Paragraph"], &["title: x", "b"]),
        ];
        for (source, kinds, kept) in cases {
            let doc = parse_document(source);
            let got: Vec<&str> = doc.blocks.iter().map(|b| block_kind(b)).collect();
            assert_eq!(got, kinds, "{source:?}");
            let text = document_to_plain_text(&doc.blocks);
            for needle in kept {
                assert!(text.contains(needle), "{source:?} 丢了 {needle:?}：{text:?}");
            }
        }
        assert_eq!(frontmatter_end("---\ntitle: x\n---\n"), 17);
        assert_eq!(frontmatter_end("---\ntitle: x\n---"), 16);
        assert_eq!(frontmatter_end("\n\n---\r\ntitle: x\r\n---   \r\nrest"), 25);
        assert_eq!(frontmatter_end("---\n\n---\n"), 0, "头一行内容不能空");
        assert_eq!(frontmatter_end("---\n---\n"), 0, "头一行内容不能就是结尾");
        assert_eq!(frontmatter_end("---\ntitle: x\n"), 0, "没有结尾");
        assert_eq!(frontmatter_end("a\n\n---\ntitle: x\n---\n"), 0, "不在文档开头");
        assert_eq!(frontmatter_end(""), 0);
        // frontmatter 的三个事件在前，正文事件紧随其后；换行符统一成 \n，区间都是全文坐标
        let source = "---\r\ntitle: x\r\n---\r\n\r\n正文\r\n";
        let end = frontmatter_end(source);
        let all: Vec<(Event, Range<usize>)> = events(source).collect();
        assert!(matches!(&all[0], (Event::Start(Tag::MetadataBlock(_)), _)) && all[0].1 == (0..end), "{all:?}");
        assert!(matches!(&all[1], (Event::Text(t), _) if t.as_ref() == "title: x\n") && all[1].1 == (5..15), "{all:?}");
        assert!(matches!(&all[2], (Event::End(TagEnd::MetadataBlock(_)), _)), "{all:?}");
        assert!(matches!(&all[3], (Event::Start(Tag::Paragraph), _)) && all[3].1 == (end + 2..end + 10), "{all:?}");
        assert!(matches!(&all[4], (Event::Text(t), _) if t.as_ref() == "正文"), "{all:?}");
    }

    /// 带公式的块：块级公式、文字里的行内公式、表格与容器里的都算；代码块、纯文字不算。
    /// 编辑后下标表按窗口拼接。
    #[test]
    fn math_blocks_are_tracked_and_spliced() {
        let doc = parse_document("纯文字\n\n行内 $x+y$ 公式。\n\n```rust\nx\n```\n\n$$z$$\n\n| $a$ | b |\n|-|-|\n| c | $d$ |\n\n> 引用里 $q$\n\n- 列表\n  - **粗体 $w$**");
        let marked: Vec<usize> = (0..doc.blocks.len()).filter(|&ix| has_math(&doc.blocks[ix])).collect();
        assert_eq!(marked, [1, 3, 4, 5, 6], "{:?}", doc.blocks);
        // 窗口 [2, 5) 换成三块（两块带公式），窗口后的下标整体平移
        let window = parse_document("文字\n\n$$k$$\n\n行内 $m$\n");
        let mut spliced = marked.clone();
        splice_marks(&mut spliced, 2, 5, &window.blocks, has_math);
        assert_eq!(spliced, [1, 3, 4, 5, 6]);
        let window = parse_document("$$k$$\n\n行内 $m$\n");
        splice_marks(&mut spliced, 2, 5, &window.blocks, has_math);
        assert_eq!(spliced, [1, 2, 3, 4, 5]);
        let mut spliced = marked.clone();
        splice_marks(&mut spliced, 0, 0, &[], has_math);
        assert_eq!(spliced, marked, "空窗口原样");
        // 窗口里的块换了一遍但带公式的还是同几块:表不变,容量也不动(没重新分配)
        let window = parse_document("改过的纯文字\n\n$$k+1$$\n");
        let before = (spliced.clone(), spliced.capacity());
        splice_marks(&mut spliced, 2, 4, &window.blocks, has_math);
        assert_eq!((spliced.clone(), spliced.capacity()), before);
        splice_marks(&mut spliced, 0, doc.blocks.len(), &[], has_math);
        assert!(spliced.is_empty());
    }

    /// 全篇定义的标记增量维护：编辑碰到的首尾两行里写进了脚注 / 引用定义才翻成"有"，
    /// 别处编辑不翻；翻过就不翻回去。
    #[test]
    fn doc_flags_follow_edits() {
        let mut flags = DocFlags::scan("正文一段。\n\n正文二段。");
        let text = "正文一段。\n\n正文二段[^1]。";
        let at = text.find("[^1]").unwrap();
        flags.after_edit(text, at, at + 4);
        assert!(!flags.global_definitions, "引用不算定义");
        let text = "正文一段。\n\n[^1]: 脚注\n\n正文二段[^1]。";
        let at = text.find("[^1]:").unwrap();
        flags.after_edit(text, at, at + 5);
        assert!(flags.global_definitions);
        flags.after_edit("正文一段。\n\n正文二段[^1]。", 15, 17);
        assert!(flags.global_definitions, "删掉定义也要等下次全量才发现");
        // 定义是分几次敲出来的：每次编辑只看碰到的行，敲到 `]:` 那一下认出来
        let mut flags = DocFlags::scan("正文。\n");
        let mut text = "正文。\n".to_string();
        for ch in "[^1]:".chars() {
            text.push(ch);
            flags.after_edit(&text, text.len() - ch.len_utf8(), text.len());
        }
        assert!(flags.global_definitions);
        for (line, defined) in [
            ("正文 [^1]: x", false),
            ("  [^1]: x", true),
            ("    [^1]: x", false),
            ("[a]: https://x", true),
            ("[a]:x", false),
            ("[a]: (x)", true),
        ] {
            assert_eq!(DocFlags::scan(line).global_definitions, defined, "{line:?}");
        }
    }

    /// 回归:文字夹着转义数学(`\(z\)` 在一串中文中间)曾把显示串按源码偏移切开而 panic
    /// (偏移没算转义序列的 2↔1 字节差)。修复后顺带把尾段文本接回节点。
    #[test]
    fn math_bracket_between_text_no_panic() {
        for s in ["x\\(z\\)y", "一\\(z\\)二", "一 \\(z\\) 二", "\\(z\\)", "x\\[z\\]y", "一\\(z\\)"] {
            let _ = parse_document(s);
        }
        let blocks = parse("一\\(z\\)二");
        let Block::Paragraph(inlines) = &blocks[0] else { panic!("应为段落") };
        assert!(inlines.iter().any(|i| matches!(i, Inline::Math(_))), "应识别出公式: {inlines:?}");
        assert!(
            inlines.iter().any(|i| matches!(i, Inline::Text(t) if t.s.contains("二"))),
            "公式后的文字应保留: {inlines:?}"
        );
    }

    #[test]
    fn headings_and_paragraph() {
        let blocks = parse("# 标题一\n\n正文**加粗**和*斜体*。");
        assert_eq!(
            blocks,
            vec![
                Block::Heading { level: 1, inlines: vec![Inline::Text("标题一".into())] },
                Block::Paragraph(vec![
                    Inline::Text("正文".into()),
                    Inline::Strong(vec![Inline::Text("加粗".into())]),
                    Inline::Text("和".into()),
                    Inline::Emphasis(vec![Inline::Text("斜体".into())]),
                    Inline::Text("。".into()),
                ]),
            ]
        );
    }

    #[test]
    fn nested_list_and_quote() {
        let md = "- 外层\n  - 内层\n\n> 引用一段\n> > 再嵌套\n";
        let blocks = parse(md);
        // 空行后的块级引用是列表的兄弟节点，不在列表项里
        assert_eq!(blocks.len(), 2);
        let Block::List { ordered, start, items, .. } = &blocks[0] else {
            panic!("expected list, got {blocks:?}");
        };
        assert!(!ordered);
        assert_eq!(*start, 1);
        // 外层项 = 段落(外层) + 嵌套列表(内层)
        let nested = items[0]
            .iter()
            .find_map(|b| match b {
                Block::List { items, .. } => Some(items),
                _ => None,
            })
            .expect("外层项应包含嵌套列表");
        assert_eq!(nested.len(), 1);
        let Block::Quote(inner) = &blocks[1] else {
            panic!("expected quote, got {:?}", blocks[1]);
        };
        assert_eq!(inner.len(), 2, "外层引用 = 段落 + 嵌套引用");
        assert!(matches!(inner[1], Block::Quote(_)), "引用内层还是引用");
    }

    #[test]
    fn callout_marker_forms_are_recognised() {
        assert_eq!(callout_marker("[!NOTE]"), Some(("note", 7, false)));
        assert_eq!(callout_marker("[!note] 标题"), Some(("note", 8, false)));
        assert_eq!(callout_marker("[!WARNING]-"), Some(("warning", 11, true)));
        assert_eq!(callout_marker("[!tip]+ 提示"), Some(("tip", 8, false)));
        // 别名归到同一种
        assert_eq!(callout_marker("[!caution]"), Some(("warning", 10, false)));
        assert_eq!(callout_marker("[!FAQ]"), Some(("question", 6, false)));
        // 不认识的种类、后头不跟空白的、没有 ] 的都不是标记
        assert_eq!(callout_marker("[!自定义] 文字"), None);
        assert_eq!(callout_marker("[!note]标题"), None);
        assert_eq!(callout_marker("[note] 文字"), None);
        assert_eq!(callout_marker("普通文字"), None);
    }

    #[test]
    fn blockquote_with_marker_becomes_a_callout() {
        let src = "> [!NOTE] 看这里\n> 正文一行\n> 又一行\n";
        let blocks = parse(src);
        let [Block::Callout { kind, title, body }, ..] = &blocks[..] else {
            panic!("expected callout, got {blocks:?}");
        };
        assert_eq!(*kind, "note");
        assert_eq!(flatten_inlines(title), "看这里");
        assert_eq!(body.len(), 1, "标题后的行都是正文,连成一段");
        let Block::Paragraph(inlines) = &body[0] else { panic!("expected paragraph") };
        assert_eq!(flatten_inlines(inlines), "正文一行 又一行");
        // 区间不变:Callout 占的还是整个引用块
        let doc = parse_document(src);
        assert_eq!(doc.ranges, vec![0..src.len()]);
    }

    #[test]
    fn callout_without_title_and_fold_marker() {
        let blocks = parse("> [!WARNING]-\n> 内容\n");
        let [Block::Callout { kind, title, body }, ..] = &blocks[..] else {
            panic!("expected callout, got {blocks:?}");
        };
        assert_eq!(*kind, "warning");
        assert!(title.is_empty(), "没有自定义标题,渲染层给默认名：{title:?}");
        assert_eq!(body.len(), 1);
    }

    #[test]
    fn callout_title_ends_before_soft_break() {
        // 标题行下面紧跟着的正文(软换行连着)不算标题
        let src = "> [!TIP] 标题\n> 正文第一行\n>\n> 正文第二段\n";
        let blocks = parse(src);
        let [Block::Callout { title, body, .. }, ..] = &blocks[..] else {
            panic!("expected callout, got {blocks:?}");
        };
        assert_eq!(flatten_inlines(title), "标题");
        assert_eq!(body.len(), 2, "软换行连着的行归正文,空行分段");
        let Block::Paragraph(inlines) = &body[0] else { panic!("expected paragraph, got {:?}", body[0]) };
        assert_eq!(flatten_inlines(inlines), "正文第一行");
    }

    #[test]
    fn callout_inside_list_and_nested_quotes() {
        let blocks = parse("- 项\n\n  > [!TIP] 列表里的\n");
        let Block::List { items, .. } = &blocks[0] else { panic!("expected list") };
        let Block::Callout { kind, .. } = &items[0][1] else { panic!("expected callout in list item") };
        assert_eq!(*kind, "tip");

        let nested = parse("> [!NOTE] 外层\n> > [!WARNING] 内层\n");
        let [Block::Callout { body, .. }, ..] = &nested[..] else { panic!("expected callout") };
        assert!(matches!(body[0], Block::Callout { kind: "warning", .. }), "嵌套引用同样改写");
    }

    #[test]
    fn callout_title_line_with_escapes_entities_and_hard_breaks() {
        // 标题行里有源码和显示不逐字节对应的东西（转义、实体、硬换行、CRLF）时,
        // 标题和正文的拆分不能错位;拆出来的每个文本节点,区间切回原文要正是它那份源码。
        // 标记后面跟加粗这类行内节点时,标记文字与它之间的空格要留着,换行折成的空白不进正文
        let cases: [(&str, &str, &[(&str, &str)], &[(&str, &str)]); 11] = [
            ("> [!NOTE] a \\* b\n> 正文\n", "a * b", &[("a ", "a "), ("* b", "* b")], &[("正文", "正文")]),
            ("> [!NOTE] a &amp; b\n> 正文\n", "a & b", &[("a & b", "a &amp; b")], &[("正文", "正文")]),
            ("> [!NOTE] a &#20013; b\n> 正文\n", "a 中 b", &[("a 中 b", "a &#20013; b")], &[("正文", "正文")]),
            ("> [!NOTE] 标题  \n> 正文\n", "标题", &[("标题", "标题")], &[("正文", "正文")]),
            ("> [!NOTE] 标题\\\n> 正文\n", "标题", &[("标题", "标题")], &[("正文", "正文")]),
            ("> [!NOTE] 中文&hellip;x\r\n> 正文\n", "中文…x", &[("中文…x", "中文&hellip;x")], &[("正文", "正文")]),
            ("> [!NOTE] **粗** c \\\n> 正文\n", "粗 c", &[("粗", "粗"), (" c", " c")], &[("正文", "正文")]),
            ("> [!NOTE] a **b**\n> 正文\n", "a b", &[("a ", "a "), ("b", "b")], &[("正文", "正文")]),
            ("> [!NOTE] a **b** c\n> 正文\n", "a b c", &[("a ", "a "), ("b", "b"), (" c", " c")], &[("正文", "正文")]),
            ("> [!NOTE] a **b**\\\n> 正文\n", "a b", &[("a ", "a "), ("b", "b")], &[("正文", "正文")]),
            ("> [!NOTE] a **b**\n正文\n", "a b", &[("a ", "a "), ("b", "b")], &[("正文", "正文")]),
        ];
        fn text_nodes<'a>(inlines: &'a [Inline], src: &str, out: &mut Vec<(&'a str, String)>) {
            for inline in inlines {
                match inline {
                    Inline::Text(t) => out.push((t.s.as_str(), t.src.clone().and_then(|r| src.get(r)).unwrap_or_default().to_owned())),
                    Inline::Emphasis(c) | Inline::Strong(c) | Inline::Strikethrough(c) => text_nodes(c, src, out),
                    _ => {}
                }
            }
        }
        // 同一份内容放全文、放在别的块后面各解析一遍(区间不是从 0 起算)
        for prefix in ["", "前文一段\n\n"] {
            for (quote, title, title_nodes, body_nodes) in cases {
                let src = format!("{prefix}{quote}");
                let blocks = parse(&src);
                let [.., Block::Callout { title: t, body: b, .. }] = &blocks[..] else {
                    panic!("expected callout for {src:?}, got {blocks:?}");
                };
                assert_eq!(flatten_inlines(t), title, "{src:?}");
                let mut got = Vec::new();
                text_nodes(t, &src, &mut got);
                let want: Vec<(&str, String)> = title_nodes.iter().map(|(a, b)| (*a, b.to_string())).collect();
                assert_eq!(got, want, "{src:?} 标题");
                let [Block::Paragraph(inlines)] = &b[..] else {
                    panic!("expected one body paragraph for {src:?}, got {b:?}");
                };
                let mut got = Vec::new();
                text_nodes(inlines, &src, &mut got);
                let want: Vec<(&str, String)> = body_nodes.iter().map(|(a, b)| (*a, b.to_string())).collect();
                assert_eq!(got, want, "{src:?} 正文");
            }
        }
    }

    #[test]
    fn every_obsidian_callout_kind_and_alias_is_recognised() {
        // Obsidian 帮助文档列出的 13 个种类与全部别名(GitHub 的 note/tip/important/warning/caution 是子集);
        // 每个名字都要识别成 callout 并归到同一种
        const OBSIDIAN: &[(&str, &[&str])] = &[
            ("note", &[].as_slice()),
            ("abstract", &["summary", "tldr"]),
            ("info", &[]),
            ("todo", &[]),
            ("tip", &["hint", "important"]),
            ("success", &["check", "done"]),
            ("question", &["help", "faq"]),
            ("warning", &["caution", "attention"]),
            ("failure", &["fail", "missing"]),
            ("danger", &["error"]),
            ("bug", &[]),
            ("example", &[]),
            ("quote", &["cite"]),
        ];
        for (canonical, aliases) in OBSIDIAN {
            for name in std::iter::once(*canonical).chain(aliases.iter().copied()) {
                let blocks = parse(&format!("> [!{name}] 标题\n"));
                let [Block::Callout { kind, .. }, ..] = &blocks[..] else {
                    panic!("[!{name}] 没有识别成 callout: {blocks:?}");
                };
                assert_eq!(*kind, *canonical, "[!{name}] 应归到 {canonical}");
            }
        }
    }

    #[test]
    fn quotes_without_a_marker_stay_quotes() {
        let blocks = parse("> [!自定义] 不认识的种类\n> 内容\n\n> 普通引用\n\n> [!note]\n");
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0], Block::Quote(_)), "不认识的种类保持普通引用");
        assert!(matches!(blocks[1], Block::Quote(_)));
        assert!(matches!(blocks[2], Block::Callout { kind: "note", .. }), "无标题的标记照样是 callout");
    }

    #[test]
    fn ordered_list_start() {
        let blocks = parse("3. c\n4. d\n");
        let Block::List { ordered, start, items, .. } = &blocks[0] else {
            panic!("expected list");
        };
        assert!(ordered);
        assert_eq!(*start, 3);
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn fenced_code_keeps_lang_and_lines() {
        let blocks = parse("```rust fn main() {}\nlet a = 1;\nlet b = 2;\n```");
        let Block::Code { lang, lines } = &blocks[0] else {
            panic!("expected code");
        };
        assert_eq!(lang.as_deref(), Some("rust"));
        assert_eq!(lines, &["let a = 1;".to_string(), "let b = 2;".to_string()]);
    }

    #[test]
    fn table_header_and_rows() {
        let src = "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 |\n";
        let blocks = parse(src);
        let Block::Table { header, rows, cells } = &blocks[0] else {
            panic!("expected table, got {blocks:?}");
        };
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(flatten_inlines(&header[0]), "a");
        assert_eq!(flatten_inlines(&rows[0][1]), "2");
        assert_eq!(flatten_inlines(&rows[1][1]), "");
        // 每格的源码区间与格一一对应:从竖线之后到下一个竖线,行里少写的格区间为空
        assert_eq!(cells.header, vec![1..4, 5..8]);
        assert_eq!(cells.rows, vec![vec![21..24, 25..28], vec![31..34, 36..36]]);
        assert_eq!(&src[cells.header[0].clone()], " a ");
    }

    #[test]
    fn task_list_marker() {
        let blocks = parse("- [x] 完成\n- [ ] 待办\n");
        let Block::List { items, .. } = &blocks[0] else {
            panic!("expected list");
        };
        let Block::Paragraph(inlines) = &items[0][0] else {
            panic!("expected paragraph");
        };
        assert_eq!(flatten_inlines(inlines), "☑ 完成");
        let Block::Paragraph(inlines) = &items[1][0] else {
            panic!("expected paragraph");
        };
        assert_eq!(flatten_inlines(inlines), "☐ 待办");
    }

    #[test]
    fn yaml_frontmatter_is_skipped() {
        let blocks = parse("---\ntitle: hello\n---\n\n正文\n");
        assert_eq!(blocks, vec![Block::Paragraph(vec![Inline::Text("正文".into())])]);
    }

    #[test]
    fn link_and_image() {
        let blocks = parse("[GPUI](https://gpui.rs) 和 ![logo](img.png)");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(matches!(&inlines[0], Inline::Link { url, .. } if url == "https://gpui.rs"));
        assert_eq!(flatten_inlines(inlines), "GPUI 和 [图片:logo]");
    }

    #[test]
    fn image_only_paragraph() {
        let blocks = parse("![相对路径截图](截图测试.png)\n");
        assert_eq!(blocks.len(), 1, "单图片段落应只产生一个块");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines,
            &vec![Inline::Image { alt: "相对路径截图".into(), url: "截图测试.png".into() }],
            "单图片段落的行内内容应只有 Image 本身，实际 {:?}",
            inlines
        );
    }

    #[test]
    fn height_table_is_constant_and_locates_correctly() {
        let source = format!(
    "# 甲标题\n\n{}\n\n## 乙标题\n\n```rust\nfn x() {{}}\n```\n",
    "正文段落内容,长度足够折行。".repeat(50)
);
let blocks = parse(&source);
        let m = Metrics::new(1.0);
        let table = HeightTable::estimate(&blocks, &m, 800.0);
        assert!(table.total > 0.0);
        // 恒定性:多次 build 结果一致(静态、无运行时反馈)
        let again = HeightTable::estimate(&blocks, &m, 800.0);
        assert!((table.total - again.total).abs() < 1e-6);
        // 定位:locate(0) → 条目 0;locate(total) → 最后一块
        let (ix0, off0) = table.locate(0.0);
        assert_eq!((ix0, off0), (0, 0.0));
        let (ix_last, _) = table.locate(table.total);
        assert_eq!(ix_last, blocks.len() - 1);
        // 单调性:滚动目标越大,条目索引不回退
        let mut prev = 0;
        for f in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let (ix, _) = table.locate(table.total * f);
            assert!(ix >= prev, "locate 在 f={f} 处回退");
            prev = ix;
        }
        // 前缀和自洽:item_top(ix+1) - item_top(ix) ≥ 0
        for ix in 0..blocks.len() {
            assert!(table.item_top(ix + 1) >= table.item_top(ix));
        }
    }

    #[test]
    fn height_table_item_at_matches_linear_scan() {
        // item_at 是二分;与「从后往前找最后一个起点不大于目标」的线性扫描逐点对拍。
        // 掺进零高度条目(前缀和里出现相等的值),目标点也取到负数和文末留白里
        let mut heights = Vec::new();
        let mut state = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..400 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            heights.push(match state % 7 {
                0 => 0.0,
                k => 1.0 + k as f32 * 3.5,
            });
        }
        let table = HeightTable::from_heights(heights, 250.0);
        let n = table.prefix.len() - 1;
        for step in -2..=2700 {
            let px = step as f32 * 0.5;
            let linear = (0..=n).rev().find(|&j| table.item_top(j) <= px).unwrap_or(0);
            assert_eq!(table.item_at(px), linear, "px={px}");
        }
    }

    #[test]
    fn obsidian_wikilink_embed_becomes_image() {
        // pulldown 把 ![[x]] 拆成多个文本节点，重写必须先合并相邻 Text
        let blocks = parse("![[L1-p8-NGS测序原理.png]] 第一张图。\n\n带说明 ![[L2.png|300]] 后续。\n");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph");
        };
        assert_eq!(
            inlines[0],
            Inline::Image { alt: "L1-p8-NGS测序原理.png".into(), url: "L1-p8-NGS测序原理.png".into() }
        );
        assert_eq!(inlines[1], Inline::Text(" 第一张图。".into()));
        let Block::Paragraph(inlines) = &blocks[1] else {
            panic!("expected paragraph");
        };
        assert_eq!(flatten_inlines(inlines), "带说明 [图片:L2.png] 后续。");
        assert!(matches!(&inlines[1], Inline::Image { url, .. } if url == "L2.png"));
    }

    #[test]
    fn unclosed_markup_does_not_panic() {
        // 截断/残缺输入：解析不能 panic，且文本尽量保留
        let blocks = parse("**未闭合\n> 未闭合引用\n[未闭合链接(https://x");
        assert!(!flatten_blocks(&blocks).is_empty());
    }

    #[test]
    fn list_tightness_is_recorded() {
        let blocks = parse("- 甲\n- 乙\n");
        let Block::List { tight, items, .. } = &blocks[0] else {
            panic!("expected list");
        };
        assert_eq!(items.len(), 2);
        assert!(*tight, "项之间没有空行的是紧列表");

        let blocks = parse("- 甲\n\n- 乙\n");
        let Block::List { tight, .. } = &blocks[0] else {
            panic!("expected list");
        };
        assert!(!*tight, "项之间有空行的是松列表");
    }

    #[test]
    fn cjk_line_estimate_is_exact_per_character() {
        // 可用宽度 160px = 10 个全宽字符
        let lines = |n: usize| {
            est_line_count(&[Inline::Text("字".repeat(n).into())], 16.0, 160.0)
        };
        assert_eq!(lines(10), 1.0);
        assert_eq!(lines(11), 2.0);
        assert_eq!(lines(25), 3.0);
    }

    #[test]
    fn short_lines_skip_shaping_but_long_ones_do_not() {
        let m = Metrics::new(1.0);
        let short = vec![Inline::Text("短句".into())];
        assert_eq!(surely_unwrapped(&short, m.em(1.0), 800.0), Some(1.0));
        // 40 个全宽字 = 640px,×1.35 = 864 > 800:不能断定单行
        let long = vec![Inline::Text("字".repeat(40).into())];
        assert_eq!(surely_unwrapped(&long, m.em(1.0), 800.0), None);
        let mid = vec![Inline::Text("字".repeat(30).into())];
        assert_eq!(surely_unwrapped(&mid, m.em(1.0), 800.0), Some(1.0));
        // 含硬换行:每个硬行都不折行时返回硬行数
        let two = vec![Inline::Text("甲\n乙".into())];
        assert_eq!(surely_unwrapped(&two, m.em(1.0), 800.0), Some(2.0));
    }

    #[test]
    fn latin_line_estimate_accounts_for_word_wrap() {
        // 10 个 10 字母的词:总宽约 842px。词不能拆开,800px 宽放不下第 10 个词 → 2 行;860px 放得下 → 1 行
        let words = vec![Inline::Text("abcdefghij ".repeat(10).into())];
        assert_eq!(est_line_count(&words, 16.0, 800.0), 2.0);
        assert_eq!(est_line_count(&words, 16.0, 860.0), 1.0);
        // 中文里夹一个英文词:折行损耗应可忽略(不能被放大成多一行)
        let mixed = vec![Inline::Text("汉".repeat(100).into()), Inline::Text(" word ".into())];
        assert_eq!(est_line_count(&mixed, 16.0, 800.0), 3.0);
    }


    #[test]
    fn footnotes_parse_into_refs_and_definitions() {
        let src = "正文一[^1] 和正文二[^note]。\n\n[^1]: 第一条脚注内容。\n[^note]: 第二条，含 **粗体**。\n";
        let doc = parse_document(src);
        // 正文段 + 两条脚注定义（各一条）
        assert_eq!(doc.blocks.len(), 3, "实际块：{:?}", doc.blocks);
        // 正文段里应有引用
        if let Block::Paragraph(inlines) = &doc.blocks[0] {
            assert!(inlines.iter().any(|i| matches!(i, Inline::FootnoteRef(l) if l == "1")));
            assert!(inlines.iter().any(|i| matches!(i, Inline::FootnoteRef(l) if l == "note")));
        } else {
            panic!("expected paragraph, got {:?}", doc.blocks[0]);
        }
        let Block::FootnoteDefinition { label, blocks } = &doc.blocks[1] else { panic!("expected footnote definition: {:?}", doc.blocks[1]) };
        assert_eq!(label, "1");
        assert!(!blocks.is_empty());
        // 区间对齐
        assert_eq!(doc.blocks.len(), doc.ranges.len());
    }

    #[test]
    fn inline_and_display_math_carry_delimiters() {
        let src = "行内 $a^2$ 与块：\n\n$$\nx = 1\n$$\n";
        let doc = parse_document(src);
        if let Block::Paragraph(inlines) = &doc.blocks[0] {
            assert!(inlines.iter().any(|i| matches!(i, Inline::Math(t) if t.s == "$a^2$")));
        } else {
            panic!("expected paragraph");
        }
        // pulldown 的 DisplayMath 事件不产生块级结构，解析后把整段只有 $$…$$ 的段落
        // 拆成 Block::Math（多行公式夹在文字中间时同理，见 split_display_math_in_place）
        assert!(
            matches!(&doc.blocks[1], Block::Math(text) if text.contains("x = 1") && text.starts_with("$$")),
            "实际：{:?}",
            doc.blocks[1]
        );

        // 夹在文字中间的多行 $$…$$：拆成 正文 + 公式块 + 正文，公式按块级排版
        let doc = parse_document("设为 $T$。错开一位相加：$$\\begin{aligned}\nT &= 1 \\\\\n\\end{aligned}$$所以 $T=\\frac14$。\n");
        assert_eq!(doc.blocks.len(), 3);
        assert!(matches!(&doc.blocks[0], Block::Paragraph(_)));
        assert!(matches!(&doc.blocks[1], Block::Math(text) if text.contains("aligned")));
        assert!(matches!(&doc.blocks[2], Block::Paragraph(_)));
    }

    #[test]
    fn display_math_with_trailing_br_and_text_pieces() {
        // 公式后跟 `<br>`：换行标记不算正文，不留下只剩标签的段落
        let doc = parse_document("$$\nx = 1\n$$<br>\n");
        assert_eq!(doc.blocks.len(), 1, "实际：{:?}", doc.blocks);
        assert!(matches!(&doc.blocks[0], Block::Math(t) if t.contains("x = 1")), "实际：{:?}", doc.blocks);
        // 公式前后都有正文：三块，区间一一对齐
        let src = "前文。$$a+b$$中文。\n";
        let doc = parse_document(src);
        assert_eq!(doc.blocks.len(), 3, "实际：{:?}", doc.blocks);
        assert_eq!(doc.blocks.len(), doc.ranges.len());
        assert_eq!(&src[doc.ranges[0].clone()], "前文。");
        assert_eq!(&src[doc.ranges[1].clone()], "$$a+b$$");
        assert_eq!(&src[doc.ranges[2].clone()], "中文。");
    }

    #[test]
    fn bracket_math_delimiters_become_formulas() {
        // \(…\) 行内公式，前后夹文字
        let doc = parse_document("值 \\(x=1\\) 结束。\n");
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph: {:?}", doc.blocks) };
        assert!(
            inlines.iter().any(|i| matches!(i, Inline::Math(t) if t.s == "$x=1$")),
            "实际：{:?}",
            inlines
        );
        // src 区间覆盖定界符：剥掉后是 LaTeX 原文
        let src = "值 \\(x=1\\) 结束。\n";
        let doc = parse_document(src);
        if let Block::Paragraph(inlines) = &doc.blocks[0]
            && let Some(Inline::Math(t)) = inlines.iter().find(|i| matches!(i, Inline::Math(_)))
        {
            assert_eq!(strip_math_delimiters(&src[t.src.clone().unwrap()]), "x=1");
        }
        // \[…\] 独立成段：块级公式
        let doc = parse_document("\\[\nE = mc^2\n\\]\n");
        assert!(
            matches!(&doc.blocks[0], Block::Math(t) if t.s.contains("E = mc^2")),
            "实际：{:?}",
            doc.blocks[0]
        );
        // \[…\] 夹在文字里：和 $…$ 一样拆成 正文 + display 公式块 + 正文
        let doc = parse_document("甲 \\[a+b\\] 乙\n");
        assert_eq!(doc.blocks.len(), 3, "实际：{:?}", doc.blocks);
        assert!(matches!(&doc.blocks[0], Block::Paragraph(_)));
        assert!(matches!(&doc.blocks[1], Block::Math(t) if t.s == "$$a+b$$"), "实际：{:?}", doc.blocks[1]);
        assert!(matches!(&doc.blocks[2], Block::Paragraph(_)));
        // 普通括号不受影响
        let doc = parse_document("写个 (括号) 与 [方括号]。\n");
        if let Block::Paragraph(inlines) = &doc.blocks[0] {
            assert!(!inlines.iter().any(|i| matches!(i, Inline::Math(_))), "实际：{:?}", inlines);
        }
    }

    #[test]
    fn math_fence_blocks_become_display_math() {
        let src = "```math\nE = mc^2\n```\n";
        let doc = parse_document(src);
        assert!(
            matches!(&doc.blocks[0], Block::Math(t) if t.s.contains("E = mc^2")),
            "实际：{:?}",
            doc.blocks[0]
        );
        // src 指向内容行
        if let Block::Math(t) = &doc.blocks[0] {
            assert_eq!(&src[t.src.clone().unwrap()], "E = mc^2\n");
        }
    }

    #[test]
    fn currency_after_closing_dollar_stays_text() {
        let doc = parse_document("区间 $5-$10 元。\n");
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph: {:?}", doc.blocks) };
        assert!(!inlines.iter().any(|i| matches!(i, Inline::Math(_))), "实际：{:?}", inlines);
        assert!(flatten_inlines(inlines).contains("$5-$10"));
        // 真公式不受影响
        let doc = parse_document("设 $x=1$，则 $10x$。\n");
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph: {:?}", doc.blocks) };
        assert_eq!(inlines.iter().filter(|i| matches!(i, Inline::Math(_))).count(), 2);
    }

    #[test]
    fn display_math_split_keeps_block_ranges_aligned() {
        // 拆开段落里的 $$…$$ 后：块数与区间数一致、区间按序不越界
        let src = "设为 $T$。相加：$$\nT &= 1 \\\\\n2T &= 2\n$$所以 $T=\\frac14$。\n\n| 表<br>格 | $x^2$ |\n|-|-|\n| a | b |\n\n> 引用里的 $$\ny=z\n$$公式\n";
        let doc = parse_document(src);
        assert_eq!(doc.blocks.len(), doc.ranges.len(), "块数与区间数一致：{:?}", doc.ranges);
        let mut end = 0;
        for r in &doc.ranges {
            assert!(r.start >= end && r.end <= src.len(), "区间有序: {r:?}");
            end = r.end;
        }
        // 顶层段落拆出了公式块，正文与公式各成一块
        assert!(matches!(&doc.blocks[1], Block::Math(_)), "实际：{:?}", doc.blocks[1]);
        assert!(matches!(&doc.blocks[2], Block::Paragraph(_)));
        // 引用里的公式同样拆出来（容器内没有顶层区间）
        let last = doc.blocks.last().expect("有引用块");
        let Block::Quote(inner) = last else { panic!("expected quote: {last:?}") };
        assert!(inner.iter().any(|b| matches!(b, Block::Math(_))), "实际：{:?}", inner);
    }

    #[test]
    fn br_tags_render_as_line_breaks() {
        // 各种写法都换成硬换行；`<br>` 后面紧跟的源码换行不再补成空格
        let doc = parse_document("前<br>后\n\n前<br/> 后\n\n前<br />后\n\n前</br>后\n\n前<br>\n后\n");
        for block in &doc.blocks {
            let Block::Paragraph(inlines) = block else { panic!("expected paragraph: {block:?}") };
            assert_eq!(flatten_inlines(inlines), "前\n后", "实际：{:?}", inlines);
            // 普通文本节点仍与源码逐字节对应（换行标记与被吞掉的空白不算）
            let src = "前<br>后\n\n前<br/> 后\n\n前<br />后\n\n前</br>后\n\n前<br>\n后\n";
            for inline in inlines {
                let Inline::Text(t) = inline else { continue };
                if t.s.contains('\n') || t.s.chars().all(char::is_whitespace) {
                    continue;
                }
                let range = t.src.clone().expect("改写后的文本节点都带源码区间");
                assert_eq!(&src[range], t.s.as_str(), "节点 {t:?}");
            }
        }
        // 表格单元格里同样生效；行尾的 `<br>` 不留空行
        let doc = parse_document("| a<br>b | c<br/>d |\n|---|---|\n| 行尾<br> | 甲<br> |\n");
        let Block::Table { header, rows, .. } = &doc.blocks[0] else { panic!("expected table") };
        assert_eq!(flatten_inlines(&header[0]), "a\nb");
        assert_eq!(flatten_inlines(&header[1]), "c\nd");
        assert_eq!(flatten_inlines(&rows[0][0]), "行尾");
        assert_eq!(flatten_inlines(&rows[0][1]), "甲");
        // 段落尾部的 `<br>` 同样不算正文
        let doc = parse_document("段尾<br>\n");
        assert_eq!(doc.blocks.len(), 1);
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph") };
        assert_eq!(flatten_inlines(inlines), "段尾");
    }

    #[test]
    fn br_tags_keep_inline_styles_and_other_html() {
        // `<br>` 混在样式标签里：换行生效，其余行内 HTML 原样保留
        let doc = parse_document("a<br><b>粗</b><br/>尾\n");
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph") };
        assert_eq!(flatten_inlines(inlines), "a\n<b>粗</b>\n尾");
    }

    #[test]
    fn inline_nodes_carry_source_ranges() {
        let src = "# 标题 **粗** `码`\n\n[链](https://a.b/c) ![图](x.png)\n";
        let doc = parse_document(src);
        assert_eq!(doc.meta_end, 0);
        // 每个叶子节点的区间切出来必须正好是它的内容:显示文本与源码才能逐字节对应
        fn check(src: &str, inlines: &[Inline]) {
            for inline in inlines {
                match inline {
                    Inline::Text(t) | Inline::Code(t) => assert_eq!(&src[t.src.clone().unwrap()], t.s),
                    Inline::Strong(inner) | Inline::Emphasis(inner) | Inline::Strikethrough(inner) => check(src, inner),
                    Inline::Link { children, .. } => check(src, children),
                    Inline::FootnoteRef(_) | Inline::Math(_) => {}
                    Inline::Image { .. } => {}
                }
            }
        };
        let Block::Heading { inlines, .. } = &doc.blocks[0] else { panic!("expected heading") };
        check(src, inlines);
        let Inline::Text(t) = &inlines[0] else { panic!("expected text") };
        assert_eq!((t.s.as_str(), t.src.clone()), ("标题 ", Some(2..9)));
        let Inline::Strong(inner) = &inlines[1] else { panic!("expected strong") };
        let Inline::Text(t) = &inner[0] else { panic!("expected text") };
        assert_eq!((t.s.as_str(), t.src.clone()), ("粗", Some(11..14)));
        // 行内代码的区间不含反引号(事件区间是连反引号一起给的)
        let Inline::Code(t) = &inlines[3] else { panic!("expected code") };
        assert_eq!(t.src, Some(18..21));

        let Block::Paragraph(inlines) = &doc.blocks[1] else { panic!("expected paragraph") };
        check(src, inlines);
        let Inline::Link { children, .. } = &inlines[0] else { panic!("expected link") };
        let Inline::Text(t) = &children[0] else { panic!("expected text") };
        assert_eq!(t.src, Some(25..28));
        // 图片节点的区间覆盖整段语法
        let Inline::Image { alt, .. } = &inlines[2] else { panic!("expected image") };
        assert_eq!(&src[alt.src.clone().unwrap()], "![图](x.png)");

        // 多个反引号围起来的代码:两侧各去掉同样多的反引号
        let ticks = "a ``x`y`` b";
        let doc = parse_document(ticks);
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph") };
        let Inline::Code(t) = &inlines[1] else { panic!("expected code") };
        assert_eq!(&ticks[t.src.clone().unwrap()], "x`y");
    }

    #[test]
    fn html_block_is_a_single_block_matching_its_range() {
        let src = "<div>\n  <img src=\"x\">\n</div>\n\n尾\n";
        let doc = parse_document(src);
        assert_eq!(doc.blocks.len(), 2, "HTML 块的多条 Html 事件要攒成一个块");
        assert_eq!(doc.ranges.len(), 2);
        assert!(matches!(&doc.blocks[0], Block::RawHtml(s) if s.contains("<img")));
        assert!(src[doc.ranges[0].clone()].starts_with("<div>"));

        // 各种块混排:块数与区间数必须一致,区间按序不重叠
        let mixed = "# 甲\n\n标题二\n=====\n\n> 引用\n> - 引用里的列表\n\n- 甲\n\n- 乙\n\n  1. 有序\n\n|a|b|\n|-|-|\n|1|2|\n\n---\n\n<div>x</div>\n\n    缩进代码\n\n尾";
        let doc = parse_document(mixed);
        assert_eq!(doc.blocks.len(), doc.ranges.len());
        let mut end = 0;
        for r in &doc.ranges {
            assert!(r.start >= end && r.end >= r.start, "区间乱序: {r:?}");
            end = r.end;
        }
    }

    #[test]
    fn wikilink_rewrite_keeps_ranges() {
        let src = "前 ![[a.png]] 后\n";
        let doc = parse_document(src);
        let Block::Paragraph(inlines) = &doc.blocks[0] else { panic!("expected paragraph") };
        assert_eq!(inlines.len(), 3);
        let Inline::Text(t) = &inlines[0] else { panic!("expected text") };
        assert_eq!((t.s.as_str(), t.src.clone()), ("前 ", Some(0..4)));
        let Inline::Image { alt, .. } = &inlines[1] else { panic!("expected image") };
        assert_eq!(&src[alt.src.clone().unwrap()], "![[a.png]]");
        let Inline::Text(t) = &inlines[2] else { panic!("expected text") };
        assert_eq!((t.s.as_str(), t.src.clone()), (" 后", Some(14..18)));
    }

    #[test]
    fn unpaired_markers_keep_each_text_nodes_range() {
        // 没配对的 ** 是字面文本:pulldown 吐出互不相连的文本节点,合并成一个会丢掉源码区间
        let src = "> 引用里的文字 **也是粗体\n> **\n> 引用第二行\n";
        let Block::Quote(blocks) = &parse_document(src).blocks[0] else { panic!("expected quote") };
        let Block::Paragraph(inlines) = &blocks[0] else { panic!("expected paragraph") };
        assert!(inlines.len() > 1, "不相连的文本节点不应合并");
        for inline in inlines {
            let Inline::Text(t) = inline else { panic!("expected text") };
            let range = t.src.clone().expect("每个文本节点都带源码区间");
            // 软换行显示成空格,源码里是换行符;除此之外显示文本就是源码原文
            assert_eq!(t.s, src[range].replace('\n', " "));
        }
    }

    #[test]
    fn frontmatter_end_is_recorded_and_skipped() {
        let doc = parse_document("---\ntitle: x\n---\n\n正文\n");
        assert_eq!(doc.meta_end, 17, "含结尾那条定界线的换行");
        assert_eq!(doc.blocks.len(), 1);
        assert!(doc.ranges[0].start >= 16);
    }

    #[test]
    fn rebuild_around_matches_full_rebuild() {
        let m = Metrics::new(1.0);
        let head = "# 甲\n\n段落一";
        let tail = "\n\n- 列表\n- 项\n\n```rust\nfn x() {}\n```\n\n尾段\n";
        let old_doc = parse_document(&format!("{head}{tail}"));
        let old = HeightTable::estimate(&old_doc.blocks, &m, 800.0);
        // 改中间一块 / 中间多出一块
        for mid in [" 改", "\n\n新增一段"] {
            let new_doc = parse_document(&format!("{head}{mid}{tail}"));
            let full = HeightTable::estimate(&new_doc.blocks, &m, 800.0);
            let inc =
                HeightTable::rebuild_around(&old, &old_doc.blocks, &new_doc.blocks, &m, 800.0, Sizer::estimated());
            assert_eq!(inc.prefix, full.prefix, "mid = {mid:?}");
            assert_eq!(inc.total, full.total);
        }
        // 没有任何变化:整表照搬
        let same = parse_document(&format!("{head}{tail}"));
        let inc = HeightTable::rebuild_around(&old, &old_doc.blocks, &same.blocks, &m, 800.0, Sizer::estimated());
        assert_eq!(inc.prefix, old.prefix);
    }

    #[test]
    fn image_paragraph_height_follows_image_boxes() {
        let m = Metrics::new(1.0);
        let sizer = Sizer {
            lines: &|_: &[Inline], _: f32, _: f32| 1.0,
            image: &|url: &str| match url {
                "a.png" => ImageBox::Sized(640.0, 320.0),
                "b.png" => ImageBox::Note,
                _ => panic!("unexpected url {url}"),
            },
            math: &|_, _, _| None,
        };
        let inlines = vec![
            Inline::Image { alt: "a".into(), url: "a.png".into() },
            Inline::Text("说明".into()),
        ];
        assert_eq!(paragraph_height(&inlines, &m, 800.0, sizer), 320.0 + m.gap() + m.line());
        // 说明框(网络图片/文件缺失)只有一行高
        let note = vec![Inline::Text("前".into()), Inline::Image { alt: "b".into(), url: "b.png".into() }];
        assert_eq!(paragraph_height(&note, &m, 800.0, sizer), m.line() + m.gap() + m.image_note_height());
        assert_eq!(paragraph_height(&[], &m, 800.0, sizer), 0.0);
        // 高度表与单段公式一致
        let doc = parse("前\n\n![a](a.png) 说明\n");
        let table = HeightTable::build(&doc, &m, 800.0, sizer);
        let Block::Paragraph(inlines) = &doc[1] else { panic!("expected paragraph") };
        let para = paragraph_height(inlines, &m, 800.0, sizer) + m.gap();
        assert!((table.item_top(1) + para - table.total).abs() < 1e-3);
    }

    #[test]
    fn height_table_follows_the_spacing_rules() {
        let m = Metrics::new(1.0);
        let blocks = parse("# 标题\n\n正文\n\n---\n");
        let table = HeightTable::estimate(&blocks, &m, 800.0);
        // h1:首块无上边距;1 行 × 28×1.25 + 下边线内边距 0.3em(标题字号) + 1px 线 + 下边距 gap
        let h1 = 28.0 * 1.25 + 0.3 * 28.0 + BORDER + m.gap();
        // 段落:上边距 0,1 行 25.6,下边距 gap
        let paragraph = m.line() + m.gap();
        // 分隔线:上方补差额(24 − 16),自身 2px,下方 24px
        let rule = (m.rule_space() - m.gap()) + 2.0 + m.rule_space();
        assert!((table.item_top(1) - h1).abs() < 1e-3, "{} vs {h1}", table.item_top(1));
        assert!((table.item_top(2) - h1 - paragraph).abs() < 1e-3);
        assert!((table.total - h1 - paragraph - rule).abs() < 1e-3);

        // 容器内:引用里两个段落之间只有一个 gap(块自己不留下边距)
        let quote_doc = parse("> 甲\n>\n> 乙\n");
        let quoted = HeightTable::estimate(&quote_doc, &m, 800.0).total;
        assert!((quoted - (2.0 * m.line() + m.gap()) - m.gap()).abs() < 1e-3, "{quoted}");
    }

    #[test]
    fn tight_and_loose_lists_get_different_item_spacing() {
        let m = Metrics::new(1.0);
        let tight = parse("- 甲\n- 乙\n");
        let loose = parse("- 甲\n\n- 乙\n");
        let tight_h = HeightTable::estimate(&tight, &m, 800.0).total;
        let loose_h = HeightTable::estimate(&loose, &m, 800.0).total;
        assert!((loose_h - tight_h - (m.gap() - m.list_item_gap())).abs() < 1e-3, "{tight_h} {loose_h}");
    }

    #[test]
    fn callout_height_is_the_panel_plus_title_plus_body() {
        let m = Metrics::new(1.0);
        let blocks = parse("> [!NOTE] 标题\n> 正文\n");
        let [Block::Callout { title, body, .. }, ..] = &blocks[..] else { panic!("expected callout") };
        let table = HeightTable::estimate(&blocks, &m, 800.0);
        // 顶层首块:上边距 0,下边距 gap。面板 = 上下边框 2px + 标题行(1 行 × 1.5em + 上留白 0.5em)
        //   + 正文上留白 0.75em + 正文(1 行) + 正文下留白 0.75em + gap(下)
        let title_w = 800.0 - m.callout_pad() - 2.0 * m.callout_pad_x();
        let body_w = title_w;
        let sizer = Sizer::estimated();
        let title_h = (sizer.lines)(title, m.callout_title_font(), title_w).max(1.0) * m.callout_title_line();
        let Block::Paragraph(body_inlines) = &body[0] else { panic!("expected paragraph") };
        let body_h = (sizer.lines)(body_inlines, m.em(1.0), body_w).max(1.0) * m.line();
        let want = 2.0 * BORDER
            + title_h
            + m.callout_title_pad_y()
            + m.callout_body_pad_top()
            + body_h
            + m.callout_body_pad_bottom()
            + m.gap();
        assert!((table.total - want).abs() < 1e-3, "{} vs {want}", table.total);
        // 空正文:标题行上下各 0.5em,没有正文和它的留白
        let bare = parse("> [!NOTE]\n");
        let bare_h = HeightTable::estimate(&bare, &m, 800.0).total;
        let want_bare = 2.0 * BORDER + m.callout_title_line() + m.callout_title_pad_y() * 2.0 + m.gap();
        assert!((bare_h - want_bare).abs() < 1e-3, "{bare_h} vs {want_bare}");
    }

    fn flatten_blocks(blocks: &[Block]) -> String {
        let mut out = String::new();
        fn walk(blocks: &[Block], out: &mut String) {
            for b in blocks {
                match b {
                    Block::Paragraph(i) | Block::Heading { inlines: i, .. } => {
                        out.push_str(&flatten_inlines(i))
                    }
                    Block::Code { lines, .. } => out.push_str(&lines.join("\n")),
                    Block::Quote(inner) => walk(inner, out),
                    Block::Callout { title, body, .. } => {
                        out.push_str(&flatten_inlines(title));
                        walk(body, out)
                    }
                    Block::FootnoteDefinition { blocks: inner, .. } => walk(inner, out),
                    Block::Math(text) => out.push_str(&text.s),
                    Block::List { items, .. } => items.iter().for_each(|i| walk(i, out)),
                    Block::Table { header, rows, .. } => {
                        header.iter().for_each(|c| out.push_str(&flatten_inlines(c)));
                        rows.iter().for_each(|r| {
                            r.iter().for_each(|c| out.push_str(&flatten_inlines(c)))
                        });
                    }
                    Block::Rule | Block::RawHtml(_) => {}
                }
            }
        }
        walk(blocks, &mut out);
        out
    }
}

