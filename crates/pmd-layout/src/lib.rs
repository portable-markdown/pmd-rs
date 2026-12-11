//! Layout engine of the Portable Markdown.
//!
//! This implements `LAYOUT.md` for left-to-right text: every block and inline
//! construct of the body, embedded fonts and images, form fields, the places
//! of comments, pagination, page labels, page references and page margin
//! boxes. Right-to-left text reports `not-implemented`.
#![forbid(unsafe_code)]

mod drawing;
mod flate;
mod flow;
mod fonts;
mod images;
mod margins;
mod pdf;
mod subset;
mod svg;
mod text;

use std::borrow::Cow;
use std::collections::HashMap;

use pmd_parser::{Document, Error, Raw, Record, Recorded, RecordedPage};
use pmd_style::{Cascade, CounterStyle, Features, Page, Rgb, Stylesheet, Units};

pub use fonts::Fonts;
pub use images::Image;

/// The layout rules this crate implements.
pub use pmd_parser::LAYOUT_VERSION;

/// How many times layout may run before the page references must have
/// settled: section 8.4 of `LAYOUT.md`.
const MAX_PASSES: usize = 8;

/// One glyph of a run. `x` and `y` are offsets from the run's origin on the
/// baseline, with `y` pointing up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub id: u32,
    pub x: Units,
    pub y: Units,
    /// Where the text this glyph stands for starts in its run's text, in
    /// bytes. The glyphs of one ligature or one accented letter share it.
    pub cluster: u32,
}

/// Text in one face, size and colour, on one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextRun {
    /// Left end of the run.
    pub x: Units,
    pub baseline: Units,
    /// Index into the document's faces.
    pub face: usize,
    pub size: Units,
    pub color: Rgb,
    /// The font features the text is shaped with, in the order they apply.
    pub features: Features,
    pub text: String,
    pub glyphs: Vec<Glyph>,
}

/// Something painted on a page. Positions are measured from the page's top left corner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Rect {
        x: Units,
        y: Units,
        width: Units,
        height: Units,
        color: Rgb,
    },
    Text(TextRun),
    /// An image, stretched to fill the rectangle. `image` is an index into [`Layout::images`].
    Image {
        x: Units,
        y: Units,
        width: Units,
        height: Units,
        image: usize,
    },
    /// The place of the element with this id. Nothing is painted for it.
    Anchor {
        x: Units,
        y: Units,
        id: String,
    },
    /// Where a comment applies: the top corner of the block it is about, with
    /// no width or height, or the part of its quoted passage on one line.
    /// `comment` counts the comments of the comments section from zero.
    Comment {
        x: Units,
        y: Units,
        width: Units,
        height: Units,
        comment: usize,
    },
    /// The box of a form field. What the box shows is in the items after it.
    Field {
        x: Units,
        y: Units,
        width: Units,
        height: Units,
        name: String,
        /// For a choice, the value it stands for.
        value: Option<String>,
        /// The font of the field: how text that is typed into it looks.
        /// The face is the first of the field's style.
        face: usize,
        size: Units,
        color: Rgb,
        features: Features,
    },
    /// Where a heading starts: its top corner. `heading` counts the headings
    /// of the body from zero.
    Heading {
        x: Units,
        y: Units,
        heading: usize,
    },
    /// The part of a link on one line. `target` is what the link leads to:
    /// `#` and an id of the body, or a URL.
    Link {
        x: Units,
        y: Units,
        width: Units,
        height: Units,
        target: String,
    },
}

impl Item {
    pub(crate) fn shift_down(&mut self, by: Units) {
        self.offset(0, by);
    }

    /// Moves the item right and down.
    pub(crate) fn offset(&mut self, right: Units, down: Units) {
        match self {
            Item::Rect { x, y, .. }
            | Item::Image { x, y, .. }
            | Item::Anchor { x, y, .. }
            | Item::Comment { x, y, .. }
            | Item::Field { x, y, .. }
            | Item::Heading { x, y, .. }
            | Item::Link { x, y, .. } => {
                *x += right;
                *y += down;
            }
            Item::Text(run) => {
                run.x += right;
                run.baseline += down;
            }
        }
    }
}

