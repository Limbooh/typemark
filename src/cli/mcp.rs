//! `typemark mcp`：标准输入输出上的 MCP 服务器（JSON-RPC 2.0，一行一条消息），给 AI 助手用。
//! 只实现一个服务器需要的几样：握手、列工具、调工具。标准输出除了协议消息什么都不写。

use std::io::{BufRead, Write};

use serde_json::{Value, json};
use crate::cli::{convert, web};
use crate::tr;

/// 这个服务器跟得上的协议版本；客户端要的版本不在里面时回最新的一个。
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// 可执行文件现在的位置：注册 MCP 服务器、装技能时要把绝对路径告诉对方。
pub fn executable() -> String {
    std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_else(|_| "typemark".to_string())
}

/// 注册这个 MCP 服务器的配置片段（`mcpServers` 那一段）。
pub fn mcp_config() -> Value {
    json!({ "mcpServers": { "typemark": { "command": executable(), "args": ["mcp"] } } })
}

/// 一直读到标准输入结束。返回退出码。
pub fn serve() -> i32 {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        if line.trim().is_empty() {
            continue;
        }
        let replies = match serde_json::from_str::<Value>(&line) {
            Ok(value) => replies_for(&value),
            Err(err) => vec![error(Value::Null, -32700, &tr!("消息不是合法的 JSON：{}", err))],
        };
        let mut failed = false;
        for reply in replies {
            if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
                failed = true;
                break;
            }
        }
        if failed {
            return 1;
        }
    }
    0
}

/// 一条消息的回应：通知（没有 `id`）不回；旧协议允许把一批消息放进一个数组，逐条回。
fn replies_for(message: &Value) -> Vec<Value> {
    let one = |item: &Value| handle(item);
    let replies: Vec<Value> = match message {
        Value::Array(items) => items.iter().map(one).collect(),
        value => vec![one(value)],
    };
    replies.into_iter().filter(|reply| !reply.is_null()).collect()
}

fn handle(message: &Value) -> Value {
    let Some(object) = message.as_object() else {
        return error(Value::Null, -32600, tr!("消息必须是一个 JSON 对象"));
    };
    let Some(id) = object.get("id").filter(|id| !id.is_null()) else {
        return Value::Null;
    };
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Value::Null;
    };
    let params = object.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "resources/list" => Ok(json!({ "resources": [] })),
        "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        // 工具自己没跑成（文件不存在、格式认不出）是结果里的 isError，让模型看到原因；参数不对才是协议错误
        "tools/call" => call(&params).map_or_else(
            |(code, message)| if code == -32602 { Err((-32602, message)) } else { Ok(json!({ "content": [{ "type": "text", "text": message }], "isError": true })) },
            |(structured, text)| Ok(json!({ "content": [{ "type": "text", "text": text }], "structuredContent": structured, "isError": false })),
        ),
        _ => Err((-32601, tr!("不支持的方法：{}", method))),
    };
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error(id.clone(), code, &message),
    }
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn initialize(params: &Value) -> Value {
    let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOLS[0]);
    let protocol = if PROTOCOLS.contains(&requested) { requested } else { PROTOCOLS[0] };
    json!({
        "protocolVersion": protocol,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "typemark", "version": version() },
        "instructions": tr!(
            "typemark 在本机做文档转换，不开窗口。Markdown 转 PDF / HTML / Word 用 convert_document；把网页存成 Markdown \
             用 url_to_markdown；版本和支持的格式看 typemark_info。导入 PDF 只拿得到文字；网页靠脚本生成内容时转出来几乎是空的。\
             输出文件默认写在输入文件旁边，已存在的文件要带 force 才覆盖。命令行用法：{} --help",
            executable()
        ),
    })
}

