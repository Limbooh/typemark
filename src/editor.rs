//! 编辑缓冲区：纯文本的插入/删除/选区/撤销、回车时的列表/引用续行,以及 IME 需要的字节↔UTF-16 换算。
//! 只做数据操作,不含 UI;UI(光标绘制、键盘、IME 接线)在 main.rs。

use std::ops::Range;
use std::sync::Arc;

/// 一次编辑:把 [start, start + removed.len()) 的文本替换成 inserted。
/// 撤销栈存的是它而不是全文快照,内存只和编辑量有关。
#[derive(Debug, Clone, PartialEq)]
pub struct EditOp {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
}

impl EditOp {
    /// 应用之后,被替换区域在全文里的范围。
    pub fn after(&self) -> Range<usize> {
        self.start..self.start + self.inserted.len()
    }

    /// 方向相反的同一次编辑(撤销它要做的事)。
    pub fn inverse(&self) -> Self {
        Self { start: self.start, removed: self.inserted.clone(), inserted: self.removed.clone() }
    }
}

/// 回车的行为。普通文字另起一段(空一行,渲染时才是两个段落,单个换行只会被当成段内软换行);
/// 列表项/引用行里重复行首标记,标记后面是空的就删掉标记并在后面空一行(退出列表/引用);
/// 代码块、表格这类逐行原样的块里只插入一个换行。
#[derive(Debug, Clone, PartialEq)]
pub enum Newline {
    Plain,
    Paragraph,
    Repeat(String),
    Exit,
}

/// 退格/向前删在行首、行尾时的行为,见 [`backspace_kind`] / [`delete_kind`]。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Erase {
    /// 没有特殊情况:删掉选区,或删光标前(后)一个字符。
    Char,
    /// 去掉行首的缩进加列表/引用标记(值为这段的字节长度),这一行变成普通文字。
    Marker(usize),
    /// 光标在空行分隔处:删掉这几个换行符,把前后两块直接接起来。
    Join(usize),
}

/// 一串可以并成一步撤销的编辑。按种类区分:打字、退格、向前删。
#[derive(Debug, Clone, Copy, PartialEq)]
enum Group {
    Typing,
    Backspacing,
    Deleting,
}

/// 全文源码,共享只读:渲染层与按块解析各拿一份句柄(克隆是 O(1)),改文字时整体重建。
/// 上一帧留在事件闭包里的旧句柄仍指着旧文本,不会读到半新半旧的全文;只有缓冲自己
/// 持有时才原地改,和普通 `String` 一样省。
#[derive(Clone, Default)]
pub struct SharedText(Arc<String>);

impl SharedText {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn splice(&mut self, a: usize, b: usize, s: &str) {
        if let Some(text) = Arc::get_mut(&mut self.0) {
            text.replace_range(a..b, s);
            return;
        }
        let old = self.0.as_str();
        let mut new = String::with_capacity(old.len() - (b - a) + s.len());
        new.push_str(&old[..a]);
        new.push_str(s);
        new.push_str(&old[b..]);
        self.0 = Arc::new(new);
    }
}

impl std::ops::Deref for SharedText {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Debug for SharedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::fmt::Display for SharedText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self)
    }
}

impl From<String> for SharedText {
    fn from(text: String) -> Self {
        Self(Arc::new(text))
    }
}

impl From<&str> for SharedText {
    fn from(text: &str) -> Self {
        Self::from(text.to_string())
    }
}

impl PartialEq for SharedText {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<&str> for SharedText {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for SharedText {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

/// 编辑缓冲:全文 + 光标(字节偏移,始终落在字符边界) + 选区锚点 + 撤销栈。
#[derive(Debug, Clone)]
pub struct EditorBuf {
    pub text: SharedText,
    /// 全文字符数(随编辑增减,不逐键重数)。
    chars: usize,
    /// 文本版本号:每改一次加一,拿它判断派生数据(脏标记、共享句柄)过没过期。
    version: u64,
    pub cursor: usize,
    /// 选区锚点(拖选/Shift 移动的起点);None 表示没有选区。
    pub anchor: Option<usize>,
    undo: Vec<EditOp>,
    redo: Vec<EditOp>,
    /// 上一步编辑所属的连续输入组:种类 + 组的衔接位置。光标一动就作废。
    group: Option<(Group, usize)>,
    /// 输入法组字中:预编辑文本(还没上屏的拼音/候选)在全文里的范围。
    marked: Option<Range<usize>>,
    /// 撤销栈顶是当前这次组字的那一步(预编辑的每次更新改写它,不另开一步)。
    composing: bool,
    /// 敲出新围栏时是否自动补上闭合围栏(用户可关)。
    pub fence_autoclose: bool,
}

impl Default for EditorBuf {
    fn default() -> Self {
        Self {
            text: SharedText::default(),
            chars: 0,
            version: 0,
            cursor: 0,
            anchor: None,
            undo: Vec::new(),
            redo: Vec::new(),
            group: None,
            marked: None,
            composing: false,
            fence_autoclose: true,
        }
    }
}

const UNDO_LIMIT: usize = 500;

impl EditorBuf {
    pub fn new(text: String) -> Self {
        let chars = text.chars().count();
        Self { text: SharedText::from(text), chars, ..Self::default() }
    }

    /// 全文字符数(状态栏统计用)。
    pub fn char_count(&self) -> usize {
        self.chars
    }

    /// 文本版本号:文字每变一次加一,没变过就一直是 0。
    pub fn version(&self) -> u64 {
        self.version
    }

    /// 改文字的唯一入口:全文、字符数、版本号一起更新。
    fn rewrite(&mut self, a: usize, b: usize, s: &str) {
        self.chars = (self.chars + s.chars().count()).saturating_sub(self.text[a..b].chars().count());
        self.version += 1;
        self.text.splice(a, b, s);
    }

    /// 选区范围(光标与锚点之间,起点 ≤ 终点),无选区返回 None。
    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        Some((anchor.min(self.cursor), anchor.max(self.cursor)))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|(a, b)| &self.text[a..b])
    }

