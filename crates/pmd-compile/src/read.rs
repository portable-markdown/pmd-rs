//! Reads Markdown as the blocks of a body.

use std::collections::HashSet;
use std::ops::Range;

use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, TableRow};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, RefDefs, Tag,
};

/// Something the compiler did that the author may want to know of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The line of the Markdown file.
    pub line: usize,
    pub text: String,
}

/// What a Markdown file holds.
pub(crate) struct Markdown {
    /// The block between two `---` lines at the top of the file, with its line.
    pub front: Option<(usize, String)>,
    /// The `line` of each block is its line in the Markdown file.
    pub blocks: Vec<Block>,
    pub notes: Vec<Note>,
}

/// Reads CommonMark with pipe tables, text that is struck through, list
/// items with a box, a metadata block and the quotes that GitHub shows as
/// notes. An attribute block that ends a heading is read as PMD reads it.
///
/// A footnote is a `footnote` directive where the Markdown has its text,
/// and a link to it where the Markdown refers to it.
///
/// What PMD has no syntax for is read as PMD reads it, as plain text:
/// math. So is raw HTML, apart from a comment, which is left out, and
/// `<br>`, which is a hard break.
pub(crate) fn read(source: &str) -> Markdown {
    // A box that ends the Markdown is a box only before the end of a line.
    let ended;
    let source = if source.ends_with('\n') {
        source
    } else {
        ended = format!("{source}\n");
        &ended
    };
    let (front, lines_before, body) = split_front(source);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM;
    let mut starts = vec![0];
    starts.extend(body.match_indices('\n').map(|(at, _)| at + 1));
    let mut parser = Parser::new_ext(body, options).into_offset_iter();
    let events: Vec<_> = parser.by_ref().collect();
    let left_out = left_out(body, options, &events, parser.reference_definitions());
    let mut reader = Reader {
        source: body,
        events,
        at: 0,
        starts,
        line_offset: lines_before,
        notes: Vec::new(),
        ticked: None,
    };
    let blocks = reader.blocks();
    for (at, text) in left_out {
        let line = reader.starts.partition_point(|&start| start <= at) + reader.line_offset;
        reader.note(line, text);
    }
    reader.notes.sort_by_key(|note| note.line);
    Markdown {
        front,
        blocks,
        notes: reader.notes,
    }
}

/// Splits off the front matter: the block between the two `---` lines at
/// the very top of the file. Done here, as plain text, before CommonMark
/// parsing ever sees the file - not with pulldown-cmark's own metadata-block
/// extension, whose scan for a `---` block does not know about fenced code
/// blocks, and can take a `---` meant to be inside, or around, a fence as
/// the block's own open or close, corrupting every fence after it.
///
/// Returns the front matter with its line (always 1) if the file opens
/// with a line that is only `---`, is followed by a non-blank line, and
/// has a closing `---`; otherwise the leading `---` is a thematic break,
/// not front matter, and the whole source is returned unchanged. Also
/// returns the number of lines the front matter and its closing `---`
/// took, and the rest of the file.
fn split_front(source: &str) -> (Option<(usize, String)>, usize, &str) {
    let mut lines = source.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (None, 0, source);
    };
    if first.trim_end_matches(['\r', '\n']) != "---" {
        return (None, 0, source);
    }
    let front_start = first.len();
    let mut offset = front_start;
    let mut count = 1;
    for line in lines {
        count += 1;
        let bare = line.trim_end_matches(['\r', '\n']);
        // A `---` followed by a blank line is a thematic break, not front matter.
        if count == 2 && bare.trim().is_empty() {
            return (None, 0, source);
        }
        if bare == "---" {
            let front = source[front_start..offset].to_string();
            return (Some((1, front)), count, &source[offset + line.len()..]);
        }
        offset += line.len();
    }
    // With no closing `---`, there is no front matter: the `---` is a thematic break.
    (None, 0, source)
}

/// How many definitions of one name are looked for after its first.
const MAX_AGAIN: usize = 32;

