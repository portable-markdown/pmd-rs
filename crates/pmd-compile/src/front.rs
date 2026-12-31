//! Reads the block at the top of a Markdown file as meta entries.

use crate::hidden;
use crate::read::Note;

/// The keys that a file has at most one entry for.
const ONCE: [&str; 4] = ["title", "date", "lang", "subject"];

/// The front matter of a Markdown file: the line of the `---` that opens it,
/// the text between its two lines, and where the Markdown after it starts.
///
/// Only blank lines may stand before it. It starts with an entry, as in
/// `title: Notes`, and ends with `---` or `...`. Any other line of hyphens is
/// what CommonMark says: a rule, or the line under a heading.
pub(crate) fn split(source: &str) -> Option<(usize, &str, usize)> {
    let is = |line: &str, marks: &str| {
        let after = line.strip_prefix(marks);
        after.is_some_and(|after| after.trim_matches([' ', '\t', '\n']).is_empty())
    };
    let mut at = 0;
    let mut lines = source
        .split_inclusive('\n')
        .enumerate()
        .map(|(index, line)| {
            at += line.len();
            (index + 1, line, at)
        });
    let (opens, line, start) = lines.find(|(_, line, _)| !line.trim().is_empty())?;
    if !is(line, "---") {
        return None;
    }
    let mut first = None;
    let mut before = start;
    for (_, line, end) in lines {
        if is(line, "---") || is(line, "...") {
            let text = &source[start..before];
            return first.unwrap_or(false).then_some((opens, text, end));
        }
        // A blank line straight after the first is of no front matter.
        if before == start && line.trim().is_empty() {
            return None;
        }
        if first.is_none() && !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            first = Some(is_entry(line));
        }
        before = end;
    }
    None
}

/// Whether a line gives a key, with its value after a colon and a space or
/// on the lines under it, and is not markup that holds a colon.
fn is_entry(line: &str) -> bool {
    let line = line.trim_end();
    let key = match line.split_once(": ") {
        Some((key, _)) => key,
        None => line.strip_suffix(':').unwrap_or_default(),
    };
    let starts = |ch: char| ch.is_alphanumeric() || matches!(ch, '_' | '"' | '\'');
    key.starts_with(starts)
}

