//! typemark —— 用 Zed 开源的 GPUI 框架渲染的 Typora 风格 Markdown 阅读器与 Live Preview 编辑器。
//!
//! 要点：
//! - GPUI 是保留模式 GPU UI 框架：View（Entity）实现 `Render`，每次 `cx.notify()` 后重跑 render；
//! - Markdown 经 pulldown-cmark 解析成文档树（markdown.rs），再整体构建成 GPUI 元素树（render.rs）；
//! - 滚动容器必须 `.id()`（有状态元素）后才能 `overflow_y_scroll()`，且滚动轴必须是 flex 主轴
//!   （flex_col）：行向 flex 的滚动轴是交叉轴，子元素会被拉伸成容器高度，滚动范围恒为 0；
//! - `track_scroll` 挂上 ScrollHandle：滚轮更新 handle.offset()，目录点击用
//!   `scroll_to_top_of_item(块索引)` 立即定位（块索引 = 滚动容器直接子元素下标）；
//! - 菜单栏是自绘元素（gpui 0.2 无内置菜单控件）：anchored() 做下拉，菜单项点击与快捷键都
//!   通过 `window.dispatch_action` 派发到根节点的 on_action，逻辑只有一份；
//! - 选区/复制：双击行内代码选中代码段、双击文本选中整段，Ctrl+C 复制（ClipboardItem）；
//! - 主题：浅色/深色两套配色（theme.rs），视图菜单切换；字号缩放由 theme.font_scale 驱动。
//! - 运行：`cargo run -- [某个.md]`（无参数用内置示例）；`--selfcheck` 不开窗做纯逻辑自检；
//!   `convert` / `url` / `mcp` / `skill` 是不开窗的命令行子命令（`cli` 模块），在起图形栈之前分流。
//! - 打开 / 另存为走平台原生文件对话框（dialog.rs），Linux 没有桌面门户时退回 kdialog / zenity。
//!
//! 系统要求（Linux）：Wayland 或 X11 会话 + Vulkan 驱动（blade 渲染）+ fontconfig 字体。

// Windows 上以 GUI 子系统运行(双击不弹控制台);--selfcheck 等终端输出在 Windows 下不可见。
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use typemark::commands;
use typemark::config;
use typemark::dialog::{self, Pick};
use typemark::editor::{
    byte_at_utf16, fence_pair_to_erase, line_col_at_byte, line_range, line_start, next_char_boundary,
    next_word_boundary, backspace_kind, delete_kind, newline_kind, prev_char_boundary, prev_word_boundary, utf16_len,
    word_range, EditOp, EditorBuf, Erase, Newline,
};
/// 高度表的折行计数(小文档用真实字体整形的那一个,按需装箱)。
type LineSource = Box<dyn Fn(&[markdown::Inline], f32, f32) -> f32>;
/// 行高估算器的借用：行内内容在给定宽度下的高度；`None` 表示不估算，按行数算。
type LineSizer<'a> = Option<&'a dyn Fn(&[markdown::Inline], f32, f32) -> f32>;
use typemark::image::{self, decode_scaled, ImageBox, ImageKind, ImageKey, ImageStore};
use typemark::markdown::{self, toc_read, toc_write, Block, HeightTable, Sizer, TocEntry, TocHandle};
use typemark::markdown::LineCounter;
use typemark::session;
use typemark::math::{self, MathFont, MathRequest, MathState};
use typemark::mermaid::{self, MermaidState};
use typemark::metrics::{self, COLUMN_PAD, COLUMN_W};
use typemark::render::{
    cell_live, cell_spec, cell_wrap_width, follow_link, hscroll_bar, index_at, jump_to_heading, live_content, live_range, live_text_top,
    live_wrap_width, plain_runs, render_block_item, render_document, scroll_x_only, shape_live, shaped_line_counter, status_label_el,
    text_el, toc_entry_width, toc_entry_widths, toc_font, toc_indent, toc_shapable, toc_width_of,
    update_active_heading, CodeScrolls, DragSelect,
    Geoms, HScrollDrag, HScrollState, InlineMath, LiveMarks, LiveSpec, MathHits, RenderOptions, Selection, SelectionState,
    LiveContent, SearchMarks, ShapedText, TextGeom, TOC_ROW_H,
};
use typemark::table::{self, CellPos, TableSpot};
use typemark::tr;

use typemark::theme::{
    body_font_candidates, emoji_font_candidates, mono_font_candidates, pick_font_family,
    pick_optional_family, Theme, ThemeName,
};

mod find;
mod io;
mod keybind;
mod paste;
mod settings;
mod update;

use gpui::{
    actions, anchored, canvas, deferred, div, font, list, point, prelude::*, px, relative, size, Anchor, App,
    AsyncApp, Bounds, ClipboardItem, Context, DispatchPhase, ElementInputHandler,
    FocusHandle, HitboxBehavior, EntityInputHandler, KeyDownEvent, ListAlignment, ListOffset, ListState, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, MouseButton, Pixels, Point, SharedString, Size, TitlebarOptions, Window, WindowBounds,
    WindowOptions, UTF16Selection, img,
};

use gpui_component::link::Link as UrlLink;

const SAMPLE_MD: &str = include_str!("sample.md");
const SAMPLE_EN: &str = include_str!("sample.en.md");

/// 光标闪烁周期。光标动一下就亮满一个周期再进入明暗交替。
const CARET_BLINK: std::time::Duration = std::time::Duration::from_millis(530);

/// 崩溃恢复草稿的写盘间隔:有未写盘的修改时至多这么久就落一次盘。
const DRAFT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// 应用图标(与仓库 docs/typemark.svg 同一份),"关于"对话框里按原色光栅化显示。
const APP_ICON_SVG: &str = include_str!("../docs/typemark.svg");
static ABOUT_ICON: std::sync::OnceLock<Option<Arc<gpui::RenderImage>>> = std::sync::OnceLock::new();

/// "关于"对话框用的图标位图,只光栅化一次。
fn about_icon() -> Option<Arc<gpui::RenderImage>> {
    ABOUT_ICON.get_or_init(|| typemark::mermaid::rasterize_svg(APP_ICON_SVG, 128.0, 128.0).ok()).clone()
}

/// 菜单栏/状态栏用的内嵌图标(24×24 线条风格,绘制时按文字色染色)。
const ICON_EYE: &[u8] = include_bytes!("icons/eye.svg");
const ICON_PENCIL: &[u8] = include_bytes!("icons/pencil.svg");
const ICON_SUN: &[u8] = include_bytes!("icons/sun.svg");
const ICON_MOON: &[u8] = include_bytes!("icons/moon.svg");
const ICON_MINUS: &[u8] = include_bytes!("icons/minus.svg");
const ICON_PLUS: &[u8] = include_bytes!("icons/plus.svg");

/// 悬停提示的小浮层:gpui 没有内置 tooltip 视图,自绘一行带边框的小字。
struct TipView {
    text: SharedString,
    theme: Theme,
}

impl Render for TipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(self.theme.chrome_border)
            .bg(self.theme.menu_bg)
            .text_size(px(11.5))
            .text_color(self.theme.chrome_fg)
            .child(self.text.clone())
    }
}

/// 挂在元素上的 tooltip:悬停短暂延迟后按主题配色显示 `text`。
fn tip(text: impl Into<SharedString>, theme: Theme) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text: SharedString = text.into();
    move |_window, cx| {
        let theme = theme.clone();
        cx.new(|_| TipView { text: text.clone(), theme }).into()
    }
}

/// 目录列表的实际宽度:落在 `[内容宽, 内容宽 + 2 倍余量]` 之外时才挪到 `内容宽 + 余量`。
/// gpui 的列表宽度一变就把全部条目作废重测、整棵表重建(十万条目录约 6 ms),最宽的标题每多打
/// 一个字列表就宽一点;留余量后,内容顶到列表宽度才跟着长,缩到余量之外才跟着缩。代价是
/// 横向滚到底时右侧最多多出一段余量的空白。
fn banded_width(list_w: &mut f32, content_w: f32) -> f32 {
    const SLACK: f32 = 64.0;
    if *list_w < content_w || *list_w > content_w + 2.0 * SLACK {
        *list_w = content_w + SLACK;
    }
    *list_w
}

/// 滚动条的几何:轨道铺满 `frame_height`,上下各留 4px。返回滑块顶部的位置和可移动行程;
/// 行程也是拖动、轨道点击换算百分比的分母。拉到底时滑块下沿贴着可视区底部。
fn scrollbar_geometry(
    frame_height: gpui::Pixels,
    thumb_height: gpui::Pixels,
    percentage: f32,
) -> (gpui::Pixels, gpui::Pixels) {
    let travel = (frame_height - px(8.) - thumb_height).max(px(1.));
    (px(4.) + travel * percentage.clamp(0., 1.), travel)
}

const SIDEBAR_WIDTH: f32 = 232.;
/// 顶部菜单栏高度。
const MENU_BAR_H: f32 = 36.;
/// 超过这个大小的文档不再做全量整形(建表用估算,保证大文件打开不卡)。
const SHAPE_LIMIT_BYTES: usize = 512 * 1024;
/// 右侧滚动条占的宽度:落在这里的按下是拖滚动条,不当作点正文。
const SCROLLBAR_STRIP: f32 = 14.;
/// 滚动条拖拽状态：记录按下点相对滑块顶部的偏移
/// 滚动条拖拽:锚点(按下时的 y 与百分比)固定不变,位移按它纯增量计算,
/// 这样拖过尽头再拖回来时抓取偏移不会丢;`pct` 是当前百分比,滑块的绘制位置取自它。
#[derive(Clone, Copy)]
struct ScrollDrag {
    press_y: gpui::Pixels,
    press_pct: f32,
    pct: f32,
    /// 上次实际应用的目标（条目索引,条目内偏移按半像素取整）:
    /// 鼠标微动产生的同一目标事件直接丢弃,避免整帧重绘白跑。
    applied: Option<(usize, u32)>,
}

type DragState = Rc<RefCell<Option<ScrollDrag>>>;

/// 一次鼠标命中:源码字节、光标是否落在所在视觉行的最左边,以及落在哪个表格单元格上。
struct Hit {
    byte: usize,
    at_wrap_start: bool,
    cell: Option<CellPos>,
}

/// 一份光标状态:位置、折行边界上的归属、所在的表格单元格。活动块按源码形态显示时都看它。
/// 一件草稿活:写一份(文档路径 + 当时的全文)或删掉一份。
enum DraftJob {
    Write { file: Option<PathBuf>, text: typemark::editor::SharedText },
    Remove(Option<PathBuf>),
}

/// 一张顶层表格:攥着这一块(块按需解析,用的时候不能让回收掉),借出单元格的区间表。
#[derive(Clone)]
struct Cells(Arc<markdown::Block>);

impl std::ops::Deref for Cells {
    type Target = markdown::TableCells;

    fn deref(&self) -> &markdown::TableCells {
        match &*self.0 {
            markdown::Block::Table { cells, .. } => cells,
            _ => unreachable!("Cells 只从表格块构造"),
        }
    }
}

#[derive(Clone, Copy)]
struct CaretState {
    /// 光标位置(全文源码字节偏移)。
    cursor: usize,
    /// 光标正好在折行边界上时,是否归下一行行首(同 `Viewer::caret_wrap_start`)。
    wrap_start: bool,
    /// 光标所在的顶层表格单元格。
    cell: Option<CellPos>,
}

actions!(
    typemark,
    [
        OpenFile, ReloadSample, Quit, ZoomIn, ZoomOut, ZoomReset, ToggleTheme, ToggleSidebar,
        CopySelection, CopyAllText, CopyMarkdown, ClearSelection, ToggleEditing, SaveFile, SaveFileAs, Undo,
        Redo, Cut, Paste, SelectAll, Heading1, Heading2, Heading3, Heading4, Heading5, Heading6,
        ClearHeading, UnorderedList, OrderedList, TaskList, QuoteBlock, CodeBlock, Table, Link, Image,
        Settings, InsertTab, Find, FindNext, FindPrev, FindReplace, CopyLatex, CopyMathMl, ImportHtml, ImportWord, ImportPdf,
        ExportHtml, ExportPdf, ExportWord, ShowAbout, TableInsertRowAbove, TableInsertRowBelow, TableDeleteRow,
        TableInsertColLeft, TableInsertColRight, TableDeleteCol, CheckUpdates
    ]
);

/// 按默认快捷键绑定(测试用);正式启动走 `keybind::apply`,带上配置里的改动。
#[cfg(test)]
fn bind_keys(cx: &mut App) {
    keybind::apply(cx, &keybind::Overrides::new());
}

/// 本地文件系统 SVG 资源源:gpui 的 svg 元素按路径加载内容。
struct FsAssetSource;

impl gpui::AssetSource for FsAssetSource {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = std::fs::read(path).ok() {
            return Ok(Some(std::borrow::Cow::Owned(bytes)));
        }
        // 组件库的内置图标(icons/*.svg)编译时打进二进制
        Ok(gpui_kit_assets::Assets.load(path).ok().flatten())
    }
    fn list(&self, _path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

/// 读文档字节并解出文本：UTF-8 原样返回 `None`；带 BOM 的 UTF-16、GB18030、Big5、Shift_JIS
/// 解出编码名（这类文档以只读方式打开，保存会改掉原文件字节）。都解不出来时报错。
fn decode_document(bytes: &[u8]) -> Result<(String, Option<&'static str>), ()> {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok((text.to_string(), None));
    }
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (decoded, _, had_errors) = encoding.decode(&bytes[bom_len..]);
        if !had_errors {
            return Ok((decoded.into_owned(), Some(encoding.name())));
        }
    }
    for encoding in [encoding_rs::GB18030, encoding_rs::BIG5, encoding_rs::SHIFT_JIS] {
        let (decoded, _, had_errors) = encoding.decode(bytes);
        if !had_errors {
            return Ok((decoded.into_owned(), Some(encoding.name())));
        }
    }
    Err(())
}

/// 窗口标题:有未保存的修改时星号前缀,之后是"文件名 - Typemark"。
fn window_title(file_name: &str, dirty: bool) -> String {
    if dirty {
        format!("*{file_name} - Typemark")
    } else {
        format!("{file_name} - Typemark")
    }
}

/// 路径里的文件名;取不到时退回整个路径。
fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// 全文指纹:判断"改完又撤销回原样"之后还有没有未保存的修改。
/// 不带文件启动时打开的内置示例，按界面语言选中文版或英文版。
fn sample_text() -> &'static str {
    match typemark::i18n::current() {
        typemark::i18n::Locale::En => SAMPLE_EN,
        typemark::i18n::Locale::ZhCn => SAMPLE_MD,
    }
}

fn text_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn main() {
    // 界面文字按配置的语言来；要在读任何一句文字之前
    typemark::i18n::init();

    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--selfcheck") {
        selfcheck();
        return;
    }
    // 命令行子命令、--help、--version 和不认识的参数都不开窗，在起图形栈之前分流
    if let Some(code) = typemark::cli::dispatch(&args) {
        std::process::exit(code);
    }
    let dark = args.iter().any(|a| a == "--dark");

    let file_arg = args.iter().find(|a| !a.starts_with("--"));
    // (文本, 状态栏标签, 文档目录, 文件路径, 标题, 解码用的旧编码名, 是否从草稿恢复)
    let mut restored_from_draft = false;
    let open_from_disk = |path: &str| -> Result<(String, Option<&'static str>), String> {
        std::fs::read(path).map_err(|err| tr!("读取 {} 失败：{}", path, err)).and_then(|bytes| {
            decode_document(&bytes)
                .map_err(|()| tr!("{} 不是 UTF-8，也解不出 GB18030 / Big5 / Shift_JIS / UTF-16，改用内置示例", path))
        })
    };
    let (source, label, base_dir, file_path, title_name, read_only_encoding) = match file_arg {
        Some(path) => match open_from_disk(path) {
            Ok((text, encoding)) => {
                let path = std::path::Path::new(path);
                let base = path.parent().map(|p| p.to_path_buf());
                let file_path = PathBuf::from(path);
                let name = file_name_of(&file_path);
                let label = match encoding {
                    Some(encoding) => tr!("{} · {} 只读", name, encoding),
                    None => name.clone(),
                };
                // 上次没存完的修改还在草稿里:草稿顶上来,存不存由用户决定
                let text = match encoding {
                    None if session::draft_differs(&file_path) => session::read_draft(Some(&file_path)).unwrap_or(text),
                    _ => text,
                };
                restored_from_draft = encoding.is_none() && session::draft_differs(&file_path);
                (text, label, base, Some(file_path), name, encoding)
            }
            Err(message) => {
                eprintln!("{}", message);
                (sample_text().to_string(), tr!("内置示例（读取 {} 失败）", path), None, None, "sample.md".to_string(), None)
            }
        },
        None => {
            // 没带参数:接着上次打开的文档(草稿一并恢复);没有就试试未命名草稿;都没有用内置示例
            match session::last_file().and_then(|path| open_from_disk(&path.to_string_lossy()).ok().map(|opened| (path, opened))) {
                Some((path, (text, encoding))) => {
                    let base = path.parent().map(|p| p.to_path_buf());
                    let name = file_name_of(&path);
                    let label = match encoding {
                        Some(encoding) => tr!("{} · {} 只读", name, encoding),
                        None => name.clone(),
                    };
                    let text = match encoding {
                        None if session::draft_differs(&path) => session::read_draft(Some(&path)).unwrap_or(text),
                        _ => text,
                    };
                    restored_from_draft = encoding.is_none() && session::draft_differs(&path);
                    (text, label, base, Some(path.clone()), name, encoding)
                }
                None => match session::read_draft(None) {
                    Some(draft) => {
                        restored_from_draft = true;
                        (draft, tr!("未命名的草稿").to_string(), None, None, tr!("未命名").to_string(), None)
                    }
                    None => (
                        sample_text().to_string(),
                        tr!("内置示例 sample.md").to_string(),
                        None,
                        None,
                        "sample.md".to_string(),
                        None,
                    ),
                },
            }
        }
    };

    // SVG 资源从本地文件系统读取(gpui 默认 AssetSource 只认打包资源,
    // mermaid 渲染缓存和文档里的 .svg 图片都是绝对/相对文件路径)
    // Linux 上先筛掉本机不可用的 NVIDIA 驱动（Vulkan / EGL），gpui 初始化图形栈时才不会白白载入
    #[cfg(target_os = "linux")]
    typemark::vulkan::prepare_graphics(&config::load_or_create());

    gpui_platform::application().with_assets(FsAssetSource).run(move |cx: &mut App| {
        // 组件库(设置页的控件):窗口根节点要用它的 Root 包一层
        gpui_component::init(cx);
        gpui_component::set_locale(typemark::i18n::current().code());
        register_math_font(cx);
        // 配置文件（不存在则写出默认），附件目录供图片兜底解析
        let config = config::load_or_create();
        let attachments = Arc::new(config.attachment_search_dirs());
        // 主题：--dark 命令行优先，其次配置里上次选择；默认模式在 Viewer::new 里应用
        // 启动时从系统字体探测正文/等宽族名，避免硬编码族名在别的机器上 panic
        let installed = cx.text_system().all_font_names();
        let theme = Theme::new(
            if dark
                || (!matches!(config.theme.as_deref(), Some("light")) && config.theme.as_deref() == Some("dark"))
            {
                ThemeName::Dark
            } else {
                ThemeName::Light
            },
            pick_font_family(&installed, body_font_candidates()),
            pick_font_family(&installed, mono_font_candidates()),
            pick_optional_family(&installed, emoji_font_candidates()),
        );
        sync_component_theme(&theme, cx);

        keybind::apply(cx, &config.keybindings);
        let bounds = Bounds::centered(None, size(px(1180.), px(780.)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(window_title(&title_name, false))),
                ..Default::default()
            }),
            window_min_size: Some(size(px(760.), px(420.))),
            ..Default::default()
        },
        move |window, cx| {
            // 字体预热：文字整形懒加载，首帧若按不完整字宽折行并缓存，
            // 字体加载完成后绘制变高 → 虚拟化列表按陈旧槽位裁切 → 文字重叠。
            // 开窗回调里先整形一段含 CJK/拉丁/数字的文本，把整形缓存砸热。
            let warm = "生信AaBb123 西里尔Привет Emoji\u{1F600} 混排宽度基准";
            let _warm = window.text_system().shape_line(
                warm.to_string().into(),
                px(16.),
                &plain_runs(warm, font(theme.body_font.clone()), gpui::black(), &theme),
                None,
            );
            let opened_path = file_path.clone();
            let check_on_startup = config.check_updates;
            let viewer = cx.new(|cx| {
                let mut viewer = Viewer::new(source, label, title_name, theme, base_dir, attachments.clone(), config, file_path, cx);
                viewer.read_only_encoding = read_only_encoding;
                viewer
            });
            keybind::install_recorder(cx, &viewer);
            // Wayland 后端开窗时不应用初始标题，打开后立刻补一次（之后标题变了才再设）；
            // app_id 与 .desktop 的 StartupWMClass 保持一致，KDE 才能把窗口归组到启动器；
            // 焦点放到根节点，快捷键动作（on_action）才能被接收；关闭按钮先确认
            let focus_handle = viewer.read(cx).focus_handle.clone();
            viewer.update(cx, |viewer, _cx| viewer.sync_title(window));
            // 记下这次打开的文档,下次不带参数启动就接着它
            viewer.update(cx, |_viewer, _cx| session::set_last_file(opened_path.as_deref()));
            window.set_app_id("typemark");
            window.focus(&focus_handle, cx);
            #[cfg(debug_assertions)]
            if debug_startup_action().is_some() || debug_direct().is_some() {
                let debug_viewer = viewer.clone();
                let debug_query = std::env::var("TYPEMARK_DEBUG_FIND").ok().filter(|q| !q.is_empty());
                let debug_image = std::env::var("TYPEMARK_DEBUG_PASTE_IMAGE")
                    .ok()
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from);
                let debug_html = std::env::var("TYPEMARK_DEBUG_PASTE_HTML")
                    .ok()
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from);
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                        let _ = cx.update(|window, cx| {
                            if let Some(path) = debug_image {
                                debug_viewer.update(cx, |viewer, cx| viewer.debug_paste_image(&path, window, cx));
                                return;
                            }
                            if let Some(path) = debug_html {
                                debug_viewer.update(cx, |viewer, cx| viewer.debug_paste_html(&path, window, cx));
                                return;
                            }
                            // 不经对话框直接走一遍导入、导出、复制公式
                            if let Some((export, out, import, math, display)) = debug_direct() {
                                debug_viewer.update(cx, |viewer, cx| match (export, import, math) {
                                    (Some(format), _, _) => viewer.debug_export(&format, &out.unwrap_or_default(), window, cx),
                                    (_, Some(path), _) => viewer.debug_import(path, window, cx),
                                    (_, _, Some(latex)) => {
                                        viewer.context_display = display;
                                        viewer.context_latex = Some(latex);
                                        viewer.copy_math_ml(&CopyMathMl, window, cx)
                                    }
                                    _ => {}
                                });
                                return;
                            }
                            if let Some(action) = debug_startup_action() {
                                window.dispatch_action(action, cx);
                            }
                            if let Some(query) = debug_query {
                                debug_viewer.update(cx, |viewer, cx| viewer.debug_find_query(&query, window, cx));
                            }
                        });
                    })
                    .detach();
            }
            // 基准探针（benchmarks/latency_bench.py）：自驱动打字，落盘直方图后退出
            #[cfg(feature = "bench-profiler")]
            if let Some(Probe { path, keys, caret }) = debug_latency_args() {
                let probe_viewer = viewer.clone();
                window
                    .spawn(cx, async move |cx| latency_probe_run(Probe { path, keys, caret }, probe_viewer, cx).await)
                    .detach();
            }
            let entity = viewer.downgrade();
            window.on_window_should_close(cx, move |_window, cx| {
                entity.update(cx, |viewer, cx| viewer.confirm_before_close(cx)).unwrap_or(true)
            });
            let doc_viewer = viewer.clone();
            let viewer = cx.new(|cx| gpui_component::Root::new(viewer, window, cx));
            if restored_from_draft {
                // 恢复出来的内容还没写进文件:按"有未保存的修改"算(标题星号、退出确认都靠它);
                // saved_hash 置空 + dirty 置真,下次保存之后自然对上
                doc_viewer.update(cx, |viewer, _cx| {
                    viewer.saved_hash = None;
                    viewer.dirty = true;
                });
                // 通知要等组件库的窗口状态注册完(Root 建好)才能弹
                doc_viewer.update(cx, |viewer, cx| {
                    viewer.inform(tr!("恢复了上次没有保存的修改：保存才会写进文件，退出时选“不保存”就放弃"), false, window, cx)
                });
            }
            // 设置里开着才做的启动检查更新:后台请求 gitee.com,有新版本才提示
            if check_on_startup {
                let update_viewer = doc_viewer.clone();
                window
                    .spawn(cx, async move |cx| {
                        let result = cx.background_executor().spawn(async move { update::check() }).await;
                        let _ = cx.update(|window, cx| {
                            update_viewer.update(cx, |viewer, cx| viewer.update_checked(result, false, window, cx))
                        });
                    })
                    .detach();
            }
            viewer
        },
    )
    .detach_and_log_err(cx);
    cx.activate(true);
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum MenuKind {
    File,
    View,
    Edit,
    /// 右键弹出的插入菜单（在光标位置弹开）。
    Context,
    /// 查找栏的搜索历史（历史按钮弹开）。
    SearchHistory,
}

/// 文件菜单里"导入""导出"两个二级菜单父项和"关于"的元素编号。
const MENU_IMPORT: usize = 60;
const MENU_EXPORT: usize = 61;
const MENU_UPDATES: usize = 71;
const MENU_ABOUT: usize = 70;

/// 开发自检:调试构建下设 `TYPEMARK_DEBUG_ACTION=open|save-as|settings|find|paste`,启动一秒半后自动派发一次
/// 该动作,用来手工检查原生文件对话框、设置页、查找栏和粘贴(`paste` 读的是系统剪贴板;
/// 配合 `TYPEMARK_DEBUG_FIND=词` 预填查找词、`TYPEMARK_DEBUG_PASTE_IMAGE=路径` 指定一张图片而不碰剪贴板)。
/// 发布构建里没有这段。
#[cfg(debug_assertions)]
fn debug_startup_action() -> Option<Box<dyn gpui::Action>> {
    match std::env::var("TYPEMARK_DEBUG_ACTION").as_deref() {
        Ok("open") => Some(Box::new(OpenFile)),
        Ok("save-as") => Some(Box::new(SaveFileAs)),
        Ok("settings") => Some(Box::new(Settings)),
        Ok("find") => Some(Box::new(Find)),
        Ok("paste") => Some(Box::new(Paste)),
        Ok("export-html") => Some(Box::new(ExportHtml)),
        Ok("export-pdf") => Some(Box::new(ExportPdf)),
        Ok("export-word") => Some(Box::new(ExportWord)),
        Ok("import-html") => Some(Box::new(ImportHtml)),
        Ok("import-word") => Some(Box::new(ImportWord)),
        Ok("import-pdf") => Some(Box::new(ImportPdf)),
        Ok("about") => Some(Box::new(ShowAbout)),
        _ => None,
    }
}

/// 调试构建：不经对话框直接导入、导出、复制公式用的环境变量。
/// `TYPEMARK_DEBUG_EXPORT=html|pdf|word` 配 `TYPEMARK_DEBUG_OUT=路径`；`TYPEMARK_DEBUG_IMPORT=路径`；
/// `TYPEMARK_DEBUG_MATH=LaTeX`（独立成块的加 `TYPEMARK_DEBUG_MATH_DISPLAY=1`）。
#[cfg(debug_assertions)]
fn debug_direct() -> Option<(Option<String>, Option<PathBuf>, Option<PathBuf>, Option<String>, bool)> {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let direct = (
        var("TYPEMARK_DEBUG_EXPORT"),
        var("TYPEMARK_DEBUG_OUT").map(PathBuf::from),
        var("TYPEMARK_DEBUG_IMPORT").map(PathBuf::from),
        var("TYPEMARK_DEBUG_MATH"),
        var("TYPEMARK_DEBUG_MATH_DISPLAY").is_some(),
    );
    (direct.0.is_some() || direct.2.is_some() || direct.3.is_some()).then_some(direct)
}

/// 基准探针的输入（只在 `--features bench-profiler` 的构建里生效）：
/// `TYPEMARK_DEBUG_LATENCY=路径` 指定直方图落盘处，`TYPEMARK_DEBUG_TYPE=键数` 指定自驱动打几个键，
/// `TYPEMARK_DEBUG_CARET=字节偏移` 先把光标挪到那里再打（不设就在文档开头打）。
#[cfg(feature = "bench-profiler")]
fn debug_latency_args() -> Option<Probe> {
    let path = std::env::var("TYPEMARK_DEBUG_LATENCY").ok().filter(|p| !p.is_empty()).map(PathBuf::from)?;
    let keys = std::env::var("TYPEMARK_DEBUG_TYPE").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let caret = std::env::var("TYPEMARK_DEBUG_CARET").ok().and_then(|n| n.parse().ok());
    Some(Probe { path, keys, caret })
}

/// 基准探针的参数：直方图落盘路径、打几个键、打之前先把光标挪到哪个字节。
#[cfg(feature = "bench-profiler")]
struct Probe {
    path: PathBuf,
    keys: usize,
    caret: Option<usize>,
}

/// 基准探针主流程：等启动期过去 →（要换光标位置就先挪过去、等滚动落定）→ 落一次基线 dump
/// （扣掉启动期的帧）→ 逐键直接走编辑路径（`edit`→`type_text`，120ms/键，与真实击键的插入是
/// 同一条处理路径）→ 等最后一帧上屏 → 落盘直方图 → 退出。不依赖窗口焦点与编辑模式，桌面抢不走。
/// 剖析器记每帧"失效→上屏"（dirty→present），脚本用基线扣掉启动帧后取 p50/p95；窗口是在编辑
/// 处理完、通知重绘时才标记失效的，所以这个数不含编辑处理，击键→上屏要加上另行计时的编辑耗时
/// （`edit_ns`）。光标闪烁这类空闲重绘也在直方图里，但它们又小又快，不伤 p95。不用输入延迟
/// 直方图：gpui 里字符插入走 text-input 提交，本来就不进那个统计。
#[cfg(feature = "bench-profiler")]
async fn latency_probe_run(
    probe: Probe,
    viewer: gpui::Entity<Viewer>,
    cx: &mut gpui::AsyncWindowContext,
) {
    const KEY_INTERVAL_MS: u64 = 120;
    cx.background_executor().timer(std::time::Duration::from_millis(3000)).await;
    if let Some(at) = probe.caret {
        // 与键盘导航同一条路：光标换位置后把它那一行滚进视野
        cx.update(|window, cx| {
            viewer.update(cx, |viewer, cx| {
                viewer.buf.set_cursor(at, false);
                viewer.caret_moved(window, cx);
            })
        })
        .ok();
        cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
    }
    let base = PathBuf::from(format!("{}.base", probe.path.display()));
    cx.update(|window, _cx| latency_dump(window, &base, 0)).ok();
    // 编辑处理的总耗时:剖析器的"失效→上屏"从窗口被标记失效才起算,编辑本身在此之前
    let mut edit_ns = 0u128;
    for _ in 0..probe.keys {
        let started = std::time::Instant::now();
        let ok = cx
            .update(|window, cx| {
                viewer.update(cx, |viewer, cx| viewer.edit(|buf| buf.type_text("x"), window, cx));
            })
            .is_ok();
        edit_ns += started.elapsed().as_nanos();
        if !ok {
            break;
        }
        cx.background_executor().timer(std::time::Duration::from_millis(KEY_INTERVAL_MS)).await;
    }
    // 等最后一键的帧上屏
    cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
    cx.update(|window, _cx| latency_dump(window, &probe.path, edit_ns)).ok();
    cx.update(|_, cx| cx.quit()).ok();
}

/// 把剖析器直方图汇总成 JSON：失效→上屏、绘制耗时、输入延迟等各取样本数、p50/p95/p99/max
/// （毫秒）与原始 [纳秒, 个数] 明细对（脚本用基线 dump 扣减后自己算分位数）。
/// `edit_ns` 是这一段里编辑处理（`edit` 调用本身）的累计耗时，只有最终 dump 记。
#[cfg(feature = "bench-profiler")]
fn latency_dump(window: &gpui::Window, path: &Path, edit_ns: u128) {
    let input = window.input_latency_snapshot();
    let frames = window.frame_duration_snapshot();
    let json = format!(
        "{{\n {},\n {},\n {},\n {},\n {},\n \"mid_draw_events_dropped\": {},\n \"edit_ns\": {}\n}}\n",
        hist_json("input_latency_ms", &input.latency_histogram),
        hist_json("events_per_frame", &input.events_per_frame_histogram),
        hist_json("dirty_to_present_ms", &frames.dirty_to_present_histogram),
        hist_json("draw_ms", &frames.draw_duration_histogram),
        hist_json("present_interval_ms", &frames.present_interval_histogram),
        input.mid_draw_events_dropped,
        edit_ns,
    );
    let _ = std::fs::write(path, json);
}

/// 直方图 → JSON 片段；空直方图输出 null。raw 是 [[纳秒, 该值的样本数], …] 逐值明细。
#[cfg(feature = "bench-profiler")]
fn hist_json(tag: &str, h: &hdrhistogram::Histogram<u64>) -> String {
    if h.is_empty() {
        return format!("\"{tag}\": null");
    }
    let ms = |ns: u64| format!("{:.2}", ns as f64 / 1e6);
    let raw: Vec<String> = h
        .iter_recorded()
        .map(|item| format!("[{}, {}]", item.value_iterated_to(), item.count_at_value()))
        .collect();
    format!(
        "\"{tag}\": {{\"count\": {}, \"p50\": {}, \"p95\": {}, \"p99\": {}, \"max\": {}, \"raw_ns\": [{}]}}",
        h.len(),
        ms(h.value_at_quantile(0.5)),
        ms(h.value_at_quantile(0.95)),
        ms(h.value_at_quantile(0.99)),
        ms(h.max()),
        raw.join(", "),
    )
}

/// 把文档主题的配色同步给组件库(设置页的控件都从它取色)。
/// 先载入对应明暗模式的整套默认配色,再覆盖与应用主题有关的项,来回切换不会串色。
fn sync_component_theme(theme: &Theme, cx: &mut App) {
    use gpui_component::theme::{Theme as ComponentTheme, ThemeColor, ThemeMode};
    let dark = theme.name == ThemeName::Dark;
    ComponentTheme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    ComponentTheme::update(cx, |c| {
        c.colors = if dark { (*ThemeColor::dark()).clone() } else { (*ThemeColor::light()).clone() };
        c.background = theme.bg;
        c.foreground = theme.text;
        c.border = theme.border;
        c.muted = theme.chrome_bg;
        c.muted_foreground = theme.muted;
        c.popover = theme.menu_bg;
        c.popover_foreground = theme.chrome_fg;
        c.sidebar = theme.chrome_bg;
        c.sidebar_foreground = theme.chrome_fg;
        c.sidebar_border = theme.chrome_border;
        c.sidebar_accent = theme.sidebar_active_bg;
        c.sidebar_accent_foreground = theme.sidebar_active_fg;
        c.list_active = theme.sidebar_active_bg;
        c.list_highlight_foreground = theme.sidebar_active_fg;
        c.list_hover = theme.chrome_hover_bg;
        c.secondary = theme.chrome_bg;
        c.secondary_hover = theme.chrome_hover_bg;
        c.secondary_foreground = theme.chrome_fg;
        // 组件库里 input 是输入框的描边色,primary 是开关/复选框的选中色
        c.input = theme.border;
        c.caret = theme.text;
        c.primary = theme.link;
        c.primary_foreground = gpui::white();
        c.ring = theme.link;
        c.link = theme.link;
        c.selection = theme.selection_bg;
        c.slider_bar = theme.chrome_border;
        c.slider_thumb = theme.link;
        c.font_family = theme.body_font.clone();
        c.mono_font_family = theme.mono_font.clone();
    });
}

/// 放大弹框的内容。
#[derive(Clone)]
enum ZoomView {
    /// 本地图片：按弹框尺寸再解码一份
    Image(ImageKey),
    /// Mermaid 图表：文本 + 弹框分辨率的光栅化结果（zoom_bitmap）
    Mermaid { text: String },
}

/// 渲染层发来的放大请求。
#[derive(Clone)]
enum ZoomRequest {
    Image(String),
    Mermaid(String),
}

