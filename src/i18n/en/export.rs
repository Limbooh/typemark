//! 导出库（HTML、PDF、Word、Typst 文档、图片读取与光栅化）的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    // mod.rs
    ("读取 {} 失败：{}", "Failed to read {}: {}"),
    ("{} 不是能识别的图片", "{} is not a recognized image"),
    ("{} 解码失败：{}", "Failed to decode {}: {}"),
    ("mermaid 图没有像素数据", "The Mermaid diagram has no pixel data"),
    ("mermaid 图尺寸与像素数不符", "The Mermaid diagram's dimensions do not match its pixel count"),
    ("SVG 解析失败：{}", "Failed to parse SVG: {}"),
    ("SVG 没有有效尺寸", "The SVG has no valid dimensions"),
    ("位图创建失败", "Failed to create bitmap"),
    ("位图尺寸与像素数不符", "Bitmap dimensions do not match the pixel count"),
    ("PNG 编码失败：{}", "Failed to encode PNG: {}"),
    // docx.rs
    ("Mermaid 图", "Mermaid diagram"),
    ("读不出图片：{}", "Cannot read image: {}"),
    ("找不到图片：{}", "Image not found: {}"),
    // pdf.rs
    ("排版失败", "Typesetting failed"),
    // tdoc.rs：`#{}` 是 Typst 的字符串表达式，译文里要保留
    ("图片：#{}", "Image: #{}"),
    ("找不到图片：#{}", "Image not found: #{}"),
    ("lite 构建不含 PDF 导出", "The lite build has no PDF export"),
    ("lite 构建不含 Word 导入导出", "The lite build has no Word import/export"),
];
