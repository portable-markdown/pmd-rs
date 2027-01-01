//! Text layout: sections 6.1 to 6.8 of `LAYOUT.md`, for left-to-right text.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use harfrust::{Buffer, Direction, Feature, ShapeOptions, ShapePlan, ShaperFont, Tag};
use pmd_font::named;
use pmd_parser::Error;
use pmd_style::{Features, Rgb, Style, TextAlign, Units, div_round};
use unicode_linebreak::{BreakOpportunity, linebreaks};
use unicode_script::{Script, UnicodeScript};

use crate::fonts::Fonts;
use crate::{Glyph, Item, Refusal, TextRun};

pub(crate) type Problem = (&'static str, String);

const SOFT_HYPHEN: char = '\u{ad}';
/// Stands for an inline box in the prepared text, as section 6.3 says.
const OBJECT: char = '\u{fffc}';
/// A width no line reaches, for laying text out on one line.
const UNBOUNDED: Units = Units::MAX / 4;
/// The feature with the glyphs that a program may choose from at random.
const RANDOM: &[u8; 4] = b"rand";
/// The features that the shaping library turns on by itself and that are not
/// in the list of section 6.4.
const NOT_ON: [&[u8; 4]; 6] = [RANDOM, b"trak", b"Harf", b"HARF", b"Buzz", b"BUZZ"];
/// How many plans of the shaping library are kept. A document needs one for
/// each face, script and set of font features, which is seldom more than 15.
/// A plan can take 1.5 MB in a font that is made for it, and a style can have
/// a set of features for every word.
const MAX_PLANS: usize = 16;

/// A stretch of text inside one element.
pub(crate) struct Span {
    pub style: Style,
    /// The font features the text is shaped with, in the order they apply:
    /// section 6.4.
    pub features: Features,
    candidates: Vec<usize>,
    /// The background of the inline element the text is in, if it has one.
    highlight: Option<Highlight>,
    /// The link the text is in, if it is in one: its place among the links
    /// of the block.
    link: Option<usize>,
    /// The language that an inline element around the text states.
    lang: Option<String>,
}

/// A link, and how far its text reaches above the baseline and below it.
pub(crate) struct Link {
    pub target: String,
    pub above: Units,
    pub below: Units,
}

/// Gathers the parts of the links on one line, joining those that touch.
#[derive(Default)]
struct Reach {
    /// Each part: its link, and its left and right ends.
    parts: Vec<(usize, Units, Units)>,
}

impl Reach {
    fn add(&mut self, link: Option<usize>, from: Units, to: Units) {
        let Some(link) = link.filter(|_| to > from) else {
            return;
        };
        match self.parts.last_mut() {
            Some((last, _, end)) if *last == link && *end == from => *end = to,
            _ => self.parts.push((link, from, to)),
        }
    }
}

/// A background behind text on a line: its colour, and how far it reaches
/// above the baseline and below it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Highlight {
    pub color: Rgb,
    pub above: Units,
    pub below: Units,
}

/// The primary face of a style: the first face of its `font-family` that
/// the document has.
pub(crate) fn primary(style: &Style, fonts: &Fonts) -> Result<usize, Problem> {
    let primary = fonts.candidates(style).first().copied();
    primary.ok_or_else(|| fonts.for_char(&[], style, ' ').unwrap_err())
}

/// How far the text of an inline element with this style reaches above the
/// baseline and below it. Section 6.8: the ascent and the descent of the
/// element's primary face.
pub(crate) fn extent(style: &Style, fonts: &Fonts) -> Result<(Units, Units), Problem> {
    let primary = &fonts.faces[primary(style, fonts)?];
    Ok((
        scale(primary.ascent, style.font_size, primary.units_per_em),
        scale(primary.descent, style.font_size, primary.units_per_em),
    ))
}

/// The background an inline element with this style paints behind its text.
pub(crate) fn highlight(style: &Style, fonts: &Fonts) -> Result<Option<Highlight>, Problem> {
    let Some(color) = style.background else {
        return Ok(None);
    };
    let (above, below) = extent(style, fonts)?;
    Ok(Some(Highlight {
        color,
        above,
        below,
    }))
}

/// A passage of the block's text that a comment is about.
struct Mark {
    text: Range<usize>,
    /// The index of the comment.
    comment: usize,
    /// The background of the passage, if it has one.
    color: Option<Rgb>,
    above: Units,
    below: Units,
}

/// Gathers the backgrounds of one line, joining those that touch.
#[derive(Default)]
struct Wash {
    rects: Vec<Item>,
    /// The background being gathered, with its left and right ends.
    open: Option<(Highlight, Units, Units)>,
}

impl Wash {
    fn add(&mut self, highlight: Option<Highlight>, from: Units, to: Units, baseline: Units) {
        let Some(highlight) = highlight.filter(|_| to > from) else {
            return;
        };
        match &mut self.open {
            Some((open, _, end)) if *open == highlight && *end == from => *end = to,
            _ => {
                self.flush(baseline);
                self.open = Some((highlight, from, to));
            }
        }
    }

