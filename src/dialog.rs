//! 文件对话框。优先用 gpui 的平台原生对话框（Windows 是系统自带的文件对话框，Linux 走
//! xdg-desktop-portal）；原生对话框不可用（比如 Linux 上没有装桌面门户）时，退回
//! kdialog / zenity 两个外部程序。
//!
//! 原生对话框是异步的：调用方拿到应答后先用 [`from_open`] / [`from_save`] 归类，
//! 是 [`Pick::Unavailable`] 再把外部程序那一路放到后台执行器上跑。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 对话框的应答归类后的结果。
#[derive(Debug, PartialEq, Eq)]
pub enum Pick {
    /// 选定了一个路径：打开时是选中的文件，另存为时是要写入的位置。
    File(PathBuf),
    /// 用户取消了对话框。
    Cancelled,
    /// 原生对话框不可用或出错，应当退回外部程序。
    Unavailable,
}

/// 归类"打开文件"对话框的应答。
pub fn from_open(answer: Result<Option<Vec<PathBuf>>, anyhow::Error>) -> Pick {
    match answer {
        Ok(Some(mut paths)) => paths.pop().map_or(Pick::Cancelled, Pick::File),
        Ok(None) => Pick::Cancelled,
        Err(_) => Pick::Unavailable,
    }
}

/// 归类"另存为"对话框的应答。
pub fn from_save(answer: Result<Option<PathBuf>, anyhow::Error>) -> Pick {
    match answer {
        Ok(Some(path)) => Pick::File(path),
        Ok(None) => Pick::Cancelled,
        Err(_) => Pick::Unavailable,
    }
}

/// 另存为的结果补上 `.md`：对话框没有类型过滤，用户可能只敲了文件名。
pub fn with_markdown_ext(path: PathBuf) -> PathBuf {
    let named = path.file_name().is_some_and(|name| !name.to_string_lossy().starts_with('.'));
    if named && path.extension().is_none() { path.with_extension("md") } else { path }
}

/// 对话框的起点目录：当前文档所在目录（相对路径的文档用当前目录），没有文档时用家目录。
pub fn start_directory(current: Option<&Path>) -> PathBuf {
    match current.and_then(Path::parent) {
        Some(dir) if dir.as_os_str().is_empty() => PathBuf::from("."),
        Some(dir) => dir.to_path_buf(),
        None => crate::config::home_dir(),
    }
}

fn run(program: &str, args: &[String]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!path.is_empty()).then_some(path)
}

/// kdialog / zenity 的"打开"对话框。阻塞调用，放后台执行器。
pub fn open_with_desktop_tools(directory: Option<&Path>) -> Option<PathBuf> {
    let start = directory.map_or_else(|| ".".into(), |dir| dir.to_string_lossy().into_owned());
    for (program, args) in [
        ("kdialog", vec!["--getopenfilename".into(), start, "*.md *.markdown *.txt".into()]),
        ("zenity", vec!["--file-selection".into()]),
    ] {
        if let Some(path) = run(program, &args) {
            return Some(PathBuf::from(path));
        }
    }
    None
}

/// kdialog / zenity 的"另存为"对话框。阻塞调用，放后台执行器。
pub fn save_with_desktop_tools(directory: Option<&Path>, name: Option<&str>) -> Option<PathBuf> {
    let suggested = match (directory, name) {
        (Some(dir), Some(name)) => dir.join(name),
        (Some(dir), None) => dir.to_path_buf(),
        (None, Some(name)) => PathBuf::from(name),
        (None, None) => PathBuf::from("."),
    };
    let start = suggested.to_string_lossy().into_owned();
    for (program, args) in [
        ("kdialog", vec!["--getsavefilename".into(), start.clone(), "*.md *.markdown *.txt".into()]),
        ("zenity", vec!["--save".into(), "--file-selection".into(), format!("--filename={start}")]),
    ] {
        if let Some(path) = run(program, &args) {
            return Some(PathBuf::from(path));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_native_answers() {
        let file = PathBuf::from("/tmp/a.md");
        assert_eq!(from_open(Ok(Some(vec![file.clone()]))), Pick::File(file.clone()));
        assert_eq!(from_open(Ok(Some(Vec::new()))), Pick::Cancelled);
        assert_eq!(from_open(Ok(None)), Pick::Cancelled);
        assert_eq!(from_open(Err(anyhow::anyhow!("portal missing"))), Pick::Unavailable);
        assert_eq!(from_save(Ok(Some(file.clone()))), Pick::File(file));
        assert_eq!(from_save(Ok(None)), Pick::Cancelled);
        assert_eq!(from_save(Err(anyhow::anyhow!("boom"))), Pick::Unavailable);
    }

    #[test]
    fn save_path_gets_a_markdown_extension() {
        assert_eq!(with_markdown_ext(PathBuf::from("/tmp/notes")), PathBuf::from("/tmp/notes.md"));
        assert_eq!(with_markdown_ext(PathBuf::from("/tmp/notes.txt")), PathBuf::from("/tmp/notes.txt"));
        // 隐藏文件名（只有一个点开头）不是漏写了扩展名
        assert_eq!(with_markdown_ext(PathBuf::from("/tmp/.gitkeep")), PathBuf::from("/tmp/.gitkeep"));
    }

    #[test]
    fn start_directory_prefers_the_document_folder() {
        assert_eq!(start_directory(Some(Path::new("/home/me/docs/a.md"))), PathBuf::from("/home/me/docs"));
        assert_eq!(start_directory(Some(Path::new("a.md"))), PathBuf::from("."));
        assert_eq!(start_directory(None), crate::config::home_dir());
    }
}