struct Viewer {
    /// 全文源码 + 光标/选区/撤销:文档内容的唯一来源。
    buf: EditorBuf,
    /// 全部文档块：与 list 渲染闭包共享。顶层块按需解析——常驻的只是块索引，
    /// 渲染到哪块才解析哪块（带全篇定义的文档整篇常驻）。
    blocks: markdown::Blocks,
    /// 各顶层块的源码字节区间(与 blocks 下标一一对应)。
    block_ranges: Arc<markdown::RangeTable>,
    /// YAML frontmatter 之后的位置:光标不进入 frontmatter。
    meta_end: usize,
    /// 全篇作用域的信息（有没有脚注/引用式链接定义），增量解析按它决定走窗口还是全量。
    doc_flags: markdown::DocFlags,
    /// 上次打开/保存时的全文长度：长度不同就一定脏，不必逐键算全文哈希。
    saved_len: usize,
    toc: TocHandle,
    theme: Theme,
    source_label: SharedString,
    /// 窗口标题里的文件名(当前文件名)。
    title_name: String,
    /// 上次设置给系统的窗口标题:没变就不重复设置。
    last_title: Option<String>,
    /// 旧编码文档（GBK 等）解码后只读打开：编辑/保存都会改掉原文件的字节。记下编码名。
    read_only_encoding: Option<&'static str>,
    /// 文档里有没有 CRLF 换行（状态栏的换行符标记）。载入时全文查一次，
    /// 之后只在编辑真的带进或删掉 `\r` 时重查，大文档不为此逐键扫描。
    crlf: bool,
    stats: SharedString,
    list_state: ListState,
    toc_list_state: ListState,
    /// 文档块的静态估算高度表:滚动条尺寸/位置/定位全程基于此,打开后恒定
    height_table: Arc<HeightTable>,
    toc_height_table: Arc<HeightTable>,
    doc_drag: DragState,
    toc_drag: DragState,
    /// 当前高亮的目录块索引；由绘制阶段的 canvas 回调随滚动位置刷新，
    /// 目录点击时直接写入以获得即时高亮（绘制回调随后校准）。
    active_block_ix: Rc<Cell<Option<usize>>>,
    selection: SelectionState,
    last_click: Rc<RefCell<Option<(std::time::Instant, usize, usize)>>>,
    open_menu: Option<MenuKind>,
    /// 打开中的菜单弹窗位置:判断"点击是否落在菜单外"。
    menu_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>>,
    /// 文件菜单里展开着的二级菜单(父项的编号);主菜单一关它也关。
    submenu_open: Option<usize>,
    /// 二级菜单弹层和它各个父项的位置:弹层记给"点外面关菜单"用,父项位置用来决定弹层画在哪。
    submenu_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>>,
    submenu_anchors: Rc<RefCell<std::collections::BTreeMap<usize, Bounds<gpui::Pixels>>>>,
    /// 窗口内容区的大小(二级菜单贴边时要往回翻)。
    window_size: Size<Pixels>,
    /// 右键菜单的弹出位置（窗口坐标）。
    context_menu_point: Option<Point<Pixels>>,
    /// 点击放大的弹框内容（预览模式点图片 / Mermaid 图）；None = 关闭。
    zoom: Option<ZoomView>,
    /// 渲染层发来的放大请求（渲染闭包只推队列，由滚动画布统一派发）。
    zoom_queue: Rc<RefCell<Vec<ZoomRequest>>>,
    /// Mermaid 弹框图渲染中/完成的状态。
    zoom_bitmap: Option<Result<Arc<gpui::RenderImage>, String>>,
    /// 设置页是否打开。
    show_settings: bool,
    /// 设置页的状态(选中的分类、搜索词);关掉就丢弃,下次打开回到第一页。
    settings_state: Option<gpui::Entity<settings::SettingsState>>,
    /// 设置页"默认缩放"的滑块。
    zoom_slider: gpui::Entity<settings::SliderState>,
    /// "命令行与 AI"页里选中的助手:技能文件的落点、MCP 片段按它来。
    cli_assistant: &'static str,
    _subscriptions: Vec<gpui::Subscription>,
    /// 文档内查找:查找栏开着时的状态(输入框、匹配、当前项)。
    find: Option<find::FindState>,
    /// 上次的查找词:F3 在查找栏关着时也能接着找,重新打开时沿用。
    last_query: String,
    /// 上次选的"区分大小写",重新打开查找栏时沿用。
    find_case_sensitive: bool,
    /// 上次选的"全词匹配",重新打开查找栏时沿用。
    find_whole_word: bool,
    /// 上次选的"正则模式",重新打开查找栏时沿用。
    find_regex: bool,
    /// 本会话的搜索历史(最新的在前):查找栏的历史按钮弹出来选用。会话级,不写进配置。
    search_history: Vec<String>,
    /// 当前项还差几拍才滚到位(预览模式要先滚到块、下一帧才对得到行)。
    find_reveal: u8,
    _find_subscriptions: Vec<gpui::Subscription>,
    /// 粘贴图片时文档还没有保存路径:等"另存为"存好了再存这些图片。
    pending_images: Option<Vec<paste::PendingImage>>,
    /// 有文件正拖过窗口:沿窗口内缘画一圈虚线框,提示松手就能打开 / 插入。
    drag_hover: Rc<Cell<bool>>,
    /// 预览模式下刚接到文末的内容(粘贴的图片)还要滚到视口顶部,差几拍。
    reveal_block: Option<paste::RevealBlock>,
    /// 配置的内存副本：设置界面改动后写回磁盘。
    config: config::Config,
    show_sidebar: bool,
    focus_handle: FocusHandle,
    /// 侧边栏宽度（可拖拽调整，200–480px）
    sidebar_width: Rc<Cell<f32>>,
    /// 侧边栏分隔条拖拽状态:（按下时鼠标 x,按下时侧边栏宽）
    sidebar_drag: Rc<RefCell<Option<(gpui::Pixels, f32)>>>,
    /// 当前文档目录（相对路径图片的解析基准），None 表示内置示例
    base_dir: Option<PathBuf>,
    /// 附件目录列表（配置文件），图片文档目录找不到时依次兜底
    attachments: Arc<Vec<String>>,
    /// 文档里各图片的解析结果(地址 → 本地文件及尺寸/缺失/网络),只给新出现的地址分类
    image_kinds: Arc<std::collections::HashMap<String, ImageKind>>,
    /// 已解码的图片位图缓存:解码在后台按显示尺寸进行,缓存有上限。
    images: Rc<RefCell<ImageStore>>,
    /// 当前文档路径:Ctrl+S 直接保存;内置示例没有路径,走另存为。
    file_path: Option<PathBuf>,
    /// mermaid 块的渲染状态(内容哈希 → 状态),渲染层共享。
    mermaid: Rc<RefCell<std::collections::HashMap<u64, MermaidState>>>,
    /// 首次进入视野的 mermaid 源码队列:每帧的 scroll-spy 画布取出后派发后台渲染。
    mermaid_queue: Rc<RefCell<Vec<String>>>,
    /// 已派发后台渲染的 mermaid 内容哈希,防重复派发。
    mermaid_inflight: Rc<RefCell<std::collections::HashSet<u64>>>,
    /// 公式的排版状态(缓存键 → 状态),渲染层共享。
    math: Rc<RefCell<std::collections::HashMap<u64, MathState>>>,
    /// 首次进入视野的公式排队在这里:每帧的 scroll-spy 画布取出后派发后台排版。
    math_queue: Rc<RefCell<Vec<MathRequest>>>,
    /// 已派发后台排版的公式,防重复派发。
    math_inflight: Rc<RefCell<std::collections::HashSet<u64>>>,
    /// 在 gpui 里绘制公式用的字体;数学字体没登记上时为 None(公式按源码显示)。
    math_font: Option<MathFont>,
    /// 公式里的中文等字符兜底用的正文字体族名。
    math_body_family: String,
    /// 公式排完了,高度表要在下一帧重算。
    math_dirty: bool,
    /// 这一帧画出来的公式的位置（右键"复制 LaTeX"用）。
    math_hits: MathHits,
    /// 右键点在公式上时记下它的 LaTeX，给右键菜单的"复制 LaTeX"用。
    context_latex: Option<String>,
    /// 右键点中的公式是不是独立成块的（`$$…$$`）。
    context_display: bool,
    /// 正文拖选手势状态(跨帧持久)
    drag: Rc<DragSelect>,
    /// 指针悬停在链接上的块
    link_hover: Rc<Cell<Option<usize>>>,
    /// 代码块横向滚动句柄:同一文档内跨帧复用。
    code_scrolls: CodeScrolls,
    /// 目录的横向滚动句柄(超宽标题横向查看 + 底部滑块)。
    toc_scroll: gpui::ScrollHandle,
    /// 目录内容宽度(px);换文档后置 0,下一帧重算。
    toc_w: f32,
    /// 目录列表的实际宽度:比 `toc_w` 多留一截余量,少触发 gpui 列表的整表重建(见 `toc_list_width`)。
    toc_list_w: f32,
    /// 目录每一项的内容宽度,与 [`Self::toc`] 一一对应。目录只改了一窗口时只重量换进来的
    /// 那几条,其余照旧;与目录对不上(还没量过)时是空的。
    toc_widths: Vec<f32>,
    toc_hdrag: HScrollDrag,
    /// 高度表建表时的文字宽度;0 表示待按实际宽度重建
    table_width: f32,

    // ── 编辑(Obsidian Live Preview 的块级形态) ──
    /// 预览/编辑模式开关;false 为预览:只读,保留阅读态的单击选中/双击复制/点链接。
    edit_mode: bool,
    /// 光标是否已经落下。没有光标时整篇按渲染态显示,键盘输入也不入文。
    caret_shown: bool,
    /// 光标此刻亮还是暗(闪烁节拍);光标动一下就亮起。
    caret_on: bool,
    /// 闪烁循环是否在跑:循环发现光标不再显示(退出编辑模式)就自己停掉。
    blinking: bool,
    /// 置位后的下一帧把光标滚进视野(光标刚移动过)。
    reveal_caret: Rc<Cell<bool>>,
    /// 最近一帧光标的屏幕矩形(IME 候选窗定位用)。
    caret_rect: Rc<Cell<Option<Bounds<gpui::Pixels>>>>,
    /// 本帧已绘制文本的几何登记表:鼠标位置 → 源码字节。
    geoms: Geoms,
    /// 上下移动时保持的横向位置(距当前块文字左缘的像素);横向移动或输入后作废。
    sticky_x: Option<f32>,
    /// 光标正好落在折行边界上时:true 归下一行行首,false 归上一行行尾。
    caret_wrap_start: bool,
    /// 光标所在的表格单元格(行, 列):最后一次主动进入的那一格。行尾少写的几个格位置重合,
    /// 只看光标位置分不出是哪一格,要靠它记着。
    cell: Option<CellPos>,
    /// 鼠标按住正在拖选。
    selecting: bool,
    /// 拖选手势开始时的活动块:手势期间冻结不动。手势中途块切换形态(如点进代码块多出
    /// 围栏行)会让文字回流,按下与拖到的字节就对不上;松手后才切到光标现在所在的块。
    gesture_live: Option<usize>,
    /// 拖选手势开始时的光标:活动块冻结期间,它的显示范围、活动单元格、光标位置都按这一份算。
    /// 跟着新光标算的话(新光标在别的块里),显示范围会延伸到下一块,块尾的空行全冒出来,
    /// 按下的瞬间下方内容被顶下去。
    gesture_caret: Option<CaretState>,
    /// 上一下单击按下的位置和它点中的字节:双击的第二下按它来认字。
    press: Option<(Point<gpui::Pixels>, usize, std::time::Instant)>,
    /// 文档区(列表)的文字宽度:激活块的折行与键盘导航共用。
    text_width: f32,
    /// 上次打开/保存时的全文指纹。
    saved_hash: Option<u64>,
    dirty: bool,
    /// 最近一次保存失败的原因:退出确认层里显示,提示用户重试;保存成功即清空。
    save_error: Option<String>,
    /// 有未保存的修改却要退出:正在窗口里询问(保存并退出 / 不保存 / 取消)。
    quit_prompt: bool,
    /// "关于"对话框开着:盖住正文,Esc、点遮罩或"确定"关闭。
    about_open: bool,
    /// 设置页里正在录制哪条快捷键;录制期间按键先被拦截,不触发任何动作。
    recording_key: Option<&'static str>,
    /// 录制中被拒绝的按键的原因,显示在那一条快捷键旁边。
    key_hint: Option<String>,
    /// "保存并退出"要等另存为对话框回来:保存成功才退,取消或失败就留在确认层里。
    quit_after_save: bool,
    /// 崩溃恢复的草稿:有没写盘的修改要记(节流写),清掉的时机见 `flush_draft`。
    draft_dirty: bool,
    /// 带公式的顶层块的下标（升序）。公式排完了只有这些块的高度会变，逐块改，不重扫全文。
    math_blocks: Vec<usize>,
    /// 围栏代码块的下标（升序）：增量解析据此判断编辑有没有擦到围栏定界符，不必去解析旧块。
    code_blocks: Vec<usize>,
    /// 后台正在写一份草稿。同一时刻只写一份,后面的记在 `draft_pending`,先后次序才不会乱。
    draft_writing: bool,
    draft_pending: Option<DraftJob>,
    /// 用户选了"放弃修改并退出":等在途的草稿写完、清掉草稿再退。
    quit_when_draft_settled: bool,
    /// 上次写草稿的时刻:编辑节流用,约两秒一次。
    draft_written_at: Option<std::time::Instant>,
}

impl Viewer {
    #[allow(clippy::too_many_arguments)]
    fn new(
        source: String,
        label: String,
        title_name: String,
        theme: Theme,
        base_dir: Option<PathBuf>,
        attachments: Arc<Vec<String>>,
        config: config::Config,
        file_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let start_in_edit = config.default_mode.as_deref() == Some("edit");
        // 公式绘制用的字体:数学字体 + 正文族名(公式里的中文兜底)
        let (math_font, math_body_family) = (MathFont::resolve(cx, font(theme.body_font.clone())), theme.body_font.to_string());
        // 默认缩放:打开文档时就按它排版
        let mut theme = theme;
        theme.font_scale = config.zoom();
        let zoom_slider = cx.new(|_| {
            settings::SliderState::new().min(70.0).max(200.0).step(5.0).default_value(config.zoom() * 100.0)
        });
        let subscriptions = vec![
            // 拖动中只改缩放,松手才写配置
            cx.subscribe(&zoom_slider, |viewer, _, event: &settings::SliderEvent, cx| match event {
                settings::SliderEvent::Change(value) => viewer.set_zoom(value.end() / 100.0, false, cx),
                settings::SliderEvent::Release(value) => viewer.set_zoom(value.end() / 100.0, true, cx),
            }),
            cx.observe(&zoom_slider, |_, _, cx| cx.notify()),
        ];
        let mut viewer = Self {
            buf: EditorBuf::default(),
            blocks: markdown::Blocks::default(),
            block_ranges: Arc::new(markdown::RangeTable::default()),
            meta_end: 0,
            doc_flags: markdown::DocFlags::default(),
            saved_len: 0,
            toc: TocHandle::default(),
            theme,
            source_label: label.into(),
            read_only_encoding: None,
            crlf: false,
            title_name,
            last_title: None,
            stats: String::new().into(),
            // 不用 measure_all：它会测量全部条目（大文档内存暴涨）。
            // 滚动条改用估算总高度 + scroll_to 条目级跳转（见 render_scrollbar）
            list_state: ListState::new(0, ListAlignment::Top, px(600.)),
            toc_list_state: ListState::new(0, ListAlignment::Top, px(200.)),
            height_table: Arc::new(HeightTable::uniform(0, 0.0)),
            toc_height_table: Arc::new(HeightTable::uniform(0, TOC_ROW_H)),
            doc_drag: Rc::new(RefCell::new(None)),
            toc_drag: Rc::new(RefCell::new(None)),
            active_block_ix: Rc::new(Cell::new(None)),
            selection: Rc::new(RefCell::new(None)),
            last_click: Rc::new(RefCell::new(None)),
            open_menu: None,
            menu_bounds: Rc::new(Cell::new(None)),
            submenu_open: None,
            submenu_bounds: Rc::new(Cell::new(None)),
            submenu_anchors: Rc::new(RefCell::new(std::collections::BTreeMap::new())),
            window_size: size(px(1180.), px(780.)),
            context_menu_point: None,
            zoom: None,
            zoom_queue: Rc::new(RefCell::new(Vec::new())),
            zoom_bitmap: None,
            show_settings: false,
            settings_state: None,
            zoom_slider,
            cli_assistant: typemark::cli::skill::ASSISTANTS[0].id,
            _subscriptions: subscriptions,
            find: None,
            last_query: String::new(),
            find_case_sensitive: false,
            find_whole_word: false,
            find_regex: false,
            search_history: Vec::new(),
            find_reveal: 0,
            _find_subscriptions: Vec::new(),
            pending_images: None,
            drag_hover: Rc::new(Cell::new(false)),
            reveal_block: None,
            show_sidebar: true,
            config,
            focus_handle: cx.focus_handle(),
            sidebar_width: Rc::new(Cell::new(SIDEBAR_WIDTH)),
            sidebar_drag: Rc::new(RefCell::new(None)),
            base_dir,
            attachments: attachments.clone(),
            image_kinds: Arc::new(std::collections::HashMap::new()),
            images: Rc::new(RefCell::new(ImageStore::new(image::IMAGE_CACHE_BUDGET))),
            file_path,
            mermaid: Rc::new(RefCell::new(std::collections::HashMap::new())),
            mermaid_queue: Rc::new(RefCell::new(Vec::new())),
            mermaid_inflight: Rc::new(RefCell::new(std::collections::HashSet::new())),
            math: Rc::new(RefCell::new(std::collections::HashMap::new())),
            math_queue: Rc::new(RefCell::new(Vec::new())),
            math_inflight: Rc::new(RefCell::new(std::collections::HashSet::new())),
            math_font,
            math_body_family,
            math_dirty: false,
            math_hits: Rc::new(RefCell::new(Vec::new())),
            context_latex: None,
            context_display: false,
            drag: Rc::new(DragSelect::default()),
            link_hover: Rc::new(Cell::new(None)),
            code_scrolls: Rc::new(RefCell::new(std::collections::HashMap::new())),
            toc_scroll: gpui::ScrollHandle::new(),
            toc_w: 0.0,
            toc_list_w: 0.0,
            toc_widths: Vec::new(),
            toc_hdrag: Rc::new(Cell::new(None)),
            table_width: 0.0,
            edit_mode: start_in_edit,
            caret_shown: false,
            caret_on: true,
            blinking: false,
            reveal_caret: Rc::new(Cell::new(false)),
            caret_rect: Rc::new(Cell::new(None)),
            geoms: Rc::new(RefCell::new(Vec::new())),
            sticky_x: None,
            caret_wrap_start: false,
            cell: None,
            selecting: false,
            gesture_live: None,
            gesture_caret: None,
            press: None,
            text_width: COLUMN_W,
            saved_hash: None,
            dirty: false,
            save_error: None,
            quit_prompt: false,
            quit_after_save: false,
            about_open: false,
            recording_key: None,
            key_hint: None,
            draft_dirty: false,
            draft_written_at: None,
            math_blocks: Vec::new(),
            code_blocks: Vec::new(),
            draft_writing: false,
            draft_pending: None,
            quit_when_draft_settled: false,
        };
        viewer.load_source(source, cx);
        // 草稿节流写盘的循环:kill -9 也不丢超过一个间隔的输入;实体没了(update 失败)就收摊
        cx.spawn(async move |viewer, cx| {
            loop {
                cx.background_executor().timer(DRAFT_INTERVAL).await;
                if viewer.update(cx, |viewer, cx| viewer.flush_draft(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        viewer
    }

    fn metrics(&self) -> metrics::Metrics {
        metrics::Metrics::new(self.theme.font_scale)
    }

    /// 条目尺寸变化后(缩放、文末留白)让列表重新测量条目,并保持滚动位置。
    /// 已测量的条目默认不会重测,不重测的话新尺寸会和记录的槽位对不上,文字互相重叠。
    fn remeasure_items(&self) {
        let top = self.list_state.logical_scroll_top();
        self.list_state.reset(self.blocks.len());
        self.list_state.scroll_to(top);
    }

    /// 按当前字号缩放与文字宽度重建高度表(滚动条的恒定坐标系)。
    /// 行数用真实字体整形,与绘制结果一致;过大的文档改用估算。
    fn rebuild_height_table(&mut self, width: f32, text_system: Rc<gpui::WindowTextSystem>) {
        let counter = (self.buf.text.len() <= SHAPE_LIMIT_BYTES)
            .then(|| Box::new(shaped_line_counter(self.theme.clone(), text_system, self.inline_math(false))) as LineSource);
        self.rescan(width, counter.as_deref());
    }

    /// 公式排完了（或公式显示方式改了）：只有带公式的块高度会变。逐块重算这几条的高度，
    /// 让列表重测这几条；其余块的索引、量过的尺寸照旧，滚动位置不跳。
    fn refresh_math_heights(&mut self, width: f32, text_system: Rc<gpui::WindowTextSystem>) {
        let top = self.list_state.logical_scroll_top();
        let m = self.metrics();
        let counter = (self.buf.text.len() <= SHAPE_LIMIT_BYTES)
            .then(|| Box::new(shaped_line_counter(self.theme.clone(), text_system, self.inline_math(false))) as LineSource);
        let lines: LineCounter = counter.as_deref().unwrap_or_else(|| Sizer::estimated().lines);
        let (states, typeset) = (self.math.clone(), self.math_typeset());
        let math = math_sizer(&states, lines, typeset);
        let kinds = self.image_kinds.clone();
        let images = |url: &str| kinds.get(url).map_or(ImageBox::Note, |kind| kind.box_in(&m));
        let sizer = Sizer { lines, image: &images, math: &math };
        let marked = std::mem::take(&mut self.math_blocks);
        self.height_table = Arc::new(HeightTable::with_heights(&self.height_table, |ix, height| {
            if marked.binary_search(&ix).is_ok()
                && let Some(block) = self.blocks.get(ix)
            {
                *height = markdown::top_block_height(&block, &m, width, ix, sizer);
            }
        }));
        self.math_blocks = marked;
        for &ix in &self.math_blocks {
            self.list_state.splice(ix..ix + 1, 1);
        }
        self.list_state.scroll_to(top);
    }

    /// 高度表的折行计数:小文档用真实字体整形(与绘制一致),大文档按字符宽度估算。
    fn line_sizer(&self, window: &Window) -> Option<LineSource> {
        (self.buf.text.len() <= SHAPE_LIMIT_BYTES)
            .then(|| Box::new(shaped_line_counter(self.theme.clone(), window.text_system().clone(), self.inline_math(false))) as LineSource)
    }

    /// 重新扫一遍全文:块索引、高度表、目录、图片地址表一起重建。打开文档、增量解析
    /// 拿不准退回全量、版面宽度变了都走这里。边扫边算,块扫完即丢,内存里不留整篇的块。
    fn rescan(&mut self, width: f32, lines: LineSizer) {
        let started = std::time::Instant::now();
        let m = self.metrics();
        let (states, typeset) = (self.math.clone(), self.math_typeset());
        let lines: LineCounter = lines.unwrap_or_else(|| Sizer::estimated().lines);
        let math = math_sizer(&states, lines, typeset);
        let kinds = self.image_kinds.clone();
        let images = |url: &str| kinds.get(url).map_or(ImageBox::Note, |kind| kind.box_in(&m));
        let sizer = Sizer { lines, image: &images, math: &math };
        let (mut heights, mut toc, mut urls) = (Vec::new(), Vec::new(), Vec::new());
        let (mut math_blocks, mut code_blocks) = (Vec::new(), Vec::new());
        let mut blocks = markdown::Blocks::scan(self.buf.text.clone(), |ix, block| {
            heights.push(markdown::top_block_height(block, &m, width, ix, sizer));
            if let Block::Heading { level, inlines } = block {
                toc.push(TocEntry { block_ix: ix, level: *level, text: markdown::flatten_inlines(inlines) });
            }
            if markdown::has_math(block) {
                math_blocks.push(ix);
            }
            if matches!(block, Block::Code { .. }) {
                code_blocks.push(ix);
            }
            image::collect_urls(std::slice::from_ref(block), &mut urls);
        });
        self.math_blocks = math_blocks;
        self.code_blocks = code_blocks;
        self.note_images(&urls);
        self.doc_flags = markdown::DocFlags::scan(&self.buf.text);
        blocks.ensure_nonempty();
        self.meta_end = blocks.meta_end();
        self.blocks = blocks;
        self.block_ranges = self.blocks.ranges_handle();
        self.toc = Arc::new(std::sync::RwLock::new(toc));
        self.height_table = Arc::new(HeightTable::from_heights(heights, self.height_table.tail));
        self.table_width = width;
        if std::env::var_os("GPUI_MD_PROFILE").is_some() {
            eprintln!(
                "height table: {} blocks, width {width}, total {:.0}px, {:?}",
                self.blocks.len(),
                self.height_table.total,
                started.elapsed()
            );
        }
    }

    /// 某张图片在版面里占的区域(渲染与高度表共用同一结果)。
    fn image_box(&self, url: &str, m: &metrics::Metrics) -> ImageBox {
        self.image_kinds
            .get(url)
            .map(|kind| kind.box_in(m))
            .unwrap_or(ImageBox::Note)
    }

    /// 用新的 Markdown 源文本重建文档/目录/统计，清空选区。
    fn load_source(&mut self, source: String, cx: &mut Context<Self>) {
        self.buf = EditorBuf::new(source);
        self.buf.fence_autoclose = self.config.fence_autoclose;
        self.saved_hash = Some(text_hash(&self.buf.text));
        self.saved_len = self.buf.text.len();
        self.dirty = false;
        self.crlf = self.buf.text.contains("\r\n");
        self.caret_shown = false;
        self.sticky_x = None;
        self.caret_wrap_start = false;
        self.selecting = false;
        // 换了文档:等着的粘贴图片、还差的滚动拍数都作废;排好的公式按内容缓存,留着复用
        self.pending_images = None;
        self.reveal_block = None;
        self.math_queue.borrow_mut().clear();
        self.math.borrow_mut().clear();
        self.mermaid.borrow_mut().clear();
        self.mermaid_inflight.borrow_mut().clear();

        self.active_block_ix.set(None);
        *self.selection.borrow_mut() = None;
        self.drag.mouse_down.set(false);
        self.drag.anchor.set(None);
        self.code_scrolls.borrow_mut().clear();
        // 上一篇文档的位图全部作废:连同窗口图集里的纹理一起释放
        for bitmap in self.images.borrow_mut().clear() {
            cx.drop_image(bitmap, None);
        }
        self.toc_scroll.set_offset(gpui::Point::default());
        self.toc_hdrag.set(None);
        self.toc_w = 0.0;
        // 先按默认宽度给估算表立即可用;下一帧按实际文字宽度换成精确表
        self.rescan(COLUMN_W, None);
        self.table_width = 0.0;
        self.update_stats();
        // 虚拟化列表的条目数随文档变化；reset 同时回到顶部
        self.list_state.reset(self.blocks.len());
        let count = toc_read(&self.toc).len();
        self.toc_list_state.reset(count);
        self.toc_height_table = Arc::new(HeightTable::uniform(count, TOC_ROW_H));
        if self.find.is_some() {
            self.run_find(None, cx);
        }
        // 扫描过程的临时分配都已释放，裁一次，常驻内存回到文档本身的占用
        trim_heap();
    }

    /// 状态栏的统计:块数与字符数都不重新数全文。
    fn update_stats(&mut self) {
        self.stats = tr!("{} 块 · {} 字符", self.blocks.len(), self.buf.char_count()).into();
    }

    /// 有没有未保存的修改。全文长度和上次打开/保存时不一样就一定有;一样长才值得算
    /// 一遍全文哈希(撤销回了存过的样子、换了一个字这类情况)。
    fn is_dirty(&self) -> bool {
        self.saved_hash.is_none_or(|saved| self.buf.text.len() != self.saved_len || saved != text_hash(&self.buf.text))
    }

    /// 崩溃恢复的草稿落盘(或清理)。没有未写盘的修改时把旧草稿删掉;
    /// 保存过就说明草稿和文件一致了,也删。
    fn flush_draft(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.draft_dirty) {
            return;
        }
        self.draft_written_at = Some(std::time::Instant::now());
        // 内置示例上写的东西:未命名槽位,下次不带参数启动才恢复
        self.draft_pending = Some(if self.dirty {
            DraftJob::Write { file: self.file_path.clone(), text: self.buf.text.clone() }
        } else {
            DraftJob::Remove(self.file_path.clone())
        });
        self.start_draft_job(cx);
    }

    /// 草稿写盘放到后台线程(全文是共享的只读文本,直接交过去):大文档写一次要几毫秒,
    /// 不该卡住击键。删除很便宜,当场做。
    fn start_draft_job(&mut self, cx: &mut Context<Self>) {
        if self.draft_writing {
            return;
        }
        let Some(job) = self.draft_pending.take() else { return };
        match job {
            DraftJob::Remove(file) => session::remove_draft(file.as_deref()),
            DraftJob::Write { file, text } => {
                self.draft_writing = true;
                cx.spawn(async move |viewer, cx| {
                    cx.background_executor().spawn(async move { session::write_draft(file.as_deref(), &text) }).await;
                    viewer.update(cx, |viewer, cx| {
                        viewer.draft_writing = false;
                        viewer.start_draft_job(cx);
                        if std::mem::take(&mut viewer.quit_when_draft_settled) && !viewer.draft_writing {
                            cx.quit();
                        }
                    }).ok();
                })
                .detach();
            }
        }
    }
    /// 更新检查的结论告诉用户。自动检查只在有新版本时说话,失败静默;手动检查都说。
    fn update_checked(&mut self, result: update::Check, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            update::Check::Newer { tag, url, .. } => {
                self.inform(tr!("发现新版本 {}，下载见 {}", tag, url), false, window, cx);
            }
            update::Check::UpToDate if manual => {
                self.inform(tr!("已是最新版本（v{}）", env!("CARGO_PKG_VERSION")), false, window, cx);
            }
            update::Check::Failed(reason) if manual => {
                self.notify(tr!("检查更新失败：{}", reason), window, cx);
            }
            _ => {}
        }
    }

    /// "检查更新"(文件菜单 / 快捷键):后台请求 gitee.com 的发行版列表比版本号。
    fn check_updates(&mut self, _: &CheckUpdates, window: &mut Window, cx: &mut Context<Self>) {
        let viewer = cx.entity().downgrade();
        cx.spawn_in(window, async move |_, cx| {
            let result = cx.background_executor().spawn(async move { update::check() }).await;
            let _ = cx.update(|window, cx| {
                viewer.update(cx, |viewer, cx| viewer.update_checked(result, true, window, cx))
            });
        })
        .detach();
    }

    /// 给文档里新出现的图片地址做解析(已有的复用,编辑时不必每次读文件头)。
    fn note_images(&mut self, urls: &[String]) {
        let mut kinds: Option<std::collections::HashMap<String, ImageKind>> = None;
        for url in urls {
            if !self.image_kinds.contains_key(url) {
                kinds.get_or_insert_with(|| (*self.image_kinds).clone()).insert(
                    url.clone(),
                    ImageKind::classify(url, self.base_dir.as_deref(), &self.attachments),
                );
            }
        }
        if let Some(kinds) = kinds {
            self.image_kinds = Arc::new(kinds);
        }
    }

    /// 文档里的图片地址全部重新解析一遍(换了附件目录之后)。
    fn refresh_images(&mut self) {
        let mut urls = Vec::new();
        self.blocks.for_each(|_, block| image::collect_urls(std::slice::from_ref(block), &mut urls));
        let mut kinds = std::collections::HashMap::new();
        for url in &urls {
            kinds.insert(url.clone(), ImageKind::classify(url, self.base_dir.as_deref(), &self.attachments));
        }
        self.image_kinds = Arc::new(kinds);
    }

    /// 焦点是否在编辑器自己手里(根节点、文档列表或目录)。
    /// 设置页这类组件的输入框、下拉、滑块有焦点时为假,文档相关的按键和动作要让路。
    fn editor_focused(&self, window: &Window, cx: &App) -> bool {
        window.focused(cx).is_none_or(|focused| focused == self.focus_handle)
    }

    /// 把动作包成"只在编辑器持有焦点时执行"。设置页的输入框里敲 Ctrl+Z / Ctrl+A,
    /// 按键沿焦点路径冒泡到根节点,不加这道闸会改到文档。关于对话框开着时也不执行。
    fn editor_only<A: gpui::Action>(
        handler: fn(&mut Self, &A, &mut Window, &mut Context<Self>),
    ) -> impl Fn(&mut Viewer, &A, &mut Window, &mut Context<Viewer>) + 'static {
        move |viewer, action, window, cx| {
            if viewer.editor_focused(window, cx) && !viewer.about_open {
                handler(viewer, action, window, cx);
            }
        }
    }

    /// 交给渲染层的查找高亮;查找栏没开或没有匹配时为空。
    fn find_marks(&self) -> SearchMarks {
        match &self.find {
            Some(find) if !find.matches.is_empty() => {
                SearchMarks { matches: Arc::new(find.matches.ranges().to_vec()), current: find.current }
            }
            _ => SearchMarks::default(),
        }
    }

    fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        cx.notify();
    }

    fn copy_selection(&mut self, _action: &CopySelection, _window: &mut Window, cx: &mut Context<Self>) {
        // 编辑模式:复制编辑器选区里的源码;没有选区(或在阅读模式)时退回阅读态的选区
        let text = match (self.editing(), self.buf.selection()) {
            (true, Some((a, b))) if a < b => Some(self.buf.text[a..b].to_string()),
            _ => match self.selection.borrow().as_ref() {
                Some(Selection::Inline { text, .. } | Selection::CodeBlock { text, .. }) => Some(text.clone()),
                None => None,
            },
        };
        if let Some(text) = text {
            self.copy_text(text, cx);
        }
    }

    fn clear_selection(&mut self, _action: &ClearSelection, window: &mut Window, cx: &mut Context<Self>) {
        if self.zoom.take().is_some() {
            self.zoom_bitmap = None;
            cx.notify();
            return;
        }
        if self.about_open {
            self.close_about(cx);
            return;
        }
        if self.show_settings {
            self.close_settings(window, cx);
            return;
        }
        // Esc 的优先级:先取消退出确认,再关查找栏和菜单,都没开才清选区
        if self.quit_prompt {
            self.quit_prompt = false;
            cx.notify();
            return;
        }
        if self.find.is_some() {
            self.close_find(window, cx);
            return;
        }
        if self.open_menu.take().is_some() {
            self.menu_bounds.set(None);
            cx.notify();
            return;
        }
        if self.edit_mode {
            // 编辑模式:清掉编辑器选区(光标留在原地)
            if self.buf.selection().is_some() {
                self.buf.set_cursor(self.buf.cursor, false);
                cx.notify();
            }
            return;
        }
        if self.selection.borrow_mut().take().is_some() {
            cx.notify();
        }
    }

    fn zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.scale_fonts((self.theme.font_scale + delta).clamp(config::ZOOM_MIN, config::ZOOM_MAX), cx);
    }

    /// 按新的字号缩放排版:行高/折行都随字号变化,条目重测,高度表按新字号重建。
    fn scale_fonts(&mut self, scale: f32, cx: &mut Context<Self>) {
        if (scale - self.theme.font_scale).abs() > 1e-6 {
            self.theme.font_scale = scale;
            self.table_width = 0.0;
            self.remeasure_items();
        }
        cx.notify();
    }

    /// 设置页"默认缩放":当前文档立即按新缩放排版;`save` 为真(拖动松手)时写回配置。
    fn set_zoom(&mut self, scale: f32, save: bool, cx: &mut Context<Self>) {
        let scale = scale.clamp(config::ZOOM_MIN, config::ZOOM_MAX);
        if save {
            self.config.zoom = Some(scale);
            self.config.save();
        }
        self.scale_fonts(scale, cx);
    }

    fn zoom_in(&mut self, _action: &ZoomIn, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.zoom(0.1, cx);
    }

    fn zoom_out(&mut self, _action: &ZoomOut, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.zoom(-0.1, cx);
    }

    fn zoom_reset(&mut self, _action: &ZoomReset, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.scale_fonts(1.0, cx);
    }

    fn toggle_theme(&mut self, _action: &ToggleTheme, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.theme = self.theme.toggled_theme();
        sync_component_theme(&self.theme, cx);
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _action: &ToggleSidebar, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.show_sidebar = !self.show_sidebar;
        cx.notify();
    }

    fn copy_all_text(&mut self, _action: &CopyAllText, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        let mut out = String::new();
        self.blocks.for_each(|_, block| markdown::push_plain_text(block, &mut out));
        self.copy_text(out.trim_end().to_string(), cx);
    }

    fn copy_markdown(&mut self, _action: &CopyMarkdown, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.copy_text(self.buf.text.to_string(), cx);
    }

    /// 退出(Ctrl+Q、菜单):没有未保存的修改直接退;有的话先在窗口里问一下。
    fn quit_app(&mut self, _action: &Quit, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.dirty {
            self.quit_prompt = true;
            self.about_open = false;
            cx.notify();
        } else {
            cx.quit();
        }
    }

    /// 窗口关闭按钮:没有未保存的修改可以关;有的话弹出确认,这一下不关。
    fn confirm_before_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dirty {
            return true;
        }
        // 退出确认层画在关于对话框下面,要让位给它
        self.quit_prompt = true;
        self.about_open = false;
        cx.notify();
        false
    }

    fn quit_save(&mut self, _event: &gpui::ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.save_and_quit(window, cx);
    }

    fn save_and_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quit_after_save = true;
        self.save_file(&SaveFile, window, cx);
        // 已有路径时上面已经写盘:成功就退了,失败回到确认层。还挂着说明在等另存为对话框,
        // 留在确认层里,等对话框回来再定。
        self.quit_prompt = true;
        cx.notify();
    }

    fn quit_discard(&mut self, _event: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // 用户明确不要这些修改:崩溃恢复的草稿直接清掉(不能走 flush_draft,那是"该写"的语义)。
        // 后台还有草稿在写:等它落定、把更晚的草稿写撤掉之后再清再退,否则草稿会被留在这儿
        self.draft_pending = Some(DraftJob::Remove(self.file_path.clone()));
        if self.draft_writing {
            self.quit_when_draft_settled = true;
        } else {
            self.start_draft_job(cx);
            cx.quit();
        }
    }

    fn quit_cancel(&mut self, _event: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.quit_prompt = false;
        cx.notify();
    }

    fn reload_sample(&mut self, _action: &ReloadSample, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.source_label = tr!("内置示例 sample.md").into();
        self.title_name = "sample.md".into();
        self.base_dir = None;
        self.file_path = None;
        self.load_source(sample_text().to_string(), cx);
        cx.notify();
    }

    /// 打开文档:弹平台原生对话框(Windows 系统对话框 / Linux 桌面门户),
    /// 不可用时退回 kdialog / zenity(阻塞调用,放后台执行器)。
    fn open_file_dialog(&mut self, _action: &OpenFile, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let fallback_dir = self.file_path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        cx.spawn_in(_window, async move |viewer, cx| {
            let picked = match dialog::from_open(receiver.await.unwrap_or_else(|_| Err(anyhow::anyhow!("对话框已关闭")))) {
                Pick::File(path) => Some(path),
                Pick::Unavailable => {
                    cx.background_executor()
                        .spawn(async move { dialog::open_with_desktop_tools(fallback_dir.as_deref(), dialog::MARKDOWN_FILTER) })
                        .await
                }
                Pick::Cancelled => None,
            };
            if let Some(path) = picked {
                viewer.update(cx, |viewer, cx| viewer.open_path(&path, cx))?;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    fn open_path(&mut self, path: &PathBuf, cx: &mut Context<Self>) {
        // 换文档:上一篇还没写盘的修改先把草稿落了(此刻的 dirty 还属于上一篇)
        self.draft_dirty = true;
        self.flush_draft(cx);
        self.open_decoded(path, cx);
    }

    /// 读文件并按编码解出文本：旧编码（UTF-16 / GB18030 / Big5 / Shift_JIS）只读打开。
    fn open_decoded(&mut self, path: &Path, cx: &mut Context<Self>) {
        // 菜单 / 拖入打开的文档也是"上次的文档":会话跟着更新(上一篇的草稿由 load_source 收尾)
        session::set_last_file(Some(path));
        match std::fs::read(path).map_err(|err| tr!("读取 {} 失败：{}", path.display(), err)).and_then(|bytes| {
            decode_document(&bytes).map_err(|()| tr!("{} 不是 UTF-8，也解不出 GB18030 / Big5 / Shift_JIS / UTF-16", path.display()))
        }) {
            Ok((text, encoding)) => {
                let name = file_name_of(path);
                self.read_only_encoding = encoding;
                self.source_label = match encoding {
                    Some(encoding) => tr!("{} · {} 只读", name, encoding).into(),
                    None => name.clone().into(),
                };
                self.title_name = name;
                self.base_dir = path.parent().map(|p| p.to_path_buf());
                self.file_path = Some(path.to_path_buf());
                self.load_source(text, cx);
                cx.notify();
            }
            Err(message) => eprintln!("{}", message),
        }
    }

    /// 滚动条跳转后的目录同步回调:按即将出现在视口顶部的条目算出当前章节。
    fn active_sync(&self) -> std::sync::Arc<dyn Fn(usize)> {
        let toc = self.toc.clone();
        let active = self.active_block_ix.clone();
        let toc_list = self.toc_list_state.clone();
        std::sync::Arc::new(move |top_ix| {
            update_active_heading(&toc_read(&toc), top_ix, &active, &toc_list);
        })
    }

    /// 绘制阶段的滚动同步回调：随滚动更新高亮；有变化才 notify，不会形成渲染循环。
    /// 虚拟化列表下用 logical_scroll_top 的条目索引近似定位当前章节。
    /// 本帧进入视野的图片也在这里排队，交给后台线程按显示尺寸解码。
    fn scroll_spy_canvas(
        &self,
        view_id: gpui::EntityId,
        entity: gpui::WeakEntity<Viewer>,
    ) -> gpui::Canvas<()> {
        let active_cell = self.active_block_ix.clone();
        let list_state = self.list_state.clone();
        let toc_list_state = self.toc_list_state.clone();
        let toc = self.toc.clone();
        let images = self.images.clone();
        let mermaid_queue = self.mermaid_queue.clone();
        let mermaid_inflight = self.mermaid_inflight.clone();
        let math_queue = self.math_queue.clone();
        let math_inflight = self.math_inflight.clone();
        let math_family = self.math_body_family.clone();
        let zoom_queue = self.zoom_queue.clone();
        canvas(
            move |_, _, _| {},
            move |_, (), _window, cx| {
                let top_ix = list_state.logical_scroll_top().item_ix;
                let changed = update_active_heading(&toc_read(&toc), top_ix, &active_cell, &toc_list_state);
                for key in images.borrow_mut().startable() {
                    spawn_image_decode(cx, entity.clone(), key);
                }
                // 首次进入视野的 mermaid 块在这里派发后台渲染
                for text in mermaid_queue.borrow_mut().drain(..) {
                    let key = mermaid::content_key(&text);
                    let mut inflight = mermaid_inflight.borrow_mut();
                    if inflight.insert(key) {
                        drop(inflight);
                        spawn_mermaid_render(cx, entity.clone(), text);
                    }
                }
                // 首次进入视野的公式在这里派发后台排版,同一帧见到的一起排
                let math_reqs: Vec<MathRequest> = math_queue.borrow_mut().drain(..).collect();
                if !math_reqs.is_empty() {
                    let fresh: Vec<MathRequest> = {
                        let mut inflight = math_inflight.borrow_mut();
                        math_reqs.into_iter().filter(|request| inflight.insert(request.key)).collect()
                    };
                    if !fresh.is_empty() {
                        spawn_math_typeset(cx, entity.clone(), fresh, math_family);
                    }
                }
                // 放大请求同样在渲染帧里派发（渲染闭包只推队列）
                let zoom_reqs: Vec<ZoomRequest> = zoom_queue.borrow_mut().drain(..).collect();
                if !zoom_reqs.is_empty() {
                    let _ = entity.update(cx, |viewer, cx| {
                        for req in zoom_reqs {
                            match req {
                                ZoomRequest::Image(url) => viewer.zoom_image(url, cx),
                                ZoomRequest::Mermaid(text) => viewer.zoom_mermaid(text, cx),
                            }
                        }
                    });
                }
                if changed {
                    cx.notify(view_id);
                }
            },
        )
    }
}

/// 把 glibc 留在 arena 里的空闲内存还给系统。释放掉的内存它不会主动还页，
/// 大块用完之后裁一次，常驻内存回到实际占用。
fn trim_heap() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::malloc_trim(0)
    };
}

/// 后台解码一张图片,完成后写回缓存并刷新界面;被淘汰的位图连同窗口图集纹理一起释放。
fn spawn_image_decode(cx: &mut App, entity: gpui::WeakEntity<Viewer>, key: ImageKey) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let path = key.path.clone();
        let max = key.max;
        let result = cx
            .background_executor()
            .spawn(async move {
                let result = decode_scaled(&path, max);
                // 解码的瞬时峰值(原图像素 + 缩放副本)用完即释放,不裁的话滚动长文后 RSS 停在峰值上
                trim_heap();
                result
            })
            .await;
        let _ = entity.update(cx, |viewer, cx| {
            let evicted = viewer.images.borrow_mut().finish(&key, result);
            for bitmap in evicted {
                cx.drop_image(bitmap, None);
            }
            cx.notify();
        });
    })
    .detach();
}

