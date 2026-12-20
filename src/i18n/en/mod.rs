//! 英文译文表：一项是 `(中文原文, 英文)`，按来源分成几张表，拼起来查。
//! 同一句中文出现在几张表里时译文必须一样（有测试把关）；译文里只能用 `{}` 和 `{0}` 这类位置占位。

mod app;
mod cli;
mod common;
mod editor;
mod export;
mod import;
mod io;
mod main;

use std::sync::LazyLock;

pub(crate) static ALL: LazyLock<Vec<(&'static str, &'static str)>> =
    LazyLock::new(|| [common::TEXTS, app::TEXTS, main::TEXTS, cli::TEXTS, editor::TEXTS, io::TEXTS, import::TEXTS, export::TEXTS].concat());