/// The definitions that are not in what is written, each with where it
/// starts in the source and the note on it: one that no link and no image
/// names, and a later one of a name that has one already. A link is written
/// with its target beside it, so the others leave nothing.
///
/// `first` is the first definition of each name, which is all that the
/// reader keeps. A later one is found by reading the source again with
/// another name given to the ones that are known, which leaves every line
/// what it was: as often as that turns up one more, up to `MAX_AGAIN` times.
fn left_out(
    source: &str,
    options: Options,
    events: &[(Event<'_>, Range<usize>)],
    first: &RefDefs<'_>,
) -> Vec<(usize, &'static str)> {
    let mut found = Vec::new();
    let mut named = HashSet::new();
    for (event, _) in events {
        if let Event::Start(Tag::Link { link_type, id, .. } | Tag::Image { link_type, id, .. }) =
            event
            && matches!(
                link_type,
                LinkType::Reference | LinkType::Collapsed | LinkType::Shortcut
            )
            && let Some(definition) = first.get(id)
        {
            named.insert(definition.span.start);
        }
    }
    // A character that the source does not hold, to make names of.
    let Some(other) = ('\u{1}'..='\u{8}').find(|&ch| !source.contains(ch)) else {
        return found;
    };
    let mut renamed = String::new();
    for (_, definition) in first.iter() {
        if !named.contains(&definition.span.start) {
            let text = "a definition that no link and no image names is left out";
            found.push((definition.span.start, text));
        }
        if renamed.is_empty() {
            renamed = source.to_string();
        }
        rename(&mut renamed, definition.span.start, other);
    }
    for _ in 0..MAX_AGAIN {
        if renamed.is_empty() {
            break;
        }
        let parser = Parser::new_ext(&renamed, options);
        let again: Vec<usize> = parser
            .reference_definitions()
            .iter()
            .filter(|(name, _)| first.get(name).is_some())
            .map(|(_, definition)| definition.span.start)
            .collect();
        if again.is_empty() {
            break;
        }
        for start in again {
            found.push((start, "a second definition of a name is left out"));
            rename(&mut renamed, start, other);
        }
    }
    found
}

/// Gives the definition that starts at `start` with its `[` a name made of
/// `other`, of the length that its name has. Its lines stay as they are.
fn rename(text: &mut String, start: usize, other: char) {
    let mut name = String::new();
    let mut chars = text[start + 1..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            ']' => break,
            '\n' => name.push(ch),
            // A bracket after a backslash is of the name.
            '\\' => {
                name.push(other);
                match chars.next() {
                    Some('\n') => name.push('\n'),
                    Some(next) => name.extend(std::iter::repeat_n(other, next.len_utf8())),
                    None => {}
                }
            }
            _ => name.extend(std::iter::repeat_n(other, ch.len_utf8())),
        }
    }
    text.replace_range(start + 1..start + 1 + name.len(), &name);
}

struct Reader<'a> {
    source: &'a str,
    events: Vec<(Event<'a>, Range<usize>)>,
    /// The index of the next event.
    at: usize,
    /// Where each line of the source starts.
    starts: Vec<usize>,
    /// Lines of the file before the source, for a line past the front matter.
    line_offset: usize,
    notes: Vec<Note>,
    /// The box that the list item being read starts with, once it is met:
    /// whether it is ticked.
    ticked: Option<bool>,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<&Event<'a>> {
        self.events.get(self.at).map(|(event, _)| event)
    }

    /// The line of the next event.
    fn line(&self) -> usize {
        let offset = self.events.get(self.at).map_or(0, |(_, range)| range.start);
        self.starts.partition_point(|&start| start <= offset) + self.line_offset
    }

    fn note(&mut self, line: usize, text: impl Into<String>) {
        self.notes.push(Note {
            line,
            text: text.into(),
        });
    }

    /// Steps over the event that ends what was being read.
    fn end(&mut self) {
        debug_assert!(matches!(self.peek(), Some(Event::End(_)) | None));
        self.at += 1;
    }

    /// The text of the events up to the end of what was being read.
    fn raw(&mut self) -> String {
        let mut text = String::new();
        while let Some(event) = self.peek() {
            match event {
                Event::End(_) => break,
                Event::Text(part) | Event::Html(part) | Event::InlineHtml(part) => {
                    text.push_str(part);
                }
                _ => {}
            }
            self.at += 1;
        }
        self.end();
        text
    }

    /// The last line of the code block that is being read, between lines of
    /// backticks or tildes, if it has no closing line: it ends where what
    /// holds it ends. `range` is where the block is in the source. A closing
    /// line is what the block has after its text, or after its first line
    /// where it has no text.
    fn left_open(&self, range: &Range<usize>) -> Option<usize> {
        let texts = self.events[self.at..]
            .iter()
            .take_while(|(event, _)| !matches!(event, Event::End(_)))
            .filter(|(event, _)| matches!(event, Event::Text(_)));
        let block = &self.source[range.clone()];
        let first = block.find('\n').map_or(block.len(), |at| at + 1);
        let text_end = texts
            .map(|(_, text)| text.end)
            .max()
            .unwrap_or(range.start + first)
            .clamp(range.start, range.end);
        if self.source[text_end..range.end].contains(['`', '~']) {
            return None;
        }
        let last = range.end.saturating_sub(1).max(range.start);
        Some(self.starts.partition_point(|&start| start <= last))
    }

    /// The note on a row of a table that is written with fewer cells than
    /// the table has columns, or with more: it is read as GitHub Flavored
    /// Markdown reads it, and written with a cell for each column. `row` is
    /// where the row is in the source, and `last` where the last of the
    /// cells is that were read from it. A cell that the row does not have is
    /// read as nothing at the end of the row, and a cell that has no column
    /// is not read: the row then has more than a pipe after the last one
    /// that is.
    fn uneven(&self, row: &Range<usize>, last: &Range<usize>) -> Option<&'static str> {
        if last.start >= row.end {
            return Some(
                "a table row with fewer cells than the table has columns is filled with empty cells",
            );
        }
        let rest = self.source[last.end..row.end].trim();
        let rest = rest.strip_prefix('|').unwrap_or(rest);
        (!rest.trim().is_empty()).then_some(
            "a table row with more cells than the table has columns is cut: the cells that have no column are left out",
        )
    }

    /// The blocks up to the end of what holds them.
    fn blocks(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        while let Some(event) = self.peek() {
            let line = self.line();
            let range = self.events[self.at].1.clone();
            let kind = match event.clone() {
                Event::End(_) => break,
                Event::Rule => {
                    self.at += 1;
                    BlockKind::Rule
                }
                Event::Start(tag) if is_block(&tag) => {
                    self.at += 1;
                    match self.block(tag, line, range) {
                        Some(kind) => kind,
                        None => continue,
                    }
                }
                // The box of an item that has nothing on the line of the box.
                Event::TaskListMarker(ticked) => {
                    self.at += 1;
                    self.ticked = Some(ticked);
                    continue;
                }
                // In a list with no blank lines, the text of an item is not
                // in a paragraph.
                _ => BlockKind::Paragraph(self.inlines()),
            };
            out.push(Block { line, kind });
        }
        out
    }

    /// The block that `tag` starts, if it is one that the body holds.
    fn block(&mut self, tag: Tag<'a>, line: usize, range: Range<usize>) -> Option<BlockKind> {
        Some(match tag {
            Tag::Paragraph => {
                let content = self.inlines();
                self.end();
                BlockKind::Paragraph(content)
            }
            Tag::Heading { level, .. } => {
                let mut content = self.inlines();
                self.end();
                BlockKind::Heading {
                    level: level as u8,
                    attrs: trailing_attrs(&mut content, &self.source[range]),
                    content,
                }
            }
            Tag::BlockQuote(kind) => {
                let children = self.blocks();
                self.end();
                let class = match kind {
                    None => return Some(BlockKind::Quote(children)),
                    Some(BlockQuoteKind::Note) => None,
                    Some(BlockQuoteKind::Tip) => Some("tip"),
                    Some(BlockQuoteKind::Important) => Some("important"),
                    Some(BlockQuoteKind::Warning) => Some("warning"),
                    Some(BlockQuoteKind::Caution) => Some("caution"),
                };
                BlockKind::Directive {
                    name: "note".to_string(),
                    attrs: Attrs {
                        classes: class.iter().map(|class| class.to_string()).collect(),
                        ..Attrs::default()
                    },
                    children,
                }
            }
            Tag::CodeBlock(kind) => {
                let info = match kind {
                    CodeBlockKind::Fenced(info) => {
                        if let Some(last) = self.left_open(&range) {
                            let text = format!(
                                "a code block with no closing line is closed after line {last}"
                            );
                            self.note(line, text);
                        }
                        info.to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                let text = self.raw();
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                BlockKind::Code {
                    info,
                    text,
                    open: false,
                }
            }
            Tag::HtmlBlock => {
                let raw = self.raw();
                let html = without_comments(&raw);
                if html.len() < raw.len() {
                    self.note(line, LEFT_OUT);
                }
                let mut content = Vec::new();
                for text in html.lines().filter(|text| !text.trim().is_empty()) {
                    if !content.is_empty() {
                        content.push(Inline::SoftBreak);
                    }
                    content.push(Inline::Text(text.to_string()));
                }
                if content.is_empty() {
                    return None;
                }
                self.note(line, "HTML is kept as the text it is");
                BlockKind::Paragraph(content)
            }
            Tag::List(start) => {
                let (mut items, mut ticked) = (Vec::new(), Vec::new());
                while matches!(self.peek(), Some(Event::Start(Tag::Item))) {
                    self.at += 1;
                    // The box of an item comes with the first of its text,
                    // before any list that the item holds.
                    let outer = self.ticked.take();
                    items.push(self.blocks());
                    ticked.push(std::mem::replace(&mut self.ticked, outer));
                    self.end();
                }
                self.end();
                // As the parser gives them: no entries for a list with no box.
                if ticked.iter().all(Option::is_none) {
                    ticked.clear();
                }
                BlockKind::List {
                    start,
                    items,
                    ticked,
                }
            }
            Tag::Table(alignment) => {
                let align = alignment.iter().map(|alignment| match alignment {
                    Alignment::None => Align::None,
                    Alignment::Left => Align::Left,
                    Alignment::Center => Align::Center,
                    Alignment::Right => Align::Right,
                });
                let mut head = Vec::new();
                let mut rows = Vec::new();
                loop {
                    let line = self.line();
                    let header = match self.peek() {
                        Some(Event::Start(Tag::TableHead)) => true,
                        Some(Event::Start(Tag::TableRow)) => false,
                        _ => break,
                    };
                    let row = self.events[self.at].1.clone();
                    self.at += 1;
                    let mut cells = Vec::new();
                    let mut last = None;
                    while matches!(self.peek(), Some(Event::Start(Tag::TableCell))) {
                        last = Some(self.events[self.at].1.clone());
                        self.at += 1;
                        cells.push(Cell {
                            content: self.inlines(),
                            plain: false,
                            join: None,
                        });
                        self.end();
                    }
                    self.end();
                    if let Some(text) = last.and_then(|last| self.uneven(&row, &last)) {
                        self.note(line, text);
                    }
                    let row = TableRow {
                        line,
                        attrs: Attrs::default(),
                        cells,
                        written: None,
                        bare: false,
                    };
                    if header {
                        head.push(row);
                    } else {
                        rows.push(row);
                    }
                }
                self.end();
                BlockKind::Table {
                    align: align.collect(),
                    head,
                    rows,
                    bare: false,
                }
            }
            Tag::FootnoteDefinition(label) => {
                let mut children = self.blocks();
                self.end();
                // The note starts with what the text calls it by.
                let mark = Inline::Text(format!("[{label}] "));
                match children.first_mut().map(|first| &mut first.kind) {
                    Some(BlockKind::Paragraph(content)) => content.insert(0, mark),
                    _ => children.insert(
                        0,
                        Block {
                            line,
                            kind: BlockKind::Paragraph(vec![mark]),
                        },
                    ),
                }
                BlockKind::Directive {
                    name: "footnote".to_string(),
                    attrs: Attrs {
                        id: Some(footnote_id(&label)),
                        ..Attrs::default()
                    },
                    children,
                }
            }
            // Not asked for, so not given. If it is, its content is kept.
            _ => {
                let children = self.blocks();
                self.end();
                BlockKind::Quote(children)
            }
        })
    }

    /// The inlines up to the end of what holds them, or up to a block.
    fn inlines(&mut self) -> Vec<Inline> {
        let mut out = Vec::new();
        while let Some(event) = self.peek() {
            let line = self.line();
            let event = event.clone();
            if matches!(event, Event::End(_) | Event::Rule) {
                break;
            }
            if matches!(&event, Event::Start(tag) if is_block(tag)) {
                break;
            }
            self.at += 1;
            match event {
                Event::Text(text) => out.push(Inline::Text(text.to_string())),
                Event::Code(text) => out.push(Inline::Code(text.to_string())),
                Event::SoftBreak => out.push(Inline::SoftBreak),
                Event::HardBreak => out.push(Inline::HardBreak),
                Event::TaskListMarker(ticked) => self.ticked = Some(ticked),
                Event::Html(html) | Event::InlineHtml(html) => {
                    let tag: String = html.chars().filter(|ch| !ch.is_whitespace()).collect();
                    let kept = without_comments(&html);
                    if kept.len() < html.len() {
                        self.note(line, LEFT_OUT);
                    }
                    let html = kept;
                    if matches!(tag.to_ascii_lowercase().as_str(), "<br>" | "<br/>") {
                        out.push(Inline::HardBreak);
                    } else if !html.is_empty() {
                        self.note(line, "HTML is kept as the text it is");
                        out.push(Inline::Text(html));
                    }
                }
                Event::FootnoteReference(label) => out.push(Inline::Link {
                    target: format!("#{}", footnote_id(&label)),
                    title: String::new(),
                    content: vec![Inline::Text(format!("[{label}]"))],
                }),
                Event::Start(Tag::Emphasis) => {
                    let content = self.inlines();
                    self.end();
                    out.push(Inline::Emph(content));
                }
                Event::Start(Tag::Strong) => {
                    let content = self.inlines();
                    self.end();
                    out.push(Inline::Strong(content));
                }
                Event::Start(Tag::Strikethrough) => {
                    let content = self.inlines();
                    self.end();
                    out.push(Inline::Strike(content));
                }
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    ..
                }) => {
                    let content = self.inlines();
                    self.end();
                    let target = match link_type {
                        LinkType::Email if !dest_url.contains(':') => format!("mailto:{dest_url}"),
                        _ => dest_url.to_string(),
                    };
                    let title = title.to_string();
                    out.push(Inline::Link {
                        target,
                        title,
                        content,
                    });
                }
                Event::Start(Tag::Image {
                    dest_url, title, ..
                }) => {
                    let content = self.inlines();
                    self.end();
                    out.push(Inline::Image {
                        target: dest_url.to_string(),
                        title: title.to_string(),
                        alt: plain(&content),
                    });
                }
                // Not asked for, so not given. If it is, its content is kept.
                Event::Start(_) => {
                    out.extend(self.inlines());
                    self.end();
                }
                _ => {}
            }
        }
        out
    }
}

