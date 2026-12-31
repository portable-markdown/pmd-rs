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
    Border, Break, Direction, Features, LineHeight, ListStyle, NumberMarks, PT, Rgb, Sides, Size,
    Style, TextAlign, Units, div_round,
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

/// How a page counter is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CounterStyle {
    Decimal,
    LowerRoman,
    UpperRoman,
}

impl CounterStyle {
    /// Writes `number` in this style. A roman numeral stops at 3999, and
    /// larger numbers are written in decimal.
    pub fn format(self, number: u64) -> String {
        if self == CounterStyle::Decimal || !(1..=3999).contains(&number) {
            return number.to_string();
        }
        const PARTS: [(u64, &str); 13] = [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ];
        let mut left = number;
        let mut out = String::new();
        for (value, letters) in PARTS {
            while left >= value {
                out.push_str(letters);
                left -= value;
            }
        }
        if self == CounterStyle::UpperRoman {
            out.make_ascii_uppercase();
        }
        out
    }
}

/// The `page-label` of a block: the pages from the one it starts on are
/// numbered from `start` and labelled in `style`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageLabel {
    pub style: CounterStyle,
    pub start: u64,
}

/// One part of a margin box's content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentPart {
    Text(String),
    /// The number of the page. Without a style, it is written as the page's label is.
    Page(Option<CounterStyle>),
    /// The number of the last page numbered in one run with the page.
    Pages(Option<CounterStyle>),
    /// The first value of a key in the meta section.
    Meta(String),
}

/// Where a margin box sits on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarginPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl MarginPosition {
    pub const ALL: [MarginPosition; 6] = [
        MarginPosition::TopLeft,
        MarginPosition::TopCenter,
        MarginPosition::TopRight,
        MarginPosition::BottomLeft,
        MarginPosition::BottomCenter,
        MarginPosition::BottomRight,
    ];

    pub(crate) fn named(name: &str) -> Option<Self> {
        let names = [
            "top-left",
            "top-center",
            "top-right",
            "bottom-left",
            "bottom-center",
            "bottom-right",
        ];
        let index = names.iter().position(|known| *known == name)?;
        Some(Self::ALL[index])
    }

    /// Whether the box is in the top margin, not the bottom one.
    pub fn is_top(self) -> bool {
        (self as usize) < 3
    }

    /// The side the box is on: its line starts at the left edge of the
    /// content area, is centred on it, or ends at its right edge.
    pub fn align(self) -> TextAlign {
        [TextAlign::Start, TextAlign::Center, TextAlign::End][self as usize % 3]
    }
}

/// One line of text in a page margin, as declared inside `@page`.
#[derive(Clone, Debug)]
pub struct MarginBox {
    /// File line of the box's rule.
    pub line: usize,
    /// The parts of its text, in order. Empty for `content: none`.
    pub content: Vec<ContentPart>,
    pub(crate) decls: std::rc::Rc<[parse::Decl]>,
}

/// The default stylesheet followed by a document's own style.
#[derive(Default)]
pub struct Stylesheet {
    pub fonts: Vec<FontFace>,
    pub page: Page,
    /// The margin boxes of every page, by [`MarginPosition`].
    margin_boxes: [Option<MarginBox>; 6],
    /// The margin boxes that `@page :first` declares.
    first_page_boxes: [Option<MarginBox>; 6],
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

