//! A Markdown file is compiled to a valid PMD file that says the same.

use pmd_compile::{Compiled, Error, Origin, Sources, compile};

const CHART: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\">\n  <rect width=\"10\" height=\"10\"/>\n</svg>\n";

/// The files beside the Markdown file and the style sheet of the tests.
fn load(origin: Origin, path: &str) -> Result<Vec<u8>, String> {
    let fonts = concat!(env!("CARGO_MANIFEST_DIR"), "/fonts");
    match (origin, path) {
        (Origin::Markdown, "chart.svg" | "img/my chart.svg") => Ok(CHART.as_bytes().to_vec()),
        (Origin::Markdown, "marker.svg") => Ok(CHART
            .replace("</svg>", "<!--\n%PMD:end\n-->\n</svg>")
            .into_bytes()),
        (Origin::Markdown, "dot.png") => Ok(b"\x89PNG\r\n\x1a\n".to_vec()),
        (Origin::Markdown, "notes.txt") => Ok(b"notes".to_vec()),
        (Origin::Style, path) => {
            std::fs::read(format!("{fonts}/{path}")).map_err(|e| e.to_string())
        }
        _ => Err("no such file".to_string()),
    }
}

fn compiled_with(markdown: &str, style: Option<&str>) -> Result<Compiled, Error> {
    let sources = Sources { style, load: &load };
    compile(markdown, &sources)
}

fn compiled(markdown: &str) -> Compiled {
    compiled_with(markdown, None).unwrap_or_else(|e| panic!("{e}"))
}

/// The section of the file after the marker `name`, without its last line end.
fn section<'a>(file: &'a str, name: &str) -> &'a str {
    let marker = format!("%PMD:{name}\n");
    let start = file
        .find(&marker)
        .unwrap_or_else(|| panic!("no {name} section"))
        + marker.len();
    let rest = &file[start..];
    match rest.find("\n%PMD:") {
        Some(end) if !rest.starts_with("%PMD:") => &rest[..end],
        _ => "",
    }
}

/// The body that the Markdown is compiled to.
fn body(markdown: &str) -> String {
    section(&compiled(markdown).text, "body").to_string()
}

/// The notes on the compiling of the Markdown, as `line: text`.
fn notes(markdown: &str) -> Vec<String> {
    let notes = compiled(markdown).notes;
    notes
        .iter()
        .map(|note| format!("{}: {}", note.line, note.text))
        .collect()
}

/// The ids of the assets of the file.
fn assets(file: &str) -> Vec<&str> {
    let markers = file
        .lines()
        .filter_map(|line| line.strip_prefix("%PMD:asset "));
    markers.filter_map(|args| args.split(' ').next()).collect()
}

/// The number of pages that the file is laid out on.
fn pages(file: &str) -> usize {
    let doc = pmd_parser::parse(file).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    pmd_layout::layout(&doc)
        .unwrap_or_else(|e| panic!("{e}"))
        .pages
        .len()
}

#[test]
fn the_loose_forms_of_markdown_are_written_in_the_one_form_of_pmd() {
    let cases = [
        ("Title\n=====\n\nPart\n----", "# Title\n\n## Part"),
        ("# Title #", "# Title"),
        ("_a_ __b__ ___c___ *d* **e**", "*a* **b** ***c*** *d* **e**"),
        ("a\nlazy\n> quote\nlazy", "a\nlazy\n\n> quote\n> lazy"),
        ("* a\n* b\n\n+ c\n- d", "- a\n- b\n\n* c\n\n- d"),
        ("- a\n    - b\n\n      c\n- d", "- a\n  - b\n\n    c\n- d"),
        ("- a\n\n  b\n- c", "- a\n\n  b\n\n- c"),
        ("3) a\n4) b", "3. a\n4. b"),
        ("    code\n\ntext", "```\ncode\n```\n\ntext"),
        ("~~~rust\nfn a() {}\n~~~", "```rust\nfn a() {}\n```"),
        ("***\n\n___", "---\n\n---"),
        ("a  \nb\\\nc", "a\\\nb\\\nc"),
        (
            "[a][r] [r] [b](<https://x.test/a b> 'title')\n\n[r]: https://x.test/r",
            "[a](https://x.test/r) [r](https://x.test/r) [b](https://x.test/a%20b \"title\")",
        ),
        ("<https://x.test> <a@x.test>", "<https://x.test> <a@x.test>"),
        (
            "a | b\n-|:-:\n1 | 2 | 3\n4",
            "| a | b |\n|---|:-:|\n| 1 | 2 |\n| 4 |  |",
        ),
        ("&copy; &amp; &#8212; AT&T", "© & — AT&T"),
        // An attribute block ends a heading as it does in PMD, and nothing
        // else in braces is one.
        (
            "# A {#top .wide lang=en}\n\nB {#b}\n===",
            "# A {#top .wide lang=en}\n\n# B {#b}",
        ),
        (
            "### GET /users/{id}\n\n# Set {a, b}\n\n# C \\{#c}",
            "### GET /users/\\{id}\n\n# Set \\{a, b}\n\n# C \\{#c}",
        ),
        (
            "> [!NOTE]\n> Mind it.\n\n> [!CAUTION]\n> Hot.",
            "::: note\nMind it.\n:::\n\n::: note {.caution}\nHot.\n:::",
        ),
    ];
    for (markdown, expected) in cases {
        assert_eq!(body(markdown), expected, "{markdown:?}");
    }
}