/// The meta entries that the front matter gives. `line` is the line of the
/// `---` that opens it.
///
/// The front matter is read as lines of `key: value`, where the value may
/// be in quotes, a list in square brackets, a list of `- item` lines under
/// the key, or text on the lines under the key after `>` or `|`. A list
/// gives one entry for each item, and an entry that is there already is not
/// given again. Text over several lines is one line in its entry, with a
/// note where that takes a line end away. Anything else that YAML allows is
/// left out, with a note, and so is a comment, and an entry that PMD would
/// refuse, such as a date that is not written `YYYY-MM-DD`.
pub(crate) fn meta(text: &str, line: usize, notes: &mut Vec<Note>) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    // The key whose value is the list on the lines under it.
    let mut list: Option<&str> = None;
    // The key whose value is the text on the lines under it.
    let mut under: Option<Under<'_>> = None;
    let mut lines = text.lines().zip(line + 1..).peekable();
    while let Some((raw, line)) = lines.next() {
        let entry = raw.trim();
        if let Some(text) = &mut under {
            if entry.is_empty() {
                text.gap = !text.lines.is_empty();
                continue;
            }
            if raw.starts_with([' ', '\t']) {
                text.lost |= text.gap || text.kept && !text.lines.is_empty();
                text.gap = false;
                text.lines.push(entry);
                continue;
            }
            close(&mut entries, under.take(), notes);
        }
        if entry.is_empty() {
            continue;
        }
        if entry.starts_with('#') {
            note(notes, line, COMMENT);
            continue;
        }
        let item = entry.strip_prefix("- ").map(str::trim);
        let pair = entry
            .split_once(':')
            .filter(|_| !raw.starts_with([' ', '\t', '-']));
        match (pair, item, list) {
            (Some((key, value)), _, _) => {
                let key = key.trim().trim_matches(['"', '\'']);
                let value = value.trim();
                list = None;
                if value.is_empty() || value.starts_with('#') {
                    if !value.is_empty() {
                        note(notes, line, COMMENT);
                    }
                    list = Some(key);
                } else if let Some(kept) = text_mark(value) {
                    under = Some(Under {
                        key,
                        line,
                        kept,
                        lines: Vec::new(),
                        gap: false,
                        lost: false,
                    });
                } else if value.starts_with('[') {
                    // The list may go on over the lines under the key.
                    let (first, comment) = uncommented(value);
                    let mut whole = first.to_string();
                    let mut comments = Vec::from_iter(comment.then_some(line));
                    let mut ahead = lines.clone();
                    let mut end = bracket(&whole);
                    while end.is_none()
                        && let Some((raw, line)) =
                            ahead.next_if(|(raw, _)| raw.starts_with([' ', '\t', ']']))
                    {
                        let (part, comment) = uncommented(raw.trim());
                        comments.extend(comment.then_some(line));
                        whole.push(' ');
                        whole.push_str(part);
                        if part.contains(']') {
                            end = bracket(&whole);
                        }
                    }
                    match end {
                        Some(end) if whole[end..].trim().is_empty() => {
                            lines = ahead;
                            for line in comments {
                                note(notes, line, COMMENT);
                            }
                            for item in items(&whole[1..end - 1]) {
                                give(&mut entries, key, Value::read(item), line, notes);
                            }
                        }
                        // The start of a text that holds brackets.
                        _ => give(&mut entries, key, plain(value), line, notes),
                    }
                } else {
                    give(&mut entries, key, Value::read(value), line, notes);
                }
            }
            (None, Some(item), Some(key)) => {
                give(&mut entries, key, Value::item(item), line, notes)
            }
            _ => {
                // The items of a list go on after what one of them holds.
                list = list.filter(|_| raw.starts_with([' ', '\t']));
                note(
                    notes,
                    line,
                    "this line of the front matter is not `key: value`: it is left out",
                );
            }
        }
    }
    close(&mut entries, under, notes);
    entries
}

const COMMENT: &str = "a comment in the front matter is left out";

fn note(notes: &mut Vec<Note>, line: usize, text: &str) {
    notes.push(Note {
        line,
        text: text.to_string(),
    });
}

/// A value on one line, as YAML reads it.
struct Value {
    /// The text, unless it is something else, as `{a: b}` is.
    text: Option<String>,
    /// Whether a comment comes after it.
    comment: bool,
}

impl Value {
    fn read(value: &str) -> Self {
        if let Some((text, end)) = quoted(value)
            && ends(&value[end..])
        {
            return Self {
                text: Some(text.trim().to_string()),
                comment: !value[end..].trim().is_empty(),
            };
        }
        let mut value = plain(value);
        value.text = value.text.filter(|text| !text.starts_with(['{', '[']));
        value
    }

    /// The value of an item: `name: Ada` in it is no text.
    fn item(value: &str) -> Self {
        let mut read = Self::read(value);
        if !value.starts_with(['"', '\'']) {
            read.text = read
                .text
                .filter(|text| !text.contains(": ") && !text.ends_with(':'));
        }
        read
    }
}

/// Text with no quotes around it, up to a comment: a `#` after a space.
fn plain(value: &str) -> Value {
    let comment = value.match_indices('#').map(|(at, _)| at);
    let comment =
        { comment }.find(|&at| value[..at].is_empty() || value[..at].ends_with([' ', '\t']));
    let text = &value[..comment.unwrap_or(value.len())];
    Value {
        text: Some(text.trim_end().to_string()),
        comment: comment.is_some(),
    }
}

