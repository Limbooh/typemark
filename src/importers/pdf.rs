//! PDF → Markdown，只取文字。按版面来取：pdf-extract 给出每个字的位置和字号，这里先把字归成行，
//! 再按行距、缩进、行尾留白把行拼成段落，字号明显大的行当成标题。图片、表格、分栏都带不过来。

use std::collections::HashMap;
use std::fmt::Write as _;

use pdf_extract::{MediaBox, OutputDev, OutputError, Transform};

use super::{Document, finish};
use crate::tr;

/// 标题最多这么长（字符数）；再长的大字行当成正文。
const HEADING_MAX: usize = 120;

pub(crate) fn import(bytes: &[u8]) -> Result<Document, String> {
    let mut doc = pdf_extract::Document::load_mem(bytes).map_err(|err| tr!("PDF 读取失败：{}", err))?;
    let mut layout = Layout::new();
    let rendered = match doc.is_encrypted() {
        true => pdf_extract::output_doc_encrypted(&mut doc, &mut layout, ""),
        false => pdf_extract::output_doc(&doc, &mut layout),
    };
    rendered.map_err(|err| tr!("PDF 读取失败：{}", err))?;
    finish(layout.markdown(), vec![tr!("PDF 导入只能取到文字：版式、图片、表格都没有带过来").into()], "PDF")
}

/// 一串写在同一个位置上的字：生成器一次给一串，逐字的位置靠字宽往前推。
struct Run {
    text: String,
    x: f64,
    y: f64,
    size: f64,
    /// 字体给了宽度时是这一串的总宽度；没给是 NaN。
    advance: f64,
}

/// 版面上的一行字。
struct Line {
    text: String,
    /// 行首的横坐标、基线的纵坐标（从页面顶端量起）。
    x: f64,
    y: f64,
    /// 行尾的横坐标。
    end: f64,
    /// 这一行里最大的字号。
    size: f64,
}

#[derive(Default)]
struct Page {
    /// 收到的串，`lines` 是它们归出来的行。
    runs: Vec<Run>,
    lines: Vec<Line>,
}

/// 收字的东西：按位置把字归成串，一页一存。
struct Layout {
    pages: Vec<Page>,
    page: Page,
    run: Option<Run>,
    /// PDF 的纵坐标向上为正，翻成向下。
    flip: Transform,
}

#[derive(Default)]
struct State<'a> {
    started: bool,
    /// 上一行写出去的是不是列表项。
    after_item: bool,
    /// 正在拼的标题。
    heading: Option<(u8, String)>,
    /// 上一行、它所在页的左右边界、它的页码。
    previous: Option<(&'a Line, Option<(f64, f64)>, usize)>,
}

impl Layout {
    fn new() -> Self {
        Layout { pages: Vec::new(), page: Page::default(), run: None, flip: Transform::identity() }
    }

    fn close_run(&mut self) {
        if let Some(run) = self.run.take() {
            self.page.runs.push(run);
        }
    }

    fn markdown(&mut self) -> String {
        for page in &mut self.pages {
            if !page.runs.is_empty() {
                page.lines = assemble(&mut page.runs);
            }
        }
        let mut pages: Vec<Vec<&Line>> = self.pages.iter().map(|page| clean(&page.lines)).collect();
        let running = running_lines(&pages);
        for lines in &mut pages {
            lines.retain(|line| !running.contains(&line.text));
        }
        let body = body_size(&pages);
        let pitch = typical_pitch(&pages);
        let mut out = String::new();
        let mut state = State::default();
        for (index, lines) in pages.iter().enumerate() {
            let edges = edges(lines, body);
            for line in lines {
                let new = state.previous.is_none_or(|(above, edges, page)| starts_paragraph(above, line, pitch, edges, page == index));
                let fresh = new || state.after_item || state.heading.is_some();
                match heading_level(line, body).map(|level| (level, escape(&line.text))) {
                    Some((level, text)) => match &mut state.heading {
                        // 折成几行的一个标题
                        Some((open, buffer)) if !new && *open == level => {
                            buffer.push(' ');
                            buffer.push_str(&text);
                        }
                        _ => {
                            flush_heading(&mut out, &mut state);
                            state.heading = Some((level, text));
                        }
                    },
                    None => match list_item(&line.text) {
                        Some(item) => {
                            flush_heading(&mut out, &mut state);
                            out.push_str(match (state.started, state.after_item) {
                                (false, _) => "",
                                (true, true) => "\n",
                                (true, false) => "\n\n",
                            });
                            out.push_str(&item);
                            state.started = true;
                            state.after_item = true;
                        }
                        None => {
                            flush_heading(&mut out, &mut state);
                            if fresh {
                                if state.started {
                                    out.push_str("\n\n");
                                }
                                out.push_str(&escape(&line.text));
                            } else {
                                join(&mut out, &escape(&line.text));
                            }
                            state.started = true;
                            state.after_item = false;
                        }
                    },
                }
                state.previous = Some((line, edges, index));
            }
        }
        flush_heading(&mut out, &mut state);
        out
    }
}

