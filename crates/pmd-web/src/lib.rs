//! What a web page needs to show a PMD file: the reference implementation
//! as a WebAssembly module.
//!
//! [`Viewer`] opens a file and gives its pages as SVG, the words and links
//! of each page for the layer that a reader selects text and follows links
//! on, the embedded fonts, and the file as a PDF. Everything a page gets is
//! text as JSON or SVG, or bytes.
//!
//! The module has no bindings made by a tool. A page writes a file into
//! the buffer that `pmd_input` gives, calls a function, and reads the
//! answer from `pmd_result`: see `web/pmd.js`. No code here is `unsafe`,
//! but the functions of the module are exported by name, which the
//! language counts as such.

use std::fmt::Write;

use pmd_layout::{Item, Layout};
use pmd_parser::{Document, Error};
use pmd_style::Units;

#[cfg(target_arch = "wasm32")]
mod module;

/// A file that a page has opened.
#[derive(Default)]
pub struct Viewer {
    source: String,
    layout: Option<Layout>,
}

/// Writes text as a JSON string.
fn string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            ch if u32::from(ch) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// Writes units as points, with as many decimals as are needed.
fn pt(out: &mut String, units: Units) {
    let sign = if units < 0 { "-" } else { "" };
    let (whole, part) = (units.abs() / 1000, units.abs() % 1000);
    let _ = write!(out, "{sign}{whole}");
    if part > 0 {
        let digits = format!("{part:03}");
        let _ = write!(out, ".{}", digits.trim_end_matches('0'));
    }
}

/// Writes numbers in points, each after a comma.
fn pts(out: &mut String, numbers: &[Units]) {
    for number in numbers {
        out.push(',');
        pt(out, *number);
    }
}

fn problem(out: &mut String, error: &Error, warning: bool) {
    let _ = write!(out, "{{\"line\":{},\"code\":", error.line);
    string(out, error.code);
    out.push_str(",\"message\":");
    string(out, &error.message);
    let _ = write!(out, ",\"warning\":{warning}}}");
}

/// Lays a document out, or paints what its layout section says: a viewer
/// does not lay out a document that has its layout recorded.
fn pages(doc: &Document<'_>) -> Result<Layout, Error> {
    match doc.layout {
        Some(_) => pmd_layout::paint(doc),
        None => pmd_layout::layout(doc),
    }
}

