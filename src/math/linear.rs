//! LaTeX → 可复制的线性文本：选中公式复制、目录标题、纯文本导出用的都是它。
//! 做法是先让 latex2mathml 转成 MathML，再把这棵树写成 Unicode 的线性写法，例如
//! `(−b ± √(b^2 − 4ac))/(2a)`、`∑_(i = 1)^(n) i`、`lim_(x → 0) (sin x)/x`。
//! 转换失败、或遇到 latex2mathml 不认识的命令时，原样返回 LaTeX 源码。

use std::fmt::Write as _;

use roxmltree::Node;

/// latex2mathml 不认的写法先换成它认的等价写法：多行环境折成矩阵，带参数的装饰命令只留内容，
/// 算子名换成 `\operatorname`，其余查表换成等价的命令；`\text{}` 的内容摘出来单独放。
fn prepare(latex: &str) -> (String, Vec<String>) {
    let mut texts = Vec::new();
    (rewrite(latex, "&", &mut texts), texts)
}

/// 改写一段 LaTeX。`amp`：这一层的 `&` 换成什么（矩阵的列分隔符、多行环境的对齐点、分段条件的间隔各不相同）。
/// `texts`：`\text{}` 里的文字摘到这里，输出里留一个占位符（转换器只认纯字母的文字）。
fn rewrite(latex: &str, amp: &str, texts: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(latex.len() + 32);
    let mut rest = latex;
    while let Some(at) = rest.find(['\\', '&']) {
        out.push_str(&rest[..at]);
        if rest[at..].starts_with('&') {
            out.push_str(amp);
            rest = &rest[at + 1..];
            continue;
        }
        let (name, after) = command(&rest[at + 1..]);
        rest = after;
        let name = name.trim_end_matches('*');
        match name {
            "(" | ")" | "[" | "]" => {}
            "begin" => {
                let Some((env, after)) = group(rest) else {
                    out.push_str("\\begin");
                    continue;
                };
                rest = after;
                let env = env.trim();
                // array 的列格式、alignat 的列数、带 * 的环境的对齐方式：都是参数，丢掉
                rest = optional(rest).1;
                if matches!(env, "array" | "alignat" | "alignedat" | "darray") {
                    rest = group(rest).map_or(rest, |(_, after)| after);
                }
                let Some(shape) = environment(env) else {
                    // latex2mathml 自己认的环境：原样留着，只处理里面的命令
                    out.push_str("\\begin{");
                    out.push_str(env);
                    out.push('}');
                    continue;
                };
                let Some((body, after)) = until_end(rest, env) else {
                    out.push_str("\\begin{");
                    out.push_str(env);
                    out.push_str("}\\begin{matrix}");
                    continue;
                };
                rest = after;
                let _ = write!(out, "{}\\begin{{matrix}}{}\\end{{matrix}}{}", shape.open, rewrite(body, shape.amp, texts), shape.close);
            }
            "text" => {
                let Some((text, after)) = group(rest) else {
                    out.push_str("\\text");
                    continue;
                };
                rest = after;
                let _ = write!(out, "\\text{{{TEXT_TAG}{}}}", base26(texts.len()));
                texts.push(plain_text(text));
            }
            "set" => {
                if let Some((inner, after)) = group(rest) {
                    rest = after;
                    let _ = write!(out, "\\{{{}\\}}", rewrite(inner, amp, texts));
                } else {
                    out.push_str("\\set");
                }
            }
            "substack" => {
                if let Some((inner, after)) = group(rest) {
                    rest = after;
                    let _ = write!(out, "\\begin{{matrix}}{}\\end{{matrix}}", rewrite(inner, "&", texts));
                } else {
                    out.push_str("\\substack");
                }
            }
            "xrightarrow" | "xleftarrow" => {
                let (below, after) = optional(rest);
                rest = after;
                if let Some((above, after)) = group(rest) {
                    rest = after;
                    let arrow = if name == "xrightarrow" { "\\rightarrow" } else { "\\leftarrow" };
                    match below {
                        Some(below) => {
                            let _ = write!(out, "\\overset{{{}}}{{\\underset{{{}}}{{{}}}}}", rewrite(above, amp, texts), rewrite(below, amp, texts), arrow);
                        }
                        None => {
                            let _ = write!(out, "\\overset{{{}}}{{{}}}", rewrite(above, amp, texts), arrow);
                        }
                    }
                } else {
                    out.push('\\');
                    out.push_str(name);
                }
            }
            "stackrel" => out.push_str("\\overset"),
            "mathring" => out.push_str("\\overset{\\circ}"),
            "overleftrightarrow" => out.push_str("\\overset{\\leftrightarrow}"),
            "underrightarrow" => out.push_str("\\underset{\\rightarrow}"),
            "underleftarrow" => out.push_str("\\overleftarrow"),
            "textrm" | "textnormal" | "textup" | "textmd" | "textsc" | "textsf" | "textsl" | "textit" | "textbf" | "texttt" => {
                out.push_str("\\text")
            }
            "not" => {
                let (next, after) = command(rest.trim_start());
                let (replacement, next) = match next {
                    "=" => (Some("\\neq"), after),
                    "in" => (Some("\\notin"), after),
                    "subset" => (Some("\\nsubseteq"), after),
                    _ => (None, rest),
                };
                match replacement {
                    Some(replacement) => {
                        out.push_str(replacement);
                        rest = next;
                    }
                    None => out.push_str("\\not"),
                }
            }
            "bmod" => out.push_str("\\text{mod}"),
            "pmod" | "mod" => {
                if let Some((inner, after)) = group(rest) {
                    rest = after;
                    if name == "pmod" {
                        let _ = write!(out, "\\ (\\text{{mod}}\\ {})", rewrite(inner, amp, texts));
                    } else {
                        let _ = write!(out, "\\text{{mod}}\\ {}", rewrite(inner, amp, texts));
                    }
                } else {
                    out.push('\\');
                    out.push_str(name);
                }
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                rest = optional(rest).1;
                out.push_str("\\frac");
            }
            name if OPERATORS.contains(&name) => {
                let _ = write!(out, "\\operatorname{{{name}}}");
            }
            name if SIZE.contains(&name) => {
                // `\Big(` 这类只改定界符的大小：大小丢掉，定界符留着
                let after = rest.trim_start();
                if let Some(after) = after.strip_prefix('\\') {
                    let (delimiter, after) = command(after);
                    let _ = write!(out, "\\{delimiter}");
                    rest = after;
                } else if after.starts_with(['(', '[', '|', '/', '.', '+', '-', '=', '<', '>', '!']) {
                    out.push_str(&after[..1]);
                    rest = &after[1..];
                }
            }
            name if DROP.contains(&name) => {}
            name if ALIASES.iter().any(|(from, _)| *from == name) => {
                out.push_str(ALIASES.iter().find(|(from, _)| *from == name).map_or(name, |(_, to)| to));
            }
            _ => {
                if let Some((_, count)) = DROP_ARGUMENT.iter().find(|(known, _)| *known == name) {
                    for _ in 0..*count {
                        rest = group(rest).map_or(rest, |(_, after)| after);
                    }
                } else if let Some((_, keep)) = KEEP_ARGUMENT.iter().find(|(known, _)| *known == name) {
                    rest = optional(rest).1;
                    let mut kept = None;
                    for _ in 0..=*keep {
                        match group(rest) {
                            Some((inner, after)) => {
                                rest = after;
                                kept = Some(inner);
                            }
                            None => {
                                kept = None;
                                break;
                            }
                        }
                    }
                    if let Some(inner) = kept {
                        out.push_str(&rewrite(inner, amp, texts));
                    }
                } else {
                    out.push('\\');
                    out.push_str(name);
                }
            }
        }
    }
    out.push_str(rest);
    out
}

