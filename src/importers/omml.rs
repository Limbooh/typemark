//! Word 的原生公式（OMML）→ LaTeX，导入 Word 文档时用。常用的结构都认得（分式、根式、上下标、
//! 大型运算符、定界符、矩阵、重音、极限）；认不出的元素把里面的文字原样带出来，不丢内容。

use std::fmt::Write as _;

use roxmltree::Node;

/// OMML 的命名空间。
pub(crate) const NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";

/// 一条公式（`m:oMath`）的 LaTeX。
pub(crate) fn latex(math: Node<'_, '_>) -> String {
    inside(math)
}

/// 这个节点里的内容。
fn inside(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    content(node, &mut out);
    out.trim().to_string()
}

fn elements<'a>(node: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> + 'a {
    node.children().filter(|child| child.is_element() && child.tag_name().namespace() == Some(NS))
}

fn content(node: Node<'_, '_>, out: &mut String) {
    for child in elements(node) {
        element(child, out);
    }
}

/// 名为 `name` 的那个子节点里的内容；没有就是空串。
fn part(node: Node<'_, '_>, name: &str) -> String {
    elements(node).find(|child| child.has_tag_name((NS, name))).map(inside).unwrap_or_default()
}

/// `m:xPr` 里一个属性的 `m:val`。
fn property(node: Node<'_, '_>, group: &str, name: &str) -> Option<String> {
    let properties = elements(node).find(|child| child.has_tag_name((NS, group)))?;
    let item = elements(properties).find(|child| child.has_tag_name((NS, name)))?;
    Some(item.attribute((NS, "val")).unwrap_or("").trim().to_string())
}

/// `m:xPr` 里一个开关是不是打开着。
fn flag(node: Node<'_, '_>, group: &str, name: &str) -> bool {
    !matches!(property(node, group, name).as_deref(), None | Some("0" | "off" | "false"))
}

fn element(node: Node<'_, '_>, out: &mut String) {
    match node.tag_name().name() {
        "r" => run(node, out),
        "f" => match property(node, "fPr", "type").as_deref() {
            Some("lin") => {
                let _ = write!(out, "{{{}}}/{{{}}}", part(node, "num"), part(node, "den"));
            }
            Some("skw") => {
                let _ = write!(out, "{{}}^{{{}}}/_{{{}}}", part(node, "num"), part(node, "den"));
            }
            _ => {
                let _ = write!(out, "\\frac{{{}}}{{{}}}", part(node, "num"), part(node, "den"));
            }
        },
        "sSup" => out.push_str(&script(&part(node, "e"), "", &part(node, "sup"))),
        "sSub" => out.push_str(&script(&part(node, "e"), &part(node, "sub"), "")),
        "sSubSup" => out.push_str(&script(&part(node, "e"), &part(node, "sub"), &part(node, "sup"))),
        "sPre" => {
            // 左侧的上下标：`{}_{a}^{b}x`
            let base = script("", &part(node, "sub"), &part(node, "sup"));
            out.push_str(if base == "" { "" } else { &base });
            out.push_str(&part(node, "e"));
        }
        "rad" => {
            let degree = part(node, "deg");
            if degree.is_empty() || flag(node, "radPr", "degHide") {
                let _ = write!(out, "\\sqrt{{{}}}", part(node, "e"));
            } else {
                let _ = write!(out, "\\sqrt[{degree}]{{{}}}", part(node, "e"));
            }
        }
        "d" => delimiter(node, out),
        "nary" => {
            let operator = property(node, "naryPr", "chr").filter(|value| !value.is_empty()).unwrap_or_else(|| "\u{222B}".to_string());
            let (sub, sup) = (part(node, "sub"), part(node, "sup"));
            let mut limits = String::new();
            if !flag(node, "naryPr", "subHide") && !sub.is_empty() {
                let _ = write!(limits, "_{{{sub}}}");
            }
            if !flag(node, "naryPr", "supHide") && !sup.is_empty() {
                let _ = write!(limits, "^{{{sup}}}");
            }
            let _ = write!(out, "{}{limits}{{{}}}", big_operator(&operator), part(node, "e"));
        }
        "acc" => {
            let mark = property(node, "accPr", "chr").unwrap_or_default();
            let _ = write!(out, "\\{}{{{}}}", accent(&mark), part(node, "e"));
        }
        "bar" => {
            let command = if property(node, "barPr", "pos").as_deref() == Some("top") { "overline" } else { "underline" };
            let _ = write!(out, "\\{command}{{{}}}", part(node, "e"));
        }
        "limLow" => out.push_str(&script(&part(node, "e"), &part(node, "lim"), "")),
        "limUpp" => out.push_str(&script(&part(node, "e"), "", &part(node, "lim"))),
        "func" => {
            let _ = write!(out, "{}{}", part(node, "fName"), part(node, "e"));
        }
        "groupChr" => {
            let command = if property(node, "groupChrPr", "pos").as_deref() == Some("top") { "overbrace" } else { "underbrace" };
            let _ = write!(out, "\\{command}{{{}}}", part(node, "e"));
        }
        "eqArr" => {
            let rows: Vec<String> = elements(node).filter(|child| child.has_tag_name((NS, "e"))).map(inside).collect();
            let _ = write!(out, "\\begin{{aligned}}{}\\end{{aligned}}", rows.join(" \\\\ "));
        }
        "m" => {
            let _ = write!(out, "\\begin{{matrix}}{}\\end{{matrix}}", rows(node).join(" \\\\ "));
        }
        // 只是个盒子：取里面的内容
        "box" | "borderBox" | "phant" | "oMath" | "oMathPara" => content(node, out),
        // 各结构的组成部分：正常轮不到它们自己出场，走到了就取内容
        "e" | "num" | "den" | "sub" | "sup" | "deg" | "lim" | "fName" | "mr" => content(node, out),
        name if name.ends_with("Pr") => {}
        "t" => out.push_str(node.text().unwrap_or("").trim()),
        _ => content(node, out),
    }
}

