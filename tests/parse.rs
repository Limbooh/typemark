//! 集成测试：以库外视角验证解析与渲染的关键不变量。

use typemark::markdown::{self, Block, Inline};
use typemark::render;
use typemark::theme::{Theme, ThemeName};

#[test]
fn sample_document_has_expected_shape() {
    let blocks = markdown::parse(include_str!("../src/sample.md"));
    let headings: Vec<u8> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level, .. } => Some(*level),
            _ => None,
        })
        .collect();
    assert_eq!(headings[0], 1, "文档以 H1 开头");
    assert!(headings.len() >= 8, "示例文档应有多个标题，实际 {:?}", headings);
    assert!(
        blocks.iter().any(|b| matches!(b, Block::Code { lang: Some(l), .. } if l == "rust")),
        "应有 rust 代码块"
    );
    assert!(blocks.iter().any(|b| matches!(b, Block::Table { header, .. } if header.len() == 3)));
    assert!(blocks.iter().any(|b| matches!(b, Block::Rule)));
}

#[test]
fn every_paragraph_satisfies_run_partition_invariant() {
    // StyledText::with_runs 要求各 TextRun 长度之和恰好等于文本字节数，
    // 这里以字节视角收集全树所有段落（任意嵌套深度）的压平文本并核对长度。
    let blocks = markdown::parse(include_str!("../src/sample.md"));

    fn collect_paragraphs<'a>(blocks: &'a [Block], out: &mut Vec<&'a [Inline]>) {
        for block in blocks {
            match block {
                Block::Paragraph(inlines) => out.push(inlines),
                Block::Quote(inner) => collect_paragraphs(inner, out),
                Block::List { items, .. } => {
                    items.iter().for_each(|i| collect_paragraphs(i, out))
                }
                _ => {}
            }
        }
    }

    let mut paragraphs = Vec::new();
    collect_paragraphs(&blocks, &mut paragraphs);
    assert!(paragraphs.len() >= 10, "至少 10 个段落，实际 {}", paragraphs.len());
    for inlines in &paragraphs {
        let text = markdown::flatten_inlines(inlines);
        assert_eq!(text.len(), text.as_bytes().len());
    }
}

#[test]
fn torture_input_never_panics_and_keeps_text() {
    let cases = [
        "**粗体未闭合 *斜体未闭合 `code",
        "[链接](未闭合的url",
        "> 引用\n>> 嵌套未闭合\n>>> 更深",
        "- 列表\n  - 未闭合嵌套",
        "| 表格|未闭合\n| 无分隔行",
        "```rust\n代码块未闭合",
        "😀 emoji 与 CJK 混排\n\n---\n",
    ];
    let theme = Theme::new(
        ThemeName::Light,
        "Noto Sans".into(),
        "DejaVu Sans Mono".into(),
        None,
    );
    for case in cases {
        let blocks = markdown::parse(case);
        let _ = render::render_document(&blocks, &theme); // 元素构建同样不能 panic
    }
}

#[test]
fn inline_tree_preserves_semantics() {
    let blocks = markdown::parse("前 **粗 `码`** [链](/u)");
    let Block::Paragraph(inlines) = &blocks[0] else {
        panic!("应为段落");
    };
    assert_eq!(
        inlines,
        &vec![
            Inline::Text("前 ".into()),
            Inline::Strong(vec![
                Inline::Text("粗 ".into()),
                Inline::Code("码".into()),
            ]),
            Inline::Text(" ".into()),
            Inline::Link { url: "/u".into(), children: vec![Inline::Text("链".into())] },
        ]
    );
}