fn tools() -> Vec<Value> {
    let result_schema = json!({
        "type": "object",
        "properties": {
            "input": { "type": "string" },
            "output": { "type": "string" },
            "format": { "type": "string" },
            "bytes": { "type": "number" },
            "warnings": { "type": "array", "items": { "type": "string" } },
            "preview": { "type": "string" },
        },
        "required": ["input", "output", "format", "bytes", "warnings"]
    });
    vec![
        json!({
            "name": "convert_document",
            "description": "Convert documents without opening a window: Markdown (.md) to PDF, HTML or Word (.docx); HTML, Word or PDF to Markdown. \
                The output file is written next to the input with the new extension unless `output` is given; text results also come back as `preview`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "input": { "type": "string", "description": "Path of the file to convert (.md, .html, .docx or .pdf)." },
                    "output": { "type": "string", "description": "Where to write the result. Omit: next to the input with the new extension. \"-\": return the text in `preview` without writing a file (HTML and Markdown only)." },
                    "to": { "type": "string", "enum": ["pdf", "html", "docx", "md"], "description": "Target format. Defaults to the extension of `output`; HTML / Word / PDF input defaults to md; Markdown input needs it." },
                    "dark": { "type": "boolean", "description": "Dark colour scheme for HTML output." },
                    "force": { "type": "boolean", "description": "Overwrite the output file if it already exists." },
                    "attachments": { "type": "array", "items": { "type": "string" }, "description": "Extra directories (relative to the input) to look in for images with relative paths." }
                },
                "required": ["input"]
            },
            "outputSchema": result_schema,
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": false }
        }),
        json!({
            "name": "url_to_markdown",
            "description": "Fetch a web page and save it as a Markdown file: keeps the main article, drops navigation, sidebars and footers, \
                turns relative links into absolute ones, and writes title, source, author and publish date into the front matter. \
                PDF URLs are imported as text. Pages whose content is generated by scripts come out nearly empty (a warning says so). \
                Images are not downloaded.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "http(s) address of the page." },
                    "output": { "type": "string", "description": "Path of the .md file to write. Omit: a name taken from the URL, in the current directory." },
                    "force": { "type": "boolean", "description": "Overwrite the output file if it already exists." },
                    "timeout_seconds": { "type": "number", "description": "Overall time limit for the download (default 30)." }
                },
                "required": ["url"]
            },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Final address after redirects." },
                    "output": { "type": "string" },
                    "title": { "type": "string" },
                    "bytes": { "type": "number" },
                    "warnings": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["url", "output", "bytes", "warnings"]
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": true, "idempotentHint": true, "openWorldHint": true }
        }),
        json!({
            "name": "typemark_info",
            "description": "Version, executable path and supported conversions of the installed typemark, plus the MCP registration snippet and the skill directory.",
            "inputSchema": { "type": "object", "properties": {} },
            "outputSchema": {
                "type": "object",
                "properties": {
                    "version": { "type": "string" },
                    "executable": { "type": "string" },
                    "conversions": { "type": "array", "items": { "type": "string" } },
                    "mcp_config": {
                        "type": "object",
                        "properties": { "mcpServers": { "type": "object", "additionalProperties": true } },
                        "required": ["mcpServers"]
                    },
                    "skill": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "default_dir": { "type": "string" },
                            "install_command": { "type": "string" },
                            "assistants": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "id": { "type": "string" },
                                        "name": { "type": "string" },
                                        "skill_file": { "type": "string" },
                                        "mcp_file": { "type": ["string", "null"] },
                                        "mcp_snippet": { "type": "string" },
                                        "mcp_command": { "type": ["string", "null"] },
                                        "note": { "type": "string" }
                                    },
                                    "required": ["id", "name", "skill_file", "mcp_file", "mcp_snippet", "mcp_command", "note"]
                                }
                            }
                        },
                        "required": ["name", "default_dir", "install_command", "assistants"]
                    }
                },
                "required": ["version", "executable", "conversions", "mcp_config", "skill"]
            },
            "annotations": { "readOnlyHint": true, "openWorldHint": false }
        }),
    ]
}

