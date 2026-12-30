//! Makes a font file that has some characters of another, for a document
//! that embeds it for these.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use crate::{Outlines, Sfnt, file, u16_at};

/// The records of the `name` table that are kept: the notice of the
/// copyright, the names of the font, and its licence.
const NAMES: [u16; 9] = [0, 1, 2, 3, 4, 5, 6, 13, 14];

/// A run of characters whose glyphs have numbers in a row: the first and the
/// last character, and the number of the first.
pub(crate) type Run = (u32, u32, u16);

/// Makes a font file that has the characters `chars` of the font `data`, as
/// far as that font has them. Each keeps its outline and its width. What
/// depends on the characters beside it is left out: kerning, ligatures and
/// the place of a mark. Gives `None` for a font whose outlines are not in a
/// `glyf` table, and for one that cannot be read.
pub fn cut(data: &[u8], chars: impl IntoIterator<Item = char>) -> Option<Vec<u8>> {
    let sfnt = Sfnt { data };
    let outlines = Outlines::read(&sfnt)?;
    let (head, maxp) = (sfnt.table(b"head")?, sfnt.table(b"maxp")?);
    let (hhea, hmtx) = (sfnt.table(b"hhea")?, sfnt.table(b"hmtx")?);
    let mut glyphs = BTreeMap::new();
    for ch in chars {
        if let Some(glyph) = sfnt.glyph(ch) {
            glyphs.insert(u32::from(ch), usize::from(glyph));
        }
    }

    // The glyphs are numbered anew: first the one shown for a missing
    // character, then those of the characters in their order, and then the
    // ones that these are made of.
    let mut kept = Vec::new();
    let mut numbers = BTreeMap::new();
    let parts = outlines.with_parts(glyphs.values().copied())?;
    for glyph in [0].into_iter().chain(glyphs.values().copied()).chain(parts) {
        if let Entry::Vacant(number) = numbers.entry(glyph) {
            number.insert(u16::try_from(kept.len()).ok()?);
            kept.push(glyph);
        }
    }

    let (mut new_glyf, mut new_loca, mut new_hmtx) = (Vec::new(), Vec::new(), Vec::new());
    let long_records = usize::from(u16_at(hhea, 34)?);
    for &glyph in &kept {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let mut outline = outlines.get(glyph)?.to_vec();
        for at in crate::parts(&outline)? {
            let part = usize::from(u16_at(&outline, at)?);
            outline[at..at + 2].copy_from_slice(&numbers.get(&part)?.to_be_bytes());
        }
        new_glyf.extend(outline);
        new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
        // The glyphs after the last long record have its advance.
        let long = glyph.min(long_records.checked_sub(1)?);
        let side = match glyph < long_records {
            true => 4 * glyph + 2,
            false => 2 * (glyph + long_records),
        };
        for value in [u16_at(hmtx, 4 * long)?, u16_at(hmtx, side)?] {
            new_hmtx.extend(value.to_be_bytes());
        }
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());

    let count = (kept.len() as u16).to_be_bytes();
    let mut new_head = head.to_vec();
    new_head.get_mut(50..52)?.copy_from_slice(&[0, 1]);
    new_head[8..12].fill(0);
    let mut new_hhea = hhea.to_vec();
    new_hhea[34..36].copy_from_slice(&count);
    let mut new_maxp = maxp.to_vec();
    new_maxp[4..6].copy_from_slice(&count);

    let runs = runs(glyphs.iter().map(|(ch, glyph)| (*ch, numbers[glyph])));
    let mut os2 = sfnt.table(b"OS/2").map(<[u8]>::to_vec);
    if let (Some(range), Some(first), Some(last)) = (
        os2.as_mut().and_then(|os2| os2.get_mut(64..68)),
        runs.first(),
        runs.last(),
    ) {
        let shown = |ch: u32| ch.min(0xFFFF) as u16;
        range[..2].copy_from_slice(&shown(first.0).to_be_bytes());
        range[2..].copy_from_slice(&shown(last.1).to_be_bytes());
    }
    // Without the names of the glyphs.
    let mut post = sfnt
        .table(b"post")
        .and_then(|post| post.get(..32))
        .map(<[u8]>::to_vec);
    if let Some(post) = &mut post {
        post[..4].copy_from_slice(&[0, 3, 0, 0]);
    }

    // The tables in the order of their names.
    let tables: [(&[u8; 4], Option<Vec<u8>>); 10] = [
        (b"OS/2", os2),
        (b"cmap", Some(cmap(&runs))),
        (b"glyf", Some(new_glyf)),
        (b"head", Some(new_head)),
        (b"hhea", Some(new_hhea)),
        (b"hmtx", Some(new_hmtx)),
        (b"loca", Some(new_loca)),
        (b"maxp", Some(new_maxp)),
        (b"name", sfnt.table(b"name").and_then(names)),
        (b"post", post),
    ];
    let tables: Vec<(&[u8; 4], Vec<u8>)> = tables
        .into_iter()
        .filter_map(|(tag, table)| Some((tag, table?)))
        .collect();
    Some(file(&tables))
}

