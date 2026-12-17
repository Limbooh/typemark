//! Linux 启动时的 Vulkan 驱动（ICD）筛选。
//!
//! 桌面跑在集显、NVIDIA 内核驱动没有绑定 DRM 卡的机器上（常见于 Optimus 双显卡笔记本
//! 和装了 nvidia-utils 却只亮集显的台式机），Vulkan 加载器仍会加载 nvidia_icd.json 并
//! 完整初始化专有驱动——探测整条 PCI 总线、加载它的一堆用户态库——最后却发现没有任何
//! 可用设备。这段初始化实测要几百毫秒，全部浪费在首帧之前。
//!
//! 这里在创建 Vulkan 实例之前检查 `/sys/class/drm`：只有能看到 DRM 卡、且没有一张卡
//! 绑定在 nvidia 驱动上时，才把 nvidia 的 ICD 从 `VK_DRIVER_FILES` / `VK_ICD_FILENAMES`
//! 里剔除。用户已设置 ICD 环境变量，或配置了 `vulkan_icd = "all"` 时不做任何事。

use crate::config::Config;
use std::path::{Path, PathBuf};

/// 在 gpui 初始化 Vulkan 之前调用；此时进程还是单线程，env::set_var 安全。
pub fn prefer_icds(config: &Config) {
    if std::env::var_os("VK_DRIVER_FILES").is_some() || std::env::var_os("VK_ICD_FILENAMES").is_some() {
        return;
    }
    if config.vulkan_icd.as_deref() == Some("all") {
        return;
    }
    let cards = drm_cards();
    if cards.is_empty() || cards.iter().any(|card| card == "nvidia") {
        return;
    }
    let icds = system_icds();
    if icds.is_empty() {
        return;
    }
    let kept: Vec<PathBuf> = icds.iter().filter(|(_, vendor)| *vendor != Vendor::Nvidia).map(|(p, _)| p.clone()).collect();
    if kept.is_empty() || kept.len() == icds.len() {
        return;
    }
    let list = kept
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(":");
    // 新加载器认 VK_DRIVER_FILES；Ubuntu 20.04 的老加载器只认弃用的 VK_ICD_FILENAMES，两个都设
    unsafe { std::env::set_var("VK_DRIVER_FILES", &list) };
    unsafe { std::env::set_var("VK_ICD_FILENAMES", &list) };
    eprintln!("typemark: 本机没有可用的 NVIDIA Vulkan 设备，已跳过其驱动初始化（vulkan_icd = \"all\" 可关闭）");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vendor {
    Nvidia,
    Other,
}

fn vendor_of(library_path: &str) -> Vendor {
    let base = library_path.rsplit('/').next().unwrap_or(library_path).to_ascii_lowercase();
    if base.contains("nvidia") {
        Vendor::Nvidia
    } else {
        Vendor::Other
    }
}

/// ICD 清单 JSON 里取驱动的 library_path（新版规范叫 path），取不到按无驱动处理。
fn library_path(manifest: &str) -> Option<String> {
    for key in ["library_path", "path"] {
        let pat = format!("\"{key}\"");
        if let Some(at) = manifest.find(&pat) {
            let rest = &manifest[at + pat.len()..];
            let colon = rest.find(':')?;
            let rest = &rest[colon + 1..];
            let open = rest.find('"')?;
            let rest = &rest[open + 1..];
            let close = rest.find('"')?;
            return Some(rest[..close].to_string());
        }
    }
    None
}

/// 加载器默认搜索目录里的全部 ICD 清单（顺序与加载器一致，前面的优先）。
fn system_icds() -> Vec<(PathBuf, Vendor)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            dirs.push(PathBuf::from(xdg).join("vulkan/icd.d"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            dirs.push(PathBuf::from(&home).join(".local/share/vulkan/icd.d"));
        }
    }
    dirs.push(PathBuf::from("/etc/vulkan/icd.d"));
    dirs.push(PathBuf::from("/usr/share/vulkan/icd.d"));
    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for dir in xdg_dirs.split(':').filter(|d| !d.is_empty()) {
            dirs.push(PathBuf::from(dir).join("vulkan/icd.d"));
        }
    }
    let mut out = Vec::new();
    for dir in dirs {
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        let mut jsons: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        jsons.sort();
        for path in jsons {
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let Some(lib) = library_path(&text) else { continue };
            out.push((path, vendor_of(&lib)));
        }
    }
    out
}

/// /sys/class/drm 下各显示卡的内核驱动名（card0、card1…；不含 renderD*）。
fn drm_cards() -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else { return out };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("card") || !name["card".len()..].chars().next().is_some_and(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(link) = std::fs::read_link(entry.path().join("device/driver")) {
            out.push(link.to_string_lossy().rsplit('/').next().unwrap_or("").to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_classified_from_library_name() {
        assert_eq!(vendor_of("libGLX_nvidia.so.0"), Vendor::Nvidia);
        assert_eq!(vendor_of("/usr/lib/libnvidia-vulkan-producer.so"), Vendor::Nvidia);
        assert_eq!(vendor_of("libvulkan_intel.so"), Vendor::Other);
        assert_eq!(vendor_of("/usr/lib/libvulkan_radeon.so"), Vendor::Other);
    }

    #[test]
    fn library_path_extracted_from_manifest() {
        let nvidia = r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libGLX_nvidia.so.0","api_version":"1.3.281"}}"#;
        assert_eq!(library_path(nvidia).as_deref(), Some("libGLX_nvidia.so.0"));
        let intel = r#"{"ICD":{"path":"/usr/lib/libvulkan_intel.so","api_version":"1.3.281"}}"#;
        assert_eq!(library_path(intel).as_deref(), Some("/usr/lib/libvulkan_intel.so"));
        assert_eq!(library_path("{}", ), None);
    }
}
