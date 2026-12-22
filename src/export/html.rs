//! HTML 导出：单个自包含的文件，内置一份样式（跟随导出时的主题），公式内嵌 MathML（浏览器原生显示），
//! 代码块带语法高亮，图片保持相对路径（本地图片改写成相对导出位置）。

use std::fmt::Write as _;

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Parser, Tag, TagEnd};

use super::{Options, escape_html, relative_path, resolve_image};
use crate::highlight::Kind;
use crate::theme::{ThemeName, code_colors};

pub(crate) fn render(source: &str, opts: &Options) -> String {
    let mut out = String::new();
    out.push_str("<!DOCTYPE html>\n<html lang=\"");
    out.push_str(if chinese_document(source) { "zh-CN" } else { "en" });
    out.push_str("\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"generator\" content=\"typemark\">\n<title>");
    escape_html(opts.title, &mut out);
    out.push_str("</title>\n<style>\n");
    css(opts.dark, &mut out);
    out.push_str("</style>\n</head>\n<body>\n<article class=\"typemark\">\n");
    body(source, opts, &mut out);
    out.push_str("</article>\n</body>\n</html>\n");
    out
}

/// 开头的文字以汉字为主就当中文文档，决定页面的语言标记（浏览器按它选字体）。
fn chinese_document(source: &str) -> bool {
    let (mut han, mut other) = (0usize, 0usize);
    for c in source.chars().take(4000).filter(|c| c.is_alphabetic()) {
        if ('\u{4E00}'..='\u{9FFF}').contains(&c) { han += 1 } else { other += 1 }
    }
    han * 4 >= other
}

