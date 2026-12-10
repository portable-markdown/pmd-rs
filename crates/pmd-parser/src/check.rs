use std::collections::HashSet;

use crate::ast::{Block, BlockKind, Document, Inline};
use crate::error::Error;

/// Checks the rules that need the whole document: ids are unique, links and
/// images point at something inside the file, and assets decode.
pub fn check(doc: &Document<'_>) -> Vec<Error> {
    let mut errors = Vec::new();
    let mut ids = HashSet::new();
    collect_ids(&doc.body, &mut ids, &mut errors);
    let mut checker = Checker { doc, ids, errors };
    checker.blocks(&doc.body);
    for asset in &doc.assets {
        if let Err(e) = asset.bytes() {
            checker.errors.push(e);
        }
    }
    checker.errors.sort_by_key(|e| e.line);
    checker.errors
}

fn collect_ids<'d>(blocks: &'d [Block], ids: &mut HashSet<&'d str>, errors: &mut Vec<Error>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { attrs, .. } | BlockKind::Directive { attrs, .. } => {
                if let Some(id) = &attrs.id
                    && !ids.insert(id)
                {
                    errors.push(Error::new(
                        block.line,
                        "duplicate-id",
                        format!("id `{id}` is used more than once"),
                    ));
                }
            }
            _ => {}
        }
        match &block.kind {
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                collect_ids(children, ids, errors)
            }
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| collect_ids(item, ids, errors))
            }
            _ => {}
        }
    }
}

struct Checker<'d, 'a> {
    doc: &'d Document<'a>,
    ids: HashSet<&'d str>,
    errors: Vec<Error>,
}

impl<'d> Checker<'d, '_> {
    fn blocks(&mut self, blocks: &'d [Block]) {
        for block in blocks {
            match &block.kind {
                BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                    self.inlines(content, block.line)
                }
                BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                    self.blocks(children)
                }
                BlockKind::List { items, .. } => items.iter().for_each(|item| self.blocks(item)),
                BlockKind::Table { head, rows, .. } => {
                    for cell in head.iter().chain(rows.iter().flatten()) {
                        self.inlines(cell, block.line);
                    }
                }
                BlockKind::Code { .. } | BlockKind::Rule => {}
            }
        }
    }

    fn inlines(&mut self, inlines: &[Inline], line: usize) {
        for inline in inlines {
            match inline {
                Inline::Emph(content) | Inline::Strong(content) => self.inlines(content, line),
                Inline::Link { target, content } => {
                    self.target(target, false, line);
                    self.inlines(content, line);
                }
                Inline::Image { target, .. } => self.target(target, true, line),
                Inline::Text(_) | Inline::Code(_) | Inline::SoftBreak | Inline::HardBreak => {}
            }
        }
    }

    fn target(&mut self, target: &str, image: bool, line: usize) {
        let problem = if let Some(id) = target.strip_prefix("asset:") {
            self.doc
                .asset(id)
                .is_none()
                .then(|| ("unknown-asset", format!("no asset has the id `{id}`")))
        } else if image {
            Some((
                "external-image",
                format!("images must be embedded: `{target}` is not an `asset:<id>` target"),
            ))
        } else if let Some(id) = target.strip_prefix('#') {
            (!self.ids.contains(id)).then(|| {
                (
                    "unknown-id",
                    format!("nothing in the document has the id `{id}`"),
                )
            })
        } else {
            (!has_scheme(target))
                .then(|| ("relative-link", format!("`{target}` is a relative link; a PMD file has nothing to resolve it against")))
        };
        if let Some((code, message)) = problem {
            self.errors.push(Error::new(line, code, message));
        }
    }
}

fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
    })
}

#[cfg(test)]
mod tests {
    use crate::{check, parse};

    fn codes(body: &str, tail: &str) -> Vec<(&'static str, usize)> {
        let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n{tail}%PMD:end\n");
        check(&parse(&src).unwrap())
            .into_iter()
            .map(|e| (e.code, e.line))
            .collect()
    }

    #[test]
    fn valid_references_pass() {
        let body = "# A {#a}\n\n[up](#a) [out](https://example.com) [mail](mailto:a@example.com) ![pic](asset:p) [file](asset:p)";
        assert_eq!(codes(body, "%PMD:asset p image/png base64\naGk=\n"), []);
    }

    #[test]
    fn broken_references_are_reported_in_line_order() {
        let body = "# A {#a}\n\n::: note {#a}\n[x](#b) ![y](asset:z)\n\n- ![w](https://example.com/w.png)\n- [v](other.pmd)\n:::";
        assert_eq!(
            codes(body, "%PMD:asset p image/png base64\n!!!\n"),
            [
                ("duplicate-id", 6),
                ("unknown-id", 7),
                ("unknown-asset", 7),
                ("external-image", 9),
                ("relative-link", 10),
                ("bad-base64", 13)
            ]
        );
    }
}
