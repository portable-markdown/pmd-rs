//! Block layout and pagination: sections 4, 7 and 8 of `LAYOUT.md`.
//!
//! An error ends layout, so the code returns early with `?` without restoring
//! the cascade or the other state it was in the middle of changing.

use std::collections::HashMap;
use std::mem::take;
use std::ops::Range;

use pmd_parser::{
    Align, Attrs, Block, BlockKind, Caption, ColumnKind, Document, Error, Inline, Span, Table,
    TableRow,
};
use pmd_style::{
    Border, Break, Cascade, Direction, Element, ListStyle, PageLabel, Rgb, Sides, Size, Style,
    TextAlign, Units, div_round,
};

use crate::fonts::Fonts;
use crate::images::Images;
use crate::text::{self, Paint, ParaBuilder, Placed, Prepared, Problem, Shaper};
use crate::{Item, Part};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cut {
    Allowed,
    Forbidden,
    Forced,
}

/// A strip of the column that is never split: a line of text, a table row or
/// an empty block.
pub(crate) struct Row {
    /// Space above, dropped while nothing on the page has height yet.
    pub margin: Units,
    /// Top borders and padding of the boxes that start at this row.
    pub lead: Units,
    pub height: Units,
    /// Bottom padding and borders of the boxes that end at this row.
    pub trail: Units,
    /// Whether the column may be cut just above this row.
    pub cut: Cut,
    /// Items positioned horizontally on the page and vertically from the row's top.
    pub items: Vec<Item>,
    /// For a line of text, how far its baseline is below the row's top.
    pub baseline: Option<Units>,
    /// A header row of a table, which is painted again wherever the table continues.
    pub header: bool,
    /// For a table's other rows, the header rows to repeat above a row that starts a page.
    pub repeat: Option<Range<usize>>,
}

/// The borders of a box, by the side of the page they are on.
#[derive(Clone, Copy, Default)]
pub(crate) struct Borders {
    pub top: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
    pub right: Option<Border>,
}

impl Borders {
    fn of(style: &Style) -> Self {
        let border = &style.border;
        Borders {
            top: border.top,
            bottom: border.bottom,
            left: border.start,
            right: border.end,
        }
    }

    fn any(&self) -> bool {
        self.top
            .or(self.bottom)
            .or(self.left)
            .or(self.right)
            .is_some()
    }
}

/// The background and borders of one box, which may span several rows and pages.
pub(crate) struct Deco {
    pub rows: Range<usize>,
    pub x: Units,
    pub width: Units,
    /// How much of the first row's lead belongs to enclosing boxes.
    pub lead_before: Units,
    /// How much of the last row's trail belongs to boxes inside this one.
    pub trail_before: Units,
    pub background: Option<Rgb>,
    pub borders: Borders,
    pub padding_bottom: Units,
}

/// Paints a box that spans `top..bottom`: its background inside its borders,
/// then the borders.
pub(crate) fn paint_box(
    items: &mut Vec<Item>,
    (x, width): (Units, Units),
    (top, bottom): (Units, Units),
    background: Option<Rgb>,
    borders: Borders,
) {
    let of = |border: Option<Border>| border.map_or(0, |b| b.width);
    let mut rect = |x, y, width, height, color| {
        if width > 0 && height > 0 {
            items.push(Item::Rect {
                x,
                y,
                width,
                height,
                color,
            });
        }
    };
    if let Some(color) = background {
        let (left, right) = (of(borders.left), of(borders.right));
        let (inner_top, inner_bottom) = (top + of(borders.top), bottom - of(borders.bottom));
        rect(
            x + left,
            inner_top,
            width - left - right,
            inner_bottom - inner_top,
            color,
        );
    }
    if let Some(border) = borders.top {
        rect(x, top, width, border.width, border.color);
    }
    if let Some(border) = borders.bottom {
        rect(x, bottom - border.width, width, border.width, border.color);
    }
    if let Some(border) = borders.left {
        rect(x, top, border.width, bottom - top, border.color);
    }
    if let Some(border) = borders.right {
        rect(
            x + width - border.width,
            top,
            border.width,
            bottom - top,
            border.color,
        );
    }
}

/// The horizontal extent a block may fill.
#[derive(Clone, Copy)]
pub(crate) struct Area {
    pub x: Units,
    pub width: Units,
}

/// One cell of a table, with its text shaped but not yet broken into lines.
struct Cell {
    style: Style,
    text: Prepared,
    /// The least and the greatest width the cell wants, with its padding and borders.
    min: Units,
    max: Units,
    /// How many columns and rows the cell takes.
    columns: usize,
    rows: usize,
}

/// What a cell covers when no other is joined to it.
const ALONE: Span = Span {
    columns: 1,
    rows: 1,
};

/// Section 7.2: makes the columns of a cell that takes several of them at
/// least `needed` wide together. What is missing is shared equally.
fn widen(widths: &mut [Units], needed: Units) {
    let missing = needed - widths.iter().sum::<Units>();
    if missing <= 0 || widths.is_empty() {
        return;
    }
    let count = widths.len() as Units;
    for (index, width) in widths.iter_mut().enumerate() {
        *width += missing / count + Units::from((index as Units) < missing % count);
    }
}

/// Lays the body out as one continuous column of rows.
pub(crate) struct Flow<'a> {
    doc: &'a Document<'a>,
    fonts: &'a Fonts,
    cascade: Cascade<'a>,
    pub shaper: Shaper,
    pub images: Images,
    pub rows: Vec<Row>,
    pub decos: Vec<Deco>,
    pub warnings: Vec<Error>,
    /// Collapsed margin waiting for the next row.
    margin: Units,
    /// Top borders and padding waiting for the next row.
    lead: Units,
    /// The strongest `break-before` of the blocks that start at the next row.
    before: Break,
    /// The strongest `break-after` of the blocks that ended at the last row.
    after: Break,
    /// For each open `break-inside: avoid` box, whether it has a row yet.
    avoid: Vec<bool>,
    /// The first row of each block that has a `page-label`, in body order.
    pub labels: Vec<(usize, PageLabel)>,
    /// The label each page reference shows, by the id it names.
    refs: &'a HashMap<String, String>,
    /// The id each page reference names, with the line of the reference.
    pub wanted: Vec<(String, usize)>,
    /// The id of the block about to be laid out as a box.
    id: Option<String>,
    /// The lines that the headings of the body start on, in order.
    headings: Vec<usize>,
    /// The number of the heading about to be laid out as a box.
    heading: Option<usize>,
    /// The comments that name a block, by the line the block starts on.
    notes: HashMap<usize, Vec<Note<'a>>>,
    /// The comments about the block about to be laid out as a box.
    pinned: Vec<usize>,
    /// The quoted passages still to be found in the text being gathered.
    quotes: Vec<Note<'a>>,
    /// The line of the block whose text is being gathered.
    line: usize,
}

