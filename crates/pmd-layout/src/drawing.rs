//! Reads an SVG image as shapes that a PDF file can draw.
//!
//! Only part of SVG is read: the shapes `rect`, `circle`, `ellipse`, `line`,
//! `polyline`, `polygon` and `path`, in groups, with plain colours, strokes,
//! opacities and transforms. Anything else that would change what is seen is
//! refused, and never left out without a word.

use std::f64::consts::PI;
use std::fmt::Write;

/// Why an image was not read.
#[derive(Debug, PartialEq)]
pub(crate) enum Refusal {
    /// The image is not well formed.
    Bad(String),
    /// The image uses a part of SVG that is not read.
    Unsupported(String),
}

fn bad(what: impl Into<String>) -> Refusal {
    Refusal::Bad(what.into())
}

fn unsupported(what: impl Into<String>) -> Refusal {
    Refusal::Unsupported(what.into())
}

/// The shapes of an SVG image.
#[derive(Debug)]
pub(crate) struct Drawing {
    /// The size of the box the shapes are in, in the image's own units.
    pub width: f64,
    pub height: f64,
    /// Whether the box takes the shape of the place it is given. If not, it
    /// keeps its own shape and sits in the middle.
    pub stretch: bool,
    /// What draws the shapes, as PDF writes it, in a box whose corner at the
    /// bottom left is the origin.
    pub content: String,
    /// The opacities in use, of fills and of strokes. The content names
    /// them `G0`, `G1` and so on.
    pub opacities: Vec<(String, String)>,
}

/// Writes a number as PDF reads it, with at most `places` decimals.
pub(crate) fn number(value: f64, places: usize) -> String {
    let mut text = format!("{value:.places$}");
    if text.contains('.') {
        text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
    }
    if text == "-0" {
        text.remove(0);
    }
    text
}

/// An element with its attributes as they are written.
struct Element<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    children: Vec<Element<'a>>,
}

impl<'a> Element<'a> {
    fn attr(&self, name: &str) -> Option<&'a str> {
        let found = self.attrs.iter().find(|(key, _)| *key == name);
        found.map(|(_, value)| value.trim())
    }
}

/// Reads the elements of an XML document. Text, comments and instructions
/// are passed over.
fn tree(text: &str) -> Option<Element<'_>> {
    let mut open: Vec<Element<'_>> = Vec::new();
    let mut root = None;
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        rest = &rest[start..];
        let skip = [("<!--", "-->"), ("<![CDATA[", "]]>"), ("<?", "?>")];
        let skipped = skip.iter().find(|(from, _)| rest.starts_with(from));
        if let Some((from, to)) = skipped {
            let inside = &rest[from.len()..];
            rest = &inside[inside.find(to)? + to.len()..];
            continue;
        }
        if let Some(declaration) = rest.strip_prefix("<!") {
            // A declaration with definitions of its own is not read.
            let end = declaration.find('>')?;
            if declaration[..end].contains('[') {
                return None;
            }
            rest = &declaration[end + 1..];
            continue;
        }
        let mut done = None;
        if let Some(closing) = rest.strip_prefix("</") {
            let end = closing.find('>')?;
            let element = open.pop()?;
            if element.name != closing[..end].trim_end() {
                return None;
            }
            done = Some(element);
            rest = &closing[end + 1..];
        } else {
            let tag = &rest[1..];
            let end = tag.find(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')?;
            let (name, mut at) = tag.split_at(end);
            let mut attrs = Vec::new();
            let empty = loop {
                at = at.trim_start();
                if let Some(after) = at.strip_prefix("/>") {
                    at = after;
                    break true;
                }
                if let Some(after) = at.strip_prefix('>') {
                    at = after;
                    break false;
                }
                let (key, value) = at.split_once('=')?;
                let (key, value) = (key.trim_end(), value.trim_start());
                let odd = |ch: char| ch.is_whitespace() || "<>/\"'".contains(ch);
                let quote = value.chars().next().filter(|ch| "\"'".contains(*ch))?;
                let end = value[1..].find(quote)?;
                if key.is_empty() || key.contains(odd) {
                    return None;
                }
                attrs.push((key, &value[1..=end]));
                at = &value[end + 2..];
            };
            let element = Element {
                name,
                attrs,
                children: Vec::new(),
            };
            if name.is_empty() || open.len() >= 64 || (open.is_empty() && root.is_some()) {
                return None;
            }
            if empty {
                done = Some(element);
            } else {
                open.push(element);
            }
            rest = at;
        }
        if let Some(element) = done {
            match open.last_mut() {
                Some(parent) => parent.children.push(element),
                None => root = Some(element),
            }
        }
    }
    open.is_empty().then_some(root)?
}

/// Reads the numbers of an attribute, one after another.
struct Numbers<'a> {
    rest: &'a str,
}

impl<'a> Numbers<'a> {
    fn new(text: &'a str) -> Self {
        Numbers { rest: text }
    }

    /// Passes over white space and commas. Says whether anything is left.
    fn more(&mut self) -> bool {
        let between = |ch: char| ch.is_ascii_whitespace() || ch == ',';
        self.rest = self.rest.trim_start_matches(between);
        !self.rest.is_empty()
    }

    fn number(&mut self) -> Option<f64> {
        self.more();
        let bytes = self.rest.as_bytes();
        let digits = |mut at: usize| {
            while bytes.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
            at
        };
        let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let mut end = digits(start);
        let whole = end - start;
        if bytes.get(end) == Some(&b'.') {
            end = digits(end + 1);
            if whole == 0 && end == start + 1 {
                return None;
            }
        } else if whole == 0 {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
            let exponent = digits(end + 1 + sign);
            // Not an exponent: the unit `em`, for one.
            if exponent > end + 1 + sign {
                end = exponent;
            }
        }
        let value: f64 = self.rest[..end].parse().ok()?;
        self.rest = &self.rest[end..];
        (value.abs() <= 1e9).then_some(value)
    }

