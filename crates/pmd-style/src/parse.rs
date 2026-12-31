use std::rc::Rc;

use pmd_parser::{Error, is_directive_name, is_letter_or_digit};

use crate::value::{
    Break, Direction, Features, Length, ListStyle, Rgb, SCALE, Side, TextAlign, Unit, Units,
};
use crate::{
    ContentPart, CounterStyle, FontFace, MarginBox, MarginPosition, Page, PageLabel, Stylesheet,
};

/// One declaration, validated but not yet resolved against an element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Decl {
    FontFamily(Rc<[String]>),
    FontSize(Length),
    FontWeight(u16),
    Italic(bool),
    Features(Features),
    LineHeightNumber(i64),
    LineHeightLength(Length),
    Color(Rgb),
    Direction(Direction),
    TextAlign(TextAlign),
    TextIndent(Length),
    /// The lines of `text-decoration`: under the text, and through it.
    Decoration(bool, bool),
    Orphans(u32),
    Widows(u32),
    ListStyle(ListStyle),
    NumberDecimal(Rc<str>),
    NumberGroup(Rc<str>),
    NumberMinus(Rc<str>),
    Background(Option<Rgb>),
    /// `None` is `auto`.
    Margin(Side, Option<Length>),
    Padding(Side, Length),
    /// `None` is `none`.
    Border(Side, Option<(Length, Rgb)>),
    /// `None` is `auto`.
    Width(Option<Length>),
    Height(Option<Length>),
    BreakBefore(Break),
    BreakAfter(Break),
    BreakInsideAvoid(bool),
    PageLabel(PageLabel),
    ColumnCount(u32),
    /// `None` is `normal`.
    ColumnGap(Option<Length>),
    ColumnBalance(bool),
    ColumnSpanAll(bool),
}

/// One simple selector: `h1`, `.cover`, `#top` or a combination such as `h1.cover`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Compound {
    pub name: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

pub(crate) struct Rule {
    /// Compounds joined by the descendant combinator, outermost first.
    pub selector: Vec<Compound>,
    /// Counts of ids, classes and types.
    pub specificity: [u32; 3],
    pub decls: Rc<[Decl]>,
}

const ALL_SIDES: [Side; 4] = [Side::Top, Side::Bottom, Side::Start, Side::End];

struct Parser<'a> {
    src: &'a str,
    pos: usize,
    first_line: usize,
}

