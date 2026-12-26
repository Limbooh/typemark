//! PDF 导出：Markdown 先转成 Typst 文档，再由 typst 排版、typst-pdf 写出。公式沿用屏幕上的排版；
//! 排版报错的公式自动换成 LaTeX 源码重试，其余的排版错误原样报给用户。

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use typst::diag::SourceDiagnostic;
use typst::syntax::{FileId, SpanKind, SpanNumber, SubRange};
use typst::foundations::Bytes;
use typst::syntax::DiagSpanKind;
use typst::World as _;
use typst::text::Font;
use typst_layout::PagedDocument;

use fontdb;
use super::{MathSite, Options, tdoc};
use crate::math::{DocWorld, MATH_FONT};
use crate::tr;

/// 正文字体的候选，按优先级：应用当前的字体排第一，然后是各平台常见的中文 / 西文字体。
const BODY_FAMILIES: &[&str] = &[
    "Noto Sans",
    "Noto Sans CJK SC",
    "Source Han Sans SC",
    "PingFang SC",
    "Microsoft YaHei",
    "微软雅黑",
    "Hiragino Sans GB",
    "SimHei",
    "Segoe UI",
    "Helvetica Neue",
    "Arial",
    "Ubuntu",
    "Cantarell",
    "Adwaita Sans",
];

/// 代码块的等宽字体候选。
const MONO_FAMILIES: &[&str] = &[
    "JetBrains Mono",
    "Fira Code",
    "Cascadia Code",
    "Cascadia Mono",
    "Consolas",
    "Menlo",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Source Code Pro",
    "Courier New",
];

/// 任务列表的勾号等符号要靠这些字体。
const SYMBOL_FAMILIES: &[&str] = &["DejaVu Sans", "Segoe UI Symbol", "Apple Symbols", "Noto Sans Symbols 2"];

/// 最多装进编译环境的字体数（一个中文字体文件就有十几 MB）。
const FONT_CAP: usize = 28;

pub(crate) fn render(source: &str, opts: &Options) -> Result<Vec<u8>, String> {
    let fonts = load_fonts(opts.body_font);
    let mut plain = HashSet::new();
    for _ in 0..5 {
        let document = tdoc::render(source, opts, &plain, &fonts.names);
        let mut world = DocWorld::new(&document.text, fonts.faces.clone());
        for (name, bytes) in &document.assets {
            world.add_asset(name, bytes.clone());
        }
        let compiled = typst::compile::<PagedDocument>(&world);
        let pages = match &compiled.output {
            Ok(pages) => pages,
            Err(diagnostics) => {
                let failed = failing_math(diagnostics, &world, &document.math);
                if failed.iter().any(|index| !plain.contains(index)) {
                    plain.extend(failed);
                    continue;
                }
                return Err(first_message(diagnostics));
            }
        };
        return typst_pdf::pdf(pages, &typst_pdf::PdfOptions::default()).map_err(|diagnostics| first_message(&diagnostics));
    }
    Err(tr!("排版失败").into())
}

fn first_message(diagnostics: &[SourceDiagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.to_string())
        .find(|message| !message.is_empty())
        .unwrap_or_else(|| tr!("排版失败").into())
}

/// 报错的是哪些公式：报错位置落在哪条公式的区间里。错误也可能出在公式内部（mitex 的宏展开里），
/// 这时报错位置指向 mitex 的文件，要沿调用链回溯到本文档里的那一步。
fn failing_math(diagnostics: &[SourceDiagnostic], world: &DocWorld, math: &[(Range<usize>, MathSite)]) -> HashSet<MathSite> {
    let main = world.main();
    let numbered = |id: FileId, num: SpanNumber, sub_range: Option<SubRange>| -> Option<Range<usize>> {
        (id == main).then(|| world.source(id).ok()).flatten()?.range(num, sub_range)
    };
    let mut failed = HashSet::new();
    for diagnostic in diagnostics {
        let mut ranges = Vec::new();
        match diagnostic.span.get() {
            DiagSpanKind::Range { id, range } if id == main => ranges.push(range),
            DiagSpanKind::Number { id, num, sub_range } => ranges.extend(numbered(id, num, sub_range)),
            _ => {}
        }
        for point in &diagnostic.trace {
            match point.span.get() {
                SpanKind::Range { id, range } if id == main => ranges.push(range),
                SpanKind::Number { id, num } => ranges.extend(numbered(id, num, None)),
                _ => {}
            }
        }
        if let Some((_, site)) = ranges.iter().find_map(|range| {
            math.iter().find(|(span, _)| span.start < range.end && range.start < span.end)
        }) {
            failed.insert(site.clone());
        }
    }
    failed
}