/// 把攒下的标题写出去；返回有没有写。
fn flush_heading(out: &mut String, state: &mut State) -> bool {
    let Some((level, text)) = state.heading.take() else { return false };
    if state.started {
        out.push_str("\n\n");
    }
    let _ = write!(out, "{} {text}", "#".repeat(usize::from(level)));
    state.started = true;
    true
}

impl OutputDev for Layout {
    fn begin_page(&mut self, _page_num: u32, media_box: &MediaBox, _: Option<(f64, f64, f64, f64)>) -> Result<(), OutputError> {
        self.close_run();
        self.page = Page::default();
        self.flip = Transform::row_major(1., 0., 0., -1., 0., media_box.ury - media_box.lly);
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        self.close_run();
        self.pages.push(std::mem::take(&mut self.page));
        Ok(())
    }

    fn output_character(&mut self, trm: &Transform, width: f64, _spacing: f64, font_size: f64, text: &str) -> Result<(), OutputError> {
        let position = trm.post_transform(&self.flip);
        // 变换之后的字号（斜着、缩放过的字取等效的边长）
        let size = ((trm.m11 + trm.m21) * (trm.m12 + trm.m22)).abs().sqrt() * font_size;
        let (x, y) = (position.m31, position.m32);
        let joined = match self.run.as_mut() {
            // 同一个起点：同一串里的字
            Some(run) if (x - run.x).abs() <= size * 0.02 && (y - run.y).abs() <= size * 0.02 && (run.size - size).abs() <= size * 0.02 => {
                run.advance = if width > 0.0 && !run.advance.is_nan() { run.advance + width * size } else { f64::NAN };
                run.text.push_str(text);
                true
            }
            _ => false,
        };
        if !joined {
            self.close_run();
            self.run = Some(Run { text: text.to_string(), x, y, size, advance: if width > 0.0 { width * size } else { f64::NAN } });
        }
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

/// 字宽（字号算 1）：字体没给宽度时按字符估。中文、全角是 1，西文按字母的大致宽度。
fn em_width(c: char) -> f64 {
    if is_cjk(c) || c == '\u{3000}' {
        return 1.0;
    }
    match c {
        ' ' | 'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ';' | ':' | '!' | '|' | '\'' | '"' | '`' => 0.28,
        'm' | 'w' | 'M' | 'W' | '@' => 0.83,
        'A'..='Z' => 0.68,
        '(' | ')' | '[' | ']' | '{' | '}' | '/' | '\\' => 0.34,
        _ => 0.52,
    }
}

/// 一页里先后写出的几串归成版面上的行（上下标跟着正文走），再从上到下排好。
fn assemble(runs: &mut Vec<Run>) -> Vec<Line> {
    let mut rows: Vec<Vec<Run>> = Vec::new();
    for run in runs.drain(..) {
        let size = run.size;
        match rows.iter_mut().find(|row| (run.y - row[0].y).abs() < row.iter().fold(size, |size, run| size.max(run.size)) * 0.6) {
            Some(row) => row.push(run),
            None => rows.push(vec![run]),
        }
    }
    rows.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
    let mut lines: Vec<Line> = rows.into_iter().map(spell_out).collect();
    lines.retain(|line| !line.text.is_empty());
    lines
}

/// 一行上的几串接成文字：两串之间空出来的宽度够半个字才补空格，两头已经有空格的不补。
fn spell_out(runs: Vec<Run>) -> Line {
    let unit = fixed_unit(&runs);
    let width = |run: &Run| {
        if run.advance.is_nan() {
            let ems = match unit {
                Some(unit) => unit * run.text.chars().count() as f64,
                None => run.text.chars().map(em_width).sum(),
            };
            ems * run.size
        } else {
            run.advance
        }
    };
    let mut text = String::new();
    let mut end = runs[0].x;
    for (index, run) in runs.iter().enumerate() {
        let step = unit.unwrap_or(0.5);
        if index > 0 && (run.x - end) / run.size > step * 0.5 && !text.ends_with(' ') && !run.text.starts_with(' ') {
            let _ = write!(text, "{}", " ".repeat(((run.x - end) / run.size / step).round().clamp(1.0, 8.0) as usize));
        }
        text.push_str(&run.text);
        end = run.x + width(run);
    }
    Line { text: text.trim().to_string(), x: runs[0].x, y: runs[0].y, end, size: runs.iter().map(|run| run.size).fold(0.0, f64::max) }
}

/// 这一行是不是等宽的（代码、全是中文的行）：前一串的起点到后一串的起点的距离 ÷ 前一串的字数，
/// 大半都落在同一个值上就是，这个值就是字宽。
fn fixed_unit(runs: &[Run]) -> Option<f64> {
    let mut counts: HashMap<u64, usize> = HashMap::new();
    let mut total = 0;
    for pair in runs.windows(2) {
        let chars = pair[0].text.chars().count();
        if chars == 0 || !pair[0].advance.is_nan() {
            continue;
        }
        let unit = (pair[1].x - pair[0].x) / chars as f64 / pair[0].size;
        *counts.entry((unit * 100.0).round().clamp(0.0, 400.0) as u64).or_default() += 1;
        total += 1;
    }
    let (bucket, count) = counts.into_iter().max_by_key(|(_, count)| *count)?;
    (count >= 2 && count * 10 >= total * 6 && (20..=200).contains(&bucket)).then(|| bucket as f64 / 100.0)
}

/// 页眉页脚里光是一个页码的行不要。
fn clean(lines: &[Line]) -> Vec<&Line> {
    let mut lines: Vec<&Line> = lines.iter().collect();
    while lines.first().is_some_and(|line| is_page_number(&line.text)) {
        lines.remove(0);
    }
    while lines.last().is_some_and(|line| is_page_number(&line.text)) {
        lines.pop();
    }
    lines
}

/// 至少两页的页首（或页尾）都出现的同一行短字：页眉、页脚。
fn running_lines(pages: &[Vec<&Line>]) -> Vec<String> {
    let mut seen: HashMap<String, (usize, usize)> = HashMap::new();
    let short = |line: &Line| (line.text.chars().count() <= 60).then(|| line.text.clone());
    for lines in pages {
        if let Some(text) = lines.first().and_then(|line| short(line)) {
            seen.entry(text).or_default().0 += 1;
        }
        if let Some(text) = lines.last().and_then(|line| short(line)) {
            seen.entry(text).or_default().1 += 1;
        }
    }
    seen.into_iter().filter(|(_, (top, bottom))| pages.len() >= 2 && (*top >= 2 || *bottom >= 2)).map(|(text, _)| text).collect()
}

/// 正文用的字号：字数最多的那个。
fn body_size(pages: &[Vec<&Line>]) -> f64 {
    let mut weights: HashMap<u64, usize> = HashMap::new();
    for line in pages.iter().flatten() {
        *weights.entry((line.size * 100.0).round() as u64).or_default() += line.text.chars().count();
    }
    weights.into_iter().max_by_key(|(_, weight)| *weight).map_or(10.0, |(size, _)| size as f64 / 100.0)
}

/// 常见的行距（相邻两行的基线间距 ÷ 字号）：字号、缩进都没变的相邻两行里，出现最多的那个。
fn typical_pitch(pages: &[Vec<&Line>]) -> Option<f64> {
    let mut counts: HashMap<u64, usize> = HashMap::new();
    for lines in pages {
        for pair in lines.windows(2) {
            let (above, below) = (pair[0], pair[1]);
            let size = above.size.max(below.size);
            if (above.size - below.size).abs() < size * 0.03 && (above.y - below.y).abs() > size * 0.5 {
                *counts.entry((((below.y - above.y) / size) * 20.0).round() as u64).or_default() += 1;
            }
        }
    }
    let (bucket, count) = counts.into_iter().max_by_key(|(_, count)| *count)?;
    (count >= 2).then(|| bucket as f64 / 20.0)
}

/// 正文字号的行排到的最左、最右位置；行太少时不可靠。
fn edges(lines: &[&Line], body: f64) -> Option<(f64, f64)> {
    let mut left = f64::MAX;
    let mut right = f64::MIN;
    let mut counted = 0;
    for line in lines.iter().filter(|line| (line.size - body).abs() < body * 0.05) {
        left = left.min(line.x);
        right = right.max(line.end);
        counted += 1;
    }
    (counted >= 3).then(|| (left, right))
}

/// 字号比正文大出明显一截的行是标题；大得越多级别越高。
fn heading_level(line: &Line, body: f64) -> Option<u8> {
    if line.size < body * 1.14 || line.text.chars().count() > HEADING_MAX {
        return None;
    }
    let ratio = line.size / body;
    Some(if ratio >= 1.7 { 1 } else if ratio >= 1.35 { 2 } else { 3 })
}

/// 这一行是不是另起一段。`edges`：上一行所在页的左右边界（可靠时有）。
fn starts_paragraph(above: &Line, below: &Line, pitch: Option<f64>, edges: Option<(f64, f64)>, same_page: bool) -> bool {
    let size = above.size.max(below.size);
    // 字号变了，或者比上一行缩进了一截
    if (above.size - below.size).abs() > size * 0.08 || below.x - above.x > below.size * 0.6 {
        return true;
    }
    if let Some((_, right)) = edges {
        // 上一行没有排到头：段落到它为止
        let slack = (above.size * 1.6).max((right - above.x).max(0.0) * 0.04);
        if above.end < right - slack {
            return true;
        }
    }
    same_page && (below.y - above.y) / size > pitch.map_or(1.9, |pitch| pitch * 1.3 + 0.08)
}

/// 把下一行接到段落上：中文之间不留空格，西文之间留一个；行尾的连字符加下一行小写开头是断词。
fn join(paragraph: &mut String, line: &str) {
    if paragraph.is_empty() {
        paragraph.push_str(line);
        return;
    }
    let (last, first) = (paragraph.chars().next_back(), line.chars().next());
    if last == Some('-') && first.is_some_and(char::is_lowercase) && paragraph[..paragraph.len() - 1].chars().next_back().is_some_and(char::is_alphabetic) {
        paragraph.pop();
        paragraph.push_str(line);
        return;
    }
    let glued = last.is_none_or(is_cjk) || first.is_none_or(is_cjk) || last == Some('(') || first.is_some_and(|c| matches!(c, ')' | '，' | '。' | '；' | '：'));
    if !glued {
        paragraph.push(' ');
    }
    paragraph.push_str(line);
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{2E80}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

/// 列表项：圆点、方块、短横开头的行换成 `- `；`1.`、`1)` 开头的换成 Markdown 的 `1. `。
fn list_item(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let bullet = trimmed.chars().next().filter(|c| matches!(c, '•' | '·' | '‣' | '◦' | '▪' | '○' | '■'));
    if let Some(bullet) = bullet {
        let rest = trimmed[bullet.len_utf8()..].trim_start();
        return (!rest.is_empty()).then(|| format!("- {}", escape(rest)));
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    if (1..=3).contains(&digits) && matches!(trimmed.as_bytes().get(digits), Some(b'.') | Some(b')')) && trimmed[digits + 1..].starts_with([' ', '\t']) {
        let rest = trimmed[digits + 1..].trim_start();
        if !rest.is_empty() {
            return Some(format!("{}. {}", &trimmed[..digits], escape(rest)));
        }
    }
    None
}

fn is_page_number(line: &str) -> bool {
    let digits_only = |part: &str| !part.is_empty() && part.len() <= 3 && part.chars().all(|c| c.is_ascii_digit());
    let line = line.trim();
    match line.split_once(" / ") {
        Some((left, right)) => digits_only(left) && digits_only(right),
        None => digits_only(line),
    }
}

/// PDF 里的文字本来不是 Markdown：会被当成语法的字符加上转义。
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let numbered = (1..=9).contains(&digits) && matches!(text.as_bytes().get(digits), Some(b'.') | Some(b')')) && text[digits + 1..].starts_with([' ', '\t']);
    for (index, c) in text.char_indices() {
        let escapes = match c {
            '\\' | '*' | '_' | '`' | '[' | '<' => true,
            '#' | '>' if index == 0 => true,
            '.' | ')' if numbered && index == digits => true,
            _ => false,
        };
        if escapes {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一行正文：字号 10，左边界 50；`end` 是行尾。
    fn text(value: &str, y: f64, end: f64) -> Line {
        Line { text: value.to_string(), x: 50.0, y, end, size: 10.0 }
    }

    fn item(value: &str, y: f64) -> Line {
        Line { text: value.to_string(), x: 60.0, y, end: 130.0, size: 10.0 }
    }

    fn render(pages: Vec<Page>) -> String {
        Layout { pages, ..Layout::new() }.markdown()
    }

    #[test]
    fn lines_are_grouped_by_layout_into_paragraphs_and_headings() {
        let page = Page {
            runs: Vec::new(),
            lines: vec![
                text("1 / 4", 20.0, 30.0),
                Line { text: "一级标题".into(), x: 50.0, y: 60.0, end: 118.0, size: 17.0 },
                text("这是一段很长的文字，在这一行里", 90.0, 545.0),
                text("被折成了两行，应该拼回去。", 103.6, 300.0),
                text("第二段。", 130.2, 100.0),
                item("• 列表项一", 156.8),
                item("• 列表项二", 170.4),
                text("2", 800.0, 56.0),
            ],
        };
        assert_eq!(
            render(vec![page]),
            "# 一级标题\n\n这是一段很长的文字，在这一行里被折成了两行，应该拼回去。\n\n第二段。\n\n- 列表项一\n- 列表项二"
        );
    }

    #[test]
    fn latin_text_keeps_spaces_and_hyphenation() {
        let page = Page {
            runs: Vec::new(),
            lines: vec![
                text("The quick brown fox jumps over the lazy", 50.0, 545.0),
                text("dog. Then an exam-", 63.6, 545.0),
                text("ple of a broken word.", 77.2, 300.0),
                text("A short new sentence.", 90.8, 200.0),
            ],
        };
        assert_eq!(render(vec![page]), "The quick brown fox jumps over the lazy dog. Then an example of a broken word.\n\nA short new sentence.");
    }

    #[test]
    fn indents_and_changed_spacing_start_paragraphs() {
        // 行距没变、每行都排满，靠首行缩进分段；脚注字号小，单独成段
        let indented = |value: &str, y: f64| Line { text: value.to_string(), x: 70.0, y, end: 545.0, size: 10.0 };
        let page = Page {
            runs: Vec::new(),
            lines: vec![
                indented("第一段的第一行有缩进", 50.0),
                text("第二行没有缩进。", 63.6, 545.0),
                indented("第二段的第一行", 77.2),
                Line { text: "注：这是脚注。".into(), x: 50.0, y: 90.8, end: 160.0, size: 8.0 },
                indented("正文接着写", 104.4),
            ],
        };
        assert_eq!(render(vec![page]), "第一段的第一行有缩进第二行没有缩进。\n\n第二段的第一行\n\n注：这是脚注。\n\n正文接着写");
    }

    #[test]
    fn strings_without_widths_are_spelled_out_by_estimating_advances() {
        // typst 导出的 PDF：一串字给一个起点，不给字宽。等宽的代码行先认出字宽（5.04pt），补的空格才不多不少
        let run = |text: &str, x: f64| Run { text: text.to_string(), x, y: 100.0, size: 8.4, advance: f64::NAN };
        let mut runs = vec![run("fn", 50.0), run(" ", 60.08), run("factorial", 65.12), run("(", 110.48), run("n", 115.52), run(":", 120.56), run(" ", 125.6), run("u64", 130.64), run(")", 145.76)];
        assert_eq!(assemble(&mut runs)[0].text, "fn factorial(n: u64)");
        // 不等宽的行按字母的大致宽度估：中英文挨着不留空，隔开一个表格列的距离才补空格
        let mut runs = vec![run("这是", 50.0), run("bold", 66.8), run("。", 83.6), run("第二列", 120.0)];
        let line = &assemble(&mut runs)[0];
        assert!(line.text.starts_with("这是bold。") && line.text.ends_with("第二列"), "{}", line.text);
        assert!(line.text.matches(' ').count() >= 2, "{}", line.text);
    }

    #[test]
    fn running_headers_are_dropped_and_paragraphs_flow_across_pages() {
        let header = || text("Typemark 使用手册", 20.0, 150.0);
        let first = Page { runs: Vec::new(), lines: vec![header(), text("第一段在页底还没有写完，", 700.0, 545.0)] };
        let second = Page { runs: Vec::new(), lines: vec![header(), text("翻到下一页接着写。", 50.0, 200.0)] };
        assert_eq!(render(vec![first, second]), "第一段在页底还没有写完，翻到下一页接着写。");
    }

    #[test]
    fn list_items_and_markdown_characters() {
        let page = Page {
            runs: Vec::new(),
            lines: vec![
                item("• 第一项", 50.0),
                item("• 第二项", 63.6),
                text("1. 有序一", 77.2, 120.0),
                text("2) 有序二", 90.8, 120.0),
                text("一个 foo_bar 与 a*b 的句子", 104.4, 300.0),
                text("# 不是标题的句子。", 118.0, 300.0),
                text("2023. 是年份，不是列表。", 131.6, 300.0),
                text("最后一段排满了整行。", 145.2, 545.0),
            ],
        };
        assert_eq!(render(vec![page]), "- 第一项\n- 第二项\n1. 有序一\n2. 有序二\n\n一个 foo\\_bar 与 a\\*b 的句子\n\n\\# 不是标题的句子。\n\n2023\\. 是年份，不是列表。\n\n最后一段排满了整行。");
        assert_eq!(list_item("• "), None);
        assert_eq!(list_item("12345. 太长"), None);
        assert_eq!(list_item("1.5 倍不是列表"), None);
        assert!(is_page_number("12 / 4") && is_page_number("7") && !is_page_number("12 / 40 页"));
    }

    #[test]
    fn a_pdf_exported_by_typemark_reads_back() {
        let source = "# 一级标题\n\n这是第一段，比较长的一句话，中间没有断开。\n\n## 二级标题\n\n第二段。\n\n- 列表项一\n- 列表项二\n";
        let options = crate::export::Options { base_dir: None, attachments: &[], title: "t", dark: false, out_dir: None, body_font: "Noto Sans" };
        let bytes = crate::export::pdf(source, &options).unwrap();
        let document = import(&bytes).unwrap();
        assert_eq!(document.warnings.len(), 1);
        let markdown = document.markdown.as_str();
        for expected in ["# 一级标题", "这是第一段，比较长的一句话，中间没有断开。", "## 二级标题", "第二段。", "- 列表项一\n- 列表项二"] {
            assert!(markdown.contains(expected), "缺 {expected:?}：{markdown:?}");
        }
        assert!(!markdown.contains("1 / 1"), "页码不要：{markdown:?}");
        assert!(import(b"%PDF-1.4\n%%EOF").is_err());
    }
}
