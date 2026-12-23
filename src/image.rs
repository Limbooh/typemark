//! 图片的尺寸探测、按显示尺寸解码和位图缓存。渲染层和滚动条高度表共用这里的尺寸算法，
//! 两边的块高度才一致。
//!
//! 打开文档时只读各图片文件头部的宽高（不解码像素）：显示时不超过自然尺寸，
//! 宽于阅读列时等比缩小；读不出尺寸的用固定槽位；网络图片不下载，显示一行说明。
//! 图片进入视野后才在后台解码，且只解码到显示尺寸；结果放进有上限的缓存，图片再多内存也有界。

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::RenderImage;

use crate::config::resolve_with_attachments;
use crate::markdown::Block;
use crate::metrics::{Metrics, COLUMN_W, IMAGE_SLOT_H, IMAGE_SLOT_W, SVG_H, SVG_W};
use crate::tr;

/// 位图缓存上限（解码后的像素字节）。超出后淘汰最久没显示的图片。
pub const IMAGE_CACHE_BUDGET: usize = 24 * 1024 * 1024;
/// 同时在后台解码的图片数：解码期间会短暂占用原始分辨率大小的内存。
const MAX_DECODING: usize = 2;
/// 单张图片解码时的内存上限，超过的不解码。
const DECODE_LIMIT: u64 = 256 * 1024 * 1024;
/// 缩小不到一半用重采样保质量，缩小更多用快速缩略图算法。
const FAST_SHRINK_BELOW: f32 = 0.5;
const READ_ERROR: &str = "读取失败";

/// 文档里一张图片的解析结果（打开文档时算一次）。
#[derive(Clone, Debug, PartialEq)]
pub enum ImageKind {
    /// 网络地址：不下载。
    Remote,
    /// 本地文件找不到。
    Missing,
    /// 本地文件；`size` 是文件头里的像素尺寸，读不出为 None。
    Local { path: PathBuf, size: Option<(u32, u32)> },
}

/// 图片在版面里占的区域。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageBox {
    /// 显示为 宽 × 高。
    Sized(f32, f32),
    /// 一行高的说明框（网络图片 / 文件缺失）。
    Note,
}

impl ImageBox {
    pub fn size(self, m: &Metrics) -> (f32, f32) {
        match self {
            Self::Sized(w, h) => (w, h),
            Self::Note => (COLUMN_W, m.image_note_height()),
        }
    }
}

/// 收集文档里出现的图片地址（含引用、列表、表格里的嵌套内容）。
pub fn collect_urls(blocks: &[Block], out: &mut Vec<String>) {
    fn walk_inlines(inlines: &[crate::markdown::Inline], out: &mut Vec<String>) {
        use crate::markdown::Inline;
        for inline in inlines {
            match inline {
                Inline::Image { url, .. } => {
                    if !out.contains(url) {
                        out.push(url.clone());
                    }
                }
                Inline::Strong(children)
                | Inline::Emphasis(children)
                | Inline::Strikethrough(children)
                | Inline::Link { children, .. } => walk_inlines(children, out),
                Inline::Text(_) | Inline::Code(_) | Inline::FootnoteRef(_) | Inline::Math(_) => {}
            }
        }
    }
    for block in blocks {
        match block {
            Block::Heading { inlines, .. } | Block::Paragraph(inlines) => walk_inlines(inlines, out),
            Block::Quote(blocks) => collect_urls(blocks, out),
            Block::Callout { body, .. } => collect_urls(body, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_urls(item, out);
                }
            }
            Block::Table { header, rows, .. } => {
                for cell in header.iter().chain(rows.iter().flatten()) {
                    walk_inlines(cell, out);
                }
            }
            Block::Code { .. } | Block::Rule | Block::RawHtml(_) => {}
            // 脚注定义体里的图片也算文档图片；块公式没有图片
            Block::FootnoteDefinition { blocks, .. } => collect_urls(blocks, out),
            Block::Math(_) => {}
        }
    }
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// 百分号解码（markdown 图片地址里的空格等会被编码成 %20）。
pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