/// `x_{a}^{b}`：空的下标、上标不写；两个都空就是 `x` 自己。
fn script(base: &str, sub: &str, sup: &str) -> String {
    let mut out = String::new();
    if !sub.is_empty() {
        let _ = write!(out, "_{{{sub}}}");
    }
    if !sup.is_empty() {
        let _ = write!(out, "^{{{sup}}}");
    }
    if out.is_empty() {
        return base.to_string();
    }
    // 单个字符的底不用套花括号：`x^{2}`、`\pi r^{2}`
    let base = if base.chars().count() == 1 { base.to_string() } else { format!("{{{base}}}") };
    format!("{base}{out}")
}

/// 定界符：`\left( … \right]`。圆括号里只有一个无横线分式的是二项式系数；
/// 括号里整个是一个矩阵的，写成带括号的矩阵环境（`pmatrix`、`cases` 这些）。
fn delimiter(node: Node<'_, '_>, out: &mut String) {
    let arguments: Vec<String> = elements(node).filter(|child| child.has_tag_name((NS, "e"))).map(inside).collect();
    let begin = property(node, "dPr", "begChr").unwrap_or_else(|| "(".to_string());
    let end = property(node, "dPr", "endChr").unwrap_or_else(|| ")".to_string());
    let only = elements(node).find(|child| child.has_tag_name((NS, "e"))).and_then(|argument| elements(argument).next());
    if let [single] = arguments.as_slice() {
        let fraction = only.filter(|inner| inner.has_tag_name((NS, "f")) && property(*inner, "fPr", "type").as_deref() == Some("noBar"));
        if let (Some(fraction), "(", ")") = (fraction, begin.as_str(), end.as_str()) {
            let _ = write!(out, "\\binom{{{}}}{{{}}}", part(fraction, "num"), part(fraction, "den"));
            return;
        }
        let _ = single;
        if let Some(matrix) = only.filter(|inner| inner.has_tag_name((NS, "m"))) {
            let environment = match (begin.trim(), end.trim()) {
                ("(", ")") => "pmatrix",
                ("[", "]") => "bmatrix",
                ("{", "}") => "Bmatrix",
                ("|", "|") => "vmatrix",
                ("\u{2016}", "\u{2016}") => "Vmatrix",
                ("{", "") => "cases",
                _ => "",
            };
            if !environment.is_empty() {
                let _ = write!(out, "\\begin{{{environment}}}{}\\end{{{environment}}}", rows(matrix).join(" \\\\ "));
                return;
            }
        }
    }
    let separator = property(node, "dPr", "sepChr").filter(|value| !value.is_empty()).unwrap_or_else(|| "|".to_string());
    let _ = write!(out, "\\left{}{}\\right{}", fence(&begin), arguments.join(&fence(&separator)), fence(&end));
}

