//! 命令行：不开图形界面的那一部分。`convert` 转换文档（`export` / `import` 是只朝一个方向转的简写），`url` 把网页存成
//! Markdown（别名 `clip`），`mcp` 是给 AI 助手用的 MCP 服务器，`skill` 给 AI 助手发技能文件。
//! 这些连同 `--help`、`--version` 都在起图形栈之前分流出去（见 `main`）。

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
use crate::tr;

use args::{Spec, parse, usage};

/// 处理子命令、`--help`、`--version` 和不认识的参数，返回退出码；`None` 表示要开图形界面。
pub fn dispatch(args: &[String]) -> Option<i32> {
    let first = args.first()?;
    // 帮助和报错按配置的语言来
    crate::i18n::init();
    match first.as_str() {
        "-h" | "--help" | "help" => {
            attach_console();
            say(tr!(MAIN_HELP));
            Some(0)
        }
        "-V" | "--version" => {
            attach_console();
            say(&format!("typemark {}{}", mcp::version(), crate::build_variant()));
            Some(0)
        }
        "convert" | "export" | "import" | "url" | "clip" | "mcp" | "skill" => {
            // 管道那头提前关了（`typemark skill show | head`）就照默认行为安静退出，不报"打印失败"
            #[cfg(unix)]
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
            if first != "mcp" {
                attach_console();
            }
            Some(match first.as_str() {
                "convert" => convert_command(&args[1..], Form::Convert),
                "export" => convert_command(&args[1..], Form::Export),
                "import" => convert_command(&args[1..], Form::Import),
                "url" => url_command(&args[1..], "url"),
                "clip" => url_command(&args[1..], "clip"),
                "skill" => skill_command(&args[1..]),
                _ => mcp::serve(),
            })
        }
        _ => {
            // `--selfcheck` 归调用方处理；其余不认识的参数直接报错——以前是悄悄忽略然后开窗
            for arg in args {
                if arg.starts_with('-') && arg.len() > 1 && arg != "--dark" && arg != "--selfcheck" {
                    attach_console();
                    warn(&tr!("typemark：不认识的参数 {}。--help 看用法", arg));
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
    warn(&tr!("typemark {}：{}\n用 typemark {} --help 看用法。", command, reason, command));
    2
}

/// 输出文件的位置可以用：不是目录，不存在，或者明确允许覆盖。
pub(crate) fn output_ready(path: &Path, force: bool) -> Result<(), String> {
    if path.is_dir() {
        return Err(tr!("{} 是一个目录，输出要写到文件里", path.display()));
    }
    if !force && path.exists() {
        return Err(tr!("{} 已经存在，加 --force 覆盖，或者用 -o 指定别的文件", path.display()));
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
  typemark [选项] [文件.md]       打开图形界面（不带文件时是内置示例）
  typemark convert <输入>…        转换：Markdown → PDF / HTML / Word，HTML / Word / PDF → Markdown
  typemark export <文件.md>…      convert 的简写：从 Markdown 导出，不给 --to 就是 PDF
  typemark import <文件>…         convert 的简写：PDF / HTML / Word 转成 Markdown
  typemark url <网址>             把网页存成 Markdown
  typemark clip <网址>            url 的别名
  typemark mcp                    MCP 服务器（给 AI 助手用，走标准输入输出）
  typemark skill [install]        给 AI 助手的技能文件

选项：
  --dark          深色主题打开
  --selfcheck     不开窗做自检
  -h, --help      这段帮助
  -V, --version   版本号

子命令的用法看 typemark <子命令> --help，几个例子：
  typemark export 笔记.md
  typemark import 报告.docx
  typemark convert 说明.md --to html --dark
  typemark clip https://example.com/posts/hello -o hello.md";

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

const EXPORT_OPTIONS: &[Spec] = &[
    Spec { name: "output", short: Some('o'), value: Some("路径"), help: "输出文件；\"-\" 写到标准输出（这时只能有一个输入，按 html）" },
    Spec { name: "to", short: None, value: Some("格式"), help: "目标格式：pdf | html | docx（不给就看 -o 的扩展名，再没有按 pdf）" },
    Spec { name: "dark", short: None, value: None, help: "导出 HTML 时用深色配色" },
    Spec { name: "attachments", short: Some('a'), value: Some("目录"), help: "找相对路径的图片时多查的目录（相对输入文件，可以写几次）" },
    Spec { name: "force", short: Some('f'), value: None, help: "输出文件已经存在时覆盖" },
    Spec { name: "json", short: None, value: None, help: "结果按 JSON 输出" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

const IMPORT_OPTIONS: &[Spec] = &[
    Spec { name: "output", short: Some('o'), value: Some("路径"), help: "输出文件；\"-\" 写到标准输出（这时只能有一个输入）" },
    Spec { name: "from", short: None, value: Some("格式"), help: "输入格式：html | docx | pdf；输入是标准输入（\"-\"）时必须给" },
    Spec { name: "attachments-dir", short: None, value: Some("目录"), help: "图片存到哪（相对输出文件）；不给就用配置文件里的" },
    Spec { name: "force", short: Some('f'), value: None, help: "输出文件已经存在时覆盖" },
    Spec { name: "json", short: None, value: None, help: "结果按 JSON 输出" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

/// `convert` 和它的两个简写：`export` 只从 Markdown 往外转，`import` 只往 Markdown 转。
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Convert,
    Export,
    Import,
}

impl Form {
    fn name(self) -> &'static str {
        match self {
            Self::Convert => "convert",
            Self::Export => "export",
            Self::Import => "import",
        }
    }

    fn options(self) -> &'static [Spec] {
        match self {
            Self::Convert => CONVERT_OPTIONS,
            Self::Export => EXPORT_OPTIONS,
            Self::Import => IMPORT_OPTIONS,
        }
    }

    /// `--to` / `--from` 认哪些格式；简写里不认 md。
    fn kinds(self) -> &'static str {
        match self {
            Self::Convert => "pdf、html、docx 或 md",
            Self::Export => "pdf、html 或 docx",
            Self::Import => "html、docx 或 pdf",
        }
    }
}

const CONVERT_ABOUT: &str = "\
typemark convert —— 不开窗口的格式转换

Markdown（.md）转成 PDF、HTML、Word；HTML、Word、PDF 转回 Markdown。
不给 -o 时输出写在输入文件旁边，只换扩展名。一次可以转多个文件。";

const EXPORT_ABOUT: &str = "\
typemark export —— 把 Markdown 导出成 PDF / HTML / Word

convert 的简写：输入必须是 Markdown（.md）。
目标格式先看 --to，再看 -o 的扩展名，都没有就按 pdf。不给 -o 时输出写在输入文件旁边，只换扩展名。
一次可以转多个文件。";

const IMPORT_ABOUT: &str = "\
typemark import —— 把 PDF / HTML / Word 转成 Markdown

convert 的简写：输入是 .pdf、.html 或 .docx，输出是 Markdown。
不给 -o 时输出写在输入文件旁边，扩展名改成 .md。一次可以转多个文件。";

fn convert_help(form: Form) -> String {
    let (about, usage_line, examples): (&str, &str, &[&str]) = match form {
        Form::Convert => (
            tr!(CONVERT_ABOUT),
            tr!("typemark convert <输入>… [选项]"),
            &[
                tr!("typemark convert 笔记.md --to pdf"),
                "typemark convert a.md b.md --to html",
                tr!("typemark convert 报告.docx -o 报告.md"),
                "cat a.md | typemark convert - --to html -o -",
            ],
        ),
        Form::Export => (
            tr!(EXPORT_ABOUT),
            tr!("typemark export <文件.md>… [选项]"),
            &[tr!("typemark export 笔记.md"), "typemark export a.md b.md --to html", tr!("typemark export 说明.md -o /tmp/说明.pdf"), "cat a.md | typemark export - -o -"],
        ),
        Form::Import => (
            tr!(IMPORT_ABOUT),
            tr!("typemark import <文件>… [选项]"),
            &[tr!("typemark import 报告.docx"), tr!("typemark import 网页.html 另一页.html"), tr!("typemark import 论文.pdf -o 论文.md"), "cat page.html | typemark import - --from html -o -"],
        ),
    };
    usage(about, usage_line, form.options(), examples)
}

fn convert_command(rest: &[String], form: Form) -> i32 {
    let command = form.name();
    let parsed = match parse(rest, form.options()) {
        Ok(parsed) => parsed,
        Err(err) => return usage_error(command, &err),
    };
    if parsed.is_set("help") {
        say(&convert_help(form));
        return 0;
    }
    let inputs = &parsed.positional;
    if inputs.is_empty() {
        return usage_error(
            command,
            match form {
                Form::Export => tr!("没给 Markdown 文件"),
                Form::Import => tr!("没给要转成 Markdown 的文件"),
                Form::Convert => tr!("没给输入文件"),
            },
        );
    }
    let output = parsed.value("output").map(Path::new);
    if output.is_some() && inputs.len() > 1 {
        return usage_error(command, tr!("给了 -o 时只能有一个输入文件"));
    }
    if inputs.len() > 1 && inputs.iter().any(|input| input == "-") {
        return usage_error(command, tr!(r#"标准输入（"-"）只能单独作为输入"#));
    }
    let kinds = tr!(form.kinds());
    let kind = |flag: &str| {
        match parsed.value(flag) {
            None => Ok(None),
            Some(text) => convert::Kind::from_name(text).filter(|kind| form == Form::Convert || *kind != convert::Kind::Markdown).map(Some).ok_or_else(|| usage_error(command, &tr!("--{} 只能是 {}", flag, kinds))),
        }
    };
    let (to, from) = match (kind("to"), kind("from")) {
        (Ok(to), Ok(from)) => (to, from),
        (Err(code), _) | (_, Err(code)) => return code,
    };
    // 每个输入按什么格式读：`--from` 优先，否则看扩展名，标准输入按 Markdown
    let kind_of = |input: &str| from.or_else(|| if input == "-" { Some(convert::Kind::Markdown) } else { convert::Kind::from_path(Path::new(input)) });
    let to = match form {
        Form::Convert => {
            if to.is_none() && output.is_none() && inputs.iter().all(|input| kind_of(input) == Some(convert::Kind::Markdown)) {
                return usage_error(command, tr!("Markdown 要用 --to 指定转成什么（pdf、html 或 docx）"));
            }
            to
        }
        Form::Export => {
            if inputs.iter().any(|input| kind_of(input) != Some(convert::Kind::Markdown)) {
                return usage_error(command, tr!("export 只从 Markdown 导出；别的格式先用 import 转成 Markdown"));
            }
            Some(to.unwrap_or_else(|| match output {
                // 标准输出只能出文字，按 html
                Some(path) if path == Path::new("-") => convert::Kind::Html,
                Some(path) => convert::Kind::from_path(path).unwrap_or(convert::Kind::Pdf),
                None => convert::Kind::Pdf,
            }))
        }
        Form::Import => {
            if inputs.iter().any(|input| input == "-") && from.is_none() {
                return usage_error(command, tr!("从标准输入读入时要写 --from（html、docx 或 pdf）"));
            }
            if inputs.iter().any(|input| matches!(kind_of(input), None | Some(convert::Kind::Markdown))) {
                return usage_error(command, tr!("import 是把 PDF / HTML / Word 转成 Markdown；输入要是 .pdf、.html 或 .docx 文件"));
            }
            Some(convert::Kind::Markdown)
        }
    };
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
                warnings.iter().for_each(|warning| warn(&tr!("注意：{}", warning)));
            }
            Err(err) => {
                failed = true;
                if json_output {
                    report.push(json!({ "input": input, "error": err }));
                } else {
                    warn(&tr!("{}：{}", input, err));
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

const URL_ABOUT: &str = "下载网页，只留文章正文（导航、侧栏、页脚去掉），相对链接补成绝对地址，
标题、来源、作者、发布时间写在文档开头的属性区里。地址是 PDF 时按 PDF 导入。
靠脚本生成内容的页面（单页应用）可能转出来几乎是空的，这时会给出警告。
下载走环境变量里的代理：HTTPS_PROXY / HTTP_PROXY / ALL_PROXY / NO_PROXY。";

/// `name` 是 `url` 或它的别名 `clip`。
fn url_about(name: &str) -> String {
    let alias = if name == "clip" { tr!("（url 的别名）") } else { "" };
    tr!("typemark {} —— 把网页存成 Markdown{}\n\n{}", name, alias, tr!(URL_ABOUT))
}

fn url_help(name: &str) -> String {
    usage(
        &url_about(name),
        &tr!("typemark {} <网址> [选项]", name),
        URL_OPTIONS,
        &[&format!("typemark {name} https://example.com/posts/hello -o hello.md"), &format!("typemark {name} https://example.com/a.pdf -o a.md")],
    )
}

fn url_command(rest: &[String], name: &str) -> i32 {
    let parsed = match parse(rest, URL_OPTIONS) {
        Ok(parsed) => parsed,
        Err(err) => return usage_error(name, &err),
    };
    if parsed.is_set("help") {
        say(&url_help(name));
        return 0;
    }
    let [address] = parsed.positional.as_slice() else {
        return usage_error(name, if parsed.positional.is_empty() { tr!("没给网址") } else { tr!("只接受一个网址") });
    };
    let (timeout, max_bytes) = match (parsed.number("timeout", 1.0, 600.0), parsed.number("max-size", 1.0, 200.0)) {
        (Ok(timeout), Ok(max_size)) => (timeout.unwrap_or(30.0), (max_size.unwrap_or(20.0) * 1_048_576.0) as u64),
        (Err(err), _) | (_, Err(err)) => return usage_error(name, &err),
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
            warnings.iter().for_each(|warning| warn(&tr!("注意：{}", warning)));
            0
        }
        Err(err) => fail(&tr!("typemark {}：{}", name, err)),
    }
}

const SKILL_OPTIONS: &[Spec] = &[
    Spec { name: "dir", short: Some('d'), value: Some("目录"), help: "技能目录；默认按 --for 选的助手来，不给 --for 就是 ~/.agents/skills/typemark" },
    Spec { name: "for", short: None, value: Some("助手"), help: "给哪家助手做预设（id 见 list）：claude、codex、cursor、gemini、opencode、zcode……" },
    Spec { name: "help", short: Some('h'), value: None, help: "这段帮助" },
];

const SKILL_ABOUT: &str = "\
typemark skill —— 给 AI 助手的技能文件

一份 SKILL.md，写明 typemark 的命令行怎么用：转换文档、把网页存成 Markdown、MCP 服务器怎么接。
装进助手读技能的目录，它就知道什么时候、怎么调用 typemark。
每家助手读技能的目录、登记 MCP 的写法都不一样，用 --for 选一家，文件会落到它的目录里，
里面登记 MCP 的写法也换成它的；不给 --for 就是好几家助手都读的 ~/.agents/skills。

动作：
  install   写进技能目录，已有的会更新
  show      把 SKILL.md 打印到标准输出
  path      技能文件该放的位置
  mcp       打印登记 MCP 服务器的写法（有命令的给命令，没有的给配置片段）
  list      每家助手读技能的目录、登记 MCP 的位置";

fn skill_help() -> String {
    usage(
        tr!(SKILL_ABOUT),
        tr!("typemark skill [install|show|path|mcp|list] [选项]"),
        SKILL_OPTIONS,
        &[
            "typemark skill install",
            "typemark skill install --for claude",
            "typemark skill mcp --for cursor",
            "typemark skill list",
            "typemark skill show --for codex | less",
        ],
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
    let assistant = match parsed.value("for") {
        Some(id) => match skill::Assistant::find(id) {
            Some(assistant) => Some(assistant),
            None => return usage_error("skill", &tr!("不认识的助手 {}，typemark skill list 看都有谁", id)),
        },
        None => None,
    };
    let dir = parsed.value("dir").map(Path::new);
    let skill_file = || {
        let folder = dir.map(Path::to_path_buf).unwrap_or_else(|| assistant.map_or_else(skill::default_dir, |a| config::home_dir().join(a.skills_dir)));
        folder.join("SKILL.md")
    };
    match parsed.positional.as_slice() {
        [action] if action == "install" => {
            let existed = skill_file().exists();
            match skill::install(assistant, dir) {
                Ok(path) => {
                    say(&tr!("{}：{}", if existed { tr!("技能文件已更新") } else { tr!("技能文件已写入") }, path.display()));
                    match assistant {
                        Some(assistant) => {
                            say(&tr!("助手重启或重新加载技能后生效。MCP 服务器还没登记的话：{}", assistant.mcp_where()));
                            if let Some(note) = (!assistant.note.is_empty()).then(|| assistant.note()) {
                                warn(&note);
                            }
                        }
                        None => say(tr!("助手重启或重新加载技能后生效；别的助手用 --for 选它的预设。")),
                    }
                    0
                }
                Err(err) => fail(&tr!("typemark skill：{}", err)),
            }
        }
        [action] if action == "show" => {
            say(&skill::text_for(assistant));
            0
        }
        [action] if action == "path" => {
            say(&skill_file().display().to_string());
            0
        }
        [action] if action == "mcp" => {
            let Some(assistant) = assistant else {
                say(&skill::Layout::Servers.snippet(&mcp::executable()));
                return 0;
            };
            if let Some(command) = assistant.mcp_command() {
                warn(&tr!("{}：", assistant.mcp_where()));
                say(&command);
            } else {
                say(&assistant.mcp_snippet());
            }
            let note = assistant.note();
            if !note.is_empty() {
                warn(&note);
            }
            0
        }
        [action] if action == "list" => {
            for assistant in skill::ASSISTANTS {
                let home = config::home_dir();
                let skills = assistant.skill_file().strip_prefix(&home).map(|p| p.display().to_string()).unwrap_or_else(|_| assistant.skill_file().display().to_string());
                say(&tr!("{}（{}）", tr!(assistant.name), assistant.id));
                say(&tr!("  技能目录：~/{}", skills));
                say(&tr!("  MCP：{}", assistant.mcp_where()));
                if let Some(command) = assistant.mcp_command() {
                    say(&tr!("  命令：{}", command));
                }
                let note = assistant.note();
                if !note.is_empty() {
                    say(&format!("  {}", note.trim_end_matches(['。', '.'])));
                }
            }
            0
        }
        [] => {
            say(&skill_help());
            2
        }
        _ => usage_error("skill", tr!("只认 install、show、path、mcp、list 五个动作")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn convert(rest: &[String]) -> i32 {
        convert_command(rest, Form::Convert)
    }

    fn url(rest: &[String]) -> i32 {
        url_command(rest, "url")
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
        // 简写也是子命令，不开窗
        assert_eq!(dispatch(&args(&["export"])), Some(2));
        assert_eq!(dispatch(&args(&["import"])), Some(2));
        assert_eq!(dispatch(&args(&["clip"])), Some(2));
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
        assert_eq!(convert(&args(&["--to", "html", &input])), 0);
        assert!(dir.join("源文件.html").is_file());
        // 再转一次不覆盖；--force 才覆盖
        assert_eq!(convert(&args(&["--to", "html", &input])), 1);
        assert_eq!(convert(&args(&["--to", "html", "--force", &input])), 0);
        // 转回 Markdown，-o 指定位置，上级目录顺手建出来
        let back = dir.join("out/back.md");
        let back_arg = back.display().to_string();
        assert_eq!(convert(&args(&["-o", &back_arg, &dir.join("源文件.html").display().to_string()])), 0);
        assert!(std::fs::read_to_string(&back).unwrap().contains("标题"));
        // 用法错误
        assert_eq!(convert(&args(&[&input])), 2);
        assert_eq!(convert(&args(&["--to", "exe", &input])), 2);
        assert_eq!(convert(&args(&["-o", "x", "a.md", "b.md"])), 2);
        assert_eq!(convert(&args(&["--to", "pdf", &dir.join("源文件.pdf").display().to_string()])), 1);
        assert_eq!(convert(&args(&["--to", "html", &dir.join("没有.md").display().to_string()])), 1);
        assert_eq!(convert(&args(&["--to", "html", &input, "--json"])), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn url_usage_is_checked() {
        assert_eq!(url(&args(&[])), 2);
        assert_eq!(url(&args(&["https://a.b", "https://c.d"])), 2);
        assert_eq!(url(&args(&["ftp://a.b/x"])), 1);
        assert_eq!(url(&args(&["https://a.b", "--timeout", "0"])), 2);
        assert_eq!(url(&args(&["https://a.b", "--max-size", "big"])), 2);
    }

    #[test]
    fn shorthands_export_import_and_clip() {
        let dir = std::env::temp_dir().join(format!("typemark-alias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("笔记.md");
        std::fs::write(&source, "# 标题\n\n正文。\n").unwrap();
        let input = source.display().to_string();
        // export：不给 --to 就是 PDF；-o 的扩展名也能定格式
        assert_eq!(convert_command(&args(&[&input]), Form::Export), 0);
        assert!(dir.join("笔记.pdf").is_file());
        let html = dir.join("out/笔记.html").display().to_string();
        assert_eq!(convert_command(&args(&[&input, "-o", &html]), Form::Export), 0);
        assert!(dir.join("out/笔记.html").is_file());
        // import：输出是 Markdown，-o 写别的扩展名也照样转
        assert_eq!(convert_command(&args(&[&html]), Form::Import), 0);
        assert!(std::fs::read_to_string(dir.join("out/笔记.md")).unwrap().contains("标题"));
        // 方向不对、格式不对都是用法错误
        assert_eq!(convert_command(&args(&[&html]), Form::Export), 2);
        assert_eq!(convert_command(&args(&[&input, "--to", "md"]), Form::Export), 2);
        assert_eq!(convert_command(&args(&[&input, "--from", "md"]), Form::Export), 2);
        assert_eq!(convert_command(&args(&[&input]), Form::Import), 2);
        assert_eq!(convert_command(&args(&[&html, "--to", "html"]), Form::Import), 2);
        assert_eq!(convert_command(&args(&["-"]), Form::Import), 2);
        assert_eq!(convert_command(&args(&["-", "--from", "md"]), Form::Import), 2);
        // 各自的帮助里写的是自己的名字，只列自己认的选项
        assert!(convert_help(Form::Export).starts_with("typemark export —— "));
        assert!(convert_help(Form::Export).contains("--to <格式>") && convert_help(Form::Export).contains("目标格式：pdf | html | docx（"));
        assert!(convert_help(Form::Import).starts_with("typemark import —— "));
        assert!(!convert_help(Form::Import).contains("--to") && !convert_help(Form::Import).contains("--dark"));
        // clip 就是 url
        assert_eq!(url_command(&args(&[]), "clip"), 2);
        assert_eq!(url_command(&args(&["https://a.b", "https://c.d"]), "clip"), 2);
        assert!(url_help("clip").starts_with("typemark clip —— 把网页存成 Markdown（url 的别名）\n\n"));
        assert!(url_help("clip").contains("用法：typemark clip <网址> [选项]"));
        assert!(url_help("url").starts_with("typemark url —— 把网页存成 Markdown\n\n"));
        assert!(MAIN_HELP.contains("typemark export <文件.md>…") && MAIN_HELP.contains("typemark clip <网址>"));
        std::fs::remove_dir_all(&dir).unwrap();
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
        // --for：内容按助手定制；测试只往临时目录里写
        assert_eq!(skill_command(&args(&["install", "--for", "claude", "--dir", &dir_arg])), 0);
        assert!(std::fs::read_to_string(dir.join("SKILL.md")).unwrap().contains("在 Claude Code 里登记"));
        assert_eq!(skill_command(&args(&["install", "--for", "nope", "--dir", &dir_arg])), 2);
        for rest in [&["mcp"][..], &["mcp", "--for", "claude"][..], &["mcp", "--for", "goose"][..], &["list"][..], &["show", "--for", "codex"][..], &["path", "--for", "codex"][..]] {
            assert_eq!(skill_command(&args(&rest)), 0, "{rest:?}");
        }
        assert_eq!(skill_command(&args(&["dance"])), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
