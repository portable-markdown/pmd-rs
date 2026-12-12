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
fn pdf_says_whether_the_file_is_pdf_ua() {
    let dir = scratch("pdf");
    let (source, out) = (dir.join("source.pmd"), dir.join("out.pdf"));
    let (source, out) = (source.to_str().unwrap(), out.to_str().unwrap());
    let form = format!("{}/../../spec/samples/form.pmd", env!("CARGO_MANIFEST_DIR"));
    let pdf = pmd(&["pdf", &form, out]);
    assert!(pdf.status.success(), "{}", said(&pdf));
    assert!(said(&pdf).ends_with(" bytes, PDF/UA-1\n"), "{}", said(&pdf));
    assert!(fs::read(out).unwrap().starts_with(b"%PDF-1.7\n"));

    // A document with no language has its PDF all the same, and is told
    // what the PDF lacks.
    fs::write(source, sample("form.pmd").replacen("\nlang: en\n", "\n", 1)).unwrap();
    let pdf = pmd(&["pdf", source, out]);
    assert!(pdf.status.success(), "{}", said(&pdf));
    let said = said(&pdf);
    assert!(!said.contains(", PDF/UA-1"), "{said}");
    assert!(said.contains("not PDF/UA-1, for want of:\n"), "{said}");
    assert!(
        said.ends_with(":0: the meta section has no `lang` [no-lang]\n"),
        "{said}"
    );
    assert!(fs::read(out).unwrap().starts_with(b"%PDF-1.7\n"));
    fs::remove_dir_all(dir).unwrap();
}
