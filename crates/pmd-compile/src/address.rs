//! Finds the addresses that Markdown text holds as they are, with nothing
//! around them.
//!
//! CommonMark reads such an address as text, and so does a body of PMD.
//! GitHub Flavored Markdown makes a link of it, and the compiler writes
//! that link.

use std::ops::Range;

/// The longest host name that is looked at.
const HOST_MAX: usize = 253;

/// The addresses in `text`, each with where it is and the target of its
/// link, as the autolinks extension of GitHub Flavored Markdown finds
/// them:
///
/// - **Where:** an address starts at the start of a line, after white
///   space, or after `*`, `_`, `~` or `(`. `starts` says whether what is
///   before the text lets one start at its first character.
/// - **On the web:** `http://`, `https://` or `www.`, then a host name with
///   a period in it and no underscore in its last two parts, then
///   everything up to white space or `<`. The target of one that starts
///   with `www.` starts with `http://`.
/// - **Its end:** `?`, `!`, `.`, `,`, `:`, `*`, `_`, `~`, `'` and `"` at
///   the end are not of the address, a `)` there is of it only if a `(`
///   in the address opens it, and neither is `;` nor what looks like a
///   named character before it.
/// - **E-mail:** letters, digits, `.`, `-`, `_` and `+`, then `@`, then
///   parts of letters, digits, `-` and `_` with periods between them, the
///   last character a letter or a digit. Its target starts with `mailto:`.
pub fn addresses(text: &str, starts: bool) -> Vec<(Range<usize>, String)> {
    let opens = |before: Option<char>| match before {
        None => starts,
        Some(ch) => ch.is_whitespace() || "*_~(".contains(ch),
    };
    let mut found: Vec<(Range<usize>, String)> = Vec::new();
    // Where the last address ends, and where the last `@` is.
    let (mut done, mut sign) = (0, None);
    let mut before = None;
    for (at, ch) in text.char_indices() {
        if at >= done {
            let rest = &text[at..];
            if opens(before)
                && let Some((len, target)) = on_the_web(rest)
            {
                done = at + len;
                found.push((at..done, target));
            } else if ch == '@' {
                let floor = done.max(sign.map_or(0, |sign| sign + 1));
                if let Some(range) = mail(text, at, floor)
                    && opens(text[..range.start].chars().next_back())
                {
                    done = range.end;
                    let target = format!("mailto:{}", &text[range.clone()]);
                    found.push((range, target));
                }
            }
        }
        if ch == '@' {
            sign = Some(at);
        }
        before = Some(ch);
    }
    found
}

/// The length of the address on the web that `rest` starts with, and its
/// target.
fn on_the_web(rest: &str) -> Option<(usize, String)> {
    let (scheme, from) = if rest.starts_with("https://") {
        ("", 8)
    } else if rest.starts_with("http://") {
        ("", 7)
    } else if rest.starts_with("www.") {
        ("http://", 0)
    } else {
        return None;
    };
    // The host: parts of letters, digits, `_` and `-`, with periods between
    // them. `marked` says whether the part before the last one and the last
    // one hold an underscore.
    let host = &rest[from..];
    let (mut end, mut parts, mut marked) = (0, 0, (false, false));
    let mut chars = host.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '_' => marked.1 = true,
            // A period is in the host if a part follows it.
            '.' if at > 0 && chars.peek().is_some_and(|(_, next)| in_host(*next)) => {
                marked = (marked.1, false);
                parts += 1;
            }
            _ if ch.is_alphanumeric() || ch == '-' => {}
            _ => break,
        }
        end = at + ch.len_utf8();
        if end > HOST_MAX {
            return None;
        }
    }
    if parts == 0 || marked.0 || marked.1 {
        return None;
    }
    let path = &host[end..];
    let path_end = path.find(|ch: char| ch.is_whitespace() || ch == '<');
    let whole = &rest[..from + end + path_end.unwrap_or(path.len())];
    let len = trimmed(whole).max(from + end);
    Some((len, format!("{scheme}{}", &rest[..len])))
}

fn in_host(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '-'
}

