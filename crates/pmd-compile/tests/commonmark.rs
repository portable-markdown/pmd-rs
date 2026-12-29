//! The body against CommonMark, on the examples of the CommonMark
//! specification: how the parser reads each, beside a CommonMark reader, is
//! recorded, no line changes a block that is complete, and what is read is
//! written back.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::{env, fs};

use pmd_compile::write;
use pmd_parser::{Align, Block, BlockKind, Inline, check, parse};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/commonmark")
}

/// The Markdown of each example of `tests/commonmark/examples.txt`, in order.
fn examples() -> Vec<String> {
    let fence = "`".repeat(32);
    let text = fs::read_to_string(folder().join("examples.txt")).unwrap();
    let mut examples = Vec::new();
    let mut open: Option<String> = None;
    for line in text.lines() {
        match &mut open {
            None if line == format!("{fence} example") => open = Some(String::new()),
            None => {}
            Some(_) if line == fence => examples.extend(open.take()),
            Some(example) => {
                example.push_str(&line.replace('→', "\t"));
                example.push('\n');
            }
        }
    }
    assert!(open.is_none());
    examples
}

/// A file with `markdown` as its body.
fn file(markdown: &str) -> String {
    let body = markdown.strip_suffix('\n').unwrap_or(markdown);
    format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{body}\n%PMD:end\n")
}

/// A target, and its title after it if it has one.
fn titled(target: &str, title: &str) -> String {
    match title {
        "" => quoted(target),
        _ => format!("{} {}", quoted(target), quoted(title)),
    }
}

fn quoted(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
        .replace('"', "\\\"");
    format!("\"{text}\"")
}

/// Text that has come and is not written yet.
fn flush(out: &mut String, text: &mut String) {
    if !text.is_empty() {
        write!(out, "t{} ", quoted(text)).unwrap();
        text.clear();
    }
}

/// What a CommonMark reader makes of `markdown`, written so that it can be
/// compared with [`outline`]: the blocks, the inlines and the text. The
/// alternative text of an image is the text of what the image holds, which is
/// what a tree of PMD has for it.
fn commonmark(markdown: &str) -> String {
    reader(markdown, Options::empty())
}

/// The same of a reader of CommonMark with the tables of GitHub Flavored
/// Markdown.
fn with_tables(markdown: &str) -> String {
    reader(markdown, Options::ENABLE_TABLES)
}

fn reader(markdown: &str, options: Options) -> String {
    let mut out = String::new();
    let mut text = String::new();
    // How deep in an image the events are: 1 straight in it, 0 outside.
    let mut image = 0usize;
    // What is open: whether it is a list item, and whether a paragraph was
    // opened for it. A CommonMark reader gives the text of an item of a tight
    // list with no paragraph around it, and a tree of PMD has one.
    let mut open: Vec<(bool, bool)> = Vec::new();
    // The lines of a block of HTML, which the reader gives one by one, and
    // the spaces before its first line, which it gives as text.
    let mut html = String::new();
    let mut in_html = false;
    for event in Parser::new_ext(markdown, options) {
        let inline = matches!(
            &event,
            Event::Text(_)
                | Event::Code(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::InlineHtml(_)
                | Event::Start(
                    Tag::Emphasis
                        | Tag::Strong
                        | Tag::Strikethrough
                        | Tag::Link { .. }
                        | Tag::Image { .. }
                )
        );
        let block = matches!(
            &event,
            Event::Rule
                | Event::Html(_)
                | Event::Start(
                    Tag::Paragraph
                        | Tag::Heading { .. }
                        | Tag::BlockQuote(_)
                        | Tag::CodeBlock(_)
                        | Tag::HtmlBlock
                        | Tag::List(_)
                        | Tag::Item
                        | Tag::Table(_)
                )
        );
        if let Some((true, paragraph)) = open.last_mut() {
            if inline && !*paragraph {
                *paragraph = true;
                out.push_str("p[ ");
            } else if *paragraph && (block || matches!(&event, Event::End(TagEnd::Item))) {
                flush(&mut out, &mut text);
                *paragraph = false;
                out.push_str("] ");
            }
        }
        match event {
            Event::Text(part) if in_html => html.push_str(&part),
            Event::Text(part) => text.push_str(&part),
            Event::SoftBreak => text.push('\n'),
            Event::Code(part) if image > 0 => text.push_str(&part),
            Event::Start(_) if image > 0 => image += 1,
            Event::End(_) if image > 1 => image -= 1,
            Event::Code(part) => {
                flush(&mut out, &mut text);
                write!(out, "c{} ", quoted(&part)).unwrap();
            }
            Event::HardBreak => {
                flush(&mut out, &mut text);
                out.push_str("br ");
            }
            Event::Rule => out.push_str("hr "),
            Event::InlineHtml(part) if image > 0 => text.push_str(&part),
            Event::Html(part) => html.push_str(&part),
            Event::InlineHtml(part) => {
                flush(&mut out, &mut text);
                write!(out, "html{} ", quoted(&part)).unwrap();
            }
            Event::Start(tag) => {
                flush(&mut out, &mut text);
                let item = matches!(tag, Tag::Item);
                match tag {
                    Tag::Paragraph => out.push_str("p[ "),
                    Tag::Heading { level, .. } => write!(out, "h{}[ ", level as usize).unwrap(),
                    Tag::BlockQuote(_) => out.push_str("quote[ "),
                    Tag::CodeBlock(CodeBlockKind::Fenced(info)) => {
                        write!(out, "code({})[ ", quoted(&info)).unwrap();
                    }
                    Tag::CodeBlock(CodeBlockKind::Indented) => out.push_str("code(\"\")[ "),
                    Tag::HtmlBlock => {
                        in_html = true;
                        out.push_str("htmlblock[ ");
                    }
                    Tag::List(Some(start)) => write!(out, "ol{start}[ ").unwrap(),
                    Tag::List(None) => out.push_str("ul[ "),
                    Tag::Item => out.push_str("item[ "),
                    Tag::Table(align) => {
                        let align: Vec<&str> = align
                            .iter()
                            .map(|align| match align {
                                Alignment::None => "none",
                                Alignment::Left => "left",
                                Alignment::Center => "center",
                                Alignment::Right => "right",
                            })
                            .collect();
                        write!(out, "table({})[ ", align.join(",")).unwrap();
                    }
                    Tag::TableHead => out.push_str("head[ "),
                    Tag::TableRow => out.push_str("row[ "),
                    Tag::TableCell => out.push_str("cell[ "),
                    Tag::Emphasis => out.push_str("em[ "),
                    Tag::Strong => out.push_str("strong[ "),
                    Tag::Strikethrough => out.push_str("del[ "),
                    // The reader gives an e-mail address as it is written, and
                    // CommonMark gives the link to it a target with `mailto:`.
                    Tag::Link {
                        link_type: LinkType::Email,
                        dest_url,
                        ..
                    } => {
                        write!(out, "a({})[ ", quoted(&format!("mailto:{dest_url}"))).unwrap();
                    }
                    Tag::Link {
                        dest_url, title, ..
                    } => {
                        write!(out, "a({})[ ", titled(&dest_url, &title)).unwrap();
                    }
                    Tag::Image {
                        dest_url, title, ..
                    } => {
                        write!(out, "img({})[ ", titled(&dest_url, &title)).unwrap();
                        image = 1;
                    }
                    other => write!(out, "other({other:?})[ ").unwrap(),
                }
                open.push((item, false));
            }
            Event::End(end) => {
                image = 0;
                if matches!(end, TagEnd::HtmlBlock) {
                    // HTML with no end goes on to the end of what holds
                    // it. A CommonMark reader keeps the blank lines that
                    // end it, and a tree of PMD does not have them.
                    let lines: Vec<&str> = html.split_inclusive('\n').collect();
                    let blank = |line: &&&str| line.trim_matches([' ', '\t', '\n']).is_empty();
                    let kept = lines.len() - lines.iter().rev().take_while(blank).count();
                    write!(out, "html{} ", quoted(&lines[..kept].concat())).unwrap();
                    html.clear();
                    in_html = false;
                }
                flush(&mut out, &mut text);
                open.pop();
                out.push_str("] ");
            }
            Event::TaskListMarker(ticked) => {
                // The box of an item is said first in the item, wherever
                // the reader has it: in the paragraph or the heading that
                // the item starts with.
                let at = out.rfind("item[ ").map_or(out.len(), |at| at + 6);
                out.insert_str(at, if ticked { "ticked " } else { "box " });
            }
            other => {
                flush(&mut out, &mut text);
                write!(out, "other({other:?}) ").unwrap();
            }
        }
    }
    flush(&mut out, &mut text);
    out
}

/// The blocks of a body, written as [`commonmark`] writes what it reads.
/// What only PMD has, a directive, is written as nothing CommonMark has.
fn outline(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { level, content, .. } => {
                write!(out, "h{level}[ {}] ", inlines(content)).unwrap();
            }
            BlockKind::Paragraph(content) => write!(out, "p[ {}] ", inlines(content)).unwrap(),
            BlockKind::Math { tex } => write!(out, "math{} ", quoted(tex)).unwrap(),
            BlockKind::Code { info, text, .. } => {
                write!(out, "code({})[ ", quoted(info)).unwrap();
                if !text.is_empty() {
                    write!(out, "t{} ", quoted(&format!("{text}\n"))).unwrap();
                }
                out.push_str("] ");
            }
            BlockKind::Quote(children) => write!(out, "quote[ {}] ", outline(children)).unwrap(),
            BlockKind::List {
                start,
                items,
                ticked,
            } => {
                match start {
                    Some(start) => write!(out, "ol{start}[ ").unwrap(),
                    None => out.push_str("ul[ "),
                }
                for (index, item) in items.iter().enumerate() {
                    let said = match pmd_parser::ticked(ticked, index) {
                        None => "",
                        Some(false) => "box ",
                        Some(true) => "ticked ",
                    };
                    write!(out, "item[ {said}{}] ", outline(item)).unwrap();
                }
                out.push_str("] ");
            }
            BlockKind::Table {
                align, head, rows, ..
            } => {
                let align: Vec<&str> = align
                    .iter()
                    .map(|align| match align {
                        Align::None => "none",
                        Align::Left => "left",
                        Align::Center => "center",
                        Align::Right => "right",
                    })
                    .collect();
                write!(out, "table({})[ ", align.join(",")).unwrap();
                for (name, rows) in [("head", head), ("row", rows)] {
                    for row in rows {
                        write!(out, "{name}[ ").unwrap();
                        for cell in &row.cells {
                            write!(out, "cell[ {}] ", inlines(&cell.content)).unwrap();
                        }
                        out.push_str("] ");
                    }
                }
                out.push_str("] ");
            }
            BlockKind::Rule => out.push_str("hr "),
            BlockKind::Html(text) => {
                write!(out, "htmlblock[ html{} ] ", quoted(&format!("{text}\n"))).unwrap();
            }
            BlockKind::Directive { .. } => out.push_str("directive "),
        }
    }
    out
}

