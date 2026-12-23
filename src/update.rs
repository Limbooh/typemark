//! 更新检查：读 Gitee 的发行版列表比版本号。启动时（配置开着才查）或"检查更新"菜单手动触发。
//! 请求只发 gitee.com 的公开 API，限时 5 秒；自动检查失败静默，手动检查把原因告诉用户。
//! 默认关闭，开关在设置页"外观 → 通用"。

use serde_json::{Value, json};

use crate::tr;

/// Gitee 的发行版 API：取"最新一个发行版"（按创建时间，不是按版本号排序；
/// 发版顺序跟着版本号走，拿到的就是最新的）。
const RELEASES_API: &str = "https://gitee.com/api/v5/repos/limbooh/typemark/releases/latest";

/// 最新发行版的（标签，预览页链接，说明正文）。失败给原因。
pub fn latest_release() -> Result<(String, String, String), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .user_agent(format!("typemark/{} (+https://gitee.com/limbooh/typemark)", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent
        .get(RELEASES_API)
        .call()
        .map_err(|err| match err {
            ureq::Error::StatusCode(code) => tr!("服务器返回 HTTP {}", code).to_string(),
            ureq::Error::Timeout(_) => tr!("等得太久，服务器没有在限时内回").to_string(),
            _ => tr!("连不上 gitee.com").to_string(),
        })?;
    let body = response.body_mut().read_to_string().map_err(|err| tr!("读取响应失败：{}", err))?;
    let release: Value = serde_json::from_str(&body).map_err(|err| tr!("响应不是 JSON：{}", err))?;
    let tag = release.get("tag_name").and_then(Value::as_str).ok_or_else(|| tr!("响应里没有 tag_name").to_string())?;
    let url = release
        .get("html_url")
        .and_then(Value::as_str)
        .unwrap_or("https://gitee.com/limbooh/typemark/releases")
        .to_string();
    let notes = release.get("body").and_then(Value::as_str).unwrap_or_default().to_string();
    Ok((tag.to_string(), url, notes))
}

/// "v0.1.10" / "0.1.9" → (0, 1, 10)；解析不了返回 None。
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let rest = tag.trim().trim_start_matches(['v', 'V']);
    let mut parts = rest.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").trim().parse().ok()?;
    Some((major, minor, patch))
}

/// `latest_tag` 比当前程序的版本新吗。两边都解析不了按"不新"算（不误报）。
pub fn is_newer(latest_tag: &str, current: &str) -> bool {
    match (parse_version(latest_tag), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// 自动检查的结论：有新版本（标签、链接）、已是最新、或失败（原因，只给手动检查用）。
#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Newer { tag: String, url: String, notes: String },
    UpToDate,
    Failed(String),
}

/// 查一次并和当前版本比。
pub fn check() -> Check {
    match latest_release() {
        Ok((tag, url, notes)) if is_newer(&tag, env!("CARGO_PKG_VERSION")) => Check::Newer { tag, url, notes },
        Ok(_) => Check::UpToDate,
        Err(reason) => Check::Failed(reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_tags_parse_and_compare() {
        assert_eq!(parse_version("v0.1.10"), Some((0, 1, 10)));
        assert_eq!(parse_version("0.1.9"), Some((0, 1, 9)));
        assert_eq!(parse_version("v1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("v1.2.3-beta"), None, "带后缀的不猜,宁可漏报不误报");
        assert_eq!(parse_version("说明"), None);
        assert!(is_newer("v0.1.11", "0.1.10"));
        assert!(is_newer("v1.0.0", "0.9.99"));
        assert!(!is_newer("v0.1.10", "0.1.10"));
        assert!(!is_newer("v0.1.9", "0.1.10"));
        assert!(!is_newer("乱写的", "0.1.10"), "解析不了不报新版本");
    }

    #[test]
    fn check_survives_a_network_failure() {
        // 真实请求 gitee.com;失败也是正常的 Check::Failed,不 panic(离线机器跑测试)
        match check() {
            Check::Newer { tag, url, .. } => {
                assert!(url.starts_with("https://"), "{url}");
                assert!(is_newer(&tag, "0.0.1"), "{tag} 应比 0.0.1 新");
            }
            Check::UpToDate => {}
            Check::Failed(reason) => println!("(离线?) {reason}"),
        }
    }
}
