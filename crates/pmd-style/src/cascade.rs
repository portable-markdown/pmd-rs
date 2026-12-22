use crate::parse::{Compound, Decl};
use crate::value::{Border, LineHeight, Size, Style, TextAlign, Unit, Units};
use crate::{MarginBox, Stylesheet};

/// What the cascade needs to know about an element.
#[derive(Clone, Copy, Debug)]
pub struct Element<'a> {
    pub name: &'a str,
    pub id: Option<&'a str>,
    pub classes: &'a [String],
}

struct Frame {
    name: String,
    id: Option<String>,
    classes: Vec<String>,
    style: Style,
}

/// Computes styles while walking the element tree: call [`enter`](Self::enter)
/// going into an element and [`leave`](Self::leave) coming out of it.
pub struct Cascade<'s> {
    sheet: &'s Stylesheet,
    stack: Vec<Frame>,
}

impl Compound {
    fn matches(&self, frame: &Frame) -> bool {
        self.name.as_ref().is_none_or(|name| *name == frame.name)
            && self
                .id
                .as_ref()
                .is_none_or(|id| frame.id.as_ref() == Some(id))
            && self
                .classes
                .iter()
                .all(|class| frame.classes.contains(class))
    }
}

/// Whether `selector` matches the innermost frame of `stack`.
fn matches(selector: &[Compound], stack: &[Frame]) -> bool {
    let (Some((last, outer)), Some((element, ancestors))) =
        (selector.split_last(), stack.split_last())
    else {
        return false;
    };
    if !last.matches(element) {
        return false;
    }
    // Each remaining compound must match some ancestor, in order, going outward.
    let mut wanted = outer.iter().rev().peekable();
    for ancestor in ancestors.iter().rev() {
        match wanted.peek() {
            None => break,
            Some(compound) if compound.matches(ancestor) => {
                wanted.next();
            }
            Some(_) => {}
        }
    }
    wanted.peek().is_none()
}

impl<'s> Cascade<'s> {
    pub fn new(sheet: &'s Stylesheet) -> Self {
        Self {
            sheet,
            stack: Vec::new(),
        }
    }

    /// Enters a child of the current element and returns its computed style.
    pub fn enter(&mut self, element: Element<'_>) -> Style {
        self.enter_aligned(element, None)
    }

    /// Enters a table cell whose column sets `align` in the body. The
    /// alignment replaces the inherited `text-align`, and any rule that sets
    /// `text-align` on the cell replaces the alignment.
    pub fn enter_aligned(&mut self, element: Element<'_>, align: Option<TextAlign>) -> Style {
        let parent = self
            .stack
            .last()
            .map_or_else(Style::initial, |frame| frame.style.clone());
        self.stack.push(Frame {
            name: element.name.to_string(),
            id: element.id.map(str::to_string),
            classes: element.classes.to_vec(),
            style: parent.inherit(),
        });

        let mut matched: Vec<usize> = (0..self.sheet.rules.len())
            .filter(|&i| matches(&self.sheet.rules[i].selector, &self.stack))
            .collect();
        matched.sort_by_key(|&i| (self.sheet.rules[i].specificity, i));
        let decls: Vec<&Decl> = matched
            .iter()
            .flat_map(|&i| self.sheet.rules[i].decls.iter())
            .collect();

        let mut style = parent.inherit();
        if let Some(align) = align {
            style.text_align = align;
        }
        apply_all(&mut style, parent.font_size, &decls);
        if let Some(frame) = self.stack.last_mut() {
            frame.style = style.clone();
        }
        style
    }

    pub fn leave(&mut self) {
        self.stack.pop();
    }
}

impl Stylesheet {
    /// The text style of a margin box: the style of `body`, with the box's
    /// own declarations applied.
    pub fn margin_box_style(&self, margin_box: &MarginBox) -> Style {
        let body = Cascade::new(self).enter(Element {
            name: "body",
            id: None,
            classes: &[],
        });
        let mut style = body.inherit();
        let decls: Vec<&Decl> = margin_box.decls.iter().collect();
        apply_all(&mut style, body.font_size, &decls);
        style
    }
}

/// Applies declarations in order, later ones winning.
fn apply_all(style: &mut Style, parent_font_size: Units, decls: &[&Decl]) {
    // Font size first, because `em` in every other property refers to it.
    for decl in decls {
        if let Decl::FontSize(length) = decl {
            style.font_size = length.resolve(parent_font_size, parent_font_size);
        }
    }
    for decl in decls {
        apply(style, decl);
    }
}

fn apply(style: &mut Style, decl: &Decl) {
    let em = style.font_size;
    match decl {
        Decl::FontSize(_) => {}
        Decl::FontFamily(names) => style.font_family = names.clone(),
        Decl::FontWeight(weight) => style.font_weight = *weight,
        Decl::Italic(italic) => style.italic = *italic,
        Decl::Features(features) => style.features = features.clone(),
        Decl::LineHeightNumber(scaled) => style.line_height = LineHeight::Number(*scaled),
        Decl::LineHeightLength(length) => {
            style.line_height = LineHeight::Length(length.resolve(em, 0))
        }
        Decl::Color(color) => style.color = *color,
        Decl::Direction(direction) => style.direction = *direction,
        Decl::TextAlign(align) => style.text_align = *align,
        Decl::TextIndent(length) => style.text_indent = length.resolve(em, 0),
        Decl::Decoration(under, through) => {
            style.underline = *under;
            style.line_through = *through;
        }
        Decl::Orphans(n) => style.orphans = *n,
        Decl::Widows(n) => style.widows = *n,
        Decl::ListStyle(list_style) => style.list_style = *list_style,
        Decl::NumberDecimal(mark) => style.number_marks.decimal = mark.clone(),
        Decl::NumberGroup(mark) => style.number_marks.group = mark.clone(),
        Decl::NumberMinus(mark) => style.number_marks.minus = mark.clone(),
        Decl::Background(color) => style.background = *color,
        Decl::Margin(side, length) => style.margin.set(*side, length.map(|l| l.resolve(em, 0))),
        Decl::Padding(side, length) => style.padding.set(*side, length.resolve(em, 0)),
        Decl::Border(side, border) => style.border.set(
            *side,
            border.map(|(width, color)| Border {
                width: width.resolve(em, 0),
                color,
            }),
        ),
        Decl::Width(length) => style.width = size(*length, em),
        Decl::Height(length) => style.height = size(*length, em),
        Decl::BreakBefore(value) => style.break_before = *value,
        Decl::BreakAfter(value) => style.break_after = *value,
        Decl::BreakInsideAvoid(avoid) => style.break_inside_avoid = *avoid,
        Decl::PageLabel(label) => style.page_label = Some(*label),
        Decl::ColumnCount(count) => style.column_count = *count,
        Decl::ColumnGap(length) => style.column_gap = length.map(|l| l.resolve(em, 0)),
        Decl::ColumnBalance(balance) => style.column_balance = *balance,
        Decl::ColumnSpanAll(all) => style.column_span_all = *all,
    }
}

fn size(length: Option<crate::value::Length>, em: i64) -> Size {
    match length {
        None => Size::Auto,
        Some(length) if length.unit == Unit::Percent => Size::Percent(length.scaled),
        Some(length) => Size::Length(length.resolve(em, 0)),
    }
}