    fn flush(&mut self, baseline: Units) {
        if let Some((highlight, from, to)) = self.open.take() {
            self.rects.push(Item::Rect {
                x: from,
                y: baseline - highlight.above,
                width: to - from,
                height: highlight.above + highlight.below,
                color: highlight.color,
            });
        }
    }
}

/// An inline box that is never broken, with the room it takes on its line:
/// an image or a form field.
#[derive(Clone)]
pub(crate) struct Placed {
    pub width: Units,
    /// How far the box reaches above the baseline, and below it.
    pub above: Units,
    pub below: Units,
    pub paint: Paint,
}

/// What an inline box shows.
#[derive(Clone)]
pub(crate) enum Paint {
    /// The image with this index, stretched over the box.
    Image(usize),
    /// Items placed from the box's left end on the baseline.
    Items(Rc<[Item]>),
}

/// The prepared text of one block.
pub(crate) struct Para {
    pub text: String,
    pub spans: Vec<Span>,
    /// Byte offsets where the span changes, with the span that starts there.
    changes: Vec<(usize, usize)>,
    /// Byte offsets of the placeholders of inline boxes, in order.
    objects: Vec<(usize, Placed)>,
    /// The ids of inline elements, each with the byte offset where the
    /// element starts, in order.
    anchors: Vec<(usize, String)>,
    /// Text that layout made, such as the label of a page reference. A
    /// comment's quote never matches inside it.
    generated: Vec<Range<usize>>,
    marks: Vec<Mark>,
    links: Vec<Link>,
}

/// Builds a [`Para`], applying the space rules of section 6.1.
pub(crate) struct ParaBuilder {
    para: Para,
    preformatted: bool,
    /// The background that the next spans take.
    highlight: Option<Highlight>,
    /// The link that the next spans are in.
    link: Option<usize>,
    /// The language that an inline element gives the next spans.
    lang: Option<String>,
}

impl ParaBuilder {
    pub fn new(preformatted: bool) -> Self {
        let para = Para {
            text: String::new(),
            spans: Vec::new(),
            changes: Vec::new(),
            objects: Vec::new(),
            anchors: Vec::new(),
            generated: Vec::new(),
            marks: Vec::new(),
            links: Vec::new(),
        };
        Self {
            para,
            preformatted,
            highlight: None,
            link: None,
            lang: None,
        }
    }

    /// Adds a span. `code` is set for text of `pre` and `code`, where
    /// ligatures are off unless the style asks for them.
    pub fn span(&mut self, style: Style, code: bool, fonts: &Fonts) -> usize {
        let candidates = fonts.candidates(&style);
        let features = if code {
            let off = [*b"liga", *b"clig", *b"calt"].map(|tag| (tag, 0));
            off.into_iter()
                .chain(style.features.iter().copied())
                .collect()
        } else {
            style.features.clone()
        };
        self.para.spans.push(Span {
            style,
            features,
            candidates,
            highlight: self.highlight,
            link: self.link,
            lang: self.lang.clone(),
        });
        self.para.spans.len() - 1
    }

    /// Sets the background of the spans made from now on, and returns the
    /// one it replaces.
    pub fn set_highlight(&mut self, highlight: Option<Highlight>) -> Option<Highlight> {
        std::mem::replace(&mut self.highlight, highlight)
    }

    /// Starts a link: the spans made from now on are in it. Returns what
    /// [`ParaBuilder::end_link`] takes when the link ends.
    pub fn start_link(&mut self, link: Link) -> Option<usize> {
        self.para.links.push(link);
        self.link.replace(self.para.links.len() - 1)
    }

    pub fn end_link(&mut self, outer: Option<usize>) {
        self.link = outer;
    }

    /// Sets the language that an inline element gives the spans made from
    /// now on, and returns the one it replaces.
    pub fn set_lang(&mut self, lang: Option<String>) -> Option<String> {
        std::mem::replace(&mut self.lang, lang)
    }

    pub fn push(&mut self, span: usize, ch: char) {
        let text = &self.para.text;
        let ch = if self.preformatted {
            ch
        } else if matches!(ch, ' ' | '\t' | '\n') {
            // Runs of spaces collapse, and none survive at the start of a line.
            if text.is_empty() || text.ends_with([' ', '\n']) {
                return;
            }
            ' '
        } else {
            ch
        };
        self.append(span, ch);
    }

    pub fn hard_break(&mut self, span: usize) {
        if self.para.text.ends_with(' ') {
            self.para.text.pop();
        }
        self.append(span, '\n');
    }

    /// Adds an inline box.
    pub fn object(&mut self, span: usize, placed: Placed) {
        self.para.objects.push((self.para.text.len(), placed));
        self.append(span, OBJECT);
    }

    /// Adds text that layout made and the body does not have.
    pub fn generated(&mut self, span: usize, text: &str) {
        let from = self.para.text.len();
        text.chars().for_each(|ch| self.push(span, ch));
        self.para.generated.push(from..self.para.text.len());
    }

    /// Marks the place where an inline element with an id starts.
    pub fn anchor(&mut self, id: &str) {
        self.para
            .anchors
            .push((self.para.text.len(), id.to_string()));
    }