#[test]
fn text_that_pmd_would_read_as_markup_is_escaped() {
    let cases = [
        // A directive, a section marker and an attribute block mean nothing
        // in Markdown, and have to mean nothing in what is written.
        (
            ":::\n:: note\n:x[y] :page{of=a}",
            "\\:::\n\\:: note\n\\:x[y] \\:page{of=a}",
        ),
        ("%PMD:end", "\\%PMD:end"),
        ("| a |\n|---|\n| < |", "| a |\n|---|\n| < |"),
        (
            "\\# a\n\\- b\n1\\. c\n\\> d\n\\| e",
            "\\# a\n\\- b\n1\\. c\n\\> d\n\\| e",
        ),
        ("a\\*b\\* \\[c\\](d) \\`e\\`", "a\\*b\\* [c\\](d) \\`e\\`"),
        // What PMD has no syntax for is the text it is.
        ("$b$ H^2^O [^none]", "$b$ H^2^O [^none]"),
        ("- [ ] a\n- [x] b", "- [ ] a\n- [x] b"),
    ];
    for (markdown, expected) in cases {
        assert_eq!(body(markdown), expected, "{markdown:?}");
    }
}

#[test]
fn struck_text_is_written_between_two_tildes() {
    let cases = [
        ("Was ~~20~~ now ~15~.", "Was ~~20~~ now ~~15~~."),
        ("~~*a* and `b`~~", "~~*a* and `b`~~"),
        ("| a |\n|---|\n| ~~b~~ |", "| a |\n|---|\n| ~~b~~ |"),
        // A tilde that strikes nothing is text, and is written as text.
        ("a ~ b ~~~ c", r"a \~ b \~\~\~ c"),
        (r"about \~5 and ~~~~", r"about \~5 and \~\~\~\~"),
        // One tilde between two characters of a word strikes nothing for
        // the reader of the Markdown.
        ("H~2~O", r"H\~2\~O"),
    ];
    for (markdown, expected) in cases {
        assert_eq!(body(markdown), expected, "{markdown:?}");
        assert!(notes(markdown).is_empty(), "{markdown:?}");
    }
    // That reader lets two tildes open after a word and before punctuation,
    // where they open nothing in PMD.
    let stuck = compiled_with("a~~!b~~", None).unwrap_err();
    assert_eq!(stuck.line, Some(1));
    assert!(stuck.text.contains("struck text starts or ends"), "{stuck}");
}

#[test]
fn a_task_list_is_written_with_its_boxes() {
    let cases = [
        ("- [ ] a\n- [x] b\n- c", "- [ ] a\n- [x] b\n- c"),
        ("* [X] a", "- [x] a"),
        ("1. [ ] a\n2. [x] b", "1. [ ] a\n2. [x] b"),
        ("- [ ] a\n  - [x] b", "- [ ] a\n  - [x] b"),
        ("- [ ] a\n\n  b", "- [ ] a\n\n  b"),
        ("- [ ]", "- [ ]"),
        ("- [x]\n- a", "- [x]\n- a"),
        ("- [ ]\n  > a", "- [ ]\n  > a"),
        ("- [x] # a", "- [x] \\# a"),
        // A heading of the item, which the reader of the Markdown gives
        // the box of, is under the box.
        ("- [ ] a\n  ---", "- [ ]\n  ## a"),
        // Brackets that are no box are text, and stay text.
        ("- [-] a\n- [ ]b", "- [-] a\n- [ ]b"),
        (r"- \[ ] a", r"- \[ ] a"),
        ("-\n  [x] a", r"- \[x] a"),
    ];
    for (markdown, expected) in cases {
        assert_eq!(body(markdown), expected, "{markdown:?}");
        assert!(notes(markdown).is_empty(), "{markdown:?}");
    }
    // The brackets are the box, though a definition has their name, and
    // the definition is then one that nothing names.
    let named = "- [x] a\n\n[x]: https://a.example/";
    assert_eq!(body(named), "- [x] a");
    assert_eq!(notes(named).len(), 1, "{:?}", notes(named));
}

