//! Markdown → Typst 源码，PDF 导出用它。文字一律写成字符串字面量（不受 Typst 标记语法影响），
//! 列表、表格这些容器用函数调用的形式（不受缩进影响），公式经 mitex 转换后交给 typst 排版。

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::ops::Range;
use std::path::Path;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Tag, TagEnd};

use super::{Events, Image, InlineTag, Options, Picture, Style, attribute, heading_anchors, load_image, local_file_url, mermaid_png, resolve_image};
use crate::highlight::Kind;
use crate::math::typst_string;
use crate::tr;

/// 一份生成好的 Typst 文档。
pub(crate) struct Document {
    pub text: String,
    /// 每条公式在 `text` 里占的区间和它的身份：排版报错时按区间找到公式，按身份告诉下一轮退回源码。
    pub math: Vec<(Range<usize>, MathSite)>,
    /// 要放进编译环境的资源：文件名、字节。源码里用 `/__typemark__/<文件名>` 引用。
    pub assets: Vec<(String, Vec<u8>)>,
}

/// 导出 PDF 时用到的字体族名（typst 看到的名字），按优先级排。
pub(crate) struct Fonts {
    pub body: Vec<String>,
    pub mono: Vec<String>,
}

/// 任务列表里普通项的圆点：和勾选框同宽，文字才对得齐。
const BULLET: &str = "#box(width: 9pt, height: 9pt, align(center + horizon, text(size: 7pt, \"•\"))) ";

/// A4 减去页边距后的版心宽度（pt）。图片按屏幕上的像素宽度（96 dpi）印，超过版心就缩到版心宽。
const TEXT_WIDTH_PT: f32 = (210.0 - 40.0) * 72.0 / 25.4;

/// 文档里一条公式的身份：正文里第几条，或哪个脚注里第几条。两轮生成之间不变。
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum MathSite {
    Body(usize),
    Note(String, usize),
}

/// 一条收集好的脚注：Typst 片段，以及里面各条公式的区间（相对片段开头）。
struct Note {
    text: String,
    math: Vec<(Range<usize>, MathSite)>,
}

pub(crate) fn render(source: &str, opts: &Options, plain_math: &HashSet<MathSite>, fonts: &Fonts) -> Document {
    let notes = footnotes(source, opts, plain_math);
    let anchors = heading_anchors(source);
    let mut builder = Builder::new(opts, plain_math, notes, anchors, Site::Body);
    preamble(&mut builder.out, opts, fonts);
    let mut events = Events::new(source);
    builder.blocks(&mut events);
    Document { text: builder.out, math: builder.math, assets: builder.assets }
}

/// 先扫一遍，收集脚注的定义：脚注可能写在被引用的位置之后，要先排好，引用处才能直接嵌入。
fn footnotes(source: &str, opts: &Options, plain_math: &HashSet<MathSite>) -> HashMap<String, Note> {
    let mut notes = HashMap::new();
    let mut events = Events::new(source);
    while let Some(event) = events.next() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = event {
            let label = label.to_string();
            let mut inner = Builder::new(opts, plain_math, HashMap::new(), Vec::new(), Site::Note(label.clone()));
            inner.blocks_until(&mut events, TagEnd::FootnoteDefinition);
            notes.insert(label, Note { text: inner.out.trim().to_string(), math: inner.math });
        }
    }
    notes
}

/// 各标题锚点对应的 typst 标签名。标签 `<…>` 里只能是标识符字符：连字符和 ② 这类不是标识符的字符
/// 一律换成下划线（锚点本身不变，页内链接仍按锚点找），换完重名的依次加序号。
fn typst_labels(anchors: &[String]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::with_capacity(anchors.len());
    for anchor in anchors {
        let base: String = anchor
            .chars()
            .map(|c| if c.is_alphabetic() || c.is_ascii_digit() { c } else { '_' })
            .collect();
        let mut label = base.clone();
        let mut n = 1;
        while labels.contains(&label) {
            label = format!("{base}_{n}");
            n += 1;
        }
        labels.push(label);
    }
    labels
}