fn inlines(content: &[Inline]) -> String {
    let mut out = String::new();
    let mut text = String::new();
    for inline in content {
        match inline {
            Inline::Text(part) => text.push_str(part),
            Inline::SoftBreak => text.push('\n'),
            other => {
                flush(&mut out, &mut text);
                match other {
                    Inline::Code(code) => write!(out, "c{} ", quoted(code)).unwrap(),
                    Inline::Math { tex, display } => {
                        write!(out, "math({display}){} ", quoted(tex)).unwrap();
                    }
                    Inline::HardBreak => out.push_str("br "),
                    Inline::Html(html) => write!(out, "html{} ", quoted(html)).unwrap(),
                    Inline::Emph(content) => write!(out, "em[ {}] ", inlines(content)).unwrap(),
                    Inline::Strong(content) => {
                        write!(out, "strong[ {}] ", inlines(content)).unwrap();
                    }
                    Inline::Strike(content) => write!(out, "del[ {}] ", inlines(content)).unwrap(),
                    Inline::Link {
                        target,
                        title,
                        content,
                    } => {
                        let to = titled(target, title);
                        write!(out, "a({to})[ {}] ", inlines(content)).unwrap();
                    }
                    Inline::Image { target, title, alt } => {
                        write!(out, "img({})[ ", titled(target, title)).unwrap();
                        if !alt.is_empty() {
                            write!(out, "t{} ", quoted(alt)).unwrap();
                        }
                        out.push_str("] ");
                    }
                    _ => out.push_str("directive "),
                }
            }
        }
    }
    flush(&mut out, &mut text);
    out
}

/// How the parser reads one example: `refused` with the code of the error,
/// or `same` or `other` as its tree is what the CommonMark reader gives or is
/// not, with the code of the first rule of validity that the file breaks.
fn reading(markdown: &str) -> String {
    let file = file(markdown);
    match parse(&file) {
        Err(error) => format!("refused {}", error.code),
        Ok(document) => {
            let same = outline(&document.body) == commonmark(markdown);
            let reading = if same { "same" } else { "other" };
            match check(&document).first() {
                Some(problem) => format!("{reading} {}", problem.code),
                None => reading.to_string(),
            }
        }
    }
}