/// A comment that is about a block.
#[derive(Clone, Copy)]
struct Note<'a> {
    /// Its place among the comments, from zero.
    comment: usize,
    /// The passage of the block it is about, if it names one.
    quote: Option<&'a str>,
    /// The line of the comment.
    line: usize,
}

/// Whether no block inside `block` starts on the same line as it does. A
/// comment that names a line is about the innermost block that starts there.
fn innermost(block: &Block) -> bool {
    let first = match &block.kind {
        BlockKind::Quote(children) => children.first(),
        BlockKind::List { items, .. } => items.first().and_then(|item| item.first()),
        _ => None,
    };
    first.is_none_or(|first| first.line != block.line)
}

fn width_of(border: Option<Border>) -> Units {
    border.map_or(0, |b| b.width)
}

/// The width of a box's border and padding on its start side and on its end side.
fn edges(style: &Style) -> (Units, Units) {
    (
        width_of(style.border.start) + style.padding.start,
        style.padding.end + width_of(style.border.end),
    )
}

/// Section 4: a block's content width inside `area`.
fn content_width(style: &Style, area: Area) -> Units {
    let (start, end) = edges(style);
    let margins = style.margin.start.unwrap_or(0) + style.margin.end.unwrap_or(0);
    style
        .width
        .resolve(area.width)
        .unwrap_or(area.width - start - end - margins)
}

fn not_implemented(line: usize, what: &str) -> Error {
    Error::new(
        line,
        "not-implemented",
        format!("{what} are not implemented yet"),
    )
}

fn plain(name: &str) -> Element<'_> {
    Element {
        name,
        id: None,
        classes: &[],
    }
}

/// Section 3.1: a directive may not take the name of a built-in element.
fn own_name(name: &str) -> Result<&str, Problem> {
    const BUILT_IN: [&str; 24] = [
        "body",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "p",
        "pre",
        "blockquote",
        "ul",
        "ol",
        "li",
        "table",
        "tr",
        "th",
        "td",
        "hr",
        "em",
        "strong",
        "code",
        "a",
        "img",
        "caption",
    ];
    if BUILT_IN.contains(&name) {
        return Err((
            "reserved-name",
            format!("a directive may not be named `{name}`, which is an element of its own"),
        ));
    }
    Ok(name)
}

const NO_ATTRS: &Attrs = &Attrs {
    id: None,
    classes: Vec::new(),
    pairs: Vec::new(),
};

impl<'a> Flow<'a> {
    pub fn new(
        doc: &'a Document<'a>,
        fonts: &'a Fonts,
        cascade: Cascade<'a>,
        shaper: Shaper,
        refs: &'a HashMap<String, String>,
    ) -> Self {
        let mut notes: HashMap<usize, Vec<Note<'a>>> = HashMap::new();
        for (comment, written) in doc.comment_list().into_iter().enumerate() {
            if let Some(line) = written.at_line() {
                notes.entry(doc.body_line(line)).or_default().push(Note {
                    comment,
                    quote: written.quote,
                    line: written.line,
                });
            }
        }
        Self {
            doc,
            fonts,
            cascade,
            shaper,
            images: Images::default(),
            rows: Vec::new(),
            decos: Vec::new(),
            warnings: Vec::new(),
            margin: 0,
            lead: 0,
            before: Break::Auto,
            after: Break::Auto,
            avoid: Vec::new(),
            labels: Vec::new(),
            refs,
            wanted: Vec::new(),
            id: None,
            headings: doc
                .heading_list()
                .iter()
                .map(|heading| heading.line)
                .collect(),
            heading: None,
            notes,
            pinned: Vec::new(),
            quotes: Vec::new(),
            line: 0,
        }
    }

    /// Lays out the whole body inside the page's content area.
    pub fn body(&mut self, area: Area) -> Result<(), Error> {
        let doc = self.doc;
        let blocks = &doc.body;
        let style = self.cascade.enter(plain("body"));
        self.boxed(1, &style, area, |flow, inner| flow.blocks(blocks, inner))?;
        self.cascade.leave();
        Ok(())
    }

    /// Adds a row and returns its index. `inside` is set for a row that
    /// continues a block (the second and later lines of a text block or rows
    /// of a table), and says whether the block allows a cut above it.
    fn emit(&mut self, height: Units, items: Vec<Item>, inside: Option<bool>) -> usize {
        let inside_avoid = self.avoid.iter().any(|&has_row| has_row);
        let cut = match inside {
            Some(allowed) if allowed && !inside_avoid => Cut::Allowed,
            Some(_) => Cut::Forbidden,
            None => match self.before.max(self.after) {
                Break::Page => Cut::Forced,
                Break::Avoid => Cut::Forbidden,
                Break::Auto if inside_avoid => Cut::Forbidden,
                Break::Auto => Cut::Allowed,
            },
        };
        self.avoid.iter_mut().for_each(|has_row| *has_row = true);
        self.rows.push(Row {
            margin: take(&mut self.margin),
            lead: take(&mut self.lead),
            height,
            trail: 0,
            cut,
            items,
            baseline: None,
            header: false,
            repeat: None,
        });
        self.before = Break::Auto;
        self.after = Break::Auto;
        self.rows.len() - 1
    }

