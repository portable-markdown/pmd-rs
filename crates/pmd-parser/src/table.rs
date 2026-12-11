//! The `table` directive: section 3.5 of `SPEC.md`.

use crate::ast::{Align, Block, BlockKind, Inline, TableRow};
use crate::error::Error;

/// A table of the body, with what a `table` directive around it says of it.
#[derive(Debug, Clone, Copy)]
pub struct Table<'d> {
    /// The line of the table's first row.
    pub line: usize,
    pub align: &'d [Align],
    pub head: &'d [TableRow],
    pub rows: &'d [TableRow],
    pub caption: Option<Caption<'d>>,
}

/// The paragraph of a `table` directive.
#[derive(Debug, Clone, Copy)]
pub struct Caption<'d> {
    pub line: usize,
    pub content: &'d [Inline],
    /// Whether it comes before the table.
    pub above: bool,
}

impl<'d> Table<'d> {
    /// The table that `block` is, with no directive around it.
    pub fn bare(block: &'d Block) -> Option<Self> {
        let BlockKind::Table { align, head, rows } = &block.kind else {
            return None;
        };
        Some(Table {
            line: block.line,
            align,
            head,
            rows,
            caption: None,
        })
    }

    /// Reads the content of a `table` directive that starts on `line`.
    pub fn read(line: usize, children: &'d [Block]) -> Result<Self, Error> {
        let bad = |line: usize, message: &str| Error::new(line, "bad-table", message);
        let mut table = None;
        let mut caption = None;
        for child in children {
            match &child.kind {
                BlockKind::Table { .. } if table.is_none() => table = Table::bare(child),
                BlockKind::Table { .. } => {
                    return Err(bad(child.line, "a `table` directive holds one table"));
                }
                BlockKind::Paragraph(content) if caption.is_none() => {
                    caption = Some(Caption {
                        line: child.line,
                        content,
                        above: table.is_none(),
                    });
                }
                BlockKind::Paragraph(_) => {
                    let message = "a `table` directive holds one paragraph, its caption";
                    return Err(bad(child.line, message));
                }
                _ => {
                    let message = "a `table` directive holds a table and its caption";
                    return Err(bad(child.line, message));
                }
            }
        }
        let table = table.ok_or_else(|| bad(line, "a `table` directive holds a table"))?;
        Ok(Table { caption, ..table })
    }
}
