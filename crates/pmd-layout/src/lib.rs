//! Layout engine of the Portable Markdown.
//!
//! This implements `LAYOUT.md` for left-to-right text: every block and inline
//! construct of the body, embedded fonts and images, pagination and page
//! margin boxes. Right-to-left text reports `not-implemented`.
#![forbid(unsafe_code)]

mod flow;
mod fonts;
mod images;
mod margins;
mod svg;
mod text;

use std::fmt::Write;

use pmd_parser::{Document, Error};
use pmd_style::{Cascade, Page, Rgb, Stylesheet, Units};

pub use fonts::Fonts;
pub use images::Image;

/// The layout rules this crate implements.
pub const LAYOUT_VERSION: u32 = 1;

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
}

impl Item {
    pub(crate) fn shift_down(&mut self, by: Units) {
        match self {
            Item::Rect { y, .. } | Item::Image { y, .. } => *y += by,
            Item::Text(run) => run.baseline += by,
        }
    }
}

/// A document laid out into pages.
pub struct Layout {
    pub page: Page,
    /// The items of each page, in painting order.
    pub pages: Vec<Vec<Item>>,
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
    let page = sheet.page;
    let area = flow::Area {
        x: page.margin_left,
        width: page.width - page.margin_left - page.margin_right,
    };
    let content_height = page.height - page.margin_top - page.margin_bottom;

    let mut flow = flow::Flow::new(doc, &fonts, Cascade::new(&sheet));
    flow.body(area)?;
    let flow::Flow {
        mut rows,
        mut decos,
        mut warnings,
        images,
        mut shaper,
        ..
    } = flow;

    // Outer boxes are painted before the boxes inside them.
    decos.sort_by_key(|deco| (deco.rows.start, std::cmp::Reverse(deco.rows.end)));

    let mut pages = Vec::new();
    for (number, (range, overfull)) in flow::paginate(&rows, content_height)
        .into_iter()
        .enumerate()
    {
        if overfull {
            warnings.push(Error::new(
                0,
                "overfull-page",
                format!("page {} is taller than the page's content area", number + 1),
            ));
        }
        // A table that continues on this page starts with its header row again.
        let header = rows[range.start].repeat;
        // Where each row of this page starts, where its content starts, and where it ends.
        let mut tops = Vec::with_capacity(range.len());
        let mut y = page.margin_top;
        for index in range.clone() {
            let row = &rows[index];
            y += flow::top_margin(row, y - page.margin_top);
            let top = y;
            if index == range.start {
                y += header.map_or(0, |header| rows[header].height);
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
        if let Some(header) = header {
            for mut item in rows[header].items.clone() {
                item.shift_down(page.margin_top);
                items.push(item);
            }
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
    margins::paint(
        doc,
        &sheet,
        &fonts,
        &mut shaper,
        page,
        &mut pages,
        &mut warnings,
    )?;
    Ok(Layout {
        page,
        pages,
        warnings,
        images: images.list,
        fonts,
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
                "page {} {} {}",
                number + 1,
                self.page.width,
                self.page.height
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
                }
            }
        }
        out
    }
}
