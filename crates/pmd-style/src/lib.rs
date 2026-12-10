//! Style language of the Portable Markdown: parsing and the cascade.
//!
//! The language is specified in `LAYOUT.md` at the repository root.
#![forbid(unsafe_code)]

mod cascade;
mod parse;
mod value;

pub use cascade::{Cascade, Element};
pub use pmd_parser::Error;
pub use value::{
    Border, Break, Direction, Features, LineHeight, ListStyle, PT, Rgb, Sides, Size, Style,
    TextAlign, Units, div_round,
};

/// The rules every document starts from. `LAYOUT.md` shows the same text.
pub const DEFAULT_STYLESHEET: &str = include_str!("default.css");

/// An embedded font, as declared by `@font-face`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFace {
    /// File line of the `@font-face` rule.
    pub line: usize,
    pub family: String,
    /// Id of the asset that holds the font.
    pub asset: String,
    pub weight: u16,
    pub italic: bool,
}

/// Page size and margins, in units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub width: Units,
    pub height: Units,
    pub margin_top: Units,
    pub margin_right: Units,
    pub margin_bottom: Units,
    pub margin_left: Units,
}

/// The default stylesheet followed by a document's own style.
#[derive(Default)]
pub struct Stylesheet {
    pub fonts: Vec<FontFace>,
    pub page: Page,
    rules: Vec<parse::Rule>,
}