/// 文档开头：纸张、字体、各级标题与代码块的样式。
fn preamble(out: &mut String, opts: &Options, fonts: &Fonts) {
    let chinese = opts.title.chars().take(200).any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c));
    let quoted = |names: &[String]| names.iter().map(|name| typst_string(name)).collect::<Vec<_>>().join(", ");
    let [k, s, c, n] = crate::theme::code_colors(crate::theme::ThemeName::Light).map(|value| format!("#{value:06X}"));
    let _ = write!(
        out,
        "#set document(title: {})\n\
         #set page(paper: \"a4\", margin: (x: 20mm, y: 22mm), numbering: \"1 / 1\")\n\
         #set text(font: ({}), size: 10.5pt, lang: {}, region: {})\n\
         #set par(justify: true, leading: 0.8em, spacing: 1.1em)\n\
         #set heading(numbering: none)\n\
         #show heading: set block(above: 1.5em, below: 0.7em)\n\
         #show heading: set text(weight: \"semibold\")\n\
         #show heading.where(level: 1): set text(size: 20pt)\n\
         #show heading.where(level: 2): set text(size: 16pt)\n\
         #show heading.where(level: 3): set text(size: 13pt)\n\
         #show heading.where(level: 4): set text(size: 11.5pt)\n\
         #show link: set text(fill: rgb(\"#0969DA\"))\n\
         #set list(indent: 1.4em, body-indent: 0.5em, spacing: 0.55em)\n\
         #set enum(indent: 1.4em, body-indent: 0.5em, spacing: 0.55em)\n\
         #show footnote: set text(size: 8pt)\n\
         #import \"/mitex/mod.typ\": mitex-scope\n\
         #let quote-block(body) = block(above: 1.1em, below: 1.1em, inset: (left: 0.8em), stroke: (left: 2pt + luma(190)), \
         text(fill: luma(70), body))\n\
         #let code-block(body) = block(width: 100%, fill: luma(246), stroke: 0.4pt + luma(215), radius: 4pt, \
         inset: (x: 8pt, y: 7pt), text(font: ({}), size: 8.2pt, body))\n\
         #let code-inline(body) = text(font: ({}), size: 0.92em, fill: luma(50), body)\n\
         #let kw(body) = text(fill: rgb(\"{k}\"), body)\n\
         #let st(body) = text(fill: rgb(\"{s}\"), body)\n\
         #let cm(body) = text(fill: rgb(\"{c}\"), body)\n\
         #let nm(body) = text(fill: rgb(\"{n}\"), body)\n\
         #let todo(done) = box(width: 9pt, height: 9pt, radius: 1.5pt, stroke: 0.6pt + luma(130), \
         fill: if done {{ rgb(\"#0969DA\") }} else {{ white }}, \
         align(center + horizon, if done {{ text(size: 6.5pt, fill: white, weight: \"bold\", \"\u{2713}\") }}))\n",
        typst_string(opts.title),
        quoted(&fonts.body),
        if chinese { "\"zh\"" } else { "\"en\"" },
        if chinese { "\"cn\"" } else { "\"us\"" },
        quoted(&fonts.mono),
        quoted(&fonts.mono),
    );
}

struct Builder<'a> {
    opts: &'a Options<'a>,
    out: String,
    math: Vec<(Range<usize>, MathSite)>,
    math_seen: usize,
    /// 这些公式不排版，直接显示 LaTeX 源码（上一轮排版报错的）。
    plain_math: &'a HashSet<MathSite>,
    pictures: HashMap<String, String>,
    sizes: HashMap<String, (u32, u32)>,
    assets: Vec<(String, Vec<u8>)>,
    notes: HashMap<String, Note>,
    /// 各标题的页内锚点，按出现顺序；页内链接 `#锚点` 拿它找标题。
    anchors: Vec<String>,
    /// 各标题锚点对应的 typst 标签名，顺序同 `anchors`。
    labels: Vec<String>,
    headings: usize,
    /// 正在写的链接是不是真的成了链接（目标找不到时就只剩文字）。
    links: Vec<bool>,
    in_head: bool,
    /// 正文还是某个脚注的定义：决定公式的身份。
    site: Site,
    /// 刚丢掉一个 HTML 注释：下一段文字开头的空格不要了，免得出现两个空格。
    after_comment: bool,
}

enum Site {
    Body,
    Note(String),
}

impl<'a> Builder<'a> {
    fn new(
        opts: &'a Options<'a>,
        plain_math: &'a HashSet<MathSite>,
        notes: HashMap<String, Note>,
        anchors: Vec<String>,
        site: Site,
    ) -> Self {
        Self {
            opts,
            out: String::new(),
            math: Vec::new(),
            math_seen: 0,
            plain_math,
            pictures: HashMap::new(),
            sizes: HashMap::new(),
            assets: Vec::new(),
            notes,
            labels: typst_labels(&anchors),
            anchors,
            headings: 0,
            links: Vec::new(),
            in_head: false,
            site,
            after_comment: false,
        }
    }

