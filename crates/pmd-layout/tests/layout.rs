use std::path::PathBuf;
use std::{env, fs};

use pmd_layout::{Item, Layout, Part, TextRun, layout, refusals};
use pmd_parser::Error;

fn samples() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/samples")
}

fn article() -> String {
    fs::read_to_string(samples().join("article.pmd")).unwrap()
}

/// A document with the article's fonts and style, the given body, and extra
/// style rules. It also embeds two images: `box` is 40 by 20 px and `wide` is
/// 1000 by 100 px.
fn document(body: &str, style: &str) -> String {
    let article = article();
    let (_, tail) = article.split_once("\n%PMD:style\n").unwrap();
    let (base_style, fonts) = tail.split_once("\n%PMD:asset ").unwrap();
    // Without the article's page footer, so a test sees only what it asks for.
    let base_style: Vec<&str> = base_style
        .lines()
        .filter(|line| !line.starts_with("@page"))
        .collect();
    let base_style = base_style.join("\n");
    let images = "%PMD:asset box image/svg+xml utf8\n\
        <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\"><rect width=\"40\" height=\"20\"/></svg>\n\
        %PMD:asset wide image/svg+xml utf8\n\
        <svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1000 100\"><rect width=\"1000\" height=\"100\"/></svg>";
    format!(
        "%PMD-0.1\n%PMD:meta\ntitle: Test\n%PMD:body\n{body}\n%PMD:style\n{base_style}\n{style}\n{images}\n%PMD:asset {fonts}"
    )
}

fn try_layout(src: &str) -> Result<Layout, Error> {
    layout(&pmd_parser::parse(src).expect("the test document parses"))
}

fn lay(body: &str, style: &str) -> Layout {
    try_layout(&document(body, style)).expect("the test document lays out")
}

fn code_of(body: &str, style: &str) -> &'static str {
    try_layout(&document(body, style))
        .err()
        .expect("layout fails")
        .code
}

fn runs(layout: &Layout) -> Vec<&TextRun> {
    layout
        .pages
        .iter()
        .flatten()
        .filter_map(|item| match item {
            Item::Text(run) => Some(run),
            _ => None,
        })
        .collect()
}

fn run<'a>(layout: &'a Layout, text: &str) -> &'a TextRun {
    runs(layout)
        .into_iter()
        .find(|run| run.text == text)
        .unwrap_or_else(|| panic!("no run `{text}`"))
}

/// The layout of each sample is recorded as `tests/recorded/<name>.layout`.
/// After a deliberate change to the rules, run the tests with `PMD_BLESS=1` to
/// record them again.
fn matches_the_recorded_layout(name: &str) {
    let src = fs::read_to_string(samples().join(format!("{name}.pmd"))).unwrap();
    let layout = try_layout(&src).unwrap();
    assert!(layout.warnings.is_empty());
    let record = layout.record();
    let recorded = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/recorded");
    let path = recorded.join(format!("{name}.layout"));
    if env::var_os("PMD_BLESS").is_some() {
        fs::write(&path, format!("{record}\n")).unwrap();
    }
    let recorded = fs::read_to_string(&path).unwrap();
    for (number, (got, want)) in record.lines().zip(recorded.lines()).enumerate() {
        assert_eq!(got, want, "line {} of the layout differs", number + 1);
    }
    assert_eq!(record.lines().count(), recorded.lines().count());

    // With its layout recorded, the file is still valid, the section is
    // confirmed, and a viewer that only reads the section paints the same
    // pages, down to the glyph.
    let with_section = pmd_parser::with_layout(&src, Some(&record)).unwrap();
    let doc = pmd_parser::parse(&with_section).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let section = doc.layout.as_ref().unwrap();
    assert_eq!(try_layout(&with_section).unwrap().confirm(section), Ok(()));
    let painted = pmd_layout::paint(&doc).unwrap();
    assert_eq!(painted.pages, layout.pages);
    assert_eq!(painted.labels, layout.labels);
    assert_eq!(painted.record(), record);
}

#[test]
fn article_matches_the_recorded_layout() {
    matches_the_recorded_layout("article");
}

#[test]
fn report_matches_the_recorded_layout() {
    matches_the_recorded_layout("report");
}

#[test]
fn form_matches_the_recorded_layout() {
    matches_the_recorded_layout("form");
}

#[test]
fn invoice_matches_the_recorded_layout() {
    matches_the_recorded_layout("invoice");
}

/// The objects of a PDF file, each as it was before it was packed, one
/// after the other.
fn loose(pdf: &[u8]) -> Vec<u8> {
    let objects = pmd_layout::unpack(pdf).expect("a file that can be read");
    objects.join(&b"\n"[..])
}

/// Where `needle` is in the objects of a PDF file.
fn find_in(pdf: &[u8], needle: &str) -> Option<usize> {
    let loose = loose(pdf);
    loose
        .windows(needle.len())
        .position(|part| part == needle.as_bytes())
}

/// Checks the frame of a PDF file: its first and last lines, and that every
/// object is where the table at the end says. Gives the number of objects
/// but those that pack the others and the table.
fn pdf_objects(pdf: &[u8]) -> usize {
    assert!(pdf.starts_with(b"%PDF-1.7\n"));
    assert!(pdf.ends_with(b"\n%%EOF\n"));
    let objects = pmd_layout::unpack(pdf).expect("a file that can be read");
    let frame = |body: &&Vec<u8>| {
        body.starts_with(b"<< /Type /ObjStm ") || body.starts_with(b"<< /Type /XRef ")
    };
    objects.len() - objects.iter().filter(frame).count()
}

#[test]
fn a_pdf_holds_the_pages_with_their_fonts_and_what_the_meta_section_says() {
    let src = fs::read_to_string(samples().join("invoice.pmd")).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    // The catalogue, the pages, the information, the resources, a page with
    // its content and its one link, five objects for each of three fonts,
    // and the outline with its three headings. Then the tree of the
    // document: its root, its 71 elements, and the way from the content of
    // the page to them.
    assert_eq!(pdf_objects(&pdf), 4 + 3 + 3 * 5 + 4 + 73);
    for part in [
        "/Type /Pages /Count 1 ",
        "/MediaBox [0 0 595.276 841.89]",
        "/Title (Invoice 2026-0412)",
        "/Author (Northwind Paper Ltd)",
        "/CreationDate (D:20261201)",
        "/Lang (en)",
        "/PageLabels << /Nums [0 << /P (1) >> ]",
        // A font's name follows six letters that stand for its glyphs in use.
        "+serif-bold /Encoding /Identity-H",
        "/Subtype /CIDFontType2 /BaseFont /",
        "+serif-italic /CIDSystemInfo",
        "/CIDToGIDMap /Identity",
        // The ids of the document are places that a link to the PDF can name.
        "(order) [",
        "(total) [",
        // The headings are the outline, each under the one it belongs to.
        " /Outlines ",
        "<< /Type /Outlines /First ",
        "/Title (Invoice 2026-0412) /Parent ",
        "/Title (Deliveries) /Parent ",
        // The link at the foot of the page leads to its top.
        "/Subtype /Link /Rect [",
        "/Dest (top) /Contents (order confirmation) /StructParent 1 >>",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }
    // The same bytes come every time, and from the layout section as well.
    assert_eq!(layout(&doc).unwrap().pdf(&doc).unwrap(), pdf);
    let recorded = pmd_parser::with_layout(&src, Some(&laid.record())).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);
}

#[test]
fn a_pdf_holds_only_the_fonts_its_pages_use() {
    let src = document("An office, a café.\n\n`office`", "");
    let doc = pmd_parser::parse(&src).unwrap();
    let pdf = layout(&doc).unwrap().pdf(&doc).unwrap();
    pdf_objects(&pdf);
    // Faces that no page uses are left out: here the italic and the bold.
    assert!(find_in(&pdf, "+serif-italic ").is_none());
    assert!(find_in(&pdf, "+serif-regular ").is_some());
    let (files, pdf) = (b"/FontFile2 ", loose(&pdf));
    let fonts = pdf.windows(files.len()).filter(|part| part == files);
    let fonts = fonts.count();
    assert_eq!(fonts, 2);
}

#[test]
fn every_heading_has_a_place_with_or_without_an_id() {
    let body = "# One {#one}\n\nText.\n\n::: note\n## Two\n:::\n\nMore text.\n\n- ### Three";
    let layout = lay(body, "");
    let page = &layout.pages[0];
    let place = |item: &Item| match item {
        Item::Heading { x, y, heading } => Some((*heading, *x, *y)),
        _ => None,
    };
    let places: Vec<(usize, i64, i64)> = page.iter().filter_map(place).collect();
    let numbers: Vec<usize> = places.iter().map(|place| place.0).collect();
    assert_eq!(numbers, [0, 1, 2]);
    // The place is where the anchor of the block is, if it has one.
    let anchor = page.iter().find_map(|item| match item {
        Item::Anchor { x, y, id } if id == "one" => Some((*x, *y)),
        _ => None,
    });
    assert_eq!(anchor, Some((places[0].1, places[0].2)));
    assert!(places[0].2 < places[1].2 && places[1].2 < places[2].2);
    // A heading inside a list starts where its own box does.
    assert!(places[2].1 > places[0].1);
    let record = layout.record();
    let lines: Vec<&str> = record
        .lines()
        .filter(|line| line.starts_with("heading "))
        .collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[2].ends_with(" 2"));
}

/// The links of a page: each with its box and where it leads.
fn links(items: &[Item]) -> Vec<(i64, i64, i64, i64, &str)> {
    let mut links = Vec::new();
    for item in items {
        if let Item::Link {
            x,
            y,
            width,
            height,
            target,
        } = item
        {
            links.push((*x, *y, *width, *height, target.as_str()));
        }
    }
    links
}

#[test]
fn a_link_has_a_place_on_every_line_it_is_on() {
    let body =
        "# Top {#top}\n\nSee [the *whole* site](https://example.org/a) and page :page{of=top}.";
    let layout = lay(body, "");
    let page = &layout.pages[0];
    let found = links(page);
    let targets: Vec<&str> = found.iter().map(|link| link.4).collect();
    assert_eq!(targets, ["https://example.org/a", "#top"]);
    // The place runs from the first word of the link to the end of its last.
    let run = |word: &str| {
        let found = page.iter().find_map(|item| match item {
            Item::Text(run) if run.text == word => Some(run),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("no word `{word}`"))
    };
    let (x, y, width, height, _) = found[0];
    assert_eq!(x, run("the").x);
    assert!(x + width > run("site").x && x + width < run("and").x);
    assert!(y < run("the").baseline && y + height > run("the").baseline);
    // The place of the page reference is as wide as the label it shows.
    assert!(found[1].0 > run("page").x && found[1].2 > 0);

    // A link on two lines has two places, and the second starts its line.
    let words = vec!["word"; 40].join(" ");
    let layout = lay(&format!("First. [{words}](#far)\n\n# Far {{#far}}"), "");
    let found = links(&layout.pages[0]);
    assert!(found.len() >= 2 && found.iter().all(|link| link.4 == "#far"));
    assert!(found[1].1 > found[0].1 && found[1].0 < found[0].0);

    // The layout section says where the links are, and a viewer reads them.
    let src = document(body, "");
    let record = try_layout(&src).unwrap().record();
    assert!(record.contains(" https://example.org/a\n"), "{record}");
    assert!(
        record
            .lines()
            .any(|line| line.starts_with("link ") && line.ends_with(" #top"))
    );
    let recorded = pmd_parser::with_layout(&src, Some(&record)).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let painted = pmd_layout::paint(&doc).unwrap();
    assert_eq!(links(&painted.pages[0]), links(&lay(body, "").pages[0]));
}

#[test]
fn struck_text_has_a_line_through_it() {
    let lines = |layout: &Layout| -> Vec<(i64, i64, i64, i64)> {
        let rects = layout.pages[0].iter().filter_map(|item| match item {
            Item::Rect {
                x,
                y,
                width,
                height,
                ..
            } => Some((*x, *y, *width, *height)),
            _ => None,
        });
        rects.collect()
    };
    assert_eq!(lines(&lay("was twenty euros, now ten", "")), []);
    let layout = lay("was ~~twenty euros~~, now ten", "");
    let (twenty, euros, now) = (
        run(&layout, "twenty"),
        run(&layout, "euros"),
        run(&layout, "now"),
    );
    // The line runs over the two words and the space between them, above
    // the baseline and inside the height of the letters.
    let found = lines(&layout);
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(found[0].0, twenty.x);
    assert_eq!(found[1].0, found[0].0 + found[0].2);
    assert_eq!(found[2].0, euros.x);
    assert!(found[2].0 + found[2].2 < now.x);
    for (_, y, _, height) in &found {
        assert!(*height > 0 && y + height < twenty.baseline);
        assert!(*y > twenty.baseline - twenty.size);
    }
    // A link in struck text has that line and its own, under the baseline.
    let layout = lay("~~[a](https://example.org/)~~", "");
    let a = run(&layout, "a");
    let found = lines(&layout);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|line| line.0 == a.x));
    assert!(found.iter().any(|line| line.1 >= a.baseline));
    assert!(found.iter().any(|line| line.1 + line.3 < a.baseline));
    // A rule can take the line away, or put it on any text.
    assert_eq!(lines(&lay("~~a~~", "del { text-decoration: none; }")), []);
    let found = lines(&lay("# a", "h1 { text-decoration: line-through; }"));
    assert_eq!(found.len(), 1);
}

#[test]
fn a_pdf_has_the_links_of_its_pages() {
    let src = document(
        "# Top {#top}\n\nSee [the site](https://example.org/a) and [the top](#top).",
        "",
    );
    let doc = pmd_parser::parse(&src).unwrap();
    let pdf = layout(&doc).unwrap().pdf(&doc).unwrap();
    pdf_objects(&pdf);
    for part in [
        " /Annots [",
        "/Subtype /Link /Rect [",
        // A link says what its words say.
        "/Border [0 0 0] /A << /S /URI /URI (https://example.org/a) >> /Contents (the site) ",
        "/Border [0 0 0] /Dest (top) /Contents (the top) /StructParent ",
        "(top) [",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }
}

#[test]
fn a_pdf_has_the_names_of_its_places_in_the_order_of_their_bytes() {
    // The last two are in the other order in UTF-8. In UTF-16 the first of
    // them takes two units.
    let ids = [
        "b",
        "z\u{e9}",
        "\u{e9}",
        "a\u{e9}",
        "a",
        "\u{fb00}",
        "\u{20000}",
        "B",
    ];
    let body: Vec<String> = ids.iter().map(|id| format!("# One {{#{id}}}")).collect();
    let src = document(&body.join("\n\n"), "");
    let doc = pmd_parser::parse(&src).unwrap();
    let pdf = layout(&doc).unwrap().pdf(&doc).unwrap();
    let mut places = Vec::new();
    for name in [
        "(B)",
        "(a)",
        "(b)",
        "<FEFF006100E9>",
        "<FEFF007A00E9>",
        "<FEFF00E9>",
        "<FEFFD840DC00>",
        "<FEFFFB00>",
    ] {
        places.push(find_in(&pdf, &format!("{name} [")).expect(name));
    }
    assert!(places.is_sorted(), "{places:?}");
}

#[test]
fn a_pdf_has_the_form_with_its_values() {
    let src = fs::read_to_string(samples().join("form.pmd")).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    pdf_objects(&pdf);
    let typed = "/DA (/Helv 10.5 Tf 0.102 0.31 0.545 rg)";
    let square = "/DA (/ZaDb 0 Tf 0.102 0.31 0.545 rg)";
    for part in [
        " /AcroForm << /Fields [".to_string(),
        "/BaseFont /Helvetica /Encoding /WinAnsiEncoding".to_string(),
        "/Subtype /Widget /Rect [163.824 613.124 415.824 628.349] /F 4 /P ".to_string(),
        format!("/FT /Tx /T (full-name) /TU (full-name) {typed} /V (Ada Lovelace) >>"),
        // A field with no value says nothing of it.
        format!("/FT /Tx /T (organisation) /TU (organisation) {typed} >>"),
        format!("/AS /Yes /FT /Btn /T (day-1) /TU (day-1) {square} /V /Yes >>"),
        format!("/AS /Off /FT /Btn /T (day-2) /TU (day-2) {square} /V /Off >>"),
        // The choices of a name are one field with a box for each value.
        format!("/FT /Btn /Ff 32768 /T (lunch) /TU (lunch) {square} /V /vegetarian /Kids ["),
        "/MK << /CA (n) >> /AP << /N << /vegetarian ".to_string(),
    ] {
        assert!(find_in(&pdf, &part).is_some(), "{part}");
    }
    // The layout section gives the same form.
    let recorded = pmd_parser::with_layout(&src, Some(&laid.record())).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);

    // A file with no fields has no form.
    let src = fs::read_to_string(samples().join("invoice.pmd")).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    let pdf = layout(&doc).unwrap().pdf(&doc).unwrap();
    assert!(find_in(&pdf, "/AcroForm").is_none() && find_in(&pdf, "/Helvetica").is_none());
}

