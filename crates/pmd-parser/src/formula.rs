//! The formulas of a table: section 3.5 of `SPEC.md`.
//!
//! A formula is read once into steps for a stack, and the steps are run for
//! each cell the formula is about. Reading is one pass with no backtracking,
//! and running is one pass over the steps.

use std::collections::HashMap;

use crate::number::{MAX_DECIMALS, Number, TooLarge};

/// A formula is at most this many bytes long.
pub(crate) const MAX_LENGTH: usize = 255;
/// Brackets and minus signs nest at most this deep.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aggregate {
    Sum,
    Count,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Number(Number),
    /// The cell of this column, in the row the formula is run for.
    Column(usize),
    /// The cell of this row, in the column the formula is run for.
    Row(usize),
    Cell {
        column: usize,
        row: usize,
    },
    Above(Aggregate),
    Negate,
    Abs,
    Round(u32),
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// What the names in a formula stand for.
pub(crate) struct Names<'a> {
    /// The table's named columns, and whether each holds numbers.
    pub columns: &'a HashMap<&'a str, (usize, bool)>,
    /// The table's named rows.
    pub rows: &'a HashMap<&'a str, usize>,
    /// The formula is a row's: a name alone is a row, and `above` has a meaning.
    pub of_row: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Formula {
    steps: Vec<Step>,
}

/// What a formula reads from a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input {
    Empty,
    Number(Number),
    /// The cell does not hold what its column should, which is reported elsewhere.
    Unreadable,
}

/// Where a formula is run: the cells it can read.
pub(crate) trait Source {
    fn column(&self, column: usize) -> Input;
    fn row(&self, row: usize) -> Input;
    fn cell(&self, column: usize, row: usize) -> Input;
    /// The cells that `above` stands for, from the top.
    fn above(&self) -> impl Iterator<Item = Input>;
}

/// Why a formula has no result to compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    TooLarge,
    Unreadable,
}

impl From<TooLarge> for Stop {
    fn from(_: TooLarge) -> Self {
        Stop::TooLarge
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    depth: usize,
    names: &'a Names<'a>,
    steps: Vec<Step>,
}

impl<'a> Parser<'a> {
    /// The next byte that is not a space, or zero at the end.
    fn peek(&mut self) -> u8 {
        let bytes = self.text.as_bytes();
        while bytes.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        bytes.get(self.at).copied().unwrap_or(0)
    }

    fn unexpected(&mut self) -> String {
        self.peek();
        match self.text[self.at..].chars().next() {
            Some(found) => format!("unexpected `{found}` in the formula"),
            None => "the formula ends too soon".to_string(),
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.peek() != byte {
            return Err(self.unexpected());
        }
        self.at += 1;
        Ok(())
    }

    /// Reads the bytes from here that `keep` accepts.
    fn take(&mut self, keep: impl Fn(u8) -> bool) -> &'a str {
        let start = self.at;
        let bytes = self.text.as_bytes();
        while bytes.get(self.at).is_some_and(|&b| keep(b)) {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    fn name(&mut self) -> Result<&'a str, String> {
        if !self.peek().is_ascii_lowercase() {
            return Err(self.unexpected());
        }
        Ok(self.take(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    }

    /// Terms joined by `+` and `-`.
    fn sum(&mut self) -> Result<(), String> {
        self.product()?;
        loop {
            let step = match self.peek() {
                b'+' => Step::Add,
                b'-' => Step::Subtract,
                _ => return Ok(()),
            };
            self.at += 1;
            self.product()?;
            self.steps.push(step);
        }
    }

    /// Factors joined by `*` and `/`.
    fn product(&mut self) -> Result<(), String> {
        self.factor()?;
        loop {
            let step = match self.peek() {
                b'*' => Step::Multiply,
                b'/' => Step::Divide,
                _ => return Ok(()),
            };
            self.at += 1;
            self.factor()?;
            self.steps.push(step);
        }
    }

    /// Goes one level deeper into brackets or minus signs.
    fn deeper(&mut self) -> Result<(), String> {
        self.at += 1;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "the formula nests more than {MAX_DEPTH} levels deep"
            ));
        }
        Ok(())
    }

