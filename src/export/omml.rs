//! LaTeX → Word 的原生公式（OMML）：先用 latex2mathml 得到 MathML，再把这棵树改写成 OMML 的 XML。
//! 覆盖常用结构（分式、根式、上下标、大型运算符、极限、可伸缩定界符、矩阵、重音、上下括线）；
//! 认不出的元素把文字内容原样放进公式，不丢内容。latex2mathml 转不了的公式返回 `None`，
//! 由调用方退回 LaTeX 源码。

use std::fmt::Write as _;

use roxmltree::Node;

/// 一条公式（不带 `$`）的 OMML 片段。块级公式包在 `m:oMathPara` 里（单独一行、居中）。
pub(crate) fn omml(latex: &str, display: bool) -> Option<String> {
    let mathml = crate::math::mathml(latex, display)?;
    let doc = roxmltree::Document::parse(&mathml).ok()?;
    let mut out = String::new();
    sequence(elements(doc.root_element()), &mut out);
    Some(if display {
        format!("<m:oMathPara><m:oMath>{out}</m:oMath></m:oMathPara>")
    } else {
        format!("<m:oMath>{out}</m:oMath>")
    })
}

/// 求和号、积分号这些要挂上下限的运算符。
const BIG_OPERATORS: &[char] = &[
    '∑', '∏', '∐', '∫', '∬', '∭', '∮', '∯', '∰', '⋀', '⋁', '⋂', '⋃', '⨀', '⨁', '⨂', '⨄', '⨅', '⨆',
];

/// 下面挂极限的函数名。
const LIMIT_WORDS: &[&str] = &["lim", "liminf", "limsup", "max", "min", "sup", "inf", "argmax", "argmin", "det", "gcd", "pr"];

fn elements<'a, 'input>(node: Node<'a, 'input>) -> Vec<Node<'a, 'input>> {
    node.children().filter(|node| node.is_element()).collect()
}

/// 一个节点的全部文字。
fn text_of<'a, 'input>(node: Node<'a, 'input>) -> String {
    node.descendants().filter(|node| node.is_text()).map(|node| node.text().unwrap_or("")).collect()
}

/// 一个节点里的内容转成 OMML。
fn inner<'a, 'input>(node: Node<'a, 'input>) -> String {
    let mut out = String::new();
    sequence(elements(node), &mut out);
    out
}

/// `children[at]` 这一部分（节点本身）的 OMML；没有就是空串。
fn part<'a, 'input>(children: &[Node<'a, 'input>], at: usize) -> String {
    let mut out = String::new();
    if let Some(node) = children.get(at) {
        sequence(vec![*node], &mut out);
    }
    out
}

/// 一串兄弟节点。可伸缩的定界符配成一对；大型运算符和极限把后面的兄弟节点当成自己的被运算体。
fn sequence<'a, 'input>(nodes: Vec<Node<'a, 'input>>, out: &mut String) {
    let mut rest = nodes.as_slice();
    while let Some((first, tail)) = rest.split_first() {
        rest = tail;
        let children = elements(*first);
        let name = first.tag_name().name();
        // 不带上下限的运算符（`\int f(x)`）：后面的兄弟节点同样当被运算体
        if name == "mo" && !tail.is_empty() && text_of(*first).chars().any(|c| BIG_OPERATORS.contains(&c)) {
            let operator = text_of(*first).chars().find(|c| BIG_OPERATORS.contains(c)).unwrap_or_default();
            nary(operator, "", &children, tail, out);
            return;
        }
        if name == "mo" && first.attribute("form") == Some("prefix") {
            let close = tail
                .iter()
                .position(|node| node.has_tag_name("mo") && node.attribute("form") == Some("postfix"));
            if let Some(close) = close {
                let _ = write!(
                    out,
                    "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr><m:e>",
                    escape(&text_of(*first)),
                    escape(&text_of(tail[close]))
                );
                sequence(tail[..close].to_vec(), out);
                out.push_str("</m:e></m:d>");
                rest = &tail[close + 1..];
                continue;
            }
        }
        if children.len() >= 2 {
            let head = text_of(children[0]);
            let scripts = matches!(name, "munderover" | "munder" | "mover" | "msubsup" | "msub" | "msup");
            if let Some(operator) = head.chars().find(|c| BIG_OPERATORS.contains(c)) {
                if scripts {
                    nary(operator, name, &children, tail, out);
                    return;
                }
            } else if LIMIT_WORDS.contains(&head.trim().to_ascii_lowercase().as_str()) && scripts {
                let (base, under, over) = limits(name, &children);
                let _ = write!(out, "<m:limLow><m:e>{base}</m:e><m:lim>{under}</m:lim></m:limLow>");
                if !over.is_empty() {
                    let _ = write!(out, "<m:limUpp><m:lim>{over}</m:lim></m:limUpp>");
                }
                continue;
            }
            // 上下括线带标注：括线和标注一起挂在内容上，写成 `munder[内容, munder[⏟, 标注]]`
            let script = children[1];
            let script_children = elements(script);
            if matches!(script.tag_name().name(), "mover" | "munder") && script_children.len() >= 2 {
                if let Some(Accent::Brace(mark)) = accent_of(&text_of(script_children[0])) {
                    let top = script.has_tag_name("mover");
                    let tag = if top { "limUpp" } else { "limLow" };
                    let _ = write!(
                        out,
                        "<m:{tag}><m:e>{}</m:e><m:lim>{}</m:lim></m:{tag}>",
                        group_chr(mark, part(&children, 0), top),
                        part(&script_children, 1)
                    );
                    continue;
                }
            }
        }
        convert(*first, &children, out);
    }
}

