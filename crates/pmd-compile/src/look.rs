//! The style section of a compiled file, and the fonts it names.

use std::collections::BTreeSet;

use pmd_font::{Sfnt, boxes, cut};
use pmd_parser::{Block, BlockKind, Inline, hidden_message};

use crate::compile::{Asset, Assets, Kind, Origin, Sources};
use crate::hidden;

/// A built-in font file.
struct Font {
    id: &'static str,
    family: &'static str,
    file: &'static [u8],
}

macro_rules! font {
    ($id:literal, $family:literal, $file:literal) => {
        Font {
            id: $id,
            family: $family,
            file: include_bytes!(concat!("../fonts/", $file)),
        }
    };
}

/// The faces that text is set in, by their places in the lists below.
const REGULAR: usize = 0;
const ITALIC: usize = 1;
const BOLD: usize = 2;
const BOLD_ITALIC: usize = 3;
const CODE: usize = 4;

/// The weight and the style of the faces of the text.
const LOOKS: [(u16, &str); CODE] = [
    (400, "normal"),
    (400, "italic"),
    (700, "normal"),
    (700, "italic"),
];

/// The font of each face, cut down to Latin text. A file has those that its
/// text needs, with all of their characters: it can be edited.
static FACES: [Font; 5] = [
    font!("serif-regular", "Noto Serif", "serif-regular.ttf"),
    font!("serif-italic", "Noto Serif", "serif-italic.ttf"),
    font!("serif-bold", "Noto Serif", "serif-bold.ttf"),
    font!("serif-bold-italic", "Noto Serif", "serif-bold-italic.ttf"),
    font!("mono-regular", "Noto Sans Mono", "mono-regular.ttf"),
];

/// The whole fonts that other characters come from: first that of each face,
/// and then those for every face. A file has only the characters of them that
/// it uses. The last has no file, and is made for the characters that none of
/// the others has.
static RESERVE: [Font; 10] = [
    font!(
        "serif-regular-extra",
        "Noto Serif Extra",
        "whole/NotoSerif-Regular.ttf"
    ),
    font!(
        "serif-italic-extra",
        "Noto Serif Extra",
        "whole/NotoSerif-Italic.ttf"
    ),
    font!(
        "serif-bold-extra",
        "Noto Serif Extra",
        "whole/NotoSerif-Bold.ttf"
    ),
    font!(
        "serif-bold-italic-extra",
        "Noto Serif Extra",
        "whole/NotoSerif-BoldItalic.ttf"
    ),
    font!(
        "mono-regular-extra",
        "Noto Sans Mono Extra",
        "whole/NotoSansMono-Regular.ttf"
    ),
    font!("math", "Noto Sans Math", "whole/NotoSansMath-Regular.ttf"),
    font!(
        "symbols-2",
        "Noto Sans Symbols 2",
        "whole/NotoSansSymbols2-Regular.ttf"
    ),
    font!(
        "symbols",
        "Noto Sans Symbols",
        "whole/NotoSansSymbols-Regular.ttf"
    ),
    font!("emoji", "Noto Emoji", "whole/NotoEmoji-Regular.ttf"),
    Font {
        id: "missing-characters",
        family: "Missing Characters",
        file: &[],
    },
];
const MATH: usize = 5;
const SYMBOLS_2: usize = 6;
const SYMBOLS: usize = 7;
const EMOJI: usize = 8;
const BOXES: usize = 9;

/// Whose font each of the reserve is, if it is not of the project of the
/// faces.
const NOTICES: [(usize, &str); 4] = [
    (MATH, "Copyright 2022 Google LLC. All Rights Reserved."),
    (
        SYMBOLS_2,
        "Copyright 2022 The Noto Project Authors (https://github.com/notofonts/symbols).",
    ),
    (
        SYMBOLS,
        "Copyright 2022 The Noto Project Authors (https://github.com/notofonts/symbols).",
    ),
    (EMOJI, "Copyright 2013-2026 Google LLC."),
];

const PAGE_RULE: &str = r##"@page { @bottom-center { content: counter(page) " / " counter(pages); font-size: 9pt; color: #666; } }"##;

