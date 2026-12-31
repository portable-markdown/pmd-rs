//! Puts a PMD file together from a Markdown file.

use std::collections::{HashMap, VecDeque};
use std::fmt;

use pmd_parser::{Block, BlockKind, Inline, asset_id, hidden_message};

use crate::address::addresses;
use crate::places::{self, decoded};
use crate::read::{self, Note};
use crate::{front, hidden, look, missing, tidy, write};

/// The file that a path is written in, and so what it is relative to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Markdown,
    Style,
}

/// Reads the file at a path. On failure it says why.
pub type Load<'a> = dyn Fn(Origin, &str) -> Result<Vec<u8>, String> + 'a;

/// What a Markdown file is compiled with.
pub struct Sources<'a> {
    /// A style sheet for the style section, in place of the built-in one.
    /// A file that it names with `url(<path>)` is embedded.
    pub style: Option<&'a str>,
    /// Reads the file at a path, as the Markdown file or the style sheet
    /// writes it. On failure it says why.
    pub load: &'a Load<'a>,
}

/// A PMD file, and what the author may want to know about how it was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compiled {
    pub text: String,
    pub notes: Vec<Note>,
    /// Where each block and table row of the body starts: its line in the
    /// PMD file and its line in the Markdown file, in the order of the first.
    lines: Vec<(usize, usize)>,
    /// The line of the PMD file after the last line of the body.
    body_end: usize,
    /// The Markdown file, with `\n` at the end of each line.
    markdown: String,
}

impl Compiled {
    /// The line of the Markdown file that a line of the body of the PMD file
    /// comes from: that of the block or table row the line is in. A program
    /// that finds something wrong with the PMD file can so say where to mend
    /// the Markdown.
    pub fn markdown_line(&self, line: usize) -> Option<usize> {
        let before = self.lines.partition_point(|(written, _)| *written <= line);
        let (_, markdown) = self.lines.get(before.checked_sub(1)?)?;
        (line < self.body_end).then_some(*markdown)
    }

    /// The line of the Markdown file that the character `ch` on a line of the
    /// body of the PMD file comes from: the first that has it, in the block
    /// or table row that the line is in. A character that is written there in
    /// another way, such as `&#1;`, is on the line that this starts on.
    pub fn markdown_line_of(&self, line: usize, ch: char) -> Option<usize> {
        let start = self.markdown_line(line)?;
        let starts = self.lines.iter().map(|(_, markdown)| *markdown);
        let end = starts.filter(|line| *line > start).min();
        let lines = (1..).zip(self.markdown.split('\n'));
        let mut lines = lines
            .skip_while(|(line, _)| *line < start)
            .take_while(|(line, _)| end.is_none_or(|end| *line < end));
        let found = lines.find(|(_, text)| text.contains(ch));
        Some(found.map_or(start, |(line, _)| line))
    }
}

/// Why a Markdown file was not compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The line of the Markdown file, if the failure has one.
    pub line: Option<usize>,
    pub text: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "{line}: {}", self.text),
            None => write!(f, "{}", self.text),
        }
    }
}

impl std::error::Error for Error {}

/// What a file that is embedded has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Image,
    Font,
}

/// An embedded file, as its section holds it.
pub(crate) struct Asset {
    pub id: String,
    pub media_type: &'static str,
    /// Text for the `utf8` encoding, and bytes for `base64`.
    pub data: Result<String, Vec<u8>>,
}

/// The embedded files of the file being made, by the path they came from.
#[derive(Default)]
pub(crate) struct Assets {
    pub list: Vec<Asset>,
    paths: HashMap<(bool, String), String>,
}

impl Assets {
    /// An id that no asset has yet, made from a file name.
    pub fn id(&self, name: &str) -> String {
        let stem = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let stem = stem.rsplit_once('.').map_or(stem, |(stem, _)| stem);
        let allowed = |ch: char| match ch.to_ascii_lowercase() {
            ch @ ('a'..='z' | '0'..='9' | '.' | '_' | '-') => ch,
            _ => '-',
        };
        let mut id: String = stem.chars().map(allowed).collect();
        id = id.trim_matches(['-', '.', '_']).to_string();
        if id.is_empty() {
            id.push_str("file");
        }
        let taken = |id: &str| self.list.iter().any(|asset| asset.id == id);
        let mut unique = id.clone();
        let mut count = 1;
        while taken(&unique) {
            count += 1;
            unique = format!("{id}-{count}");
        }
        unique
    }