/// Takes the attribute block that ends a heading out of its content, by
/// the rule of PMD: after a space, in the syntax of section 3.2 of
/// `SPEC.md`. `source` is the heading as the Markdown has it, where a brace
/// after a backslash starts no block.
fn trailing_attrs(content: &mut [Inline], source: &str) -> Attrs {
    let none = Attrs::default();
    let Some(Inline::Text(text)) = content.last_mut() else {
        return none;
    };
    if !text.ends_with('}') {
        return none;
    }
    // The block starts at the first brace from which the parser reads one.
    let read = |block: &str| {
        let written = source.lines().any(|line| {
            let before = line.trim_end().strip_suffix(block);
            before.is_some_and(|before| before.ends_with(' '))
        });
        let file = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n# - {block}\n%PMD:end\n");
        let heading = pmd_parser::parse(&file).ok()?.body.into_iter().next()?;
        match heading.kind {
            BlockKind::Heading { attrs, content, .. } => {
                let whole = content == [Inline::Text("-".to_string())];
                (written && whole && attrs != none).then_some(attrs)
            }
            _ => None,
        }
    };
    let mut braces = text.match_indices('{').map(|(at, _)| at);
    let found = braces.find_map(|open| Some((open, read(&text[open..])?)));
    match found {
        Some((open, attrs)) => {
            text.truncate(open);
            attrs
        }
        None => none,
    }
}

