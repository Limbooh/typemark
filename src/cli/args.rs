//! 命令行参数的解析：子命令后面是选项和位置参数。选项写成 `--name 值`、`--name=值`、`-n 值` 或 `-n=值`；
//! 开关可以连着写（`-fh`）；`--` 之后的都当位置参数。

use std::collections::{BTreeMap, BTreeSet};

use crate::tr;

/// 一个选项的定义。
pub struct Spec {
    pub name: &'static str,
    pub short: Option<char>,
    /// 带值的选项写值的占位说明；开关写 None。
    pub value: Option<&'static str>,
    pub help: &'static str,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub positional: Vec<String>,
    values: BTreeMap<&'static str, Vec<String>>,
    switches: BTreeSet<&'static str>,
}

impl Parsed {
    pub fn is_set(&self, name: &str) -> bool {
        self.switches.contains(name) || self.values.contains_key(name)
    }

    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).and_then(|values| values.first()).map(String::as_str)
    }

    pub fn values(&self, name: &str) -> Vec<&str> {
        self.values.get(name).map(|values| values.iter().map(String::as_str).collect()).unwrap_or_default()
    }

    /// 带值的选项按数字读，范围外的报错。
    pub fn number(&self, name: &str, min: f64, max: f64) -> Result<Option<f64>, String> {
        let Some(text) = self.value(name) else { return Ok(None) };
        let value: f64 = text.trim().parse().map_err(|_| tr!("--{} 要写数字：{}", name, text))?;
        if !(min..=max).contains(&value) {
            return Err(tr!("--{} 要在 {} 到 {} 之间：{}", name, min, max, text));
        }
        Ok(Some(value))
    }
}

pub fn parse(args: &[String], specs: &'static [Spec]) -> Result<Parsed, String> {
    let mut parsed = Parsed::default();
    let mut only_positional = false;
    let mut index = 0;
    while let Some(arg) = args.get(index) {
        index += 1;
        if only_positional || !arg.starts_with('-') || arg == "-" {
            parsed.positional.push(arg.clone());
            continue;
        }
        if arg == "--" {
            only_positional = true;
            continue;
        }
        let mut switches: Vec<&'static str> = Vec::new();
        let mut valued: Option<(&'static Spec, String)> = None;
        if let Some(long) = arg.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (long, None),
            };
            match specs.iter().find(|spec| spec.name == name) {
                Some(spec) => assign(spec, inline, args, &mut index, &mut switches, &mut valued)?,
                None => return Err(tr!("未知的选项：{}", arg).into()),
            }
        } else {
            let mut rest = &arg[1..];
            while !rest.is_empty() {
                let letter = rest.chars().next().unwrap();
                let tail = &rest[letter.len_utf8()..];
                match specs.iter().find(|spec| spec.short == Some(letter)) {
                    Some(spec) => {
                        let inline = if spec.value.is_some() { tail.strip_prefix('=').map(str::to_string).or_else(|| (!tail.is_empty()).then(|| tail.to_string())) } else { None };
                        assign(spec, inline, args, &mut index, &mut switches, &mut valued)?;
                        rest = if spec.value.is_some() { "" } else { tail };
                    }
                    None => return Err(tr!("未知的选项：-{}", letter).into()),
                }
            }
        }
        for name in switches {
            parsed.switches.insert(name);
        }
        if let Some((spec, value)) = valued {
            parsed.values.entry(spec.name).or_default().push(value);
        }
    }
    Ok(parsed)
}

/// 把一个选项记下来：开关进 `switches`，带值的取同行里的值或者下一个参数。
fn assign<'a>(
    spec: &'a Spec,
    inline: Option<String>,
    args: &[String],
    index: &mut usize,
    switches: &mut Vec<&'a str>,
    valued: &mut Option<(&'a Spec, String)>,
) -> Result<(), String> {
    if spec.value.is_none() {
        if inline.is_some() {
            return Err(tr!("--{} 是开关，不带值", spec.name).into());
        }
        switches.push(spec.name);
        return Ok(());
    }
    if valued.is_some() {
        return Err(tr!("一个参数里写了两个带值的选项（--{}）", spec.name).into());
    }
    let value = match inline {
        Some(value) => value,
        None => match args.get(*index) {
            Some(next) => {
                *index += 1;
                next.clone()
            }
            None => return Err(tr!("--{} 后面要跟一个值（{}）", spec.name, tr!(spec.value.unwrap_or_default())).into()),
        },
    };
    *valued = Some((spec, value));
    Ok(())
}

