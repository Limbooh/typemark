//! 导入、导出（文件菜单）：HTML / Word / PDF 转成 Markdown，Markdown 转成 HTML / PDF / Word。
//! 转换放到后台线程上做（排一份 PDF 要几秒），做完在右上角提示；导入的结果写在源文件旁边，再打开它。

use std::path::{Path, PathBuf};

use gpui::{Context, SharedString, Window};
use gpui_component::WindowExt as _;
use gpui_component::notification::Notification;
use typemark::dialog::{self, Pick};
use typemark::tr;
use typemark::{export, importers};

use crate::{ExportHtml, ExportPdf, ExportWord, ImportHtml, ImportPdf, ImportWord, ThemeName, Viewer};

/// 一种文件格式：扩展名、对话框里的文件过滤。
#[derive(Clone, Copy)]
enum Format {
    Html,
    Word,
    Pdf,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Word => "docx",
            Self::Pdf => "pdf",
        }
    }

    /// kdialog 的文件过滤写法：`*.html *.htm|HTML`。
    fn filter(self) -> String {
        match self {
            Self::Html => "*.html *.htm|HTML".into(),
            Self::Word => format!("*.docx|{}", tr!("Word 文档")),
            Self::Pdf => "*.pdf|PDF".into(),
        }
    }
}

/// 导入得到的 Markdown 和它该写到的地方。
#[derive(Debug)]
struct Imported {
    markdown: String,
    warnings: Vec<String>,
    target: PathBuf,
}

impl Imported {
    fn message(&self) -> String {
        let mut message = tr!("已导入：{}", self.target.display());
        if !self.warnings.is_empty() {
            message.push_str(&tr!("（{}）", self.warnings.join(tr!("；"))));
        }
        message
    }
}

/// 一次导出要用的东西：拿到保存位置后在后台线程上转换、写盘。
struct Export {
    format: Format,
    source: String,
    base_dir: Option<PathBuf>,
    attachments: Vec<String>,
    title: String,
    dark: bool,
    body_font: SharedString,
}

impl Export {
    fn write(&self, path: &Path) -> Result<(), String> {
        let out_dir = path.parent().map(Path::to_path_buf);
        let opts = export::Options {
            base_dir: self.base_dir.as_deref(),
            attachments: &self.attachments,
            title: &self.title,
            dark: self.dark,
            out_dir: out_dir.as_deref(),
            body_font: self.body_font.as_ref(),
        };
        let written = match self.format {
            Format::Html => export::html(&self.source, &opts).into_bytes(),
            Format::Pdf => export::pdf(&self.source, &opts)?,
            Format::Word => export::docx(&self.source, &opts)?,
        };
        std::fs::write(path, written).map_err(|err| tr!("写不进 {}：{}", path.display(), err))
    }
}

impl Viewer {
    pub(super) fn import_html(&mut self, _: &ImportHtml, window: &mut Window, cx: &mut Context<Self>) {
        self.import(Format::Html, window, cx);
    }

    pub(super) fn import_word(&mut self, _: &ImportWord, window: &mut Window, cx: &mut Context<Self>) {
        self.import(Format::Word, window, cx);
    }

    pub(super) fn import_pdf(&mut self, _: &ImportPdf, window: &mut Window, cx: &mut Context<Self>) {
        self.import(Format::Pdf, window, cx);
    }

    pub(super) fn export_html(&mut self, _: &ExportHtml, window: &mut Window, cx: &mut Context<Self>) {
        self.export(Format::Html, window, cx);
    }

    pub(super) fn export_pdf(&mut self, _: &ExportPdf, window: &mut Window, cx: &mut Context<Self>) {
        self.export(Format::Pdf, window, cx);
    }

    pub(super) fn export_word(&mut self, _: &ExportWord, window: &mut Window, cx: &mut Context<Self>) {
        self.export(Format::Word, window, cx);
    }

