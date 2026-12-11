//! Writes a layout as a PDF file, for readers who have no PMD viewer. The
//! PDF is a copy of the pages, not part of the format.
//!
//! The file is PDF 1.7. Text is set in the document's own fonts, which are
//! embedded whole, glyph by glyph as layout placed them. Each font carries
//! the text its glyphs stand for, so the PDF can be searched and copied from.

use std::collections::BTreeMap;
use std::fmt::Write;

use pmd_parser::{Document, Error};
use pmd_style::{Rgb, Units, div_round};

use crate::{Item, Layout, TextRun};

fn not_implemented(what: String) -> Error {
    Error::new(0, "not-implemented", format!("PDF export: {what}"))
}

/// Formats units as points, with as many decimals as are needed.
fn pt(units: Units) -> String {
    thousandths(units)
}

/// Writes a number of thousandths as a decimal number.
fn thousandths(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let (whole, part) = (value.abs() / 1000, value.abs() % 1000);
    let text = format!("{sign}{whole}.{part:03}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text.to_string()
}

/// A text string of a PDF dictionary: plain if it is printable ASCII, and
/// UTF-16 otherwise.
fn text_string(text: &str) -> String {
    if text.bytes().all(|byte| (0x20..0x7f).contains(&byte)) {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('(');
        for ch in text.chars() {
            if matches!(ch, '(' | ')' | '\\') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push(')');
        return out;
    }
    format!("<FEFF{}>", utf16_hex(text))
}

fn utf16_hex(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 4);
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out
}

/// The objects of a PDF file. An object's number is its place here, from one.
#[derive(Default)]
struct Objects {
    bodies: Vec<Vec<u8>>,
}

impl Objects {
    /// Takes a number for an object that is written later.
    fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.bodies.len()
    }

    fn set(&mut self, id: usize, body: impl Into<Vec<u8>>) {
        self.bodies[id - 1] = body.into();
    }

    fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    /// Adds a stream. `dict` holds the entries of its dictionary but the length.
    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.add(body)
    }

    fn finish(self, root: usize, info: usize) -> Vec<u8> {
        // The second line marks the file as binary for programs that guess.
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.bodies.len());
        for (index, body) in self.bodies.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let start = out.len();
        let count = offsets.len() + 1;
        let mut tail = format!("xref\n0 {count}\n0000000000 65535 f \n");
        for offset in offsets {
            let _ = writeln!(tail, "{offset:010} 00000 n ");
        }
        let _ = write!(
            tail,
            "trailer\n<< /Size {count} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{start}\n%%EOF\n"
        );
        out.extend_from_slice(tail.as_bytes());
        out
    }
}

/// The tables of a font file that the PDF's font dictionaries are read from.
struct Sfnt<'a> {
    data: &'a [u8],
}

impl<'a> Sfnt<'a> {
    fn table(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        let count = usize::from(u16_at(self.data, 4)?);
        (0..count).find_map(|index| {
            let record = self.data.get(12 + 16 * index..28 + 16 * index)?;
            let (offset, length) = (u32_at(record, 8)? as usize, u32_at(record, 12)? as usize);
            (&record[..4] == tag).then(|| self.data.get(offset..offset.checked_add(length)?))?
        })
    }

