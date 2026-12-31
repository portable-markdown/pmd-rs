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
    // An ampersand is escaped where a name or a number and a semicolon
    // follow it.
    assert_eq!(
        written(vec![text("&copy; &#169; &#xA9; & AT&T &a b; &;")]),
        r"\&copy; \&#169; \&#xA9; & AT&T &a b; &;"
    );
    // An underscore is escaped where it could open emphasis or close it,
    // and at either end of the text, where what is beside it is not known.
    assert_eq!(written(vec![text("a _b_ c")]), r"a \_b\_ c");
    assert_eq!(written(vec![text("a_ and (_b)")]), r"a\_ and (\_b)");
    assert_eq!(written(vec![text("_a")]), r"\_a");
    assert_eq!(written(vec![text("a __ b_")]), r"a __ b\_");
}

#[test]
fn white_space_that_would_be_lost_is_written_by_its_number() {
    // A space and a tab at the start and the end of a line.
    assert_eq!(written(vec![text(" a ")]), "&#32;a&#32;");
    assert_eq!(written(vec![text("\ta  b\t")]), "&#9;a  b&#9;");
    assert_eq!(written(vec![text(" ")]), "&#32;");
    assert_eq!(written(vec![text("   ")]), "&#32; &#32;");
    assert_eq!(written(vec![text(" - no item")]), "&#32;- no item");
    let lines = vec![
        text("a "),
        Inline::SoftBreak,
        text(" b "),
        Inline::HardBreak,
        text(" c"),
    ];
    assert_eq!(written(lines), "a&#32;\n&#32;b&#32;\\\n&#32;c");
    // Other white space is not trimmed there.
    assert_eq!(written(vec![text("\u{a0}a\u{a0}")]), "\u{a0}a\u{a0}");
    // A line end in text would end the line.
    assert_eq!(written(vec![text("a\nb\r")]), "a&#10;b&#13;");
    // Inside emphasis, any white space at an end would stop the marks from
    // opening or closing.
    let emph = Inline::Emph(vec![text(" a\u{a0}")]);
    assert_eq!(written(vec![text("b "), emph]), "b *&#32;a&#160;*");
    let strong = Inline::Strong(vec![text("\ta ")]);
    assert_eq!(written(vec![strong]), "**&#9;a&#32;**");
    // Between brackets it stays as it is.
    let link = Inline::Link {
        target: "x:b".to_string(),
        title: String::new(),
        content: vec![text(" a ")],
    };
    assert_eq!(written(vec![link]), "[ a ](x:b)");
    // In a heading and in a cell as in a line.
    let heading = block(BlockKind::Heading {
        level: 2,
        attrs: Attrs::default(),
        content: vec![text(" a ")],
    });
    assert_eq!(body(&[heading]).unwrap(), "## &#32;a&#32;");
    let row = TableRow {
        line: 0,
        attrs: Attrs::default(),
        written: None,
        bare: false,
        cells: vec![Cell {
            content: vec![text(" a ")],
            plain: false,
            join: None,
        }],
    };
    let table = BlockKind::Table {
        align: vec![Align::None],
        head: vec![row],
        rows: Vec::new(),
        bare: false,
    };
    assert_eq!(body(&[block(table)]).unwrap(), "| &#32;a&#32; |\n|---|");
}

#[test]
fn the_start_of_a_line_is_escaped_where_it_would_start_a_block() {
    for (line, expected) in [
        ("# no heading", r"\# no heading"),
        ("#hashtag", "#hashtag"),
        ("##", r"\##"),
        ("#\tno heading", "\\#\tno heading"),
        ("> no quote", r"\> no quote"),
        ("- no list", r"\- no list"),
        ("-5 degrees", "-5 degrees"),
        ("+ no list", r"\+ no list"),
        ("1986. A year", r"1986\. A year"),
        ("1986) A year", r"1986\) A year"),
        ("(1986) A year", "(1986) A year"),
        ("3.14 is near", "3.14 is near"),
        ("---", r"\---"),
        ("-----", r"\-----"),
        ("--", r"\--"),
        ("=", r"\="),
        ("====", r"\===="),
        ("= =", "= ="),
        ("_ _ _", r"\_ _ \_"),
        ("__", r"\_\_"),
        ("a__b _ c", "a__b _ c"),
        ("+", r"\+"),
        ("-\tno item", "\\-\tno item"),
        ("+\tno item", "\\+\tno item"),
        ("1.\tno item", "1\\.\tno item"),
        ("| no | table |", r"\| no | table |"),
        (":: note", r"\:: note"),
        ("~~~ no code", r"\~\~\~ no code"),
        ("~~ no code", r"\~\~ no code"),
        ("%PMD:end", r"\%PMD:end"),
    ] {
        assert_eq!(written(vec![text(line)]), expected);
        let lines = vec![text("Before"), Inline::SoftBreak, text(line)];
        assert_eq!(written(lines), format!("Before\n{expected}"));
    }
}

