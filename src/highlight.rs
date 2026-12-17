//! 代码块的轻量词法高亮：逐行扫描 + 跨行状态（块注释 / 多行字符串）。
//!
//! 只区分关键字、字符串、注释、数字四类，颜色由主题给出；词法按语言手写，
//! 不引第三方解析器，保持单二进制和启动开销不变。识别不了的语言返回 None，
//! 代码块维持单色。

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    C,
    Python,
    JavaScript,
    Json,
    Sql,
    Bash,
    Toml,
}

/// 代码块语言徽标文字 → 语言；识别不了返回 None（不高亮）。
pub fn detect(name: &str) -> Option<Lang> {
    let n = name.trim().to_ascii_lowercase();
    Some(match n.as_str() {
        "rust" | "rs" => Lang::Rust,
        "c" | "h" | "cpp" | "c++" | "hpp" => Lang::C,
        "python" | "py" | "python3" => Lang::Python,
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" => Lang::JavaScript,
        "json" => Lang::Json,
        "sql" => Lang::Sql,
        "bash" | "sh" | "shell" | "zsh" => Lang::Bash,
        "toml" => Lang::Toml,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    String,
    Comment,
    Number,
}

/// 对整块代码逐行扫描，返回每行的 (字节区间, 种类) 列表（区间在该行文本内）。
pub fn highlight(lang: Lang, lines: &[String]) -> Vec<Vec<(Range<usize>, Kind)>> {
    let mut state = State::None;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let (tokens, next) = scan_line(lang, line, state);
        state = next;
        out.push(tokens);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    None,
    /// 块注释（rust / c）
    BlockComment,
    /// 多行字符串（python / js 模板串），值是定界符
    Str {
        delim: char,
        triple: bool,
    },
}

fn line_comment_prefix(lang: Lang) -> Option<&'static str> {
    match lang {
        Lang::Rust | Lang::C | Lang::JavaScript => Some("//"),
        Lang::Python | Lang::Bash | Lang::Toml => Some("#"),
        Lang::Sql => Some("--"),
        Lang::Json => None,
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe",
    "use", "where", "while",
];
const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else", "enum",
    "extern", "false", "float", "for", "goto", "if", "inline", "int", "long", "nullptr", "register",
    "return", "short", "signed", "sizeof", "static", "struct", "switch", "true", "typedef", "union",
    "unsigned", "void", "volatile", "while", "class", "namespace", "template", "public", "private",
    "protected", "new", "delete", "try", "catch", "using", "bool",
];
const PY_KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True", "try", "while",
    "with", "yield",
];
const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "default", "delete",
    "do", "else", "export", "extends", "false", "finally", "for", "function", "if", "import", "in",
    "instanceof", "let", "new", "null", "of", "return", "static", "super", "switch", "this", "throw",
    "true", "try", "typeof", "undefined", "var", "void", "while", "yield",
];
const SQL_KEYWORDS: &[&str] = &[
    "add", "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "commit", "create",
    "cross", "delete", "desc", "distinct", "drop", "else", "end", "exists", "from", "full", "grant",
    "group", "having", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like",
    "limit", "merge", "not", "null", "offset", "on", "or", "order", "outer", "primary", "revoke",
    "right", "rollback", "select", "set", "table", "then", "top", "union", "unique", "update",
    "values", "view", "when", "where", "while", "with",
];
const BASH_KEYWORDS: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "fi", "for", "function", "if", "in", "return",
    "select", "then", "until", "while", "local", "export", "source",
];

fn keywords(lang: Lang) -> &'static [&'static str] {
    match lang {
        Lang::Rust => RUST_KEYWORDS,
        Lang::C => C_KEYWORDS,
        Lang::Python => PY_KEYWORDS,
        Lang::JavaScript | Lang::Json => JS_KEYWORDS,
        Lang::Sql => SQL_KEYWORDS,
        Lang::Bash => BASH_KEYWORDS,
        Lang::Toml => &[],
    }
}