#[test]
fn a_pdf_says_what_its_content_is() {
    let src = fs::read_to_string(samples().join("report.pmd")).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    pdf_objects(&pdf);
    for part in [
        // The file says that it has a tree of what its content is, and
        // each page that its content is read in the order of the tree.
        " /MarkInfo << /Marked true >> /StructTreeRoot ",
        " /ViewerPreferences << /DisplayDocTitle true >>",
        " /StructParents 0 /Tabs /S",
        "<< /Type /StructTreeRoot /K ",
        "<< /S /Document /P ",
        "<< /S /H1 /P ",
        "<< /S /H2 /P ",
        "/A << /O /List /ListNumbering /Decimal >>",
        "<< /S /Lbl /P ",
        "<< /S /Table /P ",
        "/A << /O /Table /Scope /Column >>",
        // A figure says what it shows and where it is on its page.
        "<< /S /Figure /P ",
        " /Alt (Bar chart",
        " /A << /O /Layout /BBox [",
        // A link and a note hold what a reader acts on.
        "<< /S /Link /P ",
        "<< /S /Annot /P ",
        "<< /Type /OBJR /Obj ",
        "<< /S /Div /P ",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }

    // The layout section gives the same PDF.
    let record = laid.record();
    let recorded = pmd_parser::with_layout(&src, Some(&record)).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);

    // A table says which cells are joined and what its headers are of.
    let invoice = fs::read_to_string(samples().join("invoice.pmd")).unwrap();
    let invoice = pmd_parser::parse(&invoice).unwrap();
    let tables = layout(&invoice).unwrap().pdf(&invoice).unwrap();
    for part in [
        "<< /S /Caption /P ",
        "<< /S /THead /P ",
        " /A << /O /Table /Scope /Column /ColSpan 2 >>",
        " /A << /O /Table /Scope /Column /RowSpan 2 >>",
        " /A << /O /Table /Scope /Row /ColSpan 3 >>",
        " /A << /O /Table /Scope /Row /RowSpan 2 >>",
    ] {
        assert!(find_in(&tables, part).is_some(), "{part}");
    }

    // A layout section that does not say which part of the body its words
    // are of, gives the pages without the tree.
    let of_part = |line: &&str| line.starts_with("block ") || line.starts_with("marker ");
    let bare: Vec<&str> = record.lines().filter(|line| !of_part(line)).collect();
    let recorded = pmd_parser::with_layout(&src, Some(&bare.join("\n"))).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    let plain = pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap();
    pdf_objects(&plain);
    for part in ["/StructTreeRoot", "/MarkInfo", "/StructParent", "/S /P "] {
        assert!(find_in(&plain, part).is_none(), "{part}");
    }
    assert!(plain.len() < pdf.len());
}

#[test]
fn a_pdf_says_which_language_a_passage_is_in() {
    let body = "Said :span[bonjour à tous]{lang=fr} and [a :span[lien]{lang=fr}](https://example.org/), \
        :span[![chat](asset:box)]{lang=fr-CA}.\n\n| A | B |\n|:--|:--|\n| c | d | {lang=nl}";
    let src = document(body, "");
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    pdf_objects(&pdf);
    for part in [
        // The passage is an element of the paragraph, between the words
        // before it and those after it.
        "<< /S /P /P 9 0 R /Pg 5 0 R /K [0 21 0 R 2 20 0 R 5 23 0 R 7] >>",
        "<< /S /Span /P 10 0 R /Pg 5 0 R /Lang (fr) /K 1 >>",
        // One in a link is an element of the link.
        "<< /S /Link /P 10 0 R /Pg 5 0 R /K [3 22 0 R << /Type /OBJR /Obj 6 0 R >>] >>",
        "<< /S /Span /P 20 0 R /Pg 5 0 R /Lang (fr) /K 4 >>",
        // What an image says is in the language of the passage it is in.
        "<< /S /Figure /P 10 0 R /Pg 5 0 R /Lang (fr-CA) /Alt (chat) ",
        // A row of a table states the language of its cells.
        "<< /S /TR /P 16 0 R /Lang (nl) /K [18 0 R 19 0 R] >>",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }
    // The layout section gives the same PDF.
    let recorded = pmd_parser::with_layout(&src, Some(&laid.record())).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);
}

#[test]
fn a_pdf_says_the_box_of_a_list_item() {
    let src = document("- [ ] open\n- [x] done\n- plain", "");
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    pdf_objects(&pdf);
    let loose = String::from_utf8_lossy(&loose(&pdf)).into_owned();
    // The label of an item with a box says a ballot box, or one with a
    // cross in it, and holds nothing of the page. The label of another
    // item holds its marker.
    let labels: Vec<&str> = loose
        .lines()
        .filter(|line| line.starts_with("<< /S /Lbl "))
        .collect();
    assert_eq!(labels.len(), 3, "{labels:?}");
    assert!(
        labels[0].ends_with(" /ActualText <FEFF2610> >>"),
        "{labels:?}"
    );
    assert!(
        labels[1].ends_with(" /ActualText <FEFF2612> >>"),
        "{labels:?}"
    );
    assert!(labels[2].contains(" /K ") && !labels[2].contains("/ActualText"));

    // A note says the boxes of its comment the same way.
    let comment = "%PMD:comments\n::: comment {by=\"Ann\" date=2026-10-08}\n\
        - [x] seen\n- [ ] agreed\n:::\n%PMD:end\n";
    let noted = src.replace("%PMD:end\n", comment);
    let doc = pmd_parser::parse(&noted).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let notes = layout(&doc).unwrap().pdf(&doc).unwrap();
    let says = "/Contents <FEFF26120020007300650065006E000A26100020006100670072006500650064>";
    assert!(find_in(&notes, says).is_some());
    // The layout section gives the same PDF.
    let recorded = pmd_parser::with_layout(&src, Some(&laid.record())).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);
}

#[test]
fn a_pdf_has_the_comments_as_notes() {
    let src = fs::read_to_string(samples().join("report.pmd")).unwrap();
    // One more comment, about the whole document.
    let about_all = "\n::: comment {by=\"Ann\" date=2026-10-08}\nGood to go.\n:::\n%PMD:end\n";
    let src = src.replace("%PMD:end\n", about_all);
    let doc = pmd_parser::parse(&src).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let laid = layout(&doc).unwrap();
    let pdf = laid.pdf(&doc).unwrap();
    pdf_objects(&pdf);
    for part in [
        // A quoted passage is a highlight over its place.
        "/Subtype /Highlight /Rect [119.046 719.833 170.768 734.815] \
         /QuadPoints [119.046 734.815 170.768 734.815 119.046 719.833 170.768 719.833]",
        "/NM (comment-0) /Contents (Is this before or after returns?) /T (Sam Lee) /M (D:20261006)",
        // A reply goes with the note it answers.
        "/Subtype /Text /Rect [119.046 719.833 170.768 734.815] /IRT ",
        "/NM (comment-1) /Contents (After returns, as the appendix says.) /T (Jane Doe)",
        // A comment may say nothing.
        "/NM (comment-2) /Contents () /T (Sam Lee)",
        // A comment on a block, and one on the whole document.
        "/Name /Comment /C [1 0.914 0.541] /NM (comment-3) \
         /Contents (To be replaced by the audited figures in November.)",
        "/Subtype /Text /Rect [8 813.89 28 833.89] /Name /Comment /C [1 0.914 0.541] \
         /NM (comment-4) /Contents (Good to go.) /T (Ann)",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }
    for part in [
        // A note is in the tree where its comment starts: in the paragraph
        // before the passage, and its reply is with it.
        "<< /S /Annot /P 20 0 R /Pg 6 0 R /K [<< /Type /OBJR /Obj 10 0 R >> \
         << /Type /OBJR /Obj 15 0 R >>] >>",
        "<< /S /P /P 18 0 R /Pg 6 0 R /K [1 80 0 R 2 ",
        // In a cell of a table, and before the first words of a block.
        "<< /S /Annot /P 44 0 R /Pg 6 0 R /K << /Type /OBJR /Obj 11 0 R >> >>",
        " /Pg 6 0 R /K [82 0 R ",
        "<< /S /Annot /P 72 0 R /Pg 6 0 R /K << /Type /OBJR /Obj 12 0 R >> >>",
        " /Pg 6 0 R /K [85 0 R ",
        // A comment on the whole document comes after all of it.
        "<< /S /Annot /P 18 0 R /Pg 6 0 R /K << /Type /OBJR /Obj 16 0 R >> >>",
        " 79 0 R 87 0 R] >>",
    ] {
        assert!(find_in(&pdf, part).is_some(), "{part}");
    }
    // The layout section gives the same notes.
    let recorded = pmd_parser::with_layout(&src, Some(&laid.record())).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pdf(&doc).unwrap(), pdf);
}

#[test]
fn every_sample_is_written_as_a_pdf() {
    for (name, pages) in [("article", 4), ("form", 1), ("invoice", 1), ("report", 2)] {
        let src = fs::read_to_string(samples().join(format!("{name}.pmd"))).unwrap();
        let doc = pmd_parser::parse(&src).unwrap();
        let pdf = layout(&doc).unwrap().pdf(&doc).unwrap();
        pdf_objects(&pdf);
        let count = format!("/Type /Pages /Count {pages} ");
        assert!(find_in(&pdf, &count).is_some(), "{name}");
    }
}

#[test]
fn a_pdf_draws_the_shapes_of_an_image_and_refuses_what_it_cannot_draw() {
    let pdf_of = |src: &str| {
        let doc = pmd_parser::parse(src).unwrap();
        layout(&doc).unwrap().pdf(&doc)
    };
    let src = document("![box](asset:box)", "");
    let pdf = pdf_of(&src).unwrap();
    pdf_objects(&pdf);
    // The shapes keep the units of the image, which is 40 by 20 of them.
    assert!(find_in(&pdf, "/Subtype /Form /BBox [0 0 40 20] ").is_some());
    assert!(find_in(&pdf, "/XObject << /Im0 ").is_some());

    // Words in an image need a font, and no image has one.
    let words = src.replace("<rect width=\"40\" height=\"20\"/>", "<text>Forty</text>");
    let error = pdf_of(&words).unwrap_err();
    assert_eq!(error.code, "not-implemented");
    assert!(error.message.contains("asset `box`"), "{error}");
    assert!(error.message.contains("element `text`"), "{error}");
    let cut = src.replace("<rect width=\"40\" height=\"20\"/>", "<rect width=\"40\">");
    assert_eq!(pdf_of(&cut).unwrap_err().code, "bad-image");
}

#[test]
fn a_layout_section_that_is_not_the_layout_of_its_document_is_stale() {
    let src = document("One line of text.\n\nAnother.", "");
    let record = try_layout(&src).unwrap().record();
    let recorded = pmd_parser::with_layout(&src, Some(&record)).unwrap();

    // The body changes and the section stays as it was.
    let changed = recorded.replace("\nAnother.\n", "\nAnother one.\n");
    let doc = pmd_parser::parse(&changed).unwrap();
    assert_eq!(pmd_parser::check(&doc), [], "the section is well formed");
    let section = doc.layout.as_ref().unwrap();
    let error = layout(&doc).unwrap().confirm(section).unwrap_err();
    assert_eq!(error.code, "stale-layout");
    let stale = |line: &&str| line.starts_with("text ") && line.ends_with(" Another.");
    let line = changed.lines().position(|line| stale(&line)).unwrap() + 1;
    assert_eq!(error.line, line, "{error}");
    // A viewer paints what the section says, so it shows the old text.
    let painted = pmd_layout::paint(&doc).unwrap();
    assert!(texts(&painted).contains(&"Another."));
    assert!(!texts(&painted).contains(&"one."));

    // A section that stops early or goes on is stale as well.
    let doc = pmd_parser::parse(&src).unwrap();
    let laid = layout(&doc).unwrap();
    let confirm = |text: &str| laid.confirm(&pmd_parser::Raw { line: 100, text });
    assert_eq!(confirm(&record), Ok(()));
    let (short, _) = record.rsplit_once('\n').unwrap();
    assert_eq!(
        confirm(short).unwrap_err().line,
        100 + record.lines().count()
    );
    let long = format!("{record}\nrect 0 0 1 1 000000");
    assert_eq!(
        confirm(&long).unwrap_err().line,
        101 + record.lines().count()
    );

    // With no section there is nothing to paint from.
    assert_eq!(pmd_layout::paint(&doc).err().unwrap().code, "no-layout");
}

#[test]
fn a_record_says_all_that_shaping_a_word_needs() {
    // A space in a word is written with an escape.
    let layout = lay(NUMBERS, "table { number-group: \" \"; }");
    assert!(layout.record().contains(" -1\\s234\\s567.50"));
    // Code is shaped without ligatures, and the record says so.
    let record = lay("office `office`", "").record();
    let fonts: Vec<&str> = record
        .lines()
        .filter(|line| line.starts_with("font "))
        .collect();
    assert_eq!(fonts.len(), 2);
    assert!(!fonts[0].contains('='));
    assert!(fonts[1].ends_with(" liga=0 clig=0 calt=0"), "{}", fonts[1]);
    // Words on one baseline in one font are one record.
    let record = lay("one two three", "").record();
    let texts: Vec<&str> = record
        .lines()
        .filter(|line| line.starts_with("text "))
        .collect();
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].split(' ').count(), 2 + 3 * 2);
}

#[test]
fn layout_is_repeatable_down_to_the_glyph() {
    let src = article();
    let first = try_layout(&src).unwrap();
    let second = try_layout(&src).unwrap();
    assert!(first.warnings.is_empty());
    assert_eq!(first.pages.len(), 4);
    assert_eq!(first.pages, second.pages);
    assert_eq!(first.record(), second.record());
}

#[test]
fn every_page_stays_inside_the_content_area() {
    let layout = try_layout(&article()).unwrap();
    let page = layout.page;
    let bottom = page.height - page.margin_bottom;
    for run in runs(&layout) {
        assert!(
            run.x >= page.margin_left,
            "`{}` starts left of the margin",
            run.text
        );
        assert!(run.baseline > page.margin_top);
        // Only the footer, which is set in 9pt, is below the content area.
        assert!(
            run.baseline < bottom || run.size == 9_000,
            "`{}` is below the page",
            run.text
        );
    }
}

#[test]
fn ligatures_form_in_text_but_not_in_code() {
    let layout = lay("office `office`", "");
    let all = runs(&layout);
    let (text, code) = (all[0], all[1]);
    assert_eq!(
        (text.text.as_str(), code.text.as_str()),
        ("office", "office")
    );
    assert!(
        text.glyphs.len() < 6,
        "`ffi` should be one glyph, got {} glyphs",
        text.glyphs.len()
    );
    assert_eq!(code.glyphs.len(), 6);
    assert_ne!(text.face, code.face);
}

#[test]
fn features_can_be_turned_off() {
    let layout = lay("office", "p { font-feature-settings: \"liga\" 0; }");
    assert_eq!(run(&layout, "office").glyphs.len(), 6);
}

/// A font file in which `a` and `α` are glyph 1. Its one feature has three
/// other glyphs for them, 2 to 4, and the value of the feature says which. It
/// is there for one script, or for all with `DFLT`.
fn font_with_alternates(feature: &[u8; 4], script: &[u8; 4]) -> Vec<u8> {
    let (mut head, mut hhea) = (vec![0; 27], vec![0; 18]);
    (head[0], head[6], head[7], head[9]) = (1, 0x5f0f, 0x3cf5, 1000);
    (hhea[0], hhea[2], hhea[17]) = (1, 800, 1);
    let tag = |[a, b, c, d]: [u8; 4]| [[a, b], [c, d]].map(u16::from_be_bytes);
    let (script, feature) = (tag(*script), tag(*feature));
    let scripts = [1, script[0], script[1], 8, 4, 0, 0, 0xffff, 1, 0];
    let features = [1, feature[0], feature[1], 8, 0, 1, 0];
    let lookups = [1, 4, 3, 0, 1, 8, 1, 16, 1, 8, 3, 2, 3, 4, 1, 1, 1];
    let gsub = [&[1, 0, 10, 30, 44][..], &scripts, &features, &lookups].concat();
    let cmap = [
        0, 1, 3, 10, 0, 12, 12, 0, 0, 40, 0, 0, 0, 2, 0, 97, 0, 97, 0, 1, 0, 945, 0, 945, 0, 1,
    ];
    let tables: [(&[u8; 4], Vec<u16>); 6] = [
        (b"GSUB", gsub),
        (b"cmap", cmap.to_vec()),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", vec![500, 0, 0, 0, 0, 0]),
        (b"maxp", vec![0, 0x5000, 5]),
    ];
    let bytes = |words: &[u16]| -> Vec<u8> {
        let words = words.iter();
        words.flat_map(|word| word.to_be_bytes()).collect()
    };
    let (mut file, mut rest) = (bytes(&[1, 0, 6, 64, 2, 32]), Vec::new());
    for (tag, mut words) in tables {
        let place = (12 + 16 * 6 + rest.len()) as u16;
        file.extend(tag);
        file.extend(bytes(&[0, 0, 0, place, 0, 2 * words.len() as u16]));
        words.resize(words.len().next_multiple_of(2), 0);
        rest.extend(bytes(&words));
    }
    file.extend(rest);
    file
}