    /// Whether the outlines are in a `CFF` table, not a `glyf` table.
    fn cff(&self) -> bool {
        self.data.starts_with(b"OTTO")
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|value| value as i16)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// What the PDF says about one face, and the glyphs the pages use of it.
struct FontUse {
    bytes: Vec<u8>,
    units_per_em: i64,
    /// Glyph advances in font units, as `hmtx` gives them.
    advances: Vec<u16>,
    /// The text each used glyph stands for.
    text: BTreeMap<u16, String>,
    /// Every glyph the pages use.
    used: BTreeMap<u16, ()>,
}

impl FontUse {
    fn read(bytes: Vec<u8>, id: &str) -> Result<Self, Error> {
        let bad = || {
            let message = format!("asset `{id}` lacks a table that a PDF needs");
            Error::new(0, "bad-font", message)
        };
        let sfnt = Sfnt { data: &bytes };
        let head = sfnt.table(b"head").ok_or_else(bad)?;
        let hhea = sfnt.table(b"hhea").ok_or_else(bad)?;
        let hmtx = sfnt.table(b"hmtx").ok_or_else(bad)?;
        let maxp = sfnt.table(b"maxp").ok_or_else(bad)?;
        let units_per_em = i64::from(u16_at(head, 18).filter(|&em| em > 0).ok_or_else(bad)?);
        let long = usize::from(u16_at(hhea, 34).filter(|&long| long > 0).ok_or_else(bad)?);
        let glyphs = usize::from(u16_at(maxp, 4).ok_or_else(bad)?);
        // The glyphs after the last long record have its advance.
        let advance = |glyph: usize| u16_at(hmtx, 4 * glyph.min(long - 1));
        let advances: Option<Vec<u16>> = (0..glyphs).map(advance).collect();
        Ok(FontUse {
            advances: advances.ok_or_else(bad)?,
            units_per_em,
            bytes,
            text: BTreeMap::new(),
            used: BTreeMap::new(),
        })
    }

    /// A glyph's advance in thousandths of the unit that PDF measures glyphs
    /// in, which is a thousandth of the font size.
    fn width(&self, glyph: u16) -> i64 {
        let advance = self.advances.get(usize::from(glyph)).copied().unwrap_or(0);
        div_round(
            i128::from(advance) * 1_000_000,
            i128::from(self.units_per_em),
        )
    }

    /// Notes the glyphs of a run and the text they stand for. Gives `false`
    /// if the glyphs cannot say what the text is by themselves: where one
    /// character has several glyphs, or a glyph already stands for other text.
    fn note(&mut self, run: &TextRun) -> bool {
        let mut plain = true;
        for (index, glyph) in run.glyphs.iter().enumerate() {
            let id = glyph.id as u16;
            self.used.insert(id, ());
            let from = glyph.cluster as usize;
            let to = match run.glyphs.get(index + 1) {
                Some(next) => next.cluster as usize,
                None => run.text.len(),
            };
            let Some(text) = run.text.get(from..to).filter(|text| !text.is_empty()) else {
                plain = false;
                continue;
            };
            match self.text.get(&id) {
                Some(known) => plain &= known == text,
                None => {
                    self.text.insert(id, text.to_string());
                }
            }
        }
        plain
    }
}

/// The content stream of one page.
struct Content {
    out: String,
    height: Units,
    in_text: bool,
    fill: Option<Rgb>,
    font: Option<(usize, Units)>,
}

impl Content {
    fn text(&mut self, on: bool) {
        if on != self.in_text {
            self.out.push_str(if on { "BT\n" } else { "ET\n" });
            self.in_text = on;
        }
    }

    fn fill(&mut self, color: Rgb) {
        if self.fill != Some(color) {
            let part = |value: u8| thousandths(div_round(i128::from(value) * 1000, 255));
            let (r, g, b) = (part(color[0]), part(color[1]), part(color[2]));
            let _ = writeln!(self.out, "{r} {g} {b} rg");
            self.fill = Some(color);
        }
    }

    fn rect(&mut self, x: Units, y: Units, width: Units, height: Units, color: Rgb) {
        self.text(false);
        self.fill(color);
        let bottom = self.height - y - height;
        let _ = writeln!(
            self.out,
            "{} {} {} {} re f",
            pt(x),
            pt(bottom),
            pt(width),
            pt(height)
        );
    }

    fn image(&mut self, x: Units, y: Units, width: Units, height: Units, image: usize) {
        self.text(false);
        let bottom = self.height - y - height;
        let _ = writeln!(
            self.out,
            "q {} 0 0 {} {} {} cm /Im{image} Do Q",
            pt(width),
            pt(height),
            pt(x),
            pt(bottom)
        );
    }

