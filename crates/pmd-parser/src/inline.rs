use std::ops::Range;

use crate::ast::{Attrs, Inline};
use crate::attrs::parse_attrs_at;
use crate::definitions::{Definitions, label_at};
use crate::entities::{decode_references, reference};
use crate::html;
use crate::unicode::{is_letter_or_digit, is_punctuation, is_whitespace};

/// Emphasis, struck text, links and directives nest this deep, counted from
/// the outside. What nests deeper is the text it is written with.
const MAX_DEPTH: usize = 32;
/// Targets with parentheses nested deeper than this are not links. The bound
/// keeps the cost of failed target scans linear in the input.
const MAX_PARENS: usize = 8;

/// A piece of the content. The pieces stay in the order in which they are
/// written, and what holds others is where it starts and where it ends.
enum Piece<'a> {
    /// What holds nothing: text, a code span, HTML, a line end, or a
    /// directive with no brackets.
    Leaf(Inline),
    /// An open bracket and what belongs to it, as it is written. It is text
    /// if nothing closes the bracket.
    Open(&'a str),
    /// The next of the runs.
    Run,
    /// Where a link or a directive starts, and how that is written.
    Start(&'a str),
    /// Where an image starts.
    Image,
    /// Where the last one that is open ends, and how that is written.
    End(Closed, &'a str),
}

/// A run of asterisks, of underscores or of tildes.
struct Run<'a> {
    /// The run as it is written.
    marks: &'a str,
    can_open: bool,
    can_close: bool,
    /// How many of its marks have not paired up.
    left: usize,
    /// The pairs that end at it, the innermost first.
    ends: Range<usize>,
    /// The outermost of the pairs that start at it.
    starts: Option<usize>,
}

impl Run<'_> {
    fn mark(&self) -> u8 {
        self.marks.as_bytes()[0]
    }
}

/// Marks of one run that open emphasis or struck text, and as many of another
/// that close it.
struct Pair {
    /// How many marks each of the two runs gave.
    marks: usize,
    /// The next pair that starts at the same run, inside this one.
    inside: Option<usize>,
}

/// What an open bracket would start if it is closed.
#[derive(Clone, Copy)]
enum Opener<'a> {
    Link,
    Image,
    /// An inline directive, with its name.
    Directive(&'a str),
}

/// A bracket that is still open.
struct Bracket<'a> {
    opener: Opener<'a>,
    /// The index of its piece.
    piece: usize,
    /// Where the text after it starts.
    from: usize,
    /// Whether a bracket was opened after it.
    holds: bool,
    /// How many runs were waiting when it was opened.
    waiting: usize,
}

/// What a closing bracket completed, apart from its content.
enum Closed {
    Link(Goal),
    Image(Goal),
    Directive(String, Attrs),
}

/// Where a link or an image goes.
#[derive(Default)]
struct Goal {
    target: String,
    title: String,
    /// The definition that these are from, if it names one.
    definition: Option<usize>,
}

/// What has been read.
#[derive(Default)]
struct Read<'a> {
    pieces: Vec<Piece<'a>>,
    /// The text after the last piece.
    text: String,
    runs: Vec<Run<'a>>,
    /// The runs that wait for the end of the brackets they are in, to pair up
    /// there: their indexes.
    waiting: Vec<usize>,
    pairs: Vec<Pair>,
    /// The brackets that are still open.
    brackets: Vec<Bracket<'a>>,
}

impl<'a> Read<'a> {
    fn push(&mut self, piece: Piece<'a>) {
        if !self.text.is_empty() {
            let text = Inline::Text(std::mem::take(&mut self.text));
            self.pieces.push(Piece::Leaf(text));
        }
        self.pieces.push(piece);
    }

    /// Opens a bracket that is written as `src[at..from]`.
    fn open(&mut self, opener: Opener<'a>, src: &'a str, at: usize, from: usize) {
        self.push(Piece::Open(&src[at..from]));
        if let Some(last) = self.brackets.last_mut() {
            last.holds = true;
        }
        self.brackets.push(Bracket {
            opener,
            piece: self.pieces.len() - 1,
            from,
            holds: false,
            waiting: self.waiting.len(),
        });
    }

    /// Makes `closed` of the bracket and of what has come after it. `written`
    /// is how its end is written.
    fn close(&mut self, bracket: &Bracket<'a>, closed: Closed, written: &'a str) {
        self.pair_up(bracket.waiting);
        if let Piece::Open(start) = self.pieces[bracket.piece] {
            self.pieces[bracket.piece] = match closed {
                Closed::Image(..) => Piece::Image,
                _ => Piece::Start(start),
            };
        }
        self.push(Piece::End(closed, written));
    }

    /// Pairs up the runs that are waiting, from the one at `from` on: runs of
    /// `*` and of `_` into emphasis and strong emphasis, following
    /// CommonMark's delimiter algorithm. Runs of `~` pair up into struck text
    /// the same way, a run with the nearest run before it that has as many
    /// tildes.
    fn pair_up(&mut self, from: usize) {
        // The runs that can still open something, and for each kind of closer
        // how many of these, from the first, are known not to match it.
        let mut openers: Vec<usize> = Vec::new();
        let mut floor = [[[0usize; 3]; 2]; 3];
        for at in self.waiting.drain(from..) {
            let (before, rest) = self.runs.split_at_mut(at);
            let run = &mut rest[0];
            let (mark, len) = (run.mark(), run.marks.len());
            let of_mark = match mark {
                b'*' => 0,
                b'_' => 1,
                _ => 2,
            };
            let first = self.pairs.len();
            while run.can_close && run.left > 0 {
                let kind = &mut floor[of_mark][usize::from(run.can_open)][len % 3];
                let matches = |opener: &Run<'_>| {
                    // CommonMark's "rule of three" for runs that can both open and close.
                    let three = (opener.can_close || run.can_open)
                        && (opener.marks.len() + len).is_multiple_of(3)
                        && !len.is_multiple_of(3);
                    // Tildes pair with as many tildes.
                    let fits = match mark {
                        b'~' => opener.left == run.left,
                        _ => !three,
                    };
                    opener.mark() == mark && fits
                };
                let found = openers[*kind..]
                    .iter()
                    .rposition(|&opener| matches(&before[opener]));
                let Some(k) = found.map(|k| k + *kind) else {
                    *kind = openers.len();
                    break;
                };
                let opener = &mut before[openers[k]];
                let marks = match mark {
                    b'~' => run.left,
                    _ => run.left.min(opener.left).min(2),
                };
                let inside = opener.starts.replace(self.pairs.len());
                self.pairs.push(Pair { marks, inside });
                opener.left -= marks;
                run.left -= marks;
                // What is between the two opens nothing any more.
                openers.truncate(k + usize::from(opener.left > 0));
                for f in floor.iter_mut().flatten().flatten() {
                    *f = (*f).min(openers.len());
                }
            }
            run.ends = first..self.pairs.len();
            if run.can_open && run.left > 0 {
                openers.push(at);
            }
        }
    }
}

