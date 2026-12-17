<div align="center">

# typemark

**用 GPU 渲染的 Markdown 阅读器，带 Live Preview 原地编辑。**

*Typemark is a GPU-rendered Markdown reader & editor for Linux — Typora-style
typography for reading, Obsidian-style in-place editing for writing —
built with Zed's [GPUI](https://gpui.rs) framework.*

`type`(排版) + `mark`(down) —— 排好版的 Markdown。

**[English](README.en.md)**

### 下载 v0.1.0

**[Linux 安装程序（.run）](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-linux-x64-setup.run)**
· [Linux 免安装（.tar.gz）](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-linux-x64.tar.gz)
· **[Windows 安装程序（.exe）](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-windows-x64-setup.exe)**
· [全部版本](https://gitee.com/limbooh/typemark/releases)

</div>

<img src="docs/screenshots/demo.gif" alt="typemark 演示：点进段落原地编辑、中文输入法组字、列表自动续写、Mermaid 内置渲染" width="100%">

现有的 Markdown 工具大多在两个方向上妥协：双栏编辑器的"源码 + 预览"两张皮，
改一处跳一处；全功能套件又背着 Electron 和上百 MB 的运行时。
typemark 选了第三条路——**默认就是排好版的纸**，想改哪里，点进去直接改，
其余内容保持渲染不动。单二进制、原生窗口、GPU 直渲。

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
- **Mermaid 内置渲染**：纯 Rust 实现（23 种图），不依赖 Node、浏览器或 mmdc；
- **YAML frontmatter** 自动跳过，Obsidian 笔记直接打开不乱排版；
- **拖选与复制**：按住拖动逐字选择，单击粗体/斜体/删除线/行内代码自动选中该片段，
  双击整段或整块代码，代码块内可跨行拖选，Ctrl+C 复制所选、Ctrl+Shift+C 复制全文、
  Ctrl+Alt+C 复制源码。

**编辑**

- **Live Preview 原地编辑**：默认是只读的预览模式；Ctrl+E 切换后，光标所在的块按
  Markdown 源码形态显示（语法符号淡显、行内样式保留、排版规格不变），其余块照常渲染；
  光标移走，该块立刻回到渲染效果；
- **按块结构工作的按键**：段落/标题回车另起一块；列表、引用回车自动续写标记
  （`3. `、`- `、`> `、`- [ ] `），空项再按回车退出列表；代码块里回车只换行；
  行首退格去标记或并块；方向键/Home/End/翻页在折行与块之间连续移动，
  光标移动时视图自动跟随；
- **不记语法也能排版**：右键菜单或"编辑"菜单直接插入标题（Ctrl+1..6）、无序 / 有序 /
  任务列表、引用、代码块、表格模板、链接和图片；再点一次同类标记就取消；
- **表格就地编辑**：表格永远保持画好的样子，只在光标所在格里显示该格的行内源码；
  Enter 跳下一行同列格、Tab 跳下一格、末行末格按 Enter/Tab 新增行；单元格里
  输入的 `|` 自动转义、粘贴的多行文本自动并成一行，表格不会被弄坏；
- **中文输入法完整支持**：预编辑文本带下划线、候选窗跟随光标、一次组字只占一步撤销
  （Wayland 原生 text-input 协议）；
- **细节**：拖选跨块、双击选词、三击选块，增量撤销（连打合并为一步）、
  未保存时文件名斜体带星号（标题栏加 `*` 前缀），Ctrl+Q / 关闭窗口先弹
  保存确认（保存并退出 / 不保存 / 取消，保存失败会显示原因并可重试）。

**底层**

- **GPU 渲染**：Zed 开源的 GPUI 框架，blade 后端走 Vulkan（Wayland / X11）；
- **大文档流畅**：正文与目录全部虚拟化，只构建可视区域的元素，内存与流畅度不随文档
  大小增长——0.9MB / 12420 块的文档实测约 88MB 内存、滚动全程持平；
- **轻与快**：冷启动到首帧实测约 0.25 秒（双显卡机器上自动跳过不可用的 NVIDIA Vulkan
  驱动，可用时可配置关闭）、空闲内存约 35MB、空闲 CPU 接近 0；
- **零运行时依赖**：单二进制，Mermaid 不需要 Node，图片解码自带，不做语法高亮也
  不嵌 WebView。

<div align="center">

| 浅色阅读模式                         | 深色阅读模式                       | Live Preview（深色）                 |
| ------------------------------------ | ---------------------------------- | ------------------------------------ |
| ![浅色主题](docs/screenshots/light.png) | ![深色主题](docs/screenshots/dark.png) | ![Live Preview](docs/screenshots/live-preview.png) |

</div>

## 安装

### Linux（安装程序）

从 [Releases](https://gitee.com/limbooh/typemark/releases) 下载 `typemark-v<版本>-linux-x64-setup.run`：

```bash
chmod +x typemark-v0.1.0-linux-x64-setup.run
./typemark-v0.1.0-linux-x64-setup.run          # 装到 ~/.local，不需要 root
sudo ./typemark-v0.1.0-linux-x64-setup.run     # 或装到 /usr/local，所有用户可用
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

安装程序和二进制自检已在 Arch、Ubuntu 22.04、AlmaLinux 9 上实测；图形界面目前只在 Arch（KDE Wayland）上实测。

### Windows

下载 `typemark-v<版本>-windows-x64-setup.exe` 双击安装：按当前用户安装到 `%LOCALAPPDATA%\Programs\typemark`，
不需要管理员权限；安装时可勾选是否把 `.md` 关联到 typemark。卸载用"设置 → 应用"或开始菜单里的卸载项。
安装包没有代码签名，SmartScreen 提示"已保护你的电脑"时点"更多信息 → 仍要运行"。
安装目录里的 `src\platform\windows\` 目录不要删（首次启动时编译着色器要用）。需要 Windows 10 / 11 x64。

### 从源码构建

需要 Rust 1.85+（edition 2024）。

```bash
git clone <本仓库> typemark && cd typemark
cargo build --release
install -m 755 target/release/typemark ~/.local/bin/typemark
```

仓库自带两份 vendored 依赖（`vendor/gpui`、`vendor/xattr`，与 crates.io 同版本、
只改少量处，见"[构建细节](#构建细节)"），clone 后无需任何额外步骤。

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
- 顶栏右侧"预览｜编辑"开关、视图菜单或 `Ctrl+E` 切到**编辑模式**：点一下正文落下
  光标，光标所在块显示源码、其余保持渲染；没落光标时打字不生效，先点一下正文；
- 表格在编辑模式下不整块变源码，只动光标所在格；一行里比表头少写的格子点进去直接
  打字即可补齐；
- 保存用 `Ctrl+S` 写回原文件；退出（`Ctrl+Q`、菜单、窗口关闭按钮）时有未保存修改会
  先确认。

### 快捷键

| 快捷键                     | 功能                              |
| -------------------------- | --------------------------------- |
| `Ctrl+O` / `Ctrl+S`        | 打开 / 保存                       |
| `Ctrl+E`                   | 预览 ↔ 编辑模式                   |
| `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` | 撤销 / 重做             |
| `Ctrl+X` / `C` / `V` / `A` | 剪切 / 复制 / 粘贴 / 全选（编辑模式） |
| `Ctrl+C`                   | 复制所选（预览模式）              |
| `Ctrl+Shift+C` / `Ctrl+Alt+C` | 复制全文纯文本 / 复制 Markdown 源码 |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | 放大 / 缩小 / 重置缩放         |
| `Ctrl+1` .. `Ctrl+6`       | 标题 1–6（正文用右键菜单或"编辑"菜单）|
| `Ctrl+T`                   | 切换浅色 / 深色主题               |
| `Ctrl+B`                   | 显示 / 隐藏目录侧边栏             |
| `Esc`                      | 取消退出确认 / 取消选择 / 关闭菜单 |
| `Ctrl+Q`                   | 退出（有未保存修改时先确认）      |

编辑模式下的鼠标：单击落光标（行首左侧留白也能落），按住拖动跨块选择，双击选词，
三击选整块，`Ctrl+点击` 打开链接。

## 配置

`~/.config/typemark/config.toml`（首次运行自动生成）：

```toml
# 附件目录：图片在文档同目录找不到时，依次到这些目录（相对当前文档目录）中查找。
# 例：Obsidian 的默认附件目录就是 attachments。
attachments = ["attachments"]

# Vulkan 驱动筛选（仅 Linux）。默认在 NVIDIA 内核驱动没有可用的 DRM 卡时跳过它的
# Vulkan 初始化（没有设备却要几百毫秒）；设 "all" 加载全部驱动。
vulkan_icd = "auto"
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
                ▼
           GPU 绘制（blade → Vulkan；Wayland / X11 窗口）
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

仓库自带两份 vendored 依赖（与 crates.io 同名同版本，各自只改一两处，
由根 `Cargo.toml` 的 `[patch.crates-io]` 指向），升级上游时需重新拷贝并保留改动：

- **`vendor/gpui`**（0.2.2）四处本地修正：
  1. Linux 按族名加载字体时放行彩色 emoji 字体（上游会把它踢出字体库，emoji 只能走
     全系统缺字回退，一次加载几百个字体文件，内存多占 100MB+）；
  2. 列表滚轮一格 20px → 55px（读长文时鼠标滚轮太迟钝）；
  3. Wayland 后端在座位能力变化时新建 `zwp_text_input_v3` 前先禁用并销毁旧对象
     （上游不销毁，合成器把输入法事件发给新旧所有对象，上屏文字重复入文）；
  4. Windows 运行时着色器的 HLSL 路径优先取可执行文件旁的 `src/platform/windows/`
     （上游写死 `CARGO_MANIFEST_DIR`，交叉编译的发行包不带源码树就无法渲染）；
- **`vendor/xattr`**（0.2.3）：引用了 Linux libc 没有的 `ENOATTR`
  （Linux 上同义 errno 是 `ENODATA`），上游依赖链无法降级 libc，本地修正；
- blade（渲染后端）会把 `termcolor` 特性 workspace 级统一打开，使依赖图里的
  naga 27 撞上 `String: WriteColor` 编译错误，本包显式依赖 `naga@27.0.3` 并开启
  `termcolor` 统一修复（见 `Cargo.toml`）。

发布构建默认开 thin LTO + 单 codegen unit（阅读器每帧都跑热路径，实测能再挤出
两三成帧耗时）。

## Roadmap

想做但尚未实现的功能，先记下来，不排期，逐步实现。括号里标“已有”的是当前版本
已经支持的部分。

- **GFM + 脚注 + 任务列表 + 数学公式（KaTeX）+ Mermaid 图表缩放弹框全屏查看**：
  （GFM 表格、任务列表和 Mermaid 内置渲染已有）待做脚注、数学公式、图表缩放 / 全屏查看；
- **大纲侧栏、文档内搜索、源码模式切换（`Cmd/Ctrl + /`）**：（目录大纲侧栏已有）
  待做文档内搜索和源码模式；
- **图片粘贴自动落盘 + 相对路径改写**：粘贴的图片自动存成文档旁边的文件，
  并在文档里写入相对路径；
- **主题系统（明 / 暗 + 自定义 CSS）**：（明 / 暗两套主题已有）待做自定义 CSS；
- **导出 PDF / HTML / Word**；
- **多端一致的快捷键与菜单**；
- **国际化**（中文 / 英文界面）；
- **对不熟悉 Markdown 语法的用户友好的编辑**：右键菜单和"编辑"菜单里直接插入标题级别、
  列表、代码块、表格、链接、图片；
- **图片与 Mermaid 图表放大**：点击弹出可缩放的大图窗口；
- **设置菜单**：主题、语言、默认模式（预览 / 编辑）等常用选项在界面里改，存进配置文件；
- **代码块语法高亮**（SQL、Python、Rust、JavaScript 等常用语言）；
- **自定义主题**：用 CSS 文件定义配色与字体。

## 已知限制

- 主力支持 Linux（Wayland / X11）；Windows 版是交叉编译的安装程序（NSIS，按当前用户安装，
  DirectX 渲染），仍属实验性质：安装目录里的 `src\platform\windows\` 存放着色器源码，首次启动时
  现场编译，不要删除；macOS 未适配；
- 预览模式的选区不支持跨段落拖拽（逐段命中是自绘文本元素的边界）；编辑模式的拖动
  选择可以跨块，但进不了表格单元格；
- 编辑以纯文本方式进行：代码块里回车不自动缩进；图片、分隔线这类没有文字的块点击时
  落到块首或块尾；
- 表格编辑只到单元格这一层，没有插入/删除行列的命令（加行靠末行 Enter 或末格 Tab，
  删行得删源码）；引用、列表里嵌套的表格不能就地编辑；
- 光标进入列表或引用块时，整块换成源码形态（Obsidian 是逐行切换，这里是逐块切换）；
- 正文里的图片独占一行，不与文字混排；动图只显示第一帧；网络图片不下载，显示说明框；
  代码块不做语法高亮；
- 文件对话框依赖 kdialog 或 zenity（KDE 默认带 kdialog），都没有时"打开…"无反应；
- `[[笔记]]` 双链暂不支持跳转（`![[图片.png]]` 嵌入已支持）。

## 相关项目

- [Zed](https://zed.dev) 与 [GPUI](https://gpui.rs) —— 渲染框架与设计参照；
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) —— Markdown 解析；
- [mermaid-rs-renderer](https://crates.io/crates/mermaid-rs-renderer) —— Mermaid 的
  纯 Rust 渲染实现；
- [Typora](https://typora.io) / [Obsidian](https://obsidian.md) —— 阅读排版与
  Live Preview 交互的设计来源。

## 许可证

[MIT](LICENSE) © 2026 fuqiangnian