#[test]
fn a_link_whose_text_is_its_address_is_written_between_pointed_brackets() {
    let link = |target: &str, title: &str, shown: &str| Inline::Link {
        target: target.to_string(),
        title: title.to_string(),
        content: vec![text(shown)],
    };
    let address = "https://a.example/b_c?d=*e*#f";
    for (inline, expected) in [
        (link(address, "", address), format!("<{address}>")),
        (
            link("mailto:me@a.example", "", "me@a.example"),
            "<me@a.example>".to_string(),
        ),
        (
            link("mailto:me@a.example", "", "mailto:me@a.example"),
            "<mailto:me@a.example>".to_string(),
        ),
        // A title has no place there, and neither has a target with a
        // character that is read in another way than in parentheses, or an
        // e-mail address that CommonMark does not read between them.
        (
            link("https://a.example", "t", "https://a.example"),
            "[https://a.example](https://a.example \"t\")".to_string(),
        ),
        (
            link("https://a.example/b c", "", "https://a.example/b c"),
            "[https://a.example/b c](<https://a.example/b c>)".to_string(),
        ),
        (
            link("https://a.example/é", "", "https://a.example/é"),
            "[https://a.example/é](https://a.example/é)".to_string(),
        ),
        (
            link("mailto:me@a_b.example", "", "me@a_b.example"),
            "[me@a_b.example](mailto:me@a_b.example)".to_string(),
        ),
        (link("a:b", "", "a:b"), "[a:b](a:b)".to_string()),
        (
            link("https://a.example", "", "A"),
            "[A](https://a.example)".to_string(),
        ),
    ] {
        assert_eq!(written(vec![inline.clone()]), expected);
        // In a line of text, at its start and in a cell of a table.
        let line = vec![text("See "), inline.clone(), text(".")];
        assert_eq!(written(line), format!("See {expected}."));
        let cell = Cell {
            content: vec![inline],
            plain: false,
            join: None,
        };
        let row = TableRow {
            line: 0,
            attrs: Attrs::default(),
            written: None,
            bare: false,
            cells: vec![cell],
        };
        let table = BlockKind::Table {
            align: vec![Align::None],
            head: vec![row],
            rows: Vec::new(),
            bare: false,
        };
        let text = body(&[block(table)]).unwrap();
        assert_eq!(text, format!("| {expected} |\n|---|"));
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
        open: false,
    };
    assert_eq!(
        body(&[block(code("a\n```\nb"))]).unwrap(),
        "````md\na\n```\nb\n````"
    );
    // Up to three spaces before the backticks, and the line would close it too.
    assert_eq!(
        body(&[block(code("a\n   ````\nb"))]).unwrap(),
        "`````md\na\n   ````\nb\n`````"
    );
    assert_eq!(
        body(&[block(code("a\n    ````\nb"))]).unwrap(),
        "```md\na\n    ````\nb\n```"
    );
    // A tab before the backticks is one column wide in a list item whose
    // text starts at the fourth column, and the line would close it there.
    let item = vec![block(code("\t```"))];
    let list = BlockKind::List {
        start: Some(1),
        items: vec![item],
        ticked: Vec::new(),
    };
    assert_eq!(
        body(&[block(list)]).unwrap(),
        "1. ````md\n   \t```\n   ````"
    );
    assert_eq!(body(&[block(code("a\n\n"))]).unwrap(), "```md\na\n\n\n```");
    assert_eq!(body(&[block(code(""))]).unwrap(), "```md\n```");
    // An info string with a backtick goes after tildes, and then a line of
    // tildes would close the block.
    let told = |info: &str, text: &str| {
        let kind = BlockKind::Code {
            info: info.to_string(),
            text: text.to_string(),
            open: false,
        };
        body(&[block(kind)]).unwrap()
    };
    assert_eq!(
        told("a `b` ~c", "d\n```\n~~~"),
        "~~~~ a `b` ~c\nd\n```\n~~~\n~~~~"
    );
    assert_eq!(told("~`", ""), "~~~ ~`\n~~~");
    // A space at an end of the info string would be trimmed.
    assert_eq!(told(" a b\t", "c"), "```&#32;a b&#9;\nc\n```");
    // One that was read with no closing line is written with it.
    let open = BlockKind::Code {
        info: String::new(),
        text: "a".to_string(),
        open: true,
    };
    assert_eq!(body(&[block(open)]).unwrap(), "```\na\n```");
}