/// 矩阵的每一行（单元格用 ` & ` 隔开）。
fn rows(matrix: Node<'_, '_>) -> Vec<String> {
    elements(matrix)
        .filter(|row| row.has_tag_name((NS, "mr")))
        .map(|row| elements(row).filter(|cell| cell.has_tag_name((NS, "e"))).map(inside).collect::<Vec<_>>().join(" & "))
        .collect()
}

/// 定界符字符在 `\left`、`\right` 后面的写法；空串是没有定界符。
fn fence(delimiter: &str) -> String {
    match delimiter.trim() {
        "" => ".".to_string(),
        "{" => "\\{".to_string(),
        "}" => "\\}".to_string(),
        "\u{27E8}" | "\u{3008}" => "\\langle".to_string(),
        "\u{27E9}" | "\u{3009}" => "\\rangle".to_string(),
        "\u{2016}" => "\\|".to_string(),
        "\u{2308}" => "\\lceil".to_string(),
        "\u{2309}" => "\\rceil".to_string(),
        "\u{230A}" => "\\lfloor".to_string(),
        "\u{230B}" => "\\rfloor".to_string(),
        "\u{2191}" => "\\uparrow".to_string(),
        "\u{2193}" => "\\downarrow".to_string(),
        "\u{27EE}" => "(".to_string(),
        "\u{27EF}" => ")".to_string(),
        other => other.to_string(),
    }
}

fn run(node: Node<'_, '_>, out: &mut String) {
    // 多行公式里的对齐点
    if flag(node, "rPr", "aln") || flag(node, "rPr", "alnScr") {
        out.push('&');
    }
    let raw: String = elements(node).filter(|child| child.has_tag_name((NS, "t"))).filter_map(|child| child.text()).collect();
    let text = raw.trim();
    // 串的前后是空白：留一个空格把前后的记号隔开（`x x` 不能粘成 `xx`）
    let (lead, trail) = (raw.starts_with(char::is_whitespace) && !out.ends_with(' '), raw.ends_with(char::is_whitespace));
    if text.is_empty() {
        if lead {
            out.push(' ');
        }
        return;
    }
    if flag(node, "rPr", "nor") {
        // 导出方把数字、运算符、函数名也标成正体：这些仍是公式的一部分（符号换成命令），
        // 带空格的、中文的才是文字
        let math = text.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '\\' | '{' | '}' | '%' | '#' | '&' | '$' | '^' | '_' | '~') || symbol(c).is_some());
        if lead {
            out.push(' ');
        }
        if math {
            out.push_str(&math_text(text, true, true));
        } else {
            let _ = write!(out, "\\text{{{}}}", plain(text));
        }
        if trail {
            out.push(' ');
        }
        return;
    }
    let style = property(node, "rPr", "sty").unwrap_or_default();
    let script = property(node, "rPr", "scr").unwrap_or_default();
    let all_letters = text.chars().all(|c| c.is_alphanumeric());
    let font = match (script.as_str(), all_letters) {
        ("double-struck", true) => Some("mathbb"),
        ("script", true) => Some("mathcal"),
        ("fraktur", true) => Some("mathfrak"),
        ("sans-serif", true) => Some("mathsf"),
        ("monospace", true) => Some("mathtt"),
        _ => None,
    };
    // Word 存下来的字母本身带着字体（𝑥 是斜体变量、𝐱 是粗体）：先换回普通字母，字体另记
    let (alphabet, text) = alphabet(text);
    let word_font = alphabet.filter(|kind| !kind.is_empty()).filter(|_| font.is_none());
    let plain_letters = word_font.is_none();
    let mut body = math_text(&text, matches!(style.as_str(), "p" | "i") && font.is_none() && alphabet != Some(""), plain_letters);
    if let Some(kind) = word_font {
        body = match kind {
            "bfsf" => format!("\\mathbf{{\\mathsf{{{body}}}}}"),
            "bisf" => format!("\\boldsymbol{{\\mathsf{{{body}}}}}"),
            _ => format!("\\{kind}{{{body}}}"),
        };
    }
    if let Some(font) = font {
        body = format!("\\{font}{{{body}}}");
    }
    match style.as_str() {
        "b" => body = format!("\\mathbf{{{body}}}"),
        "bi" => body = format!("\\boldsymbol{{{body}}}"),
        _ => {}
    }
    if lead {
        out.push(' ');
    }
    out.push_str(&body);
    if trail {
        out.push(' ');
    }
}

