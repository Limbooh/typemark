//! LaTeX → 可复制的线性文本：选中公式复制、目录标题、纯文本导出用的都是它。
//! 做法是先让 latex2mathml 转成 MathML，再把这棵树写成 Unicode 的线性写法，例如
//! `(−b ± √(b^2 − 4ac))/(2a)`、`∑_(i = 1)^(n) i`、`lim_(x → 0) (sin x)/x`。
//! 转换失败、或遇到 latex2mathml 不认识的命令时，原样返回 LaTeX 源码。

use roxmltree::Node;

/// latex2mathml 不认的命令先换成它认的等价写法。
fn prepare(latex: &str) -> String {
    const ALIASES: &[(&str, &str)] = &[
        (r"\dfrac", r"\frac"),
        (r"\tfrac", r"\frac"),
        (r"\le", r"\leq"),
        (r"\ge", r"\geq"),
        (r"\ne", r"\neq"),
        (r"\to", r"\rightarrow"),
    ];
    ALIASES.iter().fold(latex.to_string(), |text, (from, to)| {
        replace_command(&text, from, to)
    })
}

/// 替换一条命令；命令名后面不能再接字母（`\le` 不能吃掉 `\left` 的开头）。
fn replace_command(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (at, _) in text.match_indices(from) {
        if at < cursor
            || text[at + from.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            continue;
        }
        out.push_str(&text[cursor..at]);
        out.push_str(to);
        cursor = at + from.len();
    }
    out.push_str(&text[cursor..]);
    out
}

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

/// LaTeX 公式（不带 `$`）→ 线性文本。
pub fn linear(latex: &str) -> String {
    let prepared = prepare(latex.trim());
    let Ok(xml) = latex2mathml::latex_to_mathml(&prepared, latex2mathml::DisplayStyle::Inline)
    else {
        return latex.trim().to_string();
    };
    let sanitized = sanitize(&xml);
    let Ok(doc) = roxmltree::Document::parse(&sanitized) else {
        return latex.trim().to_string();
    };
    let out = sequence(doc.root_element().children().collect());
    if out.is_empty() || out.contains("[PARSE ERROR") {
        return latex.trim().to_string();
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
        if !out.is_empty()
            && (binary
                || after_operator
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
        // 右括号后面是二元
        !text.ends_with([')', ']', '}', '⟩'])
    } else {
        // 一对括号包起来的一串以右括号结尾，算操作数
        node.has_tag_name("mrow") && text.ends_with(['(', '[', '{', '⟨'])
    }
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
        ];
        for (latex, want) in cases {
            assert_eq!(linear(latex), want, "latex: {latex}");
        }
    }

    /// 不认识的命令、转不了的语法：原样返回 LaTeX。
    #[test]
    fn unknown_input_falls_back_to_the_source() {
        assert_eq!(linear(r"\unknowncmd{x}"), r"\unknowncmd{x}");
        assert_eq!(
            linear(r"\begin{cases} x \end{cases}"),
            r"\begin{cases} x \end{cases}"
        );
        assert_eq!(linear("  x^2  "), "x^2");
    }
}
