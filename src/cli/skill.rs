//! `typemark skill`：给 AI 助手的技能文件（SKILL.md）。内容跟着版本走：命令、例子、限制、MCP 的接法。
//! 每家助手读技能的目录、登记 MCP 的写法都不一样，`ASSISTANTS` 里是一家一条的预设。

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use crate::config;
use crate::tr;

/// 技能名，也是目录名。
pub const NAME: &str = "typemark";

/// 不指定助手时的技能目录：好几家助手都读的共享目录。
pub fn default_dir() -> PathBuf {
    config::home_dir().join(".agents").join("skills").join(NAME)
}

/// MCP 配置片段的包裹层。里面的内容都一样（启动命令加一个 `mcp`），外面各家包得不同。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Layout {
    /// `mcpServers` 下的一项——MCP 官方示例的写法，大多数助手认它。
    Servers,
    /// 同 `Servers`，条目里多一个 `"type": "stdio"`。
    ServersStdio,
    /// 同 `Servers`，条目里多一个 `"type": "local"`。
    ServersLocal,
    /// Codex：`config.toml` 里的 `[mcp_servers.typemark]`。
    CodexToml,
    /// OpenCode：`mcp.servers` 下，`command` 是数组，`"type": "local"`。
    OpenCode,
    /// ZCode：`mcp.servers` 下，`"type": "stdio"`。
    ZCode,
    /// Amp：`amp.mcpServers` 下。
    Amp,
    /// Goose：YAML 的 `extensions` 段。
    GooseYaml,
}

impl Layout {
    /// 配置片段，`exe` 是可执行文件的绝对路径。
    pub fn snippet(self, exe: &str) -> String {
        let pretty = |value: Value| serde_json::to_string_pretty(&value).unwrap_or_default();
        let entry = |kind: Option<&str>| match kind {
            None => json!({ "command": exe, "args": ["mcp"] }),
            Some(kind) => json!({ "type": kind, "command": exe, "args": ["mcp"] }),
        };
        let under = |keys: &[&str], value: Value| keys.iter().rev().fold(value, |inner, key| wrap(key, inner));
        match self {
            Self::Servers => pretty(under(&["mcpServers", NAME], entry(None))),
            Self::ServersStdio => pretty(under(&["mcpServers", NAME], entry(Some("stdio")))),
            Self::ServersLocal => pretty(under(&["mcpServers", NAME], entry(Some("local")))),
            Self::OpenCode => pretty(under(&["mcp", "servers", NAME], json!({ "type": "local", "command": [exe, "mcp"] }))),
            Self::ZCode => pretty(under(&["mcp", "servers", NAME], entry(Some("stdio")))),
            Self::Amp => pretty(under(&["amp.mcpServers", NAME], entry(None))),
            Self::CodexToml => format!("[mcp_servers.{NAME}]\ncommand = {}\nargs = [\"mcp\"]\n", quoted(exe, '"')),
            Self::GooseYaml => format!(
                "extensions:\n  {NAME}:\n    name: {NAME}\n    enabled: true\n    type: stdio\n    cmd: {}\n    args: [\"mcp\"]\n",
                quoted(exe, '"')
            ),
        }
    }
}

fn wrap(key: &str, value: Value) -> Value {
    let mut object = serde_json::Map::new();
    object.insert(key.to_string(), value);
    Value::Object(object)
}

/// 配置文件里带引号的字符串（TOML、YAML、JSON、shell 都是双引号加反斜杠转义的写法）。
fn quoted(text: &str, quote: char) -> String {
    let mut out = String::from(quote);
    for c in text.chars() {
        if c == '\\' || c == quote {
            out.push('\\');
        }
        out.push(c);
    }
    out.push(quote);
    out
}

/// 一家 AI 助手的预设：读技能的目录、登记 MCP 的位置和写法。位置以各家文档为准，会有变动。
#[derive(Debug, Serialize)]
pub struct Assistant {
    /// `--for` 用的短名。
    pub id: &'static str,
    pub name: &'static str,
    /// 读技能的目录，相对家目录。
    pub skills_dir: &'static str,
    /// 登记 MCP 的配置文件，相对家目录；`None` 表示只能在它自己的界面里加。
    pub mcp_file: Option<&'static str>,
    pub layout: Layout,
    /// 用命令登记的等价写法，`{exe}` 会换成可执行文件路径。
    pub mcp_command: Option<&'static str>,
    /// 要额外交代的一句；`{exe}` 同上。
    pub note: &'static str,
}

