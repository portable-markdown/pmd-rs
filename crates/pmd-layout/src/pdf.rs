//! Writes a layout as a PDF file, for readers who have no PMD viewer. The
//! PDF is a copy of the pages, not part of the format.
//!
//! The file is PDF 1.7. Its streams are compressed, and so are its other
//! objects, which are packed into streams of objects: a program reads them
//! through the table at the end of the file, and they are not text to look
//! at.
//! Text is set in the document's own fonts, glyph by glyph as layout placed
//! them. Of each font the PDF holds the outlines of the glyphs in use, and
//! the text those glyphs stand for, so the PDF can be searched and copied
//! from.
//! JPEG and PNG images are written as they are, and the shapes of an SVG
//! image are drawn: see `drawing.rs` for the part of SVG that is read.
//! Links work: one to an id goes to the place of that id, and one to a URL
//! opens it. The headings of the body are the outline of the PDF, and the
//! comments are its notes.
//! The form fields can be filled in: each is a field of the PDF with the
//! value of the form section, and it paints its value as the page would.
//! Text that is typed into a field is in Helvetica, at the size and in the
//! colour of the field.
//! The PDF is tagged: it holds the body as a tree of headings, paragraphs,
//! lists, tables, figures and links, and every piece of a page says which
//! of these it is part of, or that it is decoration. See `tags.rs`.
//! A passage in another language than the text around it says so, and the
//! note of a comment is in the tree where the comment starts.
//! The file holds what the meta section says of the document as XMP as
//! well, which is where a program of today looks for it. There it says
//! that it is PDF/UA-1 (ISO 14289-1), if the document gives what that
//! standard asks of it: see `ua.rs`.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fmt::Write;

use pmd_parser::{Block, BlockKind, Comment, Document, Error, Heading, text_of};
use pmd_style::{Rgb, Units, div_round};

use crate::drawing::{self, Drawing, Refusal, number};
use crate::subset::subset;
use crate::tags::Tree;
use crate::{Item, Layout, Part, TextRun, flate};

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
pub(crate) fn text_string(text: &str) -> String {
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

/// How many objects are packed together at most, so a reader that wants
/// one of them does not unpack them all.
const PACK: usize = 200;

/// The objects of a PDF file. An object's number is its place here, from one.
#[derive(Default)]
pub(crate) struct Objects {
    pub(crate) bodies: Vec<Vec<u8>>,
    /// Whether each object is a stream.
    streams: Vec<bool>,
}

impl Objects {
    /// Takes a number for an object that is written later.
    pub(crate) fn reserve(&mut self) -> usize {
        self.bodies.push(Vec::new());
        self.streams.push(false);
        self.bodies.len()
    }

    pub(crate) fn set(&mut self, id: usize, body: impl Into<Vec<u8>>) {
        self.bodies[id - 1] = body.into();
    }

    pub(crate) fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    /// Adds a stream. `dict` holds the entries of its dictionary but the length.
    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        let id = self.add(body);
        self.streams[id - 1] = true;
        id
    }

    /// Adds a stream of bytes that are worth compressing.
    fn packed(&mut self, dict: &str, data: &[u8]) -> usize {
        let dict = format!("{dict} /Filter /FlateDecode");
        self.stream(dict.trim_start(), &flate::deflate(data))
    }

    /// Writes the file. A stream is an object of the file. The other
    /// objects are packed into streams of objects, which are compressed,
    /// and a last stream says where every object is.
    fn finish(mut self, root: usize, info: usize) -> Vec<u8> {
        // The second line marks the file as binary for programs that guess.
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let count = self.bodies.len();
        // How many objects are still to pack, and how many the stream of
        // objects that is being filled holds.
        let (mut left, mut within) = (self.streams.iter().filter(|stream| !**stream).count(), 0);
        // Where each object is: a kind, then a place in the file and
        // nothing, or the stream of objects it is in and its place there.
        // The first of the table is of no object.
        let mut places: Vec<(u8, usize, usize)> = vec![(0, 0, 0xFFFF)];
        let (mut pack, mut head, mut held) = (count + 1, String::new(), Vec::new());
        let mut packed = Vec::with_capacity(left.div_ceil(PACK));
        for (index, body) in self.bodies.iter().enumerate() {
            if self.streams[index] {
                places.push((1, out.len(), 0));
                out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
                out.extend_from_slice(body);
                out.extend_from_slice(b"\nendobj\n");
                continue;
            }
            places.push((2, pack, within));
            let _ = write!(head, "{} {} ", index + 1, held.len());
            held.extend_from_slice(body);
            held.push(b'\n');
            (left, within) = (left - 1, within + 1);
            if within == PACK || left == 0 {
                let dict = format!("/Type /ObjStm /N {within} /First {}", head.len());
                let mut data = std::mem::take(&mut head).into_bytes();
                data.append(&mut held);
                packed.push((dict, data));
                (pack, within) = (pack + 1, 0);
            }
        }
        for (dict, data) in packed {
            let id = self.packed(&dict, &data);
            places.push((1, out.len(), 0));
            out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            out.extend_from_slice(&self.bodies[id - 1]);
            out.extend_from_slice(b"\nendobj\n");
        }
        // The table is an object too, and says where it is itself.
        let start = out.len();
        places.push((1, start, 0));
        let size = places.len();
        let wide = (1..8).find(|bytes| (start.max(size) as u64) >> (8 * bytes) == 0);
        let wide = wide.unwrap_or(8);
        let mut table = Vec::with_capacity(size * (3 + wide));
        for (kind, place, within) in places {
            table.push(kind);
            table.extend_from_slice(&(place as u64).to_be_bytes()[8 - wide..]);
            table.extend_from_slice(&(within as u16).to_be_bytes());
        }
        let dict =
            format!("/Type /XRef /Size {size} /W [1 {wide} 2] /Root {root} 0 R /Info {info} 0 R");
        let id = self.packed(&dict, &table);
        out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        out.extend_from_slice(&self.bodies[id - 1]);
        out.extend_from_slice(format!("\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
        out
    }
}

/// Reads back the objects of a PDF file that [`Layout::pdf`] wrote, each
/// as it was before it was packed, in the order of their numbers. The
/// objects are found as a reader of PDF finds them, by the table at the end
/// of the file. This is for tests, which look into what the file holds.
#[doc(hidden)]
pub fn unpack(pdf: &[u8]) -> Option<Vec<Vec<u8>>> {
    let find = |from: usize, needle: &[u8]| {
        let found = pdf.get(from..)?.windows(needle.len());
        Some(from + found.into_iter().position(|part| part == needle)?)
    };
    // The object at a place of the file: its number and what it is.
    let object = |at: usize| {
        let head = find(at, b" 0 obj\n")?;
        let number: usize = std::str::from_utf8(&pdf[at..head]).ok()?.parse().ok()?;
        let body = head + 7;
        let end = match pdf[body..].starts_with(b"<< ") {
            true => find(body, b" >>\nstream\n"),
            false => None,
        };
        // A stream ends after as many bytes as it says it has.
        let end =
            match end.filter(|end| find(body, b"\nendobj\n").is_some_and(|other| *end < other)) {
                Some(dict) => {
                    let said = std::str::from_utf8(&pdf[body..dict]).ok()?;
                    let length: usize = said.rsplit_once("/Length ")?.1.parse().ok()?;
                    dict + 11 + length + 10
                }
                None => find(body, b"\nendobj\n")?,
            };
        pdf[end..]
            .starts_with(b"\nendobj\n")
            .then(|| (number, &pdf[body..end]))
    };
    // What a compressed stream holds, and the entries before its filter.
    let held = |body: &[u8]| {
        let dict = body.windows(11).position(|part| part == b" >>\nstream\n")?;
        let said = std::str::from_utf8(&body[3..dict]).ok()?;
        let said = said
            .rsplit_once(" /Filter /FlateDecode /Length ")?
            .0
            .to_string();
        let data = &body[dict + 11..body.len() - 10];
        Some((said, flate::inflate(data)?))
    };
    let number = |text: &str| text.parse::<usize>().ok();

    let tail = pdf.strip_suffix(b"\n%%EOF\n")?;
    let line = tail.iter().rposition(|byte| *byte == b'\n')?;
    let start = number(std::str::from_utf8(&tail[line + 1..]).ok()?)?;
    if !tail[..line].ends_with(b"\nendobj\nstartxref") {
        return None;
    }
    let (last, body) = object(start)?;
    let (said, table) = held(body)?;
    let said = said.strip_prefix("/Type /XRef /Size ")?;
    let (size, said) = said.split_once(" /W [1 ")?;
    let (wide, _) = said.split_once(" 2] /Root ")?;
    let (size, wide) = (number(size)?, number(wide)?);
    if size != last + 1 || table.len() != size * (3 + wide) {
        return None;
    }
    let place = |entry: &[u8]| {
        let place = entry[1..1 + wide].iter();
        let within = usize::from(entry[1 + wide]) << 8 | usize::from(entry[2 + wide]);
        (
            place.fold(0, |all, byte| all << 8 | usize::from(*byte)),
            within,
        )
    };
    let mut entries = table.chunks(3 + wide);
    if entries.next()? != [&[0][..], &vec![0; wide], &[0xFF, 0xFF]].concat() {
        return None;
    }
    // The streams of objects that were read: how many objects each holds,
    // where the first one starts, and all of what the stream holds.
    let mut packs: BTreeMap<usize, (usize, usize, Vec<u8>)> = BTreeMap::new();
    let mut objects = Vec::with_capacity(size - 1);
    for (index, entry) in entries.enumerate() {
        let (at, within) = place(entry);
        let (found, body) = match entry[0] {
            1 => object(at).map(|(found, body)| (found, body.to_vec()))?,
            2 => {
                if let Entry::Vacant(pack_of) = packs.entry(at) {
                    // The stream of objects is an object of the file itself.
                    let pack = table.chunks(3 + wide).nth(at).filter(|pack| pack[0] == 1)?;
                    let (said, data) = held(object(place(pack).0)?.1)?;
                    let said = said.strip_prefix("/Type /ObjStm /N ")?;
                    let (count, first) = said.split_once(" /First ")?;
                    pack_of.insert((number(count)?, number(first)?, data));
                }
                let (count, first, data) = packs.get(&at)?;
                let head = std::str::from_utf8(data.get(..*first)?).ok()?;
                let mut pairs = head.split(' ').skip(2 * within);
                let (found, from) = (number(pairs.next()?)?, number(pairs.next()?)?);
                // An object ends where the next one starts, or the stream.
                let to = match within + 1 < *count {
                    true => number(pairs.nth(1)?)?,
                    false => data.len() - first,
                };
                let body = data.get(first + from..first + to)?;
                (found, body.strip_suffix(b"\n")?.to_vec())
            }
            _ => return None,
        };
        if found != index + 1 {
            return None;
        }
        objects.push(body);
    }
    Some(objects)
}

/// The tables of a font file that the PDF's font dictionaries are read from.
pub(crate) struct Sfnt<'a> {
    pub data: &'a [u8],
}

impl<'a> Sfnt<'a> {
    pub fn table(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        let count = usize::from(u16_at(self.data, 4)?);
        (0..count).find_map(|index| {
            let record = self.data.get(12 + 16 * index..28 + 16 * index)?;
            let (offset, length) = (u32_at(record, 8)? as usize, u32_at(record, 12)? as usize);
            (&record[..4] == tag).then(|| self.data.get(offset..offset.checked_add(length)?))?
        })
    }

    /// Whether the outlines are in a `CFF` table, not a `glyf` table.
    pub fn cff(&self) -> bool {
        self.data.starts_with(b"OTTO")
    }
}

pub(crate) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

pub(crate) fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|value| value as i16)
}

