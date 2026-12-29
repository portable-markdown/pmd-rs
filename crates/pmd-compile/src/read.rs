//! Reads Markdown as the blocks of a body.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, TableRow};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, RefDefs, Tag,
};

use crate::{front, places};

/// Something the compiler did that the author may want to know of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// The line of the Markdown file.
    pub line: usize,
    pub text: String,
}

/// What a Markdown file holds.
pub(crate) struct Markdown {
    /// The text between two `---` lines at the top of the file, with the line
    /// of the first.
    pub front: Option<(usize, String)>,
    /// The `line` of each block is its line in the Markdown file.
    pub blocks: Vec<Block>,
    /// The lines of the links and images with each target, in their order.
    pub lines: HashMap<String, VecDeque<usize>>,
    pub notes: Vec<Note>,
}

/// Reads CommonMark with pipe tables, text that is struck through, list
/// items with a box, front matter and the quotes that GitHub shows as
/// notes. An attribute block that ends a heading is read as PMD reads it.
///
/// A footnote is a `footnote` directive where the Markdown has its text,
/// and a link to it where the Markdown refers to it.
///
/// TeX between `$...$` and `$$...$$` is kept as math. Raw HTML, apart from a
/// comment, is left out, and `<br>` is a hard break.
pub(crate) fn read(source: &str) -> Markdown {
    // The lines of the front matter are blank to what reads the rest, which
    // so has the lines of the file.
    let front = front::split(source);
    let rest;
    let (front, source) = match front {
        Some((line, text, end)) => {
            let lines = source[..end].matches('\n').count();
            rest = "\n".repeat(lines) + &source[end..];
            (Some((line, text.to_string())), rest.as_str())
        }
        None => (None, source),
    };
    // A box that ends the Markdown is a box only before the end of a line.
    let ended;
    let source = if source.ends_with('\n') {
        source
    } else {
        ended = format!("{source}\n");
        &ended
    };
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
        | Options::ENABLE_MATH;
    let fenced = with_plain_fences(source);
    let mut starts = vec![0];
    starts.extend(source.match_indices('\n').map(|(at, _)| at + 1));
    let mut parser = Parser::new_ext(&fenced, options).into_offset_iter();
    let events: Vec<_> = parser.by_ref().collect();
    let left_out = left_out(&fenced, options, &events, parser.reference_definitions());
    let mut reader = Reader {
        source,
        events,
        at: 0,
        starts,
        lines: HashMap::new(),
        footnotes: Footnotes::default(),
        notes: Vec::new(),
        ticked: None,
    };
    let blocks = reader.blocks();
    for (at, text) in left_out {
        let line = reader.starts.partition_point(|&start| start <= at);
        reader.note(line, text);
    }
    reader.notes.sort_by_key(|note| note.line);
    Markdown {
        front,
        blocks,
        lines: reader.lines,
        notes: reader.notes,
    }
}

/// The source with a space for each tab that ends a line of nothing but
/// backticks or tildes, which `pulldown-cmark` does not take for the end of a
/// code block with a tab after them. Every line and every byte stays where
/// it is, so that what is read can be looked up in the source.
fn with_plain_fences(source: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(source);
    let mut start = 0;
    for line in source.split_inclusive('\n') {
        let end = start + line.trim_end_matches('\n').len();
        let marks = start + source[start..end].trim_end_matches([' ', '\t']).len();
        if source[marks..end].contains('\t') {
            let fence = source[start..marks].trim_start_matches([' ', '\t', '>']);
            let of = |mark: char| fence.chars().all(|ch| ch == mark);
            if fence.len() >= 3 && (of('`') || of('~')) {
                out.to_mut()
                    .replace_range(marks..end, &" ".repeat(end - marks));
            }
        }
        start += line.len();
    }
    out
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
    /// The lines of the links and images with each target.
    lines: HashMap<String, VecDeque<usize>>,
    footnotes: Footnotes,
    notes: Vec<Note>,
    /// The box that the list item being read starts with, once it is met:
    /// whether it is ticked.
    ticked: Option<bool>,
}

/// The ids of the footnotes.
#[derive(Default)]
struct Footnotes {
    /// By what the Markdown calls the footnote, in lower case, and whether
    /// its text was read.
    ids: HashMap<String, (String, bool)>,
    taken: HashSet<String>,
    counts: HashMap<String, usize>,
}