/// 调一个工具：返回（结构化结果，给人读的文字）。工具执行失败是 `Err((代码, 原因))`，只有"没有这个工具"是协议错误。
fn call(params: &Value) -> Result<(Value, String), (i64, String)> {
    let name = params.get("name").and_then(Value::as_str).ok_or_else(|| (-32602, tr!("tools/call 缺少 name").to_string()))?;
    let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let failed = |message: String| (-32000, message);
    let config = crate::config::load();
    let structured = match name {
        "convert_document" => {
            let input = required(&arguments, "input")?;
            if input == "-" {
                return Err(failed(tr!("MCP 模式下标准输入被协议占着，input 请给文件路径").into()));
            }
            let input = std::path::PathBuf::from(input);
            let output = match text(&arguments, "output")? {
                Some(path) => Some(std::path::PathBuf::from(path)),
                None => None,
            };
            let request = convert::Request {
                input: &input,
                output: output.as_deref(),
                to: kind(&arguments, "to")?,
                from: None,
                dark: flag(&arguments, "dark")?,
                force: flag(&arguments, "force")?,
                attachments: strings(&arguments, "attachments")?,
                attachments_dir: None,
            };
            to_value(convert::run_inline(&request, &config).map_err(failed)?)
        }
        "url_to_markdown" => {
            let url = required(&arguments, "url")?;
            let output = match text(&arguments, "output")? {
                Some(path) => Some(std::path::PathBuf::from(path)),
                None => None,
            };
            let timeout = match arguments.get("timeout_seconds") {
                None | Some(Value::Null) => 30.0,
                Some(value) => value.as_f64().filter(|seconds| *seconds > 0.0 && *seconds <= 600.0).ok_or_else(|| failed(tr!("timeout_seconds 要是 0 到 600 之间的秒数").into()))?,
            };
            let clipped = web::clip(&url, output.as_deref(), std::time::Duration::from_secs_f64(timeout), web::DEFAULT_MAX_BYTES, flag(&arguments, "force")?, None, &config)
                .map_err(failed)?;
            to_value(clipped)
        }
        "typemark_info" => json!({
            "version": version(),
            "executable": executable(),
            "conversions": ["md → pdf", "md → html", "md → docx", "html → md", "docx → md", "pdf → md", "url (html, pdf) → md"],
            "mcp_config": mcp_config(),
            "skill": {
                "name": "typemark",
                "default_dir": super::skill::default_dir().display().to_string(),
                "install_command": format!("{} skill install", executable()),
                "assistants": super::skill::ASSISTANTS.iter().map(|assistant| json!({
                    "id": assistant.id,
                    "name": tr!(assistant.name),
                    "skill_file": assistant.skill_file().display().to_string(),
                    "mcp_file": assistant.mcp_file,
                    "mcp_snippet": assistant.mcp_snippet(),
                    "mcp_command": assistant.mcp_command(),
                    "note": assistant.note(),
                })).collect::<Vec<_>>(),
            }
        }),
        other => return Err((-32602, tr!("没有这个工具：{}", other))),
    };
    Ok((structured.clone(), serde_json::to_string_pretty(&structured).unwrap_or_default()))
}

fn to_value<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn text(arguments: &Value, key: &str) -> Result<Option<String>, (i64, String)> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err((-32602, tr!("{} 要是字符串", key))),
    }
}

fn flag(arguments: &Value, key: &str) -> Result<bool, (i64, String)> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err((-32602, tr!("{} 要是 true 或 false", key))),
    }
}

fn strings(arguments: &Value, key: &str) -> Result<Vec<String>, (i64, String)> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items.iter().map(|item| item.as_str().map(str::to_string).ok_or_else(|| (-32602, tr!("{} 要是字符串数组", key)))).collect(),
        Some(_) => Err((-32602, tr!("{} 要是字符串数组", key))),
    }
}

fn kind(arguments: &Value, key: &str) -> Result<Option<convert::Kind>, (i64, String)> {
    match text(arguments, key)? {
        None => Ok(None),
        Some(name) => convert::Kind::from_name(&name).map(Some).ok_or_else(|| (-32602, tr!("{} 只能是 pdf、html、docx 或 md", key))),
    }
}

