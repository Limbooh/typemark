# 数学公式用到的第三方资源

typemark 自己的代码按 MIT 发布（见仓库根目录的 LICENSE）。公式功能另外带进来下面这些第三方资源，
它们的许可证各不相同，在这里逐项说明。

## mitex 的规格文件

`mod.typ`、`prelude.typ`、`latex/standard.typ` 三个文件取自 [mitex](https://github.com/mitex-rs/mitex)
0.2.4 的 `specs/` 目录，许可证是 Apache-2.0，全文见同目录的 `LICENSE`。

运行时由 mitex crate 把 LaTeX 转成 Typst 写法，这三个文件再作为虚拟文件 `/mitex/*` 提供给 typst，
用来定义各条 LaTeX 命令的排版效果。

相对上游改了四处，都在 `latex/standard.typ` 里：

- `\xrightarrow` 一族命令上游依赖 `xarrow` 包，那个包是 GPL-3.0，和本项目的许可证不兼容，没有引入。
  这里换成一个自写的近似实现：箭头上方加标注，箭头本身不随标注拉长。
- `KaTeX` 标记命令改用普通字母输出。上游的写法要用到楷体字体里的 `kai` 符号，环境里没有这个字体。
- `\argmax`、`\argmin` 改由规范自己定义成带上下限的算子名。typst 0.15 的数学作用域里没有这两个名字。
- `\bra`、`\ket`、`\braket` 一族里的尖括号改用 `chevron.l` / `chevron.r`。typst 0.14 起 `angle` 只表示角，
  原来的 `angle.l` / `angle.r` 已经不是尖括号。

另有一批命令（`\partial`、`\oplus`、`\cap`、`\langle` 等三十个）转换出来的 typst 名字在上游规范里还是
0.13 的写法，而名字编译在 mitex crate 里改不到。这些命令由 `src/math/mod.rs` 里的 `RENAMED_SYMBOLS`
在转换前换成符号本身，不经过名字。

## 数学字体

`assets/fonts/NewCMMath-Regular.otf` 是 New Computer Modern 家族的数学字体，取自
[typst-assets](https://github.com/typst/typst-assets) crate 0.15.1，作者 Antonis Tsolomitis 等，
许可证是 GUST Font License 1.0，见同目录的 `LICENSE-NewCMMath.txt`。文件没有改动，
编译时原样嵌进可执行文件：typst 用它排版，gpui 用同一份字节逐字形绘制。
