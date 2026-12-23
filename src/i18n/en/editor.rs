//! 编辑器库（渲染、插入命令、Markdown 解析、图片、Mermaid、公式排版）的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    // render.rs
    ("Mermaid 渲染中…", "Rendering Mermaid…"),
    ("提示:安装 mermaid-cli(npm i -g @mermaid-js/mermaid-cli)后自动可用", "Tip: install mermaid-cli (npm i -g @mermaid-js/mermaid-cli) to make it available automatically."),
    ("[图片:{}]", "[Image:{}]"),
    ("{}（网络图片，未下载：{}）", "{0} (remote image, not downloaded: {1})"),
    ("{}（未找到：{}）", "{0} (not found: {1})"),
    ("{}（图片无法显示：{}）", "{0} (image cannot be displayed: {1})"),
    ("公式排不出来：{}", "Failed to typeset the formula: {}"),
    ("脚注", "Footnotes"),
    // commands.rs
    ("\n| 列 1 | 列 2 | 列 3 |\n| --- | --- | --- |\n|      |      |      |\n", "\n| Column 1 | Column 2 | Column 3 |\n| --- | --- | --- |\n|        |        |        |\n"),
    ("[标题](url)", "[Link text](url)"),
    ("描述", "alt text"),
    ("![{}](图片路径.png)", "![{}](image-path.png)"),
    // image.rs
    ("读取失败", "Failed to read"),
    ("图片过大", "Image is too large"),
    ("无法解码", "Cannot decode"),
    // mermaid.rs
    ("mermaid 渲染失败:{}", "Mermaid rendering failed: {}"),
    ("SVG 解析失败:{}", "Failed to parse SVG: {}"),
    ("SVG 尺寸无效", "Invalid SVG dimensions"),
    ("位图创建失败", "Failed to create bitmap"),
    ("位图尺寸不匹配", "Bitmap size mismatch"),
    // math/mod.rs
    ("未知原因", "Unknown reason"),
    ("排版引擎不接受这段写法：{}", "The typesetting engine rejects this syntax: {}"),
    // 表格的行列命令
    ("在上面插入行", "Insert row above"),
    ("在下面插入行", "Insert row below"),
    ("删除此行", "Delete row"),
    ("在左侧插入列", "Insert column left"),
    ("在右侧插入列", "Insert column right"),
    ("删除此列", "Delete column"),
];