pub fn is_svg(path: &Path) -> bool {
    path.extension().map(|e| e.eq_ignore_ascii_case("svg")).unwrap_or(false)
}

impl ImageKind {
    /// 解析图片地址：网络地址、绝对路径（含 file://）、相对文档目录、附件目录。
    pub fn classify(url: &str, base_dir: Option<&Path>, attachments: &[String]) -> Self {
        if is_http_url(url) {
            return Self::Remote;
        }
        let decoded = percent_decode(url);
        let decoded = decoded.strip_prefix("file://").unwrap_or(&decoded).to_string();
        let candidate = Path::new(&decoded);
        let path = if candidate.is_absolute() {
            candidate.exists().then(|| candidate.to_path_buf())
        } else {
            resolve_with_attachments(&decoded, base_dir, attachments)
        };
        let Some(path) = path else {
            return Self::Missing;
        };
        Self::Local { size: probe_size(&path), path }
    }

    /// 显示区域：随字号缩放，最宽到阅读列宽，不放大超过自然尺寸。
    pub fn box_in(&self, m: &Metrics) -> ImageBox {
        let (w, h) = match self {
            Self::Remote | Self::Missing => return ImageBox::Note,
            Self::Local { path, size } => match (is_svg(path), size) {
                (true, _) => (SVG_W, SVG_H),
                (false, Some((w, h))) => (*w as f32, *h as f32),
                (false, None) => return ImageBox::Sized(IMAGE_SLOT_W.min(COLUMN_W), IMAGE_SLOT_H),
            },
        };
        let (mut w, mut h) = (w * m.scale, h * m.scale);
        if w > COLUMN_W {
            h = h * COLUMN_W / w;
            w = COLUMN_W;
        }
        ImageBox::Sized(w, h)
    }
}

/// 读文件头里的像素尺寸：PNG / JPEG / GIF / BMP / WebP。读不出返回 None。
pub fn probe_size(path: &Path) -> Option<(u32, u32)> {
    let mut file = std::fs::File::open(path).ok()?;
    // JPEG 的尺寸信息在文件头部的任意位置（通常在缩略图/EXIF 之后），分段读够为止
    const CHUNK: usize = 64 * 1024;
    const LIMIT: usize = 1024 * 1024;
    let mut buf = Vec::new();
    let mut chunk = [0u8; CHUNK];
    loop {
        let n = std::io::Read::read(&mut file, &mut chunk).ok()?;
        let more = n == CHUNK;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(size) = probe_bytes(&buf) {
            return Some(size);
        }
        if !more || buf.len() >= LIMIT || n == 0 {
            return None;
        }
    }
}

fn be16(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize)
}

fn be32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(i)?, *b.get(i + 1)?, *b.get(i + 2)?, *b.get(i + 3)?]))
}

fn le16(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize)
}

fn le24(b: &[u8], i: usize) -> Option<u32> {
    Some(*b.get(i)? as u32 | (*b.get(i + 1)? as u32) << 8 | (*b.get(i + 2)? as u32) << 16)
}