struct Fonts {
    faces: Vec<Font>,
    names: tdoc::Fonts,
}

/// 装进编译环境的字体：内嵌的数学字体，加上系统里的正文、等宽、符号字体（常规与粗体两个字重）。
fn load_fonts(preferred: &str) -> Fonts {
    let math = Font::new(Bytes::new(MATH_FONT.to_vec()), 0).expect("内嵌数学字体应当能解析");
    let math_family = math.info().family.clone();
    let priority = |family: &str| -> Option<(usize, usize)> {
        if !preferred.is_empty() && family.eq_ignore_ascii_case(preferred) {
            return Some((0, 0));
        }
        BODY_FAMILIES.iter().position(|name| name.eq_ignore_ascii_case(family)).map(|at| (0, at + 1))
            .or_else(|| MONO_FAMILIES.iter().position(|name| name.eq_ignore_ascii_case(family)).map(|at| (1, at)))
            .or_else(|| SYMBOL_FAMILIES.iter().position(|name| name.eq_ignore_ascii_case(family)).map(|at| (2, at)))
    };
    let mut wanted: Vec<(usize, usize, PathBuf, u32)> = Vec::new();
    for face in crate::math::system_fontdb().faces() {
        let Some((group, rank)) = face.families.iter().find_map(|(family, _)| priority(family)) else {
            continue;
        };
        if !matches!(face.weight.0, 400 | 700) || face.style == fontdb::Style::Oblique {
            continue;
        }
        if let fontdb::Source::File(path) = &face.source {
            wanted.push((group, rank, path.clone(), face.index));
        }
    }
    wanted.sort_by_key(|(group, rank, _, _)| (*group, *rank));
    wanted.dedup();
    let (mut faces, mut body, mut mono) = (vec![math], Vec::new(), Vec::new());
    let mut files: HashMap<PathBuf, Bytes> = HashMap::new();
    for (group, _, path, index) in wanted {
        if faces.len() >= FONT_CAP {
            break;
        }
        let bytes = match files.get(&path) {
            Some(bytes) => bytes.clone(),
            None => match std::fs::read(&path) {
                Ok(data) => {
                    let bytes = Bytes::new(data);
                    files.insert(path.clone(), bytes.clone());
                    bytes
                }
                Err(_) => continue,
            },
        };
        let Some(font) = Font::new(bytes, index) else { continue };
        let family = font.info().family.clone();
        let list = if group == 1 { &mut mono } else { &mut body };
        if !list.contains(&family) {
            list.push(family);
        }
        faces.push(font);
    }
    fill_font_fallbacks(&mut body, &mut mono, &math_family);
    Fonts { faces, names: tdoc::Fonts { body, mono } }
}