/// 一个子命令的帮助：说明、用法行、选项表。`usage` 里已经写好子命令名和位置参数的占位。
pub fn usage(about: &str, usage: &str, specs: &[Spec], examples: &[&str]) -> String {
    let mut out = tr!("{}\n\n用法：{}\n\n选项：\n", about, usage);
    let width = specs.iter().map(|spec| display_width(&option_label(spec))).max().unwrap_or(0);
    for spec in specs {
        let label = option_label(spec);
        out.push_str("  ");
        out.push_str(&label);
        out.push_str(&" ".repeat(width - display_width(&label) + 2));
        out.push_str(tr!(spec.help));
        out.push('\n');
    }
    if !examples.is_empty() {
        out.push_str(tr!("\n例子：\n"));
        for example in examples {
            out.push_str(&format!("  {example}\n"));
        }
    }
    out
}

/// 占几列：汉字、全角符号算两列。
fn display_width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            let wide = ('\u{1100}'..='\u{115F}').contains(&c)
                || ('\u{2E80}'..='\u{A4CF}').contains(&c)
                || ('\u{AC00}'..='\u{D7A3}').contains(&c)
                || ('\u{F900}'..='\u{FAFF}').contains(&c)
                || ('\u{FE30}'..='\u{FE4F}').contains(&c)
                || ('\u{FF00}'..='\u{FF60}').contains(&c)
                || ('\u{FFE0}'..='\u{FFE6}').contains(&c);
            if wide { 2 } else { 1 }
        })
        .sum()
}

fn option_label(spec: &Spec) -> String {
    let mut label = String::new();
    if let Some(short) = spec.short {
        label.push('-');
        label.push(short);
        label.push_str(", ");
    } else {
        label.push_str("    ");
    }
    label.push_str("--");
    label.push_str(spec.name);
    if let Some(value) = spec.value {
        label.push_str(&format!(" <{}>", tr!(value)));
    }
    label
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPECS: &[Spec] = &[
        Spec { name: "output", short: Some('o'), value: Some("路径"), help: "输出" },
        Spec { name: "force", short: Some('f'), value: None, help: "覆盖" },
        Spec { name: "json", short: None, value: None, help: "JSON" },
        Spec { name: "to", short: None, value: Some("格式"), help: "目标格式" },
        Spec { name: "help", short: Some('h'), value: None, help: "帮助" },
    ];

    fn parse_args(args: &[&str]) -> Result<Parsed, String> {
        parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>(), SPECS)
    }

    #[test]
    fn long_short_inline_and_separate_values() {
        let parsed = parse_args(&["a.md", "--to", "pdf", "--output=out.pdf", "-o", "x", "-f", "--json"]).unwrap();
        assert_eq!(parsed.positional, ["a.md"]);
        assert_eq!(parsed.value("to"), Some("pdf"));
        assert_eq!(parsed.values("output"), ["out.pdf", "x"]);
        assert!(parsed.is_set("force") && parsed.is_set("json") && !parsed.is_set("help"));
    }

    #[test]
    fn short_switches_combine_and_a_valued_short_eats_the_rest() {
        let parsed = parse_args(&["-fh", "a.md", "-opdf", "--", "-not-an-option.md"]).unwrap();
        assert!(parsed.is_set("force") && parsed.is_set("help"));
        assert_eq!(parsed.value("output"), Some("pdf"));
        assert_eq!(parsed.positional, ["a.md", "-not-an-option.md"]);
    }

    #[test]
    fn mistakes_are_reported() {
        assert!(parse_args(&["--nope"]).unwrap_err().contains("未知的选项：--nope"));
        assert!(parse_args(&["-z"]).unwrap_err().contains("未知的选项：-z"));
        assert!(parse_args(&["--to"]).unwrap_err().contains("--to 后面要跟一个值"));
        assert!(parse_args(&["--force=1"]).unwrap_err().contains("是开关"));
        assert_eq!(parse_args(&["a", "--to", "x", "--to", "y"]).unwrap().values("to"), ["x", "y"]);
    }

    #[test]
    fn numbers_are_range_checked() {
        assert_eq!(parse_args(&["--to", "3"]).unwrap().number("to", 1.0, 10.0), Ok(Some(3.0)));
        assert!(parse_args(&["--to", "30"]).unwrap().number("to", 1.0, 10.0).is_err());
        assert!(parse_args(&["--to", "abc"]).unwrap().number("to", 1.0, 10.0).is_err());
        assert_eq!(parse_args(&[]).unwrap().number("to", 1.0, 10.0), Ok(None));
    }

    #[test]
    fn usage_lists_options_aligned() {
        let text = usage("转换文件。", "typemark convert <输入> [-o <输出>]", SPECS, &["typemark convert a.md --to pdf"]);
        assert!(text.starts_with("转换文件。\n\n用法：typemark convert <输入> [-o <输出>]\n\n选项：\n"), "{text}");
        assert!(text.contains("  -o, --output <路径>  输出\n") && text.contains("      --json           JSON\n"), "{text}");
        assert_eq!((display_width("ab路径"), display_width("--json")), (6, 6));
        assert!(text.ends_with("例子：\n  typemark convert a.md --to pdf\n"), "{text}");
    }
}
