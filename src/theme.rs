//! 主题：浅色（Typora/GitHub 浅色观感）与深色（GitHub dark）两套配色 + 全局字号缩放。
//!
//! 所有 UI 颜色都从 `Theme` 取，禁止在渲染代码里写死颜色；文字尺寸一律经
//! `theme.size(base)` 换算，`font_scale` 实现视图菜单的放大/缩小。

use gpui::{hsla, px, rgb as gpui_rgb, Hsla, Pixels, SharedString};

use crate::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeName {
    Light,
    Dark,
}

impl ThemeName {
    pub fn toggled(self) -> Self {
        match self {
            ThemeName::Light => ThemeName::Dark,
            ThemeName::Dark => ThemeName::Light,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeName::Light => tr!("浅色"),
            ThemeName::Dark => tr!("深色"),
        }
    }
}

#[derive(Clone)]
pub struct Theme {
    pub name: ThemeName,
    pub body_font: SharedString,
    pub mono_font: SharedString,
    /// 彩色 emoji 的字体族名；系统没有则为 None（emoji 交给 gpui 自己的字体回退）。
    pub emoji_font: Option<SharedString>,
    pub font_scale: f32,

    // 文档区域
    pub bg: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
    pub code_bg: Hsla,
    pub code_fg: Hsla,
    /// 代码块语法高亮：关键字 / 字符串 / 注释 / 数字（识别不了的语言不用）。
    pub code_keyword: Hsla,
    pub code_string: Hsla,
    pub code_comment: Hsla,
    pub code_number: Hsla,
    pub inline_code_fg: Hsla,
    pub inline_code_bg: Hsla,
    pub link: Hsla,
    pub selection_bg: Hsla,
    /// 文档内查找：全部匹配的底色 / 当前项的底色。
    pub search_match_bg: Hsla,
    pub search_current_bg: Hsla,
    pub image_fg: Hsla,
    /// 排版失败的公式下面那行错误提示。
    pub math_error: Hsla,
    pub quote_fg: Hsla,
    pub quote_border: Hsla,

    // 界面（菜单栏/侧边栏/状态栏）
    pub chrome_bg: Hsla,
    pub chrome_fg: Hsla,
    pub chrome_border: Hsla,
    pub chrome_hover_bg: Hsla,
    pub sidebar_active_bg: Hsla,
    pub sidebar_active_fg: Hsla,
    pub menu_bg: Hsla,
    pub menu_item_hover_bg: Hsla,
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
}

/// 代码高亮四类 token 的颜色（关键字、字符串、注释、数字），RGB 十六进制，浅色 / 深色各一套。
const LIGHT_CODE: [u32; 4] = [0xCF222E, 0x0A3069, 0x6E7781, 0x0550AE];
const DARK_CODE: [u32; 4] = [0xFF7B72, 0xA5D6FF, 0x8B949E, 0x79C0FF];

/// Callout 各种类的主色（RGB 十六进制）：面板底色、边框、图标与标题都从它调出。
/// 色相对照 Obsidian 的 callout 配色，深浅按两套主题的可读性各自取值。
const CALLOUT_LIGHT: &[(&str, u32)] = &[
    ("note", 0x0969DA),
    ("abstract", 0x0E8A83),
    ("info", 0x0969DA),
    ("todo", 0x0969DA),
    ("tip", 0x00A186),
    ("success", 0x1A7F37),
    ("question", 0x9A6700),
    ("warning", 0xBC4C00),
    ("failure", 0xCF222E),
    ("danger", 0xD1242F),
    ("bug", 0xCF222E),
    ("example", 0x8250DF),
    ("quote", 0x57606A),
];

const CALLOUT_DARK: &[(&str, u32)] = &[
    ("note", 0x4493F8),
    ("abstract", 0x2FB8B0),
    ("info", 0x4493F8),
    ("todo", 0x4493F8),
    ("tip", 0x31C4A8),
    ("success", 0x3FB950),
    ("question", 0xD29922),
    ("warning", 0xDB6D28),
    ("failure", 0xF85149),
    ("danger", 0xF85149),
    ("bug", 0xF85149),
    ("example", 0xA371F7),
    ("quote", 0x8B949E),
];

