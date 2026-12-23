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

pub mod editor;
#[cfg(feature = "office")]
pub mod zip;
