//! Exact numbers for the cells and formulas of a table: section 3.5 of `SPEC.md`.

/// A numerator or a denominator is below this: ten to the eighteenth.
const LIMIT: i128 = 1_000_000_000_000_000_000;

/// The most digits a number has when written, and the most after its point.
pub(crate) const MAX_DIGITS: usize = 18;
pub(crate) const MAX_DECIMALS: u32 = 9;

/// A fraction in lowest terms. The denominator is positive, and both parts
/// are below ten to the eighteenth, so no step of the arithmetic here can
/// overflow an `i128`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Number {
    num: i128,
    den: i128,
}

/// A number whose numerator or denominator would be too large.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TooLarge;

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The greatest common divisor of two numbers below ten to the thirty-seventh.
fn gcd_wide(mut a: u128, mut b: u128) -> u128 {
    // The wide steps are few: after the first, both fit in 64 bits or soon do.
    while b != 0 {
        if let (Ok(small_a), Ok(small_b)) = (u64::try_from(a), u64::try_from(b)) {
            return u128::from(gcd(small_a, small_b));
        }
        (a, b) = (b, a % b);
    }
    a
}

fn ten_to(exponent: u32) -> i128 {
    10i128.pow(exponent)
}

impl Number {
    /// `num / den` in lowest terms. `den` is not zero.
    fn new(num: i128, den: i128) -> Result<Number, TooLarge> {
        let divisor = gcd_wide(num.unsigned_abs(), den.unsigned_abs()) as i128;
        let sign = if den < 0 { -1 } else { 1 };
        let (num, den) = (sign * num / divisor, sign * den / divisor);
        if num.abs() >= LIMIT || den >= LIMIT {
            return Err(TooLarge);
        }
        Ok(Number { num, den })
    }

    pub fn whole(value: i64) -> Number {
        Number {
            num: i128::from(value),
            den: 1,
        }
    }

    /// Reads digits with an optional point and more digits, as a formula
    /// writes a number. There is no sign.
    pub fn literal(text: &str) -> Option<Number> {
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let valid = digits(whole) && (digits(fraction) || !text.contains('.'));
        if !valid || whole.len() + fraction.len() > MAX_DIGITS {
            return None;
        }
        let coefficient: i128 = format!("{whole}{fraction}").parse().ok()?;
        Number::new(coefficient, ten_to(fraction.len() as u32)).ok()
    }

    /// Reads a cell's number: section 3.5's one way of writing it, with
    /// exactly `decimals` digits after the point.
    pub fn cell(text: &str, decimals: u32) -> Option<Number> {
        let digits = text.strip_prefix('-').unwrap_or(text);
        let (whole, fraction) = match decimals {
            0 => (digits, ""),
            _ => digits.split_once('.')?,
        };
        let plain = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
        let valid = !whole.is_empty()
            && plain(whole)
            && plain(fraction)
            && fraction.len() == decimals as usize
            && (whole == "0" || !whole.starts_with('0'))
            && whole.len() + fraction.len() <= MAX_DIGITS;
        let number = Number::literal(digits).filter(|_| valid)?;
        match text.starts_with('-') {
            // Zero has no sign.
            true if number.num == 0 => None,
            true => Some(number.negated()),
            false => Some(number),
        }
    }

    pub fn is_zero(self) -> bool {
        self.num == 0
    }

    pub fn negated(self) -> Number {
        Number {
            num: -self.num,
            den: self.den,
        }
    }

    pub fn abs(self) -> Number {
        Number {
            num: self.num.abs(),
            den: self.den,
        }
    }

    pub fn add(self, other: Number) -> Result<Number, TooLarge> {
        Number::new(
            self.num * other.den + other.num * self.den,
            self.den * other.den,
        )
    }

    pub fn sub(self, other: Number) -> Result<Number, TooLarge> {
        self.add(other.negated())
    }

    pub fn mul(self, other: Number) -> Result<Number, TooLarge> {
        Number::new(self.num * other.num, self.den * other.den)
    }

    /// `other` is not zero.
    pub fn div(self, other: Number) -> Result<Number, TooLarge> {
        Number::new(self.num * other.den, self.den * other.num)
    }

    pub fn less_than(self, other: Number) -> bool {
        self.num * other.den < other.num * self.den
    }

    /// The nearest number with `decimals` digits after the point. A number
    /// half way between two goes to the one further from zero.
    pub fn round(self, decimals: u32) -> Result<Number, TooLarge> {
        Number::new(self.coefficient(decimals), ten_to(decimals))
    }

    /// The rounded number times ten to the `decimals`, which is whole.
    fn coefficient(self, decimals: u32) -> i128 {
        let scaled = self.num.abs() * ten_to(decimals);
        let (quotient, rest) = (scaled / self.den, scaled % self.den);
        let rounded = quotient + i128::from(2 * rest >= self.den);
        if self.num < 0 { -rounded } else { rounded }
    }

    /// Writes the number as a cell holds it, rounded to `decimals` digits
    /// after the point. Fails if that takes more digits than a cell may have.
    pub fn write(self, decimals: u32) -> Result<String, TooLarge> {
        let coefficient = self.coefficient(decimals);
        let digits = format!(
            "{:0width$}",
            coefficient.abs(),
            width = decimals as usize + 1
        );
        if digits.len() > MAX_DIGITS {
            return Err(TooLarge);
        }
        let (whole, fraction) = digits.split_at(digits.len() - decimals as usize);
        let sign = if coefficient < 0 { "-" } else { "" };
        let point = if decimals > 0 { "." } else { "" };
        Ok(format!("{sign}{whole}{point}{fraction}"))
    }
}

