//! Embedded images and their sizes: section 5 of `LAYOUT.md`.

use pmd_parser::{Document, asset_id};
use pmd_style::{Style, Units, div_round};

use crate::text::{Paint, Placed, Problem};

/// Units in one image pixel, which is one CSS `px`.
const PX: i64 = 750;

/// An embedded image that the body uses.
pub struct Image {
    /// The id of its asset.
    pub id: String,
    /// In small letters.
    pub media_type: String,
    pub bytes: Vec<u8>,
    /// Its intrinsic size.
    pub width: Units,
    pub height: Units,
}

/// The images used so far, in order of first use.
#[derive(Default)]
pub(crate) struct Images {
    pub list: Vec<Image>,
}

fn bad(id: &str, why: &str) -> Problem {
    ("bad-image", format!("asset `{id}` {why}"))
}

impl Images {
    /// The place in the list of the image with this asset id, which is read
    /// if it is not there yet.
    pub fn index(&mut self, doc: &Document<'_>, id: &str) -> Result<usize, Problem> {
        if let Some(index) = self.list.iter().position(|image| image.id == id) {
            return Ok(index);
        }
        self.list.push(load(doc, id)?);
        Ok(self.list.len() - 1)
    }

    /// Finds the image a target names and works out the size it takes, given
    /// the `img` element's style and the width available to it.
    pub fn place(
        &mut self,
        doc: &Document<'_>,
        target: &str,
        style: &Style,
        available: Units,
    ) -> Result<Placed, Problem> {
        let Some(id) = asset_id(target) else {
            return Err((
                "external-image",
                format!("image `{target}` is not an embedded asset"),
            ));
        };
        let image = self.index(doc, id)?;
        let (natural_width, natural_height) = (self.list[image].width, self.list[image].height);
        let ratio =
            |a: Units, b: Units, c: Units| div_round(i128::from(a) * i128::from(b), i128::from(c));
        let wanted = (
            style.width.resolve(available),
            style.height.resolve(available),
        );
        let (mut width, mut height) = match wanted {
            (None, None) => (natural_width, natural_height),
            (Some(width), None) => (width, ratio(natural_height, width, natural_width)),
            (None, Some(height)) => (ratio(natural_width, height, natural_height), height),
            (Some(width), Some(height)) => (width, height),
        };
        let available = available.max(0);
        if width > available {
            height = ratio(height, available, width);
            width = available;
        }
        Ok(Placed {
            width,
            above: height,
            below: 0,
            paint: Paint::Image(image),
        })
    }
}

fn load(doc: &Document<'_>, id: &str) -> Result<Image, Problem> {
    let asset = doc
        .asset(id)
        .ok_or_else(|| ("unknown-asset", format!("no asset has the id `{id}`")))?;
    let bytes = asset.bytes().map_err(|e| (e.code, e.message))?;
    let media_type = asset.kind();
    let size = match media_type.as_str() {
        "image/png" => png_size(&bytes).map(|(w, h)| (i64::from(w) * PX, i64::from(h) * PX)),
        "image/jpeg" => jpeg_size(&bytes).map(|(w, h)| (i64::from(w) * PX, i64::from(h) * PX)),
        "image/svg+xml" => std::str::from_utf8(&bytes).ok().and_then(svg_size),
        _ => {
            return Err(bad(
                id,
                &format!("is `{}`, not a PNG, JPEG or SVG image", asset.media_type),
            ));
        }
    };
    let (width, height) = size.ok_or_else(|| bad(id, "does not say how large it is"))?;
    if width <= 0 || height <= 0 {
        return Err(bad(id, "has no width or no height"));
    }
    Ok(Image {
        id: id.to_string(),
        media_type,
        bytes,
        width,
        height,
    })
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

/// The width and height in the `IHDR` chunk, which is always first.
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let signature = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    if !bytes.starts_with(&signature) || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(bytes, 16)?, be32(bytes, 20)?))
}

/// The width and height in the first frame header.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    loop {
        if *bytes.get(at)? != 0xff {
            return None;
        }
        // Any number of fill bytes may come before a marker.
        while *bytes.get(at + 1)? == 0xff {
            at += 1;
        }
        let marker = *bytes.get(at + 1)?;
        at += 2;
        match marker {
            // Markers that stand alone.
            0x01 | 0xd0..=0xd8 => continue,
            // The image data or the end came before any frame header.
            0xd9 | 0xda => return None,
            _ => {}
        }
        let frame = matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc);
        if frame {
            return Some((be16(bytes, at + 5)?, be16(bytes, at + 3)?));
        }
        let length = be16(bytes, at)? as usize;
        if length < 2 {
            return None;
        }
        at += length;
    }
}

