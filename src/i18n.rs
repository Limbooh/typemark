//! 界面语言。界面文字在代码里直接写中文，中文原文就是查找的键；英文译文在 `i18n` 的 `en` 模块里按原文查。
//!
//! - `tr!("中文")`：中文界面原样返回（`&'static str`），英文界面换成译文；括号里也可以是存着中文的常量。
//! - `tr!("共 {} 项", count)`：带参数。中文走 `format!`；英文的译文只认 `{}`、`{0}` 这两种占位（顺序可以和中文不一样）。
//! - 语言是进程级的一个全局值：启动时 `init` 按配置文件的 `language`（默认跟随系统）定下来，设置页里改了立即生效。
//!   没初始化过（测试里，或者没走 `init` 的调用路径）一律按中文算，不去读配置文件。
//! - 组件库自带的文字（设置页搜索框的占位符这些）有自己的语言设置，`set` 的时候一起换掉。

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::config;

mod en;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    ZhCn,
    En,
}

impl Locale {
    /// 配置文件和设置页里用的名字。
    pub fn code(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::En => "en",
        }
    }

    /// 认 `"zh-CN"`、`"zh_CN"`、`"en-US"` 这类写法，其余一律 `None`。
    pub fn parse(code: &str) -> Option<Self> {
        let tag = code.trim().to_ascii_lowercase().replace('_', "-");
        if tag.starts_with("zh") {
            Some(Self::ZhCn)
        } else if tag.starts_with("en") {
            Some(Self::En)
        } else {
            None
        }
    }
}

/// 配置文件里的设置：`"system"`（或不写）跟随系统，`"zh-CN"` / `"en"` 指定。
pub const SYSTEM: &str = "system";

const UNSET: u8 = u8::MAX;
static CURRENT: AtomicU8 = AtomicU8::new(UNSET);

pub fn current() -> Locale {
    match CURRENT.load(Ordering::Relaxed) {
        code if code == Locale::En as u8 => Locale::En,
        _ => Locale::ZhCn,
    }
}

/// 换语言，立即生效：之后取到的文字都是新语言的。已经画在界面上的文字要等界面重画。
pub fn set(locale: Locale) {
    CURRENT.store(locale as u8, Ordering::Relaxed);
    gpui_component::set_locale(locale.code());
}

/// 启动时调用一次（图形界面和命令行都是）：按配置文件定语言，没写就跟随系统。
pub fn init() {
    let locale = match cfg!(test) {
        // 库自己的单元测试断言的是中文，不去看机器上的配置和环境变量
        true => Locale::ZhCn,
        false => resolve(config::load().language.as_deref()),
    };
    set(locale);
}

pub fn resolve(setting: Option<&str>) -> Locale {
    setting.and_then(Locale::parse).unwrap_or_else(system_locale)
}

/// 按环境变量猜系统语言：`LANGUAGE` 的第一项，然后依次 `LC_ALL`、`LC_MESSAGES`、`LANG`。
/// 是中文就中文；别的语言里只有英文有译文，先按英文；一个都没设按中文。
fn system_locale() -> Locale {
    for name in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        let Some(value) = std::env::var_os(name) else { continue };
        let first = value.to_string_lossy().split([':', '.']).next().unwrap_or_default().trim().to_string();
        if first.is_empty() || first == "C" || first == "POSIX" {
            continue;
        }
        return Locale::parse(&first).unwrap_or(Locale::En);
    }
    system_locale_platform()
}

#[cfg(not(windows))]
fn system_locale_platform() -> Locale {
    Locale::ZhCn
}

/// Windows 上没有 `LANG` 这些环境变量，问系统当前用户的界面语言。
#[cfg(windows)]
fn system_locale_platform() -> Locale {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    // LANGID 的低十位是主语言，0x04 是中文
    if unsafe { GetUserDefaultUILanguage() } & 0x3FF == 0x04 { Locale::ZhCn } else { Locale::En }
}

static ENGLISH: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| en::ALL.iter().map(|&(zh, english)| (zh, english)).collect());