#[test]
fn a_code_block_shows_a_section_marker_after_a_backslash() {
    let code = |text: &str| {
        block(BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: false,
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
        ticked: Vec::new(),
    });
    assert_eq!(body(&[item]).unwrap(), "- ```\n  a\n    \n  b\n  ```");
}

#[test]
fn the_box_of_a_list_item_is_written_after_its_marker() {
    let list = |start, ticked: Vec<Option<bool>>, items| {
        block(BlockKind::List {
            start,
            items,
            ticked,
        })
    };
    let a = || vec![paragraph(vec![text("a")])];
    let boxes = list(
        None,
        vec![Some(false), None, Some(true)],
        vec![a(), a(), a()],
    );
    assert_eq!(
        body(std::slice::from_ref(&boxes)).unwrap(),
        "- [ ] a\n- a\n- [x] a"
    );
    assert_eq!(read("- [ ] a\n- a\n- [X] a"), [boxes]);
    let numbered = list(Some(3), vec![Some(true)], vec![a()]);
    assert_eq!(body(&[numbered]).unwrap(), "3. [x] a");
    // The text of a paragraph goes on after the box, whatever it starts
    // with, and under the box as far in as the marker is wide.
    let lines = vec![text("# a"), Inline::SoftBreak, text("b")];
    let two = list(
        None,
        vec![Some(false)],
        vec![vec![paragraph(lines), paragraph(vec![text("c")])]],
    );
    let text_of_two = body(std::slice::from_ref(&two)).unwrap();
    assert_eq!(text_of_two, "- [ ] \\# a\n  b\n\n  c");
    assert_eq!(read(&text_of_two), [two]);
    // What is no paragraph starts on the line under the box, and so does
    // nothing at all.
    let rule = || block(BlockKind::Rule);
    let code = block(BlockKind::Code {
        info: String::new(),
        text: "a".to_string(),
        open: false,
    });
    let inner = list(None, Vec::new(), vec![a()]);
    for (first, expected) in [
        (vec![rule()], "- [x]\n  ---"),
        (vec![code], "- [x]\n  ```\n  a\n  ```"),
        (vec![inner], "- [x]\n  * a"),
        (vec![], "- [x]"),
    ] {
        let item = list(None, vec![Some(true)], vec![first]);
        let written = body(std::slice::from_ref(&item)).unwrap();
        assert_eq!(written, expected);
        assert_eq!(read(&written), [item], "{expected}");
    }
    // Text that starts as a box does is no box: it has a backslash.
    for start in ["[ ] a", "[x]", "[X] a", "[\t] a"] {
        let item = list(None, Vec::new(), vec![vec![paragraph(vec![text(start)])]]);
        let written = body(std::slice::from_ref(&item)).unwrap();
        assert_eq!(written, format!("- \\{start}"));
        assert_eq!(read(&written), [item], "{start}");
    }
    // After a box it needs none, and neither do brackets that are no box.
    let after = list(
        None,
        vec![Some(false)],
        vec![vec![paragraph(vec![text("[x] a")])]],
    );
    assert_eq!(body(std::slice::from_ref(&after)).unwrap(), "- [ ] [x] a");
    assert_eq!(read("- [ ] [x] a"), [after]);
    let other = list(None, Vec::new(), vec![vec![paragraph(vec![text("[y] a")])]]);
    assert_eq!(body(&[other]).unwrap(), "- [y] a");
}

