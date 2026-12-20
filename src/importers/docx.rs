//! Word → Markdown：自己拆 .docx（一包 XML）。正文里的段落、标题、列表、表格、引用、代码块、公式、
//! 图片、脚注、超链接都认出来；图片解出来存成附件，公式转回 LaTeX。字体、字号、颜色这些版式不带过来。

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use roxmltree::Node;

use super::omml;
use super::{Document, Options, finish, store_image};
use crate::tr;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const M: &str = omml::NS;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const V: &str = "urn:schemas-microsoft-com:vml";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

/// 块级的包装元素，里面照常是段落和表格。
const BLOCK_WRAPPERS: &[&str] = &["sdt", "sdtContent", "customXml", "ins", "moveTo", "smartTag", "fldSimple"];
/// 行内的包装元素，里面照常是文字块。
const INLINE_WRAPPERS: &[&str] = &["sdt", "sdtContent", "customXml", "ins", "moveTo", "smartTag", "dir", "bdo"];

pub(crate) fn import(bytes: &[u8], opts: &Options) -> Result<Document, String> {
    let parts = crate::zip::read(bytes).map_err(|err| tr!("不是有效的 Word 文档：{}", err))?;
    let text = |name: &str| parts.get(name).map(|data| String::from_utf8_lossy(data).into_owned());
    let document_xml = text("word/document.xml")
        .ok_or(tr!("这个文件不是 Word 文档：里面没有正文（word/document.xml），可能是旧的 .doc 或者别的格式"))?;
    let styles_xml = text("word/styles.xml");
    let numbering_xml = text("word/numbering.xml");
    let footnotes_xml = text("word/footnotes.xml");
    let rels_xml = text("word/_rels/document.xml.rels");
    let note_rels_xml = text("word/_rels/footnotes.xml.rels");
    let document =
        roxmltree::Document::parse(&document_xml).map_err(|err| tr!("Word 文档的正文不是规范的 XML：{}", err))?;
    let body = child(document.root_element(), W, "body").ok_or(tr!("Word 文档里没有正文"))?;
    let mut reader = Reader {
        opts,
        parts: &parts,
        rels: relationships(parse(rels_xml.as_deref(), tr!("Word 文档的关系表"))?.as_ref()),
        styles: parse(styles_xml.as_deref(), tr!("Word 文档的样式表"))?.as_ref().map(styles_table).unwrap_or_default(),
        numbering: Numbering::parse(parse(numbering_xml.as_deref(), tr!("Word 文档的编号定义"))?.as_ref()),
        footnotes: HashMap::new(),
        images: HashMap::new(),
        bookmarks: HashMap::new(),
        counters: HashMap::new(),
        fields: Vec::new(),
        list_level: None,
        line_break: "  \n",
        header: false,
        code: Vec::new(),
        code_lang: None,
        code_before: None,
        used_footnotes: Vec::new(),
        out: String::new(),
        warnings: Vec::new(),
        unsaved_images: 0,
        unread_images: 0,
    };
    reader.bookmarks = reader.heading_bookmarks(body);
    let note_rels = relationships(parse(note_rels_xml.as_deref(), tr!("Word 文档的脚注的关系表"))?.as_ref());
    reader.read_footnotes(parse(footnotes_xml.as_deref(), tr!("Word 文档的脚注"))?.as_ref(), note_rels);
    reader.blocks(body);
    reader.finish()
}

fn parse<'a>(xml: Option<&'a str>, what: &str) -> Result<Option<roxmltree::Document<'a>>, String> {
    xml.map(|xml| roxmltree::Document::parse(xml).map_err(|err| tr!("{}不是规范的 XML：{}", what, err)))
        .transpose()
}

fn kids<'a>(node: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> + 'a {
    node.children().filter(|kid| kid.is_element())
}

fn child<'a>(node: Node<'a, 'a>, ns: &str, name: &str) -> Option<Node<'a, 'a>> {
    kids(node).find(|kid| kid.has_tag_name((ns, name)))
}

fn descendants<'a>(node: Node<'a, 'a>, ns: &'a str, name: &'a str) -> impl Iterator<Item = Node<'a, 'a>> + 'a {
    node.descendants().filter(move |kid| kid.is_element() && kid.has_tag_name((ns, name)))
}

/// 开关类的元素写了、又没写明是关着，就是开着。
fn on(node: Node<'_, '_>) -> bool {
    node.attribute((W, "val")).is_none_or(|value| !matches!(value, "0" | "false" | "off"))
}

fn relationships(xml: Option<&roxmltree::Document>) -> HashMap<String, String> {
    xml.into_iter()
        .flat_map(|doc| doc.descendants())
        .filter(|node| node.has_tag_name((REL, "Relationship")))
        .filter_map(|node| Some((node.attribute("Id")?.to_string(), node.attribute("Target")?.to_string())))
        .collect()
}

/// `w:numPr` 的内容：（编号实例，层级）。
fn numbering_of(numbering: Node<'_, '_>) -> Option<(String, usize)> {
    Some((
        child(numbering, W, "numId").and_then(|node| node.attribute((W, "val")))?.to_string(),
        child(numbering, W, "ilvl").and_then(|node| node.attribute((W, "val"))).and_then(|value| value.parse().ok()).unwrap_or(0),
    ))
}

fn styles_table(xml: &roxmltree::Document) -> HashMap<String, Style> {
    xml.descendants()
        .filter(|node| node.has_tag_name((W, "style")))
        .filter_map(|node| {
            let value = |name: &str| child(node, W, name).and_then(|node| node.attribute((W, "val")).map(str::to_string));
            Some((
                node.attribute((W, "styleId"))?.to_string(),
                Style {
                    name: value("name")?.to_ascii_lowercase(),
                    based_on: value("basedOn"),
                    numbering: child(node, W, "pPr").and_then(|props| child(props, W, "numPr")).and_then(numbering_of),
                },
            ))
        })
        .collect()
}

struct Style {
    name: String,
    based_on: Option<String>,
    /// 样式自带的编号："List Bullet" 这类列表样式把编号定义在样式里。
    numbering: Option<(String, usize)>,
}

/// 一个段落用的样式：自己的样式名、沿着"基于"往上的一串名字，以及带编号时是哪一个。
struct Chain {
    names: Vec<String>,
    numbering: Option<(String, usize)>,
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
}

#[derive(Clone)]
enum Span {
    Text { text: String, format: Format },
    /// 已经是 Markdown 的片段：链接、图片、公式、脚注引用、换行。
    Raw(String),
}

#[derive(Default)]
struct Field {
    instruction: String,
    spans: Vec<Span>,
}

enum Link {
    None,
    External(String),
    Internal(String),
}

