//! Writes a body as text.
//!
//! The body of a PMD file has one reading, so its text can be checked
//! against what it was written from. [`body`] does so: it gives back text
//! only if the parser reads that text as the blocks it was given.

use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, Join, TableRow};

/// A block that no text of a body is read back as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unwritable {
    /// The `line` of the block, as it was given.
    pub line: usize,
    pub reason: String,
}

/// The text of a body that holds `blocks`: what goes between `%PMD:body`
/// and the next marker, with no line break after its last line.
///
/// The `line` of a block and the `plain` of a cell are not read, and are not
/// compared. [`crate::tidy`] makes a tree one that can be written.
pub fn body(blocks: &[Block]) -> Result<String, Unwritable> {
    let refused = |block: &Block, reason: String| Unwritable {
        line: block.line,
        reason,
    };
    let mut texts: Vec<String> = Vec::with_capacity(blocks.len());
    for (index, block) in blocks.iter().enumerate() {
        let one = std::slice::from_ref(block);
        let text = blocks_of(one, false).join("\n");
        if let Err(invalid) = reading(&text, one) {
            return Err(refused(block, reason(block, invalid)));
        }
        // Two lists of one kind with a blank line between them are one list.
        if let Some(before) = texts.last()
            && !reads_as(&format!("{before}\n\n{text}"), &blocks[index - 1..=index])
        {
            let reason = "this block and the one before it would be read as one block";
            return Err(refused(block, reason.to_string()));
        }
        texts.push(text);
    }
    let out = texts.join("\n\n");
    match blocks.first() {
        Some(first) if !reads_as(&out, blocks) => {
            let reason = "the blocks are not read back as they are written";
            Err(refused(first, reason.to_string()))
        }
        _ => Ok(out),
    }
}

/// Whether `text`, as the body of a file, is read as `blocks`.
fn reads_as(text: &str, blocks: &[Block]) -> bool {
    reading(text, blocks).is_ok()
}

/// Reads `text` as the body of a file. It fails if that gives other blocks
/// than `blocks`, and with what the parser says if the text is not valid.
fn reading(text: &str, blocks: &[Block]) -> Result<(), Option<pmd_parser::Error>> {
    let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{text}\n%PMD:end\n");
    let read = pmd_parser::parse(&file).map_err(Some)?;
    if bare(&read.body) == bare(blocks) {
        Ok(())
    } else {
        Err(None)
    }
}

/// The blocks without what the text does not say: the line of each block,
/// and whether a cell is written as the text it holds.
pub fn bare(blocks: &[Block]) -> Vec<Block> {
    fn row(row: &TableRow) -> TableRow {
        let cell = |cell: &Cell| Cell {
            plain: false,
            ..cell.clone()
        };
        TableRow {
            line: 0,
            attrs: row.attrs.clone(),
            cells: row.cells.iter().map(cell).collect(),
        }
    }
    let kind = |kind: &BlockKind| match kind {
        BlockKind::Quote(children) => BlockKind::Quote(bare(children)),
        BlockKind::List { start, items } => BlockKind::List {
            start: *start,
            items: items.iter().map(|item| bare(item)).collect(),
        },
        BlockKind::Table { align, head, rows } => BlockKind::Table {
            align: align.clone(),
            head: head.iter().map(row).collect(),
            rows: rows.iter().map(row).collect(),
        },
        BlockKind::Directive {
            name,
            attrs,
            children,
        } => BlockKind::Directive {
            name: name.clone(),
            attrs: attrs.clone(),
            children: bare(children),
        },
        other => other.clone(),
    };
    let block = |block: &Block| Block {
        line: 0,
        kind: kind(&block.kind),
    };
    blocks.iter().map(block).collect()
}

