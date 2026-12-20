//! Mermaid 图内置渲染:用纯 Rust 的 mermaid-rs-renderer(23 种图,无浏览器/node 依赖)
//! 把代码块渲染成 SVG,缓存于 `~/.cache/typemark/mermaid/<内容哈希>.svg`。

use std::path::PathBuf;
use std::sync::Arc;

use gpui::RenderImage;

use crate::config::home_dir;
use crate::tr;

/// mermaid 代码块的渲染状态(按内容哈希缓存于视图)。
#[derive(Clone, Debug)]
pub enum MermaidState {
    /// 排队/渲染中。
    Pending,
    /// 渲染完成,可直接交给 gpui 的位图。
    Ready(Arc<RenderImage>),
    /// 渲染失败的原因(语法不支持等)。
    Failed(String),
}

/// 这段代码块是否交给 mermaid 渲染(语言标记 mermaid / mmd)。
pub fn is_mermaid_lang(lang: &str) -> bool {
    matches!(lang.trim().to_ascii_lowercase().as_str(), "mermaid" | "mmd")
}

/// 内容键:视图缓存与请求去重用。
pub fn content_key(source: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in source.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// 系统字体库(只加载一次,后续复用):mermaid 文字标签排版用,公式里的中文也从这里找正文字体。
/// 第一次调用要扫一遍系统字体(几百毫秒),只能放在后台线程。
pub(crate) fn system_fontdb() -> usvg::fontdb::Database {
    static DB: std::sync::OnceLock<usvg::fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        db
    })
    .clone()
}

/// 渲染缓存文件:内容决定路径,同样的图不重复渲染。
pub fn cache_path(source: &str) -> PathBuf {
    cache_dir().join(format!("{:016x}.svg", content_key(source)))
}

pub fn cache_dir() -> PathBuf {
    let root = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"));
    root.join("typemark").join("mermaid")
}

/// 渲染一段 mermaid 源码为 gpui 位图(阻塞,放后台执行器跑)。
/// 流程:mermaid-rs-renderer 出 SVG → usvg 解析 → resvg 光栅化(不超 max,最多 2x 清晰度)
/// → BGRA 像素交给 gpui。文字由 resvg 的字体栈排版(CJK 走系统字体)。
pub fn render_to_bitmap(source: &str, max_w: f32, max_h: f32) -> Result<Arc<RenderImage>, String> {
    let svg = mermaid_rs_renderer::render(source).map_err(|e| tr!("mermaid 渲染失败:{}", e))?;
    rasterize(&svg, max_w, max_h, Some(std::sync::Arc::new(system_fontdb())))
}

/// 光栅化一段现成的 SVG。没有文字的图(应用图标)不走系统字体库,不必扫字体。
pub fn rasterize_svg(svg: &str, max_w: f32, max_h: f32) -> Result<Arc<RenderImage>, String> {
    rasterize(svg, max_w, max_h, None)
}

/// usvg 解析 → resvg 光栅化(不超 max,最多 2x 清晰度)→ BGRA 像素交给 gpui。
/// 文字按给定的字体库排版(CJK 走系统字体);`fontdb` 为 None 时图里不能有文字。
fn rasterize(
    svg: &str,
    max_w: f32,
    max_h: f32,
    fontdb: Option<std::sync::Arc<usvg::fontdb::Database>>,
) -> Result<Arc<RenderImage>, String> {
    let mut opts = usvg::Options::default();
    if let Some(fontdb) = fontdb {
        opts.fontdb = fontdb;
        opts.font_family = "Noto Sans CJK SC".into();
    }
    let tree = usvg::Tree::from_str(svg, &opts).map_err(|e| tr!("SVG 解析失败:{}", e))?;
    let size = tree.size();
    let (w, h) = (size.width(), size.height());
    if !(w > 0.0 && h > 0.0) {
        return Err(tr!("SVG 尺寸无效").to_string());
    }
    let scale = (max_w / w).min(max_h / h).clamp(0.1, 2.0);
    let (pw, ph) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph).ok_or(tr!("位图创建失败"))?;
    let transform = usvg::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let data = pixmap.data_mut();
    for pixel in data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let rgba = image::RgbaImage::from_raw(pw, ph, data.to_vec()).ok_or(tr!("位图尺寸不匹配"))?;
    let image = gpui::RenderImage::new([image::Frame::new(rgba)]);
    Ok(Arc::new(image))
}

#[cfg(test)]
mod probes {
    #[test]
    fn probe_render_output() {
        let d = "flowchart TD\n  A[开始] --> B{判断}\n  B -->|是| C[完成]\n  B -->|否| D[取消]";
        let svg = mermaid_rs_renderer::render(d).unwrap();
        println!("LEN {}", svg.len());
        assert!(svg.contains("<text"), "mermaid 输出里没有文字");
        assert!(svg.contains("<path"), "mermaid 输出里没有连线");
        // 留一份渲染结果在临时目录里,方便肉眼检查
        let dir = std::env::temp_dir().join("md-mtest");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("flow.svg"), &svg).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "关于"对话框的应用图标走不带字体库的光栅化:仓库里的图标要能解析出方形位图
    #[test]
    fn bundled_app_icon_rasterizes() {
        let icon = rasterize_svg(include_str!("../docs/typemark.svg"), 128.0, 128.0).unwrap();
        let size = icon.size(0);
        assert_eq!((size.width.0, size.height.0), (128, 128));
    }

    #[test]
    fn detects_mermaid_lang_tags() {
        for lang in ["mermaid", "Mermaid", " mmd ", "mmd"] {
            assert!(is_mermaid_lang(lang), "{lang}");
        }
        for lang in ["", "rust", "mermaidx", "MMDx"] {
            assert!(!is_mermaid_lang(lang), "{lang}");
        }
    }

    #[test]
    fn cache_key_depends_on_content() {
        let a = cache_path("graph TD; A-->B;");
        let b = cache_path("graph TD; A-->C;");
        let again = cache_path("graph TD; A-->B;");
        assert_ne!(a, b);
        assert_eq!(a, again);
        assert!(a.file_name().unwrap().to_string_lossy().ends_with(".svg"));
    }

}
