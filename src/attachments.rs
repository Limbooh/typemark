//! 附件：粘贴、拖进来的图片存进"文档相对的附件目录"，正文里写相对路径的 Markdown 链接。
//!
//! 存的是剪贴板 / 源文件给的原始字节，不重新编码；文件名带时间戳，同一秒内的第二个起加序号，
//! 用"只创建不覆盖"的方式打开，已有文件绝不会被盖掉。

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::tr;

/// 能直接存盘、阅读器也能显示的图片扩展名。
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

/// 附件目录的绝对位置：配置成绝对路径就用它，否则挂在文档目录下。
/// 内置示例没有文档目录，也没有附件目录。
pub fn attachments_root(base_dir: Option<&Path>, attachments_dir: &str) -> Option<PathBuf> {
    let dir = Path::new(attachments_dir);
    match (dir.is_absolute(), base_dir) {
        (true, _) => Some(dir.to_path_buf()),
        (false, Some(base)) => Some(base.join(dir)),
        (false, None) => None,
    }
}

/// `format` 对应的文件扩展名；阅读器显示不了的格式（TIFF、ICO 等）返回 None。
pub fn extension_for_format(format: gpui::ImageFormat) -> Option<&'static str> {
    let ext = format.extension();
    IMAGE_EXTENSIONS.contains(&ext).then_some(ext)
}

/// 这个路径是不是阅读器能显示的图片文件；是就返回它的小写扩展名。
pub fn image_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_EXTENSIONS.contains(&ext.as_str()).then_some(ext)
}

/// 链接里写的路径：附件目录 + 文件名，分隔符一律用 `/`。
pub fn link_path(attachments_dir: &str, file_name: &str) -> String {
    let dir = link_dir(attachments_dir, cfg!(windows));
    if dir.is_empty() || dir == "." {
        file_name.to_string()
    } else {
        format!("{dir}/{file_name}")
    }
}

/// 链接里的目录部分：去掉末尾的分隔符。Windows 的 `\` 在 Markdown 链接里是转义符，一律写成 `/`
/// （别处的反斜杠是文件名里实打实的字符，留给 `markdown_image` 转义）。
fn link_dir(attachments_dir: &str, windows: bool) -> String {
    let dir = if windows { attachments_dir.replace('\\', "/") } else { attachments_dir.to_string() };
    dir.trim_end_matches('/').to_string()
}

/// 一张图片的 Markdown：`![说明](路径)`。路径里有空格、括号时用 `<...>` 包起来
/// （CommonMark 允许的写法，Obsidian / Typora / GitHub 都认），里面的尖括号和反斜杠加转义。
pub fn markdown_image(alt: &str, path: &str) -> String {
    let needs_brackets = path.chars().any(|c| {
        matches!(c, ' ' | '\t' | '(' | ')' | '<' | '>' | '\\') || c.is_control()
    });
    let destination = if needs_brackets {
        let mut inner = String::with_capacity(path.len() + 8);
        for c in path.chars() {
            match c {
                '<' | '>' | '\\' => {
                    inner.push('\\');
                    inner.push(c);
                }
                '\n' | '\r' => {}
                c => inner.push(c),
            }
        }
        format!("<{inner}>")
    } else {
        path.to_string()
    };
    format!("![{alt}]({destination})")
}

fn timestamp() -> String {
    jiff::Zoned::now().strftime("%Y%m%d-%H%M%S").to_string()
}

/// 以"只创建不覆盖"的方式写出 `bytes`；`name_fn` 按序号给出文件名，序号从 0 起。
/// 写到一半失败时把残缺的文件删掉。
fn create_exclusive(dir: &Path, bytes: &[u8], mut name_fn: impl FnMut(u32) -> String) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let mut serial = 0;
    loop {
        let path = dir.join(name_fn(serial));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(err) = file.write_all(bytes) {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err(err);
                }
                return Ok(path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => serial += 1,
            Err(err) => return Err(err),
        }
    }
}

/// 把剪贴板里的图片字节写进附件目录：`image-YYYYMMDD-HHMMSS.扩展名`，同一秒内重名时加 `-序号`。
pub fn write_image(dir: &Path, bytes: &[u8], extension: &str) -> std::io::Result<PathBuf> {
    let stamp = timestamp();
    create_exclusive(dir, bytes, |serial| match serial {
        0 => format!("image-{stamp}.{extension}"),
        n => format!("image-{stamp}-{n}.{extension}"),
    })
}

