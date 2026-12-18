//! 文档内查找：在源码文本里找出关键词的全部出现位置（字节区间）。
//!
//! 只做字面量查找：区分大小写可开关，匹配互不重叠、从左到右。
//! 不区分大小写时逐字符比较小写形式，位置始终取原文字节，
//! 开尔文符号（U+212A）这类折叠后长度会变的字符也不会把偏移带歪。

use std::ops::Range;

/// 查找结果：按出现顺序排列、互不重叠的源码字节区间。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
    ranges: Vec<Range<usize>>,
}

/// 两个字符不区分大小写是否相等。
fn same_ignoring_case(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

impl Matches {
    /// 找出 `query` 在 `text` 里的全部出现；空关键词没有匹配。
    pub fn find(text: &str, query: &str, case_sensitive: bool) -> Self {
        let mut ranges = Vec::new();
        if query.is_empty() {
            return Self { ranges };
        }
        if case_sensitive {
            let mut at = 0;
            while let Some(off) = text[at..].find(query) {
                ranges.push(at + off..at + off + query.len());
                at += off + query.len();
            }
            return Self { ranges };
        }

        let mut chars = query.chars();
        let Some(first) = chars.next() else { return Self { ranges } };
        let rest: Vec<char> = chars.collect();
        let mut at = 0;
        while let Some((off, c)) = text[at..].char_indices().find(|(_, c)| same_ignoring_case(*c, first)) {
            let start = at + off;
            let mut len = c.len_utf8();
            let mut tail = text[start + len..].chars();
            let mut hit = true;
            for expected in &rest {
                match tail.next() {
                    Some(c) if same_ignoring_case(c, *expected) => len += c.len_utf8(),
                    _ => {
                        hit = false;
                        break;
                    }
                }
            }
            if hit {
                ranges.push(start..start + len);
                at = start + len;
            } else {
                at = start + c.len_utf8();
            }
        }
        Self { ranges }
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    pub fn range(&self, ix: usize) -> Option<&Range<usize>> {
        self.ranges.get(ix)
    }

    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// 包含 `byte` 的那处匹配。
    pub fn containing(&self, byte: usize) -> Option<usize> {
        self.ranges.iter().position(|r| r.contains(&byte))
    }

    /// 从 `from` 起往后（含正好从 `from` 开始的）的第一处；后面没有了就环回第一处。
    pub fn next_from(&self, from: usize) -> Option<usize> {
        if self.ranges.is_empty() {
            return None;
        }
        let ix = self.ranges.partition_point(|r| r.start < from);
        Some(if ix == self.ranges.len() { 0 } else { ix })
    }

    /// 严格在 `before` 之前开始的最后一处；前面没有了就环回最后一处。
    pub fn prev_before(&self, before: usize) -> Option<usize> {
        let ix = self.ranges.partition_point(|r| r.start < before);
        Some(if ix == 0 { self.ranges.len().checked_sub(1)? } else { ix - 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
        Matches::find(text, query, case_sensitive).ranges.iter().map(|r| (r.start, r.end)).collect()
    }

    #[test]
    fn literal_matches_are_sorted_and_do_not_overlap() {
        assert_eq!(find("aaaa", "aa", true), vec![(0, 2), (2, 4)]);
        assert_eq!(find("abab", "ab", true), vec![(0, 2), (2, 4)]);
        assert_eq!(find("hello", "l", true), vec![(2, 3), (3, 4)]);
        assert_eq!(find("hello", "z", true), vec![]);
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(Matches::find("hello", "", true).is_empty());
        assert!(Matches::find("", "", false).is_empty());
    }

    #[test]
    fn case_insensitive_keeps_original_byte_offsets() {
        // 中文每字 3 字节：位置必须还是原文里的字节
        assert_eq!(find("中文abc中文", "中文", false), vec![(0, 6), (9, 15)]);
        assert_eq!(find("Rust rust RUST", "rust", false), vec![(0, 4), (5, 9), (10, 14)]);
        assert_eq!(find("Rust rust RUST", "rust", true), vec![(5, 9)]);
    }

    #[test]
    fn folding_that_changes_length_still_maps_back() {
        // 开尔文符号（U+212A，3 字节）不区分大小写等于 k
        assert_eq!(find("\u{212A}k K", "k", false), vec![(0, 3), (3, 4), (5, 6)]);
        // 德语 ß 与 ss 不算相等：按字符逐个比，不做多字符展开
        assert_eq!(find("straße", "strasse", false), vec![]);
        assert_eq!(find("straße", "straße", false), vec![(0, 7)]);
    }

    /// 大文档上的匹配耗时。平时不跑：`cargo test --release --lib large_document -- --ignored --nocapture`。
    #[test]
    #[ignore = "性能基准，手动运行"]
    fn large_document_search_timing() {
        let Ok(text) = std::fs::read_to_string("benchmarks/large/large.md") else { return };
        for (query, case_sensitive) in [("the", true), ("the", false), ("Markdown", false), ("的", true), ("zz", false)] {
            let started = std::time::Instant::now();
            let matches = Matches::find(&text, query, case_sensitive);
            eprintln!("{:?} case_sensitive={case_sensitive}: {} 处, {:?}", query, matches.len(), started.elapsed());
        }
    }

    #[test]
    fn navigation_wraps_around() {
        let m = Matches::find("a b a b a", "a", true);
        assert_eq!(m.len(), 3);
        assert_eq!(m.next_from(0), Some(0));
        assert_eq!(m.next_from(1), Some(1));
        assert_eq!(m.next_from(8), Some(2));
        assert_eq!(m.next_from(100), Some(0));
        assert_eq!(m.prev_before(0), Some(2));
        assert_eq!(m.prev_before(4), Some(0));
        assert_eq!(m.prev_before(5), Some(1));
        assert_eq!(m.prev_before(8), Some(1));
        assert_eq!(m.containing(4), Some(1));
        assert_eq!(m.containing(1), None);
        let none = Matches::find("abc", "z", true);
        assert_eq!(none.next_from(0), None);
        assert_eq!(none.prev_before(0), None);
    }
}
