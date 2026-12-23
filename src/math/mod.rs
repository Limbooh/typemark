//! 数学公式排版：typst 引擎 + mitex（LaTeX → Typst 的语法转换）在本地排版，结果拆成字形与线条，
//! 交给 gpui 的文字引擎逐个绘制——不生成 SVG，也不走位图。排版在后台线程做，按 LaTeX 源码缓存；
//! 坐标与字号都按"基准字号的倍数"存，缩放不需要重排。

mod linear;
mod world;

pub(crate) use world::DocWorld;

use std::sync::Arc;

use typst::layout::{Frame, FrameItem, Point, Transform};
use typst::visualize::{CurveItem, Geometry, Shape};
use typst_layout::PagedDocument;

use crate::tr;
use fontdb;

/// 系统字体库(只加载一次,后续复用):公式里的中文回退、mermaid 文字标签(resvg)共用同一实例。
/// 第一次调用要扫一遍系统字体(几百毫秒),只能放在后台线程。
pub(crate) fn system_fontdb() -> fontdb::Database {
    static DB: std::sync::OnceLock<fontdb::Database> = std::sync::OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
    .clone()
}

pub use linear::linear;
pub use world::MATH_FONT;

/// LaTeX 公式（不带 `$`）→ MathML，导出 HTML 和复制到 Word 用。转换器不认识的写法返回 `None`，调用方退回源码。
pub fn mathml(latex: &str, display: bool) -> Option<String> {
    linear::mathml(latex, display)
}

/// LaTeX → Typst 的数学源码，PDF 导出把它写进整篇文档里排版。命令名已按 typst 当前版本的符号名替换。
pub(crate) fn typst_math(latex: &str) -> Result<String, MathError> {
    convert(&with_current_symbols(&expand_macros(latex)))
}

/// 展开公式里的宏定义：`\newcommand{\x}{…}`、`\renewcommand*{\x}{…}`、`\providecommand`、`\def\x{…}`，
/// 可带 `[n]`（或 `\def` 的 `#1…#n`）参数个数，宏体里的 `#1`–`#9` 换成调用点的实参；
/// 定义本身从源码里移除。宏引用宏时逐轮展开，最多 8 轮兜底自引用。没有定义的公式原样返回。
pub(crate) fn expand_macros(latex: &str) -> std::borrow::Cow<'_, str> {
    const ROUNDS: usize = 8;
    let wanted = ["\\newcommand", "\\renewcommand", "\\providecommand", "\\def"];
    if !wanted.iter().any(|key| latex.contains(key)) {
        return std::borrow::Cow::Borrowed(latex);
    }
    let mut macros: Vec<Macro> = Vec::new();
    let mut current = latex.to_string();
    let mut rounds = 0usize;
    while rounds < ROUNDS {
        rounds += 1;
        let (found, rest) = collect_macros(&current);
        if !found.is_empty() {
            macros.extend(found);
            let next = apply_macros(&rest, &macros);
            if next == current {
                break;
            }
            current = next;
        } else if !macros.is_empty() {
            let next = apply_macros(&current, &macros);
            if next == current {
                break;
            }
            current = next;
        } else {
            break;
        }
    }
    if current == *latex {
        std::borrow::Cow::Borrowed(latex)
    } else {
        std::borrow::Cow::Owned(current)
    }
}

/// 一个宏：名字（不带反斜杠）、参数个数、宏体。
type Macro = (String, usize, String);

/// 扫一遍源码，摘出全部宏定义，返回（定义列表，去掉定义之后的源码）。
/// 不完整的定义（缺宏名或缺宏体）原样保留，不再往下扫（防误吃后面的内容）。
fn collect_macros(latex: &str) -> (Vec<Macro>, String) {
    let mut macros: Vec<Macro> = Vec::new();
    let mut kept = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(at) = rest.find('\\') {
        kept.push_str(&rest[..at]);
        rest = &rest[at..];
        let (name, after) = command_name(&rest[1..]);
        let is_def = name == "def";
        if !is_def && name != "newcommand" && name != "renewcommand" && name != "providecommand" {
            kept.push('\\');
            kept.push_str(name);
            rest = after;
            continue;
        }
        let mut cursor = after;
        if !is_def {
            cursor = cursor.strip_prefix('*').unwrap_or(cursor);
        }
        // 宏名：`{\x}` 或直接 `\x`
        let macro_name = if let Some(stripped) = cursor.trim_start().strip_prefix('{') {
            let (inner, after_name) = command_name(stripped.strip_prefix('\\').unwrap_or(stripped));
            let Some(close) = after_name.find('}') else { break };
            cursor = &after_name[close + 1..];
            inner.to_string()
        } else if let Some(stripped) = cursor.strip_prefix('\\') {
            let (inner, after_name) = command_name(stripped);
            if inner.is_empty() {
                break;
            }
            cursor = after_name;
            inner.to_string()
        } else {
            break;
        };
        // `\newcommand{\x}[2]` 的参数个数
        let mut arity = 0usize;
        let trimmed = cursor.trim_start();
        if let Some(stripped) = trimmed.strip_prefix('[') {
            if let Some(close) = stripped.find(']') {
                if let Ok(n) = stripped[..close].trim().parse::<usize>() {
                    arity = n.min(9);
                    cursor = &stripped[close + 1..];
                }
            }
        }
        if is_def {
            // `\def\x#1#2{…}`：连着的 `#n`，最后一个 n 就是参数个数
            let mut digits = cursor.trim_start();
            while let Some(n) = digits.strip_prefix('#').and_then(|t| t.chars().next().and_then(|c| c.to_digit(10))) {
                arity = n as usize;
                digits = &digits[1 + 1..];
            }
            cursor = digits;
        }
        let Some((body, after_body)) = balanced_group(cursor) else { break };
        macros.push((macro_name, arity, body.to_string()));
        rest = after_body;
    }
    kept.push_str(rest);
    (macros, kept)
}

/// `\` 后面的命令名（字母串；单个非字母字符自成一条命令）与剩余部分。
fn command_name(rest: &str) -> (&str, &str) {
    let letters = rest.chars().take_while(|c| c.is_alphabetic()).count();
    if letters > 0 {
        rest.split_at(letters)
    } else {
        let len = rest.chars().next().map_or(0, char::len_utf8);
        rest.split_at(len)
    }
}

