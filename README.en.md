<div align="center">

# typemark

**A high-performance Markdown editor: native GPU rendering with Rust + GPUI, Obsidian-style Live Preview in-place editing.**

*Typemark is built with Rust and Zed's [GPUI](https://gpui.rs) — a GPU-rendered native UI, no Electron
and no WebView — with Typora-style reading typography and a built-in MCP server for AI assistants.
About 74 MB of resident memory and a 0.23 s startup. For Linux and Windows.*

`type` (typography) + `mark`(down) — Markdown, properly typeset.

**[简体中文](README.md)**

### Download v0.2.1

**[Linux installer (.run)](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64-setup.run)**
· [Linux portable (.tar.gz)](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64.tar.gz)
· **[Windows installer (.exe)](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-windows-x64-setup.exe)**
· [All releases (.deb, AppImage and the lite build are here)](https://gitee.com/limbooh/typemark/releases)

</div>

<img src="docs/screenshots/demo.gif" alt="typemark demo: switch to edit mode with one click, edit a paragraph in place, type a formula, continue a task list with Enter, back to the typeset preview, scroll to a built-in Mermaid diagram" width="100%">

## Why typemark

Most Markdown tools compromise in one of two directions: split-pane editors keep
"source" and "preview" as two separate panes that jump around as you edit, while
full-featured suites carry an Electron runtime of hundreds of megabytes.
typemark takes a third path — **by default you are reading a typeset page; to change
something, click into it and type**, and everything else stays rendered.
A single binary, a native window, rendered directly on the GPU.

- **In-place editing**: the block holding the cursor shows its Markdown source and every other block
  stays rendered; the block returns to its typeset form as soon as the cursor leaves. A table is always
  drawn as a table, with only the cell holding the cursor showing its source. There is no source/preview
  split to switch between;
- **High performance, low memory**: written in Rust, drawn on the GPU by GPUI, with no Electron and no
  WebView. With this README open typemark holds about 74 MB and starts in about 0.23 s; Typora needs about
  700 MB for the same document. Documents are parsed block by block lazily: a 20 MB document sits at
  about 160 MB (357 MB in the previous release) ([Performance](#performance-typemark-vs-typora));
- **Called directly by AI assistants**: a built-in MCP server and command line. Tell Claude Code, Codex
  or Cursor "export this Markdown to PDF" and it calls typemark itself — no window to open, no
  Pandoc / LaTeX / Node to install ([Command line and AI assistants](#command-line-and-ai-assistants));
- **Import and export without Pandoc**: export to PDF, HTML and Word; import Word, HTML and PDF.
  Formulas are real text — they travel into Word as native equations and come back from Word as LaTeX;
- **MIT licensed**: a single executable that works as soon as it is installed; Linux and Windows today,
  with the Windows build still experimental.

## Why typemark over Typora

typemark learned its reading typography and its Live Preview interaction from Typora; in the
areas below it goes further.

### Formulas travel to and from Word without Pandoc

Formulas are typeset by the built-in engine (typst + mitex) and drawn glyph by glyph — real text,
not an image or SVG: recoloured by the theme, crisp at any zoom, and copied as readable linear
text. Right-click a formula to "复制 LaTeX" (copy LaTeX) or "复制为 Word 公式" (copy as a Word
formula); export the document to Word and every formula is a native Word equation you can keep
editing. It works the other way too: the equations in a Word document come back as LaTeX on import.

Typora renders math with MathJax, and exporting a document with formulas to Word — or importing a
`.docx` — requires Pandoc. typemark's LaTeX ↔ Word equation conversion is its own: one executable,
no external programs.

<img src="docs/screenshots/formula.png" alt="Typeset formulas: inline math, sums, integrals, a matrix, a piecewise function, a multi-line derivation" width="100%">

<div align="center"><img src="docs/screenshots/formula-dark.png" alt="Formulas in the dark theme" width="100%"></div>

<div align="center"><img src="docs/screenshots/formula-menu.png" alt="Right-clicking a formula: copy LaTeX, copy as a Word formula" width="600"></div>

Try it yourself: open [docs/demo/formulas.md](docs/demo/formulas.md) in typemark and export it to
Word. The Word side has so far only been verified in LibreOffice — see
[Known limitations](#known-limitations).

### Import and export without Pandoc

- **Export** to PDF, HTML and Word. The PDF comes from the built-in typesetting engine, so math,
  syntax highlighting and tables look as they do on screen; in the Word file headings, lists,
  tables, code blocks, footnotes and images use Word's own styles and formulas are native equations.
- **Import** Word (`.docx`), HTML and PDF; the Markdown is written next to the source file and
  opened. From Word, headings, lists, tables, equations (back to LaTeX), footnotes and images come
  across; from PDF you get the text, with heading levels recovered from the layout.

In Typora both Word directions need Pandoc installed first, and PDF can only be exported, never
imported. typemark does every conversion in-process — it works as soon as it is installed.

<img src="docs/screenshots/export.png" alt="The same document exported to PDF (left) and Word (right, opened in LibreOffice)" width="100%">

*The same document exported to PDF (left) and Word (right, opened in LibreOffice).*

<img src="docs/screenshots/import.png" alt="A Word document (left, LibreOffice Writer) and the Markdown typemark imported from it (right)" width="100%">

*Left: `fourier-notes.docx` in LibreOffice Writer, its equations are Word equation objects;
right: the Markdown typemark generated on import, with every equation back as LaTeX.*

### High performance: one process, under 100 MB resident

typemark is a native single-process program: with this README open it holds about 74 MB of resident
memory (the number a system monitor shows) and starts in 0.23 s. Typora is an Electron app: the
same document takes 7–8 processes and about 700 MB, with a 0.67 s launch. Documents are parsed
block by block lazily — a block is parsed when it comes into view: a 10 MB document sits at about
113 MB and a 20 MB one at about 160 MB, so each extra MB of source costs about 4.4 MB. See
[Performance](#performance-typemark-vs-typora) for the method and the full data.

### Shortcuts are changed in the settings page

Every shortcut — including actions with no key by default, such as import and export — is changed
by clicking the key on the right and pressing the new combination. It takes effect at once and is
written back to the config file; a combination that collides with another action is marked in
orange, and changed rows can be reset one by one or for the whole page. Typora can also reassign
the shortcuts of its menu-bar commands, but on Windows / Linux that means editing `conf.user.json`
by hand and restarting, and on macOS going through the system's App Shortcuts — there is no
recorder inside the app.

<img src="docs/screenshots/shortcuts.png" alt="The Shortcuts settings page with new combinations recorded for Import Word, Export PDF and Export Word" width="760">

### MIT licensed

Typora is closed source and paid; typemark is MIT-licensed open source, free to use, and issues and
pull requests are welcome.

To be fair, Typora does far more (tabs, image upload, themes and a plugin ecosystem) and is mature
on all three platforms; typemark currently targets Linux and Windows only, and the Windows build is
still experimental.

## What's new in v0.2.1

- **Half the memory on large documents**: lazy, per-block document parsing — opening a document
  only records each block's source range, blocks are parsed when they come into view, and the parse
  cache is a fixed-size ring that no longer grows with the document. Resident memory on a 20 MB
  document: 357 → 160 MB (−55%); 10 MB: 210 → 113 MB; 5 MB: 138 → 90 MB. Each extra MB of source
  costs about 4.4 MB (previously about 14 MB);
- **Typing no longer slows down as the document grows**: the whole document shares one read-only
  text; an edit re-parses only the edited block and its neighbours, and the block range table,
  height table, outline, formula / code-block indexes and list items are spliced only over that
  segment — everything else is kept as is. Main-thread CPU per keystroke: 1 MB document
  9.7 → 1.5 ms, 5 MB 60 → 1.8 ms, 20 MB 249 → 2.4 ms; typing in the middle of a document is
  just as fast (middle of a 20 MB document: 231 → 3.2 ms);
- **Fixes**: opening a document whose callout title line contains an HTML entity (`&amp;`), a hard
  line break or CRLF line endings crashed; content between a pair of `---` in the body did not
  display; after editing near an indented code block its first line turned into a plain paragraph;
  footnote definitions and reference-style link definitions inside quote blocks and lists were not
  recognised; a document with a symbol such as ② in a heading could not be exported to PDF; PDF
  export failed on systems without any monospace font;
- **Crash recovery** drafts are written to a temporary file and renamed, so a write interrupted by
  a quit or a kill never leaves a half-written draft; drafts are saved on a background thread and
  no longer copy the whole document on the keystroke path.

## What's new in v0.2.0

- **Block-level incremental parsing**: editing now re-parses only the edited block and its
  neighbours instead of the whole document on every keystroke — keystroke→frame on a 5 MB
  document dropped from 30 ms to 12 ms (0.9 MB: 7 ms → 4 ms), and no longer grows linearly with
  document size; when in doubt (document-wide footnotes, reference-style links) it falls back to
  a full parse — correctness first;
- **Per-line Live Preview**: in lists and quote blocks only the line the caret is on switches to
  its source form; the other items stay rendered (previously the whole list/quote switched);
- **lite / full builds**: a new lite package without Word/PDF import-export and Mermaid diagrams
  (keeping formulas, HTML import-export and images), 50.4 MB binary (full: 54.8 MB);
- **Two new MCP tools**: `latex_to_word_math` converts one LaTeX formula into Word's native equation
  (OMML), MathML and a linear text form; `mermaid_to_svg` renders Mermaid diagrams as SVG (23 kinds,
  no browser or node). AI assistants can now outsource formulas and diagrams to typemark;
- **Update check** (off by default): enable under Settings → Appearance → Updates and startup asks
  gitee.com once for the latest release (5-second limit), notifying only when a new version exists;
  File → Check for updates runs it any time;
- **Three new Linux package formats**: `.deb` (dependencies hand-mapped from ldd), AppImage (type2, zstd),
  and an Arch PKGBUILD in the repository (publishing to AUR needs an AUR account);
- **Two more real-world samples for web page → Markdown**: ruanyifeng.com (behind Cloudflare) and a
  cnblogs.com post (server-rendered comment section) — article body and references extract cleanly,
  comments are dropped correctly.

## What's new in v0.1.10

- **Find & replace**: Ctrl+H expands a replace row with regex support (`$1` capture references)
  and whole-word matching; "replace" steps through matches one by one, "replace all" is a single
  undo step; the find bar gains a search history (last 20 queries of the session, click to refill);
- **Callout blocks**: `> [!NOTE]`, `> [!WARNING]` and friends render as Obsidian / GitHub style
  panels — a colored left edge, a low-opacity background, a per-kind icon and a bold title;
  13 kinds with their own colors and icons (unknown kinds stay regular quotes, same as GitHub);
- **Table row & column commands**: with the caret in a cell, the context menu and the Edit menu
  can insert/delete rows and columns — header, separator and every data row change at once,
  in a single undo step;
- **Paste HTML → Markdown**: content copied from a web page or Word is converted from the
  clipboard's `text/html` flavor into Markdown — links, bold and tables all survive; pasting is
  the cleanup; plain-text sources paste as before;
- **Crash recovery**: unsaved changes are drafted to the state directory every two seconds
  (the original file is never touched), so kill -9 loses at most two seconds of typing;
  reopening the same document restores the draft with a notice, quitting with "discard" drops it;
  launching `typemark` without a file name resumes the last opened document;
- **Status bar**: new encoding and line-ending display (`UTF-8 · LF`; legacy-encoding documents
  name their encoding).

## What's new in v0.1.9

- **More math syntax**: `\(…\)`, `\[…\]` delimiters and ```` ```math ```` fenced blocks are now
  formulas (same style as OpenIDEA); `\newcommand` / `\def` macro definitions expand before typesetting;
- **Price ranges no longer turn into formulas**: `$5-$10` — a closing `$` followed by a digit —
  stays text, with the same rule in the live preview and in HTML / Word / PDF exports
  (OpenIDEA's currency guard);
- **Multi-line `$$…$$` inside a paragraph typesets as a display block** (it previously showed the
  raw LaTeX); `<br>` / `<br/>` / `</br>` in tables and paragraphs render as line breaks; multi-line
  formulas (`aligned` etc.) get Typora-style row spacing; the linear-text mode spaces ellipses and
  commas the way math typesetting does;
- **Shift+Enter breaks a line inside a table cell** (written as `<br>`, rendered as a break in
  reading mode);
- **Legacy-encoding documents open read-only**: UTF-16, GB18030 / GBK, Big5 and Shift_JIS are
  detected and decoded automatically, the status bar names the encoding, and the file is protected
  from edits (the original bytes stay untouched); Save As writes a UTF-8 copy.

## What's new in v0.1.8

- **AI assistant support**: typemark can run as an MCP server and installs its own skill file with one command.
  Tell Claude Code, Codex, Cursor or another assistant "export this Markdown to PDF" or "turn this Word document
  into Markdown and summarise it" and it calls typemark itself — no window to open, no Pandoc / LaTeX / Node to
  install; 18 ready-made presets (17 assistants plus the shared directory several of them read)
  ([Command line and AI assistants](#command-line-and-ai-assistants));
- **Command line**: `typemark export` / `import` / `clip` convert documents and save web pages as Markdown from a
  terminal, a script or CI, with the same results as Import and Export in the File menu;
- **Chinese and English**: the interface, menus, command-line help and error messages come in both languages,
  follow the system by default and switch live in the settings ([Interface language](#interface-language)).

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
- **Paste images**: Ctrl+V stores the image on the clipboard (a screenshot, a bitmap, or
  copied image files) as-is in the attachment directory next to the document
  (default `attachments/`, configurable in settings) and writes a relative link into the
  text; dropping image files onto the window does the same, and dropping a Markdown file
  opens it; a document that has never been saved asks where to save first;
- **Find & replace in document**: Ctrl+F opens a find bar with every match highlighted and the
  current one emphasized, an `n/m` counter, plus case-sensitive, whole-word and regex toggles
  (`$1` in the replacement references capture groups); Enter / Shift+Enter and F3 / Shift+F3
  step through matches and scroll them into view, in both preview and edit mode; Ctrl+H expands
  a replace row — "replace" moves on to the next match, "replace all" is one undo step — and the
  clock icon shows the session's search history (20 entries);
- **LaTeX math typesetting**: inline `$…$` and display `$$…$$` formulas are typeset in the
  background by a built-in engine (typst + mitex) and drawn glyph by glyph — real text, no
  SVG and no bitmaps, recoloured by the theme and crisp at any zoom; Chinese inside a formula
  falls back to the system fonts. Click a formula to select it as a whole; copying gives readable
  linear text (`(−b ± √(b^2 − 4ac))/(2a)`), and the context menu offers "复制 LaTeX" (copy LaTeX)
  or "复制为 Word 公式" (copy as a Word formula — pasted into Word it is a native, editable equation).
  A formula that cannot be typeset stays as its source (a display formula also prints the reason
  underneath), and a setting switches all formulas to linear text;
- **Callout blocks**: quotes like `> [!NOTE] Title` render as Obsidian / GitHub style panels
  (13 kinds plus common aliases — note / tip / warning / danger / bug … — each with its own icon
  and theme colors; unknown kinds stay regular quotes, and exports treat them as regular quotes
  just like GitHub);
- **Built-in Mermaid rendering**: pure Rust (23 diagram types), no Node, browser or
  mmdc required;
- **YAML frontmatter** is skipped automatically — open Obsidian notes directly;
- **Selection and copy**: drag to select character by character, click bold / italic
  / strikethrough / inline code to select that span, double-click a paragraph or a
  whole code block, drag across lines inside code blocks; Ctrl+C copies the
  selection, Ctrl+Shift+C the plain text of the whole document, Ctrl+Alt+C the
  Markdown source.

<div align="center"><img src="docs/screenshots/mermaid.png" alt="Built-in Mermaid rendering: a mind map, a timeline, a flowchart and a sequence diagram" width="92%"></div>

**Import and export**

- **Export** (File menu): save the current document as HTML, PDF or Word (`.docx`). The PDF is
  produced by the built-in typesetting engine — math, syntax highlighting, tables and task lists
  look as they do on screen; the HTML is self-contained and carries every formula as MathML together
  with its LaTeX source; in the Word file headings, lists, tables, code blocks (with language),
  footnotes and images use Word's own styles and every formula is a native Word equation you can keep
  editing. Conversion runs in the background and notifies when done;
- **Import** (File menu): turn HTML, Word (`.docx`) or PDF into Markdown, written next to the source
  file (never over an existing file) and opened; embedded images are extracted into the attachments
  directory. From Word: headings, lists, tasks, tables, code blocks, equations (back to LaTeX),
  footnotes, links and images come across; HTML round-trips most completely — sub/superscripts, task
  lists, footnotes and the formulas typemark exports all come back; PDF yields text only: heading
  levels and paragraphs are recovered from the layout, but styling, images and tables are left behind
  and formulas arrive as loose characters. Whatever was dropped is listed in the notice after import.

**Editing**

- **Live Preview in-place editing**: read-only preview by default. Press Ctrl+E or
  click the status icon in the top-right corner (eye = preview, pencil = edit — one
  click switches to the other), and the block under the caret is
  shown as Markdown source (syntax characters dimmed, inline styles kept, formulas as their
  LaTeX source, code blocks lexically highlighted just like in reading mode) while every other block stays
  rendered; move the caret away and the block snaps back to its rendered form;
- **Block-aware keys**: Enter in a paragraph or heading starts a new block; lists and
  quotes continue their markers (`3. `, `- `, `> `, `- [ ] `), and Enter on an empty
  item exits the list; typing ``` or ~~~ closes the fence for you (following content
  can't be swallowed into the code block, and Backspace deletes the pair); Enter
  inside code only inserts a newline; Backspace at the start of a line removes a
  marker or joins blocks; arrows / Home / End / PageUp / PageDown move continuously
  across wrapped lines and blocks, the view follows the caret, and the caret blinks;
- **Format without memorizing syntax**: insert headings (Ctrl+1..6), bullet / ordered /
  task lists, quotes, code blocks, table templates, links and images from the context
  menu or the Edit menu; clicking the same marker again removes it;
- **In-place table editing**: tables always stay drawn; only the cell under the
  caret shows its inline source. Enter moves to the same column in the next row, Tab
  to the next cell, Enter/Tab in the last cell appends a row; `|` typed inside a
  cell is escaped and pasted multi-line text is merged into one line, so a table
  can't be broken by accident; with the caret in a cell, the context menu and the Edit
  menu insert/delete rows and columns (header, separator and data rows change at once,
  one undo step; no default shortcuts — bind your own in the settings);
- **Status bar**: the bottom-left shows the file name (italic with an asterisk when
  unsaved), the encoding and line ending (`UTF-8 · LF`; legacy encodings name themselves)
  and the statistics; the bottom-right has a light/dark theme toggle (sun/moon icon) and
  zoom controls (− / percent / +, click the percent to reset), with tooltips on hover;
- **Full CJK input-method support** (Wayland text-input protocol): pre-edit text is
  underlined, the candidate window follows the caret, and one composition is a
  single undo step;
- **Paste HTML → Markdown**: content copied from a web page or Word is converted from the
  clipboard's `text/html` flavor into Markdown (links, bold, tables; embedded images land in
  the attachments directory) — pasting is the cleanup; plain text pastes as before;
- **Crash recovery and picking up where you left off**: unsaved changes are drafted to the
  system state directory about every two seconds (the original file is never touched); after a
  crash, reopening the same document restores the draft with a notice; quitting with "discard"
  drops the draft; launching `typemark` without a file name resumes the last opened document;
- **Details**: drag selection across blocks, double-click selects a word,
  triple-click a block; incremental undo with consecutive typing merged into one
  step; unsaved documents get an italic file name with an asterisk (and a `*` prefix
  in the title bar); Ctrl+Q / closing the window asks whether to save first
  (save & quit / discard / cancel; a failed save shows the reason and can be retried);
  Open and Save As use the platform's native file dialogs.

**Command line and AI assistants**

- **Converts without a window**: `typemark export` / `import` / `clip` convert documents and save web pages as
  Markdown from a terminal, a script or CI — the very code behind Import and Export in the File menu, so the
  results match; exit codes and `--json` keep scripts simple;
- **Called by AI assistants**: `typemark mcp` is an MCP server (five tools: document conversion, web page →
  Markdown, LaTeX → Word-native equation / MathML, Mermaid diagram → SVG, version and format information) and
  `typemark skill install` puts a skill file in place with one command; Claude Code, Codex, Cursor, Gemini CLI, OpenCode, GitHub Copilot, ZCode and 11 other assistants, plus
  the shared directory, have ready-made presets — pick the assistant on the "Command line & AI" settings page and
  copy its command or snippet with one click;
- **Conversion only**: the MCP server never opens a window, and typemark never edits an assistant's configuration
  files.

**Interface language**

- **Chinese and English**: the interface, menus, command-line help and error messages come in Simplified Chinese
  and English; the system language is followed by default, or pick one under Settings → Appearance → General →
  Language — it applies immediately and is remembered (the `language` setting).

**Under the hood**

- **GPU rendering**: Zed's official GPUI 0.3 framework with the wgpu backend on
  Vulkan (Wayland / X11);
- **Smooth on large documents**: the body and the outline are fully virtualized — only visible
  elements are built, and scrolling stays flat; documents are parsed block by block lazily, so
  memory grows only slowly with the document — a 0.94 MB / 12,420-block document sits at about
  75 MB, a 20 MB / 268,000-block one at about 160 MB, roughly 4.4 MB more per MB of source; an
  edit re-parses only the edited block and its neighbours, so the cost of a keystroke does not
  grow with the document;
- **High performance**: about 0.23 s from launch to the window appearing (about 0.29 s for the
  1 MB document); ~74 MB idle memory (RSS, the number a system monitor shows; about 67 MB as
  PSS, which splits shared pages) — only about 16 MB of it is private anonymous memory, the rest
  is file-backed pages of the binary, drivers and font files, shared between windows; near-zero
  idle CPU. GPU drivers that cannot be used are skipped automatically: the unusable NVIDIA driver
  on hybrid-GPU machines, and the whole OpenGL driver stack when a hardware Vulkan adapter exists
  (that one keeps 30-odd MB resident; see `TYPEMARK_ALLOW_GL` under
  [Configuration](#configuration) to keep it);
- **Zero runtime dependencies**: a single ~57 MB binary (optimised for size, stripped), Mermaid
  without Node, the math typesetting engine (typst, the mitex spec and the math font) compiled
  in — no TeX distribution, no browser; built-in image decoding; syntax highlighting is a
  built-in lightweight lexer — no third-party parser, no WebView.

<div align="center">

| Light reading mode                         | Dark reading mode                       | Live Preview (dark)                 |
| ------------------------------------------ | -------------------------------------- | ------------------------------------ |
| ![Light theme](docs/screenshots/light.png) | ![Dark theme](docs/screenshots/dark.png) | ![Live Preview](docs/screenshots/live-preview.png) |

</div>

## Performance: typemark vs Typora

Same machine, same documents, default settings and default window size for both; Typora was
measured on 2026-12-19 and typemark on 2026-12-20: Arch Linux (kernel 7.3.6), KDE Plasma 6.8 on
Wayland, i5-13420H / 32 GB / Intel integrated graphics, typemark 0.1.6 vs Typora 1.14.9 (Electron 42).

| Metric | typemark | Typora |
| --- | --- | --- |
| Install size | 55 MB (one executable) | 405 MB |
| Processes | 1 | 7–8 |
| Launch to window shown: README (18 KB, with a table, code blocks and 4 images) | 0.23 s | 0.67 s |
| Launch to window shown: 0.94 MB / 12,420-block document | 0.29 s | 0.67 s |
| Memory (PSS): README (18 KB) | ~67 MB | ~700 MB |
| Memory (PSS): 0.94 MB / 12,420-block document | ~75 MB | ~1.1 GB |
| Memory (RSS, what a system monitor shows): README (18 KB) | **~74 MB** | not recorded separately |
| Memory (RSS): 0.94 MB / 12,420-block document | **~81 MB** | not recorded separately |
| Keystroke→frame (0.2.1, invalidation→presentation only; typing p50 / p95): 0.94 MB / 12,420-block document | **1.1 / 1.7 ms** (0.2.0: 2.5 / 3.8) | not measured (no ready channel) |
| Keystroke→frame (same): 5.13 MB / 67,180-block document | **1.1 / 1.9 ms** (0.2.0: 10.5 / 14.5) | not measured (no ready channel) |

- **Launch**: from process start until the compositor shows the window, with a warm file cache;
  median of 10 runs (5 for the large document). typemark's window comes up with the document
  already laid out. With the large document Typora shows its window first and keeps rendering
  (CPU about 180%, 115% and 59% in the first three seconds), dropping below 10% only after about
  6 seconds (7–10 seconds in the previous measurement).
- **Memory**: PSS summed over the process tree once the window has been left idle, with shared
  libraries split proportionally between processes. RSS is the resident memory a system monitor
  shows: shared pages are counted in full rather than split, so it is larger than PSS (Typora's
  RSS was not recorded separately; it can only be larger than its PSS). About 16 MB of typemark's
  PSS is private anonymous memory (about 27 MB with the large document); the rest is file-backed
  pages — the binary (about 33 MB), font files (about 10 MB), the Vulkan driver (about 4 MB) and a
  few system libraries — shared by all typemark windows. Shared pages are split between the
  processes mapping them, so typemark's PSS moves by 10–25 MB depending on what else is running
  on the machine; to compare two versions, measure them back to back in the same session.
- **Memory vs document size** (measured 2026-12-26, old and new versions launched alternately in
  the same run, median of two rounds per document, left idle for 7 s):

  | Document | 0.2.0 resident | 0.2.1 resident |
  | --- | --- | --- |
  | README (about 68 KB, with screenshots) | 73 MB | 73 MB |
  | 0.94 MB / 12,420 blocks | 81 MB | **75 MB** |
  | 5.13 MB / 67,180 blocks | 138 MB | **90 MB** |
  | 10.27 MB / 134,143 blocks | 210 MB | **113 MB** |
  | 20.54 MB / 267,973 blocks | 357 MB | **160 MB** |

  From 0.2.1 on each extra MB of source costs about 4.4 MB (0.2.0: about 14 MB): documents are
  parsed block by block lazily — opening only records each block's source range, blocks are parsed
  when they come into view, and the parse cache has an upper bound. This part is the source text,
  the block range table and the height table themselves, not rendering. On small documents the
  two versions are level.
- **Keystroke→frame** (measured 2026-12-26, typemark 0.2.0 vs 0.2.1): each keystroke goes straight
  through the editing path (the same code a real keystroke's insertion takes), and the cost of a
  keystroke is measured in two stages — "edit processing" is the wall-clock time of the edit call
  itself, "invalidation→presentation" is what gpui's frame profiler records from the window being
  marked dirty to the frame being presented; CPU is the main thread's time. 100 keystrokes per row,
  measured with the CPU frequency pinned; left of the arrow is 0.2.0, right is 0.2.1:

  | Document / typing position | CPU per keystroke | Edit processing | Invalidation→presentation p50 |
  | --- | --- | --- | --- |
  | README | 2.7 → 1.4 ms | 1.5 → 0.2 ms | 1.2 → 1.1 ms |
  | 0.94 MB / start | 9.7 → 1.5 ms | 8.7 → 0.3 ms | 2.4 → 1.1 ms |
  | 0.94 MB / middle | 26.0 → 1.8 ms | 21.8 → 0.3 ms | 6.7 → 1.3 ms |
  | 5.13 MB / start | 59.7 → 1.8 ms | 59.1 → 0.5 ms | 10.9 → 1.3 ms |
  | 5.13 MB / middle | 48.9 → 1.7 ms | 47.9 → 0.3 ms | 10.4 → 1.2 ms |
  | 10.27 MB / start | 118.7 → 2.0 ms | 117.6 → 0.7 ms | 21.4 → 1.3 ms |
  | 10.27 MB / middle | 106.8 → 1.8 ms | 105.4 → 0.5 ms | 21.6 → 1.2 ms |
  | 20.54 MB / start | 248.5 → **2.4 ms** | 246.9 → 1.1 ms | 42.1 → 1.1 ms |
  | 20.54 MB / middle | 231.2 → **3.2 ms** | 218.7 → 1.1 ms | 53.5 → 1.7 ms |

  0.2.0 still rebuilt every derived table of the whole document on each keystroke, so edit
  processing grew linearly with document size; 0.2.1 re-parses only the edited block and its
  neighbours, and this stage no longer depends on the document. "Invalidation→presentation" was
  the smaller part in 0.2.0; 0.2.1 brings it to 1.1–1.7 ms, flat across documents. The earlier
  numbers (2026-12-24: 0.94 MB p50 4 ms / p95 9 ms, 5.13 MB p50 12 ms / p95 15 ms; 7 / 12 ms and
  30 / 38 ms with full re-parsing) measured only that stage, not edit processing.
  On an idle machine with the CPU frequency unpinned (the everyday case) both versions get slower:
  0.2.1 sits at 4–7 ms of CPU per keystroke and about 4.5–6.5 ms from edit to presentation, while
  0.2.0 still takes about 220 ms on a 20 MB document; on small documents the gap is small there
  (README: 7.3 → 4.2 ms of CPU per keystroke). benchmarks/ has both sets of numbers.
  The first frame includes warm-up (~130 ms). The compositor→client transport (sub-millisecond)
  is not included; Typora is Electron and has no ready profiling channel to compare against. See
  [benchmarks/](benchmarks/) for method and reproduction.
- **Idle CPU** (window visible, left alone for 20 s): with the README above, which contains
  screenshots, typemark sits at about 0% and Typora at about 12–15% (measured 2026-12-18); with
  the images removed from the document both are close to 0. When its window is not being
  composited on screen (a locked session, for instance) Typora also drops below 1% — the
  2026-12-19 re-run happened while the screen was locked and read 0.4–0.6% for Typora.
- **Caveats**: the numbers describe this one machine and these two versions. Typora does far
  more (plugins, export, tabs, …); the only thing compared here is "open and read a Markdown
  document".
- **Reproduce**: the scripts, sample documents and full instructions live in
  [benchmarks/](benchmarks/); one command re-runs the whole comparison.
- **Compared with 0.1.1**: typemark 0.1.1 was 42 MB with about 83 MB of PSS. The releases since 0.1.2 add math
  typesetting (typst + mitex), the settings page and import/export; with default optimisation
  settings the binary is 96 MB (79 MB after `strip`). With the release profile switched to
  size optimisation (`opt-level = "z"`, fat LTO, stripped) it is ~57 MB, at the cost of a few
  dozen milliseconds at launch (see "Build notes"). Memory took a detour on the way and came
  back down in two steps:
  - it had climbed to 123 MB / 133 MB of PSS: glvnd loaded NVIDIA's EGL libraries while gpui
    initialised OpenGL (this machine has no usable NVIDIA device), and the document model kept
    the spare capacity its vectors grew during parsing. EGL is now skipped together with Vulkan
    when no NVIDIA device is usable, the parser's scratch memory is returned to the system once
    a document is loaded, and the model is tightened to its real length — about 25 MB less than
    before these fixes when both are measured back to back;
  - when gpui opens a window it enumerates both the Vulkan and the OpenGL backends before
    picking one; the OpenGL pass makes glvnd load Mesa's gallium and LLVM in full, over 30 MB
    resident, while Vulkan is what actually draws. That pass is now skipped whenever a hardware
    Vulkan adapter is available: measured back to back, RSS went from about 107–115 MB to
    74–81 MB and PSS from about 91–99 MB to 67–75 MB (the numbers in the table). Machines
    without a hardware Vulkan adapter are unchanged and OpenGL remains the fallback
    (`TYPEMARK_ALLOW_GL=1` keeps it everywhere).

## Install

### Linux (installer)

Download `typemark-v<version>-linux-x64-setup.run` from
[Releases](https://gitee.com/limbooh/typemark/releases):

```bash
chmod +x typemark-v0.2.1-linux-x64-setup.run
./typemark-v0.2.1-linux-x64-setup.run          # install to ~/.local, no root needed
sudo ./typemark-v0.2.1-linux-x64-setup.run     # or to /usr/local, for all users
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
- Packages and AppImage: on Debian / Ubuntu install the `.deb`
  ([typemark_0.2.1_amd64.deb](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark_0.2.1_amd64.deb),
  `sudo apt install ./typemark_0.2.1_amd64.deb`), which also installs the desktop entry and the
  metadata software stores read; or use the
  [AppImage](https://gitee.com/limbooh/typemark/releases/download/v0.2.1/typemark-v0.2.1-linux-x64.AppImage)
  (`chmod +x` and run it, nothing is installed)
- Lite build: the packages with `-lite` in the file name leave out Word / PDF import-export and
  Mermaid diagrams, keep formulas, and are a few MB smaller. On Linux the lite and full builds
  install the same `typemark` command (the one installed last wins); on Windows they can be
  installed side by side. `typemark --version` says which one you are running

For 0.1.8 the installer, the binary's self-check and the command-line conversions were run on Arch, Ubuntu 20.04 (glibc 2.31),
Ubuntu 22.04 and AlmaLinux 9 (on Ubuntu and AlmaLinux only that much, in throwaway root
filesystems without a GUI session); the GUI has so far only been tested on Arch (KDE Wayland).

### Windows

Download `typemark-v<version>-windows-x64-setup.exe` and run it: it installs per user
into `%LOCALAPPDATA%\Programs\typemark` and needs no administrator rights; you can
tick a box to associate `.md` files with typemark. Uninstall from
"Settings → Apps" or via the Start menu entry. The installer is not code-signed, so
SmartScreen may show "Windows protected your PC" — click "More info → Run anyway".
Requires Windows 10 / 11 x64.

### Build from source

Requires Rust 1.85+ (edition 2024).

```bash
git clone <this repository> typemark && cd typemark
cargo build --release
install -m 755 target/release/typemark ~/.local/bin/typemark
```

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
- Switch to **edit mode** with the status icon in the top-right corner (eye = preview, pencil = edit), the View menu
  or `Ctrl+E`: click into the text to place the caret; the block under the caret shows
  its source while everything else stays rendered. Typing does nothing until the caret
  is placed, so click into the text first;
- Tables never turn into source as a whole in edit mode — only the cell under the
  caret; a cell missing from a short row can be filled in by clicking into it and
  typing;
- `Ctrl+S` writes back to the file and `Ctrl+Shift+S` saves elsewhere (a document that
  has no file yet asks where to save on the first save); on exit (`Ctrl+Q`, the menu, the
  window close button) unsaved changes are confirmed first.
- "关于 typemark" (About) at the bottom of the File menu opens a dialog with the app
  icon, name and version, a short introduction, runtime, license and project homepage;
  close it with `Esc`, a click on the dimmed background or the "确定" button.
- Pasting images: in preview mode the image is appended at the end and scrolled into
  view, in edit mode it goes after the block holding the caret; one undo reverts it.
  Screenshots are stored as `image-YYYYMMDD-HHMMSS.ext`, copied or dropped files keep
  their name, and existing files are never overwritten; text is still pasted as text.
- Math: `$…$` is an inline formula; `$$…$$` on a line of its own becomes a centred display
  formula. In preview mode click a formula to select it as a whole, `Ctrl+C` copies it as
  linear text, the context menu's "复制 LaTeX" copies the source and "复制为 Word 公式" copies it
  as a Word equation; in edit mode the block under the caret shows the formula source.
- Import and export live in the "导入…" / "导出…" submenus of the File menu (hover to open):
  exports go where you save them; an imported HTML / Word / PDF file becomes a Markdown file next to
  the source (with "（导入）" added if the name is taken) and is opened. On Linux "copy as Word
  formula" needs `wl-copy` (Wayland) or `xclip` (X11).

### Shortcuts

The menu bar is File / Edit / View, in that order. These are the default keys; every one of
them can be changed in **Settings → 快捷键 (Shortcuts)** (search by action name or by key):
click the key chip on the right, press the new combination and it is recorded, applied at
once and written to the config file. `Esc` cancels, `Backspace` clears the binding, keys that
collide with another action are outlined in orange, and a changed row can be reset on its
own or the whole page with the ↺ button next to the title. Without `Ctrl` / `Alt` / `Win`,
only function keys (`F3` and the like) can be bound — anything else would get in the way of
typing.

| Shortcut                     | Action                              |
| ---------------------------- | ----------------------------------- |
| `Ctrl+O` / `Ctrl+S`          | Open / Save                         |
| `Ctrl+Shift+S`               | Save As                             |
| `Ctrl+E`                     | Toggle preview ↔ edit mode          |
| `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` | Undo / Redo               |
| `Ctrl+X` / `C` / `V` / `A`   | Cut / Copy / Paste / Select all (edit mode; in preview mode `Ctrl+V` only pastes images) |
| `Ctrl+C`                     | Copy selection (preview mode)       |
| `Ctrl+Shift+C` / `Ctrl+Alt+C` | Copy whole document as plain text / as Markdown |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset             |
| `Ctrl+1` .. `Ctrl+6`       | Heading 1–6 (paragraph via context / Edit menu) |
| `Ctrl+T`                     | Toggle light / dark theme           |
| `Ctrl+B`                     | Show / hide the outline sidebar     |
| `Ctrl+F`                     | Find in document (the selection becomes the search term) |
| `Tab` / `Shift+Tab`          | Edit mode: indent / outdent (next / previous cell inside a table) |
| `F3` / `Shift+F3`            | Next / previous match (also while the find bar is closed) |
| `Ctrl+,`                     | Settings page (searchable)          |
| `Esc`                        | Cancel quit prompt / close About dialog / close settings / close find bar / clear selection / close menu |
| `Ctrl+Q`                     | Quit (asks first if there are unsaved changes) |

Mouse in edit mode: click places the caret (the left margin of a line works too),
drag selects across blocks, double-click selects a word, triple-click selects a
block, `Ctrl+click` opens a link.

## Command line and AI assistants

typemark's conversions are not confined to the window: the import and export code can be called from a command
line, and handed to an AI assistant. That helps when you want:

- **Batch work and automation**: convert from a terminal, a shell script or CI instead of opening each file and
  working through the menus;
- **The same results as in the window**: the PDF's formulas, tables and syntax highlighting match what you read,
  and HTML and Word go through the same conversion; no Pandoc, TeX distribution, Node or browser needed —
  installing typemark is enough;
- **AI assistants doing the work**: say one sentence to the assistant and it calls typemark itself, instead of you
  exporting a file first and handing it over.

### Command line

```bash
typemark export notes.md                      # Markdown → PDF (PDF unless --to says html / docx)
typemark import report.docx                   # Word → Markdown (HTML and PDF likewise; content and structure only)
cat a.md | typemark export - -o -             # piped: stdin in, stdout out (as HTML)
typemark clip https://example.com/posts/hello -o hello.md   # web page → Markdown
```

- `export` / `import`: the two shorthands of `convert` for when the direction is clear — `export` only goes
  from Markdown to PDF / HTML / Word (PDF unless `--to` says otherwise), `import` only turns HTML / Word /
  PDF into Markdown.
- `convert`: both directions — the same code as Import and Export in the File menu. Markdown input needs
  `--to`. Without `-o` the output is written next to the input with the new extension; an existing file is
  only replaced with `--force`; `--json` prints the result as JSON.
- `url` (alias `clip`): fetches a web page and keeps the article only (navigation, sidebars, footers and
  share buttons are dropped), turns relative links into absolute ones and writes title, source, author and
  publish date into the front matter; a PDF address is imported as PDF. Downloads honour the proxy
  variables (`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY` / `NO_PROXY`). Images are not downloaded; they keep
  their absolute addresses.
- Exit codes: `0` success, `1` a conversion or download failed, `2` the arguments were wrong; the reason
  goes to standard error. `typemark <command> --help` lists all options.

### Handing it to an AI assistant

Once typemark is installed, one sentence to the assistant is enough:

| You say | The assistant runs |
| --- | --- |
| "Export README.md to PDF" | `typemark export README.md` |
| "Turn this Word document into Markdown and summarise it" | `typemark import report.docx` |
| "Save this article into my notes" | `typemark clip <URL> -o notes/article.md` |

The assistant first has to know that typemark is available. There are two ways to hook it up, and both can be used:

- **Skill file** (the easy way): `typemark skill install` writes a SKILL.md to `~/.agents/skills/typemark/`
  (the Agent Skills convention; assistants that support it pick the file up by themselves) describing the
  commands, examples and limits — the assistant then knows when to use typemark and how. It takes effect after
  the assistant restarts or reloads its skills.
- **MCP server**: `typemark mcp` runs an MCP server on stdin/stdout with five tools — `convert_document`
  (document conversion), `url_to_markdown` (web page → Markdown), `latex_to_word_math` (LaTeX → Word-native
  OMML / MathML / linear text), `mermaid_to_svg` (Mermaid diagram → SVG, no browser or node) and
  `typemark_info` (version, supported conversions, the per-assistant registration presets). Once registered,
  these tools stay available in the assistant and it gets the results directly.

Where each assistant reads skills and how it registers an MCP server differs, so typemark ships presets —
Claude Code, Codex, Cursor, Gemini CLI, OpenCode, GitHub Copilot, Windsurf, Kiro, Cline, Roo Code, Goose, Amp,
Factory Droid, TRAE, Qwen Code, Kimi CLI and ZCode (17), plus the shared directory several of them read. `--for`
picks one: the file lands in its directory and the syntax becomes its own:

```bash
typemark skill list                    # where each assistant reads skills and registers MCP servers
typemark skill install --for claude    # into ~/.claude/skills/typemark/
typemark skill mcp --for codex         # that assistant's registration: codex mcp add typemark -- typemark mcp
typemark skill mcp --for cursor        # no registration command? a snippet to paste (JSON / TOML / YAML)
typemark skill show --for zcode        # print the generated SKILL.md
```

Prefer not to type commands: on **Settings → Command line & AI** pick the assistant, copy the launch command,
the configuration snippet or the registration command with one click, and write the skill file with one press of
"Install skill file"; the page also lists the command-line forms of export, import and web clipping.

For clients that read an `mcpServers` section (Cursor, Kiro and the like) this is the form; for the others go by
the output of `typemark skill mcp --for`:

```json
{ "mcpServers": { "typemark": { "command": "typemark", "args": ["mcp"] } } }
```

typemark only puts the file in place and shows the syntax: it never edits an assistant's configuration files, and
the MCP server only converts and clips — it never opens a window.

## Interface language

The interface, menus, settings page, command-line help and error messages come in **Simplified Chinese** and
**English**.

- **Follows the system by default**: on Linux `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG` are consulted, on
  Windows the current user's interface language — Chinese gives Chinese, any other language gives English;
- **Or fix one**: pick "简体中文" or "English" under **Settings → Appearance → General → Language**; it applies
  immediately, is remembered and needs no restart. It corresponds to `language = "zh-CN"` or `"en"` in the
  config file (left out, or set to `"system"`, it follows the system);
- **Switching only changes the interface text**: the open document is left alone; when no file has been opened
  yet, the built-in sample is swapped for the other language's version;
- **The command line, the MCP server and the skill file generated by `typemark skill` use the same setting**: to
  get an English skill file for an English-only assistant, run `LC_ALL=en_US.UTF-8 typemark skill show`
  (provided `language` follows the system).

## Configuration

`~/.config/typemark/config.toml` (created on first run):

```toml
# Attachment directories: when an image isn't next to the document, these
# directories (relative to the document's directory) are tried in order.
# Example: Obsidian's default attachment directory.
attachments = ["attachments"]

# NVIDIA driver filtering (Linux only). By default the driver is skipped, Vulkan and EGL
# alike, when its kernel module has no usable DRM card (it would spend hundreds of
# milliseconds initializing with no device and keep some 20 MB resident);
# set "all" to load every driver.
vulkan_icd = "auto"
```

On Linux there is also the environment variable `TYPEMARK_ALLOW_GL=1`: it keeps the rendering
framework's OpenGL initialisation. By default that pass is skipped whenever a hardware Vulkan
adapter is available (it keeps 30-odd MB resident); if the window ever fails to appear or
renders incorrectly, set it and try again.

The keys below all have defaults and can be left out; they are written back once
you change them in the settings page (`Ctrl+,`):

```toml
# Where pasted / dropped images are stored (relative to the document, or an
# absolute path). Defaults to the first entry of attachments.
attachments_dir = "attachments"
# Mode a document opens in: "preview" (default) / "edit".
default_mode = "preview"
# Default zoom, 0.7–2.0.
zoom = 1.0
# Automatically add the closing fence after typing ```.
fence_autoclose = true
# Blink the caret while editing.
caret_blink = true
# Interface language: "system" (default) / "zh-CN" / "en".
language = "system"
# Show formulas "typeset" (default) or as "linear" text.
math_display = "typeset"
# Shortcuts changed in the settings page: action id → key (written like the defaults, e.g. "ctrl-t");
# an empty string unbinds. Unchanged shortcuts are not written and keep their defaults.
[keybindings]
toggle_theme = "ctrl-alt-t"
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
                │  math: the math/ module typesets with typst + mitex in the background and hands the
                │        glyph list to the text engine; an inline formula is a transparent placeholder
                │        in the text flow with its glyphs painted on top, on the baseline
                ▼
           GPU paint (gpui 0.3 + wgpu → Vulkan; Wayland / X11 window)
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

Rendering uses [gpui](https://gpui.rs) (Zed's official crates.io release, from
0.3.0) + `gpui_platform` to wire the platform (Wayland / X11; the wgpu renderer
runs on Vulkan). Windows uses `gpui_renderer_d3d11` (shaders compiled at build
time — release packages no longer carry HLSL sources). No vendored patches or
local fixes are needed; clone and build.

The release profile is size-first: `opt-level = "z"`, fat LTO, one codegen unit and
`strip = true`, giving a ~57 MB binary (96 MB with default settings). The measured cost is
25–45 ms more until the window appears and roughly 10% more CPU per keystroke in a large
document; for speed-first builds set `opt-level` to `"s"` (about 61 MB, roughly 10% faster than
`"z"`) or `3`.

## Roadmap

Things that aren't implemented yet — written down to pick up over time, not scheduled.
Checkboxes mark what the current version already supports.

- [x] **GFM**: tables, task lists, strikethrough;
- [x] **Built-in Mermaid rendering** (pure Rust, 23 diagram types);
- [x] **Footnotes**: dimmed inline references, definitions merged into a section at the end;
- [x] **LaTeX math typesetting** (typst + mitex locally, painted glyph by glyph, copied as linear text);
- [x] **Outline sidebar**;
- [x] **In-document search** (find bar, no replace);
- [x] **Paste images to disk with relative paths**: pasted images are saved next to the
  document and referenced with a relative path;
- [x] **Light / dark themes**;
- [ ] **Custom themes** defined with a CSS file;
- [x] **Export to PDF / HTML / Word** and **import HTML / Word / PDF** (Word equations are native
  in both directions);
- [ ] **Consistent shortcuts and menus across platforms** (the Windows build is still
  experimental, macOS is not supported);
- [x] **Internationalization**: Chinese and English, following the system by default, switchable live in
  the settings (0.1.8);
- [x] **Beginner-friendly editing**: insert heading levels, lists, code blocks, tables,
  links and images from a context menu and the Edit menu, without remembering the syntax;
- [x] **Image and Mermaid zoom**: click to open a scalable, full-size view;
- [x] **Settings page** (Zed-style, searchable): theme, default mode, default zoom, fence
  auto-close, caret blink and the default attachments directory changed in the UI and saved
  to the config file;
- [x] **Customizable shortcuts**: every shortcut (including actions without a default key)
  can be recorded to your own combination in the settings page, with collision hints and a
  per-row or whole-page reset;
- [x] **Language option in settings** (0.1.8, together with internationalization);
- [x] **Syntax highlighting in code blocks** (SQL, Rust, C, Python, JavaScript, JSON, Bash,
  TOML and other common languages; identical in reading and editing modes);
- [x] **Convenient fence input**: typing ``` closes the fence automatically, Backspace
  deletes the pair, the caret blinks and the mode switch is icon-based (0.1.2);
- [x] **Command line and AI assistants** (0.1.8): window-less conversions, web page → Markdown, an MCP server
  and a skill file; commands and snippets are one click away in the settings page;
- [x] **Find & replace** (0.1.10): regex, whole words, case sensitivity, replace all, search history;
- [x] **Table row & column commands** (0.1.10): insert/delete rows and columns from the Edit and context menus;
- [x] **Callouts** (0.1.10): `> [!NOTE]` blocks rendered like Obsidian / GitHub;
- [x] **Paste HTML → Markdown** (0.1.10): web and Word content cleaned up on paste;
- [x] **Crash recovery + reopen last file** (0.1.10): drafts every two seconds, kill-proof;
- [x] **Status-bar encoding & line ending** (0.1.10).

The other known gaps (table drag handles, `[[note]]` wiki-link navigation, macOS
support, …) are listed under [Known limitations](#known-limitations).

## Release plan

A to-do list scheduled by small releases (based on the competitive research of 2026-12-21:
41 candidates on Gitee, 12 read in depth). The ordering principle is the
[project ground rules](AGENTS.md): binary size and memory first — measure before landing
anything, and cutting a dependency beats adding one.

### 0.1.9 — Math and parsing gaps

Benchmarked against OpenIDEA (KaTeX route: five delimiters + misidentification guards +
formula masking) and TizuMark (983 LaTeX completions):

- [x] Multi-line `$$…$$` inside a paragraph typeset as a display block; `<br>`/`<br/>`/`</br>`
  in tables and paragraphs rendered as line breaks; row spacing of multi-line formulas;
  spacing after ellipses and commas in linear-text mode (fixed in 0.1.8-dev);
- [x] Shift+Enter inside a table cell inserts a line break (written as `<br>`, rendered as a
  break in reading mode);
- [x] `\(…\)` and `\[…\]` delimiters and ```` ```math ```` fenced blocks;
- [x] Currency guard for inline `$…$`: `$5-$10` stays text with the same rule on screen and in
  exports (OpenIDEA's Pandoc-style matching; `$5 and $10` is guarded by pulldown-cmark itself);
- [x] Markdown masking inside formulas: the `*` in `$a*b*c$` does not trigger emphasis
  (built into pulldown-cmark);
- [x] LaTeX macros (`\newcommand`/`\def` with `[n]` arguments) expand before typesetting;
- [x] Read-only recognition of legacy encodings (UTF-16, GBK / GB18030, Big5, Shift_JIS);
  `encoding_rs` was already in the dependency tree — no new dependencies (benchmarked against
  ChainNote).

### 0.1.10 — Editor catch-up

Benchmarked against Rustdown (find & replace, table handles), Obsidian (callouts), inkling (status
bar) and NoteLume (paste cleanup):

- [x] Find & replace: regex, whole words, case sensitivity, replace all, search history
  (regex via `regex`, already in the dependency tree);
- [x] Commands for inserting/deleting table rows and columns (Edit + context menus; drag handles
  not done, kept under known limitations);
- [x] Callouts (`> [!NOTE]`; 13 kinds, GitHub rendering: exports treat them as regular quotes);
- [x] Paste HTML → Markdown (verified: gpui's clipboard cannot read the HTML flavor — Wayland only
  accepts the text/plain family, X11 has no text/html atom; wl-paste / xclip / PowerShell
  subprocesses read it and the importer does the conversion);
- [x] Crash recovery: autosaved drafts (two-second throttle) + reopening the last file
  (inkling's three-round kill tests, run for real on this Wayland machine — four rounds:
  restore after kill, cleanup on save, discard on quit all pass);
- [x] Encoding and line-ending indicators in the status bar;
- [x] **Lazy document model for large documents** (0.2.1): documents are parsed block by block,
  parsed when they come into view, and an edit touches only the edited block and its neighbours —
  a 20 MB document sits at 160 MB and per-keystroke CPU does not grow with the document.

### 0.1.11 — Distribution and AI integration

Benchmarked against Rustdown (update checks), NoteLume (packaging) and SoloMD (MCP):

- [x] Linux AppImage / deb packages plus an Arch PKGBUILD in the repository (publishing to AUR needs
  an AUR account; the repository only maintains the PKGBUILD; appimagetool and the type2 runtime go
  to `~/toolchains/appimage/`);
- [x] Update checks: read the Gitee release list and compare versions, off by default (a toggle in
  the settings; `ureq` is already a dependency);
- [x] Differentiated MCP tools: LaTeX → Word equations / MathML, Mermaid → SVG (both are existing
  in-process capabilities);
- [x] More real-world samples for web-page → Markdown: ruanyifeng.com and a cnblogs.com post
  (server-rendered comments) extract cleanly; a WeChat article link is still needed — search engines
  do not surface direct links and Sogou WeChat's path returns 404, so one real link is pending.

### 0.2.0 — Large-document performance

typemark currently re-parses the whole document on every keystroke (only the height table is
incremental); Rustdown parses just the active block per keystroke, and Rymo's block-level
incremental parser measures p50 4.1 ms on a 10 MB document. This release turns "smooth on large
documents" from a slogan into numbers:

- [x] Keystroke-to-frame latency benchmark: input p50 / p95 on 1 MB / 5 MB documents, into
  benchmarks/ and the README (benchmarked against Quiet.md's PERFORMANCE.md) — with incremental
  parsing 0.94 MB document p50 4 ms / p95 9 ms, 5.13 MB document p50 12 ms / p95 15 ms
  (measured 2026-12-24; the full-re-parse baseline was 7/12 and 30/38). Those two numbers only
  measure invalidation→presentation, not edit processing; from 0.2.1 the benchmark reports the two
  stages separately, see "Performance";
- [x] Block-level incremental parsing: re-parse only the edited block and its neighbours (the
  document tree already carries each block's source range; the hard parts are continuation lines
  of lists/quotes, footnotes and reference-style definitions; design first, then code) —
  anything uncertain falls back to a full parse, with fuzz tests asserting incremental results
  equal full-parse results;
- [x] Line-by-line Live Preview: lists and quotes switch only the cursor's line (benchmarked
  against Rymo/NoteFlow/Obsidian);
- [x] lite / full builds: lite drops Office/PDF import-export and Mermaid (formulas kept — typst
  is ~30 MB of the binary; the user chose to keep formulas, so the 25 MB target was dropped;
  lite 50.4 MB / full 54.8 MB);
- [x] Very-large-document memory re-checked: ~83 MB steady-state PSS at 0.94 MB, ~137 MB at
  5.13 MB (about +13 MB per MB; measured 2026-12-24). Further reduction arrived in 0.2.1
  through lazy document parsing (see below);

### 0.2.1 — Performance ②: memory

0.2.0 still rebuilt every derived table of the whole document on each keystroke and copied the
whole buffer each time, and opening a document built the whole tree and kept it resident. This
release makes the document model lazy:

- [x] Very-large-document memory: documents are parsed block by block lazily, blocks parsed when
  they come into view — a 20 MB document: 357 → 160 MB resident, each extra MB of source
  14 → 4.4 MB (measured 2026-12-26);
- [x] Typing does not scale with document size: an edit parses only the edited block and its
  neighbours, and derived tables are spliced over just that segment — main-thread CPU per
  keystroke in a 20 MB document 249 → 2.4 ms, the middle of the document same as the start;
- [x] The benchmark gains a "middle of the document" typing position and reports edit processing,
  invalidation→presentation and per-keystroke CPU separately; numbers filled into "Performance"
  and benchmarks/;
- [ ] gpui list chunking, an inline arena, a different allocator: evaluated and not done — after
  lazy parsing their projected gain is only 1–3 MB each; they stay in the candidate pool, to be
  re-evaluated when someone complains.

### 0.2.2 — Feature completeness

Benchmarked against TizuMark, inkling, SamMD and MarkFlowy:

- [ ] Presentation mode;
- [ ] Command palette;
- [ ] Shortcut power features: keymap export / import, recording bindings without modifiers and
  multi-key sequences.

### 0.2.3 — Workspace ①: files

The workspace is the biggest functional gap found in the research; per its recommendation it is
split into three steps, of which 0.2.x takes only the first:

- [ ] Recent-files list;
- [ ] Auto-reload when a file changes externally;
- [ ] Confirm unsaved changes before opening / dropping another document.

### 0.2.6 — Appearance

- [ ] Custom themes: colors and fonts defined in a config file;
- [ ] Follow-system theme: automatic light / dark switching.

### 0.3.0+ — Polish and interoperability (candidate pool, ordered by feedback)

Writing aids (LaTeX / emoji completion, focus mode, CJK typography cleanup, writing lint —
write-side features, waiting for users to ask); workspace ② vault (folder sidebar, vault-wide
search, `[[wiki-links]]`) and workspace ③ multi-open (tabs, version history) — all of them push
resident memory up, moved here from 0.2.x; syntax highlighting for more languages (mostly costs
binary size); open the current document in an external editor; inline images and inline Mermaid;
downloading remote images and multi-frame GIFs; attachments enhancements (`${filename}`
variables, content-hash dedup, orphan cleanup); macOS port and cross-platform shortcuts; formula
polish (UnicodeMath linear copy, stretchy arrows, `cases`/`aligned` linear text, Word-import LaTeX
cleanup, matrix-style Word export for aligned, mitex upgrade audit).

### Not pursuing

Built-in AI (typemark's role is being *called by* AI); whiteboard, graph view, built-in Git,
plugin systems; hosted image beds; eight UI languages; code signing and notarization (costs
money — wait until there are users).

## Known limitations

- Linux (Wayland / X11) is the primary platform; the Windows build is a cross-compiled
  installer (NSIS, per-user install, DirectX rendering with shaders embedded) and still
  experimental — the GUI has not been thoroughly tested on real Windows; macOS is not supported;
- Preview-mode selection can't drag across paragraphs (each paragraph is hit-tested
  by its own text element); in edit mode drag selection crosses blocks but can't enter
  table cells;
- Editing is plain-text based: Enter inside code blocks doesn't auto-indent; clicking
  blocks without text (images, rules) places the caret at the block's start or end;
- Table row/column commands work next to the caret only (no floating drag handles like
  Rustdown's); Shift+Enter inside a cell inserts a `<br>` line break (rendered as a
  break in reading mode); tables nested in quotes or lists can't be edited in place;
- When the caret enters a list or a quote the whole block turns into source (Obsidian
  switches line by line, typemark block by block);
- Images in the body take a whole line and never flow with text; animated images show
  their first frame; remote images are not downloaded and show a notice; code-block
  syntax highlighting covers common languages (SQL / Rust / C / Python / JS / JSON /
  Bash / TOML) and other languages render in a single colour;
- Mermaid diagrams keep their light background in the dark theme (they are rendered with
  a fixed palette and are not recoloured);
- File dialogs use the platform's native dialogs: the system dialog on Windows, and
  xdg-desktop-portal on Linux (every mainstream desktop ships it), falling back to
  `kdialog` or `zenity`; with none of them, "Open…" does nothing;
- import takes content and structure, never styling: Word formatting that isn't done with styles
  (a heading faked by changing the font size, layout done with blank lines) isn't recognized, and
  WordArt, text boxes, comments and tracked changes are dropped; PDF import gets neither images nor
  tables, and the reading order of multi-column pages can come out wrong; imported sub/superscripts
  and underlines are written as `<sub>`, `<sup>`, `<u>` inline HTML, which typemark's own preview
  shows as literal tags (exports and other readers display them correctly);
- most common formulas convert to Word equations; commands that don't convert (`\xrightarrow`-style
  labelled arrows, some package macros) are placed into the equation as LaTeX source. The exported
  Word files have only been tested in LibreOffice — their structure was checked against the OOXML
  specification, not in real Word;
- in exported Word files a multi-line aligned derivation (`aligned`) shows a stray ¿ before the
  `=` of every row in LibreOffice; the markup matches what Word itself writes and the artefact is
  LibreOffice's equation import — it has not been checked in real Word;
- "copy as Word formula" puts a Word HTML fragment on the clipboard; the result of pasting into real
  Word has not been verified yet;
- `[[note]]` wiki links don't navigate yet (`![[image.png]]` embeds work);
- pasting and dropping accept png / jpg / gif / webp / bmp / svg images only; formats the
  viewer cannot show, such as TIFF, are reported and not inserted;
- a formula is one unit in the layout: an inline formula that doesn't fit the rest of its line
  moves to the next line as a whole, and one wider than a full line continues on the next line,
  cut between glyphs; tall inline formulas (`\dfrac`, small inline matrices) shrink a little, and
  one that would have to shrink below 70% (an underbrace) shows as source; a display formula
  wider than the reading column is scaled down to fit; labelled arrows such as `\xrightarrow`
  don't stretch with the label; unsupported commands (like `\begin{Vmatrix}`) show as source
  with a note.
- limits of the command line, the MCP server and the skill file:
  - only tested on Linux; command-line output on Windows (borrowing the terminal's console) has not been
    tested on real Windows, and there is no macOS build;
  - conversions run the same code as Import and Export in the File menu, so the import and export limits
    above apply unchanged: PDF import only gets the text (no images or tables); Word and HTML bring
    content and structure only;
  - the web clipper finds the article from the page's structure (common class / id words and the share of
    link text), so a page with an unusual layout may keep some navigation text; pages whose content is
    generated by scripts (single-page apps) come out nearly empty, with a warning; pages that need a
    login give a warning and pages blocked by a human check fail outright — neither is retried. Images in
    a web page are not downloaded and keep their absolute addresses (images in a Word file are extracted
    into the attachments directory);
  - the MCP server only converts and clips; it never opens a window and has no "open this file in
    typemark" tool. Text results come back only as the start of the document in `preview` — write the
    full text to a file and read that;
  - the skill file is just a SKILL.md that the assistant reads to call the command line; it ships no
    scripts. Where each assistant reads skills and how it registers an MCP server is defined by that
    assistant's own documentation — typemark's presets only show the location and the syntax and put the
    file in place; they never edit the assistant's configuration files;
- the interface comes in two languages, Simplified Chinese and English (settings → Appearance → Language, or
  `language` in the config file):
  - any other system language falls back to English; on Windows "follow system" reads the current user's
    interface language, which has only been cross-compiled, not run on real Windows;
  - the English interface was checked screen by screen at the default window size; places where English is
    longer than Chinese (menus, the About dialog, the find bar) now size themselves to their text, but other
    window sizes were not checked one by one;
  - switching the language only changes the interface: the open document is left alone and the built-in
    sample is swapped for the other language's version; placeholder text written into imported and exported
    documents, and the description of pasted images, follow the interface language.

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

The math feature brings in third-party resources of their own — the mitex spec files
(Apache-2.0) and the New Computer Modern Math font (GUST Font License 1.0); their licenses
and the changes made to upstream are listed in
[`src/math/spec/NOTICE.md`](src/math/spec/NOTICE.md).

Keywords: Markdown editor, Markdown reader, Live Preview, WYSIWYG, Typora,
Obsidian, GPU-rendered, GPUI, Linux desktop app, open source.