    fn append(&mut self, span: usize, ch: char) {
        if self
            .para
            .changes
            .last()
            .is_none_or(|&(_, last)| last != span)
        {
            self.para.changes.push((self.para.text.len(), span));
        }
        self.para.text.push(ch);
    }

    pub fn finish(mut self) -> Para {
        if !self.preformatted {
            let trimmed = self.para.text.trim_end_matches(' ').len();
            self.para.text.truncate(trimmed);
        }
        let len = self.para.text.len();
        self.para.changes.retain(|&(at, _)| at < len);
        self.para
    }
}

impl Para {
    /// Marks all of the text for a comment.
    pub fn mark_all(&mut self, comment: usize, color: Option<Rgb>, (above, below): (Units, Units)) {
        self.marks.push(Mark {
            text: 0..self.text.len(),
            comment,
            color,
            above,
            below,
        });
    }

    /// Marks the first place where the text has `quote`, for a comment, and
    /// says whether there is one. `highlight` is the style of the mark.
    pub fn mark(
        &mut self,
        quote: &str,
        comment: usize,
        color: Option<Rgb>,
        (above, below): (Units, Units),
    ) -> bool {
        let mut from = 0;
        while let Some(found) = self.text[from..].find(quote) {
            let text = from + found..from + found + quote.len();
            let made = |range: &Range<usize>| range.start < text.end && range.end > text.start;
            if !quote.is_empty() && !self.generated.iter().any(made) {
                self.marks.push(Mark {
                    text,
                    comment,
                    color,
                    above,
                    below,
                });
                return true;
            }
            let step = self.text[text.start..]
                .chars()
                .next()
                .map_or(1, char::len_utf8);
            from = text.start + step;
        }
        false
    }

    fn span_at(&self, offset: usize) -> usize {
        let i = self.changes.partition_point(|&(at, _)| at <= offset);
        self.changes[i.saturating_sub(1)].1
    }

    fn object_at(&self, offset: usize) -> Option<&Placed> {
        let i = self.objects.binary_search_by_key(&offset, |&(at, _)| at);
        i.ok().map(|i| &self.objects[i].1)
    }
}

/// The glyphs of one shaped string, in font units.
pub(crate) struct Shaped {
    /// Glyph id, then its position relative to the start of the string, y up.
    pub glyphs: Vec<(u32, i64, i64)>,
    /// For each glyph, the byte offset of the text it starts at and how far
    /// the pen has come when it is reached.
    starts: Vec<(u32, i64)>,
    pub advance: i64,
}

impl Shaped {
    /// How far along the string the text at byte `offset` starts. An offset
    /// inside a ligature or another cluster gives the start of the next one.
    fn x_at(&self, offset: usize) -> i64 {
        let next = self
            .starts
            .iter()
            .find(|(cluster, _)| *cluster as usize >= offset);
        next.map_or(self.advance, |(_, pen)| *pen)
    }
}

/// The font features as the shaping library takes them, and its plan: which
/// lookups of a face apply to a script with these features.
type Plan = (Vec<Feature>, ShapePlan);

/// Shapes strings and remembers the results, since words repeat.
#[derive(Default)]
pub(crate) struct Shaper {
    cache: HashMap<(usize, Features), HashMap<String, Rc<Shaped>>>,
    /// By face, font features and script. They are the same for every word,
    /// so they are not made again for each.
    plans: HashMap<(usize, Features, Option<Script>), Plan>,
    buffer: Buffer,
    /// The characters that were refused, each once, if all of them are
    /// looked for. If not, the first one ends the layout.
    refused: Option<(HashSet<char>, Vec<Refusal>)>,
}

/// The script that decides how a string is shaped: that of its first letter.
fn strong_script(ch: char) -> Option<Script> {
    match ch.script() {
        Script::Common | Script::Inherited | Script::Unknown => None,
        script => Some(script),
    }
}

/// Checks a character against the scripts of section 6.2.
fn check_script(ch: char) -> Result<(), Problem> {
    match ch.script() {
        Script::Common
        | Script::Inherited
        | Script::Latin
        | Script::Greek
        | Script::Cyrillic
        | Script::Armenian
        | Script::Georgian
        | Script::Han
        | Script::Hiragana
        | Script::Katakana
        | Script::Hangul => Ok(()),
        Script::Hebrew => Err((
            "not-implemented",
            format!(
                "{} is Hebrew, and right-to-left text is not implemented yet",
                named(ch)
            ),
        )),
        script => {
            let what = match ch {
                '\u{e000}'..='\u{f8ff}' | '\u{f0000}'.. => "for private use",
                _ if script == Script::Unknown => "no character of Unicode",
                _ => script.full_name(),
            };
            Err((
                "unsupported-script",
                format!(
                    "{} is {what}, which layout version 1 does not support",
                    named(ch)
                ),
            ))
        }
    }
}

impl Shaped {
    /// The glyphs at a font size, each placed from the start of the string:
    /// section 6.5.
    fn placed(&self, size: Units, units_per_em: i64) -> Vec<Glyph> {
        let glyphs = self.glyphs.iter().zip(&self.starts);
        let placed = glyphs.map(|(&(id, x, y), &(cluster, _))| Glyph {
            id,
            x: scale(x, size, units_per_em),
            y: scale(y, size, units_per_em),
            cluster,
        });
        placed.collect()
    }
}

