use crate::base64;
use crate::error::Error;

/// A parsed PMD file. Metadata and raw sections borrow from the source text.
#[derive(Debug, Clone, PartialEq)]
pub struct Document<'a> {
    pub version: (u32, u32),
    /// Metadata entries in file order. Keys may repeat.
    pub meta: Vec<(&'a str, &'a str)>,
    pub body: Vec<Block>,
    /// Reserved in 0.1: kept as written, not interpreted.
    pub style: Option<Raw<'a>>,
    pub assets: Vec<Asset<'a>>,
    /// Reserved in 0.1: kept as written, not interpreted.
    pub layout: Option<Raw<'a>>,
    /// The values of the form fields, if the file has a form section.
    pub form: Option<Form<'a>>,
    /// Reserved in 0.1: kept as written, not verified.
    pub signature: Option<Signature<'a>>,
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

impl Asset<'_> {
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
    },
    Quote(Vec<Block>),
    /// `start` is the first number of an ordered list, and `None` for a bulleted one.
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Table {
        align: Vec<Align>,
        head: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
    /// A leaf directive (`:: name`) has no children.
    Directive {
        name: String,
        attrs: Attrs,
        children: Vec<Block>,
    },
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
    Code(String),
    Link {
        target: String,
        content: Vec<Inline>,
    },
    Image {
        target: String,
        alt: String,
    },
    /// An inline directive: `:name[content]{attributes}`.
    Directive {
        name: String,
        attrs: Attrs,
        content: Vec<Inline>,
    },
    SoftBreak,
    HardBreak,
}
