use crate::ast::Attrs;
use crate::entities::unescaped;
use crate::unicode::is_letter_or_digit;

/// Whether `text` can be an id, or a class: letters and digits of any script,
/// `_`, `:` and `-` (section 3.2 of `SPEC.md`).
///
/// ```
/// assert!(pmd_parser::is_id("überblick-2"));
/// assert!(!pmd_parser::is_id("two words"));
/// ```
pub fn is_id(text: &str) -> bool {
    let part = |c: char| matches!(c, '_' | ':' | '-') || is_letter_or_digit(c);
    !text.is_empty() && text.chars().all(part)
}

fn is_key(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Parses a whole `{#id .class key=value key="quoted value"}` block. A value
/// between single quotes is quoted as well. `id=x` is `#x`, and `class="a b"`
/// is `.a .b`.
pub(crate) fn parse_attrs(s: &str) -> Option<Attrs> {
    let (attrs, end) = parse_attrs_at(s)?;
    (end == s.len()).then_some(attrs)
}

/// Parses the attribute block that `s` starts with, and returns it with the
/// offset after its closing brace. The block is on one line.
///
/// Parsing stops at the first thing that is not attribute syntax, so a failed
/// attempt costs no more than the valid text before it.
pub(crate) fn parse_attrs_at(s: &str) -> Option<(Attrs, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'{') {
        return None;
    }
    let mut attrs = Attrs::default();
    // How many classes come before a `class` key.
    let mut before = 0;
    let mut i = 1;
    loop {
        while matches!(b.get(i), Some(b' ' | b'\t')) {
            i += 1;
        }
        if *b.get(i)? == b'}' {
            break;
        }
        let start = i;
        while !matches!(*b.get(i)?, b' ' | b'\t' | b'=' | b'}' | b'\n') {
            i += 1;
        }
        let word = &s[start..i];
        if b[i] == b'=' {
            if !is_key(word) {
                return None;
            }
            i += 1;
            let value = if let Some(&quote @ (b'"' | b'\'')) = b.get(i) {
                let from = i + 1;
                i = from;
                while *b.get(i)? != quote {
                    i += match b[i] {
                        b'\n' => return None,
                        // A quote after a backslash closes nothing.
                        b'\\' if matches!(b.get(i + 1), Some(b'"' | b'\'' | b'\\')) => 2,
                        _ => 1,
                    };
                }
                let value = &s[from..i];
                i += 1;
                if !matches!(*b.get(i)?, b' ' | b'\t' | b'}') {
                    return None;
                }
                value
            } else {
                let from = i;
                while !matches!(*b.get(i)?, b' ' | b'\t' | b'}') {
                    if matches!(b[i], b'"' | b'{' | b'\n') {
                        return None;
                    }
                    i += 1;
                }
                if i == from {
                    return None;
                }
                &s[from..i]
            };
            // A value is one line. A line feed that is written by its name or
            // its number is a space in it.
            let value = unescaped(value).replace('\n', " ");
            if word == "class" {
                before = attrs.classes.len();
            }
            attrs.pairs.push((word.to_string(), value));
        } else if let Some(id) = word.strip_prefix('#') {
            if !is_id(id) || attrs.id.is_some() {
                return None;
            }
            attrs.id = Some(id.to_string());
        } else {
            let class = word.strip_prefix('.')?;
            if !is_id(class) {
                return None;
            }
            attrs.classes.push(class.to_string());
        }
    }
    // Keys are unique. Sorting finds a repeat without comparing every pair.
    let mut keys: Vec<&str> = attrs.pairs.iter().map(|(key, _)| key.as_str()).collect();
    keys.sort_unstable();
    if keys.windows(2).any(|pair| pair[0] == pair[1]) {
        return None;
    }
    take_names(&mut attrs, before);
    Some((attrs, i + 1))
}

/// Takes `id=x` as `#x`, and `class="a b"` as `.a .b`, after the first
/// `before` classes. A value that is no id or no class stays among the pairs,
/// and so does a second id: the check finds them there.
fn take_names(attrs: &mut Attrs, before: usize) {
    let find = |attrs: &Attrs, name| attrs.pairs.iter().position(|(key, _)| key == name);
    if attrs.id.is_none()
        && let Some(at) = find(attrs, "id")
        && is_id(&attrs.pairs[at].1)
    {
        attrs.id = Some(attrs.pairs.remove(at).1);
    }
    if let Some(at) = find(attrs, "class") {
        let names = attrs.pairs[at].1.split([' ', '\t']);
        let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
        if names.iter().all(|name| is_id(name)) {
            let names: Vec<_> = names.into_iter().map(String::from).collect();
            attrs.classes.splice(before..before, names);
            attrs.pairs.remove(at);
        }
    }
}