/// The glyphs of each word of a body. The style can name these fonts `F0`,
/// `F1` and so on, and the body is set in the first one.
fn glyphs_in(fonts: Vec<Vec<u8>>, body: &str, style: &str) -> Vec<Vec<u32>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut faces, mut assets) = (String::new(), String::new());
    for (i, mut font) in fonts.into_iter().enumerate() {
        font.resize(font.len().next_multiple_of(3), 0);
        let base64: String = font
            .chunks(3)
            .map(|bytes| {
                bytes
                    .iter()
                    .fold(0, |all, byte| all << 8 | usize::from(*byte))
            })
            .flat_map(|all| [18, 12, 6, 0].map(|place| char::from(ALPHABET[all >> place & 63])))
            .collect();
        faces += &format!(
            "@font-face {{ font-family: \"F{i}\"; src: url(asset:f{i}); font-weight: 400; font-style: normal; }}\n"
        );
        assets += &format!("%PMD:asset f{i} font/ttf base64\n{base64}\n");
    }
    let src = format!(
        "%PMD-0.1\n%PMD:meta\ntitle: Test\n%PMD:body\n{body}\n%PMD:style\n\
         {faces}body {{ font-family: \"F0\"; }}\n{style}\n{assets}%PMD:end\n"
    );
    let layout = try_layout(&src).unwrap();
    let words = runs(&layout).into_iter();
    words
        .map(|word| word.glyphs.iter().map(|glyph| glyph.id).collect())
        .collect()
}

/// The glyphs of `aaa` in a font with such a feature, if the style has these
/// settings for font features.
fn glyphs_with(feature: &[u8; 4], settings: &str) -> Vec<u32> {
    let font = font_with_alternates(feature, b"DFLT");
    let style = format!("p {{ font-feature-settings: {settings}; }}");
    glyphs_in(vec![font], "aaa", &style).remove(0)
}

#[test]
fn a_word_is_shaped_for_its_own_font_script_and_features() {
    // The feature is there for Greek in the first font, for every script in
    // the second.
    let fonts = [b"grek", b"DFLT"].map(|script| font_with_alternates(b"liga", script));
    let words = glyphs_in(
        fonts.into(),
        "aaa\n\nααα\n\n:span[ααα]{.off}\n\n\
         :span[aaa]{.second}\n\n:span[ααα]{.second}\n\n:span[aaa]{.second .off}\n\na\n\nα",
        ".off { font-feature-settings: \"liga\" 0; }\n.second { font-family: \"F1\"; }",
    );
    let first: [&[u32]; 3] = [&[1; 3], &[2; 3], &[1; 3]];
    let second: [&[u32]; 3] = [&[2; 3], &[2; 3], &[1; 3]];
    assert_eq!(words[..3], first);
    assert_eq!(words[3..6], second);
    assert_eq!(words[6..], [[1], [2]], "the first font again");
}

#[test]
fn only_the_features_that_section_6_4_names_are_on() {
    let on = [
        "rvrn", "ccmp", "locl", "rlig", "rclt", "liga", "clig", "calt", "kern", "dist", "curs",
        "abvm", "blwm", "mark", "mkmk", "ltra", "ltrm",
    ];
    for feature in on {
        let tag = feature.as_bytes().try_into().unwrap();
        assert_eq!(glyphs_with(tag, "normal"), [2, 2, 2], "{feature}");
        let off = format!("\"{feature}\" 0");
        assert_eq!(glyphs_with(tag, &off), [1, 1, 1], "{feature}");
    }
    // The last six are on in the shaping library.
    let off = [
        "rtla", "rtlm", "frac", "numr", "dnom", "ljmo", "vert", "dlig", "smcp", "rand", "trak",
        "Harf", "HARF", "Buzz", "BUZZ",
    ];
    for feature in off {
        let tag = feature.as_bytes().try_into().unwrap();
        assert_eq!(glyphs_with(tag, "normal"), [1, 1, 1], "{feature}");
        let on = format!("\"{feature}\"");
        assert_eq!(glyphs_with(tag, &on), [2, 2, 2], "{feature}");
    }
}

#[test]
fn no_glyph_is_chosen_at_random() {
    // A style can name one of them by its number, and no number stands for
    // any of them.
    assert_eq!(glyphs_with(b"rand", "\"rand\" 2"), [3, 3, 3]);
    assert_eq!(glyphs_with(b"rand", "\"rand\" 255"), [1, 1, 1]);
    assert_eq!(glyphs_with(b"rand", "\"rand\" 4294967295"), [1, 1, 1]);
}

#[test]
fn spaces_collapse_and_a_hard_break_ends_the_line() {
    let layout = lay("one   two\\\nthree", "");
    let (one, two, three) = (
        run(&layout, "one"),
        run(&layout, "two"),
        run(&layout, "three"),
    );
    assert_eq!(one.baseline, two.baseline);
    assert!(two.x > one.x);
    assert_eq!(three.x, one.x);
    // 10.5pt at line-height 1.45 is 15.225pt, which is 15225 units.
    assert_eq!(three.baseline - one.baseline, 15_225);
    // A space before the break takes no room, wherever the line is put.
    for align in ["start", "center", "end", "justify"] {
        let style = format!("p {{ text-align: {align}; }}");
        assert_eq!(
            runs(&lay("one two \\\nthree", &style)),
            runs(&lay("one two\\\nthree", &style)),
            "{align}"
        );
    }
}

#[test]
fn alignment_moves_the_line() {
    let start = lay("word", "");
    let end = lay("word", "p { text-align: end; }");
    let center = lay("word", "p { text-align: center; }");
    let (page, x) = (start.page, |layout: &Layout| run(layout, "word").x);
    let free = x(&end) - x(&start);
    assert_eq!(x(&start), page.margin_left);
    assert!(free > 0);
    assert_eq!(x(&center), page.margin_left + free.div_euclid(2));
}

#[test]
fn justified_lines_end_at_the_same_place_as_the_block() {
    let words = "wide words fill every line of this block to its end ".repeat(6);
    let plain = lay(&words, "");
    let justified = lay(&words, "p { text-align: justify; }");
    let first_line = |layout: &Layout| -> Vec<i64> {
        let all = runs(layout);
        all.iter()
            .filter(|run| run.baseline == all[0].baseline)
            .map(|run| run.x)
            .collect()
    };
    let (a, b) = (first_line(&plain), first_line(&justified));
    assert_eq!(a.len(), b.len());
    assert_eq!(a[0], b[0]);
    assert!(
        a.iter()
            .zip(&b)
            .skip(1)
            .all(|(plain, justified)| justified > plain)
    );
    // The last line is not stretched.
    assert_eq!(
        runs(&plain).last().unwrap().x,
        runs(&justified).last().unwrap().x
    );
}

#[test]
fn a_soft_hyphen_shows_only_where_the_line_breaks() {
    // A break opportunity ends a shaping unit, so the word is two runs either way.
    let unbroken = lay("extra\u{ad}ordinary", "");
    let texts: Vec<&str> = runs(&unbroken)
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert_eq!(texts, ["extra", "ordinary"]);
    assert_eq!(runs(&unbroken)[0].baseline, runs(&unbroken)[1].baseline);

    let broken = lay("extra\u{ad}ordinary", "p { width: 60pt; }");
    let texts: Vec<&str> = runs(&broken).iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, ["extra", "-", "ordinary"]);
    assert!(broken.warnings.is_empty());
}

#[test]
fn a_word_wider_than_its_block_is_reported() {
    let layout = lay("incomprehensibilities", "p { width: 40pt; }");
    assert_eq!(layout.warnings.len(), 1);
    assert_eq!(layout.warnings[0].code, "overfull-line");
}

#[test]
fn code_blocks_keep_spaces_and_expand_tabs() {
    let layout = lay("```\na\n    b\n\tc\n```", "");
    let (a, b, c) = (run(&layout, "a"), run(&layout, "b"), run(&layout, "c"));
    assert!(b.baseline > a.baseline && c.baseline > b.baseline);
    assert!(b.x > a.x);
    // A tab stop is eight columns, twice the four spaces before `b`.
    assert_eq!(c.x - a.x, 2 * (b.x - a.x));
}

#[test]
fn a_page_break_starts_a_new_page() {
    let layout = lay("one\n\n:: page-break\n\ntwo", "");
    assert_eq!(layout.pages.len(), 2);
    let (one, two) = (run(&layout, "one"), run(&layout, "two"));
    // Both are the first line of their page, so they sit at the same height.
    assert_eq!(one.baseline, two.baseline);
}

#[test]
fn a_heading_is_not_left_at_the_bottom_of_a_page() {
    // 15225 units a line, 700000 units of page: 45 lines fit. The heading would be line 45.
    let filler = "x\\\n".repeat(43) + "x";
    let layout = lay(
        &format!("{filler}\n\n## Heading\n\nbody"),
        "p, h2 { margin: 0; line-height: 15.225pt; }",
    );
    assert_eq!(layout.pages.len(), 2);
    let heading = run(&layout, "Heading");
    let first = runs(&layout)[0];
    assert!(
        heading.baseline < first.baseline + 15_225,
        "the heading moved to the top of page 2"
    );
}

#[test]
fn a_paragraph_does_not_leave_one_line_behind() {
    // 44 lines of one paragraph fill the page but for one line; the next paragraph has three lines.
    let filler = "x\\\n".repeat(43) + "x";
    let layout = lay(
        &format!("{filler}\n\na\\\nb\\\nc"),
        "p { margin: 0; line-height: 15.225pt; }",
    );
    assert_eq!(layout.pages.len(), 2);
    assert_eq!(run(&layout, "a").baseline, runs(&layout)[0].baseline);

    // With orphans and widows of one, its first line stays on page 1.
    let layout = lay(
        &format!("{filler}\n\na\\\nb\\\nc"),
        "p { margin: 0; line-height: 15.225pt; orphans: 1; widows: 1; }",
    );
    assert_eq!(run(&layout, "b").baseline, runs(&layout)[0].baseline);
    assert!(run(&layout, "a").baseline > run(&layout, "b").baseline);
}

#[test]
fn a_box_cut_by_a_page_keeps_its_background_on_both_pages() {
    let body = format!("::: note\n{}\n:::", "line\\\n".repeat(59) + "line");
    let layout = lay(&body, "");
    assert_eq!(layout.pages.len(), 2);
    let page = layout.page;
    let background = |index: usize| {
        layout.pages[index]
            .iter()
            .find_map(|item| match item {
                Item::Rect {
                    y,
                    height,
                    color: [0xee, 0xf5, 0xf2],
                    ..
                } => Some((*y, *height)),
                _ => None,
            })
            .expect("the page has the note's background")
    };
    let (first, second) = (background(0), background(1));
    assert_eq!(first.0, page.margin_top);
    assert!(first.0 + first.1 <= page.height - page.margin_bottom);
    assert_eq!(second.0, page.margin_top);
}

#[test]
fn what_the_slice_leaves_out_is_an_error_not_a_guess() {
    assert_eq!(code_of("text", "p { direction: rtl; }"), "not-implemented");
    assert_eq!(code_of("שלום", ""), "not-implemented");
    assert_eq!(code_of("مرحبا", ""), "unsupported-script");
}

#[test]
fn fonts_are_never_substituted() {
    assert_eq!(code_of("漢字", ""), "missing-glyph");
    assert_eq!(code_of("***bold italic***", ""), "no-font");
    assert_eq!(
        code_of("text", "p { font-family: \"Helvetica\"; }"),
        "no-font"
    );
    assert_eq!(
        code_of(
            "text",
            "@font-face { font-family: \"X\"; src: url(asset:nope); font-weight: 400; font-style: normal; }"
        ),
        "unknown-asset"
    );
    assert_eq!(code_of("text", "p { colour: red; }"), "bad-style");
}

#[test]
fn an_error_names_the_line_in_the_file() {
    let line_of = |src: &str, text: &str| src.lines().position(|line| line == text).unwrap() + 1;
    let src = document("fine\n\nnot 漢 fine", "");
    let error = try_layout(&src).err().unwrap();
    assert_eq!(
        (error.line, error.code),
        (line_of(&src, "not 漢 fine"), "missing-glyph")
    );

    // In a table, the error names the row.
    let src = document("| a |\n|:--|\n| b |\n| 漢 |", "");
    let error = try_layout(&src).err().unwrap();
    assert_eq!(
        (error.line, error.code),
        (line_of(&src, "| 漢 |"), "missing-glyph")
    );
}

/// Why the document cannot be laid out: each character that is refused, the
/// line of the body it is on, and the code of the error.
fn refused(body: &str, style: &str) -> Vec<(Option<char>, usize, &'static str)> {
    let src = document(body, style);
    let doc = pmd_parser::parse(&src).unwrap();
    let refusals = refusals(&doc, layout(&doc).err().expect("layout fails"));
    let line = |line: usize| line.saturating_sub(doc.body_line(0));
    let refusals = refusals.iter();
    refusals
        .map(|refusal| (refusal.ch, line(refusal.error.line), refusal.error.code))
        .collect()
}

#[test]
fn every_character_that_is_refused_is_named_once() {
    let body = "a 漢 b\nand 字\n\n# 漢 \u{e000}\n\n| 字 | مرحبا |\n|---|---|\n| ש | `\u{1b}` |\n\n- 3\u{202e} 漢\n\n```\nx 後\n```";
    let glyph = "missing-glyph";
    let script = "unsupported-script";
    assert_eq!(
        refused(body, ""),
        [
            (Some('漢'), 1, glyph),
            (Some('字'), 1, glyph),
            (Some('\u{e000}'), 4, script),
            (Some('م'), 6, script),
            (Some('ر'), 6, script),
            (Some('ح'), 6, script),
            (Some('ب'), 6, script),
            (Some('ا'), 6, script),
            (Some('ש'), 8, "not-implemented"),
            (Some('\u{1b}'), 8, glyph),
            (Some('\u{202e}'), 10, glyph),
            (Some('後'), 12, glyph),
        ]
    );
}

#[test]
fn what_else_ends_the_layout_comes_after_the_characters() {
    // An image that is not there ends it, before the second character.
    let refused_and = refused("漢\n\n![x](asset:none)\n\n字", "");
    assert_eq!(refused_and.len(), 2, "{refused_and:?}");
    assert_eq!(refused_and[0], (Some('漢'), 1, "missing-glyph"));
    assert_eq!((refused_and[1].0, refused_and[1].1), (None, 3));
    // So does a style without a font, or one that cannot be read, which is
    // no fault of a character.
    let body = "漢 ***bold italic***";
    let expected = [(Some('漢'), 1, "missing-glyph"), (None, 1, "no-font")];
    assert_eq!(refused(body, ""), expected);
    let codes = refused("漢", "p { colour: red; }");
    assert_eq!(codes.len(), 1);
    assert_eq!((codes[0].0, codes[0].2), (None, "bad-style"));
    // The first error stays when nothing is found that a character is to
    // blame for.
    let codes = refused("text", "p { direction: rtl; }");
    assert_eq!((codes[0].0, codes[0].2), (None, "not-implemented"));
}

#[test]
fn a_message_never_holds_a_character_that_cannot_be_seen() {
    for (ch, message) in [
        ('漢', "no embedded font has a glyph for `漢` (U+6F22)"),
        ('\u{1b}', "no embedded font has a glyph for U+001B"),
        ('\u{202e}', "no embedded font has a glyph for U+202E"),
        (
            'ש',
            "`ש` (U+05E9) is Hebrew, and right-to-left text is not implemented yet",
        ),
        (
            'م',
            "`م` (U+0645) is Arabic, which layout version 1 does not support",
        ),
        (
            '\u{e000}',
            "`\u{e000}` (U+E000) is for private use, which layout version 1 does not support",
        ),
        (
            '\u{378}',
            "`\u{378}` (U+0378) is no character of Unicode, which layout version 1 does not support",
        ),
    ] {
        let error = try_layout(&document(&format!("a {ch} b"), "")).err();
        assert_eq!(error.unwrap().message, message);
    }
}