impl Stylesheet {
    /// Builds the stylesheet for a document from its style section, if it has one.
    pub fn new(document: Option<pmd_parser::Raw<'_>>) -> Result<Self, Error> {
        let mut sheet = Stylesheet::default();
        parse::parse_into(&mut sheet, DEFAULT_STYLESHEET, 1)?;
        if let Some(raw) = document {
            parse::parse_into(&mut sheet, raw.text, raw.line + 1)?;
        }
        Ok(sheet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pmd_parser::Raw;

    fn sheet(css: &str) -> Stylesheet {
        Stylesheet::new(Some(Raw { line: 9, text: css })).unwrap()
    }

    fn error(css: &str) -> (&'static str, usize) {
        let e = Stylesheet::new(Some(Raw { line: 9, text: css }))
            .err()
            .expect("an error");
        (e.code, e.line)
    }

    fn el(name: &str) -> Element<'_> {
        Element {
            name,
            id: None,
            classes: &[],
        }
    }

    #[test]
    fn default_stylesheet_matches_the_spec() {
        let spec = include_str!("../../../LAYOUT.md");
        assert!(
            spec.contains(DEFAULT_STYLESHEET),
            "LAYOUT.md section 9 and default.css differ"
        );
    }

    #[test]
    fn default_page_is_a4_with_25mm_margins() {
        let sheet = Stylesheet::new(None).unwrap();
        assert_eq!((sheet.page.width, sheet.page.height), (595_276, 841_890));
        assert_eq!(sheet.page.margin_top, 70_866);
        assert_eq!(sheet.page.margin_left, 70_866);
    }

    #[test]
    fn lengths_convert_exactly_and_round_half_up() {
        let sheet = sheet(
            "p { margin-top: 1in; margin-bottom: 4px; padding-top: 1mm; padding-bottom: 0.0005pt; text-indent: -1.5em; }",
        );
        let mut cascade = Cascade::new(&sheet);
        cascade.enter(el("body"));
        let p = cascade.enter(el("p"));
        assert_eq!(p.margin.top, Some(72_000));
        assert_eq!(p.margin.bottom, Some(3_000));
        assert_eq!(p.padding.top, 2_835, "1mm is 2834.65 units");
        assert_eq!(p.padding.bottom, 1, "half a unit rounds up");
        assert_eq!(p.text_indent, -16_500, "11pt body font");
    }

    #[test]
    fn defaults_inherit_and_reset() {
        let sheet = Stylesheet::new(None).unwrap();
        let mut cascade = Cascade::new(&sheet);
        let body = cascade.enter(el("body"));
        assert_eq!((body.font_size, body.line_height()), (11_000, 15_400));
        let h1 = cascade.enter(el("h1"));
        assert_eq!(
            (h1.font_size, h1.font_weight, h1.line_height()),
            (22_000, 700, 26_400)
        );
        assert_eq!(
            (h1.margin.top, h1.margin.bottom),
            (Some(30_800), Some(13_200))
        );
        assert_eq!(
            (h1.break_after, h1.break_inside_avoid),
            (Break::Avoid, true)
        );
        let em = cascade.enter(el("em"));
        assert!(
            em.italic && em.font_weight == 700,
            "inherits weight from h1"
        );
        assert_eq!(em.margin.top, Some(0), "margins are not inherited");
        cascade.leave();
        cascade.leave();
        let p = cascade.enter(el("p"));
        assert_eq!((p.font_size, p.margin.top), (11_000, Some(8_800)));
    }

    #[test]
    fn specificity_then_order_decides() {
        let sheet = sheet(
            "p { color: #111; } .lead { color: #222; } p.lead { color: #333; } #x { color: #444; }
             blockquote p { color: #555; } p { text-indent: 2pt; } p { text-indent: 3pt; }",
        );
        let mut cascade = Cascade::new(&sheet);
        cascade.enter(el("body"));
        let classes = ["lead".to_string()];
        assert_eq!(cascade.enter(el("p")).color, [0x11; 3]);
        cascade.leave();
        let lead = cascade.enter(Element {
            name: "p",
            id: None,
            classes: &classes,
        });
        assert_eq!((lead.color, lead.text_indent), ([0x33; 3], 3_000));
        cascade.leave();
        assert_eq!(
            cascade
                .enter(Element {
                    name: "p",
                    id: Some("x"),
                    classes: &classes
                })
                .color,
            [0x44; 3]
        );
        cascade.leave();
        cascade.enter(el("blockquote"));
        cascade.enter(el("note"));
        assert_eq!(
            cascade.enter(el("p")).color,
            [0x55; 3],
            "descendant, not only child"
        );
    }

    #[test]
    fn fonts_and_pages() {
        let sheet = sheet(
            "/* fonts */ @font-face { font-family: \"Plex\"; src: url(asset:plex-bold); font-weight: bold; }
             @page { size: letter landscape; margin: 1in 20mm; }
             body { font-family: \"Plex\", \"Other\"; font-feature-settings: \"tnum\", \"liga\" 0; }",
        );
        assert_eq!(
            sheet.fonts,
            [FontFace {
                line: 10,
                family: "Plex".into(),
                asset: "plex-bold".into(),
                weight: 700,
                italic: false
            }]
        );
        assert_eq!((sheet.page.width, sheet.page.height), (792_000, 612_000));
        assert_eq!(
            (sheet.page.margin_top, sheet.page.margin_right),
            (72_000, 56_693)
        );
        let body = Cascade::new(&sheet).enter(el("body"));
        assert_eq!(
            &*body.font_family,
            ["Plex".to_string(), "Other".to_string()]
        );
        assert_eq!(&*body.features, [(*b"tnum", 1), (*b"liga", 0)]);
    }

    #[test]
    fn anything_outside_the_subset_is_an_error() {
        assert_eq!(error("p { colour: #000; }"), ("bad-style", 10));
        assert_eq!(error("\n\np { margin-left: 1em; }"), ("bad-style", 12));
        assert_eq!(error("p { text-align: left; }"), ("bad-style", 10));
        assert_eq!(error("p { margin: 1pt 2pt 3pt 4pt; }"), ("bad-style", 10));
        assert_eq!(error("p { font-size: 12; }"), ("bad-style", 10));
        assert_eq!(error("p { font-size: 1.23456pt; }"), ("bad-style", 10));
        assert_eq!(error("p { color: red; }"), ("bad-style", 10));
        assert_eq!(error("p > em { color: #000; }"), ("bad-style", 10));
        assert_eq!(error("p:first-child { color: #000; }"), ("bad-style", 10));
        assert_eq!(error("p { color: #000;"), ("bad-style", 10));
        assert_eq!(
            error("@media print { p { color: #000; } }"),
            ("bad-style", 10)
        );
        assert_eq!(
            error("@font-face { font-family: \"X\"; }"),
            ("bad-style", 10)
        );
        assert_eq!(
            error("@page { @top-left { content: \"x\"; } }"),
            ("not-implemented", 10)
        );
    }
}
