//! Reads Markdown as the blocks of a body.

use std::ops::Range;

use pmd_parser::{Align, Attrs, Block, BlockKind, Cell, Inline, TableRow};
use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag,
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

/// Reads CommonMark with pipe tables, a metadata block and the quotes that
/// GitHub shows as notes. An attribute block that ends a heading is read as
/// PMD reads it.
///
/// A footnote is a `footnote` directive where the Markdown has its text,
/// and a link to it where the Markdown refers to it.
///
/// What PMD has no syntax for is read as PMD reads it, as plain text:
/// strikethrough, task lists and math. So is raw HTML, apart from a
/// comment, which is left out, and `<br>`, which is a hard break.
pub(crate) fn read(source: &str) -> Markdown {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_GFM;
    let mut starts = vec![0];
    starts.extend(source.match_indices('\n').map(|(at, _)| at + 1));
    let mut reader = Reader {
        source,
        events: Parser::new_ext(source, options)
            .into_offset_iter()
            .collect(),
        at: 0,
        starts,
        front: None,
        notes: Vec::new(),
    };
    let blocks = reader.blocks();
    Markdown {
        front: reader.front,
        blocks,
        notes: reader.notes,
    }
}

struct Reader<'a> {
    source: &'a str,
    events: Vec<(Event<'a>, Range<usize>)>,
    /// The index of the next event.
    at: usize,
    /// Where each line of the source starts.
    starts: Vec<usize>,
    front: Option<(usize, String)>,
    notes: Vec<Note>,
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
                    CodeBlockKind::Fenced(info) => info.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                let text = self.raw();
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                BlockKind::Code { info, text }
            }
            Tag::HtmlBlock => {
                let html = without_comments(&self.raw());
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
                let mut items = Vec::new();
                while matches!(self.peek(), Some(Event::Start(Tag::Item))) {
                    self.at += 1;
                    items.push(self.blocks());
                    self.end();
                }
                self.end();
                BlockKind::List { start, items }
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
                    self.at += 1;
                    let mut cells = Vec::new();
                    while matches!(self.peek(), Some(Event::Start(Tag::TableCell))) {
                        self.at += 1;
                        cells.push(Cell {
                            content: self.inlines(),
                            plain: false,
                            join: None,
                        });
                        self.end();
                    }
                    self.end();
                    let row = TableRow {
                        line,
                        attrs: Attrs::default(),
                        cells,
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
            Tag::MetadataBlock(_) => {
                let text = self.raw();
                self.front.get_or_insert((line, text));
                return None;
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
                Event::Html(html) | Event::InlineHtml(html) => {
                    let tag: String = html.chars().filter(|ch| !ch.is_whitespace()).collect();
                    let html = without_comments(&html);
                    if matches!(tag.to_ascii_lowercase().as_str(), "<br>" | "<br/>") {
                        out.push(Inline::HardBreak);
                    } else if !html.is_empty() {
                        self.note(line, "HTML is kept as the text it is");
                        out.push(Inline::Text(html));
                    }
                }
                Event::FootnoteReference(label) => out.push(Inline::Link {
                    target: format!("#{}", footnote_id(&label)),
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
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }) => {
                    let content = self.inlines();
                    self.end();
                    let target = match link_type {
                        LinkType::Email if !dest_url.contains(':') => format!("mailto:{dest_url}"),
                        _ => dest_url.to_string(),
                    };
                    out.push(Inline::Link { target, content });
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    let content = self.inlines();
                    self.end();
                    out.push(Inline::Image {
                        target: dest_url.to_string(),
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
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => out.push_str(&plain(content)),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
        }
    }
    out
}