/// The length of an address without what its end holds that is not of it.
fn trimmed(address: &str) -> usize {
    let open = address.matches('(').count();
    let mut close = address.matches(')').count();
    let mut rest = address;
    loop {
        let Some(last) = rest.chars().next_back() else {
            return 0;
        };
        match last {
            ')' if close > open => close -= 1,
            '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"' => {}
            ';' => {
                // What looks like a named character: `&`, letters, `;`.
                let name =
                    rest[..rest.len() - 1].trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
                if name.len() < rest.len() - 1 && name.ends_with('&') {
                    rest = &name[..name.len() - 1];
                    continue;
                }
            }
            _ => return rest.len(),
        }
        rest = &rest[..rest.len() - last.len_utf8()];
    }
}

/// Where the e-mail address around the `@` at `sign` is, if there is one
/// that starts at `floor` or after it.
fn mail(text: &str, sign: usize, floor: usize) -> Option<Range<usize>> {
    let local = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | '+');
    let before = &text[floor..sign];
    let start = sign - (before.len() - before.trim_end_matches(local).len());
    if start == sign {
        return None;
    }
    let host = &text[sign + 1..];
    let (mut end, mut parts) = (0, 0);
    let mut chars = host.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match ch {
            '.' if at > 0
                && chars
                    .peek()
                    .is_some_and(|(_, next)| next.is_ascii_alphanumeric()) =>
            {
                parts += 1;
            }
            _ if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' => {}
            _ => break,
        }
        end = at + 1;
        if end > HOST_MAX {
            return None;
        }
    }
    let last = host[..end].chars().next_back()?;
    let whole = parts > 0 && last.is_ascii_alphanumeric() && !host[end..].starts_with('@');
    whole.then_some(start..sign + 1 + end)
}

#[cfg(test)]
mod tests {
    use super::addresses;

    /// The text with each address between `<` and `>`, and its target
    /// after it where the target is not the address.
    fn marked(text: &str) -> String {
        let mut out = String::new();
        let mut at = 0;
        for (range, target) in addresses(text, true) {
            let address = &text[range.clone()];
            out.push_str(&text[at..range.start]);
            out.push_str(&format!("<{address}>"));
            if target != address {
                out.push_str(&format!("({target})"));
            }
            at = range.end;
        }
        out.push_str(&text[at..]);
        out
    }

    #[test]
    fn the_examples_of_github_flavored_markdown_are_found() {
        for (text, expected) in [
            (
                "www.commonmark.org",
                "<www.commonmark.org>(http://www.commonmark.org)",
            ),
            (
                "Visit www.commonmark.org/help for more information.",
                "Visit <www.commonmark.org/help>(http://www.commonmark.org/help) for more information.",
            ),
            (
                "Visit www.commonmark.org.",
                "Visit <www.commonmark.org>(http://www.commonmark.org).",
            ),
            (
                "Visit www.commonmark.org/a.b.",
                "Visit <www.commonmark.org/a.b>(http://www.commonmark.org/a.b).",
            ),
            (
                "www.google.com/search?q=Markup+(business)",
                "<www.google.com/search?q=Markup+(business)>(http://www.google.com/search?q=Markup+(business))",
            ),
            (
                "www.google.com/search?q=Markup+(business)))",
                "<www.google.com/search?q=Markup+(business)>(http://www.google.com/search?q=Markup+(business))))",
            ),
            (
                "(www.google.com/search?q=Markup+(business))",
                "(<www.google.com/search?q=Markup+(business)>(http://www.google.com/search?q=Markup+(business)))",
            ),
            (
                "www.google.com/search?q=(business))+ok",
                "<www.google.com/search?q=(business))+ok>(http://www.google.com/search?q=(business))+ok)",
            ),
            (
                "www.google.com/search?q=commonmark&hl=en",
                "<www.google.com/search?q=commonmark&hl=en>(http://www.google.com/search?q=commonmark&hl=en)",
            ),
            (
                "www.google.com/search?q=commonmark&hl;",
                "<www.google.com/search?q=commonmark>(http://www.google.com/search?q=commonmark)&hl;",
            ),
            (
                "www.commonmark.org/he<lp",
                "<www.commonmark.org/he>(http://www.commonmark.org/he)<lp",
            ),
            ("http://commonmark.org", "<http://commonmark.org>"),
            (
                "(Visit https://encrypted.google.com/search?q=Markup+(business))",
                "(Visit <https://encrypted.google.com/search?q=Markup+(business)>)",
            ),
            ("foo@bar.baz", "<foo@bar.baz>(mailto:foo@bar.baz)"),
            (
                "hello@mail+xyz.example isn't valid, but hello+xyz@mail.example is.",
                "hello@mail+xyz.example isn't valid, but <hello+xyz@mail.example>(mailto:hello+xyz@mail.example) is.",
            ),
            ("a.b-c_d@a.b", "<a.b-c_d@a.b>(mailto:a.b-c_d@a.b)"),
            ("a.b-c_d@a.b.", "<a.b-c_d@a.b>(mailto:a.b-c_d@a.b)."),
            ("a.b-c_d@a.b-", "a.b-c_d@a.b-"),
            ("a.b-c_d@a.b_", "a.b-c_d@a.b_"),
        ] {
            assert_eq!(marked(text), expected, "{text:?}");
        }
    }

