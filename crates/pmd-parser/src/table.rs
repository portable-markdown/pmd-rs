//! The `table` directive: section 3.5 of `SPEC.md`.

use crate::ast::{Align, Attrs, Block, BlockKind, Inline, TableRow};
use crate::check::is_date;
use crate::error::Error;
use crate::number::{MAX_DECIMALS, Number};

/// A table of the body, with what a `table` directive around it says of it.
#[derive(Debug, Clone)]
pub struct Table<'d> {
    /// The line of the table's first row.
    pub line: usize,
    pub align: &'d [Align],
    pub head: &'d [TableRow],
    pub rows: &'d [TableRow],
    pub caption: Option<Caption<'d>>,
    /// One for each column of the table, or none if the directive names none.
    pub columns: Vec<Column<'d>>,
    /// How many columns, from the first, hold the headers of their rows.
    pub header_columns: usize,
}

/// The paragraph of a `table` directive.
#[derive(Debug, Clone, Copy)]
pub struct Caption<'d> {
    pub line: usize,
    pub content: &'d [Inline],
    /// Whether it comes before the table.
    pub above: bool,
}

/// What a `column` line says of one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column<'d> {
    pub line: usize,
    pub name: Option<&'d str>,
    pub kind: ColumnKind,
    /// What the column's numbers measure, such as `EUR` or `kg`.
    pub unit: Option<&'d str>,
    pub classes: &'d [String],
}

/// What the cells of a column hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    Text,
    /// Numbers, written with this many digits after the point.
    Number {
        decimals: u32,
    },
    Date,
}

/// A name of a column: `[a-z][a-z0-9_]*`.
fn is_name(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A whole number from zero to `most`, written with no sign and no leading zero.
fn count(value: &str, most: usize) -> Option<usize> {
    let plain = !value.is_empty() && value.len() <= 9 && value.bytes().all(|b| b.is_ascii_digit());
    let canonical = value == "0" || !value.starts_with('0');
    value
        .parse()
        .ok()
        .filter(|n| plain && canonical && *n <= most)
}

fn column<'d>(line: usize, attrs: &'d Attrs) -> Result<Column<'d>, Error> {
    let bad = |message: String| Error::new(line, "bad-column", message);
    if attrs.id.is_some() {
        return Err(bad("a column has no id".into()));
    }
    let (mut name, mut kind, mut decimals, mut unit) = (None, None, None, None);
    for (key, value) in &attrs.pairs {
        match key.as_str() {
            "name" if is_name(value) => name = Some(value.as_str()),
            "name" => {
                let message = "is not a name such as `net` or `unit_price`";
                return Err(bad(format!("`{value}` {message}")));
            }
            "type" => {
                kind = Some(match value.as_str() {
                    "text" => ColumnKind::Text,
                    "number" => ColumnKind::Number { decimals: 0 },
                    "date" => ColumnKind::Date,
                    _ => {
                        let message = "is not a type: `text`, `number` or `date`";
                        return Err(bad(format!("`{value}` {message}")));
                    }
                });
            }
            "decimals" => {
                let Some(count) = count(value, MAX_DECIMALS as usize) else {
                    let message = format!("`decimals` is a number from 0 to {MAX_DECIMALS}");
                    return Err(bad(message));
                };
                decimals = Some(count as u32);
            }
            "unit" if !value.is_empty() => unit = Some(value.as_str()),
            "unit" => return Err(bad("`unit` is not empty".into())),
            _ => return Err(bad(format!("a column has no `{key}`"))),
        }
    }
    let kind = match (kind.unwrap_or(ColumnKind::Text), decimals, unit) {
        (ColumnKind::Number { .. }, decimals, _) => ColumnKind::Number {
            decimals: decimals.unwrap_or(0),
        },
        (kind, None, None) => kind,
        _ => return Err(bad("`decimals` and `unit` need `type=number`".into())),
    };
    Ok(Column {
        line,
        name,
        kind,
        unit,
        classes: &attrs.classes,
    })
}

/// Says how a number column with `decimals` wants `text` written.
fn not_a_number(text: &str, decimals: u32) -> String {
    match decimals {
        0 => format!("`{text}` is not a whole number such as `-1250`"),
        1 => format!("`{text}` is not a number with 1 decimal such as `-1250.5`"),
        _ => {
            let example = "5".repeat(decimals as usize);
            format!("`{text}` is not a number with {decimals} decimals such as `-1250.{example}`")
        }
    }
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
            columns: Vec::new(),
            header_columns: 0,
        })
    }

    /// Reads a `table` directive that starts on `line`.
    pub fn read(line: usize, attrs: &'d Attrs, children: &'d [Block]) -> Result<Self, Error> {
        let bad = |line: usize, message: &str| Error::new(line, "bad-table", message);
        let mut columns: Vec<Column<'d>> = Vec::new();
        let mut table = None;
        let mut caption = None;
        for child in children {
            match &child.kind {
                BlockKind::Directive { name, attrs, .. } if name == "column" => {
                    if table.is_some() || caption.is_some() {
                        let message = "the `column` lines come first in a `table` directive";
                        return Err(Error::new(child.line, "bad-column", message));
                    }
                    let column = column(child.line, attrs)?;
                    if column.name.is_some() && columns.iter().any(|c| c.name == column.name) {
                        let name = column.name.unwrap_or("");
                        let message = format!("two columns are named `{name}`");
                        return Err(Error::new(child.line, "bad-column", message));
                    }
                    columns.push(column);
                }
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
                    let message =
                        "a `table` directive holds `column` lines, a table and its caption";
                    return Err(bad(child.line, message));
                }
            }
        }
        let table = table.ok_or_else(|| bad(line, "a `table` directive holds a table"))?;
        let width = table.align.len();
        if !columns.is_empty() && columns.len() != width {
            let message = format!(
                "the table has {width} columns, and {} `column` lines",
                columns.len()
            );
            return Err(Error::new(columns[0].line, "bad-column", message));
        }
        let header_columns = match attrs.pairs.iter().find(|(key, _)| key == "header-columns") {
            Some((_, value)) => count(value, width).ok_or_else(|| {
                let message = "`header-columns` is a number of the table's columns";
                bad(line, message)
            })?,
            None => 0,
        };
        Ok(Table {
            caption,
            columns,
            header_columns,
            ..table
        })
    }

    /// Checks the cells of the rows below the header against their columns.
    pub(crate) fn check(&self, errors: &mut Vec<Error>) {
        for row in self.rows {
            for (column, cell) in self.columns.iter().zip(&row.cells) {
                let problem = match (column.kind, cell.text()) {
                    (ColumnKind::Text, _) | (_, Some("")) => None,
                    (ColumnKind::Number { .. }, None) => {
                        Some("a cell of a number column holds a number and nothing else".into())
                    }
                    (ColumnKind::Date, None) => {
                        Some("a cell of a date column holds a date and nothing else".into())
                    }
                    (ColumnKind::Number { decimals }, Some(text)) => Number::cell(text, decimals)
                        .is_none()
                        .then(|| not_a_number(text, decimals)),
                    (ColumnKind::Date, Some(text)) => (!is_date(text))
                        .then(|| format!("`{text}` is not a date such as `2026-10-05`")),
                };
                if let Some(message) = problem {
                    errors.push(Error::new(row.line, "bad-cell", message));
                }
            }
        }
    }
}