fn css(dark: bool, out: &mut String) {
    let theme = if dark { ThemeName::Dark } else { ThemeName::Light };
    let (bg, fg, muted, border, code_bg, code_fg, inline_bg, link) = if dark {
        ("#0D1117", "#E6EDF3", "#8B949E", "#30363D", "#161B22", "#E6EDF3", "#2D333B", "#58A6FF")
    } else {
        ("#FFFFFF", "#1F2328", "#656D76", "#D8DEE4", "#F6F8FA", "#383A42", "#EFF1F3", "#0969DA")
    };
    let [k, s, c, n] = code_colors(theme).map(|value| format!("#{value:06X}"));
    let _ = &mut out.push_str(&format!(
        ":root {{ color-scheme: {}; --bg: {bg}; --fg: {fg}; --muted: {muted}; --border: {border}; --code-bg: {code_bg}; \
         --code-fg: {code_fg}; --inline-code-bg: {inline_bg}; --link: {link}; --k: {k}; --s: {s}; --c: {c}; --n: {n}; }}\n",
        if dark { "dark" } else { "light" }
    ));
    out.push_str(
        "* { box-sizing: border-box; }\n\
         html { -webkit-text-size-adjust: 100%; }\n\
         body { margin: 0; background: var(--bg); color: var(--fg); font: 16px/1.75 system-ui, -apple-system, \"Segoe UI\", \"Noto Sans\", \"Noto Sans CJK SC\", \"PingFang SC\", \"Microsoft YaHei\", sans-serif; }\n\
         article.typemark { max-width: 860px; margin: 0 auto; padding: 32px 20px 80px; }\n\
         h1, h2, h3, h4, h5, h6 { line-height: 1.3; margin: 1.6em 0 .6em; font-weight: 600; }\n\
         h1 { font-size: 2em; margin-top: .4em; padding-bottom: .3em; border-bottom: 1px solid var(--border); }\n\
         h2 { font-size: 1.5em; padding-bottom: .25em; border-bottom: 1px solid var(--border); }\n\
         h3 { font-size: 1.25em; } h4 { font-size: 1.05em; } h5, h6 { font-size: 1em; }\n\
         p { margin: 0 0 1em; }\n\
         a { color: var(--link); text-decoration: none; } a:hover { text-decoration: underline; }\n\
         ul, ol { margin: 0 0 1em; padding-left: 1.8em; } li + li { margin-top: .2em; } li > ul, li > ol { margin: .2em 0; }\n\
         li:has(> input[type=\"checkbox\"]) { list-style: none; margin-left: -1.4em; } li input[type=\"checkbox\"] { margin-right: .5em; vertical-align: -.1em; }\n\
         blockquote { margin: 0 0 1em; padding: 0 1em; color: var(--muted); border-left: .25em solid var(--border); }\n\
         code { font-family: ui-monospace, \"JetBrains Mono\", \"Fira Code\", Menlo, Consolas, \"DejaVu Sans Mono\", monospace; font-size: .88em; background: var(--inline-code-bg); padding: .15em .35em; border-radius: 4px; }\n\
         pre { margin: 0 0 1em; padding: 14px 16px; overflow: auto; background: var(--code-bg); color: var(--code-fg); border: 1px solid var(--border); border-radius: 8px; line-height: 1.55; font-size: .88em; }\n\
         pre code { background: none; padding: 0; font-size: 1em; border-radius: 0; }\n\
         .k { color: var(--k); } .s { color: var(--s); } .c { color: var(--c); font-style: italic; } .n { color: var(--n); }\n\
         .math-source { color: var(--muted); } pre.math-source { white-space: pre-wrap; }\n\
         img { max-width: 100%; height: auto; }\n\
         .table-wrap { overflow-x: auto; margin: 0 0 1em; }\n\
         table { border-collapse: collapse; max-width: 100%; font-size: .95em; }\n\
         th, td { border: 1px solid var(--border); padding: 6px 13px; } th { background: var(--code-bg); font-weight: 600; }\n\
         hr { border: 0; border-top: 2px solid var(--border); margin: 2em 0; }\n\
         .footnotes { margin-top: 2.5em; padding-top: 1em; border-top: 1px solid var(--border); font-size: .9em; color: var(--muted); }\n\
         .footnotes ol { padding-left: 1.4em; } .footnotes p { margin: 0; } .footnote-ref a { text-decoration: none; }\n\
         math { font-size: 1.05em; }\n\
         math[display=\"block\"] { display: block; margin: 1em 0; overflow-x: auto; overflow-y: hidden; }\n\
         pre.frontmatter { font-size: .85em; color: var(--muted); }\n\
         @media print {\n\
         :root { color-scheme: light; --bg: #FFFFFF; --fg: #000000; --muted: #57606A; --border: #D0D7DE; --code-bg: #F6F8FA; --code-fg: #383A42; --inline-code-bg: #EFF1F3; --link: #0969DA; }\n\
         body { font-size: 12pt; } article.typemark { max-width: none; padding: 0; }\n\
         pre { white-space: pre-wrap; word-break: break-word; } a { color: inherit; }\n\
         }\n",
    );
}

/// 正在收集中的图片：替代文字在后续的文字事件里。
struct PendingImage {
    dest_url: String,
    title: String,
    alt: String,
}

struct Writer<'a> {
    opts: &'a Options<'a>,
    out: String,
    image: Option<PendingImage>,
    /// 代码块：语言、代码。结束事件到来时整体着色。
    code: Option<(String, String)>,
    /// 正在写的脚注定义：标签、内容。
    note: Option<(String, String)>,
    notes: Vec<(String, String)>,
    /// 脚注标签按第一次被引用的顺序。
    numbers: Vec<String>,
    aligns: Vec<Alignment>,
    column: usize,
    in_head: bool,
    had_head: bool,
    /// 当前行有没有写出 `<tr>`：表头行没有自己的行事件，遇到第一个单元格时补。
    row_open: bool,
    body_open: bool,
    /// 各标题的页内锚点，按出现顺序（页内链接 `#xxx` 靠它跳转）。
    anchors: Vec<String>,
    headings: usize,
}