/// `tests/commonmark/readings.txt` holds one line for each example. The
/// examples that are read the same are what the body has of CommonMark, so a
/// line that stops saying `same` is a step back. After a deliberate change to
/// the parser, run the tests with `PMD_BLESS=1` to record the readings again.
/// `PMD_SHOW=7,93` prints those examples with the two trees, to see where
/// they part: run the test with `--nocapture`.
#[test]
fn every_example_is_read_as_recorded() {
    let shown = env::var("PMD_SHOW").unwrap_or_default();
    for number in shown.split(',').filter_map(|n| n.parse::<usize>().ok()) {
        let example = &examples()[number - 1];
        let ours = match parse(&file(example)) {
            Ok(document) => outline(&document.body),
            Err(error) => format!("refused {}", error.code),
        };
        println!(
            "{number}: {example:?}\n  CommonMark {}\n  PMD        {ours}",
            commonmark(example)
        );
    }
    let readings: Vec<String> = examples().iter().map(|example| reading(example)).collect();
    let count = |start: &str| readings.iter().filter(|r| r.starts_with(start)).count();
    let valid = |word: &str| readings.iter().filter(|r| *r == word).count();
    let mut record = format!(
        "# How the parser reads each example of `examples.txt`, beside a CommonMark reader.\n\
         # Written by the test `commonmark`. Of {}: read the same {}, read as something else {},\n\
         # refused for their syntax {}. Of those that are read, {} are not valid, for the\n\
         # rule that follows the word.\n",
        readings.len(),
        count("same"),
        count("other"),
        count("refused"),
        count("same") + count("other") - valid("same") - valid("other"),
    );
    for (index, reading) in readings.iter().enumerate() {
        writeln!(record, "{} {reading}", index + 1).unwrap();
    }
    let path = folder().join("readings.txt");
    if env::var_os("PMD_BLESS").is_some() {
        fs::write(&path, &record).unwrap();
    }
    let recorded = fs::read_to_string(&path).unwrap();
    for (got, want) in record.lines().zip(recorded.lines()) {
        assert_eq!(got, want, "the reading of an example differs");
    }
    assert_eq!(record.lines().count(), recorded.lines().count());
}

/// The parser has its own list of the characters that have a name. Each is
/// read as the CommonMark reader reads it.
#[test]
fn every_named_character_is_read_the_same() {
    let list = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../pmd-parser/src/entities.txt");
    let list = fs::read_to_string(list).unwrap();
    let names: Vec<&str> = list
        .lines()
        .filter_map(|line| line.split(' ').next())
        .collect();
    assert_eq!(names.len(), 2125);
    for name in names {
        let markdown = format!("a&{name};b [c](d&{name};e)\n");
        let file = file(&markdown);
        let document = parse(&file).unwrap();
        assert_eq!(outline(&document.body), commonmark(&markdown), "{name}");
    }
}

/// CommonMark trims a line, a heading, an info string and a paragraph of
/// spaces and tabs (its sections 2.1, 4.2, 4.3, 4.5 and 4.8). Other white
/// space is text, such as a no-break space or an em space. No example of the
/// specification has one at such a place. A form feed is left out here: by
/// the text of the specification it is text too, and the reader that this
/// test compares with trims it.
#[test]
fn white_space_that_is_no_space_and_no_tab_is_read_the_same() {
    for space in ["\u{a0}", "\u{2003}", "\u{3000}"] {
        for markdown in [
            "@\n",
            "a@\n",
            "@a\n",
            "a @ \nb\n",
            "# a@\n",
            "# a@ #\n",
            "a@\n===\n",
            "- @\n",
            "> a@\n> b\n",
            "``` @a @\ncode\n```\n",
            "```\ncode\n```@\n```\n",
            "~~~\ncode\n~~~@\n~~~\n",
            "a\n---@\n",
            "***@\n",
        ] {
            let markdown = markdown.replace('@', space);
            let file = file(&markdown);
            let document = parse(&file).unwrap();
            assert_eq!(
                outline(&document.body),
                commonmark(&markdown),
                "{markdown:?}"
            );
        }
    }
}

/// Numbers to pick from, one after another, the same on every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

/// What a body is made up of: pieces that follow one another in any order,
/// with a blank line between two of them or with none.
const PIECES: [&str; 70] = [
    "# A heading",
    "## Another {#place}",
    "A line of text.",
    "More *text* with `code`\nover two lines.",
    "text | with a bar",
    "a line that ends with a backslash\\",
    "| a | b |\n|:--|--:|\n| 1 | 2 |",
    "| a | b |",
    "|:--|--:|",
    "| one cell |",
    "- an item",
    "A heading\n=========",
    "Another one\nover two lines\n---",
    "===",
    "~~~\ncode\n```\n~~~~",
    "3) an item with a parenthesis",
    "***",
    "_ _ _",
    "* an item of another list",
    "+ a third list\n+ with two items",
    "- an item\n  more of the item\n\n  - an item inside",
    "1. the first\n2. the second\n   more of it",
    "2. the second",
    "> a quote",
    "> a quote\n>\n> - an item in a quote",
    "---",
    "```\ncode\n\n# no heading\n```",
    "```text\n| a |\n```",
    "::: note\nInside the note.\n\n- an item\n:::",
    ":: page-break",
    "![a picture](asset:picture)",
    ":page{of=place}",
    "  # A heading after two spaces",
    "   > a quote after three\n > and more of it",
    " - an item after one space\n   more of the item\n\n     - an item inside",
    "  ```\n  code\n    more\n ```",
    "a line\n      and one far in\n    # no heading",
    "   ---",
    "-\tan item after a tab\n\n\tand more of it",
    ">\ta quote after a tab\n>\t- an item",
    "\tfar in after a tab",
    "- ```\n\tcode after a tab\n  ```",
    " | a |\n  |---|\n   | 1 |",
    "    code far in\n\n      and more of it",
    "\tcode after a tab\n  \n\t\tand after two",
    "- an item\n\n      code in the item",
    ">     code in a quote\n>\n>     and more of it",
    "     \\%PMD:end",
    "<div>\na *line* of HTML\n# and no heading",
    "<!-- a comment\n\nover a blank line --> and more",
    "text with <b>tags</b> in it <!-- and a\ncomment -->",
    "<x-y>\na tag that ends no paragraph",
    "> <pre>\n>\n> kept\n> </pre>",
    "- <table>\n\n  <td>\n  a cell",
    "::: note\n</div>\n:::",
    "   <?no end",
    "[a]: to:a",
    "[b]: <to:b>\n  'a title'\nand text with [a], [b][] and ![c][a]",
    "[c]:\n  to:c\n===",
    "[a][b] and [c] in text",
    "> [c]: to:c\n> text with [c]",
    "- [a]: to:other\n\n\n  text in the item",
    "\\[a]: text that is no definition",
    "- [ ] an item with a box\n- [x] a ticked one\n  and more of it",
    "1. [x] # no heading after a box\n2. no box",
    "- [ ]\n  text under a box",
    "- [x]",
    "- [x] [a]: text and no definition",
    "> - [ ] | a |\n>   |---|\n>   | 1 |",
    "",
];