/// Reads the content of a paragraph, a heading or a cell. `named` is the
/// definitions of the body, which a link or an image by reference names.
pub(crate) fn parse_inlines(src: &str, named: &Definitions) -> Vec<Inline> {
    let b = src.as_bytes();
    let mut read = Read::default();
    // A link holds no link: once a link has come, the brackets of links that
    // were open around it close nothing. They are the lowest of the brackets,
    // this many.
    let mut around = 0;
    // no_closer[n]: no run of exactly n backticks remains ahead.
    let mut no_closer: Vec<bool> = Vec::new();
    // The ends of HTML that are not ahead, looked for once.
    let mut missing = html::Missing::default();
    let mut pos = 0;

    while pos < b.len() {
        match b[pos] {
            b'\\' => match b.get(pos + 1) {
                Some(b'\n') => {
                    // What is before the backslash is text, spaces too.
                    read.push(Piece::Leaf(Inline::HardBreak));
                    pos = skip_spaces(b, pos + 2);
                }
                Some(c) if c.is_ascii_punctuation() => {
                    read.text.push(*c as char);
                    pos += 2;
                }
                _ => {
                    read.text.push('\\');
                    pos += 1;
                }
            },
            b'\n' => {
                // Two or more spaces before the line end make it a hard break.
                let br = if src[..pos].ends_with("  ") {
                    Inline::HardBreak
                } else {
                    Inline::SoftBreak
                };
                // The spaces and tabs before it are not text.
                let kept = read.text.trim_end_matches([' ', '\t']).len();
                read.text.truncate(kept);
                read.push(Piece::Leaf(br));
                pos = skip_spaces(b, pos + 1);
            }
            b'`' => {
                let n = run(b, pos, b'`');
                let start = pos + n;
                match find_code_close(b, start, n, &mut no_closer) {
                    Some(close) => {
                        let code = Inline::Code(code_text(&src[start..close]));
                        read.push(Piece::Leaf(code));
                        pos = close + n;
                    }
                    None => {
                        read.text.push_str(&src[pos..start]);
                        pos = start;
                    }
                }
            }
            ch @ (b'*' | b'_' | b'~') => {
                let n = run(b, pos, ch);
                let marks = &src[pos..pos + n];
                let before = src[..pos].chars().next_back();
                let after = src[pos + n..].chars().next();
                let (can_open, can_close) = flanking(char::from(ch), before, after);
                // One tilde or two strike text, and a longer run is text.
                if (ch != b'~' || n <= 2) && (can_open || can_close) {
                    read.push(Piece::Run);
                    read.waiting.push(read.runs.len());
                    read.runs.push(Run {
                        marks,
                        can_open,
                        can_close,
                        left: n,
                        ends: 0..0,
                        starts: None,
                    });
                } else {
                    read.text.push_str(marks);
                }
                pos += n;
            }
            b'!' if b.get(pos + 1) == Some(&b'[') => {
                read.open(Opener::Image, src, pos, pos + 2);
                pos += 2;
            }
            b'[' => {
                read.open(Opener::Link, src, pos, pos + 1);
                pos += 1;
            }
            b':' => {
                // A colon inside a word or after another colon starts nothing.
                let joined = src[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| is_letter_or_digit(c) || c == ':');
                let after = pos + 1 + if joined { 0 } else { name_len(&b[pos + 1..]) };
                let name = &src[pos + 1..after];
                let leaf = match b.get(after) {
                    Some(b'{') if !name.is_empty() => parse_attrs_at(&src[after..]),
                    _ => None,
                };
                if let Some((attrs, len)) = leaf {
                    read.push(Piece::Leaf(Inline::Directive {
                        name: name.to_string(),
                        attrs,
                        content: Vec::new(),
                    }));
                    pos = after + len;
                } else if !name.is_empty() && b.get(after) == Some(&b'[') {
                    read.open(Opener::Directive(name), src, pos, after + 1);
                    pos = after + 1;
                } else {
                    read.text.push(':');
                    pos += 1;
                }
            }
            b']' => {
                let Some(bracket) = read.brackets.pop() else {
                    read.text.push(']');
                    pos += 1;
                    continue;
                };
                let active = read.brackets.len() >= around;
                around = around.min(read.brackets.len());
                // With no target after it, a link or an image can name a
                // definition.
                let to = || {
                    destination(src, pos + 1)
                        .or_else(|| reference_at(src, (bracket.from, pos), bracket.holds, named))
                };
                let closed = match bracket.opener {
                    Opener::Link if !active => None,
                    Opener::Link => to().map(|(goal, end)| (Closed::Link(goal), end)),
                    Opener::Image => to().map(|(goal, end)| (Closed::Image(goal), end)),
                    // Its attribute block is optional.
                    Opener::Directive(name) => {
                        let (attrs, len) = parse_attrs_at(&src[pos + 1..]).unwrap_or_default();
                        Some((Closed::Directive(name.to_string(), attrs), pos + 1 + len))
                    }
                };
                match closed {
                    Some((closed, end)) => {
                        if matches!(closed, Closed::Link(..)) {
                            around = read.brackets.len();
                        }
                        read.close(&bracket, closed, &src[pos..end]);
                        pos = end;
                    }
                    // What it held is now in the bracket around it.
                    None => {
                        read.text.push(']');
                        pos += 1;
                    }
                }
            }
            b'&' => match reference(&src[pos..]) {
                // A space that is written so is not one that the end of a
                // line drops: it is kept apart from the text before it.
                Some((chars, len)) if chars.ends_with([' ', '\t']) => {
                    read.push(Piece::Leaf(Inline::Text(chars)));
                    pos += len;
                }
                Some((chars, len)) => {
                    read.text.push_str(&chars);
                    pos += len;
                }
                None => {
                    read.text.push('&');
                    pos += 1;
                }
            },
            b'<' => match address(&src[pos..]) {
                Some((shown, target, len)) => {
                    around = read.brackets.len();
                    let end = pos + len;
                    read.push(Piece::Start(&src[pos..pos + 1]));
                    read.push(Piece::Leaf(Inline::Text(shown)));
                    let link = Closed::Link(Goal {
                        target,
                        ..Goal::default()
                    });
                    read.push(Piece::End(link, &src[end - 1..end]));
                    pos = end;
                }
                None => match html::inline(src, pos, &mut missing) {
                    Some(len) => {
                        let html = Inline::Html(src[pos..pos + len].to_string());
                        read.push(Piece::Leaf(html));
                        pos += len;
                    }
                    None => {
                        read.text.push('<');
                        pos += 1;
                    }
                },
            },
            _ => {
                let special = |c: &u8| {
                    matches!(
                        c,
                        b'\\'
                            | b'\n'
                            | b'`'
                            | b'*'
                            | b'_'
                            | b'~'
                            | b'['
                            | b']'
                            | b'!'
                            | b':'
                            | b'<'
                            | b'&'
                    )
                };
                let end = b[pos + 1..]
                    .iter()
                    .position(special)
                    .map_or(b.len(), |i| pos + 1 + i);
                read.text.push_str(&src[pos..end]);
                pos = end;
            }
        }
    }
    read.pair_up(0);
    Tree::of(read, named)
}

/// An address between `<` and `>` at the start of `s`, as CommonMark's
/// autolinks are: its text, its target, and the length of it all. The
/// address is a scheme, a colon and what follows, or an e-mail address,
/// whose target begins with `mailto:`. It is found by what is written, and
/// the character references in it are read after that.
fn address(s: &str) -> Option<(String, String, usize)> {
    let stop = |c: char| matches!(c, '<' | '>' | ' ') || c.is_ascii_control();
    let end = 1 + s[1..].find(stop)?;
    let inner = &s[1..end];
    if !s[end..].starts_with('>') {
        return None;
    }
    let b = inner.as_bytes();
    let scheme = b
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-'))
        .count();
    if (2..=32).contains(&scheme) && b[0].is_ascii_alphabetic() && b.get(scheme) == Some(&b':') {
        let text = decode_references(inner);
        return Some((text.clone(), text, end + 1));
    }
    let (name, host) = inner.split_once('@')?;
    let in_name = |c: u8| c.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&c);
    let label = |label: &str| {
        let b = label.as_bytes();
        (1..=63).contains(&b.len())
            && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-')
            && b[0] != b'-'
            && b[b.len() - 1] != b'-'
    };
    let email = !name.is_empty() && name.bytes().all(in_name) && host.split('.').all(label);
    // There is no semicolon in one, and so no character reference.
    email.then(|| (inner.to_string(), format!("mailto:{inner}"), end + 1))
}

/// The length of the directive name that `b` starts with: `[a-z][a-z0-9-]*`.
fn name_len(b: &[u8]) -> usize {
    if !b.first().is_some_and(u8::is_ascii_lowercase) {
        return 0;
    }
    b.iter()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || **c == b'-')
        .count()
}

fn run(b: &[u8], at: usize, ch: u8) -> usize {
    b[at..].iter().take_while(|&&c| c == ch).count()
}

