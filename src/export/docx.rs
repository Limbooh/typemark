//! Word 导出：.docx 是一包 XML 打成的 ZIP，这里直接拼（不引第三方库），部件少、结构自己定。
//! 公式是 Word 原生公式，图片内嵌，列表编号、表格、脚注、超链接都用 Word 自己的写法。

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag, TagEnd};

use super::omml;
use super::{
    Events, Image, InlineTag, Options, Picture, Style, attribute, heading_anchors, load_image, local_file_url, mermaid_png,
    resolve_image,
};
use crate::highlight::Kind;
use crate::tr;
use crate::zip;

/// A4 纸，四边 2.5 cm。
const PAGE: (i64, i64) = (11906, 16838);
const MARGIN: i64 = 1418;
/// 版心宽（twip，1/20 pt）。
const TEXT_WIDTH: i64 = PAGE.0 - 2 * MARGIN;
/// 屏幕像素按 96 dpi 折成 Word 的长度单位 EMU（914400 / 英寸）。
const PX_TO_EMU: i64 = 9525;
/// 图片最大 6.5 × 8.5 英寸。
const MAX_IMAGE: (i64, i64) = (5_943_600, 7_772_400);
/// 关系表里排在前面的是样式、编号、设置、脚注；图片和超链接的关系接着往下排。
const FIXED_RELS: usize = 4;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const W_NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
const DOC_NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
     xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
     xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
     xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"";
const OFFICE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub(crate) fn render(source: &str, opts: &Options) -> Result<Vec<u8>, String> {
    let anchors = heading_anchors(source);
    let notes = footnotes(source, opts);
    let mut builder = Builder::new(opts, notes, &anchors, false);
    let mut events = Events::new(source);
    builder.blocks(&mut events);
    builder.finish()
}

/// 先扫一遍，把脚注定义排成段落：脚注可能写在被引用的位置之后。
fn footnotes(source: &str, opts: &Options) -> HashMap<String, Vec<Paragraph>> {
    let mut notes = HashMap::new();
    let mut events = Events::new(source);
    while let Some(event) = events.next() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = event {
            let label = label.to_string();
            let mut inner = Builder::new(opts, HashMap::new(), &[], true);
            inner.blocks_until(&mut events, TagEnd::FootnoteDefinition);
            inner.flush();
            let paragraphs = inner.sinks.pop().unwrap_or_default().into_iter().filter_map(paragraph_of).collect();
            notes.insert(label, paragraphs);
        }
    }
    notes
}