/// 命令名（`\` 后面的字母串，或者单个符号）和它后面的内容。
fn command(rest: &str) -> (&str, &str) {
    let end = rest.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    if end == 0 { rest.split_at(1) } else { rest.split_at(end) }
}

/// 紧跟着的一个花括号组：里面的内容、组后面的内容。
fn group(rest: &str) -> Option<(&str, &str)> {
    let inner = rest.trim_start().strip_prefix('{')?;
    let mut depth = 0usize;
    let mut chars = inner.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '{' => depth += 1,
            '}' if depth == 0 => return Some((&inner[..at], &inner[at + 1..])),
            '}' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// 紧跟着的一个方括号组（可有可无）。
fn optional(rest: &str) -> (Option<&str>, &str) {
    let trimmed = rest.trim_start();
    match trimmed.strip_prefix('[').and_then(|inner| inner.find(']').map(|at| (&inner[..at], &inner[at + 1..]))) {
        Some((inner, after)) => (Some(inner), after),
        None => (None, rest),
    }
}

/// 找到与开着的 `\begin{env}` 配对的 `\end{env}`：中间的内容、`\end{env}` 后面的内容。
fn until_end<'a>(rest: &'a str, env: &str) -> Option<(&'a str, &'a str)> {
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(start) = rest[at..].find('\\') {
        let start = at + start;
        let (name, after) = command(&rest[start + 1..]);
        if matches!(name, "begin" | "end") {
            if let Some((inner, after)) = group(after) {
                if name == "begin" {
                    depth += 1;
                } else if depth == 0 && inner.trim() == env {
                    return Some((&rest[..start], after));
                } else {
                    depth = depth.saturating_sub(1);
                }
            }
        }
        at = start + 1;
    }
    None
}