#[test]
fn lists_are_indented_by_the_width_of_their_markers() {
    let item = |blocks: Vec<Block>| blocks;
    let list = |start, items| {
        block(BlockKind::List {
            start,
            items,
            ticked: Vec::new(),
        })
    };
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
    // A rule that starts an item has asterisks after a hyphen, where
    // hyphens would make the whole line a rule.
    let rule = || block(BlockKind::Rule);
    let ruled = vec![
        list(None, vec![item(vec![rule(), rule()])]),
        list(None, vec![item(vec![rule()])]),
        list(Some(1), vec![item(vec![rule()])]),
        list(None, vec![item(vec![list(None, vec![item(vec![rule()])])])]),
    ];
    assert_eq!(
        body(&ruled).unwrap(),
        "- ***\n\n  ---\n\n* ---\n\n1. ---\n\n- * ---"
    );
    // A list that starts an item has the other bullet, or three items
    // that hold nothing, one inside another, would be a rule.
    let empty = list(None, vec![item(vec![])]);
    let inside = list(None, vec![item(vec![empty])]);
    let deep = list(None, vec![item(vec![inside])]);
    assert_eq!(body(&[deep]).unwrap(), "- * -");
    // A list whose first item holds nothing comes after a blank line under
    // a paragraph: its marker alone would go on with the paragraph, and a
    // hyphen would make the paragraph a heading.
    for (start, written) in [(None, "- a\n\n  -"), (Some(1), "- a\n\n  1.")] {
        let empty = list(start, vec![item(vec![])]);
        let over = list(None, vec![item(vec![paragraph(vec![text("a")]), empty])]);
        assert_eq!(body(std::slice::from_ref(&over)).unwrap(), written);
        assert_eq!(read(written), bare(&[over]));
    }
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
        written: None,
        bare: false,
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
                    title: String::new(),
                    content: vec![text("x")],
                }]),
                cell(vec![text("1")]),
                cell(vec![Inline::Strong(vec![text("2")])]),
                cell(vec![text("{k=v}")]),
            ],
            named,
        )],
        bare: false,
    });
    let expected = "| a\\|b |  | c | < |\n|:--|--:|:-:|---|\n| [x](https://x.test/a\\|b) | 1 | **2** | {k=v} | {#total .sum is=\"a + b\"}";
    assert_eq!(body(&[table]).unwrap(), expected);
}

#[test]
fn a_line_that_would_be_a_delimiter_row_is_escaped() {
    // Under a line with as many cells, it would make a table of the two.
    for (line, expected) in [
        ("-|-", r"\-|-"),
        ("--- | :-:", r"\--- | :-:"),
        (":-|-", r"\:-|-"),
        ("|-|-|", r"\|-|-|"),
        ("a | b", "a | b"),
        (":-:", ":-:"),
    ] {
        let content = vec![text("a | b"), Inline::SoftBreak, text(line)];
        let block = paragraph(content);
        let expected = format!("a | b\n{expected}");
        assert_eq!(body(std::slice::from_ref(&block)).unwrap(), expected);
        assert_eq!(read(&expected), bare(&[block]), "{expected}");
    }
}

#[test]
fn an_angle_bracket_that_would_start_an_address_or_html_is_escaped() {
    for (line, expected) in [
        ("<https://example.org/>", r"\<https://example.org/>"),
        ("<me@example.org> and <b>", r"\<me@example.org> and \<b>"),
        ("a < b > c, 1<2, <", "a < b > c, 1<2, <"),
        // A tag, a comment and their kind are text only after a backslash.
        ("if a<b and c>d", r"if a\<b and c>d"),
        (
            "</b> <!-- c --> <?d?> <!E> <![CDATA[f]]>",
            r"\</b> \<!-- c --> \<?d?> \<!E> \<![CDATA[f]]>",
        ),
        ("<div>", r"\<div>"),
    ] {
        let block = paragraph(vec![text(line)]);
        assert_eq!(body(std::slice::from_ref(&block)).unwrap(), expected);
        assert_eq!(read(expected), bare(&[block]), "{expected}");
    }
}

#[test]
fn html_is_written_as_it_is_and_tidied_into_text() {
    let html = |text: &str| Inline::Html(text.to_string());
    let blocks = vec![
        paragraph(vec![
            text("a "),
            html("<b c=\"d\">"),
            text("e"),
            html("</b>"),
        ]),
        block(BlockKind::Html("<div>\n  f\n</div>".to_string())),
        block(BlockKind::Html("<!-- g\n\nh -->".to_string())),
    ];
    // As it is written, it is read as the HTML it is.
    let written = "a <b c=\"d\">e</b>\n\n<div>\n  f\n</div>\n\n<!-- g\n\nh -->";
    assert_eq!(body(&blocks).unwrap(), written);
    assert_eq!(read(written), bare(&blocks));
    // Tidied, it is the text it is, which is written with backslashes.
    let tidied = tidy(blocks);
    assert_eq!(
        body(&tidied).unwrap(),
        "a \\<b c=\"d\">e\\</b>\n\n\\<div>\nf\n\\</div>\n\n\\<!-- g\nh -->"
    );
    let no_html = |block: &Block| !matches!(block.kind, BlockKind::Html(_));
    assert!(tidied.iter().all(no_html));
    // HTML that is not HTML where it stands is refused.
    let wrong = paragraph(vec![html("<b")]);
    assert!(body(&[wrong]).is_err());
}