impl Viewer {
    /// Opens a file, and says as JSON what a page shows of it before any of
    /// its pages: whether it is valid, with every problem found; its title
    /// and language; how many pages it has and how large they are; the
    /// label of each page; how many fonts it embeds; the place of every
    /// id; its headings with their places; and what keeps its PDF from
    /// being PDF/UA, which is nothing if the list is empty.
    pub fn open(&mut self, source: String) -> String {
        *self = Viewer {
            source,
            layout: None,
        };
        let mut problems = Vec::new();
        let mut out = String::from("{");
        let doc = match pmd_parser::parse(&self.source) {
            Ok(doc) => Some(doc),
            Err(error) => {
                problems.push((error, false));
                None
            }
        };
        if let Some(doc) = &doc {
            problems.extend(pmd_parser::check(doc).into_iter().map(|e| (e, false)));
            for (key, value) in [("title", "title"), ("lang", "lang")] {
                if let Some(value) = doc.meta_value(value) {
                    let _ = write!(out, "\"{key}\":");
                    string(&mut out, value);
                    out.push(',');
                }
            }
            let _ = write!(out, "\"recorded\":{},", doc.layout.is_some());
        }
        if let Some(doc) = doc.as_ref().filter(|_| problems.is_empty()) {
            match pages(doc) {
                Ok(layout) => {
                    describe(&mut out, &layout, doc);
                    // What keeps the PDF of the pages from being PDF/UA.
                    out.push_str("\"pdfua\":[");
                    for (index, lack) in layout.pdf_ua(doc).iter().enumerate() {
                        if index > 0 {
                            out.push(',');
                        }
                        problem(&mut out, lack, true);
                    }
                    out.push_str("],");
                    let warnings = layout.warnings.iter().cloned();
                    problems.extend(warnings.map(|warning| (warning, true)));
                    self.layout = Some(layout);
                }
                Err(error) => problems.push((error, false)),
            }
        }
        let _ = write!(out, "\"valid\":{},\"problems\":[", self.layout.is_some());
        for (index, (error, warning)) in problems.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            problem(&mut out, error, *warning);
        }
        out.push_str("]}");
        out
    }

    /// A page as an SVG document. Pages are counted from zero.
    pub fn page(&self, index: usize) -> Option<String> {
        let layout = self.layout.as_ref()?;
        (index < layout.pages.len()).then(|| layout.page_svg(index))
    }

    /// What a reader selects and follows on a page, as JSON: every word
    /// with its left end, its baseline, its size, its face and its text,
    /// every part of a link with its box and what it leads to, and every
    /// form field with its name, its kind, the value it stands for if it is
    /// a choice, what the form section gives it, its box, and the face and
    /// the size of what is typed into it. Lengths are in points from the
    /// top left corner of the page.
    pub fn text(&self, index: usize) -> Option<String> {
        let items = self.layout.as_ref()?.pages.get(index)?;
        let doc = pmd_parser::parse(&self.source).ok()?;
        let kinds = doc.field_list();
        let (mut words, mut links, mut fields) = (String::new(), String::new(), String::new());
        for item in items {
            match item {
                Item::Field {
                    x,
                    y,
                    width,
                    height,
                    name,
                    value,
                    face,
                    size,
                    ..
                } => {
                    let Some(field) = kinds.iter().find(|field| field.name == name) else {
                        continue;
                    };
                    fields.push_str(if fields.is_empty() { "[" } else { ",[" });
                    string(&mut fields, name);
                    fields.push(',');
                    string(&mut fields, field.kind);
                    for text in [value.as_deref(), doc.form_value(name)] {
                        fields.push(',');
                        match text {
                            Some(text) => string(&mut fields, text),
                            None => fields.push_str("null"),
                        }
                    }
                    pts(&mut fields, &[*x, *y, *width, *height]);
                    let _ = write!(fields, ",{face}");
                    pts(&mut fields, &[*size]);
                    fields.push(']');
                }
                Item::Text(run) => {
                    words.push_str(if words.is_empty() { "[" } else { ",[" });
                    let _ = write!(words, "{}", run.face);
                    pts(&mut words, &[run.x, run.baseline, run.size]);
                    words.push(',');
                    string(&mut words, &run.text);
                    words.push(']');
                }
                Item::Link {
                    x,
                    y,
                    width,
                    height,
                    target,
                } => {
                    links.push_str(if links.is_empty() { "[" } else { ",[" });
                    string(&mut links, target);
                    pts(&mut links, &[*x, *y, *width, *height]);
                    links.push(']');
                }
                _ => {}
            }
        }
        Some(format!(
            "{{\"words\":[{words}],\"links\":[{links}],\"fields\":[{fields}]}}"
        ))
    }

    /// The font file of a face, as the document embeds it. Faces are
    /// counted as the words of [`Viewer::text`] count them.
    pub fn face(&self, index: usize) -> Option<Vec<u8>> {
        let asset = self.layout.as_ref()?.faces().nth(index)?.to_string();
        let doc = pmd_parser::parse(&self.source).ok()?;
        doc.asset(&asset)?.bytes().ok()
    }

    /// The pages as a PDF file.
    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        let layout = self.layout.as_ref().ok_or("no document is open")?;
        let doc = pmd_parser::parse(&self.source).map_err(|e| e.to_string())?;
        layout.pdf(&doc).map_err(|e| e.to_string())
    }

    /// The structure of the document as JSON.
    pub fn json(&self) -> Result<String, String> {
        let doc = pmd_parser::parse(&self.source).map_err(|e| e.to_string())?;
        Ok(pmd_parser::to_json(&doc))
    }

    /// The file with the layout of its pages in its layout section.
    pub fn recorded(&self) -> Result<String, String> {
        let layout = self.layout.as_ref().ok_or("no document is open")?;
        let record = layout.record();
        pmd_parser::with_layout(&self.source, Some(&record)).map_err(|e| e.to_string())
    }

    /// The layout section that the pages give.
    pub fn record(&self) -> Option<String> {
        Some(self.layout.as_ref()?.record())
    }

    /// The file with `value` as what its form section gives the field
    /// `name`, and nothing else changed. An empty value leaves the field
    /// with no entry. The open file stays as it is.
    pub fn fill(&self, name: &str, value: &str) -> Result<String, String> {
        pmd_parser::with_field(&self.source, name, Some(value)).map_err(|e| e.to_string())
    }

    /// The file with every cell that a formula is about holding what the
    /// formula gives. The open file stays as it is.
    pub fn recalculate(&self) -> Result<String, String> {
        pmd_parser::recalculated(&self.source).map_err(|e| e.to_string())
    }
}

