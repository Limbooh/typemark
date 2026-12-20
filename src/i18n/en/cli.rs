//! 命令行（参数解析、convert / export / import / url / clip、skill、mcp、网页转 Markdown）的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    ("--{} 是开关，不带值", "--{} is a switch and takes no value"),
    ("--{} 后面要跟一个值（{}）", "--{} needs a value ({})"),
    ("--{} 要写数字：{}", "--{} must be a number: {}"),
    ("--{} 要在 {} 到 {} 之间：{}", "--{} must be between {} and {}: {}"),
    ("一个参数里写了两个带值的选项（--{}）", "Two options with values in one argument (--{})"),
    ("未知的选项：-{}", "Unknown option: -{}"),
    ("未知的选项：{}", "Unknown option: {}"),
    ("{}\n\n用法：{}\n\n选项：\n", "{}\n\nUsage: {}\n\nOptions:\n"),
    ("\n例子：\n", "\nExamples:\n"),
];