impl Shaper {
    /// One that looks for every character that is refused.
    pub fn for_refusals() -> Self {
        Shaper {
            refused: Some(Default::default()),
            ..Default::default()
        }
    }

    /// The characters that were refused, in the order they were met.
    pub fn refusals(self) -> Vec<Refusal> {
        self.refused.map(|(_, list)| list).unwrap_or_default()
    }

    /// The face for a character of the block or table row on `line`. There is
    /// none for a refused character, if all of them are looked for.
    fn face(
        &mut self,
        fonts: &Fonts,
        line: usize,
        span: &Span,
        ch: char,
    ) -> Result<Option<usize>, Problem> {
        let face =
            check_script(ch).and_then(|()| fonts.for_char(&span.candidates, &span.style, ch));
        match (face, &mut self.refused) {
            // A style without a font is no fault of the character.
            (Err((code, message)), Some((seen, list))) if code != "no-font" => {
                if seen.insert(ch) {
                    list.push(Refusal {
                        ch: Some(ch),
                        error: Error::new(line, code, message),
                    });
                }
                Ok(None)
            }
            (face, _) => face.map(Some),
        }
    }

    /// The glyphs of a word that a layout section records, shaped as layout
    /// shaped it.
    pub fn word(&mut self, fonts: &Fonts, run: &TextRun) -> Result<Vec<Glyph>, Problem> {
        run.text.chars().try_for_each(check_script)?;
        let shaped = self.shape(fonts, run.face, &run.features, &run.text)?;
        Ok(shaped.placed(run.size, fonts.faces[run.face].units_per_em))
    }

    fn shape(
        &mut self,
        fonts: &Fonts,
        face: usize,
        features: &Features,
        text: &str,
    ) -> Result<Rc<Shaped>, Problem> {
        let key = (face, features.clone());
        if let Some(shaped) = self.cache.get(&key).and_then(|strings| strings.get(text)) {
            return Ok(shaped.clone());
        }
        let font = &fonts.faces[face].font;
        let script = text.chars().find_map(strong_script);
        let wanted = (face, features.clone(), script);
        if self.plans.len() == MAX_PLANS && !self.plans.contains_key(&wanted) {
            self.plans.clear();
        }
        let (features, plan) = self.plans.entry(wanted).or_insert_with(|| {
            let off = NOT_ON.map(|tag| Feature::new(Tag::new(tag), 0, ..));
            let set = features.iter().map(|(tag, value)| {
                // A style names a glyph by its number. For 255 the library
                // would choose one at random.
                let highest = if tag == RANDOM { 254 } else { u32::MAX };
                Feature::new(Tag::new(tag), (*value).min(highest), ..)
            });
            let features: Vec<Feature> = off.into_iter().chain(set).collect();
            let script = script.and_then(|script| {
                let mut tag = [0; 4];
                tag.copy_from_slice(script.short_name().as_bytes());
                harfrust::Script::from_iso15924_tag(Tag::new(&tag))
            });
            let plan = ShapePlan::new(font, Direction::LeftToRight, script, None, &features);
            (features, plan)
        });

        let buffer = &mut self.buffer;
        buffer.reset();
        buffer.push_str(text);
        buffer.set_direction(plan.direction());
        buffer.set_script(plan.script());
        harfrust::shape(
            &ShaperFont::new(font),
            buffer,
            ShapeOptions::new().plan(Some(plan)).features(features),
        )
        .map_err(|e| ("bad-font", format!("could not shape `{text}`: {e:?}")))?;

        let mut pen = 0i64;
        let mut glyphs = Vec::with_capacity(buffer.len());
        let mut starts = Vec::with_capacity(buffer.len());
        for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            glyphs.push((
                info.glyph_id,
                pen + i64::from(position.x_offset),
                i64::from(position.y_offset),
            ));
            starts.push((info.cluster, pen));
            pen += i64::from(position.x_advance);
        }
        let shaped = Rc::new(Shaped {
            glyphs,
            starts,
            advance: pen,
        });
        self.cache
            .entry(key)
            .or_default()
            .insert(text.to_string(), shaped.clone());
        Ok(shaped)
    }
}

enum Content {
    Glyphs(Rc<Shaped>),
    Object(Placed),
}

/// A shaping unit: text in one span, one face and one script. An inline box
/// is a unit of its own.
struct Unit {
    span: usize,
    face: usize,
    text: Range<usize>,
    content: Content,
    width: Units,
}

/// The text between two break opportunities.
struct Segment {
    /// Where the segment's text ends, spaces included.
    end: usize,
    /// Where the spaces that end the segment start.
    gap_at: usize,
    units: Vec<Unit>,
    /// Width without the trailing spaces.
    width: Units,
    spaces: usize,
    space_width: Units,
    space_span: usize,
    /// The line must end after this segment.
    forced: bool,
    /// Shown at the end of the line if it breaks at this segment's soft hyphen.
    hyphen: Option<Unit>,
}

fn scale(font_units: i64, size: Units, units_per_em: i64) -> Units {
    div_round(
        i128::from(font_units) * i128::from(size),
        i128::from(units_per_em),
    )
}

