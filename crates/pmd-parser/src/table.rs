//! The `table` directive: section 3.5 of `SPEC.md`.

use std::collections::HashMap;
use std::ops::Range;

use crate::ast::{Align, Attrs, Block, BlockKind, Cell, Inline, Join, TableRow};
use crate::check::is_date;
use crate::error::Error;
use crate::formula::{Formula, Input, Names, Source, Stop};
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
    /// The formula that the column's cells follow.
    pub formula: Option<&'d str>,
    pub classes: &'d [String],
}

impl Column<'_> {
    /// The number that `cell` holds as it is written, if this is a column of
    /// numbers and the cell holds one.
    pub fn number<'c>(&self, cell: &'c Cell) -> Option<&'c str> {
        let ColumnKind::Number { decimals } = self.kind else {
            return None;
        };
        let text = cell.text()?;
        Number::cell(text, decimals).map(|_| text)
    }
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
    let mut formula = None;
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
            "is" => formula = Some(value.as_str()),
            // A column may have classes. That these are none is found elsewhere.
            "class" => {}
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
    if formula.is_some() && !matches!(kind, ColumnKind::Number { .. }) {
        let message = "a formula gives numbers, so its column needs `type=number`";
        return Err(Error::new(line, "bad-formula", message));
    }
    Ok(Column {
        line,
        name,
        kind,
        unit,
        formula,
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
        let BlockKind::Table {
            align, head, rows, ..
        } = &block.kind
        else {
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
                BlockKind::Directive {
                    name,
                    attrs,
                    children,
                } if name == "column" => {
                    let bad = |message: &str| Error::new(child.line, "bad-column", message);
                    if table.is_some() || caption.is_some() {
                        return Err(bad("the `column` lines come first in a `table` directive"));
                    }
                    if !children.is_empty() {
                        return Err(bad(
                            "a `column` line holds nothing, so two colons are enough",
                        ));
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

    /// Checks the cells of the rows below the header against their columns,
    /// and against the formulas of the columns and of the rows.
    pub(crate) fn check(&self, errors: &mut Vec<Error>, fixes: &mut Vec<Fix>) {
        if let Err(error) = self.spans() {
            errors.push(error);
        }
        self.check_types(errors);
        self.check_formulas(errors, fixes);
    }

    fn check_types(&self, errors: &mut Vec<Error>) {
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

/// The columns and the rows that a cell covers. Both are zero at a place
/// that belongs to another cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub columns: u32,
    pub rows: u32,
}

/// What each cell of a table covers, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spans {
    pub head: Vec<Vec<Span>>,
    pub rows: Vec<Vec<Span>>,
}

/// What each cell of `rows` covers. No cell of them joins a cell outside them.
fn spans(rows: &[TableRow], width: usize) -> Result<Vec<Vec<Span>>, Error> {
    let bad = |row: &TableRow, message: String| Error::new(row.line, "bad-table", message);
    // The cell that each place belongs to, by its row and its column.
    let mut owners: Vec<(u32, u32)> = Vec::with_capacity(rows.len() * width);
    let mut spans = vec![
        vec![
            Span {
                columns: 0,
                rows: 0
            };
            width
        ];
        rows.len()
    ];
    // How many places each cell has.
    let mut places = vec![0u64; rows.len() * width];
    for (at, row) in rows.iter().enumerate() {
        for (column, cell) in row.cells.iter().enumerate() {
            let owner = match cell.join {
                None => (at as u32, column as u32),
                Some(Join::Before) if column == 0 => {
                    let message = "`<` joins the cell before it, and this row starts with it";
                    return Err(bad(row, message.into()));
                }
                Some(Join::Above) if at == 0 => {
                    let message = "`^` joins the cell above it, and there is no row above \
                        this one that it can reach";
                    return Err(bad(row, message.into()));
                }
                Some(Join::Before) => owners[at * width + column - 1],
                Some(Join::Above) => owners[(at - 1) * width + column],
            };
            owners.push(owner);
            let (top, start) = (owner.0 as usize, owner.1 as usize);
            let span = &mut spans[top][start];
            span.columns = span.columns.max((column - start + 1) as u32);
            span.rows = span.rows.max((at - top + 1) as u32);
            places[top * width + start] += 1;
        }
    }
    for (at, row) in rows.iter().enumerate() {
        for (column, span) in spans[at].iter().enumerate() {
            if u64::from(span.columns) * u64::from(span.rows) != places[at * width + column] {
                let message = format!(
                    "the cells joined to the cell in column {} do not make a rectangle",
                    column + 1
                );
                return Err(bad(row, message));
            }
        }
    }
    Ok(spans)
}

impl Table<'_> {
    /// What each cell covers, if any cell of the table joins another.
    /// Header rows and the rows below them are apart: no cell is in both.
    pub fn spans(&self) -> Result<Option<Spans>, Error> {
        let joined = |rows: &[TableRow]| {
            let mut cells = rows.iter().flat_map(|row| &row.cells);
            cells.any(|cell| cell.join.is_some())
        };
        if !joined(self.head) && !joined(self.rows) {
            return Ok(None);
        }
        let width = self.align.len();
        Ok(Some(Spans {
            head: spans(self.head, width)?,
            rows: spans(self.rows, width)?,
        }))
    }
}

/// The value of `key` in the attribute block that ends `row`.
/// What a cell should hold to agree with its formula.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fix {
    /// 1-based line in the file of the cell's row.
    pub line: usize,
    /// The cell's place in its row, from zero.
    pub column: usize,
    /// What the formula gives. It is empty if the formula gives nothing.
    pub value: String,
}

fn pair<'d>(row: &'d TableRow, key: &str) -> Option<&'d str> {
    let found = row.attrs.pairs.iter().find(|(k, _)| k == key);
    found.map(|(_, value)| value.as_str())
}

