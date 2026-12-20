//! 各处都会用到的界面用语。别的表里不必重复收这里已有的句子。

pub(super) const TEXTS: &[(&str, &str)] = &[
    ("复制", "Copy"),
    ("关闭", "Close"),
    ("取消", "Cancel"),
    ("设置", "Settings"),
    ("保存", "Save"),
    ("确定", "OK"),
    ("是", "Yes"),
    ("否", "No"),
    ("未绑定", "Not bound"),
    ("跟随系统", "Follow system"),
    ("内置示例 sample.md", "Built-in sample sample.md"),
    ("内置示例（读取 {} 失败）", "Built-in sample (could not read {})"),
    ("{} 块 · {} 字符", "{} blocks · {} characters"),
];
