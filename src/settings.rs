//! 设置页:Zed 风格 —— 左侧分类和搜索框,右侧每一项是"名称 + 说明 + 控件"。
//! 控件来自 gpui-component(开关、下拉、输入框、滑块),改动即时生效并写回配置文件。

use gpui::{
    div, px, relative, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_component::kbd::Kbd;
use gpui_component::link::Link;
use gpui_component::setting::{
    RenderOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use gpui_component::slider::Slider;
use gpui_component::ActiveTheme as _;

use crate::{config, Viewer, ThemeName};

pub use gpui_component::setting::{SelectIndex, SettingsState};
pub use gpui_component::slider::{SliderEvent, SliderState};

pub(super) const HOME_URL: &str = "https://gitee.com/limbooh/typemark";

const SHORTCUTS: &[(&str, &str)] = &[
    ("Ctrl + O", "打开文档"),
    ("Ctrl + S", "保存;内置示例没有路径时弹出另存为"),
    ("Ctrl + Shift + S", "另存为"),
    ("Ctrl + E", "切换预览 / 编辑模式"),
    ("Ctrl + B", "显示 / 隐藏目录"),
    ("Ctrl + F", "文档内查找;F3 / Shift + F3 跳到下一处 / 上一处"),
    ("Ctrl + T", "切换浅色 / 深色主题"),
    ("Ctrl + =  /  Ctrl + -", "放大 / 缩小(Ctrl + 0 复位)"),
    ("Ctrl + ,", "打开设置页"),
    ("Ctrl + 1 … 6", "编辑模式:把光标所在行设为对应级别的标题"),
    ("Ctrl + Z  /  Ctrl + Shift + Z", "编辑模式:撤销 / 重做"),
    ("Ctrl + C  /  X  /  V  /  A", "复制 / 剪切 / 粘贴 / 全选"),
    ("Esc", "关闭弹层;没有弹层时取消选择"),
];

impl Viewer {
    /// 设置页的全部分类:外观 / 编辑器 / 文档 / 关于。
    fn settings_pages(&self, cx: &Context<Self>) -> Vec<SettingPage> {
        let viewer = cx.entity();

        let theme_field = SettingField::dropdown(
            vec![("light".into(), "浅色".into()), ("dark".into(), "深色".into())],
            {
                let v = viewer.clone();
                move |cx: &App| if v.read(cx).theme.name == ThemeName::Dark { "dark".into() } else { "light".into() }
            },
            {
                let v = viewer.clone();
                move |value: SharedString, cx: &mut App| {
                    let name = if value == "dark" { ThemeName::Dark } else { ThemeName::Light };
                    let _ = v.update(cx, |viewer, cx| viewer.set_theme(name, cx));
                }
            },
        );

        let slider = self.zoom_slider.clone();
        let zoom_field = SettingField::render(move |_, _, cx: &mut App| {
            let percent = slider.read(cx).value().end().round() as i32;
            div()
                .w(px(250.))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().child(Slider::new(&slider).horizontal()))
                .child(div().flex_none().w(px(48.)).text_right().child(format!("{percent}%")))
        });

        let mode_field = SettingField::dropdown(
            vec![("preview".into(), "预览模式".into()), ("edit".into(), "编辑模式".into())],
            {
                let v = viewer.clone();
                move |cx: &App| {
                    if v.read(cx).config.default_mode.as_deref() == Some("edit") { "edit".into() } else { "preview".into() }
                }
            },
            {
                let v = viewer.clone();
                move |value: SharedString, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_default_mode(value == "edit", cx));
                }
            },
        );

        let fence_field = SettingField::switch(
            {
                let v = viewer.clone();
                move |cx: &App| v.read(cx).config.fence_autoclose
            },
            {
                let v = viewer.clone();
                move |on: bool, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_fence_autoclose(on, cx));
                }
            },
        );

        let blink_field = SettingField::switch(
            {
                let v = viewer.clone();
                move |cx: &App| v.read(cx).config.caret_blink
            },
            {
                let v = viewer.clone();
                move |on: bool, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_caret_blink(on, cx));
                }
            },
        );

        let math_field = SettingField::dropdown(
            vec![("typeset".into(), "排版效果".into()), ("linear".into(), "线性文本".into())],
            {
                let v = viewer.clone();
                move |cx: &App| if v.read(cx).config.math_linear() { "linear".into() } else { "typeset".into() }
            },
            {
                let v = viewer.clone();
                move |value: SharedString, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_math_display(value == "linear", cx));
                }
            },
        );

        let attachments_field = SettingField::input(
            {
                let v = viewer.clone();
                move |cx: &App| v.read(cx).config.attachments_dir.clone().map(SharedString::from).unwrap_or_default()
            },
            {
                let v = viewer.clone();
                move |value: SharedString, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_attachments_dir(&value, cx));
                }
            },
        );

        let info_row = |label: &'static str, value: String| {
            SettingItem::render({
                let value = SharedString::from(value);
                move |_: &RenderOptions, _: &mut Window, cx: &mut App| {
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(18.))
                        .child(div().w(px(90.)).text_color(cx.theme().muted_foreground).child(label))
                        .child(div().child(value.clone()))
                }
            })
            .keywords([label])
        };

        vec![
            SettingPage::new("外观").default_open(true).groups([
                SettingGroup::new().title("配色").item(
                    SettingItem::new("主题", theme_field)
                        .id("theme")
                        .keywords(["浅色", "深色", "light", "dark", "theme"])
                        .description("切换后立即生效,并记住这次的选择。"),
                ),
                SettingGroup::new().title("字号").item(
                    SettingItem::new("默认缩放", zoom_field)
                        .id("zoom")
                        .keywords(["字号", "缩放", "zoom", "字体"])
                        .description("新打开的文档按这个缩放显示。当前窗口用 Ctrl + - / Ctrl + = 临时调整,不改这一项。"),
                ),
            ]),
            SettingPage::new("编辑器").default_open(true).group(
                SettingGroup::new()
                    .item(
                        SettingItem::new("打开文档时", mode_field)
                            .id("default-mode")
                            .keywords(["模式", "预览", "编辑", "mode"])
                            .description("只影响之后打开的文档;当前窗口用顶栏的开关切换。"),
                    )
                    .item(
                        SettingItem::new("围栏自动补全", fence_field)
                            .id("fence-autoclose")
                            .keywords(["代码块", "围栏", "fence", "code block"])
                            .description("输入三个反引号后自动补上闭合围栏。"),
                    )
                    .item(
                        SettingItem::new("光标闪烁", blink_field)
                            .id("caret-blink")
                            .keywords(["光标", "闪烁", "caret", "cursor"])
                            .description("编辑模式下光标按节拍闪烁。"),
                    ),
            ),
            SettingPage::new("文档").default_open(true).group(
                SettingGroup::new().item(
                    SettingItem::new("默认附件目录", attachments_field)
                        .id("attachments-dir")
                        .keywords(["图片", "附件", "粘贴", "image", "attachment"])
                        .description("粘贴、拖进来的图片存到这里(相对当前文档目录,也可以写绝对路径)。留空则用配置文件里 attachments 的第一项。"),
                )
                .item(
                    SettingItem::new("公式显示", math_field)
                        .id("math-display")
                        .keywords(["公式", "数学", "排版", "math", "latex", "formula"])
                        .description("排版效果：公式按数学排版显示。线性文本：公式显示成一行可读的文字，例如 (a+b)/2、∑_(i=1)^n i。"),
                ),
            ),
            SettingPage::new("关于").default_open(true).groups([
                SettingGroup::new()
                    .title("Typemark")
                    .item(info_row("版本", env!("CARGO_PKG_VERSION").to_string()))
                    .item(
                        SettingItem::new(
                            "项目主页",
                            SettingField::render(|_, _, cx: &mut App| {
                                div().text_color(cx.theme().link).child(Link::new("typemark-home").href(HOME_URL).child(HOME_URL))
                            }),
                        )
                        .id("home")
                        .keywords(["主页", "网站", "gitee", "github", "home"]),
                    )
                    .item(info_row("配置文件", config::config_path().display().to_string())),
                SettingGroup::new().title("快捷键").items(
                    SHORTCUTS
                        .iter()
                        .map(|(keys, what)| {
                            let keys = *keys;
                            let what = *what;
                            SettingItem::render(move |_: &RenderOptions, _: &mut Window, cx: &mut App| {
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(12.))
                                    .child(Kbd::label(keys).outline())
                                    .child(div().text_color(cx.theme().muted_foreground).child(what))
                            })
                            .keywords([keys, what])
                        })
                        .collect::<Vec<_>>(),
                ),
            ]),
        ]
    }

    /// 设置页:盖在整个窗口上的大面板。点遮罩或按 Esc 关闭。
    pub(super) fn settings_overlay(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = &self.theme;
        let Some(state) = self.settings_state.clone() else { return div().into_any_element() };
        let settings = Settings::new("typemark-settings").state(&state).pages(self.settings_pages(cx));
        div()
            .id("settings-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .bg(gpui::black().opacity(0.35))
            .flex()
            .items_center()
            .justify_center()
            .p(px(28.))
            .on_click(cx.listener(|viewer, _event: &gpui::ClickEvent, window, cx| viewer.close_settings(window, cx)))
            .child(
                div()
                    .w(relative(0.92))
                    .h(relative(0.92))
                    .max_w(px(980.))
                    .occlude()
                    .flex()
                    .flex_col()
                    .bg(t.bg)
                    .text_color(t.text)
                    .font_family(t.body_font.clone())
                    .border_1()
                    .border_color(t.border)
                    .rounded(px(10.))
                    .shadow_lg()
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(44.))
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(18.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("设置"),
                            )
                            .child(div().flex_1())
                            .child(div().text_size(px(12.)).text_color(t.muted).child("Esc 关闭"))
                            .child(
                                div()
                                    .id("settings-close")
                                    .px(px(10.))
                                    .py(px(4.))
                                    .rounded(px(6.))
                                    .text_size(px(12.5))
                                    .text_color(t.chrome_fg)
                                    .bg(t.chrome_bg)
                                    .hover(|style| style.bg(t.chrome_hover_bg).cursor_pointer())
                                    .cursor_pointer()
                                    .on_click(cx.listener(|viewer, _event: &gpui::ClickEvent, window, cx| {
                                        viewer.close_settings(window, cx)
                                    }))
                                    .child("关闭"),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(settings)),
            )
            .into_any_element()
    }
}
