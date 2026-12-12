//! The writer gives text that is read back as the tree it was written from.

use pmd_compile::tidy;
use pmd_compile::write::{bare, body};
use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, TableRow};

fn sample(name: &str) -> String {
    let path = format!("{}/../../spec/samples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).unwrap()
}

/// The blocks that `text` is read as, as the body of a file.
fn read(text: &str) -> Vec<Block> {
    let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{text}\n%PMD:end\n");
    bare(&pmd_parser::parse(&file).unwrap().body)
}

fn block(kind: BlockKind) -> Block {
    Block { line: 0, kind }
}

fn text(text: &str) -> Inline {
    Inline::Text(text.to_string())
}

fn paragraph(content: Vec<Inline>) -> Block {
    block(BlockKind::Paragraph(content))
}

/// What a paragraph of `content` is written as.
fn written(content: Vec<Inline>) -> String {
    body(&[paragraph(content)]).unwrap()
}

#[test]
fn every_sample_is_written_as_it_is_read() {
    for name in ["minimal", "article", "report", "invoice", "form"] {
        let file = sample(&format!("{name}.pmd"));
        let blocks = pmd_parser::parse(&file).unwrap().body;
        let text =
            body(&blocks).unwrap_or_else(|e| panic!("{name}: line {}: {}", e.line, e.reason));
        assert_eq!(read(&text), bare(&blocks), "{name}");
        // The samples are tidy already.
        assert_eq!(bare(&tidy(blocks.clone())), bare(&blocks), "{name}");
    }
}

#[test]
fn text_is_escaped_where_it_would_be_markup() {
    assert_eq!(written(vec![text("2 * 3 * 4")]), r"2 \* 3 \* 4");
    assert_eq!(written(vec![text("a `b` c\\d")]), r"a \`b\` c\\d");
    // A bracket is text unless a target follows it, and so is a colon
    // unless a name and a bracket or a brace do.
    assert_eq!(
        written(vec![text("see [1] and [2](x)")]),
        r"see [1] and [2\](x)"
    );
    assert_eq!(
        written(vec![text("at 10:30, :note[x] and :b{c=d}")]),
        r"at 10:30, \:note[x] and \:b{c=d}"
    );
    assert_eq!(
        written(vec![text("snake_case_name and a_b")]),
        "snake_case_name and a_b"
    );
}

#[test]
fn the_start_of_a_line_is_escaped_where_it_would_start_a_block() {
    for (line, expected) in [
        ("# no heading", r"\# no heading"),
        ("#hashtag", "#hashtag"),
        ("> no quote", r"\> no quote"),
        ("- no list", r"\- no list"),
        ("-5 degrees", "-5 degrees"),
        ("+ no list", r"\+ no list"),
        ("1986. A year", r"1986\. A year"),
        ("3.14 is near", "3.14 is near"),
        ("---", r"\---"),
        ("| no | table |", r"\| no | table |"),
        (":: note", r"\:: note"),
        ("%PMD:end", r"\%PMD:end"),
    ] {
        assert_eq!(written(vec![text(line)]), expected);
        let lines = vec![text("Before"), Inline::SoftBreak, text(line)];
        assert_eq!(written(lines), format!("Before\n{expected}"));
    }
}

#[test]
fn a_code_span_is_fenced_by_more_backticks_than_it_holds() {
    let code = |text: &str| written(vec![Inline::Code(text.to_string())]);
    assert_eq!(code("a"), "`a`");
    assert_eq!(code("a `b` c"), "``a `b` c``");
    assert_eq!(code("`a"), "`` `a ``");
    assert_eq!(code(" a "), "`  a  `");
    assert_eq!(code("  "), "`  `");
}

#[test]
fn a_code_block_is_fenced_by_more_backticks_than_a_line_of_it() {
    let code = |text: &str| BlockKind::Code {
        info: "md".to_string(),
        text: text.to_string(),
    };
    assert_eq!(
        body(&[block(code("a\n```\nb"))]).unwrap(),
        "````md\na\n```\nb\n````"
    );
    assert_eq!(body(&[block(code("a\n\n"))]).unwrap(), "```md\na\n\n\n```");
    assert_eq!(body(&[block(code(""))]).unwrap(), "```md\n```");
}

#[test]
fn a_code_block_shows_a_section_marker_after_a_backslash() {
    let code = |text: &str| {
        block(BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
        })
    };
    assert_eq!(
        body(&[code("%PMD:end\n\\%PMD:end\n \\%PMD:end\n\\%PMD")]).unwrap(),
        "```\n\\%PMD:end\n\\\\%PMD:end\n \\%PMD:end\n\\%PMD\n```"
    );
    // In a quote too, where the line would not start with the marker.
    let quoted = block(BlockKind::Quote(vec![code("%PMD:end")]));
    assert_eq!(body(&[quoted]).unwrap(), "> ```\n> \\%PMD:end\n> ```");
    // A line of spaces keeps them, in a list item as anywhere else.
    let item = block(BlockKind::List {
        start: None,
        items: vec![vec![code("a\n  \nb")]],
    });
    assert_eq!(body(&[item]).unwrap(), "- ```\n  a\n    \n  b\n  ```");
}