/// Reads a decimal number at the start of `s`, to six decimal places, scaled
/// by a million. Returns it with the rest of the string.
fn decimal(s: &str) -> Option<(i128, &str)> {
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let body = s.strip_prefix('+').unwrap_or(s);
    let whole = digits(body);
    let (fraction, rest) = match body[whole..].strip_prefix('.') {
        Some(after) => after.split_at(digits(after)),
        None => ("", &body[whole..]),
    };
    if whole + fraction.len() == 0 || whole > 12 {
        return None;
    }
    let mut value: i128 = body[..whole].parse().unwrap_or(0);
    for place in 0..6 {
        let digit = fraction.as_bytes().get(place).map_or(0, |d| d - b'0');
        value = value * 10 + i128::from(digit);
    }
    Some((value, rest))
}

/// A length as SVG's `width` and `height` write it, in units.
fn svg_length(s: &str) -> Option<Units> {
    let (value, unit) = decimal(s.trim())?;
    let (numerator, denominator): (i128, i128) = match unit {
        "" | "px" => (750, 1),
        "pt" => (1000, 1),
        "in" => (72_000, 1),
        "mm" => (360_000, 127),
        "cm" => (3_600_000, 127),
        _ => return None,
    };
    Some(div_round(value * numerator, 1_000_000 * denominator))
}

/// The size of an SVG image: its `width` and `height` if both are lengths,
/// and otherwise the size of its `viewBox`.
fn svg_size(text: &str) -> Option<(Units, Units)> {
    let mut rest = text.trim_start_matches('\u{feff}');
    // Skip the XML declaration, comments and the document type.
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix("<?") {
            rest = &after[after.find("?>")? + 2..];
        } else if let Some(after) = rest.strip_prefix("<!--") {
            rest = &after[after.find("-->")? + 3..];
        } else if rest.starts_with("<!") {
            let close = rest.find('>')?;
            let end = match rest.find('[') {
                // An internal subset: the declaration ends after its closing bracket.
                Some(open) if open < close => {
                    let bracket = rest.find(']')?;
                    bracket + rest[bracket..].find('>')?
                }
                _ => close,
            };
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    let mut rest = rest.strip_prefix("<svg")?;
    if !rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/') {
        return None;
    }
    let (mut width, mut height, mut view_box) = (None, None, None);
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('>') || rest.starts_with("/>") {
            break;
        }
        let (name, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = after[1..].split_once(quote)?;
        match name.trim_end() {
            "width" => width = svg_length(value),
            "height" => height = svg_length(value),
            "viewBox" => {
                let numbers: Vec<&str> = value
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter(|part| !part.is_empty())
                    .collect();
                if let [_, _, w, h] = numbers.as_slice() {
                    view_box = svg_length(w).zip(svg_length(h)).filter(|_| {
                        !w.ends_with(char::is_alphabetic) && !h.ends_with(char::is_alphabetic)
                    });
                }
            }
            _ => {}
        }
        rest = after;
    }
    width.zip(height).or(view_box)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_and_jpeg_sizes_come_from_their_headers() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13];
        png.extend(b"IHDR");
        png.extend([0, 0, 1, 0, 0, 0, 0, 0x80]);
        assert_eq!(png_size(&png), Some((256, 128)));
        assert_eq!(png_size(&png[..20]), None);
        assert_eq!(png_size(b"GIF89a"), None);

        // Start of image, an application segment, fill bytes, then a frame header.
        let mut jpeg = vec![
            0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xff, 0xc2, 0, 11, 8,
        ];
        jpeg.extend([0, 0x60, 1, 0x40]);
        assert_eq!(jpeg_size(&jpeg), Some((320, 96)));
        assert_eq!(jpeg_size(&jpeg[..12]), None);
        // The image data starts before any frame header.
        assert_eq!(jpeg_size(&[0xff, 0xd8, 0xff, 0xda, 0, 2]), None);
    }

    #[test]
    fn svg_size_comes_from_width_and_height_or_the_view_box() {
        let size = |root: &str| svg_size(&format!("<?xml version=\"1.0\"?>\n<!-- c -->\n{root}"));
        assert_eq!(
            size("<svg width=\"100\" height='50px'>"),
            Some((75_000, 37_500))
        );
        assert_eq!(
            size("<svg width=\"1in\" height=\"25.4mm\"/>"),
            Some((72_000, 72_000))
        );
        assert_eq!(
            size("<svg viewBox=\"0 0 130 60\" role=\"img\">"),
            Some((97_500, 45_000))
        );
        assert_eq!(size("<svg viewBox=\"0,0,10.5,4\">"), Some((7_875, 3_000)));
        // A percentage is not a length, so the view box decides.
        assert_eq!(
            size("<svg width=\"100%\" height=\"50\" viewBox=\"0 0 8 4\">"),
            Some((6_000, 3_000))
        );
        assert_eq!(size("<svg width=\"100%\">"), None);
        assert_eq!(size("<svg>"), None);
        assert_eq!(size("<svgx width=\"1\" height=\"1\">"), None);
        assert_eq!(
            size("<!DOCTYPE svg [ <!ENTITY a \"b>\"> ]>\n<svg width=\"2\" height=\"2\">"),
            Some((1_500, 1_500))
        );
    }
}