/// Shapes `text`, which is all in `span`, as one unit.
fn shape_unit(
    para: &Para,
    fonts: &Fonts,
    shaper: &mut Shaper,
    span: usize,
    face: usize,
    text: &str,
    range: Range<usize>,
) -> Result<Unit, Problem> {
    let style = &para.spans[span];
    let shaped = shaper.shape(fonts, face, &style.features, text)?;
    let width = scale(
        shaped.advance,
        style.style.font_size,
        fonts.faces[face].units_per_em,
    );
    Ok(Unit {
        span,
        face,
        text: range,
        content: Content::Glyphs(shaped),
        width,
    })
}

fn segments(
    line: usize,
    para: &Para,
    fonts: &Fonts,
    shaper: &mut Shaper,
) -> Result<Vec<Segment>, Problem> {
    let text = para.text.as_str();
    let mut out = Vec::new();
    if text.is_empty() {
        return Ok(out);
    }
    let mut start = 0;
    // Text that layout makes is never broken (section 6.6).
    let mut made = para.generated.iter().peekable();
    for (end, opportunity) in linebreaks(text) {
        while made.next_if(|range| range.end <= end).is_some() {}
        let inside = made.peek().is_some_and(|range| range.start < end);
        if inside && opportunity != BreakOpportunity::Mandatory {
            continue;
        }
        let whole = &text[start..end];
        let line_end = whole.ends_with('\n');
        let no_newline = whole.strip_suffix('\n').unwrap_or(whole);
        let content = no_newline.trim_end_matches(' ');
        let spaces = no_newline.len() - content.len();
        let gap_at = start + content.len();
        let soft_hyphen = content.ends_with(SOFT_HYPHEN);
        let content = content.strip_suffix(SOFT_HYPHEN).unwrap_or(content);

        // Cut the content into shaping units.
        let mut units: Vec<Unit> = Vec::new();
        // The unit being gathered: its span, face, script and where it starts.
        let mut current: Option<(usize, usize, Option<Script>, usize)> = None;
        let close = |current: &mut Option<(usize, usize, Option<Script>, usize)>,
                     at: usize,
                     units: &mut Vec<Unit>,
                     shaper: &mut Shaper| {
            let Some((span, face, _, from)) = current.take() else {
                return Ok(());
            };
            let range = start + from..start + at;
            let shown = text[range.clone()].replace(SOFT_HYPHEN, "");
            units.push(shape_unit(para, fonts, shaper, span, face, &shown, range)?);
            Ok::<(), Problem>(())
        };
        for (at, ch) in content.char_indices() {
            let span = para.span_at(start + at);
            if ch == OBJECT
                && let Some(placed) = para.object_at(start + at)
            {
                close(&mut current, at, &mut units, shaper)?;
                units.push(Unit {
                    span,
                    face: 0,
                    text: start + at..start + at + ch.len_utf8(),
                    content: Content::Object(placed.clone()),
                    width: placed.width,
                });
                continue;
            }
            let Some(face) = shaper.face(fonts, line, &para.spans[span], ch)? else {
                continue;
            };
            let script = strong_script(ch);
            let same = current.is_some_and(|(s, f, sc, _)| {
                s == span && f == face && (script.is_none() || sc.is_none() || sc == script)
            });
            if same {
                if let Some(c) = current.as_mut() {
                    c.2 = c.2.or(script);
                }
            } else {
                close(&mut current, at, &mut units, shaper)?;
                current = Some((span, face, script, at));
            }
        }
        close(&mut current, content.len(), &mut units, shaper)?;

        let space_span = para.span_at(start + content.len().min(whole.len().saturating_sub(1)));
        let mut measure_in = |span: usize, s: &str| -> Result<Option<Unit>, Problem> {
            let first = s.chars().next().unwrap_or(' ');
            let face = shaper.face(fonts, line, &para.spans[span], first)?;
            face.map(|face| shape_unit(para, fonts, shaper, span, face, s, 0..0))
                .transpose()
        };
        let space_width = if spaces == 0 {
            0
        } else {
            measure_in(space_span, &" ".repeat(spaces))?.map_or(0, |unit| unit.width)
        };
        let hyphen = if soft_hyphen {
            let span = units.last().map_or(space_span, |unit| unit.span);
            measure_in(span, "-")?
        } else {
            None
        };

        let width = units.iter().map(|unit| unit.width).sum();
        let forced = line_end || opportunity == BreakOpportunity::Mandatory;
        out.push(Segment {
            end,
            gap_at,
            units,
            width,
            spaces,
            space_width,
            space_span,
            forced,
            hyphen,
        });
        start = end;
    }
    Ok(out)
}

/// One line: which segments it holds and how wide they are without hanging spaces.
struct Line {
    segments: Range<usize>,
    natural: Units,
    /// The line ends at a forced break or at the end of the block.
    forced: bool,
    /// The line ends at a soft hyphen.
    hyphen: bool,
}

