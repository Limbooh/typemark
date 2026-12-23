//! 快捷键的单一事实源:每条按键绑定的标识、默认按键、显示名和所属分组。
//! 启动和设置页改动时都走 `apply`:摘掉本应用上一次的绑定,按"默认 + 配置里的覆盖"重新绑一遍。
//! 菜单、提示、设置页上显示的按键文字也从这里取,改过的快捷键才不会和界面对不上。

use std::collections::{BTreeMap, HashMap};

use gpui::{
    Action, App, Context, Entity, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, OperatingSystem, Subscription,
};
use gpui_component::kbd::Kbd;

use crate::Viewer;

use crate::{
    ClearHeading, ClearSelection, CodeBlock, CopyAllText, CopyLatex, CopyMarkdown, CopyMathMl, CopySelection, Cut,
    ExportHtml, ExportPdf, ExportWord, Find, FindNext, FindPrev, FindReplace, Heading1, Heading2, Heading3, Heading4, Heading5,
    Heading6, Image, ImportHtml, ImportPdf, ImportWord, InsertTab, Link, OpenFile, OrderedList, Paste, Quit, QuoteBlock,
    CheckUpdates, Redo, ReloadSample, SaveFile, SaveFileAs, SelectAll, Settings, Table, TableDeleteCol, TableDeleteRow, TableInsertColLeft,
    TableInsertColRight, TableInsertRowAbove, TableInsertRowBelow, TaskList, ToggleEditing, ToggleSidebar,
    ToggleTheme, UnorderedList, Undo, ZoomIn, ZoomOut, ZoomReset,
};
use typemark::tr;

/// 配置里改过的快捷键:绑定标识 → 按键;空串表示解除绑定。
pub type Overrides = BTreeMap<String, String>;

const EDITOR_CONTEXT: &str = "TypemarkEditor";

/// 一条按键绑定。`id` 会写进配置文件,定了就不要改。
pub(crate) struct KeyDef {
    pub id: &'static str,
    /// 设置页上显示的名字
    pub label: &'static str,
    /// 设置页里的分组
    pub group: &'static str,
    /// 默认按键;空串表示默认不绑定
    pub default: &'static str,
    /// 只在这个按键上下文里生效
    context: Option<&'static str>,
    make: fn() -> Box<dyn Action>,
}

fn make_action<A: Action + Default>() -> Box<dyn Action> {
    Box::new(A::default())
}

macro_rules! def_key {
    ($id:literal, $label:literal, $group:literal, $default:expr, $action:ty) => {
        KeyDef { id: $id, label: $label, group: $group, default: $default, context: None, make: make_action::<$action> }
    };
    ($id:literal, $label:literal, $group:literal, $default:expr, ctx $ctx:expr, $action:ty) => {
        KeyDef { id: $id, label: $label, group: $group, default: $default, context: Some($ctx), make: make_action::<$action> }
    };
}

