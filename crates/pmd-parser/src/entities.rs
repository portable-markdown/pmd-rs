//! Characters written by name or by number, as `&copy;`, `&#169;` and
//! `&#xA9;` are: section 3.3 of `SPEC.md`.

use std::cmp::Ordering;

/// The named characters of HTML, those whose name ends with a semicolon: on
/// each line a name, then the code points that it stands for in hexadecimal.
/// The lines are in the order of the bytes of the names.
///
/// From the HTML Standard, <https://html.spec.whatwg.org/multipage/named-characters.html>,
/// copyright © WHATWG (Apple, Google, Mozilla, Microsoft), under the Creative
/// Commons Attribution 4.0 International License.
const NAMES: &str = include_str!("entities.txt");

/// The longest name has this many characters.
const LONGEST: usize = 31;

/// The character reference that `s` starts with, where `s` starts with `&`:
/// the text that it stands for, and its length in bytes.
pub(crate) fn reference(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.get(1) == Some(&b'#') {
        // One to seven digits, or an `x` and one to six hexadecimal digits.
        let (start, radix, most) = match b.get(2) {
            Some(b'x' | b'X') => (3, 16, 6),
            _ => (2, 10, 7),
        };
        let digits = b[start.min(b.len())..]
            .iter()
            .take(most + 1)
            .take_while(|c| char::from(**c).is_digit(radix))
            .count();
        let end = start + digits;
        if digits == 0 || digits > most || b.get(end) != Some(&b';') {
            return None;
        }
        let code = u32::from_str_radix(&s[start..end], radix).ok()?;
        // What is no character, and the character zero, are U+FFFD.
        let ch = char::from_u32(code)
            .filter(|ch| *ch != '\0')
            .unwrap_or(char::REPLACEMENT_CHARACTER);
        return Some((ch.to_string(), end + 1));
    }
    let name = b[1.min(b.len())..]
        .iter()
        .take(LONGEST + 1)
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    if name == 0 || b.get(1 + name) != Some(&b';') {
        return None;
    }
    named(&s[1..1 + name]).map(|text| (text, name + 2))
}

/// What the name stands for, if it is the name of a character.
fn named(name: &str) -> Option<String> {
    let all = NAMES.as_bytes();
    // Both are starts of lines.
    let (mut low, mut high) = (0, all.len());
    while low < high {
        let middle = low + (high - low) / 2;
        let start = all[..middle]
            .iter()
            .rposition(|&c| c == b'\n')
            .map_or(0, |at| at + 1);
        let end = start + all[start..].iter().position(|&c| c == b'\n')?;
        let (key, codes) = NAMES[start..end].split_once(' ')?;
        match key.cmp(name) {
            Ordering::Less => low = end + 1,
            Ordering::Greater => high = start,
            Ordering::Equal => {
                let ch = |code| u32::from_str_radix(code, 16).ok().and_then(char::from_u32);
                return codes.split(' ').map(ch).collect();
            }
        }
    }
    None
}

/// `s` with each character reference, such as `&amp;`, replaced by what it
/// stands for. A backslash is a character like any other, as it is in an
/// address between `<` and `>`.
pub fn decode_references(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let (text, len) = reference(rest).unwrap_or_else(|| ("&".to_string(), 1));
        out.push_str(&text);
        rest = &rest[len..];
    }
    out.push_str(rest);
    out
}

/// `s` with each backslash escape and each character reference replaced by
/// what it stands for, as in the info string of a code block.
pub(crate) fn unescaped(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut at = 0;
    while at < b.len() {
        let next = b[at..]
            .iter()
            .position(|c| matches!(c, b'\\' | b'&'))
            .map_or(b.len(), |i| at + i);
        out.push_str(&s[at..next]);
        at = next;
        match b.get(at) {
            Some(b'\\') if b.get(at + 1).is_some_and(u8::is_ascii_punctuation) => {
                out.push(char::from(b[at + 1]));
                at += 2;
            }
            Some(b'&') => match reference(&s[at..]) {
                Some((text, len)) => {
                    out.push_str(&text);
                    at += len;
                }
                None => {
                    out.push('&');
                    at += 1;
                }
            },
            Some(_) => {
                out.push('\\');
                at += 1;
            }
            None => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Option<String> {
        reference(s).map(|(text, len)| {
            assert_eq!(len, s.len());
            text
        })
    }

    #[test]
    fn the_names_are_in_order_and_each_stands_for_text() {
        let lines: Vec<&str> = NAMES.lines().collect();
        assert_eq!(lines.len(), 2125);
        let names: Vec<&str> = lines
            .iter()
            .map(|line| line.split(' ').next().unwrap())
            .collect();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(names.iter().map(|name| name.len()).max(), Some(LONGEST));
        for name in names {
            let text = named(name).unwrap_or_else(|| panic!("{name}"));
            assert!((1..=2).contains(&text.chars().count()), "{name}");
        }
        assert!(NAMES.ends_with('\n'));
    }

    #[test]
    fn a_character_is_written_by_name() {
        assert_eq!(text("&copy;").as_deref(), Some("©"));
        assert_eq!(text("&amp;").as_deref(), Some("&"));
        assert_eq!(text("&nbsp;").as_deref(), Some("\u{a0}"));
        assert_eq!(text("&AElig;").as_deref(), Some("Æ"));
        assert_eq!(text("&zwnj;").as_deref(), Some("\u{200c}"));
        assert_eq!(text("&NotEqualTilde;").as_deref(), Some("\u{2242}\u{338}"));
        assert_eq!(
            text("&CounterClockwiseContourIntegral;").as_deref(),
            Some("∳")
        );
        // The case of a name counts, and so does its semicolon.
        for none in [
            "&Copy;",
            "&copy",
            "&;",
            "&",
            "&x;",
            "&MadeUpEntity;",
            "&amp ;",
        ] {
            assert_eq!(reference(none), None, "{none}");
        }
    }

    #[test]
    fn a_character_is_written_by_number() {
        assert_eq!(text("&#169;").as_deref(), Some("©"));
        assert_eq!(text("&#xA9;").as_deref(), Some("©"));
        assert_eq!(text("&#Xa9;").as_deref(), Some("©"));
        assert_eq!(text("&#1234567;").as_deref(), Some("\u{fffd}"));
        assert_eq!(text("&#x10FFFF;").as_deref(), Some("\u{10ffff}"));
        assert_eq!(text("&#0;").as_deref(), Some("\u{fffd}"));
        assert_eq!(text("&#xD800;").as_deref(), Some("\u{fffd}"));
        for none in [
            "&#;",
            "&#x;",
            "&#12345678;",
            "&#x1234567;",
            "&#12",
            "&#abc;",
            "&#",
        ] {
            assert_eq!(reference(none), None, "{none}");
        }
    }

    #[test]
    fn escapes_and_references_are_replaced() {
        assert_eq!(unescaped(r"a\+b &amp; c\d &x; \"), r"a+b & c\d &x; \");
        assert_eq!(unescaped("f&ouml;&ouml;"), "föö");
    }
}
