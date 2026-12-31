use crate::ast::{Asset, Comments, Document, Encoding, Form, Raw, Signature};
use crate::block;
use crate::error::Error;

const MAGIC: &str = "%PMD-";
const MARKER: &str = "%PMD:";
/// The version that this parser reads, as the first line writes it.
const SUPPORTED: &str = "0.1";
/// What a value is trimmed of: a space and a tab, and no other white space.
const BLANKS: [char; 2] = [' ', '\t'];
const ORDER: &str = "meta, body, style, asset…, layout, form, comments, signature, end";
/// The names of the sections, in that order.
const NAMES: [&str; 9] = [
    "meta",
    "body",
    "style",
    "asset",
    "layout",
    "form",
    "comments",
    "signature",
    "end",
];

struct Section<'a> {
    /// Line of the section's marker.
    line: usize,
    name: &'a str,
    /// The place of the name among [`NAMES`].
    rank: usize,
    args: &'a str,
    content: &'a str,
    /// How many lines the content is. One empty line is not the same as none.
    lines: usize,
}

/// Walks the file's sections by searching for marker lines, without looking
/// inside their content.
struct Sections<'a> {
    src: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Sections<'a> {
    fn next(&mut self) -> Result<Section<'a>, Error> {
        let src = self.src;
        let rest = &src[self.pos..];
        let line = self.line;
        let missing_end = || {
            let last = src.lines().count();
            Error::new(last, "missing-end", "file ends without `%PMD:end`")
        };
        if rest.is_empty() {
            return Err(missing_end());
        }
        if !rest.starts_with(MARKER) {
            return Err(Error::new(
                line,
                "section-order",
                "expected `%PMD:meta` after the header line",
            ));
        }
        let (head, after) = match rest.find('\n') {
            Some(i) => (&rest[..i], Some(self.pos + i + 1)),
            None => (rest, None),
        };
        // One space stands before each argument, and nothing after the last,
        // so a space with no argument after it is an error.
        let spec = &head[MARKER.len()..];
        let (name, args) = match spec.split_once(' ') {
            Some((name, args)) => (name, Some(args)),
            None => (spec, None),
        };
        let Some(rank) = NAMES.iter().position(|known| *known == name) else {
            let message = format!("unknown section `%PMD:{name}`");
            return Err(Error::new(line, "unknown-section", message));
        };
        let bare = ["meta", "body", "style", "layout", "form", "comments", "end"];
        let problem = match args {
            Some(args) if bare.contains(&name) => match args.trim().is_empty() {
                true => Some("ends its line, with no space after it"),
                false => Some("takes no arguments"),
            },
            Some(args) if name == "signature" && args.split(' ').any(str::is_empty) => {
                Some("has one space before each argument, and nothing after the last")
            }
            _ => None,
        };
        if let Some(problem) = problem {
            let message = format!("`%PMD:{name}` {problem}");
            return Err(Error::new(line, "bad-marker", message));
        }
        let args = args.unwrap_or("");
        if name == "end" {
            return match after {
                Some(p) if p == src.len() => {
                    self.pos = p;
                    Ok(Section {
                        line,
                        name,
                        rank,
                        args,
                        content: "",
                        lines: 0,
                    })
                }
                Some(_) => Err(Error::new(
                    line + 1,
                    "trailing-data",
                    "nothing may follow `%PMD:end`",
                )),
                None => Err(Error::new(
                    line,
                    "bad-end",
                    "`%PMD:end` must be followed by a final newline",
                )),
            };
        }
        let start = after.ok_or_else(missing_end)?;
        let body = &src[start..];
        let (content, next, lines) = if body.starts_with(MARKER) {
            ("", start, 0)
        } else {
            let i = body.find("\n%PMD:").ok_or_else(missing_end)?;
            (&body[..i], start + i + 1, count_newlines(&body[..i]) + 1)
        };
        self.pos = next;
        self.line = line + 1 + lines;
        Ok(Section {
            line,
            name,
            rank,
            args,
            content,
            lines,
        })
    }

    fn expect(&mut self, name: &str) -> Result<Section<'a>, Error> {
        let section = self.next()?;
        if section.name != name {
            return Err(Error::new(
                section.line,
                "section-order",
                format!("expected `%PMD:{name}` here; the order is {ORDER}"),
            ));
        }
        Ok(section)
    }
}