#[test]
fn lists_are_indented_by_the_width_of_their_markers() {
    let item = |blocks: Vec<Block>| blocks;
    let list = |start, items| block(BlockKind::List { start, items });
    let nested = list(
        None,
        vec![
            item(vec![
                paragraph(vec![text("one")]),
                list(None, vec![item(vec![paragraph(vec![text("under")])])]),
            ]),
            item(vec![paragraph(vec![text("two")])]),
        ],
    );
    assert_eq!(body(&[nested]).unwrap(), "- one\n  - under\n- two");
    let loose = list(
        Some(9),
        vec![
            item(vec![
                paragraph(vec![text("nine")]),
                paragraph(vec![text("more")]),
            ]),
            item(vec![paragraph(vec![text("ten")])]),
            item(vec![]),
        ],
    );
    assert_eq!(
        body(&[loose]).unwrap(),
        "9. nine\n\n   more\n\n10. ten\n\n11."
    );
}

#[test]
fn a_table_keeps_its_pipes_and_its_attributes() {
    let cell = |content: Vec<Inline>| Cell {
        content,
        plain: false,
        join: None,
    };
    let row = |cells: Vec<Cell>, attrs: Attrs| TableRow {
        line: 0,
        attrs,
        cells,
    };
    let named = Attrs {
        id: Some("total".to_string()),
        classes: vec!["sum".to_string()],
        pairs: vec![("is".to_string(), "a + b".to_string())],
    };
    let table = block(BlockKind::Table {
        align: vec![Align::Left, Align::Right, Align::Center, Align::None],
        head: vec![row(
            vec![
                cell(vec![text("a|b")]),
                cell(vec![]),
                cell(vec![text("c")]),
                cell(vec![text("<")]),
            ],
            Attrs::default(),
        )],
        rows: vec![row(
            vec![
                cell(vec![Inline::Link {
                    target: "https://x.test/a|b".to_string(),
                    content: vec![text("x")],
                }]),
                cell(vec![text("1")]),
                cell(vec![Inline::Strong(vec![text("2")])]),
                cell(vec![text("{k=v}")]),
            ],
            named,
        )],
    });
    let expected = "| a\\|b |  | c | < |\n|:--|--:|:-:|---|\n| [x](https://x.test/a\\|b) | 1 | **2** | {k=v} | {#total .sum is=\"a + b\"}";
    assert_eq!(body(&[table]).unwrap(), expected);
}

#[test]
fn a_heading_keeps_a_brace_as_text() {
    let heading = |content: Vec<Inline>, attrs: Attrs| {
        block(BlockKind::Heading {
            level: 2,
            attrs,
            content,
        })
    };
    let id = Attrs {
        id: Some("set".to_string()),
        ..Attrs::default()
    };
    assert_eq!(
        body(&[heading(vec![text("The set {#a}")], Attrs::default())]).unwrap(),
        r"## The set \{#a}"
    );
    assert_eq!(
        body(&[heading(vec![text("The set")], id)]).unwrap(),
        "## The set {#set}"
    );
}