    /// 移动光标。`extend` 为 false 时清掉选区;为 true 时以原光标为锚点扩展选区。
    pub fn set_cursor(&mut self, at: usize, extend: bool) {
        let at = clamp_char_boundary(&self.text, at);
        if !extend {
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
        self.cursor = at;
        self.group = None;
        self.end_composition();
    }

    pub fn select(&mut self, a: usize, b: usize) {
        self.anchor = Some(clamp_char_boundary(&self.text, a));
        self.cursor = clamp_char_boundary(&self.text, b);
        self.group = None;
        self.end_composition();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn select_all(&mut self) {
        self.anchor = Some(0);
        self.cursor = self.text.len();
        self.group = None;
        self.end_composition();
    }

    /// 把 [a, b) 替换成 s,光标落到新文本之后,选区清空。粘贴、替换选区、程序化改写都走这里。
    pub fn replace_range(&mut self, a: usize, b: usize, s: &str) -> EditOp {
        self.apply(a, b, s, None)
    }

    /// 替换选区;没有选区时在光标处插入(IME 上屏、粘贴、普通输入都走这里)。
    pub fn insert(&mut self, s: &str) -> Option<EditOp> {
        if s.is_empty() {
            return None;
        }
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        let typing = (a == b && !s.contains('\n')).then_some(Group::Typing);
        Some(self.apply(a, b, s, typing))
    }

    /// 普通输入:替换选区或在光标处插入;敲出新围栏时顺手补上闭合围栏。
    /// 返回的编辑连补进来的闭合围栏一起算(撤销时一起退掉)。
    pub fn type_text(&mut self, s: &str) -> Option<EditOp> {
        let op = self.insert(s)?;
        Some(match self.fence_autoclose.then(|| self.close_fence()).flatten() {
            Some(end) => EditOp { inserted: self.text[op.start..end].to_string(), ..op },
            None => op,
        })
    }

    /// 光标停在刚敲完的围栏开头时补上闭合围栏(见 [`fence_to_close`]),返回补入部分的末尾。
    /// 补进来的文字并进刚才那一步输入的撤销;光标留在开围栏之后,语言名可以接着敲。
    fn close_fence(&mut self) -> Option<usize> {
        let closing = fence_to_close(&self.text, self.cursor)?;
        let at = self.cursor;
        let op = self.splice(at, at, &closing);
        match self.undo.last_mut() {
            Some(last) if last.after().end == at => last.inserted.push_str(&closing),
            _ => {
                self.undo.push(op);
                self.trim_undo();
            }
        }
        self.cursor = at;
        self.group = None;
        Some(at + closing.len())
    }

    /// 回车。`kind` 见 [`newline_kind`]。
    pub fn newline(&mut self, kind: &Newline) -> Option<EditOp> {
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        match kind {
            Newline::Plain => Some(self.apply(a, b, "\n", None)),
            Newline::Paragraph => Some(self.apply(a, b, "\n\n", None)),
            Newline::Repeat(prefix) => Some(self.apply(a, b, &format!("\n{prefix}"), None)),
            // 整行只有缩进和标记:删掉它们并留一个空行。不多留这一行的话,接着输入的文字
            // 紧跟在列表项/引用行后面,会被 Markdown 当成上一块的延续
            Newline::Exit => Some(self.apply(line_range(&self.text, a).start, b, "\n", None)),
        }
    }

    /// 退格/向前删。`kind` 由 [`backspace_kind`] / [`delete_kind`] 按光标位置给出(调用方知道光标所在的是哪类块)。
    pub fn erase(&mut self, kind: Erase, backward: bool) -> Option<EditOp> {
        match kind {
            Erase::Char => {
                if backward { self.backspace() } else { self.delete() }
            }
            // 调用方保证光标就在行首
            Erase::Marker(len) => Some(self.apply(self.cursor, self.cursor + len, "", None)),
            Erase::Join(n) => {
                let (a, b) = if backward { (self.cursor - n, self.cursor) } else { (self.cursor, self.cursor + n) };
                Some(self.apply(a, b, "", None))
            }
        }
    }

    /// 删除 [a, b):调用方给的是一次退格/向前删的范围(可以不止一个字符,比如 `\|` 当一个字),
    /// 并入连续删除的撤销组。空范围返回 None。
    pub fn erase_range(&mut self, a: usize, b: usize, backward: bool) -> Option<EditOp> {
        let group = if backward { Group::Backspacing } else { Group::Deleting };
        (a < b).then(|| self.apply(a, b, "", Some(group)))
    }

    /// 删除选区;没有选区返回 None。
    pub fn delete_selection(&mut self) -> Option<EditOp> {
        self.selection().map(|(a, b)| self.apply(a, b, "", None))
    }

    /// 删除选区,或删除光标前一个字符。没有可删的内容返回 None。
    pub fn backspace(&mut self) -> Option<EditOp> {
        match self.selection() {
            Some((a, b)) => Some(self.apply(a, b, "", None)),
            None => {
                let start = prev_char_boundary(&self.text, self.cursor);
                (start != self.cursor)
                    .then(|| self.apply(start, self.cursor, "", Some(Group::Backspacing)))
            }
        }
    }

    /// 删除选区,或删除光标后一个字符。没有可删的内容返回 None。
    pub fn delete(&mut self) -> Option<EditOp> {
        match self.selection() {
            Some((a, b)) => Some(self.apply(a, b, "", None)),
            None => {
                let end = next_char_boundary(&self.text, self.cursor);
                (end != self.cursor).then(|| self.apply(self.cursor, end, "", Some(Group::Deleting)))
            }
        }
    }

    /// 删除选区,或向后删到上一个词边界。
    pub fn delete_word_backward(&mut self) -> Option<EditOp> {
        match self.selection() {
            Some((a, b)) => Some(self.apply(a, b, "", None)),
            None => {
                let start = prev_word_boundary(&self.text, self.cursor);
                (start != self.cursor).then(|| self.apply(start, self.cursor, "", None))
            }
        }
    }

    /// 删除选区,或向前删到下一个词边界。
    pub fn delete_word_forward(&mut self) -> Option<EditOp> {
        match self.selection() {
            Some((a, b)) => Some(self.apply(a, b, "", None)),
            None => {
                let end = next_word_boundary(&self.text, self.cursor);
                (end != self.cursor).then(|| self.apply(self.cursor, end, "", None))
            }
        }
    }

    fn apply(&mut self, a: usize, b: usize, s: &str, group: Option<Group>) -> EditOp {
        let op = self.splice(a, b, s);
        self.end_composition();
        self.push_grouped(op.clone(), group);
        op
    }

    /// 只改文本、光标和重做栈,不碰撤销栈。
    fn splice(&mut self, a: usize, b: usize, s: &str) -> EditOp {
        let (a, b) = (clamp_char_boundary(&self.text, a), clamp_char_boundary(&self.text, b));
        let (a, b) = (a.min(b), a.max(b));
        let removed = self.text[a..b].to_string();
        self.rewrite(a, b, s);
        self.cursor = a + s.len();
        self.anchor = None;
        self.redo.clear();
        self.marked = None;
        EditOp { start: a, removed, inserted: s.to_string() }
    }

    /// 把若干互不重叠、按起点升序的区间一次替换掉（查找的"全部替换"）：整段算一步撤销，
    /// 光标落在最后一个替换的新文本之后。`replace` 按区间给出替换文本
    /// （正则模式在那里展开捕获组）。区间为空返回 None。
    pub fn replace_ranges(
        &mut self,
        ranges: &[Range<usize>],
        mut replace: impl FnMut(&Range<usize>, &str) -> String,
    ) -> Option<EditOp> {
        let start = ranges.first()?.start;
        let end = ranges[ranges.len() - 1].end.max(start);
        let mut inserted = String::with_capacity(end - start);
        let mut at = start;
        for range in ranges {
            inserted.push_str(&self.text[at..range.start]);
            inserted.push_str(&replace(range, &self.text[range.clone()]));
            at = range.end;
        }
        inserted.push_str(&self.text[at..end]);
        Some(self.apply(start, end, &inserted, None))
    }

    fn end_composition(&mut self) {
        self.marked = None;
        self.composing = false;
    }

    /// 输入法组字中:预编辑文本的范围;不在组字时为 None。
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// 输入法更新预编辑文本:替换当前预编辑(组字刚开始时替换选区),新文本成为预编辑。
    /// 一次组字只占撤销栈的一步,之后的更新改写那一步。返回这次实际发生的替换。
    pub fn set_marked_text(&mut self, s: &str) -> Option<EditOp> {
        if s.is_empty() && self.marked.is_none() {
            return None;
        }
        let (a, b) = match self.marked.clone() {
            Some(r) => (r.start, r.end),
            None => self.selection().unwrap_or((self.cursor, self.cursor)),
        };
        self.set_marked_range(a, b, s)
    }

    /// 同 [`Self::set_marked_text`],但要替换的范围由调用方给出。
    pub fn set_marked_range(&mut self, a: usize, b: usize, s: &str) -> Option<EditOp> {
        let op = self.splice(a, b, s);
        self.group = None;
        // 替换的不是当前预编辑:上一次组字到此为止,这次另开一步
        if self.composing && self.undo.last().is_some_and(|last| last.start != op.start) {
            self.composing = false;
        }
        if self.composing {
            if let Some(last) = self.undo.last_mut() {
                last.inserted = s.to_string();
            }
        } else {
            self.undo.push(op.clone());
            self.trim_undo();
        }
        self.composing = true;
        self.marked = (!s.is_empty()).then_some(op.after());
        Some(op)
    }

    /// 预编辑文字留在文里当普通文字,组字结束。
    pub fn unmark_text(&mut self) {
        self.composing = false;
        self.marked = None;
    }

    /// 输入法收回预编辑、没有上屏(组字取消)。这一步撤销里没剩下内容就整步去掉。
    pub fn clear_marked_text(&mut self) -> Option<EditOp> {
        let op = self.set_marked_text("");
        self.end_composition();
        if self.undo.last().is_some_and(|op| op.inserted.is_empty() && op.removed.is_empty()) {
            self.undo.pop();
        }
        op
    }

    /// 输入法上屏:预编辑换成定稿文字,组字结束。定稿并入这次组字的那一步撤销。
    /// 没有在组字时等同普通输入。
    pub fn commit_text(&mut self, s: &str) -> Option<EditOp> {
        if s.is_empty() {
            return self.clear_marked_text();
        }
        if !self.composing {
            return self.type_text(s);
        }
        let (a, b) = self.marked.clone().map_or((self.cursor, self.cursor), |r| (r.start, r.end));
        let op = self.splice(a, b, s);
        // 撤销栈顶是这次组字:把预编辑换成定稿;没替换掉原文时,后面接着打字并进同一步
        let keeps_typing = match self.undo.last_mut() {
            Some(last) => {
                last.inserted = s.to_string();
                last.removed.is_empty() && !s.contains('\n')
            }
            None => false,
        };
        self.composing = false;
        self.group = keeps_typing.then_some((Group::Typing, self.cursor));
        Some(op)
    }

    /// 把一次编辑放进撤销栈。与上一步同类且首尾相接的编辑并进去(Ctrl+Z 一次退掉一串)。
    fn push_grouped(&mut self, op: EditOp, hint: Option<Group>) {
        // 跨行的编辑(回车、删掉换行)自成一步
        let group = match hint {
            Some(Group::Typing) if op.removed.is_empty() => Some(Group::Typing),
            Some(kind @ (Group::Backspacing | Group::Deleting)) if op.inserted.is_empty() => Some(kind),
            _ => None,
        };
        if op.removed.contains('\n') || op.inserted.contains('\n') {
            self.group = None;
            self.undo.push(op.clone());
            self.trim_undo();
            return;
        }
        let merged = match (group, self.group, self.undo.last_mut()) {
            (Some(Group::Typing), Some((Group::Typing, at)), Some(prev)) if op.start == at => {
                prev.inserted.push_str(&op.inserted);
                true
            }
            (Some(Group::Backspacing), Some((Group::Backspacing, at)), Some(prev))
                if op.start + op.removed.len() == at =>
            {
                prev.removed.insert_str(0, &op.removed);
                prev.start = op.start;
                true
            }
            (Some(Group::Deleting), Some((Group::Deleting, at)), Some(prev)) if op.start == at => {
                prev.removed.push_str(&op.removed);
                true
            }
            _ => false,
        };
        if !merged {
            self.undo.push(op.clone());
            self.trim_undo();
        }
        // 衔接位置:打字接在上一步的末尾(光标处);删除接在上一步被删文本的起点
        self.group = group.map(|kind| (kind, if kind == Group::Typing { self.cursor } else { op.start }));
    }

    fn trim_undo(&mut self) {
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }

    /// 撤销一步,返回这次撤销实际造成的编辑(即原操作的逆)。没有可撤销的返回 None。
    pub fn undo(&mut self) -> Option<EditOp> {
        let op = self.undo.pop()?;
        let inverse = op.inverse();
        self.rewrite(op.after().start, op.after().end, &op.removed);
        self.cursor = op.start + op.removed.len();
        self.anchor = None;
        self.redo.push(op);
        self.group = None;
        self.end_composition();
        Some(inverse)
    }

    /// 重做一步,返回这次重做实际造成的编辑。
    pub fn redo(&mut self) -> Option<EditOp> {
        let op = self.redo.pop()?;
        self.rewrite(op.start, op.start + op.removed.len(), &op.inserted);
        self.cursor = op.start + op.inserted.len();
        self.anchor = None;
        self.undo.push(op.clone());
        self.group = None;
        self.end_composition();
        Some(op)
    }

    /// 光标所在硬行的范围(不含行尾换行符)。
    pub fn line_range(&self) -> Range<usize> {
        line_range(&self.text, self.cursor)
    }
}

// ──────────────────── 行与词(纯函数,供键盘导航用) ────────────────────

fn char_at(text: &str, ix: usize) -> Option<char> {
    text.get(ix..).and_then(|s| s.chars().next())
}

fn char_before(text: &str, ix: usize) -> Option<char> {
    text.get(..ix).and_then(|s| s.chars().next_back())
}

/// 0 空白 / 1 词字符 / 2 其它标点。
fn char_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if is_word_char(c) {
        1
    } else {
        2
    }
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// 行首的列表/引用标记:返回 (标记连同其后空白结束的字节位置, 续行时要重复的前缀)。
/// 无序列表重复同一个符号,有序列表序号加一,引用重复 `>`;任务列表重复未勾选的方括号。
pub fn line_marker(line: &str) -> Option<(usize, String)> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];
    if let Some(after) = rest.strip_prefix('>') {
        let pad = after.len() - after.trim_start_matches(' ').len();
        return Some((indent_len + 1 + pad, format!("{indent}> ")));
    }
    let (marker_len, bullet) = match rest.as_bytes().first()? {
        b'-' | b'*' | b'+' => (1, rest[..1].to_string()),
        b'0'..=b'9' => {
            let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let sep = match rest.as_bytes().get(digits)? {
                b'.' => ".",
                b')' => ")",
                _ => return None,
            };
            let n: u64 = rest[..digits].parse().ok()?;
            (digits + 1, format!("{}{sep}", n + 1))
        }
        _ => return None,
    };
    let after = &rest[marker_len..];
    // 标记后至少要有一个空白(单独的 "-" 是分隔线)
    let pad = after.len() - after.trim_start_matches([' ', '\t']).len();
    if pad == 0 {
        return None;
    }
    let body = after.trim_start_matches([' ', '\t']);
    let task = if body.starts_with("[ ] ") || body.starts_with("[x] ") || body.starts_with("[X] ") { "[ ] " } else { "" };
    Some((indent_len + marker_len + pad, format!("{indent}{bullet} {task}")))
}

/// 光标(行内字节位置 `col`)所在行按回车时的行为。
pub fn newline_kind(line: &str, col: usize) -> Newline {
    let Some((marker_end, prefix)) = line_marker(line) else {
        return Newline::Paragraph;
    };
    // 光标还在标记里面:当成普通换行
    if col < marker_end {
        return Newline::Plain;
    }
    // 标记后面没有内容(任务项的方括号不算内容):再按回车就是退出
    let body = line[marker_end..].trim_start();
    let body = ["[ ] ", "[x] ", "[X] "].iter().find_map(|task| body.strip_prefix(task)).unwrap_or(body);
    if col >= line.len() && body.trim().is_empty() {
        Newline::Exit
    } else {
        Newline::Repeat(prefix)
    }
}

/// 退格的行为。`structured` 为 false(代码块、表格)或有选区时只看字符;
/// 普通文字里光标在行首时:列表/引用行先去掉标记,空行分隔处直接并进上一块。
pub fn backspace_kind(text: &str, cursor: usize, structured: bool) -> Erase {
    if !structured || cursor == 0 {
        return Erase::Char;
    }
    let line = line_range(text, cursor);
    if cursor != line.start {
        return Erase::Char;
    }
    let line_text = &text[line.clone()];
    if let Some((marker_end, _)) = line_marker(line_text) {
        return Erase::Marker(marker_end);
    }
    match text.get(cursor - 2..cursor) {
        // 当前行自己开头一个新块(标题、围栏…)时只删一个换行,别把标记粘到上一段末尾
        Some("\n\n") if !starts_block(line_text) => Erase::Join(2),
        _ => Erase::Char,
    }
}

/// 向前删的行为。光标在行尾且后面是空行分隔时,把下一段直接接上来;
/// 当前行是标题之类不能接内容的行,或者后面那行自己能开头一个新块(标题/列表/围栏…)时只删一个换行。
pub fn delete_kind(text: &str, cursor: usize, structured: bool) -> Erase {
    let line = line_range(text, cursor);
    if !structured || cursor != line.end || text.get(cursor..cursor + 2) != Some("\n\n") {
        return Erase::Char;
    }
    let current = &text[line];
    let can_take_text = line_marker(current).is_some() || !starts_block(current);
    let next = text[cursor + 2..].lines().find(|l| !l.trim().is_empty());
    match next {
        Some(next) if can_take_text && !starts_block(next) => Erase::Join(2),
        _ => Erase::Char,
    }
}

/// 这一行能不能自己开头一个新块:ATX 标题、分隔线、围栏、列表/引用、表格行、缩进代码。
fn starts_block(line: &str) -> bool {
    if line_marker(line).is_some() {
        return true;
    }
    let t = line.trim_start();
    if t.starts_with("```") || t.starts_with("~~~") || t.starts_with('|') {
        return true;
    }
    let indent = line.len() - t.len();
    if indent >= 4 || line.starts_with('\t') {
        return true;
    }
    let hashes = t.len() - t.trim_start_matches('#').len();
    if (1..=6).contains(&hashes) && t[hashes..].starts_with([' ', '\t']) {
        return true;
    }
    match t.chars().filter(|c| !c.is_whitespace()).collect::<Vec<_>>().as_slice() {
        [c, rest @ ..] if rest.iter().all(|x| x == c) && rest.len() >= 2 => matches!(c, '-' | '*' | '_'),
        _ => false,
    }
}

/// 一行是不是代码围栏:行首最多 3 个空格,后面是至少 3 个连续的反引号或波浪号
/// (反引号围栏的后面不能再有反引号)。返回 (缩进字节数, 围栏字符, 连续个数, 围栏后面是否还有文字)。
fn fence(line: &str) -> Option<(usize, char, usize, bool)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let c = rest.chars().next()?;
    if c != '`' && c != '~' {
        return None;
    }
    let n = rest.chars().take_while(|x| *x == c).count();
    if indent > 3 || n < 3 || (c == '`' && rest[n..].contains('`')) {
        return None;
    }
    Some((indent, c, n, !rest[n..].trim().is_empty()))
}