#[test]
fn text_that_looks_like_a_definition_is_written_with_a_backslash() {
    for (source, written) in [
        (r"\[a]: b:c", r"\[a]: b:c"),
        ("\\[a]:\nb:c 'd'", "\\[a]:\nb:c 'd'"),
        (r"\[*a*]: b", r"\[*a*]: b"),
        (
            "- \\[a]: b\n\n> c\n> \\[a]: b",
            "- \\[a]: b\n\n> c\n> [a]: b",
        ),
        // A link and a bracket with no colon after it need none.
        ("[a](b:c): d", "[a](b:c): d"),
        (r"\[a] : b", "[a] : b"),
        // A link by reference is written with its target, and its
        // definition is not written.
        (
            "[a][b] ![c] [b][]\n\n[b]: x:b 'B'\n[c]: <x:c>",
            "[a](x:b \"B\") ![c](x:c) [b](x:b \"B\")",
        ),
    ] {
        let blocks = read(source);
        assert_eq!(body(&blocks).unwrap(), written);
        assert_eq!(read(written), blocks, "{source}");
    }
}

#[test]
fn html_is_written_where_it_is_read_as_the_html_it_is() {
    for (source, written) in [
        // A line inside a tag has no backslash, where a line of text has one.
        ("a <!b\n1.\n2. c> d\n2\\. e", "a <!b\n1.\n2. c> d\n2\\. e"),
        // A later line of a paragraph that starts with a tag is four
        // spaces in: at the start of the line it would start a block.
        ("1.   a\n    <p> b", "1. a\n       <p> b"),
        // HTML that starts with a space is under the marker of its item.
        ("-\n   <p>\n\n  b", "-\n   <p>\n\n  b"),
        // A list before HTML that starts with a space is written wide.
        ("-   a\n  <p>", "-   a\n\n  <p>"),
        ("2. a\n\n   - b\n\n  <p>", "2.  a\n    - b\n\n  <p>"),
        ("-\n  ---\n <p>", "-   ***\n\n <p>"),
    ] {
        let blocks = read(source);
        assert_eq!(body(&blocks).unwrap(), written);
        assert_eq!(read(written), blocks, "{source}");
    }
}

#[test]
fn a_hash_at_the_end_of_a_heading_is_escaped() {
    let heading = |word: &str| {
        block(BlockKind::Heading {
            level: 2,
            attrs: Attrs::default(),
            content: vec![text(word)],
        })
    };
    assert_eq!(body(&[heading("C#")]).unwrap(), r"## C\#");
    assert_eq!(body(&[heading("a #")]).unwrap(), r"## a \#");
    assert_eq!(body(&[heading("#")]).unwrap(), r"## \#");
    assert_eq!(body(&[heading("# a")]).unwrap(), "## # a");
}