    fn factor(&mut self) -> Result<(), String> {
        match self.peek() {
            b'-' => {
                self.deeper()?;
                self.factor()?;
                self.depth -= 1;
                self.steps.push(Step::Negate);
            }
            b'(' => {
                self.deeper()?;
                self.sum()?;
                self.depth -= 1;
                self.expect(b')')?;
            }
            b'0'..=b'9' => {
                let digits = self.take(|b| b.is_ascii_digit() || b == b'.');
                let number = Number::literal(digits).ok_or_else(|| {
                    format!("`{digits}` is not a number of at most 18 digits such as `0.22`")
                })?;
                self.steps.push(Step::Number(number));
            }
            b'a'..=b'z' => {
                let name = self.name()?;
                if self.peek() == b'(' {
                    self.deeper()?;
                    self.function(name)?;
                    self.depth -= 1;
                    self.expect(b')')?;
                } else {
                    self.reference(name)?;
                }
            }
            _ => return Err(self.unexpected()),
        }
        Ok(())
    }

    /// Reads what is between the brackets of the function `name`.
    fn function(&mut self, name: &str) -> Result<(), String> {
        let aggregate = match name {
            "sum" => Some(Aggregate::Sum),
            "count" => Some(Aggregate::Count),
            "min" => Some(Aggregate::Min),
            "max" => Some(Aggregate::Max),
            _ => None,
        };
        match (aggregate, name) {
            (Some(aggregate), _) => {
                if self.name()? != "above" {
                    return Err(format!("`{name}` is written `{name}(above)`"));
                }
                if !self.names.of_row {
                    return Err(format!("`{name}(above)` is for the formula of a row"));
                }
                self.steps.push(Step::Above(aggregate));
            }
            (None, "abs") => {
                self.sum()?;
                self.steps.push(Step::Abs);
            }
            (None, "round") => {
                self.sum()?;
                self.expect(b',')?;
                self.peek();
                let digits = self.take(|b| b.is_ascii_digit());
                let decimals = digits.parse().ok().filter(|n| *n <= MAX_DECIMALS);
                let decimals = decimals.filter(|_| digits.len() == 1).ok_or_else(|| {
                    format!("`round` takes a number of decimals from 0 to {MAX_DECIMALS}")
                })?;
                self.steps.push(Step::Round(decimals));
            }
            (None, _) => return Err(format!("`{name}` is not a function")),
        }
        Ok(())
    }

    /// A cell: `name`, or `column@row`.
    fn reference(&mut self, name: &str) -> Result<(), String> {
        let column = |name: &str| match self.names.columns.get(name) {
            Some((index, true)) => Ok(*index),
            Some((_, false)) => Err(format!("column `{name}` does not hold numbers")),
            None => Err(format!("no column is named `{name}`")),
        };
        let row = |name: &str| {
            let found = self.names.rows.get(name).copied();
            found.ok_or_else(|| format!("no row is named `{name}`"))
        };
        let step = if self.peek() == b'@' {
            let column = column(name)?;
            self.at += 1;
            let name = self.name()?;
            Step::Cell {
                column,
                row: row(name)?,
            }
        } else if self.names.of_row {
            Step::Row(row(name)?)
        } else {
            Step::Column(column(name)?)
        };
        self.steps.push(step);
        Ok(())
    }
}

impl Formula {
    /// Reads a formula. The error says what is wrong with it.
    pub fn parse(text: &str, names: &Names<'_>) -> Result<Formula, String> {
        if text.len() > MAX_LENGTH {
            return Err(format!("a formula is at most {MAX_LENGTH} bytes long"));
        }
        let mut parser = Parser {
            text,
            at: 0,
            depth: 0,
            names,
            steps: Vec::new(),
        };
        parser.sum()?;
        if parser.peek() != 0 || parser.at < text.len() {
            return Err(parser.unexpected());
        }
        Ok(Formula {
            steps: parser.steps,
        })
    }

