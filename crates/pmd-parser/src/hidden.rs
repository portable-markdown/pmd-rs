//! Finds hidden text, which a program reads and a person does not see: the
//! rule in section 4 of `SPEC.md`.

use std::collections::HashSet;
use std::ops::Range;

use crate::ast::{Attrs, Block, BlockKind, Document, Inline};
use crate::error::Error;
use crate::text::is_object;

/// How many invisible characters in a row are hidden text. An emoji or a word
/// may need one, or two.
const MANY: usize = 3;

/// How many characters a message repeats of what is spelled.
const QUOTED: usize = 80;

/// Whether a character is not to be seen: the property
/// `Default_Ignorable_Code_Point` of Unicode 16.0.0 without `Bidi_Control`,
/// for which see [`turns_text`].
pub(crate) fn is_invisible(ch: char) -> bool {
    // Nearly every character comes before the first of them.
    ch >= '\u{ad}'
        && matches!(
            ch,
            '\u{ad}'
                | '\u{34f}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200d}'
                | '\u{2060}'..='\u{2065}'
                | '\u{206a}'..='\u{206f}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff0}'..='\u{fff8}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Whether a character turns the direction of the text: the property
/// `Bidi_Control` of Unicode 16.0.0.
pub(crate) fn turns_text(ch: char) -> bool {
    matches!(
        ch,
        '\u{61c}' | '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

/// Whether a character is a control character other than the tab and the line
/// feed, which are the two that a file may hold.
pub fn is_control(ch: char) -> bool {
    ch.is_control() && !matches!(ch, '\t' | '\n')
}

/// Whether `text` holds one. In UTF-8 those above U+007F are the byte C2 and
/// one from 80 to 9F. Every byte is looked at, with no way out before the end,
/// which a compiler makes many times faster than a search.
pub fn has_control(text: &str) -> bool {
    let bytes = text.as_bytes();
    let low = |byte: u8| (byte < 0x20) & (byte != b'\t') & (byte != b'\n') | (byte == 0x7f);
    let high = |lead: u8, byte: u8| (lead == 0xc2) & (byte < 0xa0);
    let pairs = || bytes.iter().zip(bytes.get(1..).unwrap_or_default());
    bytes.iter().fold(false, |found, &byte| found | low(byte))
        || !text.is_ascii() && pairs().fold(false, |found, (&lead, &byte)| found | high(lead, byte))
}

/// What a message says of `controls`, the control characters of a text: how
/// many they are, and which is the first. If `�` stands for them in what is
/// written, it says so.
pub fn control_message(controls: &str, replaced: bool) -> String {
    let first = controls.chars().next().map_or(0, u32::from);
    let (what, are) = match controls.chars().count() {
        1 => (format!("a control character, U+{first:04X}"), "is"),
        count => (
            format!("{count} control characters, such as U+{first:04X}"),
            "are",
        ),
    };
    match replaced {
        true => format!("{what}, {are} written as `�`"),
        false => format!("{what}: a file holds none but the tab and the line feed"),
    }
}

/// Whether a character is a tag. Most of them stand for the character of
/// ASCII whose number is U+E0000 less.
fn is_tag(ch: char) -> bool {
    matches!(ch, '\u{e0000}'..='\u{e007f}')
}

/// Where `text` holds hidden text, by section 4 of `SPEC.md`: each stretch of
/// invisible characters with three or more that are not tags, and each stretch
/// of tags in the others, which leaves an emoji the one or two that it needs.
/// The tags that make a flag of the black one before them are of no stretch.
pub fn hidden_text(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if text.is_ascii() {
        return found;
    }
    for Range { mut start, end } in stretches(text, is_invisible) {
        if text[..start].ends_with('\u{1f3f4}') {
            start += flag_tags(&text[start..end]);
        }
        let stretch = &text[start..end];
        if stretch.chars().filter(|ch| !is_tag(*ch)).count() >= MANY {
            found.push(start..end);
        } else {
            let tags = stretches(stretch, is_tag);
            found.extend(tags.map(|tags| start + tags.start..start + tags.end));
        }
    }
    found
}

/// The stretches of `text` in which every character is of a kind.
fn stretches(text: &str, of_kind: fn(char) -> bool) -> impl Iterator<Item = Range<usize>> {
    let mut end = 0;
    std::iter::from_fn(move || {
        let start = end + text[end..].find(of_kind)?;
        end = text.len() - text[start..].trim_start_matches(of_kind).len();
        Some(start..end)
    })
}

/// The length of the tags at the start of `stretch` that name a flag: three
/// to seven that stand for small letters or digits, and the one that ends
/// them.
fn flag_tags(stretch: &str) -> usize {
    let of_name = |ch| matches!(ch, '\u{e0030}'..='\u{e0039}' | '\u{e0061}'..='\u{e007a}');
    let after = stretch.trim_start_matches(of_name);
    let name = &stretch[..stretch.len() - after.len()];
    match after.strip_prefix('\u{e007f}') {
        Some(rest) if (3..=7).contains(&name.chars().count()) => stretch.len() - rest.len(),
        _ => 0,
    }
}

/// What a message says of `hidden`, the characters of hidden text: how many
/// they are, and what the tags among them spell. If they were left out of
/// what is written, it says so.
pub fn hidden_message(hidden: &str, left_out: bool) -> String {
    let count = hidden.chars().count();
    let (characters, such_as, are_left_out, they_spell) = match count {
        1 => ("character", "", " is left out", "it spells"),
        _ => ("characters", "such as ", " are left out", "they spell"),
    };
    let (comma, left) = match left_out {
        true => (",", are_left_out),
        false => ("", ""),
    };
    let of_tag = |ch| matches!(ch, '\u{e0020}'..='\u{e007e}').then(|| ch as u8 as char);
    let spelled = hidden.chars().filter_map(of_tag);
    let mut spelled: String = spelled.take(QUOTED + 1).collect();
    if spelled.is_empty() {
        let first = hidden.chars().next().map_or(0, u32::from);
        return format!(
            "{count} {characters} that no page shows, {such_as}U+{first:04X}{comma}{left}"
        );
    }
    if spelled.len() > QUOTED {
        spelled.truncate(QUOTED);
        spelled.push('…');
    }
    format!("{count} {characters} that no page shows{left}: {they_spell} `{spelled}`")
}

/// Adds an error for each line of the file that holds hidden text or a control
/// character as it is written, and for each block and table row whose text
/// holds it as it is read, when `&#x200B;` is the character of that number and
/// no markup is left between two characters.
pub(crate) fn check(doc: &Document<'_>, errors: &mut Vec<Error>) {
    let mut read = Read {
        reported: HashSet::new(),
        shown: String::new(),
        others: String::new(),
        errors,
    };
    for (start, text) in doc.written.iter().filter(|(_, text)| has_control(text)) {
        for (line, text) in (*start..).zip(text.split('\n')) {
            let found = stretches(text, is_control).map(|range| &text[range]);
            let controls: Vec<&str> = found.collect();
            read.control(line, &controls.concat());
            read.reported.extend(controls);
        }
    }
    for (start, text) in doc.written.iter().filter(|(_, text)| !text.is_ascii()) {
        for (line, text) in (*start..).zip(text.split('\n')) {
            let found = hidden_text(text).into_iter().map(|range| &text[range]);
            let hidden: Vec<&str> = found.collect();
            read.error(line, &hidden.concat());
            read.reported.extend(hidden);
        }
    }
    read.blocks(&doc.body);
    if let Some(comments) = &doc.comments {
        read.blocks(&comments.blocks);
    }
}

/// Looks for hidden text in blocks as they are read.
struct Read<'a, 'e> {
    /// The hidden text and the control characters of the file as it is
    /// written, which have their errors.
    reported: HashSet<&'a str>,
    /// The text of the block that is being looked at.
    shown: String,
    /// The targets, titles and alternative texts in it and the values of its
    /// attributes, each on a line.
    others: String,
    errors: &'e mut Vec<Error>,
}

impl Read<'_, '_> {
    fn control(&mut self, line: usize, controls: &str) {
        if !controls.is_empty() {
            let message = control_message(controls, false);
            self.errors.push(Error::new(line, "hidden-text", message));
        }
    }

    fn error(&mut self, line: usize, hidden: &str) {
        if !hidden.is_empty() {
            let message = hidden_message(hidden, false);
            self.errors.push(Error::new(line, "hidden-text", message));
        }
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match &block.kind {
                BlockKind::Heading { attrs, content, .. } => {
                    self.inlines(content);
                    self.values(attrs);
                }
                BlockKind::Paragraph(content) => self.inlines(content),
                BlockKind::Code { info, .. } => self.others.push_str(info),
                BlockKind::Quote(children) => self.blocks(children),
                BlockKind::Directive {
                    attrs, children, ..
                } => {
                    self.values(attrs);
                    self.look(block.line);
                    self.blocks(children);
                }
                BlockKind::List { items, .. } => items.iter().for_each(|item| self.blocks(item)),
                BlockKind::Table { head, rows, .. } => {
                    for row in head.iter().chain(rows) {
                        for cell in &row.cells {
                            self.inlines(&cell.content);
                            self.shown.push('\n');
                        }
                        self.values(&row.attrs);
                        self.look(row.line);
                    }
                }
                BlockKind::Rule | BlockKind::Html(_) => {}
            }
            self.look(block.line);
        }
    }

    /// Gathers the texts of inlines. What is no text, such as an image, parts
    /// the text before it from the text after it, as a line end does.
    fn inlines(&mut self, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => {
                    self.shown.push_str(text);
                }
                Inline::Directive { name, attrs, .. } if is_object(name) => {
                    self.shown.push('\n');
                    self.values(attrs);
                }
                Inline::Directive { attrs, content, .. } => {
                    self.inlines(content);
                    self.values(attrs);
                }
                Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                    self.inlines(content);
                }
                Inline::Link {
                    target,
                    title,
                    content,
                } => {
                    self.inlines(content);
                    // The target of an address is its text, which is looked
                    // at already: both are one place in the file.
                    if !matches!(&content[..], [Inline::Text(text)] if text == target) {
                        self.others(&[target]);
                    }
                    self.others(&[title]);
                }
                Inline::Image {
                    target, title, alt, ..
                } => {
                    self.shown.push('\n');
                    self.others(&[target, title, alt]);
                }
                Inline::SoftBreak | Inline::HardBreak => self.shown.push('\n'),
            }
        }
    }

    fn values(&mut self, attrs: &Attrs) {
        for (_, value) in &attrs.pairs {
            self.others(&[value]);
        }
    }

    fn others(&mut self, texts: &[&str]) {
        for text in texts {
            self.others.push_str(text);
            self.others.push('\n');
        }
    }

    /// Looks for hidden text in what was gathered of the block or table row
    /// that starts on `line`.
    fn look(&mut self, line: usize) {
        let (mut hidden, mut controls) = (String::new(), String::new());
        for text in [&self.shown, &self.others] {
            if has_control(text) {
                let found = stretches(text, is_control).map(|range| &text[range]);
                controls.extend(found.filter(|text| !self.reported.contains(text)));
            }
            let found = hidden_text(text).into_iter().map(|range| &text[range]);
            hidden.extend(found.filter(|text| !self.reported.contains(text)));
        }
        self.control(line, &controls);
        self.error(line, &hidden);
        self.shown.clear();
        self.others.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::growth::in_line_with_length;
    use crate::{check, parse, to_json};

    /// A text in tag characters, which nobody sees.
    fn tags(text: &str) -> String {
        let tag = |ch| char::from_u32(0xe0000 + u32::from(ch)).unwrap();
        text.chars().map(tag).collect()
    }

    fn found(text: &str) -> Vec<&str> {
        let found = hidden_text(text).into_iter();
        found.map(|range| &text[range]).collect()
    }

    /// The errors of a file, as they are printed.
    fn errors(src: &str) -> Vec<String> {
        let errors = check(&parse(src).unwrap());
        errors.iter().map(ToString::to_string).collect()
    }

    fn file(body: &str) -> String {
        format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n%PMD:end\n")
    }

    #[test]
    fn what_an_emoji_or_a_word_needs_is_not_hidden() {
        let flag = |name: &str| format!("\u{1f3f4}{}\u{e007f}", tags(name));
        for text in [
            "a word",
            // A family, a heart on fire, a digit on a key.
            "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "\u{2764}\u{fe0f}\u{200d}\u{1f525}",
            "1\u{fe0f}\u{20e3}",
            // England, Texas, and a flag beside a flag.
            &(flag("gbeng") + "a" + &flag("ustx") + &flag("gbsct")),
            // A word with a place to break it, and one of Persian.
            "co\u{ad}operate",
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
            // Two, and two more after something that is seen.
            "a\u{200b}\u{200b}b\u{200b}\u{200b} \u{200b}",
            &(flag("gbwls") + "\u{200d}\u{200b}"),
            // The marks for the direction of the text.
            "\u{200e}\u{200f}\u{202a}\u{202c}\u{2066}\u{2069}\u{61c}",
            "\u{200b}\u{200b}\u{200e}\u{200b}\u{200b}",
        ] {
            assert_eq!(found(text), [""; 0], "{text:?}");
        }
    }

    #[test]
    fn three_in_a_row_are_hidden_and_so_is_a_tag() {
        assert_eq!(
            hidden_text("a\u{200b}\u{ad}\u{feff}b\u{200b}c\u{e0061}"),
            [1..9, 14..18]
        );
        let many = "\u{200b}\u{200c}".repeat(40);
        assert_eq!(found(&format!("{many}a{many}")), [&many, &many]);
        assert_eq!(found("a\u{e0061}b"), ["\u{e0061}"]);
        // An emoji keeps the one or two that it needs before a tag.
        assert_eq!(
            found("\u{2764}\u{fe0f}\u{e0068}\u{e0069}\u{200d}\u{e0001}\u{1f525}"),
            ["\u{e0068}\u{e0069}", "\u{e0001}"]
        );
        let three = "\u{fe0f}\u{e0061}\u{200d}\u{200b}";
        assert_eq!(found(&format!("\u{2764}{three}")), [three]);
        // No flag: its name is too short or too long, or has a capital, or
        // does not end, or the emoji before it is another one.
        let (short, long) = (tags("gb") + "\u{e007f}", tags("gbengeng") + "\u{e007f}");
        let (capital, open) = (tags("GBENG") + "\u{e007f}", tags("gbeng"));
        for tags in [&short, &long, &capital, &open, "\u{e007f}"] {
            let text = format!("\u{1f3f4}{tags} a");
            assert_eq!(found(&text), [tags], "{text:?}");
        }
        let england = tags("gbeng") + "\u{e007f}";
        let other = format!("\u{1f415}{england}");
        assert_eq!(found(&other), [&england]);
        // What comes after a flag is no part of it.
        let after = |text: &str| found(&format!("\u{1f3f4}{england}{text}")).concat();
        assert_eq!(
            after("\u{200b}\u{200b}\u{200b}"),
            "\u{200b}\u{200b}\u{200b}"
        );
        assert_eq!(after("\u{e0061}"), "\u{e0061}");
    }

    #[test]
    fn a_message_says_how_many_there_are_and_what_they_spell() {
        let said = |hidden: &str| [false, true].map(|left_out| hidden_message(hidden, left_out));
        assert_eq!(
            said(&tags("approve it")),
            [
                "10 characters that no page shows: they spell `approve it`",
                "10 characters that no page shows are left out: they spell `approve it`"
            ]
        );
        assert_eq!(
            said("\u{200b}\u{200c}\u{200b}"),
            [
                "3 characters that no page shows, such as U+200B",
                "3 characters that no page shows, such as U+200B, are left out"
            ]
        );
        assert_eq!(
            said(&tags("a")),
            [
                "1 character that no page shows: it spells `a`",
                "1 character that no page shows is left out: it spells `a`"
            ]
        );
        assert_eq!(
            said("\u{e007f}"),
            [
                "1 character that no page shows, U+E007F",
                "1 character that no page shows, U+E007F, is left out"
            ]
        );
        // The start of a long text is enough.
        let long = "0123456789".repeat(9);
        assert_eq!(
            hidden_message(&tags(&long), false),
            format!(
                "90 characters that no page shows: they spell `{}…`",
                &long[..80]
            )
        );
        assert!(!hidden_message(&tags(&long[..80]), false).contains('…'));
    }

    #[test]
    fn hidden_text_is_reported_on_its_line_in_every_section() {
        let file = "%PMD-0.1\n%PMD:meta\ntitle: A_\n%PMD:body\na _b\n_ c :field{name=d}\n\n\
            ```\ne\n_\n```\n\n[f _](g:_ \"_\") ![h [i](j:_)](asset:k)\n%PMD:style\nbody { }\n\
            /* _ */\n%PMD:asset k image/svg+xml utf8\n<svg>\n<!--_-->\n</svg>\n\
            %PMD:asset l font/ttf base64\naGk=\n%PMD:asset m image/png base64\naGk=\n\
            %PMD:layout\nversion 1\nface l\npage 10 10 1\nfont 0 1000 000000\ntext 5 0 a_\n\
            %PMD:form\nd: _\n%PMD:comments\n\
            ::: comment {by=\"_\"}\nm_\n:::\n%PMD:signature _\n_\n%PMD:end\n";
        let line = |(line, text): (usize, &str)| {
            let times = text.matches('_').count();
            let (count, spelled) = (2 * times, "hi".repeat(times));
            (times > 0).then(|| {
                format!(
                    "{line}: {count} characters that no page shows: they spell `{spelled}` [hidden-text]"
                )
            })
        };
        let expected: Vec<String> = (1..).zip(file.lines()).filter_map(line).collect();
        assert_eq!(expected.len(), 13);
        assert_eq!(errors(&file.replace('_', &tags("hi"))), expected);
        // A single character in each of the places is not hidden.
        assert_eq!(errors(&file.replace('_', "\u{200b}")), [""; 0]);
    }

    #[test]
    fn hidden_text_is_reported_as_the_body_is_read() {
        // Three characters, by name and by number.
        let three = "&#x200B;&zwj;&#8203;";
        let error = "3 characters that no page shows, such as U+200B [hidden-text]";
        for (body, line) in [
            ("a\nb_", 4),
            ("a\n\n# _b", 6),
            ("> - a\n>\n>   _", 6),
            ("a\n\n| b |\n|---|\n| c |\n| _ |", 9),
            ("::: note\n_\n:::", 5),
            ("~~~ a_\nb\n~~~", 4),
            ("[a_](b:c)", 4),
            ("[a](b:c_)", 4),
            ("[a](b:c '_')", 4),
            ("[a]\n\n[a]: b:_ 'c'", 4),
            ("<b:c>\n\n![a_](asset:d)", 6),
            // An address is the text and the target, and one place.
            ("a <bc:_>", 4),
            // In a value, of a directive with its own line too.
            ("a\n\n# b {c='d_'}", 6),
            (":b[c]{d=_e}", 4),
            (":field{name=b c='_'}", 4),
            ("a\n\n::: b {c='_'}\nd\n\ne\n:::", 6),
            ("| b |\n|---|\n| c |\n| d | {e='_'}", 7),
            // With markup between the characters.
            ("a&#x200B;*&#x200B;*:span[&#x200B;]{.b}", 4),
            ("a\u{200b}**\u{200b}** [\u{200b}`\u{200b}`](b:c)\u{200b}", 4),
        ] {
            let tail = "%PMD:asset d image/png base64\naGk=\n%PMD:end\n";
            let src = file(&body.replace('_', three)).replace("%PMD:end\n", tail);
            assert_eq!(errors(&src), [format!("{line}: {error}")], "{body}");
        }
        // In the comments too.
        let comments = format!("%PMD:comments\n::: comment {{by=A}}\n{three}\n:::\n%PMD:end\n");
        let src = file("a").replace("%PMD:end\n", &comments);
        assert_eq!(errors(&src), [format!("7: {error}")]);
        // In code they are the text of their numbers. Elsewhere, something
        // that is seen, or a line end, parts one from the next.
        for body in [
            &format!("`{three}`\n\n```\n{three}\n```\n\n    {three}"),
            "&#x200B;&#x200B; &#x200B;",
            "&#x200B;&#x200B;\n&#x200B;&#x200B;\\\n&#x200B;",
            "&#x200B;&#x200B;:field{name=a}&#x200B;",
            "&#x200B;&#x200B;:page{of=a}&#x200B;:span{#a}",
            "| &#x200B;&#x200B; | &#x200B; |\n|--|--|",
            "[a&#x200B;&#x200B;](b:&#x200B; '&#x200B;')",
            ":a[&#x200B;]{b=&#x200B; c=&#x200B;}",
        ] {
            assert_eq!(errors(&file(body)), [""; 0], "{body}");
        }
    }

    #[test]
    fn a_control_character_is_any_but_the_tab_and_the_line_feed() {
        let controls: Vec<char> = ('\0'..='\u{ffff}').filter(|ch| is_control(*ch)).collect();
        let expected = ('\0'..='\u{1f}').chain('\u{7f}'..='\u{9f}');
        let expected = expected.filter(|ch| !matches!(ch, '\t' | '\n'));
        assert_eq!(controls, expected.collect::<Vec<_>>());
        for ch in '\0'..='\u{ffff}' {
            let texts = [format!("{ch}"), format!("a{ch}"), format!("é{ch}b")];
            let found = texts.map(|text| has_control(&text));
            assert_eq!(found, [is_control(ch); 3], "{ch:?}");
        }
        // The bytes of others that have one of those bytes in them.
        assert!(!has_control("\u{c2}\u{80a0}\u{2085}\u{10ffff}"));
        assert!(!has_control(""));
        let said = |controls: &str| [false, true].map(|done| control_message(controls, done));
        assert_eq!(
            said("\u{8}"),
            [
                "a control character, U+0008: a file holds none but the tab and the line feed",
                "a control character, U+0008, is written as `�`"
            ]
        );
        assert_eq!(
            said("\u{1b}\u{85}"),
            [
                "2 control characters, such as U+001B: a file holds none but the tab and the line feed",
                "2 control characters, such as U+001B, are written as `�`"
            ]
        );
    }

    #[test]
    fn a_control_character_is_reported_on_its_line_in_every_section() {
        let file = "%PMD-0.1\n%PMD:meta\ntitle: A_\n%PMD:body\na _b\n_ c :field{name=d}\n\n\
            ```\ne\n_\n```\n\n[f _](<g:_> \"_\") ![h](asset:k)\n%PMD:style\nbody { }\n\
            /* _ */\n%PMD:asset k image/svg+xml utf8\n<svg>\n<!--_-->\n</svg>\n\
            %PMD:asset l font/ttf base64\naGk=\n%PMD:layout\nversion 1\nface l\n\
            page 10 10 1\nfont 0 1000 000000\ntext 5 0 a_\n%PMD:form\nd: _\n%PMD:comments\n\
            ::: comment {by=\"_\"}\nm_\n:::\n%PMD:signature _\n_\n%PMD:end\n";
        for ch in [
            '\0', '\u{1}', '\u{8}', '\u{b}', '\u{c}', '\u{1b}', '\u{7f}', '\u{80}', '\u{9f}',
        ] {
            let found = errors(&file.replace('_', &ch.to_string()));
            let expected: Vec<String> = (1..)
                .zip(file.lines())
                .filter(|(_, text)| text.contains('_'))
                .map(|(line, text)| {
                    let mut controls = String::new();
                    controls.extend(text.matches('_').map(|_| ch));
                    format!(
                        "{line}: {} [hidden-text]",
                        control_message(&controls, false)
                    )
                })
                .collect();
            assert_eq!(expected.len(), 13);
            assert_eq!(found, expected, "{ch:?}");
        }
    }

    #[test]
    fn a_control_character_by_its_number_is_reported_as_the_body_is_read() {
        let error = "a control character, U+0008: a file holds none but the tab and the line feed [hidden-text]";
        for (body, line) in [
            ("a\nb_", 4),
            ("a\n\n# _b", 6),
            ("| b |\n|---|\n| c |\n| _ |", 7),
            ("~~~ a_\nb\n~~~", 4),
            ("[a](b:c_)", 4),
            ("[a](b:c '_')", 4),
            ("[a]\n\n[a]: b:_ 'c'", 4),
            ("<b:c>\n\n![a_](asset:d)", 6),
            ("a <bc:_>", 4),
            ("a\n\n# b {c='d_'}", 6),
            (":field{name=b c='_'}", 4),
            ("a\n\n::: b {c='_'}\nd\n\ne\n:::", 6),
        ] {
            let tail = "%PMD:asset d image/png base64\naGk=\n%PMD:end\n";
            let src = file(&body.replace('_', "&#8;")).replace("%PMD:end\n", tail);
            assert_eq!(errors(&src), [format!("{line}: {error}")], "{body}");
        }
        // A carriage return can stand in no other way in a file.
        assert_eq!(errors(&file("a&#13;b")).len(), 1);
        // The number zero is U+FFFD, a tab and a line end are none, and in
        // code a number is text.
        for body in [
            "a&#0;b",
            "a&#9;b&Tab;c&#10;d&NewLine;",
            "`&#8;`\n\n    &#8;",
            "\\&#8;",
        ] {
            assert_eq!(errors(&file(body)), [""; 0], "{body}");
        }
    }

    #[test]
    fn a_body_has_the_character_that_stands_for_another_where_it_has_none() {
        let doc = file("a\0b [\0](c:\0) `\0`\n\n\0");
        let doc = parse(&doc).unwrap();
        let replaced = file("a\u{fffd}b [\u{fffd}](c:\u{fffd}) `\u{fffd}`\n\n\u{fffd}");
        assert_eq!(doc.body, parse(&replaced).unwrap().body);
        assert_eq!(check(&doc).len(), 2);
    }

    /// Four characters by number are put at each place of a body in turn:
    /// after a backslash one of them is text, which leaves three. Wherever
    /// they are read as characters, the file is not valid.
    #[test]
    fn no_place_of_a_body_holds_hidden_text() {
        let body = "# One {#one .big title=\"t\"}\n\nA *b* **c** ~~d~~ `e` [f](g:h \"i\") [j][k] [k]\n\
            <l:m> \\* &amp; :span[n]{.o p=q} :page{of=one}\nr\\\ns ![t *u*](asset:v 'w')\n\n\
            [k]: x:y (z)\n\n> 1. a\n>    - [x] b\n\n::: table {header-columns=1}\n\
            :: column {name=a}\n:: column {name=b type=number unit=EUR is=\"1 + 1\"}\n\n\
            | A | B |\n|:--|--:|\n| x | 2 |\n\nC.\n:::\n\n``` info\ncode\n```\n\n    code\n\n\
            :check{name=c} :choice{name=d value=e}\n";
        let tail = "\n%PMD:asset v image/png base64\naGk=\n%PMD:form\nc: yes\n%PMD:comments\n\
            ::: comment {by=A at=3 quote=\"b c\"}\nD.\n:::\n%PMD:end\n";
        let src = format!("%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\n{body}{tail}");
        assert_eq!(errors(&src), [""; 0]);
        let (start, end) = (src.find("# One").unwrap(), src.find("%PMD:asset").unwrap());
        let (mut reported, mut shown) = (0, 0);
        for at in start..end {
            let changed = format!("{}{}{}", &src[..at], "&#x200B;".repeat(4), &src[at..]);
            let Ok(doc) = parse(&changed) else { continue };
            let errors = check(&doc);
            if errors.iter().any(|error| error.code == "hidden-text") {
                reported += 1;
            } else if errors.is_empty() {
                // They are the text of their numbers, which is seen.
                assert_eq!(to_json(&doc).matches("&#x200B;").count(), 4, "{changed}");
                shown += 1;
            }
        }
        assert!(reported > 300 && shown > 10, "{reported}, {shown}");
    }

    #[test]
    fn a_long_text_is_looked_through_in_a_time_in_line_with_its_length() {
        for part in [
            "a&#x200B;&#x200B;&#x200B;",
            "a\u{200b}\u{200b}\u{200b}",
            "\u{200b}",
            "\u{1f3f4}\u{e0067}",
            "\u{200b}*\u{200b}*",
            "- \u{e0061}\n",
            "\u{8}a\u{c}b\n",
            "&#8;",
            "&#8;a&#12;",
        ] {
            in_line_with_length(
                12_000,
                |n| file(&part.repeat(n)),
                |src| assert!(!errors(src).is_empty(), "{part:?}"),
            );
        }
    }
}
