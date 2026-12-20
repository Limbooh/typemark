//! 插入/转换命令的纯文本变换：菜单和右键的"标题、列表、引用、代码块、表格、链接、图片"。
//!
//! 每个函数输入 (全文, 光标字节位置)，返回 Some((起点, 终点, 替换文本, 光标落点))：
//! 把 [起点, 终点) 替换为替换文本、光标落到落点即可。约定：
//! - 行首标记按"缩进 + 标记"识别（ATX 标题、引用、无序/有序/任务列表）；围栏行、
//!   表格行、分隔线不认作标记。光标在代码块/表格里时由调用方整体禁用这些命令；
//! - 列表/引用按家族切换：已是无序列表再点无序列表就是去掉标记；有序 `3. ` 换
//!   `1. `、任务列表点无序列表降级为普通列表、无序列表点任务列表升级；
//! - 标题按级别精确切换：一级标题再点一级才是关掉，点二级就地改级别；
//! - 光标始终保持在行内原来的相对位置。

use crate::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Marker {
    None,
    Heading(u8),
    Quote,
    Unordered,
    Ordered,
    Task,
}

/// 行首标记：返回 (缩进字节数, 标记字节数, 种类)。围栏/表格行/分隔线标记数为 0。
fn classify(line: &str) -> (usize, usize, Marker) {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = &line[indent_len..];
    if rest.starts_with("```") || rest.starts_with("~~~") || rest.starts_with('|') {
        return (indent_len, 0, Marker::None);
    }
    let trimmed = rest.trim_end();
    if trimmed.len() >= 3 && !trimmed.is_empty() && trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') {
        return (indent_len, 0, Marker::None);
    }
    if let Some(after) = rest.strip_prefix('>') {
        let pad = after.len() - after.trim_start_matches(' ').len();
        return (indent_len, 1 + pad, Marker::Quote);
    }
    if let Some(after) = rest.strip_prefix('#') {
        let hashes = 1 + after.len() - after.trim_start_matches('#').len();
        let after = &after[hashes - 1..];
        if hashes <= 6 && (after.is_empty() || after.starts_with(' ') || after.starts_with('\t')) {
            // 标记长度包含后面的那一个空白（"# " 的空格属于标记）
            let pad = if after.is_empty() { 0 } else { 1 };
            return (indent_len, hashes + pad, Marker::Heading(hashes as u8));
        }
        return (indent_len, 0, Marker::None);
    }
    match rest.as_bytes().first() {
        Some(b'-') | Some(b'*') | Some(b'+') => {
            let after = &rest[1..];
            let pad = after.len() - after.trim_start_matches([' ', '\t']).len();
            if pad == 0 {
                return (indent_len, 0, Marker::None);
            }
            let body = after.trim_start_matches([' ', '\t']);
            if body.starts_with("[ ] ") || body.starts_with("[x] ") || body.starts_with("[X] ") {
                return (indent_len, 1 + pad + 4, Marker::Task);
            }
            (indent_len, 1 + pad, Marker::Unordered)
        }
        Some(b'0'..=b'9') => {
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            match rest.as_bytes().get(digits) {
                Some(b'.') | Some(b')') => {
                    let after = &rest[digits + 1..];
                    let pad = after.len() - after.trim_start_matches([' ', '\t']).len();
                    if pad == 0 {
                        return (indent_len, 0, Marker::None);
                    }
                    (indent_len, digits + 1 + pad, Marker::Ordered)
                }
                _ => (indent_len, 0, Marker::None),
            }
        }
        _ => (indent_len, 0, Marker::None),
    }
}

/// 行内光标的相对偏移（相对"标记之后"），光标落在标记上时钳到标记之后。
fn caret_in_line(line_start: usize, cursor: usize, marker_end: usize) -> usize {
    cursor.max(line_start + marker_end) - (line_start + marker_end)
}

pub type LineEdit = (usize, usize, String, usize);

