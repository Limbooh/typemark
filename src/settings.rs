//! 设置页:Zed 风格 —— 左侧分类和搜索框,右侧每一项是"名称 + 说明 + 控件"。
//! 控件来自 gpui-component(开关、下拉、输入框、滑块),改动即时生效并写回配置文件。
//! "快捷键"页里每条绑定一行,点右侧的按键录制新按键(录入、冲突检测、恢复默认都在 keybind 模块)。

use std::collections::BTreeMap;

use gpui::{
    div, px, relative, prelude::FluentBuilder as _, App, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::link::Link;
use gpui_component::{IconName, Sizable as _};
use gpui_component::setting::{
    RenderOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use gpui_component::slider::Slider;
use gpui_component::ActiveTheme as _;

use crate::{config, keybind, Viewer, ThemeName};

pub use gpui_component::setting::{SelectIndex, SettingsState};
pub use gpui_component::slider::{SliderEvent, SliderState};

pub(super) const HOME_URL: &str = "https://gitee.com/limbooh/typemark";

/// "快捷键"页:按分组列出每一条绑定,改过的可以单独恢复默认,页面标题旁的按钮整页恢复。
fn shortcut_page(viewer: &Viewer, cx: &Context<Viewer>) -> SettingPage {
    let entity = cx.entity();
    // 撞车表一帧算一次,逐行传下去
    let conflicts = keybind::conflicts(&viewer.config.keybindings);
    SettingPage::new("快捷键")
        .default_open(true)
        .description("点右侧的按键，再按下新的组合键。Esc 取消，Backspace 清除这一条；和别的动作撞车的按键标成橙色。")
        .groups(keybind::groups().into_iter().map(|group| {
            SettingGroup::new()
                .title(group)
                .items(keybind::defs_in(group).map(|key| shortcut_item(&entity, key, viewer, &conflicts)))
        }))
}

/// 页面是在 Viewer 的 render 里搭起来的,这里只能借用 Viewer,不能再从实体读一次。
fn shortcut_item(
    entity: &Entity<Viewer>,
    key: &'static keybind::KeyDef,
    viewer: &Viewer,
    conflicts: &keybind::Conflicts,
) -> SettingItem {
    let id = key.id;
    let (chip_viewer, dirty_viewer, reset_viewer) = (entity.clone(), entity.clone(), entity.clone());
    // 这一行的状态在这一帧里是定下来的,按键控件画的时候直接用
    let state = viewer.shortcut_state(id, conflicts);
    let changed = state.changed;
    let default_keys = keybind::text(id, &BTreeMap::new());
    // 搜索框里按动作名或按键都能找到:按键的原始写法和显示文字都算关键词
    let keys = keybind::keys_for(id, &viewer.config.keybindings);
    let mut words = vec![key.label.to_string(), keys.clone(), keybind::text(id, &viewer.config.keybindings)];
    words.extend(keys.split(['-', ' ']).filter(|part| !part.is_empty()).map(str::to_string));
    let mut item = SettingItem::new(
        key.label,
        SettingField::render(move |_, _, cx| shortcut_chip(&chip_viewer, id, state.clone(), cx)).on_reset(
            move |cx: &App| dirty_viewer.read(cx).config.keybindings.contains_key(id),
            move |_window, cx| {
                let _ = reset_viewer.update(cx, |viewer, cx| viewer.reset_key(id, cx));
            },
        ),
    )
    .id(id)
    .keywords(words);
    if changed {
        item = item.description(default_hint(&default_keys));
    }
    item
}

/// 改过的按键下面那行说明:默认没绑按键的动作(导入、导出)不说"默认是"什么。
fn default_hint(default_keys: &str) -> String {
    if default_keys.is_empty() {
        "默认没有绑定按键".to_string()
    } else {
        format!("默认是 {default_keys}")
    }
}

/// 快捷键行右侧的按键:点一下开始录制。录制中、被拒绝、和别的动作撞车时描边,没绑定显示成"–"。
fn shortcut_chip(viewer: &Entity<Viewer>, id: &'static str, state: keybind::ShortcutState, cx: &mut App) -> gpui::Div {
    let theme = cx.theme();
    let (muted_bg, muted_fg, link, warning) = (theme.muted, theme.muted_foreground, theme.link, theme.warning);
    let text: SharedString = if state.recording {
        "按下新的快捷键…".into()
    } else if state.text.is_empty() {
        "–".into()
    } else {
        state.text.clone().into()
    };
    let (chip_color, hint_color) = if state.invalid || !state.conflicts.is_empty() {
        (warning, warning)
    } else if state.recording {
        (link, muted_fg)
    } else {
        (muted_fg, muted_fg)
    };
    let outlined = state.recording || state.invalid || !state.conflicts.is_empty();
    let chip = div()
        .id(id)
        .min_w(px(56.))
        .px(px(9.))
        .py(px(3.))
        .rounded(px(6.))
        .text_size(px(12.))
        .line_height(relative(1.2))
        .text_center()
        .text_color(chip_color)
        .cursor_pointer()
        .when(outlined, |el| el.border_1().border_color(chip_color).bg(theme.background))
        .when(!outlined, |el| el.bg(muted_bg))
        .hover(move |style| style.bg(theme.accent).cursor_pointer())
        .on_click({
            let viewer = viewer.clone();
            move |_, _, cx| {
                let _ = viewer.update(cx, |viewer, cx| viewer.record_key(id, cx));
            }
        })
        .child(text);
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .children(state.hint.map(|hint| div().text_size(px(12.)).text_color(hint_color).child(hint)))
        // 改过的按键左边多一个恢复默认的按钮;按键本身始终贴着右边,和上下各行对齐
        .when(state.changed, |el| {
            el.child(
                Button::new(SharedString::from(format!("key-reset-{id}")))
                    .icon(IconName::Undo2)
                    .ghost()
                    .small()
                    .tooltip("恢复默认")
                    .on_click({
                        let viewer = viewer.clone();
                        move |_, _, cx| {
                            let _ = viewer.update(cx, |viewer, cx| viewer.reset_key(id, cx));
                        }
                    }),
            )
        })
        .child(chip)
}

impl Viewer {
    /// 设置页的全部分类:外观 / 编辑器 / 文档 / 快捷键 / 关于。
    fn settings_pages(&self, cx: &Context<Self>) -> Vec<SettingPage> {
        let viewer = cx.entity();

        // 说明里的按键跟着设置走:用户改过快捷键后,文字才不会和实际按键对不上
        let keys = &self.config.keybindings;
        let shown = |ids: &[&str]| {
            let text = keybind::first_text(ids, keys);
            if text.is_empty() { "未绑定".to_string() } else { text }
        };
        let zoom_description = format!(
            "新打开的文档按这个缩放显示。当前窗口用 {} / {} 临时调整，不改这一项。",
            shown(&["zoom_out"]),
            shown(&["zoom_in", "zoom_in_plus"])
        );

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
                        .description("切换后立即生效，并记住这次的选择。"),
                ),
                SettingGroup::new().title("字号").item(
                    SettingItem::new("默认缩放", zoom_field)
                        .id("zoom")
                        .keywords(["字号", "缩放", "zoom", "字体"])
                        .description(zoom_description),
                ),
            ]),
            SettingPage::new("编辑器").default_open(true).group(
                SettingGroup::new()
                    .item(
                        SettingItem::new("打开文档时", mode_field)
                            .id("default-mode")
                            .keywords(["模式", "预览", "编辑", "mode"])
                            .description("只影响之后打开的文档；当前窗口用顶栏的开关切换。"),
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
                        .description("粘贴、拖进来的图片存到这里（相对当前文档目录，也可以写绝对路径）。留空则用配置文件里 attachments 的第一项。"),
                )
                .item(
                    SettingItem::new("公式显示", math_field)
                        .id("math-display")
                        .keywords(["公式", "数学", "排版", "math", "latex", "formula"])
                        .description("排版效果：公式按数学排版显示。线性文本：公式显示成一行可读的文字，例如 (a+b)/2、∑_(i=1)^n i。"),
                ),
            ),
            shortcut_page(self, cx),
            SettingPage::new("关于").default_open(true).group(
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
            ),
        ]
    }

    /// 设置页:盖在整个窗口上的大面板。点遮罩或按 Esc 关闭。
    pub(super) fn settings_overlay(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = &self.theme;
        let close_hint = keybind::text("clear_selection", &self.config.keybindings);
        let close_hint = (!close_hint.is_empty()).then(|| format!("{close_hint} 关闭"));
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
                            .children(close_hint.map(|hint| div().text_size(px(12.)).text_color(t.muted).child(hint)))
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

#[cfg(test)]
mod tests {
    use super::default_hint;

    #[test]
    fn default_hint_covers_actions_without_a_default_key() {
        assert_eq!(default_hint("Ctrl+X"), "默认是 Ctrl+X");
        assert_eq!(default_hint(""), "默认没有绑定按键");
    }
}