static KEYS: &[KeyDef] = &[
    def_key!("open_file", "打开文档", "文件", "ctrl-o", OpenFile),
    def_key!("save_as", "另存为", "文件", "ctrl-shift-s", SaveFileAs),
    def_key!("reload_sample", "重新载入内置示例", "文件", "", ReloadSample),
    def_key!("import_html", "导入 HTML", "文件", "", ImportHtml),
    def_key!("import_word", "导入 Word", "文件", "", ImportWord),
    def_key!("import_pdf", "导入 PDF", "文件", "", ImportPdf),
    def_key!("export_html", "导出 HTML", "文件", "", ExportHtml),
    def_key!("export_pdf", "导出 PDF", "文件", "", ExportPdf),
    def_key!("export_word", "导出 Word", "文件", "", ExportWord),
    def_key!("settings", "打开设置", "文件", "ctrl-,", Settings),
    // macOS 上退出习惯用 Cmd+Q;别的平台没有 cmd 键,用 Ctrl+Q
    def_key!("quit", "退出", "文件", if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" }, Quit),
    def_key!("check_updates", "检查更新", "文件", "", CheckUpdates),
    def_key!("save_file", "保存", "编辑", "ctrl-s", SaveFile),
    def_key!("undo", "撤销", "编辑", "ctrl-z", Undo),
    def_key!("redo", "重做", "编辑", "ctrl-shift-z", Redo),
    def_key!("redo_y", "重做", "编辑", "ctrl-y", Redo),
    def_key!("cut", "剪切", "编辑", "ctrl-x", Cut),
    def_key!("copy_selection", "复制所选", "编辑", "ctrl-c", CopySelection),
    def_key!("paste", "粘贴", "编辑", "ctrl-v", Paste),
    def_key!("select_all", "全选", "编辑", "ctrl-a", SelectAll),
    def_key!("copy_all_text", "复制全文（纯文本）", "编辑", "ctrl-shift-c", CopyAllText),
    def_key!("copy_markdown", "复制 Markdown 源码", "编辑", "ctrl-alt-c", CopyMarkdown),
    def_key!("copy_latex", "复制 LaTeX", "编辑", "", CopyLatex),
    def_key!("copy_math_ml", "复制为 Word 公式", "编辑", "", CopyMathMl),
    def_key!("clear_selection", "取消选择 / 关闭弹层", "编辑", "escape", ClearSelection),
    def_key!("find", "文档内查找", "查找", "ctrl-f", Find),
    def_key!("find_replace", "查找替换", "查找", "ctrl-h", FindReplace),
    def_key!("find_next", "查找下一处", "查找", "f3", FindNext),
    def_key!("find_prev", "查找上一处", "查找", "shift-f3", FindPrev),
    def_key!("toggle_editing", "切换预览 / 编辑模式", "视图", "ctrl-e", ToggleEditing),
    def_key!("zoom_in", "放大", "视图", "ctrl-=", ZoomIn),
    def_key!("zoom_in_plus", "放大", "视图", "ctrl-+", ZoomIn),
    def_key!("zoom_out", "缩小", "视图", "ctrl--", ZoomOut),
    def_key!("zoom_reset", "重置缩放", "视图", "ctrl-0", ZoomReset),
    def_key!("toggle_theme", "切换浅色 / 深色主题", "视图", "ctrl-t", ToggleTheme),
    def_key!("toggle_sidebar", "显示 / 隐藏目录侧边栏", "视图", "ctrl-b", ToggleSidebar),
    def_key!("heading_1", "标题 1", "格式（编辑模式）", "ctrl-1", Heading1),
    def_key!("heading_2", "标题 2", "格式（编辑模式）", "ctrl-2", Heading2),
    def_key!("heading_3", "标题 3", "格式（编辑模式）", "ctrl-3", Heading3),
    def_key!("heading_4", "标题 4", "格式（编辑模式）", "ctrl-4", Heading4),
    def_key!("heading_5", "标题 5", "格式（编辑模式）", "ctrl-5", Heading5),
    def_key!("heading_6", "标题 6", "格式（编辑模式）", "ctrl-6", Heading6),
    def_key!("clear_heading", "正文", "格式（编辑模式）", "", ClearHeading),
    def_key!("unordered_list", "无序列表", "格式（编辑模式）", "", UnorderedList),
    def_key!("ordered_list", "有序列表", "格式（编辑模式）", "", OrderedList),
    def_key!("task_list", "任务列表", "格式（编辑模式）", "", TaskList),
    def_key!("quote_block", "引用", "格式（编辑模式）", "", QuoteBlock),
    def_key!("code_block", "代码块", "格式（编辑模式）", "", CodeBlock),
    def_key!("table", "插入表格", "格式（编辑模式）", "", Table),
    def_key!("table_row_above", "表格：在上面插入行", "格式（编辑模式）", "", TableInsertRowAbove),
    def_key!("table_row_below", "表格：在下面插入行", "格式（编辑模式）", "", TableInsertRowBelow),
    def_key!("table_row_delete", "表格：删除此行", "格式（编辑模式）", "", TableDeleteRow),
    def_key!("table_col_left", "表格：在左侧插入列", "格式（编辑模式）", "", TableInsertColLeft),
    def_key!("table_col_right", "表格：在右侧插入列", "格式（编辑模式）", "", TableInsertColRight),
    def_key!("table_col_delete", "表格：删除此列", "格式（编辑模式）", "", TableDeleteCol),
    def_key!("link", "插入链接", "格式（编辑模式）", "", Link),
    def_key!("image", "插入图片", "格式（编辑模式）", "", Image),
    def_key!("insert_tab", "缩进 / 下一格", "格式（编辑模式）", "tab", ctx EDITOR_CONTEXT, InsertTab),
    def_key!("insert_tab_back", "反向缩进 / 上一格", "格式（编辑模式）", "shift-tab", ctx EDITOR_CONTEXT, InsertTab),
];

fn host_os() -> OperatingSystem {
    if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else if cfg!(target_os = "windows") {
        OperatingSystem::Windows
    } else {
        OperatingSystem::Linux
    }
}

/// 撞车的绑定:绑定标识 → 和它同键、同上下文的其它绑定的标识。
pub type Conflicts = BTreeMap<&'static str, Vec<&'static str>>;

/// 设置页上一条快捷键此刻的样子。
#[derive(Clone)]
pub(crate) struct ShortcutState {
    /// 按键的显示文字;没绑或写错时是空串
    pub text: String,
    /// 正在录制新的按键
    pub recording: bool,
    /// 录制中刚按下的键被拒绝了(提示里是原因)
    pub invalid: bool,
    /// 和它撞车的其它绑定的名字
    pub conflicts: Vec<&'static str>,
    /// 显示在按键旁边的提示:录制中的操作说明,或者刚被拒绝的原因
    pub hint: Option<String>,
    /// 改过(和默认不一样)
    pub changed: bool,
}

/// 找一条绑定。标识都是代码里写死的,找不到就是编程错误。
pub fn def(id: &str) -> &'static KeyDef {
    KEYS.iter().find(|key| key.id == id).unwrap_or_else(|| panic!("未知的快捷键标识:{id}"))
}