type Fail = (usize, &'static str, String);

/// Declarations as written: property, value and where the declaration starts.
type Decls<'a> = Vec<(&'a str, &'a str, usize)>;

/// A rule inside another rule: its name, where it starts and its declarations.
type Nested<'a> = (&'a str, usize, Decls<'a>);

fn bad(at: usize, message: impl Into<String>) -> Fail {
    (at, "bad-style", message.into())
}

/// Parses `src` into `sheet`. `first_line` is the file line of the first line of `src`.
pub(crate) fn parse_into(
    sheet: &mut Stylesheet,
    src: &str,
    first_line: usize,
) -> Result<(), Error> {
    let mut parser = Parser {
        src,
        pos: 0,
        first_line,
    };
    parser.sheet(sheet).map_err(|(at, code, message)| {
        let line = first_line
            + src.as_bytes()[..at.min(src.len())]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
        Error::new(line, code, message)
    })
}

impl<'a> Parser<'a> {
    fn line_at(&self, at: usize) -> usize {
        self.first_line
            + self.src.as_bytes()[..at]
                .iter()
                .filter(|&&b| b == b'\n')
                .count()
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    /// Skips whitespace and comments.
    fn skip(&mut self) -> Result<(), Fail> {
        loop {
            let rest = self.rest();
            let trimmed = rest.trim_start();
            self.pos += rest.len() - trimmed.len();
            if !trimmed.starts_with("/*") {
                return Ok(());
            }
            let end = trimmed
                .find("*/")
                .ok_or_else(|| bad(self.pos, "comment is never closed"))?;
            self.pos += end + 2;
        }
    }

    fn sheet(&mut self, sheet: &mut Stylesheet) -> Result<(), Fail> {
        loop {
            self.skip()?;
            if self.rest().is_empty() {
                return Ok(());
            }
            let start = self.pos;
            let open = self
                .rest()
                .find('{')
                .ok_or_else(|| bad(start, "expected a rule: `selector { ... }`"))?;
            let prelude = self.rest()[..open].trim();
            if prelude.contains(['}', ';']) {
                return Err(bad(start, "expected a rule: `selector { ... }`"));
            }
            self.pos += open + 1;
            let at_rule: Option<Vec<&str>> = prelude
                .strip_prefix('@')
                .map(|rule| rule.split_ascii_whitespace().collect());
            // Only `@page` may hold other rules: its margin boxes.
            let mut boxes: Vec<Nested<'a>> = Vec::new();
            let is_page = matches!(at_rule.as_deref(), Some(["page", ..] | ["page:first"]));
            let decls = self.block(is_page.then_some(&mut boxes))?;
            if let Some(at_rule) = at_rule {
                let into = match at_rule.as_slice() {
                    ["font-face"] => {
                        sheet
                            .fonts
                            .push(font_face(&decls, self.line_at(start), start)?);
                        continue;
                    }
                    ["page"] => {
                        page(&mut sheet.page, &decls)?;
                        &mut sheet.margin_boxes
                    }
                    ["page", ":first"] | ["page:first"] => {
                        if let Some((property, _, at)) = decls.first() {
                            let message =
                                format!("`@page :first` holds margin boxes only, not `{property}`");
                            return Err(bad(*at, message));
                        }
                        &mut sheet.first_page_boxes
                    }
                    _ => return Err(bad(start, format!("unknown rule `{prelude}`"))),
                };
                for (name, at, decls) in &boxes {
                    let (position, parsed) = margin_box(name, *at, decls, self.line_at(*at))?;
                    into[position as usize] = Some(parsed);
                }
                continue;
            }
            let mut parsed = Vec::new();
            for (property, value, at) in &decls {
                parsed.extend(declaration(property, value).map_err(|message| bad(*at, message))?);
            }
            let parsed: Rc<[Decl]> = parsed.into();
            for selector in prelude.split(',') {
                let selector =
                    parse_selector(selector.trim()).map_err(|message| bad(start, message))?;
                let specificity = selector.iter().fold([0; 3], |mut acc, c| {
                    acc[0] += u32::from(c.id.is_some());
                    acc[1] += c.classes.len() as u32;
                    acc[2] += u32::from(c.name.is_some());
                    acc
                });
                sheet.rules.push(Rule {
                    selector,
                    specificity,
                    decls: parsed.clone(),
                });
            }
        }
    }

    /// Parses the declarations after `{`, up to and including `}`. Rules
    /// found among them go to `nested`, if the block may hold any.
    fn block(&mut self, mut nested: Option<&mut Vec<Nested<'a>>>) -> Result<Decls<'a>, Fail> {
        let mut decls = Vec::new();
        loop {
            self.skip()?;
            let rest = self.rest();
            let at = self.pos;
            if rest.is_empty() {
                return Err(bad(at, "rule is never closed"));
            }
            if rest.starts_with('}') {
                self.pos += 1;
                return Ok(decls);
            }
            if rest.starts_with('@') {
                let Some(nested) = nested.as_deref_mut() else {
                    return Err(bad(at, "only `@page` may hold another rule"));
                };
                let open = rest
                    .find(['{', ';', '}'])
                    .filter(|&i| rest.as_bytes()[i] == b'{');
                let open = open.ok_or_else(|| bad(at, "expected `@name { ... }`"))?;
                self.pos += open + 1;
                let inner = self.block(None)?;
                nested.push((rest[1..open].trim(), at, inner));
                continue;
            }
            let colon = rest
                .find([':', ';', '{', '}'])
                .filter(|&i| rest.as_bytes()[i] == b':');
            let colon = colon.ok_or_else(|| bad(at, "expected `property: value;`"))?;
            let property = rest[..colon].trim();
            // The value runs to the next `;` or `}` outside quotes.
            let mut quoted = false;
            let end = rest[colon + 1..]
                .bytes()
                .position(|b| {
                    quoted ^= b == b'"';
                    !quoted && (b == b';' || b == b'}')
                })
                .ok_or_else(|| bad(at, "rule is never closed"))?;
            let value = rest[colon + 1..colon + 1 + end].trim();
            if value.is_empty() {
                return Err(bad(at, format!("`{property}` has no value")));
            }
            decls.push((property, value, at));
            self.pos += colon + 1 + end;
            if self.rest().starts_with(';') {
                self.pos += 1;
            }
        }
    }
}

/// Whether `name` can be the name of an element, which that of a directive is.
fn is_element(name: &str) -> bool {
    let part = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    let ascii = name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(part);
    ascii || is_directive_name(name)
}

/// Whether a selector can name the class or the id `name`: section 3.2 of
/// `LAYOUT.md`. Every such name is one in CSS too.
fn is_selected(name: &str) -> bool {
    let part = |c: char| c == '_' || is_letter_or_digit(c);
    name.starts_with(|c: char| part(c) && !c.is_ascii_digit())
        && name.chars().all(|c| part(c) || c == '-')
}

fn parse_selector(text: &str) -> Result<Vec<Compound>, String> {
    let mut out = Vec::new();
    for part in text.split_ascii_whitespace() {
        let mut compound = Compound::default();
        let first = part.find(['.', '#']).unwrap_or(part.len());
        if first > 0 {
            let name = &part[..first];
            if !is_element(name) {
                return Err(format!("`{part}` is not a supported selector"));
            }
            compound.name = Some(name.to_string());
        }
        let mut rest = &part[first..];
        while !rest.is_empty() {
            let end = rest[1..].find(['.', '#']).map_or(rest.len(), |i| i + 1);
            let (piece, tail) = rest.split_at(end);
            let name = &piece[1..];
            if !is_selected(name) {
                return Err(format!(
                    "`{part}` is not a supported selector: a class or an id in one is made of \
                     letters, digits, `_` and `-`, and does not start with `0` to `9` or `-`"
                ));
            }
            if piece.starts_with('#') {
                if compound.id.is_some() {
                    return Err(format!("`{part}` has two ids"));
                }
                compound.id = Some(name.to_string());
            } else {
                compound.classes.push(name.to_string());
            }
            rest = tail;
        }
        out.push(compound);
    }
    if out.is_empty() {
        return Err("a rule needs a selector".to_string());
    }
    Ok(out)
}

/// Parses a decimal number with at most four decimal places, scaled by [`SCALE`].
/// Returns the number and whatever follows it.
fn number(s: &str) -> Option<(i64, &str)> {
    let (negative, digits) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let whole_len = digits.bytes().take_while(u8::is_ascii_digit).count();
    let mut rest = &digits[whole_len..];
    let mut fraction = "";
    if let Some(after) = rest.strip_prefix('.') {
        let len = after.bytes().take_while(u8::is_ascii_digit).count();
        if len == 0 {
            return None;
        }
        fraction = &after[..len];
        rest = &after[len..];
    }
    if whole_len == 0 || whole_len > 9 || fraction.len() > 4 {
        return None;
    }
    let whole: i64 = digits[..whole_len].parse().ok()?;
    let frac: i64 = format!("{fraction:0<4}").parse().ok()?;
    let value = whole * SCALE + frac;
    Some((if negative { -value } else { value }, rest))
}

fn length(s: &str, percent: bool) -> Result<Length, String> {
    let (scaled, unit) = number(s).ok_or_else(|| format!("`{s}` is not a length"))?;
    let unit = match unit {
        "pt" => Unit::Pt,
        "in" => Unit::In,
        "px" => Unit::Px,
        "mm" => Unit::Mm,
        "cm" => Unit::Cm,
        "em" => Unit::Em,
        "%" if percent => Unit::Percent,
        "" if scaled == 0 => Unit::Pt,
        _ => return Err(format!("`{s}` is not a length this property accepts")),
    };
    Ok(Length { scaled, unit })
}

fn positive(s: &str, percent: bool) -> Result<Length, String> {
    let length = length(s, percent)?;
    if length.scaled < 0 {
        return Err(format!("`{s}` may not be negative"));
    }
    Ok(length)
}

fn color(s: &str) -> Result<Rgb, String> {
    let err = || format!("`{s}` is not a colour; write `#rgb` or `#rrggbb`");
    let hex = s.strip_prefix('#').ok_or_else(err)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(err());
    }
    let channel = |i: usize| -> u8 {
        match hex.len() {
            3 => u8::from_str_radix(&hex[i..i + 1], 16).unwrap_or(0) * 17,
            _ => u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or(0),
        }
    };
    match hex.len() {
        3 | 6 => Ok([channel(0), channel(1), channel(2)]),
        _ => Err(err()),
    }
}

fn quoted(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.is_empty() && !inner.contains(['"', '\\'])).then_some(inner)
}

/// A mark that a number is shown with: section 7.3 of `LAYOUT.md`.
fn number_mark(s: &str) -> Option<&str> {
    let plain = |ch: char| !ch.is_numeric() && !ch.is_control();
    quoted(s).filter(|mark| mark.chars().all(plain))
}

fn keyword<T: Copy>(s: &str, property: &str, options: &[(&str, T)]) -> Result<T, String> {
    options
        .iter()
        .find(|(name, _)| *name == s)
        .map(|(_, value)| *value)
        .ok_or_else(|| {
            let names: Vec<&str> = options.iter().map(|(name, _)| *name).collect();
            format!("`{property}` must be one of: {}", names.join(", "))
        })
}

fn weight(s: &str) -> Result<u16, String> {
    match s {
        "normal" => Ok(400),
        "bold" => Ok(700),
        _ => s
            .parse::<u16>()
            .ok()
            .filter(|w| (100..=900).contains(w) && w % 100 == 0 && s.len() == 3)
            .ok_or_else(|| format!("`{s}` is not a font weight; use 100 to 900 in hundreds")),
    }
}

fn border(s: &str) -> Result<Option<(Length, Rgb)>, String> {
    if s == "none" {
        return Ok(None);
    }
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    match parts.as_slice() {
        [width, "solid", colour] => Ok(Some((positive(width, false)?, color(colour)?))),
        _ => Err(format!(
            "`{s}` is not a border; write `none` or `<length> solid <colour>`"
        )),
    }
}

fn side_of(suffix: &str) -> Option<Side> {
    match suffix {
        "top" => Some(Side::Top),
        "bottom" => Some(Side::Bottom),
        "inline-start" => Some(Side::Start),
        "inline-end" => Some(Side::End),
        _ => None,
    }
}

fn margin_value(s: &str, side: Side) -> Result<Option<Length>, String> {
    match (s, side) {
        ("auto", Side::Start | Side::End) => Ok(None),
        ("auto", _) => Err("only start and end margins may be `auto`".to_string()),
        _ => length(s, false).map(Some),
    }
}

/// Splits a one- or two-value shorthand into (top and bottom, start and end).
fn pair<'a>(s: &'a str, property: &str) -> Result<(&'a str, &'a str), String> {
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    match parts.as_slice() {
        [all] => Ok((all, all)),
        [vertical, horizontal] => Ok((vertical, horizontal)),
        _ => Err(format!(
            "`{property}` takes one or two values: all sides, or top and bottom then start and end"
        )),
    }
}