/// Why a block was not read back: one of the causes that are known, or
/// what the parser said of its text.
fn reason(block: &Block, invalid: Option<pmd_parser::Error>) -> String {
    /// Calls `found` with each run of inlines of the blocks, and with
    /// whether the run is in a table cell.
    fn runs(blocks: &[Block], found: &mut dyn FnMut(&[Inline], bool)) {
        for block in blocks {
            match &block.kind {
                BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                    found(content, false);
                }
                BlockKind::Table { head, rows, .. } => {
                    let cells = head.iter().chain(rows).flat_map(|row| &row.cells);
                    cells.for_each(|cell| found(&cell.content, true));
                }
                BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                    runs(children, found);
                }
                BlockKind::List { items, .. } => items.iter().for_each(|item| runs(item, found)),
                BlockKind::Code { .. } | BlockKind::Rule => {}
            }
        }
    }
    fn any(inlines: &[Inline], is: &dyn Fn(&Inline) -> bool) -> bool {
        inlines.iter().any(|inline| {
            is(inline)
                || match inline {
                    Inline::Emph(content)
                    | Inline::Strong(content)
                    | Inline::Link { content, .. }
                    | Inline::Directive { content, .. } => any(content, is),
                    _ => false,
                }
        })
    }
    // In a cell, a pipe in a code span has a backslash of its own, and
    // the backslashes before that one are read in pairs.
    let piped = |inline: &Inline| match inline {
        Inline::Code(text) => text.replace("\\\\", "").contains("\\|"),
        _ => false,
    };
    let emphasis = |inline: &Inline| matches!(inline, Inline::Emph(_) | Inline::Strong(_));
    let nested = |inline: &Inline| match inline {
        Inline::Emph(content) | Inline::Strong(content) => any(content, &emphasis),
        _ => false,
    };
    let one = std::slice::from_ref(block);
    let (mut pipe, mut nest) = (false, false);
    runs(one, &mut |inlines, cell| {
        pipe |= cell && any(inlines, &piped);
        nest |= any(inlines, &nested);
    });
    if pipe {
        "a code span in a table cell holds `\\|`, which a cell reads as a pipe alone".to_string()
    } else if nest {
        "emphasis is nested in a way that asterisks cannot say".to_string()
    } else if let Some(invalid) = invalid {
        format!(
            "its text would not be valid PMD: {} [{}]",
            invalid.message, invalid.code
        )
    } else {
        "the block holds something that PMD 0.1 has no way to write".to_string()
    }
}

/// Where a run of inlines is written.
#[derive(Clone, Copy, Default)]
struct Place {
    /// Between the brackets of a link, an image or a directive.
    bracketed: bool,
    /// In a table cell, where a pipe ends the cell.
    cell: bool,
    /// In a heading, where a brace can start its attribute block.
    heading: bool,
}

/// The lines of `blocks`, with a blank line between two blocks. `joins`
/// is set in a `table` directive, where `<` and `^` join cells.
fn blocks_of(blocks: &[Block], joins: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        block_lines(block, joins, &mut lines);
    }
    lines
}

fn block_lines(block: &Block, joins: bool, lines: &mut Vec<String>) {
    match &block.kind {
        BlockKind::Heading {
            level,
            attrs,
            content,
        } => {
            let mut line = "#".repeat(usize::from(*level));
            line.push(' ');
            let place = Place {
                heading: true,
                ..Place::default()
            };
            run(&mut line, content, place);
            let attrs = attributes(attrs);
            if !attrs.is_empty() && !content.is_empty() {
                line.push(' ');
            }
            line.push_str(&attrs);
            lines.push(line);
        }
        BlockKind::Paragraph(content) => {
            let mut text = String::new();
            run(&mut text, content, Place::default());
            lines.extend(text.split('\n').map(guarded));
        }
        BlockKind::Code { info, text } => {
            // A line of nothing but backticks, as many as the fence has,
            // would close it.
            let ticks = |line: &str| {
                let line = line.trim_end();
                let all = !line.is_empty() && line.bytes().all(|b| b == b'`');
                if all { line.len() } else { 0 }
            };
            let longest = text.split('\n').map(ticks).max().unwrap_or(0);
            let fence = "`".repeat(3.max(longest + 1));
            lines.push(format!("{fence}{info}"));
            // The reader takes one backslash away from a line that starts
            // with backslashes and then as a section marker does.
            let shown = |line: &str| match line.trim_start_matches('\\') {
                marker if marker.starts_with("%PMD:") => format!("\\{line}"),
                _ => line.to_string(),
            };
            if !text.is_empty() {
                lines.extend(text.split('\n').map(shown));
            }
            lines.push(fence);
        }
        BlockKind::Quote(children) => {
            let inner = blocks_of(children, false);
            if inner.is_empty() {
                lines.push(">".to_string());
            }
            let quoted = |line: String| match line.as_str() {
                "" => ">".to_string(),
                _ => format!("> {line}"),
            };
            lines.extend(inner.into_iter().map(quoted));
        }
        BlockKind::List { start, items } => list(*start, items, lines),
        BlockKind::Table { align, head, rows } => {
            lines.extend(head.iter().map(|row| row_line(row, joins)));
            let marks = align.iter().map(|align| match align {
                Align::None => "---",
                Align::Left => ":--",
                Align::Center => ":-:",
                Align::Right => "--:",
            });
            lines.push(format!("|{}|", marks.collect::<Vec<_>>().join("|")));
            lines.extend(rows.iter().map(|row| row_line(row, joins)));
        }
        BlockKind::Rule => lines.push("---".to_string()),
        BlockKind::Directive {
            name,
            attrs,
            children,
        } => {
            let colons = if children.is_empty() { "::" } else { ":::" };
            let mut head = format!("{colons} {name}");
            let attrs = attributes(attrs);
            if !attrs.is_empty() {
                head.push(' ');
                head.push_str(&attrs);
            }
            lines.push(head);
            if !children.is_empty() {
                lines.extend(blocks_of(children, name == "table"));
                lines.push(":::".to_string());
            }
        }
    }
}