/// 头部字节不全时返回 None，调用方继续读；数据完整但格式不认识时用 `Err(())` 区分。
fn probe_bytes(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 12 {
        return None;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (w, h) = (be32(b, 16), be32(b, 20));
        return match (w, h) {
            (Some(0), _) | (_, Some(0)) => None,
            _ => w.zip(h),
        };
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some((le16(b, 6)? as u32, le16(b, 8)? as u32));
    }
    if b.starts_with(b"BM") {
        let w = u32::from_le_bytes(b.get(18..22)?.try_into().ok()?);
        let h = i32::from_le_bytes(b.get(22..26)?.try_into().ok()?);
        return Some((w, h.unsigned_abs()));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(&b"WEBP"[..]) {
        // 只认第一种分块：简单格式的 VP8/VP8L，或扩展格式的 VP8X 画布尺寸
        return match b.get(12..16)? {
            b"VP8 " if b.get(23..26)? == [0x9d, 0x01, 0x2a] => {
                Some(((le16(b, 26)? & 0x3fff) as u32, (le16(b, 28)? & 0x3fff) as u32))
            }
            b"VP8L" if b.get(20)? == &0x2f => {
                let (b1, b2, b3, b4) = (*b.get(21)?, *b.get(22)?, *b.get(23)?, *b.get(24)?);
                let w = b1 as u32 | (b2 as u32 & 0x3f) << 8;
                let h = (b2 as u32) >> 6 | (b3 as u32) << 2 | (b4 as u32 & 0x0f) << 10;
                Some((w + 1, h + 1))
            }
            b"VP8X" => Some((le24(b, 24)? + 1, le24(b, 27)? + 1)),
            _ => None,
        };
    }
    if b.starts_with(&[0xff, 0xd8]) {
        return probe_jpeg(b);
    }
    None
}

/// JPEG：逐段跳过，直到 SOFn（C0–CF，除 C4/C8/CC）。
fn probe_jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    loop {
        let (marker_at, len_at) = match b.get(i) {
            None => return None,
            Some(0xff) => (i, i + 2),
            // 段之间允许填充的 0xff
            Some(_) if i > 2 && b[i - 1] == 0xff => (i - 1, i + 1),
            Some(_) => return None,
        };
        let marker = *b.get(marker_at + 1)?;
        let sof = (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if sof {
            let h = be16(b, marker_at + 5)?;
            let w = be16(b, marker_at + 7)?;
            return Some((w as u32, h as u32));
        }
        let len = be16(b, len_at)?;
        if len < 2 {
            return None;
        }
        i = len_at + len;
    }
}

/// 位图缓存键：文件 + 解码目标像素尺寸。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey {
    pub path: PathBuf,
    /// 最宽 / 最高（像素）。
    pub max: (u32, u32),
}

impl ImageKey {
    /// 显示尺寸（逻辑像素）× 屏幕像素比 = 解码目标尺寸。
    pub fn new(path: &Path, display: (f32, f32), pixel_ratio: f32) -> Self {
        let fit = |px: f32| (px * pixel_ratio).ceil().max(1.0) as u32;
        Self { path: path.to_path_buf(), max: (fit(display.0), fit(display.1)) }
    }
}

/// 解码一张本地图片并等比缩小到不超过 `max`（不放大），输出 gpui 可直接上传的 BGRA 位图。
/// 动图只取第一帧。失败时返回给读者看的原因。
pub fn decode_scaled(path: &Path, max: (u32, u32)) -> Result<Arc<RenderImage>, String> {
    let mut reader = image::ImageReader::open(path).map_err(|_| tr!(READ_ERROR).to_string())?;
    reader = reader.with_guessed_format().map_err(|_| tr!(READ_ERROR).to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(1 << 15);
    limits.max_image_height = Some(1 << 15);
    limits.max_alloc = Some(DECODE_LIMIT);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|e| match e {
        image::ImageError::Limits(_) => tr!("图片过大"),
        image::ImageError::IoError(_) => tr!(READ_ERROR),
        _ => tr!("无法解码"),
    })?;
    let (w, h) = (decoded.width() as f32, decoded.height() as f32);
    let decoded = if w > max.0 as f32 || h > max.1 as f32 {
        let ratio = (max.0 as f32 / w).min(max.1 as f32 / h);
        if ratio < FAST_SHRINK_BELOW {
            decoded.thumbnail(max.0, max.1)
        } else {
            decoded.resize(max.0, max.1, image::imageops::FilterType::Triangle)
        }
    } else {
        decoded
    };
    let mut rgba = decoded.into_rgba8();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([image::Frame::new(rgba)])))
}

fn bitmap_bytes(image: &RenderImage) -> usize {
    (0..image.frame_count()).map(|i| image.as_bytes(i).map_or(0, <[u8]>::len)).sum()
}

/// 一张图片当前的可用状态。
#[derive(Clone, Debug)]
pub enum ImageState {
    Ready(Arc<RenderImage>),
    Failed(String),
    /// 已登记请求，排队或解码中。
    Pending,
}