/// Whether nothing but a comment is left of a line.
fn ends(rest: &str) -> bool {
    rest.trim().is_empty() || rest.starts_with([' ', '\t']) && rest.trim_start().starts_with('#')
}

/// The text that a value has between the quotes it starts with, and where
/// it goes on after them. A line end written `\n` is a space, as an entry is
/// one line.
fn quoted(value: &str) -> Option<(String, usize)> {
    let mut chars = value.char_indices().peekable();
    let (_, quote) = chars.next().filter(|(_, ch)| matches!(ch, '"' | '\''))?;
    let mut out = String::new();
    while let Some((at, ch)) = chars.next() {
        match ch {
            // Between single quotes, two of them are one that is text.
            '\'' if quote == '\'' && chars.next_if(|(_, ch)| *ch == '\'').is_some() => {
                out.push('\'')
            }
            ch if ch == quote => return Some((out, at + 1)),
            '\\' if quote == '"' => {
                let (_, ch) = chars.next()?;
                let digits = match ch {
                    'x' => 2,
                    'u' => 4,
                    'U' => 8,
                    _ => 0,
                };
                out.push(match ch {
                    '"' | '\\' | '/' | ' ' => ch,
                    'n' | 'r' | 't' | 'N' | 'L' | 'P' => ' ',
                    '_' => '\u{a0}',
                    'x' | 'u' | 'U' => {
                        let number: String =
                            chars.by_ref().take(digits).map(|(_, ch)| ch).collect();
                        let whole = number.len() == digits;
                        let number = u32::from_str_radix(&number, 16).ok().filter(|_| whole)?;
                        char::from_u32(number).filter(|ch| !ch.is_control())?
                    }
                    _ => return None,
                });
            }
            ch => out.push(ch),
        }
    }
    None
}

/// A line of a list without the comment at its end, and whether it has one.
fn uncommented(line: &str) -> (&str, bool) {
    match marks(line).find(|(_, ch)| *ch == '#') {
        Some((at, _)) => (&line[..at], true),
        None => (line, false),
    }
}

/// Where the list in square brackets that a value starts with ends, if it
/// does.
fn bracket(value: &str) -> Option<usize> {
    let mut depth = 0;
    let end = marks(value).find(|(_, ch)| {
        match ch {
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            _ => {}
        }
        depth == 0
    });
    end.map(|(at, _)| at + 1)
}