/// 大型运算符：上下限和后面的被运算体合成一个 `m:nary`。求和号一类的上下限排在正上下方，
/// 积分号一类的排在右上右下。
fn nary<'a, 'input>(operator: char, name: &str, children: &[Node<'a, 'input>], tail: &[Node<'a, 'input>], out: &mut String) {
    let (mut lower, mut upper) = (String::new(), String::new());
    match name {
        "munderover" | "msubsup" if children.len() >= 3 => (lower, upper) = (part(children, 1), part(children, 2)),
        "munder" | "msub" => lower = part(children, 1),
        _ => upper = part(children, 1),
    }
    let inline = matches!(operator, '∫' | '∬' | '∭' | '∮' | '∯' | '∰');
    let _ = write!(
        out,
        "<m:nary><m:naryPr><m:chr m:val=\"{operator}\"/><m:limLoc m:val=\"{}\"/><m:subHide m:val=\"{}\"/>\
         <m:supHide m:val=\"{}\"/></m:naryPr><m:sub>{lower}</m:sub><m:sup>{upper}</m:sup><m:e>",
        if inline { "subSup" } else { "undOvr" },
        u8::from(lower.is_empty()),
        u8::from(upper.is_empty())
    );
    sequence(tail.to_vec(), out);
    out.push_str("</m:e></m:nary>");
}

/// 极限函数的底和上下两部分的内容：底、下面、上面（没有的是空串）。
fn limits<'a, 'input>(name: &str, children: &[Node<'a, 'input>]) -> (String, String, String) {
    match name {
        "munder" | "msub" => (part(children, 0), part(children, 1), String::new()),
        "mover" | "msup" => (part(children, 0), String::new(), part(children, 1)),
        _ => (part(children, 0), part(children, 1), part(children, 2)),
    }
}

/// 上下括线：`m:groupChr`。标注另外以极限的形式挂在它外侧。
fn group_chr(mark: char, base: String, top: bool) -> String {
    format!(
        "<m:groupChr><m:groupChrPr><m:chr m:val=\"{mark}\"/><m:pos m:val=\"{}\"/></m:groupChrPr><m:e>{base}</m:e></m:groupChr>",
        if top { "top" } else { "bot" }
    )
}

