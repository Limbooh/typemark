//! 命令行（参数解析、convert / export / import / url / clip、skill、mcp、网页转 Markdown）的英文译文表。

pub(super) const TEXTS: &[(&str, &str)] = &[
    ("--{} 是开关，不带值", "--{} is a switch and takes no value"),
    ("--{} 后面要跟一个值（{}）", "--{} needs a value ({})"),
    ("--{} 要写数字：{}", "--{} must be a number: {}"),
    ("--{} 要在 {} 到 {} 之间：{}", "--{} must be between {} and {}: {}"),
    ("一个参数里写了两个带值的选项（--{}）", "Two options with values in one argument (--{})"),
    ("未知的选项：-{}", "Unknown option: -{}"),
    ("未知的选项：{}", "Unknown option: {}"),
    ("{}\n\n用法：{}\n\n选项：\n", "{}\n\nUsage: {}\n\nOptions:\n"),
    ("\n例子：\n", "\nExamples:\n"),

    // cli/mod.rs：报错、进度；长帮助常量（MAIN_HELP 等）在使用处 tr!(常量)
    ("typemark：不认识的参数 {}。--help 看用法", "typemark: unknown argument {}. Run --help for usage"),
    ("typemark {}：{}\n用 typemark {} --help 看用法。", "typemark {}: {}\nRun typemark {} --help for usage."),
    ("{} 是一个目录，输出要写到文件里", "{} is a directory; the output must be a file"),
    (
        "{} 已经存在，加 --force 覆盖，或者用 -o 指定别的文件",
        "{} already exists; add --force to overwrite it, or use -o to choose another file",
    ),
    (
        "typemark —— Markdown 阅读器与 Live Preview 编辑器\n\n用法：\n  typemark [选项] [文件.md]       打开图形界面（不带文件时是内置示例）\n  typemark convert <输入>…        转换：Markdown → PDF / HTML / Word，HTML / Word / PDF → Markdown\n  typemark export <文件.md>…      convert 的简写：从 Markdown 导出，不给 --to 就是 PDF\n  typemark import <文件>…         convert 的简写：PDF / HTML / Word 转成 Markdown\n  typemark url <网址>             把网页存成 Markdown\n  typemark clip <网址>            url 的别名\n  typemark mcp                    MCP 服务器（给 AI 助手用，走标准输入输出）\n  typemark skill [install]        给 AI 助手的技能文件\n\n选项：\n  --dark          深色主题打开\n  --selfcheck     不开窗做自检\n  -h, --help      这段帮助\n  -V, --version   版本号\n\n子命令的用法看 typemark <子命令> --help，几个例子：\n  typemark export 笔记.md\n  typemark import 报告.docx\n  typemark convert 说明.md --to html --dark\n  typemark clip https://example.com/posts/hello -o hello.md",
        "typemark - Markdown reader and Live Preview editor\n\nUsage:\n  typemark [options] [file.md]      Open the GUI (the built-in sample when no file is given)\n  typemark convert <input>…         Convert: Markdown → PDF / HTML / Word, HTML / Word / PDF → Markdown\n  typemark export <file.md>…        Shorthand for convert: export from Markdown, PDF unless --to is given\n  typemark import <file>…           Shorthand for convert: PDF / HTML / Word to Markdown\n  typemark url <URL>                Save a web page as Markdown\n  typemark clip <URL>               Alias for url\n  typemark mcp                      MCP server (for AI assistants, over stdin and stdout)\n  typemark skill [install]          Skill file for AI assistants\n\nOptions:\n  --dark          Open with the dark theme\n  --selfcheck     Run the self-check without opening a window\n  -h, --help      Show this help\n  -V, --version   Show the version\n\nRun typemark <command> --help for a subcommand's usage. A few examples:\n  typemark export notes.md\n  typemark import report.docx\n  typemark convert readme.md --to html --dark\n  typemark clip https://example.com/posts/hello -o hello.md",
    ),

    // cli/mod.rs：选项表里 Spec 的 help / value（表本身保持中文，usage() 显示时取译文）
    ("路径", "Path"),
    ("格式", "Format"),
    ("目录", "Directory"),
    ("秒", "Seconds"),
    ("助手", "Assistant"),
    (
        "输出文件；\"-\" 写到标准输出（这时只能有一个输入）",
        "Output file; \"-\" writes to stdout (then only one input is allowed)",
    ),
    (
        "目标格式：pdf | html | docx | md（不给就看 -o 的扩展名；输入是 Markdown 时必须给）",
        "Target format: pdf | html | docx | md (default: the extension of -o; required for Markdown input)",
    ),
    (
        "输入格式，只在输入是标准输入（\"-\"）时用；默认 md",
        "Input format, only used when the input is stdin (\"-\"); default md",
    ),
    ("导出 HTML 时用深色配色", "Use the dark color scheme for HTML output"),
    (
        "找相对路径的图片时多查的目录（相对输入文件，可以写几次）",
        "Extra directory to search for images with relative paths (relative to the input file; may be given several times)",
    ),
    (
        "导入时图片存到哪（相对输出文件）；不给就用配置文件里的",
        "Where to store images when importing (relative to the output file); defaults to the config file",
    ),
    ("输出文件已经存在时覆盖", "Overwrite the output file if it already exists"),
    ("结果按 JSON 输出", "Print the result as JSON"),
    ("这段帮助", "Show this help"),
    (
        "输出文件；\"-\" 写到标准输出（这时只能有一个输入，按 html）",
        "Output file; \"-\" writes to stdout (then only one input is allowed, and the format is html)",
    ),
    (
        "目标格式：pdf | html | docx（不给就看 -o 的扩展名，再没有按 pdf）",
        "Target format: pdf | html | docx (default: the extension of -o, then pdf)",
    ),
    (
        "输入格式：html | docx | pdf；输入是标准输入（\"-\"）时必须给",
        "Input format: html | docx | pdf; required when the input is stdin (\"-\")",
    ),
    (
        "图片存到哪（相对输出文件）；不给就用配置文件里的",
        "Where to store images (relative to the output file); defaults to the config file",
    ),
    (
        "输出文件（默认：按网址里的文件名，写在当前目录）",
        "Output file (default: the file name from the URL, in the current directory)",
    ),
    ("整个下载最多等多久；默认 30，最多 600", "How long to wait for the whole download; default 30, at most 600"),
    ("最多下载多少 MB；默认 20，最多 200", "Maximum download size; default 20, at most 200"),
    (
        "页面里内嵌图片的存放目录（相对输出文件）；不给就用配置文件里的",
        "Directory for images embedded in the page (relative to the output file); defaults to the config file",
    ),
    (
        "技能目录；默认按 --for 选的助手来，不给 --for 就是 ~/.agents/skills/typemark",
        "Skills directory; by default the one for the assistant chosen with --for, or ~/.agents/skills/typemark without --for",
    ),
    (
        "给哪家助手做预设（id 见 list）：claude、codex、cursor、gemini、opencode、zcode……",
        "Assistant to prepare the file for (ids are listed by list): claude, codex, cursor, gemini, opencode, zcode…",
    ),

    // cli/mod.rs：convert / export / import / url / skill 的帮助和用法错误
    ("pdf、html、docx 或 md", "pdf, html, docx or md"),
    ("pdf、html 或 docx", "pdf, html or docx"),
    ("html、docx 或 pdf", "html, docx or pdf"),
    (
        "typemark convert —— 不开窗口的格式转换\n\nMarkdown（.md）转成 PDF、HTML、Word；HTML、Word、PDF 转回 Markdown。\n不给 -o 时输出写在输入文件旁边，只换扩展名。一次可以转多个文件。",
        "typemark convert - File conversion without opening a window\n\nMarkdown (.md) to PDF, HTML or Word; HTML, Word and PDF back to Markdown.\nWithout -o the output is written next to the input file with the extension changed. Several files can be converted at once.",
    ),
    (
        "typemark export —— 把 Markdown 导出成 PDF / HTML / Word\n\nconvert 的简写：输入必须是 Markdown（.md）。\n目标格式先看 --to，再看 -o 的扩展名，都没有就按 pdf。不给 -o 时输出写在输入文件旁边，只换扩展名。\n一次可以转多个文件。",
        "typemark export - Export Markdown to PDF / HTML / Word\n\nShorthand for convert: the input must be Markdown (.md).\nThe target format comes from --to first, then from the extension of -o, and defaults to pdf. Without -o the output is written next to the input file with the extension changed.\nSeveral files can be converted at once.",
    ),
    (
        "typemark import —— 把 PDF / HTML / Word 转成 Markdown\n\nconvert 的简写：输入是 .pdf、.html 或 .docx，输出是 Markdown。\n不给 -o 时输出写在输入文件旁边，扩展名改成 .md。一次可以转多个文件。",
        "typemark import - Convert PDF / HTML / Word to Markdown\n\nShorthand for convert: the input is .pdf, .html or .docx, the output is Markdown.\nWithout -o the output is written next to the input file with the extension changed to .md. Several files can be converted at once.",
    ),
    ("typemark convert <输入>… [选项]", "typemark convert <input>… [options]"),
    ("typemark convert 笔记.md --to pdf", "typemark convert notes.md --to pdf"),
    ("typemark convert 报告.docx -o 报告.md", "typemark convert report.docx -o report.md"),
    ("typemark export <文件.md>… [选项]", "typemark export <file.md>… [options]"),
    ("typemark export 笔记.md", "typemark export notes.md"),
    ("typemark export 说明.md -o /tmp/说明.pdf", "typemark export readme.md -o /tmp/readme.pdf"),
    ("typemark import <文件>… [选项]", "typemark import <file>… [options]"),
    ("typemark import 报告.docx", "typemark import report.docx"),
    ("typemark import 网页.html 另一页.html", "typemark import page.html another.html"),
    ("typemark import 论文.pdf -o 论文.md", "typemark import paper.pdf -o paper.md"),
    ("没给 Markdown 文件", "No Markdown file given"),
    ("没给要转成 Markdown 的文件", "No file given to convert to Markdown"),
    ("没给输入文件", "No input file given"),
    ("给了 -o 时只能有一个输入文件", "Only one input file is allowed when -o is given"),
    ("标准输入（\"-\"）只能单独作为输入", "stdin (\"-\") can only be used as the sole input"),
    ("--{} 只能是 {}", "--{} must be one of {}"),
    (
        "Markdown 要用 --to 指定转成什么（pdf、html 或 docx）",
        "Markdown input needs --to to say what to convert to (pdf, html or docx)",
    ),
    (
        "export 只从 Markdown 导出；别的格式先用 import 转成 Markdown",
        "export only converts from Markdown; convert other formats to Markdown with import first",
    ),
    (
        "从标准输入读入时要写 --from（html、docx 或 pdf）",
        "--from is required (html, docx or pdf) when reading from stdin",
    ),
    (
        "import 是把 PDF / HTML / Word 转成 Markdown；输入要是 .pdf、.html 或 .docx 文件",
        "import converts PDF / HTML / Word to Markdown; the input must be a .pdf, .html or .docx file",
    ),
    ("注意：{}", "Warning: {}"),
    (
        "下载网页，只留文章正文（导航、侧栏、页脚去掉），相对链接补成绝对地址，\n标题、来源、作者、发布时间写在文档开头的属性区里。地址是 PDF 时按 PDF 导入。\n靠脚本生成内容的页面（单页应用）可能转出来几乎是空的，这时会给出警告。\n下载走环境变量里的代理：HTTPS_PROXY / HTTP_PROXY / ALL_PROXY / NO_PROXY。",
        "Download a web page and keep only the article body (navigation, sidebars and footers are dropped); relative links are turned into absolute ones,\nand the title, source, author and publish date are written into the front matter at the top of the document. PDF addresses are imported as PDF.\nPages whose content is generated by scripts (single-page apps) may come out almost empty; a warning is given then.\nDownloads use the proxy from the environment: HTTPS_PROXY / HTTP_PROXY / ALL_PROXY / NO_PROXY.",
    ),
    ("（url 的别名）", " (alias for url)"),
    ("typemark {} —— 把网页存成 Markdown{}\n\n{}", "typemark {} - Save a web page as Markdown{}\n\n{}"),
    ("typemark {} <网址> [选项]", "typemark {} <URL> [options]"),
    ("没给网址", "No URL given"),
    ("只接受一个网址", "Only one URL is accepted"),
    (
        "typemark skill —— 给 AI 助手的技能文件\n\n一份 SKILL.md，写明 typemark 的命令行怎么用：转换文档、把网页存成 Markdown、MCP 服务器怎么接。\n装进助手读技能的目录，它就知道什么时候、怎么调用 typemark。\n每家助手读技能的目录、登记 MCP 的写法都不一样，用 --for 选一家，文件会落到它的目录里，\n里面登记 MCP 的写法也换成它的；不给 --for 就是好几家助手都读的 ~/.agents/skills。\n\n动作：\n  install   写进技能目录，已有的会更新\n  show      把 SKILL.md 打印到标准输出\n  path      技能文件该放的位置\n  mcp       打印登记 MCP 服务器的写法（有命令的给命令，没有的给配置片段）\n  list      每家助手读技能的目录、登记 MCP 的位置",
        "typemark skill - Skill file for AI assistants\n\nOne SKILL.md that explains how to use the typemark command line: converting documents, saving web pages as Markdown, and how to connect to the MCP server.\nPut it in the directory where an assistant reads skills, and it knows when and how to call typemark.\nEach assistant reads skills from its own directory and registers MCP in its own way. Choose one with --for and the file is written to its directory,\nwith its way of registering MCP in it; without --for it goes to ~/.agents/skills, which several assistants read.\n\nActions:\n  install   Write the skill file into the skills directory; an existing file is updated\n  show      Print SKILL.md to stdout\n  path      Where the skill file goes\n  mcp       Print how to register the MCP server (the command if there is one, otherwise a configuration snippet)\n  list      Skills directory and MCP registration location of each assistant",
    ),
    ("typemark skill [install|show|path|mcp|list] [选项]", "typemark skill [install|show|path|mcp|list] [options]"),
    ("不认识的助手 {}，typemark skill list 看都有谁", "Unknown assistant {}; run typemark skill list to see them all"),
    ("技能文件已更新", "Skill file updated"),
    ("技能文件已写入", "Skill file written"),
    (
        "助手重启或重新加载技能后生效。MCP 服务器还没登记的话：{}",
        "Takes effect after the assistant restarts or reloads its skills. If the MCP server is not registered yet: {}",
    ),
    (
        "助手重启或重新加载技能后生效；别的助手用 --for 选它的预设。",
        "Takes effect after the assistant restarts or reloads its skills; pick another assistant's preset with --for.",
    ),
    ("  技能目录：~/{}", "  Skills directory: ~/{}"),
    ("  命令：{}", "  Command: {}"),
    ("只认 install、show、path、mcp、list 五个动作", "Only five actions are accepted: install, show, path, mcp, list"),

    // cli/skill.rs：ASSISTANTS 表里的 name / note，mcp_where，mcp_section，install
    ("通用", "General"),
    (
        "~/.agents/skills 是好几家助手都读的共享目录；MCP 片段是 MCP 官方示例的写法。",
        "~/.agents/skills is a shared directory that several assistants read; the MCP snippet follows the official MCP example.",
    ),
    (
        "OpenCode 1.x 把服务器名字直接写在 mcp 下，没有 servers 这一层；用命令登记两个版本都行。",
        "OpenCode 1.x puts the server name directly under mcp without a servers level; registering with the command works for both versions.",
    ),
    (
        "Copilot 命令行和 VS Code 里的 Copilot 共用这个文件；VS Code 的文档把 type 写成 stdio。",
        "The Copilot CLI and Copilot in VS Code share this file; the VS Code documentation writes type as stdio.",
    ),
    (
        "旧版 Windsurf 读 ~/.codeium/windsurf/ 下的同名位置。",
        "Older Windsurf versions read the same location under ~/.codeium/windsurf/.",
    ),
    (
        "VS Code 插件版在它自己的 MCP 面板里编辑同一份内容。",
        "The VS Code extension edits the same content in its own MCP panel.",
    ),
    (
        "在 Roo Code 的 MCP 面板里点 Edit Global MCP，把片段里的内容并进去。",
        "In the MCP panel of Roo Code, click Edit Global MCP and merge the content of the snippet into it.",
    ),
    ("改完要点 Reload Configuration。", "Click Reload Configuration after the change."),
    (
        "MCP 服务器在 TRAE 的 MCP 面板里添加，命令填 {exe} mcp。",
        "MCP servers are added in the MCP panel of TRAE; use {exe} mcp as the command.",
    ),
    (
        "以读 mcpServers 配置段的客户端为例，别的助手换成它自己的写法",
        "Shown for clients that read the mcpServers configuration section; other assistants use their own format",
    ),
    (
        "写进 ~/{}；文件里已经有别的内容时，只把 typemark 这一项并进去",
        "Write it into ~/{}; if the file already has other content, merge in only the typemark entry",
    ),
    ("在 {} 的 MCP 设置界面里添加", "Add it in the MCP settings of {}"),
    (
        "登记方式（以读 `mcpServers` 配置段的客户端为例；别的助手换成它自己的写法，`{} skill list` 列了几家常见的）：\n\n```json\n{}\n```",
        "How to register it (shown for clients that read the `mcpServers` configuration section; other assistants use their own format, and `{} skill list` lists the common ones):\n\n```json\n{}\n```",
    ),
    ("在 {} 里登记（{}）：\n\n", "Register it in {} ({}):\n\n"),
    ("```{}\n{}```\n\n或者直接运行：\n\n```\n{}\n```\n", "```{}\n{}```\n\nOr simply run:\n\n```\n{}\n```\n"),
    ("建不出目录 {}：{}", "Could not create the directory {}: {}"),
    ("写不进 {}：{}", "Cannot write {}: {}"),

    // cli/mcp.rs：协议错误、参数错误和 initialize 的 instructions
    ("消息不是合法的 JSON：{}", "The message is not valid JSON: {}"),
    ("消息必须是一个 JSON 对象", "The message must be a JSON object"),
    ("不支持的方法：{}", "Unsupported method: {}"),
    (
        "typemark 在本机做文档转换，不开窗口。Markdown 转 PDF / HTML / Word 用 convert_document；把网页存成 Markdown 用 url_to_markdown；版本和支持的格式看 typemark_info。导入 PDF 只拿得到文字；网页靠脚本生成内容时转出来几乎是空的。输出文件默认写在输入文件旁边，已存在的文件要带 force 才覆盖。命令行用法：{} --help",
        "typemark converts documents locally without opening a window. Use convert_document to convert Markdown to PDF / HTML / Word; url_to_markdown to save a web page as Markdown; {} See typemark_info for the version and the supported formats. Importing PDF only gets the text; pages whose content is generated by scripts come out almost empty. The output file is written next to the input file by default, and an existing file is overwritten only with force. Command line usage: {} --help",
    ),
    ("tools/call 缺少 name", "tools/call is missing name"),
    (
        "MCP 模式下标准输入被协议占着，input 请给文件路径",
        "In MCP mode stdin is taken by the protocol; give input as a file path",
    ),
    ("timeout_seconds 要是 0 到 600 之间的秒数", "timeout_seconds must be a number of seconds between 0 and 600"),
    ("没有这个工具：{}", "No such tool: {}"),
    ("{} 要是字符串", "{} must be a string"),
    ("{} 要是 true 或 false", "{} must be true or false"),
    ("{} 要是字符串数组", "{} must be an array of strings"),
    ("{} 只能是 pdf、html、docx 或 md", "{} must be one of pdf, html, docx or md"),
    ("{} 必填", "{} is required"),

    // cli/convert.rs：转换的错误和进度
    ("读标准输入失败：{}", "Failed to read stdin: {}"),
    ("读取 {} 失败：{}", "Failed to read {}: {}"),
    ("文件名不是合法的 UTF-8：{}", "File name is not valid UTF-8: {}"),
    (
        "认不出 {} 的格式：只支持 .md .html .docx .pdf",
        "Cannot tell the format of {}: only .md .html .docx .pdf are supported",
    ),
    (
        "Markdown 可以转成 pdf、html 或 docx，用 --to 指定要哪种",
        "Markdown can be converted to pdf, html or docx; pass --to to say which",
    ),
    ("输入已经是 {} 了", "The input is already {}"),
    (
        "{} 只能转成 Markdown（先用它转成 Markdown，再转别的格式）",
        "{} can only be converted to Markdown (convert it to Markdown first, then to another format)",
    ),
    ("{} 是二进制文件，只能用 -o 写进文件", "{} is a binary format and can only be written to a file with -o"),
    (
        "从标准输入读入时要给出 -o（文件，或者 - 表示标准输出）",
        "-o is required when reading from stdin (a file, or - for stdout)",
    ),
    ("{} 不是 UTF-8 编码，先转成 UTF-8 再试", "{} is not UTF-8 encoded; convert it to UTF-8 first"),
    ("\n\n…（只显示开头，全文在 {}）", "\n\n… (only the beginning is shown; the full text is in {})"),
    ("写标准输出失败：{}", "Failed to write to stdout: {}"),

    // cli/web.rs：下载和剪藏的错误、警告
    ("服务器返回 HTTP {}", "The server returned HTTP {}"),
    (
        "等得太久，服务器没有在限时内回完（--timeout 调大一点再试）",
        "Timed out: the server did not finish within the time limit (raise --timeout and try again)",
    ),
    ("找不到这个域名", "Host not found"),
    ("连不上服务器", "Could not connect to the server"),
    (
        "代理地址不对（看环境变量 HTTPS_PROXY / HTTP_PROXY / ALL_PROXY）",
        "Invalid proxy address (check the HTTPS_PROXY / HTTP_PROXY / ALL_PROXY environment variables)",
    ),
    (
        "网页超过大小上限（{}，--max-size 调大一点再试）",
        "The page exceeds the size limit ({}, raise --max-size and try again)",
    ),
    ("网址不对：{}", "Invalid URL: {}"),
    ("只支持 http 和 https 开头的网址：{}", "Only http and https URLs are supported: {}"),
    (
        "这个地址返回的不是网页，是 {}；只处理 HTML 页面和 PDF",
        "The address did not return a web page but {}; only HTML pages and PDF are handled",
    ),
    (
        "被人机验证拦住了，没有拿到正文：{}。在浏览器里打开一次、过了验证再试；或者把网页另存成 HTML，用 convert 转换",
        "Blocked by a bot check, no article was retrieved: {}. Open it once in a browser, pass the check and try again; or save the page as HTML and convert it with convert",
    ),
    (
        "这个页面像是登录页：内容要登录以后才看得到，转出来的多半不是你要的东西",
        "This page looks like a login page: the content is only visible after logging in, so the result is probably not what you wanted",
    ),
    (
        "网页原文很长，转出来的文字却很少：这个页面的内容多半是脚本生成的，命令行拿不到",
        "The page source is long but little text came out: the content is probably generated by scripts, which the command line cannot get",
    ),
    // MCP 服务器与更新检查
    ("mermaid 渲染失败：{}", "Mermaid rendering failed: {}"),
    ("这条公式转不成 Word 公式：{}", "This formula cannot be converted to a Word equation: {}"),
    ("这条公式转不成 MathML：{}", "This formula cannot be converted to MathML: {}"),
    ("{} 已经存在，加 force 才覆盖", "{} already exists; pass force to overwrite"),
    ("等得太久，服务器没有在限时内回", "Timed out waiting for the server"),
    ("连不上 gitee.com", "Cannot reach gitee.com"),
    ("读取响应失败：{}", "Failed to read the response: {}"),
    ("响应不是 JSON：{}", "The response is not JSON: {}"),
    ("响应里没有 tag_name", "The response has no tag_name"),
    (
        "typemark 在本机做文档转换，不开窗口。Markdown 转 PDF / HTML / Word 用 convert_document；把网页存成 Markdown 用 url_to_markdown；LaTeX 公式转成 Word 原生公式（OMML）或 MathML 用 latex_to_word_math；Mermaid 图渲染成 SVG 用 mermaid_to_svg；版本和支持的格式看 typemark_info。导入 PDF 只拿得到文字；网页靠脚本生成内容时转出来几乎是空的。输出文件默认写在输入文件旁边，已存在的文件要带 force 才覆盖。命令行用法：{} --help",
        "typemark converts documents locally, without opening a window. Use convert_document for Markdown to PDF / HTML / Word; url_to_markdown to save a web page as Markdown; latex_to_word_math to turn a LaTeX formula into Word's native equation (OMML) or MathML; mermaid_to_svg to render a Mermaid diagram as SVG; typemark_info for the version and supported conversions. PDF import extracts text only; pages whose content is generated by scripts come out nearly empty. Output files are written next to the input by default; existing files need force to be overwritten. CLI usage: {} --help"
    ),
    (
        "typemark 在本机做文档转换，不开窗口。Markdown 转 PDF / HTML / Word 用 convert_document；把网页存成 Markdown 用 url_to_markdown；LaTeX 公式转成 Word 原生公式（OMML）或 MathML 用 latex_to_word_math；{}版本和支持的格式看 typemark_info。导入 PDF 只拿得到文字；网页靠脚本生成内容时转出来几乎是空的。输出文件默认写在输入文件旁边，已存在的文件要带 force 才覆盖。命令行用法：{} --help",
        "typemark converts documents locally, without opening a window. Use convert_document for Markdown to PDF / HTML / Word; url_to_markdown to save a web page as Markdown; latex_to_word_math to turn a LaTeX formula into Word's native equation (OMML) or MathML; {} See typemark_info for the version and supported conversions. PDF import extracts text only; pages whose content is generated by scripts come out nearly empty. Output files are written next to the input by default; existing files need force to be overwritten. CLI usage: {} --help"
    ),
    ("lite 构建不含 mermaid 渲染", "The lite build has no Mermaid rendering"),
];