/// The number of a page, how it is written, and the number of the last page
/// that is numbered in one run with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PageNumber {
    pub number: u64,
    pub style: CounterStyle,
    pub last: u64,
}

/// A document laid out into pages.
pub struct Layout {
    pub page: Page,
    /// The items of each page, in painting order.
    pub pages: Vec<Vec<Item>>,
    /// The label of each page: its number as the document writes it.
    pub labels: Vec<String>,
    /// Problems that do not stop layout, such as a line wider than its block.
    pub warnings: Vec<Error>,
    /// The images the pages use. An [`Item::Image`] names one by its index.
    pub images: Vec<Image>,
    fonts: Fonts,
}

/// Lays out a document with its own style section and embedded fonts.
pub fn layout(doc: &Document<'_>) -> Result<Layout, Error> {
    let sheet = Stylesheet::new(doc.style)?;
    let fonts = Fonts::load(doc, &sheet)?;
    let mut shaper = text::Shaper::default();
    // Section 8.4: the label each page reference shows, as the pass before found it.
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut unsettled = 0;
    for _ in 0..MAX_PASSES {
        let pass = lay_out_once(doc, &sheet, &fonts, &mut shaper, &refs)?;
        let changed = pass
            .refs
            .iter()
            .find(|(id, label, _)| refs.get(id) != Some(label));
        let Some((_, _, line)) = changed else {
            return Ok(Layout {
                page: sheet.page,
                pages: pass.pages,
                labels: pass.labels,
                warnings: pass.warnings,
                images: pass.images,
                fonts,
            });
        };
        unsettled = *line;
        refs = pass
            .refs
            .into_iter()
            .map(|(id, label, _)| (id, label))
            .collect();
    }
    Err(Error::new(
        unsettled,
        "unstable-reference",
        format!("the page references did not settle in {MAX_PASSES} passes"),
    ))
}

/// What one pass of layout gives.
struct Pass {
    pages: Vec<Vec<Item>>,
    labels: Vec<String>,
    warnings: Vec<Error>,
    images: Vec<Image>,
    /// For each page reference: the id it names, the label of the page that
    /// id is on, and the line of the reference.
    refs: Vec<(String, String, usize)>,
}

/// Numbers the pages: section 3.7. `starts` holds the first row of each block
/// that has a `page-label`, in the order of the body.
fn number_pages(
    pages: &[std::ops::Range<usize>],
    starts: &[(usize, pmd_style::PageLabel)],
) -> Vec<PageNumber> {
    let mut numbers: Vec<PageNumber> = Vec::with_capacity(pages.len());
    // The first page of each run of numbers.
    let mut runs = vec![0];
    let mut starts = starts.iter().peekable();
    let (mut style, mut number) = (CounterStyle::Decimal, 1);
    for (index, rows) in pages.iter().enumerate() {
        let mut restarted = false;
        while let Some((_, label)) = starts.next_if(|(row, _)| *row < rows.end) {
            (style, number) = (label.style, label.start);
            restarted = true;
        }
        if restarted && index > 0 {
            runs.push(index);
        }
        numbers.push(PageNumber {
            number,
            style,
            last: number,
        });
        number += 1;
    }
    runs.push(numbers.len());
    for run in runs.windows(2) {
        let last = numbers[run[1] - 1].number;
        numbers[run[0]..run[1]]
            .iter_mut()
            .for_each(|page| page.last = last);
    }
    numbers
}

