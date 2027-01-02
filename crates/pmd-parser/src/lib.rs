//! Parser for the Portable Markdown (PMD), version 0.1.
//!
//! The format is specified in `SPEC.md` at the repository root.
//!
//! ```
//! let src = "%PMD-0.1\n%PMD:meta\ntitle: Hello\n%PMD:body\n# Hello\n%PMD:end\n";
//! let doc = pmd_parser::parse(src).unwrap();
//! assert_eq!(doc.meta_value("title"), Some("Hello"));
//! assert!(pmd_parser::check(&doc).is_empty());
//! ```
#![forbid(unsafe_code)]

mod ast;
mod attrs;
mod base64;
mod block;
mod check;
mod container;
mod definitions;
mod edit;
mod entities;
mod error;
mod formula;
#[cfg(test)]
mod growth;
mod hidden;
mod html;
mod inline;
mod json;
mod number;
mod recorded;
mod table;
mod text;
mod unicode;

pub use ast::{
    Align, Asset, Attrs, Block, BlockKind, Cell, Comment, Comments, Definition, Document, Encoding,
    Field, Form, Heading, Inline, Join, Raw, Signature, TableRow, asset_id, ticked,
};
pub use attrs::{is_id, split_trailing_attrs};
pub use block::is_directive_name;
pub use check::{check, is_language_tag};
pub use container::{parse, with_field, with_layout};
pub use edit::recalculated;
pub use entities::decode_references;
pub use error::Error;
pub use hidden::{control_message, has_control, hidden_message, hidden_text, is_control};
pub use inline::flanking;
pub use json::to_json;
pub use recorded::{LAYOUT_VERSION, Record, Recorded, RecordedPage, Rgb};
pub use table::{Caption, Column, ColumnKind, Span, Spans, Table};
pub use text::text_of;
pub use unicode::is_letter_or_digit;