fn convert<'a, 'input>(node: Node<'a, 'input>, children: &[Node<'a, 'input>], out: &mut String) {
    let name = node.tag_name().name();
    match name {
        "mrow" => sequence(children.to_vec(), out),
        "mi" | "mn" | "mo" | "mtext" | "ms" => run(node, &text_of(node), out),
        "mfrac" => {
            out.push_str(if node.attribute("linethickness") == Some("0") {
                "<m:f><m:fPr><m:type m:val=\"noBar\"/></m:fPr>"
            } else {
                "<m:f>"
            });
            let _ = write!(out, "<m:num>{}</m:num><m:den>{}</m:den></m:f>", part(children, 0), part(children, 1));
        }
        "msqrt" => {
            let _ = write!(out, "<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e>{}</m:e></m:rad>", inner(node));
        }
        "mroot" => {
            let _ = write!(out, "<m:rad><m:deg>{}</m:deg><m:e>{}</m:e></m:rad>", part(children, 1), part(children, 0));
        }
        "msup" => wrap(out, "sSup", &[("e", part(children, 0)), ("sup", part(children, 1))]),
        "msub" => wrap(out, "sSub", &[("e", part(children, 0)), ("sub", part(children, 1))]),
        "msubsup" => wrap(out, "sSubSup", &[("e", part(children, 0)), ("sub", part(children, 1)), ("sup", part(children, 2))]),
        "mover" | "munder" if children.len() >= 2 => {
            let script = text_of(children[1]);
            match accent_of(&script) {
                Some(Accent::Chr(mark)) if name == "mover" => {
                    let _ = write!(out, "<m:acc><m:accPr><m:chr m:val=\"{mark}\"/></m:accPr><m:e>{}</m:e></m:acc>", part(children, 0));
                }
                Some(Accent::Brace(mark)) => {
                    let _ = write!(out, "{}", group_chr(mark, part(children, 0), name == "mover"));
                }
                _ => {
                    let (base, under, over) = limits(name, children);
                    let tag = if name == "mover" { "limUpp" } else { "limLow" };
                    let _ = write!(out, "<m:{tag}><m:e>{base}</m:e><m:lim>{}</m:lim></m:{tag}>", if name == "mover" { over } else { under });
                }
            }
        }
        "munderover" if children.len() >= 3 => {
            let _ = write!(
                out,
                "<m:limLow><m:e>{}</m:e><m:lim>{}</m:lim></m:limLow><m:limUpp><m:lim>{}</m:lim></m:limUpp>",
                part(children, 0),
                part(children, 1),
                part(children, 2)
            );
        }
        "mtable" => matrix(node, out),
        "mfenced" => {
            let side = |attr: &str, default: &str| escape(node.attribute(attr).filter(|value| !value.is_empty()).unwrap_or(default));
            let _ = write!(out, "<m:d><m:dPr><m:begChr m:val=\"{}\"/><m:endChr m:val=\"{}\"/></m:dPr><m:e>{}</m:e></m:d>", side("open", "("), side("close", ")"), inner(node));
        }
        // 间距留一个空格：行里两段内容不粘在一起，导入时也认得出
        "mspace" => out.push_str("<m:r><m:t xml:space=\"preserve\"> </m:t></m:r>"),
        "annotation" | "annotation-xml" => {}
        "menclose" => {
            let _ = write!(out, "<m:borderBox><m:e>{}</m:e></m:borderBox>", inner(node));
        }
        "mpadded" | "mstyle" | "mphantom" | "semantics" | "merror" | "maction" => sequence(children.to_vec(), out),
        _ => {
            let text = text_of(node);
            if !text.trim().is_empty() {
                run(node, &text, out);
            }
        }
    }
}

fn wrap(out: &mut String, tag: &str, parts: &[(&str, String)]) {
    let _ = write!(out, "<m:{tag}>");
    for (name, content) in parts {
        let _ = write!(out, "<m:{name}>{content}</m:{name}>");
    }
    let _ = write!(out, "</m:{tag}>");
}

/// 矩阵：每行一个 `m:mr`，列数按最宽的行算，短行补空格。
/// 只有一列、行里带对齐记号的，是多行对齐的环境（`aligned` 这些）折出来的，写成 Word 的公式数组。
fn matrix<'a, 'input>(node: Node<'a, 'input>, out: &mut String) {
    let rows: Vec<Vec<Node<'a, 'input>>> = node
        .children()
        .filter(|row| row.has_tag_name("mtr"))
        .map(|row| row.children().filter(|cell| cell.has_tag_name("mtd")).collect())
        .collect();
    if rows.iter().all(|row| row.len() == 1) && rows.iter().any(|row| elements(row[0]).iter().any(|node| alignment(*node))) {
        out.push_str("<m:eqArr>");
        for row in &rows {
            let _ = write!(out, "<m:e>{}</m:e>", equation_row(row[0]));
        }
        out.push_str("</m:eqArr>");
        return;
    }
    let rows: Vec<Vec<String>> = rows.iter().map(|row| row.iter().map(|cell| inner(*cell)).collect()).collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let _ = write!(
        out,
        "<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val=\"{columns}\"/><m:mcJc m:val=\"center\"/></m:mcPr></m:mc></m:mcs></m:mPr>"
    );
    for row in &rows {
        let mut cells: Vec<(&str, String)> = row.iter().map(|cell| ("e", cell.clone())).collect();
        while cells.len() < columns {
            cells.push(("e", String::new()));
        }
        wrap(out, "mr", &cells);
    }
    out.push_str("</m:m>");
}