fn features(s: &str) -> Result<Features, String> {
    if s == "normal" {
        return Ok(Rc::from([]));
    }
    let mut out = Vec::new();
    for item in s.split(',') {
        let mut parts = item.split_ascii_whitespace();
        let tag = parts
            .next()
            .and_then(quoted)
            .filter(|t| t.len() == 4 && t.is_ascii());
        let tag = tag.ok_or_else(|| {
            format!(
                "`{}` is not a feature; write a four-letter tag in quotes",
                item.trim()
            )
        })?;
        let value = match parts.next() {
            None | Some("on") => 1,
            Some("off") => 0,
            Some(n) => n
                .parse()
                .map_err(|_| format!("`{n}` is not a feature value"))?,
        };
        if parts.next().is_some() {
            return Err(format!("`{}` has too many parts", item.trim()));
        }
        let mut bytes = [0; 4];
        bytes.copy_from_slice(tag.as_bytes());
        out.push((bytes, value));
    }
    Ok(out.into())
}

/// Validates one declaration. Shorthands expand to several.
fn declaration(property: &str, value: &str) -> Result<Vec<Decl>, String> {
    let one = |decl| Ok(vec![decl]);
    let count = |s: &str| {
        s.parse::<u32>()
            .ok()
            .filter(|n| *n >= 1)
            .ok_or_else(|| format!("`{property}` must be a whole number of at least 1"))
    };
    let breaks = [
        ("auto", Break::Auto),
        ("page", Break::Page),
        ("column", Break::Column),
        ("avoid", Break::Avoid),
    ];
    match property {
        "font-family" => {
            let names: Option<Vec<String>> = value
                .split(',')
                .map(|n| quoted(n.trim()).map(str::to_string))
                .collect();
            one(Decl::FontFamily(
                names
                    .ok_or("`font-family` is a list of quoted names")?
                    .into(),
            ))
        }
        "font-size" => one(Decl::FontSize(positive(value, true)?)),
        "font-weight" => one(Decl::FontWeight(weight(value)?)),
        "font-style" => one(Decl::Italic(keyword(
            value,
            property,
            &[("normal", false), ("italic", true)],
        )?)),
        "font-feature-settings" => one(Decl::Features(features(value)?)),
        "line-height" => match number(value) {
            Some((scaled, "")) if scaled >= 0 => one(Decl::LineHeightNumber(scaled)),
            _ => one(Decl::LineHeightLength(positive(value, false)?)),
        },
        "color" => one(Decl::Color(color(value)?)),
        "direction" => one(Decl::Direction(keyword(
            value,
            property,
            &[("ltr", Direction::Ltr), ("rtl", Direction::Rtl)],
        )?)),
        "text-align" => one(Decl::TextAlign(keyword(
            value,
            property,
            &[
                ("start", TextAlign::Start),
                ("end", TextAlign::End),
                ("center", TextAlign::Center),
                ("justify", TextAlign::Justify),
            ],
        )?)),
        "text-indent" => one(Decl::TextIndent(length(value, false)?)),
        "text-decoration" => {
            // `none`, or one of the two lines, or both in either order.
            let words: Vec<&str> = value.split_ascii_whitespace().collect();
            let (under, through) = match words.as_slice() {
                ["none"] => (false, false),
                ["underline"] => (true, false),
                ["line-through"] => (false, true),
                ["underline", "line-through"] | ["line-through", "underline"] => (true, true),
                _ => {
                    let message = "`text-decoration` must be `none`, or `underline`, \
                                   `line-through` or the two";
                    return Err(message.to_string());
                }
            };
            one(Decl::Decoration(under, through))
        }
        "orphans" => one(Decl::Orphans(count(value)?)),
        "widows" => one(Decl::Widows(count(value)?)),
        "list-style-type" => one(Decl::ListStyle(keyword(
            value,
            property,
            &[
                ("disc", ListStyle::Disc),
                ("decimal", ListStyle::Decimal),
                ("none", ListStyle::None),
            ],
        )?)),
        "number-decimal" | "number-minus" | "number-group" => {
            let mark = match value {
                "none" if property == "number-group" => "",
                _ => number_mark(value)
                    .ok_or_else(|| format!("`{property}` is a quoted mark with no digit in it"))?,
            };
            one(match property {
                "number-decimal" => Decl::NumberDecimal(mark.into()),
                "number-minus" => Decl::NumberMinus(mark.into()),
                _ => Decl::NumberGroup(mark.into()),
            })
        }
        "background-color" => one(Decl::Background(if value == "transparent" {
            None
        } else {
            Some(color(value)?)
        })),
        "width" => one(Decl::Width(if value == "auto" {
            None
        } else {
            Some(positive(value, true)?)
        })),
        "height" => one(Decl::Height(if value == "auto" {
            None
        } else {
            Some(positive(value, false)?)
        })),
        "page-label" => one(Decl::PageLabel(page_label(value)?)),
        "column-count" => one(Decl::ColumnCount(count(value)?)),
        "column-gap" => one(Decl::ColumnGap(if value == "normal" {
            None
        } else {
            Some(positive(value, false)?)
        })),
        "column-fill" => one(Decl::ColumnBalance(keyword(
            value,
            property,
            &[("balance", true), ("auto", false)],
        )?)),
        "column-span" => one(Decl::ColumnSpanAll(keyword(
            value,
            property,
            &[("none", false), ("all", true)],
        )?)),
        "break-before" => one(Decl::BreakBefore(keyword(value, property, &breaks)?)),
        "break-after" => one(Decl::BreakAfter(keyword(value, property, &breaks)?)),
        "break-inside" => one(Decl::BreakInsideAvoid(keyword(
            value,
            property,
            &[("auto", false), ("avoid", true)],
        )?)),
        "margin" => {
            let (vertical, horizontal) = pair(value, property)?;
            Ok(vec![
                Decl::Margin(Side::Top, margin_value(vertical, Side::Top)?),
                Decl::Margin(Side::Bottom, margin_value(vertical, Side::Bottom)?),
                Decl::Margin(Side::Start, margin_value(horizontal, Side::Start)?),
                Decl::Margin(Side::End, margin_value(horizontal, Side::End)?),
            ])
        }
        "padding" => {
            let (vertical, horizontal) = pair(value, property)?;
            let (vertical, horizontal) = (positive(vertical, false)?, positive(horizontal, false)?);
            Ok(vec![
                Decl::Padding(Side::Top, vertical),
                Decl::Padding(Side::Bottom, vertical),
                Decl::Padding(Side::Start, horizontal),
                Decl::Padding(Side::End, horizontal),
            ])
        }
        "border" => {
            let border = border(value)?;
            Ok(ALL_SIDES
                .iter()
                .map(|side| Decl::Border(*side, border))
                .collect())
        }
        _ => {
            let sided = property
                .split_once('-')
                .and_then(|(group, suffix)| Some((group, side_of(suffix)?)));
            match sided {
                Some(("margin", side)) => one(Decl::Margin(side, margin_value(value, side)?)),
                Some(("padding", side)) => one(Decl::Padding(side, positive(value, false)?)),
                Some(("border", side)) => one(Decl::Border(side, border(value)?)),
                _ => Err(format!("unknown property `{property}`")),
            }
        }
    }
}

