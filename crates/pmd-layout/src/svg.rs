//! Draws a laid-out page as SVG, for looking at. The SVG is a view of the
//! layout, not part of the format.

use std::collections::BTreeMap;
use std::fmt::Write;

use harfrust::GlyphId;
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, SvgSink};
use pmd_style::Units;

use crate::{Item, Layout, hex};

/// Encodes bytes as base64, for a `data:` address.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0u32, |group, (i, &byte)| {
            group | u32::from(byte) << (16 - 8 * i)
        });
        for place in 0..4 {
            if place <= chunk.len() {
                out.push(ALPHABET[(group >> (18 - 6 * place) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Formats units as points with three decimal places.
fn pt(units: Units) -> String {
    let sign = if units < 0 { "-" } else { "" };
    format!("{sign}{}.{:03}", units.abs() / 1000, units.abs() % 1000)
}

/// The `d` attribute of an [`Item::Path`]: its commands, relative to `x`
/// and `y`.
fn path_d(x: Units, y: Units, commands: &[pmd_math::Path]) -> String {
    let mut d = String::new();
    for command in commands {
        let point = |dx: Units, dy: Units| (pt(x + dx), pt(y + dy));
        match command {
            pmd_math::Path::MoveTo { x: dx, y: dy } => {
                let (px, py) = point(*dx, *dy);
                let _ = write!(d, "M{px} {py} ");
            }
            pmd_math::Path::LineTo { x: dx, y: dy } => {
                let (px, py) = point(*dx, *dy);
                let _ = write!(d, "L{px} {py} ");
            }
            pmd_math::Path::QuadTo {
                x1,
                y1,
                x: ex,
                y: ey,
            } => {
                let (c1x, c1y) = point(*x1, *y1);
                let (px, py) = point(*ex, *ey);
                let _ = write!(d, "Q{c1x} {c1y} {px} {py} ");
            }
            pmd_math::Path::CubicTo {
                x1,
                y1,
                x2,
                y2,
                x: ex,
                y: ey,
            } => {
                let (c1x, c1y) = point(*x1, *y1);
                let (c2x, c2y) = point(*x2, *y2);
                let (px, py) = point(*ex, *ey);
                let _ = write!(d, "C{c1x} {c1y} {c2x} {c2y} {px} {py} ");
            }
            pmd_math::Path::Close => d.push_str("Z "),
        }
    }
    d
}

impl Layout {
    /// Draws page `index` (from zero) as a standalone SVG document. Glyphs are
    /// drawn as outlines, so the file needs no fonts.
    pub fn page_svg(&self, index: usize) -> String {
        let items = &self.pages[index];
        let (width, height) = (pt(self.page.width), pt(self.page.height));

        // Each glyph outline is defined once, in font units, and reused.
        let mut outlines: BTreeMap<(usize, u32), String> = BTreeMap::new();
        for item in items {
            let Item::Text(run) = item else { continue };
            let outline_glyphs = self.fonts.faces[run.face].font.outline_glyphs();
            for glyph in &run.glyphs {
                outlines.entry((run.face, glyph.id)).or_insert_with(|| {
                    let mut sink = SvgSink::new();
                    if let Some(outline) = outline_glyphs.get(GlyphId::new(glyph.id)) {
                        let _ = outline.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink);
                    }
                    sink.to_string()
                });
            }
        }

        let mut out = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" width=\"{width}pt\" height=\"{height}pt\">\n\
             <rect width=\"{width}\" height=\"{height}\" fill=\"#fff\"/>\n<defs>\n"
        );
        for ((face, id), path) in &outlines {
            let _ = writeln!(out, "<path id=\"f{face}g{id}\" d=\"{path}\"/>");
        }
        out.push_str("</defs>\n");
        for item in items {
            match item {
                Item::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => {
                    let _ = writeln!(
                        out,
                        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#{}\"/>",
                        pt(*x),
                        pt(*y),
                        pt(*width),
                        pt(*height),
                        hex(*color)
                    );
                }
                Item::Path {
                    x,
                    y,
                    commands,
                    fill,
                    stroke,
                    dashed,
                    color,
                } => {
                    let mut attrs = format!("d=\"{}\"", path_d(*x, *y, commands));
                    if *fill {
                        let _ = write!(attrs, " fill=\"#{}\"", hex(*color));
                    } else {
                        attrs.push_str(" fill=\"none\"");
                    }
                    if *stroke > 0 {
                        let _ = write!(
                            attrs,
                            " stroke=\"#{}\" stroke-width=\"{}\"",
                            hex(*color),
                            pt(*stroke)
                        );
                        if *dashed {
                            let dash = pt(*stroke * 4);
                            let _ = write!(attrs, " stroke-dasharray=\"{dash} {dash}\"");
                        }
                    }
                    let _ = writeln!(out, "<path {attrs}/>");
                }
                Item::Text(run) => {
                    let scale =
                        run.size as f64 / 1000.0 / self.fonts.faces[run.face].units_per_em as f64;
                    let _ = write!(out, "<g fill=\"#{}\">", hex(run.color));
                    for glyph in &run.glyphs {
                        let _ = write!(
                            out,
                            "<use href=\"#f{}g{}\" transform=\"translate({} {}) scale({scale} -{scale})\"/>",
                            run.face,
                            glyph.id,
                            pt(run.x + glyph.x),
                            pt(run.baseline - glyph.y)
                        );
                    }
                    out.push_str("</g>\n");
                }
                Item::Image {
                    x,
                    y,
                    width,
                    height,
                    image,
                } => {
                    let image = &self.images[*image];
                    let _ = writeln!(
                        out,
                        "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" preserveAspectRatio=\"none\" href=\"data:{};base64,{}\"/>",
                        pt(*x),
                        pt(*y),
                        pt(*width),
                        pt(*height),
                        image.media_type,
                        base64(&image.bytes)
                    );
                }
                Item::Anchor { .. }
                | Item::Field { .. }
                | Item::Comment { .. }
                | Item::Heading { .. }
                | Item::Link { .. }
                | Item::Part(_)
                | Item::Lang(_) => {}
            }
        }
        out.push_str("</svg>\n");
        out
    }
}
