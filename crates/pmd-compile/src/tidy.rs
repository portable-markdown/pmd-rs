//! Makes a tree one that a body can hold.
//!
//! A tree built by hand, or from another format, can say things that the
//! text of a body cannot: emphasis that starts with a space, two code spans
//! with nothing between them, a line break in a heading. [`tidy`] gives the
//! nearest tree that the text can say.

use pmd_parser::{Block, BlockKind, Cell, Inline, TableRow};

use crate::write;

/// The greatest number that starts an item of an ordered list.
const LAST_NUMBER: u64 = 999_999_999;

/// The blocks, as the text of a body can say them:
///
/// - **Emphasis:** emphasis inside emphasis of its own kind is that
///   emphasis, two stretches of one kind that touch are one stretch, and a
///   space or a line break at either end of a stretch is outside it.
///   Where neither asterisks nor underscores can say that one kind is
///   inside the other, as they cannot between two words, each part is a
///   stretch of its own: emphasis that holds `a` and strong `b` is `a`
///   in emphasis, next to `b` in both kinds.
/// - **Lines:** no space stands at the start or the end of a line, and a
///   heading or a cell is on one line: a line break in it is a space.
/// - **Code:** a code span is on one line, and two that touch are one.
/// - **Links:** a link inside a link is the text that it holds, and the outer
///   one is the link.
/// - **HTML:** HTML is the text it is: a tag in a line is text, and a block
///   of HTML is a paragraph of its lines.
/// - **Tables:** every row has as many cells as the table has columns.
/// - **Nothing:** what holds nothing is left out: a paragraph, a list, a
///   code span, a stretch of emphasis, and a link or an image with no
///   target, which leaves its text.
pub fn tidy(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for Block { line, kind } in blocks {
        let kind = match kind {
            BlockKind::Heading {
                level,
                attrs,
                content,
            } => BlockKind::Heading {
                level: level.clamp(1, 6),
                attrs,
                content: line_of(content),
            },
            BlockKind::Paragraph(content) => {
                let content = inlines(content, false);
                if content.is_empty() {
                    continue;
                }
                BlockKind::Paragraph(content)
            }
            BlockKind::Math { tex } => BlockKind::Math {
                tex: tex.replace('\r', ""),
            },
            BlockKind::Code { info, text, .. } => {
                let info = info.replace(['\n', '\r'], " ").trim().to_string();
                let text = text.replace('\r', "");
                BlockKind::Code {
                    info,
                    text,
                    open: false,
                }
            }
            BlockKind::Html(text) => {
                let mut content = Vec::new();
                for line in text.lines().filter(|line| !line.trim().is_empty()) {
                    if !content.is_empty() {
                        content.push(Inline::SoftBreak);
                    }
                    content.push(Inline::Text(line.to_string()));
                }
                let content = inlines(content, false);
                if content.is_empty() {
                    continue;
                }
                BlockKind::Paragraph(content)
            }
            BlockKind::Quote(children) => BlockKind::Quote(tidy(children)),
            BlockKind::List {
                start,
                items,
                mut ticked,
            } => {
                let items: Vec<Vec<Block>> = items.into_iter().map(tidy).collect();
                if items.is_empty() {
                    continue;
                }
                // As the parser gives them: an entry for each item of a
                // list that has a box, and none for a list with no box.
                match ticked.iter().any(Option::is_some) {
                    true => ticked.resize(items.len(), None),
                    false => ticked.clear(),
                }
                let room = LAST_NUMBER.saturating_sub(items.len() as u64 - 1);
                BlockKind::List {
                    start: start.map(|first| first.min(room)),
                    items,
                    ticked,
                }
            }
            BlockKind::Table {
                align,
                head,
                rows,
                bare,
            } => {
                if head.is_empty() {
                    continue;
                }
                let row = |row: TableRow| {
                    let mut cells: Vec<Cell> = row.cells.into_iter().map(cell).collect();
                    cells.resize(
                        align.len(),
                        cell(Cell {
                            content: Vec::new(),
                            plain: true,
                            join: None,
                        }),
                    );
                    TableRow { cells, ..row }
                };
                BlockKind::Table {
                    head: head.into_iter().map(row).collect(),
                    rows: rows.into_iter().map(row).collect(),
                    align,
                    bare,
                }
            }
            BlockKind::Rule => BlockKind::Rule,
            BlockKind::Directive {
                name,
                attrs,
                children,
            } => BlockKind::Directive {
                name,
                attrs,
                children: tidy(children),
            },
        };
        out.push(Block { line, kind });
    }
    out
}