    /// Runs the formula. `Ok(None)` is a formula with no value: it read an
    /// empty cell, or divided by zero. `stack` is scratch space.
    pub fn value(
        &self,
        source: &impl Source,
        stack: &mut Vec<Option<Number>>,
    ) -> Result<Option<Number>, Stop> {
        fn read(input: Input) -> Result<Option<Number>, Stop> {
            match input {
                Input::Empty => Ok(None),
                Input::Number(number) => Ok(Some(number)),
                Input::Unreadable => Err(Stop::Unreadable),
            }
        }
        stack.clear();
        for step in &self.steps {
            let value = match *step {
                Step::Number(number) => Some(number),
                Step::Column(column) => read(source.column(column))?,
                Step::Row(row) => read(source.row(row))?,
                Step::Cell { column, row } => read(source.cell(column, row))?,
                Step::Above(aggregate) => above(aggregate, source)?,
                Step::Negate => stack.pop().flatten().map(Number::negated),
                Step::Abs => stack.pop().flatten().map(Number::abs),
                Step::Round(decimals) => match stack.pop().flatten() {
                    Some(number) => Some(number.round(decimals)?),
                    None => None,
                },
                Step::Add | Step::Subtract | Step::Multiply | Step::Divide => {
                    let right = stack.pop().flatten();
                    let left = stack.pop().flatten();
                    match (left, right, *step) {
                        (Some(left), Some(right), Step::Add) => Some(left.add(right)?),
                        (Some(left), Some(right), Step::Subtract) => Some(left.sub(right)?),
                        (Some(left), Some(right), Step::Multiply) => Some(left.mul(right)?),
                        (Some(_), Some(right), _) if right.is_zero() => None,
                        (Some(left), Some(right), _) => Some(left.div(right)?),
                        _ => None,
                    }
                }
            };
            stack.push(value);
        }
        Ok(stack.pop().flatten())
    }
}

/// An aggregate of the numbers above. Empty cells are left out.
fn above(aggregate: Aggregate, source: &impl Source) -> Result<Option<Number>, Stop> {
    let mut count = 0i64;
    let mut found: Option<Number> = None;
    for input in source.above() {
        let number = match input {
            Input::Empty => continue,
            Input::Number(number) => number,
            Input::Unreadable => return Err(Stop::Unreadable),
        };
        count += 1;
        found = Some(match (found, aggregate) {
            (None, _) => number,
            (Some(sum), Aggregate::Sum) => sum.add(number)?,
            (Some(least), Aggregate::Min) if number.less_than(least) => number,
            (Some(most), Aggregate::Max) if most.less_than(number) => number,
            (Some(kept), _) => kept,
        });
    }
    Ok(match aggregate {
        Aggregate::Sum => Some(found.unwrap_or(Number::ZERO)),
        Aggregate::Count => Some(Number::whole(count)),
        Aggregate::Min | Aggregate::Max => found,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Columns `a`, `b` and `c` of numbers and `label` of text, and rows
    /// `first` and `last`.
    struct Sheet {
        cells: [[Input; 3]; 2],
        above: Vec<Input>,
    }

    impl Source for Sheet {
        fn column(&self, column: usize) -> Input {
            self.cells[0][column]
        }
        fn row(&self, row: usize) -> Input {
            self.cells[row][0]
        }
        fn cell(&self, column: usize, row: usize) -> Input {
            self.cells[row][column]
        }
        fn above(&self) -> impl Iterator<Item = Input> {
            self.above.iter().copied()
        }
    }

    fn number(text: &str) -> Number {
        match text.strip_prefix('-') {
            Some(digits) => Number::literal(digits).unwrap().negated(),
            None => Number::literal(text).unwrap(),
        }
    }

    fn sheet(cells: [[&str; 3]; 2], above: &[&str]) -> Sheet {
        let input = |text: &str| match text {
            "" => Input::Empty,
            "?" => Input::Unreadable,
            _ => Input::Number(number(text)),
        };
        Sheet {
            cells: cells.map(|row| row.map(input)),
            above: above.iter().map(|text| input(text)).collect(),
        }
    }

    fn parse(text: &str, of_row: bool) -> Result<Formula, String> {
        let columns = HashMap::from([
            ("a", (0, true)),
            ("b", (1, true)),
            ("c", (2, true)),
            ("label", (3, false)),
        ]);
        let rows = HashMap::from([("first", 0), ("last", 1)]);
        let names = Names {
            columns: &columns,
            rows: &rows,
            of_row,
        };
        Formula::parse(text, &names)
    }

    /// The value of a column's formula in the first row, to four decimals.
    fn column(text: &str, cells: [[&str; 3]; 2]) -> Result<Option<String>, Stop> {
        let formula = parse(text, false).unwrap();
        let value = formula.value(&sheet(cells, &[]), &mut Vec::new())?;
        Ok(value.map(|number| number.write(4).unwrap()))
    }

    const CELLS: [[&str; 3]; 2] = [["12", "4.50", "0"], ["7", "", "?"]];

    fn value(text: &str) -> String {
        column(text, CELLS).unwrap().unwrap()
    }

    #[test]
    fn arithmetic_follows_the_usual_order() {
        assert_eq!(value("a * b"), "54.0000");
        assert_eq!(value("a + b * 2"), "21.0000");
        assert_eq!(value("(a + b) * 2"), "33.0000");
        assert_eq!(value("a - b - 1"), "6.5000");
        assert_eq!(value("a / 8 / 3"), "0.5000");
        assert_eq!(value("a/b*b"), "12.0000");
        assert_eq!(value("-a + 2"), "-10.0000");
        assert_eq!(value("a - -b"), "16.5000");
        assert_eq!(value("--a"), "12.0000");
        assert_eq!(value("2 * -(a + 1)"), "-26.0000");
        assert_eq!(value("  1/3 "), "0.3333");
        assert_eq!(value("1 / 3 * 3"), "1.0000");
        assert_eq!(value("abs(b - a)"), "7.5000");
        assert_eq!(value("round(b * 0.33, 2)"), "1.4900");
        assert_eq!(value("round(a / 8, 0) + round(-a / 8, 0)"), "0.0000");
        assert_eq!(value("a@last + a@first"), "19.0000");
    }

    #[test]
    fn a_formula_that_reads_an_empty_cell_or_divides_by_zero_has_no_value() {
        assert_eq!(column("a / c", CELLS), Ok(None));
        assert_eq!(column("a + b@last", CELLS), Ok(None));
        assert_eq!(column("abs(-round(b@last, 2)) * 0", CELLS), Ok(None));
        assert_eq!(column("a + c@last", CELLS), Err(Stop::Unreadable));
        let large = [["999999999999999999", "2", ""], ["", "", ""]];
        assert_eq!(column("a * b", large), Err(Stop::TooLarge));
        assert_eq!(column("a * b / b", large), Err(Stop::TooLarge));
    }

    #[test]
    fn a_row_reads_other_rows_and_the_numbers_above_it() {
        let run = |text: &str, above: &[&str]| {
            let formula = parse(text, true).unwrap();
            let value = formula.value(&sheet(CELLS, above), &mut Vec::new());
            value.map(|value| value.map(|number| number.write(2).unwrap()))
        };
        assert_eq!(run("first - last", &[]), Ok(Some("5.00".into())));
        assert_eq!(run("b@first * first", &[]), Ok(Some("54.00".into())));
        let above = ["1.50", "", "-4", "2.25"];
        assert_eq!(run("sum(above)", &above), Ok(Some("-0.25".into())));
        assert_eq!(run("count(above)", &above), Ok(Some("3.00".into())));
        assert_eq!(run("min(above)", &above), Ok(Some("-4.00".into())));
        assert_eq!(run("max(above)", &above), Ok(Some("2.25".into())));
        assert_eq!(
            run("sum(above) / count(above)", &above),
            Ok(Some("-0.08".into()))
        );
        // With nothing above, a sum is zero and a least number is missing.
        assert_eq!(
            run("sum(above) + count(above)", &[""]),
            Ok(Some("0.00".into()))
        );
        assert_eq!(run("min(above)", &[]), Ok(None));
        assert_eq!(run("sum(above) / count(above)", &[]), Ok(None));
        assert_eq!(run("sum(above)", &["1", "?"]), Err(Stop::Unreadable));
    }

    #[test]
    fn what_is_not_a_formula_is_refused() {
        for (text, of_row) in [
            ("", false),
            ("   ", false),
            ("a +", false),
            ("a b", false),
            ("a ** b", false),
            ("(a + b", false),
            ("a + b)", false),
            ("a ^ 2", false),
            ("A", false),
            ("a + é", false),
            ("1.", false),
            ("1.2.3", false),
            (".5", false),
            ("1234567890123456789", false),
            ("x", false),
            ("label", false),
            ("label@first", false),
            ("a@nowhere", false),
            ("a@", false),
            ("first", false),
            ("a", true),
            ("sum(above)", false),
            ("sum(a)", true),
            ("sum()", true),
            ("sum above", true),
            ("round(a)", false),
            ("round(a, 10)", false),
            ("round(a, 02)", false),
            ("round(a, b)", false),
            ("abs()", false),
            ("abs(a, b)", false),
            ("sqrt(a)", false),
            ("if(a, b, c)", false),
        ] {
            assert!(parse(text, of_row).is_err(), "{text}");
        }
        assert_eq!(
            parse("a + $", false).unwrap_err(),
            "unexpected `$` in the formula"
        );
        assert_eq!(
            parse("a +", false).unwrap_err(),
            "the formula ends too soon"
        );
    }

    #[test]
    fn length_and_depth_are_limited() {
        let deep = format!("{}a{}", "(".repeat(32), ")".repeat(32));
        assert!(parse(&deep, false).is_ok());
        let deeper = format!("{}a{}", "(".repeat(33), ")".repeat(33));
        assert!(parse(&deeper, false).is_err());
        assert!(parse(&format!("{}a", "-".repeat(40)), false).is_err());
        let long = format!("a{}", " + a".repeat(63));
        assert_eq!(long.len(), 253);
        assert!(parse(&long, false).is_ok());
        assert!(parse(&format!("{long} + a"), false).is_err());
    }
}