pub const ASSISTANTS: &[Assistant] = &[
    Assistant {
        id: "generic",
        name: "通用",
        skills_dir: ".agents/skills/typemark",
        mcp_file: None,
        layout: Layout::Servers,
        mcp_command: None,
        note: "~/.agents/skills 是好几家助手都读的共享目录；MCP 片段是 MCP 官方示例的写法。",
    },
    Assistant {
        id: "zcode",
        name: "ZCode",
        skills_dir: ".zcode/skills/typemark",
        mcp_file: Some(".zcode/cli/config.json"),
        layout: Layout::ZCode,
        mcp_command: None,
        note: "",
    },
    Assistant {
        id: "claude",
        name: "Claude Code",
        skills_dir: ".claude/skills/typemark",
        mcp_file: Some(".claude.json"),
        layout: Layout::Servers,
        mcp_command: Some("claude mcp add-json typemark {json} -s user"),
        note: "",
    },
    Assistant {
        id: "codex",
        name: "Codex",
        skills_dir: ".agents/skills/typemark",
        mcp_file: Some(".codex/config.toml"),
        layout: Layout::CodexToml,
        mcp_command: Some("codex mcp add typemark -- {exe} mcp"),
        note: "",
    },
    Assistant {
        id: "cursor",
        name: "Cursor",
        skills_dir: ".cursor/skills/typemark",
        mcp_file: Some(".cursor/mcp.json"),
        layout: Layout::ServersStdio,
        mcp_command: None,
        note: "",
    },
    Assistant {
        id: "gemini",
        name: "Gemini CLI",
        skills_dir: ".gemini/skills/typemark",
        mcp_file: Some(".gemini/settings.json"),
        layout: Layout::Servers,
        mcp_command: Some("gemini mcp add -s user typemark -- {exe} mcp"),
        note: "",
    },
    Assistant {
        id: "opencode",
        name: "OpenCode",
        skills_dir: ".config/opencode/skills/typemark",
        mcp_file: Some(".config/opencode/opencode.json"),
        layout: Layout::OpenCode,
        mcp_command: Some("opencode mcp add --global typemark -- {exe} mcp"),
        note: "OpenCode 1.x 把服务器名字直接写在 mcp 下，没有 servers 这一层；用命令登记两个版本都行。",
    },
    Assistant {
        id: "copilot",
        name: "GitHub Copilot",
        skills_dir: ".copilot/skills/typemark",
        mcp_file: Some(".copilot/mcp-config.json"),
        layout: Layout::ServersLocal,
        mcp_command: Some("copilot mcp add typemark -- {exe} mcp"),
        note: "Copilot 命令行和 VS Code 里的 Copilot 共用这个文件；VS Code 的文档把 type 写成 stdio。",
    },
    Assistant {
        id: "windsurf",
        name: "Windsurf / Devin Local",
        skills_dir: ".config/devin/skills/typemark",
        mcp_file: Some(".config/devin/mcp_config.json"),
        layout: Layout::Servers,
        mcp_command: None,
        note: "旧版 Windsurf 读 ~/.codeium/windsurf/ 下的同名位置。",
    },
    Assistant {
        id: "kiro",
        name: "Kiro",
        skills_dir: ".kiro/skills/typemark",
        mcp_file: Some(".kiro/settings/mcp.json"),
        layout: Layout::Servers,
        mcp_command: None,
        note: "",
    },
    Assistant {
        id: "cline",
        name: "Cline",
        skills_dir: ".cline/skills/typemark",
        mcp_file: Some(".cline/data/settings/cline_mcp_settings.json"),
        layout: Layout::Servers,
        mcp_command: None,
        note: "VS Code 插件版在它自己的 MCP 面板里编辑同一份内容。",
    },
    Assistant {
        id: "roo",
        name: "Roo Code",
        skills_dir: ".roo/skills/typemark",
        mcp_file: None,
        layout: Layout::Servers,
        mcp_command: None,
        note: "在 Roo Code 的 MCP 面板里点 Edit Global MCP，把片段里的内容并进去。",
    },
    Assistant {
        id: "goose",
        name: "Goose",
        skills_dir: ".agents/skills/typemark",
        mcp_file: Some(".config/goose/config.yaml"),
        layout: Layout::GooseYaml,
        mcp_command: None,
        note: "",
    },
    Assistant {
        id: "amp",
        name: "Amp",
        skills_dir: ".config/amp/skills/typemark",
        mcp_file: Some(".config/amp/settings.json"),
        layout: Layout::Amp,
        mcp_command: None,
        note: "改完要点 Reload Configuration。",
    },
    Assistant {
        id: "droid",
        name: "Factory Droid",
        skills_dir: ".factory/skills/typemark",
        mcp_file: Some(".factory/mcp.json"),
        layout: Layout::Servers,
        mcp_command: Some("droid mcp add typemark --type stdio -- {exe} mcp"),
        note: "",
    },
    Assistant {
        id: "trae",
        name: "TRAE",
        skills_dir: ".trae/skills/typemark",
        mcp_file: None,
        layout: Layout::Servers,
        mcp_command: None,
        note: "MCP 服务器在 TRAE 的 MCP 面板里添加，命令填 {exe} mcp。",
    },
    Assistant {
        id: "qwen",
        name: "Qwen Code",
        skills_dir: ".qwen/skills/typemark",
        mcp_file: Some(".qwen/settings.json"),
        layout: Layout::Servers,
        mcp_command: None,
        note: "",
    },
    Assistant {
        id: "kimi",
        name: "Kimi CLI",
        skills_dir: ".kimi/skills/typemark",
        mcp_file: Some(".kimi/mcp.json"),
        layout: Layout::Servers,
        mcp_command: Some("kimi mcp add --transport stdio typemark -- {exe} mcp"),
        note: "",
    },
];

