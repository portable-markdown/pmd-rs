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
        ("* a\n* b\n\n+ c", "- a\n- b\n- c"),
        ("- a\n    - b\n\n      c\n- d", "- a\n  - b\n\n    c\n- d"),
        ("- a\n\n  b\n- c", "- a\n\n  b\n\n- c"),
        ("3) a\n4) b", "3. a\n4. b"),
        ("    code\n\ntext", "```\ncode\n```\n\ntext"),
        ("~~~rust\nfn a() {}\n~~~", "```rust\nfn a() {}\n```"),
        ("***\n\n___", "---\n\n---"),
        ("a  \nb\\\nc", "a\\\nb\\\nc"),
        (
            "[a][r] [r] [b](<https://x.test/a b> 'title')\n\n[r]: https://x.test/r",
            "[a](https://x.test/r) [r](https://x.test/r) [b](https://x.test/a%20b)",
        ),
        (
            "<https://x.test> <a@x.test>",
            "[https://x.test](https://x.test) [a@x.test](mailto:a@x.test)",
        ),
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
        ("~~a~~ $b$ H~2~O [^none]", "~~a~~ $b$ H~2~O [^none]"),
        ("- [ ] a\n- [x] b", "- [ ] a\n- [x] b"),
    ];
    for (markdown, expected) in cases {
        assert_eq!(body(markdown), expected, "{markdown:?}");
    }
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
    assert_eq!(body(markdown), "a\\\nb  <b>d</b>\n\n<div>\nf\n</div>");
    assert_eq!(
        notes(markdown),
        [
            "1: HTML is kept as the text it is",
            "5: HTML is kept as the text it is"
        ]
    );
}

#[test]
fn the_front_matter_is_the_meta_section() {
    let markdown = "---\ntitle: \"On: colons\"\nauthors: [Ada, 'Charles B.']\nkeywords:\n  - one\n  - two\ndate: 2026-12-12\nlang: en\nCustom_Key: yes\n---\n\n# Not the title\n";
    let file = compiled(markdown).text;
    let expected = "title: On: colons\nauthor: Ada\nauthor: Charles B.\nkeyword: one\nkeyword: two\ndate: 2026-12-12\nlang: en\ncustom-key: yes";
    assert_eq!(section(&file, "meta"), expected);
    assert_eq!(section(&file, "body"), "# Not the title");
    assert_eq!(notes(markdown), [] as [&str; 0]);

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
    let expected =
        "![A chart](asset:chart) ![Again](asset:chart)\n\n![Spaced](asset:my-chart) ![](asset:dot)";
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
        "text\n\n[Remote](https://x.test/a.png) [https://x.test/b.png](https://x.test/b.png)"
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
    // A code span in a table cell holds a pipe.
    let markdown = "| a |\n|---|\n| `b\\|c` |";
    assert_eq!(body(markdown), markdown);
    assert!(notes(markdown).is_empty());
    // Strong text that touches both ends of emphasis is beside it.
    assert_eq!(
        body("_**a**b**c**_ and *a **b** c*"),
        "***a****b****c*** and *a **b** c*"
    );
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
    // Emphasis, emphasis in strong text and strong text that touch: the
    // asterisks between them pair by the rule of three.
    let nested = compiled_with("text\n\n*a*__*b*__**c**", None).unwrap_err();
    assert_eq!(
        nested.to_string(),
        "3: emphasis is nested in a way that asterisks cannot say"
    );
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
