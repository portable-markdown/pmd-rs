//! The places of a document that a link in it can point to.
//!
//! Markdown has no syntax for them. A heading has the name that GitHub gives
//! it, and HTML names any other place, as in `<a name="install"></a>`. In a
//! PMD file a place has an id.

use std::collections::{HashMap, HashSet};

use pmd_parser::{Attrs, Block, BlockKind, Inline};

use crate::read::{Note, is_name};

/// A place that HTML names, as the reader hands it on: a directive with no
/// content, whose id is the name as it is written, with its line. Markdown
/// has no inline directives, so there is no other in what was read.
pub(crate) fn named(name: String, line: usize) -> Inline {
    Inline::Directive {
        name: "span".to_string(),
        attrs: Attrs {
            id: Some(name),
            pairs: vec![("line".to_string(), line.to_string())],
            ..Attrs::default()
        },
        content: Vec::new(),
    }
}

/// What a link can point to: a heading, a directive with an id, or a text
/// that has a name in HTML.
#[derive(Default)]
struct Place {
    /// The id it has, or is given.
    id: Option<String>,
    /// What the first link to it calls it, and its name that this is.
    called: Option<(String, String)>,
    /// The name that a heading with no id has on GitHub.
    heading: Option<String>,
    /// The names that HTML gives it, each with its line.
    names: Vec<(String, usize)>,
}

/// Gives an id to each place that a link points to, and gives the id for
/// each target that points to one, such as `#install`. The id is what the
/// link calls the place, or one like it if an id cannot be that.
///
/// A name in a heading, or alone above one, is the heading's. Any other is
/// put at the start of the text that it is in or above. A name that no link
/// points to is left out, with a note.
pub(crate) fn settle(blocks: &mut Vec<Block>, notes: &mut Vec<Note>) -> HashMap<String, String> {
    let mut gathered = Gathered::default();
    gathered.blocks(blocks);
    let mut places = gathered.places;

    let mut names = Names::default();
    for (at, place) in places.iter().enumerate() {
        place.id.iter().for_each(|id| names.add(id, at));
    }
    for (at, place) in places.iter().enumerate() {
        place.names.iter().for_each(|(name, _)| names.add(name, at));
    }
    for (at, place) in places.iter().enumerate() {
        place.heading.iter().for_each(|name| names.add(name, at));
    }
    let mut targets = HashMap::new();
    let mut used = HashSet::new();
    links(blocks, &mut |target| {
        if !targets.contains_key(target)
            && let Some(called) = target.strip_prefix('#')
            && let Some((at, name)) = names.find(called)
        {
            targets.insert(target.to_string(), at);
            used.insert(name.clone());
            let called = || (called.to_string(), name);
            places[at].called.get_or_insert_with(called);
        }
    });

    give_ids(&mut places);
    for (name, line) in places.iter().flat_map(|place| &place.names) {
        // Of two places with one name, the first is what a link points to.
        if !used.remove(name) {
            notes.push(Note {
                line: *line,
                text: format!("the name `{name}`, which no link points to, is left out"),
            });
        }
    }
    write(blocks, &places);
    let id = |at: usize| places[at].id.clone();
    let with_id = |(target, at)| Some((target, id(at)?));
    targets.into_iter().filter_map(with_id).collect()
}

/// The places of the blocks, in the order that they come in. A heading has
/// the number of its place for an id until [`write`] gives it its own, and
/// so has the mark at the start of a text with a name.
#[derive(Default)]
struct Gathered {
    places: Vec<Place>,
    /// How many headings have had a name.
    seen: HashMap<String, usize>,
}

impl Gathered {
    fn add(&mut self, place: Place) -> String {
        self.places.push(place);
        (self.places.len() - 1).to_string()
    }

    /// The mark of a text with names, if it has any.
    fn mark(&mut self, names: Vec<(String, usize)>) -> Option<Inline> {
        (!names.is_empty()).then(|| Inline::Directive {
            name: "span".to_string(),
            attrs: Attrs {
                id: Some(self.add(Place {
                    names,
                    ..Place::default()
                })),
                ..Attrs::default()
            },
            content: Vec::new(),
        })
    }

    fn blocks(&mut self, blocks: &mut Vec<Block>) {
        let mut out = Vec::with_capacity(blocks.len());
        // The names that stand alone above the next block.
        let mut above: Vec<(String, usize)> = Vec::new();
        for mut block in std::mem::take(blocks) {
            let line = block.line;
            match &mut block.kind {
                BlockKind::Heading { attrs, content, .. } => {
                    let mut names = std::mem::take(&mut above);
                    take_names(content, &mut names);
                    let heading = attrs.id.is_none().then(|| self.name(content));
                    attrs.id = Some(self.add(Place {
                        id: attrs.id.take(),
                        heading,
                        names,
                        ..Place::default()
                    }));
                }
                BlockKind::Paragraph(content) => {
                    take_names(content, &mut above);
                    if content.is_empty() && !above.is_empty() {
                        continue;
                    }
                    let mark = self.mark(std::mem::take(&mut above));
                    content.splice(..0, mark);
                }
                kind => {
                    let mark = self.mark(std::mem::take(&mut above));
                    out.extend(alone(mark, line));
                    self.within(kind);
                }
            }
            out.push(block);
        }
        let line = above.first().map_or(0, |(_, line)| *line);
        let mark = self.mark(above);
        out.extend(alone(mark, line));
        *blocks = out;
    }