/// The runs of characters, which come in their order with the numbers of
/// their glyphs.
pub(crate) fn runs(glyphs: impl Iterator<Item = (u32, u16)>) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (ch, number) in glyphs {
        match runs.last_mut() {
            Some((start, end, first))
                if *end + 1 == ch && u32::from(*first) + (ch - *start) == u32::from(number) =>
            {
                *end = ch;
            }
            _ => runs.push((ch, ch, number)),
        }
    }
    runs
}

/// The table that gives each character its glyph: a subtable for the
/// characters up to U+FFFF, which every program reads, and one for all of
/// them if there are others, or if the first cannot hold so many runs.
pub(crate) fn cmap(runs: &[Run]) -> Vec<u8> {
    let bytes = |words: &[u16]| -> Vec<u8> {
        let words = words.iter();
        words.flat_map(|word| word.to_be_bytes()).collect()
    };
    let mut low: Vec<(u16, u16, u16)> = Vec::new();
    for &(start, end, first) in runs {
        // U+FFFF is no character. It ends the subtable.
        if let (Ok(start), Ok(end)) = (u16::try_from(start), u16::try_from(end))
            && end < 0xFFFF
        {
            low.push((start, end, first.wrapping_sub(start)));
        }
    }
    low.push((0xFFFF, 0xFFFF, 1));

    // The subtables, each with its encoding.
    let mut subtables: Vec<(u16, Vec<u8>)> = Vec::new();
    if low.len() < 0x1000 {
        let count = low.len() as u16;
        let power = 15 - count.leading_zeros() as u16;
        let mut segments = vec![4, 16 + 8 * count, 0];
        segments.extend([2 * count, 2 << power, power, 2 * count - (2 << power)]);
        segments.extend(low.iter().map(|(_, end, _)| *end));
        segments.push(0);
        segments.extend(low.iter().map(|(start, ..)| *start));
        segments.extend(low.iter().map(|(.., delta)| *delta));
        segments.extend(low.iter().map(|_| 0));
        subtables.push((1, bytes(&segments)));
    }
    if subtables.is_empty() || runs.iter().any(|(_, end, _)| *end > 0xFFFF) {
        let groups = runs
            .iter()
            .flat_map(|&(start, end, first)| [start, end, u32::from(first)]);
        let head = [16 + 12 * runs.len() as u32, 0, runs.len() as u32];
        let mut subtable = bytes(&[12, 0]);
        subtable.extend(head.into_iter().chain(groups).flat_map(u32::to_be_bytes));
        subtables.push((10, subtable));
    }

    let mut table = bytes(&[0, subtables.len() as u16]);
    let mut place = 4 + 8 * subtables.len() as u16;
    for (encoding, subtable) in &subtables {
        table.extend(bytes(&[3, *encoding, 0, place]));
        place = place.wrapping_add(subtable.len() as u16);
    }
    table.extend(subtables.into_iter().flat_map(|(_, subtable)| subtable));
    table
}

