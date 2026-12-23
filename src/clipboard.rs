//! 系统剪贴板里 gpui 管不了的格式：往里放"复制为 Word 公式"要的 `text/html`（公式是 Word 的
//! 原生 OMML，粘进 Word 就是能编辑的公式），往外读粘贴时来源带的 `text/html`（网页、Word
//! 复制的内容转成 Markdown 再粘）。Wayland 用 wl-copy / wl-paste，X11 用 xclip，Windows 用 PowerShell。
//!
//! gpui 的剪贴板接口只收发纯文本、位图与文件列表（Wayland 只接受 text/plain 两族 mime，
//! X11 干脆没把 text/html 编进 atom），HTML 那一路只能绕子进程。

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::tr;

/// 读剪贴板 HTML 最多等多久:来源程序慢慢腾腾不给出数据就放弃,按纯文本粘贴。
const READ_TIMEOUT: Duration = Duration::from_millis(300);

/// 装着一条 Word 原生公式的 HTML（Word 自己复制公式时放进剪贴板的也是这种写法）。
pub fn word_math_html(omml: &str) -> String {
    format!(
        "<html xmlns:o=\"urn:schemas-microsoft-com:office:office\" \
         xmlns:w=\"urn:schemas-microsoft-com:office:word\" \
         xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\">\
         <head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\"></head>\
         <body><!--StartFragment--><p>{omml}</p><!--EndFragment--></body></html>"
    )
}

/// 读剪贴板里的 `text/html`。工具不存在、来源没提供这一路、超时都返回 None（调用方退回纯文本），
/// 不打扰用户。
pub fn read_html() -> Option<String> {
    let mut command = html_reader();
    command.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null());
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // 输出贴着子进程读完（网页的 HTML 可能超过管道缓冲），读放在单独线程；主线程等结果或超时
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut bytes = Vec::new();
        let _ = std::io::BufReader::new(stdout).read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let deadline = Instant::now() + READ_TIMEOUT;
    let bytes = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()?;
    let _ = child.kill();
    let _ = child.wait();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

/// 读剪贴板 HTML 的命令:Wayland 用 wl-paste,X11 用 xclip,Windows 用 PowerShell。
fn html_reader() -> Command {
    if cfg!(target_os = "windows") {
        let mut command = crate::spawn::command("powershell");
        command.args(["-NoProfile", "-NonInteractive", "-Command", "Get-Clipboard -TextFormatType Html"]);
        return command;
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty());
    if wayland {
        let mut command = crate::spawn::command("wl-paste");
        command.args(["-t", "text/html"]);
        command
    } else {
        let mut command = crate::spawn::command("xclip");
        command.args(["-selection", "clipboard", "-t", "text/html", "-o"]);
        command
    }
}

/// 把一段 HTML 以 `text/html` 放进系统剪贴板。失败时返回给用户看的原因。
pub fn copy_html(html: &str) -> Result<(), String> {
    if cfg!(target_os = "windows") {
        let status = crate::spawn::command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", "Set-Clipboard -AsHtml -Value $env:TYPEMARK_CLIPBOARD"])
            .env("TYPEMARK_CLIPBOARD", html)
            .status()
            .map_err(|err| tr!("启动 PowerShell 失败：{}", err))?;
        return status.success().then_some(()).ok_or_else(|| tr!("PowerShell 写剪贴板失败").to_string());
    }
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty());
    let mut command = if wayland { crate::spawn::command("wl-copy") } else {
        let mut command = crate::spawn::command("xclip");
        command.args(["-selection", "clipboard"]);
        command
    };
    command.args(["-t", "text/html"]).stdout(Stdio::null()).stderr(Stdio::null());
    feed(&mut command, html)
}

/// 起一个从标准输入读内容的程序，把 `input` 喂给它。
fn feed(command: &mut Command, input: &str) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command.stdin(Stdio::piped()).spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => tr!("系统里没有 {}，装上它才能往剪贴板里放公式", program),
        _ => tr!("启动 {} 失败：{}", program, err),
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    let status = child.wait().map_err(|err| tr!("{} 没有正常结束：{}", program, err))?;
    status.success().then_some(()).ok_or_else(|| tr!("{} 写剪贴板失败", program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_math_is_wrapped_in_the_html_word_reads() {
        let html = word_math_html("<m:oMathPara><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></m:oMathPara>");
        assert!(html.contains("xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\""), "{html}");
        assert!(html.contains("charset=utf-8") && html.contains("<!--StartFragment--><p><m:oMathPara>"), "{html}");
        assert!(html.ends_with("</m:oMathPara></p><!--EndFragment--></body></html>"));
    }

    #[test]
    fn missing_clipboard_tools_are_reported() {
        let mut command = Command::new("typemark-no-such-clipboard-tool");
        assert!(feed(&mut command, "x").unwrap_err().contains("没有 typemark-no-such-clipboard-tool"));
    }
}
