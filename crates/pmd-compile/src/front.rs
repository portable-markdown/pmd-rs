//! Reads the block at the top of a Markdown file as meta entries.

use crate::read::Note;

/// The keys that a file has at most one entry for.
const ONCE: [&str; 4] = ["title", "date", "lang", "subject"];

/// The meta entries that the front matter gives. `line` is the line of the
/// `---` that opens it.
///
/// The front matter is read as lines of `key: value`, where the value may
/// be in quotes, a list in square brackets, or a list of `- item` lines
/// under the key. A list gives one entry for each item. Anything else that
/// YAML allows is left out, with a note, and so is an entry that PMD would
/// refuse, such as a date that is not written `YYYY-MM-DD`.
pub(crate) fn meta(text: &str, line: usize, notes: &mut Vec<Note>) -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = Vec::new();
    let mut add = |key: &str, value: &str, line: usize, notes: &mut Vec<Note>| {
        let key = match key.to_ascii_lowercase().replace('_', "-").as_str() {
            "authors" => "author".to_string(),
            "keywords" => "keyword".to_string(),
            key => key.to_string(),
        };
        let value = unquoted(value);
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
    };
    // The key whose value is the list on the lines under it.
    let mut list: Option<&str> = None;
    for (index, raw) in text.lines().enumerate() {
        let line = line + 1 + index;
        let entry = raw.trim();
        if entry.is_empty() || entry.starts_with('#') {
            continue;
        }
        let item = entry.strip_prefix("- ").map(str::trim);
        let pair = entry
            .split_once(':')
            .filter(|_| !raw.starts_with([' ', '\t', '-']));
        match (pair, item, list) {
            (Some((key, value)), _, _) => {
                let (key, value) = (key.trim(), value.trim());
                list = None;
                let items = value
                    .strip_prefix('[')
                    .and_then(|rest| rest.strip_suffix(']'));
                if value.is_empty() {
                    list = Some(key);
                } else if let Some(items) = items {
                    let items = items.split(',').map(str::trim);
                    items
                        .filter(|item| !item.is_empty())
                        .for_each(|item| add(key, item, line, notes));
                } else {
                    add(key, value, line, notes);
                }
            }
            (None, Some(item), Some(key)) => add(key, item, line, notes),
            _ => {
                list = None;
                let text = "this line of the front matter is not `key: value`: it is left out";
                notes.push(Note {
                    line,
                    text: text.to_string(),
                });
            }
        }
    }
    entries
}

/// A value without the quotes around it.
fn unquoted(value: &str) -> &str {
    let inside = |quote: char| {
        let rest = value.strip_prefix(quote)?.strip_suffix(quote)?;
        (!rest.contains(quote)).then_some(rest.trim())
    };
    inside('"').or_else(|| inside('\'')).unwrap_or(value)
}

/// Whether a file may have the entry: section 2.1 of `SPEC.md`.
fn holds(key: &str, value: &str) -> bool {
    let name = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let named = key.starts_with(|ch: char| ch.is_ascii_lowercase()) && key.bytes().all(name);
    let lone = !value.is_empty() && !value.contains(['\n', '\r']);
    let file = format!("%PMD-0.1\n%PMD:meta\n{key}: {value}\n%PMD:body\n%PMD:end\n");
    named && lone && pmd_parser::parse(&file).is_ok_and(|doc| pmd_parser::check(&doc).is_empty())
}