struct Shape {
    open: &'static str,
    close: &'static str,
    amp: &'static str,
}

/// latex2mathml 只认 `matrix` 和几个带定界符的矩阵环境，其它的多行环境按形状折成「定界符 + 矩阵」。
fn environment(name: &str) -> Option<Shape> {
    Some(match name {
        "matrix" | "smallmatrix" => Shape { open: "", close: "", amp: "&" },
        "pmatrix" => Shape { open: "\\left(", close: "\\right)", amp: "&" },
        "bmatrix" => Shape { open: "\\left[", close: "\\right]", amp: "&" },
        "Bmatrix" => Shape { open: "\\left\\{", close: "\\right\\}", amp: "&" },
        "vmatrix" => Shape { open: "\\left|", close: "\\right|", amp: "&" },
        "Vmatrix" => Shape { open: "\\left\\|", close: "\\right\\|", amp: "&" },
        "cases" | "dcases" => Shape { open: "\\left\\{", close: "\\right.", amp: "&" },
        "rcases" | "drcases" => Shape { open: "\\left.", close: "\\right\\}", amp: "&" },
        // 对齐点记成一个 5/18 em 的空格：折出来是单列矩阵，导出 Word 时按这个记号写成公式数组
        "aligned" | "align" | "alignat" | "alignedat" | "split" | "flalign" | "gathered" | "gather" | "equation" | "eqnarray" | "multline" | "array" | "darray" => {
            Shape { open: "", close: "", amp: "\\;" }
        }
        _ => return None,
    })
}

/// 这些算子名 latex2mathml 不认，换成 `\operatorname`。
const OPERATORS: &[&str] = &["argmin", "argmax", "sgn", "deg", "hom", "lg", "tr", "rank", "Pr", "gcd"];

/// 只改定界符大小的前缀。
const SIZE: &[&str] = &[
    "big", "Big", "bigg", "Bigg", "bigl", "bigr", "Bigl", "Bigr", "biggl", "biggr", "Biggl", "Biggr", "bigm", "Bigm", "biggm", "Biggm",
];

/// 不影响内容、直接丢掉的命令。
const DROP: &[&str] = &[
    "notag", "nonumber", "qedhere", "displaystyle", "textstyle", "scriptstyle", "scriptscriptstyle", "limits", "nolimits", "small",
    "tiny", "footnotesize", "scriptsize", "normalsize", "large", "huge", "Huge", "bigskip", "medskip", "smallskip", "newline", "noindent",
    // 多行环境里的表格线：折成一行文字后没有对应物
    "hline", "hdashline", "omit",
];

/// 连着几个参数一起丢掉的命令。
const DROP_ARGUMENT: &[(&str, usize)] = &[
    ("label", 1),
    ("tag", 1),
    ("phantom", 1),
    ("hphantom", 1),
    ("vphantom", 1),
    ("pdfsave", 0),
    ("pdfrestore", 0),
    ("cline", 1),
    ("noalign", 1),
];

/// 只留某一个参数内容的命令：`\boxed{x}`、`\color{red}{x}`、`\raisebox{1em}{x}`。
const KEEP_ARGUMENT: &[(&str, usize)] = &[
    ("color", 1), ("textcolor", 1), ("boxed", 0), ("cancel", 0), ("bcancel", 0), ("xcancel", 0), ("fbox", 0), ("slashed", 0),
    ("mathllap", 0), ("mathrlap", 0), ("mathclap", 0), ("resizebox", 2), ("scalebox", 1), ("rotatebox", 1), ("raisebox", 1),
    ("parbox", 1), ("makebox", 0),
];