impl Writer<'_> {
    /// 写到正文；正在收集脚注定义时写到脚注里。
    fn write(&mut self, text: &str) {
        match self.note.as_mut() {
            Some((_, buffer)) => buffer.push_str(text),
            None => self.out.push_str(text),
        }
    }

    fn escaped(&mut self, text: &str) {
        match self.note.as_mut() {
            Some((_, buffer)) => escape_html(text, buffer),
            None => escape_html(text, &mut self.out),
        }
    }

    /// 表头之后的第一个行：先打开 `tbody`。
    fn open_row(&mut self) {
        if self.row_open {
            return;
        }
        if self.had_head && !self.in_head && !self.body_open {
            self.body_open = true;
            self.write("<tbody>\n");
        }
        self.row_open = true;
        self.write("<tr>\n");
    }

    /// 脚注编号按第一次被引用的顺序。
    fn note_number(&mut self, label: &str) -> usize {
        if let Some(at) = self.numbers.iter().position(|known| known == label) {
            return at + 1;
        }
        self.numbers.push(label.to_string());
        self.numbers.len()
    }

    fn math(&mut self, latex: &str, display: bool) {
        match crate::math::mathml(latex, display) {
            Some(mathml) => self.write(&with_source(&mathml, latex)),
            None => {
                self.write(if display { "<pre class=\"math-source\">" } else { "<code class=\"math-source\">" });
                self.escaped(latex);
                self.write(if display { "</pre>\n" } else { "</code>" });
            }
        }
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        let mut out = String::from("<pre><code");
        if !lang.is_empty() {
            out.push_str(" class=\"language-");
            escape_html(lang, &mut out);
            out.push('"');
        }
        out.push('>');
        let text = code.strip_suffix('\n').unwrap_or(code);
        match crate::highlight::detect(lang) {
            Some(lang) => {
                let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
                for (line, spans) in lines.iter().zip(crate::highlight::highlight(lang, &lines)) {
                    let mut at = 0;
                    for (range, kind) in spans {
                        escape_html(&line[at..range.start], &mut out);
                        let class = match kind {
                            Kind::Keyword => "k",
                            Kind::String => "s",
                            Kind::Comment => "c",
                            Kind::Number => "n",
                        };
                        out.push_str("<span class=\"");
                        out.push_str(class);
                        out.push_str("\">");
                        escape_html(&line[range.start..range.end], &mut out);
                        out.push_str("</span>");
                        at = range.end;
                    }
                    escape_html(&line[at..], &mut out);
                    out.push('\n');
                }
                if !code.ends_with('\n') {
                    out.pop();
                }
            }
            None => escape_html(code, &mut out),
        }
        out.push_str("</code></pre>\n");
        self.write(&out);
    }
}

fn body(source: &str, opts: &Options, out: &mut String) {
    let mut writer = Writer {
        opts,
        out: String::new(),
        image: None,
        code: None,
        note: None,
        notes: Vec::new(),
        numbers: Vec::new(),
        aligns: Vec::new(),
        column: 0,
        in_head: false,
        had_head: false,
        row_open: false,
        body_open: false,
        anchors: super::heading_anchors(source),
        headings: 0,
    };
    for (event, span) in Parser::new_ext(source, crate::markdown::parser_options()).into_offset_iter() {
        // 与屏幕同一套货币守卫：闭合 `$` 之后紧跟数字的“公式”按文字输出（`$5-$10` 是价格区间）
        if let Event::InlineMath(text) = &event
            && crate::markdown::currency_math_at(source, span.end)
        {
            writer.escaped(source.get(span.clone()).unwrap_or(text));
            continue;
        }
        match event {
            Event::Start(tag) => start(&mut writer, tag),
            Event::End(end) => end_tag(&mut writer, end),
            Event::Text(text) => {
                if let Some((_, code)) = writer.code.as_mut() {
                    code.push_str(&text);
                } else if let Some(image) = writer.image.as_mut() {
                    image.alt.push_str(&text);
                } else {
                    writer.escaped(&text);
                }
            }
            Event::Code(text) => {
                if let Some((_, code)) = writer.code.as_mut() {
                    code.push_str(&text);
                } else if let Some(image) = writer.image.as_mut() {
                    image.alt.push_str(&text);
                } else {
                    writer.write("<code>");
                    writer.escaped(&text);
                    writer.write("</code>");
                }
            }
            Event::InlineMath(text) => writer.math(&text, false),
            Event::DisplayMath(text) => writer.math(&text, true),
            Event::Html(text) | Event::InlineHtml(text) => writer.write(&text),
            Event::FootnoteReference(label) => {
                let n = writer.note_number(&label);
                writer.write(&format!(
                    "<sup class=\"footnote-ref\"><a href=\"#fn-{n}\" id=\"fnref-{n}\" role=\"doc-noteref\">{n}</a></sup>"
                ));
            }
            Event::SoftBreak | Event::HardBreak => match &mut writer.image {
                Some(image) => image.alt.push(' '),
                None => writer.write(if matches!(event, Event::HardBreak) { "<br>\n" } else { "\n" }),
            },
            Event::Rule => writer.write("<hr>\n"),
            Event::TaskListMarker(done) => writer.write(if done {
                "<input type=\"checkbox\" disabled checked> "
            } else {
                "<input type=\"checkbox\" disabled> "
            }),
        }
    }
    if !writer.notes.is_empty() {
        writer.out.push_str("<section class=\"footnotes\"><ol>\n");
        for (label, note) in &writer.notes {
            let n = writer.numbers.iter().position(|known| known == label).map_or(0, |at| at + 1);
            let _ = write!(writer.out, "<li id=\"fn-{n}\">{note}");
            if n > 0 {
                let _ = write!(writer.out, " <a href=\"#fnref-{n}\" class=\"footnote-backref\">\u{21A9}</a>");
            }
            writer.out.push_str("</li>\n");
        }
        writer.out.push_str("</ol></section>\n");
    }
    out.push_str(&writer.out);
}