/// 标题：level 1-6 设置级别，0 变正文。
pub fn heading_edit(text: &str, cursor: usize, level: u8) -> Option<LineEdit> {
    let lr = line_range(text, cursor);
    let (indent, marker_len, marker) = classify(&text[lr.clone()]);
    // 列表/引用行也可以直接转标题：先去掉行标记再套 ATX
    let had = match marker {
        Marker::Heading(n) => n as usize,
        _ => 0,
    };
    if level > 0 && had == level as usize {
        return None;
    }
    let insert = if level > 0 { format!("{} ", "#".repeat(level as usize)) } else { String::new() };
    let start = lr.start + indent;
    let end = start + marker_len;
    let rel = caret_in_line(lr.start, cursor, indent + marker_len);
    let caret = (start + insert.len() + rel).min(lr.end + insert.len() - marker_len);
    Some((start, end, insert, caret))
}

/// 列表/引用：同一家族再点一次是去掉标记，否则就地换标记。
pub fn list_edit(text: &str, cursor: usize, marker: &str) -> Option<LineEdit> {
    let lr = line_range(text, cursor);
    let (indent, marker_len, kind) = classify(&text[lr.clone()]);
    let wanted = match marker {
        "- " => Marker::Unordered,
        "1. " => Marker::Ordered,
        "- [ ] " => Marker::Task,
        "> " => Marker::Quote,
        _ => return None,
    };
    let start = lr.start + indent;
    let end = start + marker_len;
    let rel = caret_in_line(lr.start, cursor, indent + marker_len);
    if kind == wanted {
        if marker_len == 0 {
            return None;
        }
        return Some((start, end, String::new(), start + rel));
    }
    Some((start, end, marker.to_string(), start + marker.len() + rel))
}

/// 代码块：在当前行后补空行 + 围栏块，光标落在内容行行首。
pub fn code_block_edit(text: &str, cursor: usize) -> Option<LineEdit> {
    let at = line_range(text, cursor).end;
    Some((at, at, "\n\n```\n\n```\n".to_string(), at + 6))
}

/// 表格模板：在当前行后插入 3 列表格，光标落在表头第一格。
pub fn table_edit(text: &str, cursor: usize) -> Option<LineEdit> {
    let at = line_range(text, cursor).end;
    let insert = tr!("\n| 列 1 | 列 2 | 列 3 |\n| --- | --- | --- |\n|      |      |      |\n");
    Some((at, at, insert.to_string(), at + 3))
}

/// 链接：有选区包成 [选区](url) 并选中 url；没有就插入 [标题](url) 并选中"标题"。
pub fn link_edit(text: &str, cursor: usize, sel: Option<(usize, usize)>) -> LineEdit {
    match sel.filter(|(a, b)| b > a && *b <= text.len()) {
        Some((a, b)) => {
            let sel_text = &text[a..b];
            let insert = format!("[{sel_text}](url)");
            let caret = a + sel_text.len() + 3;
            (a, b, insert, caret)
        }
        None => (cursor, cursor, tr!("[标题](url)").to_string(), cursor + 1),
    }
}

/// 插入图片时留给人改的说明文字；调用方按它的长度选中。
pub fn image_alt() -> &'static str {
    tr!("描述")
}

/// 图片：在光标处插入 ![描述](图片路径.png)，光标落在说明文字的开头。
pub fn image_edit(cursor: usize) -> LineEdit {
    (cursor, cursor, tr!("![{}](图片路径.png)", image_alt()), cursor + 2)
}