    /// The margin box at `position` on a page. On the first page, a box that
    /// `@page :first` declares is used in place of the general one.
    pub fn margin_box(&self, position: MarginPosition, first_page: bool) -> Option<&MarginBox> {
        let index = position as usize;
        let first = self.first_page_boxes[index].as_ref().filter(|_| first_page);
        first.or(self.margin_boxes[index].as_ref())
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
        let spec = include_str!("../../../spec/LAYOUT.md");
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
    fn the_marks_of_a_number_are_inherited_and_shape_how_it_is_shown() {
        let sheet = sheet(
            "table { number-decimal: \",\"; number-group: \".\"; number-minus: \"\u{2212}\"; }\n\
             td { number-group: none; }",
        );
        let mut cascade = Cascade::new(&sheet);
        let body = cascade.enter(el("body")).number_marks;
        assert_eq!(body.show("-1238.50"), "-1238.50");
        let table = cascade.enter(el("table")).number_marks;
        assert_eq!(table.show("-1238.50"), "\u{2212}1.238,50");
        assert_eq!(table.show("1234567"), "1.234.567");
        assert_eq!(table.show("123456.789000"), "123.456,789000");
        assert_eq!(table.show("999"), "999");
        assert_eq!(table.show("0.5"), "0,5");
        let th = cascade.enter(el("th")).number_marks;
        assert_eq!(th, table, "inherited");
        cascade.leave();
        let td = cascade.enter(el("td")).number_marks;
        assert_eq!(td.show("-1238.50"), "\u{2212}1238,50");

        for style in [
            "p { number-decimal: none; }",
            "p { number-decimal: \"\"; }",
            "p { number-decimal: ,; }",
            "p { number-group: \"\"; }",
            "p { number-minus: minus; }",
            "p { number-group: \"0\"; }",
            "p { number-decimal: \"\u{0662}\"; }",
            "p { number-minus: \"\u{7}\"; }",
        ] {
            assert_eq!(error(style).0, "bad-style", "{style}");
        }
    }

    #[test]
    fn a_block_can_ask_for_columns_and_a_child_for_all_of_them() {
        let sheet = sheet(
            ".two { column-count: 2; }\n\
             .three { column-count: 3; column-gap: 2em; column-fill: auto; }\n\
             h2 { font-size: 20pt; column-span: all; break-before: column; }",
        );
        let mut cascade = Cascade::new(&sheet);
        let body = cascade.enter(el("body"));
        assert_eq!(
            (body.column_count, body.column_balance, body.column_span_all),
            (1, true, false)
        );
        let classes = ["two".to_string()];
        let two = cascade.enter(Element {
            name: "div",
            id: None,
            classes: &classes,
        });
        // `normal` is one em of the block.
        assert_eq!((two.column_count, two.column_gap()), (2, 11_000));
        let p = cascade.enter(el("p"));
        assert_eq!(p.column_count, 1, "columns are not inherited");
        cascade.leave();
        let h2 = cascade.enter(el("h2"));
        assert!(h2.column_span_all);
        assert_eq!(h2.break_before, Break::Column);
        cascade.leave();
        cascade.leave();
        let classes = ["three".to_string()];
        let three = cascade.enter(Element {
            name: "div",
            id: None,
            classes: &classes,
        });
        assert_eq!(
            (three.column_count, three.column_gap(), three.column_balance),
            (3, 22_000, false)
        );

        for style in [
            "p { column-count: 0; }",
            "p { column-count: auto; }",
            "p { column-count: 1.5; }",
            "p { column-count: -2; }",
            "p { column-gap: -1pt; }",
            "p { column-gap: 10%; }",
            "p { column-fill: balance-all; }",
            "p { column-span: 2; }",
            "p { column-width: 60mm; }",
            "p { columns: 2; }",
            "p { column-rule: 1pt solid #000; }",
            "p { break-inside: avoid-column; }",
        ] {
            assert_eq!(error(style).0, "bad-style", "{style}");
        }
    }

    #[test]
    fn a_page_label_has_a_style_and_a_first_number() {
        let sheet = sheet(".front { page-label: lower-roman; }\n.main { page-label: decimal 7; }");
        let mut cascade = Cascade::new(&sheet);
        assert_eq!(cascade.enter(el("body")).page_label, None);
        let classes = ["front".to_string()];
        let front = cascade.enter(Element {
            name: "note",
            id: None,
            classes: &classes,
        });
        let label = |style, start| Some(PageLabel { style, start });
        assert_eq!(front.page_label, label(CounterStyle::LowerRoman, 1));
        assert_eq!(cascade.enter(el("p")).page_label, None, "not inherited");
        cascade.leave();
        cascade.leave();
        let classes = ["main".to_string()];
        let main = cascade.enter(Element {
            name: "note",
            id: None,
            classes: &classes,
        });
        assert_eq!(main.page_label, label(CounterStyle::Decimal, 7));

        for bad in [
            "greek",
            "decimal 0",
            "decimal -1",
            "decimal 1 2",
            "decimal +3",
            "7",
        ] {
            assert_eq!(
                error(&format!("p {{ page-label: {bad}; }}")),
                ("bad-style", 10),
                "{bad}"
            );
        }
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
    fn a_line_runs_under_text_through_it_or_both() {
        let sheet = sheet(
            "h1 { text-decoration: line-through underline; } h1 em { text-decoration: none; }",
        );
        let lines = |style: &Style| (style.underline, style.line_through);
        let mut cascade = Cascade::new(&sheet);
        assert_eq!(lines(&cascade.enter(el("body"))), (false, false));
        assert_eq!(lines(&cascade.enter(el("p"))), (false, false));
        // Struck text has a line through it, and what is in it inherits it.
        assert_eq!(lines(&cascade.enter(el("del"))), (false, true));
        assert_eq!(lines(&cascade.enter(el("strong"))), (false, true));
        cascade.leave();
        // The value is set as a whole: a link in struck text has both lines
        // because the default stylesheet says so, and so has struck text
        // in a link.
        assert_eq!(lines(&cascade.enter(el("a"))), (true, true));
        cascade.leave();
        cascade.leave();
        assert_eq!(lines(&cascade.enter(el("a"))), (true, false));
        assert_eq!(lines(&cascade.enter(el("del"))), (true, true));
        cascade.leave();
        cascade.leave();
        cascade.leave();
        // Both lines in one rule, in either order, and `none` for neither.
        assert_eq!(lines(&cascade.enter(el("h1"))), (true, true));
        assert_eq!(lines(&cascade.enter(el("em"))), (false, false));
        for bad in ["overline", "underline underline", "none underline", ""] {
            let css = format!("p {{ text-decoration: {bad}; }}");
            assert_eq!(error(&css), ("bad-style", 10), "{bad}");
        }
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
            error("p { @top-left { content: \"x\"; } }"),
            ("bad-style", 10)
        );
    }

    #[test]
    fn a_selector_names_a_directive_in_any_script() {
        for name in ["note", "gr\u{f6}\u{df}e", "\u{6ce8}\u{610f}", "\u{663}x"] {
            let sheet = sheet(&format!("{name} p {{ color: #111; }}"));
            let mut cascade = Cascade::new(&sheet);
            let element = |name| Element {
                name,
                id: None,
                classes: &[],
            };
            assert_eq!(cascade.enter(element("p")).color, [0; 3], "{name}");
            cascade.leave();
            cascade.enter(element(name));
            assert_eq!(cascade.enter(element("p")).color, [0x11; 3], "{name}");
        }
        for name in ["Gr\u{f6}\u{df}e", "2\u{6ce8}", "\u{ff01}", "a\u{200b}"] {
            let css = format!("{name} {{ color: #111; }}");
            assert_eq!(error(&css), ("bad-style", 10), "{name}");
        }
    }

    #[test]
    fn a_selector_names_a_class_and_an_id_as_css_can() {
        let css = |name: &str| format!(".{name} {{ color: #111; }}\n#{name} {{ color: #222; }}");
        for name in [
            "col2",
            "_2",
            "a-1",
            "gr\u{f6}\u{df}e",
            "\u{5b89}\u{88c5}",
            "e\u{301}",
            "\u{663}x",
        ] {
            let sheet = sheet(&css(name));
            let classes = [name.to_string()];
            let color = |id, classes| {
                let name = "p";
                let element = Element { name, id, classes };
                Cascade::new(&sheet).enter(element).color
            };
            let (of_class, of_id) = (color(None, &classes), color(Some(name), &[]));
            assert_eq!(of_class, [0x11; 3], "{name}");
            assert_eq!(of_id, [0x22; 3], "{name}");
        }
        // No name starts with a digit in CSS, and here none starts with a
        // hyphen either. An escape is no part of the subset.
        for name in [
            "2col",
            "2026-results",
            "-wide",
            "-",
            "a:b",
            "\\32 col",
            "a\u{200b}b",
            "a\u{20ac}",
        ] {
            assert_eq!(error(&css(name)), ("bad-style", 10), "{name}");
        }
    }

    #[test]
    fn margin_boxes_hold_content_and_text_style() {
        let css = "body { font-size: 10pt; color: #333; }\n\
                   @page {\n  margin: 20mm;\n  @top-right { content: meta(title); font-size: 0.8em; }\n\
                   @bottom-center { content: \"Page \" counter(page) \" of \" counter(pages, upper-roman); color: #777; }\n}";
        let s = sheet(css);
        assert_eq!(s.page.margin_top, 56_693);

        let title = s.margin_box(MarginPosition::TopRight, false).unwrap();
        assert_eq!(title.line, 13);
        assert_eq!(title.content, [ContentPart::Meta("title".into())]);
        // The rest of its style is the body's, and its em is the body's font size.
        let style = s.margin_box_style(title);
        assert_eq!((style.font_size, style.color), (8_000, [0x33; 3]));

        let footer = s.margin_box(MarginPosition::BottomCenter, false).unwrap();
        assert_eq!(
            footer.content,
            [
                ContentPart::Text("Page ".into()),
                ContentPart::Page(None),
                ContentPart::Text(" of ".into()),
                ContentPart::Pages(Some(CounterStyle::UpperRoman)),
            ]
        );
        assert_eq!(s.margin_box_style(footer).color, [0x77; 3]);
        assert!(s.margin_box(MarginPosition::TopLeft, false).is_none());
    }

    #[test]
    fn the_first_page_and_later_rules_replace_margin_boxes() {
        let s = sheet(
            "@page { @top-left { content: \"a\"; } @top-right { content: \"b\"; } }\n\
             @page { @top-left { content: \"c\"; } }\n\
             @page :first { @top-right { content: none; } }",
        );
        let text = |position, first| s.margin_box(position, first).unwrap().content.clone();
        assert_eq!(
            text(MarginPosition::TopLeft, false),
            [ContentPart::Text("c".into())]
        );
        assert_eq!(
            text(MarginPosition::TopLeft, true),
            [ContentPart::Text("c".into())]
        );
        assert_eq!(
            text(MarginPosition::TopRight, false),
            [ContentPart::Text("b".into())]
        );
        assert_eq!(text(MarginPosition::TopRight, true), []);
    }

    #[test]
    fn margin_boxes_are_checked() {
        let in_page = |inner: &str| error(&format!("@page {{ {inner} }}")).0;
        assert_eq!(in_page("@top-middle { content: \"x\"; }"), "bad-style");
        assert_eq!(in_page("@top-left { color: #000; }"), "bad-style");
        assert_eq!(
            in_page("@top-left { content: \"x\"; margin-top: 1pt; }"),
            "bad-style"
        );
        assert_eq!(
            in_page("@top-left { content: \"x\"; text-align: end; }"),
            "bad-style"
        );
        assert_eq!(
            in_page("@top-left { content: counter(chapter); }"),
            "bad-style"
        );
        assert_eq!(
            in_page("@top-left { content: counter(page, greek); }"),
            "bad-style"
        );
        assert_eq!(
            in_page("@top-left { content: \"a\"counter(page); }"),
            "bad-style"
        );
        assert_eq!(in_page("@top-left { content: \"a\\\\b\"; }"), "bad-style");
        assert_eq!(in_page("@top-left { content: meta(); }"), "bad-style");
        assert_eq!(in_page("@top-left { content: page; }"), "bad-style");
        assert_eq!(
            in_page("@top-left { @top-right { content: \"x\"; } }"),
            "bad-style"
        );
        assert_eq!(error("@page :first { size: A5; }").0, "bad-style");
        assert_eq!(
            error("@page :left { @top-left { content: \"x\"; } }").0,
            "bad-style"
        );
    }

    #[test]
    fn counters_are_written_in_their_style() {
        let roman = |n| CounterStyle::LowerRoman.format(n);
        assert_eq!(CounterStyle::Decimal.format(12), "12");
        assert_eq!(
            [roman(1), roman(4), roman(9), roman(14)],
            ["i", "iv", "ix", "xiv"]
        );
        assert_eq!(roman(1994), "mcmxciv");
        assert_eq!(CounterStyle::UpperRoman.format(3999), "MMMCMXCIX");
        // Roman numerals stop at 3999.
        assert_eq!(roman(4000), "4000");
        assert_eq!(roman(0), "0");
    }
}
