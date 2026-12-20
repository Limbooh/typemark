# typemark: a Markdown reader rendered with GPUI

This page is itself a Markdown document (its source lives in `src/sample.en.md`), showing the syntax currently supported and how it renders.
The layout follows Typora's default theme: a white background, a centered reading column, a clear hierarchy and generous whitespace.

## Inline styles

**Bold text**, *italic text*, ***bold italic***, ~~strikethrough~~, and inline code `let answer = 42;`.
Links are clickable: open the [GPUI website](https://gpui.rs) or [Zed's GitHub repository](https://github.com/zed-industries/zed).
Footnote references look like this[^note]; the definitions are collected at the end of the document.

Mixed Chinese and English text is no problem either: on Linux GPUI shapes text with cosmic-text, and Chinese characters
fall back glyph by glyph to an installed CJK font (Source Han Sans, for example), so you never see tofu boxes.

## Formulas

An inline formula $e^{i\pi} + 1 = 0$; a formula on a line of its own is centered:

$$
\int_0^1 f(x)\,dx \approx \lim_{n \to \infty} \frac{1}{n}\sum_{k=1}^{n} f\left(\frac{k}{n}\right)
$$

Matrices and cases:

$$
A = \begin{pmatrix} a & b \\ c & d \end{pmatrix}, \qquad |x| = \begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}
$$

In Preview mode, click a formula to select the whole thing, then press `Ctrl+C` to copy it as linear text; right-click it to "Copy LaTeX" or "Copy as Word formula".
A formula that cannot be typeset is shown as its source code, for example $\unknowncmd{x}$.

## Lists

### Unordered list (nesting supported)

- First-level item
  - Second-level item
    - Third-level item
- Back to the first level
- Inline code works here too: `Vec<Block>`

### Ordered list

1. Parse: pulldown-cmark turns the source text into an event stream
2. Build the tree: the event stream is folded into a `Vec<Block>` document tree
3. Render: the blocks in the visible area are built into a GPUI element tree
4. Hand over to the GPU: the wgpu backend draws through Vulkan

### Task list

- [x] Parse Markdown
- [x] Typora-style layout
- [x] LaTeX formula typesetting
- [ ] Multiple tabs (maybe later)

## Blockquotes

> A blockquote is gray text with a vertical line on the left.
>
> > Blockquotes can be nested, like this.

## Code blocks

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

A fenced code block without a language tag:

```
plain fenced block, no language badge
```

## Tables

| Stage | Library | Output |
|----------|----------------|------------------|
| Parse | pulldown-cmark | Event stream |
| Build the tree | This repository's markdown.rs | `Vec<Block>` |
| Render | gpui 0.3 | Element tree → GPU |

Tables keep their rendered look in Edit mode too; only the cell that holds the caret shows its source code.

## Mermaid diagrams

```mermaid
graph LR
  A[Start] --> B{Decide}
  B -->|yes| C[Done]
  B -->|no| A
```

## Other block elements

---

The horizontal rule above ends the section. Block-level HTML is shown as-is, as gray monospace text:

<div class="raw">This is not real HTML; it only shows the raw text</div>

Remote images are not downloaded; a notice box is shown in their place:

![Zed icon](https://zed.dev/icon.png)

Local images are shown at their natural size, and pasted images are saved automatically to the attachment directory next to the document.

## Import and export

The "File" menu exports the current document to HTML, PDF or Word (in Word, formulas stay native formulas that you can keep editing);
it also converts existing HTML, Word and PDF files to Markdown so you can keep writing. The result is written next to the source file, and images are extracted into the attachment directory.

## Getting started

- It starts in the read-only Preview mode: press `Ctrl+E` to switch to Edit mode, then click the text to edit it in place
- `Ctrl+F` to find, `Ctrl+B` to collapse the outline, `Ctrl+,` to open Settings
- Pass a `.md` path on the command line to open any file:

```bash
typemark README.md
typemark --selfcheck   # no window; only runs the parser and element-tree self-check
```

[^note]: Footnote definitions can go anywhere in the document; they are collected at the end when reading.
