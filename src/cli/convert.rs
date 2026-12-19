//! `typemark convert`：不开窗口的格式转换。Markdown 转成 PDF / HTML / Word，HTML / Word / PDF 转回 Markdown，
//! 用的就是"文件"菜单里导入、导出的那两套代码。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use crate::{config::Config, export, importers};

use super::{human_size, output_ready};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Html,
    Docx,
    Pdf,
}

impl Kind {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "md" | "markdown" | "mdown" | "mkd" => Some(Self::Markdown),
            "html" | "htm" | "xhtml" => Some(Self::Html),
            "docx" | "word" => Some(Self::Docx),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        Self::from_name(path.extension()?.to_str()?)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Html => "html",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::Html => "HTML",
            Self::Docx => "Word",
            Self::Pdf => "PDF",
        }
    }
}

/// 一次转换的要求。`input` 是 `"-"` 表示读标准输入，`output` 是 `"-"` 表示写标准输出（只出了文字格式的结果）。
pub struct Request<'a> {
    pub input: &'a Path,
    /// 不给就写在输入文件旁边，只换扩展名。
    pub output: Option<&'a Path>,
    pub to: Option<Kind>,
    /// 从标准输入读时的输入格式。
    pub from: Option<Kind>,
    pub dark: bool,
    pub force: bool,
    /// 找图片时额外查的目录（相对输入文件）。
    pub attachments: Vec<String>,
    /// 导入时图片的存放目录（相对输出文件）；不给用配置里的。
    pub attachments_dir: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Converted {
    pub input: String,
    pub output: String,
    pub format: &'static str,
    pub bytes: u64,
    pub warnings: Vec<String>,
    /// 文字格式的结果的开头一段，给不看文件的调用方（MCP）看。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

impl Converted {
    pub fn message(&self) -> String {
        format!("{} → {}：{}（{}）", self.input, self.format, self.output, human_size(self.bytes))
    }
}

/// 给人看的进度行。
pub fn run(request: &Request, config: &Config) -> Result<Converted, String> {
    convert(request, config, false)
}

/// 给程序看的转换（MCP）：结果放进 `preview`。`output` 为 `"-"` 时什么都不写——标准输出被协议占着，
/// 文字格式的全文放在 `preview` 里带回去。
pub fn run_inline(request: &Request, config: &Config) -> Result<Converted, String> {
    convert(request, config, true)
}

fn convert(request: &Request, config: &Config, inline: bool) -> Result<Converted, String> {
    let from_stdin = request.input == Path::new("-");
    let (bytes, base_dir, title) = if from_stdin {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).map_err(|err| format!("读标准输入失败：{err}"))?;
        (bytes, None, "stdin".to_string())
    } else {
        let path = request.input;
        let bytes = std::fs::read(path).map_err(|err| format!("读取 {} 失败：{err}", path.display()))?;
        let title = path.file_stem().and_then(|stem| stem.to_str()).ok_or_else(|| format!("文件名不是合法的 UTF-8：{}", path.display()))?;
        let base = path.parent().filter(|parent| !parent.as_os_str().is_empty()).map(Path::to_path_buf);
        (bytes, base, title.to_string())
    };
    // 标准输入看不出扩展名，按 Markdown 算（--from 另指）
    let from = match request.from {
        Some(kind) => Some(kind),
        None if from_stdin => Some(Kind::Markdown),
        None => Kind::from_path(request.input),
    }
    .ok_or_else(|| format!("认不出 {} 的格式：只支持 .md .html .docx .pdf", request.input.display()))?;
    // inline（MCP）模式下标准输出属于协议，再怎样都不往里写
    let to_stdout = !inline && request.output == Some(Path::new("-"));
    let text_back = inline && request.output == Some(Path::new("-"));
    let to = match request.to.or_else(|| request.output.filter(|_| !to_stdout && !text_back).and_then(|path| Kind::from_path(path))) {
        Some(to) => to,
        None if from == Kind::Markdown => return Err("Markdown 可以转成 pdf、html 或 docx，用 --to 指定要哪种".into()),
        None => Kind::Markdown,
    };
    if from == to {
        return Err(format!("输入已经是 {} 了", to.label()));
    }
    if from != Kind::Markdown && to != Kind::Markdown {
        return Err(format!("{} 只能转成 Markdown（先用它转成 Markdown，再转别的格式）", from.label()));
    }
    if (to_stdout || text_back) && matches!(to, Kind::Docx | Kind::Pdf) {
        return Err(format!("{} 是二进制文件，只能用 -o 写进文件", to.label()));
    }
    if from_stdin && request.output.is_none() {
        return Err("从标准输入读入时要给出 -o（文件，或者 - 表示标准输出）".into());
    }
    let output = match request.output {
        _ if to_stdout || text_back => PathBuf::from("-"),
        Some(path) => path.to_path_buf(),
        None => request.input.with_extension(to.name()),
    };
    if !to_stdout && !text_back {
        output_ready(&output, request.force)?;
    }
    let out_dir = (!to_stdout && !text_back).then(|| output.parent().filter(|parent| !parent.as_os_str().is_empty()).map(Path::to_path_buf)).flatten();
    let input = if from_stdin { "-".to_string() } else { request.input.display().to_string() };
    let (data, warnings) = match (from, to) {
        (Kind::Markdown, _) => {
            let source = String::from_utf8(bytes).map_err(|_| format!("{input} 不是 UTF-8 编码，先转成 UTF-8 再试"))?;
            let mut attachments = config.attachment_search_dirs();
            for dir in &request.attachments {
                if !attachments.contains(dir) {
                    attachments.push(dir.clone());
                }
            }
            let opts = export::Options {
                base_dir: base_dir.as_deref(),
                attachments: &attachments,
                title: &title,
                dark: request.dark,
                out_dir: out_dir.as_deref(),
                body_font: "",
            };
            let bytes = match to {
                Kind::Html => export::html(&source, &opts).into_bytes(),
                Kind::Pdf => export::pdf(&source, &opts)?,
                Kind::Docx => export::docx(&source, &opts)?,
                Kind::Markdown => unreachable!(),
            };
            (bytes, Vec::new())
        }
        (_, Kind::Markdown) => {
            let opts = importers::Options { base_dir: out_dir.as_deref(), attachments_dir: request.attachments_dir.as_deref().unwrap_or_else(|| config.attachments_dir()) };
            let document = match from {
                Kind::Html => importers::html(&bytes, &opts)?,
                Kind::Docx => importers::docx(&bytes, &opts)?,
                Kind::Pdf => importers::pdf(&bytes)?,
                Kind::Markdown => unreachable!(),
            };
            (document.markdown.into_bytes(), document.warnings)
        }
        _ => unreachable!(),
    };
    let size = data.len() as u64;
    let preview = (matches!(to, Kind::Markdown | Kind::Html)).then(|| {
        let text = String::from_utf8_lossy(&data);
        let end = if text_back { text.len() } else { char_boundary(&text, PREVIEW_CHARS) };
        let mut head = text[..end].to_string();
        if end < text.len() {
            head.push_str(&format!("\n\n…（只显示开头，全文在 {}）", output.display()));
        }
        head
    });
    if to_stdout {
        let mut stdout = std::io::stdout();
        stdout.write_all(&data).map_err(|err| format!("写标准输出失败：{err}"))?;
        stdout.flush().ok();
    } else if !text_back {
        write(&output, &data)?;
    }
    Ok(Converted {
        input,
        output: if to_stdout { "-".into() } else { output.display().to_string() },
        format: to.name(),
        bytes: size,
        warnings,
        preview: if inline { preview } else { None },
    })
}

/// `preview` 里最多放多少字。
const PREVIEW_CHARS: usize = 4000;

/// 第 `count` 个字之前的字节位置（不把一个字切成两半）。
fn char_boundary(text: &str, count: usize) -> usize {
    text.char_indices().nth(count).map_or(text.len(), |(at, _)| at)
}

/// 写出文件，上级目录不存在就建出来。
pub fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|err| format!("建不出目录 {}：{err}", parent.display()))?;
    }
    std::fs::write(path, data).map_err(|err| format!("写不进 {}：{err}", path.display()))
}
