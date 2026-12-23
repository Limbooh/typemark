//! 粘贴与拖入：剪贴板里的位图、复制或拖进来的图片文件，存进附件目录并在正文里插入相对路径的链接。
//!
//! 文档还没有保存路径时没有"所在目录"，相对链接无处可写：先弹"另存为"，存好了接着插入，
//! 取消就放弃并提示。

use std::path::{Path, PathBuf};

use gpui::{px, ClipboardEntry, ClipboardItem, Context, ExternalPaths, Image, ImageFormat, ListOffset, SharedString, Window};
use gpui_component::WindowExt as _;
use gpui_component::notification::Notification;
use typemark::attachments;
use typemark::{clipboard, importers};
use typemark::tr;

use crate::{Paste, Viewer};

/// 把新插进来的那一块滚到视口顶部，最多再等这么多帧。
const REVEAL_STEPS: u8 = 6;

/// 预览模式下要滚到视口顶部的那一块（刚接到文末的图片）：还差几拍、上一帧滚到了哪里。
#[derive(Clone, Copy)]
pub struct RevealBlock {
    block: usize,
    steps: u8,
    last: Option<(usize, f32)>,
}

/// 等着存进附件目录的一张图片。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingImage {
    /// 剪贴板里的位图：原始字节 + 扩展名。
    Bitmap { bytes: Vec<u8>, extension: &'static str },
    /// 一个图片文件：复制一份进附件目录。
    File(PathBuf),
}

/// 剪贴板条目里的图片：位图，以及复制进剪贴板的图片文件。
fn pending_images(entries: &[ClipboardEntry]) -> Vec<PendingImage> {
    let mut images = Vec::new();
    for entry in entries {
        match entry {
            ClipboardEntry::Image(image) => {
                if let Some(extension) = attachments::extension_for_format(image.format) {
                    images.push(PendingImage::Bitmap { bytes: image.bytes.clone(), extension });
                }
            }
            ClipboardEntry::ExternalPaths(paths) => {
                images.extend(paths.paths().iter().filter_map(|path| {
                    attachments::image_extension(path).map(|_| PendingImage::File(path.clone()))
                }));
            }
            ClipboardEntry::String(_) => {}
        }
    }
    images
}

/// 剪贴板里的文字：只算字符串条目。复制进剪贴板的文件不算文字
/// （图片文件走附件导入，别的文件才把路径当文字粘贴）。
fn string_text(item: &ClipboardItem) -> Option<String> {
    let text = item
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            ClipboardEntry::String(string) => Some(string.text.as_str()),
            _ => None,
        })
        .collect::<String>();
    (!text.is_empty()).then_some(text)
}

fn is_markdown(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()).map(|ext| ext.to_ascii_lowercase()).as_deref(),
        Some("md") | Some("markdown")
    )
}

/// text/html → 粘贴用的 Markdown。转换成功、且结果跟纯文本不一样才返回 Some
/// （剪贴板复制纯文字时很多程序也附带一层 HTML 壳，转出来一样就不值得换）。
fn paste_markdown_from_html(
    html: &str,
    plain: &str,
    base_dir: Option<&Path>,
    attachments_dir: &str,
) -> Option<String> {
    let opts = importers::Options { base_dir, attachments_dir };
    let document = importers::html(html.as_bytes(), &opts).ok()?;
    (document.markdown.trim() != plain.trim()).then_some(document.markdown)
}

