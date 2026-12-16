# typemark:用 GPUI 渲染的 Markdown 阅读器

这个页面本身就是一个 Markdown 文档(源码在 `src/sample.md`),展示当前支持的语法效果。
排版风格对齐 Typora 默认主题:白底、居中阅读列、清晰的层级与留白。

## 行内样式

**粗体文本**、*斜体文本*、***粗斜体***、~~删除线~~,以及行内代码 `let answer = 42;`。
链接可以点击:打开 [GPUI 官网](https://gpui.rs) 或 [Zed 的 GitHub 仓库](https://github.com/zed-industries/zed)。
图片会以占位文本显示:`[图片:alt]`,比如 ![Zed 图标](https://zed.dev/icon.png)。

中英混排没有问题 —— GPUI 在 Linux 上用 cosmic-text 做整形,中文按字形自动回退到系统里的
CJK 字体(比如思源黑体),不会出现豆腐块。

## 列表

### 无序列表(支持嵌套)

- 一级条目
  - 二级条目
    - 三级条目
- 回到一级
- 行内代码也认得:`Vec<Block>`

### 有序列表

1. 解析:pulldown-cmark 把源文本变成事件流
2. 建树:事件流折叠成 `Vec<Block>` 文档树
3. 渲染:文档树一次性构建成 GPUI 元素树
4. 交给 GPU:blade 后端走 Vulkan 绘制

### 任务列表

- [x] 解析 Markdown
- [x] Typora 风格排版
- [ ] 双栏编辑模式(下一步)
- [ ] 语法高亮(下一步)

## 引用

> 引用块是灰字 + 左侧竖线。
>
> > 引用还可以嵌套,像这样。

## 代码块

```rust
use gpui::{div, prelude::*, px, rgb};

fn hello() -> impl IntoElement {
    div()
        .flex()
        .justify_center()
        .text_size(px(32.0))
        .text_color(rgb(0x1F2328))
        .child("Hello, GPUI!")
}
```

无语言标注的围栏代码块:

```
plain fenced block,没有语言徽标
```

## 表格

| 构建阶段 | 用的库 | 产物 |
|----------|----------------|------------------|
| 解析 | pulldown-cmark | 事件流 |
| 建树 | 本仓库 markdown.rs | `Vec<Block>` |
| 渲染 | gpui 0.2 | 元素树 → GPU |

## 其他块级元素

---

分割线上方,段落结束。块级 HTML 原样显示为灰色等宽文本:

<div class="raw">这不是真的 HTML,只是展示原始文本</div>

## 排版说明

- 正文 16px,行高 1.7,列宽最大 800px
- H1 32px / H2 25px / H3 20.5px,一级二级标题带下边框
- 代码块:等宽字体 + 浅灰底 + 语言徽标
- 按 `Ctrl+Q` 退出;命令行传一个 `.md` 路径可以读任意文件:

```bash
cargo run -p proj-typemark README.md
```
