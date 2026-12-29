//! Writes a body as text.
//!
//! The body of a PMD file has one reading, so its text can be checked
//! against what it was written from. [`body`] does so: it gives back text
//! only if the parser reads that text as the blocks it was given.

use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, Join, TableRow, flanking};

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
    let marks = marks(blocks, None);
    for (index, block) in blocks.iter().enumerate() {
        let one = std::slice::from_ref(block);
        let mut lines = Vec::new();
        block_lines(block, false, marks[index], &mut lines);
        let text = lines.join("\n");
        if let Err(invalid) = reading(&text, one) {
            return Err(refused(block, reason(block, invalid)));
        }
        // Two blocks can be read as one, as two lists with one mark are.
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
/// whether a cell is written as the text it holds, whether a code block has
/// its closing line, how many cells a row is written with, and whether a
/// row has a pipe at its start and at its end.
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
            written: None,
            bare: false,
        }
    }
    let kind = |kind: &BlockKind| match kind {
        BlockKind::Quote(children) => BlockKind::Quote(bare(children)),
        BlockKind::List {
            start,
            items,
            ticked,
        } => BlockKind::List {
            start: *start,
            items: items.iter().map(|item| bare(item)).collect(),
            ticked: ticked.clone(),
        },
        BlockKind::Table {
            align, head, rows, ..
        } => BlockKind::Table {
            align: align.clone(),
            head: head.iter().map(row).collect(),
            rows: rows.iter().map(row).collect(),
            bare: false,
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
        BlockKind::Code { info, text, .. } => BlockKind::Code {
            info: info.clone(),
            text: text.clone(),
            open: false,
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
                BlockKind::Math { .. }
                | BlockKind::Code { .. }
                | BlockKind::Rule
                | BlockKind::Html(_) => {}
            }
        }
    }
    fn any(inlines: &[Inline], is: &dyn Fn(&Inline) -> bool) -> bool {
        inlines.iter().any(|inline| {
            is(inline)
                || match inline {
                    Inline::Emph(content)
                    | Inline::Strong(content)
                    | Inline::Strike(content)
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
        Inline::Math { tex, .. } => tex.replace("\\\\", "").contains("\\|"),
        _ => false,
    };
    let emphasis = |inline: &Inline| matches!(inline, Inline::Emph(_) | Inline::Strong(_));
    let nested = |inline: &Inline| match inline {
        Inline::Emph(content) | Inline::Strong(content) => any(content, &emphasis),
        _ => false,
    };
    // Asterisks open nothing between a word and punctuation, and close
    // nothing between punctuation and a word, and neither do tildes. A
    // link, a code span and the like start and end with punctuation.
    // `inside` is the mark of what holds the inlines, which the first and
    // the last of them touch: an asterisk, a tilde, or neither. `tildes`
    // says which is looked for: struck text, or emphasis.
    fn stuck(
        inlines: &[Inline],
        before: Option<char>,
        after: Option<char>,
        inside: Option<char>,
        tildes: bool,
    ) -> bool {
        // The character that an inline starts with as it is written, or
        // the one that it ends with, beside a mark of emphasis or beside
        // one of struck text. A mark of its own kind is part of the run,
        // and what it holds is beside it. Any other mark will do as a mark.
        fn edge(inline: &Inline, last: bool, tildes: bool) -> Option<char> {
            let within = |content: &[Inline]| {
                let inline = if last {
                    content.last()
                } else {
                    content.first()
                };
                inline.and_then(|inline| edge(inline, last, tildes))
            };
            match inline {
                Inline::Text(text) if last => text.chars().next_back(),
                Inline::Text(text) => text.chars().next(),
                Inline::Emph(content) | Inline::Strong(content) if !tildes => within(content),
                Inline::Strike(content) if tildes => within(content),
                Inline::SoftBreak => Some('\n'),
                Inline::HardBreak if last => Some('\n'),
                Inline::Math { .. } => Some('$'),
                _ => Some('*'),
            }
        }
        inlines.iter().enumerate().any(|(at, inline)| {
            let struck = matches!(inline, Inline::Strike(_));
            // What holds the inlines has a mark of another kind there.
            let other = inside.filter(|mark| (*mark == '~') != struck);
            let before = match at.checked_sub(1) {
                Some(at) => edge(&inlines[at], true, struck),
                None => other.or(before),
            };
            let after = match inlines.get(at + 1) {
                Some(next) => edge(next, false, struck),
                None => other.or(after),
            };
            match inline {
                Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                    let mark = if struck { '~' } else { '*' };
                    struck == tildes
                        && (!flanking('*', before, edge(inline, false, struck)).0
                            || !flanking('*', edge(inline, true, struck), after).1)
                        || stuck(content, before, after, Some(mark), tildes)
                }
                Inline::Link { content, .. } | Inline::Directive { content, .. } => {
                    stuck(content, Some('['), Some(']'), None, tildes)
                }
                _ => false,
            }
        })
    }
    let one = std::slice::from_ref(block);
    let (mut pipe, mut nest, mut beside, mut struck) = (false, false, false, false);
    runs(one, &mut |inlines, cell| {
        pipe |= cell && any(inlines, &piped);
        nest |= any(inlines, &nested);
        beside |= stuck(inlines, None, None, None, false);
        struck |= stuck(inlines, None, None, None, true);
    });
    if pipe {
        "a code span in a table cell holds `\\|`, which a cell reads as a pipe alone".to_string()
    } else if beside {
        "emphasis starts or ends with punctuation and touches a word there, where asterisks \
         open and close nothing"
            .to_string()
    } else if struck {
        "struck text starts or ends with punctuation and touches a word there, where tildes \
         open and close nothing"
            .to_string()
    } else if nest {
        "emphasis is nested in a way that neither asterisks nor underscores can say".to_string()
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
    /// The marks that emphasis is written with.
    marks: Marks,
}

/// The marks that emphasis is written with.
#[derive(Clone, Copy, Default, PartialEq)]
enum Marks {
    /// Asterisks.
    #[default]
    Asterisks,
    /// Asterisks and underscores in turn: emphasis that is inside emphasis,
    /// or that touches the emphasis before it, has the mark that the other
    /// does not have. It says whether the first has underscores.
    InTurn(bool),
}

/// The marks for the inlines of a paragraph, of a heading or of a cell.
/// Asterisks, unless emphasis is inside emphasis or touches other emphasis
/// and the text with asterisks is not read back as the inlines: then the two
/// marks in turn, if that is read back.
fn marks_for(inlines: &[Inline]) -> Marks {
    /// Whether emphasis is inside emphasis, or two stretches touch.
    fn meet(inlines: &[Inline], within: bool) -> bool {
        let emphasis = |inline: &Inline| matches!(inline, Inline::Emph(_) | Inline::Strong(_));
        inlines
            .windows(2)
            .any(|two| emphasis(&two[0]) && emphasis(&two[1]))
            || inlines.iter().any(|inline| match inline {
                Inline::Emph(content) | Inline::Strong(content) => within || meet(content, true),
                Inline::Strike(content)
                | Inline::Link { content, .. }
                | Inline::Directive { content, .. } => meet(content, within),
                _ => false,
            })
    }
    if !meet(inlines, false) {
        return Marks::Asterisks;
    }
    let paragraph = Block {
        line: 0,
        kind: BlockKind::Paragraph(inlines.to_vec()),
    };
    let read_back = |marks: &Marks| {
        let place = Place {
            marks: *marks,
            ..Place::default()
        };
        let (mut text, mut held) = (String::new(), Vec::new());
        run(&mut text, inlines, place, Ends::Line, &mut held);
        let lines = guarded_lines(&text, &held);
        reads_as(&lines.join("\n"), std::slice::from_ref(&paragraph))
    };
    let marks = [Marks::Asterisks, Marks::InTurn(false), Marks::InTurn(true)];
    marks.into_iter().find(read_back).unwrap_or_default()
}

/// What stands at the two ends of a run of inlines, which says which white
/// space cannot be written there as it is.
#[derive(Clone, Copy, PartialEq)]
enum Ends {
    /// The ends of a line, where a space and a tab are trimmed.
    Line,
    /// The marks of emphasis, which open and close nothing beside white space.
    Marks,
    /// Brackets, which keep what is between them.
    Brackets,
}

/// The mark that each block has if it is a list. A bulleted list has a
/// hyphen, or an asterisk straight after a list with hyphens, which would
/// otherwise go on in it. In the same way a numbered list has a full stop
/// after its numbers, or a parenthesis. `before` is the bullet of the list
/// item that the blocks start, if they start one: a list that comes first in
/// the item has the other bullet, since hyphens alone on a line are a rule.
///
/// With the mark, whether the list is written wide, the content of its
/// items four columns in: so it is before HTML that starts with white
/// space, which would otherwise be far enough in to be of its last item.
fn marks(blocks: &[Block], mut before: Option<char>) -> Vec<(char, bool)> {
    let mark = |(index, block): (usize, &Block)| {
        let BlockKind::List { start, .. } = &block.kind else {
            before = None;
            return ('-', false);
        };
        let mark = match (start, before) {
            (None, Some('-')) => '*',
            (None, _) => '-',
            (Some(_), Some('.')) => ')',
            (Some(_), _) => '.',
        };
        before = Some(mark);
        let next = blocks.get(index + 1).map(|next| &next.kind);
        let wide = matches!(next, Some(BlockKind::Html(text)) if text.starts_with([' ', '\t']));
        (mark, wide)
    };
    blocks.iter().enumerate().map(mark).collect()
}

/// The lines of `blocks`, with a blank line between two blocks. `joins`
/// is set in a `table` directive, where `<` and `^` join cells.
fn blocks_of(blocks: &[Block], joins: bool) -> Vec<String> {
    blocks_after(blocks, joins, None)
}

/// As [`blocks_of`], for the blocks of a list item that has the bullet
/// `bullet`.
fn blocks_after(blocks: &[Block], joins: bool, bullet: Option<char>) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, (block, mark)) in blocks.iter().zip(marks(blocks, bullet)).enumerate() {
        if index > 0 {
            lines.push(String::new());
        }
        block_lines(block, joins, mark, &mut lines);
    }
    lines
}