fn cell(cell: Cell) -> Cell {
    Cell {
        content: line_of(cell.content),
        ..cell
    }
}

/// The content of a heading or of a cell, which is on one line.
fn line_of(content: Vec<Inline>) -> Vec<Inline> {
    inlines(content, true)
}

fn inlines(content: Vec<Inline>, one_line: bool) -> Vec<Inline> {
    let settled = settled(content, one_line);
    if !nested(&settled) || written(&settled) {
        return settled;
    }
    // Only the stretches that are not read back on their own, if that is
    // enough, and all of them if it is not.
    let mut some = Vec::new();
    for inline in &settled {
        let one = std::slice::from_ref(inline);
        if nested(one) && !written(one) {
            apart(one.to_vec())
                .into_iter()
                .for_each(|inline| join(&mut some, inline));
        } else {
            join(&mut some, inline.clone());
        }
    }
    if written(&some) {
        return some;
    }
    let all = apart(settled.clone());
    if written(&all) { all } else { settled }
}

/// Adds an inline, as [`push`] does but for emphasis: two stretches that
/// touch stay two.
fn join(out: &mut Vec<Inline>, inline: Inline) {
    match (out.last_mut(), inline) {
        (Some(Inline::Text(held)), Inline::Text(text)) => held.push_str(&text),
        (_, inline) => out.push(inline),
    }
}