/// 设置页里的分组,按第一次出现的顺序。
pub fn groups() -> Vec<&'static str> {
    let mut groups: Vec<&'static str> = Vec::new();
    for key in KEYS {
        if !groups.contains(&key.group) {
            groups.push(key.group);
        }
    }
    groups
}

pub fn defs_in(group: &str) -> impl Iterator<Item = &'static KeyDef> {
    KEYS.iter().filter(move |key| key.group == group)
}

/// 一串按键里的每一段;没绑或写错了返回 None。
fn parse_chords(keys: &str) -> Option<Vec<Keystroke>> {
    let trimmed = keys.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.split_whitespace().map(|chord| Keystroke::parse_with_os(chord, host_os()).ok()).collect()
}

/// 这条绑定当前的按键;空串表示没绑。
pub fn keys_for(id: &str, overrides: &Overrides) -> String {
    overrides.get(id).cloned().unwrap_or_else(|| def(id).default.to_string())
}

/// 按键的显示文字,例如 `Ctrl+Shift+S`;没绑或写错了返回空串。
pub fn text(id: &str, overrides: &Overrides) -> String {
    match parse_chords(&keys_for(id, overrides)) {
        Some(chords) => chords.iter().map(Kbd::format).collect::<Vec<_>>().join(" "),
        None => String::new(),
    }
}

/// 几条绑定共用一个动作(比如重做有两个按键)时,取第一条还绑着的显示文字。
pub fn first_text(ids: &[&str], overrides: &Overrides) -> String {
    ids.iter().map(|id| text(id, overrides)).find(|text| !text.is_empty()).unwrap_or_default()
}

/// 当前生效的全部绑定:默认按键被配置里的覆盖顶掉,写错的按键按没绑处理。
fn bindings(overrides: &Overrides, cx: &App) -> Vec<KeyBinding> {
    // 几条绑定撞车时后加的生效:用户改过的排在最后,和默认按键撞车时以用户为准
    let mut plain = Vec::new();
    let mut custom = Vec::new();
    for key in KEYS {
        let predicate = key
            .context
            .map(|ctx| KeyBindingContextPredicate::parse(ctx).expect("按键上下文写错了").into());
        let Ok(binding) = KeyBinding::load(&keys_for(key.id, overrides), (key.make)(), predicate, false, None, cx) else {
            continue;
        };
        if overrides.contains_key(key.id) {
            custom.push(binding);
        } else {
            plain.push(binding);
        }
    }
    plain.extend(custom);
    plain
}