/// 对齐记号：多行环境里的 `&` 折过来是一个 5/18 em 的空格（别的间距命令都不是这个宽度）。
fn alignment(node: Node<'_, '_>) -> bool {
    node.has_tag_name("mspace") && node.attribute("width").is_some_and(|width| width.starts_with("0.2777"))
}

/// 公式数组的一行：对齐记号的空格去掉，记号后面的第一项标上 `m:aln`（Word 把它前面的右对齐、从它起左对齐）。
/// 每一段单独转，大型运算符只能把自己这一段里的后项当成被运算体。
fn equation_row(cell: Node<'_, '_>) -> String {
    let mut out = String::new();
    let mut marked = false;
    let mut segment = Vec::new();
    for node in elements(cell) {
        if alignment(node) {
            flush_segment(&mut segment, marked, &mut out);
            marked = true;
        } else {
            segment.push(node);
        }
    }
    flush_segment(&mut segment, marked, &mut out);
    out
}

fn flush_segment(segment: &mut Vec<Node<'_, '_>>, marked: bool, out: &mut String) {
    let start = out.len();
    sequence(std::mem::take(segment), out);
    if let Some(at) = out[start..].find("<m:r>").map(|at| start + at + "<m:r>".len()) {
        if out[at..].starts_with("<m:rPr>") {
            if marked {
                out.insert_str(at + "<m:rPr>".len(), "<m:aln/>");
            }
        } else if marked {
            out.insert_str(at, "<m:rPr><m:aln/></m:rPr>");
        }
    }
}

enum Accent {
    Chr(char),
    /// 上下括线的字符。
    Brace(char),
}

/// 重音符号（mo 里的字符）→ 组合字符。Word 的 `m:acc` 要组合字符（U+0300 一段），
/// latex2mathml 给的有的是间隔字符；`\overline` 在它那里写作下划线。
fn accent_of(text: &str) -> Option<Accent> {
    let c = text.trim().chars().next()?;
    Some(match c {
        '^' | '\u{02C6}' | '\u{02C4}' | '\u{0302}' => Accent::Chr('\u{0302}'),
        '~' | '\u{02DC}' | '\u{0303}' => Accent::Chr('\u{0303}'),
        '_' | '\u{00AF}' | '\u{203E}' | '\u{0304}' | '\u{0305}' | '\u{203F}' => Accent::Chr('\u{0305}'),
        '\u{2192}' | '\u{20D7}' | '\u{21C1}' | '\u{20E1}' => Accent::Chr('\u{20D7}'),
        '\u{02D9}' | '\u{0307}' => Accent::Chr('\u{0307}'),
        '\u{00A8}' | '\u{0308}' => Accent::Chr('\u{0308}'),
        '\u{02D8}' | '\u{0306}' => Accent::Chr('\u{0306}'),
        '\u{02C7}' | '\u{030C}' => Accent::Chr('\u{030C}'),
        '\u{00B0}' | '\u{030A}' => Accent::Chr('\u{030A}'),
        '\u{23DE}' | '\u{23B4}' => Accent::Brace('\u{23DE}'),
        '\u{23DF}' | '\u{23B5}' => Accent::Brace('\u{23DF}'),
        '\u{0300}'..='\u{036F}' => Accent::Chr(c),
        _ => return None,
    })
}

/// 一个 `mi` / `mn` / `mo` / `mtext` 节点。运算符、数字、函数名、文字用正体；单个字母保持数学斜体。
fn run<'a, 'input>(node: Node<'a, 'input>, text: &str, out: &mut String) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let name = node.tag_name().name();
    let variant = node.attribute("mathvariant").unwrap_or("");
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let upright = name != "mi" || text.chars().count() > 1 || letters == 0;
    let mut properties = String::new();
    if upright {
        properties.push_str("<m:nor/>");
    } else if variant == "bold" || variant == "bold-italic" {
        properties.push_str("<m:sty m:val=\"b\"/>");
    }
    let _ = write!(
        out,
        "<m:r>{}<m:t>{}</m:t></m:r>",
        if properties.is_empty() { String::new() } else { format!("<m:rPr>{properties}</m:rPr>") },
        escape(&styled(text, variant))
    );
}