    #[test]
    fn an_address_starts_after_white_space_or_a_mark() {
        for (text, expected) in [
            (
                "*https://a.example* (www.a.example)",
                "*<https://a.example>* (<www.a.example>(http://www.a.example))",
            ),
            (
                "~https://a.example~ (me@a.example)",
                "~<https://a.example>~ (<me@a.example>(mailto:me@a.example))",
            ),
            (
                "a\u{a0}https://a.example\nwww.a.example",
                "a\u{a0}<https://a.example>\n<www.a.example>(http://www.a.example)",
            ),
            // After anything else it is text.
            (
                "xhttps://a.example \"https://a.example\"",
                "xhttps://a.example \"https://a.example\"",
            ),
            (
                "mailto:me@a.example, x/me@a.example",
                "mailto:me@a.example, x/me@a.example",
            ),
            (
                "ftp://a.example and file://a.example",
                "ftp://a.example and file://a.example",
            ),
        ] {
            assert_eq!(marked(text), expected, "{text:?}");
        }
        // What is before the text can keep its first character from
        // starting one.
        assert!(addresses("https://a.example", false).is_empty());
        assert_eq!(addresses("x https://a.example", false).len(), 1);
    }

    #[test]
    fn a_host_has_a_period_and_no_underscore_in_its_last_two_parts() {
        for (text, expected) in [
            (
                "http://localhost:3000 www. https:// www.x",
                "http://localhost:3000 www. https:// <www.x>(http://www.x)",
            ),
            ("www.a.b.c_d www.a.b_c.d", "www.a.b.c_d www.a.b_c.d"),
            ("www.a_b.c.d", "<www.a_b.c.d>(http://www.a_b.c.d)"),
            ("https://é.example/é?x=1#y", "<https://é.example/é?x=1#y>"),
            (
                "https://a.example... https://a.example/?!",
                "<https://a.example>... <https://a.example/>?!",
            ),
            (
                "https://a.example/x_y_ and https://a.example/a;",
                "<https://a.example/x_y>_ and <https://a.example/a>;",
            ),
            (
                "me@localhost me@a.example-b.c @a.example me@",
                "me@localhost <me@a.example-b.c>(mailto:me@a.example-b.c) @a.example me@",
            ),
            ("a@b.c@d.e www.a.example_", "a@b.c@d.e www.a.example_"),
        ] {
            assert_eq!(marked(text), expected, "{text:?}");
        }
    }

    #[test]
    fn long_text_is_read_in_a_time_in_line_with_its_length() {
        let started = std::time::Instant::now();
        for piece in [
            "www._",
            "_a",
            "a@",
            "@a.",
            "(www.a",
            "https://a.b_",
            "a.a@a.a",
        ] {
            let text = piece.repeat(200_000 / piece.len());
            addresses(&text, true);
        }
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }
}