struct Reader<'a> {
    opts: &'a Options<'a>,
    parts: &'a HashMap<String, Vec<u8>>,
    rels: HashMap<String, String>,
    styles: HashMap<String, Style>,
    numbering: Numbering,
    /// 脚注编号 → 内容。
    footnotes: HashMap<String, String>,
    /// 图片所在的包内路径 → 附件路径（存不了是 None）。
    images: HashMap<String, Option<String>>,
    /// 标题上的书签名 → 这个标题的页内锚点。
    bookmarks: HashMap<String, String>,
    counters: HashMap<(String, usize), u64>,
    /// 收集到一半的域，从外到内。
    fields: Vec<Field>,
    /// 上一个块是列表项时记着它的层级。
    list_level: Option<usize>,
    /// 段落里的软换行写成什么：正文里是硬换行，标题、单元格里是空格。
    line_break: &'static str,
    /// 正在读表头一行的单元格：里面的加粗不带走。
    header: bool,
    code: Vec<String>,
    /// 正在攒的代码块的语言、上一个代码段落的段前距（变了就是新的一块）。
    code_lang: Option<String>,
    code_before: Option<i64>,
    used_footnotes: Vec<String>,
    out: String,
    warnings: Vec<String>,
    unsaved_images: usize,
    unread_images: usize,
}

enum Kind {
    Para,
    Heading(u8),
    Quote,
    Code,
    Item,
}

impl Kind {
    fn new(names: &[String], numbered: bool) -> Self {
        let has = |part: &str| names.iter().any(|name| name == part || name.starts_with(&format!("{part} ")));
        let level = names
            .iter()
            .find_map(|name| name.strip_prefix("heading").and_then(|rest| rest.trim().parse::<u8>().ok()))
            .or_else(|| names.iter().any(|name| name == "title").then_some(1));
        if let Some(level) = level {
            return Self::Heading(level.clamp(1, 6));
        }
        if has("subtitle") {
            return Self::Heading(2);
        }
        if has("quote") || has("intense quote") || has("quotations") {
            return Self::Quote;
        }
        if ["code", "source", "verbatim", "html preformatted", "macro text", "plain text"].iter().any(|part| has(part))
            || names.iter().any(|name| name.starts_with("preformatted"))
        {
            return Self::Code;
        }
        if numbered {
            Self::Item
        } else {
            Self::Para
        }
    }
}

impl<'a> Reader<'a> {
    fn finish(mut self) -> Result<Document, String> {
        self.flush_code();
        self.flush_footnotes();
        if self.unsaved_images > 0 {
            self.warnings.push(tr!("有 {} 张图片没地方存放（没有打开文档，或者附件目录写不进去），正文里就没有这些图片", self.unsaved_images));
        }
        if self.unread_images > 0 {
            self.warnings.push(tr!("有 {} 张图片没带过来：链接的外部图片，或者 EMF/WMF、TIFF 这类显示不了的格式", self.unread_images));
        }
        let markdown = self.out.trim_end().to_string();
        if markdown.trim().is_empty() && !self.warnings.is_empty() {
            return Err(self.warnings.join(tr!("；")));
        }
        finish(markdown, self.warnings, tr!("Word 文档"))
    }

    /// 一个样式的名字，加上它沿着"基于"往上的一串名字。
    fn style_names(&self, id: &str) -> Vec<String> {
        let mut names = Vec::new();
        let mut current = Some(id.to_string());
        while let Some(id) = current.take() {
            match self.styles.get(&id) {
                Some(style) if names.len() < 8 => {
                    names.push(style.name.clone());
                    current = style.based_on.clone();
                }
                _ => {
                    if names.is_empty() {
                        names.push(id.to_ascii_lowercase());
                    }
                    break;
                }
            }
        }
        names
    }

    /// 段落的样式链；编号先看段落自己，再看样式链上第一个带编号的样式。
    fn chain(&self, paragraph: Node<'_, '_>) -> Chain {
        let props = child(paragraph, W, "pPr");
        let id = props.and_then(|props| child(props, W, "pStyle")).and_then(|style| style.attribute((W, "val")));
        let mut chain = Chain { names: Vec::new(), numbering: props.and_then(|props| child(props, W, "numPr")).and_then(numbering_of) };
        if let Some(id) = id {
            chain.names = self.style_names(id);
            let mut current = Some(id.to_string());
            while let Some(id) = current.take() {
                match self.styles.get(&id) {
                    Some(style) if chain.numbering.is_none() => {
                        chain.numbering = style.numbering.clone();
                        current = style.based_on.clone();
                    }
                    _ => break,
                }
            }
        }
        chain
    }

    fn blocks(&mut self, node: Node<'_, '_>) {
        for kid in kids(node) {
            if kid.tag_name().namespace() != Some(W) {
                continue;
            }
            match kid.tag_name().name() {
                "p" => self.paragraph(kid),
                "tbl" => self.table(kid),
                name if BLOCK_WRAPPERS.contains(&name) => self.blocks(kid),
                _ => {}
            }
        }
    }

    fn paragraph(&mut self, paragraph: Node<'_, '_>) {
        let chain = self.chain(paragraph);
        // 自动生成的目录不要：导入后阅读器自己会生成
        if chain.names.iter().any(|name| name.starts_with("toc")) {
            return;
        }
        match Kind::new(&chain.names, chain.numbering.is_some()) {
            Kind::Item => self.list_item(paragraph, chain.numbering.unwrap_or_default()),
            Kind::Code => {
                let code = code_text(paragraph);
                // 段前距比上一段大：新的一块；开头的隐藏文字是语言
                let before = code.before.unwrap_or(0);
                if (code.lang.is_some() || before > self.code_before.unwrap_or(0)) && !self.code.is_empty() {
                    self.flush_code();
                }
                if let Some(lang) = code.lang.filter(|lang| !lang.is_empty() && lang.chars().all(|c| c.is_ascii_alphanumeric() || "+-#._".contains(c))) {
                    self.code_lang = Some(lang);
                }
                self.code_before = Some(before);
                self.code.extend(code.text.split('\n').map(str::to_string));
            }
            Kind::Heading(level) => {
                let text = self.rendered(paragraph, " ");
                if !text.trim().is_empty() {
                    self.block(&format!("{} {}", "#".repeat(usize::from(level)), text.trim()));
                }
            }
            Kind::Quote => {
                let text = self.rendered(paragraph, "  \n");
                let quoted = text.trim().split('\n').map(|line| if line.is_empty() { ">".to_string() } else { format!("> {line}") }).collect::<Vec<_>>().join("\n");
                self.block(&quoted);
            }
            Kind::Para => {
                let indent = |name: &str| {
                    child(paragraph, W, "pPr").and_then(|props| child(props, W, "ind")).and_then(|ind| ind.attribute((W, name))).and_then(|value| value.parse::<i64>().ok())
                };
                let indented = indent("left").is_some_and(|left| left >= 360);
                // 列表项后面的段落：没有编号，但缩进在列表里，属于上一项
                let continuation = self.list_level.is_some()
                    && (indented || chain.names.iter().any(|name| name.starts_with("list paragraph") || name.starts_with("list continue")));
                let text = self.rendered(paragraph, "  \n");
                if text.trim().is_empty() {
                    if !continuation {
                        self.list_level = None;
                    }
                    return;
                }
                if continuation {
                    // 本应用导出的任务项：带悬挂缩进的普通段落，文字以勾选框开头
                    let (done, body) = task(&text);
                    if let (Some(done), (Some(left), Some(hanging))) = (done, (indent("left"), indent("hanging"))) {
                        let depth = ((left - hanging) / 360).max(0);
                        let level = usize::try_from(depth.saturating_sub(1)).unwrap_or(0).min(self.list_level.unwrap_or(0) + 1);
                        self.emit_item(level, "- ", Some(done), body.trim_start());
                        return;
                    }
                    let indent = "    ".repeat(self.list_level.unwrap_or(0) + 1);
                    self.out.push('\n');
                    let _ = write!(self.out, "{indent}{}", text.trim());
                    return;
                }
                self.block(&text);
            }
        }
    }

