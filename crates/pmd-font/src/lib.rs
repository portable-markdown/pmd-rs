//! Reads the tables of a font file, and makes smaller font files.
//!
//! [`cut`] is for a document that uses some characters of a font, and
//! [`boxes`] for the characters it uses that no font has. [`subset`] is for a
//! PDF, whose pages name glyphs by their numbers.
#![forbid(unsafe_code)]

mod boxes;
mod cut;
mod subset;

use std::collections::BTreeSet;

pub use boxes::{boxes, is_hidden, named};
pub use cut::cut;
pub use subset::{Subset, subset};

/// What a whole font file adds up to, when the number that makes up for the
/// rest is in its place.
const WHOLE: u32 = 0xB1B0_AFBA;

/// A font file, as the tables it is made of.
pub struct Sfnt<'a> {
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

    /// The number of the glyph of a character, if the font has one.
    pub fn glyph(&self, ch: char) -> Option<u16> {
        let cmap = self.table(b"cmap")?;
        let ch = u32::from(ch);
        // A subtable of format 12 has every character, and one of format 4
        // those up to U+FFFF. Where there are two of a format, the one with
        // the higher platform and encoding is the one that programs read.
        let subtables = (0..usize::from(u16_at(cmap, 2)?)).filter_map(|index| {
            let record = cmap.get(4 + 8 * index..12 + 8 * index)?;
            let subtable = cmap.get(u32_at(record, 4)? as usize..)?;
            Some((u16_at(subtable, 0)?, u32_at(record, 0)?, subtable))
        });
        let (format, _, subtable) = subtables
            .filter(|(format, ..)| matches!(format, 4 | 12))
            .max_by_key(|&(format, encoding, _)| (format, encoding))?;
        let glyph = if format == 12 {
            let at = |group: usize| 16 + 12 * group;
            let count = (u32_at(subtable, 12)? as usize).min(subtable.len() / 12);
            let group = first(count, |group| Some(u32_at(subtable, at(group) + 4)? >= ch))?;
            let before = ch.checked_sub(u32_at(subtable, at(group))?)?;
            u16::try_from(u32_at(subtable, at(group) + 8)?.checked_add(before)?).ok()?
        } else {
            let ch = u16::try_from(ch).ok()?;
            let count = usize::from(u16_at(subtable, 6)?) / 2;
            let segment = first(count, |index| Some(u16_at(subtable, 14 + 2 * index)? >= ch))?;
            // After the ends of the segments come three lists of the same
            // length: their starts, what is added to each number, and where
            // the numbers are listed, if they are.
            let entry = |list: usize| 16 + 2 * (list * count + segment);
            let before = ch.checked_sub(u16_at(subtable, entry(1))?)?;
            let glyph = match usize::from(u16_at(subtable, entry(3))?) {
                0 => ch,
                offset => u16_at(subtable, entry(3) + offset + 2 * usize::from(before))?,
            };
            match glyph {
                0 => 0,
                glyph => glyph.wrapping_add(u16_at(subtable, entry(2))?),
            }
        };
        (glyph != 0).then_some(glyph)
    }
}

/// The first of `count` places that `holds` is true for. It is false for
/// every place before that one, and true for every place after it.
fn first(count: usize, holds: impl Fn(usize) -> Option<bool>) -> Option<usize> {
    let (mut from, mut to) = (0, count);
    while from < to {
        let middle = from + (to - from) / 2;
        match holds(middle)? {
            true => to = middle,
            false => from = middle + 1,
        }
    }
    (from < count).then_some(from)
}

/// The outlines of a font file that are in its `glyf` table.
struct Outlines<'a> {
    count: usize,
    long: bool,
    loca: &'a [u8],
    glyf: &'a [u8],
}

impl<'a> Outlines<'a> {
    fn read(sfnt: &Sfnt<'a>) -> Option<Self> {
        Some(Outlines {
            count: usize::from(u16_at(sfnt.table(b"maxp")?, 4)?),
            long: i16_at(sfnt.table(b"head")?, 50)? != 0,
            loca: sfnt.table(b"loca")?,
            glyf: sfnt.table(b"glyf")?,
        })
    }

    fn get(&self, glyph: usize) -> Option<&'a [u8]> {
        let offset = |glyph: usize| match self.long {
            true => u32_at(self.loca, 4 * glyph).map(|offset| offset as usize),
            false => u16_at(self.loca, 2 * glyph).map(|offset| usize::from(offset) * 2),
        };
        self.glyf.get(offset(glyph)?..offset(glyph + 1)?)
    }

    /// The glyphs of `glyphs` that the font has, the glyph shown for a
    /// missing one, and the glyphs that these are made of.
    fn with_parts(&self, glyphs: impl IntoIterator<Item = usize>) -> Option<BTreeSet<usize>> {
        let mut kept = BTreeSet::new();
        let mut found: Vec<usize> = glyphs.into_iter().chain([0]).collect();
        while let Some(glyph) = found.pop() {
            if glyph >= self.count || !kept.insert(glyph) {
                continue;
            }
            let outline = self.get(glyph)?;
            for at in parts(outline)? {
                found.push(usize::from(u16_at(outline, at)?));
            }
        }
        Some(kept)
    }
}

/// Where the outline of a glyph that is made of other glyphs has the number
/// of each. The outline of any other glyph has none.
fn parts(outline: &[u8]) -> Option<Vec<usize>> {
    let mut places = Vec::new();
    if i16_at(outline, 0).is_none_or(|contours| contours >= 0) {
        return Some(places);
    }
    let mut at = 10;
    loop {
        let flags = u16_at(outline, at)?;
        places.push(at + 2);
        // The place of the part, then how it is scaled.
        at += 4 + if flags & 0x01 != 0 { 4 } else { 2 };
        at += match flags {
            _ if flags & 0x08 != 0 => 2,
            _ if flags & 0x40 != 0 => 4,
            _ if flags & 0x80 != 0 => 8,
            _ => 0,
        };
        if flags & 0x20 == 0 {
            return Some(places);
        }
    }
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A font file of these tables, which come in the order of their names. The
/// number in `head` that makes up for the rest of the file is worked out.
fn file(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let number = tables.len() as u16;
    let power = 15 - number.leading_zeros() as u16;
    let mut bytes = vec![0, 1, 0, 0];
    for value in [number, 16 << power, power, 16 * number - (16 << power)] {
        bytes.extend(value.to_be_bytes());
    }
    let mut place = 12 + 16 * tables.len();
    let mut head = None;
    for (tag, table) in tables {
        if *tag == b"head" {
            head = Some(place);
        }
        bytes.extend_from_slice(*tag);
        for value in [checksum(table), place as u32, table.len() as u32] {
            bytes.extend(value.to_be_bytes());
        }
        place += table.len().next_multiple_of(4);
    }
    for (_, table) in tables {
        bytes.extend_from_slice(table);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    if let Some(head) = head {
        let rest = WHOLE.wrapping_sub(checksum(&bytes));
        bytes[head + 8..head + 12].copy_from_slice(&rest.to_be_bytes());
    }
    bytes
}

pub fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

pub fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    u16_at(data, at).map(|value| value as i16)
}

pub fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}