fn lay_out_once(
    doc: &Document<'_>,
    sheet: &Stylesheet,
    fonts: &Fonts,
    shaper: &mut text::Shaper,
    refs: &HashMap<String, String>,
) -> Result<Pass, Error> {
    let page = sheet.page;
    let area = flow::Area {
        x: page.margin_left,
        width: page.width - page.margin_left - page.margin_right,
    };
    let content_height = page.height - page.margin_top - page.margin_bottom;

    let mut flow = flow::Flow::new(
        doc,
        fonts,
        Cascade::new(sheet),
        std::mem::take(shaper),
        refs,
    );
    flow.body(area)?;
    let flow::Flow {
        mut rows,
        mut decos,
        mut warnings,
        images,
        shaper: used,
        labels,
        wanted,
        ..
    } = flow;
    *shaper = used;

    // Outer boxes are painted before the boxes inside them.
    decos.sort_by_key(|deco| (deco.rows.start, std::cmp::Reverse(deco.rows.end)));

    let mut pages = Vec::new();
    let cuts = flow::paginate(&rows, content_height);
    let ranges: Vec<_> = cuts.iter().map(|(range, _)| range.clone()).collect();
    let numbers = number_pages(&ranges, &labels);
    for (number, (range, overfull)) in cuts.into_iter().enumerate() {
        if overfull {
            warnings.push(Error::new(
                0,
                "overfull-page",
                format!("page {} is taller than the page's content area", number + 1),
            ));
        }
        // A table that continues on this page starts with its header rows again.
        let header = rows[range.start].repeat.clone().unwrap_or(0..0);
        // Where each row of this page starts, where its content starts, and where it ends.
        let mut tops = Vec::with_capacity(range.len());
        let mut y = page.margin_top;
        for index in range.clone() {
            let row = &rows[index];
            y += flow::top_margin(row, y - page.margin_top);
            let top = y;
            if index == range.start {
                y += flow::repeated_height(&rows, index);
            }
            let content = y + row.lead;
            let bottom = content + row.height + row.trail;
            tops.push((top, content, bottom));
            y = bottom;
        }
        let at = |index: usize| tops[index - range.start];

        let mut items = Vec::new();
        for deco in decos
            .iter()
            .filter(|deco| deco.rows.start < range.end && deco.rows.end > range.start)
        {
            // Section 8.3: a box cut by a page has its top and bottom borders
            // and padding only at its real start and end.
            let starts_here = deco.rows.start >= range.start;
            let ends_here = deco.rows.end <= range.end;
            let first = deco.rows.start.max(range.start);
            let last = deco.rows.end.min(range.end) - 1;
            let top = if starts_here {
                at(first).0 + deco.lead_before
            } else {
                at(first).0
            };
            let bottom = if ends_here {
                let (_, content, _) = at(last);
                let border = deco.borders.bottom.map_or(0, |b| b.width);
                content + rows[last].height + deco.trail_before + deco.padding_bottom + border
            } else {
                at(last).2
            };
            let borders = flow::Borders {
                top: deco.borders.top.filter(|_| starts_here),
                bottom: deco.borders.bottom.filter(|_| ends_here),
                ..deco.borders
            };
            flow::paint_box(
                &mut items,
                (deco.x, deco.width),
                (top, bottom),
                deco.background,
                borders,
            );
        }
        let mut repeated_top = page.margin_top;
        for row in &rows[header] {
            // The header's ids stay where the header first is.
            let painted = row
                .items
                .iter()
                .filter(|item| !matches!(item, Item::Anchor { .. } | Item::Comment { .. }));
            for mut item in painted.cloned() {
                item.shift_down(repeated_top);
                items.push(item);
            }
            repeated_top += row.height;
        }
        for index in range.clone() {
            let content = at(index).1;
            // A header row keeps its items, to be painted again.
            let row_items = if rows[index].header {
                rows[index].items.clone()
            } else {
                std::mem::take(&mut rows[index].items)
            };
            for mut item in row_items {
                item.shift_down(content);
                items.push(item);
            }
        }
        pages.push(items);
    }
    if pages.is_empty() {
        pages.push(Vec::new());
    }
    let numbers = if numbers.is_empty() {
        vec![PageNumber {
            number: 1,
            style: CounterStyle::Decimal,
            last: 1,
        }]
    } else {
        numbers
    };
    let labels: Vec<String> = numbers
        .iter()
        .map(|page| page.style.format(page.number))
        .collect();

    // The page each id is on.
    let mut places: HashMap<&str, usize> = HashMap::new();
    for (index, items) in pages.iter().enumerate() {
        for item in items {
            if let Item::Anchor { id, .. } = item {
                places.entry(id).or_insert(index);
            }
        }
    }
    let mut found = Vec::with_capacity(wanted.len());
    for (id, line) in wanted {
        let Some(&index) = places.get(id.as_str()) else {
            let message = format!("nothing in the document has the id `{id}`");
            return Err(Error::new(line, "unknown-id", message));
        };
        found.push((id, labels[index].clone(), line));
    }

    margins::paint(
        doc,
        sheet,
        fonts,
        shaper,
        page,
        &numbers,
        &mut pages,
        &mut warnings,
    )?;
    Ok(Pass {
        pages,
        labels,
        warnings,
        images: images.list,
        refs: found,
    })
}

