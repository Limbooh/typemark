//! 配置：从 `~/.config/typemark/config.toml` 读取应用配置。
//!
//! 首次运行时若配置文件不存在，会写入一份带注释的默认配置，方便用户发现可配置项。
//! 当前配置项：
//! - `attachments`：附件目录列表。图片按"文档同目录优先、找不到再依次查附件目录"解析，
//!   附件目录为相对当前文档目录的路径（Obsidian 默认是 `attachments`）；
//! - `attachments_dir`：粘贴、导入的图片往哪写（相对当前文档目录，也可写绝对路径），
//!   不写就是 `attachments` 的第一个；
//! - `vulkan_icd`：Linux 上 `"all"` 关闭"自动跳过不可用 NVIDIA 驱动（Vulkan / EGL）"的行为；
//! - `theme`：`"light"` / `"dark"`，设置界面选择后写回；
//! - `default_mode`：`"preview"` / `"edit"`，打开文档时的初始模式；
//! - `zoom`：默认缩放，0.7–2.0；
//! - `fence_autoclose`：敲 ``` 时自动补上闭合围栏；
//! - `caret_blink`：编辑时光标闪烁；
//! - `math_display`：公式显示成 `"typeset"` 排版效果，还是 `"linear"` 线性文本；
//! - `language`：界面语言，`"system"` 跟随系统（默认），或 `"zh-CN"` / `"en"`；
//! - `keybindings`：在设置页改过的快捷键（动作标识 → 按键，空串表示解除绑定），没写的用默认。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const CONFIG_DIR_NAME: &str = "typemark";
pub const DEFAULT_ATTACHMENTS: &str = "attachments";

/// 缩放范围的上下限，与视图菜单的放大 / 缩小一致。
pub const ZOOM_MIN: f32 = 0.7;
pub const ZOOM_MAX: f32 = 2.0;

/// 应用配置。字段都带默认值，老版本的配置文件原样能读。
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    /// 附件目录列表（相对当前文档目录）。图片在文档目录找不到时依次到这些目录里找。
    #[serde(default = "default_attachments")]
    pub attachments: Vec<String>,
    /// 粘贴、导入的图片往哪写：相对当前文档目录，也可以是绝对路径。不设就是 `attachments` 的第一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments_dir: Option<String>,
    /// Vulkan 驱动筛选（仅 Linux）：`"all"` 关闭"自动跳过不可用 NVIDIA 驱动"的行为。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vulkan_icd: Option<String>,
    /// 上次选择的主题："light" / "dark"。设置界面写回。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// 打开文档时的初始模式："preview" / "edit"。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<String>,
    /// 默认缩放（0.7–2.0），不设就是 1.0。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    /// 敲 ``` 时自动补上闭合围栏。
    #[serde(default = "default_true")]
    pub fence_autoclose: bool,
    /// 编辑时光标闪烁。
    #[serde(default = "default_true")]
    pub caret_blink: bool,
    /// 公式怎么显示：`"typeset"` 排版效果（默认），`"linear"` 线性文本。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub math_display: Option<String>,
    /// 界面语言：`"system"` 跟随系统（默认），`"zh-CN"` / `"en"` 指定。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// 在设置页改过的快捷键：动作标识 → 按键（写法同默认值，如 `"ctrl-shift-t"`）；空串表示解除绑定。
    /// 不认识的动作标识原样留着，只是不生效。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keybindings: BTreeMap<String, String>,
    /// 启动时检查更新（读 Gitee 发行版列表比版本号）。默认关：不联网就不查，请求只发 gitee.com。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            attachments: default_attachments(),
            attachments_dir: None,
            vulkan_icd: None,
            theme: None,
            default_mode: None,
            zoom: None,
            fence_autoclose: true,
            caret_blink: true,
            math_display: None,
            language: None,
            keybindings: BTreeMap::new(),
            check_updates: false,
        }
    }
}

fn default_attachments() -> Vec<String> {
    vec![DEFAULT_ATTACHMENTS.to_string()]
}

fn default_true() -> bool {
    true
}

impl Config {
    /// 粘贴、导入的图片往哪写（相对当前文档目录）：没单独配置时沿用 `attachments` 的第一个。
    pub fn attachments_dir(&self) -> &str {
        self.attachments_dir
            .as_deref()
            .or_else(|| self.attachments.first().map(String::as_str))
            .unwrap_or(DEFAULT_ATTACHMENTS)
    }

