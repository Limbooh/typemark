//! GPUI 渲染：文档树 → 元素树。
//!
//! 要点：
//! - 行内富文本用 `StyledText` + 字节精确切分的 `TextRun`（各 run 长度之和必须等于文本字节数）；
//! - 段落/标题/单元格是同一类文本元素（`DocText`）：阅读态下竖线指针、按住拖动逐字选择、
//!   单击富文本片段选中、双击选中整段并复制、单击链接跳转；编辑模式下只登记几何信息，
//!   鼠标命中统一由视图侧做；
//! - 选中态用 `TextRun.background_color` 高亮（把压平的样式段在选区边界处切开重上色）；
//! - 编辑模式（Obsidian Live Preview 的块级形态）：光标所在的块按"源码形态"显示——
//!   保留该块的排版（标题字号、列表缩进、引用竖线、代码底色），文字换成源码原文，
//!   内容仍按行内样式上色、语法符号淡显，其余块照常渲染；
//! - 字号/行高/间距全部取自 `Metrics`，颜色全部来自 `Theme`（浅色/深色 + 字号缩放）。

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    canvas, div, fill, font, img, point, prelude::*, px, relative, size, AnyElement, App, Bounds,
    ClipboardItem, CursorStyle, DispatchPhase, Element, ElementId, Font, FontStyle, FontWeight,
    GlobalElementId, Hitbox, HitboxBehavior, Hsla, InteractiveElement, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle, SharedString,
    StatefulInteractiveElement, StrikethroughStyle, StyledText, TextLayout, TextRun, UnderlineStyle,
    Window, WrappedLine, TextSystem,
};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::editor::line_range;
use crate::image::{is_svg, ImageKey, ImageKind, ImageState, ImageStore};
use crate::markdown::{self, Block, BlockRanges, Blocks, Inline, TableCells};
use std::sync::Arc;

use crate::math::{self, MathFont, MathRequest, MathSlot, MathState};
use crate::mermaid::{self, MermaidState};
use crate::metrics::{heading_spec, Metrics, COLUMN_W, LINE_H};
use crate::table::{self, CellPos};
use crate::theme::Theme;
use crate::tr;

/// mermaid 块的槽位内容:渲染完成按 SVG 实际比例放进槽位。
fn render_mermaid_block(text: &str, theme: &Theme, opts: &RenderOptions) -> AnyElement {
    let key = mermaid::content_key(text);
    let m = opts.metrics;
    let slot_h = m.mermaid_height();
    let slot_w = f32::from(COLUMN_W).min(slot_h * 2.5);
    let state = {
        let mut states = opts.mermaid_states.borrow_mut();
        match states.get(&key) {
            Some(state) => state.clone(),
            None => {
                // 首次进入视野:登记请求,由视图派发后台渲染
                states.insert(key, MermaidState::Pending);
                if let Some(spawn) = &opts.spawn_mermaid {
                    spawn(text.to_string());
                }
                MermaidState::Pending
            }
        }
    };
    eprintln!("[mermaid] key={:016x} state={:?} slot={slot_w}x{slot_h} spawn={}", key, match &state { MermaidState::Pending => "pending", MermaidState::Failed(_) => "failed", MermaidState::Ready(_) => "ready" }, opts.spawn_mermaid.is_some());
    let inner: AnyElement = match state {
        MermaidState::Pending => div()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(m.em(0.8125)))
            .text_color(theme.muted)
            .child(text_el(SharedString::from(tr!("Mermaid 渲染中…")), font(theme.body_font.clone()), theme.muted, theme))
            .into_any_element(),
        MermaidState::Failed(reason) => {
            let reason = reason.clone();
            div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(px(m.em(0.8125)))
            .line_height(px(m.image_note_line()))
            .text_color(theme.muted)
            .child(text_el(SharedString::from(reason), font(theme.mono_font.clone()), theme.muted, theme))
            .child(text_el(
                SharedString::from(tr!("提示:安装 mermaid-cli(npm i -g @mermaid-js/mermaid-cli)后自动可用")),
                font(theme.body_font.clone()),
                theme.muted,
                theme,
            ))
            .into_any_element()
        }
        MermaidState::Ready(bitmap) => {
            let zoom = opts.on_zoom_mermaid.clone();
            let text = text.to_string();
            let mut inner = img(bitmap)
                .object_fit(gpui::ObjectFit::Contain)
                .w(px(slot_w))
                .h(px(slot_h));
            let inner = match zoom {
                Some(zoom) => inner
                    .id(("zoom-mermaid", mermaid::content_key(text.as_str())))
                    .cursor_pointer()
                    .on_click(move |_, _, _| zoom(text.clone()))
                    .into_any_element(),
                None => inner.into_any_element(),
            };
            div().flex().justify_center().child(inner).into_any_element()
        }
        #[allow(unreachable_patterns)]
        _ => div().into_any_element(),
        #[allow(unreachable_patterns)]
        other => {
            let _ = other;
            div().into_any_element()
        }
    };
    div()
        .relative()
        .flex()
        .justify_center()
        .items_center()
        .w(px(slot_w))
        .max_w(relative(1.))
        .h(px(slot_h))
        .rounded(px(6.))
        .bg(theme.code_bg)
        .border_1()
        .border_color(theme.border)
        .child(inner)
        .into_any_element()
}

/// 屏幕上显示的文字与源码字节的对应关系。渲染后的文字不等于源码（`**粗**` 显示成 `粗`），
/// 鼠标点击、选区高亮都要靠它在两者之间换算。
#[derive(Clone)]
pub enum TextMap {
    /// 显示文本就是源码的逐字节原文：`base` 是它在全文里的起点。
    Source { base: usize },
    /// 渲染后的文字：`base` 是所在块在全文里的起点，逐片段记录（显示区间, 源码区间），
    /// 都是各自文本里的字节区间。
    Mapped {
        base: usize,
        entries: std::sync::Arc<Vec<(Range<usize>, Range<usize>)>>,
        /// 行内公式的占位区间：点在左半边对到公式开头，右半边对到公式结尾。
        snap: std::sync::Arc<Vec<Range<usize>>>,
    },
}

impl TextMap {
    /// 显示字节 → 源码字节。
    pub fn to_source(&self, source: &str, disp: usize) -> usize {
        let snap = |byte: usize| crate::editor::clamp_char_boundary(source, byte);
        match self {
            TextMap::Source { base } => snap(*base + disp),
            TextMap::Mapped { base, entries, snap: halves } => {
                // 落在所有片段之后:停在最后一个片段的末尾;一个片段都没有:块的起点
                let Some((d, s)) = entries.iter().rev().find(|(d, _)| d.start <= disp) else {
                    return snap(*base);
                };
                // 占位文字本身没有文字意义:按点击位置在公式的前半还是后半,落到公式源码的头或尾
                if let Some(half) = halves.iter().find(|half| half.start <= disp && disp <= half.end) {
                    let at_start = disp - half.start < half.len() / 2;
                    return snap(if at_start { s.start } else { s.end });
                }
                snap(s.start + disp.saturating_sub(d.start).min(s.len()))
            }
        }
    }

    /// 源码选区落在显示文本里的区间（选区跨出本元素时只取交集；空交集不返回）。
    /// 显示文本与源码长度不一致时，切点吸附到显示文本的字符边界。
    pub fn display_ranges(&self, sel: &Range<usize>, display: &str) -> Vec<Range<usize>> {
        let snap_down = |mut ix: usize| {
            while ix > 0 && !display.is_char_boundary(ix) {
                ix -= 1;
            }
            ix
        };
        let snap_up = |mut ix: usize| {
            while ix < display.len() && !display.is_char_boundary(ix) {
                ix += 1;
            }
            ix
        };
        let mut overlaps: Vec<(usize, usize)> = match self {
            TextMap::Source { base } => {
                let (lo, hi) = (sel.start.max(*base), sel.end.min(base + display.len()));
                (lo < hi).then(|| (lo - base, hi - base)).into_iter().collect()
            }
            TextMap::Mapped { entries, .. } => entries
                .iter()
                .filter_map(|(d, s)| {
                    let lo = sel.start.max(s.start);
                    let hi = sel.end.min(s.end);
                    (lo < hi).then(|| (d.start + lo - s.start, d.start + hi - s.start))
                })
                .collect(),
        };
        overlaps.sort_by_key(|(a, _)| *a);
        // 相邻的区间合并成一段:高亮连续,也少切几个文字段
        let mut merged: Vec<Range<usize>> = Vec::new();
        for (a, b) in overlaps {
            let (a, b) = (snap_down(a), snap_up(b));
            if b <= a || a > display.len() {
                continue;
            }
            match merged.last_mut() {
                Some(last) if a <= last.end => last.end = last.end.max(b),
                _ => merged.push(a..b),
            }
        }
        merged
    }
}

/// 一个文本元素绘制后的几何信息：视图侧用它把鼠标位置换成源码字节。
pub struct TextGeom {
    /// 元素 id:同一帧重排时用它去重。
    pub id: ElementId,
    /// 所在的顶层块下标。
    pub block_ix: usize,
    pub bounds: Bounds<Pixels>,
    pub layout: TextLayout,
    pub map: TextMap,
    /// 链接（显示区间 → URL）。
    pub links: std::sync::Arc<Vec<(Range<usize>, String)>>,
    /// 顶层表格的单元格位置（行, 列）；其它文本为 None。
    pub cell: Option<CellPos>,
}

/// 本帧已绘制文本的几何登记表：每帧开头清空，文本元素在预绘制阶段登记。
pub type Geoms = Rc<RefCell<Vec<TextGeom>>>;

/// 选中内容的描述：行内元素（段落/标题）的字节区间，或代码块里的片段/整块。
#[derive(Debug, Clone, PartialEq)]
pub enum Selection {
    Inline { block_ix: usize, start: usize, end: usize, text: String },
    /// 代码块:整块选中时 `start`/`end` 覆盖全文,拖选片段时是显示文本里的字节区间。
    CodeBlock { block_ix: usize, text: String, start: usize, end: usize },
}

pub type SelectionState = Rc<RefCell<Option<Selection>>>;

/// 文档内查找的高亮：全文源码里的全部匹配（有序、互不重叠）+ 当前项下标。
#[derive(Clone, Default)]
pub struct SearchMarks {
    pub matches: std::sync::Arc<Vec<Range<usize>>>,
    pub current: Option<usize>,
}

/// 落在 `src`（全文源码区间）里的匹配，连同它是不是当前项。
fn search_in(search: &SearchMarks, src: &Range<usize>) -> Vec<(Range<usize>, bool)> {
    let first = search.matches.partition_point(|m| m.end <= src.start);
    search.matches[first..]
        .iter()
        .take_while(|m| m.start < src.end)
        .enumerate()
        .map(|(i, m)| (m.clone(), Some(first + i) == search.current))
        .collect()
}

/// 一段文字里的查找高亮（显示文本字节区间）：(全部匹配, 当前项)。
fn display_search(
    search: &SearchMarks,
    map: &TextMap,
    display: &str,
    src: Range<usize>,
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (mut matches, mut current) = (Vec::new(), Vec::new());
    for (range, is_current) in search_in(search, &src) {
        let target = if is_current { &mut current } else { &mut matches };
        target.extend(map.display_ranges(&range, display));
    }
    (matches, current)
}

/// 双击检测：记录上一次点击的时间与位置标识。
pub type LastClick = Rc<RefCell<Option<(std::time::Instant, usize, usize)>>>;

const DOUBLE_CLICK_MILLIS: u128 = 400;

// ─────────────────────────── 行内：压平成 StyledText ───────────────────────────

#[derive(Clone, PartialEq)]
struct SegStyle {
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    underline: bool,
    color: Option<Hsla>,
    bg: Option<Hsla>,
    /// 行内公式的占位空格：用这个族名（数学字体）排，不上色，公式另外画在它上面。
    spacer: Option<SharedString>,
}

/// 压平后的行内片段：文本里的一个连续字节区间及其种类（用于双击选中的粒度）。
#[derive(Debug, Clone)]
struct Segment {
    range: std::ops::Range<usize>,
    kind: SegKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SegKind {
    Text,
    Code,
    /// 排好版的行内公式（占位文字）：单击整体选中。
    Math,
    Image,
    Bold,
    Italic,
    Strike,
}

impl SegKind {
    /// 是否"单击即可整体选中"的富文本片段（代码/图片/粗体/斜体/删除线）。
    fn selectable_on_click(self) -> bool {
        matches!(self, SegKind::Code | SegKind::Math | SegKind::Image | SegKind::Bold | SegKind::Italic | SegKind::Strike)
    }
}

/// 压平结果：全文 + 逐段样式（全文字节区间）+ 片段列表 + 链接（字节区间 → URL）
/// + 显示区间到源码区间的对应表。
struct Flattened {
    text: String,
    runs: Vec<(std::ops::Range<usize>, SegStyle)>,
    segments: Vec<Segment>,
    links: Vec<(std::ops::Range<usize>, String)>,
    map: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>,
    /// 行内公式的占位区间（鼠标落到公式头尾用）。
    snap: Vec<Range<usize>>,
    /// 排好版的行内公式，按显示文本里的先后排。
    math: Vec<MathSlot>,
}

impl Flattened {
    /// 显示文本里一段的文字（复制用）：选到的行内公式换成它的线性文本。
    fn selected_text(&self, start: usize, end: usize) -> String {
        let mut out = String::new();
        let mut cursor = start;
        for slot in &self.math {
            if slot.range.end <= start || slot.range.start >= end {
                continue;
            }
            out.push_str(&self.text[cursor..slot.range.start.max(cursor).min(end)]);
            out.push_str(&slot.linear);
            cursor = slot.range.end.max(cursor);
        }
        out.push_str(&self.text[cursor.min(end)..end]);
        out
    }

    /// 记一段刚追加到 `start` 处的显示文本对应的源码区间。
    fn note_map(&mut self, start: usize, src: Option<Range<usize>>) {
        let Some(src) = src.filter(|s| !s.is_empty()) else { return };
        let end = self.text.len();
        if end > start {
            self.map.push((start..end, src));
        }
    }
}

fn base_style() -> SegStyle {
    SegStyle {
        bold: false,
        italic: false,
        mono: false,
        strike: false,
        underline: false,
        color: None,
        bg: None,
        spacer: None,
    }
}

/// 行内公式怎么显示。没有来源（编辑态、没有数学字体）时一律按源码显示。
#[derive(Clone, Default)]
pub struct InlineMath {
    /// LaTeX 源码（带 `$`）→ 已排好的公式；第一次见到的公式由它请求后台排版。
    pub lookup: Option<Rc<dyn Fn(&str) -> Option<Arc<math::Formula>>>>,
    /// 数学字体在 gpui 里的族名：占位空格用它排。
    pub family: Option<SharedString>,
    /// 设置里选了"线性文本"：公式不排版，直接显示线性文本。
    pub linear: bool,
}

/// 这一帧画出来的公式在窗口里的位置：右键"复制 LaTeX"要知道点在哪条公式上。
#[derive(Clone)]
pub struct MathHit {
    pub bounds: Bounds<Pixels>,
    /// 公式（带定界符）在全文源码里的字节区间。
    pub src: Range<usize>,
}

pub type MathHits = Rc<RefCell<Vec<MathHit>>>;

fn flatten(inlines: &[Inline], style: SegStyle, theme: &Theme, math: &InlineMath, out: &mut Flattened) {
    flatten_inner(inlines, style, theme, math, SegKind::Text, out);
}

fn flatten_inner(
    inlines: &[Inline],
    style: SegStyle,
    theme: &Theme,
    math: &InlineMath,
    kind: SegKind,
    out: &mut Flattened,
) {
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                if text.is_empty() {
                    continue;
                }
                push_text(text, text.src.clone(), style.clone(), theme, kind, out);
            }
            Inline::Code(code) => {
                if code.is_empty() {
                    continue;
                }
                let start = out.text.len();
                let code_style = SegStyle {
                    mono: true,
                    color: Some(theme.inline_code_fg),
                    bg: Some(theme.inline_code_bg),
                    ..style.clone()
                };
                out.text.push_str(code);
                out.runs.push((start..out.text.len(), code_style));
                out.segments.push(Segment { range: start..out.text.len(), kind: SegKind::Code });
                out.note_map(start, code.src.clone());
            }
            Inline::Strong(children) => {
                flatten_inner(
                    children,
                    SegStyle { bold: true, ..style.clone() },
                    theme,
                    math,
                    SegKind::Bold,
                    out,
                );
            }
            Inline::Emphasis(children) => {
                flatten_inner(
                    children,
                    SegStyle { italic: true, ..style.clone() },
                    theme,
                    math,
                    SegKind::Italic,
                    out,
                );
            }
            Inline::Strikethrough(children) => {
                flatten_inner(
                    children,
                    SegStyle { strike: true, ..style.clone() },
                    theme,
                    math,
                    SegKind::Strike,
                    out,
                );
            }
            Inline::Link { url, children } => {
                let start = out.text.len();
                flatten(children, SegStyle { color: None, ..style.clone() }, theme, math, out);
                let range = start..out.text.len();
                // 空链接文本（如 `[](/x)`）也保留可点击区间
                if !out.links.iter().any(|(r, _)| *r == range) {
                    out.links.push((range, url.clone()));
                }
            }
            Inline::FootnoteRef(label) => {
                // 上标形态排版做不到，用淡色 mono 区分
                let mut st = style.clone();
                st.mono = true;
                st.color = Some(theme.muted);
                let marked = format!("[^{label}]");
                push_text(&marked, None, st, theme, kind, out);
            }
            Inline::Math(text) if math.linear => {
                push_text(&math::linear(crate::markdown::inline_math_source(&text.s)), text.src.clone(), style.clone(), theme, SegKind::Math, out);
            }
            Inline::Math(text) => {
                // 排好版、且放得进一行（或缩小后放得进）的公式：显示文本里放一段等宽的占位空格，
                // 公式在绘制时画在占位上；其余情况按源码显示
                let typeset = math.lookup.as_ref().and_then(|lookup| lookup(&text.s)).and_then(|formula| {
                    math::inline_scale(&formula).map(|scale| (formula, scale))
                });
                if let Some((formula, scale)) = typeset.filter(|_| math.family.is_some()) {
                    let start = out.text.len();
                    out.text.push_str(&math::placeholder(formula.width * scale));
                    let range = start..out.text.len();
                    out.runs.push((range.clone(), SegStyle { spacer: math.family.clone(), ..style.clone() }));
                    out.segments.push(Segment { range: range.clone(), kind: SegKind::Math });
                    out.snap.push(range.clone());
                    out.note_map(start, text.src.clone());
                    out.math.push(MathSlot {
                        range,
                        formula,
                        scale,
                        linear: math::linear(crate::markdown::inline_math_source(&text.s)),
                        src: text.src.clone(),
                    });
                } else {
                    let mut st = style.clone();
                    st.mono = true;
                    st.color = Some(theme.inline_code_fg);
                    push_text(text, text.src.clone(), st, theme, SegKind::Code, out);
                }
            }
            Inline::Image { alt, .. } => {
                // 图片占位：一段式（不走斜体切分，避免分段），单击可整体选中
                let text = tr!("[图片:{}]", alt);
                let start = out.text.len();
                let seg_style = SegStyle {
                    color: Some(theme.image_fg),
                    ..style.clone()
                };
                out.text.push_str(&text);
                out.runs.push((start..out.text.len(), seg_style));
                out.segments.push(Segment {
                    range: start..out.text.len(),
                    kind: SegKind::Image,
                });
                // 占位文字整体对应图片那段语法
                out.note_map(start, alt.src.clone());
            }
        }
    }
}

/// 中日韩字符区间。Linux 上（cosmic-text）斜体请求回退不到 CJK 斜体字形会渲染成豆腐块，
/// 所以斜体只应用于西文，CJK 保持正体。
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x303F   // CJK 标点
        | 0x3040..=0x30FF // 平假名/片假名
        | 0x3400..=0x4DBF // CJK 扩展 A
        | 0x4E00..=0x9FFF // CJK 基本区
        | 0xAC00..=0xD7AF // 谚文
        | 0xF900..=0xFAFF // CJK 兼容
        | 0xFF00..=0xFFEF // 全角符号
    )
}

/// 把一段文本按 CJK/西文边界切成子段：(子段范围, 是否 CJK)。
fn cjk_pieces(text: &str) -> Vec<(std::ops::Range<usize>, bool)> {
    let mut pieces: Vec<(std::ops::Range<usize>, bool)> = Vec::new();
    let mut byte_ix = 0usize;
    let mut piece_start = 0usize;
    let mut cur_cjk: Option<bool> = None;
    for c in text.chars() {
        let c_is_cjk = is_cjk(c);
        match cur_cjk {
            None => cur_cjk = Some(c_is_cjk),
            Some(prev) if prev != c_is_cjk => {
                pieces.push((piece_start..byte_ix, prev));
                piece_start = byte_ix;
                cur_cjk = Some(c_is_cjk);
            }
            _ => {}
        }
        byte_ix += c.len_utf8();
    }
    pieces.push((piece_start..text.len(), cur_cjk == Some(true)));
    pieces
}

/// 把一段文本按样式压平；斜体段按 CJK/西文边界切分子段，CJK 子段保持正体。
/// `src` 是这段文字在源码里的区间，子段按比例对应到源码的子区间。
fn push_text(
    text: &str,
    src: Option<Range<usize>>,
    style: SegStyle,
    theme: &Theme,
    kind: SegKind,
    out: &mut Flattened,
) {
    let _ = theme;
    let seg_start = out.text.len();
    if !style.italic {
        out.text.push_str(text);
        out.runs.push((seg_start..out.text.len(), style));
        out.note_map(seg_start, src);
    } else {
        for (range, cjk) in cjk_pieces(text) {
            let mut seg_style = style.clone();
            if cjk {
                seg_style.italic = false;
            }
            out.text.push_str(&text[range.clone()]);
            out.runs.push((seg_start + range.start..seg_start + range.end, seg_style));
            out.note_map(
                seg_start + range.start,
                src.clone().map(|s| s.start + range.start..s.start + range.end),
            );
        }
    }
    // 相邻同 kind 段合并成一个可选中片段（普通文本连成整句）
    if let Some(last) = out.segments.last_mut() {
        if last.kind == kind && last.range.end == seg_start {
            last.range.end = out.text.len();
            return;
        }
    }
    out.segments.push(Segment { range: seg_start..out.text.len(), kind });
}

/// 链接文本渲染成主题链接色并加下划线：给压平后的链接区间补样式。
fn paint_links(flattened: &mut Flattened, theme: &Theme) {
    for (range, style) in flattened.runs.iter_mut() {
        let in_link = flattened.links.iter().any(|(r, _)| r.start >= range.start && r.end <= range.end && !r.is_empty());
        if in_link {
            style.color = Some(theme.link);
            style.underline = true;
        }
    }
}