/// `from` 是某一行的起点:它前面有没有开了还没闭合的围栏,盖住了这一行。
fn inside_fence(text: &str, from: usize) -> bool {
    let mut open: Option<(char, usize)> = None;
    for line in text[..from].split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match (fence(line), open) {
            (Some((_, c, n, _)), None) => open = Some((c, n)),
            (Some((_, c, n, false)), Some((oc, on))) if c == oc && n >= on => open = None,
            _ => {}
        }
    }
    open.is_some()
}

/// `from` 是某一行的起点:后面有没有一行能闭合 `c` × `n` 这个围栏。
fn fence_closes_after(text: &str, from: usize, c: char, n: usize) -> bool {
    text[from..]
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .any(|line| matches!(fence(line), Some((_, oc, on, false)) if oc == c && on >= n))
}

/// 刚敲完一个围栏的开头(``` 或 ~~~),光标紧跟在围栏后面:给出要补在光标处的闭合围栏,
/// 不需要补返回 None。不补的话,后面的内容全被吞进代码块。已经在围栏里时敲的围栏是用来闭合的、
/// 后面已经有闭合围栏的,都不补。围栏后面还跟着同一行的文字时,闭合围栏隔在文字前面(文字不被吞进去)。
pub fn fence_to_close(text: &str, cursor: usize) -> Option<String> {
    let line = line_range(text, cursor);
    let raw = &text[line.clone()];
    let body = raw.strip_suffix('\r').unwrap_or(raw);
    let (indent, c, n, trailing) = fence(body)?;
    if cursor != line.start + indent + n || inside_fence(text, line.start) {
        return None;
    }
    if fence_closes_after(text, (line.end + 1).min(text.len()), c, n) {
        return None;
    }
    let closing = format!("{}{}", " ".repeat(indent), c.to_string().repeat(n));
    Some(if trailing { format!("\n{closing}\n\n") } else { format!("\n{closing}") })
}

