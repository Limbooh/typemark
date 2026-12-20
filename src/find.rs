//! 文档内查找：开在菜单栏右侧空位上的查找栏。
//!
//! 匹配算在全文源码上（`search` 模块），预览和编辑两种模式共用一份结果；高亮由渲染层完成，
//! 这里只管输入框、上一处 / 下一处导航，以及把当前项滚进视野。

use gpui::{
    div, px, AppContext as _, Context, InteractiveElement as _, IntoElement, ListOffset, ParentElement as _, SharedString,
    Styled as _, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Enter, Escape, Input, InputEvent, InputState};
use gpui_component::{Disableable as _, IconName, Selectable as _, Sizable as _};
use typemark::render::{Selection, TextMap};
use typemark::search::Matches;
use typemark::tr;

use crate::{Find, FindNext, FindPrev, Viewer};

/// 预览模式下把当前项滚进视野最多等的帧数：滚到所在块算一帧，块排好版后下一帧才对得到行。
const REVEAL_STEPS: u8 = 3;

/// 选中的文字最多这么长才拿来当查找词。
const SEED_LIMIT: usize = 200;

/// 查找栏开着时的状态。
pub struct FindState {
    /// 查找词输入框。
    pub input: gpui::Entity<InputState>,
    /// 全文源码里的匹配（字节区间）。
    pub matches: Matches,
    /// 当前项在 `matches` 里的下标。
    pub current: Option<usize>,
    /// 打开查找栏时的位置（光标或视口顶端所在的源码字节）：从这里往后取第一处。
    origin: usize,
    pub case_sensitive: bool,
}

impl Viewer {
    /// Ctrl+F：打开查找栏，有选中的文字就拿它当查找词。
    pub(super) fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.show_find(window, cx, true);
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
            let case_sensitive = self.find_case_sensitive;
            self.find = Some(FindState { input, matches: Matches::default(), current: None, origin, case_sensitive });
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
    pub(super) fn run_find(&mut self, keep: Option<usize>, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else { return };
        let query = find.input.read(cx).value().to_string();
        // 改查找词时当前项尽量停在原来那一处附近，视图不乱跳
        let keep = keep.or_else(|| find.current.and_then(|i| find.matches.range(i)).map(|r| r.start));
        find.matches = Matches::find(&self.buf.text, &query, find.case_sensitive);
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
            .map(|find| {
                find.case_sensitive = !find.case_sensitive;
                self.find_case_sensitive = find.case_sensitive;
                find.current.and_then(|i| find.matches.range(i)).map(|r| r.start)
            })
            .flatten();
        self.run_find(keep, cx);
        // 匹配集合变了:当前项重新滚进视野
        self.find_reveal = REVEAL_STEPS;
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            // 焦点还给编辑器,快捷键照常生效
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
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

    /// 查找栏：输入框 + 区分大小写 + 上一处 / 下一处 + 计数 + 关闭。回车 / Shift+回车 导航，Esc 关闭。
    pub(super) fn find_bar(&mut self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let find = self.find.as_ref()?;
        let t = &self.theme;
        let input = find.input.clone();
        let total = find.matches.len();
        let count = SharedString::from(match (total, find.current) {
            (0, _) if !self.last_query.is_empty() => tr!("无结果").to_string(),
            (0, _) => String::new(),
            (_, Some(i)) => format!("{}/{}", i + 1, total),
            (_, None) => format!("0/{total}"),
        });
        let (case_sensitive, has_matches) = (find.case_sensitive, total > 0);
        Some(
            div()
                .id("find-bar")
                .occlude()
                .key_context("TypemarkFind")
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
                // 输入框把回车放出来:交给这里做导航
                .on_action(cx.listener(|viewer, action: &Enter, window, cx| {
                    viewer.find_step(if action.shift { -1 } else { 1 }, window, cx)
                }))
                .on_action(cx.listener(|viewer, _: &Escape, window, cx| viewer.close_find(window, cx)))
                .child(
                    div().w(px(210.)).child(
                        Input::new(&input)
                            .small()
                            .suffix(
                                Button::new("find-case")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::CaseSensitive)
                                    .selected(case_sensitive)
                                    .on_click(cx.listener(|viewer, _, _, cx| viewer.find_toggle_case(cx))),
                            ),
                    ),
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
                // 计数或者"无结果"；英文比中文宽，跟着文字走
                .child(div().min_w(px(56.)).whitespace_nowrap().text_size(px(12.)).text_color(t.muted).child(count))
                .child(
                    Button::new("find-close")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Close)
                        .on_click(cx.listener(|viewer, _, window, cx| viewer.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }
}