/// 不排公式的压平（测试用）。
#[cfg(test)]
fn flatten_inlines_styled(inlines: &[Inline], theme: &Theme) -> Flattened {
    flatten_inlines_with_math(inlines, theme, &InlineMath::default())
}

/// 把一段行内内容压平成显示文本与样式；行内公式能排版的排成占位（见 `InlineMath`）。
fn flatten_inlines_with_math(inlines: &[Inline], theme: &Theme, math: &InlineMath) -> Flattened {
    let mut out = Flattened {
        text: String::new(),
        runs: Vec::new(),
        segments: Vec::new(),
        links: Vec::new(),
        map: Vec::new(),
        snap: Vec::new(),
        math: Vec::new(),
    };
    flatten(inlines, base_style(), theme, math, &mut out);
    paint_links(&mut out, theme);
    if out.runs.is_empty() {
        out.runs.push((0..out.text.len(), base_style()));
    }
    out
}

/// 相邻同款样式段合并成最终 TextRun；在每个选区边界处切开并给落在选区内的部分上背景色。
/// 各 run 长度之和等于文本字节数（StyledText 的硬约束）。
fn build_runs(
    text: &str,
    styles: &[(std::ops::Range<usize>, SegStyle)],
    theme: &Theme,
    base_color: Hsla,
    selections: &[Range<usize>],
) -> Vec<TextRun> {
    build_runs_marked(text, styles, theme, base_color, selections, &[], &[])
}

/// [`build_runs`] 的完整版：选区之外再给查找匹配上底色。底色优先级：当前项 > 其它匹配 > 选区 > 片段自带的底色。
#[allow(clippy::too_many_arguments)]
fn build_runs_marked(
    text: &str,
    styles: &[(std::ops::Range<usize>, SegStyle)],
    theme: &Theme,
    base_color: Hsla,
    selections: &[Range<usize>],
    matches: &[Range<usize>],
    current: &[Range<usize>],
) -> Vec<TextRun> {
    // 区间边界吸附到字符边界;空区间(折叠的光标)不产生高亮
    let snap = |ranges: &[Range<usize>]| -> Vec<(usize, usize)> {
        ranges
            .iter()
            .filter_map(|sel| {
                let start = snap_down(text, sel.start.min(text.len()));
                let end = snap_up(text, sel.end.min(text.len()), text.len());
                (start < end).then_some((start, end))
            })
            .collect()
    };
    let selections = snap(selections);
    let matches = snap(matches);
    let current = snap(current);
    let mut runs: Vec<TextRun> = Vec::new();
    for (range, seg) in styles {
        // 切点 = run 两端 + 落在 run 内的各类区间边界，排序去重后相邻切点成段；
        // 任何位于 run 之外的边界都会被钳制掉，不会产生越界切片。
        let (start, end) = (range.start, range.end.min(text.len()));
        if start >= end {
            continue;
        }
        let mut cuts: Vec<usize> = vec![start];
        for list in [&selections, &matches, &current] {
            for &(a, b) in list {
                if start < a && a < end {
                    cuts.push(a);
                }
                if start < b && b < end {
                    cuts.push(b);
                }
            }
        }
        cuts.push(end);
        cuts.sort_unstable();
        cuts.dedup();

        for piece_bounds in cuts.windows(2) {
            let (piece_start, piece_end) = (piece_bounds[0], piece_bounds[1]);
            let inside = |list: &[(usize, usize)]| {
                list.iter().any(|&(a, b)| piece_start >= a && piece_end <= b)
            };
            let background_color = if inside(&current) {
                Some(theme.search_current_bg)
            } else if inside(&matches) {
                Some(theme.search_match_bg)
            } else if inside(&selections) {
                Some(theme.selection_bg)
            } else {
                seg.bg
            };
            let piece = &text[piece_start..piece_end];
            if let Some(family) = &seg.spacer {
                push_text_run(
                    &mut runs,
                    piece,
                    TextRun {
                        len: 0,
                        font: Font { family: family.clone(), ..font("") },
                        // 占位空格本身没有笔画；透明是再保险一道。选中/查找的底色照常给
                        color: Hsla::transparent_black(),
                        background_color,
                        underline: None,
                        strikethrough: None,
                    },
                    None,
                );
                continue;
            }
            let family = if seg.mono { theme.mono_font.clone() } else { theme.body_font.clone() };
            let font = Font {
                family,
                weight: if seg.bold { FontWeight::BOLD } else { FontWeight::NORMAL },
                style: if seg.italic { FontStyle::Italic } else { FontStyle::Normal },
                ..font("")
            };
            let color = seg.color.unwrap_or(base_color);
            push_text_run(
                &mut runs,
                piece,
                TextRun {
                    len: 0,
                    font,
                    color,
                    background_color,
                    underline: seg.underline.then(|| UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: seg.strike.then(|| StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(color),
                    }),
                },
                theme.emoji_font.clone(),
            );
        }
    }
    runs
}

/// 默认按彩色 emoji 显示的字符（Unicode Emoji_Presentation）。
fn is_emoji_presentation(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FBFF
            | 0x231A..=0x231B | 0x2328 | 0x23CF | 0x23E9..=0x23EA | 0x23ED..=0x23EF | 0x23F1..=0x23F3 | 0x23F8..=0x23FA
            | 0x25FD..=0x25FE | 0x2614..=0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB
            | 0x26BD..=0x26BE | 0x26C4..=0x26C5 | 0x26C8 | 0x26CE..=0x26CF | 0x26D1 | 0x26D3..=0x26D4 | 0x26E9..=0x26EA
            | 0x26F0..=0x26F5 | 0x26F7..=0x26FA | 0x26FD
            | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797
            | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55
            | 0x3030 | 0x303D | 0x3297 | 0x3299)
}

/// 文本里哪些片段要走 emoji 字体。
/// 覆盖：默认 emoji 呈现的字符；带变体选择符 U+FE0F（强制 emoji 呈现）的符号；
/// emoji 之间的零宽连接符与按键符号（组成复合 emoji）。
fn emoji_spans(text: &str) -> Vec<(Range<usize>, bool)> {
    if !text.chars().any(|c| char::from_u32(0xFE0F) == Some(c) || is_emoji_presentation(c)) {
        return vec![(0..text.len(), false)];
    }
    const VS16: char = '\u{FE0F}';
    const ZWJ: char = '\u{200D}';
    const KEYCAP: char = '\u{20E3}';
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut flags: Vec<bool> = Vec::with_capacity(chars.len());
    for (ix, &(_, c)) in chars.iter().enumerate() {
        let next = chars.get(ix + 1).map(|(_, c)| *c);
        // 后面紧跟 VS16 的普通符号（如 ⚠️ ☑️）要和 VS16 留在同一个字体里
        let forced = c as u32 >= 0x2000 && next == Some(VS16) && !is_emoji_presentation(c);
        let joiner = (c == ZWJ || c == KEYCAP) && flags.last() == Some(&true);
        flags.push(is_emoji_presentation(c) || c == VS16 || forced || joiner);
    }
    let mut spans = Vec::new();
    let mut start = 0;
    let mut cur = flags[0];
    for ix in 1..chars.len() {
        if flags[ix] != cur {
            spans.push((start..chars[ix].0, cur));
            start = chars[ix].0;
            cur = flags[ix];
        }
    }
    spans.push((start..text.len(), cur));
    spans
}

/// 把一段文本追加成 run：emoji 片段换成 emoji 字体，其余用 `template` 的样式；能并就并。
///
/// gpui 在 Linux 上遇到正文字体没有的字符会做全系统字体回退，把几百个字体文件全部映射进进程，
/// 一个 emoji 就让内存多占一百多 MB。emoji 显式指定字体就不走这条回退。
fn push_text_run(runs: &mut Vec<TextRun>, text: &str, template: TextRun, emoji_font: Option<SharedString>) {
    let mut spans: Vec<(Range<usize>, bool)> = vec![(0..text.len(), false)];
    if emoji_font.is_some() {
        spans = emoji_spans(text);
    }
    for (range, is_emoji) in spans {
        let mut run = TextRun { len: range.len(), font: template.font.clone(), ..template.clone() };
        if is_emoji {
            run.font.family = emoji_font.clone().unwrap();
        }
        if let Some(last) = runs.last_mut() {
            if last.font == run.font
                && last.color == run.color
                && last.background_color == run.background_color
                && last.underline == run.underline
                && last.strikethrough == run.strikethrough
            {
                last.len += run.len;
                continue;
            }
        }
        runs.push(run);
    }
}

pub fn plain_runs(text: &str, font: Font, color: Hsla, theme: &Theme) -> Vec<TextRun> {
    let mut runs = Vec::new();
    push_text_run(&mut runs, text, TextRun {
        len: 0,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }, theme.emoji_font.clone());
    runs
}

/// 单一样式的纯文本元素：字号/行高/换行规则继承父元素，颜色和字体在这里给。
pub fn text_el(text: impl Into<SharedString>, font: Font, color: Hsla, theme: &Theme) -> AnyElement {
    let text = text.into();
    StyledText::new(text.clone()).with_runs(plain_runs(&text, font, color, theme)).into_any_element()
}

/// 状态栏/窗口标题里的文件名:有未保存的修改时带一个星号后缀。
pub fn status_file_label(label: &str, dirty: bool) -> String {
    if dirty { format!("{label}*") } else { label.to_string() }
}

/// 状态栏文件名的逐段样式:有未保存的修改时,dirty 星号和西文部分斜体,CJK 段保持正体
/// (cosmic-text 回退不到 CJK 斜体字形,会画成豆腐块,见 push_text);没有修改时全部正体。
fn status_label_styles(text: &str, dirty: bool) -> Vec<(Range<usize>, SegStyle)> {
    let mut styles: Vec<(Range<usize>, SegStyle)> = Vec::new();
    if !dirty {
        styles.push((0..text.len(), base_style()));
        return styles;
    }
    let italic = SegStyle { italic: true, ..base_style() };
    let mut pos = 0;
    for (range, cjk) in cjk_pieces(text) {
        if range.start > pos {
            styles.push((pos..range.start, base_style()));
        }
        styles.push((range.clone(), if cjk { base_style() } else { italic.clone() }));
        pos = range.end;
    }
    if pos < text.len() {
        styles.push((pos..text.len(), base_style()));
    }
    styles
}

/// 状态栏文件名:有未保存的修改时斜体并带星号。
pub fn status_label_el(label: &str, dirty: bool, color: Hsla, theme: &Theme) -> AnyElement {
    let text = status_file_label(label, dirty);
    let runs = build_runs(&text, &status_label_styles(&text, dirty), theme, color, &[]);
    StyledText::new(text).with_runs(runs).into_any_element()
}

/// 锚点/标题的归一化键：只留字母和数字，转小写。
/// `#2.网络架构` 对应标题 `2. 网络架构`，GitHub/Obsidian 式的 `#二级标题-甲` 对应 `二级标题 甲`。
fn anchor_key(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// 在目录里查找锚点对应的标题条目。
/// 匹配顺序：归一化精确匹配 → 后缀匹配（锚点省略了 "1. " 这类编号前缀时仍能命中）。
fn find_toc_by_anchor(toc: &[crate::markdown::TocEntry], anchor: &str) -> Option<usize> {
    let key = anchor_key(anchor);
    if key.is_empty() {
        return None;
    }
    if let Some(entry) = toc.iter().find(|entry| anchor_key(&entry.text) == key) {
        return Some(entry.block_ix);
    }
    toc.iter()
        .find(|entry| anchor_key(&entry.text).ends_with(&key))
        .map(|entry| entry.block_ix)
}

/// 目录行高:行高固定,才能不测量条目直接算出可见范围。
pub const TOC_ROW_H: f32 = 28.0;

/// 横向滚动容器的状态:句柄 + 滑块拖拽状态(代码块、目录共用)。
/// 滚动偏移存在句柄里,每帧必须复用同一个,否则滚过的位置会在下一帧被重置。
#[derive(Clone)]
pub struct HScrollState {
    pub handle: ScrollHandle,
    pub drag: HScrollDrag,
}

impl HScrollState {
    pub fn new() -> Self {
        Self { handle: ScrollHandle::new(), drag: Rc::new(Cell::new(None)) }
    }
}

/// 代码块的横向滚动状态(块索引 → 状态)。换文档时清空。
pub type CodeScrolls = Rc<RefCell<std::collections::HashMap<usize, HScrollState>>>;

/// 跳转到章节:文档滚到该标题,目录高亮并把它滚进视野。
/// 目录点击与文内锚点链接共用,两条路径的高亮/滚动表现保持一致。
pub fn jump_to_heading(
    toc: &[crate::markdown::TocEntry],
    block_ix: usize,
    doc_list: &gpui::ListState,
    toc_list: &gpui::ListState,
    active_cell: &Rc<Cell<Option<usize>>>,
) {
    doc_list.scroll_to(gpui::ListOffset { item_ix: block_ix, offset_in_item: px(0.) });
    active_cell.set(Some(block_ix));
    if let Some(toc_ix) = toc.iter().position(|entry| entry.block_ix == block_ix) {
        reveal_toc_item(toc_list, toc_ix);
    }
}

/// 按视口顶部的条目算出它所在的章节并更新高亮(变化时把该行滚进目录视野)。
/// 返回高亮是否有变化。
pub fn update_active_heading(
    toc: &[crate::markdown::TocEntry],
    top_ix: usize,
    active_cell: &Rc<Cell<Option<usize>>>,
    toc_list: &gpui::ListState,
) -> bool {
    // block_ix 升序:二分找最后一个 ≤ 视口顶的标题,滚动中每帧都跑这里
    let active = (!toc.is_empty())
        .then(|| toc.partition_point(|entry| entry.block_ix <= top_ix))
        .filter(|ix| *ix > 0)
        .and_then(|ix| toc.get(ix - 1))
        .map(|entry| entry.block_ix);
    if active_cell.get() == active {
        return false;
    }
    active_cell.set(active);
    if let Some(toc_ix) = active.and_then(|active| toc.iter().position(|entry| entry.block_ix == active))
    {
        reveal_toc_item(toc_list, toc_ix);
    }
    true
}

/// 让目录的第 `toc_ix` 行进入视野。可见范围由行高直接算出
/// (gpui 的 scroll_to_reveal_item 对尚未测量的行算不出位置,大文档会失效)。
/// 只在目标行落到可见范围之外时才滚动,并各留一行余量。
pub fn reveal_toc_item(toc_list: &gpui::ListState, toc_ix: usize) {
    let viewport_h = f32::from(toc_list.viewport_bounds().size.height);
    if viewport_h <= 0.0 {
        return;
    }
    let visible = ((viewport_h - 16.0) / TOC_ROW_H).floor().max(1.0) as usize;
    let top = toc_list.logical_scroll_top().item_ix;
    let target = if toc_ix < top {
        toc_ix.saturating_sub(1)
    } else if toc_ix + 1 >= top + visible {
        toc_ix + 2 - visible
    } else {
        return;
    };
    toc_list.scroll_to(gpui::ListOffset { item_ix: target, offset_in_item: px(0.) });
}

/// 选区切点向下吸附到 UTF-8 字符边界（防御非对齐输入，真实选区来自片段边界）。
fn snap_down(text: &str, mut ix: usize) -> usize {
    while ix > 0 && !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

fn snap_up(text: &str, mut ix: usize, max: usize) -> usize {
    while ix < max && !text.is_char_boundary(ix) {
        ix += 1;
    }
    ix
}

// ─────────────────────────── 可选中文本 ───────────────────────────

/// 拖选手势状态,由视图持有、跨帧共享。
#[derive(Default)]
pub struct DragSelect {
    /// 左键是否在正文上按下中。
    pub mouse_down: Cell<bool>,
    /// 按下锚点 (块 id, 字节偏移)。
    pub anchor: Cell<Option<(usize, usize)>>,
    /// 本次手势已产生拖选:松手时不再按单击处理。
    pub dragged: Cell<bool>,
}

pub type DragSelectState = Rc<DragSelect>;

/// 文本元素上报的指针事件。
enum TextPointer {
    /// 左键在文本上按下:`(字节偏移)`。
    Down(usize),
    /// 指针移动;落在段落外时由本块钳制到最近的行首/行尾。
    Move(Point<Pixels>),
    /// 左键抬起(任意位置)。
    Up(Point<Pixels>),
}

type PointerHandler = Rc<dyn Fn(TextPointer, &TextLayout, &mut Window, &mut App)>;

/// 指针位置 → 字节偏移;落在字符边界之外(段落上/下方)时取最近的行首/行尾。
pub fn index_at(layout: &TextLayout, position: Point<Pixels>) -> usize {
    layout.index_for_position(position).unwrap_or_else(|ix| ix)
}

/// 光标在文字里的显示位置(窗口坐标)。字节落在折行边界上时默认位置是上一行行尾,
/// `at_wrap_start` 为 true 时改到下一行行首;不是折行边界(比如硬行行首)时不变。
fn caret_point(layout: &TextLayout, index: usize, at_wrap_start: bool) -> Option<Point<Pixels>> {
    let p = layout.position_for_index(index)?;
    if !at_wrap_start {
        return Some(p);
    }
    // 下一个字节画在下一行:这个位置正是折行边界(全文末尾没有下一个字节,自然不是)
    match layout.position_for_index(index + 1) {
        Some(next) if f32::from(next.y - p.y) > f32::from(layout.line_height()) / 2.0 => {
            Some(point(layout.bounds().origin.x, next.y))
        }
        _ => Some(p),
    }
}

/// 激活块里的光标:它在显示文本(源码形态)里的位置 + 与视图共享的两个格子。
#[derive(Clone)]
struct LiveCaret {
    /// 光标在本元素显示文本里的字节偏移。
    rel: usize,
    /// 光标正好落在折行边界上时:true 画在下一行行首,false 画在上一行行尾。
    at_wrap_start: bool,
    /// 最近一帧光标的屏幕矩形(IME 候选窗定位用)。
    rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// 置位后的下一帧把光标滚进视野。
    reveal: Rc<Cell<bool>>,
}

/// 阅读态的指针交互状态(编辑模式下不装)。多个代码行共享同一份(Rc 闭包)。
#[derive(Clone)]
struct Reader {
    /// 本块含链接时记录 (块 id, 悬停状态):悬停在链接上显示手型,其余位置是竖线。
    link_hover: Option<(usize, Rc<Cell<Option<usize>>>)>,
    link_ranges: Vec<Range<usize>>,
    on_pointer: PointerHandler,
}

/// 文档里的一段文本:布局与绘制委托 StyledText。
/// 不用 gpui 的 InteractiveText——它只要注册了 on_click 就把指针强制成手型,
/// 而且指针每跨一个字符就 notify 整个视图。
/// 阅读态(`reader` 有值)自己接管指针:拖选、单击选片段、双击选整段、点链接;
/// 编辑态只登记几何信息,鼠标命中由视图侧统一处理;光标所在的块另外画光标。
struct DocText {
    id: ElementId,
    text: StyledText,
    view_id: gpui::EntityId,
    /// 所在的顶层块(几何登记按它归组)。
    block_ix: usize,
    map: TextMap,
    links: std::sync::Arc<Vec<(Range<usize>, String)>>,
    reader: Option<Box<Reader>>,
    caret: Option<LiveCaret>,
    caret_color: Option<Hsla>,
    geoms: Option<Geoms>,
    /// 顶层表格的单元格位置（行, 列）。
    cell: Option<CellPos>,
    /// 排好版的行内公式：画在各自占位所在的那一行上。
    math: MathOverlay,
}

/// 文本元素里的行内公式覆盖层。
#[derive(Default)]
struct MathOverlay {
    slots: Vec<MathSlot>,
    font: Option<MathFont>,
    /// 这段文字的字号（px）：公式按它缩放。
    size: f32,
    color: Hsla,
    /// 登记每条公式在这一帧的屏幕位置（右键"复制 LaTeX"用）。
    hits: Option<MathHits>,
}

/// 占位在版面上占的一段：矩形、公式里与这段左边缘对齐的横坐标（px）、
/// 取这一行的行高与升降部用的行内下标。
struct SlotPiece {
    rect: Bounds<Pixels>,
    offset: Pixels,
    index: usize,
}

/// 占位在版面上占的各段。放不进一行的剩余宽度时整个挪到下一行；比一整行还宽时被硬折，每行一段。
/// gpui 把折行点上的下标算在上一行行尾，所以逐个下标看它实际落在哪一行，折行点上的那一个字归下一行。
fn slot_pieces(layout: &TextLayout, range: &Range<usize>) -> Option<Vec<SlotPiece>> {
    let line_height = layout.line_height();
    let line_origin_x = layout.bounds().origin.x;
    let first = layout.position_for_index(range.start)?;
    let mut pieces = Vec::new();
    let (mut x0, mut y, mut x1) = (first.x, first.y, first.x);
    let (mut offset, mut index) = (px(0.), range.start);
    for i in range.start + 1..=range.end {
        let at = layout.position_for_index(i)?;
        if at.y != y {
            if x1 > x0 {
                pieces.push(SlotPiece {
                    rect: Bounds::new(point(x0, y), size(x1 - x0, line_height)),
                    offset,
                    index,
                });
                offset += x1 - x0;
            }
            (y, x0, index) = (at.y, line_origin_x, i);
        }
        x1 = at.x;
    }
    if x1 > x0 {
        pieces.push(SlotPiece { rect: Bounds::new(point(x0, y), size(x1 - x0, line_height)), offset, index });
    }
    (!pieces.is_empty()).then_some(pieces)
}

impl MathOverlay {
    /// 把公式画在占位上。占位的起点给出所在行的行首与行顶，基线按 gpui 的规则从行框里算：
    /// 行内空隙上下均分，基线在上半段之下。占位被折成几段时每段画公式里对应的那一段。
    fn paint(&self, layout: &TextLayout, window: &mut Window, cx: &mut App) {
        let Some(font) = &self.font else { return };
        let line_height = layout.line_height();
        for slot in &self.slots {
            let Some(pieces) = slot_pieces(layout, &slot.range) else { continue };
            let paint_size = self.size * slot.scale;
            // 被折成几段时，跨在折行点上的字形整个留在前一段，允许它伸出折行点这么多
            let overhang = px(paint_size * 1.5);
            let split = pieces.len() > 1;
            for piece in &pieces {
                let Some(line) = layout.line_layout_for_index(piece.index) else {
                    continue;
                };
                let baseline = piece.rect.origin.y + (line_height - line.ascent() - line.descent()) / 2.0 + line.ascent();
                let origin = point(piece.rect.origin.x - piece.offset, baseline);
                let from = f32::from(piece.offset) / paint_size;
                let to = if split { (f32::from(piece.offset) + f32::from(piece.rect.size.width)) / paint_size } else { f32::INFINITY };
                let mut paint = |window: &mut Window| {
                    math::paint_part(&slot.formula, origin, paint_size, self.color, font, from..to, window, cx)
                };
                if split {
                    // 只按左右裁：行内公式可能比行框略深，上下不裁
                    let block = layout.bounds();
                    let mask = Bounds::new(
                        point(piece.rect.origin.x, block.top() - line_height),
                        size(piece.rect.size.width + overhang, block.size.height + 2.0 * line_height),
                    );
                    window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), paint);
                } else {
                    paint(window);
                }
            }
        }
    }
}