pub(crate) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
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
    /// The glyph of a space, if the font has one.
    space: Option<u16>,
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
            space: None,
        })
    }

    /// The glyph of a space, if a word needs one after it. The pages place
    /// each word and have no spaces, and a program that reads the text of a
    /// part of the body would run its words together. A space comes after a
    /// word if the next word of its part is on another line, or starts
    /// further on than the word ends. `after` holds what the page has after
    /// the word.
    fn space_after(&mut self, run: &TextRun, after: &[Item]) -> Option<u16> {
        let space = self.space?;
        let last = run.glyphs.last()?;
        let advance = i128::from(self.width(last.id as u16)) * i128::from(run.size);
        let end = run.x + last.x + div_round(advance, 1_000_000);
        let apart = after.iter().find_map(|item| match item {
            Item::Text(next) => Some(next.baseline != run.baseline || next.x > end + run.size / 20),
            Item::Part(_) => Some(false),
            _ => None,
        });
        // The glyph may already stand for something that is not a space.
        let known = self.text.get(&space).is_none_or(|text| text == " ");
        if apart != Some(true) || !known {
            return None;
        }
        self.text.insert(space, " ".to_string());
        self.used.insert(space, ());
        Some(space)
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

/// A colour as the three numbers of a PDF operator.
fn rgb(color: Rgb) -> String {
    let part = |value: u8| thousandths(div_round(i128::from(value) * 1000, 255));
    format!("{} {} {}", part(color[0]), part(color[1]), part(color[2]))
}

/// A PDF name for any text. A byte that a name cannot hold as it is, is
/// written as its number.
fn name_of(text: &str) -> String {
    let mut out = String::from("/");
    for byte in text.bytes() {
        if byte.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "#{byte:02X}");
        }
    }
    out
}

/// The content stream of one page, or of what a form field shows.
struct Content {
    out: String,
    height: Units,
    in_text: bool,
    fill: Option<Rgb>,
    font: Option<(usize, Units)>,
}

impl Content {
    /// `height` is the height of the page: places are measured down it.
    fn new(height: Units) -> Self {
        Content {
            out: String::new(),
            height,
            in_text: false,
            fill: None,
            font: None,
        }
    }

    fn text(&mut self, on: bool) {
        if on != self.in_text {
            self.out.push_str(if on { "BT\n" } else { "ET\n" });
            self.in_text = on;
        }
    }

    fn fill(&mut self, color: Rgb) {
        if self.fill != Some(color) {
            let _ = writeln!(self.out, "{} rg", rgb(color));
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

    /// Paints an image in its place. The shapes of a drawing keep their own
    /// units, so the place says how large one of them is.
    fn image(&mut self, place: [Units; 4], image: usize, drawing: Option<&Drawing>) {
        self.text(false);
        let [x, y, width, height] = place;
        let bottom = self.height - y - height;
        let Some(drawing) = drawing else {
            let (width, height) = (pt(width), pt(height));
            let (x, bottom) = (pt(x), pt(bottom));
            let _ = writeln!(
                self.out,
                "q {width} 0 0 {height} {x} {bottom} cm /Im{image} Do Q"
            );
            return;
        };
        let points = |units: Units| units as f64 / 1000.0;
        let (width, height) = (points(width), points(height));
        let (mut across, mut up) = (width / drawing.width, height / drawing.height);
        if !drawing.stretch {
            (across, up) = (across.min(up), across.min(up));
        }
        // What is left of the place is shared between the two sides.
        let x = points(x) + (width - across * drawing.width) / 2.0;
        let bottom = points(bottom) + (height - up * drawing.height) / 2.0;
        let _ = writeln!(
            self.out,
            "q {} 0 0 {} {} {} cm /Im{image} Do Q",
            number(across, 6),
            number(up, 6),
            number(x, 4),
            number(bottom, 4)
        );
    }

    /// Shows a run. Each glyph goes where layout put it: the numbers between
    /// the glyphs make up for what the glyphs' own advances do not give.
    ///
    /// `space` is the glyph of a space to show after the run, where it
    /// paints nothing: [`FontUse::space_after`].
    fn run(&mut self, run: &TextRun, font: &FontUse, plain: bool, space: Option<u16>) {
        self.text(true);
        self.fill(run.color);
        if self.font != Some((run.face, run.size)) {
            let _ = writeln!(self.out, "/F{} {} Tf", run.face, pt(run.size));
            self.font = Some((run.face, run.size));
        }
        let baseline = self.height - run.baseline;
        let _ = writeln!(self.out, "1 0 0 1 {} {} Tm", pt(run.x), pt(baseline));
        if !plain {
            let mut text = utf16_hex(&run.text);
            if space.is_some() {
                text.push_str("0020");
            }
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
        if let Some(space) = space {
            if !open {
                self.out.push('<');
                open = true;
            }
            let _ = write!(self.out, "{space:04X}");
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
    // Only the outlines in use go in the file, where they can be told apart.
    // A name that starts with six letters says so.
    let subset = subset(&font.bytes, font.used.keys().copied());
    let (name, bytes) = match &subset {
        Some(subset) => (
            format!("{}+{}", subset.tag, font_name(asset)),
            &subset.bytes,
        ),
        None => (font_name(asset), &font.bytes),
    };

    let (file_key, file_dict, kind, map) = if sfnt.cff() {
        (
            "FontFile3",
            "/Subtype /OpenType".to_string(),
            "CIDFontType0",
            "",
        )
    } else {
        let length = format!("/Length1 {}", bytes.len());
        (
            "FontFile2",
            length,
            "CIDFontType2",
            " /CIDToGIDMap /Identity",
        )
    };
    let file = objects.packed(&file_dict, bytes);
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
    let to_unicode = objects.packed("", cmap.as_bytes());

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
    /// The `tRNS` chunk: how opaque each colour of the palette is, or the one
    /// colour that is see-through.
    transparency: Option<&'a [u8]>,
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
        transparency: None,
        data: Vec::new(),
    };
    let mut at = 8;
    while let Some(length) = u32_at(bytes, at) {
        let content = bytes.get(at + 8..at + 8 + length as usize)?;
        match bytes.get(at + 4..at + 8)? {
            b"PLTE" => png.palette = content,
            b"tRNS" => png.transparency = Some(content),
            b"IDAT" => png.data.extend_from_slice(content),
            _ => {}
        }
        at += 12 + length as usize;
    }
    Some(png)
}

/// The passes of an interlaced image: where the first pixel of each is, and
/// how far apart its pixels are, across and down.
const PASSES: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

/// Takes the filter off a row of a PNG image. `step` is how many bytes
/// before a byte the same part of the pixel before is.
fn unfilter(filter: u8, row: &mut [u8], above: &[u8], step: usize) -> Option<()> {
    for at in 0..row.len() {
        let (left, corner) = match at.checked_sub(step) {
            Some(before) => (row[before], above[before]),
            None => (0, 0),
        };
        let up = above[at];
        let guess = match filter {
            0 => 0,
            1 => left,
            2 => up,
            3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
            4 => {
                let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
                let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                if pa <= pb && pa <= pc {
                    left
                } else if pb <= pc {
                    up
                } else {
                    corner
                }
            }
            _ => return None,
        };
        row[at] = row[at].wrapping_add(guess);
    }
    Some(())
}

impl Png<'_> {
    /// How many numbers make a pixel. `None` if the image has a kind of
    /// pixel that PNG does not have.
    fn channels(&self) -> Option<usize> {
        let (channels, depths): (usize, &[u8]) = match self.color_type {
            0 => (1, &[1, 2, 4, 8, 16]),
            2 => (3, &[8, 16]),
            3 => (1, &[1, 2, 4, 8]),
            4 => (2, &[8, 16]),
            6 => (4, &[8, 16]),
            _ => return None,
        };
        depths.contains(&self.depth).then_some(channels)
    }

    /// The pixels, row after row from the top: with no filter, with no
    /// interlacing, and each row from a whole byte.
    fn rows(&self) -> Option<Vec<u8>> {
        let bits = self.channels()? * usize::from(self.depth);
        let (width, height) = (self.width as usize, self.height as usize);
        let bytes = |pixels: usize| Some(pixels.checked_mul(bits)?.checked_add(7)? / 8);
        let stride = bytes(width)?;
        let packed = flate::inflate(&self.data)?;
        // An image cannot hold many more pixels than it has bytes for.
        let size = stride.checked_mul(height)?;
        if size / 8 > packed.len() {
            return None;
        }
        let mut out = vec![0u8; size];
        let step = (bits / 8).max(1);
        let passes = if self.interlaced {
            &PASSES[..]
        } else {
            &[(0, 0, 1, 1)]
        };
        let mut at = 0;
        for &(x0, y0, dx, dy) in passes {
            let across = width.saturating_sub(x0).div_ceil(dx);
            let down = height.saturating_sub(y0).div_ceil(dy);
            if across == 0 || down == 0 {
                continue;
            }
            let length = bytes(across)?;
            let mut above = vec![0u8; length];
            for y in (y0..height).step_by(dy) {
                let filter = *packed.get(at)?;
                let mut row = packed.get(at + 1..at + 1 + length)?.to_vec();
                at += 1 + length;
                unfilter(filter, &mut row, &above, step)?;
                let to = &mut out[y * stride..(y + 1) * stride];
                if dx == 1 {
                    to.copy_from_slice(&row);
                } else if bits >= 8 {
                    for (index, pixel) in row.chunks_exact(step).enumerate() {
                        let x = (x0 + index * dx) * step;
                        to[x..x + step].copy_from_slice(pixel);
                    }
                } else {
                    for index in 0..across {
                        let from = index * bits;
                        let pixel = row[from / 8] >> (8 - bits - from % 8) & ((1 << bits) - 1);
                        let x = (x0 + index * dx) * bits;
                        to[x / 8] |= pixel << (8 - bits - x % 8);
                    }
                }
                above = row;
            }
        }
        (at == packed.len()).then_some(out)
    }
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

/// Reads the shapes of an SVG image.
fn read_drawing(image: &crate::Image) -> Result<Drawing, Error> {
    let id = &image.id;
    let bad = |why: String| {
        Error::new(
            0,
            "bad-image",
            format!("asset `{id}` cannot be read: {why}"),
        )
    };
    let text = std::str::from_utf8(&image.bytes).map_err(|_| bad("it is not text".to_string()))?;
    drawing::read(text).map_err(|refusal| match refusal {
        Refusal::Bad(why) => bad(why),
        Refusal::Unsupported(what) => not_implemented(format!(
            "asset `{id}` is an SVG image with {what}, and only shapes with plain colours are drawn"
        )),
    })
}

/// Writes the shapes of an SVG image as an object the pages can paint.
fn write_drawing(objects: &mut Objects, drawing: &Drawing) -> usize {
    let mut states = String::new();
    for (index, (fill, stroke)) in drawing.opacities.iter().enumerate() {
        let _ = write!(states, "/G{index} << /ca {fill} /CA {stroke} >> ");
    }
    let dict = format!(
        "/Type /XObject /Subtype /Form /BBox [0 0 {} {}] /Resources << /ExtGState << {states}>> >>",
        number(drawing.width, 4),
        number(drawing.height, 4)
    );
    objects.packed(&dict, drawing.content.trim_end().as_bytes())
}

/// Writes an image of pixels as an object the pages can paint.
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
            let channels = png.channels().ok_or_else(bad)?;
            let (space, colors) = match png.color_type {
                0 | 4 => ("/DeviceGray".to_string(), 1),
                2 | 6 => ("/DeviceRGB".to_string(), 3),
                _ => {
                    let mut palette = String::with_capacity(png.palette.len() * 2);
                    for byte in png.palette {
                        let _ = write!(palette, "{byte:02X}");
                    }
                    let last = (png.palette.len() / 3).saturating_sub(1);
                    (format!("[/Indexed /DeviceRGB {last} <{palette}>]"), 1)
                }
            };
            let (width, height, depth) = (png.width, png.height, png.depth);
            let size = format!("/Type /XObject /Subtype /Image /Width {width} /Height {height}");
            let mut dict = format!("{size} /ColorSpace {space} /BitsPerComponent {depth}");
            let opacity = match (png.color_type, png.transparency) {
                // One colour is see-through, and the PDF names it.
                (0 | 2, Some(color)) => {
                    dict.push_str(" /Mask [");
                    for &[high, low] in color.as_chunks::<2>().0.iter().take(colors) {
                        let value = u32::from(high) << 8 | u32::from(low);
                        let value = value & ((1 << depth) - 1);
                        let _ = write!(dict, "{value} {value} ");
                    }
                    dict.push(']');
                    None
                }
                (3, Some(opacity)) => Some(opacity),
                _ => None,
            };
            if !png.interlaced && channels == colors && opacity.is_none() {
                // The rows are stored in the PDF as the PNG file compressed them.
                let _ = write!(
                    dict,
                    " /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors {colors} \
                     /BitsPerComponent {depth} /Columns {width} >>"
                );
                return Ok(objects.stream(&dict, &png.data));
            }
            let mut rows = png.rows().ok_or_else(bad)?;
            // How opaque each pixel is goes in an image of its own.
            let mut mask = Vec::new();
            let mut mask_depth = depth;
            if channels > colors {
                let sample = usize::from(depth / 8);
                let mut kept = Vec::with_capacity(rows.len() / channels * colors);
                for pixel in rows.chunks_exact(channels * sample) {
                    let (color, opacity) = pixel.split_at(colors * sample);
                    kept.extend_from_slice(color);
                    mask.extend_from_slice(opacity);
                }
                rows = kept;
            } else if let Some(opacity) = opacity {
                let (bits, stride) = (usize::from(depth), rows.len() / (height as usize).max(1));
                for row in rows.chunks_exact(stride.max(1)) {
                    for x in 0..width as usize {
                        let index = row[x * bits / 8] >> (8 - bits - x * bits % 8);
                        let index = usize::from(index) & ((1 << bits) - 1);
                        mask.push(opacity.get(index).copied().unwrap_or(255));
                    }
                }
                mask_depth = 8;
            }
            if !mask.is_empty() {
                let mask_dict =
                    format!("{size} /ColorSpace /DeviceGray /BitsPerComponent {mask_depth}");
                let mask = objects.packed(&mask_dict, &mask);
                let _ = write!(dict, " /SMask {mask} 0 R");
            }
            Ok(objects.packed(&dict, &rows))
        }
        other => Err(not_implemented(format!(
            "asset `{id}` is `{other}`, and only JPEG, PNG and SVG images are written"
        ))),
    }
}

/// The text of blocks with no markup, one line for each paragraph.
fn block_text(blocks: &[Block], out: &mut String) {
    for block in blocks {
        let mut line = |text: &str| {
            if !out.is_empty() {
                out.push('\n');
            }
            // What stands for an image or a field has no words.
            out.extend(text.chars().filter(|ch| *ch != '\u{fffc}'));
        };
        match &block.kind {
            BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                line(&text_of(content));
            }
            BlockKind::Code { text, .. } => line(text.trim_end()),
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                block_text(children, out);
            }
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| block_text(item, out));
            }
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter().chain(rows) {
                    let cells: Vec<String> = row
                        .cells
                        .iter()
                        .map(|cell| text_of(&cell.content))
                        .collect();
                    line(&cells.join(" | "));
                }
            }
            BlockKind::Rule => {}
        }
    }
}

