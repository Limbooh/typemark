# typemark:用 GPUI 渲染的 Markdown 阅读器

这个页面本身就是一个 Markdown 文档(源码在 `src/sample.md`),展示当前支持的语法效果。
排版风格对齐 Typora 默认主题:白底、居中阅读列、清晰的层级与留白。

## 行内样式

**粗体文本**、*斜体文本*、***粗斜体***、~~删除线~~,以及行内代码 `let answer = 42;`。
链接可以点击:打开 [GPUI 官网](https://gpui.rs) 或 [Zed 的 GitHub 仓库](https://github.com/zed-industries/zed)。
脚注引用像这样[^note],定义统一汇到文末。

中英混排没有问题——GPUI 在 Linux 上用 cosmic-text 做整形,中文按字形自动回退到系统里的
CJK 字体(比如思源黑体),不会出现豆腐块。

## 公式

行内公式 $e^{i\pi} + 1 = 0$;独占一行的公式居中显示:

$$
\int_0^1 f(x)\,dx \approx \lim_{n \to \infty} \frac{1}{n}\sum_{k=1}^{n} f\left(\frac{k}{n}\right)
$$

矩阵与分段:

$$
A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}, \qquad |x| = \begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}
$$

预览模式下点一下公式整条选中,`Ctrl+C` 复制成线性文本;右键可以"复制 LaTeX"或"复制为 Word 公式"。
排不出来的公式原样显示源码,比如 $\unknowncmd{x}$。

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
3. 渲染:可视区域的块构建成 GPUI 元素树
4. 交给 GPU:wgpu 后端走 Vulkan 绘制

### 任务列表

- [x] 解析 Markdown
- [x] Typora 风格排版
- [x] LaTeX 公式排版
- [ ] 多标签(以后再说)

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
| 渲染 | gpui 0.3 | 元素树 → GPU |

表格在编辑模式下也保持画好的样子,只有光标所在的那一格显示源码。

## Mermaid 图

```mermaid
graph LR
  A[开始] --> B{判断}
  B -->|是| C[结束]
  B -->|否| A
```

## 其他块级元素

---

分割线上方,段落结束。块级 HTML 原样显示为灰色等宽文本:

<div class="raw">这不是真的 HTML,只是展示原始文本</div>

网络图片不下载,显示一个说明框:

![Zed 图标](https://zed.dev/icon.png)

本地图片按自然尺寸显示,粘贴进来的图片会自动存到文档旁边的附件目录。

## 导入与导出

"文件"菜单里可以把当前文档导出成 HTML、PDF 或 Word(公式在 Word 里是能接着编辑的原生公式);
也能把现成的 HTML、Word、PDF 转成 Markdown 接着写——结果写在源文件旁边,图片解出来存进附件目录。

## 开始使用

- 默认是只读的预览模式:`Ctrl+E` 切到编辑模式,点一下正文就能原地修改
- `Ctrl+F` 查找,`Ctrl+B` 收起目录,`Ctrl+,` 打开设置页
- 命令行传一个 `.md` 路径可以读任意文件:

```bash
typemark README.md
typemark --selfcheck   # 不开窗,只跑解析和元素树自检
```

[^note]: 脚注的定义写在文档任意位置都行,阅读时汇到文末。