/// The file `src` with `layout` as its layout section: in place of the one
/// it has, or added where the order of the sections puts it. With `None` the
/// file is given back with no layout section. `layout` is the section's
/// text with no line break after its last line.
///
/// A signature in the file covers the bytes it was made for, so it does not
/// hold for what this gives back.
pub fn with_layout(src: &str, layout: Option<&str>) -> Result<String, Error> {
    parse(src)?;
    let header_end = src.find('\n').unwrap_or(src.len());
    let mut sections = Sections {
        src,
        pos: header_end + 1,
        line: 2,
    };
    // Where the layout section is, or where it goes.
    let (start, end) = loop {
        let at = sections.pos;
        match sections.next()?.name {
            "layout" => break (at, sections.pos),
            "form" | "comments" | "signature" | "end" => break (at, at),
            _ => {}
        }
    };
    let mut out = String::with_capacity(src.len() + layout.map_or(0, |text| text.len() + 16));
    out.push_str(&src[..start]);
    if let Some(layout) = layout {
        out.push_str(MARKER);
        out.push_str("layout\n");
        out.push_str(layout);
        out.push('\n');
    }
    out.push_str(&src[end..]);
    Ok(out)
}

/// The file `src` with `value` as what the form section gives the field
/// `name`: in place of the entry the field has, or as a new entry, in a form
/// section that is added if the file has none. With `None`, or with a value
/// of nothing but spaces and tabs, the field is left with no entry, which is
/// how an empty field is written.
///
/// Nothing else in the file changes. Whether the body has such a field, and
/// whether the value is one that the field can hold, is for [`crate::check`]
/// to say.
pub fn with_field(src: &str, name: &str, value: Option<&str>) -> Result<String, Error> {
    parse(src)?;
    let value = value.map(|value| value.trim_matches(BLANKS));
    let value = value.filter(|value| !value.is_empty());
    let header_end = src.find('\n').unwrap_or(src.len());
    let mut sections = Sections {
        src,
        pos: header_end + 1,
        line: 2,
    };
    // Where the form section is, or where it goes.
    let (start, end, line) = loop {
        let (at, line) = (sections.pos, sections.line);
        match sections.next()?.name {
            "form" => break (at, sections.pos, line),
            "comments" | "signature" | "end" => break (at, at, line),
            _ => {}
        }
    };
    if value.is_some_and(|value| value.contains(['\n', '\r'])) {
        return Err(Error::new(line, "bad-form", "a value is on one line"));
    }
    let entry = value.map(|value| format!("{name}: {value}"));
    let mut entries: Vec<&str> = src[start..end].lines().skip(1).collect();
    let held = |line: &&str| line.split_once(':').is_some_and(|(key, _)| key == name);
    match (entries.iter().position(held), &entry) {
        (Some(at), Some(entry)) => entries[at] = entry,
        (Some(at), None) => drop(entries.remove(at)),
        (None, Some(entry)) => entries.push(entry),
        (None, None) => return Ok(src.to_string()),
    }
    let mut out = String::with_capacity(src.len() + name.len() + 32);
    out.push_str(&src[..start]);
    out.push_str(MARKER);
    out.push_str("form\n");
    for entry in entries {
        out.push_str(entry);
        out.push('\n');
    }
    out.push_str(&src[end..]);
    Ok(out)
}