/// First-fit line breaking, section 6.6.
fn break_lines(segments: &[Segment], width: Units, indent: Units) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut first = 0;
    // Width of the line so far, including the spaces after its last segment.
    let mut used = 0;
    let finish = |first: &mut usize, end: usize, forced: bool, lines: &mut Vec<Line>| {
        let last = (end > *first).then(|| &segments[end - 1]);
        let hyphen = last.and_then(|s| s.hyphen.as_ref()).filter(|_| !forced);
        let natural: Units = segments[*first..end]
            .iter()
            .map(|s| s.width + s.space_width)
            .sum::<Units>()
            - last.map_or(0, |s| s.space_width)
            + hyphen.map_or(0, |unit| unit.width);
        lines.push(Line {
            segments: *first..end,
            natural,
            forced,
            hyphen: hyphen.is_some(),
        });
        *first = end;
    };
    for (i, segment) in segments.iter().enumerate() {
        let available = width - if lines.is_empty() { indent } else { 0 };
        let needed = segment.width + segment.hyphen.as_ref().map_or(0, |unit| unit.width);
        if i > first && used + needed > available {
            finish(&mut first, i, false, &mut lines);
            used = 0;
        }
        used += segment.width + segment.space_width;
        if segment.forced {
            finish(&mut first, i + 1, true, &mut lines);
            used = 0;
        }
    }
    if first < segments.len() {
        finish(&mut first, segments.len(), true, &mut lines);
    }
    lines
}

/// One line of a laid-out block. Its items are placed horizontally on the
/// page, and vertically from the top of the line.
pub(crate) struct LineBox {
    pub height: Units,
    pub baseline: Units,
    pub items: Vec<Item>,
}

pub(crate) struct TextBlock {
    pub lines: Vec<LineBox>,
    /// Some line is wider than the block.
    pub overfull: bool,
}

/// Where a line of `style`'s text has its baseline, measured from the top of
/// the line. Section 6.8: it comes from the block's primary face.
pub(crate) fn baseline(style: &Style, fonts: &Fonts) -> Result<Units, Problem> {
    let primary = fonts.candidates(style).first().copied();
    let primary =
        &fonts.faces[primary.ok_or_else(|| fonts.for_char(&[], style, ' ').unwrap_err())?];
    let ascent = scale(primary.ascent, style.font_size, primary.units_per_em);
    let descent = scale(primary.descent, style.font_size, primary.units_per_em);
    Ok((style.line_height() - ascent - descent).div_euclid(2) + ascent)
}

/// A block's text, shaped and cut into segments, ready to be measured and
/// broken into lines of any width.
pub(crate) struct Prepared {
    para: Para,
    segments: Vec<Segment>,
}

/// Makes the text of the block or table row on `line` ready.
pub(crate) fn prepare(
    line: usize,
    para: Para,
    fonts: &Fonts,
    shaper: &mut Shaper,
) -> Result<Prepared, Problem> {
    let segments = segments(line, &para, fonts, shaper)?;
    Ok(Prepared { para, segments })
}

impl Prepared {
    /// The narrowest width that breaks no segment, and the width of the text
    /// when it is broken only where it must be. Section 7.2.
    pub fn min_max(&self, indent: Units) -> (Units, Units) {
        let first_indent = |index: usize| if index == 0 { indent } else { 0 };
        let min = self.segments.iter().enumerate().map(|(index, segment)| {
            segment.width
                + segment.hyphen.as_ref().map_or(0, |unit| unit.width)
                + first_indent(index)
        });
        let lines = break_lines(&self.segments, UNBOUNDED, indent);
        let max = lines
            .iter()
            .enumerate()
            .map(|(index, line)| line.natural + first_indent(index));
        (min.max().unwrap_or(0).max(0), max.max().unwrap_or(0).max(0))
    }

    /// Breaks the text into lines `width` wide, starting at `x`.
    pub fn layout(
        &self,
        style: &Style,
        x: Units,
        width: Units,
        fonts: &Fonts,
    ) -> Result<TextBlock, Problem> {
        let mut block = TextBlock {
            lines: Vec::new(),
            overfull: false,
        };
        let anchor = |id: &str| Item::Anchor {
            x,
            y: 0,
            id: id.to_string(),
        };
        if self.segments.is_empty() {
            // Section 4.1: ids in a block with no text sit on a line of no height.
            if !self.para.anchors.is_empty() {
                block.lines.push(LineBox {
                    height: 0,
                    baseline: 0,
                    items: self.para.anchors.iter().map(|(_, id)| anchor(id)).collect(),
                });
            }
            return Ok(block);
        }
        let line_height = style.line_height();
        let base = baseline(style, fonts)?;
        let lines = break_lines(&self.segments, width, style.text_indent);
        let mut anchors = self.para.anchors.iter().peekable();
        for (index, line) in lines.iter().enumerate() {
            // The ids of the elements that start on this line come first.
            let line_end = self.segments[line.segments.end - 1].end;
            let last_line = index + 1 == lines.len();
            let mut marks = Vec::new();
            while let Some((_, id)) = anchors.next_if(|(at, _)| *at < line_end || last_line) {
                marks.push(anchor(id));
            }
            let indent = if index == 0 { style.text_indent } else { 0 };
            let free = width - indent - line.natural;
            block.overfull |= free < 0;
            let inner = &self.segments[line.segments.clone()];
            let gaps: usize = inner
                .split_last()
                .map_or(0, |(_, rest)| rest.iter().map(|s| s.spaces).sum());
            let justify =
                style.text_align == TextAlign::Justify && !line.forced && gaps > 0 && free > 0;
            let offset = match style.text_align {
                TextAlign::End => free,
                TextAlign::Center => free.div_euclid(2),
                TextAlign::Start | TextAlign::Justify => 0,
            };
            // Section 6.7: free space is shared among the spaces, the leftmost taking the remainder.
            let stretch = justify.then(|| (free / gaps as Units, free % gaps as Units));

            // Section 6.8: an inline box that reaches past the line makes the line taller.
            let (mut extra, mut extra_below) = (0, 0);
            for unit in inner.iter().flat_map(|segment| &segment.units) {
                if let Content::Object(placed) = &unit.content {
                    extra = extra.max(placed.above - base);
                    extra_below = extra_below.max(placed.below - (line_height - base));
                }
            }
            marks.extend(self.place(
                inner,
                line.hyphen,
                x + indent + offset,
                base + extra,
                stretch,
                fonts,
            ));
            block.lines.push(LineBox {
                height: line_height + extra + extra_below,
                baseline: base + extra,
                items: marks,
            });
        }
        Ok(block)
    }