/// 平衡的花括号组：`{…}` 里面的内容与组之后的剩余部分。
fn balanced_group(rest: &str) -> Option<(&str, &str)> {
    let inner = rest.trim_start().strip_prefix('{')?;
    let mut depth = 1usize;
    for (at, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&inner[..at], &inner[at + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// 把源码里的宏调用换成宏体（`#1`–`#9` 换成实参）。名字最长的宏先匹配：`\m` 不会吞掉 `\mat`。
fn apply_macros(latex: &str, macros: &[Macro]) -> String {
    let mut ordered: Vec<&Macro> = macros.iter().collect();
    ordered.sort_by_key(|(name, _, _)| std::cmp::Reverse(name.len()));
    let mut out = String::with_capacity(latex.len());
    let mut rest = latex;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (name, after) = command_name(&rest[1..]);
        let Some((_, arity, body)) = ordered.iter().find(|(known, _, _)| *known == name) else {
            out.push('\\');
            out.push_str(name);
            rest = after;
            continue;
        };
        let mut cursor = after;
        let mut args: Vec<&str> = Vec::with_capacity(*arity);
        let mut complete = true;
        for _ in 0..*arity {
            match balanced_group(cursor) {
                Some((arg, after_arg)) => {
                    args.push(arg);
                    cursor = after_arg;
                }
                None => {
                    complete = false;
                    break;
                }
            }
        }
        if !complete {
            out.push('\\');
            out.push_str(name);
            rest = after;
            continue;
        }
        let mut body_rest = body.as_str();
        while let Some(at) = body_rest.find('#') {
            out.push_str(&body_rest[..at]);
            let after_hash = &body_rest[at + 1..];
            match after_hash.chars().next().and_then(|c| c.to_digit(10)) {
                Some(n) if n >= 1 && (n as usize) <= args.len() => {
                    out.push_str(args[n as usize - 1]);
                    body_rest = &after_hash[1..];
                }
                _ => {
                    out.push('#');
                    body_rest = after_hash;
                }
            }
        }
        out.push_str(body_rest);
        rest = cursor;
    }
    out.push_str(rest);
    out
}

/// 内嵌数学字体在 typst 里的族名。gpui 登记的族名不一样，要用 `gpui_family` 查。
pub const MATH_FAMILY: &str = "New Computer Modern Math";

/// 排版时的基准字号（typst 的 pt）。`Formula` 里的长度都是它的倍数。
const BASE_PT: f64 = 11.0;

/// 一条公式排版后的样子：长度都是基准字号的倍数，原点在公式的左基线点，y 向下为正。
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    pub width: f32,
    /// 基线以上的高度、基线以下的深度（按字形实际的轮廓算，不是行框）。
    pub ascent: f32,
    pub descent: f32,
    /// 用到的字体的族名（typst 看到的）：第 0 个总是内嵌数学字体，其余是兜底的系统字体。
    pub fonts: Vec<String>,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    /// 一个字形：`font` 是 `Formula::fonts` 的下标；基线原点、字号都是基准字号的倍数；
    /// `text` 是它对应的字符（字体对不上时按字符绘制）。
    Glyph {
        font: usize,
        id: u16,
        x: f32,
        y: f32,
        size: f32,
        text: char,
    },
    /// 填充的矩形（分数线、根号线）。
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
    /// 一条带线宽的线段（删除线、斜线等）。
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        thickness: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum MathError {
    /// LaTeX 里有 mitex 不认识的命令。
    Unsupported(String),
    /// typst 排版报错。
    Typeset(String),
}

impl std::fmt::Display for MathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MathError::Unsupported(message) | MathError::Typeset(message) => f.write_str(message),
        }
    }
}

/// 行高 1.6em 的文字行里，基线上下各容得下的高度（基准字号的倍数）：再高、再深就压到邻行的笔画上。
const INLINE_ASC_ROOM: f32 = 1.15;
const INLINE_DESC_ROOM: f32 = 0.6;
/// 行内公式缩小到这个比例以下就不如直接显示源码。
const INLINE_MIN_SCALE: f32 = 0.7;

/// 行内公式的显示比例：放得进一行是 1；放不进（`\dfrac`、带上下限的大积分号）就缩小到刚好放下；
/// 要缩得很厉害才放得下（行内矩阵、`\underbrace`）返回 None，调用方按源码显示。
pub fn inline_scale(formula: &Formula) -> Option<f32> {
    let need = (INLINE_ASC_ROOM / formula.ascent.max(1e-3))
        .min(INLINE_DESC_ROOM / formula.descent.max(1e-3))
        .min(1.0);
    (need >= INLINE_MIN_SCALE).then(|| (need * 100.0).floor() / 100.0)
}

/// 一条行内公式在文字行里的位置：占位文字在显示文本里的字节区间、排好的公式、显示比例，
/// 外加复制时用的线性文本。
#[derive(Clone)]
pub struct MathSlot {
    pub range: std::ops::Range<usize>,
    pub formula: Arc<Formula>,
    pub scale: f32,
    pub linear: String,
    /// 公式（带定界符）在全文源码里的字节区间：右键"复制 LaTeX"用。
    pub src: Option<std::ops::Range<usize>>,
}

/// 块级公式比可用宽度还宽时等比缩小到放得下：返回显示比例，放得下时是 1。
pub fn display_scale(width_em: f32, font_px: f32, available_px: f32) -> f32 {
    let width = width_em * font_px;
    if width > available_px && width > 0.0 && available_px > 0.0 {
        available_px / width
    } else {
        1.0
    }
}

/// 用数学字体里的空格格子拼出一段宽度不小于 `width_em`（基准字号的倍数）的占位文字，
/// 行内公式靠它在文字行里占住位置。这些空格都不是断行点；最细的一档是发丝格（0.1em），
/// 所以占位最多比公式宽出不到一格。
pub fn placeholder(width_em: f32) -> String {
    const FIGURE: char = '\u{2007}'; // 0.5em
    const THIN: char = '\u{2009}'; // 0.2em，后面可以断行
    const HAIR: char = '\u{200A}'; // 0.1em，后面可以断行
    const JOINER: char = '\u{2060}'; // 零宽，两侧都不许断行
    let tenths = ((width_em * 10.0).ceil() as u32).max(1);
    let mut out = String::new();
    for _ in 0..tenths / 5 {
        out.push(FIGURE);
    }
    // 余下的按 0.2 / 0.1 拼：奇数份先放一个发丝格，再按薄格补齐
    let mut rest = tenths % 5;
    if rest % 2 == 1 {
        out.push(HAIR);
        out.push(JOINER);
        rest -= 1;
    }
    for _ in 0..rest / 2 {
        out.push(THIN);
        out.push(JOINER);
    }
    out.push(JOINER);
    out
}