    /// Lays out one box: resolves its width, runs `content` inside it and
    /// records its borders and background.
    fn boxed(
        &mut self,
        line: usize,
        style: &Style,
        area: Area,
        content: impl FnOnce(&mut Self, Area) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if style.direction == Direction::Rtl {
            return Err(not_implemented(line, "right-to-left blocks"));
        }
        let id = self.id.take();
        let heading = self.heading.take();
        let pinned = take(&mut self.pinned);
        self.before = self.before.max(style.break_before);
        if let Some(label) = style.page_label {
            self.labels.push((self.rows.len(), label));
        }

        let (start_edge, end_edge) = edges(style);
        let width = content_width(style, area);
        let (margin_start, margin_end) = (style.margin.start, style.margin.end);
        let margins = margin_start.unwrap_or(0) + margin_end.unwrap_or(0);
        let free = area.width - start_edge - end_edge - margins - width;
        let offset = match (margin_start, margin_end) {
            (Some(start), _) => start,
            (None, Some(_)) => free,
            (None, None) => free.div_euclid(2),
        };
        let box_x = area.x + offset;
        let inner = Area {
            x: box_x + start_edge,
            width,
        };

        if style.break_inside_avoid {
            self.avoid.push(false);
        }
        let lead_before = self.lead;
        self.lead += width_of(style.border.top) + style.padding.top;
        let first = self.rows.len();
        content(self, inner)?;
        if self.rows.len() == first {
            // An empty box still takes its place in the column.
            self.emit(0, Vec::new(), None);
        }
        // Section 4.1: the top corner of the box, where the box starts.
        let corner = lead_before - self.rows[first].lead;
        for comment in pinned.into_iter().rev() {
            let place = Item::Comment {
                x: box_x,
                y: corner,
                width: 0,
                height: 0,
                comment,
            };
            self.rows[first].items.insert(0, place);
        }
        if let Some(heading) = heading {
            let place = Item::Heading {
                x: box_x,
                y: corner,
                heading,
            };
            self.rows[first].items.insert(0, place);
        }
        if let Some(id) = id {
            let anchor = Item::Anchor {
                x: box_x,
                y: corner,
                id,
            };
            self.rows[first].items.insert(0, anchor);
        }
        let last = self.rows.len() - 1;
        let trail_before = self.rows[last].trail;
        self.rows[last].trail += style.padding.bottom + width_of(style.border.bottom);

        let borders = Borders::of(style);
        if style.background.is_some() || borders.any() {
            self.decos.push(Deco {
                rows: first..last + 1,
                x: box_x,
                width: start_edge + width + end_edge,
                lead_before,
                trail_before,
                background: style.background,
                borders,
                padding_bottom: style.padding.bottom,
            });
        }
        if style.break_inside_avoid {
            self.avoid.pop();
        }
        self.after = self.after.max(style.break_after);
        Ok(())
    }

    /// Section 4: neighbours are separated by the larger of their margins, and
    /// a container's first child has no margin above it.
    fn separate(&mut self, previous_bottom: Option<Units>, style: &Style) {
        if let Some(bottom) = previous_bottom {
            self.margin = bottom.max(style.margin.top.unwrap_or(0));
        }
    }