impl Assistant {
    pub fn find(id: &str) -> Option<&'static Self> {
        ASSISTANTS.iter().find(|assistant| assistant.id == id)
    }

    /// 技能文件的位置。
    pub fn skill_file(&self) -> PathBuf {
        config::home_dir().join(self.skills_dir).join("SKILL.md")
    }

    /// 登记 MCP 的配置片段，可执行文件的绝对路径写死在里面。
    pub fn mcp_snippet(&self) -> String {
        self.layout.snippet(&super::mcp::executable())
    }

    /// 用命令登记的写法；没有的返回 `None`。
    pub fn mcp_command(&self) -> Option<String> {
        let exe = super::mcp::executable();
        self.mcp_command.map(|template| {
            template.replace("{exe}", &shell_word(&exe)).replace("{json}", &shell_word(&json!({ "command": exe, "args": ["mcp"] }).to_string()))
        })
    }

    /// 一句话说明 MCP 登记在哪。
    pub fn mcp_where(&self) -> String {
        match self.mcp_file {
            _ if self.id == "generic" => tr!("以读 mcpServers 配置段的客户端为例，别的助手换成它自己的写法").to_string(),
            Some(file) => tr!("写进 ~/{}；文件里已经有别的内容时，只把 typemark 这一项并进去", file),
            None => tr!("在 {} 的 MCP 设置界面里添加", tr!(self.name)),
        }
    }

    /// 要额外交代的一句，`{exe}` 换成可执行文件路径。
    pub fn note(&self) -> String {
        tr!(self.note).replace("{exe}", &super::mcp::executable())
    }
}

