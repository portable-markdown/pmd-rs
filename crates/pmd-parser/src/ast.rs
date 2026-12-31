use crate::base64;
use crate::error::Error;

/// A parsed PMD file. Metadata and raw sections borrow from the source text.
#[derive(Debug, Clone, PartialEq)]
pub struct Document<'a> {
    pub version: (u32, u32),
    /// Metadata entries in file order. Keys may repeat.
    pub meta: Vec<(&'a str, &'a str)>,
    pub body: Vec<Block>,
    /// The definitions of the body, in the order they are written.
    pub definitions: Vec<Definition>,
    /// Kept as written. `LAYOUT.md` says how it is read.
    pub style: Option<Raw<'a>>,
    pub assets: Vec<Asset<'a>>,
    /// Kept as written. [`crate::Recorded::read`] reads it.
    pub layout: Option<Raw<'a>>,
    /// The values of the form fields, if the file has a form section.
    pub form: Option<Form<'a>>,
    /// What readers wrote about the document, if the file has a comments section.
    pub comments: Option<Comments>,
    /// Reserved in 0.1: kept as written, not verified.
    pub signature: Option<Signature<'a>>,
    /// The text of the file as it is written, but for the base64 data of its
    /// assets: each part with the line that it starts on.
    pub(crate) written: Vec<(usize, &'a str)>,
}

impl<'a> Document<'a> {
    /// The first metadata value for `key`.
    pub fn meta_value(&self, key: &str) -> Option<&'a str> {
        self.meta.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
    }

    pub fn asset(&self, id: &str) -> Option<&Asset<'a>> {
        self.assets.iter().find(|a| a.id == id)
    }

    /// The value the form section gives the field `name`.
    pub fn form_value(&self, name: &str) -> Option<&'a str> {
        let entries = &self.form.as_ref()?.entries;
        entries.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
    }
}

impl Document<'_> {
    /// The line in the file of line `n` of the body, counting from 1. The
    /// meta marker is line 2, and every line after it is one entry.
    pub fn body_line(&self, n: usize) -> usize {
        self.meta.len() + 3 + n
    }

    /// The headings of the body, in order, wherever they are: also in a
    /// quote, a list or a directive.
    pub fn heading_list(&self) -> Vec<Heading<'_>> {
        let mut found = Vec::new();
        headings(&self.body, &mut found);
        found
    }

    /// The form fields of the body, in order, wherever they are. A choice
    /// is listed once for each value of its name.
    pub fn field_list(&self) -> Vec<Field<'_>> {
        let mut found = Vec::new();
        block_fields(&self.body, &mut found);
        found
    }

    /// The comments of the comments section, in order. A block of the
    /// section that is not a `comment` directive is left out.
    pub fn comment_list(&self) -> Vec<Comment<'_>> {
        let blocks = self.comments.iter().flat_map(|section| &section.blocks);
        blocks
            .filter_map(|block| match &block.kind {
                BlockKind::Directive {
                    name,
                    attrs,
                    children,
                } if name == "comment" => {
                    let pair = |key: &str| {
                        let found = attrs.pairs.iter().find(|(k, _)| k == key);
                        found.map(|(_, value)| value.as_str())
                    };
                    Some(Comment {
                        line: block.line,
                        id: attrs.id.as_deref(),
                        by: pair("by"),
                        date: pair("date"),
                        at: pair("at"),
                        quote: pair("quote"),
                        re: pair("re"),
                        content: children,
                    })
                }
                _ => None,
            })
            .collect()
    }
}

/// One heading of the body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Heading<'d> {
    /// Line of the heading in the file.
    pub line: usize,
    /// From 1 to 6.
    pub level: u8,
    pub content: &'d [Inline],
}

/// Adds the headings of the blocks, and of the blocks inside them, in order.
fn headings<'d>(blocks: &'d [Block], found: &mut Vec<Heading<'d>>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { level, content, .. } => found.push(Heading {
                line: block.line,
                level: *level,
                content,
            }),
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                headings(children, found);
            }
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| headings(item, found));
            }
            _ => {}
        }
    }
}

/// One form field of the body, as its directive gives it. Nothing here is
/// checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field<'d> {
    /// The name of its directive: `field`, `check` or `choice`.
    pub kind: &'d str,
    pub name: &'d str,
    /// For a choice, the value it stands for.
    pub option: Option<&'d str>,
}