    fn blocks(&mut self, blocks: &[Block], area: Area) -> Result<(), Error> {
        let mut previous_bottom: Option<Units> = None;
        for block in blocks {
            let line = block.line;
            let heading;
            let (name, attrs): (&str, &Attrs) = match &block.kind {
                BlockKind::Heading { level, attrs, .. } => {
                    heading = format!("h{level}");
                    (&heading, attrs)
                }
                BlockKind::Paragraph(_) => ("p", NO_ATTRS),
                BlockKind::Code { .. } => ("pre", NO_ATTRS),
                BlockKind::Quote(_) => ("blockquote", NO_ATTRS),
                BlockKind::List { start: None, .. } => ("ul", NO_ATTRS),
                BlockKind::List { start: Some(_), .. } => ("ol", NO_ATTRS),
                BlockKind::Table { .. } => ("table", NO_ATTRS),
                BlockKind::Rule => ("hr", NO_ATTRS),
                // Section 7.2: a `table` directive is the table it holds.
                BlockKind::Directive { name, attrs, .. } if name == "table" => ("table", attrs),
                BlockKind::Directive { name, attrs, .. } => {
                    let name = own_name(name).map_err(|(code, why)| Error::new(line, code, why))?;
                    (name, attrs)
                }
            };
            let style = self.cascade.enter(Element {
                name,
                id: attrs.id.as_deref(),
                classes: &attrs.classes,
            });
            self.separate(previous_bottom, &style);
            self.id = attrs.id.clone();
            if matches!(block.kind, BlockKind::Heading { .. }) {
                self.heading = self.headings.binary_search(&line).ok();
            }
            if innermost(block) {
                let has_text = matches!(
                    block.kind,
                    BlockKind::Paragraph(_) | BlockKind::Heading { .. } | BlockKind::Table { .. }
                );
                self.take_notes(line, has_text)?;
            }
            let table = match &block.kind {
                BlockKind::Directive {
                    name,
                    attrs,
                    children,
                } if name == "table" => Some(Table::read(line, attrs, children)?),
                _ => Table::bare(block),
            };
            match &block.kind {
                _ if table.is_some() => {
                    let table = table.expect("the block is a table");
                    self.table(line, &style, area, &table)?
                }
                kind => self.boxed(line, &style, area, |flow, inner| match kind {
                    BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                        flow.text(line, &style, inner, Some(content), "")
                    }
                    BlockKind::Code { text, .. } => flow.text(line, &style, inner, None, text),
                    BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                        flow.blocks(children, inner)
                    }
                    BlockKind::List { start, items } => flow.list(line, *start, items, inner),
                    BlockKind::Rule | BlockKind::Table { .. } => Ok(()),
                })?,
            }
            self.cascade.leave();
            self.quotes_found()?;
            previous_bottom = Some(style.margin.bottom.unwrap_or(0));
        }
        Ok(())
    }

    /// Takes up the comments about the block that starts on `line`. Those
    /// with a quote wait for the block's text, which `has_text` says it has,
    /// and the others for its box.
    fn take_notes(&mut self, line: usize, has_text: bool) -> Result<(), Error> {
        for note in self.notes.get(&line).cloned().unwrap_or_default() {
            match note.quote {
                None => self.pinned.push(note.comment),
                Some(_) if has_text => self.quotes.push(note),
                Some(_) => {
                    return Err(Error::new(
                        note.line,
                        "bad-comment",
                        "a `quote` needs a paragraph, a heading or a table",
                    ));
                }
            }
        }
        Ok(())
    }

    /// Fails if a quoted passage was not in the text of the block just laid out.
    fn quotes_found(&self) -> Result<(), Error> {
        match self.quotes.first() {
            Some(note) => {
                let quote = note.quote.unwrap_or("");
                let message = format!("the block does not have the text `{quote}`");
                Err(Error::new(note.line, "bad-comment", message))
            }
            None => Ok(()),
        }
    }

    /// Section 6.9: finds the quoted passages of the comments about the block
    /// whose text this is. Those found are marked, and the rest are kept for
    /// the block's next text, which a table has.
    ///
    /// `number` is set for a number that is not shown as it is written
    /// (section 7.3). A passage found in the number as written marks all of
    /// the number as shown.
    fn mark_quotes(&mut self, para: &mut text::Para, number: Option<&str>) -> Result<(), Problem> {
        if self.quotes.is_empty() {
            return Ok(());
        }
        let style = self.cascade.enter(plain("mark"));
        self.cascade.leave();
        let extent = text::extent(&style, self.fonts)?;
        self.quotes.retain(|note| {
            let quote = note.quote.unwrap_or("");
            match number {
                Some(written) if !quote.is_empty() && written.contains(quote) => {
                    para.mark_all(note.comment, style.background, extent);
                    false
                }
                Some(_) => true,
                None => !para.mark(quote, note.comment, style.background, extent),
            }
        });
        Ok(())
    }

    /// Lays out a block of text: inline content, or the text of a code block.
    fn text(
        &mut self,
        line: usize,
        style: &Style,
        area: Area,
        inlines: Option<&[Inline]>,
        code: &str,
    ) -> Result<(), Error> {
        let fail = |(code, message): Problem| Error::new(line, code, message);
        self.line = line;
        let mut builder = ParaBuilder::new(inlines.is_none());
        let root = builder.span(style.clone(), inlines.is_none(), self.fonts);
        match inlines {
            Some(inlines) => self
                .inlines(inlines, root, &mut builder, area.width)
                .map_err(fail)?,
            None => {
                // A tab advances to the next multiple of eight columns.
                let mut column = 0;
                for ch in code.chars() {
                    match ch {
                        '\t' => {
                            let stop = (column / 8 + 1) * 8;
                            (column..stop).for_each(|_| builder.push(root, ' '));
                            column = stop;
                        }
                        '\n' => {
                            builder.push(root, ch);
                            column = 0;
                        }
                        _ => {
                            builder.push(root, ch);
                            column += 1;
                        }
                    }
                }
            }
        }
        let mut para = builder.finish();
        self.mark_quotes(&mut para, None).map_err(fail)?;
        let prepared = text::prepare(para, self.fonts, &mut self.shaper).map_err(fail)?;
        let block = prepared
            .layout(style, area.x, area.width, self.fonts)
            .map_err(fail)?;
        if block.overfull {
            self.warnings.push(Error::new(
                line,
                "overfull-line",
                "a line is wider than its block",
            ));
        }
        let count = block.lines.len();
        let (orphans, widows) = (style.orphans as usize, style.widows as usize);
        let part = Item::Part(Part::Text(self.body_line(line)));
        for (index, mut line) in block.lines.into_iter().enumerate() {
            let inside = (index > 0).then(|| index >= orphans && count - index >= widows);
            line.items.insert(0, part.clone());
            let row = self.emit(line.height, line.items, inside);
            self.rows[row].baseline = Some(line.baseline);
        }
        Ok(())
    }

    /// A line of the file as the body counts its lines, from 1.
    fn body_line(&self, line: usize) -> usize {
        line.saturating_sub(self.doc.body_line(0))
    }

    /// Adds inline content to a block's text. `available` is the width an
    /// image may take.
    fn inlines(
        &mut self,
        inlines: &[Inline],
        span: usize,
        builder: &mut ParaBuilder,
        available: Units,
    ) -> Result<(), Problem> {
        for inline in inlines {
            let (name, attrs, content): (&str, &Attrs, &[Inline]) = match inline {
                Inline::Text(text) => {
                    text.chars().for_each(|ch| builder.push(span, ch));
                    continue;
                }
                Inline::SoftBreak => {
                    builder.push(span, ' ');
                    continue;
                }
                Inline::HardBreak => {
                    builder.hard_break(span);
                    continue;
                }
                Inline::Image { target, .. } => {
                    let style = self.cascade.enter(plain("img"));
                    self.cascade.leave();
                    let placed = self.images.place(self.doc, target, &style, available)?;
                    builder.object(span, placed);
                    continue;
                }
                Inline::Directive {
                    name,
                    attrs,
                    content,
                } if matches!(name.as_str(), "field" | "check" | "choice") => {
                    let style = self.cascade.enter(Element {
                        name,
                        id: attrs.id.as_deref(),
                        classes: &attrs.classes,
                    });
                    self.cascade.leave();
                    if let Some(id) = &attrs.id {
                        builder.anchor(id);
                    }
                    let placed = self.field(name, attrs, content, &style, available)?;
                    builder.object(span, placed);
                    continue;
                }
                Inline::Code(_) => ("code", NO_ATTRS, &[]),
                Inline::Emph(content) => ("em", NO_ATTRS, content),
                Inline::Strong(content) => ("strong", NO_ATTRS, content),
                Inline::Link { content, .. } => ("a", NO_ATTRS, content),
                Inline::Directive {
                    name,
                    attrs,
                    content,
                } => (own_name(name)?, attrs, content),
            };
            let style = self.cascade.enter(Element {
                name,
                id: attrs.id.as_deref(),
                classes: &attrs.classes,
            });
            // Section 6.8: an inline element's background is behind all of its text.
            let own = text::highlight(&style, self.fonts)?;
            let outer = own.map(|own| builder.set_highlight(Some(own)));
            // A link, and a page reference, lead to another place. A target
            // that a record of the layout section cannot hold leads nowhere.
            let target = match inline {
                Inline::Link { target, .. } => Some(target.clone()),
                Inline::Directive { name, .. } if name == "page" => {
                    let of = attrs.pairs.iter().find(|(key, _)| key == "of");
                    of.map(|(_, id)| format!("#{id}"))
                }
                _ => None,
            };
            let target = target.filter(|target| {
                !target.is_empty() && !target.contains(|ch: char| ch.is_control())
            });
            let outer_link = match target {
                Some(target) => {
                    let (above, below) = text::extent(&style, self.fonts)?;
                    let link = text::Link {
                        target,
                        above,
                        below,
                    };
                    Some(builder.start_link(link))
                }
                None => None,
            };
            // The language the element states, for those who read the text:
            // it changes nothing of the layout.
            let lang = attrs.pairs.iter().find(|(key, _)| key == "lang");
            let lang = lang.filter(|(_, tag)| pmd_parser::is_language_tag(tag));
            let outer_lang = lang.map(|(_, tag)| builder.set_lang(Some(tag.clone())));
            let inner = builder.span(style, name == "code", self.fonts);
            if let Some(id) = &attrs.id {
                builder.anchor(id);
            }
            match inline {
                Inline::Code(text) => text.chars().for_each(|ch| builder.push(inner, ch)),
                Inline::Directive { name, .. } if name == "page" => {
                    let label = self.reference(attrs, content)?;
                    builder.generated(inner, &label);
                }
                _ => self.inlines(content, inner, builder, available)?,
            }
            if let Some(outer) = outer {
                builder.set_highlight(outer);
            }
            if let Some(outer) = outer_link {
                builder.end_link(outer);
            }
            if let Some(outer) = outer_lang {
                builder.set_lang(outer);
            }
            self.cascade.leave();
        }
        Ok(())
    }

    /// Section 5.1: the box of a form field, with its value if it has one.
    fn field(
        &mut self,
        kind: &str,
        attrs: &Attrs,
        content: &[Inline],
        style: &Style,
        available: Units,
    ) -> Result<Placed, Problem> {
        let pair = |key: &str| {
            let found = attrs.pairs.iter().find(|(k, _)| k == key);
            found.map(|(_, value)| value.as_str())
        };
        let bad = |what: &str| ("bad-field", format!("a `{kind}` {what}"));
        let name = pair("name").ok_or_else(|| bad("needs a `name`"))?;
        if !content.is_empty() {
            return Err(bad("has no content"));
        }
        let option = match kind {
            "choice" => Some(pair("value").ok_or_else(|| bad("needs a `value`"))?),
            _ => None,
        };
        let filled = self.doc.form_value(name);

        let em = style.font_size;
        let line_of_text = kind == "field";
        let auto = if line_of_text {
            12 * em
        } else {
            div_round(i128::from(em) * 4, 5)
        };
        let width = style.width.resolve(available).unwrap_or(auto);
        let width = width.min(available).max(0);
        let (above, below) = if line_of_text {
            let base = text::baseline(style, self.fonts)?;
            (base, style.line_height() - base)
        } else {
            (width, 0)
        };

        let mut items = vec![Item::Field {
            x: 0,
            y: -above,
            width,
            height: above + below,
            name: name.to_string(),
            value: option.map(str::to_string),
            face: text::primary(style, self.fonts)?,
            size: style.font_size,
            color: style.color,
            features: style.features.clone(),
        }];
        let borders = Borders::of(style);
        paint_box(
            &mut items,
            (0, width),
            (-above, below),
            style.background,
            borders,
        );
        if line_of_text {
            if let Some(value) = filled {
                // One line of text, with its spaces kept, from the start of the box.
                let mut builder = ParaBuilder::new(true);
                let span = builder.span(style.clone(), false, self.fonts);
                value.chars().for_each(|ch| builder.push(span, ch));
                let prepared = text::prepare(builder.finish(), self.fonts, &mut self.shaper)?;
                let (start, end) = edges(style);
                if prepared.width() > width - start - end {
                    self.warnings.push(Error::new(
                        self.line,
                        "overfull-field",
                        format!("the value of `{name}` is wider than its field"),
                    ));
                }
                items.extend(prepared.place_at(start, 0, self.fonts));
            }
        } else if filled.is_some_and(|value| value == option.unwrap_or("yes")) {
            // A filled square, a quarter of the side in from each edge.
            let inset = div_round(i128::from(width), 4);
            let side = width - 2 * inset;
            items.push(Item::Rect {
                x: inset,
                y: inset - above,
                width: side,
                height: side,
                color: style.color,
            });
        }
        Ok(Placed {
            width,
            above,
            below,
            paint: Paint::Items(items.into()),
        })
    }

    /// Section 8.4: the text of a page reference, which is the label that the
    /// pass before found for the page of the element it names.
    fn reference(&mut self, attrs: &Attrs, content: &[Inline]) -> Result<String, Problem> {
        let of = attrs.pairs.iter().find(|(key, _)| key == "of");
        let (Some((_, id)), true) = (of, content.is_empty()) else {
            return Err((
                "bad-directive",
                "a page reference is written `:page{of=<id>}`, with no content".to_string(),
            ));
        };
        self.wanted.push((id.clone(), self.line));
        let label = self.refs.get(id).map_or("0", String::as_str);
        Ok(label.to_string())
    }

    /// Section 7.1: the items of a list, each with its marker.
    fn list(
        &mut self,
        line: usize,
        start: Option<u64>,
        items: &[Vec<Block>],
        area: Area,
    ) -> Result<(), Error> {
        let mut previous_bottom = None;
        for (index, children) in items.iter().enumerate() {
            let line = children.first().map_or(line, |block| block.line);
            let style = self.cascade.enter(plain("li"));
            self.separate(previous_bottom, &style);
            let first = self.rows.len();
            let mut content_x = area.x;
            self.boxed(line, &style, area, |flow, inner| {
                content_x = inner.x;
                flow.blocks(children, inner)
            })?;
            let number = start.unwrap_or(1).saturating_add(index as u64);
            self.marker(line, &style, number, first, content_x)?;
            self.cascade.leave();
            previous_bottom = Some(style.margin.bottom.unwrap_or(0));
        }
        Ok(())
    }

    /// Adds an item's marker to the item's first row, ending half an em
    /// before the item's content.
    fn marker(
        &mut self,
        line: usize,
        style: &Style,
        number: u64,
        row: usize,
        content_x: Units,
    ) -> Result<(), Error> {
        let fail = |(code, message): Problem| Error::new(line, code, message);
        let marker = match style.list_style {
            ListStyle::None => return Ok(()),
            ListStyle::Disc => "\u{2022}".to_string(),
            ListStyle::Decimal => format!("{number}."),
        };
        let mut builder = ParaBuilder::new(true);
        let span = builder.span(style.clone(), false, self.fonts);
        marker.chars().for_each(|ch| builder.push(span, ch));
        let prepared =
            text::prepare(builder.finish(), self.fonts, &mut self.shaper).map_err(fail)?;
        // The item's first line gives the baseline. An item that starts with
        // something else gets the baseline its own text would have there.
        let baseline = match self.rows[row].baseline {
            Some(baseline) => baseline,
            None => text::baseline(style, self.fonts).map_err(fail)?,
        };
        let end = content_x - style.font_size.div_euclid(2);
        let items = prepared.place_at(end - prepared.width(), baseline, self.fonts);
        // The marker comes first, so the row's items stay in reading order.
        let part = Item::Part(Part::Marker(self.body_line(line)));
        self.rows[row]
            .items
            .splice(0..0, [part].into_iter().chain(items));
        Ok(())
    }

    /// Prepares one cell: its text is shaped and measured, but not yet broken.
    fn cell(
        &mut self,
        line: usize,
        element: Element<'_>,
        align: Align,
        inlines: &[Inline],
        number: Option<&str>,
        table_width: Units,
    ) -> Result<Cell, Error> {
        let fail = |(code, message): Problem| Error::new(line, code, message);
        // The column's alignment is a default that the style can override.
        let hint = match align {
            Align::None => None,
            Align::Left => Some(TextAlign::Start),
            Align::Center => Some(TextAlign::Center),
            Align::Right => Some(TextAlign::End),
        };
        let style = self.cascade.enter_aligned(element, hint);
        self.line = line;
        let (start, end) = edges(&style);
        let mut builder = ParaBuilder::new(false);
        let root = builder.span(style.clone(), false, self.fonts);
        // Section 7.3: a number is shown with the marks of the cell's style.
        let shown = number.map(|written| style.number_marks.show(written));
        let shown = shown.filter(|shown| Some(shown.as_str()) != number);
        match &shown {
            Some(shown) => builder.generated(root, shown),
            // Column widths are not known yet, so an image is sized against the table.
            None => self
                .inlines(inlines, root, &mut builder, table_width - start - end)
                .map_err(fail)?,
        }
        let mut para = builder.finish();
        self.mark_quotes(&mut para, number.filter(|_| shown.is_some()))
            .map_err(fail)?;
        self.cascade.leave();
        let text = text::prepare(para, self.fonts, &mut self.shaper).map_err(fail)?;
        let (min, max) = text.min_max(style.text_indent);
        Ok(Cell {
            min: min + start + end,
            max: max.max(min) + start + end,
            style,
            text,
            columns: 1,
            rows: 1,
        })
    }

    /// Lays out the caption of a table, in the element `caption`.
    fn caption(&mut self, caption: &Caption<'_>, area: Area) -> Result<Style, Error> {
        let line = caption.line;
        let style = self.cascade.enter(plain("caption"));
        self.take_notes(line, true)?;
        self.boxed(line, &style, area, |flow, inner| {
            flow.text(line, &style, inner, Some(caption.content), "")
        })?;
        self.cascade.leave();
        self.quotes_found()?;
        Ok(style)
    }

    /// Section 7.2: a table. Each of its rows is one row of the column.
    /// `line` is where the table's element starts: its first row, or the
    /// directive around it.
    fn table(
        &mut self,
        line: usize,
        style: &Style,
        area: Area,
        table: &Table<'_>,
    ) -> Result<(), Error> {
        if style.direction == Direction::Rtl {
            return Err(not_implemented(line, "right-to-left blocks"));
        }
        let (align, head, body) = (table.align, table.head, table.rows);
        // Comments about the rows, where a directive has its own on another line.
        let mut pinned = Vec::new();
        if table.line != line {
            let waiting = take(&mut self.pinned);
            self.take_notes(table.line, true)?;
            pinned = std::mem::replace(&mut self.pinned, waiting);
        }
        let limit = content_width(style, area);

        // What each cell covers, row by row, if any cell is joined to another.
        let spans = table.spans()?;
        let rows = spans.iter().flat_map(|spans| {
            let rows = spans.head.iter().chain(&spans.rows);
            rows.map(Vec::as_slice)
        });
        let spans: Vec<&[Span]> = rows.collect();
        let source = head.iter().map(|row| ("th", row));
        let source = source.chain(body.iter().map(|row| ("td", row)));
        let mut grid: Vec<(&TableRow, Style, Vec<Option<Cell>>)> =
            Vec::with_capacity(head.len() + body.len());
        for (index, (name, source)) in source.enumerate() {
            let row_style = self.cascade.enter(Element {
                name: "tr",
                id: source.attrs.id.as_deref(),
                classes: &source.attrs.classes,
            });
            let mut row = Vec::with_capacity(source.cells.len());
            for (column, cell) in source.cells.iter().enumerate() {
                let span = spans.get(index).map_or(ALONE, |row| row[column]);
                if span.columns == 0 {
                    // The place is part of another cell.
                    row.push(None);
                    continue;
                }
                let declared = table.columns.get(column);
                // A column of numbers aligns to the end unless the rows say otherwise.
                let align = match (align[column], declared.map(|column| column.kind)) {
                    (Align::None, Some(ColumnKind::Number { .. })) => Align::Right,
                    (align, _) => align,
                };
                let element = Element {
                    name: if column < table.header_columns {
                        "th"
                    } else {
                        name
                    },
                    id: None,
                    classes: declared.map_or(&[], |column| column.classes),
                };
                // Header rows are text in every column.
                let number = declared
                    .filter(|_| name == "td")
                    .and_then(|column| column.number(cell));
                let mut cell =
                    self.cell(source.line, element, align, &cell.content, number, limit)?;
                (cell.columns, cell.rows) = (span.columns as usize, span.rows as usize);
                row.push(Some(cell));
            }
            self.cascade.leave();
            grid.push((source, row_style, row));
        }

        // Cells of one column say what it wants. Cells of several then widen
        // their columns, in the order of the rows.
        let columns = align.len();
        let (mut min, mut max) = (vec![0; columns], vec![0; columns]);
        let cells = || {
            let rows = grid.iter().flat_map(|(_, _, row)| row.iter().enumerate());
            rows.filter_map(|(column, cell)| Some((column, cell.as_ref()?)))
        };
        for (column, cell) in cells().filter(|(_, cell)| cell.columns == 1) {
            min[column] = min[column].max(cell.min);
            max[column] = max[column].max(cell.max);
        }
        for (column, cell) in cells().filter(|(_, cell)| cell.columns > 1) {
            widen(&mut min[column..column + cell.columns], cell.min);
        }
        for (min, max) in min.iter().zip(&mut max) {
            *max = (*max).max(*min);
        }
        for (column, cell) in cells().filter(|(_, cell)| cell.columns > 1) {
            widen(&mut max[column..column + cell.columns], cell.max);
        }
        let (widths, overfull) = column_widths(&min, &max, limit, style.width != Size::Auto);
        if overfull {
            self.warnings.push(Error::new(
                line,
                "overfull-line",
                "a table is wider than its block",
            ));
        }

        if table.line != line {
            self.quotes_found()?;
        }

        // The table's box is as wide as its columns. Its margins, and what it
        // says about breaks, are around it and its caption together.
        let columns_width: Units = widths.iter().sum();
        let (start_edge, end_edge) = edges(style);
        let mut around = style.clone();
        around.width = Size::Length(start_edge + columns_width + end_edge);
        around.padding = Sides::default();
        around.border = Sides::default();
        around.background = None;
        let mut sized = style.clone();
        sized.width = Size::Length(columns_width);
        sized.margin.start = Some(0);
        sized.margin.end = Some(0);
        sized.break_before = Break::Auto;
        sized.break_after = Break::Auto;
        sized.break_inside_avoid = false;
        sized.page_label = None;
        let above = table.caption.filter(|caption| caption.above);
        let below = table.caption.filter(|caption| !caption.above);
        self.boxed(line, &around, area, |flow, area| {
            // Section 8.1: no cut falls between a caption and its table.
            if let Some(caption) = above {
                let caption = flow.caption(&caption, area)?;
                flow.margin = caption.margin.bottom.unwrap_or(0);
                flow.after = flow.after.max(Break::Avoid);
            }
            flow.pinned.extend(pinned);
            flow.grid(table.line, &sized, area, head.len(), &grid, &widths)?;
            if let Some(caption) = below {
                let style = flow.cascade.enter(plain("caption"));
                flow.cascade.leave();
                flow.margin = style.margin.top.unwrap_or(0);
                flow.before = flow.before.max(Break::Avoid);
                flow.caption(&caption, area)?;
            }
            Ok(())
        })
    }

    /// The rows of a table, in the table's own box.
    fn grid(
        &mut self,
        line: usize,
        style: &Style,
        area: Area,
        header_rows: usize,
        grid: &[(&TableRow, Style, Vec<Option<Cell>>)],
        widths: &[Units],
    ) -> Result<(), Error> {
        self.boxed(line, style, area, |flow, inner| {
            // Each cell's lines, and the height of each row. A cell of one row
            // makes its row as tall as it is. A cell of several rows then
            // makes the last of them taller, if they are not tall enough.
            struct Laid {
                x: Units,
                width: Units,
                top: Units,
                height: Units,
                block: text::TextBlock,
            }
            let mut heights = vec![0; grid.len()];
            let mut laid: Vec<Vec<Option<Laid>>> = Vec::with_capacity(grid.len());
            // The cells that end in each row, by the row and the column they start in.
            let mut ending: Vec<Vec<(usize, usize)>> = vec![Vec::new(); grid.len()];
            // Whether a cell takes both this row and the one before it.
            let mut tied = vec![false; grid.len()];
            for (index, (source, _, cells)) in grid.iter().enumerate() {
                let fail = |(code, message): Problem| Error::new(source.line, code, message);
                let mut row = Vec::with_capacity(cells.len());
                let mut x = inner.x;
                for (column, cell) in cells.iter().enumerate() {
                    let start = x;
                    x += widths[column];
                    let Some(cell) = cell else {
                        row.push(None);
                        continue;
                    };
                    let style = &cell.style;
                    let width: Units = widths[column..column + cell.columns].iter().sum();
                    let (before, after) = edges(style);
                    let top = width_of(style.border.top) + style.padding.top;
                    let bottom = style.padding.bottom + width_of(style.border.bottom);
                    let block = cell
                        .text
                        .layout(style, start + before, width - before - after, flow.fonts)
                        .map_err(fail)?;
                    let content: Units = block.lines.iter().map(|line| line.height).sum();
                    let height = top + content + bottom;
                    if cell.rows == 1 {
                        heights[index] = heights[index].max(height);
                    }
                    let last = index + cell.rows - 1;
                    ending[last].push((index, column));
                    tied[index + 1..=last].fill(true);
                    row.push(Some(Laid {
                        x: start,
                        width,
                        top,
                        height,
                        block,
                    }));
                }
                laid.push(row);
            }
            for (last, cells) in ending.iter_mut().enumerate() {
                cells.sort_by_key(|&(_, column)| column);
                for &(first, column) in cells.iter().filter(|&&(first, _)| first < last) {
                    let needed = laid[first][column].as_ref().map_or(0, |cell| cell.height);
                    let have: Units = heights[first..=last].iter().sum();
                    heights[last] += (needed - have).max(0);
                }
            }

            let first = flow.rows.len();
            let header = first..first + header_rows;
            for (index, (source, row_style, _)) in grid.iter().enumerate() {
                let height = heights[index];
                // A cell is painted with the last of its rows, over the rows
                // above that one. Boxes go under all the text.
                let mut items = Vec::new();
                if let Some(id) = &source.attrs.id {
                    // Section 4.1: a row's anchor is its top start corner.
                    items.push(Item::Anchor {
                        x: inner.x,
                        y: 0,
                        id: id.clone(),
                    });
                }
                paint_box(
                    &mut items,
                    (inner.x, inner.width),
                    (0, height),
                    row_style.background,
                    Borders::default(),
                );
                let above = |first: usize| -> Units { heights[first..index].iter().sum() };
                for &(first, column) in &ending[index] {
                    let (Some(cell), Some(place)) = (&grid[first].2[column], &laid[first][column])
                    else {
                        continue;
                    };
                    paint_box(
                        &mut items,
                        (place.x, place.width),
                        (-above(first), height),
                        cell.style.background,
                        Borders::of(&cell.style),
                    );
                }
                for &(first, column) in &ending[index] {
                    let Some(place) = laid[first][column].take() else {
                        continue;
                    };
                    let row_line = flow.body_line(grid[first].0.line);
                    items.push(Item::Part(Part::Cell(row_line, column)));
                    let mut y = place.top - above(first);
                    for line in place.block.lines {
                        for mut item in line.items {
                            item.shift_down(y);
                            items.push(item);
                        }
                        y += line.height;
                    }
                }

                // A cut may fall between rows, but not between the header rows,
                // between the last of them and the row after it, or inside a cell.
                let inside = (index > 0).then_some(index > header_rows && !tied[index]);
                let row = flow.emit(height, items, inside);
                if header.contains(&row) {
                    flow.rows[row].header = true;
                } else {
                    flow.rows[row].repeat = Some(header.clone());
                }
            }
            Ok(())
        })
    }
}

