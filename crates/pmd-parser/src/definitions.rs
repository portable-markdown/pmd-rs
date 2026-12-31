//! The definitions that links and images by reference name: section 3.1 of
//! `SPEC.md`, which follows CommonMark. A definition is a label, a colon, a
//! target and a title, at the start of a paragraph.

use std::cell::Cell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use crate::ast::Definition;
use crate::inline::{skip_blank, target_at, title_at};

/// A label holds this many characters at most.
const MAX_LABEL: usize = 999;

/// The definitions of a body, in the order they are written, and the target
/// and the title that each label names.
#[derive(Default)]
pub(crate) struct Definitions {
    list: Vec<Definition>,
    /// Where the first definition of each label is in the list, by the label
    /// as two spellings of it are compared.
    first: HashMap<String, usize>,
    /// Which of the list a link or an image has named.
    named: Vec<Cell<bool>>,
}

impl Definitions {
    pub(crate) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The definition that a label names, with the label as it is written
    /// between its brackets: its place in the list, its target and its title.
    pub(crate) fn get(&self, label: &str) -> Option<(usize, &str, &str)> {
        if label.len() > 4 * MAX_LABEL {
            return None;
        }
        let &at = self.first.get(&normalized(label))?;
        let found = &self.list[at];
        Some((at, &found.target, &found.title))
    }

    /// Says that a link or an image names the definition at this place of the
    /// list, if it names one.
    pub(crate) fn mark(&self, at: Option<usize>) {
        if let Some(at) = at {
            self.named[at].set(true);
        }
    }

    /// The definitions that `text` starts with, where `text` is the lines of
    /// a paragraph and the first of them is line `line`: each is added, and
    /// what is returned is where the text of the paragraph starts. Of two
    /// definitions of one label, the first is the one that counts.
    pub(crate) fn leading(&mut self, text: &str, mut line: usize) -> usize {
        let mut at = 0;
        while let Some((label, target, title, end)) = definition(text, at) {
            let first = match self.first.entry(normalized(label)) {
                Entry::Occupied(first) => Some(self.list[*first.get()].line),
                Entry::Vacant(first) => {
                    first.insert(self.list.len());
                    None
                }
            };
            self.list.push(Definition {
                line,
                name: label.to_string(),
                target,
                title,
                first,
                used: false,
            });
            self.named.push(Cell::new(false));
            line += text[at..end].matches('\n').count();
            at = end;
        }
        at
    }

    /// The definitions, each with whether a link or an image named it.
    pub(crate) fn into_list(self) -> Vec<Definition> {
        let mut list = self.list;
        for (definition, named) in list.iter_mut().zip(&self.named) {
            definition.used = named.get();
        }
        list
    }
}

/// A label as two spellings of it are compared: with one space for the
/// spaces, the tabs and the line ends inside it, and with no difference of
/// case, as the case folding of Unicode has it. Each letter is made small and
/// then capital, which gives two letters the same spelling where that folding
/// does, but for the i without a dot, which it keeps apart from the others.
fn normalized(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    for word in label
        .split([' ', '\t', '\n'])
        .filter(|word| !word.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        for ch in word.chars() {
            match ch {
                'ı' => out.push(ch),
                _ => out.extend(ch.to_lowercase().flat_map(char::to_uppercase)),
            }
        }
    }
    out
}

/// Where the label that starts at `at` with its `[` ends, after its `]`. A
/// label holds no bracket without a backslash before it, and something that
/// is not a space, a tab or a line end.
pub(crate) fn label_at(src: &str, at: usize) -> Option<usize> {
    let b = src.as_bytes();
    if b.get(at) != Some(&b'[') {
        return None;
    }
    let (mut i, mut chars, mut blank) = (at + 1, 0, true);
    loop {
        match *b.get(i)? {
            b']' => return (!blank).then_some(i + 1),
            b'[' => return None,
            b'\\' if matches!(b.get(i + 1), Some(b'[' | b']' | b'\\')) => {
                (i, chars, blank) = (i + 2, chars + 2, false);
            }
            c => {
                // A byte that goes on with a character is not one more.
                chars += usize::from(c & 0xC0 != 0x80);
                blank &= matches!(c, b' ' | b'\t' | b'\n');
                i += 1;
            }
        }
        if chars > MAX_LABEL {
            return None;
        }
    }
}