#[test]
fn tidying_makes_a_tree_that_can_be_written() {
    let emph = |content: Vec<Inline>| Inline::Emph(content);
    let strong = |content: Vec<Inline>| Inline::Strong(content);
    let cases: Vec<(Vec<Inline>, &str)> = vec![
        // A space at the end of emphasis is outside it.
        (vec![emph(vec![text("a ")]), text("b")], "*a* b"),
        // Emphasis inside emphasis is emphasis, and two that touch are one.
        (
            vec![
                emph(vec![text("a "), emph(vec![text("b")])]),
                emph(vec![text("c")]),
            ],
            "*a bc*",
        ),
        (vec![strong(vec![emph(vec![text("a")])])], "***a***"),
        // Strong text that touches both ends of emphasis is beside it.
        (
            vec![emph(vec![
                strong(vec![text("a")]),
                text("b "),
                strong(vec![text("c")]),
                text("d"),
                strong(vec![text("e")]),
            ])],
            "***a****b* ***c****d****e***",
        ),
        // Only where it has to be.
        (
            vec![
                emph(vec![text("a"), strong(vec![text("b")])]),
                text(" "),
                emph(vec![
                    strong(vec![text("c")]),
                    text("d"),
                    strong(vec![text("e")]),
                ]),
            ],
            "*a**b*** ***c****d****e***",
        ),
        // Two code spans that touch are one.
        (
            vec![Inline::Code("a".to_string()), Inline::Code("b".to_string())],
            "`ab`",
        ),
        // No space starts or ends a line, and no line break ends a paragraph.
        (
            vec![
                text(" a "),
                Inline::SoftBreak,
                text(" b "),
                Inline::HardBreak,
            ],
            "a\nb",
        ),
        // A link with no target is its text.
        (
            vec![
                Inline::Link {
                    target: " ".to_string(),
                    content: vec![text("a")],
                },
                text(" b"),
            ],
            "a b",
        ),
        (
            vec![Inline::Link {
                target: "https://x.test/a b".to_string(),
                content: vec![text("a")],
            }],
            "[a](https://x.test/a%20b)",
        ),
    ];
    for (content, expected) in cases {
        let tidied = tidy(vec![paragraph(content)]);
        assert_eq!(body(&tidied).unwrap(), expected);
    }
    // Nothing is left of a paragraph of spaces.
    assert!(tidy(vec![paragraph(vec![text("  "), Inline::SoftBreak])]).is_empty());
    // Two lists of one kind that follow each other are one list.
    let list = |word: &str| {
        block(BlockKind::List {
            start: None,
            items: vec![vec![paragraph(vec![text(word)])]],
        })
    };
    assert_eq!(body(&tidy(vec![list("a"), list("b")])).unwrap(), "- a\n- b");
    assert!(body(&[list("a"), list("b")]).is_err());
}

/// A source of numbers that is the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.roll(from.len())]
    }

    /// Text made of the pieces that mean something to the parser.
    fn text(&mut self) -> String {
        const PIECES: &[&str] = &[
            "a", "b", "word", " ", " ", " ", "*", "**", "`", "```", "[", "]", "(", ")", "!", ":",
            "::", ":::", "note", "{", "}", "{#a}", "|", "\\", "#", "# ", "> ", "- ", "+ ", "1. ",
            "12.", "-", "---", "%PMD:", "<", "^", "_", "~~", "é", "\u{a0}", "\t", "=", "\"", ".",
        ];
        let count = 1 + self.roll(6);
        (0..count).map(|_| self.pick(PIECES)).collect()
    }

    fn attrs(&mut self) -> Attrs {
        let mut attrs = Attrs::default();
        if self.roll(3) == 0 {
            attrs.id = Some(format!("id-{}", self.roll(1000)));
        }
        if self.roll(4) == 0 {
            attrs.classes.push("wide".to_string());
        }
        if self.roll(4) == 0 {
            let value = self.text().replace('\n', "");
            attrs.pairs.push(("key".to_string(), value));
        }
        attrs
    }

    /// Inlines, nested at most `depth` deep.
    fn inlines(&mut self, depth: usize) -> Vec<Inline> {
        let mut out = Vec::new();
        for _ in 0..self.roll(5) {
            let kinds = if depth == 0 { 4 } else { 11 };
            let inline = match self.roll(kinds) {
                0 | 1 => Inline::Text(self.text()),
                2 => Inline::Code(self.text()),
                3 => Inline::SoftBreak,
                4 => Inline::HardBreak,
                5..=8 => {
                    let content = self.inlines(depth - 1);
                    match self.roll(2) {
                        0 => Inline::Emph(content),
                        _ => Inline::Strong(content),
                    }
                }
                9 => Inline::Link {
                    target: format!("https://x.test/{}", self.text()),
                    content: self.inlines(depth - 1),
                },
                _ => Inline::Image {
                    target: "asset:logo".to_string(),
                    alt: self.text(),
                },
            };
            out.push(inline);
        }
        out
    }

    fn blocks(&mut self, depth: usize) -> Vec<Block> {
        let count = 1 + self.roll(4);
        (0..count).map(|_| self.block(depth)).collect()
    }

    fn block(&mut self, depth: usize) -> Block {
        let kinds = if depth == 0 { 5 } else { 9 };
        let kind = match self.roll(kinds) {
            0 | 1 => BlockKind::Paragraph(self.inlines(3)),
            2 => BlockKind::Heading {
                level: 1 + self.roll(6) as u8,
                attrs: self.attrs(),
                content: self.inlines(2),
            },
            3 => BlockKind::Code {
                info: self.pick(&["", "rust", "a b"]).to_string(),
                text: (0..self.roll(4))
                    .map(|_| self.text())
                    .collect::<Vec<_>>()
                    .join("\n"),
            },
            4 => {
                let columns = 1 + self.roll(3);
                let row = |dice: &mut Dice| TableRow {
                    line: 0,
                    attrs: Attrs::default(),
                    cells: (0..columns)
                        .map(|_| Cell {
                            content: dice.inlines(2),
                            plain: false,
                            join: None,
                        })
                        .collect(),
                };
                BlockKind::Table {
                    align: (0..columns).map(|_| Align::None).collect(),
                    head: vec![row(self)],
                    rows: (0..self.roll(3)).map(|_| row(self)).collect(),
                }
            }
            5 => BlockKind::Quote(self.blocks(depth - 1)),
            6 | 7 => BlockKind::List {
                start: [None, Some(1), Some(7)][self.roll(3)],
                items: (0..1 + self.roll(3))
                    .map(|_| self.blocks(depth - 1))
                    .collect(),
            },
            _ => BlockKind::Directive {
                name: self.pick(&["note", "figure"]).to_string(),
                attrs: self.attrs(),
                children: self.blocks(depth - 1),
            },
        };
        Block { line: 0, kind }
    }
}