fn rects(layout: &Layout) -> Vec<(i64, i64, i64, i64)> {
    let items = layout.pages.iter().flatten();
    items
        .filter_map(|item| match item {
            Item::Rect {
                x,
                y,
                width,
                height,
                ..
            } => Some((*x, *y, *width, *height)),
            _ => None,
        })
        .collect()
}

fn images(layout: &Layout) -> Vec<(i64, i64, i64, i64)> {
    let items = layout.pages.iter().flatten();
    items
        .filter_map(|item| match item {
            Item::Image {
                x,
                y,
                width,
                height,
                ..
            } => Some((*x, *y, *width, *height)),
            _ => None,
        })
        .collect()
}

fn texts(layout: &Layout) -> Vec<&str> {
    runs(layout).iter().map(|run| run.text.as_str()).collect()
}

/// The words of a page, each with the part of the body it is of.
fn parts(items: &[Item]) -> Vec<(Part, &str)> {
    let mut part = Part::None;
    let mut found = Vec::new();
    for item in items {
        match item {
            Item::Part(next) => part = *next,
            Item::Text(run) => found.push((part, run.text.as_str())),
            _ => {}
        }
    }
    found
}

#[test]
fn every_word_says_which_block_of_the_body_it_is_of() {
    let body = "# Title\n\nSome *words*\nhere.\n\n- - inner\n- second\n\n\
        | A | B |\n|:--|:--|\n| c | d |\n\n```\ncode\n```";
    let layout = lay(body, "@page { @bottom-center { content: \"foot\"; } }");
    let bullet = "\u{2022}";
    assert_eq!(
        parts(&layout.pages[0]),
        [
            (Part::Text(1), "Title"),
            (Part::Text(3), "Some"),
            (Part::Text(3), "words"),
            (Part::Text(3), "here."),
            // Two items start on one line: the outer one comes first.
            (Part::Marker(6), bullet),
            (Part::Marker(6), bullet),
            (Part::Text(6), "inner"),
            (Part::Marker(7), bullet),
            (Part::Text(7), "second"),
            (Part::Cell(9, 0), "A"),
            (Part::Cell(9, 1), "B"),
            (Part::Cell(11, 0), "c"),
            (Part::Cell(11, 1), "d"),
            (Part::Text(13), "code"),
            // A margin box is no part of the body.
            (Part::None, "foot"),
        ]
    );
    // A part is stated once, where it starts, and not for every line. Each
    // marker is stated, though two are of one line.
    let stated = |part: Part| {
        let items = layout.pages[0].iter();
        items.filter(|item| **item == Item::Part(part)).count()
    };
    assert_eq!((stated(Part::Text(3)), stated(Part::Marker(6))), (1, 2));
    let record = layout.record();
    for line in [
        "block 1",
        "block 3",
        "marker 7",
        "block 6",
        "block 9 1",
        "block 0",
    ] {
        assert_eq!(record.matches(&format!("\n{line}\n")).count(), 1, "{line}");
    }
    let stated = record.lines().filter(|line| line.starts_with("block "));
    assert_eq!(stated.count(), 10);
}

/// The words of a page, each with the language that an inline element
/// gives it.
fn languages(items: &[Item]) -> Vec<(Option<&str>, &str)> {
    let mut lang = None;
    let mut found = Vec::new();
    for item in items {
        match item {
            Item::Lang(next) => lang = next.as_deref(),
            Item::Text(run) => found.push((lang, run.text.as_str())),
            _ => {}
        }
    }
    found
}

#[test]
fn the_words_of_an_inline_element_say_its_language() {
    let body = "Said :span[bonjour à tous]{lang=fr} and :span[*ciao*]{lang=it}, then left.\n\n\
        :span[Fin]{lang=fr}\n\nNext :span[x]{lang=q}.";
    let laid = lay(body, "");
    let (fr, it) = (Some("fr"), Some("it"));
    assert_eq!(
        languages(&laid.pages[0]),
        [
            (None, "Said"),
            (fr, "bonjour"),
            (fr, "à"),
            (fr, "tous"),
            // After the element, the words are in the language of their
            // block again.
            (None, "and"),
            (it, "ciao"),
            (None, ","),
            (None, "then"),
            (None, "left."),
            (fr, "Fin"),
            (None, "Next"),
            // What is no language tag states no language.
            (None, "x"),
            (None, "."),
        ]
    );
    // A language is stated where it starts and where it ends, and the
    // layout section gives the pages as they are.
    let record = laid.record();
    let stated: Vec<&str> = record
        .lines()
        .filter(|line| line.starts_with("lang"))
        .collect();
    assert_eq!(
        stated,
        ["lang fr", "lang", "lang it", "lang", "lang fr", "lang"]
    );
    let recorded = pmd_parser::with_layout(&document(body, ""), Some(&record)).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pages, laid.pages);

    // Text with no such element states nothing.
    let plain = lay("Said *bonjour* and left.", "");
    assert!(
        !plain.pages[0]
            .iter()
            .any(|item| matches!(item, Item::Lang(_)))
    );
}

#[test]
fn a_header_row_that_is_painted_again_is_no_part_of_the_body() {
    let rows: String = (0..60).map(|i| format!("| row{i} | x |\n")).collect();
    let layout = lay(&format!("| Head | y |\n|:--|:--|\n{rows}"), "");
    assert_eq!(layout.pages.len(), 2);
    let (first, second) = (parts(&layout.pages[0]), parts(&layout.pages[1]));
    assert_eq!(
        first[..3],
        [
            (Part::Cell(1, 0), "Head"),
            (Part::Cell(1, 1), "y"),
            (Part::Cell(3, 0), "row0")
        ]
    );
    assert_eq!(second[..2], [(Part::None, "Head"), (Part::None, "y")]);
    assert!(matches!(second[2], (Part::Cell(_, 0), row) if row.starts_with("row")));
}

#[test]
fn list_items_have_markers_on_their_first_line() {
    let layout = lay("- first item\n- second", "");
    assert_eq!(
        texts(&layout),
        ["\u{2022}", "first", "item", "\u{2022}", "second"]
    );
    let all = runs(&layout);
    let (bullet, first, second) = (all[0], all[1], all[4]);
    assert_eq!(bullet.baseline, first.baseline);
    // The list's padding of 1.5em moves the items, and the marker sits in it.
    assert_eq!(first.x, layout.page.margin_left + 15_750);
    assert_eq!(second.x, first.x);
    assert!(bullet.x > layout.page.margin_left && bullet.x < first.x - 5_250);
}

#[test]
fn ordered_lists_count_from_their_start_and_nest() {
    let layout = lay("9. nine\n10. ten\n    - inner\n11. eleven", "");
    assert_eq!(
        texts(&layout),
        [
            "9.", "nine", "10.", "ten", "\u{2022}", "inner", "11.", "eleven"
        ]
    );
    let nine = run(&layout, "nine");
    assert_eq!(run(&layout, "ten").x, nine.x);
    assert_eq!(run(&layout, "inner").x, nine.x + 15_750);
    // Markers end at the same place, so the wider one starts further left.
    assert!(run(&layout, "10.").x < run(&layout, "9.").x);

    let layout = lay("1. one", "ol { list-style-type: none; }");
    assert_eq!(texts(&layout), ["one"]);
}

#[test]
fn a_list_item_holds_blocks() {
    let layout = lay("- one\n\n  two\n\n  ```\n  code\n  ```\n- three", "");
    assert_eq!(
        texts(&layout),
        ["\u{2022}", "one", "two", "code", "\u{2022}", "three"]
    );
    assert_eq!(run(&layout, "two").x, run(&layout, "one").x);
    assert!(run(&layout, "two").baseline > run(&layout, "one").baseline);
}

#[test]
fn a_list_item_that_holds_nothing_is_as_tall_as_a_line() {
    let layout = lay("- one\n-\n- three\n- four", "");
    let bullet = "\u{2022}";
    assert_eq!(
        texts(&layout),
        [bullet, "one", bullet, bullet, "three", bullet, "four"]
    );
    let all = runs(&layout);
    let baselines: Vec<i64> = [0, 2, 3, 5].iter().map(|&at| all[at].baseline).collect();
    // The marker of the empty item is on a line of its own, and the items
    // are as far from each other as the ones that hold a line of text.
    let step = baselines[3] - baselines[2];
    assert!(step > 0);
    assert_eq!(baselines[1] - baselines[0], step);
    assert_eq!(baselines[2] - baselines[1], step);
}

#[test]
fn a_list_item_with_a_box_has_the_box_where_its_marker_would_be() {
    let body = "- [ ] open\n- [x] done\n- plain\n\n1. [x] first\n2. second";
    let layout = lay(body, "");
    // A box is in place of the bullet or of the number, and is no text.
    assert_eq!(
        texts(&layout),
        ["open", "done", "\u{2022}", "plain", "first", "2.", "second"]
    );
    let (open, done, first) = (
        run(&layout, "open"),
        run(&layout, "done"),
        run(&layout, "first"),
    );
    // Four borders for each of three boxes, and a square in the two that
    // are ticked: a quarter of the side in, as in a `check` of a form.
    let all = rects(&layout);
    assert_eq!(all.len(), 3 * 4 + 2);
    let marks: Vec<_> = all.iter().filter(|rect| rect.2 == 4_200).collect();
    // The side is four fifths of 10.5pt. The box ends half an em before the
    // item's content and sits on the baseline of the item's first line.
    let x = open.x - 5_250 - 8_400;
    assert_eq!(
        marks,
        [
            &(x + 2_100, done.baseline - 8_400 + 2_100, 4_200, 4_200),
            &(x + 2_100, first.baseline - 8_400 + 2_100, 4_200, 4_200),
        ]
    );
    let top = all.iter().find(|rect| rect.2 == 8_400).unwrap();
    assert_eq!((top.0, top.1), (x, open.baseline - 8_400));

    // A box is of no part of the body, and the layout has no record of it
    // but its rectangles: what it says is in the body.
    let stated = |part: Part| {
        let items = layout.pages[0].iter();
        items.filter(|item| **item == Item::Part(part)).count()
    };
    assert_eq!((stated(Part::Marker(1)), stated(Part::Marker(3))), (0, 1));
    let record = layout.record();
    assert_eq!(record.matches("\nmarker ").count(), 2);
    assert!(!record.contains("\nfield "));
    // The section gives the same pages when it is painted.
    let src = pmd_parser::with_layout(&document(body, ""), Some(&record)).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    assert_eq!(pmd_layout::paint(&doc).unwrap().pages, layout.pages);

    // The box is a `check` in its item: the style sizes and draws it, and
    // `list-style-type` says nothing of it.
    let style = "ul { list-style-type: none; }\n\
        check { width: 6pt; border: none; background-color: #eeeeee; color: #ff0000; }";
    let styled = lay("- [x] done", style);
    assert_eq!(texts(&styled), ["done"]);
    let done = run(&styled, "done");
    let x = done.x - 5_250 - 6_000;
    assert_eq!(
        coloured(&styled),
        [
            (x, done.baseline - 6_000, 6_000, 6_000, [0xee, 0xee, 0xee]),
            (x + 1_500, done.baseline - 4_500, 3_000, 3_000, [0xff, 0, 0]),
        ]
    );
}

#[test]
fn a_box_with_nothing_beside_it_is_on_a_line_of_its_own() {
    let layout = lay("- [ ]\n- [x]\n  > quoted\n- [ ] last", "");
    assert_eq!(texts(&layout), ["quoted", "last"]);
    // The top and the bottom of each box, from its four borders.
    let borders: Vec<_> = rects(&layout)
        .into_iter()
        .filter(|rect| (rect.2, rect.3) != (4_200, 4_200))
        .collect();
    let boxes: Vec<(i64, i64)> = borders
        .chunks(4)
        .map(|sides| {
            let top = sides.iter().map(|side| side.1).min().unwrap();
            let bottom = sides.iter().map(|side| side.1 + side.3).max().unwrap();
            (top, bottom)
        })
        .collect();
    assert_eq!(boxes.len(), 3);
    assert!(boxes.iter().all(|(top, bottom)| bottom - top == 8_400));
    // The item that holds nothing is as tall as a line, so the box of the
    // next item is under its box.
    assert!(boxes[0].1 < boxes[1].0 && boxes[1].1 < boxes[2].0);
    // A box over a quote is where the first line of the item's own text
    // would be, at the top of the item.
    assert_eq!(boxes[1].1, run(&layout, "quoted").baseline);
    assert_eq!(boxes[2].1, run(&layout, "last").baseline);
}

#[test]
fn a_table_is_as_wide_as_its_columns_need() {
    let layout = lay(
        "| a | bb |\n|:--|:--|\n| ccc | d |",
        "table { border-top: 1pt solid #000; }",
    );
    assert!(layout.warnings.is_empty());
    let (a, bb, ccc, d) = (
        run(&layout, "a"),
        run(&layout, "bb"),
        run(&layout, "ccc"),
        run(&layout, "d"),
    );
    assert_eq!((a.baseline, ccc.x), (bb.baseline, a.x));
    assert_eq!(d.x, bb.x);
    assert!(ccc.baseline > a.baseline);
    // Its border is far narrower than the page's content area.
    let border = rects(&layout)[0];
    assert_eq!(border.0, layout.page.margin_left);
    assert!(border.2 < 100_000);

    // With a width of its own, the table fills it.
    let layout = lay(
        "| a | bb |\n|:--|:--|\n| ccc | d |",
        "table { width: 100%; border-top: 1pt solid #000; }",
    );
    let page = layout.page;
    assert_eq!(
        rects(&layout)[0].2,
        page.width - page.margin_left - page.margin_right
    );

    // Auto margins centre it.
    let layout = lay(
        "| a |\n|:--|\n| b |",
        "table { margin-inline-start: auto; margin-inline-end: auto; }",
    );
    assert!(run(&layout, "a").x > page.width / 2 - 20_000);
}

#[test]
fn a_column_aligns_its_cells_unless_the_style_says_otherwise() {
    let body = "| n | name |\n|--:|:-:|\n| 1 | a |\n| 1000 | abcdefgh |";
    let layout = lay(body, "");
    // Right-aligned: the short number starts further right than the long one.
    assert!(run(&layout, "1").x > run(&layout, "1000").x);
    // Centred: the short name starts inside the long one.
    assert!(run(&layout, "a").x > run(&layout, "abcdefgh").x);

    let layout = lay(body, "td { text-align: start; }");
    assert_eq!(run(&layout, "1").x, run(&layout, "1000").x);
    assert_eq!(run(&layout, "a").x, run(&layout, "abcdefgh").x);
}

#[test]
fn long_cells_wrap_and_the_row_grows() {
    let long = "many words that will not fit on one line of this table ".repeat(3);
    let layout = lay(
        &format!("| k | text |\n|:--|:--|\n| a | {long} |\n| b | short |"),
        "",
    );
    assert!(layout.warnings.is_empty());
    let (a, b) = (run(&layout, "a"), run(&layout, "b"));
    // The second row starts below all the lines of the first.
    assert!(b.baseline - a.baseline > 2 * 15_225);
    let page = layout.page;
    let right = page.width - page.margin_right;
    assert!(runs(&layout).iter().all(|run| run.x < right));

    // A word that cannot break makes the table too wide, and that is reported.
    let layout = lay(
        "| a |\n|:--|\n| incomprehensibilities |",
        "table { width: 40pt; }",
    );
    assert_eq!(layout.warnings.len(), 1);
    assert_eq!(layout.warnings[0].code, "overfull-line");
}

#[test]
fn cells_have_boxes_as_tall_as_their_row() {
    let long = "words ".repeat(40);
    let layout = lay(
        &format!("| a | b |\n|:--|:--|\n| {long} | c |"),
        "th, td { padding: 0; } td { background-color: #eeeeee; }",
    );
    let backgrounds = rects(&layout);
    assert_eq!(backgrounds.len(), 2);
    // Both cells of the body row are as tall as the wrapped one, and meet edge to edge.
    let height = backgrounds[0].3;
    assert!(height > 15_225 && height % 15_225 == 0);
    assert_eq!(backgrounds[1].3, height);
    assert_eq!(backgrounds[0].0 + backgrounds[0].2, backgrounds[1].0);
    assert_eq!(backgrounds[0].1, backgrounds[1].1);
}