/// The items of a list, from the text between its brackets.
fn items(inside: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (at, ch) in marks(inside) {
        match ch {
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&inside[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    out.push(&inside[start..]);
    let items = out.into_iter().map(str::trim);
    items.filter(|item| !item.is_empty()).collect()
}

/// The brackets and commas of a list that are not between quotes, and each
/// `#` that starts a comment. Quotes that are a value's start where it does.
fn marks(list: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut at = 0;
    let mut starts = true;
    std::iter::from_fn(move || {
        while let Some(ch) = list[at..].chars().next() {
            let here = at;
            if starts && let Some((_, end)) = quoted(&list[at..]) {
                at += end;
                starts = false;
                continue;
            }
            at += ch.len_utf8();
            let comment = ch == '#' && (here == 0 || list[..here].ends_with([' ', '\t']));
            let mark = comment || matches!(ch, '[' | ']' | '{' | '}' | ',');
            starts = mark || starts && ch.is_whitespace() || ch == ':';
            if mark {
                return Some((here, ch));
            }
        }
        None
    })
}

/// Text on the lines under its key.
struct Under<'a> {
    key: &'a str,
    /// The line of the key.
    line: usize,
    /// Whether YAML keeps its line ends, as after `|`, or makes spaces of
    /// them, as after `>`.
    kept: bool,
    lines: Vec<&'a str>,
    /// Whether a blank line came after the last of the lines.
    gap: bool,
    /// Whether one line holds less than the text: a line end that YAML
    /// keeps is a space in it.
    lost: bool,
}

/// Adds the entry of a value that is text, or a note that it is not.
fn give(
    entries: &mut Vec<(String, String)>,
    key: &str,
    value: Value,
    line: usize,
    notes: &mut Vec<Note>,
) {
    if value.comment {
        note(notes, line, COMMENT);
    }
    match value.text {
        Some(text) => add(entries, key, &text, line, notes),
        None => {
            let text = format!("a value of `{key}` is not text: it is left out");
            note(notes, line, &text);
        }
    }
}

/// Adds an entry, or a note that says why it is left out.
fn add(
    entries: &mut Vec<(String, String)>,
    key: &str,
    value: &str,
    line: usize,
    notes: &mut Vec<Note>,
) {
    let (mut key, mut value) = (key.to_string(), value.to_string());
    let mut taken = hidden::take(&mut key);
    hidden::take_into(&mut value, &mut taken);
    for text in taken.messages(true).into_iter().flatten() {
        notes.push(Note { line, text });
    }
    let (key, value) = (key.trim(), value.trim());
    let key = match key.to_ascii_lowercase().replace('_', "-").as_str() {
        "authors" => "author".to_string(),
        "keywords" => "keyword".to_string(),
        key => key.to_string(),
    };
    // An entry that is there already says nothing more, as an author
    // under `author` and again under `authors`.
    if entries.iter().any(|(k, v)| *k == key && v == value) {
        return;
    }
    let held = ONCE.contains(&key.as_str()) && entries.iter().any(|(k, _)| *k == key);
    let text = if held {
        format!("a file has one `{key}`: this one is left out")
    } else if !holds(&key, value) {
        format!("`{key}: {value}` is not a meta entry that PMD holds: it is left out")
    } else {
        entries.push((key, value.to_string()));
        return;
    };
    notes.push(Note { line, text });
}

/// Adds the entry of text that was on the lines under its key: the lines,
/// with a space between two of them.
fn close(entries: &mut Vec<(String, String)>, under: Option<Under<'_>>, notes: &mut Vec<Note>) {
    let Some(text) = under else { return };
    let before = entries.len();
    add(entries, text.key, &text.lines.join(" "), text.line, notes);
    if text.lost && entries.len() > before {
        let key = text.key;
        notes.push(Note {
            line: text.line,
            text: format!(
                "the lines of `{key}` are one line in its entry, with a space between them"
            ),
        });
    }
}

/// Whether a value says that the text is on the lines under the key: `>`,
/// after which YAML makes one line of them, or `|`, after which it keeps
/// them, with a sign or a digit after either and then nothing but a comment.
/// It gives whether the lines are kept.
fn text_mark(value: &str) -> Option<bool> {
    let kept = match value.chars().next()? {
        '>' => false,
        '|' => true,
        _ => return None,
    };
    let after = &value[1..];
    let marks = after.split([' ', '\t']).next().unwrap_or(after);
    let count = |is: fn(char) -> bool| marks.chars().filter(|&ch| is(ch)).count();
    let signs = count(|ch| matches!(ch, '+' | '-'));
    let digits = count(|ch| matches!(ch, '1'..='9'));
    let rest = after[marks.len()..].trim_start();
    let whole = signs + digits == marks.chars().count() && signs <= 1 && digits <= 1;
    (whole && (rest.is_empty() || rest.starts_with('#'))).then_some(kept)
}

/// Whether a file may have the entry: section 2.1 of `SPEC.md`.
fn holds(key: &str, value: &str) -> bool {
    let name = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let named = key.starts_with(|ch: char| ch.is_ascii_lowercase()) && key.bytes().all(name);
    let lone = !value.is_empty() && !value.contains(['\n', '\r']);
    let file = format!("%PMD-0.1\n%PMD:meta\n{key}: {value}\n%PMD:body\n%PMD:end\n");
    named && lone && pmd_parser::parse(&file).is_ok_and(|doc| pmd_parser::check(&doc).is_empty())
}