/// One cell of a table, as the place where a formula is run.
struct At<'s> {
    /// What a formula reads from each cell, row after row.
    inputs: &'s [Input],
    /// How many columns the table has.
    width: usize,
    row: usize,
    column: usize,
    /// The rows that `above` stands for.
    above: Range<usize>,
}

/// The formula of a row, and the columns that its `for` names.
struct OfRow {
    formula: Formula,
    targets: Vec<usize>,
}

impl Source for At<'_> {
    fn column(&self, column: usize) -> Input {
        self.inputs[self.row * self.width + column]
    }

    fn row(&self, row: usize) -> Input {
        self.inputs[row * self.width + self.column]
    }

    fn cell(&self, column: usize, row: usize) -> Input {
        self.inputs[row * self.width + column]
    }

    fn above(&self) -> impl Iterator<Item = Input> {
        let rows = self.above.clone();
        rows.map(|row| self.inputs[row * self.width + self.column])
    }
}

impl Table<'_> {
    /// The columns that the `for` of a row names: number columns, each once,
    /// in which the row has a cell of its own.
    fn targets(
        &self,
        row: &TableRow,
        text: &str,
        columns: &HashMap<&str, (usize, bool)>,
    ) -> Result<Vec<usize>, String> {
        let mut targets = Vec::new();
        for name in text.split(' ') {
            let column = match columns.get(name) {
                Some((column, true)) => *column,
                Some((_, false)) => {
                    return Err(format!(
                        "`for` names `{name}`, which is not a number column"
                    ));
                }
                None if name.is_empty() => {
                    return Err(
                        "`for` holds the names of columns, with one space between two".to_string(),
                    );
                }
                None => return Err(format!("`for` names `{name}`, and no column has that name")),
            };
            if targets.contains(&column) {
                return Err(format!("`for` names `{name}` twice"));
            }
            if row.cells.get(column).is_none_or(|cell| cell.join.is_some()) {
                return Err(format!(
                    "`for` names `{name}`, where the row has no cell of its own"
                ));
            }
            targets.push(column);
        }
        Ok(targets)
    }

    /// Section 3.5: every cell that a formula is about holds what the
    /// formula gives. Formulas read the numbers as the cells hold them, so
    /// each cell is checked on its own, in one pass.
    fn check_formulas(&self, errors: &mut Vec<Error>, fixes: &mut Vec<Fix>) {
        let width = self.align.len();
        for row in self.head {
            if ["name", "is", "for"]
                .iter()
                .any(|key| pair(row, key).is_some())
            {
                let message = "a header row has no `name`, no `is` and no `for`";
                errors.push(Error::new(row.line, "bad-table", message));
            }
        }
        let mut columns: HashMap<&str, (usize, bool)> = HashMap::new();
        for (index, column) in self.columns.iter().enumerate() {
            if let Some(name) = column.name {
                let numbers = matches!(column.kind, ColumnKind::Number { .. });
                columns.insert(name, (index, numbers));
            }
        }
        let mut rows: HashMap<&str, usize> = HashMap::new();
        for (index, row) in self.rows.iter().enumerate() {
            let Some(name) = pair(row, "name") else {
                continue;
            };
            let problem = if !is_name(name) {
                Some(format!(
                    "`{name}` is not a name such as `total` or `net_total`"
                ))
            } else if columns.contains_key(name) {
                Some(format!("a row and a column are both named `{name}`"))
            } else if rows.insert(name, index).is_some() {
                Some(format!("two rows are named `{name}`"))
            } else {
                None
            };
            if let Some(message) = problem {
                errors.push(Error::new(row.line, "bad-table", message));
            }
        }

        let of_columns = self.columns.iter().any(|column| column.formula.is_some());
        let of_rows = self
            .rows
            .iter()
            .any(|row| pair(row, "is").is_some() || pair(row, "for").is_some());
        if !of_columns && !of_rows {
            return;
        }
        let read = |text: &str, of_row: bool, line: usize| {
            let names = Names {
                columns: &columns,
                rows: &rows,
                of_row,
            };
            let formula = Formula::parse(text, &names);
            formula.map_err(|message| Error::new(line, "bad-formula", message))
        };
        let mut by_column: Vec<Option<Formula>> = Vec::with_capacity(self.columns.len());
        for column in &self.columns {
            let formula = column.formula.map(|text| read(text, false, column.line));
            by_column.push(match formula {
                Some(Ok(formula)) => Some(formula),
                Some(Err(error)) => {
                    errors.push(error);
                    None
                }
                None => None,
            });
        }
        // A row whose formula cannot be read is still a row with a formula.
        let mut by_row: Vec<Option<Option<OfRow>>> = Vec::with_capacity(self.rows.len());
        for row in self.rows {
            let (is, targets) = (pair(row, "is"), pair(row, "for"));
            if is.is_none() && targets.is_none() {
                by_row.push(None);
                continue;
            }
            let bad = |message: String| Error::new(row.line, "bad-formula", message);
            let formula = match (is, targets) {
                _ if self.columns.is_empty() => {
                    Err(bad("a formula needs the `column` lines of its table".into()))
                }
                (Some(_), None) => Err(bad(
                    "a row's formula needs a `for` that names the columns it is about".into(),
                )),
                (None, _) => Err(bad("a row with a `for` needs a formula in `is`".into())),
                (Some(text), Some(targets)) => read(text, true, row.line).and_then(|formula| {
                    let targets = self.targets(row, targets, &columns).map_err(bad)?;
                    Ok(OfRow { formula, targets })
                }),
            };
            by_row.push(Some(formula.map_err(|error| errors.push(error)).ok()));
        }

        // What a formula reads from each cell.
        let decimals: Vec<Option<u32>> = (0..width)
            .map(|index| match self.columns.get(index)?.kind {
                ColumnKind::Number { decimals } => Some(decimals),
                _ => None,
            })
            .collect();
        let mut inputs = Vec::with_capacity(self.rows.len() * width);
        for row in self.rows {
            for (cell, decimals) in row.cells.iter().zip(&decimals) {
                inputs.push(match (cell.text(), decimals) {
                    (Some(""), Some(_)) => Input::Empty,
                    (Some(text), Some(decimals)) => match Number::cell(text, *decimals) {
                        Some(number) => Input::Number(number),
                        None => Input::Unreadable,
                    },
                    _ => Input::Unreadable,
                });
            }
        }

        let mut stack = Vec::new();
        // The first of the rows that `above` stands for in the next row with a formula.
        let mut start = 0;
        for (index, row) in self.rows.iter().enumerate() {
            let mut compare = |formula: &Formula, column: usize, decimals: u32| {
                let at = At {
                    inputs: &inputs,
                    width,
                    row: index,
                    column,
                    above: start..index,
                };
                let held = row.cells[column].text().unwrap_or("");
                let given = match formula.value(&at, &mut stack) {
                    Ok(Some(number)) => number.write(decimals).map_err(|_| Stop::TooLarge),
                    Ok(None) => Ok(String::new()),
                    Err(stop) => Err(stop),
                };
                let place = match self.columns[column].name {
                    Some(name) => format!("column `{name}`"),
                    None => format!("column {}", column + 1),
                };
                let show = |text: &str| match text {
                    "" => "nothing".to_string(),
                    _ => format!("`{text}`"),
                };
                match given {
                    Ok(given) if given == held => {}
                    Ok(given) => {
                        let message = format!(
                            "{place}: the formula gives {}, and the cell holds {}",
                            show(&given),
                            show(held)
                        );
                        errors.push(Error::new(row.line, "wrong-value", message));
                        // A row with no pipe at its start or at its end
                        // has its cells where no tool looks for them.
                        if !row.bare {
                            fixes.push(Fix {
                                line: row.line,
                                column,
                                value: given,
                            });
                        }
                    }
                    Err(Stop::TooLarge) => {
                        let message =
                            format!("{place}: a number in the formula has more than 18 digits");
                        errors.push(Error::new(row.line, "bad-formula", message));
                    }
                    // The cell that cannot be read is reported as itself.
                    Err(Stop::Unreadable) => {}
                }
            };
            match &by_row[index] {
                // A row's formula is about its cells in the columns that its
                // `for` names, whether they hold a number or nothing.
                Some(formula) => {
                    if let Some(OfRow { formula, targets }) = formula {
                        for &column in targets {
                            // A cell that cannot be read is reported as itself.
                            let unreadable = inputs[index * width + column] == Input::Unreadable;
                            if let (Some(decimals), false) = (decimals[column], unreadable) {
                                compare(formula, column, decimals);
                            }
                        }
                    }
                    start = index + 1;
                }
                // A column's formula is about every other row.
                None => {
                    for (column, formula) in by_column.iter().enumerate() {
                        // A place that belongs to another cell has no value to hold.
                        let skipped = inputs[index * width + column] == Input::Unreadable
                            || row.cells[column].join.is_some();
                        if let (Some(formula), Some(decimals), false) =
                            (formula, decimals[column], skipped)
                        {
                            compare(formula, column, decimals);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::growth::in_line_with_length;
    use crate::{check, parse};

    /// The errors of a document with this body, whose first line is line 4,
    /// with what each says.
    fn errors(body: &str) -> Vec<(&'static str, usize, String)> {
        let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n%PMD:end\n");
        let errors = check(&parse(&src).unwrap());
        let each = errors.into_iter();
        each.map(|e| (e.code, e.line, e.message)).collect()
    }

    fn codes(body: &str) -> Vec<(&'static str, usize)> {
        let each = errors(body).into_iter();
        each.map(|(code, line, _)| (code, line)).collect()
    }

    /// Rows are on lines 12 to 16.
    const INVOICE: &str = "\
::: table
:: column {name=item}
:: column {name=qty type=number}
:: column {name=price type=number decimals=2}
:: column {name=net type=number decimals=2 is=\"qty * price\"}

| Item | Qty | Price | Net |
|--|--|--|--|
| Paper | 12 | 4.50 | 54.00 |
| Toner | 20 | 61.90 | 1238.00 |
| Subtotal | | | 1292.00 | {name=subtotal for=net is=\"sum(above)\"}
| VAT 22% | | | 284.24 | {name=vat for=net is=\"round(subtotal * 0.22, 2)\"}
| Total | | | 1576.24 | {for=net is=\"subtotal + vat\"}
:::";

    /// What each cell of the table in `rows` covers, as columns then rows:
    /// the header rows, then the rows below them.
    fn covered(rows: &str) -> Result<Vec<Vec<(u32, u32)>>, String> {
        let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n::: table\n{rows}\n:::\n%PMD:end\n");
        let doc = parse(&src).unwrap();
        let BlockKind::Directive {
            attrs, children, ..
        } = &doc.body[0].kind
        else {
            panic!("the body is a directive");
        };
        let table = Table::read(4, attrs, children).unwrap();
        let spans = table.spans().map_err(|error| {
            assert_eq!(error.code, "bad-table");
            format!("{}: {}", error.line, error.message)
        })?;
        let Spans { head, rows } = spans.expect("the table has joined cells");
        let all = head.into_iter().chain(rows);
        let pairs = |row: Vec<Span>| row.iter().map(|span| (span.columns, span.rows)).collect();
        Ok(all.map(pairs).collect())
    }

    #[test]
    fn a_cell_takes_the_places_that_join_it() {
        let found = covered(
            "| a | b | < | c |\n| ^ | d | e | ^ |\n|--|--|--|--|\n\
             | f | < | < | g |\n| h | i | < | ^ |\n| ^ | ^ | ^ | j |\n| k | ^ | < | l |",
        );
        assert_eq!(
            found.unwrap(),
            [
                [(1, 2), (2, 1), (0, 0), (1, 2)],
                [(0, 0), (1, 1), (1, 1), (0, 0)],
                [(3, 1), (0, 0), (0, 0), (1, 2)],
                [(1, 2), (2, 3), (0, 0), (0, 0)],
                [(0, 0), (0, 0), (0, 0), (1, 1)],
                [(1, 1), (0, 0), (0, 0), (1, 1)],
            ]
        );
        // A place below a wide cell may join the cell above it or the place before it.
        let square = covered("| a | b |\n|--|--|\n| c | < |\n| ^ | < |\n| d | e |");
        assert_eq!(square.unwrap()[1..3], [[(2, 2), (0, 0)], [(0, 0), (0, 0)]]);
        // A table with no such place has nothing to work out.
        let src =
            "%PMD-0.1\n%PMD:meta\n%PMD:body\n::: table\n| a |\n|--|\n| \\< |\n:::\n%PMD:end\n";
        let doc = parse(src).unwrap();
        let BlockKind::Directive {
            attrs, children, ..
        } = &doc.body[0].kind
        else {
            panic!("the body is a directive");
        };
        assert_eq!(Table::read(4, attrs, children).unwrap().spans(), Ok(None));
    }

    #[test]
    fn joined_places_make_a_rectangle_inside_the_header_or_below_it() {
        let problem = |rows: &str| covered(rows).unwrap_err();
        // Nothing is before the first cell of a row, or above the first row.
        assert!(problem("| a | b |\n|--|--|\n| < | c |").starts_with("7: `<` joins"));
        assert!(problem("| ^ | b |\n|--|--|\n| a | c |").starts_with("5: `^` joins"));
        // The first row below the header rows cannot reach into them.
        assert!(problem("| a | b |\n|--|--|\n| c | ^ |").starts_with("7: `^` joins"));
        // An L is not a rectangle, and neither is a cell that reaches under another.
        let l = problem("| a | b |\n|--|--|\n| c | < |\n| ^ | d |");
        assert_eq!(
            l,
            "7: the cells joined to the cell in column 1 do not make a rectangle"
        );
        let under = problem("| a | b |\n|--|--|\n| c | < |\n| d | ^ |");
        assert!(under.starts_with("7: the cells joined"));

        // The checker says the same, and a table with no directive has no such places.
        let joined = "| a | b |\n|--|--|\n| < | c |";
        assert_eq!(
            codes(&format!("::: table\n{joined}\n:::")),
            [("bad-table", 7)]
        );
        assert_eq!(codes(joined), []);
    }

    #[test]
    fn a_joined_place_holds_no_number() {
        // The second line's net is part of the cell above it, so the column's
        // formula is not about it. The total's label takes the places of two numbers.
        let table = "::: table\n:: column {name=item}\n:: column {name=qty type=number}\n\
            :: column {name=price type=number decimals=2}\n\
            :: column {name=net type=number decimals=2 is=\"qty * price\"}\n\n\
            | Item | Qty | Price | Net |\n|--|--|--|--|\n| Paper | 12 | 4.50 | 54.00 |\n\
            | Free sample | 1 | 2.00 | ^ |\n\
            | Total | < | < | 54.00 | {name=total for=net is=\"sum(above)\"}\n:::";
        assert_eq!(errors(table), []);
        // A formula that reads such a place has no value.
        let found = errors(&table.replace("sum(above)", "sum(above) + qty@total"));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].2.contains("gives nothing"), "{found:?}");
        // And a formula is not about one.
        let found = errors(&table.replace("for=net", "for=\"qty net\""));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].0, found[0].1), ("bad-formula", 14));
        assert!(found[0].2.contains("no cell of its own"), "{found:?}");
    }

    #[test]
    fn a_table_whose_numbers_follow_its_formulas_is_valid() {
        assert_eq!(errors(INVOICE), []);
    }

    #[test]
    fn a_cell_that_does_not_hold_what_its_formula_gives_is_an_error() {
        // The line's net is wrong, and so the subtotal no longer sums what is above it.
        let found = errors(&INVOICE.replace("| 54.00 |", "| 54.10 |"));
        assert_eq!(
            found,
            [
                (
                    "wrong-value",
                    12,
                    "column `net`: the formula gives `54.00`, and the cell holds `54.10`".into()
                ),
                (
                    "wrong-value",
                    14,
                    "column `net`: the formula gives `1292.10`, and the cell holds `1292.00`"
                        .into()
                ),
            ]
        );
        // Every formula reads the numbers as they are written, so a wrong
        // subtotal is reported with each row that was worked out from the right one.
        let found = codes(&INVOICE.replace("1292.00", "1293.00"));
        assert_eq!(
            found,
            [
                ("wrong-value", 14),
                ("wrong-value", 15),
                ("wrong-value", 16)
            ]
        );
        assert_eq!(
            codes(&INVOICE.replace("284.24", "284.25")),
            [("wrong-value", 15), ("wrong-value", 16)]
        );
        // A cell that a column's formula is about may not be left empty.
        let found = errors(&INVOICE.replace("| 54.00 |", "| |"));
        assert_eq!(found[0].0, "wrong-value");
        assert_eq!(
            found[0].2,
            "column `net`: the formula gives `54.00`, and the cell holds nothing"
        );
    }

    #[test]
    fn a_formula_with_no_value_wants_an_empty_cell() {
        let table = |row: &str| {
            format!(
                "::: table\n:: column {{name=a type=number}}\n:: column {{name=b type=number}}\n\
                 :: column {{type=number decimals=1 is=\"a / b\"}}\n| a | b | c |\n|--|--|--|\n{row}\n:::"
            )
        };
        assert_eq!(codes(&table("| 1 | 4 | 0.3 |")), []);
        assert_eq!(codes(&table("| 1 | 0 | |")), []);
        assert_eq!(codes(&table("| | 4 | |")), []);
        assert_eq!(codes(&table("| | | |")), []);
        let found = errors(&table("| 1 | 0 | 0.0 |"));
        assert_eq!(
            found,
            [(
                "wrong-value",
                10,
                "column 3: the formula gives nothing, and the cell holds `0.0`".into()
            )]
        );
        assert_eq!(codes(&table("| 1 | | 1.0 |")), [("wrong-value", 10)]);
        // A cell that is not a number is reported once, as itself.
        assert_eq!(codes(&table("| x | 4 | 0.3 |")), [("bad-cell", 10)]);
        assert_eq!(codes(&table("| 1 | 4 | 0.25 |")), [("bad-cell", 10)]);
    }

    #[test]
    fn a_result_is_rounded_once_with_halves_away_from_zero() {
        let table = |a: &str, held: &str| {
            format!(
                "::: table\n:: column {{name=a type=number decimals=3}}\n\
                 :: column {{type=number decimals=2 is=\"a / 3 * 3\"}}\n| a | b |\n|--|--|\n| {a} | {held} |\n:::"
            )
        };
        for (a, held) in [
            ("0.125", "0.13"),
            ("-0.125", "-0.13"),
            ("0.124", "0.12"),
            ("2.675", "2.68"),
            ("-0.004", "0.00"),
            ("1.000", "1.00"),
        ] {
            assert_eq!(codes(&table(a, held)), [], "{a}");
        }
        assert_eq!(codes(&table("0.125", "0.12")), [("wrong-value", 9)]);
        assert_eq!(codes(&table("1.000", "0.99")), [("wrong-value", 9)]);
    }

    #[test]
    fn a_row_with_a_formula_is_checked_in_the_columns_it_names() {
        let body = "\
::: table
:: column {name=region}
:: column {name=y2025 type=number}
:: column {name=y2026 type=number}
:: column {name=change type=number decimals=1 unit=% is=\"(y2026 - y2025) / y2025 * 100\"}
:: column {name=share type=number decimals=1 unit=% is=\"y2026 / y2026@all * 100\"}

| Region | 2025 | 2026 | Change | Share |
|--|--|--|--|--|
| North | 120 | 135 | 12.5 | 58.4 |
| South | 80 | 96 | 20.0 | 41.6 |
| All | 200 | 231 | | 100.0 | {name=all for=\"y2025 y2026 share\" is=\"sum(above)\"}
| Mean | 100 | 115.5 | | | {for=\"y2025 y2026\" is=\"all / 2\"}
:::";
        // The last row has a number that is not whole, in a column of whole numbers.
        assert_eq!(codes(body), [("bad-cell", 16)]);
        let body = body.replace("115.5", "116");
        assert_eq!(codes(&body), []);
        // 231 / 2 is 115.5, which goes up.
        assert_eq!(codes(&body.replace("116", "115")), [("wrong-value", 16)]);
        assert_eq!(codes(&body.replace("| 231 |", "| 230 |")).len(), 4);
        // The row's formula is not about the change, which `for` leaves
        // out, and the column's formula is not about a row with its own.
        assert_eq!(codes(&body.replace("| 231 | |", "| 231 | 16.3 |")), []);
        // Named, the cell must hold the sum of the changes, which is 32.5.
        let named = body.replace("y2026 share", "y2026 change share");
        assert_eq!(codes(&named), [("wrong-value", 15)]);
        assert_eq!(
            codes(&named.replace("| 231 | |", "| 231 | 16.3 |")),
            [("wrong-value", 15)]
        );
        assert_eq!(codes(&named.replace("| 231 | |", "| 231 | 32.5 |")), []);
    }

    #[test]
    fn a_cell_that_a_row_names_cannot_be_left_empty() {
        let found = errors(&INVOICE.replace("| 1576.24 |", "| |"));
        assert_eq!(
            found,
            [(
                "wrong-value",
                16,
                "column `net`: the formula gives `1576.24`, and the cell holds nothing".into()
            )]
        );
        // A formula with no value is the one whose cell is empty.
        let none = INVOICE.replace(
            "| 1576.24 | {for=net is=\"subtotal + vat\"}",
            "| | {for=net is=\"subtotal / 0\"}",
        );
        assert_eq!(errors(&none), []);
    }

    #[test]
    fn above_stops_at_the_nearest_row_with_a_formula() {
        let body = "\
::: table
:: column
:: column {name=amount type=number}

| Line | Amount |
|--|--|
| Revenue | |
| Products | 100 |
| Services | 50 |
| Total revenue | 150 | {name=revenue for=amount is=\"sum(above)\"}
| Costs | |
| Staff | 80 |
| Rent | 20 |
| Total costs | 100 | {name=costs for=amount is=\"sum(above)\"}
| Profit | 50 | {name=profit for=amount is=\"revenue - costs\"}
| Largest cost | 80 | {for=amount is=\"max(above)\"}
| Lines | 0 | {for=amount is=\"count(above)\"}
:::";
        // `max(above)` has no rows to read, so it has no value.
        let found = errors(body);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].1), ("wrong-value", 19));
        let body = body.replace("| Largest cost | 80 | {for=amount is=\"max(above)\"}\n", "");
        assert_eq!(codes(&body), []);
        assert_eq!(
            codes(&body.replace("| 100 | {name=costs", "| 250 | {name=costs")).len(),
            2
        );
    }

    #[test]
    fn formulas_and_names_are_checked_before_any_number() {
        let table = |column: &str, row: &str| {
            format!(
                "::: table\n:: column {{name=label}}\n:: column {{name=a type=number}}\n:: column {column}\n\n\
                 | l | a | b |\n|--|--|--|\n| x | 1 | 1 |\n| y | 2 | 2 | {row}\n:::"
            )
        };
        let plain = "{name=b type=number}";
        assert_eq!(codes(&table(plain, "")), []);
        assert_eq!(
            codes(&table(
                plain,
                "{name=total for=\"a b\" is=\"sum(above) + 1\"}"
            )),
            []
        );
        for column in [
            "{name=b type=number is=\"a +\"}",
            "{name=b type=number is=\"c\"}",
            "{name=b type=number is=\"label\"}",
            "{name=b type=number is=\"sum(above)\"}",
            "{name=b type=number is=\"\"}",
            "{name=b is=\"a\"}",
            "{name=b type=date is=\"a\"}",
        ] {
            assert_eq!(codes(&table(column, "")), [("bad-formula", 7)], "{column}");
        }
        for row in [
            "{for=a is=\"a\"}",
            "{for=a is=\"nowhere\"}",
            "{for=a is=\"sum(below)\"}",
            "{for=a is=\"2 *\"}",
            // A formula and the columns it is about go together.
            "{is=\"sum(above) + 1\"}",
            "{for=a}",
            // The columns are number columns of the table, each named once.
            "{for=label is=\"sum(above) + 1\"}",
            "{for=nowhere is=\"sum(above) + 1\"}",
            "{for=\"a a\" is=\"sum(above) + 1\"}",
            "{for=\"a  b\" is=\"sum(above) + 1\"}",
            "{for=\"a,b\" is=\"sum(above) + 1\"}",
            "{for=\"\" is=\"sum(above) + 1\"}",
        ] {
            assert_eq!(codes(&table(plain, row)), [("bad-formula", 12)], "{row}");
        }
        for row in ["{name=Total}", "{name=a}", "{name=net-total}"] {
            assert_eq!(codes(&table(plain, row)), [("bad-table", 12)], "{row}");
        }
        let twice = "| x | 1 | 1 | {name=t}\n| y | 2 | 2 | {name=t}";
        let body = table(plain, "").replace("| x | 1 | 1 |\n| y | 2 | 2 | ", twice);
        assert_eq!(codes(&body), [("bad-table", 12)]);
        for attrs in ["{is=\"a\"}", "{for=a}", "{name=head}"] {
            let header = format!("| l | a | b | {attrs}");
            let header = table(plain, "").replace("| l | a | b |", &header);
            assert_eq!(codes(&header), [("bad-table", 9)], "{attrs}");
        }

        // Without column lines there is nothing for a formula to be about.
        for attrs in ["for=a is=\"sum(above)\"", "is=1", "for=a"] {
            let bare = format!("| a |\n|--|\n| 1 | {{{attrs}}}");
            assert_eq!(codes(&bare), [("bad-formula", 6)], "{attrs}");
            let table = format!("::: table\n{bare}\n:::");
            assert_eq!(codes(&table), [("bad-formula", 7)], "{attrs}");
        }
        // A name has no meaning there, and is no error.
        assert_eq!(codes("| a | {name=b}\n|--|\n| 1 | {name=b}"), []);
    }

    #[test]
    fn a_number_that_grows_past_eighteen_digits_is_an_error() {
        let table = |a: &str, formula: &str, held: &str| {
            format!(
                "::: table\n:: column {{name=a type=number}}\n\
                 :: column {{type=number is=\"{formula}\"}}\n| a | b |\n|--|--|\n| {a} | {held} |\n:::"
            )
        };
        let large = "999999999999999999";
        assert_eq!(codes(&table(large, "a - 1", "999999999999999998")), []);
        let found = errors(&table(large, "a + 1", "1000000000000000000"));
        // The cell is not a number, and that is all that is said of it.
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "bad-cell");
        let found = errors(&table(large, "a + 1", ""));
        assert_eq!(
            found,
            [(
                "bad-formula",
                9,
                "column 2: a number in the formula has more than 18 digits".into()
            )]
        );
        assert_eq!(
            codes(&table(large, "a * a / a", large)),
            [("bad-formula", 9)]
        );
    }

    #[test]
    fn many_rows_and_formulas_are_checked_in_one_pass() {
        let table = |n| {
            let mut body = String::from(
                "::: table\n:: column {name=a type=number}\n:: column {name=b type=number decimals=2}\n\
                 :: column {type=number decimals=2 is=\"a * b + a / 7 - round(b, 1)\"}\n| a | b | c |\n|--|--|--|\n",
            );
            for row in 0..n {
                if row % 100 == 99 {
                    let formula = "sum(above) + max(above) - min(above)";
                    body.push_str(&format!("| 297 | | | {{for=a is=\"{formula}\"}}\n"));
                } else {
                    body.push_str("| 3 | 2.25 | 4.88 |\n");
                }
            }
            body + ":::"
        };
        assert_eq!(in_line_with_length(10_000, table, codes), []);
    }
}