    /// The width of all the text on one line, without the spaces that end it.
    pub fn width(&self) -> Units {
        let spaced: Units = self
            .segments
            .iter()
            .map(|segment| segment.width + segment.space_width)
            .sum();
        spaced - self.segments.last().map_or(0, |s| s.space_width)
    }

    /// Places all the text on one line that starts at `start`, with no line
    /// breaking: for a list marker or a page margin box.
    pub fn place_at(&self, start: Units, baseline: Units, fonts: &Fonts) -> Vec<Item> {
        self.place(&self.segments, false, start, baseline, None, fonts)
    }

    /// Places the segments of one line from `pen` rightward.
    fn place(
        &self,
        segments: &[Segment],
        hyphen: bool,
        mut pen: Units,
        baseline: Units,
        stretch: Option<(Units, Units)>,
        fonts: &Fonts,
    ) -> Vec<Item> {
        let para = &self.para;
        let (share, mut remainder) = stretch.unwrap_or((0, 0));
        let mut items = Vec::new();
        let emit = |unit: &Unit, text: &str, pen: Units, items: &mut Vec<Item>| {
            let shaped = match &unit.content {
                Content::Glyphs(shaped) => shaped,
                Content::Object(placed) => {
                    match &placed.paint {
                        Paint::Image(image) => items.push(Item::Image {
                            x: pen,
                            y: baseline - placed.above,
                            width: placed.width,
                            height: placed.above + placed.below,
                            image: *image,
                        }),
                        Paint::Items(painted) => items.extend(painted.iter().map(|item| {
                            let mut item = item.clone();
                            item.offset(pen, baseline);
                            item
                        })),
                    }
                    return;
                }
            };
            let span = &para.spans[unit.span];
            let units_per_em = fonts.faces[unit.face].units_per_em;
            items.push(Item::Text(TextRun {
                x: pen,
                baseline,
                face: unit.face,
                size: span.style.font_size,
                color: span.style.color,
                features: span.features.clone(),
                text: text.to_string(),
                glyphs: shaped.placed(span.style.font_size, units_per_em),
            }));
        };
        let underline =
            |span: usize, face: usize, from: Units, to: Units, items: &mut Vec<Item>| {
                let span_style = &para.spans[span].style;
                if to <= from {
                    return;
                }
                let face = &fonts.faces[face];
                // Section 6.8: a line under the text and a line through it,
                // each where the face says and as thick as it says.
                let lines = [
                    (span_style.underline, face.underline),
                    (span_style.line_through, face.strike),
                ];
                for (_, (position, thickness)) in lines.into_iter().filter(|line| line.0) {
                    let top = baseline - scale(position, span_style.font_size, face.units_per_em);
                    let height = scale(thickness, span_style.font_size, face.units_per_em).max(1);
                    items.push(Item::Rect {
                        x: from,
                        y: top,
                        width: to - from,
                        height,
                        color: span_style.color,
                    });
                }
            };

        // The language that the line has stated for what comes next, if it
        // is known: an inline box may hold text that states its own.
        let mut stated: Option<&Option<String>> = None;
        fn say<'p>(
            lang: &'p Option<String>,
            stated: &mut Option<&'p Option<String>>,
            items: &mut Vec<Item>,
        ) {
            if *stated != Some(lang) {
                items.push(Item::Lang(lang.clone()));
                *stated = Some(lang);
            }
        }
        let mut wash = Wash::default();
        let highlight_of = |span: usize| para.spans[span].highlight;
        let mut reach = Reach::default();
        let link_of = |span: usize| para.spans[span].link;
        // For each comment's passage, where it starts and ends on this line.
        let mut marked: Vec<Option<(Units, Units)>> = vec![None; para.marks.len()];
        let mut cover = |mark: usize, from: Units, to: Units| {
            let ends = marked[mark].get_or_insert((from, to));
            *ends = (ends.0.min(from), ends.1.max(to));
        };
        for (i, segment) in segments.iter().enumerate() {
            for unit in &segment.units {
                let text = para.text[unit.text.clone()].replace(SOFT_HYPHEN, "");
                say(&para.spans[unit.span].lang, &mut stated, &mut items);
                emit(unit, &text, pen, &mut items);
                if matches!(&unit.content, Content::Object(placed) if matches!(placed.paint, Paint::Items(_)))
                {
                    stated = None;
                }
                if let Content::Glyphs(shaped) = &unit.content {
                    underline(unit.span, unit.face, pen, pen + unit.width, &mut items);
                    for (index, mark) in para.marks.iter().enumerate() {
                        let (from, to) = (mark.text.start, mark.text.end);
                        if from >= unit.text.end || to <= unit.text.start {
                            continue;
                        }
                        // Where a byte of the block's text is along this unit.
                        let along = |offset: usize| {
                            let before = &para.text[unit.text.start..offset];
                            let hidden =
                                before.matches(SOFT_HYPHEN).count() * SOFT_HYPHEN.len_utf8();
                            let size = para.spans[unit.span].style.font_size;
                            let units_per_em = fonts.faces[unit.face].units_per_em;
                            scale(shaped.x_at(before.len() - hidden), size, units_per_em)
                        };
                        let left = if from <= unit.text.start {
                            0
                        } else {
                            along(from)
                        };
                        let right = if to >= unit.text.end {
                            unit.width
                        } else {
                            along(to)
                        };
                        cover(index, pen + left, pen + right);
                    }
                }
                wash.add(highlight_of(unit.span), pen, pen + unit.width, baseline);
                reach.add(link_of(unit.span), pen, pen + unit.width);
                pen += unit.width;
            }
            if i + 1 == segments.len() {
                if let Some(unit) = segment.hyphen.as_ref().filter(|_| hyphen) {
                    say(&para.spans[unit.span].lang, &mut stated, &mut items);
                    emit(unit, "-", pen, &mut items);
                    wash.add(highlight_of(unit.span), pen, pen + unit.width, baseline);
                    reach.add(link_of(unit.span), pen, pen + unit.width);
                }
                break;
            }
            // Spaces between segments. Those after the last segment hang and are not placed.
            let mut gap = segment.space_width;
            if stretch.is_some() {
                let extra = segment.spaces.min(remainder as usize) as Units;
                gap += share * segment.spaces as Units + extra;
                remainder -= extra;
            }
            let last_text = segment
                .units
                .iter()
                .rev()
                .find(|unit| matches!(unit.content, Content::Glyphs(_)));
            if let Some(unit) = last_text {
                underline(segment.space_span, unit.face, pen, pen + gap, &mut items);
            }
            wash.add(highlight_of(segment.space_span), pen, pen + gap, baseline);
            reach.add(link_of(segment.space_span), pen, pen + gap);
            for (index, mark) in para.marks.iter().enumerate() {
                if mark.text.start <= segment.gap_at && segment.gap_at < mark.text.end {
                    cover(index, pen, pen + gap);
                }
            }
            pen += gap;
        }
        // Backgrounds are painted first, so that the text is on top of them.
        wash.flush(baseline);
        let mut painted = wash.rects;
        for (mark, ends) in para.marks.iter().zip(marked) {
            let Some((from, to)) = ends.filter(|(from, to)| to > from) else {
                continue;
            };
            let (x, y) = (from, baseline - mark.above);
            let (width, height) = (to - from, mark.above + mark.below);
            if let Some(color) = mark.color {
                painted.push(Item::Rect {
                    x,
                    y,
                    width,
                    height,
                    color,
                });
            }
            painted.push(Item::Comment {
                x,
                y,
                width,
                height,
                comment: mark.comment,
            });
        }
        for (link, from, to) in reach.parts {
            let link = &para.links[link];
            painted.push(Item::Link {
                x: from,
                y: baseline - link.above,
                width: to - from,
                height: link.above + link.below,
                target: link.target.clone(),
            });
        }
        painted.append(&mut items);
        painted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pmd_style::Stylesheet;

    #[test]
    fn a_plan_is_kept_for_the_next_word_but_not_any_number_of_them() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/samples/report.pmd");
        let src = std::fs::read_to_string(path).unwrap();
        let doc = pmd_parser::parse(&src).unwrap();
        let fonts = Fonts::load(&doc, &Stylesheet::new(doc.style).unwrap()).unwrap();
        let mut shaper = Shaper::default();
        let mut kept = |features: &[([u8; 4], u32)]| {
            for word in ["office", "one", "two,", "3", "4.5"] {
                shaper.shape(&fonts, 0, &features.into(), word).unwrap();
            }
            shaper.plans.len()
        };
        // One for Latin, and one for the numbers, which have no script.
        assert_eq!(kept(&[]), 2);
        assert_eq!(kept(&[(*b"liga", 0)]), 4);
        let most = (0..100).map(|value| kept(&[(*b"ss01", value)])).max();
        assert_eq!(most, Some(MAX_PLANS));
    }
}
