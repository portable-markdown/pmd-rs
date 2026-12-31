use std::borrow::Cow;

use crate::ast::{Align, Attrs, Block, BlockKind, Cell, Definition, Inline, Join, TableRow};
use crate::attrs::{parse_attrs, split_trailing_attrs};
use crate::definitions::Definitions;
use crate::entities::unescaped;
use crate::error::Error;
use crate::html;
use crate::inline::parse_inlines;
use crate::unicode::is_letter_or_digit;

/// Quotes, list items and directives nested deeper than this are an error.
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy)]
struct Line<'a> {
    no: usize,
    text: &'a str,
    /// Whether it lacks the marks of a quote or a list item that holds it, as
    /// a line that goes on with a paragraph can. No row of a table does.
    unmarked: bool,
}

impl<'a> Line<'a> {
    fn new(no: usize, text: &'a str) -> Self {
        let unmarked = false;
        Line { no, text, unmarked }
    }
}

/// What is left of a line after the marks of the blocks that hold it.
#[derive(Clone, Copy)]
struct Rest<'a> {
    /// The spaces that stand before `text`: what is left of a tab of which
    /// a part was taken.
    pad: usize,
    /// The column that `text` starts in. A tab reaches the next column that
    /// is a multiple of four.
    col: usize,
    text: &'a str,
}

impl<'a> Rest<'a> {
    /// By how many columns the text is indented, and what follows the
    /// spaces and tabs that indent it.
    fn indent(self) -> (usize, Rest<'a>) {
        let mut col = self.col;
        let mut bytes = 0;
        for byte in self.text.bytes() {
            match byte {
                b' ' => col += 1,
                b'\t' => col += 4 - col % 4,
                _ => break,
            }
            bytes += 1;
        }
        let text = &self.text[bytes..];
        (self.pad + col - self.col, Rest { pad: 0, col, text })
    }

    /// What is left without `columns` columns of what indents it, or
    /// without all of it if that is less.
    fn skip(mut self, mut columns: usize) -> Rest<'a> {
        let taken = self.pad.min(columns);
        self.pad -= taken;
        columns -= taken;
        while columns > 0 {
            let width = match self.text.as_bytes().first() {
                Some(b' ') => 1,
                Some(b'\t') => 4 - self.col % 4,
                _ => break,
            };
            self.text = &self.text[1..];
            self.col += width;
            self.pad = width.saturating_sub(columns);
            columns = columns.saturating_sub(width);
        }
        self
    }

    /// What follows a mark of `bytes` bytes that the text starts with.
    fn after(self, bytes: usize) -> Rest<'a> {
        let text = &self.text[bytes..];
        let col = self.col + bytes;
        Rest { pad: 0, col, text }
    }
}