#[test]
fn a_heading_over_more_than_one_line_has_a_line_under_it() {
    let heading = |level: u8, content: Vec<Inline>, attrs: Attrs| {
        block(BlockKind::Heading {
            level,
            attrs,
            content,
        })
    };
    let two = || vec![text("a"), Inline::SoftBreak, text("# b #")];
    assert_eq!(
        body(&[heading(1, two(), Attrs::default())]).unwrap(),
        "a\n\\# b #\n==="
    );
    let id = Attrs {
        id: Some("set".to_string()),
        ..Attrs::default()
    };
    let broken = vec![text("a"), Inline::HardBreak, text("b {c}")];
    assert_eq!(
        body(&[heading(2, broken, id)]).unwrap(),
        "a\\\nb \\{c} {#set}\n---"
    );
    // On one line it has its hashes, as before.
    let one = vec![text("a b")];
    assert_eq!(body(&[heading(1, one, Attrs::default())]).unwrap(), "# a b");
    // Only the first two levels have a line to put under the text.
    assert!(body(&[heading(3, two(), Attrs::default())]).is_err());
    // In a list item, the lines are as far in as the first.
    let item = block(BlockKind::List {
        start: None,
        items: vec![vec![heading(2, two(), Attrs::default())]],
        ticked: Vec::new(),
    });
    assert_eq!(body(&[item]).unwrap(), "- a\n  \\# b #\n  ---");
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
fn a_value_is_quoted_where_it_would_not_be_read_as_it_is() {
    let written = |value: &str| {
        let attrs = Attrs {
            pairs: vec![("k".to_string(), value.to_string())],
            ..Attrs::default()
        };
        let level = 1;
        let content = vec![text("a")];
        let heading = block(BlockKind::Heading {
            level,
            attrs,
            content,
        });
        let written = body(std::slice::from_ref(&heading)).unwrap();
        assert_eq!(read(&written), [heading], "{written}");
        written
    };
    for (value, block) in [
        ("b", "{k=b}"),
        ("O'Brien", "{k=O'Brien}"),
        ("'90s", r#"{k="'90s"}"#),
        ("", r#"{k=""}"#),
        ("b c", r#"{k="b c"}"#),
        ("b\tc", "{k=\"b\tc\"}"),
        (r#"say "no""#, r#"{k="say \"no\""}"#),
        ("}", r#"{k="}"}"#),
        // A backslash, and what would be the name of a character.
        (r"C:\new", r#"{k="C:\\new"}"#),
        ("a&amp;b", r"{k=a\&amp;b}"),
        ("a & b &#65; &", r#"{k="a & b \&#65; &"}"#),
    ] {
        assert_eq!(written(value), format!("# a {block}"));
    }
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
        // Strong text that touches both ends of emphasis stays inside it.
        (
            vec![emph(vec![
                strong(vec![text("a")]),
                text("b "),
                strong(vec![text("c")]),
                text("d"),
                strong(vec![text("e")]),
            ])],
            "_**a**b **c**d**e**_",
        ),
        // Underscores where asterisks would not do, in a line that has both.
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
            "_a**b**_ _**c**d**e**_",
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
                    title: String::new(),
                    content: vec![text("a")],
                },
                text(" b"),
            ],
            "a b",
        ),
        (
            vec![Inline::Link {
                target: "https://x.test/a b".to_string(),
                title: String::new(),
                content: vec![text("a")],
            }],
            "[a](https://x.test/a%20b)",
        ),
    ];
    for (content, expected) in cases {
        let tidied = tidy(vec![paragraph(content)]);
        assert_eq!(body(&tidied).unwrap(), expected);
    }
    // A link in a link is the text it holds.
    let link = |target: &str, content: Vec<Inline>| Inline::Link {
        target: target.to_string(),
        title: String::new(),
        content,
    };
    let inner = Inline::Emph(vec![link("x:1", vec![text("b")])]);
    let outer = link("x:2", vec![text("a "), inner, text(" c")]);
    let tidied = tidy(vec![paragraph(vec![outer])]);
    assert_eq!(body(&tidied).unwrap(), "[a *b* c](x:2)");
    // Nothing is left of a paragraph of spaces.
    assert!(tidy(vec![paragraph(vec![text("  "), Inline::SoftBreak])]).is_empty());
    // Two lists that follow each other stay two, each with a mark of its own.
    let list = |start: Option<u64>, word: &str| {
        block(BlockKind::List {
            start,
            items: vec![vec![paragraph(vec![text(word)])]],
            ticked: Vec::new(),
        })
    };
    let numbered = vec![list(Some(1), "a"), list(Some(1), "b"), list(Some(4), "c")];
    assert_eq!(tidy(numbered.clone()), numbered);
    assert_eq!(body(&numbered).unwrap(), "1. a\n\n1) b\n\n4. c");
    let bulleted = vec![list(None, "a"), list(None, "b"), list(None, "c")];
    assert_eq!(tidy(bulleted.clone()), bulleted);
    assert_eq!(body(&bulleted).unwrap(), "- a\n\n* b\n\n- c");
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
            "12.", "-", "---", "%PMD:", "<", "^", "_", "~~", "~", "é", "\u{a0}", "\t", "=", "\"",
            "'", ".", "&", "&amp;", "&#", "1;", ";", "[ ]", "[x]",
        ];
        let count = 1 + self.roll(6);
        (0..count).map(|_| self.pick(PIECES)).collect()
    }

    /// A title, for one link or image in three.
    fn title(&mut self) -> String {
        match self.roll(3) {
            0 => self.text(),
            _ => String::new(),
        }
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
            let kinds = if depth == 0 { 4 } else { 13 };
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
                9 | 10 => Inline::Strike(self.inlines(depth - 1)),
                11 => Inline::Link {
                    target: format!("https://x.test/{}", self.text()),
                    title: self.title(),
                    content: self.inlines(depth - 1),
                },
                _ => Inline::Image {
                    target: "asset:logo".to_string(),
                    title: self.title(),
                    alt: self.text(),
                    html: false,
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
                info: self
                    .pick(&["", "rust", "a b", "a\\+b &amp; c\\\\"])
                    .to_string(),
                text: (0..self.roll(4))
                    .map(|_| self.text())
                    .collect::<Vec<_>>()
                    .join("\n"),
                open: false,
            },
            4 => {
                let columns = 1 + self.roll(3);
                let row = |dice: &mut Dice| TableRow {
                    line: 0,
                    attrs: Attrs::default(),
                    written: None,
                    bare: false,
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
                    bare: false,
                }
            }
            5 => BlockKind::Quote(self.blocks(depth - 1)),
            6 | 7 => {
                let start = [None, Some(1), Some(7)][self.roll(3)];
                let items: Vec<Vec<Block>> = (0..1 + self.roll(3))
                    .map(|_| self.blocks(depth - 1))
                    .collect();
                // One list in three has boxes: an entry for each item,
                // unless none of them has one.
                let mut ticked = Vec::new();
                if self.roll(3) == 0 {
                    let states = [None, Some(false), Some(true)];
                    ticked = items.iter().map(|_| states[self.roll(3)]).collect();
                }
                if ticked.iter().all(Option::is_none) {
                    ticked.clear();
                }
                BlockKind::List {
                    start,
                    items,
                    ticked,
                }
            }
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
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. } => piped(content),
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
    let (mut written, mut nested, mut beside, mut struck) = (0, 0, 0, 0);
    // The bodies with a list item that has a box, and those with an item
    // whose text starts as a box does and is none.
    let (mut boxed, mut bracketed) = (0, 0);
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
                boxed += usize::from(has_box(&blocks));
                let marked = |line: &str| {
                    let line = line.trim_start_matches(['>', ' ']);
                    let text = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
                    let text = text.trim_start_matches(['-', '*', '+', '.', ')', ' ']);
                    text.len() < line.len()
                        && (text.starts_with("\\[ ]") || text.starts_with("\\[x]"))
                };
                bracketed += usize::from(text.lines().any(marked));
            }
            // Stretches of different emphasis that touch each other and a
            // word: asterisks pair in another way, and underscores open
            // and close nothing beside a word.
            Err(refused) if refused.reason.starts_with("emphasis is nested") => nested += 1,
            // Emphasis that starts or ends with punctuation and touches a
            // word there. The made-up text is mostly punctuation, so this
            // is far more common here than in a document.
            Err(refused) if refused.reason.starts_with("emphasis starts or ends") => beside += 1,
            // The same of struck text and its tildes.
            Err(refused) if refused.reason.starts_with("struck text starts or ends") => {
                struck += 1;
            }
            Err(refused) => panic!("round {round}: {}\n{blocks:#?}", refused.reason),
        }
    }
    assert!(
        written > 2900,
        "{written} written, {nested} nested, {beside} beside a word, {struck} struck beside one"
    );
    assert!(
        nested < 10 && beside < 700 && struck < 350,
        "{nested} nested, {beside} beside a word, {struck} struck beside one"
    );
    assert!(
        boxed > 500 && bracketed > 0,
        "{boxed} with a box, {bracketed} with brackets that are no box"
    );
}