    /// 一个块，前面空一行写出去。
    fn block(&mut self, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.flush_code();
        if !self.out.is_empty() {
            self.out.push_str("\n\n");
        }
        self.out.push_str(text);
        self.list_level = None;
    }

    fn list_item(&mut self, paragraph: Node<'_, '_>, numbering: (String, usize)) {
        let text = self.rendered(paragraph, "  \n");
        let Some(marker) = self.numbering.marker(&numbering.0, numbering.1, &mut self.counters) else {
            self.block(&text);
            return;
        };
        // 层级不跳：上一层是 0，这一层最多是 1
        let level = self.list_level.map_or(0, |last| numbering.1.min(last + 1));
        let marker = match marker {
            Marker::Bullet => "- ".to_string(),
            Marker::Number(count) => format!("{count}. "),
        };
        let (task, body) = task(&text);
        self.emit_item(level, &marker, task, body.trim_start());
    }

    /// 写一个列表项：缩进、标记、任务勾选框、内容。
    fn emit_item(&mut self, level: usize, marker: &str, task: Option<bool>, body: &str) {
        self.flush_code();
        let mut line = format!("{}{marker}", "    ".repeat(level));
        if let Some(done) = task {
            line.push_str(if done { "[x] " } else { "[ ] " });
        }
        line.push_str(body);
        if self.list_level.is_none() {
            if !self.out.is_empty() {
                self.out.push_str("\n\n");
            }
        } else {
            self.out.push('\n');
        }
        self.out.push_str(&line);
        self.list_level = Some(level);
    }

    fn table(&mut self, table: Node<'_, '_>) {
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (index, row) in kids(table).filter(|kid| kid.has_tag_name((W, "tr"))).enumerate() {
            self.header = index == 0;
            let mut cells = Vec::new();
            for cell in kids(row).filter(|kid| kid.has_tag_name((W, "tc"))) {
                let text = self.cell(cell).replace('|', "\\|");
                let span = child(cell, W, "tcPr")
                    .and_then(|props| child(props, W, "gridSpan"))
                    .and_then(|node| node.attribute((W, "val")))
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(1);
                cells.extend(std::iter::repeat_n(text, span.max(1)));
            }
            rows.push(cells);
        }
        self.header = false;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let mut out = String::new();
        for (index, row) in rows.iter_mut().enumerate() {
            row.resize(columns, String::new());
            let _ = writeln!(out, "| {} |", row.join(" | "));
            if index == 0 {
                let _ = writeln!(out, "|{}|", vec![" --- "; columns].join("|"));
            }
        }
        self.block(out.trim_end());
    }

    /// 单元格里的内容：几段用 `<br>` 分开。
    fn cell(&mut self, cell: Node<'_, '_>) -> String {
        let mut lines = Vec::new();
        self.cell_lines(cell, &mut lines);
        lines.join("<br>")
    }

    /// 表格里再套表格在 Markdown 里放不下：嵌套的表格按"一格 | 一格"的文字带出来。
    fn cell_lines(&mut self, cell: Node<'_, '_>, lines: &mut Vec<String>) {
        for kid in kids(cell) {
            if kid.has_tag_name((W, "p")) {
                let text = self.rendered(kid, " ");
                if !text.trim().is_empty() {
                    lines.push(text.trim().to_string());
                }
            } else if kid.has_tag_name((W, "tbl")) {
                for row in kids(kid).filter(|kid| kid.has_tag_name((W, "tr"))) {
                    let mut texts = Vec::new();
                    for cell in kids(row).filter(|kid| kid.has_tag_name((W, "tc"))) {
                        let text = self.cell(cell);
                        if !text.is_empty() {
                            texts.push(text);
                        }
                    }
                    if !texts.is_empty() {
                        lines.push(texts.join(" | "));
                    }
                }
            }
        }
    }

    /// 一段里的内容（行内格式、链接、公式、图片、脚注引用）写成 Markdown。
    fn rendered(&mut self, paragraph: Node<'_, '_>, line_break: &'static str) -> String {
        let mut spans = Vec::new();
        self.line_break = line_break;
        self.walk(paragraph, &mut spans);
        // 没收尾的域（文档不规范）：已经收到的结果文字照常留下
        while let Some(field) = self.fields.pop() {
            let text = self.field_text(&field.instruction, &render(&field.spans));
            if !text.is_empty() {
                self.push(&mut spans, Span::Raw(text));
            }
        }
        render(&spans)
    }

    fn walk(&mut self, node: Node<'_, '_>, spans: &mut Vec<Span>) {
        for kid in kids(node) {
            match (kid.tag_name().namespace(), kid.tag_name().name()) {
                (Some(W), "r") => self.run(kid, spans),
                (Some(W), "hyperlink") => self.hyperlink(kid, spans),
                (Some(W), "fldSimple") => {
                    let mut inner = Vec::new();
                    self.walk(kid, &mut inner);
                    let text = self.field_text(kid.attribute((W, "instr")).unwrap_or(""), &render(&inner));
                    if !text.is_empty() {
                        self.push(spans, Span::Raw(text));
                    }
                }
                (Some(W), name) if INLINE_WRAPPERS.contains(&name) => self.walk(kid, spans),
                (Some(M), "oMathPara") => {
                    let latex: String = kids(kid).filter(|math| math.has_tag_name((M, "oMath"))).map(omml::latex).collect();
                    if !latex.is_empty() {
                        self.push(spans, Span::Raw(format!("$$\n{latex}\n$$")));
                    }
                }
                (Some(M), "oMath") => {
                    let latex = omml::latex(kid);
                    if !latex.is_empty() {
                        self.push(spans, Span::Raw(format!("${latex}$")));
                    }
                }
                _ => {}
            }
        }
    }

