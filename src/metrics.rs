//! 排版度量：字号、行高、块间距的唯一来源。
//!
//! 渲染（render.rs）与滚动条高度表（markdown.rs）都从这里取值，两边不可能对不上。
//! 基准取值对齐 GitHub（github-markdown-css）与 Obsidian 默认主题：
//! 正文 16px、正文类文本统一行高、块间距 1em、标题上方留白明显大于下方、
//! 紧列表相邻项 0.25em。

/// 基准字号（px）。
pub const BASE_FONT: f32 = 16.0;
/// 正文行高倍数：段落、列表项、引用、表格单元格共用同一个值，行高才会一致。
pub const LINE_H: f32 = 1.6;
/// 阅读列的文字宽度。
pub const COLUMN_W: f32 = 800.0;
/// 阅读列两侧内边距：窗口不够宽时文字也不贴窗口边。
pub const COLUMN_PAD: f32 = 32.0;
/// 通用 1px 线宽。
pub const BORDER: f32 = 1.0;
/// 图片尺寸读不出时用的固定槽位。
pub const IMAGE_SLOT_W: f32 = 640.0;
pub const IMAGE_SLOT_H: f32 = 340.0;
/// SVG 没有可靠的像素尺寸，固定显示为这个大小。
pub const SVG_W: f32 = 400.0;
pub const SVG_H: f32 = 300.0;

/// 代码块字号（em，GitHub 用 85%）。
const CODE_EM: f32 = 0.85;
/// 表格字号（em）。
const TABLE_EM: f32 = 0.9375;
/// 原样 HTML 的字号（em）。
const HTML_EM: f32 = 0.8125;

/// 标题规格，单位 em（相对基准字号）。
pub struct HeadingSpec {
    pub size: f32,
    pub line_h: f32,
    /// 标题与上一块之间应有的间距。
    pub space_above: f32,
    /// 是否带下边线（h1/h2）。
    pub border: bool,
}

pub fn heading_spec(level: u8) -> HeadingSpec {
    match level {
        1 => HeadingSpec { size: 1.75, line_h: 1.25, space_above: 2.0, border: true },
        2 => HeadingSpec { size: 1.5, line_h: 1.25, space_above: 2.0, border: true },
        3 => HeadingSpec { size: 1.25, line_h: 1.3, space_above: 1.5, border: false },
        4 => HeadingSpec { size: 1.0625, line_h: 1.4, space_above: 1.5, border: false },
        5 => HeadingSpec { size: 1.0, line_h: LINE_H, space_above: 1.5, border: false },
        _ => HeadingSpec { size: 0.875, line_h: LINE_H, space_above: 1.5, border: false },
    }
}

/// 随字号缩放的一整套排版度量。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// 字号缩放（视图菜单的放大/缩小）。
    pub scale: f32,
}

impl Metrics {
    pub const fn new(scale: f32) -> Self {
        Self { scale }
    }

    /// `v` em 换算成像素。
    pub fn em(&self, v: f32) -> f32 {
        BASE_FONT * v * self.scale
    }

    /// 正文行高（px）。
    pub fn line(&self) -> f32 {
        self.em(LINE_H)
    }

    /// 块间距：段落/列表/表格/代码块的下外边距。
    pub fn gap(&self) -> f32 {
        self.em(1.0)
    }

    /// 紧列表相邻项之间的额外间距。
    pub fn list_item_gap(&self) -> f32 {
        self.em(0.25)
    }

    /// 图片说明框（网络图片、文件缺失）：单行文字，不折行。
    pub fn image_note_line(&self) -> f32 {
        self.em(1.0)
    }

    pub fn image_note_pad_y(&self) -> f32 {
        self.em(0.375)
    }

    /// 排版失败的公式:源码下面那行错误提示的字号 / 行高,以及它与源码的间距。
    pub fn math_error_font(&self) -> f32 {
        self.em(0.8125)
    }

    pub fn math_error_line(&self) -> f32 {
        self.em(1.2)
    }

    pub fn math_error_gap(&self) -> f32 {
        self.em(0.2)
    }

    /// mermaid 图的槽位高度(固定,图集/高度表一致,渲染完成不改变条目高度)。
    pub fn mermaid_height(&self) -> f32 {
        self.em(26.0)
    }

    pub fn image_note_height(&self) -> f32 {
        self.image_note_line() + 2.0 * self.image_note_pad_y() + 2.0 * BORDER
    }

    /// 列表整体左缩进。
    pub fn list_indent(&self) -> f32 {
        self.em(0.25)
    }

    /// 列表标记列宽度：至少 1.625em，序号位数多时按位数加宽。
    pub fn marker_col(&self, digits: usize) -> f32 {
        self.em((0.62 * digits as f32 + 0.9).max(1.625))
    }