#[test]
fn a_row_takes_its_id_and_classes_from_the_block_that_ends_it() {
    let layout = lay(
        "| a |\n|:--|\n| b |\n| c | {#sum .total}\n\nsee [the sum](#sum)",
        "th, td { padding: 0; } tr.total { background-color: #eeeeee; }",
    );
    let grey = |rect: &(i64, i64, i64, i64, [u8; 3])| rect.4 == [0xee; 3];
    let backgrounds: Vec<_> = coloured(&layout).into_iter().filter(grey).collect();
    assert_eq!(backgrounds.len(), 1);
    let (x, y, ..) = backgrounds[0];
    assert_eq!(x, run(&layout, "c").x);
    // The row's anchor is its top start corner, where its background starts.
    assert_eq!(anchors(&layout), [(0, x, y, "sum")]);
}

#[test]
fn a_table_cut_by_a_page_repeats_its_header() {
    let rows: String = (0..60).map(|i| format!("| row{i} | x |\n")).collect();
    let layout = lay(&format!("| Head | y |\n|:--|:--|\n{rows}"), "");
    assert_eq!(layout.pages.len(), 2);
    let on_page = |index: usize| -> Vec<&str> {
        layout.pages[index]
            .iter()
            .filter_map(|item| match item {
                Item::Text(run) => Some(run.text.as_str()),
                _ => None,
            })
            .collect()
    };
    let (first, second) = (on_page(0), on_page(1));
    assert_eq!(first[..3], ["Head", "y", "row0"]);
    assert_eq!(second[..2], ["Head", "y"]);
    // Every row appears once, and the header twice.
    let all = texts(&layout);
    assert_eq!(
        all.iter().filter(|text| text.starts_with("row")).count(),
        60
    );
    assert_eq!(all.iter().filter(|text| **text == "Head").count(), 2);
    // The header sits at the same height on both pages.
    let head = |index: usize| {
        layout.pages[index].iter().find_map(|item| match item {
            Item::Text(run) if run.text == "Head" => Some(run.baseline),
            _ => None,
        })
    };
    assert_eq!(head(0), head(1));
}

#[test]
fn an_image_has_its_own_size_unless_the_style_sets_one() {
    // 40 by 20 px is 30 by 15 pt.
    let layout = lay("![box](asset:box)", "");
    let page = layout.page;
    assert_eq!(
        images(&layout),
        [(page.margin_left, page.margin_top, 30_000, 15_000)]
    );
    assert_eq!(layout.images[0].id, "box");

    let layout = lay("![box](asset:box)", "img { width: 60pt; }");
    assert_eq!(
        (images(&layout)[0].2, images(&layout)[0].3),
        (60_000, 30_000)
    );
    let layout = lay("![box](asset:box)", "img { height: 5pt; }");
    assert_eq!(
        (images(&layout)[0].2, images(&layout)[0].3),
        (10_000, 5_000)
    );
    let layout = lay("![box](asset:box)", "img { width: 50%; height: 10pt; }");
    let content = page.width - page.margin_left - page.margin_right;
    assert_eq!(
        (images(&layout)[0].2, images(&layout)[0].3),
        (content / 2, 10_000)
    );

    // 1000 px is 750pt, wider than the page: it shrinks to fit and keeps its shape.
    let layout = lay("![wide](asset:wide)", "");
    assert_eq!(
        (images(&layout)[0].2, images(&layout)[0].3),
        (content, 45_354)
    );
}

#[test]
fn an_image_sits_on_the_baseline_and_makes_its_line_taller() {
    let layout = lay(
        "before ![box](asset:box) after\\\nnext",
        "img { height: 50pt; }",
    );
    let (before, after, next) = (
        run(&layout, "before"),
        run(&layout, "after"),
        run(&layout, "next"),
    );
    let image = images(&layout)[0];
    assert_eq!(before.baseline, after.baseline);
    assert_eq!(image.1 + image.3, before.baseline);
    assert_eq!(image.1, layout.page.margin_top);
    assert!(image.0 > before.x && after.x >= image.0 + image.2);
    // The next line is a normal line below the tall one.
    assert_eq!(next.baseline - before.baseline, 15_225);
}

#[test]
fn an_image_must_be_an_embedded_image() {
    assert_eq!(code_of("![x](asset:nope)", ""), "unknown-asset");
    assert_eq!(
        code_of("![x](https://example.com/x.png)", ""),
        "external-image"
    );
    assert_eq!(code_of("![x](asset:serif-regular)", ""), "bad-image");
}

#[test]
fn capital_letters_change_no_media_type_and_no_scheme() {
    let small = document("![x](asset:box) [y](asset:wide) text", "");
    let capital = small
        .replace("![x](asset:", "![x](ASSET:")
        .replace("[y](asset:", "[y](Asset:")
        .replace("image/svg+xml", "Image/SVG+xml")
        .replace("font/ttf", "FONT/ttf");
    assert_ne!(small, capital);
    let [small, capital] = [&small, &capital].map(|src| {
        let doc = pmd_parser::parse(src).unwrap();
        assert_eq!(pmd_parser::check(&doc), []);
        let layout = layout(&doc).unwrap();
        (layout.page_svg(0), layout.pdf(&doc).unwrap().len())
    });
    // The page keeps the target of the link as it is written.
    assert_eq!(small.0, capital.0.replace("Asset:wide", "asset:wide"));
    assert_eq!(small.1, capital.1);
}

