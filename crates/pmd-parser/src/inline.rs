use crate::ast::{Attrs, Inline};
use crate::attrs::parse_attrs_at;
use crate::definitions::{Definitions, label_at};
use crate::entities::reference;
use crate::html;
use crate::unicode::{is_punctuation, is_whitespace};

/// Emphasis and links nested deeper than this stay literal text.
const MAX_DEPTH: u8 = 32;
/// Targets with parentheses nested deeper than this are not links. The bound
/// keeps the cost of failed target scans linear in the input.
const MAX_PARENS: usize = 8;

/// A parsed inline with its nesting depth, or a marker that may still pair up.
enum Node<'a> {
    Inline(Inline, u8),
    Delim {
        /// The mark: an asterisk, an underscore or a tilde.
        ch: u8,
        count: usize,
        orig: usize,
        can_open: bool,
        can_close: bool,
    },
    Open(Opener<'a>),
}

/// What an open bracket would start if it is closed.
#[derive(Clone, Copy)]
enum Opener<'a> {
    Link,
    Image,
    /// An inline directive, with its name.
    Directive(&'a str),
}

impl Opener<'_> {
    /// The opener as the text it is when nothing closes it.
    fn literal(self) -> String {
        match self {
            Opener::Link => "[".to_string(),
            Opener::Image => "![".to_string(),
            Opener::Directive(name) => format!(":{name}["),
        }
    }
}

/// A bracket that is still open.
struct Bracket {
    /// Its index among the nodes.
    node: usize,
    /// Where the text after it starts.
    from: usize,
    /// Whether a bracket was opened after it.
    holds: bool,
    /// How deep the nesting of what has come after it is. It is kept here,
    /// and not counted when the bracket closes, so that many brackets that
    /// close one after another are read in linear time.
    deepest: u8,
}

/// What a closing bracket completed, apart from its content. A link and an
/// image have a target and a title.
enum Closed {
    Link(String, String),
    Image(String, String),
    Directive(String, Attrs),
}