impl Footnotes {
    fn new_id(&mut self, label: &str) -> String {
        let name = Some(places::ascii(label)).filter(|name| !name.is_empty());
        let stem = format!("fn-{}", name.as_deref().unwrap_or("note"));
        places::unique(&stem, &mut self.taken, &mut self.counts)
    }

    /// The id of the footnote that a reference calls `label`.
    fn referred(&mut self, label: &str) -> String {
        let key = label.to_lowercase();
        if let Some((id, _)) = self.ids.get(&key) {
            return id.clone();
        }
        let id = self.new_id(label);
        self.ids.insert(key, (id.clone(), false));
        id
    }

    /// The id of the footnote whose text is under `label`, and whether that
    /// name has a text already.
    fn defined(&mut self, label: &str) -> (String, bool) {
        let id = self.referred(label);
        match self.ids.get_mut(&label.to_lowercase()) {
            Some((_, again @ false)) => {
                *again = true;
                (id, false)
            }
            _ => (self.new_id(label), true),
        }
    }
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<&Event<'a>> {
        self.events.get(self.at).map(|(event, _)| event)
    }

    /// The line of the next event.
    fn line(&self) -> usize {
        let offset = self.events.get(self.at).map_or(0, |(_, range)| range.start);
        self.starts.partition_point(|&start| start <= offset)
    }

    fn note(&mut self, line: usize, text: impl Into<String>) {
        self.notes.push(Note {
            line,
            text: text.into(),
        });
    }

    /// Keeps the line of a link or an image.
    fn target(&mut self, target: &str, line: usize) {
        let lines = self.lines.entry(target.to_string()).or_default();
        lines.push_back(line);
    }

    /// Steps over the event that ends what was being read.
    fn end(&mut self) {
        debug_assert!(matches!(self.peek(), Some(Event::End(_)) | None));
        self.at += 1;
    }

    /// The text of the events up to the end of what was being read.
    fn raw(&mut self) -> String {
        let mut text = String::new();
        while let Some((event, range)) = self.events.get(self.at) {
            match event {
                Event::End(_) => break,
                Event::Text(part) | Event::Html(part) | Event::InlineHtml(part) => {
                    // As the source has it, with its tabs, where the text is
                    // what the source has.
                    let whole = range.len() == part.len();
                    text.push_str(if whole {
                        &self.source[range.clone()]
                    } else {
                        part
                    });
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
                let is_break = |inline: &Inline| match inline {
                    Inline::Text(text) => text.trim_matches([' ', '\t']).is_empty(),
                    inline => matches!(inline, Inline::SoftBreak | Inline::HardBreak),
                };
                if !content.is_empty() && content.iter().all(is_break) {
                    self.note(line, BREAKS);
                    return None;
                }
                match content.as_slice() {
                    [Inline::Math { tex, display: true }] => BlockKind::Math {
                        tex: block_math_tex(tex),
                    },
                    _ => BlockKind::Paragraph(content),
                }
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
                if let Some(names) = only_names(&html) {
                    let names = names.into_iter().map(|name| places::named(name, line));
                    return Some(BlockKind::Paragraph(names.collect()));
                }
                let tags = html.split_inclusive('>').map(str::trim);
                let mut tags = tags.filter(|tag| !tag.is_empty()).peekable();
                if tags.peek().is_some() && tags.all(is_line_break) {
                    self.note(line, BREAKS);
                    return None;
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
                // The lines of a paragraph have no spaces before them, and
                // between the tags of `<pre>` those are of the text.
                let start = html.trim_start().get(..4).unwrap_or_default();
                let mut inner = html.trim().lines().skip(1);
                let spaced = inner.any(|text| text.is_empty() || text.starts_with([' ', '\t']));
                let text = match start.eq_ignore_ascii_case("<pre") && spaced {
                    true => {
                        "HTML is kept as the text it is, but `<pre>` loses its blank lines and the spaces before its lines"
                    }
                    false => "HTML is kept as the text it is",
                };
                self.note(line, text);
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
                let (id, again) = self.footnotes.defined(&label);
                if again {
                    let text = format!(
                        "a second footnote `{label}` is kept, and what refers to it leads to the first"
                    );
                    self.note(line, text);
                }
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
                        id: Some(id),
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
        // The `<a>` with a name that is open: where its content starts, and
        // the target that it is a link to as well.
        let mut open: Option<(usize, Option<String>)> = None;
        while let Some(event) = self.peek() {
            let line = self.line();
            let event = event.clone();
            let range = self.events[self.at].1.clone();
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
                Event::InlineMath(text) => out.push(Inline::Math {
                    tex: text.to_string(),
                    display: false,
                }),
                Event::DisplayMath(text) => out.push(Inline::Math {
                    tex: text.to_string(),
                    display: true,
                }),
                Event::SoftBreak => out.push(Inline::SoftBreak),
                // Tabs break no line, though the parser had spaces for them.
                Event::HardBreak if self.source[range].contains('\t') => {
                    out.push(Inline::SoftBreak);
                }
                Event::HardBreak => out.push(Inline::HardBreak),
                Event::TaskListMarker(ticked) => self.ticked = Some(ticked),
                Event::Html(html) | Event::InlineHtml(html) => {
                    let tag: String = html.chars().filter(|ch| !ch.is_whitespace()).collect();
                    let kept = without_comments(&html);
                    if kept.len() < html.len() {
                        self.note(line, LEFT_OUT);
                    }
                    let html = kept;
                    let anchor = anchor(&html);
                    // An `<a>` ends the one before it too.
                    let end = open.is_some() && tag.eq_ignore_ascii_case("</a>");
                    if end || anchor.is_some() {
                        close(&mut out, open.take());
                    }
                    if end {
                        continue;
                    }
                    if let Some(Anchor { names, target }) = anchor
                        && !names.is_empty()
                    {
                        let named = |name| places::named(name, line);
                        out.extend(names.into_iter().map(named));
                        if let Some(target) = &target {
                            self.target(target, line);
                        }
                        open = (!tag.ends_with("/>")).then_some((out.len(), target));
                    } else if is_line_break(&html) {
                        out.push(Inline::HardBreak);
                    } else if !html.is_empty() {
                        self.note(line, "HTML is kept as the text it is");
                        out.push(Inline::Html(html));
                    }
                }
                Event::FootnoteReference(label) => {
                    let target = format!("#{}", self.footnotes.referred(&label));
                    self.target(&target, line);
                    out.push(Inline::Link {
                        target,
                        title: String::new(),
                        content: vec![Inline::Text(format!("[{label}]"))],
                    });
                }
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
                    let target = match link_type {
                        LinkType::Email if !dest_url.contains(':') => format!("mailto:{dest_url}"),
                        _ => dest_url.to_string(),
                    };
                    self.target(&target, line);
                    let content = self.inlines();
                    self.end();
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
                    self.target(&dest_url, line);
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
        close(&mut out, open);
        out
    }
}

/// Makes a link of the content of an `<a>` with a name, where it is a link
/// too. `open` is where the content starts, and the target.
fn close(out: &mut Vec<Inline>, open: Option<(usize, Option<String>)>) {
    if let Some((start, Some(target))) = open {
        let content = out.split_off(start);
        out.push(Inline::Link {
            target,
            title: String::new(),
            content,
        });
    }
}

/// What the start of an `<a>` says.
struct Anchor {
    /// Its `name` and its `id`, which name the place it is at.
    names: Vec<String>,
    /// Its `href`, unless that is the place itself.
    target: Option<String>,
}

/// Reads the start of an `<a>`, which `html` is if it is one.
fn anchor(html: &str) -> Option<Anchor> {
    let tag = html.strip_prefix(['<'])?.strip_suffix('>')?;
    let mut rest = tag.strip_prefix(['a', 'A'])?;
    if !rest.starts_with(|ch: char| ch.is_whitespace() || ch == '/') && !rest.is_empty() {
        return None;
    }
    let (mut names, mut target) = (Vec::new(), None);
    loop {
        rest = rest.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '/');
        if rest.is_empty() {
            break;
        }
        let end = rest.find(|ch: char| ch.is_whitespace() || matches!(ch, '=' | '/'));
        let (key, after) = rest.split_at(end.unwrap_or(rest.len()).max(1));
        rest = after;
        let Some(value) = after.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''));
        let (value, after) = match quote {
            Some(quote) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            None => value.split_at(value.find(char::is_whitespace).unwrap_or(value.len())),
        };
        rest = after;
        let value = value.trim().to_string();
        match key.to_ascii_lowercase().as_str() {
            _ if value.is_empty() => {}
            "name" | "id" if !names.contains(&value) => names.push(value),
            "href" => target = Some(value),
            _ => {}
        }
    }
    let itself = |target: &String| names.iter().any(|name| target[1..] == *name);
    let target = target.filter(|target| !(target.starts_with('#') && itself(target)));
    Some(Anchor { names, target })
}

/// The names that a block of HTML gives, if it holds nothing but an `<a>`
/// or several with a name and no text.
fn only_names(html: &str) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut rest = html.trim();
    while !rest.is_empty() {
        let (tag, after) = rest.split_at(rest.find('>')? + 1);
        if !tag.eq_ignore_ascii_case("</a>") {
            let anchor = anchor(tag)?;
            if anchor.names.is_empty() || anchor.target.is_some() {
                return None;
            }
            names.extend(anchor.names);
        }
        rest = after.trim_start();
    }
    (!names.is_empty()).then_some(names)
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

/// The note on `<br>` with no text before it or after it.
const BREAKS: &str = "a line break with no text beside it is left out";

/// Whether a tag of HTML is `<br>`.
fn is_line_break(tag: &str) -> bool {
    let tag: String = tag.chars().filter(|ch| !ch.is_whitespace()).collect();
    matches!(tag.to_ascii_lowercase().as_str(), "<br>" | "<br/>")
}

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

/// The TeX of a display block, without the line ends inside its marks when
/// those marks stand on their own lines. As in a code block, one backslash
/// before a section marker is not part of it.
fn block_math_tex(tex: &str) -> String {
    let tex = tex.strip_prefix('\n').unwrap_or(tex);
    let tex = tex.strip_suffix('\n').unwrap_or(tex);
    tex.split('\n')
        .map(math_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A line of TeX with the backslash that protects a section marker removed.
fn math_line(line: &str) -> &str {
    let slashes = line.bytes().take_while(|&b| b == b'\\').count();
    if slashes > 0 && line[slashes..].starts_with("%PMD:") {
        &line[1..]
    } else {
        line
    }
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
            Inline::Math { tex, .. } => out.push_str(tex),
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use pmd_parser::{Block, BlockKind, Inline};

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

    #[test]
    fn tex_is_kept_as_inline_and_display_math() {
        let markdown = read("a $x^2$ b\n\n$$\ny^2\n$$\n");
        assert_eq!(markdown.blocks.len(), 2);
        let BlockKind::Paragraph(content) = &markdown.blocks[0].kind else {
            panic!("{:?}", markdown.blocks[0])
        };
        assert_eq!(
            content,
            &[
                Inline::Text("a ".to_string()),
                Inline::Math {
                    tex: "x^2".to_string(),
                    display: false,
                },
                Inline::Text(" b".to_string()),
            ]
        );
        assert!(matches!(
            &markdown.blocks[1].kind,
            BlockKind::Math { tex } if tex == "y^2"
        ));
    }

    /// What a line starts with: the marks of quotes and of list items, and
    /// spaces.
    const HOLDS: [&str; 12] = [
        "", "", "", "", "> ", ">", "- ", "1. ", "  ", "   ", "    ", "> > ",
    ];

    /// What follows the start of a line: lines that open a code block, or
    /// close one, or do neither.
    const FENCES: [&str; 18] = [
        "```\t",
        "``` \t ",
        "~~~\t\t",
        "code\t\t",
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

    /// The text of each code block, but for the blank lines that end it: the
    /// file of the test has one after the body.
    fn codes(blocks: &[Block]) -> Vec<&str> {
        let mut out = Vec::new();
        for block in blocks {
            match &block.kind {
                BlockKind::Code { text, .. } => out.push(text.trim_end_matches('\n')),
                BlockKind::Quote(children) => out.extend(codes(children)),
                BlockKind::List { items, .. } => {
                    out.extend(items.iter().flat_map(|item| codes(item)));
                }
                _ => {}
            }
        }
        out
    }

    /// The note on a code block with no closing line is on the blocks that a
    /// reader of PMD finds open in the same text, and on no other: the lines
    /// of the notes on made-up Markdown are the lines of its errors. The two
    /// find the same text in every code block.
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
            assert_eq!(
                codes(&read(&body).blocks),
                codes(&document.body),
                "{body:?}"
            );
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