impl Viewer {
    // ──────────────── 编辑:状态 ────────────────

    /// 编辑模式且已落下光标:这时键盘/剪贴板操作才生效。
    fn editing(&self) -> bool {
        self.edit_mode && self.caret_shown && !self.quit_prompt && !self.about_open && self.read_only_encoding.is_none()
    }

    /// 旧编码解码出来的文档（只读）。
    fn read_only(&self) -> bool {
        self.read_only_encoding.is_some()
    }

    /// 光标可以到达的最小位置:有 frontmatter 时不进入 frontmatter(阅读态不显示它)。
    fn editable_start(&self) -> usize {
        if self.meta_end > 0 {
            self.block_ranges.first().map_or(self.buf.text.len(), |r| r.start)
        } else {
            0
        }
    }

    /// 某个源码位置所属的顶层块:块之间的空行归上面那块,第一块之前归第一块。
    fn block_at(&self, byte: usize) -> usize {
        self.block_ranges.starts_until(byte).saturating_sub(1)
    }

    /// 光标所在的块(按源码形态显示的那块);没有光标或在阅读模式时为 None。
    /// 拖选手势期间冻结在按下时的块上(见 `gesture_live`),松手后才跟随光标切换。
    fn live_block(&self) -> Option<usize> {
        if self.selecting {
            return self.gesture_live;
        }
        (self.edit_mode && self.caret_shown && !self.blocks.is_empty()).then(|| self.block_at(self.buf.cursor))
    }

    fn current_caret(&self) -> CaretState {
        CaretState { cursor: self.buf.cursor, wrap_start: self.caret_wrap_start, cell: self.active_cell() }
    }

    /// 活动块这一帧按哪份光标显示:拖选手势期间用按下时冻结的那一份,活动块本身也冻结着;
    /// 平时就是当前光标。
    fn live_caret(&self) -> CaretState {
        if self.selecting && let Some(caret) = self.gesture_caret {
            return caret;
        }
        self.current_caret()
    }