/// Splits the text of a heading as it is written, `Title {#id}`, into what the
/// heading says and the attributes of the block that ends it (section 3.2 of
/// `SPEC.md`). Text that no such block ends is returned whole.
///
/// ```
/// let (text, attrs) = pmd_parser::split_trailing_attrs("Sets {a, b} {#sets}");
/// assert_eq!((text, attrs.id.as_deref()), ("Sets {a, b}", Some("sets")));
/// ```
pub fn split_trailing_attrs(s: &str) -> (&str, Attrs) {
    if !s.ends_with('}') {
        return (s, Attrs::default());
    }
    // The first brace from which the rest of the line is one block. A try
    // that fails stops at the first thing that is not attribute syntax.
    let bytes = s.as_bytes();
    for open in (0..bytes.len()).filter(|&i| bytes[i] == b'{') {
        if (open == 0 || matches!(bytes[open - 1], b' ' | b'\t'))
            && let Some(attrs) = parse_attrs(&s[open..])
        {
            return (s[..open].trim_end_matches([' ', '\t']), attrs);
        }
    }
    (s, Attrs::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_classes_and_pairs() {
        let attrs =
            parse_attrs(r#"{#fig-1 .wide .dark width=50% title="A \"quoted\" title"}"#).unwrap();
        assert_eq!(attrs.id.as_deref(), Some("fig-1"));
        assert_eq!(attrs.classes, ["wide", "dark"]);
        assert_eq!(
            attrs.pairs,
            [
                ("width".to_string(), "50%".to_string()),
                ("title".to_string(), "A \"quoted\" title".to_string())
            ]
        );
        assert_eq!(parse_attrs("{}"), Some(Attrs::default()));
        assert_eq!(
            parse_attrs(r#"{k="a } b"}"#).unwrap().pairs,
            [("k".to_string(), "a } b".to_string())]
        );
    }

    #[test]
    fn an_id_and_a_class_have_letters_of_any_script() {
        // An accent of its own, a digit of Arabic, and a letter first or not.
        for name in ["überblick", "安装", "e\u{301}a", "٣", "2-é", "-", ":", "_x"] {
            let attrs = parse_attrs(&format!("{{#{name} .{name}}}")).unwrap();
            assert_eq!(attrs.id.as_deref(), Some(name));
            assert_eq!(attrs.classes, [name]);
        }
        // Punctuation, a symbol, whitespace and what is not seen are of none.
        for name in [
            "a.b",
            "a—b",
            "a€",
            "😀",
            "a\u{a0}b",
            "a\u{200b}b",
            "a\u{202e}b",
            "a\u{85}",
        ] {
            assert_eq!(parse_attrs(&format!("{{#{name}}}")), None, "{name:?}");
            assert_eq!(parse_attrs(&format!("{{.{name}}}")), None, "{name:?}");
        }
    }

    #[test]
    fn a_block_ends_at_its_closing_brace() {
        let (attrs, end) = parse_attrs_at("{.a k=v} and more}").unwrap();
        assert_eq!((attrs.classes.len(), attrs.pairs.len(), end), (1, 1, 8));
        assert_eq!(parse_attrs_at("x{.a}"), None);
    }

    #[test]
    fn spaces_and_tabs_stand_between_the_parts() {
        for block in [
            "{.c\td=e}",
            "{ .c  d=e }",
            "{\t.c \t d=\"e\"\t}",
            "{\td='e'\t.c }",
        ] {
            let attrs = parse_attrs(block).unwrap_or_else(|| panic!("{block:?}"));
            assert_eq!(attrs.classes, ["c"], "{block:?}");
            assert_eq!(attrs.pairs, [("d".to_string(), "e".to_string())]);
        }
        for block in ["{ }", "{\t}", "{ \t }"] {
            assert_eq!(parse_attrs(block), Some(Attrs::default()), "{block:?}");
        }
        // Between quotes, a tab is of the value. No other space parts two.
        let attrs = parse_attrs("{d='e\tf'}").unwrap();
        assert_eq!(attrs.pairs, [("d".to_string(), "e\tf".to_string())]);
        for block in ["{.c\u{a0}.d}", "{.c\n.d}", "{.c\r.d}", "{d=\te}", "{d\t=e}"] {
            assert_eq!(parse_attrs(block), None, "{block:?}");
        }
    }

    #[test]
    fn a_value_is_between_double_or_single_quotes() {
        let value = |block: &str| {
            let attrs = parse_attrs(block)?;
            let [(key, value)] = &attrs.pairs[..] else {
                panic!("{attrs:?}");
            };
            assert_eq!(key, "k");
            Some(value.clone())
        };
        for (block, expected) in [
            ("{k='a b'}", "a b"),
            ("{k='a'}", "a"),
            ("{k=''}", ""),
            ("{k='}' .c}", "}"),
            // The other quote is a character like any other.
            (r#"{k='say "no"'}"#, r#"say "no""#),
            (r#"{k="it's"}"#, "it's"),
            ("{k=O'Brien}", "O'Brien"),
            // Either one after a backslash closes nothing.
            (r"{k='it\'s \\ b'}", r"it's \ b"),
            (r#"{k="\'\""}"#, r#"'""#),
        ] {
            assert_eq!(value(block).as_deref(), Some(expected), "{block}");
        }
        for block in [
            "{k='90s}",
            "{k='a\"}",
            "{k='a'b}",
            "{k='a'.b}",
            "{k='a\nb'}",
            "{k='}",
        ] {
            assert_eq!(value(block), None, "{block}");
        }
    }

    #[test]
    fn a_value_is_read_as_text_is() {
        let value = |block: &str| {
            let attrs = parse_attrs(block).unwrap_or_else(|| panic!("{block}"));
            let [(_, value)] = &attrs.pairs[..] else {
                panic!("{attrs:?}");
            };
            value.clone()
        };
        for (block, expected) in [
            // A character by its name and by its number, with quotes or none.
            (r#"{k="Smith &amp; Co"}"#, "Smith & Co"),
            ("{k='&copy; &#169; &#xA9;'}", "© © ©"),
            ("{k=a&#98;c}", "abc"),
            // What it gives ends nothing, and is not read again.
            (r#"{k="a&quot; &#125;"}"#, r#"a" }"#),
            ("{k=a&#32;b}", "a b"),
            ("{k=&#39;a}", "'a"),
            ("{k=&amp;amp;}", "&amp;"),
            // An ampersand that starts no name is one.
            ("{k='a & b &x; &copy'}", "a & b &x; &copy"),
            // A backslash before punctuation, and before anything else.
            (r"{k='5 \* 3 \a \\'}", r"5 * 3 \a \"),
            (r"{k=a\_b\\c\d}", r"a_b\c\d"),
            (r"{k=\&amp;}", "&amp;"),
            // It is one line.
            ("{k='a&#10;b&NewLine;'}", "a b "),
            ("{k=a&Tab;b}", "a\tb"),
        ] {
            assert_eq!(value(block), expected, "{block}");
        }
        // With no quotes around it, a value holds no space, quote or brace,
        // not after a backslash either.
        for block in [r"{k=a\ b}", r#"{k=a\"b}"#, r"{k=a\{b}", r"{k=a\}b}"] {
            assert_eq!(parse_attrs(block), None, "{block}");
        }
    }

    #[test]
    fn an_id_and_classes_have_keys_as_well() {
        let read = |block: &str| {
            let Attrs { id, classes, pairs } =
                parse_attrs(block).unwrap_or_else(|| panic!("{block}"));
            let pairs = pairs.iter().map(|(key, value)| format!("{key}={value}"));
            let pairs: Vec<_> = pairs.collect();
            (id.unwrap_or_default(), classes.join(" "), pairs.join(" "))
        };
        for (block, id, classes) in [
            ("{id=x}", "x", ""),
            ("{id='größe'}", "größe", ""),
            ("{id=&#98;}", "b", ""),
            ("{class=a}", "", "a"),
            // Each class in its place.
            ("{.d class='b c' .e id=x}", "x", "d b c e"),
            ("{class=\" b\tc  \"}", "", "b c"),
            ("{class=b&#32;c}", "", "b c"),
            ("{class=''}", "", ""),
            ("{class=' '}", "", ""),
        ] {
            let expected = (id.to_string(), classes.to_string(), String::new());
            assert_eq!(read(block), expected, "{block}");
        }
        // What is no id and no class stays as it is, for the check.
        for (block, id, pairs) in [
            ("{id='a b'}", "", "id=a b"),
            ("{id=''}", "", "id="),
            ("{#x id=y}", "x", "id=y"),
            ("{id=x #x}", "x", "id=x"),
            ("{class='a b.'}", "", "class=a b."),
            ("{class='a\u{a0}b'}", "", "class=a\u{a0}b"),
            ("{ID=x Class=y}", "", "ID=x Class=y"),
        ] {
            let expected = (id.to_string(), String::new(), pairs.to_string());
            assert_eq!(read(block), expected, "{block}");
        }
        for block in ["{id=x id=y}", "{class=a class=b}", "{id=x #a #b}"] {
            assert_eq!(parse_attrs(block), None, "{block}");
        }
    }

    #[test]
    fn many_keys_are_checked_quickly() {
        let keys: String = (0..50_000).map(|n| format!("k{n}=1 ")).collect();
        assert!(parse_attrs(&format!("{{{keys}}}")).is_some());
        assert!(parse_attrs(&format!("{{{keys}k7=2}}")).is_none());
    }

    #[test]
    fn rejects_malformed_blocks() {
        for bad in [
            "{#a #b}",
            "{word}",
            "{k=}",
            "{k=\"open}",
            "{k=1 k=2}",
            "{#}",
            "#a",
            "{k=a{b}",
            "{k=a}b}",
            "{.a}{.b}",
            "{.a",
            "{k=\"a\nb\"}",
        ] {
            assert_eq!(parse_attrs(bad), None, "{bad}");
        }
    }

    #[test]
    fn splits_only_valid_trailing_blocks() {
        let (text, attrs) = split_trailing_attrs("Results {#results}");
        assert_eq!((text, attrs.id.as_deref()), ("Results", Some("results")));
        assert_eq!(
            split_trailing_attrs("Sets like {a, b}").0,
            "Sets like {a, b}"
        );
    }

    #[test]
    fn a_heading_block_starts_at_the_first_brace_that_reads_to_the_end() {
        let split = |s| {
            let (text, attrs) = split_trailing_attrs(s);
            (text, attrs.id, attrs.pairs)
        };
        let pair = |k: &str, v: &str| vec![(k.to_string(), v.to_string())];
        // A brace in a quoted value does not start the block.
        assert_eq!(
            split(r#"Sets {#s k="a {b} c"}"#),
            ("Sets", Some("s".to_string()), pair("k", "a {b} c"))
        );
        assert_eq!(split(r#"T {k="{.x}"}"#), ("T", None, pair("k", "{.x}")));
        // Braces before the block are text.
        assert_eq!(
            split("GET /users/{id} {#get}"),
            ("GET /users/{id}", Some("get".to_string()), vec![])
        );
        assert_eq!(split("{.a} {#b}"), ("{.a}", Some("b".to_string()), vec![]));
        // A tab before it is a space, and no other character is.
        for text in ["a\t{#b}", "a \t {#b}", "a\t\t{\t#b }"] {
            assert_eq!(split(text), ("a", Some("b".to_string()), vec![]));
        }
        for text in ["a\u{a0}{#b}", "a\n{#b}"] {
            assert_eq!(split(text).0, text);
        }
        // With no space before it, a brace starts nothing.
        assert_eq!(split("a{#b}").0, "a{#b}");
        assert_eq!(split(r#"T {k="a"} x{.b}"#).0, r#"T {k="a"} x{.b}"#);
    }

    #[test]
    fn many_braces_that_start_no_block_do_not_slow_a_heading_down() {
        let line = format!("{}}}", r#"{k=" {k=\" "#.repeat(40_000));
        assert_eq!(split_trailing_attrs(&line).0, line);
        let line = format!("{}{{}}x}}", "{.a} {k=v ".repeat(40_000));
        assert_eq!(split_trailing_attrs(&line).0, line);
    }
}