/// Whether the inlines hold emphasis inside emphasis.
fn nested(content: &[Inline]) -> bool {
    fn any(content: &[Inline], within: bool) -> bool {
        content.iter().any(|inline| match inline {
            Inline::Emph(content) | Inline::Strong(content) => within || any(content, true),
            Inline::Strike(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => any(content, within),
            _ => false,
        })
    }
    any(content, false)
}

/// Whether a paragraph of the inlines is read back as it is written.
fn written(content: &[Inline]) -> bool {
    let paragraph = Block {
        line: 0,
        kind: BlockKind::Paragraph(content.to_vec()),
    };
    write::body(&[paragraph]).is_ok()
}

/// The inlines with no emphasis inside emphasis: what was inside both kinds
/// is strong text in emphasis of its own, next to what was inside one.
fn apart(content: Vec<Inline>) -> Vec<Inline> {
    /// Adds what `content` holds to the stretches, each with the emphasis
    /// it is in.
    fn stretches(content: Vec<Inline>, within: Within, out: &mut Vec<(Within, Vec<Inline>)>) {
        for inline in content {
            let (inline, within) = match inline {
                Inline::Emph(content) => {
                    let within = Within {
                        emph: true,
                        ..within
                    };
                    stretches(content, within, out);
                    continue;
                }
                Inline::Strong(content) => {
                    let within = Within {
                        strong: true,
                        ..within
                    };
                    stretches(content, within, out);
                    continue;
                }
                Inline::Strike(content) => (Inline::Strike(apart(content)), within),
                Inline::Link {
                    target,
                    title,
                    content,
                } => {
                    let content = apart(content);
                    (
                        Inline::Link {
                            target,
                            title,
                            content,
                        },
                        within,
                    )
                }
                Inline::Directive {
                    name,
                    attrs,
                    content,
                } => {
                    let content = apart(content);
                    let directive = Inline::Directive {
                        name,
                        attrs,
                        content,
                    };
                    (directive, within)
                }
                // A line break is in no emphasis.
                Inline::SoftBreak | Inline::HardBreak => (inline, Within::default()),
                other => (other, within),
            };
            match out.last_mut() {
                Some((held, stretch)) if *held == within => push(stretch, inline),
                _ => out.push((within, vec![inline])),
            }
        }
    }
    let mut found = Vec::new();
    stretches(content, Within::default(), &mut found);
    let mut out: Vec<Inline> = Vec::new();
    for (within, stretch) in found {
        let mut wrapped = Vec::new();
        match (within.emph, within.strong) {
            (false, false) => wrapped = stretch,
            (true, false) => wrap(&mut wrapped, stretch, Inline::Emph),
            (false, true) => wrap(&mut wrapped, stretch, Inline::Strong),
            (true, true) => wrap(&mut wrapped, stretch, |content| {
                Inline::Emph(vec![Inline::Strong(content)])
            }),
        }
        wrapped
            .into_iter()
            .for_each(|inline| join(&mut out, inline));
    }
    out
}

fn settled(content: Vec<Inline>, one_line: bool) -> Vec<Inline> {
    let mut settled = settle(content, one_line, Within::default());
    trim_starts(&mut settled, &mut true);
    trim_ends(&mut settled, &mut true);
    let mut settled = settle(settled, one_line, Within::default());
    // A line break before the first line or after the last one breaks nothing.
    let is_break = |inline: &Inline| matches!(inline, Inline::SoftBreak | Inline::HardBreak);
    while settled.last().is_some_and(is_break) {
        settled.pop();
    }
    let lead = settled.iter().take_while(|inline| is_break(inline)).count();
    settled.drain(..lead);
    settled
}

/// The kinds of emphasis that the inlines being settled are inside.
#[derive(Clone, Copy, Default, PartialEq)]
struct Within {
    emph: bool,
    strong: bool,
    strike: bool,
    link: bool,
}

/// The inlines with nothing empty, nothing that touches another of its
/// kind, and no space at the ends of a stretch of emphasis.
fn settle(content: Vec<Inline>, one_line: bool, within: Within) -> Vec<Inline> {
    let mut out = Vec::new();
    for inline in content {
        match inline {
            Inline::Text(text) | Inline::Html(text) => {
                push(&mut out, Inline::Text(on_one_line(&text)));
            }
            Inline::Code(text) => push(&mut out, Inline::Code(on_one_line(&text))),
            Inline::Math { tex, display } => {
                let tex = if one_line { on_one_line(&tex) } else { tex };
                push(&mut out, Inline::Math { tex, display });
            }
            Inline::SoftBreak | Inline::HardBreak if one_line => {
                push(&mut out, Inline::Text(" ".to_string()));
            }
            Inline::SoftBreak | Inline::HardBreak => push(&mut out, inline),
            Inline::Emph(content) => {
                let inside = Within {
                    emph: true,
                    ..within
                };
                let content = settle(content, one_line, inside);
                if within.emph {
                    content
                        .into_iter()
                        .for_each(|inline| push(&mut out, inline));
                } else {
                    wrap(&mut out, content, Inline::Emph);
                }
            }
            Inline::Strong(content) => {
                let inside = Within {
                    strong: true,
                    ..within
                };
                let content = settle(content, one_line, inside);
                if within.strong {
                    content
                        .into_iter()
                        .for_each(|inline| push(&mut out, inline));
                } else {
                    wrap(&mut out, content, Inline::Strong);
                }
            }
            Inline::Strike(content) => {
                let inside = Within {
                    strike: true,
                    ..within
                };
                let content = settle(content, one_line, inside);
                if within.strike {
                    content
                        .into_iter()
                        .for_each(|inline| push(&mut out, inline));
                } else {
                    wrap(&mut out, content, Inline::Strike);
                }
            }
            Inline::Link {
                target,
                title,
                content,
            } => {
                let inside = Within {
                    link: true,
                    ..within
                };
                let content = settle(content, one_line, inside);
                match address(&target) {
                    Some(target) if !within.link => {
                        push(
                            &mut out,
                            Inline::Link {
                                target,
                                title,
                                content,
                            },
                        );
                    }
                    _ => content
                        .into_iter()
                        .for_each(|inline| push(&mut out, inline)),
                }
            }
            Inline::Image { target, title, alt } => {
                let alt = on_one_line(&alt);
                match address(&target) {
                    Some(target) => push(&mut out, Inline::Image { target, title, alt }),
                    None => push(&mut out, Inline::Text(alt)),
                }
            }
            Inline::Directive {
                name,
                attrs,
                content,
            } => {
                let content = settle(content, one_line, within);
                push(
                    &mut out,
                    Inline::Directive {
                        name,
                        attrs,
                        content,
                    },
                );
            }
        }
    }
    out
}

/// Text with each line end as a space.
fn on_one_line(text: &str) -> String {
    text.replace('\r', "").replace('\n', " ")
}

/// A target with no white space in it, or nothing if that leaves nothing.
fn address(target: &str) -> Option<String> {
    let mut out = String::new();
    for ch in target.trim().chars() {
        match ch {
            ' ' => out.push_str("%20"),
            ch if ch.is_whitespace() => {}
            ch => out.push(ch),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Adds a stretch of emphasis, with the spaces and line breaks at its ends
/// outside it.
fn wrap(out: &mut Vec<Inline>, mut content: Vec<Inline>, kind: fn(Vec<Inline>) -> Inline) {
    let is_break = |inline: &Inline| matches!(inline, Inline::SoftBreak | Inline::HardBreak);
    let mut before = Vec::new();
    loop {
        match content.first_mut() {
            Some(inline) if is_break(inline) => before.push(content.remove(0)),
            Some(Inline::Text(text)) => {
                let kept = text.trim_start().len();
                if kept == text.len() {
                    break;
                }
                before.push(Inline::Text(text[..text.len() - kept].to_string()));
                if kept == 0 {
                    content.remove(0);
                } else {
                    *text = text[text.len() - kept..].to_string();
                    break;
                }
            }
            _ => break,
        }
    }
    let mut after = Vec::new();
    loop {
        match content.last_mut() {
            Some(inline) if is_break(inline) => after.extend(content.pop()),
            Some(Inline::Text(text)) => {
                let kept = text.trim_end().len();
                if kept == text.len() {
                    break;
                }
                after.push(Inline::Text(text[kept..].to_string()));
                if kept == 0 {
                    content.pop();
                } else {
                    text.truncate(kept);
                    break;
                }
            }
            _ => break,
        }
    }
    before.into_iter().for_each(|inline| push(out, inline));
    if !content.is_empty() {
        // Three asterisks on each side are read as strong text inside
        // emphasis, so that is how the two together are written.
        let both = kind(Vec::new()) == Inline::Strong(Vec::new())
            && matches!(content.as_slice(), [Inline::Emph(_)]);
        match content.pop() {
            Some(Inline::Emph(inner)) if both => {
                push(out, Inline::Emph(vec![Inline::Strong(inner)]));
            }
            last => {
                content.extend(last);
                push(out, kind(content));
            }
        }
    }
    after.into_iter().rev().for_each(|inline| push(out, inline));
}

/// Adds an inline, as part of the one before it if the two are of a kind
/// that cannot touch.
fn push(out: &mut Vec<Inline>, inline: Inline) {
    match (out.last_mut(), inline) {
        (_, Inline::Text(text) | Inline::Code(text)) if text.is_empty() => {}
        (Some(Inline::Text(held)), Inline::Text(text)) => held.push_str(&text),
        (Some(Inline::Code(held)), Inline::Code(text)) => held.push_str(&text),
        (Some(Inline::Emph(held)), Inline::Emph(content))
        | (Some(Inline::Strong(held)), Inline::Strong(content))
        | (Some(Inline::Strike(held)), Inline::Strike(content)) => {
            content.into_iter().for_each(|inline| push(held, inline));
        }
        // Of two line breaks, the hard one is kept.
        (Some(held @ Inline::SoftBreak), Inline::HardBreak) => *held = Inline::HardBreak,
        (Some(Inline::SoftBreak | Inline::HardBreak), Inline::SoftBreak | Inline::HardBreak) => {}
        (_, inline) => out.push(inline),
    }
}

/// The white space that a line has none of at its ends. Any other, as the
/// space of `&nbsp;`, is a character of the text.
const SPACES: [char; 2] = [' ', '\t'];

/// Drops the spaces that start a line. `start` says whether the inlines
/// begin at the start of a line, and is left saying whether what follows
/// them does.
fn trim_starts(content: &mut [Inline], start: &mut bool) {
    for inline in content {
        match inline {
            Inline::Text(text) => {
                if *start {
                    *text = text.trim_start_matches(SPACES).to_string();
                }
                *start &= text.is_empty();
            }
            Inline::SoftBreak | Inline::HardBreak => *start = true,
            Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                trim_starts(content, start)
            }
            // The line starts with its bracket.
            Inline::Link { content, .. } | Inline::Directive { content, .. } => {
                *start = false;
                trim_starts(content, start);
                *start = false;
            }
            Inline::Code(_) | Inline::Math { .. } | Inline::Image { .. } | Inline::Html(_) => {
                *start = false
            }
        }
    }
}

/// Drops the spaces that end a line, as [`trim_starts`] does at its start.
fn trim_ends(content: &mut [Inline], end: &mut bool) {
    for inline in content.iter_mut().rev() {
        match inline {
            Inline::Text(text) => {
                if *end {
                    text.truncate(text.trim_end_matches(SPACES).len());
                }
                *end &= text.is_empty();
            }
            Inline::SoftBreak | Inline::HardBreak => *end = true,
            Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                trim_ends(content, end)
            }
            Inline::Link { content, .. } | Inline::Directive { content, .. } => {
                *end = false;
                trim_ends(content, end);
                *end = false;
            }
            Inline::Code(_) | Inline::Math { .. } | Inline::Image { .. } | Inline::Html(_) => {
                *end = false
            }
        }
    }
}