/// The id of the footnote that the Markdown calls `label`.
fn footnote_id(label: &str) -> String {
    let part = |ch: char| match ch {
        ch if ch.is_ascii_alphanumeric() || ch == '_' => ch,
        _ => '-',
    };
    format!("fn-{}", label.chars().map(part).collect::<String>())
}

/// Whether the tag starts a block.
fn is_block(tag: &Tag<'_>) -> bool {
    !matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

/// An id or a class, as an attribute block writes it.
pub(crate) fn is_name(name: &str) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':');
    !name.is_empty() && name.bytes().all(part)
}

/// The note on a comment: it is no text of the document, and PMD has no
/// place for it.
const LEFT_OUT: &str = "a comment in HTML is left out";

/// HTML without its comments.
fn without_comments(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find("<!--") {
        out.push_str(&rest[..open]);
        rest = match rest[open..].find("-->") {
            Some(close) => &rest[open + close + 3..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The text of inlines, without their markup: what an image has for its
/// alternative text.
pub(crate) fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => out.push_str(text),
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => out.push_str(&plain(content)),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::read;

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

    /// What a line starts with: the marks of quotes and of list items, and
    /// spaces.
    const HOLDS: [&str; 12] = [
        "", "", "", "", "> ", ">", "- ", "1. ", "  ", "   ", "    ", "> > ",
    ];

    /// What follows the start of a line: lines that open a code block, or
    /// close one, or do neither.
    const FENCES: [&str; 14] = [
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
        "",
        "",
        "# heading",
    ];

    /// The note on a code block with no closing line is on the blocks that a
    /// reader of PMD finds open in the same text, and on no other: the lines
    /// of the notes on made-up Markdown are the lines of its errors.
    #[test]
    fn a_code_block_with_no_closing_line_has_a_note() {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let (mut read_both, mut open) = (0, 0);
        for _ in 0..20_000 {
            let mut body = String::new();
            for _ in 0..1 + dice.roll(8) {
                for _ in 0..dice.roll(3) {
                    body.push_str(HOLDS[dice.roll(HOLDS.len())]);
                }
                body.push_str(FENCES[dice.roll(FENCES.len())]);
                body.push('\n');
            }
            let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{body}\n%PMD:end\n");
            let Ok(document) = pmd_parser::parse(&file) else {
                continue;
            };
            read_both += 1;
            // The body starts on the fifth line of the file.
            let errors: Vec<usize> = pmd_parser::check(&document)
                .iter()
                .filter(|error| error.code == "unclosed-fence")
                .map(|error| error.line - 4)
                .collect();
            let notes: Vec<usize> = read(&body)
                .notes
                .iter()
                .filter(|note| note.text.contains("no closing line"))
                .map(|note| note.line)
                .collect();
            open += usize::from(!errors.is_empty());
            assert_eq!(notes, errors, "{body:?}");
        }
        // Enough of the bodies have a block left open for this to say something.
        assert!(
            read_both > 19_000 && open > 10_000,
            "{read_both} bodies read, {open} with a code block left open"
        );
    }

    /// What a line with definitions and names is made of.
    const NAMES: [&str; 40] = [
        "[a]: x:a",
        "[b]: <x:b> 'title'",
        "[A]: x:other",
        "[c d]: x:c \"t\"",
        "[a]:",
        "[b]: x:b \"t\" no",
        "[e]: x:e (t",
        "x:y",
        "'t'",
        "text",
        "more",
        "",
        "",
        "",
        "===",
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
        "`[a]`",
        "[a",
        "]",
        "[",
        "[]",
        "(x:r)",
        "[a [b] c]",
        "[a [x] c][b]",
        "\\[a]",
        "[x]: x:x",
    ];

    /// The notes on the definitions that are left out are on the definitions
    /// that a reader of PMD reports in the same text, and on no other: the
    /// lines of the two notes on made-up Markdown are the lines of the two
    /// errors. Left out, as in the test of links by reference beside a
    /// CommonMark reader: a backslash and a bracket straight after a bracket,
    /// and a definition in a quote or a list item with its target on a line
    /// of its own.
    #[test]
    fn a_definition_that_is_left_out_has_a_note() {
        let starts = ["", "", "", "", "> ", "- ", "1. ", "  ", "    "];
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let (mut read_both, mut unused, mut again) = (0, 0, 0);
        for _ in 0..30_000 {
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
                let line = body.rsplit('\n').next().unwrap_or_default();
                if line.trim_end().ends_with("]:") && line.starts_with(['>', '-', '1']) {
                    body.push_str(" x:y");
                }
                body.push('\n');
            }
            if dice.roll(2) == 0 {
                body.push_str("\n[a]: x:last\n[b]: x:b\n");
            }
            let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{body}\n%PMD:end\n");
            let Ok(document) = pmd_parser::parse(&file) else {
                continue;
            };
            read_both += 1;
            // The body starts on the fifth line of the file.
            let errors: Vec<(usize, bool)> = pmd_parser::check(&document)
                .iter()
                .filter(|error| error.code.ends_with("-definition"))
                .map(|error| (error.line - 4, error.code == "duplicate-definition"))
                .collect();
            let notes: Vec<(usize, bool)> = read(&body)
                .notes
                .iter()
                .filter(|note| note.text.contains("definition"))
                .map(|note| (note.line, note.text.contains("second")))
                .collect();
            unused += usize::from(errors.iter().any(|error| !error.1));
            again += usize::from(errors.iter().any(|error| error.1));
            assert_eq!(notes, errors, "{body:?}");
        }
        // Enough of the bodies have a definition of each kind for this to say
        // something.
        assert!(
            read_both > 29_000 && unused > 8_000 && again > 1_000,
            "{read_both} bodies read, {unused} with a definition that nothing names, {again} \
             with a second definition of a name"
        );
    }

    /// What a line of Markdown with tables is: rows of one to four cells,
    /// rows that can be delimiter rows, and lines that end a table.
    const ROWS: [&str; 20] = [
        "| a |",
        "| a | b |",
        "| 1 | 2 | 3 |",
        "| x | y | z | w |",
        "| *a* | `b` |",
        "| a \\| b | c |",
        "| `a \\| b` | [x](x:y) |",
        "| |",
        "| a | |",
        "| a | b ||",
        "|| b |",
        "|---|",
        "|---|---|",
        "|:--|--:|",
        "| :-: | - | --- |",
        "|-|-|-|-|",
        "",
        "",
        "# heading",
        "***",
    ];

    /// A header row and a delimiter row of as many cells, which start a
    /// table.
    const HEADS: [(&str, &str); 4] = [
        ("| a |", "|---|"),
        ("| a | b |", "|---|:-:|"),
        ("| a | b | c |", "|:--|--:|---|"),
        ("|a|b|c|d|", "|-|-|-|-|"),
    ];

    /// What every line of it starts with: the start of the first line, and
    /// of the lines after it.
    const BEFORE: [(&str, &str); 6] = [
        ("", ""),
        ("", ""),
        ("", ""),
        ("> ", "> "),
        ("- ", "  "),
        ("  ", "  "),
    ];

    /// The notes on the rows of a table that are filled or cut are on the
    /// rows that a reader of PMD reports in the same text, and on no other:
    /// the lines and the kinds of the notes on made-up Markdown are those of
    /// its errors.
    #[test]
    fn a_table_row_that_is_filled_or_cut_has_a_note() {
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let (mut filled, mut cut) = (0, 0);
        for _ in 0..30_000 {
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
            let file = format!("%PMD-0.1\n%PMD:meta\ntitle: -\n%PMD:body\n{body}\n%PMD:end\n");
            let document = pmd_parser::parse(&file).unwrap();
            // The body starts on the fifth line of the file. A row with too
            // many cells is told how a pipe is written that is text.
            let errors: Vec<(usize, bool)> = pmd_parser::check(&document)
                .iter()
                .filter(|error| error.code == "bad-table")
                .map(|error| (error.line - 4, error.message.contains("pipe")))
                .collect();
            let notes: Vec<(usize, bool)> = read(&body)
                .notes
                .iter()
                .filter(|note| note.text.contains("table row"))
                .map(|note| (note.line, note.text.contains("cut")))
                .collect();
            filled += usize::from(errors.iter().any(|(_, cut)| !cut));
            cut += usize::from(errors.iter().any(|(_, cut)| *cut));
            assert_eq!(notes, errors, "{body:?}");
        }
        // Enough of the texts have a row of each kind for this to say
        // something.
        assert!(
            filled > 8_000 && cut > 8_000,
            "{filled} with a row that is filled, {cut} with one that is cut"
        );
    }
}