/// Reads the content of a paragraph, a heading or a cell. `named` is the
/// definitions of the body, which a link or an image by reference names.
pub(crate) fn parse_inlines(src: &str, named: &Definitions) -> Vec<Inline> {
    let b = src.as_bytes();
    let mut nodes: Vec<Node<'_>> = Vec::new();
    // The brackets that are still open.
    let mut brackets: Vec<Bracket> = Vec::new();
    let opens = |brackets: &mut Vec<Bracket>, node: usize, from: usize| {
        if let Some(last) = brackets.last_mut() {
            last.holds = true;
        }
        brackets.push(Bracket {
            node,
            from,
            holds: false,
            deepest: 0,
        });
    };
    // Something nested `level` deep has come, in the innermost open bracket.
    let deepen = |brackets: &mut Vec<Bracket>, level: u8| {
        if let Some(last) = brackets.last_mut() {
            last.deepest = last.deepest.max(level);
        }
    };
    // A link holds no link: once a link has come, the brackets of links that
    // were open around it close nothing. They are the lowest of `brackets`,
    // this many.
    let mut around = 0;
    let mut text = String::new();
    // no_closer[n]: no run of exactly n backticks remains ahead.
    let mut no_closer: Vec<bool> = Vec::new();
    // The ends of HTML that are not ahead, looked for once.
    let mut missing = html::Missing::default();
    let mut pos = 0;

    while pos < b.len() {
        match b[pos] {
            b'\\' => match b.get(pos + 1) {
                Some(b'\n') => {
                    push_break(&mut nodes, &mut text, Inline::HardBreak);
                    pos = skip_spaces(b, pos + 2);
                }
                Some(c) if c.is_ascii_punctuation() => {
                    text.push(*c as char);
                    pos += 2;
                }
                _ => {
                    text.push('\\');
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
                push_break(&mut nodes, &mut text, br);
                pos = skip_spaces(b, pos + 1);
            }
            b'$' => {
                if let Some((tex, display, end)) = math_span(src, pos) {
                    flush(&mut nodes, &mut text);
                    nodes.push(Node::Inline(Inline::Math { tex, display }, 0));
                    pos = end;
                } else {
                    text.push('$');
                    pos += 1;
                }
            }
            b'`' => {
                let n = run(b, pos, b'`');
                let start = pos + n;
                match find_code_close(b, start, n, &mut no_closer) {
                    Some(close) => {
                        flush(&mut nodes, &mut text);
                        nodes.push(Node::Inline(Inline::Code(code_text(&src[start..close])), 0));
                        pos = close + n;
                    }
                    None => {
                        text.push_str(&src[pos..start]);
                        pos = start;
                    }
                }
            }
            ch @ (b'*' | b'_' | b'~') => {
                let n = run(b, pos, ch);
                let before = src[..pos].chars().next_back();
                let after = src[pos + n..].chars().next();
                let (can_open, can_close) = flanking(char::from(ch), before, after);
                // One tilde or two strike text, and a longer run is text.
                let marks = ch != b'~' || n <= 2;
                if marks && (can_open || can_close) {
                    flush(&mut nodes, &mut text);
                    nodes.push(Node::Delim {
                        ch,
                        count: n,
                        orig: n,
                        can_open,
                        can_close,
                    });
                } else {
                    text.push_str(&src[pos..pos + n]);
                }
                pos += n;
            }
            b'!' if b.get(pos + 1) == Some(&b'[') => {
                flush(&mut nodes, &mut text);
                opens(&mut brackets, nodes.len(), pos + 2);
                nodes.push(Node::Open(Opener::Image));
                pos += 2;
            }
            b'[' => {
                flush(&mut nodes, &mut text);
                opens(&mut brackets, nodes.len(), pos + 1);
                nodes.push(Node::Open(Opener::Link));
                pos += 1;
            }
            b':' => {
                // A colon inside a word or after another colon starts nothing.
                let joined = src[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == ':');
                let after = pos + 1 + if joined { 0 } else { name_len(&b[pos + 1..]) };
                let name = &src[pos + 1..after];
                let leaf = match b.get(after) {
                    Some(b'{') if !name.is_empty() => parse_attrs_at(&src[after..]),
                    _ => None,
                };
                if let Some((attrs, len)) = leaf {
                    flush(&mut nodes, &mut text);
                    let directive = Inline::Directive {
                        name: name.to_string(),
                        attrs,
                        content: Vec::new(),
                    };
                    nodes.push(Node::Inline(directive, 0));
                    pos = after + len;
                } else if !name.is_empty() && b.get(after) == Some(&b'[') {
                    flush(&mut nodes, &mut text);
                    opens(&mut brackets, nodes.len(), after + 1);
                    nodes.push(Node::Open(Opener::Directive(name)));
                    pos = after + 1;
                } else {
                    text.push(':');
                    pos += 1;
                }
            }
            b']' => {
                let Some(Bracket {
                    node: open,
                    from,
                    holds,
                    deepest,
                }) = brackets.pop()
                else {
                    text.push(']');
                    pos += 1;
                    continue;
                };
                let active =
                    brackets.len() >= around || !matches!(nodes[open], Node::Open(Opener::Link));
                around = around.min(brackets.len());
                let opener = match nodes[open] {
                    Node::Open(opener) => opener,
                    _ => Opener::Link,
                };
                let closed = if !active || deepest >= MAX_DEPTH {
                    None
                } else {
                    match opener {
                        // With no target after it, it can name a definition.
                        Opener::Link => {
                            let found = destination(src, pos + 1)
                                .or_else(|| reference_at(src, (from, pos), holds, named));
                            found.map(|(to, title, end)| (Closed::Link(to, title), end))
                        }
                        Opener::Image => {
                            let found = destination(src, pos + 1)
                                .or_else(|| reference_at(src, (from, pos), holds, named));
                            found.map(|(to, title, end)| (Closed::Image(to, title), end))
                        }
                        // Its attribute block is optional.
                        Opener::Directive(name) => {
                            let (attrs, len) = parse_attrs_at(&src[pos + 1..]).unwrap_or_default();
                            Some((Closed::Directive(name.to_string(), attrs), pos + 1 + len))
                        }
                    }
                };
                match closed {
                    Some((closed, end)) => {
                        flush(&mut nodes, &mut text);
                        let inner: Vec<Node<'_>> = nodes.drain(open + 1..).collect();
                        let level = deepest + 1;
                        nodes.pop();
                        let content = resolve_emphasis(inner);
                        let inline = match closed {
                            Closed::Link(target, title) => {
                                around = brackets.len();
                                Inline::Link {
                                    target,
                                    title,
                                    content,
                                }
                            }
                            Closed::Image(target, title) => Inline::Image {
                                target,
                                title,
                                alt: plain_text(&content),
                            },
                            Closed::Directive(name, attrs) => Inline::Directive {
                                name,
                                attrs,
                                content,
                            },
                        };
                        nodes.push(Node::Inline(inline, level));
                        deepen(&mut brackets, level);
                        pos = end;
                    }
                    None => {
                        // What it held is now in the bracket around it.
                        nodes[open] = Node::Inline(Inline::Text(opener.literal()), 0);
                        deepen(&mut brackets, deepest);
                        text.push(']');
                        pos += 1;
                    }
                }
            }
            b'&' => match reference(&src[pos..]) {
                // A space that is written so is not one that the end of a
                // line drops: it is kept apart from the text before it.
                Some((chars, len)) if chars.ends_with([' ', '\t']) => {
                    flush(&mut nodes, &mut text);
                    nodes.push(Node::Inline(Inline::Text(chars), 0));
                    pos += len;
                }
                Some((chars, len)) => {
                    text.push_str(&chars);
                    pos += len;
                }
                None => {
                    text.push('&');
                    pos += 1;
                }
            },
            b'<' => match address(&src[pos..]) {
                Some((target, len)) => {
                    flush(&mut nodes, &mut text);
                    around = brackets.len();
                    let content = vec![Inline::Text(src[pos + 1..pos + len - 1].to_string())];
                    let title = String::new();
                    let link = Inline::Link {
                        target,
                        title,
                        content,
                    };
                    nodes.push(Node::Inline(link, 1));
                    deepen(&mut brackets, 1);
                    pos += len;
                }
                None => match html::inline(src, pos, &mut missing) {
                    Some(len) => {
                        flush(&mut nodes, &mut text);
                        let html = Inline::Html(src[pos..pos + len].to_string());
                        nodes.push(Node::Inline(html, 0));
                        pos += len;
                    }
                    None => {
                        text.push('<');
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
                            | b'$'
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
                text.push_str(&src[pos..end]);
                pos = end;
            }
        }
    }
    flush(&mut nodes, &mut text);
    resolve_emphasis(nodes)
}

/// The TeX span that starts at `start`, and the byte after its closing mark.
/// A dollar that is escaped, or inside balanced braces, does not close it.
/// Like pulldown-cmark, an inline span is not empty and its marks do not touch
/// ASCII white space. An unmatched closing brace makes the opening mark text.
fn math_span(src: &str, start: usize) -> Option<(String, bool, usize)> {
    let b = src.as_bytes();
    let display = b.get(start + 1) == Some(&b'$');
    let mark = if display { 2 } else { 1 };
    let from = start + mark;
    if from >= b.len() || !display && b[from].is_ascii_whitespace() {
        return None;
    }
    let mut braces = 0usize;
    let mut at = from;
    while at < b.len() {
        match b[at] {
            b'\\' if b.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 2,
            b'{' => {
                braces += 1;
                at += 1;
            }
            b'}' if braces == 0 => return None,
            b'}' => {
                braces -= 1;
                at += 1;
            }
            b'$' if braces == 0 => {
                let count = run(b, at, b'$');
                if display {
                    if count < 2 {
                        return None;
                    }
                    return Some((src[from..at].to_string(), true, at + 2));
                }
                if at == from || b[at - 1].is_ascii_whitespace() {
                    return None;
                }
                return Some((src[from..at].to_string(), false, at + 1));
            }
            b'$' => at += run(b, at, b'$'),
            _ => at += 1,
        }
    }
    None
}

/// An address between `<` and `>` at the start of `s`, as CommonMark's
/// autolinks are: its target, and the length of it all. The address is a
/// scheme, a colon and what follows, or an e-mail address, whose target
/// begins with `mailto:`.
fn address(s: &str) -> Option<(String, usize)> {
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
        return Some((inner.to_string(), end + 1));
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
    email.then(|| (format!("mailto:{inner}"), end + 1))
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

fn flush(nodes: &mut Vec<Node<'_>>, text: &mut String) {
    if !text.is_empty() {
        nodes.push(Node::Inline(Inline::Text(std::mem::take(text)), 0));
    }
}

fn push_break(nodes: &mut Vec<Node<'_>>, text: &mut String, br: Inline) {
    text.truncate(text.trim_end_matches([' ', '\t']).len());
    flush(nodes, text);
    nodes.push(Node::Inline(br, 0));
}

fn depth(nodes: &[Node<'_>]) -> u8 {
    nodes
        .iter()
        .map(|n| if let Node::Inline(_, d) = n { *d } else { 0 })
        .max()
        .unwrap_or(0)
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
/// that start at `at`: the target, the title, which is empty if there is
/// none, and where the text goes on after the parentheses. The target is
/// written as it is or between `<` and `>`, and spaces, tabs and one line
/// end may stand before it and after it. The title comes after them, between
/// double quotes, single quotes or parentheses.
fn destination(src: &str, at: usize) -> Option<(String, String, usize)> {
    let b = src.as_bytes();
    if b.get(at) != Some(&b'(') {
        return None;
    }
    let (target, i) = target_at(src, skip_blank(b, at + 1))?;
    let after = skip_blank(b, i);
    if b.get(after) == Some(&b')') {
        return Some((target, String::new(), after + 1));
    }
    // Something stands between the target and the title.
    if after == i {
        return None;
    }
    let (title, i) = title_at(src, after)?;
    let i = skip_blank(b, i);
    (b.get(i) == Some(&b')')).then_some((target, title, i + 1))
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
) -> Option<(String, String, usize)> {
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
    let (target, title) = named.get(label)?;
    Some((target.to_string(), title.to_string(), end))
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

/// Pairs up runs of `*` and of `_` into emphasis and strong emphasis,
/// following CommonMark's delimiter algorithm, and turns whatever stays
/// unpaired into text. Runs of `~` pair up into struck text the same way,
/// a run with the nearest run before it that has as many tildes.
fn resolve_emphasis(nodes: Vec<Node<'_>>) -> Vec<Inline> {
    let mut out: Vec<Node<'_>> = Vec::with_capacity(nodes.len());
    // For each kind of closer, the height of `out` below which no opener matches it.
    let mut floor = [[[0usize; 3]; 2]; 3];
    let mark_of = |ch: u8| match ch {
        b'*' => 0,
        b'_' => 1,
        _ => 2,
    };
    for node in nodes {
        let Node::Delim {
            ch,
            mut count,
            orig,
            can_open,
            can_close,
        } = node
        else {
            out.push(node);
            continue;
        };
        while can_close && count > 0 {
            let kind = &mut floor[mark_of(ch)][usize::from(can_open)][orig % 3];
            let opener = (*kind..out.len()).rev().find_map(|k| match out[k] {
                Node::Delim {
                    ch: mark,
                    count: have,
                    orig: o,
                    can_open: true,
                    can_close: both,
                } if mark == ch => {
                    // CommonMark's "rule of three" for runs that can both open and close.
                    let three =
                        (both || can_open) && (o + orig) % 3 == 0 && (o % 3 != 0 || orig % 3 != 0);
                    // Tildes pair with as many tildes.
                    let skip = if ch == b'~' { have != count } else { three };
                    (!skip).then_some((k, have))
                }
                _ => None,
            });
            let Some((k, have)) = opener else {
                *kind = out.len();
                break;
            };
            let level = depth(&out[k + 1..]) + 1;
            if level > MAX_DEPTH {
                // Nothing pairs around what is nested as deep as can be: a
                // run before it opens nothing any more. So no later run looks
                // for one there, and many runs that close one after another
                // are read in linear time.
                let deep =
                    |node: &Node<'_>| matches!(node, Node::Inline(_, level) if *level >= MAX_DEPTH);
                let wall = out.iter().rposition(deep).map_or(0, |at| at + 1);
                for f in floor.iter_mut().flatten().flatten() {
                    *f = (*f).max(wall);
                }
                break;
            }
            let used = match ch {
                b'~' => count,
                _ if count >= 2 && have >= 2 => 2,
                _ => 1,
            };
            let inner = finish(out.drain(k + 1..).collect());
            if have == used {
                out.pop();
            } else if let Node::Delim { count: left, .. } = &mut out[k] {
                *left -= used;
            }
            let wrapped = match (ch, used) {
                (b'~', _) => Inline::Strike(inner),
                (_, 2) => Inline::Strong(inner),
                _ => Inline::Emph(inner),
            };
            out.push(Node::Inline(wrapped, level));
            count -= used;
            for f in floor.iter_mut().flatten().flatten() {
                *f = (*f).min(out.len());
            }
        }
        if count > 0 {
            if can_open {
                out.push(Node::Delim {
                    ch,
                    count,
                    orig,
                    can_open,
                    can_close,
                });
            } else {
                out.push(Node::Inline(Inline::Text(marks(ch, count)), 0));
            }
        }
    }
    finish(out)
}

/// A run of `count` marks, as the text it is.
fn marks(ch: u8, count: usize) -> String {
    char::from(ch).to_string().repeat(count)
}

/// Turns unpaired markers into text and merges neighbouring text.
fn finish(nodes: Vec<Node<'_>>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let inline = match node {
            Node::Inline(inline, _) => inline,
            Node::Delim { ch, count, .. } => Inline::Text(marks(ch, count)),
            Node::Open(opener) => Inline::Text(opener.literal()),
        };
        match (out.last_mut(), inline) {
            (Some(Inline::Text(prev)), Inline::Text(more)) => prev.push_str(&more),
            (_, inline) => out.push(inline),
        }
    }
    out
}

fn plain_text(inlines: &[Inline]) -> String {
    fn collect(inlines: &[Inline], out: &mut String) {
        for inline in inlines {
            match inline {
                Inline::Text(t) | Inline::Code(t) | Inline::Html(t) => out.push_str(t),
                Inline::Emph(c)
                | Inline::Strong(c)
                | Inline::Strike(c)
                | Inline::Link { content: c, .. }
                | Inline::Directive { content: c, .. } => collect(c, out),
                Inline::Image { alt, .. } => out.push_str(alt),
                Inline::Math { tex, .. } => out.push_str(tex),
                Inline::SoftBreak | Inline::HardBreak => out.push(' '),
            }
        }
    }
    let mut out = String::new();
    collect(inlines, &mut out);
    out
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

    fn math(tex: &str, display: bool) -> Inline {
        Math {
            tex: tex.to_string(),
            display,
        }
    }

    #[test]
    fn tex_spans_keep_their_source_and_dollars_that_do_not_pair_stay_text() {
        assert_eq!(
            parse_inlines("a $x^2$ b"),
            vec![t("a "), math("x^2", false), t(" b")]
        );
        assert_eq!(parse_inlines("$$x^2$$"), vec![math("x^2", true)]);
        assert_eq!(parse_inlines("$$$$"), vec![math("", true)]);
        assert_eq!(parse_inlines(r"\$x$"), vec![t("$x$")]);
        for literal in ["$ x$", "$x $"] {
            assert_eq!(parse_inlines(literal), vec![t(literal)], "{literal}");
        }
        assert_eq!(parse_inlines("$$x$"), vec![t("$"), math("x", false)]);
        assert_eq!(parse_inlines("$}$2+2$"), vec![t("$}"), math("2+2", false)]);
    }

    #[test]
    fn tex_inline_spans_close_on_the_first_dollar_of_a_run() {
        assert_eq!(parse_inlines("$+ ::$$"), vec![math("+ ::", false), t("$")]);
        assert_eq!(
            parse_inlines("$a$$b$"),
            vec![math("a", false), math("b", false)]
        );
        assert_eq!(
            parse_inlines("alpha$$beta$gamma$$delta"),
            vec![t("alpha$"), math("beta", false), t("gamma$$delta")]
        );
    }

    #[test]
    fn tex_spans_keep_escapes_braces_and_code() {
        assert_eq!(parse_inlines(r"$x\$y$"), vec![math(r"x\$y", false)]);
        assert_eq!(parse_inlines(r"$x\{y$"), vec![math(r"x\{y", false)]);
        assert_eq!(parse_inlines("$x{y$}z$"), vec![math("x{y$}z", false)]);
        assert_eq!(parse_inlines("`$x$`"), vec![Code("$x$".to_string())]);
        assert_eq!(parse_inlines("$x`y`z$"), vec![math("x`y`z", false)]);
        assert_eq!(parse_inlines("$$ x $$"), vec![math(" x ", true)]);
        assert_eq!(parse_inlines("*$x$*"), vec![Emph(vec![math("x", false)])]);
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
                alt: "alt text".to_string()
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
                alt: "a b c".to_string()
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
                    alt: "a".to_string()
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
                alt: "a".to_string()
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
    }

    #[test]
    fn escapes() {
        assert_eq!(
            parse_inlines(r"\*not\* \%PMD: \a \[x\](y)"),
            [t(r"*not* %PMD: \a [x](y)")]
        );
    }

    #[test]
    fn deep_nesting_stays_flat() {
        // A link holds no link, so the links are each in a directive.
        let deep = format!("{}x{}", ":a[[".repeat(100), "](#a)]".repeat(100));
        fn height(inlines: &[Inline]) -> usize {
            inlines
                .iter()
                .map(|i| match i {
                    Link { content, .. }
                    | Directive { content, .. }
                    | Emph(content)
                    | Strong(content) => 1 + height(content),
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        assert_eq!(height(&parse_inlines(&deep)), usize::from(MAX_DEPTH));
        let deep = format!("{}x{}", ":a[".repeat(100), "]".repeat(100));
        assert_eq!(height(&parse_inlines(&deep)), usize::from(MAX_DEPTH));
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