/// Whether the tree holds what the text of a body cannot say: in a table
/// cell, a code span with a backslash and then a pipe. The pipe is written
/// with a backslash of its own, and the ones before it are read in pairs.
fn beyond_words(blocks: &[Block]) -> bool {
    fn piped(inlines: &[Inline]) -> bool {
        inlines.iter().any(|inline| match inline {
            Inline::Code(text) => text.replace("\\\\", "").contains("\\|"),
            Inline::Emph(content) | Inline::Strong(content) | Inline::Link { content, .. } => {
                piped(content)
            }
            _ => false,
        })
    }
    blocks.iter().any(|block| match &block.kind {
        BlockKind::Table { head, rows, .. } => {
            let mut cells = head.iter().chain(rows).flat_map(|row| &row.cells);
            cells.any(|cell| piped(&cell.content))
        }
        BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
            beyond_words(children)
        }
        BlockKind::List { items, .. } => items.iter().any(|item| beyond_words(item)),
        _ => false,
    })
}

#[test]
fn any_tidy_tree_is_written_as_it_is_read() {
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    let mut written = 0;
    for round in 0..4000 {
        let blocks = tidy(dice.blocks(2));
        if beyond_words(&blocks) {
            assert!(body(&blocks).is_err(), "round {round}");
            continue;
        }
        match body(&blocks) {
            Ok(text) => {
                assert_eq!(read(&text), bare(&blocks), "round {round}:\n{text}");
                written += 1;
            }
            // Three stretches of different emphasis that touch: the runs
            // of asterisks between them pair by the rule of three.
            Err(refused) if refused.reason.starts_with("emphasis is nested") => {}
            Err(refused) => panic!("round {round}: {}\n{blocks:#?}", refused.reason),
        }
    }
    assert!(written > 3500, "{written}");
}

#[test]
fn what_the_text_cannot_say_is_refused_with_its_cause() {
    let strong = |word: &str| Inline::Strong(vec![text(word)]);
    // The second pair of asterisks would close the emphasis, not open more.
    let nested = paragraph(vec![Inline::Emph(vec![
        strong("a"),
        text("b"),
        strong("c"),
    ])]);
    assert!(body(&[nested]).unwrap_err().reason.contains("emphasis"));
    // With a space before it, it can only open.
    let spaced = paragraph(vec![Inline::Emph(vec![
        strong("a"),
        text(" b "),
        strong("c"),
    ])]);
    assert_eq!(body(&[spaced]).unwrap(), "***a** b **c***");

    let cell = |content: Vec<Inline>| Cell {
        content,
        plain: false,
        join: None,
    };
    let table = |code: &str| {
        let row = TableRow {
            line: 7,
            attrs: Attrs::default(),
            cells: vec![cell(vec![Inline::Code(code.to_string())])],
        };
        Block {
            line: 7,
            kind: BlockKind::Table {
                align: vec![Align::None],
                head: vec![row],
                rows: Vec::new(),
            },
        }
    };
    // In a cell a pipe has a backslash before it, in a code span too, and
    // the backslashes before that one are read in pairs.
    assert_eq!(body(&[table("a|b")]).unwrap(), "| `a\\|b` |\n|---|");
    assert_eq!(body(&[table("a\\\\|b")]).unwrap(), "| `a\\\\\\|b` |\n|---|");
    let error = body(&[table("a\\|b")]).unwrap_err();
    assert_eq!(error.line, 7);
    assert!(error.reason.contains("code span"), "{}", error.reason);

    // What the parser says of the text is the cause, where no other is known.
    let mut deep = paragraph(vec![text("a")]);
    for _ in 0..33 {
        deep = block(BlockKind::Quote(vec![deep]));
    }
    let error = body(&[deep]).unwrap_err();
    assert!(error.reason.ends_with("[too-deep]"), "{}", error.reason);
}
