//! The formulas of a table: section 3.5 of `SPEC.md`.
//!
//! A formula is read once into steps for a stack, and the steps are run for
//! each cell the formula is about. Reading is one pass with no backtracking,
//! and running is one pass over the steps.

use std::collections::HashMap;

use crate::number::{MAX_DECIMALS, Number, Sum, TooLarge};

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
    let mut sum = Sum::default();
    let mut found: Option<Number> = None;
    for input in source.above() {
        let number = match input {
            Input::Empty => continue,
            Input::Number(number) => number,
            Input::Unreadable => return Err(Stop::Unreadable),
        };
        match aggregate {
            Aggregate::Sum => sum.add(number),
            Aggregate::Count => count += 1,
            Aggregate::Min if found.is_some_and(|least| !number.less_than(least)) => {}
            Aggregate::Max if found.is_some_and(|most| !most.less_than(number)) => {}
            Aggregate::Min | Aggregate::Max => found = Some(number),
        }
    }
    Ok(match aggregate {
        Aggregate::Sum => Some(sum.total()?),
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
    fn a_sum_is_one_value() {
        let run = |text: &str, above: &[&str]| {
            let formula = parse(text, true).unwrap();
            let value = formula.value(&sheet(CELLS, above), &mut Vec::new());
            value.map(|value| value.map(|number| number.write(0).unwrap()))
        };
        let large = "999999999999999999";
        let mut above = [large, "1", "-999999999999999999"];
        // What the cells come to on the way may be too large, in any order.
        assert_eq!(run("sum(above)", &above), Ok(Some("1".into())));
        above.reverse();
        assert_eq!(run("sum(above)", &above), Ok(Some("1".into())));
        assert_eq!(run("sum(above)", &above[1..]), Err(Stop::TooLarge));
        // The other values in the middle of a formula may not.
        let formula = "999999999999999999 + 1 - 999999999999999999";
        assert_eq!(run(formula, &[]), Err(Stop::TooLarge));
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

    // What follows checks formulas that are made up, thousands at a time,
    // and not chosen by hand. The numbers of `Fraction` are worked out apart
    // from `Number`, by section 3.5 of `SPEC.md` alone.

    /// Numbers to pick from, one after another, the same on every run.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides as u64) as usize
        }

        fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
            from[self.roll(from.len())]
        }
    }

    /// A formula as a tree.
    #[derive(Debug, Clone)]
    enum Expr {
        Literal(&'static str),
        /// A cell: the name that the formula writes, and its row and column.
        Cell(&'static str, usize, usize),
        Above(Aggregate),
        Negate(Box<Expr>),
        Abs(Box<Expr>),
        Round(Box<Expr>, u32),
        /// `+`, `-`, `*` or `/`.
        Binary(char, Box<Expr>, Box<Expr>),
    }

    const LITERALS: &[&str] = &[
        "0",
        "1",
        "2",
        "3",
        "7",
        "10",
        "0.5",
        "0.125",
        "0.005",
        "2.675",
        "0.22",
        "100",
        "1000000000",
        "0.000000001",
        "123456789.123456789",
        "999999999999999999",
    ];

    /// What a cell of the made-up sheet holds: nothing, a number, or `?`
    /// for a cell that cannot be read.
    const HELD: &[&str] = &[
        "",
        "?",
        "0",
        "1",
        "2",
        "-3",
        "7",
        "12",
        "0.5",
        "-0.25",
        "4.50",
        "0.125",
        "1.005",
        "33.333",
        "0.000000001",
        "-123456789.123456789",
        "1000000000",
        "999999999999999999",
        "-999999999999999999",
    ];

    impl Dice {
        fn expr(&mut self, depth: usize, of_row: bool) -> Expr {
            if depth == 0 || self.roll(4) == 0 {
                return match (self.roll(6), of_row) {
                    (0 | 1, _) => Expr::Literal(self.pick(LITERALS)),
                    (2, true) => Expr::Above(
                        [
                            Aggregate::Sum,
                            Aggregate::Count,
                            Aggregate::Min,
                            Aggregate::Max,
                        ][self.roll(4)],
                    ),
                    // A name alone is a column in a column's formula, and a
                    // row in a row's.
                    (3 | 4, false) => {
                        let column = self.roll(3);
                        Expr::Cell(["a", "b", "c"][column], 0, column)
                    }
                    (3 | 4, true) => {
                        let row = self.roll(2);
                        Expr::Cell(["first", "last"][row], row, 0)
                    }
                    _ => {
                        let (row, column) = (self.roll(2), self.roll(3));
                        let names = [
                            ["a@first", "b@first", "c@first"],
                            ["a@last", "b@last", "c@last"],
                        ];
                        Expr::Cell(names[row][column], row, column)
                    }
                };
            }
            let inner = |dice: &mut Dice| Box::new(dice.expr(depth - 1, of_row));
            match self.roll(10) {
                0 => Expr::Negate(inner(self)),
                1 => Expr::Abs(inner(self)),
                2 => Expr::Round(inner(self), self.roll(10) as u32),
                _ => {
                    let sign = ['+', '-', '*', '/'][self.roll(4)];
                    Expr::Binary(sign, inner(self), inner(self))
                }
            }
        }

        /// Spaces, or none, where the grammar lets them stand.
        fn gap(&mut self) -> &'static str {
            ["", "", " ", "  "][self.roll(4)]
        }

        /// The formula as text that is read as this tree and no other.
        /// `tight` is how tightly what is around it binds: 1 for a sum, 2
        /// for a product, 3 for a minus sign.
        fn written(&mut self, expr: &Expr, tight: u8) -> String {
            let own = match expr {
                Expr::Binary('+' | '-', ..) => 1,
                Expr::Binary(..) => 2,
                Expr::Negate(_) => 3,
                _ => 4,
            };
            let text = match expr {
                Expr::Literal(text) | Expr::Cell(text, ..) => text.to_string(),
                Expr::Above(aggregate) => {
                    let name = match aggregate {
                        Aggregate::Sum => "sum",
                        Aggregate::Count => "count",
                        Aggregate::Min => "min",
                        Aggregate::Max => "max",
                    };
                    format!("{name}({}above{})", self.gap(), self.gap())
                }
                Expr::Negate(inner) => format!("-{}{}", self.gap(), self.written(inner, 3)),
                Expr::Abs(inner) => {
                    format!(
                        "abs({}{}{})",
                        self.gap(),
                        self.written(inner, 0),
                        self.gap()
                    )
                }
                Expr::Round(inner, decimals) => format!(
                    "round({}{}{},{}{decimals}{})",
                    self.gap(),
                    self.written(inner, 0),
                    self.gap(),
                    self.gap(),
                    self.gap()
                ),
                // The right side of two that bind alike is in brackets, so
                // that `a - (b - c)` is not read as `a - b - c`.
                Expr::Binary(sign, left, right) => format!(
                    "{}{}{sign}{}{}",
                    self.written(left, own),
                    self.gap(),
                    self.gap(),
                    self.written(right, own + 1)
                ),
            };
            if own < tight || self.roll(8) == 0 {
                format!("({}{text}{})", self.gap(), self.gap())
            } else {
                text
            }
        }
    }

    /// A fraction in lowest terms, with its sign on top.
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Fraction {
        top: i128,
        bottom: i128,
    }

    const TEN_18: i128 = 1_000_000_000_000_000_000;
    const TEN_9: i128 = 1_000_000_000;

    /// `top / bottom`, if both of its parts are below ten to the eighteenth
    /// in lowest terms. `bottom` is not zero.
    fn fraction(top: i128, bottom: i128) -> Result<Fraction, Stop> {
        let (mut shared, mut rest) = (top.abs(), bottom.abs());
        while rest != 0 {
            (shared, rest) = (rest, shared % rest);
        }
        let sign = if (top < 0) == (bottom < 0) { 1 } else { -1 };
        let (top, bottom) = (sign * (top.abs() / shared), bottom.abs() / shared);
        if top.abs() >= TEN_18 || bottom >= TEN_18 {
            return Err(Stop::TooLarge);
        }
        Ok(Fraction { top, bottom })
    }

    /// The fraction that digits with a point, and a minus sign or none, say.
    fn said(text: &str) -> Fraction {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        let after = text.split_once('.').map_or(0, |(_, after)| after.len());
        let top: i128 = digits.parse().unwrap();
        let top = if text.starts_with('-') { -top } else { top };
        fraction(top, 10i128.pow(after as u32)).unwrap()
    }

    /// The fraction times ten to the `decimals`, as the nearest whole
    /// number: half goes away from zero.
    fn nearest(value: Fraction, decimals: u32) -> i128 {
        let scaled = value.top.abs() * 10i128.pow(decimals);
        let whole = (2 * scaled + value.bottom) / (2 * value.bottom);
        if value.top < 0 { -whole } else { whole }
    }

    /// The fraction as a cell writes it, with `decimals` digits after the
    /// point, if that is at most eighteen digits.
    fn shown(value: Fraction, decimals: u32) -> Result<String, Stop> {
        let whole = nearest(value, decimals);
        let mut digits = whole.abs().to_string();
        while digits.len() <= decimals as usize {
            digits.insert(0, '0');
        }
        if digits.len() > 18 {
            return Err(Stop::TooLarge);
        }
        if decimals > 0 {
            digits.insert(digits.len() - decimals as usize, '.');
        }
        Ok(if whole < 0 {
            format!("-{digits}")
        } else {
            digits
        })
    }

    /// What a cell gives: nothing if it is empty.
    fn held(text: &str) -> Result<Option<Fraction>, Stop> {
        match text {
            "" => Ok(None),
            "?" => Err(Stop::Unreadable),
            _ => Ok(Some(said(text))),
        }
    }

    /// The value of the tree by section 3.5, worked out with `Fraction`.
    fn worked_out(
        expr: &Expr,
        cells: &[[&str; 3]; 2],
        above: &[&str],
    ) -> Result<Option<Fraction>, Stop> {
        let value = |inner: &Expr| worked_out(inner, cells, above);
        Ok(match expr {
            Expr::Literal(text) => Some(said(text)),
            Expr::Cell(_, row, column) => held(cells[*row][*column])?,
            Expr::Above(aggregate) => {
                let mut numbers = Vec::new();
                for text in above {
                    numbers.extend(held(text)?);
                }
                let less = |a: &Fraction, b: &Fraction| a.top * b.bottom < b.top * a.bottom;
                let best = |wanted: bool| {
                    let mut best: Option<Fraction> = None;
                    for number in &numbers {
                        if best.is_none_or(|best| less(number, &best) == wanted && *number != best)
                        {
                            best = Some(*number);
                        }
                    }
                    best
                };
                match aggregate {
                    Aggregate::Sum => {
                        // No cell has more than nine decimals.
                        let parts = |number: &Fraction| number.top * (TEN_9 / number.bottom);
                        Some(fraction(numbers.iter().map(parts).sum(), TEN_9)?)
                    }
                    Aggregate::Count => Some(fraction(numbers.len() as i128, 1)?),
                    Aggregate::Min => best(true),
                    Aggregate::Max => best(false),
                }
            }
            Expr::Negate(inner) => value(inner)?.map(|number| Fraction {
                top: -number.top,
                ..number
            }),
            Expr::Abs(inner) => value(inner)?.map(|number| Fraction {
                top: number.top.abs(),
                ..number
            }),
            Expr::Round(inner, decimals) => match value(inner)? {
                Some(number) => Some(fraction(nearest(number, *decimals), 10i128.pow(*decimals))?),
                None => None,
            },
            Expr::Binary(sign, left, right) => {
                let (left, right) = (value(left)?, value(right)?);
                let (Some(left), Some(right)) = (left, right) else {
                    return Ok(None);
                };
                match sign {
                    '+' => Some(fraction(
                        left.top * right.bottom + right.top * left.bottom,
                        left.bottom * right.bottom,
                    )?),
                    '-' => Some(fraction(
                        left.top * right.bottom - right.top * left.bottom,
                        left.bottom * right.bottom,
                    )?),
                    '*' => Some(fraction(left.top * right.top, left.bottom * right.bottom)?),
                    _ if right.top == 0 => None,
                    _ => Some(fraction(left.top * right.bottom, left.bottom * right.top)?),
                }
            }
        })
    }

    #[test]
    fn any_formula_gives_what_the_specification_says() {
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        let (mut numbers, mut nothing, mut large, mut unread) = (0, 0, 0, 0);
        for round in 0..20_000 {
            let of_row = dice.roll(2) == 0;
            let expr = dice.expr(4, of_row);
            let text = dice.written(&expr, 0);
            if text.len() > MAX_LENGTH {
                continue;
            }
            let mut cells = [[""; 3]; 2];
            for cell in cells.iter_mut().flatten() {
                // Most cells hold a number, so that most formulas have a value.
                *cell = match dice.roll(12) {
                    0 => "",
                    1 => "?",
                    _ => HELD[2 + dice.roll(HELD.len() - 2)],
                };
            }
            let above: Vec<&str> = (0..dice.roll(5)).map(|_| dice.pick(HELD)).collect();
            let decimals = dice.roll(10) as u32;

            let formula = parse(&text, of_row)
                .unwrap_or_else(|error| panic!("round {round}: `{text}`: {error}"));
            let given = formula
                .value(&sheet(cells, &above), &mut Vec::new())
                .and_then(|value| match value {
                    Some(number) => Ok(Some(number.write(decimals)?)),
                    None => Ok(None),
                });
            let expected = worked_out(&expr, &cells, &above).and_then(|value| match value {
                Some(number) => Ok(Some(shown(number, decimals)?)),
                None => Ok(None),
            });
            assert_eq!(
                given, expected,
                "round {round}: `{text}` to {decimals} decimals, with {cells:?} and {above:?} above"
            );
            match given {
                Ok(Some(_)) => numbers += 1,
                Ok(None) => nothing += 1,
                Err(Stop::TooLarge) => large += 1,
                Err(Stop::Unreadable) => unread += 1,
            }
        }
        // Every kind of outcome is met often.
        let met = (numbers, nothing, large, unread);
        assert!(
            numbers > 4000 && nothing > 1000 && large > 500 && unread > 500,
            "{met:?}"
        );
    }

    #[test]
    fn any_text_is_a_formula_or_is_refused() {
        const PIECES: &[&str] = &[
            "a",
            "b",
            "c",
            "label",
            "first",
            "last",
            "nowhere",
            "above",
            "sum",
            "count",
            "min",
            "max",
            "abs",
            "round",
            "(",
            "(",
            ")",
            ")",
            ",",
            "@",
            "+",
            "-",
            "*",
            "/",
            " ",
            "  ",
            "\t",
            "0",
            "1",
            "12",
            "4.50",
            ".",
            "1.",
            "999999999999999999",
            "9999999999999999999",
            "é",
            "$",
            "A",
            "_",
            "x",
        ];
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
        let mut read = 0;
        for _ in 0..40_000 {
            let text: String = (0..dice.roll(12)).map(|_| dice.pick(PIECES)).collect();
            for of_row in [false, true] {
                let Ok(formula) = parse(&text, of_row) else {
                    continue;
                };
                read += 1;
                // Whatever it gives, working it out comes to an end.
                let _ = formula.value(&sheet(CELLS, &["1", "", "?"]), &mut Vec::new());
            }
        }
        assert!(read > 1000, "{read}");
    }
}