fn block_lines(block: &Block, joins: bool, mark: (char, bool), lines: &mut Vec<String>) {
    match &block.kind {
        BlockKind::Heading {
            level,
            attrs,
            content,
        } => {
            let place = Place {
                heading: true,
                marks: marks_for(content),
                ..Place::default()
            };
            let mut text = String::new();
            run(&mut text, content, place, Ends::Line, &mut Vec::new());
            let attrs = attributes(attrs);
            let gap = match attrs.is_empty() || content.is_empty() {
                true => "",
                false => " ",
            };
            if text.contains('\n') && *level <= 2 {
                // Over more than one line, a heading is its text and a line
                // under it, which the first two levels have.
                let text = format!("{text}{gap}{attrs}");
                lines.extend(text.split('\n').map(guarded));
                let under = if *level == 1 { "===" } else { "---" };
                lines.push(under.to_string());
            } else {
                // A hash at the end of the text would close the heading.
                if text.ends_with('#') {
                    text.insert(text.len() - 1, '\\');
                }
                let hashes = "#".repeat(usize::from(*level));
                lines.push(format!("{hashes} {text}{gap}{attrs}"));
            }
        }
        BlockKind::Paragraph(content) => {
            let (mut text, mut held) = (String::new(), Vec::new());
            let place = Place {
                marks: marks_for(content),
                ..Place::default()
            };
            run(&mut text, content, place, Ends::Line, &mut held);
            // Text that starts as a definition starts would be read as
            // one, and leave nothing in the paragraph: a label in brackets
            // and a colon. A link starts with a bracket too, and is none.
            let label = matches!(content.first(), Some(Inline::Text(_)))
                && text.starts_with('[')
                && text.contains("]:");
            if label {
                text.insert(0, '\\');
                held.iter_mut().for_each(|at| *at += 1);
            }
            lines.extend(guarded_lines(&text, &held));
        }
        BlockKind::Math { tex } => {
            lines.push("$$".to_string());
            if !tex.is_empty() {
                let shown = |line: &str| match line.trim_start_matches('\\') {
                    marker if marker.starts_with("%PMD:") => format!("\\{line}"),
                    _ => line.to_string(),
                };
                lines.extend(tex.split('\n').map(shown));
            }
            lines.push("$$".to_string());
        }
        BlockKind::Code { info, text, .. } => {
            // Backticks, or tildes where the info string holds a backtick,
            // which it cannot after backticks.
            let (mark, gap) = match info.contains('`') {
                true => (b'~', " "),
                false => (b'`', ""),
            };
            // A line of nothing but the mark, as many as the fence has,
            // would close it, with up to three spaces before them. A tab
            // before them can be as narrow as one space, where the block
            // is in a list item.
            let ticks = |line: &str| {
                let line = line.trim_end_matches([' ', '\t']);
                let rest = line.trim_start_matches([' ', '\t']);
                let before = &line[..line.len() - rest.len()];
                let near = before.len() < 4 || before.contains('\t');
                let all = near && !rest.is_empty() && rest.bytes().all(|b| b == mark);
                if all { rest.len() } else { 0 }
            };
            let longest = text.split('\n').map(ticks).max().unwrap_or(0);
            let fence = char::from(mark).to_string().repeat(3.max(longest + 1));
            lines.push(format!("{fence}{gap}{}", info_string(info)));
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
        BlockKind::List {
            start,
            items,
            ticked,
        } => list(*start, items, ticked, mark, lines),
        BlockKind::Table {
            align, head, rows, ..
        } => {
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
        // HTML is written as it is, and is read as HTML where it is HTML.
        BlockKind::Html(text) => lines.extend(text.split('\n').map(str::to_string)),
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

fn list(
    start: Option<u64>,
    items: &[Vec<Block>],
    ticked: &[Option<bool>],
    (mark, wide): (char, bool),
    lines: &mut Vec<String>,
) {
    // A paragraph, or a paragraph and the list under it. A list whose
    // first item holds nothing is not straight under a paragraph: its
    // marker alone on a line would go on with the paragraph, and a hyphen
    // would make the paragraph a heading.
    let paragraph = |block: &Block| matches!(block.kind, BlockKind::Paragraph(_));
    // HTML that starts with white space is written under the marker too:
    // after the marker on its line, the white space would be the marker's.
    let spaced = |text: &str| text.starts_with([' ', '\t']);
    let alone = |item: &Vec<Block>| match item.first() {
        Some(first) => matches!(&first.kind, BlockKind::Html(text) if spaced(text)),
        None => true,
    };
    let under = |block: &Block| {
        matches!(
            &block.kind,
            BlockKind::List { start: None | Some(1), items, .. }
                if items.first().is_some_and(|item| !alone(item))
        )
    };
    let short = |item: &Vec<Block>| match item.as_slice() {
        [] => true,
        [one] => paragraph(one),
        [one, two] => paragraph(one) && under(two),
        _ => false,
    };
    let tight = items.iter().all(short);
    for (index, item) in items.iter().enumerate() {
        if index > 0 && !tight {
            lines.push(String::new());
        }
        let marker = match start {
            Some(first) => format!("{}{mark} ", first.saturating_add(index as u64)),
            None => format!("{mark} "),
        };
        let marker = match wide {
            true => format!("{marker:<4}"),
            false => marker,
        };
        let inner = if tight {
            let each = item
                .iter()
                .map(|block| blocks_of(std::slice::from_ref(block), false));
            each.flatten().collect()
        } else {
            blocks_after(item, false, start.is_none().then_some(mark))
        };
        // The box of an item comes straight after its marker. The text of
        // a paragraph goes on after it on its line, and anything else
        // starts on the line under it: after a box, a line is text.
        let boxed = pmd_parser::ticked(ticked, index).map(|ticked| match ticked {
            true => "[x]",
            false => "[ ]",
        });
        let under = alone(item) || boxed.is_some() && !item.first().is_some_and(paragraph);
        if under {
            let head = format!("{marker}{}", boxed.unwrap_or(""));
            lines.push(head.trim_end().to_string());
        }
        let indent = " ".repeat(marker.len());
        for (at, line) in inner.into_iter().enumerate() {
            lines.push(match (at, line.as_str(), boxed) {
                // After a hyphen, hyphens would make the line a rule and
                // no item.
                (0, "---", _) if mark == '-' && !under => format!("{marker}***"),
                (0, _, Some(boxed)) if !under => format!("{marker}{boxed} {line}"),
                // Text that starts as a box does is no box after a backslash.
                (0, _, None) if !under && starts_as_box(&line) => format!("{marker}\\{line}"),
                (0, ..) if !under => format!("{marker}{line}"),
                (_, "", _) => String::new(),
                _ => format!("{indent}{line}"),
            });
        }
    }
}

/// Whether a line starts as the box of a list item does: `[ ]`, `[x]` or
/// `[X]`, a tab counting as the space, and then a space, a tab or nothing.
fn starts_as_box(line: &str) -> bool {
    let [b'[', b' ' | b'\t' | b'x' | b'X', b']', after @ ..] = line.as_bytes() else {
        return false;
    };
    matches!(after.first(), None | Some(b' ' | b'\t'))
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
                    marks: marks_for(&cell.content),
                    ..Place::default()
                };
                run(&mut text, &cell.content, place, Ends::Line, &mut Vec::new());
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

/// Writes a run of inlines at the end of `out`. HTML is written as it is,
/// and `held` gets each place in `out` where a line starts inside it.
fn run(out: &mut String, inlines: &[Inline], place: Place, ends: Ends, held: &mut Vec<usize>) {
    let inside = Place {
        bracketed: true,
        ..place
    };
    let is_break = |inline: &Inline| matches!(inline, Inline::SoftBreak | Inline::HardBreak);
    // What is before the inline at `index` and what is after it: the end
    // of a line at a line break, an end of the run, or another inline.
    let beside = |index: Option<usize>| match index.and_then(|index| inlines.get(index)) {
        Some(inline) if is_break(inline) => Ends::Line,
        Some(_) => Ends::Brackets,
        None => ends,
    };
    // Whether the inline before this one is emphasis, and has underscores.
    let mut before: Option<bool> = None;
    for (index, inline) in inlines.iter().enumerate() {
        let touched = before.take();
        match inline {
            Inline::Text(text) => {
                let link = matches!(inlines.get(index + 1), Some(Inline::Link { .. }));
                let ends = (beside(index.checked_sub(1)), beside(Some(index + 1)));
                escaped(out, text, place, link, ends);
            }
            Inline::Strike(content) => {
                out.push_str("~~");
                run(out, content, place, Ends::Marks, held);
                out.push_str("~~");
            }
            Inline::Emph(content) | Inline::Strong(content) => {
                let underscores = match (place.marks, touched) {
                    (Marks::Asterisks, _) => false,
                    (Marks::InTurn(_), Some(underscores)) => !underscores,
                    (Marks::InTurn(first), None) => first,
                };
                let mark = match (underscores, inline) {
                    (false, Inline::Emph(_)) => "*",
                    (false, _) => "**",
                    (true, Inline::Emph(_)) => "_",
                    (true, _) => "__",
                };
                let within = Place {
                    marks: match place.marks {
                        Marks::Asterisks => Marks::Asterisks,
                        Marks::InTurn(_) => Marks::InTurn(!underscores),
                    },
                    ..place
                };
                out.push_str(mark);
                run(out, content, within, Ends::Marks, held);
                out.push_str(mark);
                before = Some(underscores);
            }
            Inline::Code(text) if place.cell => code(out, &text.replace('|', "\\|")),
            Inline::Code(text) => code(out, text),
            Inline::Math { tex, display } => {
                let mark = if *display { "$$" } else { "$" };
                let tex = if place.cell {
                    tex.replace('|', "\\|")
                } else {
                    tex.clone()
                };
                out.push_str(mark);
                out.push_str(&tex);
                out.push_str(mark);
            }
            Inline::Html(text) => {
                let starts = text.match_indices('\n');
                held.extend(starts.map(|(end, _)| out.len() + end + 1));
                out.push_str(text);
            }
            Inline::Link {
                target,
                title,
                content,
            } => {
                if let Some(address) = pointed(target, title, content) {
                    out.push('<');
                    out.push_str(address);
                    out.push('>');
                    continue;
                }
                out.push('[');
                run(out, content, inside, Ends::Brackets, held);
                out.push_str("](");
                destination(out, target, title, place);
                out.push(')');
            }
            Inline::Image { target, title, alt } => {
                out.push_str("![");
                escaped(out, alt, inside, false, (Ends::Brackets, Ends::Brackets));
                out.push_str("](");
                destination(out, target, title, place);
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
                    run(out, content, inside, Ends::Brackets, held);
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
/// start or end something. `link` says that a link follows the text, and
/// `ends` what is before the text and after it. White space that would be
/// lost there, or that would stop emphasis, is written by its number, and so
/// is a line end anywhere, which as it is would end the line.
fn escaped(out: &mut String, text: &str, place: Place, link: bool, ends: (Ends, Ends)) {
    let lost = |ch: char, end: Ends| match end {
        Ends::Line => matches!(ch, ' ' | '\t'),
        Ends::Marks => ch.is_whitespace(),
        Ends::Brackets => false,
    };
    // Whether the run of underscores that the last character was in opens
    // and closes nothing, as inside a word or between two spaces.
    let mut in_word = None;
    for (at, ch) in text.char_indices() {
        let rest = &text[at + ch.len_utf8()..];
        if matches!(ch, '\n' | '\r')
            || at == 0 && lost(ch, ends.0)
            || rest.is_empty() && lost(ch, ends.1)
        {
            out.push_str(&format!("&#{};", u32::from(ch)));
            in_word = None;
            continue;
        }
        if ch != '_' {
            in_word = None;
        }
        let escape = match ch {
            '\\' | '`' | '*' | '~' => true,
            // It is text where it can neither open emphasis nor close it. At
            // either end of the text, what is beside it is not known here.
            '_' => !*in_word.get_or_insert_with(|| {
                let before = text[..at].chars().next_back();
                let after = rest.trim_start_matches('_').chars().next();
                before.is_some()
                    && after.is_some()
                    && flanking('_', before, after) == (false, false)
            }),
            '[' => place.bracketed,
            // It ends what a bracket before it opened, and the target
            // of a link is what comes in parentheses after it.
            ']' => place.bracketed || rest.starts_with('('),
            '|' => place.cell,
            // It can start HTML, which a letter, a slash, an exclamation
            // mark or a question mark follows it in. Or it can start an address: a
            // colon or an at sign comes before the next `>`, and no space
            // does.
            '<' => {
                let html = |next: char| next.is_ascii_alphabetic() || "/!?".contains(next);
                rest.chars().next().is_some_and(html)
                    || rest
                        .split([' ', '\n', '<'])
                        .next()
                        .and_then(|run| run.split_once('>'))
                        .is_some_and(|(address, _)| address.contains([':', '@']))
            }
            '{' => place.heading,
            '&' => names_a_character(rest),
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

/// The info string of a code block, with a backslash before each backslash
/// and each ampersand that would otherwise be read with what follows it. A
/// space or a tab at either end, which would be trimmed, and a line end are
/// written by their numbers.
fn info_string(info: &str) -> String {
    let mut out = String::with_capacity(info.len());
    for (at, ch) in info.char_indices() {
        let rest = &info[at + ch.len_utf8()..];
        let end = at == 0 || rest.is_empty();
        if matches!(ch, '\n' | '\r') || end && matches!(ch, ' ' | '\t') {
            out.push_str(&format!("&#{};", u32::from(ch)));
            continue;
        }
        let escape = match ch {
            '\\' => rest.starts_with(|next: char| next.is_ascii_punctuation()),
            '&' => names_a_character(rest),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// Whether `rest`, after an ampersand, goes on as the name or the number of
/// a character does: letters and digits, with a `#` before them or without,
/// and a semicolon. Which names are names is left to the reader.
fn names_a_character(rest: &str) -> bool {
    let name = rest.strip_prefix('#').unwrap_or(rest);
    let length = name.bytes().take_while(u8::is_ascii_alphanumeric).count();
    length > 0 && name[length..].starts_with(';')
}

/// The length of the directive name that `text` starts with.
fn name_len(text: &str) -> usize {
    if !text.starts_with(|ch: char| ch.is_ascii_lowercase()) {
        return 0;
    }
    let name = |ch: &u8| ch.is_ascii_lowercase() || ch.is_ascii_digit() || *ch == b'-';
    text.bytes().take_while(name).count()
}

/// The lines of a paragraph, each of them guarded but those that start at
/// one of the places `held`, inside HTML, where a backslash would be one
/// more character of the HTML.
///
/// A line that starts with HTML would start a block of HTML, and no
/// backslash can say otherwise. After the first line it is written four
/// spaces in, where a line starts no block and is of the paragraph.
fn guarded_lines(text: &str, held: &[usize]) -> Vec<String> {
    // The text of a line never starts so, with no backslash, and an address
    // between `<` and `>` has other characters after its first letters.
    let html = |line: &str| {
        line.strip_prefix('<').is_some_and(|rest| {
            let name = |ch: char| !ch.is_ascii_alphanumeric() && ch != '-';
            let after = rest.trim_start_matches(|ch| !name(ch));
            rest.starts_with(['!', '?', '/'])
                || after.len() < rest.len()
                    && (after.is_empty() || after.starts_with([' ', '\t', '>', '/']))
        })
    };
    let mut start = 0;
    let lines = text.split('\n').map(|line| {
        let at = start;
        start += line.len() + 1;
        match held.binary_search(&at) {
            Ok(_) => line.to_string(),
            Err(_) if at > 0 && html(line) => format!("    {line}"),
            Err(_) => guarded(line),
        }
    });
    lines.collect()
}

/// A line of a paragraph, with a backslash where its start would otherwise
/// be the start of another block or of a section.
fn guarded(line: &str) -> String {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    // Three or more of one mark, with spaces between them or with none.
    let mut marks = line.bytes().filter(|b| !matches!(b, b' ' | b'\t'));
    let mark = marks.next().filter(|b| matches!(b, b'-' | b'*' | b'_'));
    let rule = mark.is_some_and(|mark| marks.clone().all(|b| b == mark) && marks.count() >= 2);
    // Under a line of text, a line of hyphens or of equals signs would make
    // a heading of it.
    let under = |ch: u8| !line.is_empty() && line.bytes().all(|b| b == ch);
    let rule = rule || under(b'-') || under(b'=');
    let numbered = (1..=9).contains(&digits)
        && matches!(
            &line.as_bytes()[digits..],
            [b'.' | b')'] | [b'.' | b')', b' ' | b'\t', ..]
        );
    let after = &line[hashes..];
    let first = (1..=6).contains(&hashes) && (after.is_empty() || after.starts_with([' ', '\t']))
        || line.starts_with(['>', '|'])
        || line.starts_with("+ ")
        || line.starts_with("- ")
        || line.starts_with("+\t")
        || line.starts_with("-\t")
        || line == "+"
        || line == "-"
        || rule
        || line.starts_with("~~~")
        || line.starts_with("::")
        || line.starts_with("%PMD:");
    // Under a line of text with as many cells, a line of dashes, colons and
    // pipes would make a table of the two.
    let of_one = |b: u8| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t');
    let delimits = line.contains('|') && line.bytes().all(of_one);
    match (first, numbered) {
        (true, _) => format!("\\{line}"),
        (_, true) => format!("{}\\{}", &line[..digits], &line[digits..]),
        _ if delimits => {
            let blanks = line.len() - line.trim_start_matches([' ', '\t']).len();
            format!("{}\\{}", &line[..blanks], &line[blanks..])
        }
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

/// What is written between `<` and `>` for a link whose text is its
/// address: the target, or an e-mail address whose target is the address
/// after `mailto:`. It is `None` for a link with a title, and for an address
/// with a character that is read in another way there than in a target.
fn pointed<'a>(target: &'a str, title: &str, content: &[Inline]) -> Option<&'a str> {
    let [Inline::Text(text)] = content else {
        return None;
    };
    if !title.is_empty() {
        return None;
    }
    let letter = |ch: char| ch.is_ascii_alphanumeric();
    if text == target {
        let (scheme, rest) = target.split_once(':')?;
        let named = (2..=32).contains(&scheme.len())
            && scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
            && scheme.chars().all(|ch| letter(ch) || "+.-".contains(ch));
        let plain = |ch: char| ch.is_ascii_graphic() && !"<>\\&|`".contains(ch);
        return (named && rest.chars().all(plain)).then_some(target);
    }
    let address = target
        .strip_prefix("mailto:")
        .filter(|address| address == text)?;
    let (name, host) = address.split_once('@')?;
    let part = |part: &str| {
        (1..=63).contains(&part.len())
            && part.starts_with(letter)
            && part.ends_with(letter)
            && part.chars().all(|ch| letter(ch) || ch == '-')
    };
    let named = !name.is_empty() && name.chars().all(|ch| letter(ch) || "._+-".contains(ch));
    (named && host.split('.').all(part)).then_some(address)
}

/// The target of a link or of an image and its title, with a backslash
/// before each character that would otherwise end them or be read with what
/// follows. A target that holds a space or a tab is written between `<` and
/// `>`, and so is an empty one before a title, which would be read as the
/// target. The title is between double quotes, on one line.
fn destination(out: &mut String, target: &str, title: &str, place: Place) {
    let angled = target.contains([' ', '\t']) || target.is_empty() && !title.is_empty();
    if angled {
        out.push('<');
    }
    for (at, ch) in target.char_indices() {
        let escape = match ch {
            '\\' => true,
            '(' | ')' => !angled,
            '<' => angled || at == 0,
            '>' => angled,
            '|' => place.cell,
            '&' => names_a_character(&target[at + 1..]),
            _ => false,
        };
        if escape {
            out.push('\\');
        }
        out.push(ch);
    }
    if angled {
        out.push('>');
    }
    if title.is_empty() {
        return;
    }
    out.push_str(" \"");
    for (at, ch) in title.char_indices() {
        match ch {
            '\n' => out.push_str("&#10;"),
            '"' | '\\' | '`' => out.extend(['\\', ch]),
            '|' if place.cell => out.push_str("\\|"),
            '&' if names_a_character(&title[at + 1..]) => out.push_str("\\&"),
            _ => out.push(ch),
        }
    }
    out.push('"');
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