/// A body made up of some of the pieces.
fn of_pieces(dice: &mut Dice) -> String {
    let mut body = String::new();
    for piece in 0..2 + dice.roll(7) {
        if piece > 0 {
            body.push_str(["\n", "\n\n"][dice.roll(2)]);
        }
        body.push_str(PIECES[dice.roll(PIECES.len())]);
    }
    body
}

/// What a line is made up of, for bodies that are not made of blocks that
/// mean something: marks, and characters written by name or by number.
const MARKS: &[&str] = &[
    "a", "b", "word", " ", " ", " ", "*", "**", "`", "```", "[", "]", "(", ")", "!", ":", "::",
    "note", "{", "}", "{#a}", "|", "\\", "#", "# ", "> ", "- ", "+ ", "1. ", "12.", "-", "---",
    "<", "^", "_", "__", "~~", "~", "é", "\u{a0}", "\t", "=", "\"", ".", "&", "&amp;", "&#32;",
    "&#9;", "&nbsp;", "&#10;", "1;", ";", "  ", "x:y", "](x:y)",
];

/// A body of a few lines, each made up of some of the marks.
fn of_marks(dice: &mut Dice) -> String {
    let mut body = String::new();
    for _ in 0..1 + dice.roll(5) {
        if dice.roll(5) == 0 {
            body.push('\n');
        }
        for _ in 0..1 + dice.roll(7) {
            body.push_str(MARKS[dice.roll(MARKS.len())]);
        }
        body.push('\n');
    }
    body
}

/// What a line starts with, for bodies in which indentation says what a line
/// is: the marks of quotes and of list items, spaces and a tab.
const STARTS: [&str; 14] = [
    "", "", "", "> ", ">", "- ", "* ", "1. ", "  ", "   ", "    ", " ", "\t", "+ ",
];

/// What follows the start of such a line.
const TEXTS: [&str; 12] = [
    "text",
    "more",
    "",
    "",
    "# heading",
    "---",
    "***",
    "===",
    "a  ",
    "-",
    "1.",
    "    far",
];

/// A body of a few lines, each a few starts and a text. Two things that the
/// CommonMark reader of this test reads in its own way are left out: a tab
/// before the `>` of a quote, and a tab that ends a line.
fn of_starts(dice: &mut Dice) -> String {
    let mut body = String::new();
    for _ in 0..1 + dice.roll(7) {
        let mut line = String::new();
        for _ in 0..dice.roll(4) {
            let start = STARTS[dice.roll(STARTS.len())];
            if !(start.starts_with('>') && line.contains('\t')) {
                line.push_str(start);
            }
        }
        line.push_str(TEXTS[dice.roll(TEXTS.len())]);
        body.push_str(line.trim_end_matches('\t'));
        body.push('\n');
    }
    body
}

/// A line that is indented by four columns or more is code, or goes on with
/// a paragraph, or is in a list item, as its place says. Every made-up body
/// of such lines that is read is read as a CommonMark reader reads it.
#[test]
fn indented_lines_are_read_as_commonmark_reads_them() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut read, mut with_code) = (0, 0);
    for _ in 0..60_000 {
        let body = of_starts(&mut dice);
        let whole = file(&body);
        let Ok(document) = parse(&whole) else {
            continue;
        };
        read += 1;
        let ours = outline(&document.body);
        with_code += usize::from(ours.contains("code("));
        assert_eq!(ours, commonmark(&body), "{body:?}");
    }
    // Enough of the bodies are read, and hold code, for this to say something.
    assert!(
        read > 50_000 && with_code > 20_000,
        "{read} bodies read, {with_code} with code"
    );
}

/// What a line starts with, for bodies of code blocks: the marks of quotes
/// and of list items, and spaces.
const HOLDS: [&str; 12] = [
    "", "", "", "", "> ", ">", "- ", "1. ", "  ", "   ", "    ", "> > ",
];

/// What follows the start of such a line: lines that open a code block, or
/// close one, or do neither.
const FENCES: [&str; 16] = [
    "```",
    "```",
    "````",
    "~~~",
    "~~~~~",
    "``` rust",
    "~~~ a `b`",
    "~~~ ~~",
    "``` ",
    "text",
    "code",
    "more",
    "",
    "",
    "# heading",
    "---",
];

/// A body of a few lines, each a few starts and one of the fences.
fn of_fences(dice: &mut Dice) -> String {
    let mut body = String::new();
    for _ in 0..1 + dice.roll(8) {
        for _ in 0..dice.roll(3) {
            body.push_str(HOLDS[dice.roll(HOLDS.len())]);
        }
        body.push_str(FENCES[dice.roll(FENCES.len())]);
        body.push('\n');
    }
    body
}

/// A code block with no closing line ends with what holds it: the body, a
/// quote or a list item. Every made-up body of lines that open and close
/// code blocks is read as a CommonMark reader reads it, and a body with a
/// block that is left open is read and not valid. Two kinds of body are
/// left out: one with a code block of a single blank line, which the tree
/// holds as a code block of no line, and one where the lines make code in a
/// paragraph, which goes over lines here: the CommonMark reader of this test
/// keeps in it the spaces that indent the later line.
#[test]
fn a_code_block_with_no_closing_line_is_read_as_commonmark_reads_it() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut read, mut with_code, mut open, mut blank, mut spans) = (0, 0, 0, 0, 0);
    for _ in 0..60_000 {
        let body = of_fences(&mut dice);
        let theirs = commonmark(&body);
        if theirs.contains("[ t\"\\n\" ]") {
            blank += 1;
            continue;
        }
        if theirs.contains(" c\"") {
            spans += 1;
            continue;
        }
        let whole = file(&body);
        let Ok(document) = parse(&whole) else {
            continue;
        };
        read += 1;
        let ours = outline(&document.body);
        with_code += usize::from(ours.contains("code("));
        let left_open = check(&document)
            .iter()
            .any(|problem| problem.code == "unclosed-fence");
        open += usize::from(left_open);
        assert_eq!(ours, theirs, "{body:?}");
    }
    // Enough of the bodies are read, hold code and leave it open, for this
    // to say something.
    assert!(
        read > 55_000 && with_code > 50_000 && open > 40_000,
        "{read} bodies read, {with_code} with code, {open} with a code block left open, \
         {blank} left out for a code block of one blank line and {spans} for code in a \
         paragraph"
    );
}

/// What a line of a body with tables is: rows of one to four cells, some
/// with no pipe at their start, at their end or anywhere, rows that can be
/// delimiter rows, and lines that end a table.
const ROWS: [&str; 41] = [
    "| a |",
    "| b |",
    "| a",
    "| a | b",
    "a | b",
    "c | d |",
    "x | y | z",
    "a \\| b | c",
    "a|",
    "text",
    "===",
    "-|-",
    "--- | ---",
    ":-|-:|",
    "-|",
    "| a | b |",
    "| c | d |",
    "| 1 | 2 | 3 |",
    "| x | y | z | w |",
    "| *a* | `b` |",
    "| a \\| b | c |",
    "| `a \\| b` |",
    "| [a](x:y) | | c |",
    "| |",
    "| a | |",
    "|a|b|",
    "|---|",
    "|---|",
    "|---|---|",
    "|---|---|",
    "|:--|--:|",
    "| :-: | - | --- |",
    "|-|-|-|-|",
    "| --- | --- |",
    "|--|--|--|",
    "",
    "",
    "",
    "# heading",
    "---",
    "***",
];

