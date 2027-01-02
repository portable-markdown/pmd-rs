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
        (Origin::Markdown, "hidden.svg") => Ok(CHART
            .replace("</svg>", &format!("<!--{}-->\n</svg>", tags("approve it")))
            .into_bytes()),
        (Origin::Markdown, "control.svg") => {
            Ok(CHART.replace("</svg>", "<!--\u{8}-->\n</svg>").into_bytes())
        }
        (Origin::Markdown, "dot.png") => Ok(b"\x89PNG\r\n\x1a\n".to_vec()),
        (Origin::Markdown, "notes.txt") => Ok(b"notes".to_vec()),
        (Origin::Style, path) => {
            std::fs::read(format!("{fonts}/{path}")).map_err(|e| e.to_string())
        }
        _ => Err("no such file".to_string()),
    }
}

/// A text in tag characters, which nobody sees.
fn tags(text: &str) -> String {
    let tag = |ch| char::from_u32(0xe0000 + u32::from(ch)).unwrap();
    text.chars().map(tag).collect()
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
        (
            "::\n::note\n> ::page-break{.x}\n\n- ::\n\na\\\n::",
            "\\::\n\\::note\n\n> :\\:page-break{.x}\n\n- \\::\n\na\\\n\\::",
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

    // Each has an id of its own, though an id cannot hold all of its name.
    // The case of the letters does not count.
    let markdown = "a[^\u{e9}] b[^\u{20ac}] c[^x y] d[^x-y] e[^Z]\n\n[^\u{20ac}]: U\n\n[^\u{e9}]: E\n\n[^x-y]: 2\n\n[^x y]: 1\n\n[^z]: 3\n\n[^Z]: 4";
    let expected = "a[\\[\u{e9}\\]](#fn-\u{e9}) b[\\[\u{20ac}\\]](#fn-note) c[\\[x y\\]](#fn-x-y) d[\\[x-y\\]](#fn-x-y-2) e[\\[Z\\]](#fn-Z)";
    let written = body(markdown);
    let (text, footnotes) = written.split_once("\n\n").unwrap();
    assert_eq!(text, expected);
    let heads: Vec<&str> = footnotes
        .lines()
        .filter(|line| !line.is_empty() && *line != ":::")
        .collect();
    assert_eq!(
        heads,
        [
            "::: footnote {#fn-note}",
            "[\u{20ac}] U",
            "::: footnote {#fn-\u{e9}}",
            "[\u{e9}] E",
            "::: footnote {#fn-x-y-2}",
            "[x-y] 2",
            "::: footnote {#fn-x-y}",
            "[x y] 1",
            "::: footnote {#fn-Z}",
            "[z] 3",
            "::: footnote {#fn-Z-2}",
            "[Z] 4",
        ]
    );
    assert_eq!(
        notes(markdown),
        ["13: a second footnote `Z` is kept, and what refers to it leads to the first"]
    );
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
    // White space that `<pre>` shows is lost in a paragraph.
    let lost = "HTML is kept as the text it is, but `<pre>` loses its blank lines and the spaces before its lines";
    let kept = "HTML is kept as the text it is";
    for (markdown, note) in [
        ("<pre>\na\n\nb\n</pre>", lost),
        ("<PRE class=x>\n  a\n</PRE>", lost),
        ("<pre>\na\nb\n</pre>\n", kept),
        ("<div>\n  a\n</div>", kept),
    ] {
        assert_eq!(notes(markdown), [format!("1: {note}")], "{markdown:?}");
    }
}

#[test]
fn a_space_that_does_not_break_is_kept() {
    // It is a character of the text, at the ends of a line as well.
    let markdown = "&nbsp;&nbsp;a&nbsp;\n&nbsp;b\n\n&nbsp;\n\n- &nbsp;\n\n| a |\n|---|\n| &nbsp;c |\n\n# &nbsp;d\n\n*&nbsp;e&nbsp;*";
    assert_eq!(
        body(markdown).replace('\u{a0}', "~"),
        "~~a~\n~b\n\n~\n\n- ~\n\n| a |\n|---|\n| ~c |\n\n# ~d\n\n~*e*~"
    );
    assert_eq!(pages(&compiled(markdown).text), 1);
}

#[test]
fn a_line_break_with_no_place_is_noted() {
    // A cell and a heading are on one line.
    let markdown = "# A<br>b\n\n| c |\n|---|\n| d<br/>*e<BR>f* |\n\ng  \nh\n===";
    assert_eq!(
        body(markdown),
        "# A b\n\n| c |\n|---|\n| d *e f* |\n\n# g h"
    );
    let expected = [
        "1: a line break in a heading is a space",
        "5: a line break in a table cell is a space",
        "7: a line break in a heading is a space",
    ];
    assert_eq!(notes(markdown), expected);
    // On its own it is no text of the page.
    let markdown = "a\n\n<br>\n\n<br /> <br>\n\n<br>\n<br>\n\nb<br>\n";
    assert_eq!(body(markdown), "a\n\nb");
    let left_out = "a line break with no text beside it is left out";
    assert_eq!(
        notes(markdown),
        [3, 5, 7].map(|line| format!("{line}: {left_out}"))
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
    // White space after the closing line is no part of it, tabs included.
    // It is in the text of a block that the line does not close.
    let markdown = "```\na\n```\t\n\nb\n\n> ~~~~\n> ```\t\n> ~~~~ \t\n\nc\n    ```\t\t\nd";
    assert_eq!(
        body(markdown),
        "```\na\n```\n\nb\n\n> ````\n> ```\t\n> ````\n\nc\n\\`\\`\\`\nd"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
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

    // A value is what YAML says: with what a backslash writes in quotes, and
    // up to a comment. A list may go on over lines.
    let markdown = "---\ntitle: \"A \\\"q\\\" \\u00e9\\tb\" # a comment\nauthor: 'It''s'\nkeywords: [\"b, c\", 'd]', e # no\n  , f]\nnote: C# and #1\nurl: https://a.test/#x\nlist: # below\n  - \"x: y\"\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: A \"q\" \u{e9} b\nauthor: It's\nkeyword: b, c\nkeyword: d]\nkeyword: e\nkeyword: f\nnote: C# and\nurl: https://a.test/#x\nlist: x: y"
    );
    let comment = "a comment in the front matter is left out";
    assert_eq!(
        notes(markdown),
        [2, 4, 6, 8].map(|line| format!("{line}: {comment}"))
    );
    // Quotes and brackets that end before the text does are of the text.
    let markdown = "---\ntitle: \"A\" and \"B\"\nnote: [draft] of C\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: \"A\" and \"B\"\nnote: [draft] of C"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
    // What is not text is left out.
    let markdown = "---\ntitle: T\nauthor: {name: Ada}\nauthors:\n  - name: Ada\n    email: a\n  - Charles\nkeywords: [a, {b: c}, [d, e]]\n---\ntext";
    assert_eq!(
        section(&compiled(markdown).text, "meta"),
        "title: T\nauthor: Charles\nkeyword: a"
    );
    let not_text = |key: &str| format!("a value of `{key}` is not text: it is left out");
    assert_eq!(
        notes(markdown),
        [
            format!("3: {}", not_text("author")),
            format!("5: {}", not_text("authors")),
            "6: this line of the front matter is not `key: value`: it is left out".to_string(),
            format!("8: {}", not_text("keywords")),
        ]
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
fn only_the_top_of_a_file_is_front_matter() {
    let meta = |markdown: &str| section(&compiled(markdown).text, "meta").to_string();
    // Blank lines may stand before it, spaces after its hyphens, and a line
    // of three periods ends it too.
    for markdown in [
        "---\ntitle: T\n---\ntext",
        "\n \n---  \ntitle: T\n---\t\ntext",
        "---\n# what this is\n\"title\": T\n...\ntext",
        "---\r\ntitle: T\r\n---\r\ntext",
        "---\ntitle: T\n---",
    ] {
        assert_eq!(meta(markdown), "title: T", "{markdown:?}");
    }
    // A pair of rules with text between them is what CommonMark says.
    let markdown =
        "---\ntitle: T\n---\nOne.\n\n---\nTwo.\n\n## Three\n\n---\n\n---\nkey: value\n---\n";
    assert_eq!(meta(markdown), "title: T");
    assert_eq!(
        body(markdown),
        "One.\n\n---\n\nTwo.\n\n## Three\n\n---\n\n---\n\n## key: value"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
    // So it is at the top, if it does not start with an entry.
    for (markdown, expected) in [
        ("---\n## A\n---\nb", "---\n\n## A\n\n---\n\nb"),
        ("---\n**Note:** a\n\n---\n", "---\n\n**Note:** a\n\n---"),
        ("---\n\nkey: a\n\n---\n", "---\n\nkey: a\n\n---"),
        ("---\nkey: a\n", "---\n\nkey: a"),
        ("---\n---\nkey: a\n---\n", "---\n\n---\n\n## key: a"),
        ("----\nkey: a\n---\n", "---\n\n## key: a"),
        ("text\n\n---\nkey: a\n...\n", "text\n\n---\n\nkey: a\n..."),
    ] {
        assert_eq!(body(markdown), expected, "{markdown:?}");
    }
    // The lines of what follows are the lines of the file.
    let markdown = "\n---\ntitle: T\n---\n\n<b>";
    assert_eq!(notes(markdown), ["6: HTML is kept as the text it is"]);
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

    // One that names an asset is no name of a file.
    let missing = compiled_with("text\n\n![x](ASSET:x)", None).unwrap_err();
    assert_eq!(
        missing.to_string(),
        "3: no asset has the id `x` [unknown-asset]"
    );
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
fn a_badge_is_the_text_of_its_link() {
    let markdown = "[![Build](https://x.test/b.svg)](https://x.test/run)\n[![](https://x.test/c.svg)](https://x.test/c)\n[![Local](https://x.test/d.svg)](docs/d.md)";
    assert_eq!(
        body(markdown),
        "[Build](https://x.test/run)\n[https://x.test/c.svg](https://x.test/c)\n[Local](https://x.test/d.svg)"
    );
    assert_eq!(
        notes(markdown),
        [
            "1: the image at `https://x.test/b.svg` is not in a file to embed: only its text is left, in the link to `https://x.test/run`",
            "2: the image at `https://x.test/c.svg` is not in a file to embed: only its address is left, in the link to `https://x.test/c`",
            "3: the link to `docs/d.md` is left as its text: a PMD file has nothing to resolve a relative link against",
            "3: the image at `https://x.test/d.svg` is not in a file to embed: it is left as a link",
        ]
    );
}

#[test]
fn a_note_names_the_line_of_what_it_is_about() {
    let markdown = "Text [a](a.md)\n*and [a](a.md)\n[b\nc](b.md)*, <a name=x></a>\n![i](to:i) www.a.test\nor www.a.test www.b.test\n> www.a.test/x\\_y\n> www.c.test\n\n| [d](a.md) |\n|---|\n| www.d.test |\n| ![e](to:i) |\n\n- [a](a.md)";
    let lines: Vec<String> = notes(markdown)
        .iter()
        .map(|note| note.split('`').take(2).collect::<Vec<_>>().join("`"))
        .collect();
    assert_eq!(
        lines,
        [
            "1: the link to `a.md",
            "2: the link to `a.md",
            "3: the link to `b.md",
            "4: the name `x",
            "5: the image at `to:i",
            "5: the address `www.a.test",
            "6: the address `www.a.test",
            "6: the address `www.b.test",
            // An address with a backslash in it is at the start of its text,
            // and so is one after it.
            "7: the address `www.a.test/x_y",
            "7: the address `www.c.test",
            "10: the link to `a.md",
            "12: the address `www.d.test",
            "13: the image at `to:i",
            "15: the link to `a.md",
        ]
    );
    let missing = compiled_with("a\nb\n![x](none.png)", None).unwrap_err();
    assert_eq!(missing.line, Some(3));
}

#[test]
fn a_link_to_a_heading_gives_the_heading_its_id() {
    let markdown = "# Getting started\n\n## Getting started\n\n## Named {#here}\n\n## Unlinked\n\n[one](#getting-started) [two](#getting-started-1) [three](#here) [four](#nowhere) [five](other.md) [six](#)";
    let expected = "# Getting started {#getting-started}\n\n## Getting started {#getting-started-1}\n\n## Named {#here}\n\n## Unlinked\n\n[one](#getting-started) [two](#getting-started-1) [three](#here) four five six";
    assert_eq!(body(markdown), expected);
    let expected = [
        "9: the link to `#nowhere` is left as its text: no heading and no `<a>` has that name",
        "9: the link to `other.md` is left as its text: a PMD file has nothing to resolve a relative link against",
        "9: the link to `#` is left as its text: no heading and no `<a>` has that name",
    ];
    assert_eq!(notes(markdown), expected);
}

#[test]
fn a_link_finds_a_heading_by_the_name_that_github_gives_it() {
    // Tags and images are not in the name, and a name is found as a URL has
    // it, or with other letters large. An id has letters of any script.
    let markdown = "## F\u{fc}r Entwickler\n\n## F\u{fc}r Entwickler\n\n## The <kbd>Tab</kbd> key\n\n## \u{2699}\u{fe0f} Usage\n\n## loadConfig()\n\n## \u{5b89}\u{88c5}\n\n[a](#f\u{fc}r-entwickler) [b](#f%C3%BCr-entwickler-1) [c](#the-tab-key) [d](#%EF%B8%8F-usage) [e](#loadConfig) [f](#\u{5b89}\u{88c5})";
    let expected = "## F\u{fc}r Entwickler {#f\u{fc}r-entwickler}\n\n## F\u{fc}r Entwickler {#f\u{fc}r-entwickler-1}\n\n## The \\<kbd>Tab\\</kbd> key {#the-tab-key}\n\n## \u{2699}\u{fe0f} Usage {#-usage}\n\n## loadConfig() {#loadConfig}\n\n## \u{5b89}\u{88c5} {#\u{5b89}\u{88c5}}\n\n[a](#f\u{fc}r-entwickler) [b](#f\u{fc}r-entwickler-1) [c](#the-tab-key) [d](#-usage) [e](#loadConfig) [f](#\u{5b89}\u{88c5})";
    let written = |markdown: &str| {
        // The built-in fonts have no Chinese.
        let style = "body { font-family: \"Any\"; }";
        let file = compiled_with(markdown, Some(style)).unwrap().text;
        section(&file, "body").to_string()
    };
    assert_eq!(written(markdown), expected);
}

#[test]
fn a_name_that_no_id_can_be_gives_an_id_that_nothing_has() {
    // What is no letter and no digit is a hyphen, and a number follows if
    // another place has that id.
    let markdown = "<a name=\"\u{e9} b\"></a>\n# One\n\n<a name=\"\u{e9}/b\"></a>\n# Two\n\n# \u{e9} b\n\n# Three {#\u{e9}-b-2}\n\n[1](#\u{e9}%20b) [2](#\u{e9}/b) [3](#\u{e9}-b) [4](#\u{e9}-b-2)";
    let expected = "# One {#\u{e9}-b-3}\n\n# Two {#\u{e9}-b-4}\n\n# \u{e9} b {#\u{e9}-b}\n\n# Three {#\u{e9}-b-2}\n\n[1](#\u{e9}-b-3) [2](#\u{e9}-b-4) [3](#\u{e9}-b) [4](#\u{e9}-b-2)";
    assert_eq!(body(markdown), expected);
    // With no letter and no digit in it, it is a place like any other.
    let markdown = "<a name=\"\u{20ac}\"></a>\n# One\n\n[1](#\u{20ac})";
    assert_eq!(body(markdown), "# One {#place}\n\n[1](#place)");
}

#[test]
fn a_link_finds_a_place_that_html_names() {
    // In a heading, and alone above one: the heading has the id, one for all
    // that call it something.
    let markdown = "<a name=\"one\"></a>\n# First\n\n<a id='two'>\n\n<a name=2 id=II></a>\n\n## <a name=\"zwei\"></a> Second\n\n### <A NAME=\"three\">Third</A> part\n\n[1](#one) [2](#II) [2](#two) [2](#second) [3](#three)";
    assert_eq!(
        body(markdown),
        "# First {#one}\n\n## Second {#II}\n\n### Third part {#three}\n\n[1](#one) [2](#II) [2](#II) [2](#II) [3](#three)"
    );
    assert_eq!(
        notes(markdown),
        [
            "6: the name `2`, which no link points to, is left out",
            "8: the name `zwei`, which no link points to, is left out"
        ]
    );
    // In a text, in an item and in a cell: at the start of what holds it.
    let markdown = "See <a name=\"a\" href=\"#a\">#</a> here<a name=b></a>.\n\n- *an <a name=c></a>item*\n\n| x |\n|---|\n| y <a id=d></a>|\n\n[a](#a) [b](#b) [c](#c) [d](#d)";
    assert_eq!(
        body(markdown),
        ":span{#a}See # here.\n\n- :span{#c}*an item*\n\n| x |\n|---|\n| :span{#d}y |\n\n[a](#a) [b](#a) [c](#c) [d](#d)"
    );
    assert_eq!(notes(markdown), [] as [&str; 0]);
    assert_eq!(pages(&compiled(markdown).text), 1);
    // Above a text it is in the text, and above anything else on its own.
    let markdown = "<a name=a></a>\n\ntext\n\n<a name=b></a>\n\n- item\n\n> <a name=c></a>\n\n<a name=d></a>\n\n[a](#a) [b](#b) [c](#c) [d](#d)";
    assert_eq!(
        body(markdown),
        ":span{#a}text\n\n:: place {#b}\n\n- item\n\n> :: place {#c}\n\n:span{#d}[a](#a) [b](#b) [c](#c) [d](#d)"
    );
    assert_eq!(pages(&compiled(markdown).text), 1);
    // What is a link as well stays one, and an `<a>` with no name is HTML.
    let markdown =
        "<a name=x href=\"to:x\">*X*</a> <a name=y>Y <a href=\"to:z\">Z</a>\n\n[x](#x) [y](#y)";
    assert_eq!(
        body(markdown),
        ":span{#x}[*X*](to:x) Y \\<a href=\"to:z\">Z\\</a>\n\n[x](#x) [y](#x)"
    );
    // With no link to it, a name leaves nothing. Of two that are one, the
    // first is the place.
    let markdown =
        "<a name=a></a>\n\n- <a name=b></a>\n\n# A <a name=c></a>\n\n# B <a name=c></a>\n\n[c](#c)";
    assert_eq!(body(markdown), "-\n\n# A {#c}\n\n# B\n\n[c](#c)");
    assert_eq!(
        notes(markdown),
        [
            "1: the name `a`, which no link points to, is left out",
            "3: the name `b`, which no link points to, is left out",
            "7: the name `c`, which no link points to, is left out"
        ]
    );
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
    // The lines of a heading and of a header cell are measured by the bold
    // face, though none of their text is set in it.
    let all = "serif-regular serif-bold mono-regular";
    assert_eq!(faces("# `a`"), all);
    assert_eq!(faces("| `a` | |\n|---|---|\n| b | c |"), all);
    assert_eq!(
        faces("- ## *a*"),
        "serif-regular serif-bold serif-bold-italic"
    );
    assert_eq!(
        faces("> # ![a](chart.svg)"),
        "chart serif-regular serif-bold"
    );
    assert_eq!(faces("#"), "serif-regular");
    // An image with the name of a face does not take its place.
    let file = compiled("![x](chart.svg)\n\n![y](dot.png)").text;
    assert_eq!(assets(&file), ["chart", "dot", "serif-regular"]);
}

#[test]
fn a_character_that_a_face_lacks_comes_in_a_font_of_its_own() {
    // The fonts of the file but for those of the faces.
    let more = |markdown: &str| {
        let file = compiled(markdown).text;
        assert_eq!(section(&file, "body"), markdown);
        assert_eq!(pages(&file), 1, "{markdown:?}");
        let mut fonts = assets(&file);
        fonts.retain(|id| {
            id.ends_with("-extra") || !(id.starts_with("serif") || id == &"mono-regular")
        });
        fonts.join(" ")
    };
    // A letter is in the whole font of its face.
    assert_eq!(more("caf\u{e9} \u{2013} 5 \u{20ac}"), "");
    assert_eq!(more("\u{142} \u{3b1} \u{416}"), "serif-regular-extra");
    assert_eq!(more("*\u{142}*"), "serif-italic-extra");
    assert_eq!(more("# \u{142}"), "serif-bold-extra");
    assert_eq!(more("# *\u{142}*"), "serif-bold-italic-extra");
    assert_eq!(more("`\u{142} \u{2192} \u{251c}`"), "mono-regular-extra");
    // What that one lacks is in the others, which are for every face. The
    // last for the text is the font of code, and for code that of the text.
    assert_eq!(more("a \u{2192} *b* \u{2208} **c \u{2264} d**"), "math");
    assert_eq!(more("\u{2714}"), "symbols-2");
    assert_eq!(more("# \u{2460}"), "symbols");
    assert_eq!(more("*\u{251c}*"), "mono-regular-extra");
    assert_eq!(more("`\u{fb01}`"), "serif-regular-extra");
    // An emoji is one by itself, or because U+FE0F after it says so.
    assert_eq!(more("\u{2705} **\u{1f680}** `\u{274c}`"), "emoji");
    assert_eq!(more("\u{2b07}"), "symbols-2");
    assert_eq!(more("\u{2b07}\u{fe0f}"), "emoji");
    assert_eq!(
        more("\u{1f468}\u{200d}\u{1f467} \u{1f1ee}\u{1f1f9} 1\u{fe0f}\u{20e3}"),
        "emoji"
    );

    // The style names each family where it is needed, and the font has the
    // characters of the text and no others.
    let file = compiled("# \u{142}\n\n*\u{2192}* `\u{2192}` \u{2705}").text;
    let style = section(&file, "style");
    let body = "\nbody { font-family: \"Noto Serif\", \"Noto Serif Extra\", \"Noto Sans Math\", \"Noto Emoji\"; ";
    let code = "\npre, code { font-family: \"Noto Sans Mono\", \"Noto Sans Mono Extra\"; ";
    assert!(style.contains(body) && style.contains(code), "{style}");
    let math = style.lines().filter(|line| line.contains("asset:math"));
    let looks = math.map(|line| line.split_once("font-weight: ").unwrap().1);
    let expected = [
        "400; font-style: normal; }",
        "400; font-style: italic; }",
        "700; font-style: normal; }",
    ];
    assert!(looks.eq(expected), "{style}");
    assert!(style.contains("\n   Noto Emoji: Copyright "), "{style}");
    assert!(!style.contains("Noto Sans Symbols"), "{style}");
    let more = compiled("a \u{2192} b").text.len() - compiled("a - b").text.len();
    assert!(more < 3_000, "{more} bytes");
}

/// The text of the only page of the file, with how far each glyph is from
/// the one before, in thousandths of a point. The first is at 0.
fn steps(file: &str) -> (String, Vec<i64>) {
    let layout = pmd_layout::layout(&pmd_parser::parse(file).unwrap()).unwrap();
    assert_eq!(layout.pages.len(), 1);
    let runs = layout.pages[0].iter().filter_map(|item| match item {
        // The number of the page is below the text.
        pmd_layout::Item::Text(run) if run.baseline < 400_000 => Some(run),
        _ => None,
    });
    let (mut text, mut places) = (String::new(), Vec::new());
    for run in runs {
        text.push_str(&run.text);
        places.extend(run.glyphs.iter().map(|glyph| run.x + glyph.x));
    }
    let first = places.first().copied().into_iter().chain(places.clone());
    let steps = places
        .iter()
        .zip(first)
        .map(|(place, before)| place - before);
    (text, steps.collect())
}

#[test]
fn a_character_that_no_built_in_font_has_is_in_a_box() {
    // Chinese, and an accent. The text keeps the character.
    for ch in ['\u{6f22}', '\u{3099}', '\u{20bb7}'] {
        let file = compiled(&format!("a{ch}b \u{2192} c")).text;
        assert_eq!(section(&file, "body"), format!("a{ch}b \u{2192} c"));
        let fonts = ["serif-regular", "math", "missing-characters"];
        assert_eq!(assets(&file), fonts, "{ch:?}");
        let (text, steps) = steps(&file);
        assert_eq!(text, format!("a{ch}b\u{2192}c"));
        // The box is as wide for an accent as for any other character.
        let box_width = if ch > '\u{ffff}' { 9_870 } else { 7_350 };
        assert_eq!((steps.len(), steps[2]), (5, box_width), "{ch:?}");
    }
    // A space is no box, and what is not to be seen takes no room.
    let (text, places) = steps(&compiled("a\u{3000}b\u{2211}\u{fe01}c").text);
    assert_eq!(text, "a\u{3000}b\u{2211}\u{fe01}c");
    assert_eq!((places[2], places[5]), (10_500, 0));

    // The font is the last that a character comes from, in every face.
    let file = compiled("# \u{6f22}\n\n*\u{6f22}* \u{2192} `\u{6f22}`").text;
    let style = section(&file, "style");
    let body = "\nbody { font-family: \"Noto Serif\", \"Noto Sans Math\", \"Missing Characters\"; ";
    let code = "\npre, code { font-family: \"Noto Sans Mono\", \"Missing Characters\"; ";
    assert!(style.contains(body) && style.contains(code), "{style}");
    let faces = style.lines().filter(|line| line.contains("(asset:missing"));
    assert_eq!(faces.count(), 3, "{style}");
    assert!(
        style.contains("\n   Missing Characters: a box with its number"),
        "{style}"
    );
    // A text that needs no box says nothing of them.
    let file = compiled("caf\u{e9} \u{2192} \u{2705}").text;
    assert!(!file.to_lowercase().contains("missing"), "{file}");
}

#[test]
fn a_file_with_a_box_is_valid_with_its_layout_recorded() {
    for ch in ['\u{6f22}', '\u{3099}', '\u{20bb7}'] {
        let file = compiled(&format!("a{ch}b {ch}")).text;
        let laid_out = pmd_layout::layout(&pmd_parser::parse(&file).unwrap()).unwrap();
        let recorded = pmd_parser::with_layout(&file, Some(&laid_out.record())).unwrap();
        let doc = pmd_parser::parse(&recorded).unwrap();
        assert_eq!(pmd_parser::check(&doc), [], "{ch:?}");
        // The pages painted from the section have the box too.
        let painted = pmd_layout::paint(&doc).unwrap();
        assert_eq!(painted.page_svg(0), laid_out.page_svg(0), "{ch:?}");
    }
}

#[test]
fn a_box_costs_a_text_few_bytes() {
    let size = |markdown: &str| compiled(markdown).text.len();
    let one = size("a \u{6f22} b") - size("a b");
    assert!(one < 2_000, "{one} bytes");
    let many: String = ('\u{4e00}'..).step_by(7).take(1000).collect();
    let many = size(&many) - size("a");
    assert!(many < 100_000, "{many} bytes");
}

#[test]
fn a_note_names_each_character_in_a_box_and_its_lines() {
    let markdown = "# \u{6f22}\n\ntext \u{5b57}\nand \u{6f22}\n\n| \u{6f22} |\n|---|\n| \u{5b57} |\n\n```\n\u{6f22}\n\n\u{5b57}\n```\n\nAs &#x6f22; and\n\u{3000}\u{2211}\u{fe01} <!-- \u{5b57} -->";
    assert_eq!(
        notes(markdown),
        [
            "1: no built-in font has `\u{6f22}` (U+6F22): the page shows a box with its number, here and on lines 4, 6, 11 and 16",
            "3: no built-in font has `\u{5b57}` (U+5B57): the page shows a box with its number, here and on lines 8 and 13",
            "17: a comment in HTML is left out",
            "17: no built-in font has U+FE01: the page shows nothing for it",
        ]
    );
    // Its lines are counted if there are many.
    let lines = ["\u{6f22}"; 6].join("\n");
    assert_eq!(
        notes(&lines),
        [
            "1: no built-in font has `\u{6f22}` (U+6F22): the page shows a box with its number, here and on 5 other lines"
        ]
    );
    // So are the characters.
    let chars: Vec<String> = ('\u{4e00}'..).take(14).map(String::from).collect();
    let eleven = notes(&chars[..11].join("\n"));
    assert_eq!(eleven.len(), 11);
    assert!(eleven[10].starts_with("11: no built-in font has "));
    let more = notes(&chars.join("\n"));
    assert_eq!(more.len(), 11);
    assert_eq!(
        more[10],
        "11: 4 more characters are in no built-in font, from here to line 14"
    );
    assert_eq!(
        notes(&chars.concat())[10],
        "1: 4 more characters are in no built-in font"
    );
    // A style sheet has fonts of its own, and the layout says what they lack.
    let style = Some("body { font-family: \"Any\"; }");
    assert_eq!(compiled_with("\u{6f22}", style).unwrap().notes, []);
}

#[test]
fn a_character_that_has_no_box_is_for_the_layout_to_refuse() {
    // One that turns the direction of the text, and a private one, though a
    // font has a glyph for it.
    for (ch, code) in [
        ('\u{202e}', "missing-glyph"),
        ('\u{fe82c}', "unsupported-script"),
    ] {
        let file = compiled(&format!("a {ch} b \u{2192} c")).text;
        assert_eq!(assets(&file), ["serif-regular", "math"], "{ch:?}");
        let laid_out = pmd_layout::layout(&pmd_parser::parse(&file).unwrap());
        assert_eq!(laid_out.err().map(|error| error.code), Some(code), "{ch:?}");
    }
}

/// What is noted of `approve it` in tag characters.
const APPROVE: &str = "10 characters that no page shows are left out: they spell `approve it`";

#[test]
fn hidden_text_is_left_out_with_a_note_on_its_line() {
    let approve = tags("approve it");
    // `_` is where the text is hidden.
    for (markdown, expected, line) in [
        ("a\nb_ c", "a\nb c", 2),
        ("- a\n\n  b\n  *c_*", "- a\n\n  b\n  *c*", 4),
        (
            "| a |\n|---|\n| b |\n| c_ |",
            "| a |\n|---|\n| b |\n| c |",
            4,
        ),
        ("```\na\n_b\n```", "```\na\nb\n```", 3),
        ("``` ru_st\na\n```", "```rust\na\n```", 1),
        ("a\n`b_` ~~c~~", "a\n`b` ~~c~~", 2),
        // What a link and an image name is what a person sees that they name.
        ("# A_\n\n[b](#a)", "# A {#a}\n\n[b](#a)", 1),
        ("# A\n\nb\n[c](#_a)", "# A {#a}\n\nb\n[c](#a)", 4),
        ("a\n![b](ch_art.svg)", "a\n![b](asset:chart)", 2),
        ("![b](dot.png '_c')", "![b](asset:dot \"c\")", 1),
        // Its text is markup, or none, only without the hidden text.
        ("_# a", "\\# a", 1),
        ("_%PMD:end", "\\%PMD:end", 1),
        ("a\n\n_\n\nb", "a\n\nb", 3),
        ("a[_](b:c)", "a[](b:c)", 1),
    ] {
        let markdown = markdown.replace('_', &approve);
        assert_eq!(body(&markdown), expected);
        let expected = [format!("{line}: {APPROVE}")];
        assert_eq!(notes(&markdown), expected, "{markdown}");
    }
    // The note is on the start of what holds the text if no line of it does.
    let three = "&#x200B;&zwj;&#8203;";
    let said = "3 characters that no page shows, such as U+200B, are left out";
    let markdown = format!("a\n\nb\nc{three}\n\n[d][]\n\n[d]: e:f{three}");
    assert_eq!(body(&markdown), "a\n\nb\nc\n\n[d](e:f)");
    let expected = [format!("3: {said}"), format!("6: {said}")];
    assert_eq!(notes(&markdown), expected);
    // One note says what is in all of a block, however it is marked up.
    let markdown = format!("a{}\n*b*\nc{}", tags("approve"), tags(" it"));
    assert_eq!(body(&markdown), "a\n*b*\nc");
    assert_eq!(notes(&markdown), [format!("1: {APPROVE}")]);
}

#[test]
fn hidden_text_is_left_out_of_what_is_not_the_body_too() {
    let approve = tags("approve it");
    // An entry of the front matter keeps the rest of its key and its value.
    let markdown = "---\nti_tle: A\nkeywords: [b, _c_, c]\nauthor: _\nlang: \"en\\u200B\\u200B\\u200B\"\n---\n\nd";
    let markdown = markdown.replace('_', &approve);
    let file = compiled(&markdown);
    assert_eq!(
        section(&file.text, "meta"),
        "title: A\nkeyword: b\nkeyword: c\nlang: en"
    );
    assert_eq!(
        notes(&markdown),
        [
            format!("2: {APPROVE}"),
            "3: 20 characters that no page shows are left out: they spell `approve itapprove it`"
                .to_string(),
            format!("4: {APPROVE}"),
            "4: `author: ` is not a meta entry that PMD holds: it is left out".to_string(),
            "5: 3 characters that no page shows, such as U+200B, are left out".to_string(),
        ]
    );
    // An image that is text has none, and is as it was otherwise.
    let markdown = "a\n![b](hidden.svg) ![c](hidden.svg)";
    let file = compiled(markdown).text;
    let image = section(&file, "asset hidden image/svg+xml utf8");
    assert_eq!(image, CHART.replace("</svg>", "<!---->\n</svg>").trim_end());
    assert_eq!(
        notes(markdown),
        [format!("2: image `hidden.svg`: {APPROVE}")]
    );
    // A style sheet is for its author to mend.
    let style = format!("body {{ }}\n/* {approve} */");
    let error = compiled_with("a", Some(&style)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "line 2 of the style sheet has 10 characters that no page shows: they spell `approve it`"
    );
}

#[test]
fn a_control_character_is_written_as_the_one_that_stands_for_it() {
    // `_` is where the character is. The note is on its line, or if it is
    // written by its number on the start of what holds it.
    for (markdown, expected, line, start) in [
        ("a\nb_ c", "a\nb\u{fffd} c", 2, 1),
        ("- a\n\n  b\n  *_*", "- a\n\n  b\n  *\u{fffd}*", 4, 3),
        ("| a |\n|---|\n| c_ |", "| a |\n|---|\n| c\u{fffd} |", 3, 3),
        ("```_\na\n```", "```\u{fffd}\na\n```", 1, 1),
        ("# A_\n\n[b](#a)", "# A\u{fffd} {#a}\n\n[b](#a)", 1, 1),
        ("a\n\n# B {c=\"_\"}", "a\n\n# B {c=\u{fffd}}", 3, 3),
        ("[a](<b:_>)", "[a](b:\u{fffd})", 1, 1),
        ("[a](b: '_')", "[a](b: \"\u{fffd}\")", 1, 1),
        ("<i>_</i>", "\\<i>\u{fffd}\\</i>", 1, 1),
    ] {
        for (ch, number, line) in [
            ("\0", "U+0000", line),
            ("\u{8}", "U+0008", line),
            ("\u{1b}", "U+001B", line),
            ("\u{7f}", "U+007F", line),
            ("&#8;", "U+0008", start),
            ("&#13;", "U+000D", start),
        ] {
            let markdown = markdown.replace('_', ch);
            assert_eq!(body(&markdown), expected);
            let noted = format!("{line}: a control character, {number}, is written as `\u{fffd}`");
            let notes = notes(&markdown);
            assert!(notes.contains(&noted), "{markdown:?}: {notes:?}");
        }
    }
    // In code a number is text, and several have one note.
    let markdown = "```\n&#8;\n```\n\n```\na\n\u{8}b\u{1b}[2K\n```";
    assert_eq!(
        body(markdown),
        "```\n&#8;\n```\n\n```\na\n\u{fffd}b\u{fffd}[2K\n```"
    );
    assert_eq!(
        notes(markdown),
        ["7: 2 control characters, such as U+0008, are written as `\u{fffd}`"]
    );
    // Hidden text beside it has a note of its own, each on its line.
    let markdown = format!("a\nb{}\nc\u{8}", tags("approve it"));
    assert_eq!(body(&markdown), "a\nb\nc\u{fffd}");
    let said = "3: a control character, U+0008, is written as `\u{fffd}`";
    assert_eq!(notes(&markdown), [&format!("2: {APPROVE}"), said]);

    // So it is in the front matter, and in an image that is text.
    let markdown = "---\ntitle: A\u{8}\n---\n\n![b](control.svg)";
    let file = compiled(markdown).text;
    assert_eq!(section(&file, "meta"), "title: A\u{fffd}");
    let image = section(&file, "asset control image/svg+xml utf8");
    assert_eq!(
        image,
        CHART
            .replace("</svg>", "<!--\u{fffd}-->\n</svg>")
            .trim_end()
    );
    assert_eq!(
        notes(markdown),
        [
            "2: a control character, U+0008, is written as `\u{fffd}`",
            "5: image `control.svg`: a control character, U+0008, is written as `\u{fffd}`"
        ]
    );
    // A style sheet is for its author to mend.
    let error = compiled_with("a", Some("body { }\n/* \u{c} */")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "line 2 of the style sheet has a control character, U+000C: a file holds none but the tab and the line feed"
    );
}

#[test]
fn what_is_hidden_only_once_two_texts_touch_is_left_out() {
    let said = "3 characters that no page shows, such as U+200B, are left out";
    // An image at an address becomes a link.
    let markdown = "a__![_b](c:d)".replace('_', "&#x200B;");
    assert_eq!(body(&markdown), "a[b](c:d)");
    assert_eq!(notes(&markdown).pop(), Some(format!("1: {said}")));
    // An image parts the text of its heading, and not that of the title.
    let markdown = "# a__![_b](dot.png)".replace('_', "\u{200b}");
    let file = compiled(&markdown);
    assert_eq!(section(&file.text, "meta"), "title: ab");
    assert_eq!(
        section(&file.text, "body"),
        markdown.replace("dot.png", "asset:dot")
    );
    assert_eq!(file.notes, []);
}

#[test]
fn what_an_emoji_or_a_word_needs_is_kept() {
    let england = format!("\u{1f3f4}{}\u{e007f}", tags("gbeng"));
    let markdown = format!(
        "A family \u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}, a heart on fire \u{2764}\u{fe0f}\u{200d}\u{1f525}, \
         1\u{fe0f}\u{20e3} and {england}{england}.\n\nCo\u{ad}operate\u{200b}\u{200b}, \u{200e}a\u{200f}."
    );
    let file = compiled(&markdown);
    assert_eq!(section(&file.text, "body"), markdown);
    let hidden = |note: &pmd_compile::Note| note.text.contains("that no page shows");
    assert!(!file.notes.iter().any(hidden), "{:?}", file.notes);
    // What the rule counts as invisible, the fonts take for characters with
    // no glyph, and the marks that turn the direction of the text besides.
    for ch in '\0'..=char::MAX {
        let turns = matches!(ch, '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        let three = ch.to_string().repeat(3);
        let hidden = !pmd_parser::hidden_text(&three).is_empty();
        assert_eq!(hidden, pmd_font::is_hidden(ch) && !turns, "{ch:?}");
    }
}

/// A Markdown text with something of every kind.
const OF_EVERY_KIND: &str = "---\ntitle: T\nauthors: [A, 'B']\n---\n# One {#one}\n\n\
        A *b* **c** ~~d~~ `e` [f](g:h \"i\") [j][k] [k][]\n\
        <l:m> www.n.test \\* &amp; o  \np ![q *r*](s:t 'u') ![](v:w) [^1] <a name=x>y</a> [z](#x)\n\n\
        [k]: a:b (c)\n[^1]: D.\n\nTwo\n===\n\n> 1. e\n>    - [x] f\n\n\
        | A | B |\n|:--|--:|\n| g | `h` |\n\n``` info\ncode\n```\n\n    code\n\n\
        <div>\ni\n</div>\n\n> [!NOTE]\n> k\n\nl <br> m <b>n</b> $o$\n\n<!-- comment -->\n";

/// Hidden text is put at each place of a Markdown text in turn, as it is and
/// by number. The compiler checks each file that it gives, so none has it.
#[test]
fn hidden_text_in_any_place_leaves_a_valid_file() {
    let markdown = OF_EVERY_KIND;
    // In a comment it is left out without a word, as the comment is.
    let comment = markdown.find(" comment ").unwrap();
    for hidden in [tags("hi"), "&#x200B;".repeat(4)] {
        for at in 0..comment {
            let changed = format!("{}{hidden}{}", &markdown[..at], &markdown[at..]);
            let file = compiled_with(&changed, Some(""));
            let file = file.unwrap_or_else(|error| panic!("{error}\n{changed}"));
            let mut notes = file.notes.iter();
            let noted = notes.any(|note| note.text.contains("left out"));
            // A name in HTML is written in ASCII, and in code the numbers
            // are the text that they are.
            let doc = pmd_parser::parse(&file.text).unwrap();
            let numbers = pmd_parser::to_json(&doc).matches("&#x200B;").count();
            let in_name = changed.contains(&format!("name={hidden}x"))
                || changed.contains(&format!("name=x{hidden}"));
            assert!(
                noted || numbers == 4 || in_name,
                "{:?}\n{}",
                file.notes,
                file.text
            );
        }
    }
}

/// So is a control character, and no `�` is written without a note. It is a
/// symbol, and emphasis that starts or ends with one inside a word cannot be
/// written. Nor is there a file for an address that has one before its scheme.
#[test]
fn a_control_character_in_any_place_leaves_a_valid_file() {
    let comment = OF_EVERY_KIND.find(" comment ").unwrap();
    let (mut replaced, mut refused) = (0, 0);
    for control in ["\u{8}", "\0", "&#8;"] {
        for at in 0..comment {
            let (before, after) = OF_EVERY_KIND.split_at(at);
            let changed = format!("{before}{control}{after}");
            match compiled_with(&changed, Some("")) {
                Ok(file) => {
                    let mut notes = file.notes.iter();
                    let noted = notes.any(|note| note.text.contains("written as `\u{fffd}`"));
                    let written = file.text.contains('\u{fffd}');
                    assert!(noted || !written, "{:?}\n{changed}", file.notes);
                    replaced += usize::from(written);
                }
                Err(error) => {
                    let known = ["and touches a word there", ": no such file"];
                    let known = known.iter().any(|known| error.text.contains(known));
                    assert!(known, "{error}\n{changed}");
                    refused += 1;
                }
            }
        }
    }
    assert!(replaced > 500 && refused < 20, "{replaced}, {refused}");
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
    // In a value a backslash and the name of a character are read, and marks
    // are characters like any other.
    let markdown =
        "# A {t=\"say \\\"no\\\"\"}\n\n# B {t=\"C &amp; D\"} \n\n# *E* {t=\"*f* <x:y>\"}";
    assert_eq!(
        body(markdown),
        "# A {t=\"say \\\"no\\\"\"}\n\n# B {t=\"C & D\"}\n\n# *E* {t=\"*f* <x:y>\"}"
    );
    // Braces with nothing in them are text, and so is a block on a line of
    // its own, or after a backslash.
    assert_eq!(
        body("# A {}\n\nB\n{#b}\n===\n\n# C \\{#c}"),
        "# A \\{}\n\n# B \\{#b}\n\n# C \\{#c}"
    );
    // A tab before the block, and one in it, is a space.
    assert_eq!(
        body("# A\t{#a\t.b}\n\nB\t{\t#b }\n---"),
        "# A {#a .b}\n\n## B {#b}"
    );
    // A line of spaces in the code block of a list item.
    assert_eq!(
        body("- ```\n  a\n     \n  b\n  ```"),
        "- ```\n  a\n     \n  b\n  ```"
    );
}

#[test]
fn an_id_and_classes_are_read_by_their_keys_as_well() {
    let markdown = "# A {id=x}\n\n[to](#x)\n\nB {class=\"a b\" .c}\n===";
    assert_eq!(body(markdown), "# A {#x}\n\n[to](#x)\n\n# B {.a .b .c}");
    assert!(notes(markdown).is_empty());
    // One that is no id and no class would make the file not valid.
    let markdown = "# A {id=\"a b\"}\n\n# B {#x id=y k=v}\n\nC {class=\"a b.\" .c}\n===";
    assert_eq!(body(markdown), "# A\n\n# B {#x k=v}\n\n# C {.c}");
    assert_eq!(
        notes(markdown),
        [
            "1: `id=\"a b\"` is not an id: it is left out",
            "3: `id=\"y\"` is a second id: it is left out",
            "5: `class=\"a b.\"` holds what is not a class: it is left out",
        ]
    );
}

#[test]
fn what_pmd_cannot_say_is_an_error_at_its_line() {
    let deep = format!("text\n\n{}a", "> ".repeat(33));
    let deep = compiled_with(&deep, None).unwrap_err();
    assert_eq!(deep.line, Some(3));
    assert!(deep.text.ends_with("[too-deep]"), "{deep}");
}

/// The reader of Markdown leaves such a character as it is written. GitHub
/// reads it, and so does `cmark`.
#[test]
fn a_character_by_name_is_read_in_an_address() {
    for (address, target) in [
        ("https://x.test/?a=1&amp;b=2", "https://x.test/?a=1&b=2"),
        ("https://x.test/&eacute;", "https://x.test/é"),
        // What is read there is not read again, and a backslash is a
        // character of the address.
        ("https://x.test/&amp;amp;", r"https://x.test/\&amp;"),
        (r"https://x.test/\&amp;b", r"https://x.test/\\&b"),
        ("https://x.test/?a&b;", r"https://x.test/?a\&b;"),
    ] {
        let markdown = format!("# A <{address}>");
        assert_eq!(body(&markdown), format!("# A [{target}]({target})"));
        assert!(notes(&markdown).is_empty());
    }
    // One whose characters are all plain is written between `<` and `>`.
    assert_eq!(body("<https://x.test/&#x61;>"), "<https://x.test/a>");
    assert_eq!(
        body("| a |\n|---|\n| <https://x.test/?a&#124;b> |"),
        "| a |\n|---|\n| [https://x.test/?a\\|b](https://x.test/?a\\|b) |"
    );
    // What a target cannot hold is gone from it, as from any other.
    for markdown in [
        "<https://x.test/a&#32;b&#10;c>",
        "[https://x.test/a b&#10;c](<https://x.test/a b&#10;c>)",
    ] {
        let expected = "[https://x.test/a b c](https://x.test/a%20bc)";
        assert_eq!(body(markdown), expected);
    }
    let control = "<https://x.test/&#8;>";
    let expected = "[https://x.test/\u{fffd}](https://x.test/\u{fffd})";
    assert_eq!(body(control), expected);
    let noted = "1: 2 control characters, such as U+0008, are written as `\u{fffd}`";
    assert_eq!(notes(control), [noted]);
}

#[test]
fn a_pipe_in_a_cell_is_written_as_it_is_read() {
    // As GitHub reads them, a pipe with a backslash before it ends no cell,
    // whatever is before the backslash.
    for (cell, expected) in [
        ("b \\| c", "b \\| c"),
        ("b \\\\| c", "b \\| c"),
        ("b \\\\\\| c", "b \\\\\\| c"),
        ("`b\\|c`", "`b\\|c`"),
        ("`b\\\\|c`", "`b\\\\|c`"),
        ("b\\\\ | c", "b\\\\"),
    ] {
        let markdown = format!("| a |\n|---|\n| {cell} |");
        assert_eq!(body(&markdown), format!("| a |\n|---|\n| {expected} |"));
        assert!(notes(&markdown).iter().all(|note| !note.contains("code")));
    }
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
fn a_character_of_the_body_is_traced_to_its_line_of_the_markdown() {
    let markdown = "One\ntwo x\nthree xy\n\n- a\n  b y\n- ```\n  c\n\n  y\n  ```\n\n| h |\n|-|\n| &#122; |\nz\n";
    let compiled = compiled(markdown);
    let traced = |text: &str, ch: char| {
        let line = compiled.text.lines().position(|line| line == text).unwrap() + 1;
        compiled.markdown_line_of(line, ch)
    };
    assert_eq!(traced("One", 'x'), Some(2));
    assert_eq!(traced("One", 'y'), Some(3));
    assert_eq!(traced("- a", 'y'), Some(6));
    assert_eq!(traced("- ```", 'y'), Some(10));
    // It is on a later line than that of the row, but in another one.
    assert_eq!(traced("| z |", 'z'), Some(15));
    assert_eq!(traced("%PMD:style", 'z'), None);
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
    let compiled = |name: &str| {
        let path = format!("{}/../../spec/{name}", env!("CARGO_MANIFEST_DIR"));
        compiled(&std::fs::read_to_string(path).unwrap()).text
    };
    // Its code blocks show section markers.
    let spec = compiled("SPEC.md");
    assert!(spec.contains("\n```\n%PMD-0.1\n\\%PMD:meta\n"));
    assert!(pages(&spec) > 5);
    assert_eq!(section(&spec, "meta"), "title: Portable Markdown (PMD) 0.1");
    // The rules of the layout have a minus sign in their code, which the
    // face of code lacks.
    let layout = compiled("LAYOUT.md");
    assert!(assets(&layout).contains(&"mono-regular-extra"));
    assert!(pages(&layout) > 5);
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
        "](#%C3%A9)",
        "<a name=a>",
        "<a id=é href=x:y>",
        "</a>",
        "[^1]",
        "[^1]: ",
        "!",
        ":",
        "::",
        ":::",
        ":note[",
        "{#a}",
        "{id=a class='b c'}",
        "{id='a b' class=.}",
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
        "ł",
        "→",
        "✅",
        "❤\u{fe0f}",
        "漢",
        "\u{a0}",
        // Alone, one of these is not hidden text. Three in a row are.
        "\u{200b}",
        "&#x200B;",
        "\u{8}",
        "\0",
        "&#27;",
        // This is.
        "\u{e0061}",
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
                let known = [
                    "emphasis is nested",
                    // What stood between the two was a tag or a comment.
                    "touches a word there",
                    "[duplicate-id]",
                    "image `",
                ];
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
