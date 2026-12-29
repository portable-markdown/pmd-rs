use std::fs;
use std::path::PathBuf;

use pmd_parser::{BlockKind, ColumnKind, Encoding, Table, check, parse, to_json};

fn samples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/samples")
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
            BlockKind::Math { .. } => "math",
            BlockKind::Code { .. } => "code",
            BlockKind::Quote(_) => "quote",
            BlockKind::List { .. } => "list",
            BlockKind::Table { .. } => "table",
            BlockKind::Rule => "rule",
            BlockKind::Html(_) => "html",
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
        ..
    } = &doc.body[6].kind
    else {
        panic!()
    };
    assert_eq!(items.len(), 3);
    assert!(
        matches!(&items[1][1].kind, BlockKind::List { start: None, items, .. } if items.len() == 2)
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

#[test]
fn invoice_sample_is_valid_and_its_numbers_can_be_read() {
    let src = fs::read_to_string(samples().join("invoice.pmd")).unwrap();
    let doc = parse(&src).unwrap();
    assert_eq!(check(&doc), []);

    let BlockKind::Directive {
        attrs, children, ..
    } = &doc.body[3].kind
    else {
        panic!("the fourth block is the table of order lines")
    };
    let table = Table::read(doc.body[3].line, attrs, children).unwrap();
    let names: Vec<_> = table.columns.iter().map(|column| column.name).collect();
    assert_eq!(
        names,
        [Some("item"), Some("qty"), Some("price"), Some("net")]
    );
    assert_eq!(table.columns[3].kind, ColumnKind::Number { decimals: 2 });
    assert_eq!(table.columns[3].unit, Some("EUR"));
    // A typed cell is read as it is written, with no parsing of what is shown.
    let net = &table.columns[3];
    let nets: Vec<_> = table
        .rows
        .iter()
        .map(|row| net.number(&row.cells[3]))
        .collect();
    assert_eq!(nets[0], Some("5400.00"));
    assert_eq!(nets.last(), Some(&Some("8127.64")));
    // The label of a total takes the places of the quantity and the price.
    let spans = table.spans().unwrap().expect("the table has joined cells");
    let total = spans.rows.last().unwrap();
    assert_eq!(
        (total[0].columns, total[1].columns, total[3].columns),
        (3, 0, 1)
    );

    // A total that does not follow from the lines is caught.
    let wrong = src.replace("|  8127.64 |", "|  8127.65 |");
    let errors = check(&parse(&wrong).unwrap());
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "wrong-value");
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
    assert!(seen >= 16, "only {seen} invalid samples found");
}

#[test]
fn the_headings_of_a_body_are_listed_in_order_wherever_they_are() {
    let src = "%PMD-0.1\n%PMD:meta\ntitle: Headings\n%PMD:body\n# One *first*\n\nText.\n\n\
        > ## Two\n\n- ### Three\n\n::: note\n#### Four\n:::\n%PMD:end\n";
    let doc = pmd_parser::parse(src).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let headings = doc.heading_list();
    let levels: Vec<u8> = headings.iter().map(|heading| heading.level).collect();
    assert_eq!(levels, [1, 2, 3, 4]);
    let lines: Vec<usize> = headings.iter().map(|heading| heading.line).collect();
    assert_eq!(lines, [5, 9, 11, 14]);
    assert_eq!(pmd_parser::text_of(headings[0].content), "One first");
    assert_eq!(pmd_parser::text_of(headings[3].content), "Four");
}

#[test]
fn the_fields_of_a_body_are_listed_in_order_wherever_they_are() {
    let src = "%PMD-0.1\n%PMD:meta\ntitle: Fields\n%PMD:body\n# Name :field{name=who}\n\n\
        | Day | Coming |\n|:--|:--|\n| One | :check{name=day-1} |\n\n\
        > - *:choice{name=size value=s} small* [:choice{name=size value=\"extra large\"}](#top)\n\n\
        ::: note\n:page{of=top} :field{name=notes}\n:::\n%PMD:end\n";
    let doc = pmd_parser::parse(src).unwrap();
    let fields = doc.field_list();
    let listed: Vec<_> = fields
        .iter()
        .map(|field| (field.kind, field.name, field.option))
        .collect();
    assert_eq!(
        listed,
        [
            ("field", "who", None),
            ("check", "day-1", None),
            ("choice", "size", Some("s")),
            ("choice", "size", Some("extra large")),
            ("field", "notes", None),
        ]
    );
}