/// The definition that starts on the line at `at`: its label as it is
/// written, its target, its title, and where the next line starts. The
/// target can be on the line after the colon, and the title on the line
/// after the target. A title with something after it on its line is no
/// title: if it has a line of its own, the definition ends before it.
fn definition(text: &str, at: usize) -> Option<(&str, String, String, usize)> {
    let b = text.as_bytes();
    let blanks = |at: usize| {
        at + b[at..]
            .iter()
            .take_while(|c| matches!(c, b' ' | b'\t'))
            .count()
    };
    // Where the next line starts, if nothing is left of this one at `at`.
    let line_end = |at: usize| {
        let end = blanks(at);
        match b.get(end) {
            None => Some(end),
            Some(b'\n') => Some(end + 1),
            Some(_) => None,
        }
    };
    let start = blanks(at);
    let close = label_at(text, start)?;
    if b.get(close) != Some(&b':') {
        return None;
    }
    let from = skip_blank(b, close + 1);
    let (target, end) = target_at(text, from)?;
    // A target that is not between `<` and `>` is not empty.
    if end == from {
        return None;
    }
    let label = &text[start + 1..close - 1];
    let after = skip_blank(b, end);
    if after > end
        && let Some((title, close)) = title_at(text, after)
        && let Some(next) = line_end(close)
    {
        return Some((label, target, title, next));
    }
    line_end(end).map(|next| (label, target, String::new(), next))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definitions that a text starts with, and what is left of it.
    fn read(text: &str) -> (Vec<(String, String, String)>, &str) {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some((label, target, title, end)) = definition(text, at) {
            found.push((label.to_string(), target, title));
            at = end;
        }
        (found, &text[at..])
    }

    fn one(label: &str, target: &str, title: &str) -> Vec<(String, String, String)> {
        vec![(label.to_string(), target.to_string(), title.to_string())]
    }

    #[test]
    fn a_definition_is_a_label_a_target_and_a_title() {
        assert_eq!(read("[a]: b:c"), (one("a", "b:c", ""), ""));
        assert_eq!(read("[a]: b:c \"d e\""), (one("a", "b:c", "d e"), ""));
        assert_eq!(read("[a]: <b c> 'd'"), (one("a", "b c", "d"), ""));
        assert_eq!(read("[a]: <> (d)"), (one("a", "", "d"), ""));
        assert_eq!(read("  [a]:\tb:c  \nmore"), (one("a", "b:c", ""), "more"));
        // Each part can be on a line of its own, and a title can take lines.
        assert_eq!(
            read("[a\nb]:\n  c:d\n  'e\nf'\nmore"),
            (one("a\nb", "c:d", "e\nf"), "more")
        );
        assert_eq!(read(r"[a\]]: b\*c&amp;"), (one(r"a\]", "b*c&", ""), ""));
        let two = read("[a]: b\n[c]: d\ntext");
        assert_eq!(two.0.len(), 2);
        assert_eq!(two.1, "text");
    }

    #[test]
    fn what_is_no_definition_is_text() {
        for text in [
            "[a] : b",
            "[a]:",
            "[a]: ",
            "[a]:\n",
            "[]: b",
            "[ ]: b",
            "[a[b]: c",
            "[a]: b c",
            "[a]: b \"c\" d",
            "[a]: <b>\"c\"",
            "[a]: b(c",
            "[a]: b)",
            "[a]: <b\nc>",
            "a [b]: c",
            "\\[a]: b",
        ] {
            assert_eq!(read(text), (vec![], text), "{text:?}");
        }
        // A title that is not one, on a line of its own, is text after the
        // definition.
        assert_eq!(read("[a]: b\n\"c\" d"), (one("a", "b", ""), "\"c\" d"));
        assert_eq!(read("[a]: b\n'c"), (one("a", "b", ""), "'c"));
        // A label holds 999 characters at most.
        let long = |n: usize| format!("[{}]: b", "é".repeat(n));
        assert_eq!(read(&long(999)).0.len(), 1);
        assert_eq!(read(&long(1000)).0.len(), 0);
    }

    #[test]
    fn a_label_is_found_whatever_its_case_and_its_spaces() {
        let mut definitions = Definitions::default();
        let text = "[Ab  c]: one\n[AB C]: two\n[ẞ]: three\n";
        assert_eq!(definitions.leading(text, 1), text.len());
        let target = |label: &str| definitions.get(label).map(|(_, target, _)| target);
        assert_eq!(target("ab c"), Some("one"));
        assert_eq!(target(" aB\n\tC "), Some("one"));
        assert_eq!(target("SS"), Some("three"));
        assert_eq!(target("ss"), Some("three"));
        assert_eq!(target("ß"), Some("three"));
        assert_eq!(target("abc"), None);
        assert_eq!(target(r"ab\ c"), None);
        // The i without a dot is a letter of its own.
        let mut dotless = Definitions::default();
        dotless.leading("[ı]: one\n[I]: two", 1);
        assert_eq!(dotless.get("ı").map(|found| found.1), Some("one"));
        assert_eq!(dotless.get("i").map(|found| found.1), Some("two"));
    }

    #[test]
    fn each_definition_has_its_line_its_first_and_whether_it_is_named() {
        let mut definitions = Definitions::default();
        let text = "[a]: one\n[b]:\n  two\n  'title'\n[A]: three\n[c]: four\ntext";
        assert_eq!(definitions.leading(text, 7), text.len() - 4);
        let place = |label: &str| definitions.get(label).map(|found| found.0);
        definitions.mark(place("B"));
        definitions.mark(place("d"));
        let list = definitions.into_list();
        let seen: Vec<_> = list
            .iter()
            .map(|d| (d.line, d.name.as_str(), d.first, d.used))
            .collect();
        assert_eq!(
            seen,
            [
                (7, "a", None, false),
                (8, "b", None, true),
                (11, "A", Some(7), false),
                (12, "c", None, false)
            ]
        );
        assert_eq!(
            (list[1].target.as_str(), list[1].title.as_str()),
            ("two", "title")
        );
    }
}