/// Adds the form fields of the blocks, and of the blocks inside them, in order.
fn block_fields<'d>(blocks: &'d [Block], found: &mut Vec<Field<'d>>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                inline_fields(content, found);
            }
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                block_fields(children, found);
            }
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| block_fields(item, found));
            }
            BlockKind::Table { head, rows, .. } => {
                let cells = head.iter().chain(rows).flat_map(|row| &row.cells);
                cells.for_each(|cell| inline_fields(&cell.content, found));
            }
            BlockKind::Code { .. } | BlockKind::Rule | BlockKind::Html(_) => {}
        }
    }
}

fn inline_fields<'d>(inlines: &'d [Inline], found: &mut Vec<Field<'d>>) {
    for inline in inlines {
        match inline {
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. } => {
                inline_fields(content, found);
            }
            Inline::Directive {
                name,
                attrs,
                content,
            } => {
                let pair = |key: &str| {
                    let found = attrs.pairs.iter().find(|(k, _)| k == key);
                    found.map(|(_, value)| value.as_str())
                };
                match (name.as_str(), pair("name")) {
                    ("field" | "check" | "choice", Some(field)) => found.push(Field {
                        kind: name,
                        name: field,
                        option: pair("value").filter(|_| name == "choice"),
                    }),
                    _ => inline_fields(content, found),
                }
            }
            _ => {}
        }
    }
}

/// The comments section, parsed as the body is.
#[derive(Debug, Clone, PartialEq)]
pub struct Comments {
    /// Line of the section's marker.
    pub line: usize,
    pub blocks: Vec<Block>,
    /// The definitions of the section, which are apart from the body's.
    pub definitions: Vec<Definition>,
}

/// A definition: a name for a target, which a link or an image by reference
/// names. It is no block, and nothing of it is shown. A document is not
/// valid with one that nothing names, or with a second one of a name.
#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    /// 1-based line in the file where it starts.
    pub line: usize,
    /// Its name as it is written between its brackets.
    pub name: String,
    pub target: String,
    pub title: String,
    /// The line of the first definition of the name, if this is a later
    /// one. Only the first is what a link or an image names.
    pub first: Option<usize>,
    /// Whether a link or an image names it.
    pub used: bool,
}

/// One comment, as its attributes give it. Nothing here is checked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Comment<'d> {
    /// Line of the comment's directive.
    pub line: usize,
    pub id: Option<&'d str>,
    /// Who wrote it.
    pub by: Option<&'d str>,
    pub date: Option<&'d str>,
    /// The line of the body where the block it is about starts.
    pub at: Option<&'d str>,
    /// The passage of that block it is about.
    pub quote: Option<&'d str>,
    /// The id of the comment it replies to.
    pub re: Option<&'d str>,
    pub content: &'d [Block],
}

impl Comment<'_> {
    /// `at` as a number: a line of the body, counting from 1.
    pub fn at_line(&self) -> Option<usize> {
        let at = self.at?;
        let digits = !at.is_empty() && at.len() <= 9 && at.bytes().all(|b| b.is_ascii_digit());
        at.parse().ok().filter(|line| digits && *line >= 1)
    }
}

/// The form section: one value for each field that is filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form<'a> {
    /// Line of the section's marker. Entry `i` is on line `line + 1 + i`.
    pub line: usize,
    pub entries: Vec<(&'a str, &'a str)>,
}

/// An embedded file. `data` is the section text as written, not decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Asset<'a> {
    /// Line of the asset's section marker.
    pub line: usize,
    pub id: &'a str,
    pub media_type: &'a str,
    pub encoding: Encoding,
    pub data: &'a str,
}

/// The id of the asset that a target such as `asset:logo` names. The case of
/// the letters does not count in a scheme, and does in the id (section 2.2 of
/// `SPEC.md`).
///
/// ```
/// assert_eq!(pmd_parser::asset_id("ASSET:logo"), Some("logo"));
/// assert_eq!(pmd_parser::asset_id("https://example.org"), None);
/// ```
pub fn asset_id(target: &str) -> Option<&str> {
    let (scheme, id) = target.split_at_checked("asset:".len())?;
    scheme.eq_ignore_ascii_case("asset:").then_some(id)
}

