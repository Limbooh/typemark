//! 文档内查找与替换：开在菜单栏右侧空位上的查找栏（替换行展开时盖在正文顶部）。
//!
//! 匹配算在全文源码上（`search` 模块），字面量与正则共用一份结果；预览和编辑两种模式共用；
//! 高亮由渲染层完成，这里只管输入框、上一处 / 下一处导航、替换与搜索历史，
//! 以及把当前项滚进视野。

use gpui::{div, px, AppContext as _, Context, Focusable as _, InteractiveElement as _, IntoElement, ListOffset, ParentElement as _, SharedString, Styled as _, Window};
use gpui::prelude::FluentBuilder as _;
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui_component::{Disableable as _, Selectable as _, Sizable as _};
use gpui_kit_assets::IconName;
use typemark::render::{Selection, TextMap};
use typemark::search::{self, Matches, Query};
use typemark::tr;

use crate::{Find, FindNext, FindPrev, Viewer};

/// 预览模式下把当前项滚进视野最多等的帧数：滚到所在块算一帧，块排好版后下一帧才对得到行。
pub(super) const REVEAL_STEPS: u8 = 3;

/// 选中的文字最多这么长才拿来当查找词。
const SEED_LIMIT: usize = 200;

/// 搜索历史最多记多少条。
const HISTORY_LIMIT: usize = 20;

/// 查找栏开着时的状态。
pub struct FindState {
    /// 查找词输入框。
    pub input: gpui::Entity<InputState>,
    /// 替换输入框：替换行展开时才有（Ctrl+H / 右侧的展开按钮）。
    pub replace_input: Option<gpui::Entity<InputState>>,
    /// 全文源码里的匹配（字节区间）。
    pub matches: Matches,
    /// 当前项在 `matches` 里的下标。
    pub current: Option<usize>,
    /// 打开查找栏时的位置（光标或视口顶端所在的源码字节）：从这里往后取第一处。
    origin: usize,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// 正则解析失败的原因（显示在计数的位置，替换按钮一起禁用）。
    pub error: Option<String>,
}