/// 换成等价的命令。
const ALIASES: &[(&str, &str)] = &[
    ("le", r"\leq"),
    ("ge", r"\geq"),
    ("ne", r"\neq"),
    ("to", r"\rightarrow"),
    ("varnothing", r"\emptyset"),
    ("lVert", r"\|"),
    ("rVert", r"\|"),
    ("lvert", r"|"),
    ("rvert", r"|"),
    ("vert", r"|"),
    ("dots", r"\ldots"),
    ("dotsb", r"\cdots"),
    ("dotsc", r"\ldots"),
    ("dotsi", r"\ldots"),
    ("dotsm", r"\cdots"),
    ("oiint", r"\oint\oint"),
    ("oiiint", r"\oint\oint\oint"),
    ("bigotimes", r"\otimes"),
];

/// latex2mathml 把 `<`、`>` 原样写进文本节点，尖括号写成 HTML 实体，都不是合法的 XML；整理后再解析。
fn sanitize(xml: &str) -> String {
    let expanded = xml
        .replace("&lang;", "\u{27E8}")
        .replace("&rang;", "\u{27E9}")
        .replace("&dollar;", "$");
    let xml = expanded.as_str();
    let mut out = String::with_capacity(xml.len());
    let mut chars = xml.chars().peekable();
    while let Some(c) = chars.next() {
        let tag_start = chars
            .peek()
            .is_some_and(|next| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?'));
        match c {
            '<' if !tag_start => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
    out
}

/// LaTeX 公式（不带 `$`）→ MathML：转换器报错、输出不是合法 XML 都返回 `None`，调用方退回源码。
/// `display`：块级公式。
pub(crate) fn mathml(latex: &str, display: bool) -> Option<String> {
    let style = if display { latex2mathml::DisplayStyle::Block } else { latex2mathml::DisplayStyle::Inline };
    let xml = convert(latex.trim(), style)?;
    if roxmltree::Document::parse(&xml).is_err() {
        return None;
    }
    // 内容整个由可丢掉的命令组成（`$\displaystyle$`）：什么都不剩，按转换失败处理
    let spoken: String = xml.split('<').filter_map(|part| part.split_once('>').map(|(_, text)| text)).collect();
    (!spoken.trim().is_empty()).then_some(xml)
}

/// LaTeX → MathML：改写、转换、把摘出来的文字放回去。转换器报错或者输出里留着它的报错标记都返回 `None`。
fn convert(latex: &str, style: latex2mathml::DisplayStyle) -> Option<String> {
    let (prepared, texts) = prepare(&crate::math::expand_macros(latex));
    let xml = sanitize(&latex2mathml::latex_to_mathml(&prepared, style).ok()?);
    if xml.contains("[PARSE ERROR") {
        return None;
    }
    Some(texts.iter().enumerate().fold(xml, |xml, (index, text)| {
        let tag = format!("{TEXT_TAG}{}", base26(index));
        let mut escaped = String::new();
        for c in text.chars() {
            match c {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                c if c.is_control() && c != '\n' => {}
                c => escaped.push(c),
            }
        }
        xml.replace(&format!(">{tag}<"), &format!(">{escaped}<"))
    }))
}

/// LaTeX 公式（不带 `$`）→ 线性文本。
pub fn linear(latex: &str) -> String {
    let Some(xml) = convert(latex.trim(), latex2mathml::DisplayStyle::Inline) else {
        return latex.trim().to_string();
    };
    let Ok(doc) = roxmltree::Document::parse(&xml) else {
        return latex.trim().to_string();
    };
    let out = sequence(doc.root_element().children().collect());
    if out.is_empty() {
        return latex.trim().to_string();
    }
    out
}

/// `\text{}` 占位符的前缀，后面接序号（字母编码）。
const TEXT_TAG: &str = "TMTEXT";

fn base26(mut index: usize) -> String {
    let mut out = String::from("aaaa");
    for at in (0..4).rev() {
        let digit = char::from(b'a' + (index % 26) as u8);
        out.replace_range(at..at + 1, &digit.to_string());
        index /= 26;
    }
    out
}

/// `\text{}` 里的内容写成纯文字：转义还原，小间距换成空格，嵌套的花括号去掉，行内公式的定界符去掉。
fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(c @ ('&' | '%' | '_' | '#' | '{' | '}' | '$')) => out.push(c),
                Some(',') => out.push('\u{2009}'),
                Some(';') => out.push('\u{2005}'),
                Some(' ') | Some('\\') => out.push(' '),
                Some('(') | Some(')') => {}
                Some(c) if c.is_ascii_alphabetic() => {
                    let mut name = c.to_string();
                    while chars.peek().is_some_and(char::is_ascii_alphabetic) {
                        name.push(chars.next().unwrap_or_default());
                    }
                    out.push_str(match name.as_str() {
                        "textless" => "<",
                        "textgreater" => ">",
                        "textbackslash" => "\\",
                        "textasciitilde" => "~",
                        "textasciicircum" => "^",
                        "textendash" => "\u{2013}",
                        "textemdash" => "\u{2014}",
                        _ => "",
                    });
                }
                _ => {}
            },
            '{' | '}' => {}
            '~' => out.push('\u{A0}'),
            c => out.push(c),
        }
    }
    out
}