/// 退格碰到一对空的围栏(开头 ```、中间只有空行、结尾 ```,刚自动补上或刚插入、还没写内容):删掉其中一个
/// 字符,闭合围栏就没处配对了,要连它一起删。光标在开头围栏的行尾、中间的空行上或闭合围栏的行首都算。
/// 返回一起删掉的范围;不是这种情况返回 None。
pub fn fence_pair_to_erase(text: &str, cursor: usize) -> Option<Range<usize>> {
    let body = |line: &Range<usize>| text[line.clone()].strip_suffix('\r').unwrap_or(&text[line.clone()]);
    let here = line_range(text, cursor);
    // 开头围栏:光标这一行(光标在围栏末尾),或者光标在空行、闭合围栏上时往上越过空行的那一行
    let open = match fence(body(&here)) {
        Some((indent, _, n, false)) if cursor == here.start + indent + n => here,
        _ => {
            let mut at = here.start;
            loop {
                let prev = line_range(text, at.checked_sub(1)?);
                if !body(&prev).trim().is_empty() {
                    break prev;
                }
                at = prev.start;
            }
        }
    };
    let (indent, n) = match fence(body(&open)) {
        Some((indent, _, n, false)) => (indent, n),
        _ => return None,
    };
    let first = open.start + indent..open.start + indent + n;
    // 开头围栏后面只能有空行,然后是一行一模一样的围栏
    let mut at = open.end + 1;
    let close = loop {
        let line = line_range(text, at);
        if !body(&line).trim().is_empty() {
            break line;
        }
        at = line.end.checked_add(1).filter(|end| *end < text.len())?;
    };
    (body(&close) == body(&open) && cursor >= first.end && cursor <= close.start).then_some(first.end - 1..close.end)
}