impl DocText {
    fn cursor(&self) -> CursorStyle {
        match self.reader.as_ref().and_then(|r| r.link_hover.as_ref()) {
            Some((block_ix, hovered)) if hovered.get() == Some(*block_ix) => CursorStyle::PointingHand,
            _ => CursorStyle::IBeam,
        }
    }
}

impl Element for DocText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        Element::request_layout(&mut self.text, None, None, window, cx)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        Element::prepaint(&mut self.text, None, None, bounds, state, window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let layout = self.text.layout().clone();

        if let Some(hits) = &self.math.hits {
            for slot in &self.math.slots {
                let src = slot.src.clone().unwrap_or(0..0);
                if let Some(pieces) = slot_pieces(&layout, &slot.range) {
                    hits.borrow_mut().extend(pieces.iter().map(|piece| MathHit { bounds: piece.rect, src: src.clone() }));
                }
            }
        }

        if let Some(geoms) = &self.geoms {
            let mut geoms = geoms.borrow_mut();
            // 列表为把光标滚进视野会在同一帧里重排一次,同一元素会被预绘制两遍:只留最后一次
            geoms.retain(|g| g.id != self.id);
            geoms.push(TextGeom {
                id: self.id.clone(),
                block_ix: self.block_ix,
                bounds,
                layout: layout.clone(),
                map: self.map.clone(),
                links: self.links.clone(),
                cell: self.cell,
            });
        }

        if let Some(caret) = self.caret.clone() {
            // position_for_index 给的已是窗口坐标
            let rect = caret_point(&layout, caret.rel, caret.at_wrap_start).map(|p| {
                let pad = px(3.0);
                Bounds::new(
                    point(p.x, p.y + pad),
                    size(px(2.0), (layout.line_height() - pad - pad).max(px(8.0))),
                )
            });
            caret.rect.set(rect);
            // 只在光标刚移动过的那一帧请求滚动,平时用户滚走了不会被拽回来
            if let Some(rect) = rect.filter(|_| caret.reveal.replace(false)) {
                window.request_autoscroll(rect);
            }
        }
        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.text.layout().clone();
        let hitbox = hitbox.clone();
        window.set_cursor_style(self.cursor(), &hitbox);

        if let Some(reader) = &self.reader {
            // 按下:只在文本上按下时锚定(字节位置取自真实排版结果)
            window.on_mouse_event({
                let layout = layout.clone();
                let hitbox = hitbox.clone();
                let on_pointer = reader.on_pointer.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && hitbox.is_hovered(window)
                    {
                        let byte = index_at(&layout, event.position);
                        on_pointer(TextPointer::Down(byte), &layout, window, cx);
                    }
                }
            });
            // 移动:不限定悬停,拖出段落边界时钳制到段首/段尾
            window.on_mouse_event({
                let layout = layout.clone();
                let hitbox = hitbox.clone();
                let on_pointer = reader.on_pointer.clone();
                let link_hover = reader.link_hover.clone();
                let link_ranges = reader.link_ranges.clone();
                let view_id = self.view_id;
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    // 含链接的文本块都挂了全局移动监听:悬停状态是共享的一个格子,
                    // 每块只更新"指针在自己块上"的结果,离开时只清掉自己设的值,不能清别人的。
                    if let Some((block_ix, hovered)) = &link_hover {
                        let current = hovered.get();
                        if hitbox.is_hovered(window) {
                            let byte = index_at(&layout, event.position);
                            let now = link_ranges.iter().any(|r| r.contains(&byte)).then_some(*block_ix);
                            if current != now {
                                hovered.set(now);
                                cx.notify(view_id);
                            }
                        } else if current == Some(*block_ix) {
                            hovered.set(None);
                            cx.notify(view_id);
                        }
                    }
                    on_pointer(TextPointer::Move(event.position), &layout, window, cx);
                }
            });
            // 抬起:全局监听,拖到段落外松手也能结束手势
            window.on_mouse_event({
                let layout = layout.clone();
                let on_pointer = reader.on_pointer.clone();
                move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                        on_pointer(TextPointer::Up(event.position), &layout, window, cx);
                    }
                }
            });
        }

        Element::paint(&mut self.text, None, None, bounds, state, &mut (), window, cx);
        if !self.math.slots.is_empty() {
            self.math.paint(&layout, window, cx);
        }

        // 光标画在文字之上;窗口失焦时不显示
        if let (Some(color), Some(rect)) = (self.caret_color, self.caret.as_ref().and_then(|c| c.rect.get()))
            && window.is_window_active()
        {
            window.paint_quad(fill(rect, color));
        }
    }
}

/// `text` 是选中的显示文字（行内公式已经换成线性文本）。
fn set_selection(selection: &SelectionState, block_ix: usize, start: usize, end: usize, text: String) {
    *selection.borrow_mut() = Some(Selection::Inline { block_ix, start, end, text });
}