/// 正文、等宽两组字体族都不能是空的：一组也找不到时，正文用内嵌的数学字体顶上，等宽退回正文那组。
/// 排版引擎遇到空的回退列表直接报错，整份文档就导不出来。
fn fill_font_fallbacks(body: &mut Vec<String>, mono: &mut Vec<String>, math_family: &str) {
    if body.is_empty() {
        body.push(math_family.to_string());
    }
    if mono.is_empty() {
        mono.clone_from(body);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn tiny_png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(4, 3, image::Rgba([120, 40, 200, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn exports_a_pdf_with_chinese_math_lists_and_an_image() {
        let dir = std::env::temp_dir().join(format!("typemark-pdf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), tiny_png()).unwrap();
        let options = Options {
            base_dir: Some(dir.as_path()),
            attachments: &[],
            title: "测试 PDF",
            dark: false,
            out_dir: None,
            body_font: "Noto Sans",
        };
        let source = "# 标题\n\n中文段落，公式 $\\frac{a}{b}$ 与 $x^2 + y_1$，转义 \\{x\\}。\n\n![图](a.png)\n\n- [x] 列表\n- 项\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n\n> 引用[^1]\n\n[^1]: 脚注\n";
        let bytes = render(source, &options).unwrap();
        assert!(bytes.starts_with(b"%PDF-"), "{}", String::from_utf8_lossy(&bytes[..40]));
        assert!(bytes.len() > 2000);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_uncolored_code_block_with_a_long_line_exports() {
        let source = "```\nmarkdown 源文本 ──editor.rs──▶ EditorBuf（全文 + 光标/选区/撤销栈，纯数据，可单测），这一行比平常代码块里的行都长\n下一行\n```\n";
        let bytes = render(source, &options()).unwrap();
        assert!(bytes.starts_with(b"%PDF-"), "{}", String::from_utf8_lossy(&bytes[..40]));
    }

    #[test]
    fn font_fallback_lists_are_never_empty() {
        let (mut body, mut mono) = (Vec::new(), Vec::new());
        fill_font_fallbacks(&mut body, &mut mono, "math");
        assert_eq!((body, mono), (vec!["math".to_string()], vec!["math".to_string()]));
        // 系统里有正文字体、没有一款认得的等宽字体：代码块退回正文字体，而不是导出失败
        let (mut body, mut mono) = (vec!["Noto Sans".to_string()], Vec::new());
        fill_font_fallbacks(&mut body, &mut mono, "math");
        assert_eq!((body, mono), (vec!["Noto Sans".to_string()], vec!["Noto Sans".to_string()]));
        let (mut body, mut mono) = (vec!["Noto Sans".to_string()], vec!["DejaVu Sans Mono".to_string()]);
        fill_font_fallbacks(&mut body, &mut mono, "math");
        assert_eq!(body, ["Noto Sans"]);
        assert_eq!(mono, ["DejaVu Sans Mono"]);
    }

    #[test]
    fn headings_with_symbols_that_are_not_identifiers_export() {
        // 标题锚点会写成 typst 的标签 <…>，②③ 和标点都不是标识符字符，直接写进去排版会报错
        let source = "### 0.2.1 — 性能②：内存\n\n正文。\n\n### 0.2.1 — 性能③：内存\n\n[页内链接](#0-2-1-性能②-内存)\n";
        let bytes = render(source, &options()).unwrap();
        assert!(bytes.starts_with(b"%PDF-"), "{}", String::from_utf8_lossy(&bytes[..40]));
    }

    fn options() -> Options<'static> {
        Options { base_dir: None, attachments: &[], title: "t", dark: false, out_dir: None, body_font: "Noto Sans" }
    }

    #[test]
    fn a_math_typo_does_not_break_the_export() {
        render("公式 $\\unknowncmd{x}$ 与 $x^$ 和 $\\frac{1}{2}$。", &options()).unwrap();
        // 这两条花括号齐、mitex 也转得动，但排版时才报错（错误出在 mitex 内部）：退回源码重来一遍
        render("公式 $\\displaystyle$ 与 $\\textstyle$，再一条 $x^2$。", &options()).unwrap();
        // 花括号不齐的 `$…$` 根本不成公式；\left / \right 不齐的先判出来，直接显示源码
        render("公式 $\\left( x$，再一条 $\\frac{1}{2}$。", &options()).unwrap();
    }

    #[test]
    fn common_formulas_typeset() {
        for latex in [
            r"\frac{a}{b}", r"\sqrt[3]{x^2+1}", r"x^2 + y_1", r"a_{n+1}", r"\sum_{i=1}^{n} i^2", r"\int_0^1 f(x)\\,dx",
            r"\lim_{x \to 0} \frac{\sin x}{x}", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{cases} x \\ y \end{cases}", r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
            r"\text{面积} = \pi r^2", r"\mathbf{v} \cdot \mathbf{u}", r"\mathbb{R}^n", r"\mathcal{L}",
            r"\left( \frac{a}{b} \right]", r"\overbrace{a+b}^{c}", r"\hat{x} \vec{v} \overline{ab}",
            r"e^{i\pi} + 1 = 0", r"\nabla \cdot \vec{E} = \frac{\rho}{\varepsilon_0}", r"f'(x) \approx \frac{\Delta y}{\Delta x}",
        ] {
            render(&format!(r"行内 ${latex}$ 与 $$\displaystyle {latex}$$"), &options())
                .unwrap_or_else(|err| panic!("{latex}: {err}"));
        }
    }

    #[test]
    fn braces_in_typst_strings_are_escaped() {
        assert_eq!(crate::math::typst_string("{a}"), "\"\\{a\\}\"");
        render("公式 $\\{x\\}$", &Options {
            base_dir: None,
            attachments: &[],
            title: "t",
            dark: false,
            out_dir: None,
            body_font: "Noto Sans",
        })
        .unwrap();
    }

    #[test]
    fn missing_images_are_named_not_fatal() {
        let options = Options {
            base_dir: Some(Path::new("/nonexistent")),
            attachments: &[],
            title: "t",
            dark: false,
            out_dir: None,
            body_font: "Noto Sans",
        };
        render("![不存在](nope.png)", &options).unwrap();
    }
}