fn skip_spaces(b: &[u8], at: usize) -> usize {
    at + b
        .get(at..)
        .map_or(0, |rest| rest.iter().take_while(|&&c| c == b' ').count())
}

/// Finds the start of the next run of exactly `n` backticks.
fn find_code_close(b: &[u8], from: usize, n: usize, no_closer: &mut Vec<bool>) -> Option<usize> {
    if no_closer.get(n).copied().unwrap_or(false) {
        return None;
    }
    let mut i = from;
    while i < b.len() {
        if b[i] == b'`' {
            let m = run(b, i, b'`');
            if m == n {
                return Some(i);
            }
            i += m;
        } else {
            i += 1;
        }
    }
    if no_closer.len() <= n {
        no_closer.resize(n + 1, false);
    }
    no_closer[n] = true;
    None
}

fn code_text(raw: &str) -> String {
    let s = raw.replace('\n', " ");
    if s.len() >= 2 && s.starts_with(' ') && s.ends_with(' ') && s.bytes().any(|c| c != b' ') {
        s[1..s.len() - 1].to_string()
    } else {
        s
    }
}

/// The target of a link or of an image and its title, in the parentheses
/// that start at `at`, and where the text goes on after the parentheses. The
/// title is empty if there is none. The target is written as it is or between
/// `<` and `>`, and spaces, tabs and one line end may stand before it and
/// after it. The title comes after them, between double quotes, single quotes
/// or parentheses.
fn destination(src: &str, at: usize) -> Option<(Goal, usize)> {
    let b = src.as_bytes();
    if b.get(at) != Some(&b'(') {
        return None;
    }
    let (target, i) = target_at(src, skip_blank(b, at + 1))?;
    let mut goal = Goal {
        target,
        ..Goal::default()
    };
    let after = skip_blank(b, i);
    if b.get(after) == Some(&b')') {
        return Some((goal, after + 1));
    }
    // Something stands between the target and the title.
    if after == i {
        return None;
    }
    let (title, i) = title_at(src, after)?;
    goal.title = title;
    let i = skip_blank(b, i);
    (b.get(i) == Some(&b')')).then_some((goal, i + 1))
}

/// The target and the title of the definition that a link or an image
/// names, and where the text goes on after it. `text` is where the text
/// between its brackets starts and ends. A label in brackets after it is
/// the name, and `[]` or nothing says that the text is the name, which it
/// cannot be if it `holds` a bracket.
fn reference_at(
    src: &str,
    text: (usize, usize),
    holds: bool,
    named: &Definitions,
) -> Option<(Goal, usize)> {
    if named.is_empty() {
        return None;
    }
    let after = text.1 + 1;
    let (label, end) = if let Some(end) = label_at(src, after) {
        (&src[after + 1..end - 1], end)
    } else if holds {
        return None;
    } else if src[after..].starts_with("[]") {
        (&src[text.0..text.1], after + 2)
    } else {
        (&src[text.0..text.1], after)
    };
    let (at, target, title) = named.get(label)?;
    let goal = Goal {
        target: target.to_string(),
        title: title.to_string(),
        definition: Some(at),
    };
    Some((goal, end))
}

/// An escape or a character by name or number, or else the character at
/// `i`: it is added to `out`, and `i` moves past it.
fn one(src: &str, out: &mut String, i: &mut usize) {
    let b = src.as_bytes();
    match b[*i] {
        b'\\' if b.get(*i + 1).is_some_and(u8::is_ascii_punctuation) => {
            out.push(char::from(b[*i + 1]));
            *i += 2;
        }
        b'&' => match reference(&src[*i..]) {
            Some((chars, len)) => {
                out.push_str(&chars);
                *i += len;
            }
            None => {
                out.push('&');
                *i += 1;
            }
        },
        _ => {
            let c = src[*i..].chars().next().unwrap_or_default();
            out.push(c);
            *i += c.len_utf8().max(1);
        }
    }
}

/// The target of a link that starts at `at`, written as it is or between
/// `<` and `>`: the target, and where it ends. Written as it is, it ends
/// before a space, a line end or a parenthesis that closes none of its own.
pub(crate) fn target_at(src: &str, at: usize) -> Option<(String, usize)> {
    let b = src.as_bytes();
    let mut out = String::new();
    let mut i = at;
    if b.get(i) == Some(&b'<') {
        i += 1;
        loop {
            match *b.get(i)? {
                b'>' => return Some((out, i + 1)),
                b'<' | b'\n' => return None,
                _ => one(src, &mut out, &mut i),
            }
        }
    }
    let mut parens = 0usize;
    while i < b.len() {
        match b[i] {
            b')' if parens == 0 => break,
            b')' => {
                parens -= 1;
                out.push(')');
                i += 1;
            }
            b'(' if parens == MAX_PARENS => return None,
            b'(' => {
                parens += 1;
                out.push('(');
                i += 1;
            }
            c if c == b' ' || c.is_ascii_control() => break,
            _ => one(src, &mut out, &mut i),
        }
    }
    (parens == 0).then_some((out, i))
}

/// The title that starts at `at` with its mark, a quote or a parenthesis:
/// the title, and where the text goes on after the mark that closes it.
pub(crate) fn title_at(src: &str, at: usize) -> Option<(String, usize)> {
    let b = src.as_bytes();
    let close = match *b.get(at)? {
        b'(' => b')',
        quote @ (b'"' | b'\'') => quote,
        _ => return None,
    };
    let mut title = String::new();
    let mut i = at + 1;
    loop {
        match *b.get(i)? {
            mark if mark == close => return Some((title, i + 1)),
            b'(' if close == b')' => return None,
            // No line of a title is blank.
            b'\n' if b.get(skip_blank(b, i)) == Some(&b'\n') => return None,
            _ => one(src, &mut title, &mut i),
        }
    }
}

/// Where the spaces, the tabs and the one line end that start at `at` end.
pub(crate) fn skip_blank(b: &[u8], at: usize) -> usize {
    let blank = |at: usize| {
        at + b[at..]
            .iter()
            .take_while(|c| matches!(c, b' ' | b'\t'))
            .count()
    };
    let end = blank(at);
    if b.get(end) == Some(&b'\n') {
        blank(end + 1)
    } else {
        end
    }
}

/// Whether a run of asterisks or of underscores can open emphasis, and
/// whether it can close it: section 3.3 of `SPEC.md`. `mark` is `*` or `_`,
/// `before` is the character before the run and `after` the one after it.
/// The start and the end of the text are `None`, and count as whitespace.
/// A run of tildes opens and closes struck text as a run of asterisks does
/// emphasis.
///
/// ```
/// // Between a letter and punctuation, an asterisk opens nothing.
/// assert_eq!(pmd_parser::flanking('*', Some('a'), Some('"')), (false, true));
/// // Inside a word, an underscore opens and closes nothing.
/// assert_eq!(pmd_parser::flanking('_', Some('a'), Some('b')), (false, false));
/// ```
pub fn flanking(mark: char, before: Option<char>, after: Option<char>) -> (bool, bool) {
    let space = |c: Option<char>| c.is_none_or(is_whitespace);
    let punct = |c: Option<char>| c.is_some_and(is_punctuation);
    let left = !space(after) && (!punct(after) || space(before) || punct(before));
    let right = !space(before) && (!punct(before) || space(after) || punct(after));
    if mark == '_' {
        // An underscore inside a word opens and closes nothing.
        (
            left && (!right || punct(before)),
            right && (!left || punct(after)),
        )
    } else {
        (left, right)
    }
}

/// The tree that the pieces make, put together from the first to the last.
#[derive(Default)]
struct Tree {
    /// What is done, and in no other yet. It is at the level that started
    /// last, and before that at the ones around it.
    done: Vec<Inline>,
    /// Where each level that has started begins in `done`.
    levels: Vec<usize>,
    /// How many emphases, struck texts, links and directives have started.
    /// The ones after the first `MAX_DEPTH` are text, and no level.
    depth: usize,
    /// How many images have started. Nothing in one is a level: all that
    /// comes is the text of the outermost one.
    images: usize,
    /// The text of the image, without the markup in it.
    alt: String,
    /// Whether there is HTML in the image.
    html: bool,
}

