//! Leaves out hidden text, which a program reads and a person does not see:
//! the rule in section 4 of `SPEC.md`.

use pmd_parser::{Attrs, Block, BlockKind, Inline, hidden_message, hidden_text};

use crate::read::Note;

/// Takes the hidden text out of blocks, with a note for each block and table
/// row that had some. The note is on the first of its lines in the Markdown
/// file that has hidden text, or on the line that it starts on if none has
/// it as it is, as where it is written `&#x200B;`.
pub(crate) fn leave_out(blocks: &mut [Block], markdown: &str) -> Vec<Note> {
    // Every character of ASCII is seen, and the name or the number of any
    // other starts with a `&`.
    if markdown.is_ascii() && !markdown.contains('&') {
        return Vec::new();
    }
    let mut taken = Vec::new();
    from_blocks(blocks, &mut taken);
    if taken.iter().all(|(_, hidden)| hidden.is_empty()) {
        return Vec::new();
    }
    taken.sort_by_key(|(start, _)| *start);
    let lines: Vec<&str> = markdown.split('\n').collect();
    let mut notes = Vec::new();
    for (index, (start, hidden)) in taken.iter().enumerate() {
        if hidden.is_empty() {
            continue;
        }
        // A block or a row ends where the next one starts.
        let mut starts = taken[index..].iter().map(|(line, _)| *line);
        let next = starts.find(|line| line > start);
        let end = next.map_or(lines.len(), |line| line - 1);
        let own = lines.get(start.saturating_sub(1)..end).unwrap_or_default();
        let before = own.iter().position(|line| !hidden_text(line).is_empty());
        notes.push(Note {
            line: start + before.unwrap_or(0),
            text: hidden_message(hidden, true),
        });
    }
    notes
}

/// Takes the hidden text out of `text`, and gives it.
pub(crate) fn take(text: &mut String) -> String {
    let mut hidden = String::new();
    from_text(text, &mut hidden);
    hidden
}

/// Adds the line that each block and table row starts on, with the hidden
/// text that was taken out of it.
fn from_blocks(blocks: &mut [Block], taken: &mut Vec<(usize, String)>) {
    for block in blocks {
        let mut hidden = String::new();
        match &mut block.kind {
            BlockKind::Heading { attrs, content, .. } => {
                from_inlines(content, &mut hidden);
                from_attrs(attrs, &mut hidden);
            }
            BlockKind::Paragraph(content) => from_inlines(content, &mut hidden),
            BlockKind::Code { info, text, .. } => {
                from_text(info, &mut hidden);
                from_text(text, &mut hidden);
            }
            BlockKind::Quote(children) => from_blocks(children, taken),
            BlockKind::List { items, .. } => {
                items.iter_mut().for_each(|item| from_blocks(item, taken));
            }
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter_mut().chain(rows) {
                    let mut hidden = String::new();
                    for cell in &mut row.cells {
                        from_inlines(&mut cell.content, &mut hidden);
                    }
                    from_attrs(&mut row.attrs, &mut hidden);
                    taken.push((row.line, hidden));
                }
            }
            BlockKind::Rule => {}
            BlockKind::Html(text) => from_text(text, &mut hidden),
            BlockKind::Directive {
                attrs, children, ..
            } => {
                from_attrs(attrs, &mut hidden);
                from_blocks(children, taken);
            }
        }
        taken.push((block.line, hidden));
    }
}

/// Takes it out of the text that the inlines of a block or a cell show, in
/// which markup parts no character from the next, and then out of each text
/// that they hold besides.
fn from_inlines(content: &mut [Inline], hidden: &mut String) {
    let mut pieces = Vec::new();
    shown(content, &mut pieces);
    from_pieces(&mut pieces, hidden);
    from_others(content, hidden);
}

/// Adds the pieces of the text that inlines show, and `None` for what parts
/// two of them: a line break, or what is no text, such as an image.
fn shown<'a>(content: &'a mut [Inline], pieces: &mut Vec<Option<&'a mut String>>) {
    for inline in content {
        match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => pieces.push(Some(text)),
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => shown(content, pieces),
            Inline::Image { .. } | Inline::SoftBreak | Inline::HardBreak => pieces.push(None),
        }
    }
}

fn from_others(content: &mut [Inline], hidden: &mut String) {
    for inline in content {
        match inline {
            Inline::Text(_) | Inline::Code(_) | Inline::Html(_) => {}
            Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                from_others(content, hidden);
            }
            Inline::Link {
                target,
                title,
                content,
            } => {
                from_others(content, hidden);
                from_text(target, hidden);
                from_text(title, hidden);
            }
            Inline::Image {
                target, title, alt, ..
            } => {
                for text in [alt, target, title] {
                    from_text(text, hidden);
                }
            }
            Inline::Directive { attrs, content, .. } => {
                from_others(content, hidden);
                from_attrs(attrs, hidden);
            }
            Inline::SoftBreak | Inline::HardBreak => {}
        }
    }
}

fn from_attrs(attrs: &mut Attrs, hidden: &mut String) {
    for (_, value) in &mut attrs.pairs {
        from_text(value, hidden);
    }
}

fn from_text(text: &mut String, hidden: &mut String) {
    from_pieces(&mut [Some(text)], hidden);
}

/// Takes it out of one text, which is in pieces.
fn from_pieces(pieces: &mut [Option<&mut String>], hidden: &mut String) {
    if pieces.iter().flatten().all(|text| text.is_ascii()) {
        return;
    }
    let whole: String = pieces
        .iter()
        .map(|piece| piece.as_ref().map_or("\n", |text| text.as_str()))
        .collect();
    let found = hidden_text(&whole);
    if found.is_empty() {
        return;
    }
    hidden.extend(found.iter().map(|range| &whole[range.clone()]));
    let mut found = found.into_iter().peekable();
    let mut at = 0;
    for piece in pieces {
        let Some(text) = piece else {
            at += 1;
            continue;
        };
        text.retain(|ch| {
            while found.next_if(|range| range.end <= at).is_some() {}
            let kept = found.peek().is_none_or(|range| at < range.start);
            at += ch.len_utf8();
            kept
        });
    }
}