/// What a line that is not blank starts.
enum Start<'a> {
    /// The character of a code block's fence, how many open it, and its info string.
    Fence(u8, usize, &'a str),
    /// A line of this many colons: the first or the last of a directive.
    Container(usize),
    Leaf(String, Attrs),
    /// Two colons and nothing else.
    TwoColons,
    Heading(u8, &'a str),
    Rule,
    /// HTML, and how its block ends.
    Html(html::Ends),
    Quote,
    /// A list item: the mark of its list, its number, and the width of its marker.
    Item(u8, Option<u64>, usize),
    Paragraph,
}

/// A block that holds blocks and is still open.
struct Holder {
    kind: Holding,
    /// The line it starts on.
    line: usize,
    blocks: Vec<Block>,
    /// The mark of the list that the last of `blocks` is, while an item can
    /// still join it.
    list: Option<u8>,
    /// Whether it has held a paragraph that was definitions and nothing else,
    /// which leaves no block.
    defined: bool,
    /// For a list item, whether it has a box, and whether the box is ticked.
    ticked: Option<bool>,
}

enum Holding {
    Body,
    Quote,
    /// A list item: the mark of its list, the number it is written with, and
    /// by how many spaces its content is indented.
    Item(u8, Option<u64>, usize),
    Directive(String, Attrs),
}

/// The block that the lines go to, which holds no blocks.
#[derive(Default)]
enum Leaf<'a> {
    #[default]
    None,
    /// The lines of a paragraph, as they are after the marks of what holds it.
    Paragraph(Vec<Line<'a>>),
    Code {
        line: usize,
        fence: (u8, usize),
        /// By how many columns its first line is indented.
        indent: usize,
        info: &'a str,
        lines: Vec<Cow<'a, str>>,
    },
    /// A code block of indented lines: the line it starts on, and its lines
    /// without the four columns that indent them, the blank ones among them.
    Indented(usize, Vec<Cow<'a, str>>),
    /// HTML: the line it starts on, how it ends, and its lines as they are
    /// after the marks of what holds it.
    Html {
        line: usize,
        ends: html::Ends,
        lines: Vec<Cow<'a, str>>,
    },
    /// The rows of a table, the delimiter row among them.
    Table(Vec<Line<'a>>),
}

/// Reads a body one line after another. `open` is the blocks that hold the
/// next line, the body first and the innermost last, and `leaf` is the
/// block of the innermost that is still taking lines.
struct Reader<'a> {
    open: Vec<Holder>,
    leaf: Leaf<'a>,
    /// The definitions that a link or an image by reference names. With
    /// none, the body is read for its definitions alone: the text of its
    /// paragraphs, headings and tables is not read.
    named: Option<&'a Definitions>,
    /// The definitions that the paragraphs read so far start with.
    found: Definitions,
    /// Whether the paragraph that is open starts after the box of its list
    /// item: its text starts with no definition.
    boxed: bool,
}

/// Reads a body. A link by reference can name a definition that comes after
/// it, so the definitions are looked for first: the lines are read once for
/// them alone, which finds the paragraphs and reads no text. A definition
/// has a bracket and a colon after its name, and a body with none of those,
/// as most are, is read once.
pub(crate) fn parse_body(
    content: &str,
    first_line: usize,
) -> Result<(Vec<Block>, Vec<Definition>), Error> {
    // CommonMark reads U+0000 as U+FFFD. No valid file has one.
    let replaced;
    let content = match content.contains('\0') {
        true => {
            replaced = content.replace('\0', "\u{fffd}");
            &replaced
        }
        false => content,
    };
    let mut named = Definitions::default();
    if content.contains("]:") {
        // A body that is refused is refused below, for its first error.
        if let Ok((_, found)) = read(content, first_line, None) {
            named = found;
        }
    }
    let (blocks, _) = read(content, first_line, Some(&named))?;
    Ok((blocks, named.into_list()))
}

/// Reads a body in which links and images by reference name the definitions
/// `named`: its blocks, and the definitions that it holds. With no `named`,
/// the blocks are there with no text in them.
fn read(
    content: &str,
    first_line: usize,
    named: Option<&Definitions>,
) -> Result<(Vec<Block>, Definitions), Error> {
    let mut reader = Reader {
        open: vec![Holder {
            kind: Holding::Body,
            line: first_line,
            blocks: Vec::new(),
            list: None,
            defined: false,
            ticked: None,
        }],
        leaf: Leaf::None,
        named,
        found: Definitions::default(),
        boxed: false,
    };
    if !content.is_empty() {
        for (i, text) in content.split('\n').enumerate() {
            reader.line(first_line + i, text)?;
        }
    }
    reader.close_to(1)?;
    reader.close_leaf()?;
    let blocks = reader.open.pop().map(|body| body.blocks);
    Ok((blocks.unwrap_or_default(), reader.found))
}

impl<'a> Reader<'a> {
    /// Reads one line.
    fn line(&mut self, no: usize, text: &'a str) -> Result<(), Error> {
        // The open blocks that the line goes on, the body among them, and
        // what is left of the line after their marks.
        let mut rest = Rest {
            pad: 0,
            col: 0,
            text,
        };
        let mut held = 1;
        while held < self.open.len() {
            match self.open[held].kind {
                Holding::Quote => match quoted(rest) {
                    Some(after) => rest = after,
                    None => break,
                },
                Holding::Item(_, _, width) => {
                    let blank = is_blank(rest.text);
                    // An item starts with one blank line at most: a blank
                    // line ends an item that holds nothing yet.
                    let nothing = held + 1 == self.open.len()
                        && self.open[held].blocks.is_empty()
                        && !self.open[held].defined
                        && self.open[held].ticked.is_none()
                        && matches!(self.leaf, Leaf::None);
                    if blank && nothing {
                        break;
                    }
                    if rest.indent().0 >= width {
                        rest = rest.skip(width);
                    } else if blank {
                        rest = rest.indent().1;
                    } else {
                        break;
                    }
                }
                Holding::Directive(..) | Holding::Body => {}
            }
            held += 1;
        }
        if held < self.open.len() {
            // A line of a paragraph need not have the marks of what holds
            // the paragraph: if it starts no block, the paragraph goes on.
            if let Leaf::Paragraph(lines) = &mut self.leaf
                && let Some(text) = goes_on(rest)
            {
                let unmarked = true;
                lines.push(Line { no, text, unmarked });
                return Ok(());
            }
            self.close_to(held)?;
        }

        if let Leaf::Code {
            fence,
            indent,
            lines,
            ..
        } = &mut self.leaf
        {
            if is_closer(rest, fence.0, fence.1) {
                let Leaf::Code {
                    line, info, lines, ..
                } = std::mem::take(&mut self.leaf)
                else {
                    unreachable!()
                };
                let kind = BlockKind::Code {
                    info: unescaped(info),
                    text: lines.join("\n"),
                    open: false,
                };
                self.push(line, kind);
            } else {
                // What indents the first line of the block is not of its
                // text, on any of its lines. Of a tab that is wider than
                // what a line loses, the columns left are spaces of the text.
                let line = rest.skip(*indent);
                lines.push(match line.pad {
                    0 => Cow::Borrowed(code_line(line.text)),
                    pad => Cow::Owned(format!("{}{}", " ".repeat(pad), line.text)),
                });
            }
            return Ok(());
        }
        if let Leaf::Indented(_, lines) = &mut self.leaf {
            // It goes on with lines that are indented as its first, and
            // with blank lines, which may turn out to be after it.
            if is_blank(rest.text) || rest.indent().0 >= 4 {
                lines.push(indented(rest));
                return Ok(());
            }
            self.close_leaf()?;
        }
        if let Leaf::Html { ends, lines, .. } = &mut self.leaf {
            // It ends with the line that holds its end, which can be many
            // blank lines later, or before a blank line. In a directive it
            // ends before the line that closes the directive, at the latest.
            let (spaces, after) = rest.indent();
            let colons = run(after.text, b':');
            let closes = spaces < 4 && colons >= 3 && is_blank(&after.text[colons..]);
            let held =
                matches!(self.open.last(), Some(top) if matches!(top.kind, Holding::Directive(..)));
            let to_blank = matches!(ends, html::Ends::Blank(_));
            if !(closes && held || to_blank && is_blank(rest.text)) {
                lines.push(written(rest));
                if html::block_ends(*ends, rest.text) {
                    self.close_leaf()?;
                }
                return Ok(());
            }
        }
        if is_blank(rest.text) {
            return self.close_leaf();
        }
        if let Leaf::Table(rows) = &mut self.leaf {
            // A table goes on to a blank line or to the start of another
            // block: a line of text is a row of it, with a pipe or without.
            let (indent, row) = rest.indent();
            let text = row.text;
            if indent < 4
                && (text.starts_with('|') || matches!(start_of(text, false), Start::Paragraph))
            {
                rows.push(Line::new(no, text));
                return Ok(());
            }
            self.close_leaf()?;
        }

        // What the line starts. A quote and a list item start on the line
        // what the rest of it starts.
        // Whether the paragraph over the line was definitions and nothing
        // else: no heading comes of it, and the line starts what it would
        // start in a paragraph, which is text unless it is a rule.
        let mut emptied = false;
        loop {
            let in_paragraph = emptied || matches!(self.leaf, Leaf::Paragraph(_));
            // Up to three spaces before a block say nothing.
            let (spaces, after) = rest.indent();
            let t = after.text;
            if spaces >= 4 {
                // With four, the line is text of the paragraph that is
                // open, and with none open it starts a code block. It is no
                // delimiter row of a table.
                if in_paragraph {
                    self.add_text(Line::new(no, t));
                } else {
                    self.leaf = Leaf::Indented(no, vec![indented(rest)]);
                }
                return Ok(());
            }
            if in_paragraph
                && !emptied
                && let Some(level) = underline(t)
            {
                // A line of `=` or of `-` under the text makes it a heading.
                let Leaf::Paragraph(lines) = std::mem::take(&mut self.leaf) else {
                    unreachable!()
                };
                let text = joined(&lines);
                let boxed = std::mem::take(&mut self.boxed);
                let Some((line, text)) = self.defined(lines[0].no, &text, boxed) else {
                    emptied = true;
                    continue;
                };
                let (content, attrs) = split_trailing_attrs(text);
                let kind = BlockKind::Heading {
                    level,
                    attrs,
                    content: self.inlines(content),
                };
                self.push(line, kind);
                return Ok(());
            }
            match start_of(t, in_paragraph) {
                Start::Fence(ch, n, info) => {
                    self.close_leaf()?;
                    self.leaf = Leaf::Code {
                        line: no,
                        fence: (ch, n),
                        indent: spaces,
                        info,
                        lines: Vec::new(),
                    };
                }
                Start::Container(n) if is_blank(&t[n..]) => {
                    self.close_leaf()?;
                    let closed = self
                        .open
                        .pop_if(|top| matches!(top.kind, Holding::Directive(..)));
                    let Some(Holder {
                        kind: Holding::Directive(name, attrs),
                        line,
                        blocks: mut children,
                        ..
                    }) = closed
                    else {
                        return Err(Error::new(
                            no,
                            "bad-directive",
                            "this line closes a directive, but none is open",
                        ));
                    };
                    if name == "table" {
                        children.iter_mut().for_each(join_cells);
                    }
                    let kind = BlockKind::Directive {
                        name,
                        attrs,
                        children,
                    };
                    self.push(line, kind);
                }
                Start::Container(n) => {
                    let (name, attrs) = directive_head(&t[n..])
                        .ok_or_else(|| Error::new(no, "bad-directive", no_head(&t[n..])))?;
                    self.close_leaf()?;
                    self.hold(Holding::Directive(name, attrs), no)?;
                }
                Start::Leaf(name, attrs) => {
                    self.close_leaf()?;
                    let kind = BlockKind::Directive {
                        name,
                        attrs,
                        children: Vec::new(),
                    };
                    self.push(no, kind);
                }
                Start::TwoColons => {
                    return Err(Error::new(
                        no,
                        "bad-directive",
                        "two colons alone close nothing: `:::` closes a directive, and `\\::` is text",
                    ));
                }
                Start::Heading(level, text) => {
                    self.close_leaf()?;
                    let (content, attrs) = split_trailing_attrs(text);
                    let kind = BlockKind::Heading {
                        level,
                        attrs,
                        content: self.inlines(without_closing(content)),
                    };
                    self.push(no, kind);
                }
                Start::Rule => {
                    self.close_leaf()?;
                    self.push(no, BlockKind::Rule);
                }
                Start::Html(ends) => {
                    self.close_leaf()?;
                    self.leaf = Leaf::Html {
                        line: no,
                        ends,
                        lines: vec![written(rest)],
                    };
                    // Its end can be on its first line.
                    if html::block_ends(ends, t) {
                        self.close_leaf()?;
                    }
                }
                Start::Quote => {
                    self.close_leaf()?;
                    self.hold(Holding::Quote, no)?;
                    rest = after.after(1).skip(1);
                    if !is_blank(rest.text) {
                        continue;
                    }
                }
                Start::Item(mark, number, width) => {
                    self.close_leaf()?;
                    // The content of the item is as far in as the text
                    // after the marker is, which starts one to four columns
                    // after it. With more, or with nothing on the line, the
                    // content starts one column after the marker.
                    let after = after.after(width);
                    let (more, text) = after.indent();
                    let (more, next) = match more {
                        1..=4 if !text.text.is_empty() => (more, text),
                        _ => (1, after.skip(1)),
                    };
                    self.hold(Holding::Item(mark, number, spaces + width + more), no)?;
                    rest = next;
                    if let Some((ticked, text)) = task_box(rest.text) {
                        // The item has a box, and what follows the box on
                        // its line is text, whatever it starts with. With
                        // nothing there, the next line starts a block.
                        if let Some(top) = self.open.last_mut() {
                            top.ticked = Some(ticked);
                        }
                        if !text.is_empty() {
                            self.boxed = true;
                            self.text(Line::new(no, text));
                        }
                    } else if !is_blank(rest.text) {
                        continue;
                    }
                }
                Start::Paragraph => self.text(Line::new(no, t)),
            }
            return Ok(());
        }
    }

    /// Adds a line to the paragraph that is open, or opens one.
    fn add_text(&mut self, line: Line<'a>) {
        match &mut self.leaf {
            Leaf::Paragraph(lines) => lines.push(line),
            leaf => *leaf = Leaf::Paragraph(vec![line]),
        }
    }

    /// Adds a line of text to the paragraph that is open, or opens one. A
    /// delimiter row under a line that has as many cells as it has makes a
    /// table of them, and what the paragraph has above them stays a
    /// paragraph. With no such line above it, a delimiter row is a line of
    /// the paragraph.
    fn text(&mut self, line: Line<'a>) {
        self.add_text(line);
        let Leaf::Paragraph(lines) = &mut self.leaf else {
            return;
        };
        if lines.len() < 2 || !may_delimit(line.text) {
            return;
        }
        let Some((columns, _)) = delimiter_row(line.text) else {
            return;
        };
        // The line straight above it is a header row if it has a pipe and
        // the delimiter row's number of cells.
        let columns = columns.len();
        let last = lines[lines.len() - 2];
        let header = split_row(last.text);
        if last.unmarked || !header.pipes || header.cells.len() != columns {
            return;
        }
        // So are the rows straight above that one that have a pipe at both
        // ends and as many cells. Each row is looked at once: the first
        // that is not one stops the search, and the table ends the
        // paragraph.
        let mut above = 1;
        for line in lines.iter().rev().skip(2) {
            if line.unmarked || !line.text.starts_with('|') {
                break;
            }
            let row = split_row(line.text);
            if row.bare || row.cells.len() != columns {
                break;
            }
            above += 1;
        }
        let rows = lines.split_off(lines.len() - above - 1);
        if !lines.is_empty() {
            let lines = std::mem::take(lines);
            self.paragraph(&lines);
        }
        self.boxed = false;
        self.leaf = Leaf::Table(rows);
    }

    /// Adds a block to the innermost open block.
    fn push(&mut self, line: usize, kind: BlockKind) {
        if let Some(top) = self.open.last_mut() {
            top.blocks.push(Block { line, kind });
            top.list = None;
        }
    }

    fn paragraph(&mut self, lines: &[Line<'a>]) {
        let text = joined(lines);
        let boxed = std::mem::take(&mut self.boxed);
        if let Some((line, text)) = self.defined(lines[0].no, &text, boxed) {
            let kind = BlockKind::Paragraph(self.inlines(text));
            self.push(line, kind);
        }
    }

    /// The content of a paragraph or of a heading, read unless the body is
    /// read for its definitions alone.
    fn inlines(&self, text: &str) -> Vec<Inline> {
        self.named
            .map_or_else(Vec::new, |named| parse_inlines(text, named))
    }

    /// Takes the definitions that the lines of a paragraph start with, which
    /// leave nothing in the tree. `text` is the lines, and the first of them
    /// is line `line`. Gives the text that is left, with the line it starts
    /// on, or nothing if the lines were definitions and nothing else. After
    /// the box of a list item, `boxed`, the lines start with no definition.
    fn defined<'t>(&mut self, line: usize, text: &'t str, boxed: bool) -> Option<(usize, &'t str)> {
        let start = match boxed {
            true => 0,
            false => self.found.leading(text, line),
        };
        // The spaces that end a line stay, but for the last line: two or
        // more of them before a line end are a hard break.
        let rest = text[start..].trim_start_matches(BLANKS);
        let rest = rest.trim_end_matches(BLANKS);
        if rest.is_empty() {
            // No block, but what was there is not of the list before it,
            // and an item that holds it does not start with a blank line.
            if let Some(top) = self.open.last_mut() {
                top.list = None;
                top.defined = true;
            }
            return None;
        }
        Some((line + text[..start].matches('\n').count(), rest))
    }

    /// Opens a block that holds blocks.
    fn hold(&mut self, kind: Holding, line: usize) -> Result<(), Error> {
        if self.open.len() > MAX_DEPTH {
            return Err(Error::new(
                line,
                "too-deep",
                format!("blocks are nested more than {MAX_DEPTH} levels deep"),
            ));
        }
        self.open.push(Holder {
            kind,
            line,
            blocks: Vec::new(),
            list: None,
            defined: false,
            ticked: None,
        });
        Ok(())
    }

    /// Ends the block that is taking lines.
    fn close_leaf(&mut self) -> Result<(), Error> {
        match std::mem::take(&mut self.leaf) {
            Leaf::None => {}
            Leaf::Paragraph(lines) => self.paragraph(&lines),
            Leaf::Indented(line, mut lines) => {
                // The blank lines after its last line are not of it.
                while lines.last().is_some_and(|line| is_blank(line)) {
                    lines.pop();
                }
                let kind = BlockKind::Code {
                    info: String::new(),
                    text: lines.join("\n"),
                    open: false,
                };
                self.push(line, kind);
            }
            Leaf::Html {
                line, mut lines, ..
            } => {
                // With no end, it ends with what holds it, and the blank
                // lines after its last line are not of it.
                while lines.last().is_some_and(|line| is_blank(line)) {
                    lines.pop();
                }
                self.push(line, BlockKind::Html(lines.join("\n")));
            }
            Leaf::Code {
                line, info, lines, ..
            } => {
                // With no closing line, it ends with what holds it, and it
                // keeps the blank lines that came.
                let kind = BlockKind::Code {
                    info: unescaped(info),
                    text: lines.join("\n"),
                    open: true,
                };
                self.push(line, kind);
            }
            Leaf::Table(rows) => {
                // Read for its definitions alone, a body has a block where
                // each table is, and what the block is makes no difference.
                let kind = match self.named {
                    Some(named) => parse_table(&rows, named),
                    None => BlockKind::Rule,
                };
                self.push(rows[0].no, kind);
            }
        }
        Ok(())
    }

    /// Ends the open blocks beyond the first `held`. A directive ends only
    /// with its closing line, so ending one here is an error.
    fn close_to(&mut self, held: usize) -> Result<(), Error> {
        while self.open.len() > held.max(1) {
            self.close_leaf()?;
            let Some(Holder {
                kind,
                line,
                blocks,
                ticked: boxed,
                ..
            }) = self.open.pop()
            else {
                break;
            };
            match kind {
                Holding::Body => {}
                Holding::Quote => self.push(line, BlockKind::Quote(blocks)),
                Holding::Item(mark, start, _) => {
                    let Some(top) = self.open.last_mut() else {
                        break;
                    };
                    // Items are of one list as long as their marks are the same.
                    match top.blocks.last_mut() {
                        Some(Block {
                            kind: BlockKind::List { items, ticked, .. },
                            ..
                        }) if top.list == Some(mark) => {
                            // A list has an entry for each item from its
                            // first box on.
                            if boxed.is_some() || !ticked.is_empty() {
                                ticked.resize(items.len(), None);
                                ticked.push(boxed);
                            }
                            items.push(blocks);
                        }
                        _ => {
                            let items = vec![blocks];
                            let ticked = boxed.map(|ticked| vec![Some(ticked)]);
                            top.blocks.push(Block {
                                line,
                                kind: BlockKind::List {
                                    start,
                                    items,
                                    ticked: ticked.unwrap_or_default(),
                                },
                            });
                            top.list = Some(mark);
                        }
                    }
                }
                Holding::Directive(name, _) => {
                    // A code block with no closing line takes the line that
                    // would close the directive, so the error names it.
                    let message = match open_code(&blocks) {
                        Some(code) => format!(
                            "`{name}` directive is never closed, and neither is the code \
                             block of line {code} in it"
                        ),
                        None => format!("`{name}` directive is never closed"),
                    };
                    return Err(Error::new(line, "unclosed-directive", message));
                }
            }
        }
        Ok(())
    }
}

/// The line of the code block with no closing line that `blocks` end with,
/// in whatever the last of them holds.
fn open_code(blocks: &[Block]) -> Option<usize> {
    let last = blocks.last()?;
    match &last.kind {
        BlockKind::Code { open: true, .. } => Some(last.line),
        BlockKind::Quote(children) | BlockKind::Directive { children, .. } => open_code(children),
        BlockKind::List { items, .. } => open_code(items.last()?),
        _ => None,
    }
}

/// The lines of a paragraph as one text.
fn joined(lines: &[Line<'_>]) -> String {
    let texts: Vec<&str> = lines.iter().map(|line| line.text).collect();
    texts.join("\n")
}

/// A line as it is written, after the marks of what holds it. Of a tab of
/// which a part was taken, the columns left are spaces.
fn written(rest: Rest<'_>) -> Cow<'_, str> {
    match rest.pad {
        0 => Cow::Borrowed(rest.text),
        pad => Cow::Owned(format!("{}{}", " ".repeat(pad), rest.text)),
    }
}

/// A line of a code block of indented lines: the line without four columns
/// of what indents it, or without all of it if it is blank and has less.
/// Of a tab that is wider than what the line loses, the columns left are
/// spaces.
fn indented(rest: Rest<'_>) -> Cow<'_, str> {
    let line = rest.skip(4);
    match line.pad {
        0 => Cow::Borrowed(line.text),
        pad => Cow::Owned(format!("{}{}", " ".repeat(pad), line.text)),
    }
}

/// What follows the `>` of a quote and the space after it, on a line that
/// has the mark with no more than three spaces before it.
fn quoted(rest: Rest<'_>) -> Option<Rest<'_>> {
    let (indent, mark) = rest.indent();
    (indent < 4 && mark.text.starts_with('>')).then(|| mark.after(1).skip(1))
}

/// The text of a line that lacks the marks of an open block, if the line
/// goes on with the paragraph in it: one that is not blank and starts no
/// block. Indented by four columns or more, a line starts none.
fn goes_on(rest: Rest<'_>) -> Option<&str> {
    let (indent, Rest { text, .. }) = rest.indent();
    // HTML that a paragraph does not end for does not end this one either.
    let start = start_of(text, false);
    let starts_none = matches!(
        start,
        Start::Paragraph | Start::Html(html::Ends::Blank(true))
    );
    let on = !text.is_empty() && (indent >= 4 || starts_none);
    on.then_some(text)
}

/// Decides what a line starts that is not blank and has no indentation.
/// Inside a paragraph, an ordered list interrupts only when it starts at 1,
/// so "1986. A year" stays text, and an item with nothing after its marker
/// does not interrupt at all.
fn start_of(t: &str, in_paragraph: bool) -> Start<'_> {
    if let Some(ends) = html::block_start(t)
        && !(in_paragraph && ends == html::Ends::Blank(true))
    {
        return Start::Html(ends);
    }
    if let Some((ch, n, info)) = fence_open(t) {
        return Start::Fence(ch, n, info);
    }
    let colons = run(t, b':');
    if colons >= 3 {
        return Start::Container(colons);
    }
    if colons == 2 {
        if is_blank(&t[2..]) {
            return Start::TwoColons;
        }
        if let Some((name, attrs)) = directive_head(&t[2..]) {
            return Start::Leaf(name, attrs);
        }
    }
    if let Some((level, rest)) = heading(t) {
        return Start::Heading(level, rest);
    }
    if is_rule(t) {
        return Start::Rule;
    }
    if t.starts_with('>') {
        return Start::Quote;
    }
    if let Some((mark, number, width)) = list_marker(t) {
        let empty = is_blank(&t[width..]);
        if !in_paragraph || !empty && number.is_none_or(|n| n == 1) {
            return Start::Item(mark, number, width);
        }
    }
    Start::Paragraph
}

/// The level of the heading that a line under a paragraph makes of it: 1 for
/// a line of `=` and 2 for a line of `-`, of any length.
fn underline(t: &str) -> Option<u8> {
    let t = t.trim_end_matches([' ', '\t']);
    let of = |ch: u8| !t.is_empty() && t.bytes().all(|b| b == ch);
    if of(b'=') {
        Some(1)
    } else {
        of(b'-').then_some(2)
    }
}

/// A rule: three or more hyphens, asterisks or underscores, all the same,
/// and nothing else on the line but spaces and tabs.
fn is_rule(t: &str) -> bool {
    let mut marks = t.bytes().filter(|b| !matches!(b, b' ' | b'\t'));
    match marks.next() {
        Some(first @ (b'-' | b'*' | b'_')) => {
            let mut count = 1;
            marks.all(|mark| {
                count += 1;
                mark == first
            }) && count >= 3
        }
        _ => false,
    }
}

/// What a line is trimmed of: a space and a tab, and no other white space.
const BLANKS: [char; 2] = [' ', '\t'];

fn is_blank(t: &str) -> bool {
    t.bytes().all(|b| b == b' ' || b == b'\t')
}

fn run(t: &str, ch: u8) -> usize {
    t.bytes().take_while(|&b| b == ch).count()
}

/// A line of a code block as the block holds it. A line that begins with
/// backslashes and then `%PMD:` holds one backslash fewer, which is how a
/// code block shows a section marker.
fn code_line(t: &str) -> &str {
    let slashes = run(t, b'\\');
    if slashes > 0 && t[slashes..].starts_with("%PMD:") {
        &t[1..]
    } else {
        t
    }
}

/// The line that opens a code block: three or more backticks or tildes, then
/// an info string, which holds no backtick after backticks. It gives the
/// character, how many there are, and the info string.
fn fence_open(t: &str) -> Option<(u8, usize, &str)> {
    let ch = *t.as_bytes().first().filter(|b| matches!(b, b'`' | b'~'))?;
    let n = run(t, ch);
    let info = t[n..].trim_matches(BLANKS);
    (n >= 3 && !(ch == b'`' && info.contains('`'))).then_some((ch, n, info))
}

/// A line that closes a code block opened by `n` of `ch`: at least as many
/// of them, with no more than three spaces before them and nothing else.
fn is_closer(rest: Rest<'_>, ch: u8, n: usize) -> bool {
    let (indent, Rest { text, .. }) = rest.indent();
    let t = text.trim_end_matches(BLANKS);
    indent < 4 && t.len() >= n && run(t, ch) == t.len()
}

/// The level of a heading and what follows its hashes: a space or a tab
/// and the rest of the line, or nothing.
fn heading(t: &str) -> Option<(u8, &str)> {
    let n = run(t, b'#');
    let rest = &t[n..];
    let starts = rest.is_empty() || rest.starts_with([' ', '\t']);
    ((1..=6).contains(&n) && starts).then(|| (n as u8, rest.trim_matches([' ', '\t'])))
}

/// The text of a heading without the hashes that close it: a run of them at
/// its end, with a space or a tab before it or with nothing.
fn without_closing(text: &str) -> &str {
    let before = text.trim_end_matches('#');
    if before.is_empty() || before.len() < text.len() && before.ends_with([' ', '\t']) {
        before.trim_end_matches([' ', '\t'])
    } else {
        text
    }
}

/// Whether `name` can be the name of a directive that is a block: letters and
/// digits of any script but `A` to `Z`, and `-`. It does not start with `0`
/// to `9` or with `-` (section 3.1 of `SPEC.md`).
///
/// ```
/// use pmd_parser::is_directive_name;
/// assert!(["page-break", "größe", "注意"].into_iter().all(is_directive_name));
/// assert!(!["Note", "2col", "my_box"].into_iter().any(is_directive_name));
/// ```
pub fn is_directive_name(name: &str) -> bool {
    let letter = |c: char| c.is_ascii_lowercase() || !c.is_ascii() && is_letter_or_digit(c);
    let part = |c: char| letter(c) || c.is_ascii_digit() || c == '-';
    name.starts_with(letter) && name.chars().all(part)
}

/// The word that follows a directive's colons, which should be its name, and
/// what follows that on the line.
fn head_parts(rest: &str) -> (&str, &str) {
    let rest = rest.trim_matches(BLANKS);
    rest.split_at(rest.find([' ', '\t', '{']).unwrap_or(rest.len()))
}

/// Why three colons and `rest` open no directive.
fn no_head(rest: &str) -> String {
    match head_parts(rest) {
        ("", _) => "a directive has a name before its attributes: `::: name {attributes}`".into(),
        (name, _) if is_directive_name(name) => format!(
            "nothing but an attribute block can stand after the name of a directive: \
             `::: {name} {{attributes}}`"
        ),
        (name, _) => format!(
            "`{name}` is not a name for a directive: one is made of letters, digits and `-`, \
             without `A` to `Z`, and does not start with `0` to `9` or `-`"
        ),
    }
}

/// Parses the `name {attributes}` that follows a directive's colons.
fn directive_head(rest: &str) -> Option<(String, Attrs)> {
    let (name, tail) = head_parts(rest);
    if !is_directive_name(name) {
        return None;
    }
    let tail = tail.trim_matches(BLANKS);
    let attrs = if tail.is_empty() {
        Attrs::default()
    } else {
        parse_attrs(tail)?
    };
    Some((name.to_string(), attrs))
}

/// The box that the content of a list item starts with, as GitHub Flavored
/// Markdown writes it: `[ ]`, or `[x]` or `[X]` for one that is ticked, and
/// then a space, a tab or the end of the line. Gives whether it is ticked,
/// and what follows it on the line, without the spaces and tabs before that.
fn task_box(t: &str) -> Option<(bool, &str)> {
    let [b'[', state, b']', after @ ..] = t.as_bytes() else {
        return None;
    };
    let ticked = match state {
        b' ' | b'\t' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let follows = matches!(after.first(), None | Some(b' ' | b'\t'));
    follows.then(|| (ticked, t[3..].trim_start_matches(BLANKS)))
}

/// A list marker at the start of `t`, which a space, a tab or the end of
/// the line follows: its character, which is the one after the digits if it
/// has a number, the number, and its width. Items are of one list as long as
/// their markers have the same character.
fn list_marker(t: &str) -> Option<(u8, Option<u64>, usize)> {
    let b = t.as_bytes();
    let ends = |at: usize| matches!(b.get(at), None | Some(b' ' | b'\t'));
    if let Some(mark @ (b'-' | b'*' | b'+')) = b.first()
        && ends(1)
    {
        return Some((*mark, None, 1));
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if let Some(mark @ (b'.' | b')')) = b.get(digits)
        && (1..=9).contains(&digits)
        && ends(digits + 1)
    {
        return Some((*mark, t[..digits].parse().ok(), digits + 1));
    }
    None
}

/// A row of a table as it is written.
struct Row<'a> {
    /// Its cells, without the blanks around them.
    cells: Vec<&'a str>,
    /// The attribute block after its last pipe.
    attrs: Attrs,
    /// Whether it has a pipe that ends a cell or starts the row.
    pipes: bool,
    /// Whether it is without a pipe at its start, at its end, or at both.
    bare: bool,
    /// Whether a cell of it has a pipe that is written `\|`.
    piped: bool,
}

/// Whether the byte of a row at `at` is a pipe that starts or ends a cell. One
/// with a backslash before it does not, whatever is before the backslash.
pub(crate) fn parts_cells(row: &[u8], at: usize) -> bool {
    row[at] == b'|' && (at == 0 || row[at - 1] != b'\\')
}

/// Splits `| a | b |` into trimmed cells. `\|` does not split. An attribute
/// block may follow the last pipe. The pipe at the start and the pipe at the
/// end may be missing, as in GitHub Flavored Markdown: what is before the
/// first pipe is then a cell, and so is what is after the last.
///
/// A block is tried only after a pipe, and a failed try stops at the first
/// thing that is not attribute syntax, which is no later than the next pipe
/// outside a quoted value. So the tries on one line add up to its length.
fn split_row(t: &str) -> Row<'_> {
    let t = t.trim_matches(BLANKS);
    let b = t.as_bytes();
    let opened = b.first() == Some(&b'|');
    let mut cells = Vec::new();
    let first = usize::from(opened);
    let (mut start, mut pipes, mut piped) = (first, opened, false);
    for i in first..b.len() {
        if !parts_cells(b, i) {
            piped |= b[i] == b'|';
            continue;
        }
        cells.push(t[start..i].trim_matches(BLANKS));
        pipes = true;
        start = i + 1;
        let rest = t[start..].trim_start_matches(BLANKS);
        if rest.starts_with('{')
            && let Some(attrs) = parse_attrs(rest)
        {
            return Row {
                cells,
                attrs,
                pipes,
                bare: !opened,
                piped,
            };
        }
    }
    // What is after the last pipe is a cell that no pipe ends.
    let closed = start >= b.len();
    if !closed {
        cells.push(t[start..].trim_start_matches(BLANKS));
    }
    Row {
        cells,
        attrs: Attrs::default(),
        pipes,
        bare: !(opened && closed && b.len() > 1),
        piped,
    }
}

/// Whether a line has the characters of a delimiter row and no other, a
/// pipe among them. Most lines of text are told apart at their first letter.
fn may_delimit(t: &str) -> bool {
    let of_one = |b: u8| matches!(b, b'|' | b'-' | b':' | b' ' | b'\t');
    t.bytes().all(of_one) && t.contains('|')
}

/// Parses `|:---|---:|` into column alignments, and whether the row is
/// without a pipe at its start, at its end, or at both. It has a pipe.
fn delimiter_row(t: &str) -> Option<(Vec<Align>, bool)> {
    let row = split_row(t);
    if !row.pipes || row.cells.is_empty() || row.attrs != Attrs::default() {
        return None;
    }
    let align: Option<Vec<Align>> = row
        .cells
        .iter()
        .map(|cell| {
            let left = cell.starts_with(':');
            let right = cell.len() > 1 && cell.ends_with(':');
            let dashes = &cell[usize::from(left)..cell.len() - usize::from(right)];
            if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
                return None;
            }
            Some(match (left, right) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            })
        })
        .collect();
    Some((align?, row.bare))
}

/// Reads the text of a cell. If its row has some, `piped`, each `\|` is a
/// pipe before anything else is read, as in GitHub Flavored Markdown: in a code
/// span, in an address and in the name of a definition too.
fn cell(text: &str, piped: bool, named: &Definitions) -> Cell {
    let content = match piped {
        true => parse_inlines(&text.replace("\\|", "|"), named),
        false => parse_inlines(text, named),
    };
    let plain = match content.as_slice() {
        [] => true,
        [Inline::Text(read)] => read == text,
        _ => false,
    };
    Cell {
        content,
        plain,
        join: None,
    }
}

/// In a `table` directive, a cell that holds only `<` or `^` joins the cell
/// before it or above it: section 3.5 of `SPEC.md`.
fn join_cells(block: &mut Block) {
    let BlockKind::Table { head, rows, .. } = &mut block.kind else {
        return;
    };
    for cell in head.iter_mut().chain(rows).flat_map(|row| &mut row.cells) {
        cell.join = match cell.text() {
            Some("<") => Some(Join::Before),
            Some("^") => Some(Join::Above),
            _ => continue,
        };
        cell.content.clear();
    }
}

/// Reads the rows of a table, which are its header rows, its delimiter row
/// and the rows below it.
fn parse_table(lines: &[Line<'_>], named: &Definitions) -> BlockKind {
    // A row has one cell for each column: a row that is written with fewer
    // has empty cells after them, and one with more is without the cells
    // that have no column. The cells that are left out are not read.
    let row = |l: Line<'_>, columns: Option<usize>| -> TableRow {
        let Row {
            cells,
            attrs,
            bare,
            piped,
            ..
        } = split_row(l.text);
        let written = cells.len();
        let columns = columns.unwrap_or(written);
        let mut cells: Vec<Cell> = cells
            .into_iter()
            .take(columns)
            .map(|text| cell(text, piped, named))
            .collect();
        cells.resize_with(columns, || cell("", false, named));
        TableRow {
            line: l.no,
            attrs,
            cells,
            written: (written != columns).then_some(written),
            bare,
        }
    };

    // The first delimiter row after the first row ends the header rows,
    // which have its number of cells: the rows were taken so.
    let mut head = Vec::new();
    let mut rest = lines.iter();
    let mut found = None;
    for line in rest.by_ref() {
        match delimiter_row(line.text) {
            Some(delimiter) if !head.is_empty() => {
                found = Some(delimiter);
                break;
            }
            _ => head.push(row(*line, None)),
        }
    }
    let (align, bare) = found.unwrap_or_default();
    let rows = rest.map(|line| row(*line, Some(align.len()))).collect();
    BlockKind::Table {
        align,
        head,
        rows,
        bare,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::growth::in_line_with_length;

    /// How many blocks the body that `make` gives for `n` has. The body has to
    /// be read in a time in line with its length.
    fn blocks_of(n: usize, make: impl Fn(usize) -> String) -> usize {
        in_line_with_length(n, make, |body| parse_body(body, 1).unwrap().0.len())
    }

    fn kinds(src: &str) -> Vec<BlockKind> {
        parse_body(src, 1)
            .unwrap()
            .0
            .into_iter()
            .map(|b| b.kind)
            .collect()
    }

    fn code_of(src: &str) -> (&'static str, usize) {
        let e = parse_body(src, 1).unwrap_err();
        (e.code, e.line)
    }

    fn t(s: &str) -> Inline {
        Inline::Text(s.to_string())
    }

    fn para(s: &str) -> BlockKind {
        BlockKind::Paragraph(vec![t(s)])
    }

    fn block(line: usize, kind: BlockKind) -> Block {
        Block { line, kind }
    }

    #[test]
    fn headings_with_attributes() {
        let blocks = kinds("# Title {#top .cover}\n###### Deep\n#hashtag");
        let BlockKind::Heading {
            level: 1,
            attrs,
            content,
        } = &blocks[0]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            (attrs.id.as_deref(), attrs.classes.as_slice()),
            (Some("top"), ["cover".to_string()].as_slice())
        );
        assert_eq!(content, &[t("Title")]);
        assert!(matches!(&blocks[1], BlockKind::Heading { level: 6, .. }));
        assert_eq!(blocks[2], para("#hashtag"));
    }

    #[test]
    fn a_line_under_a_paragraph_makes_it_a_heading() {
        let heading = |level: u8, content: Vec<Inline>, id: Option<&str>| BlockKind::Heading {
            level,
            attrs: Attrs {
                id: id.map(str::to_string),
                ..Attrs::default()
            },
            content,
        };
        assert_eq!(
            kinds("Title {#top}\n=====\n\nPart\nin two lines\n-\ntext\n---\n\n---\n==="),
            [
                heading(1, vec![t("Title")], Some("top")),
                heading(
                    2,
                    vec![t("Part"), Inline::SoftBreak, t("in two lines")],
                    None
                ),
                heading(2, vec![t("text")], None),
                BlockKind::Rule,
                para("==="),
            ]
        );
        // Not under a list item, a quote or a heading, and not after a blank line.
        let item = BlockKind::List {
            start: None,
            items: vec![vec![block(1, para("a"))]],
            ticked: Vec::new(),
        };
        assert_eq!(kinds("- a\n---"), [item, BlockKind::Rule]);
        assert_eq!(
            kinds("# a\n==="),
            [heading(1, vec![t("a")], None), para("===")]
        );
        assert_eq!(kinds("a\n\n==="), [para("a"), para("===")]);
        assert_eq!(
            kinds("a\n= ="),
            [BlockKind::Paragraph(vec![
                t("a"),
                Inline::SoftBreak,
                t("= =")
            ])]
        );
    }

    #[test]
    fn hashes_close_a_heading_and_a_heading_can_be_empty() {
        let heading = |level: u8, text: &str, id: Option<&str>| BlockKind::Heading {
            level,
            attrs: Attrs {
                id: id.map(str::to_string),
                ..Attrs::default()
            },
            content: if text.is_empty() {
                vec![]
            } else {
                vec![t(text)]
            },
        };
        for (line, level, text, id) in [
            ("# foo #", 1, "foo", None),
            ("## foo ####   ", 2, "foo", None),
            ("# foo#", 1, "foo#", None),
            ("# C#", 1, "C#", None),
            ("### foo ### b", 3, "foo ### b", None),
            (r"# foo \#", 1, "foo #", None),
            (r"## foo #\##", 2, "foo ###", None),
            ("#\tfoo", 1, "foo", None),
            ("#", 1, "", None),
            ("## ", 2, "", None),
            ("### ###", 3, "", None),
            ("# foo ## {#a}", 1, "foo", Some("a")),
            ("# foo {#a}", 1, "foo", Some("a")),
        ] {
            assert_eq!(kinds(line), [heading(level, text, id)], "{line:?}");
        }
        // After a run that closes the heading, braces are text.
        assert_eq!(kinds("# foo {#a} #"), [heading(1, "foo {#a}", None)]);
        assert_eq!(kinds("####### foo"), [para("####### foo")]);
    }

    #[test]
    fn a_line_that_starts_as_html_starts_a_block_of_html() {
        let html = |text: &str| BlockKind::Html(text.to_string());
        // Up to a blank line, and the lines stay as they are written.
        assert_eq!(kinds("<div>\n*a*\n\nb"), [html("<div>\n*a*"), para("b")]);
        assert_eq!(kinds("</div x>\n# a"), [html("</div x>\n# a")]);
        // Up to the line that holds the end, blank lines included.
        assert_eq!(
            kinds("<!-- a\n\nb --> c\nd"),
            [html("<!-- a\n\nb --> c"), para("d")]
        );
        assert_eq!(
            kinds("<pre>\n\n</style>x\n<?a?>\n<!A>\n<![CDATA[\n\n]]>\nb"),
            [
                html("<pre>\n\n</style>x"),
                html("<?a?>"),
                html("<!A>"),
                html("<![CDATA[\n\n]]>"),
                para("b")
            ]
        );
        // With no end, to the end of what holds it; blank lines that
        // end it are not part of it.
        assert_eq!(kinds("<!-- a\n\nb\n\n"), [html("<!-- a\n\nb")]);
        // It ends a paragraph, but for a tag that no rule names.
        assert_eq!(kinds("a\n<div>\nb"), [para("a"), html("<div>\nb")]);
        assert_eq!(
            kinds("a\n<x-y>\nb"),
            [BlockKind::Paragraph(vec![
                t("a"),
                Inline::SoftBreak,
                Inline::Html("<x-y>".to_string()),
                Inline::SoftBreak,
                t("b")
            ])]
        );
        assert_eq!(kinds("<x-y>\nb"), [html("<x-y>\nb")]);
        assert_eq!(
            kinds("<x-y> b"),
            [BlockKind::Paragraph(vec![
                Inline::Html("<x-y>".to_string()),
                t(" b")
            ])]
        );
        // Three spaces before it and no more; its lines keep theirs.
        assert_eq!(kinds("   <div>\n      a"), [html("   <div>\n      a")]);
        assert!(matches!(&kinds("    <div>")[0], BlockKind::Code { text, .. } if text == "<div>"));
        // In a block that holds blocks it ends where that block ends.
        assert_eq!(
            kinds("> <div>\n>  a\nb\n\n- <!--\n\n  c\nd"),
            [
                BlockKind::Quote(vec![block(1, html("<div>\n a"))]),
                para("b"),
                BlockKind::List {
                    start: None,
                    items: vec![vec![block(5, html("<!--\n\nc"))]],
                    ticked: Vec::new()
                },
                para("d")
            ]
        );
        // In a directive it ends before the line that closes the directive,
        // whatever would end it, and with no directive open such a line is
        // a line of it.
        assert_eq!(
            kinds("::: note\n<div>\n:::\n<div>\n:::\n\n::: note\n<!--\n\n:::\n-->"),
            [
                BlockKind::Directive {
                    name: "note".to_string(),
                    attrs: Attrs::default(),
                    children: vec![block(2, html("<div>"))]
                },
                html("<div>\n:::"),
                BlockKind::Directive {
                    name: "note".to_string(),
                    attrs: Attrs::default(),
                    children: vec![block(8, html("<!--"))]
                },
                para("-->")
            ]
        );
        // A line of a paragraph that goes on is not HTML of the tag that
        // no rule names, and is HTML of the others.
        assert_eq!(
            kinds("> a\n<x-y>\n\n> a\n<div>"),
            [
                BlockKind::Quote(vec![block(
                    1,
                    BlockKind::Paragraph(vec![
                        t("a"),
                        Inline::SoftBreak,
                        Inline::Html("<x-y>".to_string())
                    ])
                )]),
                BlockKind::Quote(vec![block(4, para("a"))]),
                html("<div>")
            ]
        );
    }

    #[test]
    fn paragraphs_and_interruptions() {
        assert_eq!(
            kinds("Items:\n- a\n- b\n\nIt was\n1986. A great year\n2. still text"),
            [
                para("Items:"),
                BlockKind::List {
                    start: None,
                    items: vec![vec![block(2, para("a"))], vec![block(3, para("b"))]],
                    ticked: Vec::new()
                },
                BlockKind::Paragraph(vec![
                    t("It was"),
                    Inline::SoftBreak,
                    t("1986. A great year"),
                    Inline::SoftBreak,
                    t("2. still text")
                ]),
            ]
        );
        // An item with nothing in it does not interrupt a paragraph.
        let lines = vec![
            t("text"),
            Inline::SoftBreak,
            t("+"),
            Inline::SoftBreak,
            t("1."),
        ];
        assert_eq!(kinds("text\n+\n1."), [BlockKind::Paragraph(lines)]);
        assert_eq!(
            kinds("-\n1."),
            [
                BlockKind::List {
                    start: None,
                    items: vec![vec![]],
                    ticked: Vec::new()
                },
                BlockKind::List {
                    start: Some(1),
                    items: vec![vec![]],
                    ticked: Vec::new()
                },
            ]
        );
    }

    #[test]
    fn a_bullet_is_a_hyphen_an_asterisk_or_a_plus_sign() {
        let list = |lines: &[(usize, &str)]| BlockKind::List {
            start: None,
            items: lines
                .iter()
                .map(|(line, text)| vec![block(*line, para(text))])
                .collect(),
            ticked: Vec::new(),
        };
        // Another bullet starts another list, with a blank line or with none.
        assert_eq!(
            kinds("* a\n* b\n+ c\n\n+ d\n\n- e"),
            [
                list(&[(1, "a"), (2, "b")]),
                list(&[(3, "c"), (5, "d")]),
                list(&[(7, "e")])
            ]
        );
        assert_eq!(kinds("text\n* a"), [para("text"), list(&[(2, "a")])]);
        // So does the other mark after a number.
        let numbered = |start: u64, line: usize, text: &str| BlockKind::List {
            start: Some(start),
            items: vec![vec![block(line, para(text))]],
            ticked: Vec::new(),
        };
        assert_eq!(
            kinds("1. a\n2) b\n\n3. c"),
            [
                numbered(1, 1, "a"),
                numbered(2, 2, "b"),
                numbered(3, 4, "c")
            ]
        );
        // With no space after it, an asterisk or a plus sign is text.
        assert_eq!(
            kinds("*a* and\n+1"),
            [BlockKind::Paragraph(vec![
                Inline::Emph(vec![t("a")]),
                t(" and"),
                Inline::SoftBreak,
                t("+1")
            ])]
        );
    }

    #[test]
    fn a_code_block_is_between_backticks_or_tildes() {
        let code = |info: &str, text: &str| BlockKind::Code {
            info: info.to_string(),
            text: text.to_string(),
            open: false,
        };
        // A longer line of the same character closes it, and the other does not.
        assert_eq!(kinds("```\na\n~~~\n`````"), [code("", "a\n~~~")]);
        assert_eq!(
            kinds("~~~~ a `b`\n```\n~~~\n~~~~~~"),
            [code("a `b`", "```\n~~~")]
        );
        // Backticks with a backtick in what follows them open no code block.
        assert_eq!(kinds("``` a`b"), [para("``` a`b")]);
        // With no closing line it ends with what holds it, the body here,
        // and it is marked as open. It keeps the blank lines that came.
        let open = |text: &str| BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: true,
        };
        assert_eq!(kinds("~~~\ncode\n```"), [open("code\n```")]);
        assert_eq!(kinds("```"), [open("")]);
        assert_eq!(kinds("````\na\n\n```\n\n"), [open("a\n\n```\n\n")]);
        // In a quote and in a list item it ends where they end.
        assert_eq!(
            kinds("> ```\n> a\n\nb"),
            [BlockKind::Quote(vec![block(1, open("a"))]), para("b")]
        );
        assert_eq!(
            kinds("- ```\n  a\n\nb"),
            [
                BlockKind::List {
                    start: None,
                    items: vec![vec![block(1, open("a\n"))]],
                    ticked: Vec::new()
                },
                para("b")
            ]
        );
        // In a directive it takes the line that would close the directive.
        let error = parse_body("::: note\n\n> ```\n> a\n```\n:::", 1).unwrap_err();
        assert_eq!((error.code, error.line), ("unclosed-directive", 1));
        assert_eq!(
            error.message,
            "`note` directive is never closed, and neither is the code block of line 5 in it"
        );
        // A directive is not closed by colons in a code block of either kind.
        let note = kinds("::: note\n~~~\n:::\n~~~\n:::");
        assert!(
            matches!(&note[..], [BlockKind::Directive { children, .. }] if children.len() == 1)
        );
    }

    #[test]
    fn a_rule_is_three_or_more_of_one_mark() {
        for rule in [
            "---",
            "***",
            "___",
            "- - -",
            "*  *  *",
            "_\t_\t_",
            "----------",
            "--- ",
        ] {
            assert_eq!(kinds(rule), [BlockKind::Rule], "{rule:?}");
        }
        for text in ["--", "-*-", "--- a", "+++", "==="] {
            assert_eq!(kinds(text), [para(text)], "{text:?}");
        }
        // A rule ends a paragraph and a list, and is no item of the list.
        let item = |line: usize, text: &str| BlockKind::List {
            start: None,
            items: vec![vec![block(line, para(text))]],
            ticked: Vec::new(),
        };
        assert_eq!(
            kinds("text\n***\n- a\n- - -\n- b"),
            [
                para("text"),
                BlockKind::Rule,
                item(3, "a"),
                BlockKind::Rule,
                item(5, "b")
            ]
        );
    }

    #[test]
    fn nested_and_loose_lists() {
        let src = "1. one\n\n   more\n   - inner\n     ```\n     code\n     ```\n2. two\n\nafter";
        assert_eq!(
            kinds(src),
            [
                BlockKind::List {
                    start: Some(1),
                    items: vec![
                        vec![
                            block(1, para("one")),
                            block(3, para("more")),
                            block(
                                4,
                                BlockKind::List {
                                    start: None,
                                    items: vec![vec![
                                        block(4, para("inner")),
                                        block(
                                            5,
                                            BlockKind::Code {
                                                info: String::new(),
                                                text: "code".to_string(),
                                                open: false,
                                            }
                                        )
                                    ]],
                                    ticked: Vec::new()
                                }
                            ),
                        ],
                        vec![block(8, para("two"))],
                    ],
                    ticked: Vec::new()
                },
                para("after"),
            ]
        );
    }

    #[test]
    fn code_blocks_keep_their_text() {
        assert_eq!(
            kinds("````rust\n```\n  # not a heading\n%literal\n````\n---"),
            [
                BlockKind::Code {
                    info: "rust".to_string(),
                    text: "```\n  # not a heading\n%literal".to_string(),
                    open: false,
                },
                BlockKind::Rule
            ]
        );
    }

    #[test]
    fn a_code_block_shows_a_section_marker() {
        let code = |src: &str| match kinds(src).remove(0) {
            BlockKind::Code { text, .. } => text,
            other => panic!("{other:?}"),
        };
        assert_eq!(code("```\n\\%PMD:end\n```"), "%PMD:end");
        assert_eq!(code("```\n\\\\%PMD:end\n```"), "\\%PMD:end");
        // Only at the start of a line, and only before a marker.
        assert_eq!(
            code("```\n \\%PMD:end\n\\%PM\n\\x\n```"),
            " \\%PMD:end\n\\%PM\n\\x"
        );
        // In a list item too, where the line could stand as it is.
        assert_eq!(
            kinds("- ```\n  \\%PMD:body\n  %PMD:end\n  ```"),
            [BlockKind::List {
                start: None,
                items: vec![vec![block(
                    1,
                    BlockKind::Code {
                        info: String::new(),
                        text: "%PMD:body\n%PMD:end".to_string(),
                        open: false,
                    }
                )]],
                ticked: Vec::new()
            }]
        );
    }

    #[test]
    fn a_blank_code_line_in_a_list_item_keeps_its_spaces() {
        let item = |src: &str| match kinds(src).remove(0) {
            BlockKind::List { mut items, .. } => items.remove(0).remove(0).kind,
            other => panic!("{other:?}"),
        };
        let code = |text: &str| BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: false,
        };
        assert_eq!(item("- ```\n  a\n     \n  b\n  ```"), code("a\n   \nb"));
        assert_eq!(
            item("1. ```\n   a\n    \n\n \n   b\n   ```"),
            code("a\n \n\n\nb")
        );
        // Between blocks the spaces say nothing.
        assert_eq!(kinds("- a\n    \n  b"), kinds("- a\n\n  b"));
    }

    #[test]
    fn a_paragraph_goes_on_without_the_marks_of_what_holds_it() {
        let two = || BlockKind::Paragraph(vec![t("a"), Inline::SoftBreak, t("b")]);
        assert_eq!(kinds("> a\nb"), [BlockKind::Quote(vec![block(1, two())])]);
        assert_eq!(
            kinds("- a\nb"),
            [BlockKind::List {
                start: None,
                items: vec![vec![block(1, two())]],
                ticked: Vec::new()
            }]
        );
        // Through more than one of them.
        let inner = BlockKind::List {
            start: Some(1),
            items: vec![vec![block(1, BlockKind::Quote(vec![block(1, two())]))]],
            ticked: Vec::new(),
        };
        assert_eq!(
            kinds("> 1. > a\nb"),
            [BlockKind::Quote(vec![block(1, inner.clone())])]
        );
        assert_eq!(
            kinds("> 1. > a\n> b"),
            [BlockKind::Quote(vec![block(1, inner)])]
        );
        // Not after a blank line, and not into anything but a paragraph.
        assert_eq!(
            kinds("> a\n\nb"),
            [BlockKind::Quote(vec![block(1, para("a"))]), para("b")]
        );
        assert_eq!(kinds("> # a\nb").len(), 2);
        let open = BlockKind::Code {
            info: String::new(),
            text: String::new(),
            open: true,
        };
        assert_eq!(
            kinds("> ```\nb"),
            [BlockKind::Quote(vec![block(1, open)]), para("b")]
        );
        // A line that starts a block starts it, whatever could not
        // interrupt the paragraph where it is: a list that starts at 2,
        // an item with nothing in it.
        assert_eq!(kinds("> a\n---").len(), 2);
        assert_eq!(kinds("> a\n# b").len(), 2);
        assert_eq!(kinds("> a\n2. b").len(), 2);
        assert_eq!(kinds("> a\n-").len(), 2);
        assert_eq!(kinds("- a\n- b\nc\n- d"), kinds("- a\n- b\n  c\n- d"));
        // Under such a line, a line of `=` makes no heading: it is text.
        assert_eq!(
            kinds("> a\nb\n==="),
            [BlockKind::Quote(vec![block(
                1,
                BlockKind::Paragraph(vec![
                    t("a"),
                    Inline::SoftBreak,
                    t("b"),
                    Inline::SoftBreak,
                    t("===")
                ])
            )])]
        );
    }

    #[test]
    fn up_to_three_spaces_before_a_block_say_nothing() {
        assert_eq!(kinds("   # a"), kinds("# a"));
        assert_eq!(kinds(" ---"), [BlockKind::Rule]);
        assert_eq!(kinds("  a\n b"), kinds("a\nb"));
        assert_eq!(kinds("a\n   ==="), kinds("a\n==="));
        assert_eq!(kinds("  > a\n   > b\n > # c"), kinds("> a\n> b\n> # c"));
        assert_eq!(kinds(">  a\n>   - b"), kinds("> a\n> - b"));
        assert_eq!(
            kinds("  | a |\n |---|\n   | 1 |"),
            kinds("| a |\n|---|\n| 1 |")
        );
        assert_eq!(
            kinds("  ::: note\n a\n   :::\n :: page-break"),
            kinds("::: note\na\n:::\n:: page-break")
        );
    }

    #[test]
    fn a_line_of_a_paragraph_is_indented_by_any_number_of_spaces() {
        let text = |lines: &[&str]| {
            let mut content = Vec::new();
            for line in lines {
                if !content.is_empty() {
                    content.push(Inline::SoftBreak);
                }
                content.push(t(line));
            }
            [BlockKind::Paragraph(content)]
        };
        // Four spaces or more start no block, so the paragraph goes on.
        assert_eq!(kinds("a\n        b\n    # c"), text(&["a", "b", "# c"]));
        assert_eq!(kinds("a\n    ---\n    - b"), text(&["a", "---", "- b"]));
        assert_eq!(kinds("> a\n      b"), kinds("> a\n> b"));
        assert_eq!(kinds("- a\n       b"), kinds("- a\n  b"));
        // With fewer the line starts what it would start with none.
        assert_eq!(kinds("a\n   # b"), kinds("a\n# b"));
    }

    #[test]
    fn the_spaces_before_a_code_block_are_not_of_its_text() {
        let code = |text: &str| {
            [BlockKind::Code {
                info: String::new(),
                text: text.to_string(),
                open: false,
            }]
        };
        assert_eq!(kinds("  ```\n  a\n b\n    c\n   ```"), code("a\nb\n  c"));
        assert_eq!(kinds("```\n  a\n ```"), code("  a"));
        // Four spaces before the backticks, and the line is text of the block.
        assert_eq!(kinds("```\na\n    ```\n```"), code("a\n    ```"));
    }

    #[test]
    fn the_content_of_an_item_is_as_far_in_as_its_marker_and_as_wide() {
        let list = |items: &[&str]| BlockKind::List {
            start: None,
            items: items
                .iter()
                .map(|item| vec![block(1, para(item))])
                .collect(),
            ticked: Vec::new(),
        };
        // Items of one list need not start in one column.
        assert_eq!(kinds(" - a\n  - b\n- c"), kinds("- a\n- b\n- c"));
        // What is further in than the content is in the item.
        assert_eq!(kinds("- a\n    - b"), kinds("- a\n  - b"));
        assert_eq!(kinds("- a\n\n   b"), kinds("- a\n\n  b"));
        assert_eq!(kinds("  1. a\n\n     b"), kinds("1. a\n\n   b"));
        // What is less far in is not.
        assert_eq!(kinds("- a\n\n b"), [list(&["a"]), para("b")]);
        assert_eq!(kinds("  - a\n\n   b"), [list(&["a"]), para("b")]);
    }

    #[test]
    fn the_content_of_an_item_starts_where_its_text_does() {
        let item = |blocks: &[(usize, &str)]| BlockKind::List {
            start: None,
            items: vec![
                blocks
                    .iter()
                    .map(|(line, text)| block(*line, para(text)))
                    .collect(),
            ],
            ticked: Vec::new(),
        };
        // Up to four spaces after the marker, and the content is that far in.
        assert_eq!(kinds("-   a\n\n    b"), [item(&[(1, "a"), (3, "b")])]);
        assert_eq!(kinds("-   a\n\n   b"), [item(&[(1, "a")]), para("b")]);
        assert_eq!(kinds("-    a\n\n      b"), [item(&[(1, "a"), (3, "b")])]);
        assert_eq!(kinds(" 1.  a\n\n     b"), kinds("1. a\n\n   b"));
        // With nothing after the marker, it starts one space after it.
        assert_eq!(kinds("-\n  a\n\n  b"), [item(&[(2, "a"), (4, "b")])]);
        assert_eq!(kinds("-   \n  a"), [item(&[(2, "a")])]);
    }

    #[test]
    fn a_blank_line_ends_an_item_that_holds_nothing() {
        let empty = BlockKind::List {
            start: None,
            items: vec![vec![]],
            ticked: Vec::new(),
        };
        assert_eq!(kinds("-\n\n  a"), [empty.clone(), para("a")]);
        assert_eq!(kinds("-\n   \n  a"), [empty, para("a")]);
        // The next item is of the same list.
        let two = BlockKind::List {
            start: None,
            items: vec![vec![], vec![block(3, para("a"))]],
            ticked: Vec::new(),
        };
        assert_eq!(kinds("-\n\n- a"), [two]);
        // A marker with spaces after it and no text is as one with nothing,
        // and it does not interrupt a paragraph.
        assert_eq!(
            kinds("a\n*   "),
            [BlockKind::Paragraph(vec![
                t("a"),
                Inline::SoftBreak,
                t("*")
            ])]
        );
    }

    #[test]
    fn a_list_item_starts_with_a_box() {
        let list = |start: Option<u64>, items: Vec<(Option<bool>, Vec<Block>)>| {
            let ticked: Vec<Option<bool>> = items.iter().map(|item| item.0).collect();
            BlockKind::List {
                start,
                items: items.into_iter().map(|item| item.1).collect(),
                ticked: match ticked.iter().any(Option::is_some) {
                    true => ticked,
                    false => Vec::new(),
                },
            }
        };
        let one = |ticked: Option<bool>, blocks: Vec<Block>| list(None, vec![(ticked, blocks)]);
        let a = |line: usize| vec![block(line, para("a"))];
        let code = |text: &str| BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: false,
        };
        // A box, and one that is ticked, with either letter.
        assert_eq!(kinds("- [ ] a"), [one(Some(false), a(1))]);
        assert_eq!(kinds("- [x] a"), [one(Some(true), a(1))]);
        assert_eq!(kinds("* [X] a"), [one(Some(true), a(1))]);
        // In a numbered item, and in an item of a quote or of another item.
        assert_eq!(
            kinds("7. [ ] a\n8. [x] a"),
            [list(Some(7), vec![(Some(false), a(1)), (Some(true), a(2))])]
        );
        assert_eq!(
            kinds("> - [x] a"),
            [BlockKind::Quote(vec![block(1, one(Some(true), a(1)))])]
        );
        assert_eq!(
            kinds("- - [ ] a"),
            [one(None, vec![block(1, one(Some(false), a(1)))])]
        );
        // A list has an entry for each item from its first box on, and
        // none if no item has a box.
        assert_eq!(
            kinds("- a\n- [ ] a\n- a"),
            [list(
                None,
                vec![(None, a(1)), (Some(false), a(2)), (None, a(3))]
            )]
        );
        let BlockKind::List { ticked, .. } = &kinds("- a\n- [ ] a\n- a")[0] else {
            unreachable!()
        };
        assert_eq!(ticked, &[None, Some(false), None]);
        assert!(
            matches!(&kinds("- a\n- a")[0], BlockKind::List { ticked, .. } if ticked.is_empty())
        );
        // A tab between the brackets is the space, and a tab may follow
        // the box. Up to four spaces before the box say nothing.
        assert_eq!(kinds("- [\t] a"), [one(Some(false), a(1))]);
        assert_eq!(kinds("- [x]\ta"), [one(Some(true), a(1))]);
        assert_eq!(kinds("-    [ ]   a"), [one(Some(false), a(1))]);
        // No box: nothing after the brackets but text, other brackets,
        // a backslash, a box that is not first on the line of the marker.
        for text in ["[ ]a", "[  ] a", "[] a", "[-] a", "[y] a", "\\[ ] a"] {
            let source = format!("- {text}");
            let read = text.trim_start_matches('\\');
            assert_eq!(kinds(&source), [one(None, vec![block(1, para(read))])]);
        }
        assert_eq!(
            kinds("-\n  [ ] a"),
            [one(None, vec![block(2, para("[ ] a"))])]
        );
        assert_eq!(
            kinds("- a\n  [ ] a")[0],
            one(
                None,
                vec![block(
                    1,
                    BlockKind::Paragraph(vec![t("a"), Inline::SoftBreak, t("[ ] a")])
                )]
            )
        );
        assert_eq!(kinds("[ ] a"), [para("[ ] a")]);
        assert_eq!(
            kinds("-     [ ] a"),
            [one(None, vec![block(1, code("[ ] a"))])]
        );
        // What follows a box on its line is text, whatever it starts with,
        // and a second box is text.
        for text in [
            "# a", "- a", "> a", "1. a", "    a", "[ ] a", "---", "[k]: x:y",
        ] {
            let source = format!("- [ ] {text}");
            let read = text.trim_start();
            assert_eq!(
                kinds(&source),
                [one(Some(false), vec![block(1, para(read))])],
                "{source}"
            );
        }
        // The text goes on as that of any paragraph, and a line under it
        // makes a heading of it.
        assert_eq!(
            kinds("- [ ] a  \n  b\nc")[0],
            one(
                Some(false),
                vec![block(
                    1,
                    BlockKind::Paragraph(vec![
                        t("a"),
                        Inline::HardBreak,
                        t("b"),
                        Inline::SoftBreak,
                        t("c")
                    ])
                )]
            )
        );
        let heading = BlockKind::Heading {
            level: 2,
            attrs: Attrs::default(),
            content: vec![t("a")],
        };
        assert_eq!(
            kinds("- [x] a\n  ---"),
            [one(Some(true), vec![block(1, heading)])]
        );
        // A box with nothing after it on its line: the item has the box,
        // and the next line starts a block, as it does after a blank line.
        assert_eq!(kinds("- [ ]"), [one(Some(false), vec![])]);
        assert_eq!(kinds("- [x]  "), [one(Some(true), vec![])]);
        assert_eq!(kinds("- [ ]\n  a"), [one(Some(false), a(2))]);
        assert_eq!(kinds("- [ ]\n\n  a"), [one(Some(false), a(3))]);
        assert_eq!(
            kinds("- [ ]\n  ---"),
            [one(Some(false), vec![block(2, BlockKind::Rule)])]
        );
        assert_eq!(
            kinds("- [ ]\n  ==="),
            [one(Some(false), vec![block(2, para("==="))])]
        );
        assert_eq!(
            kinds("- [ ]\n      a"),
            [one(Some(false), vec![block(2, code("a"))])]
        );
        assert_eq!(kinds("- [ ]\na"), [one(Some(false), vec![]), para("a")]);
        assert_eq!(
            kinds("- [x]\n  - a"),
            [one(Some(true), vec![block(2, one(None, a(2)))])]
        );
        assert_eq!(
            kinds("- [ ]\n- [x]"),
            [list(
                None,
                vec![(Some(false), vec![]), (Some(true), vec![])]
            )]
        );
    }

    #[test]
    fn a_box_comes_before_a_link_and_a_definition() {
        let parsed = |source: &str| {
            let (blocks, named) = parse_body(source, 1).unwrap();
            (blocks, named.len())
        };
        // The brackets are the box, though they name a definition, and
        // with a target after them they are a link.
        let (blocks, named) = parsed("- [x] a\n\n[x]: x:y");
        let BlockKind::List { items, ticked, .. } = &blocks[0].kind else {
            unreachable!()
        };
        assert_eq!((ticked.as_slice(), named), ([Some(true)].as_slice(), 1));
        assert_eq!(items[0][0].kind, para("a"));
        for source in ["- [x](x:y) a", "- [x][x] a\n\n[x]: x:y"] {
            let BlockKind::List { items, ticked, .. } = &parsed(source).0[0].kind else {
                unreachable!()
            };
            assert!(ticked.is_empty(), "{source}");
            let BlockKind::Paragraph(content) = &items[0][0].kind else {
                unreachable!()
            };
            assert!(matches!(&content[0], Inline::Link { target, .. } if target == "x:y"));
        }
        // After a box a paragraph starts with no definition, and a table
        // starts as it does on any line of text.
        let (blocks, named) = parsed("- [ ] [k]: x:y");
        assert_eq!(named, 0);
        assert!(matches!(&blocks[0].kind, BlockKind::List { items, .. }
            if items[0][0].kind == para("[k]: x:y")));
        let (blocks, _) = parsed("- [ ] | a |\n  |---|");
        assert!(
            matches!(&blocks[0].kind, BlockKind::List { items, ticked, .. }
            if matches!(items[0][0].kind, BlockKind::Table { .. }) && ticked == &[Some(false)])
        );
    }

    #[test]
    fn a_line_is_trimmed_of_spaces_and_tabs_and_of_nothing_else() {
        // A no-break space is text, as any character but a space and a tab.
        assert_eq!(kinds("\u{a0}"), [para("\u{a0}")]);
        assert_eq!(kinds("a\u{a0} \t"), [para("a\u{a0}")]);
        assert_eq!(kinds("- \u{a0}"), kinds("- &nbsp;"));
        let heading = |text: &str| BlockKind::Heading {
            level: 1,
            attrs: Attrs::default(),
            content: vec![t(text)],
        };
        assert_eq!(kinds("# a\u{a0}"), [heading("a\u{a0}")]);
        assert_eq!(kinds("a\u{a0}\n==="), [heading("a\u{a0}")]);
        let id = Attrs {
            id: Some("b".to_string()),
            ..Attrs::default()
        };
        let named = BlockKind::Heading {
            level: 1,
            attrs: id,
            content: vec![t("a\u{a0}")],
        };
        assert_eq!(kinds("# a\u{a0} {#b}"), [named]);
        // In a cell too.
        let BlockKind::Table { head, .. } = &kinds("| \u{a0}a\u{a0} |\n|---|")[0] else {
            panic!()
        };
        assert_eq!(head[0].cells[0].content, [t("\u{a0}a\u{a0}")]);
        // It is of the info string of a code block, and after the backticks
        // that would close the block it makes the line a line of code.
        let code = |info: &str, text: &str| BlockKind::Code {
            info: info.to_string(),
            text: text.to_string(),
            open: false,
        };
        assert_eq!(kinds("``` \u{a0}a \n```"), [code("\u{a0}a", "")]);
        assert_eq!(
            kinds("```\na\n```\u{a0}\n``` \t"),
            [code("", "a\n```\u{a0}")]
        );
    }

    #[test]
    fn lines_indented_by_four_columns_are_a_code_block() {
        let code = |text: &str| BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: false,
        };
        // Its lines are without four columns of what indents them.
        assert_eq!(kinds("    a  \n      b\n    c"), [code("a  \n  b\nc")]);
        // Nothing in it is read, and it ends at a line indented by less.
        assert_eq!(
            kinds("    # a *b*\n    - c\n    \\%PMD:d\n   e"),
            [code("# a *b*\n- c\n\\%PMD:d"), para("e")]
        );
        // The blank lines between its lines are of it, with what they have
        // beyond four columns. Those before it and after it are not.
        assert_eq!(
            kinds("\n    a\n\n      \n  \n    b\n\n      \nc"),
            [code("a\n\n  \n\nb"), para("c")]
        );
        // After a paragraph such a line goes on with the paragraph, and
        // after any other block it is code.
        let blocks = kinds("a\n    b\n\n    c\n---\n    d\n# e\n    f");
        assert_eq!(blocks.len(), 6);
        assert_eq!(blocks[0], kinds("a\nb")[0]);
        assert_eq!(
            (&blocks[1], &blocks[2], &blocks[3], &blocks[5]),
            (&code("c"), &BlockKind::Rule, &code("d"), &code("f"))
        );
        // In a list item it is indented by four more than the item, and
        // five columns after a marker are one and four of code.
        let list = |items: Vec<Vec<Block>>| BlockKind::List {
            start: None,
            items,
            ticked: Vec::new(),
        };
        assert_eq!(
            kinds("- a\n\n      b\n\n       c\n\n  d"),
            [list(vec![vec![
                block(1, para("a")),
                block(3, code("b\n\n c")),
                block(7, para("d")),
            ]])]
        );
        assert_eq!(
            kinds("-     a\n\n  b"),
            [list(vec![vec![block(1, code("a")), block(3, para("b"))]])]
        );
        assert_eq!(
            kinds("-      a\n-"),
            [list(vec![vec![block(1, code(" a"))], vec![]])]
        );
        // In a quote, and after a quote that ends.
        assert_eq!(
            kinds(">     a\n>\n>     b\n\n    c"),
            [BlockKind::Quote(vec![block(1, code("a\n\nb"))]), code("c")]
        );
        // A tab indents by four columns. One of which a list item or a
        // quote takes a part leaves spaces.
        assert_eq!(kinds("\ta\tb\n  \tc"), [code("a\tb\nc")]);
        assert_eq!(kinds("-\t\ta"), [list(vec![vec![block(1, code("  a"))]])]);
        assert_eq!(
            kinds(">\t\ta"),
            [BlockKind::Quote(vec![block(1, code("  a"))])]
        );
        assert_eq!(
            kinds("- a\n\n\t\tb"),
            [list(vec![vec![block(1, para("a")), block(3, code("  b"))]])]
        );
    }

    #[test]
    fn a_tab_reaches_the_next_column_that_is_a_multiple_of_four() {
        // A tab at the start of a line is four columns of indentation.
        assert_eq!(kinds("  - a\n\n\tb"), kinds("  - a\n\n    b"));
        assert_eq!(kinds("a\n\t# b"), kinds("a\n    # b"));
        // Each block takes of a tab the columns that are its own.
        assert_eq!(
            kinds(" - a\n   - b\n\t - c"),
            kinds(" - a\n   - b\n     - c")
        );
        // After a marker and after `>`, a tab is the spaces to its column.
        assert_eq!(kinds("-\ta\n\n\tb"), kinds("-   a\n\n    b"));
        assert_eq!(kinds("1.\ta\n\n\tb"), kinds("1.  a\n\n    b"));
        assert_eq!(kinds(">\ta\n>\t# b"), kinds("> a\n> # b"));
        assert_eq!(kinds(">\t- a\n>\t  b"), kinds("> - a\n>   b"));
        // In a code block, what is left of a tab is spaces of the text, and
        // a tab that is whole stays a tab.
        let code = |text: &str| BlockKind::Code {
            info: String::new(),
            text: text.to_string(),
            open: false,
        };
        let list = BlockKind::List {
            start: None,
            items: vec![vec![block(1, code("  a\n\tb\nc\td"))]],
            ticked: Vec::new(),
        };
        assert_eq!(kinds("- ```\n\ta\n  \tb\n  c\td\n  ```"), [list]);
        assert_eq!(
            kinds("  ```\n\ta\n \tb\n\t```\n```"),
            [code("  a\n  b\n  ```")]
        );
    }

    #[test]
    fn quotes() {
        assert_eq!(
            kinds("> # Q\n>\n> text\n\nafter"),
            [
                BlockKind::Quote(vec![
                    block(
                        1,
                        BlockKind::Heading {
                            level: 1,
                            attrs: Attrs::default(),
                            content: vec![t("Q")]
                        }
                    ),
                    block(3, para("text")),
                ]),
                para("after"),
            ]
        );
    }

    #[test]
    fn tables() {
        let blocks =
            kinds("| a | b | c | d |\n|---|:--|--:|:-:|\n| 1 | x \\| y | `z` |  |\n\ntext");
        let BlockKind::Table {
            align, head, rows, ..
        } = &blocks[0]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            align,
            &[Align::None, Align::Left, Align::Right, Align::Center]
        );
        assert_eq!(head.len(), 1);
        assert_eq!((head[0].line, head[0].cells.len()), (1, 4));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].line, 3);
        let cells: Vec<_> = rows[0].cells.iter().map(|cell| &cell.content).collect();
        assert_eq!(
            cells,
            [
                &vec![t("1")],
                &vec![t("x | y")],
                &vec![Inline::Code("z".to_string())],
                &vec![]
            ]
        );
        // Only the first and the last are written as the text they hold.
        let texts: Vec<_> = rows[0].cells.iter().map(Cell::text).collect();
        assert_eq!(texts, [Some("1"), None, None, Some("")]);
        assert_eq!(blocks[1], para("text"));
        assert_eq!(kinds("| just text"), [para("| just text")]);
    }

    #[test]
    fn a_code_span_in_a_cell_holds_a_pipe() {
        let cells = |src: &str| match kinds(src).remove(0) {
            BlockKind::Table { rows, .. } => rows[0]
                .cells
                .iter()
                .map(|cell| cell.content.clone())
                .collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        let code = |s: &str| Inline::Code(s.to_string());
        assert_eq!(
            cells("| a | b |\n|--|--|\n| `x \\| y` | *`\\|\\|`* \\| |"),
            [
                vec![code("x | y")],
                vec![Inline::Emph(vec![code("||")]), t(" |")]
            ]
        );
        // One backslash goes with each pipe, and the others stay.
        assert_eq!(
            cells("| a |\n|--|\n| `\\\\\\|` `\\\\|` `\\n` |"),
            [vec![
                code("\\\\|"),
                t(" "),
                code("\\|"),
                t(" "),
                code("\\n")
            ]]
        );
        // Outside a table a backslash in a code span is part of the code.
        assert_eq!(
            kinds("`a\\|b`"),
            [BlockKind::Paragraph(vec![code("a\\|b")])]
        );
    }

    #[test]
    fn a_pipe_with_a_backslash_is_one_before_a_cell_is_read() {
        // What GitHub makes of each of them.
        let cell = |text: &str| {
            let BlockKind::Table { rows, .. } =
                kinds(&format!("| a |\n|---|\n| {text} |\n\n[b|c]: d:e")).remove(0)
            else {
                panic!("{text}")
            };
            assert_eq!(rows[0].cells.len(), 1, "{text}");
            assert!(!rows[0].bare && rows[0].written.is_none(), "{text}");
            rows[0].cells[0].content.clone()
        };
        let link = |target: &str, title: &str, text: &str| Inline::Link {
            target: target.to_string(),
            title: title.to_string(),
            content: vec![t(text)],
        };
        assert_eq!(cell("b \\| c"), [t("b | c")]);
        // Whatever is before the backslash: a second one makes no text of it.
        assert_eq!(cell("b \\\\| c"), [t("b | c")]);
        assert_eq!(cell("b \\\\\\| c"), [t("b \\| c")]);
        assert_eq!(cell("b \\\\ \\| c"), [t("b \\ | c")]);
        assert_eq!(cell("<bc:\\|d>"), [link("bc:|d", "", "bc:|d")]);
        assert_eq!(cell("<b\\|c@d.e>"), [link("mailto:b|c@d.e", "", "b|c@d.e")]);
        assert_eq!(cell("[b\\|c]"), [link("d:e", "", "b|c")]);
        assert_eq!(cell("[b](d:\\|e 'f\\|g')"), [link("d:|e", "f|g", "b")]);
        assert_eq!(
            cell("![`b\\|c`](d:e)"),
            [Inline::Image {
                target: "d:e".to_string(),
                title: String::new(),
                alt: "b|c".to_string(),
                html: false,
            }]
        );
        assert_eq!(
            cell(":b{c=\"d\\|e\" f=\\|g}"),
            [Inline::Directive {
                name: "b".to_string(),
                attrs: Attrs {
                    pairs: [("c", "d|e"), ("f", "|g")]
                        .map(|(key, value)| (key.to_string(), value.to_string()))
                        .into(),
                    ..Attrs::default()
                },
                content: Vec::new(),
            }]
        );
        // The pipe that such a one is for ends no cell, and neither does it
        // count as one of a header row.
        let blocks = kinds("| a \\\\| b |\n|---|---|");
        assert!(matches!(&blocks[..], [BlockKind::Paragraph(_)]));
        let blocks = kinds("| a \\\\|\n|---|");
        assert!(matches!(&blocks[..], [BlockKind::Table { head, .. }] if head[0].bare));
    }

    #[test]
    fn a_table_row_may_end_with_an_attribute_block() {
        let src =
            "| a | b | {.head}\n|---|---|\n| 1 | {x} |\n| 2 | 3 | {#sum .total note=\"a | b\"}\n";
        let blocks = kinds(src);
        let BlockKind::Table { head, rows, .. } = &blocks[0] else {
            panic!("{blocks:?}")
        };
        assert_eq!(head[0].attrs.classes, ["head"]);
        // A block that is not the last thing on the line is a cell's text.
        assert_eq!(rows[0].attrs, Attrs::default());
        assert_eq!(rows[0].cells[1].content, [t("{x}")]);
        let attrs = &rows[1].attrs;
        assert_eq!(
            (attrs.id.as_deref(), attrs.classes.as_slice()),
            (Some("sum"), ["total".to_string()].as_slice())
        );
        assert_eq!(attrs.pairs, [("note".to_string(), "a | b".to_string())]);
        assert_eq!(rows[1].cells.len(), 2);

        // The delimiter row has none, and a block needs a pipe before it.
        let blocks = kinds("| a |\n|---| {.x}\n");
        assert!(matches!(blocks[0], BlockKind::Paragraph(_)));
        // One that something follows, or that does not end, is a cell.
        for (row, cell) in [("| 1 | {.x} y", "{.x} y"), ("| 1 | {.x", "{.x")] {
            let blocks = kinds(&format!("| a | b |\n|---|---|\n{row}"));
            let BlockKind::Table { rows, .. } = &blocks[0] else {
                panic!("{blocks:?}")
            };
            assert_eq!(rows[0].attrs, Attrs::default());
            assert_eq!(rows[0].cells[1].content, [t(cell)]);
            assert!(rows[0].bare);
        }
    }

    #[test]
    fn the_rows_above_the_delimiter_row_are_header_rows() {
        let blocks = kinds("text\n| a | b |\n| c | d |\n|---|---|\n| 1 | 2 |\n|---|---|\n");
        assert_eq!(blocks[0], para("text"));
        let BlockKind::Table { head, rows, .. } = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert_eq!(head.len(), 2);
        assert_eq!(head[1].cells[1].content, [t("d")]);
        // Only the first delimiter row is one. A later one is a row of dashes.
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].cells[0].content, [t("---")]);

        // One that is indented as code is a line of text, as on GitHub. A
        // header row may be.
        for (src, table) in [
            ("| a |\n    |---|", false),
            ("| a |\n\t|---|", false),
            ("| a |\n   |---|", true),
            ("- | a |\n      |---|", false),
            ("- | a |\n     |---|", true),
            ("text\n      | a |\n|---|", true),
        ] {
            let read = format!("{:?}", kinds(src));
            assert_eq!(read.contains("Table"), table, "{src:?}");
        }

        // A first row may look like a delimiter row, and is a header row.
        let blocks = kinds("|---|\n|---|\n");
        assert!(matches!(&blocks[0], BlockKind::Table { head, rows, .. }
            if head.len() == 1 && rows.is_empty()));

        // A line with no pipe at its end is a header row straight above the
        // delimiter row, and a line of text above a header row.
        let blocks = kinds("| a |\n| c\n|---|\n");
        assert!(matches!(&blocks[0], BlockKind::Table { head, .. }
            if head.len() == 2 && !head[0].bare && head[1].bare));
        let blocks = kinds("| a\n| c |\n|---|\n");
        assert_eq!(blocks[0], para("| a"));
        assert!(matches!(&blocks[1], BlockKind::Table { head, .. } if head.len() == 1));
        // Without a delimiter row, lines of pipes are text.
        assert!(matches!(
            kinds("| a |\n| b |\n")[0],
            BlockKind::Paragraph(_)
        ));
    }

    #[test]
    fn no_row_of_a_table_lacks_the_marks_of_what_holds_it() {
        // The line goes on with the paragraph, and is a line of text.
        let text = |lines: &[&str]| {
            let mut content = Vec::new();
            for line in lines {
                content.extend([Inline::SoftBreak, t(line)]);
            }
            content.remove(0);
            BlockKind::Paragraph(content)
        };
        let quote = |children: Vec<Block>| [BlockKind::Quote(children)];
        assert_eq!(
            kinds("> a\n| b |\n> |---|"),
            quote(vec![block(1, text(&["a", "| b |", "|---|"]))])
        );
        assert_eq!(
            kinds("> a\n> | b |\n|---|"),
            quote(vec![block(1, text(&["a", "| b |", "|---|"]))])
        );
        // Nor is it a header row above the one that has the marks.
        let blocks = kinds("> a\n| b |\n> | c |\n> |---|");
        let [BlockKind::Quote(children)] = blocks.as_slice() else {
            panic!("{blocks:?}")
        };
        assert_eq!(children[0], block(1, text(&["a", "| b |"])));
        assert!(
            matches!(&children[1], Block { line: 3, kind: BlockKind::Table { head, .. } }
            if head.len() == 1 && head[0].cells[0].content == [t("c")])
        );
        // In a list item the marks are the spaces that start the line.
        let item = |src| match kinds(src).as_slice() {
            [BlockKind::List { items, .. }] => items[0].clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            item("- a\n| b |\n  |---|"),
            [block(1, text(&["a", "| b |", "|---|"]))]
        );
        assert_eq!(item("- a\n  | b |\n  |---|").len(), 2);
    }

    #[test]
    fn the_header_rows_have_as_many_cells_as_the_delimiter_row() {
        let table = |src: &str| {
            let blocks = kinds(src);
            let found = blocks.iter().find_map(|block| match block {
                BlockKind::Table {
                    align, head, rows, ..
                } => Some((align.len(), head.len(), rows.len())),
                _ => None,
            });
            (blocks.len(), found)
        };
        // With no such row above it, a delimiter row is a line of text.
        assert_eq!(
            kinds("| a | b |\n|---|\n| 1 |"),
            [BlockKind::Paragraph(vec![
                t("| a | b |"),
                Inline::SoftBreak,
                t("|---|"),
                Inline::SoftBreak,
                t("| 1 |")
            ])]
        );
        assert_eq!(table("| a | b |\n| c |\n|---|---|\n| 1 | 2 |"), (1, None));
        // The rows straight above it that have its cells are the header
        // rows, and what is above them is a paragraph.
        let src = "| a | b |\n| c |\n| d |\n|---|\n| 1 |";
        assert_eq!(table(src), (2, Some((1, 2, 1))));
        assert_eq!(kinds(src)[0], para("| a | b |"));
        // A later delimiter row can have them where an earlier one had not.
        let src = "| a | b |\n|---|\n|---|\n| 1 |";
        assert_eq!(table(src), (2, Some((1, 1, 1))));
        let BlockKind::Table { head, .. } = &kinds(src)[1] else {
            panic!()
        };
        assert_eq!(head[0].cells[0].content, [t("---")]);
        assert_eq!(head[0].written, None);
    }

    #[test]
    fn a_row_has_a_cell_for_each_column_whatever_it_is_written_with() {
        let src = "| a | b | c |\n|---|---|---|\n| 1 | 2 |\n| 1 | 2 | 3 | [x] | 5 |\n| 1 | 2 | 3 |\n\n[x]: to:x";
        let (blocks, definitions) = parse_body(src, 1).unwrap();
        let BlockKind::Table { head, rows, .. } = &blocks[0].kind else {
            panic!("{blocks:?}")
        };
        let cells = |row: &TableRow| -> Vec<String> {
            let text = |cell: &Cell| cell.text().unwrap_or("?").to_string();
            row.cells.iter().map(text).collect()
        };
        assert_eq!(head[0].written, None);
        // Empty cells where the row has none.
        assert_eq!(
            (cells(&rows[0]), rows[0].written),
            (vec!["1".into(), "2".into(), String::new()], Some(2))
        );
        // Without the cells that have no column, which are not read: the
        // definition that one of them names is not named.
        assert_eq!(cells(&rows[1]), ["1", "2", "3"]);
        assert_eq!(rows[1].written, Some(5));
        assert!(!definitions[0].used);
        assert_eq!((rows[2].line, rows[2].written), (5, None));
        // An attribute block is the row's, whatever its cells.
        let BlockKind::Table { rows, .. } = &kinds("| a | b |\n|---|---|\n| 1 | {#one}")[0] else {
            panic!()
        };
        assert_eq!(rows[0].attrs.id.as_deref(), Some("one"));
        assert_eq!(rows[0].written, Some(1));
    }

    #[test]
    fn a_row_needs_no_pipe_at_its_start_or_at_its_end() {
        let table = |src: &str| -> (bool, Vec<TableRow>, Vec<TableRow>) {
            match kinds(src).swap_remove(0) {
                BlockKind::Table {
                    head, rows, bare, ..
                } => (bare, head, rows),
                other => panic!("{other:?}"),
            }
        };
        let cells = |row: &TableRow| -> Vec<String> {
            let text = |cell: &Cell| cell.text().unwrap_or("?").to_string();
            row.cells.iter().map(text).collect()
        };
        // What is before the first pipe is a cell, and so is what is after
        // the last.
        let (bare, head, rows) = table("a | b\n--- | :-:\nc | d\n| e | f\ng | h |\n| i | j |");
        assert!(bare && head[0].bare);
        assert_eq!(cells(&head[0]), ["a", "b"]);
        let read: Vec<_> = rows.iter().map(|row| (cells(row), row.bare)).collect();
        let row = |a: &str, b: &str, bare: bool| (vec![a.to_string(), b.to_string()], bare);
        assert_eq!(
            read,
            [
                row("c", "d", true),
                row("e", "f", true),
                row("g", "h", true),
                row("i", "j", false)
            ]
        );
        // The delimiter row may be without either, and the rows have both.
        for delimiter in ["-|-", "|-|-", "-|-|", " -|- "] {
            let (bare, head, rows) = table(&format!("| a | b |\n{delimiter}\n| c | d |"));
            assert!(bare && !head[0].bare && !rows[0].bare, "{delimiter}");
        }
        // A table has one column with one pipe.
        let (bare, head, _) = table("a|\n-|");
        assert!(bare && head[0].bare && head[0].cells.len() == 1);
        // An attribute block is after the last pipe, whatever the row
        // starts with.
        let (_, _, rows) = table("| a | b |\n|---|---|\nc | d | {#k}");
        assert_eq!(rows[0].attrs.id.as_deref(), Some("k"));
        assert_eq!((cells(&rows[0]), rows[0].bare), row("c", "d", true));

        // The header row and the delimiter row have a pipe.
        assert!(matches!(kinds("a\n|-|")[0], BlockKind::Paragraph(_)));
        assert!(matches!(
            kinds("a | b\n---")[0],
            BlockKind::Heading { level: 2, .. }
        ));
        // A line that starts a list is no delimiter row.
        assert!(matches!(kinds("a | b\n- | -")[1], BlockKind::List { .. }));
        // What is above the header row is a paragraph.
        let blocks = kinds("text\na | b\n-|-");
        assert_eq!(blocks[0], para("text"));
        assert!(matches!(blocks[1], BlockKind::Table { .. }));
    }

    #[test]
    fn a_table_goes_on_to_a_blank_line_or_to_another_block() {
        let rows = |src: &str| -> (usize, Vec<TableRow>) {
            let mut blocks = kinds(src);
            match blocks.swap_remove(0) {
                BlockKind::Table { rows, .. } => (blocks.len(), rows),
                other => panic!("{other:?}"),
            }
        };
        // A line with no pipe is a row of one cell.
        let (after, read) = rows("| a | b |\n|---|---|\nbar\n===\n   [x]: /u\n|\n\ntext");
        assert_eq!(after, 1);
        let texts: Vec<_> = read.iter().map(|row| row.cells[0].text()).collect();
        assert_eq!(texts, [Some("bar"), Some("==="), Some("[x]: /u"), Some("")]);
        assert!(read.iter().all(|row| row.bare));
        let written: Vec<_> = read.iter().map(|row| row.written).collect();
        assert_eq!(written, [Some(1), Some(1), Some(1), Some(0)]);
        // What starts a block ends the table, and so does a line that is
        // indented as code is.
        for line in [
            "# h",
            "> q",
            "- x",
            "2. x",
            "***",
            "```",
            ":: page-break",
            "    code",
        ] {
            let (after, read) = rows(&format!("| a |\n|---|\n| 1 |\n{line}"));
            assert_eq!((after, read.len()), (1, 1), "{line}");
        }
        // In a directive, the line that closes it does.
        let blocks = kinds("::: table\n| a |\n|---|\n| 1 |\n:::");
        assert!(matches!(&blocks[0], BlockKind::Directive { children, .. }
            if children.len() == 1));
        // A line that has not the marks of what holds the table is not of it.
        let blocks = kinds("> | a |\n> |---|\nlazy");
        assert_eq!(blocks[1], para("lazy"));
    }

    #[test]
    fn many_lines_of_pipes_with_no_delimiter_row_are_read_once() {
        let bodies: [fn(usize) -> String; 6] = [
            |n| "| a |\n".repeat(n),
            // Nor does a delimiter row look far for its header rows: it stops
            // at the first row that has not its number of cells.
            |n| "| a | b |\n|---|\n".repeat(n / 2),
            |n| format!("{}|---|---|\n", "| a |\n".repeat(n)),
            // The same without the pipes at the ends, and with rows of a table.
            |n| "a | b\n-|\n".repeat(n / 2),
            |n| format!("{}-|-\n", "a\n".repeat(n)),
            |n| format!("a | b\n-|-\n{}", "c | d | e\nf\n".repeat(n / 2)),
        ];
        for make in bodies {
            assert_eq!(blocks_of(50_000, make), 1);
        }
    }

    #[test]
    fn many_lines_of_html_are_read_once() {
        let n = 25_000;
        for (line, blocks) in [
            ("<div>\n", 1),
            ("<!--\n", 1),
            ("<![CDATA[\n", 1),
            ("<pre>\n\n", 1),
            ("> <?\n", 1),
            ("<div>\n\n", n),
            ("<a>\n\n", n),
            ("a\n<a>\n", 1),
            ("<a b='\n", 1),
            ("</a\n", 1),
            ("- <div>\n", 1),
        ] {
            assert_eq!(blocks_of(n, |n| line.repeat(n)), blocks, "{line}");
        }
        for piece in ["a ", "a=", "a='", "<a ", "<!", "</"] {
            assert_eq!(blocks_of(3 * n, |n| format!("<{}", piece.repeat(n))), 1);
        }
    }

    #[test]
    fn many_lines_deep_in_or_far_in_are_read_once() {
        let deep = |n| format!("{}a\n", "   > ".repeat(30)).repeat(n);
        assert_eq!(blocks_of(5_000, deep), 1);
        let on = |n| format!("{}a\n{}", "> ".repeat(30), "        b\n".repeat(n));
        assert_eq!(blocks_of(25_000, on), 1);
        let steps = |n| {
            let step = |depth| format!("{}- a\n", "  ".repeat(depth));
            (0..30).map(step).collect::<String>().repeat(n)
        };
        assert_eq!(blocks_of(1_250, steps), 1);
        let far = |n| format!("a\n{}b", " ".repeat(n));
        assert_eq!(blocks_of(1_000_000, far), 1);
        let code = |n| format!("{}{}b", "    a\n".repeat(n), "  \n".repeat(n));
        assert_eq!(blocks_of(25_000, code), 2);
    }

    #[test]
    fn many_attribute_blocks_that_fail_do_not_slow_a_row_down() {
        for piece in ["| {a=\"", "| {.a ", "| {a=\"x\" ", "| {"] {
            let row = |n| format!("| a |\n|---|\n{}\n", piece.repeat(n));
            assert_eq!(blocks_of(5_000, row), 1);
        }
    }

    #[test]
    fn directives_nest_and_skip_code() {
        let src = "::: note {.warn}\n::: figure\ntext\n:::\n```\n:::\n```\n:::\n:: page-break {after=2}\n::not a directive";
        let blocks = kinds(src);
        let BlockKind::Directive {
            name,
            attrs,
            children,
        } = &blocks[0]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            (name.as_str(), attrs.classes.as_slice()),
            ("note", ["warn".to_string()].as_slice())
        );
        assert!(
            matches!(&children[0].kind, BlockKind::Directive { name, children, .. } if name == "figure" && children.len() == 1)
        );
        assert!(matches!(&children[1].kind, BlockKind::Code { text, .. } if text == ":::"));
        assert!(
            matches!(&blocks[1], BlockKind::Directive { name, attrs, children } if name == "page-break" && attrs.pairs.len() == 1 && children.is_empty())
        );
        assert_eq!(blocks[2], para("::not a directive"));
    }

    #[test]
    fn tabs_stand_on_the_line_of_a_directive_as_spaces_do() {
        let note = |children| BlockKind::Directive {
            name: "note".to_string(),
            attrs: Attrs {
                classes: vec!["x".to_string()],
                ..Attrs::default()
            },
            children,
        };
        for line in ["::: note {.x}", ":::\tnote\t{.x}\t", ":::note\t {\t.x\t}"] {
            let expected = [note(vec![block(2, para("a"))])];
            assert_eq!(kinds(&format!("{line}\na\n:::")), expected, "{line:?}");
        }
        assert_eq!(kinds(":: note\t{.x}\t"), [note(vec![])]);
        assert_eq!(code_of("::: note\twords").0, "bad-directive");
    }

    #[test]
    fn a_leaf_directive_needs_no_space_after_its_colons() {
        let leaf = |classes: &[&str]| BlockKind::Directive {
            name: "page-break".to_string(),
            attrs: Attrs {
                classes: classes.iter().map(ToString::to_string).collect(),
                ..Attrs::default()
            },
            children: Vec::new(),
        };
        for line in [
            ":: page-break",
            "::page-break",
            "::\tpage-break  ",
            "   ::page-break",
        ] {
            assert_eq!(kinds(line), [leaf(&[])], "{line:?}");
        }
        for line in [
            "::page-break{.x}",
            "::page-break\t{ .x }",
            ":: page-break{class=x} ",
        ] {
            assert_eq!(kinds(line), [leaf(&["x"])], "{line:?}");
        }
        // It ends a paragraph and a table, and a quote whose mark it lacks.
        assert_eq!(
            kinds("a\n::page-break\nb"),
            [para("a"), leaf(&[]), para("b")]
        );
        assert_eq!(kinds("| a |\n|---|\n::page-break")[1], leaf(&[]));
        assert_eq!(kinds("> a\n::page-break")[1], leaf(&[]));
        assert_eq!(kinds("- ::page-break\n---")[1], BlockKind::Rule);
        // What else two colons start is text.
        for line in [
            "::Page",
            "::1",
            "::page break",
            "::page{.x} break",
            "::page[break]{.x}",
            "::before { content: \"a\" }",
            "::a::b",
            "::a:",
            "\\::page-break",
        ] {
            let kinds = kinds(line);
            assert!(matches!(&kinds[..], [BlockKind::Paragraph(_)]), "{line:?}");
        }
    }

    #[test]
    fn a_block_directive_has_a_name_in_any_script() {
        let directive = |name: &str, children| BlockKind::Directive {
            name: name.to_string(),
            attrs: Attrs::default(),
            children,
        };
        for name in [
            "a",
            "page-break",
            "h2-",
            "gr\u{f6}\u{df}e",
            "gro\u{308}\u{df}e",
            "\u{301}a",
            "\u{41f}\u{440}\u{438}\u{441}\u{43f}\u{456}\u{432}",
            "\u{5ea}\u{5d6}\u{5db}\u{5d5}\u{5e8}\u{5ea}",
            "\u{e17}\u{e35}\u{e48}",
            "\u{6ce8}2-\u{610f}",
            "\u{20bb7}",
            "\u{663}x",
            "\u{e000}",
            "\u{378}",
        ] {
            assert!(is_directive_name(name), "{name}");
            let open = format!(":::{name}\na\n:::");
            assert_eq!(kinds(&open), [directive(name, vec![block(2, para("a"))])]);
            assert_eq!(kinds(&format!("::{name}")), [directive(name, vec![])]);
        }
        for name in [
            "Note",
            "noTe",
            "2col",
            "-a",
            "my_box",
            "a.b",
            "a:b",
            "Gr\u{f6}\u{df}e",
            "\u{6ce8}\u{610f}\u{ff01}",
            "\u{20ac}",
            "a\u{a0}b",
            "a\u{200b}b",
            "\u{202e}a",
        ] {
            assert!(!is_directive_name(name), "{name}");
            let error = parse_body(&format!("a\n:::{name} {{.x}}\n:::"), 1).unwrap_err();
            assert_eq!((error.code, error.line), ("bad-directive", 2), "{name}");
            assert!(
                error
                    .message
                    .starts_with(&format!("`{name}` is not a name"))
            );
            let leaf = kinds(&format!("::{name}"));
            assert!(matches!(&leaf[..], [BlockKind::Paragraph(_)]), "{name}");
        }
        assert!(!is_directive_name(""));
        // One in a line is in ASCII, so what is before a bracket is text.
        assert_eq!(kinds(":gr\u{f6}\u{df}e[a]"), [para(":gr\u{f6}\u{df}e[a]")]);
    }

    #[test]
    fn a_line_that_opens_no_directive_says_why() {
        for (line, why) in [
            (
                "::: {.note}",
                "a directive has a name before its attributes: `::: name {attributes}`",
            ),
            (
                "::: Note",
                "`Note` is not a name for a directive: one is made of letters, digits and `-`, \
                 without `A` to `Z`, and does not start with `0` to `9` or `-`",
            ),
            (
                "::: note some words",
                "nothing but an attribute block can stand after the name of a directive: \
                 `::: note {attributes}`",
            ),
            (
                ":::note{x}",
                "nothing but an attribute block can stand after the name of a directive: \
                 `::: note {attributes}`",
            ),
        ] {
            let error = parse_body(line, 1).unwrap_err();
            assert_eq!((error.code, &error.message[..]), ("bad-directive", why));
        }
    }

    #[test]
    fn two_colons_alone_close_nothing() {
        for (body, line) in [
            ("::", 1),
            ("a\n\n   ::\t ", 3),
            ("::note\na\n::", 3),
            ("::: note\na\n::\n:::", 3),
            ("a\n::", 2),
            ("> ::", 1),
            ("> a\n::", 2),
            ("- ::", 1),
            ("| a |\n|---|\n::", 3),
        ] {
            assert_eq!(code_of(body), ("bad-directive", line), "{body:?}");
        }
        for text in ["\\::", "a ::", "a\n    ::", "```\n::\n```", "    ::", ": :"] {
            assert!(parse_body(text, 1).is_ok(), "{text:?}");
        }
    }

    #[test]
    fn errors_carry_code_and_line() {
        assert_eq!(code_of("text\n\n::: note\ntext"), ("unclosed-directive", 3));
        assert_eq!(code_of("text\n\n::: {\ntext"), ("bad-directive", 3));
        assert_eq!(code_of("text\n\n:::"), ("bad-directive", 3));
        assert_eq!(code_of("::: Not Valid"), ("bad-directive", 1));
        assert_eq!(code_of(&"> ".repeat(40)).0, "too-deep");
    }

    fn to(target: &str, text: &str) -> Inline {
        Inline::Link {
            target: target.to_string(),
            title: String::new(),
            content: vec![t(text)],
        }
    }

    #[test]
    fn a_definition_leaves_no_block_and_is_named_from_anywhere() {
        let a = || BlockKind::Paragraph(vec![to("to:a", "a")]);
        // Before the link, after it, and in a block that holds blocks.
        assert_eq!(kinds("[a]: to:a\n\n[a]"), [a()]);
        assert_eq!(kinds("[a]\n\n[a]: to:a"), [a()]);
        assert_eq!(kinds("[a]\n\n> [a]: to:a"), [a(), BlockKind::Quote(vec![])]);
        assert_eq!(kinds("[a]\n\n- > [a]: to:a").len(), 2);
        assert_eq!(kinds("::: note\n[a]: to:a\n:::\n[a]")[1], a());
        // Of two with one name, the first.
        assert_eq!(kinds("[a]\n\n[a]: to:a\n[A]: to:b"), [a()]);
        // In a heading and in a cell.
        let BlockKind::Heading { content, .. } = &kinds("# [a]\n\n[a]: to:a")[0] else {
            panic!()
        };
        assert_eq!(content, &[to("to:a", "a")]);
        let BlockKind::Table { rows, .. } = &kinds("| x |\n|---|\n| [a] |\n\n[a]: to:a")[0] else {
            panic!()
        };
        assert_eq!(rows[0].cells[0].content, [to("to:a", "a")]);
        // The text after the definitions is the paragraph, on its own line.
        assert_eq!(
            parse_body("[a]: to:a\n[b]:\n  to:b\n  text [b]\n\nmore", 5)
                .unwrap()
                .0,
            [
                block(8, BlockKind::Paragraph(vec![t("text "), to("to:b", "b")])),
                block(10, para("more")),
            ]
        );
        // A definition does not end a paragraph.
        assert_eq!(
            kinds("text\n[a]: to:a"),
            [BlockKind::Paragraph(vec![
                t("text"),
                Inline::SoftBreak,
                t("[a]: to:a")
            ])]
        );
        // With no definition, the brackets are text.
        assert_eq!(kinds("[a][b] [a][] [a]"), [para("[a][b] [a][] [a]")]);
    }

    #[test]
    fn definitions_alone_are_no_paragraph() {
        // A line under them makes no heading of them: it is what it is alone.
        assert_eq!(
            kinds("[a]: to:a\n===\n[a]"),
            [BlockKind::Paragraph(vec![
                t("==="),
                Inline::SoftBreak,
                to("to:a", "a")
            ])]
        );
        assert_eq!(kinds("[a]: to:a\n---"), [BlockKind::Rule]);
        let heading = parse_body("[a]: to:a\ntext\n---", 1).unwrap().0;
        assert_eq!(heading[0].line, 2);
        assert!(matches!(
            heading[0].kind,
            BlockKind::Heading { level: 2, .. }
        ));
        // They are not of the list before them, and an item that starts with
        // them does not start with a blank line.
        let lists = kinds("- x\n\n[a]: to:a\n\n- y");
        assert_eq!(lists.len(), 2, "{lists:?}");
        let item = kinds("- [a]: to:a\n\n\n  text");
        let [BlockKind::List { items, .. }] = item.as_slice() else {
            panic!("{item:?}")
        };
        assert_eq!(items[0].len(), 1);
    }

    #[test]
    fn many_definitions_are_read_once() {
        type Body = fn(usize) -> String;
        let n = 25_000;
        let bodies: [(Body, usize); 12] = [
            (|n| "[a]: b\n".repeat(n), 0),
            (|n| "[a]: b\n\n".repeat(n), 0),
            (|n| "[a]: b\n\"c\n".repeat(n), 1),
            (|n| "[a]: b \"\n".repeat(n), 0),
            (|n| "[a]: b\n'\n".repeat(n), 0),
            (|n| "[a]: b (\n".repeat(n), 1),
            (|n| "[a]:\n".repeat(n), 0),
            (|n| "[a\n".repeat(n), 1),
            (|n| "[a]: b\n\n[a]\n\n".repeat(n), n),
            (
                |n| (0..n).map(|i| format!("[a{i}]: b\n\n[a{i}]\n\n")).collect(),
                n,
            ),
            (|n| format!("{}\n\n[a]: b", "[a] ".repeat(n)), 1),
            (|n| format!("[a]: b\n\n{}", "[a][".repeat(n)), 1),
        ];
        for (make, blocks) in bodies {
            assert_eq!(blocks_of(n, make), blocks, "{}", &make(20)[..20]);
        }
    }
}