fn page_texts(layout: &Layout, index: usize) -> Vec<&str> {
    layout.pages[index]
        .iter()
        .filter_map(|item| match item {
            Item::Text(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn margin_boxes_number_the_pages() {
    let body = "one\n\n:: page-break\n\ntwo";
    let style = "@page { @bottom-center { content: counter(page) \" / \" counter(pages); } }";
    let layout = lay(body, style);
    assert!(layout.warnings.is_empty());
    // Line breaking allows no break before a slash, so "1 /" is one piece.
    assert_eq!(page_texts(&layout, 0), ["one", "1 /", "2"]);
    assert_eq!(page_texts(&layout, 1), ["two", "2 /", "2"]);

    // The footer sits in the bottom margin, and the body has not moved.
    let page = layout.page;
    let footer = run(&layout, "1 /");
    assert!(footer.baseline > page.height - page.margin_bottom && footer.baseline < page.height);
    assert_eq!(
        run(&layout, "one").baseline,
        run(&lay(body, ""), "one").baseline
    );
    // Its line of 15.225pt is centred in the margin of 70.866pt: 27.82pt above it.
    let unmoved = run(&lay("/", "p { margin: 0; }"), "/").baseline - page.margin_top;
    let line_top = page.height - page.margin_bottom + (page.margin_bottom - 15_225) / 2;
    assert_eq!(footer.baseline, line_top + unmoved);
}

#[test]
fn margin_boxes_sit_at_the_left_the_centre_and_the_right() {
    let style = "@page { @top-left { content: \"left\"; } @top-center { content: \"centre\"; } \
                 @top-right { content: \"right\"; } @bottom-right { content: \"end\"; } }";
    let layout = lay("body", style);
    let page = layout.page;
    let (left, centre, right) = (
        run(&layout, "left"),
        run(&layout, "centre"),
        run(&layout, "right"),
    );
    assert_eq!(left.x, page.margin_left);
    assert!(centre.x > left.x && centre.x < page.width / 2);
    assert!(right.x > page.width / 2 && right.x < page.width - page.margin_right);
    assert_eq!(
        (left.baseline, centre.baseline),
        (centre.baseline, right.baseline)
    );
    assert!(left.baseline < page.margin_top);
    // The same text ends at the same place in the top margin and in the bottom one.
    let layout = lay(
        "body",
        "@page { @top-right { content: \"end\"; } @bottom-right { content: \"end\"; } }",
    );
    let ends: Vec<i64> = runs(&layout)
        .iter()
        .filter(|run| run.text == "end")
        .map(|run| run.x)
        .collect();
    assert_eq!(ends.len(), 2);
    assert_eq!(ends[0], ends[1]);
}

#[test]
fn margin_boxes_take_text_from_the_meta_section_and_their_own_style() {
    let style = "@page { @top-right { content: meta(title) \" \" counter(page, lower-roman); \
                 font-size: 8pt; font-style: italic; color: #777777; } }";
    let layout = lay("one\n\n:: page-break\n\ntwo", style);
    assert_eq!(page_texts(&layout, 1), ["two", "Test", "ii"]);
    let title = run(&layout, "Test");
    assert_eq!((title.size, title.color), (8_000, [0x77; 3]));
    assert_ne!(title.face, run(&layout, "one").face);

    assert_eq!(
        code_of("x", "@page { @top-left { content: meta(subtitle); } }"),
        "unknown-meta"
    );
    assert_eq!(
        code_of("x", "@page { @top-left { content: \"漢\"; } }"),
        "missing-glyph"
    );
}

#[test]
fn the_first_page_can_have_its_own_margin_boxes() {
    let style = "@page { @top-left { content: \"running\"; } @bottom-left { content: \"foot\"; } }\n\
                 @page :first { @top-left { content: none; } }";
    let layout = lay("one\n\n:: page-break\n\ntwo", style);
    assert_eq!(page_texts(&layout, 0), ["one", "foot"]);
    assert_eq!(page_texts(&layout, 1), ["two", "running", "foot"]);
}

#[test]
fn a_margin_box_wider_than_the_page_is_reported_once() {
    let long = "word ".repeat(40);
    let style = format!("@page {{ @top-left {{ content: \"{long}\"; }} }}");
    let layout = lay("one\n\n:: page-break\n\ntwo", &style);
    assert_eq!(layout.warnings.len(), 1);
    assert_eq!(layout.warnings[0].code, "overfull-line");
}

#[test]
fn an_inline_directive_is_an_element_of_its_own_name() {
    let style =
        "term { font-style: italic; }\nterm.big { font-size: 20pt; }\n#one { color: #ff0000; }";
    let layout = lay(
        "a :term[b :term[c]{.big}]{#one} d :term{.big} *i*\n\n::: term\ne\n:::",
        style,
    );
    let (upright, italic) = (run(&layout, "a").face, run(&layout, "i").face);
    let face = |text: &str| run(&layout, text).face;
    assert_eq!(
        [face("b"), face("c"), face("d"), face("e")],
        [italic, italic, upright, italic]
    );
    let size = |text: &str| run(&layout, text).size;
    assert_eq!([size("b"), size("c"), size("d")], [10_500, 20_000, 10_500]);
    assert_eq!(run(&layout, "b").color, run(&layout, "c").color);
    assert_ne!(run(&layout, "a").color, run(&layout, "b").color);
    // An inline directive with no content adds nothing to the line.
    assert_eq!(texts(&layout), ["a", "b", "c", "d", "i", "e"]);
}

#[test]
fn a_directive_may_not_take_the_name_of_an_element() {
    assert_eq!(code_of("a :em[b]", ""), "reserved-name");
    assert_eq!(code_of("::: tr\na\n:::", ""), "reserved-name");
    assert_eq!(code_of(":: caption", ""), "reserved-name");
    assert_eq!(code_of("a :table[b]", ""), "reserved-name");
    // A `table` directive is the table itself, and must hold one.
    assert_eq!(code_of("::: table\na\n:::", ""), "bad-table");
}

/// A page 200pt square with room for eight lines of 20pt, and no space between blocks.
const SMALL_PAGE: &str = "@page { size: 200pt 200pt; margin: 20pt; }\n\
    body { line-height: 20pt; }\np, h1 { margin: 0; font-size: 10pt; }";

fn anchors(layout: &Layout) -> Vec<(usize, i64, i64, &str)> {
    let mut found = Vec::new();
    for (index, items) in layout.pages.iter().enumerate() {
        for item in items {
            if let Item::Anchor { x, y, id } = item {
                found.push((index, *x, *y, id.as_str()));
            }
        }
    }
    found
}

#[test]
fn pages_are_labelled_in_decimal_from_one_unless_a_block_says_otherwise() {
    let footer = "@page { @bottom-left { content: counter(page) \"|\" counter(pages) \"|\" counter(page, decimal); } }";
    let plain = lay("a\n\n:: page-break\n\nb", footer);
    assert_eq!(plain.labels, ["1", "2"]);

    let body = "::: front\na\n\n:: page-break\n\nb\n:::\n\n::: main\nc\n\n:: page-break\n\nd\n\n:: page-break\n\ne\n:::";
    let style = format!(
        "{footer}\n.x {{ color: #000; }}\nfront {{ page-label: lower-roman; }}\nmain {{ break-before: page; page-label: decimal 5; }}"
    );
    let layout = lay(body, &style);
    assert_eq!(layout.labels, ["i", "ii", "5", "6", "7"]);
    // A counter with no style is written as the label is, and `pages` is the
    // last number of the run the page is in.
    let page = |index: usize| page_texts(&layout, index).concat();
    assert_eq!(page(0), "ai|ii|1");
    assert_eq!(page(1), "bii|ii|2");
    assert_eq!(page(2), "c5|7|5");
    assert_eq!(page(4), "e7|7|7");
    assert!(layout.record().contains("\npage 595276 841890 ii\n"));
}

#[test]
fn a_label_takes_effect_on_the_page_where_its_block_starts() {
    // The block starts in the middle of the first page, so that page is the first of the run.
    let layout = lay(
        "a\n\n::: main\nb\n\n:: page-break\n\nc\n:::",
        "main { page-label: upper-roman 9; }",
    );
    assert_eq!(layout.labels, ["IX", "X"]);
    // Of two blocks that start on one page, the later one decides.
    let layout = lay(
        "::: main\na\n:::\n\n::: back\nb\n:::",
        "main { page-label: upper-roman 9; }\nback { page-label: decimal 3; }",
    );
    assert_eq!(layout.labels, ["3"]);
}

#[test]
fn every_id_has_a_place_on_a_page() {
    let body = "# One {#one}\n\ntext :span[here]{#here}\n\n::: note {#note}\ninside\n:::\n\n:: page-break\n\n| a |\n|--|\n| :span{#cell} b |";
    let layout = lay(
        body,
        "note { margin-inline-start: 10pt; padding: 5pt; border: 1pt solid #000; }",
    );
    let found = anchors(&layout);
    let ids: Vec<(usize, &str)> = found.iter().map(|(page, _, _, id)| (*page, *id)).collect();
    assert_eq!(ids, [(0, "one"), (0, "here"), (0, "note"), (1, "cell")]);

    let page = layout.page;
    let place = |id: &str| found.iter().find(|found| found.3 == id).unwrap();
    // A block's place is the top corner of its box, at its border.
    assert_eq!(
        (place("one").1, place("one").2),
        (page.margin_left, page.margin_top)
    );
    let border = rects(&layout)
        .into_iter()
        .map(|(x, y, _, _)| (x, y))
        .min()
        .unwrap();
    assert_eq!((place("note").1, place("note").2), border);
    assert_eq!(place("note").1, page.margin_left + 10_000);
    // An inline element's place is the start of its block's text and the top of its line.
    assert_eq!(place("here").1, page.margin_left);
    let here = run(&layout, "here");
    assert!(place("here").2 < here.baseline && here.baseline - place("here").2 < 20_000);
    assert!(layout.record().contains(&format!(
        "anchor {} {} one\n",
        page.margin_left, page.margin_top
    )));
}

#[test]
fn an_inline_id_is_on_the_line_where_its_element_starts() {
    let style = format!("{SMALL_PAGE}\nnarrow {{ width: 40pt; }}");
    // Each word takes a line of the narrow block.
    let layout = lay(
        "::: narrow\naaaa bbbb :span[cccc dddd]{#c} :span{#end}\n:::",
        &style,
    );
    let found = anchors(&layout);
    let line_of = |text: &str| (run(&layout, text).baseline - layout.page.margin_top) / 20_000;
    let line_at = |id: &str| {
        let place = found.iter().find(|found| found.3 == id).unwrap();
        (place.2 - layout.page.margin_top) / 20_000
    };
    assert_eq!(line_of("cccc"), 2);
    assert_eq!(line_at("c"), 2);
    // An element with nothing after it is on the last line.
    assert_eq!(line_at("end"), 3);

    // A block that holds nothing but an id still has a place.
    let layout = lay("a\n\n:span{#alone}\n\nb", SMALL_PAGE);
    assert_eq!(anchors(&layout).len(), 1);
    assert_eq!(line_of_run(&layout, "b"), 1);
}

fn line_of_run(layout: &Layout, text: &str) -> i64 {
    (run(layout, text).baseline - layout.page.margin_top) / 20_000
}

#[test]
fn a_page_reference_shows_the_label_of_the_page_its_target_is_on() {
    let body = "see :page{of=two} and :page{of=word} and :page{of=one}\n\n# One {#one}\n\n:: page-break\n\n::: part {#two}\n# Two\n\na :span[word]{#word}\n:::";
    let style = "part { page-label: lower-roman 3; }\npage { font-weight: bold; }";
    let layout = lay(body, style);
    assert_eq!(layout.labels, ["1", "iii"]);
    assert_eq!(
        page_texts(&layout, 0),
        ["see", "iii", "and", "iii", "and", "1", "One"]
    );
    // A reference is an element named `page`, so the style can reach it.
    assert_ne!(run(&layout, "iii").face, run(&layout, "see").face);
    assert!(layout.warnings.is_empty());
}

#[test]
fn a_reference_that_moves_its_target_is_laid_out_again() {
    // The first page has room for eight lines. With the label in place of the
    // `0` that the first pass shows, the reference takes a second line, which
    // moves the target from page 100 to page 101.
    let filler = "x\n\n".repeat(6);
    let body = format!("::: narrow\na :page{{of=t}}\n:::\n\n{filler}# T {{#t}}");
    let style =
        format!("{SMALL_PAGE}\nbody {{ page-label: decimal 100; }}\nnarrow {{ width: 20pt; }}");
    let once = lay(&body.replace(":page{of=t}", "0"), &style);
    assert_eq!(once.labels, ["100"]);
    let layout = lay(&body, &style);
    assert_eq!(layout.labels, ["100", "101"]);
    assert_eq!(page_texts(&layout, 0)[..2], ["a", "101"]);
    assert_eq!(anchors(&layout)[0].0, 1);
}

#[test]
fn references_that_never_settle_are_an_error() {
    // On page viii the label is too wide for its line, and on page ix it is
    // not, so each pass moves the target to the other page.
    let filler = "x\n\n".repeat(6);
    let body = format!("::: narrow\na :page{{of=t}}\n:::\n\n{filler}# T {{#t}}");
    let style =
        format!("{SMALL_PAGE}\nbody {{ page-label: lower-roman 8; }}\nnarrow {{ width: 20pt; }}");
    let fits = |label: &str| {
        lay(&body.replace(":page{of=t}", label), &style)
            .labels
            .len()
    };
    assert_eq!((fits("0"), fits("ix"), fits("viii")), (1, 1, 2));
    assert_eq!(code_of(&body, &style), "unstable-reference");
}

#[test]
fn a_page_reference_must_name_an_id_and_hold_nothing() {
    assert_eq!(code_of("a :page{of=nowhere}", ""), "unknown-id");
    assert_eq!(code_of("a :page[b]{of=a}\n\n# A {#a}", ""), "bad-directive");
    assert_eq!(code_of("a :page{to=a}\n\n# A {#a}", ""), "bad-directive");
    let error = try_layout(&document("a\n\nb :page{of=nowhere}", ""))
        .err()
        .unwrap();
    assert_eq!(error.line, 7);
}

const TABLE: &str = "| Head | y |\n|:--|:--|\n| one | two |";

#[test]
fn a_table_directive_gives_the_table_its_id_and_classes() {
    let bare = lay(&format!("before\n\n{TABLE}\n\nafter"), "");
    let wrapped = lay(&format!("before\n\n::: table\n{TABLE}\n:::\n\nafter"), "");
    assert_eq!(runs(&bare), runs(&wrapped));
    assert_eq!(rects(&bare), rects(&wrapped));

    let body = format!("before\n\n::: table {{#t .wide}}\n{TABLE}\n:::");
    let style = "table { border: 1pt solid #000; } table.wide { width: 100%; }";
    let layout = lay(&body, style);
    let before = run(&layout, "before");
    let borders = rects(&layout);
    let top = borders.iter().map(|rect| rect.1).min().unwrap();
    let left = borders.iter().map(|rect| rect.0).min().unwrap();
    let right = borders.iter().map(|rect| rect.0 + rect.2).max().unwrap();
    // The width is that of the columns, and the borders are outside it.
    assert_eq!(
        (left, right - left),
        (before.x, 595_276 - 2 * before.x + 2_000)
    );
    assert_eq!(anchors(&layout), [(0, left, top, "t")]);
}

#[test]
fn a_column_line_gives_its_cells_classes_an_alignment_and_a_role() {
    let columns =
        ":: column {.label}\n:: column {type=number decimals=2 .amount}\n:: column {type=number}";
    let rows =
        "| Item | Net | Count |\n|--|--|:--|\n| wide label | 1.50 | 7 |\n| x | 1234.50 | 8 |";
    let style = "th, td { padding: 0; } td.amount { color: #ff0000; } .label { color: #0000ff; }";
    let layout = lay(
        &format!("::: table {{header-columns=1}}\n{columns}\n{rows}\n:::"),
        style,
    );
    // Numbers end where their column does: both have their last zero in one
    // place. The header above them is at the end too.
    let last = |text: &str| {
        let run = run(&layout, text);
        run.x + run.glyphs.last().unwrap().x
    };
    // Glyph positions are rounded one by one, so the two may be a unit apart.
    assert!((last("1.50") - last("1234.50")).abs() <= 1);
    assert!(run(&layout, "1.50").x > run(&layout, "1234.50").x);
    assert!(run(&layout, "Net").x > run(&layout, "1234.50").x);
    // The delimiter row's alignment still wins.
    assert_eq!(run(&layout, "7").x, run(&layout, "Count").x);
    assert_eq!(run(&layout, "x").x, run(&layout, "Item").x);

    // A cell has its column's classes, in a header row too.
    assert_eq!(run(&layout, "1.50").color, [0xff, 0, 0]);
    assert_eq!(run(&layout, "Net").color, [0, 0, 0]);
    assert_eq!(run(&layout, "x").color, [0, 0, 0xff]);
    assert_eq!(run(&layout, "Item").color, [0, 0, 0xff]);
    // The first column holds headers, so its cells are set as the header row is.
    assert_eq!(run(&layout, "x").face, run(&layout, "Item").face);
    assert_ne!(run(&layout, "x").face, run(&layout, "1.50").face);
}

const NUMBERS: &str = "::: table\n:: column\n:: column {type=number decimals=2}\n\
    :: column {type=number .plain}\n| Item | Net | Count |\n|--|--|--|\n\
    | a | -1234567.50 | 12345 |\n| 1234.5 | 0.25 | 999 |\n:::";

#[test]
fn a_number_is_shown_with_the_marks_of_its_cell() {
    let style = "table { number-decimal: \",\"; number-group: \".\"; number-minus: \"- \"; }\n\
        .plain { number-group: none; }";
    let layout = lay(NUMBERS, style);
    let shown = texts(&layout);
    for text in ["- 1.234.567,50", "0,25", "12345", "999"] {
        assert!(shown.contains(&text), "{text} in {shown:?}");
    }
    // Only a number in a column of numbers is changed.
    assert!(shown.contains(&"1234.5"));
    // The numbers still end in one place.
    let last = |text: &str| {
        let run = run(&layout, text);
        run.x + run.glyphs.last().unwrap().x
    };
    assert!((last("- 1.234.567,50") - last("0,25")).abs() <= 1);

    // Without the properties a number is shown as it is written.
    let layout = lay(NUMBERS, "");
    assert!(texts(&layout).contains(&"-1234567.50"));

    // A number is never broken, whatever its marks.
    let style = "table { width: 20pt; number-group: \" \"; } th, td { padding: 0; }";
    let layout = lay(NUMBERS, style);
    assert!(texts(&layout).contains(&"-1 234 567.50"));
}

#[test]
fn a_quote_in_a_number_marks_the_number_as_it_is_shown() {
    let style = "table { number-group: \",\"; }";
    let place = |quote: &str| {
        let note = format!(":: comment {{at=5 quote=\"{quote}\" by=A}}");
        commented(NUMBERS, style, &note).map(|layout| {
            let found = comments(&layout);
            assert_eq!(found.len(), 1, "{quote}");
            (found[0].1, found[0].3, run(&layout, "-1,234,567.50").x)
        })
    };
    // Any part of the number as it is written stands for all of it.
    let (x, width, run_x) = place("-1234567.50").unwrap();
    assert_eq!(x, run_x);
    assert_eq!(place("4567").unwrap(), (x, width, run_x));
    // A part of a number that is shown as written is marked alone.
    let (whole, whole_width, _) = place("999").unwrap();
    let (part, part_width, _) = place("99").unwrap();
    assert!(part == whole && part_width < whole_width);
    // What is only shown is not text of the body.
    assert_eq!(place("1,234").unwrap_err().code, "bad-comment");
}

/// The grey boxes of a layout, in the order they are painted.
fn grey(layout: &Layout) -> Vec<(i64, i64, i64, i64)> {
    let all = coloured(layout).into_iter();
    let grey = all.filter(|rect| rect.4 == [0xee; 3]);
    grey.map(|(x, y, width, height, _)| (x, y, width, height))
        .collect()
}

const CELLS: &str = "th, td { padding: 0; } td { background-color: #eeeeee; }";

#[test]
fn a_cell_of_several_columns_is_as_wide_as_all_of_them() {
    let plain = lay(
        "::: table\n| aa | b | c |\n|--|--|--|\n| x | y | z |\n:::",
        CELLS,
    );
    let rows = "| wide wide wide wide | < | zz |\n| x | y | z |";
    let joined = lay(
        &format!("::: table\n| aa | b | c |\n|--|--|--|\n{rows}\n:::"),
        CELLS,
    );
    assert!(!texts(&joined).contains(&"<"), "the place holds no text");

    let [wide, zz, x, y, _] = grey(&joined)[..] else {
        panic!("four cells and a wide one");
    };
    assert_eq!((wide.0, wide.2), (x.0, x.2 + y.2));
    assert_eq!(zz.0, wide.0 + wide.2);
    assert_eq!(zz.3, wide.3);
    // What the wide cell needs beyond its two columns is shared equally by them.
    let before = grey(&plain);
    let grown = (x.2 - before[0].2, y.2 - before[1].2);
    assert!(
        grown.1 > 0 && (0..=1).contains(&(grown.0 - grown.1)),
        "{grown:?}"
    );

    // A wide cell that fits its columns changes nothing.
    let rows = "| wide wide wide wide | y | z |\n| w | < | < |";
    let fits = lay(
        &format!("::: table\n| aa | b | c |\n|--|--|--|\n{rows}\n:::"),
        CELLS,
    );
    let [first, y, z, w] = grey(&fits)[..] else {
        panic!("three cells and a wide one");
    };
    assert_eq!((w.0, w.2), (first.0, first.2 + y.2 + z.2));
}

#[test]
fn a_cell_of_several_rows_is_as_tall_as_all_of_them() {
    let table = "| a | b |\n|--|--|\n| tall | one |\n| ^ | two |\n| x | y |\n:::";
    let layout = lay(&format!("::: table\n{table}"), CELLS);
    // A cell is painted with the last of its rows.
    let [one, tall, two, x, _] = grey(&layout)[..] else {
        panic!("five cells");
    };
    assert_eq!((tall.1, tall.3), (one.1, one.3 + two.3));
    assert_eq!(tall.0 + tall.2, one.0);
    assert_eq!(two.1, one.1 + one.3);
    assert_eq!(x.1, two.1 + two.3);
    assert_eq!(one.3, two.3);
    // Its text starts at the top of the first of them.
    assert_eq!(run(&layout, "tall").baseline, run(&layout, "one").baseline);

    // If the cell needs more than its rows have, the last of them grows.
    let style = format!("{CELLS} th {{ font-size: 40pt; }}");
    let layout = lay(&format!("::: table {{header-columns=1}}\n{table}"), &style);
    let [one, two, _] = grey(&layout)[..] else {
        panic!("three cells that are not headers");
    };
    assert!(two.3 > one.3);
    assert!(one.3 + two.3 >= 40_000);
    let baseline = run(&layout, "tall").baseline;
    assert!(one.1 < baseline && baseline < two.1 + two.3);
}

#[test]
fn no_page_is_cut_inside_a_cell_of_several_rows() {
    let pairs: String = (0..40)
        .map(|i| format!("| pair{i} | a{i} |\n| ^ | b{i} |\n"))
        .collect();
    // With or without the row that comes first, some page would end between
    // the two rows of a pair.
    for first in ["", "| single | row |\n"] {
        let layout = lay(
            &format!("::: table\n| Head | y |\n|--|--|\n{first}{pairs}:::"),
            "",
        );
        assert!(layout.pages.len() >= 2);
        for index in 0..layout.pages.len() {
            let texts = page_texts(&layout, index);
            let count = |start: &str| texts.iter().filter(|text| text.starts_with(start)).count();
            assert_eq!(count("a"), count("b"), "page {index}");
            assert_eq!(count("a"), count("pair"), "page {index}");
            assert_eq!(count("Head"), 1, "page {index}");
        }
    }
}

#[test]
fn places_that_join_no_cell_are_an_error() {
    let table = |rows: &str| format!("::: table\n| a | b |\n|--|--|\n{rows}\n:::");
    assert_eq!(code_of(&table("| < | c |"), ""), "bad-table");
    assert_eq!(code_of(&table("| c | ^ |"), ""), "bad-table");
    assert_eq!(code_of(&table("| c | < |\n| ^ | d |"), ""), "bad-table");
    // With no directive around the table, the cells hold text.
    let layout = lay("| a | b |\n|--|--|\n| < | ^ |", "");
    assert!(texts(&layout).contains(&"<") && texts(&layout).contains(&"^"));
}

#[test]
fn a_caption_is_as_wide_as_its_table_and_stays_with_it() {
    let words = "caption ".repeat(12);
    let style = "table { border: 1pt solid #000; margin-inline-start: 30pt; }\n\
        caption { margin: 5pt 0; background-color: #eeeeee; }";
    let above = lay(&format!("::: table {{#t}}\n{words}\n\n{TABLE}\n:::"), style);
    let below = lay(&format!("::: table {{#t}}\n{TABLE}\n\n{words}\n:::"), style);

    let grey = |rect: &(i64, i64, i64, i64, [u8; 3])| rect.4 == [0xee; 3];
    let boxes = |layout: &Layout| -> (i64, i64, i64, i64) {
        let borders: Vec<_> = coloured(layout).into_iter().filter(|r| !grey(r)).collect();
        let left = borders.iter().map(|r| r.0).min().unwrap();
        let top = borders.iter().map(|r| r.1).min().unwrap();
        let right = borders.iter().map(|r| r.0 + r.2).max().unwrap();
        let bottom = borders.iter().map(|r| r.1 + r.3).max().unwrap();
        (left, top, right - left, bottom - top)
    };
    for layout in [&above, &below] {
        let (x, _, width, _) = boxes(layout);
        let caption: Vec<_> = coloured(layout).into_iter().filter(grey).collect();
        // The caption starts where the table's border box does and is as wide,
        // so its text takes several lines.
        assert_eq!((caption[0].0, caption[0].2), (x, width));
        assert!(caption[0].3 > 2 * 15_225);
    }
    // Five points lie between the two, and the id is at the top of both.
    let (x, top, _, height) = boxes(&above);
    let caption = coloured(&above).into_iter().find(grey).unwrap();
    assert_eq!(caption.1 + caption.3 + 5_000, top);
    assert_eq!(anchors(&above), [(0, x, caption.1, "t")]);
    let (x, top, _, _) = boxes(&below);
    let caption = coloured(&below).into_iter().find(grey).unwrap();
    assert_eq!(top + height + 5_000, caption.1);
    assert_eq!(anchors(&below), [(0, x, top, "t")]);
}

#[test]
fn no_page_is_cut_between_a_table_and_its_caption() {
    // Seven lines, then a caption of one line and a table of two rows: the
    // caption would fit on the first page, and goes to the second.
    let filler = "line\\\n".repeat(6) + "line";
    let style = format!("{SMALL_PAGE}\ntd, th {{ padding: 0; }} table, caption {{ margin: 0; }}");
    let table = "| a |\n|--|\n| b |";
    let above = lay(
        &format!("{filler}\n\n::: table\nCaption\n\n{table}\n:::"),
        &style,
    );
    assert_eq!(page_texts(&above, 1), ["Caption", "a", "b"]);
    // Six lines and the two rows fill the first page, and the caption would
    // be alone on the second.
    let filler = "line\\\n".repeat(5) + "line";
    let below = lay(
        &format!("{filler}\n\n::: table\n{table}\n\nCaption\n:::"),
        &style,
    );
    assert_eq!(below.pages.len(), 2);
    assert_eq!(page_texts(&below, 1), ["a", "b", "Caption"]);
}

#[test]
fn every_header_row_is_repeated_and_none_is_cut_from_the_next() {
    let rows = "| x | y |\n".repeat(12);
    let body = format!("| Group | Group |\n| one | two |\n|--|--|\n{rows}");
    let style = format!("{SMALL_PAGE}\ntd, th {{ padding: 0; border: none; }}");
    let layout = lay(&body, &style);
    assert!(layout.pages.len() > 1);
    for page in 0..layout.pages.len() {
        let texts = page_texts(&layout, page);
        assert_eq!(texts[..5], ["Group", "Group", "one", "two", "x"]);
    }
    // The second header row is below the first by the same step on every page.
    let baselines = |text: &str| -> Vec<i64> {
        let found = runs(&layout).into_iter().filter(|run| run.text == text);
        found.map(|run| run.baseline).collect()
    };
    let (groups, ones) = (baselines("Group"), baselines("one"));
    assert_eq!(groups.len(), 2 * layout.pages.len());
    for (page, one) in ones.iter().enumerate() {
        assert_eq!(one - groups[2 * page], ones[0] - groups[0]);
    }
}

#[test]
fn a_repeated_table_header_keeps_its_id_in_one_place() {
    let rows = "| x |\n".repeat(12);
    let body = format!("| :span[head]{{#head}} |\n|--|\n{rows}\nsee :page{{of=head}}");
    let style = format!("{SMALL_PAGE}\ntd, th {{ padding: 0; border: none; }}");
    let layout = lay(&body, &style);
    assert!(layout.pages.len() > 1);
    assert_eq!(
        texts(&layout)
            .iter()
            .filter(|text| **text == "head")
            .count(),
        layout.pages.len()
    );
    assert_eq!(anchors(&layout).len(), 1);
    assert_eq!(anchors(&layout)[0].0, 0);
}

/// A test document with a form section holding `form`.
fn filled(body: &str, style: &str, form: &str) -> Layout {
    let src = document(body, style);
    let src = src
        .strip_suffix("%PMD:end\n")
        .expect("the document ends with the end marker");
    try_layout(&format!("{src}%PMD:form\n{form}%PMD:end\n")).expect("the form lays out")
}

/// The box of a field, then its name and the value it stands for.
type FieldBox<'a> = (i64, i64, i64, i64, &'a str, Option<&'a str>);

/// Every field of the layout, in order.
fn fields(layout: &Layout) -> Vec<FieldBox<'_>> {
    let items = layout.pages.iter().flatten();
    items
        .filter_map(|item| match item {
            Item::Field {
                x,
                y,
                width,
                height,
                name,
                value,
                ..
            } => Some((*x, *y, *width, *height, name.as_str(), value.as_deref())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_field_is_a_box_on_its_line() {
    let layout = lay("Name: :field{name=full-name} end", "");
    let page = layout.page;
    let name = run(&layout, "Name:");
    let &[(x, y, width, height, field, value)] = fields(&layout).as_slice() else {
        panic!("one field");
    };
    assert_eq!((field, value), ("full-name", None));
    // Twelve ems of 10.5pt wide, and as tall as a line of 1.45 times 10.5pt.
    assert_eq!((width, height), (126_000, 15_225));
    assert_eq!(y, page.margin_top);
    assert!(x > name.x && run(&layout, "end").x > x + width);
    assert_eq!(run(&layout, "end").baseline, name.baseline);
    // The default style draws a line under it.
    assert_eq!(rects(&layout), [(x, y + height - 500, width, 500)]);
    assert!(
        layout
            .record()
            .contains(&format!("field {x} {y} 126000 15225 full-name\n"))
    );
}

#[test]
fn a_field_has_the_font_of_what_is_typed_into_it() {
    let style = "field { font-size: 9pt; color: #1a4f8b; }\ncheck { color: #cc0000; }";
    let layout = lay("Name: :field{name=who} and :check{name=ok} yes", style);
    let items = layout.pages.iter().flatten();
    let fonts: Vec<_> = items
        .filter_map(|item| match item {
            Item::Field {
                face, size, color, ..
            } => Some((*face, *size, *color)),
            _ => None,
        })
        .collect();
    let face = run(&layout, "Name:").face;
    assert_eq!(
        fonts,
        [
            (face, 9000, [0x1a, 0x4f, 0x8b]),
            (face, 10_500, [0xcc, 0, 0])
        ]
    );

    // The font is in force where the record of the field stands, though the
    // field shows no text.
    let record = layout.record();
    let lines: Vec<&str> = record.lines().collect();
    let before = |name: &str| {
        let field = |line: &&str| line.starts_with("field ") && line.ends_with(name);
        lines[lines.iter().position(field).expect("a field") - 1]
    };
    assert_eq!(before("who"), format!("font {face} 9000 1a4f8b"));
    assert_eq!(before("ok"), format!("font {face} 10500 cc0000"));
    // One for each of the two fields, and one for the words before, between
    // and after them.
    assert_eq!(record.matches("\nfont ").count(), 5);
}

#[test]
fn filling_a_form_moves_nothing() {
    let body = "Name: :field{name=who} and :check{name=ok} yes\n\n:choice{name=size value=s} S :choice{name=size value=l} L\n\nafter";
    let blank = lay(body, "");
    let done = filled(body, "", "who: Ada Lovelace\nok: yes\nsize: l\n");
    assert!(done.warnings.is_empty());
    assert_eq!(fields(&blank), fields(&done));
    for run in runs(&blank) {
        assert!(runs(&done).contains(&run), "`{}` moved", run.text);
    }
    assert_eq!(rects(&done).len(), rects(&blank).len() + 2);

    // The value starts where the field does, on the baseline of the line.
    let (x, ..) = fields(&done)[0];
    let value = run(&done, "Ada");
    assert_eq!((value.x, value.baseline), (x, run(&done, "Name:").baseline));
    assert_eq!(
        texts(&done)
            .iter()
            .filter(|text| **text == "Lovelace")
            .count(),
        1
    );
}

#[test]
fn a_check_and_a_choice_are_squares_on_the_baseline() {
    let body =
        ":check{name=a} a :check{name=b} b :choice{name=c value=x} x :choice{name=c value=y} y";
    let layout = filled(body, "", "a: yes\nb: no\nc: y\n");
    let baseline = run(&layout, "a").baseline;
    let boxes = fields(&layout);
    assert_eq!(boxes.len(), 4);
    for (_, y, width, height, _, _) in &boxes {
        // Four fifths of 10.5pt.
        assert_eq!((*width, *height), (8_400, 8_400));
        assert_eq!(y + height, baseline);
    }
    assert_eq!(boxes[2].5, Some("x"));
    assert_eq!(boxes[3].5, Some("y"));
    // A box that is ticked or chosen holds a square, a quarter of its side in.
    let marks: Vec<_> = rects(&layout)
        .into_iter()
        .filter(|(_, _, width, height)| (*width, *height) == (4_200, 4_200))
        .collect();
    let inside = |index: usize| (boxes[index].0 + 2_100, boxes[index].1 + 2_100, 4_200, 4_200);
    assert_eq!(marks, [inside(0), inside(3)]);
    // Each box has four borders.
    assert_eq!(rects(&layout).len(), 4 * 4 + 2);
}

#[test]
fn a_choice_with_a_tab_in_its_value_can_be_recorded() {
    let src = document(":choice{name=size value=\"extra\tlarge\"} XL", "");
    let record = try_layout(&src).unwrap().record();
    assert!(record.contains(" size extra\tlarge\n"), "{record}");
    let recorded = pmd_parser::with_layout(&src, Some(&record)).unwrap();
    let doc = pmd_parser::parse(&recorded).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
}

#[test]
fn the_style_sizes_and_draws_a_field() {
    let style = "field { width: 50%; border: none; background-color: #eeeeee; padding-inline-start: 4pt; }\n\
        .short { width: 30pt; }\ncheck { width: 20pt; }\nfield.tall { line-height: 40pt; }";
    let body =
        ":field{name=a}\n\n:field{name=b .short} :check{name=c}\n\nx :field{name=d .tall} y\n\nz";
    let layout = filled(body, style, "a: Ada\n");
    let page = layout.page;
    let content = page.width - page.margin_left - page.margin_right;
    let boxes = fields(&layout);
    assert_eq!(boxes[0].2, content / 2);
    assert_eq!(boxes[1].2, 30_000);
    assert_eq!((boxes[2].2, boxes[2].3), (20_000, 20_000));
    // The value starts after the padding.
    assert_eq!(run(&layout, "Ada").x, boxes[0].0 + 4_000);
    // The background fills the box.
    assert!(rects(&layout).contains(&(boxes[0].0, boxes[0].1, boxes[0].2, boxes[0].3)));
    // A field taller than its line makes the line as tall as it needs.
    assert_eq!(boxes[3].3, 40_000);
    let (x, z) = (run(&layout, "x"), run(&layout, "z"));
    assert!(boxes[3].1 < x.baseline && boxes[3].1 + 40_000 > x.baseline);
    let plain = filled(&body.replace(" .tall", ""), style, "a: Ada\n");
    assert_eq!(z.baseline - run(&plain, "z").baseline, 40_000 - 15_225);
    assert!(z.baseline > boxes[3].1 + 40_000);
}

#[test]
fn a_field_is_never_wider_than_its_block() {
    let layout = lay("::: narrow\n:field{name=a}\n:::", "narrow { width: 50pt; }");
    assert_eq!(fields(&layout)[0].2, 50_000);
}

#[test]
fn a_value_too_wide_for_its_field_is_reported() {
    let layout = filled(
        "a\n\n:field{name=a}",
        "field { width: 20pt; }",
        "a: a long value for a short field\n",
    );
    let codes: Vec<_> = layout.warnings.iter().map(|w| (w.code, w.line)).collect();
    assert_eq!(codes, [("overfull-field", 7)]);
}

#[test]
fn a_field_needs_a_name_and_fonts_for_its_value() {
    assert_eq!(code_of(":field{.wide}", ""), "bad-field");
    assert_eq!(code_of(":check[x]{name=a}", ""), "bad-field");
    assert_eq!(code_of(":choice{name=a}", ""), "bad-field");
    let src = document(":field{name=a}", "");
    let src = src.strip_suffix("%PMD:end\n").unwrap();
    let error = try_layout(&format!("{src}%PMD:form\na: 漢字\n%PMD:end\n"))
        .err()
        .unwrap();
    assert_eq!(error.code, "missing-glyph");
}

/// Every rectangle of the layout, with its colour.
fn coloured(layout: &Layout) -> Vec<(i64, i64, i64, i64, [u8; 3])> {
    let items = layout.pages.iter().flatten();
    items
        .filter_map(|item| match item {
            Item::Rect {
                x,
                y,
                width,
                height,
                color,
            } => Some((*x, *y, *width, *height, *color)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_inline_background_is_behind_all_of_its_text() {
    let layout = lay("a :mark[b c *d*] e", "");
    let [(x, y, width, height, color)] = coloured(&layout)[..] else {
        panic!("one background");
    };
    assert_eq!(
        color,
        [0xff, 0xe9, 0x8a],
        "the default stylesheet's highlight"
    );
    let (b, d, e) = (run(&layout, "b"), run(&layout, "d"), run(&layout, "e"));
    // It starts with the first word and ends with the last, spaces between them included.
    assert_eq!(x, b.x);
    assert!(x + width > d.x && x + width < e.x);
    assert!(x > run(&layout, "a").x);
    // It covers the ascent and the descent of the face, not the whole line.
    assert!(y < b.baseline && y + height > b.baseline);
    assert!(y > layout.page.margin_top && height < 15_225);
    // It is painted before the text.
    let first_text = layout.pages[0]
        .iter()
        .position(|item| matches!(item, Item::Text(_)));
    let background = layout.pages[0]
        .iter()
        .position(|item| matches!(item, Item::Rect { .. }));
    assert!(background < first_text);
}

#[test]
fn an_inline_background_follows_its_text_from_line_to_line() {
    let style = "narrow { width: 40pt; }\nmark.red { background-color: #ff0000; }";
    let layout = lay("::: narrow\naaaa :mark[bbbb cccc] dddd\n:::", style);
    let backgrounds = coloured(&layout);
    // One for each line, as wide as its word: the space that ends a line hangs.
    assert_eq!(backgrounds.len(), 2);
    let (b, c) = (run(&layout, "bbbb"), run(&layout, "cccc"));
    assert_eq!((backgrounds[0].0, backgrounds[1].0), (b.x, c.x));
    let alone = lay("::: narrow\naaaa :mark[bbbb] cccc dddd\n:::", style);
    assert_eq!(coloured(&alone), [backgrounds[0]]);
    assert_eq!(backgrounds[1].1 - backgrounds[0].1, c.baseline - b.baseline);

    // An element inside has the background too, unless it sets its own.
    let layout = lay(":mark[a `b` :mark[c]{.red} d]", style);
    let colours: Vec<[u8; 3]> = coloured(&layout).iter().map(|found| found.4).collect();
    let yellow = [0xff, 0xe9, 0x8a];
    assert_eq!(colours, [yellow, [0xff, 0, 0], yellow]);
    let found = coloured(&layout);
    assert_eq!(found[0].0 + found[0].2, found[1].0, "they meet with no gap");
    assert_eq!(found[1].0 + found[1].2, found[2].0);
}

/// A test document with a comments section holding `comments`.
fn commented(body: &str, style: &str, comments: &str) -> Result<Layout, Error> {
    let src = document(body, style);
    let src = src
        .strip_suffix("%PMD:end\n")
        .expect("the document ends with the end marker");
    try_layout(&format!("{src}%PMD:comments\n{comments}\n%PMD:end\n"))
}

/// Where each comment applies: its page, its box and its number.
fn comments(layout: &Layout) -> Vec<(usize, i64, i64, i64, i64, usize)> {
    let mut found = Vec::new();
    for (index, items) in layout.pages.iter().enumerate() {
        for item in items {
            if let Item::Comment {
                x,
                y,
                width,
                height,
                comment,
            } = item
            {
                found.push((index, *x, *y, *width, *height, *comment));
            }
        }
    }
    found
}

const YELLOW: [u8; 3] = [0xff, 0xe9, 0x8a];

#[test]
fn a_comment_on_a_block_is_at_the_corner_of_its_box() {
    let body = "# Head {#head}\n\ntext\n\n- one\n- two\n\n::: note\ninside\n:::";
    let notes = ":: comment {by=A}\n\n:: comment {at=1 by=A}\n\n:: comment {at=5 by=A}\n\n:: comment {at=1 by=B}\n\n:: comment {at=8 by=A}";
    let style = "note { margin-inline-start: 10pt; padding: 5pt; }";
    let layout = commented(body, style, notes).unwrap();
    let plain = lay(body, style);
    let found = comments(&layout);
    // The first comment is about the whole document, so it has no place.
    let numbers: Vec<usize> = found.iter().map(|found| found.5).collect();
    assert_eq!(numbers, [1, 3, 2, 4]);
    let page = layout.page;
    let head = anchors(&layout)[0];
    assert_eq!((found[0].1, found[0].2), (head.1, head.2));
    assert_eq!((found[0].3, found[0].4), (0, 0));
    // A comment on a list's line is about the first paragraph of its first item.
    assert_eq!(found[2].1, run(&layout, "one").x);
    assert!(found[2].2 < run(&layout, "one").baseline);
    assert_eq!(found[3].1, page.margin_left + 10_000);
    // Nothing is painted for them, and nothing moves.
    assert_eq!(coloured(&layout), coloured(&plain));
    assert_eq!(runs(&layout), runs(&plain));
    assert!(
        layout
            .record()
            .contains(&format!("comment {} {} 0 0 1\n", head.1, head.2))
    );
}

#[test]
fn a_quoted_passage_is_highlighted_where_it_is() {
    let body = "Some plain text here.";
    let notes = ":: comment {at=1 quote=\"plain text\" by=A}";
    let layout = commented(body, "", notes).unwrap();
    let plain = lay(body, "");
    // The comment changes nothing but what is behind the text.
    assert_eq!(runs(&layout), runs(&plain));
    let (first, last, after) = (
        run(&layout, "plain"),
        run(&layout, "text"),
        run(&layout, "here."),
    );
    let [(x, y, width, height, colour)] = coloured(&layout)[..] else {
        panic!("one highlight");
    };
    assert_eq!(colour, YELLOW);
    assert_eq!(x, first.x);
    assert!(x + width > last.x && x + width < after.x);
    assert!(y < first.baseline && y + height > first.baseline);
    assert_eq!(comments(&layout), [(0, x, y, width, height, 0)]);
    // The highlight is painted before the text.
    let items = &layout.pages[0];
    let highlight = items
        .iter()
        .position(|item| matches!(item, Item::Rect { .. }));
    let text = items.iter().position(|item| matches!(item, Item::Text(_)));
    assert!(highlight < text);

    // A passage that starts and ends inside words is cut at its letters.
    let inner = commented(body, "", ":: comment {at=1 quote=\"lain tex\" by=A}").unwrap();
    let [(inner_x, _, inner_width, _, _)] = coloured(&inner)[..] else {
        panic!("one highlight");
    };
    assert!(inner_x > x && inner_x < x + 8_000);
    assert!(inner_x + inner_width < x + width && inner_x + inner_width > last.x);
    assert_eq!(runs(&inner), runs(&plain));
}

#[test]
fn a_quoted_passage_follows_its_text_from_line_to_line() {
    let style = "narrow { width: 40pt; }\nmark { background-color: #00ff00; }";
    let body = "::: narrow\naaaa bbbb cccc dddd\n:::";
    let layout = commented(body, style, ":: comment {at=2 quote=\"bbbb cccc\" by=A}").unwrap();
    let found = comments(&layout);
    assert_eq!(found.len(), 2);
    let (b, c) = (run(&layout, "bbbb"), run(&layout, "cccc"));
    assert_eq!((found[0].1, found[1].1), (b.x, c.x));
    assert_eq!(found[1].2 - found[0].2, c.baseline - b.baseline);
    let colours: Vec<[u8; 3]> = coloured(&layout).iter().map(|found| found.4).collect();
    assert_eq!(colours, [[0, 0xff, 0], [0, 0xff, 0]]);

    // With no background for marks, the passage still has its place.
    let clear = "narrow { width: 40pt; }\nmark { background-color: transparent; }";
    let layout = commented(body, clear, ":: comment {at=2 quote=\"bbbb cccc\" by=A}").unwrap();
    assert_eq!(coloured(&layout), []);
    assert_eq!(comments(&layout).len(), 2);
}

#[test]
fn a_quote_is_found_in_the_text_of_the_body_only() {
    // The label of the page reference is `1`, but it is not text of the body.
    let body = "see :page{of=t} then 1 more\n\n# T {#t}";
    let layout = commented(body, "", ":: comment {at=1 quote=1 by=A}").unwrap();
    let ones: Vec<i64> = runs(&layout)
        .iter()
        .filter(|run| run.text == "1")
        .map(|run| run.x)
        .collect();
    assert_eq!(ones.len(), 2);
    assert_eq!(comments(&layout)[0].1, ones[1]);

    // Markup is not part of the text, and spaces count once.
    let body = "a *b*   `c`\nd";
    let layout = commented(body, "", ":: comment {at=1 quote=\"b c d\" by=A}").unwrap();
    let found = comments(&layout);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, run(&layout, "b").x);
    assert!(found[0].1 + found[0].3 > run(&layout, "d").x);
}

#[test]
fn a_quote_in_a_table_is_in_the_first_cell_that_has_it() {
    let body = "| a | b |\n|--|--|\n| one | two one |\n| one | x |";
    let layout = commented(
        body,
        "",
        ":: comment {at=1 quote=one by=A}\n\n:: comment {at=1 quote=\"two one\" by=B}\n\n:: comment {at=1 by=C}",
    )
    .unwrap();
    let ones: Vec<i64> = runs(&layout)
        .iter()
        .filter(|run| run.text == "one")
        .map(|run| run.x)
        .collect();
    let found = comments(&layout);
    let place = |number: usize| found.iter().find(|found| found.5 == number).unwrap();
    assert_eq!(found.len(), 3);
    assert_eq!(place(0).1, ones[0]);
    assert_eq!(place(1).1, run(&layout, "two").x);
    assert_eq!(
        place(2).3,
        0,
        "the comment on the whole table is at its corner"
    );
}

#[test]
fn a_comment_whose_passage_is_missing_is_an_error() {
    let error = |notes: &str| {
        commented("text\n\n```\ncode\n```", "", notes)
            .err()
            .unwrap()
    };
    let missing = error(":: comment {by=A}\n\n:: comment {at=1 quote=other by=A}");
    // The document has 10 lines before its comments section.
    assert_eq!((missing.code, missing.line > 10), ("bad-comment", true));
    assert_eq!(
        error(":: comment {at=3 quote=code by=A}").code,
        "bad-comment"
    );
}

#[test]
fn text_of_no_size_takes_no_room_and_is_painted_nowhere() {
    let src = document("# Hidden\n\nSeen.", "h1 { font-size: 0; margin: 0; }");
    let layout = try_layout(&src).unwrap();
    let hidden = run(&layout, "Hidden");
    assert_eq!(hidden.size, 0);
    assert!(hidden.glyphs.iter().all(|glyph| glyph.x == 0));
    let alone = lay("Seen.", "");
    assert_eq!(
        run(&layout, "Seen.").baseline,
        run(&alone, "Seen.").baseline
    );
    let doc = pmd_parser::parse(&src).unwrap();
    let pdf = layout.pdf(&doc).unwrap();
    assert_eq!(find_in(&pdf, " 0 Tf"), None);

    // It is recorded as any other text is.
    let src = pmd_parser::with_layout(&src, Some(&layout.record())).unwrap();
    let doc = pmd_parser::parse(&src).unwrap();
    assert_eq!(pmd_parser::check(&doc), []);
    let painted = pmd_layout::paint(&doc).unwrap();
    assert_eq!(painted.pages, layout.pages);
    assert_eq!(painted.pdf(&doc).unwrap(), pdf);
}

/// Paragraphs of one line each, `from..=to`, named `<prefix><n>`.
fn numbered(prefix: &str, from: usize, to: usize) -> String {
    let names: Vec<String> = (from..=to).map(|n| format!("{prefix}{n}")).collect();
    names.join("\n\n")
}

/// The style of the tests of columns: lines of 15225 units, of which 45 fit
/// the page, and two columns of 221772 units with 10000 between them.
const COLUMNS: &str = "p, h2 { margin: 0; line-height: 15.225pt; }\n\
    cols { column-count: 2; column-gap: 10pt; }";
const STEP: i64 = 231_772;

#[test]
fn the_content_of_a_block_fills_its_columns_one_after_the_other() {
    let body = format!("::: cols\n{}\n:::", numbered("p", 1, 100));
    let layout = lay(&body, COLUMNS);
    let left = layout.page.margin_left;
    // 45 lines fill the first column and 45 the second, which starts as high.
    let (first, last, next) = (run(&layout, "p1"), run(&layout, "p45"), run(&layout, "p46"));
    assert_eq!((first.x, last.x, next.x), (left, left, left + STEP));
    assert_eq!(next.baseline, first.baseline);
    assert_eq!(last.baseline, first.baseline + 44 * 15_225);
    // The other ten are on the second page, five in each column.
    assert_eq!(layout.pages.len(), 2);
    let on_second = |text: &str| layout.pages[1].contains(&Item::Text(run(&layout, text).clone()));
    assert!(on_second("p91") && on_second("p100") && !on_second("p90"));
    let (one, five, six) = (
        run(&layout, "p91"),
        run(&layout, "p95"),
        run(&layout, "p96"),
    );
    assert_eq!((one.x, six.x), (left, left + STEP));
    assert_eq!(
        (one.baseline, six.baseline),
        (first.baseline, first.baseline)
    );
    assert_eq!(five.baseline, first.baseline + 4 * 15_225);
    // A line is as wide as its column and no wider.
    let wide = format!("::: cols\n{}\n:::", "word ".repeat(200));
    let layout = lay(&wide, COLUMNS);
    let end = |run: &TextRun| run.x + run.glyphs.last().map_or(0, |glyph| glyph.x);
    let in_first = runs(&layout).into_iter().filter(|run| run.x < left + STEP);
    assert!(in_first.map(end).max().unwrap() < left + STEP - 10_000);
    assert!(runs(&layout).iter().any(|run| run.x >= left + STEP));
}

#[test]
fn columns_are_made_equal_above_a_block_that_takes_all_of_them() {
    let body = format!(
        "before\n\n::: cols\n{}\n\n## Across {{.wide}}\n\n{}\n:::\n\nafter",
        numbered("p", 1, 6),
        numbered("q", 1, 5)
    );
    let style = format!("{COLUMNS}\nh2.wide {{ column-span: all; text-align: center; }}");
    let layout = lay(&body, &style);
    assert_eq!(layout.pages.len(), 1);
    let left = layout.page.margin_left;
    let at = |text: &str| {
        let run = run(&layout, text);
        (run.x - left, run.baseline)
    };
    let top = at("before").1 + 15_225;
    // Three and three above the heading.
    assert_eq!((at("p1"), at("p3")), ((0, top), (0, top + 2 * 15_225)));
    assert_eq!(
        (at("p4"), at("p6")),
        ((STEP, top), (STEP, top + 2 * 15_225))
    );
    // The heading is under them, in the middle of the whole width.
    let heading = at("Across");
    assert!(heading.1 > at("p6").1 && heading.0 > STEP / 2 && heading.0 < STEP);
    // Three and two under it: the first columns are the fuller ones.
    assert_eq!(at("q1").0, 0);
    assert_eq!((at("q3").0, at("q4")), (0, (STEP, at("q1").1)));
    assert!(at("q1").1 > heading.1);
    // What follows the block is under its tallest column.
    assert_eq!(at("after"), (0, at("q3").1 + 15_225));
    // A block that is not a child of the block with columns stays in its column.
    let nested = "::: cols\np1\n\n::: note\n## Across {.wide}\n:::\n\np2\n:::";
    let layout = lay(nested, &style);
    // It is in the second column, which starts as high as the first.
    assert!(run(&layout, "Across").x > left + STEP);
    assert!(run(&layout, "Across").baseline < run(&layout, "p2").baseline);
    assert_eq!(run(&layout, "p2").x, left + STEP);
}

#[test]
fn the_last_columns_are_made_equal_only_if_the_block_asks_for_it() {
    let body = format!("::: cols\n{}\n:::\n\nafter", numbered("p", 1, 10));
    let layout = lay(&body, COLUMNS);
    let left = layout.page.margin_left;
    assert_eq!(run(&layout, "p6").x, left + STEP);
    assert_eq!(run(&layout, "p6").baseline, run(&layout, "p1").baseline);
    assert_eq!(
        run(&layout, "after").baseline,
        run(&layout, "p5").baseline + 15_225
    );
    let layout = lay(&body, &format!("{COLUMNS}\ncols {{ column-fill: auto; }}"));
    assert_eq!(run(&layout, "p10").x, left);
    assert_eq!(
        run(&layout, "after").baseline,
        run(&layout, "p10").baseline + 15_225
    );
}

#[test]
fn a_cut_between_columns_can_be_asked_for() {
    let body = "::: cols\np1\n\np2\n\n## Next {.next}\n\np3\n:::\n\n## Later {.next}";
    let style = format!("{COLUMNS}\nh2.next {{ break-before: column; }}");
    let layout = lay(body, &style);
    let left = layout.page.margin_left;
    let (first, next) = (run(&layout, "p1"), run(&layout, "Next"));
    assert_eq!(next.x, left + STEP);
    assert!(next.baseline < run(&layout, "p2").baseline);
    assert!(first.baseline < run(&layout, "p2").baseline);
    // Where there are no columns, it asks for nothing.
    assert_eq!(layout.pages.len(), 1);
    assert!(run(&layout, "Later").baseline > run(&layout, "p3").baseline);
    // A cut of the page ends the columns of the page.
    let style = format!("{COLUMNS}\nh2.next {{ break-before: page; }}");
    let layout = lay(body, &style);
    assert_eq!(layout.pages.len(), 3);
    assert_eq!(run(&layout, "Next").x, left);
}

#[test]
fn a_cut_between_columns_asked_for_outside_columns_leaves_other_wishes_alone() {
    let first_of = |layout: &Layout, page: usize| {
        let text = |item: &Item| match item {
            Item::Text(run) => Some(run.text.clone()),
            _ => None,
        };
        layout.pages[page].iter().find_map(text)
    };
    // 44 lines, then a heading on the page's last line: it stays with the
    // paragraph after it, which goes to the next page.
    let body = format!("{}\n\n## Keep\n\nafter", numbered("p", 1, 44));
    let style = format!("{COLUMNS}\nh2 {{ break-after: avoid; }}");
    let plain = lay(&body, &style);
    assert_eq!(first_of(&plain, 1).as_deref(), Some("Keep"));
    let asked = lay(&body, &format!("{style}\np {{ break-before: column; }}"));
    assert_eq!(asked.pages, plain.pages);

    // Nor does it undo what the first block inside asks for.
    let body = format!("{}\n\n::: note\n## Inner\n:::", numbered("p", 1, 45));
    let style = format!(
        "{COLUMNS}\nh2 {{ break-before: avoid; }}\n\
         note {{ margin: 0; padding: 0; border: none; break-before: column; }}"
    );
    assert_eq!(first_of(&lay(&body, &style), 1).as_deref(), Some("p45"));
}

#[test]
fn a_box_around_columns_is_painted_once_and_a_box_in_them_in_each_column() {
    let rects = |layout: &Layout, color: [u8; 3]| -> Vec<(i64, i64, i64, i64)> {
        let of = |item: &Item| match item {
            Item::Rect {
                x,
                y,
                width,
                height,
                color: its,
            } if *its == color => Some((*x, *y, *width, *height)),
            _ => None,
        };
        layout.pages[0].iter().filter_map(of).collect()
    };
    let style = format!(
        "{COLUMNS}\ncols {{ background-color: #112233; padding: 5pt; }}\n\
         note {{ background-color: #445566; padding: 0; margin: 0; border: none; }}"
    );
    let body = format!("::: cols\n{}\n:::", numbered("p", 1, 8));
    let layout = lay(&body, &style);
    let page = layout.page;
    let width = page.width - page.margin_left - page.margin_right;
    // Four lines in each column, and the padding above and under them.
    assert_eq!(
        rects(&layout, [0x11, 0x22, 0x33]),
        [(
            page.margin_left,
            page.margin_top,
            width,
            4 * 15_225 + 10_000
        )]
    );
    assert_eq!(
        run(&layout, "p5").x,
        page.margin_left + 5_000 + STEP - 5_000
    );

    // A note of eight lines, cut by the end of the first column.
    let body = format!("::: cols\n::: note\n{}\n:::\n:::", numbered("p", 1, 8));
    let layout = lay(&body, &style);
    let parts = rects(&layout, [0x44, 0x55, 0x66]);
    let column = STEP - 10_000 - 5_000;
    let inner = page.margin_left + 5_000;
    let top = page.margin_top + 5_000;
    assert_eq!(
        parts,
        [
            (inner, top, column, 4 * 15_225),
            (inner + STEP - 5_000, top, column, 4 * 15_225)
        ]
    );
}

#[test]
fn a_table_that_goes_on_in_the_next_column_starts_with_its_header_again() {
    let rows: Vec<String> = (1..=60).map(|n| format!("| r{n} | {n} |")).collect();
    let body = format!(
        "::: cols\n| Name | Value |\n|:--|--:|\n{}\n:::",
        rows.join("\n")
    );
    let layout = lay(&body, COLUMNS);
    assert_eq!(layout.pages.len(), 1);
    let headers: Vec<&TextRun> = runs(&layout)
        .into_iter()
        .filter(|run| run.text == "Name")
        .collect();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[1].x, headers[0].x + STEP);
    assert_eq!(headers[1].baseline, headers[0].baseline);
    // The rows are shared between the columns, and read down the first one first.
    let texts: Vec<&str> = runs(&layout)
        .into_iter()
        .map(|run| run.text.as_str())
        .collect();
    let place = |text: &str| texts.iter().position(|have| *have == text).unwrap();
    assert!(place("r30") < place("r31"));
    assert_eq!(run(&layout, "r31").x, run(&layout, "r1").x + STEP);
    assert_eq!(run(&layout, "r31").baseline, run(&layout, "r1").baseline);
}

#[test]
fn columns_are_refused_where_they_cannot_be() {
    let style = format!("{COLUMNS}\ncols p {{ column-count: 2; }}");
    assert_eq!(code_of("::: cols\ntext\n:::", &style), "nested-columns");
    // A block that takes all the columns is not in them, and may have its own.
    let style = format!("{COLUMNS}\ncols p {{ column-count: 2; column-span: all; }}");
    assert_eq!(lay("::: cols\ntext\n:::", &style).pages.len(), 1);
    assert_eq!(code_of("text", "p { column-count: 0; }"), "bad-style");
    assert_eq!(code_of("text", "p { column-gap: -1pt; }"), "bad-style");
    assert_eq!(code_of("text", "p { column-span: 2; }"), "bad-style");
    // A table has no columns of this kind.
    let layout = lay(
        "| a | b |\n|:--|:--|\n| c | d |",
        "table { column-count: 2; }",
    );
    assert_eq!(run(&layout, "c").baseline, run(&layout, "d").baseline);
    assert!(run(&layout, "a").baseline < run(&layout, "c").baseline);
}
