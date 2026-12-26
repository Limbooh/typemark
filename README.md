<div align="center">

# typemark

**高性能 Markdown 编辑器：Rust + GPUI 原生 GPU 渲染，Obsidian 式 Live Preview 原地编辑。**

*Typemark is a high-performance Markdown editor built with Rust and Zed's [GPUI](https://gpui.rs):
GPU-rendered native UI with no Electron or WebView, Obsidian-style live preview in-place editing,
Typora-style reading typography, and a built-in MCP server for AI assistants.
About 74 MB of resident memory and a 0.23 s startup. Linux and Windows.*

`type`(排版) + `mark`(down) —— 排好版的 Markdown。

**[English](README.en.md)**

### 下载 v0.2.1

**[Linux 安装程序（.run）](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64-setup.run)**
· [Linux 免安装（.tar.gz）](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64.tar.gz)
· **[Windows 安装程序（.exe）](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-windows-x64-setup.exe)**
· [全部版本（.deb、AppImage、lite 精简版在这里）](https://gitee.com/limbooh/typemark/releases)

</div>

<img src="docs/screenshots/demo.gif" alt="typemark 演示：一键切到编辑模式，点进段落直接改、边打边显示的公式，回车续写待办，切回预览整页排好版，拖滚动条看内置的 Mermaid 图" width="100%">

## 为什么选 typemark

现有的 Markdown 工具大多在两个方向上妥协：双栏编辑器的"源码 + 预览"两张皮，
改一处跳一处；全功能套件又背着 Electron 和上百 MB 的运行时。
typemark 选了第三条路——**默认就是排好版的纸**，想改哪里，点进去直接改，
其余内容保持渲染不动。单二进制、原生窗口、GPU 直渲。

- **原地编辑**：光标所在的块按 Markdown 源码显示，其余块照常渲染，光标移走就回到排版效果；
  表格始终画好，只在光标所在的那一格显示源码。没有源码和预览之间的切换；
- **高性能、低内存**：Rust 写成，界面由 GPUI 直接画在 GPU 上，不用 Electron，也不嵌 WebView。
  打开这份 README 常驻内存约 74MB，启动约 0.23 秒；同一份文档 Typora 要约 700MB。文档按块惰性
  解析，20MB 的文档常驻约 160MB（上一版 357MB）（[性能对比](#性能对比typemark-与-typora)）；
- **AI 助手直接调用**：内置 MCP 服务器和命令行。对 Claude Code、Codex、Cursor 说一句
  "把这份 Markdown 导出成 PDF"，它自己调用 typemark 完成——不用开窗口，不用装 Pandoc / LaTeX / Node
  （[命令行与 AI 助手](#命令行与-ai-助手)）；
- **导入、导出不依赖 Pandoc**：PDF、HTML、Word 导出，Word、HTML、PDF 导入；公式是真正的文字，
  能原样带进 Word，也能从 Word 带回来；
- **MIT 开源**：单个可执行文件，装好就能用；目前支持 Linux 和 Windows，Windows 版还是实验性质。

## 比 Typora 强在哪

typemark 的阅读排版和 Live Preview 交互都学自 Typora；下面这几件事，做得更进一步。

### 公式能原样带进 Word，不用装 Pandoc

公式由内置的排版引擎（typst + mitex）排好，逐个字形画出来——是真正的文字，不是图片或 SVG：
随主题变色、缩放不糊，复制出来是可读的线性文本。右键一条公式，可以"复制 LaTeX"，也可以
"复制为 Word 公式"；用"文件 → 导出"存成 Word，文档里的公式是 Word 自己的公式，能接着编辑。
反过来也行：Word 文档里的公式对象，导入后变回 LaTeX。

Typora 的公式由 MathJax 渲染；要把带公式的文档导出成 Word、或导入 `.docx`，得先装 Pandoc。
typemark 的 LaTeX ↔ Word 公式转换是自己实现的，单个可执行文件，不需要任何外部程序。

<img src="docs/screenshots/formula.png" alt="公式排版：行内公式、求和、积分、矩阵、分段函数、多行推导" width="100%">

<div align="center"><img src="docs/screenshots/formula-dark.png" alt="深色主题下的公式" width="100%"></div>

<div align="center"><img src="docs/screenshots/formula-menu.png" alt="右键公式：复制 LaTeX、复制为 Word 公式" width="600"></div>

想亲手试：用 typemark 打开 [docs/demo/formulas.md](docs/demo/formulas.md)，导出成 Word 看看。
Word 里的效果目前只在 LibreOffice 里验证过，见[已知限制](#已知限制)。

### 导入、导出不依赖 Pandoc

- **导出**成 PDF、HTML、Word。PDF 由内置排版引擎生成，公式、代码高亮、表格和阅读时看到的一致；
  Word 里标题、列表、表格、代码块、脚注、图片是 Word 自己的样式，公式是原生公式。
- **导入** Word（`.docx`）、HTML、PDF，转成 Markdown 写在源文件旁边并打开。Word 里的标题、列表、
  表格、公式（转回 LaTeX）、脚注、图片都带得走；PDF 能取到文字，并按版面认出标题层级。

Typora 里 Word 的导入导出都要先装 Pandoc，PDF 只能导出、不能导入。typemark 的转换全在进程内
完成，装好就能用。

<img src="docs/screenshots/export.png" alt="同一份文档导出的 PDF（左）和 Word（右，在 LibreOffice 里打开）" width="100%">

*同一份文档导出的 PDF（左）和 Word（右，在 LibreOffice 里打开）。*

<img src="docs/screenshots/import.png" alt="Word 文档（左，LibreOffice Writer）导入 typemark 后的 Markdown（右）" width="100%">

*左：`fourier-notes.docx` 在 LibreOffice Writer 里，公式是 Word 的公式对象；右：typemark 导入后生成的
Markdown，公式变回 LaTeX。*

### 高性能：一个进程，常驻内存不到 100 MB

typemark 是原生的单进程程序：打开这份 README，常驻内存约 74 MB（系统监视器里显示的数字），启动
0.23 秒。Typora 基于 Electron：同一份文档要 7–8 个进程、约 700 MB，启动 0.67 秒。文档按块惰性解析，
块进入视野才解析：10 MB 的文档常驻约 113 MB，20 MB 约 160 MB，源文件每多 1 MB 只多占约 4.4 MB。
测量方法和完整数据见[性能对比](#性能对比typemark-与-typora)。

### 快捷键在设置页里直接改

每条快捷键——包括导入、导出这些默认没绑键的动作——都能点一下右侧的按键、再按下新的组合键录
进去，立即生效并写回配置文件；和别的动作撞车的标成橙色，改过的行可以单独或整页恢复默认。
Typora 也能改菜单栏命令的快捷键，但 Windows / Linux 上要手改 `conf.user.json` 再重启，macOS 上
走系统的"应用快捷键"，应用里没有录制的界面。

<img src="docs/screenshots/shortcuts.png" alt="设置页的快捷键页：给导入 Word、导出 PDF、导出 Word 录了新的组合键" width="760">

### MIT 开源

Typora 闭源、付费；typemark 是 MIT 协议的开源软件，免费使用，欢迎提 issue 和 PR。

话说回来，Typora 的功能面宽得多（多标签、图片上传、主题和插件生态），三个平台都成熟；typemark
目前只做 Linux 和 Windows，Windows 版还是实验性质。

## v0.2.1 更新了什么

- **大文档内存减半**：文档按块惰性解析——打开时只扫出每一块的源码区间，块进入视野才解析，解析
  缓存是固定大小的环，不再随文档变长。20 MB 的文档常驻内存 357 → 160 MB（−55%），10 MB 的
  210 → 113 MB，5 MB 的 138 → 90 MB；源文件每多 1 MB 只多占约 4.4 MB（此前约 14 MB）；
- **击键不再随文档大小变慢**：全文共享一份只读文本，编辑时只重新解析被编辑的块及相邻块，块区间表、
  高度表、目录、公式与代码块下标、列表条目都只拼接被编辑的那一段，其余原样保留。主线程每键 CPU：
  1 MB 文档 9.7 → 1.5 ms，5 MB 60 → 1.8 ms，20 MB 249 → 2.4 ms；在文档中间打字也一样快
  （20 MB 文档的中间 231 → 3.2 ms）；
- **修复**：打开 callout 标题行里带 HTML 实体（`&amp;`）、行尾硬换行或 CRLF 换行的文档会崩溃；
  正文里成对的 `---` 之间的内容不显示；编辑缩进代码块附近后它的第一行变成普通段落；引用块、
  列表里的脚注定义和引用式链接定义认不出来；标题里带 ② 这类符号的文档导不出 PDF；系统里一款等宽字体
  都没装时导出 PDF 失败；
- **崩溃恢复**的草稿先写临时文件再改名，写到一半被打断（退出、被杀）不会留下半截草稿；草稿挪到
  后台线程写，不再在击键路径上拷贝全文。

## v0.2.0 更新了什么

- **块级增量解析**：编辑时只重新解析被编辑的块及其相邻块，不再每次击键全文重排——5 MB 文档
  的击键→上屏从 30 ms 降到 12 ms（0.9 MB 文档 7 ms → 4 ms），且不再随文档大小线性涨；
  拿不准的情况（全篇脚注、引用式链接等）自动退回全文解析，正确性优先；
- **逐行 Live Preview**：列表和引用块里，只有光标所在的那一行切换成源码形态，其余条目
  保持排版渲染（此前是整个列表/引用一起切换）；
- **lite / full 双构建**：新增 lite 安装包（砍掉 Word/PDF 导入导出与 mermaid 图，保留公式、
  HTML 导入导出与图片），二进制 50.4 MB（full 54.8 MB）；
- **检查更新**（默认关闭）：设置 → 外观 → 更新里打开后，启动时向 gitee.com 查一次最新发行版
  （限时 5 秒），有新版本才提示；"文件 → 检查更新"随时手动查；
- **Linux 打包新增三种形态**：`.deb`（依赖按 ldd 手工映射）、AppImage（type2，zstd）、Arch 的
  PKGBUILD 入仓（AUR 上传要用 AUR 账号）；
- **网页转 Markdown 又验了两类真实样本**：阮一峰博客（Cloudflare 防护）、博客园文章（服务端渲染
  的大评论区），正文与参考文献提取完整、评论区正确丢弃。

## v0.1.10 更新了什么

- **查找替换**：Ctrl+H 展开替换行，支持正则（`$1` 捕获组引用）与全词匹配，"替换当前"逐个走、
  "全部替换"一步撤销；查找栏新增搜索历史（最近 20 条，点一条填回查找框）；
- **Callout 提示块**：`> [!NOTE]`、`> [!WARNING]` 这类写法渲染成 Obsidian / GitHub 式的
  彩色面板——左侧主色粗边、低透明度底色、种类图标与加粗标题，13 个种类各有配色与图标
  （不认识的种类保持普通引用，GitHub 渲染口径一致）；
- **表格的行列命令**：光标在单元格里时，右键菜单和"编辑"菜单可以插入 / 删除行、插入 / 删除列，
  表头、对齐线和各数据行一次改完，一步撤销；
- **粘贴 HTML → Markdown**：从网页、Word 里复制的内容按剪贴板的 `text/html` 转成 Markdown
  再粘贴——链接、加粗、表格都在，粘贴即清理；纯文本来源照旧；
- **崩溃恢复**：未保存的修改每两秒落一次草稿（状态目录，不碰原文件），kill -9 也不丢超过
  两秒的输入；下次打开同一文档自动恢复并提示，退出选"不保存"就放弃；不带文件名启动时
  自动接续上次打开的文档；
- **状态栏**：新增编码与换行符显示（`UTF-8 · LF`，旧编码文档标它的编码名）。

## v0.1.9 更新了什么

- **公式写法补齐**：`\(…\)`、`\[…\]` 定界符与 ```` ```math ```` 围栏块都当公式（OpenIDEA 同款写法）；
  `\newcommand` / `\def` 宏定义先展开再排版；
- **价格区间不再变公式**：`$5-$10` 这类闭合 `$` 后紧跟数字的写法按文字输出，屏幕预览与
  HTML / Word / PDF 导出同一判定（OpenIDEA 的货币守卫）；
- **段落里的多行 `$$…$$` 按块级公式排版**（此前只能整段显示 LaTeX 源码）；表格与段落里的
  `<br>` / `<br/>` / `</br>` 渲染成换行；多行公式（`aligned` 等）的行距恢复 Typora 式的疏朗；
  线性文本模式下省略号、逗号后的间距对齐数学排版惯例；
- **表格格子里 Shift+Enter 换行**（写作 `<br>`，阅读态渲染成换行）；
- **旧编码文档只读打开**：UTF-16、GB18030 / GBK、Big5、Shift_JIS 自动识别解码，状态栏标注
  编码、只读保护（不改动原文件字节），「另存为」可转成 UTF-8。

## v0.1.8 更新了什么

- **AI 助手支持**：typemark 能当 MCP 服务器，也能一条命令装好技能文件。对 Claude Code、Codex、Cursor
  这些助手说一句"把这份 Markdown 导出成 PDF""把这个 Word 转成 Markdown 再总结"，它自己调用 typemark 完成——
  你不用开窗口，不用装 Pandoc / LaTeX / Node；17 家助手外加多家共用的通用目录，一共 18 套现成预设
  （[命令行与 AI 助手](#命令行与-ai-助手)）；
- **命令行**：`typemark export` / `import` / `clip` 在终端、脚本和 CI 里转换文档、把网页存成 Markdown，
  结果和"文件"菜单里的导入、导出一致；
- **中英双语**：界面、菜单、命令行帮助和报错都有简体中文和英文，默认跟随系统，设置里改了立即生效
  （[界面语言](#界面语言)）。

## 特性

**阅读**

- **Typora 式排版**：白底居中阅读列、层级标题、行内粗体/斜体/删除线/行内代码、
  GFM 表格、任务列表、多层引用、带语言徽标的代码块，浅色（GitHub 浅色）与深色
  （GitHub dark）两套主题，0.7×–2.0× 无级缩放；
- **目录大纲侧边栏**：点击立即定位、滚动同步高亮当前章节、宽度可拖拽、超宽标题横向滚动；
- **可点击链接**：外部链接交给系统打开，文档内锚点 `#标题` 滚动定位并同步目录高亮；
- **图片**：本地图片按自然尺寸显示（宽于阅读列等比缩小），后台线程按"显示尺寸 ×
  屏幕像素比"解码，24MB LRU 位图缓存；SVG 矢量渲染；支持 Obsidian 的
  `![[图片.png]]` 双链嵌入与附件目录兜底；
- **粘贴图片**：Ctrl+V 把剪贴板里的图片（截图、位图，或复制出来的图片文件）原样存进
  文档旁的附件目录（默认 `attachments/`，可在设置页改），正文里写入相对路径的链接；
  把图片文件拖进窗口同理，拖进 Markdown 文件直接打开；文档还没保存时先"另存为"；
- **文档内查找替换**：Ctrl+F 打开查找栏，全部匹配高亮、当前项加深，`n/m` 计数，可区分大小写、
  全词匹配、正则模式（替换文本里 `$1` 引用捕获组）；回车 / Shift+回车、F3 / Shift+F3 逐处跳转
  并滚动到位，预览和编辑两种模式都能用；Ctrl+H 展开替换行，"替换当前"接着跳下一处、
  "全部替换"一步撤销；时钟图标弹出最近的搜索历史（会话内 20 条）；
- **LaTeX 公式排版**：行内 `$…$` 与独占一行的 `$$…$$` 由内置的排版引擎（typst + mitex）在后台
  排好，字形逐个画出——是真实的文字，不生成 SVG、不走位图，随主题变色、缩放清晰；公式里的中文
  自动用系统字体补齐。点一下公式整条选中，复制出来是可读的线性文本（`(−b ± √(b^2 − 4ac))/(2a)`），
  右键可选"复制 LaTeX"或"复制为 Word 公式"（粘贴到 Word 里是能接着编辑的原生公式）；排不出来的
  公式原样显示源码（独占一行的还在下方说明原因）；设置里可以把公式切换成"线性文本"显示；
- **Callout 提示块**：`> [!NOTE] 标题` 这类引用块渲染成 Obsidian / GitHub 式的彩色面板
  （note / tip / warning / danger / bug 等 13 个种类加常见别名，各自有图标与主题配色，
  未知种类保持普通引用，导出的 HTML / Word / PDF 里与 GitHub 一样按普通引用处理）；
- **YAML frontmatter** 自动跳过，Obsidian 笔记直接打开不乱排版；
- **拖选与复制**：按住拖动逐字选择，单击粗体/斜体/删除线/行内代码自动选中该片段，
  双击整段或整块代码，代码块内可跨行拖选，Ctrl+C 复制所选、Ctrl+Shift+C 复制全文、
  Ctrl+Alt+C 复制源码。

<div align="center"><img src="docs/screenshots/mermaid.png" alt="Mermaid 内置渲染：思维导图、时间线、流程图、时序图" width="92%"></div>

**导入与导出**

- **导出**（文件菜单）：当前文档存成 HTML、PDF 或 Word（`.docx`）。PDF 由内置排版引擎生成，
  公式、代码高亮、表格、任务列表和阅读时看到的一致；HTML 自带样式，公式同时给出 MathML 和
  LaTeX 源码；Word 里标题、列表、表格、代码块（带语言）、脚注、图片是 Word 自己的样式，
  公式是 Word 的原生公式，在 Word 里能接着编辑。转换在后台做，完成后通知；
- **导入**（文件菜单）：HTML、Word（`.docx`）、PDF 转成 Markdown，写在源文件旁边并打开
  （已有同名文件不覆盖），图片解出来存进附件目录。Word 文档带得走标题、列表、任务、表格、
  代码块、公式（转回 LaTeX）、脚注、链接和图片；HTML 还原得最全，上下标、任务列表、脚注和
  typemark 导出的公式都能回来；PDF 只能取到文字，按版面认出标题层级和段落，版式、图片、
  表格带不过来，公式是散开的字符。丢掉了什么，导入后的提示里会说。

**编辑**

- **Live Preview 原地编辑**：默认是只读的预览模式；Ctrl+E 或右上角的状态图标
  （眼睛 = 预览、铅笔 = 编辑，点一下换到另一边）后，光标所在的块按
  Markdown 源码形态显示（语法符号淡显、行内样式保留，公式显示为 LaTeX 源码，代码块与阅读态一样
  按词法上色，排版规格不变），其余块照常渲染；光标移走，该块立刻回到渲染效果；
- **按块结构工作的按键**：段落/标题回车另起一块；列表、引用回车自动续写标记
  （`3. `、`- `、`> `、`- [ ] `），空项再按回车退出列表；敲出 ``` 或 ~~~ 自动补上
  闭合围栏（后面的内容不会被吞进代码块，退格时成对删除）；代码块里回车只换行；
  行首退格去标记或并块；方向键/Home/End/翻页在折行与块之间连续移动，
  光标移动时视图自动跟随、光标按常规节奏闪烁；
- **不记语法也能排版**：右键菜单或"编辑"菜单直接插入标题（Ctrl+1..6）、无序 / 有序 /
  任务列表、引用、代码块、表格模板、链接和图片；再点一次同类标记就取消；
- **表格就地编辑**：表格永远保持画好的样子，只在光标所在格里显示该格的行内源码；
  Enter 跳下一行同列格、Tab 跳下一格、末行末格按 Enter/Tab 新增行；单元格里
  输入的 `|` 自动转义、粘贴的多行文本自动并成一行，表格不会被弄坏；光标在格子里时
  右键菜单或"编辑"菜单可以插入 / 删除行、插入 / 删除列（表头、对齐线与数据行一次改完，
  一步撤销；默认没有快捷键，设置页里可自己绑）；
- **状态栏**：左下角文件名（未保存时斜体带星号）、编码与换行符（`UTF-8 · LF`，旧编码文档
  标它的编码名）、统计文字；右下角明暗主题切换（日/月图标）与缩放控制
  （− / 百分比 / +，点击百分比复位），悬停有提示；
- **中文输入法完整支持**：预编辑文本带下划线、候选窗跟随光标、一次组字只占一步撤销
  （Wayland 原生 text-input 协议）；
- **粘贴 HTML → Markdown**：从网页、Word 复制的内容按剪贴板的 `text/html` 转成 Markdown
  再粘贴（链接、加粗、表格、内嵌图片落附件目录都在），粘贴即清理；复制的是纯文字时照旧；
- **崩溃恢复与继续上次**：未保存的修改约每两秒写一份草稿（系统状态目录，不碰原文件），
  崩溃（kill -9 / 断电前的写入都在盘上）后重新打开同一文档自动恢复并提示；退出时选
  "不保存"草稿随之作废；不带文件名启动 `typemark` 自动接续上次打开的文档；
- **细节**：拖选跨块、双击选词、三击选块，增量撤销（连打合并为一步）、
  未保存时文件名斜体带星号（标题栏加 `*` 前缀），Ctrl+Q / 关闭窗口先弹
  保存确认（保存并退出 / 不保存 / 取消，保存失败会显示原因并可重试）；打开、另存为
  走系统原生的文件对话框。

**命令行与 AI 助手**

- **不开窗口也能转**：`typemark export` / `import` / `clip` 在终端、脚本、CI 里转换文档、把网页存成
  Markdown，用的就是"文件"菜单里导入、导出的那一套代码，结果一致；退出码和 `--json` 方便脚本判断；
- **AI 助手直接调用**：`typemark mcp` 是一个 MCP 服务器（文档互转、网页存成 Markdown、LaTeX 转
  Word 原生公式 / MathML、Mermaid 图转 SVG、版本与格式信息五个工具），`typemark skill install`
  一条命令装好技能文件；Claude Code、Codex、Cursor、Gemini CLI、
  OpenCode、GitHub Copilot、ZCode 等 17 家助手外加通用目录都有现成预设，设置页"命令行与 AI"里选好助手，
  命令和配置片段一键复制；
- **只做转换**：MCP 服务器不开窗口，typemark 也不替你改助手的配置文件。

**界面语言**

- **中英双语**：界面、菜单、命令行帮助和报错都有简体中文和英文；默认跟随系统，设置 → 外观 → 通用 →
  语言里选固定的语言，改了立即生效并记住（配置项 `language`）。

**底层**

- **GPU 渲染**：Zed 官方 GPUI 0.3 框架，wgpu 后端走 Vulkan（Wayland / X11）；
- **大文档流畅**：正文与目录全部虚拟化，只构建可视区域的元素，滚动全程持平；文档按块惰性解析，
  内存只随文档缓慢增长——0.94MB / 12,420 块的文档常驻约 75MB，20MB / 26.8 万块约 160MB，源文件
  每多 1MB 大约多占 4.4MB；编辑只重新解析被编辑的块及相邻块，击键代价不随文档大小涨；
- **高性能**：启动到窗口出现实测约 0.23 秒（1MB 的文档约 0.29 秒）；空闲内存约 74MB（RSS，就是
  系统监视器里显示的数字；按共享页分摊的 PSS 约 67MB），其中进程私有的匿名内存只有约 16MB，其余是
  二进制、驱动和字体文件的映射页，多个窗口之间共享；空闲 CPU 接近 0。用不上的显卡驱动会自动跳过：
  双显卡机器上跳过不可用的 NVIDIA 驱动，有可用的 Vulkan 显卡时连 OpenGL 驱动栈也不加载（它常驻
  三十多 MB；想保留见[配置](#配置)里的 `TYPEMARK_ALLOW_GL`）；
- **零运行时依赖**：单个约 57MB 的二进制（按体积优化、去符号），Mermaid 不需要 Node，公式排版引擎
  （typst、mitex 规范和数学字体）也编在里面，不需要 LaTeX 发行版或浏览器；图片解码自带；
  语法高亮是内置的
  轻量词法分析，不引第三方解析器也不嵌 WebView。

<div align="center">

| 浅色阅读模式                         | 深色阅读模式                       | Live Preview（深色）                 |
| ------------------------------------ | ---------------------------------- | ------------------------------------ |
| ![浅色主题](docs/screenshots/light.png) | ![深色主题](docs/screenshots/dark.png) | ![Live Preview](docs/screenshots/live-preview.png) |

</div>

## 性能对比：typemark 与 Typora

同一台机器、同一份文档、各自的默认设置和默认窗口大小；Typora 于 2026-12-19、typemark 于 2026-12-20
实测：Arch Linux（内核 7.3.6）、KDE Plasma 6.8 Wayland、i5-13420H / 32GB / Intel 核显，typemark 0.1.6
对 Typora 1.14.9（Electron 42）。

| 指标 | typemark | Typora |
| --- | --- | --- |
| 安装体积 | 55 MB（单个可执行文件） | 405 MB |
| 进程数 | 1 | 7–8 |
| 启动到窗口出现：README（18 KB，含表格、代码块和 4 张图片） | 0.23 s | 0.67 s |
| 启动到窗口出现：0.94 MB / 12,420 块的文档 | 0.29 s | 0.67 s |
| 内存（PSS）：README（18 KB） | 约 67 MB | 约 700 MB |
| 内存（PSS）：0.94 MB / 12,420 块的文档 | 约 75 MB | 约 1.1 GB |
| 内存（RSS，系统监视器里显示的数字）：README（18 KB） | **约 74 MB** | 未单独记录 |
| 内存（RSS）：0.94 MB / 12,420 块的文档 | **约 81 MB** | 未单独记录 |
| 击键→上屏（0.2.1，只量"失效→上屏"这一段；打字 p50 / p95）：0.94 MB / 12,420 块的文档 | **1.1 / 1.7 ms**（0.2.0：2.5 / 3.8） | 未测（无现成通道） |
| 击键→上屏（同上）：5.13 MB / 67,180 块的文档 | **1.1 / 1.9 ms**（0.2.0：10.5 / 14.5） | 未测（无现成通道） |

- **启动**：从进程启动到合成器显示窗口，文件缓存已热，取 10 次（大文档 5 次）的中位数。
  typemark 窗口出现时文档已经排好版；Typora 打开大文档时窗口先出现，之后还在渲染
  （头三秒的 CPU 占用约 180%、115%、59%），实测启动后约 6 秒才降到 10% 以下（上一次测是 7–10 秒）。
- **内存**：窗口静置后的进程树 PSS 合计，共享库按比例分摊到各进程。RSS 是系统监视器里显示的
  常驻内存，共享页整个算进来、不摊派，所以比 PSS 大；Typora 的 RSS 没有单独记录（只会比它的 PSS
  更大）。typemark 的 PSS 里约 16 MB（大文档约 27 MB）是进程私有的匿名内存，其余是二进制（约 33 MB）、
  字体文件的映射页（约 10 MB）、Vulkan 驱动（约 4 MB）和少量系统库，开多个窗口时共享。共享页按
  进程数分摊，同一台机器上别的程序开着关着，typemark 的 PSS 会跟着浮动十几到二十几 MB——比较两个
  版本要在同一时段交替着测。
- **内存与文档大小**（2026-12-26 实测，同一轮里新旧版本交替启动，每档两轮取中位，静置 7 秒）：

  | 文档 | 0.2.0 常驻内存 | 0.2.1 常驻内存 |
  | --- | --- | --- |
  | README（约 68 KB，带截图） | 73 MB | 73 MB |
  | 0.94 MB / 12,420 块 | 81 MB | **75 MB** |
  | 5.13 MB / 67,180 块 | 138 MB | **90 MB** |
  | 10.27 MB / 134,143 块 | 210 MB | **113 MB** |
  | 20.54 MB / 267,973 块 | 357 MB | **160 MB** |

  0.2.1 起源文件每多 1 MB 大约多占 4.4 MB（0.2.0 是约 14 MB）：文档按块惰性解析，打开时只记下
  每块的源码区间，块进入视野才解析，解析缓存有上限。这部分是源文本、块区间表与高度表本身，
  和渲染无关。小文档两版持平。
- **击键→上屏**（2026-12-26 实测，typemark 0.2.0 对 0.2.1）：逐键直接走编辑路径（与真实击键的
  插入同一条处理代码），一键的代价分两段量——"编辑处理"是 edit 调用本身的墙钟时间，"失效→上屏"
  是 gpui 剖析器记的、从窗口被标记失效到上屏的那一段；每键 CPU 取自主线程。每档 100 键连打，
  在 CPU 频率顶稳的条件下测，箭头左边是 0.2.0、右边是 0.2.1：

  | 文档 / 打字位置 | 每键 CPU | 编辑处理 | 失效→上屏 p50 |
  | --- | --- | --- | --- |
  | README | 2.7 → 1.4 ms | 1.5 → 0.2 ms | 1.2 → 1.1 ms |
  | 0.94 MB / 开头 | 9.7 → 1.5 ms | 8.7 → 0.3 ms | 2.4 → 1.1 ms |
  | 0.94 MB / 中间 | 26.0 → 1.8 ms | 21.8 → 0.3 ms | 6.7 → 1.3 ms |
  | 5.13 MB / 开头 | 59.7 → 1.8 ms | 59.1 → 0.5 ms | 10.9 → 1.3 ms |
  | 5.13 MB / 中间 | 48.9 → 1.7 ms | 47.9 → 0.3 ms | 10.4 → 1.2 ms |
  | 10.27 MB / 开头 | 118.7 → 2.0 ms | 117.6 → 0.7 ms | 21.4 → 1.3 ms |
  | 10.27 MB / 中间 | 106.8 → 1.8 ms | 105.4 → 0.5 ms | 21.6 → 1.2 ms |
  | 20.54 MB / 开头 | 248.5 → **2.4 ms** | 246.9 → 1.1 ms | 42.1 → 1.1 ms |
  | 20.54 MB / 中间 | 231.2 → **3.2 ms** | 218.7 → 1.1 ms | 53.5 → 1.7 ms |

  0.2.0 每键仍要把整篇的派生表重拼一遍，编辑处理随文档大小线性涨；0.2.1 只重新解析被编辑的块及
  相邻块，这一段不再随文档变。"失效→上屏"在 0.2.0 里只占小头，0.2.1 降到 1.1 ~ 1.7 ms，各档
  基本持平。更早的数字（2026-12-24 的 0.94 MB p50 4 ms / p95 9 ms、5.13 MB p50 12 ms / p95 15 ms，
  全文重解析时的 7 / 12 ms 与 30 / 38 ms）只量了"失效→上屏"这一段，不含编辑处理。
  机器闲着、CPU 没顶频时（日常打字的情形）两版的数字都会变大：0.2.1 每键 CPU 4 ~ 7 ms、从编辑到上屏约 4.5 ~ 6.5 ms，0.2.0 在 20 MB 文档里仍是 220 ms 左右；小文档上这时差距不大（README 每键 CPU 7.3 → 4.2 ms）。benchmarks/ 里两套数字都有。
  首帧含预热（约 130 ms）。不含合成器到客户端的传输（亚毫秒级）；Typora 是 Electron，没有现成的
  剖析通道可比。测量与复现见 [benchmarks/](benchmarks/)。
- **空闲 CPU**（窗口可见、静置 20 秒）：打开上面那份带截图的 README 时 typemark 约 0%，
  Typora 约 12–15%（2026-12-18 实测）；把文档里的图片去掉后两者都接近 0。窗口不在屏幕上合成时
  （比如锁屏）Typora 也会降到 1% 以下——2026-12-19 这次重测就是在锁屏状态下跑的，
  Typora 读到 0.4%–0.6%。
- **口径**：数据只代表这一台机器和这两个版本。Typora 的功能面宽得多（插件、导出、多标签
  等），这里比的只是"打开并阅读一份 Markdown 文档"。
- **复现**：测量脚本、样例文档与完整步骤在 [benchmarks/](benchmarks/)，一条命令即可复核。
- **和 0.1.1 比**：0.1.1 的 typemark 是 42 MB、PSS 约 83 MB。0.1.2 之后加进了公式排版（typst + mitex）、
  设置页和导入导出，默认优化设置下二进制是 96 MB（去符号后 79 MB）；发布配置改成按体积优化
  （`opt-level = "z"`、fat LTO、去符号）之后是约 57 MB，代价是启动慢了几十毫秒（见"构建细节"）。
  内存中途走过一段弯路，分两步降了回来：
  - 一度涨到 PSS 123 MB / 133 MB：gpui 初始化 OpenGL 时 glvnd 把 NVIDIA 的 EGL 库也载入了
    （这台机器上并没有可用的 NVIDIA 设备），文档模型里的向量也留着解析时的冗余容量。现在没有可用
    的 NVIDIA 设备时连 EGL 一起跳过，加载完文档把解析期的空闲内存还给系统，模型按实际长度收紧——
    同一时段新旧对比各降约 25 MB；
  - 渲染框架起窗口时会把 Vulkan 和 OpenGL 两路显卡都枚举一遍再挑，OpenGL 那一路让 glvnd 把 Mesa 的
    gallium 和 LLVM 整个载进来，常驻三十多 MB，而真正用来画的是 Vulkan。现在有可用的 Vulkan 显卡时
    就跳过这一路：同一时段对比，RSS 从约 107–115 MB 降到 74–81 MB，PSS 从约 91–99 MB 降到 67–75 MB
    （就是表里的数字）；没有硬件 Vulkan 显卡的机器照旧，OpenGL 仍是退路（`TYPEMARK_ALLOW_GL=1`
    可以保留）。

## 安装

### Linux（安装程序）

从 [Releases](https://gitee.com/limbooh/typemark/releases) 下载 `typemark-v<版本>-linux-x64-setup.run`：

```bash
chmod +x typemark-v0.2.1-linux-x64-setup.run
./typemark-v0.2.1-linux-x64-setup.run          # 装到 ~/.local，不需要 root
sudo ./typemark-v0.2.1-linux-x64-setup.run     # 或装到 /usr/local，所有用户可用
```

安装程序会做这些事：把 `typemark` 放进 PATH（`~/.local/bin` 或 `/usr/local/bin`）；安装桌面入口
（开始菜单里搜 typemark）和多尺寸图标；把 `.md` / `.markdown` 的默认打开程序设为 typemark；
系统没有 `text/markdown` 类型定义时补上；刷新桌面缓存。

- 不想改默认打开程序：加 `--no-associate`；卸载：同一条命令加 `--uninstall`；`--help` 看全部选项
- Ubuntu / Debian、Red Hat 系（RHEL、Rocky、AlmaLinux、Fedora）和 Arch 的差别都由安装程序处理：
  缺 Vulkan / Wayland / xkbcommon 运行库时给出对应发行版的安装命令（apt / dnf / pacman），
  有 SELinux 的系统自动恢复文件上下文
- 系统要求：x86_64，glibc ≥ 2.30（Ubuntu 20.04 / Debian 11 / RHEL 9 及更新版本），Wayland 或 X11
  会话，Vulkan 驱动（没有独显时装 `mesa-vulkan-drivers` 走软件渲染即可），fontconfig 字体
- 免安装：下载 `typemark-v<版本>-linux-x64.tar.gz`，解压后直接 `./typemark 文档.md`
- 软件包与 AppImage：Debian / Ubuntu 可以装 `.deb`
  （[typemark_0.2.1_amd64.deb](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark_0.2.1_amd64.deb)，
  `sudo apt install ./typemark_0.2.1_amd64.deb`），桌面入口和软件商店用的元数据一并装好；
  或者用 [AppImage](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64.AppImage)
  （`chmod +x` 后直接运行，不改系统）
- 精简版（lite）：文件名带 `-lite` 的安装包没有 Word / PDF 导入导出和 Mermaid 图，公式保留，
  可执行文件小几 MB。Linux 上它和完整版装的是同一个 `typemark` 命令（后装的覆盖先装的），
  Windows 上可以并装；`typemark --version` 能看出装的是哪一份

安装程序、自检和命令行在 0.1.8 上已在 Arch、Ubuntu 20.04（glibc 2.31）、Ubuntu 22.04、AlmaLinux 9 上
实测（Ubuntu / AlmaLinux 是在临时搭的根文件系统里跑安装程序、自检和命令行转换，没有图形界面）；图形界面目前
只在 Arch（KDE Wayland）上实测。

### Windows

下载 `typemark-v<版本>-windows-x64-setup.exe` 双击安装：按当前用户安装到 `%LOCALAPPDATA%\Programs\typemark`，
不需要管理员权限；安装时可勾选是否把 `.md` 关联到 typemark。卸载用"设置 → 应用"或开始菜单里的卸载项。
安装包没有代码签名，SmartScreen 提示"已保护你的电脑"时点"更多信息 → 仍要运行"。需要 Windows 10 / 11 x64。

### 从源码构建

需要 Rust 1.85+（edition 2024）。

```bash
git clone <本仓库> typemark && cd typemark
cargo build --release
install -m 755 target/release/typemark ~/.local/bin/typemark
```

这样构建出的二进制只能在 glibc 不旧于构建机的系统上运行；要发给别人，用安装脚本打包，
`TYPEMARK_GLIBC=2.31 bash packaging/linux/build-installer.sh` 会改用 `cargo zigbuild`
（需要 [zig](https://ziglang.org) 和 `cargo install cargo-zigbuild`），产物在
`target/release/bundle/`，可在 Ubuntu 20.04 / Debian 11 / RHEL 9 及更新版本上运行。

手动装桌面入口（安装程序就是做这些）：

```bash
install -m 644 docs/typemark.desktop ~/.local/share/applications/typemark.desktop
install -D -m 644 docs/typemark.svg ~/.local/share/icons/hicolor/scalable/apps/typemark.svg
xdg-mime default typemark.desktop text/markdown text/x-markdown
update-desktop-database ~/.local/share/applications
```

（`.desktop` 模板里的 `Exec` 按实际安装路径修改。）

`.desktop` 里 `Exec` 用绝对路径（桌面启动器不依赖 PATH），`%f` 接收文件管理器传入的
文档；应用的 `app_id` 为 `typemark`，与 `.desktop` 的 `StartupWMClass` 一致，
KDE 才能把窗口归组到启动器。

## 使用

```bash
typemark README.md   # 打开指定文档
typemark             # 无参数用内置示例
typemark --dark      # 以深色主题启动
typemark --selfcheck # 不开窗的纯逻辑自检（解析 + 元素树构建）
```

- 默认是**预览模式**（只读）：拖选、点链接、目录定位，状态栏显示"预览模式"；
- 右上角的状态图标（眼睛 / 铅笔）、视图菜单或 `Ctrl+E` 切到**编辑模式**：点一下正文落下
  光标，光标所在块显示源码、其余保持渲染；没落光标时打字不生效，先点一下正文；
- 表格在编辑模式下不整块变源码，只动光标所在格；一行里比表头少写的格子点进去直接
  打字即可补齐；
- 保存用 `Ctrl+S` 写回原文件，`Ctrl+Shift+S` 另存为（还没有路径的文档，保存时会先问存在哪）；
  退出（`Ctrl+Q`、菜单、窗口关闭按钮）时有未保存修改会先确认。
- "文件"菜单底部的"关于 typemark"弹出对话框：应用图标、名称与版本、一句话介绍、运行环境、
  许可证和项目主页；`Esc`、点遮罩或"确定"关闭。
- 粘贴图片：预览模式下接到文末并滚过去，编辑模式下插在光标所在那一块后面，撤销一次即退；
  截图存成 `image-年月日-时分秒.扩展名`，复制、拖进来的文件保留原名，已有文件不会被覆盖；
  文字照旧按文字粘贴。
- 公式：`$…$` 是行内公式，`$$…$$` 单独成段时居中独占一行。预览模式下点一下公式整条选中，
  `Ctrl+C` 复制出来是线性文本，右键选"复制 LaTeX"拿到源码，或选"复制为 Word 公式"；
  编辑模式下光标所在的块显示公式源码。
- 导入、导出在"文件"菜单的"导入…" / "导出…"二级菜单里（悬停展开）：导出的 HTML / PDF / Word
  存到你选的位置；导入的 HTML / Word / PDF 转成 Markdown，写在源文件旁边（同名时加"（导入）"）
  并打开。Linux 上"复制为 Word 公式"需要系统里有 `wl-copy`（Wayland）或 `xclip`（X11）。

### 快捷键

菜单栏依次是"文件 / 编辑 / 视图"。下面是默认按键，每一条都能在 **设置 → 快捷键** 里改成自己的
组合键（搜索框里按动作名或按键找）：点一下右侧的按键，再按下新的组合键就录进去，立即生效并写回
配置文件；`Esc` 取消，`Backspace` 清除这一条；和别的动作用了同一组按键的标成橙色；改过的行可以
单独恢复默认，标题旁的 ↺ 整页恢复。不带 `Ctrl` / `Alt` / `Win` 的键只有功能键（`F3` 这类）能绑定，
否则会和打字冲突。

| 快捷键                     | 功能                              |
| -------------------------- | --------------------------------- |
| `Ctrl+O` / `Ctrl+S`        | 打开 / 保存                       |
| `Ctrl+Shift+S`             | 另存为                            |
| `Ctrl+E`                   | 预览 ↔ 编辑模式                   |
| `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` | 撤销 / 重做             |
| `Ctrl+X` / `C` / `V` / `A` | 剪切 / 复制 / 粘贴 / 全选（编辑模式；预览模式下 `Ctrl+V` 只粘贴图片） |
| `Ctrl+C`                   | 复制所选（预览模式）              |
| `Ctrl+Shift+C` / `Ctrl+Alt+C` | 复制全文纯文本 / 复制 Markdown 源码 |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 放大 / 缩小 / 重置缩放         |
| `Ctrl+1` .. `Ctrl+6`       | 标题 1–6（正文用右键菜单或"编辑"菜单）|
| `Ctrl+T`                   | 切换浅色 / 深色主题               |
| `Ctrl+B`                   | 显示 / 隐藏目录侧边栏             |
| `Ctrl+F`                   | 文档内查找（选中文字自动作为查找词） |
| `Tab` / `Shift+Tab`        | 编辑模式：缩进 / 反向缩进（表格里跳到下一格 / 上一格） |
| `F3` / `Shift+F3`          | 下一处 / 上一处（查找栏关着也能用） |
| `Ctrl+,`                   | 设置页（可搜索）                  |
| `Esc`                      | 取消退出确认 / 关闭关于对话框 / 关闭设置页 / 关闭查找栏 / 取消选择 / 关闭菜单 |
| `Ctrl+Q`                   | 退出（有未保存修改时先确认）      |

编辑模式下的鼠标：单击落光标（行首左侧留白也能落），按住拖动跨块选择，双击选词，
三击选整块，`Ctrl+点击` 打开链接。

## 命令行与 AI 助手

typemark 的转换不只在窗口里：导入、导出的那一套代码可以从命令行调用，也可以交给 AI 助手调用。方便在：

- **批量、自动化**：终端、shell 脚本、CI 里直接转，不用一个一个打开文件点菜单；
- **结果和窗口里一样**：PDF 的公式、表格、代码高亮和阅读时看到的一致，HTML、Word 也走同一套转换；
  不依赖 Pandoc、LaTeX 发行版、Node 或浏览器，装了 typemark 就有；
- **AI 助手替你干活**：对助手说一句话，它自己调用 typemark，不用你先导出、再把文件交给它。

### 命令行

```bash
typemark export 笔记.md                      # Markdown → PDF（不给 --to 就是 PDF；也可以 --to html / --to docx）
typemark import 报告.docx                    # Word → Markdown（HTML、PDF 同理，只取内容和结构）
cat a.md | typemark export - -o -            # 走管道：标准输入进，标准输出出（按 HTML）
typemark clip https://example.com/posts/hello -o hello.md   # 网页 → Markdown
```

- `export` / `import`：`convert` 的两个简写，方向明确时写起来更短——`export` 只从 Markdown 往外转
  （PDF / HTML / Word，不给 `--to` 就是 PDF），`import` 只把 HTML / Word / PDF 转成 Markdown。
- `convert`：两个方向都能转，用的就是"文件"菜单里导入、导出的那一套。Markdown 输入必须写 `--to`。
  不给 `-o` 时输出写在输入文件旁边，只换扩展名；已存在的文件要加 `--force` 才覆盖；
  `--json` 把结果按 JSON 输出，给程序读。
- `url`（别名 `clip`）：下载网页，只留文章正文（导航、侧栏、页脚、分享都去掉），相对链接补成绝对地址，
  标题、来源、作者、发布时间写进文档开头的属性区；地址是 PDF 时按 PDF 导入。下载走环境变量里的代理
  （`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`）。网页里的图片不下载，保持绝对地址。
- 退出码：`0` 成功，`1` 转换或下载失败，`2` 参数写错了；原因写在标准错误输出里。
  `typemark <子命令> --help` 看全部选项。

### 交给 AI 助手

typemark 装好以后，对助手说一句话就行：

| 你对助手说                                 | 助手调用 typemark                      |
| ------------------------------------------ | -------------------------------------- |
| "把 README.md 导出成 PDF"                  | `typemark export README.md`            |
| "把这份 Word 转成 Markdown，总结一下要点"  | `typemark import 报告.docx`            |
| "把这篇文章存进笔记库"                     | `typemark clip <网址> -o 笔记/文章.md` |

助手得先知道有 typemark 可用。有两种接法，可以都接：

- **技能文件**（最省事）：`typemark skill install` 把一份 SKILL.md 写进 `~/.agents/skills/typemark/`
  （Agent Skills 的约定，支持这个约定的助手会自己发现），里面写明了命令、例子和限制——助手就知道什么时候
  该用 typemark、怎么用。重启助手或让它重新加载技能后生效。
- **MCP 服务器**：`typemark mcp` 在标准输入输出上跑一个 MCP 服务器，提供五个工具——`convert_document`
  （文档互转）、`url_to_markdown`（网页存成 Markdown）、`latex_to_word_math`（LaTeX → Word 原生公式
  OMML / MathML / 线性文本）、`mermaid_to_svg`（Mermaid 图 → SVG，无浏览器依赖）、`typemark_info`
  （版本、支持的格式、各家助手的登记预设）。登记以后这些工具常驻在助手里，助手调用完直接拿到结果。

每家助手读技能的目录、登记 MCP 的写法都不一样，所以 typemark 自带预设——Claude Code、Codex、Cursor、
Gemini CLI、OpenCode、GitHub Copilot、Windsurf、Kiro、Cline、Roo Code、Goose、Amp、Factory Droid、TRAE、
Qwen Code、Kimi CLI、ZCode 这 17 家，外加多家共用的通用目录。`--for` 选一家，文件落到它的目录，
写法换成它的：

```bash
typemark skill list                    # 每家助手读技能的目录、登记 MCP 的位置
typemark skill install --for claude    # 装进 ~/.claude/skills/typemark/
typemark skill mcp --for codex         # 打印这一家登记 MCP 的写法：codex mcp add typemark -- typemark mcp
typemark skill mcp --for cursor        # 没有登记命令的，给可以直接粘的配置片段（JSON / TOML / YAML）
typemark skill show --for zcode        # 把生成的 SKILL.md 打印出来看
```

不想敲命令也行：**设置 → 命令行与 AI** 里选好助手，启动命令、配置片段、登记命令都能一键复制，技能文件
点一下"安装技能文件"就写到位；这一页还列着导出、导入、网页存成 Markdown 的命令行写法。

按 `mcpServers` 配置段登记的客户端（Cursor、Kiro 这类）写法如下，其他家的以 `typemark skill mcp --for`
的输出为准：

```json
{ "mcpServers": { "typemark": { "command": "typemark", "args": ["mcp"] } } }
```

typemark 只负责把文件放到位、把写法摆出来：不会替你改助手的配置文件；MCP 服务器也只做转换和存网页，
不开窗口。

## 界面语言

界面、菜单、设置页、命令行帮助和报错都有**简体中文**和**英文**两种。

- 默认**跟随系统**：Linux 看 `LANGUAGE`、`LC_ALL`、`LC_MESSAGES`、`LANG`，Windows 看当前用户的界面语言；
  系统是中文就用中文，是别的语言就用英文；
- 想固定一种：**设置 → 外观 → 通用 → 语言**里选"简体中文"或"English"，改了立即生效并记住，不用重启；
  对应配置文件里的 `language = "zh-CN"` 或 `"en"`（不写、或写 `"system"`，就是跟随系统）；
- 切换只换界面文字：打开的文档不动；还没打开过文件时，内置示例换成对应语言的那一份；
- 命令行、MCP 服务器和 `typemark skill` 生成的技能文件用的是同一个语言设置：想给只认英文的助手一份英文的
  技能文件，可以临时 `LC_ALL=en_US.UTF-8 typemark skill show`（前提是 `language` 跟随系统）。

## 配置

`~/.config/typemark/config.toml`（首次运行自动生成）：

```toml
# 附件目录：图片在文档同目录找不到时，依次到这些目录（相对当前文档目录）中查找。
# 例：Obsidian 的默认附件目录就是 attachments。
attachments = ["attachments"]

# NVIDIA 驱动筛选（仅 Linux）。默认在 NVIDIA 内核驱动没有可用的 DRM 卡时跳过它的
# Vulkan / EGL 初始化（没有设备却要几百毫秒，还常驻二十来 MB 内存）；设 "all" 加载全部驱动。
vulkan_icd = "auto"
```

Linux 上还有一个环境变量 `TYPEMARK_ALLOW_GL=1`：保留渲染框架的 OpenGL 初始化。默认有可用的 Vulkan
显卡时就跳过它（省三十多 MB 常驻内存）；万一窗口出不来或渲染异常，设上它再试。

下面这些项都有默认值，不写也行；在设置页（`Ctrl+,`）里改过才会写回来：

```toml
# 粘贴、拖入的图片存到哪（相对当前文档目录，也可以写绝对路径）。不写就是 attachments 的第一个。
attachments_dir = "attachments"
# 打开文档时的初始模式："preview"（默认）/ "edit"。
default_mode = "preview"
# 默认缩放，0.7–2.0。
zoom = 1.0
# 敲 ``` 时自动补上闭合围栏。
fence_autoclose = true
# 编辑时光标闪烁。
caret_blink = true
# 界面语言："system"（默认，跟随系统）/ "zh-CN" / "en"。
language = "system"
# 公式显示成 "typeset" 排版效果（默认），还是 "linear" 线性文本。
math_display = "typeset"
# 在设置页"快捷键"里改过的快捷键：动作标识 → 按键（写法同默认值，如 "ctrl-t"）；空串表示解除绑定。
# 没改过的不写，仍用默认；设置页里改过会自动写回这里。
[keybindings]
toggle_theme = "ctrl-alt-t"
```

图片解析顺序：`文档同目录 → attachments 配置的目录（依次）→ 占位框`。
Mermaid 渲染结果缓存在 `~/.cache/typemark/mermaid/`。

## 架构

```
markdown 源文本 ──editor.rs──▶ EditorBuf（全文 + 光标/选区/撤销栈，纯数据，可单测）
   │  table.rs：表格单元格的定位、补格、转义（纯逻辑，可单测）
   │  每次编辑后重新解析（高度表只重算变化的块，滚动位置按源码锚点恢复）
   │  pulldown-cmark（GFM：表格 / 删除线 / 任务列表 / frontmatter）
   ▼
Event 流 ──markdown.rs──▶ Vec<Block> 文档树 + 每个顶层块的源码区间
   ▼
render.rs ──▶ GPUI 元素树（div 嵌套 + StyledText 富文本段）
                │  行内：压平成 (全文, 片段列表, Vec<TextRun>)，字节精确切分，
                │        每个文字片段带着自己的源码区间（显示位置 ↔ 源码位置对应表）
                │  文本：DocText 自绘元素（指针形状 / 拖选 / 光标 / 几何登记表）
                │  光标所在块：同一段源码按该块的排版规格显示（Live Preview）
                │  表格：整表保持渲染，只有光标所在格显示行内源码
                │  公式：math/ 模块用 typst + mitex 在后台排版，取出字形列表后交给文字引擎逐个画；
                │        行内公式在文本流里放一段透明的占位，再按基线把字形画在占位上
                ▼
           GPU 绘制（gpui 0.3 + wgpu → Vulkan；Wayland / X11 窗口）
```

三个 GPUI 关键机制（写任何 GPUI 应用都会遇到，这里都有现成答案）：

1. **保留模式 + 重渲染**：View 实现 `Render`，`cx.notify()` 触发下一帧重跑 `render`；
   光标、文档树、滚动位置都是状态，改完 `notify` 即可。
2. **滚动容器必须 `.id()` 且滚动轴是 flex 主轴**：没有 `.id()` 编译期就报错；
   行向 flex 的滚动轴成了交叉轴，子元素被拉伸成容器高度，滚动范围恒为 0。
3. **富文本 = StyledText + TextRun**：`TextRun.len` 按 UTF-8 字节计，所有 run 长度
   之和必须恰好等于全文字节数（内部有 assert）。

GPUI 不内置文本输入控件，typemark 自己实现了光标、选区、增量撤销与 IME 接入
（`EntityInputHandler`，Wayland 下自己维护组字范围），加上"显示位置 ↔ 源码位置"
的对应表实现 Live Preview——想写自己的 GPUI 编辑器，这个仓库可以作为参考实现。

### 构建细节

渲染用 [gpui](https://gpui.rs)（Zed 官方 crates.io 版本，0.3.0 起）+
`gpui_platform` 接线平台（Wayland / X11，wgpu 渲染后端走 Vulkan）。Windows 用
`gpui_renderer_d3d11`（构建期编译着色器，发行包不再需要携带 HLSL 源码）。
依赖无需任何 vendored 补丁或本地修正，clone 后直接构建。

发布配置为体积优先：`opt-level = "z"`、fat LTO、单 codegen unit、`strip = true`，二进制
约 57 MB（默认设置是 96 MB）。实测代价是启动到窗口出现慢 25–45 毫秒、大文档里每次击键的 CPU
时间多约一成；想要速度优先就把 `opt-level` 改成 `"s"`（约 61 MB，比 `"z"` 快一成左右）或 `3`。

## Roadmap

想做但尚未实现的功能，先记下来，不排期，逐步实现。勾选框标出当前版本已经支持的部分。

- [x] **GFM**：表格、任务列表、删除线；
- [x] **Mermaid 内置渲染**（纯 Rust，23 种图）；
- [x] **脚注**：行内引用淡显，定义合并成文末汇总区；
- [x] **LaTeX 公式排版**（typst + mitex 本地排版，逐字形绘制，复制得线性文本）；
- [x] **目录大纲侧边栏**；
- [x] **文档内搜索**（查找栏，不做替换）；
- [x] **图片粘贴自动落盘 + 相对路径改写**：粘贴的图片自动存成文档旁边的文件，
  并在文档里写入相对路径；
- [x] **明 / 暗两套主题**；
- [ ] **自定义主题**：用 CSS 文件定义配色与字体；
- [x] **导出 PDF / HTML / Word**，**导入 HTML / Word / PDF**（Word 公式两个方向都是原生公式）；
- [ ] **多端一致的快捷键与菜单**（Windows 版仍是实验性质，macOS 未适配）；
- [x] **界面国际化**：中英双语，默认跟随系统，设置里即时切换（0.1.8）；
- [x] **对不熟悉 Markdown 语法的用户友好的编辑**：右键菜单和"编辑"菜单里直接插入标题级别、
  列表、代码块、表格、链接、图片；
- [x] **图片与 Mermaid 图表放大**：点击弹出可缩放的大图窗口；
- [x] **设置页**（Zed 风格，可搜索）：主题、默认模式、默认缩放、围栏自动补全、光标闪烁、
  默认附件目录在界面里改，存进配置文件；
- [x] **自定义快捷键**：每条快捷键（含默认没绑键的动作）都能在设置页里录成自己的组合键，
  撞车的按键有提示，可单独或整页恢复默认；
- [x] **设置里的语言选项**（0.1.8，随国际化一起做）；
- [x] **代码块语法高亮**（SQL、Rust、C、Python、JavaScript、JSON、Bash、TOML 等常用语言，
  阅读态与编辑态一致）；
- [x] **顺手的围栏输入**：敲出 ``` 自动补闭合围栏、退格成对删除，光标闪烁与图标化
  的模式切换（0.1.2）；
- [x] **命令行与 AI 助手**（0.1.8）：不开窗口的格式转换、把网页存成 Markdown、MCP 服务器、技能文件，
  设置页里能一键复制命令和配置；
- [x] **查找替换**（0.1.10）：正则、全词、区分大小写、全部替换、搜索历史；
- [x] **表格的行列命令**（0.1.10）：插入 / 删除行与列，编辑菜单与右键菜单；
- [x] **Callout**（0.1.10）：`> [!NOTE]` 这类提示块，Obsidian / GitHub 同款渲染；
- [x] **粘贴 HTML → Markdown**（0.1.10）：网页、Word 复制的内容粘贴即清理；
- [x] **崩溃恢复 + 重开上次的文件**（0.1.10）：草稿两秒一写，kill -9 不丢；
- [x] **状态栏编码与换行符**（0.1.10）；
- [x] **大文档的惰性文档模型**（0.2.1）：文档按块解析、进入视野才解析，编辑只动被编辑的块及
  相邻块——20 MB 文档常驻 160 MB，每键 CPU 不随文档大小涨。

其余已知短板（表格的拖拽把手、`[[笔记]]` 双链跳转、macOS 适配等）见[已知限制](#已知限制)。

## 版本计划

按小版本排期的待完善清单（依据 2026-12-21 的竞品调研：Gitee 上 41 个候选、深读 12 个）。
排序原则是[项目铁律](AGENTS.md)：体积与内存优先——每项落地前先量数字，砍依赖优于加依赖。

### 0.1.9 — 公式与解析补漏

对标 OpenIDEA（KaTeX 方案：五种定界符 + 误识别守卫 + 公式遮罩）与 TizuMark（983 条 LaTeX 补全）：

- [x] 段落中的多行 `$$…$$` 独立成块按块级公式排版；表格与段落里的 `<br>`/`<br/>`/`</br>` 渲染成换行；
  多行公式（`aligned` 等）的行距；线性文本模式下省略号/逗号后的间距（0.1.8-dev 已修）；
- [x] 表格单元格里 Shift+Enter 换行（写作 `<br>`，阅读态渲染成换行）；
- [x] `\(…\)`、`\[…\]` 定界符与 ```` ```math ```` 围栏块；
- [x] 行内 `$…$` 的货币守卫：`$5-$10` 按文字输出，屏幕与导出同一判定（OpenIDEA 的 Pandoc 式判定；
  `$5 and $10` 由 pulldown-cmark 内建守卫）；
- [x] 公式内的 Markdown 遮罩：`$a*b*c$` 里的 `*` 不触发强调（pulldown-cmark 内建）；
- [x] LaTeX 宏（`\newcommand`/`\def`，可带 `[n]` 参数）先展开再排版；
- [x] 打开旧编码文档（UTF-16、GBK / GB18030、Big5、Shift_JIS）只读识别；
  `encoding_rs` 已在依赖树里，没有新增依赖（对标 ChainNote）。

### 0.1.10 — 编辑器补课

对标 Rustdown（查找替换、表格把手）、Obsidian（callout）、轻墨（状态栏）、NoteLume（粘贴清理）：

- [x] 查找替换：正则、全词、区分大小写、全部替换、搜索历史（正则交 regex，依赖树里已有）；
- [x] 表格行列的插入 / 删除命令（编辑菜单 + 右键菜单；拖拽把手未做，留在已知限制里）；
- [x] callout（`> [!NOTE]` 这类；13 个种类，GitHub 渲染口径：导出里就是普通引用）；
- [x] 粘贴 HTML → Markdown（验证结论：gpui 剪贴板读不到 HTML——Wayland 只收 text/plain 两族
  mime、X11 没编 text/html atom；走 wl-paste / xclip / PowerShell 子进程读，转换复用导入器）；
- [x] 崩溃恢复：自动保存草稿（两秒节流）+ 重开上次的文件（对标轻墨的三轮 kill 测试，
  本机 Wayland 真机跑了四轮：kill 后恢复、保存清理、不保存放弃都过）；
- [x] 状态栏补编码与换行符显示。

### 0.1.11 — 分发与 AI 集成

对标 Rustdown（更新检查）、NoteLume（打包形态）、SoloMD（MCP）：

- [x] Linux 的 AppImage / deb 包 + Arch 的 PKGBUILD 入仓（AUR 发布要用 AUR 账号，仓库只维护
  PKGBUILD；AppImage 的 appimagetool 与 type2 runtime 需要自备到 `~/toolchains/appimage/`）；
- [x] 更新检查：读 Gitee 发行版列表比版本号，默认关（设置页可开；`ureq` 已是依赖）；
- [x] MCP 差异化工具：LaTeX → Word 公式 / MathML、Mermaid → SVG（都是进程内已有的能力）；
- [x] 网页转 Markdown 补真实样本：阮一峰博客、博客园文章（服务端渲染评论区）提取干净；
  公众号文章的直链没拿到——搜索引擎不给直链、搜狗微信路径已 404，等一条真实链接再验。

### 0.2.0 — 大文档性能

typemark 目前每次击键全文重新解析（高度表已增量）；Rustdown 击键只解析活动块，
Rymo 的块级增量实测 10 MB 文档 p50 4.1 ms。这一版的目标是把"大文档流畅"从口号变成数字：

- [x] 击键到出帧的延迟基准：输入 p50 / p95，1 MB / 5 MB 文档，进 benchmarks/ 与 README
  （对标 Quiet.md 的 PERFORMANCE.md）——增量解析后 0.94 MB 文档 p50 4 ms / p95 9 ms，
  5.13 MB 文档 p50 12 ms / p95 15 ms（2026-12-24 实测；全文重解析的基线是 7/12 与 30/38）。
  这两个数只量"失效→上屏"，不含编辑处理，0.2.1 起基准把两段分开报，见"性能对比"；
- [x] 块级增量解析：只重解析被编辑的块及其相邻块（文档树已带每块的源码区间；
  难点是列表/引用的延续行与脚注、引用式链接这类全篇定义；先出设计再动手）；
  拿不准一律退全文解析，模糊测试断言增量结果与全文一致；
- [x] 逐行切换的 Live Preview：列表、引用只切光标所在行（对标 Rymo/NoteFlow/Obsidian）；
- [x] lite / full 双构建：lite 去掉 Office/PDF 导入导出与 Mermaid（公式保留——typst 约 30MB
  是体积大头，用户拍板保公式，25MB 目标放弃；lite 50.4 MB / full 54.8 MB）；
- [x] 超大文档内存复核：0.94 MB 文档稳态 PSS 约 83 MB，5.13 MB 文档约 137 MB
  （约 +13 MB/MB，与此前"+10 MB/MB"同量级；2026-12-24 实测）。模型本身的开销，
  进一步下降在 0.2.1 靠文档惰性解析做到（见下）；

### 0.2.1 — 性能②：内存

0.2.0 每键还要把整篇派生表重拼一遍、缓冲区每键整篇拷贝，打开文档时整篇建树常驻。这一版把文档
模型改成惰性的：

- [x] 超大文档内存：文档按块惰性解析，块进入视野才解析——20 MB 文档常驻 357 → 160 MB，
  源文件每多 1 MB 多占 14 → 4.4 MB（2026-12-26 实测）；
- [x] 击键不随文档大小涨：编辑只解析被编辑的块及相邻块，派生表只拼接那一段——主线程每键
  CPU 在 20 MB 文档里 249 → 2.4 ms，文档中间与开头一样；
- [x] 基准补上"文档中间"的打字位置，并把编辑处理、失效→上屏、每键 CPU 分开报，数字回填
  "性能对比"与 benchmarks/；
- [ ] gpui 列表分块、行内 arena、换分配器：评估后没做——惰性解析之后它们的推演收益只剩
  各 1 ~ 3 MB，留在候选池，被抱怨时再评。

### 0.2.2 — 功能完善

对标 TizuMark、轻墨、SamMD、MarkFlowy：

- [ ] 演示模式；
- [ ] 命令面板；
- [ ] 快捷键进阶：键位方案导出 / 导入、录制支持不带修饰键的绑定与多键序列。

### 0.2.3 — 工作区①：文件

工作区是竞品调研看到的最大功能差距，按调研建议拆三步走，0.2.x 只走第一步：

- [ ] 最近文件列表；
- [ ] 文件在外部被修改后自动重载；
- [ ] 打开 / 拖入别的文档时，未保存修改先确认。

### 0.2.6 — 外观

- [ ] 自定义主题：用配置文件定义配色与字体；
- [ ] 跟随系统主题：浅 / 深自动切换。

### 0.3.0+ — 打磨与互操作（候选池，按反馈排序）

写作辅助（LaTeX / emoji 补全、专注模式、中文排版整理、写作 lint——写侧功能，等用户点名）；
工作区②库（文件夹侧栏、全库搜索、`[[双链]]`）与工作区③多开（多标签、版本历史）——都推高常驻
内存，从 0.2.x 挪到这里；更多语言的代码高亮（主要吃二进制体积）；用外部编辑器打开当前文档；
图片与文字混排、Mermaid 行内化；网络图片下载、动图多帧；附件目录增强（`${文件名}` 变量、内容哈希
去重、孤儿清理）；macOS 适配与多端快捷键；公式打磨（UnicodeMath 线性复制、可伸缩箭头、
`cases`/`aligned` 线性文本、Word 导入 LaTeX 清理、多行对齐公式导 Word 换矩阵式、mitex 升级审计）。

### 不追的

内置 AI（定位是"被 AI 调用"）；画板、图谱、Git 内置、插件系统；内置图床；八种界面语言；
签名与公证（要花钱，等有用户再说）。

## 已知限制

- 主力支持 Linux（Wayland / X11）；Windows 版是交叉编译的安装程序（NSIS，按当前用户安装，
  DirectX 渲染，着色器已内嵌），仍属实验性质，图形界面未在真实 Windows 上充分测试；macOS 未适配；
- 预览模式的选区不支持跨段落拖拽（逐段命中是自绘文本元素的边界）；编辑模式的拖动
  选择可以跨块，但进不了表格单元格；
- 编辑以纯文本方式进行：代码块里回车不自动缩进；图片、分隔线这类没有文字的块点击时
  落到块首或块尾；
- 表格的行列命令只在光标所在位置旁边生效（没有 Rustdown 那类悬浮的行列拖拽把手）；
  格内换行用 Shift+Enter，写作 `<br>`，阅读态渲染成换行；引用、列表里嵌套的表格不能就地编辑；
- 列表与引用已逐行切换（光标所在行源码，其余条目照常渲染）；段落、标题与代码块
  进入光标时仍是整块切源码；
- 正文里的图片独占一行，不与文字混排；动图只显示第一帧；网络图片不下载，显示说明框；
  代码块语法高亮只覆盖常用语言（SQL / Rust / C / Python / JS / JSON / Bash / TOML），
  其余语言单色显示；
- 深色主题下 Mermaid 图仍是浅色底（图按固定的配色渲染，不随主题变色）；
- 文件对话框走系统原生接口：Windows 是系统对话框，Linux 需要 xdg-desktop-portal（主流桌面都带），
  没有时退回 kdialog 或 zenity；两者都没有的话"打开…"没有反应；
- 导入只取内容和结构，不带版式：Word 里不靠样式做的格式（手工改字号当标题、空行排版）认不出来，
  艺术字、文本框、批注、修订都丢；PDF 导入拿不到图片和表格，多栏排版的阅读顺序可能乱；
  导入进来的上下标、下划线写成 `<sub>`、`<sup>`、`<u>` 行内 HTML，typemark 自己的预览按原文
  显示这些标签（导出和阅读器的显示正常）；
- 导出 Word 时常见公式都能转，个别命令（`\xrightarrow` 这类带标注的箭头、部分宏包命令）转不成
  Word 公式时按 LaTeX 源码放进公式；导出的 Word 文档只在 LibreOffice 里实测过，公式结构是按
  OOXML 规范核对的，还没有在真正的 Word 里验证；
- 导出的 Word 里，多行对齐的推导（`aligned`）在 LibreOffice 中每行 `=` 前面会多出一个 ¿：写法和 Word
  自己保存的一样，是 LibreOffice 导入公式时的毛病，在 Word 里还没有验证过；
- "复制为 Word 公式"放进剪贴板的是 Word 的 HTML 片段格式，粘贴效果还没有在真实 Word 上验证过；
- `[[笔记]]` 双链暂不支持跳转（`![[图片.png]]` 嵌入已支持）；
- 粘贴、拖入只收 png / jpg / gif / webp / bmp / svg 图片，TIFF 等阅读器显示不了的格式会提示并不插入；
- 公式在排版里是一个整体：行内公式放不进一行剩余宽度时整个挪到下一行，比一整行还宽时按字形边界
  折到下一行接着画；偏高的行内公式（`\dfrac`、行内的小矩阵）略微缩小，带下括号的这种缩到七成仍
  放不下时显示源码；块级公式比阅读列还宽时等比缩小；`\xrightarrow` 这类带标注的箭头不随标注拉长；
  不支持的命令（如 `\begin{Vmatrix}`）按源码显示并提示；
- 命令行、MCP 和技能文件的限制：
  - 只在 Linux 上实测过；Windows 上的命令行输出（从终端借控制台那一段）没有在真实 Windows 上验证过，
    macOS 没有构建；
  - 转换用的就是"文件"菜单里导入、导出的代码，上面关于导入、导出的限制原样适用：PDF 导入只拿得到文字，
    图片和表格带不过来；Word、HTML 只取内容和结构；
  - 网页转 Markdown 靠的是页面结构上的规律：正文容器按 class / id 里的常见词和链接比例来认，版式特别的
    页面可能多留下一点导航文字；靠脚本生成内容的页面（单页应用）转出来几乎是空的，这时会给出警告；
    要登录的页面给出警告，被人机验证拦下的页面直接报错，都不重试；网页里的图片不下载，保持绝对地址
    （Word 里的图片会解出来，放进附件目录）；
  - MCP 服务器只做转换和存网页，不会打开图形界面，也没有"用 typemark 打开这个文件"的工具；文字结果
    随 `preview` 只带回开头一段，全文要写成文件再读；
  - 技能文件只是一份 SKILL.md，靠助手自己读懂去调用命令行，不带脚本；各家助手读技能的目录和登记 MCP
    的写法以它们的官方文档为准，typemark 的预设只是把位置和写法摆出来、帮忙把文件放到位，不会替你改
    助手的配置文件；
- 界面语言目前有简体中文和英文两种（设置里"外观 → 语言"，或者配置里的 `language`）：
  - 系统是别的语言时按英文；Windows 上"跟随系统"读的是当前用户的界面语言，这一段只做了交叉编译检查，
    没有在真实 Windows 上跑过；
  - 英文界面在默认窗口大小下逐屏目检过，菜单、关于对话框、查找栏这些英文比中文长的地方已经改成跟着文字
    走，别的窗口大小下没有逐一检查；
  - 切换语言只换界面：打开的文档内容不动，内置示例会换成对应语言的那一份；导入导出时写进文档的占位
    文字、粘贴图片时的说明文字跟着界面语言走。

## 相关项目

- [Zed](https://zed.dev) 与 [GPUI](https://gpui.rs) —— 渲染框架与设计参照；
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) —— Markdown 解析；
- [mermaid-rs-renderer](https://crates.io/crates/mermaid-rs-renderer) —— Mermaid 的
  纯 Rust 渲染实现；
- [Typora](https://typora.io) / [Obsidian](https://obsidian.md) —— 阅读排版与
  Live Preview 交互的设计来源。

## 许可证

[MIT](LICENSE) © 2026 fuqiangnian

公式功能另外带进来的第三方资源——mitex 的规范文件（Apache-2.0）和 New Computer Modern Math
字体（GUST Font License 1.0）——各自的许可证和相对上游的改动见
[`src/math/spec/NOTICE.md`](src/math/spec/NOTICE.md)。

关键词：Markdown 编辑器、Markdown 阅读器、Live Preview、所见即所得、Typora、Obsidian、
GPU 渲染、GPUI、Linux 桌面应用、开源。