/// mitex 0.2.4 是照 typst 0.13 的符号名写的，这些命令转换出来的名字在 typst 0.15 里已经改掉
/// （`diff` 改成 `partial`，带点的 `plus.circle` 改成 `plus.o`……）。名字编译在 mitex 里改不到，
/// 所以排版前把命令换成符号本身。
const RENAMED_SYMBOLS: &[(&str, char)] = &[
    ("partial", '\u{2202}'),
    ("oplus", '\u{2295}'),
    ("ominus", '\u{2296}'),
    ("otimes", '\u{2297}'),
    ("odot", '\u{2299}'),
    ("bigodot", '\u{2A00}'),
    ("bigdot", '\u{2A00}'),
    ("bigoplus", '\u{2A01}'),
    ("bigplus", '\u{2A01}'),
    ("bigotimes", '\u{2A02}'),
    ("bigtimes", '\u{2A02}'),
    ("cap", '\u{2229}'),
    ("bigcap", '\u{22C2}'),
    ("Cap", '\u{22D2}'),
    ("doublecap", '\u{22D2}'),
    ("sqcap", '\u{2293}'),
    ("langle", '\u{27E8}'),
    ("lang", '\u{27E8}'),
    ("rangle", '\u{27E9}'),
    ("rang", '\u{27E9}'),
    ("llbracket", '\u{27E6}'),
    ("rrbracket", '\u{27E7}'),
    ("circledast", '\u{229B}'),
    ("circledcirc", '\u{229A}'),
    ("circleddash", '\u{229D}'),
    ("dashleftarrow", '\u{21E0}'),
    ("dashrightarrow", '\u{21E2}'),
    ("hbar", '\u{210F}'),
    ("hslash", '\u{210F}'),
    ("mho", '\u{2127}'),
];

/// 把上表里的命令换成对应的符号。只认反斜杠开头的完整命令名，`\cap` 不会匹配 `\capfoo`。
fn with_current_symbols(latex: &str) -> std::borrow::Cow<'_, str> {
    if !latex.contains('\\') {
        return std::borrow::Cow::Borrowed(latex);
    }
    let mut out = String::with_capacity(latex.len() + 8);
    let mut chars = latex.chars().peekable();
    let mut changed = false;
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        // `\\` 是换行，不是命令的开头
        if chars.peek() == Some(&'\\') {
            chars.next();
            out.push_str("\\\\");
            continue;
        }
        let mut name = String::new();
        while let Some(letter @ ('a'..='z' | 'A'..='Z')) = chars.peek().copied() {
            name.push(letter);
            chars.next();
        }
        match RENAMED_SYMBOLS.iter().find(|(command, _)| *command == name) {
            Some((_, symbol)) => {
                out.push(*symbol);
                changed = true;
            }
            None => {
                out.push('\\');
                out.push_str(&name);
            }
        }
    }
    if changed {
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(latex)
    }
}

/// mitex 遇到少数写法会直接 panic（比如不带参数的 `\label`），这里转成错误。
fn convert(latex: &str) -> Result<String, MathError> {
    std::panic::catch_unwind(|| mitex::convert_math(latex, None).map_err(MathError::Unsupported))
        .unwrap_or_else(|panic| {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or(tr!("未知原因"));
            Err(MathError::Unsupported(tr!("排版引擎不接受这段写法：{}", message)))
        })
}

/// 把一条 LaTeX 公式排成字形与线条。`display`：块级公式（求和号的上下限排在正上下方）。
/// `body_family`：应用正文字体的族名，公式里有数学字体没有的字符（中文）时拿它兜底。
pub fn typeset(
    latex: &str,
    display: bool,
    body_family: Option<&str>,
) -> Result<Formula, MathError> {
    let code = convert(&with_current_symbols(&expand_macros(latex)))?;
    // 公式里有数学字体不认的字符（中文等）时，带上能画出它们的系统字体
    let missing = world::missing_chars(latex);
    let assets = match body_family.filter(|_| !missing.is_empty()) {
        Some(family) => world::Assets::with_fallback(family, &missing),
        None => world::Assets::base().clone(),
    };
    let world = world::MathWorld::new(
        assets.clone(),
        &document(&code, display, &assets.fallback_families()),
    );
    let doc = typst::compile::<PagedDocument>(&world)
        .output
        .map_err(|diagnostics| {
            MathError::Typeset(
                diagnostics
                    .iter()
                    .map(|diag| diag.message.to_string())
                    .collect::<Vec<_>>()
                    .join(tr!("；")),
            )
        })?;
    Ok(Formula::extract(&doc.pages()[0].frame))
}

/// 排在最前面的基线标记的字号（typst 的 pt）：小到看不见，提取时按它的纵坐标定基线，然后丢掉。
const MARK_PT: f64 = 0.1;

/// 主文档：零边距、块间不留空，公式按 mitex 的作用域求值。行距保留 typst 默认（0.65em）：
/// 多行公式（aligned 等）的行与行之间取的正是 par leading，设成 0 会把行挤在一起。
/// 一律用行内公式：块级公式的 frame 可能被 typst 摊平进页面、基线信息丢失；块级样式改由
/// `display()` 在公式内部强制。开头的 `#text` 是基线标记。
fn document(code: &str, display: bool, fallback_families: &[String]) -> String {
    let font = format!(
        "({})",
        std::iter::once(MATH_FAMILY.to_string())
            .chain(fallback_families.iter().cloned())
            .map(|family| typst_string(&family))
            .collect::<Vec<_>>()
            .join(", ")
    );
    // 标记后面紧跟的内容不能被当成 `text` 的又一个参数，所以标记整体加括号
    let marker = format!("#(text(size: {MARK_PT}pt)[x])");
    let body = if display {
        format!("{marker}#math.display([$ {code} $], cramped: false)")
    } else {
        format!("{marker}{code}")
    };
    format!(
        "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
         #set text(size: {BASE_PT}pt, font: {font})\n\
         #set par(spacing: 0pt)\n\
         #set block(above: 0pt, below: 0pt)\n\
         #import \"/mitex/mod.typ\": mitex-scope\n\
         #math.equation(block: false, eval({}, mode: \"math\", scope: mitex-scope))\n",
        typst_string(&body)
    )
}

/// 写成 Typst 的字符串字面量。花括号在字符串里会开启插值，也要转义。
pub(crate) fn typst_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Formula {
    /// 从排版结果的页面里取出字形与线条。
    fn extract(frame: &Frame) -> Formula {
        let mut out = Vec::new();
        let mut bounds = Bounds::default();
        let mut fonts = vec![MATH_FAMILY.to_string()];
        // 基线取基线标记所在的高度；标记不在时（typst 没输出它）退回找带基线的第一层 Group
        let baseline = marker(frame, Transform::identity())
            .or_else(|| {
                frame.items().find_map(|(pos, item)| match item {
                    FrameItem::Group(group) if group.frame.has_baseline() => {
                        Some(em(pos.y + group.frame.baseline()))
                    }
                    _ => None,
                })
            })
            .unwrap_or_else(|| em(frame.height()));
        walk(
            frame,
            Transform::identity(),
            typst::layout::Abs::pt((baseline * BASE_PT as f32) as f64),
            &mut out,
            &mut bounds,
            &mut fonts,
        );
        for item in &mut out {
            *item = match *item {
                Item::Glyph {
                    font,
                    id,
                    x,
                    y,
                    size,
                    text,
                } => Item::Glyph {
                    font,
                    id,
                    x: x - bounds.left,
                    y,
                    size,
                    text,
                },
                Item::Rect {
                    x,
                    y,
                    width,
                    height,
                } => Item::Rect {
                    x: x - bounds.left,
                    y,
                    width,
                    height,
                },
                Item::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    thickness,
                } => Item::Line {
                    x1: x1 - bounds.left,
                    y1,
                    x2: x2 - bounds.left,
                    y2,
                    thickness,
                },
            };
        }
        Formula {
            width: bounds.right - bounds.left,
            ascent: -bounds.top.min(0.0),
            descent: bounds.bottom.max(0.0),
            fonts,
            items: out,
        }
    }
}

