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
struct TooLarge;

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

    pub fn negated(self) -> Number {
        Number {
            num: -self.num,
            den: self.den,
        }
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
        assert_eq!(Number::cell("0", 0), Some(n("0")));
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
}
