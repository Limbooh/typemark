//! `typemark url`：下载网页，转成 Markdown。只留正文，地址补全，标题和来源写进属性区（见 `importers::webpage`）。
//! 走环境变量里的代理（`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use crate::{config::Config, importers};
use url::Url;

use super::convert::write;

pub struct Fetched {
    /// 跟完重定向之后的地址。
    pub url: String,
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Clipped {
    pub url: String,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub bytes: u64,
    pub warnings: Vec<String>,
}

impl Clipped {
    pub fn message(&self) -> String {
        format!("{} → {}（{}）", self.url, self.output, super::human_size(self.bytes))
    }
}

/// 默认的下载上限。
pub const DEFAULT_MAX_BYTES: u64 = 20 * 1024 * 1024;

/// 下载一个地址：限时、限大小，最多跟十次重定向。
pub fn fetch(address: &str, timeout: Duration, max_bytes: u64) -> Result<Fetched, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(10)
        .user_agent(format!("typemark/{} (+{PROJECT_URL})", env!("CARGO_PKG_VERSION")))
        .accept("text/html, application/xhtml+xml, application/pdf;q=0.9, */*;q=0.8")
        .build()
        .into();
    let mut response = agent.get(address).call().map_err(describe)?;
    let content_type = response.headers().get("content-type").and_then(|value| value.to_str().ok()).map(str::to_string);
    let url = ureq::ResponseExt::get_uri(&response).to_string();
    let bytes = response.body_mut().with_config().limit(max_bytes).read_to_vec().map_err(describe)?;
    Ok(Fetched { url, bytes, content_type })
}

const PROJECT_URL: &str = "https://gitee.com/limbooh/typemark";

fn describe(err: ureq::Error) -> String {
    match &err {
        ureq::Error::StatusCode(code) => format!("服务器返回 HTTP {code}"),
        ureq::Error::Timeout(_) => "等得太久，服务器没有在限时内回完（--timeout 调大一点再试）".into(),
        ureq::Error::HostNotFound => "找不到这个域名".into(),
        ureq::Error::ConnectionFailed => "连不上服务器".into(),
        ureq::Error::InvalidProxyUrl => "代理地址不对（看环境变量 HTTPS_PROXY / HTTP_PROXY / ALL_PROXY）".into(),
        ureq::Error::BodyExceedsLimit(limit) => format!("网页超过大小上限（{limit}，--max-size 调大一点再试）"),
        other => other.to_string(),
    }
}