/// Callout 的配色：都从该种类的主色调出来（底色与边框是主色的低透明度版）。
#[derive(Clone, Copy)]
pub struct CalloutColors {
    /// 图标与标题的主色。
    pub fg: Hsla,
    /// 面板底色。
    pub bg: Hsla,
    /// 面板边框。
    pub border: Hsla,
}

/// Callout 种类在界面上的默认标题与图标（渲染层用）；种类名与 `markdown::callout_kind` 对得上。
pub fn callout_accent(name: ThemeName, kind: &str) -> Hsla {
    let table = if name == ThemeName::Light { CALLOUT_LIGHT } else { CALLOUT_DARK };
    rgb(table.iter().find(|(id, _)| *id == kind).or_else(|| table.first()).copied().unwrap_or(("note", 0x0969DA)).1)
}

/// 代码高亮的配色（关键字、字符串、注释、数字），RGB 十六进制。导出 HTML / PDF 时照它写颜色。
pub fn code_colors(name: ThemeName) -> [u32; 4] {
    match name {
        ThemeName::Light => LIGHT_CODE,
        ThemeName::Dark => DARK_CODE,
    }
}

fn rgb(value: u32) -> Hsla {
    gpui_rgb(value).into()
}

impl Theme {
    /// Callout 的整套配色：按种类查主色，底色与边框按深浅主题取不同透明度。
    pub fn callout(&self, kind: &str) -> CalloutColors {
        let fg = callout_accent(self.name, kind);
        let (bg_alpha, border_alpha) =
            if self.name == ThemeName::Light { (0.07, 0.40) } else { (0.12, 0.45) };
        CalloutColors { fg, bg: fg.alpha(bg_alpha), border: fg.alpha(border_alpha) }
    }

    pub fn new(
        name: ThemeName,
        body_font: SharedString,
        mono_font: SharedString,
        emoji_font: Option<SharedString>,
    ) -> Self {
        let mut theme = match name {
            ThemeName::Light => Self::light(),
            ThemeName::Dark => Self::dark(),
        };
        theme.body_font = body_font;
        theme.mono_font = mono_font;
        theme.emoji_font = emoji_font;
        theme
    }

    fn light() -> Self {
        Self {
            name: ThemeName::Light,
            body_font: ".SystemUIFont".into(),
            mono_font: "monospace".into(),
            emoji_font: None,
            font_scale: 1.0,
            bg: rgb(0xFFFFFF),
            text: rgb(0x1F2328),
            muted: rgb(0x656D76),
            border: rgb(0xD8DEE4),
            code_bg: rgb(0xF6F8FA),
            code_fg: rgb(0x383A42),
            code_keyword: rgb(LIGHT_CODE[0]),
            code_string: rgb(LIGHT_CODE[1]),
            code_comment: rgb(LIGHT_CODE[2]),
            code_number: rgb(LIGHT_CODE[3]),
            inline_code_fg: hsla(0.95, 0.63, 0.46, 1.0),
            inline_code_bg: hsla(0.04, 0.55, 0.965, 1.0),
            link: rgb(0x0969DA),
            selection_bg: hsla(0.589, 0.92, 0.445, 0.18),
            search_match_bg: hsla(0.14, 0.9, 0.55, 0.38),
            search_current_bg: hsla(0.07, 0.95, 0.5, 0.55),
            image_fg: hsla(0.36, 0.10, 0.51, 1.0),
            math_error: hsla(0.02, 0.72, 0.42, 1.0),
            quote_fg: rgb(0x656D76),
            quote_border: rgb(0xD8DEE4),
            chrome_bg: rgb(0xF6F8FA),
            chrome_fg: rgb(0x424A53),
            chrome_border: rgb(0xD8DEE4),
            chrome_hover_bg: rgb(0xE7EBF0),
            sidebar_active_bg: rgb(0xE7EBF0),
            sidebar_active_fg: rgb(0x0969DA),
            menu_bg: rgb(0xFFFFFF),
            menu_item_hover_bg: rgb(0xE7EBF0),
            scrollbar_thumb: rgb(0xC7CDD4),
            scrollbar_thumb_hover: rgb(0xA9B2BC),
        }
    }