#[test]
fn an_address_in_the_text_is_written_as_a_link_and_noted() {
    // GitHub Flavored Markdown makes a link of an address that the text
    // holds as it is, and CommonMark and PMD read it as text.
    let markdown = "See https://a.example/b, www.a.example and me@a.example.\n\n| a |\n|---|\n| (http://a.example) |";
    assert_eq!(
        body(markdown),
        "See <https://a.example/b>, [www.a.example](http://www.a.example) and <me@a.example>.\n\n| a |\n|---|\n| (<http://a.example>) |"
    );
    assert_eq!(
        notes(markdown),
        [
            "1: the address `https://a.example/b` is written as a link",
            "1: the address `www.a.example` is written as a link",
            "1: the address `me@a.example` is written as a link",
            "5: the address `http://a.example` is written as a link"
        ]
    );
    // In emphasis and at the start of a line too. What is a link, code or
    // an address between `<` and `>` already is left as it is.
    let markdown = "*https://a.example* ~~me@a.example~~\nwww.a.example [https://b.example](https://c.example) `https://d.example` <https://e.example>";
    assert_eq!(
        body(markdown),
        "*<https://a.example>* ~~<me@a.example>~~\n[www.a.example](http://www.a.example) [https://b.example](https://c.example) `https://d.example` <https://e.example>"
    );
    assert_eq!(notes(markdown).len(), 3);
    // After a letter, a quote or a code span it is text, and so is one
    // with no period in its host.
    let markdown =
        "xhttps://a.example \"https://a.example\" `a`https://a.example http://localhost:3000";
    assert_eq!(body(markdown), markdown);
    assert_eq!(notes(markdown), [] as [&str; 0]);
    // Where the link could not be written, the address stays the text it
    // is: emphasis that touches a word cannot start with `<`.
    let markdown = "a*https://a.example*b";
    assert_eq!(body(markdown), markdown);
    assert_eq!(notes(markdown), [] as [&str; 0]);
}

#[test]
fn a_footnote_is_a_directive_that_its_reference_links_to() {
    let markdown =
        "Said[^1] and done[^a b].\n\n[^1]: By *whom*.\n\n    And when.\n\n[^a b]:\n    - a list";
    let expected = "Said[\\[1\\]](#fn-1) and done[\\[a b\\]](#fn-a-b).\n\n::: footnote {#fn-1}\n[1] By *whom*.\n\nAnd when.\n:::\n\n::: footnote {#fn-a-b}\n[a b]\n\n- a list\n:::";
    assert_eq!(body(markdown), expected);
    assert_eq!(pages(&compiled(markdown).text), 1);
}

#[test]
fn html_is_text_but_for_comments_and_line_breaks() {
    let markdown = "a<br>b <!-- c --> <b>d</b>\n\n<!-- e -->\n\n<div>\nf\n</div>";
    // A tag has a backslash before it, so that it is text in the file too.
    assert_eq!(
        body(markdown),
        "a\\\nb  \\<b>d\\</b>\n\n\\<div>\nf\n\\</div>"
    );
    assert_eq!(
        notes(markdown),
        [
            "1: a comment in HTML is left out",
            "1: HTML is kept as the text it is",
            "3: a comment in HTML is left out",
            "5: HTML is kept as the text it is"
        ]
    );
}

#[test]
fn a_code_block_with_no_closing_line_is_closed_and_noted() {
    let markdown = "> ```\n> a\n\nb\n\n```\nc\n```\n\n~~~~ sh\nd\n~~~\n\n";
    assert_eq!(
        body(markdown),
        "> ```\n> a\n> ```\n\nb\n\n```\nc\n```\n\n```sh\nd\n~~~\n\n```"
    );
    assert_eq!(
        notes(markdown),
        [
            "1: a code block with no closing line is closed after line 2",
            "10: a code block with no closing line is closed after line 13"
        ]
    );
}

