//! The layout section: section 10 of `LAYOUT.md`.
//!
//! The section records where layout put every word, box and image. This
//! module reads it and writes it. It does not lay anything out.

use std::borrow::Cow;
use std::fmt::Write;

use crate::ast::Raw;
use crate::check::is_language_tag;
use crate::error::Error;

/// The layout version whose records this module reads.
pub const LAYOUT_VERSION: u32 = 1;

/// A colour: red, green and blue.
pub type Rgb = [u8; 3];

/// A layout section, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recorded<'a> {
    /// The version of the layout rules that gave these pages.
    pub version: u32,
    /// The font asset of each face. A `font` record names a face by its
    /// place in this list, from zero.
    pub faces: Vec<Cow<'a, str>>,
    pub pages: Vec<RecordedPage<'a>>,
}

/// One page of a layout section. Lengths are in units, and places are
/// measured from the page's top left corner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedPage<'a> {
    /// Line of the page's record in the file.
    pub line: usize,
    pub width: i64,
    pub height: i64,
    /// The page's number as the document writes it.
    pub label: Cow<'a, str>,
    /// What is on the page, in painting order.
    pub records: Vec<Record<'a>>,
}

/// One record of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record<'a> {
    /// A filled rectangle.
    Rect {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        color: Rgb,
    },
    /// The font of the `text` and `field` records after it, up to the next
    /// `font` record or the end of the page.
    Font {
        face: usize,
        size: i64,
        color: Rgb,
        /// OpenType features and their values, in the order they apply.
        features: Vec<([u8; 4], u32)>,
    },
    /// Words on one baseline, each with the place of its left end.
    Text {
        baseline: i64,
        words: Vec<(i64, Cow<'a, str>)>,
    },
    /// An image asset, stretched to fill the rectangle.
    Image {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        asset: Cow<'a, str>,
    },
    /// The place of the element with this id.
    Anchor { x: i64, y: i64, id: Cow<'a, str> },
    /// Where a comment applies. `comment` counts the comments from zero.
    Comment {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        comment: usize,
    },
    /// The box of a form field, and for a choice the value it stands for.
    Field {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        name: Cow<'a, str>,
        value: Option<Cow<'a, str>>,
    },
    /// The place of a heading. `heading` counts the headings of the body
    /// from zero.
    Heading { x: i64, y: i64, heading: usize },
    /// The part of a link on one line, and what the link leads to.
    Link {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        target: Cow<'a, str>,
    },
    /// The block of the body that the `text`, `image`, `field` and `link`
    /// records after it are of, up to the next `block` or `marker` record
    /// or the end of the page: the block of text that starts on a line of
    /// the body, or with `cell` a cell of the table row on that line. Line
    /// 0 is no block.
    Block { line: usize, cell: Option<usize> },
    /// As `Block`, for the marker of the list item that starts on a line.
    Marker { line: usize },
    /// The language that an inline element gives the `text`, `image` and
    /// `field` records after it, up to the next `lang` record or the end of
    /// the page. With no tag, they are in the language of their block.
    Lang { tag: Option<&'a str> },
}

/// Writes a word: a space as `\s` and a backslash as `\\`.
fn write_word(out: &mut String, word: &str) {
    for ch in word.chars() {
        match ch {
            ' ' => out.push_str("\\s"),
            '\\' => out.push_str("\\\\"),
            ch => out.push(ch),
        }
    }
}

/// Reads a word. It holds whatever the text of the body can hold, control
/// characters too.
fn read_word(word: &str) -> Option<Cow<'_, str>> {
    if word.is_empty() {
        return None;
    }
    if !word.contains('\\') {
        return Some(Cow::Borrowed(word));
    }
    let mut read = String::with_capacity(word.len());
    let mut chars = word.chars();
    while let Some(ch) = chars.next() {
        read.push(match ch {
            '\\' => match chars.next()? {
                's' => ' ',
                '\\' => '\\',
                _ => return None,
            },
            ch => ch,
        });
    }
    Some(Cow::Owned(read))
}

/// Reads a whole number written in the one way the section allows.
fn number(word: &str) -> Option<i64> {
    let digits = word.strip_prefix('-').unwrap_or(word);
    let plain = !digits.is_empty()
        && digits.len() <= 15
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && word != "-0";
    if plain { word.parse().ok() } else { None }
}

fn count(word: &str) -> Option<usize> {
    number(word).and_then(|number| usize::try_from(number).ok())
}

fn color(word: &str) -> Option<Rgb> {
    let hex = |at: usize| u8::from_str_radix(word.get(at..at + 2)?, 16).ok();
    let lower = word.len() == 6
        && word
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if lower {
        Some([hex(0)?, hex(2)?, hex(4)?])
    } else {
        None
    }
}

fn feature(word: &str) -> Option<([u8; 4], u32)> {
    let (tag, value) = word.rsplit_once('=')?;
    let tag = read_word(tag)?;
    let tag: [u8; 4] = tag.as_bytes().try_into().ok()?;
    let printable = tag.iter().all(|byte| (0x20..0x7f).contains(byte));
    let value = u32::try_from(number(value)?).ok()?;
    printable.then_some((tag, value))
}

fn write_color(out: &mut String, color: Rgb) {
    let _ = write!(out, "{:02x}{:02x}{:02x}", color[0], color[1], color[2]);
}

impl<'a> Recorded<'a> {
    /// Reads a layout section.
    pub fn read(raw: &Raw<'a>) -> Result<Self, Error> {
        let mut recorded = Recorded {
            version: 0,
            faces: Vec::new(),
            pages: Vec::new(),
        };
        // Whether the page being read has a `font` record yet.
        let mut font = false;
        for (index, text) in raw.text.split('\n').enumerate() {
            let line = raw.line + 1 + index;
            let bad = |message: &str| {
                let message = format!("{message}: `{text}`");
                Error::new(line, "bad-layout", message)
            };
            let mut words = text.split(' ');
            let name = words.next().unwrap_or("");
            let rest: Vec<&str> = words.collect();
            if index == 0 {
                let version = match (name, rest.as_slice()) {
                    ("version", [version]) => number(version).filter(|&version| version >= 0),
                    _ => None,
                };
                let version =
                    version.ok_or_else(|| bad("the layout section starts with `version <n>`"))?;
                if version != i64::from(LAYOUT_VERSION) {
                    let message = format!("layout version {version} is not supported");
                    return Err(Error::new(line, "unsupported-layout", message));
                }
                recorded.version = LAYOUT_VERSION;
                continue;
            }
            if name == "face" {
                let asset = match rest.as_slice() {
                    [asset] if recorded.pages.is_empty() => read_word(asset),
                    _ => None,
                };
                let asset = asset.ok_or_else(|| bad("expected `face <asset>` before the pages"))?;
                recorded.faces.push(asset);
                continue;
            }
            if name == "page" {
                let page = match rest.as_slice() {
                    [width, height, label] => (|| {
                        Some(RecordedPage {
                            line,
                            width: number(width).filter(|&width| width > 0)?,
                            height: number(height).filter(|&height| height > 0)?,
                            label: read_word(label)?,
                            records: Vec::new(),
                        })
                    })(),
                    _ => None,
                };
                let page = page.ok_or_else(|| bad("expected `page <width> <height> <label>`"))?;
                recorded.pages.push(page);
                font = false;
                continue;
            }
            let faces = recorded.faces.len();
            let Some(page) = recorded.pages.last_mut() else {
                return Err(bad("expected a `face` or a `page` record"));
            };
            // The four numbers that most records start with.
            let boxed = |rest: &[&str]| -> Option<(i64, i64, i64, i64)> {
                let (width, height) = (number(rest.get(2)?)?, number(rest.get(3)?)?);
                let sized = width >= 0 && height >= 0;
                sized.then_some((number(rest[0])?, number(rest[1])?, width, height))
            };
            let record = match name {
                "rect" => (|| {
                    let (x, y, width, height) = boxed(&rest)?;
                    let color = color(rest.get(4).filter(|_| rest.len() == 5)?)?;
                    Some(Record::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    })
                })()
                .ok_or_else(|| bad("expected `rect <x> <y> <width> <height> <colour>`"))?,
                "font" => {
                    let record = (|| {
                        Some(Record::Font {
                            face: count(rest.first()?).filter(|&face| face < faces)?,
                            size: number(rest.get(1)?).filter(|&size| size >= 0)?,
                            color: color(rest.get(2)?)?,
                            features: rest[3..]
                                .iter()
                                .map(|word| feature(word))
                                .collect::<Option<_>>()?,
                        })
                    })();
                    font = true;
                    record.ok_or_else(|| {
                        bad("expected `font <face> <size> <colour>` and features as `tag=value`")
                    })?
                }
                "text" => (|| {
                    let baseline = number(rest.first()?)?;
                    let pairs = rest[1..].chunks(2);
                    let words: Option<Vec<_>> = pairs
                        .map(|pair| Some((number(pair[0])?, read_word(pair.get(1)?)?)))
                        .collect();
                    let words = words.filter(|words| font && !words.is_empty())?;
                    Some(Record::Text { baseline, words })
                })()
                .ok_or_else(|| {
                    bad("expected `text <baseline>` and pairs of `<x> <word>`, after a `font`")
                })?,
                "image" => (|| {
                    let (x, y, width, height) = boxed(&rest)?;
                    let asset = read_word(rest.get(4).filter(|_| rest.len() == 5)?)?;
                    Some(Record::Image {
                        x,
                        y,
                        width,
                        height,
                        asset,
                    })
                })()
                .ok_or_else(|| bad("expected `image <x> <y> <width> <height> <asset>`"))?,
                "anchor" => (|| {
                    let [x, y, id] = rest.as_slice() else {
                        return None;
                    };
                    Some(Record::Anchor {
                        x: number(x)?,
                        y: number(y)?,
                        id: read_word(id)?,
                    })
                })()
                .ok_or_else(|| bad("expected `anchor <x> <y> <id>`"))?,
                "comment" => (|| {
                    let (x, y, width, height) = boxed(&rest)?;
                    let comment = count(rest.get(4).filter(|_| rest.len() == 5)?)?;
                    Some(Record::Comment {
                        x,
                        y,
                        width,
                        height,
                        comment,
                    })
                })()
                .ok_or_else(|| bad("expected `comment <x> <y> <width> <height> <number>`"))?,
                "field" => (|| {
                    let (x, y, width, height) = boxed(&rest)?;
                    let value = match rest.len() {
                        5 if font => None,
                        6 if font => Some(read_word(rest[5])?),
                        _ => return None,
                    };
                    Some(Record::Field {
                        x,
                        y,
                        width,
                        height,
                        name: read_word(rest[4])?,
                        value,
                    })
                })()
                .ok_or_else(|| {
                    bad("expected `field <x> <y> <width> <height> <name> [<value>]`, after a `font`")
                })?,
                "heading" => (|| {
                    let [x, y, heading] = rest.as_slice() else {
                        return None;
                    };
                    Some(Record::Heading {
                        x: number(x)?,
                        y: number(y)?,
                        heading: count(heading)?,
                    })
                })()
                .ok_or_else(|| bad("expected `heading <x> <y> <number>`"))?,
                "block" => (|| {
                    let line = count(rest.first()?)?;
                    let cell = match rest.len() {
                        1 => None,
                        2 if line > 0 => Some(count(rest[1])?),
                        _ => return None,
                    };
                    Some(Record::Block { line, cell })
                })()
                .ok_or_else(|| bad("expected `block <line>`, `block <line> <cell>` or `block 0`"))?,
                "marker" => (|| {
                    let line = count(rest.first().filter(|_| rest.len() == 1)?)?;
                    (line > 0).then_some(Record::Marker { line })
                })()
                .ok_or_else(|| bad("expected `marker <line>`"))?,
                "lang" => match rest.as_slice() {
                    [] => Record::Lang { tag: None },
                    [tag] if is_language_tag(tag) => Record::Lang { tag: Some(tag) },
                    _ => return Err(bad("expected `lang` or `lang <language tag>`")),
                },
                "link" => (|| {
                    let (x, y, width, height) = boxed(&rest)?;
                    let target = read_word(rest.get(4).filter(|_| rest.len() == 5)?)?;
                    // A link to such a target has no place: section 6.10.
                    if target.contains(|ch: char| ch.is_control()) {
                        return None;
                    }
                    Some(Record::Link {
                        x,
                        y,
                        width,
                        height,
                        target,
                    })
                })()
                .ok_or_else(|| bad("expected `link <x> <y> <width> <height> <target>`"))?,
                _ => return Err(bad("this is not a record of the layout section")),
            };
            page.records.push(record);
        }
        if recorded.pages.is_empty() {
            let message = "the layout section has no page";
            return Err(Error::new(raw.line, "bad-layout", message));
        }
        Ok(recorded)
    }

    /// Writes the section's text, without the marker line and with no line
    /// break after the last record.
    pub fn write(&self) -> String {
        let mut out = format!("version {}", self.version);
        for face in &self.faces {
            out.push_str("\nface ");
            write_word(&mut out, face);
        }
        for page in &self.pages {
            let _ = write!(out, "\npage {} {} ", page.width, page.height);
            write_word(&mut out, &page.label);
            for record in &page.records {
                out.push('\n');
                match record {
                    Record::Rect {
                        x,
                        y,
                        width,
                        height,
                        color,
                    } => {
                        let _ = write!(out, "rect {x} {y} {width} {height} ");
                        write_color(&mut out, *color);
                    }
                    Record::Font {
                        face,
                        size,
                        color,
                        features,
                    } => {
                        let _ = write!(out, "font {face} {size} ");
                        write_color(&mut out, *color);
                        for (tag, value) in features {
                            out.push(' ');
                            write_word(&mut out, &String::from_utf8_lossy(tag));
                            let _ = write!(out, "={value}");
                        }
                    }
                    Record::Text { baseline, words } => {
                        let _ = write!(out, "text {baseline}");
                        for (x, word) in words {
                            let _ = write!(out, " {x} ");
                            write_word(&mut out, word);
                        }
                    }
                    Record::Image {
                        x,
                        y,
                        width,
                        height,
                        asset,
                    } => {
                        let _ = write!(out, "image {x} {y} {width} {height} ");
                        write_word(&mut out, asset);
                    }
                    Record::Anchor { x, y, id } => {
                        let _ = write!(out, "anchor {x} {y} ");
                        write_word(&mut out, id);
                    }
                    Record::Comment {
                        x,
                        y,
                        width,
                        height,
                        comment,
                    } => {
                        let _ = write!(out, "comment {x} {y} {width} {height} {comment}");
                    }
                    Record::Field {
                        x,
                        y,
                        width,
                        height,
                        name,
                        value,
                    } => {
                        let _ = write!(out, "field {x} {y} {width} {height} ");
                        write_word(&mut out, name);
                        if let Some(value) = value {
                            out.push(' ');
                            write_word(&mut out, value);
                        }
                    }
                    Record::Heading { x, y, heading } => {
                        let _ = write!(out, "heading {x} {y} {heading}");
                    }
                    Record::Block { line, cell: None } => {
                        let _ = write!(out, "block {line}");
                    }
                    Record::Block {
                        line,
                        cell: Some(cell),
                    } => {
                        let _ = write!(out, "block {line} {cell}");
                    }
                    Record::Marker { line } => {
                        let _ = write!(out, "marker {line}");
                    }
                    Record::Lang { tag: None } => out.push_str("lang"),
                    Record::Lang { tag: Some(tag) } => {
                        let _ = write!(out, "lang {tag}");
                    }
                    Record::Link {
                        x,
                        y,
                        width,
                        height,
                        target,
                    } => {
                        let _ = write!(out, "link {x} {y} {width} {height} ");
                        write_word(&mut out, target);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECTION: &str = "version 1\nface serif\nface serif\\sbold\npage 595276 841890 iv\n\
        rect 70866 -500 453544 1000 00ff7f\nanchor 70866 70866 top\n\
        font 1 20000 000000\ntext 90626 70866 Invoice 150846 2026-0412\n\
        font 0 11000 1a4f8b tnum=1 liga=0 s\\s01=2\ntext 118834 70866 a\\sb 80000 c:\\\\d\n\
        image 0 0 40000 20000 chart\ncomment 1 2 0 0 3\n\
        field 1 2 3 4 full-name\nfield 1 2 3 4 size extra\\slarge\n\
        link 5 6 7 8 #top\nlink 5 6 7 8 https://example.org/a\\sb\n\
        heading 70866 70866 0\n\
        block 12\nblock 14 2\nmarker 9\nblock 0\n\
        lang pt-BR\nlang\n\
        page 595276 841890 v";

    fn read(text: &str) -> Result<Recorded<'_>, Error> {
        Recorded::read(&Raw { line: 20, text })
    }

    #[test]
    fn a_section_is_read_and_written_back_byte_for_byte() {
        let recorded = read(SECTION).unwrap();
        assert_eq!(recorded.version, 1);
        assert_eq!(recorded.faces, ["serif", "serif bold"]);
        assert_eq!(recorded.pages.len(), 2);
        let page = &recorded.pages[0];
        assert_eq!((page.line, page.width, page.height), (24, 595276, 841890));
        assert_eq!(page.label, "iv");
        assert_eq!(page.records.len(), 19);
        assert_eq!(
            page.records[4],
            Record::Font {
                face: 0,
                size: 11000,
                color: [0x1a, 0x4f, 0x8b],
                features: vec![(*b"tnum", 1), (*b"liga", 0), (*b"s 01", 2)],
            }
        );
        assert_eq!(
            page.records[5],
            Record::Text {
                baseline: 118834,
                words: vec![(70866, "a b".into()), (80000, "c:\\d".into())],
            }
        );
        assert!(matches!(
            &page.records[9],
            Record::Field { value: Some(value), .. } if value == "extra large"
        ));
        assert!(matches!(
            &page.records[11],
            Record::Link { target, width: 7, .. } if target == "https://example.org/a b"
        ));
        let heading = Record::Heading {
            x: 70866,
            y: 70866,
            heading: 0,
        };
        assert_eq!(page.records[12], heading);
        let block = |line, cell| Record::Block { line, cell };
        assert_eq!(page.records[13..15], [block(12, None), block(14, Some(2))]);
        assert_eq!(
            page.records[15..17],
            [Record::Marker { line: 9 }, block(0, None)]
        );
        let lang = |tag| Record::Lang { tag };
        assert_eq!(page.records[17..], [lang(Some("pt-BR")), lang(None)]);
        assert!(recorded.pages[1].records.is_empty());
        assert_eq!(recorded.write(), SECTION);
    }

    #[test]
    fn a_record_has_one_way_of_being_written() {
        let page = "version 1\nface f\npage 10 10 1\n";
        for (records, line) in [
            ("", 21),
            ("version 1", 20),
            ("version -1\npage 10 10 1", 21),
            ("version 01\npage 10 10 1", 21),
            ("version 1234567890123456\npage 10 10 1", 21),
            ("version 1\nrect 0 0 1 1 000000", 22),
            ("version 1\npage 10 10 1\nface f", 23),
            ("version 1\npage 10 10", 22),
            ("version 1\npage 0 10 1", 22),
            ("version 1\npage 10 10 1\n", 23),
        ] {
            let error = read(records).unwrap_err();
            assert_eq!(
                (error.code, error.line),
                ("bad-layout", line),
                "{records:?}"
            );
        }
        // A number has at most 15 digits, and so has a version.
        for version in ["0", "2", "4294967296", "123456789012345"] {
            let error = read(&format!("version {version}\npage 10 10 1")).unwrap_err();
            assert_eq!((error.code, error.line), ("unsupported-layout", 21));
        }
        for record in [
            "rect 0 0 1 1 FFFFFF",
            "rect 0 0 1 1 fff",
            "rect 0 0 -1 1 000000",
            "rect 0 0 1 1 000000 ",
            "rect 0  0 1 1 000000",
            "rect 00 0 1 1 000000",
            "rect -0 0 1 1 000000",
            "rect +1 0 1 1 000000",
            "rect 0 0 1 1",
            "text 5 0 word",
            "font 1 1000 000000\ntext 5 0 word",
            "font 0 -1 000000",
            "font 0 1000 000000 liga\ntext 5 0 word",
            "font 0 1000 000000 ligature=1",
            "font 0 1000 000000\ntext 5",
            "font 0 1000 000000\ntext 5 0",
            "font 0 1000 000000\ntext 5 0 a 1",
            "font 0 1000 000000\ntext 5 0 a\\x",
            "font 0 1000 000000\ntext 5 0 a\\",
            "image 0 0 1 1",
            "anchor 0 0",
            "anchor 0 0 a b",
            "comment 0 0 0 0 -1",
            "field 0 0 1 1",
            "field 0 0 1 1 a",
            "field 0 0 1 1 a b c",
            "heading 0 0",
            "heading 0 0 -1",
            "heading 0 0 01",
            "block",
            "block 01",
            "block 0 1",
            "block 3 1 2",
            "block -3",
            "marker 0",
            "marker 3 1",
            "lang ",
            "lang x",
            "lang fr fr",
            "lang fr_FR",
            "link 0 0 1 1",
            "link 0 0 1 1 #a b",
            "link 0 0 1 -1 #a",
            "glyph 0 0",
        ] {
            let text = format!("{page}{record}");
            let error = read(&text).unwrap_err();
            assert_eq!(error.code, "bad-layout", "{record}");
        }
        // Text may be of no size, as `font-size: 0` makes it.
        let text = format!("{page}font 0 0 000000\ntext 5 0 word");
        assert_eq!(read(&text).unwrap().write(), text);
        // The font is forgotten at each page.
        let text = format!("{page}font 0 1000 000000\ntext 5 0 a\npage 10 10 2\ntext 5 0 a");
        assert_eq!(read(&text).unwrap_err().line, 27);
    }

    #[test]
    fn a_word_holds_control_characters_as_the_body_does() {
        let page = "version 1\nface f\npage 10 10 1\nfont 0 1000 000000\n";
        for word in ["\u{1}", "a\u{1b}[31mb", "a\tb", "\0", "\u{85}"] {
            let text = format!("{page}text 5 0 {word}\nfield 0 0 1 1 lunch {word}");
            let recorded = read(&text).unwrap();
            assert!(matches!(
                &recorded.pages[0].records[1..],
                [Record::Text { words, .. }, Record::Field { value: Some(value), .. }]
                    if words[0].1 == word && value == word
            ));
            assert_eq!(recorded.write(), text);
        }
        // A link to such a target has no place, so no record is of one.
        for target in ["java\tscript:a", "#a\u{1}", "\u{7f}"] {
            let error = read(&format!("{page}link 0 0 1 1 {target}")).unwrap_err();
            assert_eq!((error.code, error.line), ("bad-layout", 25), "{target:?}");
        }
    }
}
