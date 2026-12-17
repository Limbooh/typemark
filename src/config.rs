//! 配置：从 `~/.config/typemark/config.toml` 读取应用配置。
//!
//! 首次运行时若配置文件不存在，会写入一份带注释的默认配置，方便用户发现可配置项。
//! 当前配置项：
//! - `attachments`：附件目录列表。图片按"文档同目录优先、找不到再依次查附件目录"解析，
//!   附件目录为相对当前文档目录的路径（Obsidian 默认是 `attachments`）；
//! - `vulkan_icd`：Linux 上 `"all"` 关闭"自动跳过不可用 NVIDIA 驱动"的行为；
//! - `theme`：`"light"` / `"dark"`，设置界面选择后写回；
//! - `default_mode`：`"preview"` / `"edit"`，打开文档时的初始模式。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const CONFIG_DIR_NAME: &str = "typemark";
pub const DEFAULT_ATTACHMENTS: &str = "attachments";

/// 应用配置。
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Config {
    /// 附件目录列表（相对当前文档目录）。图片在文档目录找不到时依次到这些目录里找。
    #[serde(default = "default_attachments")]
    pub attachments: Vec<String>,
    /// Vulkan 驱动筛选（仅 Linux）：`"all"` 关闭"自动跳过不可用 NVIDIA 驱动"的行为。
    #[serde(default)]
    pub vulkan_icd: Option<String>,
    /// 上次选择的主题："light" / "dark"。设置界面写回。
    #[serde(default)]
    pub theme: Option<String>,
    /// 打开文档时的初始模式："preview" / "edit"。
    #[serde(default)]
    pub default_mode: Option<String>,
}

fn default_attachments() -> Vec<String> {
    vec![DEFAULT_ATTACHMENTS.to_string()]
}



/// 家目录：Windows 没有 HOME 环境变量，改取 USERPROFILE。
pub fn home_dir() -> PathBuf {
    let var = if cfg!(target_os = "windows") { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 配置文件路径：`~/.config/typemark/config.toml`（尊重 XDG_CONFIG_HOME）。
pub fn config_path() -> PathBuf {
    let config_root = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    config_root.join(CONFIG_DIR_NAME).join("config.toml")
}

/// 默认配置文件内容（首次运行时写出）。
pub fn default_config_toml() -> String {
    format!(
        "# typemark 配置文件\n\
         # 附件目录：图片在文档同目录找不到时，依次到这些目录（相对当前文档目录）中查找。\n\
         # 例：Obsidian 的默认附件目录就是 attachments。\n\
         attachments = [\"{DEFAULT_ATTACHMENTS}\"]\n\
         \n\
         # Vulkan 驱动筛选（仅 Linux）。默认在 NVIDIA 内核驱动没有可用的 DRM 卡时\n\
         # 跳过它的 Vulkan 初始化（没有设备却要几百毫秒）；设 \"all\" 加载全部驱动。\n\
         vulkan_icd = \"auto\"\n"
    )
}

/// 写回配置文件（设置界面的修改落到磁盘）。
impl Config {
    pub fn save(&self) {
        let Ok(text) = toml::to_string_pretty(self) else { return };
        let _ = std::fs::write(config_path(), text);
    }
}

/// 读取配置；文件不存在时写出默认配置文件（失败不影响使用默认值）。
pub fn load_or_create() -> Config {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => {
            let config = Config::default();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&path, default_config_toml());
            config
        }
    }
}

/// 在"文档目录 → 附件目录（依次）"的顺序里解析相对路径，返回第一个存在的候选。
pub fn resolve_with_attachments(
    file_name: &str,
    base_dir: Option<&Path>,
    attachments: &[String],
) -> Option<PathBuf> {
    let base = base_dir?;
    let direct = base.join(file_name);
    if direct.is_file() {
        return Some(direct);
    }
    for dir in attachments {
        let candidate = base.join(dir).join(file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_parses_from_toml() {
        let config: Config = toml::from_str("attachments = [\"attachments\", \"assets\"]").unwrap();
        assert_eq!(config.attachments, vec!["attachments", "assets"]);
    }

    #[test]
    fn empty_toml_falls_back_to_default_attachments() {
        let config: Config = toml::from_str("").unwrap();
        assert_eq!(config.attachments, vec![DEFAULT_ATTACHMENTS]);
    }

    #[test]
    fn resolve_prefers_document_dir_then_attachments() {
        let tmp = std::env::temp_dir().join(format!("gpui-md-cfg-{}", std::process::id()));
        let base = tmp.join("doc");
        let att = base.join("attachments");
        std::fs::create_dir_all(&att).unwrap();
        std::fs::write(base.join("同目录.png"), b"a").unwrap();
        std::fs::write(att.join("附件图.png"), b"b").unwrap();

        let attachments = vec!["attachments".to_string()];
        // 文档同目录优先
        assert_eq!(
            resolve_with_attachments("同目录.png", Some(&base), &attachments),
            Some(base.join("同目录.png"))
        );
        // 找不到再查附件目录
        assert_eq!(
            resolve_with_attachments("附件图.png", Some(&base), &attachments),
            Some(att.join("附件图.png"))
        );
        // 都没有 → None
        assert_eq!(resolve_with_attachments("不存在.png", Some(&base), &attachments), None);
        assert_eq!(resolve_with_attachments("x.png", None, &attachments), None);

        std::fs::remove_dir_all(&tmp).ok();
    }
}