/// 一段文字放进公式：函数名换成命令，认识的符号换成命令，其余原样。
/// `names`：是不是普通的字母（可以当函数名、正体的多字母名称）；带字体的字母只换符号。
fn math_text(text: &str, upright: bool, names: bool) -> String {
    if names && FUNCTIONS.contains(&text) {
        return format!("\\{text} ");
    }
    if names && upright && text.chars().count() > 1 && text.chars().all(|c| c.is_ascii_alphabetic()) {
        return format!("\\mathrm{{{text}}}");
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match symbol(c) {
            Some(command) => {
                let _ = write!(out, "\\{command} ");
            }
            None => out.push(c),
        }
    }
    out
}

/// `\text{}` 里的文字：LaTeX 里有含义的字符加转义。
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '%' | '#' | '&' | '_' | '$' => {
                out.push('\\');
                out.push(c);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            c => out.push(c),
        }
    }
    out
}

/// Word 把公式里的字母存成专用的字符：斜体变量是 `𝑥`，粗体是 `𝐱`。换回普通字母，
/// 属于哪一类字体一并返回（命令名；空串表示普通的斜体变量；None 表示原来就是普通字符）。
fn alphabet(text: &str) -> (Option<&'static str>, String) {
    let (mut kind, mut out) = (None, String::with_capacity(text.len()));
    for c in text.chars() {
        match math_letter(c) {
            Some((of, letter)) => {
                kind = kind.or(Some(of));
                out.push(letter);
            }
            None => out.push(c),
        }
    }
    (kind, out)
}

/// `mathbf`、`boldsymbol` 这几种字体用的命令名；无衬线的粗体、粗斜体是两个命令套起来，记成 `bfsf`、`bisf`。
fn math_letter(c: char) -> Option<(&'static str, char)> {
    let code = u32::from(c);
    // 整整齐齐 52 个一栏（A–Z、a–z）的几栏
    const BLOCKS: &[(u32, &str)] = &[
        (0x1D400, "mathbf"),
        (0x1D468, "boldsymbol"),
        (0x1D56C, "mathfrak"),
        (0x1D5A0, "mathsf"),
        (0x1D5D4, "bfsf"),
        (0x1D608, "mathsf"),
        (0x1D63C, "bisf"),
        (0x1D670, "mathtt"),
    ];
    if let Some(&(start, kind)) = BLOCKS.iter().find(|&&(start, _)| (start..start + 52).contains(&code)) {
        let offset = (code - start) as u8;
        return Some((kind, char::from((if offset < 26 { b'A' } else { b'a' }) + offset % 26)));
    }
    // 双线体的大写里 C H N P Q R Z 在别的区
    const DOUBLE_STRUCK_CAPITALS: &[u8; 19] = b"ABDEFGHIKLMOSTUVWXY";
    let from = |code: u32| char::from(DOUBLE_STRUCK_CAPITALS[usize::try_from(code - 0x1D538).unwrap_or_default()]);
    let letter = match code {
        0x1D434..=0x1D44D => b'A' + (code - 0x1D434) as u8,
        0x1D44E..=0x1D454 => b'a' + (code - 0x1D44E) as u8,
        0x1D456..=0x1D467 => b'i' + (code - 0x1D456) as u8,
        0x210E => b'h',
        0x1D538..=0x1D550 => return Some(("mathbb", from(code))),
        0x1D552..=0x1D567 => return Some(("mathbb", char::from(b'a' + (code - 0x1D552) as u8))),
        0x2102 => return Some(("mathbb", 'C')),
        0x210D => return Some(("mathbb", 'H')),
        0x2115 => return Some(("mathbb", 'N')),
        0x2119 => return Some(("mathbb", 'P')),
        0x211A => return Some(("mathbb", 'Q')),
        0x211D => return Some(("mathbb", 'R')),
        0x2124 => return Some(("mathbb", 'Z')),
        _ => return None,
    };
    Some(("", char::from(letter)))
}