/// Whether a list among the blocks has an item with a box.
fn has_box(blocks: &[Block]) -> bool {
    blocks.iter().any(|block| match &block.kind {
        BlockKind::List { items, ticked, .. } => {
            ticked.iter().any(Option::is_some) || items.iter().any(|item| has_box(item))
        }
        BlockKind::Quote(children) | BlockKind::Directive { children, .. } => has_box(children),
        _ => false,
    })
}

#[test]
fn a_title_is_written_between_double_quotes_on_one_line() {
    let link = |target: &str, title: &str| Inline::Link {
        target: target.to_string(),
        title: title.to_string(),
        content: vec![text("a")],
    };
    let titled = |target: &str, title: &str| written(vec![link(target, title)]);
    assert_eq!(titled("x:b", "c d"), r#"[a](x:b "c d")"#);
    assert_eq!(titled("x:b", "(c) 'd'"), r#"[a](x:b "(c) 'd'")"#);
    assert_eq!(
        titled("x:b", r#"c "d" \ `e` &amp; &"#),
        r#"[a](x:b "c \"d\" \\ \`e\` \&amp; &")"#
    );
    assert_eq!(titled("x:b", "c\n# d"), r#"[a](x:b "c&#10;# d")"#);
    assert_eq!(titled("x:b c", "d"), r#"[a](<x:b c> "d")"#);
    // An empty target before a title, or the title would be read as it.
    assert_eq!(titled("", "c"), r#"[a](<> "c")"#);
    let image = Inline::Image {
        target: "asset:p".to_string(),
        title: "c".to_string(),
        alt: "a".to_string(),
        html: false,
    };
    assert_eq!(written(vec![image]), r#"![a](asset:p "c")"#);
    // In a cell, a pipe of the title would end the cell.
    let cell = |content: Vec<Inline>| Cell {
        content,
        plain: false,
        join: None,
    };
    let row = TableRow {
        line: 0,
        attrs: Attrs::default(),
        written: None,
        bare: false,
        cells: vec![cell(vec![link("x:b", r"c | d \| e")])],
    };
    let table = BlockKind::Table {
        align: vec![Align::None],
        head: vec![row],
        rows: Vec::new(),
        bare: false,
    };
    assert_eq!(
        body(&[block(table)]).unwrap(),
        "| [a](x:b \"c \\| d \\\\\\| e\") |\n|---|"
    );
}

#[test]
fn a_target_is_written_so_that_it_is_read_whole() {
    let to = |target: &str| {
        written(vec![Inline::Link {
            target: target.to_string(),
            title: String::new(),
            content: vec![text("a")],
        }])
    };
    assert_eq!(to("x:b(c)"), r"[a](x:b\(c\))");
    assert_eq!(to("x:b?c&amp;d&e"), r"[a](x:b?c\&amp;d&e)");
    assert_eq!(to("<x:b>"), r"[a](\<x:b>)");
    // With a space in it, it is between angle brackets.
    assert_eq!(to("x:b c"), "[a](<x:b c>)");
    assert_eq!(to("x:(b <c>\\"), r"[a](<x:(b \<c\>\\>)");
    assert_eq!(to(""), "[a]()");
}

#[test]
fn emphasis_with_punctuation_at_its_end_is_written_unless_a_word_touches_it() {
    let quoted = || Inline::Emph(vec![text("\"a\"")]);
    assert_eq!(
        written(vec![text("b "), quoted(), text(" c")]),
        "b *\"a\"* c"
    );
    assert_eq!(written(vec![text("("), quoted(), text(")")]), "(*\"a\"*)");
    let cause = |content: Vec<Inline>| body(&[paragraph(content)]).unwrap_err().reason;
    let stuck = "emphasis starts or ends with punctuation and touches a word there";
    assert!(cause(vec![text("b"), quoted()]).starts_with(stuck));
    assert!(cause(vec![quoted(), text("c")]).starts_with(stuck));
    // A code span starts and ends with a backtick.
    let code = Inline::Emph(vec![Inline::Code("a".to_string())]);
    assert!(cause(vec![text("b"), code]).starts_with(stuck));
    // The stretch that ends with punctuation is inside another.
    let inner = Inline::Strong(vec![text("a"), Inline::Emph(vec![text("b.")])]);
    assert!(cause(vec![inner, text("c")]).starts_with(stuck));
}

#[test]
fn emphasis_that_asterisks_cannot_say_is_written_with_underscores_too() {
    let emph = |content: Vec<Inline>| Inline::Emph(content);
    let strong = |content: Vec<Inline>| Inline::Strong(content);
    // Emphasis in emphasis of its own kind.
    assert_eq!(written(vec![emph(vec![emph(vec![text("a")])])]), "*_a_*");
    assert_eq!(
        written(vec![strong(vec![strong(vec![text("a")])])]),
        "****a****"
    );
    // Strong text at both ends of emphasis: with asterisks, the second pair
    // would close the emphasis.
    let both = emph(vec![
        strong(vec![text("a")]),
        text("b"),
        strong(vec![text("c")]),
    ]);
    assert_eq!(written(vec![both]), "_**a**b**c**_");
    // Three stretches that touch: each has the mark that the one before
    // it does not have, and so has emphasis inside emphasis.
    let three = vec![
        emph(vec![text("a")]),
        emph(vec![strong(vec![text("b")])]),
        strong(vec![text("c")]),
    ];
    assert_eq!(written(three), "*a*_**b**_**c**");
    // Asterisks where they do: nothing changes for what they can say.
    let plain = vec![
        emph(vec![text("a "), strong(vec![text("b")]), text(" c")]),
        text(" "),
        emph(vec![strong(vec![text("d")])]),
    ];
    assert_eq!(written(plain), "*a **b** c* ***d***");
    // Three asterisks are strong text in emphasis. The other way round has
    // a mark of each kind.
    let around = strong(vec![emph(vec![text("d")])]);
    assert_eq!(written(vec![around]), "**_d_**");
}

#[test]
fn what_the_text_cannot_say_is_refused_with_its_cause() {
    let strong = |word: &str| Inline::Strong(vec![text(word)]);
    // Emphasis that ends with strong text, then strong text, between two
    // words: asterisks pair in another way, and an underscore opens and
    // closes nothing beside a word.
    let nested = paragraph(vec![
        text("x"),
        Inline::Emph(vec![text("a"), strong("b")]),
        strong("c"),
        text("y"),
    ]);
    let cause = body(&[nested]).unwrap_err().reason;
    assert!(cause.starts_with("emphasis is nested"), "{cause}");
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
            written: None,
            bare: false,
            cells: vec![cell(vec![Inline::Code(code.to_string())])],
        };
        Block {
            line: 7,
            kind: BlockKind::Table {
                align: vec![Align::None],
                head: vec![row],
                rows: Vec::new(),
                bare: false,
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