impl Asset<'_> {
    /// The media type in small letters, which is the one to compare with: the
    /// case of its letters does not count (section 2.2 of `SPEC.md`).
    pub fn kind(&self) -> String {
        self.media_type.to_ascii_lowercase()
    }

    /// The asset's bytes, decoding base64 if needed.
    pub fn bytes(&self) -> Result<Vec<u8>, Error> {
        match self.encoding {
            Encoding::Utf8 => Ok(self.data.as_bytes().to_vec()),
            Encoding::Base64 => base64::decode(self.data).map_err(|at| {
                let before = &self.data.as_bytes()[..at];
                let line = self.line + 1 + before.iter().filter(|&&b| b == b'\n').count();
                Error::new(line, "bad-base64", "asset data is not valid padded base64")
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Base64,
}

/// A section kept as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raw<'a> {
    /// Line of the section's marker. The text starts on the next line.
    pub line: usize,
    pub text: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Signature<'a> {
    /// Line of the section's marker.
    pub line: usize,
    /// Text after `%PMD:signature` on the marker line.
    pub args: &'a str,
    pub data: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// 1-based line in the file where the block starts.
    pub line: usize,
    pub kind: BlockKind,
}

/// Whether item `index` of a list has a box, and whether the box is ticked:
/// `ticked` is the list's entries, which may be fewer than its items.
pub fn ticked(ticked: &[Option<bool>], index: usize) -> Option<bool> {
    ticked.get(index).copied().flatten()
}

#[derive(Debug, Clone, PartialEq)]
pub enum BlockKind {
    Heading {
        level: u8,
        attrs: Attrs,
        content: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    Code {
        info: String,
        text: String,
        /// Whether it starts with a line of backticks or tildes and no line
        /// closes it, so that it ends with what holds it. A document that
        /// has one is not valid.
        open: bool,
    },
    Quote(Vec<Block>),
    /// `start` is the first number of an ordered list, and `None` for a bulleted one.
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
        /// For each item, whether it has a box, and whether the box is
        /// ticked. A list with no box has no entries, and so has an item
        /// past the last entry: see [`ticked`].
        ticked: Vec<Option<bool>>,
    },
    Table {
        align: Vec<Align>,
        /// The header rows: those above the delimiter row. There is at least one.
        head: Vec<TableRow>,
        rows: Vec<TableRow>,
        /// The delimiter row is written without a pipe at its start, at
        /// its end, or at both. A document that has such a row is not valid.
        bare: bool,
    },
    Rule,
    /// HTML as it is written, found where CommonMark finds an HTML block.
    /// It is never run and never laid out as HTML, and a valid document has
    /// none.
    Html(String),
    /// A leaf directive (`:: name`) has no children.
    Directive {
        name: String,
        attrs: Attrs,
        children: Vec<Block>,
    },
}

/// One row of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    /// 1-based line in the file.
    pub line: usize,
    /// The attribute block after the row's last pipe.
    pub attrs: Attrs,
    /// One cell for each column of the table, whatever the row is written
    /// with.
    pub cells: Vec<Cell>,
    /// The number of cells the row is written with, if that is not the
    /// number of columns: `cells` then has empty cells where the row has
    /// none, or is without the cells the row has too many. A document that
    /// has such a row is not valid.
    pub written: Option<usize>,
    /// The row is written without a pipe at its start, at its end, or at
    /// both. A document that has such a row is not valid.
    pub bare: bool,
}

/// One cell of a table row.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub content: Vec<Inline>,
    /// The cell is written as the text it holds, with no markup and no
    /// escapes, or is empty.
    pub plain: bool,
    /// Set if the cell is no cell of its own, but more room for another one:
    /// section 3.5 of `SPEC.md`. Its content is then empty.
    pub join: Option<Join>,
}

/// The cell that a place of a table belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Join {
    /// The cell before it in its row, written `<`.
    Before,
    /// The cell above it in its column, written `^`.
    Above,
}

impl Cell {
    /// The cell's text as it is written between its pipes, if that is all
    /// the cell holds. An empty cell has the empty text.
    pub fn text(&self) -> Option<&str> {
        match self.content.as_slice() {
            [] => Some(""),
            [Inline::Text(text)] if self.plain => Some(text),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

/// The contents of a `{#id .class key=value}` block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attrs {
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pairs: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    /// Struck text: `~~text~~` or `~text~`, as in GitHub Flavored Markdown.
    Strike(Vec<Inline>),
    Code(String),
    Link {
        target: String,
        /// The title of the link, which is empty if it has none.
        title: String,
        content: Vec<Inline>,
    },
    Image {
        target: String,
        /// The title of the image, which is empty if it has none.
        title: String,
        /// The text of what its brackets hold, without the markup.
        alt: String,
        /// Whether its brackets hold HTML, which `alt` has as it is written.
        /// A document that has such an image is not valid.
        html: bool,
    },
    /// An inline directive: `:name[content]{attributes}`.
    Directive {
        name: String,
        attrs: Attrs,
        content: Vec<Inline>,
    },
    /// HTML as it is written, found where CommonMark finds it in a line:
    /// a tag, a comment and their kind. A valid document has none.
    Html(String),
    SoftBreak,
    HardBreak,
}
