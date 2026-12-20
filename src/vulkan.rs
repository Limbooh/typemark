//! Linux 启动时的 GPU 驱动筛选：没有可用的 NVIDIA 设备时，不让渲染框架初始化它那一套用户态驱动。
//!
//! 桌面跑在集显、NVIDIA 内核驱动没有绑定 DRM 卡的机器上（常见于 Optimus 双显卡笔记本
//! 和装了 nvidia-utils 却只亮集显的台式机），驱动装了却没有设备可用：
//!
//! - Vulkan 加载器仍会加载 nvidia_icd.json 并完整初始化专有驱动——探测整条 PCI 总线、
//!   加载它的一堆用户态库——实测要几百毫秒，全部浪费在首帧之前；
//! - 渲染框架初始化 OpenGL 时，glvnd 会把各厂商的 EGL 库全部载入，NVIDIA 那几个库
//!   常驻二十来 MB 内存。
//!
//! 这里在初始化图形栈之前检查 `/sys/class/drm`：只有能看到 DRM 卡、且没有一张卡绑定在
//! nvidia 驱动上时，才把 nvidia 的清单从加载路径上去掉（Vulkan 改写 `VK_DRIVER_FILES` /
//! `VK_ICD_FILENAMES`，EGL 改写 `__EGL_VENDOR_LIBRARY_FILENAMES`）。
//! 用户已设置对应的环境变量，或配置了 `vulkan_icd = "all"` 时不动那一项。
//!
//! 渲染框架起窗口时还会把 Vulkan 和 OpenGL 两路显卡都枚举一遍再挑：OpenGL 那一路会让 glvnd 把 Mesa 的
//! gallium、LLVM 整个载进来，常驻三十多 MB，而真正用来画的是 Vulkan。所以 `prepare_graphics` 先问 wgpu
//! 有没有硬件 Vulkan 显卡，有就让 glvnd 找不到任何 EGL 厂商库，OpenGL 那一路枚举不到设备；没有的话
//! 保持原样，OpenGL 仍是退路。这个变量只对本进程有意义，起子进程时统一走 `spawn::command`，它会把
//! 这个值从子进程的环境里摘掉。

use crate::config::Config;
use crate::spawn::{EGL_VENDORS_VAR, NO_EGL_VENDORS};
use crate::tr;
use std::path::PathBuf;

/// 在 gpui 初始化图形栈之前调用；此时进程还是单线程，env::set_var 安全。
pub fn prefer_icds(config: &Config) {
    if config.vulkan_icd.as_deref() == Some("all") {
        return;
    }
    let cards = drm_cards();
    if cards.is_empty() || cards.iter().any(|card| card == "nvidia") {
        return;
    }
    let mut skipped = Vec::new();
    let vulkan_vars = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"];
    if vulkan_vars.iter().all(|var| std::env::var_os(var).is_none())
        && exclude_nvidia("vulkan/icd.d", &["/etc/vulkan/icd.d", "/usr/share/vulkan/icd.d"], &vulkan_vars)
    {
        skipped.push("Vulkan");
    }
    let egl_vars = ["__EGL_VENDOR_LIBRARY_FILENAMES", "__EGL_VENDOR_LIBRARY_DIRS"];
    if egl_vars.iter().all(|var| std::env::var_os(var).is_none())
        && exclude_nvidia(
            "egl_vendor.d",
            &["/etc/glvnd/egl_vendor.d", "/usr/share/glvnd/egl_vendor.d"],
            &["__EGL_VENDOR_LIBRARY_FILENAMES"],
        )
    {
        skipped.push("EGL");
    }
    if !skipped.is_empty() {
        eprintln!(
            "{}",
            tr!("typemark: 本机没有可用的 NVIDIA 设备，已跳过它的 {} 驱动初始化（vulkan_icd = \"all\" 可关闭）", skipped.join(" / "))
        );
    }
}

