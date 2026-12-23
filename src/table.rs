//! 表格原地编辑的纯逻辑：按光标位置找单元格、在单元格之间移动、加行、转义输入。
//! 只处理源码字节区间，不含界面；渲染（render.rs）与键盘/鼠标（main.rs）共用。

use std::ops::Range;

use crate::editor::{line_range, next_char_boundary, next_word_boundary, prev_char_boundary, prev_word_boundary};
use crate::markdown::TableCells;

/// 单元格位置：行号（0 是表头）与列号。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPos {
    pub row: usize,
    pub col: usize,
}

/// 光标落在表格块的哪个位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableSpot {
    /// 某一表格行上（行首到行尾）：归到这一行里最近的单元格。
    Cell(CellPos),
    /// 表格上方/下方、属于这个块区间的空行：文档开头的空行，或表格后面的尾部空行。
    Line { above: bool },
}

/// 列数（表头的格数）。
pub fn cols(c: &TableCells) -> usize {
    c.header.len()
}

/// 行数，含表头。
pub fn row_count(c: &TableCells) -> usize {
    1 + c.rows.len()
}

/// 单元格的原始区间（连两侧空白）；越界返回 None。
pub fn raw(c: &TableCells, pos: CellPos) -> Option<&Range<usize>> {
    if pos.col >= cols(c) {
        return None;
    }
    if pos.row == 0 {
        c.header.get(pos.col)
    } else {
        c.rows.get(pos.row - 1).and_then(|row| row.get(pos.col))
    }
}

/// 第 `row` 行（0 是表头）在原文里的那一行，不含行尾换行符。
pub fn row_line(c: &TableCells, source: &str, row: usize) -> Option<Range<usize>> {
    let first = raw(c, CellPos { row, col: 0 })?.start;
    let mut line = line_range(source, first);
    if source.get(line.end.saturating_sub(1)..line.end) == Some("\r") {
        line.end -= 1;
    }
    Some(line)
}

/// 原文里没有这一格（行里少写、解析器补空的那部分）：光标能落进去，输入时才把它补到行上。
pub fn is_missing(c: &TableCells, source: &str, pos: CellPos) -> bool {
    match (raw(c, pos), row_line(c, source, pos.row)) {
        (Some(r), Some(line)) => r.start >= line.end,
        _ => false,
    }
}

/// 单元格内容（去掉两侧空白）的区间。
pub fn content(c: &TableCells, source: &str, pos: CellPos) -> Option<Range<usize>> {
    raw(c, pos).map(|r| trim(source, r))
}

fn trim(source: &str, raw: &Range<usize>) -> Range<usize> {
    let bytes = source.get(raw.clone()).map_or(&[][..], |s| s.as_bytes());
    let ws = |b: u8| b == b' ' || b == b'\t';
    let lead = bytes.iter().take_while(|&&b| ws(b)).count();
    let trail = bytes.iter().rev().take_while(|&&b| ws(b)).count();
    // 整格只有空白:空内容的落点取正中间(加行时新格的光标也按这个算)
    if lead == bytes.len() {
        return raw.start + lead / 2..raw.start + lead / 2;
    }
    raw.start + lead..raw.start + bytes.len() - trail
}

/// 光标在表格块里的落点。
pub fn spot(c: &TableCells, source: &str, cursor: usize) -> TableSpot {
    for row in 0..row_count(c) {
        let Some(line) = row_line(c, source, row) else { continue };
        if cursor < line.start {
            // 表头和数据行之间隔着对齐线（|---|）：光标落在它上面时按前后半段归到上面或下面一行
            if row == 1
                && let Some(head) = row_line(c, source, 0)
                && cursor > head.end
            {
                let nearer = if cursor - head.end <= line.start - cursor { 0 } else { 1 };
                return TableSpot::Cell(near_row_cell(c, source, nearer, cursor));
            }
            return TableSpot::Line { above: true };
        }
        if cursor <= line.end {
            return TableSpot::Cell(near_row_cell(c, source, row, cursor));
        }
    }
    TableSpot::Line { above: false }
}

/// 某一行里离光标最近的单元格（距离相同取靠前的）。
pub fn near_row_cell(c: &TableCells, source: &str, row: usize, cursor: usize) -> CellPos {
    let mut best = CellPos { row, col: 0 };
    let mut best_d = usize::MAX;
    for col in 0..cols(c) {
        let pos = CellPos { row, col };
        let Some(g) = content(c, source, pos) else { continue };
        let d = if cursor < g.start { g.start - cursor } else { cursor.saturating_sub(g.end) };
        if d < best_d {
            best_d = d;
            best = pos;
        }
    }
    best
}