/// The colour of a note, which is that of the mark the default style paints.
const NOTE_COLOR: &str = "/C [1 0.914 0.541]";

/// What every note of a comment says: its text, who wrote it and when.
/// `number` counts the comments from zero.
fn note_entries(number: usize, comment: &Comment<'_>) -> String {
    let mut text = String::new();
    block_text(comment.content, &mut text);
    // A comment with no text marks its passage and no more. Its note then
    // says the passage, or who marked it, so that it says something to a
    // reader who cannot see the mark.
    if text.trim().is_empty() {
        let marked = [comment.quote, comment.by].into_iter().flatten();
        let said = marked.map(str::trim).find(|said| !said.is_empty());
        text = said.unwrap_or("Comment").to_string();
    }
    let mut entries = format!(" /NM (comment-{number}) /Contents {}", text_string(&text));
    if let Some(by) = comment.by {
        let _ = write!(entries, " /T {}", text_string(by));
    }
    if let Some(date) = comment.date {
        let _ = write!(entries, " /M ({})", pdf_date(date));
    }
    entries
}

/// Writes the note of a comment on a page where the comment has places.
/// A quoted passage is a highlight over its boxes, which paints nothing: the
/// page has the highlight already. It has no opacity as well as nothing to
/// draw, for the programs that draw a highlight of their own. A comment on a block is a note beside the
/// block's corner. Gives the note's number and its rectangle.
fn write_note(
    objects: &mut Objects,
    entries: &str,
    places: &[[Units; 4]],
    page_height: Units,
    blank: usize,
) -> (usize, String) {
    let boxes: Vec<&[Units; 4]> = places.iter().filter(|place| place[2] > 0).collect();
    let Some(first) = boxes.first() else {
        let [x, y, ..] = places.first().copied().unwrap_or([0; 4]);
        let (right, top) = ((x - 2000).max(20_000), page_height - y);
        let rect = format!(
            "[{} {} {} {}]",
            pt(right - 20_000),
            pt(top - 20_000),
            pt(right),
            pt(top)
        );
        let body = format!(
            "<< /Type /Annot /Subtype /Text /Rect {rect} /Name /Comment {NOTE_COLOR}{entries} >>"
        );
        return (objects.add(body), rect);
    };
    // The corners of each box: its top from left to right, then its bottom.
    let mut corners = String::new();
    let mut around = [first[0], first[1], first[0] + first[2], first[1] + first[3]];
    for &&[x, y, width, height] in &boxes {
        let (left, right) = (pt(x), pt(x + width));
        let (top, bottom) = (pt(page_height - y), pt(page_height - y - height));
        let _ = write!(
            corners,
            "{left} {top} {right} {top} {left} {bottom} {right} {bottom} "
        );
        around = [
            around[0].min(x),
            around[1].min(y),
            around[2].max(x + width),
            around[3].max(y + height),
        ];
    }
    let rect = format!(
        "[{} {} {} {}]",
        pt(around[0]),
        pt(page_height - around[3]),
        pt(around[2]),
        pt(page_height - around[1])
    );
    let body = format!(
        "<< /Type /Annot /Subtype /Highlight /Rect {rect} /QuadPoints [{}] {NOTE_COLOR} /CA 0 \
         /AP << /N {blank} 0 R >>{entries} >>",
        corners.trim_end()
    );
    (objects.add(body), rect)
}

/// Writes the outline of the document: its headings, each under the nearest
/// heading before it that has a lower level. `places` gives the place of a
/// heading by its number. Returns the number of the outline's root, or
/// `None` if no heading has both a place and words.
fn write_outline(
    objects: &mut Objects,
    headings: &[Heading<'_>],
    places: &[(usize, String)],
) -> Option<usize> {
    let mut entries = Vec::new();
    for (number, place) in places {
        // What stands for an image or a field has no words.
        let title = headings
            .get(*number)
            .map(|heading| text_of(heading.content));
        let title = title.map(|title| title.replace('\u{fffc}', "").trim().to_string());
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            entries.push((headings[*number].level, title, place));
        }
    }
    if entries.is_empty() {
        return None;
    }
    let root = objects.reserve();
    let ids: Vec<usize> = entries.iter().map(|_| objects.reserve()).collect();
    // The entries under each entry, and under the root, which comes last.
    let mut under: Vec<Vec<usize>> = vec![Vec::new(); entries.len() + 1];
    let mut parents = Vec::with_capacity(entries.len());
    let mut open: Vec<usize> = Vec::new();
    for (index, (level, ..)) in entries.iter().enumerate() {
        while open.last().is_some_and(|&last| entries[last].0 >= *level) {
            open.pop();
        }
        let parent = open.last().copied().unwrap_or(entries.len());
        under[parent].push(index);
        parents.push(parent);
        open.push(index);
    }
    // How many entries are below each one, at any depth.
    let mut below = vec![0usize; entries.len() + 1];
    for index in (0..entries.len()).rev() {
        below[parents[index]] += 1 + below[index];
    }
    let number_of = |index: usize| ids.get(index).copied().unwrap_or(root);
    let ends = |index: usize| match (under[index].first(), under[index].last()) {
        (Some(&first), Some(&last)) => format!(
            " /First {} 0 R /Last {} 0 R /Count {}",
            ids[first], ids[last], below[index]
        ),
        _ => String::new(),
    };
    for (index, (_, title, place)) in entries.iter().enumerate() {
        let beside = &under[parents[index]];
        let at = beside.iter().position(|&other| other == index).unwrap_or(0);
        let mut body = format!(
            "<< /Title {} /Parent {} 0 R /Dest {place}",
            text_string(title),
            number_of(parents[index])
        );
        if let Some(&before) = at.checked_sub(1).and_then(|before| beside.get(before)) {
            let _ = write!(body, " /Prev {} 0 R", ids[before]);
        }
        if let Some(&after) = beside.get(at + 1) {
            let _ = write!(body, " /Next {} 0 R", ids[after]);
        }
        body.push_str(&ends(index));
        body.push_str(" >>");
        objects.set(ids[index], body);
    }
    objects.set(
        root,
        format!("<< /Type /Outlines{} >>", ends(entries.len())),
    );
    Some(root)
}

/// One box of a form field on a page.
struct Widget<'a> {
    object: usize,
    /// What the box says of itself as an annotation of its page.
    entries: String,
    /// What paints a check or a choice when it is filled in, and when it
    /// is not.
    states: Option<(usize, usize)>,
    /// For a choice, the value it stands for.
    option: Option<&'a str>,
}

/// A form field of the PDF, with every box that has its name.
struct FormField<'a> {
    /// `field`, `check` or `choice`.
    kind: &'a str,
    name: &'a str,
    /// How text that is typed into a `field` looks, or the square that a
    /// reader draws in a check or a choice.
    typed: String,
    widgets: Vec<Widget<'a>>,
}

/// The marked content that is open in the content of a page.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Nothing,
    /// What says nothing: backgrounds, borders, and the text of the margins.
    Decoration,
    Elem(usize),
}

/// The part of a link on a page, until the page is written.
struct LinkBox {
    place: [Units; 4],
    target: String,
    /// The element of the part of the body the link is in, and its own.
    leaf: Option<usize>,
    elem: Option<usize>,
    object: usize,
    /// Its object, up to the entries that come from its words.
    body: String,
    /// The words of the link, with a space between them.
    text: String,
}

/// The link that the last part of a link was put under.
struct LastLink {
    leaf: usize,
    elem: usize,
    target: String,
    /// Whether a word was put under it since its last part started, and
    /// whether a word that is not in it came after that.
    words: bool,
    left: bool,
}

/// Puts what the pages paint under the elements of the document's tree.
struct Tagger<'d> {
    tree: Tree<'d>,
    /// Whether the pages say which parts of the body their content is of.
    /// If they do not, nothing is put in the tree and it is not written.
    on: bool,
    /// How many pages there are.
    pages: usize,
    /// The element of the part of the body in force.
    leaf: Option<usize>,
    open: Open,
    /// The element of each piece of marked content, page by page.
    marked: Vec<Vec<usize>>,
    /// The element of each object that the tree holds, in the order of
    /// the numbers they say they have, which come after the pages'.
    held: Vec<usize>,
    links: Vec<LinkBox>,
    last: Option<LastLink>,
    /// The language that an inline element gives the words in force.
    lang: Option<String>,
    /// The element of the last word, if it is one that states the word's
    /// language: what holds it, the language, and the element.
    span: Option<(usize, String, usize)>,
    /// The element of each comment that has its notes in the tree.
    notes: BTreeMap<usize, usize>,
}