fn start(writer: &mut Writer, tag: Tag) {
    match tag {
        Tag::Paragraph => writer.write("<p>"),
        Tag::Heading { level, .. } => {
            writer.write(&format!("<h{}", level as u8));
            if let Some(id) = writer.anchors.get(writer.headings).cloned() {
                writer.headings += 1;
                writer.write(" id=\"");
                writer.escaped(&id);
                writer.write("\"");
            }
            writer.write(">");
        }
        Tag::BlockQuote(_) => writer.write("<blockquote>\n"),
        Tag::CodeBlock(kind) => {
            let lang = match kind {
                CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or("").to_string(),
                CodeBlockKind::Indented => String::new(),
            };
            writer.code = Some((lang, String::new()));
        }
        Tag::List(None) => writer.write("<ul>\n"),
        Tag::List(Some(1)) => writer.write("<ol>\n"),
        Tag::List(Some(start)) => writer.write(&format!("<ol start=\"{start}\">\n")),
        Tag::Item => writer.write("<li>"),
        Tag::FootnoteDefinition(label) => writer.note = Some((label.to_string(), String::new())),
        Tag::Table(aligns) => {
            writer.aligns = aligns;
            writer.write("<div class=\"table-wrap\"><table>\n");
        }
        Tag::TableHead => {
            writer.in_head = true;
            writer.had_head = true;
            writer.write("<thead>\n");
        }
        Tag::TableRow => {
            writer.column = 0;
            writer.open_row();
        }
        Tag::TableCell => {
            writer.open_row();
            let align = writer.aligns.get(writer.column).copied().unwrap_or(Alignment::None);
            let style = match align {
                Alignment::None => "",
                Alignment::Left => " style=\"text-align: left\"",
                Alignment::Center => " style=\"text-align: center\"",
                Alignment::Right => " style=\"text-align: right\"",
            };
            writer.write(if writer.in_head { "<th" } else { "<td" });
            writer.write(style);
            writer.write(">");
        }
        Tag::Emphasis => writer.write("<em>"),
        Tag::Strong => writer.write("<strong>"),
        Tag::Strikethrough => writer.write("<del>"),
        Tag::Link { dest_url, title, .. } => {
            writer.write("<a href=\"");
            writer.escaped(&dest_url);
            writer.write("\"");
            if !title.is_empty() {
                writer.write(" title=\"");
                writer.escaped(&title);
                writer.write("\"");
            }
            writer.write(">");
        }
        Tag::Image { dest_url, title, .. } => {
            writer.image = Some(PendingImage {
                dest_url: dest_url.to_string(),
                title: title.to_string(),
                alt: String::new(),
            });
        }
        Tag::MetadataBlock(_) => writer.write("<pre class=\"frontmatter\">"),
        Tag::Superscript => writer.write("<sup>"),
        Tag::Subscript => writer.write("<sub>"),
        Tag::HtmlBlock | Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {}
    }
}