/// 光标是否落在这一格里：内容两端之内，或格两侧的空白上。
pub fn holds(c: &TableCells, pos: CellPos, cursor: usize) -> bool {
    raw(c, pos).is_some_and(|r| r.start <= cursor && cursor <= r.end)
}

/// 单元格按行内原文显示的范围：内容本身；光标落在两侧的空白里时延伸到光标。
pub fn display(c: &TableCells, source: &str, pos: CellPos, cursor: usize) -> Option<Range<usize>> {
    let g = content(c, source, pos)?;
    match raw(c, pos) {
        Some(r) if r.start <= cursor && cursor <= r.end => Some(g.start.min(cursor)..g.end.max(cursor)),
        _ => Some(g),
    }
}

/// 光标归进单元格后的位置：已经在这一格的内容或空白里就不动（刚敲的空格后面也要能接着打字），
/// 落在竖线、对齐线上才钳到内容的两端。
pub fn settle(c: &TableCells, source: &str, pos: CellPos, cursor: usize) -> usize {
    if holds(c, pos, cursor) { cursor } else { clamp_byte(c, source, pos, cursor) }
}

/// 光标钳到单元格内容的两端。
pub fn clamp_byte(c: &TableCells, source: &str, pos: CellPos, cursor: usize) -> usize {
    match content(c, source, pos) {
        Some(g) => cursor.clamp(g.start, g.end),
        None => cursor,
    }
}

/// 单元格在整张表里的序号（逐行从左到右数，表头在前）。
pub fn index(c: &TableCells, pos: CellPos) -> usize {
    pos.row * cols(c) + pos.col
}

/// 按序号取单元格；越界返回 None。
pub fn at_index(c: &TableCells, k: usize) -> Option<CellPos> {
    (k < row_count(c) * cols(c)).then(|| CellPos { row: k / cols(c), col: k % cols(c) })
}

/// 这一行每格竖线两侧的空白数；缺的格沿用前一格的写法。
fn pads(c: &TableCells, source: &str, row: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(cols(c));
    for col in 0..cols(c) {
        let pos = CellPos { row, col };
        let ws = |b: u8| b == b' ' || b == b'\t';
        let pad = raw(c, pos)
            .filter(|_| !is_missing(c, source, pos))
            .and_then(|r| source.get(r.clone()))
            .map(|s| {
                let b = s.as_bytes();
                let lead = b.iter().take_while(|&&x| ws(x)).count();
                if lead == b.len() {
                    (lead / 2, b.len() - lead / 2)
                } else {
                    (lead, b.iter().rev().take_while(|&&x| ws(x)).count())
                }
            });
        out.push(pad.unwrap_or_else(|| out.last().copied().unwrap_or((1, 1))));
    }
    out
}

/// 在第 `row` 行下面加一个空行（沿用这一行的竖线和两侧空白写法），光标落到新行第 `col` 格的内容起点。
/// 返回（插入位置，插入的文本，插入后光标的字节位置）。
pub fn new_row(c: &TableCells, source: &str, row: usize, col: usize) -> Option<(usize, String, usize)> {
    let line = row_line(c, source, row)?;
    if row >= row_count(c) || col >= cols(c) {
        return None;
    }
    let first = raw(c, CellPos { row, col: 0 })?.start;
    // 行首到第一格之间:缩进和行首竖线(单元格区间从竖线之后开始)
    let lead = if source.get(first..first + 1) == Some("|") { 1 } else { 0 };
    let mut text = source.get(line.start..(first + lead).min(line.end))?.to_string();
    let mut caret = None;
    for (i, &(lead, trail)) in pads(c, source, row).iter().enumerate() {
        if i == col {
            caret = Some(text.len() + lead);
        }
        text.push_str(&" ".repeat(lead + trail));
        text.push('|');
    }
    let at = line.end;
    let eol = if source[at..].starts_with("\r\n") { "\r\n" } else { "\n" };
    Some((at, format!("{eol}{text}"), at + eol.len() + caret?))
}