impl Tagger<'_> {
    /// The page being written, counted from zero.
    fn page(&self) -> usize {
        self.marked.len() - 1
    }

    /// Opens the marked content that what is painted next belongs to: that
    /// of an element, or with none what says nothing.
    fn enter(&mut self, content: &mut Content, elem: Option<usize>) {
        let wanted = elem.map_or(Open::Decoration, Open::Elem);
        if self.open == wanted || !self.on {
            return;
        }
        self.leave(content);
        match elem {
            None => content.out.push_str("/Artifact BMC\n"),
            Some(elem) => {
                let page = self.page();
                let mark = self.marked[page].len();
                self.marked[page].push(elem);
                self.tree.mark(elem, page, mark);
                let tag = self.tree.tag(elem);
                let _ = writeln!(content.out, "/{tag} << /MCID {mark} >> BDC");
            }
        }
        self.open = wanted;
    }

    fn leave(&mut self, content: &mut Content) {
        if self.open != Open::Nothing {
            content.text(false);
            content.out.push_str("EMC\n");
            self.open = Open::Nothing;
        }
    }

    /// What the next object that the tree holds says of its place there.
    fn next_key(&self) -> String {
        match self.on {
            true => format!(" /StructParent {}", self.pages + self.held.len()),
            false => String::new(),
        }
    }

    /// Gives the comments that start at a word their place in the tree,
    /// before the word. A comment on a passage starts at the first word in
    /// one of its boxes, and a comment on a block at the first word after
    /// its place. `marked` holds the places that the page has shown of each
    /// comment so far.
    fn notes_at(
        &mut self,
        run: &TextRun,
        marked: &BTreeMap<usize, Vec<[Units; 4]>>,
        content: &mut Content,
    ) {
        let Some(leaf) = self.leaf.filter(|_| !marked.is_empty()) else {
            return;
        };
        let reach = run.glyphs.last().map_or(0, |glyph| glyph.x);
        let starts = |&[x, y, width, height]: &[Units; 4]| {
            let over = run.x < x + width && run.x + reach >= x;
            width == 0 || (over && (y..=y + height).contains(&run.baseline))
        };
        for (number, places) in marked {
            if self.notes.contains_key(number) || !places.iter().any(starts) {
                continue;
            }
            // The word starts content of its own, after the comment.
            self.leave(content);
            let elem = self.tree.child(leaf, "Annot", String::new());
            self.tree.hold(elem);
            self.notes.insert(*number, elem);
            self.span = None;
        }
    }

    /// Puts a note of a page in the tree: where its comment starts, or
    /// after everything of the body if the comment starts at no word.
    fn note(&mut self, comment: usize, page: usize, note: usize) {
        if !self.on {
            return;
        }
        let elem = match self.notes.get(&comment) {
            Some(elem) => *elem,
            None => {
                let elem = self.tree.child(self.tree.root(), "Annot", String::new());
                self.tree.hold(elem);
                self.notes.insert(comment, elem);
                elem
            }
        };
        self.tree.object(elem, page, note);
        self.held.push(elem);
    }

    /// A reply is in the tree with the comment it answers.
    fn reply(&mut self, comment: usize, answered: usize) {
        if let Some(elem) = self.notes.get(&answered) {
            self.notes.insert(comment, *elem);
        }
    }

    /// Puts an object of the page being written under an element, and
    /// gives the number by which the object says so.
    fn hold(&mut self, elem: usize, object: usize) -> usize {
        let page = self.page();
        self.tree.hold(elem);
        self.tree.object(elem, page, object);
        self.held.push(elem);
        self.pages + self.held.len() - 1
    }

    /// The element a word goes under: that of the link it is in, or that
    /// of its part of the body. If an inline element states the language of
    /// the word, the word goes under an element there that says so, with
    /// the words before it that are in the same.
    fn word(&mut self, run: &TextRun) -> Option<usize> {
        let owner = self.owner(run);
        let (Some(owner), Some(lang)) = (owner, &self.lang) else {
            self.span = None;
            return owner;
        };
        let same = |(of, tag, _): &&(usize, String, usize)| *of == owner && tag == lang;
        if let Some((.., elem)) = self.span.as_ref().filter(same) {
            return Some(*elem);
        }
        let says = format!(" /Lang {}", text_string(lang));
        let elem = self.tree.child(owner, "Span", says);
        self.tree.hold(elem);
        self.span = Some((owner, lang.clone(), elem));
        Some(elem)
    }

    /// The element of the link a word is in, or of its part of the body.
    fn owner(&mut self, run: &TextRun) -> Option<usize> {
        let leaf = self.leaf;
        let around = |link: &&mut LinkBox| {
            let [x, y, width, height] = link.place;
            let inside =
                (x..x + width).contains(&run.x) && (y..=y + height).contains(&run.baseline);
            link.leaf == leaf && inside
        };
        let Some(link) = self.links.iter_mut().find(around) else {
            if let Some(last) = &mut self.last {
                last.left = true;
            }
            return leaf;
        };
        if !link.text.is_empty() {
            link.text.push(' ');
        }
        link.text.push_str(&run.text);
        let elem = link.elem?;
        // The link comes where its first word does among the words around it.
        self.tree.hold(elem);
        if let Some(last) = &mut self.last {
            match last.elem == elem {
                true => (last.words, last.left) = (true, false),
                false => last.left = true,
            }
        }
        Some(elem)
    }

    /// Takes up the part of a link on one line. A link that goes on from
    /// the line before is one element with both parts.
    fn link(&mut self, place: [Units; 4], target: &str, object: usize, body: String) {
        let elem = self.leaf.map(|leaf| {
            let same = |last: &&LastLink| {
                last.leaf == leaf && last.target == target && last.words && !last.left
            };
            let elem = match self.last.as_ref().filter(same) {
                Some(last) => last.elem,
                None => self.tree.child(leaf, "Link", String::new()),
            };
            self.last = Some(LastLink {
                leaf,
                elem,
                target: target.to_string(),
                words: false,
                left: false,
            });
            elem
        });
        self.links.push(LinkBox {
            place,
            target: target.to_string(),
            leaf: self.leaf,
            elem,
            object,
            body,
            text: String::new(),
        });
    }

    /// Ends the content of a page and writes its links, which say what
    /// their words say.
    fn end_page(&mut self, content: &mut Content, objects: &mut Objects) {
        self.leave(content);
        for link in std::mem::take(&mut self.links) {
            let mut body = link.body;
            let said = match link.text.is_empty() {
                true => link.target.trim_start_matches('#'),
                false => &link.text,
            };
            let _ = write!(body, " /Contents {}", text_string(said));
            if let Some(elem) = link.elem {
                let key = self.hold(elem, link.object);
                let _ = write!(body, " /StructParent {key}");
            }
            body.push_str(" >>");
            objects.set(link.object, body);
        }
    }
}

/// The items after the box of a `field` that are the words of its value,
/// counted from the first item after the box. Section 5.1 of `LAYOUT.md`:
/// the words spell the value without its spaces.
fn value_words(after: &[Item], value: &str) -> Vec<usize> {
    let unspaced =
        |text: &str| -> String { text.chars().filter(|ch| !ch.is_whitespace()).collect() };
    let value = unspaced(value);
    let (mut rest, mut words) = (value.as_str(), Vec::new());
    for (at, item) in after.iter().enumerate() {
        let run = match item {
            Item::Rect { .. } => continue,
            Item::Text(run) => run,
            _ => break,
        };
        let word = unspaced(&run.text);
        match rest.strip_prefix(word.as_str()) {
            Some(left) if !word.is_empty() => rest = left,
            _ => break,
        }
        words.push(at);
    }
    // Words that spell only a part of the value are not the value.
    match rest.is_empty() {
        true => words,
        false => Vec::new(),
    }
}

/// What paints a check or a choice of this size: the square of section 5.1
/// of `LAYOUT.md` in a colour, or nothing.
fn write_mark(objects: &mut Objects, width: Units, height: Units, color: Option<Rgb>) -> usize {
    let mut content = String::new();
    if let Some(color) = color {
        let inset = div_round(i128::from(width), 4);
        let side = width - 2 * inset;
        let _ = write!(
            content,
            "{} rg {} {} {} {} re f",
            rgb(color),
            pt(inset),
            pt(height - inset - side),
            pt(side),
            pt(side)
        );
    }
    let dict = format!(
        "/Type /XObject /Subtype /Form /BBox [0 0 {} {}] /Resources << >>",
        pt(width),
        pt(height)
    );
    objects.stream(&dict, content.as_bytes())
}

/// Writes the fields with the values that the form section gives them. The
/// result lists the fields that the form of the PDF starts from.
///
/// A field with one box is one object with that box. A choice, and a field
/// with more boxes than one, is an object with a child for each box.
fn write_fields(objects: &mut Objects, fields: &[FormField<'_>], doc: &Document<'_>) -> String {
    let mut roots = String::new();
    for field in fields {
        let filled = doc.form_value(field.name);
        let title = text_string(field.name);
        let options: Vec<&str> = field
            .widgets
            .iter()
            .map(|w| w.option.unwrap_or(""))
            .collect();
        // The state of each box in which it is filled in, and whether it is.
        let (on, entries): (Vec<String>, String) = match field.kind {
            "check" => {
                let state = if filled == Some("yes") {
                    "/Yes"
                } else {
                    "/Off"
                };
                let on = vec!["/Yes".to_string(); options.len()];
                (
                    on,
                    format!(
                        "/FT /Btn /T {title} /TU {title} /DA ({}) /V {state}",
                        field.typed
                    ),
                )
            }
            "choice" => {
                // The state of a choice has its value as its name. If a
                // name cannot say a value, the states are numbered, and
                // the field lists the values.
                let named =
                    |option: &&str| !option.is_empty() && *option != "Off" && option.len() <= 127;
                let named = options.iter().all(named);
                let state = |(index, option): (usize, &&str)| match named {
                    true => name_of(option),
                    false => format!("/{index}"),
                };
                let on: Vec<String> = options.iter().enumerate().map(state).collect();
                let chosen = options.iter().position(|option| filled == Some(*option));
                let state = chosen.map_or("/Off", |index| on[index].as_str());
                // The choices of a name are radio buttons.
                let typed = &field.typed;
                let mut entries =
                    format!("/FT /Btn /Ff 32768 /T {title} /TU {title} /DA ({typed}) /V {state}");
                if !named {
                    let values: Vec<String> = options.iter().map(|o| text_string(o)).collect();
                    let _ = write!(entries, " /Opt [{}]", values.join(" "));
                }
                (on, entries)
            }
            _ => {
                let value = filled.map_or(String::new(), |v| format!(" /V {}", text_string(v)));
                let entries = format!(
                    "/FT /Tx /T {title} /TU {title} /DA ({}){value}",
                    field.typed
                );
                (Vec::new(), entries)
            }
        };
        let parent = (field.kind == "choice" || field.widgets.len() > 1).then(|| objects.reserve());
        let mut kids = String::new();
        for (index, widget) in field.widgets.iter().enumerate() {
            let mut body = format!("<< {}", widget.entries);
            if let (Some((marked, empty)), Some(state)) = (widget.states, on.get(index)) {
                let is_on = match field.kind {
                    "check" => filled == Some("yes"),
                    _ => widget.option.is_some() && filled == widget.option,
                };
                let shown = if is_on { state } else { "/Off" };
                let _ = write!(
                    body,
                    " /AP << /N << {state} {marked} 0 R /Off {empty} 0 R >> >> /AS {shown}"
                );
            }
            match parent {
                Some(parent) => {
                    let _ = write!(body, " /Parent {parent} 0 R >>");
                    let _ = write!(kids, "{} 0 R ", widget.object);
                }
                None => {
                    let _ = write!(body, " {entries} >>");
                    let _ = write!(roots, "{} 0 R ", widget.object);
                }
            }
            objects.set(widget.object, body);
        }
        if let Some(parent) = parent {
            let kids = kids.trim_end();
            objects.set(parent, format!("<< {entries} /Kids [{kids}] >>"));
            let _ = write!(roots, "{parent} 0 R ");
        }
    }
    roots
}

/// What a link does in a PDF: it goes to a place of the file that has a
/// name, or it opens a URL. A link to an asset does nothing.
fn link_action(target: &str) -> Option<String> {
    if let Some(id) = target.strip_prefix('#') {
        return Some(format!("/Dest {}", text_string(id)));
    }
    if target.starts_with("asset:") {
        return None;
    }
    // A URL is written in ASCII, with any other byte as its number.
    let mut url = String::with_capacity(target.len());
    for byte in target.bytes() {
        match byte {
            b'(' | b')' | b'\\' => {
                url.push('\\');
                url.push(char::from(byte));
            }
            0x21..=0x7e => url.push(char::from(byte)),
            _ => {
                let _ = write!(url, "%{byte:02X}");
            }
        }
    }
    Some(format!("/A << /S /URI /URI ({url}) >>"))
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

/// Text as the content of an XML element: with the three characters that
/// are markup there written as entities, and without the control
/// characters that XML cannot hold.
fn xml_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(ch),
            ch if ch.is_control() || matches!(ch, '\u{FFFE}' | '\u{FFFF}') => {}
            ch => out.push(ch),
        }
    }
    out
}