impl Viewer {
    /// Ctrl+V。剪贴板里带 text/html 的（网页、Word 复制的）转成 Markdown 再粘；
    /// 只有图片（位图，或复制进剪贴板的图片文件）时存进附件目录并插入链接。
    pub(super) fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        if string_text(&item).is_some() && let Some(markdown) = self.paste_markdown_from_clipboard(&item) {
            self.paste_text(markdown, window, cx);
            return;
        }
        self.paste_clipboard(item, window, cx);
    }

    /// 剪贴板 text/html 那一路转出来的 Markdown：网页、Word 复制的内容比纯文本完整
    /// （链接、加粗、表格都在，粘贴即清理，对标 NoteLume）。gpui 的剪贴板接口只给得出
    /// 纯文本，HTML 走子进程读（见 `clipboard` 模块）；读不到、转不动、或者转出来跟
    /// 纯文本一样（纯文本编辑器附带的 HTML 壳），都返回 None 退回纯文本粘贴。
    fn paste_markdown_from_clipboard(&self, item: &ClipboardItem) -> Option<String> {
        let plain = string_text(item)?;
        let html = clipboard::read_html()?;
        paste_markdown_from_html(&html, &plain, self.base_dir.as_deref(), self.config.attachments_dir())
    }

    pub(super) fn paste_clipboard(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = string_text(&item) {
            self.paste_text(text, window, cx);
            return;
        }
        let images = pending_images(item.entries());
        if !images.is_empty() {
            self.import_images(images, window, cx);
        } else if let Some(text) = item.text() {
            // 复制的是别的文件:路径当文字粘贴
            self.paste_text(text, window, cx);
        } else if !item.entries().is_empty() {
            self.notify(tr!("剪贴板里的内容粘贴不了：只支持文字，以及 png / jpg / gif / webp / bmp / svg 图片"), window, cx);
        }
    }

    fn paste_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() {
            return;
        }
        // 单元格里:竖线转义、换行并成空格;行尾少写的格先补到行上
        let text = if self.active_cell().is_some() {
            self.materialize_cell(window, cx);
            typemark::table::escape(&text)
        } else {
            text
        };
        self.edit(|buf| buf.type_text(&text), window, cx);
    }

    /// 拖放：拖进来的是 Markdown 文件就打开它；图片文件存进附件目录并插入链接。
    pub(super) fn drop_paths(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        self.drag_hover.set(false);
        if self.show_settings || self.quit_prompt || self.about_open {
            return;
        }
        let files: Vec<&PathBuf> = paths.paths().iter().filter(|path| path.is_file()).collect();
        if let Some(doc) = files.iter().copied().find(|path| is_markdown(path)) {
            self.open_path(doc, cx);
            return;
        }
        let images = pending_images(&[ClipboardEntry::ExternalPaths(paths.clone())]);
        if images.is_empty() {
            if !files.is_empty() {
                self.notify(tr!("只能打开 Markdown 文件，或插入 png / jpg / gif / webp / bmp / svg 图片"), window, cx);
            }
            return;
        }
        self.import_images(images, window, cx);
    }

    /// 把图片存进附件目录并在正文里插入链接。文档还没有保存路径时先"另存为"，存好了接着做。
    fn import_images(&mut self, images: Vec<PendingImage>, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_settings || self.quit_prompt || self.about_open {
            return;
        }
        if self.file_path.is_none() {
            // 相对链接以文档目录为基准:先让文档有个落点。对话框已经开着就并进同一批
            let first = self.pending_images.is_none();
            self.pending_images.get_or_insert_with(Vec::new).extend(images);
            if first {
                self.save_as(window, cx);
            }
            return;
        }
        self.write_attachments(images, false, window, cx);
    }

    /// 另存为成功后的收尾：为粘贴图片而另存的，接着把图片写进附件目录。
    pub(super) fn resume_pending_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(images) = self.pending_images.take() else { return };
        if self.save_error.is_some() {
            self.notify(tr!("文档没有保存成功，图片没有插入：保存成功后再粘贴"), window, cx);
            return;
        }
        self.write_attachments(images, true, window, cx);
    }

    /// 另存为被取消：等着的图片不要了，告诉用户为什么没插进去。
    pub(super) fn drop_pending_images(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_images.take().is_some() {
            self.notify(tr!("图片没有插入：图片要存到文档旁边的附件目录，而文档还没有保存。保存后再粘贴"), window, cx);
        }
    }

    /// 读写文件放到后台线程，大图也不卡界面。`save_after`：这次写盘是为粘贴触发的"另存为"的收尾，
    /// 链接插完顺手再存一次，文档不会一存完又变成"未保存"。
    fn write_attachments(&mut self, images: Vec<PendingImage>, save_after: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = attachments::attachments_root(self.base_dir.as_deref(), self.config.attachments_dir()) else {
            self.notify(tr!("文档还没有保存成功，图片没有地方存：先保存文档"), window, cx);
            return;
        };
        let dir = self.config.attachments_dir().to_string();
        let doc = self.file_path.clone();
        cx.spawn_in(window, async move |viewer, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move {
                    images
                        .into_iter()
                        .map(|image| match image {
                            PendingImage::Bitmap { bytes, extension } => attachments::write_image(&root, &bytes, extension),
                            PendingImage::File(path) => attachments::copy_image(&path, &root),
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            cx.update(|window, cx| {
                viewer.update(cx, |viewer, cx| viewer.attachments_written(saved, &dir, doc, save_after, window, cx))
            })??;
            anyhow::Ok(())
        })
        .detach();
    }

    /// 后台写完附件：成功的拼成一段 Markdown 插进正文（一次编辑，撤销只退链接），失败的提示原因。
    fn attachments_written(
        &mut self,
        saved: Vec<std::io::Result<PathBuf>>,
        dir: &str,
        doc: Option<PathBuf>,
        save_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 写盘期间换了文档:链接是按原来那个文档的目录算的，不能再插进现在的文档
        if self.file_path != doc {
            self.notify(tr!("文档已经切换，图片没有插入"), window, cx);
            return;
        }
        let (mut markdown, mut failure) = (Vec::new(), None);
        for result in saved {
            match result {
                Ok(path) => {
                    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().to_string());
                    markdown.push(attachments::markdown_image(tr!("图片"), &attachments::link_path(dir, &name)));
                }
                Err(err) => failure = Some(err),
            }
        }
        if !markdown.is_empty() {
            self.insert_block(&markdown.join("\n\n"), window, cx);
        }
        if save_after && failure.is_none() && let Some(path) = self.file_path.clone() {
            self.write_to(&path, cx);
        }
        if let Some(err) = failure {
            self.notify(tr!("图片没有存进附件目录：{}", err), window, cx);
        }
    }

    /// 在正文里插入一段独立成块的内容（粘贴、拖入的图片）。编辑模式下落了光标，就插在光标所在那一块的后面，
    /// 图片总是自成一个段落，不会落进标题、代码块或表格里；其余情况（预览模式、空文档）接到文末。
    /// 前后各隔一个空行（本来隔开了的不再加），编辑模式下光标落到插入的内容后面。
    fn insert_block(&mut self, markdown: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.buf.text.clone();
        let end = text.trim_end().len();
        let at_caret = self.edit_mode && self.caret_shown && !text.trim().is_empty();
        let mut at = match (at_caret, self.block_ranges.get(self.block_at(self.buf.cursor))) {
            (true, Some(range)) => range.end.min(end),
            _ => end,
        };
        // 那一块后面只剩空白:贴着文末插，文件末尾的换行还留在最后
        if text[at..].trim().is_empty() {
            at = end;
        }
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        // 末尾 / 开头有几个换行（CRLF 算一个）
        let trailing = |s: &str| s.bytes().rev().take_while(|b| matches!(b, b'\n' | b'\r')).filter(|b| *b == b'\n').count();
        let leading = |s: &str| s.bytes().take_while(|b| matches!(b, b'\n' | b'\r')).filter(|b| *b == b'\n').count();
        let gap = |newlines: usize| match newlines {
            0 => format!("{newline}{newline}"),
            1 => newline.to_string(),
            _ => String::new(),
        };
        let (before, after) = (&text[..at], &text[at..]);
        let head = if before.trim().is_empty() { String::new() } else { gap(trailing(before)) };
        let tail = if after.trim().is_empty() { String::new() } else { gap(leading(after)) };
        let start = at + head.len();
        self.edit(|buf| Some(buf.replace_range(at, at, &format!("{head}{markdown}{tail}"))), window, cx);
        if !self.edit_mode {
            // 预览模式没有光标可滚:把新内容那一块滚到视口顶部
            self.caret_shown = false;
            self.reveal_caret.set(false);
            self.reveal_block = Some(RevealBlock { block: self.block_at(start), steps: REVEAL_STEPS, last: None });
            self.reveal_block_top(window, cx);
        }
    }

    /// 把 `reveal_block` 记的那一块往视口顶部滚。没测量过的块一次滚不到底（列表只量过构建出来的条目），
    /// 所以每来一帧再滚一次：滚不动了或拍数用完就停，不会空转。
    pub(super) fn reveal_block_top(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut reveal) = self.reveal_block else { return };
        let top = self.list_state.logical_scroll_top();
        let now = (top.item_ix, f32::from(top.offset_in_item));
        let stuck = reveal.last == Some(now);
        reveal.last = Some(now);
        if stuck || reveal.steps == 0 {
            self.reveal_block = None;
            return;
        }
        reveal.steps -= 1;
        self.reveal_block = Some(reveal);
        self.list_state.scroll_to(ListOffset { item_ix: reveal.block, offset_in_item: px(0.) });
        self.redraw_after_frame(window, cx);
    }

    /// 右上角弹出一条提示。
    pub(super) fn notify(&mut self, message: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        window.push_notification(Notification::error(message), cx);
    }

    /// 调试构建：把一张图片文件当作"剪贴板里只有这张图"走一遍粘贴流程
    /// （配合 `TYPEMARK_DEBUG_ACTION=paste`，不经过系统剪贴板）。
    #[cfg(debug_assertions)]
    pub(super) fn debug_paste_image(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let format = match attachments::image_extension(path).as_deref() {
            Some("png") => ImageFormat::Png,
            Some("jpg" | "jpeg") => ImageFormat::Jpeg,
            Some("gif") => ImageFormat::Gif,
            Some("webp") => ImageFormat::Webp,
            Some("bmp") => ImageFormat::Bmp,
            Some("svg") => ImageFormat::Svg,
            _ => return,
        };
        let Ok(bytes) = std::fs::read(path) else { return };
        self.paste_clipboard(ClipboardItem::new_image(&Image { format, bytes, id: 0 }), window, cx);
    }

    /// 调试构建：把一个 HTML 文件当作剪贴板的 `text/html` 那一路转出来粘贴
    /// （配合 `TYPEMARK_DEBUG_PASTE_HTML=路径`，不经过系统剪贴板；
    /// 没有纯文本对照，转换出来就能用）。
    #[cfg(debug_assertions)]
    pub(super) fn debug_paste_html(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(html) = std::fs::read_to_string(path) else { return };
        let Some(markdown) = paste_markdown_from_html(&html, "", self.base_dir.as_deref(), self.config.attachments_dir())
        else {
            self.notify(tr!("{} 转不出 Markdown", path.display()), window, cx);
            return;
        };
        self.paste_text(markdown, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes() -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 1, 2, 3]
    }

    #[test]
    fn clipboard_images_come_from_bitmaps_and_image_files() {
        let bitmap = ClipboardItem::new_image(&Image { format: ImageFormat::Png, bytes: png_bytes(), id: 0 });
        assert_eq!(pending_images(bitmap.entries()), vec![PendingImage::Bitmap { bytes: png_bytes(), extension: "png" }]);
        assert!(string_text(&bitmap).is_none(), "位图不是文字");
        assert!(bitmap.text().is_none());

        let tiff = ClipboardItem::new_image(&Image { format: ImageFormat::Tiff, bytes: png_bytes(), id: 0 });
        assert!(pending_images(tiff.entries()).is_empty(), "阅读器显示不了的格式不收");

        let paths = ClipboardItem {
            entries: vec![ClipboardEntry::ExternalPaths(ExternalPaths(
                [PathBuf::from("/a/shot.PNG"), PathBuf::from("/a/notes.txt"), PathBuf::from("/a/doc.md")]
                    .into_iter()
                    .collect(),
            ))],
        };
        assert_eq!(pending_images(paths.entries()), vec![PendingImage::File(PathBuf::from("/a/shot.PNG"))]);
        assert!(string_text(&paths).is_none(), "复制进剪贴板的文件不算文字");
        assert_eq!(paths.text().as_deref(), Some("/a/shot.PNG/a/notes.txt/a/doc.md"), "ClipboardItem 自己会把路径拼成文字");

        let text = ClipboardItem {
            entries: vec![ClipboardEntry::String(gpui::ClipboardString::new("第一段".into())), paths.entries()[0].clone()],
        };
        assert_eq!(string_text(&text).as_deref(), Some("第一段"), "文字优先于图片文件");
        assert_eq!(pending_images(&text.entries()[1..]).len(), 1);
    }

    #[test]
    fn markdown_files_are_recognized_by_extension() {
        assert!(is_markdown(Path::new("/a/b.md")));
        assert!(is_markdown(Path::new("/a/b.MARKDOWN")));
        assert!(!is_markdown(Path::new("/a/b.md.txt")));
        assert!(!is_markdown(Path::new("/a/b.png")));
    }

    #[test]
    fn pasted_html_becomes_markdown_richer_than_plain_text() {
        // 网页片段:链接、加粗都在,比纯文本完整
        let html = "<html><body><!--StartFragment--><p>看<a href=\"https://example.com\">这里</a>和<b>加粗</b></p><!--EndFragment--></body></html>";
        let markdown = paste_markdown_from_html(html, "看这里和加粗", None, "attachments").unwrap();
        assert!(markdown.contains("[这里](https://example.com)"), "{markdown}");
        assert!(markdown.contains("**加粗**"), "{markdown}");

        // 表格(带表头,htmd 才认):纯文本只有制表符,HTML 转出真正的表格
        let html = "<table><tr><th>名</th><th>数</th></tr><tr><td>甲</td><td>1</td></tr></table>";
        let markdown = paste_markdown_from_html(html, "名\t数\n甲\t1", None, "attachments").unwrap();
        assert!(markdown.contains("| 名 |"), "{markdown}");

        // 纯文本编辑器附带的 HTML 壳:转出来和纯文本一样,退回纯文本
        let html = "<pre>原样的一段文字</pre>";
        assert_eq!(paste_markdown_from_html(html, "原样的一段文字", None, "attachments"), None);
        // 转不动 / 空的:同样退回
        assert_eq!(paste_markdown_from_html("", "文字", None, "attachments"), None);
        assert_eq!(paste_markdown_from_html("不是 html 的文字", "不是 html 的文字", None, "attachments"), None);
    }
}