/// 把本应用的按键绑定整体换成当前生效的这一套。组件库自己的绑定原样保留。
pub fn apply(cx: &mut App, overrides: &Overrides) {
    let others: Vec<KeyBinding> = cx
        .key_bindings()
        .borrow()
        .bindings()
        .filter(|binding| !binding.action().name().starts_with("typemark::"))
        .cloned()
        .collect();
    let mine = bindings(overrides, cx);
    cx.clear_key_bindings();
    cx.bind_keys(others);
    cx.bind_keys(mine);
}

/// 用了同一组按键、同一个上下文的其它绑定的标识;两边都会出现在结果里。
/// 按键按解析后的结果比较:写法不同但实际是同一组键(比如 `ctrl-C` 和 `ctrl-shift-c`)也算撞车。
pub fn conflicts(overrides: &Overrides) -> Conflicts {
    let mut by_keys: HashMap<(Option<&'static str>, Vec<Keystroke>), Vec<&'static str>> = HashMap::new();
    for key in KEYS {
        if let Some(chords) = parse_chords(&keys_for(key.id, overrides)) {
            by_keys.entry((key.context, chords)).or_default().push(key.id);
        }
    }
    let mut conflicts = BTreeMap::new();
    for ids in by_keys.into_values().filter(|ids| ids.len() > 1) {
        for id in &ids {
            conflicts.insert(*id, ids.iter().copied().filter(|other| other != id).collect());
        }
    }
    conflicts
}

/// 录制快捷键时收到的一个按键该怎么处理。
#[derive(Debug, PartialEq, Eq)]
pub enum Recorded {
    /// 只按了修饰键,接着等
    Modifier,
    /// Esc:放弃这次修改
    Cancel,
    /// Backspace / Delete:解除这条绑定
    Unbind,
    /// 可以用的按键,规范写法
    Keys(String),
    /// 不接受的按键和原因
    Invalid(&'static str),
}

fn function_key(key: &str) -> bool {
    key.strip_prefix('f').is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// 把用户按下的键变成一条绑定的按键写法。
pub fn record(keystroke: &Keystroke) -> Recorded {
    let modifiers = keystroke.modifiers;
    let key = keystroke.key.as_str();
    if keystroke.is_modifier_key() || matches!(key, "cmd" | "super" | "win" | "meta") {
        return Recorded::Modifier;
    }
    let command = modifiers.control || modifiers.alt || modifiers.platform;
    if key == "escape" && !modifiers.modified() {
        return Recorded::Cancel;
    }
    if matches!(key, "backspace" | "delete") && !command {
        return Recorded::Unbind;
    }
    // 能打出来的字、方向键这些正文里要用的键必须带命令修饰键,否则会和输入、移动光标撞车;
    // 不带修饰键只放开功能键(F3、Shift+F3 这样的)
    if !command && !function_key(key) {
        return Recorded::Invalid(tr!("快捷键要带 Ctrl、Alt 或 Win，否则会和打字、移动光标冲突"));
    }
    let printable = key.chars().count() == 1;
    let key = if printable { key.to_ascii_lowercase() } else { key.to_string() };
    let mut parts: Vec<&str> = Vec::new();
    if modifiers.function {
        parts.push("fn");
    }
    if modifiers.control {
        parts.push("ctrl");
    }
    if modifiers.alt {
        parts.push("alt");
    }
    if modifiers.shift {
        parts.push("shift");
    }
    if modifiers.platform {
        parts.push("cmd");
    }
    parts.push(&key);
    Recorded::Keys(parts.join("-"))
}

/// 撞车的其它绑定的名字列成一串;名字、引号和分隔符都按界面语言显示。
fn conflict_names(ids: &[&'static str]) -> String {
    ids.iter().map(|id| tr!("「{}」", tr!(def(id).label))).collect::<Vec<_>>().join(tr!("、"))
}

impl Viewer {
    /// `conflicts` 是当前全部绑定的撞车表,设置页每帧算一次传进来,不用逐行重算。
    pub(crate) fn shortcut_state(&self, id: &'static str, conflicts: &Conflicts) -> ShortcutState {
        let overrides = &self.config.keybindings;
        let this = def(id);
        let conflicts = conflicts.get(id).cloned().unwrap_or_default();
        let recording = self.recording_key == Some(id);
        let invalid = recording && self.key_hint.is_some();
        let hint = if recording {
            Some(self.key_hint.clone().unwrap_or_else(|| tr!("Esc 取消，Backspace 清除").to_string()))
        } else if !conflicts.is_empty() {
            Some(tr!("和{}用了同一组按键", conflict_names(&conflicts)))
        } else {
            None
        };
        ShortcutState {
            text: text(id, overrides),
            recording,
            invalid,
            conflicts,
            hint,
            changed: keys_for(id, overrides) != this.default,
        }
    }

    /// 设置页里点了一条快捷键:开始录制,下一次按下的组合键就是它的新按键。
    pub(super) fn record_key(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.recording_key = Some(id);
        self.key_hint = None;
        cx.notify();
    }

    /// 录制中按下的键。按键拦截器转过来的,不会再触发任何快捷键,也进不了输入框。
    pub(super) fn key_recorded(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) {
        let Some(id) = self.recording_key else { return };
        match record(keystroke) {
            Recorded::Modifier => return,
            Recorded::Cancel => self.key_hint = None,
            Recorded::Unbind => self.set_key(id, "", cx),
            Recorded::Keys(keys) => self.set_key(id, &keys, cx),
            Recorded::Invalid(reason) => {
                self.key_hint = Some(reason.to_string());
                cx.notify();
                return;
            }
        }
        self.recording_key = None;
        cx.notify();
    }

    /// 这一条快捷键恢复默认。
    pub(super) fn reset_key(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.set_key(id, def(id).default, cx);
    }

    /// 写回配置并立刻重新绑定。和默认一样时把覆盖项删掉,配置文件里只留真正改过的。
    fn set_key(&mut self, id: &str, keys: &str, cx: &mut Context<Self>) {
        if keys == def(id).default {
            self.config.keybindings.remove(id);
        } else {
            self.config.keybindings.insert(id.to_string(), keys.to_string());
        }
        self.config.save();
        apply(cx, &self.config.keybindings);
        cx.notify();
    }
}

/// 挂上按键拦截器:录制快捷键期间,按键先于所有快捷键和输入框被截住。
pub fn install_recorder(cx: &mut App, viewer: &Entity<Viewer>) {
    struct Recorder {
        _subscription: Subscription,
    }
    impl Global for Recorder {}

    let viewer = viewer.downgrade();
    let subscription = cx.intercept_keystrokes(move |event: &gpui::KeystrokeEvent, _window, cx| {
        let Some(viewer) = viewer.upgrade() else { return };
        if viewer.read(cx).recording_key.is_none() {
            return;
        }
        viewer.update(cx, |viewer, cx| viewer.key_recorded(&event.keystroke, cx));
        cx.stop_propagation();
    });
    cx.set_global(Recorder { _subscription: subscription });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(keys: &str) -> Keystroke {
        Keystroke::parse_with_os(keys, host_os()).unwrap()
    }

    fn defaults() -> Overrides {
        Overrides::new()
    }

    #[test]
    fn ids_are_unique_and_defaults_do_not_collide() {
        let mut ids: Vec<&str> = KEYS.iter().map(|key| key.id).collect();
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count, "绑定标识重复");
        assert!(conflicts(&defaults()).is_empty(), "默认快捷键之间不该冲突");
        for key in KEYS {
            assert!(parse_chords(key.default).is_some() || key.default.is_empty(), "{} 的默认按键写错了", key.id);
        }
    }

    #[test]
    fn overrides_replace_defaults_and_empty_unbinds() {
        let mut overrides = defaults();
        overrides.insert("toggle_theme".into(), "ctrl-y".into());
        overrides.insert("quit".into(), String::new());
        assert_eq!(text("toggle_theme", &overrides), "Ctrl+Y");
        assert_eq!(text("quit", &overrides), "");
        assert_eq!(text("open_file", &overrides), "Ctrl+O", "没改的仍是默认");
    }

    #[test]
    fn display_text_follows_the_menu_style() {
        let overrides = defaults();
        assert_eq!(text("save_as", &overrides), "Ctrl+Shift+S");
        assert_eq!(text("zoom_out", &overrides), "Ctrl+-");
        assert_eq!(text("zoom_in_plus", &overrides), "Ctrl++");
        assert_eq!(text("clear_selection", &overrides), "Esc");
        assert_eq!(text("find_prev", &overrides), "Shift+F3");
        assert_eq!(first_text(&["redo", "redo_y"], &overrides), "Ctrl+Shift+Z");
    }

    #[test]
    fn an_invalid_override_is_shown_as_unbound_and_flagged_as_a_conflict_only_when_valid() {
        let mut overrides = defaults();
        overrides.insert("undo".into(), "foo-bar".into());
        assert_eq!(text("undo", &overrides), "", "写错的按键当作没绑");
        assert!(conflicts(&overrides).get("undo").is_none());
        overrides.insert("undo".into(), "ctrl-c".into());
        let conflicts = conflicts(&overrides);
        assert_eq!(conflicts.get("undo").map(Vec::as_slice), Some(&["copy_selection"][..]));
        assert_eq!(conflicts.get("copy_selection").map(Vec::as_slice), Some(&["undo"][..]));
    }

    #[test]
    fn conflicts_compare_parsed_keys_not_spelling() {
        let mut overrides = defaults();
        overrides.insert("paste".into(), "ctrl-C".into());
        let conflicts = conflicts(&overrides);
        assert_eq!(conflicts.get("paste").map(Vec::as_slice), Some(&["copy_all_text"][..]), "ctrl-C 就是 Ctrl+Shift+C");
        assert!(conflicts.get("copy_selection").is_none(), "和 Ctrl+C 不是同一组键");
    }

    #[test]
    fn bindings_in_different_contexts_do_not_conflict() {
        let mut overrides = defaults();
        overrides.insert("toggle_theme".into(), "tab".into());
        let conflicts = conflicts(&overrides);
        assert!(conflicts.get("toggle_theme").is_none(), "全局的 tab 和编辑器里的缩进各管各的");
        assert!(conflicts.get("insert_tab").is_none());
    }

    #[test]
    fn recording_turns_a_pressed_key_into_a_binding() {
        assert_eq!(record(&parse("ctrl")), Recorded::Modifier);
        assert_eq!(record(&parse("shift")), Recorded::Modifier);
        assert_eq!(record(&parse("escape")), Recorded::Cancel);
        assert_eq!(record(&parse("backspace")), Recorded::Unbind);
        assert_eq!(record(&parse("delete")), Recorded::Unbind);
        assert_eq!(record(&parse("ctrl-shift-t")), Recorded::Keys("ctrl-shift-t".into()));
        assert_eq!(record(&parse("alt-f4")), Recorded::Keys("alt-f4".into()));
        assert_eq!(record(&parse("f5")), Recorded::Keys("f5".into()), "功能键不带修饰键也能用");
        assert_eq!(record(&parse("shift-f3")), Recorded::Keys("shift-f3".into()));
        let rejected = Recorded::Invalid("快捷键要带 Ctrl、Alt 或 Win，否则会和打字、移动光标冲突");
        assert_eq!(record(&parse("t")), rejected, "单个字符能打出来,不能当快捷键");
        assert_eq!(record(&parse("shift-t")), rejected);
        assert_eq!(record(&parse("tab")), rejected, "正文里要用的键也得带修饰键");
        assert_eq!(record(&parse("down")), rejected);
        // 录下来的写法要能原样解析回去
        for keys in ["ctrl-shift-t", "alt-f4", "f5", "shift-f3"] {
            let Recorded::Keys(recorded) = record(&parse(keys)) else { panic!("{keys}") };
            assert_eq!(parse_chords(&recorded).unwrap(), vec![parse(keys)]);
        }
    }
}
