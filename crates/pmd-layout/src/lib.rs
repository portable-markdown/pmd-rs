//! Layout engine of the Portable Markdown.
//!
//! This implements `LAYOUT.md` for left-to-right text: every block and inline
//! construct of the body, embedded fonts and images, form fields, the places
//! of comments, pagination, page labels, page references and page margin
//! boxes. Right-to-left text reports `not-implemented`.
#![forbid(unsafe_code)]

mod flow;
mod fonts;
mod images;
mod margins;
mod svg;
mod text;

use std::collections::HashMap;
use std::fmt::Write;

use pmd_parser::{Document, Error};
use pmd_style::{Cascade, CounterStyle, Page, Rgb, Stylesheet, Units};

pub use fonts::Fonts;
pub use images::Image;

/// The layout rules this crate implements.
pub const LAYOUT_VERSION: u32 = 1;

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
            | Item::Field { x, y, .. } => {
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
    /// Writes the layout as plain text, one item per line, with every length in
    /// units. Two layouts are the same exactly when their dumps are equal.
    ///
    /// With `glyphs`, each run also lists its glyph ids and positions.
    pub fn dump(&self, glyphs: bool) -> String {
        let mut out = format!("layout {LAYOUT_VERSION}\n");
        for (index, face) in self.fonts.faces.iter().enumerate() {
            let slant = if face.italic { "italic" } else { "normal" };
            let _ = writeln!(
                out,
                "face {index} {:?} {} {slant}",
                face.family, face.weight
            );
        }
        for (index, image) in self.images.iter().enumerate() {
            let _ = writeln!(
                out,
                "asset {index} {:?} {} {}",
                image.id, image.width, image.height
            );
        }
        for (number, items) in self.pages.iter().enumerate() {
            let _ = writeln!(
                out,
                "page {} {} {} {:?}",
                number + 1,
                self.page.width,
                self.page.height,
                self.labels[number]
            );
            for item in items {
                match item {
                    Item::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    } => {
                        let _ = writeln!(out, "rect {x} {y} {width} {height} {}", hex(*color));
                    }
                    Item::Text(run) => {
                        let _ = write!(
                            out,
                            "text {} {} {} {} {} {:?}",
                            run.x,
                            run.baseline,
                            run.face,
                            run.size,
                            hex(run.color),
                            run.text
                        );
                        if glyphs {
                            for glyph in &run.glyphs {
                                let _ = write!(out, " {}:{}:{}", glyph.id, glyph.x, glyph.y);
                            }
                        }
                        out.push('\n');
                    }
                    Item::Image {
                        x,
                        y,
                        width,
                        height,
                        image,
                    } => {
                        let _ = writeln!(out, "image {x} {y} {width} {height} {image}");
                    }
                    Item::Anchor { x, y, id } => {
                        let _ = writeln!(out, "anchor {x} {y} {id:?}");
                    }
                    Item::Comment {
                        x,
                        y,
                        width,
                        height,
                        comment,
                    } => {
                        let _ = writeln!(out, "comment {x} {y} {width} {height} {comment}");
                    }
                    Item::Field {
                        x,
                        y,
                        width,
                        height,
                        name,
                        value,
                    } => {
                        let _ = write!(out, "field {x} {y} {width} {height} {name:?}");
                        if let Some(value) = value {
                            let _ = write!(out, " {value:?}");
                        }
                        out.push('\n');
                    }
                }
            }
        }
        out
    }
}
