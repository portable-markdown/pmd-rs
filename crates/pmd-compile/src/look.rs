//! The style section of a compiled file, and the fonts it names.

use pmd_parser::{Block, BlockKind, Inline};

use crate::compile::{Asset, Assets, Kind, Origin, Sources};

/// A face of the built-in fonts.
struct Face {
    id: &'static str,
    family: &'static str,
    weight: u16,
    style: &'static str,
    file: &'static [u8],
}

const REGULAR: Face = Face {
    id: "serif-regular",
    family: "Noto Serif",
    weight: 400,
    style: "normal",
    file: include_bytes!("../fonts/serif-regular.ttf"),
};
const ITALIC: Face = Face {
    id: "serif-italic",
    family: "Noto Serif",
    weight: 400,
    style: "italic",
    file: include_bytes!("../fonts/serif-italic.ttf"),
};
const BOLD: Face = Face {
    id: "serif-bold",
    family: "Noto Serif",
    weight: 700,
    style: "normal",
    file: include_bytes!("../fonts/serif-bold.ttf"),
};
const BOLD_ITALIC: Face = Face {
    id: "serif-bold-italic",
    family: "Noto Serif",
    weight: 700,
    style: "italic",
    file: include_bytes!("../fonts/serif-bold-italic.ttf"),
};
const MONO: Face = Face {
    id: "mono-regular",
    family: "Noto Sans Mono",
    weight: 400,
    style: "normal",
    file: include_bytes!("../fonts/mono-regular.ttf"),
};

const CREDIT: &str = "/* Fonts: Noto Serif and Noto Sans Mono, subsets for Latin text.
   Copyright 2022 The Noto Project Authors (https://github.com/notofonts/latin-greek-cyrillic).
   Licensed under the SIL Open Font License, Version 1.1: https://openfontlicense.org */";

const RULES: &str = r##"
@page { @bottom-center { content: counter(page) " / " counter(pages); font-size: 9pt; color: #666; } }

body { font-family: "Noto Serif"; font-size: 10.5pt; line-height: 1.45; }
h2 { border-bottom: 0.5pt solid #999; padding-bottom: 2pt; }
blockquote { color: #444; border-inline-start: 2pt solid #bbb; padding-inline-start: 10pt; margin-inline-start: 0; }
note { border-inline-start: 2pt solid #2e6e5a; padding: 6pt 10pt; background-color: #eef5f2; }
note.warning, note.caution { border-inline-start: 2pt solid #a4372d; background-color: #f8eeec; }
footnote { font-size: 0.9em; }
a { color: #1a4f8b; }
th { border-bottom: 0.75pt solid #333; }
td { border-bottom: 0.5pt solid #ccc; }"##;

/// The code is in the one face of its font, whatever is around it.
const CODE_RULES: &str = r##"
pre, code { font-family: "Noto Sans Mono"; font-size: 0.9em; font-weight: 400; font-style: normal; }
pre { background-color: #f3f3f0; padding: 6pt 8pt; line-height: 1.3; }"##;

/// The faces that the text of a document is set in.
#[derive(Default)]
struct Needs {
    italic: bool,
    bold: bool,
    bold_italic: bool,
    mono: bool,
}

impl Needs {
    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match &block.kind {
                BlockKind::Heading { content, .. } => self.inlines(content, true, false),
                BlockKind::Paragraph(content) => self.inlines(content, false, false),
                BlockKind::Code { .. } => self.mono = true,
                BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                    self.blocks(children);
                }
                BlockKind::List { items, .. } => items.iter().for_each(|item| self.blocks(item)),
                BlockKind::Table { head, rows, .. } => {
                    for (rows, bold) in [(head, true), (rows, false)] {
                        let cells = rows.iter().flat_map(|row| &row.cells);
                        cells.for_each(|cell| self.inlines(&cell.content, bold, false));
                    }
                }
                BlockKind::Rule | BlockKind::Html(_) => {}
            }
        }
    }

    fn inlines(&mut self, inlines: &[Inline], bold: bool, italic: bool) {
        for inline in inlines {
            match inline {
                Inline::Text(_) | Inline::Html(_) => {
                    self.italic |= italic && !bold;
                    self.bold |= bold && !italic;
                    self.bold_italic |= bold && italic;
                }
                Inline::Code(_) => self.mono = true,
                Inline::Emph(content) => self.inlines(content, bold, true),
                Inline::Strong(content) => self.inlines(content, true, italic),
                Inline::Strike(content)
                | Inline::Link { content, .. }
                | Inline::Directive { content, .. } => {
                    self.inlines(content, bold, italic);
                }
                Inline::Image { .. } | Inline::SoftBreak | Inline::HardBreak => {}
            }
        }
    }
}

/// The built-in style for `blocks`, whose fonts are added to `assets`: the
/// faces that the text of the blocks is set in, and no others.
pub(crate) fn built_in(blocks: &[Block], assets: &mut Assets) -> String {
    let mut needs = Needs::default();
    needs.blocks(blocks);
    let faces = [
        (true, REGULAR),
        (needs.italic, ITALIC),
        (needs.bold, BOLD),
        (needs.bold_italic, BOLD_ITALIC),
        (needs.mono, MONO),
    ];
    let mut style = String::from(CREDIT);
    for (_, face) in faces.into_iter().filter(|(needed, _)| *needed) {
        let id = assets.id(face.id);
        let Face {
            family,
            weight,
            style: slant,
            ..
        } = face;
        style.push_str(&format!(
            "\n@font-face {{ font-family: \"{family}\"; src: url(asset:{id}); font-weight: {weight}; font-style: {slant}; }}"
        ));
        assets.list.push(Asset {
            id,
            media_type: "font/ttf",
            data: Err(face.file.to_vec()),
        });
    }
    style.push('\n');
    style.push_str(RULES);
    if needs.mono {
        style.push_str(CODE_RULES);
    }
    style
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
                    let id = assets.embed(sources, Origin::Style, path, Kind::Font)?;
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