/// What the meta section says of the document, as an XMP packet: ISO
/// 16684-1. The keys are those that the information dictionary of the file
/// has too. With `ua`, the packet says that the file is PDF/UA-1.
fn xmp(doc: &Document<'_>, ua: bool) -> String {
    let all = |key: &'static str| doc.meta.iter().filter(move |(k, _)| *k == key);
    let list = |kind: &str, values: Vec<String>| {
        let items: String = values
            .iter()
            .map(|value| format!("<rdf:li>{value}</rdf:li>"))
            .collect();
        format!("<rdf:{kind}>{items}</rdf:{kind}>")
    };
    // A text for people, in the one language that the file gives it in.
    let text = |value: &str| {
        format!(
            "<rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt>",
            xml_text(value)
        )
    };
    let mut says = String::new();
    if let Some(title) = doc.meta_value("title") {
        let _ = writeln!(says, "   <dc:title>{}</dc:title>", text(title));
    }
    let authors: Vec<String> = all("author").map(|(_, value)| xml_text(value)).collect();
    if !authors.is_empty() {
        let _ = writeln!(says, "   <dc:creator>{}</dc:creator>", list("Seq", authors));
    }
    if let Some(subject) = doc.meta_value("subject") {
        let _ = writeln!(
            says,
            "   <dc:description>{}</dc:description>",
            text(subject)
        );
    }
    if let Some(lang) = doc.meta_value("lang") {
        let langs = list("Bag", vec![xml_text(lang)]);
        let _ = writeln!(says, "   <dc:language>{langs}</dc:language>");
    }
    let keywords: Vec<&str> = all("keyword").map(|(_, value)| *value).collect();
    if !keywords.is_empty() {
        let keywords = xml_text(&keywords.join(", "));
        let _ = writeln!(says, "   <pdf:Keywords>{keywords}</pdf:Keywords>");
    }
    says.push_str("   <pdf:Producer>pmd</pdf:Producer>\n");
    // A date of the meta section is a date of XMP as it is written.
    if let Some(date) = doc.meta_value("date") {
        let _ = writeln!(
            says,
            "   <xmp:CreateDate>{}</xmp:CreateDate>",
            xml_text(date)
        );
    }
    if ua {
        says.push_str("   <pdfuaid:part>1</pdfuaid:part>\n");
    }
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
         <rdf:Description rdf:about=\"\"\n    \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"\n    \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    \
         xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n\
         {says}  \
         </rdf:Description>\n \
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"r\"?>"
    )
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
            let mut font = FontUse::read(asset.bytes()?, &face.asset)?;
            let space = face.font.charmap().map_unicode(' ');
            font.space = space.and_then(|glyph| u16::try_from(glyph.to_u32()).ok());
            fonts.push(font);
        }

        // The shapes of the images that are drawings, which say how large
        // their units are on the page.
        let mut drawings = Vec::with_capacity(self.images.len());
        for image in &self.images {
            drawings.push(match image.media_type.as_str() {
                "image/svg+xml" => Some(read_drawing(image)?),
                _ => None,
            });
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
        let mut headings: Vec<(usize, String)> = Vec::new();
        // Each page with its content and its links and notes, to be written
        // when all the notes are known.
        let mut written: Vec<(usize, usize, String)> = Vec::with_capacity(self.pages.len());
        let comments = doc.comment_list();
        // What a note that paints nothing is drawn with.
        let blank = match comments.is_empty() {
            true => 0,
            false => objects.stream("/Type /XObject /Subtype /Form /BBox [0 0 0 0]", b""),
        };
        // The first note of each comment: its page, its number and its rectangle.
        let mut noted: BTreeMap<usize, (usize, usize, String)> = BTreeMap::new();
        // The form fields in the order of their first boxes, and where each
        // name is among them. The body says what kind of field a name is.
        let mut form: Vec<FormField<'_>> = Vec::new();
        let mut named: BTreeMap<&str, usize> = BTreeMap::new();
        let field_list = doc.field_list();
        let kinds: BTreeMap<&str, &str> = field_list
            .iter()
            .map(|field| (field.name, field.kind))
            .collect();
        // What paints the checks and choices of each size and colour.
        let mut marks: BTreeMap<(Units, Units, Option<Rgb>), usize> = BTreeMap::new();
        let of_part = |item: &Item| matches!(item, Item::Part(part) if *part != Part::None);
        let mut tagger = Tagger {
            tree: Tree::new(doc),
            on: self.pages.iter().flatten().any(of_part),
            pages: self.pages.len(),
            leaf: None,
            open: Open::Nothing,
            marked: Vec::with_capacity(self.pages.len()),
            held: Vec::new(),
            links: Vec::new(),
            last: None,
            lang: None,
            span: None,
            notes: BTreeMap::new(),
        };
        for items in &self.pages {
            let page = objects.reserve();
            // A page starts with what is no part of the body.
            tagger.marked.push(Vec::new());
            (tagger.leaf, tagger.lang) = (None, None);
            let mut links = String::new();
            let mut marked: BTreeMap<usize, Vec<[Units; 4]>> = BTreeMap::new();
            let mut content = Content::new(self.page.height);
            // What a form field shows of its value is not on the page: the
            // field paints it.
            let mut taken = vec![false; items.len()];
            for (index, item) in items.iter().enumerate() {
                if taken[index] {
                    continue;
                }
                match item {
                    Item::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    } => {
                        tagger.enter(&mut content, None);
                        content.rect(*x, *y, *width, *height, *color)
                    }
                    Item::Text(run) => {
                        tagger.notes_at(run, &marked, &mut content);
                        let elem = tagger.word(run);
                        tagger.enter(&mut content, elem);
                        let font = &mut fonts[run.face];
                        let plain = font.note(run);
                        let space = font.space_after(run, &items[index + 1..]);
                        content.run(run, font, plain, space);
                    }
                    Item::Image {
                        x,
                        y,
                        width,
                        height,
                        image,
                    } => {
                        // An image that says something is a figure. One
                        // that says nothing is there to be looked at only.
                        let said = tagger.leaf.and_then(|leaf| {
                            let said = tagger.tree.next_said(leaf)?;
                            (!said.trim().is_empty()).then_some((leaf, said))
                        });
                        let figure = said.map(|(leaf, said)| {
                            let (top, bottom) =
                                (self.page.height - *y, self.page.height - *y - *height);
                            // What the image says is in the language of
                            // the text around it.
                            let lang = tagger.lang.as_deref();
                            let lang = lang.map(|lang| format!(" /Lang {}", text_string(lang)));
                            let entries = format!(
                                "{} /Alt {} /A << /O /Layout /BBox [{} {} {} {}] >>",
                                lang.unwrap_or_default(),
                                text_string(said),
                                pt(*x),
                                pt(bottom),
                                pt(*x + *width),
                                pt(top)
                            );
                            let figure = tagger.tree.child(leaf, "Figure", entries);
                            tagger.tree.hold(figure);
                            tagger.span = None;
                            figure
                        });
                        tagger.enter(&mut content, figure);
                        content.image([*x, *y, *width, *height], *image, drawings[*image].as_ref())
                    }
                    Item::Anchor { x, y, id } => {
                        let top = pt(self.page.height - *y);
                        let place = format!("[{page} 0 R /XYZ {} {top} null]", pt(*x));
                        places.entry(id).or_insert(place);
                    }
                    Item::Link {
                        x,
                        y,
                        width,
                        height,
                        target,
                    } => {
                        let Some(action) = link_action(target) else {
                            continue;
                        };
                        let (top, bottom) =
                            (self.page.height - *y, self.page.height - *y - *height);
                        // The link is written with its page, when its
                        // words are known.
                        let link = objects.reserve();
                        let body = format!(
                            "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] {action}",
                            pt(*x),
                            pt(bottom),
                            pt(*x + *width),
                            pt(top)
                        );
                        tagger.link([*x, *y, *width, *height], target, link, body);
                        let _ = write!(links, "{link} 0 R ");
                    }
                    Item::Heading { x, y, heading } => {
                        let top = pt(self.page.height - *y);
                        let place = format!("[{page} 0 R /XYZ {} {top} null]", pt(*x));
                        headings.push((*heading, place));
                    }
                    Item::Comment {
                        x,
                        y,
                        width,
                        height,
                        comment,
                    } => marked
                        .entry(*comment)
                        .or_default()
                        .push([*x, *y, *width, *height]),
                    Item::Part(part) => tagger.leaf = tagger.tree.part(*part),
                    Item::Lang(tag) => tagger.lang.clone_from(tag),
                    Item::Field {
                        x,
                        y,
                        width,
                        height,
                        name,
                        value,
                        size,
                        color,
                        ..
                    } => {
                        let (x, y, width, height) = (*x, *y, *width, *height);
                        let (top, bottom) = (self.page.height - y, self.page.height - y - height);
                        let rect =
                            format!("[{} {} {} {}]", pt(x), pt(bottom), pt(x + width), pt(top));
                        let object = objects.reserve();
                        let _ = write!(links, "{object} 0 R ");
                        let mut entries = format!(
                            "/Type /Annot /Subtype /Widget /Rect {rect} /F 4 /P {page} 0 R"
                        );
                        if let Some(leaf) = tagger.leaf {
                            let elem = tagger.tree.child(leaf, "Form", String::new());
                            let key = tagger.hold(elem, object);
                            tagger.span = None;
                            let _ = write!(entries, " /StructParent {key}");
                        }
                        let stated = if value.is_some() { "choice" } else { "field" };
                        let kind = kinds.get(name.as_str()).copied().unwrap_or(stated);
                        let after = &items[index + 1..];
                        let states = if kind == "field" {
                            let mut shown = Content::new(self.page.height);
                            let filled = doc.form_value(name).unwrap_or("");
                            for at in value_words(after, filled) {
                                let Item::Text(run) = &after[at] else {
                                    continue;
                                };
                                let font = &mut fonts[run.face];
                                let plain = font.note(run);
                                shown.run(run, font, plain, None);
                                taken[index + 1 + at] = true;
                            }
                            shown.text(false);
                            let dict = format!(
                                "/Type /XObject /Subtype /Form /BBox {rect} /Resources {resources} 0 R"
                            );
                            let body = format!("/Tx BMC\nq\n{}Q\nEMC", shown.out);
                            let painted = objects.packed(&dict, body.as_bytes());
                            let _ = write!(entries, " /AP << /N {painted} 0 R >>");
                            None
                        } else {
                            let inset = div_round(i128::from(width), 4);
                            let side = width - 2 * inset;
                            let square = Item::Rect {
                                x: x + inset,
                                y: y + inset,
                                width: side,
                                height: side,
                                color: *color,
                            };
                            // The last of the rectangles after the box
                            // that is where the square is.
                            let rect = |item: &&Item| matches!(item, Item::Rect { .. });
                            let rects = &after[..after.iter().take_while(rect).count()];
                            if let Some(at) = rects.iter().rposition(|item| *item == square) {
                                taken[index + 1 + at] = true;
                            }
                            let mut mark = |color: Option<Rgb>| {
                                *marks.entry((width, height, color)).or_insert_with(|| {
                                    write_mark(&mut objects, width, height, color)
                                })
                            };
                            // A reader that paints the box again draws a
                            // square: the letter `n` of its font of signs.
                            entries.push_str(" /MK << /CA (n) >>");
                            Some((mark(Some(*color)), mark(None)))
                        };
                        let field = *named.entry(name.as_str()).or_insert_with(|| {
                            form.push(FormField {
                                kind,
                                name,
                                typed: match kind {
                                    "field" => format!("/Helv {} Tf {} rg", pt(*size), rgb(*color)),
                                    _ => format!("/ZaDb 0 Tf {} rg", rgb(*color)),
                                },
                                widgets: Vec::new(),
                            });
                            form.len() - 1
                        });
                        form[field].widgets.push(Widget {
                            object,
                            entries,
                            states,
                            option: value.as_deref(),
                        });
                    }
                }
            }
            tagger.end_page(&mut content, &mut objects);
            content.text(false);
            let stream = objects.packed("", content.out.trim_end().as_bytes());
            for (number, places) in &marked {
                let Some(comment) = comments.get(*number) else {
                    continue;
                };
                let key = tagger.next_key();
                let entries = format!("{}{key}", note_entries(*number, comment));
                let (note, rect) =
                    write_note(&mut objects, &entries, places, self.page.height, blank);
                tagger.note(*number, tagger.page(), note);
                let _ = write!(links, "{note} 0 R ");
                noted.entry(*number).or_insert((written.len(), note, rect));
            }
            written.push((page, stream, links));
            kids.push(page);
        }

        // A comment with no place of its own: a reply goes with the note it
        // answers, and any other is a note at the top of the first page.
        let mut loose = 0;
        let mut found = !written.is_empty();
        while found {
            found = false;
            for (number, comment) in comments.iter().enumerate() {
                if noted.contains_key(&number) {
                    continue;
                }
                let key = tagger.next_key();
                let entries = format!("{}{key}", note_entries(number, comment));
                let (page, body, rect) = match comment.re {
                    Some(id) => {
                        let answered = comments.iter().position(|other| other.id == Some(id));
                        let answered = answered.and_then(|other| Some((other, noted.get(&other)?)));
                        let Some((answered, (page, note, rect))) = answered else {
                            continue;
                        };
                        tagger.reply(number, answered);
                        let body = format!(
                            "<< /Type /Annot /Subtype /Text /Rect {rect} /IRT {note} 0 R \
                             /AP << /N {blank} 0 R >>{entries} >>"
                        );
                        (*page, body, rect.clone())
                    }
                    None => {
                        let top = self.page.height - 8000 - 22_000 * loose;
                        loose += 1;
                        let rect = format!("[8 {} 28 {}]", pt(top - 20_000), pt(top));
                        let body = format!(
                            "<< /Type /Annot /Subtype /Text /Rect {rect} /Name /Comment {NOTE_COLOR}{entries} >>"
                        );
                        (0, body, rect)
                    }
                };
                let note = objects.add(body);
                tagger.note(number, page, note);
                let _ = write!(written[page].2, "{note} 0 R ");
                noted.insert(number, (page, note, rect));
                found = true;
            }
        }
        // The tree of the document, if anything of the pages is in it.
        let Tagger {
            tree, marked, held, ..
        } = tagger;
        let tree = tree.write(&mut objects, &kids, &marked, &held);
        for (index, (page, stream, links)) in written.iter().enumerate() {
            let links = match links.is_empty() {
                true => String::new(),
                false => format!(" /Annots [{}]", links.trim_end()),
            };
            // The content of a page says which element each piece of it is
            // of, and a reader goes through its fields in that order.
            let tagged = match tree {
                Some(_) => format!(" /StructParents {index} /Tabs /S"),
                None => String::new(),
            };
            objects.set(
                *page,
                format!(
                    "<< /Type /Page /Parent {pages} 0 R /MediaBox [0 0 {} {}] \
                     /Resources {resources} 0 R /Contents {stream} 0 R{links}{tagged} >>",
                    pt(self.page.width),
                    pt(self.page.height)
                ),
            );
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
            let id = match &drawings[index] {
                Some(drawing) => write_drawing(&mut objects, drawing),
                None => write_image(&mut objects, image)?,
            };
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
        // A reader shows the title of a document that has one, not the
        // name of its file.
        // The file says that it is PDF/UA if it has the tree and the
        // document lacks nothing that the standard asks of it.
        let ua = tree.is_some() && self.pdf_ua(doc).is_empty();
        let mut tree = tree.map_or(String::new(), |root| {
            format!(" /MarkInfo << /Marked true >> /StructTreeRoot {root} 0 R")
        });
        if doc.meta_value("title").is_some() {
            tree.push_str(" /ViewerPreferences << /DisplayDocTitle true >>");
        }
        // The headings of the document are its outline.
        let outline = write_outline(&mut objects, &doc.heading_list(), &headings);
        let outline = outline.map_or(String::new(), |root| format!(" /Outlines {root} 0 R"));
        // Text that is typed into a field is in a font every reader has,
        // since the fonts of the file have only the glyphs of its pages.
        let roots = write_fields(&mut objects, &form, doc);
        let form = match roots.is_empty() {
            true => String::new(),
            false => {
                let typed = objects.add(
                    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
                );
                let marked =
                    objects.add("<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats >>");
                format!(
                    " /AcroForm << /Fields [{}] /DR << /Font << /Helv {typed} 0 R /ZaDb {marked} 0 R >> >> \
                     /DA (/Helv 0 Tf 0 g) >>",
                    roots.trim_end()
                )
            }
        };
        // The packet is not compressed, so that a program which does not
        // read PDF can find it in the file.
        let metadata = objects.stream("/Type /Metadata /Subtype /XML", xmp(doc, ua).as_bytes());
        objects.set(
            catalog,
            format!(
                "<< /Type /Catalog /Pages {pages} 0 R /PageLabels << /Nums [{labels}] >> \
                 /Names << /Dests << /Names [{names}] >> >>{outline}{form}{tree}{lang} \
                 /Metadata {metadata} 0 R >>"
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

    /// The streams of a PDF file, each as it was before it was compressed.
    /// Those that hold the objects of the file and its table are left out.
    fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
        let mut streams = Vec::new();
        for body in unpack(pdf).expect("a file that can be read") {
            let Some(body) = body.strip_suffix(b"\nendstream") else {
                continue;
            };
            let dict = body.windows(11).position(|part| part == b" >>\nstream\n");
            let (dict, data) = body.split_at(dict.unwrap() + 11);
            let dict = String::from_utf8_lossy(dict);
            if dict.starts_with("<< /Type /ObjStm ") || dict.starts_with("<< /Type /XRef ") {
                continue;
            }
            assert!(dict.contains(&format!("/Length {} >>", data.len())));
            if dict.contains("/Filter /FlateDecode") && !dict.contains("/Predictor") {
                streams.push(flate::inflate(data).expect("a stream that can be read"));
            } else {
                streams.push(data.to_vec());
            }
        }
        streams
    }

    #[test]
    fn streams_are_compressed_and_read_back_as_they_were() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../spec/samples/invoice.pmd"
        );
        let src = std::fs::read_to_string(path).unwrap();
        let doc = pmd_parser::parse(&src).unwrap();
        let pdf = crate::layout(&doc).unwrap().pdf(&doc).unwrap();
        let streams = streams(&pdf);
        // What the page paints, then a font file and a map to text for each
        // of three fonts, and what the meta section says.
        assert_eq!(streams.len(), 1 + 3 * 2 + 1);
        let packet = streams.last().unwrap();
        assert!(packet.starts_with("<?xpacket begin=\"\u{FEFF}\" id=".as_bytes()));
        assert!(packet.ends_with(b"<?xpacket end=\"r\"?>"));
        let text = |stream: &Vec<u8>| String::from_utf8(stream.clone()).ok();
        let content = text(&streams[0]).unwrap();
        assert!(
            content.contains(" Tf\n") && content.ends_with("ET\nEMC"),
            "{content}"
        );
        let fonts = streams
            .iter()
            .filter(|stream| stream.starts_with(&[0, 1, 0, 0]));
        let sizes: Vec<String> = fonts
            .map(|font| format!("/Length1 {} ", font.len()))
            .collect();
        assert_eq!(sizes.len(), 3);
        for size in &sizes {
            assert!(
                pdf.windows(size.len()).any(|part| part == size.as_bytes()),
                "{size}"
            );
        }
        let maps = streams
            .iter()
            .filter_map(text)
            .filter(|map| map.contains("beginbfchar\n"));
        let maps: Vec<String> = maps.collect();
        assert_eq!(maps.len(), 3);
        // A ligature stands for its letters.
        assert!(maps.iter().any(|map| map.contains("> <00660069>\n")));
        // The file is smaller than what its streams hold.
        let held: usize = streams.iter().map(Vec::len).sum();
        assert!(pdf.len() * 10 < held * 6, "{} of {held}", pdf.len());
    }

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
        // More objects than are packed together.
        for number in 0..PACK {
            objects.add(format!("<< /Number {number} >>"));
        }
        let bodies = objects.bodies.clone();
        let pdf = objects.finish(first, second);
        assert!(pdf.starts_with(b"%PDF-1.7\n"));
        let find = |needle: &str| {
            pdf.windows(needle.len())
                .position(|part| part == needle.as_bytes())
        };
        // A stream is in the file as it is, and no other object is.
        let stream = "2 0 obj\n<< /Kind /Test /Length 4 >>\nstream\ndata\nendstream\nendobj\n";
        assert_eq!((find(stream), find("/Next")), (Some(15), None));

        // The table gives every object as it was, then what packs them, and
        // itself.
        let read = unpack(&pdf).unwrap();
        assert_eq!(read[..bodies.len()], bodies);
        assert_eq!(read.len(), bodies.len() + 3);
        let said: Vec<String> = read[bodies.len()..]
            .iter()
            .map(|body| {
                String::from_utf8_lossy(body)
                    .split(" /Filter")
                    .next()
                    .unwrap()
                    .to_string()
            })
            .collect();
        // Each says how many objects it packs, and where the first is
        // after the numbers and places of all.
        assert_eq!(said[0], "<< /Type /ObjStm /N 200 /First 1626");
        assert_eq!(said[1], "<< /Type /ObjStm /N 1 /First 6");
        assert_eq!(
            said[2],
            "<< /Type /XRef /Size 206 /W [1 2 2] /Root 1 0 R /Info 2 0 R"
        );
        let table = find("205 0 obj\n<< /Type /XRef ").unwrap();
        assert!(
            pdf.ends_with(format!("\nendstream\nendobj\nstartxref\n{table}\n%%EOF\n").as_bytes())
        );

        // A file that is cut, or whose table is not where it says, is not read.
        assert_eq!(unpack(&pdf[..pdf.len() - 1]), None);
        let moved = String::from_utf8_lossy(&pdf)
            .replace(&format!("startxref\n{table}\n"), "startxref\n15\n");
        assert_eq!(unpack(moved.as_bytes()), None);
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
            space: None,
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
        content.run(&word, &font, true, None);
        content.text(false);
        assert_eq!(
            content.out,
            "BT\n0 0 0 rg\n/F0 10 Tf\n1 0 0 1 20 70 Tm\n[<00010002>100<0003>] TJ\nET\n"
        );
        // A raised glyph is shown by itself, and text that the glyphs do not
        // spell is given beside them.
        content.out.clear();
        word.glyphs[1].y = 2_000;
        content.run(&word, &font, false, None);
        assert_eq!(
            content.out,
            "BT\n1 0 0 1 20 70 Tm\n/Span << /ActualText <FEFF006100620063> >> BDC\n\
             [<0001>] TJ 2 Ts [<0002>] TJ 0 Ts [100<0003>] TJ\nEMC\n"
        );
    }

    /// Writes a PNG image of the tests. Gives the dictionaries of the file
    /// as text, and its streams as they were before they were compressed.
    fn png(name: &str) -> (String, Vec<Vec<u8>>) {
        let path = format!("{}/tests/images/{name}.png", env!("CARGO_MANIFEST_DIR"));
        let image = crate::Image {
            id: name.to_string(),
            media_type: "image/png".to_string(),
            bytes: std::fs::read(path).unwrap(),
            width: 0,
            height: 0,
        };
        let mut objects = Objects::default();
        let id = write_image(&mut objects, &image).unwrap();
        assert_eq!(id, objects.bodies.len(), "the image comes after its mask");
        let pdf = objects.finish(1, 1);
        (String::from_utf8_lossy(&pdf).into_owned(), streams(&pdf))
    }

    /// The pixels of the images that `tests/images/make.js` writes.
    fn rgba(x: usize, y: usize) -> [u8; 4] {
        let pixel = [x * 29 + y * 3, y * 31 + x, x * y * 7, x * 40 + y * 20];
        pixel.map(|part| part as u8)
    }

    fn pixels<const N: usize>(
        width: usize,
        height: usize,
        of: fn(usize, usize) -> [u8; N],
    ) -> Vec<u8> {
        let places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
        places.flat_map(|(x, y)| of(x, y)).collect()
    }

    /// Rows of pixels that are smaller than a byte, each row from a whole byte.
    fn small(width: usize, height: usize, bits: usize, of: fn(usize, usize) -> u8) -> Vec<u8> {
        let stride = (width * bits).div_ceil(8);
        let mut rows = vec![0u8; stride * height];
        for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
            rows[y * stride + x * bits / 8] |= of(x, y) << (8 - bits - x * bits % 8);
        }
        rows
    }

    #[test]
    fn a_png_image_keeps_how_opaque_its_pixels_are() {
        for name in ["rgba", "rgba-interlaced"] {
            let (pdf, streams) = png(name);
            assert!(pdf.contains(
                "/Width 11 /Height 9 /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask 1 0 R"
            ));
            assert!(pdf.contains(
                "/Width 11 /Height 9 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter"
            ));
            let opacity = pixels(11, 9, |x, y| [rgba(x, y)[3]]);
            let colors = pixels(11, 9, |x, y| [rgba(x, y)[0], rgba(x, y)[1], rgba(x, y)[2]]);
            assert_eq!(streams, [opacity, colors], "{name}");
        }

        // Numbers of two bytes stay as they are.
        let (pdf, streams) = png("graya16-interlaced");
        assert_eq!(
            pdf.matches("/ColorSpace /DeviceGray /BitsPerComponent 16")
                .count(),
            2
        );
        let gray = pixels(5, 6, |x, y| ((x * 4099 + y * 257) as u16).to_be_bytes());
        let opacity = pixels(5, 6, |x, y| ((x * 9000 + y * 5000) as u16).to_be_bytes());
        assert_eq!(streams, [opacity, gray]);

        // The colours of a palette are opaque or not, one by one.
        for name in ["palette", "palette-interlaced"] {
            let (pdf, streams) = png(name);
            assert!(pdf.contains("/ColorSpace [/Indexed /DeviceRGB 3 <FF000000FF000000FFFFFFFF>] /BitsPerComponent 2 /SMask 1 0 R"));
            assert!(pdf.contains("/ColorSpace /DeviceGray /BitsPerComponent 8 "));
            let opacity = pixels(7, 5, |x, y| [[0, 128, 255, 255][(x + 2 * y) % 4]]);
            let indexes = small(7, 5, 2, |x, y| ((x + 2 * y) % 4) as u8);
            assert_eq!(streams, [opacity, indexes], "{name}");
        }

        // One colour that is see-through is named, and the rows stay as the
        // PNG file compressed them.
        let (pdf, streams) = png("rgb-key");
        assert!(pdf.contains(
            "/Mask [32 32 32 32 7 7 ] /Filter /FlateDecode /DecodeParms << /Predictor 15 "
        ));
        assert_eq!(streams.len(), 1);
    }

    #[test]
    fn an_interlaced_png_image_is_put_back_in_rows() {
        let (pdf, streams) = png("rgb-interlaced");
        assert!(!pdf.contains("/SMask") && !pdf.contains("/Predictor"));
        let colors = pixels(11, 9, |x, y| [rgba(x, y)[0], rgba(x, y)[1], rgba(x, y)[2]]);
        assert_eq!(streams, [colors]);
        let (pdf, streams) = png("gray1-interlaced");
        assert!(
            pdf.contains(
                "/Width 13 /Height 10 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter"
            )
        );
        assert_eq!(streams, [small(13, 10, 1, |x, y| ((x ^ y) & 1) as u8)]);
    }

    #[test]
    fn a_png_image_that_cannot_be_read_is_an_error() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/images/rgba.png");
        let good = std::fs::read(path).unwrap();
        let write = |bytes: Vec<u8>| {
            let image = crate::Image {
                id: "picture".to_string(),
                media_type: "image/png".to_string(),
                bytes,
                width: 0,
                height: 0,
            };
            write_image(&mut Objects::default(), &image).map_err(|error| error.code)
        };
        assert!(write(good.clone()).is_ok());
        // A kind of pixel that PNG does not have, a taller image than the
        // file has rows for, and rows that are damaged.
        let mut kind = good.clone();
        kind[25] = 5;
        assert_eq!(write(kind), Err("bad-image"));
        let mut taller = good.clone();
        taller[23] = 10;
        assert_eq!(write(taller), Err("bad-image"));
        let mut damaged = good.clone();
        damaged[60] ^= 0x55;
        assert_eq!(write(damaged), Err("bad-image"));
        assert_eq!(write(good[..40].to_vec()), Err("bad-image"));
    }

    #[test]
    fn a_drawing_keeps_its_shape_in_the_place_it_is_given() {
        let mut content = Content {
            out: String::new(),
            height: 100_000,
            in_text: false,
            fill: None,
            font: None,
        };
        let place = [10_000, 20_000, 30_000, 30_000];
        // An image of pixels fills its place.
        content.image(place, 3, None);
        assert_eq!(content.out, "q 30 0 0 30 10 50 cm /Im3 Do Q\n");

        // A drawing twice as wide as it is tall sits in the middle of a
        // square place, unless it says that it takes the shape of its place.
        let mut drawing =
            drawing::read("<svg viewBox=\"5 5 40 20\"><circle r=\"9\" fill-opacity=\".5\"/></svg>")
                .unwrap();
        content.out.clear();
        content.image(place, 3, Some(&drawing));
        assert_eq!(content.out, "q 0.75 0 0 0.75 10 57.5 cm /Im3 Do Q\n");
        drawing.stretch = true;
        content.out.clear();
        content.image(place, 3, Some(&drawing));
        assert_eq!(content.out, "q 0.75 0 0 1.5 10 50 cm /Im3 Do Q\n");

        // The object says how large the box of the shapes is, and names the
        // opacities they use.
        let mut objects = Objects::default();
        write_drawing(&mut objects, &drawing);
        let pdf = objects.finish(1, 1);
        let dict = "/Subtype /Form /BBox [0 0 40 20] /Resources << /ExtGState << /G0 << /ca 0.5 /CA 1 >> >> >>";
        assert!(String::from_utf8_lossy(&pdf).contains(dict));
        let shapes = String::from_utf8(streams(&pdf).remove(0)).unwrap();
        assert!(
            shapes.starts_with("1 0 0 -1 -5 25 cm\nq\nq\n/G0 gs\n0 0 0 rg\n9 0 m\n"),
            "{shapes}"
        );
        assert!(shapes.ends_with("h\nf\nQ\nQ"), "{shapes}");
    }

    #[test]
    fn the_outline_puts_each_heading_under_the_one_it_belongs_to() {
        let body =
            "# One\n\n## Two\n\n#### Three\n\n## Four *again*\n\n# ![x](asset:x)\n\n# Five (5)";
        let src = format!("%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\n{body}\n%PMD:end\n");
        let doc = pmd_parser::parse(&src).unwrap();
        let headings = doc.heading_list();
        // The heading that is only an image has no words, and the last
        // heading of the body has no place.
        let places: Vec<(usize, String)> = (0..5).map(|n| (n, format!("[{n}]"))).collect();
        let mut objects = Objects::default();
        let root = write_outline(&mut objects, &headings[..5], &places).unwrap();
        let bodies: Vec<String> = objects
            .bodies
            .iter()
            .map(|body| String::from_utf8(body.clone()).unwrap())
            .collect();
        assert_eq!(root, 1);
        assert_eq!(
            bodies,
            [
                "<< /Type /Outlines /First 2 0 R /Last 2 0 R /Count 4 >>",
                "<< /Title (One) /Parent 1 0 R /Dest [0] /First 3 0 R /Last 5 0 R /Count 3 >>",
                "<< /Title (Two) /Parent 2 0 R /Dest [1] /Next 5 0 R /First 4 0 R /Last 4 0 R /Count 1 >>",
                "<< /Title (Three) /Parent 3 0 R /Dest [2] >>",
                "<< /Title (Four again) /Parent 2 0 R /Dest [3] /Prev 3 0 R >>",
            ]
        );
        // With the last heading in its place there are two at the top.
        let places: Vec<(usize, String)> = [0, 5].map(|n| (n, format!("[{n}]"))).to_vec();
        let mut objects = Objects::default();
        write_outline(&mut objects, &headings, &places).unwrap();
        let last = String::from_utf8(objects.bodies[2].clone()).unwrap();
        assert_eq!(
            last,
            "<< /Title (Five \\(5\\)) /Parent 1 0 R /Dest [5] /Prev 2 0 R >>"
        );
        assert_eq!(write_outline(&mut objects, &headings, &[]), None);
        assert_eq!(
            write_outline(
                &mut objects,
                &headings,
                &[(4, String::new()), (9, String::new())]
            ),
            None
        );
    }

    #[test]
    fn a_comment_is_a_note_over_its_passage_or_beside_its_block() {
        let comments = "::: comment {by=\"Sam (QA)\" date=2026-10-06T09:30:00+02:00}\nFirst *line*.\n\n- Second line\n:::";
        let src = format!(
            "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\nText.\n%PMD:comments\n{comments}\n%PMD:end\n"
        );
        let doc = pmd_parser::parse(&src).unwrap();
        let entries = note_entries(7, &doc.comment_list()[0]);
        assert_eq!(
            entries,
            " /NM (comment-7) /Contents <FEFF004600690072007300740020006C0069006E0065002E000A005300650063006F006E00640020006C0069006E0065> \
             /T (Sam \\(QA\\)) /M (D:20261006093000+02'00')"
        );

        // A passage on two lines is one highlight with the corners of both
        // boxes, around all of them, and it paints nothing.
        let mut objects = Objects::default();
        let passage = [
            [100_000, 200_000, 50_000, 12_000],
            [70_000, 214_000, 30_000, 12_000],
        ];
        let (note, rect) = write_note(&mut objects, " /NM (n)", &passage, 800_000, 9);
        assert_eq!((note, rect.as_str()), (1, "[70 574 150 600]"));
        assert_eq!(
            String::from_utf8(objects.bodies[0].clone()).unwrap(),
            "<< /Type /Annot /Subtype /Highlight /Rect [70 574 150 600] \
             /QuadPoints [100 600 150 600 100 588 150 588 70 586 100 586 70 574 100 574] \
             /C [1 0.914 0.541] /CA 0 /AP << /N 9 0 R >> /NM (n) >>"
        );
        // A comment on a block is a note to the left of the block's corner.
        let (note, rect) = write_note(
            &mut objects,
            " /NM (n)",
            &[[70_866, 100_000, 0, 0]],
            800_000,
            9,
        );
        assert_eq!((note, rect.as_str()), (2, "[48.866 680 68.866 700]"));
        assert_eq!(
            String::from_utf8(objects.bodies[1].clone()).unwrap(),
            "<< /Type /Annot /Subtype /Text /Rect [48.866 680 68.866 700] /Name /Comment \
             /C [1 0.914 0.541] /NM (n) >>"
        );
    }

    #[test]
    fn a_link_goes_to_a_place_of_the_file_or_opens_a_url() {
        assert_eq!(link_action("#total").unwrap(), "/Dest (total)");
        assert_eq!(
            link_action("#caf\u{e9}").unwrap(),
            "/Dest <FEFF00630061006600E9>"
        );
        assert_eq!(
            link_action("https://example.org/a (b)?q=caf\u{e9}").unwrap(),
            "/A << /S /URI /URI (https://example.org/a%20\\(b\\)?q=caf%C3%A9) >>"
        );
        assert_eq!(link_action("asset:chart"), None);
    }

    #[test]
    fn the_content_of_a_page_is_marked_with_what_it_is() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/samples/report.pmd");
        let src = std::fs::read_to_string(path).unwrap();
        let doc = pmd_parser::parse(&src).unwrap();
        let pdf = crate::layout(&doc).unwrap().pdf(&doc).unwrap();
        let streams = streams(&pdf);
        let page = streams
            .iter()
            .find(|stream| stream.starts_with(b"/Artifact"));
        let page = String::from_utf8(page.unwrap().clone()).unwrap();
        for part in [
            // The first thing of the page is the title, and what is painted
            // before it says nothing.
            "/Artifact BMC\n",
            "/H1 << /MCID 0 >> BDC\nBT\n",
            "/P << /MCID 1 >> BDC\n",
            // The paragraph goes on after the note of a comment on it.
            "/P << /MCID 2 >> BDC\n",
            "/Link << /MCID 3 >> BDC\n",
            "/TH << /MCID ",
            "/TD << /MCID ",
            "/Lbl << /MCID ",
            "/Figure << /MCID ",
        ] {
            assert!(page.contains(part), "{part}");
        }
        // Everything that is painted is in marked content, and a piece of
        // marked content is whole inside a text object or whole outside one.
        let (mut depth, mut text) = (0, None);
        for line in page.lines() {
            match line {
                "BT" => text = Some(depth),
                "ET" => assert_eq!(text.take(), Some(depth)),
                "EMC" => depth -= 1,
                _ if line.ends_with(" BDC") || line.ends_with(" BMC") => depth += 1,
                _ => assert!(depth > 0, "{line}"),
            }
            assert!(depth > 0 || line == "EMC", "{line}");
        }
        assert_eq!((depth, text), (0, None));
        // The numbers of a page count up from zero.
        let marks = page.matches(" << /MCID ").count();
        assert!(page.contains(&format!("<< /MCID {} >> BDC", marks - 1)));
        assert!(!page.contains(&format!("<< /MCID {marks} >> BDC")));
    }

    #[test]
    fn a_space_follows_a_word_that_has_a_word_after_it() {
        let mut font = font();
        font.space = Some(3);
        // A glyph is half as wide as the font is tall: 5000 units here.
        let word = |x: Units, baseline: Units| {
            let mut word = run("a", &[(5, 0)]);
            (word.x, word.baseline) = (x, baseline);
            word
        };
        let first = word(0, 0);
        let after = |next: Item| [next];
        let mut space = |after: &[Item]| font.space_after(&first, after);
        // A word further on, and a word on the next line.
        assert_eq!(space(&after(Item::Text(word(8000, 0)))), Some(3));
        assert_eq!(space(&after(Item::Text(word(0, 12_000)))), Some(3));
        // A word that goes on where this one ends is the same word.
        assert_eq!(space(&after(Item::Text(word(5000, 0)))), None);
        // The last word of a part of the body, and of a page.
        let part = Item::Part(crate::Part::Text(4));
        assert_eq!(space(&[part, Item::Text(word(8000, 0))]), None);
        assert_eq!(space(&[]), None);
        assert_eq!(font.text.get(&3).map(String::as_str), Some(" "));
        assert!(font.used.contains_key(&3));

        // The space is the last glyph that the word shows.
        let mut content = Content::new(100_000);
        content.run(&first, &font, true, Some(3));
        assert!(
            content.out.ends_with("[<00050003>] TJ\n"),
            "{}",
            content.out
        );
        let mut content = Content::new(100_000);
        content.run(&first, &font, false, Some(3));
        assert!(content.out.contains("/ActualText <FEFF00610020>"));

        // A font whose space glyph stands for other text shows none.
        font.text.insert(3, "x".to_string());
        assert_eq!(font.space_after(&first, &[Item::Text(word(8000, 0))]), None);
        font.space = None;
        assert_eq!(font.space_after(&first, &[Item::Text(word(8000, 0))]), None);
    }

    #[test]
    fn a_name_says_any_text() {
        assert_eq!(name_of("vegetarian"), "/vegetarian");
        assert_eq!(name_of("extra large"), "/extra#20large");
        assert_eq!(name_of("a/b#(c)"), "/a#2Fb#23#28c#29");
        assert_eq!(name_of("caf\u{e9}"), "/caf#C3#A9");
    }

    #[test]
    fn a_form_field_is_one_object_or_one_with_a_child_for_each_box() {
        let src = "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\nText.\n%PMD:form\n\
            who: Ada (L)\nok: yes\nsize: extra large\nmode: Off\n%PMD:end\n";
        let doc = pmd_parser::parse(src).unwrap();
        let mut objects = Objects::default();
        let mut field = |kind, name, typed: &str, boxes: &[Option<&'static str>]| {
            let widget = |option: &Option<&'static str>| Widget {
                object: objects.reserve(),
                entries: "/W".to_string(),
                states: (kind != "field").then_some((20, 21)),
                option: *option,
            };
            FormField {
                kind,
                name,
                typed: typed.to_string(),
                widgets: boxes.iter().map(widget).collect(),
            }
        };
        let fields = [
            field("field", "who", "/Helv 9 Tf 0 0 0 rg", &[None]),
            field("field", "notes", "/Helv 9 Tf 0 0 0 rg", &[None, None]),
            field("check", "ok", "/ZaDb 0 Tf 1 0 0 rg", &[None]),
            field("check", "more", "/ZaDb 0 Tf 1 0 0 rg", &[None]),
            field(
                "choice",
                "size",
                "/ZaDb 0 Tf 0 g",
                &[Some("s"), Some("extra large")],
            ),
            field(
                "choice",
                "mode",
                "/ZaDb 0 Tf 0 g",
                &[Some("On"), Some("Off")],
            ),
            field("choice", "none", "/ZaDb 0 Tf 0 g", &[Some("a")]),
        ];
        let roots = write_fields(&mut objects, &fields, &doc);
        // A field with boxes on two pages, and every choice, has children.
        assert_eq!(roots, "1 0 R 11 0 R 4 0 R 5 0 R 12 0 R 13 0 R 14 0 R ");
        let body = |id: usize| String::from_utf8(objects.bodies[id - 1].clone()).unwrap();
        let states = "/AP << /N << /Yes 20 0 R /Off 21 0 R >> >>";
        assert_eq!(
            body(1),
            "<< /W /FT /Tx /T (who) /TU (who) /DA (/Helv 9 Tf 0 0 0 rg) /V (Ada \\(L\\)) >>"
        );
        assert_eq!(body(2), "<< /W /Parent 11 0 R >>");
        assert_eq!(
            body(11),
            "<< /FT /Tx /T (notes) /TU (notes) /DA (/Helv 9 Tf 0 0 0 rg) /Kids [2 0 R 3 0 R] >>"
        );
        assert_eq!(
            body(4),
            format!(
                "<< /W {states} /AS /Yes /FT /Btn /T (ok) /TU (ok) /DA (/ZaDb 0 Tf 1 0 0 rg) /V /Yes >>"
            )
        );
        assert_eq!(
            body(5),
            format!(
                "<< /W {states} /AS /Off /FT /Btn /T (more) /TU (more) /DA (/ZaDb 0 Tf 1 0 0 rg) /V /Off >>"
            )
        );

        // The state of a choice has the name of its value.
        assert_eq!(
            body(12),
            "<< /FT /Btn /Ff 32768 /T (size) /TU (size) /DA (/ZaDb 0 Tf 0 g) /V /extra#20large /Kids [6 0 R 7 0 R] >>"
        );
        assert_eq!(
            body(6),
            "<< /W /AP << /N << /s 20 0 R /Off 21 0 R >> >> /AS /Off /Parent 12 0 R >>"
        );
        assert_eq!(
            body(7),
            "<< /W /AP << /N << /extra#20large 20 0 R /Off 21 0 R >> >> /AS /extra#20large /Parent 12 0 R >>"
        );
        // `Off` is the state of a box that is not filled in, so a value
        // cannot have that name: the states are numbered.
        assert_eq!(
            body(13),
            "<< /FT /Btn /Ff 32768 /T (mode) /TU (mode) /DA (/ZaDb 0 Tf 0 g) /V /1 /Opt [(On) (Off)] /Kids [8 0 R 9 0 R] >>"
        );
        assert_eq!(
            body(9),
            "<< /W /AP << /N << /1 20 0 R /Off 21 0 R >> >> /AS /1 /Parent 13 0 R >>"
        );
        // A choice that the form section says nothing of.
        assert_eq!(
            body(14),
            "<< /FT /Btn /Ff 32768 /T (none) /TU (none) /DA (/ZaDb 0 Tf 0 g) /V /Off /Kids [10 0 R] >>"
        );
    }

    #[test]
    fn the_words_of_a_value_are_those_that_spell_it() {
        let word = |text: &str| Item::Text(run(text, &[]));
        let rect = Item::Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            color: [0, 0, 0],
        };
        let after = [
            rect.clone(),
            word("Ada"),
            rect.clone(),
            word("Lovelace"),
            word("Ada"),
            rect,
        ];
        // The words after the value are not its words, though they are
        // where a value that is wider than its field would be.
        assert_eq!(value_words(&after, "Ada  Lovelace"), [1, 3]);
        assert_eq!(value_words(&after, " Ada Lovelace Ada"), [1, 3, 4]);
        assert_eq!(value_words(&after, "Ada"), [1]);
        // A value that the words do not spell, and no value.
        assert_eq!(value_words(&after, "Adam"), [] as [usize; 0]);
        assert_eq!(value_words(&after, ""), [] as [usize; 0]);
        // Only rectangles stand between the box and the words.
        let anchor = Item::Anchor {
            x: 0,
            y: 0,
            id: "a".to_string(),
        };
        assert_eq!(value_words(&[anchor, word("Ada")], "Ada"), [] as [usize; 0]);
    }

    #[test]
    fn a_square_fills_a_check_a_quarter_in_from_its_edges() {
        let mut objects = Objects::default();
        assert_eq!(write_mark(&mut objects, 9000, 9000, Some([255, 0, 0])), 1);
        assert_eq!(write_mark(&mut objects, 9000, 9000, None), 2);
        let body = |id: usize| String::from_utf8(objects.bodies[id - 1].clone()).unwrap();
        assert_eq!(
            body(1),
            "<< /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Resources << >> /Length 31 >>\n\
             stream\n1 0 0 rg 2.25 2.25 4.5 4.5 re f\nendstream"
        );
        assert!(body(2).ends_with("/Length 0 >>\nstream\n\nendstream"));
    }

    #[test]
    fn the_value_of_a_field_is_painted_by_the_field_and_not_by_the_page() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/samples/form.pmd");
        let src = std::fs::read_to_string(path).unwrap();
        let doc = pmd_parser::parse(&src).unwrap();
        let layout = crate::layout(&doc).unwrap();
        let pdf = layout.pdf(&doc).unwrap();
        let streams: Vec<String> = streams(&pdf)
            .into_iter()
            .map(|stream| String::from_utf8_lossy(&stream).into_owned())
            .collect();
        let shown = |stream: &&String| stream.starts_with("/Tx BMC\nq\n");
        let words = |stream: &String| stream.matches("] TJ\n").count();
        // The four fields of text: two have a value, of three words in all.
        let fields: Vec<usize> = streams.iter().filter(shown).map(words).collect();
        assert_eq!(fields, [2, 1, 0, 0]);
        assert!(streams.iter().filter(shown).all(|s| s.ends_with("Q\nEMC")));
        // Every other word is on the page, and no word is in both places.
        let items = layout.pages.iter().flatten();
        let runs = items.filter(|item| matches!(item, Item::Text(_))).count();
        let page = streams
            .iter()
            .find(|stream| stream.contains("BT\n") && !shown(stream));
        assert_eq!(words(page.unwrap()), runs - 3);
        // The square of the check and of the choice that are filled in is
        // one drawing, which the page does not paint itself.
        let square = "0.102 0.31 0.545 rg 2.25 2.25 4.5 4.5 re f";
        assert_eq!(streams.iter().filter(|s| s.as_str() == square).count(), 1);
        assert!(!page.unwrap().contains("4.5 4.5 re f"));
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
