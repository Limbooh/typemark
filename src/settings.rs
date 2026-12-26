//! 设置页:Zed 风格 —— 左侧分类和搜索框,右侧每一项是"名称 + 说明 + 控件"。
//! 控件来自 gpui-component(开关、下拉、输入框、滑块),改动即时生效并写回配置文件。
//! "快捷键"页里每条绑定一行,点右侧的按键录制新按键(录入、冲突检测、恢复默认都在 keybind 模块)。
//! "命令行与 AI"页按所选的助手摆出 MCP 的登记写法、技能文件的安装位置,以及不开窗口的转换命令,都能一键复制。

use std::collections::BTreeMap;

use gpui::{
    div, px, relative, prelude::FluentBuilder as _, App, Axis, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::link::Link;
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;
use gpui_component::{IconName, Sizable as _};
use gpui_component::setting::{
    RenderOptions, SettingField, SettingGroup, SettingItem, SettingPage, Settings,
};
use gpui_component::slider::Slider;
use gpui_component::ActiveTheme as _;

use crate::{config, keybind, Viewer, ThemeName};
use typemark::tr;

pub use gpui_component::setting::{SelectIndex, SettingsState};
pub use gpui_component::slider::{SliderEvent, SliderState};

pub(super) const HOME_URL: &str = "https://gitee.com/limbooh/typemark";

/// "快捷键"页:按分组列出每一条绑定,改过的可以单独恢复默认,页面标题旁的按钮整页恢复。
fn shortcut_page(viewer: &Viewer, cx: &Context<Viewer>) -> SettingPage {
    let entity = cx.entity();
    // 撞车表一帧算一次,逐行传下去
    let conflicts = keybind::conflicts(&viewer.config.keybindings);
    SettingPage::new(tr!("快捷键"))
        .default_open(true)
        .description(tr!("点右侧的按键，再按下新的组合键。Esc 取消，Backspace 清除这一条；和别的动作撞车的按键标成橙色。"))
        .groups(keybind::groups().into_iter().map(|group| {
            SettingGroup::new()
                .title(tr!(group))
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
        tr!(key.label),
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
        tr!("默认没有绑定按键").to_string()
    } else {
        tr!("默认是 {}", default_keys)
    }
}

/// 快捷键行右侧的按键:点一下开始录制。录制中、被拒绝、和别的动作撞车时描边,没绑定显示成"–"。
fn shortcut_chip(viewer: &Entity<Viewer>, id: &'static str, state: keybind::ShortcutState, cx: &mut App) -> gpui::Div {
    let theme = cx.theme();
    let (muted_bg, muted_fg, link, warning) = (theme.muted, theme.muted_foreground, theme.link, theme.warning);
    let text: SharedString = if state.recording {
        tr!("按下新的快捷键…").into()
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
                    .tooltip(tr!("恢复默认"))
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

/// "名称 + 值"的一行只读信息(版本、路径这类)。
fn info_row(label: &'static str, value: String) -> SettingItem {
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
}

/// 等宽字体的一行放不下时折行:先按空格断,一个词自己就超过列数的(长路径)再硬折。汉字算两列。
fn wrap_columns(text: &str, columns: usize) -> String {
    let width = |c: char| if ('\u{2E80}'..='\u{FF64}').contains(&c) { 2 } else { 1 };
    let mut out = String::new();
    for line in text.split('\n') {
        let (mut used, mut first) = (0, true);
        for word in line.split(' ') {
            if !first {
                // 放得下就接在后面，放不下就另起一行；词自己比一行还长的，下面硬折
                let word_width: usize = word.chars().map(width).sum();
                if used > 0 && used + 1 + word_width > columns {
                    out.push('\n');
                    used = 0;
                } else if used > 0 {
                    out.push(' ');
                    used += 1;
                }
            }
            first = false;
            for c in word.chars() {
                if used > 0 && used + width(c) > columns {
                    out.push('\n');
                    used = 0;
                }
                out.push(c);
                used += width(c);
            }
        }
        out.push('\n');
    }
    out.trim_end_matches('\n').to_string()
}

/// 一段等宽字体的命令,右边一个"复制"(复制的是没折行的原文)。
fn command_field(text: String, id: &'static str, entity: &Entity<Viewer>) -> SettingField<SharedString> {
    let (original, shown, click) = (SharedString::from(text.clone()), SharedString::from(wrap_columns(&text, 62)), entity.clone());
    SettingField::render(move |_, _, cx| {
        let mono = cx.theme().mono_font_family.clone();
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(8.))
            .child(div().flex_1().min_w_0().font_family(mono).text_size(px(12.5)).line_height(relative(1.4)).child(shown.clone()))
            .child(copy_button(id, original.clone(), click.clone()))
    })
}

/// 一块等宽字体的文本(配置片段),下面一个"复制"。
fn code_field(text: String, id: &'static str, entity: &Entity<Viewer>) -> SettingField<SharedString> {
    let (text, click) = (SharedString::from(wrap_columns(&text, 52)), entity.clone());
    SettingField::render(move |_, _, cx| {
        let (mono, muted, border) = {
            let theme = cx.theme();
            (theme.mono_font_family.clone(), theme.muted, theme.border)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .w(px(440.))
                    .p(px(10.))
                    .rounded(px(6.))
                    .bg(muted)
                    .border_1()
                    .border_color(border)
                    .font_family(mono)
                    .text_size(px(12.))
                    .line_height(relative(1.45))
                    .child(text.clone()),
            )
            .child(div().flex().justify_end().child(copy_button(id, text.clone(), click.clone())))
    })
}

fn copy_button(id: &'static str, text: SharedString, viewer: Entity<Viewer>) -> Button {
    Button::new(SharedString::from(format!("copy-{id}")))
        .label(tr!("复制"))
        .ghost()
        .small()
        .on_click(move |_, window, cx| {
            let _ = viewer.update(cx, |viewer, cx| viewer.copy_text(text.to_string(), cx));
            window.push_notification(Notification::success(tr!("已复制到剪贴板")), cx);
        })
}

/// "安装技能文件"按钮:把 SKILL.md 写进所选助手读技能的目录,结果在右上角提示。
fn install_skill_field(assistant: &'static str) -> SettingField<SharedString> {
    SettingField::render(|_, _, _| {
        let assistant = typemark::cli::skill::Assistant::find(assistant);
        Button::new("skill-install-button")
            .label(tr!("安装技能文件"))
            .outline()
            .small()
            .on_click(move |_, window, cx| {
                let note = match typemark::cli::skill::install(assistant, None) {
                    Ok(path) => Notification::success(tr!("技能文件已写入 {}，助手重启或重新加载技能后生效", path.display())),
                    Err(err) => Notification::warning(err),
                };
                window.push_notification(note, cx);
            })
            .into_any_element()
    })
}

/// "给哪个助手"的下拉:换掉之后,MCP 片段和技能文件的落点都跟着变。
fn assistant_field(entity: &Entity<Viewer>) -> SettingField<SharedString> {
    let choices = typemark::cli::skill::ASSISTANTS.iter().map(|assistant| (assistant.id.into(), tr!(assistant.name).into())).collect();
    SettingField::dropdown(
        choices,
        {
            let v = entity.clone();
            move |cx: &App| v.read(cx).cli_assistant.into()
        },
        {
            let v = entity.clone();
            move |value: SharedString, cx: &mut App| {
                if let Some(assistant) = typemark::cli::skill::Assistant::find(&value) {
                    let _ = v.update(cx, |viewer, cx| viewer.set_cli_assistant(assistant.id, cx));
                }
            }
        },
    )
}

/// "命令行与 AI"页:给哪个助手、MCP 服务器的接法、技能文件的安装、不开窗口的转换命令。
fn command_page(viewer: &Viewer, cx: &Context<Viewer>) -> SettingPage {
    let entity = cx.entity();
    let exe = typemark::cli::mcp::executable();
    let assistant = typemark::cli::skill::Assistant::find(viewer.cli_assistant).unwrap_or(&typemark::cli::skill::ASSISTANTS[0]);
    let for_arg = if assistant.id == "generic" { String::new() } else { format!(" --for {}", assistant.id) };
    SettingPage::new(tr!("命令行与 AI"))
        .default_open(true)
        .description(tr!("typemark 能不开窗口地转换文档、把网页存成 Markdown。AI 助手通过 MCP 服务器或技能文件调用这些命令。"))
        .group(
            SettingGroup::new().item(
                SettingItem::new(tr!("助手"), assistant_field(&entity))
                    .id("assistant")
                    .keywords(["助手", "ai", "assistant", "agent", "claude", "codex", "cursor", "gemini", "opencode", "zcode", "mcp", "skill"])
                    .description(tr!("下面 MCP 的登记写法和技能文件的落点按它来换；没列到的选“通用”，再照它自己的文档调整位置。")),
            ),
        )
        .groups([
            SettingGroup::new()
                .title(tr!("MCP 服务器"))
                .item(
                    SettingItem::new(tr!("启动命令"), command_field(format!("{exe} mcp"), "mcp-command", &entity))
                        .layout(Axis::Vertical)
                        .id("mcp-command")
                        .keywords(["mcp", "服务器", "server", "ai", "助手", "agent"])
                        .description(tr!("在 AI 助手的 MCP 配置里填上这条命令，它就能让 typemark 转换文档、把网页存成 Markdown。")),
                )
                .item(
                    SettingItem::new(tr!("配置片段"), code_field(assistant.mcp_snippet(), "mcp-config", &entity))
                        .layout(Axis::Vertical)
                        .id("mcp-config")
                        .keywords(["mcp", "json", "配置", "config", "ai", "助手", "agent"])
                        .description(tr!("{}。typemark 不会替你改助手的配置文件，也不会打开窗口。", assistant.mcp_where())),
                )
                .items(assistant.mcp_command().map(|command| {
                    SettingItem::new(tr!("登记命令"), command_field(command, "mcp-add", &entity))
                        .layout(Axis::Vertical)
                        .id("mcp-add")
                        .keywords(["mcp", "登记", "add", "命令", "claude", "codex", "gemini", "opencode", "copilot", "droid", "kimi"])
                        .description(tr!("运行一次就登记好，不用手改配置文件。{}", assistant.note()))
                }))
                .item(info_row(
                    tr!("提供的工具"),
                    tr!("convert_document（文档互转）、url_to_markdown（网页存成 Markdown）、typemark_info（版本、支持的格式、各家助手的登记预设）").into(),
                )),
            SettingGroup::new()
                .title(tr!("技能文件"))
                .item(
                    SettingItem::new(tr!("安装"), install_skill_field(assistant.id))
                        .layout(Axis::Vertical)
                        .id("skill-install")
                        .keywords(["skill", "技能", "ai", "助手", "agent", "install"])
                        .description(tr!("把 SKILL.md 写进 {}，助手就知道什么时候、怎么调用 typemark。", assistant.skill_file().display())),
                )
                .item(
                    SettingItem::new(tr!("手动安装"), command_field(format!("{exe} skill install{for_arg}"), "skill-command", &entity))
                        .layout(Axis::Vertical)
                        .id("skill-command")
                        .keywords(["skill", "技能", "install", "命令"])
                        .description(tr!("同一个动作的命令行写法；--dir 可以指到别的目录。")),
                ),
            SettingGroup::new()
                .title(tr!("命令行"))
                .item(
                    SettingItem::new(tr!("导出"), command_field(tr!("{} export 笔记.md", exe), "cli-export", &entity))
                        .layout(Axis::Vertical)
                        .id("cli-export")
                        .keywords(["命令行", "cli", "export", "convert", "转换", "pdf", "导出", "html", "docx", "terminal"])
                        .description(tr!("Markdown 转 PDF（不给 --to 就是 PDF，也可以 --to html / --to docx）。输出默认写在输入文件旁边。")),
                )
                .item(
                    SettingItem::new(tr!("导入"), command_field(tr!("{} import 报告.docx", exe), "cli-import", &entity))
                        .layout(Axis::Vertical)
                        .id("cli-import")
                        .keywords(["命令行", "cli", "import", "convert", "转换", "导入", "word", "pdf", "html", "terminal"])
                        .description(tr!("HTML、Word、PDF 转成 Markdown。两个方向都能转的写法是 convert。")),
                )
                .item(
                    SettingItem::new(tr!("网页存成 Markdown"), command_field(tr!("{} clip <网址> -o 页面.md", exe), "cli-url", &entity))
                        .layout(Axis::Vertical)
                        .id("cli-url")
                        .keywords(["命令行", "cli", "url", "clip", "网页", "剪藏", "web", "html", "terminal"])
                        .description(tr!("只留正文，相对链接补成绝对地址，标题和来源写进文档开头的属性区。clip 是 url 的别名。")),
                )
                .item(
                    SettingItem::new(tr!("全部用法"), command_field(format!("{exe} --help"), "cli-help", &entity))
                        .layout(Axis::Vertical)
                        .id("cli-help")
                        .keywords(["命令行", "cli", "帮助", "help", "terminal"]),
                ),
        ])
}

impl Viewer {
    /// 设置页的全部分类:外观 / 编辑器 / 文档 / 快捷键 / 命令行与 AI / 关于。
    fn settings_pages(&self, cx: &Context<Self>) -> Vec<SettingPage> {
        let viewer = cx.entity();

        // 说明里的按键跟着设置走:用户改过快捷键后,文字才不会和实际按键对不上
        let keys = &self.config.keybindings;
        let shown = |ids: &[&str]| {
            let text = keybind::first_text(ids, keys);
            if text.is_empty() { tr!("未绑定").to_string() } else { text }
        };
        let zoom_description = tr!("新打开的文档按这个缩放显示。当前窗口用 {} / {} 临时调整，不改这一项。", shown(&["zoom_out"]), shown(&["zoom_in", "zoom_in_plus"]));

        let language_field = SettingField::dropdown(
            vec![
                (typemark::i18n::SYSTEM.into(), tr!("跟随系统").into()),
                ("zh-CN".into(), "简体中文".into()),
                ("en".into(), "English".into()),
            ],
            {
                let v = viewer.clone();
                move |cx: &App| v.read(cx).config.language.clone().unwrap_or_else(|| typemark::i18n::SYSTEM.to_string()).into()
            },
            {
                let v = viewer.clone();
                move |value: SharedString, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_language(&value, cx));
                }
            },
        );

        let theme_field = SettingField::dropdown(
            vec![("light".into(), tr!("浅色").into()), ("dark".into(), tr!("深色").into())],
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

        let updates_field = SettingField::switch(
            {
                let v = viewer.clone();
                move |cx: &App| v.read(cx).config.check_updates
            },
            {
                let v = viewer.clone();
                move |on: bool, cx: &mut App| {
                    let _ = v.update(cx, |viewer, cx| viewer.set_check_updates(on, cx));
                }
            },
        );

        let mode_field = SettingField::dropdown(
            vec![("preview".into(), tr!("预览模式").into()), ("edit".into(), tr!("编辑模式").into())],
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
            vec![("typeset".into(), tr!("排版效果").into()), ("linear".into(), tr!("线性文本").into())],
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

        vec![
            SettingPage::new(tr!("外观")).default_open(true).groups([
                SettingGroup::new().title(tr!("通用")).item(
                    SettingItem::new(tr!("语言"), language_field)
                        .id("language")
                        .keywords(["语言", "language", "english", "中文", "简体中文", "locale", "i18n"])
                        .description(tr!("切换后立即生效，并记住这次的选择。")),
                ),
                SettingGroup::new().title(tr!("更新")).item(
                    SettingItem::new(tr!("启动时检查更新"), updates_field)
                        .id("check-updates")
                        .keywords(["更新", "升级", "版本", "update", "upgrade"])
                        .description(tr!("默认关闭。开着时启动会向 gitee.com 查一次最新发行版（限时 5 秒），有新版本才提示；“文件 → 检查更新”随时可以手动查。")),
                ),
                SettingGroup::new().title(tr!("配色")).item(
                    SettingItem::new(tr!("主题"), theme_field)
                        .id("theme")
                        .keywords(["浅色", "深色", "light", "dark", "theme"])
                        .description(tr!("切换后立即生效，并记住这次的选择。")),
                ),
                SettingGroup::new().title(tr!("字号")).item(
                    SettingItem::new(tr!("默认缩放"), zoom_field)
                        .id("zoom")
                        .keywords(["字号", "缩放", "zoom", "字体"])
                        .description(zoom_description),
                ),
            ]),
            SettingPage::new(tr!("编辑器")).default_open(true).group(
                SettingGroup::new()
                    .item(
                        SettingItem::new(tr!("打开文档时"), mode_field)
                            .id("default-mode")
                            .keywords(["模式", "预览", "编辑", "mode"])
                            .description(tr!("只影响之后打开的文档；当前窗口用顶栏的开关切换。")),
                    )
                    .item(
                        SettingItem::new(tr!("围栏自动补全"), fence_field)
                            .id("fence-autoclose")
                            .keywords(["代码块", "围栏", "fence", "code block"])
                            .description(tr!("输入三个反引号后自动补上闭合围栏。")),
                    )
                    .item(
                        SettingItem::new(tr!("光标闪烁"), blink_field)
                            .id("caret-blink")
                            .keywords(["光标", "闪烁", "caret", "cursor"])
                            .description(tr!("编辑模式下光标按节拍闪烁。")),
                    ),
            ),
            SettingPage::new(tr!("文档")).default_open(true).group(
                SettingGroup::new().item(
                    SettingItem::new(tr!("默认附件目录"), attachments_field)
                        .id("attachments-dir")
                        .keywords(["图片", "附件", "粘贴", "image", "attachment"])
                        .description(tr!("粘贴、拖进来的图片存到这里（相对当前文档目录，也可以写绝对路径）。留空则用配置文件里 attachments 的第一项。")),
                )
                .item(
                    SettingItem::new(tr!("公式显示"), math_field)
                        .id("math-display")
                        .keywords(["公式", "数学", "排版", "math", "latex", "formula"])
                        .description(tr!("排版效果：公式按数学排版显示。线性文本：公式显示成一行可读的文字，例如 (a+b)/2、∑_(i=1)^n i。")),
                ),
            ),
            shortcut_page(self, cx),
            command_page(self, cx),
            SettingPage::new(tr!("关于")).default_open(true).group(
                SettingGroup::new()
                    .title("Typemark")
                    .item(info_row(
                        tr!("版本"),
                        format!("{}{}", env!("CARGO_PKG_VERSION"), typemark::build_variant()),
                    ))
                    .item(
                        SettingItem::new(
                            tr!("项目主页"),
                            SettingField::render(|_, _, cx: &mut App| {
                                div().text_color(cx.theme().link).child(Link::new("typemark-home").href(HOME_URL).child(HOME_URL))
                            }),
                        )
                        .id("home")
                        .keywords(["主页", "网站", "gitee", "github", "home"]),
                    )
                    .item(info_row(tr!("配置文件"), config::config_path().display().to_string())),
            ),
        ]
    }

    /// 设置页:盖在整个窗口上的大面板。点遮罩或按 Esc 关闭。
    pub(super) fn settings_overlay(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let t = &self.theme;
        let close_hint = keybind::text("clear_selection", &self.config.keybindings);
        let close_hint = (!close_hint.is_empty()).then(|| tr!("{} 关闭", close_hint));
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
                                    .child(tr!("设置")),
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
                                    .child(tr!("关闭")),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(settings)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{default_hint, wrap_columns};

    #[test]
    fn long_paths_wrap_at_fixed_columns() {
        assert_eq!(wrap_columns("abcdefgh", 3), "abc\ndef\ngh");
        assert_eq!(wrap_columns("ab\ncd", 5), "ab\ncd");
        assert_eq!(wrap_columns("路径/home/x", 6), "路径/h\nome/x");
        assert_eq!(wrap_columns("", 6), "");
        assert_eq!(wrap_columns("/long/path/typemark skill install", 16), "/long/path/typem\nark skill\ninstall");
    }

    #[test]
    fn default_hint_covers_actions_without_a_default_key() {
        assert_eq!(default_hint("Ctrl+X"), "默认是 Ctrl+X");
        assert_eq!(default_hint(""), "默认没有绑定按键");
    }
}
