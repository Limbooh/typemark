//! `typemark skill`：给 AI 助手的技能文件（SKILL.md）。内容跟着版本走：命令、例子、限制、MCP 的接法。

use std::path::{Path, PathBuf};

use crate::config;

/// 技能名，也是目录名。
pub const NAME: &str = "typemark";

pub fn default_dir() -> PathBuf {
    config::home_dir().join(".agents").join("skills").join(NAME)
}

/// 技能文件的内容：可执行文件的绝对路径和版本写死在里面，助手照着抄就能用。
pub fn text() -> String {
    let exe = super::mcp::executable();
    let mcp_config = serde_json::to_string_pretty(&super::mcp::mcp_config()).unwrap_or_default();
    SKILL.replace("{exe}", &exe).replace("{version}", super::mcp::version()).replace("{mcp_config}", &mcp_config)
}

/// 把技能文件写进 `dir`（不给就是默认目录），返回文件路径。已有的文件直接换掉——内容跟着版本更新。
pub fn install(dir: Option<&Path>) -> Result<PathBuf, String> {
    let dir = dir.map(Path::to_path_buf).unwrap_or_else(default_dir);
    std::fs::create_dir_all(&dir).map_err(|err| format!("建不出目录 {}：{err}", dir.display()))?;
    let path = dir.join("SKILL.md");
    std::fs::write(&path, text()).map_err(|err| format!("写不进 {}：{err}", path.display()))?;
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
```

- Markdown（`.md`）转成 `pdf`、`html`、`docx`；`html`、`docx`、`pdf` 转回 Markdown。
- 目标格式先看 `--to`，再看 `-o` 的扩展名；从 HTML / Word / PDF 转回时不用写。Markdown 输入必须写 `--to`。
- 不给 `-o`：输出写在输入文件旁边，只换扩展名（`笔记.md --to pdf` 得到 `笔记.pdf`）。
- 一次转多个：`convert a.md b.md --to pdf`（这时不能给 `-o`）。
- 输出文件已经存在会报错；确认要覆盖再加 `--force`。
- 走管道：`cat a.md | {exe} convert - --to html -o -`（`-` 是标准输入 / 标准输出，输入格式用 `--from` 指定，默认 md）。
- Markdown 里的公式（`$…$`）在三种输出里都是排好版的公式；Mermaid 图会画成图片。

```
{exe} convert 笔记.md --to pdf
{exe} convert 报告.docx -o 报告.md
{exe} convert 说明.md --to html --dark -o /tmp/说明.html
{exe} convert a.md b.md --to pdf --json
```

## 把网页存成 Markdown

```
{exe} url <网址> [-o <输出.md>] [--timeout 30] [--max-size 20] [--force] [--json]
```

只留文章正文（导航、侧栏、页脚去掉），相对链接补成绝对地址，标题、来源、作者、发布时间写在文档开头的属性区里。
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

`{exe} mcp` 在标准输入输出上跑一个 MCP 服务器，有三个工具：

- `convert_document`：同 `convert`。文字格式的结果随 `preview` 一起带回来；`output` 给 `-` 时不写文件。
- `url_to_markdown`：同 `url`。
- `typemark_info`：版本、可执行文件位置、支持的转换。

注册方式（以读 `mcpServers` 配置段的客户端为例）：

```json
{mcp_config}
```
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_text_is_filled_in_and_parses() {
        let text = text();
        assert!(text.starts_with("---\nname: typemark\ndescription: "), "{text}");
        assert!(!text.contains("{exe}") && !text.contains("{version}") && !text.contains("{mcp_config}"), "{text}");
        assert!(text.contains(&format!("（版本 {}）", super::super::mcp::version())), "{text}");
        let json = text.rsplit("```json\n").next().unwrap().split("```").next().unwrap();
        let config: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(config["mcpServers"]["typemark"]["args"], serde_json::json!(["mcp"]));
    }

    #[test]
    fn install_writes_the_file() {
        let dir = std::env::temp_dir().join(format!("typemark-skill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = install(Some(&dir)).unwrap();
        assert!(path.ends_with("SKILL.md"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text());
        assert!(install(Some(&dir)).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(default_dir().ends_with(".agents/skills/typemark"), "{}", default_dir().display());
    }
}