/// 下载并转成 Markdown，写到 `output`（不给就按网址里的文件名写在当前目录）。
#[allow(clippy::too_many_arguments)]
pub fn clip(
    address: &str,
    output: Option<&Path>,
    timeout: Duration,
    max_bytes: u64,
    force: bool,
    attachments_dir: Option<&str>,
    config: &Config,
) -> Result<Clipped, String> {
    let parsed = Url::parse(address.trim()).map_err(|_| format!("网址不对：{address}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("只支持 http 和 https 开头的网址：{address}"));
    }
    // 有的站点不用 HTTP 重定向，而是回一张带 <meta http-equiv="refresh"> 的小页面：跟着走，最多五跳
    let (page, mime) = {
        let mut current = address.trim().to_string();
        let mut page = fetch(&current, timeout, max_bytes)?;
        for _ in 0..5 {
            let mime = mime_of(&page);
            let is_pdf = mime == "application/pdf" || current.to_ascii_lowercase().ends_with(".pdf");
            let next = if is_pdf { None } else { importers::refresh_target(&importers::decode_html(&page.bytes), &page.url) };
            match next {
                Some(next) if next != page.url => {
                    current = next;
                    page = fetch(&current, timeout, max_bytes)?;
                }
                _ => break,
            }
        }
        let mime = mime_of(&page);
        (page, mime)
    };
    let is_pdf = mime == "application/pdf" || page.url.to_ascii_lowercase().ends_with(".pdf");
    if !is_pdf && !matches!(mime.as_str(), "" | "text/html" | "application/xhtml+xml" | "text/plain" | "application/octet-stream") {
        return Err(format!("这个地址返回的不是网页，是 {mime}；只处理 HTML 页面和 PDF"));
    }
    let output = output.map(Path::to_path_buf).unwrap_or_else(|| default_output(&parsed));
    super::output_ready(&output, force)?;
    let out_dir = output.parent().filter(|parent| !parent.as_os_str().is_empty()).map(Path::to_path_buf);
    let attachments_dir = attachments_dir.map(str::to_string).unwrap_or_else(|| config.attachments_dir().to_string());
    let (markdown, mut warnings, title) = if is_pdf {
        let document = importers::pdf(&page.bytes)?;
        (document.markdown, document.warnings, None)
    } else {
        let opts = importers::Options { base_dir: out_dir.as_deref(), attachments_dir: &attachments_dir };
        let page_markdown = importers::webpage(&importers::decode_html(&page.bytes), &page.url, &opts)?;
        let title = page_markdown.markdown.lines().find_map(|line| line.strip_prefix("# ").map(str::to_string));
        (page_markdown.markdown, page_markdown.warnings, title)
    };
    // 靠脚本生成内容的页面（单页应用）转出来几乎是空的：原文很长、文字很少就是这种情况
    let letters = markdown.chars().filter(|c| c.is_alphanumeric()).count();
    if !is_pdf && letters < 200 && page.bytes.len() > 20_000 {
        warnings.push("网页原文很长，转出来的文字却很少：这个页面的内容多半是脚本生成的，命令行拿不到".into());
    }
    let bytes = markdown.len() as u64;
    write(&output, markdown.as_bytes())?;
    Ok(Clipped { url: page.url, output: output.display().to_string(), title, bytes, warnings })
}

/// 响应的类型（`; charset=…` 之前的那一段，小写）。
fn mime_of(page: &Fetched) -> String {
    page.content_type.as_deref().unwrap_or_default().split(';').next().unwrap_or_default().trim().to_ascii_lowercase()
}

/// 没给输出文件时：取网址路径的最后一段当文件名（去掉扩展名，特殊字符换成下划线），加 `.md`。
fn default_output(url: &Url) -> PathBuf {
    let last = percent_decode(url.path_segments().and_then(|segments| segments.filter(|segment| !segment.is_empty()).next_back()).unwrap_or_default());
    let stem = last.rsplit_once('.').filter(|(_, extension)| extension.is_ascii() && extension.len() <= 5).map_or(last.as_str(), |(stem, _)| stem);
    let mut name: String = stem.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    name = name.trim_matches('.').to_string();
    if name.is_empty() {
        name = "index".into();
    }
    if name.len() > 80 {
        name = name.chars().take(40).collect();
    }
    PathBuf::from(format!("{name}.md"))
}

/// 把 `%E7%AC%94` 这样的转义还原成字符；写得不完整的原样留着。
fn percent_decode(text: &str) -> String {
    let (bytes, mut out, mut at) = (text.as_bytes(), Vec::with_capacity(text.len()), 0);
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(std::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or(""), 16) {
                out.push(byte);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output_of(url: &str) -> String {
        default_output(&Url::parse(url).unwrap()).display().to_string()
    }

    #[test]
    fn output_names_come_from_the_url() {
        assert_eq!(output_of("https://example.com/posts/hello-world.html?x=1"), "hello-world.md");
        assert_eq!(output_of("https://example.com/posts/hello-world/"), "hello-world.md");
        assert_eq!(output_of("https://example.com/"), "index.md");
        assert_eq!(output_of("https://example.com/a.b.c"), "a.b.md");
        assert_eq!(output_of("https://example.com/%E7%AC%94%E8%AE%B0:1"), "笔记_1.md");
        assert_eq!(percent_decode("a%2Fb%zz%c3"), "a/b%zz\u{FFFD}");
        assert_eq!(output_of("https://example.com/notes/2026"), "2026.md");
    }

    #[test]
    fn only_web_addresses_are_accepted() {
        let config = Config::default();
        let error = clip("file:///etc/passwd", None, Duration::from_secs(1), 1024, false, None, &config).unwrap_err();
        assert!(error.contains("只支持 http 和 https"), "{error}");
        assert!(clip("not a url", None, Duration::from_secs(1), 1024, false, None, &config).unwrap_err().contains("网址不对"));
    }
}