/// Parses a PMD file. Checks that need the whole document, such as links to
/// missing assets, are in [`crate::check`].
pub fn parse(src: &str) -> Result<Document<'_>, Error> {
    let bad_header = || {
        Error::new(
            1,
            "bad-header",
            "file must begin with a `%PMD-<major>.<minor>` line",
        )
    };
    // A carriage return ends the version too: it has an error of its own.
    let header_end = src
        .find(['\r', '\n'])
        .filter(|_| src.starts_with(MAGIC))
        .ok_or_else(bad_header)?;
    let version = &src[MAGIC.len()..header_end];
    if !is_version(version) {
        return Err(bad_header());
    }
    if version != SUPPORTED {
        return Err(Error::new(
            1,
            "unsupported-version",
            format!("version {version} is not supported; this parser reads {SUPPORTED}"),
        ));
    }
    if let Some(i) = src.find('\r') {
        let line = count_newlines(&src[..i]) + 1;
        return Err(Error::new(
            line,
            "carriage-return",
            "lines must end with LF; found a carriage return",
        ));
    }

    let mut sections = Sections {
        src,
        pos: header_end + 1,
        line: 2,
    };
    let meta = parse_entries(&sections.expect("meta")?, "bad-meta")?;
    let body_section = sections.expect("body")?;
    let (body, definitions) = block::parse_body(body_section.content, body_section.line + 1)?;
    let mut doc = Document {
        version: (0, 1),
        meta,
        body,
        definitions,
        style: None,
        assets: Vec::new(),
        layout: None,
        form: None,
        comments: None,
        signature: None,
        written: vec![(1, &src[..sections.pos])],
    };

    let mut last = 1;
    loop {
        let start = sections.pos;
        let section = sections.next()?;
        let mut text = &src[start..sections.pos];
        if section.name == "end" {
            return Ok(doc);
        }
        // Only an asset can come after another of its name.
        if section.rank < last || (section.rank == last && section.name != "asset") {
            return Err(Error::new(
                section.line,
                "section-order",
                format!(
                    "`%PMD:{}` is repeated or out of order; the order is {ORDER}",
                    section.name
                ),
            ));
        }
        last = section.rank;
        match section.name {
            "style" => {
                doc.style = Some(Raw {
                    line: section.line,
                    text: section.content,
                })
            }
            "asset" => {
                let asset = parse_asset(&section)?;
                if doc.asset(asset.id).is_some() {
                    return Err(Error::new(
                        section.line,
                        "duplicate-asset",
                        format!("asset `{}` is defined twice", asset.id),
                    ));
                }
                if asset.encoding == Encoding::Base64 {
                    text = "";
                }
                doc.assets.push(asset);
            }
            "layout" => {
                doc.layout = Some(Raw {
                    line: section.line,
                    text: section.content,
                })
            }
            "form" => {
                doc.form = Some(Form {
                    line: section.line,
                    entries: parse_entries(&section, "bad-form")?,
                })
            }
            "comments" => {
                let (blocks, definitions) = block::parse_body(section.content, section.line + 1)?;
                doc.comments = Some(Comments {
                    line: section.line,
                    blocks,
                    definitions,
                })
            }
            _ => {
                doc.signature = Some(Signature {
                    line: section.line,
                    args: section.args,
                    data: section.content,
                })
            }
        }
        doc.written.push((section.line, text));
    }
}

fn count_newlines(s: &str) -> usize {
    s.bytes().filter(|&b| b == b'\n').count()
}

/// Whether `s` is two numbers with a point between them, of any length. Each
/// version is written in one way, so one with a zero before a number is not
/// the version without it.
fn is_version(s: &str) -> bool {
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    s.split_once('.')
        .is_some_and(|(major, minor)| digits(major) && digits(minor))
}

