use std::fs;
use std::path::PathBuf;

use pmd_parser::{BlockKind, Encoding, check, parse, to_json};

fn samples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../samples")
}

#[test]
fn minimal_sample_is_valid() {
    let src = fs::read_to_string(samples().join("minimal.pmd")).unwrap();
    let doc = parse(&src).unwrap();
    assert_eq!(check(&doc), []);
    assert_eq!(doc.meta_value("title"), Some("Hello"));
    assert_eq!(doc.body.len(), 2);
}

#[test]
fn form_sample_is_valid_and_its_answers_can_be_read() {
    let src = fs::read_to_string(samples().join("form.pmd")).unwrap();
    let doc = parse(&src).unwrap();
    assert_eq!(check(&doc), []);
    assert_eq!(doc.form_value("full-name"), Some("Ada Lovelace"));
    assert_eq!(doc.form_value("lunch"), Some("vegetarian"));
    assert_eq!(doc.form_value("organisation"), None);
    assert!(to_json(&doc).contains(r#""form":[["full-name","Ada Lovelace"],"#));
}

#[test]
fn report_sample_is_valid() {
    let src = fs::read_to_string(samples().join("report.pmd")).unwrap();
    let doc = parse(&src).unwrap();
    assert_eq!(check(&doc), []);

    assert_eq!(doc.meta_value("title"), Some("Q3 2026 revenue report"));
    let authors: Vec<_> = doc
        .meta
        .iter()
        .filter(|(k, _)| *k == "author")
        .map(|(_, v)| *v)
        .collect();
    assert_eq!(authors, ["Jane Doe", "Sam Lee"]);

    let kinds: Vec<&str> = doc
        .body
        .iter()
        .map(|b| match &b.kind {
            BlockKind::Heading { .. } => "heading",
            BlockKind::Paragraph(_) => "paragraph",
            BlockKind::Code { .. } => "code",
            BlockKind::Quote(_) => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Table { .. } => "table",
            BlockKind::Rule => "rule",
            BlockKind::Directive { name, .. } => name,
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "heading",
            "paragraph",
            "heading",
            "table",
            "figure",
            "paragraph",
            "list",
            "note",
            "page-break",
            "heading",
            "paragraph",
            "code",
            "quote",
            "paragraph"
        ]
    );

    let BlockKind::Table { rows, .. } = &doc.body[3].kind else {
        panic!()
    };
    assert_eq!(rows.len(), 3);
    let BlockKind::List {
        start: Some(1),
        items,
    } = &doc.body[6].kind
    else {
        panic!()
    };
    assert_eq!(items.len(), 3);
    assert!(
        matches!(&items[1][1].kind, BlockKind::List { start: None, items } if items.len() == 2)
    );

    assert!(
        doc.style
            .is_some_and(|s| s.text.contains("\nh1 { font-size: 20pt; }\n"))
    );
    let chart = doc.asset("revenue-chart").unwrap();
    assert_eq!(
        (chart.media_type, chart.encoding),
        ("image/svg+xml", Encoding::Utf8)
    );
    assert!(chart.data.starts_with("<svg") && chart.data.ends_with("</svg>"));
    let logo = doc.asset("logo").unwrap().bytes().unwrap();
    assert_eq!(&logo[..8], b"\x89PNG\r\n\x1a\n");

    let json = to_json(&doc);
    assert!(json.starts_with(r#"{"pmd":"0.1","meta":[["title","Q3 2026 revenue report"]"#));
    assert!(json.contains(r#""type":"directive","name":"figure","id":"fig-revenue""#));
}

/// Each file in `samples/invalid` is named after the error it must produce.
#[test]
fn invalid_samples_fail_with_the_error_in_their_name() {
    let mut seen = 0;
    for entry in fs::read_dir(samples().join("invalid")).unwrap() {
        let path = entry.unwrap().path();
        let expected = path.file_stem().unwrap().to_str().unwrap();
        let src = fs::read_to_string(&path).unwrap();
        let codes: Vec<&str> = match parse(&src) {
            Ok(doc) => check(&doc).iter().map(|e| e.code).collect(),
            Err(e) => vec![e.code],
        };
        assert_eq!(codes, [expected], "{}", path.display());
        seen += 1;
    }
    assert!(seen >= 12, "only {seen} invalid samples found");
}