impl Tree {
    /// Marks the definitions that a link or an image of the tree names.
    fn of(read: Read<'_>, named: &Definitions) -> Vec<Inline> {
        // Most texts are leaves alone, which this has room for and no more.
        let most = read.pieces.len() + usize::from(!read.text.is_empty());
        let mut tree = Tree {
            done: Vec::with_capacity(most),
            ..Tree::default()
        };
        let mut runs = read.runs.into_iter();
        for piece in read.pieces {
            match piece {
                Piece::Leaf(inline) => tree.add(inline),
                Piece::Open(written) => tree.text(written),
                Piece::Run => {
                    let Some(run) = runs.next() else { continue };
                    for pair in &read.pairs[run.ends.clone()] {
                        tree.end(&run.marks[..pair.marks], |content| {
                            match (run.mark(), pair.marks) {
                                (b'~', _) => Inline::Strike(content),
                                (_, 2) => Inline::Strong(content),
                                _ => Inline::Emph(content),
                            }
                        });
                    }
                    tree.text(&run.marks[..run.left]);
                    let mut starts = run.starts;
                    while let Some(pair) = starts.map(|at| &read.pairs[at]) {
                        tree.start(&run.marks[..pair.marks]);
                        starts = pair.inside;
                    }
                }
                Piece::Start(written) => tree.start(written),
                Piece::Image => tree.images += 1,
                Piece::End(closed, written) => match closed {
                    Closed::Link(goal) => {
                        // One that nests too deep is text, and names nothing.
                        if tree.depth <= MAX_DEPTH {
                            named.mark(goal.definition);
                        }
                        tree.end(written, |content| Inline::Link {
                            target: goal.target,
                            title: goal.title,
                            content,
                        });
                    }
                    Closed::Image(goal) => {
                        named.mark(goal.definition);
                        tree.end_image(goal.target, goal.title);
                    }
                    Closed::Directive(name, attrs) => {
                        tree.end(written, |content| Inline::Directive {
                            name,
                            attrs,
                            content,
                        });
                    }
                },
            }
        }
        if !read.text.is_empty() {
            tree.add(Inline::Text(read.text));
        }
        tree.done.shrink_to_fit();
        tree.done
    }

    fn add(&mut self, inline: Inline) {
        if self.images > 0 {
            match inline {
                Inline::Text(text) | Inline::Code(text) => self.alt.push_str(&text),
                Inline::Html(text) => {
                    self.alt.push_str(&text);
                    self.html = true;
                }
                Inline::SoftBreak | Inline::HardBreak => self.alt.push(' '),
                // A directive with no brackets has no text.
                _ => {}
            }
            return;
        }
        // Text goes to the text before it.
        if let Inline::Text(more) = &inline {
            let from = self.levels.last().copied().unwrap_or(0);
            if let Some(Inline::Text(before)) = self.done[from..].last_mut() {
                before.push_str(more);
                return;
            }
        }
        self.done.push(inline);
    }

    fn text(&mut self, text: &str) {
        if !text.is_empty() {
            self.add(Inline::Text(text.to_string()));
        }
    }