/// Section 7.2: the width of each column, from the least and the greatest
/// width each wants. Also says whether the table is wider than `limit`.
/// `fill` is set when the table has a width of its own to fill.
pub(crate) fn column_widths(
    min: &[Units],
    max: &[Units],
    limit: Units,
    fill: bool,
) -> (Vec<Units>, bool) {
    // Adds `space` to `base`, in proportion to `weights`. Shares round down,
    // and the first columns take one extra unit each until nothing is left.
    let share = |base: &[Units], weights: &[Units], space: Units| -> Vec<Units> {
        let total: i128 = weights.iter().map(|&weight| i128::from(weight)).sum();
        let count = base.len().max(1) as i128;
        let mut left = space;
        let mut widths: Vec<Units> = base
            .iter()
            .zip(weights)
            .map(|(&base, &weight)| {
                let part = if total > 0 {
                    i128::from(space) * i128::from(weight) / total
                } else {
                    i128::from(space) / count
                } as Units;
                left -= part;
                base + part
            })
            .collect();
        for width in widths.iter_mut().take(left.max(0) as usize) {
            *width += 1;
        }
        widths
    };
    let (min_sum, max_sum): (Units, Units) = (min.iter().sum(), max.iter().sum());
    if max_sum <= limit {
        let widths = if fill {
            share(max, max, limit - max_sum)
        } else {
            max.to_vec()
        };
        (widths, false)
    } else if min_sum <= limit {
        // Columns that need little are settled first, at their greatest width:
        // while a column's room is at most an equal share of the space that
        // is left, it takes its room. The others then share what remains.
        let mut room: Vec<Units> = max.iter().zip(min).map(|(max, min)| max - min).collect();
        let mut widths = min.to_vec();
        let mut space = limit - min_sum;
        let mut open: Vec<usize> = (0..min.len()).collect();
        loop {
            let equal_share = space / open.len().max(1) as Units;
            let (settled, rest): (Vec<usize>, Vec<usize>) = open
                .iter()
                .partition(|&&column| room[column] <= equal_share);
            if settled.is_empty() {
                break;
            }
            for column in settled {
                widths[column] += room[column];
                space -= room[column];
                room[column] = 0;
            }
            open = rest;
        }
        (share(&widths, &room, space), false)
    } else {
        (min.to_vec(), true)
    }
}

