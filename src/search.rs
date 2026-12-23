//! 文档内查找：在源码文本里找出关键词的全部出现位置（字节区间）。
//!
//! 字面量与正则两种模式共用一套结果，全词与区分大小写是共同开关；匹配互不重叠、从左到右。
//! 不区分大小写时字面量逐字符比较小写形式，正则交给 `regex`（依赖树里已有，gpui-component
//! 在用，共用版本不增体积），位置始终取原文字节，开尔文符号（U+212A）这类折叠后长度会变的
//! 字符也不会把偏移带歪。

use std::ops::Range;

/// 查找结果：按出现顺序排列、互不重叠的源码字节区间。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matches {
    ranges: Vec<Range<usize>>,
}

/// 查找的开关。区分大小写、全词对两种模式都生效；正则开着时关键词按正则解析。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Query {
    pub case_sensitive: bool,
    /// 全词：匹配两端都不挨着词字符（字母、数字、下划线，同 `editor::is_word_char`）。
    pub whole_word: bool,
    pub regex: bool,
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
    /// 正则写错时返回 `Err`（给用户看的原因），此时没有匹配。
    pub fn find(text: &str, query: &str, options: Query) -> Result<Self, String> {
        let mut ranges = match query.is_empty() {
            true => Vec::new(),
            false if options.regex => regex_ranges(text, query, options.case_sensitive)?,
            false => literal_ranges(text, query, options.case_sensitive),
        };
        if options.whole_word {
            // 全词 = 两端都不挨着词字符。开头或结尾本身不是词字符的模式(如 "!ab")也按两端算,
            // 与 VS Code 字面量模式的全词一致
            let word_at = |at: usize| text[at..].chars().next().is_some_and(crate::editor::is_word_char);
            let word_before = |at: usize| text[..at].chars().next_back().is_some_and(crate::editor::is_word_char);
            ranges.retain(|r| (r.start == 0 || !word_before(r.start)) && (r.end >= text.len() || !word_at(r.end)));
        }
        Ok(Self { ranges })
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

/// 字面量模式的全部出现（互不重叠、从左到右）。
fn literal_ranges(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    if case_sensitive {
        let mut at = 0;
        while let Some(off) = text[at..].find(query) {
            ranges.push(at + off..at + off + query.len());
            at += off + query.len();
        }
        return ranges;
    }

    let mut chars = query.chars();
    let Some(first) = chars.next() else { return ranges };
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
    ranges
}

/// 正则模式的全部出现。空匹配（`a*` 这类）不算，免得高亮与替换错乱。
fn regex_ranges(text: &str, query: &str, case_sensitive: bool) -> Result<Vec<Range<usize>>, String> {
    let re = regex::RegexBuilder::new(query).case_insensitive(!case_sensitive).size_limit(10 * (1 << 20)).build()
        .map_err(|err| {
            // 报错带出第一行(错误位置示意是多行的),用户知道哪里写错了就够
            err.to_string().lines().next().unwrap_or("正则解析失败").to_string()
        })?;
    Ok(re.find_iter(text).filter(|m| !m.is_empty()).map(|m| m.start()..m.end()).collect())
}

/// 把替换模板展开成实际的替换文本：正则模式下 `$0`..`$9` 是捕获组（`regex` 的 `Captures::expand`
/// 同一套语法，`$$` 是字面的 `$`）；字面量模式原样返回。
pub fn expand_replacement(template: &str, captures: Option<&regex::Captures<'_>>) -> String {
    match captures {
        Some(captures) => {
            let mut out = String::new();
            captures.expand(template, &mut out);
            out
        }
        None => template.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, query: &str, options: Query) -> Vec<(usize, usize)> {
        Matches::find(text, query, options).unwrap().ranges.iter().map(|r| (r.start, r.end)).collect()
    }

    fn find_str(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
        find(text, query, Query { case_sensitive, ..Query::default() })
    }

    #[test]
    fn literal_matches_are_sorted_and_do_not_overlap() {
        assert_eq!(find_str("aaaa", "aa", true), vec![(0, 2), (2, 4)]);
        assert_eq!(find_str("abab", "ab", true), vec![(0, 2), (2, 4)]);
        assert_eq!(find_str("hello", "l", true), vec![(2, 3), (3, 4)]);
        assert_eq!(find_str("hello", "z", true), vec![]);
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(Matches::find("hello", "", Query::default()).unwrap().is_empty());
        assert!(Matches::find("", "", Query::default()).unwrap().is_empty());
    }

    #[test]
    fn case_insensitive_keeps_original_byte_offsets() {
        // 中文每字 3 字节：位置必须还是原文里的字节
        assert_eq!(find_str("中文abc中文", "中文", false), vec![(0, 6), (9, 15)]);
        assert_eq!(find_str("Rust rust RUST", "rust", false), vec![(0, 4), (5, 9), (10, 14)]);
        assert_eq!(find_str("Rust rust RUST", "rust", true), vec![(5, 9)]);
    }

    #[test]
    fn folding_that_changes_length_still_maps_back() {
        // 开尔文符号（U+212A，3 字节）不区分大小写等于 k
        assert_eq!(find_str("\u{212A}k K", "k", false), vec![(0, 3), (3, 4), (5, 6)]);
        // 德语 ß 与 ss 不算相等：按字符逐个比，不做多字符展开
        assert_eq!(find_str("straße", "strasse", false), vec![]);
        assert_eq!(find_str("straße", "straße", false), vec![(0, 7)]);
    }

    #[test]
    fn regex_mode_finds_matches() {
        let options = Query { regex: true, ..Query::default() };
        assert_eq!(find("a1b22c333", r"b\d+", options), vec![(2, 5)]);
        // 不区分大小写由开关给
        let insensitive = Query { regex: true, case_sensitive: false, ..Query::default() };
        assert_eq!(find("Abc abc", "ABC", insensitive), vec![(0, 3), (4, 7)]);
        // 空匹配不算:a* 在每个字母前都零宽命中,只留非空的
        assert_eq!(find("aa", "a*", options), vec![(0, 2)]);
        // 分组替换
        let re = regex::Regex::new(r"(\w+)-(\w+)").unwrap();
        let caps = re.captures("foo-bar").unwrap();
        assert_eq!(expand_replacement("${2}_$1", Some(&caps)), "bar_foo", "边界跟字母粘连时用 ${{2}} 写法");
        assert_eq!(expand_replacement("纯文字", None), "纯文字");
        // 写错的正则报原因
        let message = Matches::find("abc", "a(", options).unwrap_err();
        assert!(!message.is_empty());
    }

    #[test]
    fn whole_word_keeps_only_standalone_matches() {
        let options = Query { whole_word: true, ..Query::default() };
        assert_eq!(find("rust rustworthy trust rust", "rust", options), vec![(0, 4), (22, 26)]);
        // 词字符按 Unicode 字母数字算(汉字也是词字符):两个"中文"紧挨着,中间没有词边界,
        // 全词模式一处都不剩(与 VS Code 用 \b 的行为一致)
        assert_eq!(find("中文中文", "中文", options), vec![]);
        // 与正则共用
        let options = Query { whole_word: true, regex: true, ..Query::default() };
        assert_eq!(find("cat concatenate cat", r"cat", options), vec![(0, 3), (16, 19)]);
    }

    /// 大文档上的匹配耗时。平时不跑：`cargo test --release --lib large_document -- --ignored --nocapture`。
    #[test]
    #[ignore = "性能基准，手动运行"]
    fn large_document_search_timing() {
        let Ok(text) = std::fs::read_to_string("benchmarks/large/large.md") else { return };
        for (query, case_sensitive) in [("the", true), ("the", false), ("Markdown", false), ("的", true), ("zz", false)] {
            let started = std::time::Instant::now();
            let matches =
                Matches::find(&text, query, Query { case_sensitive, ..Query::default() }).unwrap();
            eprintln!("{:?} case_sensitive={case_sensitive}: {} 处, {:?}", query, matches.len(), started.elapsed());
        }
    }

    #[test]
    fn navigation_wraps_around() {
        let m = Matches::find("a b a b a", "a", Query::default()).unwrap();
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
        let none = Matches::find("abc", "z", Query::default()).unwrap();
        assert_eq!(none.next_from(0), None);
        assert_eq!(none.prev_before(0), None);
    }
}