fn hex(color: Rgb) -> String {
    format!("{:02x}{:02x}{:02x}", color[0], color[1], color[2])
}

impl Layout {
    /// The layout as the records of a layout section: section 10 of
    /// `LAYOUT.md`. Two layouts are the same exactly when their records are.
    pub fn recorded(&self) -> Recorded<'_> {
        let faces = self.fonts.faces.iter();
        let mut pages = Vec::with_capacity(self.pages.len());
        for (items, label) in self.pages.iter().zip(&self.labels) {
            let mut records: Vec<Record<'_>> = Vec::with_capacity(items.len() / 4);
            // The font of the run before, which a `font` record has stated.
            let mut font: Option<(usize, Units, Rgb, &Features)> = None;
            for item in items {
                let record = match item {
                    Item::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    } => Record::Rect {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        color: *color,
                    },
                    Item::Text(run) => {
                        let stated = (run.face, run.size, run.color, &run.features);
                        if font != Some(stated) {
                            font = Some(stated);
                            records.push(Record::Font {
                                face: run.face,
                                size: run.size,
                                color: run.color,
                                features: run.features.to_vec(),
                            });
                        }
                        let word = (run.x, Cow::Borrowed(run.text.as_str()));
                        // Runs that follow one another on a baseline are one record.
                        if let Some(Record::Text { baseline, words }) = records.last_mut()
                            && *baseline == run.baseline
                        {
                            words.push(word);
                            continue;
                        }
                        Record::Text {
                            baseline: run.baseline,
                            words: vec![word],
                        }
                    }
                    Item::Image {
                        x,
                        y,
                        width,
                        height,
                        image,
                    } => Record::Image {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        asset: Cow::Borrowed(&self.images[*image].id),
                    },
                    Item::Anchor { x, y, id } => Record::Anchor {
                        x: *x,
                        y: *y,
                        id: Cow::Borrowed(id),
                    },
                    Item::Comment {
                        x,
                        y,
                        width,
                        height,
                        comment,
                    } => Record::Comment {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        comment: *comment,
                    },
                    Item::Field {
                        x,
                        y,
                        width,
                        height,
                        name,
                        value,
                        face,
                        size,
                        color,
                        features,
                    } => {
                        // The font in force is the font of the field.
                        let stated = (*face, *size, *color, features);
                        if font != Some(stated) {
                            font = Some(stated);
                            records.push(Record::Font {
                                face: *face,
                                size: *size,
                                color: *color,
                                features: features.to_vec(),
                            });
                        }
                        Record::Field {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *height,
                            name: Cow::Borrowed(name),
                            value: value.as_deref().map(Cow::Borrowed),
                        }
                    }
                    Item::Heading { x, y, heading } => Record::Heading {
                        x: *x,
                        y: *y,
                        heading: *heading,
                    },
                    Item::Link {
                        x,
                        y,
                        width,
                        height,
                        target,
                    } => Record::Link {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *height,
                        target: Cow::Borrowed(target),
                    },
                };
                records.push(record);
            }
            pages.push(RecordedPage {
                line: 0,
                width: self.page.width,
                height: self.page.height,
                label: Cow::Borrowed(label),
                records,
            });
        }
        Recorded {
            version: LAYOUT_VERSION,
            faces: faces
                .map(|face| Cow::Borrowed(face.asset.as_str()))
                .collect(),
            pages,
        }
    }

    /// The text of the layout section that records this layout, as
    /// [`pmd_parser::with_layout`] takes it.
    pub fn record(&self) -> String {
        self.recorded().write()
    }

    /// Checks a layout section against this layout, which must be the layout
    /// of the section's document. The section is right only if it is, byte
    /// for byte, what [`Layout::record`] gives.
    pub fn confirm(&self, section: &Raw<'_>) -> Result<(), Error> {
        let record = self.record();
        if record == section.text {
            return Ok(());
        }
        let (mut ours, mut theirs) = (record.split('\n'), section.text.split('\n'));
        let mut line = section.line + 1;
        let (ours, theirs) = loop {
            match (ours.next(), theirs.next()) {
                (ours, theirs) if ours != theirs => break (ours, theirs),
                _ => line += 1,
            }
        };
        let show = |record: Option<&str>| match record {
            Some(record) => format!("`{record}`"),
            None => "nothing more".to_string(),
        };
        let message = format!(
            "the layout section is not the layout of this document: it has {} where layout gives {}",
            show(theirs),
            show(ours)
        );
        Err(Error::new(line, "stale-layout", message))
    }
}