/// A header row and a delimiter row of as many cells, which start a table.
const HEADS: [(&str, &str); 11] = [
    ("a | b", "-|-"),
    ("a | b |", "|---|---"),
    ("| a | b", "--- | ---|"),
    ("a|", "-|"),
    ("| a | b |", ":-|-:"),
    ("| a |", "|---|"),
    ("| a | b |", "|---|:-:|"),
    ("| a | b |", "| --- | --- |"),
    ("| a | b | c |", "|:--|--:|---|"),
    ("| *a* | b | `c` |", "|-|-|-|"),
    ("|a|b|c|d|", "|-|-|-|-|"),
];

/// What every line of such a body starts with, most often nothing: the
/// start of its first line, and of the lines after it.
const BEFORE: [(&str, &str); 8] = [
    ("", ""),
    ("", ""),
    ("", ""),
    ("", ""),
    ("> ", "> "),
    ("- ", "  "),
    ("1. ", "   "),
    ("  ", "  "),
];

/// A body of a few such lines, with the two rows that start a table among
/// them, all in the body, in one quote or in one list item.
fn of_rows(dice: &mut Dice) -> String {
    let (first, after) = BEFORE[dice.roll(BEFORE.len())];
    let mut body = String::new();
    let mut push = |text: &str| {
        body.push_str(if body.is_empty() { first } else { after });
        body.push_str(text);
        body.push('\n');
    };
    for _ in 0..2 + dice.roll(8) {
        if dice.roll(4) == 0 {
            let (header, delimiter) = HEADS[dice.roll(HEADS.len())];
            push(header);
            push(delimiter);
        } else {
            push(ROWS[dice.roll(ROWS.len())]);
        }
    }
    body
}

/// The lines, counted from one, of the header rows with no pipe at their
/// start that are the first of their table.
fn bare_heads(blocks: &[Block], lines: &mut Vec<usize>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Table { head, .. } if head[0].bare => lines.push(head[0].line),
            BlockKind::Quote(children) => bare_heads(children, lines),
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| bare_heads(item, lines));
            }
            _ => {}
        }
    }
}

/// A table is read as GitHub Flavored Markdown reads it: a row that is
/// written with fewer cells than the table has columns has empty cells
/// after them, one with more is without those that have no column, a row
/// needs no pipe at its start or at its end, a line of text straight after
/// a table is a row of it, and a delimiter row under a row with another
/// number of cells makes no table. Every made-up body of such rows is read
/// as a reader of that Markdown reads it, and a body with a row of another
/// number of cells or without one of the two pipes is read and not valid.
/// One kind of body is left out: with two or more header rows, which that
/// Markdown does not have and reads as a paragraph and one header row. And
/// the reader of this test has a table whose header row starts with no pipe
/// only at the start of a paragraph, where that Markdown has it under any
/// line of one: it is given a blank line above such a header row.
#[test]
fn a_table_row_is_read_as_github_flavored_markdown_reads_it() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut read, mut tables, mut uneven, mut text) = (0, 0, 0, 0);
    let (mut heads, mut bare, mut apart) = (0, 0, 0);
    for _ in 0..60_000 {
        let body = of_rows(&mut dice);
        let whole = file(&body);
        let document = parse(&whole).unwrap_or_else(|error| panic!("{error:?} {body:?}"));
        let ours = outline(&document.body);
        if ours.matches("head[").count() != ours.matches("table(").count() {
            heads += 1;
            continue;
        }
        read += 1;
        tables += usize::from(ours.contains("table("));
        // A line of dashes between pipes that is text: no table came of it.
        text += usize::from(ours.contains("t\"|-") || ours.contains("\\n|-"));
        let problems = check(&document);
        assert!(
            problems.iter().all(|problem| problem.code == "bad-table"),
            "{problems:?} {body:?}"
        );
        let without = |problem: &&pmd_parser::Error| problem.message.contains("starts with `|`");
        uneven += usize::from(problems.iter().any(|problem| !without(&problem)));
        bare += usize::from(problems.iter().any(|problem| without(&problem)));
        let mut lines = Vec::new();
        bare_heads(&document.body, &mut lines);
        let first = whole[..whole.find(&body).unwrap()].matches('\n').count() + 1;
        let mut theirs: Vec<&str> = body.split('\n').collect();
        // What a line is after what holds it.
        let held = |line: &str| -> String {
            let holds = ["> ", "- ", "1. ", "   ", "  "];
            let hold = holds.iter().find_map(|hold| line.strip_prefix(hold));
            hold.unwrap_or(line).to_string()
        };
        for line in lines.iter().rev().filter(|&&line| line > first) {
            let above = theirs[line - first - 1];
            if held(theirs[line - first]).starts_with('|') || held(above).is_empty() {
                continue;
            }
            let blank = if above.starts_with('>') { ">" } else { "" };
            theirs.insert(line - first, blank);
            apart += 1;
        }
        assert_eq!(ours, with_tables(&theirs.join("\n")), "{body:?}");
    }
    // Enough of the bodies have a table, a row of another number of cells,
    // a row without one of its two pipes and a delimiter row that makes no
    // table, for this to say something.
    assert!(
        read > 50_000
            && tables > 40_000
            && uneven > 28_000
            && bare > 30_000
            && text > 10_000
            && apart > 6_000,
        "{read} bodies read, {tables} with a table, {uneven} with a row of another number of \
         cells, {bare} with a row without one of its two pipes, {text} with a delimiter row \
         that is text, {heads} left out for their header rows, and {apart} header rows given \
         a blank line above them"
    );
}

/// What a line of a body with struck text is made of: runs of tildes, the
/// marks of emphasis, of code and of links, words and punctuation.
const TILDES: [&str; 30] = [
    "a", "b", "word", "2", " ", " ", " ", "~", "~", "~", "~~", "~~", "~~~", "*", "**", "_", "`",
    "\\", ".", "!", "(", ")", "[", "]", "](x:y)", "é", "\u{a0}", "&amp;", "<b>", "-",
];

/// A body of one line made up of some of those.
fn of_tildes(dice: &mut Dice) -> String {
    let mut body = String::new();
    for _ in 0..2 + dice.roll(9) {
        body.push_str(TILDES[dice.roll(TILDES.len())]);
    }
    body.push('\n');
    body
}