/// 往单元格插入文字（`range` 是被它替换的选区，落在这一格内）。
/// 这一格是行尾缺的那部分时，先把这一行补到它：缺的格和它后面的格都写成空格。
pub fn insertion(
    c: &TableCells,
    source: &str,
    pos: CellPos,
    range: Range<usize>,
    text: &str,
) -> Option<(Range<usize>, String, usize)> {
    content(c, source, pos)?;
    let caret = range.start + text.len();
    if !is_missing(c, source, pos) {
        return Some((range, text.to_string(), caret));
    }
    let line = row_line(c, source, pos.row)?;
    let pads = pads(c, source, pos.row);
    let mut fill = String::new();
    let mut caret = 0;
    for col in present(c, source, pos.row)..=pos.col {
        let (lead, trail) = pads.get(col).copied().unwrap_or((1, 1));
        if col == pos.col {
            caret = line.end + fill.len() + lead + text.len();
            fill.push_str(&" ".repeat(lead));
            fill.push_str(text);
            fill.push_str(&" ".repeat(trail));
        } else {
            fill.push_str(&" ".repeat(lead + trail));
        }
        fill.push('|');
    }
    Some((line.end..line.end, fill, caret))
}

/// 这一行里实际写了的格数：其余的格原文里没有。
fn present(c: &TableCells, source: &str, row: usize) -> usize {
    (0..cols(c)).filter(|&col| !is_missing(c, source, CellPos { row, col })).count()
}

// ──────────────────── 行列命令 ────────────────────

/// 一批源码编辑：把区间换成文本（空区间是插入）。多批经 `EditorBuf::replace_ranges`
/// 一起算一步撤销（区间按起点升序、互不重叠）。
pub type SpanEdits = Vec<(Range<usize>, String)>;

/// 编辑之后 `byte` 的新位置：它之前的每条编辑按长度差平移。
fn shifted(edits: &SpanEdits, byte: usize) -> usize {
    let delta: isize = edits.iter().filter(|(r, _)| r.end <= byte).map(|(r, s)| s.len() as isize - r.len() as isize).sum();
    (byte as isize + delta).max(0) as usize
}

/// 在第 `row` 行上面插一个同款空行（表头上面不行：写出来会被解析成普通文字）。
/// 返回（插入位置，插入的文本，插入后的光标字节位置），同 [`new_row`]。
pub fn insert_row_above(c: &TableCells, source: &str, row: usize, col: usize) -> Option<(usize, String, usize)> {
    (row > 0).then(|| new_row(c, source, row - 1, col))?
}

/// 删掉第 `row` 行（数据行；表头不能删，删表靠全选）。返回要删的区间（连行尾换行）。
pub fn delete_row(c: &TableCells, source: &str, row: usize) -> Option<Range<usize>> {
    if row == 0 {
        return None;
    }
    let line = row_line(c, source, row)?;
    match source.get(line.end..line.end + 2) {
        Some("\r\n") => Some(line.start..line.end + 2),
        Some("\n") => Some(line.start..line.end + 1),
        // 最后一行:连前面的换行一起删,上下两行才接得上
        _ => (line.start > 0 && &source[line.start - 1..line.start] == "\n")
            .then(|| line.start - 1..line.end)
            .or(Some(line.clone())),
    }
}

/// 对齐线的行区间（表格一定有；只含 `-`、`:`、竖线与空白才算，防手滑改到别的行）。
fn alignment_line(c: &TableCells, source: &str) -> Option<Range<usize>> {
    let head = row_line(c, source, 0)?;
    let line = crate::editor::line_range(source, (head.end + 1).min(source.len()));
    let ok = source[line.clone()].chars().all(|ch| matches!(ch, '-' | ':' | '|' | ' ' | '\t' | '\r'));
    ok.then_some(line)
}

/// 行文本里第 `col` 格（0 起）的起点：格 k 在第 k 条分隔竖线之后。
/// 行首竖线是第 0 条；`\|` 是转义的字，不算分隔。
fn cell_line_start(line_text: &str, col: usize) -> Option<usize> {
    let pipes: Vec<usize> = line_text
        .match_indices('|')
        .filter(|(at, _)| *at == 0 || !line_text[..*at].ends_with('\\'))
        .map(|(at, _)| at)
        .collect();
    if line_text.starts_with('|') {
        pipes.get(col).map(|at| at + 1)
    } else {
        match col {
            0 => Some(0),
            _ => pipes.get(col - 1).map(|at| at + 1),
        }
    }
}