    /// The id of the asset that holds the file at `path`, which is read and
    /// added if this is the first time it is named, and the hidden text that
    /// was then left out of it.
    pub fn embed(
        &mut self,
        sources: &Sources<'_>,
        origin: Origin,
        path: &str,
        kind: Kind,
    ) -> Result<(String, String), String> {
        let key = (origin == Origin::Style, path.to_string());
        let mut hidden = String::new();
        if let Some(id) = self.paths.get(&key) {
            return Ok((id.clone(), hidden));
        }
        let bytes = (sources.load)(origin, path).map_err(|why| format!("`{path}`: {why}"))?;
        let (family, wanted) = match kind {
            Kind::Image => ("image/", "a PNG, JPEG or SVG image"),
            Kind::Font => ("font/", "a TrueType or OpenType font"),
        };
        let media_type = media_type(&bytes)
            .filter(|media_type| media_type.starts_with(family))
            .ok_or_else(|| format!("`{path}` is not {wanted}"))?;
        let data = if media_type == "image/svg+xml" {
            let text = std::str::from_utf8(&bytes).map_err(|_| format!("`{path}` is not UTF-8"))?;
            let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
            hidden = hidden::take(&mut text);
            // A line that starts as a section marker does cannot stand in
            // the file as text.
            if text.lines().any(|line| line.starts_with("%PMD:")) {
                Err(text.into_bytes())
            } else {
                Ok(text.trim_end_matches('\n').to_string())
            }
        } else {
            Err(bytes)
        };
        let id = self.id(path);
        self.list.push(Asset {
            id: id.clone(),
            media_type,
            data,
        });
        self.paths.insert(key, id.clone());
        Ok((id, hidden))
    }
}

/// What a file is, by how it starts.
fn media_type(bytes: &[u8]) -> Option<&'static str> {
    let text = || std::str::from_utf8(bytes).is_ok_and(|text| text.contains("<svg"));
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [0, 1, 0, 0, ..] | [b't', b'r', b'u', b'e', ..] => Some("font/ttf"),
        [b'O', b'T', b'T', b'O', ..] => Some("font/otf"),
        _ if text() => Some("image/svg+xml"),
        _ => None,
    }
}