    /// 标记列与正文之间的留白。
    pub fn marker_gap(&self) -> f32 {
        self.em(0.5)
    }

    /// 一层列表占用的横向宽度。
    pub fn list_level_w(&self, digits: usize) -> f32 {
        self.list_indent() + self.marker_col(digits)
    }

    /// 引用块左边线 + 内边距占用的横向宽度。
    pub fn quote_pad(&self) -> f32 {
        4.0 + self.em(1.0)
    }

    /// Callout 面板左右边框（3 + 1 px）加内边距占用的横向宽度。
    pub fn callout_pad(&self) -> f32 {
        4.0 + 2.0 * self.callout_pad_x()
    }

    /// Callout 标题行 / 正文两侧的内边距。
    pub fn callout_pad_x(&self) -> f32 {
        self.em(0.875)
    }

    /// Callout 标题行高。
    pub fn callout_title_line(&self) -> f32 {
        self.em(1.5)
    }

    /// Callout 标题字号（比正文大半档，加粗）。
    pub fn callout_title_font(&self) -> f32 {
        self.em(1.0)
    }

    /// Callout 标题行上下的留白。
    pub fn callout_title_pad_y(&self) -> f32 {
        self.em(0.5)
    }

    /// 标题与正文之间的留白（有正文时标题下缘收窄，间距从这里补）。
    pub fn callout_body_pad_top(&self) -> f32 {
        self.em(0.75)
    }

    /// Callout 正文下的留白。
    pub fn callout_body_pad_bottom(&self) -> f32 {
        self.em(0.75)
    }

    pub fn heading_size(&self, level: u8) -> f32 {
        self.em(heading_spec(level).size)
    }

    pub fn heading_line(&self, level: u8) -> f32 {
        let spec = heading_spec(level);
        self.em(spec.size * spec.line_h)
    }

    /// 标题下边线上方的内边距（h1/h2）。
    pub fn heading_pad_bottom(&self, level: u8) -> f32 {
        let spec = heading_spec(level);
        if spec.border { self.em(0.3 * spec.size) } else { 0.0 }
    }

    pub fn heading_space_above(&self, level: u8) -> f32 {
        self.em(heading_spec(level).space_above)
    }

    pub fn code_font(&self) -> f32 {
        self.em(CODE_EM)
    }

    pub fn code_line(&self) -> f32 {
        self.em(CODE_EM * 1.5)
    }

    pub fn code_pad_y(&self) -> f32 {
        self.em(0.75)
    }

    pub fn code_pad_x(&self) -> f32 {
        self.em(1.0)
    }

    /// 代码块底部横向滑块的(厚度, 距边缘的内缩)。
    pub fn code_scroll_bar(&self) -> (f32, f32) {
        (self.em(0.375), self.em(0.25))
    }

    pub fn table_font(&self) -> f32 {
        self.em(TABLE_EM)
    }

    pub fn table_line(&self) -> f32 {
        self.em(TABLE_EM * 1.5)
    }

    pub fn table_pad_y(&self) -> f32 {
        self.em(0.375)
    }

    pub fn table_pad_x(&self) -> f32 {
        self.em(0.75)
    }

    pub fn html_font(&self) -> f32 {
        self.em(HTML_EM)
    }

    pub fn html_line(&self) -> f32 {
        self.em(HTML_EM * 1.5)
    }

    /// 分隔线与相邻块之间应有的间距。
    pub fn rule_space(&self) -> f32 {
        self.em(1.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_scales_everything_proportionally() {
        let one = Metrics::new(1.0);
        let two = Metrics::new(2.0);
        assert_eq!(one.line(), 25.6);
        assert_eq!(one.gap(), 16.0);
        assert_eq!(two.line(), one.line() * 2.0);
        assert_eq!(two.heading_size(1), one.heading_size(1) * 2.0);
        assert_eq!(two.code_line(), one.code_line() * 2.0);
    }

    #[test]
    fn headings_form_a_descending_scale() {
        let m = Metrics::new(1.0);
        let sizes: Vec<f32> = (1..=6).map(|l| m.heading_size(l)).collect();
        assert!(sizes.windows(2).all(|w| w[0] > w[1]), "{sizes:?}");
        assert_eq!(sizes[0], 28.0);
        assert_eq!(sizes[1], 24.0);
        assert_eq!(sizes[2], 20.0);
        assert_eq!(sizes[3], 17.0);
        assert_eq!(sizes[4], 16.0);
    }

    #[test]
    fn marker_column_widens_with_digits() {
        let m = Metrics::new(1.0);
        assert_eq!(m.marker_col(1), 26.0);
        assert!(m.marker_col(3) > m.marker_col(2) && m.marker_col(2) > m.marker_col(1));
    }
}