/// shell 里安全的一个词：没有空格和特殊字符就原样，否则用单引号包起来。
fn shell_word(text: &str) -> String {
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=@%:".contains(c)) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// 技能文件的内容：可执行文件的绝对路径和版本写死在里面，助手照着抄就能用。
/// 给了 `assistant`，MCP 那一节就按它登记 MCP 的写法来。英文界面用 `SKILL_EN`。
pub fn text_for(assistant: Option<&Assistant>) -> String {
    let exe = super::mcp::executable();
    let text = if crate::i18n::current() == crate::i18n::Locale::En { SKILL_EN } else { SKILL };
    #[cfg(feature = "mermaid")]
    let mermaid_tools = if crate::i18n::current() == crate::i18n::Locale::En {
        "- `mermaid_to_svg`: render Mermaid source into SVG (23 kinds, no browser or node). Without `output` the\n  SVG text comes back with the result; with `output` it is written to the file (`force` overwrites).\n"
    } else {
        "- `mermaid_to_svg`：Mermaid 源码渲染成 SVG（23 种图，无浏览器无 Node）。不给 `output` 时 SVG 文本\n  随结果返回，给了就写文件（`force` 才覆盖）。\n"
    };
    #[cfg(not(feature = "mermaid"))]
    let mermaid_tools = "";
    text.replace("{exe}", &exe)
        .replace("{version}", super::mcp::version())
        .replace("{mermaid_tools}", mermaid_tools)
        .replace("{mcp_section}", &mcp_section(assistant, &exe))
}

#[cfg(test)]
fn text() -> String {
    text_for(None)
}

/// SKILL.md 里"当 MCP 服务器用"后面那一段：怎么登记。
fn mcp_section(assistant: Option<&Assistant>, exe: &str) -> String {
    let Some(assistant) = assistant else {
        return tr!(
            "登记方式（以读 `mcpServers` 配置段的客户端为例；别的助手换成它自己的写法，`{} skill list` 列了几家常见的）：\n\n```json\n{}\n```",
            exe,
            Layout::Servers.snippet(exe)
        );
    };
    let mut out = tr!("在 {} 里登记（{}）：\n\n", tr!(assistant.name), assistant.mcp_where());
    match (assistant.mcp_snippet(), assistant.mcp_command()) {
        (snippet, Some(command)) if assistant.mcp_file.is_some() => {
            let fence = if assistant.layout == Layout::CodexToml { "toml" } else if assistant.layout == Layout::GooseYaml { "yaml" } else { "json" };
            out.push_str(&tr!("```{}\n{}```\n\n或者直接运行：\n\n```\n{}\n```\n", fence, snippet, command));
        }
        (_, Some(command)) => out.push_str(&format!("```\n{command}\n```\n")),
        (snippet, None) => {
            let fence = if assistant.layout == Layout::CodexToml { "toml" } else if assistant.layout == Layout::GooseYaml { "yaml" } else { "json" };
            out.push_str(&format!("```{fence}\n{snippet}```\n"));
        }
    }
    if !assistant.note.is_empty() {
        out.push_str(&tr!("\n{}。\n", assistant.note().trim_end_matches(['。', '.'])));
    }
    out
}

/// 把技能文件写进 `assistant` 的技能目录（`dir` 优先；都不给就是共享目录），返回文件路径。
/// 已有的文件直接换掉——内容跟着版本更新。
pub fn install(assistant: Option<&Assistant>, dir: Option<&Path>) -> Result<PathBuf, String> {
    let path = dir.map(|dir| dir.to_path_buf()).unwrap_or_else(|| assistant.map_or_else(default_dir, Assistant::skill_file)).join("SKILL.md");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| tr!("建不出目录 {}：{}", parent.display(), err))?;
    }
    std::fs::write(&path, text_for(assistant)).map_err(|err| tr!("写不进 {}：{}", path.display(), err))?;
    Ok(path)
}

const SKILL: &str = r#"---
name: typemark
description: 用 typemark 命令行转换文档——Markdown 转 PDF、HTML、Word，HTML、Word、PDF 转 Markdown，把网页正文存成 Markdown。需要把 .md 文件导出成 pdf / docx / html、把 docx / html / pdf 的内容读成 Markdown、或者把一个网址保存成干净的 Markdown 时使用。Convert Markdown to PDF, HTML or DOCX, import HTML / DOCX / PDF as Markdown, and clip web pages to Markdown, without opening a window.
---

# typemark 命令行

typemark 是一个 Markdown 阅读器 / 编辑器，自带不开窗口的转换命令：`{exe}`（版本 {version}）。
转换都在本机完成，不需要 Office、TeX 或浏览器；只有 `url` 子命令联网。

## 转换文档

```
{exe} convert <输入>… [--to pdf|html|docx|md] [-o <输出>] [--force] [--dark] [--json]
{exe} export <文件.md>… [--to pdf|html|docx] [-o <输出>] [--force] [--json]
{exe} import <文件>… [-o <输出>] [--from html|docx|pdf] [--force] [--json]
```