const RULES: &str = r##"h2 { border-bottom: 0.5pt solid #999; padding-bottom: 2pt; }
blockquote { color: #444; border-inline-start: 2pt solid #bbb; padding-inline-start: 10pt; margin-inline-start: 0; }
note { border-inline-start: 2pt solid #2e6e5a; padding: 6pt 10pt; background-color: #eef5f2; }
note.warning, note.caution { border-inline-start: 2pt solid #a4372d; background-color: #f8eeec; }
footnote { font-size: 0.9em; }
a { color: #1a4f8b; }
th { border-bottom: 0.75pt solid #333; }
td { border-bottom: 0.5pt solid #ccc; }"##;

/// The character that asks for the one before it as an emoji.
const AS_EMOJI: char = '\u{fe0f}';

/// Whether a character is shown as an emoji unless something else is asked
/// for: the property `Emoji_Presentation` of Unicode up to U+FFFF, and every
/// picture after it. So are the characters that join emoji or change them.
fn is_emoji(ch: char) -> bool {
    matches!(
        ch,
        '\u{231a}'..='\u{231b}'
            | '\u{23e9}'..='\u{23ec}'
            | '\u{23f0}'
            | '\u{23f3}'
            | '\u{25fd}'..='\u{25fe}'
            | '\u{2614}'..='\u{2615}'
            | '\u{2648}'..='\u{2653}'
            | '\u{267f}'
            | '\u{2693}'
            | '\u{26a1}'
            | '\u{26aa}'..='\u{26ab}'
            | '\u{26bd}'..='\u{26be}'
            | '\u{26c4}'..='\u{26c5}'
            | '\u{26ce}'
            | '\u{26d4}'
            | '\u{26ea}'
            | '\u{26f2}'..='\u{26f3}'
            | '\u{26f5}'
            | '\u{26fa}'
            | '\u{26fd}'
            | '\u{2705}'
            | '\u{270a}'..='\u{270b}'
            | '\u{2728}'
            | '\u{274c}'
            | '\u{274e}'
            | '\u{2753}'..='\u{2755}'
            | '\u{2757}'
            | '\u{2795}'..='\u{2797}'
            | '\u{27b0}'
            | '\u{27bf}'
            | '\u{2b1b}'..='\u{2b1c}'
            | '\u{2b50}'
            | '\u{2b55}'
            | '\u{1f000}'..
            | '\u{200d}'
            | '\u{20e3}'
            | AS_EMOJI
    )
}

/// Whether a character stays without a glyph though a font may have one, for
/// the layout to refuse it: it turns the direction of the text, or means what
/// its user wants it to.
fn is_refused(ch: char) -> bool {
    matches!(
        ch,
        '\u{61c}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{e000}'..='\u{f8ff}'
            | '\u{f0000}'..
    )
}

/// Gives each text of the blocks to `give`, with the line that its block or
/// table row starts on and the face it is set in.
pub(crate) fn texts<'a>(blocks: &'a [Block], give: &mut impl FnMut(usize, usize, &'a str)) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { content, .. } => line_texts(content, block.line, true, give),
            BlockKind::Paragraph(content) => line_texts(content, block.line, false, give),
            BlockKind::Code { text, .. } => give(block.line, CODE, text),
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                texts(children, give);
            }
            BlockKind::List { items, .. } => items.iter().for_each(|item| texts(item, give)),
            BlockKind::Table { head, rows, .. } => {
                for (rows, bold) in [(head, true), (rows, false)] {
                    for row in rows {
                        for cell in &row.cells {
                            line_texts(&cell.content, row.line, bold, give);
                        }
                    }
                }
            }
            BlockKind::Rule | BlockKind::Html(_) => {}
        }
    }
}

/// The same for the inlines of a block or a cell. An empty text in the face
/// that measures its lines comes first, since all of its text may be in
/// other faces.
fn line_texts<'a>(
    content: &'a [Inline],
    line: usize,
    bold: bool,
    give: &mut impl FnMut(usize, usize, &'a str),
) {
    if !content.is_empty() {
        give(line, if bold { BOLD } else { REGULAR }, "");
    }
    inline_texts(content, line, bold, false, give);
}

fn inline_texts<'a>(
    inlines: &'a [Inline],
    line: usize,
    bold: bool,
    italic: bool,
    give: &mut impl FnMut(usize, usize, &'a str),
) {
    let face = match (bold, italic) {
        (false, false) => REGULAR,
        (false, true) => ITALIC,
        (true, false) => BOLD,
        (true, true) => BOLD_ITALIC,
    };
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Html(text) => give(line, face, text),
            Inline::Code(text) => give(line, CODE, text),
            Inline::Emph(content) => inline_texts(content, line, bold, true, give),
            Inline::Strong(content) => inline_texts(content, line, true, italic, give),
            Inline::Strike(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => inline_texts(content, line, bold, italic, give),
            Inline::Image { .. } | Inline::SoftBreak | Inline::HardBreak => {}
        }
    }
}

/// The faces that the text of a document is set in, and those that its lines
/// are measured by: a line is as high as the face of its block says, though
/// all of its text is in other faces.
#[derive(Default)]
struct Needs {
    faces: [bool; 5],
    /// The characters set in each face, but for those of ASCII that every
    /// face has.
    chars: [BTreeSet<char>; 5],
    /// The characters that are asked for as emoji.
    emoji: BTreeSet<char>,
}

impl Needs {
    fn text(&mut self, face: usize, text: &str) {
        self.faces[face] = true;
        let in_every_face = |ch: char| matches!(ch, ' '..='~' | '\t' | '\n');
        if text.bytes().all(|byte| in_every_face(char::from(byte))) {
            return;
        }
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if !in_every_face(ch) {
                self.chars[face].insert(ch);
                if chars.peek() == Some(&AS_EMOJI) {
                    self.emoji.insert(ch);
                }
            }
        }
    }

    /// The font of the reserve that a character comes from which the font of
    /// the face lacks. The last to be asked is the font of code for the text,
    /// and that of the text for code. A character that none has is in a box,
    /// and so is every control character.
    fn reserve(&self, face: usize, ch: char) -> Option<usize> {
        if is_refused(ch) {
            return None;
        }
        if ch.is_control() {
            return Some(BOXES);
        }
        let first = (is_emoji(ch) || self.emoji.contains(&ch)).then_some(EMOJI);
        let last = if face == CODE { REGULAR } else { CODE };
        let others = [face, MATH, SYMBOLS_2, SYMBOLS, EMOJI, last];
        let mut fonts = first.into_iter().chain(others);
        fonts.find(|font| has(&RESERVE[*font], ch)).or(Some(BOXES))
    }
}

fn has(font: &Font, ch: char) -> bool {
    Sfnt { data: font.file }.glyph(ch).is_some()
}

/// What a document takes from a font of the reserve.
#[derive(Default)]
struct Taken {
    chars: BTreeSet<char>,
    by_text: bool,
    by_code: bool,
}

/// The built-in style for `blocks`, whose fonts are added to `assets`: the
/// faces that the text of the blocks is set in and no others, and what the
/// text uses that they lack. With it come the characters that no built-in
/// font has.
pub(crate) fn built_in(blocks: &[Block], assets: &mut Assets) -> (String, BTreeSet<char>) {
    let mut needs = Needs::default();
    needs.faces[REGULAR] = true;
    texts(blocks, &mut |_, face, text| needs.text(face, text));
    let mut taken: [Taken; 10] = Default::default();
    for (face, chars) in needs.chars.iter().enumerate() {
        for &ch in chars.iter().filter(|ch| !has(&FACES[face], **ch)) {
            if let Some(font) = needs.reserve(face, ch) {
                taken[font].chars.insert(ch);
                taken[font].by_text |= face != CODE;
                taken[font].by_code |= face == CODE;
            }
        }
    }

    let mut style = credit(&taken);
    let mut embed = |font: &Font, file: Vec<u8>, looks: &[(u16, &str)]| {
        let id = assets.id(font.id);
        for (weight, slant) in looks {
            style.push_str(&format!(
                "\n@font-face {{ font-family: \"{}\"; src: url(asset:{id}); font-weight: {weight}; font-style: {slant}; }}",
                font.family
            ));
        }
        assets.list.push(Asset {
            id,
            media_type: "font/ttf",
            data: Err(file),
        });
    };
    for (face, font) in FACES
        .iter()
        .enumerate()
        .filter(|(face, _)| needs.faces[*face])
    {
        // Code is in the one face of its font, whatever is around it.
        let look = LOOKS.get(face).unwrap_or(&LOOKS[REGULAR]);
        embed(font, font.file.to_vec(), &[*look]);
    }
    for (index, (font, taken)) in RESERVE.iter().zip(&taken).enumerate() {
        if taken.chars.is_empty() {
            continue;
        }
        // The first are each for a face. The others are for every face of
        // the text, in the one weight they have.
        let looks: Vec<(u16, &str)> = (0..CODE)
            .filter(|&face| match index {
                ..CODE => face == index,
                _ => face == REGULAR || taken.by_text && needs.faces[face],
            })
            .map(|face| LOOKS[face])
            .collect();
        let chars = taken.chars.iter().copied();
        let file = match index {
            BOXES => boxes(chars),
            _ => cut(font.file, chars),
        };
        if let Some(file) = file {
            embed(font, file, &looks);
        }
    }

    // The families in the order that the characters were looked for.
    let families = |first: &str, fonts: &[usize], by: fn(&Taken) -> bool| {
        let mut families = vec![first];
        for font in fonts.iter().filter(|font| by(&taken[**font])) {
            if !families.contains(&RESERVE[*font].family) {
                families.push(RESERVE[*font].family);
            }
        }
        format!("\"{}\"", families.join("\", \""))
    };
    let text = [
        REGULAR,
        ITALIC,
        BOLD,
        BOLD_ITALIC,
        MATH,
        SYMBOLS_2,
        SYMBOLS,
        EMOJI,
        CODE,
        BOXES,
    ];
    let text = families("Noto Serif", &text, |taken| taken.by_text);
    let code = [CODE, MATH, SYMBOLS_2, SYMBOLS, EMOJI, REGULAR, BOXES];
    let code = families("Noto Sans Mono", &code, |taken| taken.by_code);
    style.push_str(&format!(
        "\n\n{PAGE_RULE}\n\nbody {{ font-family: {text}; font-size: 10.5pt; line-height: 1.45; }}\n{RULES}"
    ));
    if needs.faces[CODE] {
        style.push_str(&format!(
            "\npre, code {{ font-family: {code}; font-size: 0.9em; font-weight: 400; font-style: normal; }}\npre {{ background-color: #f3f3f0; padding: 6pt 8pt; line-height: 1.3; }}"
        ));
    }
    let [.., missing] = taken;
    (style, missing.chars)
}

/// The comment that says whose the fonts are.
fn credit(taken: &[Taken; 10]) -> String {
    let mut credit = "/* Fonts: Noto Serif and Noto Sans Mono, subsets for Latin text".to_string();
    if taken[..BOXES].iter().any(|taken| !taken.chars.is_empty()) {
        credit.push_str(", and subsets\n   with the other characters that the text uses");
    }
    credit.push_str(".\n   Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic).");
    for (font, notice) in NOTICES {
        if !taken[font].chars.is_empty() {
            credit.push_str(&format!("\n   {}: {notice}", RESERVE[font].family));
        }
    }
    credit.push_str(
        "\n   Licensed under the SIL Open Font License, Version 1.1: https://openfontlicense.org",
    );
    if !taken[BOXES].chars.is_empty() {
        credit.push_str(
            "\n   Missing Characters: a box with its number for each character that they lack.",
        );
    }
    credit.push_str(" */");
    credit
}

/// A style sheet as the style section holds it: each file it names with
/// `url(<path>)` is a font, which is added to `assets`, and is named by
/// its asset.
pub(crate) fn given(
    style: &str,
    sources: &Sources<'_>,
    assets: &mut Assets,
) -> Result<String, String> {
    let style = style.replace("\r\n", "\n").replace('\r', "\n");
    for (line, text) in (1..).zip(style.split('\n')) {
        let hidden = hidden::take(&mut text.to_string());
        if !hidden.is_empty() {
            let hidden = hidden_message(&hidden, false);
            return Err(format!("line {line} of the style sheet has {hidden}"));
        }
    }
    let mut out = String::with_capacity(style.len());
    let mut rest = style.as_str();
    loop {
        let url = rest.find("url(");
        match rest.find("/*") {
            // A comment is kept as it is.
            Some(open) if url.is_none_or(|url| open < url) => {
                let close = rest[open..]
                    .find("*/")
                    .map_or(rest.len(), |close| open + close + 2);
                out.push_str(&rest[..close]);
                rest = &rest[close..];
            }
            _ => {
                let Some(url) = url else { break };
                let after = &rest[url + 4..];
                let Some(close) = after.find(')') else { break };
                let path = after[..close].trim().trim_matches(['"', '\'']);
                out.push_str(&rest[..url]);
                if path.starts_with("asset:") {
                    out.push_str(&rest[url..url + 4 + close + 1]);
                } else {
                    let (id, _) = assets.embed(sources, Origin::Style, path, Kind::Font)?;
                    out.push_str(&format!("url(asset:{id})"));
                }
                rest = &after[close + 1..];
            }
        }
    }
    out.push_str(rest);
    // A line that starts as a section marker does is moved in by a space,
    // which says nothing in a style sheet.
    let lines = out.trim_matches('\n').split('\n').map(|line| {
        let space = if line.starts_with("%PMD:") { " " } else { "" };
        format!("{space}{line}")
    });
    Ok(lines.collect::<Vec<_>>().join("\n"))
}
