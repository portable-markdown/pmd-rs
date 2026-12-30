//! Makes a font of boxes, for the characters of a document that no font has.

use std::collections::BTreeSet;

use crate::cut::{cmap, runs};
use crate::file;

/// How many units the size of the font is. With so few, each step of an
/// outline is a number of one byte.
const EM: i16 = 200;
/// The side of the squares that a digit is made of. The space around a digit
/// is as wide.
const SQUARE: i16 = 12;
/// How thick the line around a box is, and how wide the space beside it.
const LINE: i16 = 8;
/// Where a box starts and ends, from the baseline.
const BOTTOM: i16 = -12;
const TOP: i16 = BOTTOM + 2 * LINE + 13 * SQUARE;

/// The squares of each digit: five rows of three, from the top.
const DIGITS: [[u8; 5]; 16] = [
    [0b111, 0b101, 0b101, 0b101, 0b111],
    [0b010, 0b110, 0b010, 0b010, 0b111],
    [0b111, 0b001, 0b111, 0b100, 0b111],
    [0b111, 0b001, 0b111, 0b001, 0b111],
    [0b101, 0b101, 0b111, 0b001, 0b001],
    [0b111, 0b100, 0b111, 0b001, 0b111],
    [0b111, 0b100, 0b111, 0b101, 0b111],
    [0b111, 0b001, 0b001, 0b001, 0b001],
    [0b111, 0b101, 0b111, 0b101, 0b111],
    [0b111, 0b101, 0b111, 0b001, 0b111],
    [0b111, 0b101, 0b111, 0b101, 0b101],
    [0b110, 0b101, 0b110, 0b101, 0b110],
    [0b111, 0b100, 0b100, 0b100, 0b111],
    [0b110, 0b101, 0b101, 0b101, 0b110],
    [0b111, 0b100, 0b110, 0b100, 0b111],
    [0b111, 0b100, 0b110, 0b100, 0b100],
];

/// The left, the bottom, the right and the top of a rectangle. A hole has its
/// left and its right the other way round, and so goes round the other way.
type Rectangle = [i16; 4];

/// What the boxes are made of.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// The line around a number of two rows, each of so many digits.
    Frame(i16),
    Digit(usize),
}

