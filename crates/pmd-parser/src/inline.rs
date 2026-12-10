use crate::ast::Inline;

/// Emphasis and links nested deeper than this stay literal text.
const MAX_DEPTH: u8 = 32;
/// Targets with parentheses nested deeper than this are not links. The bound
/// keeps the cost of failed target scans linear in the input.
const MAX_PARENS: usize = 8;

/// A parsed inline with its nesting depth, or a marker that may still pair up.
enum Node {
    Inline(Inline, u8),
    Delim {
        count: usize,
        orig: usize,
        can_open: bool,
        can_close: bool,
    },
    Open {
        image: bool,
    },
}

pub(crate) fn parse_inlines(src: &str) -> Vec<Inline> {
    let b = src.as_bytes();
    let mut nodes: Vec<Node> = Vec::new();
    // Indices in `nodes` of brackets that are still open.
    let mut brackets: Vec<usize> = Vec::new();
    let mut text = String::new();
    // no_closer[n]: no run of exactly n backticks remains ahead.
    let mut no_closer: Vec<bool> = Vec::new();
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
                push_break(&mut nodes, &mut text, Inline::SoftBreak);
                pos = skip_spaces(b, pos + 1);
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
            b'*' => {
                let n = run(b, pos, b'*');
                let can_close = src[..pos]
                    .chars()
                    .next_back()
                    .is_some_and(|c| !c.is_whitespace());
                let can_open = src[pos + n..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_whitespace());
                if can_open || can_close {
                    flush(&mut nodes, &mut text);
                    nodes.push(Node::Delim {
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
                brackets.push(nodes.len());
                nodes.push(Node::Open { image: true });
                pos += 2;
            }
            b'[' => {
                flush(&mut nodes, &mut text);
                brackets.push(nodes.len());
                nodes.push(Node::Open { image: false });
                pos += 1;
            }
            b']' => {
                let link = brackets.pop().map(|open| (open, destination(src, pos + 1)));
                match link {
                    Some((open, Some((target, end)))) if depth(&nodes[open + 1..]) < MAX_DEPTH => {
                        flush(&mut nodes, &mut text);
                        let inner: Vec<Node> = nodes.drain(open + 1..).collect();
                        let level = depth(&inner) + 1;
                        let image = matches!(nodes.pop(), Some(Node::Open { image: true }));
                        let content = resolve_emphasis(inner);
                        let inline = if image {
                            Inline::Image {
                                target,
                                alt: plain_text(&content),
                            }
                        } else {
                            Inline::Link { target, content }
                        };
                        nodes.push(Node::Inline(inline, level));
                        pos = end;
                    }
                    Some((open, _)) => {
                        let literal = if matches!(nodes[open], Node::Open { image: true }) {
                            "!["
                        } else {
                            "["
                        };
                        nodes[open] = Node::Inline(Inline::Text(literal.to_string()), 0);
                        text.push(']');
                        pos += 1;
                    }
                    None => {
                        text.push(']');
                        pos += 1;
                    }
                }
            }
            _ => {
                let special =
                    |c: &u8| matches!(c, b'\\' | b'\n' | b'`' | b'*' | b'[' | b']' | b'!');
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

fn run(b: &[u8], at: usize, ch: u8) -> usize {
    b[at..].iter().take_while(|&&c| c == ch).count()
}

fn skip_spaces(b: &[u8], at: usize) -> usize {
    at + b
        .get(at..)
        .map_or(0, |rest| rest.iter().take_while(|&&c| c == b' ').count())
}

fn flush(nodes: &mut Vec<Node>, text: &mut String) {
    if !text.is_empty() {
        nodes.push(Node::Inline(Inline::Text(std::mem::take(text)), 0));
    }
}

fn push_break(nodes: &mut Vec<Node>, text: &mut String, br: Inline) {
    text.truncate(text.trim_end_matches(' ').len());
    flush(nodes, text);
    nodes.push(Node::Inline(br, 0));
}

fn depth(nodes: &[Node]) -> u8 {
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

/// Parses `(target)` at `at`, returning the target and the offset after `)`.
fn destination(src: &str, at: usize) -> Option<(String, usize)> {
    let b = src.as_bytes();
    if b.get(at) != Some(&b'(') {
        return None;
    }
    let mut out = String::new();
    let mut parens = 0usize;
    let mut i = at + 1;
    while i < b.len() && parens <= MAX_PARENS {
        match b[i] {
            b')' if parens == 0 => return (!out.is_empty()).then_some((out, i + 1)),
            b')' => {
                parens -= 1;
                out.push(')');
                i += 1;
            }
            b'(' => {
                parens += 1;
                out.push('(');
                i += 1;
            }
            b' ' | b'\t' | b'\n' => return None,
            b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
                out.push(b[i + 1] as char);
                i += 2;
            }
            _ => {
                let c = src[i..].chars().next()?;
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    None
}

/// Pairs up `*` runs into emphasis and strong emphasis, following CommonMark's
/// delimiter algorithm, and turns whatever stays unpaired into text.
fn resolve_emphasis(nodes: Vec<Node>) -> Vec<Inline> {
    let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
    // For each kind of closer, the height of `out` below which no opener matches it.
    let mut floor = [[0usize; 3]; 2];
    for node in nodes {
        let Node::Delim {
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
            let bottom = floor[usize::from(can_open)][orig % 3];
            let opener = (bottom..out.len()).rev().find_map(|k| match out[k] {
                Node::Delim {
                    count: have,
                    orig: o,
                    can_open: true,
                    can_close: both,
                } => {
                    // CommonMark's "rule of three" for runs that can both open and close.
                    let skip =
                        (both || can_open) && (o + orig) % 3 == 0 && (o % 3 != 0 || orig % 3 != 0);
                    (!skip).then_some((k, have))
                }
                _ => None,
            });
            let Some((k, have)) = opener else {
                floor[usize::from(can_open)][orig % 3] = out.len();
                break;
            };
            let level = depth(&out[k + 1..]) + 1;
            if level > MAX_DEPTH {
                break;
            }
            let used = if count >= 2 && have >= 2 { 2 } else { 1 };
            let inner = finish(out.drain(k + 1..).collect());
            if have == used {
                out.pop();
            } else if let Node::Delim { count: left, .. } = &mut out[k] {
                *left -= used;
            }
            let wrapped = if used == 2 {
                Inline::Strong(inner)
            } else {
                Inline::Emph(inner)
            };
            out.push(Node::Inline(wrapped, level));
            count -= used;
            for f in floor.iter_mut().flatten() {
                *f = (*f).min(out.len());
            }
        }
        if count > 0 {
            if can_open {
                out.push(Node::Delim {
                    count,
                    orig,
                    can_open,
                    can_close,
                });
            } else {
                out.push(Node::Inline(Inline::Text("*".repeat(count)), 0));
            }
        }
    }
    finish(out)
}

/// Turns unpaired markers into text and merges neighbouring text.
fn finish(nodes: Vec<Node>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let inline = match node {
            Node::Inline(inline, _) => inline,
            Node::Delim { count, .. } => Inline::Text("*".repeat(count)),
            Node::Open { image } => Inline::Text(if image { "![" } else { "[" }.to_string()),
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
                Inline::Text(t) | Inline::Code(t) => out.push_str(t),
                Inline::Emph(c) | Inline::Strong(c) | Inline::Link { content: c, .. } => {
                    collect(c, out)
                }
                Inline::Image { alt, .. } => out.push_str(alt),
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
    use Inline::*;

    fn t(s: &str) -> Inline {
        Text(s.to_string())
    }

    fn link(target: &str, content: Vec<Inline>) -> Inline {
        Link {
            target: target.to_string(),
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
    fn rule_of_three() {
        assert_eq!(
            parse_inlines("*foo**bar**baz*"),
            [Emph(vec![t("foo"), Strong(vec![t("bar")]), t("baz")])]
        );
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
                alt: "alt text".to_string()
            }]
        );
        assert_eq!(
            parse_inlines("[a [b](#b) c](#a)"),
            [link("#a", vec![t("a "), link("#b", vec![t("b")]), t(" c")])]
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
    fn brackets_without_a_target_are_text() {
        assert_eq!(
            parse_inlines("[a] and [b](has space) ![c]"),
            [t("[a] and [b](has space) ![c]")]
        );
        assert_eq!(parse_inlines("[a]()"), [t("[a]()")]);
    }

    #[test]
    fn breaks() {
        assert_eq!(
            parse_inlines("a  \n  b\\\nc"),
            [t("a"), SoftBreak, t("b"), HardBreak, t("c")]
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
        let deep = format!("{}x{}", "[".repeat(100), "](#a)".repeat(100));
        fn height(inlines: &[Inline]) -> usize {
            inlines
                .iter()
                .map(|i| match i {
                    Link { content, .. } | Emph(content) | Strong(content) => 1 + height(content),
                    _ => 0,
                })
                .max()
                .unwrap_or(0)
        }
        assert_eq!(height(&parse_inlines(&deep)), usize::from(MAX_DEPTH));
    }

    #[test]
    fn pathological_input_is_fast() {
        let n = 50_000;
        for src in [
            "*a ".repeat(n),
            "a* ".repeat(n),
            "[".repeat(n),
            "[a](b".repeat(n),
            "`a ``b ".repeat(n),
        ] {
            parse_inlines(&src);
        }
    }
}