fn list(start: Option<u64>, items: &[Vec<Block>], lines: &mut Vec<String>) {
    // A paragraph, or a paragraph and the list under it.
    let short = |item: &Vec<Block>| {
        matches!(
            item.as_slice().iter().map(|b| &b.kind).collect::<Vec<_>>()[..],
            [] | [BlockKind::Paragraph(_)]
                | [
                    BlockKind::Paragraph(_),
                    BlockKind::List {
                        start: None | Some(1),
                        ..
                    }
                ]
        )
    };
    let tight = items.iter().all(short);
    for (index, item) in items.iter().enumerate() {
        if index > 0 && !tight {
            lines.push(String::new());
        }
        let marker = match start {
            Some(first) => format!("{}. ", first.saturating_add(index as u64)),
            None => "- ".to_string(),
        };
        let inner = if tight {
            let each = item
                .iter()
                .map(|block| blocks_of(std::slice::from_ref(block), false));
            each.flatten().collect()
        } else {
            blocks_of(item, false)
        };
        if inner.is_empty() {
            lines.push(marker.trim_end().to_string());
        }
        let indent = " ".repeat(marker.len());
        for (at, line) in inner.into_iter().enumerate() {
            lines.push(match (at, line.as_str()) {
                (0, _) => format!("{marker}{line}"),
                (_, "") => String::new(),
                _ => format!("{indent}{line}"),
            });
        }
    }
}

fn row_line(row: &TableRow, joins: bool) -> String {
    let mut line = String::from("|");
    for cell in &row.cells {
        let mut text = String::new();
        match cell.join {
            Some(Join::Before) => text.push('<'),
            Some(Join::Above) => text.push('^'),
            None => {
                let place = Place {
                    cell: true,
                    ..Place::default()
                };
                run(&mut text, &cell.content, place);
                // In a table directive, the bare character joins cells.
                if joins && matches!(text.as_str(), "<" | "^") {
                    text.insert(0, '\\');
                }
            }
        }
        line.push(' ');
        line.push_str(&text);
        line.push_str(" |");
    }
    let attrs = attributes(&row.attrs);
    if !attrs.is_empty() {
        line.push(' ');
        line.push_str(&attrs);
    }
    line
}

fn run(out: &mut String, inlines: &[Inline], place: Place) {
    let inside = Place {
        bracketed: true,
        ..place
    };
    for (index, inline) in inlines.iter().enumerate() {
        match inline {
            Inline::Text(text) => {
                let link = matches!(inlines.get(index + 1), Some(Inline::Link { .. }));
                escaped(out, text, place, link);
            }
            Inline::Emph(content) => {
                out.push('*');
                run(out, content, place);
                out.push('*');
            }
            Inline::Strong(content) => {
                out.push_str("**");
                run(out, content, place);
                out.push_str("**");
            }
            Inline::Code(text) if place.cell => code(out, &text.replace('|', "\\|")),
            Inline::Code(text) => code(out, text),
            Inline::Link { target, content } => {
                out.push('[');
                run(out, content, inside);
                out.push_str("](");
                destination(out, target, place);
                out.push(')');
            }
            Inline::Image { target, alt } => {
                out.push_str("![");
                escaped(out, alt, inside, false);
                out.push_str("](");
                destination(out, target, place);
                out.push(')');
            }
            Inline::Directive {
                name,
                attrs,
                content,
            } => {
                out.push(':');
                out.push_str(name);
                if !content.is_empty() {
                    out.push('[');
                    run(out, content, inside);
                    out.push(']');
                }
                let attrs = attributes(attrs);
                match (attrs.is_empty(), content.is_empty()) {
                    (true, true) => out.push_str("{}"),
                    _ => out.push_str(&attrs),
                }
            }
            Inline::SoftBreak => out.push('\n'),
            Inline::HardBreak => out.push_str("\\\n"),
        }
    }
}