fn end_tag(writer: &mut Writer, end: TagEnd) {
    use TagEnd::*;
    match end {
        Paragraph => writer.write("</p>\n"),
        Heading(level) => writer.write(&format!("</h{}>\n", level as u8)),
        BlockQuote(_) => writer.write("</blockquote>\n"),
        CodeBlock => {
            if let Some((lang, code)) = writer.code.take() {
                writer.code_block(&lang, &code);
            }
        }
        List(ordered) => writer.write(if ordered { "</ol>\n" } else { "</ul>\n" }),
        Item => writer.write("</li>\n"),
        FootnoteDefinition => {
            if let Some(note) = writer.note.take() {
                writer.notes.push(note);
            }
        }
        Table => {
            if writer.row_open {
                writer.row_open = false;
                writer.write("</tr>\n");
            }
            if writer.body_open {
                writer.write("</tbody>\n");
            }
            writer.write("</table></div>\n");
        }
        TableHead => {
            writer.in_head = false;
            if writer.row_open {
                writer.row_open = false;
                writer.write("</tr>\n");
            }
            writer.write("</thead>\n");
        }
        TableRow => {
            writer.row_open = false;
            writer.write("</tr>\n");
        }
        TableCell => {
            writer.column += 1;
            writer.write(if writer.in_head { "</th>" } else { "</td>" });
        }
        Emphasis => writer.write("</em>"),
        Strong => writer.write("</strong>"),
        Strikethrough => writer.write("</del>"),
        Link => writer.write("</a>"),
        Image => {
            if let Some(image) = writer.image.take() {
                let src = match resolve_image(&image.dest_url, writer.opts) {
                    super::Image::Local(path) => {
                        writer.opts.out_dir.and_then(|out| relative_path(out, &path)).unwrap_or(image.dest_url)
                    }
                    _ => image.dest_url,
                };
                let mut tag = String::from("<img src=\"");
                escape_html(&src, &mut tag);
                tag.push_str("\" alt=\"");
                escape_html(image.alt.trim(), &mut tag);
                tag.push('"');
                if !image.title.is_empty() {
                    tag.push_str(" title=\"");
                    escape_html(&image.title, &mut tag);
                    tag.push('"');
                }
                tag.push('>');
                writer.write(&tag);
            }
        }
        MetadataBlock(_) => writer.write("</pre>\n"),
        Superscript => writer.write("</sup>"),
        Subscript => writer.write("</sub>"),
        HtmlBlock | DefinitionList | DefinitionListTitle | DefinitionListDefinition => {}
    }
}

/// MathML 里带上 LaTeX 原文（`<annotation encoding="application/x-tex">`）：导入 HTML、别的工具处理时能取回原文。
fn with_source(mathml: &str, latex: &str) -> String {
    let (Some(open), Some(close)) = (mathml.find('>'), mathml.rfind("</math>")) else { return mathml.to_string() };
    let mut source = String::with_capacity(latex.len());
    crate::export::escape_html(latex, &mut source);
    format!("{}<semantics>{}<annotation encoding=\"application/x-tex\">{source}</annotation></semantics></math>", &mathml[..=open], &mathml[open + 1..close])
}

#[cfg(test)]
mod tests {
    use std::path::Path;


    use super::*;

