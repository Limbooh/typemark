//! 导入：把 HTML、Word、PDF 转成 Markdown，在编辑器里接着写。只取内容和结构，版式不带过来。

#[cfg(feature = "office")]
mod docx;
mod html;
#[cfg(feature = "office")]
pub(crate) mod omml;
#[cfg(feature = "pdf-io")]
mod pdf;
mod webpage;
pub use webpage::refresh_target;

use std::path::Path;

use crate::tr;

/// 导入时要知道的环境：解出来的图片写进文档的附件目录。
pub struct Options<'a> {
    /// 文档所在目录；没有打开文档时是 None，图片就没地方放。
    pub base_dir: Option<&'a Path>,
    /// 附件目录，相对文档目录，也可以是绝对路径。
    pub attachments_dir: &'a str,
}

#[derive(Debug)]
pub struct Document {
    pub markdown: String,
    /// 导入时丢掉的、转不动的东西，给用户看。
    pub warnings: Vec<String>,
}

/// HTML → Markdown。
pub fn html(bytes: &[u8], opts: &Options) -> Result<Document, String> {
    html::import(bytes, opts)
}

/// Word → Markdown。公式转回 LaTeX，图片解出来存成附件。
/// lite 构建没有 Word/PDF 导入：桩返回给用户看的原因。
#[cfg(feature = "office")]
pub fn docx(bytes: &[u8], opts: &Options) -> Result<Document, String> {
    docx::import(bytes, opts)
}

#[cfg(not(feature = "office"))]
pub fn docx(_bytes: &[u8], _opts: &Options) -> Result<Document, String> {
    Err(tr!("lite 构建不含 Word 导入").to_string())
}

/// PDF → Markdown，只取得到文字：版式、图片、表格都带不过来。
#[cfg(feature = "pdf-io")]
pub fn pdf(bytes: &[u8]) -> Result<Document, String> {
    pdf::import(bytes)
}

#[cfg(not(feature = "pdf-io"))]
pub fn pdf(_bytes: &[u8]) -> Result<Document, String> {
    Err(tr!("lite 构建不含 PDF 导入").to_string())
}

/// 按网页自己的声明（BOM、`<meta charset>`）把字节解码成文本；没声明就按 UTF-8 读。
pub fn decode_html(bytes: &[u8]) -> String {
    html::decode(bytes)
}

/// 网页 → Markdown（`typemark url`）：`text` 是解码好的 UTF-8 网页原文，`base_url` 是页面的最终地址。
/// 只留正文，相对地址补全，标题等信息写进文档开头的属性区。
pub fn webpage(text: &str, base_url: &str, opts: &Options) -> Result<webpage::Page, String> {
    webpage::convert(text, base_url, opts)
}

/// 一份图片字节写进附件目录，返回在 Markdown 里引用它的路径；没地方放或者写不进去时返回 None。
fn store_image(opts: &Options, bytes: &[u8], extension: &str) -> Option<String> {
    let root = crate::attachments::attachments_root(opts.base_dir, opts.attachments_dir)?;
    let path = crate::attachments::write_image(&root, bytes, extension).ok()?;
    let name = path.file_name()?.to_str()?;
    Some(crate::attachments::link_path(opts.attachments_dir, name))
}

/// 读出来的东西是不是空的；空的导入不算成功。
fn finish(markdown: String, warnings: Vec<String>, what: &str) -> Result<Document, String> {
    if markdown.trim().is_empty() {
        return Err(tr!("这份 {}里没有可导入的文字", what));
    }
    Ok(Document { markdown, warnings })
}