/// 某个字节所在硬行的范围(不含行尾换行符);字节越界时钳到文本末尾。
pub fn line_range(text: &str, byte: usize) -> Range<usize> {
    let byte = clamp_char_boundary(text, byte);
    let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    let end = text[byte..].find('\n').map_or(text.len(), |i| byte + i);
    start..end
}

/// 字节偏移 → (行号, 字符列)。
pub fn line_col_at_byte(text: &str, byte: usize) -> (usize, usize) {
    let byte = clamp_char_boundary(text, byte);
    let before = &text[..byte];
    let line = before.matches('\n').count();
    let col = match before.rfind('\n') {
        Some(nl) => before[nl + 1..].chars().count(),
        None => before.chars().count(),
    };
    (line, col)
}

/// 第 `line` 行的起点字节(行号越界时钳到末尾)。
pub fn line_start(text: &str, line: usize) -> usize {
    if line == 0 {
        return 0;
    }
    text.match_indices('\n').nth(line - 1).map_or(text.len(), |(i, _)| i + 1)
}

pub fn hard_line_count(text: &str) -> usize {
    text.matches('\n').count() + 1
}

/// 从 `byte` 往后的下一个词边界:先走完光标处的词,再跳过空白,停在下一个词的开头。
pub fn next_word_boundary(text: &str, byte: usize) -> usize {
    let mut ix = clamp_char_boundary(text, byte);
    if let Some(c) = char_at(text, ix) {
        let class = char_class(c);
        while let Some(c) = char_at(text, ix) {
            if char_class(c) != class {
                break;
            }
            ix += c.len_utf8();
        }
    }
    while let Some(c) = char_at(text, ix) {
        if !c.is_whitespace() {
            break;
        }
        ix += c.len_utf8();
    }
    ix
}

/// 从 `byte` 往前的上一个词边界:先跳过光标前的空白,再走完前面那个词,停在它的开头。
pub fn prev_word_boundary(text: &str, byte: usize) -> usize {
    let mut ix = clamp_char_boundary(text, byte);
    while let Some(c) = char_before(text, ix) {
        if !c.is_whitespace() {
            break;
        }
        ix -= c.len_utf8();
    }
    if let Some(c) = char_before(text, ix) {
        let class = char_class(c);
        while let Some(c) = char_before(text, ix) {
            if char_class(c) != class {
                break;
            }
            ix -= c.len_utf8();
        }
    }
    ix
}

/// `byte` 处的词的范围:落在词字符上取整段连续词字符(中文连续串算一个词);
/// 落在标点上取那一个标点;落在空白或文本末尾返回空范围。双击选词用。
pub fn word_range(text: &str, byte: usize) -> Range<usize> {
    let byte = clamp_char_boundary(text, byte);
    let Some(c) = char_at(text, byte) else {
        return byte..byte;
    };
    if c.is_whitespace() {
        return byte..byte;
    }
    if !is_word_char(c) {
        return byte..byte + c.len_utf8();
    }
    let start = prev_word_boundary(text, next_char_boundary(text, byte));
    let mut end = byte;
    while let Some(c) = char_at(text, end) {
        if !is_word_char(c) {
            break;
        }
        end += c.len_utf8();
    }
    start..end
}