/// Reads the `key: value` lines of the meta section or of the form section.
fn parse_entries<'a>(
    section: &Section<'a>,
    code: &'static str,
) -> Result<Vec<(&'a str, &'a str)>, Error> {
    let mut out = Vec::new();
    for (i, line) in section.content.split('\n').take(section.lines).enumerate() {
        let entry = line
            .split_once(':')
            .map(|(k, v)| (k, v.trim_matches(BLANKS)))
            .filter(|(k, v)| {
                k.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    && k.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    && !v.is_empty()
            });
        match entry {
            Some(entry) => out.push(entry),
            None => {
                return Err(Error::new(
                    section.line + 1 + i,
                    code,
                    "expected `key: value`, with a key of lowercase letters, digits and hyphens",
                ));
            }
        }
    }
    Ok(out)
}

/// Whether `s` can be one of the two names of a media type, by section 4.2 of
/// RFC 6838: letters, digits and some marks of ASCII, 127 of them at most,
/// and a letter or a digit first.
fn is_media_name(s: &str) -> bool {
    let of_name = |b: u8| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b);
    s.starts_with(|c: char| c.is_ascii_alphanumeric()) && s.len() <= 127 && s.bytes().all(of_name)
}

fn parse_asset<'a>(section: &Section<'a>) -> Result<Asset<'a>, Error> {
    let bad = |message: &str| Error::new(section.line, "bad-asset", message);
    let mut args = section.args.split(' ');
    let (Some(id), Some(media_type), Some(encoding), None) =
        (args.next(), args.next(), args.next(), args.next())
    else {
        let marker = "%PMD:asset <id> <media-type> <encoding>";
        let message = format!("expected `{marker}`, with one space between two of them");
        return Err(bad(&message));
    };
    let id_ok = id
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        });
    if !id_ok {
        return Err(bad(
            "asset ids use lowercase letters, digits, `-`, `_` and `.`",
        ));
    }
    let names = media_type.split_once('/');
    if !names.is_some_and(|(kind, sub)| is_media_name(kind) && is_media_name(sub)) {
        return Err(bad(
            "the media type is two names with a slash between them, such as `image/png`",
        ));
    }
    let encoding = match encoding {
        "utf8" => Encoding::Utf8,
        "base64" => Encoding::Base64,
        _ => return Err(bad("the encoding must be `utf8` or `base64`")),
    };
    Ok(Asset {
        line: section.line,
        id,
        media_type,
        encoding,
        data: section.content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\ntext\n%PMD:end\n";

    fn code_of(src: &str) -> (&'static str, usize) {
        let e = parse(src).unwrap_err();
        (e.code, e.line)
    }

    const FORM: &str = "%PMD-0.1\n%PMD:meta\ntitle: Form\n%PMD:body\n\
        Name: :field{name=full-name}\n\n:check{name=terms} I accept.\n\
        %PMD:form\nfull-name: Ada\n%PMD:comments\n%PMD:end\n";

    #[test]
    fn a_field_is_given_a_value_in_the_form_section_and_nowhere_else() {
        let filled = with_field(FORM, "full-name", Some(" Ada Lovelace ")).unwrap();
        assert_eq!(
            filled,
            FORM.replace("full-name: Ada\n", "full-name: Ada Lovelace\n")
        );
        let ticked = with_field(FORM, "terms", Some("yes")).unwrap();
        assert_eq!(ticked, FORM.replace("Ada\n", "Ada\nterms: yes\n"));
        assert_eq!(crate::check(&parse(&ticked).unwrap()), []);
        // An empty field has no entry.
        let emptied = with_field(FORM, "full-name", Some("  ")).unwrap();
        assert_eq!(emptied, FORM.replace("full-name: Ada\n", ""));
        assert_eq!(with_field(FORM, "terms", None).unwrap(), FORM);
        // It is trimmed of what the parser trims it of, and keeps the rest.
        let kept = with_field(FORM, "full-name", Some("\t\u{a0}Ada\u{3000} ")).unwrap();
        let kept = parse(&kept).unwrap().form_value("full-name");
        assert_eq!(kept, Some("\u{a0}Ada\u{3000}"));
    }

    #[test]
    fn a_form_section_is_added_where_the_order_of_the_sections_puts_it() {
        let bare = FORM.replace("%PMD:form\nfull-name: Ada\n", "");
        let filled = with_field(&bare, "full-name", Some("Ada")).unwrap();
        assert_eq!(filled, FORM);
        assert_eq!(with_field(&bare, "full-name", None).unwrap(), bare);
        let error = with_field(FORM, "full-name", Some("two\nlines")).unwrap_err();
        assert_eq!((error.code, error.line), ("bad-form", 8));
    }

    #[test]
    fn a_layout_section_is_added_replaced_and_taken_out() {
        let added = with_layout(MINIMAL, Some("version 1\npage 1 1 1")).unwrap();
        assert_eq!(
            added,
            "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\ntext\n%PMD:layout\nversion 1\npage 1 1 1\n%PMD:end\n"
        );
        let doc = parse(&added).unwrap();
        assert_eq!(doc.layout.unwrap().text, "version 1\npage 1 1 1");
        assert_eq!(with_layout(&added, None).unwrap(), MINIMAL);
        assert_eq!(with_layout(MINIMAL, None).unwrap(), MINIMAL);

        // It goes after the assets and before the form.
        let full = "%PMD-0.1\n%PMD:meta\n%PMD:body\ntext\n%PMD:style\np {}\n%PMD:asset a text/plain utf8\nx\n%PMD:layout\nold\n%PMD:form\nn: v\n%PMD:end\n";
        let replaced = with_layout(full, Some("new")).unwrap();
        assert_eq!(replaced, full.replace("old", "new"));
        let without = with_layout(full, None).unwrap();
        assert_eq!(without, full.replace("%PMD:layout\nold\n", ""));
        assert_eq!(with_layout(&without, Some("old")).unwrap(), full);
        // A file that is not a PMD file is not changed.
        assert_eq!(
            with_layout("text", Some("new")).unwrap_err().code,
            "bad-header"
        );
    }

    #[test]
    fn minimal_file() {
        let doc = parse(MINIMAL).unwrap();
        assert_eq!(doc.version, (0, 1));
        assert_eq!(doc.meta, [("title", "T")]);
        assert_eq!((doc.body.len(), doc.body[0].line), (1, 5));
        assert!(
            doc.style.is_none()
                && doc.assets.is_empty()
                && doc.layout.is_none()
                && doc.signature.is_none()
        );
    }

    #[test]
    fn all_sections_in_order() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:style\nh1 {}\n\n%PMD:asset a text/plain utf8\nhi\nthere\n%PMD:asset b image/png base64\n%PMD:layout\n%PMD:signature ed25519 key1\nc2ln\n%PMD:end\n";
        let doc = parse(src).unwrap();
        assert!(doc.meta.is_empty() && doc.body.is_empty());
        assert_eq!(
            doc.style,
            Some(Raw {
                line: 4,
                text: "h1 {}\n"
            })
        );
        assert_eq!(doc.assets.len(), 2);
        assert_eq!((doc.assets[0].line, doc.assets[0].data), (7, "hi\nthere"));
        assert_eq!(
            (
                doc.assets[1].line,
                doc.assets[1].data,
                doc.assets[1].encoding
            ),
            (10, "", Encoding::Base64)
        );
        assert_eq!(doc.layout, Some(Raw { line: 11, text: "" }));
        assert_eq!(
            doc.signature,
            Some(Signature {
                line: 12,
                args: "ed25519 key1",
                data: "c2ln"
            })
        );
    }

    #[test]
    fn the_form_section_holds_one_value_a_line() {
        let head = "%PMD-0.1\n%PMD:meta\n%PMD:body\n";
        let src = format!(
            "{head}%PMD:form\nname: Ada Lovelace\nagree: yes\n%PMD:signature x\n%PMD:end\n"
        );
        let doc = parse(&src);
        let doc = doc.unwrap();
        let form = doc.form.as_ref().unwrap();
        assert_eq!(form.line, 4);
        assert_eq!(form.entries, [("name", "Ada Lovelace"), ("agree", "yes")]);
        assert_eq!(doc.form_value("agree"), Some("yes"));
        assert_eq!(doc.form_value("other"), None);
        assert_eq!(
            parse(&format!("{head}%PMD:form\n%PMD:end\n"))
                .unwrap()
                .form
                .unwrap()
                .entries,
            []
        );

        let code = |tail: &str| code_of(&format!("{head}{tail}%PMD:end\n"));
        assert_eq!(
            code("%PMD:form\nname: Ada\nNot an entry\n"),
            ("bad-form", 6)
        );
        assert_eq!(code("%PMD:form\nname:\n"), ("bad-form", 5));
        assert_eq!(code("%PMD:form x\n"), ("bad-marker", 4));
        assert_eq!(code("%PMD:form\n%PMD:layout\n"), ("section-order", 5));
        assert_eq!(code("%PMD:form\n%PMD:form\n"), ("section-order", 5));
    }

    #[test]
    fn every_line_of_a_section_of_entries_is_one() {
        let file = |meta: &str, form: &str| {
            format!("%PMD-0.1\n%PMD:meta\n{meta}%PMD:body\n%PMD:form\n{form}%PMD:end\n")
        };
        assert!(parse(&file("", "")).is_ok());
        for (lines, line) in [("\n", 3), (" \n", 3), ("\n\n", 3), ("a: b\n\n", 4)] {
            assert_eq!(code_of(&file(lines, "")), ("bad-meta", line), "{lines:?}");
            assert_eq!(
                code_of(&file("", lines)),
                ("bad-form", line + 2),
                "{lines:?}"
            );
        }
    }

    #[test]
    fn a_value_is_trimmed_of_spaces_and_tabs_and_of_nothing_else() {
        let value = |written: &str| {
            let src = MINIMAL.replace(" T", written);
            let value = parse(&src).map(|doc| doc.meta[0].1.to_string());
            value.map_err(|error| error.code)
        };
        assert_eq!(value(" \ta b\t "), Ok("a b".into()));
        assert_eq!(value("a"), Ok("a".into()));
        assert_eq!(value(" \t"), Err("bad-meta"));
        for other in ["\u{a0}", "\u{3000}a\u{2028}"] {
            assert_eq!(value(other), Ok(other.into()));
        }
    }

    #[test]
    fn the_comments_section_has_its_own_definitions() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\n[a] [b]\n\n[a]: to:body\n%PMD:comments\n::: comment {by=A}\n[a] [b]\n:::\n\n[b]: to:comments\n%PMD:end\n";
        let doc = parse(src).unwrap();
        let body = format!("{:?}", doc.body);
        assert!(body.contains("to:body") && body.contains("[b]"), "{body}");
        assert!(!body.contains("to:comments"), "{body}");
        let comments = format!("{:?}", doc.comments.unwrap().blocks);
        assert!(
            comments.contains("to:comments") && comments.contains("[a]"),
            "{comments}"
        );
        assert!(!comments.contains("to:body"), "{comments}");
    }

    #[test]
    fn the_comments_section_is_parsed_as_the_body_is() {
        let src = "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\ntext\n%PMD:form\n%PMD:comments\n::: comment {#c1 at=1 quote=\"te\" by=\"A B\" date=2026-10-05}\nWhy *this*?\n:::\n\n:: comment {re=c1 by=C}\n%PMD:signature x\n%PMD:end\n";
        let doc = parse(src).unwrap();
        assert_eq!(doc.comments.as_ref().unwrap().line, 7);
        let list = doc.comment_list();
        assert_eq!(list.len(), 2);
        let first = list[0];
        assert_eq!(
            (first.line, first.id, first.by),
            (8, Some("c1"), Some("A B"))
        );
        assert_eq!((first.at_line(), first.quote), (Some(1), Some("te")));
        assert_eq!(first.date, Some("2026-10-05"));
        assert_eq!(first.content.len(), 1);
        assert_eq!((list[1].re, list[1].at_line()), (Some("c1"), None));
        assert!(list[1].content.is_empty());
        assert_eq!(doc.body_line(1), 5);

        let head = "%PMD-0.1\n%PMD:meta\n%PMD:body\n";
        let code = |tail: &str| code_of(&format!("{head}{tail}%PMD:end\n"));
        assert_eq!(
            code("%PMD:comments\n::: comment\nopen\n"),
            ("unclosed-directive", 5)
        );
        assert_eq!(code("%PMD:comments\n%PMD:form\n"), ("section-order", 5));
        assert_eq!(code("%PMD:comments x\n"), ("bad-marker", 4));
    }

    #[test]
    fn a_marker_has_one_space_before_each_argument_and_nothing_after_the_last() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:style\n%PMD:asset a text/plain utf8\nx\n%PMD:layout\n%PMD:form\n%PMD:comments\n%PMD:signature a b\n%PMD:end\n";
        assert!(parse(src).is_ok());
        let markers = ["meta", "body", "style", "layout", "form", "comments", "end"];
        for (name, line) in markers.into_iter().zip([2, 3, 4, 7, 8, 9, 11]) {
            for after in [" ", "  ", " \t", " x"] {
                let changed = src.replace(&format!(":{name}\n"), &format!(":{name}{after}\n"));
                assert_eq!(code_of(&changed), ("bad-marker", line), "{name}{after:?}");
            }
        }
        for args in [
            "",
            " ",
            "a  text/plain utf8",
            "a text/plain  utf8",
            " a text/plain utf8",
            "a text/plain utf8 ",
            "a text/plain\tutf8",
        ] {
            let changed = src.replace("a text/plain utf8", args);
            assert_eq!(code_of(&changed), ("bad-asset", 5), "{args:?}");
        }
        // The arguments of a signature may be left out, and the space with them.
        let signature = |args: &str| src.replace("signature a b", &format!("signature{args}"));
        let args = |src: &str| parse(src).unwrap().signature.unwrap().args.to_string();
        assert_eq!(args(&signature("")), "");
        assert_eq!(args(&signature(" a")), "a");
        for wrong in [" ", "  ", " a ", "  a", " a  b"] {
            assert_eq!(code_of(&signature(wrong)), ("bad-marker", 10), "{wrong:?}");
        }
    }

    #[test]
    fn a_media_type_is_two_names_with_a_slash_between_them() {
        let asset = |media_type: &str| {
            let marker = format!("%PMD:asset a {media_type} utf8\nx\n%PMD:end\n");
            let src = MINIMAL.replace("%PMD:end\n", &marker);
            parse(&src).map(|_| ()).map_err(|error| error.code)
        };
        let (longest, longer) = ("b".repeat(127), "b".repeat(128));
        for good in [
            "text/plain",
            "video/AV1",
            "image/vnd.a-b+xml",
            "1/2!#$&^_.+-",
            &format!("a/{longest}"),
            &format!("{longest}/a"),
        ] {
            assert_eq!(asset(good), Ok(()), "{good}");
        }
        for bad in [
            "text",
            "/plain",
            "text/",
            "a/b/c",
            "text/plain;charset=utf-8",
            "text/*",
            ".a/b",
            "a/-b",
            "a/\u{e9}",
            // A letter whose capital is one of ASCII.
            "\u{131}mage/png",
            &format!("a/{longer}"),
            &format!("{longer}/a"),
        ] {
            assert_eq!(asset(bad), Err("bad-asset"), "{bad}");
        }
    }

    #[test]
    fn body_lines_are_numbered_from_the_file() {
        let src = "%PMD-0.1\n%PMD:meta\ntitle: T\nlang: en\n%PMD:body\n\n# H\n\n::: note\nopen\n%PMD:end\n";
        assert_eq!(code_of(src), ("unclosed-directive", 9));
    }

    #[test]
    fn container_errors() {
        assert_eq!(code_of(""), ("bad-header", 1));
        assert_eq!(code_of("# Markdown\n"), ("bad-header", 1));
        for version in ["one", "0", "0.", ".1", "+0.1", "0.1 ", "0.1.0", "0,1"] {
            assert_eq!(code_of(&format!("%PMD-{version}\n")), ("bad-header", 1));
        }
        // One that is too large for a number of the program is a version too,
        // and so is one with a zero before a number.
        for version in [
            "1.0",
            "00.1",
            "0.01",
            "0.4294967296",
            "0.99999999999999999999",
        ] {
            let src = MINIMAL.replace("0.1", version);
            assert_eq!(code_of(&src), ("unsupported-version", 1), "{version}");
        }
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\r\n%PMD:body\n%PMD:end\n"),
            ("carriage-return", 2)
        );
        // The first line of a file can end with one too.
        for end in ["\r\n", "\r"] {
            let with_end = |src: &str| src.replace('\n', end);
            assert_eq!(code_of(&with_end(MINIMAL)), ("carriage-return", 1));
            let later = MINIMAL.replace("0.1", "1.0");
            assert_eq!(code_of(&with_end(&later)), ("unsupported-version", 1));
            assert_eq!(code_of(&with_end("# Markdown\n")), ("bad-header", 1));
        }
        assert_eq!(code_of("%PMD-0.1\ntitle: T\n"), ("section-order", 2));
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:body\n%PMD:end\n"),
            ("section-order", 2)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:layout\n%PMD:style\n%PMD:end\n"),
            ("section-order", 5)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:style\n%PMD:style\n%PMD:end\n"),
            ("section-order", 5)
        );
        // It is unknown wherever it stands: after the body, where `meta` or
        // `body` is due, and where the file ends.
        for (src, line) in [
            ("%PMD:meta\n%PMD:body\n%PMD:fonts\n%PMD:end\n", 4),
            ("%PMD:Meta\n%PMD:body\n%PMD:end\n", 2),
            ("%PMD:meta\n%PMD:text\n%PMD:end\n", 3),
            ("%PMD:meta\n%PMD:body\n%PMD:END\n", 4),
        ] {
            let src = format!("%PMD-0.1\n{src}");
            assert_eq!(code_of(&src), ("unknown-section", line), "{src}");
        }
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body x\n%PMD:end\n"),
            ("bad-marker", 3)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\nTitle: T\n%PMD:body\n%PMD:end\n"),
            ("bad-meta", 3)
        );
        // The error is on the last line, whether a line feed ends it or not.
        for (src, line) in [
            ("", 1),
            ("%PMD:meta", 2),
            ("%PMD:meta\n%PMD:body\ntext\n", 4),
            ("%PMD:meta\n%PMD:body\ntext", 4),
            ("%PMD:meta\n%PMD:body\ntext\n\n", 5),
        ] {
            let src = format!("%PMD-0.1\n{src}");
            assert_eq!(code_of(&src), ("missing-end", line), "{src}");
        }
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:end"),
            ("bad-end", 4)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:end\nmore\n"),
            ("trailing-data", 5)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:asset a text/plain\n%PMD:end\n"),
            ("bad-asset", 4)
        );
        assert_eq!(
            code_of("%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:asset a text/plain gzip\n%PMD:end\n"),
            ("bad-asset", 4)
        );
        assert_eq!(
            code_of(
                "%PMD-0.1\n%PMD:meta\n%PMD:body\n%PMD:asset a text/plain utf8\n%PMD:asset a text/plain utf8\n%PMD:end\n"
            ),
            ("duplicate-asset", 5)
        );
    }
}
