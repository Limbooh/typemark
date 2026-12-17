<div align="center">

# typemark

**A GPU-rendered Markdown reader with Live Preview in-place editing.**

*Typemark is a GPU-rendered Markdown reader & editor for Linux — Typora-style
typography for reading, Obsidian-style in-place editing for writing —
built with Zed's [GPUI](https://gpui.rs) framework.*

`type` (typography) + `mark`(down) — Markdown, properly typeset.

**[简体中文](README.md)**

### Download v0.1.0

**[Linux installer (.run)](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-linux-x64-setup.run)**
· [Linux portable (.tar.gz)](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-linux-x64.tar.gz)
· **[Windows installer (.exe)](https://gitee.com/limbooh/typemark/releases/download/v0.1.0/typemark-v0.1.0-windows-x64-setup.exe)**
· [All releases](https://gitee.com/limbooh/typemark/releases)

</div>

<img src="docs/screenshots/demo.gif" alt="typemark demo: click into a paragraph to edit it in place, Chinese IME composition, list auto-continuation, built-in Mermaid rendering" width="100%">

Most Markdown tools compromise in one of two directions: split-pane editors keep
"source" and "preview" as two separate panes that jump around as you edit, while
full-featured suites carry an Electron runtime of hundreds of megabytes.
typemark takes a third path — **by default you are reading a typeset page; to change
something, click into it and type**, and everything else stays rendered.
A single binary, a native window, rendered directly on the GPU.

## Features

**Reading**

- **Typora-style typography**: white centered reading column, leveled headings,
  inline bold/italic/strikethrough/code, GFM tables, task lists, nested blockquotes,
  code blocks with a language badge; light (GitHub light) and dark (GitHub dark)
  themes; 0.7×–2.0× zoom;
- **Outline sidebar**: click to jump, the current section is highlighted as you
  scroll, width is draggable, long titles scroll horizontally;
- **Clickable links**: external links open in the system browser, in-document
  anchors `#heading` scroll into view and highlight in the outline;
- **Images**: local images at natural size (scaled down to fit the reading column),
  decoded in the background at "display size × device pixel ratio", 24 MB LRU bitmap
  cache; SVG vector rendering; Obsidian's `![[image.png]]` embeds with an
  attachment-directory fallback;
- **Built-in Mermaid rendering**: pure Rust (23 diagram types), no Node, browser or
  mmdc required;
- **YAML frontmatter** is skipped automatically — open Obsidian notes directly;
- **Selection and copy**: drag to select character by character, click bold / italic
  / strikethrough / inline code to select that span, double-click a paragraph or a
  whole code block, drag across lines inside code blocks; Ctrl+C copies the
  selection, Ctrl+Shift+C the plain text of the whole document, Ctrl+Alt+C the
  Markdown source.

**Editing**

- **Live Preview in-place editing**: read-only preview by default. Press Ctrl+E and
  the block under the caret is shown as Markdown source (syntax characters dimmed,
  inline styles and typography kept) while every other block stays rendered; move
  the caret away and the block snaps back to its rendered form;
- **Block-aware keys**: Enter in a paragraph or heading starts a new block; lists and
  quotes continue their markers (`3. `, `- `, `> `, `- [ ] `), and Enter on an empty
  item exits the list; Enter inside code only inserts a newline; Backspace at the
  start of a line removes a marker or joins blocks; arrows / Home / End / PageUp /
  PageDown move continuously across wrapped lines and blocks, and the view follows
  the caret;
- **Format without memorizing syntax**: insert headings (Ctrl+1..6), bullet / ordered /
  task lists, quotes, code blocks, table templates, links and images from the context
  menu or the Edit menu; clicking the same marker again removes it;
- **In-place table editing**: tables always stay drawn; only the cell under the
  caret shows its inline source. Enter moves to the same column in the next row, Tab
  to the next cell, Enter/Tab in the last cell appends a row; `|` typed inside a
  cell is escaped and pasted multi-line text is merged into one line, so a table
  can't be broken by accident;
- **Full CJK input-method support** (Wayland text-input protocol): pre-edit text is
  underlined, the candidate window follows the caret, and one composition is a
  single undo step;
- **Details**: drag selection across blocks, double-click selects a word,
  triple-click a block; incremental undo with consecutive typing merged into one
  step; unsaved documents get an italic file name with an asterisk (and a `*` prefix
  in the title bar); Ctrl+Q / closing the window asks whether to save first
  (save & quit / discard / cancel; a failed save shows the reason and can be retried).

**Under the hood**

- **GPU rendering**: Zed's open-source GPUI framework with the blade backend on
  Vulkan (Wayland / X11);
- **Smooth on large documents**: the body and the outline are fully virtualized —
  only visible elements are built, so memory and smoothness don't grow with the
  document (a 0.9 MB / 12,420-block document measured about 88 MB of memory with
  flat scroll performance);
- **Light and fast**: about 0.25 s cold start to first frame (on hybrid-GPU machines the
  unusable NVIDIA Vulkan driver is skipped automatically; set `vulkan_icd = "all"` to
  disable), ~35 MB idle memory, near-zero idle CPU;
- **Zero runtime dependencies**: a single binary, Mermaid without Node, built-in
  image decoding, no syntax-highlighting engine and no WebView.

<div align="center">

| Light reading mode                         | Dark reading mode                       | Live Preview (dark)                 |
| ------------------------------------------ | -------------------------------------- | ------------------------------------ |
| ![Light theme](docs/screenshots/light.png) | ![Dark theme](docs/screenshots/dark.png) | ![Live Preview](docs/screenshots/live-preview.png) |

</div>

## Install

### Linux (installer)

Download `typemark-v<version>-linux-x64-setup.run` from
[Releases](https://gitee.com/limbooh/typemark/releases):

```bash
chmod +x typemark-v0.1.0-linux-x64-setup.run
./typemark-v0.1.0-linux-x64-setup.run          # install to ~/.local, no root needed
sudo ./typemark-v0.1.0-linux-x64-setup.run     # or to /usr/local, for all users
```

The installer puts `typemark` on your PATH (`~/.local/bin` or `/usr/local/bin`),
installs a desktop entry (search for typemark in your application menu) and icons in
several sizes, sets typemark as the default application for `.md` / `.markdown`,
registers the `text/markdown` MIME type if the system lacks it, and refreshes the
desktop caches.

- `--no-associate` leaves the default application alone; `--uninstall` removes typemark
  with the same command; `--help` lists all options
- Ubuntu / Debian, the Red Hat family (RHEL, Rocky, AlmaLinux, Fedora) and Arch differ
  in package names, cache tools and SELinux — the installer handles all of that: when
  a Vulkan / Wayland / xkbcommon runtime library is missing it prints the install
  command for your distribution (apt / dnf / pacman), and on SELinux systems it
  restores file contexts
- Requirements: x86_64, glibc ≥ 2.30 (Ubuntu 20.04 / Debian 11 / RHEL 9 or newer),
  a Wayland or X11 session, a Vulkan driver (`mesa-vulkan-drivers` gives you a
  software renderer on machines without a dedicated GPU) and fontconfig fonts
- Portable: download `typemark-v<version>-linux-x64.tar.gz`, unpack it and run
  `./typemark document.md`

The installer and the binary's self-check have been tested on Arch, Ubuntu 22.04 and
AlmaLinux 9; the GUI has so far only been tested on Arch (KDE Wayland).

### Windows

Download `typemark-v<version>-windows-x64-setup.exe` and run it: it installs per user
into `%LOCALAPPDATA%\Programs\typemark` and needs no administrator rights; you can
tick a box to associate `.md` files with typemark. Uninstall from
"Settings → Apps" or via the Start menu entry. The installer is not code-signed, so
SmartScreen may show "Windows protected your PC" — click "More info → Run anyway".
Do not delete the `src\platform\windows\` directory inside the install directory
(shaders are compiled from it on first launch). Requires Windows 10 / 11 x64.

### Build from source

Requires Rust 1.85+ (edition 2024).

```bash
git clone <this repository> typemark && cd typemark
cargo build --release
install -m 755 target/release/typemark ~/.local/bin/typemark
```

The repository ships two vendored dependencies (`vendor/gpui` and `vendor/xattr`, same
versions as on crates.io with a few local fixes — see [Build notes](#build-notes));
nothing else to do after cloning.

A binary built this way only runs on systems whose glibc is not older than the build
machine's. To hand it to other people, package it with the installer script:
`TYPEMARK_GLIBC=2.31 bash packaging/linux/build-installer.sh` switches to
`cargo zigbuild` (needs [zig](https://ziglang.org) and
`cargo install cargo-zigbuild`); the output lands in `target/release/bundle/` and runs
on Ubuntu 20.04 / Debian 11 / RHEL 9 and newer.

To install the desktop entry by hand (this is what the installer does):

```bash
install -m 644 docs/typemark.desktop ~/.local/share/applications/typemark.desktop
install -D -m 644 docs/typemark.svg ~/.local/share/icons/hicolor/scalable/apps/typemark.svg
xdg-mime default typemark.desktop text/markdown text/x-markdown
update-desktop-database ~/.local/share/applications
```

(Edit the `Exec` line of `docs/typemark.desktop` to match the install path.)

`Exec` uses an absolute path (the launcher doesn't depend on PATH) and `%f` receives
the document passed by the file manager. The app's `app_id` is `typemark`, matching
the `.desktop` file's `StartupWMClass`, which is what lets KDE group its windows under
the launcher.

## Usage

```bash
typemark README.md   # open a document
typemark             # no arguments: built-in sample
typemark --dark      # start with the dark theme
typemark --selfcheck # headless logic self-check (parsing + element tree)
```

- The default is **preview mode** (read-only): select, click links, navigate with the
  outline; the status bar shows "预览模式";
- Switch to **edit mode** with the "预览｜编辑" switch at the top right, the View menu
  or `Ctrl+E`: click into the text to place the caret; the block under the caret shows
  its source while everything else stays rendered. Typing does nothing until the caret
  is placed, so click into the text first;
- Tables never turn into source as a whole in edit mode — only the cell under the
  caret; a cell missing from a short row can be filled in by clicking into it and
  typing;
- `Ctrl+S` writes back to the file; on exit (`Ctrl+Q`, the menu, the window close
  button) unsaved changes are confirmed first.

### Shortcuts

| Shortcut                     | Action                              |
| ---------------------------- | ----------------------------------- |
| `Ctrl+O` / `Ctrl+S`          | Open / Save                         |
| `Ctrl+E`                     | Toggle preview ↔ edit mode          |
| `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` | Undo / Redo               |
| `Ctrl+X` / `C` / `V` / `A`   | Cut / Copy / Paste / Select all (edit mode) |
| `Ctrl+C`                     | Copy selection (preview mode)       |
| `Ctrl+Shift+C` / `Ctrl+Alt+C` | Copy whole document as plain text / as Markdown |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset             |
| `Ctrl+1` .. `Ctrl+6`       | Heading 1–6 (paragraph via context / Edit menu) |
| `Ctrl+T`                     | Toggle light / dark theme           |
| `Ctrl+B`                     | Show / hide the outline sidebar     |
| `Esc`                        | Cancel quit prompt / clear selection / close menu |
| `Ctrl+Q`                     | Quit (asks first if there are unsaved changes) |

Mouse in edit mode: click places the caret (the left margin of a line works too),
drag selects across blocks, double-click selects a word, triple-click selects a
block, `Ctrl+click` opens a link.

## Configuration

`~/.config/typemark/config.toml` (created on first run):

```toml
# Attachment directories: when an image isn't next to the document, these
# directories (relative to the document's directory) are tried in order.
# Example: Obsidian's default attachment directory.
attachments = ["attachments"]

# Vulkan driver filtering (Linux only). By default the NVIDIA driver is skipped
# when its kernel module has no usable DRM card (it would spend hundreds of
# milliseconds initializing with no device); set "all" to load every driver.
vulkan_icd = "auto"
```

Image lookup order: `document directory → the configured attachment directories (in order) → placeholder`.
Mermaid render results are cached in `~/.cache/typemark/mermaid/`.

## Architecture

```
markdown source ──editor.rs──▶ EditorBuf (full text + caret/selection/undo stack; pure data, unit-testable)
   │  table.rs: locating, padding and escaping of table cells (pure logic, unit-testable)
   │  re-parsed after every edit (only changed blocks get their height recomputed,
   │  scroll position is restored by source anchor)
   │  pulldown-cmark (GFM: tables / strikethrough / task lists / frontmatter)
   ▼
Event stream ──markdown.rs──▶ Vec<Block> document tree + source range of every top-level block
   ▼
render.rs ──▶ GPUI element tree (nested divs + StyledText rich text)
                │  inline: flattened into (full text, span list, Vec<TextRun>), split by bytes;
                │        every text span carries its source range (display position ↔ source position map)
                │  text: DocText custom element (pointer shape / drag selection / caret / geometry registry)
                │  block under the caret: the same source shown with that block's typography (Live Preview)
                │  tables: stay rendered, only the cell under the caret shows its inline source
                ▼
           GPU paint (blade → Vulkan; Wayland / X11 window)
```

Three GPUI mechanics that every GPUI application runs into — all with working answers here:

1. **Retained mode + re-render**: a view implements `Render`; `cx.notify()` triggers a
   re-run of `render` on the next frame. Caret, document tree and scroll position are
   all state — change them and call `notify`.
2. **A scroll container needs `.id()`, and the scroll axis must be the flex main axis**:
   without `.id()` it fails to compile; when the scroll axis is the cross axis of a
   row flex, children are stretched to the container's height and the scroll range is
   always 0.
3. **Rich text = StyledText + TextRun**: `TextRun.len` counts UTF-8 bytes, and the run
   lengths must add up to exactly the byte length of the full text (there's an assert).

GPUI has no built-in text input, so typemark implements caret, selection, incremental
undo and IME integration (`EntityInputHandler`, maintaining the composition range on
Wayland itself) plus the "display position ↔ source position" map that makes Live
Preview work — if you want to write your own GPUI editor, this repository can serve as
a reference implementation.

### Build notes

The repository ships two vendored dependencies (same names and versions as on
crates.io, each with one to four local changes, pointed to by `[patch.crates-io]` in the
root `Cargo.toml`). When upgrading upstream, copy them again and keep the changes:

- **`vendor/gpui`** (0.2.2), four local fixes:
  1. Let color emoji fonts into the font library when loading by family name on Linux
     (upstream drops them, so emoji can only go through the whole-system fallback,
     which loads hundreds of font files and costs 100 MB+ of memory);
  2. List wheel-scroll step 20px → 55px (reading long documents with a mouse wheel
     was too slow);
  3. On Wayland, disable and destroy the old `zwp_text_input_v3` object before
     creating a new one when seat capabilities change (upstream doesn't destroy it,
     so the compositor delivers IME events to both objects and committed text is
     inserted twice);
  4. Windows runtime shaders look for their HLSL files next to the executable in
     `src/platform/windows/` first (upstream hard-codes `CARGO_MANIFEST_DIR`, so a
     cross-compiled release without the source tree can't render);
- **`vendor/xattr`** (0.2.3): references `ENOATTR`, which Linux libc doesn't have
  (Linux uses `ENODATA`), and the upstream dependency chain can't downgrade libc;
- blade (the rendering backend) turns on the `termcolor` feature workspace-wide,
  which makes naga 27 in the dependency graph hit a `String: WriteColor` compile
  error; this package depends explicitly on `naga@27.0.3` with `termcolor` on to
  unify the fix (see `Cargo.toml`).

Release builds default to thin LTO + one codegen unit (the reader runs its hot path
every frame; measured another 20–30% off frame time).

## Roadmap

Things that aren't implemented yet — written down to pick up over time, not scheduled.

- **GFM + footnotes + task lists + math (KaTeX) + zoomable/fullscreen Mermaid**:
  (GFM tables, task lists and built-in Mermaid exist) — footnotes, math and diagram
  zoom pending;
- **Outline sidebar, in-document search, source-mode toggle (`Cmd/Ctrl + /`)**:
  (outline exists) — search and source mode pending;
- **Paste images to disk with relative paths**: pasted images are saved next to the
  document and referenced with a relative path;
- **Theme system (light / dark + custom CSS)**: (light / dark exist) — custom CSS
  pending;
- **Export to PDF / HTML / Word**;
- **Consistent shortcuts and menus across platforms**;
- **Internationalization** (Chinese / English UI);
- **Beginner-friendly editing**: insert heading levels, lists, code blocks, tables,
  links and images from a context menu and the Edit menu, without remembering the
  syntax;
- **Image and Mermaid zoom**: click to open a scalable, full-size view;
- **Settings menu**: theme, language, default mode (preview / edit) and other common
  options in the UI, saved to the config file;
- **Syntax highlighting in code blocks** (SQL, Python, Rust, JavaScript and other
  common languages);
- **Custom themes** defined with a CSS file.

## Known limitations

- Linux (Wayland / X11) is the primary platform; the Windows build is a cross-compiled
  installer (NSIS, per-user install, DirectX rendering) and still experimental — the
  `src\platform\windows\` directory inside the install directory holds the shader
  sources that are compiled on first launch, don't delete it; macOS is not supported;
- Preview-mode selection can't drag across paragraphs (each paragraph is hit-tested
  by its own text element); in edit mode drag selection crosses blocks but can't enter
  table cells;
- Editing is plain-text based: Enter inside code blocks doesn't auto-indent; clicking
  blocks without text (images, rules) places the caret at the block's start or end;
- Table editing stops at the cell level — no commands to insert/delete rows or columns
  (add a row with Enter on the last row or Tab on the last cell; to delete a row you
  edit the source); tables nested in quotes or lists can't be edited in place;
- When the caret enters a list or a quote the whole block turns into source (Obsidian
  switches line by line, typemark block by block);
- Images in the body take a whole line and never flow with text; animated images show
  their first frame; remote images are not downloaded and show a notice; code blocks
  have no syntax highlighting;
- The file dialogs rely on `kdialog` or `zenity` (KDE ships kdialog by default); with
  neither installed, "Open…" does nothing;
- `[[note]]` wiki links don't navigate yet (`![[image.png]]` embeds work).

## Related projects

- [Zed](https://zed.dev) and [GPUI](https://gpui.rs) — the rendering framework and a
  design reference;
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) — Markdown parsing;
- [mermaid-rs-renderer](https://crates.io/crates/mermaid-rs-renderer) — the pure Rust
  Mermaid renderer;
- [Typora](https://typora.io) / [Obsidian](https://obsidian.md) — the design sources
  for reading typography and Live Preview interaction.

## License

[MIT](LICENSE) © 2026 fuqiangnian