/// Builds the pages of a document from its layout section, as a viewer does:
/// section 1.2 of `LAYOUT.md`. Nothing is laid out and the style section is
/// not read. Each word is shaped, so that its glyphs can be painted.
///
/// The section is taken at its word. [`Layout::confirm`] tells whether it is
/// the layout of the document.
pub fn paint(doc: &Document<'_>) -> Result<Layout, Error> {
    let Some(raw) = &doc.layout else {
        let message = "the file has no layout section";
        return Err(Error::new(0, "no-layout", message));
    };
    let recorded = Recorded::read(raw)?;
    let faces = recorded.faces.iter().map(|face| face.as_ref());
    let fonts = Fonts::of_assets(doc, faces, raw.line + 2)?;
    let mut shaper = text::Shaper::default();
    let mut images = images::Images::default();
    let mut pages = Vec::with_capacity(recorded.pages.len());
    let mut labels = Vec::with_capacity(recorded.pages.len());
    let (mut width, mut height) = (0, 0);
    for page in recorded.pages {
        let fail = |(code, message): text::Problem| Error::new(page.line, code, message);
        (width, height) = (page.width, page.height);
        let mut items = Vec::with_capacity(page.records.len());
        let mut font: Option<(usize, Units, Rgb, Features)> = None;
        for record in page.records {
            items.push(match record {
                Record::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => Item::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                },
                Record::Font {
                    face,
                    size,
                    color,
                    features,
                } => {
                    font = Some((face, size, color, features.into()));
                    continue;
                }
                Record::Text { baseline, words } => {
                    // The reader has seen to it that a font comes first.
                    let Some((face, size, color, features)) = &font else {
                        continue;
                    };
                    for (x, word) in words {
                        let mut run = TextRun {
                            x,
                            baseline,
                            face: *face,
                            size: *size,
                            color: *color,
                            features: features.clone(),
                            text: word.into_owned(),
                            glyphs: Vec::new(),
                        };
                        run.glyphs = shaper.word(&fonts, &run).map_err(fail)?;
                        items.push(Item::Text(run));
                    }
                    continue;
                }
                Record::Image {
                    x,
                    y,
                    width,
                    height,
                    asset,
                } => Item::Image {
                    x,
                    y,
                    width,
                    height,
                    image: images.index(doc, &asset).map_err(fail)?,
                },
                Record::Anchor { x, y, id } => Item::Anchor {
                    x,
                    y,
                    id: id.into_owned(),
                },
                Record::Comment {
                    x,
                    y,
                    width,
                    height,
                    comment,
                } => Item::Comment {
                    x,
                    y,
                    width,
                    height,
                    comment,
                },
                Record::Field {
                    x,
                    y,
                    width,
                    height,
                    name,
                    value,
                } => {
                    // The reader has seen to it that a font comes first.
                    let Some((face, size, color, features)) = &font else {
                        continue;
                    };
                    Item::Field {
                        x,
                        y,
                        width,
                        height,
                        name: name.into_owned(),
                        value: value.map(Cow::into_owned),
                        face: *face,
                        size: *size,
                        color: *color,
                        features: features.clone(),
                    }
                }
                Record::Heading { x, y, heading } => Item::Heading { x, y, heading },
                Record::Link {
                    x,
                    y,
                    width,
                    height,
                    target,
                } => Item::Link {
                    x,
                    y,
                    width,
                    height,
                    target: target.into_owned(),
                },
            });
        }
        pages.push(items);
        labels.push(page.label.into_owned());
    }
    Ok(Layout {
        // A layout section says how large a page is, and nothing of its margins.
        page: Page {
            width,
            height,
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
            margin_left: 0,
        },
        pages,
        labels,
        warnings: Vec::new(),
        images: images.list,
        fonts,
    })
}
