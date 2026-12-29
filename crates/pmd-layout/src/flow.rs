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
    /// The row starts a column: section 8.5.
    Column,
    /// The row starts a page.
    Page,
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
    /// For a table's other rows, the header rows to repeat above a row that
    /// starts a page or a column.
    pub repeat: Option<Range<usize>>,
    /// The block whose columns the row is in, by its place in [`Flow::columns`].
    pub columns: Option<usize>,
}

/// The columns of a block: section 8.5.
pub(crate) struct Columns {
    pub count: usize,
    /// From the start of one column to the start of the next.
    pub step: Units,
    /// Whether the columns are made equal where the block ends.
    pub balance: bool,
    /// The rows of the block, with those of the blocks that take all its columns.
    pub rows: Range<usize>,
    /// What of the first row's lead is above the columns: the top borders and
    /// padding of the block, and of the boxes around it that start with it.
    pub lead: Units,
    /// What of the last row's trail is in the last column: the bottom padding
    /// and borders of the boxes inside the block that end with it.
    pub trail: Units,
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
    /// The block whose columns the box is in.
    pub columns: Option<usize>,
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
    /// The blocks that have columns, in the order they start in.
    pub columns: Vec<Columns>,
    /// The block whose columns the next row is in.
    set: Option<usize>,
    /// For the children of a block with columns, about to be laid out: the
    /// area of a child that takes all the columns.
    span: Option<Area>,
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
/// The drawing items of a composed formula, placed from the formula's left
/// end on its baseline: `y` grows down from the baseline.
fn math_items(formula: &pmd_math::Formula) -> Vec<Item> {
    formula
        .items
        .iter()
        .map(|draw| match draw {
            pmd_math::Draw::Path {
                x,
                y,
                commands,
                fill,
                stroke,
                color,
            } => Item::Path {
                x: *x,
                y: *y - formula.above,
                commands: commands.clone(),
                fill: *fill,
                stroke: *stroke,
                dashed: false,
                color: *color,
            },
            pmd_math::Draw::Line {
                x,
                y,
                width,
                thickness,
                dashed,
                color,
            } => Item::Path {
                x: *x,
                y: *y - formula.above,
                commands: Vec::from([
                    pmd_math::Path::MoveTo { x: 0, y: 0 },
                    pmd_math::Path::LineTo { x: *width, y: 0 },
                ]),
                fill: false,
                stroke: *thickness,
                dashed: *dashed,
                color: *color,
            },
            pmd_math::Draw::Rect {
                x,
                y,
                width,
                height,
                color,
            } => Item::Rect {
                x: *x,
                y: *y - formula.above,
                width: *width,
                height: *height,
                color: *color,
            },
        })
        .collect()
}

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
    const BUILT_IN: [&str; 25] = [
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
        "del",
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
            columns: Vec::new(),
            set: None,
            span: None,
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
                Break::Page => Cut::Page,
                Break::Column => Cut::Column,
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
            columns: self.set,
        });
        self.before = Break::Auto;
        self.after = Break::Auto;
        self.rows.len() - 1
    }

    /// Section 8.5: a block that is in no column asks for nothing with
    /// `column`. Called while `self.set` is what the block itself is in.
    fn asked(&self, value: Break) -> Break {
        match value {
            Break::Column if self.set.is_none() => Break::Auto,
            value => value,
        }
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
        self.before = self.before.max(self.asked(style.break_before));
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
        // The block whose columns this box is in, before it starts its own.
        let within = self.set;
        // Section 8.5: the content of a block with columns is as wide as one column.
        let (inner, own) = if style.column_count > 1 {
            if within.is_some() {
                let message = "a block with columns may not be in the columns of another";
                return Err(Error::new(line, "nested-columns", message));
            }
            let count = Units::from(style.column_count);
            let gap = style.column_gap();
            let column = (width - (count - 1) * gap).div_euclid(count).max(0);
            self.columns.push(Columns {
                count: style.column_count as usize,
                step: column + gap,
                balance: style.column_balance,
                rows: 0..0,
                lead: 0,
                trail: 0,
            });
            self.span = Some(inner);
            let first = Area {
                x: inner.x,
                width: column,
            };
            (first, Some(self.columns.len() - 1))
        } else {
            (inner, None)
        };

        if style.break_inside_avoid {
            self.avoid.push(false);
        }
        let lead_before = self.lead;
        self.lead += width_of(style.border.top) + style.padding.top;
        let lead = self.lead;
        let first = self.rows.len();
        self.set = own.or(within);
        content(self, inner)?;
        if own.is_some() {
            self.set = within;
            self.span = None;
        }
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
        if let Some(own) = own {
            // What is above the first column and what is in the last one.
            let columns = &mut self.columns[own];
            columns.rows = first..last + 1;
            if self.rows[first].columns == Some(own) {
                columns.lead = lead;
            }
            if self.rows[last].columns == Some(own) {
                columns.trail = trail_before;
            }
        }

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
                columns: within,
            });
        }
        if style.break_inside_avoid {
            self.avoid.pop();
        }
        self.after = self.after.max(self.asked(style.break_after));
        Ok(())
    }

    /// Section 4: neighbours are separated by the larger of their margins, and
    /// a container's first child has no margin above it.
    fn separate(&mut self, previous_bottom: Option<Units>, style: &Style) {
        if let Some(bottom) = previous_bottom {
            self.margin = bottom.max(style.margin.top.unwrap_or(0));
        }
    }

    /// Section 8.5: a child of a block with columns that takes all of them is
    /// laid out in `span`, the block's whole width, and its rows are in no
    /// column. Gives the child's area, and what to set `self.set` to after it.
    fn spanning(&mut self, style: &Style, area: Area, span: Option<Area>) -> (Area, Option<usize>) {
        match span {
            Some(whole) if style.column_span_all => (whole, self.set.take()),
            _ => (area, self.set),
        }
    }

    fn blocks(&mut self, blocks: &[Block], area: Area) -> Result<(), Error> {
        let mut previous_bottom: Option<Units> = None;
        let span = self.span.take();
        for block in blocks {
            let line = block.line;
            let heading;
            let (name, attrs): (&str, &Attrs) = match &block.kind {
                BlockKind::Heading { level, attrs, .. } => {
                    heading = format!("h{level}");
                    (&heading, attrs)
                }
                BlockKind::Paragraph(_) | BlockKind::Math { .. } => ("p", NO_ATTRS),
                // HTML is shown as the text it is, as code is.
                BlockKind::Code { .. } | BlockKind::Html(_) => ("pre", NO_ATTRS),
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
            let (area, set) = self.spanning(&style, area, span);
            match &block.kind {
                _ if table.is_some() => {
                    let table = table.expect("the block is a table");
                    self.table(line, &style, area, &table)?
                }
                kind => self.boxed(line, &style, area, |flow, inner| match kind {
                    BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                        flow.text(line, &style, inner, Some(content), "")
                    }
                    BlockKind::Math { tex } => flow.math(line, &style, inner, tex),
                    BlockKind::Code { text, .. } | BlockKind::Html(text) => {
                        flow.text(line, &style, inner, None, text)
                    }
                    BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                        flow.blocks(children, inner)
                    }
                    BlockKind::List {
                        start,
                        items,
                        ticked,
                    } => flow.list(line, *start, items, ticked, inner),
                    BlockKind::Rule | BlockKind::Table { .. } => Ok(()),
                })?,
            }
            self.set = set;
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

    /// A display equation: the formula composed at the block's style, in a
    /// row of its own, centered in the block's area.
    fn math(&mut self, line: usize, style: &Style, area: Area, tex: &str) -> Result<(), Error> {
        self.line = line;
        let formula = pmd_math::compose(tex, true, style.font_size, style.color)
            .map_err(|error| Error::new(line, "bad-math", error.to_string()))?;
        if formula.width > area.width {
            self.warnings.push(Error::new(
                line,
                "overfull-line",
                "a formula is wider than its block",
            ));
        }
        let shift = (area.width - formula.width).max(0).div_euclid(2);
        let mut items = math_items(&formula);
        // The items of a row are placed from the row's top left corner, so
        // the baseline shift moves the formula's baseline down to the row's.
        for item in &mut items {
            item.offset(area.x + shift, formula.above);
        }
        items.insert(0, Item::Part(Part::Text(self.body_line(line))));
        let row = self.emit(formula.above + formula.below, items, None);
        self.rows[row].baseline = Some(formula.above);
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
                Inline::Text(text) | Inline::Html(text) => {
                    text.chars().for_each(|ch| builder.push(span, ch));
                    continue;
                }
                Inline::Math { tex, display } => {
                    let style = builder.style_of(span).clone();
                    let formula = pmd_math::compose(tex, *display, style.font_size, style.color)
                        .map_err(|error| ("bad-math", error.to_string()))?;
                    builder.object(
                        span,
                        Placed {
                            width: formula.width,
                            above: formula.above,
                            below: formula.below,
                            paint: Paint::Items(math_items(&formula).into()),
                        },
                    );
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
                Inline::Strike(content) => ("del", NO_ATTRS, content),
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
        ticked: &[Option<bool>],
        area: Area,
    ) -> Result<(), Error> {
        let mut previous_bottom = None;
        let span = self.span.take();
        for (index, children) in items.iter().enumerate() {
            let line = children.first().map_or(line, |block| block.line);
            let style = self.cascade.enter(plain("li"));
            self.separate(previous_bottom, &style);
            let first = self.rows.len();
            let (area, set) = self.spanning(&style, area, span);
            let mut content = (area.x, area.width);
            self.boxed(line, &style, area, |flow, inner| {
                content = (inner.x, inner.width);
                if children.is_empty() {
                    // An item that holds nothing is as tall as a line of
                    // its own text, so its marker has a line to be on.
                    flow.emit(style.line_height(), Vec::new(), None);
                }
                flow.blocks(children, inner)
            })?;
            self.set = set;
            match pmd_parser::ticked(ticked, index) {
                Some(ticked) => self.task_box(line, &style, ticked, first, content)?,
                None => {
                    let number = start.unwrap_or(1).saturating_add(index as u64);
                    self.marker(line, &style, number, first, content.0)?;
                }
            }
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

    /// Section 7.1: the box of an item that has one, where the item's
    /// marker would be. It is a `check` that is no form field: rectangles,
    /// with a square in it if it is ticked.
    fn task_box(
        &mut self,
        line: usize,
        style: &Style,
        ticked: bool,
        row: usize,
        (content_x, content_width): (Units, Units),
    ) -> Result<(), Error> {
        let fail = |(code, message): Problem| Error::new(line, code, message);
        let check = self.cascade.enter(plain("check"));
        self.cascade.leave();
        let auto = div_round(i128::from(check.font_size) * 4, 5);
        let side = check.width.resolve(content_width).unwrap_or(auto);
        let side = side.min(content_width).max(0);
        let baseline = match self.rows[row].baseline {
            Some(baseline) => baseline,
            None => text::baseline(style, self.fonts).map_err(fail)?,
        };
        let x = content_x - style.font_size.div_euclid(2) - side;
        let mut items = Vec::new();
        let edges = (baseline - side, baseline);
        paint_box(
            &mut items,
            (x, side),
            edges,
            check.background,
            Borders::of(&check),
        );
        if ticked {
            // A filled square, a quarter of the side in from each edge.
            let inset = div_round(i128::from(side), 4);
            let (width, height) = (side - 2 * inset, side - 2 * inset);
            let (x, y) = (x + inset, baseline - side + inset);
            let color = check.color;
            if width > 0 {
                items.push(Item::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                });
            }
        }
        // Rectangles are of no part of the body (section 4.2): what the box
        // says is in the body, and nothing states it on the page.
        self.rows[row].items.splice(0..0, items);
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
        // Section 8.5: a table has no columns of this kind.
        around.column_count = 1;
        sized.column_count = 1;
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

/// Where a row is on its page, down from the top of the page's content area.
#[derive(Clone, Copy, Default)]
pub(crate) struct Spot {
    /// Where the row starts, under the margin above it. For the first row of
    /// a block with columns, that is above what the block has over its columns.
    pub top: Units,
    /// Where the row's own height starts.
    pub content: Units,
    pub bottom: Units,
}

/// Rows of a page that follow each other downward: rows as wide as the page
/// allows, or one column of a block with columns.
pub(crate) struct Strip {
    pub rows: Range<usize>,
    /// How far right of where they were laid out the rows are.
    pub x: Units,
    /// The block whose column this is.
    pub columns: Option<usize>,
    /// For a column: where the tallest of the columns beside it ends.
    pub floor: Units,
    /// For a column: where the columns end, with what the block has under them.
    pub bottom: Units,
}

/// The rows of one page.
pub(crate) struct Sheet {
    pub rows: Range<usize>,
    /// Whether something on the page is taller than the page allows.
    pub overfull: bool,
    /// In reading order.
    pub strips: Vec<Strip>,
}

/// A row's lead and trail, less what a block with columns has above and
/// under its columns.
fn inside(rows: &[Row], sets: &[Columns], index: usize) -> (Units, Units) {
    let row = &rows[index];
    match row.columns.map(|id| &sets[id]) {
        Some(set) => (
            row.lead - if set.rows.start == index { set.lead } else { 0 },
            if set.rows.end - 1 == index {
                set.trail
            } else {
                row.trail
            },
        ),
        None => (row.lead, row.trail),
    }
}

/// One column, filled.
struct Column {
    rows: Range<usize>,
    /// How tall its rows are together.
    extent: Units,
    /// Whether that is taller than the column may be.
    over: bool,
    /// Whether a forced cut of the page ends it.
    page: bool,
    /// The least height above the one it was filled for at which it would
    /// take more rows.
    more: Option<Units>,
}

/// Section 8.5: fills a column of height `room` with rows from `start`, of
/// those before `limit`, as section 8.2 fills a page.
fn fill(rows: &[Row], sets: &[Columns], start: usize, limit: usize, room: Units) -> Column {
    let need = |index: usize, used: Units| {
        let row = &rows[index];
        let (lead, trail) = inside(rows, sets, index);
        // The margin above a column's first row is dropped, and a table that
        // continues in the column starts with its header rows again.
        let above = if index == start {
            repeated_height(rows, index)
        } else {
            top_margin(row, used)
        };
        above + lead + row.height + trail
    };
    let column = |end: usize, extent: Units| Column {
        rows: start..end,
        extent,
        over: false,
        page: false,
        more: None,
    };
    let mut used = 0;
    // The last permitted cut so far, and how tall the rows before it are.
    let mut best = None;
    let mut next = start;
    loop {
        let with = used + need(next, used);
        if with > room {
            break;
        }
        used = with;
        next += 1;
        if next == limit {
            return column(next, used);
        }
        match rows[next].cut {
            Cut::Page => {
                return Column {
                    page: true,
                    ..column(next, used)
                };
            }
            Cut::Column => return column(next, used),
            Cut::Allowed => best = Some((next, used)),
            Cut::Forbidden => {}
        }
    }
    // The rows up to the next cut that is not forbidden: what a taller
    // column would take, and what this one takes if nothing fits it. A row
    // with a negative margin can end above the one before it, so a column
    // has room for them all only if it has room for the lowest.
    let (mut reach, mut to) = (used, next);
    let mut lowest = used;
    loop {
        reach += need(to, reach);
        lowest = lowest.max(reach);
        to += 1;
        if to == limit || rows[to].cut != Cut::Forbidden {
            break;
        }
    }
    match best {
        Some((end, extent)) => Column {
            more: Some(lowest),
            ..column(end, extent)
        },
        None => Column {
            over: true,
            page: to < limit && rows[to].cut == Cut::Page,
            more: Some(lowest),
            ..column(to, reach)
        },
    }
}

/// Fills up to `count` columns of height `room`, one after the other, with
/// the rows of `range`.
fn fill_columns(
    rows: &[Row],
    sets: &[Columns],
    range: Range<usize>,
    count: usize,
    room: Units,
) -> Vec<Column> {
    let mut filled: Vec<Column> = Vec::new();
    let mut at = range.start;
    while at < range.end && filled.len() < count {
        let column = fill(rows, sets, at, range.end, room);
        at = column.rows.end;
        let page = column.page;
        filled.push(column);
        if page {
            break;
        }
    }
    filled
}

/// Section 8.5: the columns of the least height, of at most `room`, that
/// take all the rows of `range` with none of them taller than that height.
fn balanced(
    rows: &[Row],
    sets: &[Columns],
    range: Range<usize>,
    count: usize,
    room: Units,
) -> Option<Vec<Column>> {
    // The tallest column is at least as tall as the rows are on average,
    // less what their negative margins take back.
    let least = |row: &Row| row.height + row.margin.min(0);
    let total: Units = rows[range.clone()].iter().map(least).sum();
    let mut height = total.max(0).div_euclid(count as Units);
    while height <= room {
        let filled = fill_columns(rows, sets, range.clone(), count, height);
        let all = filled.last().is_some_and(|last| last.rows.end == range.end);
        if all && filled.iter().all(|column| !column.over) {
            return Some(filled);
        }
        // Up to the least height at which a column takes more, which is
        // above this one, nothing changes.
        height = filled.iter().filter_map(|column| column.more).min()?;
    }
    None
}

/// Cuts the rows into pages, sections 8.2 and 8.5. Returns the rows of each
/// page, and where each row is on its page.
pub(crate) fn paginate(rows: &[Row], sets: &[Columns], height: Units) -> (Vec<Sheet>, Vec<Spot>) {
    let mut spots = vec![Spot::default(); rows.len()];
    // For each row, where the rows that follow each other in the same
    // columns, or in none, end.
    let mut run_end = vec![rows.len(); rows.len()];
    for index in (0..rows.len().saturating_sub(1)).rev() {
        run_end[index] = if rows[index + 1].columns == rows[index].columns {
            run_end[index + 1]
        } else {
            index + 1
        };
    }

    let mut sheets = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let mut strips: Vec<Strip> = Vec::new();
        let mut used = 0;
        let mut overfull = false;
        // The last permitted cut so far at which the content fits.
        let mut best = None;
        let mut next = start;
        let end = loop {
            if next == rows.len() {
                break next;
            }
            if next > start {
                match rows[next].cut {
                    Cut::Page => break next,
                    Cut::Forbidden => {}
                    // What overflows the page ends at the first permitted cut.
                    Cut::Allowed | Cut::Column if overfull => break next,
                    Cut::Allowed | Cut::Column => best = Some(next),
                }
            }
            let row = &rows[next];
            let top = used + top_margin(row, used);
            let Some(id) = row.columns else {
                // A table that continues on this page starts with its header rows again.
                let repeated = if next == start {
                    repeated_height(rows, next)
                } else {
                    0
                };
                let content = top + repeated + row.lead;
                let bottom = content + row.height + row.trail;
                if bottom > height && !overfull {
                    if let Some(best) = best {
                        break best;
                    }
                    overfull = true;
                }
                spots[next] = Spot {
                    top,
                    content,
                    bottom,
                };
                match strips.last_mut() {
                    Some(strip) if strip.columns.is_none() && strip.rows.end == next => {
                        strip.rows.end = next + 1
                    }
                    _ => strips.push(Strip {
                        rows: next..next + 1,
                        x: 0,
                        columns: None,
                        floor: 0,
                        bottom: 0,
                    }),
                }
                used = bottom;
                next += 1;
                continue;
            };

            // Section 8.5: the columns of a block, from here to the end of
            // the page, or to where the rows that are in them end.
            let set = &sets[id];
            let limit = run_end[next];
            let last = set.rows.end - 1;
            let above = if set.rows.start == next { set.lead } else { 0 };
            let below = if rows[last].columns == Some(id) {
                rows[last].trail - set.trail
            } else {
                0
            };
            let room = height - top - above - below;
            let mut filled = fill_columns(rows, sets, next..limit, set.count, room);
            let reached = filled.last().map_or(next, |column| column.rows.end);
            let over = filled.iter().any(|column| column.over);
            if over && !overfull {
                if let Some(best) = best {
                    break best;
                }
                overfull = true;
            }
            // The columns before a block that takes all of them are made
            // equal. So are the block's last ones and those that a forced
            // cut of the page ends, if the block asks for that.
            let cut = filled.last().is_some_and(|column| column.page);
            let spanned = reached == limit && limit < set.rows.end;
            if (reached == limit || cut)
                && !over
                && (spanned || set.balance)
                && let Some(equal) = balanced(rows, sets, next..reached, set.count, room)
            {
                filled = equal;
            }
            let tallest = filled.iter().map(|column| column.extent).max().unwrap_or(0);
            let floor = top + above + tallest;
            let bottom = floor + if reached == set.rows.end { below } else { 0 };
            for (number, column) in filled.iter().enumerate() {
                let column_top = top + above;
                let mut y = column_top;
                for index in column.rows.clone() {
                    let row = &rows[index];
                    let (lead, trail) = inside(rows, sets, index);
                    let first = index == column.rows.start;
                    let (row_top, repeated) = if first {
                        (y, repeated_height(rows, index))
                    } else {
                        (y + top_margin(row, y - column_top), 0)
                    };
                    let content = row_top + repeated + lead;
                    spots[index] = Spot {
                        top: if index == next { top } else { row_top },
                        content,
                        bottom: content + row.height + trail,
                    };
                    y = content + row.height + trail;
                }
                strips.push(Strip {
                    rows: column.rows.clone(),
                    x: number as Units * set.step,
                    columns: Some(id),
                    floor,
                    bottom,
                });
            }
            used = bottom;
            next = reached;
            if reached < limit {
                // The page ends in the block's columns.
                break reached;
            }
        };
        // What was placed after the cut is of the next page.
        strips.retain_mut(|strip| {
            strip.rows.end = strip.rows.end.min(end);
            strip.rows.start < strip.rows.end
        });
        sheets.push(Sheet {
            rows: start..end,
            overfull,
            strips,
        });
        start = end;
    }
    (sheets, spots)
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
            columns: None,
        }
    }

    fn pages(rows: &[Row], height: Units) -> Vec<(usize, usize, bool)> {
        paginate(rows, &[], height)
            .0
            .into_iter()
            .map(|sheet| (sheet.rows.start, sheet.rows.end, sheet.overfull))
            .collect()
    }

    #[test]
    fn a_formula_becomes_items_relative_to_its_baseline() {
        let size = 12 * pmd_style::PT;
        let formula = pmd_math::compose("x+1", false, size, [0, 0, 0]).unwrap();
        let items = math_items(&formula);
        assert!(!items.is_empty());
        assert!(items.iter().all(|item| match item {
            Item::Path { y, .. } | Item::Rect { y, .. } => *y >= -formula.above,
            _ => true,
        }));
    }

    #[test]
    fn a_fraction_bar_becomes_a_stroked_path() {
        let size = 12 * pmd_style::PT;
        let formula = pmd_math::compose(" \\frac{1}{2}", true, size, [0, 0, 0]).unwrap();
        let items = math_items(&formula);
        assert!(items.iter().any(|item| matches!(
            item,
            Item::Path {
                fill: false,
                stroke,
                ..
            } if *stroke > 0
        )));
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
            row(100, Cut::Page),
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

    /// Rows in the two columns of one block, which starts with the first of
    /// them and ends with the last.
    fn in_columns(
        mut rows: Vec<Row>,
        range: Range<usize>,
        balance: bool,
    ) -> (Vec<Row>, [Columns; 1]) {
        rows[range.clone()]
            .iter_mut()
            .for_each(|row| row.columns = Some(0));
        let set = Columns {
            count: 2,
            step: 1000,
            balance,
            rows: range,
            lead: 0,
            trail: 0,
        };
        (rows, [set])
    }

    /// The columns and the other strips of each page: their rows and how far
    /// right they are.
    fn strips(rows: &[Row], sets: &[Columns], height: Units) -> Vec<Vec<(usize, usize, Units)>> {
        paginate(rows, sets, height)
            .0
            .iter()
            .map(|sheet| {
                let strips = sheet.strips.iter();
                strips.map(|s| (s.rows.start, s.rows.end, s.x)).collect()
            })
            .collect()
    }

    #[test]
    fn columns_fill_the_page_and_are_made_equal_where_their_rows_end() {
        // Three rows fit a column of 350: 100, and 110 for each one after it.
        let (rows, sets) = in_columns(
            (0..10).map(|_| row(100, Cut::Allowed)).collect(),
            0..10,
            true,
        );
        assert_eq!(
            strips(&rows, &sets, 350),
            [
                vec![(0, 3, 0), (3, 6, 1000)],
                // Four rows are left: two and two, not three and one.
                vec![(6, 8, 0), (8, 10, 1000)],
            ]
        );
        let (_, spots) = paginate(&rows, &sets, 350);
        assert_eq!((spots[3].top, spots[5].bottom), (0, 320));
        assert_eq!(
            (spots[7].bottom, spots[8].top, spots[9].bottom),
            (210, 0, 210)
        );

        // A block that does not ask for equal columns fills them in order.
        let plain =
            |count: usize| -> Vec<Row> { (0..count).map(|_| row(100, Cut::Allowed)).collect() };
        let (rows, sets) = in_columns(plain(4), 0..4, false);
        assert_eq!(strips(&rows, &sets, 350), [vec![(0, 3, 0), (3, 4, 1000)]]);

        // A forced cut of the page ends the columns as the end of the block does.
        let (mut rows, sets) = in_columns(plain(5), 0..5, true);
        rows[4].cut = Cut::Page;
        assert_eq!(
            strips(&rows, &sets, 350),
            [vec![(0, 2, 0), (2, 4, 1000)], vec![(4, 5, 0)]]
        );
        let (mut rows, sets) = in_columns(plain(5), 0..5, false);
        rows[4].cut = Cut::Page;
        assert_eq!(
            strips(&rows, &sets, 350),
            [vec![(0, 3, 0), (3, 4, 1000)], vec![(4, 5, 0)]]
        );
    }

    #[test]
    fn columns_are_cut_only_where_a_cut_is_permitted() {
        let mut plain: Vec<Row> = (0..3).map(|_| row(100, Cut::Allowed)).collect();
        plain[2].cut = Cut::Forbidden;
        let (rows, sets) = in_columns(plain, 0..3, true);
        // The last two rows stay together, so the least height is theirs.
        assert_eq!(strips(&rows, &sets, 350), [vec![(0, 1, 0), (1, 3, 1000)]]);

        // A forced cut between columns, and one of the page.
        let mut plain: Vec<Row> = (0..4).map(|_| row(100, Cut::Allowed)).collect();
        plain[1].cut = Cut::Column;
        plain[3].cut = Cut::Page;
        let (rows, sets) = in_columns(plain, 0..4, true);
        assert_eq!(
            strips(&rows, &sets, 350),
            [vec![(0, 1, 0), (1, 3, 1000)], vec![(3, 4, 0)]]
        );
    }

    #[test]
    fn columns_start_under_what_is_above_them_and_end_above_what_follows() {
        let (rows, sets) = in_columns((0..6).map(|_| row(100, Cut::Allowed)).collect(), 1..5, true);
        let (sheets, spots) = paginate(&rows, &sets, 1000);
        assert_eq!(sheets.len(), 1);
        // The margin above the first row of the columns is above all of them.
        assert_eq!((spots[1].top, spots[2].bottom), (110, 320));
        assert_eq!((spots[3].top, spots[4].bottom), (110, 320));
        assert_eq!((spots[5].top, spots[5].bottom), (330, 430));

        // With 320 used, what is left of the page holds no row of 100: the
        // columns start the next page.
        let (rows, sets) = in_columns((0..6).map(|_| row(100, Cut::Allowed)).collect(), 3..6, true);
        assert_eq!(
            strips(&rows, &sets, 350),
            [vec![(0, 3, 0)], vec![(3, 5, 0), (5, 6, 1000)]]
        );
        // If no cut is permitted above them, they stay and overflow: each
        // column takes its rows up to the first permitted cut.
        let (mut rows, sets) =
            in_columns((0..6).map(|_| row(100, Cut::Allowed)).collect(), 3..6, true);
        rows[1..4]
            .iter_mut()
            .for_each(|row| row.cut = Cut::Forbidden);
        let (sheets, _) = paginate(&rows, &sets, 350);
        assert_eq!((sheets[0].rows.clone(), sheets[0].overfull), (0..5, true));
    }

    #[test]
    fn a_row_taller_than_its_column_overflows_and_says_so() {
        let (rows, sets) = in_columns(
            vec![
                row(100, Cut::Allowed),
                row(500, Cut::Allowed),
                row(100, Cut::Allowed),
            ],
            0..3,
            true,
        );
        let (sheets, spots) = paginate(&rows, &sets, 350);
        assert_eq!(strips(&rows, &sets, 350)[0], [(0, 1, 0), (1, 2, 1000)]);
        assert!(sheets[0].overfull);
        assert_eq!((spots[1].top, spots[1].bottom), (0, 500));
        assert_eq!(strips(&rows, &sets, 350)[1], [(2, 3, 0)]);
    }

    #[test]
    fn rows_with_negative_margins_are_shared_between_columns() {
        let in_columns = |rows: &[(Units, Units, Cut)]| {
            let rows = rows.iter().map(|&(margin, height, cut)| Row {
                margin,
                ..row(height, cut)
            });
            in_columns(rows.collect(), 0..3, true)
        };
        // The second row ends above the end of the first, and may not be cut
        // from it. A column with room for the two is as tall as the first
        // alone, and then the third fits under the second.
        let (rows, sets) = in_columns(&[
            (0, 300, Cut::Allowed),
            (-200, 100, Cut::Forbidden),
            (0, 100, Cut::Allowed),
        ]);
        assert_eq!(strips(&rows, &sets, 1000), [vec![(0, 3, 0)]]);

        // Each row lies over most of the one above it. Two of them take 110
        // and three take 120, so 110 is enough for two columns, though the
        // rows are 150 for each column if nothing is taken back.
        let (rows, sets) = in_columns(&[(-90, 100, Cut::Allowed); 3]);
        assert_eq!(strips(&rows, &sets, 1000), [vec![(0, 2, 0), (2, 3, 1000)]]);
    }

    #[test]
    fn what_a_block_has_above_and_under_its_columns_is_outside_them() {
        let (mut rows, mut sets) =
            in_columns((0..4).map(|_| row(100, Cut::Allowed)).collect(), 0..4, true);
        // 30 of border and padding above the block's first row, 7 of which is
        // of a box inside the columns. 20 under its last row, 5 of it inside.
        rows[0].lead = 30;
        sets[0].lead = 23;
        rows[3].trail = 20;
        sets[0].trail = 5;
        let (sheets, spots) = paginate(&rows, &sets, 1000);
        // The first column: 7 + 100, then 10 + 100. The second: 100, then 10 + 100 + 5.
        assert_eq!(
            (spots[0].top, spots[0].content, spots[1].bottom),
            (0, 30, 240)
        );
        assert_eq!(
            (spots[2].top, spots[2].content, spots[3].bottom),
            (23, 23, 238)
        );
        let column = &sheets[0].strips[1];
        assert_eq!((column.floor, column.bottom), (240, 255));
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