#[test]
fn a_definition_that_is_left_out_is_noted() {
    // A link is written with its target, so no definition is in the body.
    let markdown = "See [the spec][SPEC] and [c  d][].\n\n[spec]: to:spec\n[Spec]: to:other\n[old]: to:old \"t\"\n[C D]:\n  to:c\n\n- [c d]: to:third\n  [spec]: to:fourth\n";
    assert_eq!(
        body(markdown),
        "See [the spec](to:spec) and [c  d](to:c).\n\n-"
    );
    assert_eq!(
        notes(markdown),
        [
            "4: a second definition of a name is left out",
            "5: a definition that no link and no image names is left out",
            "9: a second definition of a name is left out",
            "10: a second definition of a name is left out"
        ]
    );
    // With every definition named once, there is nothing to say.
    assert_eq!(
        notes("[a] and [x][B]\n\n[a]: to:a\n[b]: to:b"),
        [] as [&str; 0]
    );
}

#[test]
fn a_table_row_that_is_filled_or_cut_is_noted() {
    // A row is written with a cell for each column, as it is read.
    let markdown = "| Item | Qty | Price |\n|:--|--:|--:|\n| Paper | 2 |\n| Ink | 1 | 9.00 | extra |\n| Pens | 3 | 4.50 |\n";
    assert_eq!(
        body(markdown),
        "| Item | Qty | Price |\n|:--|--:|--:|\n| Paper | 2 |  |\n| Ink | 1 | 9.00 |\n| Pens | 3 | 4.50 |"
    );
    assert_eq!(
        notes(markdown),
        [
            "3: a table row with fewer cells than the table has columns is filled with empty cells",
            "4: a table row with more cells than the table has columns is cut: the cells that have no column are left out"
        ]
    );
    // A pipe that is text makes a cell more: the note is where it is.
    assert_eq!(
        notes("Type | Use\n--- | ---\n`a | b` | either\n`a \\| b` | either\n"),
        [
            "3: a table row with more cells than the table has columns is cut: the cells that have no column are left out"
        ]
    );
    // A delimiter row under a row of other cells makes no table.
    assert_eq!(notes("| a | b |\n|---|\n| 1 |\n"), [] as [&str; 0]);
}

#[test]
fn a_table_is_written_with_a_pipe_at_both_ends_of_every_row() {
    // The Markdown needs neither, and a document needs both.
    let markdown = "Item | Qty\n--- | --:\nPaper | 2\n| Ink | 1\nPens | 3 |\n";
    assert_eq!(
        body(markdown),
        "| Item | Qty |\n|---|--:|\n| Paper | 2 |\n| Ink | 1 |\n| Pens | 3 |"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
    // The reader has such a table at the start of a paragraph only. Under
    // other lines its rows are text, and are written to be read as text.
    let markdown = "Sizes:\nItem | Qty\n--- | --:\n";
    assert_eq!(body(markdown), "Sizes:\nItem | Qty\n\\--- | --:");
}

#[test]
fn the_front_matter_is_the_meta_section() {
    let markdown = "---\ntitle: \"On: colons\"\nauthors: [Ada, 'Charles B.']\nkeywords:\n  - one\n  - two\ndate: 2026-12-12\nlang: en\nCustom_Key: yes\n---\n\n# Not the title\n";
    let file = compiled(markdown).text;
    let expected = "title: On: colons\nauthor: Ada\nauthor: Charles B.\nkeyword: one\nkeyword: two\ndate: 2026-12-12\nlang: en\ncustom-key: yes";
    assert_eq!(section(&file, "meta"), expected);
    assert_eq!(section(&file, "body"), "# Not the title");
    assert_eq!(notes(markdown), [] as [&str; 0]);

    // An author under `author` and under `authors` is one author.
    let markdown = "---\ntitle: T\nauthor: Ada\nauthors: [Ada, Charles]\nkeyword: a\nkeywords: [b, a]\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: T\nauthor: Ada\nauthor: Charles\nkeyword: a\nkeyword: b"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);

    // Text on the lines under its key is one line, as YAML reads it after
    // `>`. Where YAML keeps a line end, a note says that it is a space.
    let markdown = "---\ntitle: T\ndescription: >\n  A long\n  \"text\": here.\nsummary: |- # kept\n  One\n  two\nabstract: >\n  One\n\n  two\nlang: en\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: T\ndescription: A long \"text\": here.\nsummary: One two\nabstract: One two\nlang: en"
    );
    let expected = [
        "6: the lines of `summary` are one line in its entry, with a space between them",
        "9: the lines of `abstract` are one line in its entry, with a space between them",
    ];
    assert_eq!(notes(markdown), expected);
    // A greater-than sign with text after it is a value as any other, and
    // text that is not there is no entry.
    let markdown = "---\ntitle: T\nnote: > 3\ndescription: >\nlang: en\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: T\nnote: > 3\nlang: en"
    );
    assert_eq!(
        notes(markdown),
        ["4: `description: ` is not a meta entry that PMD holds: it is left out"]
    );

    // What PMD would refuse is left out, and said.
    let markdown = "---\ndate: 12 December 2026\ntitle: A\ntitle: B\nnested:\n  key: value\n9lives: no\n---\ntext";
    assert_eq!(section(&compiled(markdown).text, "meta"), "title: A");
    let expected = [
        "2: `date: 12 December 2026` is not a meta entry that PMD holds: it is left out",
        "4: a file has one `title`: this one is left out",
        "6: this line of the front matter is not `key: value`: it is left out",
        "7: `9lives: no` is not a meta entry that PMD holds: it is left out",
    ];
    assert_eq!(notes(markdown), expected);
}