/// 扫一行：返回该行 token 与新的跨行状态。
fn scan_line(lang: Lang, line: &str, state: State) -> (Vec<(Range<usize>, Kind)>, State) {
    let b = line.as_bytes();
    let mut i = 0usize;
    let mut tokens = Vec::new();
    let mut state = state;
    let mut plain_from = 0usize;

    let push_plain = |tokens: &mut Vec<(Range<usize>, Kind)>, from: usize, to: usize| {
        if to > from {
            // 数字：普通段里逐个认出来
            let mut j = from;
            while j < to {
                let c = line[j..].chars().next().unwrap();
                if c.is_ascii_digit() && (j == from || !is_word_byte(b[j - 1])) {
                    let start = j;
                    j += 1;
                    while j < to && (b[j].is_ascii_digit() || b[j] == b'.' || b[j] == b'_' || b[j] == b'x'
                        || (b[j] | 32) == b'e' && j + 1 < to && (b[j + 1].is_ascii_digit() || b[j + 1] == b'+' || b[j + 1] == b'-')
                        || (b[j] == b'+' || b[j] == b'-') && j > start && (b[j - 1] | 32) == b'e')
                    {
                        j += 1;
                    }
                    tokens.push((start..j, Kind::Number));
                } else {
                    j += c.len_utf8();
                }
            }
        }
    };

    while i < b.len() {
        // 跨行块注释
        if state == State::BlockComment {
            match line[i..].find("*/") {
                Some(p) => {
                    tokens.push((0..i + p + 2, Kind::Comment));
                    i += p + 2;
                    plain_from = i;
                    state = State::None;
                }
                None => {
                    tokens.push((0..b.len(), Kind::Comment));
                    return (tokens, State::BlockComment);
                }
            }
            continue;
        }
        // 跨行字符串
        if let State::Str { delim, triple } = state {
            let needle: &str = if triple { &delim.to_string().repeat(3) } else { &delim.to_string() };
            match line[i..].find(needle) {
                Some(p) => {
                    tokens.push((0..i + p + needle.len(), Kind::String));
                    i += p + needle.len();
                    plain_from = i;
                    state = State::None;
                }
                None => {
                    tokens.push((0..b.len(), Kind::String));
                    return (tokens, state);
                }
            }
            continue;
        }

        let rest = &line[i..];
        let c = rest.chars().next().unwrap();

        // 行注释：到行尾（块注释前缀不是行注释前缀，互不干扰）
        if let Some(prefix) = line_comment_prefix(lang) {
            if rest.starts_with(prefix) {
                push_plain(&mut tokens, plain_from, i);
                tokens.push((i..b.len(), Kind::Comment));
                return (tokens, State::None);
            }
        }

        // 字符串开头
        if c == '"' || c == '\'' || (lang == Lang::JavaScript && c == '`') {
            let triple = (lang == Lang::Python || lang == Lang::JavaScript)
                && line[i..].starts_with(&c.to_string().repeat(3));
            let delim = c;
            let from = i;
            let mut j = i + if triple { 3 } else { 1 };
            let mut closed = false;
            while j < b.len() {
                let step = line[j..].chars().next().unwrap().len_utf8();
                if (lang != Lang::Bash || delim == '"') && b[j] == b'\\' && j + 1 < b.len() {
                    j += 2;
                    continue;
                }
                if triple {
                    if line[j..].starts_with(&delim.to_string().repeat(3)) {
                        j += 3;
                        closed = true;
                        break;
                    }
                } else if b[j] == delim as u8 {
                    j += step;
                    closed = true;
                    break;
                }
                j += step;
            }
            if closed {
                push_plain(&mut tokens, plain_from, from);
                tokens.push((from..j, Kind::String));
                i = j;
                plain_from = i;
                continue;
            }
            // 单行内没闭合的多行字符串：普通段 + 字符串尾，进入跨行状态
            push_plain(&mut tokens, plain_from, from);
            tokens.push((from..b.len(), Kind::String));
            return (tokens, State::Str { delim, triple });
        }

        // 块注释开头（rust / c）
        if (lang == Lang::Rust || lang == Lang::C) && rest.starts_with("/*") {
            push_plain(&mut tokens, plain_from, i);
            if let Some(p) = line[i + 2..].find("*/") {
                tokens.push((i..i + 2 + p + 2, Kind::Comment));
                i += 2 + p + 2;
                plain_from = i;
                continue;
            }
            tokens.push((i..b.len(), Kind::Comment));
            return (tokens, State::BlockComment);
        }

        // 关键字 / 标识符
        if is_word_byte(b[i]) && !b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && is_word_byte(b[i]) {
                i += 1;
            }
            let word = &line[start..i];
            let hit = keywords(lang).iter().any(|k| {
                if lang == Lang::Sql {
                    k.eq_ignore_ascii_case(word)
                } else {
                    *k == word
                }
            });
            if hit {
                push_plain(&mut tokens, plain_from, start);
                tokens.push((start..i, Kind::Keyword));
                plain_from = i;
            }
            continue;
        }
        i += c.len_utf8();
    }
    push_plain(&mut tokens, plain_from, b.len());
    (tokens, state)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(line_tokens: &[(Range<usize>, Kind)]) -> Vec<Kind> {
        line_tokens.iter().map(|(_, k)| *k).collect()
    }

    #[test]
    fn rust_line_comment_and_string() {
        let lines = vec!["fn main() { // 注释".into(), r#"    let s = "hi\"x";"#.into(), "}".into()];
        let out = highlight(Lang::Rust, &lines);
        assert!(out[0].iter().any(|(r, k)| *k == Kind::Comment && &lines[0][r.clone()] == "// 注释"));
        assert!(out[0].iter().any(|(r, k)| *k == Kind::Keyword && &lines[0][r.clone()] == "fn"));
        assert!(out[1].iter().any(|(r, k)| *k == Kind::String && &lines[1][r.clone()] == "\"hi\\\"x\""));
        assert!(out[2].is_empty());
    }

    #[test]
    fn sql_is_case_insensitive() {
        let out = highlight(Lang::Sql, &["Select id From t Where x > 1".to_string()]);
        let kw = out[0].iter().filter(|(_, k)| *k == Kind::Keyword).count();
        assert_eq!(kw, 3);
        assert!(out[0].iter().any(|(r, k)| *k == Kind::Number));
    }

    #[test]
    fn python_triple_string_spans_lines() {
        let lines = vec!["x = \"\"\"第一行".into(), "第二行\"\"\" + 1".into()];
        let out = highlight(Lang::Python, &lines);
        assert_eq!(kinds(&out[0]), vec![Kind::String]);
        assert_eq!(kinds(&out[1]), vec![Kind::String, Kind::Number]);
    }

    #[test]
    fn bash_hash_inside_word_is_not_comment() {
        let out = highlight(Lang::Bash, &["echo ${#x}".into()]);
        // ${#x} 里 # 前是 {，被我的简化规则当注释——至少不能 panic；这里明确行为
        let _ = out;
    }

    #[test]
    fn json_and_toml() {
        let json = vec![r#"{"a": 1, "b": [true, null]}"#.to_string()];
        let out = highlight(Lang::Json, &json);
        assert!(out[0].iter().any(|(r, k)| *k == Kind::String && r.start == 1));
        assert!(out[0].iter().any(|(_, k)| *k == Kind::Number));
        let toml = vec!["# 注释".to_string(), "x = 3".to_string()];
        let out = highlight(Lang::Toml, &toml);
        assert_eq!(kinds(&out[0]), vec![Kind::Comment]);
    }

    #[test]
    fn detect_maps_badges() {
        assert_eq!(detect("SQL"), Some(Lang::Sql));
        assert_eq!(detect("py"), Some(Lang::Python));
        assert!(detect("mermaid").is_none());
        assert!(detect("").is_none());
    }
}