/// Compiles a Markdown file to a PMD file.
///
/// The body says what the Markdown says, in the stricter syntax of PMD. The
/// meta section comes from the front matter, and the title, if the front
/// matter gives none, from the first heading of level 1. The images that
/// the Markdown names by a path are embedded. The style section is the
/// built-in one, with the faces of its fonts that the document needs and
/// small fonts for the characters they lack, or the one that `sources` gives.
/// With the built-in style, a character that no font has is in a box with its
/// number.
///
/// The file is valid PMD, or there is an error and no file. What the
/// compiler leaves out or changes is in the notes.
pub fn compile(markdown: &str, sources: &Sources<'_>) -> Result<Compiled, Error> {
    let markdown = markdown.replace("\r\n", "\n").replace('\r', "\n");
    let read::Markdown {
        front,
        mut blocks,
        lines,
        mut notes,
    } = read::read(&markdown);
    // First, so that a target, a path and the name of a heading are what a
    // person sees of them.
    notes.extend(hidden::leave_out(&mut blocks, &markdown));

    let mut assets = Assets::default();
    let mut targets = Targets {
        sources,
        assets: &mut assets,
        places: places::settle(&mut blocks, &mut notes),
        lines,
        notes: &mut notes,
    };
    let mut blocks = tidy(targets.blocks(blocks)?);
    // Two texts that were apart can make hidden text once they touch, as that
    // of an image that is now a link and the text before it.
    let joined = hidden::leave_out(&mut blocks, &markdown);
    if !joined.is_empty() {
        notes.extend(joined);
        blocks = tidy(blocks);
    }

    let mut meta = match &front {
        Some((line, text)) => front::meta(text, *line, &mut notes),
        None => Vec::new(),
    };
    if !meta.iter().any(|(key, _)| key == "title")
        && let Some(title) = title(&blocks)
    {
        meta.insert(0, ("title".to_string(), title));
    }

    // An address that the text holds as it is becomes a link, unless the
    // body could not be written with it.
    let mut linked = blocks.clone();
    let mut found = Found {
        lines: markdown.split('\n').collect(),
        at: (0, 0),
        lost: 0,
        notes: Vec::new(),
    };
    link_addresses(&mut linked, &mut found);
    let found = found.notes;
    let with_links = match found.is_empty() {
        true => None,
        false => write::body(&linked).ok(),
    };
    let body = match with_links {
        Some(body) => {
            blocks = linked;
            notes.extend(found);
            body
        }
        None => write::body(&blocks).map_err(|refused| Error {
            line: Some(refused.line),
            text: refused.reason,
        })?,
    };
    let style = match sources.style {
        Some(style) => look::given(style, sources, &mut assets),
        None => {
            let (style, missing) = look::built_in(&blocks, &mut assets);
            notes.extend(missing::notes(&missing, &blocks, &markdown));
            Ok(style)
        }
    };
    let style = style.map_err(|text| Error { line: None, text })?;

    let mut text = String::from("%PMD-0.1\n%PMD:meta\n");
    for (key, value) in &meta {
        text.push_str(&format!("{key}: {value}\n"));
    }
    text.push_str("%PMD:body\n");
    for section in [&body, "%PMD:style", &style] {
        if !section.is_empty() {
            text.push_str(section);
            text.push('\n');
        }
    }
    for asset in &assets.list {
        let (encoding, data) = match &asset.data {
            Ok(text) => ("utf8", text.clone()),
            Err(bytes) => ("base64", base64(bytes)),
        };
        text.push_str(&format!(
            "%PMD:asset {} {} {encoding}\n",
            asset.id, asset.media_type
        ));
        if !data.is_empty() {
            text.push_str(&data);
            text.push('\n');
        }
    }
    text.push_str("%PMD:end\n");

    // What is written is checked as any other file is.
    let mut lines = Vec::new();
    let problem = match pmd_parser::parse(&text) {
        Ok(doc) => {
            pair_lines(&doc.body, &blocks, &mut lines);
            pmd_parser::check(&doc).into_iter().next()
        }
        Err(problem) => Some(problem),
    };
    lines.sort_unstable();
    let compiled = Compiled {
        body_end: meta.len() + 4 + body.split('\n').count(),
        text,
        notes: Vec::new(),
        lines,
        markdown,
    };
    if let Some(problem) = problem {
        let text = match compiled.markdown_line(problem.line) {
            Some(_) => format!("{} [{}]", problem.message, problem.code),
            None => format!("the file would not be valid PMD: at its line {problem}"),
        };
        return Err(Error {
            line: compiled.markdown_line(problem.line),
            text,
        });
    }
    notes.sort_by_key(|note| note.line);
    notes.dedup();
    Ok(Compiled { notes, ..compiled })
}

/// Pairs the line of each block that was read back with the line of the
/// block it was written from. The two trees have one shape.
fn pair_lines(written: &[Block], markdown: &[Block], lines: &mut Vec<(usize, usize)>) {
    for (written, markdown) in written.iter().zip(markdown) {
        lines.push((written.line, markdown.line));
        match (&written.kind, &markdown.kind) {
            (BlockKind::Quote(written), BlockKind::Quote(markdown))
            | (
                BlockKind::Directive {
                    children: written, ..
                },
                BlockKind::Directive {
                    children: markdown, ..
                },
            ) => pair_lines(written, markdown, lines),
            (
                BlockKind::List { items: written, .. },
                BlockKind::List {
                    items: markdown, ..
                },
            ) => {
                for (written, markdown) in written.iter().zip(markdown) {
                    pair_lines(written, markdown, lines);
                }
            }
            (
                BlockKind::Table {
                    head: written_head,
                    rows: written_rows,
                    ..
                },
                BlockKind::Table { head, rows, .. },
            ) => {
                let written = written_head.iter().chain(written_rows);
                let pairs = written.zip(head.iter().chain(rows));
                lines.extend(pairs.map(|(written, markdown)| (written.line, markdown.line)));
            }
            _ => {}
        }
    }
}