    fn dark() -> Self {
        Self {
            name: ThemeName::Dark,
            body_font: ".SystemUIFont".into(),
            mono_font: "monospace".into(),
            emoji_font: None,
            font_scale: 1.0,
            bg: rgb(0x0D1117),
            text: rgb(0xE6EDF3),
            muted: rgb(0x8B949E),
            border: rgb(0x30363D),
            code_bg: rgb(0x161B22),
            code_fg: rgb(0xE6EDF3),
            code_keyword: rgb(DARK_CODE[0]),
            code_string: rgb(DARK_CODE[1]),
            code_comment: rgb(DARK_CODE[2]),
            code_number: rgb(DARK_CODE[3]),
            inline_code_fg: hsla(0.02, 0.85, 0.72, 1.0),
            inline_code_bg: rgb(0x2D333B),
            link: rgb(0x58A6FF),
            selection_bg: hsla(0.588, 0.85, 0.45, 0.38),
            search_match_bg: hsla(0.125, 0.85, 0.55, 0.42),
            search_current_bg: hsla(0.06, 0.95, 0.58, 0.62),
            image_fg: rgb(0x8B949E),
            math_error: hsla(0.03, 0.8, 0.64, 1.0),
            quote_fg: rgb(0x8B949E),
            quote_border: rgb(0x3D444D),
            chrome_bg: rgb(0x010409),
            chrome_fg: rgb(0xC9D1D9),
            chrome_border: rgb(0x30363D),
            chrome_hover_bg: rgb(0x1C2128),
            sidebar_active_bg: rgb(0x1C2128),
            sidebar_active_fg: rgb(0x58A6FF),
            menu_bg: rgb(0x161B22),
            menu_item_hover_bg: rgb(0x263040),
            scrollbar_thumb: rgb(0x3D444D),
            scrollbar_thumb_hover: rgb(0x6E7681),
        }
    }

    pub fn toggled_theme(&self) -> Self {
        let mut theme = Self::new(
            self.name.toggled(),
            self.body_font.clone(),
            self.mono_font.clone(),
            self.emoji_font.clone(),
        );
        theme.font_scale = self.font_scale;
        theme
    }

    /// 基准尺寸 × 缩放系数：所有文字尺寸都经此换算以支持视图放大/缩小。
    pub fn size(&self, base: f32) -> Pixels {
        px(base * self.font_scale)
    }
}

/// 从系统已安装字体里挑第一个命中的族名，都没有则退回 gpui 的系统字体占位符
/// （gpui 的 resolve_font 找不到族名会 panic，所以必须先探测）。
pub fn pick_font_family(installed: &[String], candidates: &[&str]) -> SharedString {
    candidates
        .iter()
        .find(|c| installed.iter().any(|n| n == *c))
        .map(|c| SharedString::from(c.to_string()))
        .unwrap_or_else(|| SharedString::from(".SystemUIFont"))
}

const MONO_CANDIDATES: &[&str] = &[
    "JetBrains Mono",
    "FiraCode Nerd Font",
    "Fira Code",
    "Cascadia Code",
    "Source Code Pro",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
];

const BODY_CANDIDATES: &[&str] = &["Noto Sans", "Adwaita Sans", "Ubuntu", "DejaVu Sans"];

const EMOJI_CANDIDATES: &[&str] =
    &["Noto Color Emoji", "Apple Color Emoji", "Segoe UI Emoji", "Twitter Color Emoji"];

pub fn emoji_font_candidates() -> &'static [&'static str] {
    EMOJI_CANDIDATES
}

/// 从已安装字体里挑第一个命中的族名，都没有返回 None。
pub fn pick_optional_family(installed: &[String], candidates: &[&str]) -> Option<SharedString> {
    candidates
        .iter()
        .find(|c| installed.iter().any(|n| n == *c))
        .map(|c| SharedString::from(c.to_string()))
}

pub fn mono_font_candidates() -> &'static [&'static str] {
    MONO_CANDIDATES
}

pub fn body_font_candidates() -> &'static [&'static str] {
    BODY_CANDIDATES
}
