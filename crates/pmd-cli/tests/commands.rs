//! The commands that write a changed file, run as a reader runs them.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::{env, fs};

fn sample(name: &str) -> String {
    let path = format!("{}/../../spec/samples/{name}", env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// A directory for the files of one test.
fn scratch(test: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("pmd-cli-{}-{test}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn pmd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pmd"))
        .args(args)
        .output()
        .unwrap()
}

fn said(output: &Output) -> String {
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    format!("{out}{err}")
}

#[test]
fn recalc_writes_what_the_formulas_give() {
    let dir = scratch("recalc");
    let (changed, out) = (dir.join("changed.pmd"), dir.join("out.pmd"));
    let (changed, out) = (changed.to_str().unwrap(), out.to_str().unwrap());
    let text = sample("invoice.pmd");
    assert!(text.contains("|   20 |      61.90 |"));
    fs::write(
        changed,
        text.replace("|   20 |      61.90 |", "|   21 |      61.90 |"),
    )
    .unwrap();

    let check = pmd(&["check", changed]);
    assert!(!check.status.success());
    assert!(said(&check).contains("wrong-value"), "{}", said(&check));

    let recalc = pmd(&["recalc", changed, out]);
    assert!(recalc.status.success(), "{}", said(&recalc));
    assert!(
        said(&recalc).contains("4 lines worked out again"),
        "{}",
        said(&recalc)
    );
    assert!(pmd(&["check", out]).status.success());
    let total = fs::read_to_string(out).unwrap();
    let total = total.lines().find(|line| line.starts_with("| Total due"));
    assert!(total.unwrap().contains("8203.16"), "{total:?}");

    let again = pmd(&["recalc", out, out]);
    assert!(
        said(&again).contains("nothing to change"),
        "{}",
        said(&again)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fill_writes_the_values_to_the_form_section() {
    let dir = scratch("fill");
    let out = dir.join("out.pmd");
    let out = out.to_str().unwrap();
    let form = format!("{}/../../spec/samples/form.pmd", env!("CARGO_MANIFEST_DIR"));

    let fill = pmd(&[
        "fill",
        &form,
        out,
        "organisation=Analytical Engines",
        "day-2=yes",
        "email=",
    ]);
    assert!(fill.status.success(), "{}", said(&fill));
    assert!(
        said(&fill).contains("3 fields filled in"),
        "{}",
        said(&fill)
    );
    let text = fs::read_to_string(out).unwrap();
    let section = &text[text.find("%PMD:form").unwrap()..];
    assert!(section.contains("\norganisation: Analytical Engines\n"));
    assert!(section.contains("\nday-2: yes\n"));
    assert!(!section.contains("email"));
    assert!(pmd(&["check", out]).status.success());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fill_refuses_what_the_form_cannot_hold() {
    let dir = scratch("refuse");
    let out = dir.join("out.pmd");
    let form = format!("{}/../../spec/samples/form.pmd", env!("CARGO_MANIFEST_DIR"));

    for (value, problem) in [
        ("colour=blue", "the body has no field named `colour`"),
        ("day-1=maybe", "`day-1` is a check"),
        ("lunch=fish", "no choice named `lunch` has the value `fish`"),
    ] {
        let fill = pmd(&["fill", &form, out.to_str().unwrap(), value]);
        assert!(!fill.status.success());
        assert!(said(&fill).contains(problem), "{}", said(&fill));
        assert!(!out.exists());
    }
    let bare = pmd(&["fill", &form, out.to_str().unwrap(), "organisation"]);
    assert_eq!(bare.status.code(), Some(2));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_recorded_layout_is_recorded_again() {
    let dir = scratch("recorded");
    let (recorded, out) = (dir.join("recorded.pmd"), dir.join("out.pmd"));
    let (recorded, out) = (recorded.to_str().unwrap(), out.to_str().unwrap());
    let form = format!("{}/../../spec/samples/form.pmd", env!("CARGO_MANIFEST_DIR"));
    assert!(pmd(&["record", &form, recorded]).status.success());

    let fill = pmd(&["fill", recorded, out, "organisation=Analytical Engines"]);
    assert!(fill.status.success(), "{}", said(&fill));
    assert!(
        said(&fill).contains("pages recorded again"),
        "{}",
        said(&fill)
    );
    let check = pmd(&["check", out]);
    assert!(
        said(&check).contains("its layout section is the layout"),
        "{}",
        said(&check)
    );
    assert_ne!(
        fs::read_to_string(recorded).unwrap(),
        fs::read_to_string(out).unwrap()
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compile_writes_a_markdown_file_as_a_pmd_file() {
    let dir = scratch("compile");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    fs::create_dir_all(dir.join("img")).unwrap();
    let chart = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\"><rect width=\"10\" height=\"10\"/></svg>\n";
    fs::write(dir.join("img/chart.svg"), chart).unwrap();
    let markdown = "---\ndate: 2026-12-12\n---\nNotes\n=====\n\nSome _text_ and a [link](other.md).\n\n![A chart](img/chart.svg)\n";
    fs::write(dir.join("notes.md"), markdown).unwrap();

    let compile = pmd(&["compile", &path("notes.md"), &path("notes.pmd")]);
    assert!(compile.status.success(), "{}", said(&compile));
    let expected = "notes.pmd: 1 pages, ";
    assert!(said(&compile).contains(expected), "{}", said(&compile));
    let note = "notes.md:7: the link to `other.md` is left as its text";
    assert!(said(&compile).contains(note), "{}", said(&compile));
    let written = fs::read_to_string(path("notes.pmd")).unwrap();
    let start = "%PMD-0.1\n%PMD:meta\ntitle: Notes\ndate: 2026-12-12\n%PMD:body\n# Notes\n\nSome *text* and a link.\n\n![A chart](asset:chart)\n%PMD:style\n";
    assert!(written.starts_with(start), "{written}");
    let check = pmd(&["check", &path("notes.pmd")]);
    assert!(check.status.success(), "{}", said(&check));

    // A style sheet takes the place of the built-in one, with its fonts.
    let fonts = format!("{}/../pmd-compile/fonts", env!("CARGO_MANIFEST_DIR"));
    fs::create_dir_all(dir.join("look")).unwrap();
    fs::copy(
        format!("{fonts}/serif-regular.ttf"),
        dir.join("look/body.ttf"),
    )
    .unwrap();
    let style = "@font-face { font-family: \"Body\"; src: url(body.ttf); font-weight: 400; font-style: normal; }\nbody, h1, em { font-family: \"Body\"; font-weight: 400; font-style: normal; }\n";
    fs::write(dir.join("look/plain.css"), style).unwrap();
    let styled = pmd(&[
        "compile",
        &path("notes.md"),
        &path("styled.pmd"),
        &path("look/plain.css"),
    ]);
    assert!(styled.status.success(), "{}", said(&styled));
    let written = fs::read_to_string(path("styled.pmd")).unwrap();
    assert!(written.contains("src: url(asset:body);"), "{written}");
    assert!(
        written.contains("\n%PMD:asset body font/ttf base64\n"),
        "{written}"
    );

    // What cannot be compiled, or laid out, is said at its line of the
    // Markdown, and nothing is written.
    fs::write(dir.join("arrow.md"), "Text.\n\nFrom a → b.\n").unwrap();
    let arrow = pmd(&["compile", &path("arrow.md"), &path("arrow.pmd")]);
    assert!(!arrow.status.success());
    let expected = "arrow.md:3: no embedded font has a glyph for `→` (U+2192) [missing-glyph]. The built-in fonts hold Latin text";
    assert!(said(&arrow).contains(expected), "{}", said(&arrow));
    fs::write(dir.join("gone.md"), "![x](gone.png)\n").unwrap();
    let gone = pmd(&["compile", &path("gone.md"), &path("gone.pmd")]);
    assert!(!gone.status.success());
    assert!(
        said(&gone).contains("gone.md:1: image `gone.png`: "),
        "{}",
        said(&gone)
    );
    assert!(!dir.join("arrow.pmd").exists() && !dir.join("gone.pmd").exists());
    fs::remove_dir_all(dir).unwrap();
}