/// 一串兄弟节点：各节点自己排，中间按需补空格（二元运算符两侧、函数名之后）。
/// 矩阵、二项式系数两边的定界符不带：它们自己带括号。
fn sequence(nodes: Vec<Node>) -> String {
    let parts: Vec<(Node, String)> = nodes
        .into_iter()
        .filter(|node| !is_matrix_fence(node))
        .map(|node| (node, render(&node)))
        .collect();
    let mut out = String::new();
    let mut after_operator = false;
    for (ix, (node, part)) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let prev = parts[..ix].iter().rev().find(|(_, text)| !text.is_empty());
        let binary = is_spaced_operator(part, prev);
        // 逗号、分号后面空一格：`1, −1, 2, −2`；紧跟右括号或另一个标点时不空
        let after_punct = prev.is_some_and(|(node, text)| is_punctuation(node, text))
            && !part.starts_with([')', ']', '}', '⟩', ',', ';', ':']);
        if !out.is_empty()
            && (binary
                || after_operator
                || after_punct
                || starts_operand(node, part, prev)
                || is_big_operator(prev))
        {
            out.push(' ');
        }
        out.push_str(part);
        after_operator = binary;
    }
    out
}

/// 逗号、分号、冒号这类标点：后面留一个空格。
fn is_punctuation(node: &Node, text: &str) -> bool {
    node.has_tag_name("mo") && matches!(text, "," | ";" | ":")
}

fn is_matrix_fence(node: &Node) -> bool {
    if !node.has_tag_name("mo") {
        return false;
    }
    // 矩阵、二项式系数自带括号，外面这对定界符不带
    let self_delimited = |sibling: Option<Node>| {
        sibling.is_some_and(|sibling| {
            sibling.has_tag_name("mtable")
                || (sibling.has_tag_name("mfrac")
                    && sibling.attribute("linethickness") == Some("0"))
        })
    };
    self_delimited(node.next_sibling()) || self_delimited(node.prev_sibling())
}

/// 加减、关系符号在两个操作数之间时两侧各留一个空格；开头、或紧跟在别的运算符与左括号后面的
/// 是一元负号，不留。
fn is_spaced_operator(part: &str, prev: Option<&(Node, String)>) -> bool {
    let Some(symbol) = part.chars().next().filter(|_| part.chars().count() == 1) else {
        return false;
    };
    let spaced = matches!(
        symbol,
        '+' | '−'
            | '-'
            | '±'
            | '∓'
            | '='
            | '≠'
            | '<'
            | '>'
            | '≤'
            | '≥'
            | '≈'
            | '≡'
            | '≪'
            | '≫'
            | '∈'
            | '∉'
            | '⊂'
            | '⊆'
            | '∪'
            | '∩'
            | '→'
            | '←'
            | '↔'
            | '↦'
            | '⇒'
            | '⇔'
            | '∝'
            | '∼'
            | '≃'
            | '≅'
            | '·'
            | '×'
            | '∘'
            | '⊕'
            | '⊗'
    );
    if !spaced {
        return false;
    }
    match prev {
        None => false,
        Some((prev, text)) => !ends_with_operator_or_open_fence(*prev, text),
    }
}

fn ends_with_operator_or_open_fence<'a, 'input>(node: Node<'a, 'input>, text: &str) -> bool {
    if node.has_tag_name("mo") {
        // 右括号后面是二元；省略号算一个操作数，`⋯ = 1/2` 的等号两侧照常留空
        !text.ends_with([')', ']', '}', '⟩']) && !is_ellipsis(text)
    } else {
        // 一对括号包起来的一串以右括号结尾，算操作数
        node.has_tag_name("mrow") && text.ends_with(['(', '[', '{', '⟨'])
    }
}