/// 在 gpui 初始化图形栈之前调用：先筛掉没用的驱动，再看要不要跳过 OpenGL 那一路。
/// 此时进程还是单线程，env::set_var 安全。
#[cfg(target_os = "linux")]
pub fn prepare_graphics(config: &Config) {
    // 用户自己指定了 EGL 厂商库、或明确要保留 OpenGL 时不插手
    let keep_gl = [EGL_VENDORS_VAR, "__EGL_VENDOR_LIBRARY_DIRS", "TYPEMARK_ALLOW_GL"]
        .iter()
        .any(|var| std::env::var_os(var).is_some());
    prefer_icds(config);
    if keep_gl {
        return;
    }
    if has_hardware_vulkan_adapter() {
        unsafe { std::env::set_var(EGL_VENDORS_VAR, NO_EGL_VENDORS) };
        eprintln!("{}", tr!("typemark: 有可用的 Vulkan 显卡，跳过 OpenGL 驱动初始化（设 TYPEMARK_ALLOW_GL=1 可保留）"));
    }
}

/// 有没有硬件的 Vulkan 显卡。纯软件的（lavapipe）不算：那种机器上留着 OpenGL 这条路。
#[cfg(target_os = "linux")]
fn has_hardware_vulkan_adapter() -> bool {
    use gpui_renderer_wgpu::wgpu;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        flags: wgpu::InstanceFlags::default(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let adapters = gpui::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    adapters.iter().any(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu)
}

/// 从一个清单目录里去掉 nvidia，其余清单的路径写进给定的环境变量（冒号分隔）。返回是否改写了。
fn exclude_nvidia(xdg_subdir: &str, system_dirs: &[&str], vars: &[&str]) -> bool {
    let Some(list) = without_nvidia(&manifests(xdg_subdir, system_dirs)) else { return false };
    // 新 Vulkan 加载器认 VK_DRIVER_FILES；Ubuntu 20.04 的老加载器只认弃用的 VK_ICD_FILENAMES
    for var in vars {
        unsafe { std::env::set_var(var, &list) };
    }
    true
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

/// 清单 JSON 里取驱动的 library_path（新版规范叫 path），取不到按无驱动处理。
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

/// 去掉 nvidia 之后的清单路径列表。没有 nvidia、或去掉后什么都不剩时不改，返回 None。
fn without_nvidia(all: &[(PathBuf, Vendor)]) -> Option<String> {
    let kept: Vec<&str> = all
        .iter()
        .filter(|(_, vendor)| *vendor != Vendor::Nvidia)
        .map(|(path, _)| path.to_str())
        .collect::<Option<_>>()?;
    if kept.is_empty() || kept.len() == all.len() {
        return None;
    }
    Some(kept.join(":"))
}

/// 加载器默认搜索目录里的全部厂商清单（顺序与加载器一致，前面的优先）。
/// Vulkan 的清单在 `vulkan/icd.d`，glvnd（EGL）的在 `egl_vendor.d`，两套搜索规则相同；
/// 读不出驱动路径的清单按"其它厂商"保留，不会被筛掉。
fn manifests(xdg_subdir: &str, system_dirs: &[&str]) -> Vec<(PathBuf, Vendor)> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            dirs.push(PathBuf::from(xdg).join(xdg_subdir));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            dirs.push(PathBuf::from(&home).join(".local/share").join(xdg_subdir));
        }
    }
    dirs.extend(system_dirs.iter().map(PathBuf::from));
    if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
        for dir in xdg_dirs.split(':').filter(|d| !d.is_empty()) {
            dirs.push(PathBuf::from(dir).join(xdg_subdir));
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
            let vendor = library_path(&text).map(|lib| vendor_of(&lib)).unwrap_or(Vendor::Other);
            out.push((path, vendor));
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

    fn vendors(list: &[(&str, Vendor)]) -> Vec<(PathBuf, Vendor)> {
        list.iter().map(|(p, v)| (PathBuf::from(p), *v)).collect()
    }

    #[test]
    fn vendor_classified_from_library_name() {
        assert_eq!(vendor_of("libGLX_nvidia.so.0"), Vendor::Nvidia);
        assert_eq!(vendor_of("/usr/lib/libnvidia-vulkan-producer.so"), Vendor::Nvidia);
        assert_eq!(vendor_of("libEGL_nvidia.so.0"), Vendor::Nvidia);
        assert_eq!(vendor_of("libvulkan_intel.so"), Vendor::Other);
        assert_eq!(vendor_of("/usr/lib/libvulkan_radeon.so"), Vendor::Other);
        assert_eq!(vendor_of("libEGL_mesa.so.0"), Vendor::Other);
    }

    #[test]
    fn library_path_extracted_from_manifest() {
        let nvidia = r#"{"file_format_version":"1.0.0","ICD":{"library_path":"libGLX_nvidia.so.0","api_version":"1.3.281"}}"#;
        assert_eq!(library_path(nvidia).as_deref(), Some("libGLX_nvidia.so.0"));
        let intel = r#"{"ICD":{"path":"/usr/lib/libvulkan_intel.so","api_version":"1.3.281"}}"#;
        assert_eq!(library_path(intel).as_deref(), Some("/usr/lib/libvulkan_intel.so"));
        let egl = "{\n    \"file_format_version\" : \"1.0.0\",\n    \"ICD\" : {\n        \"library_path\" : \"libEGL_nvidia.so.0\"\n    }\n}";
        assert_eq!(library_path(egl).as_deref(), Some("libEGL_nvidia.so.0"));
        assert_eq!(library_path("{}", ), None);
    }

    #[test]
    fn nvidia_dropped_when_another_vendor_remains() {
        let all = vendors(&[("/a/10_nvidia.json", Vendor::Nvidia), ("/b/50_mesa.json", Vendor::Other), ("/c/20_intel.json", Vendor::Other)]);
        assert_eq!(without_nvidia(&all).as_deref(), Some("/b/50_mesa.json:/c/20_intel.json"));
    }

    #[test]
    fn list_untouched_without_nvidia_or_without_alternative() {
        let mesa_only = vendors(&[("/b/50_mesa.json", Vendor::Other)]);
        assert_eq!(without_nvidia(&mesa_only), None);
        let nvidia_only = vendors(&[("/a/10_nvidia.json", Vendor::Nvidia)]);
        assert_eq!(without_nvidia(&nvidia_only), None);
        assert_eq!(without_nvidia(&[]), None);
    }

    /// 平台限定的依赖表只能放它自己那一项，而且要排在整张 [dependencies] 之后：表头插在中间的话，
    /// 后面的跨平台依赖会跟着变成只在这个平台上生效（Windows 交叉编译因此失败过）。这里按文本读清单。
    #[test]
    fn platform_specific_tables_come_after_the_shared_dependencies() {
        let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
        let (mut table, mut seen_platform_table) = (String::new(), false);
        let mut platform_only = Vec::new();
        for line in manifest.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                table = line.to_string();
                seen_platform_table |= table.starts_with("[target.");
            } else if !line.is_empty() && !line.starts_with('#') {
                if table.starts_with("[target.") {
                    platform_only.push((table.clone(), line.split('=').next().unwrap_or_default().trim().to_string()));
                } else if table == "[dependencies]" || table.starts_with("[dependencies.") {
                    assert!(!seen_platform_table, "平台限定的依赖表之后不能再有跨平台依赖：{line}");
                }
            }
        }
        assert_eq!(
            platform_only,
            [
                ("[target.'cfg(target_os = \"linux\")'.dependencies]".to_string(), "gpui_renderer_wgpu".to_string()),
                ("[target.'cfg(windows)'.dependencies]".to_string(), "windows-sys".to_string()),
            ]
        );
    }
}