    /// Shows a run. Each glyph goes where layout put it: the numbers between
    /// the glyphs make up for what the glyphs' own advances do not give.
    fn run(&mut self, run: &TextRun, font: &FontUse, plain: bool) {
        self.text(true);
        self.fill(run.color);
        if self.font != Some((run.face, run.size)) {
            let _ = writeln!(self.out, "/F{} {} Tf", run.face, pt(run.size));
            self.font = Some((run.face, run.size));
        }
        let baseline = self.height - run.baseline;
        let _ = writeln!(self.out, "1 0 0 1 {} {} Tm", pt(run.x), pt(baseline));
        if !plain {
            let text = utf16_hex(&run.text);
            let _ = writeln!(self.out, "/Span << /ActualText <FEFF{text}> >> BDC");
        }
        // Where the pen is, in millionths of a unit.
        let size = i128::from(run.size);
        let mut pen = i128::from(run.x) * 1_000_000;
        // Whether a string of glyphs is open in the array.
        let mut open = false;
        self.out.push('[');
        for glyph in &run.glyphs {
            let wanted = i128::from(run.x + glyph.x) * 1_000_000;
            // A number in the array moves the pen back by that many
            // thousandths of the font size. Tenths of them are fine enough.
            let tenths = div_round(pen - wanted, size * 100);
            if tenths != 0 || glyph.y != 0 {
                if open {
                    self.out.push('>');
                    open = false;
                }
                if tenths != 0 {
                    let sign = if tenths < 0 { "-" } else { "" };
                    let (whole, part) = (tenths.abs() / 10, tenths.abs() % 10);
                    let _ = write!(self.out, "{sign}{whole}");
                    if part != 0 {
                        let _ = write!(self.out, ".{part}");
                    }
                    pen -= i128::from(tenths) * size * 100;
                }
            }
            let id = glyph.id as u16;
            if glyph.y != 0 {
                // A glyph off the baseline is shown by itself, raised.
                let _ = write!(self.out, "] TJ {} Ts [<{id:04X}>] TJ 0 Ts [", pt(glyph.y));
            } else {
                if !open {
                    self.out.push('<');
                    open = true;
                }
                let _ = write!(self.out, "{id:04X}");
            }
            pen += i128::from(font.width(id)) * size;
        }
        if open {
            self.out.push('>');
        }
        self.out.push_str("] TJ\n");
        if !plain {
            self.out.push_str("EMC\n");
        }
    }
}

/// The name of a font in the PDF: the id of its asset, with only the
/// characters a PDF name takes as they are.
fn font_name(asset: &str) -> String {
    let keep = |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.');
    asset
        .chars()
        .map(|ch| if keep(ch) { ch } else { '_' })
        .collect()
}

/// Writes the five objects of a font and gives the number of the first,
/// which the pages name.
fn write_font(objects: &mut Objects, font: &FontUse, asset: &str) -> usize {
    let sfnt = Sfnt { data: &font.bytes };
    let per_em = |value: i64| div_round(i128::from(value) * 1000, i128::from(font.units_per_em));
    let read = |table: &[u8; 4], at: usize| {
        let value = sfnt.table(table).and_then(|table| i16_at(table, at));
        per_em(i64::from(value.unwrap_or(0)))
    };
    let bbox = [36, 38, 40, 42].map(|at| read(b"head", at));
    let (ascent, descent) = (read(b"hhea", 4), read(b"hhea", 6));
    let os2 = sfnt.table(b"OS/2");
    let cap_height = os2
        .filter(|table| u16_at(table, 0).is_some_and(|version| version >= 2))
        .and_then(|table| i16_at(table, 88))
        .map_or(ascent, |height| per_em(i64::from(height)));
    let post = sfnt.table(b"post");
    let angle = post.and_then(|table| i16_at(table, 4)).unwrap_or(0);
    // Every font here is used by glyph number, which PDF calls symbolic.
    let flags = 4 + if angle != 0 { 64 } else { 0 };
    let name = font_name(asset);

    let (file_key, file_dict, kind, map) = if sfnt.cff() {
        (
            "FontFile3",
            "/Subtype /OpenType".to_string(),
            "CIDFontType0",
            "",
        )
    } else {
        let length = format!("/Length1 {}", font.bytes.len());
        (
            "FontFile2",
            length,
            "CIDFontType2",
            " /CIDToGIDMap /Identity",
        )
    };
    let file = objects.stream(&file_dict, &font.bytes);
    let descriptor = objects.add(format!(
        "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} \
         /FontBBox [{} {} {} {}] /ItalicAngle {angle} /Ascent {ascent} /Descent {descent} \
         /CapHeight {cap_height} /StemV 80 /{file_key} {file} 0 R >>",
        bbox[0], bbox[1], bbox[2], bbox[3]
    ));

    // The widths of the glyphs in use, with neighbours in one list.
    let mut widths = String::new();
    let mut last: Option<u16> = None;
    for &glyph in font.used.keys() {
        if last.is_none_or(|last| last + 1 != glyph) {
            if last.is_some() {
                widths.push_str("] ");
            }
            let _ = write!(widths, "{glyph} [");
        } else {
            widths.push(' ');
        }
        widths.push_str(&thousandths(font.width(glyph)));
        last = Some(glyph);
    }
    if last.is_some() {
        widths.push(']');
    }
    let descendant = objects.add(format!(
        "<< /Type /Font /Subtype /{kind} /BaseFont /{name} \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
         /FontDescriptor {descriptor} 0 R /DW 0 /W [{widths}]{map} >>"
    ));

    // The text of each glyph, for searching and copying.
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &String)> = font.text.iter().collect();
    for chunk in entries.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
        for (glyph, text) in chunk {
            let _ = writeln!(cmap, "<{glyph:04X}> <{}>", utf16_hex(text));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend");
    let to_unicode = objects.stream("", cmap.as_bytes());

    objects.add(format!(
        "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
         /DescendantFonts [{descendant} 0 R] /ToUnicode {to_unicode} 0 R >>"
    ))
}

/// The size of a PNG image and what its pixels are made of.
struct Png<'a> {
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    interlaced: bool,
    palette: &'a [u8],
    transparency: bool,
    /// The compressed rows, from every `IDAT` chunk.
    data: Vec<u8>,
}

