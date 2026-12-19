//! 命令行：不开图形界面的那一部分。`convert` 转换文档，`url` 把网页存成 Markdown，`mcp` 是给 AI 助手用的 MCP 服务器，
//! `skill` 给 AI 助手发技能文件。这些连同 `--help`、`--version` 都在起图形栈之前分流出去（见 `main`）。

pub mod args;
pub mod convert;
pub mod mcp;
pub mod skill;
pub mod web;

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use crate::config;

use args::{Spec, parse, usage};

/// 处理子命令、`--help`、`--version` 和不认识的参数，返回退出码；`None` 表示要开图形界面。
pub fn dispatch(args: &[String]) -> Option<i32> {
    let first = args.first()?;
    match first.as_str() {
        "-h" | "--help" | "help" => {
            attach_console();
            say(MAIN_HELP);
            Some(0)
        }
        "-V" | "--version" => {
            attach_console();
            say(&format!("typemark {}", mcp::version()));
            Some(0)
        }
        "convert" | "url" | "mcp" | "skill" => {
            // 管道那头提前关了（`typemark skill show | head`）就照默认行为安静退出，不报"打印失败"
            #[cfg(unix)]
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
            if first != "mcp" {
                attach_console();
            }
            Some(match first.as_str() {
                "convert" => convert_command(&args[1..]),
                "url" => url_command(&args[1..]),
                "skill" => skill_command(&args[1..]),
                _ => mcp::serve(),
            })
        }
        _ => {
            // `--selfcheck` 归调用方处理；其余不认识的参数直接报错——以前是悄悄忽略然后开窗
            for arg in args {
                if arg.starts_with('-') && arg.len() > 1 && arg != "--dark" && arg != "--selfcheck" {
                    attach_console();
                    warn(&format!("typemark：不认识的参数 {arg}。--help 看用法"));
                    return Some(2);
                }
            }
            None
        }
    }
}