/// What the cells of a column add up to. Only the total is held to the limit
/// of a `Number`, not what it comes to on the way.
///
/// It is counted in the smallest parts that a cell can write. A cell is less
/// than ten to the twenty-seventh of them, so an `i128` has room for more
/// cells than a file can hold.
#[derive(Debug, Default)]
pub(crate) struct Sum(i128);

impl Sum {
    /// Adds the number of a cell.
    pub fn add(&mut self, cell: Number) {
        debug_assert_eq!(ten_to(MAX_DECIMALS) % cell.den, 0);
        self.0 += cell.num * (ten_to(MAX_DECIMALS) / cell.den);
    }

    pub fn total(self) -> Result<Number, TooLarge> {
        Number::new(self.0, ten_to(MAX_DECIMALS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(text: &str) -> Number {
        let (sign, digits) = match text.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, text),
        };
        let number = Number::literal(digits).unwrap();
        if sign { number.negated() } else { number }
    }

    #[test]
    fn a_cell_has_one_way_of_writing_each_number() {
        assert_eq!(Number::cell("1238.00", 2), Some(n("1238")));
        assert_eq!(Number::cell("-0.05", 2), Some(n("-0.05")));
        assert_eq!(Number::cell("0", 0), Some(Number::whole(0)));
        assert_eq!(Number::cell("12", 0), Some(n("12")));
        for (text, decimals) in [
            ("1238", 2),
            ("1238.0", 2),
            ("1238.000", 2),
            ("12.", 0),
            ("12.0", 0),
            ("012", 0),
            ("00.50", 2),
            (".50", 2),
            ("+1.50", 2),
            ("-0.00", 2),
            ("-0", 0),
            ("1,5", 1),
            ("1e3", 0),
            ("", 0),
            ("-", 0),
            ("1 000", 0),
            ("١٢", 0),
        ] {
            assert_eq!(Number::cell(text, decimals), None, "{text}");
        }
        // Eighteen digits in all.
        assert!(Number::cell("999999999999999999", 0).is_some());
        assert!(Number::cell("1000000000000000000", 0).is_none());
        assert!(Number::cell("999999999.999999999", 9).is_some());
        assert!(Number::cell("9999999999.999999999", 9).is_none());
    }

    #[test]
    fn arithmetic_is_exact() {
        let third = Number::whole(1).div(Number::whole(3)).unwrap();
        assert_eq!(third.mul(Number::whole(3)), Ok(Number::whole(1)));
        let sum = n("0.1").add(n("0.2")).unwrap();
        assert_eq!(sum, n("0.3"));
        assert_eq!(sum.sub(n("0.3")), Ok(Number::whole(0)));
        assert_eq!(n("4.50").mul(n("12")), Ok(n("54")));
        assert_eq!(n("1").div(n("-4")), Ok(n("-0.25")));
        assert!(n("-0.25").less_than(n("0.1")));
        assert!(!n("0.1").less_than(n("0.10")));
        assert_eq!(n("-2.5").abs(), n("2.5"));
    }

    #[test]
    fn a_sum_is_held_to_the_limit_once_it_is_whole() {
        let total = |cells: &[&str]| {
            let mut sum = Sum::default();
            for cell in cells {
                sum.add(n(cell));
            }
            sum.total()
        };
        let large = "999999999999999999";
        assert_eq!(total(&[]), Ok(Number::whole(0)));
        assert_eq!(total(&["0.1", "0.2", "-0.000000001"]), Ok(n("0.299999999")));
        assert_eq!(total(&[large, "1"]), Err(TooLarge));
        assert_eq!(total(&[large, "1", "-1"]), Ok(n(large)));
        // In parts of ten to the ninth, this numerator is too large.
        assert_eq!(
            total(&["999999999", "0.999999999"]),
            Ok(n("999999999.999999999"))
        );
        assert_eq!(total(&["1000000000", "0.000000001"]), Err(TooLarge));
    }

    #[test]
    fn rounding_sends_a_half_away_from_zero() {
        let written = |text: &str, decimals: u32| n(text).write(decimals).unwrap();
        assert_eq!(written("2.5", 0), "3");
        assert_eq!(written("-2.5", 0), "-3");
        assert_eq!(written("2.15", 1), "2.2");
        assert_eq!(written("-1.475", 2), "-1.48");
        assert_eq!(written("1.004", 2), "1.00");
        assert_eq!(written("-0.004", 2), "0.00");
        assert_eq!(written("0.5", 3), "0.500");
        assert_eq!(written("12", 2), "12.00");
        let third = Number::whole(1).div(Number::whole(3)).unwrap();
        assert_eq!(third.write(4).unwrap(), "0.3333");
        assert_eq!(third.round(2), Ok(n("0.33")));
        assert_eq!(n("0.125").round(2), Ok(n("0.13")));
    }

    #[test]
    fn a_number_that_grows_too_large_is_an_error() {
        let large = n("999999999999999999");
        assert_eq!(large.add(Number::whole(1)), Err(TooLarge));
        assert_eq!(large.mul(Number::whole(2)), Err(TooLarge));
        assert_eq!(large.sub(Number::whole(1)), Ok(n("999999999999999998")));
        // A denominator counts as well.
        let small = n("0.000001");
        assert_eq!(small.mul(small), Ok(n("0.000000000001")));
        assert_eq!(small.mul(small).unwrap().mul(small), Err(TooLarge));
        // Lowest terms are what is measured, so this fits.
        assert_eq!(large.mul(n("0.5")).unwrap().mul(n("2")), Ok(large));
        // Writing can run out of digits where the fraction did not.
        assert_eq!(large.write(1), Err(TooLarge));
        assert_eq!(n("99999999.5").write(9).unwrap(), "99999999.500000000");
        assert_eq!(n("999999999.5").write(9).unwrap(), "999999999.500000000");
        assert_eq!(n("9999999999.5").write(9), Err(TooLarge));
    }
}