- Markdown（`.md`）转成 `pdf`、`html`、`docx`；`html`、`docx`、`pdf` 转回 Markdown。
- 方向明确时用简写：`export` 只从 Markdown 往外转，不给 `--to` 就是 PDF；`import` 只把 HTML / Word / PDF 转成 Markdown。
- `convert` 两个方向都转：目标格式先看 `--to`，再看 `-o` 的扩展名；从 HTML / Word / PDF 转回时不用写。Markdown 输入必须写 `--to`。
- 不给 `-o`：输出写在输入文件旁边，只换扩展名（`export 笔记.md` 得到 `笔记.pdf`）。
- 一次转多个：`export a.md b.md --to pdf`（这时不能给 `-o`）。
- 输出文件已经存在会报错；确认要覆盖再加 `--force`。
- 走管道：`cat a.md | {exe} export - -o -`（`-` 是标准输入 / 标准输出；从标准输入导入时用 `--from` 写明输入格式）。
- Markdown 里的公式（`$…$`）在三种输出里都是排好版的公式；Mermaid 图会画成图片。

```
{exe} export 笔记.md
{exe} import 报告.docx
{exe} convert 说明.md --to html --dark -o /tmp/说明.html
{exe} export a.md b.md --to pdf --json
```

## 把网页存成 Markdown

```
{exe} url <网址> [-o <输出.md>] [--timeout 30] [--max-size 20] [--force] [--json]
```

`clip` 是 `url` 的别名。只留文章正文（导航、侧栏、页脚去掉），相对链接补成绝对地址，标题、来源、作者、发布时间写在文档开头的属性区里。
不给 `-o` 时文件名取自网址，写在当前目录。地址是 PDF 时按 PDF 导入。

```
{exe} url https://example.com/posts/hello -o hello.md
```

## 读结果

- 退出码：`0` 成功，`1` 转换或下载失败，`2` 参数写错了。原因写在标准错误输出里。
- 加 `--json` 时标准输出是一行 JSON（输入、输出、字节数、警告），方便程序读。
- 有拿不准的地方时结果里带 `warnings`（PDF 里认不出的结构、Word 里丢掉的版式等），要转告用户。

## 限制（如实告诉用户，不要绕过去硬编）

- PDF 转 Markdown 只拿得到文字：版式、图片、表格都带不过来。
- Word、HTML 转 Markdown 只取内容和结构，不带版式；Word 里不靠样式做出来的格式认不出来。
- 网页靠脚本生成内容时（单页应用、要登录的页面）转出来几乎是空的，会给出警告——照实说明，不要反复重试。
- 网页里的图片不下载，保持绝对地址；Word 里的图片会解出来，放在输出文件旁边的附件目录里。
- 下载走环境变量里的代理：`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`。

## 当 MCP 服务器用

`{exe} mcp` 在标准输入输出上跑一个 MCP 服务器，只有下面这些工具，不会打开图形界面
（用户要在 typemark 里看文件，让他自己开）：

- `convert_document`：同 `convert`。文字格式的结果随 `preview` 一起带回来；`output` 给 `-` 时不写文件。
- `url_to_markdown`：同 `url`。
- `latex_to_word_math`：一条 LaTeX 公式（不带 `$` 定界符）转成 Word 原生公式 XML（OMML）、MathML
  和线性文本三种形态；`display` 为 true 时是独立成块的公式。转不成时结果里带原因。
{mermaid_tools}- `typemark_info`：版本、可执行文件位置、支持的转换，以及各家 AI 助手登记它的预设。

{mcp_section}"#;

/// `SKILL` 的英文版，占位符相同；`text_for` 按界面语言选用。
const SKILL_EN: &str = r#"---
name: typemark
description: Convert documents with the typemark command line - Markdown to PDF, HTML or Word, HTML, Word or PDF to Markdown, and save the article body of a web page as Markdown. Use it to export a .md file to pdf / docx / html, to read the content of docx / html / pdf files as Markdown, or to save a URL as clean Markdown. Convert Markdown to PDF, HTML or DOCX, import HTML / DOCX / PDF as Markdown, and clip web pages to Markdown, without opening a window.
---

# typemark command line

typemark is a Markdown reader / editor that comes with conversion commands which do not open a window: `{exe}` (version {version}).
All conversions run locally; no Office, TeX or browser is needed. Only the `url` subcommand goes online.

## Converting documents