/// Text, with a backslash before each character that would otherwise
/// start or end something. `link` says that a link follows the text.
fn escaped(out: &mut String, text: &str, place: Place, link: bool) {
    for (at, ch) in text.char_indices() {
        let rest = &text[at + ch.len_utf8()..];
        let escape = match ch {
            '\\' | '`' | '*' => true,
            '[' => place.bracketed,
            // It ends what a bracket before it opened, and the target
            // of a link is what comes in parentheses after it.
            ']' => place.bracketed || rest.starts_with('('),
            '|' => place.cell,
            '{' => place.heading,
            // Before the bracket of a link, it makes the link an image.
            '!' => rest.is_empty() && link,
            // With a name and a bracket or a brace, it is a directive.
            ':' => {
                let name = name_len(rest);
                let after = &rest[name..];
                name > 0 && (after.starts_with(['[', '{']) || (after.is_empty() && link))
            }
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
}

/// The length of the directive name that `text` starts with.
fn name_len(text: &str) -> usize {
    if !text.starts_with(|ch: char| ch.is_ascii_lowercase()) {
        return 0;
    }
    let name = |ch: &u8| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == b'-';
    text.bytes().take_while(name).count()
}

/// A line of a paragraph, with a backslash where its start would otherwise
/// be the start of another block or of a section.
fn guarded(line: &str) -> String {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let numbered =
        (1..=9).contains(&digits) && (line[digits..].starts_with(". ") || &line[digits..] == ".");
    let first = (1..=6).contains(&hashes) && line[hashes..].starts_with(' ')
        || line.starts_with(['>', '|'])
        || line.starts_with("+ ")
        || line.starts_with("- ")
        || line == "-"
        || line == "---"
        || line.starts_with("::")
        || line.starts_with("%PMD:");
    match (first, numbered) {
        (true, _) => format!("\\{line}"),
        (_, true) => format!("{}\\{}", &line[..digits], &line[digits..]),
        _ => line.to_string(),
    }
}

/// A code span: between runs of backticks longer than any run it holds.
fn code(out: &mut String, text: &str) {
    let mut longest = 0;
    let mut run = 0;
    for ch in text.chars() {
        run = if ch == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let ticks = "`".repeat(longest + 1);
    // A space on each side is dropped by the reader, if there is one on both
    // sides and the text is not all spaces.
    let spaced = text.starts_with(' ') && text.ends_with(' ') && text.bytes().any(|b| b != b' ');
    let pad = if spaced || text.starts_with('`') || text.ends_with('`') {
        " "
    } else {
        ""
    };
    out.push_str(&ticks);
    out.push_str(pad);
    out.push_str(text);
    out.push_str(pad);
    out.push_str(&ticks);
}

/// The target of a link or an image, between its parentheses.
fn destination(out: &mut String, target: &str, place: Place) {
    for ch in target.chars() {
        if matches!(ch, '\\' | '(' | ')') || (ch == '|' && place.cell) {
            out.push('\\');
        }
        out.push(ch);
    }
}

/// An attribute block, or nothing if there are no attributes.
fn attributes(attrs: &Attrs) -> String {
    let mut parts = Vec::new();
    parts.extend(attrs.id.iter().map(|id| format!("#{id}")));
    parts.extend(attrs.classes.iter().map(|class| format!(".{class}")));
    for (key, value) in &attrs.pairs {
        let bare = !value.is_empty() && !value.contains([' ', '"', '{', '}', '\\']);
        if bare {
            parts.push(format!("{key}={value}"));
        } else {
            let quoted = value.replace('\\', "\\\\").replace('"', "\\\"");
            parts.push(format!("{key}=\"{quoted}\""));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("{{{}}}", parts.join(" "))
    }
}