    fn text(&mut self, text: &str) {
        let mut text = text;
        if self.after_comment {
            self.after_comment = false;
            if self.out.ends_with(" \"") || self.out.ends_with('\n') {
                text = text.trim_start_matches(' ');
            }
        }
        if !text.is_empty() {
            let _ = write!(self.out, "#{}", typst_string(text));
        }
    }

    fn raw(&mut self, text: &str) {
        if !text.is_empty() {
            let _ = write!(self.out, "#raw({})", typst_string(text));
        }
    }

    /// 走到与 `end` 配对的结束事件为止，中间的内容按块处理。
    fn blocks_until(&mut self, events: &mut Events<'_>, end: TagEnd) {
        events.until(end, |events, event| self.block(events, event));
    }

    fn blocks(&mut self, events: &mut Events<'_>) {
        while let Some(event) = events.next() {
            self.block(events, event);
        }
    }

    fn block(&mut self, events: &mut Events<'_>, event: Event<'static>) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => {
                    // 整段只有一张图：当成块，居中放
                    if events.only_image_until(TagEnd::Paragraph) {
                        if let Some(Event::Start(Tag::Image { dest_url, title, .. })) = events.next() {
                            self.image(events, &dest_url, &title, false);
                            events.next();
                            return;
                        }
                    }
                    self.blocks_until(events, TagEnd::Paragraph);
                    self.out.push_str("\n\n");
                }
                Tag::Heading { level, .. } => {
                    let label = self.labels.get(self.headings).cloned();
                    self.headings += 1;
                    self.out.push_str(&"=".repeat(level as usize));
                    self.out.push(' ');
                    self.blocks_until(events, TagEnd::Heading(level));
                    if let Some(label) = label {
                        let _ = write!(self.out, " <{label}>");
                    }
                    self.out.push_str("\n\n");
                }
                Tag::BlockQuote(kind) => {
                    self.out.push_str("#quote-block[\n");
                    self.blocks_until(events, TagEnd::BlockQuote(kind));
                    self.out.push_str("]\n\n");
                }
                Tag::CodeBlock(kind) => {
                    let lang = match &kind {
                        CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    let mut code = String::new();
                    events.until(TagEnd::CodeBlock, |_, event| {
                        if let Event::Text(text) = event {
                            code.push_str(&text);
                        }
                    });
                    if crate::markdown::is_mermaid_lang(&lang) {
                        if let Ok(picture) = mermaid_png(&code) {
                            self.figure(&picture);
                            return;
                        }
                    }
                    self.code_block(&lang, &code);
                }
                Tag::List(start) => self.list(events, start),
                Tag::Table(aligns) => self.table(events, &aligns),
                Tag::HtmlBlock => {
                    let mut html = String::new();
                    events.until(TagEnd::HtmlBlock, |_, event| {
                        if let Event::Html(text) = event {
                            html.push_str(&text);
                        }
                    });
                    self.html_block(&html);
                }
                Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) => {
                    events.until(tag.to_end(), |_, _| {});
                }
                other => self.inline(events, Event::Start(other)),
            },
            Event::Rule => self.out.push_str("#line(length: 100%, stroke: 0.6pt + luma(190))\n\n"),
            Event::Html(_) | Event::TaskListMarker(_) => {}
            event => self.inline(events, event),
        }
    }

    fn list(&mut self, events: &mut Events<'_>, start: Option<u64>) {
        // 有任务项的列表不画列表符号（勾选框就是它的符号），普通项自己补一个圆点
        let tasks = events.any_until(TagEnd::List(start.is_some()), |event| matches!(event, Event::TaskListMarker(_)));
        self.out.push_str(if start.is_none() { "#list(" } else { "#enum(" });
        if tasks {
            self.out.push_str(if start.is_none() { "marker: none, " } else { "numbering: none, " });
        }
        if let Some(start) = start.filter(|start| *start != 1) {
            let _ = write!(self.out, "start: {start}, ");
        }
        let mut first = true;
        let mut on_event = |this: &mut Self, events: &mut Events<'_>, event: Event<'static>| {
            if let Event::Start(Tag::Item) = event {
                if !first {
                    this.out.push_str(",\n");
                }
                first = false;
                this.out.push('[');
                let mut fresh = true;
                events.until(TagEnd::Item, |events, event| {
                    if std::mem::take(&mut fresh) && tasks && !matches!(event, Event::TaskListMarker(_)) {
                        this.out.push_str(BULLET);
                    }
                    match event {
                        Event::TaskListMarker(done) => {
                            let _ = write!(this.out, "#todo({done}) ");
                        }
                        event => this.block(events, event),
                    }
                });
                this.out.push(']');
            }
        };
        events.until(TagEnd::List(start.is_some()), |events, event| on_event(self, events, event));
        self.out.push_str(")\n\n");
    }

    fn table(&mut self, events: &mut Events<'_>, aligns: &[Alignment]) {
        let align = aligns
            .iter()
            .map(|align| match align {
                Alignment::None => "auto",
                Alignment::Left => "left",
                Alignment::Center => "center",
                Alignment::Right => "right",
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = write!(
            self.out,
            "#table(columns: {}, align: ({align}), stroke: 0.4pt + luma(190), inset: (x: 6pt, y: 4.5pt), \
             fill: (_, y) => if y == 0 {{ luma(238) }} else {{ none }},",
            aligns.len().max(1)
        );
        let on_event = |this: &mut Self, events: &mut Events<'_>, event: Event<'static>| match event {
            Event::Start(Tag::TableHead) => this.in_head = true,
            Event::End(TagEnd::TableHead) => this.in_head = false,
            Event::Start(Tag::TableRow) => this.out.push('\n'),
            Event::Start(Tag::TableCell) => {
                this.out.push_str(if this.in_head { "[#strong[" } else { "[" });
                let cell_start = this.out.len();
                events.until(TagEnd::TableCell, |events, event| match event {
                    Event::Start(Tag::Paragraph) if this.out.len() > cell_start => this.out.push_str("#linebreak()"),
                    event => this.inline(events, event),
                });
                this.out.push_str(if this.in_head { "]]" } else { "]" });
                this.out.push(',');
            }
            _ => {}
        };
        events.until(TagEnd::Table, |events, event| on_event(self, events, event));
        self.out.push_str("\n)\n\n");
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        self.out.push_str("#code-block[");
        let text = code.strip_suffix('\n').unwrap_or(code);
        match crate::highlight::detect(lang) {
            Some(lang) => {
                let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
                for (ix, (line, spans)) in lines.iter().zip(crate::highlight::highlight(lang, &lines)).enumerate() {
                    if ix > 0 {
                        self.out.push_str("#linebreak()");
                    }
                    let mut at = 0;
                    for (range, kind) in spans {
                        self.raw(&line[at..range.start]);
                        self.out.push_str(match kind {
                            Kind::Keyword => "#kw[",
                            Kind::String => "#st[",
                            Kind::Comment => "#cm[",
                            Kind::Number => "#nm[",
                        });
                        self.raw(&line[range.start..range.end]);
                        self.out.push(']');
                        at = range.end;
                    }
                    self.raw(&line[at..]);
                }
            }
            // 不着色的代码块逐行写成 raw 文本：过长的行由排版引擎在空格处折行
            None => {
                for (ix, line) in text.split('\n').enumerate() {
                    if ix > 0 {
                        self.out.push_str("#linebreak()");
                    }
                    self.raw(line);
                }
            }
        }
        self.out.push_str("]\n\n");
    }

    fn math(&mut self, latex: &str, display: bool) {
        let site = match &self.site {
            Site::Body => MathSite::Body(self.math_seen),
            Site::Note(label) => MathSite::Note(label.clone(), self.math_seen),
        };
        self.math_seen += 1;
        let plain = self.plain_math.contains(&site) || !delimiters_balanced(latex);
        let code = if plain { None } else { crate::math::typst_math(latex).ok() };
        match code {
            Some(code) => {
                let start = self.out.len();
                let _ = write!(
                    self.out,
                    "#math.equation(block: {display}, eval({}, mode: \"math\", scope: mitex-scope), numbering: none)",
                    typst_string(&code)
                );
                self.math.push((start..self.out.len(), site));
            }
            None => {
                let _ = write!(self.out, "#raw({}, block: {display})", typst_string(latex));
            }
        }
    }

    /// HTML 块：只有图片标签的按图片排（屏幕上也是这么显示的），其余当源码显示。
    fn html_block(&mut self, html: &str) {
        let trimmed = html.trim();
        if trimmed.starts_with("<img") {
            if let Some(src) = attribute(trimmed, "src") {
                let title = attribute(trimmed, "title").unwrap_or("");
                self.place_image("", src, title, false);
                return;
            }
        }
        self.code_block("", html);
    }

    /// 一张图片。`inline`：行内的小图；否则当块，居中，题注在下面。
    fn image(&mut self, events: &mut Events<'_>, dest_url: &str, title: &str, inline: bool) {
        let mut alt = String::new();
        events.until(TagEnd::Image, |_, event| {
            if let Event::Text(text) = event {
                alt.push_str(&text);
            }
        });
        self.place_image(&alt, dest_url, title, inline);
    }

    fn place_image(&mut self, alt: &str, dest_url: &str, title: &str, inline: bool) {
        let path = match resolve_image(dest_url, self.opts) {
            Image::Local(file) => self.place(&file),
            Image::Remote(url) => {
                let label = if alt.is_empty() { url.clone() } else { alt.to_string() };
                let _ = write!(self.out, "#link({})[#text(fill: luma(110))[{}]]", typst_string(&url), tr!("图片：#{}", typst_string(&label)));
                return;
            }
            Image::Missing => None,
        };
        let Some(path) = path else {
            let label = if alt.is_empty() { dest_url.to_string() } else { alt.to_string() };
            let _ = write!(self.out, "#text(fill: rgb(\"#CF222E\"))[{}]", tr!("找不到图片：#{}", typst_string(&label)));
            return;
        };
        let size = self.sizes.get(&path).copied().unwrap_or_default();
        if inline {
            let _ = write!(self.out, "#box(image({}, height: 1.2em))", typst_string(&path));
            return;
        }
        self.out.push_str("#align(center)[");
        self.picture(&size, &path);
        self.out.push(']');
        if !title.is_empty() {
            let _ = write!(self.out, "\n\n#align(center)[#text(size: 9pt, fill: luma(110))[#{}]]", typst_string(title));
        }
        self.out.push_str("\n\n");
    }

    /// 一行文字高度以上的图：按屏幕上的像素宽度印，超过版心就缩到版心宽。
    fn picture(&mut self, size: &(u32, u32), path: &str) {
        let width = size.0 as f32 * 0.75;
        let _ = write!(
            self.out,
            "#image({}, width: {})",
            typst_string(path),
            if width > TEXT_WIDTH_PT || size.0 == 0 { "100%".to_string() } else { format!("{width:.1}pt") }
        );
    }

    /// 把一张本地图片放进资源（同一张只放一次），返回资源路径。
    fn place(&mut self, file: &Path) -> Option<String> {
        if matches!(self.site, Site::Note(_)) {
            return None;
        }
        let key = file.to_string_lossy().into_owned();
        if let Some(path) = self.pictures.get(&key) {
            return Some(path.clone());
        }
        let picture = load_image(file).ok()?;
        let path = self.add(picture);
        self.pictures.insert(key, path.clone());
        Some(path)
    }

    fn add(&mut self, picture: Picture) -> String {
        let name = format!("img-{}.{}", self.assets.len() + 1, picture.extension);
        let path = format!("/__typemark__/{name}");
        self.sizes.insert(path.clone(), (picture.width, picture.height));
        self.assets.push((name, picture.bytes));
        path
    }

    fn figure(&mut self, picture: &Picture) {
        let path = self.add(Picture {
            bytes: picture.bytes.clone(),
            width: picture.width,
            height: picture.height,
            extension: picture.extension,
        });
        self.out.push_str("#align(center)[");
        self.picture(&(picture.width, picture.height), &path);
        self.out.push_str("]\n\n");
    }

    fn inline(&mut self, events: &mut Events<'_>, event: Event<'static>) {
        match event {
            Event::Text(text) => self.text(&text),
            Event::Code(text) => self.raw(&text),
            Event::InlineMath(text) => self.math(&text, false),
            Event::DisplayMath(text) => self.math(&text, true),
            Event::SoftBreak => self.out.push(' '),
            Event::HardBreak => self.out.push_str("#linebreak()"),
            Event::FootnoteReference(label) => match self.notes.get(label.as_ref()) {
                Some(note) => {
                    let start = self.out.len() + "#footnote[".len();
                    let _ = write!(self.out, "#footnote[{}]", note.text);
                    self.math.extend(note.math.iter().map(|(range, site)| (start + range.start..start + range.end, site.clone())));
                }
                None => {
                    let _ = write!(self.out, "#super[{}]", typst_string(&label));
                }
            },
            Event::Start(tag) => match tag {
                Tag::Emphasis => self.out.push_str("#emph["),
                Tag::Strong => self.out.push_str("#strong["),
                Tag::Strikethrough => self.out.push_str("#strike["),
                Tag::Superscript => self.out.push_str("#super["),
                Tag::Subscript => self.out.push_str("#sub["),
                Tag::Link { dest_url, .. } => self.link(&dest_url),
                Tag::Image { dest_url, title, .. } => self.image(events, &dest_url, &title, true),
                other => self.block(events, Event::Start(other)),
            },
            Event::End(end) => match end {
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Superscript | TagEnd::Subscript => {
                    self.out.push(']');
                }
                TagEnd::Link => {
                    if self.links.pop() == Some(true) {
                        self.out.push(']');
                    }
                }
                _ => {}
            },
            Event::InlineHtml(tag) => match super::inline_tag(&tag) {
                InlineTag::Comment => self.after_comment = true,
                InlineTag::Break => self.out.push_str("#linebreak()"),
                InlineTag::Open(style) => self.out.push_str(open(style)),
                InlineTag::Close(_) => self.out.push(']'),
                InlineTag::Other => self.text(&tag),
            },
            Event::Html(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    /// 链接：网址原样给；页内锚点找得到标题才成链接；本地文件存在时链到它，否则只剩文字。
    fn link(&mut self, dest_url: &str) {
        let linked = if let Some(anchor) = dest_url.strip_prefix('#') {
            self.anchors
                .iter()
                .position(|known| known.as_str() == anchor)
                .map(|at| format!("#link(<{}>)", self.labels[at]))
        } else if dest_url.contains("://") || dest_url.starts_with("mailto:") {
            Some(format!("#link({})", typst_string(dest_url)))
        } else {
            local_file_url(dest_url, self.opts.base_dir).map(|url| format!("#link({})", typst_string(&url)))
        };
        self.links.push(linked.is_some());
        if let Some(linked) = linked {
            self.out.push_str(&linked);
            self.out.push('[');
        }
    }
}

/// 行内 HTML 的开始标签 → Typst。
fn open(style: Style) -> &'static str {
    match style {
        Style::Bold => "#strong[",
        Style::Italic => "#emph[",
        Style::Strike => "#strike[",
        Style::Underline => "#underline[",
        Style::Code => "#code-inline[",
        Style::Sub => "#sub[",
        Style::Sup => "#super[",
    }
}

/// 花括号、`\left` / `\right` 配不齐的公式 mitex 照样能转，但排版会报错：先判出来，直接按源码显示。
fn delimiters_balanced(latex: &str) -> bool {
    let mut chars = latex.chars().peekable();
    let (mut braces, mut lefts, mut rights) = (0i32, 0usize, 0usize);
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut name = String::new();
                while chars.peek().is_some_and(char::is_ascii_alphabetic) {
                    name.push(chars.next().unwrap_or_default());
                }
                match name.as_str() {
                    "left" => lefts += 1,
                    "right" => rights += 1,
                    _ => {}
                }
                if name.is_empty() {
                    chars.next();
                }
            }
            '{' => braces += 1,
            '}' => braces -= 1,
            _ => {}
        }
    }
    braces == 0 && lefts == rights
}