```
{exe} convert <input>… [--to pdf|html|docx|md] [-o <output>] [--force] [--dark] [--json]
{exe} export <file.md>… [--to pdf|html|docx] [-o <output>] [--force] [--json]
{exe} import <file>… [-o <output>] [--from html|docx|pdf] [--force] [--json]
```

- Markdown (`.md`) converts to `pdf`, `html` and `docx`; `html`, `docx` and `pdf` convert back to Markdown.
- Use the shorthands when the direction is clear: `export` only converts from Markdown and gives PDF unless `--to` is given; `import` only converts HTML / Word / PDF to Markdown.
- `convert` handles both directions: the target format comes from `--to` first, then from the extension of `-o`; it is not needed when converting HTML / Word / PDF back. Markdown input requires `--to`.
- Without `-o`: the output is written next to the input file with the extension changed (`export notes.md` gives `notes.pdf`).
- Several files at once: `export a.md b.md --to pdf` (`-o` is not allowed then).
- An existing output file is an error; add `--force` when overwriting is intended.
- Pipes: `cat a.md | {exe} export - -o -` (`-` is stdin / stdout; when importing from stdin, `--from` gives the input format).
- Formulas in Markdown (`$…$`) come out as typeset formulas in all three output formats; Mermaid diagrams are drawn as images.

```
{exe} export notes.md
{exe} import report.docx
{exe} convert readme.md --to html --dark -o /tmp/readme.html
{exe} export a.md b.md --to pdf --json
```

## Saving a web page as Markdown

```
{exe} url <url> [-o <output.md>] [--timeout 30] [--max-size 20] [--force] [--json]
```

`clip` is an alias of `url`. Only the article body is kept (navigation, sidebars and footers are dropped), relative links are turned into absolute ones,
and the title, source, author and publish date are written into the front matter at the top of the document.
Without `-o` the file name is taken from the URL and the file is written in the current directory. PDF addresses are imported as PDF.

```
{exe} url https://example.com/posts/hello -o hello.md
```

## Reading the result

- Exit code: `0` success, `1` the conversion or download failed, `2` wrong arguments. The reason is written to stderr.
- With `--json`, stdout is a single line of JSON (input, output, bytes, warnings) that is easy for programs to read.
- The result carries `warnings` whenever something is uncertain (structures in a PDF that could not be recognised, layout lost from a Word document, and so on); pass them on to the user.

## Limits (tell the user honestly; do not work around them by hard-coding)

- PDF to Markdown only gets the text: layout, images and tables are not carried over.
- Word and HTML to Markdown only take content and structure, not layout; formatting in Word that does not come from styles is not recognised.
- When a web page generates its content with scripts (single-page apps, pages that require logging in) the result is almost empty and a warning is given - say so, do not retry over and over.
- Images in web pages are not downloaded and keep their absolute addresses; images in Word documents are extracted into the attachments directory next to the output file.
- Downloads use the proxy from the environment: `HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`.

## Using it as an MCP server

`{exe} mcp` runs an MCP server on stdin and stdout with only the tools below; it never opens the GUI
(if the user wants to look at a file in typemark, let them open it):

- `convert_document`: same as `convert`. Text results come back in `preview`; nothing is written when `output` is `-`.
- `url_to_markdown`: same as `url`.
- `latex_to_word_math`: one LaTeX formula (without `$` delimiters) into Word's native equation XML (OMML),
  MathML and a linear text form; `display: true` for a block equation. Failures come back with the reason.
{mermaid_tools}- `typemark_info`: version, executable location, supported conversions, and the presets for registering it in various AI assistants.

