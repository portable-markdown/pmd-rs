use crate::ast::Inline;

/// Stands for an image, a form field or a page reference.
const OBJECT: char = '\u{fffc}';

/// The text of a block's inline content, as a comment's `quote` is matched
/// against it: section 2.4 of `SPEC.md`.
pub fn text_of(inlines: &[Inline]) -> String {
    let mut out = String::new();
    collect(inlines, &mut out);
    out.truncate(out.trim_end_matches(' ').len());
    out
}

/// Whether an inline directive stands for something that is not text.
pub(crate) fn is_object(name: &str) -> bool {
    matches!(name, "page" | "field" | "check" | "choice")
}

/// Adds a character. Runs of spaces are one space, and no space starts a line.
fn push(out: &mut String, ch: char) {
    if matches!(ch, ' ' | '\t' | '\n') {
        if !out.is_empty() && !out.ends_with([' ', '\n']) {
            out.push(' ');
        }
    } else {
        out.push(ch);
    }
}

fn collect(inlines: &[Inline], out: &mut String) {
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Html(text) => {
                text.chars().for_each(|ch| push(out, ch))
            }
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. } => collect(content, out),
            Inline::Image { .. } => out.push(OBJECT),
            Inline::Directive { name, content, .. } => {
                if is_object(name) {
                    out.push(OBJECT);
                } else {
                    collect(content, out);
                }
            }
            Inline::SoftBreak => push(out, ' '),
            Inline::HardBreak => {
                if out.ends_with(' ') {
                    out.pop();
                }
                out.push('\n');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definitions::Definitions;
    use crate::inline::parse_inlines;

    fn text(src: &str) -> String {
        text_of(&parse_inlines(src, &Definitions::default()))
    }

    #[test]
    fn markup_goes_and_spaces_collapse() {
        assert_eq!(text("a *b* **c** `d  e` [f](#g)"), "a b c d e f");
        assert_eq!(text("  a   b\n  c  "), "a b c");
        assert_eq!(text("a :span[b c]{.x} d"), "a b c d");
        assert_eq!(text("a \\\n  b"), "a\nb");
    }

    #[test]
    fn what_is_not_text_is_an_object() {
        assert_eq!(
            text("a ![alt](asset:p) :page{of=x} :field{name=n} b"),
            "a \u{fffc} \u{fffc} \u{fffc} b"
        );
        assert_eq!(text(":check{name=n}"), "\u{fffc}");
        assert_eq!(text(":span{#here}"), "");
    }
}
