use std::rc::Rc;

use crate::PageLabel;

/// A computed length: thousandths of a point.
pub type Units = i64;

/// Units in one point.
pub const PT: Units = 1000;

/// Written numbers are kept as integers scaled by this, giving four decimal places.
pub(crate) const SCALE: i64 = 10_000;

/// Divides, rounding half up. `den` must be positive.
pub fn div_round(num: i128, den: i128) -> i64 {
    (2 * num + den).div_euclid(2 * den) as i64
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Pt,
    In,
    Px,
    Mm,
    Cm,
    Em,
    Percent,
}

/// A length as written: a number scaled by [`SCALE`], and its unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Length {
    pub scaled: i64,
    pub unit: Unit,
}

impl Length {
    /// Converts to units. `em` is the font size an `em` refers to, and `whole`
    /// the length a percentage is taken of.
    pub fn resolve(self, em: Units, whole: Units) -> Units {
        let (num, den): (i128, i128) = match self.unit {
            Unit::Pt => (1000, 1),
            Unit::In => (72_000, 1),
            Unit::Px => (750, 1),
            Unit::Mm => (360_000, 127),
            Unit::Cm => (3_600_000, 127),
            Unit::Em => (i128::from(em), 1),
            Unit::Percent => (i128::from(whole), 100),
        };
        div_round(i128::from(self.scaled) * num, i128::from(SCALE) * den)
    }
}

pub type Rgb = [u8; 3];