    /// One of the two flags of an arc, which may be written with no space
    /// after it.
    fn flag(&mut self) -> Option<bool> {
        self.more();
        let flag = self.rest.strip_prefix(['0', '1'])?;
        let set = self.rest.starts_with('1');
        self.rest = flag;
        Some(set)
    }

    fn letter(&mut self) -> Option<char> {
        let letter = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        Some(letter)
    }

    /// All the numbers that are left. `None` if something else is there.
    fn all(mut self) -> Option<Vec<f64>> {
        let mut numbers = Vec::new();
        while self.more() {
            numbers.push(self.number()?);
        }
        Some(numbers)
    }
}

/// A length in the image's units. `whole` is what a percentage is of.
fn length(text: &str, whole: Option<f64>) -> Result<f64, Refusal> {
    let mut numbers = Numbers::new(text);
    let value = numbers
        .number()
        .ok_or_else(|| bad(format!("`{text}` is not a length")))?;
    let scale = match (numbers.rest, whole) {
        ("" | "px", _) => 1.0,
        ("pt", _) => 4.0 / 3.0,
        ("in", _) => 96.0,
        ("mm", _) => 96.0 / 25.4,
        ("cm", _) => 96.0 / 2.54,
        ("%", Some(whole)) => whole / 100.0,
        _ => return Err(unsupported(format!("the length `{text}`"))),
    };
    Ok(value * scale)
}