    /// 查找图片的目录顺序：写入目录优先，其后是 `attachments` 列表里没出现过的。
    pub fn attachment_search_dirs(&self) -> Vec<String> {
        let first = self.attachments_dir().to_string();
        std::iter::once(first.clone())
            .chain(self.attachments.iter().filter(|dir| dir.as_str() != first).cloned())
            .collect()
    }

    /// 公式是否显示成线性文本（不排版）。
    pub fn math_linear(&self) -> bool {
        self.math_display.as_deref() == Some("linear")
    }

    /// 默认缩放，夹在可调范围内。
    pub fn zoom(&self) -> f32 {
        self.zoom.unwrap_or(1.0).clamp(ZOOM_MIN, ZOOM_MAX)
    }
}

/// 家目录：Windows 没有 HOME 环境变量，改取 USERPROFILE。
pub fn home_dir() -> PathBuf {
    let var = if cfg!(target_os = "windows") { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

thread_local! {
    /// 配置目录的线程级覆盖：测试往临时目录里写,不碰真实的用户配置。
    static CONFIG_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// 把配置文件指到别的目录（测试用）。传 `None` 恢复默认位置。
#[doc(hidden)]
pub fn override_config_dir(dir: Option<PathBuf>) {
    CONFIG_DIR_OVERRIDE.with(|slot| *slot.borrow_mut() = dir);
}

/// 配置文件路径：`~/.config/typemark/config.toml`（尊重 XDG_CONFIG_HOME）。
pub fn config_path() -> PathBuf {
    if let Some(dir) = CONFIG_DIR_OVERRIDE.with(|slot| slot.borrow().clone()) {
        return dir.join("config.toml");
    }
    let config_root = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"));
    config_root.join(CONFIG_DIR_NAME).join("config.toml")
}

/// 默认配置文件内容（首次运行时写出）。注释跟着界面语言，键和值不随语言变。
pub fn default_config_toml() -> String {
    if crate::i18n::current() == crate::i18n::Locale::En { default_config_toml_en() } else { default_config_toml_zh() }
}

fn default_config_toml_zh() -> String {
    format!(
        "# typemark 配置文件\n\
         # 附件目录：图片在文档同目录找不到时，依次到这些目录（相对当前文档目录）中查找。\n\
         # 例：Obsidian 的默认附件目录就是 attachments。\n\
         attachments = [\"{DEFAULT_ATTACHMENTS}\"]\n\
         \n\
         # NVIDIA 驱动筛选（仅 Linux）。默认在 NVIDIA 内核驱动没有可用的 DRM 卡时跳过它的\n\
         # Vulkan / EGL 初始化（没有设备却要几百毫秒，还常驻二十来 MB 内存）；设 \"all\" 加载全部驱动。\n\
         vulkan_icd = \"auto\"\n\
         \n\
         # 下面这些不写就用默认值，都可以在设置界面里改：\n\
         # attachments_dir：粘贴的图片存到哪（相对当前文档目录），默认同 attachments 的第一个\n\
         # theme / default_mode：\"light\" 或 \"dark\" / \"preview\" 或 \"edit\"\n\
         # zoom：默认缩放 0.7–2.0\n\
         # fence_autoclose / caret_blink：围栏自动闭合、光标闪烁，默认 true\n\
         # math_display：公式显示成 \"typeset\" 排版效果，还是 \"linear\" 线性文本\n\
         # language：界面语言，\"system\"（默认，跟随系统）/ \"zh-CN\" / \"en\"\n\
         # keybindings：在设置页\"快捷键\"里改过的才写在这里，例如 keybindings.toggle_theme = \"ctrl-y\"\n"
    )
}

/// 英文界面的默认配置文件：只有注释是英文，键、值和顺序同中文版。
fn default_config_toml_en() -> String {
    format!(
        "# typemark configuration file\n\
         # Attachment directories: when an image is not found next to the document, these directories\n\
         # (relative to the document's directory) are searched in order.\n\
         # Example: Obsidian's default attachment directory is attachments.\n\
         attachments = [\"{DEFAULT_ATTACHMENTS}\"]\n\
         \n\
         # NVIDIA driver filtering (Linux only). By default, when the NVIDIA kernel driver has no usable DRM\n\
         # card, its Vulkan / EGL initialization is skipped (hundreds of milliseconds for nothing, plus about\n\
         # 20 MB of memory that stays resident); set to \"all\" to load every driver.\n\
         vulkan_icd = \"auto\"\n\
         \n\
         # The settings below fall back to their defaults when omitted; all of them can be changed in Settings:\n\
         # attachments_dir: where pasted images are saved (relative to the document's directory); defaults to the first entry of attachments\n\
         # theme / default_mode: \"light\" or \"dark\" / \"preview\" or \"edit\"\n\
         # zoom: default zoom, 0.7-2.0\n\
         # fence_autoclose / caret_blink: close code fences automatically, blink the caret; both default to true\n\
         # math_display: show formulas as \"typeset\" (typeset) or \"linear\" (linear text)\n\
         # language: UI language, \"system\" (default, follows the system) / \"zh-CN\" / \"en\"\n\
         # keybindings: only shortcuts changed on the \"Keyboard shortcuts\" page of Settings are written here, e.g. keybindings.toggle_theme = \"ctrl-y\"\n"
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

/// 只读地读配置：文件不存在或写坏了就用默认值，不往磁盘上写东西。
/// 命令行转换走这里——跑一次转换不该在用户的主目录里留下配置文件。
pub fn load() -> Config {
    std::fs::read_to_string(config_path()).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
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
        assert_eq!(config.attachments_dir(), DEFAULT_ATTACHMENTS);
        assert!(config.fence_autoclose && config.caret_blink);
        assert_eq!(config.zoom(), 1.0);
    }

    #[test]
    fn old_config_without_new_keys_still_parses() {
        let config: Config = toml::from_str("attachments = [\"assets\"]\ntheme = \"dark\"").unwrap();
        assert_eq!(config.theme.as_deref(), Some("dark"));
        assert_eq!(config.attachment_search_dirs(), vec!["assets"]);
        assert!(config.caret_blink, "老配置没有这一项时按默认开");
        assert!(!config.math_linear(), "公式默认显示排版效果");
    }

    #[test]
    fn math_display_selects_linear_text() {
        let config: Config = toml::from_str(r#"math_display = "linear""#).unwrap();
        assert!(config.math_linear());
    }

    #[test]
    fn write_dir_comes_first_in_the_search_order() {
        let config = Config {
            attachments: vec!["assets".into(), "images".into()],
            attachments_dir: Some("images".into()),
            ..Default::default()
        };
        assert_eq!(config.attachments_dir(), "images");
        assert_eq!(config.attachment_search_dirs(), vec!["images", "assets"]);
        let text = toml::to_string(&config).unwrap();
        assert!(text.contains("attachments_dir = \"images\""));
        assert!(!text.contains("vulkan_icd"), "没设的可选项不写进文件");
    }

    #[test]
    fn keybindings_table_round_trips_and_old_files_still_parse() {
        let old: Config = toml::from_str("attachments = [\"assets\"]\n").unwrap();
        assert!(old.keybindings.is_empty(), "老配置没有这一项时按空表");
        let config = toml::from_str::<Config>("[keybindings]\ntoggle_theme = \"ctrl-y\"\nquit = \"\"\n").unwrap();
        assert_eq!(config.keybindings.get("toggle_theme").map(String::as_str), Some("ctrl-y"));
        assert_eq!(config.keybindings.get("quit").map(String::as_str), Some(""), "空串表示解除绑定");
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(text.contains("[keybindings]"), "改过的快捷键要写回文件:\n{text}");
        let empty = toml::to_string_pretty(&Config::default()).unwrap();
        assert!(!empty.contains("keybindings"), "没改过就不写这一节");
    }

    #[test]
    fn zoom_stays_inside_the_range() {
        let config = Config { zoom: Some(9.0), ..Default::default() };
        assert_eq!(config.zoom(), ZOOM_MAX);
        let config = Config { zoom: Some(0.1), ..Default::default() };
        assert_eq!(config.zoom(), ZOOM_MIN);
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

    #[test]
    fn default_config_is_valid_toml_in_both_languages() {
        for text in [default_config_toml_zh(), default_config_toml_en()] {
            let config: Config = toml::from_str(&text).unwrap_or_else(|err| panic!("默认配置文件要是合法的 TOML：{err}\n{text}"));
            assert_eq!(config.attachments, vec![DEFAULT_ATTACHMENTS]);
            assert_eq!(config.language, None);
        }
    }
}