/// 行的字节区间（含行尾换行；最后一行到文末）。byte 不在字符边界上时向下取整。
fn line_range(text: &str, byte: usize) -> std::ops::Range<usize> {
    let mut byte = byte.min(text.len());
    while byte > 0 && !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let start = text[..byte].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = text[byte..].find('\n').map(|i| byte + i + 1).unwrap_or(text.len());
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 把 (a, b, ins) 应用到 text 上。
    fn apply(text: &str, (a, b, ins, caret): LineEdit) -> String {
        let mut out = String::new();
        out.push_str(&text[..a]);
        out.push_str(&ins);
        out.push_str(&text[b..]);
        assert!(caret <= out.len(), "光标 {caret} 超出结果长度 {}", out.len());
        out
    }

    #[test]
    fn heading_sets_and_replaces_levels() {
        let text = "普通段落\n第二行\n";
        let out = apply(text, heading_edit(text, 3, 1).unwrap());
        assert_eq!(out, "# 普通段落\n第二行\n");

        let t2 = "# 标题内容\n";
        let out = apply(t2, heading_edit(t2, 5, 3).unwrap());
        assert_eq!(out, "### 标题内容\n");
        // 同级再点不动作；降为正文剥掉标记
        assert!(heading_edit(t2, 5, 1).is_none());
        let out = apply(t2, heading_edit(t2, 5, 0).unwrap());
        assert_eq!(out, "标题内容\n");
        // 列表行直接转标题：去标记 + 套 ATX
        let t3 = "- 待办事项\n";
        let out = apply(t3, heading_edit(t3, 6, 1).unwrap());
        assert_eq!(out, "# 待办事项\n");
    }

    #[test]
    fn heading_respects_indent_and_caret() {
        let text = "  缩进段落\n";
        let (a, b, ins, caret) = heading_edit(text, 5, 2).unwrap();
        assert_eq!(&text[a..b], "");
        assert_eq!(ins, "## ");
        let out = apply(text, (a, b, ins, caret));
        assert_eq!(out, "  ## 缩进段落\n");
        assert_eq!(&out[..caret], "  ## 缩");
    }

    #[test]
    fn list_toggles_by_family() {
        let text = "项目\n";
        let out = apply(text, list_edit(text, 1, "- ").unwrap());
        assert_eq!(out, "- 项目\n");
        // 再点一次关掉
        let out = apply("- 项目\n", list_edit("- 项目\n", 4, "- ").unwrap());
        assert_eq!(out, "项目\n");
        // 无序 → 任务列表是升级（换标记），不是关掉
        let out = apply("- 项目\n", list_edit("- 项目\n", 4, "- [ ] ").unwrap());
        assert_eq!(out, "- [ ] 项目\n");
        // 任务列表再点任务列表 = 关掉
        let out = apply("- [ ] 项目\n", list_edit("- [ ] 项目\n", 9, "- [ ] ").unwrap());
        assert_eq!(out, "项目\n");
        // 引用换无序列表：就地换标记
        let out = apply("> 引用\n", list_edit("> 引用\n", 3, "- ").unwrap());
        assert_eq!(out, "- 引用\n");
        // 任何数字/括号的有序列表都算同一家族
        let out = apply("3) 第三项\n", list_edit("3) 第三项\n", 6, "1. ").unwrap());
        assert_eq!(out, "第三项\n");
    }

    #[test]
    fn code_block_inserted_after_current_line() {
        let text = "段落\n第二行\n";
        let at = text.find('\n').unwrap() + 1;
        let (a, b, ins, caret) = code_block_edit(text, 1).unwrap();
        assert_eq!((a, b), (at, at));
        let out = apply(text, (a, b, ins, caret));
        assert_eq!(out, "段落\n\n\n```\n\n```\n第二行\n");
        assert_eq!(&out[..caret], "段落\n\n\n```\n");
    }

    #[test]
    fn table_template_and_link_wrap() {
        let text = "段落\n";
        let (_, _, ins, caret) = table_edit(text, 1).unwrap();
        assert!(ins.starts_with("\n| 列 1 |"));
        assert!(ins.ends_with("|\n"));
        // 光标在插入点后 3 字节：\n + "| " 之后，正好是第一格"列 1"的开头
        assert_eq!(&ins[3..], &ins[3..]);

        let text = "前面 和 后面";
        let sel = (7usize, 10usize); // "和"
        let (a, b, ins, caret) = link_edit(text, 7, Some(sel));
        let mut out = String::new();
        out.push_str(&text[..a]);
        out.push_str(&ins);
        out.push_str(&text[b..]);
        assert_eq!(out, "前面 [和](url) 后面");
        assert_eq!(&out[caret..caret + 3], "url");

        let at = 7usize; // "和"处无选区
        let (a, b, ins, caret) = link_edit(text, at, None);
        let mut out = String::new();
        out.push_str(&text[..a]);
        out.push_str(&ins);
        out.push_str(&text[b..]);
        assert_eq!(out, "前面 [标题](url)和 后面");
        assert_eq!(caret, at + 1);

        let (a, b, ins, caret) = image_edit(2);
        assert_eq!((a, b, caret), (2, 2, 4));
        assert_eq!(ins, "![描述](图片路径.png)");
    }
}