/// `mathvariant` 指定的字体样式在 OMML 里没有对应写法：换成 Unicode 的数学字母数字符号
/// （同类的字母连号排；空心粗体的 C H N P Q R Z 几个不连号，单独列）。
fn styled(text: &str, variant: &str) -> String {
    let block = match variant {
        "double-struck" => 0x1D538u32,
        "script" => 0x1D49F,
        "fraktur" => 0x1D504,
        "sans-serif" => 0x1D5A0,
        "monospace" => 0x1D670,
        _ => return text.to_string(),
    };
    let mut out = String::new();
    for c in text.chars() {
        let offset = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => 26 + c as u32 - 'a' as u32,
            _ => {
                out.push(c);
                continue;
            }
        };
        let stray = if block == 0x1D538 {
            match c {
                'C' => Some('\u{2102}'),
                'H' => Some('\u{210D}'),
                'N' => Some('\u{2115}'),
                'P' => Some('\u{2119}'),
                'Q' => Some('\u{211A}'),
                'R' => Some('\u{211D}'),
                'Z' => Some('\u{2124}'),
                _ => None,
            }
        } else {
            None
        };
        out.push(stray.or_else(|| char::from_u32(block + offset)).unwrap_or(c));
    }
    out
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_roots_and_scripts() {
        let xml = omml(r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}", false).unwrap();
        assert!(xml.starts_with("<m:oMath>") && xml.ends_with("</m:oMath>"), "{xml}");
        assert!(xml.contains("<m:f><m:num><m:r><m:rPr><m:nor/></m:rPr><m:t>-</m:t></m:r><m:r><m:t>b</m:t></m:r>"), "{xml}");
        assert!(xml.contains("<m:rad><m:radPr><m:degHide m:val=\"1\"/></m:radPr><m:deg/><m:e><m:sSup><m:e><m:r><m:t>b</m:t></m:r></m:e><m:sup>"), "{xml}");
        assert!(xml.contains("<m:t>±</m:t>") && xml.contains("</m:num><m:den><m:r><m:rPr><m:nor/></m:rPr><m:t>2</m:t></m:r>"), "{xml}");
        assert!(omml(r"\sqrt[3]{x}", false).unwrap().contains("<m:rad><m:deg><m:r><m:rPr><m:nor/></m:rPr><m:t>3</m:t></m:r></m:deg><m:e><m:r><m:t>x</m:t></m:r></m:e></m:rad>"));
        // x_i^2 在 MathML 里是嵌套的上下标，照实转
        assert!(omml("x_i^2", false).unwrap().contains("<m:sSub><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sub><m:sSup>"));
        assert!(omml(r"a^2", false).unwrap().contains("<m:sSup><m:e><m:r><m:t>a</m:t></m:r></m:e><m:sup><m:r><m:rPr><m:nor/></m:rPr><m:t>2</m:t></m:r></m:sup></m:sSup>"));
        assert!(omml(r"\binom{n}{k}", false).unwrap().contains("<m:f><m:fPr><m:type m:val=\"noBar\"/></m:fPr>"));
    }

    #[test]
    fn big_operators_take_the_rest_as_operand() {
        let xml = omml(r"\sum_{i=1}^{n} i + 1", false).unwrap();
        assert!(xml.contains("<m:chr m:val=\"∑\"/><m:limLoc m:val=\"undOvr\"/><m:subHide m:val=\"0\"/><m:supHide m:val=\"0\"/>"), "{xml}");
        assert!(xml.contains("<m:sub><m:r><m:t>i</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>=</m:t></m:r>"), "{xml}");
        assert!(xml.ends_with("<m:e><m:r><m:t>i</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>+</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>1</m:t></m:r></m:e></m:nary></m:oMath>"), "{xml}");
        let xml = omml(r"\int_0^1 f(x)", false).unwrap();
        assert!(xml.contains("<m:chr m:val=\"∫\"/><m:limLoc m:val=\"subSup\"/><m:subHide m:val=\"0\"/><m:supHide m:val=\"0\"/>"), "{xml}");
        let xml = omml(r"\int f(x)\,dx", false).unwrap();
        assert!(xml.contains("<m:limLoc m:val=\"subSup\"/><m:subHide m:val=\"1\"/><m:supHide m:val=\"1\"/>"), "{xml}");
        let xml = omml(r"\lim_{x \to 0} \frac{\sin x}{x}", false).unwrap();
        assert!(xml.contains("<m:limLow><m:e><m:r><m:rPr><m:nor/></m:rPr><m:t>lim</m:t></m:r></m:e><m:lim><m:r><m:t>x</m:t></m:r>"), "{xml}");
        assert!(xml.contains("</m:lim></m:limLow><m:f>"), "{xml}");
        let xml = omml(r"\max_{a} f", false).unwrap();
        assert!(xml.contains("<m:limLow><m:e><m:r><m:rPr><m:nor/></m:rPr><m:t>max</m:t></m:r></m:e><m:lim><m:r><m:t>a</m:t></m:r></m:lim></m:limLow><m:r><m:t>f</m:t></m:r>"), "{xml}");
    }

    #[test]
    fn accents_braces_and_delimiters() {
        assert!(omml(r"\hat{x}", false).unwrap().contains("<m:acc><m:accPr><m:chr m:val=\"\u{302}\"/></m:accPr><m:e><m:r><m:t>x</m:t></m:r></m:e></m:acc>"));
        assert!(omml(r"\vec{v}", false).unwrap().contains("<m:chr m:val=\"\u{20D7}\"/>"));
        assert!(omml(r"\overline{ab}", false).unwrap().contains("<m:chr m:val=\"\u{305}\"/>"));
        let braces = omml(r"\underbrace{a+b}_{c}", false).unwrap();
        assert!(braces.contains("<m:limLow><m:e><m:groupChr><m:groupChrPr><m:chr m:val=\"\u{23DF}\"/><m:pos m:val=\"bot\"/></m:groupChrPr><m:e><m:r><m:t>a</m:t></m:r>"), "{braces}");
        assert!(braces.ends_with("</m:groupChr></m:e><m:lim><m:r><m:t>c</m:t></m:r></m:lim></m:limLow></m:oMath>"), "{braces}");
        assert!(omml(r"\overbrace{a+b}^{c}", false).unwrap().contains("<m:limUpp><m:e><m:groupChr><m:groupChrPr><m:chr m:val=\"\u{23DE}\"/><m:pos m:val=\"top\"/>"));
        let left = omml(r"\left( \frac{a}{b} \right]", false).unwrap();
        assert!(left.contains("<m:d><m:dPr><m:begChr m:val=\"(\"/><m:endChr m:val=\"]\"/></m:dPr><m:e><m:f>"), "{left}");
        let matrix = omml(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", false).unwrap();
        assert!(matrix.contains("<m:count m:val=\"2\"/>") && matrix.contains("<m:mr><m:e><m:r><m:t>a</m:t></m:r></m:e><m:e><m:r><m:t>b</m:t></m:r></m:e></m:mr>"), "{matrix}");
        assert!(matrix.contains("<m:begChr m:val=\"(\"/>") && matrix.contains("</m:m></m:e></m:d></m:oMath>"), "{matrix}");
    }

    #[test]
    fn text_functions_and_styles() {
        let xml = omml(r"\text{面积} = \pi r^2 \mathbf{v} \sin x", false).unwrap();
        assert!(xml.contains("<m:r><m:rPr><m:nor/></m:rPr><m:t>面积</m:t></m:r>"), "{xml}");
        assert!(xml.contains("<m:r><m:rPr><m:sty m:val=\"b\"/></m:rPr><m:t>v</m:t></m:r>"), "{xml}");
        assert!(xml.contains("<m:r><m:rPr><m:nor/></m:rPr><m:t>sin</m:t></m:r>"), "{xml}");
        assert!(styled("RNZ", "double-struck") == "\u{211D}\u{2115}\u{2124}");
        assert!(styled("AB", "script") == "\u{1D49F}\u{1D4A0}");
    }

    #[test]
    fn every_result_is_well_formed_xml() {
        for latex in [
            r"\sum_{i=1}^{n} i", r"\int_0^1 f(x)", r"\lim_{x \to 0} x", r"\hat{x}", r"\vec{v}",
            r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", r"\left( \frac{a}{b} \right)",
            r"\underbrace{a+b}_{c}", r"\overbrace{a+b}^{c}", r"\text{面积} = \pi r^2 \mathbb{R}^n",
            r"a \oplus b \otimes c", r"\langle x \rangle", r"\frac{\partial u}{\partial x}",
            r"\sqrt[3]{x^2+1}", r"\begin{cases} x \end{cases}",
        ] {
            let Some(xml) = omml(latex, false) else { continue };
            roxmltree::Document::parse(&format!("<m:root xmlns:m=\"m\">{xml}</m:root>")).unwrap_or_else(|err| panic!("{latex}: {err}\n{xml}"));
        }
    }

    #[test]
    fn unsupported_formulas_are_reported() {
        assert!(omml(r"\unknowncmd{x}", false).is_none());
        assert!(omml(r"\begin{nosuchenv} x \end{nosuchenv}", true).is_none());
        // 分段函数折成「左花括号 + 两列矩阵」：条件和值各占一列，Word 里上下行对齐
        let cases = omml(r"\begin{cases} x & a \\ -x & b \end{cases}", true).unwrap();
        assert!(cases.contains("<m:d><m:dPr><m:begChr m:val=\"{\"/><m:endChr m:val=\"\"/></m:dPr><m:e><m:m>"), "{cases}");
        assert!(cases.contains("<m:count m:val=\"2\"/>") && cases.contains("<m:mr><m:e><m:r><m:t>x</m:t></m:r></m:e><m:e><m:r><m:t>a</m:t></m:r></m:e></m:mr>"), "{cases}");
        assert!(omml("f(x)=\\begin{cases} 1 & x>0 \\\\ 0 & \\text{否则} \\end{cases}", false).unwrap().contains("<m:t>否则</m:t>"));
        let block = omml("x^2", true).unwrap();
        assert!(block.starts_with("<m:oMathPara><m:oMath>") && block.ends_with("</m:oMath></m:oMathPara>"));
    }

    /// 多行对齐的环境写成公式数组：对齐记号后面的那一项带 `m:aln`；没有对齐点的单列矩阵还是矩阵。
    #[test]
    fn aligned_environments_become_equation_arrays() {
        let aligned = omml(r"\begin{aligned} a &= b \\ c &= d + 1 \end{aligned}", false).unwrap();
        let aligned_row = |head: &str, tail: &str| {
            format!("<m:r><m:t>{head}</m:t></m:r><m:r><m:rPr><m:aln/><m:nor/></m:rPr><m:t>=</m:t></m:r>{tail}")
        };
        assert!(aligned.contains(&aligned_row("a", "<m:r><m:t>b</m:t></m:r>")), "{aligned}");
        assert!(aligned.contains(&aligned_row("c", "<m:r><m:t>d</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>+</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><m:t>1</m:t></m:r>")), "{aligned}");
        assert!(aligned.starts_with("<m:oMath><m:eqArr><m:e>") && aligned.ends_with("</m:e></m:eqArr></m:oMath>") && !aligned.contains("<m:m>"), "{aligned}");
        assert!(!aligned.contains("<m:m>"), "{aligned}");
        let column = omml(r"\begin{matrix} a \\ b \end{matrix}", false).unwrap();
        assert!(column.contains("<m:m><m:mPr>") && !column.contains("<m:eqArr>"), "{column}");
    }

    /// 导出的公式再读回来（导入 Word 时走的那条路），矩阵、分段、多行对齐的写法不变。
    #[test]
    fn exported_formulas_read_back_the_same() {
        let read = |latex: &str| {
            let xml = omml(latex, false).unwrap();
            let wrapped = format!("<m:root xmlns:m=\"{}\">{xml}</m:root>", crate::importers::omml::NS);
            let document = roxmltree::Document::parse(&wrapped).unwrap();
            crate::importers::omml::latex(document.root_element().first_element_child().unwrap())
        };
        assert_eq!(read(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"), r"\begin{pmatrix}a & b \\ c & d\end{pmatrix}");
        assert_eq!(read(r"\begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}"), r"\begin{cases}x & x\ge 0 \\ -x & x<0\end{cases}");
        assert_eq!(read(r"\begin{aligned} a &= b \\ c &= d \end{aligned}"), r"\begin{aligned}a&=b \\ c&=d\end{aligned}");
    }
}
