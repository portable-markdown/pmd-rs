//! What keeps a PDF from saying that it is PDF/UA (ISO 14289-1), the
//! standard for a PDF that a reader who cannot see the pages can use.
//!
//! The PDF that `pdf.rs` writes is tagged, and its fonts, its links, its
//! form fields and its notes are written as the standard asks. Some of
//! what the standard asks is not the writer's to give. It is the
//! document's: a title, the language of its text, and headings whose
//! levels follow one another. The PDF of a document that lacks one of
//! these is written all the same, as it always was, and it does not say
//! that it is PDF/UA.
//!
//! The mark says how the file is written, which a program can check. It
//! does not say that an alternative text tells what its image shows, or
//! that what is marked as a heading is one. That is for a person to judge.

use pmd_parser::{Document, Error};

use crate::{Item, Layout, Part};

/// Whether a meta key has a value that says something.
fn said(doc: &Document<'_>, key: &str) -> bool {
    doc.meta_value(key)
        .is_some_and(|value| !value.trim().is_empty())
}

impl Layout {
    /// What keeps the PDF of these pages from being PDF/UA, each with the
    /// line of the file that it is about, or 0 if it is about no line.
    /// When this is empty, [`Layout::pdf`] marks the file as PDF/UA-1.
    pub fn pdf_ua(&self, doc: &Document<'_>) -> Vec<Error> {
        let mut lacks = Vec::new();
        // A recorded layout may leave out which part of the body its words
        // are of, and the PDF then has no tree of what its content is.
        let of_part = |item: &Item| matches!(item, Item::Part(part) if *part != Part::None);
        if !self.pages.iter().flatten().any(of_part) {
            let message = "the pages do not say which part of the body their content is of";
            lacks.push(Error::new(0, "no-parts", message));
        }
        // The title is what a reader is told the document is, and the
        // language is how its text is said aloud.
        if !said(doc, "title") {
            lacks.push(Error::new(0, "no-title", "the meta section has no `title`"));
        }
        if !said(doc, "lang") {
            lacks.push(Error::new(0, "no-lang", "the meta section has no `lang`"));
        }
        // A reader goes through a document by its headings. The first is
        // of level 1, and a heading is at most one level under the one
        // before it.
        let mut before = 0;
        for heading in doc.heading_list() {
            if before == 0 && heading.level != 1 {
                let message = format!("the first heading has level {}, not 1", heading.level);
                lacks.push(Error::new(heading.line, "first-heading", message));
            } else if heading.level > before + 1 && before != 0 {
                let message = format!(
                    "a heading of level {} follows a heading of level {before}",
                    heading.level
                );
                lacks.push(Error::new(heading.line, "heading-gap", message));
            }
            before = heading.level;
        }
        lacks
    }
}

#[cfg(test)]
mod tests {
    /// What the PDF lacks of a document with the fonts and the style of
    /// the report sample, but for the rule that prints its title. `meta`
    /// is its meta section, and its body starts on the line after it and
    /// the line of the marker.
    fn lacks(meta: &str, body: &str) -> Vec<(usize, &'static str)> {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/samples/report.pmd");
        let report = std::fs::read_to_string(path).unwrap();
        let (_, style) = report.split_once("\n%PMD:style\n").unwrap();
        let (style, _) = style.split_once("\n%PMD:comments\n").unwrap();
        let style = style.replace("content: meta(title);", "content: none;");
        let source = format!(
            "%PMD-0.1\n%PMD:meta\n{meta}\n%PMD:body\n{body}\n%PMD:style\n{style}\n%PMD:end\n"
        );
        let doc = pmd_parser::parse(&source).unwrap();
        let layout = crate::layout(&doc).unwrap();
        let lacks = layout.pdf_ua(&doc);
        lacks.iter().map(|lack| (lack.line, lack.code)).collect()
    }

    #[test]
    fn a_document_gives_its_title_and_its_language() {
        assert_eq!(lacks("title: A test\nlang: en", "Text."), []);
        assert_eq!(lacks("lang: en", "Text."), [(0, "no-title")]);
        assert_eq!(lacks("title: A test", "Text."), [(0, "no-lang")]);
        assert_eq!(
            lacks("author: Ada", "Text."),
            [(0, "no-title"), (0, "no-lang")]
        );
    }

    #[test]
    fn headings_follow_one_another() {
        // The body starts on line 6 of the file.
        let with = |body: &str| lacks("title: A test\nlang: en", body);
        assert_eq!(with("# One\n\n## Two\n\n### Three\n\n## Two\n\n# One"), []);
        // No heading at all is no fault.
        assert_eq!(with("Text."), []);
        assert_eq!(with("## Two\n\n### Three"), [(6, "first-heading")]);
        assert_eq!(
            with("# One\n\n### Three\n\n###### Six\n\n## Two"),
            [(8, "heading-gap"), (10, "heading-gap")]
        );
    }
}