/// 文档的位图缓存：超过上限时淘汰最久没显示的图片，本帧显示中的不淘汰。
/// 被淘汰的位图交给调用方从窗口图集移除，显存才真正释放。
#[derive(Debug)]
pub struct ImageStore {
    entries: HashMap<ImageKey, (ImageState, u64)>,
    queue: VecDeque<ImageKey>,
    decoding: usize,
    frame: u64,
    bytes: usize,
    budget: usize,
}

impl ImageStore {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            queue: VecDeque::new(),
            decoding: 0,
            frame: 0,
            bytes: 0,
            budget,
        }
    }

    /// 每帧渲染开始时调用：之后取用的图片记为"本帧显示中"。
    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// 取图片：有解码结果就直接用，没有就登记请求并返回 Pending。
    /// 同一文件的其它尺寸（改过字号缩放）先拿来用，新尺寸解码好了再替换。
    pub fn get_or_request(&mut self, key: ImageKey) -> ImageState {
        if let Some((state, used)) = self.entries.get_mut(&key) {
            *used = self.frame;
            return state.clone();
        }
        let mut fallback = None;
        for (other, (state, used)) in self.entries.iter_mut() {
            if other.path != key.path {
                continue;
            }
            match state {
                ImageState::Ready(_) | ImageState::Failed(_) => {
                    // 能显示的优先于失败的，能显示的里挑最大的
                    let better = match &fallback {
                        None | Some(ImageState::Failed(_)) => true,
                        Some(ImageState::Ready(old)) => {
                            matches!(state, ImageState::Ready(image) if old.size(0).width.0 < image.size(0).width.0)
                        }
                        _ => false,
                    };
                    if better {
                        *used = self.frame;
                        fallback = Some(state.clone());
                    }
                }
                ImageState::Pending => {}
            }
        }
        // 解码失败与尺寸无关：别的尺寸已失败就不再排队
        let queued = !matches!(&fallback, Some(ImageState::Failed(_)));
        let state = if queued { ImageState::Pending } else { fallback.clone().unwrap() };
        self.entries.insert(key.clone(), (state, self.frame));
        if queued {
            self.queue.push_back(key);
        }
        fallback.unwrap_or(ImageState::Pending)
    }

    /// 取出可以开始解码的图片（同时在解码的不超过 `MAX_DECODING` 张）。
    pub fn startable(&mut self) -> Vec<ImageKey> {
        let mut out = Vec::new();
        while self.decoding < MAX_DECODING {
            let Some(key) = self.queue.pop_front() else { break };
            // 缓存清空过的请求作废
            if matches!(self.entries.get(&key), Some((ImageState::Pending, _))) {
                self.decoding += 1;
                out.push(key);
            }
        }
        out
    }

    /// 解码结束：记入结果，按上限淘汰，返回被淘汰的位图。
    /// 条目已被清掉（换了文档）时结果直接丢弃——没上传过图集，不需要回收。
    pub fn finish(
        &mut self,
        key: &ImageKey,
        result: Result<Arc<RenderImage>, String>,
    ) -> Vec<Arc<RenderImage>> {
        self.decoding = self.decoding.saturating_sub(1);
        match self.entries.get_mut(key) {
            Some((state, _)) if matches!(state, ImageState::Pending) => match result {
                Ok(image) => {
                    self.bytes += bitmap_bytes(&image);
                    *state = ImageState::Ready(image);
                }
                Err(reason) => *state = ImageState::Failed(reason),
            },
            _ => return Vec::new(),
        }
        self.evict()
    }

    /// 清空（换文档）：返回需要从图集移除的位图。
    pub fn clear(&mut self) -> Vec<Arc<RenderImage>> {
        self.queue.clear();
        self.bytes = 0;
        std::mem::take(&mut self.entries)
            .into_values()
            .filter_map(|(state, _)| match state {
                ImageState::Ready(image) => Some(image),
                _ => None,
            })
            .collect()
    }

    /// 当前缓存的像素字节。
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn evict(&mut self) -> Vec<Arc<RenderImage>> {
        let mut evicted = Vec::new();
        while self.bytes > self.budget {
            let victim = self
                .entries
                .iter()
                .filter(|(_, (_, used))| *used < self.frame)
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| key.clone());
            let Some(victim) = victim else { break };
            if let Some((ImageState::Ready(image), _)) = self.entries.remove(&victim) {
                self.bytes -= bitmap_bytes(&image);
                evicted.push(image);
            }
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_each_format() {
        assert_eq!(probe_bytes(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x02\x00\x00\x00\x00\xc8"), Some((512, 200)));
        assert_eq!(probe_bytes(b"GIF89a\x25\x00\x17\x00\x00\x00"), Some((37, 23)));
        let mut bmp = b"BM\x00\x00\x00\x00\x00\x00\x00\x006\x00\x00\x00(\x00\x00\x00\x25\x00\x00\x00\x17\x00\x00\x00".to_vec();
        assert_eq!(probe_bytes(&bmp), Some((37, 23)));
        bmp[22..26].copy_from_slice(&(-23i32).to_le_bytes());
        assert_eq!(probe_bytes(&bmp), Some((37, 23)));
        // WebP:有损(简单格式)/无损/扩展格式的画布尺寸
        assert_eq!(probe_bytes(b"RIFF\x00\x00\x00\x00WEBPVP8 \x00\x00\x00\x00\x50\x03\x00\x9d\x01\x2a\x25\x00\x17\x00"), Some((37, 23)));
        assert_eq!(probe_bytes(b"RIFF\x00\x00\x00\x00WEBPVP8L\x00\x00\x00\x00\x2f\x24\x80\x05\x00\x07"), Some((37, 23)));
        assert_eq!(probe_bytes(b"RIFF\x00\x00\x00\x00WEBPVP8X\x00\x00\x00\x00\x00\x00\x00\x00\x24\x00\x00\x16\x00\x00"), Some((37, 23)));
    }

    #[test]
    fn probes_jpeg_after_leading_segments() {
        let mut jpg = vec![0xff, 0xd8];
        for _ in 0..3 {
            jpg.extend_from_slice(&[0xff, 0xe0, 0x00, 0x10]); // APP0，长 16
            jpg.extend(std::iter::repeat_n(0u8, 14));
        }
        jpg.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x17, 0x00, 0x25, 0x03]);
        assert_eq!(probe_bytes(&jpg), Some((37, 23)));
        // 头部还没读到 SOF：返回 None，调用方继续读
        assert_eq!(probe_bytes(&jpg[..jpg.len() - 6]), None);
    }

    #[test]
    fn rejects_unknown_and_truncated_headers() {
        assert_eq!(probe_bytes(b"not an image at all"), None);
        assert_eq!(probe_bytes(b"\x89PNG"), None);
        assert_eq!(probe_size(Path::new("/nonexistent/_.png")), None);
    }

    #[test]
    fn classifies_urls_and_boxes_them() {
        let dir = std::env::temp_dir().join(format!("gpui-md-img-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("attachments")).unwrap();
        let png: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x01\x90\x00\x00\x00\x64\x08\x02\x00\x00\x00";
        std::fs::write(dir.join("attachments/obs.png"), png).unwrap();
        std::fs::write(dir.join("wide.png"), b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x0b\xb8\x00\x00\x01\x2c\x08\x02\x00\x00\x00").unwrap();
        std::fs::write(dir.join("broken.png"), b" surely not a png").unwrap();
        let att = vec!["attachments".to_string()];
        let m = Metrics::new(1.0);

        // 附件目录兜底：400×100 的图按自然尺寸显示，不放大
        let obs = ImageKind::classify("obs.png", Some(&dir), &att);
        assert_eq!(obs, ImageKind::Local { path: dir.join("attachments/obs.png"), size: Some((400, 100)) });
        assert_eq!(obs.box_in(&m), ImageBox::Sized(400.0, 100.0));
        // 3000×300 的图缩到列宽，等比
        let wide = ImageKind::classify("wide.png", Some(&dir), &att);
        assert_eq!(wide.box_in(&m), ImageBox::Sized(COLUMN_W, 80.0));
        // 放大字号跟着放大，但最宽到列宽
        assert_eq!(obs.box_in(&Metrics::new(1.5)), ImageBox::Sized(600.0, 150.0));
        assert_eq!(wide.box_in(&Metrics::new(2.0)), ImageBox::Sized(COLUMN_W, 80.0));
        // 读不出尺寸：固定槽位
        let broken = ImageKind::classify("broken.png", Some(&dir), &att);
        assert_eq!(broken.box_in(&m), ImageBox::Sized(IMAGE_SLOT_W, IMAGE_SLOT_H));
        // 网络地址 / 缺失 / 没有文档目录：说明框
        assert_eq!(ImageKind::classify("https://x.y/a.png", Some(&dir), &att).box_in(&m), ImageBox::Note);
        assert_eq!(ImageKind::classify("nope.png", Some(&dir), &att).box_in(&m), ImageBox::Note);
        assert_eq!(ImageKind::classify("obs.png", None, &att), ImageKind::Missing);
        assert_eq!(ImageBox::Note.size(&m), (COLUMN_W, m.image_note_height()));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collects_urls_from_nested_blocks() {
        let blocks = crate::markdown::parse(
            "![a](a.png) ![a](a.png)\n\n> ![b](b.png)\n\n- ![c](c.png)\n\n| ![d](d.png) |\n|---|\n| x |\n\n```![e](e.png)```\n",
        );
        let mut urls = Vec::new();
        collect_urls(&blocks, &mut urls);
        assert_eq!(urls, vec!["a.png", "b.png", "c.png", "d.png"]);
    }

    /// 建一个临时目录，测试结束删掉。
    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gpui-md-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn bitmap(w: u32, h: u32) -> Arc<RenderImage> {
        Arc::new(RenderImage::new([image::Frame::new(image::RgbaImage::new(w, h))]))
    }

    fn dims(image: &RenderImage) -> (i32, i32) {
        (image.size(0).width.0, image.size(0).height.0)
    }

    #[test]
    fn decodes_to_display_size_in_bgra() {
        let dir = temp_dir("decode");
        let path = dir.join("a.png");
        image::RgbaImage::from_pixel(400, 200, image::Rgba([255, 0, 0, 255])).save(&path).unwrap();

        assert_eq!(ImageKey::new(&path, (400.0, 200.0), 1.0).max, (400, 200));
        // 高分屏按像素比解码到两倍尺寸
        assert_eq!(ImageKey::new(&path, (400.0, 200.0), 2.0).max, (800, 400));
        assert_eq!(ImageKey::new(&path, (0.2, 0.0), 1.0).max, (1, 1));

        // 不放大
        let full = decode_scaled(&path, (400, 200)).unwrap();
        assert_eq!(dims(&full), (400, 200));
        // 等比缩小到限制框内
        assert_eq!(dims(&decode_scaled(&path, (100, 100)).unwrap()), (100, 50));
        // 小幅缩小走重采样，同样等比
        assert_eq!(dims(&decode_scaled(&path, (300, 200)).unwrap()), (300, 150));
        // RGBA → BGRA
        assert_eq!(&full.as_bytes(0).unwrap()[..8], &[0, 0, 255, 255, 0, 0, 255, 255]);
        assert_eq!(bitmap_bytes(&full), 400 * 200 * 4);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn decode_failures_carry_a_reason() {
        let dir = temp_dir("decode-fail");
        assert_eq!(decode_scaled(&dir.join("nope.png"), (10, 10)), Err("读取失败".to_string()));
        std::fs::write(dir.join("bad.png"), b"surely not a png").unwrap();
        assert_eq!(decode_scaled(&dir.join("bad.png"), (10, 10)), Err("无法解码".to_string()));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn store_evicts_least_recently_shown_and_spares_visible_ones() {
        let dir = temp_dir("store");
        let keys: Vec<ImageKey> = ["a", "b", "c", "d"]
            .iter()
            .map(|name| ImageKey::new(&dir.join(format!("{name}.png")), (400.0, 200.0), 1.0))
            .collect();
        let unit = 400 * 200 * 4;
        let mut store = ImageStore::new(2 * unit);
        let ready = || Ok(bitmap(400, 200));

        store.begin_frame();
        for key in &keys[..3] {
            assert!(matches!(store.get_or_request(key.clone()), ImageState::Pending));
        }
        // 同时最多解码两张
        assert_eq!(store.startable().len(), 2);
        assert!(store.startable().is_empty());
        assert_eq!(store.finish(&keys[0], ready()).len(), 0);
        assert_eq!(store.finish(&keys[1], ready()).len(), 0);
        assert_eq!(store.startable(), vec![keys[2].clone()]);
        // 超出上限，但三张都是本帧显示中的：不淘汰
        assert!(store.finish(&keys[2], ready()).is_empty());
        assert_eq!(store.bytes(), 3 * unit);

        // 下一帧显示 a、d，再下一帧显示 b、d：c 和 a 最久没显示，被淘汰
        store.begin_frame();
        assert!(matches!(store.get_or_request(keys[0].clone()), ImageState::Ready(_)));
        assert!(matches!(store.get_or_request(keys[3].clone()), ImageState::Pending));
        assert_eq!(store.startable(), vec![keys[3].clone()]);
        store.begin_frame();
        assert!(matches!(store.get_or_request(keys[1].clone()), ImageState::Ready(_)));
        assert!(matches!(store.get_or_request(keys[3].clone()), ImageState::Pending));
        assert_eq!(store.finish(&keys[3], ready()).len(), 2);
        assert_eq!(store.bytes(), 2 * unit);
        for shown in [&keys[1], &keys[3]] {
            assert!(matches!(store.get_or_request((*shown).clone()), ImageState::Ready(_)));
        }
        for gone in [&keys[2], &keys[0]] {
            assert!(matches!(store.get_or_request((*gone).clone()), ImageState::Pending));
        }

        // 换文档：全部清出，交给调用方回收；排队中的请求作废
        assert_eq!(store.clear().len(), 2);
        assert_eq!(store.bytes(), 0);
        assert!(store.startable().is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn store_reuses_other_sizes_of_the_same_file() {
        let dir = temp_dir("store-sizes");
        let big = ImageKey::new(&dir.join("a.png"), (400.0, 200.0), 1.0);
        let small = ImageKey::new(&dir.join("a.png"), (200.0, 100.0), 1.0);
        let mut store = ImageStore::new(IMAGE_CACHE_BUDGET);

        store.begin_frame();
        assert!(matches!(store.get_or_request(big.clone()), ImageState::Pending));
        assert_eq!(store.startable(), vec![big.clone()]);
        assert!(store.finish(&big, Ok(bitmap(400, 200))).is_empty());
        // 换了字号缩放：新尺寸还没解码时先显示现成的
        assert!(matches!(store.get_or_request(small.clone()), ImageState::Ready(_)));
        assert_eq!(store.startable(), vec![small.clone()]);
        store.finish(&small, Ok(bitmap(200, 100)));
        match store.get_or_request(small.clone()) {
            ImageState::Ready(image) => assert_eq!(dims(&image), (200, 100)),
            other => panic!("expected the new size, got {other:?}"),
        }

        // 解码失败：同一文件的其它尺寸也直接报失败，不再重复解码
        let bad = ImageKey::new(&dir.join("bad.png"), (400.0, 200.0), 1.0);
        assert!(matches!(store.get_or_request(bad.clone()), ImageState::Pending));
        assert_eq!(store.startable(), vec![bad.clone()]);
        assert!(store.finish(&bad, Err("无法解码".to_string())).is_empty());
        assert!(matches!(store.get_or_request(bad), ImageState::Failed(reason) if reason == "无法解码"));
        assert!(matches!(
            store.get_or_request(ImageKey::new(&dir.join("bad.png"), (100.0, 50.0), 1.0)),
            ImageState::Failed(_)
        ));
        assert!(store.startable().is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