fn read_png(bytes: &[u8]) -> Option<Png<'_>> {
    let header = bytes.get(8..33)?;
    let mut png = Png {
        width: u32_at(header, 8)?,
        height: u32_at(header, 12)?,
        depth: header[16],
        color_type: header[17],
        interlaced: header[20] != 0,
        palette: &[],
        transparency: false,
        data: Vec::new(),
    };
    let mut at = 8;
    while let Some(length) = u32_at(bytes, at) {
        let content = bytes.get(at + 8..at + 8 + length as usize)?;
        match bytes.get(at + 4..at + 8)? {
            b"PLTE" => png.palette = content,
            b"tRNS" => png.transparency = true,
            b"IDAT" => png.data.extend_from_slice(content),
            _ => {}
        }
        at += 12 + length as usize;
    }
    Some(png)
}

/// How many colour components a JPEG image has: from its frame header.
fn jpeg_components(bytes: &[u8]) -> Option<u8> {
    let mut at = 2;
    loop {
        let (marker, length) = (bytes.get(at + 1)?, usize::from(u16_at(bytes, at + 2)?));
        if *bytes.get(at)? != 0xff {
            return None;
        }
        // A start of frame, but not the tables that share its range of markers.
        if (0xc0..=0xcf).contains(marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return bytes.get(at + 9).copied();
        }
        at += 2 + length;
    }
}