/// 把外面的一张图片文件复制进附件目录，保留原文件名；重名时加 `-序号`。
/// 文件本来就在这个目录里时原样返回，不复制。
pub fn copy_image(source: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    if source.parent() == Some(dir) {
        return Ok(source.to_path_buf());
    }
    let Some(stem) = source.file_stem().and_then(|s| s.to_str()) else {
        return Err(std::io::Error::other(tr!("文件名不是合法的 UTF-8")));
    };
    let Some(extension) = image_extension(source) else {
        return Err(std::io::Error::other(tr!("不是支持的图片格式")));
    };
    let bytes = std::fs::read(source)?;
    create_exclusive(dir, &bytes, |serial| match serial {
        0 => format!("{stem}.{extension}"),
        n => format!("{stem}-{n}.{extension}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("typemark-attach-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn attachments_root_follows_the_document_unless_absolute() {
        let base = Path::new("/home/me/notes");
        assert_eq!(attachments_root(Some(base), "attachments"), Some(PathBuf::from("/home/me/notes/attachments")));
        assert_eq!(attachments_root(Some(base), "img/sub"), Some(PathBuf::from("/home/me/notes/img/sub")));
        assert_eq!(attachments_root(None, "attachments"), None);
        assert_eq!(attachments_root(None, "/tmp/img"), Some(PathBuf::from("/tmp/img")));
    }

    #[test]
    fn image_extensions_are_the_ones_the_viewer_can_show() {
        assert_eq!(image_extension(Path::new("a/b.PNG")), Some("png".into()));
        assert_eq!(image_extension(Path::new("a.jpeg")), Some("jpeg".into()));
        assert_eq!(image_extension(Path::new("a.tiff")), None);
        assert_eq!(image_extension(Path::new("a.md")), None);
        assert_eq!(image_extension(Path::new("a")), None);
        assert_eq!(extension_for_format(gpui::ImageFormat::Png), Some("png"));
        assert_eq!(extension_for_format(gpui::ImageFormat::Tiff), None);
    }

    #[test]
    fn link_paths_use_forward_slashes() {
        assert_eq!(link_path("attachments", "image-1.png"), "attachments/image-1.png");
        assert_eq!(link_path("img/", "a b.png"), "img/a b.png");
        assert_eq!(link_path(".", "x.png"), "x.png");
        assert_eq!(link_path("", "x.png"), "x.png");
        assert_eq!(link_dir("assets\\img", true), "assets/img", "Windows 目录写成 / 分隔");
        assert_eq!(link_dir("C:\\Users\\me\\img", false), "C:\\Users\\me\\img", "别处目录里的反斜杠是文件名的一部分");
        let elsewhere = format!("{}/a.png", link_dir("C:\\Users\\me\\img", false));
        assert_eq!(markdown_image("图片", &elsewhere), "![图片](<C:\\\\Users\\\\me\\\\img/a.png>)", "留在链接里的反斜杠要转义");
        let windows = format!("{}/a.png", link_dir("C:\\Users\\me\\img", true));
        assert_eq!(markdown_image("图片", &windows), "![图片](C:/Users/me/img/a.png)");
    }

    #[test]
    fn markdown_escapes_only_when_needed() {
        assert_eq!(markdown_image("图片", "attachments/a.png"), "![图片](attachments/a.png)");
        assert_eq!(markdown_image("图片", "附件/图片 一.png"), "![图片](<附件/图片 一.png>)");
        assert_eq!(markdown_image("图片", "img/a(1).png"), "![图片](<img/a(1).png>)");
        assert_eq!(markdown_image("图片", "img/a<b>.png"), "![图片](<img/a\\<b\\>.png>)");
    }

    #[test]
    fn written_images_never_overwrite_existing_files() {
        let dir = scratch("write");
        std::fs::write(dir.join("image-x.png"), b"old").unwrap();
        let first = write_image(&dir, b"first", "png").unwrap();
        let second = write_image(&dir, b"second", "png").unwrap();
        assert_ne!(first, second, "同一秒里两次写入文件名不同");
        assert_eq!(first.parent(), Some(dir.as_path()));
        assert_eq!(std::fs::read(&first).unwrap(), b"first");
        assert_eq!(std::fs::read(&second).unwrap(), b"second");
        assert_eq!(std::fs::read(dir.join("image-x.png")).unwrap(), b"old", "已有的文件不动");
        let name = first.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("image-") && name.ends_with(".png"), "{name}");
        // 中段是 YYYYMMDD-HHMMSS
        let stamp = &name[6..name.len() - 4];
        assert_eq!(stamp.len(), 15, "{name}");
        assert!(stamp.as_bytes().iter().all(|b| b.is_ascii_digit() || *b == b'-'), "{name}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copied_images_keep_their_name_and_skip_themselves() {
        let dir = scratch("copy");
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("shot.png"), b"\x89PNG").unwrap();
        let attachments = dir.join("attachments");
        let copied = copy_image(&src.join("shot.png"), &attachments).unwrap();
        assert_eq!(copied, attachments.join("shot.png"));
        assert_eq!(std::fs::read(&copied).unwrap(), b"\x89PNG");
        let again = copy_image(&src.join("shot.png"), &attachments).unwrap();
        assert_eq!(again, attachments.join("shot-1.png"), "重名时加序号，不覆盖");
        assert_eq!(std::fs::read(&copied).unwrap(), b"\x89PNG");
        assert_eq!(copy_image(&copied, &attachments).unwrap(), copied, "已经在附件目录里的不复制");
        assert!(copy_image(&src.join("shot.png"), &src).is_ok());
        std::fs::write(src.join("notes.txt"), b"x").unwrap();
        assert!(copy_image(&src.join("notes.txt"), &attachments).is_err(), "不是图片的文件不收");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