/// 省略号：`\ldots`、`\cdots`、`\vdots`、`\ddots` 转出来的记号。
fn is_ellipsis(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| "…⋯⋮⋱".contains(c))
}

/// 带上下标、上下限的记号：`lim_(x → 0)`、`∑_(i = 1)^n`。它们的主体是第一个子节点。
fn base<'a, 'input>(node: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    node.first_element_child().filter(|_| {
        matches!(
            node.tag_name().name(),
            "msub" | "msup" | "msubsup" | "munder" | "mover" | "munderover"
        )
    })
}

/// 大型运算符（求和、积分）后面空一格：`∑_(i = 1)^n i`。
fn is_big_operator(prev: Option<&(Node, String)>) -> bool {
    let Some((prev, _)) = prev else { return false };
    let head = base(*prev).unwrap_or(*prev);
    head.has_tag_name("mo")
        && head.text().is_some_and(|text| {
            text.trim().chars().count() == 1 && "∑∏∫⋃⋂∮⨁⨂⋀⋁".contains(text.trim())
        })
}

/// 多字母的标识符是函数名（sin、lim、log）：后面紧跟操作数时空一格，`sin x`、`lim_(…) x`。
fn starts_operand(node: &Node, part: &str, prev: Option<&(Node, String)>) -> bool {
    let Some((prev, _)) = prev else { return false };
    let head = base(*prev).unwrap_or(*prev);
    head.has_tag_name("mi")
        && head.text().is_some_and(|text| {
            text.trim().chars().count() > 1 && text.trim().chars().all(|c| c.is_alphabetic())
        })
        && (node.has_tag_name("mo")
            || part.starts_with('(')
            || part.starts_with(|c: char| c.is_alphabetic()))
}

fn children<'a, 'input>(node: &Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children().collect()
}