impl Viewer {
    /// Ctrl+F：打开查找栏，有选中的文字就拿它当查找词。
    pub(super) fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.show_find(window, cx, true);
    }

    /// Ctrl+H：打开查找栏并展开替换行。
    pub(super) fn open_find_replace(&mut self, _: &crate::FindReplace, window: &mut Window, cx: &mut Context<Self>) {
        self.show_find(window, cx, true);
        if self.find.as_ref().is_some_and(|find| find.replace_input.is_none()) {
            self.open_replace_row(window, cx);
        }
    }

    /// F3 / Shift+F3：查找栏关着就带上次的查找词重新打开，再跳到下一处 / 上一处。
    pub(super) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.find_step(1, window, cx);
    }

    pub(super) fn find_prev(&mut self, _: &FindPrev, window: &mut Window, cx: &mut Context<Self>) {
        self.find_step(-1, window, cx);
    }

    fn show_find(&mut self, window: &mut Window, cx: &mut Context<Self>, use_seed: bool) {
        // 设置页或关于对话框盖在整个窗口上:这时不在它背后开查找栏
        if self.show_settings || self.about_open {
            return;
        }
        if self.find.is_none() {
            let last = self.last_query.clone();
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr!("查找")).default_value(last));
            self._find_subscriptions.push(cx.subscribe(&input, |viewer, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    viewer.run_find(None, cx);
                    viewer.find_reveal = REVEAL_STEPS;
                }
            }));
            let origin = if self.edit_mode {
                self.buf.selection().map_or(self.buf.cursor, |(a, _)| a)
            } else {
                self.block_ranges.get(self.list_state.logical_scroll_top().item_ix).map_or(0, |r| r.start)
            };
            let (case_sensitive, whole_word, regex) = (self.find_case_sensitive, self.find_whole_word, self.find_regex);
            self.find = Some(FindState {
                input,
                replace_input: None,
                matches: Matches::default(),
                current: None,
                origin,
                case_sensitive,
                whole_word,
                regex,
                error: None,
            });
        }
        let input = self.find.as_ref().expect("查找状态已就位").input.clone();
        // 有选中的文字且这次允许用:拿它当查找词
        if let Some(seed) = use_seed.then(|| self.find_seed()).flatten() {
            input.update(cx, |input, cx| input.set_value(seed, window, cx));
        }
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.run_find(None, cx);
        self.find_reveal = REVEAL_STEPS;
    }

    /// 展开替换行（查找栏开着才有）。替换输入框跟查找词输入框同款，回车替换当前项。
    fn open_replace_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else { return };
        if find.replace_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr!("替换为（正则模式支持 ${1}）")).default_value(String::new())
        });
        find.replace_input = Some(input);
        cx.notify();
    }

    /// 收起替换行。
    fn close_replace_row(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = self.find.as_mut()
            && find.replace_input.take().is_some()
        {
            cx.notify();
        }
    }

    /// 调试构建:打开查找栏并填入 `query`(配合 `TYPEMARK_DEBUG_ACTION=find` 截图走查用)。
    #[cfg(debug_assertions)]
    pub(super) fn debug_find_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_find(window, cx, false);
        let input = self.find.as_ref().expect("查找状态已就位").input.clone();
        input.update(cx, |input, cx| input.set_value(query.to_string(), window, cx));
        self.run_find(None, cx);
        self.find_reveal = REVEAL_STEPS;
    }

    /// 拿来当查找词的文字：当前选中的内容（单行、不太长）。
    fn find_seed(&self) -> Option<SharedString> {
        let text = if self.edit_mode {
            self.buf.selected_text().map(str::to_string)
        } else {
            match self.selection.borrow().as_ref() {
                Some(Selection::Inline { text, .. } | Selection::CodeBlock { text, .. }) => Some(text.clone()),
                None => None,
            }
        }?;
        (!text.is_empty() && !text.contains('\n') && text.len() <= SEED_LIMIT).then(|| SharedString::from(text))
    }

    /// 按输入框里的词重新找一遍。`keep` 是上一处当前位置（源码字节），尽量停在它上面；
    /// 传 `None` 就沿用当前项的位置，再退回打开查找栏的位置。改过正文后传调整过的位置。
    /// 正则写错时匹配清空，原因显示在计数的位置。
    pub(super) fn run_find(&mut self, keep: Option<usize>, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else { return };
        let query = find.input.read(cx).value().to_string();
        // 改查找词时当前项尽量停在原来那一处附近，视图不乱跳
        let keep = keep.or_else(|| find.current.and_then(|i| find.matches.range(i)).map(|r| r.start));
        let options = Query {
            case_sensitive: find.case_sensitive,
            whole_word: find.whole_word,
            regex: find.regex,
        };
        match Matches::find(&self.buf.text, &query, options) {
            Ok(matches) => {
                find.error = None;
                find.matches = matches;
            }
            Err(message) => {
                find.error = Some(message);
                find.matches = Matches::default();
            }
        }
        find.current = keep
            .and_then(|byte| find.matches.containing(byte).or_else(|| find.matches.next_from(byte)))
            .or_else(|| find.matches.next_from(find.origin));
        self.last_query = query;
        cx.notify();
    }

    /// 正文改过之后刷新匹配。`op` 是刚做的编辑，当前项按它的位移平移。
    pub(super) fn refresh_find(&mut self, op: Option<&typemark::editor::EditOp>, cx: &mut Context<Self>) {
        // 匹配起点在编辑位置之后：跟着往后挪
        let keep = self.find.as_ref().and_then(|find| {
            let start = find.matches.range(find.current?)?.start;
            Some(match op {
                Some(op) if start >= op.start + op.removed.len() => op.start + op.inserted.len() + (start - op.start - op.removed.len()),
                _ => start,
            })
        });
        self.run_find(keep, cx);
    }

    /// 跳到下一处（`dir = 1`）/ 上一处（`dir = -1`），首尾环回。
    pub(super) fn find_step(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        // 查找栏关着（按的是 F3）：重新打开后当前项是光标 / 视口顶端起的第一处；
        // 编辑模式下它就是光标所在的那一处，要再往后跳一处才算"下一处"
        let reopened = self.find.is_none();
        let in_edit = self.edit_mode;
        if reopened {
            self.show_find(window, cx, false);
            if self.find.is_none() {
                return;
            }
        }
        self.remember_search(cx);
        let Some(find) = self.find.as_mut() else { return };
        let len = find.matches.len();
        if len == 0 {
            return;
        }
        let current = find.current.unwrap_or(0);
        find.current = if reopened {
            match dir {
                1 if !in_edit || find.matches.range(current).is_some_and(|r| r.start > find.origin) => Some(current),
                1 => Some((current + 1) % len),
                _ => find.matches.prev_before(find.origin),
            }
        } else {
            Some(match dir {
                1 => (current + 1) % len,
                _ => (current + len - 1) % len,
            })
        };
        self.find_reveal = REVEAL_STEPS;
        self.reveal_find_match(window, cx);
    }

    pub(super) fn find_toggle_case(&mut self, cx: &mut Context<Self>) {
        let keep = self
            .find
            .as_mut()
            .and_then(|find| {
                find.case_sensitive = !find.case_sensitive;
                self.find_case_sensitive = find.case_sensitive;
                find.current.and_then(|i| find.matches.range(i)).map(|r| r.start)
            });
        self.run_find(keep, cx);
        // 匹配集合变了:当前项重新滚进视野
        self.find_reveal = REVEAL_STEPS;
    }

    pub(super) fn find_toggle_word(&mut self, cx: &mut Context<Self>) {
        let keep = self
            .find
            .as_mut()
            .and_then(|find| {
                find.whole_word = !find.whole_word;
                self.find_whole_word = find.whole_word;
                find.current.and_then(|i| find.matches.range(i)).map(|r| r.start)
            });
        self.run_find(keep, cx);
        self.find_reveal = REVEAL_STEPS;
    }

    pub(super) fn find_toggle_regex(&mut self, cx: &mut Context<Self>) {
        let keep = self
            .find
            .as_mut()
            .and_then(|find| {
                find.regex = !find.regex;
                self.find_regex = find.regex;
                find.current.and_then(|i| find.matches.range(i)).map(|r| r.start)
            });
        self.run_find(keep, cx);
        self.find_reveal = REVEAL_STEPS;
    }

    /// 展开还是收起替换行。
    pub(super) fn find_toggle_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.find.as_ref().is_some_and(|find| find.replace_input.is_none());
        if open {
            self.open_replace_row(window, cx);
        } else {
            self.close_replace_row(cx);
        }
    }

    /// 把这次的查找词记进历史（最新的在最前，去掉重复）。查找栏关掉、跳转、替换时都记。
    fn remember_search(&mut self, cx: &mut Context<Self>) {
        let query = self.last_query.clone();
        if query.is_empty() {
            return;
        }
        let history = &mut self.search_history;
        history.retain(|past| past != &query);
        history.insert(0, query);
        history.truncate(HISTORY_LIMIT);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            // 焦点还给编辑器,快捷键照常生效
            self.focus_handle.focus(window, cx);
            self.remember_search(cx);
            cx.notify();
        }
    }

    /// 替换文本的模板（替换行展开时才有）。
    fn replacement_template(&self, cx: &Context<Self>) -> Option<String> {
        let input = self.find.as_ref()?.replace_input.as_ref()?;
        Some(input.read(cx).value().to_string())
    }

    /// 替换当前项用的文本：正则模式把模板里的 `$0`..`$9` 展开成捕获组。
    /// 正则写错返回 None（按钮本来也是禁用的）。
    fn current_replacement(&self, range: &std::ops::Range<usize>, cx: &Context<Self>) -> Option<String> {
        let find = self.find.as_ref()?;
        let template = self.replacement_template(cx)?;
        if !find.regex {
            return Some(template);
        }
        let re = self.current_regex(cx)?;
        let caps = re.captures(&self.buf.text[range.clone()])?;
        Some(search::expand_replacement(&template, Some(&caps)))
    }

    /// 当前查找词的正则（正则模式、写法合法时才有）。
    fn current_regex(&self, cx: &Context<Self>) -> Option<regex::Regex> {
        let find = self.find.as_ref()?;
        let query = find.input.read(cx).value();
        regex::RegexBuilder::new(query.as_ref()).case_insensitive(!find.case_sensitive).build().ok()
    }

    /// 替换当前项，光标落在新文本后，接着跳到下一处（连按逐个走）。
    pub(super) fn replace_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) =
            self.find.as_ref().and_then(|find| find.current.and_then(|i| find.matches.range(i).cloned()))
        else {
            return;
        };
        let Some(replacement) = self.current_replacement(&range, cx) else { return };
        self.edit(|buf| Some(buf.replace_range(range.start, range.end, &replacement)), window, cx);
        // edit 里的 refresh_find 已经把当前项平移到新文本附近,再往后跳一处才是"下一处"
        self.find_step(1, window, cx);
    }

    /// 全部替换：一次编辑完成（一步撤销），返回替换的处数。
    pub(super) fn replace_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_ref() else { return };
        if find.matches.is_empty() || find.error.is_some() {
            return;
        }
        let ranges = find.matches.ranges().to_vec();
        let count = ranges.len();
        let (regex, case_sensitive) = (find.regex, find.case_sensitive);
        let Some(template) = self.replacement_template(cx) else { return };
        let query = find.input.read(cx).value().to_string();
        let re = regex.then(|| regex::RegexBuilder::new(&query).case_insensitive(!case_sensitive).build().ok()).flatten();
        let expand = move |matched: &str| match &re {
            Some(re) => search::expand_replacement(&template, re.captures(matched).as_ref()),
            None => template.clone(),
        };
        self.edit(|buf| buf.replace_ranges(&ranges, |_, matched| expand(matched)), window, cx);
        self.remember_search(cx);
        self.inform(tr!("已替换 {} 处", count), false, window, cx);
    }

    /// 匹配起点在屏幕上的位置（窗口坐标）：从上一帧的几何登记表里查。
    pub(super) fn match_position(&self, byte: usize) -> Option<gpui::Point<gpui::Pixels>> {
        self.geoms
            .borrow()
            .iter()
            .filter_map(|geom| {
                let disp = match &geom.map {
                    TextMap::Mapped { entries, .. } => {
                        entries.iter().find(|(_, src)| src.contains(&byte)).map(|(d, src)| d.start + byte - src.start)?
                    }
                    TextMap::Source { base } => (byte >= *base).then(|| byte - base)?,
                };
                geom.layout.position_for_index(disp)
            })
            .next()
    }

    /// 绘制过程中 notify 不生效：排到这一帧画完之后再让视图重绘一次。
    pub(super) fn redraw_after_frame(&self, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            let _ = view.update(cx, |_, cx| cx.notify());
        });
    }

    /// 把当前项滚进视野。编辑模式把编辑器选区落到匹配上，沿用光标的滚动定位；
    /// 预览模式下匹配所在的块只有排过版才有几何：先滚到块，下一帧再把匹配行对到视口偏上的位置。
    /// 每来一帧扣一拍，扣完为止，不会因为一直拿不到几何而空转。
    pub(super) fn reveal_find_match(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(range) =
            self.find.as_ref().and_then(|find| find.current.and_then(|i| find.matches.range(i).cloned()))
        else {
            self.find_reveal = 0;
            return;
        };
        if self.edit_mode {
            self.find_reveal = 0;
            self.buf.select(range.start, range.end);
            self.after_caret_move(window, cx);
            return;
        }
        self.find_reveal = self.find_reveal.saturating_sub(1);
        let block = self.block_at(range.start);
        let top = self.list_state.logical_scroll_top();
        let viewport = self.list_state.viewport_bounds();
        let view_h = f32::from(viewport.size.height);
        let view_top = self.height_table.item_top(top.item_ix) + f32::from(top.offset_in_item);
        let (block_top, block_bottom) = (self.height_table.item_top(block), self.height_table.item_top(block + 1));
        if view_h <= 0.0 || block_bottom < view_top || block_top > view_top + view_h {
            self.list_state.scroll_to(ListOffset { item_ix: block, offset_in_item: px(0.) });
            self.redraw_after_frame(window, cx);
            return;
        }
        let Some(position) = self.match_position(range.start) else {
            // 块已经滚进视口，但上一帧还没画出它（或者匹配落在预览态看不到的源码上）：还有拍数就再等一帧
            if self.find_reveal > 0 {
                self.redraw_after_frame(window, cx);
            }
            return;
        };
        self.find_reveal = 0;
        // 匹配行在视口上部一成到下部七成之间就不动，否则对到视口的三成处
        let y = f32::from(position.y - viewport.origin.y);
        if (view_h * 0.1..=view_h * 0.7).contains(&y) {
            return;
        }
        let target = (view_top + y - view_h * 0.3).max(0.0);
        let item = (0..=self.blocks.len()).rev().find(|&j| self.height_table.item_top(j) <= target).unwrap_or(0);
        self.list_state
            .scroll_to(ListOffset { item_ix: item, offset_in_item: px(target - self.height_table.item_top(item)) });
    }

    /// 查找栏：输入框、开关（区分大小写 / 全词 / 正则）、历史、上一处 / 下一处、计数、
    /// 替换行开关与关闭。回车 / Shift+回车 导航；替换行展开时它在正文顶部再盖一行，
    /// 回车替换当前项；Esc 先收替换行、再关查找栏。
    pub(super) fn find_bar(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let find = self.find.as_ref()?;
        let t = &self.theme;
        let input = find.input.clone();
        let replace_open = find.replace_input.is_some();
        let total = find.matches.len();
        let error = find.error.clone();
        let count = SharedString::from(match (&error, total, find.current) {
            (Some(message), _, _) => SharedString::from(message.clone()).to_string(),
            (None, 0, _) if !self.last_query.is_empty() => tr!("无结果").to_string(),
            (None, 0, _) => String::new(),
            (None, _, Some(i)) => format!("{}/{}", i + 1, total),
            (None, _, None) => format!("0/{total}"),
        });
        let (case_sensitive, whole_word, regex, has_matches) =
            (find.case_sensitive, find.whole_word, find.regex, error.is_none() && total > 0);
        let history_open = self.open_menu == Some(crate::MenuKind::SearchHistory);
        Some(
            div()
                .id("find-bar")
                .occlude()
                .key_context("TypemarkFind")
                .relative()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .pl(px(8.))
                .pr(px(4.))
                .py(px(5.))
                .bg(t.menu_bg)
                .text_color(t.text)
                .font_family(t.body_font.clone())
                .border_1()
                .border_color(t.border)
                .rounded(px(8.))
                // 输入框把回车放出来:交给这里做导航;替换输入框有焦点时回车是替换
                .on_action(cx.listener(|viewer, action: &Enter, window, cx| {
                    if viewer
                        .find
                        .as_ref()
                        .and_then(|find| find.replace_input.as_ref())
                        .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
                    {
                        viewer.replace_current(window, cx);
                    } else {
                        viewer.find_step(if action.shift { -1 } else { 1 }, window, cx)
                    }
                }))
                .on_action(cx.listener(|viewer, _: &Escape, window, cx| {
                    // 先收替换行,再关查找栏
                    if viewer.find.as_ref().is_some_and(|find| find.replace_input.is_some()) {
                        viewer.close_replace_row(cx);
                        cx.notify();
                    } else {
                        viewer.close_find(window, cx);
                    }
                }))
                .child(
                    div().w(px(210.)).child(
                        Input::new(&input)
                            .small()
                            .suffix(
                                div().flex().flex_row().items_center().children([
                                    Button::new("find-case")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::CaseSensitive)
                                        .selected(case_sensitive)
                                        .on_click(cx.listener(|viewer, _, _, cx| viewer.find_toggle_case(cx))),
                                    Button::new("find-word")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::WholeWord)
                                        .selected(whole_word)
                                        .on_click(cx.listener(|viewer, _, _, cx| viewer.find_toggle_word(cx))),
                                    Button::new("find-regex")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Regex)
                                        .selected(regex)
                                        .on_click(cx.listener(|viewer, _, _, cx| viewer.find_toggle_regex(cx))),
                                ]),
                            ),
                    ),
                )
                .child(
                    Button::new("find-history")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Clock)
                        .disabled(self.search_history.is_empty())
                        .selected(history_open)
                        .tooltip(tr!("搜索历史"))
                        .on_click(cx.listener(|viewer, _, _, cx| {
                            viewer.open_menu = match viewer.open_menu {
                                Some(crate::MenuKind::SearchHistory) => None,
                                _ => Some(crate::MenuKind::SearchHistory),
                            };
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("find-prev")
                        .xsmall()
                        .ghost()
                        .icon(IconName::ChevronUp)
                        .disabled(!has_matches)
                        .on_click(cx.listener(|viewer, _, window, cx| viewer.find_step(-1, window, cx))),
                )
                .child(
                    Button::new("find-next")
                        .xsmall()
                        .ghost()
                        .icon(IconName::ChevronDown)
                        .disabled(!has_matches)
                        .on_click(cx.listener(|viewer, _, window, cx| viewer.find_step(1, window, cx))),
                )
                // 计数、无结果或正则报错；英文比中文宽，跟着文字走
                .child(div().min_w(px(56.)).whitespace_nowrap().text_size(px(12.)).text_color(t.muted).child(count))
                .child(
                    Button::new("find-replace-toggle")
                        .xsmall()
                        .ghost()
                        .icon(if replace_open { IconName::ChevronDown } else { IconName::ChevronRight })
                        .tooltip(self.with_key(tr!("替换"), "find_replace"))
                        .on_click(cx.listener(|viewer, _, window, cx| viewer.find_toggle_replace(window, cx))),
                )
                .child(
                    Button::new("find-close")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Close)
                        .on_click(cx.listener(|viewer, _, window, cx| viewer.close_find(window, cx))),
                )
                // 替换行:盖在正文顶部(菜单栏高度固定,放不下第二行)
                .when(replace_open, |bar| {
                    let replace_input = find.replace_input.clone().expect("替换行展开时输入框已就位");
                    bar.child(
                        div()
                            .absolute()
                            .top(px(crate::MENU_BAR_H))
                            .right(px(8.))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.))
                            .p(px(6.))
                            .bg(t.menu_bg)
                            .border_1()
                            .border_color(t.border)
                            .rounded(px(8.))
                            .shadow_lg()
                            .occlude()
                            .child(
                                div().w(px(210.)).child(Input::new(&replace_input).small()),
                            )
                            .child(
                                Button::new("replace-one")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Replace)
                                    .disabled(!has_matches)
                                    .tooltip(tr!("替换当前并移到下一处"))
                                    .on_click(cx.listener(|viewer, _, window, cx| viewer.replace_current(window, cx))),
                            )
                            .child(
                                Button::new("replace-all")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::ReplaceAll)
                                    .disabled(!has_matches)
                                    .tooltip(tr!("全部替换"))
                                    .on_click(cx.listener(|viewer, _, window, cx| viewer.replace_all(window, cx))),
                            ),
                    )
                })
                .into_any_element(),
        )
    }
}