pub fn clamp_char_boundary(text: &str, mut ix: usize) -> usize {
    ix = ix.min(text.len());
    while ix > 0 && !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

/// ix 的前一个字符边界(ix 本身是边界时返回的是再前一个)。
pub fn prev_char_boundary(text: &str, mut ix: usize) -> usize {
    ix = (ix.saturating_sub(1)).min(text.len());
    while ix > 0 && !text.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

/// ix 的后一个字符边界(ix 本身是边界时返回的是再后一个)。
pub fn next_char_boundary(text: &str, mut ix: usize) -> usize {
    ix = (ix + 1).min(text.len());
    while ix < text.len() && !text.is_char_boundary(ix) {
        ix += 1;
    }
    ix
}

/// 字节偏移 → UTF-16 偏移(IME 接口用 UTF-16 计数)。
pub fn utf16_len(text: &str, byte: usize) -> usize {
    text[..clamp_char_boundary(text, byte)].chars().map(|c| c.len_utf16()).sum()
}

/// UTF-16 偏移 → 字节偏移(取不超过该偏移的最大字符边界)。
pub fn byte_at_utf16(text: &str, mut units: usize) -> usize {
    let mut byte = 0;
    for c in text.chars() {
        let len = c.len_utf16();
        if units < len {
            break;
        }
        units -= len;
        byte += c.len_utf8();
    }
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_delete_and_selection() {
        let mut b = EditorBuf::new("hello".into());
        b.cursor = 5;
        b.insert(" 你好");
        assert_eq!(b.text, "hello 你好");
        assert_eq!(b.cursor, "hello 你好".len());

        // 选区删除
        b.anchor = Some("hello ".len());
        assert_eq!(b.selected_text(), Some("你好"));
        b.backspace();
        assert_eq!(b.text, "hello ");
        assert_eq!(b.cursor, "hello ".len());
        assert_eq!(b.anchor, None);

        // 无选区 backspace 退一个字符
        b.cursor = "hello".len();
        b.backspace();
        assert_eq!(b.text, "hell ");

        // delete 向前删
        let mut c = EditorBuf::new("ab".into());
        c.delete();
        assert_eq!(c.text, "b");
        assert_eq!(c.cursor, 0);
        // 文本末尾没有可向前删的
        c.cursor = 1;
        assert!(c.delete().is_none());
    }

    #[test]
    fn undo_redo_round_trip() {
        let mut b = EditorBuf::new("".into());
        b.insert("a");
        b.insert("b");
        assert_eq!(b.text, "ab");
        // 连续输入并成一步:一次撤销退掉整串
        b.undo();
        assert_eq!(b.text, "");
        assert_eq!(b.cursor, 0);
        b.redo();
        assert_eq!(b.text, "ab");
        assert_eq!(b.cursor, 2);
        b.undo();
        assert_eq!(b.text, "");
        assert!(b.undo().is_none());
        assert!(b.can_redo());
    }

    #[test]
    fn typing_after_cursor_move_is_a_new_undo_step() {
        let mut b = EditorBuf::new("".into());
        b.insert("ab");
        b.set_cursor(0, false);
        b.insert("X");
        assert_eq!(b.text, "Xab");
        b.undo();
        assert_eq!(b.text, "ab");
        assert_eq!(b.cursor, 0);
        b.undo();
        assert_eq!(b.text, "");
    }

    #[test]
    fn backspaces_merge_into_one_step() {
        let mut b = EditorBuf::new("abcd".into());
        b.cursor = 4;
        b.backspace();
        b.backspace();
        assert_eq!(b.text, "ab");
        let undone = b.undo().unwrap();
        assert_eq!(b.text, "abcd");
        assert_eq!((undone.start, undone.inserted.as_str()), (2, "cd"));
        // 重做一次退两个
        b.redo();
        assert_eq!(b.text, "ab");
        assert_eq!(b.cursor, 2);
    }

    #[test]
    fn forward_deletes_merge_but_do_not_mix_with_backspace() {
        let mut b = EditorBuf::new("abcd".into());
        b.delete();
        b.delete();
        assert_eq!(b.text, "cd");
        b.set_cursor(2, false);
        b.backspace();
        assert_eq!(b.text, "c");
        b.undo();
        assert_eq!(b.text, "cd");
        b.undo();
        assert_eq!(b.text, "abcd");
    }

    #[test]
    fn newline_breaks_the_typing_group() {
        let mut b = EditorBuf::new("".into());
        b.insert("ab");
        b.insert("\n");
        b.insert("c");
        b.undo();
        assert_eq!(b.text, "ab\n");
        b.undo();
        assert_eq!(b.text, "ab");
    }

    #[test]
    fn selecting_then_typing_replaces_selection() {
        let mut b = EditorBuf::new("hello world".into());
        b.select(0, 5);
        let op = b.insert("goodbye").unwrap();
        assert_eq!(b.text, "goodbye world");
        assert_eq!(b.cursor, 7);
        assert_eq!((op.start, op.removed.as_str(), op.inserted.as_str()), (0, "hello", "goodbye"));
        b.undo();
        assert_eq!(b.text, "hello world");
    }

    #[test]
    fn replace_ranges_is_one_undo_step() {
        let mut b = EditorBuf::new("one two three two".into());
        let m = crate::search::Matches::find(&b.text, "two", crate::search::Query::default()).unwrap();
        let op = b.replace_ranges(m.ranges(), |_, _| "2".to_string()).unwrap();
        assert_eq!(b.text, "one 2 three 2");
        assert_eq!(op.removed, "two three two");
        assert_eq!(b.cursor, "one 2 three 2".len());
        // 一步撤销退回原文,再一步重做
        b.undo();
        assert_eq!(b.text, "one two three two");
        b.redo();
        assert_eq!(b.text, "one 2 three 2");
        // 空表:没有编辑
        let mut c = EditorBuf::new("x".into());
        assert!(c.replace_ranges(&[], |_, _| String::new()).is_none());
    }

    #[test]
    fn word_deletion() {
        let mut b = EditorBuf::new("foo bar baz".into());
        b.cursor = 11;
        b.delete_word_backward();
        assert_eq!(b.text, "foo bar ");
        b.cursor = 0;
        b.delete_word_forward();
        assert_eq!(b.text, "bar ");
    }

    #[test]
    fn ime_composition_is_one_undo_step() {
        let mut b = EditorBuf::new("ab".into());
        b.set_cursor(1, false);
        assert_eq!(
            b.set_marked_text("x"),
            Some(EditOp { start: 1, removed: "".into(), inserted: "x".into() })
        );
        assert_eq!((b.text.as_str(), b.marked_range()), ("axb", Some(1..2)));
        // 预编辑的每次更新都替换上一版,不是追加
        b.set_marked_text("xi");
        assert_eq!(b.set_marked_text("xin").map(|op| op.removed), Some("xi".into()));
        assert_eq!((b.text.as_str(), b.marked_range()), ("axinb", Some(1..4)));
        assert_eq!(b.undo.len(), 1);
        // 上屏:预编辑换成定稿,组字结束,仍在同一步里
        b.commit_text("新");
        assert_eq!((b.text.as_str(), b.marked_range(), b.cursor), ("a新b", None, "a新".len()));
        assert_eq!(b.undo.len(), 1);
        // 紧接着的普通输入并进同一步
        b.insert("a");
        assert_eq!(b.text, "a新ab");
        assert_eq!(b.undo.len(), 1);
        b.undo();
        assert_eq!(b.text, "ab");
    }

    #[test]
    fn ime_composition_replaces_selection_and_can_be_cancelled() {
        let mut b = EditorBuf::new("abcd".into());
        b.select(1, 3);
        b.set_marked_text("n");
        assert_eq!(b.text, "and");
        // 取消组字:预编辑撤掉,只剩"选区被删"这一步
        b.clear_marked_text();
        assert_eq!((b.text.as_str(), b.marked_range()), ("ad", None));
        assert_eq!(b.undo.len(), 1);
        b.undo();
        assert_eq!(b.text, "abcd");
    }

    #[test]
    fn cancelled_composition_leaves_no_empty_undo_step() {
        let mut b = EditorBuf::new("ab".into());
        b.set_cursor(2, false);
        b.set_marked_text("x");
        b.clear_marked_text();
        assert_eq!(b.text, "ab");
        assert!(!b.can_undo());
        // 没在组字时:没有预编辑可清;上屏等同普通输入
        assert!(b.clear_marked_text().is_none());
        assert!(b.set_marked_text("").is_none());
        assert!(b.marked_range().is_none());
        b.commit_text("中");
        assert_eq!(b.text, "ab中");
        // 光标一动,组字状态作废
        b.set_marked_text("p");
        assert!(b.marked_range().is_some());
        b.set_cursor(0, false);
        assert!(b.marked_range().is_none());
    }

    #[test]
    fn newline_repeats_or_exits_list_and_quote_markers() {
        assert_eq!(newline_kind("2. 有序二", "2. 有序二".len()), Newline::Repeat("3. ".into()));
        assert_eq!(newline_kind("1) 一", 5), Newline::Repeat("2) ".into()));
        assert_eq!(newline_kind("- 项", 4), Newline::Repeat("- ".into()));
        assert_eq!(newline_kind("   - 嵌套", 9), Newline::Repeat("   - ".into()));
        assert_eq!(newline_kind("- [x] 做完的事", 12), Newline::Repeat("- [ ] ".into()));
        assert_eq!(newline_kind("> 引用", 7), Newline::Repeat("> ".into()));
        // 光标在行中间:后半行成为新的列表项
        assert_eq!(newline_kind("- 甲乙", 5), Newline::Repeat("- ".into()));
        // 标记后面是空的:退出
        assert_eq!(newline_kind("- ", 2), Newline::Exit);
        assert_eq!(newline_kind("  3. ", 5), Newline::Exit);
        assert_eq!(newline_kind(">", 1), Newline::Exit);
        // 空的任务项:方括号不算内容,同样退出;方括号后面还有字就续一个新的任务项
        assert_eq!(newline_kind("- [ ] ", 6), Newline::Exit);
        assert_eq!(newline_kind("- [x]  ", 7), Newline::Exit);
        assert_eq!(newline_kind("- [ ] 做完的事", 11), Newline::Repeat("- [ ] ".into()));
        // 光标还在标记里面:只换一行
        assert_eq!(newline_kind("- 项", 1), Newline::Plain);
        // 没有标记的行(普通文字、分隔线、缩进代码):空一行;代码块里只要一个换行由调用方按块类型决定
        assert_eq!(newline_kind("普通文字", 4), Newline::Paragraph);
        assert_eq!(newline_kind("---", 3), Newline::Paragraph);
        assert_eq!(newline_kind("    let x = 1;", 15), Newline::Paragraph);
        assert_eq!(newline_kind("", 0), Newline::Paragraph);

        let mut b = EditorBuf::new("1. 甲\n2. 乙\n后文".into());
        b.set_cursor("1. 甲".len(), false);
        b.newline(&newline_kind("1. 甲", "1. 甲".len()));
        assert_eq!(b.text, "1. 甲\n2. \n2. 乙\n后文");
        b.newline(&newline_kind("2. ", 3));
        assert_eq!(b.text, "1. 甲\n\n\n2. 乙\n后文");
    }

    #[test]
    fn enter_starts_a_new_paragraph_unless_in_raw_lines() {
        let mut b = EditorBuf::new("甲".into());
        b.set_cursor(b.text.len(), false);
        b.newline(&Newline::Paragraph);
        b.insert("乙");
        assert_eq!(b.text, "甲\n\n乙");

        // 段落中间回车:后半段成为新段落
        let mut m = EditorBuf::new("甲乙丙".into());
        m.set_cursor("甲乙".len(), false);
        m.newline(&Newline::Paragraph);
        assert_eq!(m.text, "甲乙\n\n丙");
        assert_eq!(m.cursor, "甲乙\n\n".len());

        let mut c = EditorBuf::new("fn a() {}".into());
        c.set_cursor(c.text.len(), false);
        c.newline(&Newline::Plain);
        c.insert("b");
        assert_eq!(c.text, "fn a() {}\nb");
    }

    #[test]
    fn exiting_a_marker_line_leaves_a_blank_line() {
        // 文档末尾的空列表项:退出后接着输入的是新段落,不会并进上一项
        let mut b = EditorBuf::new("- 甲\n- ".into());
        b.set_cursor(b.text.len(), false);
        b.newline(&newline_kind("- ", 2));
        assert_eq!(b.text, "- 甲\n\n");
        b.insert("乙");
        assert_eq!(b.text, "- 甲\n\n乙");

        // 引用的空行,后面还有别的块
        let mut q = EditorBuf::new("> 甲\n> \n\n后文".into());
        q.set_cursor("> 甲\n> ".len(), false);
        q.newline(&newline_kind("> ", 2));
        assert_eq!(q.text, "> 甲\n\n\n\n后文");
        q.insert("乙");
        assert_eq!(q.text, "> 甲\n\n乙\n\n后文");
    }

    #[test]
    fn backspace_and_delete_follow_block_structure() {
        // 段落行首、空行分隔处:并进上一块;段内软换行只删一个换行;代码块/表格里只看字符
        assert_eq!(backspace_kind("甲\n\n乙", 5, true), Erase::Join(2));
        assert_eq!(backspace_kind("甲\n乙", 4, true), Erase::Char);
        assert_eq!(backspace_kind("甲\n\n乙", 5, false), Erase::Char);
        assert_eq!(backspace_kind("甲\n\n乙", 6, true), Erase::Char);
        assert_eq!(backspace_kind("甲", 1, true), Erase::Char);
        // 列表/引用行首:去掉标记(连同缩进)
        assert_eq!(backspace_kind("甲\n\n- 项", 5, true), Erase::Marker(2));
        assert_eq!(backspace_kind("甲\n\n  - 项", 5, true), Erase::Marker(4));
        assert_eq!(backspace_kind("甲\n\n> 引", 5, true), Erase::Marker(2));
        assert_eq!(backspace_kind("甲\n\n10) 项", 5, true), Erase::Marker(4));
        assert_eq!(backspace_kind("甲\n\n- ", 5, true), Erase::Marker(2));
        assert_eq!(backspace_kind("甲\n\n# 标题", 5, true), Erase::Char);
        assert_eq!(backspace_kind("甲\n\n```", 5, true), Erase::Char);
        // 行尾向前删:下一段接上来;列表项/引用行也能接;后面是标题、列表、围栏、表格时不接
        assert_eq!(delete_kind("甲\n\n乙", 3, true), Erase::Join(2));
        assert_eq!(delete_kind("甲\n\n\n乙", 3, true), Erase::Join(2));
        assert_eq!(delete_kind("- 甲\n\n乙", 5, true), Erase::Join(2));
        assert_eq!(delete_kind("> 甲\n\n乙", 5, true), Erase::Join(2));
        assert_eq!(delete_kind("甲\n乙", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n乙", 3, false), Erase::Char);
        assert_eq!(delete_kind("甲\n\n乙", 2, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n# 标题", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n- 项", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n> 引", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n```rust\nlet x;\n```", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n| 列 |\n|---|", 3, true), Erase::Char);
        assert_eq!(delete_kind("甲\n\n---", 3, true), Erase::Char);
        assert_eq!(delete_kind("# 标题\n\n甲", "# 标题".len(), true), Erase::Char);
        assert_eq!(delete_kind("- 甲\n- 乙", 5, true), Erase::Char);

        let mut b = EditorBuf::new("甲\n\n乙".into());
        b.set_cursor(5, false);
        b.erase(backspace_kind(&b.text, b.cursor, true), true);
        assert_eq!((b.text.as_str(), b.cursor), ("甲乙", 3));

        let mut m = EditorBuf::new("甲\n\n  - 项".into());
        m.set_cursor(5, false);
        m.erase(backspace_kind(&m.text, m.cursor, true), true);
        assert_eq!((m.text.as_str(), m.cursor), ("甲\n\n项", 5));

        let mut d = EditorBuf::new("甲\n\n乙".into());
        d.set_cursor(3, false);
        d.erase(delete_kind(&d.text, d.cursor, true), false);
        assert_eq!((d.text.as_str(), d.cursor), ("甲乙", 3));

        // 空段落:退格并到上一段末尾,向前删并到下一段开头
        let mut p = EditorBuf::new("甲\n\n\n\n乙".into());
        p.set_cursor(5, false);
        p.erase(backspace_kind(&p.text, p.cursor, true), true);
        assert_eq!((p.text.as_str(), p.cursor), ("甲\n\n乙", 3));
        let mut p = EditorBuf::new("甲\n\n\n\n乙".into());
        p.set_cursor(5, false);
        p.erase(delete_kind(&p.text, p.cursor, true), false);
        assert_eq!((p.text.as_str(), p.cursor), ("甲\n\n乙", 5));
    }

    #[test]
    fn typing_a_fence_closes_it_and_undo_removes_both() {
        let mut b = EditorBuf::new("\n后面的段落".into());
        b.type_text("```");
        assert_eq!(b.text, "```\n```\n后面的段落");
        assert_eq!(b.cursor, 3);
        // 语言名接着敲在开围栏后面:不会再补一个闭合围栏
        b.type_text("rust");
        assert_eq!(b.text, "```rust\n```\n后面的段落");
        assert_eq!(b.cursor, 7);
        b.undo();
        assert_eq!(b.text, "```\n```\n后面的段落");
        // 连带补上的闭合围栏并进敲围栏的那一步撤销
        b.undo();
        assert_eq!(b.text, "\n后面的段落");
        assert_eq!(b.cursor, 0);
        b.redo();
        assert_eq!(b.text, "```\n```\n后面的段落");
    }

    #[test]
    fn fence_autoclose_can_be_turned_off() {
        let mut b = EditorBuf::new("\n后面的段落".into());
        b.fence_autoclose = false;
        b.type_text("```");
        assert_eq!(b.text, "```\n后面的段落");
        assert_eq!(b.cursor, 3);
    }

    #[test]
    fn fence_closing_follows_markdown_rules() {
        // 缩进、波浪号、更长的围栏:闭合围栏照着开头写
        let mut b = EditorBuf::new(String::new());
        b.type_text("  ~~~~");
        assert_eq!(b.text, "  ~~~~\n  ~~~~");
        assert_eq!(b.cursor, 6);
        // 围栏后面跟着同一行的文字:闭合围栏隔在前面,文字不被吞进代码块
        let mut b = EditorBuf::new("abc\ndef\n".into());
        b.cursor = 4;
        b.type_text("```");
        assert_eq!(b.text, "abc\n```\n```\n\ndef\n");
        assert_eq!(b.cursor, 7);
        // 已经在没闭合的围栏里:这时敲的围栏是用来闭合的
        let mut b = EditorBuf::new("```js\nfoo\n".into());
        b.cursor = b.text.len();
        b.type_text("```");
        assert_eq!(b.text, "```js\nfoo\n```");
        // 4 个空格缩进的是缩进代码块,不是围栏
        let mut b = EditorBuf::new("    ``".into());
        b.cursor = 6;
        b.type_text("`");
        assert_eq!(b.text, "    ```");
        // 反引号围栏的语言名里不能有反引号:那一行不算围栏,后面敲的才是开头
        let mut b = EditorBuf::new("```a`b\n".into());
        b.cursor = b.text.len();
        b.type_text("```");
        assert_eq!(b.text, "```a`b\n```\n```");
        // 文档后面已经有一行能闭合它:不再补
        let mut b = EditorBuf::new("x\n\n\nfoo\n```\n".into());
        b.cursor = 2;
        b.type_text("```");
        assert_eq!(b.text, "x\n```\n\nfoo\n```\n");
        // 换了选区来敲:补进来的闭合围栏并进同一步撤销,一步退回原样
        let mut b = EditorBuf::new("x".into());
        b.select(0, 1);
        b.type_text("```");
        assert_eq!(b.text, "```\n```");
        b.undo();
        assert_eq!(b.text, "x");
        // 粘贴进来一串文字,末尾正好是没闭合的围栏:同样补上,并进粘贴那一步
        let mut b = EditorBuf::new(String::new());
        b.type_text("标题\n```");
        assert_eq!(b.text, "标题\n```\n```");
        b.undo();
        assert_eq!(b.text, "");
    }

    #[test]
    fn backspace_removes_an_empty_fence_pair() {
        // 光标在开头围栏的行尾、闭合围栏的行首、中间的空行上,都算在这对空围栏里
        assert_eq!(fence_pair_to_erase("```\n```", 3), Some(2..7));
        assert_eq!(fence_pair_to_erase("```\n```", 4), Some(2..7));
        assert_eq!(fence_pair_to_erase("```\n\n```", 4), Some(2..8));
        assert_eq!(fence_pair_to_erase("```\n\n```", 5), Some(2..8));
        assert_eq!(fence_pair_to_erase("  ~~~~\n  ~~~~", 6), Some(5..13));
        let mut b = EditorBuf::new(String::new());
        b.type_text("```");
        let range = fence_pair_to_erase(&b.text, b.cursor).unwrap();
        assert_eq!(range, 2..7);
        b.erase_range(range.start, range.end, true);
        assert_eq!(b.text, "``");
        assert_eq!(b.cursor, 2);
        b.undo();
        assert_eq!(b.text, "```\n```");
        // 写了语言名、写了内容之后:退格只删一个字符
        assert_eq!(fence_pair_to_erase("```rust\n```", 7), None);
        assert_eq!(fence_pair_to_erase("```\nfoo\n```", 3), None);
        assert_eq!(fence_pair_to_erase("```\nfoo\n```", 4), None);
        // 不是同一对围栏、光标在围栏中间、围栏前面:都不算
        assert_eq!(fence_pair_to_erase("```\n~~~", 3), None);
        assert_eq!(fence_pair_to_erase("```\n````", 3), None);
        assert_eq!(fence_pair_to_erase("```\n```", 2), None);
        assert_eq!(fence_pair_to_erase("```\n```", 0), None);
        assert_eq!(fence_pair_to_erase("```\n\n", 4), None);
        // 空行上面是一个围栏,但它闭合的是上面那个代码块
        assert_eq!(fence_pair_to_erase("```\nfoo\n```\n\nbar", 12), None);
    }

    #[test]
    fn utf16_conversions_handle_emoji_and_cjk() {
        let text = "a你🚀b"; // 🚀 是代理对:UTF-16 长 2
        let emoji = text.char_indices().nth(2).unwrap().0;
        let end = text.len() - 1;
        assert_eq!(utf16_len(text, 1), 1);
        assert_eq!(utf16_len(text, 4), 2);
        assert_eq!(utf16_len(text, emoji), 2);
        assert_eq!(utf16_len(text, end), 4);
        assert_eq!(byte_at_utf16(text, 1), 1);
        assert_eq!(byte_at_utf16(text, 2), 4);
        // 落在代理对中间:钳到该字符起点
        assert_eq!(byte_at_utf16(text, 3), emoji);
        assert_eq!(byte_at_utf16(text, 4), end);
        assert_eq!(byte_at_utf16(text, 999), text.len());
        assert_eq!(utf16_len(text, 999), 5);
    }

    #[test]
    fn line_and_word_helpers() {
        let text = "甲乙\nabc def\n\n尾"; // 4 行:0..6 / 7..14 / 15..15 / 16..19
        assert_eq!(line_range(text, 0), 0..6);
        assert_eq!(line_range(text, 6), 0..6); // 行尾换行符上仍属于本行
        assert_eq!(line_range(text, 7), 7..14);
        assert_eq!(line_range(text, text.len()), 16..19);
        assert_eq!(line_start(text, 0), 0);
        assert_eq!(line_start(text, 1), 7);
        assert_eq!(line_start(text, 2), 15);
        assert_eq!(line_start(text, 3), 16);
        assert_eq!(hard_line_count(text), 4);
        assert_eq!(line_col_at_byte(text, 11), (1, 4));
        // 词:英文按词分,中文连续串是一个词,标点单独成词,空白上是空范围
        assert_eq!(word_range(text, 9), 7..10); // "abc"
        assert_eq!(word_range(text, 0), 0..6); // "甲乙"
        assert_eq!(word_range("a,b", 1), 1..2);
        assert_eq!(word_range("a b", 1), 1..1);
        assert_eq!(word_range("abc", 3), 3..3);
        assert_eq!(next_word_boundary("abc def", 0), 4);
        assert_eq!(next_word_boundary("abc def", 1), 4);
        assert_eq!(next_word_boundary("abc def", 4), 7);
        assert_eq!(next_word_boundary("abc  ", 0), 5);
        assert_eq!(prev_word_boundary("abc def", 7), 4);
        assert_eq!(prev_word_boundary("abc def", 4), 0);
        assert_eq!(prev_word_boundary("abc def", 2), 0);
        assert_eq!(prev_word_boundary("abc ", 4), 0);
    }

    #[test]
    fn shared_text_keeps_old_handles_and_counts_chars() {
        let mut b = EditorBuf::new("a中".to_string());
        b.set_cursor(b.text.len(), false);
        assert_eq!(b.char_count(), 2);
        let held = b.text.clone();
        assert!(Arc::ptr_eq(&b.text.0, &held.0));
        b.type_text("文");
        // 别人还拿着旧句柄:新文本另起一份,旧句柄原样不变
        assert_eq!(held.as_str(), "a中");
        assert_eq!(b.text, "a中文");
        assert_eq!(b.char_count(), 3);
        assert_eq!(b.version(), 1);
        let stale = b.version();
        drop(held);
        b.type_text("!");
        // 没人共享时原地改
        assert!(Arc::strong_count(&b.text.0) == 1);
        assert_eq!(b.text, "a中文!");
        assert_eq!(b.char_count(), 4);
        assert!(b.version() > stale);
        b.undo();
        b.redo();
        assert_eq!((b.text.as_str(), b.char_count()), ("a中文!", 4));
        b.backspace();
        assert_eq!((b.text.as_str(), b.char_count()), ("a中文", 3));
    }
}