    fn hyperlink(&mut self, kid: Node<'_, '_>, spans: &mut Vec<Span>) {
        let target = kid
            .attribute((R, "id"))
            .and_then(|id| self.rels.get(id))
            .map(|target| target.strip_prefix('#').map_or_else(|| Link::External(target.clone()), |name| Link::Internal(name.to_string())))
            .or_else(|| kid.attribute((W, "anchor")).map(|anchor| Link::Internal(anchor.to_string())))
            .unwrap_or(Link::None);
        let mut inner = Vec::new();
        self.walk(kid, &mut inner);
        let text = self.link_text(target, &render(&inner));
        if !text.is_empty() {
            self.push(spans, Span::Raw(text));
        }
    }

    fn run(&mut self, run: Node<'_, '_>, spans: &mut Vec<Span>) {
        if hidden(run) {
            return;
        }
        let format = self.format(run);
        for kid in kids(run) {
            if kid.tag_name().namespace() != Some(W) {
                continue;
            }
            let plain = |text: &str| Span::Text { text: text.to_string(), format };
            match kid.tag_name().name() {
                "t" => {
                    let text = kid.text().unwrap_or("").trim_matches(['\n', '\r']);
                    if !text.is_empty() {
                        self.push(spans, plain(text));
                    }
                }
                "tab" | "ptab" => self.push(spans, plain(" ")),
                "br" | "cr" => {
                    if kid.attribute((W, "type")).is_none_or(|kind| matches!(kind, "textWrapping" | "line")) {
                        self.push(spans, Span::Raw(self.line_break.to_string()));
                    }
                }
                "noBreakHyphen" => self.push(spans, plain("-")),
                "sym" => {
                    if let Some(checkbox) = checkbox_symbol(kid) {
                        self.push(spans, Span::Text { text: format!("{checkbox} "), format: Format::default() });
                    }
                }
                "drawing" | "pict" | "object" => {
                    if let Some(image) = self.image(kid) {
                        self.push(spans, Span::Raw(image));
                    } else {
                        self.text_boxes(kid, spans);
                    }
                }
                "footnoteReference" => {
                    if let Some(id) = kid.attribute((W, "id")) {
                        if !self.used_footnotes.iter().any(|used| used == id) {
                            self.used_footnotes.push(id.to_string());
                        }
                        self.push(spans, Span::Raw(format!("[^{id}]")));
                    }
                }
                "instrText" => {
                    if let Some(field) = self.fields.last_mut() {
                        field.instruction.push_str(kid.text().unwrap_or(""));
                    }
                }
                "fldChar" => match kid.attribute((W, "fldCharType")) {
                    Some("begin") => self.fields.push(Field::default()),
                    Some("end") => {
                        if let Some(field) = self.fields.pop() {
                            let text = self.field_text(&field.instruction, &render(&field.spans));
                            if !text.is_empty() {
                                self.push(spans, Span::Raw(text));
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// 文本框、形状里的文字：取出来接在段落后面。AlternateContent 里 Choice 和 Fallback 各有一份，只要一份。
    fn text_boxes(&mut self, drawing: Node<'_, '_>, spans: &mut Vec<Span>) {
        for content in descendants(drawing, W, "txbxContent") {
            if content.ancestors().any(|node| node.has_tag_name((MC, "Fallback"))) {
                continue;
            }
            for paragraph in kids(content).filter(|kid| kid.has_tag_name((W, "p"))) {
                let mut inner = Vec::new();
                self.walk(paragraph, &mut inner);
                let text = render(&inner);
                if !text.trim().is_empty() {
                    self.push(spans, Span::Raw(text));
                    self.push(spans, Span::Raw(self.line_break.to_string()));
                }
            }
        }
    }

    /// 域的结果：超链接、交叉引用这类域还原成链接，其余的域只留结果文字。
    fn field_text(&self, instruction: &str, text: &str) -> String {
        let mut words = instruction.split_whitespace().map(|word| word.trim_matches(['"', '\'']));
        let command = words.next().unwrap_or("").to_ascii_uppercase();
        let argument = words.next().unwrap_or("");
        let link = match command.as_str() {
            "HYPERLINK" => argument.strip_prefix('#').map_or_else(|| Link::External(argument.to_string()), |name| Link::Internal(name.to_string())),
            "REF" | "PAGEREF" | "NOTEREF" => Link::Internal(argument.to_string()),
            _ => return text.to_string(),
        };
        self.link_text(link, text)
    }

    fn link_text(&self, target: Link, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        match target {
            Link::External(url) if !url.is_empty() => format!("[{text}]({})", escape_url(&url)),
            Link::Internal(anchor) => match self.bookmarks.get(&anchor) {
                Some(slug) => format!("[{text}](#{slug})"),
                None => text.to_string(),
            },
            _ => text.to_string(),
        }
    }

    /// 域里收集到的内容交给域，否则直接交给段落。
    fn push(&mut self, spans: &mut Vec<Span>, span: Span) {
        match self.fields.last_mut() {
            Some(field) => field.spans.push(span),
            None => spans.push(span),
        }
    }

    fn format(&self, run: Node<'_, '_>) -> Format {
        let Some(props) = child(run, W, "rPr") else {
            return Format::default();
        };
        let flag = |name: &str| child(props, W, name).is_some_and(on);
        let style = child(props, W, "rStyle").map_or_else(Vec::new, |style| self.style_names(style.attribute((W, "val")).unwrap_or("")));
        // 超链接、脚注引用的样式只是外观，不当成行内格式
        if style.iter().any(|name| name == "hyperlink" || name == "footnote reference") {
            return Format::default();
        }
        let has = |part: &str| style.iter().any(|name| name.starts_with(part));
        let align = child(props, W, "vertAlign").and_then(|node| node.attribute((W, "val")));
        Format {
            bold: !self.header && (flag("b") || has("strong") || has("bold")),
            italic: !self.header && (flag("i") || has("emphasis") || has("italic")),
            strike: flag("strike") || flag("dstrike"),
            code: ["code", "verbatim", "source", "html", "macro text"].iter().any(|part| has(part)),
            sub: align == Some("subscript") || has("subscript"),
            sup: align == Some("superscript") || has("superscript"),
            underline: child(props, W, "u").is_some_and(|node| node.attribute((W, "val")) != Some("none")),
        }
    }

    fn image(&mut self, drawing: Node<'_, '_>) -> Option<String> {
        let blip = drawing.descendants().find(|node| node.has_tag_name((A, "blip")) || node.has_tag_name((V, "imagedata")))?;
        let id = blip.attribute((R, "embed")).or_else(|| blip.attribute((R, "id"))).or_else(|| blip.attribute((R, "link")))?;
        let alt = descendants(drawing, WP, "docPr").find_map(|node| node.attribute("descr")).filter(|descr| !descr.is_empty()).unwrap_or("");
        let path = self.image_path(id)?;
        Some(crate::attachments::markdown_image(alt, &path))
    }

    fn image_path(&mut self, id: &str) -> Option<String> {
        let target = self.rels.get(id)?.trim_start_matches('/').to_string();
        let name = if target.starts_with("word/") { target.clone() } else { format!("word/{target}") };
        if let Some(path) = self.images.get(&name) {
            return path.clone();
        }
        let path = self.load_image(&name, &target);
        self.images.insert(name, path.clone());
        path
    }

    fn load_image(&mut self, name: &str, target: &str) -> Option<String> {
        let Some(bytes) = self.parts.get(name).filter(|bytes| !bytes.is_empty()) else {
            self.unread_images += 1;
            return None;
        };
        // 阅读器显示不了的格式（TIFF、ICO 这些）试着转成 PNG
        let displayable = crate::attachments::image_extension(Path::new(target));
        let converted = if displayable.is_none() { to_png(bytes) } else { None };
        let Some((bytes, extension)) = displayable.as_deref().map(|extension| (bytes.as_slice(), extension)).or_else(|| converted.as_ref().map(|png| (png.as_slice(), "png"))) else {
            self.unread_images += 1;
            return None;
        };
        let stored = store_image(self.opts, bytes, extension);
        if stored.is_none() {
            self.unsaved_images += 1;
        }
        stored
    }

    fn read_footnotes(&mut self, xml: Option<&roxmltree::Document>, rels: HashMap<String, String>) {
        let Some(xml) = xml else { return };
        // 脚注里的图片、链接走的是脚注自己的关系表
        let body_rels = std::mem::replace(&mut self.rels, rels);
        for note in xml.descendants().filter(|node| node.has_tag_name((W, "footnote"))) {
            let (Some(id), true) = (note.attribute((W, "id")), note.attribute((W, "type")).is_none()) else { continue };
            let mut lines = Vec::new();
            for paragraph in descendants(note, W, "p") {
                let text = self.rendered(paragraph, " ").replace('\n', " ");
                if !text.trim().is_empty() {
                    lines.push(text.trim().to_string());
                }
            }
            self.footnotes.insert(id.to_string(), lines.join(" "));
        }
        self.rels = body_rels;
    }

    fn flush_footnotes(&mut self) {
        if self.used_footnotes.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.used_footnotes);
        let mut out = String::new();
        for id in ids {
            if let Some(text) = self.footnotes.get(&id) {
                let _ = writeln!(out, "[^{id}]: {text}");
            }
        }
        self.block(out.trim_end());
    }

    /// 每个标题上的书签 → 这个标题的页内锚点（与导出时起的锚点同一个规则）。
    fn heading_bookmarks(&self, body: Node<'_, '_>) -> HashMap<String, String> {
        let mut used: Vec<String> = Vec::new();
        let mut out = HashMap::new();
        for paragraph in descendants(body, W, "p") {
            let chain = self.chain(paragraph);
            if chain.names.iter().any(|name| name.starts_with("toc")) || !matches!(Kind::new(&chain.names, chain.numbering.is_some()), Kind::Heading(_)) {
                continue;
            }
            let base = crate::export::slug(&plain(paragraph));
            let mut anchor = base.clone();
            let mut serial = 1;
            while used.contains(&anchor) {
                anchor = format!("{base}-{serial}");
                serial += 1;
            }
            used.push(anchor.clone());
            for mark in descendants(paragraph, W, "bookmarkStart").filter_map(|node| node.attribute((W, "name"))) {
                out.insert(mark.to_string(), anchor.clone());
            }
        }
        out
    }

    fn flush_code(&mut self) {
        if self.code.is_empty() {
            return;
        }
        let code = std::mem::take(&mut self.code).join("\n");
        if !self.out.is_empty() {
            self.out.push_str("\n\n");
        }
        let fence = "`".repeat((longest_ticks(&code) + 1).max(3));
        let lang = self.code_lang.take().unwrap_or_default();
        let _ = write!(self.out, "{fence}{lang}\n{code}\n{fence}");
        self.list_level = None;
    }
}

enum Marker {
    Bullet,
    Number(u64),
}

#[derive(Clone, Copy)]
struct Level {
    ordered: bool,
    start: u64,
}

#[derive(Clone, Default)]
struct Numbering {
    /// 抽象编号 → 各级的格式。
    abstracts: HashMap<String, Vec<Option<Level>>>,
    /// 编号实例 → 抽象编号、各级重新起始的值。
    nums: HashMap<String, (String, HashMap<usize, u64>)>,
}

impl Numbering {
    fn parse(xml: Option<&roxmltree::Document>) -> Self {
        let mut numbering = Numbering::default();
        let Some(xml) = xml else { return numbering };
        for node in xml.descendants().filter(|node| node.has_tag_name((W, "abstractNum"))) {
            let Some(id) = node.attribute((W, "abstractNumId")) else { continue };
            let mut levels: Vec<Option<Level>> = Vec::new();
            for level in kids(node).filter(|kid| kid.has_tag_name((W, "lvl"))) {
                let (Some(index), Some(format)) = (
                    level.attribute((W, "ilvl")).and_then(|value| value.parse::<usize>().ok()),
                    child(level, W, "numFmt").and_then(|node| node.attribute((W, "val"))),
                ) else {
                    continue;
                };
                let kind = (format != "none").then_some(Level {
                    ordered: format != "bullet",
                    start: child(level, W, "start").and_then(|node| node.attribute((W, "val"))).and_then(|value| value.parse().ok()).unwrap_or(1),
                });
                if index >= levels.len() {
                    levels.resize(index + 1, None);
                }
                levels[index] = kind;
            }
            numbering.abstracts.insert(id.to_string(), levels);
        }
        for node in xml.descendants().filter(|node| node.has_tag_name((W, "num"))) {
            let (Some(id), Some(abstract_id)) = (
                node.attribute((W, "numId")),
                child(node, W, "abstractNumId").and_then(|node| node.attribute((W, "val"))),
            ) else {
                continue;
            };
            let mut restarts = HashMap::new();
            for level in kids(node).filter(|kid| kid.has_tag_name((W, "lvlOverride"))) {
                let start = child(level, W, "startOverride").and_then(|node| node.attribute((W, "val"))).and_then(|value| value.parse().ok());
                if let (Some(index), Some(start)) = (level.attribute((W, "ilvl")).and_then(|value| value.parse().ok()), start) {
                    restarts.insert(index, start);
                }
            }
            numbering.nums.insert(id.to_string(), (abstract_id.to_string(), restarts));
        }
        numbering
    }

    /// 一个列表项该用什么标记；有序的顺手把计数往前走一步。
    fn marker(&self, number: &str, level: usize, counters: &mut HashMap<(String, usize), u64>) -> Option<Marker> {
        let (abstract_id, restarts) = self.nums.get(number)?;
        let levels = self.abstracts.get(abstract_id)?;
        let level_format = *levels.get(level).or_else(|| levels.last())?.as_ref()?;
        if !level_format.ordered {
            return Some(Marker::Bullet);
        }
        let start = restarts.get(&level).copied().unwrap_or(level_format.start);
        let count = counters.entry((number.to_string(), level)).or_insert(start);
        let current = *count;
        *count += 1;
        // 更深的一级从头数
        counters.retain(|(id, at), _| id != number || *at <= level);
        Some(Marker::Number(current))
    }
}

fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut png = Vec::new();
    ::image::load_from_memory(bytes).ok()?.write_to(&mut std::io::Cursor::new(&mut png), ::image::ImageFormat::Png).ok()?;
    Some(png)
}

/// 这个文字块是隐藏的（`w:vanish`）：文档里不显示，本应用导出时用它带代码块的语言。
fn hidden(run: Node<'_, '_>) -> bool {
    child(run, W, "rPr").and_then(|props| child(props, W, "vanish")).is_some_and(on)
}

/// 文字块里的文字：`w:t`、制表符、换行。
fn run_text(run: Node<'_, '_>) -> String {
    let mut out = String::new();
    for node in kids(run) {
        match node.tag_name().name() {
            "t" => out.push_str(node.text().unwrap_or("")),
            "tab" => out.push('\t'),
            "br" | "cr" => out.push('\n'),
            _ => {}
        }
    }
    out
}

/// 段落里的纯文字，不转义（隐藏的不算）：标题的锚点按它起。
fn plain(paragraph: Node<'_, '_>) -> String {
    descendants(paragraph, W, "r").filter(|run| !hidden(*run)).map(|run| run_text(run)).collect()
}

struct Code {
    text: String,
    /// 开头那一截隐藏文字：代码块的语言。
    lang: Option<String>,
    /// 段前距（twip）。
    before: Option<i64>,
}

/// 代码段落的文字。
fn code_text(paragraph: Node<'_, '_>) -> Code {
    let mut code = Code {
        text: String::new(),
        lang: None,
        before: child(paragraph, W, "pPr").and_then(|props| child(props, W, "spacing")).and_then(|spacing| spacing.attribute((W, "before"))).and_then(|value| value.parse().ok()),
    };
    for run in descendants(paragraph, W, "r") {
        if hidden(run) {
            if code.lang.is_none() {
                code.lang = Some(run_text(run));
            }
        } else {
            code.text.push_str(&run_text(run));
        }
    }
    code
}

/// 开头的勾选框（Word 的任务列表用 Wingdings 符号画）→ 任务列表；返回（是否勾选，后面的内容）。
fn task(text: &str) -> (Option<bool>, &str) {
    const MARKS: [(&str, bool); 3] = [("\u{2611} ", true), ("\u{2612} ", true), ("\u{2610} ", false)];
    MARKS.iter().find_map(|(mark, done)| text.strip_prefix(mark).map(|rest| (Some(*done), rest))).unwrap_or((None, text))
}

/// `w:sym` 里的勾选框：Wingdings、MS Gothic 这些符号字体里的方块。
fn checkbox_symbol(symbol: Node<'_, '_>) -> Option<char> {
    let code = u32::from_str_radix(symbol.attribute((W, "char"))?.trim_start_matches('F'), 16).ok()?;
    let font = symbol.attribute((W, "font")).unwrap_or("");
    if font.contains("Wingdings") {
        let (checked, unchecked) = (matches!(code & 0xFF, 0xFE | 0xFD), matches!(code & 0xFF, 0xA8 | 0x6F));
        return (checked || unchecked).then_some(if checked { '\u{2611}' } else { '\u{2610}' });
    }
    match code {
        0x2611 | 0x2612 | 0x2713 | 0x2714 => Some('\u{2611}'),
        0x2610 | 0x25A1 => Some('\u{2610}'),
        _ => None,
    }
}

/// Word 里的文字本来不是 Markdown：会被当成语法的字符前面加反斜杠。
/// `at_start`：在行首时 `#`、`>`、`-`、`1.` 这些也要转义。
fn escape(text: &str, mut at_start: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut digits = 0usize;
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        let space_after = next.is_none_or(|c| c == ' ' || c == '\t');
        let escapes = match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' => true,
            '!' | '~' => next == Some(c),
            '#' if at_start => matches!(next, Some('#')) || space_after,
            '>' if at_start => true,
            '-' | '+' if at_start => (c == '-' && next == Some('-')) || space_after,
            '.' | ')' if at_start && (1..10).contains(&digits) => space_after,
            _ => false,
        };
        if escapes {
            out.push('\\');
        }
        out.push(c);
        if c == '\n' {
            at_start = true;
            digits = 0;
        } else if !c.is_whitespace() {
            // 行首的数字串后面才可能跟着 `.`、`)`
            if at_start && c.is_ascii_digit() && digits < 9 {
                digits += 1;
            } else {
                at_start = false;
            }
        }
    }
    out
}

/// 链接地址里有空格、括号时用 `<…>` 包起来（CommonMark 允许的写法）。
fn escape_url(url: &str) -> String {
    if url.chars().any(|c| matches!(c, ' ' | '\t' | '(' | ')' | '<' | '>' | '\\')) {
        format!("<{}>", url.replace('<', "%3C").replace('>', "%3E"))
    } else {
        url.to_string()
    }
}

/// 一段的 spans 写成 Markdown：相邻、同样式的文字先合成一段，行内格式包在文字外面，
/// 贴边的空白留在标记外面（`** 粗体 **` 不生效）。
fn render(spans: &[Span]) -> String {
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        if let (Some(Span::Text { text: last, format: last_format }), Span::Text { text, format }) = (merged.last_mut(), span) {
            if *last_format == *format {
                last.push_str(text);
                continue;
            }
        }
        merged.push(span.clone());
    }
    let mut out = String::new();
    let mut at_start = true;
    for span in merged {
        match span {
            Span::Text { text, format } => {
                out.push_str(&styled(&escape(&text, at_start), format));
                at_start &= text.trim().is_empty();
            }
            Span::Raw(text) => {
                out.push_str(&text);
                at_start = text.ends_with('\n') || (at_start && text.trim().is_empty());
            }
        }
    }
    out
}

fn styled(text: &str, format: Format) -> String {
    let body = text.trim();
    if body.is_empty() || format == Format::default() {
        return text.to_string();
    }
    let start = text.len() - text.trim_start().len();
    let (mut open, mut close) = (String::new(), String::new());
    if format.code {
        // 代码里的反引号：用更长的反引号串包起来，两端贴着反引号时垫一个空格
        let ticks = "`".repeat(longest_ticks(body) + 1);
        let pad = if body.starts_with('`') || body.ends_with('`') { " " } else { "" };
        open = format!("{ticks}{pad}");
        close = format!("{pad}{ticks}");
    } else {
        if format.bold {
            open.push_str("**");
            close.insert_str(0, "**");
        }
        if format.italic {
            open.push('*');
            close.insert(0, '*');
        }
        if format.strike {
            open.push_str("~~");
            close.insert_str(0, "~~");
        }
    }
    if format.underline {
        open.push_str("<u>");
        close.insert_str(0, "</u>");
    }
    if format.sub {
        open.push_str("<sub>");
        close.insert_str(0, "</sub>");
    }
    if format.sup {
        open.push_str("<sup>");
        close.insert_str(0, "</sup>");
    }
    format!("{}{open}{body}{close}{}", &text[..start], &text[start + body.len()..])
}

/// 最长的一串连续反引号。
fn longest_ticks(text: &str) -> usize {
    let (mut longest, mut run) = (0, 0);
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(body: &str, extras: &[(&str, String)]) -> Result<Document, String> {
        let mut zip = crate::zip::Writer::new();
        zip.push(
            "word/document.xml",
            format!("<w:document xmlns:w=\"{W}\" xmlns:m=\"{M}\" xmlns:r=\"{R}\"><w:body>{body}</w:body></w:document>").into_bytes(),
            true,
        );
        for (name, xml) in extras {
            zip.push(name, xml.clone().into_bytes(), true);
        }
        import(&zip.finish(), &Options { base_dir: None, attachments_dir: "attachments" })
    }

    fn text(value: &str) -> String {
        format!("<w:r><w:t>{value}</w:t></w:r>")
    }

    fn paragraph(style: Option<&str>, props: &str, body: &str) -> String {
        let style = style.map(|style| format!("<w:pStyle w:val=\"{style}\"/>")).unwrap_or_default();
        format!("<w:p><w:pPr>{style}{props}</w:pPr>{body}</w:p>")
    }

    fn item(num: &str, level: usize, style: Option<&str>, body: &str) -> String {
        paragraph(style, &format!("<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{num}\"/></w:numPr>"), body)
    }

    fn styles() -> String {
        format!(
            "<w:styles xmlns:w=\"{W}\">\
             <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"Heading2\"><w:name w:val=\"heading 2\"/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"ListBullet\"><w:name w:val=\"List Bullet\"/><w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"1\"/></w:numPr></w:pPr></w:style>\
             <w:style w:type=\"paragraph\" w:styleId=\"TOC\"><w:name w:val=\"toc 1\"/></w:style>\
             <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:u w:val=\"single\"/></w:rPr></w:style>\
             </w:styles>"
        )
    }

    fn numbering() -> String {
        format!(
            "<w:numbering xmlns:w=\"{W}\">\
             <w:abstractNum w:abstractNumId=\"7\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/></w:lvl><w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/></w:lvl></w:abstractNum>\
             <w:abstractNum w:abstractNumId=\"8\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/></w:lvl></w:abstractNum>\
             <w:num w:numId=\"1\"><w:abstractNumId w:val=\"7\"/></w:num>\
             <w:num w:numId=\"2\"><w:abstractNumId w:val=\"8\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"3\"/></w:lvlOverride></w:num>\
             </w:numbering>"
        )
    }

    fn rels() -> String {
        format!("<Relationships xmlns=\"{REL}\"><Relationship Id=\"rId9\" Type=\"hyperlink\" Target=\"https://example.com/a?b=1\" TargetMode=\"External\"/></Relationships>")
    }

    #[test]
    fn word_structure_becomes_markdown() {
        let checked = "<w:r><w:sym w:font=\"Wingdings\" w:char=\"F0FE\"/><w:t> 已完成</w:t></w:r>";
        let unchecked = "<w:r><w:sym w:font=\"Wingdings\" w:char=\"F0A8\"/><w:t> 未完成</w:t></w:r>";
        let body = [
            paragraph(Some("Heading1"), "", &("<w:bookmarkStart w:id=\"1\" w:name=\"_Ref1\"/>".to_string() + &text("章节 甲") + "<w:bookmarkEnd w:id=\"1\"/>")),
            paragraph(Some("TOC"), "", &text("目录里的一行")),
            paragraph(None, "", &format!("{}<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText> REF _Ref1 \\h </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>{}<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>{}<w:hyperlink r:id=\"rId9\">{}</w:hyperlink>{}", text("看 "), text("章节 甲"), text(" 和 "), text("外链"), text("。"))),
            item("1", 0, None, checked),
            item("1", 0, None, unchecked),
            item("1", 1, Some("ListParagraph"), &text("子项 2")),
            paragraph(Some("ListParagraph"), "", &text("第二段")),
            item("2", 0, None, &text("三")),
            item("2", 0, None, &text("四")),
            paragraph(Some("ListBullet"), "", &text("样式带的圆点")),
            paragraph(None, "", &text("正文 1. 不是列表 *也不是强调* a_b [x] &lt;y&gt; #井号")),
        ]
        .join("");
        let doc = document(&body, &[("word/styles.xml", styles()), ("word/numbering.xml", numbering()), ("word/_rels/document.xml.rels", rels())]).unwrap();
        assert_eq!(
            doc.markdown,
            "# 章节 甲\n\
             \n\
             看 [章节 甲](#章节-甲) 和 [外链](https://example.com/a?b=1)。\n\
             \n\
             - [x] 已完成\n\
             - [ ] 未完成\n\
             \x20   - 子项 2\n\
             \x20       第二段\n\
             3. 三\n\
             4. 四\n\
             - 样式带的圆点\n\
             \n\
             正文 1. 不是列表 \\*也不是强调\\* a\\_b \\[x\\] \\<y> #井号"
        );
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    }

    #[test]
    fn tables_code_quotes_and_line_breaks() {
        let formats = "<w:r><w:rPr><w:b/></w:rPr><w:t>粗</w:t></w:r><w:r><w:rPr><w:b/><w:i/></w:rPr><w:t>粗斜</w:t></w:r>\
                       <w:r><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:t>2</w:t></w:r>\
                       <w:r><w:t>第一行</w:t><w:br/><w:t>第二行</w:t><w:br w:type=\"page\"/><w:t>换页不算</w:t><w:tab/><w:t>制表</w:t></w:r>";
        let table = format!(
            "<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"2\"/></w:tcPr><w:p>{}</w:p></w:tc><w:tc><w:p>{}</w:p></w:tc></w:tr>\
             <w:tr><w:tc><w:p>{}</w:p></w:tc><w:tc><w:p>{}</w:p><w:p>{}</w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>",
            text("跨两列"),
            text("B"),
            text("a|b"),
            text("c1"),
            text("c2")
        );
        let body = [
            paragraph(Some("Code"), "", &text("fn main() {")),
            paragraph(Some("Code"), "", "<w:r><w:t xml:space=\"preserve\">    println!(\"hi\");</w:t></w:r>"),
            paragraph(Some("Code"), "", &text("}")),
            paragraph(Some("Quote"), "", &text("引用的话")),
            paragraph(None, "", formats),
            table,
        ]
        .join("");
        let doc = document(&body, &[("word/styles.xml", styles())]).unwrap();
        assert_eq!(
            doc.markdown,
            "```\nfn main() {\n    println!(\"hi\");\n}\n```\n\n> 引用的话\n\n**粗*****粗斜***<sup>2</sup>第一行  \n第二行换页不算 制表\n\n| 跨两列 | 跨两列 | B |\n| --- | --- | --- |\n| a\\|b | c1<br>c2 |  |"
        );
        // 紧挨着的粗体、粗斜体各家解析器都认
        let mut html = String::new();
        pulldown_cmark::html::push_html(&mut html, pulldown_cmark::Parser::new_ext(&doc.markdown, pulldown_cmark::Options::ENABLE_TABLES));
        assert!(html.contains("<strong>粗</strong><em><strong>粗斜</strong></em><sup>2</sup>第一行<br />\n第二行换页不算 制表"), "{html}");
        assert!(html.contains("<table><thead><tr><th>跨两列</th><th>跨两列</th><th>B</th></tr></thead>") && html.contains("<tr><td>a|b</td><td>c1<br>c2</td><td></td></tr>"), "{html}");
    }

    #[test]
    fn code_blocks_keep_their_language_and_do_not_merge() {
        let hidden = "<w:p><w:pPr><w:pStyle w:val=\"Code\"/><w:spacing w:before=\"120\"/></w:pPr><w:r><w:rPr><w:vanish/></w:rPr><w:t>python</w:t></w:r><w:r><w:t>print(1)</w:t></w:r></w:p>";
        let body = [paragraph(Some("Code"), "", &text("plain block")), hidden.to_string(), paragraph(Some("Code"), "", &text("print(2)"))].join("");
        let doc = document(&body, &[("word/styles.xml", styles())]).unwrap();
        assert_eq!(doc.markdown, "```\nplain block\n```\n\n```python\nprint(1)\nprint(2)\n```");
    }

    #[test]
    fn footnotes_follow_the_text() {
        let body = paragraph(
            None,
            "",
            &format!("{}<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"2\"/></w:r>", text("正文")),
        );
        let footnotes = format!(
            "<w:footnotes xmlns:w=\"{W}\"><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>\
             <w:footnote w:id=\"2\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t> 脚注内容</w:t></w:r></w:p></w:footnote></w:footnotes>"
        );
        let doc = document(&body, &[("word/footnotes.xml", footnotes)]).unwrap();
        assert_eq!(doc.markdown, "正文[^2]\n\n[^2]: 脚注内容");
    }

    #[test]
    fn images_are_saved_as_attachments() {
        let mut png = Vec::new();
        ::image::DynamicImage::new_rgb8(3, 2).write_to(&mut std::io::Cursor::new(&mut png), ::image::ImageFormat::Png).unwrap();
        let drawing = "<w:r><w:drawing><wp:inline xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\"><wp:docPr descr=\"示意图\"/><a:blip xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" r:embed=\"rId5\"/></wp:inline></w:drawing></w:r>";
        let body = paragraph(None, "", &format!("{}{drawing}", text("图：")));
        let mut zip = crate::zip::Writer::new();
        zip.push("word/document.xml", format!("<w:document xmlns:w=\"{W}\" xmlns:r=\"{R}\"><w:body>{body}</w:body></w:document>").into_bytes(), true);
        zip.push("word/_rels/document.xml.rels", format!("<Relationships xmlns=\"{REL}\"><Relationship Id=\"rId5\" Target=\"media/image1.png\"/></Relationships>").into_bytes(), true);
        zip.push("word/media/image1.png", png, false);
        let bytes = zip.finish();

        let dir = std::env::temp_dir().join(format!("typemark-docx-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let doc = import(&bytes, &Options { base_dir: Some(&dir), attachments_dir: "attachments" }).unwrap();
        assert!(doc.markdown.starts_with("图：![示意图](attachments/"), "{}", doc.markdown);
        assert_eq!(std::fs::read_dir(dir.join("attachments")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);

        // 没有打开文档时图片没地方放：文字照常导入，给出提示
        let doc = import(&bytes, &Options { base_dir: None, attachments_dir: "attachments" }).unwrap();
        assert_eq!(doc.markdown, "图：");
        assert_eq!(doc.warnings, ["有 1 张图片没地方存放（没有打开文档，或者附件目录写不进去），正文里就没有这些图片"]);
    }

    #[test]
    fn a_document_exported_by_typemark_reads_back() {
        let source = "# 标题一\n\n正文有 **粗体**、*斜体* 和 `代码`。\n\n1. 第一项\n2. 第二项\n\n- 圆点甲\n- 圆点乙\n\n| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |\n\n行内公式 $a^2+b^2=c^2$，独立公式：\n\n$$\n\\frac{1}{2}\n$$\n\n> 引用的话\n\n```rust\nfn main() {}\n```\n\n正文有一个脚注[^1]。\n\n[^1]: 脚注内容\n";
        let exported = crate::export::docx(
            source,
            &crate::export::Options { base_dir: None, attachments: &[], title: "测试", dark: false, out_dir: None, body_font: "" },
        )
        .unwrap();
        let doc = import(&exported, &Options { base_dir: None, attachments_dir: "attachments" }).unwrap();
        let markdown = &doc.markdown;
        for expected in [
            "# 标题一",
            "**粗体**",
            "*斜体*",
            "`代码`",
            "1. 第一项\n2. 第二项",
            "- 圆点甲\n- 圆点乙",
            "| 列 A | 列 B |\n| --- | --- |\n| 1 | 2 |",
            "\\frac{1}{2}",
            "> 引用的话",
            "```rust\nfn main() {}\n```",
            "脚注内容",
            "[^1]",
        ] {
            assert!(markdown.contains(expected), "缺 {expected:?}：\n{markdown}");
        }
    }

    #[test]
    fn files_that_are_not_word_are_refused() {
        let opts = Options { base_dir: None, attachments_dir: "attachments" };
        let err = import(b"not a zip", &opts).unwrap_err();
        assert!(err.contains("不是有效的 Word 文档"), "{err}");
        let mut zip = crate::zip::Writer::new();
        zip.push("hello.txt", b"hi".to_vec(), true);
        let err = import(&zip.finish(), &opts).unwrap_err();
        assert!(err.contains("不是 Word 文档"), "{err}");
    }
}