    fn within(&mut self, kind: &mut BlockKind) {
        match kind {
            BlockKind::Quote(children) => self.blocks(children),
            BlockKind::Directive {
                attrs, children, ..
            } => {
                if let Some(id) = &attrs.id {
                    self.add(Place {
                        id: Some(id.clone()),
                        ..Place::default()
                    });
                }
                self.blocks(children);
            }
            BlockKind::List { items, .. } => items.iter_mut().for_each(|item| self.blocks(item)),
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter_mut().chain(rows) {
                    for cell in &mut row.cells {
                        let mut names = Vec::new();
                        take_names(&mut cell.content, &mut names);
                        cell.content.splice(..0, self.mark(names));
                    }
                }
            }
            _ => {}
        }
    }

    /// The name that GitHub gives a heading: its text in lower case, with
    /// hyphens for spaces and no punctuation, and a number after a name that
    /// an earlier heading has. Neither a tag nor an image is of the text.
    fn name(&mut self, content: &[Inline]) -> String {
        fn text(content: &[Inline], out: &mut String) {
            for inline in content {
                match inline {
                    Inline::Text(part) | Inline::Code(part) => out.push_str(part),
                    Inline::Emph(content)
                    | Inline::Strong(content)
                    | Inline::Strike(content)
                    | Inline::Link { content, .. }
                    | Inline::Directive { content, .. } => text(content, out),
                    Inline::SoftBreak | Inline::HardBreak => out.push(' '),
                    Inline::Image { .. } | Inline::Math { .. } | Inline::Html(_) => {}
                }
            }
        }
        let mut whole = String::new();
        text(content, &mut whole);
        let kept = |ch: &char| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_');
        let whole = whole.to_lowercase();
        let name: String = whole.trim().chars().filter(kept).collect();
        let name = name.replace(' ', "-");
        let count = self.seen.entry(name.clone()).or_insert(0);
        *count += 1;
        match *count {
            1 => name,
            count => format!("{name}-{}", count - 1),
        }
    }
}

/// The mark of a name with no text to be put in, as a block.
fn alone(mark: Option<Inline>, line: usize) -> Option<Block> {
    let kind = BlockKind::Paragraph(vec![mark?]);
    Some(Block { line, kind })
}

/// Takes the names that HTML gives out of inlines, and the space that they
/// leave at the start.
fn take_names(content: &mut Vec<Inline>, names: &mut Vec<(String, usize)>) {
    fn take(content: &mut Vec<Inline>, names: &mut Vec<(String, usize)>) {
        content.retain_mut(|inline| match inline {
            Inline::Directive { attrs, .. } => {
                let line = attrs.pairs.first().and_then(|(_, line)| line.parse().ok());
                names.extend(attrs.id.take().zip(line));
                false
            }
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. } => {
                take(content, names);
                true
            }
            _ => true,
        });
    }
    let before = names.len();
    take(content, names);
    if names.len() == before {
        return;
    }
    let space = |inline: &Inline| match inline {
        Inline::Text(text) => text.trim_matches([' ', '\t']).is_empty(),
        inline => matches!(inline, Inline::SoftBreak | Inline::HardBreak),
    };
    let lead = content.iter().take_while(|inline| space(inline)).count();
    content.drain(..lead);
    if let Some(Inline::Text(text)) = content.first_mut() {
        *text = text.trim_start_matches([' ', '\t']).to_string();
    }
}

/// Calls `found` with the target of each link of the blocks.
fn links(blocks: &[Block], found: &mut dyn FnMut(&str)) {
    fn inlines(content: &[Inline], found: &mut dyn FnMut(&str)) {
        for inline in content {
            match inline {
                Inline::Link {
                    target, content, ..
                } => {
                    found(target);
                    inlines(content, found);
                }
                Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                    inlines(content, found);
                }
                _ => {}
            }
        }
    }
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                inlines(content, found);
            }
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                links(children, found);
            }
            BlockKind::List { items, .. } => items.iter().for_each(|item| links(item, found)),
            BlockKind::Table { head, rows, .. } => {
                let cells = head.iter().chain(rows).flat_map(|row| &row.cells);
                cells.for_each(|cell| inlines(&cell.content, found));
            }
            BlockKind::Math { .. }
            | BlockKind::Code { .. }
            | BlockKind::Rule
            | BlockKind::Html(_) => {}
        }
    }
}

