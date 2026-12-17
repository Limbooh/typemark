//! typemark 库入口：markdown 解析 + GPUI 渲染，供集成测试与二进制复用。

pub mod commands;
pub mod config;
pub mod highlight;
pub mod image;
pub mod markdown;
pub mod mermaid;
pub mod metrics;
pub mod render;
pub mod table;
pub mod theme;
#[cfg(target_os = "linux")]
pub mod vulkan;

// naga 不被本 crate 代码使用：它是特性统一的“开关”（见 Cargo.toml 注释），
// 用空引用声明为有意保留，避免 cargo 的 unused_dependencies 警告。
use naga as _;
pub mod editor;