/// Word 里是正体的多字母名称。
const FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "sinh", "cosh", "tanh", "coth", "arcsin", "arccos", "arctan", "arccot", "log", "ln",
    "lg", "exp", "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "dim", "ker", "hom", "deg", "gcd", "lcm", "Pr",
    "arg", "argmin", "argmax", "sgn",
];

/// 大型运算符的字符 → 命令。
fn big_operator(operator: &str) -> String {
    let command = match operator.trim() {
        "\u{2211}" => "sum",
        "\u{220F}" => "prod",
        "\u{2210}" => "coprod",
        "\u{222B}" => "int",
        "\u{222C}" => "iint",
        "\u{222D}" => "iiint",
        "\u{222E}" => "oint",
        "\u{222F}" => "oiint",
        "\u{2230}" => "oiiint",
        "\u{22C3}" => "bigcup",
        "\u{22C2}" => "bigcap",
        "\u{2A00}" => "bigodot",
        "\u{2A01}" => "bigoplus",
        "\u{2A02}" => "bigotimes",
        "\u{2A04}" => "biguplus",
        "\u{22C0}" => "bigwedge",
        "\u{22C1}" => "bigvee",
        "\u{2A06}" => "bigsqcup",
        _ => return operator.to_string(),
    };
    format!("\\{command} ")
}

/// 重音的字符 → 命令。
fn accent(mark: &str) -> &'static str {
    match mark.trim() {
        "\u{302}" | "^" | "\u{2C6}" | "\u{30C}" => "hat",
        "\u{303}" | "~" | "\u{2DC}" => "tilde",
        "\u{304}" | "\u{AF}" => "bar",
        "\u{305}" | "\u{203E}" | "\u{203F}" => "overline",
        "\u{20D7}" | "\u{2192}" | "\u{21C1}" | "\u{20E1}" => "vec",
        "\u{307}" | "\u{2D9}" => "dot",
        "\u{308}" | "\u{A8}" => "ddot",
        "\u{306}" | "\u{2D8}" => "breve",
        "\u{301}" => "acute",
        "\u{300}" => "grave",
        "\u{30A}" | "\u{B0}" => "mathring",
        _ => "hat",
    }
}