/// The margin above a row, given the height already used on its page. Section
/// 8.3: margins are dropped until something on the page has height.
pub(crate) fn top_margin(row: &Row, used: Units) -> Units {
    if used > 0 { row.margin } else { 0 }
}

/// The height of the header rows that are painted again above row `index`,
/// if a page starts with it.
pub(crate) fn repeated_height(rows: &[Row], index: usize) -> Units {
    let header = rows[index].repeat.clone().unwrap_or(0..0);
    rows[header].iter().map(|row| row.height).sum()
}

/// Cuts the column into pages, section 8.2. Returns each page's rows and
/// whether its content is taller than the page.
pub(crate) fn paginate(rows: &[Row], height: Units) -> Vec<(Range<usize>, bool)> {
    let mut pages = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        // A table that continues here starts with its header rows again.
        let mut used = repeated_height(rows, start);
        // The last permitted cut so far at which the content fits.
        let mut best = None;
        let mut end = None;
        let mut next = start;
        loop {
            let row = &rows[next];
            let needed = top_margin(row, used) + row.lead + row.height + row.trail;
            if used + needed > height {
                break;
            }
            used += needed;
            next += 1;
            if next == rows.len() || rows[next].cut == Cut::Forced {
                end = Some(next);
                break;
            }
            if rows[next].cut == Cut::Allowed {
                best = Some(next);
            }
        }
        let (end, overfull) = match end.or(best) {
            Some(end) => (end, false),
            None => {
                let first_permitted =
                    (start + 1..rows.len()).find(|&i| rows[i].cut != Cut::Forbidden);
                (first_permitted.unwrap_or(rows.len()), true)
            }
        };
        pages.push((start..end, overfull));
        start = end;
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(height: Units, cut: Cut) -> Row {
        Row {
            margin: 10,
            lead: 0,
            height,
            trail: 0,
            cut,
            items: Vec::new(),
            baseline: None,
            header: false,
            repeat: None,
        }
    }

    fn pages(rows: &[Row], height: Units) -> Vec<(usize, usize, bool)> {
        paginate(rows, height)
            .into_iter()
            .map(|(range, overfull)| (range.start, range.end, overfull))
            .collect()
    }

    #[test]
    fn rows_fill_a_page_and_the_margin_at_its_top_is_dropped() {
        // Three rows need 100 + 110 + 110; the first row's margin does not count.
        let rows: Vec<Row> = (0..6).map(|_| row(100, Cut::Allowed)).collect();
        assert_eq!(pages(&rows, 320), [(0, 3, false), (3, 6, false)]);
        assert_eq!(
            pages(&rows, 319),
            [(0, 2, false), (2, 4, false), (4, 6, false)]
        );
    }

    #[test]
    fn a_forced_cut_ends_the_page_early() {
        let rows = [
            row(100, Cut::Allowed),
            row(100, Cut::Forced),
            row(100, Cut::Allowed),
        ];
        assert_eq!(pages(&rows, 1000), [(0, 1, false), (1, 3, false)]);
    }

    #[test]
    fn a_forbidden_cut_moves_back_to_the_last_permitted_one() {
        let rows = [
            row(100, Cut::Allowed),
            row(100, Cut::Allowed),
            row(100, Cut::Forbidden),
            row(100, Cut::Forbidden),
        ];
        assert_eq!(pages(&rows, 350), [(0, 1, false), (1, 4, false)]);
    }

    #[test]
    fn rows_that_cannot_be_cut_overflow_and_say_so() {
        let rows = [
            row(100, Cut::Allowed),
            row(100, Cut::Forbidden),
            row(100, Cut::Forbidden),
            row(100, Cut::Allowed),
        ];
        assert_eq!(pages(&rows, 250), [(0, 3, true), (3, 4, false)]);
        // A single row taller than the page still gets a page.
        assert_eq!(pages(&[row(500, Cut::Allowed)], 250), [(0, 1, true)]);
    }

    #[test]
    fn a_repeated_header_takes_room_on_the_pages_a_table_continues_on() {
        // A header and five rows of 100, with no margins. A page of 300 holds
        // the header and two rows, then the repeated header and two rows.
        let mut rows: Vec<Row> = (0..6).map(|_| row(100, Cut::Allowed)).collect();
        for (index, row) in rows.iter_mut().enumerate() {
            row.margin = 0;
            row.header = index == 0;
            row.repeat = (index > 0).then_some(0..1);
        }
        rows[1].cut = Cut::Forbidden;
        assert_eq!(
            pages(&rows, 300),
            [(0, 3, false), (3, 5, false), (5, 6, false)]
        );
    }

    #[test]
    fn columns_take_what_they_want_when_there_is_room() {
        assert_eq!(
            column_widths(&[10, 20], &[30, 60], 100, false),
            (vec![30, 60], false)
        );
        // A table with a width of its own shares the spare 10 as 3 and 6, and
        // the first column takes the unit that is left.
        assert_eq!(
            column_widths(&[10, 20], &[30, 60], 100, true),
            (vec![34, 66], false)
        );
    }

    #[test]
    fn columns_share_the_room_between_their_least_and_greatest_widths() {
        // 40 to share. An equal share is 20, which covers the first column's
        // room of 20, so it is settled at 30. The second takes the other 20.
        assert_eq!(
            column_widths(&[10, 20], &[30, 80], 70, true),
            (vec![30, 40], false)
        );
        // 40 to share over rooms of 30 and 90: neither fits in an equal share
        // of 20, so they take 10 and 30.
        assert_eq!(
            column_widths(&[10, 20], &[40, 110], 70, true),
            (vec![20, 50], false)
        );
        // A short column next to a long one keeps its full width.
        assert_eq!(
            column_widths(&[20, 30, 25], &[35, 600, 25], 300, true),
            (vec![35, 240, 25], false)
        );
        // One unit over three equal rooms: no column earns a whole unit, so the first takes it.
        assert_eq!(
            column_widths(&[5, 5, 5], &[6, 6, 6], 16, false),
            (vec![6, 5, 5], false)
        );
        assert_eq!(
            column_widths(&[10, 20], &[30, 80], 29, false),
            (vec![10, 20], true)
        );
    }
}
