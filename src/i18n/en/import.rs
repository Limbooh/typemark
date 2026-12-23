//! 导入库（HTML、网页、Word、PDF → Markdown）的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    // mod.rs
    ("这份 {}里没有可导入的文字", "This {} has no text to import"),
    // html.rs
    ("HTML 转换失败：{}", "HTML conversion failed: {}"),
    (
        "有 {} 张内嵌图片没存成附件（没有打开文档、附件目录写不进去，或者格式认不出来），在 Markdown 里还是原来的一长串编码",
        "{} embedded images were not saved as attachments (no document open, the attachments folder is not writable, or an unrecognized format) and remain as long encoded strings in the Markdown",
    ),
    // webpage.rs
    ("页面地址不对：{}", "Invalid page URL: {}"),
    ("HTML 解析失败：{}", "Failed to parse HTML: {}"),
    // docx.rs
    ("不是有效的 Word 文档：{}", "Not a valid Word document: {}"),
    (
        "这个文件不是 Word 文档：里面没有正文（word/document.xml），可能是旧的 .doc 或者别的格式",
        "This file is not a Word document: it has no body (word/document.xml). It may be an old .doc or another format",
    ),
    ("Word 文档的正文不是规范的 XML：{}", "The Word document's body is not well-formed XML: {}"),
    ("Word 文档里没有正文", "The Word document has no body"),
    ("Word 文档的关系表", "The Word document's relationships table"),
    ("Word 文档的样式表", "The Word document's style table"),
    ("Word 文档的编号定义", "The Word document's numbering"),
    ("Word 文档的脚注的关系表", "The Word document's footnote relationship table"),
    ("Word 文档的脚注", "The Word document's footnote data"),
    ("{}不是规范的 XML：{}", "{} is not well-formed XML: {}"),
    ("Word 文档", "Word document"),
    (
        "有 {} 张图片没地方存放（没有打开文档，或者附件目录写不进去），正文里就没有这些图片",
        "{} images could not be stored (no document open, or the attachments folder is not writable) and are missing from the body",
    ),
    (
        "有 {} 张图片没带过来：链接的外部图片，或者 EMF/WMF、TIFF 这类显示不了的格式",
        "{} images were not imported: linked external images, or formats that cannot be displayed such as EMF/WMF and TIFF",
    ),
    // pdf.rs
    ("PDF 读取失败：{}", "Failed to read PDF: {}"),
    ("PDF 导入只能取到文字：版式、图片、表格都没有带过来", "PDF import extracts text only: layout, images and tables are not imported"),
    ("lite 构建不含 Word 导入", "The lite build has no Word import"),
    ("lite 构建不含 PDF 导入", "The lite build has no PDF import"),
];
