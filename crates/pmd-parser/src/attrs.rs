use crate::ast::Attrs;

fn is_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
}

fn is_key(s: &str) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Parses a whole `{#id .class key=value key="quoted value"}` block.
pub(crate) fn parse_attrs(s: &str) -> Option<Attrs> {
    let inner = s.strip_prefix('{')?.strip_suffix('}')?;
    let b = inner.as_bytes();
    let mut attrs = Attrs::default();
    let mut i = 0;
    loop {
        while i < b.len() && b[i] == b' ' {
            i += 1;
        }
        if i == b.len() {
            return Some(attrs);
        }
        let start = i;
        while i < b.len() && b[i] != b' ' && b[i] != b'=' {
            i += 1;
        }
        let word = &inner[start..i];
        if b.get(i) == Some(&b'=') {
            if !is_key(word) || attrs.pairs.iter().any(|(k, _)| k == word) {
                return None;
            }
            i += 1;
            let value = if b.get(i) == Some(&b'"') {
                i += 1;
                let mut value = String::new();
                loop {
                    match *b.get(i)? {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' if matches!(b.get(i + 1), Some(b'"' | b'\\')) => {
                            value.push(b[i + 1] as char);
                            i += 2;
                        }
                        _ => {
                            let c = inner[i..].chars().next()?;
                            value.push(c);
                            i += c.len_utf8();
                        }
                    }
                }
                if i < b.len() && b[i] != b' ' {
                    return None;
                }
                value
            } else {
                let from = i;
                while i < b.len() && b[i] != b' ' {
                    i += 1;
                }
                let value = &inner[from..i];
                if value.is_empty() || value.contains('"') {
                    return None;
                }
                value.to_string()
            };
            attrs.pairs.push((word.to_string(), value));
        } else if let Some(id) = word.strip_prefix('#') {
            if !is_name(id) || attrs.id.is_some() {
                return None;
            }
            attrs.id = Some(id.to_string());
        } else {
            let class = word.strip_prefix('.')?;
            if !is_name(class) {
                return None;
            }
            attrs.classes.push(class.to_string());
        }
    }
}

/// Splits `Title {#id}` into its text and attributes. Text without a valid
/// trailing attribute block is returned whole.
pub(crate) fn split_trailing_attrs(s: &str) -> (&str, Attrs) {
    if s.ends_with('}')
        && let Some(open) = s.rfind('{')
        && (open == 0 || s.as_bytes()[open - 1] == b' ')
        && let Some(attrs) = parse_attrs(&s[open..])
    {
        return (s[..open].trim_end(), attrs);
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
}
