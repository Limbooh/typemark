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
    set(resolve(config::load().language.as_deref()));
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

    /// 源码里一处 `tr!(`：括号里是字符串字面量，或者一个存着中文的常量名。
    struct Call<'a> {
        literal: Option<&'a str>,
        name: Option<&'a str>,
    }

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    fn has_chinese(text: &str) -> bool {
        text.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
    }

    /// 从 `text[at..]` 读一个字符串字面量（`"…"`，或者 `r"…"`、`r#"…"#`），返回整个字面量和它后面一个字符的偏移。
    fn string_literal(text: &str, at: usize) -> Option<(&str, usize)> {
        let rest = text.get(at..)?;
        let (skip, close) = if rest.starts_with('"') {
            (1, "\"".to_string())
        } else if rest.starts_with('r') {
            let hashes = rest[1..].chars().take_while(|c| *c == '#').count();
            if !rest[1 + hashes..].starts_with('"') {
                return None;
            }
            (hashes + 2, format!("\"{}", "#".repeat(hashes)))
        } else {
            return None;
        };
        let end = rest[skip..].find(&close)? + skip;
        Some((&rest[..end + close.len()], end + close.len()))
    }

    /// 字面量的值：处理转义；行尾的反斜杠连着下一行开头的空白一起吞掉。
    fn unescape(literal: &str) -> String {
        if literal.len() < 2 {
            return literal.to_string();
        }
        if literal.starts_with('r') {
            let hashes = literal.chars().take_while(|c| *c == '#').count();
            return literal[1 + hashes..literal.len() - 1 - hashes].to_string();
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
                    for _ in chars.by_ref().take_while(|c| c.is_whitespace()) {}
                }
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }

    /// 找出一行里所有 `tr!(` 的第一个参数。
    fn calls_on_line(line: &'static str, out: &mut Vec<Call<'static>>) {
        let mut offset = 0;
        while let Some(at) = line[offset..].find("tr!(") {
            let tail = &line[offset + at + 4..];
            let arg_at = tail.len() - tail.trim_start().len();
            if let Some((literal, _)) = string_literal(tail, arg_at) {
                out.push(Call { literal: Some(literal), name: None });
            } else {
                let width = tail[arg_at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').map(char::len_utf8).sum::<usize>();
                let name = &tail[arg_at..arg_at + width];
                out.push(Call { literal: None, name: (!name.is_empty()).then_some(name) });
            }
            offset += at + 4;
        }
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

    /// 一个文件里 `const` / `static` 存着的字符串。
    fn string_constants(text: &'static str) -> HashMap<&'static str, &'static str> {
        let mut constants = HashMap::new();
        for line in text.lines() {
            let head = line.trim_start();
            let Some(after) = head.strip_prefix("const ").or_else(|| head.strip_prefix("static ")) else { continue };
            let Some((name, value)) = after.split_once('=') else { continue };
            let name = name.split(':').next().unwrap_or("").trim();
            let value_at = value.len() - value.trim_start().len();
            let Some((literal, _)) = string_literal(value, value_at) else { continue };
            let text = unescape(literal);
            if !name.is_empty() && has_chinese(&text) && plain_slots(&text) {
                constants.insert(leak(name.to_string()), leak(text));
            }
        }
        constants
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
        for file in &files {
            let text = leak(std::fs::read_to_string(file).unwrap());
            let constants = string_constants(text);
            let mut calls = Vec::new();
            for line in text.lines().filter(|line| !line.trim_start().starts_with("//")) {
                calls_on_line(leak(line.to_string()), &mut calls);
            }
            for call in calls {
                let source = match (call.literal, call.name) {
                    (Some(literal), _) => unescape(literal),
                    (None, Some(name)) => constants.get(name).map(|value| value.to_string()).unwrap_or_default(),
                    _ => String::new(),
                };
                if !has_chinese(&source) {
                    continue;
                }
                let shown = format!("{}：{source:?}", file.display());
                if !plain_slots(&source) {
                    bad_slots.push(format!("{shown} 的占位符只能用 {{}} 和 {{0}}"));
                }
                if !ENGLISH.contains_key(source.as_str()) {
                    missing.push(shown);
                }
            }
        }
        assert!(bad_slots.is_empty(), "占位符写法不对：\n{}", bad_slots.join("\n"));
        assert!(missing.is_empty(), "这些中文还没有英文译文：\n{}", missing.join("\n"));
    }

    #[test]
    fn english_table_has_no_conflicts_and_is_english() {
        let mut seen = HashMap::new();
        for &(zh, english) in en::ALL.iter() {
            assert!(zh.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)), "键应该是中文原文：{zh:?}");
            assert!(!english.trim().is_empty(), "{zh:?} 的译文是空的");
            assert!(!english.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)), "{zh:?} 的译文里还有汉字：{english:?}");
            if let Some(before) = seen.insert(zh, english) {
                assert_eq!(before, english, "{zh:?} 有两条译文不一样：{before:?} / {english:?}");
            }
        }
        assert_eq!(ENGLISH.len(), seen.len(), "表里有重复的键");
    }
}