    /// 光标横向移动或输入之后:作废上下移动时保持的横向位置。
    fn caret_moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sticky_x = None;
        self.after_caret_move(window, cx);
    }

    /// 光标换位置之后的收尾:下一帧把它滚进视野,IME 候选窗跟着走。
    fn after_caret_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.after_caret_move_inner(window, cx, true);
    }

    /// `reveal = false` 用于鼠标点击：点击处必然可见，不必滚动；若滚动，会按高度表
    /// （渲染态高度）先滚一次，live 块实测几何的 autoscroll 再修一次，两帧各滚一次
    /// 造成可见抖动。键盘导航不知道光标在不在线上，仍保留 reveal。
    fn after_caret_move_inner(&mut self, window: &mut Window, cx: &mut Context<Self>, reveal: bool) {
        self.sync_cell();
        self.clamp_code_cursor();
        self.caret_shown = true;
        if reveal {
            self.reveal_caret.set(true);
            self.reveal_caret_line(window);
        } else {
            self.reveal_caret.set(false);
        }
        self.reset_caret_blink(window, cx);
        window.invalidate_character_coordinates();
        cx.notify();
    }

    /// 光标闪烁:光标动一下就亮起并重开一个节拍;空闲时后台循环按周期翻暗/翻亮。
    /// 光标不再显示(退出编辑模式)时循环自己停掉,下次光标落下再起。
    fn reset_caret_blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.caret_on = true;
        if self.blinking {
            return;
        }
        self.blinking = true;
        cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor().timer(CARET_BLINK).await;
                let Ok(keep) = view.update(cx, |viewer, cx| {
                    // 光标不再显示(退出编辑模式/没落下光标)或用户关了闪烁:先停循环,节拍不再翻动
                    if !(viewer.edit_mode && viewer.caret_shown && viewer.config.caret_blink) {
                        viewer.blinking = false;
                        viewer.caret_on = true;
                        return false;
                    }
                    viewer.caret_on = !viewer.caret_on;
                    cx.notify();
                    true
                }) else {
                    break;
                };
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    /// 源码形态不含围栏行,光标不能停在不可见的围栏字节上(否则输入会悄悄破坏围栏):
    /// 光标落在围栏代码块的内容区间之外时,吸附到最近的内容边界。
    fn clamp_code_cursor(&mut self) {
        let ix = self.block_at(self.buf.cursor);
        let block = self.blocks.get(ix);
        let Some(block) = block.as_deref() else { return };
        if !matches!(block, Block::Code { .. }) {
            return;
        }
        let range = live_range(block, self.block_ranges.as_ref(), ix, self.buf.cursor, &self.buf.text);
        let extend = self.buf.anchor.is_some();
        if range.is_empty() {
            if self.buf.cursor != range.start {
                self.buf.set_cursor(range.start, false);
            }
        } else if self.buf.cursor < range.start {
            self.buf.set_cursor(range.start, extend);
        } else if self.buf.cursor > range.end {
            self.buf.set_cursor(range.end, extend);
        }
    }

    /// 把光标那一行滚进视野(上下各留一行)。光标所在的块整个在视口外时列表根本没为它构建元素,
    /// 绘制阶段拿不到光标矩形,所以按高度表算出这一行的位置直接滚;
    /// 高度表与实际排版差出来的零头,由绘制阶段的光标矩形补齐。
    fn reveal_caret_line(&mut self, window: &Window) {
        let cursor = self.buf.cursor;
        let ix = self.block_at(cursor);
        let cells = self.table_cells(ix);
        let Some((_, shaped, row)) = self.caret_row(cursor, window) else { return };
        let table = &self.height_table;
        let top = self.list_state.logical_scroll_top();
        let view_h = f32::from(self.list_state.viewport_bounds().size.height);
        if view_h <= 0.0 {
            return;
        }
        let view_top = table.item_top(top.item_ix) + f32::from(top.offset_in_item);
        let line_h = shaped.line_height();
        let caret_top = match &cells {
            Some(cells) => self.table_caret_top(ix, cells, row, line_h),
            None => {
                let block = self.blocks.get(ix);
                table.item_top(ix)
                    + block.map_or(0.0, |block| live_text_top(&block, &self.metrics(), ix == 0))
                    + row as f32 * line_h
            }
        };
        let target = if caret_top < view_top + line_h {
            (caret_top - line_h).max(0.0)
        } else if caret_top + line_h > view_top + view_h - line_h {
            caret_top + 2.0 * line_h - view_h
        } else {
            return;
        };
        let item = table.item_at(target);
        self.list_state
            .scroll_to(ListOffset { item_ix: item, offset_in_item: px(target - table.item_top(item)) });
    }

    /// 一次会改动全文的操作:改缓冲 → 重新解析 → 增量更新高度表/目录/列表。
    /// `edit` 返回这次编辑(没有实际改动返回 None,什么都不发生)。
    fn edit(
        &mut self,
        edit: impl FnOnce(&mut EditorBuf) -> Option<EditOp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let old_top = self.list_state.logical_scroll_top();
        // 改文字前先松开文档攥着的那份全文引用：引用计数回到 1，缓冲区就能原地改，不必整篇复制
        self.blocks.set_source(typemark::editor::SharedText::default());
        let Some(op) = edit(&mut self.buf) else {
            self.blocks.set_source(self.buf.text.clone());
            return;
        };

        let source = self.buf.text.clone();
        let old_ranges = self.block_ranges.clone();
        let old_toc = self.toc.clone();
        let old_table = self.height_table.clone();
        let flags = self.doc_flags;
        // 这次编辑要是写进了一条全篇定义,窗口解析看不见它:认出来就退全量
        self.doc_flags.after_edit(&source, op.start, op.after().end);
        let counter = self.line_sizer(window);
        let width = if self.table_width > 1.0 { self.table_width } else { COLUMN_W };
        // 块级增量解析:只重解析被编辑块及其相邻块的切片;拿不准(全篇定义、围栏翻转、
        // 对不上账)就退全文——与全文解析同一套口径。按块解析中途退成整篇常驻的文档也退全文
        let parsed = (flags == self.doc_flags && !self.blocks.eager()).then(|| {
            markdown::parse_window(
                &source,
                op.start,
                op.removed.len(),
                &op.inserted,
                &self.blocks,
                self.meta_end,
                self.doc_flags,
                |ix| self.code_blocks.binary_search(&ix).is_ok(),
            )
        });
        match parsed.flatten() {
            Some(parsed) => self.apply_window(
                source,
                parsed,
                &op,
                &old_ranges,
                old_top,
                &old_table,
                counter.as_deref(),
                width,
                window.text_system().clone(),
            ),
            None => {
                let m = self.metrics();
                self.rescan(width, counter.as_deref());
                // 滚动位置:让编辑前贴着视口顶部的那段文字,编辑后还贴着视口顶部
                let top = anchored_top(&old_ranges, old_top, &self.block_ranges, &op, &old_table, &m);
                // 列表全部重新测量,滚动位置按源码锚点恢复
                self.list_state.reset(self.blocks.len());
                self.list_state.scroll_to(top);
                // 目录:标题没变就不动它(重置会把目录滚回顶部)
                if *toc_read(&old_toc) != *toc_read(&self.toc) {
                    let toc_top = self.toc_list_state.logical_scroll_top();
                    self.toc_list_state.reset(toc_read(&self.toc).len());
                    self.toc_list_state.scroll_to(toc_top);
                    self.splice_toc_heights();
                    self.toc_w = 0.0;
                }
            }
        }
        self.dirty = self.is_dirty();
        self.update_stats();
        // 崩溃恢复的草稿:到点就写,没到点等后台循环
        self.draft_dirty = true;
        if self.draft_written_at.is_none_or(|at| at.elapsed() >= DRAFT_INTERVAL) {
            self.flush_draft(cx);
        }
        // 这次编辑带进或删掉了 `\r`:换行符标记可能变了,全文重查一次
        if op.inserted.contains('\r') || op.removed.contains('\r') {
            self.crlf = self.buf.text.contains("\r\n");
        }
        self.caret_wrap_start = false;
        self.after_caret_move(window, cx);
        // 查找栏开着:正文变了,匹配跟着重算(当前项按这次编辑平移,不滚动)
        self.refresh_find(Some(&op), cx);
    }

    /// 编辑后只动受影响的窗口:窗口里的块换成新解析的,其余块的索引、高度原样保留,
    /// 不复制、不重新解析。整篇常驻的文档(带全篇定义)不走这里,那边一律全量。
    #[allow(clippy::too_many_arguments)]
    fn apply_window(
        &mut self,
        source: typemark::editor::SharedText,
        window: markdown::Window,
        op: &EditOp,
        old_ranges: &markdown::RangeTable,
        old_top: ListOffset,
        old_table: &HeightTable,
        lines: LineSizer,
        width: f32,
        text_system: Rc<gpui::WindowTextSystem>,
    ) {
        let (head, tail_start) = (window.head, window.tail_start);
        let m = self.metrics();
        let lines: LineCounter = lines.unwrap_or_else(|| Sizer::estimated().lines);
        let (states, typeset) = (self.math.clone(), self.math_typeset());
        let math = math_sizer(&states, lines, typeset);
        let images = |url: &str| self.image_box(url, &m);
        let sizer = Sizer { lines, image: &images, math: &math };
        let heights: Vec<f32> = window
            .blocks
            .iter()
            .enumerate()
            .map(|(k, block)| markdown::top_block_height(block, &m, width, head + k, sizer))
            .collect();
        markdown::splice_marks(&mut self.math_blocks, head, tail_start, &window.blocks, markdown::has_math);
        markdown::splice_marks(&mut self.code_blocks, head, tail_start, &window.blocks, |block| {
            matches!(block, Block::Code { .. })
        });
        let mut urls = Vec::new();
        image::collect_urls(&window.blocks, &mut urls);
        self.note_images(&urls);
        // 目录:原地拼接,不整表换新;标题没变就不动它(重置会把目录滚回顶部)
        let spliced = {
            let mut toc = toc_write(&self.toc);
            let old_len = toc.len();
            markdown::splice_headings_in_place(&mut toc, head, tail_start, window.blocks.len(), &window.blocks)
                .map(|(fresh, replaced)| (fresh, replaced, old_len))
        };
        let new_count = window.blocks.len();
        self.blocks.replace_window(source, window);
        self.block_ranges = self.blocks.ranges_handle();
        // 滚动位置:让编辑前贴着视口顶部的那段文字,编辑后还贴着视口顶部
        let top = anchored_top(old_ranges, old_top, &self.block_ranges, op, old_table, &m);
        // 高度表:块数没变、窗口里每块的高度也都和旧表一样,整张表就和编辑前相同,沿用不重建
        let same_heights = heights.len() == tail_start - head
            && heights.iter().enumerate().all(|(k, height)| old_table.item_height(head + k) == *height);
        if !same_heights {
            self.height_table = Arc::new(HeightTable::splice(old_table, head, tail_start, heights));
        }
        if let Some((fresh, replaced, old_len)) = spliced {
            self.splice_toc_widths(fresh.clone(), replaced, old_len, &text_system);
            // 目录列表只把换进来的条目换成没测量的,其余条目量过的尺寸照旧,滚动位置由 splice 自己平移
            self.toc_list_state.splice(fresh.start..fresh.start + replaced, fresh.len());
            self.splice_toc_heights();
        }
        // 列表只把窗口里的条目换成没测量的,其余条目量过的尺寸照旧;最后一块带着文末留白,
        // 块数变了它就得换人,新旧最后一块都要重测
        self.list_state.splice(head..tail_start, new_count);
        let delta = new_count as isize - (tail_start - head) as isize;
        let last = self.blocks.len().saturating_sub(1);
        if delta != 0 && !self.blocks.is_empty() {
            self.list_state.splice(last..last + 1, 1);
            let previous_last = (last as isize - delta) as usize;
            if previous_last != last {
                self.list_state.splice(previous_last..previous_last + 1, 1);
            }
        }
        self.list_state.scroll_to(top);
    }

    /// 目录列表的实际宽度。gpui 的列表宽度一变就把全部条目作废重测、整棵表重建(十万条目录
    /// 约 6 ms):最宽的标题每多打一个字,列表就宽一点,每键都触发。所以列表宽度比内容宽度
    /// 多留一截余量——内容顶到列表宽度才跟着长,缩到余量之外才跟着缩;横向滚到底时右侧
    /// 最多多出一段余量的空白。
    fn toc_list_width(&mut self) -> f32 {
        banded_width(&mut self.toc_list_w, self.toc_w)
    }

    /// 目录的行高表:每行一样高,只跟条数有关,条数没变就不重建。
    fn splice_toc_heights(&mut self) {
        let count = toc_read(&self.toc).len();
        if self.toc_height_table.len() != count {
            self.toc_height_table = Arc::new(HeightTable::uniform(count, TOC_ROW_H));
        }
    }

    /// 目录按窗口换过了:逐项宽度只重量换进来的那几条(`fresh` 是它们在新目录里的下标,
    /// `replaced` 是换掉的条数,`old_len` 是拼接前的条数),其余照旧。整形一条只要几微秒,
    /// 把整张目录逐条重量一遍在标题多的文档里要几十毫秒——在标题文字里打字时每键都会改目录。
    /// 缓存与旧目录对不上(还没量过)就清空,宽度置 0,下一帧整表重量。
    fn splice_toc_widths(&mut self, fresh: Range<usize>, replaced: usize, old_len: usize, text_system: &Rc<gpui::WindowTextSystem>) {
        if self.toc_widths.len() != old_len {
            self.toc_widths.clear();
            self.toc_w = 0.0;
            return;
        }
        let toc = toc_read(&self.toc);
        let shaper = toc_shapable(toc.len()).then(|| text_system.clone());
        let widths: Vec<f32> =
            toc[fresh.clone()].iter().map(|entry| toc_entry_width(entry, &self.theme, shaper.as_ref())).collect();
        self.toc_widths.splice(fresh.start..fresh.start + replaced, widths);
        self.toc_w = toc_width_of(&self.toc_widths);
    }

    /// Ctrl+E 或顶栏的切换:预览(只读)↔ 编辑。切到编辑模式后点一下正文落下光标。
    fn toggle_editing(&mut self, _action: &ToggleEditing, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(encoding) = self.read_only_encoding {
            self.inform(tr!("只读文档：{} 是旧编码 {} 解码出来的，编辑后保存会改掉原文件字节", self.title_name, encoding), false, window, cx);
            return;
        }
        self.edit_mode = !self.edit_mode;
        self.caret_shown = false;
        self.cell = None;
        self.sticky_x = None;
        self.selecting = false;
        self.reveal_caret.set(false);
        self.selection.borrow_mut().take();
        cx.notify();
    }

    /// 顶栏的切换按钮:已经是这个模式就不动。
    fn set_edit_mode(&mut self, edit: bool, cx: &mut Context<Self>) {
        if edit && self.read_only() {
            return;
        }
        if self.edit_mode != edit {
            self.edit_mode = edit;
            self.caret_shown = false;
            self.cell = None;
            self.sticky_x = None;
            self.selecting = false;
            self.reveal_caret.set(false);
            self.selection.borrow_mut().take();
            cx.notify();
        }
    }

    fn undo(&mut self, _action: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() {
            return;
        }
        self.edit(|buf| buf.undo(), window, cx);
    }

    fn redo(&mut self, _action: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() {
            return;
        }
        self.edit(|buf| buf.redo(), window, cx);
    }

    fn cut(&mut self, _action: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() {
            return;
        }
        if let Some(text) = self.buf.selected_text().map(str::to_string) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.edit(|buf| buf.delete_selection(), window, cx);
    }


    fn select_all(&mut self, _action: &SelectAll, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() {
            return;
        }
        self.buf.select_all();
        cx.notify();
    }

    /// 保存:已有路径直接写盘,还没有路径(或想换个名字)走另存为。
    fn save_file(&mut self, _action: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(encoding) = self.read_only_encoding {
            self.inform(tr!("只读文档：{} 是旧编码 {} 解码出来的，用「另存为」写成 UTF-8 后才能编辑", self.title_name, encoding), false, window, cx);
            return;
        }
        match self.file_path.clone() {
            Some(path) => self.write_to(&path, cx),
            None => self.save_as(window, cx),
        }
    }

    fn save_file_as(&mut self, _action: &SaveFileAs, window: &mut Window, cx: &mut Context<Self>) {
        self.save_as(window, cx);
    }

    /// 另存为:弹平台原生对话框(从当前文档所在目录起,预填当前文件名),
    /// 不可用时退回 kdialog / zenity(阻塞调用,放后台执行器)。
    fn save_as(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = dialog::start_directory(self.file_path.as_deref());
        let name = self.title_name.clone();
        let receiver = cx.prompt_for_new_path(&directory, Some(&name));
        cx.spawn_in(window, async move |viewer, cx| {
            let picked = match dialog::from_save(receiver.await.unwrap_or_else(|_| Err(anyhow::anyhow!("对话框已关闭")))) {
                Pick::File(path) => Some(path),
                Pick::Unavailable => {
                    cx.background_executor()
                        .spawn(async move { dialog::save_with_desktop_tools(Some(&directory), Some(&name), dialog::MARKDOWN_FILTER) })
                        .await
                }
                Pick::Cancelled => None,
            };
            cx.update(|window, cx| {
                viewer.update(cx, |viewer, cx| match picked.map(dialog::with_markdown_ext) {
                    // 路径先记下:写盘失败时"重试保存"直接写同一个文件,不用再选一次
                    Some(path) => {
                        viewer.file_path = Some(path.clone());
                        viewer.write_to(&path, cx);
                        viewer.resume_pending_images(window, cx);
                    }
                    None => viewer.save_cancelled(window, cx),
                })
            })??;
            anyhow::Ok(())
        })
        .detach();
    }

    /// 另存为被取消:"保存并退出"不退了,留在原处(退出确认层还开着);等着的粘贴图片不要了。
    fn save_cancelled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.quit_after_save = false;
        self.drop_pending_images(window, cx);
        cx.notify();
    }

    /// 把当前文本写到 `path`:成功就更新标题 / 目录 / 未保存标记,失败把原因留给退出确认层。
    fn write_to(&mut self, path: &Path, cx: &mut Context<Self>) {
        match std::fs::write(path, self.buf.text.as_bytes()) {
            Ok(()) => {
                self.title_name = file_name_of(path);
                self.source_label = self.title_name.clone().into();
                self.base_dir = path.parent().map(|p| p.to_path_buf());
                self.saved_hash = Some(text_hash(&self.buf.text));
                self.saved_len = self.buf.text.len();
                self.dirty = false;
                self.save_error = None;
                // 存进文件了:崩溃恢复的草稿没有存在的意义
                self.draft_dirty = true;
                self.flush_draft(cx);
                // 只读文档另存成新文件（写出去的是 UTF-8）：新文件可编辑
                self.read_only_encoding = None;
                // 退出确认开着时按 Ctrl+S 保存成功:改动已落盘,收起确认接着编辑
                self.quit_prompt = false;
            }
            Err(err) => {
                // 原因留给退出确认层显示,未保存标记保持不动
                let message = format!("{}:{}", path.display(), err);
                eprintln!("{}", tr!("保存失败:{}", message));
                self.save_error = Some(message);
            }
        }
        self.after_save_attempt(cx);
        cx.notify();
    }

    /// "保存并退出"落到的点:保存成功(未保存标记已清)才退,失败留在确认层里重试。
    fn after_save_attempt(&mut self, cx: &mut Context<Self>) {
        if !self.quit_after_save {
            return;
        }
        self.quit_after_save = false;
        if !self.dirty {
            cx.quit();
        } else {
            self.quit_prompt = true;
        }
    }

    /// 窗口标题只在文件名或未保存状态变了的时候才重新设置(每帧都设会让 Wayland 每帧发一次请求)。
    fn sync_title(&mut self, window: &mut Window) {
        let title = window_title(&self.title_name, self.dirty);
        if self.last_title.as_deref() != Some(title.as_str()) {
            window.set_window_title(&title);
            self.last_title = Some(title);
        }
    }

    /// 公式请求闭包:渲染层首次见到某条公式时把它排队(画布阶段统一派发)。
    /// 行内公式的来源：已排好的公式按源码取；`queue` 为真时，还没排过的在这里请求后台排版
    /// （折行计数那条不要排队的版本：测量不该产生副作用）。
    fn inline_math(&self, queue: bool) -> InlineMath {
        // 设置里选了"线性文本"：公式不排版，显示成一行文字
        if self.config.math_linear() {
            return InlineMath { linear: true, ..Default::default() };
        }
        let (states, requester) = (self.math.clone(), self.math_requester());
        let family = self.math_font.as_ref().map(MathFont::family);
        let lookup = Rc::new(move |latex: &str| {
            let source = markdown::inline_math_source(latex);
            let key = math::key(source, false);
            match states.borrow().get(&key) {
                Some(MathState::Ready(formula)) => Some(formula.clone()),
                Some(_) => None,
                None => {
                    if queue {
                        requester(MathRequest { key, latex: source.into(), display: false });
                    }
                    None
                }
            }
        });
        InlineMath { lookup: Some(lookup), family, linear: false }
    }

    /// 公式按排版效果显示：有数学字体，且设置里没选"线性文本"。
    fn math_typeset(&self) -> bool {
        self.math_font.is_some() && !self.config.math_linear()
    }

    fn math_requester(&self) -> Rc<dyn Fn(MathRequest)> {
        let queue = self.math_queue.clone();
        Rc::new(move |request: MathRequest| queue.borrow_mut().push(request))
    }

    /// mermaid 请求闭包:渲染层首次见到某块时把源码排队(画布阶段统一派发)。
    fn mermaid_requester(&self) -> Rc<dyn Fn(String)> {
        let queue = self.mermaid_queue.clone();
        Rc::new(move |text: String| queue.borrow_mut().push(text))
    }

    // ──────────────── 编辑:键盘 ────────────────

    /// 编辑模式的按键:导航、删除、回车、Tab。返回是否处理了(处理了就不再往下传,
    /// 否则平台会把它当成要输入的字符送进输入法接口)。剪贴板/撤销类快捷键走 action。
    /// Tab / Shift+Tab。编辑器里:表格中跳到下一格 / 上一格,其它地方插入缩进;预览模式不做事。
    /// 必须做成按键绑定:窗口根节点之上的组件库把 Tab 绑成了"切换焦点",而绑定的匹配先于
    /// key_down 监听,靠 `editor_key` 拦不住它。
    fn insert_tab(&mut self, _: &InsertTab, window: &mut Window, cx: &mut Context<Self>) {
        let shift = window.modifiers().shift;
        if !self.editor_focused(window, cx) {
            // 焦点在设置页的控件上:Tab 照常走到相邻控件
            if shift { window.focus_prev(cx) } else { window.focus_next(cx) }
            return;
        }
        if !self.editing() {
            return;
        }
        if self.active_cell().is_some() {
            self.table_tab(shift, window, cx);
        } else {
            self.edit(|buf| buf.insert("    "), window, cx);
        }
    }

    fn editor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editing() {
            return false;
        }
        let ks = &event.keystroke;
        let (shift, ctrl) = (ks.modifiers.shift, ks.modifiers.control);
        let in_cell = self.active_cell().is_some();
        match ks.key.as_str() {
            "left" if in_cell => self.table_horizontal(-1, shift, ctrl, window, cx),
            "right" if in_cell => self.table_horizontal(1, shift, ctrl, window, cx),
            "left" => self.move_horizontal(-1, shift, ctrl, window, cx),
            "right" => self.move_horizontal(1, shift, ctrl, window, cx),
            "up" => self.move_vertical(-1, shift, window, cx),
            "down" => self.move_vertical(1, shift, window, cx),
            "home" => self.move_line_edge(true, shift, ctrl, window, cx),
            "end" => self.move_line_edge(false, shift, ctrl, window, cx),
            "pageup" => self.move_page(-1, shift, window, cx),
            "pagedown" => self.move_page(1, shift, window, cx),
            "enter" | "return" | "kp-enter" if in_cell && !ctrl => {
                // Shift+回车在格子里换行（写作 `<br>`，阅读态渲染成换行）；回车是下一行/加行
                if shift { self.table_line_break(window, cx) } else { self.table_enter(window, cx) }
            }
            "tab" if in_cell && !ctrl => self.table_tab(shift, window, cx),
            "backspace" if in_cell => self.table_erase(true, ctrl, window, cx),
            "delete" if in_cell => self.table_erase(false, ctrl, window, cx),
            // 空的围栏对(刚自动补上、还没写内容)退格:连闭合围栏一起删
            "backspace" if !ctrl => {
                let kind = self.erase_kind(true);
                let pair = fence_pair_to_erase(&self.buf.text, self.buf.cursor).filter(|_| self.active_cell().is_none());
                self.edit(
                    |buf| match pair {
                        Some(range) if buf.selection().is_none() => buf.erase_range(range.start, range.end, true),
                        _ => buf.erase(kind, true),
                    },
                    window,
                    cx,
                )
            }
            "backspace" => self.edit(|buf| buf.delete_word_backward(), window, cx),
            "delete" if !ctrl => {
                let kind = self.erase_kind(false);
                self.edit(|buf| buf.erase(kind, false), window, cx)
            }
            "delete" => self.edit(|buf| buf.delete_word_forward(), window, cx),
            "enter" | "return" | "kp-enter" if !ctrl => {
                let kind = self.newline_kind();
                self.edit(|buf| buf.newline(&kind), window, cx)
            }
            "tab" if !ctrl => self.edit(|buf| buf.insert("    "), window, cx),
            _ => return false,
        }
        true
    }

    /// 回车:代码块、HTML(以及表格前后的空行)逐行原样,只换一行;列表、引用按行首标记续行或退出;
    /// 其它块(段落、标题)空一行另起一块,只换一行的话 Markdown 会把它当成同一段里的软换行。
    /// 表格单元格里的回车另走 [`Self::table_enter`]。
    fn newline_kind(&self) -> Newline {
        let cursor = self.buf.cursor;
        match self.blocks.get(self.block_at(cursor)).as_deref() {
            Some(markdown::Block::Code { .. } | markdown::Block::Table { .. } | markdown::Block::RawHtml(_)) => {
                Newline::Plain
            }
            Some(markdown::Block::List { .. } | markdown::Block::Quote(_)) => {
                let line = line_range(&self.buf.text, cursor);
                newline_kind(&self.buf.text[line.clone()], cursor - line.start)
            }
            _ => Newline::Paragraph,
        }
    }

    /// 退格/向前删:有选区,或光标在代码块、HTML(以及表格前后的空行)这类逐行原样的块里时只删字符;
    /// 其它块里光标在行首/行尾时按块结构处理(去掉列表标记、并块)。
    /// 表格单元格里的删除另走 [`Self::table_erase`]。
    fn erase_kind(&self, backward: bool) -> Erase {
        let raw = matches!(
            self.blocks.get(self.block_at(self.buf.cursor)).as_deref(),
            Some(markdown::Block::Code { .. } | markdown::Block::Table { .. } | markdown::Block::RawHtml(_))
        );
        if raw || self.buf.selection().is_some() {
            return Erase::Char;
        }
        let cursor = self.buf.cursor;
        if backward { backspace_kind(&self.buf.text, cursor, true) } else { delete_kind(&self.buf.text, cursor, true) }
    }

    fn move_horizontal(&mut self, dir: isize, extend: bool, word: bool, window: &mut Window, cx: &mut Context<Self>) {
        // 没按 Shift 时先把选区收起:往左到选区头,往右到选区尾
        if !extend && !word
            && let Some((a, b)) = self.buf.selection()
        {
            self.buf.set_cursor(if dir < 0 { a } else { b }, false);
            self.caret_wrap_start = false;
            self.after_caret_move(window, cx);
            return;
        }
        let cur = self.buf.cursor;
        let target = if word {
            if dir < 0 { prev_word_boundary(&self.buf.text, cur) } else { next_word_boundary(&self.buf.text, cur) }
        } else if dir < 0 {
            prev_char_boundary(&self.buf.text, cur)
        } else {
            next_char_boundary(&self.buf.text, cur)
        };
        let target = self.clamp_focus(target, self.buf.anchor);
        self.buf.set_cursor(target.max(self.editable_start()), extend);
        self.caret_wrap_start = false;
        self.caret_moved(window, cx);
    }

    /// 第 ix 块按源码形态显示时的范围、整形结果与排版规格(`cursor` 决定它显示到哪一行)。
    fn shape_of(&self, ix: usize, cursor: usize, window: &Window) -> Option<(Range<usize>, ShapedText, LiveSpec)> {
        if let Some(cells) = self.table_cells(ix) {
            // 表格:光标所在的单元格按行内原文显示;表格前后的空行是一个占位行
            let pos = if cursor == self.buf.cursor {
                self.active_cell()?
            } else {
                match table::spot(&cells, &self.buf.text, cursor) {
                    TableSpot::Cell(pos) => pos,
                    TableSpot::Line { .. } => return self.shape_blank_line(cursor, window),
                }
            };
            return self.shape_cell(ix, pos, window);
        }
        let block = self.blocks.get(ix);
        let block = block.as_deref()?;
        let range = live_range(block, self.block_ranges.as_ref(), ix, cursor, &self.buf.text);
        let content = live_content(block, range.clone(), &self.buf.text, LiveMarks::default(), &self.theme, &self.metrics());
        let wrap = live_wrap_width(self.text_width, &content.spec);
        Some((range, shape_live(&window.text_system(), &content, wrap)?, content.spec))
    }

    /// 光标所在视觉行(折行后的一行):所在块的显示范围、整形结果、行号。
    fn caret_row(&self, cursor: usize, window: &Window) -> Option<(Range<usize>, ShapedText, usize)> {
        let (range, shaped, _) = self.shape_of(self.block_at(cursor), cursor, window)?;
        let row = shaped.caret_row(cursor.saturating_sub(range.start), self.caret_wrap_start)?;
        Some((range, shaped, row))
    }

    /// 视觉行第 `row` 行上横坐标 `x` 处的字节(相对显示范围起点)。
    fn byte_at_x(shaped: &ShapedText, x: f32, row: usize) -> usize {
        shaped.index_for_position(x, row as f32 * shaped.line_height() + shaped.line_height() / 2.0)
    }

    fn move_line_edge(&mut self, home: bool, extend: bool, whole_doc: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.buf.cursor;
        let mut at_wrap_start = false;
        let target = if whole_doc {
            if home { self.editable_start() } else { self.buf.text.len() }
        } else {
            if matches!(self.table_spot(), Some(TableSpot::Line { .. })) {
                // 表格前/后的空行:按源码里的那一行取行首/行尾
                let r = line_range(&self.buf.text, cur);
                if home { r.start } else { r.end }
            } else {
                match self.caret_row(cur, window) {
                    Some((range, shaped, row)) => {
                        if home {
                            // 行首正好是折行边界(折出来的续行):光标归这一行
                            let (start, wrapped) = shaped.row_start(row).unwrap_or((0, false));
                            at_wrap_start = wrapped;
                            range.start + start
                        } else {
                            range.start + Self::byte_at_x(&shaped, f32::MAX, row)
                        }
                    }
                    None => {
                        let r = line_range(&self.buf.text, cur);
                        if home { r.start } else { r.end }
                    }
                }
            }
        };
        self.caret_wrap_start = at_wrap_start;
        self.buf.set_cursor(target.max(self.editable_start()), extend);
        self.caret_moved(window, cx);
    }

    /// 上/下一视觉行;跨块时横向位置随两块文字左缘的不同换算(列表缩进、引用竖线)。
    fn move_vertical(&mut self, dir: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.buf.cursor;
        let ix = self.block_at(cur);
        match self.table_spot() {
            // 单元格内:本格的视觉行 → 同列的上一行/下一行 → 走出表格
            Some(TableSpot::Cell(_)) => return self.table_vertical(dir, extend, window, cx),
            // 表格上方/下方的空行:朝表格方向走就进首行/末行(扩选不进表格),背着表格走就到相邻的块
            Some(TableSpot::Line { above }) => {
                let dx = self.sticky_x.unwrap_or(0.0);
                let toward = if above { 1 } else { -1 };
                if dir == toward {
                    if !extend {
                        self.enter_table(ix, toward, dx, window, cx);
                    }
                } else if !self.step_out_of_table(ix, dir, dx, extend, window, cx) {
                    self.sticky_x = None;
                }
                return;
            }
            None => {}
        }
        let at_start = self.caret_wrap_start;
        let placed = self.shape_of(ix, cur, window).and_then(|(range, from, from_spec)| {
            let row = from.caret_row(cur.saturating_sub(range.start), at_start)?;
            // 上下移动期间保持横向位置:到短行行尾被钳住,回到长行时恢复
            let x = from.caret_position(cur.saturating_sub(range.start), at_start)?.0;
            let dx = self.sticky_x.unwrap_or(x);
            Some((range, from, from_spec, row, dx))
        });
        let Some((range, from, from_spec, row, dx)) = placed else {
            self.move_vertical_fallback(dir, extend, window, cx);
            return;
        };
        self.sticky_x = Some(dx);
        let last = from.line_count().saturating_sub(1);
        let (target, at_start) = if (dir < 0 && row > 0) || (dir > 0 && row < last) {
            let to_row = (row as isize + dir) as usize;
            let byte = Self::byte_at_x(&from, dx, to_row);
            (range.start + byte, Self::on_row_start(&from, to_row, byte))
        } else {
            let next = ix as isize + dir;
            if next < 0 || next >= self.blocks.len() as isize {
                // 已经是全文的第一/最后一行:退到这一行的行首/行尾
                (range.start + Self::byte_at_x(&from, if dir < 0 { 0.0 } else { f32::MAX }, row), false)
            } else {
                let j = next as usize;
                if self.table_cells(j).is_some() {
                    // 进表格:按横向位置落到首行/末行里最近的单元格;扩选不跨进表格
                    if extend {
                        let edge = range.start + Self::byte_at_x(&from, if dir < 0 { 0.0 } else { f32::MAX }, row);
                        self.buf.set_cursor(edge, true);
                        self.after_caret_move(window, cx);
                    } else {
                        self.enter_table(j, dir, dx - from_spec.inset, window, cx);
                    }
                    return;
                }
                let start = self.block_ranges.get(j).map_or(0, |r| r.start);
                let Some((to_range, to, to_spec)) = self.shape_of(j, start, window) else {
                    self.move_vertical_fallback(dir, extend, window, cx);
                    return;
                };
                let row = if dir < 0 { to.line_count().saturating_sub(1) } else { 0 };
                let byte = Self::byte_at_x(&to, (dx - from_spec.inset + to_spec.inset).max(0.0), row);
                (to_range.start + byte, Self::on_row_start(&to, row, byte))
            }
        };
        self.caret_wrap_start = at_start;
        self.buf.set_cursor(target.max(self.editable_start()), extend);
        self.after_caret_move(window, cx);
    }

    /// 竖向移到第 `row` 行、落在字节 `byte` 上:这一行是折行出来的续行而字节正是它的行首时,
    /// 光标归这一行(否则按默认画在上一行行尾)。
    fn on_row_start(shaped: &ShapedText, row: usize, byte: usize) -> bool {
        shaped.row_start(row).is_some_and(|(start, wrapped)| wrapped && start == byte)
    }

    /// 整形拿不到时的兜底:按源码里的硬行上下移,保持字符列。
    fn move_vertical_fallback(&mut self, dir: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = &self.buf.text;
        let (line, col) = line_col_at_byte(text, self.buf.cursor);
        let line = (line as isize + dir).clamp(0, text.matches('\n').count() as isize) as usize;
        let start = line_start(text, line);
        let end = line_range(text, start).end;
        let byte = text[start..end].char_indices().nth(col).map_or(end, |(b, _)| start + b);
        self.caret_wrap_start = false;
        self.buf.set_cursor(byte.max(self.editable_start()), extend);
        self.after_caret_move(window, cx);
    }

    /// 翻页:移动约一屏的行数(逐行走,到全文首/末行就停)。
    fn move_page(&mut self, dir: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let viewport = f32::from(self.list_state.viewport_bounds().size.height);
        let line_h = self.shape_of(self.block_at(self.buf.cursor), self.buf.cursor, window)
            .map_or(self.metrics().line(), |(_, shaped, _)| shaped.line_height());
        let rows = ((viewport * 0.9) / line_h.max(1.0)).clamp(1.0, 200.0) as usize;
        for _ in 0..rows {
            self.move_vertical(dir, extend, window, cx);
        }
    }

    // ──────────────── 编辑:表格 ────────────────

    /// 第 ix 块是顶层表格时,返回它各单元格的源码区间。
    fn table_cells(&self, ix: usize) -> Option<Cells> {
        match self.blocks.get(ix) {
            Some(block) if matches!(&*block, markdown::Block::Table { .. }) => Some(Cells(block)),
            _ => None,
        }
    }

    /// 光标在表格块里的落点;不在表格里返回 None。
    fn table_spot(&self) -> Option<TableSpot> {
        let cells = self.table_cells(self.block_at(self.buf.cursor))?;
        Some(table::spot(&cells, &self.buf.text, self.buf.cursor))
    }

    /// 光标所在的单元格,不在单元格里返回 None。
    fn active_cell(&self) -> Option<CellPos> {
        let (cur, text) = (self.buf.cursor, self.buf.text.as_str());
        let cells = self.table_cells(self.block_at(cur))?;
        self.cell.filter(|pos| table::holds(&cells, *pos, cur)).or_else(|| match table::spot(&cells, text, cur) {
            TableSpot::Cell(pos) => Some(pos),
            TableSpot::Line { .. } => None,
        })
    }

    /// 光标所在单元格的内容区间。
    fn cell_range(&self) -> Option<Range<usize>> {
        let cells = self.table_cells(self.block_at(self.buf.cursor))?;
        table::content(&cells, &self.buf.text, self.active_cell()?)
    }

    /// 光标动了之后:进了表格就记下所在单元格(渲染、键盘导航都认它);
    /// 落在竖线、对齐线上时归进最近的格。记着的那一格还对得上就不动。
    /// 光标在格的内容或两侧空白里(刚敲的空格后面)就原地不动,不然接着打字会插到空格前面。
    fn sync_cell(&mut self) {
        let (cur, text) = (self.buf.cursor, self.buf.text.as_str());
        let cells = self.table_cells(self.block_at(cur));
        self.cell = self.cell.filter(|pos| cells.as_ref().is_some_and(|c| table::holds(c, *pos, cur)));
        let (Some(cells), false) = (cells, self.cell.is_some()) else { return };
        let TableSpot::Cell(pos) = table::spot(&cells, text, cur) else { return };
        let byte = table::settle(&cells, text, pos, cur);
        if byte != cur {
            self.buf.set_cursor(byte, self.buf.anchor.is_some());
        }
        self.cell = Some(pos);
    }

    /// 扩选时选区的终点能到哪:锚点在单元格里,终点不出这一格;锚点在表外而终点落进了单元格,原地不动。
    /// `anchor` 是选区锚点(拖动刚开始、缓冲区里还没有选区时是按下的位置)。
    fn clamp_focus(&self, target: usize, anchor: Option<usize>) -> usize {
        let Some(anchor) = anchor else { return target };
        let text = self.buf.text.as_str();
        let cell_of = |byte: usize| -> Option<Range<usize>> {
            let cells = self.table_cells(self.block_at(byte))?;
            match table::spot(&cells, text, byte) {
                TableSpot::Cell(pos) => table::content(&cells, text, pos),
                TableSpot::Line { .. } => None,
            }
        };
        // 锚点所在的格:行尾少写的格靠记着的那一格认
        let anchor_cell = self
            .cell
            .filter(|pos| self.table_cells(self.block_at(anchor)).is_some_and(|c| table::holds(&c, *pos, anchor)))
            .and_then(|pos| self.table_cells(self.block_at(anchor)).and_then(|c| table::content(&c, text, pos)))
            .or_else(|| cell_of(anchor));
        match (anchor_cell, cell_of(target)) {
            (Some(g), _) => target.clamp(g.start, g.end),
            (None, Some(_)) => self.buf.cursor,
            (None, None) => target,
        }
    }

    /// 某个表格单元格按行内原文显示时的范围、整形结果与排版规格(键盘导航用,与绘制同一套整形)。
    fn shape_cell(&self, ix: usize, pos: CellPos, window: &Window) -> Option<(Range<usize>, ShapedText, LiveSpec)> {
        let cells = self.table_cells(ix)?;
        let range = table::display(&cells, &self.buf.text, pos, self.buf.cursor)?;
        let marks = LiveMarks { selection: self.buf.selection().map(|(a, b)| a..b), marked: self.buf.marked_range(), search: Vec::new() };
        let m = self.metrics();
        let mut content = cell_live(range, &self.buf.text, &marks, &self.theme, &m)?;
        content.spec = cell_spec(self.text_width, &self.theme, &m, table::cols(&cells), pos.col);
        let wrap = cell_wrap_width(self.text_width, &m, table::cols(&cells));
        let shaped = shape_live(window.text_system(), &content, Some(wrap))?;
        Some((content.range.clone(), shaped, content.spec))
    }

    /// 表格前/后空行上的光标行:一个空格的占位文本,只为算出光标的位置。
    fn shape_blank_line(&self, cursor: usize, window: &Window) -> Option<(Range<usize>, ShapedText, LiveSpec)> {
        let m = self.metrics();
        let spec = LiveSpec {
            font_size: m.em(1.0),
            line_h: metrics::LINE_H,
            inset: 0.0,
            mono_box: false,
            bold: false,
            color: self.theme.text,
        };
        let content = LiveContent {
            range: cursor..cursor + 1,
            text: " ".to_string(),
            runs: plain_runs(" ", font(self.theme.body_font.clone()), self.theme.text, &self.theme),
            links: Vec::new(),
            spec,
        };
        let shaped = shape_live(window.text_system(), &content, Some(self.text_width.max(1.0)))?;
        Some((content.range, shaped, content.spec))
    }

    /// 表格里光标那一行的顶端(高度表坐标):上一帧画出来的这段文字的顶端 + 行数;
    /// 整张表还没画过(在视口外)就按行数估一个位置,只为把它滚进视野。
    fn table_caret_top(&self, ix: usize, cells: &markdown::TableCells, row: usize, line_h: f32) -> f32 {
        let table = &self.height_table;
        let spot = self.table_spot();
        let painted = {
            let geoms = self.geoms.borrow();
            let found = match spot {
                Some(TableSpot::Cell(pos)) => geoms.iter().rev().find(|g| g.cell == Some(pos)),
                _ => geoms.iter().rev().find(|g| g.id == gpui::ElementId::from(("md-live-line", ix))),
            };
            found.map(|g| {
                let top = self.list_state.logical_scroll_top();
                let doc_top = table.item_top(top.item_ix) + f32::from(top.offset_in_item);
                doc_top + f32::from(g.bounds.top()) - f32::from(self.list_state.viewport_bounds().top())
            })
        };
        painted.unwrap_or_else(|| {
            let top = table.item_top(ix);
            let at = match spot {
                Some(TableSpot::Line { above: true }) => 0.0,
                Some(TableSpot::Line { above: false }) => 1.0,
                Some(TableSpot::Cell(pos)) => (pos.row as f32 + 0.5) / table::row_count(&cells) as f32,
                None => 0.5,
            };
            top + (table.item_top(ix + 1) - top) * at
        }) + row as f32 * line_h
    }

    /// 阅读列里的横向位置落在表格的哪一列。
    fn col_at_x(&self, cols: usize, abs_x: f32) -> usize {
        let m = self.metrics();
        let pad = m.table_pad_x();
        let mut best = 0;
        let mut best_d = f32::MAX;
        for col in 0..cols {
            let spec = cell_spec(self.text_width, &self.theme, &m, cols, col);
            let (lo, hi) = (spec.inset - pad, spec.inset + cell_wrap_width(self.text_width, &m, cols) + pad);
            let d = if abs_x < lo { lo - abs_x } else if abs_x > hi { abs_x - hi } else { 0.0 };
            if d < best_d {
                best_d = d;
                best = col;
            }
        }
        best
    }

    /// 单元格里的左/右:在本格的文字里走(按词移动钳在格的两端);到了格的左/右边缘,
    /// 去上一格的末尾或下一格的开头(逐行首尾相接,首格向左、末格向右不动)。扩选不出这一格。
    fn table_horizontal(&mut self, dir: isize, extend: bool, word: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sticky_x = None;
        // 没按 Shift 时先把选区收起:往左到选区头,往右到选区尾
        if !extend && !word && let Some((a, b)) = self.buf.selection() {
            self.buf.set_cursor(if dir < 0 { a } else { b }, false);
            self.caret_wrap_start = false;
            self.after_caret_move(window, cx);
            return;
        }
        let cur = self.buf.cursor;
        let ix = self.block_at(cur);
        let Some(pos) = self.active_cell() else { return };
        let Some(cells) = self.table_cells(ix) else { return };
        let Some(range) = table::content(&cells, &self.buf.text, pos) else { return };
        // 扩选只到内容的边缘:选区不进两侧的空白
        let Some(raw) = table::raw(&cells, pos) else { return };
        let raw = if extend { range.clone() } else { raw.clone() };
        let target = table::step(&self.buf.text, &range, &raw, cur, dir, word).or_else(|| {
            // 按词移动到了头:停在单元格边缘
            word.then_some(if dir < 0 { range.start } else { range.end }).filter(|byte| *byte != cur)
        });
        if let Some(target) = target {
            self.caret_wrap_start = false;
            self.buf.set_cursor(target, extend);
            self.after_caret_move(window, cx);
            return;
        }
        if extend {
            // 扩选不出单元格:再往外没有可去的位置
            return;
        }
        // 单元格边缘:去上一格的末尾 / 下一格的开头
        let k = table::index(&cells, pos) as isize + dir;
        if k < 0 {
            return;
        }
        let Some(next) = table::at_index(&cells, k as usize) else { return };
        let Some(g) = table::content(&cells, &self.buf.text, next) else { return };
        self.cell = Some(next);
        self.caret_wrap_start = false;
        self.buf.set_cursor(if dir < 0 { g.end } else { g.start }, false);
        self.after_caret_move(window, cx);
    }

    /// 单元格里的上/下:先在本格的视觉行之间走;到了格子的上/下边缘,去同列的上一行/下一行;
    /// 表头向上、末行向下就走出表格(末行下面没有内容时补一个空段落)。扩选不出这一格。
    fn table_vertical(&mut self, dir: isize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self.buf.cursor;
        let ix = self.block_at(cur);
        let Some(pos) = self.active_cell() else { return };
        let Some((range, from, spec)) = self.shape_cell(ix, pos, window) else { return };
        let at_start = self.caret_wrap_start;
        let rel = cur.saturating_sub(range.start);
        let (Some(row), Some((x, _))) = (from.caret_row(rel, at_start), from.caret_position(rel, at_start)) else { return };
        // 上下移动期间保持横向位置:到短行行尾被钳住,回到长行时恢复
        let dx = self.sticky_x.unwrap_or(x);
        self.sticky_x = Some(dx);
        let last = from.line_count().saturating_sub(1);
        if (dir < 0 && row > 0) || (dir > 0 && row < last) {
            let to_row = (row as isize + dir) as usize;
            let byte = Self::byte_at_x(&from, dx, to_row);
            self.caret_wrap_start = Self::on_row_start(&from, to_row, byte);
            self.buf.set_cursor(range.start + byte.min(range.len()), extend);
            self.after_caret_move(window, cx);
            return;
        }
        if extend {
            // 扩选不出单元格:停在格的上/下边缘
            let edge = if dir < 0 { range.start } else { range.end };
            if edge != cur {
                self.caret_wrap_start = false;
                self.buf.set_cursor(edge, true);
                self.after_caret_move(window, cx);
            }
            return;
        }
        let target_row = pos.row as isize + dir;
        let rows = self.table_cells(ix).map_or(0, |cells| table::row_count(&cells));
        if target_row >= 0 && (target_row as usize) < rows {
            // dx 是相对这一格文字左缘的距离,同一列的格文字左缘相同
            self.enter_cell(ix, CellPos { row: target_row as usize, col: pos.col }, dir < 0, dx + spec.inset, window, cx);
            return;
        }
        let abs_x = dx + spec.inset;
        if !self.step_out_of_table(ix, dir, abs_x, false, window, cx) {
            self.sticky_x = None;
            if dir > 0 {
                self.append_paragraph_after(ix, window, cx);
            } else {
                // 全文第一行:退到这一格的开头
                self.caret_wrap_start = false;
                self.buf.set_cursor(range.start, false);
                self.after_caret_move(window, cx);
            }
        }
    }

    /// 光标落进第 `ix` 块表格的 `pos` 格:从下面进来落在末行、从上面进来落在首行,横向取离 `abs_x` 最近的位置。
    fn enter_cell(
        &mut self,
        ix: usize,
        pos: CellPos,
        from_below: bool,
        abs_x: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((range, to, spec)) = self.shape_cell(ix, pos, window) else { return false };
        let row = if from_below { to.line_count().saturating_sub(1) } else { 0 };
        let x = (abs_x - spec.inset).max(0.0);
        let byte = Self::byte_at_x(&to, x, row);
        self.sticky_x = Some(x);
        self.caret_wrap_start = Self::on_row_start(&to, row, byte);
        self.cell = Some(pos);
        self.buf.set_cursor(range.start + byte.min(range.len()), false);
        self.after_caret_move(window, cx);
        true
    }

    /// 走进第 `ix` 块(表格):按横向位置落到首行(从上往下)或末行(从下往上)里最近的单元格。
    fn enter_table(&mut self, ix: usize, dir: isize, abs_x: f32, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(cells) = self.table_cells(ix) else { return false };
        let rows = table::row_count(&cells);
        if rows == 0 {
            return false;
        }
        let pos = CellPos { row: if dir < 0 { rows - 1 } else { 0 }, col: self.col_at_x(table::cols(&cells), abs_x) };
        self.enter_cell(ix, pos, dir < 0, abs_x, window, cx)
    }

    /// 从表格(单元格或表格前后的空行)走到上面/下面那一块;`abs_x` 是光标在阅读列里的横向位置。
    /// 那一侧没有别的块时返回 false。
    fn step_out_of_table(
        &mut self,
        ix: usize,
        dir: isize,
        abs_x: f32,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let next = ix as isize + dir;
        if next < 0 || next >= self.blocks.len() as isize {
            return false;
        }
        let j = next as usize;
        if self.table_cells(j).is_some() {
            return !extend && self.enter_table(j, dir, abs_x, window, cx);
        }
        self.cell = None;
        let start = self.block_ranges.get(j).map_or(0, |r| r.start);
        if let Some((to_range, to, to_spec)) = self.shape_of(j, start, window) {
            let row = if dir < 0 { to.line_count().saturating_sub(1) } else { 0 };
            let x = (abs_x - to_spec.inset).max(0.0);
            let byte = Self::byte_at_x(&to, x, row);
            self.sticky_x = Some(x);
            self.caret_wrap_start = Self::on_row_start(&to, row, byte);
            self.buf.set_cursor(to_range.start + byte, extend);
        } else {
            self.sticky_x = None;
            self.caret_wrap_start = false;
            self.buf.set_cursor(start, extend);
        }
        self.after_caret_move(window, cx);
        true
    }

    /// 单元格里的回车:去下一行同列的格(光标落到格的开头);末行回车在下面加一行。
    fn table_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.block_at(self.buf.cursor);
        let Some(cells) = self.table_cells(ix) else { return };
        let Some(pos) = self.active_cell() else { return };
        let next = CellPos { row: pos.row + 1, col: pos.col };
        if next.row < table::row_count(&cells) {
            if let Some(g) = table::content(&cells, &self.buf.text, next) {
                self.cell = Some(next);
                self.sticky_x = None;
                self.caret_wrap_start = false;
                self.buf.set_cursor(g.start, false);
                self.after_caret_move(window, cx);
            }
            return;
        }
        self.table_new_row(pos.col, window, cx);
    }

    /// Shift+回车：在光标所在的格里插一个 `<br>`。Markdown 表格的一格只有一行，
    /// 格内换行就写 `<br>`，阅读态渲染成换行（与 Typora 一致）；插入后照常重落格子。
    fn table_line_break(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(|buf| buf.insert("<br>"), window, cx);
    }

    /// Tab / Shift+Tab:去下一格(光标落到格的开头)/ 上一格(光标落到格的末尾);末格再按 Tab 在下面加一行。
    fn table_tab(&mut self, backward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.block_at(self.buf.cursor);
        let Some(cells) = self.table_cells(ix) else { return };
        let Some(pos) = self.active_cell() else { return };
        let k = table::index(&cells, pos) as isize + if backward { -1 } else { 1 };
        if k < 0 {
            return;
        }
        if let Some(next) = table::at_index(&cells, k as usize) {
            if let Some(g) = table::content(&cells, &self.buf.text, next) {
                self.cell = Some(next);
                self.sticky_x = None;
                self.caret_wrap_start = false;
                self.buf.set_cursor(if backward { g.end } else { g.start }, false);
                self.after_caret_move(window, cx);
            }
            return;
        }
        if !backward {
            self.table_new_row(0, window, cx);
        }
    }

    // ---- 插入/转换命令（编辑菜单与右键菜单共用；纯文本变换在 commands.rs，可单测） ----

    /// 结构类命令的公共闸门：只在工作于可编辑的正文/列表/引用/标题时生效。
    fn line_command_ready(&self) -> bool {
        if !self.editing() {
            return false;
        }
        let ix = self.block_at(self.buf.cursor);
        !matches!(
            self.blocks.get(ix).as_deref(),
            Some(markdown::Block::Code { .. }) | Some(markdown::Block::Table { .. }) | Some(markdown::Block::RawHtml(_))
        )
    }

    /// 应用 commands.rs 算出的行级变换；替换为空且区间为空时视为无操作。
    fn apply_line_edit(&mut self, edit: commands::LineEdit, window: &mut Window, cx: &mut Context<Self>) {
        let (a, b, ins, caret) = edit;
        if ins.is_empty() && a == b {
            return;
        }
        self.edit(
            |buf| {
                let op = buf.replace_range(a, b, &ins);
                buf.set_cursor(caret.min(buf.text.len()), false);
                Some(op)
            },
            window,
            cx,
        );
    }

    fn set_heading(&mut self, level: u8, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_command_ready() {
            return;
        }
        let text = self.buf.text.clone();
        let cursor = self.buf.cursor;
        if let Some(edit) = commands::heading_edit(&text, cursor, level) {
            self.apply_line_edit(edit, window, cx);
        }
    }

    fn insert_list(&mut self, marker: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_command_ready() {
            return;
        }
        let text = self.buf.text.clone();
        let cursor = self.buf.cursor;
        if let Some(edit) = commands::list_edit(&text, cursor, marker) {
            self.apply_line_edit(edit, window, cx);
        }
    }

    fn insert_code_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_command_ready() {
            return;
        }
        let text = self.buf.text.clone();
        let cursor = self.buf.cursor;
        if let Some(edit) = commands::code_block_edit(&text, cursor) {
            self.apply_line_edit(edit, window, cx);
        }
    }

    fn insert_table(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_command_ready() {
            return;
        }
        let text = self.buf.text.clone();
        let cursor = self.buf.cursor;
        if let Some(edit) = commands::table_edit(&text, cursor) {
            self.apply_line_edit(edit, window, cx);
        }
    }

    fn insert_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing() || self.cell.is_some() {
            return;
        }
        let text = self.buf.text.clone();
        let cursor = self.buf.cursor;
        let sel = self.buf.selection().filter(|_| !matches!(self.blocks.get(self.block_at(cursor)).as_deref(), Some(markdown::Block::Code { .. })));
        let (a, b, ins, caret) = commands::link_edit(&text, cursor, sel);
        if ins.is_empty() {
            return;
        }
        let keep_sel = sel.is_some();
        self.edit(
            move |buf| {
                let op = buf.replace_range(a, b, &ins);
                // 链接选区路径：选中占位的 url 供直接输入；无选区路径：光标落在"标题"后
                if keep_sel {
                    buf.select(caret, caret + 3);
                } else {
                    buf.set_cursor(caret.min(buf.text.len()), false);
                }
                Some(op)
            },
            window,
            cx,
        );
    }

    fn insert_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.line_command_ready() {
            return;
        }
        let cursor = self.buf.cursor;
        let (a, b, ins, caret) = commands::image_edit(cursor);
        self.edit(
            move |buf| {
                let op = buf.replace_range(a, b, &ins);
                buf.select(caret, caret + commands::image_alt().len()); // 选中占位的说明文字
                Some(op)
            },
            window,
            cx,
        );
    }

    /// 右键：记录弹出位置并打开插入菜单（预览模式也打开，只含复制类条目）。
    /// 点在公式上时菜单多一项"复制 LaTeX"。
    fn open_context_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.context_latex = self.formula_at(position);
        self.context_display = self.formula_displayed(position);
        self.context_menu_point = Some(position);
        self.open_menu = Some(MenuKind::Context);
        cx.notify();
    }

    // 动作入口（快捷键 / 菜单派发到这里，逻辑与菜单项共用）

    fn heading_1(&mut self, _: &Heading1, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(1, window, cx);
    }
    fn heading_2(&mut self, _: &Heading2, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(2, window, cx);
    }
    fn heading_3(&mut self, _: &Heading3, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(3, window, cx);
    }
    fn heading_4(&mut self, _: &Heading4, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(4, window, cx);
    }
    fn heading_5(&mut self, _: &Heading5, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(5, window, cx);
    }
    fn heading_6(&mut self, _: &Heading6, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(6, window, cx);
    }
    fn clear_heading(&mut self, _: &ClearHeading, window: &mut Window, cx: &mut Context<Self>) {
        self.set_heading(0, window, cx);
    }
    fn unordered_list(&mut self, _: &UnorderedList, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_list("- ", window, cx);
    }
    fn ordered_list(&mut self, _: &OrderedList, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_list("1. ", window, cx);
    }
    fn task_list(&mut self, _: &TaskList, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_list("- [ ] ", window, cx);
    }
    fn quote_block(&mut self, _: &QuoteBlock, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_list("> ", window, cx);
    }
    fn code_block(&mut self, _: &CodeBlock, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_code_block(window, cx);
    }
    fn insert_table_action(&mut self, _: &Table, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_table(window, cx);
    }
    fn insert_link_action(&mut self, _: &Link, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_link(window, cx);
    }
    fn insert_image_action(&mut self, _: &Image, window: &mut Window, cx: &mut Context<Self>) {
        self.insert_image(window, cx);
    }

    // ---- 放大弹框（预览模式点击图片 / Mermaid 图） ----

    fn zoom_image_requester(&self) -> Rc<dyn Fn(String)> {
        let queue = self.zoom_queue.clone();
        Rc::new(move |url: String| queue.borrow_mut().push(ZoomRequest::Image(url)))
    }

    fn zoom_mermaid_requester(&self) -> Rc<dyn Fn(String)> {
        let queue = self.zoom_queue.clone();
        Rc::new(move |text: String| queue.borrow_mut().push(ZoomRequest::Mermaid(text)))
    }

    /// 打开图片弹框：按弹框尺寸解码（矢量图放大没有意义，跳过）。
    fn zoom_image(&mut self, url: String, cx: &mut Context<Self>) {
        let kind = ImageKind::classify(&url, self.base_dir.as_deref(), &self.attachments);
        let ImageKind::Local { path, .. } = kind else { return };
        if image::is_svg(&path) {
            return;
        }
        let key = ImageKey::new(&path, (1200.0, 760.0), 2.0);
        self.zoom = Some(ZoomView::Image(key.clone()));
        let entity = cx.entity().downgrade();
        spawn_image_decode(cx, entity, key);
        cx.notify();
    }

    /// 打开 Mermaid 弹框：按弹框分辨率重新光栅化。
    fn zoom_mermaid(&mut self, text: String, cx: &mut Context<Self>) {
        self.zoom = Some(ZoomView::Mermaid { text: text.clone() });
        self.zoom_bitmap = None;
        let entity = cx.entity().downgrade();
        spawn_zoom_mermaid(cx, entity, text);
        cx.notify();
    }

    /// 放大弹框：铺满窗口的深色遮罩 + 居中大图，Esc 或点击空白关闭。
    fn zoom_overlay(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let state = self.zoom.clone()?;
        let mono = self.theme.mono_font.clone();
        let close_key = keybind::text("clear_selection", &self.config.keybindings);
        let (bitmap, notice): (Option<Arc<gpui::RenderImage>>, Option<String>) = match &state {
            ZoomView::Image(key) => match self.images.borrow_mut().get_or_request(key.clone()) {
                image::ImageState::Ready(bitmap) => (Some(bitmap), None),
                image::ImageState::Failed(reason) => (None, Some(reason.clone())),
                image::ImageState::Pending => (None, None),
            },
            ZoomView::Mermaid { .. } => match self.zoom_bitmap.clone() {
                Some(Ok(bitmap)) => (Some(bitmap), None),
                Some(Err(reason)) => (None, Some(reason)),
                None => (None, Some(tr!("Mermaid 渲染中…").to_string())),
            },
        };
        let mut content = vec![];
        if let Some(bitmap) = bitmap {
            content.push(
                img(bitmap)
                    .object_fit(gpui::ObjectFit::Contain)
                    .max_w(relative(0.92))
                    .max_h(relative(0.88))
                    .into_any_element(),
            );
        } else if let Some(reason) = notice {
            content.push(
                div()
                    .text_size(px(13.))
                    .font_family(mono)
                    .text_color(gpui::white())
                    .child(reason)
                    .into_any_element(),
            );
        }
        content.push(
            div()
                .mt(px(12.))
                .text_size(px(11.5))
                .text_color(gpui::white().opacity(0.7))
                .child(if close_key.is_empty() {
                    tr!("点击空白处关闭").to_string()
                } else {
                    tr!("{} 或点击空白处关闭", close_key)
                })
                .into_any_element(),
        );
        Some(
            div()
                .id("zoom-scrim")
                .occlude()
                .absolute()
                .inset_0()
                .bg(gpui::black().opacity(0.62))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|viewer, _event, _window, cx| {
                    viewer.zoom = None;
                    viewer.zoom_bitmap = None;
                    cx.notify();
                }))
                .children(content),
        )
        .map(|el| el.into_any_element())
    }

    // ---- 设置页 ----

    fn open_settings(&mut self, _: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_state.is_none() {
            self.settings_state = Some(cx.new(|cx| settings::SettingsState::new(window, cx)));
        }
        // 焦点交给搜索框:一打开就能敲关键字找设置项
        if let Some(state) = &self.settings_state && !self.show_settings {
            gpui::Focusable::focus_handle(state.read(cx), cx).focus(window, cx);
        }
        // 调试构建:设了 TYPEMARK_DEBUG_SETTINGS_PAGE 就直接落到第几页(从 0 数),便于逐页走查
        #[cfg(debug_assertions)]
        if let Some(page) = std::env::var("TYPEMARK_DEBUG_SETTINGS_PAGE").ok().and_then(|p| p.parse::<usize>().ok()) &&
            let Some(state) = &self.settings_state
        {
            state.update(cx, |state, cx| {
                state.set_selected_index(settings::SelectIndex { page_ix: page, group_ix: None }, cx)
            });
        }
        self.show_settings = true;
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_settings {
            return;
        }
        self.show_settings = false;
        self.settings_state = None;
        self.recording_key = None;
        self.key_hint = None;
        // 焦点还给编辑器,快捷键照常生效
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    /// 设置里改主题：就地换配色并写回配置。
    fn set_theme(&mut self, name: ThemeName, cx: &mut Context<Self>) {
        if self.theme.name != name {
            self.theme = self.theme.toggled_theme();
        }
        self.config.theme = Some(match name {
            ThemeName::Light => "light".into(),
            ThemeName::Dark => "dark".into(),
        });
        self.config.save();
        sync_component_theme(&self.theme, cx);
        cx.notify();
    }

    /// 设置里改默认模式：写回配置并立即应用。
    /// 设置里改公式显示：排版效果 / 线性文本。写回配置；文字宽度变了，高度表在下一帧重算。
    fn set_math_display(&mut self, linear: bool, cx: &mut Context<Self>) {
        self.config.math_display = Some(if linear { "linear" } else { "typeset" }.into());
        self.config.save();
        self.math_dirty = true;
        cx.notify();
    }

    /// 右键菜单的"复制 LaTeX"：复制点中的那条公式的 LaTeX（不带定界符）。
    fn copy_latex(&mut self, _action: &CopyLatex, _window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(latex) = self.context_latex.take() {
            self.copy_text(latex, cx);
        }
    }

    /// 鼠标位置下方的公式（LaTeX，不带定界符）；不在公式上返回 None。
    fn formula_at(&self, position: Point<Pixels>) -> Option<String> {
        let src = self.math_hits.borrow().iter().rev().find(|hit| hit.bounds.contains(&position)).map(|hit| hit.src.clone())?;
        let source: &str = &self.buf.text;
        Some(markdown::strip_math_delimiters(source.get(src)?).to_string())
    }

    /// 右键菜单的"复制为 Word 公式"：以 HTML 的形式放进剪贴板，里面是 Word 的原生公式，粘进 Word 就是能编辑的公式。
    fn copy_math_ml(&mut self, _action: &CopyMathMl, window: &mut Window, cx: &mut Context<Self>) {
        let Some(latex) = self.context_latex.take() else { return };
        match typemark::export::omml(&latex, self.context_display) {
            Some(omml) => match typemark::clipboard::copy_html(&typemark::clipboard::word_math_html(&omml)) {
                Ok(()) => self.inform(tr!("已复制：到 Word 里粘贴就是公式"), false, window, cx),
                Err(message) => self.notify(message, window, cx),
            },
            None => self.notify(tr!("这条公式转不成 Word 的公式，可以用「复制 LaTeX」"), window, cx),
        }
    }

    /// 鼠标位置下的公式是不是独立成块的那一种（`$$…$$`）。
    fn formula_displayed(&self, position: Point<Pixels>) -> bool {
        let hit = self.math_hits.borrow();
        hit.iter().rev().find(|hit| hit.bounds.contains(&position)).and_then(|hit| self.buf.text.get(hit.src.clone())).is_some_and(|src| src.starts_with("$$"))
    }

    fn set_default_mode(&mut self, edit: bool, cx: &mut Context<Self>) {
        self.config.default_mode = Some(if edit { "edit".into() } else { "preview".into() });
        self.config.save();
        self.set_edit_mode(edit, cx);
    }

    fn set_fence_autoclose(&mut self, on: bool, cx: &mut Context<Self>) {
        self.config.fence_autoclose = on;
        self.buf.fence_autoclose = on;
        self.config.save();
        cx.notify();
    }

    fn set_check_updates(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.config.check_updates != on {
            self.config.check_updates = on;
            self.config.save();
            cx.notify();
        }
    }

    fn set_caret_blink(&mut self, on: bool, cx: &mut Context<Self>) {
        self.config.caret_blink = on;
        self.config.save();
        // 关掉闪烁:光标常亮(下一次节拍发现开关已关,循环自己退出)
        self.caret_on = true;
        cx.notify();
    }

    /// 设置里改默认附件目录:写回配置,文档里的图片按新的搜索目录重新解析。
    /// 换界面语言：写回配置，之后取到的文字都是新语言的，存下来的几句重算，界面重画。
    fn set_language(&mut self, setting: &str, cx: &mut Context<Self>) {
        self.config.language = (setting != typemark::i18n::SYSTEM).then(|| setting.to_string());
        self.config.save();
        typemark::i18n::set(typemark::i18n::resolve(self.config.language.as_deref()));
        self.update_stats();
        self.save_error = None;
        self.key_hint = None;
        if self.file_path.is_none() {
            self.source_label = tr!("内置示例 sample.md").into();
            // 开着的正是没改过的内置示例：换成新语言的那一份
            if !self.is_dirty() {
                self.load_source(sample_text().to_string(), cx);
                return;
            }
        }
        cx.notify();
    }

    /// 换"命令行与 AI"页里选中的助手:技能文件的落点、MCP 片段跟着变。只是界面上的选择,不写配置。
    fn set_cli_assistant(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.cli_assistant = id;
        cx.notify();
    }

    fn set_attachments_dir(&mut self, dir: &str, cx: &mut Context<Self>) {
        let dir = dir.trim();
        self.config.attachments_dir = (!dir.is_empty()).then(|| dir.to_string());
        self.config.save();
        self.attachments = Arc::new(self.config.attachment_search_dirs());
        self.image_kinds = Arc::new(std::collections::HashMap::new());
        self.refresh_images();
        cx.notify();
    }

    /// 在光标所在行的下面加一个空行(沿用这一行的写法),光标落到新行第 `col` 格。
    fn table_new_row(&mut self, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ix = self.block_at(self.buf.cursor);
        let Some(cells) = self.table_cells(ix) else { return };
        let Some(pos) = self.active_cell() else { return };
        let row = pos.row + 1;
        let Some((at, text, caret)) = table::new_row(&cells, &self.buf.text, pos.row, col) else { return };
        self.cell = Some(CellPos { row, col });
        self.sticky_x = None;
        self.edit(
            |buf| {
                let op = buf.replace_range(at, at, &text);
                buf.set_cursor(caret, false);
                Some(op)
            },
            window,
            cx,
        );
    }

    /// 末行向下走、表格后面没有别的块:在表格后面补一个空段落(与表格隔一个空行),光标落到那一行。
    fn append_paragraph_after(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cells) = self.table_cells(ix) else { return };
        let last = table::row_count(&cells).saturating_sub(1);
        let Some(line) = table::row_line(&cells, &self.buf.text, last) else { return };
        // 紧挨着表格行的下一行会被当成表格的一行:先保证空出一行
        let mut at = line.end;
        let mut had = 0;
        while had < 2 && (self.buf.text[at..].starts_with('\n') || self.buf.text[at..].starts_with("\r\n")) {
            at += if self.buf.text[at..].starts_with("\r\n") { 2 } else { 1 };
            had += 1;
        }
        let add = "\n".repeat(2 - had);
        let caret = at + add.len();
        self.cell = None;
        self.sticky_x = None;
        if add.is_empty() {
            self.buf.set_cursor(caret, false);
            self.after_caret_move(window, cx);
        } else {
            self.edit(
                |buf| {
                    let op = buf.replace_range(at, at, &add);
                    buf.set_cursor(caret, false);
                    Some(op)
                },
                window,
                cx,
            );
        }
    }

    /// 单元格里的退格/向前删:只删本格里的字,`\|` 当一个字;格的左/右边缘上不动(不删分隔竖线)。
    fn table_erase(&mut self, backward: bool, word: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.buf.selection().is_some() {
            self.edit(|buf| buf.delete_selection(), window, cx);
            return;
        }
        let cur = self.buf.cursor;
        let Some(range) = self.cell_range() else { return };
        let Some(raw) = self.typing_cell().and_then(|(c, pos)| table::raw(&c, pos).cloned()) else { return };
        let Some(target) = table::step(&self.buf.text, &range, &raw, cur, if backward { -1 } else { 1 }, word) else {
            return;
        };
        self.edit(|buf| buf.erase_range(cur.min(target), cur.max(target), backward), window, cx);
    }

    /// 正在输入的单元格:区间表与格的位置(光标在单元格里时)。
    fn typing_cell(&self) -> Option<(Cells, CellPos)> {
        let cells = self.table_cells(self.block_at(self.buf.cursor))?;
        Some((cells, self.active_cell()?))
    }

    /// 光标在行尾少写的格里:先把这一格补到行上,光标落到格里,之后的输入才落在这一格。
    /// 返回是否补过(补过之后文本变了)。
    fn materialize_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((cells, pos)) = self.typing_cell() else { return false };
        if !table::is_missing(&cells, &self.buf.text, pos) {
            return false;
        }
        let Some((range, new, caret)) = table::content(&cells, &self.buf.text, pos)
            .and_then(|g| table::insertion(&cells, &self.buf.text, pos, g, ""))
        else {
            return false;
        };
        self.edit(
            |buf| {
                let op = buf.replace_range(range.start, range.end, &new);
                buf.set_cursor(caret, false);
                Some(op)
            },
            window,
            cx,
        );
        true
    }

    // ──────────────── 表格的行列命令 ────────────────

    /// 行列命令的公共闸门:编辑模式 + 光标在某个单元格里。返回格与所在行的格区间表。
    fn table_command_cell(&self) -> Option<(Cells, CellPos)> {
        if !self.editing() {
            return None;
        }
        let pos = self.active_cell()?;
        let cells = self.table_cells(self.block_at(self.buf.cursor))?;
        Some((cells, pos))
    }

    /// 应用 table.rs 算出的多段编辑(一次撤销),光标落到算好的落点(单元格语义由 settle 收拢)。
    fn apply_table_edits(&mut self, edits: table::SpanEdits, caret: usize, window: &mut Window, cx: &mut Context<Self>) {
        let ranges: Vec<Range<usize>> = edits.iter().map(|(r, _)| r.clone()).collect();
        self.edit(
            move |buf| {
                let op = buf.replace_ranges(&ranges, |r, _| {
                    edits.iter().find(|(e, _)| e == r).map(|(_, s)| s.clone()).unwrap_or_default()
                });
                buf.set_cursor(caret.min(buf.text.len()), false);
                op
            },
            window,
            cx,
        );
        // 光标收进它该在的单元格里(插进来的新格是空的,settle 会把管道上的落点钳进去)
        self.sync_cell();
        self.after_caret_move(window, cx);
    }

    fn table_insert_row_above(&mut self, _: &TableInsertRowAbove, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cells, pos)) = self.table_command_cell() else { return };
        let text = self.buf.text.clone();
        if let Some((at, new, caret)) = table::insert_row_above(&cells, &text, pos.row, pos.col) {
            self.edit(
                move |buf| {
                    let op = buf.replace_range(at, at, &new);
                    buf.set_cursor(caret, false);
                    Some(op)
                },
                window,
                cx,
            );
        }
    }

    fn table_insert_row_below(&mut self, _: &TableInsertRowBelow, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, pos)) = self.table_command_cell() else { return };
        self.table_new_row(pos.col, window, cx);
    }

    fn table_delete_row(&mut self, _: &TableDeleteRow, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cells, pos)) = self.table_command_cell() else { return };
        let text = self.buf.text.clone();
        if let Some(range) = table::delete_row(&cells, &text, pos.row) {
            self.edit(|buf| buf.erase_range(range.start, range.end, true), window, cx);
        }
    }

    fn table_insert_col_left(&mut self, _: &TableInsertColLeft, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cells, pos)) = self.table_command_cell() else { return };
        let text = self.buf.text.clone();
        if let Some((edits, caret)) = table::insert_column(&cells, &text, pos.col, pos.row) {
            self.apply_table_edits(edits, caret, window, cx);
        }
    }

    fn table_insert_col_right(&mut self, _: &TableInsertColRight, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cells, pos)) = self.table_command_cell() else { return };
        let text = self.buf.text.clone();
        if let Some((edits, caret)) = table::insert_column(&cells, &text, pos.col + 1, pos.row) {
            self.apply_table_edits(edits, caret, window, cx);
        }
    }

    fn table_delete_col(&mut self, _: &TableDeleteCol, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cells, pos)) = self.table_command_cell() else { return };
        let text = self.buf.text.clone();
        if let Some((edits, target)) = table::delete_column(&cells, &text, pos.col, pos) {
            // 光标落到收拢后的那一格:先按"删完之后的行首格"算,再让 settle 钳进格里的内容
            let caret = table::raw(&cells, target).map(|r| r.start).unwrap_or(0);
            self.apply_table_edits(edits, caret, window, cx);
        }
    }

    // ──────────────── 编辑:鼠标 ────────────────

    /// 屏幕位置 → 源码字节 + 光标是否落在所在视觉行的最左边(折行出来的续行行首上的光标归这一行)。
    /// 先看是否正落在某段文字上;落在某个块的条目里(图片、留白、代码框边距)就取该块里最近的文字行;
    /// 都不在就取全文最近的文字行。
    fn hit_test(&self, pos: Point<gpui::Pixels>) -> Option<Hit> {
        let geoms = self.geoms.borrow();
        if let Some(g) = geoms.iter().rev().find(|g| g.bounds.contains(&pos)) {
            let (byte, at_wrap_start) = self.byte_at_geom(g, pos);
            return Some(Hit { byte, at_wrap_start, cell: g.cell });
        }
        let item = self.item_at(pos);
        let in_item: Vec<&TextGeom> =
            geoms.iter().filter(|g| item.is_some_and(|(ix, _)| g.block_ix == ix)).collect();
        // 表格:点在单元格的空白、内边距上时按"哪一行哪一列"落到格上
        // (空格没有文字,按最近的文字找会落到别的格)
        if item.is_some_and(|(ix, _)| self.table_cells(ix).is_some()) {
            let cells: Vec<&TextGeom> = in_item.iter().copied().filter(|g| g.cell.is_some()).collect();
            let pad = self.metrics().table_pad_y() + 4.0;
            if let Some(g) = table_cell_hit(&cells, pos, pad) {
                let inside = point(
                    pos.x.clamp(g.bounds.left(), g.bounds.right()),
                    pos.y.clamp(g.bounds.top(), g.bounds.bottom()),
                );
                let (byte, at_wrap_start) = self.byte_at_geom(g, inside);
                return Some(Hit { byte, at_wrap_start, cell: g.cell });
            }
        }
        if let Some((g, disp)) = nearest_text(in_item.iter().copied(), pos) {
            // 把位置钳进文字范围后再看它在行内的哪里
            let inside = point(
                pos.x.clamp(g.bounds.left(), g.bounds.right()),
                pos.y.clamp(g.bounds.top(), g.bounds.bottom()),
            );
            return Some(Hit {
                byte: g.map.to_source(&self.buf.text, disp),
                at_wrap_start: self.byte_at_geom(g, inside).1,
                cell: g.cell,
            });
        }
        // 块里没有文字(图片、mermaid 图、分隔线):按上下半块落到块首或块尾
        if let Some((ix, bounds)) = item {
            let r = self.block_ranges.get(ix)?;
            let top_half = f32::from(pos.y) < f32::from(bounds.top()) + f32::from(bounds.size.height) / 2.0;
            let end = r.start + self.buf.text.get(r.clone()).map_or(0, |s| s.trim_end().len());
            return Some(Hit { byte: if top_half { r.start } else { end }, at_wrap_start: false, cell: None });
        }
        if let Some((g, disp)) = nearest_text(geoms.iter(), pos) {
            let inside = point(
                pos.x.clamp(g.bounds.left(), g.bounds.right()),
                pos.y.clamp(g.bounds.top(), g.bounds.bottom()),
            );
            return Some(Hit {
                byte: g.map.to_source(&self.buf.text, disp),
                at_wrap_start: self.byte_at_geom(g, inside).1,
                cell: g.cell,
            });
        }
        let byte = if f32::from(pos.y) < f32::from(self.list_state.viewport_bounds().top()) {
            self.editable_start()
        } else {
            self.buf.text.len()
        };
        Some(Hit { byte, at_wrap_start: false, cell: None })
    }

    /// 某个源码字节在表格块里的落点(不在表格里返回 None)。
    fn spot_at(&self, byte: usize) -> Option<TableSpot> {
        let cells = self.table_cells(self.block_at(byte))?;
        Some(table::spot(&cells, &self.buf.text, byte))
    }

    /// 某段文字(窗口坐标)上的位置 → 源码字节,以及它是否就是所在视觉行的行首。
    fn byte_at_geom(&self, g: &TextGeom, pos: Point<gpui::Pixels>) -> (usize, bool) {
        let text = &self.buf.text;
        let byte = g.map.to_source(text, index_at(&g.layout, pos));
        let row_start = g.map.to_source(text, index_at(&g.layout, point(g.bounds.left(), pos.y)));
        (byte, byte == row_start)
    }

    /// 位置落在哪个块的条目里(列表条目首尾相接,条目之间没有空隙)。
    fn item_at(&self, pos: Point<gpui::Pixels>) -> Option<(usize, Bounds<gpui::Pixels>)> {
        let mut ix = self.list_state.logical_scroll_top().item_ix;
        while let Some(b) = self.list_state.bounds_for_item(ix) {
            if pos.y < b.top() {
                return None;
            }
            if pos.y <= b.bottom() {
                return Some((ix, b));
            }
            ix += 1;
        }
        None
    }

    /// 位置上是不是链接文字(编辑模式下 Ctrl+点击才打开)。
    fn link_at(&self, pos: Point<gpui::Pixels>) -> Option<String> {
        let geoms = self.geoms.borrow();
        let g = geoms.iter().rev().find(|g| g.bounds.contains(&pos))?;
        let disp = index_at(&g.layout, pos);
        g.links.iter().find(|(r, _)| r.contains(&disp)).map(|(_, url)| url.clone())
    }

    fn mouse_down(
        &mut self,
        pos: Point<gpui::Pixels>,
        clicks: usize,
        extend: bool,
        ctrl: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        // 先记下手势开始时的活动块和光标:本次手势里形态保持不变,字节映射才稳定
        self.gesture_live = self.live_block();
        self.gesture_caret = Some(self.current_caret());
        let Some(Hit { byte: hit_byte, at_wrap_start, cell }) = self.hit_test(pos) else { return };
        let mut byte = hit_byte.max(self.editable_start());
        // 点在表格单元格上:光标落进这一格(格里的空白处也算)
        if let Some(pos) = cell
            && let Some(g) =
                self.table_cells(self.block_at(byte)).and_then(|c| table::content(&c, &self.buf.text, pos))
        {
            byte = byte.clamp(g.start, g.end);
        }
        self.cell = cell;
        // 点一下就是新的横向位置:上下移动保持的列、折行边界上的归属都作废
        self.sticky_x = None;
        self.caret_wrap_start = false;
        // 双击的第一下落下光标时,所在块已经换成源码形态,列表、引用的文字会横移;
        // 第二下鼠标没挪动的话还按第一下点中的字来选词,不然会选到旁边的字
        let same_spot = |press: &(Point<gpui::Pixels>, usize, std::time::Instant)| {
            press.2.elapsed().as_millis() < 600
                && f32::from((pos.x - press.0.x).abs()) <= 6.0
                && f32::from((pos.y - press.0.y).abs()) <= 6.0
        };
        if clicks == 2 && let Some((_, hit, _)) = self.press.filter(same_spot) {
            byte = hit;
        }
        match clicks {
            2 => {
                let r = word_range(&self.buf.text, byte);
                self.buf.select(r.start, r.end);
            }
            _ if clicks >= 3 => {
                // 表格:三击选中这一格的内容;表格前/后的空行只选这一行
                let r = match (cell, self.spot_at(byte)) {
                    (Some(pos), _) => {
                        self.table_cells(self.block_at(byte)).and_then(|c| table::content(&c, &self.buf.text, pos)).unwrap_or(byte..byte)
                    }
                    (_, Some(TableSpot::Line { .. })) => line_range(&self.buf.text, byte),
                    _ => self.block_ranges.get(self.block_at(byte)).unwrap_or(byte..byte),
                };
                self.buf.select(r.start, r.end);
            }
            _ => {
                if ctrl && !extend && let Some(url) = self.link_at(pos) {
                    follow_link(&toc_read(&self.toc), &url, &self.list_state, &self.toc_list_state, &self.active_block_ix);
                    // 跳转只是登记了目标位置和目录高亮,要有新的一帧才会生效
                    cx.notify();
                    return;
                }
                self.buf.set_cursor(byte, extend);
                self.caret_wrap_start = at_wrap_start;
                self.press = Some((pos, byte, std::time::Instant::now()));
            }
        }
        self.selecting = clicks == 1;
        self.after_caret_move_inner(window, cx, false);
    }

    /// 按住拖动:把选区扩到鼠标下。
    fn mouse_drag(&mut self, pos: Point<gpui::Pixels>, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if let Some(Hit { byte, at_wrap_start, cell: _ }) = self.hit_test(pos) {
            // 刚按下就拖进表格时缓冲区里还没有选区:锚点就是按下的位置
            let anchor = self.buf.anchor.or_else(|| self.press.as_ref().map(|(_, byte, _)| *byte));
            let byte = self.clamp_focus(byte.max(self.editable_start()), anchor);
            if byte != self.buf.cursor {
                self.buf.set_cursor(byte, true);
                self.caret_wrap_start = at_wrap_start;
                cx.notify();
            }
        }
    }
}