    /// Starts something that counts for the depth, and that is written so.
    fn start(&mut self, written: &str) {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            self.text(written);
        } else if self.images == 0 {
            self.levels.push(self.done.len());
        }
    }

    /// Ends what started last. `make` makes it of its content.
    fn end(&mut self, written: &str, make: impl FnOnce(Vec<Inline>) -> Inline) {
        if self.depth > MAX_DEPTH {
            self.text(written);
        } else if self.images == 0 {
            let from = self.levels.pop().unwrap_or(0);
            let content = self.done.drain(from..).collect();
            self.add(make(content));
        }
        self.depth -= 1;
    }

    fn end_image(&mut self, target: String, title: String) {
        self.images -= 1;
        if self.images == 0 {
            let image = Inline::Image {
                target,
                title,
                alt: std::mem::take(&mut self.alt),
                html: std::mem::take(&mut self.html),
            };
            self.add(image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::growth::in_line_with_length;

    /// Reads a text of a body that holds no definition.
    fn parse_inlines(src: &str) -> Vec<Inline> {
        super::parse_inlines(src, &Definitions::default())
    }
    use Inline::*;

    fn t(s: &str) -> Inline {
        Text(s.to_string())
    }

    fn link(target: &str, content: Vec<Inline>) -> Inline {
        Link {
            target: target.to_string(),
            title: String::new(),
            content,
        }
    }

    #[test]
    fn emphasis_and_strong() {
        assert_eq!(
            parse_inlines("a *b* **c**"),
            [t("a "), Emph(vec![t("b")]), t(" "), Strong(vec![t("c")])]
        );
        assert_eq!(parse_inlines("***a***"), [Emph(vec![Strong(vec![t("a")])])]);
        assert_eq!(parse_inlines("*a**"), [Emph(vec![t("a")]), t("*")]);
    }

    #[test]
    fn underscores_are_emphasis_but_inside_a_word() {
        assert_eq!(
            parse_inlines("_a_ __b__"),
            [Emph(vec![t("a")]), t(" "), Strong(vec![t("b")])]
        );
        assert_eq!(parse_inlines("___a___"), [Emph(vec![Strong(vec![t("a")])])]);
        assert_eq!(parse_inlines("snake_case_name"), [t("snake_case_name")]);
        assert_eq!(parse_inlines("a_b_ and _c_d"), [t("a_b_ and _c_d")]);
        assert_eq!(parse_inlines("é_è_é and 1_2_3"), [t("é_è_é and 1_2_3")]);
        // After punctuation an underscore opens, and before it one closes.
        assert_eq!(parse_inlines("a-_(b)_"), [t("a-"), Emph(vec![t("(b)")])]);
        assert_eq!(parse_inlines("_(b)_-a"), [Emph(vec![t("(b)")]), t("-a")]);
        assert_eq!(parse_inlines("__a_"), [t("_"), Emph(vec![t("a")])]);
    }

    #[test]
    fn a_run_pairs_with_a_run_of_its_own_character() {
        assert_eq!(parse_inlines("*a_"), [t("*a_")]);
        assert_eq!(parse_inlines("_a*"), [t("_a*")]);
        assert_eq!(parse_inlines("*a_ and _b*"), [Emph(vec![t("a_ and _b")])]);
        assert_eq!(parse_inlines("_a*b_"), [Emph(vec![t("a*b")])]);
        assert_eq!(
            parse_inlines("*a _b_*"),
            [Emph(vec![t("a "), Emph(vec![t("b")])])]
        );
        assert_eq!(
            parse_inlines("**a _b_ c**"),
            [Strong(vec![t("a "), Emph(vec![t("b")]), t(" c")])]
        );
    }

    #[test]
    fn punctuation_beside_a_run_decides_what_it_does() {
        // Between a word and punctuation a run opens nothing, and between
        // punctuation and a word it closes nothing.
        assert_eq!(parse_inlines("a*\"b\"*"), [t("a*\"b\"*")]);
        assert_eq!(parse_inlines("*(a)*b"), [t("*(a)*b")]);
        assert_eq!(
            parse_inlines("a *\"b\"* c"),
            [t("a "), Emph(vec![t("\"b\"")]), t(" c")]
        );
        assert_eq!(
            parse_inlines("(*\"b\"*)"),
            [t("("), Emph(vec![t("\"b\"")]), t(")")]
        );
        // A symbol is punctuation: a currency sign, a quotation mark that
        // is not of ASCII, a full stop of Chinese.
        assert_eq!(parse_inlines("*£*bravo"), [t("*£*bravo")]);
        assert_eq!(parse_inlines("a*«b»*"), [t("a*«b»*")]);
        assert_eq!(parse_inlines("中*。*文"), [t("中*。*文")]);
        // A letter is not, of whatever script.
        assert_eq!(
            parse_inlines("中*文*字"),
            [t("中"), Emph(vec![t("文")]), t("字")]
        );
        // A no-break space is whitespace.
        assert_eq!(parse_inlines("*\u{a0}a\u{a0}*"), [t("*\u{a0}a\u{a0}*")]);
        // A code span and a link start and end with punctuation.
        assert_eq!(
            parse_inlines("a*`b`*"),
            [t("a*"), Code("b".to_string()), t("*")]
        );
    }

    #[test]
    fn a_character_is_written_by_name_or_by_number() {
        assert_eq!(
            parse_inlines("&copy; &#169; &#xA9; &amp; AT&T &x; &copy"),
            [t("© © © & AT&T &x; &copy")]
        );
        // What it gives is text, and opens and closes nothing.
        assert_eq!(parse_inlines("&#42;a&#42;"), [t("*a*")]);
        assert_eq!(parse_inlines("&#91;a](b)"), [t("[a](b)")]);
        assert_eq!(
            parse_inlines("\\&copy; and `&copy;`"),
            [t("&copy; and "), Code("&copy;".to_string())]
        );
        // It is read in a target.
        assert_eq!(
            parse_inlines("[a](b?c&amp;d&e=&#102;)"),
            [link("b?c&d&e=f", vec![t("a")])]
        );
        // A space written so stays at the end of a line, and makes no
        // hard break of it.
        assert_eq!(
            parse_inlines("a&#32;&#32;\nb&nbsp;"),
            [t("a  "), SoftBreak, t("b\u{a0}")]
        );
    }

    #[test]
    fn rule_of_three() {
        assert_eq!(
            parse_inlines("*foo**bar**baz*"),
            [Emph(vec![t("foo"), Strong(vec![t("bar")]), t("baz")])]
        );
    }

    #[test]
    fn tildes_strike_text() {
        let struck = |s: &str| Strike(vec![t(s)]);
        // One tilde on each side, or two.
        assert_eq!(
            parse_inlines("was ~~20~~, ~now~ 15"),
            [t("was "), struck("20"), t(", "), struck("now"), t(" 15")]
        );
        // Inside a word too, as asterisks are.
        assert_eq!(parse_inlines("H~2~O"), [t("H"), struck("2"), t("O")]);
        assert_eq!(parse_inlines("a~~b~~c"), [t("a"), struck("b"), t("c")]);
        // A run pairs with the nearest run before it of as many tildes.
        assert_eq!(parse_inlines("~~a~"), [t("~~a~")]);
        assert_eq!(parse_inlines("~a~~"), [t("~a~~")]);
        assert_eq!(parse_inlines("~~a~ and ~a~~"), [struck("a~ and ~a")]);
        assert_eq!(parse_inlines("~~a~b~~"), [struck("a~b")]);
        assert_eq!(
            parse_inlines("~~about ~5 items~~"),
            [struck("about ~5 items")]
        );
        assert_eq!(parse_inlines("~a~~b~"), [struck("a~~b")]);
        assert_eq!(parse_inlines("~~a~~b~~"), [struck("a"), t("b~~")]);
        assert_eq!(
            parse_inlines("~~a ~b~ c~~"),
            [Strike(vec![t("a "), struck("b"), t(" c")])]
        );
        // Three tildes or more are text, and close nothing.
        assert_eq!(parse_inlines("x ~~~a~~~"), [t("x ~~~a~~~")]);
        assert_eq!(parse_inlines("~~a~~~"), [t("~~a~~~")]);
        assert_eq!(parse_inlines("~~a~~~~b~~"), [struck("a~~~~b")]);
        // A run opens and closes where a run of asterisks does.
        assert_eq!(parse_inlines("~~ a~~ and ~~a ~~"), [t("~~ a~~ and ~~a ~~")]);
        assert_eq!(parse_inlines("a~~\"b\"~~"), [t("a~~\"b\"~~")]);
        assert_eq!(
            parse_inlines("a ~ b ~ c and ~5 or ~6"),
            [t("a ~ b ~ c and ~5 or ~6")]
        );
        // With emphasis, the one that closes first is the one that is read.
        assert_eq!(
            parse_inlines("*~~a~~* ~~*b*~~"),
            [
                Emph(vec![struck("a")]),
                t(" "),
                Strike(vec![Emph(vec![t("b")])])
            ]
        );
        assert_eq!(parse_inlines("*~~a*~~"), [Emph(vec![t("~~a")]), t("~~")]);
        assert_eq!(parse_inlines("~~*a~~*"), [struck("*a"), t("*")]);
        // A link and a code span bind tighter, and a backslash makes a
        // tilde text.
        assert_eq!(
            parse_inlines("~~[a](x:y)~~ [~~b](x:y)~~"),
            [
                Strike(vec![link("x:y", vec![t("a")])]),
                t(" "),
                link("x:y", vec![t("~~b")]),
                t("~~")
            ]
        );
        assert_eq!(parse_inlines("~~`a~~`"), [t("~~"), Code("a~~".into())]);
        assert_eq!(parse_inlines("\\~~a~~ ~\\~a~"), [t("~~a~~ "), struck("~a")]);
    }

    #[test]
    fn unpaired_markers_are_text() {
        assert_eq!(
            parse_inlines("2 * 3 * 4 and *open"),
            [t("2 * 3 * 4 and *open")]
        );
        assert_eq!(parse_inlines("a] [b"), [t("a] [b")]);
        assert_eq!(parse_inlines("`open"), [t("`open")]);
    }

    #[test]
    fn code_spans() {
        assert_eq!(
            parse_inlines("`a*b*` and `` c`d ``"),
            [
                Code("a*b*".to_string()),
                t(" and "),
                Code("c`d".to_string())
            ]
        );
    }

    #[test]
    fn links_and_images() {
        assert_eq!(
            parse_inlines("[*x*](https://e.com/a_(b))"),
            [link("https://e.com/a_(b)", vec![Emph(vec![t("x")])])]
        );
        assert_eq!(
            parse_inlines("![alt *text*](asset:chart)"),
            [Image {
                target: "asset:chart".to_string(),
                title: String::new(),
                alt: "alt text".to_string(),
                html: false,
            }]
        );
    }

    fn directive(name: &str, attrs: &str, content: Vec<Inline>) -> Inline {
        Directive {
            name: name.to_string(),
            attrs: crate::attrs::parse_attrs(attrs).unwrap(),
            content,
        }
    }

    #[test]
    fn inline_directives() {
        assert_eq!(
            parse_inlines("a :span[b *c*]{.x lang=fr} d"),
            [
                t("a "),
                directive("span", "{.x lang=fr}", vec![t("b "), Emph(vec![t("c")])]),
                t(" d")
            ]
        );
        assert_eq!(
            parse_inlines("see :page{of=intro}."),
            [t("see "), directive("page", "{of=intro}", vec![]), t(".")]
        );
        assert_eq!(
            parse_inlines(":a[]:b-2[x]"),
            [
                directive("a", "{}", vec![]),
                directive("b-2", "{}", vec![t("x")])
            ]
        );
        // They nest, inside each other and inside links and emphasis.
        assert_eq!(
            parse_inlines("*[:a[:b[x]{#i}]](#t)*"),
            [Emph(vec![link(
                "#t",
                vec![directive(
                    "a",
                    "{}",
                    vec![directive("b", "{#i}", vec![t("x")])]
                )]
            )])]
        );
        assert_eq!(
            parse_inlines("![a :k[b] c](asset:p)"),
            [Image {
                target: "asset:p".to_string(),
                title: String::new(),
                alt: "a b c".to_string(),
                html: false,
            }]
        );
        // A quoted value may hold a brace or a bracket.
        assert_eq!(
            parse_inlines(r#":a[x]{k="}]"}"#),
            [directive("a", r#"{k="}]"}"#, vec![t("x")])]
        );
    }

    #[test]
    fn colons_that_start_no_directive_are_text() {
        for text in [
            "at 10:30, note: this",
            ":smile: and :name alone",
            "a:b[c] and std::vec[0] and https://e.com/x[1]",
            ":Name[x] :9[x] :-a[x] :[x] :{.a}",
            ":a{bad} :a{k=} :a{.x",
            ":a[never closed",
            r"\:a[x] \:a{.b}",
        ] {
            assert_eq!(parse_inlines(text), [t(&text.replace('\\', ""))], "{text}");
        }
        // A letter or a digit of any script joins it to the word, and so does
        // an accent that is a character of its own.
        for before in [
            "\u{e9}", "\u{5b89}", "\u{663}", "\u{b2}", "e\u{301}", "\u{93f}", "\u{378}",
        ] {
            let text = format!("{before}:a[x]");
            assert_eq!(parse_inlines(&text), [t(&text)]);
        }
        // Punctuation, a symbol and what is not seen do not.
        for before in [
            "_",
            "-",
            ")",
            "\u{20ac}",
            "\u{1f600}",
            "\u{a0}",
            "\u{200b}",
            "\u{3002}",
        ] {
            let text = format!("{before}:a[x]");
            assert_eq!(
                parse_inlines(&text),
                [t(before), directive("a", "{}", vec![t("x")])]
            );
        }
        // An attribute block that is not one is text after the directive.
        assert_eq!(
            parse_inlines(":a[x]{bad}"),
            [directive("a", "{}", vec![t("x")]), t("{bad}")]
        );
        // The block is on one line.
        assert_eq!(
            parse_inlines(":a{k=\"x\ny\"}"),
            [t(":a{k=\"x"), SoftBreak, t("y\"}")]
        );
    }

    #[test]
    fn links_bind_tighter_than_emphasis() {
        assert_eq!(
            parse_inlines("*a [b* c](#d)"),
            [t("*a "), link("#d", vec![t("b* c")])]
        );
    }

    #[test]
    fn a_link_holds_no_link() {
        // Of two links, one in the other, the inner one is the link.
        assert_eq!(
            parse_inlines("[a [b](x:1) c](x:2)"),
            [t("[a "), link("x:1", vec![t("b")]), t(" c](x:2)")]
        );
        // An image holds a link, and a link holds an image.
        assert_eq!(
            parse_inlines("[![a](asset:i)](x:1)"),
            [link(
                "x:1",
                vec![Image {
                    target: "asset:i".to_string(),
                    title: String::new(),
                    alt: "a".to_string(),
                    html: false,
                }]
            )]
        );
        // A directive holds a link, and a link after it is one too.
        assert_eq!(
            parse_inlines(":span[[a](x:1)] [b](x:2)"),
            [
                Directive {
                    name: "span".to_string(),
                    attrs: Attrs::default(),
                    content: vec![link("x:1", vec![t("a")])]
                },
                t(" "),
                link("x:2", vec![t("b")])
            ]
        );
    }

    #[test]
    fn html_is_found_before_what_is_around_it_is_read() {
        let html = |s: &str| Html(s.to_string());
        // The mark in the tag closes nothing, and neither does the one in
        // the comment.
        assert_eq!(
            parse_inlines("*a <b title=\"*\">"),
            [t("*a "), html("<b title=\"*\">")]
        );
        assert_eq!(
            parse_inlines("a <!-- ` --> [b](c:d <e f=\")\">)"),
            [
                t("a "),
                html("<!-- ` -->"),
                t(" [b](c:d "),
                html("<e f=\")\">"),
                t(")")
            ]
        );
        // A code span and an address that start first are read first.
        assert_eq!(
            parse_inlines("`<a>` <bc:d> <e>"),
            [
                Code("<a>".to_string()),
                t(" "),
                link("bc:d", vec![t("bc:d")]),
                t(" "),
                html("<e>")
            ]
        );
        // It is in emphasis and in a link as text is, and goes over a line end.
        assert_eq!(
            parse_inlines("*</a >* [<b\nc>](d:e)"),
            [
                Emph(vec![html("</a >")]),
                t(" "),
                link("d:e", vec![html("<b\nc>")])
            ]
        );
        // After a backslash it is text, and so is what is no HTML.
        for text in [
            "\\<a>", "<a", "< a>", "<a b=>", "<1>", "</a b>", "<!1>", "<a\n\nb>",
        ] {
            let read = parse_inlines(text);
            assert!(
                !read.iter().any(|i| matches!(i, Html(_))),
                "{text}: {read:?}"
            );
        }
    }

    #[test]
    fn an_address_in_angle_brackets_is_a_link() {
        assert_eq!(
            parse_inlines("<https://example.org/a?b=*c*> and <me@example.org>."),
            [
                link(
                    "https://example.org/a?b=*c*",
                    vec![t("https://example.org/a?b=*c*")]
                ),
                t(" and "),
                link("mailto:me@example.org", vec![t("me@example.org")]),
                t(".")
            ]
        );
        for text in [
            "<https://a b>",
            "<m:>x",
            "< https://a>",
            "<a@b.-c>",
            "<@b.c>",
            "a < b > c",
            "<",
        ] {
            let read = parse_inlines(text);
            assert!(matches!(&read[..], [Text(_)]), "{text}: {read:?}");
        }
        // A scheme has two characters or more, and nothing need follow its colon.
        assert_eq!(parse_inlines("<ab:>"), [link("ab:", vec![t("ab:")])]);
        // It is read before the brackets around it, and a link holds no link.
        assert_eq!(
            parse_inlines("[a <to:1](to:2)>"),
            [t("[a "), link("to:1](to:2)", vec![t("to:1](to:2)")])]
        );
        assert_eq!(
            parse_inlines("[a <to:1> b](to:2)"),
            [t("[a "), link("to:1", vec![t("to:1")]), t(" b](to:2)")]
        );
    }

    #[test]
    fn a_character_by_name_is_read_in_an_address() {
        let to = |address: &str| [link(address, vec![t(address)])];
        assert_eq!(
            parse_inlines("<https://example.org/?a=1&amp;b=&eacute;&#38;c>"),
            to("https://example.org/?a=1&b=é&c")
        );
        // What it gives is not read again, and a backslash is a character of
        // the address.
        assert_eq!(
            parse_inlines(r"<to:&amp;amp;\&amp;\*>"),
            to(r"to:&amp;\&\*")
        );
        assert_eq!(parse_inlines("<to:&b;&amp&>"), to("to:&b;&amp&"));
        // The address is found by what is written.
        assert_eq!(parse_inlines("<to:b&#32;&gt;c>"), to("to:b >c"));
        assert_eq!(
            parse_inlines("<to&colon;b> <a&amp;b@c.d>"),
            [t("<to:b> <a&b@c.d>")]
        );
    }

    #[test]
    fn brackets_without_a_target_are_text() {
        assert_eq!(
            parse_inlines("[a] and [b](has space) ![c]"),
            [t("[a] and [b](has space) ![c]")]
        );
        assert_eq!(parse_inlines("[a] (b)"), [t("[a] (b)")]);
    }

    #[test]
    fn a_target_is_written_as_it_is_or_in_angle_brackets() {
        let a = |target: &str| [link(target, vec![t("a")])];
        assert_eq!(parse_inlines("[a](<b c>)"), a("b c"));
        assert_eq!(parse_inlines("[a](<b>)"), a("b"));
        assert_eq!(parse_inlines("[a](<b)c>)"), a("b)c"));
        assert_eq!(parse_inlines("[a](<b(c>)"), a("b(c"));
        assert_eq!(parse_inlines(r"[a](<b\>c&amp;>)"), a("b>c&"));
        assert_eq!(parse_inlines(r"[a](\<b>)"), a("<b>"));
        // An empty one, and blanks around one.
        assert_eq!(parse_inlines("[a]()"), a(""));
        assert_eq!(parse_inlines("[a](<>)"), a(""));
        assert_eq!(parse_inlines("[a]( b )"), a("b"));
        assert_eq!(parse_inlines("[a](\n  b\n)"), a("b"));
        assert_eq!(parse_inlines("[a](\t<b c>  )"), a("b c"));
        // What is no target: a line end or a `<` between the angle brackets,
        // text after them, two line ends, a parenthesis left open.
        for text in [
            "[a](<b\nc>)",
            "[a](<b<c>)",
            "[a](<b>c)",
            "[a](<b)",
            "[a](b\n\n)",
            "[a](b(c)",
            "[a](b c)",
        ] {
            assert!(
                !matches!(parse_inlines(text).as_slice(), [Link { .. }]),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_link_and_an_image_may_have_a_title() {
        let titled = |title: &str| {
            [Link {
                target: "b".to_string(),
                title: title.to_string(),
                content: vec![t("a")],
            }]
        };
        assert_eq!(parse_inlines(r#"[a](b "c d")"#), titled("c d"));
        assert_eq!(parse_inlines("[a](b 'c d')"), titled("c d"));
        assert_eq!(parse_inlines("[a](b (c d))"), titled("c d"));
        assert_eq!(parse_inlines("[a](<b>\n  \"c\"  )"), titled("c"));
        assert_eq!(parse_inlines("[a](b \"c\nd\")"), titled("c\nd"));
        // The mark that closes a title is in it after a backslash, and
        // the other marks as they are.
        assert_eq!(
            parse_inlines(r#"[a](b "c \"d\" &amp; 'e'")"#),
            titled("c \"d\" & 'e'")
        );
        assert_eq!(
            parse_inlines(r#"[a](b 'c \'d\' "e"')"#),
            titled("c 'd' \"e\"")
        );
        assert_eq!(parse_inlines(r"[a](b (c \(d\)))"), titled("c (d)"));
        // An empty title is none.
        assert_eq!(parse_inlines(r#"[a](b "")"#), titled(""));
        assert_eq!(
            parse_inlines(r#"![a](asset:p "c")"#),
            [Image {
                target: "asset:p".to_string(),
                title: "c".to_string(),
                alt: "a".to_string(),
                html: false,
            }]
        );
        // Straight after a target that is written as it is, quotes are of
        // the target.
        assert_eq!(
            parse_inlines(r#"[a](b"c")"#),
            [link("b\"c\"", vec![t("a")])]
        );
        // What is no title: one with nothing between the target and it, with
        // text after it, with a parenthesis in parentheses, with a blank
        // line, or left open.
        for text in [
            r#"[a](<b>"c")"#,
            r#"[a](b "c" d)"#,
            "[a](b (c (d)))",
            "[a](b \"c\n\nd\")",
            "[a](b \"c\n  \nd\")",
            r#"[a](b "c)"#,
        ] {
            assert!(
                !matches!(parse_inlines(text).as_slice(), [Link { .. }]),
                "{text:?}"
            );
        }
    }

    #[test]
    fn breaks() {
        assert_eq!(
            parse_inlines("a \n  b\\\nc  \nd\t\ne"),
            [
                t("a"),
                SoftBreak,
                t("b"),
                HardBreak,
                t("c"),
                HardBreak,
                t("d"),
                SoftBreak,
                t("e")
            ]
        );
        // The spaces and tabs before the backslash of a hard break stay.
        assert_eq!(
            parse_inlines("a \t\\\n b*c* \\\nd"),
            [
                t("a \t"),
                HardBreak,
                t("b"),
                Emph(vec![t("c")]),
                t(" "),
                HardBreak,
                t("d")
            ]
        );
    }

    #[test]
    fn escapes() {
        assert_eq!(
            parse_inlines(r"\*not\* \%PMD: \a \[x\](y)"),
            [t(r"*not* %PMD: \a [x](y)")]
        );
    }

    #[test]
    fn what_nests_too_deep_is_the_text_it_is_written_with() {
        let within = |n: usize, text: &str| format!("{}{text}{}", ":a[".repeat(n), "]".repeat(n));
        // How many of these directives there are, and what the innermost holds.
        let innermost = |mut inlines: Vec<Inline>| {
            let mut depth = 0;
            while let [Directive { name, content, .. }] = &inlines[..]
                && name == "a"
            {
                (depth, inlines) = (depth + 1, content.clone());
            }
            (depth, inlines)
        };
        let read = |n, text| innermost(parse_inlines(&within(n, text)));
        let image = |alt: &str| Image {
            target: "c".to_string(),
            title: String::new(),
            alt: alt.to_string(),
            html: false,
        };
        // It is counted from the outside.
        assert_eq!(read(32, "b"), (32, vec![t("b")]));
        assert_eq!(read(33, "b"), (32, vec![t(":a[b]")]));
        assert_eq!(read(34, "b"), (32, vec![t(":a[:a[b]]")]));
        let mut around = parse_inlines(&format!("*{}*", within(32, "b")));
        let Some(Emph(content)) = around.pop() else {
            panic!("{around:?}");
        };
        assert_eq!(innermost(content), (31, vec![t(":a[b]")]));
        // Whatever it is, its text is as it is written.
        for text in [
            "[b](c)",
            r#"[b](<c \> d> "&lt;\"")"#,
            "[b](c`d) ` e",
            "<b:c>",
            "<b@c.d>",
            ":b[]",
            r#":b[c]{#d .e f="\""}"#,
            "*b* __c__ ~d~ ~~e~~",
            "*b [c](d) :e[f]*",
        ] {
            assert_eq!(read(32, text), (32, vec![t(text)]), "{text}");
        }
        assert_eq!(
            read(31, "***b*** [c [d](e)](f)"),
            (
                31,
                vec![
                    Emph(vec![t("**b**")]),
                    t(" [c "),
                    link("e", vec![t("d")]),
                    t("](f)")
                ]
            )
        );
        // Images do not count, and what is in them does.
        assert_eq!(read(32, "![b](c)"), (32, vec![image("b")]));
        assert_eq!(
            read(33, "![b](c)"),
            (32, vec![t(":a["), image("b"), t("]")])
        );
        assert_eq!(
            read(32, "![b ![*d* `e`](f)](c)"),
            (32, vec![image("b *d* e")])
        );
        assert_eq!(
            parse_inlines(&format!("![{}](c)", within(33, "b"))),
            [image(":a[b]")]
        );
        // Neither does a directive with no brackets.
        let leaf = directive("b", "{.c}", vec![]);
        assert_eq!(read(32, ":b{.c}"), (32, vec![leaf]));
    }

    #[test]
    fn deep_nests_that_close_are_read_in_linear_time() {
        // Past the deepest nesting that is read, what closes is text. Each
        // of these took a time that grew with the square of its length.
        for (open, close) in [
            ("[", "]"),
            ("[a", "](b:c)"),
            ("![a", "](b:c)"),
            ("[![a", "](b:c)]"),
            (":a[", "]"),
            ("*a ", " a*"),
            ("_a ", " a_"),
            ("**a ", " a**"),
            ("***a ", " a***"),
            ("*a ", " a**"),
            ("*a _b ", " b_ a*"),
            ("*a _b ", " a* b_"),
            ("[*a ", "*]"),
            ("*[a", "]*"),
            ("*a ", "]"),
            ("![*a ", "*](b:c)"),
            ("![a :b[", "]{.c}](d:e)"),
            (":a[_b ", "_]{.c}"),
        ] {
            let nest = |n| format!("{}{}", open.repeat(n), close.repeat(n));
            in_line_with_length(12_500, nest, parse_inlines);
        }
    }

    #[test]
    fn pathological_input_is_fast() {
        let n = 50_000;
        for src in [
            "*a ".repeat(n),
            "a* ".repeat(n),
            "_a ".repeat(n),
            "a_ ".repeat(n),
            "*_a ".repeat(n),
            "*a_ ".repeat(n),
            "~a ".repeat(n),
            "a~ ".repeat(n),
            "~a ~~a ".repeat(n),
            "a~ a~~ ".repeat(n),
            "~~a a~ ".repeat(n),
            "*~a ".repeat(n),
            "~".repeat(n),
            "~~".repeat(n),
            "a~".repeat(n),
            "*_".repeat(n),
            "_".repeat(n),
            "a_".repeat(n),
            "[".repeat(n),
            "[a](b".repeat(n),
            "`a ``b ".repeat(n),
            ":a[".repeat(n),
            ":a{.b ".repeat(n),
            ":a{k=\"".repeat(n),
            ":a{a=\" :a{b=\" ".repeat(n),
            ":a{k=\\\" ".repeat(n),
            format!("{}}}", ":a{x ".repeat(n)),
            format!("{}\"}}", ":a{k=\"x ".repeat(n)),
            "x]{.a ".repeat(n),
            ":".repeat(n),
            " :abcdefgh".repeat(n),
            "<".repeat(n),
            "[a](<b".repeat(n),
            "[a](<".repeat(n),
            "[a]( ".repeat(n),
            "[a](\n".repeat(n),
            "[a](b \"".repeat(n),
            "[a](b '".repeat(n),
            "[a](b (".repeat(n),
            "[a](b \"\\\" ".repeat(n),
            "[a](b \"\n \n".repeat(n),
            format!("[a](b \"{}", "c\n".repeat(n)),
            format!("{}{}", "[a]".repeat(n), "(<b".repeat(n)),
            "&".repeat(n),
            "&#".repeat(n),
            "&CounterClockwiseContourIntegra".repeat(n),
            "<ab:c".repeat(n),
            "[a <ab:c> ".repeat(n),
            "<ab:&amp;".repeat(n),
            format!("<ab:{}>", "&amp;".repeat(n)),
            "[a [b](c:d) ".repeat(n),
            // HTML that does not end, or ends far away.
            "<!--".repeat(n),
            "<!-- a ".repeat(n),
            "<!-- a -".repeat(n),
            "<?".repeat(n),
            "<? a ?".repeat(n),
            "<!a ".repeat(n),
            "<![CDATA[".repeat(n),
            "<![CDATA[ ]] ".repeat(n),
            "<a ".repeat(n),
            "</a ".repeat(n),
            "<a b=".repeat(n),
            "<a b=\"".repeat(n),
            "<a b='".repeat(n),
            "<a b=\"<a c='".repeat(n),
            "<a b=\"\n".repeat(n),
            "<a\n".repeat(n),
            "<a b c ".repeat(n),
            format!("<a{}", " b".repeat(n)),
            format!("<a{}", " b=\"c\"".repeat(n)),
            format!("<a b=\"{}", "<a c='d' ".repeat(n)),
            format!("<a b='{}", "<a c=\"d\" <!-- <? <!e ".repeat(n)),
            "<a><b c=\"d\"></a>".repeat(n),
            "*<a>*".repeat(n),
            "[<a>".repeat(n),
        ] {
            parse_inlines(&src);
        }
    }

    /// Reads a text of a body that holds these definitions.
    fn with(definitions: &str, src: &str) -> Vec<Inline> {
        let mut named = Definitions::default();
        assert_eq!(named.leading(definitions, 1), definitions.len());
        super::parse_inlines(src, &named)
    }

    #[test]
    fn a_link_that_is_text_names_no_definition() {
        let used = |src: &str| {
            let mut named = Definitions::default();
            named.leading("[a]: to:a", 1);
            super::parse_inlines(src, &named);
            named.into_list()[0].used
        };
        let within = |n: usize, text: &str| format!("{}{text}{}", ":b[".repeat(n), "]".repeat(n));
        assert!(!used("[b]"));
        for link in ["[a]", "[a][]", "[b][a]", "![[a]](to:b)"] {
            assert!(used(&within(31, link)), "{link}");
            assert!(!used(&within(32, link)), "{link}");
        }
        // An image is one at any depth.
        assert!(used(&within(40, "![a]")));
    }

    #[test]
    fn a_link_and_an_image_name_a_definition() {
        let named = "[b]: to:b\n[Two  Words]: <to:two> 'a title'\n[a*]: to:star\n";
        let b = |content: Vec<Inline>| link("to:b", content);
        // With the name after the text, with `[]` after it, and alone.
        assert_eq!(with(named, "[a][b]"), [b(vec![t("a")])]);
        assert_eq!(with(named, "[b][]"), [b(vec![t("b")])]);
        assert_eq!(with(named, "[b]"), [b(vec![t("b")])]);
        assert_eq!(
            with(named, "[*a* `c`][B]"),
            [b(vec![Emph(vec![t("a")]), t(" "), Code("c".into())])]
        );
        assert_eq!(
            with(named, "[x][two\n words]"),
            [Link {
                target: "to:two".into(),
                title: "a title".into(),
                content: vec![t("x")],
            }]
        );
        assert_eq!(
            with(named, "![a *picture*][b]!"),
            [
                Image {
                    target: "to:b".into(),
                    title: String::new(),
                    alt: "a picture".into(),
                    html: false,
                },
                t("!")
            ]
        );
        // A target in parentheses comes first, and what is none is text.
        assert_eq!(with(named, "[b](to:c)"), [link("to:c", vec![t("b")])]);
        assert_eq!(
            with(named, "[b](no target)"),
            [b(vec![t("b")]), t("(no target)")]
        );
        // The text is the name only with no name after it.
        assert_eq!(with(named, "[b][c]"), [t("[b][c]")]);
        assert_eq!(with(named, "[c][d][b]"), [t("[c]"), b(vec![t("d")])]);
        assert_eq!(
            with(named, "[b] [b]"),
            [b(vec![t("b")]), t(" "), b(vec![t("b")])]
        );
        assert_eq!(with(named, "[b][ ]"), [b(vec![t("b")]), t("[ ]")]);
        assert_eq!(
            with(named, "[b]\n[]"),
            [b(vec![t("b")]), SoftBreak, t("[]")]
        );
        // A name holds no bracket, and a link holds no link.
        assert_eq!(
            with(named, "[a [b] c]"),
            [t("[a "), b(vec![t("b")]), t(" c]")]
        );
        assert_eq!(with(named, "[a [c] d][b]"), [b(vec![t("a [c] d")])]);
        assert_eq!(
            with(named, "[a [b] c][b]"),
            [t("[a "), b(vec![t("b")]), t(" c]"), b(vec![t("b")])]
        );
        // The brackets are read before the emphasis around them.
        assert_eq!(
            with(named, "*[a*]"),
            [t("*"), link("to:star", vec![t("a*")])]
        );
        // A backslash, and a name that is written otherwise, name nothing.
        assert_eq!(with(named, r"\[b]"), [t("[b]")]);
        assert_eq!(with(named, r"[a\*]"), [t("[a*]")]);
        assert_eq!(with(named, "[twowords]"), [t("[twowords]")]);
        // The brackets of an inline directive name nothing.
        assert_eq!(
            with(named, ":b[b]"),
            [Directive {
                name: "b".into(),
                attrs: Attrs::default(),
                content: vec![t("b")],
            }]
        );
        // With no definitions, all of it is text.
        assert_eq!(parse_inlines("[a][b] [b][] [b]"), [t("[a][b] [b][] [b]")]);
    }

    #[test]
    fn many_names_are_looked_up_once() {
        let texts: [fn(usize) -> String; 20] = [
            |n| "[a]".repeat(n),
            |n| "[b]".repeat(n),
            |n| "[a][".repeat(n),
            |n| "[a][b".repeat(n),
            |n| "[b][a".repeat(n),
            |n| "[a][]".repeat(n),
            |n| "[b][a]".repeat(n),
            |n| "[b][c]".repeat(n),
            |n| "![a]".repeat(n),
            |n| "[a\n".repeat(n),
            |n| "][a".repeat(n),
            |n| format!("{}{}", "[".repeat(n), "]".repeat(n)),
            |n| format!("{}{}", "[a".repeat(n), "][a]".repeat(n)),
            |n| format!("[a][{}", "b".repeat(990)).repeat(n / 100),
            |n| format!("[{0}][{0}]", "b".repeat(990)).repeat(n / 100),
            |n| format!("[{}]", "a ".repeat(n)),
            |n| format!("[a][{}]", "a ".repeat(n)),
            |n| "[a]: b\n".repeat(n),
            |n| "*[a*]".repeat(n),
            |n| "[*a][*a]".repeat(n),
        ];
        for make in texts {
            in_line_with_length(12_500, make, |src| with("[a]: b\n", src));
        }
    }
}