fn copy_to_clipboard(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

/// 渲染一段可选中的富文本(段落/标题/单元格)。`block_ix` 是阅读态选区的身份标识,
/// `top_ix` 是所在顶层块的下标(编辑态的鼠标命中与选区按它归组),
/// `cell` 是顶层表格单元格的位置(编辑态按格落光标)。
/// 排好版的行内公式在显示文本里是一段透明占位，绘制时把公式画在占位所在的那一行上。
#[allow(clippy::too_many_arguments)]
fn selectable_block(
    id: impl Into<ElementId>,
    block_ix: usize,
    cell: Option<CellPos>,
    top_ix: usize,
    inlines: &[Inline],
    theme: &Theme,
    base_color: Hsla,
    font_size: f32,
    line_h: f32,
    opts: &RenderOptions,
) -> AnyElement {
    let flattened = Arc::new(flatten_inlines_with_math(inlines, theme, &opts.inline_math));
    let map = TextMap::Mapped {
        base: opts.ranges.get(top_ix).map_or(0, |r| r.start),
        entries: std::sync::Arc::new(flattened.map.clone()),
        snap: std::sync::Arc::new(flattened.snap.clone()),
    };
    // 编辑态:编辑器选区(源码范围)落在这一段里的部分;阅读态:阅读选区(显示范围)
    let mut selections: Vec<Range<usize>> = Vec::new();
    if opts.editing {
        if let Some(sel) = &opts.edit_selection {
            selections = map.display_ranges(sel, &flattened.text);
        }
    } else if let Some(range) = opts.selection.borrow().as_ref().and_then(|sel| match sel {
        Selection::Inline { block_ix: ix, start, end, .. } if *ix == block_ix => Some(*start..*end),
        _ => None,
    }) {
        selections.push(range);
    }
    let (matches, current) = display_search(
        &opts.search,
        &map,
        &flattened.text,
        opts.ranges.get(top_ix).unwrap_or(0..0),
    );
    let runs = build_runs_marked(&flattened.text, &flattened.runs, theme, base_color, &selections, &matches, &current);
    let styled = StyledText::new(flattened.text.clone()).with_runs(runs);

    let reader = (!opts.editing).then(|| {
        let flattened = flattened.clone();
        let segments = flattened.segments.clone();
        let links = flattened.links.clone();
        let link_ranges: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
        let has_links = !links.is_empty();
        let selection = opts.selection.clone();
        let last_click = opts.last_click.clone();
        let toc = opts.toc.clone();
        let list_state = opts.list_state.clone();
        let toc_list_state = opts.toc_list_state.clone();
        let active_block_ix = opts.active_block_ix.clone();
        let drag = opts.drag.clone();
        let view_id = opts.view_id;

        let on_pointer: PointerHandler = Rc::new(move |pointer, layout, _window, cx| {
            match pointer {
                TextPointer::Down(byte) => {
                    drag.mouse_down.set(true);
                    drag.dragged.set(false);
                    drag.anchor.set(Some((block_ix, byte)));
                }
                TextPointer::Move(position) => {
                    let Some((anchor_ix, anchor_byte)) = drag.anchor.get() else { return };
                    if !drag.mouse_down.get() || anchor_ix != block_ix {
                        return;
                    }
                    let byte = index_at(layout, position);
                    let (start, end) = if anchor_byte <= byte { (anchor_byte, byte) } else { (byte, anchor_byte) };
                    if start != end {
                        set_selection(&selection, block_ix, start, end, flattened.selected_text(start, end));
                        drag.dragged.set(true);
                        cx.notify(view_id);
                    }
                }
                TextPointer::Up(position) => {
                    if !drag.mouse_down.get() {
                        return;
                    }
                    let Some((anchor_ix, anchor_byte)) = drag.anchor.get() else { return };
                    // 手势由锚点所在块收尾;其它文本块收到同一个抬起事件时到此为止
                    if anchor_ix != block_ix {
                        return;
                    }
                    drag.mouse_down.set(false);
                    drag.anchor.set(None);
                    if drag.dragged.replace(false) {
                        if let Some(Selection::Inline { text, .. }) = selection.borrow().as_ref() {
                            copy_to_clipboard(text, cx);
                        }
                        cx.notify(view_id);
                        return;
                    }
                    // 抬起位置与锚点不同(中间没有移动事件):按拖选处理
                    let byte = index_at(layout, position);
                    if byte != anchor_byte {
                        let (start, end) = (anchor_byte.min(byte), anchor_byte.max(byte));
                        set_selection(&selection, block_ix, start, end, flattened.selected_text(start, end));
                        if let Some(Selection::Inline { text, .. }) = selection.borrow().as_ref() {
                            copy_to_clipboard(text, cx);
                        }
                        cx.notify(view_id);
                        return;
                    }
                    // 短行右侧空白处的位置会钳制到文本末尾:按最后一个字符处理
                    let byte = byte.min(flattened.text.len().saturating_sub(1));
                    handle_click(
                        byte,
                        block_ix,
                        &segments,
                        &links,
                        &flattened,
                        &last_click,
                        &selection,
                        &crate::markdown::toc_read(&toc),
                        &list_state,
                        &toc_list_state,
                        &active_block_ix,
                        cx,
                    );
                    cx.notify(view_id);
                }
            }
        });

        Box::new(Reader {
            link_hover: has_links.then(|| (block_ix, opts.link_hover.clone())),
            link_ranges,
            on_pointer,
        })
    });

    div()
        .text_size(px(font_size))
        .line_height(relative(line_h))
        .cursor(CursorStyle::IBeam)
        .child(DocText {
            id: id.into(),
            text: styled,
            view_id: opts.view_id,
            block_ix: top_ix,
            map,
            links: std::sync::Arc::new(flattened.links.clone()),
            reader,
            caret: None,
            caret_color: None,
            geoms: Some(opts.geoms.clone()),
            cell,
            math: MathOverlay {
                slots: flattened.math.clone(),
                font: opts.math_font.clone(),
                size: font_size,
                color: base_color,
                hits: Some(opts.math_hits.clone()),
            },
        })
        .into_any_element()
}

/// 松手时的单击语义(没有发生拖选):双击选中整段并复制;单击富文本片段选中该片段;
/// 单击链接跳转(文档内锚点滚动定位);其余情况清除选区。
#[allow(clippy::too_many_arguments)]
fn handle_click(
    byte: usize,
    block_ix: usize,
    segments: &[Segment],
    links: &[(Range<usize>, String)],
    flattened: &Flattened,
    last_click: &LastClick,
    selection: &SelectionState,
    toc: &[crate::markdown::TocEntry],
    list_state: &gpui::ListState,
    toc_list_state: &gpui::ListState,
    active_block_ix: &Rc<Cell<Option<usize>>>,
    cx: &mut App,
) {
    let now = std::time::Instant::now();
    let seg_ix = segments.iter().position(|seg| seg.range.contains(&byte));
    let is_double = match seg_ix {
        Some(seg_ix) => {
            let mut last = last_click.borrow_mut();
            let double = matches!(
                last.as_ref(),
                Some((time, block, seg))
                    if *block == block_ix && *seg == seg_ix
                        && now.duration_since(*time).as_millis() < DOUBLE_CLICK_MILLIS
            );
            *last = Some((now, block_ix, seg_ix));
            double
        }
        None => false,
    };
    if is_double {
        let end = flattened.text.len();
        if end > 0 {
            set_selection(selection, block_ix, 0, end, flattened.selected_text(0, end));
            if let Some(Selection::Inline { text, .. }) = selection.borrow().as_ref() {
                copy_to_clipboard(text, cx);
            }
        }
        return;
    }
    if let Some(segment) = seg_ix.and_then(|ix| segments.get(ix))
        && segment.kind.selectable_on_click()
    {
        let (start, end) = (segment.range.start, segment.range.end);
        set_selection(selection, block_ix, start, end, flattened.selected_text(start, end));
        return;
    }
    let link = links.iter().find(|(range, _)| range.contains(&byte)).map(|(_, url)| url.clone());
    selection.borrow_mut().take();
    if let Some(url) = link {
        follow_link(toc, &url, list_state, toc_list_state, active_block_ix);
    }
}

/// 打开一个链接:文档内锚点 `#标题` 滚动定位到对应章节,其余交给系统打开。
pub fn follow_link(
    toc: &[crate::markdown::TocEntry],
    url: &str,
    list_state: &gpui::ListState,
    toc_list_state: &gpui::ListState,
    active_block_ix: &Rc<Cell<Option<usize>>>,
) {
    if let Some(anchor) = url.strip_prefix('#') {
        if let Some(target_ix) = find_toc_by_anchor(toc, anchor) {
            jump_to_heading(toc, target_ix, list_state, toc_list_state, active_block_ix);
        }
    } else {
        open_url(url);
    }
}

/// 用系统工具打开链接（Linux: xdg-open），不阻塞 UI 线程。
pub fn open_url(url: &str) {
    let url = url.to_string();
    std::thread::spawn(move || {
        #[cfg(target_os = "linux")]
        let _ = crate::spawn::command("xdg-open").arg(&url).spawn();
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(&url).spawn();
        #[cfg(target_os = "windows")]
        let _ = std::process::Command::new("cmd").args(["/C", "start", "", &url]).spawn();
    });
}

/// 基于真实字体整形的折行计数器:结果与绘制时的折行逐行一致。
/// 整形失败时退回字符宽度估算。
pub fn shaped_line_counter(
    theme: Theme,
    text_system: std::rc::Rc<gpui::WindowTextSystem>,
    math: InlineMath,
) -> impl Fn(&[Inline], f32, f32) -> f32 {
    move |inlines, font_px, width| {
        let flattened = flatten_inlines_with_math(inlines, &theme, &math);
        if flattened.text.is_empty() {
            return 1.0;
        }
        // 明显单行的短段落不必整形
        if let Some(lines) = crate::markdown::surely_unwrapped(inlines, font_px, width) {
            return lines;
        }
        let runs = build_runs(&flattened.text, &flattened.runs, &theme, theme.text, &[]);
        let shaped = text_system.shape_text(
            flattened.text.clone().into(),
            px(font_px),
            &runs,
            Some(px(width.max(1.0))),
            None,
        );
        match shaped {
            // shape_text 每个硬行给一项,折行后的行数要数它里面的折行边界
            Ok(lines) if !lines.is_empty() => {
                lines.iter().map(|l| (l.wrap_boundaries().len() + 1) as f32).sum()
            }
            _ => crate::markdown::est_line_count(inlines, font_px, width),
        }
    }
}

// ─────────────────────────── 块级：文档树 → 元素 ───────────────────────────

/// 渲染上下文:决定文字颜色、块间距与嵌套块的 id。
#[derive(Clone)]
struct RenderCtx {
    quote_depth: usize,
    /// 在引用/列表项内部:块自己不留下边距,间距由后一块的上边距提供。
    in_container: bool,
    /// 所在容器里的第一个块(无上边距)。
    first: bool,
    /// 上一个兄弟块自带下边距(顶层块之间)。
    prev_gap: bool,
    /// 父列表是紧列表:嵌套列表与上一段之间只留很小的间距。
    tight_parent: bool,
    /// 嵌套块 id 在同一个顶层块内自增(只取决于本块结构,跨帧稳定)。
    id_seed: Rc<Cell<u32>>,
    top_ix: usize,
    /// 文档最后一块的额外下边距(文末留一屏空白,最后一个章节也能滚到视口顶部)。
    tail: f32,
}

impl RenderCtx {
    fn top(top_ix: usize) -> Self {
        Self {
            quote_depth: 0,
            in_container: false,
            first: top_ix == 0,
            prev_gap: top_ix > 0,
            tight_parent: false,
            id_seed: Rc::new(Cell::new(0)),
            top_ix,
            tail: 0.0,
        }
    }

    /// 顶层最后一块:下边距追加文末留白。
    fn last(top_ix: usize, tail: f32) -> Self {
        Self { tail, ..Self::top(top_ix) }
    }

    fn nested_id(&self) -> usize {
        let next = self.id_seed.get();
        self.id_seed.set(next + 1);
        10_000_000 + self.top_ix * 1_000_000 + next as usize
    }

    /// 容器(引用/列表项)内第 `ix` 个块的上下文。
    fn child(&self, ix: usize, quote_depth: usize, tight_parent: bool) -> Self {
        Self {
            quote_depth,
            in_container: true,
            first: ix == 0,
            prev_gap: false,
            tight_parent,
            id_seed: self.id_seed.clone(),
            top_ix: self.top_ix,
            tail: 0.0,
        }
    }
}

/// 块与相邻块之间的留白 (上方, 下方)。普通块上方 0、下方一个块间距(与 GitHub/Obsidian 一致);
/// 标题/分隔线需要的额外留白记在 `space_above` 里:上一个兄弟块已经留了块间距,
/// 这里只补差额;容器内的块不留自己的下方留白,间距由后一块的上方留白提供。
fn spacing(ctx: &RenderCtx, m: &Metrics, space_above: f32, space_below: f32) -> (f32, f32) {
    let above = if ctx.first {
        0.0
    } else if ctx.prev_gap {
        (space_above - m.gap()).max(0.0)
    } else {
        space_above
    };
    let below = if ctx.in_container { 0.0 } else { space_below + ctx.tail };
    (above, below)
}

/// 普通块(非分隔线)的留白。
fn block_margins(ctx: &RenderCtx, m: &Metrics, space_above: f32) -> (f32, f32) {
    spacing(ctx, m, space_above, m.gap())
}

/// 按块类型给出它需要的上下留白。
fn block_spacing(block: &Block, m: &Metrics) -> (f32, f32) {
    match block {
        Block::Heading { level, .. } => block_space(m.heading_space_above(*level), m.gap()),
        Block::Rule => block_space(m.rule_space(), m.rule_space()),
        Block::List { tight, .. } => {
            block_space(if *tight { m.list_item_gap() } else { m.gap() }, m.gap())
        }
        _ => block_space(m.gap(), m.gap()),
    }
}

fn block_space(above: f32, below: f32) -> (f32, f32) {
    (above, below)
}

/// 把留白加到元素上(引用/列表项内部的块用外边距;顶层块的留白由条目包装层给出)。
fn with_spacing(el: gpui::Div, ctx: &RenderCtx, space: (f32, f32)) -> gpui::Div {
    if ctx.in_container {
        el.mt(px(space.0)).mb(px(space.1))
    } else {
        el
    }
}

/// 渲染参数:排版度量 + 主题相关的跨元素共享状态。
#[derive(Clone)]
pub struct RenderOptions {
    pub metrics: Metrics,
    pub selection: SelectionState,
    pub last_click: LastClick,
    /// 选中整个代码块时的块 id。
    pub selected_block_ix: Option<usize>,
    /// 渲染时捕获的视图 EntityId:鼠标事件回调里 window.current_view() 会 panic
    /// （只在绘制阶段有效），notify 必须用这里捕获的 id。
    pub view_id: gpui::EntityId,
    /// 文档里各图片的解析结果（地址 → 本地文件/缺失/网络），打开文档时算一次。
    pub image_kinds: std::sync::Arc<std::collections::HashMap<String, ImageKind>>,
    /// 已解码的图片位图（有上限的缓存）；绘制图片时在这里取，没有就登记解码请求。
    pub images: Rc<RefCell<ImageStore>>,
    /// 屏幕像素比：图片按 显示尺寸 × 像素比 解码。
    pub pixel_ratio: f32,
    /// mermaid 块的渲染状态(内容哈希 → 状态)。
    pub mermaid_states: Rc<RefCell<std::collections::HashMap<u64, MermaidState>>>,
    /// 请求后台渲染一段 mermaid 源码(视图派发到后台线程)。
    pub spawn_mermaid: Option<Rc<dyn Fn(String)>>,
    // ── 编辑模式(Obsidian Live Preview 的块级形态) ──
    /// 编辑模式开关:false 为纯阅读(保留阅读态的单击选中/双击复制/点链接)。
    pub editing: bool,
    /// 光标所在的顶层块(显示为源码形态);None 表示没有落下光标(刚打开、或点了别处)。
    pub live_block: Option<usize>,
    /// 光标所在的顶层表格单元格(行, 列):这一格按行内原文显示,表格其余部分照常渲染。
    pub live_cell: Option<CellPos>,
    /// 活动块、活动单元格显示所按的光标位置(全文源码字节偏移):显示范围延伸到哪一行、
    /// 光标画在哪儿都看它。拖选手势期间活动块冻结在按下时的块上,这里就是按下时的光标。
    pub cursor: usize,
    /// 上面这个光标正好在折行边界上时,归属下一行行首(true)还是上一行行尾(false)。
    pub caret_wrap_start: bool,
    /// 光标此刻亮还是暗(闪烁节拍);false 时光标不画。
    pub caret_on: bool,
    /// 编辑器选区(全文源码字节范围)。渲染态的块按"显示文本 ↔ 源码"的对应把它高亮出来。
    pub edit_selection: Option<Range<usize>>,
    /// 全文源码与各顶层块的源码区间:激活块按它切出自己的源码来显示。
    /// 共享只读的句柄,克隆不拷贝全文。
    pub source: crate::editor::SharedText,
    pub ranges: Arc<crate::markdown::RangeTable>,
    /// 最近一帧光标的屏幕矩形(IME 候选窗定位用)。
    /// 输入法组字中的预编辑区间(全文坐标):显示时加下划线。
    pub marked: Option<Range<usize>>,
    pub caret_rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// 置位后的下一帧把光标滚进视野。
    pub reveal_caret: Rc<Cell<bool>>,
    /// 本帧已绘制文本的几何登记表(鼠标位置 → 源码字节)。
    pub geoms: Geoms,
    /// 目录大纲（标题文本 → 块索引）：文档内锚点链接 `#标题` 的跳转目标表。
    pub toc: crate::markdown::TocHandle,
    /// 虚拟化列表状态：锚点跳转时执行滚动。
    pub list_state: gpui::ListState,
    /// 目录列表状态：锚点跳转后把目标行滚进目录视野。
    pub toc_list_state: gpui::ListState,
    /// 当前高亮的目录块索引：锚点跳转后同步高亮。
    pub active_block_ix: Rc<Cell<Option<usize>>>,
    /// 拖选手势状态(跨帧持久)。
    pub drag: DragSelectState,
    /// 指针悬停在链接上的块 id(该块显示手型指针)。
    pub link_hover: Rc<Cell<Option<usize>>>,
    /// 文末留白:追加到最后一个顶层块的下边距。
    pub tail_pad: f32,
    /// 代码块横向滚动句柄缓存。
    pub code_scrolls: CodeScrolls,
    /// 预览模式点击图片 → 请求放大（值是图片 url）。
    pub on_zoom_image: Option<Rc<dyn Fn(String)>>,
    /// 预览模式点击 Mermaid 图 → 请求放大（值是图表源码）。
    pub on_zoom_mermaid: Option<Rc<dyn Fn(String)>>,
    /// 文档内查找的高亮;查找栏没开或没有匹配时为空。
    pub search: SearchMarks,
    /// 公式的排版状态(缓存键 → 状态),渲染层与视图共享。
    pub math_states: Rc<RefCell<std::collections::HashMap<u64, MathState>>>,
    /// 请求后台排版一条公式(视图派发到后台线程);None 时公式一律按源码显示。
    pub queue_math: Option<Rc<dyn Fn(MathRequest)>>,
    /// 行内公式的来源（与折行计数用的是同一个，两边的占位才一致）。
    pub inline_math: InlineMath,
    /// 这一帧画出来的公式的位置（右键"复制 LaTeX"用）。
    pub math_hits: MathHits,
    /// 在 gpui 里绘制公式用的字体;没登记数学字体时为 None。
    pub math_font: Option<MathFont>,
    /// 公式显示成排版效果;false 时只显示源码。
    pub math_typeset: bool,
    /// 阅读区域的宽度(px):块级公式比它还宽时等比缩小。
    pub text_width: f32,
}

impl RenderOptions {
    /// 测试/自检用:不共享任何运行时状态。
    pub fn detached() -> Self {
        Self {
            metrics: Metrics::new(1.0),
            selection: Rc::new(RefCell::new(None)),
            last_click: Rc::new(RefCell::new(None)),
            selected_block_ix: None,
            view_id: gpui::EntityId::from(0u64),
            image_kinds: std::sync::Arc::new(std::collections::HashMap::new()),
            images: Rc::new(RefCell::new(ImageStore::new(crate::image::IMAGE_CACHE_BUDGET))),
            pixel_ratio: 1.0,
            mermaid_states: Rc::new(RefCell::new(std::collections::HashMap::new())),
            spawn_mermaid: None,
            editing: false,
            live_block: None,
            live_cell: None,
            cursor: 0,
            caret_wrap_start: false,
            caret_on: true,
            edit_selection: None,
            source: crate::editor::SharedText::from(""),
            ranges: Arc::new(crate::markdown::RangeTable::default()),
            marked: None,
            caret_rect: Rc::new(Cell::new(None)),
            reveal_caret: Rc::new(Cell::new(false)),
            geoms: Rc::new(RefCell::new(Vec::new())),
            toc: Default::default(),
            list_state: gpui::ListState::new(0, gpui::ListAlignment::Top, px(600.)),
            toc_list_state: gpui::ListState::new(0, gpui::ListAlignment::Top, px(600.)),
            active_block_ix: Rc::new(Cell::new(None)),
            drag: Rc::new(DragSelect::default()),
            link_hover: Rc::new(Cell::new(None)),
            tail_pad: 0.0,
            code_scrolls: Rc::new(RefCell::new(std::collections::HashMap::new())),
            on_zoom_image: None,
            on_zoom_mermaid: None,
            search: SearchMarks::default(),
            math_states: Rc::new(RefCell::new(std::collections::HashMap::new())),
            queue_math: None,
            inline_math: InlineMath::default(),
            math_hits: Rc::new(RefCell::new(Vec::new())),
            math_font: None,
            math_typeset: false,
            text_width: 0.0,
        }
    }
}

/// 渲染单个顶层块（虚拟化列表的条目渲染入口）。`blocks` 是按需解析的文档：取到哪块才
/// 解析哪块，没取到的块不占内存。
pub fn render_block_item(item_ix: usize, blocks: &Blocks, theme: &Theme, opts: &RenderOptions) -> AnyElement {
    let Some(block) = blocks.get(item_ix) else {
        return div().into_any_element();
    };
    let ctx = if item_ix + 1 == blocks.len() {
        RenderCtx::last(item_ix, opts.tail_pad)
    } else {
        RenderCtx::top(item_ix)
    };
    render_block(item_ix, blocks, &block, theme, ctx, opts)
}

/// 渲染整棵文档树为一个纵向 flex 列（测试/自检用）。
pub fn render_document(blocks: &[Block], theme: &Theme) -> gpui::Div {
    let opts = RenderOptions::detached();
    div().flex().flex_col().children(
        blocks
            .iter()
            .enumerate()
            .map(|(ix, block)| render_block(ix, &blocks, block, theme, RenderCtx::top(ix), &opts)),
    )
}

/// 顶层块的来源：按需解析的文档，或者一份现成的切片。渲染只按下标要块。
trait TopBlocks {
    fn block(&self, ix: usize) -> Option<std::sync::Arc<Block>>;
}

impl TopBlocks for Blocks {
    fn block(&self, ix: usize) -> Option<std::sync::Arc<Block>> {
        self.get(ix)
    }
}

impl TopBlocks for &[Block] {
    fn block(&self, ix: usize) -> Option<std::sync::Arc<Block>> {
        self.get(ix).cloned().map(std::sync::Arc::new)
    }
}

/// 渲染容器(引用/列表项)内的块:`quote_depth` 是引用嵌套深度,`tight_parent` 是父列表是否紧凑。
fn render_blocks(
    blocks: &[Block],
    theme: &Theme,
    ctx: &RenderCtx,
    quote_depth: usize,
    tight_parent: bool,
    opts: &RenderOptions,
) -> Vec<AnyElement> {
    blocks
        .iter()
        .enumerate()
        .map(|(ix, block)| {
            render_block(
                ctx.nested_id(),
                &std::slice::from_ref(block),
                block,
                theme,
                ctx.child(ix, quote_depth, tight_parent),
                opts,
            )
        })
        .collect()
}

/// 顶层块的统一宽度约束：阅读列 800px、窗口不足时收缩。
/// 列表条目自身不要包 flex 容器做居中、也不要用 margin 定位:list 测量条目时 flex 上下文的
/// 可用宽度与绘制不一致,文本折行数会算错,条目绘制超出测量槽位被下一项遮盖(文字重叠)。
fn top_level(el: gpui::Div) -> AnyElement {
    el.w(px(COLUMN_W)).max_w(relative(1.)).into_any_element()
}

/// 渲染图片：尺寸取自打开文档时读到的文件头（与高度表同一来源），
/// 异步解码完成也不改变条目高度。
fn render_image(url: &str, alt: &str, theme: &Theme, opts: &RenderOptions) -> AnyElement {
    let kind = opts.image_kinds.get(url).cloned().unwrap_or(ImageKind::Missing);
    match &kind {
        ImageKind::Remote | ImageKind::Missing => image_placeholder(
            &match kind {
                ImageKind::Remote => tr!("{}（网络图片，未下载：{}）", alt, url),
                _ => tr!("{}（未找到：{}）", alt, url),
            },
            theme,
            opts,
        )
        .into_any_element(),
        ImageKind::Local { path, .. } => {
            let (w, h) = kind.box_in(&opts.metrics).size(&opts.metrics);
            if is_svg(&path) {
                div()
                    .flex()
                    .justify_center()
                    .child(
                        gpui::svg()
                            .path(path.display().to_string())
                            .w(px(w))
                            .h(px(h))
                            .text_color(theme.text),
                    )
                    .into_any_element()
            } else {
                // 只用按显示尺寸解码好的位图：原图再大也不进内存。解码中或失败时占同样大的位置，
                // 条目高度与高度表一致
                let state = opts
                    .images
                    .borrow_mut()
                    .get_or_request(ImageKey::new(path, (w, h), opts.pixel_ratio));
                match state {
                    ImageState::Ready(bitmap) => {
                        let zoom = opts.on_zoom_image.clone();
                        let url = url.to_string();
                        let mut inner = img(bitmap)
                            .object_fit(gpui::ObjectFit::Contain)
                            .w(px(w))
                            .h(px(h))
                            .max_w(relative(1.));
                        let inner = match zoom {
                            Some(zoom) => inner
                                .id(("zoom-img", crate::mermaid::content_key(url.as_str())))
                                .cursor_pointer()
                                .on_click(move |_, _, _| zoom(url.clone()))
                                .into_any_element(),
                            None => inner.into_any_element(),
                        };
                        inner
                    }
                    ImageState::Failed(reason) => image_notice(
                        w,
                        h,
                        tr!("{}（图片无法显示：{}）", alt, reason),
                        theme,
                        opts,
                    ),
                    ImageState::Pending => {
                        image_notice(w, h, String::new(), theme, opts)
                    }
                }
            }
        }
    }
}

/// 图片位置的占位（解码中 / 解码失败）：与图片同宽高，不改变条目高度。
fn image_notice(w: f32, h: f32, text: String, theme: &Theme, opts: &RenderOptions) -> AnyElement {
    let m = opts.metrics;
    div()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .w(px(w))
        .h(px(h))
        .max_w(relative(1.))
        .rounded(px(6.))
        .bg(theme.code_bg)
        .border_1()
        .border_color(theme.border)
        .text_size(px(m.em(0.8125)))
        .line_height(px(m.image_note_line()))
        .text_color(theme.muted)
        .child(text_el(text, font(theme.body_font.clone()), theme.muted, theme))
        .into_any_element()
}

/// 图片说明框（网络图片 / 文件缺失）：单行，超高部分省略，高度与高度表一致。
fn image_placeholder(text: &str, theme: &Theme, opts: &RenderOptions) -> gpui::Div {
    let m = opts.metrics;
    div()
        .flex()
        .items_center()
        .px(px(m.em(0.875)))
        .py(px(m.image_note_pad_y()))
        .border_1()
        .border_color(theme.border)
        .rounded(px(6.))
        .text_size(px(m.em(0.8125)))
        .line_height(px(m.image_note_line()))
        .whitespace_nowrap()
        .truncate()
        .child(text_el(text.to_string(), font(theme.body_font.clone()), theme.muted, theme))
}

fn render_block(ix: usize, top: &dyn TopBlocks, block: &Block, theme: &Theme, ctx: RenderCtx, opts: &RenderOptions) -> AnyElement {
    // 编辑模式下光标所在的顶层块按源码形态显示(排版不变,文字换成源码原文);
    // 表格不走这条:它照常渲染,只把光标所在的格换成行内原文(见 render_table)
    let live = !ctx.in_container && opts.live_block == Some(ix) && !matches!(block, Block::Table { .. });
    // 列表/引用是"多行多块"的容器:整块切源码会把没在编辑的条目也变成源码(逐行 Live
    // Preview 的痛点),只把光标所在行换成源码,前后仍按阅读态渲染。其余块整块切。
    let el: gpui::AnyElement = if live && matches!(block, Block::List { .. } | Block::Quote(_)) {
        render_live_lines(ix, block, theme, &ctx, opts).into_any_element()
    } else if live {
        render_live_block(block, theme, opts).into_any_element()
    } else {
        match block {
            Block::Heading { level, inlines } => {
                render_heading(ix, *level, inlines, theme, &ctx, opts).into_any_element()
            }
            Block::Paragraph(inlines) if crate::markdown::display_math(inlines).is_some() => {
                render_math_block(ix, block, theme, &ctx, opts)
            }
            Block::Paragraph(inlines) => render_paragraph(ix, inlines, theme, &ctx, opts).into_any_element(),
            Block::Code { lang, lines } => {
                let lang_str = lang.as_deref().unwrap_or("");
                if opts.spawn_mermaid.is_some() && mermaid::is_mermaid_lang(lang_str) {
                    return render_mermaid_block(&lines.join("\n"), theme, opts);
                }
                render_code(ix, lang_str, lines, theme, &ctx, opts).into_any_element()
            }
            Block::FootnoteDefinition { .. } => {
                // 连续的脚注定义合并成一个汇总区；只有第一条渲染，后续块跳过
                if ix > 0 && matches!(top.block(ix - 1).as_deref(), Some(Block::FootnoteDefinition { .. })) {
                    div().into_any_element()
                } else {
                    render_footnote_section(ix, top, theme, &ctx, opts).into_any_element()
                }
            }
            Block::Math(_) => render_math_block(ix, block, theme, &ctx, opts),
            Block::Quote(blocks) => render_quote(blocks, theme, &ctx, opts).into_any_element(),
            Block::Callout { kind, title, body } => {
                render_callout(kind, title, body, theme, &ctx, opts).into_any_element()
            }
            Block::List { ordered, start, tight, items } => {
                render_list(*ordered, *start, *tight, items, theme, &ctx, opts).into_any_element()
            }
            Block::Table { header, rows, cells } => {
                // 光标在表格里:表格照常渲染,只把光标所在的格换成行内原文
                render_table(header, rows, cells, theme, &ctx, opts).into_any_element()
            }
            Block::Rule => render_rule(theme, &ctx, opts).into_any_element(),
            Block::RawHtml(source) => render_raw_html(source, theme, &ctx, opts).into_any_element(),
        }
    };
    if ctx.in_container {
        return el;
    }
    // 虚拟化列表按条目自身尺寸堆叠,条目根元素的 margin 不占位:顶层块的留白
    // 由这层包装的 padding 提供。包装层只做纵向留白与限宽,不参与折行。
    let (above, below) = spacing(&ctx, &opts.metrics, block_spacing(block, &opts.metrics).0, block_spacing(block, &opts.metrics).1);
    top_level(div().pt(px(above)).pb(px(below)).child(el))
}

enum Part {
    Text(Vec<Inline>),
    Image { alt: String, url: String },
}

/// 段落:纯文本直接渲染;含图片时图片独占固定槽位,其余内容按连续文本段,段间距 gap。
/// 块级公式:排出来的逐字形绘制,居中,高度 = 基线以上 + 基线以下;还没排出来时先按源码显示;
/// 排不出来时源码下面加一行原因。高度与高度表是同一种算法(见 `paragraph_height`)。
fn render_math_block(ix: usize, block: &Block, theme: &Theme, ctx: &RenderCtx, opts: &RenderOptions) -> AnyElement {
    let m = opts.metrics;
    // 两种入口:只由一条 `$$…$$` 组成的段落(带源码区间),或解析后拆出来的公式块
    let (text, inlines) = match block {
        Block::Paragraph(inlines) => match crate::markdown::display_math(inlines) {
            Some(text) => (text.clone(), inlines.to_vec()),
            None => return render_paragraph(ix, inlines, theme, ctx, opts).into_any_element(),
        },
        Block::Math(text) => (text.clone(), vec![Inline::Math(text.clone())]),
        _ => return div().into_any_element(),
    };
    // 设置里选了"线性文本"：整条公式显示成一行居中的文字
    if opts.inline_math.linear {
        let color = if ctx.quote_depth > 0 { theme.quote_fg } else { theme.text };
        return div()
            .flex()
            .justify_center()
            .w_full()
            .child(selectable_block(("md-math", ix), ix, None, ctx.top_ix, &inlines, theme, color, m.em(1.0), LINE_H, opts))
            .into_any_element();
    }
    let source = crate::markdown::math_source(&text.s);
    let request = MathRequest { key: math::key(source, true), latex: source.into(), display: true };
    // 第一次见到这条公式:登记并请求后台排版
    let state = opts
        .math_font
        .as_ref()
        .filter(|_| opts.math_typeset)
        .map(|_| {
            opts.math_states.borrow_mut().entry(request.key).or_insert_with(|| {
                if let Some(queue) = &opts.queue_math {
                    queue(request.clone());
                }
                MathState::Queued
            })
            .clone()
        });
    match state {
        Some(MathState::Ready(formula)) => {
            let available = if opts.text_width > 1.0 { opts.text_width.min(COLUMN_W) } else { COLUMN_W };
            let font_px = m.em(1.0) * math::display_scale(formula.width, m.em(1.0), available);
            let font = opts.math_font.clone().expect("排出来的公式一定有数学字体");
            let color = if ctx.quote_depth > 0 { theme.quote_fg } else { theme.text };
            let ascent = formula.ascent * font_px;
            let (hits, hit_src) = (opts.math_hits.clone(), text.src.clone().unwrap_or(0..0));
            let row_h = px((formula.ascent + formula.descent) * font_px);
            div()
                .flex()
                .justify_center()
                .w_full()
                .h(row_h)
                .child(div().flex_none().w(px(formula.width * font_px)).h(row_h).child(canvas(
                    move |bounds, _, _| {
                        hits.borrow_mut().push(MathHit {
                            bounds: Bounds::new(bounds.origin, size(bounds.size.width, row_h)),
                            src: hit_src.clone(),
                        })
                    },
                    move |bounds, _, window, cx| {
                        math::paint(&formula, bounds.origin + point(px(0.), px(ascent)), font_px, color, &font, window, cx)
                    },
                )))
                .into_any_element()
        }
        Some(MathState::Failed(reason)) => div()
            .flex()
            .flex_col()
            .child(render_paragraph(ix, &inlines, theme, ctx, opts))
            .child(
                div()
                    .pt(px(m.math_error_gap()))
                    .text_size(px(m.math_error_font()))
                    .line_height(px(m.math_error_line()))
                    .text_color(theme.math_error)
                    .child(tr!("公式排不出来：{}", reason)),
            )
            .into_any_element(),
        _ => render_paragraph(ix, &inlines, theme, ctx, opts).into_any_element(),
    }
}

fn render_paragraph(ix: usize, inlines: &[Inline], theme: &Theme, ctx: &RenderCtx, opts: &RenderOptions) -> gpui::Div {
    let m = opts.metrics;
    let color = if ctx.quote_depth > 0 { theme.quote_fg } else { theme.text };
    let mut el = with_spacing(div().flex().flex_col(), ctx, block_margins(ctx, &m, m.gap()));
    if !inlines.iter().any(|i| matches!(i, Inline::Image { .. })) {
        return el.child(selectable_block(
            ("md-p", ix),
            ix,
            None,
            ctx.top_ix,
            inlines,
            theme,
            color,
            m.em(1.0),
            LINE_H,
            opts,
        ));
    }
    let mut parts: Vec<Part> = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Image { alt, url } => parts.push(Part::Image { alt: alt.to_string(), url: url.clone() }),
            other => {
                if let Some(Part::Text(text)) = parts.last_mut() {
                    text.push(other.clone());
                } else {
                    parts.push(Part::Text(vec![other.clone()]));
                }
            }
        }
    }
    for (seq, part) in parts.into_iter().enumerate() {
        let mt = if seq > 0 { px(m.gap()) } else { px(0.) };
        match part {
            Part::Text(part_inlines) => {
                let part_ix = ctx.nested_id();
                el = el.child(div().mt(mt).child(selectable_block(
                    ("md-p", part_ix),
                    part_ix,
                    None,
                    ctx.top_ix,
                    &part_inlines,
                    theme,
                    color,
                    m.em(1.0),
                    LINE_H,
                    opts,
                )));
            }
            Part::Image { alt, url } => {
                el = el.child(div().mt(mt).child(render_image(&url, &alt, theme, opts)));
            }
        }
    }
    el
}

/// 脚注汇总区：小标题 + 分隔线 + 全部脚注（编号 + 内容），淡色小字。
/// 从 `ix` 起连续的 FootnoteDefinition 合成一节；调用方对后续条目跳过渲染。
fn render_footnote_section(
    ix: usize,
    top: &dyn TopBlocks,
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let mut items: Vec<std::sync::Arc<Block>> = Vec::new();
    while let Some(next) = top.block(ix + items.len())
        && matches!(*next, Block::FootnoteDefinition { .. })
    {
        items.push(next);
    }
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .child(text_el(
            tr!("脚注"),
            font(theme.mono_font.clone()),
            theme.muted,
            theme,
        ))
        .child(div().flex_1().h(px(1.)).bg(theme.border));
    let mut children = vec![header];
    for (n, b) in items.iter().enumerate() {
        let Block::FootnoteDefinition { blocks: body, .. } = b.as_ref() else { continue };
        let inner = render_blocks(body, theme, &ctx.child(ix, 0, false), 0, false, opts);
        children.push(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .text_color(theme.muted)
                .child(text_el(
                    format!("{}. ", n + 1),
                    font(theme.mono_font.clone()),
                    theme.muted,
                    theme,
                ))
                .children(inner),
        );
    }
    div().flex().flex_col().mt(px(m.gap())).children(children)
}

fn render_quote(blocks: &[Block], theme: &Theme, ctx: &RenderCtx, opts: &RenderOptions) -> gpui::Div {
    let m = opts.metrics;
    with_spacing(div(), ctx, block_margins(ctx, &m, m.gap()))
        .flex()
        .flex_col()
        .border_l(px(4.))
        .border_color(theme.quote_border)
        .pl(px(m.em(1.0)))
        .children(render_blocks(blocks, theme, ctx, ctx.quote_depth + 1, ctx.tight_parent, opts))
}

/// Callout 种类的默认标题（`> [!NOTE]` 没写自定义标题时显示它）。
fn callout_default_title(kind: &str) -> String {
    let text = match kind {
        "abstract" => tr!("摘要"),
        "info" => tr!("信息"),
        "todo" => tr!("待办"),
        "tip" => tr!("建议"),
        "success" => tr!("成功"),
        "question" => tr!("问题"),
        "warning" => tr!("警告"),
        "failure" => tr!("失败"),
        "danger" => tr!("危险"),
        "bug" => tr!("缺陷"),
        "example" => tr!("示例"),
        "quote" => tr!("引用"),
        _ => tr!("提示"),
    };
    text.to_string()
}