#[test]
fn a_dashes_block_is_the_front_matter_only_at_the_top() {
    // A `---` line in the middle of the file is not the front matter: read
    // as CommonMark itself reads it (here, a thematic break), not dropped
    // and not specially escaped.
    let markdown = "# Title\n\nIntro.\n\n---\n\nNote: finished\nStatus: draft\n\n---\n\nMore text.";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: Title");
    assert_eq!(
        section(&file, "body"),
        "# Title\n\nIntro.\n\n---\n\nNote: finished\nStatus: draft\n\n---\n\nMore text."
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);

    // At the top, it is still read as the front matter as before, and a
    // `---` later in the body is still its own thing, not swallowed into
    // the front matter the way pulldown-cmark's own metadata-block scan
    // would (it looks for the next bare `---` anywhere in the file, with
    // no idea that one might be meant to sit inside, or around, a fence).
    let markdown = "---\ntitle: Real\n---\n\n---\nNote: finished\n\n---\n\nAfter.\n";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: Real");
    assert_eq!(
        section(&file, "body"),
        "---\n\nNote: finished\n\n---\n\nAfter."
    );
}

#[test]
fn a_dashes_block_does_not_eat_a_fence_around_it() {
    // The exact bug class reported on #6: pulldown-cmark's own scan for a
    // YAML-style metadata block runs over the raw lines with no idea of
    // fenced code, so a `---` meant to sit right before a fence can have
    // its own fence's dashes line read as the metadata block's close,
    // consuming the opening fence delimiter and leaving the real fence
    // unmatched for everything after it. The front matter is now split off
    // by hand before CommonMark ever runs, and nowhere else does PMD ask
    // pulldown-cmark for a metadata block, so this can no longer happen.
    let markdown = "# Title\n\nPara.\n\n---\n```\n---\nfenced content\n```\n\nAfter.\n";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: Title");
    assert_eq!(
        section(&file, "body"),
        "# Title\n\nPara.\n\n---\n\n```\n---\nfenced content\n```\n\nAfter."
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
}

#[test]
fn a_definition_left_out_after_front_matter_is_noted_at_its_own_line() {
    // The front matter is split off before CommonMark runs, so a left-out
    // definition's offset lands in the body, not the whole file: the note's
    // line must add back the lines the front matter itself took, or it
    // points at the wrong line (here, 2 lines too early).
    let markdown =
        "---\ntitle: T\n---\nSee [the spec][spec].\n\n[spec]: to:spec\n[spec]: to:other\n";
    assert_eq!(body(markdown), "See [the spec](to:spec).");
    assert_eq!(
        notes(markdown),
        ["7: a second definition of a name is left out"]
    );
}

#[test]
fn a_dashes_block_at_the_top_needs_a_non_blank_line_and_a_close_to_be_front_matter() {
    // A `---` at the top of the file followed by a blank line is a
    // thematic break, not the start of front matter: front matter needs a
    // non-blank line right after the opening `---`, or the file's first
    // heading would be read as part of it and lost.
    let markdown = "---\n\n# Title\n\nText.\n\n---\n\nEnd.\n";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: Title");
    assert_eq!(
        section(&file, "body"),
        "---\n\n# Title\n\nText.\n\n---\n\nEnd."
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);

    // A `---` at the top of the file with no closing `---` anywhere in it
    // is also a thematic break, not front matter with no end swallowing
    // the rest of the file.
    let markdown = "---\n\n# Title\n\nImportant text.\n";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: Title");
    assert_eq!(section(&file, "body"), "---\n\n# Title\n\nImportant text.");
    assert_eq!(notes(markdown), [] as [&str; 0]);
}

#[test]
fn the_title_is_the_first_heading_if_the_front_matter_has_none() {
    let file = compiled("Intro.\n\n# The *first* heading\n\n# The second").text;
    assert_eq!(section(&file, "meta"), "title: The first heading");
    let file = compiled("No heading.").text;
    assert!(file.starts_with("%PMD-0.1\n%PMD:meta\n%PMD:body\nNo heading.\n%PMD:style\n"));
}

#[test]
fn an_image_in_a_file_is_embedded() {
    let markdown = "![A chart](chart.svg) ![Again](chart.svg \"title\")\n\n![Spaced](img/my%20chart.svg) ![](dot.png)";
    let file = compiled(markdown).text;
    let expected = "![A chart](asset:chart) ![Again](asset:chart \"title\")\n\n![Spaced](asset:my-chart) ![](asset:dot)";
    assert_eq!(section(&file, "body"), expected);
    assert_eq!(assets(&file), ["chart", "my-chart", "dot", "serif-regular"]);
    assert_eq!(
        section(&file, "asset chart image/svg+xml utf8"),
        CHART.trim_end()
    );
    assert_eq!(section(&file, "asset dot image/png base64"), "iVBORw0KGgo=");

    // One that is elsewhere is a link, and one that cannot be read is an error.
    let markdown = "text\n\n![Remote](https://x.test/a.png) ![](https://x.test/b.png)";
    assert_eq!(
        body(markdown),
        "text\n\n[Remote](https://x.test/a.png) <https://x.test/b.png>"
    );
    assert_eq!(notes(markdown).len(), 2);
    let missing = compiled_with("text\n\n![x](missing.png)", None).unwrap_err();
    assert_eq!(missing.to_string(), "3: image `missing.png`: no such file");
    let other = compiled_with("![x](notes.txt)", None).unwrap_err();
    assert_eq!(
        other.to_string(),
        "1: image `notes.txt` is not a PNG, JPEG or SVG image"
    );
}

#[test]
fn a_link_to_a_heading_gives_the_heading_its_id() {
    let markdown = "# Getting started\n\n## Getting started\n\n## Named {#here}\n\n## Unlinked\n\n[one](#getting-started) [two](#getting-started-1) [three](#here) [four](#nowhere) [five](other.md) [six](#)";
    let expected = "# Getting started {#getting-started}\n\n## Getting started {#getting-started-1}\n\n## Named {#here}\n\n## Unlinked\n\n[one](#getting-started) [two](#getting-started-1) [three](#here) four five six";
    assert_eq!(body(markdown), expected);
    let expected = [
        "9: the link to `#nowhere` is left as its text: no heading has that name",
        "9: the link to `other.md` is left as its text: a PMD file has nothing to resolve a relative link against",
        "9: the link to `#` is left as its text: no heading has that name",
    ];
    assert_eq!(notes(markdown), expected);
}

#[test]
fn the_built_in_style_has_the_faces_that_the_text_needs() {
    let faces = |markdown: &str| {
        let file = compiled(markdown).text;
        assert!(pages(&file) >= 1, "{markdown:?}");
        assets(&file).join(" ")
    };
    assert_eq!(faces("Plain text."), "serif-regular");
    assert_eq!(faces("Some *emphasis*."), "serif-regular serif-italic");
    assert_eq!(faces("# A heading"), "serif-regular serif-bold");
    assert_eq!(
        faces("# A *heading*"),
        "serif-regular serif-bold serif-bold-italic"
    );
    assert_eq!(
        faces("***Both***, `code`."),
        "serif-regular serif-bold-italic mono-regular"
    );
    assert_eq!(
        faces("| a |\n|---|\n| *b* |"),
        "serif-regular serif-italic serif-bold"
    );
    // Code is in the one face of its font, whatever is around it.
    assert_eq!(
        faces("# `a` and **`b`** and *`c`*\n\n    d"),
        "serif-regular serif-bold mono-regular"
    );
    // An image with the name of a face does not take its place.
    let file = compiled("![x](chart.svg)\n\n![y](dot.png)").text;
    assert_eq!(assets(&file), ["chart", "dot", "serif-regular"]);
}

#[test]
fn a_style_sheet_is_used_with_the_fonts_it_names() {
    let style = "/* url(not-this.ttf) */\n@font-face { font-family: \"Body\"; src: url(serif-regular.ttf); font-weight: 400; font-style: normal; }\n@font-face { font-family: \"Body\"; src: url(\"serif-bold.ttf\"); font-weight: 700; font-style: normal; }\nbody { font-family: \"Body\"; }\n";
    let file = compiled_with("# Title\n\nText.", Some(style)).unwrap().text;
    let expected = "/* url(not-this.ttf) */\n@font-face { font-family: \"Body\"; src: url(asset:serif-regular); font-weight: 400; font-style: normal; }\n@font-face { font-family: \"Body\"; src: url(asset:serif-bold); font-weight: 700; font-style: normal; }\nbody { font-family: \"Body\"; }";
    assert_eq!(section(&file, "style"), expected);
    assert_eq!(assets(&file), ["serif-regular", "serif-bold"]);
    assert_eq!(pages(&file), 1);

    let missing = compiled_with("Text.", Some("@font-face { src: url(none.ttf); }")).unwrap_err();
    assert!(missing.to_string().starts_with("`none.ttf`: "), "{missing}");
    let other = compiled_with("Text.", Some("@font-face { src: url(OFL.txt); }")).unwrap_err();
    assert_eq!(
        other.to_string(),
        "`OFL.txt` is not a TrueType or OpenType font"
    );
}

#[test]
fn what_markdown_says_in_another_way_is_written_in_the_way_of_pmd() {
    // A code block shows a section marker after a backslash.
    assert_eq!(
        body("text\n\n```\n%PMD:end\n\\%PMD:end\n```"),
        "text\n\n```\n\\%PMD:end\n\\\\%PMD:end\n```"
    );
    // An info string with a backtick keeps it, after tildes.
    let markdown = "text\n\n~~~ a `b`\nc\n~~~";
    assert_eq!(body(markdown), markdown);
    // A code span in a table cell holds a pipe.
    let markdown = "| a |\n|---|\n| `b\\|c` |";
    assert_eq!(body(markdown), markdown);
    assert!(notes(markdown).is_empty());
    // Emphasis that asterisks cannot say keeps its underscores, and the
    // other emphasis of the paragraph has them too.
    assert_eq!(
        body("_**a**b**c**_ and *a **b** c*"),
        "_**a**b**c**_ and _a **b** c_"
    );
    assert_eq!(body("*a **b** c* and __d__"), "*a **b** c* and **d**");
    // Emphasis, emphasis in strong text and strong text that touch.
    assert_eq!(body("*a*__*b*__**c**"), "_a**b**_**c**");
    assert_eq!(body("x*a*__*b*__**c**y"), "x*a*_**b**_**c**y");
    // A brace in a quoted value does not start the block of a heading.
    assert_eq!(
        body("## Sets {#sets k=\"a {b} c\"}\n\n## GET /users/{id} {.get}"),
        "## Sets {#sets k=\"a {b} c\"}\n\n## GET /users/\\{id} {.get}"
    );
    // A line of spaces in the code block of a list item.
    assert_eq!(
        body("- ```\n  a\n     \n  b\n  ```"),
        "- ```\n  a\n     \n  b\n  ```"
    );
}

#[test]
fn what_pmd_cannot_say_is_an_error_at_its_line() {
    let deep = format!("text\n\n{}a", "> ".repeat(33));
    let deep = compiled_with(&deep, None).unwrap_err();
    assert_eq!(deep.line, Some(3));
    assert!(deep.text.ends_with("[too-deep]"), "{deep}");
    // A code span with a backslash before a pipe in a table is the one
    // thing that is changed: the cell would read the backslash as the
    // pipe's own.
    let markdown = "| a |\n|---|\n| `b\\\\|c` |";
    assert_eq!(body(markdown), "| a |\n|---|\n| b\\\\\\|c |");
    assert_eq!(
        notes(markdown),
        ["3: a code span with `\\|` in a table cell is written as text"]
    );
}

#[test]
fn a_line_that_starts_as_a_marker_does_is_kept_out_of_the_text() {
    // An image that is text is embedded as bytes.
    let file = compiled("![x](marker.svg)").text;
    assert!(file.contains("%PMD:asset marker image/svg+xml base64\n"));
    assert_eq!(pages(&file), 1);
    // A style sheet has the line moved in.
    let style = "body { font-family: \"Body\"; }\n@font-face { font-family: \"Body\"; src: url(serif-regular.ttf); font-weight: 400; font-style: normal; }\n/*\n%PMD:end\n*/";
    let file = compiled_with("Text.", Some(style)).unwrap().text;
    assert!(section(&file, "style").ends_with("/*\n %PMD:end\n*/"));
    assert_eq!(pages(&file), 1);
}

#[test]
fn a_line_of_the_body_is_traced_to_its_line_of_the_markdown() {
    let markdown = "---\ntitle: T\n---\n\nOne\n=\n\n* a\n* b\n\n  c\n\n| h |\n|-|\n| d |\n";
    let compiled = compiled(markdown);
    let traced = |text: &str| {
        let line = compiled.text.lines().position(|line| line == text).unwrap() + 1;
        compiled.markdown_line(line)
    };
    assert_eq!(traced("# One"), Some(5));
    assert_eq!(traced("- a"), Some(8));
    assert_eq!(traced("  c"), Some(11));
    assert_eq!(traced("| d |"), Some(15));
    // The meta section and the style section come from no line.
    assert_eq!(traced("title: T"), None);
    assert_eq!(traced("%PMD:style"), None);
}

#[test]
fn line_ends_of_any_kind_are_read() {
    assert_eq!(
        body("# A\r\n\r\ntext\r\nmore\r\n\r\n    code\r\n"),
        "# A\n\ntext\nmore\n\n```\ncode\n```"
    );
    assert_eq!(body(""), "");
}

#[test]
fn the_specification_is_compiled_to_pages() {
    // Its code blocks show section markers.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/SPEC.md");
    let markdown = std::fs::read_to_string(path).unwrap();
    let compiled = compiled(&markdown);
    assert!(compiled.text.contains("\n```\n%PMD-0.1\n\\%PMD:meta\n"));
    assert!(pages(&compiled.text) > 5);
    assert_eq!(
        section(&compiled.text, "meta"),
        "title: Portable Markdown (PMD) 0.1"
    );
}

/// Markdown made of the pieces that mean something to either format.
fn scrambled(seed: &mut u64) -> String {
    const PIECES: &[&str] = &[
        "a",
        "b",
        "word",
        " ",
        " ",
        " ",
        "\n",
        "\n",
        "\n\n",
        "*",
        "**",
        "_",
        "__",
        "`",
        "```",
        "~~~",
        "[",
        "]",
        "(",
        ")",
        "![",
        "](x.test)",
        "](https://x.test)",
        "](#a)",
        "[^1]",
        "[^1]: ",
        "!",
        ":",
        "::",
        ":::",
        ":note[",
        "{#a}",
        "{",
        "}",
        "|",
        "|-|",
        "\\",
        "#",
        "# ",
        "## ",
        "> ",
        "- ",
        "+ ",
        "* ",
        "1. ",
        "12) ",
        "-",
        "---",
        "===",
        "%PMD:",
        "%PMD:end",
        "<b>",
        "<!--",
        "-->",
        "<br>",
        "&amp;",
        "    ",
        "  ",
        "\t",
        "é",
        "\u{a0}",
        "<",
        "^",
        "=",
        "\"",
        ".",
        "[!NOTE]",
        "<https://x.test>",
        "$",
    ];
    let mut roll = |sides: usize| {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % sides as u64) as usize
    };
    let count = 1 + roll(40);
    (0..count).map(|_| PIECES[roll(PIECES.len())]).collect()
}

#[test]
fn any_markdown_is_compiled_or_refused_for_a_reason() {
    let mut seed = 0x2545_f491_4f6c_dd1d;
    let (mut compiled, mut refused) = (0, 0);
    for round in 0..1500 {
        let markdown = scrambled(&mut seed);
        match compiled_with(&markdown, None) {
            // The compiler checks what it gives: here that is checked again.
            Ok(done) => {
                let doc = pmd_parser::parse(&done.text)
                    .unwrap_or_else(|e| panic!("round {round}: {e}\n{markdown}"));
                assert_eq!(pmd_parser::check(&doc), [], "round {round}:\n{markdown}");
                compiled += 1;
            }
            Err(error) => {
                let known = ["emphasis is nested", "[duplicate-id]", "image `"];
                let reason = known.iter().any(|known| error.text.contains(known));
                assert!(
                    reason && error.line.is_some(),
                    "round {round}: {error}\n{markdown}"
                );
                refused += 1;
            }
        }
    }
    assert!(compiled > 1200, "{compiled} compiled, {refused} refused");
}