/// 在第 `before` 列左边插一个空列：表头、对齐线与各数据行一起改（行里缺格的行不动）。
/// 返回（编辑列表，光标落点 = 光标所在行新格的起点，编辑后的坐标）。
pub fn insert_column(c: &TableCells, source: &str, before: usize, cursor_row: usize) -> Option<(SpanEdits, usize)> {
    if before > cols(c) || cols(c) == 0 {
        return None;
    }
    let mut edits: SpanEdits = Vec::new();
    // 表头与数据行:格的起点之前插" |"(新格是插进来的那个空格,原格的左侧空白留在原格)
    for row in 0..row_count(c) {
        if let Some(raw) = raw(c, CellPos { row, col: before }).filter(|_| !is_missing(c, source, CellPos { row, col: before })) {
            edits.push((raw.start..raw.start, " |".to_string()));
        }
    }
    // 对齐线:第 0 列在行首插("|---" / "---|");其余在格的起点插 "---|"(格自带右边的管道)
    let align = alignment_line(c, source)?;
    let line_text = source[align.clone()].trim_end_matches('\r').to_string();
    let text = match (before, line_text.starts_with('|')) {
        (0, true) => Some((0, "|---".to_string())),
        (0, false) => Some((0, "---|".to_string())),
        _ => cell_line_start(&line_text, before).map(|rel| (rel, "---|".to_string())),
    };
    if let Some((rel, piece)) = text {
        edits.push((align.start + rel..align.start + rel, piece));
    }
    edits.sort_by_key(|(r, _)| r.start);
    // 光标落到本行新格里(插进来的那个空格)
    let caret = raw(c, CellPos { row: cursor_row, col: before })
        .filter(|_| !is_missing(c, source, CellPos { row: cursor_row, col: before }))
        .map_or(source.len(), |raw| shifted(&edits, raw.start));
    Some((edits, caret))
}

/// 删掉第 `col` 列（只剩一列时不删，整张表靠全选删）：有这一格的行连格带左边的竖线一起去掉。
/// 返回（编辑列表，光标落点所在格 = 光标原行列号收拢后的位置）。
pub fn delete_column(c: &TableCells, source: &str, col: usize, cursor: CellPos) -> Option<(SpanEdits, CellPos)> {
    if cols(c) < 2 {
        return None;
    }
    let mut edits: SpanEdits = Vec::new();
    for row in 0..row_count(c) {
        let pos = CellPos { row, col };
        let Some(raw) = raw(c, pos).filter(|_| !is_missing(c, source, pos)) else { continue };
        let range = match col {
            0 => raw.start..(raw.end + 1).min(source.len()),
            _ => (raw.start - 1)..raw.end,
        };
        edits.push((range, String::new()));
    }
    let align = alignment_line(c, source)?;
    let line_text = source[align.clone()].trim_end_matches('\r').to_string();
    // 对齐线的格区间:从格起点到下一条竖线之前
    let pipes: Vec<usize> = line_text
        .match_indices('|')
        .filter(|(at, _)| *at == 0 || !line_text[..*at].ends_with('\\'))
        .map(|(at, _)| at)
        .collect();
    // 对齐线的格区间;第 0 列且行首有管道时,格起点从行首算(删的时候把管道一起带走)
    let leading = line_text.starts_with('|');
    let (seg_start, seg_end) = if leading {
        let start = match col {
            0 => 0,
            _ => *pipes.get(col)? + 1,
        };
        let end = pipes.get(col + 1).copied().unwrap_or(line_text.len());
        (start, end)
    } else {
        let start = match col {
            0 => 0,
            _ => *pipes.get(col - 1)? + 1,
        };
        let end = pipes.get(col).copied().unwrap_or(line_text.len());
        (start, end)
    };
    // 删"格+右边的管道",剩下的格直接接上;行首管道的第 0 列连管道一起删,剩下的对齐线仍带行首管道
    let range = if leading && col == 0 {
        align.start..align.start + seg_end
    } else {
        align.start + seg_start..align.start + seg_end + 1
    };
    edits.push((range, String::new()));
    edits.sort_by_key(|(r, _)| r.start);
    let target = CellPos { row: cursor.row, col: cursor.col.min(cols(c) - 2) };
    Some((edits, target))
}

/// 输入或粘贴进单元格的文字：竖线写成 `\|`（否则会把单元格切开），换行并成空格（单元格只有一行）。
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_backslash = false;
    for ch in text.chars() {
        match ch {
            '\r' => continue,
            '\n' => out.push(' '),
            '|' if !prev_backslash => out.push_str("\\|"),
            _ => out.push(ch),
        }
        prev_backslash = ch == '\\';
    }
    out
}