/// Writes an image as an object the pages can paint.
fn write_image(objects: &mut Objects, image: &crate::Image) -> Result<usize, Error> {
    let id = &image.id;
    let bad = || Error::new(0, "bad-image", format!("asset `{id}` cannot be read"));
    match image.media_type.as_str() {
        "image/jpeg" => {
            let (width, height) = (image.width / 750, image.height / 750);
            let space = match jpeg_components(&image.bytes).ok_or_else(bad)? {
                1 => "/DeviceGray",
                3 => "/DeviceRGB",
                // Four-colour JPEG files store their colours inverted.
                4 => "/DeviceCMYK /Decode [1 0 1 0 1 0 1 0]",
                _ => return Err(bad()),
            };
            let dict = format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} \
                 /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode"
            );
            Ok(objects.stream(&dict, &image.bytes))
        }
        "image/png" => {
            let png = read_png(&image.bytes).ok_or_else(bad)?;
            let (space, colors) = match png.color_type {
                0 => ("/DeviceGray".to_string(), 1),
                2 => ("/DeviceRGB".to_string(), 3),
                3 => {
                    let mut palette = String::with_capacity(png.palette.len() * 2);
                    for byte in png.palette {
                        let _ = write!(palette, "{byte:02X}");
                    }
                    let last = (png.palette.len() / 3).saturating_sub(1);
                    (format!("[/Indexed /DeviceRGB {last} <{palette}>]"), 1)
                }
                _ => (String::new(), 0),
            };
            if colors == 0 || png.interlaced || png.transparency {
                return Err(not_implemented(format!(
                    "asset `{id}` is a PNG image with transparency or interlacing"
                )));
            }
            // The rows are stored in the PDF as the PNG file compressed them.
            let dict = format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace {space} \
                 /BitsPerComponent {} /Filter /FlateDecode /DecodeParms << /Predictor 15 \
                 /Colors {colors} /BitsPerComponent {} /Columns {} >>",
                png.width, png.height, png.depth, png.depth, png.width
            );
            Ok(objects.stream(&dict, &png.data))
        }
        other => Err(not_implemented(format!(
            "asset `{id}` is `{other}`, and only JPEG and PNG images are written"
        ))),
    }
}

/// A date of the meta section as PDF writes dates.
fn pdf_date(date: &str) -> String {
    let digits = |text: &str| -> String { text.chars().filter(char::is_ascii_digit).collect() };
    let (day, time) = date.split_once('T').unwrap_or((date, ""));
    let zone_at = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = time.split_at(zone_at);
    let mut out = format!("D:{}{}", digits(day), digits(clock));
    match zone.split_once(':') {
        Some((hours, minutes)) => {
            let _ = write!(out, "{hours}'{minutes}'");
        }
        None => out.push_str(zone),
    }
    out
}

impl Layout {
    /// Writes the pages as a PDF file. `doc` is the document that was laid
    /// out: its meta section gives the PDF its title, authors and language,
    /// and its assets give the fonts.
    pub fn pdf(&self, doc: &Document<'_>) -> Result<Vec<u8>, Error> {
        let mut fonts = Vec::with_capacity(self.fonts.faces.len());
        for face in &self.fonts.faces {
            let missing = || {
                let message = format!("no asset has the id `{}`", face.asset);
                Error::new(0, "unknown-asset", message)
            };
            let asset = doc.asset(&face.asset).ok_or_else(missing)?;
            fonts.push(FontUse::read(asset.bytes()?, &face.asset)?);
        }

        let mut objects = Objects::default();
        let (catalog, pages, info, resources) = (
            objects.reserve(),
            objects.reserve(),
            objects.reserve(),
            objects.reserve(),
        );

        // The pages come first, since they say which glyphs are in use.
        let mut kids = Vec::with_capacity(self.pages.len());
        let mut places: BTreeMap<&str, String> = BTreeMap::new();
        for items in &self.pages {
            let page = objects.reserve();
            let mut content = Content {
                out: String::new(),
                height: self.page.height,
                in_text: false,
                fill: None,
                font: None,
            };
            for item in items {
                match item {
                    Item::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    } => content.rect(*x, *y, *width, *height, *color),
                    Item::Text(run) => {
                        let font = &mut fonts[run.face];
                        let plain = font.note(run);
                        content.run(run, font, plain);
                    }
                    Item::Image {
                        x,
                        y,
                        width,
                        height,
                        image,
                    } => content.image(*x, *y, *width, *height, *image),
                    Item::Anchor { x, y, id } => {
                        let top = pt(self.page.height - *y);
                        let place = format!("[{page} 0 R /XYZ {} {top} null]", pt(*x));
                        places.entry(id).or_insert(place);
                    }
                    Item::Comment { .. } | Item::Field { .. } => {}
                }
            }
            content.text(false);
            let stream = objects.stream("", content.out.trim_end().as_bytes());
            objects.set(
                page,
                format!(
                    "<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {} {}] \
                     /Resources {resources} 0 R /Contents {stream} 0 R >>",
                    pt(self.page.width),
                    pt(self.page.height)
                ),
            );
            kids.push(page);
        }