    fn opts() -> Options<'static> {
        Options { base_dir: None, attachments: &[], title: "标题 <b>", dark: false, out_dir: None, body_font: "" }
    }

    #[test]
    fn renders_the_common_elements() {
        let html = render(
            "# 标题\n\n段落里有 **粗体**、*斜体*、~~删除线~~、`代码` 和 [链接](https://a.b \"T\")。\n\n> 引用\n\n- 项一\n- 项二\n\n3. 三\n4. 四\n\n| 左 | 中 |\n|:--|:-:|\n| a | b |\n\n```rust\nfn main() {}\n```\n\n---\n",
            &opts(),
        );
        assert!(html.starts_with("<!DOCTYPE html>\n<html lang=\"zh-CN\">"), "{html}");
        assert!(html.contains("<title>标题 &lt;b&gt;</title>"));
        assert!(html.contains("<h1 id=\"标题\">标题</h1>"), "{html}");
        assert!(html.contains("<strong>粗体</strong>、<em>斜体</em>、<del>删除线</del>、<code>代码</code>"), "{html}");
        assert!(html.contains("<thead>\n<tr>\n<th style=\"text-align: left\">左</th><th style=\"text-align: center\">中</th></tr>\n</thead>\n<tbody>\n<tr>\n<td style=\"text-align: left\">a</td><td style=\"text-align: center\">b</td></tr>\n</tbody>\n</table>"), "{html}");
        assert!(html.contains("<a href=\"https://a.b\" title=\"T\">链接</a>"));
        assert!(html.contains("<blockquote>"));
        assert!(html.contains("<ul>\n<li>项一</li>"));
        assert!(html.contains("<ol start=\"3\">"));
        assert!(html.contains("<th style=\"text-align: left\">左</th><th style=\"text-align: center\">中</th>"), "{html}");
        assert!(html.contains("<td style=\"text-align: center\">b</td>"));
        assert!(html.contains("<pre><code class=\"language-rust\"><span class=\"k\">fn</span> main"), "{html}");
        assert!(html.contains("<hr>"));
        assert!(html.ends_with("</article>\n</body>\n</html>\n"));
    }

    #[test]
    fn math_becomes_mathml_or_the_source() {
        let html = render("行内 $x^2$ 与 $\\frac{a}{b}$，坏的 $\\unknowncmd{x}$。\n\n$$\\sum_{i=1}^{n} i$$\n\n$a < b$\n", &opts());
        assert!(html.contains("display=\"inline\""), "{html}");
        assert!(html.contains("<msup>"));
        assert!(html.contains("<mfrac>"));
        assert!(html.contains("<code class=\"math-source\">\\unknowncmd{x}</code>"));
        assert!(html.contains("display=\"block\""));
        // 带着 LaTeX 原文
        assert!(html.contains("<annotation encoding=\"application/x-tex\">\\frac{a}{b}</annotation>"), "{html}");
        assert!(html.contains("<annotation encoding=\"application/x-tex\">a &lt; b</annotation>"), "{html}");
    }

    #[test]
    fn footnotes_tasks_and_images() {
        let html = render(
            "正文[^1]。\n\n[^1]: 脚注内容。\n\n- [x] 做完\n- [ ] 没做\n\n![图](attachments/a.png \"题注\")\n",
            &opts(),
        );
        assert!(html.contains("<sup class=\"footnote-ref\"><a href=\"#fn-1\" id=\"fnref-1\""), "{html}");
        assert!(html.contains("<li id=\"fn-1\">"), "{html}");
        assert!(html.contains("<input type=\"checkbox\" disabled checked> "));
        assert!(html.contains("<img src=\"attachments/a.png\" alt=\"图\" title=\"题注\">"), "{html}");
    }

    #[test]
    fn local_images_are_rebased_onto_the_export_folder() {
        let dir = std::env::temp_dir().join(format!("typemark-html-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("attachments")).unwrap();
        std::fs::write(dir.join("attachments/a.png"), [0u8; 8]).unwrap();
        let atts = [String::from("attachments")];
        let options = Options {
            base_dir: Some(dir.as_path()),
            attachments: &atts,
            title: "",
            dark: true,
            out_dir: Some(dir.as_path()),
            body_font: "",
        };
        let html = render("![x](attachments/a.png)", &options);
        assert!(html.contains("src=\"attachments/a.png\""), "{html}");
        assert!(html.contains("color-scheme: dark"));
        let outside = Options { out_dir: Some(Path::new("/")), ..options };
        let html = render("![x](attachments/a.png)", &outside);
        assert!(html.contains(&format!("src=\"tmp/{}/attachments/a.png\"", dir.file_name().unwrap().to_str().unwrap())), "{html}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