/// Writes what [`Viewer::open`] says of the pages, each entry before a comma.
fn describe(out: &mut String, layout: &Layout, doc: &Document<'_>) {
    let _ = write!(out, "\"pages\":{},\"width\":", layout.pages.len());
    pt(out, layout.page.width);
    out.push_str(",\"height\":");
    pt(out, layout.page.height);
    out.push_str(",\"labels\":[");
    for (index, label) in layout.labels.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        string(out, label);
    }
    let _ = write!(out, "],\"faces\":{},", layout.faces().count());

    // The place of each id is where it is first, and the place of each
    // heading where the heading starts.
    let headings = doc.heading_list();
    let mut places = vec![None; headings.len()];
    let mut anchors = String::new();
    let mut seen = std::collections::BTreeSet::new();
    for (page, items) in layout.pages.iter().enumerate() {
        for item in items {
            match item {
                Item::Anchor { y, id, .. } if seen.insert(id.as_str()) => {
                    anchors.push_str(if anchors.is_empty() { "" } else { "," });
                    string(&mut anchors, id);
                    let _ = write!(anchors, ":[{page}");
                    pts(&mut anchors, &[*y]);
                    anchors.push(']');
                }
                Item::Heading { y, heading, .. } => {
                    if let Some(place) = places.get_mut(*heading).filter(|place| place.is_none()) {
                        *place = Some((page, *y));
                    }
                }
                _ => {}
            }
        }
    }
    let _ = write!(out, "\"anchors\":{{{anchors}}},\"outline\":[");
    let placed = headings.iter().zip(places).filter_map(|(heading, place)| {
        let (page, y) = place?;
        Some((heading, page, y))
    });
    for (index, (heading, page, y)) in placed.enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "[{},", heading.level);
        string(out, &pmd_parser::text_of(heading.content));
        let _ = write!(out, ",{page}");
        pts(out, &[y]);
        out.push(']');
    }
    out.push_str("],");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> String {
        let path = format!(
            "{}/../../spec/samples/{name}.pmd",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn numbers_and_text_are_written_as_json_reads_them() {
        let mut out = String::new();
        pts(&mut out, &[70866, 11000, -500, 0, 1050]);
        assert_eq!(out, ",70.866,11,-0.5,0,1.05");
        let mut out = String::new();
        string(&mut out, "a \"b\" \\ c\n\u{1}é");
        assert_eq!(out, r#""a \"b\" \\ c\n\u0001é""#);
    }

    #[test]
    fn a_file_is_opened_and_its_pages_are_given() {
        let mut viewer = Viewer::default();
        let info = viewer.open(sample("report"));
        for part in [
            "{\"title\":\"Q3 2026 revenue report\",\"lang\":\"en\",\"recorded\":false,",
            "\"pages\":2,\"width\":595.276,\"height\":841.89,\"labels\":[\"1\",\"2\"],\"faces\":4,",
            // Every id has its page and how far down the page it is.
            "\"anchors\":{",
            "\"appendix\":[1,",
            // The headings are in the order of the body.
            "\"outline\":[[1,\"Q3 2026 revenue report\",0,",
            "[2,\"Results\",0,",
            // The PDF of the report lacks nothing to be PDF/UA.
            "\"pdfua\":[],\"valid\":true,\"problems\":[]}",
        ] {
            assert!(info.contains(part), "{part}\n{info}");
        }
        let page = viewer.page(0).unwrap();
        assert!(page.starts_with("<svg ") && page.ends_with("</svg>\n"));
        assert_eq!((viewer.page(1).is_some(), viewer.page(2)), (true, None));

        // A word has its face, its left end, its baseline, its size and
        // its text, and a link its target and its box.
        let text = viewer.text(0).unwrap();
        assert!(
            text.starts_with("{\"words\":[[2,70.866,90.626,20,\"Q3\"],["),
            "{text}"
        );
        assert!(text.contains(",\"Revenue\"],["), "{text}");
        assert!(text.contains("\"links\":[[\"#appendix\","), "{text}");
        assert_eq!(viewer.text(2), None);

        // The fonts are the files that the document embeds.
        let font = viewer.face(0).unwrap();
        assert_eq!(font[..4], [0, 1, 0, 0]);
        assert_eq!((viewer.face(3).is_some(), viewer.face(4)), (true, None));
        assert!(viewer.pdf().unwrap().starts_with(b"%PDF-1.7\n"));
        assert!(viewer.json().unwrap().starts_with('{'));
    }

    #[test]
    fn a_form_says_where_its_fields_are_and_is_filled_in() {
        let mut viewer = Viewer::default();
        viewer.open(sample("form"));
        let text = viewer.text(0).unwrap();
        let fields = &text[text.find("\"fields\":").unwrap()..];
        // A field has its name, its kind, the value it stands for, the
        // value it holds, its box, and the face and size of its text.
        assert!(
            fields.starts_with("\"fields\":[[\"full-name\",\"field\",null,\"Ada Lovelace\","),
            "{fields}"
        );
        assert!(
            fields.contains("[\"organisation\",\"field\",null,null,"),
            "{fields}"
        );
        assert!(
            fields.contains("[\"day-2\",\"check\",null,\"no\","),
            "{fields}"
        );
        assert!(
            fields.contains("[\"lunch\",\"choice\",\"none\",\"vegetarian\","),
            "{fields}"
        );

        let filled = viewer.fill("organisation", "Analytical Engines").unwrap();
        assert!(
            filled.contains("\nlunch: vegetarian\norganisation: Analytical Engines\n%PMD:end\n")
        );
        let info = viewer.open(filled);
        assert!(info.contains("\"valid\":true,"), "{info}");
        let text = viewer.text(0).unwrap();
        assert!(text.contains(",\"Analytical\"],["), "{text}");
    }

    #[test]
    fn a_table_is_worked_out_again_after_a_change() {
        let mut viewer = Viewer::default();
        let changed = sample("invoice").replace("|   20 |      61.90 |", "|   21 |      61.90 |");
        let info = viewer.open(changed);
        assert!(info.contains("\"code\":\"wrong-value\""), "{info}");
        let info = viewer.open(viewer.recalculate().unwrap());
        assert!(info.contains("\"valid\":true,"), "{info}");
        assert!(viewer.text(0).unwrap().contains(",\"8.203,16\"]"));
    }

    #[test]
    fn a_file_with_its_layout_recorded_is_painted_from_it() {
        let mut viewer = Viewer::default();
        viewer.open(sample("invoice"));
        let (page, recorded) = (viewer.page(0).unwrap(), viewer.recorded().unwrap());
        assert!(recorded.contains("\n%PMD:layout\n"));
        let info = viewer.open(recorded);
        assert!(info.contains("\"recorded\":true,"), "{info}");
        assert!(info.contains("\"valid\":true,"), "{info}");
        assert_eq!(viewer.page(0).unwrap(), page);
    }

    #[test]
    fn a_file_that_is_not_valid_says_why_and_has_no_pages() {
        let mut viewer = Viewer::default();
        let info = viewer.open("%PMD-0.1\n%PMD:body\nText.\n".to_string());
        assert!(
            info.contains("\"valid\":false,\"problems\":[{\"line\":"),
            "{info}"
        );
        assert!(info.contains("\"code\":\"missing-end\""), "{info}");
        assert_eq!((viewer.page(0), viewer.text(0)), (None, None));
        assert!(viewer.pdf().is_err());

        // A file that is valid but cannot be laid out, here for want of a
        // font, says so as well.
        let info = viewer.open(sample("minimal"));
        assert!(info.contains("\"title\":\"Hello\","), "{info}");
        assert!(info.contains("\"valid\":false,"), "{info}");
        assert!(info.contains("\"code\":\"no-font\""), "{info}");
    }
}