/// Whether the reader that this compares with is known to read the tildes
/// of a line in another way than GitHub Flavored Markdown does. One tilde
/// between two characters of a word opens and closes nothing there, two
/// tildes after a word open before punctuation, and a run that closes
/// nothing hides the runs of the other length that are before it, so a
/// line with runs of both lengths is left out. A run after a tilde that a
/// backslash makes text closes there, as if the two were one run.
fn read_apart(body: &str) -> bool {
    let chars: Vec<char> = body.chars().collect();
    let (mut ones, mut twos) = (false, false);
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '~' {
            // A tilde after a backslash is in no run, and that reader takes
            // a run after it to go on from it.
            if chars[at] == '\\' && chars.get(at + 1) == Some(&'~') {
                if chars.get(at + 2) == Some(&'~') {
                    return true;
                }
                at += 1;
            }
            at += 1;
            continue;
        }
        let run = chars[at..].iter().take_while(|&&c| c == '~').count();
        let before = at.checked_sub(1).map(|k| chars[k]);
        let after = chars.get(at + run).copied();
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let mark = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
        match run {
            1 if word(before) && word(after) => return true,
            2 if word(before) && mark(after) => return true,
            1 => ones = true,
            2 => twos = true,
            _ => {}
        }
        at += run;
    }
    ones && twos
}

#[test]
fn struck_text_is_read_as_github_flavored_markdown_reads_it() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut same, mut struck, mut apart) = (0, 0, 0);
    for _ in 0..60_000 {
        let body = of_tildes(&mut dice);
        if read_apart(&body) {
            apart += 1;
            continue;
        }
        let whole = file(&body);
        let document = parse(&whole).unwrap();
        let ours = outline(&document.body);
        assert_eq!(
            ours,
            reader(&body, Options::ENABLE_STRIKETHROUGH),
            "{body:?}"
        );
        same += 1;
        struck += usize::from(ours.contains("del["));
    }
    // Enough of the lines hold struck text for this to say something.
    assert!(
        same > 50_000 && struck > 2_000,
        "{same} lines read the same, {struck} with struck text, {apart} left out"
    );
}

/// What a line of a body with HTML is made of. The first eight can go on
/// to a later line where they are in a paragraph.
const TAGS: [&str; 41] = [
    "<!--",
    "<?php",
    "<!x",
    "<![CDATA[",
    "<a b=\"",
    "<b c='d'",
    "<img src=x alt=\"y",
    "<div",
    "text",
    "more",
    "",
    "",
    "",
    "# heading",
    "---",
    "<div>",
    "</div>",
    "<div/>",
    "<DIV class=\"a\">",
    "<pre>",
    "</pre>",
    "-->",
    "<!-- a -->",
    "<!-->",
    "?>",
    "<!DOCTYPE html>",
    "a>",
    "]]>",
    "<a>",
    "</a>",
    "<a href=\"b\">",
    "<span>text</span>",
    "<br/>",
    "<hr />",
    "<p>",
    "*a*",
    "`<a>`",
    "\">",
    "<ab:c>",
    "<a b=c d>",
    "</ins>",
];

/// A body of a few lines, each a few starts and a few of the tags. Three
/// things that the CommonMark reader of this test reads in its own way are
/// left out: a tab, a block of `pre` and its kind that ends with the
/// closing tag of another of them, and HTML that goes on to a line with
/// the mark of a quote or with spaces before it, so a body has either
/// quotes and spaces or such HTML.
fn of_tags(dice: &mut Dice) -> String {
    let quotes = dice.roll(2) == 0;
    let starts: &[&str] = match quotes {
        true => &["", "", "", "> ", ">", "- ", "1. ", "  ", "   ", "    "],
        false => &["", "", "", "- ", "1. "],
    };
    let tags = &TAGS[if quotes { 8 } else { 0 }..];
    let mut body = String::new();
    for _ in 0..1 + dice.roll(7) {
        for _ in 0..dice.roll(3) {
            body.push_str(starts[dice.roll(starts.len())]);
        }
        for tag in 0..dice.roll(4) {
            // A space between two of them, and none that starts a line.
            let at_start = body.is_empty() || body.ends_with('\n');
            if tag > 0 && dice.roll(2) == 0 && !at_start {
                body.push(' ');
            }
            body.push_str(tags[dice.roll(tags.len())]);
        }
        body.push('\n');
    }
    body
}

/// HTML is found where a CommonMark reader finds it, in a line and as a
/// block: every made-up body with tags, comments and their kind is read as
/// that reader reads it.
#[test]
fn html_is_found_where_commonmark_finds_it() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut blocks, mut inline) = (0, 0);
    for _ in 0..60_000 {
        let body = of_tags(&mut dice);
        let whole = file(&body);
        let document = parse(&whole).unwrap();
        let ours = outline(&document.body);
        blocks += usize::from(ours.contains("htmlblock["));
        inline += usize::from(ours.replace("htmlblock[ html", "").contains("html\""));
        assert_eq!(ours, commonmark(&body), "{body:?}");
    }
    // Enough of the bodies hold HTML for this to say something.
    assert!(
        blocks > 20_000 && inline > 15_000,
        "{blocks} bodies with a block of HTML, {inline} with HTML in a line"
    );
}

/// What a line of a body with links by reference is made of: definitions
/// and parts of them, and brackets that name one or name nothing.
const NAMES: [&str; 48] = [
    "[a]: x:a",
    "[b]: <x:b> 'title'",
    "[A]: x:other",
    "[c d]: x:c \"t\"",
    "[a]:",
    "[b]: x:b \"t\" no",
    "[e]: x:e (t",
    "x:y",
    "'t'",
    "\"t",
    "text",
    "more",
    "",
    "",
    "",
    "===",
    "---",
    "# [a]",
    "[a]",
    "[b]",
    "[c  D]",
    "[e]",
    "[a][b]",
    "[a][]",
    "[b][x]",
    "[x][a]",
    "[x]",
    "![a]",
    "![x][b]",
    "*[a*]",
    "[a](x:q)",
    "[*a*][b]",
    "[a\\]]",
    "`[a]`",
    "[a",
    "]",
    "[",
    "[]",
    "[ ]",
    "(x:r)",
    "-",
    "- ",
    "--",
    "[a [b] c]",
    "[a [x] c][b]",
    "\\[a]",
    "<x:z>",
    "[x]: x:x",
];