const NAMED: [(&str, [u8; 3]); 20] = [
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [255, 0, 0]),
    ("green", [0, 128, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("aqua", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("fuchsia", [255, 0, 255]),
    ("gray", [128, 128, 128]),
    ("grey", [128, 128, 128]),
    ("silver", [192, 192, 192]),
    ("maroon", [128, 0, 0]),
    ("olive", [128, 128, 0]),
    ("lime", [0, 255, 0]),
    ("navy", [0, 0, 128]),
    ("purple", [128, 0, 128]),
    ("teal", [0, 128, 128]),
    ("orange", [255, 165, 0]),
];

fn color(text: &str) -> Result<[u8; 3], Refusal> {
    let refuse = || unsupported(format!("the colour `{text}`"));
    if let Some(hex) = text.strip_prefix('#') {
        let digit = |at: usize| u8::from_str_radix(hex.get(at..at + 1)?, 16).ok();
        let pair = |at: usize| Some(digit(at)? * 16 + digit(at + 1)?);
        let color = match hex.len() {
            3 => digit(0)
                .zip(digit(1))
                .zip(digit(2))
                .map(|((r, g), b)| [r * 17, g * 17, b * 17]),
            6 => pair(0)
                .zip(pair(2))
                .zip(pair(4))
                .map(|((r, g), b)| [r, g, b]),
            _ => None,
        };
        return color.ok_or_else(refuse);
    }
    if let Some(parts) = text
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut color = [0u8; 3];
        let mut parts = Numbers::new(parts);
        for part in &mut color {
            let value = parts.number().ok_or_else(refuse)?;
            let value = match parts.rest.strip_prefix('%') {
                Some(rest) => {
                    parts.rest = rest;
                    value * 2.55
                }
                None => value,
            };
            *part = value.round().clamp(0.0, 255.0) as u8;
        }
        return if parts.more() {
            Err(refuse())
        } else {
            Ok(color)
        };
    }
    let lower = text.to_ascii_lowercase();
    let named = NAMED.iter().find(|(name, _)| *name == lower);
    named.map(|(_, color)| *color).ok_or_else(refuse)
}

/// A number from nought to one, which may be written as a percentage.
fn share(text: &str) -> Result<f64, Refusal> {
    let mut numbers = Numbers::new(text);
    let value = numbers
        .number()
        .ok_or_else(|| bad(format!("`{text}` is not an opacity")))?;
    let value = match numbers.rest {
        "" => value,
        "%" => value / 100.0,
        _ => return Err(bad(format!("`{text}` is not an opacity"))),
    };
    Ok(value.clamp(0.0, 1.0))
}

/// How shapes are painted. An element passes all of it on to its children.
#[derive(Clone)]
struct Paint {
    fill: Option<[u8; 3]>,
    stroke: Option<[u8; 3]>,
    /// What `currentColor` stands for.
    color: [u8; 3],
    stroke_width: f64,
    fill_opacity: f64,
    stroke_opacity: f64,
    even_odd: bool,
    cap: u8,
    join: u8,
    miter: f64,
    dashes: Vec<f64>,
    dash_offset: f64,
    hidden: bool,
}

/// Properties that change what is seen and are not read.
const REFUSED: [&str; 13] = [
    "clip-path",
    "mask",
    "filter",
    "marker",
    "marker-start",
    "marker-mid",
    "marker-end",
    "paint-order",
    "vector-effect",
    "mix-blend-mode",
    "isolation",
    "transform-origin",
    "transform-box",
];

impl Paint {
    fn new() -> Self {
        Paint {
            fill: Some([0, 0, 0]),
            stroke: None,
            color: [0, 0, 0],
            stroke_width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            even_odd: false,
            cap: 0,
            join: 0,
            miter: 4.0,
            dashes: Vec::new(),
            dash_offset: 0.0,
            hidden: false,
        }
    }

    fn paint(&self, value: &str) -> Result<Option<[u8; 3]>, Refusal> {
        match value {
            "none" | "transparent" => Ok(None),
            "currentColor" | "currentcolor" => Ok(Some(self.color)),
            _ if value.starts_with("url(") => Err(unsupported("a gradient or a pattern")),
            _ => color(value).map(Some),
        }
    }

    /// Sets a property. Names that say nothing about painting are passed over.
    fn set(&mut self, name: &str, value: &str) -> Result<(), Refusal> {
        if value == "inherit" {
            return Ok(());
        }
        let keyword = |options: &[&str]| {
            let found = options.iter().position(|option| *option == value);
            found.ok_or_else(|| unsupported(format!("`{name}: {value}`")))
        };
        match name {
            "fill" => self.fill = self.paint(value)?,
            "stroke" => self.stroke = self.paint(value)?,
            "color" => self.color = color(value)?,
            "stroke-width" => self.stroke_width = length(value, None)?,
            "fill-opacity" => self.fill_opacity = share(value)?,
            "stroke-opacity" => self.stroke_opacity = share(value)?,
            "fill-rule" => self.even_odd = keyword(&["nonzero", "evenodd"])? == 1,
            "stroke-linecap" => self.cap = keyword(&["butt", "round", "square"])? as u8,
            "stroke-linejoin" => self.join = keyword(&["miter", "round", "bevel"])? as u8,
            "stroke-miterlimit" => self.miter = length(value, None)?,
            "stroke-dashoffset" => self.dash_offset = length(value, None)?,
            "stroke-dasharray" => {
                let dashes = match value {
                    "none" => Some(Vec::new()),
                    _ => Numbers::new(value).all(),
                };
                let dashes = dashes.filter(|dashes| dashes.iter().all(|dash| *dash >= 0.0));
                self.dashes =
                    dashes.ok_or_else(|| bad(format!("`{value}` is not a list of dashes")))?;
            }
            "visibility" => self.hidden = keyword(&["visible", "hidden", "collapse"])? != 0,
            _ if REFUSED.contains(&name) && value != "none" && value != "normal" => {
                return Err(unsupported(format!("`{name}`")));
            }
            _ => {}
        }
        Ok(())
    }
}

/// The matrices that a `transform` attribute stands for, in its order.
fn transforms(text: &str) -> Result<Vec<[f64; 6]>, Refusal> {
    let wrong = || bad(format!("`{text}` is not a transform"));
    let mut matrices = Vec::new();
    let mut rest = text.trim_start_matches([' ', ',', '\t', '\n', '\r']);
    while !rest.is_empty() {
        let (name, after) = rest.split_once('(').ok_or_else(wrong)?;
        let (inside, after) = after.split_once(')').ok_or_else(wrong)?;
        let n = Numbers::new(inside).all().ok_or_else(wrong)?;
        let turn = |degrees: f64| degrees.to_radians().sin_cos();
        let matrix = match (name.trim(), n.as_slice()) {
            ("matrix", &[a, b, c, d, e, f]) => [a, b, c, d, e, f],
            ("translate", &[x]) => [1.0, 0.0, 0.0, 1.0, x, 0.0],
            ("translate", &[x, y]) => [1.0, 0.0, 0.0, 1.0, x, y],
            ("scale", &[s]) => [s, 0.0, 0.0, s, 0.0, 0.0],
            ("scale", &[x, y]) => [x, 0.0, 0.0, y, 0.0, 0.0],
            ("rotate", &[angle]) => {
                let (sin, cos) = turn(angle);
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            ("rotate", &[angle, x, y]) => {
                let (sin, cos) = turn(angle);
                [
                    cos,
                    sin,
                    -sin,
                    cos,
                    x - cos * x + sin * y,
                    y - sin * x - cos * y,
                ]
            }
            ("skewX", &[angle]) => [1.0, 0.0, angle.to_radians().tan(), 1.0, 0.0, 0.0],
            ("skewY", &[angle]) => [1.0, angle.to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return Err(wrong()),
        };
        matrices.push(matrix);
        rest = after.trim_start_matches([' ', ',', '\t', '\n', '\r']);
    }
    Ok(matrices)
}

/// How far the handles of a curve are from its ends, for a quarter of a
/// circle of radius one.
const QUARTER: f64 = 0.552_284_749_830_793_6;

/// The outline of a shape, as PDF writes it.
#[derive(Default)]
struct Outline {
    ops: String,
    start: (f64, f64),
    at: (f64, f64),
    open: bool,
}

impl Outline {
    fn put(&mut self, numbers: &[f64], op: &str) {
        for value in numbers {
            self.ops.push_str(&number(*value, 4));
            self.ops.push(' ');
        }
        self.ops.push_str(op);
        self.ops.push('\n');
    }

    fn move_to(&mut self, x: f64, y: f64) {
        self.put(&[x, y], "m");
        (self.start, self.at, self.open) = ((x, y), (x, y), true);
    }

    /// A part drawn after a closed one starts where that one started.
    fn begin(&mut self) {
        if !self.open {
            self.move_to(self.start.0, self.start.1);
        }
    }

    fn line_to(&mut self, x: f64, y: f64) {
        self.begin();
        self.put(&[x, y], "l");
        self.at = (x, y);
    }

    fn curve_to(&mut self, a: (f64, f64), b: (f64, f64), to: (f64, f64)) {
        self.begin();
        self.put(&[a.0, a.1, b.0, b.1, to.0, to.1], "c");
        self.at = to;
    }

    fn close(&mut self) {
        if self.open {
            self.ops.push_str("h\n");
        }
        (self.at, self.open) = (self.start, false);
    }

    /// An arc of an ellipse from where the outline is to `to`, as SVG
    /// describes arcs: by its radii, its turn, and which of four arcs it is.
    fn arc_to(&mut self, radii: (f64, f64), turn: f64, large: bool, sweep: bool, to: (f64, f64)) {
        let (from, (mut rx, mut ry)) = (self.at, (radii.0.abs(), radii.1.abs()));
        if from == to {
            return;
        }
        if rx == 0.0 || ry == 0.0 {
            return self.line_to(to.0, to.1);
        }
        let (sin, cos) = turn.to_radians().sin_cos();
        let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
        let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        // Radii that are too small to reach are made greater.
        let reach = (x1 / rx).powi(2) + (y1 / ry).powi(2);
        if reach > 1.0 {
            (rx, ry) = (rx * reach.sqrt(), ry * reach.sqrt());
        }
        let below = (rx * y1).powi(2) + (ry * x1).powi(2);
        let root = (((rx * ry).powi(2) - below) / below).max(0.0).sqrt();
        let root = if large == sweep { -root } else { root };
        let (cx1, cy1) = (root * rx * y1 / ry, -root * ry * x1 / rx);
        let centre = (
            cos * cx1 - sin * cy1 + (from.0 + to.0) / 2.0,
            sin * cx1 + cos * cy1 + (from.1 + to.1) / 2.0,
        );
        let angle =
            |u: (f64, f64), v: (f64, f64)| (u.0 * v.1 - u.1 * v.0).atan2(u.0 * v.0 + u.1 * v.1);
        let first = ((x1 - cx1) / rx, (y1 - cy1) / ry);
        let last = ((-x1 - cx1) / rx, (-y1 - cy1) / ry);
        let start = angle((1.0, 0.0), first);
        let mut around = angle(first, last);
        if !sweep && around > 0.0 {
            around -= 2.0 * PI;
        } else if sweep && around < 0.0 {
            around += 2.0 * PI;
        }
        // No part of the arc is more than a quarter of the way around.
        let parts = (around.abs() / (PI / 2.0) - 1e-9).ceil().max(1.0);
        let step = around / parts;
        let handle = 4.0 / 3.0 * (step / 4.0).tan();
        let point = |angle: f64| {
            let (s, c) = angle.sin_cos();
            let place = (
                centre.0 + rx * cos * c - ry * sin * s,
                centre.1 + rx * sin * c + ry * cos * s,
            );
            let going = (-rx * cos * s - ry * sin * c, -rx * sin * s + ry * cos * c);
            (place, going)
        };
        for part in 0..parts as usize {
            let (from_angle, to_angle) =
                (start + step * part as f64, start + step * (part + 1) as f64);
            let ((p1, d1), (p2, d2)) = (point(from_angle), point(to_angle));
            let end = if part + 1 == parts as usize { to } else { p2 };
            self.curve_to(
                (p1.0 + handle * d1.0, p1.1 + handle * d1.1),
                (p2.0 - handle * d2.0, p2.1 - handle * d2.1),
                end,
            );
        }
    }

    fn ellipse(&mut self, cx: f64, cy: f64, rx: f64, ry: f64) {
        let (kx, ky) = (rx * QUARTER, ry * QUARTER);
        self.move_to(cx + rx, cy);
        self.curve_to((cx + rx, cy + ky), (cx + kx, cy + ry), (cx, cy + ry));
        self.curve_to((cx - kx, cy + ry), (cx - rx, cy + ky), (cx - rx, cy));
        self.curve_to((cx - rx, cy - ky), (cx - kx, cy - ry), (cx, cy - ry));
        self.curve_to((cx + kx, cy - ry), (cx + rx, cy - ky), (cx + rx, cy));
        self.close();
    }

    fn rect(&mut self, x: f64, y: f64, width: f64, height: f64, rx: f64, ry: f64) {
        if rx <= 0.0 || ry <= 0.0 {
            self.put(&[x, y, width, height], "re");
            return;
        }
        let (right, bottom) = (x + width, y + height);
        let (kx, ky) = (rx * (1.0 - QUARTER), ry * (1.0 - QUARTER));
        self.move_to(x + rx, y);
        self.line_to(right - rx, y);
        self.curve_to((right - kx, y), (right, y + ky), (right, y + ry));
        self.line_to(right, bottom - ry);
        self.curve_to(
            (right, bottom - ky),
            (right - kx, bottom),
            (right - rx, bottom),
        );
        self.line_to(x + rx, bottom);
        self.curve_to((x + kx, bottom), (x, bottom - ky), (x, bottom - ry));
        self.line_to(x, y + ry);
        self.curve_to((x, y + ky), (x + kx, y), (x + rx, y));
        self.close();
    }

    /// The `d` attribute of a `path`.
    fn path(&mut self, data: &str) -> Option<()> {
        let mut numbers = Numbers::new(data);
        // The handle before the point the outline is at, for the commands
        // that mirror it: of a curve with two handles, and with one.
        let mut cubic: Option<(f64, f64)> = None;
        let mut quadratic: Option<(f64, f64)> = None;
        let mut first = true;
        while numbers.more() {
            let letter = numbers.letter()?;
            let (command, relative) = (letter.to_ascii_uppercase(), letter.is_ascii_lowercase());
            if first && command != 'M' {
                return None;
            }
            first = false;
            if command == 'Z' {
                self.close();
                (cubic, quadratic) = (None, None);
                continue;
            }
            let mut again = false;
            loop {
                let (ox, oy) = if relative { self.at } else { (0.0, 0.0) };
                let pair = |numbers: &mut Numbers<'_>| {
                    Some((ox + numbers.number()?, oy + numbers.number()?))
                };
                let (mut next_cubic, mut next_quadratic) = (None, None);
                match command {
                    'M' if !again => {
                        let to = pair(&mut numbers)?;
                        self.move_to(to.0, to.1);
                    }
                    'M' | 'L' => {
                        let to = pair(&mut numbers)?;
                        self.line_to(to.0, to.1);
                    }
                    'H' => self.line_to(ox + numbers.number()?, self.at.1),
                    'V' => self.line_to(self.at.0, oy + numbers.number()?),
                    'C' | 'S' => {
                        let mirrored = cubic.map_or(self.at, |handle| {
                            (2.0 * self.at.0 - handle.0, 2.0 * self.at.1 - handle.1)
                        });
                        let a = if command == 'C' {
                            pair(&mut numbers)?
                        } else {
                            mirrored
                        };
                        let (b, to) = (pair(&mut numbers)?, pair(&mut numbers)?);
                        self.curve_to(a, b, to);
                        next_cubic = Some(b);
                    }
                    'Q' | 'T' => {
                        let mirrored = quadratic.map_or(self.at, |handle| {
                            (2.0 * self.at.0 - handle.0, 2.0 * self.at.1 - handle.1)
                        });
                        let handle = if command == 'Q' {
                            pair(&mut numbers)?
                        } else {
                            mirrored
                        };
                        let (from, to) = (self.at, pair(&mut numbers)?);
                        // The same curve with two handles.
                        let toward = |end: (f64, f64)| {
                            (
                                end.0 + 2.0 / 3.0 * (handle.0 - end.0),
                                end.1 + 2.0 / 3.0 * (handle.1 - end.1),
                            )
                        };
                        self.curve_to(toward(from), toward(to), to);
                        next_quadratic = Some(handle);
                    }
                    'A' => {
                        let radii = (numbers.number()?, numbers.number()?);
                        let turn = numbers.number()?;
                        let (large, sweep) = (numbers.flag()?, numbers.flag()?);
                        let to = pair(&mut numbers)?;
                        self.begin();
                        self.arc_to(radii, turn, large, sweep, to);
                    }
                    _ => return None,
                }
                (cubic, quadratic) = (next_cubic, next_quadratic);
                again = true;
                let digit = |ch: char| ch.is_ascii_digit() || "+-.".contains(ch);
                if !numbers.more() || !numbers.rest.starts_with(digit) {
                    break;
                }
            }
        }
        Some(())
    }
}

/// Writes the shapes of the elements as they are read.
struct Writer {
    content: String,
    opacities: Vec<(String, String)>,
    /// The size of the box, which percentages are of.
    size: (f64, f64),
}

impl Writer {
    fn element(
        &mut self,
        element: &Element<'_>,
        inherited: &Paint,
        root: bool,
    ) -> Result<(), Refusal> {
        let name = element.name;
        if matches!(name, "title" | "desc" | "metadata" | "defs") {
            return Ok(());
        }
        let mut paint = inherited.clone();
        let (mut opacity, mut shown) = (1.0, true);
        let style = element.attr("style").unwrap_or("");
        let declared = style.split(';').filter_map(|part| part.split_once(':'));
        let attrs = element.attrs.iter().copied();
        // What the `style` attribute says comes last, so it wins.
        for (key, value) in attrs.chain(declared) {
            let (key, value) = (key.trim(), value.trim());
            match key {
                "opacity" => opacity = share(value)?,
                "display" => shown = value != "none",
                _ => paint.set(key, value)?,
            }
        }
        if !shown {
            return Ok(());
        }
        let matrices = element
            .attr("transform")
            .map_or(Ok(Vec::new()), transforms)?;
        let place = |content: &mut String| {
            content.push_str("q\n");
            for matrix in &matrices {
                for value in matrix {
                    content.push_str(&number(*value, 6));
                    content.push(' ');
                }
                content.push_str("cm\n");
            }
        };

        if name == "g" || (name == "svg" && root) {
            if opacity != 1.0 {
                return Err(unsupported("the opacity of a group"));
            }
            place(&mut self.content);
            for child in &element.children {
                self.element(child, &paint, false)?;
            }
            self.content.push_str("Q\n");
            return Ok(());
        }

        let (width, height) = self.size;
        let get = |key: &str, whole: Option<f64>| match element.attr(key) {
            Some(value) => length(value, whole),
            None => Ok(0.0),
        };
        let has = |key: &str| element.attr(key).is_some_and(|value| value != "auto");
        let mut outline = Outline::default();
        match name {
            "rect" => {
                let (x, y) = (get("x", Some(width))?, get("y", Some(height))?);
                let (w, h) = (get("width", Some(width))?, get("height", Some(height))?);
                let (rx, ry) = (get("rx", Some(width))?, get("ry", Some(height))?);
                let (rx, ry) = match (has("rx"), has("ry")) {
                    (true, false) => (rx, rx),
                    (false, true) => (ry, ry),
                    _ => (rx, ry),
                };
                if w > 0.0 && h > 0.0 {
                    outline.rect(x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0));
                }
            }
            "circle" | "ellipse" => {
                let (cx, cy) = (get("cx", Some(width))?, get("cy", Some(height))?);
                let (rx, ry) = match name {
                    "circle" => (get("r", None)?, get("r", None)?),
                    _ => (get("rx", Some(width))?, get("ry", Some(height))?),
                };
                if rx > 0.0 && ry > 0.0 {
                    outline.ellipse(cx, cy, rx, ry);
                }
            }
            "line" => {
                paint.fill = None;
                outline.move_to(get("x1", Some(width))?, get("y1", Some(height))?);
                outline.line_to(get("x2", Some(width))?, get("y2", Some(height))?);
            }
            "polyline" | "polygon" => {
                let points = Numbers::new(element.attr("points").unwrap_or("")).all();
                let points = points.filter(|points| points.len() % 2 == 0);
                let points = points.ok_or_else(|| bad("a list of points cannot be read"))?;
                for (index, &[x, y]) in points.as_chunks::<2>().0.iter().enumerate() {
                    match index {
                        0 => outline.move_to(x, y),
                        _ => outline.line_to(x, y),
                    }
                }
                if name == "polygon" {
                    outline.close();
                }
            }
            "path" => {
                let data = element.attr("d").unwrap_or("");
                outline
                    .path(data)
                    .ok_or_else(|| bad("the outline of a path cannot be read"))?;
            }
            _ => return Err(unsupported(format!("the element `{name}`"))),
        }

        let fill = paint.fill.filter(|_| paint.fill_opacity * opacity > 0.0);
        let stroke = paint
            .stroke
            .filter(|_| paint.stroke_width > 0.0 && paint.stroke_opacity * opacity > 0.0);
        if outline.ops.is_empty() || paint.hidden || (fill.is_none() && stroke.is_none()) {
            return Ok(());
        }
        if opacity != 1.0 && fill.is_some() && stroke.is_some() {
            return Err(unsupported(
                "the opacity of a shape with a fill and a stroke",
            ));
        }
        place(&mut self.content);
        // What is not painted has no opacity to speak of.
        let shown = |painted: bool, share: f64| match painted {
            true => number(share * opacity, 4),
            false => "1".to_string(),
        };
        let opacities = (
            shown(fill.is_some(), paint.fill_opacity),
            shown(stroke.is_some(), paint.stroke_opacity),
        );
        if opacities.0 != "1" || opacities.1 != "1" {
            let known = self.opacities.iter().position(|known| *known == opacities);
            let index = known.unwrap_or_else(|| {
                self.opacities.push(opacities);
                self.opacities.len() - 1
            });
            let _ = writeln!(self.content, "/G{index} gs");
        }
        let parts = |color: [u8; 3]| {
            color
                .map(|part| number(f64::from(part) / 255.0, 4))
                .join(" ")
        };
        if let Some(color) = fill {
            let _ = writeln!(self.content, "{} rg", parts(color));
        }
        if let Some(color) = stroke {
            let _ = writeln!(
                self.content,
                "{} RG\n{} w",
                parts(color),
                number(paint.stroke_width, 4)
            );
            if paint.cap != 0 {
                let _ = writeln!(self.content, "{} J", paint.cap);
            }
            match paint.join {
                // A PDF file starts with a limit of ten, and SVG with four.
                0 => {
                    let _ = writeln!(self.content, "{} M", number(paint.miter.max(1.0), 4));
                }
                join => {
                    let _ = writeln!(self.content, "{join} j");
                }
            }
            if paint.dashes.iter().any(|dash| *dash > 0.0) {
                // An odd number of dashes is gone through twice.
                let twice = if paint.dashes.len() % 2 == 1 { 2 } else { 1 };
                let dashes = paint.dashes.iter().cycle().take(paint.dashes.len() * twice);
                let dashes: Vec<String> = dashes.map(|dash| number(*dash, 4)).collect();
                let offset = number(paint.dash_offset, 4);
                let _ = writeln!(self.content, "[{}] {offset} d", dashes.join(" "));
            }
        }
        self.content.push_str(&outline.ops);
        self.content
            .push_str(match (fill.is_some(), stroke.is_some(), paint.even_odd) {
                (true, false, false) => "f\n",
                (true, false, true) => "f*\n",
                (true, true, false) => "B\n",
                (true, true, true) => "B*\n",
                _ => "S\n",
            });
        self.content.push_str("Q\n");
        Ok(())
    }
}

/// Reads an SVG image.
pub(crate) fn read(text: &str) -> Result<Drawing, Refusal> {
    let root = tree(text).ok_or_else(|| bad("it is not well-formed XML"))?;
    if root.name != "svg" {
        return Err(bad("its root is not `svg`"));
    }
    // The box: what `viewBox` says, or else the size of the image.
    let view = match root.attr("viewBox") {
        Some(view) => {
            let view = Numbers::new(view).all().filter(|view| view.len() == 4);
            let view = view.filter(|view| view[2] > 0.0 && view[3] > 0.0);
            let view = view.ok_or_else(|| bad("its `viewBox` cannot be read"))?;
            [view[0], view[1], view[2], view[3]]
        }
        None => {
            let side = |key: &str| match root.attr(key) {
                Some(value) => length(value, None).map(|side| side.max(0.0)),
                None => Err(bad("it has no size")),
            };
            [0.0, 0.0, side("width")?, side("height")?]
        }
    };
    let [left, top, width, height] = view;
    if width <= 0.0 || height <= 0.0 {
        return Err(bad("it has no size"));
    }
    let stretch = match root.attr("preserveAspectRatio") {
        None | Some("xMidYMid" | "xMidYMid meet") => false,
        Some("none") => true,
        Some(other) => return Err(unsupported(format!("`preserveAspectRatio=\"{other}\"`"))),
    };
    let mut writer = Writer {
        // In a PDF file the second number of a place grows upward.
        content: format!(
            "1 0 0 -1 {} {} cm\n",
            number(-left, 4),
            number(top + height, 4)
        ),
        opacities: Vec::new(),
        size: (width, height),
    };
    writer.element(&root, &Paint::new(), true)?;
    Ok(Drawing {
        width,
        height,
        stretch,
        content: writer.content,
        opacities: writer.opacities,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(inside: &str) -> Result<Drawing, Refusal> {
        read(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 50\">{inside}</svg>"
        ))
    }

    /// What draws the shapes, without the lines that every drawing has.
    fn drawn(inside: &str) -> String {
        let content = svg(inside).unwrap().content;
        let content = content.strip_prefix("1 0 0 -1 0 50 cm\nq\n").unwrap();
        content.strip_suffix("Q\n").unwrap().to_string()
    }

    #[test]
    fn numbers_are_written_short() {
        assert_eq!(number(1.0, 4), "1");
        assert_eq!(number(-0.00001, 4), "0");
        assert_eq!(number(0.5, 4), "0.5");
        assert_eq!(number(100.0, 4), "100");
        assert_eq!(number(-12.34567, 4), "-12.3457");
        assert_eq!(number(1.0 / 3.0, 6), "0.333333");
    }

    #[test]
    fn the_box_comes_from_the_view_box_or_the_size() {
        let drawing = read("<?xml version=\"1.0\"?>\n<!-- a chart -->\n<svg viewBox='10 20 130 60' width=\"2in\"/>").unwrap();
        assert_eq!(
            (drawing.width, drawing.height, drawing.stretch),
            (130.0, 60.0, false)
        );
        assert_eq!(drawing.content, "1 0 0 -1 -10 80 cm\nq\nQ\n");
        let drawing =
            read("<svg width=\"1in\" height=\"48\" preserveAspectRatio=\"none\"></svg>").unwrap();
        assert_eq!(
            (drawing.width, drawing.height, drawing.stretch),
            (96.0, 48.0, true)
        );
        for wrong in [
            "<svg width=\"10\"/>",
            "<svg viewBox=\"0 0 10\"/>",
            "<svg viewBox=\"0 0 0 10\"/>",
            "<html/>",
            "<svg viewBox=\"0 0 1 1\">",
            "<svg viewBox=\"0 0 1 1\"><g></svg>",
            "<svg viewBox=\"0 0 1 1\"/><svg/>",
            "<svg viewBox=0/>",
            "",
        ] {
            assert!(matches!(read(wrong), Err(Refusal::Bad(_))), "{wrong}");
        }
        let other = read("<svg viewBox=\"0 0 1 1\" preserveAspectRatio=\"xMinYMin slice\"/>");
        assert!(matches!(other, Err(Refusal::Unsupported(_))));
    }

    #[test]
    fn shapes_are_drawn_with_their_fill_and_stroke() {
        // With nothing said, a shape is filled with black.
        assert_eq!(
            drawn("<rect x=\"10\" y=\"12\" width=\"30\" height=\"48\"/>"),
            "q\n0 0 0 rg\n10 12 30 48 re\nf\nQ\n"
        );
        assert_eq!(
            drawn(
                "<rect width=\"50%\" height=\"100%\" fill=\"#2e6e5a\" stroke=\"red\" stroke-width=\"2\"/>"
            ),
            "q\n0.1804 0.4314 0.3529 rg\n1 0 0 RG\n2 w\n4 M\n0 0 50 50 re\nB\nQ\n"
        );
        assert_eq!(
            drawn(
                "<line x1=\"1\" y1=\"2\" x2=\"3\" y2=\"4\" stroke=\"rgb(0, 128, 255)\" stroke-linecap=\"round\" stroke-linejoin=\"bevel\" stroke-dasharray=\"3\" stroke-dashoffset=\"1\"/>"
            ),
            "q\n0 0.502 1 RG\n1 w\n1 J\n2 j\n[3 3] 1 d\n1 2 m\n3 4 l\nS\nQ\n"
        );
        assert_eq!(
            drawn(
                "<polygon points=\"0,0 10,0 5,8\" fill=\"none\" stroke=\"#000\"/><polyline points=\"0 0 1 1\" fill-rule=\"evenodd\"/>"
            ),
            "q\n0 0 0 RG\n1 w\n4 M\n0 0 m\n10 0 l\n5 8 l\nh\nS\nQ\nq\n0 0 0 rg\n0 0 m\n1 1 l\nf*\nQ\n"
        );
        // A quarter of a circle is one curve.
        let circle = drawn("<circle cx=\"10\" cy=\"10\" r=\"10\"/>");
        assert!(
            circle.starts_with("q\n0 0 0 rg\n20 10 m\n20 15.5228 15.5228 20 10 20 c\n"),
            "{circle}"
        );
        assert_eq!(circle.matches(" c\n").count(), 4);
        let round = drawn("<rect width=\"20\" height=\"10\" rx=\"50\"/>");
        assert!(
            round.contains("10 0 m\n10 0 l\n15.5228 0 20 2.2386 20 5 c\n"),
            "{round}"
        );
        // Shapes with no size and shapes that nothing paints are left out.
        assert_eq!(
            drawn(
                "<rect width=\"0\" height=\"5\"/><circle r=\"3\" fill=\"none\"/><path d=\"M0 0h5\" visibility=\"hidden\"/><rect width=\"1\" height=\"1\" display=\"none\"/>"
            ),
            ""
        );
    }

    #[test]
    fn a_group_passes_on_how_its_shapes_are_painted() {
        let group = drawn(
            "<g fill=\"blue\" transform=\"translate(10 5) scale(2)\"><title>Bars</title><rect width=\"1\" height=\"1\"/><rect width=\"2\" height=\"2\" style=\"fill: lime; unknown: 1\"/></g>",
        );
        assert_eq!(
            group,
            "q\n1 0 0 1 10 5 cm\n2 0 0 2 0 0 cm\nq\n0 0 1 rg\n0 0 1 1 re\nf\nQ\nq\n0 1 0 rg\n0 0 2 2 re\nf\nQ\nQ\n"
        );
        let turned = drawn("<rect width=\"1\" height=\"1\" transform=\"rotate(90)\"/>");
        assert!(turned.starts_with("q\n0 1 -1 0 0 0 cm\n"), "{turned}");
        let turned = drawn(
            "<rect width=\"1\" height=\"1\" transform=\"rotate(90, 10, 10) matrix(1 2 3 4 5 6),skewX(45)\"/>",
        );
        assert!(
            turned.starts_with("q\n0 1 -1 0 20 0 cm\n1 2 3 4 5 6 cm\n1 0 1 1 0 0 cm\n"),
            "{turned}"
        );
        let color =
            drawn("<g color=\"#f00\"><rect width=\"1\" height=\"1\" fill=\"currentColor\"/></g>");
        assert!(color.contains("1 0 0 rg"));
    }

    #[test]
    fn opacities_are_named_once() {
        let drawing = svg("<rect width=\"1\" height=\"1\" fill-opacity=\"0.5\"/><rect width=\"1\" height=\"1\" opacity=\"50%\"/><rect width=\"1\" height=\"1\" stroke=\"red\" stroke-opacity=\".25\"/>").unwrap();
        assert_eq!(
            drawing.opacities,
            [
                ("0.5".to_string(), "1".to_string()),
                ("1".to_string(), "0.25".to_string())
            ]
        );
        assert_eq!(drawing.content.matches("/G0 gs").count(), 2);
        assert_eq!(drawing.content.matches("/G1 gs").count(), 1);
    }

    #[test]
    fn a_path_is_drawn_command_by_command() {
        let path = |data: &str| {
            let drawn = drawn(&format!("<path d=\"{data}\"/>"));
            let drawn = drawn.strip_prefix("q\n0 0 0 rg\n").unwrap();
            drawn
                .strip_suffix("f\nQ\n")
                .unwrap()
                .replace('\n', " ")
                .trim_end()
                .to_string()
        };
        assert_eq!(
            path("M10 20 30 40L5,6l1-1H0V0h2v3z"),
            "10 20 m 30 40 l 5 6 l 6 5 l 0 5 l 0 0 l 2 0 l 2 3 l h"
        );
        // After a part is closed, the next one starts where that one did.
        assert_eq!(path("m1 1 2 0zl0 2"), "1 1 m 3 1 l h 1 1 m 1 3 l");
        assert_eq!(
            path("M0 0C1 2 3 4 5 6S9 8 10 10s1 1 2 2"),
            "0 0 m 1 2 3 4 5 6 c 7 8 9 8 10 10 c 11 12 11 11 12 12 c"
        );
        assert_eq!(
            path("M0 0Q3 3 6 0T12 0"),
            "0 0 m 2 2 4 2 6 0 c 8 -2 10 -2 12 0 c"
        );
        assert_eq!(path("M1.5.5-1-2e1"), "1.5 0.5 m -1 -20 l");
        // Half a circle, clockwise and the other way, with its flags run together.
        assert_eq!(
            path("M0 0A5 5 0 0110 0"),
            "0 0 m 0 -2.7614 2.2386 -5 5 -5 c 7.7614 -5 10 -2.7614 10 0 c"
        );
        assert_eq!(
            path("M0 0a5 5 0 0 0 10 0"),
            "0 0 m 0 2.7614 2.2386 5 5 5 c 7.7614 5 10 2.7614 10 0 c"
        );
        // Radii that cannot reach are made greater, and no radius is a line.
        assert_eq!(path("M0 0A1 1 0 0 1 10 0"), path("M0 0A5 5 0 0 1 10 0"));
        assert_eq!(path("M0 0A0 5 0 0 1 10 0"), "0 0 m 10 0 l");
        for wrong in [
            "L1 1",
            "M1",
            "M0 0L1",
            "M0 0X1 1",
            "M0 0A1 1 0 2 1 5 5",
            "M0 0 1 1 !",
        ] {
            let read = svg(&format!("<path d=\"{wrong}\"/>"));
            assert!(matches!(read, Err(Refusal::Bad(_))), "{wrong}");
        }
    }

    #[test]
    fn what_is_not_read_is_refused() {
        for inside in [
            "<text x=\"1\" y=\"1\">Label</text>",
            "<image href=\"a.png\"/>",
            "<use href=\"#a\"/>",
            "<style>rect { fill: red }</style>",
            "<rect width=\"1\" height=\"1\" fill=\"url(#gradient)\"/>",
            "<rect width=\"1\" height=\"1\" fill=\"rebeccapurple\"/>",
            "<rect width=\"1\" height=\"1\" clip-path=\"url(#clip)\"/>",
            "<rect width=\"1\" height=\"1\" style=\"filter: blur(2px)\"/>",
            "<g opacity=\"0.5\"><rect width=\"1\" height=\"1\"/></g>",
            "<rect width=\"1\" height=\"1\" stroke=\"red\" opacity=\"0.5\"/>",
            "<rect width=\"1em\" height=\"1\"/>",
            "<svg viewBox=\"0 0 1 1\"/>",
        ] {
            assert!(
                matches!(svg(inside), Err(Refusal::Unsupported(_))),
                "{inside}"
            );
        }
        // What is only defined, and never used, is passed over.
        assert_eq!(
            drawn("<defs><linearGradient id=\"a\"/></defs><desc>None</desc>"),
            ""
        );
        assert!(matches!(svg("<rect width=\"x\"/>"), Err(Refusal::Bad(_))));
        assert!(matches!(
            svg("<rect transform=\"spin(1)\"/>"),
            Err(Refusal::Bad(_))
        ));
    }
}
