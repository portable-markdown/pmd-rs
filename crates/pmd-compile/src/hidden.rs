//! Leaves out hidden text, which a program reads and a person does not see,
//! and writes `�` for a control character: the rule in section 4 of `SPEC.md`.

use pmd_parser::{
    Attrs, Block, BlockKind, Inline, control_message, has_control, hidden_message, hidden_text,
    is_control,
};

use crate::read::Note;

/// What a text had that no page shows.
#[derive(Default)]
pub(crate) struct Taken {
    /// The hidden text, which was taken out.
    hidden: String,
    /// The control characters, which `�` stands for now.
    controls: String,
}

impl Taken {
    fn is_empty(&self) -> bool {
        self.hidden.is_empty() && self.controls.is_empty()
    }

    /// What a message says of the control characters and of the hidden text,
    /// if there were any: that they are `mended`, or that they are there.
    pub fn messages(&self, mended: bool) -> [Option<String>; 2] {
        let some = |text: &String| !text.is_empty();
        [
            some(&self.controls).then(|| control_message(&self.controls, mended)),
            some(&self.hidden).then(|| hidden_message(&self.hidden, mended)),
        ]
    }
}

/// Takes the hidden text and the control characters out of blocks, with a
/// note for each block and table row that had some. The note is on the first
/// of its lines in the Markdown file that has them, or on the line that it
/// starts on if none has them as they are, as where one is written
/// `&#x200B;`.
pub(crate) fn leave_out(blocks: &mut [Block], markdown: &str) -> Vec<Note> {
    // Every other character of ASCII is seen, and the name or the number of
    // one that is not starts with a `&`.
    if markdown.is_ascii() && !markdown.contains('&') && !has_control(markdown) {
        return Vec::new();
    }
    let mut taken = Vec::new();
    from_blocks(blocks, &mut taken);
    if taken.iter().all(|(_, taken)| taken.is_empty()) {
        return Vec::new();
    }
    taken.sort_by_key(|(start, _)| *start);
    let lines: Vec<&str> = markdown.split('\n').collect();
    let mut notes = Vec::new();
    for (index, (start, held)) in taken.iter().enumerate() {
        if held.is_empty() {
            continue;
        }
        // A block or a row ends where the next one starts.
        let mut starts = taken[index..].iter().map(|(line, _)| *line);
        let next = starts.find(|line| line > start);
        let end = next.map_or(lines.len(), |line| line - 1);
        let own = lines.get(start.saturating_sub(1)..end).unwrap_or_default();
        let has: [fn(&str) -> bool; 2] = [has_control, |line| !hidden_text(line).is_empty()];
        for (text, has) in held.messages(true).into_iter().zip(has) {
            let Some(text) = text else { continue };
            let before = own.iter().position(|line| has(line)).unwrap_or(0);
            let line = start + before;
            notes.push(Note { line, text });
        }
    }
    notes
}

/// Takes the hidden text out of `text`, with `�` for each control character,
/// and gives them.
pub(crate) fn take(text: &mut String) -> Taken {
    let mut taken = Taken::default();
    take_into(text, &mut taken);
    taken
}

/// Does the same, and adds them to what was taken before.
pub(crate) fn take_into(text: &mut String, taken: &mut Taken) {
    from_pieces(&mut [Some(text)], taken);
}

/// Adds the line that each block and table row starts on, with what was taken
/// out of it.
fn from_blocks(blocks: &mut [Block], taken: &mut Vec<(usize, Taken)>) {
    for block in blocks {
        let mut held = Taken::default();
        match &mut block.kind {
            BlockKind::Heading { attrs, content, .. } => {
                from_inlines(content, &mut held);
                from_attrs(attrs, &mut held);
            }
            BlockKind::Paragraph(content) => from_inlines(content, &mut held),
            BlockKind::Code { info, text, .. } => {
                take_into(info, &mut held);
                take_into(text, &mut held);
            }
            BlockKind::Quote(children) => from_blocks(children, taken),
            BlockKind::List { items, .. } => {
                items.iter_mut().for_each(|item| from_blocks(item, taken));
            }
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter_mut().chain(rows) {
                    let mut held = Taken::default();
                    for cell in &mut row.cells {
                        from_inlines(&mut cell.content, &mut held);
                    }
                    from_attrs(&mut row.attrs, &mut held);
                    taken.push((row.line, held));
                }
            }
            BlockKind::Rule => {}
            BlockKind::Html(text) => take_into(text, &mut held),
            BlockKind::Directive {
                attrs, children, ..
            } => {
                from_attrs(attrs, &mut held);
                from_blocks(children, taken);
            }
        }
        taken.push((block.line, held));
    }
}

/// Takes it out of the text that the inlines of a block or a cell show, in
/// which markup parts no character from the next, and then out of each text
/// that they hold besides.
fn from_inlines(content: &mut [Inline], taken: &mut Taken) {
    let mut pieces = Vec::new();
    shown(content, &mut pieces);
    from_pieces(&mut pieces, taken);
    from_others(content, taken);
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

fn from_others(content: &mut [Inline], taken: &mut Taken) {
    for inline in content {
        match inline {
            Inline::Text(_) | Inline::Code(_) | Inline::Html(_) => {}
            Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                from_others(content, taken);
            }
            Inline::Link {
                target,
                title,
                content,
            } => {
                from_others(content, taken);
                take_into(target, taken);
                take_into(title, taken);
            }
            Inline::Image {
                target, title, alt, ..
            } => {
                for text in [alt, target, title] {
                    take_into(text, taken);
                }
            }
            Inline::Directive { attrs, content, .. } => {
                from_others(content, taken);
                from_attrs(attrs, taken);
            }
            Inline::SoftBreak | Inline::HardBreak => {}
        }
    }
}

fn from_attrs(attrs: &mut Attrs, taken: &mut Taken) {
    for (_, value) in &mut attrs.pairs {
        take_into(value, taken);
    }
}

/// Takes it out of one text, which is in pieces.
fn from_pieces(pieces: &mut [Option<&mut String>], taken: &mut Taken) {
    for text in pieces.iter_mut().flatten().filter(|text| has_control(text)) {
        let controls = text.chars().filter(|ch| is_control(*ch));
        taken.controls.extend(controls);
        **text = text.replace(is_control, "\u{fffd}");
    }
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
    let hidden = found.iter().map(|range| &whole[range.clone()]);
    taken.hidden.extend(hidden);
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