/// 基线标记的纵坐标（相对页面顶边，基准字号的倍数）。
fn marker(frame: &Frame, transform: Transform) -> Option<f32> {
    frame.items().find_map(|(pos, item)| {
        let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Text(text) if is_marker(text) => Some(em(Point::zero().transform(local).y)),
            FrameItem::Group(group) => marker(&group.frame, local.pre_concat(group.transform)),
            _ => None,
        }
    })
}

fn is_marker(text: &typst::text::TextItem) -> bool {
    text.size < typst::layout::Abs::pt(0.5)
}

/// 公式的轮廓范围（相对左基线点，y 向下为正）。
#[derive(Default)]
struct Bounds {
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    seen: bool,
}

impl Bounds {
    fn add(&mut self, left: f32, top: f32, right: f32, bottom: f32) {
        if self.seen {
            self.left = self.left.min(left);
            self.right = self.right.max(right);
            self.top = self.top.min(top);
            self.bottom = self.bottom.max(bottom);
        } else {
            self.seen = true;
            (self.left, self.right, self.top, self.bottom) = (left, right, top, bottom);
        }
    }
}

fn em(abs: typst::layout::Abs) -> f32 {
    (abs.to_pt() / BASE_PT) as f32
}

#[allow(clippy::too_many_arguments)]
fn walk(
    frame: &Frame,
    transform: Transform,
    baseline: typst::layout::Abs,
    out: &mut Vec<Item>,
    bounds: &mut Bounds,
    fonts: &mut Vec<String>,
) {
    for (pos, item) in frame.items() {
        let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
        match item {
            FrameItem::Group(group) => {
                walk(
                    &group.frame,
                    local.pre_concat(group.transform),
                    baseline,
                    out,
                    bounds,
                    fonts,
                );
            }
            FrameItem::Text(text) if is_marker(text) => {}
            FrameItem::Text(text) => {
                let size = text.size;
                let font = text.font.font();
                let scale = local.sx.get() as f32;
                let family = font.info().family.as_str();
                let font_ix = match fonts.iter().position(|known| known == family) {
                    Some(ix) => ix,
                    None => {
                        fonts.push(family.to_string());
                        fonts.len() - 1
                    }
                };
                let to_em =
                    |units: f64| (units / text.font.units_per_em() * size.to_pt() / BASE_PT) as f32;
                let mut pen = typst::layout::Abs::zero();
                for glyph in &text.glyphs {
                    let origin =
                        Point::new(pen + glyph.x_offset.at(size), -glyph.y_offset.at(size))
                            .transform(local);
                    // 轮廓的上下按字体里的实际边界，左右按步进
                    let (top, bottom) = match text
                        .font
                        .ttf()
                        .glyph_bounding_box(ttf_parser::GlyphId(glyph.id))
                    {
                        Some(rect) => {
                            (to_em(f64::from(-rect.y_max)), to_em(f64::from(-rect.y_min)))
                        }
                        None => (0.0, 0.0),
                    };
                    let (x, y) = (em(origin.x), em(origin.y - baseline));
                    let advance = em(glyph.x_advance.at(size)) * scale;
                    bounds.add(x, y + top, x + advance, y + bottom);
                    out.push(Item::Glyph {
                        font: font_ix,
                        id: glyph.id,
                        x,
                        y,
                        size: em(size) * scale,
                        text: text.text[glyph.range()].chars().next().unwrap_or(' '),
                    });
                    pen += glyph.x_advance.at(size);
                }
            }
            FrameItem::Shape(shape, _) => push_shape(shape, local, baseline, out, bounds),
            FrameItem::Image(..) | FrameItem::Link(..) | FrameItem::Tag(..) => {}
        }
    }
}

fn push_shape(
    shape: &Shape,
    transform: Transform,
    baseline: typst::layout::Abs,
    out: &mut Vec<Item>,
    bounds: &mut Bounds,
) {
    let stroke = shape.stroke.as_ref().map(|stroke| em(stroke.thickness));
    let thickness = stroke.unwrap_or(0.0);
    let point = |p: Point| {
        let q = p.transform(transform);
        (em(q.x), em(q.y - baseline))
    };
    let rect =
        |x: f32, y: f32, width: f32, height: f32, out: &mut Vec<Item>, bounds: &mut Bounds| {
            out.push(Item::Rect {
                x,
                y,
                width,
                height,
            });
            bounds.add(x, y, x + width, y + height);
        };
    match &shape.geometry {
        // 线段从图形自己的原点画到给定的点
        Geometry::Line(end) => line(point(Point::zero()), point(*end), thickness, out, bounds),
        Geometry::Rect(size) => {
            // 原点在左上角;有描边的矩形连描边一起算进去
            let half = stroke.map_or(0.0, |_| thickness / 2.0);
            let (x, y) = point(Point::zero());
            rect(
                x - half,
                y - half,
                em(size.x) + 2.0 * half,
                em(size.y) + 2.0 * half,
                out,
                bounds,
            );
        }
        Geometry::Curve(curve) => match stroke {
            // 有描边的曲线:按折线近似
            Some(_) => {
                let mut current: Option<(f32, f32)> = None;
                for item in curve.0.iter() {
                    match item {
                        CurveItem::Move(p) => current = Some(point(*p)),
                        CurveItem::Line(p) => {
                            let end = point(*p);
                            if let Some(start) = current {
                                line(start, end, thickness, out, bounds);
                            }
                            current = Some(end);
                        }
                        CurveItem::Cubic(c1, c2, end) => {
                            let (b, c1, c2) = (point(*end), point(*c1), point(*c2));
                            if let Some(a) = current {
                                for pair in [(a, c1), (c1, c2), (c2, b)] {
                                    line(pair.0, pair.1, thickness, out, bounds);
                                }
                            }
                            current = Some(b);
                        }
                        CurveItem::Close => current = None,
                    }
                }
            }
            // 只有填充的闭合图形:按外接矩形填
            None if shape.fill.is_some() => {
                let bbox = curve.bbox(None);
                let (x, y) = point(bbox.min);
                let size = bbox.size();
                rect(x, y, em(size.x), em(size.y), out, bounds);
            }
            None => {}
        },
    }
}