/// The `name` table without the records that say nothing of who made the
/// font, what it is called and how it may be used.
fn names(name: &[u8]) -> Option<Vec<u8>> {
    let texts = name.get(usize::from(u16_at(name, 4)?)..)?;
    let (all, _) = name.get(6..)?.as_chunks::<12>();
    let (mut records, mut kept) = (Vec::new(), Vec::new());
    for record in all.iter().take(usize::from(u16_at(name, 2)?)) {
        if NAMES.contains(&u16_at(record, 6)?) {
            let length = usize::from(u16_at(record, 8)?);
            let text = texts
                .get(usize::from(u16_at(record, 10)?)..)?
                .get(..length)?;
            records.extend_from_slice(&record[..10]);
            records.extend(u16::try_from(kept.len()).ok()?.to_be_bytes());
            kept.extend_from_slice(text);
        }
    }
    let mut table = Vec::new();
    for value in [0, records.len() / 12, 6 + records.len()] {
        table.extend((value as u16).to_be_bytes());
    }
    table.extend(records);
    table.extend(kept);
    Some(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{WHOLE, checksum, parts};

    /// The built-in fonts of the compiler.
    fn fonts() -> Vec<Vec<u8>> {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../pmd-compile/fonts");
        let files = std::fs::read_dir(folder).unwrap();
        let paths = files.map(|file| file.unwrap().path());
        let fonts = paths.filter(|path| path.extension().is_some_and(|name| name == "ttf"));
        fonts.map(|path| std::fs::read(path).unwrap()).collect()
    }

    /// What is drawn for a character, and its measures: the same in two
    /// files that number their glyphs in different ways.
    fn look(data: &[u8], ch: char) -> Option<(Vec<u8>, [u16; 2])> {
        fn drawn(outlines: &Outlines<'_>, glyph: usize) -> Vec<u8> {
            let mut outline = outlines.get(glyph).unwrap().to_vec();
            // An outline may be followed by bytes that fill a word.
            let end = outline.iter().rposition(|byte| *byte != 0);
            outline.truncate(end.map_or(0, |end| end + 1));
            for at in parts(&outline).unwrap() {
                let part = usize::from(u16_at(&outline, at).unwrap());
                outline[at..at + 2].fill(0);
                outline.extend(drawn(outlines, part));
            }
            outline
        }
        let sfnt = Sfnt { data };
        let glyph = usize::from(sfnt.glyph(ch)?);
        let (hhea, hmtx) = (sfnt.table(b"hhea")?, sfnt.table(b"hmtx")?);
        let long = usize::from(u16_at(hhea, 34)?);
        let side = match glyph < long {
            true => 4 * glyph + 2,
            false => 2 * (glyph + long),
        };
        let measures = [u16_at(hmtx, 4 * glyph.min(long - 1))?, u16_at(hmtx, side)?];
        Some((drawn(&Outlines::read(&sfnt)?, glyph), measures))
    }

    fn characters(data: &[u8]) -> Vec<char> {
        let has = |ch: &char| Sfnt { data }.glyph(*ch).is_some();
        (' '..='\u{ffff}').filter(has).collect()
    }

    #[test]
    fn a_character_keeps_its_outline_and_its_width() {
        let fonts = fonts();
        assert_eq!(fonts.len(), 5);
        let mut seed = 1_u32;
        for whole in &fonts {
            let all = characters(whole);
            assert!(all.len() > 200, "{} characters", all.len());
            for share in [1, 2, 3, 10, 100, 1000] {
                // About one character in `share`, and one that no font has.
                let mut chars = vec!['\u{1f984}'];
                for ch in &all {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    if (seed >> 16).is_multiple_of(share) {
                        chars.push(*ch);
                    }
                }
                let small = cut(whole, chars.iter().copied()).unwrap();
                assert!(small.len() < whole.len());
                for ch in &all {
                    let expected = chars.contains(ch).then(|| look(whole, *ch).unwrap());
                    assert_eq!(look(&small, *ch), expected, "{ch:?}");
                }
                assert!(Sfnt { data: &small }.glyph('\u{1f984}').is_none());
                assert_eq!(cut(&small, chars).unwrap(), small, "cut again");
            }
        }
    }

    #[test]
    fn a_smaller_file_is_a_whole_font_file() {
        for whole in fonts() {
            let small = cut(&whole, "Aé ß".chars()).unwrap();
            assert!(small.len() < 2500, "{} bytes", small.len());
            assert_eq!((checksum(&small), small.len() % 4), (WHOLE, 0));
            let sfnt = Sfnt { data: &small };
            let tables: Vec<&[u8]> = small[12..]
                .chunks(16)
                .map(|record| &record[..4])
                .take(10)
                .collect();
            assert!(tables.is_sorted());
            for tag in tables {
                assert!(sfnt.table(tag.try_into().unwrap()).is_some());
            }
            // The first and the last character that it says it has.
            let os2 = sfnt.table(b"OS/2").unwrap();
            assert_eq!((u16_at(os2, 64), u16_at(os2, 66)), (Some(0x20), Some(0xE9)));
            // Whose font it is, and how it may be used.
            let name = sfnt.table(b"name").unwrap();
            for text in [
                "The Noto Project Authors",
                "Noto S",
                "SIL Open Font License",
            ] {
                let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
                assert!(name.windows(text.len()).any(|part| part == text));
            }
        }
    }

    #[test]
    fn a_character_beyond_u_ffff_has_its_glyph() {
        // The font of the last test, told that it has other characters.
        let whole = &fonts()[0];
        let sfnt = Sfnt { data: whole };
        let runs = [(0x41, 0x43, 7), (0xFFFD, 0xFFFD, 3), (0x1F600, 0x1F610, 20)];
        let table = |tag: &'static [u8; 4]| (tag, sfnt.table(tag).unwrap().to_vec());
        let mut tables = vec![(b"cmap", cmap(&runs))];
        tables.extend([b"glyf", b"head", b"hhea", b"hmtx", b"loca", b"maxp"].map(table));
        let made = file(&tables);
        let glyph = |data: &[u8], ch| Sfnt { data }.glyph(ch);
        assert_eq!(glyph(&made, 'C'), Some(9));
        assert_eq!(glyph(&made, '\u{1f605}'), Some(25));
        assert_eq!(glyph(&made, '\u{1f611}'), None);

        let small = cut(&made, ['\u{1f605}', '\u{1f606}', 'B', '\u{fffd}']).unwrap();
        for ch in ['\u{1f605}', '\u{1f606}', 'B', '\u{fffd}'] {
            assert_eq!(look(&small, ch), look(&made, ch), "{ch:?}");
        }
        assert_eq!(
            ['A', '\u{1f604}', '\u{1f607}'].map(|ch| glyph(&small, ch)),
            [None; 3]
        );
        // A program that reads only the subtable for the characters up to
        // U+FFFF finds these there.
        let table = Sfnt { data: &small }.table(b"cmap").unwrap().to_vec();
        assert_eq!(u16_at(&table, 2), Some(2));
        let low = file(&[(
            b"cmap",
            [&[0, 0, 0, 1], &table[4..12], &table[12..]].concat(),
        )]);
        assert_eq!(glyph(&low, 'B'), Some(1));
        assert_eq!(glyph(&low, '\u{fffd}'), Some(2));
        assert_eq!(glyph(&low, '\u{1f605}'), None);
    }

    #[test]
    fn characters_in_many_runs_have_their_glyphs() {
        // Every second character, up to as many runs as the subtable for the
        // characters up to U+FFFF holds, and then one more.
        for (count, encoding) in [(0xFFE, 1), (0xFFF, 10)] {
            let runs: Vec<Run> = (0..count)
                .map(|run| (0x4E00 + 2 * run, 0x4E00 + 2 * run, 1 + run as u16))
                .collect();
            let table = cmap(&runs);
            assert_eq!(
                (u16_at(&table, 2), u16_at(&table, 6)),
                (Some(1), Some(encoding))
            );
            let made = file(&[(b"cmap", table)]);
            let glyph = |ch: u32| Sfnt { data: &made }.glyph(char::from_u32(ch).unwrap());
            for (ch, _, number) in runs {
                assert_eq!((glyph(ch), glyph(ch + 1)), (Some(number), None));
            }
        }
    }

    #[test]
    fn a_font_that_cannot_be_read_gives_nothing() {
        let whole = &fonts()[0];
        assert!(cut(&[], ['A']).is_none());
        assert!(cut(b"OTTO\0\0\0\0\0\0\0\0", ['A']).is_none());
        // A file that ends early: nothing, or a font without the part that
        // is missing. It never stops the program.
        for end in (0..whole.len()).step_by(61) {
            let small = cut(&whole[..end], ['A', 'é']);
            assert!(small.is_none_or(|small| small.len() < whole.len()));
        }
    }
}