/// 认识的符号 → 命令。
fn symbol(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{3B1}' => "alpha",
        '\u{3B2}' => "beta",
        '\u{3B3}' => "gamma",
        '\u{3B4}' => "delta",
        '\u{3B5}' | '\u{25B}' => "epsilon",
        '\u{3B6}' => "zeta",
        '\u{3B7}' => "eta",
        '\u{3B8}' => "theta",
        '\u{3D1}' => "vartheta",
        '\u{3B9}' => "iota",
        '\u{3BA}' => "kappa",
        '\u{3BB}' => "lambda",
        '\u{3BC}' => "mu",
        '\u{3BD}' => "nu",
        '\u{3BE}' => "xi",
        '\u{3C0}' => "pi",
        '\u{3C1}' | '\u{3F1}' => "rho",
        '\u{3C3}' => "sigma",
        '\u{3C2}' => "varsigma",
        '\u{3C4}' => "tau",
        '\u{3C5}' => "upsilon",
        '\u{3C6}' | '\u{3D5}' => "phi",
        '\u{3D6}' => "varphi",
        '\u{3C7}' => "chi",
        '\u{3C8}' => "psi",
        '\u{3C9}' => "omega",
        '\u{393}' => "Gamma",
        '\u{394}' => "Delta",
        '\u{398}' => "Theta",
        '\u{39B}' => "Lambda",
        '\u{39E}' => "Xi",
        '\u{3A0}' => "Pi",
        '\u{3A3}' => "Sigma",
        '\u{3A5}' => "Upsilon",
        '\u{3A6}' => "Phi",
        '\u{3A8}' => "Psi",
        '\u{3A9}' => "Omega",
        '\u{2202}' => "partial",
        '\u{2207}' => "nabla",
        '\u{210F}' => "hbar",
        '\u{2113}' => "ell",
        '\u{2135}' => "aleph",
        '\u{2192}' => "rightarrow",
        '\u{2190}' => "leftarrow",
        '\u{2194}' => "leftrightarrow",
        '\u{21D2}' => "Rightarrow",
        '\u{21D0}' => "Leftarrow",
        '\u{21D4}' => "Leftrightarrow",
        '\u{21A6}' => "mapsto",
        '\u{2264}' => "le",
        '\u{2265}' => "ge",
        '\u{2260}' => "ne",
        '\u{2248}' => "approx",
        '\u{2261}' => "equiv",
        '\u{223C}' => "sim",
        '\u{2245}' => "cong",
        '\u{221D}' => "propto",
        '\u{00B1}' => "pm",
        '\u{2213}' => "mp",
        '\u{00D7}' => "times",
        '\u{22C5}' => "cdot",
        '\u{2218}' => "circ",
        '\u{00F7}' => "div",
        '\u{221E}' => "infty",
        '\u{2208}' => "in",
        '\u{2209}' => "notin",
        '\u{2282}' => "subset",
        '\u{2286}' => "subseteq",
        '\u{2283}' => "supset",
        '\u{2287}' => "supseteq",
        '\u{222A}' => "cup",
        '\u{2229}' => "cap",
        '\u{2216}' => "setminus",
        '\u{2227}' => "wedge",
        '\u{2228}' => "vee",
        '\u{00AC}' => "neg",
        '\u{2295}' => "oplus",
        '\u{2297}' => "otimes",
        '\u{2299}' => "odot",
        '\u{2200}' => "forall",
        '\u{2203}' => "exists",
        '\u{2205}' => "varnothing",
        '\u{2225}' => "parallel",
        '\u{22A5}' => "perp",
        '\u{2220}' => "angle",
        '\u{2026}' => "ldots",
        '\u{22EF}' => "cdots",
        '\u{22EE}' => "vdots",
        '\u{22F1}' => "ddots",
        '\u{27E8}' => "langle",
        '\u{27E9}' => "rangle",
        '\u{2016}' => "Vert",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(source: &str, display: bool) -> String {
        let xml = crate::export::omml(source, display).unwrap_or_else(|| panic!("{source} 转不成 OMML"));
        let text = format!("<doc xmlns:m=\"{NS}\">{xml}</doc>");
        let document = roxmltree::Document::parse(&text).unwrap();
        latex(document.root_element())
    }

    fn read(xml: &str) -> String {
        let text = format!("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:m=\"{NS}\">{xml}</w:document>");
        let document = roxmltree::Document::parse(&text).unwrap();
        latex(document.root_element())
    }

    #[test]
    fn common_structures_survive_the_round_trip() {
        assert_eq!(round_trip(r"\frac{a}{b}", false), r"\frac{a}{b}");
        assert_eq!(round_trip(r"\sqrt[3]{x}", false), r"\sqrt[3]{x}");
        assert_eq!(round_trip(r"x^2", false), "x^{2}");
        assert_eq!(round_trip(r"x_i^2", false), "x_{i^{2}}");
        assert_eq!(round_trip(r"\sum_{i=1}^{n} i + 1", false), r"\sum _{i=1}^{n}{i+1}");
        assert_eq!(round_trip(r"\int_0^1 f(x)", false), r"\int _{0}^{1}{f(x)}");
        assert_eq!(round_trip(r"\lim_{x \to 0} x", false), r"{\lim}_{x\rightarrow 0}x");
        assert_eq!(round_trip(r"\hat{x} \vec{v}", false), r"\hat{x}\vec{v}");
        assert_eq!(round_trip(r"\left( \frac{a}{b} \right]", false), r"\left(\frac{a}{b}\right]");
        assert_eq!(round_trip(r"\binom{n}{k}", false), r"\binom{n}{k}");
        assert_eq!(round_trip(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", false), r"\begin{pmatrix}a & b \\ c & d\end{pmatrix}");
        assert_eq!(round_trip(r"\text{面积} = \pi r^2", false), r"\text{面积}=\pi r^{2}");
        assert_eq!(round_trip(r"\mathbf{v}", false), r"\mathbf{v}");
        // 转回来的 LaTeX 各家后端都还能排
        for source in [r"\frac{a}{b}", r"x_{i^{2}}", r"\sum _{i=1}^{n}{i+1}", r"{\lim}_{x\rightarrow 0}x", r"\begin{pmatrix}a & b \\ c & d\end{pmatrix}", r"\text{面积}=\pi r^{2}"] {
            assert!(crate::math::mathml(source, false).is_some(), "{source}");
        }
    }

    #[test]
    fn letters_word_stored_with_a_font_become_commands() {
        assert_eq!(alphabet("𝑥+𝑦"), (Some(""), "x+y".to_string()));
        assert_eq!(alphabet("𝐱𝐲"), (Some("mathbf"), "xy".to_string()));
        assert_eq!(alphabet("ℝ"), (Some("mathbb"), "R".to_string()));
        assert_eq!(alphabet("a1"), (None, "a1".to_string()));
        // Word 里直接敲的变量和函数名：斜体的 𝑠𝑖𝑛 换回正体的函数名
        assert_eq!(
            read(r"<m:oMath><m:r><m:t>𝑥</m:t></m:r><m:r><m:t>+</m:t></m:r><m:sSup><m:e><m:r><m:t>𝑦</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup><m:r><m:t>𝑠𝑖𝑛</m:t></m:r><m:r><m:t>𝐴</m:t></m:r></m:oMath>"),
            "x+y^{2}\\sin A"
        );
    }

    #[test]
    fn hand_written_omml_is_read() {
        assert_eq!(
            read(r#"<m:oMath>
            <m:sSubSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSubSup>
            <m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="undOvr"/></m:naryPr><m:sub><m:r><m:t>n</m:t></m:r></m:sub><m:sup/><m:e><m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r><m:r><m:t>θ</m:t></m:r></m:e></m:nary>
            <m:r><m:rPr><m:nor/></m:rPr><m:t> for all </m:t></m:r>
            <m:d><m:dPr><m:begChr m:val=""/><m:endChr m:val="}"/></m:dPr><m:e><m:r><m:t>y</m:t></m:r></m:e></m:d>
            <m:acc><m:accPr><m:chr m:val="&#x0303;"/></m:accPr><m:e><m:r><m:t>a</m:t></m:r></m:e></m:acc>
            <m:eqArr><m:e><m:r><m:t>x</m:t></m:r><m:r><m:rPr><m:aln/></m:rPr><m:t>=</m:t></m:r><m:r><m:t>1</m:t></m:r></m:e><m:e><m:r><m:rPr><m:aln/></m:rPr><m:t>=</m:t></m:r><m:r><m:t>2</m:t></m:r></m:e></m:eqArr>
            </m:oMath>"#),
            "x_{i}^{2}\\sum _{n}{\\sin \\theta} \\text{for all} \\left.y\\right\\}\\tilde{a}\\begin{aligned}x&=1 \\\\ &=2\\end{aligned}"
        );
        assert_eq!(plain("100% a_b {c}"), "100\\% a\\_b \\{c\\}");
    }
}