    /// 导入：选一个文件，转成 Markdown，写在它旁边并打开。图片解出来，存进目标的附件目录。
    fn import(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let directory = dialog::start_directory(self.file_path.as_deref());
        let filter = format.filter();
        cx.spawn_in(window, async move |viewer, cx| {
            let picked = match dialog::from_open(receiver.await.unwrap_or_else(|_| Err(anyhow::anyhow!("对话框已关闭")))) {
                Pick::File(path) => Some(path),
                Pick::Unavailable => {
                    cx.background_executor().spawn(async move { dialog::open_with_desktop_tools(Some(&directory), &filter) }).await
                }
                Pick::Cancelled => None,
            };
            if let Some(path) = picked {
                cx.update(|window, cx| viewer.update(cx, |viewer, cx| viewer.import_from(path, window, cx)))??;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    /// 在后台转换，结果写在源文件旁边并打开。
    fn import_from(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let attachments_dir = self.config.attachments_dir().to_string();
        cx.spawn_in(window, async move |viewer, cx| {
            let converted = cx.background_executor().spawn(async move { convert(&path, &attachments_dir) }).await;
            cx.update(|window, cx| viewer.update(cx, |viewer, cx| viewer.imported(converted, window, cx)))??;
            anyhow::Ok(())
        })
        .detach();
    }

    fn imported(&mut self, converted: Result<Imported, String>, window: &mut Window, cx: &mut Context<Self>) {
        match converted {
            Ok(imported) => match std::fs::write(&imported.target, imported.markdown.as_bytes()) {
                Err(err) => self.notify(tr!("写不进 {}：{}", imported.target.display(), err), window, cx),
                Ok(()) => {
                    self.open_path(&imported.target, cx);
                    let warning = !imported.warnings.is_empty();
                    self.inform(imported.message(), warning, window, cx);
                }
            },
            Err(message) => self.notify(message, window, cx),
        }
    }

    /// 导出：选好保存位置后在后台转换、写盘。
    fn export(&mut self, format: Format, window: &mut Window, cx: &mut Context<Self>) {
        let directory = dialog::start_directory(self.file_path.as_deref());
        let stem = Path::new(&self.title_name).file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_else(|| tr!("未命名").into());
        let name = format!("{stem}.{}", format.extension());
        let request = self.request(format);
        let extension = format.extension();
        let filter = format.filter();
        let receiver = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |viewer, cx| {
            let picked = match dialog::from_save(receiver.await.unwrap_or_else(|_| Err(anyhow::anyhow!("对话框已关闭")))) {
                Pick::File(path) => Some(dialog::with_ext(path, extension)),
                Pick::Unavailable => {
                    cx.background_executor()
                        .spawn(async move { dialog::save_with_desktop_tools(Some(&directory), Some(&name), &filter) })
                        .await
                        .map(|path| dialog::with_ext(path, extension))
                }
                Pick::Cancelled => None,
            };
            if let Some(path) = picked {
                cx.update(|window, cx| viewer.update(cx, |viewer, cx| viewer.export_to(request, &path, window, cx)))??;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    /// 在后台转换、写盘，完成后提示。
    fn export_to(&mut self, request: Export, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let target = path.to_path_buf();
        cx.spawn_in(window, async move |viewer, cx| {
            let path = target.clone();
            let done = cx.background_executor().spawn(async move { request.write(&path) }).await;
            cx.update(|window, cx| viewer.update(cx, |viewer, cx| viewer.exported(done, &target, window, cx)))??;
            anyhow::Ok(())
        })
        .detach();
    }

    /// 当前文档导出成 `format` 要用的东西。
    fn request(&self, format: Format) -> Export {
        Export {
            format,
            source: self.buf.text.to_string(),
            base_dir: self.base_dir.clone(),
            attachments: (*self.attachments).clone(),
            title: self.title_name.clone(),
            dark: self.theme.name == ThemeName::Dark,
            body_font: self.theme.body_font.clone(),
        }
    }

    /// 调试构建：不经对话框，直接导出、导入、复制公式（配合 `TYPEMARK_DEBUG_EXPORT` 这些环境变量）。
    #[cfg(debug_assertions)]
    pub(super) fn debug_export(&mut self, format: &str, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let format = match format {
            "html" => Format::Html,
            "pdf" => Format::Pdf,
            _ => Format::Word,
        };
        self.export_to(self.request(format), path, window, cx);
    }

    #[cfg(debug_assertions)]
    pub(super) fn debug_import(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.import_from(path, window, cx);
    }

    fn exported(&mut self, done: Result<(), String>, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match done {
            Ok(()) => self.inform(tr!("已导出：{}", path.display()), false, window, cx),
            Err(message) => self.notify(message, window, cx),
        }
    }

    /// 右上角弹出一条提示：顺利的用成功色，有内容没带过来的用提醒色。
    pub(super) fn inform(&mut self, message: impl Into<SharedString>, warning: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(if warning { Notification::warning(message) } else { Notification::success(message) }, cx);
    }
}

/// 一个文件转成 Markdown。先看文件内容再认格式：菜单点错了、扩展名不对也能转。
fn convert(source: &Path, attachments_dir: &str) -> Result<Imported, String> {
    let bytes = std::fs::read(source).map_err(|err| tr!("读取 {} 失败：{}", source.display(), err))?;
    const NOT_WORD: &str = "这是旧的 Word 格式（.doc），读不了：在 Word 里另存为 .docx 再导入";
    let looks_like_html = || {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]);
        text.trim_start_matches('\u{feff}').trim_start().starts_with('<')
    };
    if !bytes.starts_with(b"%PDF") && !bytes.starts_with(b"PK") && !looks_like_html() {
        return Err(if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
            tr!(NOT_WORD).to_string()
        } else {
            tr!("认不出这个文件的格式：能导入的是 HTML、Word（.docx）和 PDF").to_string()
        });
    }
    let target = import_target(source);
    let base_dir = target.parent().map(Path::to_path_buf);
    let opts = importers::Options { base_dir: base_dir.as_deref(), attachments_dir };
    let document = if bytes.starts_with(b"%PDF") {
        importers::pdf(&bytes)?
    } else if bytes.starts_with(b"PK") {
        importers::docx(&bytes, &opts)?
    } else {
        importers::html(&bytes, &opts)?
    };
    Ok(Imported { markdown: document.markdown, warnings: document.warnings, target })
}

/// 导入的结果写到源文件旁边的同名 `.md`；已经有了就不覆盖，名字后面加"（导入）"。
fn import_target(source: &Path) -> PathBuf {
    let directory = source.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let stem = source.file_stem().and_then(|stem| stem.to_str()).filter(|stem| !stem.is_empty()).unwrap_or("导入");
    let names = (0..).map(|serial| match serial {
        0 => format!("{stem}.md"),
        1 => format!("{stem}（导入）.md"),
        n => format!("{stem}（导入{n}）.md"),
    });
    names.map(|name| directory.join(name)).find(|candidate| !candidate.exists()).unwrap_or_else(|| directory.join(format!("{stem}（导入）.md")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert_bytes(bytes: &[u8]) -> Result<Imported, String> {
        let directory = std::env::temp_dir().join(format!("typemark-import-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("source.bin"), bytes).unwrap();
        let converted = convert(&directory.join("source.bin"), "attachments");
        std::fs::remove_dir_all(&directory).ok();
        converted
    }

    #[test]
    fn imported_files_are_written_next_to_their_source_without_overwriting() {
        let source = Path::new("/tmp/docs/笔记.docx");
        assert_eq!(import_target(source), PathBuf::from("/tmp/docs/笔记.md"));
        std::fs::create_dir_all("/tmp/typemark-import-target").unwrap();
        std::fs::write("/tmp/typemark-import-target/笔记.docx", b"PK").unwrap();
        std::fs::write("/tmp/typemark-import-target/笔记.md", b"old").unwrap();
        std::fs::write("/tmp/typemark-import-target/笔记（导入）.md", b"old").unwrap();
        assert_eq!(import_target(Path::new("/tmp/typemark-import-target/笔记.docx")), PathBuf::from("/tmp/typemark-import-target/笔记（导入2）.md"));
        std::fs::remove_dir_all("/tmp/typemark-import-target").unwrap();
        assert_eq!(import_target(Path::new("a.html")), PathBuf::from("./a.md"));
    }

    #[test]
    fn files_that_are_not_html_word_or_pdf_are_refused() {
        assert!(convert_bytes(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0]).unwrap_err().contains(".doc"));
        assert!(convert_bytes(b"just some text").unwrap_err().contains("认不出"));
        assert_eq!(convert_bytes("<html><body><p>你好</p></body></html>".as_bytes()).unwrap().markdown, "你好");
    }
}