/// The text of the first heading of level 1, if it can be a title.
fn title(blocks: &[Block]) -> Option<String> {
    let mut first = blocks.iter().find_map(|block| match &block.kind {
        BlockKind::Heading {
            level: 1, content, ..
        } => Some(read::plain(content)),
        _ => None,
    })?;
    // An image parts the text before it from the text after it, and here its
    // own text joins the two.
    hidden::take(&mut first);
    let title = first.split_whitespace().collect::<Vec<_>>().join(" ");
    (!title.is_empty()).then_some(title)
}

/// Bytes in base64, on lines of 76 characters.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() / 3 * 4 + bytes.len() / 57 + 4);
    for (index, chunk) in bytes.chunks(3).enumerate() {
        if index > 0 && index % 19 == 0 {
            out.push('\n');
        }
        let word = chunk
            .iter()
            .fold(0u32, |word, &byte| word << 8 | u32::from(byte))
            << (24 - 8 * chunk.len());
        for place in 0..4 {
            if place <= chunk.len() {
                out.push(ALPHABET[(word >> (18 - 6 * place) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Makes the targets of links and images ones that a PMD file can have.
struct Targets<'a, 'b> {
    sources: &'a Sources<'b>,
    assets: &'a mut Assets,
    /// The id for each target that points to a place of the document.
    places: HashMap<String, String>,
    /// The lines of the links and images with each target, in their order.
    lines: HashMap<String, VecDeque<usize>>,
    notes: &'a mut Vec<Note>,
}

/// Where the inlines that are being read are.
#[derive(Clone, Copy)]
struct At<'a> {
    /// The line of the block or of the table row.
    line: usize,
    /// Whether they are in a table cell, which is on one line.
    cell: bool,
    /// Whether they are in a heading, which is on one line too.
    heading: bool,
    /// The target of the link that they are in.
    link: Option<&'a str>,
}

impl At<'_> {
    fn text(line: usize) -> Self {
        Self {
            line,
            cell: false,
            heading: false,
            link: None,
        }
    }
}

impl Targets<'_, '_> {
    fn note(&mut self, line: usize, text: String) {
        self.notes.push(Note { line, text });
    }

    /// The line of the next link or image with this target.
    fn line(&mut self, target: &str) -> Option<usize> {
        self.lines.get_mut(target)?.pop_front()
    }

    fn blocks(&mut self, blocks: Vec<Block>) -> Result<Vec<Block>, Error> {
        let mut out = Vec::with_capacity(blocks.len());
        for Block { line, kind } in blocks {
            let kind = match kind {
                BlockKind::Heading {
                    level,
                    attrs,
                    content,
                } => {
                    let at = At {
                        heading: true,
                        ..At::text(line)
                    };
                    BlockKind::Heading {
                        level,
                        attrs,
                        content: self.inlines(content, at)?,
                    }
                }
                BlockKind::Paragraph(content) => {
                    BlockKind::Paragraph(self.inlines(content, At::text(line))?)
                }
                BlockKind::Quote(children) => BlockKind::Quote(self.blocks(children)?),
                BlockKind::List {
                    start,
                    items,
                    ticked,
                } => BlockKind::List {
                    start,
                    items: items
                        .into_iter()
                        .map(|item| self.blocks(item))
                        .collect::<Result<_, _>>()?,
                    ticked,
                },
                BlockKind::Table {
                    align,
                    mut head,
                    mut rows,
                    bare,
                } => {
                    for row in head.iter_mut().chain(&mut rows) {
                        let at = At {
                            cell: true,
                            ..At::text(row.line)
                        };
                        for cell in &mut row.cells {
                            let content = std::mem::take(&mut cell.content);
                            cell.content = self.inlines(content, at)?;
                        }
                    }
                    BlockKind::Table {
                        align,
                        head,
                        rows,
                        bare,
                    }
                }
                BlockKind::Directive {
                    name,
                    attrs,
                    children,
                } => BlockKind::Directive {
                    name,
                    attrs,
                    children: self.blocks(children)?,
                },
                kind @ (BlockKind::Code { .. } | BlockKind::Rule | BlockKind::Html(_)) => kind,
            };
            out.push(Block { line, kind });
        }
        Ok(out)
    }

    fn inlines(&mut self, inlines: Vec<Inline>, at: At<'_>) -> Result<Vec<Inline>, Error> {
        let mut out = Vec::with_capacity(inlines.len());
        for inline in inlines {
            match inline {
                Inline::Emph(content) => out.push(Inline::Emph(self.inlines(content, at)?)),
                Inline::Strong(content) => {
                    out.push(Inline::Strong(self.inlines(content, at)?));
                }
                Inline::Strike(content) => {
                    out.push(Inline::Strike(self.inlines(content, at)?));
                }
                Inline::Directive {
                    name,
                    attrs,
                    content,
                } => out.push(Inline::Directive {
                    name,
                    attrs,
                    content: self.inlines(content, at)?,
                }),
                // In a cell a pipe in a code span is written `\|`, so the
                // span cannot hold a backslash and then a pipe.
                Inline::Code(text) if at.cell && text.replace("\\\\", "").contains("\\|") => {
                    let note = "a code span with `\\|` in a table cell is written as text";
                    self.note(at.line, note.to_string());
                    out.push(Inline::Text(text));
                }
                Inline::Link {
                    target,
                    title,
                    content,
                } => {
                    let line = self.line(&target).unwrap_or(at.line);
                    let place = self.places.get(&target).map(|id| format!("#{id}"));
                    if let Some(target) = place.or(has_scheme(&target).then(|| target.clone())) {
                        let link = Some(target.as_str());
                        let content = self.inlines(content, At { link, ..at })?;
                        out.push(Inline::Link {
                            target,
                            title,
                            content,
                        });
                        continue;
                    }
                    let why = if target.starts_with('#') {
                        "no heading and no `<a>` has that name"
                    } else {
                        "a PMD file has nothing to resolve a relative link against"
                    };
                    self.note(
                        line,
                        format!("the link to `{target}` is left as its text: {why}"),
                    );
                    out.extend(self.inlines(content, at)?);
                }
                Inline::Image {
                    target,
                    title,
                    alt,
                    html,
                } => {
                    let line = self.line(&target).unwrap_or(at.line);
                    if asset_id(&target).is_some() {
                        out.push(Inline::Image {
                            target,
                            title,
                            alt,
                            html,
                        });
                    } else if has_scheme(&target) {
                        let named = !alt.trim().is_empty();
                        // A link holds no link, so the address of an image in
                        // one, as of a badge, is in the file only as text.
                        let left = match at.link {
                            None => "it is left as a link".to_string(),
                            Some(link) => {
                                let part = if named { "text" } else { "address" };
                                format!("only its {part} is left, in the link to `{link}`")
                            }
                        };
                        let note =
                            format!("the image at `{target}` is not in a file to embed: {left}");
                        self.note(line, note);
                        let shown = if named { alt } else { target.clone() };
                        out.push(Inline::Link {
                            target,
                            title,
                            content: vec![Inline::Text(shown)],
                        });
                    } else {
                        let path = decoded(&target);
                        let embedded =
                            self.assets
                                .embed(self.sources, Origin::Markdown, &path, Kind::Image);
                        let (id, hidden) = embedded.map_err(|text| Error {
                            line: Some(line),
                            text: format!("image {text}"),
                        })?;
                        if !hidden.is_empty() {
                            let hidden = hidden_message(&hidden, true);
                            self.note(line, format!("image `{path}`: {hidden}"));
                        }
                        out.push(Inline::Image {
                            target: format!("asset:{id}"),
                            title,
                            alt,
                            html,
                        });
                    }
                }
                Inline::HardBreak if at.cell || at.heading => {
                    let holder = if at.cell { "table cell" } else { "heading" };
                    self.note(at.line, format!("a line break in a {holder} is a space"));
                    out.push(Inline::HardBreak);
                }
                other => out.push(other),
            }
        }
        Ok(out)
    }
}

/// The addresses that are made links, each with a note.
struct Found<'a> {
    /// The lines of the Markdown file.
    lines: Vec<&'a str>,
    /// The line and the byte in it up to which addresses were found.
    at: (usize, usize),
    /// The last block with an address that its lines do not hold as it is,
    /// as one with a backslash in it: the line that it starts on.
    lost: usize,
    notes: Vec<Note>,
}

impl Found<'_> {
    /// Adds the note on an address of the block or table row that starts on
    /// `line`. It names the line that holds the address, which is looked for
    /// down to a blank line, or else `line`.
    fn note(&mut self, line: usize, address: &str) {
        if self.at.0 < line {
            self.at = (line, 0);
        }
        let mut held = None;
        if self.lost != line {
            let blank = |text: &str| text.trim_matches([' ', '\t', '>']).is_empty();
            let lines = self
                .lines
                .iter()
                .enumerate()
                .skip(self.at.0.saturating_sub(1));
            for (index, text) in lines.take_while(|(_, text)| !blank(text)) {
                let from = if index + 1 == self.at.0 { self.at.1 } else { 0 };
                if let Some(start) = text[from..].find(address) {
                    self.at = (index + 1, from + start + address.len());
                    held = Some(index + 1);
                    break;
                }
            }
        }
        if held.is_none() {
            self.lost = line;
        }
        self.notes.push(Note {
            line: held.unwrap_or(line),
            text: format!("the address `{address}` is written as a link"),
        });
    }
}

/// Makes a link of each address that the text holds as it is, as GitHub
/// Flavored Markdown does, with a note for each.
fn link_addresses(blocks: &mut [Block], found: &mut Found<'_>) {
    for block in blocks {
        let line = block.line;
        match &mut block.kind {
            BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                link_in(content, line, found);
            }
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                link_addresses(children, found);
            }
            BlockKind::List { items, .. } => {
                for item in items {
                    link_addresses(item, found);
                }
            }
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter_mut().chain(rows) {
                    for cell in &mut row.cells {
                        link_in(&mut cell.content, row.line, found);
                    }
                }
            }
            BlockKind::Code { .. } | BlockKind::Rule | BlockKind::Html(_) => {}
        }
    }
}