fn render(node: &Node) -> String {
    match node.tag_name().name() {
        "mi" | "mn" | "mo" | "mtext" | "ms" => {
            let text = node.text().unwrap_or_default().trim();
            // 减号用数学里的减号，读起来不像连字符
            if text == "-" {
                "−".into()
            } else {
                text.to_string()
            }
        }
        "mspace" => {
            // `\quad` 这类宽空格留一个空格；`\,` 薄空格不留
            let wide = node
                .attribute("width")
                .and_then(|width| width.strip_suffix("em"))
                .and_then(|width| width.parse::<f32>().ok())
                .is_some_and(|em| em >= 0.3);
            if wide { " ".into() } else { String::new() }
        }
        "mfrac" => match children(node).as_slice() {
            // 不带横线的分式是二项式系数
            [num, den] if node.attribute("linethickness") == Some("0") => {
                format!("({}¦{})", render(num), render(den))
            }
            [num, den] => format!("{}/{}", operand(num), operand(den)),
            _ => String::new(),
        },
        "msqrt" => node.first_element_child().map_or_else(String::new, |body| {
            let text = render(&body);
            if is_atomic_node(&body) || text.is_empty() {
                format!("√{text}")
            } else {
                format!("√({text})")
            }
        }),
        "mroot" => match children(node).as_slice() {
            [body, index] => format!("√({}&{})", render(index), operand(body)),
            _ => String::new(),
        },
        "msup" | "msub" | "msubsup" | "munder" | "mover" | "munderover" => script(node),
        "mtable" => {
            // 最后一行后面的 `\\` 不算一行
            let rows: Vec<String> = children(node)
                .into_iter()
                .filter(|row| row.has_tag_name("mtr"))
                .map(|row| {
                    children(&row)
                        .into_iter()
                        .filter(|cell| cell.has_tag_name("mtd"))
                        .map(|cell| render(&cell))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .filter(|row| !row.trim().is_empty())
                .collect();
            format!("({})", rows.join("; "))
        }
        _ => sequence(children(node)),
    }
}

/// 上下标、上下限、重音。
fn script(node: &Node) -> String {
    match (node.tag_name().name(), children(node).as_slice()) {
        // 撇号是上标形态的导数记号：直接跟在后面，`f′(x)`
        ("msup", [base, sup]) if is_prime(sup) => format!("{}{}", render(base), render(sup)),
        ("msup", [base, sup]) => format!("{}^{}", operand(base), operand(sup)),
        ("msub", [base, sub]) => format!("{}_{}", operand(base), operand(sub)),
        ("msubsup", [base, sub, sup]) => {
            format!("{}_{}^{}", operand(base), operand(sub), operand(sup))
        }
        ("munder", [base, under]) => match brace_label(under, "⏟") {
            Some(label) => format!("underbrace({}, {})", render(base), label),
            None => format!("{}_({})", operand(base), render(under)),
        },
        ("munderover", [base, under, over]) => {
            format!("{}_({})^({})", operand(base), render(under), render(over))
        }
        ("mover", [base, over]) => match brace_label(over, "⏞") {
            Some(label) => format!("overbrace({}, {})", render(base), label),
            None => {
                let accent = over.attribute("accent") == Some("true");
                let mark = over.text().unwrap_or_default().trim();
                match (accent, combining(mark)) {
                    (true, Some(mark)) => combine(&render(base), mark),
                    _ => format!("{}^({})", operand(base), render(over)),
                }
            }
        },
        _ => sequence(children(node)),
    }
}

fn is_prime(node: &Node) -> bool {
    node.has_tag_name("mo")
        && node.text().is_some_and(|text| {
            !text.trim().is_empty() && text.trim().chars().all(|c| "′″‴⁗".contains(c))
        })
}

/// `\underbrace{a+b}_{c}`、`\overbrace{a+b}^{c}`：下面（上面）那个上下限的主体是大括号记号时，
/// 返回大括号上的标注。
fn brace_label<'a, 'input>(node: &Node<'a, 'input>, brace: &str) -> Option<String> {
    let tag = node.tag_name().name();
    if !matches!(tag, "munder" | "mover") {
        return None;
    }
    let mut parts = children(node);
    match (
        parts.len(),
        parts.first().and_then(|first| first.text()).map(str::trim),
    ) {
        (2, Some(text)) if text == brace => parts.pop().map(|label| render(&label)),
        _ => None,
    }
}

/// 重音记号对应的组合字符（组合字符跟在被修饰的字母后面）。
fn combining(mark: &str) -> Option<char> {
    Some(match mark {
        "^" | "ˆ" => '\u{0302}',
        "→" | "⃗" => '\u{20D7}',
        "~" | "˜" | "̃" => '\u{0303}',
        "_" | "¯" | "‾" | "̅" => '\u{0305}',
        "˙" | "̇" | "." => '\u{0307}',
        "˘" => '\u{0306}',
        "ˇ" => '\u{030C}',
        "⃛" => '\u{20DB}',
        _ => return None,
    })
}

/// 给底下的字母逐个加重音：`x` → `x̂`。
fn combine(text: &str, mark: char) -> String {
    let mut out = String::new();
    for c in text.chars() {
        out.push(c);
        out.push(mark);
    }
    out
}

/// 一个操作数的线性写法：由多个记号组成时加括号，`2a` → `(2a)`。
fn operand(node: &Node) -> String {
    let text = render(node);
    if text.is_empty() || is_atomic_node(node) {
        text
    } else {
        format!("({text})")
    }
}

/// 这个节点算不算"单个记号"：单个字母、数字、括号，或恰好是一对括号包起来的一串。
fn is_atomic_node(node: &Node) -> bool {
    let tag = node.tag_name().name();
    if matches!(tag, "mi" | "mn" | "mo" | "mtext" | "ms") {
        return true;
    }
    if !matches!(tag, "mrow" | "mstyle" | "mpadded" | "mphantom") {
        return false;
    }
    let children = children(node);
    match children.as_slice() {
        [] => true,
        [only] => is_atomic_node(only),
        [first, .., last] => is_fence(first, "([{⟨|‖") && is_fence(last, ")]}⟩|‖"),
    }
}

fn is_fence(node: &Node, fences: &str) -> bool {
    node.has_tag_name("mo")
        && node
            .text()
            .and_then(|text| text.trim().chars().next())
            .is_some_and(|c| fences.contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 逐条对照：左边 LaTeX，右边期望的线性文本。
    #[test]
    fn common_formulas_read_like_plain_text() {
        let cases = [
            (
                r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
                "(−b ± √(b^2 − 4ac))/(2a)",
            ),
            ("f(x) = -x + 1", "f(x) = −x + 1"),
            ("x^2 + y_1", "x^2 + y_1"),
            (r"x_i^2", "x_(i^2)"),
            (r"\text{面积} = \pi r^2", "面积 = πr^2"),
            (r"\alpha + \beta = \gamma", "α + β = γ"),
            (r"\sum_{i=1}^{n} i", "∑_(i = 1)^(n) i"),
            (r"\int_0^1 f(x)\,dx", "∫_0^1 f(x)dx"),
            (r"\lim_{x \to 0} \frac{\sin x}{x}", "lim_(x → 0) (sin x)/x"),
            (r"\binom{n}{k}", "(n¦k)"),
            (r"\vec{v} \cdot \vec{w}", "v⃗ · w⃗"),
            (r"\left( \frac{a}{b} \right)", "(a/b)"),
            (r"\|x\|_2", "∥x∥_2"),
            (r"\mathbb{R}^n", "R^n"),
            ("a \\quad b", "a b"),
            (r"e^{i\pi}+1=0", "e^(iπ) + 1 = 0"),
            (r"\sqrt{x}", "√x"),
            (r"\sqrt[3]{x^2+1}", "√(3&(x^2 + 1))"),
            (
                r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
                "(a b; c d)",
            ),
            (r"\hat{x}", "x̂"),
            (r"\overline{ab}", "a̅b̅"),
            (r"\dfrac{a}{b}", "a/b"),
            (r"a < b \le c", "a < b ≤ c"),
            (r"\underbrace{a+b}_{c}", "underbrace(a + b, c)"),
            (r"\overbrace{a+b}^{c}", "overbrace(a + b, c)"),
            ("f'(x)", "f′(x)"),
            (r"\frac{\partial u}{\partial x}", "(∂u)/(∂x)"),
            (r"a \oplus b \otimes c", "a ⊕ b ⊗ c"),
            (r"\langle x \rangle", "⟨x⟩"),
            (r"\hbar \omega", "ℏω"),
            // 省略号、逗号当操作数：后面的运算符与标点两侧照常留空
            (r"1-2+3-4+\cdots=\frac14", "1 − 2 + 3 − 4 + ⋯ = 1/4"),
            (r"1,-1,2,-2,3,-3,\dots", "1, −1, 2, −2, 3, −3, …"),
            (r"\zeta(2)=\frac{\pi^2}{6},\quad \zeta(4)=\frac{\pi^4}{90}", "ζ(2) = (π^2)/6,  ζ(4) = (π^4)/90"),
            // 表格线折成一行文字后没有对应物：连同环境一起照常转换
            (r"\begin{aligned} a &= b \\ \hline c &= d \end{aligned}", "(a = b; c = d)"),
        ];
        for (latex, want) in cases {
            assert_eq!(linear(latex), want, "latex: {latex}");
        }
    }

    /// 不认识的命令、转不了的语法：原样返回 LaTeX。
    #[test]
    fn unsupported_forms_are_rewritten() {
        for latex in [
            r"\begin{cases} a & p \\ b & q \end{cases}",
            r"\begin{aligned} a &= b \\ c &= d \end{aligned}",
            // 多行写法（`$$…$$` 里的真实换行）与表格线
            "\n\\begin{aligned}\nT &= 1-2+3 \\\\\n\\hline 2T &= 4 \\\\\n\\end{aligned}\n",
            r"f(x)=\begin{cases} 1 & x>0 \\ 0 & \text{否则} \end{cases}",
            r"\xrightarrow[a]{b}", r"a \Big( b \bigr)", r"\boxed{x}", r"\color{red}{x}", r"x \tag{1}", r"\varnothing",
            r"\deg x", r"1, \dots, n", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", r"\sum_{\substack{i<j \\ k}} a",
            r"\left( \frac{a}{b} \right.", r"a \pmod{n}", r"\text{当 \(x>0\)时}", r"\begin{vmatrix} a \end{vmatrix}",
        ] {
            assert!(mathml(latex, false).is_some(), "{latex} => {:?}", prepare(latex));
        }
        assert!(mathml(r"\begin{nosuchenv} a \end{nosuchenv}", false).is_none());
        assert!(mathml(r"\left( \frac{a}{b", false).is_none());
    }

    #[test]
    fn unknown_input_falls_back_to_the_source() {
        assert_eq!(linear(r"\unknowncmd{x}"), r"\unknowncmd{x}");
        assert_eq!(
            linear(r"\begin{nosuchenv} x \end{nosuchenv}"),
            r"\begin{nosuchenv} x \end{nosuchenv}"
        );
        assert_eq!(linear("  x^2  "), "x^2");
    }
}