/// 把一条线段记下来；水平的画成矩形。
fn line(a: (f32, f32), b: (f32, f32), thickness: f32, out: &mut Vec<Item>, bounds: &mut Bounds) {
    let ((x1, y1), (x2, y2)) = (a, b);
    let half = thickness / 2.0;
    if (y1 - y2).abs() < 1e-3 {
        let (x, w) = (x1.min(x2), (x2 - x1).abs());
        out.push(Item::Rect {
            x,
            y: y1 - half,
            width: w,
            height: thickness,
        });
        bounds.add(x, y1 - half, x + w, y1 + half);
    } else {
        out.push(Item::Line {
            x1,
            y1,
            x2,
            y2,
            thickness,
        });
        bounds.add(
            x1.min(x2) - half,
            y1.min(y2) - half,
            x1.max(x2) + half,
            y1.max(y2) + half,
        );
    }
}

/// 公式的缓存键：LaTeX 源码 + 是否块级。
pub fn key(latex: &str, display: bool) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in std::iter::once(u8::from(display)).chain(latex.bytes()) {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// 一条公式的排版状态（按 `key` 缓存于视图，渲染层共享）。
#[derive(Clone, Debug)]
pub enum MathState {
    /// 已经请求后台排版,结果还没回来。
    Queued,
    /// 已经排好。
    Ready(Arc<Formula>),
    /// 排不出来：不认识的命令、语法错误。
    Failed(String),
}

/// 一次排版请求（渲染层见到还没有状态的公式时排进队列，视图派发到后台线程）。
#[derive(Clone, Debug)]
pub struct MathRequest {
    pub key: u64,
    pub latex: Arc<str>,
    pub display: bool,
}

/// gpui 里绘制公式要用的字体：数学字体的 FontId，以及公式里的中文等字符用的正文字体。
#[derive(Clone)]
pub struct MathFont {
    id: gpui::FontId,
    body: gpui::Font,
    /// gpui 里这一族的名字：行内公式的占位空格也用它排。
    family: gpui::SharedString,
}

impl MathFont {
    /// 数学字体已经登记进 gpui 之后，找到它并解析成 FontId。
    pub fn resolve(cx: &gpui::App, body: gpui::Font) -> Option<Self> {
        let family = gpui_family(cx)?;
        let id = gpui_font_for_family(&cx.text_system(), &family)?;
        Some(Self {
            id,
            body,
            family: family.into(),
        })
    }

    pub fn family(&self) -> gpui::SharedString {
        self.family.clone()
    }

    /// 测试平台的文本系统里没有真字体：按族名解析出一个 FontId 就行，族名随便给。
    #[doc(hidden)]
    pub fn fake(cx: &gpui::App, family: &'static str) -> Self {
        let family: gpui::SharedString = family.into();
        let id = cx.text_system().resolve_font(&gpui::Font {
            family: family.clone(),
            ..gpui::font("")
        });
        Self {
            id,
            body: gpui::font("TypemarkTestMath"),
            family,
        }
    }
}

/// 在 `origin`（公式的左基线点）把公式画出来。`font_px` 是基准字号：公式里的长度都是它的倍数。
pub fn paint(
    formula: &Formula,
    origin: gpui::Point<gpui::Pixels>,
    font_px: f32,
    color: gpui::Hsla,
    font: &MathFont,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    paint_part(
        formula,
        origin,
        font_px,
        color,
        font,
        f32::NEG_INFINITY..f32::INFINITY,
        window,
        cx,
    );
}

/// 同 `paint`，只画左边缘落在 `visible`（基准字号的倍数）里的字形和线条。
/// 一条公式被折成两段画在两行上时，两段各画各的，字形不会被拦腰截断。
#[allow(clippy::too_many_arguments)]
pub fn paint_part(
    formula: &Formula,
    origin: gpui::Point<gpui::Pixels>,
    font_px: f32,
    color: gpui::Hsla,
    font: &MathFont,
    visible: std::ops::Range<f32>,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    use gpui::{Bounds, GlyphId, PathBuilder, point, px, size};

    // 数学字体按登记好的 FontId 画;兜底的系统字体按族名找,gpui 里对不上族名就按字符画
    let app_text_system = cx.text_system();
    let system: Vec<Option<gpui::FontId>> = formula
        .fonts
        .get(1..)
        .unwrap_or_default()
        .iter()
        .map(|family| gpui_font_for_family(&app_text_system, family))
        .collect();
    let at = |x: f32, y: f32| origin + point(px(x * font_px), px(y * font_px));
    for item in &formula.items {
        let left = match *item {
            Item::Glyph { x, .. } | Item::Rect { x, .. } | Item::Line { x1: x, .. } => x,
        };
        if !visible.contains(&left) {
            continue;
        }
        match *item {
            Item::Glyph {
                font: ix,
                id,
                x,
                y,
                size: glyph_size,
                text,
            } => {
                let font_id = match ix {
                    0 => Some(font.id),
                    ix => system.get(ix - 1).copied().flatten(),
                };
                let font_id = match font_id {
                    Some(font_id) => font_id,
                    None => {
                        paint_char(
                            text,
                            at(x, y),
                            px(glyph_size * font_px),
                            color,
                            &font.body,
                            window,
                            cx,
                        );
                        continue;
                    }
                };
                let _ = window.paint_glyph(
                    at(x, y),
                    font_id,
                    GlyphId(u32::from(id)),
                    px(glyph_size * font_px),
                    color,
                );
            }
            Item::Rect {
                x,
                y,
                width,
                height,
            } => {
                window.paint_quad(gpui::fill(
                    Bounds::new(at(x, y), size(px(width * font_px), px(height * font_px))),
                    color,
                ));
            }
            Item::Line {
                x1,
                y1,
                x2,
                y2,
                thickness,
            } => {
                let mut path = PathBuilder::stroke(px(thickness * font_px));
                path.move_to(at(x1, y1));
                path.line_to(at(x2, y2));
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }
}

/// 公式里走了系统字体的字形，gpui 里找不到同一个族名时：按字符交给 gpui，用正文字体画在公式的基线点上。
fn paint_char(
    text: char,
    baseline: gpui::Point<gpui::Pixels>,
    font_size: gpui::Pixels,
    color: gpui::Hsla,
    body: &gpui::Font,
    window: &mut gpui::Window,
    cx: &mut gpui::App,
) {
    use gpui::{TextAlign, TextRun, point, px};
    let text_system = window.text_system();
    let font_id = text_system.resolve_font(body);
    let runs = [TextRun {
        len: text.len_utf8(),
        font: body.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }];
    let shaped = text_system.shape_line(text.to_string().into(), font_size, &runs, None);
    let ascent = text_system.ascent(font_id, font_size);
    let descent = text_system.descent(font_id, font_size);
    let _ = shaped.paint(
        point(baseline.x, baseline.y - ascent),
        px(f32::from(ascent) + f32::from(descent)),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// gpui 里某个族名对应的字体。族名没对上时 `resolve_font` 不报错、静默退回默认字体，所以核对一下再给。
fn gpui_font_for_family(text_system: &gpui::TextSystem, family: &str) -> Option<gpui::FontId> {
    let wanted = family.to_lowercase().replace(' ', "");
    let candidate = gpui::Font {
        family: family.to_string().into(),
        ..Default::default()
    };
    let id = text_system.resolve_font(&candidate);
    text_system
        .get_font_for_id(id)
        .filter(|font| font.family.to_lowercase().replace(' ', "") == wanted)
        .map(|_| id)
}

/// gpui 里登记这个数学字体用的族名：和 typst 看到的族名不一样（空格不同），按 typst 的名字去找会静默退回默认字体。
pub fn gpui_family(cx: &gpui::App) -> Option<String> {
    let wanted = MATH_FAMILY.to_lowercase().replace(' ', "");
    cx.text_system()
        .all_font_names()
        .into_iter()
        .find(|name| name.to_lowercase().replace(' ', "").contains(&wanted))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 审计文档里各项之间的分隔符（U+241F）。
    const SEP: char = '\u{241F}';

    /// 正文和表格里的命令：转换出来的名字 typst 0.15 里没有，公式里也用不到。
    const TEXT_ONLY: &[&str] = &[
        "toprule",
        "midrule",
        "bottomrule",
        "itemize",
        "enumerate",
        "textwidth",
    ];

    /// 让 typst 把 mitex 规范里的每条 LaTeX 命令过一遍，逐项输出"命令名、它转换出来的名字、
    /// 规范自带的作用域里有没有登记"。
    const COMMAND_AUDIT: &str = r##"
#set page(width: auto, height: auto, margin: 0pt, fill: none)
#set text(size: 5pt, font: "New Computer Modern Math")
#set par(leading: 0pt)
#import "/mitex/latex/standard.typ": package as latex-std
#let sep = "\u{241F}"
#for (key, item) in latex-std.spec.commands.pairs() {
  let has-alias = "alias" in item and type(item.alias) == str
  let name = if has-alias { item.alias } else { key }
  name = if name.starts-with("#") { name.slice(1) } else { name }
  name = if name.contains("(") { name.slice(0, name.position("(")) } else { name }
  let scope-key = if has-alias and item.alias.starts-with("#") { item.alias.slice(1) } else if has-alias { item.alias } else { key }
  for part in (key, name, if scope-key in latex-std.scope { [1] } else { [0] }) [#part#sep]
}
"##;

    /// `name`（可以带点，如 `arrow.r.long`）在 typst 的数学作用域或全局作用域里解析得到。
    /// 正文类命令（`\section`、`\textbf`）转换出来的是全局作用域里的名字。
    fn resolves_in_typst(name: &str) -> bool {
        use typst::LibraryExt as _;
        let library = typst::Library::default();
        let mut parts = name.split('.');
        let Some(first) = parts.next() else {
            return false;
        };
        let Ok(binding) = library
            .math
            .field(first, ())
            .or_else(|_| library.global.field(first, ()))
        else {
            return false;
        };
        let mut value = binding.clone();
        for part in parts {
            match value.field(part, ()) {
                Ok(next) => value = next,
                Err(_) => return false,
            }
        }
        true
    }

    /// 把审计文档排出来，逐项取回"命令名、转换出的名字、是否在规范作用域里"。
    fn audit_commands() -> Vec<(String, String, bool)> {
        let world = world::MathWorld::new(world::Assets::base().clone(), COMMAND_AUDIT);
        let doc = typst::compile::<PagedDocument>(&world)
            .output
            .expect("审计文档能编译");
        fn collect_text(frame: &Frame, out: &mut String) {
            for (_, item) in frame.items() {
                match item {
                    FrameItem::Text(run) => out.push_str(&run.text),
                    FrameItem::Group(group) => collect_text(&group.frame, out),
                    _ => {}
                }
            }
        }
        let mut text = String::new();
        collect_text(&doc.pages()[0].frame, &mut text);
        // 每一项后面跟一个分隔符，切出来末尾多一个空串
        let mut fields: Vec<&str> = text.split(SEP).collect();
        fields.pop();
        assert!(
            fields.len() > 1800,
            "审计应当覆盖 mitex 规范里的全部命令，实际 {} 项",
            fields.len()
        );
        fields
            .chunks_exact(3)
            .map(|triple| {
                let [command, name, in_scope] = triple else {
                    unreachable!()
                };
                (command.to_string(), name.to_string(), *in_scope == "1")
            })
            .collect()
    }

    /// mitex 规范里的每条 LaTeX 命令，转换出来的名字都得有处可寻：登记在规范自带的作用域里，
    /// 是 typst 数学 / 全局作用域里的名字，或者已由 `RENAMED_SYMBOLS` 换成了符号本身。
    /// typst 改名（0.14 把 `diff` 改成 `partial`）或 mitex 升级后靠它发现。
    #[test]
    fn every_mitex_command_resolves_in_typst() {
        let unresolved: Vec<String> = audit_commands()
            .into_iter()
            .filter(|(command, name, in_scope)| {
                let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
                let needs_lookup = name
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
                let substituted = RENAMED_SYMBOLS
                    .iter()
                    .any(|(renamed, _)| renamed == command);
                !*in_scope
                    && needs_lookup
                    && name.chars().all(is_name)
                    && !substituted
                    && !TEXT_ONLY.contains(&name.as_str())
                    && !resolves_in_typst(name)
            })
            .map(|(command, name, _)| format!("{command} → {name}"))
            .collect();
        assert!(
            unresolved.is_empty(),
            "这些 LaTeX 命令在 typst 里没有对应的名字：{unresolved:#?}"
        );
    }

    /// 块级公式放得下是原样，放不下按比例缩小；宽度未知时不缩。
    #[test]
    fn display_scale_shrinks_only_when_too_wide() {
        assert_eq!(display_scale(10.0, 16.0, 800.0), 1.0);
        assert!((display_scale(60.0, 16.0, 800.0) - 800.0 / 960.0).abs() < 1e-5);
        assert_eq!(display_scale(60.0, 16.0, 0.0), 1.0);
    }

    /// 常见写法逐条真排一遍：换过名字的命令排出来要与直接写符号一模一样，其余的只要排得出来。
    #[test]
    fn common_formulas_typeset() {
        for (command, symbol) in RENAMED_SYMBOLS {
            let via_command = typeset(&format!("a \\{command} b"), false, None)
                .unwrap_or_else(|err| panic!("\\{command}: {err}"));
            let direct = typeset(&format!("a {symbol} b"), false, None).expect("符号本身能排版");
            assert_eq!(via_command, direct, "\\{command} 应当等于 {symbol}");
        }
        let corpus = [
            r"x^2 + y_1",
            r"e^{i\pi} + 1 = 0",
            r"\alpha + \beta = \gamma",
            r"\sum_{i=1}^{n} i",
            r"\int_0^1 f(x)\,dx",
            r"\lim_{x \to 0} \frac{\sin x}{x}",
            r"\binom{n}{k}",
            r"\overline{ab} \vec{v} \hat{x} \tilde{z} \dot{q}",
            r"\left( \frac{a}{b} \right)",
            r"\|x\|_2",
            r"\mathbb{R}^n",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
            r"\begin{bmatrix} a \end{bmatrix}",
            r"\begin{vmatrix} a \end{vmatrix}",
            r"\begin{cases} x & x > 0 \\ y & x \leq 0 \end{cases}",
            r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
            r"\underbrace{a+b}_{c} \overbrace{a+b}^{c}",
            r"\mathbf{v}^T \mathbf{A} \mathbf{v}",
            r"\boldsymbol{\alpha} \bm{\beta} \mathcal{F} \mathfrak{g} \mathsf{A}",
            r"\operatorname{sgn}(x) \operatorname*{argmax}_{x} f(x)",
            r"\sqrt[3]{x^2+1} \dfrac{a}{b} \tfrac{c}{d}",
            r"\nabla \cdot \vec{E} = \rho / \varepsilon_0",
            r"\log_2 n \limsup_{n \to \infty} a_n",
            r"x \mapsto f(x) \quad a \le b \ne c \to \infty",
            r"\text{面积} = \pi r^2",
            r"99\%",
            r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
            r"\overrightarrow{AB} \xrightarrow{a} \xleftarrow{b}",
            r"\bra{\psi} A \ket{\phi} \braket{a}{b}",
            r"\boxed{x} \cancel{x} \not= \subseteq",
            r"\iint_0^1 \oint \bigcup_i A_i \bigcap_i B_i",
            r"\hspace{1em} x \color{red} x \textcolor{blue}{y}",
        ];
        for latex in corpus {
            typeset(latex, false, Some("Noto Sans")).unwrap_or_else(|err| panic!("{latex}: {err}"));
        }
    }

    /// 命令替换只认反斜杠开头的完整命令名；mitex 会 panic 的写法转成错误而不是崩溃。
    #[test]
    fn renamed_symbols_substitute_exactly_and_panics_become_errors() {
        use std::borrow::Cow;
        let owned = |text: &str| Cow::<str>::Owned(text.to_string());
        assert!(matches!(with_current_symbols("a + b"), Cow::Borrowed(_)));
        assert_eq!(with_current_symbols(r"\cap x"), owned("∩ x"));
        assert_eq!(with_current_symbols(r"\capfoo \cap"), owned(r"\capfoo ∩"));
        assert!(matches!(
            with_current_symbols("\\\\cap x"),
            Cow::Borrowed(_)
        ));
        assert_eq!(with_current_symbols(r"\partial^2"), owned("∂^2"));
        assert_eq!(
            with_current_symbols(r"\text{a\cap b}"),
            owned(r"\text{a∩ b}")
        );
        let error = typeset(r"\label", false, None).expect_err("不带参数的 \\label 排不出来");
        assert!(error.to_string().contains("label"), "{error}");
    }

    /// 宏定义展开：`\newcommand` / `\def`、带参数、宏引用宏、自引用有轮数上限；展开后能真的排版。
    #[test]
    fn macro_definitions_expand() {
        let expand = |s: &str| expand_macros(s).into_owned();
        // 没有定义的公式原样返回
        assert!(matches!(expand_macros("x \\in \\R"), std::borrow::Cow::Borrowed(_)));
        assert_eq!(expand(r"\newcommand{\R}{\mathbb{R}} x\in\R^2"), r" x\in\mathbb{R}^2");
        assert_eq!(expand(r"\newcommand{\avg}[2]{\frac{#1}{#2}}\avg{a}{b}"), r"\frac{a}{b}");
        // 展开是字面替换（LaTeX 数学模式本就不看空格）
        assert_eq!(expand(r"\def\eq{=} a\eq b"), r" a= b");
        // `\def\x#1{…}` 的参数个数写法
        assert_eq!(expand(r"\def\sq#1{#1^2} \sq{x}"), r" x^2");
        // 宏引用宏：多轮展开
        assert_eq!(expand(r"\newcommand{\RR}{\R}\newcommand{\R}{\mathbb{R}} x\in\RR"), r" x\in\mathbb{R}");
        // 名字最长先匹配：定义了 \m 之后 \mat 不受影响
        assert_eq!(expand(r"\newcommand{\m}{!} \mat{a}"), r" \mat{a}");
        // 实参不够：调用点原样保留
        assert_eq!(expand(r"\newcommand{\p}[2]{(#1,#2)} \p{a}"), r" \p{a}");
        // 自引用：轮数上限兜底，不悬挂、定义被移除
        let self_ref = expand(r"\newcommand{\x}{\x y}\x");
        assert!(!self_ref.contains("\\newcommand"), "{self_ref}");
        // 展开后的公式真的能排版
        typeset(&expand(r"\newcommand{\RR}{\mathbb{R}} x\in\RR"), false, None).expect("宏展开后能排版");
    }

    /// 占位里各个空格在数学字体里的步进（em）：按字体实际给出的值算占位总宽。
    fn slot_width(text: &str) -> f32 {
        let face = ttf_parser::Face::parse(MATH_FONT, 0).unwrap();
        text.chars()
            .filter_map(|c| face.glyph_index(c))
            .map(|glyph| face.glyph_hor_advance(glyph).unwrap() as f32 / face.units_per_em() as f32)
            .sum()
    }

    /// 占位不窄于公式，也不比公式宽出一格（0.1em）以上。
    #[test]
    fn placeholder_covers_the_width_without_overshooting() {
        let mut width = 0.05;
        while width < 12.0 {
            let slot = slot_width(&placeholder(width));
            assert!(slot >= width - 1e-3, "width {width}: slot {slot} 太窄");
            assert!(slot < width + 0.1 + 1e-3, "width {width}: slot {slot} 太宽");
            width += 0.037;
        }
    }

    /// 放得进一行的原样显示；`\dfrac` 缩一点；要缩到七成以下的不排。
    #[test]
    fn inline_scale_shrinks_only_a_little() {
        let plain = typeset("x^2 + y_1", false, None).unwrap();
        assert_eq!(inline_scale(&plain), Some(1.0));
        let big = typeset(r"\dfrac{a}{b}", false, None).unwrap();
        let scale = inline_scale(&big).expect(r"\dfrac 缩小后仍可显示");
        assert!((0.7..1.0).contains(&scale));
        assert!(
            big.descent * scale <= INLINE_DESC_ROOM + 1e-3 && big.ascent * scale <= INLINE_ASC_ROOM
        );
        let huge = typeset(r"\underbrace{a+b}_{c}", false, None).unwrap();
        assert_eq!(inline_scale(&huge), None);
    }
    /// 块级分式：分子在分数线上方、分母在下方，三者都在内嵌数学字体里。
    #[test]
    fn display_fraction_is_laid_out_around_the_axis() {
        let formula = typeset(r"\frac{a}{b}", true, None).expect("分式能排版");
        let rules: Vec<&Item> = formula
            .items
            .iter()
            .filter(|item| matches!(item, Item::Rect { .. }))
            .collect();
        let [Item::Rect { y: rule_y, .. }] = rules[..] else {
            panic!("应当恰好一条分数线：{:?}", formula.items);
        };
        assert!(
            *rule_y < 0.0 && *rule_y > -0.6,
            "分数线在基线上方一点：{rule_y}"
        );
        let glyphs_above = formula
            .items
            .iter()
            .filter(|item| matches!(item, Item::Glyph { y, .. } if *y < *rule_y))
            .count();
        let glyphs_below = formula
            .items
            .iter()
            .filter(|item| matches!(item, Item::Glyph { y, .. } if *y > *rule_y))
            .count();
        assert_eq!((glyphs_above, glyphs_below), (1, 1));
        assert!(
            (formula.ascent - 1.12).abs() < 0.15,
            "ascent {}",
            formula.ascent
        );
        assert!(
            (formula.descent - 0.7).abs() < 0.15,
            "descent {}",
            formula.descent
        );
        assert_eq!(formula.fonts, vec![MATH_FAMILY.to_string()]);
    }

    /// 行内分式是缩小的小分式；开头的基线标记（0.1pt）不出现在结果里。
    #[test]
    fn inline_fraction_is_compact_and_the_marker_is_dropped() {
        let formula = typeset(r"\frac{a}{b}", false, None).expect("行内分式能排版");
        assert!(
            formula.ascent < 0.8 && formula.descent < 0.45,
            "{} {}",
            formula.ascent,
            formula.descent
        );
        assert!(
            formula.items.iter().all(|item| match item {
                Item::Glyph { size, .. } => *size > 0.3,
                _ => true,
            }),
            "基线标记不出现：{:?}",
            formula.items
        );
    }

    /// 公式里的中文走系统字体兜底：第 0 个仍是数学字体。
    #[test]
    fn cjk_in_a_formula_falls_back_to_system_fonts() {
        let formula = typeset(r"\text{面积} = \pi r^2", false, Some("Noto Sans"))
            .expect("带中文的公式能排版");
        assert_eq!(formula.fonts[0], MATH_FAMILY.to_string());
        // 这台机器上找不到带中文的字体时不兜底，只要求不报错
        if formula.fonts.len() >= 2 {
            assert!(formula.items.iter().any(
                |item| matches!(item, Item::Glyph { font, text, .. } if *font > 0 && *text == '面')
            ));
        }
    }

    /// 不认识的命令返回错误，不崩溃；空公式与单个字母都能排。
    #[test]
    fn unknown_commands_report_an_error() {
        assert!(typeset(r"\unknowncmd{x}", false, None).is_err());
        assert!(typeset("", false, None).is_ok());
        let x = typeset("x", false, None).expect("单个字母能排版");
        assert_eq!(x.items.len(), 1);
        assert!(
            x.ascent > 0.3 && x.ascent < 0.6,
            "单个字母的基线取自基线标记：{}",
            x.ascent
        );
    }
    /// 排版耗时基准：30 条常见公式各排两遍，第一遍含字体与 mitex 规格加载，第二遍是热路径。
    /// `cargo test --lib typeset_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "只打印耗时的基准，没有断言"]
    fn typeset_speed() {
        let corpus = [
            "x",
            "x^2 + y_1",
            "e^{i\\pi} + 1 = 0",
            "\\alpha + \\beta = \\gamma",
            "\\frac{a}{b}",
            "\\frac{1}{2} + \\frac{x^2}{y_1}",
            "\\sqrt{x}",
            "\\sqrt[3]{x^2+1}",
            "\\sum_{i=1}^{n} i",
            "\\int_0^1 f(x)\\,dx",
            "\\lim_{x \\to 0} \\frac{\\sin x}{x}",
            "\\binom{n}{k}",
            "\\overline{ab}",
            "\\vec{v} \\cdot \\vec{w}",
            "\\left( \\frac{a}{b} \\right)",
            "\\|x\\|_2",
            "\\mathbb{R}^n",
            "\\mathbf{v}^T \\mathbf{A} \\mathbf{v}",
            "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
            "\\underbrace{a+b}_{c}",
            "\\hat{x} \\check{y} \\tilde{z}",
            "f(x) = ax^2 + bx + c",
            "\\nabla \\cdot \\vec{E} = \\rho / \\varepsilon_0",
            "\\log_2 n",
            "E = mc^2",
            "\\text{面积} = \\pi r^2",
            "x \\mapsto f(x)",
            "99\\%",
            "\\le \\neq \\rightarrow \\infty",
            "\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}",
        ];
        let mut cold = Vec::new();
        for latex in corpus {
            let started = std::time::Instant::now();
            let _ = typeset(latex, false, Some("Noto Sans"));
            cold.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let mut warm = Vec::new();
        for latex in corpus {
            let started = std::time::Instant::now();
            let _ = typeset(latex, false, Some("Noto Sans"));
            warm.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        let stats = |v: &[f64]| {
            (
                v.iter().sum::<f64>() / v.len() as f64,
                v.iter().cloned().fold(0.0, f64::max),
            )
        };
        let (cold_avg, cold_max) = stats(&cold);
        let (warm_avg, warm_max) = stats(&warm);
        println!(
            "TYPESPEED cold avg {cold_avg:.1} ms max {cold_max:.1} ms | warm avg {warm_avg:.1} ms max {warm_max:.1} ms | first {cold:?} | cjk {:?}",
            cold[26]
        );
        println!(
            "TYPESPEED slowest warm: {:?}",
            warm.iter()
                .zip(corpus.iter())
                .max_by(|a, b| a.0.partial_cmp(b.0).unwrap())
        );
    }
}
