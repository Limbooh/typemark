//! typemark 库入口：markdown 解析 + GPUI 渲染，供集成测试与二进制复用。

pub mod attachments;
pub mod math;
pub mod clipboard;
pub mod cli;
pub mod commands;
pub mod config;
pub mod dialog;
pub mod export;
pub mod importers;
pub mod search;
pub mod session;
pub mod highlight;
pub mod i18n;
pub mod image;
pub mod mermaid;
pub mod markdown;
pub mod metrics;
pub mod render;
pub mod spawn;
pub mod table;
pub mod theme;
#[cfg(target_os = "linux")]
pub mod vulkan;

/// 构建变体的标记，跟在版本号后面：lite 构建（没有 Word / PDF 导入导出与 Mermaid）是 " (lite)"，
/// full 构建是空串。`--version`、关于对话框、设置页里看得出装的是哪一份。
pub fn build_variant() -> &'static str {
    if cfg!(all(feature = "office", feature = "pdf-io", feature = "mermaid")) {
        ""
    } else {
        " (lite)"
    }
}

pub mod editor;
#[cfg(feature = "office")]
pub mod zip;