/// The same of a run of inlines. The text of a link, of an image and of a
/// directive is left as it is.
fn link_in(content: &mut Vec<Inline>, line: usize, found: &mut Found<'_>) {
    let mut out = Vec::with_capacity(content.len());
    // Whether an address can start straight after the inline before: at
    // the start of a line, and after the mark that closes emphasis.
    let mut starts = true;
    for mut inline in std::mem::take(content) {
        let after = matches!(
            inline,
            Inline::SoftBreak
                | Inline::HardBreak
                | Inline::Emph(_)
                | Inline::Strong(_)
                | Inline::Strike(_)
        );
        match &mut inline {
            Inline::Text(text) => {
                let mut at = 0;
                for (range, target) in addresses(text, starts) {
                    if range.start > at {
                        out.push(Inline::Text(text[at..range.start].to_string()));
                    }
                    let address = text[range.clone()].to_string();
                    found.note(line, &address);
                    out.push(Inline::Link {
                        target,
                        title: String::new(),
                        content: vec![Inline::Text(address)],
                    });
                    at = range.end;
                }
                if at < text.len() {
                    out.push(Inline::Text(text[at..].to_string()));
                }
            }
            Inline::Emph(inner) | Inline::Strong(inner) | Inline::Strike(inner) => {
                link_in(inner, line, found);
                out.push(inline);
            }
            _ => out.push(inline),
        }
        starts = after;
    }
    *content = out;
}

/// Whether a target starts with a URL scheme, as the checker reads it.
fn has_scheme(target: &str) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-');
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|ch: char| ch.is_ascii_alphabetic()) && scheme.bytes().all(part)
    })
}