/// Makes a font file that has a glyph for each of `chars`: a box with the
/// number of the character in it, in hexadecimal digits. Two kinds have no
/// box: U+3000 is the space it is, and a character that is not to be seen
/// ([`is_hidden`]) takes no room. Gives `None` for more characters than a
/// font can have.
///
/// A program that shapes text keeps every glyph, and puts it beside the one
/// before. By itself it would put an accent on the letter before, and take
/// out a character that is not to be seen, with its place in the text.
pub fn boxes(chars: impl IntoIterator<Item = char>) -> Option<Vec<u8>> {
    let chars: BTreeSet<char> = chars.into_iter().collect();
    let boxed = chars.iter().filter(|ch| blank(**ch).is_none());
    let parts: BTreeSet<Part> = boxed.flat_map(|ch| parts(*ch)).map(|part| part.0).collect();

    // The glyphs are numbered as those of a font that is cut down are: the one
    // shown for a missing character, which has no outline here, then those of
    // the characters, and then what these are made of.
    let first = 1 + chars.len();
    let count = i32::from(u16::try_from(first + parts.len()).ok()?);
    let number = |part: Part| (first + parts.range(..part).count()) as i32;
    let mut glyphs = vec![(Vec::new(), EM, 0)];
    for &ch in &chars {
        glyphs.push(match blank(ch) {
            Some(width) => (Vec::new(), width, 0),
            None => (composed(ch, number), width(columns(ch)) + 2 * LINE, LINE),
        });
    }
    glyphs.extend(parts.iter().map(|part| match part {
        Part::Frame(columns) => (outline(&frame(*columns)), EM, LINE),
        Part::Digit(digit) => (outline(&squares(DIGITS[*digit])), EM, 0),
    }));

    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), Vec::new(), Vec::new());
    for (outline, advance, side) in glyphs {
        loca.extend((glyf.len() as u32).to_be_bytes());
        glyf.extend(outline);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        hmtx.extend(words([advance, side].map(i32::from)));
    }
    loca.extend((glyf.len() as u32).to_be_bytes());

    let glyph_of = (1..).zip(&chars).map(|(glyph, ch)| (u32::from(*ch), glyph));
    let shown = |ch: Option<&char>| ch.map_or(0, |ch| u32::from(*ch).min(0xFFFF) as i32);
    let (first_char, last_char) = (shown(chars.first()), shown(chars.last()));
    let last = first as i32 - 1;
    let [em, line, bottom, top] = [EM, LINE, BOTTOM, TOP].map(i32::from);
    // The measures of the built-in fonts, whose text the boxes stand in.
    let (ascent, descent) = (214, -59);

    // The tables in the order of their names.
    Some(file(&[
        // No glyph is an accent.
        (b"GDEF", words([1, 0, 12, 0, 0, 0, 2, 1, 0, last, 1])),
        // Nothing is moved.
        (b"GPOS", words([1, 0, 10, 12, 14, 0, 0, 0])),
        // Each glyph takes the place of itself, by the feature `ccmp`. A glyph
        // that has taken a place is kept, even that of a character that is
        // not to be seen.
        (
            b"GSUB",
            words([
                1, 0, 10, 30, 44, 1, 0x4446, 0x4C54, 8, 4, 0, 0, 0xFFFF, 1, 0, 1, 0x6363, 0x6D70,
                8, 0, 1, 0, 1, 4, 1, 0, 1, 8, 1, 6, 0, 2, 1, 0, last, 0,
            ]),
        ),
        (
            b"OS/2",
            words([
                4, em, 400, 5, 0, 130, 120, 0, 15, 130, 120, 0, 70, 10, 64, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 0, 0, 0, 0x4E4F, 0x4E45, 0x40, first_char, last_char, ascent, descent, 0,
                ascent, -descent, 0, 0, 0, 0, 107, 143, 0, 32, 1,
            ]),
        ),
        (b"cmap", cmap(&runs(glyph_of))),
        (b"glyf", glyf),
        (
            b"head",
            words([
                1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 3, em, 0, 0, 0, 0, 0, 0, 0, 0, 0, bottom, em,
                top, 0, 8, 2, 1, 0,
            ]),
        ),
        (
            b"hhea",
            words([
                1, 0, ascent, descent, 0, em, 0, 0, em, 1, 0, 0, 0, 0, 0, 0, 0, count,
            ]),
        ),
        (b"hmtx", hmtx),
        (b"loca", loca),
        // At most seven rectangles make a digit.
        (
            b"maxp",
            words([1, 0, count, 28, 7, 176, 44, 1, 0, 0, 0, 0, 0, 0, 7, 1]),
        ),
        (b"name", name()),
        (
            b"post",
            words([3, 0, 0, 0, -20, line + 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ]))
}

/// Whether a character is not to be seen where no font has it, such as one
/// that asks for another form of the character before it: the property
/// `Default_Ignorable_Code_Point` of Unicode.
pub fn is_hidden(ch: char) -> bool {
    matches!(
        ch,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'..='\u{1160}'
            | '\u{17b4}'..='\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e0fff}'
    )
}

/// What a message calls a character: the character itself, if it can be
/// seen, and its number.
pub fn named(ch: char) -> String {
    let number = format!("U+{:04X}", u32::from(ch));
    // The last two end a line.
    match ch.is_control() || is_hidden(ch) || matches!(ch, '\u{2028}' | '\u{2029}') {
        true => number,
        false => format!("`{ch}` ({number})"),
    }
}

/// How wide the glyph of a character is that has no box, if it is one.
fn blank(ch: char) -> Option<i16> {
    match ch {
        // The space as wide as a Chinese character.
        '\u{3000}' => Some(EM),
        ch => is_hidden(ch).then_some(0),
    }
}

/// How many digits a row of the number of a character has.
fn columns(ch: char) -> i16 {
    if ch > '\u{ffff}' { 3 } else { 2 }
}

/// How wide a box is with rows of so many digits.
fn width(columns: i16) -> i16 {
    2 * LINE + (4 * columns + 1) * SQUARE
}

/// What the box of a character is made of, each part with its place.
fn parts(ch: char) -> impl Iterator<Item = (Part, i16, i16)> {
    let columns = columns(ch);
    let digits = (0..2 * columns).map(move |place| {
        let digit = u32::from(ch) >> (4 * (2 * columns - 1 - place)) & 15;
        let row = if place < columns { 1 } else { 0 };
        let x = 2 * LINE + SQUARE + 4 * SQUARE * (place % columns);
        let y = BOTTOM + LINE + SQUARE + 6 * SQUARE * row;
        (Part::Digit(digit as usize), x, y)
    });
    [(Part::Frame(columns), 0, 0)].into_iter().chain(digits)
}

/// The two rectangles that the line around a box is between.
fn frame(columns: i16) -> [Rectangle; 2] {
    let right = LINE + width(columns);
    [
        [LINE, BOTTOM, right, TOP],
        [right - LINE, BOTTOM + LINE, 2 * LINE, TOP - LINE],
    ]
}

/// The rectangles that the squares of a digit are. Squares beside each other
/// are in one, and so are the same squares in rows below each other.
fn squares(rows: [u8; 5]) -> Vec<Rectangle> {
    let mut all: Vec<Rectangle> = Vec::new();
    for (row, squares) in (0..).zip(rows) {
        let top = SQUARE * (5 - row);
        let filled = |column: i16| (0..3).contains(&column) && squares >> (2 - column) & 1 == 1;
        for column in (0..3).filter(|&column| filled(column) && !filled(column - 1)) {
            let end = (column..3).find(|&column| !filled(column)).unwrap_or(3);
            let (left, right) = (SQUARE * column, SQUARE * end);
            let above = all
                .iter_mut()
                .find(|above| above[..3] == [left, top, right]);
            match above {
                Some(above) => above[1] -= SQUARE,
                None => all.push([left, top - SQUARE, right, top]),
            }
        }
    }
    all
}

/// The outline of a glyph that is made of rectangles.
fn outline(rectangles: &[Rectangle]) -> Vec<u8> {
    let points = rectangles.iter().flat_map(|&[left, bottom, right, top]| {
        [(left, bottom), (left, top), (right, top), (right, bottom)]
    });
    let (mut flags, mut across, mut up) = (Vec::new(), Vec::new(), Vec::new());
    let mut at = (0, 0);
    for (x, y) in points {
        let mut flag = 0x01;
        for (step, short, same, steps) in [
            (x - at.0, 0x02, 0x10, &mut across),
            (y - at.1, 0x04, 0x20, &mut up),
        ] {
            // Whether a step of one byte goes up or down is in the flag, and
            // so is that there is none.
            flag |= if step >= 0 { same } else { 0 };
            if step != 0 {
                flag |= short;
                steps.push(step.unsigned_abs() as u8);
            }
        }
        flags.push(flag);
        at = (x, y);
    }
    let sides = |side: usize| rectangles.iter().flat_map(move |r| [r[side], r[side + 2]]);
    let least = |side| sides(side).min().unwrap_or(0);
    let most = |side| sides(side).max().unwrap_or(0);
    let bounds = [least(0), least(1), most(0), most(1)];
    let ends = (1..=rectangles.len() as i32).map(|count| 4 * count - 1);
    let head = [rectangles.len() as i32]
        .into_iter()
        .chain(bounds.map(i32::from));
    // The last word says that there are no instructions.
    let mut bytes = words(head.chain(ends).chain([0]));
    bytes.extend([flags, across, up].concat());
    bytes
}

/// The outline of the box of a character, which is made of other glyphs.
fn composed(ch: char, number: impl Fn(Part) -> i32) -> Vec<u8> {
    let right = LINE + width(columns(ch));
    let mut bytes = words([-1, LINE, BOTTOM, right, TOP].map(i32::from));
    let mut parts = parts(ch).peekable();
    while let Some((part, x, y)) = parts.next() {
        // The place of each is two numbers of one byte. Others may follow.
        let flags = if parts.peek().is_some() { 0x22 } else { 0x02 };
        bytes.extend(words([flags, number(part)]));
        bytes.extend([x as i8, y as i8].map(|place| place as u8));
    }
    bytes
}

/// What the font is called: its family and its full name, and that it is the
/// regular one.
fn name() -> Vec<u8> {
    let texts: Vec<u8> = "MissingCharactersRegular"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let records = [(1, 34, 0), (2, 14, 34), (3, 34, 0), (4, 34, 0), (6, 34, 0)];
    let records = records
        .into_iter()
        .flat_map(|(id, length, place)| [3, 1, 0x409, id, length, place]);
    let mut table = words([0, 5, 66].into_iter().chain(records));
    table.extend(texts);
    table
}

/// Numbers of two bytes each.
fn words(values: impl IntoIterator<Item = i32>) -> Vec<u8> {
    let values = values.into_iter();
    values
        .flat_map(|value| (value as u16).to_be_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Outlines, Sfnt, WHOLE, checksum, i16_at, u16_at};

    /// The corners that an outline goes through, from corner to corner, once
    /// for each shape in it.
    fn corners(outline: &[u8]) -> Vec<Vec<(i16, i16)>> {
        let count = i16_at(outline, 0).unwrap() as usize;
        let ends = (0..count).map(|shape| u16_at(outline, 10 + 2 * shape).unwrap());
        let ends: Vec<usize> = ends.map(|end| usize::from(end) + 1).collect();
        let points = ends[count - 1];
        assert_eq!(u16_at(outline, 10 + 2 * count), Some(0), "instructions");
        let flags = &outline[12 + 2 * count..][..points];
        let mut steps = outline[12 + 2 * count + points..].iter();
        let mut axis = |short: u8, same: u8| {
            let mut at = 0;
            let places = flags.iter().map(|flag| {
                at += match (flag & short != 0, flag & same != 0) {
                    (true, up) => i16::from(*steps.next().unwrap()) * if up { 1 } else { -1 },
                    (false, true) => 0,
                    (false, false) => panic!("a step of two bytes"),
                };
                at
            });
            places.collect::<Vec<i16>>()
        };
        let (across, up) = (axis(0x02, 0x10), axis(0x04, 0x20));
        let points: Vec<(i16, i16)> = across.into_iter().zip(up).collect();
        let starts = [0].into_iter().chain(ends.iter().copied());
        let shapes = starts
            .zip(&ends)
            .map(|(start, end)| points[start..*end].to_vec());
        shapes.collect()
    }

    /// The outline of a glyph with the parts it is made of.
    fn shapes(font: &[u8], glyph: u16) -> Vec<Vec<(i16, i16)>> {
        let outlines = Outlines::read(&Sfnt { data: font }).unwrap();
        let outline = outlines.get(usize::from(glyph)).unwrap();
        if outline.is_empty() {
            return Vec::new();
        }
        if i16_at(outline, 0) != Some(-1) {
            return corners(outline);
        }
        let mut shapes = Vec::new();
        for at in crate::parts(outline).unwrap() {
            let part = outlines
                .get(usize::from(u16_at(outline, at).unwrap()))
                .unwrap();
            let (x, y) = (outline[at + 2] as i8, outline[at + 3] as i8);
            for mut shape in corners(part) {
                for corner in &mut shape {
                    corner.0 += i16::from(x);
                    corner.1 += i16::from(y);
                }
                shapes.push(shape);
            }
        }
        shapes
    }

    /// Whether a place is painted: whether the shapes go round it more often
    /// one way than the other.
    fn painted(shapes: &[Vec<(i16, i16)>], x: i16, y: i16) -> bool {
        let mut turns = 0;
        for shape in shapes {
            let next = shape.iter().cycle().skip(1);
            for (from, to) in shape.iter().zip(next) {
                // The sides are upright or level, and only the upright ones
                // to the right of the place count.
                if from.0 == to.0 && from.0 > x {
                    turns += i32::from(from.1 < y && y < to.1);
                    turns -= i32::from(to.1 < y && y < from.1);
                }
            }
        }
        turns != 0
    }

    /// What a box shows inside its line, square by square.
    fn picture(font: &[u8], ch: char) -> Vec<String> {
        let shapes = shapes(font, Sfnt { data: font }.glyph(ch).unwrap());
        let row = |row: i16| {
            let y = TOP - LINE - SQUARE * row - SQUARE / 2;
            let square = |column: i16| {
                let x = 2 * LINE + SQUARE * column + SQUARE / 2;
                if painted(&shapes, x, y) { '#' } else { '.' }
            };
            (0..4 * columns(ch) + 1).map(square).collect()
        };
        (0..13).map(row).collect()
    }

    fn advance(font: &[u8], ch: char) -> u16 {
        let font = Sfnt { data: font };
        let glyph = usize::from(font.glyph(ch).unwrap());
        u16_at(font.table(b"hmtx").unwrap(), 4 * glyph).unwrap()
    }

    #[test]
    fn a_box_shows_the_number_of_its_character() {
        let chars = ['\u{123}', '\u{4567}', '\u{89ab}', '\u{cdef}'];
        let font = boxes(chars).unwrap();
        let pictures = chars.map(|ch| picture(&font, ch));
        let rows: Vec<String> = (0..13)
            .map(|row| {
                pictures
                    .each_ref()
                    .map(|picture| picture[row].as_str())
                    .join(" ")
            })
            .collect();
        let expected = "
......... ......... ......... .........
.###..#.. .#.#.###. .###.###. .###.##..
.#.#.##.. .#.#.#... .#.#.#.#. .#...#.#.
.#.#..#.. .###.###. .###.###. .#...#.#.
.#.#..#.. ...#...#. .#.#...#. .#...#.#.
.###.###. ...#.###. .###.###. .###.##..
......... ......... ......... .........
.###.###. .###.###. .###.##.. .###.###.
...#...#. .#.....#. .#.#.#.#. .#...#...
.###.###. .###...#. .###.##.. .##..##..
.#.....#. .#.#...#. .#.#.#.#. .#...#...
.###.###. .###...#. .#.#.##.. .###.#...
......... ......... ......... .........";
        assert_eq!(rows.join("\n"), expected.trim_start());

        // A number of more than four digits has rows of three.
        let font = boxes(['\u{20bb7}']).unwrap();
        let expected = "
.............
.###.###.###.
.#.#...#.#.#.
.#.#.###.#.#.
.#.#.#...#.#.
.###.###.###.
.............
.##..##..###.
.#.#.#.#...#.
.##..##....#.
.#.#.#.#...#.
.##..##....#.
.............";
        let rows = picture(&font, '\u{20bb7}');
        assert_eq!(rows.join("\n"), expected.trim_start());
    }

    #[test]
    fn a_box_has_a_line_around_it() {
        let font = boxes(['\u{7f}', '\u{1f1e6}']).unwrap();
        for (ch, right) in [('\u{7f}', 132), ('\u{1f1e6}', 180)] {
            let shapes = shapes(&font, Sfnt { data: &font }.glyph(ch).unwrap());
            let (left, bottom, top) = (LINE, BOTTOM, TOP);
            for x in (left..right).step_by(5).map(|x| x + 1) {
                assert!(painted(&shapes, x, bottom + 1) && painted(&shapes, x, top - 1));
                assert!(!painted(&shapes, x, bottom - 1) && !painted(&shapes, x, top + 1));
            }
            for y in (bottom..top).step_by(5).map(|y| y + 1) {
                assert!(painted(&shapes, left + 1, y) && painted(&shapes, right - 1, y));
                assert!(!painted(&shapes, left - 1, y) && !painted(&shapes, right + 1, y));
            }
            assert_eq!(i32::from(advance(&font, ch)), i32::from(right + LINE));
        }
    }

    #[test]
    fn a_space_and_what_is_not_to_be_seen_have_no_box() {
        let font = boxes(['\u{3000}', '\u{fe01}', '\u{e0100}']).unwrap();
        let file = Sfnt { data: &font };
        for (ch, width) in [('\u{3000}', 200), ('\u{fe01}', 0), ('\u{e0100}', 0)] {
            assert!(shapes(&font, file.glyph(ch).unwrap()).is_empty());
            assert_eq!(advance(&font, ch), width);
        }
        // Nothing is in the file that no glyph is made of.
        assert_eq!(u16_at(file.table(b"maxp").unwrap(), 4), Some(4));
        assert_eq!(file.table(b"glyf"), Some(&[][..]));
    }

    #[test]
    fn a_font_of_boxes_is_a_whole_font_file() {
        let chars = "\u{1}\u{7f}\u{3000}\u{3042}\u{7d19}\u{fe01}\u{20bb7}";
        let font = boxes(chars.chars()).unwrap();
        assert_eq!(checksum(&font), WHOLE);
        let file = Sfnt { data: &font };
        let lengths = [
            (b"GDEF", 22),
            (b"GPOS", 16),
            (b"GSUB", 72),
            (b"OS/2", 96),
            (b"head", 54),
            (b"hhea", 36),
            (b"maxp", 32),
            (b"name", 114),
            (b"post", 32),
        ];
        for (tag, length) in lengths {
            assert_eq!(file.table(tag).unwrap().len(), length, "{tag:?}");
        }
        // The glyphs of the characters come first, in their order.
        for (glyph, ch) in (1..).zip(chars.chars().collect::<BTreeSet<_>>()) {
            assert_eq!(file.glyph(ch), Some(glyph));
        }
        assert_eq!(file.glyph('a'), None);
        // The digits that the numbers have, all but 5, 6, 8, A, C and E,
        // and two frames.
        let count = u16_at(file.table(b"maxp").unwrap(), 4);
        assert_eq!(count, Some(1 + 7 + 10 + 2));
        // The same characters in another order give the same file.
        assert_eq!(boxes(chars.chars().rev()), Some(font));
    }

    #[test]
    fn a_font_of_boxes_has_as_many_characters_as_a_font_can() {
        // So many that are not beside each other do not go into the table
        // that is for the characters up to U+FFFF.
        let chars = ('\u{4e00}'..='\u{9fff}').step_by(2);
        let font = boxes(chars.clone()).unwrap();
        let file = Sfnt { data: &font };
        for (glyph, ch) in (1..).zip(chars) {
            assert_eq!(file.glyph(ch), Some(glyph));
            assert_eq!(file.glyph(char::from_u32(u32::from(ch) + 1).unwrap()), None);
        }
        let from = |count: usize| ('\u{20000}'..).take(count);
        assert!(boxes(from(0xFFFF - 1 - 17)).is_some());
        assert!(boxes(from(0xFFFF - 17)).is_none());
    }

    #[test]
    fn a_message_names_a_character_that_cannot_be_seen_by_its_number() {
        assert_eq!(named('\u{7d19}'), "`\u{7d19}` (U+7D19)");
        assert_eq!(named('\u{1b}'), "U+001B");
        assert_eq!(named('\u{202e}'), "U+202E");
        assert_eq!(named('\u{2028}'), "U+2028");
        assert_eq!(named('\u{e0100}'), "U+E0100");
    }
}