/// 编辑后列表的滚动位置:编辑前贴着视口顶部的那段文字,编辑后还贴着视口顶部。
/// 源码位置随编辑平移;顶部那块被并进前面的块时(行首退格),把并进来的高度补到偏移里。
fn anchored_top(
    old_ranges: &markdown::RangeTable,
    old_top: ListOffset,
    new_ranges: &markdown::RangeTable,
    op: &EditOp,
    old_table: &HeightTable,
    m: &metrics::Metrics,
) -> ListOffset {
    let (t_ix, t_off) = (old_top.item_ix, f32::from(old_top.offset_in_item));
    let Some(old) = old_ranges.get(t_ix) else {
        return ListOffset { item_ix: t_ix.min(new_ranges.len()), offset_in_item: px(t_off) };
    };
    // 源码位置随编辑平移:编辑点之后的位置整体移动;插在块起点上的文字算作块的一部分,块起点不动
    let moved = |p: usize| {
        let (a, b) = (op.start, op.start + op.removed.len());
        if p >= b && (p > b || !op.removed.is_empty()) {
            p + op.inserted.len() - op.removed.len()
        } else if p > a {
            a
        } else {
            p
        }
    };
    let p = moved(old.start);
    let ix = new_ranges.starts_until(p).saturating_sub(1);
    let offset = match new_ranges.get(ix) {
        Some(r) if r.start == p => t_off,
        Some(r) => {
            // 原来的顶部块不再从同一位置开始:往回找它并进了哪些块,按旧高度补上偏移
            let mut merged = 0.0;
            for j in (0..t_ix).rev() {
                merged += old_table.item_top(j + 1) - old_table.item_top(j) - m.gap();
                if moved(old_ranges.get(j).map_or(0, |r| r.start)) == r.start {
                    break;
                }
            }
            if merged > 0.0 { t_off + merged } else { 0.0 }
        }
        None => 0.0,
    };
    ListOffset { item_ix: ix, offset_in_item: px(offset) }
}

/// 表格里的点击落在哪个单元格的文字上:行取文字顶端离点击最近的那一行(同一行各格文字顶端相同),
/// 列取文字左缘在点击点左边(最近)的那一格。点击在表格上下留白(超过 `pad`)之外返回 None。
fn table_cell_hit<'a>(cells: &[&'a TextGeom], pos: Point<gpui::Pixels>, pad: f32) -> Option<&'a TextGeom> {
    let (x, y) = (f32::from(pos.x), f32::from(pos.y));
    let (top, bottom) = cells.iter().fold((f32::MAX, f32::MIN), |(t, b), g| {
        (t.min(f32::from(g.bounds.top())), b.max(f32::from(g.bounds.bottom())))
    });
    if cells.is_empty() || y < top - pad || y > bottom + pad {
        return None;
    }
    let row_top = cells.iter().map(|g| f32::from(g.bounds.top())).min_by_key(|t| (t - y).abs().to_bits())?;
    let row: Vec<&TextGeom> = cells.iter().copied().filter(|g| f32::from(g.bounds.top()) == row_top).collect();
    row.iter()
        .copied()
        .filter(|g| f32::from(g.bounds.left()) <= x)
        .max_by_key(|g| f32::from(g.bounds.left()).to_bits())
        .or_else(|| row.iter().copied().min_by_key(|g| f32::from(g.bounds.left()).to_bits()))
}

/// 离 `pos` 最近的一段文字(先比纵向距离,再比横向):返回它和把 pos 钳进边界后所在的显示字节。
fn nearest_text<'a>(geoms: impl Iterator<Item = &'a TextGeom>, pos: Point<gpui::Pixels>) -> Option<(&'a TextGeom, usize)> {
    let gap = |v: gpui::Pixels, lo: gpui::Pixels, hi: gpui::Pixels| {
        if v < lo { f32::from(lo - v) } else if v > hi { f32::from(v - hi) } else { 0.0 }
    };
    let mut best: Option<(f32, &TextGeom)> = None;
    for g in geoms {
        let score = gap(pos.y, g.bounds.top(), g.bounds.bottom()) * 1000.0 + gap(pos.x, g.bounds.left(), g.bounds.right());
        if best.map_or(true, |(s, _)| score < s) {
            best = Some((score, g));
        }
    }
    let (_, g) = best?;
    let inside = point(
        pos.x.clamp(g.bounds.left(), g.bounds.right()),
        pos.y.clamp(g.bounds.top(), g.bounds.bottom()),
    );
    Some((g, index_at(&g.layout, inside)))
}

impl Viewer {
    // ──────────────── 编辑:事件接线 ────────────────

    /// 正文区的鼠标监听:铺在文档区最上层(只登记事件,不挡下层)。
    /// 编辑模式在这里落光标、拖动扩选、双击选整块、三击选整块、Ctrl+点击开链接;
    /// 右键菜单两种模式都从这里打开。
    fn doc_mouse_layer(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let edit = self.edit_mode;
        let entity = cx.entity().downgrade();
        let list_state = self.list_state.clone();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _cx: &mut App| {
                let hitbox = std::rc::Rc::new(hitbox);
                if edit {
                    window.on_mouse_event({
                        let hitbox = hitbox.clone();
                        let (entity, list_state) = (entity.clone(), list_state.clone());
                        move |event: &MouseDownEvent, phase, window, cx: &mut App| {
                            if phase != DispatchPhase::Bubble
                                || event.button != MouseButton::Left
                                || !hitbox.is_hovered(window)
                            {
                                return;
                            }
                            // 右侧滚动条那一窄条是拖滚动条,不算点正文
                            let right = f32::from(list_state.viewport_bounds().right()) - SCROLLBAR_STRIP;
                            if f32::from(event.position.x) >= right {
                                return;
                            }
                            let _ = entity.update(cx, |viewer, cx| {
                                viewer.mouse_down(
                                    event.position,
                                    event.click_count,
                                    event.modifiers.shift,
                                    event.modifiers.control,
                                    window,
                                    cx,
                                )
                            });
                            cx.stop_propagation();
                        }
                    });
                }
                // 右键：打开插入菜单（点在公式上时菜单多一项"复制 LaTeX"）
                window.on_mouse_event({
                    let (entity, hitbox) = (entity.clone(), hitbox.clone());
                    move |event: &MouseDownEvent, phase, window, cx: &mut App| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Right
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                                        let _ = entity.update(cx, |viewer, cx| viewer.open_context_menu(event.position, cx));
                                        cx.stop_propagation();
                        let _ = window;
                    }
                });
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |event: &MouseMoveEvent, phase, _window, cx: &mut App| {
                        if phase != DispatchPhase::Bubble || !event.dragging() {
                            return;
                        }
                        let _ = entity.update(cx, |viewer, cx| viewer.mouse_drag(event.position, cx));
                    }
                });
                window.on_mouse_event({
                    let entity = entity.clone();
                    move |_event: &MouseUpEvent, phase, _window, cx: &mut App| {
                        if phase == DispatchPhase::Bubble {
                            let _ = entity.update(cx, |viewer, cx| {
                                viewer.selecting = false;
                                // 解除冻结:活动块切到光标现在所在的块(点进代码块等多出的
                                // 围栏行这时才出现,手势里的字节映射不受影响)
                                viewer.gesture_live = None;
                                viewer.gesture_caret = None;
                                cx.notify();
                            });
                        }
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// 每帧登记输入法接口(文字输入、候选窗定位都从这里进来):挂在根焦点句柄上,本身不占地方。
    fn input_canvas(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let focus = self.focus_handle.clone();
        let entity = cx.entity();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx: &mut App| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
            },
        )
        .into_any_element()
    }
}

/// mermaid 后台渲染:阻塞调用放后台线程,完成后写回状态并刷新界面。
/// 派发一张 mermaid 图的后台渲染(纯 Rust 内置渲染器),完成后写回状态并刷新界面。
fn spawn_mermaid_render(cx: &mut App, entity: gpui::WeakEntity<Viewer>, text: String) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let key = mermaid::content_key(&text);
        // 槽位宽 800 高约 416,2x 清晰度光栅化
        let result = cx
            .background_executor()
            .spawn(async move { mermaid::render_to_bitmap(&text, 800.0, 416.0) })
            .await;
        let _ = entity.update(cx, |viewer, cx| {
            viewer.mermaid.borrow_mut().insert(key,
                match result {
                    Ok(bitmap) => MermaidState::Ready(bitmap),
                    Err(reason) => MermaidState::Failed(reason),
                },
            );
            cx.notify();
        });
    })
    .detach();
}

/// 后台排版一批公式(阻塞调用放后台线程),完成后写回状态、标记高度表要重算并刷新界面。
fn spawn_math_typeset(cx: &mut App, entity: gpui::WeakEntity<Viewer>, requests: Vec<MathRequest>, family: String) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let results = cx
            .background_executor()
            .spawn(async move {
                requests
                    .into_iter()
                    .map(|request| {
                        // 排版引擎在某条公式上崩了,只让这一条失败,不拖累同批的其它公式
                        let typeset = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            math::typeset(&request.latex, request.display, Some(&family))
                        }));
                        let state = match typeset {
                            Ok(Ok(formula)) => MathState::Ready(Arc::new(formula)),
                            Ok(Err(err)) => MathState::Failed(err.to_string()),
                            Err(panic) => {
                                let reason = panic
                                    .downcast_ref::<String>()
                                    .map(String::as_str)
                                    .or_else(|| panic.downcast_ref::<&str>().copied())
                                    .unwrap_or(tr!("未知原因"));
                                MathState::Failed(tr!("排版引擎内部出错：{}", reason))
                            }
                        };
                        (request.key, state)
                    })
                    .collect::<Vec<_>>()
            })
            .await;
        let _ = entity.update(cx, |viewer, cx| {
            {
                let mut states = viewer.math.borrow_mut();
                let mut inflight = viewer.math_inflight.borrow_mut();
                for (key, state) in results {
                    states.insert(key, state);
                    inflight.remove(&key);
                }
            }
            viewer.math_dirty = true;
            cx.notify();
        });
    })
    .detach();
}

/// 登记数学字体:typst 排版与 gpui 绘制用同一份字节,字形号只在这份文件内有意义。
fn register_math_font(cx: &mut gpui::App) {
    if let Err(err) = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(math::MATH_FONT)]) {
        eprintln!("{}", tr!("登记数学字体失败：{}", err));
    }
}

/// 块级公式的高度回调(高度表用,渲染层按同一种尺寸画):排出来的按公式高度;排不出来的按源码行数加
/// 一行错误提示;还没排出来、或不显示排版效果时返回 None,按源码文字折行估算。
fn math_sizer<'a>(
    states: &'a Rc<RefCell<std::collections::HashMap<u64, MathState>>>,
    lines: LineCounter<'a>,
    typeset: bool,
) -> impl Fn(&str, f32, &metrics::Metrics) -> Option<f32> + use<'a> {
    move |text, width, m| {
        let Some(state) = states.borrow().get(&math::key(markdown::math_source(text), true)).cloned() else {
            return None;
        };
        match state {
            MathState::Ready(formula) if typeset => {
                let scale = math::display_scale(formula.width, m.em(1.0), width.min(COLUMN_W));
                Some((formula.ascent + formula.descent) * m.em(1.0) * scale)
            }
            MathState::Failed(_) if typeset => Some(
                lines(&[markdown::Inline::Math(markdown::Text::new(text, None))], m.em(1.0), width).max(1.0) * m.line()
                    + m.math_error_gap()
                    + m.math_error_line(),
            ),
            _ => None,
        }
    }
}

/// 后台按弹框分辨率光栅化 Mermaid 图,完成后写进放大弹框状态。
fn spawn_zoom_mermaid(cx: &mut App, entity: gpui::WeakEntity<Viewer>, text: String) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = cx
            .background_executor()
            .spawn(async move { mermaid::render_to_bitmap(&text, 1200.0, 760.0) })
            .await;
        let _ = entity.update(cx, |viewer, cx| {
            viewer.zoom_bitmap = Some(result);
            cx.notify();
        });
    })
    .detach();
}

/// 输入法接口:文字输入(含 IME 上屏)与候选窗定位都经过这里,操作的都是全文缓冲。
impl EntityInputHandler for Viewer {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = &self.buf.text;
        let (a, b) = (byte_at_utf16(text, range.start), byte_at_utf16(text, range.end));
        if a > b || b > text.len() {
            return None;
        }
        *adjusted = Some(utf16_len(text, a)..utf16_len(text, b));
        Some(text[a..b].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if !self.editing() {
            return None;
        }
        let text = &self.buf.text;
        let (head, tail) = (self.buf.cursor, self.buf.anchor.unwrap_or(self.buf.cursor));
        Some(UTF16Selection {
            range: utf16_len(text, head.min(tail))..utf16_len(text, head.max(tail)),
            reversed: head < tail,
        })
    }

    /// 输入法组字中:预编辑文本的范围(UTF-16 坐标)。平台层靠它知道上屏时该替换掉哪段。
    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        self.buf.marked_range().map(|r| utf16_len(&self.buf.text, r.start)..utf16_len(&self.buf.text, r.end))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.buf.unmark_text();
    }

    /// 给了范围就替换那段(平台层收回预编辑时给的就是预编辑的范围);没给范围:
    /// 组字中是上屏(替换预编辑),否则是普通输入(替换选区或在光标处插入)。
    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 没落下光标时输入不入文(否则会在看不见的地方改掉文档)
        if !self.editing() {
            return;
        }
        // 表格单元格里:竖线转义、换行并成空格(单元格只有一行);行尾少写的格先补到行上
        let in_cell = self.active_cell().is_some();
        let text = if in_cell {
            self.materialize_cell(window, cx);
            table::escape(text)
        } else {
            text.to_string()
        };
        self.edit(
            |buf| match range_utf16 {
                Some(range) => {
                    let (a, b) = (byte_at_utf16(&buf.text, range.start), byte_at_utf16(&buf.text, range.end));
                    if buf.marked_range() == Some(a..b) { buf.clear_marked_text() } else { Some(buf.replace_range(a, b, &text)) }
                }
                None if buf.marked_range().is_some() => buf.commit_text(&text),
                None => buf.type_text(&text),
            },
            window,
            cx,
        );
    }

    /// 输入法更新预编辑文本:替换当前预编辑(刚开始组字时替换选区),新文本成为预编辑。
    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing() {
            return;
        }
        // 单元格里组字同样要转义;补格之后文本变了,平台给的旧范围作废
        let in_cell = self.active_cell().is_some();
        let (range_utf16, new_text) = if in_cell {
            let filled = self.materialize_cell(window, cx);
            (if filled { None } else { range_utf16 }, table::escape(new_text))
        } else {
            (range_utf16, new_text.to_string())
        };
        self.edit(
            |buf| match range_utf16 {
                Some(range) => buf.set_marked_range(
                    byte_at_utf16(&buf.text, range.start),
                    byte_at_utf16(&buf.text, range.end),
                    &new_text,
                ),
                None => buf.set_marked_text(&new_text),
            },
            window,
            cx,
        );
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // 候选窗跟着光标走:直接用最近一帧画出来的光标矩形
        self.caret_rect.get()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let byte = self.hit_test(point)?.byte;
        Some(utf16_len(&self.buf.text, byte))
    }
}

/// 渲染单条目录条目（虚拟化目录列表的条目构建）。
fn render_toc_entry(
    item_ix: usize,
    toc: &TocHandle,
    theme: &Theme,
    active_cell: &Rc<Cell<Option<usize>>>,
    doc_list: &gpui::ListState,
    toc_list: &ListState,
    view_id: gpui::EntityId,
) -> gpui::AnyElement {
    // 目录句柄留给点击回调;这里只借读锁里的那一条
    let handle = Arc::clone(toc);
    let toc = toc_read(toc);
    let Some(entry) = toc.get(item_ix) else {
        return div().into_any_element();
    };
    let block_ix = entry.block_ix;
    let indent = px(toc_indent(entry.level));
    let is_active = active_cell.get() == Some(block_ix);
    let text_size = px(toc_font(entry.level));

    let active_cell = active_cell.clone();
    let doc_list = doc_list.clone();
    let toc_list = toc_list.clone();
    let toc = handle;

    div()
        .id(("toc-entry", block_ix))
        // 至少撑满侧边栏宽度:标题文字右侧的空白也属于这一行的点击区域
        .min_w_full()
        .h(px(TOC_ROW_H))
        .flex()
        .flex_row()
        .items_center()
        .pl(indent)
        .pr(px(8.))
        .rounded(px(5.))
        .text_size(text_size)
        // 单行显示:超出容器宽度的部分由外层横向滚动查看
        .whitespace_nowrap()
        .line_height(relative(1.45))
        .when(is_active, |el| el.bg(theme.sidebar_active_bg))
        .hover(|style| style.bg(theme.chrome_hover_bg).cursor_pointer())
        .cursor_pointer()
        .on_click(move |_event, _window, cx| {
            jump_to_heading(&toc_read(&toc), block_ix, &doc_list, &toc_list, &active_cell);
            cx.notify(view_id);
        })
        .child(text_el(
            entry.text.clone(),
            gpui::Font {
                family: theme.body_font.clone(),
                weight: if is_active { gpui::FontWeight::SEMIBOLD } else { gpui::FontWeight::NORMAL },
                ..gpui::font("")
            },
            if is_active { theme.sidebar_active_fg } else { theme.chrome_fg },
            theme,
        ))
        .into_any_element()
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 查找的当前项还差拍数没滚到位:要先于下面清空几何登记表,用的是上一帧的几何
        if self.find_reveal > 0 {
            self.reveal_find_match(window, cx);
        }
        if self.reveal_block.is_some() {
            self.reveal_block_top(window, cx);
        }
        // 公式排完了:带公式的块高度变了,只重算这几条(排版完成前后滚动位置不跳)
        if self.math_dirty {
            self.math_dirty = false;
            if self.table_width > 1.0 {
                let width = self.table_width;
                self.refresh_math_heights(width, window.text_system().clone());
            }
        }
        // 上一次拖放已经结束(松手、拖出窗口、被取消):撤掉拖放提示框
        if self.drag_hover.get() && !cx.has_active_drag() {
            self.drag_hover.set(false);
        }
        // 标题:当前文件名 - Typemark(变了才重新设置)
        self.sync_title(window);
        // 本帧显示中的图片记为"最近使用",缓存淘汰时保留它们;文本几何登记表每帧重建
        self.images.borrow_mut().begin_frame();
        self.geoms.borrow_mut().clear();
        self.math_hits.borrow_mut().clear();
        let selected_block_ix = match self.selection.borrow().as_ref() {
            Some(Selection::CodeBlock { block_ix, .. }) => Some(*block_ix),
            _ => None,
        };
        let view_id = cx.entity().entity_id();
        let entity = cx.entity();
        self.window_size = window.viewport_size();
        // 二级菜单只属于文件菜单;主菜单换了或关了,它跟着收起。
        // 没在显示就把它的区域记录清掉,否则关菜单的守卫会把那块地方当成二级菜单内部
        if self.open_menu != Some(MenuKind::File) {
            self.submenu_open = None;
        }
        if self.submenu_open.is_none() {
            self.submenu_bounds.set(None);
        }
        let m = self.metrics();
        // 阅读列上下的内边距。正文可视区 = 列表视口 + 这两段,滚动条的轨道按整个可视区铺
        let (column_pt, column_pb) = (px(m.gap()), px(m.em(3.0)));
        // 列表实际文字宽度与建表宽度不一致(首次布局/窗口变窄/缩放)时重建高度表
        let viewport = self.list_state.viewport_bounds().size;
        let text_width = f32::from(viewport.width);
        if text_width > 1.0 && (self.table_width - text_width).abs() > 0.5 {
            self.rebuild_height_table(text_width, window.text_system().clone());
        }
        // 激活块(源码形态)按这个宽度折行,键盘导航的整形也用它,两边才一致
        if text_width > 1.0 {
            self.text_width = text_width;
        }
        // 文末留白(视口高度的 3/4):末尾章节基本能滚到视口顶部,滚到底时顶部仍留着最后一段内容,
        // 不会出现整屏空白。留白作为最后一块的额外下边距进入滚动范围,高度表同步记录
        let tail_pad = (f32::from(viewport.height) * 0.75).max(0.0);
        if tail_pad > 0.0 && self.height_table.tail != tail_pad {
            let mut table = (*self.height_table).clone();
            table.set_tail(tail_pad);
            self.height_table = std::sync::Arc::new(table);
            self.remeasure_items();
        }
        // 活动块(源码形态)与它显示所按的光标:拖选手势期间两者都冻结在按下时的状态
        let live_block = self.live_block();
        let live_caret = self.live_caret();
        let opts = RenderOptions {
            metrics: m,
            selection: self.selection.clone(),
            last_click: self.last_click.clone(),
            selected_block_ix,
            view_id,
            image_kinds: self.image_kinds.clone(),
            images: self.images.clone(),
            pixel_ratio: window.scale_factor(),
            mermaid_states: self.mermaid.clone(),
            spawn_mermaid: Some(self.mermaid_requester()),
            on_zoom_image: Some(self.zoom_image_requester()),
            on_zoom_mermaid: Some(self.zoom_mermaid_requester()),
            editing: self.edit_mode,
            live_block,
            live_cell: live_block.and(live_caret.cell),
            cursor: live_caret.cursor,
            caret_wrap_start: live_caret.wrap_start,
            caret_on: self.caret_on,
            edit_selection: self.buf.selection().map(|(a, b)| a..b),
            source: self.buf.text.clone(),
            ranges: self.block_ranges.clone(),
            marked: self.buf.marked_range(),
            caret_rect: self.caret_rect.clone(),
            reveal_caret: self.reveal_caret.clone(),
            geoms: self.geoms.clone(),
            toc: self.toc.clone(),
            list_state: self.list_state.clone(),
            toc_list_state: self.toc_list_state.clone(),
            active_block_ix: self.active_block_ix.clone(),
            drag: self.drag.clone(),
            link_hover: self.link_hover.clone(),
            tail_pad,
            code_scrolls: self.code_scrolls.clone(),
            search: self.find_marks(),
            math_states: self.math.clone(),
            queue_math: Some(self.math_requester()),
            inline_math: self.inline_math(true),
            math_hits: self.math_hits.clone(),
            math_font: self.math_font.clone(),
            math_typeset: self.math_typeset(),
            text_width: self.text_width,
        };
        let dirty = self.dirty;
        let drag_hover = self.drag_hover.clone();

        // 编辑模式的鼠标监听(铺在文档区最上层)
        let mouse_layer = Some(self.doc_mouse_layer(cx));
        // 右键插入菜单(挂在鼠标位置上,延迟绘制保证盖在最上层)
        let context_popup = (self.open_menu == Some(MenuKind::Context)).then(|| {
            let point = self.context_menu_point.unwrap_or_default();
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .position(point)
                    .snap_to_window()
                    .child(self.menu_popup(MenuKind::Context, cx)),
            )
            .with_priority(1)
        });
        // 文件菜单的二级菜单:和右键菜单一样挂在窗口根上,不被主菜单的裁切挡住,也盖在主菜单上面
        let submenu_popup = self.submenu_open.map(|id| self.submenu_popup(id, cx));
        if self.toc_w <= 0.0 {
            self.toc_widths = toc_entry_widths(&toc_read(&self.toc), &self.theme, Some(window.text_system().clone()));
            self.toc_w = toc_width_of(&self.toc_widths);
        }
        let toc_list_w = self.toc_list_width();
        if self.open_menu.is_none() {
            self.menu_bounds.set(None);
        }

        div()
            .id("root")
            .key_context("TypemarkEditor")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(self.theme.bg)
            .text_color(self.theme.text)
            // 拖文件进来:整个窗口都是放置区。拖动经过时记下状态并请求重绘,虚线框在帧末画(不占布局)
            .relative()
            .on_drag_move::<gpui::ExternalPaths>(move |_, _, cx| {
                if !drag_hover.get() {
                    drag_hover.set(true);
                    cx.notify(view_id);
                }
            })
            .on_drop(cx.listener(|viewer, paths: &gpui::ExternalPaths, window, cx| {
                viewer.drop_paths(paths, window, cx)
            }))
            // 快捷键动作（焦点在根节点上，菜单项点击也派发到这里，逻辑只有一份）
            .on_action(cx.listener(Viewer::insert_tab))
            .on_action(cx.listener(Viewer::open_file_dialog))
            .on_action(cx.listener(Viewer::reload_sample))
            .on_action(cx.listener(Viewer::zoom_in))
            .on_action(cx.listener(Viewer::zoom_out))
            .on_action(cx.listener(Viewer::zoom_reset))
            .on_action(cx.listener(Self::editor_only(Viewer::toggle_editing)))
            .on_action(cx.listener(Viewer::save_file))
            .on_action(cx.listener(Viewer::save_file_as))
            .on_action(cx.listener(Self::editor_only(Viewer::undo)))
            .on_action(cx.listener(Self::editor_only(Viewer::redo)))
            .on_action(cx.listener(Self::editor_only(Viewer::cut)))
            .on_action(cx.listener(Self::editor_only(Viewer::paste)))
            .on_action(cx.listener(Self::editor_only(Viewer::select_all)))
            .on_action(cx.listener(Viewer::toggle_theme))
            .on_action(cx.listener(Viewer::toggle_sidebar))
            .on_action(cx.listener(Self::editor_only(Viewer::copy_selection)))
            .on_action(cx.listener(Self::editor_only(Viewer::open_find)))
            .on_action(cx.listener(Self::editor_only(Viewer::open_find_replace)))
            .on_action(cx.listener(Viewer::table_insert_row_above))
            .on_action(cx.listener(Viewer::table_insert_row_below))
            .on_action(cx.listener(Viewer::table_delete_row))
            .on_action(cx.listener(Viewer::table_insert_col_left))
            .on_action(cx.listener(Viewer::table_insert_col_right))
            .on_action(cx.listener(Viewer::table_delete_col))
            .on_action(cx.listener(Viewer::check_updates))
            .on_action(cx.listener(Viewer::find_next))
            .on_action(cx.listener(Viewer::find_prev))
            .on_action(cx.listener(Viewer::copy_all_text))
            .on_action(cx.listener(Viewer::copy_markdown))
            .on_action(cx.listener(Viewer::copy_math_ml))
            .on_action(cx.listener(Viewer::import_html))
            .on_action(cx.listener(Viewer::import_word))
            .on_action(cx.listener(Viewer::import_pdf))
            .on_action(cx.listener(Viewer::export_html))
            .on_action(cx.listener(Viewer::export_pdf))
            .on_action(cx.listener(Viewer::export_word))
            .on_action(cx.listener(Viewer::clear_selection))
            .on_action(cx.listener(Viewer::quit_app))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_1)))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_2)))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_3)))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_4)))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_5)))
            .on_action(cx.listener(Self::editor_only(Viewer::heading_6)))
            .on_action(cx.listener(Self::editor_only(Viewer::clear_heading)))
            .on_action(cx.listener(Self::editor_only(Viewer::unordered_list)))
            .on_action(cx.listener(Self::editor_only(Viewer::ordered_list)))
            .on_action(cx.listener(Self::editor_only(Viewer::task_list)))
            .on_action(cx.listener(Self::editor_only(Viewer::quote_block)))
            .on_action(cx.listener(Self::editor_only(Viewer::code_block)))
            .on_action(cx.listener(Self::editor_only(Viewer::insert_table_action)))
            .on_action(cx.listener(Self::editor_only(Viewer::insert_link_action)))
            .on_action(cx.listener(Self::editor_only(Viewer::insert_image_action)))
            .on_action(cx.listener(Viewer::open_settings))
            .on_action(cx.listener(Viewer::show_about))
            // 编辑模式的按键:方向键/Home/End/翻页/删除/回车/Tab(处理了就不再当成输入字符)
            .on_key_down(cx.listener(|viewer, event: &KeyDownEvent, window, cx| {
                if viewer.quit_prompt {
                    if matches!(event.keystroke.key.as_str(), "enter" | "return" | "kp-enter") {
                        viewer.save_and_quit(window, cx);
                    }
                    cx.stop_propagation();
                } else if viewer.about_open {
                    // 关于对话框盖在上面:按键(除 Esc,它走 ClearSelection 关对话框)不落到文档
                    cx.stop_propagation();
                } else if viewer.editor_focused(window, cx) && viewer.edit_mode && viewer.editor_key(event, window, cx) {
                    cx.stop_propagation();
                }
            }))
            // 输入法接口(文字输入 + IME),每帧登记
            .child(self.input_canvas(cx))
            .children(submenu_popup)
            .child(self.menu_dismiss_guard(cx))
            // 顶部菜单栏
            .child(self.render_menu_bar(cx))
            // 主体：侧边栏 + 文档区
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .when(self.show_sidebar, |el| {
                        let sw = self.sidebar_width.get();
                        el.child(
                            div()
                                .w(px(sw))
                                .min_w(px(200.))
                                .max_w(px(480.))
                                .h_full()
                                .flex()
                                .flex_col()
                                .bg(self.theme.chrome_bg)
                                .border_r_1()
                                .border_color(self.theme.chrome_border)
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .px(px(16.))
                                        .pt(px(12.))
                                        .pb(px(8.))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(self.theme.muted)
                                                .child(tr!("目录 · OUTLINE")),
                                        ),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_h_0()
                                        .child(self.toc_hscroll_bar(view_id))
                                        .when(toc_read(&self.toc).is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .px(px(10.))
                                                    .py(px(6.))
                                                    .text_size(px(12.5))
                                                    .text_color(self.theme.muted)
                                                    .child(tr!("（本文档没有标题）")),
                                            )
                                        })
                                        .child(scroll_x_only(
                                            // 目录也虚拟化：大文档 3000+ 条目只渲染可见部分；
                                            // 条目单行不换行,横向滚动查看超宽标题
                                            div()
                                                .id("toc-x")
                                                .size_full()
                                                .overflow_x_scroll()
                                                .track_scroll(&self.toc_scroll)
                                                .child(
                                                    list(self.toc_list_state.clone(), {
                                                        let toc = self.toc.clone();
                                                        let theme = self.theme.clone();
                                                        let active_cell =
                                                            self.active_block_ix.clone();
                                                        let doc_list = self.list_state.clone();
                                                        let toc_list = self.toc_list_state.clone();
                                                        move |item_ix, _window, _cx| {
                                                            render_toc_entry(
                                                                item_ix,
                                                                &toc,
                                                                &theme,
                                                                &active_cell,
                                                                &doc_list,
                                                                &toc_list,
                                                                view_id,
                                                            )
                                                            .into_any_element()
                                                        }
                                                    })
                                                    // Auto:列表填满父容器。默认的 Infer 会把列表高度
                                                    // 收缩到"已测量条目的总高",短列表的末尾几行画得出来却点不到
                                                    .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
                                                    .size_full()
                                                    // 宽度取"容器宽 / 最宽标题(留一段余量)"的较大者,才有横向滚动范围
                                                    .min_w_full()
                                                    .w(px(toc_list_w))
                                                    .px(px(8.))
                                                    .pb(px(16.)),
                                                )),
                                        )
                                        .child(self.render_scrollbar(
                                            &self.toc_height_table,
                                            &self.toc_list_state,
                                            self.toc_drag.clone(),
                                            "toc",
                                            entity.clone(),
                                            None,
                                            self.toc_list_state.viewport_bounds().size.height,
                                        )),
                                ),
                        )
                        // 分隔条:拖拽调整侧边栏宽度
                        .child(self.render_sidebar_resize(cx))
                    })
                                        .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                // 居中结构:外层交叉轴居中这个阅读列容器(文字 800 + 两侧内边距 32),
                                // 窗口再宽内容也居中、再窄文字也不贴窗口边。
                                // 不要给 list 条目包 flex/margin 做居中——测量宽度歧义导致文字重叠。
                                div()
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(COLUMN_W + 2.0 * COLUMN_PAD))
                                            .max_w(relative(1.))
                                            .h_full()
                                            .px(px(COLUMN_PAD))
                                            .pt(column_pt)
                                            .pb(column_pb)
                                            .flex()
                                            .flex_col()
                                            .child(
                                                // 裁切层:边界与列表完全重合,预绘内容不出视口
                                                // (列表自身不裁切,内边距区域会漏出上下方的预绘块)
                                                div()
                                                    .relative()
                                                    .flex_1()
                                                    .min_h_0()
                                                    .overflow_hidden()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        // 虚拟化列表：只构建可见块（±600px 预绘）的元素，
                                                        // 大文档的内存与渲染耗时不再随文档大小线性增长
                                                        list(self.list_state.clone(), {
                                                            let blocks = self.blocks.clone();
                                                            let theme = self.theme.clone();
                                                            let opts = opts.clone();
                                                            move |item_ix, _window, _cx| {
                                                                render_block_item(
                                                                    item_ix,
                                                                    &blocks,
                                                                    &theme,
                                                                    &opts,
                                                                )
                                                            }
                                                        })
                                                        .with_sizing_behavior(
                                                            gpui::ListSizingBehavior::Auto,
                                                        )
                                                        .size_full()
                                                        .cursor(gpui::CursorStyle::IBeam),
                                                    )
                                                    // 绘制末尾的滚动同步探针（零尺寸，不影响布局）
                                                    .child(self.scroll_spy_canvas(view_id, cx.entity().downgrade())),
                                            ),
                                    )
                                    // 编辑模式的鼠标监听铺在整个文档区上(阅读列连同它周围的留白,不占布局):
                                    // 点在行首左边的留白也要能落下光标
                                    .children(mouse_layer)
            .children(context_popup)
                                    // 滚动条挂在全宽层,贴窗口右缘;轨道铺满正文可视区(列表视口 + 阅读列的内边距)
                                    .child(self.render_scrollbar(
                                        &self.height_table,
                                        &self.list_state,
                                        self.doc_drag.clone(),
                                        "doc",
                                        entity.clone(),
                                        Some(self.active_sync()),
                                        viewport.height + column_pt + column_pb,
                                    )),
                            )
                            // 底部状态栏：来源文件名 + 统计信息
                            .child(
                                div()
                                    .h(px(30.))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .px(px(14.))
                                    .bg(self.theme.chrome_bg)
                                    .border_t_1()
                                    .border_color(self.theme.chrome_border)
                                    .child(
                                        // 有未保存的修改:文件名斜体并带星号
                                        div().text_size(px(12.)).child(status_label_el(
                                            &self.source_label,
                                            dirty,
                                            self.theme.muted,
                                            &self.theme,
                                        )),
                                    )
                                    // 编码与换行符：旧编码文档标它的编码名，其余都是 UTF-8；另存成 UTF-8 后跟着变
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .ml(px(10.))
                                            .child(status_label_el(
                                                &format!(
                                                    "{} · {}",
                                                    self.read_only_encoding.unwrap_or("UTF-8"),
                                                    if self.crlf { "CRLF" } else { "LF" }
                                                ),
                                                false,
                                                self.theme.muted,
                                                &self.theme,
                                            )),
                                    )
                                    // 公式设成"线性文本"时在此标记:没有这个标记,公式会看起来"没渲染"
                                    .children(self.config.math_linear().then(|| {
                                        div()
                                            .text_size(px(12.))
                                            .ml(px(10.))
                                            .child(status_label_el(
                                                &tr!("公式：线性文本（设置里可切回排版效果）"),
                                                false,
                                                self.theme.muted,
                                                &self.theme,
                                            ))
                                    }))
                                    .child(div().flex_1())
                                    .child(self.status_controls(cx)),
                            ),
                    ),
            )
            // 有文件拖过窗口:沿窗口内缘描一圈虚线框
            .children(self.drag_hover.get().then(|| {
                div().absolute().inset_0().border_2().border_dashed().border_color(self.theme.link)
            }))
            // 有未保存的修改却要退出:盖在整个窗口上的确认层
            .children(self.show_settings.then(|| self.settings_overlay(cx)))
            .children(self.zoom_overlay(cx))
            .children(self.quit_prompt.then(|| self.quit_prompt_overlay(cx)))
            .children(self.about_open.then(|| self.about_overlay(cx)))
    }
}