/// `byte` 前面是不是转义的竖线 `\|`：删除和左右移动时把它当成一个字。
pub fn escape_pipe_before(text: &str, byte: usize) -> bool {
    byte >= 2 && text.get(byte - 2..byte) == Some("\\|")
}

/// `byte` 处是不是转义的竖线 `\|`（向前删、向右移动时当成一个字）。
pub fn escape_pipe_at(text: &str, byte: usize) -> bool {
    byte + 2 <= text.len() && text.get(byte..byte + 2) == Some("\\|")
}

/// 单元格里左右移动一步之后的字节（按词移动时钳在格的两端）；越出单元格返回 None。
/// `range` 是内容、`raw` 是连两侧空白的区间：光标在内容里时到内容的两端就越出这一格；
/// 光标落在空白里（刚敲过空格）时在空白与内容之间照常逐字走，到格的边缘才越出。
pub fn step(
    text: &str,
    range: &Range<usize>,
    raw: &Range<usize>,
    cursor: usize,
    dir: isize,
    word: bool,
) -> Option<usize> {
    // 内容的右端点(最后一个字后面)算在文字里:从这里向右直接越出,不在留白里多停一下
    let in_text = range.start <= cursor && cursor <= range.end;
    let word_edge =
        |bound: usize| if in_text { bound.clamp(range.start, range.end) } else { bound.clamp(raw.start, raw.end) };
    let target = match (dir < 0, word) {
        (true, false) if escape_pipe_before(text, cursor) => cursor - 2,
        (false, false) if escape_pipe_at(text, cursor) => cursor + 2,
        (true, true) => word_edge(prev_word_boundary(text, cursor)),
        (false, true) => word_edge(next_word_boundary(text, cursor)),
        (true, false) => prev_char_boundary(text, cursor),
        (false, false) => next_char_boundary(text, cursor),
    };
    let inside = range.contains(&target) || (!in_text && raw.start <= target && target <= raw.end);
    (inside && target != cursor).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{parse_document, Block};

    const SRC: &str = "| 名称 | 数量 |\n|---|---|\n| 甲 | 1 |\n| 乙 |\n";

    fn cells_of(source: &str) -> (TableCells, Vec<Range<usize>>) {
        let doc = parse_document(source);
        let Block::Table { cells, .. } = &doc.blocks[0] else { panic!("expected table: {:?}", doc.blocks) };
        (cells.as_ref().clone(), doc.ranges.clone())
    }

    fn cell(c: &TableCells, source: &str, pos: CellPos) -> Range<usize> {
        content(c, source, pos).unwrap()
    }

    #[test]
    fn cell_ranges_follow_the_pipes() {
        let (c, _) = cells_of(SRC);
        assert_eq!(cols(&c), 2);
        assert_eq!(row_count(&c), 3);
        // 原始区间连两侧空白;内容去掉空白
        assert_eq!(raw(&c, CellPos { row: 0, col: 0 }), Some(&(1..9)));
        assert_eq!(&SRC[cell(&c, SRC, CellPos { row: 0, col: 0 }).clone()], "名称");
        assert_eq!(&SRC[cell(&c, SRC, CellPos { row: 1, col: 1 }).clone()], "1");
        // 行里少写的格:区间为空,位置在行尾换行之后
        let missing = cell(&c, SRC, CellPos { row: 2, col: 1 });
        assert!(missing.is_empty());
        assert!(is_missing(&c, SRC, CellPos { row: 2, col: 1 }));
        assert!(!is_missing(&c, SRC, CellPos { row: 2, col: 0 }));
    }

    #[test]
    fn rows_without_leading_pipe_and_escaped_pipes() {
        let src = "a \\| b | c\n-|-|\n||x|\n";
        let (c, _) = cells_of(src);
        assert_eq!(&src[cell(&c, src, CellPos { row: 0, col: 0 }).clone()], "a \\| b");
        assert_eq!(&src[cell(&c, src, CellPos { row: 1, col: 0 }).clone()], "");
        // 写出来的空格(`||`)不算缺
        assert!(!is_missing(&c, src, CellPos { row: 1, col: 0 }));
        assert_eq!(row_line(&c, src, 0), Some(0..10));
        assert_eq!(row_line(&c, src, 1), Some(16..20));
    }

    #[test]
    fn spot_sorts_cursor_into_cell_or_around_lines() {
        let src = format!("\n{SRC}");
        let (c, _) = cells_of(&src);
        // 文档开头的空行:表格上方
        assert_eq!(spot(&c, &src, 0), TableSpot::Line { above: true });
        // 行首竖线上、两格之间的竖线上:都归到最近的单元格
        assert_eq!(spot(&c, &src, 1), TableSpot::Cell(CellPos { row: 0, col: 0 }));
        assert_eq!(spot(&c, &src, 10), TableSpot::Cell(CellPos { row: 0, col: 0 }));
        assert_eq!(spot(&c, &src, 11), TableSpot::Cell(CellPos { row: 0, col: 1 }));
        // 对齐线(|---|---|)上:按前后半段归到表头或第一行数据
        assert_eq!(spot(&c, &src, 22), TableSpot::Cell(CellPos { row: 0, col: 1 }));
        assert_eq!(spot(&c, &src, 30), TableSpot::Cell(CellPos { row: 1, col: 0 }));
        assert_eq!(spot(&c, &src, 40), TableSpot::Cell(CellPos { row: 1, col: 1 }));
        // 行尾少写的格:位置在换行之后,按字节找不到,要靠调用方记着
        let missing = cell(&c, &src, CellPos { row: 2, col: 1 });
        assert_ne!(spot(&c, &src, missing.start), TableSpot::Cell(CellPos { row: 2, col: 1 }));
        // 表格后面的尾部空行:表格下方
        assert_eq!(spot(&c, &src, src.trim_end().len() + 1), TableSpot::Line { above: false });
        assert_eq!(spot(&c, &src, src.len()), TableSpot::Line { above: false });
    }

    #[test]
    fn row_major_order_walks_every_cell() {
        let (c, _) = cells_of(SRC);
        assert_eq!(index(&c, CellPos { row: 2, col: 1 }), 5);
        assert_eq!(at_index(&c, 3), Some(CellPos { row: 1, col: 1 }));
        assert_eq!(at_index(&c, 6), None);
    }

    #[test]
    fn new_row_mimics_the_row_style_and_places_the_caret() {
        let (c, _) = cells_of(SRC);
        let (at, text, caret) = new_row(&c, SRC, 2, 1).unwrap();
        assert_eq!((at, text.as_str()), (SRC.len() - 1, "\n|  |  |"));
        let mut doc = SRC.to_string();
        doc.replace_range(at..at, &text);
        assert_eq!(doc, "| 名称 | 数量 |\n|---|---|\n| 甲 | 1 |\n| 乙 |\n|  |  |\n");
        let (c2, _) = cells_of(&doc);
        assert_eq!(cell(&c2, &doc, CellPos { row: 3, col: 1 }), caret..caret);

        // 紧凑写法的行:新行也不带空格
        let compact = "|a|b|\n|-|-|\n|1|2|\n";
        let (c, _) = cells_of(compact);
        assert_eq!(new_row(&c, compact, 1, 0).unwrap().1, "\n|||");
    }

    #[test]
    fn inserting_into_a_missing_cell_fills_the_row() {
        let (c, _) = cells_of(SRC);
        let pos = CellPos { row: 2, col: 1 };
        let g = cell(&c, SRC, pos);
        let (range, text, caret) = insertion(&c, SRC, pos, g.clone(), "九").unwrap();
        assert_eq!(range, SRC.trim_end().len()..SRC.trim_end().len());
        assert_eq!(text, " 九 |");
        let mut doc = SRC.to_string();
        doc.replace_range(range, &text);
        assert_eq!(doc, "| 名称 | 数量 |\n|---|---|\n| 甲 | 1 |\n| 乙 | 九 |\n");
        assert_eq!(&doc[caret - 3..caret], "九");
        // 写出来的格:原位替换
        let pos = CellPos { row: 1, col: 0 };
        let g = cell(&c, SRC, pos);
        assert_eq!(insertion(&c, SRC, pos, g.clone(), "x"), Some((g.clone(), "x".into(), g.start + 1)));
    }

    #[test]
    fn typing_keeps_the_cell_intact() {
        assert_eq!(escape("a|b"), "a\\|b");
        assert_eq!(escape("a\\|b"), "a\\|b");
        assert_eq!(escape("一\r\n二\n三"), "一 二 三");
        assert!(escape_pipe_before("x\\|y", 3));
        assert!(!escape_pipe_before("x\\|y", 2));
        assert!(escape_pipe_at("x\\|y", 1));
    }

    #[test]
    fn step_stays_inside_the_cell() {
        let text = "| a\\|b | c |";
        let (range, raw) = (2..7, 1..7);
        assert_eq!(step(text, &range, &raw, 5, -1, false), Some(3));
        assert_eq!(step(text, &range, &raw, 3, 1, false), Some(5));
        assert_eq!(step(text, &range, &raw, 2, -1, false), None);
        assert_eq!(step(text, &range, &raw, 7, 1, false), None);
        assert_eq!(step(text, &range, &raw, 4, -1, true), Some(3));
        assert_eq!(step(text, &range, &raw, 7, 1, true), None);
    }

    #[test]
    fn caret_stays_after_a_space_it_just_typed() {
        let (c, _) = cells_of(SRC);
        let pos = CellPos { row: 0, col: 0 };
        assert_eq!(cell(&c, SRC, pos), 2..8);
        let mut doc = SRC.to_string();
        doc.replace_range(8..8, " ");
        let (c2, _) = cells_of(&doc);
        assert_eq!(cell(&c2, &doc, pos), 2..8);
        // 空格之后光标待得住,显示范围延伸到光标;光标不在这一格时显示范围就是内容
        assert!(holds(&c2, pos, 9));
        assert_eq!(settle(&c2, &doc, pos, 9), 9);
        assert_eq!(display(&c2, &doc, pos, 9), Some(2..9));
        assert_eq!(display(&c2, &doc, pos, 8), Some(2..8));
        assert_eq!(display(&c2, &doc, pos, 40), Some(2..8));
        // 行首竖线上、对齐线上:照旧钳进内容(对齐线上先按前后半段归到表头或数据行)
        assert_eq!(settle(&c2, &doc, pos, 0), 2);
        for (cursor, pos, want) in [(21, CellPos { row: 0, col: 1 }, 18), (29, CellPos { row: 1, col: 0 }, 33)] {
            assert_eq!(spot(&c2, &doc, cursor), TableSpot::Cell(pos));
            assert_eq!(settle(&c2, &doc, pos, cursor), want);
        }
        // 行尾少写的格:位置在换行之后,也算在格里
        let missing = CellPos { row: 2, col: 1 };
        assert!(holds(&c2, missing, cell(&c2, &doc, missing).start));
    }

    #[test]
    fn typed_spaces_stay_between_the_words() {
        let (c, _) = cells_of(SRC);
        // “1”后面照“词 空格 词”的顺序打:每敲一个空格都重新解析并落格,空格必须留在两个词之间
        let pos = CellPos { row: 1, col: 1 };
        let mut doc = SRC.to_string();
        let mut caret = cell(&c, &doc, pos).start;
        for word in ["one", " two", " three"] {
            for ch in word.chars() {
                doc.replace_range(caret..caret, &ch.to_string());
                let (c2, _) = cells_of(&doc);
                caret = settle(&c2, &doc, pos, caret + ch.len_utf8());
            }
        }
        assert_eq!(&doc[cell(&cells_of(&doc).0, &doc, pos).clone()], "one two three1");
        // 开头先敲空格:空格成了格前的留白,光标停在字前面(和普通文本编辑器一样)
        let pos = CellPos { row: 1, col: 0 };
        let mut doc = SRC.to_string();
        let mut caret = cell(&c, &doc, pos).start;
        for ch in [" ", "x"].map(String::from) {
            doc.replace_range(caret..caret, &ch);
            let (c2, _) = cells_of(&doc);
            caret = settle(&c2, &doc, pos, caret + ch.len());
        }
        assert_eq!(&doc[cell(&cells_of(&doc).0, &doc, pos).clone()], "x甲");
    }

    fn apply_edits(source: &str, edits: &SpanEdits) -> String {
        let mut out = source.to_string();
        // 倒序应用,区间坐标互不干扰
        for (r, s) in edits.iter().rev() {
            out.replace_range(r.clone(), s);
        }
        out
    }

    #[test]
    fn rows_are_inserted_above_and_deleted_by_range() {
        let (c, _) = cells_of(SRC);
        // 表头上面不插
        assert!(insert_row_above(&c, SRC, 0, 0).is_none());
        // 第 2 行上面插:与"第 1 行下面加行"同款,沿用第一行的写法
        let (at, new, caret) = insert_row_above(&c, SRC, 2, 0).unwrap();
        let mut doc = SRC.to_string();
        doc.replace_range(at..at, &new);
        assert_eq!(doc, "| 名称 | 数量 |\n|---|---|\n| 甲 | 1 |\n|  |  |\n| 乙 |\n");
        let (c2, _) = cells_of(&doc);
        assert_eq!(cell(&c2, &doc, CellPos { row: 2, col: 0 }), caret..caret, "光标落在新格");
        // 删数据行:连行尾换行一起
        let (c3, _) = cells_of(SRC);
        let range = delete_row(&c3, SRC, 1).unwrap();
        let mut doc = SRC.to_string();
        doc.replace_range(range.clone(), "");
        assert_eq!(doc, "| 名称 | 数量 |\n|---|---|\n| 乙 |\n");
        // 表头不能删;最后一行连前面的换行一起删
        assert!(delete_row(&c3, SRC, 0).is_none());
        let range = delete_row(&c3, SRC, 2).unwrap();
        let mut doc = SRC.to_string();
        doc.replace_range(range, "");
        assert!(doc.ends_with("| 甲 | 1 |\n"), "{doc:?}");
    }

    #[test]
    fn columns_are_inserted_and_deleted_across_all_rows() {
        let (c, _) = cells_of(SRC);
        // 第 1 列左边插空列:表头、对齐线、数据行都多一格
        let (edits, caret) = insert_column(&c, SRC, 1, 1).unwrap();
        let doc = apply_edits(SRC, &edits);
        assert_eq!(doc, "| 名称 | | 数量 |\n|---|---|---|\n| 甲 | | 1 |\n| 乙 |\n", "缺格的行不动");
        let (c2, _) = cells_of(&doc);
        assert_eq!(cols(&c2), 3);
        // 光标落在光标行(第 1 行)的新格起点
        let _ = caret;
        // 第 0 列左边插:行首多一格
        let (edits, _) = insert_column(&c, SRC, 0, 0).unwrap();
        let doc = apply_edits(SRC, &edits);
        assert_eq!(doc, "| | 名称 | 数量 |\n|---|---|---|\n| | 甲 | 1 |\n| | 乙 |\n");
        // 删第 0 列:有格的行连格带右边的竖线一起去掉,对齐线跟着缩
        let cursor = CellPos { row: 1, col: 0 };
        let (edits, target) = delete_column(&c, SRC, 0, cursor).unwrap();
        let doc = apply_edits(SRC, &edits);
        // 乙那一行的内容在原第 0 列,删掉后只剩一格空格
        assert_eq!(doc, "| 数量 |\n|---|\n| 1 |\n|\n");
        assert_eq!(target, CellPos { row: 1, col: 0 }, "光标收到第 0 列");
        // 删中间列
        let (edits, target) = delete_column(&c, SRC, 1, CellPos { row: 1, col: 1 }).unwrap();
        let doc = apply_edits(SRC, &edits);
        assert_eq!(doc, "| 名称 |\n|---|\n| 甲 |\n| 乙 |\n");
        assert_eq!(target, CellPos { row: 1, col: 0 });
        // 只剩一列不删
        let (c2, _) = cells_of("| a |\n|-|\n| b |\n");
        assert!(delete_column(&c2, "a", 0, CellPos { row: 0, col: 0 }).is_none());
    }

    #[test]
    fn step_walks_through_typed_spaces_and_crosses_at_the_text_edges() {
        // “名称”后面多敲了一个空格:内容 2..8,格 1..10
        let text = "| 名称  | 数量 |";
        let (range, raw) = (2..8, 1..10);
        // 内容两端照旧越出这一格
        assert_eq!(step(text, &range, &raw, 2, -1, false), None);
        assert_eq!(step(text, &range, &raw, 8, 1, false), None);
        // 空白里:朝内容方向逐字走,到格的边缘才越出;按词走到内容的两端
        assert_eq!(step(text, &range, &raw, 9, -1, false), Some(8));
        assert_eq!(step(text, &range, &raw, 9, 1, false), Some(10));
        assert_eq!(step(text, &range, &raw, 10, 1, false), None);
        assert_eq!(step(text, &range, &raw, 9, -1, true), Some(2));
        assert_eq!(step(text, &range, &raw, 9, 1, true), Some(10));
        // “名称”前面多敲了一个空格:内容 3..9,格 1..10
        let text = "|  名称 | 数量 |";
        let (range, raw) = (3..9, 1..10);
        assert_eq!(step(text, &range, &raw, 2, 1, false), Some(3));
        assert_eq!(step(text, &range, &raw, 2, -1, false), Some(1));
        assert_eq!(step(text, &range, &raw, 1, -1, false), None);
        assert_eq!(step(text, &range, &raw, 2, 1, true), Some(3));
        assert_eq!(step(text, &range, &raw, 2, -1, true), Some(1));
    }
}