/// 命令行模式下 Windows 的程序按 GUI 子系统运行，从终端里启动时没有控制台：借父进程的。
/// 放在第一次用标准输出之前调用，之后 Rust 的标准输出才拿得到有效的句柄。
#[cfg(windows)]
fn attach_console() {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
    let stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    if stdout.is_null() || stdout == INVALID_HANDLE_VALUE {
        unsafe {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(not(windows))]
fn attach_console() {}

fn say(text: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn warn(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn fail(text: &str) -> i32 {
    warn(text);
    1
}

/// 参数写错了：说清原因，指去帮助，退出码 2。
fn usage_error(command: &str, reason: &str) -> i32 {
    warn(&format!("typemark {command}：{reason}\n用 typemark {command} --help 看用法。"));
    2
}

/// 输出文件的位置可以用：不是目录，不存在，或者明确允许覆盖。
pub(crate) fn output_ready(path: &Path, force: bool) -> Result<(), String> {
    if path.is_dir() {
        return Err(format!("{} 是一个目录，输出要写到文件里", path.display()));
    }
    if !force && path.exists() {
        return Err(format!("{} 已经存在，加 --force 覆盖，或者用 -o 指定别的文件", path.display()));
    }
    Ok(())
}

pub(crate) fn human_size(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes} B"),
        1024..=1_048_575 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

const MAIN_HELP: &str = "\
typemark —— Markdown 阅读器与 Live Preview 编辑器

用法：
  typemark [选项] [文件.md]     打开图形界面（不带文件时是内置示例）
  typemark convert <输入>…      转换：Markdown → PDF / HTML / Word，HTML / Word / PDF → Markdown
  typemark url <网址>           把网页存成 Markdown
  typemark mcp                  MCP 服务器（给 AI 助手用，走标准输入输出）
  typemark skill [install]      给 AI 助手的技能文件

选项：
  --dark          深色主题打开
  --selfcheck     不开窗做自检
  -h, --help      这段帮助
  -V, --version   版本号

子命令的用法看 typemark <子命令> --help，转换的例子：
  typemark convert 笔记.md --to pdf
  typemark convert 报告.docx -o 报告.md
  typemark url https://example.com/posts/hello -o hello.md";

const CONVERT_OPTIONS: &[Spec] = &[
    Spec { name: "output", short: Some('o'), value: Some("路径"), help: "输出文件；\"-\" 写到标准输出（这时只能有一个输入）" },
    Spec { name: "to", short: None, value: Some("格式"), help: "目标格式：pdf | html | docx | md（不给就看 -o 的扩展名；输入是 Markdown 时必须给）" },
    Spec { name: "from", short: None, value: Some("格式"), help: "输入格式，只在输入是标准输入（\"-\"）时用；默认 md" },
    Spec { name: "dark", short: None, value: None, help: "导出 HTML 时用深色配色" },
    Spec { name: "attachments", short: Some('a'), value: Some("目录"), help: "找相对路径的图片时多查的目录（相对输入文件，可以写几次）" },
    Spec { name: "attachments-dir", short: None, value: Some("目录"), help: "导入时图片存到哪（相对输出文件）；不给就用配置文件里的" },
    Spec { name: "force", short: Some('f'), value: None, help: "输出文件已经存在时覆盖" },
    Spec { name: "json", short: None, value: None, help: "结果按 JSON 输出" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

const CONVERT_ABOUT: &str = "\
typemark convert —— 不开窗口的格式转换

Markdown（.md）转成 PDF、HTML、Word；HTML、Word、PDF 转回 Markdown。
不给 -o 时输出写在输入文件旁边，只换扩展名。一次可以转多个文件。";

fn convert_help() -> String {
    usage(
        CONVERT_ABOUT,
        "typemark convert <输入>… [选项]",
        CONVERT_OPTIONS,
        &[
            "typemark convert 笔记.md --to pdf",
            "typemark convert a.md b.md --to html",
            "typemark convert 报告.docx -o 报告.md",
            "cat a.md | typemark convert - --to html -o -",
        ],
    )
}

fn convert_command(rest: &[String]) -> i32 {
    let parsed = match parse(rest, CONVERT_OPTIONS) {
        Ok(parsed) => parsed,
        Err(err) => return usage_error("convert", &err),
    };
    if parsed.is_set("help") {
        say(&convert_help());
        return 0;
    }
    let inputs = &parsed.positional;
    if inputs.is_empty() {
        return usage_error("convert", "没给输入文件");
    }
    let output = parsed.value("output").map(Path::new);
    if output.is_some() && inputs.len() > 1 {
        return usage_error("convert", "给了 -o 时只能有一个输入文件");
    }
    if inputs.len() > 1 && inputs.iter().any(|input| input == "-") {
        return usage_error("convert", "标准输入（\"-\"）只能单独作为输入");
    }
    let kind = |flag: &str| match parsed.value(flag) {
        None => Ok(None),
        Some(name) => convert::Kind::from_name(name).map(Some).ok_or_else(|| usage_error("convert", &format!("--{flag} 只能是 pdf、html、docx 或 md"))),
    };
    let (to, from) = match (kind("to"), kind("from")) {
        (Ok(to), Ok(from)) => (to, from),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    if to.is_none() && output.is_none() && inputs.iter().all(|input| convert::Kind::from_path(Path::new(input)) == Some(convert::Kind::Markdown)) {
        return usage_error("convert", "Markdown 要用 --to 指定转成什么（pdf、html 或 docx）");
    }
    let json_output = parsed.is_set("json");
    let config = config::load();
    let attachments: Vec<String> = parsed.values("attachments").into_iter().map(str::to_string).collect();
    let (mut failed, mut report) = (false, Vec::new());
    for input in inputs {
        let request = convert::Request {
            input: Path::new(input),
            output,
            to,
            from,
            dark: parsed.is_set("dark"),
            force: parsed.is_set("force"),
            attachments: attachments.clone(),
            attachments_dir: parsed.value("attachments-dir").map(str::to_string),
        };
        match convert::run(&request, &config) {
            Ok(result) => {
                let warnings = result.warnings.clone();
                let message = result.message();
                if json_output {
                    report.push(json!({ "input": input, "ok": serde_json::to_value(&result).unwrap_or(Value::Null) }));
                } else if output == Some(Path::new("-")) {
                    // 内容走标准输出时，这一行报告挪到标准错误
                    warn(&message);
                } else {
                    say(&message);
                }
                warnings.iter().for_each(|warning| warn(&format!("注意：{warning}")));
            }
            Err(err) => {
                failed = true;
                if json_output {
                    report.push(json!({ "input": input, "error": err }));
                } else {
                    warn(&format!("{input}：{err}"));
                }
            }
        }
    }
    if json_output {
        // 结果本身写到标准输出时（-o -），报告不能混进去
        if output == Some(Path::new("-")) {
            warn(&serde_json::to_string(&report).unwrap_or_default());
        } else {
            say(&serde_json::to_string(&report).unwrap_or_default());
        }
    }
    i32::from(failed)
}

const URL_OPTIONS: &[Spec] = &[
    Spec { name: "output", short: Some('o'), value: Some("路径"), help: "输出文件（默认：按网址里的文件名，写在当前目录）" },
    Spec { name: "timeout", short: Some('t'), value: Some("秒"), help: "整个下载最多等多久；默认 30，最多 600" },
    Spec { name: "max-size", short: None, value: Some("MB"), help: "最多下载多少 MB；默认 20，最多 200" },
    Spec { name: "attachments-dir", short: None, value: Some("目录"), help: "页面里内嵌图片的存放目录（相对输出文件）；不给就用配置文件里的" },
    Spec { name: "force", short: Some('f'), value: None, help: "输出文件已经存在时覆盖" },
    Spec { name: "json", short: None, value: None, help: "结果按 JSON 输出" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

const URL_ABOUT: &str = "\
typemark url —— 把网页存成 Markdown

下载网页，只留文章正文（导航、侧栏、页脚去掉），相对链接补成绝对地址，
标题、来源、作者、发布时间写在文档开头的属性区里。地址是 PDF 时按 PDF 导入。
靠脚本生成内容的页面（单页应用）可能转出来几乎是空的，这时会给出警告。
下载走环境变量里的代理：HTTPS_PROXY / HTTP_PROXY / ALL_PROXY / NO_PROXY。";

fn url_help() -> String {
    usage(
        URL_ABOUT,
        "typemark url <网址> [选项]",
        URL_OPTIONS,
        &["typemark url https://example.com/posts/hello -o hello.md", "typemark url https://example.com/a.pdf -o a.md"],
    )
}

fn url_command(rest: &[String]) -> i32 {
    let parsed = match parse(rest, URL_OPTIONS) {
        Ok(parsed) => parsed,
        Err(err) => return usage_error("url", &err),
    };
    if parsed.is_set("help") {
        say(&url_help());
        return 0;
    }
    let [address] = parsed.positional.as_slice() else {
        return usage_error("url", if parsed.positional.is_empty() { "没给网址" } else { "只接受一个网址" });
    };
    let (timeout, max_bytes) = match (parsed.number("timeout", 1.0, 600.0), parsed.number("max-size", 1.0, 200.0)) {
        (Ok(timeout), Ok(max_size)) => (timeout.unwrap_or(30.0), (max_size.unwrap_or(20.0) * 1_048_576.0) as u64),
        (Err(err), _) | (_, Err(err)) => return usage_error("url", &err),
    };
    let config = config::load();
    let result = web::clip(
        address,
        parsed.value("output").map(Path::new),
        Duration::from_secs_f64(timeout),
        max_bytes,
        parsed.is_set("force"),
        parsed.value("attachments-dir"),
        &config,
    );
    match result {
        Ok(clipped) => {
            let (warnings, message) = (clipped.warnings.clone(), clipped.message());
            if parsed.is_set("json") {
                say(&serde_json::to_string(&clipped).unwrap_or_default());
            } else {
                say(&message);
            }
            warnings.iter().for_each(|warning| warn(&format!("注意：{warning}")));
            0
        }
        Err(err) => fail(&format!("typemark url：{err}")),
    }
}

const SKILL_OPTIONS: &[Spec] = &[
    Spec { name: "dir", short: Some('d'), value: Some("目录"), help: "技能目录；默认 ~/.agents/skills/typemark" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

const SKILL_ABOUT: &str = "\
typemark skill —— 给 AI 助手的技能文件

一份 SKILL.md，写明 typemark 的命令行怎么用：转换文档、把网页存成 Markdown、MCP 服务器怎么接。
装进助手读技能的目录，它就知道什么时候、怎么调用 typemark。

动作：
  install   写进目录（默认 ~/.agents/skills/typemark），已有的会更新
  show      把 SKILL.md 打印到标准输出
  path      技能文件该放的位置";

fn skill_help() -> String {
    usage(
        SKILL_ABOUT,
        "typemark skill [install|show|path] [选项]",
        SKILL_OPTIONS,
        &["typemark skill install", "typemark skill install --dir ~/.claude/skills/typemark", "typemark skill show | less"],
    )
}

fn skill_command(rest: &[String]) -> i32 {
    let parsed = match parse(rest, SKILL_OPTIONS) {
        Ok(parsed) => parsed,
        Err(err) => return usage_error("skill", &err),
    };
    if parsed.is_set("help") {
        say(&skill_help());
        return 0;
    }
    let dir = parsed.value("dir").map(Path::new);
    match parsed.positional.as_slice() {
        [action] if action == "install" => {
            let existed = dir.map(Path::to_path_buf).unwrap_or_else(skill::default_dir).join("SKILL.md").exists();
            match skill::install(dir) {
            Ok(path) => {
                say(&format!("{}：{}", if existed { "技能文件已更新" } else { "技能文件已写入" }, path.display()));
                say("助手重启或重新加载技能后生效；别的助手用 --dir 指到它读技能的目录。");
                0
            }
            Err(err) => fail(&format!("typemark skill：{err}")),
            }
        }
        [action] if action == "show" => {
            say(&skill::text());
            0
        }
        [action] if action == "path" => {
            say(&dir.map(Path::to_path_buf).unwrap_or_else(skill::default_dir).join("SKILL.md").display().to_string());
            0
        }
        [] => {
            say(&skill_help());
            2
        }
        _ => usage_error("skill", "只认 install、show、path 三个动作"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn dispatch_routes_before_the_gui() {
        assert_eq!(dispatch(&args(&["--version"])), Some(0));
        assert_eq!(dispatch(&args(&["-V"])), Some(0));
        assert_eq!(dispatch(&args(&["--help"])), Some(0));
        assert_eq!(dispatch(&args(&["convert"])), Some(2));
        assert_eq!(dispatch(&args(&["convert", "a.md", "--to", "docx"])), Some(1));
        assert_eq!(dispatch(&args(&["skill", "nope"])), Some(2));
        // 不认识的参数不再悄悄开窗
        assert_eq!(dispatch(&args(&["--no-such-flag"])), Some(2));
        assert_eq!(dispatch(&args(&["note.md", "-x"])), Some(2));
        // 开窗的几种情况
        assert_eq!(dispatch(&[]), None);
        assert_eq!(dispatch(&args(&["note.md"])), None);
        assert_eq!(dispatch(&args(&["--dark", "note.md"])), None);
        assert_eq!(dispatch(&args(&["--selfcheck"])), None);
    }

    #[test]
    fn sizes_are_human() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1_048_576), "5.0 MB");
    }

    #[test]
    fn convert_export_and_import_round_trip() {
        let dir = std::env::temp_dir().join(format!("typemark-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let source = dir.join("源文件.md");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&source, "# 标题\n\n正文，$x^2$ 公式。\n").unwrap();
        let input = source.display().to_string();
        assert_eq!(convert_command(&args(&["--to", "html", &input])), 0);
        assert!(dir.join("源文件.html").is_file());
        // 再转一次不覆盖；--force 才覆盖
        assert_eq!(convert_command(&args(&["--to", "html", &input])), 1);
        assert_eq!(convert_command(&args(&["--to", "html", "--force", &input])), 0);
        // 转回 Markdown，-o 指定位置，上级目录顺手建出来
        let back = dir.join("out/back.md");
        let back_arg = back.display().to_string();
        assert_eq!(convert_command(&args(&["-o", &back_arg, &dir.join("源文件.html").display().to_string()])), 0);
        assert!(std::fs::read_to_string(&back).unwrap().contains("标题"));
        // 用法错误
        assert_eq!(convert_command(&args(&[&input])), 2);
        assert_eq!(convert_command(&args(&["--to", "exe", &input])), 2);
        assert_eq!(convert_command(&args(&["-o", "x", "a.md", "b.md"])), 2);
        assert_eq!(convert_command(&args(&["--to", "pdf", &dir.join("源文件.pdf").display().to_string()])), 1);
        assert_eq!(convert_command(&args(&["--to", "html", &dir.join("没有.md").display().to_string()])), 1);
        assert_eq!(convert_command(&args(&["--to", "html", &input, "--json"])), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn url_usage_is_checked() {
        assert_eq!(url_command(&args(&[])), 2);
        assert_eq!(url_command(&args(&["https://a.b", "https://c.d"])), 2);
        assert_eq!(url_command(&args(&["ftp://a.b/x"])), 1);
        assert_eq!(url_command(&args(&["https://a.b", "--timeout", "0"])), 2);
        assert_eq!(url_command(&args(&["https://a.b", "--max-size", "big"])), 2);
    }

    #[test]
    fn skill_actions() {
        let dir = std::env::temp_dir().join(format!("typemark-skill-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let dir_arg = dir.display().to_string();
        assert_eq!(skill_command(&args(&["path", "--dir", &dir_arg])), 0);
        assert_eq!(skill_command(&args(&["--dir", &dir_arg])), 2);
        assert_eq!(skill_command(&args(&["install", "--dir", &dir_arg])), 0);
        assert_eq!(skill_command(&args(&["install", "--dir", &dir_arg])), 0);
        assert!(dir.join("SKILL.md").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