/// The names of places, each with the number of its place. Where two places
/// have one name, it is that of the first.
#[derive(Default)]
struct Names {
    exact: HashMap<String, usize>,
    /// By the name as [`loose`] has it, with the name.
    loose: HashMap<String, (usize, String)>,
}

impl Names {
    fn add(&mut self, name: &str, at: usize) {
        if name.is_empty() {
            return;
        }
        self.exact.entry(name.to_string()).or_insert(at);
        let same = self.loose.entry(loose(name));
        same.or_insert_with(|| (at, name.to_string()));
    }

    /// The place that a link calls `called`, and its name: that very name, or
    /// the one that `called` is once `%C3%BC` is `ü`, or the one that differs
    /// in the case of its letters or in an emoji.
    fn find(&self, called: &str) -> Option<(usize, String)> {
        let whole = decoded(called);
        for name in [called, &whole] {
            if let Some(at) = self.exact.get(name) {
                return Some((*at, name.to_string()));
            }
        }
        self.loose.get(&loose(&whole)).cloned()
    }
}

/// A name in lower case, without the characters that are neither ASCII nor
/// letters nor digits.
fn loose(name: &str) -> String {
    let kept = |ch: &char| ch.is_ascii() || ch.is_alphanumeric();
    name.to_lowercase().chars().filter(kept).collect()
}

/// Gives an id to each place that a link points to and that has none.
fn give_ids(places: &mut [Place]) {
    let mut taken: HashSet<String> = places.iter().filter_map(|p| p.id.clone()).collect();
    // First the names that an id can be, so that no other place has one.
    for place in places.iter_mut().filter(|place| place.id.is_none()) {
        if let Some((called, name)) = &place.called {
            let id = [called, name].into_iter().find(|name| is_name(name));
            place.id = id.filter(|id| taken.insert(id.to_string())).cloned();
        }
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for place in places.iter_mut().filter(|place| place.id.is_none()) {
        let Some((_, name)) = &place.called else {
            continue;
        };
        let stem = Some(ascii(name)).filter(|stem| !stem.is_empty());
        let stem = stem.unwrap_or_else(|| "place".to_string());
        place.id = Some(unique(&stem, &mut taken, &mut counts));
    }
}

/// What an id can hold of a name, letters, digits and underscores of ASCII,
/// with a hyphen for whatever is between two parts of it.
pub(crate) fn ascii(name: &str) -> String {
    let part = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let parts = name.split(|ch| !part(ch)).filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join("-")
}

/// An id that nothing has: `stem`, or `stem` with a number after it.
/// `counts` has the last number that was tried after each stem.
pub(crate) fn unique(
    stem: &str,
    taken: &mut HashSet<String>,
    counts: &mut HashMap<String, usize>,
) -> String {
    let count = counts.entry(stem.to_string()).or_insert(1);
    let mut id = stem.to_string();
    while !taken.insert(id.clone()) {
        *count += 1;
        id = format!("{stem}-{count}");
    }
    id
}

/// Puts the ids of the places where their numbers are.
fn write(blocks: &mut Vec<Block>, places: &[Place]) {
    let id = |number: &Option<String>| {
        let number: usize = number.as_ref()?.parse().ok()?;
        places.get(number)?.id.clone()
    };
    // A mark comes first in its text.
    let text = |content: &mut Vec<Inline>| {
        if let Some(Inline::Directive { attrs, .. }) = content.first_mut() {
            attrs.id = id(&attrs.id);
            if attrs.id.is_none() {
                content.remove(0);
            }
        }
    };
    blocks.retain_mut(|block| {
        match &mut block.kind {
            BlockKind::Heading { attrs, .. } => attrs.id = id(&attrs.id),
            BlockKind::Paragraph(content) => {
                text(content);
                if let [Inline::Directive { attrs, .. }] = content.as_slice() {
                    block.kind = BlockKind::Directive {
                        name: "place".to_string(),
                        attrs: attrs.clone(),
                        children: Vec::new(),
                    };
                    return true;
                }
                return !content.is_empty();
            }
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                write(children, places);
            }
            BlockKind::List { items, .. } => {
                items.iter_mut().for_each(|item| write(item, places));
            }
            BlockKind::Table { head, rows, .. } => {
                let cells = head.iter_mut().chain(rows).flat_map(|row| &mut row.cells);
                cells.for_each(|cell| text(&mut cell.content));
            }
            BlockKind::Math { .. }
            | BlockKind::Code { .. }
            | BlockKind::Rule
            | BlockKind::Html(_) => {}
        }
        true
    });
}

/// A path or a name as it is without the `%20` that a URL has for a space,
/// and likewise for any other byte.
pub(crate) fn decoded(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok());
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) if bytes[at] == b'%' => {
                out.push(byte);
                at += 3;
            }
            _ => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| path.to_string())
}