/// A body of a few lines, each a few starts and a few of the names. Two
/// things that the CommonMark reader of this test reads in its own way are
/// left out: a backslash and a bracket straight after a bracket, where it
/// reads a name, and a definition in a quote or a list item whose target is
/// on a line without the mark of the quote or the indentation of the item,
/// which it reads as text. A colon straight before a word and a bracket is
/// left out too, since it is an inline directive here.
fn of_names(dice: &mut Dice) -> String {
    let starts = ["", "", "", "", "> ", "- ", "1. ", "  ", "    "];
    let mut body = String::new();
    for _ in 0..1 + dice.roll(8) {
        for _ in 0..dice.roll(3) {
            body.push_str(starts[dice.roll(starts.len())]);
        }
        for nth in 0..dice.roll(4) {
            let at_start = body.is_empty() || body.ends_with('\n');
            let name = NAMES[dice.roll(NAMES.len())];
            let space = nth > 0 && dice.roll(2) == 0 && !at_start;
            let escaped = name.starts_with("\\[") && body.ends_with(']');
            let directive = name.starts_with(char::is_alphabetic) && body.ends_with(':');
            if space || escaped || directive {
                body.push(' ');
            }
            body.push_str(name);
        }
        // A target on the next line is for definitions that nothing holds.
        let line = body.rsplit('\n').next().unwrap_or_default();
        if line.trim_end().ends_with("]:") && line.starts_with(['>', '-', '1']) {
            body.push_str(" x:y");
        }
        body.push('\n');
    }
    // Half of the bodies end with definitions, so that names find one.
    if dice.roll(2) == 0 {
        body.push_str("\n[a]: x:last\n[b]: x:b\n");
    }
    body
}

/// Whether a body has a line that is the markers of list items and a box
/// and nothing else, with a blank line after it. The reader of this test
/// ends the item there, as it ends an item that holds nothing, and what
/// comes after the blank line is in the item for CommonMark, whose item
/// holds the brackets.
fn box_alone_over_a_blank_line(body: &str) -> bool {
    let lines: Vec<&str> = body.split('\n').collect();
    lines.windows(2).any(|pair| {
        let mut line = pair[0].trim_matches([' ', '\t']);
        let mut items = 0;
        loop {
            let after = line.trim_start_matches(['>', ' ']);
            let digits = after.trim_start_matches(|ch: char| ch.is_ascii_digit());
            let marked = match digits.len() < after.len() {
                true => digits.strip_prefix(['.', ')']),
                false => after.strip_prefix(['-', '*', '+']),
            };
            match marked.filter(|rest| rest.starts_with([' ', '\t'])) {
                Some(rest) => (line, items) = (rest.trim_start_matches([' ', '\t']), items + 1),
                None => break,
            }
        }
        let boxed = matches!(line, "[ ]" | "[x]" | "[X]" | "[\t]");
        items > 0 && boxed && pair[1].trim_matches([' ', '\t']).is_empty()
    })
}

/// How a line of a body with boxes starts, and what follows.
const BEFORE_BOX: [&str; 14] = [
    "- ", "- ", "- ", "* ", "1. ", "2) ", "> ", "> - ", "- - ", "-   ", "  ", "    ", "", "-",
];
const BOXES: [&str; 24] = [
    "[ ] a",
    "[x] a",
    "[X] a",
    "[ ]",
    "[x]",
    "[ ] ",
    "[x]\ta",
    "[\t] a",
    "[ ]a",
    "[] a",
    "[-] a",
    "[  ] a",
    "\\[ ] a",
    "[ ] # a",
    "[x] - a",
    "[ ] > a",
    "[ ] [x] a",
    "[x](to:a) b",
    "[ ] a  ",
    "a",
    "",
    "---",
    "===",
    "    a",
];

/// A body of a few lines, each a start and what follows it.
fn of_boxes(dice: &mut Dice) -> String {
    let mut body = String::new();
    for line in 0..1 + dice.roll(5) {
        if line > 0 {
            body.push('\n');
        }
        body.push_str(BEFORE_BOX[dice.roll(BEFORE_BOX.len())]);
        body.push_str(BOXES[dice.roll(BOXES.len())]);
    }
    body
}

/// The box of a list item is read as a reader of GitHub Flavored Markdown
/// reads it: where it is, whether it is ticked, and what the lines after
/// it are. One shape is left out and counted, a box alone on its line over
/// a blank line, where that reader ends the item.
#[test]
fn a_box_is_read_as_github_flavored_markdown_reads_it() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut same, mut boxed, mut apart) = (0, 0, 0);
    let options = Options::ENABLE_TASKLISTS;
    for _ in 0..60_000 {
        let body = of_boxes(&mut dice);
        if box_alone_over_a_blank_line(&body) {
            apart += 1;
            continue;
        }
        let whole = file(&body);
        let document = parse(&whole).unwrap();
        let ours = outline(&document.body);
        // That reader finds no box in brackets that end the text, so the
        // text it is given ends with a line end.
        assert_eq!(ours, reader(&format!("{body}\n"), options), "{body:?}");
        same += 1;
        boxed += usize::from(ours.contains("item[ box ") || ours.contains("item[ ticked "));
    }
    // Enough of the bodies hold a box for this to say something.
    assert!(
        same > 50_000 && boxed > 20_000,
        "{same} bodies read the same, {boxed} with a box, {apart} left out"
    );
}

/// A link and an image by reference, and the definitions they name, are
/// read as a CommonMark reader reads them: every made-up body with
/// definitions and names that is read is read as that reader reads it. The
/// reader reads the box of a list item too, since brackets start an item in
/// some of the bodies.
#[test]
fn links_by_reference_are_read_as_commonmark_reads_them() {
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    let (mut read, mut named) = (0, 0);
    for _ in 0..60_000 {
        let body = of_names(&mut dice);
        let whole = file(&body);
        let Ok(document) = parse(&whole) else {
            continue;
        };
        read += 1;
        let ours = outline(&document.body);
        named += usize::from(ours.contains("(\"x:"));
        if box_alone_over_a_blank_line(&body) {
            continue;
        }
        assert_eq!(ours, reader(&body, Options::ENABLE_TASKLISTS), "{body:?}");
    }
    // Enough of the bodies are read, and hold a link or an image that names
    // a definition, for this to say something.
    assert!(
        read > 55_000 && named > 25_000,
        "{read} bodies read, {named} with a link or an image"
    );
}