        let mut font_list = String::new();
        for (index, (font, face)) in fonts.iter().zip(&self.fonts.faces).enumerate() {
            // A face that no page uses is left out of the file.
            if !font.used.is_empty() {
                let id = write_font(&mut objects, font, &face.asset);
                let _ = write!(font_list, "/F{index} {id} 0 R ");
            }
        }
        let mut image_list = String::new();
        for (index, image) in self.images.iter().enumerate() {
            let id = write_image(&mut objects, image)?;
            let _ = write!(image_list, "/Im{index} {id} 0 R ");
        }
        objects.set(
            resources,
            format!("<< /Font << {font_list}>> /XObject << {image_list}>> >>"),
        );

        let kid_list: Vec<String> = kids.iter().map(|kid| format!("{kid} 0 R")).collect();
        objects.set(
            pages,
            format!(
                "<< /Type /Pages /Count {} /Kids [{}] >>",
                kids.len(),
                kid_list.join(" ")
            ),
        );

        // Each page has its label as the document writes it.
        let mut labels = String::new();
        for (index, label) in self.labels.iter().enumerate() {
            let _ = write!(labels, "{index} << /P {} >> ", text_string(label));
        }
        // An id of the document is a named destination of the PDF. The
        // names are in the order of their bytes, as a name tree must be.
        let mut names = String::new();
        for (id, place) in &places {
            let _ = write!(names, "{} {place} ", text_string(id));
        }
        let lang = doc.meta_value("lang").map_or(String::new(), |lang| {
            format!(" /Lang {}", text_string(lang))
        });
        objects.set(
            catalog,
            format!(
                "<< /Type /Catalog /Pages {pages} 0 R /PageLabels << /Nums [{labels}] >> \
                 /Names << /Dests << /Names [{names}] >> >>{lang} >>"
            ),
        );

        let all = |key: &str| -> Option<String> {
            let values = doc.meta.iter().filter(|(k, _)| *k == key);
            let values: Vec<&str> = values.map(|(_, value)| *value).collect();
            (!values.is_empty()).then(|| values.join(", "))
        };
        let mut entries = String::new();
        for (key, name) in [
            ("title", "Title"),
            ("author", "Author"),
            ("subject", "Subject"),
            ("keyword", "Keywords"),
        ] {
            if let Some(value) = all(key) {
                let _ = write!(entries, "/{name} {} ", text_string(&value));
            }
        }
        if let Some(date) = doc.meta_value("date") {
            let _ = write!(entries, "/CreationDate ({}) ", pdf_date(date));
        }
        objects.set(info, format!("<< {entries}/Producer (pmd) >>"));

        Ok(objects.finish(catalog, info))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Glyph;

    #[test]
    fn numbers_strings_and_dates_are_written_as_pdf_writes_them() {
        assert_eq!(thousandths(70866), "70.866");
        assert_eq!(thousandths(11000), "11");
        assert_eq!(thousandths(-500), "-0.5");
        assert_eq!(thousandths(0), "0");
        assert_eq!(thousandths(1050), "1.05");
        assert_eq!(text_string("Q3 (draft) \\ 1"), "(Q3 \\(draft\\) \\\\ 1)");
        assert_eq!(text_string("Año"), "<FEFF004100F1006F>");
        assert_eq!(text_string("😀"), "<FEFFD83DDE00>");
        assert_eq!(pdf_date("2026-10-05"), "D:20261005");
        assert_eq!(pdf_date("2026-10-05T14:30:00Z"), "D:20261005143000Z");
        assert_eq!(
            pdf_date("2026-10-05T14:30:00+02:00"),
            "D:20261005143000+02'00'"
        );
        assert_eq!(
            pdf_date("2026-10-05T14:30:00-05:30"),
            "D:20261005143000-05'30'"
        );
        assert_eq!(font_name("serif bold/1"), "serif_bold_1");
    }