{mcp_section}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_text_is_filled_in_and_parses() {
        let text = text();
        assert!(text.starts_with("---\nname: typemark\ndescription: "), "{text}");
        for left in ["{exe}", "{version}", "{mcp_section}", "{mermaid_tools}"] {
            assert!(!text.contains(left), "{left} 还没替换：{text}");
        }
        assert!(text.contains(&format!("（版本 {}）", super::super::mcp::version())), "{text}");
        let json = text.rsplit("```json\n").next().unwrap().split("```").next().unwrap();
        let config: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(config["mcpServers"]["typemark"]["args"], serde_json::json!(["mcp"]));
    }

    #[test]
    fn install_writes_the_file() {
        let dir = std::env::temp_dir().join(format!("typemark-skill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = install(None, Some(&dir)).unwrap();
        assert!(path.ends_with("SKILL.md"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text());
        assert!(install(None, Some(&dir)).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(default_dir().ends_with(".agents/skills/typemark"), "{}", default_dir().display());
    }

    #[test]
    fn assistants_are_found_and_their_snippets_parse() {
        let ids: Vec<&str> = ASSISTANTS.iter().map(|assistant| assistant.id).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "id 不能重复");
        assert_eq!(ASSISTANTS[0].id, "generic");
        for assistant in ASSISTANTS {
            assert!(assistant.skills_dir.ends_with("/skills/typemark"), "{}", assistant.id);
            let snippet = assistant.mcp_snippet();
            match assistant.layout {
                Layout::CodexToml => {
                    let table: toml::Value = toml::from_str(&snippet).unwrap();
                    assert_eq!(table["mcp_servers"][NAME]["args"][0].as_str(), Some("mcp"));
                    assert_eq!(table["mcp_servers"][NAME]["command"].as_str(), Some(super::super::mcp::executable().as_str()));
                }
                Layout::GooseYaml => {
                    assert!(snippet.starts_with("extensions:\n  typemark:\n") && snippet.contains("type: stdio"), "{snippet}");
                }
                _ => {
                    let value: serde_json::Value = serde_json::from_str(&snippet).unwrap();
                    let entry = match assistant.layout {
                        Layout::OpenCode | Layout::ZCode => &value["mcp"]["servers"][NAME],
                        Layout::Amp => &value["amp.mcpServers"][NAME],
                        _ => &value["mcpServers"][NAME],
                    };
                    let command = entry["command"].as_str().or_else(|| entry["command"][0].as_str()).unwrap();
                    assert_eq!(command, super::super::mcp::executable(), "{}", assistant.id);
                    let args = if assistant.layout == Layout::OpenCode { entry["command"][1].as_str() } else { entry["args"][0].as_str() };
                    assert_eq!(args, Some("mcp"));
                }
            }
            if let Some(command) = assistant.mcp_command() {
                assert!(!command.contains("{exe}") && !command.contains("{json}"), "{command}");
            }
        }
        // 不带 --for 的写法和以前一样
        assert!(Assistant::find("nope").is_none());
        assert!(Assistant::find("claude").unwrap().mcp_command().unwrap().starts_with("claude mcp add-json typemark "));
        assert!(Assistant::find("codex").unwrap().mcp_where().contains("~/.codex/config.toml"));
        assert!(ASSISTANTS[0].mcp_where().starts_with("以读 mcpServers"));
        assert!(Assistant::find("trae").unwrap().mcp_where().contains("TRAE"));
    }

    #[test]
    fn skill_text_names_the_assistant_it_was_written_for() {
        let claude = Assistant::find("claude").unwrap();
        let text = text_for(Some(claude));
        assert!(text.contains("在 Claude Code 里登记（写进 ~/.claude.json"), "{text}");
        assert!(text.contains("claude mcp add-json typemark "), "{text}");
        let codex = text_for(Some(Assistant::find("codex").unwrap()));
        assert!(codex.contains("```toml\n[mcp_servers.typemark]"), "{codex}");
        assert!(text_for(None).contains("以读 `mcpServers` 配置段的客户端为例"));
        // 装给谁就落在谁的目录里；这里只往临时目录里写
        let dir = std::env::temp_dir().join(format!("typemark-skill-for-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = install(Some(claude), Some(&dir)).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn paths_with_spaces_stay_one_word() {
        assert_eq!(shell_word("/usr/bin/typemark"), "/usr/bin/typemark");
        assert_eq!(shell_word("/tmp/my files/typemark"), "'/tmp/my files/typemark'");
        assert_eq!(shell_word("/tmp/it's/typemark"), "'/tmp/it'\\''s/typemark'");
        assert_eq!(quoted("C:\\Apps\\typemark.exe", '"'), "\"C:\\\\Apps\\\\typemark.exe\"");
        let snippet = Layout::CodexToml.snippet("C:\\Apps\\typemark.exe");
        let table: toml::Value = toml::from_str(&snippet).unwrap();
        assert_eq!(table["mcp_servers"][NAME]["command"].as_str(), Some("C:\\Apps\\typemark.exe"));
    }
}