/// 必填的字符串参数。
fn required(arguments: &Value, key: &str) -> Result<String, (i64, String)> {
    text(arguments, key)?.ok_or_else(|| (-32602, tr!("{} 必填", key)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(line: &str) -> Vec<Value> {
        line.split('\n')
            .filter(|line| !line.trim().is_empty())
            .map(|line| match serde_json::from_str(line) {
                Ok(value) => replies_for(&value),
                Err(err) => vec![error(Value::Null, -32700, &format!("消息不是合法的 JSON：{err}"))],
            })
            .flatten()
            .collect()
    }

    #[test]
    fn handshake_lists_tools_and_pings() {
        let reply = send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{}}}"#).remove(0);
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(reply["result"]["serverInfo"]["name"], "typemark");
        assert!(reply["result"]["instructions"].as_str().unwrap().contains("convert_document"));
        assert!(send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_empty());
        let reply = send(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).remove(0);
        let names: Vec<&str> = reply["result"]["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["convert_document", "url_to_markdown", "typemark_info"]);
        // schema 里不留没有任何约束的空对象：客户端没法校验，官方检查器也会警告
        fn bare_schemas(schema: &Value) -> usize {
            let mut count = usize::from(schema.as_object().is_some_and(|map| map.is_empty()));
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                count += properties.values().map(bare_schemas).sum::<usize>();
            }
            if let Some(items) = schema.get("items").filter(|items| items.is_object()) {
                count += bare_schemas(items);
            }
            count
        }
        for tool in reply["result"]["tools"].as_array().unwrap() {
            assert_eq!(bare_schemas(&tool["inputSchema"]), 0, "{} 的 inputSchema", tool["name"]);
            assert_eq!(bare_schemas(&tool["outputSchema"]), 0, "{} 的 outputSchema", tool["name"]);
        }
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#)[0]["result"], json!({}));
        let unknown = PROTOCOLS[0];
        let reply = send(r#"{"jsonrpc":"2.0","id":4,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#).remove(0);
        assert_eq!(reply["result"]["protocolVersion"], unknown);
    }

    #[test]
    fn bad_messages_get_protocol_errors() {
        assert_eq!(send("not json")[0]["error"]["code"], -32700);
        assert_eq!(send("42")[0]["error"]["code"], -32600);
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":5,"method":"nope"}"#)[0]["error"]["code"], -32601);
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"nope"}}"#)[0]["error"]["code"], -32602);
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"convert_document"}}"#)[0]["error"]["code"], -32602);
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"convert_document","arguments":{"input":42}}}"#)[0]["error"]["code"], -32602);
        // 工具没跑成是结果里的 isError，不是协议错误
        assert_eq!(send(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"convert_document","arguments":{"input":"-"}}}"#)[0]["result"]["isError"], true);
        // 旧协议允许把一批消息放进数组
        let two = send(r#"[{"jsonrpc":"2.0","id":10,"method":"ping"},{"jsonrpc":"2.0","id":11,"method":"ping"}]"#);
        assert_eq!(two.len(), 2);
    }

    #[test]
    fn info_and_a_real_conversion() {
        let info = call(&json!({ "name": "typemark_info", "arguments": {} })).unwrap().0;
        assert_eq!(info["version"], version());
        assert_eq!(info["mcp_config"]["mcpServers"]["typemark"]["args"], json!(["mcp"]));
        let dir = std::env::temp_dir().join(format!("typemark-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("in.md");
        std::fs::write(&input, "# 标题\n\n正文 $x^2$\n").unwrap();
        let done = call(&json!({ "name": "convert_document", "arguments": { "input": input.display().to_string(), "to": "html" } })).unwrap().0;
        assert_eq!(done["format"], "html");
        assert!(done["output"].as_str().unwrap().ends_with("in.html") && std::fs::metadata(dir.join("in.html")).is_ok(), "{done}");
        assert!(done["preview"].as_str().unwrap().len() <= 4200, "{done}");
        // 已存在不覆盖；force 才覆盖
        assert!(call(&json!({ "name": "convert_document", "arguments": { "input": input.display().to_string(), "to": "html" } })).is_err());
        assert!(call(&json!({ "name": "convert_document", "arguments": { "input": input.display().to_string(), "to": "html", "force": true } })).is_ok());
        // output 给 "-" 是内联取文：不能在服务器的当前目录里落一个叫 "-" 的文件（以前会）
        let stray = std::path::Path::new("-");
        let stray_before = stray.exists();
        let back = call(&json!({ "name": "convert_document", "arguments": { "input": dir.join("in.html").display().to_string(), "output": "-" } })).unwrap().0;
        assert_eq!(back["output"], "-");
        assert!(back["preview"].as_str().unwrap().contains("标题"));
        assert_eq!(stray.exists(), stray_before, "output 为 \"-\" 时不该写文件");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