/// What the parser reads, the writer writes: the tree of every example that
/// is read, and of every made-up body that is read, is written as text that
/// is read as that tree. A tree that the writer refuses, as it does some
/// emphasis beside a word, is not among them, but for one kind: a paragraph
/// that starts with a tag alone on its line. It is read so after a
/// definition, which leaves nothing in the tree, and written with nothing
/// before it the tag starts a block of HTML. No valid file holds one.
#[test]
fn every_body_that_is_read_is_written_back() {
    let mut bodies = examples();
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    bodies.extend((0..2000).map(|_| of_pieces(&mut dice)));
    bodies.extend((0..20000).map(|_| of_marks(&mut dice)));
    bodies.extend((0..10000).map(|_| of_starts(&mut dice)));
    bodies.extend((0..10000).map(|_| of_tags(&mut dice)));
    bodies.extend((0..10000).map(|_| of_names(&mut dice)));
    bodies.extend((0..10000).map(|_| of_fences(&mut dice)));
    bodies.extend((0..10000).map(|_| of_rows(&mut dice)));
    fn starts_with_a_tag(blocks: &[Block]) -> bool {
        blocks.iter().any(|block| match &block.kind {
            BlockKind::Paragraph(content) => matches!(
                content.as_slice(),
                [Inline::Html(_)] | [Inline::Html(_), Inline::SoftBreak | Inline::HardBreak, ..]
            ),
            BlockKind::Quote(blocks) => starts_with_a_tag(blocks),
            BlockKind::Directive { children, .. } => starts_with_a_tag(children),
            BlockKind::List { items, .. } => items.iter().any(|item| starts_with_a_tag(item)),
            _ => false,
        })
    }
    let (mut read, mut tags) = (0, 0);
    for body in &bodies {
        let whole = file(body);
        let Ok(document) = parse(&whole) else {
            continue;
        };
        read += 1;
        let text = match write::body(&document.body) {
            Ok(text) => text,
            Err(_) if starts_with_a_tag(&document.body) => {
                tags += 1;
                continue;
            }
            Err(refused) => panic!("read and not written, {}:\n{body}", refused.reason),
        };
        let again = file(&text);
        let again = parse(&again).unwrap().body;
        assert_eq!(
            write::bare(&again),
            write::bare(&document.body),
            "{body:?} is written {text:?}"
        );
    }
    // Enough of the bodies are read for this to say something.
    assert!(
        read > 68000 && tags < 20,
        "{read} bodies read, {tags} not written for a tag that starts a paragraph"
    );
}

/// The body of a sample: the lines between its marker and the next one.
fn body_of(name: &str) -> Vec<String> {
    let path = format!(
        "{}/../../spec/samples/{name}.pmd",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = fs::read_to_string(path).unwrap();
    let lines = text.lines().skip_while(|line| *line != "%PMD:body").skip(1);
    lines
        .take_while(|line| !line.starts_with("%PMD:"))
        .map(str::to_string)
        .collect()
}

fn lines_of(text: &str) -> Vec<String> {
    text.split('\n').map(str::to_string).collect()
}

/// The blocks that `lines` are read as, as the body of a file, if they are read.
fn blocks(lines: &[String]) -> Option<Vec<Block>> {
    let body = lines.join("\n");
    let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{body}\n%PMD:end\n");
    parse(&file).ok().map(|document| document.body)
}

/// What each block is and the line it starts on, and the same for the blocks
/// that it holds, with nothing of the text of a paragraph, of a heading or of
/// a cell.
fn shape(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        write!(out, "{} ", block.line).unwrap();
        match &block.kind {
            BlockKind::Paragraph(_) => out.push_str("p "),
            BlockKind::Heading { level, attrs, .. } => write!(out, "h{level}{attrs:?} ").unwrap(),
            BlockKind::Quote(blocks) => write!(out, "quote[ {}] ", shape(blocks)).unwrap(),
            BlockKind::List { start, items, .. } => {
                write!(out, "list{start:?}[ ").unwrap();
                for item in items {
                    write!(out, "item[ {}] ", shape(item)).unwrap();
                }
                out.push_str("] ");
            }
            BlockKind::Directive { children, .. } => {
                write!(out, "directive[ {}] ", shape(children)).unwrap()
            }
            BlockKind::Table {
                align, head, rows, ..
            } => {
                let cells = |rows: &[pmd_parser::TableRow]| {
                    let cells: Vec<usize> = rows.iter().map(|row| row.cells.len()).collect();
                    format!("{cells:?}")
                };
                write!(out, "table{align:?}{}{} ", cells(head), cells(rows)).unwrap();
            }
            kind => write!(out, "{kind:?} ").unwrap(),
        }
    }
    out
}

/// A body can be shown while it arrives. Of the lines that have come, every
/// block but the last is complete, and so is the last after a blank line,
/// unless it is a list, a code block or HTML, which a blank line does not
/// end if the code is indented or waits for its closing line, or the HTML
/// waits for its end. A complete block is in the whole body as it is in the
/// part. A part that is not read, because a directive in it is open, shows
/// nothing new.
///
/// One thing can still change in a complete block: a link or an image by
/// reference is text until its definition has come. So where a definition
/// may still come, in the paragraph that is open or in a later line, a
/// complete block is in the whole body what it is in the part, a paragraph
/// or a table or a list, on the same lines and with the same blocks in it,
/// and the text in it may be read again. Where none can come, it is the
/// same in all.
#[test]
fn no_line_changes_a_block_that_is_complete() {
    let mut bodies: Vec<Vec<String>> = ["minimal", "article", "report", "invoice", "form"]
        .iter()
        .map(|name| body_of(name))
        .collect();
    bodies.extend(
        examples()
            .iter()
            .map(|example| lines_of(example.trim_end_matches('\n'))),
    );
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    for _ in 0..2000 {
        bodies.push(lines_of(&of_pieces(&mut dice)));
    }
    for _ in 0..2000 {
        bodies.push(lines_of(of_fences(&mut dice).trim_end_matches('\n')));
    }
    for _ in 0..2000 {
        bodies.push(lines_of(of_rows(&mut dice).trim_end_matches('\n')));
    }

    let (mut read, mut cuts) = (0, 0);
    // Of the cuts with a definition still to come: how many there are, and
    // at how many a complete block is read again when the rest has come.
    let (mut waiting, mut again) = (0, 0);
    for body in &bodies {
        let Some(whole) = blocks(body) else { continue };
        read += 1;
        for count in 1..body.len() {
            let Some(part) = blocks(&body[..count]) else {
                continue;
            };
            cuts += 1;
            let open = matches!(
                part.last(),
                Some(Block {
                    kind: BlockKind::List { .. } | BlockKind::Code { .. } | BlockKind::Html(_),
                    ..
                })
            );
            let ended = body[count - 1].trim().is_empty() && !open;
            let complete = if ended {
                part.len()
            } else {
                part.len().saturating_sub(1)
            };
            // A definition ends with the paragraph it is in, so one that is
            // still to come is in a line after the last blank one.
            let blank = body[..count]
                .iter()
                .rposition(|line| line.trim().is_empty());
            let open = blank.map_or(0, |line| line + 1);
            let defines = body[open..].iter().any(|line| line.contains("]:"));
            let same = whole.len() >= complete && part[..complete] == whole[..complete];
            let same_shape =
                whole.len() >= complete && shape(&part[..complete]) == shape(&whole[..complete]);
            waiting += usize::from(defines);
            again += usize::from(defines && !same);
            assert!(
                if defines { same_shape } else { same },
                "after {count} lines of:\n{}",
                body.join("\n")
            );
        }
    }
    // Enough bodies are read, and cut at enough places, for this to say something.
    assert!(
        read > 5500 && cuts > 30000 && again > 100,
        "{read} bodies read, cut at {cuts} places, {waiting} of them with a definition \
         still to come, and at {again} of those a complete block is read again"
    );
}