fn counter_style(name: &str, property: &str) -> Result<CounterStyle, String> {
    let styles = [
        ("decimal", CounterStyle::Decimal),
        ("lower-roman", CounterStyle::LowerRoman),
        ("upper-roman", CounterStyle::UpperRoman),
    ];
    keyword(name, property, &styles)
}

/// `page-label`: a counter style, then the number the first page takes.
fn page_label(value: &str) -> Result<PageLabel, String> {
    let mut words = value.split_ascii_whitespace();
    let style = counter_style(words.next().unwrap_or(""), "page-label")?;
    let start = match words.next() {
        None => 1,
        Some(word) => word
            .parse::<u64>()
            .ok()
            .filter(|start| word.bytes().all(|b| b.is_ascii_digit()) && *start >= 1)
            .filter(|start| *start <= 999_999)
            .ok_or_else(|| format!("`{word}` is not a page number from 1 to 999999"))?,
    };
    if words.next().is_some() {
        return Err("`page-label` takes a style and at most one number".into());
    }
    Ok(PageLabel { style, start })
}

/// The parts of a margin box's `content`.
fn content(value: &str) -> Result<Vec<ContentPart>, String> {
    if value == "none" {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    let mut rest = value;
    while !rest.is_empty() {
        let after = if let Some(text) = rest.strip_prefix('"') {
            let (text, after) = text
                .split_once('"')
                .ok_or("a string in `content` is never closed")?;
            if text.contains(['\\', '\n']) {
                return Err("a string in `content` may not hold a backslash or a line end".into());
            }
            parts.push(ContentPart::Text(text.to_string()));
            after
        } else if let Some(call) = rest.strip_prefix("counter(") {
            let (arguments, after) = call.split_once(')').ok_or("`counter(` is never closed")?;
            let (name, style) = match arguments.split_once(',') {
                Some((name, style)) => (name.trim(), Some(counter_style(style.trim(), "counter")?)),
                None => (arguments.trim(), None),
            };
            parts.push(match name {
                "page" => ContentPart::Page(style),
                "pages" => ContentPart::Pages(style),
                other => return Err(format!("unknown counter `{other}`: use `page` or `pages`")),
            });
            after
        } else if let Some(call) = rest.strip_prefix("meta(") {
            let (key, after) = call.split_once(')').ok_or("`meta(` is never closed")?;
            let key = key.trim();
            if key.is_empty() || key.contains(|c: char| c.is_whitespace() || c == ':') {
                return Err(format!("`{key}` is not a meta key"));
            }
            parts.push(ContentPart::Meta(key.to_string()));
            after
        } else {
            return Err(format!(
                "`content` is `none`, or strings, `counter(...)` and `meta(...)`, not `{rest}`"
            ));
        };
        if !after.is_empty() && !after.starts_with(|c: char| c.is_ascii_whitespace()) {
            return Err("the parts of `content` are separated by spaces".into());
        }
        rest = after.trim_start();
    }
    Ok(parts)
}

/// One margin box of `@page`, such as `@bottom-center { content: counter(page); }`.
fn margin_box(
    name: &str,
    at: usize,
    decls: &[(&str, &str, usize)],
    line: usize,
) -> Result<(MarginPosition, MarginBox), Fail> {
    let position = MarginPosition::named(name)
        .ok_or_else(|| bad(at, format!("unknown margin box `@{name}`")))?;
    let mut parts = None;
    let mut parsed = Vec::new();
    for (property, value, at) in decls {
        let fail = |message: String| bad(*at, message);
        match *property {
            "content" => parts = Some(content(value).map_err(fail)?),
            "font-family"
            | "font-size"
            | "font-weight"
            | "font-style"
            | "font-feature-settings"
            | "line-height"
            | "color"
            | "text-decoration" => parsed.extend(declaration(property, value).map_err(fail)?),
            other => return Err(fail(format!("`{other}` may not be set on a margin box"))),
        }
    }
    let content = parts.ok_or_else(|| bad(at, format!("`@{name}` needs `content`")))?;
    let margin_box = MarginBox {
        line,
        content,
        decls: parsed.into(),
    };
    Ok((position, margin_box))
}

fn font_face(decls: &[(&str, &str, usize)], line: usize, at: usize) -> Result<FontFace, Fail> {
    let (mut family, mut asset, mut weight_value, mut italic) = (None, None, 400, false);
    for (property, value, at) in decls {
        let fail = |message: String| bad(*at, message);
        match *property {
            "font-family" => {
                family = Some(
                    quoted(value)
                        .ok_or_else(|| fail("`font-family` is one quoted name".into()))?
                        .to_string(),
                )
            }
            "src" => {
                let id = value
                    .strip_prefix("url(asset:")
                    .and_then(|v| v.strip_suffix(')'))
                    .filter(|id| !id.is_empty());
                asset = Some(
                    id.ok_or_else(|| fail("`src` must be `url(asset:<id>)`".into()))?
                        .to_string(),
                );
            }
            "font-weight" => weight_value = weight(value).map_err(fail)?,
            "font-style" => {
                italic = keyword(value, property, &[("normal", false), ("italic", true)])
                    .map_err(fail)?
            }
            other => return Err(fail(format!("unknown property `{other}` in `@font-face`"))),
        }
    }
    match (family, asset) {
        (Some(family), Some(asset)) => Ok(FontFace {
            line,
            family,
            asset,
            weight: weight_value,
            italic,
        }),
        _ => Err(bad(at, "`@font-face` needs `font-family` and `src`")),
    }
}

fn page(page: &mut Page, decls: &[(&str, &str, usize)]) -> Result<(), Fail> {
    let fixed = |s: &str| -> Result<Units, String> {
        let length = positive(s, false)?;
        if length.unit == Unit::Em {
            return Err("page lengths may not use `em`".to_string());
        }
        Ok(length.resolve(0, 0))
    };
    for (property, value, at) in decls {
        let fail = |message: String| bad(*at, message);
        let parts: Vec<&str> = value.split_ascii_whitespace().collect();
        match *property {
            "size" => {
                let (size, landscape) = match parts.as_slice() {
                    [rest @ .., "landscape"] if !rest.is_empty() => (rest, true),
                    all => (all, false),
                };
                let (width, height) = match size {
                    ["A4"] => (fixed("210mm"), fixed("297mm")),
                    ["A5"] => (fixed("148mm"), fixed("210mm")),
                    ["letter"] => (fixed("8.5in"), fixed("11in")),
                    ["legal"] => (fixed("8.5in"), fixed("14in")),
                    [width, height] => (fixed(width), fixed(height)),
                    _ => {
                        return Err(fail(
                            "`size` is `A4`, `A5`, `letter`, `legal` or two lengths".into(),
                        ));
                    }
                };
                let (width, height) = (width.map_err(fail)?, height.map_err(fail)?);
                (page.width, page.height) = if landscape {
                    (height, width)
                } else {
                    (width, height)
                };
            }
            "margin" => {
                let values: Result<Vec<Units>, String> = parts.iter().map(|p| fixed(p)).collect();
                let v = values.map_err(fail)?;
                // CSS order: top, right, bottom, left.
                let [top, right, bottom, left] = match v.as_slice() {
                    [a] => [*a; 4],
                    [a, b] => [*a, *b, *a, *b],
                    [a, b, c] => [*a, *b, *c, *b],
                    [a, b, c, d] => [*a, *b, *c, *d],
                    _ => return Err(fail("`margin` takes one to four lengths".into())),
                };
                (
                    page.margin_top,
                    page.margin_right,
                    page.margin_bottom,
                    page.margin_left,
                ) = (top, right, bottom, left);
            }
            other => return Err(fail(format!("unknown property `{other}` in `@page`"))),
        }
    }
    Ok(())
}