/// OpenType feature tags with the value each is set to, in the order written.
pub type Features = Rc<[([u8; 4], u32)]>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ltr,
    Rtl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Start,
    End,
    Center,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStyle {
    Disc,
    Decimal,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Break {
    Auto,
    Avoid,
    /// A cut between two columns. It asks for nothing outside a block with columns.
    Column,
    Page,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineHeight {
    /// A multiple of the element's font size, scaled by 10,000.
    Number(i64),
    Length(Units),
}

/// A `width` or `height`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Auto,
    Length(Units),
    /// A percentage of the container's content width, scaled by 10,000.
    Percent(i64),
}

impl Size {
    /// The size in units, or `None` for `auto`.
    pub fn resolve(self, container: Units) -> Option<Units> {
        match self {
            Size::Auto => None,
            Size::Length(units) => Some(units),
            Size::Percent(scaled) => Some(div_round(
                i128::from(scaled) * i128::from(container),
                100 * i128::from(SCALE),
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Border {
    pub width: Units,
    pub color: Rgb,
}

/// One value for each side of a box. Start and end are the horizontal sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sides<T> {
    pub top: T,
    pub bottom: T,
    pub start: T,
    pub end: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Top,
    Bottom,
    Start,
    End,
}

impl<T> Sides<T> {
    pub(crate) fn set(&mut self, side: Side, value: T) {
        match side {
            Side::Top => self.top = value,
            Side::Bottom => self.bottom = value,
            Side::Start => self.start = value,
            Side::End => self.end = value,
        }
    }
}

/// The marks a number is shown with: section 7.3 of `LAYOUT.md`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberMarks {
    /// Stands where the number is written with a point.
    pub decimal: Rc<str>,
    /// Stands between groups of three digits before the decimal mark. Empty for none.
    pub group: Rc<str>,
    /// Stands before a number below zero.
    pub minus: Rc<str>,
}

impl NumberMarks {
    /// A number as it is shown. `number` is written as a cell of a number
    /// column writes it: `-1238.50`.
    pub fn show(&self, number: &str) -> String {
        let (negative, digits) = match number.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, number),
        };
        let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
        let mut shown = String::with_capacity(number.len() + 8);
        if negative {
            shown.push_str(&self.minus);
        }
        for (index, digit) in whole.char_indices() {
            if index > 0 && (whole.len() - index) % 3 == 0 {
                shown.push_str(&self.group);
            }
            shown.push(digit);
        }
        if !fraction.is_empty() {
            shown.push_str(&self.decimal);
            shown.push_str(fraction);
        }
        shown
    }
}

/// The computed style of one element. Lengths are in units.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    // Inherited.
    pub font_family: Rc<[String]>,
    pub font_size: Units,
    pub font_weight: u16,
    pub italic: bool,
    /// OpenType feature tags and their values, in the order written.
    pub features: Features,
    pub line_height: LineHeight,
    pub color: Rgb,
    pub direction: Direction,
    pub text_align: TextAlign,
    pub text_indent: Units,
    pub underline: bool,
    /// A line through the text.
    pub line_through: bool,
    pub orphans: u32,
    pub widows: u32,
    pub list_style: ListStyle,
    /// How the numbers of a table's number columns are shown.
    pub number_marks: NumberMarks,
    // Not inherited.
    pub background: Option<Rgb>,
    /// Top and bottom are always lengths. `None` at start or end means `auto`.
    pub margin: Sides<Option<Units>>,
    pub padding: Sides<Units>,
    pub border: Sides<Option<Border>>,
    pub width: Size,
    pub height: Size,
    pub break_before: Break,
    pub break_after: Break,
    pub break_inside_avoid: bool,
    pub page_label: Option<PageLabel>,
    /// How many columns the block's content is in. One is no columns.
    pub column_count: u32,
    /// The room between two columns. `None` is `normal`.
    pub column_gap: Option<Units>,
    /// Whether the columns are made equal where the block ends.
    pub column_balance: bool,
    /// Whether the block takes all the columns of the block it is in.
    pub column_span_all: bool,
}

impl Style {
    /// The style of the root's parent: CSS initial values.
    pub(crate) fn initial() -> Self {
        Style {
            font_family: Rc::from([]),
            font_size: 12 * PT,
            font_weight: 400,
            italic: false,
            features: Rc::from([]),
            line_height: LineHeight::Number(12_000),
            color: [0, 0, 0],
            direction: Direction::Ltr,
            text_align: TextAlign::Start,
            text_indent: 0,
            underline: false,
            line_through: false,
            orphans: 2,
            widows: 2,
            list_style: ListStyle::Disc,
            number_marks: NumberMarks {
                decimal: Rc::from("."),
                group: Rc::from(""),
                minus: Rc::from("-"),
            },
            background: None,
            margin: Sides {
                top: Some(0),
                bottom: Some(0),
                start: Some(0),
                end: Some(0),
            },
            padding: Sides::default(),
            border: Sides::default(),
            width: Size::Auto,
            height: Size::Auto,
            break_before: Break::Auto,
            break_after: Break::Auto,
            break_inside_avoid: false,
            page_label: None,
            column_count: 1,
            column_gap: None,
            column_balance: true,
            column_span_all: false,
        }
    }

    /// The style a child starts from: inherited properties kept, the rest reset.
    pub(crate) fn inherit(&self) -> Self {
        Style {
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            font_weight: self.font_weight,
            italic: self.italic,
            features: self.features.clone(),
            line_height: self.line_height,
            color: self.color,
            direction: self.direction,
            text_align: self.text_align,
            text_indent: self.text_indent,
            underline: self.underline,
            line_through: self.line_through,
            orphans: self.orphans,
            widows: self.widows,
            list_style: self.list_style,
            number_marks: self.number_marks.clone(),
            ..Style::initial()
        }
    }

    /// The room between two of the block's columns: `normal` is one em.
    pub fn column_gap(&self) -> Units {
        self.column_gap.unwrap_or(self.font_size)
    }

    /// The height of each line of this element's text.
    pub fn line_height(&self) -> Units {
        match self.line_height {
            LineHeight::Length(units) => units,
            LineHeight::Number(scaled) => div_round(
                i128::from(scaled) * i128::from(self.font_size),
                i128::from(SCALE),
            ),
        }
    }
}