    #[test]
    fn every_object_is_where_the_table_at_the_end_says() {
        let mut objects = Objects::default();
        let first = objects.reserve();
        let second = objects.stream("/Kind /Test", b"data");
        objects.set(first, "<< /Next 2 0 R >>");
        let pdf = objects.finish(first, second);
        let find = |needle: &str| {
            let found = pdf
                .windows(needle.len())
                .position(|part| part == needle.as_bytes());
            found.unwrap_or_else(|| panic!("no `{needle}`"))
        };
        assert_eq!(find("%PDF-1.7\n"), 0);
        find("2 0 obj\n<< /Kind /Test /Length 4 >>\nstream\ndata\nendstream\nendobj\n");
        let table = find("xref\n0 3\n");
        let tail = String::from_utf8(pdf[table..].to_vec()).unwrap();
        assert!(tail.ends_with(&format!("startxref\n{table}\n%%EOF\n")));
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines[2], "0000000000 65535 f ");
        for (number, line) in lines[3..5].iter().enumerate() {
            let offset: usize = line[..10].parse().unwrap();
            assert_eq!(offset, find(&format!("{} 0 obj\n", number + 1)));
            assert_eq!(
                line.len(),
                19,
                "each entry is twenty bytes with its line break"
            );
        }
    }

    fn run(text: &str, glyphs: &[(u32, u32)]) -> TextRun {
        let glyph = |&(id, cluster): &(u32, u32)| Glyph {
            id,
            x: 0,
            y: 0,
            cluster,
        };
        TextRun {
            x: 0,
            baseline: 0,
            face: 0,
            size: 10_000,
            color: [0; 3],
            features: [].into(),
            text: text.to_string(),
            glyphs: glyphs.iter().map(glyph).collect(),
        }
    }

    fn font() -> FontUse {
        FontUse {
            bytes: Vec::new(),
            units_per_em: 1000,
            advances: vec![500; 10],
            text: BTreeMap::new(),
            used: BTreeMap::new(),
        }
    }

    #[test]
    fn a_glyph_stands_for_the_text_it_was_shaped_from() {
        let mut font = font();
        // One glyph a letter, then a ligature of three letters.
        assert!(font.note(&run("office", &[(1, 0), (2, 1), (3, 4), (4, 5)])));
        assert_eq!(font.text[&2], "ffi");
        assert_eq!(font.text[&4], "e");
        // A letter and its accent share a place in the text, so the glyphs
        // alone do not say what the text is.
        assert!(!font.note(&run("é", &[(4, 0), (5, 0)])));
        // Neither do they where a glyph stood for other text before.
        assert!(font.note(&run(" ", &[(6, 0)])));
        assert!(!font.note(&run("\u{a0}", &[(6, 0)])));
        assert_eq!(font.used.len(), 6);
    }

    #[test]
    fn glyphs_go_where_layout_put_them() {
        let font = font();
        let mut content = Content {
            out: String::new(),
            height: 100_000,
            in_text: false,
            fill: None,
            font: None,
        };
        let mut word = run("abc", &[(1, 0), (2, 1), (3, 2)]);
        // Each glyph is five units wide at this size. The second is where
        // its advance puts it, and the third is kerned back by one unit.
        (word.x, word.baseline) = (20_000, 30_000);
        (word.glyphs[1].x, word.glyphs[2].x) = (5_000, 9_000);
        content.run(&word, &font, true);
        content.text(false);
        assert_eq!(
            content.out,
            "BT\n0 0 0 rg\n/F0 10 Tf\n1 0 0 1 20 70 Tm\n[<00010002>100<0003>] TJ\nET\n"
        );
        // A raised glyph is shown by itself, and text that the glyphs do not
        // spell is given beside them.
        content.out.clear();
        word.glyphs[1].y = 2_000;
        content.run(&word, &font, false);
        assert_eq!(
            content.out,
            "BT\n1 0 0 1 20 70 Tm\n/Span << /ActualText <FEFF006100620063> >> BDC\n\
             [<0001>] TJ 2 Ts [<0002>] TJ 0 Ts [100<0003>] TJ\nEMC\n"
        );
    }

    #[test]
    fn a_jpeg_says_how_many_colours_it_has() {
        // Start of image, an application segment, then a frame of three components.
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2];
        jpeg.extend([0xff, 0xc0, 0, 17, 8, 0, 16, 0, 32, 3]);
        assert_eq!(jpeg_components(&jpeg), Some(3));
        assert_eq!(jpeg_components(&jpeg[..12]), None);
    }
}