fn paragraph_of(block: Block) -> Option<Paragraph> {
    match block {
        Block::Paragraph(paragraph) => Some(paragraph),
        Block::Table { .. } => None,
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Format {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    sub: bool,
    sup: bool,
    underline: bool,
    /// 隐藏的文字（显示时不出来）：代码块开头的语言标记用它带。
    hidden: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Link {
    /// 外部地址在关系表里的序号。
    External(usize),
    /// 文内锚点的书签名。
    Anchor(String),
}

#[derive(Clone)]
enum Piece {
    Text { text: String, format: Format, color: Option<&'static str>, link: Option<Link> },
    Break,
    /// 一条原生公式（`m:oMath` 或 `m:oMathPara`）。
    Math(String),
    Image { media: usize, alt: String, title: String },
    Footnote(usize),
    Bookmark { id: usize, name: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbering {
    /// 跟着所在的列表走。
    Auto,
    None,
    List(usize, usize),
}

#[derive(Clone)]
struct Paragraph {
    style: &'static str,
    pieces: Vec<Piece>,
    numbering: Numbering,
    align: Option<&'static str>,
    /// 左缩进、首行回退（twip）。
    indent: Option<(i64, i64)>,
    before: Option<i64>,
    after: Option<i64>,
    keep_next: bool,
    /// 下边框（Markdown 的分割线）。
    rule: bool,
}

impl Paragraph {
    fn new(style: &'static str) -> Self {
        Self {
            style,
            pieces: Vec::new(),
            numbering: Numbering::Auto,
            align: None,
            indent: None,
            before: None,
            after: None,
            keep_next: false,
            rule: false,
        }
    }
}

struct Cell {
    paragraphs: Vec<Paragraph>,
    head: bool,
    align: Alignment,
}

enum Block {
    Paragraph(Paragraph),
    Table { columns: usize, rows: Vec<Vec<Cell>> },
}

struct Media {
    extension: &'static str,
    bytes: Vec<u8>,
    /// 排出来的尺寸（EMU）。
    width: i64,
    height: i64,
}

struct Builder<'a> {
    opts: &'a Options<'a>,
    /// 正文、表格单元格各是一层，最上面一层正在写。
    sinks: Vec<Vec<Block>>,
    pending: Option<Paragraph>,
    format: Format,
    formats: Vec<Format>,
    links: Vec<Option<Link>>,
    notes: HashMap<String, Vec<Paragraph>>,
    /// 每条脚注的段落，下标加一是脚注编号。
    footnotes: Vec<Vec<Paragraph>>,
    note_ids: HashMap<String, usize>,
    anchors: Vec<String>,
    headings: usize,
    bookmarks: usize,
    /// (编号定义, 层级)，最外面一层在最后。
    lists: Vec<(usize, usize)>,
    /// 每个列表一条编号定义：有序还是无序、从几开始。
    numbering: Vec<(bool, u64)>,
    quote: usize,
    media: Vec<Media>,
    pictures: HashMap<String, usize>,
    targets: Vec<String>,
    /// 正在写脚注定义：里面不能再引用脚注。
    in_note: bool,
    /// 刚丢掉一个 HTML 注释：下一段文字开头的空格不要了，免得出现两个空格。
    after_comment: bool,
}

impl<'a> Builder<'a> {
    fn new(opts: &'a Options<'a>, notes: HashMap<String, Vec<Paragraph>>, anchors: &[String], in_note: bool) -> Self {
        Self {
            opts,
            sinks: vec![Vec::new()],
            pending: None,
            format: Format::default(),
            formats: Vec::new(),
            links: Vec::new(),
            notes,
            footnotes: Vec::new(),
            note_ids: HashMap::new(),
            anchors: anchors.to_vec(),
            headings: 0,
            bookmarks: 0,
            lists: Vec::new(),
            numbering: Vec::new(),
            quote: 0,
            media: Vec::new(),
            pictures: HashMap::new(),
            targets: Vec::new(),
            in_note,
            after_comment: false,
        }
    }

    fn paragraph(&mut self) -> &mut Paragraph {
        self.pending.get_or_insert_with(|| Paragraph::new("Normal"))
    }

    fn push(&mut self, piece: Piece) {
        self.paragraph().pieces.push(piece);
    }

    /// 把攒好的段落落到当前这一层；样式、编号、对齐到这里才定。
    fn flush(&mut self) {
        let Some(mut paragraph) = self.pending.take() else { return };
        if paragraph.pieces.is_empty() && paragraph.style == "Normal" && !paragraph.rule {
            return;
        }
        if paragraph.numbering == Numbering::Auto {
            paragraph.numbering = match self.lists.last().copied() {
                Some((id, level)) => Numbering::List(id, level.min(5)),
                None => Numbering::None,
            };
        }
        if paragraph.style == "Normal" && self.quote > 0 {
            paragraph.style = "Quote";
        }
        // 整段只有一张图：居中，后面跟一行题注
        let title = match paragraph.pieces.as_mut_slice() {
            [Piece::Image { title, .. }] if !title.is_empty() => {
                paragraph.align = Some("center");
                paragraph.keep_next = true;
                Some(title.clone())
            }
            _ => None,
        };
        self.emit(Block::Paragraph(paragraph));
        if let Some(title) = title {
            let mut caption = Paragraph::new("Caption");
            caption.pieces.push(text_piece(&title, Format::default(), None, None));
            self.emit(Block::Paragraph(caption));
        }
    }

    fn emit(&mut self, block: Block) {
        let sink = self.sinks.last_mut().expect("至少有一层");
        // 两个表格挨着时中间要有一个段落，Word 才认
        if matches!((sink.last(), &block), (Some(Block::Table { .. }), Block::Table { .. })) {
            sink.push(Block::Paragraph(Paragraph::new("Normal")));
        }
        sink.push(block);
    }

    fn blocks(&mut self, events: &mut Events<'_>) {
        while let Some(event) = events.next() {
            self.block(events, event);
        }
    }

    fn blocks_until(&mut self, events: &mut Events<'_>, end: TagEnd) {
        events.until(end, |events, event| self.block(events, event));
    }

    fn block(&mut self, events: &mut Events<'_>, event: Event<'static>) {
        match event {
            Event::Start(tag) => {
                let end = tag.to_end();
                match tag {
                    Tag::Paragraph => {
                        self.flush();
                        self.blocks_until(events, end);
                        self.flush();
                    }
                    Tag::Heading { level, .. } => {
                        self.flush();
                        // 标题上挂一个书签，页内链接 `#xxx` 跳到它
                        if self.headings < self.anchors.len() {
                            let id = self.bookmarks;
                            self.bookmarks += 1;
                            let name = format!("_H{}", self.headings + 1);
                            self.push(Piece::Bookmark { id, name });
                        }
                        self.headings += 1;
                        self.paragraph().style = match level as u8 {
                            1 => "Heading1",
                            2 => "Heading2",
                            3 => "Heading3",
                            4 => "Heading4",
                            5 => "Heading5",
                            _ => "Heading6",
                        };
                        self.blocks_until(events, end);
                        self.flush();
                    }
                    Tag::BlockQuote(_) => {
                        self.flush();
                        self.quote += 1;
                        self.blocks_until(events, end);
                        self.flush();
                        self.quote -= 1;
                    }
                    Tag::CodeBlock(kind) => {
                        let lang = match kind {
                            CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
                            CodeBlockKind::Indented => String::new(),
                        };
                        let mut code = String::new();
                        events.until(TagEnd::CodeBlock, |_, event| {
                            if let Event::Text(text) = event {
                                code.push_str(&text);
                            }
                        });
                        self.flush();
                        if !self.in_note && crate::markdown::is_mermaid_lang(&lang) {
                            if let Ok(picture) = mermaid_png(&code) {
                                let media = self.add(picture);
                                self.push(Piece::Image { media, alt: tr!("Mermaid 图").into(), title: String::new() });
                                self.flush();
                                return;
                            }
                        }
                        self.code_block(&lang, &code);
                    }
                    Tag::List(start) => self.list(events, start),
                    Tag::Table(aligns) => self.table(events, &aligns),
                    Tag::HtmlBlock => {
                        let mut html = String::new();
                        events.until(end, |_, event| {
                            if let Event::Html(text) = event {
                                html.push_str(&text);
                            }
                        });
                        self.flush();
                        self.html_block(&html);
                    }
                    Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) => events.until(end, |_, _| {}),
                    other => self.inline(events, Event::Start(other)),
                }
            }
            Event::Rule => {
                self.flush();
                let mut paragraph = Paragraph::new("Normal");
                paragraph.rule = true;
                paragraph.before = Some(240);
                paragraph.after = Some(240);
                self.emit(Block::Paragraph(paragraph));
            }
            Event::TaskListMarker(done) => {
                // 任务项不编号，勾选框顶在前面
                let level = self.lists.len().max(1) as i64;
                self.push(text_piece(if done { "☑ " } else { "☐ " }, Format::default(), None, None));
                let paragraph = self.paragraph();
                paragraph.numbering = Numbering::None;
                paragraph.indent = Some((720 * level, 360));
            }
            Event::Html(_) => {}
            event => self.inline(events, event),
        }
    }

    fn list(&mut self, events: &mut Events<'_>, start: Option<u64>) {
        self.flush();
        let id = self.numbering.len() + 1;
        self.numbering.push((start.is_some(), start.unwrap_or(1)));
        let level = self.lists.len();
        self.lists.push((id, level));
        let on_event = |this: &mut Self, events: &mut Events<'_>, event: Event<'static>| {
            if let Event::Start(Tag::Item) = event {
                this.flush();
                events.until(TagEnd::Item, |events, event| this.block(events, event));
                this.flush();
            }
        };
        events.until(TagEnd::List(start.is_some()), |events, event| on_event(self, events, event));
        self.lists.pop();
        self.flush();
    }

    fn table(&mut self, events: &mut Events<'_>, aligns: &[Alignment]) {
        self.flush();
        struct Rows {
            rows: Vec<Vec<Cell>>,
            row: Vec<Cell>,
            head: bool,
        }
        let mut rows = Rows { rows: Vec::new(), row: Vec::new(), head: false };
        let on_event = |this: &mut Self, events: &mut Events<'_>, event: Event<'static>, rows: &mut Rows| match event {
            Event::Start(Tag::TableHead) => rows.head = true,
            // 表头那一行没有自己的行事件，表头结束就是这一行结束
            Event::End(TagEnd::TableHead) => {
                rows.head = false;
                if !rows.row.is_empty() {
                    rows.rows.push(std::mem::take(&mut rows.row));
                }
            }
            Event::End(TagEnd::TableRow) => rows.rows.push(std::mem::take(&mut rows.row)),
            Event::Start(Tag::TableCell) => {
                let column = rows.row.len();
                this.sinks.push(Vec::new());
                events.until(TagEnd::TableCell, |events, event| this.block(events, event));
                this.flush();
                let blocks = this.sinks.pop().unwrap_or_default();
                let mut paragraphs: Vec<Paragraph> = blocks.into_iter().filter_map(paragraph_of).collect();
                if paragraphs.is_empty() {
                    paragraphs.push(Paragraph::new("Normal"));
                }
                rows.row.push(Cell {
                    paragraphs,
                    head: rows.head,
                    align: aligns.get(column).copied().unwrap_or(Alignment::None),
                });
            }
            _ => {},
        };
        events.until(TagEnd::Table, |events, event| on_event(self, events, event, &mut rows));
        if !rows.row.is_empty() {
            rows.rows.push(rows.row);
        }
        self.emit(Block::Table { columns: aligns.len().max(1), rows: rows.rows });
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        let text = code.strip_suffix('\n').unwrap_or(code);
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let color = |kind: &Kind| match kind {
            Kind::Keyword => "CF222E",
            Kind::String => "0A3069",
            Kind::Comment => "6E7781",
            Kind::Number => "0550AE",
        };
        let plain = Format { code: true, ..Format::default() };
        let spans = crate::highlight::detect(lang).map(|lang| crate::highlight::highlight(lang, &lines));
        for (ix, line) in lines.iter().enumerate() {
            let mut paragraph = Paragraph::new("CodeBlock");
            if ix == 0 {
                paragraph.before = Some(120);
                // 语言写在一截隐藏文字里：导入时取回来，Word 里看不到
                if !lang.is_empty() {
                    paragraph.pieces.push(text_piece(&lang, Format { hidden: true, ..Format::default() }, None, None));
                }
            }
            if ix + 1 == lines.len() {
                paragraph.after = Some(160);
            }
            match &spans {
                Some(spans) => {
                    let mut at = 0;
                    for (range, kind) in &spans[ix] {
                        paragraph.pieces.push(text_piece(&line[at..range.start], plain, None, None));
                        paragraph.pieces.push(text_piece(
                            &line[range.start..range.end],
                            Format { italic: matches!(kind, Kind::Comment), ..plain },
                            Some(color(kind)),
                            None,
                        ));
                        at = range.end;
                    }
                    paragraph.pieces.push(text_piece(&line[at..], plain, None, None));
                }
                None => paragraph.pieces.push(text_piece(line, plain, None, None)),
            }
            self.emit(Block::Paragraph(paragraph));
        }
    }

    fn inline(&mut self, events: &mut Events<'_>, event: Event<'static>) {
        match event {
            Event::Text(text) => self.text(&text),
            Event::Code(text) => {
                let saved = self.format;
                self.format.code = true;
                self.text(&text);
                self.format = saved;
            }
            Event::InlineMath(latex) => self.math(&latex, false),
            Event::DisplayMath(latex) => self.math(&latex, true),
            Event::SoftBreak => self.text(" "),
            Event::HardBreak => self.push(Piece::Break),
            Event::FootnoteReference(label) => self.footnote(&label),
            Event::InlineHtml(tag) => match super::inline_tag(&tag) {
                InlineTag::Comment => self.after_comment = true,
                InlineTag::Break => self.push(Piece::Break),
                InlineTag::Open(style) => {
                    self.formats.push(self.format);
                    self.apply(style);
                }
                InlineTag::Close(_) => self.format = self.formats.pop().unwrap_or_default(),
                InlineTag::Other => self.text(&tag),
            },
            Event::Start(tag) => match tag {
                Tag::Emphasis => {
                    self.formats.push(self.format);
                    self.format.italic = true;
                }
                Tag::Strong => {
                    self.formats.push(self.format);
                    self.format.bold = true;
                }
                Tag::Strikethrough => {
                    self.formats.push(self.format);
                    self.format.strike = true;
                }
                Tag::Superscript => {
                    self.formats.push(self.format);
                    self.format.sup = true;
                }
                Tag::Subscript => {
                    self.formats.push(self.format);
                    self.format.sub = true;
                }
                Tag::Link { dest_url, .. } => {
                    let link = self.link(&dest_url);
                    self.links.push(link);
                }
                Tag::Image { dest_url, title, .. } => {
                    let mut alt = String::new();
                    events.until(TagEnd::Image, |_, event| {
                        if let Event::Text(text) = event {
                            alt.push_str(&text);
                        }
                    });
                    self.show_image(&alt, &dest_url, &title);
                }
                other => self.block(events, Event::Start(other)),
            },
            Event::End(end) => match end {
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Superscript | TagEnd::Subscript => {
                    self.format = self.formats.pop().unwrap_or_default();
                }
                TagEnd::Link => {
                    self.links.pop();
                }
                _ => {}
            },
            Event::Html(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    fn apply(&mut self, style: Style) {
        match style {
            Style::Bold => self.format.bold = true,
            Style::Italic => self.format.italic = true,
            Style::Strike => self.format.strike = true,
            Style::Underline => self.format.underline = true,
            Style::Code => self.format.code = true,
            Style::Sub => self.format.sub = true,
            Style::Sup => self.format.sup = true,
        }
    }

    fn text(&mut self, text: &str) {
        let mut text = text;
        if self.after_comment {
            self.after_comment = false;
            let before = match self.pending.as_ref().and_then(|paragraph| paragraph.pieces.last()) {
                Some(Piece::Text { text: last, .. }) => last.ends_with(' '),
                None => true,
                _ => false,
            };
            if before {
                text = text.trim_start_matches(' ');
            }
        }
        if text.is_empty() {
            return;
        }
        let (format, link) = (self.format, self.links.last().cloned().flatten());
        let paragraph = self.paragraph();
        if let Some(Piece::Text { text: last, format: last_format, color: None, link: last_link }) = paragraph.pieces.last_mut() {
            if *last_format == format && *last_link == link {
                last.push_str(text);
                return;
            }
        }
        paragraph.pieces.push(text_piece(text, format, None, link));
    }

    fn colored(&mut self, text: &str, color: &'static str) {
        let format = self.format;
        self.paragraph().pieces.push(text_piece(text, format, Some(color), None));
    }

    fn superscript(&mut self, text: &str) {
        self.paragraph().pieces.push(text_piece(text, Format { sup: true, ..Format::default() }, None, None));
    }

    fn link(&mut self, dest_url: &str) -> Option<Link> {
        if let Some(anchor) = dest_url.strip_prefix('#') {
            return self.anchors.iter().position(|known| known == anchor).map(|at| Link::Anchor(format!("_H{}", at + 1)));
        }
        let url = if dest_url.contains("://") || dest_url.starts_with("mailto:") {
            dest_url.to_string()
        } else {
            local_file_url(dest_url, self.opts.base_dir)?
        };
        let at = match self.targets.iter().position(|known| known == &url) {
            Some(at) => at,
            None => {
                self.targets.push(url);
                self.targets.len() - 1
            }
        };
        Some(Link::External(at))
    }

    fn footnote(&mut self, label: &str) {
        if self.in_note || !self.notes.contains_key(label) {
            self.superscript(&format!("[^{label}]"));
            return;
        }
        match self.note_ids.get(label) {
            // 第二次引用同一条脚注：Word 不认两个引用指到一个编号，给个一样的上标数字
            Some(id) => self.superscript(&id.to_string()),
            None => {
                let id = self.footnotes.len() + 1;
                self.note_ids.insert(label.to_string(), id);
                self.footnotes.push(self.notes[label].clone());
                self.push(Piece::Footnote(id));
            }
        }
    }

    fn math(&mut self, latex: &str, display: bool) {
        // 块级公式要独占一段
        if display {
            self.flush();
        }
        match omml::omml(latex, display) {
            Some(xml) => self.push(Piece::Math(xml)),
            None => {
                let text = if display { format!("$${latex}$$") } else { format!("${latex}$") };
                self.paragraph().pieces.push(text_piece(&text, Format { code: true, ..Format::default() }, None, None));
            }
        }
        if display {
            self.flush();
        }
    }

    fn show_image(&mut self, alt: &str, dest_url: &str, title: &str) {
        let label = if alt.is_empty() { dest_url.to_string() } else { alt.to_string() };
        match resolve_image(dest_url, self.opts) {
            Image::Local(path) => match self.place(&path) {
                Some(media) => {
                    self.push(Piece::Image { media, alt: alt.to_string(), title: title.to_string() });
                }
                None => self.colored(&tr!("读不出图片：{}", label), "CF222E"),
            },
            Image::Remote(url) => {
                let link = self.link(&url);
                self.links.push(link);
                self.text(&label);
                self.links.pop();
            }
            Image::Missing => self.colored(&tr!("找不到图片：{}", label), "CF222E"),
        }
    }

    /// HTML 块：只有图片标签的按图片放（屏幕上也是这么显示的），其余当源码显示。
    fn html_block(&mut self, html: &str) {
        let trimmed = html.trim();
        if trimmed.starts_with("<img") {
            if let Some(src) = attribute(trimmed, "src") {
                let alt = attribute(trimmed, "alt").unwrap_or("").to_string();
                let title = attribute(trimmed, "title").unwrap_or("").to_string();
                self.show_image(&alt, src, &title);
                return;
            }
        }
        self.code_block("", html);
    }

    fn place(&mut self, path: &Path) -> Option<usize> {
        let key = path.to_string_lossy().into_owned();
        if let Some(media) = self.pictures.get(&key) {
            return Some(*media);
        }
        let picture = load_image(path).ok()?;
        let media = self.add(picture);
        self.pictures.insert(key, media);
        Some(media)
    }

    fn add(&mut self, picture: Picture) -> usize {
        let (width, height) = (i64::from(picture.width) * PX_TO_EMU, i64::from(picture.height) * PX_TO_EMU);
        let scale = 1.0f64
            .min(MAX_IMAGE.0 as f64 / width.max(PX_TO_EMU) as f64)
            .min(MAX_IMAGE.1 as f64 / height.max(PX_TO_EMU) as f64);
        let media = self.media.len();
        self.media.push(Media {
            extension: picture.extension,
            bytes: picture.bytes,
            width: (width as f64 * scale).max(PX_TO_EMU as f64) as i64,
            height: (height as f64 * scale).max(PX_TO_EMU as f64) as i64,
        });
        media
    }

    fn finish(mut self) -> Result<Vec<u8>, String> {
        self.flush();
        let mut body = self.sinks.pop().unwrap_or_default();
        // 正文最后不能是表格
        if matches!(body.last(), Some(Block::Table { .. })) {
            body.push(Block::Paragraph(Paragraph::new("Normal")));
        }
        let mut zip = zip::Writer::new();
        zip.push("[Content_Types].xml", content_types(&self.media).into_bytes(), false);
        zip.push("_rels/.rels", (HEAD.to_owned() + ROOT_RELS).into_bytes(), false);
        zip.push("word/document.xml", document_xml(&body, &self).into_bytes(), true);
        zip.push("word/styles.xml", (HEAD.to_owned() + STYLES).into_bytes(), true);
        zip.push("word/numbering.xml", numbering_xml(&self.numbering).into_bytes(), true);
        zip.push("word/settings.xml", (HEAD.to_owned() + SETTINGS).into_bytes(), true);
        zip.push("word/footnotes.xml", footnotes_xml(&self.footnotes, &self).into_bytes(), true);
        zip.push("word/_rels/document.xml.rels", rels_xml(&self, true).into_bytes(), true);
        zip.push("word/_rels/footnotes.xml.rels", rels_xml(&self, false).into_bytes(), true);
        zip.push("docProps/core.xml", core_xml(self.opts.title).into_bytes(), true);
        zip.push("docProps/app.xml", (HEAD.to_owned() + APP).into_bytes(), true);
        for (at, media) in self.media.iter().enumerate() {
            zip.push(&format!("word/media/image{}.{}", at + 1, media.extension), media.bytes.clone(), false);
        }
        Ok(zip.finish())
    }
}

fn text_piece(text: &str, format: Format, color: Option<&'static str>, link: Option<Link>) -> Piece {
    Piece::Text { text: text.to_string(), format, color, link }
}

/// XML 文本：转义特殊字符，丢掉控制字符。
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
}

fn document_xml(body: &[Block], builder: &Builder) -> String {
    let mut out = format!("{HEAD}<w:document {DOC_NS}><w:body>");
    for block in body {
        match block {
            Block::Paragraph(paragraph) => out.push_str(&paragraph_xml(paragraph, false, builder)),
            Block::Table { columns, rows } => out.push_str(&table_xml(*columns, rows, builder)),
        }
    }
    let _ = write!(
        out,
        "<w:sectPr><w:pgSz w:w=\"{}\" w:h=\"{}\"/>\
         <w:pgMar w:top=\"{MARGIN}\" w:right=\"{MARGIN}\" w:bottom=\"{MARGIN}\" w:left=\"{MARGIN}\" w:header=\"851\" w:footer=\"992\" w:gutter=\"0\"/>\
         <w:cols w:space=\"720\"/><w:docGrid w:linePitch=\"312\"/></w:sectPr>",
        PAGE.0, PAGE.1
    );
    out.push_str("</w:body></w:document>");
    out
}

fn paragraph_xml(paragraph: &Paragraph, bold_all: bool, builder: &Builder) -> String {
    let mut out = String::from("<w:p>");
    let mut props = String::new();
    if paragraph.style != "Normal" {
        let _ = write!(props, "<w:pStyle w:val=\"{}\"/>", paragraph.style);
    }
    if paragraph.keep_next {
        props.push_str("<w:keepNext/>");
    }
    if let Numbering::List(id, level) = paragraph.numbering {
        let _ = write!(props, "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
    }
    if paragraph.rule {
        props.push_str("<w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"B0B8C1\"/></w:pBdr>");
    }
    if paragraph.before.is_some() || paragraph.after.is_some() {
        let _ = write!(
            props,
            "<w:spacing w:before=\"{}\" w:after=\"{}\"/>",
            paragraph.before.unwrap_or(0),
            paragraph.after.unwrap_or(0)
        );
    }
    if let Some((left, hanging)) = paragraph.indent {
        let _ = write!(props, "<w:ind w:left=\"{left}\" w:hanging=\"{hanging}\"/>");
    }
    if let Some(align) = paragraph.align {
        let _ = write!(props, "<w:jc w:val=\"{align}\"/>");
    }
    if !props.is_empty() {
        let _ = write!(out, "<w:pPr>{props}</w:pPr>");
    }
    let mut bookmarks = Vec::new();
    for piece in &paragraph.pieces {
        match piece {
            Piece::Bookmark { id, name } => {
                let _ = write!(out, "<w:bookmarkStart w:id=\"{id}\" w:name=\"{name}\"/>");
                bookmarks.push(*id);
            }
            Piece::Text { text, format, color, link } => {
                out.push_str(&text_xml(text, *format, *color, link, bold_all, builder));
            }
            Piece::Break => out.push_str("<w:r><w:br/></w:r>"),
            Piece::Math(xml) => out.push_str(xml),
            Piece::Image { media, alt, .. } => out.push_str(&drawing_xml(*media, alt, builder)),
            Piece::Footnote(id) => {
                let _ = write!(
                    out,
                    "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
                );
            }
        }
    }
    for id in bookmarks {
        let _ = write!(out, "<w:bookmarkEnd w:id=\"{id}\"/>");
    }
    out.push_str("</w:p>");
    out
}

/// 关系表里图片的关系号（图片在前、超链接在后，各处算出来的要一致）。
fn image_rel(media: usize) -> String {
    format!("rId{}", FIXED_RELS + 1 + media)
}

fn hyper_rel(target: usize, media: usize) -> String {
    format!("rId{}", FIXED_RELS + 1 + media + target)
}

fn text_xml(text: &str, format: Format, color: Option<&'static str>, link: &Option<Link>, bold_all: bool, builder: &Builder) -> String {
    let mut props = String::new();
    if format.code {
        props.push_str("<w:rStyle w:val=\"VerbatimChar\"/>");
    } else if link.is_some() {
        props.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
    }
    if format.bold || bold_all {
        props.push_str("<w:b/>");
    }
    if format.italic {
        props.push_str("<w:i/>");
    }
    if format.strike {
        props.push_str("<w:strike/>");
    }
    if format.hidden {
        props.push_str("<w:vanish/>");
    }
    if let Some(color) = color {
        let _ = write!(props, "<w:color w:val=\"{color}\"/>");
    }
    if format.underline {
        props.push_str("<w:u w:val=\"single\"/>");
    }
    if format.sub {
        props.push_str("<w:vertAlign w:val=\"subscript\"/>");
    } else if format.sup {
        props.push_str("<w:vertAlign w:val=\"superscript\"/>");
    }
    let mut run = String::new();
    for (ix, part) in text.split('\t').enumerate() {
        if ix > 0 {
            run.push_str("<w:tab/>");
        }
        if !part.is_empty() {
            run.push_str("<w:t xml:space=\"preserve\">");
            escape(part, &mut run);
            run.push_str("</w:t>");
        }
    }
    if run.is_empty() {
        return String::new();
    }
    let run = if props.is_empty() { format!("<w:r>{run}</w:r>") } else { format!("<w:r><w:rPr>{props}</w:rPr>{run}</w:r>") };
    match link {
        Some(Link::External(at)) => format!("<w:hyperlink r:id=\"{}\">{run}</w:hyperlink>", hyper_rel(*at, builder.media.len())),
        Some(Link::Anchor(name)) => format!("<w:hyperlink w:anchor=\"{name}\" w:history=\"1\">{run}</w:hyperlink>"),
        None => run,
    }
}

fn table_xml(columns: usize, rows: &[Vec<Cell>], builder: &Builder) -> String {
    let columns = columns.max(1);
    let width = TEXT_WIDTH / columns as i64;
    let mut out = format!(
        "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/>\
         <w:tblLook w:val=\"04A0\" w:firstRow=\"1\" w:lastRow=\"0\" w:firstColumn=\"0\" w:lastColumn=\"0\" w:noHBand=\"0\" w:noVBand=\"1\"/>\
         </w:tblPr><w:tblGrid>"
    );
    for _ in 0..columns {
        let _ = write!(out, "<w:gridCol w:w=\"{width}\"/>");
    }
    out.push_str("</w:tblGrid>");
    for row in rows {
        out.push_str("<w:tr>");
        for cell in row {
            let _ = write!(out, "<w:tc><w:tcPr><w:tcW w:w=\"{width}\" w:type=\"dxa\"/>");
            if cell.head {
                out.push_str("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F6F8FA\"/>");
            }
            out.push_str("</w:tcPr>");
            for paragraph in &cell.paragraphs {
                let mut paragraph = paragraph.clone();
                paragraph.numbering = Numbering::None;
                if paragraph.after.is_none() {
                    paragraph.after = Some(40);
                }
                if paragraph.align.is_none() {
                    paragraph.align = match cell.align {
                        Alignment::Left => Some("left"),
                        Alignment::Center => Some("center"),
                        Alignment::Right => Some("right"),
                        Alignment::None => None,
                    };
                }
                out.push_str(&paragraph_xml(&paragraph, cell.head, builder));
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
    out
}

fn drawing_xml(media: usize, alt: &str, builder: &Builder) -> String {
    let Some(image) = builder.media.get(media) else { return String::new() };
    let id = media + 1;
    let mut alt_xml = String::new();
    escape(alt, &mut alt_xml);
    format!(
        "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{width}\" cy=\"{height}\"/>\
         <wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:docPr id=\"{id}\" name=\"Picture {id}\" descr=\"{alt_xml}\"/>\
         <wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
         <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
         <pic:pic><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"image{id}\"/><pic:cNvPicPr/></pic:nvPicPr>\
         <pic:blipFill><a:blip r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
         <pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{width}\" cy=\"{height}\"/></a:xfrm>\
         <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
        width = image.width,
        height = image.height,
        rel = image_rel(media)
    )
}

fn numbering_xml(lists: &[(bool, u64)]) -> String {
    let bullets = ["\u{2022}", "\u{25E6}", "\u{25AA}", "\u{2022}", "\u{25E6}", "\u{25AA}"];
    let mut out = format!("{HEAD}<w:numbering {W_NS}><w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
    for (level, bullet) in bullets.iter().enumerate() {
        let _ = write!(
            out,
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"{bullet}\"/>\
             <w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr>\
             <w:rPr><w:rFonts w:ascii=\"Arial\" w:hAnsi=\"Arial\" w:hint=\"default\"/></w:rPr></w:lvl>",
            720 * (level as i64 + 1)
        );
    }
    out.push_str("</w:abstractNum><w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
    for (level, suffix) in [".", ")", ".", ".", ".", "."].iter().enumerate() {
        let _ = write!(
            out,
            "<w:lvl w:ilvl=\"{level}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:lvlText w:val=\"%{}{suffix}\"/>\
             <w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
            level + 1,
            720 * (level as i64 + 1)
        );
    }
    out.push_str("</w:abstractNum>");
    for (at, (ordered, start)) in lists.iter().enumerate() {
        let _ = write!(out, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{}\"/>", at + 1, u8::from(*ordered));
        if *ordered {
            let _ = write!(out, "<w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>");
        }
        out.push_str("</w:num>");
    }
    out.push_str("</w:numbering>");
    out
}

fn footnotes_xml(footnotes: &[Vec<Paragraph>], builder: &Builder) -> String {
    let spacing = "<w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>";
    let mut out = format!(
        "{HEAD}<w:footnotes {DOC_NS}>\
         <w:footnote w:type=\"separator\" w:id=\"-1\"><w:p>{spacing}<w:r><w:separator/></w:r></w:p></w:footnote>\
         <w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p>{spacing}<w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"
    );
    let mark = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
    for (at, paragraphs) in footnotes.iter().enumerate() {
        let _ = write!(out, "<w:footnote w:id=\"{}\">", at + 1);
        for (ix, paragraph) in paragraphs.iter().enumerate() {
            let mut paragraph = paragraph.clone();
            if paragraph.style == "Normal" {
                paragraph.style = "FootnoteText";
            }
            let xml = paragraph_xml(&paragraph, false, builder);
            let split = xml.find("</w:pPr>").map_or("<w:p>".len(), |at| at + "</w:pPr>".len());
            out.push_str(&xml[..split]);
            if ix == 0 {
                out.push_str(mark);
            }
            out.push_str(&xml[split..]);
        }
        out.push_str("</w:footnote>");
    }
    out.push_str("</w:footnotes>");
    out
}

fn content_types(media: &[Media]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
    );
    let mut seen: Vec<&'static str> = Vec::new();
    for image in media {
        if seen.contains(&image.extension) {
            continue;
        }
        seen.push(image.extension);
        let _ = write!(out, "<Default Extension=\"{}\" ContentType=\"image/{}\"/>", image.extension, image.extension);
    }
    out.push_str(
        "<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
         <Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\
         <Override PartName=\"/word/footnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/>\
         <Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
         <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
         </Types>",
    );
    out
}

const ROOT_RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
     <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
     <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
     <Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
     </Relationships>";

const APP: &str = "<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\" \
     xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"><Application>typemark</Application></Properties>";

const SETTINGS: &str = "<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
     <w:zoom w:percent=\"100\"/><w:defaultTabStop w:val=\"720\"/>\
     <w:footnotePr><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr>\
     <w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>\
     </w:settings>";

/// 各部件的关系表。脚注那一份只列图片和超链接（编号算法与正文那份一致，两处引用的编号才对得上）。
fn rels_xml(builder: &Builder, whole: bool) -> String {
    let mut out = String::from("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    if whole {
        for (id, part) in [(1, "styles"), (2, "numbering"), (3, "settings"), (4, "footnotes")] {
            let _ = write!(out, "<Relationship Id=\"rId{id}\" Type=\"{OFFICE_REL}/{part}\" Target=\"{part}.xml\"/>");
        }
    }
    for (at, media) in builder.media.iter().enumerate() {
        let _ = write!(
            out,
            "<Relationship Id=\"{}\" Type=\"{OFFICE_REL}/image\" Target=\"media/image{}.{}\"/>",
            image_rel(at),
            at + 1,
            media.extension
        );
    }
    for (at, target) in builder.targets.iter().enumerate() {
        let mut escaped = String::new();
        escape(target, &mut escaped);
        let _ = write!(
            out,
            "<Relationship Id=\"{}\" Type=\"{OFFICE_REL}/hyperlink\" Target=\"{escaped}\" TargetMode=\"External\"/>",
            hyper_rel(at, builder.media.len())
        );
    }
    out.push_str("</Relationships>");
    out
}

fn core_xml(title: &str) -> String {
    let mut title_xml = String::new();
    escape(title, &mut title_xml);
    let stamp = timestamp();
    format!(
        "{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
         <dc:title>{title_xml}</dc:title><dc:creator>typemark</dc:creator><cp:lastModifiedBy>typemark</cp:lastModifiedBy>\
         <dcterms:created xsi:type=\"dcterms:W3CDTF\">{stamp}</dcterms:created>\
         <dcterms:modified xsi:type=\"dcterms:W3CDTF\">{stamp}</dcterms:modified></cp:coreProperties>"
    )
}

/// 现在的时间，UTC，`YYYY-MM-DDThh:mm:ssZ`。
fn timestamp() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |passed| passed.as_secs());
    // 天数转公历：400 年一个周期
    let (days, clock) = ((secs / 86_400) as i64, secs % 86_400);
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", clock / 3600, clock % 3600 / 60, clock % 60)
}

const STYLES: &str = "<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
     <w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Microsoft YaHei\" w:cs=\"Times New Roman\"/>\
     <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"en-US\" w:eastAsia=\"zh-CN\" w:bidi=\"ar-SA\"/></w:rPr></w:rPrDefault>\
     <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
     <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\
     <w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\"><w:name w:val=\"Default Paragraph Font\"/>\
     <w:uiPriority w:val=\"1\"/><w:semiHidden/><w:unhideWhenUsed/></w:style>\
     <w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/>\
     <w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar>\
     <w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/>\
     <w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
     <w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:basedOn w:val=\"TableNormal\"/>\
     <w:uiPriority w:val=\"59\"/><w:pPr><w:spacing w:before=\"40\" w:after=\"40\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\
     <w:tblPr><w:tblBorders>\
     <w:top w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/>\
     <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/>\
     <w:insideH w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/>\
     <w:insideV w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"D0D7DE\"/></w:tblBorders>\
     <w:tblCellMar><w:top w:w=\"60\" w:type=\"dxa\"/><w:left w:w=\"120\" w:type=\"dxa\"/>\
     <w:bottom w:w=\"60\" w:type=\"dxa\"/><w:right w:w=\"120\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"480\" w:after=\"120\"/><w:outlineLvl w:val=\"0\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"40\"/><w:szCs w:val=\"40\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"320\" w:after=\"100\"/><w:outlineLvl w:val=\"1\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"32\"/><w:szCs w:val=\"32\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading3\"><w:name w:val=\"heading 3\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"280\" w:after=\"80\"/><w:outlineLvl w:val=\"2\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"28\"/><w:szCs w:val=\"28\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading4\"><w:name w:val=\"heading 4\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"240\" w:after=\"60\"/><w:outlineLvl w:val=\"3\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"26\"/><w:szCs w:val=\"26\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading5\"><w:name w:val=\"heading 5\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"200\" w:after=\"60\"/><w:outlineLvl w:val=\"4\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Heading6\"><w:name w:val=\"heading 6\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
     <w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before=\"160\" w:after=\"60\"/><w:outlineLvl w:val=\"5\"/></w:pPr>\
     <w:rPr><w:b/><w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/>\
     <w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"8\" w:color=\"D0D7DE\"/></w:pBdr><w:ind w:left=\"480\"/></w:pPr>\
     <w:rPr><w:color w:val=\"57606A\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"CodeBlock\"><w:name w:val=\"Code Block\"/><w:basedOn w:val=\"Normal\"/>\
     <w:pPr><w:pBdr><w:top w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D8DEE4\"/><w:left w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D8DEE4\"/>\
     <w:bottom w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D8DEE4\"/><w:right w:val=\"single\" w:sz=\"4\" w:space=\"4\" w:color=\"D8DEE4\"/></w:pBdr>\
     <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F6F8FA\"/><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>\
     <w:ind w:left=\"160\" w:right=\"160\"/></w:pPr>\
     <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:eastAsia=\"Microsoft YaHei\"/><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"Caption\"><w:name w:val=\"Caption\"/><w:basedOn w:val=\"Normal\"/>\
     <w:pPr><w:spacing w:before=\"60\" w:after=\"240\"/><w:jc w:val=\"center\"/></w:pPr><w:rPr><w:color w:val=\"57606A\"/><w:sz w:val=\"20\"/></w:rPr></w:style>\
     <w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\"><w:name w:val=\"footnote text\"/><w:basedOn w:val=\"Normal\"/>\
     <w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/></w:rPr></w:style>\
     <w:style w:type=\"character\" w:styleId=\"VerbatimChar\"><w:name w:val=\"Verbatim Char\"/>\
     <w:rPr><w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/>\
     <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EFF1F3\"/></w:rPr></w:style>\
     <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0969DA\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
     <w:style w:type=\"character\" w:styleId=\"FootnoteReference\"><w:name w:val=\"footnote reference\"/>\
     <w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr></w:style>\
     </w:styles>";

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(dir: Option<&Path>) -> Options<'_> {
        Options { base_dir: dir, attachments: &[], title: "测试 <文档> \"引号\"", dark: false, out_dir: None, body_font: "" }
    }

    pub(super) fn tiny_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(40, 30, image::Rgba([120, 40, 200, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    /// 导出后拆开：每个部件都得是规范的 XML。
    fn parts(source: &str, dir: Option<&Path>) -> HashMap<String, Vec<u8>> {
        let bytes = render(source, &opts(dir)).unwrap();
        let parts = zip::read(&bytes).unwrap();
        assert!(parts.len() >= 11, "{:?}", parts.keys().collect::<Vec<_>>());
        for (name, part) in &parts {
            if name.ends_with(".xml") || name.ends_with(".rels") {
                roxmltree::Document::parse(&String::from_utf8_lossy(part))
                    .unwrap_or_else(|err| panic!("{name}: {err}\n{}", String::from_utf8_lossy(part)));
            }
        }
        parts
    }

    fn text(parts: &HashMap<String, Vec<u8>>, name: &str) -> String {
        String::from_utf8(parts[name].clone()).unwrap()
    }

    #[test]
    fn exports_a_docx_with_native_math_tables_footnotes_and_an_image() {
        let dir = std::env::temp_dir().join(format!("typemark-docx-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), tiny_png()).unwrap();
        let source = "# 标题\n\n中文段落，公式 $\\frac{a}{b}$ 与转义的 \"引号\" & <标签>。\n\n![图](a.png \"题注\")\n\n- [x] 列表\n- 项\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n> 引用[^1]\n\n[^1]: 脚注 *释*\n";
        let parts = parts(source, Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        let document = text(&parts, "word/document.xml");
        assert!(document.contains("<w:pStyle w:val=\"Heading1\"/>"), "{document}");
        assert!(document.contains("<m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>"), "{document}");
        assert!(document.contains("&quot;引号&quot; &amp; &lt;标签&gt;"), "{document}");
        assert!(document.contains("<w:footnoteReference w:id=\"1\"/>"), "{document}");
        assert!(document.contains("r:embed=\"rId5\"") && parts.contains_key("word/media/image1.png"), "{document}");
        assert!(document.contains("<w:pStyle w:val=\"Caption\"/>"), "{document}");
        assert!(document.contains("<w:keepNext/><w:jc w:val=\"center\"/></w:pPr><w:r><w:drawing>"), "{document}");
        assert!(document.contains("<w:tc><w:tcPr><w:tcW w:w=\"4535\" w:type=\"dxa\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F6F8FA\"/>"), "{document}");
        assert!(document.contains("<w:tblGrid><w:gridCol w:w=\"4535\"/><w:gridCol w:w=\"4535\"/></w:tblGrid>"), "{document}");
        assert_eq!(document.matches("<w:tr>").count(), 2, "表头一行、内容一行：{document}");
        assert!(document.contains("</w:tc></w:tr><w:tr><w:tc><w:tcPr><w:tcW w:w=\"4535\" w:type=\"dxa\"/></w:tcPr>"), "表头之后另起一行：{document}");
        assert!(document.contains("☑ ") && document.contains("<w:ind w:left=\"720\" w:hanging=\"360\"/>"), "{document}");
        assert!(document.contains("<w:pStyle w:val=\"Quote\"/>"), "{document}");
        let footnotes = text(&parts, "word/footnotes.xml");
        assert!(footnotes.contains("<w:footnote w:id=\"1\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r><w:r><w:t xml:space=\"preserve\">脚注 </w:t>"), "{footnotes}");
        assert!(footnotes.contains("<w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">释</w:t>"), "{footnotes}");
        assert!(text(&parts, "word/numbering.xml").contains("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>"), "{:?}", text(&parts, "word/numbering.xml"));
        assert!(text(&parts, "word/_rels/document.xml.rels").contains("Id=\"rId5\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>"));
        assert!(text(&parts, "docProps/core.xml").contains("<dc:title>测试 &lt;文档&gt; &quot;引号&quot;</dc:title>"));
    }

    #[test]
    fn lists_links_and_display_math() {
        let dir = std::env::temp_dir().join(format!("typemark-docx-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a b.md"), "x").unwrap();
        let source = "1. 一\n   1. 内\n2. 二\n\n中间一段\n\n5. 五\n\n[页](https://a.b) 和 [锚](#标题) 与 [缺](#nope) 与 [文件](a%20b.md)\n\n## 标题\n\n$$\\sum_{i=1}^{n} i$$\n\n---\n\n```rust\nfn main() {\n\tlet x = 1; // 注释\n}\n```\n";
        let parts = parts(source, Some(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
        let document = text(&parts, "word/document.xml");
        assert!(document.contains("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">一</w:t>"), "{document}");
        assert!(document.contains("<w:numPr><w:ilvl w:val=\"1\"/><w:numId w:val=\"2\"/></w:numPr></w:pPr><w:r><w:t xml:space=\"preserve\">内</w:t>"), "{document}");
        assert!(document.contains("<w:hyperlink r:id=\"rId5\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">页</w:t>"), "{document}");
        assert!(document.contains("<w:hyperlink w:anchor=\"_H1\" w:history=\"1\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">锚</w:t>"), "{document}");
        assert!(document.contains("<w:bookmarkStart w:id=\"0\" w:name=\"_H1\"/><w:r><w:t xml:space=\"preserve\">标题</w:t>"), "{document}");
        assert!(document.contains("<w:t xml:space=\"preserve\"> 与 缺 与 </w:t></w:r><w:hyperlink r:id=\"rId6\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/>"), "找不到的锚点只剩文字：{document}");
        let rels = text(&parts, "word/_rels/document.xml.rels");
        assert!(rels.contains("Target=\"file:///") && rels.contains("a%20b.md\" TargetMode=\"External\"/>"), "{rels}");
        assert!(document.contains("<m:oMathPara><m:oMath><m:nary>"), "{document}");
        assert!(document.contains("<w:pBdr><w:bottom w:val=\"single\""), "{document}");
        assert!(document.contains("<w:color w:val=\"CF222E\"/></w:rPr><w:t xml:space=\"preserve\">fn</w:t>") && document.contains("<w:tab/>"), "{document}");
        assert!(text(&parts, "word/numbering.xml").contains("<w:num w:numId=\"3\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"5\"/>"), "{:?}", text(&parts, "word/numbering.xml"));
    }

    #[test]
    fn inline_html_and_math_fallbacks() {
        let dir = std::env::temp_dir().join(format!("typemark-docx-html-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), tiny_png()).unwrap();
        let source = "a<br>b <b>粗</b> H<sub>2</sub>O <!-- c --> <span>x</span>\n\n$\\displaystyle$ 与 $\\unknowncmd{x}$\n\n![找不到](nope.png) 与 ![远](https://a.b/x.png)\n\n<img src=\"a.png\" width=\"50%\">\n";
        let document = text(&parts(source, Some(&dir)), "word/document.xml");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(document.contains("<w:t xml:space=\"preserve\">a</w:t></w:r><w:r><w:br/></w:r><w:r><w:t xml:space=\"preserve\">b </w:t></w:r><w:r><w:rPr><w:b/>"), "{document}");
        assert!(document.contains("<w:vertAlign w:val=\"subscript\"/></w:rPr><w:t xml:space=\"preserve\">2</w:t>") && !document.contains("<!--"), "{document}");
        assert!(document.contains("<w:t xml:space=\"preserve\">O &lt;span&gt;x&lt;/span&gt;</w:t>"), "{document}");
        assert!(document.contains("<w:rStyle w:val=\"VerbatimChar\"/></w:rPr><w:t xml:space=\"preserve\">$\\displaystyle$</w:t>") && document.contains("<w:t xml:space=\"preserve\">$\\unknowncmd{x}$</w:t>"), "{document}");
        assert!(document.contains("<w:color w:val=\"CF222E\"/></w:rPr><w:t xml:space=\"preserve\">找不到图片：找不到</w:t>"), "{document}");
        assert!(document.contains("<w:hyperlink r:id=\"rId6\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">远</w:t>"), "{document}");
    }

    #[test]
    fn empty_and_table_last_documents_are_valid() {
        let document = text(&parts("", None), "word/document.xml");
        assert!(document.contains("<w:body><w:sectPr>"), "{document}");
        let document = text(&parts("| a |\n|---|\n| b |\n", None), "word/document.xml");
        assert!(document.contains("</w:tbl><w:p></w:p><w:sectPr>"), "{document}");
        assert!(timestamp().contains('T') && timestamp().ends_with('Z'));
    }
}

