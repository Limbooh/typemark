//! `typemark url`：下载网页，转成 Markdown。只留正文，地址补全，标题和来源写进属性区（见 `importers::webpage`）。
//! 走环境变量里的代理（`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`）。

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use crate::tr;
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
        tr!("{} → {}（{}）", self.url, self.output, super::human_size(self.bytes))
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
        ureq::Error::StatusCode(code) => tr!("服务器返回 HTTP {}", code),
        ureq::Error::Timeout(_) => tr!("等得太久，服务器没有在限时内回完（--timeout 调大一点再试）").into(),
        ureq::Error::HostNotFound => tr!("找不到这个域名").into(),
        ureq::Error::ConnectionFailed => tr!("连不上服务器").into(),
        ureq::Error::InvalidProxyUrl => tr!("代理地址不对（看环境变量 HTTPS_PROXY / HTTP_PROXY / ALL_PROXY）").into(),
        ureq::Error::BodyExceedsLimit(limit) => tr!("网页超过大小上限（{}，--max-size 调大一点再试）", limit),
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
    let parsed = Url::parse(address.trim()).map_err(|_| tr!("网址不对：{}", address))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(tr!("只支持 http 和 https 开头的网址：{}", address));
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
        return Err(tr!("这个地址返回的不是网页，是 {}；只处理 HTML 页面和 PDF", mime));
    }
    let output = output.map(Path::to_path_buf).unwrap_or_else(|| default_output(&parsed));
    super::output_ready(&output, force)?;
    let out_dir = output.parent().filter(|parent| !parent.as_os_str().is_empty()).map(Path::to_path_buf);
    let attachments_dir = attachments_dir.map(str::to_string).unwrap_or_else(|| config.attachments_dir().to_string());
    let (markdown, mut warnings, title) = if is_pdf {
        let document = importers::pdf(&page.bytes)?;
        (document.markdown, document.warnings, None)
    } else {
        let html = importers::decode_html(&page.bytes);
        let opts = importers::Options { base_dir: out_dir.as_deref(), attachments_dir: &attachments_dir };
        let page_markdown = importers::webpage(&html, &page.url, &opts)?;
        let title = page_markdown.markdown.lines().find_map(|line| line.strip_prefix("# ").map(str::to_string));
        let markdown = page_markdown.markdown;
        let mut warnings = page_markdown.warnings;
        // 转出来的文字很少时，先看是不是验证页和登录页：这两种情况交出去的文件没有用
        let letters = markdown.chars().filter(|c| c.is_alphanumeric()).count();
        if letters < SHORT_PAGE && is_verification_page(&markdown, &page.url) {
            return Err(tr!(
                "被人机验证拦住了，没有拿到正文：{}。在浏览器里打开一次、过了验证再试；或者把网页另存成 HTML，用 convert 转换",
                page.url
            ));
        }
        if letters < SHORT_PAGE && has_login_words(&markdown) && has_password_input(&html) {
            warnings.push(tr!("这个页面像是登录页：内容要登录以后才看得到，转出来的多半不是你要的东西").into());
        }
        (markdown, warnings, title)
    };
    // 靠脚本生成内容的页面（单页应用）转出来几乎是空的：原文很长、文字很少就是这种情况
    let letters = markdown.chars().filter(|c| c.is_alphanumeric()).count();
    if !is_pdf && letters < 200 && page.bytes.len() > 20_000 {
        warnings.push(tr!("网页原文很长，转出来的文字却很少：这个页面的内容多半是脚本生成的，命令行拿不到").into());
    }
    let bytes = markdown.len() as u64;
    write(&output, markdown.as_bytes())?;
    Ok(Clipped { url: page.url, output: output.display().to_string(), title, bytes, warnings })
}

/// 文字少于这个数的页面才去猜是不是验证页、登录页（正常文章很少这么短）。
const SHORT_PAGE: usize = 1500;

/// 反爬验证页：地址里有 captcha；或者页面很短，文字就是让人做验证的那几句话
/// （正常文章也可能提到"验证码"，所以长了就不猜）。
fn is_verification_page(markdown: &str, url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    if ["captcha", "wappoc_", "/challenge"].iter().any(|part| url.contains(part)) {
        return true;
    }
    if markdown.chars().filter(|c| c.is_alphanumeric()).count() >= 300 {
        return false;
    }
    const MARKERS: &[&str] = &[
        "完成验证", "完成安全验证", "人机验证", "滑动验证", "验证码", "环境异常", "are you a robot", "verify you are human",
        "unusual traffic", "just a moment", "checking your browser", "access denied", "security check",
    ];
    let text = markdown.to_lowercase();
    MARKERS.iter().any(|marker| text.contains(marker))
}

fn has_login_words(markdown: &str) -> bool {
    let text = markdown.to_lowercase();
    ["sign in", "log in", "login", "登录", "登入"].iter().any(|word| text.contains(word))
}

/// 页面里有没有密码输入框（`<input … type=password …>`）。
fn has_password_input(html: &str) -> bool {
    let html = html.to_ascii_lowercase();
    let mut rest = html.as_str();
    while let Some(at) = rest.find("<input") {
        let tag = &rest[at..];
        let end = tag.find('>').unwrap_or(tag.len()).min(400);
        // 只认 type 这一个属性：去掉空白和引号再比，name="password_hint" 这样的不算
        let normalized: String = tag[..end].chars().filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'')).collect();
        if normalized.contains("type=password") {
            return true;
        }
        rest = &tag[6.min(tag.len())..];
    }
    false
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
    fn verification_and_login_pages_are_recognised() {
        let captcha = "---\nsource: \"https://mp.weixin.qq.com/mp/wappoc_appmsgcaptcha?x=1\"\n---\n\n## 环境异常\n\n当前环境异常，完成验证后即可继续访问。";
        assert!(is_verification_page(captcha, "https://mp.weixin.qq.com/mp/wappoc_appmsgcaptcha?x=1"));
        assert!(is_verification_page("# Just a moment...\n", "https://a.b/"));
        assert!(is_verification_page("请输入验证码", "https://a.b/"));
        // 长一点的文章里提到"验证码"不算（讲短信验证的教程很常见）
        let article = format!("登录以后才能看评论，验证码图片加载不出来。{}", "这是正文内容。".repeat(200));
        assert!(!is_verification_page(&article, "https://a.b/post"));
        assert!(is_verification_page("登录以后才能看评论，验证码图片加载不出来。", "https://a.b/post"));
        assert!(!is_verification_page("# 欢迎来到我的主页\n\n一些介绍。", "https://a.b/"));
        assert!(has_login_words("# Sign in to GitHub\n\nPassword"));
        assert!(has_login_words("请先登录"));
        assert!(!has_login_words("# 一篇文章\n\n讲的是一个标志（sign）的故事。"));
        assert!(has_password_input("<form><input type=\"text\" name=\"u\"><INPUT TYPE='password' name=\"p\"></form>"));
        assert!(!has_password_input("<form><input type=\"text\" name=\"password_hint\"></form>"));
        assert!(!has_password_input("<p>密码（password）要记牢</p>"));
    }

    #[test]
    fn only_web_addresses_are_accepted() {
        let config = Config::default();
        let error = clip("file:///etc/passwd", None, Duration::from_secs(1), 1024, false, None, &config).unwrap_err();
        assert!(error.contains("只支持 http 和 https"), "{error}");
        assert!(clip("not a url", None, Duration::from_secs(1), 1024, false, None, &config).unwrap_err().contains("网址不对"));
    }
}