impl Viewer {
    /// 退出确认层:保存并退出 / 不保存 / 取消;上次保存失败时显示原因,按钮变成重试。
    fn quit_prompt_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = &self.theme;
        let (heading, detail, primary) = match &self.save_error {
            Some(err) => (tr!("保存失败，文件没有写入"), err.clone(), tr!("重试保存并退出")),
            None => (
                tr!("退出前保存修改？"),
                tr!("“{}”有未保存的修改。", self.source_label),
                tr!("保存并退出"),
            ),
        };
        let button = |id: &'static str,
                      label: &'static str,
                      primary: bool,
                      handler: fn(&mut Viewer, &gpui::ClickEvent, &mut Window, &mut Context<Self>)| {
            div()
                .id(id)
                .px(px(14.))
                .py(px(7.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(primary, |el| {
                    el.bg(t.sidebar_active_bg).text_color(t.sidebar_active_fg)
                })
                .when(!primary, |el| el.border_1().border_color(t.border).text_color(t.text))
                .hover(|style| style.bg(t.chrome_hover_bg).cursor_pointer())
                .on_click(cx.listener(handler))
                .child(label)
        };
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.35))
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(20.))
                    .w(px(400.))
                    .bg(t.menu_bg)
                    .border_1()
                    .border_color(t.border)
                    .rounded(px(10.))
                    .shadow_lg()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .child(heading),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.muted)
                            .child(detail),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .gap(px(8.))
                            .child(button("quit-save", primary, true, Viewer::quit_save))
                            .child(button("quit-discard", tr!("不保存"), false, Viewer::quit_discard))
                            .child(button("quit-cancel", tr!("取消"), false, Viewer::quit_cancel)),
                    ),
            )
            .into_any_element()
    }

    /// "关于"对话框:名称与版本、一句话介绍、运行环境、许可证、项目主页。
    /// Esc、点遮罩或"确定"关闭。
    fn about_overlay(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        // 标签列的宽度：中文两个字够用，英文的 Homepage、Runtime 更宽
        let label_w = px(if typemark::i18n::current() == typemark::i18n::Locale::En { 78. } else { 60. });
        let t = &self.theme;
        let (text, muted, border, accent) = (t.text, t.muted, t.border, t.link);
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .flex_row()
                .text_size(px(12.5))
                .child(div().w(label_w).flex_none().text_color(muted).child(label))
                .child(div().text_color(text).child(value))
        };
        let os = match std::env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        };
        div()
            .id("about-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.35))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|viewer, _event: &gpui::ClickEvent, _window, cx| viewer.close_about(cx)))
            .child(
                div()
                    .occlude()
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(24.))
                    .bg(t.menu_bg)
                    .text_color(text)
                    .font_family(t.body_font.clone())
                    .border_1()
                    .border_color(border)
                    .rounded(px(10.))
                    .shadow_lg()
                    // 图标 + 名称(排版 type + 标记 mark),右边是版本;名称下面是一句话介绍
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(14.))
                            .children(about_icon().map(|icon| {
                                div().flex_none().child(
                                    img(icon).object_fit(gpui::ObjectFit::Contain).w(px(56.)).h(px(56.)),
                                )
                            }))
                            .child(
                                // flex_1 + min_w_0:文字列按卡片剩下的宽度收缩,长句子才会折行,不会顶出卡片
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_baseline()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .text_size(px(24.))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(div().text_color(text).child("type"))
                                                    .child(div().text_color(accent).child("mark")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(muted)
                                                    .child(tr!(
                                                        "版本 {}",
                                                        format!("{}{}", env!("CARGO_PKG_VERSION"), typemark::build_variant())
                                                    )),
                                            ),
                                    )
                                    .child(div().text_size(px(13.)).child(tr!("用 GPU 渲染的 Markdown 编辑器与阅读器，带 Live\u{00A0}Preview 原地编辑。"))),
                            ),
                    )
                    .child(div().text_size(px(12.5)).text_color(muted).child(
                        tr!("默认就是排好版的纸：想改哪里，点进去直接改，其余内容保持渲染不动。单个可执行文件、原生窗口，不依赖浏览器内核。"),
                    ))
                    .child(div().h(px(1.)).bg(border))
                    .child(row(tr!("运行环境"), format!("{os} {} · GPUI + wgpu", std::env::consts::ARCH)))
                    .child(row(tr!("许可证"), "MIT".to_string()))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .text_size(px(12.5))
                            .child(div().w(label_w).flex_none().text_color(muted).child(tr!("主页")))
                            .child(
                                div().text_color(accent).child(
                                    UrlLink::new("about-home").href(settings::HOME_URL).child(settings::HOME_URL),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .justify_end()
                            .mt(px(4.))
                            .child(
                                div()
                                    .id("about-close")
                                    .px(px(14.))
                                    .py(px(7.))
                                    .rounded(px(6.))
                                    .text_size(px(13.))
                                    .cursor_pointer()
                                    .bg(t.sidebar_active_bg)
                                    .text_color(t.sidebar_active_fg)
                                    .hover(|style| style.bg(t.chrome_hover_bg).cursor_pointer())
                                    .on_click(cx.listener(|viewer, _event: &gpui::ClickEvent, _window, cx| viewer.close_about(cx)))
                                    .child(tr!("确定")),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Viewer {
    /// 侧边栏宽度拖拽分隔条：按下记录起点,水平拖动实时更新宽度(200–480px)。
    fn render_sidebar_resize(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let drag = self.sidebar_drag.clone();
        let width_cell = self.sidebar_width.clone();
        let entity = cx.entity();
        div()
            .id("sidebar-resize")
            .w(px(6.))
            .h_full()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .hover(|style| style.bg(self.theme.chrome_hover_bg))
            .child(
                canvas(
                    move |_, _, _| (),
                    move |bounds, (), window, _cx| {
                        window.on_mouse_event({
                            let drag = drag.clone();
                            let width_cell = width_cell.clone();
                            move |event: &gpui::MouseDownEvent, phase: gpui::DispatchPhase, _, _| {
                                if phase != gpui::DispatchPhase::Bubble {
                                    return;
                                }
                                // 按下点在分隔条上才启动拖拽
                                if !bounds.contains(&event.position) {
                                    return;
                                }
                                *drag.borrow_mut() = Some((event.position.x, width_cell.get()));
                            }
                        });
                        window.on_mouse_event({
                            let drag = drag.clone();
                            move |_: &gpui::MouseUpEvent, phase: gpui::DispatchPhase, _, _| {
                                if phase != gpui::DispatchPhase::Bubble {
                                    return;
                                }
                                *drag.borrow_mut() = None;
                            }
                        });
                        window.on_mouse_event({
                            let drag = drag.clone();
                            let width_cell = width_cell.clone();
                            let entity = entity.clone();
                            move |event: &gpui::MouseMoveEvent, phase: gpui::DispatchPhase, _, cx: &mut gpui::App| {
                                if phase != gpui::DispatchPhase::Bubble || !event.dragging() {
                                    return;
                                }
                                let Some((press_x, start_w)) = *drag.borrow() else {
                                    return;
                                };
                                // 拖拽量直接映射到宽度变化(分隔条在侧边栏右缘)
                                let new_w: f32 =
                                    f32::from(start_w) + f32::from(event.position.x - press_x);
                                width_cell.set(new_w.clamp(200., 480.));
                                cx.notify(entity.entity_id());
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

    /// 目录底部的横向滑块(标题超宽时才出现);画在滚动容器外才不会跟着内容平移。
    /// 目录底部的横向滚动条(标题超宽时才出现);挂在滚动容器外才不会跟着内容平移。
    /// 右侧留出竖向滚动条的位置。
    fn toc_hscroll_bar(&self, view_id: gpui::EntityId) -> gpui::AnyElement {
        let scroll = HScrollState { handle: self.toc_scroll.clone(), drag: self.toc_hdrag.clone() };
        hscroll_bar(scroll, 6.0, (8.0, 18.0, 5.0), &self.theme, view_id)
    }

    /// 菜单打开时,落在菜单栏和弹窗之外的按下只关菜单,不传给下面的内容。
    fn menu_dismiss_guard(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let bounds = self.menu_bounds.clone();
        let submenu_bounds = self.submenu_bounds.clone();
        let entity = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(
                    move |event: &gpui::MouseDownEvent, phase, _, cx: &mut App| {
                        if phase != gpui::DispatchPhase::Capture {
                            return;
                        }
                        let Some(popup) = bounds.get() else { return };
                        let in_submenu = submenu_bounds.get().is_some_and(|submenu| submenu.contains(&event.position));
                        if event.position.y < px(MENU_BAR_H) || popup.contains(&event.position) || in_submenu {
                            return;
                        }
                        let closed = entity.update(cx, |viewer, cx| {
                            let closed = viewer.open_menu.take().is_some();
                            if closed {
                                cx.notify();
                            }
                            closed
                        });
                        // 右键不吞事件:气泡阶段会在新位置重新弹出右键菜单
                        if closed && event.button != MouseButton::Right {
                            cx.stop_propagation();
                        }
                    },
                );
            },
        )
        .into_any_element()
    }

    fn render_menu_bar(&mut self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .h(px(MENU_BAR_H))
            .flex()
            .flex_row()
            .items_center()
            .px(px(8.))
            .bg(self.theme.chrome_bg)
            .border_b_1()
            .border_color(self.theme.chrome_border)
            .child(self.menu_button(tr!("文件"), MenuKind::File, cx))
            .child(self.menu_button(tr!("编辑"), MenuKind::Edit, cx))
            .child(self.menu_button(tr!("视图"), MenuKind::View, cx))
            // 查找栏开在菜单栏右侧的空位上,不盖正文;搜索历史从它往下弹
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .pr(px(8.))
                    .children(self.find_bar(cx))
                    .when(self.open_menu == Some(MenuKind::SearchHistory), |holder| {
                        holder.child(
                            deferred(anchored().anchor(Anchor::BottomLeft).child(self.menu_popup(MenuKind::SearchHistory, cx)))
                                .with_priority(1),
                        )
                    }),
            )
            .child(self.mode_switch(cx))
    }

    /// 菜单栏右上角的模式切换:一个图标表示当前状态(预览=眼睛,编辑=铅笔),点击切到
    /// 另一个模式。Ctrl+E 与视图菜单是同一个动作。
    fn mode_switch(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = &self.theme;
        let (hover_bg, fg, border) = (t.chrome_hover_bg, t.chrome_fg, t.border);
        let (icon, tip_text) = if self.edit_mode {
            (ICON_PENCIL, tr!("编辑模式（点击切换到预览）"))
        } else {
            (ICON_EYE, tr!("预览模式（点击切换到编辑）"))
        };
        let theme = t.clone();
        div()
            .id("mode-toggle")
            .p(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .cursor_pointer()
            .hover(move |style| style.bg(hover_bg))
            .on_click(cx.listener(|viewer, _event, _window, cx| viewer.set_edit_mode(!viewer.edit_mode, cx)))
            .tooltip(tip(tip_text, theme))
            .child(gpui::svg().data(icon).size(px(14.)).text_color(fg))
            .into_any_element()
    }

    /// 文件菜单的"关于"打开关于对话框(动作派发也走这条,测试和调试钩子用它)。
    fn show_about(&mut self, _action: &ShowAbout, _window: &mut Window, cx: &mut Context<Self>) {
        self.open_about(cx);
    }

    fn open_about(&mut self, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.menu_bounds.set(None);
        self.about_open = true;
        cx.notify();
    }

    fn close_about(&mut self, cx: &mut Context<Self>) {
        self.about_open = false;
        cx.notify();
    }

    /// 提示文字后面带上某条快捷键当前的按键,例如"放大（Ctrl+=）";这条绑定解除了就只有文字。
    fn with_key(&self, label: &str, id: &str) -> String {
        let keys = keybind::text(id, &self.config.keybindings);
        if keys.is_empty() {
            label.to_string()
        } else {
            tr!("{}（{}）", label, keys)
        }
    }

    /// 底部状态栏右侧:模式与统计文字,以及主题切换(日/月图标)与缩放控制(−/百分比/+)
    /// ——原先显示在顶栏右侧的那两项搬到了这里;百分比点击复位,与 Ctrl+0 同一个动作。
    fn status_controls(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = &self.theme;
        let (muted, hover) = (t.muted, t.chrome_hover_bg);
        let zoom_percent = (self.theme.font_scale * 100.0).round() as i64;
        let theme_icon = if self.theme.name == ThemeName::Light { ICON_SUN } else { ICON_MOON };
        let zoom_button = |id: &'static str,
                           icon: &'static [u8],
                           tip_text: String,
                           delta: f32,
                           cx: &mut Context<Self>| {
            let theme = t.clone();
            div()
                .id(id)
                .p(px(3.))
                .rounded(px(5.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |viewer, _event, _window, cx| viewer.zoom(delta, cx)))
                .tooltip(tip(tip_text.clone(), theme))
                .child(gpui::svg().data(icon).size(px(13.)).text_color(muted))
                .into_any_element()
        };
        let reset_theme = t.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(format!(
                        "{} · {}",
                        if self.edit_mode { tr!("编辑模式") } else { tr!("预览模式") },
                        self.stats
                    )),
            )
            .child(
                div()
                    .id("status-theme")
                    .px(px(5.))
                    .py(px(3.))
                    .rounded(px(5.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|viewer, _event, _window, cx| {
                        viewer.set_theme(viewer.theme.name.toggled(), cx)
                    }))
                    .tooltip(tip(self.with_key(tr!("切换明暗主题"), "toggle_theme"), t.clone()))
                    .child(gpui::svg().data(theme_icon).size(px(13.)).text_color(muted))
                    .child(div().text_size(px(12.)).text_color(muted).child(self.theme.name.label())),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(1.))
                        .child(zoom_button("status-zoom-out", ICON_MINUS, self.with_key(tr!("缩小"), "zoom_out"), -0.1, cx))
                    .child(
                        div()
                            .id("status-zoom-reset")
                            .px(px(4.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|viewer, _event, window, cx| {
                                viewer.zoom_reset(&ZoomReset, window, cx)
                            }))
                            .tooltip(tip(self.with_key(tr!("恢复 100%"), "zoom_reset"), reset_theme))
                            .child(div().text_size(px(12.)).text_color(muted).child(format!("{zoom_percent}%"))),
                    )
                    .child(zoom_button("status-zoom-in", ICON_PLUS, self.with_key(tr!("放大"), "zoom_in"), 0.1, cx)),
            )
    }

    fn menu_button(
        &mut self,
        label: &'static str,
        menu: MenuKind,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let is_open = self.open_menu == Some(menu);
        // 已有菜单打开时，悬停到另一个按钮上自动切换（经典菜单栏行为）
        let switch_on_hover = self.open_menu.is_some();

        div()
            .relative()
            .child(
                div()
                    .id(("menu-btn", menu as usize))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .text_size(px(13.5))
                    .child(label)
                    .text_color(if is_open {
                        self.theme.sidebar_active_fg
                    } else {
                        self.theme.chrome_fg
                    })
                    .when(is_open, |el| el.bg(self.theme.sidebar_active_bg))
                    .hover(|style| style.bg(self.theme.chrome_hover_bg).cursor_pointer())
                    .cursor_pointer()
                    .on_click(cx.listener(move |viewer, _event, _window, cx| {
                        viewer.open_menu =
                            if viewer.open_menu == Some(menu) { None } else { Some(menu) };
                        cx.notify();
                    }))
                    .on_hover(cx.listener(move |viewer, hovered: &bool, _window, cx| {
                        if *hovered && switch_on_hover && viewer.open_menu != Some(menu) {
                            viewer.open_menu = Some(menu);
                            cx.notify();
                        }
                    })),
            )
            .when(is_open, |el| {
                // deferred：下拉延迟到整棵树绘制完再画，避免被后绘制的侧边栏盖住
                el.child(
                    deferred(anchored().anchor(Anchor::BottomLeft).child(self.menu_popup(menu, cx)))
                        .with_priority(1),
                )
            })
    }

    fn menu_popup(&mut self, menu: MenuKind, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let bounds_cell = self.menu_bounds.clone();
        div()
            .id("menu-popup")
            // 挡住下面的内容:否则点菜单项时,弹窗正下方的目录行/链接也会同时被点中
            .occlude()
            // 宽度跟着最长的一项走（英文比中文长），240 是下限
            .min_w(px(240.))
            .max_h(px(560.))
            .overflow_y_scroll()
            .relative()
            .flex()
            .flex_col()
            .py(px(4.))
            .bg(self.theme.menu_bg)
            .border_1()
            .border_color(self.theme.border)
            .rounded(px(8.))
            .shadow_lg()
            .overflow_hidden()
            // 记录弹窗位置(占位画布,不参与布局)
            .child(
                canvas(
                    move |bounds, _window, _cx| bounds_cell.set(Some(bounds)),
                    |_, (), _, _| (),
                )
                .absolute()
                .inset_0(),
            )
            .children(self.menu_items(menu, cx))
    }

    fn menu_items(&mut self, menu: MenuKind, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let is_dark = self.theme.name == ThemeName::Dark;
        let sidebar_visible = self.show_sidebar;
        let sep_bg = self.theme.border;
        let mut sep_ix = 0usize;
        let mut sep = move || {
            sep_ix += 1;
            div()
                .id(("menu-sep", sep_ix))
                .h(px(1.))
                .mx(px(8.))
                .my(px(4.))
                .bg(sep_bg)
                .into_any_element()
        };

        match menu {
            MenuKind::File => vec![
                self.menu_item_action(1, tr!("打开..."), &["open_file"], Viewer::open_file_dialog, Box::new(OpenFile), cx),
                sep(),
                self.menu_submenu(MENU_IMPORT, tr!("导入..."), cx),
                self.menu_submenu(MENU_EXPORT, tr!("导出..."), cx),
                sep(),
                self.menu_item_action(2, tr!("另存为..."), &["save_as"], Viewer::save_file_as, Box::new(SaveFileAs), cx),
                self.menu_item_action(3, tr!("重新载入示例"), &["reload_sample"], Viewer::reload_sample, Box::new(ReloadSample), cx),
                sep(),
                self.menu_item_action(5, tr!("设置..."), &["settings"], Viewer::open_settings, Box::new(Settings), cx),
                sep(),
                self.menu_item_action(4, tr!("退出"), &["quit"], Viewer::quit_app, Box::new(Quit), cx),
                sep(),
                self.menu_item_action(MENU_UPDATES, tr!("检查更新"), &["check_updates"], Viewer::check_updates, Box::new(CheckUpdates), cx),
                self.menu_item_action(MENU_ABOUT, tr!("关于 typemark"), &[], Viewer::show_about, Box::new(ShowAbout), cx),
            ],
            MenuKind::View => vec![
                self.menu_item_action(
                    0,
                    if self.edit_mode { tr!("切换到预览模式（只读）") } else { tr!("切换到编辑模式") },
                    &["toggle_editing"],
                    Viewer::toggle_editing,
                    Box::new(ToggleEditing),
                    cx,
                ),
                sep(),
                self.menu_item_action(1, tr!("放大"), &["zoom_in", "zoom_in_plus"], Viewer::zoom_in, Box::new(ZoomIn), cx),
                self.menu_item_action(2, tr!("缩小"), &["zoom_out"], Viewer::zoom_out, Box::new(ZoomOut), cx),
                self.menu_item_action(3, tr!("重置缩放"), &["zoom_reset"], Viewer::zoom_reset, Box::new(ZoomReset), cx),
                sep(),
                self.menu_item_action(
                    4,
                    if is_dark { tr!("切换到浅色主题") } else { tr!("切换到深色主题") },
                    &["toggle_theme"],
                    Viewer::toggle_theme,
                    Box::new(ToggleTheme),
                    cx,
                ),
                self.menu_item_action(
                    5,
                    if sidebar_visible { tr!("隐藏目录侧边栏") } else { tr!("显示目录侧边栏") },
                    &["toggle_sidebar"],
                    Viewer::toggle_sidebar,
                    Box::new(ToggleSidebar),
                    cx,
                ),
            ],
            MenuKind::Edit => vec![
                self.menu_item_action(2, tr!("保存"), &["save_file"], Viewer::save_file, Box::new(SaveFile), cx),
                sep(),
                self.menu_item_action(3, tr!("撤销"), &["undo"], Viewer::undo, Box::new(Undo), cx),
                self.menu_item_action(4, tr!("重做"), &["redo", "redo_y"], Viewer::redo, Box::new(Redo), cx),
                sep(),
                self.menu_item_action(5, tr!("剪切"), &["cut"], Viewer::cut, Box::new(Cut), cx),
                self.menu_item_action(6, tr!("复制所选"), &["copy_selection"], Viewer::copy_selection, Box::new(CopySelection), cx),
                self.menu_item_action(7, tr!("粘贴"), &["paste"], Viewer::paste, Box::new(Paste), cx),
                self.menu_item_action(9, tr!("全选"), &["select_all"], Viewer::select_all, Box::new(SelectAll), cx),
                sep(),
                self.menu_item_action(32, tr!("查找..."), &["find"], Viewer::open_find, Box::new(Find), cx),
                self.menu_item_action(35, tr!("替换..."), &["find_replace"], Viewer::open_find_replace, Box::new(FindReplace), cx),
                self.menu_item_action(33, tr!("查找下一处"), &["find_next"], Viewer::find_next, Box::new(FindNext), cx),
                self.menu_item_action(34, tr!("查找上一处"), &["find_prev"], Viewer::find_prev, Box::new(FindPrev), cx),
                sep(),
                self.menu_item_action(10, tr!("复制全文（纯文本）"), &["copy_all_text"], Viewer::copy_all_text, Box::new(CopyAllText), cx),
                self.menu_item_action(11, tr!("复制 Markdown 源码"), &["copy_markdown"], Viewer::copy_markdown, Box::new(CopyMarkdown), cx),
                sep(),
                self.menu_item_action(8, tr!("取消选择"), &["clear_selection"], Viewer::clear_selection, Box::new(ClearSelection), cx),
                sep(),
                self.menu_item_action(20, tr!("标题 1"), &["heading_1"], Viewer::heading_1, Box::new(Heading1), cx),
                self.menu_item_action(21, tr!("标题 2"), &["heading_2"], Viewer::heading_2, Box::new(Heading2), cx),
                self.menu_item_action(22, tr!("标题 3"), &["heading_3"], Viewer::heading_3, Box::new(Heading3), cx),
                self.menu_item_action(23, tr!("正文"), &["clear_heading"], Viewer::clear_heading, Box::new(ClearHeading), cx),
                self.menu_item_action(24, tr!("无序列表"), &["unordered_list"], Viewer::unordered_list, Box::new(UnorderedList), cx),
                self.menu_item_action(25, tr!("有序列表"), &["ordered_list"], Viewer::ordered_list, Box::new(OrderedList), cx),
                self.menu_item_action(26, tr!("任务列表"), &["task_list"], Viewer::task_list, Box::new(TaskList), cx),
                self.menu_item_action(27, tr!("引用"), &["quote_block"], Viewer::quote_block, Box::new(QuoteBlock), cx),
                self.menu_item_action(28, tr!("代码块"), &["code_block"], Viewer::code_block, Box::new(CodeBlock), cx),
                self.menu_item_action(29, tr!("表格"), &["table"], Viewer::insert_table_action, Box::new(Table), cx),
                sep(),
                self.menu_item_action(63, tr!("在上面插入行"), &["table_row_above"], Viewer::table_insert_row_above, Box::new(TableInsertRowAbove), cx),
                self.menu_item_action(64, tr!("在下面插入行"), &["table_row_below"], Viewer::table_insert_row_below, Box::new(TableInsertRowBelow), cx),
                self.menu_item_action(65, tr!("删除此行"), &["table_row_delete"], Viewer::table_delete_row, Box::new(TableDeleteRow), cx),
                self.menu_item_action(66, tr!("在左侧插入列"), &["table_col_left"], Viewer::table_insert_col_left, Box::new(TableInsertColLeft), cx),
                self.menu_item_action(67, tr!("在右侧插入列"), &["table_col_right"], Viewer::table_insert_col_right, Box::new(TableInsertColRight), cx),
                self.menu_item_action(68, tr!("删除此列"), &["table_col_delete"], Viewer::table_delete_col, Box::new(TableDeleteCol), cx),
                sep(),
                self.menu_item_action(30, tr!("链接"), &["link"], Viewer::insert_link_action, Box::new(Link), cx),
                self.menu_item_action(31, tr!("图片"), &["image"], Viewer::insert_image_action, Box::new(Image), cx),
            ],
            MenuKind::SearchHistory => {
                // 查找栏历史按钮弹出的搜索历史:点一条就把查找词填回去(输入框的 Change 订阅会重跑查找)
                let (fg, muted, hover) = (self.theme.chrome_fg, self.theme.muted, self.theme.menu_item_hover_bg);
                let entries = self.search_history.clone();
                if entries.is_empty() {
                    vec![div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(13.))
                        .text_color(muted)
                        .child(tr!("还没有搜索历史"))
                        .into_any_element()]
                } else {
                    entries
                        .into_iter()
                        .enumerate()
                        .map(|(ix, query)| {
                            let picked = query.clone();
                            div()
                                .id(("find-history-item", ix))
                                .flex()
                                .items_center()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(px(13.))
                                .text_color(fg)
                                .hover(move |style| style.bg(hover).cursor_pointer())
                                .cursor_pointer()
                                .on_click(cx.listener(move |viewer, _event, window, cx| {
                                    viewer.open_menu = None;
                                    if let Some(find) = &viewer.find {
                                        let input = find.input.clone();
                                        input.update(cx, |input, cx| input.set_value(picked.clone(), window, cx));
                                    }
                                    viewer.find_reveal = find::REVEAL_STEPS;
                                    cx.notify();
                                }))
                                .child(div().flex_1().whitespace_nowrap().truncate().child(query))
                                .into_any_element()
                        })
                        .collect()
                }
            }
            MenuKind::Context => {
                let mut items = if self.edit_mode {
                    vec![
                        self.menu_item_action(40, tr!("标题 1"), &["heading_1"], Viewer::heading_1, Box::new(Heading1), cx),
                        self.menu_item_action(41, tr!("标题 2"), &["heading_2"], Viewer::heading_2, Box::new(Heading2), cx),
                        self.menu_item_action(42, tr!("标题 3"), &["heading_3"], Viewer::heading_3, Box::new(Heading3), cx),
                        self.menu_item_action(43, tr!("正文"), &["clear_heading"], Viewer::clear_heading, Box::new(ClearHeading), cx),
                        sep(),
                        self.menu_item_action(44, tr!("无序列表"), &["unordered_list"], Viewer::unordered_list, Box::new(UnorderedList), cx),
                        self.menu_item_action(45, tr!("有序列表"), &["ordered_list"], Viewer::ordered_list, Box::new(OrderedList), cx),
                        self.menu_item_action(46, tr!("任务列表"), &["task_list"], Viewer::task_list, Box::new(TaskList), cx),
                        self.menu_item_action(47, tr!("引用"), &["quote_block"], Viewer::quote_block, Box::new(QuoteBlock), cx),
                        sep(),
                        self.menu_item_action(48, tr!("代码块"), &["code_block"], Viewer::code_block, Box::new(CodeBlock), cx),
                        self.menu_item_action(49, tr!("表格"), &["table"], Viewer::insert_table_action, Box::new(Table), cx),
                        self.menu_item_action(50, tr!("链接"), &["link"], Viewer::insert_link_action, Box::new(Link), cx),
                        self.menu_item_action(51, tr!("图片"), &["image"], Viewer::insert_image_action, Box::new(Image), cx),
                    ]
                } else {
                    vec![
                        self.menu_item_action(52, tr!("复制所选"), &["copy_selection"], Viewer::copy_selection, Box::new(CopySelection), cx),
                        self.menu_item_action(53, tr!("复制全文（纯文本）"), &["copy_all_text"], Viewer::copy_all_text, Box::new(CopyAllText), cx),
                        self.menu_item_action(54, tr!("复制 Markdown 源码"), &["copy_markdown"], Viewer::copy_markdown, Box::new(CopyMarkdown), cx),
                    ]
                };
                // 点在公式上：多一项复制这条公式的 LaTeX
                if self.context_latex.is_some() {
                    items.push(sep());
                    items.push(self.menu_item_action(55, tr!("复制 LaTeX"), &["copy_latex"], Viewer::copy_latex, Box::new(CopyLatex), cx));
                    items.push(self.menu_item_action(56, tr!("复制为 Word 公式"), &["copy_math_ml"], Viewer::copy_math_ml, Box::new(CopyMathMl), cx));
                }
                // 点在表格单元格里：多一组行列命令
                if self.table_command_cell().is_some() {
                    items.push(sep());
                    items.push(self.menu_item_action(57, tr!("在上面插入行"), &[], Viewer::table_insert_row_above, Box::new(TableInsertRowAbove), cx));
                    items.push(self.menu_item_action(58, tr!("在下面插入行"), &[], Viewer::table_insert_row_below, Box::new(TableInsertRowBelow), cx));
                    items.push(self.menu_item_action(59, tr!("删除此行"), &[], Viewer::table_delete_row, Box::new(TableDeleteRow), cx));
                    items.push(self.menu_item_action(60, tr!("在左侧插入列"), &[], Viewer::table_insert_col_left, Box::new(TableInsertColLeft), cx));
                    items.push(self.menu_item_action(61, tr!("在右侧插入列"), &[], Viewer::table_insert_col_right, Box::new(TableInsertColRight), cx));
                    items.push(self.menu_item_action(62, tr!("删除此列"), &[], Viewer::table_delete_col, Box::new(TableDeleteCol), cx));
                }
                items
            }
        }
    }

    /// 文件菜单里二级菜单的内容。
    fn submenu_items(&mut self, parent: usize, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        match parent {
            MENU_IMPORT => vec![
                self.menu_item_row(61, "HTML...", &["import_html"], Viewer::import_html, Box::new(ImportHtml), cx).into_any_element(),
                self.menu_item_row(62, "Word...", &["import_word"], Viewer::import_word, Box::new(ImportWord), cx).into_any_element(),
                self.menu_item_row(63, "PDF...", &["import_pdf"], Viewer::import_pdf, Box::new(ImportPdf), cx).into_any_element(),
            ],
            _ => vec![
                self.menu_item_row(64, "HTML...", &["export_html"], Viewer::export_html, Box::new(ExportHtml), cx).into_any_element(),
                self.menu_item_row(65, "PDF...", &["export_pdf"], Viewer::export_pdf, Box::new(ExportPdf), cx).into_any_element(),
                self.menu_item_row(66, "Word...", &["export_word"], Viewer::export_word, Box::new(ExportWord), cx).into_any_element(),
            ],
        }
    }

    /// 带二级菜单的菜单项:悬停或点击时在右边展开子菜单,自己不触发动作。
    fn menu_submenu(&mut self, id_ix: usize, label: &'static str, cx: &mut Context<Self>) -> gpui::AnyElement {
        let is_open = self.submenu_open == Some(id_ix);
        let (fg, muted, hover_bg) = (self.theme.chrome_fg, self.theme.muted, self.theme.menu_item_hover_bg);
        let anchors = self.submenu_anchors.clone();
        div()
            .id(("menu-item", id_ix))
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.))
            .py(px(6.))
            .text_size(px(13.))
            .text_color(fg)
            .when(is_open, |el| el.bg(hover_bg))
            .hover(move |style| style.bg(hover_bg).cursor_pointer())
            .cursor_pointer()
            .on_hover(cx.listener(move |viewer, hovered: &bool, _window, cx| {
                if *hovered && viewer.submenu_open != Some(id_ix) {
                    viewer.submenu_open = Some(id_ix);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |viewer, _event: &gpui::ClickEvent, _window, cx| {
                viewer.submenu_open = if viewer.submenu_open == Some(id_ix) { None } else { Some(id_ix) };
                cx.notify();
            }))
            // 记下这一项的位置:二级菜单贴着它的右缘展开
            .child(
                canvas(
                    move |bounds, _, _| {
                        anchors.borrow_mut().insert(id_ix, bounds);
                    },
                    |_, (), _, _| (),
                )
                .absolute()
                .inset_0(),
            )
            .child(div().flex_1().whitespace_nowrap().child(label))
            .child(div().ml(px(24.)).text_size(px(11.)).text_color(muted).child("▸"))
            .into_any_element()
    }

    /// 展开着的二级菜单:贴着父项右缘、第一项和父项对齐;右边放不下就翻到左边。
    /// 父项的位置是上一帧记下的,所以悬停后的下一帧才画出来。
    fn submenu_popup(&mut self, parent: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(entry) = self.submenu_anchors.borrow().get(&parent).copied() else {
            return div().into_any_element();
        };
        let bounds_cell = self.submenu_bounds.clone();
        let width = px(200.);
        let fits_right = entry.right() + px(4.) + width <= self.window_size.width;
        let origin = point(
            if fits_right { entry.right() + px(4.) } else { entry.left() - px(4.) - width },
            // 弹层有 4px 上内边距,抵掉后第一项和父项对齐
            entry.top() - px(4.),
        );
        deferred(
            anchored()
                .anchor(Anchor::TopLeft)
                .position(origin)
                .child(
                    div()
                        .id(("submenu-popup", parent))
                        .occlude()
                        .w(width)
                        .flex()
                        .flex_col()
                        .py(px(4.))
                        .bg(self.theme.menu_bg)
                        .border_1()
                        .border_color(self.theme.border)
                        .rounded(px(8.))
                        .shadow_lg()
                        .child(
                            canvas(
                                move |bounds, _, _| bounds_cell.set(Some(bounds)),
                                |_, (), _, _| (),
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .children(self.submenu_items(parent, cx)),
                ),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// 菜单项：点击后关闭菜单并**直接调用** Viewer 的动作处理方法。
    /// 不能在这里 dispatch_action：菜单项的 on_click 本身在 listener（实体更新）里，
    /// 同步派发会让根节点的 on_action 再次 update 同一实体，触发嵌套更新 panic；
    /// 快捷键路径（on_action）调用的是同一个方法，逻辑仍只有一份。
    #[allow(clippy::too_many_arguments)]
    fn menu_item_action<A: gpui::Action>(
        &mut self,
        id_ix: usize,
        label: impl Into<SharedString>,
        keys: &'static [&'static str],
        handler: fn(&mut Viewer, &A, &mut Window, &mut Context<Self>),
        action: Box<A>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        // 悬停到别的项上,已经展开的二级菜单收起
        self.menu_item_row(id_ix, label, keys, handler, action, cx)
            .on_hover(cx.listener(|viewer, hovered: &bool, _window, cx| {
                if *hovered && viewer.submenu_open.take().is_some() {
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// 一行菜单项。二级菜单里的项用它:不挂"悬停就收起二级菜单",不然鼠标一进二级菜单就把它自己收起了。
    fn menu_item_row<A: gpui::Action>(
        &mut self,
        id_ix: usize,
        label: impl Into<SharedString>,
        // 这一项对应的快捷键绑定(一个动作可以有多个按键,显示第一条还绑着的);空切片表示不显示
        keys: &'static [&'static str],
        handler: fn(&mut Viewer, &A, &mut Window, &mut Context<Self>),
        action: Box<A>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label: SharedString = label.into();
        let shortcut = keybind::first_text(keys, &self.config.keybindings);
        let (fg, muted, mono, hover_bg) = (
            self.theme.chrome_fg,
            self.theme.muted,
            self.theme.mono_font.clone(),
            self.theme.menu_item_hover_bg,
        );
        div()
            .id(("menu-item", id_ix))
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.))
            .py(px(6.))
            .text_size(px(13.))
            .text_color(fg)
            .hover(move |style| style.bg(hover_bg).cursor_pointer())
            .cursor_pointer()
            .on_click(cx.listener(move |viewer, _event, window, cx| {
                viewer.open_menu = None;
                cx.notify();
                handler(viewer, action.as_ref(), window, cx);
            }))
            .child(div().flex_1().whitespace_nowrap().child(label))
            .when(!shortcut.is_empty(), |el| {
                el.child(
                    div()
                        .ml(px(24.))
                        .text_size(px(11.))
                        .text_color(muted)
                        .font_family(mono)
                        .child(shortcut),
                )
            })
    }

    /// 自绘滚动条:全部基于静态高度表(恒定坐标系)。
    /// 滑块高度 = 视口²/静态总高(恒定);位置 = 静态坐标当前值;点击/拖拽 =
    /// 百分比 → 静态坐标 → 二分定位条目 → scroll_to。无运行时反馈,不漂移。
    ///
    /// `frame_height` 是滚动条铺满的那块可视区的高度:列表视口,加上视口外仍属于可视区的
    /// 上下内边距。只按列表视口算轨道的话,滑块拉到底会停在内边距上沿,离可视区底边差一截。
    #[allow(clippy::too_many_arguments)]
    fn render_scrollbar(
        &self,
        table: &std::sync::Arc<HeightTable>,
        state: &gpui::ListState,
        drag: DragState,
        id_suffix: &'static str,
        entity: gpui::Entity<Viewer>,
        sync: Option<std::sync::Arc<dyn Fn(usize)>>,
        frame_height: gpui::Pixels,
    ) -> gpui::AnyElement {
        let viewport = state.viewport_bounds();
        let view_height = viewport.size.height;
        let max_scroll = (table.total - f32::from(view_height)).max(0.0);
        if view_height <= px(0.) || max_scroll <= 1.0 {
            return div().into_any_element();
        }

        // 滑块位置:拖拽中用拖拽的当前百分比(严格跟手);
        // 非拖拽时由真实滚动位置映射到静态坐标
        let dragging_pct = drag.borrow().map(|drag| drag.pct);
        let current = match dragging_pct {
            Some(pct) => max_scroll * pct,
            None => {
                let logical = state.logical_scroll_top();
                let current_static =
                    table.item_top(logical.item_ix) + f32::from(logical.offset_in_item);
                current_static.clamp(0.0, max_scroll)
            }
        };

        let frame_height = frame_height.max(view_height);
        let thumb_height = px(table.thumb_height(f32::from(view_height)));
        let percentage = (current / max_scroll).clamp(0., 1.);
        let (top, travel) = scrollbar_geometry(frame_height, thumb_height, percentage);

        let entity = entity.clone();
        let list_state = state.clone();
        // 轨道原点由滑块的实际位置反推:滚动条容器与列表视口的原点不一定重合
        let thumb_offset = top;
        let (thumb, thumb_hover) = (self.theme.scrollbar_thumb, self.theme.scrollbar_thumb_hover);
        let table_owned = table.clone();

        div()
            .id(SharedString::from(format!("scrollbar-thumb-{id_suffix}")))
            // occlude:轨道点击优先于下层文档文本(否则文本元素的鼠标处理会吃掉事件,
            // 导致"滚动条时灵时不灵")
            .occlude()
            .absolute()
            .top(top)
            .right_1()
            .w(px(8.))
            .h(thumb_height)
            .rounded(px(4.))
            .bg(thumb)
            .hover(move |style| style.bg(thumb_hover).cursor_pointer())
            .cursor_pointer()
            .child(
                canvas(
                    move |_, _, _| (),
                    move |thumb_bounds, (), window, _cx| {
                        let container_top = thumb_bounds.origin.y - thumb_offset;
                        // 按下:滑块内原地抓取;轨道空白 → 跳转到该比例(滑块居中)并转拖拽
                        window.on_mouse_event({
                            let drag = drag.clone();
                            let list_state = list_state.clone();
                            let table = table_owned.clone();
                            let entity = entity.clone();
                            let sync = sync.clone();
                            move |event: &gpui::MouseDownEvent, phase: gpui::DispatchPhase, _, cx: &mut gpui::App| {
                                if phase != gpui::DispatchPhase::Bubble {
                                    return;
                                }
                                let strip = thumb_bounds.origin.x - px(4.)
                                    ..thumb_bounds.right() + px(4.);
                                let in_track_y = event.position.y >= container_top
                                    && event.position.y <= container_top + frame_height;
                                if !strip.contains(&event.position.x) || !in_track_y {
                                    return;
                                }
                                let jump_to = |pct: f32| {
                                    let target_px = max_scroll * pct.clamp(0., 1.);
                                    let (ix, off) = table.locate(target_px);
                                    list_state.scroll_to(gpui::ListOffset {
                                        item_ix: ix,
                                        offset_in_item: px(off),
                                    });
                                    // 滚动条发起的跳转直接同步目录高亮,和正文同一帧生效
                                    if let Some(sync) = &sync {
                                        sync(ix);
                                    }
                                };
                                if thumb_bounds.contains(&event.position) {
                                    // 抓取滑块:锚定"按下鼠标 y + 当时百分比"
                                    let pct = current / max_scroll;
                                    *drag.borrow_mut() = Some(ScrollDrag {
                                        press_y: event.position.y,
                                        press_pct: pct,
                                        pct,
                                        applied: None,
                                    });
                                } else {
                                    // 点轨道空白:滑块中心对齐点击处,随后可继续拖拽
                                    let percentage = ((event.position.y
                                        - container_top
                                        - px(4.)
                                        - thumb_height / 2.)
                                        / travel)
                                        .clamp(0., 1.);
                                    jump_to(percentage);
                                    *drag.borrow_mut() = Some(ScrollDrag {
                                        press_y: event.position.y,
                                        press_pct: percentage,
                                        pct: percentage,
                                        applied: None,
                                    });
                                    cx.notify(entity.entity_id());
                                }
                            }
                        });
                        // 松开:结束拖拽并补一帧——滑块从拖拽位置切回真实位置,
                        // 滚动同步探针(绘制阶段回调)也需要这一帧把目录高亮画出来
                        window.on_mouse_event({
                            let drag = drag.clone();
                            let entity = entity.clone();
                            move |_: &gpui::MouseUpEvent, phase: gpui::DispatchPhase, _, cx: &mut gpui::App| {
                                if phase != gpui::DispatchPhase::Bubble {
                                    return;
                                }
                                if drag.borrow_mut().take().is_some() {
                                    cx.notify(entity.entity_id());
                                }
                            }
                        });
                        // 拖拽:按按下点为锚的百分比连续跳转
                        window.on_mouse_event({
                            let drag = drag.clone();
                            let list_state = list_state.clone();
                            let table = table_owned.clone();
                            let entity = entity.clone();
                            let sync = sync.clone();
                            move |event: &gpui::MouseMoveEvent, phase: gpui::DispatchPhase, _, cx: &mut gpui::App| {
                                if phase != gpui::DispatchPhase::Bubble || !event.dragging() {
                                    return;
                                }
                                let Some(anchor) = *drag.borrow() else {
                                    return;
                                };
                                // 纯增量:百分比只由"按下锚点 + 鼠标位移"决定,
                                // 与滑块实时位置完全解耦 —— 消除正反馈导致的乱飘
                                let percentage = (anchor.press_pct
                                    + f32::from(event.position.y - anchor.press_y) / f32::from(travel))
                                    .clamp(0., 1.);
                                let target_px = max_scroll * percentage;
                                let (ix, off) = table.locate(target_px);
                                // 同一滚动目标的重复事件直接丢弃:一次拖拽每秒会涌进上百个
                                // mousemove,逐个整帧重绘是"滑块不跟手"的主因
                                let target = (ix, (off * 2.0) as u32);
                                {
                                    let mut drag = drag.borrow_mut();
                                    let anchor = drag.as_mut().unwrap();
                                    if anchor.applied == Some(target) {
                                        return;
                                    }
                                    anchor.applied = Some(target);
                                    anchor.pct = percentage;
                                }
                                list_state.scroll_to(gpui::ListOffset {
                                    item_ix: ix,
                                    offset_in_item: px(off),
                                });
                                if let Some(sync) = &sync {
                                    sync(ix);
                                }
                                cx.notify(entity.entity_id());
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }

}

/// 不开窗的纯逻辑自检：解析内置示例 + 残缺输入，构建元素树，检查 run 长度不变量。
fn selfcheck() {
    let blocks = markdown::parse(SAMPLE_MD);
    assert!(!blocks.is_empty(), "内置示例解析结果为空");
    assert!(
        blocks.iter().any(|b| matches!(b, markdown::Block::Heading { level: 1, .. })),
        "内置示例缺少一级标题"
    );
    let toc = markdown::collect_headings(&blocks);
    assert!(toc.len() >= 6, "内置示例应至少有 6 个标题，实际 {}", toc.len());
    assert!(toc.iter().all(|e| e.block_ix < blocks.len()), "目录块索引越界");

    let plain = markdown::document_to_plain_text(&blocks);
    assert!(plain.contains("typemark"), "纯文本导出应包含标题文本");
    assert!(plain.contains("fn hello"), "纯文本导出应包含代码块内容");

    let theme = Theme::new(
        ThemeName::Light,
        "Noto Sans".into(),
        "DejaVu Sans Mono".into(),
        None,
    );
    let _ = render_document(&blocks, &theme);

    let torture = "**未闭合\n> 引用未闭合\n[链接未闭合(https://x\n|表|格|\n- [ ] 任务";
    let _ = render_document(&markdown::parse(torture), &theme);

    println!(
        "{}",
        tr!("selfcheck ok：{} 个块、{} 个目录条目，残缺输入不 panic，元素树构建正常", blocks.len(), toc.len())
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{MouseButton, TestAppContext, VisualTestContext};

    /// 滑块拉到底要贴着可视区底部:轨道按整个可视区算,哪怕列表视口比可视区矮一截
    /// (阅读列上下有内边距)。
    #[test]
    fn scrollbar_thumb_reaches_the_bottom_of_its_frame() {
        let (frame, thumb) = (px(714.), px(40.));
        let (top, travel) = scrollbar_geometry(frame, thumb, 1.0);
        assert_eq!(top + thumb, frame - px(4.));
        assert_eq!(scrollbar_geometry(frame, thumb, 0.0).0, px(4.));
        assert_eq!(travel, frame - px(8.) - thumb);
    }

    /// 跑完挂起的重绘,取各块条目的实测矩形。
    fn item_rects(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext) -> Vec<Bounds<gpui::Pixels>> {
        cx.update(|_, cx| cx.refresh_windows());
        cx.run_until_parked();
        let count = viewer.read_with(cx, |v, _| v.blocks.len());
        (0..count)
            .map(|ix| viewer.read_with(cx, |v, _| v.list_state.bounds_for_item(ix)).expect("条目已测量"))
            .collect()
    }

    /// 打开 `src`,光标落到 `caret` 上,再在最后一块的文字上按下鼠标:返回按下前后各条目的矩形。
    async fn press_last_block(
        cx: &mut TestAppContext,
        src: &'static str,
        caret: usize,
    ) -> (Vec<Bounds<gpui::Pixels>>, Vec<Bounds<gpui::Pixels>>) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let (viewer, cx) = cx.add_window_view(|_window, cx| {
            Viewer::new(
                src.into(),
                "t.md".into(),
                "t.md".into(),
                theme,
                None,
                std::sync::Arc::new(Vec::new()),
                config,
                None,
                cx,
            )
        });
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.buf.set_cursor(caret, false);
                v.after_caret_move(window, cx);
            })
        });
        let before = item_rects(&viewer, cx);
        let at = before.last().expect("文档还有最后一块").center();
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        let pressed = item_rects(&viewer, cx);
        assert!(viewer.read_with(cx, |v, _| v.selecting), "按住期间是拖选手势");
        cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
        (before, pressed)
    }

    /// 光标闪烁:落下光标亮起,一个周期翻暗,再一个周期翻亮;退出编辑模式后循环停掉。
    #[gpui::test]
    async fn caret_blinks_while_editing_and_stops_outside(cx: &mut TestAppContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let (viewer, cx) = cx.add_window_view(|_window, cx| {
            Viewer::new(
                "第一段。\n\n第二段。\n".into(),
                "t.md".into(),
                "t.md".into(),
                theme,
                None,
                std::sync::Arc::new(Vec::new()),
                config,
                None,
                cx,
            )
        });
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.buf.set_cursor(0, false);
                v.after_caret_move(window, cx);
            })
        });
        cx.run_until_parked();
        let on = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.caret_on);
        assert!(on(cx), "落下光标立即亮起");
        cx.executor().advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
        assert!(!on(cx), "一个周期后翻暗");
        cx.executor().advance_clock(std::time::Duration::from_millis(600));
        cx.run_until_parked();
        assert!(on(cx), "两个周期后翻亮");
        // 退出编辑模式:循环自己停掉,状态不再翻动
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.set_edit_mode(false, cx)));
        cx.run_until_parked();
        let last = on(cx);
        cx.executor().advance_clock(std::time::Duration::from_millis(1200));
        cx.run_until_parked();
        assert_eq!(on(cx), last, "退出编辑模式后闪烁停止");
        assert!(!viewer.read_with(cx, |v, _| v.blinking), "循环已退出");
    }

    /// 敲出 ``` 自动补闭合围栏:走完整的输入路径(replace_text_in_range),
    /// 活动块立刻按代码块渲染,退格把围栏对一起删掉。
    #[gpui::test]
    async fn typing_three_backticks_closes_the_fence(cx: &mut TestAppContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let (viewer, cx) = cx.add_window_view(|_window, cx| {
            Viewer::new(
                "第一段。\n\n".into(),
                "t.md".into(),
                "t.md".into(),
                theme,
                None,
                std::sync::Arc::new(Vec::new()),
                config,
                None,
                cx,
            )
        });
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.buf.set_cursor(v.buf.text.len(), false);
                v.after_caret_move(window, cx);
                v.replace_text_in_range(None, "```", window, cx);
            })
        });
        cx.run_until_parked();
        let (text, is_code, block_ix) = viewer.read_with(cx, |v, _| {
            let ix = v.block_at(v.buf.cursor);
            (
                v.buf.text.to_string(),
                v.blocks.get(ix).is_some_and(|block| matches!(block.as_ref(), markdown::Block::Code { .. })),
                ix,
            )
        });
        assert_eq!(text, "第一段。\n\n```\n```");
        assert!(is_code, "光标落在新代码块里");
        assert_eq!(block_ix, 1);
        // 退格:还没写内容,围栏对一起删
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.editor_key(
                    &gpui::KeyDownEvent {
                        keystroke: gpui::Keystroke::parse("backspace").unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    window,
                    cx,
                );
            })
        });
        let text = viewer.read_with(cx, |v, _| v.buf.text.clone());
        assert_eq!(text, "第一段。\n\n``");
    }

    /// 目录列表的宽度留有余量:最宽的标题变宽、变窄几个字都不动列表宽度。
    #[test]
    fn toc_list_width_keeps_a_slack_band() {
        let (mut w, mut list) = (300.0_f32, 0.0_f32);
        assert_eq!(banded_width(&mut list, w), 364.0, "第一次取内容宽加余量");
        for _ in 0..8 {
            w += 7.5; // 最宽的标题长了 60px
        }
        assert_eq!(banded_width(&mut list, w), 364.0, "没顶到列表宽度就不动");
        w += 10.0;
        assert_eq!(banded_width(&mut list, w), 434.0, "顶到了跟着长");
        w = 310.0;
        assert_eq!(banded_width(&mut list, w), 434.0, "缩了但还在余量带里,不动");
        w = 200.0;
        assert_eq!(banded_width(&mut list, w), 264.0, "缩出余量带才跟着缩");
    }

    /// 改标题走窗口路径:目录列表只拼接换进来的条目,条数要始终与目录一致——
    /// 拼接范围算错,列表下标就和目录对不上(点目录跳错、高亮错行)。
    #[gpui::test]
    async fn editing_headings_keeps_the_toc_list_in_sync(cx: &mut TestAppContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let src = "# 标题 甲\n\n正文。\n\n# 标题 乙\n\n正文。\n\n# 标题 丙\n\n正文。\n";
        let (viewer, cx) = cx.add_window_view(|_window, cx| {
            Viewer::new(
                src.into(),
                "t.md".into(),
                "t.md".into(),
                theme,
                None,
                std::sync::Arc::new(Vec::new()),
                config,
                None,
                cx,
            )
        });
        fn edit_at(
            viewer: &gpui::Entity<Viewer>,
            cx: &mut VisualTestContext,
            at: usize,
            f: impl FnOnce(&mut EditorBuf) -> Option<EditOp>,
        ) {
            cx.update(|window, cx| {
                viewer.update(cx, |v, cx| {
                    v.buf.set_cursor(at, false);
                    v.after_caret_move(window, cx);
                    v.edit(f, window, cx);
                })
            });
        }
        // 跑完重绘后目录、目录列表、目录行高表三者的内容与条数
        let toc_is = |cx: &mut VisualTestContext, expected: &[&str]| {
            cx.run_until_parked();
            cx.update(|_, cx| cx.refresh_windows());
            cx.run_until_parked();
            let (texts, listed, rows) = viewer.read_with(cx, |v, _| {
                (toc_read(&v.toc).iter().map(|e| e.text.clone()).collect::<Vec<_>>(), v.toc_list_state.item_count(), v.toc_height_table.len())
            });
            assert_eq!(texts, expected, "目录内容");
            assert_eq!(listed, expected.len(), "目录列表条目数");
            assert_eq!(rows, expected.len(), "目录行高表条目数");
        };
        // 第二个标题:`#` 的位置和标题文字的开头
        let (h2, t2) = (src.find("# 标题 乙").unwrap(), src.find("标题 乙").unwrap());
        edit_at(&viewer, cx, t2 + "标题 乙".len(), |buf| buf.type_text("x"));
        toc_is(cx, &["标题 甲", "标题 乙x", "标题 丙"]);
        edit_at(&viewer, cx, t2 + "标题 乙x".len(), |buf| buf.type_text("yz"));
        toc_is(cx, &["标题 甲", "标题 乙xyz", "标题 丙"]);
        // 行首插一个字:这一行不再是标题,目录少一条;删掉它,标题回来
        edit_at(&viewer, cx, h2, |buf| buf.type_text("x"));
        toc_is(cx, &["标题 甲", "标题 丙"]);
        edit_at(&viewer, cx, h2, |buf| Some(buf.replace_range(h2, h2 + 1, "")));
        toc_is(cx, &["标题 甲", "标题 乙xyz", "标题 丙"]);
        // 标题末尾回车、再写一个标题(`edit` 一次只收一个编辑操作,分两次):目录多一条,
        // 后面条目的块下标后移
        edit_at(&viewer, cx, t2 + "标题 乙xyz".len(), |buf| buf.newline(&Newline::Paragraph));
        toc_is(cx, &["标题 甲", "标题 乙xyz", "标题 丙"]);
        edit_at(&viewer, cx, t2 + "标题 乙xyz".len() + 2, |buf| buf.type_text("# 标题 丁"));
        toc_is(cx, &["标题 甲", "标题 乙xyz", "标题 丁", "标题 丙"]);
        let (ding, bing) = viewer.read_with(cx, |v, _| (toc_read(&v.toc)[2].block_ix, toc_read(&v.toc)[3].block_ix));
        assert_eq!((ding, bing), (3, 5), "新标题占一块,「标题 丙」后移到第 5 块");
    }

    /// 拖选手势期间活动块冻结在按下时的块上,版面也必须保持按下前的样子。活动块若跟着
    /// 新光标算显示范围,新光标在下面的块里,范围会延伸到下一块,块尾的空行全冒出来:
    /// 按下的瞬间下方内容被顶下去,松手再弹回来。表格同理:冻结的表格会多画一行占位光标。
    #[gpui::test]
    async fn pressing_below_the_live_block_keeps_the_layout(cx: &mut TestAppContext) {
        const DOC: &str = "# typemark\n\n第一段:光标在这一段里。\n\n第二段。\n\n第三段:按在这里。\n";
        const TABLE: &str = "| 甲 | 乙 |\n|---|---|\n| 丙 | 丁 |\n\n按在这里。\n";
        // 标题后面那一行空行上(标题块显示到这一行);第一段的文字里;表格的单元格里
        let cases = [
            (DOC, DOC.find("\n\n").unwrap() + 1),
            (DOC, DOC.find("第一段").unwrap() + 6),
            (TABLE, TABLE.find("丙").unwrap()),
        ];
        for (src, caret) in cases {
            let (before, pressed) = press_last_block(cx, src, caret).await;
            assert_eq!(pressed, before, "按下鼠标时版面不能变(光标在字节 {caret})");
        }
    }

    /// 旧编码文档解码：UTF-8 原样（无编码名），UTF-16LE BOM 与 GB18030 解出编码名（只读打开）。
    #[test]
    fn legacy_encodings_decode_read_only() {
        let text = "中文标题\n\n正文一段。\n";
        assert_eq!(decode_document(text.as_bytes()), Ok((text.to_string(), None)));
        // UTF-16LE 带 BOM
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (decoded, encoding) = decode_document(&bytes).unwrap();
        assert_eq!(decoded, text);
        assert_eq!(encoding, Some("UTF-16LE"));
        // GB18030（"中" 的编码）
        let (decoded, encoding) = decode_document(&[0xD6, 0xD0]).unwrap();
        assert_eq!(decoded, "中");
        assert_eq!(encoding, Some("gb18030"));
        // 随机字节（无效序列）解不出来
        assert!(decode_document(&[0x81, 0x9f, 0xff, 0xfe, 0x81]).is_err());
    }

    /// 表格单元格里 Shift+回车插 `<br>`(阅读态渲染成换行),回车仍是下一行/加行。
    #[gpui::test]
    async fn table_cell_shift_enter_inserts_a_br(cx: &mut TestAppContext) {
        let src = "| 甲 | 乙 |\n|---|---|\n| 丙 | 丁 |\n";
        let (viewer, cx) = viewer_for_dialog_test(cx, src, None);
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.focus_handle.focus(window, cx);
                v.buf.set_cursor(v.buf.text.find("甲").unwrap() + "甲".len(), false);
                v.after_caret_move(window, cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(viewer.read_with(cx, |v, _| v.active_cell()), Some(CellPos { row: 0, col: 0 }));

        // Shift+回车:插入 <br>,光标跟在后面,活跃格不动
        cx.simulate_keystrokes("shift-enter");
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert!(v.buf.text.contains("| 甲<br> |"), "实际：{:?}", v.buf.text);
            assert_eq!(v.active_cell(), Some(CellPos { row: 0, col: 0 }));
            assert_eq!(&v.buf.text[v.buf.cursor - 4..v.buf.cursor], "<br>", "光标在 <br> 之后");
        });

        // 回车:从表头跳到数据行同列(行为不变)
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.active_cell(), Some(CellPos { row: 1, col: 0 }));
            assert_eq!(&v.buf.text[v.buf.cursor..v.buf.cursor + "丙".len()], "丙");
        });

        // 数据行的格里同样能 Shift+回车换行:此时光标在丙的前面,<br> 就插在光标处
        cx.simulate_keystrokes("shift-enter");
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert!(v.buf.text.contains("| <br>丙 |"), "实际：{:?}", v.buf.text);
            assert_eq!(v.active_cell(), Some(CellPos { row: 1, col: 0 }));
        });
    }

    /// 光标落到文首后敲一段字(走真实的输入通路,未保存标记会置上)。
    fn type_at_caret(viewer: &mut Viewer, window: &mut Window, cx: &mut Context<Viewer>, text: &str) {
        viewer.buf.set_cursor(0, false);
        viewer.after_caret_move(window, cx);
        viewer.replace_text_in_range(None, text, window, cx);
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("typemark-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn viewer_for_dialog_test<'a>(
        cx: &'a mut TestAppContext,
        source: &str,
        file_path: Option<PathBuf>,
    ) -> (gpui::Entity<Viewer>, &'a mut VisualTestContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let name = file_path.as_ref().map_or_else(|| "t.md".into(), |p| file_name_of(p));
        let label = name.clone();
        let base_dir = file_path.as_ref().and_then(|p| p.parent()).map(|p| p.to_path_buf());
        cx.add_window_view(|_window, cx| {
            Viewer::new(source.into(), name, label, theme, base_dir, Arc::new(Vec::new()), config, file_path, cx)
        })
    }

    /// "打开"走平台原生对话框:应答回来后载入选中的文件。
    #[gpui::test]
    async fn opening_goes_through_the_native_dialog(cx: &mut TestAppContext) {
        let path = scratch_dir("open").join("opened.md");
        std::fs::write(&path, "# 从对话框打开\n").unwrap();
        let (viewer, cx) = viewer_for_dialog_test(cx, "示例", None);
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.open_file_dialog(&OpenFile, window, cx)));
        assert!(cx.did_prompt_for_paths(), "先弹原生对话框");
        cx.simulate_path_prompt_response(|_| Some(vec![path.clone()]));
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, "# 从对话框打开\n");
            assert_eq!(v.file_path, Some(path.clone()));
            assert_eq!(v.title_name, "opened.md");
            assert_eq!(v.base_dir, path.parent().map(|p| p.to_path_buf()));
        });
    }

    /// 取消"打开"对话框:什么都不变。
    #[gpui::test]
    async fn cancelling_open_keeps_the_document(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_for_dialog_test(cx, "原文", None);
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.open_file_dialog(&OpenFile, window, cx)));
        cx.simulate_path_prompt_response(|_| None);
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, "原文");
            assert!(v.file_path.is_none());
        });
    }

    /// 还没有路径的文档按保存:弹原生"另存为",选定后写盘并记住新路径;没写扩展名会补上 .md。
    #[gpui::test]
    async fn saving_without_a_path_asks_where(cx: &mut TestAppContext) {
        let dir = scratch_dir("save");
        let target = dir.join("notes");
        let (viewer, cx) = viewer_for_dialog_test(cx, "改过的内容", None);
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                type_at_caret(v, window, cx, "新");
                v.save_file(&SaveFile, window, cx)
            })
        });
        cx.simulate_new_path_selection(|directory| {
            assert_eq!(directory, config::home_dir(), "没有路径时从家目录起");
            Some(target.clone())
        });
        cx.run_until_parked();
        let written = target.with_extension("md");
        assert_eq!(std::fs::read_to_string(&written).unwrap(), "新改过的内容");
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.file_path, Some(written.clone()));
            assert_eq!(v.title_name, "notes.md");
            assert!(!v.dirty, "保存成功后不再算未保存");
        });
    }

    /// "另存为"换成新名字:旧文件不动,之后 Ctrl+S 写的是新文件。
    #[gpui::test]
    async fn save_as_switches_to_the_new_file(cx: &mut TestAppContext) {
        let dir = scratch_dir("save-as");
        let first = dir.join("first.md");
        std::fs::write(&first, "第一版").unwrap();
        let second = dir.join("second.md");
        let (viewer, cx) = viewer_for_dialog_test(cx, "第一版", Some(first.clone()));
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.save_file_as(&SaveFileAs, window, cx)));
        cx.simulate_new_path_selection(|directory| {
            assert_eq!(directory, dir, "从当前文档所在目录起");
            Some(second.clone())
        });
        cx.run_until_parked();
        cx.update(|window, cx| viewer.update(cx, |v, cx| type_at_caret(v, window, cx, "二")));
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.save_file(&SaveFile, window, cx)));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "第一版", "旧文件不被改写");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "二第一版", "之后的保存写新文件");
    }

    /// 取消"另存为":不写盘,文档保持未保存。
    #[gpui::test]
    async fn cancelling_save_as_writes_nothing(cx: &mut TestAppContext) {
        let dir = scratch_dir("save-cancel");
        let (viewer, cx) = viewer_for_dialog_test(cx, "内容", None);
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                type_at_caret(v, window, cx, "新");
                v.save_file_as(&SaveFileAs, window, cx)
            })
        });
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        viewer.read_with(cx, |v, _| {
            assert!(v.file_path.is_none());
            assert!(v.dirty);
        });
    }

    /// 与正式窗口同构:组件库的 Root 包着 Viewer。返回 Viewer 和测试上下文。
    fn viewer_under_component_root<'a>(
        cx: &'a mut TestAppContext,
        source: &str,
        config: config::Config,
    ) -> (gpui::Entity<Viewer>, &'a mut VisualTestContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        cx.update(|cx| {
            keybind::apply(cx, &config.keybindings);
            gpui_component::init(cx);
            sync_component_theme(&theme, cx);
        });
        let (root, cx) = cx.add_window_view(|window, cx| {
            let viewer = cx.new(|cx| {
                Viewer::new(source.into(), "t.md".into(), "t.md".into(), theme, None, Arc::new(Vec::new()), config, None, cx)
            });
            gpui_component::Root::new(viewer, window, cx)
        });
        let viewer = root.read_with(cx, |root, _| root.view().clone().downcast::<Viewer>().unwrap());
        cx.update(|_, cx| keybind::install_recorder(cx, &viewer));
        (viewer, cx)
    }

    fn text_of(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext) -> String {
        viewer.read_with(cx, |v, _| v.buf.text.to_string())
    }

    /// 设置页打开后焦点在搜索框上:输入进搜索框,撤销/退格/全选/切模式这些快捷键不碰文档;
    /// Esc 先清搜索词,再按一次关闭设置页并把焦点还给编辑器。
    #[gpui::test]
    async fn settings_page_keeps_keys_out_of_the_document(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n\n第二段。\n",
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        cx.update(|window, cx| viewer.update(cx, |v, cx| type_at_caret(v, window, cx, "新")));
        cx.run_until_parked();
        let before = text_of(&viewer, cx);
        assert!(viewer.read_with(cx, |v, _| v.buf.can_undo()), "文档里留了一步可撤销的编辑");
        // 正式运行时窗口一打开焦点就在根节点上(快捷键从这里派发)
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));

        cx.dispatch_action(Settings);
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |v, _| v.show_settings), "设置页已打开");
        let search_focused = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                assert!(!viewer.read(cx).editor_focused(window, cx), "焦点不在编辑器手里");
                window.focused(cx).is_some()
            })
        };
        assert!(search_focused(cx), "焦点在搜索框上");

        cx.simulate_input("image");
        let query = |cx: &mut VisualTestContext| {
            viewer.read_with(cx, |v, cx| v.settings_state.as_ref().unwrap().read(cx).query(cx).to_string())
        };
        assert_eq!(query(cx), "image", "输入进了搜索框");
        let query = |cx: &mut VisualTestContext| {
            viewer.read_with(cx, |v, cx| v.settings_state.as_ref().unwrap().read(cx).query(cx).to_string())
        };
        for keys in ["ctrl-z", "ctrl-a", "ctrl-e", "ctrl-1", "ctrl-b"] {
            cx.simulate_keystrokes(keys);
        }
        assert_eq!(text_of(&viewer, cx), before, "设置页里的按键不改文档");
        assert!(viewer.read_with(cx, |v, _| v.buf.can_undo()), "文档的撤销栈没被动过");
        assert!(viewer.read_with(cx, |v, _| v.edit_mode), "切换模式的快捷键没生效");
        assert_eq!(query(cx), "", "撤销作用在搜索框里");

        cx.simulate_input("ab");
        assert_eq!(query(cx), "ab");
        cx.simulate_keystrokes("escape");
        assert_eq!(query(cx), "", "第一次 Esc 清空搜索词");
        assert!(viewer.read_with(cx, |v, _| v.show_settings));
        cx.simulate_keystrokes("escape");
        assert!(!viewer.read_with(cx, |v, _| v.show_settings), "第二次 Esc 关闭设置页");
        assert!(viewer.read_with(cx, |v, _| v.settings_state.is_none()), "状态随页面丢弃,下次打开回到第一页");
        cx.update(|window, cx| assert!(viewer.read(cx).editor_focused(window, cx), "焦点回到编辑器"));
        // 焦点回来后快捷键照旧作用于文档
        cx.simulate_keystrokes("ctrl-z");
        assert_eq!(text_of(&viewer, cx), "第一段。\n\n第二段。\n", "撤销在设置页关闭后生效");
    }

    /// "关于"对话框:动作打开后盖住正文,编辑模式下敲字不进文档;Esc 关闭后输入照常进文档。
    #[gpui::test]
    async fn about_dialog_blocks_editing_until_closed(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n\n第二段。\n",
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        cx.update(|window, cx| viewer.update(cx, |v, cx| type_at_caret(v, window, cx, "新")));
        cx.run_until_parked();
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));

        cx.dispatch_action(ShowAbout);
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |v, _| v.about_open), "关于对话框已打开");
        assert!(!viewer.read_with(cx, |v, _| v.editing()), "对话框开着时键盘不落到文档");
        cx.simulate_input("字");
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "新第一段。\n\n第二段。\n", "对话框开着时输入不改文档");

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!viewer.read_with(cx, |v, _| v.about_open), "Esc 关闭关于对话框");
        cx.simulate_input("字");
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "新字第一段。\n\n第二段。\n", "关闭后输入回到文档");
    }

    /// 文件菜单的二级菜单:鼠标移进去不会把它自己收起;移到别的项上才收起,区域记录跟着清掉;
    /// 点里面的项,整个菜单关掉。
    #[gpui::test]
    async fn submenu_stays_open_under_the_pointer_and_closes_on_click(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_under_component_root(cx, "第一段。\n", config::Config::default());
        let open_both = |cx: &mut VisualTestContext| {
            cx.update(|_, cx| {
                viewer.update(cx, |viewer, cx| {
                    viewer.open_menu = Some(MenuKind::File);
                    viewer.submenu_open = Some(MENU_EXPORT);
                    cx.notify();
                })
            });
            cx.run_until_parked();
            // 二级菜单贴着上一帧记下的父项位置,要渲染两帧才画出来
            cx.update(|_, cx| viewer.update(cx, |_, cx| cx.notify()));
            cx.run_until_parked();
        };
        let move_to = |cx: &mut VisualTestContext, at: Point<Pixels>| {
            cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
            cx.run_until_parked();
        };
        open_both(cx);
        let popup = viewer.read_with(cx, |viewer, _| viewer.submenu_bounds.get()).expect("二级菜单画出来了");
        // 鼠标移到二级菜单第一项上
        let item = point(popup.origin.x + px(80.), popup.top() + px(4.) + px(14.));
        move_to(cx, item);
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.submenu_open), Some(MENU_EXPORT), "鼠标进了二级菜单,它不该被收起");

        // 移到主菜单第一项("打开...")上:二级菜单收起,区域记录清掉
        let menu = viewer.read_with(cx, |viewer, _| viewer.menu_bounds.get()).expect("文件菜单画出来了");
        move_to(cx, point(menu.origin.x + px(80.), menu.top() + px(4.) + px(14.)));
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.submenu_open), None, "悬停到别的项上,二级菜单收起");
        assert!(viewer.read_with(cx, |viewer, _| viewer.submenu_bounds.get().is_none()), "收起以后不再把那块地方当成二级菜单");

        // 再展开,点它里面的项
        open_both(cx);
        let popup = viewer.read_with(cx, |viewer, _| viewer.submenu_bounds.get()).expect("二级菜单重新画出来");
        let item = point(popup.origin.x + px(80.), popup.top() + px(4.) + px(14.));
        move_to(cx, item);
        cx.simulate_mouse_down(item, MouseButton::Left, Default::default());
        cx.run_until_parked();
        assert_eq!(viewer.read_with(cx, |viewer, _| viewer.open_menu), Some(MenuKind::File), "按下时落在二级菜单里面,关菜单的守卫不该动手");
        cx.simulate_mouse_up(item, MouseButton::Left, Default::default());
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |viewer, _| viewer.open_menu.is_none() && viewer.submenu_open.is_none()), "松开后这一项被点中,整个菜单关掉");
    }

    /// 配置文件里改过的快捷键:新按键触发动作,原来的默认按键不再触发。
    #[gpui::test]
    async fn remapped_shortcut_from_config_replaces_the_default(cx: &mut TestAppContext) {
        let keybindings = [("toggle_theme".to_string(), "ctrl-alt-t".to_string())].into_iter().collect();
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n",
            config::Config { keybindings, ..Default::default() },
        );
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));
        let theme = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.theme.name);
        let before = theme(cx);
        cx.simulate_keystrokes("ctrl-alt-t");
        assert_ne!(theme(cx), before, "改过的按键触发动作");
        let after = theme(cx);
        cx.simulate_keystrokes("ctrl-t");
        assert_eq!(theme(cx), after, "原来的默认按键不再触发");
        // 没改过的照旧
        cx.simulate_keystrokes("ctrl-e");
        assert!(viewer.read_with(cx, |v, _| v.edit_mode), "其它快捷键不受影响");
    }

    /// 设置页里录制快捷键:录制中的按键只被录下来,不触发别的动作;录完立刻生效并写回配置。
    #[gpui::test]
    async fn recording_a_shortcut_captures_keys_without_firing_actions(cx: &mut TestAppContext) {
        let dir = scratch_dir("keybind");
        config::override_config_dir(Some(dir.clone()));
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n",
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.focus_handle.focus(window, cx)));
        let theme = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.theme.name);
        let font_scale = |cx: &mut VisualTestContext| viewer.read_with(cx, |v, _| v.theme.font_scale);
        let keys = |cx: &mut VisualTestContext, id: &str| {
            let overrides = viewer.read_with(cx, |v, _| v.config.keybindings.clone());
            keybind::text(id, &overrides)
        };
        let record = |cx: &mut VisualTestContext, id: &'static str| {
            cx.update(|_, cx| viewer.update(cx, |v, cx| v.record_key(id, cx)));
            cx.run_until_parked();
        };

        // 给"放大"录一个 Ctrl+T:录制中它不会切换主题
        record(cx, "zoom_in");
        let before = theme(cx);
        cx.simulate_keystrokes("ctrl-t");
        assert_eq!(theme(cx), before, "录制中的按键不触发别的动作");
        assert!(viewer.read_with(cx, |v, _| v.recording_key.is_none()), "录到按键就结束录制");
        assert_eq!(keys(cx, "zoom_in"), "Ctrl+T");
        cx.simulate_keystrokes("ctrl-t");
        assert!(font_scale(cx) > 1.0, "新按键立刻生效");
        assert_eq!(theme(cx), before, "和默认按键撞车时,用户改过的那个生效");
        assert_eq!(config::load_or_create().keybindings.get("zoom_in").map(String::as_str), Some("ctrl-t"), "写回配置文件");

        // 单个字符会被拒绝:提示原因,继续录制,绑定不变
        record(cx, "undo");
        cx.simulate_keystrokes("a");
        assert!(viewer.read_with(cx, |v, _| v.recording_key.is_some()), "被拒绝后还在录制");
        assert!(viewer.read_with(cx, |v, _| v.key_hint.is_some()), "给出原因");
        assert_eq!(keys(cx, "undo"), "Ctrl+Z", "绑定没变");

        // Esc 放弃
        cx.simulate_keystrokes("escape");
        assert!(viewer.read_with(cx, |v, _| v.recording_key.is_none()), "Esc 结束录制");
        assert_eq!(keys(cx, "undo"), "Ctrl+Z");

        // Backspace 解除绑定:之后 Ctrl+Z 不再撤销
        record(cx, "undo");
        cx.simulate_keystrokes("backspace");
        assert_eq!(keys(cx, "undo"), "", "Backspace 清除绑定");
        cx.update(|window, cx| viewer.update(cx, |v, cx| type_at_caret(v, window, cx, "新")));
        cx.simulate_keystrokes("ctrl-z");
        assert_eq!(text_of(&viewer, cx), "新第一段。\n", "解绑以后按键不再触发动作");

        // 恢复默认:覆盖项删掉,按键和配置文件都回到默认
        cx.update(|_, cx| {
            viewer.update(cx, |v, cx| {
                v.reset_key("undo", cx);
                v.reset_key("zoom_in", cx);
            })
        });
        assert_eq!(keys(cx, "undo"), "Ctrl+Z");
        assert_eq!(keys(cx, "zoom_in"), "Ctrl+=");
        assert!(config::load_or_create().keybindings.is_empty(), "和默认一样的覆盖不留在配置文件里");
        config::override_config_dir(None);
    }

    /// 设置页的各项改动立即生效并写回配置文件。
    #[gpui::test]
    async fn settings_changes_apply_and_save(cx: &mut TestAppContext) {
        let dir = scratch_dir("settings-save");
        config::override_config_dir(Some(dir.clone()));
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n\n",
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        // 落下光标:后面验证闪烁开关
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.focus_handle.focus(window, cx);
                v.buf.set_cursor(0, false);
                v.after_caret_move(window, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            viewer.update(cx, |v, cx| {
                v.set_fence_autoclose(false, cx);
                v.set_caret_blink(false, cx);
                v.set_attachments_dir("  images ", cx);
                v.set_zoom(1.2, true, cx);
                v.set_theme(ThemeName::Dark, cx);
            })
        });
        cx.run_until_parked();
        let saved = config::load_or_create();
        assert!(!saved.fence_autoclose && !saved.caret_blink);
        assert_eq!(saved.attachments_dir.as_deref(), Some("images"), "首尾空白去掉");
        assert_eq!(saved.theme.as_deref(), Some("dark"));
        assert!((saved.zoom.unwrap_or(0.0) - 1.2).abs() < 1e-6);
        viewer.read_with(cx, |v, cx: &App| {
            assert!(!v.buf.fence_autoclose, "缓冲区跟着开关走");
            assert_eq!(v.attachments.first().map(String::as_str), Some("images"), "附件目录先查写入目录");
            assert!((v.theme.font_scale - 1.2).abs() < 1e-6, "缩放立即生效");
            assert_eq!(v.theme.name, ThemeName::Dark);
            assert_eq!(gpui_component::theme::Theme::global(cx).mode, gpui_component::theme::ThemeMode::Dark, "组件库主题同步");
        });
        // 关了闪烁:光标常亮,循环不再翻动
        cx.executor().advance_clock(std::time::Duration::from_millis(1200));
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |v, _| v.caret_on && !v.blinking), "关掉闪烁后光标常亮,循环退出");
        // 围栏不再自动闭合
        cx.update(|window, cx| viewer.update(cx, |v, cx| type_at_caret(v, window, cx, "```")));
        assert_eq!(text_of(&viewer, cx), "```第一段。\n\n");
        config::override_config_dir(None);
    }

    /// 配置里的默认缩放:打开文档时就按它排版,设置页的滑块显示同一个值。
    #[gpui::test]
    async fn configured_zoom_is_applied_on_open(cx: &mut TestAppContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        let config = config::Config { zoom: Some(1.3), ..Default::default() };
        let (viewer, cx) = cx.add_window_view(|_window, cx| {
            Viewer::new("第一段。".into(), "t.md".into(), "t.md".into(), theme, None, Arc::new(Vec::new()), config, None, cx)
        });
        assert!((viewer.read_with(cx, |v, _| v.theme.font_scale) - 1.3).abs() < 1e-6);
        let slider = viewer.read_with(cx, |v, _| v.zoom_slider.clone());
        assert_eq!(slider.read_with(cx, |s, _| s.value().end()), 130.0);
    }

    /// 组件库的 Root 盖在窗口根上:输入、Tab、鼠标按下都要原样到达编辑器。
    #[gpui::test]
    async fn component_root_leaves_typing_and_clicks_to_the_editor(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_under_component_root(
            cx,
            "第一段。\n\n",
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.focus_handle.focus(window, cx);
                v.buf.set_cursor(0, false);
                v.after_caret_move(window, cx);
            })
        });
        cx.run_until_parked();
        cx.simulate_input("```");
        assert_eq!(text_of(&viewer, cx), "```\n```\n\n第一段。\n\n", "按键走到编辑器的输入通道");
        cx.simulate_keystrokes("tab");
        assert_eq!(text_of(&viewer, cx), "```\n    ```\n\n第一段。\n\n", "Tab 插入缩进,不被拿去切换焦点");
        cx.update(|window, cx| assert!(viewer.read(cx).editor_focused(window, cx), "焦点还在编辑器"));
        // 预览模式下 Tab 不做事,焦点也不跑
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.set_edit_mode(false, cx)));
        cx.run_until_parked();
        cx.simulate_keystrokes("tab");
        cx.update(|window, cx| assert!(viewer.read(cx).editor_focused(window, cx), "预览模式按 Tab 焦点不丢"));
        // 鼠标按下仍落到文档上
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.set_edit_mode(true, cx)));
        let before = item_rects(&viewer, cx);
        let at = before[0].center();
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        assert!(viewer.read_with(cx, |v, _| v.selecting), "按下被文档区接到");
        cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    }

    fn find_state(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext) -> (String, Vec<Range<usize>>, Option<usize>) {
        viewer.read_with(cx, |v, cx| {
            let find = v.find.as_ref().expect("查找栏开着");
            (find.input.read(cx).value().to_string(), find.matches.ranges().to_vec(), find.current)
        })
    }

    /// 编辑模式下的查找:选中的文字预填查找词;不区分大小写时全部匹配都列出来,当前项的选区落在匹配上;
    /// 回车跳到下一处;边输入边找;正文改了匹配跟着更新;Esc 关闭后高亮消失、焦点回到编辑器。
    #[gpui::test]
    async fn find_bar_navigates_matches_in_edit_mode(cx: &mut TestAppContext) {
        let src = "第一段 alpha。\n\n第二段 beta。\n\n第三段 ALPHA。\n";
        let (viewer, cx) = viewer_under_component_root(
            cx,
            src,
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        cx.update(|window, cx| {
            viewer.update(cx, |v, cx| {
                v.focus_handle.focus(window, cx);
                v.buf.select(10, 15);
                v.after_caret_move(window, cx);
            })
        });
        cx.run_until_parked();
        cx.dispatch_action(Find);
        cx.run_until_parked();
        // 不区分大小写:两处都在;当前项是从选区起点往后的第一处
        assert_eq!(find_state(&viewer, cx), ("alpha".into(), vec![10..15, 49..54], Some(0)));
        assert_eq!(viewer.read_with(cx, |v, _| v.buf.selection()), Some((10, 15)), "选区落在当前项上");

        // 回车:下一处
        cx.simulate_keystrokes("enter");
        assert_eq!(find_state(&viewer, cx).2, Some(1));
        assert_eq!(viewer.read_with(cx, |v, _| v.buf.selection()), Some((49, 54)));
        // Shift+回车:回到上一处
        cx.simulate_keystrokes("shift-enter");
        assert_eq!(find_state(&viewer, cx).2, Some(0));

        // 边输入边找:输入框里原先全选着,新词替换旧词
        cx.simulate_input("b");
        assert_eq!(find_state(&viewer, cx), ("b".into(), vec![30..31], Some(0)));
        assert_eq!(viewer.read_with(cx, |v, _| v.buf.selection()), Some((30, 31)));

        // 区分大小写:"B" 没有匹配
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.find_toggle_case(cx)));
        assert_eq!(find_state(&viewer, cx), ("b".into(), vec![30..31], Some(0)));
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("B");
        assert_eq!(find_state(&viewer, cx), ("B".into(), vec![], None));
        cx.simulate_keystrokes("enter");
        assert_eq!(find_state(&viewer, cx).2, None, "没有匹配时回车不跳");

        // 正文改了:匹配跟着重算。在光标处(文档末尾)补一处 "B"
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(v.buf.text.len(), false);
            v.after_caret_move(window, cx);
            v.replace_text_in_range(None, " xB", window, cx);
        }));
        cx.run_until_parked();
        let (query, ranges, current) = find_state(&viewer, cx);
        assert_eq!(query, "B");
        assert_eq!(ranges, vec![60..61]);
        assert_eq!(current, Some(0));

        // Esc:关闭查找栏,焦点回到编辑器
        cx.simulate_keystrokes("escape");
        assert!(viewer.read_with(cx, |v, _| v.find.is_none()));
        cx.update(|window, cx| assert!(viewer.read(cx).editor_focused(window, cx), "焦点回到编辑器"));
        assert!(viewer.read_with(cx, |v, _| v.find_marks().matches.is_empty()), "高亮随之消失");
        // F3:带着上次的查找词重新打开
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));
        cx.simulate_keystrokes("f3");
        assert_eq!(find_state(&viewer, cx).0, "B");
    }

    /// 查找替换:Ctrl+H 开替换行;全部替换一次编辑(一步撤销退回原文);搜索历史记下查找词。
    #[gpui::test]
    async fn find_replace_replaces_all_in_one_undo_step(cx: &mut TestAppContext) {
        let src = "第一段 alpha。\n\n第二段 beta。\n\n第三段 alpha。\n";
        let alpha = src.find("alpha").unwrap();
        let alpha2 = src[alpha + 5..].find("alpha").map(|at| at + alpha + 5).unwrap();
        let (viewer, cx) = viewer_under_component_root(
            cx,
            src,
            config::Config { default_mode: Some("edit".into()), ..Default::default() },
        );
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));
        cx.dispatch_action(FindReplace);
        cx.run_until_parked();
        assert!(viewer.read_with(cx, |v, _| v.find.as_ref().is_some_and(|f| f.replace_input.is_some())), "替换行开着");
        cx.simulate_input("alpha");
        assert_eq!(find_state(&viewer, cx).1, vec![alpha..alpha + 5, alpha2..alpha2 + 5]);
        // 替换词写进替换输入框(set_value 的 Change 不重跑查找,那只挂在查找输入框上)
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            let input = v.find.as_ref().unwrap().replace_input.clone().unwrap();
            input.update(cx, |input, cx| input.set_value("omega".to_string(), window, cx));
        }));
        cx.run_until_parked();
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.replace_all(window, cx)));
        assert_eq!(
            text_of(&viewer, cx),
            "第一段 omega。\n\n第二段 beta。\n\n第三段 omega。\n",
            "两处都替换掉"
        );
        assert!(find_state(&viewer, cx).1.is_empty(), "替换完没有残留匹配");
        // 一步撤销退回原文;重做再来一遍(焦点先还给编辑器,撤销才到得了文档)
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), src, "全部替换是一步撤销");
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "第一段 omega。\n\n第二段 beta。\n\n第三段 omega。\n");
        // 搜索历史:关掉查找栏后记下了查找词
        cx.simulate_keystrokes("escape");
        assert!(viewer.read_with(cx, |v, _| v.find.is_none()));
        assert_eq!(viewer.read_with(cx, |v, _| v.search_history.clone()), vec!["alpha".to_string()]);
    }

    /// 让窗口画几帧:测试平台不会自己出帧,查找栏"滚到块 → 等排版 → 按几何对位"要靠这个推进。
    fn draw_frames(cx: &mut VisualTestContext, frames: usize) {
        for _ in 0..frames {
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
        }
        cx.run_until_parked();
    }

    /// 预览模式下的查找:匹配所在的块不在视口里时滚过去,并把匹配行对到视口偏上的位置;
    /// 关掉查找栏后 F3 带着上次的查找词重新打开。
    #[gpui::test]
    async fn find_scrolls_the_match_into_view_in_preview_mode(cx: &mut TestAppContext) {
        let mut src = String::new();
        for i in 0..60 {
            src.push_str(&format!("第 {i} 段落的内容，写长一点让每个段落占两三行。\n\n"));
        }
        src.push_str("needle 藏在很后面。\n\n结尾。\n");
        let needle = src.find("needle").unwrap();
        let (viewer, cx) = viewer_under_component_root(cx, &src, config::Config::default());
        let handle = viewer.read_with(cx, |v, _| v.focus_handle.clone());
        cx.update(|window, cx| handle.focus(window, cx));
        draw_frames(cx, 2);
        assert_eq!(viewer.read_with(cx, |v, _| v.list_state.logical_scroll_top().item_ix), 0);

        cx.dispatch_action(Find);
        cx.run_until_parked();
        cx.simulate_input("needle");
        draw_frames(cx, 5);
        assert_eq!(find_state(&viewer, cx), ("needle".into(), vec![needle..needle + 6], Some(0)));
        let block = viewer.read_with(cx, |v, _| v.block_at(needle));
        assert!(block >= 60);
        // 匹配行落在视口上部一成到下部七成之间
        let ratio = |cx: &mut VisualTestContext| {
            viewer.read_with(cx, |v, _| {
                let vp = v.list_state.viewport_bounds();
                let y = f32::from(v.match_position(needle).expect("匹配行已排好版").y - vp.origin.y);
                y / f32::from(vp.size.height)
            })
        };
        let r = ratio(cx);
        assert!((0.1..=0.7).contains(&r), "匹配行在视口偏上位置: {r}");
        // 滚回开头再按回车:下一处环回(只有一处匹配),还是滚回来
        viewer.update(cx, |v, _| v.list_state.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) }));
        draw_frames(cx, 2);
        assert_eq!(viewer.read_with(cx, |v, _| v.list_state.logical_scroll_top().item_ix), 0);
        cx.simulate_keystrokes("enter");
        draw_frames(cx, 5);
        let r = ratio(cx);
        assert!((0.1..=0.7).contains(&r), "回车把当前项滚回视野: {r}");

        cx.simulate_keystrokes("escape");
        assert!(viewer.read_with(cx, |v, _| v.find.is_none()));
        cx.update(|window, cx| handle.focus(window, cx));
        cx.simulate_keystrokes("f3");
        assert_eq!(find_state(&viewer, cx).0, "needle", "F3 带着上次的查找词重新打开");
    }

    // ──────────────── 图片粘贴与拖放 ────────────────

    // ──────────────── 公式 ────────────────

    /// 测试平台的文本系统里没有真字体：用一个假族名把数学字体"登记"上，
    /// 公式直接写成"已排好"（1em 宽、没有字形的空壳，够验证占位与点击）。
    fn arm_math(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext, formulas: &[(&str, bool)]) {
        let sized: Vec<(&str, bool, f32)> = formulas.iter().map(|(latex, display)| (*latex, *display, 1.0)).collect();
        arm_math_sized(viewer, cx, &sized);
    }

    /// 同上，但每条公式可以指定宽度（em）。
    fn arm_math_sized(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext, formulas: &[(&str, bool, f32)]) {
        viewer.update(cx, |viewer, cx| {
            viewer.math_font = Some(MathFont::fake(cx, "TypemarkTestMath"));
            for (latex, display, width) in formulas {
                let formula = typemark::math::Formula { width: *width, ascent: 0.5, descent: 0.2, fonts: Vec::new(), items: Vec::new() };
                viewer.math.borrow_mut().insert(math::key(latex, *display), MathState::Ready(Arc::new(formula)));
            }
        });
    }

    fn selection_text(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext) -> Option<String> {
        viewer.read_with(cx, |v, _| {
            match v.selection.borrow().as_ref() {
                Some(Selection::Inline { text, .. } | Selection::CodeBlock { text, .. }) => Some(text.clone()),
                None => None,
            }
        })
    }

    fn clipboard_text(cx: &mut VisualTestContext) -> Option<String> {
        cx.update(|_, cx| cx.read_from_clipboard()).and_then(|item| item.text())
    }

    /// 这一帧登记的公式位置：(矩形, 全文源码区间)。
    fn math_hits(viewer: &gpui::Entity<Viewer>, cx: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, Range<usize>)> {
        viewer.read_with(cx, |v, _| v.math_hits.borrow().iter().map(|hit| (hit.bounds, hit.src.clone())).collect())
    }

    /// 预览模式：单击行内公式整条选中、复制出来是线性文本；右键落在公式上记下 LaTeX，"复制 LaTeX"复制它。
    #[gpui::test]
    async fn inline_formula_selects_as_linear_text_and_offers_copy_latex(cx: &mut TestAppContext) {
        let src = "设 $x^2 + y_1$ 为任意实数。\n\n$$\\frac{a}{b}$$\n";
        let (viewer, cx) = viewer_under_component_root(cx, src, config::Config::default());
        arm_math(&viewer, cx, &[("x^2 + y_1", false), ("\\frac{a}{b}", true)]);
        draw_frames(cx, 3);
        let hits = math_hits(&viewer, cx);
        assert_eq!(hits.len(), 2, "行内、块级各登记一处");
        assert_eq!(&src[hits[0].1.clone()], "$x^2 + y_1$");
        assert_eq!(&src[hits[1].1.clone()], "$$\\frac{a}{b}$$");
        // 没排过的公式照旧显示源码：这一条不该登记
        cx.simulate_mouse_down(hits[0].0.center(), MouseButton::Left, Default::default());
        cx.simulate_mouse_up(hits[0].0.center(), MouseButton::Left, Default::default());
        assert_eq!(selection_text(&viewer, cx).as_deref(), Some("x^2 + y_1"));
        // 右键落在块级公式上
        cx.simulate_mouse_down(hits[1].0.center(), MouseButton::Right, Default::default());
        cx.simulate_mouse_up(hits[1].0.center(), MouseButton::Right, Default::default());
        cx.run_until_parked();
        assert_eq!(viewer.read_with(cx, |v, _| v.context_latex.clone()).as_deref(), Some("\\frac{a}{b}"));
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.copy_latex(&CopyLatex, window, cx)));
        assert_eq!(clipboard_text(cx).as_deref(), Some("\\frac{a}{b}"));
        assert!(viewer.read_with(cx, |v, _| v.context_latex.is_none()), "复制过就清掉");
    }

    /// 编辑模式点排好的行内公式：点在前半光标落到公式开头，点在后半落到公式结尾。
    #[gpui::test]
    async fn clicking_an_inline_formula_in_edit_mode_snaps_the_caret(cx: &mut TestAppContext) {
        let src = "甲 $x^2$ 乙\n\n丙 $y_1$ 丁\n";
        let (viewer, cx) = viewer_under_component_root(cx, src, config::Config::default());
        arm_math(&viewer, cx, &[("x^2", false), ("y_1", false)]);
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.set_edit_mode(true, cx)));
        draw_frames(cx, 3);
        let hits = math_hits(&viewer, cx);
        assert_eq!(hits.len(), 2);
        assert_eq!(&src[hits[0].1.clone()], "$x^2$");
        assert_eq!(&src[hits[1].1.clone()], "$y_1$");
        // 两段各点一次：点过的那一块会变成源码形态，同一块里点不了第二下
        let cases = [(hits[0].clone(), 0.2, hits[0].1.start), (hits[1].clone(), 0.8, hits[1].1.end)];
        for ((bounds, _), fraction, want) in cases {
            let at = point(bounds.origin.x + bounds.size.width * fraction, bounds.origin.y + bounds.size.height / 2.0);
            cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
            cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
            cx.run_until_parked();
            assert_eq!(viewer.read_with(cx, |v, _| v.buf.cursor), want, "点在 {:.0}% 处", fraction * 100.0);
        }
    }

    /// 行内公式放不进所在行的剩余宽度时整个挪到下一行：登记的位置是下一行的行首，不是上一行的行尾；
    /// 比一整行还宽时占位被硬折成两段，两段各登记一处。
    #[gpui::test]
    async fn wide_inline_formula_starts_a_new_line(cx: &mut TestAppContext) {
        let src = format!("$a$ {} $b$\n\n$c$ {}\n", "字".repeat(46), "字".repeat(90));
        let (viewer, cx) = viewer_under_component_root(cx, &src, config::Config::default());
        arm_math_sized(&viewer, cx, &[("a", false, 1.0), ("b", false, 25.0), ("c", false, 60.0)]);
        draw_frames(cx, 3);
        let hits = math_hits(&viewer, cx);
        let named: Vec<(String, Bounds<Pixels>)> = hits.iter().map(|(bounds, range)| (src[range.clone()].to_string(), *bounds)).collect();
        let find = |latex: &str| -> Vec<Bounds<Pixels>> { named.iter().filter(|(text, _)| text == latex).map(|(_, bounds)| *bounds).collect() };
        let (first, moved) = (find("$a$"), find("$b$"));
        assert_eq!(first.len(), 1, "{named:?}");
        assert_eq!(moved.len(), 1, "放不下的公式整条挪到下一行：{named:?}");
        assert!(moved[0].origin.y > first[0].origin.y, "{first:?} {moved:?}");
        assert!((moved[0].origin.x - first[0].origin.x).abs() < px(1.), "公式从新行行首画起：{first:?} {moved:?}");
        let split = find("$c$");
        assert_eq!(split.len(), 2, "比一整行还宽的公式被折成两段：{named:?}");
        assert!(split[1].origin.y > split[0].origin.y, "后一段在下一行：{split:?}");
        assert!(split[0].size.width > split[1].size.width, "前一段占满一行：{split:?}");
    }

    /// 设置里把公式显示改成线性文本：不排版，显示成一行文字，并写回配置。
    #[gpui::test]
    async fn math_display_setting_switches_to_linear_text(cx: &mut TestAppContext) {
        let (viewer, cx) = viewer_under_component_root(cx, "设 $x^2$ 为实数。\n", config::Config::default());
        assert!(viewer.read_with(cx, |v, _| v.math_typeset() == v.math_font.is_some()));
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.set_math_display(true, cx)));
        assert!(viewer.read_with(cx, |v, _| v.config.math_linear() && !v.math_typeset() && v.inline_math(false).linear));
        draw_frames(cx, 2);
        assert!(math_hits(&viewer, cx).is_empty(), "线性文本不排版，没有公式位置");
        assert!(viewer.read_with(cx, |v, _| toc_read(&v.toc).is_empty() || v.blocks.len() == 1));
    }

    /// 3×2 像素的 PNG(74 字节)。
    fn tiny_png() -> Vec<u8> {
        const HEX: &str = "89504e470d0a1a0a0000000d49484452000000030000000208060000009d74661a000000114944415478da63f81fc0f01f8619903900b4ce0dd5f684f2720000000049454e44ae426082";
        (0..HEX.len()).step_by(2).map(|i| u8::from_str_radix(&HEX[i..i + 2], 16).unwrap()).collect()
    }

    fn png_clipboard() -> ClipboardItem {
        ClipboardItem::new_image(&gpui::Image { format: gpui::ImageFormat::Png, bytes: tiny_png(), id: 0 })
    }

    /// 把一组文件按"拖进窗口"交给窗口:先进到窗口中间,再在那里松手。
    fn drop_files(cx: &mut VisualTestContext, paths: Vec<PathBuf>) {
        use gpui::{ExternalPaths, FileDropEvent, InputEvent as _, point};
        cx.update(|window, cx| {
            let position = point(px(300.), px(300.));
            window.dispatch_event(
                FileDropEvent::Entered { position, paths: ExternalPaths(paths.into_iter().collect()) }.to_platform_input(),
                cx,
            );
            window.dispatch_event(FileDropEvent::Submit { position }.to_platform_input(), cx);
        });
    }

    fn notification_count(cx: &mut VisualTestContext) -> usize {
        cx.update(|window, cx| gpui_component::WindowExt::notifications(window, cx).len())
    }

    /// 目录下的文件名(排序后);目录不存在就是空。
    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| entries.map(|entry| entry.unwrap().file_name().to_string_lossy().to_string()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    /// 与正式窗口同构(组件库 Root 包着 Viewer,右上角能弹提示),文档已经存在 `path`。
    fn viewer_with_file_under_component_root<'a>(
        cx: &'a mut TestAppContext,
        path: &Path,
        config: config::Config,
    ) -> (gpui::Entity<Viewer>, &'a mut VisualTestContext) {
        let theme = Theme::new(ThemeName::Light, "Noto Sans".into(), "DejaVu Sans Mono".into(), None);
        cx.update(|cx| {
            bind_keys(cx);
            gpui_component::init(cx);
            sync_component_theme(&theme, cx);
        });
        let source = std::fs::read_to_string(path).unwrap();
        let name = file_name_of(path);
        let base_dir = path.parent().map(|p| p.to_path_buf());
        let (root, cx) = cx.add_window_view(|window, cx| {
            let viewer = cx.new(|cx| {
                Viewer::new(source, name.clone(), name, theme, base_dir, Arc::new(Vec::new()), config, Some(path.to_path_buf()), cx)
            });
            gpui_component::Root::new(viewer, window, cx)
        });
        let viewer = root.read_with(cx, |root, _| root.view().clone().downcast::<Viewer>().unwrap());
        cx.update(|_, cx| keybind::install_recorder(cx, &viewer));
        (viewer, cx)
    }

    /// 编辑模式下粘贴位图:存进文档旁边的附件目录,在光标所在那一块后面插入相对链接,
    /// 链接能解析到存下来的文件;撤销一步只退链接。
    #[gpui::test]
    async fn pasting_an_image_stores_it_beside_the_document(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste");
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "第一段。\n\n第二段。\n").unwrap();
        let (viewer, cx) =
            viewer_with_file_under_component_root(cx, &doc, config::Config { default_mode: Some("edit".into()), ..Default::default() });
        assert!(!viewer.read_with(cx, |v, _| v.dirty), "刚打开的文档不算未保存");
        // 光标落在第一段里
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(6, false);
            v.after_caret_move(window, cx);
            v.paste_clipboard(png_clipboard(), window, cx);
        }));
        cx.run_until_parked();

        let attachments = dir.join("attachments");
        let files = files_in(&attachments);
        assert_eq!(files.len(), 1, "附件目录里只有这一张图: {files:?}");
        let name = &files[0];
        assert!(name.starts_with("image-") && name.ends_with(".png"), "{name}");
        assert_eq!(std::fs::read(attachments.join(name)).unwrap(), tiny_png(), "原样落盘,不重新编码");

        let link = format!("![图片](attachments/{name})");
        let (text, cursor, kind, dirty) = viewer.read_with(cx, |v, _| {
            (v.buf.text.clone(), v.buf.cursor, v.image_kinds.get(&format!("attachments/{name}")).cloned(), v.dirty)
        });
        assert_eq!(text, format!("第一段。\n\n{link}\n\n第二段。\n"));
        assert_eq!(cursor, text[..cursor].trim_end().len() + "\n".len(), "光标落在插入的内容后面");
        assert!(text[..cursor].ends_with(&format!("{link}\n")), "{:?}", &text[..cursor]);
        assert!(dirty);
        assert_eq!(notification_count(cx), 0, "成功不弹提示");
        // 相对链接按文档目录解析,正是刚存下来的那个文件
        assert_eq!(kind, Some(ImageKind::Local { path: attachments.join(name), size: Some((3, 2)) }));

        cx.update(|window, cx| viewer.update(cx, |v, cx| v.undo(&Undo, window, cx)));
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, "第一段。\n\n第二段。\n");
            assert!(!v.dirty, "退回到保存时的内容");
        });
        assert!(attachments.join(name).exists(), "撤销不删附件文件");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 崩溃恢复的草稿在后台写：改完字、后台任务跑完，草稿就是当时的全文；保存之后草稿被清掉
    /// （清掉排在在途的那次写之后，不会又被写回来）。
    #[gpui::test]
    async fn draft_is_written_in_background(cx: &mut TestAppContext) {
        let dir = scratch_dir("draft");
        session::override_state_dir(Some(dir.join("state")));
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "第一段。\n").unwrap();
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config::Config { default_mode: Some("edit".into()), ..Default::default() });
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(v.buf.text.len(), false);
            v.after_caret_move(window, cx);
            v.replace_text_in_range(None, "改过了", window, cx);
        }));
        assert!(viewer.read_with(cx, |v, _| v.draft_writing), "改完字草稿活排进了后台，还没写");
        cx.run_until_parked();
        assert_eq!(session::read_draft(Some(&doc)).as_deref(), Some("第一段。\n改过了"));
        cx.update(|_, cx| viewer.update(cx, |v, cx| v.write_to(&doc, cx)));
        cx.run_until_parked();
        assert_eq!(session::read_draft(Some(&doc)), None, "保存后草稿清掉");
        session::override_state_dir(None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 公式排完了只重算带公式的块：别的块高度一个像素不动，带公式那块按排版结果变了，
    /// 列表条目数不变。
    #[gpui::test]
    async fn finished_math_only_remeasures_math_blocks(cx: &mut TestAppContext) {
        let mut source = String::new();
        for i in 0..30 {
            source.push_str(&format!("第 {i} 段普通文字，写长一点好让每段占几行，公式在它们中间。\n\n"));
        }
        source.push_str("$$\\int_0^1 x^2\\,dx + \\frac{a+b}{c}$$\n\n");
        for i in 0..40 {
            source.push_str(&format!("尾段 {i}，也是普通文字。\n\n"));
        }
        let (viewer, cx) = viewer_for_dialog_test(cx, &source, None);
        // 排版效果要有数学字体才算得出来；测试里挂一个假的
        let font = cx.update(|_, cx| MathFont::fake(cx, "TypemarkTestMath"));
        cx.update(|_, cx| viewer.update(cx, |v, _| v.math_font = Some(font)));
        draw_frames(cx, 3);
        let (before, key) = viewer.read_with(cx, |v, _| {
            let Some(block) = v.blocks.get(30) else { panic!("第 30 块该在") };
            let Block::Math(text) = block.as_ref() else { panic!("第 30 块该是公式：{block:?}") };
            assert_eq!(v.math_blocks, [30], "只有中间那块带公式");
            (v.height_table.clone(), math::key(markdown::math_source(&text.s), true))
        });
        // 后台排完了：这条公式没排出来（高度 = 源码行 + 错误提示行）
        cx.update(|_, cx| viewer.update(cx, |v, cx| {
            v.math.borrow_mut().insert(key, MathState::Failed("排不了".into()));
            v.math_dirty = true;
            cx.notify();
        }));
        draw_frames(cx, 3);
        viewer.read_with(cx, |v, _| {
            let after = &v.height_table;
            let changed: Vec<usize> = (0..v.blocks.len())
                .filter(|&ix| (after.item_height(ix) - before.item_height(ix)).abs() > 0.01)
                .collect();
            assert_eq!(changed, [30], "只有带公式那一块的高度变了");
            assert!(after.item_height(30) > before.item_height(30));
        });
    }

    /// 预览模式下粘贴:接到文末(文件末尾的换行还留在最后),并滚到新图片;文档没有光标。
    #[gpui::test]
    async fn pasting_an_image_in_preview_mode_appends_to_the_end(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-preview");
        let doc = dir.join("doc.md");
        let mut source = String::new();
        for i in 0..120 {
            source.push_str(&format!("第 {i} 段,占住版面好让文末落在视口外面。\n\n"));
        }
        std::fs::write(&doc, &source).unwrap();
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config::Config::default());
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.paste_clipboard(png_clipboard(), window, cx)));
        cx.run_until_parked();
        draw_frames(cx, 3);

        let name = files_in(&dir.join("attachments"))[0].clone();
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, format!("{source}![图片](attachments/{name})\n\n"));
            assert!(!v.edit_mode && !v.caret_shown, "预览模式粘贴完不落光标");
            assert!(v.reveal_block.is_none(), "滚到位后不再空转");
            // 新图片那一块落在视口里(文末留白只有视口的四分之三,最后一块到不了最顶上,在下限处停住)
            let vp = v.list_state.viewport_bounds();
            let top = v.list_state.logical_scroll_top();
            let view_top = v.height_table.item_top(top.item_ix) + f32::from(top.offset_in_item);
            let block = v.block_at(source.len() + 2);
            assert_eq!(block, v.blocks.len() - 1, "图片是最后一块");
            let rel = v.height_table.item_top(block) - view_top;
            assert!(rel >= 0.0 && rel < f32::from(vp.size.height), "图片块在视口里: {rel} / {}", f32::from(vp.size.height));
            assert!(top.item_ix >= 100, "确实从文首滚下去了: {}", top.item_ix);
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 文档还没有保存路径:先弹"另存为";选定后图片落进新目录的附件目录、链接插进正文,并再存一次
    /// (存下来的文件里已经有链接)。
    #[gpui::test]
    async fn pasting_into_an_unsaved_document_asks_where_to_save_first(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-save");
        let (viewer, cx) = viewer_under_component_root(cx, "还没有保存的文档", config::Config::default());
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.paste_clipboard(png_clipboard(), window, cx)));
        cx.simulate_new_path_selection(|_| Some(dir.join("notes.md")));
        cx.run_until_parked();

        let name = files_in(&dir.join("attachments"))[0].clone();
        assert_eq!(std::fs::read_to_string(dir.join("notes.md")).unwrap(), format!("还没有保存的文档\n\n![图片](attachments/{name})"));
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.file_path, Some(dir.join("notes.md")));
            assert!(!v.dirty, "链接插完又存了一次");
            assert!(v.pending_images.is_none());
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// "另存为"被取消:什么都不写,等着的图片丢掉,并提示原因。
    #[gpui::test]
    async fn cancelling_the_save_prompt_drops_the_pasted_image(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-cancel");
        let (viewer, cx) = viewer_under_component_root(cx, "还没有保存的文档", config::Config::default());
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.paste_clipboard(png_clipboard(), window, cx)));
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert!(files_in(&dir).is_empty());
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, "还没有保存的文档");
            assert!(v.file_path.is_none());
            assert!(v.pending_images.is_none());
        });
        assert_eq!(notification_count(cx), 1, "提示图片为什么没插入");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 附件目录写不进去（那里放着一个同名文件）:不插链接,文档保持干净,提示原因。
    #[gpui::test]
    async fn a_failed_attachment_write_changes_nothing_and_explains(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-fail");
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "原文\n").unwrap();
        std::fs::write(dir.join("attachments"), "不是一个目录").unwrap();
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config::Config::default());
        cx.update(|window, cx| viewer.update(cx, |v, cx| v.paste_clipboard(png_clipboard(), window, cx)));
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "原文\n", "写盘失败不插链接");
        assert!(!viewer.read_with(cx, |v, _| v.dirty));
        assert_eq!(notification_count(cx), 1, "提示写盘失败的原因");
        assert_eq!(std::fs::read_to_string(dir.join("attachments")).unwrap(), "不是一个目录");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 剪贴板里是文字:还是按文字粘贴,不建附件目录。
    #[gpui::test]
    async fn pasting_text_types_it_and_creates_no_attachments(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-text");
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "原文\n").unwrap();
        let (viewer, cx) =
            viewer_with_file_under_component_root(cx, &doc, config::Config { default_mode: Some("edit".into()), ..Default::default() });
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(0, false);
            v.after_caret_move(window, cx);
            v.paste_clipboard(ClipboardItem::new_string("贴上的字".into()), window, cx);
        }));
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "贴上的字原文\n");
        assert!(files_in(&dir) == ["doc.md"], "没有建附件目录: {:?}", files_in(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 剪贴板里是复制出来的图片文件:复制一份进附件目录(保留文件名),插相对链接;
    /// 复制的是别的文件:路径当文字粘贴(原行为)。
    #[gpui::test]
    async fn pasting_a_copied_image_file_copies_it_into_the_attachments(cx: &mut TestAppContext) {
        let dir = scratch_dir("paste-file");
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "原文\n").unwrap();
        let shot = dir.join("shot.png");
        std::fs::write(&shot, tiny_png()).unwrap();
        let config = config::Config { default_mode: Some("edit".into()), ..Default::default() };
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config.clone());
        let copied = |path: &Path| ClipboardItem {
            entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths([path.to_path_buf()].into_iter().collect()))],
        };
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(0, false);
            v.after_caret_move(window, cx);
            v.paste_clipboard(copied(&shot), window, cx);
        }));
        cx.run_until_parked();
        assert_eq!(std::fs::read(dir.join("attachments").join("shot.png")).unwrap(), tiny_png());
        assert_eq!(text_of(&viewer, cx), "原文\n\n![图片](attachments/shot.png)\n", "文末的换行还留在最后");
        assert!(shot.exists(), "源文件不动");

        let notes = dir.join("notes.txt");
        std::fs::write(&notes, "x").unwrap();
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config);
        cx.update(|window, cx| viewer.update(cx, |v, cx| {
            v.buf.set_cursor(0, false);
            v.after_caret_move(window, cx);
            v.paste_clipboard(copied(&notes), window, cx);
        }));
        assert_eq!(text_of(&viewer, cx), format!("{}原文\n", notes.display()));
        assert!(!dir.join("attachments").join("notes.txt").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 拖文件进窗口:图片复制进附件目录并插链接,Markdown 文件直接打开,别的文件提示不支持、文档不变;
    /// 设置页开着时不收。
    #[gpui::test]
    async fn dropping_files_opens_markdown_and_copies_images(cx: &mut TestAppContext) {
        let dir = scratch_dir("drop");
        let doc = dir.join("doc.md");
        std::fs::write(&doc, "原文\n").unwrap();
        let shot = dir.join("shot.png");
        std::fs::write(&shot, tiny_png()).unwrap();
        let other = dir.join("other.md");
        std::fs::write(&other, "# 另一篇\n").unwrap();
        let notes = dir.join("notes.txt");
        std::fs::write(&notes, "x").unwrap();
        let (viewer, cx) = viewer_with_file_under_component_root(cx, &doc, config::Config::default());
        draw_frames(cx, 2);

        drop_files(cx, vec![shot.clone()]);
        cx.run_until_parked();
        assert_eq!(std::fs::read(dir.join("attachments").join("shot.png")).unwrap(), tiny_png());
        assert_eq!(text_of(&viewer, cx), "原文\n\n![图片](attachments/shot.png)\n");
        assert!(!viewer.read_with(cx, |v, _| v.drag_hover.get()), "松手后拖放提示框撤掉");

        drop_files(cx, vec![other.clone()]);
        cx.run_until_parked();
        viewer.read_with(cx, |v, _| {
            assert_eq!(v.buf.text, "# 另一篇\n");
            assert_eq!(v.file_path, Some(other.clone()));
        });

        drop_files(cx, vec![notes.clone()]);
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "# 另一篇\n", "不支持的文件不改文档");
        assert_eq!(notification_count(cx), 1, "提示只支持哪些文件");

        cx.update(|window, cx| viewer.update(cx, |v, cx| v.open_settings(&Settings, window, cx)));
        draw_frames(cx, 2);
        drop_files(cx, vec![shot.clone()]);
        cx.run_until_parked();
        assert_eq!(text_of(&viewer, cx), "# 另一篇\n", "设置页开着时不收");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