/// Callout 种类的图标（24×24 线条 SVG，绘制时染成该种类的主色）。
/// 逐种类对照 Obsidian 官方的 Lucide 图标（help-circle 就是 ❓；todo=check-circle、
/// success=plain check、failure=plain x 也按它来）。
fn callout_icon(kind: &str) -> &'static [u8] {
    match kind {
        "abstract" => include_bytes!("icons/callout/list-clipboard.svg"),
        "info" => include_bytes!("icons/callout/info.svg"),
        "todo" => include_bytes!("icons/callout/circle-check.svg"),
        "tip" => include_bytes!("icons/callout/flame.svg"),
        "success" => include_bytes!("icons/callout/check.svg"),
        "question" => include_bytes!("icons/callout/circle-help.svg"),
        "warning" => include_bytes!("icons/callout/triangle-alert.svg"),
        "failure" => include_bytes!("icons/callout/x.svg"),
        "danger" => include_bytes!("icons/callout/zap.svg"),
        "bug" => include_bytes!("icons/callout/bug.svg"),
        "example" => include_bytes!("icons/callout/list.svg"),
        "quote" => include_bytes!("icons/callout/quote.svg"),
        _ => include_bytes!("icons/callout/pencil.svg"),
    }
}

/// Callout（`> [!NOTE]`）：圆角面板、左侧主色粗边、低透明度底色，标题行是图标 + 加粗标题，
/// 正文按普通块排。标题是文档自己的行内内容（带源码区间，可选中、可被查找命中）；
/// 没写标题时显示种类默认名。高度与高度表同一套算法（见 markdown.rs 的 est_block_height）。
fn render_callout(
    kind: &str,
    title: &[Inline],
    body: &[Block],
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let colors = theme.callout(kind);
    let font = font(theme.body_font.clone());
    let title_el: AnyElement = if title.is_empty() {
        text_el(callout_default_title(kind), font, colors.fg, theme)
    } else {
        selectable_block(
            ("md-callout-title", ctx.top_ix),
            ctx.top_ix,
            None,
            ctx.top_ix,
            title,
            theme,
            colors.fg,
            m.callout_title_font(),
            m.callout_title_line() / m.callout_title_font(),
            opts,
        )
    };
    let title_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(m.em(0.5)))
        .px(px(m.callout_pad_x()))
        .pt(px(m.callout_title_pad_y()))
        .pb(px(if body.is_empty() { m.callout_title_pad_y() } else { 0.0 }))
        .text_size(px(m.callout_title_font()))
        .line_height(px(m.callout_title_line()))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(colors.fg)
        .child(
            gpui::svg()
                .data(callout_icon(kind))
                .size(px(m.em(1.125)))
                .flex_none()
                .text_color(colors.fg),
        )
        .child(div().min_w_0().child(title_el));
    let panel = div()
        .w_full()
        .flex()
        .flex_col()
        .rounded(px(6.))
        .overflow_hidden()
        .bg(colors.bg)
        .border_1()
        .border_color(colors.border)
        .border_l(px(3.))
        .child(title_row);
    let panel = if body.is_empty() {
        panel
    } else {
        panel.child(
            div()
                .px(px(m.callout_pad_x()))
                .pb(px(m.callout_body_pad_bottom()))
                .pt(px(m.callout_body_pad_top()))
                .children(render_blocks(body, theme, ctx, ctx.quote_depth, false, opts)),
        )
    };
    with_spacing(panel, ctx, block_margins(ctx, &m, m.gap()))
}

fn render_rule(theme: &Theme, ctx: &RenderCtx, opts: &RenderOptions) -> gpui::Div {
    let m = opts.metrics;
    with_spacing(div(), ctx, spacing(ctx, &m, m.rule_space(), m.rule_space()))
        .h(px(2.))
        .w_full()
        .bg(theme.border)
        .rounded(px(1.))
}

fn render_raw_html(source: &str, theme: &Theme, ctx: &RenderCtx, opts: &RenderOptions) -> gpui::Div {
    let m = opts.metrics;
    with_spacing(div(), ctx, block_margins(ctx, &m, m.gap()))
        .text_size(px(m.html_font()))
        .line_height(relative(1.5))
        .child(source_text(
            ("md-html", ctx.top_ix),
            ctx.top_ix,
            markdown::html_text(source).to_string(),
            opts.ranges.get(ctx.top_ix).map_or(0, |r| r.start),
            m.html_font(),
            1.5,
            theme.muted,
            theme,
            opts,
            None,
            None,
            None))
}

fn render_heading(
    ix: usize,
    level: u8,
    inlines: &[Inline],
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let spec = heading_spec(level);
    let color = if level >= 6 { theme.muted } else { theme.text };
    let mut heading = with_spacing(
        div(),
        ctx,
        block_margins(ctx, &m, m.heading_space_above(level)),
    )
    .flex()
    .flex_col()
    .text_size(px(m.heading_size(level)))
        .font_weight(FontWeight::BOLD)
        .line_height(relative(spec.line_h))
        .child(selectable_block(
            ("md-h", ix),
            ix,
            None,
            ctx.top_ix,
            inlines,
            theme,
            color,
            m.heading_size(level),
            spec.line_h,
            opts,
        ));
    if spec.border {
        heading = heading.pb(px(m.heading_pad_bottom(level))).border_b_1().border_color(theme.border);
    }
    heading
}

/// 代码块:不折行(超长行横向滚动),高度 = 行数 × 行高,与内容宽度无关。
/// 阅读态支持按住拖选片段(可跨行,松手自动复制)、双击选整块、单击清除;编辑模式点击交给视图侧。
fn render_code(
    ix: usize,
    lang: &str,
    lines: &[String],
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let selected = opts.selected_block_ix == Some(ix);
    let line_h = m.code_line();
    let hl = crate::highlight::detect(lang)
        .map(|lang| crate::highlight::highlight(lang, lines));
    let height = 2.0 * m.code_pad_y() + lines.len().max(1) as f32 * line_h;

    // 行按内容定宽(不随容器拉伸),超宽的行才会形成可滚动范围
    // 每行的文字就是源码原文:记下它在全文里的起点,点击/选区才能换算回源码位置
    let base = opts.ranges.get(ctx.top_ix).map_or(0, |r| r.start);
    let block_src: &str = opts
        .ranges
        .get(ctx.top_ix)
        .and_then(|r| opts.source.get(r.clone()))
        .unwrap_or("");
    let bases = code_line_bases(block_src, lines);

    // 阅读态:本块当前的代码选区(拖选片段或双击整块),显示文本里的字节区间
    let block_selection = opts.selection.borrow().as_ref().and_then(|sel| match sel {
        Selection::CodeBlock { block_ix: b, start, end, .. } if *b == ix => Some(*start..*end),
        _ => None,
    });
    // 每行在选择区坐标系(各 行.len()+1 依次连接)里的起点
    let line_starts: Vec<usize> = {
        let mut acc = 0;
        lines.iter().map(|line| { let s = acc; acc += line.len() + 1; s }).collect()
    };

    // 阅读态的行内拖选:每一行的 DocText 各带一个 reader(捕获自己的行号)。
    // 指针事件会派发给所有行的同名 handler,所以每个 handler 只处理落在本行行带内的
    // 事件(首行向上、末行向下各多管一段,把字节钳到块端),其余直接跳过——
    // 否则各行会用自己的 layout 算出互不相同的字节,互相抢写,选区乱跳。
    let code_scroll = opts.code_scrolls.borrow_mut().entry(ix).or_insert_with(HScrollState::new).clone();
    let text = lines.join("\n");

    let rows: Vec<AnyElement> = lines
        .iter()
        .enumerate()
        .map(|(row, line)| {
            let line_base = base + bases.get(row).copied().unwrap_or(0);
            let piece_sel = block_selection.as_ref().and_then(|sel| {
                let line_start = line_starts[row];
                let (lo, hi) = (sel.start.max(line_start), sel.end.min(line_start + line.len()));
                (lo < hi).then(|| (lo - line_start)..(hi - line_start))
            });
            let code_reader = (!opts.editing).then(|| {
                let lines = lines.to_vec();
                let line_starts = line_starts.clone();
                let selection = opts.selection.clone();
                let drag = opts.drag.clone();
                let view_id = opts.view_id;
                let line_h = f32::from(px(line_h));
                let on_pointer: PointerHandler = Rc::new(move |pointer, layout: &TextLayout, _window, cx: &mut App| {
                    // 本行的显示字节:行内偏移按 x 算(index_for_position 用 prepaint bounds,
                    // 已含横向滚动的位移,窗口坐标直接可用),行号就是 handler 自己的 row。
                    let origin = layout.bounds().origin;
                    let local = |position: Point<Pixels>| -> usize {
                        let within =
                            index_at(layout, point(position.x, px(f32::from(origin.y) + line_h / 2.0)));
                        let limit = lines[row].len().max(1);
                        within.min(limit)
                    };
                    // 只处理落在本行行带内的事件;首行向上、末行向下各多管一行之外的区域
                    let in_band = |position: &Point<Pixels>| {
                        let dy = f32::from(position.y) - f32::from(origin.y);
                        (0.0..line_h).contains(&dy)
                            || (row == 0 && dy < 0.0)
                            || (row + 1 == lines.len() && dy >= line_h)
                    };
                    match pointer {
                        TextPointer::Down(local_byte) => {
                            drag.mouse_down.set(true);
                            drag.dragged.set(false);
                            drag.anchor.set(Some((ix, line_starts[row] + local_byte)));
                        }
                        TextPointer::Move(position) => {
                            let Some((anchor_ix, anchor_byte)) = drag.anchor.get() else { return };
                            if !drag.mouse_down.get() || anchor_ix != ix || !in_band(&position) {
                                return;
                            }
                            let byte = line_starts[row] + local(position);
                            if byte != anchor_byte {
                                let (start, end) = (anchor_byte.min(byte), anchor_byte.max(byte));
                                let piece = code_selection_text(&lines, &line_starts, start, end);
                                *selection.borrow_mut() = Some(Selection::CodeBlock {
                                    block_ix: ix,
                                    text: piece,
                                    start,
                                    end,
                                });
                                drag.dragged.set(true);
                                cx.notify(view_id);
                            }
                        }
                        TextPointer::Up(position) => {
                            let Some((anchor_ix, anchor_byte)) = drag.anchor.get() else { return };
                            // 手势由按下所在行收尾(拖到别的行上松手时,那一行的行带也接管)
                            if anchor_ix != ix || !in_band(&position) {
                                return;
                            }
                            drag.mouse_down.set(false);
                            drag.anchor.set(None);
                            if !drag.dragged.replace(false) {
                                let byte = line_starts[row] + local(position);
                                if byte == anchor_byte {
                                    return; // 原地单击:交给块容器处理(双击整块/清除选区)
                                }
                                let (start, end) = (anchor_byte.min(byte), anchor_byte.max(byte));
                                let piece = code_selection_text(&lines, &line_starts, start, end);
                                *selection.borrow_mut() = Some(Selection::CodeBlock {
                                    block_ix: ix,
                                    text: piece,
                                    start,
                                    end,
                                });
                                drag.dragged.set(true);
                            }
                            if let Some(Selection::CodeBlock { text, .. }) = selection.borrow().as_ref() {
                                copy_to_clipboard(text, cx);
                            }
                            // 手势已在本行收尾:拦下随后的容器单击,别把刚选的选区当单击清掉
                            cx.stop_propagation();
                            cx.notify(view_id);
                        }
                    }
                });
                Box::new(Reader { link_hover: None, link_ranges: Vec::new(), on_pointer })
            });
            div().h(px(line_h)).whitespace_nowrap().child(source_text(
                ("code-line", (ix as u64) << 16 | row as u64),
                ctx.top_ix,
                if line.is_empty() { " ".to_string() } else { line.clone() },
                line_base,
                m.code_font(),
                1.5,
                theme.code_fg,
                theme,
                opts,
                piece_sel,
                code_reader,
                hl.as_ref().and_then(|per_line| per_line.get(row)).map(|t| t.as_slice())))
            .into_any_element()
        })
        .collect();



    let editing = !opts.editing;
    let selection = opts.selection.clone();
    let last_click = opts.last_click.clone();
    let drag = opts.drag.clone();
    let scroll = code_scroll.handle.clone();
    let scroller = div()
        .id(("code-block", ix))
        .h(px(height))
        .overflow_x_scroll()
        .track_scroll(&scroll)
        .px(px(m.code_pad_x()))
        .py(px(m.code_pad_y()))
        .rounded(px(6.))
        // 边框常驻:选中只换颜色,块的高度不跳
        .border_1()
        .border_color(if selected { theme.link } else { gpui::transparent_black() })
        .bg(if selected { theme.sidebar_active_bg } else { theme.code_bg })
        .flex()
        .flex_col()
        .items_start()
        .cursor(CursorStyle::IBeam)
        // 双击代码块:选中整块并复制;单击空白处清除选区(编辑模式下点击由视图侧统一处理)。
        // 拖选片段后松手也走这里:刚拖出来的选区不能被当成单击清掉。
        .on_click(move |_event, _window, cx| {
            if !editing {
                return;
            }
            if drag.dragged.replace(false) {
                return;
            }
            let now = std::time::Instant::now();
            let is_double = {
                let mut last = last_click.borrow_mut();
                let double = matches!(
                    last.as_ref(),
                    Some((time, block, seg))
                        if *block == ix && *seg == usize::MAX
                            && now.duration_since(*time).as_millis() < DOUBLE_CLICK_MILLIS
                );
                *last = Some((now, ix, usize::MAX));
                double
            };
            if is_double {
                *selection.borrow_mut() = Some(Selection::CodeBlock {
                    block_ix: ix,
                    text: text.clone(),
                    start: 0,
                    end: text.len(),
                });
                copy_to_clipboard(&text, cx);
            } else {
                selection.borrow_mut().take();
            }
        })
        .children(rows);
    let scroller = scroll_x_only(scroller);

    let (bar_h, inset) = m.code_scroll_bar();
    with_spacing(div().relative(), ctx, block_margins(ctx, &m, m.gap()))
        .child(scroller)
        // 语言徽标:叠在代码框右下角的内边距上,不占布局
        .children((!lang.is_empty()).then(|| {
            div()
                .absolute()
                .bottom(px(1.))
                .right(px(m.code_pad_x()))
                .text_size(px(10.5))
                .line_height(relative(1.2))
                .font_family(theme.mono_font.clone())
                .text_color(theme.muted)
                .child(lang.to_uppercase())
        }))
        // 底部横向滚动条:挂在滚动容器外才不会跟着内容平移
        .child(hscroll_bar(
            code_scroll,
            bar_h,
            (inset, inset, inset),
            theme,
            opts.view_id,
        ))
}

/// 只横向滚动、且只响应真正的横向滚动(Shift+滚轮/触控板/横向滚轮),与网页一致:
/// gpui 默认会把竖向滚轮也转成横向,那样滚轮停在上面时页面就不动了。
pub fn scroll_x_only(mut el: gpui::Stateful<gpui::Div>) -> gpui::Stateful<gpui::Div> {
    el.style().restrict_scroll_to_axis = Some(true);
    el
}

pub fn toc_indent(level: u8) -> f32 {
    match level {
        1 => 6.,
        2 => 14.,
        3 => 24.,
        _ => 34.,
    }
}

pub fn toc_font(level: u8) -> f32 {
    match level {
        1 => 13.5,
        2 => 13.,
        _ => 12.5,
    }
}

/// 超过这个条数不再逐条整形量目录宽度(改用字符宽度估算),保证超大文档打开不卡。
const TOC_SHAPE_LIMIT: usize = 8000;

/// 目录宽度该不该逐条整形:条目不超过 [`TOC_SHAPE_LIMIT`] 时整形,多了按估算。
pub fn toc_shapable(count: usize) -> bool {
    count <= TOC_SHAPE_LIMIT
}

/// 目录每一项的内容宽度(缩进 + 文字宽度),与条目一一对应。条目单行不折行,高亮行是
/// 半粗体,宽度按它量。
pub fn toc_entry_widths(
    toc: &[crate::markdown::TocEntry],
    theme: &Theme,
    text_system: Option<std::rc::Rc<gpui::WindowTextSystem>>,
) -> Vec<f32> {
    let shape = text_system.filter(|_| toc.len() <= TOC_SHAPE_LIMIT);
    toc.iter().map(|entry| toc_entry_width(entry, theme, shape.as_ref())).collect()
}

/// 一条目录的内容宽度。`text_system` 为 `None` 时按字符宽度估算(估算值偏大一点没关系,
/// 只是可滚动范围略长)。
pub fn toc_entry_width(
    entry: &crate::markdown::TocEntry,
    theme: &Theme,
    text_system: Option<&std::rc::Rc<gpui::WindowTextSystem>>,
) -> f32 {
    let font_px = toc_font(entry.level);
    let text_w = match text_system {
        Some(text_system) => {
            let runs = plain_runs(
                &entry.text,
                Font { weight: FontWeight::SEMIBOLD, ..font(theme.body_font.clone()) },
                theme.text,
                theme,
            );
            // 逐 run 单独整形、宽度相加:整行一起整形时只有开头的字体是主字体,
            // emoji 段要靠"缺字回退"到达,半粗体会让回退逐个加载全系统的字体
            let mut start = 0;
            runs
                .iter()
                .filter(|run| run.len > 0)
                .map(|run| {
                    let piece = &entry.text[start..start + run.len];
                    start += run.len;
                    f32::from(
                        text_system
                            .shape_line(piece.to_string().into(), px(font_px), std::slice::from_ref(run), None)
                            .width,
                    )
                })
                .sum::<f32>()
        }
        None => crate::markdown::est_text_em(&entry.text) * font_px * 1.08,
    };
    toc_indent(entry.level) + text_w
}

/// 由逐项内容宽度得出目录内容宽度:列表按最宽的一条撑开,超出侧边栏的部分横向滚动。
pub fn toc_width_of(widths: &[f32]) -> f32 {
    // 行右侧内边距 + 列表左右内边距
    widths.iter().fold(0.0_f32, |widest, w| widest.max(*w)) + 8.0 + 16.0
}

/// 横向滚动条的拖拽状态:按下点的 x 与按下时的滚动进度。
pub type HScrollDrag = Rc<Cell<Option<(Pixels, f32)>>>;

#[derive(Clone, Copy)]
struct HScrollGeom {
    track_x: f32,
    track: f32,
    thumb_w: f32,
    thumb_y: f32,
    max: f32,
}

/// 内容没超宽(没有可滚动距离)时返回 None,滚动条整条不出现。
fn hscroll_geometry(
    bounds: Bounds<Pixels>,
    scroll: &ScrollHandle,
    bar_h: f32,
    insets: (f32, f32, f32),
) -> Option<HScrollGeom> {
    let max = f32::from(scroll.max_offset().x);
    if max <= 0.0 {
        return None;
    }
    let (inset_l, inset_r, inset_b) = insets;
    // 滑块长度按滚动容器自身宽度算:视口宽 + 可滚动距离 = 内容宽
    let view_w = f32::from(scroll.bounds().size.width);
    let track = f32::from(bounds.size.width) - inset_l - inset_r;
    if track <= 0.0 {
        return None;
    }
    Some(HScrollGeom {
        track_x: f32::from(bounds.left()) + inset_l,
        thumb_w: (track * view_w / (view_w + max)).max(24.0).min(track),
        track,
        thumb_y: f32::from(bounds.bottom()) - inset_b - bar_h,
        max,
    })
}

fn hscroll_progress(scroll: &ScrollHandle, max: f32) -> f32 {
    (-f32::from(scroll.offset().x) / max).clamp(0.0, 1.0)
}

fn hscroll_to(scroll: &ScrollHandle, g: HScrollGeom, progress: f32, view_id: gpui::EntityId, cx: &mut App) {
    let mut offset = scroll.offset();
    offset.x = px(-progress.clamp(0.0, 1.0) * g.max);
    scroll.set_offset(offset);
    cx.notify(view_id);
}