#[cfg(test)]
mod tests {
    use super::super::slug;
    use super::*;

    fn fonts() -> Fonts {
        Fonts { body: vec!["Noto Sans".into()], mono: vec!["DejaVu Sans Mono".into()] }
    }

    fn opts() -> Options<'static> {
        Options { base_dir: None, attachments: &[], title: "T", dark: false, out_dir: None, body_font: "" }
    }

    fn body(source: &str) -> String {
        let document = render(source, &opts(), &HashSet::new(), &fonts());
        let start = document.text.find("#let todo").unwrap();
        document.text[document.text[start..].find('\n').unwrap() + start + 1..].to_string()
    }

    /// 把生成结果里的字符串字面量按顺序拼起来（文字最后念出来是什么）。
    fn spoken(out: &str) -> String {
        let (mut text, mut rest) = (String::new(), out);
        while let Some(at) = rest.find('"') {
            let (head, tail) = rest.split_at(at);
            if !head.ends_with('#') && !head.ends_with('(') {
                rest = &tail[1..];
                continue;
            }
            let mut value = String::new();
            let mut end = tail.len();
            let mut chars = tail[1..].char_indices();
            while let Some((at, c)) = chars.next() {
                match c {
                    '\\' => match chars.next() {
                        Some((_, c @ ('"' | '\\' | '{' | '}'))) => value.push(c),
                        _ => {}
                    },
                    '"' => {
                        end = at + 1;
                        break;
                    }
                    c => value.push(c),
                }
            }
            text.push_str(&value);
            rest = &tail[end..];
        }
        text
    }

    #[test]
    fn text_is_always_a_string_literal() {
        let source = r#"a \$ \* \_ \[f\] \\j \{k\} --l ... "q" 's' \#h `i` <g> &amp; <b>粗</b>"#;
        let out = body(source);
        assert_eq!(spoken(&out), "a $ * _ [f] \\j {k} --l ... \"q\" 's' #h i <g> & 粗", "{out}");
        assert!(out.contains(r#"\"q\""#) && out.contains(r#"\j "#) && out.contains(r#"\{k"#) && out.contains(r#"\} --l"#), "引号、反斜杠、花括号在字符串里转义：{out}");
        assert!(out.contains("#raw(\"i\")") && out.contains("#strong[#\"粗\"]"), "{out}");
    }

    #[test]
    fn blocks_use_function_calls() {
        let out = body("# 标题 A\n\n> 引用\n\n- 项一\n  - 项 1.1\n- [x] 做完\n\n3. 三\n\n| a | b |\n|:--|--:|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n---\n");
        assert!(out.contains("= #\"标题 A\" <标题_a>\n\n"), "{out}");
        assert!(out.contains("#quote-block[\n#\"引用\"\n\n]\n\n"), "{out}");
        assert!(out.contains("#list(marker: none, [#box(width: 9pt, height: 9pt, align(center + horizon, text(size: 7pt, \"•\"))) #\"项一\"#list([#\"项 1.1\"])\n\n],\n[#todo(true) #\"做完\"])\n\n"), "{out}");
        assert!(out.contains("#enum(start: 3, [#\"三\"])\n\n"), "{out}");
        assert!(out.contains("#table(columns: 2, align: (left, right)"), "{out}");
        assert!(out.contains(",[#strong[#\"a\"]],[#strong[#\"b\"]],\n[#\"1\"],[#\"2\"],\n)\n\n"), "{out}");
        assert!(out.contains(concat!(r#"#code-block[#kw[#raw("fn")]#raw(" main() \{\}")]"#, "\n\n")), "{out}");
        assert!(out.contains("#line(length: 100%"), "{out}");
    }

    #[test]
    fn a_long_line_in_an_uncolored_code_block_stays_plain_raw_text() {
        let long = "markdown 源文本 ──editor.rs──▶ EditorBuf（全文 + 光标/选区/撤销栈，纯数据，可单测），这一行比平常代码块里的行都长";
        let out = body(&format!("```\n{long}\n第二行\n```\n"));
        assert!(out.contains(&format!("#code-block[#raw(\"{long}\")#linebreak()#raw(\"第二行\")]\n\n")), "{out}");
        assert!(!out.contains("linebreaks"), "{out}");
    }

    #[test]
    fn math_footnotes_and_links() {
        let out = body("见[^n]与[x^2](#x-2)，[页](https://a.b) 和 [无](#nope)。公式 $x^2$。\n\n## x^2\n\n[^n]: 注 *释*\n");
        assert!(out.contains("#footnote[#\"注 \"#emph[#\"释\"]]"), "{out}");
        assert!(out.contains("#link(<x_2>)[#\"x^2\"]"), "{out}");
        assert!(out.contains("#link(\"https://a.b\")[#\"页\"]"), "{out}");
        assert!(out.contains("#\" 和 \"#\"无\"#\"。公式 \""), "找不到的锚点只剩文字：{out}");
        assert!(out.contains("== #\"x^2\" <x_2>"), "{out}");
        assert!(out.contains("\n\n") && out.contains("#math.equation(block: false, eval("), "{out}");
    }

    #[test]
    fn failing_math_falls_back_to_its_source() {
        let source = "$\\frac{a}{b}$ 和 $x$";
        let first = render(source, &opts(), &HashSet::new(), &fonts());
        assert_eq!(first.math.len(), 2);
        let second = render(source, &opts(), &HashSet::from([MathSite::Body(0)]), &fonts());
        assert_eq!(second.math.len(), 1, "退回源码的那条不再记区间");
        assert!(second.text.contains(r#"#raw("\\frac\{a\}\{b\}", block: false)"#), "{}", second.text);
        assert!(second.text.contains("eval(\"x"));
    }

    #[test]
    fn math_inside_footnotes_has_its_own_identity() {
        let source = "[^n]\n\n[^n]: 注 $\\frac{a}{b}$ 和 $y$";
        let first = render(source, &opts(), &HashSet::new(), &fonts());
        assert_eq!(first.math.len(), 2);
        assert_eq!(first.math[0].1, MathSite::Note("n".into(), 0));
        assert!(first.text[first.math[0].0.clone()].starts_with("#math.equation(block: false"));
        let second = render(source, &opts(), &HashSet::from([MathSite::Note("n".into(), 0)]), &fonts());
        assert_eq!(second.math.len(), 1);
        assert!(second.text.contains(r##"#footnote[#"注 "#raw("\\frac\{a\}\{b\}", block: false)#" 和 "#math.equation("##), "{}", second.text);
    }

    #[test]
    fn unbalanced_delimiters_are_shown_as_source() {
        assert!(delimiters_balanced(r"\frac{a}{b} \left( x \right) \{ \text{a\{b}"));
        assert!(!delimiters_balanced(r"\frac{a}{b"));
        assert!(!delimiters_balanced(r"\left( x"));
        assert!(!delimiters_balanced("a}"));
        // 花括号不齐的 `$…$` 解析器根本不当公式；能到这里的只有 \left / \right 这类
        let out = body("$\\left( x$ 与 $\\frac{1}{2}$");
        assert!(out.contains("#raw(\"\\\\left( x\", block: false)"), "{out}");
        assert!(out.contains("#math.equation(block: false"), "{out}");
    }

    #[test]
    fn anchors_and_file_urls() {
        assert_eq!(slug("Hello, World! 你好"), "hello-world-你好");
        assert_eq!(slug("???"), "heading");
        let dir = std::env::temp_dir().join(format!("typemark-tdoc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a b.md"), "x").unwrap();
        let url = super::super::local_file_url("a b.md", Some(&dir)).unwrap();
        assert!(url.ends_with("/a%20b.md"), "{url}");
        assert_eq!(super::super::local_file_url("missing.md", Some(&dir)), None);
        std::fs::remove_dir_all(&dir).unwrap();
        let out = body("# A\n\n# A\n\n# A B\n\n[1](#a) [2](#a-1) [3](#a-b)\n");
        assert!(out.contains("= #\"A\" <a>\n\n") && out.contains("= #\"A\" <a_1>\n\n") && out.contains("<a_b>"), "{out}");
        assert!(out.contains("#link(<a>)[#\"1\"]#\" \"#link(<a_1>)[#\"2\"]#\" \"#link(<a_b>)[#\"3\"]"), "{out}");
    }

    #[test]
    fn heading_labels_are_typst_identifiers() {
        let anchors = || ["0.2.1 — 性能②：内存", "0.2.1 — 性能③：内存", "a-b", "a_b"].map(slug).to_vec();
        assert_eq!(anchors(), ["0-2-1-性能②-内存", "0-2-1-性能③-内存", "a-b", "a_b"]);
        // ② 不是标识符字符；换过之后两个标题重名，后一个加序号；连字符换成下划线后与 a_b 撞名的也一样处理
        assert_eq!(typst_labels(&anchors()), ["0_2_1_性能__内存", "0_2_1_性能__内存_1", "a_b", "a_b_1"]);
        let out = body("# 一②\n\n# 一③\n\n[甲](#一②) [乙](#一③)\n");
        assert!(out.contains(" <一_>\n\n") && out.contains(" <一__1>\n\n"), "{out}");
        assert!(out.contains("#link(<一_>)[#\"甲\"]") && out.contains("#link(<一__1>)[#\"乙\"]"), "{out}");
    }

    #[test]
    fn inline_html_keeps_its_meaning_where_it_can() {
        let out = body("a<br>b <!-- c --> <b>d</b> <span>x</span> H<sub>2</sub>O<br/>\n\n<img src=\"a.png\" width=\"50%\">\n\n<div>块</div>\n");
        assert!(out.contains("#\"a\"#linebreak()#\"b \"#strong[#\"d\"]"), "{out}");
        assert!(out.contains("#strong[#\"d\"]#\" \"#\"<span>\"#\"x\"#\"</span>\"#\" H\"#sub[#\"2\"]#\"O\"#linebreak()"), "{out}");
        assert!(!out.contains("<!--"), "注释丢掉：{out}");
        assert!(out.contains("[找不到图片：#\"a.png\"]"), "{out}");
        assert!(out.contains("#code-block[#raw(\"<div>块</div>\")]"), "{out}");
        assert_eq!(super::super::attribute("<img src='a b.png' width=50%>", "width"), Some("50%"));
        assert_eq!(super::super::attribute("<img data-src=\"x.png\" src=\"y.png\">", "src"), Some("y.png"));
    }
}