/// 英文界面下中文原文对应的译文；不是英文界面、或者这一句没有译文时返回 `None`，调用处照中文原样用。
#[inline]
pub fn lookup(zh: &'static str) -> Option<&'static str> {
    if current() != Locale::En {
        return None;
    }
    ENGLISH.get(zh).copied()
}

/// 不带参数的一句。
#[inline]
pub fn text(zh: &'static str) -> &'static str {
    lookup(zh).unwrap_or(zh)
}

/// 把译文里的 `{}` 按顺序换成参数，`{0}`、`{1}` 指定第几个；`{{`、`}}` 是字面的花括号。
pub fn format(pattern: &str, args: &[&dyn Display]) -> String {
    let mut out = String::with_capacity(pattern.len() + args.len() * 8);
    let mut rest = pattern;
    let mut next = 0;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("{{") {
            out.push('{');
            rest = &tail[2..];
        } else if tail.starts_with("}}") {
            out.push('}');
            rest = &tail[2..];
        } else if tail.starts_with('}') {
            out.push('}');
            rest = &tail[1..];
        } else {
            // 没配上右花括号的 `{` 当普通字符
            let Some(relative) = tail[1..].find('}') else {
                out.push('{');
                rest = &tail[1..];
                continue;
            };
            let slot = &tail[1..relative + 1];
            let index = if slot.is_empty() {
                let index = next;
                next += 1;
                index
            } else {
                slot.parse().unwrap_or(usize::MAX)
            };
            match args.get(index) {
                Some(arg) => out.push_str(&arg.to_string()),
                None => out.push_str("{?}"),
            }
            rest = &tail[relative + 2..];
        }
    }
    out.push_str(rest);
    out
}

/// 取一句界面文字。中文原样返回，英文换成译文；第二个参数起是 `format!` 的参数（只写位置参数）。
#[macro_export]
macro_rules! tr {
    ($zh:expr) => {
        $crate::i18n::text($zh)
    };
    ($zh:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::lookup($zh) {
            ::core::option::Option::Some(english) => $crate::i18n::format(english, &[$(&$arg as &dyn ::core::fmt::Display),*]),
            ::core::option::Option::None => ::std::format!($zh $(, $arg)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_names_are_recognised() {
        assert_eq!(Locale::parse("zh-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh_CN.UTF-8"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("zh-Hans"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse("en"), Some(Locale::En));
        assert_eq!(Locale::parse("en_US"), Some(Locale::En));
        assert_eq!(Locale::parse("system"), None);
        assert_eq!(Locale::parse(""), None);
        assert_eq!(resolve(Some("en")), Locale::En);
        assert_eq!(resolve(Some("zh-CN")), Locale::ZhCn);
        assert_eq!(Locale::En.code(), "en");
        assert_eq!(Locale::ZhCn.code(), "zh-CN");
    }

    #[test]
    fn pattern_placeholders_follow_order_or_index() {
        let show = |args: &[&dyn Display]| format("{} of {}", args);
        assert_eq!(show(&[&3, &10]), "3 of 10");
        assert_eq!(format("{1} before {0} and {1}", &[&"a", &"b"]), "b before a and b");
        assert_eq!(format("no slots", &[]), "no slots");
        assert_eq!(format("{{}} {}}}", &[&1]), "{} 1}");
        assert_eq!(format("{5}", &[&1]), "{?}");
        assert_eq!(format("trailing {", &[]), "trailing {");
    }

    #[test]
    fn chinese_is_returned_as_is_without_a_translation() {
        assert_eq!(current(), Locale::ZhCn, "没初始化过按中文算");
        assert_eq!(lookup("设置"), None);
        assert_eq!(text("设置"), "设置");
        assert_eq!(tr!("共 {} 项", 3), "共 3 项");
        assert_eq!(tr!("共 {} 项 {}", 3, "x"), "共 3 项 x");
        assert_eq!(tr!("没有参数"), "没有参数");
    }

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    /// 从 `text[at..]` 读一个字符串字面量：`"…"`（认 `\` 转义，可以跨行），或者 `r"…"`、`r#"…"#`。
    /// 返回整个字面量和它后面一个字符的偏移。
    fn string_literal(text: &str, at: usize) -> Option<(&str, usize)> {
        let rest = text.get(at..)?;
        if let Some(after_r) = rest.strip_prefix('r') {
            let hashes = after_r.chars().take_while(|c| *c == '#').count();
            let close = format!("\"{}", "#".repeat(hashes));
            if !after_r[hashes..].starts_with('"') {
                return None;
            }
            // `end` 是收尾引号在 `rest` 里的位置
            let end = after_r[hashes + 1..].find(&close)? + hashes + 2;
            return Some((&rest[..end + close.len()], end + close.len()));
        }
        if !rest.starts_with('"') {
            return None;
        }
        let mut chars = rest.char_indices().skip(1);
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => return Some((&rest[..at + 1], at + 1)),
                _ => {}
            }
        }
        None
    }

    /// 字面量的值：处理转义；行尾的反斜杠连着下一行开头的空白一起吞掉。
    fn unescape(literal: &str) -> String {
        if let Some(after_r) = literal.strip_prefix('r') {
            let hashes = after_r.chars().take_while(|c| *c == '#').count();
            if !literal.ends_with(&format!("\"{}", "#".repeat(hashes))) { eprintln!("ODD {literal:?}"); return literal.to_string(); }
            return literal[hashes + 2..literal.len() - 1 - hashes].to_string();
        }
        let mut out = String::new();
        let mut chars = literal[1..literal.len() - 1].chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('0') => out.push('\0'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('\'') => out.push('\''),
                Some('u') => {
                    let hex: String = chars.by_ref().take_while(|c| *c != '}').collect();
                    if let Some(c) = u32::from_str_radix(hex.trim_start_matches('{'), 16).ok().and_then(char::from_u32) {
                        out.push(c);
                    }
                }
                Some('\n') => {
                    while chars.next_if(|c| c.is_whitespace()).is_some() {}
                }
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }

    /// 占位符是不是只有 `{}` 和 `{n}`。
    fn plain_slots(text: &str) -> bool {
        let mut rest = text;
        while let Some(at) = rest.find('{') {
            if rest[at..].starts_with("{{") {
                rest = &rest[at + 2..];
                continue;
            }
            let Some(end) = rest[at + 1..].find('}') else { return false };
            if !rest[at + 1..at + 1 + end].chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            rest = &rest[at + end + 2..];
        }
        true
    }

    /// 把注释换成空格（换行保留，长度可以变）：字符串里的 `//` 不算注释，多行的字符串字面量也认得。
    fn strip_comments(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '"' => {
                    out.push(c);
                    while let Some(&next) = chars.peek() {
                        chars.next();
                        out.push(next);
                        if next == '\\' {
                            if let Some(&escaped) = chars.peek() {
                                chars.next();
                                out.push(escaped);
                            }
                        } else if next == '"' {
                            break;
                        }
                    }
                }
                'r' if raw_string_ahead(&chars) => {
                    out.push('r');
                    let hashes = (&mut chars).take_while(|c| *c == '#').count();
                    out.extend(std::iter::repeat_n('#', hashes));
                    let close = format!("\"{}", "#".repeat(hashes));
                    let mut tail = String::new();
                    for c in chars.by_ref() {
                        out.push(c);
                        tail.push(c);
                        if tail.chars().count() > close.chars().count() {
                            tail.remove(0);
                        }
                        if tail == close {
                            break;
                        }
                    }
                }
                '/' if chars.peek() == Some(&'/') => {
                    while let Some(&next) = chars.peek() {
                        if next == '\n' {
                            break;
                        }
                        chars.next();
                        out.push(' ');
                    }
                }
                _ => out.push(c),
            }
        }
        out
    }

    /// `r` 后面是不是紧跟着原始字符串的开头（若干个 `#` 加一个引号）；只看，不消费。
    fn raw_string_ahead(chars: &std::iter::Peekable<std::str::Chars<'_>>) -> bool {
        let mut look = chars.clone();
        look.by_ref().take_while(|c| *c == '#').count();
        look.next() == Some('"')
    }

    /// 一个文件里 `const` / `static` 存着的字符串（字面量可以跨行）。
    fn string_constants(text: &str) -> HashMap<&'static str, &'static str> {
        let mut constants = HashMap::new();
        let mut offset = 0;
        loop {
            let rest = &text[offset..];
            let next = [rest.find("const "), rest.find("static ")].into_iter().flatten().min();
            let Some(relative) = next else { break };
            let at = offset + relative;
            let after = &text[at + "const ".len()..];
            let name: usize = after.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').map(char::len_utf8).sum();
            let tail = after[name..].trim_start();
            if name > 0 && tail.starts_with(':') && let Some((_, value)) = tail.split_once('=') {
                let at_value = value.len() - value.trim_start().len();
                if let Some((literal, _)) = string_literal(value, at_value) {
                    let text = unescape(literal);
                    if !text.is_ascii() && plain_slots(&text) {
                        constants.insert(leak(after[..name].to_string()), leak(text));
                    }
                }
            }
            offset = at + "const ".len();
        }
        constants
    }

    /// 所有 `tr!(` 的第一个参数：字符串字面量的值，或者常量名（交给调用方去查）。
    fn tr_sources(text: &str, constants: &HashMap<&'static str, &'static str>, out: &mut Vec<(String, bool)>) {
        let mut offset = 0;
        while let Some(at) = text[offset..].find("tr!(") {
            let start = offset + at + 4;
            let tail = text[start..].trim_start();
            let at_arg = text[start..].len() - tail.len();
            let (source, known) = match string_literal(&text[start..], at_arg) {
                Some((literal, _)) => (unescape(literal), true),
                None => {
                    let name: String = tail.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                    // 是常量就跟着查它的值；`tr!(x.label)`、局部变量这类运行时才算得出来的表达式查不了，跳过
                    match constants.get(name.as_str()) {
                        Some(value) => (value.to_string(), true),
                        None => (String::new(), true),
                    }
                }
            };
            out.push((source, known));
            offset = start;
        }
    }

    fn source_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "i18n") {
                    source_files(&path, out);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") && path.file_stem().is_some_and(|stem| stem != "i18n") {
                // 这个模块自己的测试里故意用了没有译文的中文
                out.push(path);
            }
        }
    }

    #[test]
    fn every_translated_string_has_an_english_entry() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        source_files(&root, &mut files);
        files.sort();
        let mut missing = Vec::new();
        let mut bad_slots = Vec::new();
        let mut checked = 0;
        for file in &files {
            let text = leak(strip_comments(&std::fs::read_to_string(file).unwrap()));
            let constants = string_constants(text);
            let mut sources = Vec::new();
            tr_sources(text, &constants, &mut sources);
            for (source, _) in sources {
                if source.is_ascii() {
                    continue;
                }
                checked += 1;
                let shown = format!("{}：{source:?}", file.display());
                if !plain_slots(&source) {
                    bad_slots.push(format!("{shown} 的占位符只能用 {{}} 和 {{0}}"));
                }
                if !ENGLISH.contains_key(source.as_str()) {
                    missing.push(shown);
                }
            }
        }
        assert!(checked > 300, "扫描应该找到几百处 tr!，现在只有 {checked} 处");
        assert!(bad_slots.is_empty(), "写法不对：\n{}", bad_slots.join("\n"));
        assert!(missing.is_empty(), "这些中文还没有英文译文：\n{}", missing.join("\n"));
    }

    #[test]
    fn english_table_has_no_conflicts_and_is_english() {
        let mut seen = HashMap::new();
        for &(zh, english) in en::ALL.iter() {
            assert!(!zh.is_ascii(), "键应该是中文原文（至少带着全角标点）：{zh:?}");
            assert!(!english.trim().is_empty(), "{zh:?} 的译文是空的");
            assert!(!english.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)), "{zh:?} 的译文里还有汉字：{english:?}");
            if let Some(before) = seen.insert(zh, english) {
                assert_eq!(before, english, "{zh:?} 有两条译文不一样：{before:?} / {english:?}");
            }
        }
        assert_eq!(ENGLISH.len(), seen.len(), "表里有重复的键");
    }
}