/// 横向滚动条(代码块底部、目录底部共用):内容超宽时才出现,滑块可拖、轨道可点。
/// 元素铺满父容器,滑块画在底部;`insets` 是轨道距左/右/下边缘的距离。
pub fn hscroll_bar(
    scroll: HScrollState,
    bar_h: f32,
    insets: (f32, f32, f32),
    theme: &Theme,
    view_id: gpui::EntityId,
) -> AnyElement {
    let (handle, drag) = (scroll.handle, scroll.drag);
    let (thumb_color, hover_color) = (theme.scrollbar_thumb, theme.scrollbar_thumb_hover);
    canvas(
        {
            let handle = handle.clone();
            move |bounds, window, _| {
                // 滑块所在的窄条挡住下层内容:拖滑块不会触发代码块/目录行的点击
                hscroll_geometry(bounds, &handle, bar_h, insets).map(|g| {
                    window.insert_hitbox(
                        Bounds::new(
                            point(px(g.track_x - 4.0), px(g.thumb_y - 2.0)),
                            size(px(g.track + 8.0), px(bar_h + 4.0)),
                        ),
                        HitboxBehavior::BlockMouse,
                    )
                })
            }
        },
        move |bounds, hitbox, window, _cx| {
            let Some(g) = hscroll_geometry(bounds, &handle, bar_h, insets) else {
                return;
            };
            let progress = hscroll_progress(&handle, g.max);
            let thumb_x = g.track_x + (g.track - g.thumb_w) * progress;
            let mouse = window.mouse_position();
            let hovered = hitbox.is_some()
                && (thumb_x..thumb_x + g.thumb_w).contains(&f32::from(mouse.x))
                && (g.thumb_y..g.thumb_y + bar_h).contains(&f32::from(mouse.y));
            window.paint_quad(
                fill(
                    Bounds::new(point(px(thumb_x), px(g.thumb_y)), size(px(g.thumb_w), px(bar_h))),
                    if hovered { hover_color } else { thumb_color },
                )
                .corner_radii(px(bar_h / 2.0)),
            );
            if let Some(hitbox) = &hitbox {
                window.set_cursor_style(CursorStyle::PointingHand, hitbox);
            }

            // 按下:在滑块上原地抓取;在轨道上则以滑块居中跳转,之后同样转为拖拽
            window.on_mouse_event({
                let (drag, handle) = (drag.clone(), handle.clone());
                move |event: &MouseDownEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                    if !(g.track_x - 4.0..=g.track_x + g.track + 4.0).contains(&x)
                        || !(g.thumb_y - 2.0..=g.thumb_y + bar_h + 2.0).contains(&y)
                    {
                        return;
                    }
                    let progress = hscroll_progress(&handle, g.max);
                    let thumb_x = g.track_x + (g.track - g.thumb_w) * progress;
                    let on_thumb = (thumb_x..thumb_x + g.thumb_w).contains(&x);
                    let start = if on_thumb {
                        progress
                    } else {
                        let jumped = ((x - g.track_x - g.thumb_w / 2.0)
                            / (g.track - g.thumb_w).max(1.0))
                            .clamp(0.0, 1.0);
                        hscroll_to(&handle, g, jumped, view_id, cx);
                        jumped
                    };
                    drag.set(Some((event.position.x, start)));
                    cx.stop_propagation();
                }
            });
            // 拖动:进度 = 按下时的进度 + 鼠标位移 / 滑块行程,滑块始终跟手
            window.on_mouse_event({
                let (drag, handle) = (drag.clone(), handle.clone());
                move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Bubble {
                        return;
                    }
                    let Some((press_x, start)) = drag.get() else {
                        return;
                    };
                    let travel = (g.track - g.thumb_w).max(1.0);
                    hscroll_to(&handle, g, start + f32::from(event.position.x - press_x) / travel, view_id, cx);
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event({
                let drag = drag.clone();
                move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.button == MouseButton::Left
                        && drag.replace(None).is_some()
                    {
                        cx.stop_propagation();
                    }
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

fn render_list(
    ordered: bool,
    start: u64,
    tight: bool,
    items: &[Vec<Block>],
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let digits = crate::markdown::marker_digits(ordered, start, items.len());
    let marker_w = m.marker_col(digits);
    // 紧列表里的嵌套列表紧跟上一段;松列表(项之间有空行)项间距与段落一致
    let space_above = if tight { m.list_item_gap() } else { m.gap() };
    let item_gap = if tight { m.list_item_gap() } else { m.gap() };

    let item_elements = items.iter().enumerate().map(|(item_ix, item_blocks)| {
        // 任务列表项的勾选框已内联在文本里（☑/☐ 前缀），不再画项目符号
        let is_task = matches!(
            item_blocks.first(),
            Some(Block::Paragraph(inlines))
                if matches!(inlines.first(), Some(Inline::Text(text))
                    if text.starts_with('☑') || text.starts_with('☐'))
        );
        let marker = if ordered { format!("{}.", start + item_ix as u64) } else { "•".to_string() };
        div()
            .flex()
            .flex_row()
            .mt(px(if item_ix == 0 { 0.0 } else { item_gap }))
            .child(
                div()
                    .w(px(marker_w))
                    .flex()
                    .flex_row()
                    .justify_end()
                    .pr(px(m.marker_gap()))
                    .text_size(px(m.em(1.0)))
                    .line_height(relative(LINE_H))
                    .text_color(theme.muted)
                    .child(if is_task { String::new() } else { marker }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .children(render_blocks(item_blocks, theme, ctx, ctx.quote_depth, tight, opts)),
            )
    });

    with_spacing(div(), ctx, block_margins(ctx, &m, space_above))
        .flex()
        .flex_col()
        .ml(px(m.list_indent()))
        .children(item_elements)
}

fn render_table(
    header: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    cells: &TableCells,
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    // 顶层表格且光标在它里面:光标所在的格按行内原文显示,其余照常渲染
    let live_table = !ctx.in_container && opts.live_block == Some(ctx.top_ix);
    let live = live_table.then_some(opts.live_cell).flatten();
    let cell_of = |inlines: &[Inline], pos: CellPos, header_cell: bool, top_border: bool, ctx: &RenderCtx| {
        let cell_ix = ctx.nested_id();
        div()
            .flex_1()
            .min_w_0()
            .px(px(m.table_pad_x()))
            .py(px(m.table_pad_y()))
            .border_l_1()
            .border_color(theme.border)
            .when(top_border, |el| el.border_t_1().border_color(theme.border))
            .text_size(px(m.table_font()))
            .when(header_cell, |el| el.bg(theme.code_bg))
            .child(if live == Some(pos) {
                live_cell(ctx.top_ix, ("md-live-cell", ctx.top_ix), pos, cells, theme, opts)
            } else {
                selectable_block(
                    ("md-cell", cell_ix),
                    cell_ix,
                    Some(pos),
                    ctx.top_ix,
                    inlines,
                    theme,
                    theme.text,
                    m.table_font(),
                    1.5,
                    opts,
                )
            })
    };

    let header_row = div().flex().flex_row().children(header.iter().enumerate().map(|(col, cell)| {
        cell_of(cell, CellPos { row: 0, col }, true, false, ctx).into_any_element()
    }));
    let body_rows = rows.iter().enumerate().map(|(row_ix, row)| {
        let top_border = row_ix > 0 || !header.is_empty();
        div().flex().flex_row().children(row.iter().enumerate().map(|(col, cell)| {
            cell_of(cell, CellPos { row: row_ix + 1, col }, false, top_border, ctx).into_any_element()
        }))
    });

    let table = with_spacing(div(), ctx, block_margins(ctx, &m, m.gap()))
        .flex()
        .flex_col()
        .border_1()
        .border_color(theme.border)
        .rounded(px(6.))
        .overflow_hidden()
        .child(header_row)
        .children(body_rows);
    // 光标在表格上方/下方的空行上:表格不动,在那一侧多画一行空文本,只为放下光标
    if live_table && live.is_none() {
        let above = matches!(table::spot(cells, &opts.source, opts.cursor), table::TableSpot::Line { above: true });
        let mut el = div().flex().flex_col();
        if above {
            el = el.child(caret_line(ctx.top_ix, theme, opts));
        }
        return el.child(table).when(!above, |el| el.child(caret_line(ctx.top_ix, theme, opts)));
    }
    table
}

/// 表格上方/下方空行上的光标:一行空文本,文字输入落在源码的那一行上。
fn caret_line(ix: usize, theme: &Theme, opts: &RenderOptions) -> AnyElement {
    let m = opts.metrics;
    div()
        .text_size(px(m.em(1.0)))
        .line_height(relative(LINE_H))
        .cursor(CursorStyle::IBeam)
        .child(DocText {
            id: ("md-live-line", ix).into(),
            text: StyledText::new(" ".to_string())
                .with_runs(plain_runs(" ", font(theme.body_font.clone()), theme.text, theme)),
            view_id: opts.view_id,
            block_ix: ix,
            map: TextMap::Source { base: opts.cursor },
            links: std::sync::Arc::new(Vec::new()),
            reader: None,
            caret: Some(LiveCaret {
                rel: 0,
                at_wrap_start: false,
                rect: opts.caret_rect.clone(),
                reveal: opts.reveal_caret.clone(),
            }),
            caret_color: opts.caret_on.then_some(theme.text),
            geoms: Some(opts.geoms.clone()),
            cell: None,
            math: MathOverlay::default(),
        })
        .into_any_element()
}

// ──────────────────── 编辑模式:光标所在块的源码形态(Live Preview) ────────────────────

/// 激活块的排版规格:沿用该块渲染时的字号、行高与左侧内缩,只是文字换成源码原文。
#[derive(Clone, Copy, Debug)]
pub struct LiveSpec {
    pub font_size: f32,
    /// 行高倍数(相对 font_size)。
    pub line_h: f32,
    /// 文字左缘相对阅读列左缘的内缩(列表缩进、引用竖线加内边距)。
    pub inset: f32,
    /// 等宽不折行(代码块、表格、HTML):放进带底色的框,超宽行横向滚动。
    pub mono_box: bool,
    pub bold: bool,
    pub color: Hsla,
}

pub fn live_spec(block: &Block, theme: &Theme, m: &Metrics) -> LiveSpec {
    let text = LiveSpec {
        font_size: m.em(1.0),
        line_h: LINE_H,
        inset: 0.0,
        mono_box: false,
        bold: false,
        color: theme.text,
    };
    let mono_box = LiveSpec {
        font_size: m.code_font(),
        line_h: 1.5,
        inset: 2.0 + 2.0 * m.code_pad_x(),
        mono_box: true,
        bold: false,
        color: theme.code_fg,
    };
    match block {
        Block::Heading { level, .. } => LiveSpec {
            font_size: m.heading_size(*level),
            line_h: heading_spec(*level).line_h,
            bold: true,
            color: if *level >= 6 { theme.muted } else { theme.text },
            ..text
        },
        Block::Quote(_) => LiveSpec { inset: m.quote_pad(), color: theme.quote_fg, ..text },
        Block::Callout { .. } => LiveSpec { inset: m.callout_pad(), ..text },
        Block::List { .. } => LiveSpec { inset: m.list_indent(), ..text },
        Block::Code { .. } | Block::RawHtml(_) => mono_box,
        Block::Table { .. } => LiveSpec { font_size: m.table_font(), line_h: 1.5, ..text },
        Block::Paragraph(_) | Block::Rule => text,
        Block::FootnoteDefinition { .. } => text,
        Block::Math(_) => mono_box,
    }
}

/// 激活块里折行文字的可用宽度;等宽不折行的块返回 None。
pub fn live_wrap_width(text_width: f32, spec: &LiveSpec) -> Option<f32> {
    (!spec.mono_box).then(|| (text_width.min(COLUMN_W) - spec.inset).max(1.0))
}

/// 激活块的文字到列表条目顶部的距离:条目包装层的上留白,代码框再加边框和内边距。
/// 光标那一行在内容坐标里的位置 = 高度表里的块顶 + 这个值 + 行号 × 行高。
pub fn live_text_top(block: &Block, m: &Metrics, first: bool) -> f32 {
    let (above, _) = block_spacing(block, m);
    let above = if first { 0.0 } else { (above - m.gap()).max(0.0) };
    if matches!(block, Block::Code { .. } | Block::RawHtml(_)) {
        above + 1.0 + m.code_pad_y()
    } else {
        above
    }
}

/// 激活块显示的源码范围。块区间自带行尾换行(松列表还可能带上后面的空行),
/// 显示时去掉这些尾巴;但光标停在那些空行上时,要延伸到光标所在的行。
/// 围栏代码块(``` … ```)只返回内容行:围栏行不进源码形态,点进块前后每一行
/// 代码的屏幕位置完全不变(否则多出的围栏行会把内容顶下去,拖选/点击全部错位)。
pub fn live_range(block: &Block, ranges: &(impl BlockRanges + ?Sized), ix: usize, cursor: usize, source: &str) -> Range<usize> {
    let Some(r) = ranges.get(ix) else {
        return cursor..cursor;
    };
    if let Block::Code { .. } = block {
        if let Some(slice) = source.get(r.clone()) {
            let (rel_start, rel_end) = code_content_span(slice);
            let end = r.start + rel_end;
            return (r.start + rel_start)..end.max(r.start + rel_start);
        }
    }
    let (start, end) = (r.start, r.end);
    let next = ranges.get(ix + 1).map_or(source.len(), |n| n.start).max(end);
    let body = start + source.get(start..end).map_or(0, |s| s.trim_end().len());
    // 光标在本块之前的空行上(文档开头):从那一行开始显示
    let start = if cursor < start { line_range(source, cursor).start } else { start };
    let end = if cursor > body {
        // 光标在块尾的换行/空行上:显示到光标所在行的行尾(不含换行符)
        line_range(source, cursor).end.min(next).max(body)
    } else {
        body
    };
    start..end.max(start)
}

/// 围栏代码块源码里"内容行"的相对字节区间:跳过开头围栏行(含换行)与结尾围栏行。
/// 缩进式代码块(无围栏)返回去掉尾部空行的全区间;空内容返回 start..start。
fn code_content_span(block_src: &str) -> (usize, usize) {
    // 围栏行 = 连续 3 个以上同一围栏字符(开头围栏后面可以跟语言标签)
    let fence_ch = block_src.chars().next().filter(|c| *c == '`' || *c == '~');
    let is_fence_line = |line: &str| {
        fence_ch.is_some_and(|c| line.chars().take_while(|c2| *c2 == c).count() >= 3)
    };
    let fenced = block_src.lines().next().is_some_and(|l| is_fence_line(l));
    if !fenced {
        return (0, block_src.trim_end().len());
    }
    let start = block_src.find('\n').map_or(block_src.len(), |i| i + 1);
    // 结尾围栏行:最后一条非空行,且只由同一围栏字符组成(至少 3 个)
    let mut end = block_src.trim_end().len();
    for line in block_src[..end].lines().rev() {
        if line.is_empty() {
            continue;
        }
        let is_close = line.len() >= 3
            && line.chars().next() == fence_ch
            && line.chars().take_while(|c2| Some(*c2) == fence_ch).count() >= 3
            && line.chars().skip_while(|c2| Some(*c2) == fence_ch).all(|c2| c2 == ' ');
        if is_close {
            end -= line.len();
        }
        break;
    }
    (start.min(end), end.max(start))
}

/// 激活块显示文本的逐字节样式与链接。
/// 内容按解析结果的行内样式上色(粗体/斜体/删除线/行内代码/链接);
/// 没有被任何文本事件覆盖的字节就是语法符号(`# `、`**`、反引号、列表标记、围栏、表格竖线),淡显。
/// `inline` 为 true 时按行内文字解析(表格单元格的内容)。
fn live_styles(
    text: &str,
    base: SegStyle,
    theme: &Theme,
    inline: bool,
) -> (Vec<(Range<usize>, SegStyle)>, Vec<(Range<usize>, String)>) {
    let mut stack: Vec<SegStyle> = vec![base.clone()];
    let mut covered: Vec<(Range<usize>, SegStyle)> = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut options = Options::empty();
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    // 单元格内容是行内文字:前面垫一个字符再解析,免得以 `# `、`- `、`---` 开头的格子被当成块
    let parsed = if inline { format!(".{text}") } else { text.to_string() };
    let shift = if inline { 1 } else { 0 };
    let events = || {
        Parser::new_ext(&parsed, options)
            .into_offset_iter()
            .map(|(event, span)| (event, span.start.saturating_sub(shift)..span.end.saturating_sub(shift)))
    };
    let current = |stack: &Vec<SegStyle>| stack.last().cloned().unwrap_or_else(|| base.clone());
    for (event, span) in events() {
        match event {
            Event::Start(tag) => {
                let mut style = current(&stack);
                match tag {
                    Tag::Strong => style.bold = true,
                    Tag::Emphasis => style.italic = true,
                    Tag::Strikethrough => style.strike = true,
                    Tag::Link { .. } => {
                        style.color = Some(theme.link);
                        style.underline = true;
                    }
                    _ => {}
                }
                stack.push(style);
            }
            Event::End(_) => {
                stack.pop();
            }
            Event::Text(_) => covered.push((span, current(&stack))),
            Event::Code(code) => {
                // 事件区间连反引号一起算:反引号留作语法淡显,只给里面的代码上行内代码样式
                let pad = span.len().saturating_sub(code.len()) / 2;
                covered.push((span.start + pad..span.end - pad, SegStyle {
                    mono: true,
                    color: Some(theme.inline_code_fg),
                    bg: (!base.mono).then_some(theme.inline_code_bg),
                    ..current(&stack)
                }));
            }
            _ => {}
        }
    }
    // 斜体里的 CJK 保持正体(Linux 字体回退没有 CJK 斜体字形)
    let mut expanded: Vec<(Range<usize>, SegStyle)> = Vec::with_capacity(covered.len());
    for (range, style) in covered {
        let Some(slice) = text.get(range.clone()) else { continue };
        if !style.italic {
            expanded.push((range, style));
            continue;
        }
        for (piece, cjk) in cjk_pieces(slice) {
            expanded.push((range.start + piece.start..range.start + piece.end, SegStyle { italic: !cjk, ..style.clone() }));
        }
    }
    // 链接整段语法(含方括号和地址):Ctrl+点击用
    {
        let mut open: Vec<(usize, String)> = Vec::new();
        for (event, span) in events() {
            match event {
                Event::Start(Tag::Link { dest_url, .. }) => open.push((span.start, dest_url.to_string())),
                Event::End(TagEnd::Link) => {
                    if let Some((start, url)) = open.pop() {
                        links.push((start..span.end, url));
                    }
                }
                _ => {}
            }
        }
    }
    let syntax = SegStyle { color: Some(theme.muted), mono: base.mono, ..base_style() };
    let mut styles: Vec<(Range<usize>, SegStyle)> = Vec::new();
    let mut pos = 0;
    for (range, style) in expanded {
        let start = range.start.max(pos).min(text.len());
        let end = range.end.max(start).min(text.len());
        if start > pos {
            styles.push((pos..start, syntax.clone()));
        }
        if end > start {
            styles.push((start..end, style));
        }
        pos = end;
    }
    if pos < text.len() {
        styles.push((pos..text.len(), syntax));
    }
    (styles, links)
}

/// 激活块的显示内容:源码原文 + 样式 + 排版规格。绘制与键盘导航共用它,两边的"像素 ↔ 字节"才一致。
pub struct LiveContent {
    /// 显示的源码范围(全文绝对字节)。
    pub range: Range<usize>,
    /// 显示文本:就是 `range` 这段源码;空块用一个空格占位,撑出一行的高度。
    pub text: String,
    pub runs: Vec<TextRun>,
    /// 链接整段语法的区间 → 地址(Ctrl+点击用)。
    pub links: Vec<(Range<usize>, String)>,
    pub spec: LiveSpec,
}

pub fn live_content(
    block: &Block,
    range: Range<usize>,
    source: &str,
    marks: LiveMarks,
    theme: &Theme,
    m: &Metrics,
) -> LiveContent {
    let spec = live_spec(block, theme, m);
    let raw = source.get(range.clone()).unwrap_or("");
    let text = if raw.is_empty() { " ".to_string() } else { raw.to_string() };
    let base = SegStyle {
        bold: spec.bold,
        mono: spec.mono_box,
        color: Some(spec.color),
        ..base_style()
    };
    // 代码块内容是纯代码:认得的语言按词法上色(与阅读态的代码框一致),不按 markdown 行内语法解析
    // (否则代码里的 `#`、`*` 会被淡显)
    let (styles, links) = match block {
        Block::Code { lang, .. } => (code_styles(&text, lang.as_deref(), &base, theme), Vec::new()),
        _ => live_styles(&text, base, theme, false),
    };
    styled_live(range, text, styles, links, &marks, spec, theme)
}

/// 源码形态的代码块内容的逐字节样式:识别得出的语言逐行按词法上色,token 之外是代码的基础样式。
fn code_styles(text: &str, lang: Option<&str>, base: &SegStyle, theme: &Theme) -> Vec<(Range<usize>, SegStyle)> {
    let Some(lang) = lang.and_then(crate::highlight::detect) else {
        return vec![(0..text.len(), base.clone())];
    };
    let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let mut styles = Vec::new();
    let mut pos = 0;
    // 词法标记给的是行内区间,逐行换算成整段文字里的区间
    let mut line_at = 0;
    for (tokens, line) in crate::highlight::highlight(lang, &lines).into_iter().zip(&lines) {
        for (range, kind) in tokens {
            let (start, end) = (line_at + range.start, line_at + range.end);
            if start > pos {
                styles.push((pos..start, base.clone()));
            }
            styles.push((start..end, SegStyle { color: Some(code_token_color(kind, theme)), ..base.clone() }));
            pos = end;
        }
        line_at += line.len() + 1;
    }
    if pos < text.len() {
        styles.push((pos..text.len(), base.clone()));
    }
    styles
}

/// 词法标记的颜色:关键字、字符串、注释、数字各有主题色。
fn code_token_color(kind: crate::highlight::Kind, theme: &Theme) -> Hsla {
    match kind {
        crate::highlight::Kind::Keyword => theme.code_keyword,
        crate::highlight::Kind::String => theme.code_string,
        crate::highlight::Kind::Comment => theme.code_comment,
        crate::highlight::Kind::Number => theme.code_number,
    }
}

/// 激活的表格单元格的显示内容:这一格的行内原文(空的格用一个空格占位),按行内语法上色。
/// 排版规格只带字号和行高;文字左缘与折行宽度取决于这一格在哪一列,由视图侧按 [`cell_spec`] 补上。
pub fn cell_live(range: Range<usize>, source: &str, marks: &LiveMarks, theme: &Theme, m: &Metrics) -> Option<LiveContent> {
    let raw = source.get(range.clone())?;
    let text = if raw.is_empty() { " ".to_string() } else { raw.to_string() };
    let spec = LiveSpec {
        font_size: m.table_font(),
        line_h: 1.5,
        inset: 0.0,
        mono_box: false,
        bold: false,
        color: theme.text,
    };
    let base = SegStyle { color: Some(theme.text), ..base_style() };
    let (styles, links) = live_styles(&text, base, theme, true);
    Some(styled_live(range, text, styles, links, marks, spec, theme))
}

/// 激活单元格的排版规格:沿用表格的字号、行高;`inset` 是这一格文字左缘到阅读列左缘的距离(各列等宽)。
pub fn cell_spec(text_width: f32, theme: &Theme, m: &Metrics, cols: usize, col: usize) -> LiveSpec {
    LiveSpec {
        font_size: m.table_font(),
        line_h: 1.5,
        inset: 1.0 + col as f32 * cell_width(text_width, cols) + 1.0 + m.table_pad_x(),
        mono_box: false,
        bold: false,
        color: theme.text,
    }
}

/// 单元格里文字的折行宽度。
pub fn cell_wrap_width(text_width: f32, m: &Metrics, cols: usize) -> f32 {
    (cell_width(text_width, cols) - 1.0 - 2.0 * m.table_pad_x()).max(1.0)
}

/// 每一列的宽度:表格两侧各一条边框,各列等分。
fn cell_width(text_width: f32, cols: usize) -> f32 {
    (text_width.min(COLUMN_W) - 2.0) / cols.max(1) as f32
}

/// 激活内容收尾:输入法预编辑加下划线,选区上底色,产出绘制与整形共用的 runs。
fn styled_live(
    range: Range<usize>,
    text: String,
    mut styles: Vec<(Range<usize>, SegStyle)>,
    links: Vec<(Range<usize>, String)>,
    marks: &LiveMarks,
    spec: LiveSpec,
    theme: &Theme,
) -> LiveContent {
    // 样式与标记都是全文坐标,换算成显示文本里的区间
    let to_display = |r: &Range<usize>| r.start.saturating_sub(range.start)..r.end.saturating_sub(range.start);
    if let Some(marked) = &marks.marked {
        styles = underline_range(styles, &to_display(marked));
    }
    let selections: Vec<Range<usize>> =
        marks.selection.iter().map(to_display).filter(|sel| !sel.is_empty()).collect();
    let (mut matches, mut current) = (Vec::new(), Vec::new());
    for (range, is_current) in &marks.search {
        if *is_current {
            current.push(to_display(range));
        } else {
            matches.push(to_display(range));
        }
    }
    let runs = build_runs_marked(&text, &styles, theme, spec.color, &selections, &matches, &current);
    LiveContent { range, text, runs, links, spec }
}

/// 激活块上要标出来的全文区间:选区(底色)、输入法预编辑(下划线,表示还没上屏)、查找匹配(底色)。
#[derive(Clone, Default)]
pub struct LiveMarks {
    pub selection: Option<Range<usize>>,
    pub marked: Option<Range<usize>>,
    /// 落在这段文字里的查找匹配,布尔值标出当前项。
    pub search: Vec<(Range<usize>, bool)>,
}

/// 给一段文本里的某个区间加下划线:在区间边界处切开样式段。
fn underline_range(styles: Vec<(Range<usize>, SegStyle)>, target: &Range<usize>) -> Vec<(Range<usize>, SegStyle)> {
    let mut out = Vec::with_capacity(styles.len() + 2);
    for (range, style) in styles {
        if range.end <= target.start || range.start >= target.end {
            out.push((range, style));
            continue;
        }
        if range.start < target.start {
            out.push((range.start..target.start, style.clone()));
        }
        let mid = range.start.max(target.start)..range.end.min(target.end);
        out.push((mid, SegStyle { underline: true, ..style.clone() }));
        if range.end > target.end {
            out.push((target.end..range.end, style));
        }
    }
    out
}

/// 激活块:文字是源码原文,排版沿用该块渲染时的样子,光标画在文字之上。
/// 列表/引用块的"逐行"活形态:光标所在行按源码显示,前后仍按阅读态渲染。
/// 前后切片直接 parse_document 后走 render_blocks 递归(切片从块边界出发,结构自洽);
/// 切片逐帧重解析的成本 = 活块的源码量,只发生在编辑中的那一个块上。
/// 刻意不改高度表:活块高度与表格估算的偏差,滚动条映射早已按近似值处理(与整块活形态一致)。
fn render_live_lines(
    ix: usize,
    block: &Block,
    theme: &Theme,
    ctx: &RenderCtx,
    opts: &RenderOptions,
) -> gpui::Div {
    let Some(r) = opts.ranges.get(ix) else { return render_live_block(block, theme, opts) };
    let cursor_line = line_range(&opts.source, opts.cursor);
    let source = &opts.source;
    // 光标行不在块内(停在块尾空行):沿用整块源码形态
    if cursor_line.end <= r.start || cursor_line.start >= r.end {
        return render_live_block(block, theme, opts);
    }
    let head = crate::markdown::parse_document(source.get(r.start..cursor_line.start).unwrap_or(""));
    let tail = crate::markdown::parse_document(source.get(cursor_line.end..r.end).unwrap_or(""));
    // 光标行:与整块活形态同一套正文构建(样式、光标、源码坐标映射都在 live_doc 里)
    let line_el = live_doc(ix, block, cursor_line.clone(), theme, opts).into_any_element();
    let head_els = if head.blocks.is_empty() {
        Vec::new()
    } else {
        render_blocks(&head.blocks, theme, &ctx.child(0, 0, false), 0, false, opts)
    };
    let tail_els = if tail.blocks.is_empty() {
        Vec::new()
    } else {
        render_blocks(&tail.blocks, theme, &ctx.child(0, 0, false), 0, false, opts)
    };
    let mut container = div().flex_col().children(head_els).child(line_el).children(tail_els);
    if matches!(block, Block::Quote(_)) {
        // 与阅读态引用的左线连续:中段行补同款左线与缩进
        container = container.border_l(px(4.)).border_color(theme.quote_border).pl(px(opts.metrics.em(1.0)));
    }
    container
}

fn render_live_block(block: &Block, theme: &Theme, opts: &RenderOptions) -> gpui::Div {
    let Some(ix) = opts.live_block else { return div() };
    let range = live_range(block, opts.ranges.as_ref(), ix, opts.cursor, &opts.source);
    let el = live_doc(ix, block, range, theme, opts);
    let m = opts.metrics;
    match block {
        Block::Heading { level, .. } if heading_spec(*level).border => {
            el.pb(px(m.heading_pad_bottom(*level))).border_b_1().border_color(theme.border)
        }
        Block::Quote(_) => {
            el.border_l(px(4.)).border_color(theme.quote_border).pl(px(m.em(1.0)))
        }
        _ => el,
    }
}

/// 活块/活行的正文元素:StyledText + 光标 + 源码坐标映射(点击、IME、拖选都靠 map)。
/// 不含块级装饰(引用左线、标题下边线),调用方按需加。
fn live_doc(
    ix: usize,
    block: &Block,
    range: Range<usize>,
    theme: &Theme,
    opts: &RenderOptions,
) -> gpui::Div {
    let m = opts.metrics;
    let content = live_content(
        block,
        range.clone(),
        &opts.source,
        LiveMarks {
            selection: opts.edit_selection.clone(),
            marked: opts.marked.clone(),
            search: search_in(&opts.search, &range),
        },
        theme,
        &m,
    );
    let spec = content.spec;
    // 空块的占位空格不对应任何源码:光标钉在范围起点
    let caret_rel = if content.range.is_empty() { 0 } else { opts.cursor.saturating_sub(range.start) };
    let doc = DocText {
        id: ("md-live", ix).into(),
        text: StyledText::new(content.text.clone()).with_runs(content.runs.clone()),
        view_id: opts.view_id,
        block_ix: ix,
        map: TextMap::Source { base: range.start },
        links: std::sync::Arc::new(content.links.clone()),
        reader: None,
        caret: Some(LiveCaret {
            rel: caret_rel.min(content.text.len()),
            at_wrap_start: opts.caret_wrap_start,
            rect: opts.caret_rect.clone(),
            reveal: opts.reveal_caret.clone(),
        }),
        caret_color: opts.caret_on.then_some(theme.text),
        geoms: Some(opts.geoms.clone()),
        cell: None,
        math: MathOverlay::default(),
    };

    let el = if spec.mono_box {
        // 与渲染态的代码框同一个样子:逐行不折行,超宽横向滚动
        let scroll_state = opts.code_scrolls.borrow_mut().entry(ix).or_insert_with(HScrollState::new).clone();
        let scroll = scroll_state.handle.clone();
        let (bar_h, inset) = m.code_scroll_bar();
        let scroller = scroll_x_only(
            div()
                .id(("live-box", ix))
                .overflow_x_scroll()
                .track_scroll(&scroll)
                .px(px(m.code_pad_x()))
                .py(px(m.code_pad_y()))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.code_bg)
                .flex()
                .flex_col()
                .items_start()
                // 与渲染态的代码框一致:长行不折行,横向滚动(否则进入源码形态的一瞬间
                // 长行重新折行,文字位置整体变化,鼠标按下与拖到的字节对不上)
                .whitespace_nowrap()
                .cursor(CursorStyle::IBeam)
                .text_size(px(spec.font_size))
                .line_height(relative(spec.line_h))
                .child(doc),
        );
        let lang = if let Block::Code { lang, .. } = block { lang.as_deref() } else { None };
        div()
            .relative()
            .flex()
            .flex_col()
            .child(scroller)
            .children((!lang.unwrap_or_default().is_empty()).then(|| {
                div()
                    .absolute()
                    .bottom(px(1.))
                    .right(px(m.code_pad_x()))
                    .text_size(px(10.5))
                    .line_height(relative(1.2))
                    .font_family(theme.mono_font.clone())
                    .text_color(theme.muted)
                    .child(lang.unwrap_or_default().to_uppercase())
            }))
            .child(hscroll_bar(scroll_state, bar_h, (inset, inset, inset), theme, opts.view_id))
    } else {
        div().flex().flex_col().ml(px(spec.inset)).text_size(px(spec.font_size)).line_height(relative(spec.line_h))
            .child(doc)
    };
    el
}

/// 激活的表格单元格:文字是这一格的行内原文,排版沿用表格的字号、行高,光标画在文字之上。
fn live_cell(
    ix: usize,
    id: impl Into<ElementId>,
    pos: CellPos,
    cells: &TableCells,
    theme: &Theme,
    opts: &RenderOptions,
) -> AnyElement {
    let m = opts.metrics;
    let range = table::display(cells, &opts.source, pos, opts.cursor).unwrap_or(opts.cursor..opts.cursor);
    let marks = LiveMarks {
        selection: opts.edit_selection.clone(),
        marked: opts.marked.clone(),
        search: search_in(&opts.search, &range),
    };
    let Some(content) = cell_live(range.clone(), &opts.source, &marks, theme, &m) else {
        return div().into_any_element();
    };
    // 空格占位不对应任何源码:光标钉在单元格起点
    let caret_rel = if range.is_empty() { 0 } else { opts.cursor.saturating_sub(range.start) };
    div()
        .text_size(px(m.table_font()))
        .line_height(relative(1.5))
        .cursor(CursorStyle::IBeam)
        .child(DocText {
            id: id.into(),
            text: StyledText::new(content.text.clone()).with_runs(content.runs.clone()),
            view_id: opts.view_id,
            block_ix: ix,
            map: TextMap::Source { base: range.start },
            links: std::sync::Arc::new(content.links.clone()),
            reader: None,
            caret: Some(LiveCaret {
                rel: caret_rel.min(content.text.len()),
                at_wrap_start: opts.caret_wrap_start,
                rect: opts.caret_rect.clone(),
                reveal: opts.reveal_caret.clone(),
            }),
            caret_color: opts.caret_on.then_some(theme.text),
            geoms: Some(opts.geoms.clone()),
            cell: Some(pos),
            math: MathOverlay::default(),
        })
        .into_any_element()
}

/// 单一样式的"源码原文"文本元素:显示文本逐字节等于源码,`base` 是它在全文里的起点。
/// 阅读态由 `reader` 接管指针(代码行的拖选),并高亮 `inline_selection`(显示文本字节区间);
/// 编辑态登记几何信息(点击定位、选区高亮)。代码行、HTML 块用它。
#[allow(clippy::too_many_arguments)]
fn source_text(
    id: impl Into<ElementId>,
    block_ix: usize,
    text: String,
    base: usize,
    font_size: f32,
    line_h: f32,
    color: Hsla,
    theme: &Theme,
    opts: &RenderOptions,
    inline_selection: Option<Range<usize>>,
    reader: Option<Box<Reader>>,
    tokens: Option<&[(Range<usize>, crate::highlight::Kind)]>,
) -> AnyElement {
    let map = TextMap::Source { base };
    let mut selections = match &opts.edit_selection {
        Some(sel) if opts.editing => map.display_ranges(sel, &text),
        _ => Vec::new(),
    };
    if let Some(sel) = inline_selection {
        selections.push(sel);
    }
    let mut spans: Vec<(Range<usize>, SegStyle)> = Vec::new();
    match tokens {
        Some(tokens) if !tokens.is_empty() => {
            // token 覆盖不到的部分保持基础样式；token 按起点排序且互不重叠
            let mut cursor = 0usize;
            for (range, kind) in tokens.iter() {
                let (start, end) = (range.start, range.end);
                if start > cursor {
                    spans.push((cursor..start, base_style()));
                }
                spans.push((start..end, SegStyle { mono: true, color: Some(code_token_color(*kind, theme)), ..base_style() }));
                cursor = cursor.max(end);
            }
            if cursor < text.len() {
                spans.push((cursor..text.len(), base_style()));
            }
        }
        _ => spans.push((0..text.len(), base_style())),
    }
    let (matches, current) = display_search(&opts.search, &map, &text, base..base + text.len());
    let runs = build_runs_marked(&text, &spans, theme, color, &selections, &matches, &current);
    div()
        .text_size(px(font_size))
        .line_height(relative(line_h))
        .cursor(CursorStyle::IBeam)
        .child(DocText {
            id: id.into(),
            text: StyledText::new(text).with_runs(runs),
            view_id: opts.view_id,
            block_ix,
            map,
            links: std::sync::Arc::new(Vec::new()),
            reader,
            caret: None,
            caret_color: None,
            geoms: Some(opts.geoms.clone()),
            cell: None,
            math: MathOverlay::default(),
        })
        .into_any_element()
}

/// 代码块每一行的文字在块源码里的起点(相对块起点):围栏行之后逐行向下找。
fn code_line_bases(block_src: &str, lines: &[String]) -> Vec<usize> {
    let next_line = |pos: usize| block_src[pos..].find('\n').map_or(block_src.len(), |i| pos + i + 1);
    let mut pos = if block_src.starts_with("```") || block_src.starts_with("~~~") {
        next_line(0)
    } else {
        0
    };
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let found = (!line.is_empty())
            .then(|| block_src[pos..].find(line.as_str()))
            .flatten()
            .map_or(pos.min(block_src.len()), |off| pos + off);
        out.push(found);
        pos = next_line(found.max(pos));
    }
    out
}

/// 代码选区(显示文本里的字节区间)对应的内容:逐行取交集,行间用换行连接。
/// 显示文本里每行占 行.len()+1 个字节(行尾换行含在内);与某行区间相交才算碰到这一行,
/// 碰到的各行内容(空行就是空串)用换行连接,两端碰不到的行不产生任何字符。
fn code_selection_text(lines: &[String], line_starts: &[usize], start: usize, end: usize) -> String {
    let (start, end) = (start.min(end), start.max(end));
    // 这一行与选区相交:行的 [起点, 起点+长度+换行) 区间与 [start, end) 有重叠
    let touched = |row: usize| start < line_starts[row] + lines[row].len() + 1 && end > line_starts[row];
    let Some(first) = (0..lines.len()).find(|&row| touched(row)) else {
        return String::new();
    };
    let last = (0..lines.len()).rev().find(|&row| touched(row)).unwrap_or(first);
    (first..=last)
        .map(|row| {
            let line = &lines[row];
            let (lo, hi) = (line_starts[row], line_starts[row] + line.len());
            let (a, b) = (start.max(lo).min(hi), end.max(lo).min(hi));
            if a < b { line[a - lo..b - lo].to_string() } else { String::new() }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 一段多行文本的整形结果,坐标是相对的(原点在文字左上角)。
/// 只服务键盘导航的"像素 ↔ 字节"换算;与绘制走同一套整形,结果一致。
pub struct ShapedText {
    lines: Vec<WrappedLine>,
    line_height: f32,
    len: usize,
}

impl ShapedText {
    /// 文字内某点(相对坐标)对应的字节偏移;落在行首之前/行尾之后时取行首/行尾。
    /// `lines` 的每一项是一个硬行,折行后占多个视觉行。
    pub fn index_for_position(&self, x: f32, y: f32) -> usize {
        let mut line_top = 0.0f32;
        let mut line_start_ix = 0usize;
        for line in &self.lines {
            let line_bottom = line_top + f32::from(line.size(px(self.line_height)).height);
            if y > line_bottom {
                line_top = line_bottom;
                line_start_ix += line.len() + 1;
            } else {
                let within = point(px(x), px(y - line_top));
                let raw = line.index_for_position(within, px(self.line_height));
                return raw.unwrap_or_else(|ix| ix) + line_start_ix;
            }
        }
        line_start_ix.saturating_sub(1).min(self.len)
    }

    /// 某个字节偏移处光标的位置(相对坐标):该字所在行的左缘/字前缘。
    pub fn position_for_index(&self, index: usize) -> Option<(f32, f32)> {
        let mut line_top = 0.0f32;
        let mut line_start_ix = 0usize;
        for line in &self.lines {
            let line_end_ix = line_start_ix + line.len();
            if index < line_start_ix {
                break;
            } else if index > line_end_ix {
                line_top += f32::from(line.size(px(self.line_height)).height);
                line_start_ix = line_end_ix + 1;
            } else {
                return line
                    .position_for_index(index - line_start_ix, px(self.line_height))
                    .map(|p| (f32::from(p.x), line_top + f32::from(p.y)));
            }
        }
        None
    }

    /// 第 `row` 个视觉行的行首字节,以及它是不是折行出来的续行(否则是硬行的第一行)。
    pub fn row_start(&self, row: usize) -> Option<(usize, bool)> {
        let mut r = 0usize;
        let mut base = 0usize;
        for line in &self.lines {
            if r == row {
                return Some((base, false));
            }
            for boundary in line.wrap_boundaries() {
                r += 1;
                if r == row {
                    let glyph = &line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix];
                    return Some((base + glyph.index, true));
                }
            }
            r += 1;
            base += line.len() + 1;
        }
        None
    }

    /// 光标显示在第几个视觉行。字节正好落在折行边界上时,`at_wrap_start` 为 true 算下一行(行首),
    /// 否则算上一行(行尾);硬行的行尾总算是这一行的最后一行。
    pub fn caret_row(&self, index: usize, at_wrap_start: bool) -> Option<usize> {
        let mut row = 0usize;
        let mut base = 0usize;
        for line in &self.lines {
            for boundary in line.wrap_boundaries() {
                let end = base + line.unwrapped_layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index;
                if index < end || (index == end && !at_wrap_start) {
                    return Some(row);
                }
                row += 1;
            }
            if index <= base + line.len() {
                return Some(row);
            }
            row += 1;
            base += line.len() + 1;
        }
        (index >= self.len).then(|| row.saturating_sub(1))
    }

    /// 光标的显示位置(相对坐标):折行边界上的光标按归属画在下一行行首或上一行行尾。
    pub fn caret_position(&self, index: usize, at_wrap_start: bool) -> Option<(f32, f32)> {
        let plain = self.position_for_index(index)?;
        if !at_wrap_start {
            return Some(plain);
        }
        let row = self.caret_row(index, true)?;
        match self.caret_row(index, false) {
            // 两种归属落在同一行:不是折行边界(比如硬行行首),按普通位置画
            Some(same) if same == row => Some(plain),
            _ => Some((0.0, row as f32 * self.line_height)),
        }
    }

    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    /// 折行后的视觉行总数。
    pub fn line_count(&self) -> usize {
        self.lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum()
    }

    /// 文字的总高度(像素)。
    pub fn height(&self) -> f32 {
        self.line_height * self.lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>() as f32
    }
}

/// 按激活块的排版规格整形一段源码文本。`wrap_width` 为 None 时不折行。
pub fn shape_live(
    text_system: &gpui::WindowTextSystem,
    content: &LiveContent,
    wrap_width: Option<f32>,
) -> Option<ShapedText> {
    let lines = text_system
        .shape_text(content.text.clone().into(), px(content.spec.font_size), &content.runs, wrap_width.map(px), None)
        .ok()?;
    Some(ShapedText {
        lines: lines.into_iter().collect(),
        line_height: content.spec.font_size * content.spec.line_h,
        len: content.text.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;

    fn theme() -> Theme {
        Theme::new(
            crate::theme::ThemeName::Light,
            "Noto Sans".into(),
            "DejaVu Sans Mono".into(),
            None,
        )
    }

    /// StyledText::with_runs 的硬约束：所有 run 长度之和 == 文本字节数。
    #[test]
    fn runs_partition_the_text_exactly() {
        let theme = theme();
        let cases = [
            "**加粗**、*斜体*、`code`、~~删除~~ 混排 😄",
            "[链接文本](https://example.com/x?y=1&z=2) 尾随",
            "plain",
            "[](/empty-link)",
            "",
        ];
        for case in cases {
            let blocks = parse(case);
            for block in &blocks {
                if let Block::Paragraph(inlines) = block {
                    let f = flatten_inlines_styled(inlines, &theme);
                    assert_eq!(f.runs.iter().map(|(t, _)| t.len()).sum::<usize>(), f.text.len());
                    let runs = build_runs(&f.text, &f.runs, &theme, theme.text, &[]);
                    assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), f.text.len());
                }
            }
        }
    }

    /// 查找高亮：当前项的底色压过其它匹配和选区；匹配跨样式段时每一段都上色；区间外保持原底色。
    #[test]
    fn search_marks_take_precedence_and_follow_the_text() {
        let theme = theme();
        let text = "abc def ghi jkl";
        let styles = vec![(0..8, base_style()), (8..15, SegStyle { bold: true, ..base_style() })];
        let runs = build_runs_marked(
            &text,
            &styles,
            &theme,
            theme.text,
            &[1..4],
            &[4..10],
            &[12..15],
        );
        let mut at = 0;
        let pieces: Vec<(usize, usize, Option<Hsla>)> = runs
            .iter()
            .map(|run| {
                let piece = (at, run.len, run.background_color);
                at += run.len;
                piece
            })
            .collect();
        assert_eq!(at, text.len());
        assert_eq!(
            pieces,
            vec![
                (0, 1, None),
                (1, 3, Some(theme.selection_bg)),
                (4, 4, Some(theme.search_match_bg)),
                (8, 2, Some(theme.search_match_bg)),
                (10, 2, None),
                (12, 3, Some(theme.search_current_bg)),
            ]
        );
    }

    #[test]
    fn selection_splits_runs_and_keeps_partition() {
        let theme = theme();
        let inlines = vec![
            Inline::Text("前缀".into()),
            Inline::Code("code_span".into()),
            Inline::Text("后缀".into()),
        ];
        let f = flatten_inlines_styled(&inlines, &theme);
        // 选中“缀”的后半到行内代码段（跨段切分；字节边界合法）
        let sel = [3..6 + "code_span".len()];
        let runs = build_runs(&f.text, &f.runs, &theme, theme.text, &sel);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), f.text.len());
        assert_eq!(f.text.len(), "前缀code_span后缀".len());
    }

    fn spans(text: &str) -> Vec<(Range<usize>, bool)> {
        emoji_spans(text).into_iter().map(|(r, e)| (r.clone(), e)).collect()
    }

    #[test]
    fn emoji_spans_split_presentation_chars_and_joiners() {
        // 没有 emoji:整段一个 span(快路径)
        assert_eq!(spans("a★→∑ b"), vec![(0.."a★→∑ b".len(), false)]);
        // 默认 emoji 呈现的字符
        assert_eq!(spans("a🚀b"), vec![(0..1, false), (1..5, true), (5..6, false)]);
        // 带 VS16 的普通符号跟 VS16 留在一起
        assert_eq!(spans("x ⚠️ y"), vec![(0..2, false), (2..8, true), (8..10, false)]);
        // 零宽连接符、肤色修饰、按键符号并入 emoji 段;按键的数字本身不是
        assert_eq!(spans("👨‍👩‍👧"), vec![(0..18, true)]);
        assert_eq!(spans("1️⃣"), vec![(0..1, false), (1..7, true)]);
        assert_eq!(spans("👍🏻"), vec![(0..8, true)]);
        // 行首的零宽连接符不属于 emoji
        assert_eq!(spans("\u{200D}x"), vec![(0..4, false)]);
    }

    #[test]
    fn emoji_runs_use_the_emoji_font_only_when_configured() {
        let text = "前缀 🚀 尾缀 ⚠️";
        let font = font("Body");
        let plain = plain_runs(text, font.clone(), gpui::black(), &theme());
        assert_eq!(plain.iter().map(|r| r.len).sum::<usize>(), text.len());
        assert!(plain.iter().all(|r| r.font.family == "Body"));

        let mut theme = theme();
        theme.emoji_font = Some("Color Emoji".into());
        let runs = plain_runs(text, font, gpui::black(), &theme);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
        assert_eq!(
            runs.iter().map(|r| (r.len, r.font.family.to_string())).collect::<Vec<_>>(),
            vec![(7, "Body".into()), (4, "Color Emoji".into()), (8, "Body".into()), (6, "Color Emoji".into())]
        );
        // 富文本:加粗 emoji 仍是独立的 emoji 字体 run,其余保持加粗
        let blocks = parse("**重点 🚀 说明**");
        let Block::Paragraph(inlines) = &blocks[0] else { panic!("expected paragraph") };
        let f = flatten_inlines_styled(inlines, &theme);
        let runs = build_runs(&f.text, &f.runs, &theme, theme.text, &[]);
        assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), f.text.len());
        assert_eq!(
            runs.iter().map(|r| (r.len, r.font.family.to_string(), r.font.weight)).collect::<Vec<_>>(),
            vec![(7, "Noto Sans".into(), FontWeight::BOLD), (4, "Color Emoji".into(), FontWeight::BOLD), (7, "Noto Sans".into(), FontWeight::BOLD)]
        );
    }

    #[test]
    fn segments_cover_text_partition() {
        let theme = theme();
        let inlines = vec![
            Inline::Text("前".into()),
            Inline::Code("码".into()),
            Inline::Link { url: "/u".into(), children: vec![Inline::Text("链".into())] },
        ];
        let f = flatten_inlines_styled(&inlines, &theme);
        assert_eq!(f.segments.len(), 3);
        let mut end = 0;
        for seg in &f.segments {
            assert_eq!(seg.range.start, end, "片段必须无缝衔接");
            end = seg.range.end;
        }
        assert_eq!(end, f.text.len());
        assert_eq!(f.segments[1].kind, SegKind::Code);
        // "链" 在链接区间内
        assert!(f.links.iter().any(|(r, _)| r.contains(&f.segments[2].range.start)));
    }

    #[test]
    fn adjacent_same_style_runs_merge() {
        let theme = theme();
        let inlines = vec![
            Inline::Text("同".into()),
            Inline::Text("一段".into()),
            Inline::Strong(vec![Inline::Text("粗".into())]),
            Inline::Text("。".into()),
        ];
        let f = flatten_inlines_styled(&inlines, &theme);
        let runs = build_runs(&f.text, &f.runs, &theme, theme.text, &[]);
        assert_eq!(runs.len(), 3, "同款样式的相邻段必须合并");
        assert_eq!(runs[0].len, "同一段".len());
    }

    #[test]
    fn links_collect_byte_ranges_and_get_underline() {
        let inlines = vec![Inline::Link {
            url: "https://gpui.rs".into(),
            children: vec![Inline::Text("文A".into())],
        }];
        let f = flatten_inlines_styled(&inlines, &theme());
        assert_eq!(f.links.len(), 1);
        assert_eq!(f.links[0].0, 0.."文A".len());
        let theme = theme();
        let runs = build_runs(&f.text, &f.runs, &theme, theme.text, &[]);
        assert!(runs.iter().all(|r| r.underline.is_some()), "链接段必须带下划线");
    }

    #[test]
    fn anchor_matching_handles_numbering_and_spaces() {
        // 用户文档模式:目录链接 #2.网络架构 对应标题 "2. 网络架构"
        let toc = vec![
            crate::markdown::TocEntry { block_ix: 1, level: 1, text: "1. 集群概览".into() },
            crate::markdown::TocEntry { block_ix: 4, level: 1, text: "2. 网络架构".into() },
            crate::markdown::TocEntry {
                block_ix: 9,
                level: 1,
                text: "3.1 CNI (Container Network Interface)".into(),
            },
        ];
        assert_eq!(find_toc_by_anchor(&toc, "集群概览"), Some(1));
        assert_eq!(find_toc_by_anchor(&toc, "2.网络架构"), Some(4));
        assert_eq!(find_toc_by_anchor(&toc, "2. 网络架构"), Some(4));
        assert_eq!(find_toc_by_anchor(&toc, "3.1 CNI(ContainerNetworkInterface)"), Some(9));
        assert_eq!(find_toc_by_anchor(&toc, "不存在的章节"), None);
        // 空格写成连字符的标准锚点
        let toc = vec![crate::markdown::TocEntry { block_ix: 5, level: 2, text: "二级标题 甲".into() }];
        assert_eq!(find_toc_by_anchor(&toc, "二级标题-甲"), Some(5));
        assert_eq!(find_toc_by_anchor(&toc, "二级标题 甲"), Some(5));
        assert_eq!(find_toc_by_anchor(&toc, "二级标题乙"), None);
    }

    #[test]
    fn document_renders_without_panic() {
        // 元素构建是纯函数，不依赖窗口；只要不 panic 就算过
        let theme = theme();
        let blocks = parse(SAMPLE_MINI);
        let _ = render_document(&blocks, &theme);
    }

    /// 临时诊断：对每个块 × 每个片段选区 × 滑窗选区验证分区不变量（含本机 CLAUDE.md）。
    #[test]
    fn exhaustive_selection_partition() {
        let theme = theme();
        let sources = vec![SAMPLE_MINI.to_string(), SAMPLE_MD_FULL.to_string()];
        for (src_ix, src) in sources.iter().enumerate() {
            let blocks = parse(src);
            for (block_ix, block) in blocks.iter().enumerate() {
                let Block::Paragraph(inlines) = block else { continue };
                let f = flatten_inlines_styled(inlines, &theme);
                let check = |sel: Option<std::ops::Range<usize>>, what: String| {
                    let runs = build_runs(&f.text, &f.runs, &theme, theme.text, sel.as_slice());
                    assert_eq!(
                        runs.iter().map(|r| r.len).sum::<usize>(),
                        f.text.len(),
                        "src {src_ix} block {block_ix} {what} text={:?} sel={sel:?}",
                        f.text
                    );
                };
                check(Some(0..f.text.len()), "全段".into());
                for seg in &f.segments {
                    check(Some(seg.range.clone()), format!("片段 {:?}", seg));
                }
                for start in 0..f.text.len() {
                    let end = (start + 2).min(f.text.len());
                    if start >= end {
                        continue;
                    }
                    check(Some(start..end), format!("滑窗 {start}..{end}"));
                }
            }
        }
    }

    // ── 编辑模式:源码形态(Live Preview) ──

    /// 显示文本里哪些字节是"语法符号"(淡显的 muted 色)。
    fn syntax_bytes(text: &str, styles: &[(Range<usize>, SegStyle)]) -> String {
        let mut out = String::new();
        for (range, style) in styles {
            if style.color == Some(theme().muted) && range.len() > 0 {
                out.push_str(&text[range.clone()]);
            }
        }
        out
    }

    #[test]
    fn live_styles_dim_syntax_and_keep_inline_styles() {
        let text = "# 标题 **粗** `码` [链](https://a.b)";
        let base = SegStyle { bold: true, color: Some(theme().text), ..base_style() };
        let (styles, links) = live_styles(text, base, &theme(), false);
        // 逐字节铺满,不重不漏
        let mut pos = 0;
        for (range, _) in &styles {
            assert_eq!(range.start, pos, "样式段必须首尾相接: {range:?}");
            pos = range.end;
        }
        assert_eq!(pos, text.len());
        // 语法符号:井号前缀、星号、反引号、方括号和地址;内容文字不算
        assert_eq!(syntax_bytes(text, &styles), "# ****``[](https://a.b)");
        // 内容保留行内样式:粗体里的字是粗体,链接文字是链接色,行内代码是等宽
        let style_of = |needle: &str| {
            let at = text.find(needle).unwrap();
            styles.iter().find(|(r, _)| r.contains(&at)).map(|(_, s)| s.clone()).unwrap()
        };
        assert!(style_of("粗").bold);
        let link_style = style_of("链");
        assert_eq!(link_style.color, Some(theme().link));
        assert!(link_style.underline);
        assert!(style_of("码").mono);
        assert!(style_of("标题").bold, "块的基础粗体沿用");
        // 链接整段语法的范围给 Ctrl+点击用
        assert_eq!(links, vec![(text.find("[链]").unwrap()..text.len(), "https://a.b".to_string())]);
    }

    #[test]
    fn live_range_trims_trailing_newlines_unless_caret_is_there() {
        // "abc\n\n# H":第一块区间含行尾换行,第二块从井号开始到文末
        let para = Block::Paragraph(Vec::new());
        let code = Block::Code { lang: None, lines: Vec::new() };
        let src = "abc\n\n# H";
        let h = src.find('#').unwrap();
        let ranges = vec![0..(h - 1), h..src.len()];
        assert_eq!(live_range(&para, &ranges[..], 0, 3, src), 0..3, "光标在块内:不显示行尾换行");
        assert_eq!(live_range(&para, &ranges[..], 0, 4, src), 0..4, "光标停在块尾换行后:显示到光标所在行");
        assert_eq!(live_range(&para, &ranges[..], 1, h, src), h..src.len());
        assert_eq!(live_range(&para, &ranges[..], 1, src.len(), src), h..src.len());
        // 光标到了后面的块里:范围一路延伸到下一块,块尾的空行全显示。拖选手势冻结的
        // 活动块因此不能拿新光标来算,要沿用按下时的光标
        assert_eq!(live_range(&para, &ranges[..], 0, h, src), 0..h, "光标在下一块里");
        // 松列表的区间带上后面的空行:光标在列表里时不显示空行
        let src = "- a\n\n后文\n";
        let p = src.find("后").unwrap();
        let ranges = vec![0..p, p..src.len()];
        assert_eq!(live_range(&para, &ranges[..], 0, 3, src), 0..3);
        // 文档开头的空行:光标在那里时从那一行开始显示
        let src = "\n\n# H";
        let ranges = vec![src.find('#').unwrap()..src.len()];
        assert_eq!(live_range(&para, &ranges[..], 0, 0, src), 0..src.len());
        // 空块:空范围(渲染时用一个空格占位)
        let ranges = vec![0..0];
        assert_eq!(live_range(&para, &ranges[..], 0, 0, ""), 0..0);
        // 围栏代码块:只显示内容行,围栏行不进源码形态(点进块前后版式零位移)
        let src = "```python\nimport sgl\n\nlet x = 1;\n```\n后文";
        let start = src.find("import").unwrap();
        let close = src[start..].find("\n```").unwrap() + start + 1; // 结尾围栏行首
        let ranges = vec![0..close + 4, close + 4..src.len()];
        assert_eq!(live_range(&code, &ranges[..], 0, start, src), start..close, "围栏行不显示");
        // 空代码块(两条围栏紧挨):内容区间为空
        let src = "```python\n```\n";
        let ranges = vec![0..14, 14..15];
        assert_eq!(live_range(&code, &ranges[..], 0, 10, src), 10..10);
        // 未闭合的代码块(EOF 截断):内容到去尾换行为止
        let src = "```python\ncode";
        let ranges = vec![0..14];
        assert_eq!(live_range(&code, &ranges[..], 0, 10, src), 10..14);
        // 缩进式代码块(无围栏):去尾空行后的全区间
        let src = "    a\n    b\n";
        let ranges = vec![0..12];
        assert_eq!(live_range(&code, &ranges[..], 0, 4, src), 0..11);
    }

    #[test]
    fn code_line_bases_point_at_each_line_in_the_block_source() {
        let src = "```rust\nfn x() {}\n\nlet s = \"```\";\n```";
        let lines: Vec<String> = vec!["fn x() {}".into(), "".into(), "let s = \"```\";".into()].into();
        let bases = code_line_bases(src, &lines);
        assert_eq!(bases, vec![8, 18, 19]);
        assert_eq!(src[bases[0]..].lines().next(), Some("fn x() {}"));
        assert_eq!(src[bases[2]..].lines().next(), Some("let s = \"```\";"));
        // 缩进代码块:没有围栏,每行前面有 4 个空格
        let src = "    a\n    b\n";
        let lines: Vec<String> = vec!["a".into(), "b".into()].into();
        assert_eq!(code_line_bases(src, &lines), vec![4, 10]);
    }

    #[test]
    fn code_selection_text_takes_per_line_intersections() {
        let lines: Vec<String> = vec!["fn main() {".into(), "    let x = 42;".into(), "}".into()];
        let starts = [0, 12, 28];
        let total = 29;
        // 整块 = 各行按换行连接
        assert_eq!(code_selection_text(&lines, &starts, 0, total), lines.join("\n"));
        // 跨行片段:第一行的尾部 + 第二行的开头
        assert_eq!(code_selection_text(&lines, &starts, 8, 20), ") {\n    let ");
        // 端点压在行尾边界:不吞下一行的行首(区间左闭右开)
        assert_eq!(code_selection_text(&lines, &starts, 8, 12), ") {");
        assert_eq!(code_selection_text(&lines, &starts, 12, 16), "    ");
        // 端点顺序颠倒也一样
        assert_eq!(code_selection_text(&lines, &starts, 20, 8), ") {\n    let ");
        // 空行显示成单个空格,选区坐标取整行:整块/只选中空行
        let blank: Vec<String> = vec!["a".into(), String::new(), "b".into()];
        let blank_starts = [0, 2, 3];
        assert_eq!(code_selection_text(&blank, &blank_starts, 0, 4), "a\n\nb");
        assert_eq!(code_selection_text(&blank, &blank_starts, 1, 3), "\n");
    }

    #[test]
    fn status_label_marks_dirty_with_italic_star() {
        assert_eq!(status_file_label("doc.md", false), "doc.md");
        assert_eq!(status_file_label("doc.md", true), "doc.md*");
        // 没有修改:整段正体
        assert!(status_label_styles("doc.md", false).iter().all(|(_, s)| !s.italic));
        // 西文文件名(含星号)整段斜体;CJK 文件名保持正体,星号仍斜体
        let latin = status_label_styles("doc.md*", true);
        assert!(latin.iter().all(|(_, s)| s.italic));
        let mixed = status_label_styles("笔记.md*", true);
        let (cjk_range, cjk_style) = &mixed[0];
        assert_eq!(*cjk_range, 0.."笔记".len());
        assert!(!cjk_style.italic, "CJK 段必须正体,否则斜体回退渲染成豆腐块");
        assert!(mixed[1..].iter().all(|(_, s)| s.italic));
        for (dirty, text) in [(false, "doc.md"), (true, "doc.md*"), (true, "笔记.md*"), (false, "")] {
            let styles = status_label_styles(text, dirty);
            assert_eq!(styles.iter().map(|(r, _)| r.len()).sum::<usize>(), text.len(), "样式段必须无缝覆盖全文");
        }
    }

    #[test]
    fn text_map_converts_between_display_and_source() {
        // 渲染态:"**粗** 和 [链](u)" 显示成 "粗 和 链";区间按文字位置算出,不手数字节
        let source = "**粗** 和 [链](u)";
        let entries = vec![
            (0.."粗 和 链".find(' ').unwrap(), source.find("粗").unwrap()..source.find("粗").unwrap() + "粗".len()),
            (3..8, source.find(" 和 ").unwrap()..source.find('[').unwrap()),
            (8..11, source.find("链").unwrap()..source.find("链").unwrap() + "链".len()),
        ];
        assert_eq!(entries, vec![(0..3, 2..5), (3..8, 7..12), (8..11, 13..16)]);
        let mapped = TextMap::Mapped { base: 100, entries: std::sync::Arc::new(entries.clone()), snap: Default::default() };
        let display = "粗 和 链";
        assert_eq!(display.len(), 11);
        // 显示字节落在两个片段之间时归到前一个片段
        assert_eq!(mapped.to_source(source, 0), 2);
        assert_eq!(mapped.to_source(source, 3), 7);
        assert_eq!(mapped.to_source(source, display.len()), 16);
        // 选区落在显示文本上的区间:只选中有文字的部分,中间的语法符号被跳过,相邻区间合并成一段
        assert_eq!(mapped.display_ranges(&(2..source.len()), display), vec![0..11]);
        // 5 正好在"粗"之后:高亮从空格开始
        assert_eq!(mapped.display_ranges(&(5..source.len()), display), vec![3..11]);
        assert_eq!(mapped.display_ranges(&(2..13), display), vec![0..8]);
        assert_eq!(mapped.display_ranges(&(5..12), display), vec![3..8]);
        assert_eq!(mapped.display_ranges(&(2..5), display), vec![0..3]);
        assert_eq!(mapped.display_ranges(&(0..1), display).len(), 0, "选区在语法符号上:没有可高亮的显示文字");
        // 落在所有片段之后停在最后一个片段末尾;没有片段时是块的起点
        assert_eq!(mapped.to_source(source, 50), 16);
        let bare = TextMap::Mapped { base: 7, entries: std::sync::Arc::new(Vec::new()), snap: Default::default() };
        // 行内公式的占位：点在前半对到公式开头，点在后半对到公式结尾
        let entries = vec![(3..9, 40..48)];
        let snapped = TextMap::Mapped { base: 0, entries: std::sync::Arc::new(entries), snap: std::sync::Arc::new(vec![3..9]) };
        let source = "x".repeat(48);
        assert_eq!(snapped.to_source(&source, 3), 40);
        assert_eq!(snapped.to_source(&source, 5), 40);
        assert_eq!(snapped.to_source(&source, 6), 48);
        assert_eq!(snapped.to_source(&source, 9), 48);
        assert_eq!(snapped.to_source(&source, 10), 47, "占位之后的字节照常按比例对应");
        assert_eq!(bare.to_source(&source, 3), 7);
        // 源码形态:显示文本就是源码
        let live = TextMap::Source { base: 10 };
        assert_eq!(live.to_source("0123456789abc", 2), 12);
        assert_eq!(live.display_ranges(&(11..13), "abc"), vec![1..3]);
    }

    #[test]
    fn live_spec_keeps_block_typography() {
        let m = Metrics::new(1.0);
        let t = theme();
        let h1 = live_spec(&parse("# 标题")[0], &t, &m);
        assert_eq!(h1.font_size, m.heading_size(1));
        assert!(h1.bold && !h1.mono_box);
        let list = live_spec(&parse("- 甲\n")[0], &t, &m);
        assert_eq!(list.inset, m.list_indent());
        let quote = live_spec(&parse("> 甲\n")[0], &t, &m);
        assert_eq!(quote.inset, m.quote_pad());
        let code = live_spec(&parse("```\nx\n```\n")[0], &t, &m);
        assert!(code.mono_box);
        assert_eq!(live_wrap_width(800.0, &code), None);
        assert_eq!(live_wrap_width(900.0, &list), Some(800.0 - m.list_indent()));
    }

    /// `runs` 里覆盖 `needle` 首字节的那一段的颜色。
    fn run_color_at(content: &LiveContent, needle: &str) -> Hsla {
        let at = content.text.find(needle).unwrap();
        let mut pos = 0;
        content
            .runs
            .iter()
            .find_map(|run| {
                let range = pos..pos + run.len;
                pos = range.end;
                range.contains(&at).then_some(run.color)
            })
            .expect("runs 铺满整段文字")
    }

    #[test]
    fn live_code_block_is_highlighted_like_the_rendered_one() {
        let m = Metrics::new(1.0);
        let t = theme();
        // 光标在代码块内容里:源码形态显示的就是内容行
        let src = "```rust\n// 注释\nlet x = \"hi\" + 1;\n```\n";
        let doc = crate::markdown::parse_document(src);
        let range = live_range(&doc.blocks[0], &doc.ranges[..], 0, 12, src);
        let content = live_content(&doc.blocks[0], range, src, LiveMarks::default(), &t, &m);
        assert_eq!(content.text, "// 注释\nlet x = \"hi\" + 1;\n");
        assert_eq!(run_color_at(&content, "// 注释"), t.code_comment);
        assert_eq!(run_color_at(&content, "let"), t.code_keyword);
        assert_eq!(run_color_at(&content, "\"hi\""), t.code_string);
        assert_eq!(run_color_at(&content, "1;"), t.code_number);
        assert_eq!(run_color_at(&content, "x"), t.code_fg);
        // 认不出的语言、没有语言标注:整块是代码的基础色
        for src in ["```\nlet x = 1;\n```\n", "```brainfuck\nlet x = 1;\n```\n"] {
            let doc = crate::markdown::parse_document(src);
            let range = live_range(&doc.blocks[0], &doc.ranges[..], 0, 12, src);
            let content = live_content(&doc.blocks[0], range, src, LiveMarks::default(), &t, &m);
            assert!(content.runs.iter().all(|run| run.color == t.code_fg), "{src:?}");
        }
    }

    #[test]
    fn live_runs_partition_the_text() {
        let m = Metrics::new(1.0);
        let t = theme();
        for src in [
            "# 标题 **粗** `码`\n",
            "段落 **粗** *斜* ~~删~~ [链](u) ![图](x.png)\n",
            "- 列表 **粗**\n- [x] 任务\n  - 嵌套\n",
            "> 引用 **粗**\n",
            "```rust\nfn x() {}\n```\n",
            "| a | b |\n|---|---|\n| 1 | **2** |\n",
        ] {
            let doc = crate::markdown::parse_document(src);
            for (ix, block) in doc.blocks.iter().enumerate() {
                let range = live_range(block, &doc.ranges[..], ix, doc.ranges[ix].start, src);
                let content = live_content(block, range, src, LiveMarks::default(), &t, &m);
                assert_eq!(
                    content.runs.iter().map(|r| r.len).sum::<usize>(),
                    content.text.len(),
                    "{src:?} 块 {ix}"
                );
                // 带选区(整块)也必须恰好铺满
                let content = live_content(
                    block,
                    live_range(block, &doc.ranges[..], ix, src.len(), src),
                    src,
                    LiveMarks { selection: Some(0..src.len()), marked: Some(src.len()..src.len()), search: Vec::new() },
                    &t,
                    &m,
                );
                assert_eq!(content.runs.iter().map(|r| r.len).sum::<usize>(), content.text.len(), "{src:?} 块 {ix} 全选");
            }
        }
    }

    const SAMPLE_MINI: &str =
        "# 标题\n\n段落 **粗** `码`\n\n- 列表\n  - 嵌套\n\n> 引用\n\n| h |\n|---|\n| v |\n\n---\n";

    const SAMPLE_MD_FULL: &str = include_str!("sample.md");
}
