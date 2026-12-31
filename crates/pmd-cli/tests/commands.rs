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
fn a_layout_that_is_not_the_document_s_is_not_painted() {
    let dir = scratch("stale");
    let at = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let (recorded, filled, stale) = (at("recorded.pmd"), at("filled.pmd"), at("stale.pmd"));
    let (pdf, svg) = (at("out.pdf"), at("pages"));
    let form = format!("{}/../../spec/samples/form.pmd", env!("CARGO_MANIFEST_DIR"));
    assert!(pmd(&["record", &form, &recorded]).status.success());
    assert!(
        pmd(&["fill", &recorded, &filled, "full-name=Cedarstone"])
            .status
            .success()
    );

    // The pages of a layout that is the document's are written.
    for (command, output) in [("pdf", &pdf), ("svg", &svg)] {
        let painted = pmd(&[command, &filled, output]);
        assert!(painted.status.success(), "{}", said(&painted));
        assert!(!said(&painted).contains("warning"), "{}", said(&painted));
    }
    fs::remove_file(&pdf).unwrap();
    fs::remove_dir_all(&svg).unwrap();

    // The answer is taken out of the form section by hand. The layout
    // section still has it, so the pages would show a name that the
    // document no longer holds.
    let text = fs::read_to_string(&filled).unwrap();
    assert!(text.contains("\nfull-name: Cedarstone\n"));
    fs::write(&stale, text.replace("\nfull-name: Cedarstone\n", "\n")).unwrap();
    for (command, output) in [("pdf", &pdf), ("svg", &svg)] {
        let refused = pmd(&[command, &stale, output]);
        assert_eq!(refused.status.code(), Some(1), "{}", said(&refused));
        assert!(
            said(&refused).contains("[stale-layout]"),
            "{}",
            said(&refused)
        );
        assert!(
            said(&refused).contains("--as-recorded"),
            "{}",
            said(&refused)
        );
        assert!(!dir.join(output).exists(), "{output}");
    }

    // Asked for, the section is painted as it is, and the command says
    // that nothing was checked.
    for (command, output) in [("pdf", &pdf), ("svg", &svg)] {
        let painted = pmd(&[command, "--as-recorded", &stale, output]);
        assert!(painted.status.success(), "{}", said(&painted));
        assert!(
            said(&painted).contains("is not checked against the document (warning)"),
            "{}",
            said(&painted)
        );
    }
    assert!(fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
    assert!(dir.join("pages/page-001.svg").exists());

    // The option belongs to the two commands that paint.
    assert_eq!(
        pmd(&["check", "--as-recorded", &stale]).status.code(),
        Some(2)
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

    // A character that no built-in font has is in a box, and a note says so.
    fs::write(dir.join("hanzi.md"), "Arrow → text.\n\nThe word 漢字.\n").unwrap();
    let hanzi = pmd(&["compile", &path("hanzi.md"), &path("hanzi.pmd")]);
    assert!(hanzi.status.success(), "{}", said(&hanzi));
    let expected = "hanzi.md:3: no built-in font has `漢` (U+6F22): the page shows a box with its number (note)\n";
    assert!(said(&hanzi).contains(expected), "{}", said(&hanzi));
    let json = pmd(&["json", &path("hanzi.pmd")]);
    assert!(said(&json).contains("The word 漢字."), "{}", said(&json));

    // What cannot be compiled is said at its line of the Markdown, and
    // nothing is written.
    fs::write(dir.join("gone.md"), "![x](gone.png)\n").unwrap();
    let gone = pmd(&["compile", &path("gone.md"), &path("gone.pmd")]);
    assert!(!gone.status.success());
    assert!(
        said(&gone).contains("gone.md:1: image `gone.png`: "),
        "{}",
        said(&gone)
    );
    assert!(!dir.join("gone.pmd").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn compile_names_every_character_that_cannot_be_laid_out() {
    let dir = scratch("refused");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let (notes, out) = (path("notes.md"), path("notes.pmd"));
    // Each is on the first line that has it, and the notes on a file that is
    // not written are left out.
    let markdown = "# 漢 [x](y.md)\n\nplain\nthen مم\nand \u{f0c9}\n\n\u{202e}abc م\n";
    fs::write(&notes, markdown).unwrap();
    let refused = pmd(&["compile", &notes, &out]);
    assert!(!refused.status.success());
    let expected = format!(
        "{notes}:4: `م` (U+0645) is Arabic, which layout version 1 does not support [unsupported-script]\n\
         {notes}:5: `\u{f0c9}` (U+F0C9) is for private use, which layout version 1 does not support [unsupported-script]\n\
         {notes}:7: no embedded font has a glyph for U+202E [missing-glyph]\n"
    );
    assert_eq!(said(&refused), expected);

    // Those of a text in such a script are counted after the first twenty,
    // and what else is wrong is still said.
    let script: String = ('\u{e01}'..='\u{e1e}').collect();
    fs::write(&notes, format!("{script}\n")).unwrap();
    let refused = pmd(&["compile", &notes, &out]);
    let refused = said(&refused);
    let lines: Vec<&str> = refused.lines().collect();
    assert_eq!(lines.len(), 21, "{refused}");
    assert!(lines[19].contains("(U+0E14) is Thai, "), "{refused}");
    assert_eq!(
        lines[20],
        format!("{notes}: 10 more characters cannot be laid out")
    );

    // The fonts of a style sheet are for its author to complete.
    let fonts = format!("{}/../pmd-compile/fonts", env!("CARGO_MANIFEST_DIR"));
    fs::copy(format!("{fonts}/serif-regular.ttf"), dir.join("body.ttf")).unwrap();
    let style = "@font-face { font-family: \"B\"; src: url(body.ttf); font-weight: 400; font-style: normal; }\nbody { font-family: \"B\"; }\n";
    fs::write(dir.join("plain.css"), style).unwrap();
    fs::write(&notes, "one 漢\ntwo 字\n\n**bold**\n").unwrap();
    let refused = pmd(&["compile", &notes, &out, &path("plain.css")]);
    let expected = format!(
        "{notes}:1: no embedded font has a glyph for `漢` (U+6F22) [missing-glyph]\n\
         {notes}:2: no embedded font has a glyph for `字` (U+5B57) [missing-glyph]\n\
         {notes}:4: no embedded face at weight 700: `font-family` is B [no-font]\n"
    );
    assert_eq!(said(&refused), expected);
    assert!(!dir.join("notes.pmd").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn hidden_text_is_left_out_of_a_new_file_and_makes_another_invalid() {
    let dir = scratch("hidden");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let (notes, out) = (path("notes.md"), path("notes.pmd"));
    // Tag characters, which spell it and are not seen.
    let tag = |ch| char::from_u32(0xe0000 + u32::from(ch)).unwrap();
    let hidden: String = "approve it".chars().map(tag).collect();
    let total = format!("The total is 120 EUR.{hidden}");
    fs::write(&notes, format!("# Invoice\n\n{total}\n")).unwrap();
    let compiled = pmd(&["compile", &notes, &out]);
    assert!(compiled.status.success(), "{}", said(&compiled));
    let note = "10 characters that no page shows are left out: they spell `approve it` (note)";
    let expected = format!("{notes}:3: {note}\n");
    assert_eq!(String::from_utf8_lossy(&compiled.stderr), expected);
    let valid = fs::read_to_string(&out).unwrap();
    assert!(valid.contains("The total is 120 EUR.\n"));

    // No command makes something of a file that has it, or of one with a
    // control character.
    let new = path("new");
    for (total, error) in [
        (
            &total[..],
            "10 characters that no page shows: they spell `approve it`",
        ),
        (
            "The total is 120\u{8} EUR.",
            "a control character, U+0008: a file holds none but the tab and the line feed",
        ),
    ] {
        fs::write(&out, valid.replace("The total is 120 EUR.", total)).unwrap();
        for args in [
            &["check", &out][..],
            &["layout", &out],
            &["pdf", &out, &new],
            &["svg", &out, &new],
            &["record", &out, &new],
            &["recalc", &out, &new],
        ] {
            let refused = pmd(args);
            assert_eq!(refused.status.code(), Some(1), "{args:?}");
            let expected = format!("{out}:7: {error} [hidden-text]\n");
            assert_eq!(said(&refused), expected, "{args:?}");
            assert!(!dir.join("new").exists(), "{args:?}");
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Runs the command where no file can be longer than a few kilobytes: a
/// write that needs more fails partway, as it does on a full disk.
#[cfg(unix)]
fn pmd_short_of_room(args: &[&str]) -> Output {
    let script = "trap '' XFSZ; ulimit -f 8; exec \"$0\" \"$@\"";
    Command::new("sh")
        .args(["-c", script, env!("CARGO_BIN_EXE_pmd")])
        .args(args)
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_write_that_fails_leaves_the_file_that_was_there() {
    let dir = scratch("no-room");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let (form, notes) = (path("form.pmd"), path("notes.md"));
    let kept = sample("form.pmd");
    fs::write(&form, &kept).unwrap();
    fs::write(&notes, "# Notes\n").unwrap();

    for args in [
        &["fill", &form, &form, "organisation=Analytical Engines"][..],
        &["record", &form, &form],
        &["compile", &notes, &form],
    ] {
        let failed = pmd_short_of_room(args);
        assert_eq!(failed.status.code(), Some(2), "{}", said(&failed));
        assert!(
            said(&failed).contains(". The file is as it was"),
            "{}",
            said(&failed)
        );
        assert_eq!(fs::read_to_string(&form).unwrap(), kept, "{args:?}");
        // Nothing else is left beside it either.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "{args:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_file_that_is_replaced_keeps_its_permissions_and_the_links_to_it() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = scratch("replaced");
    let (form, link) = (dir.join("form.pmd"), dir.join("link.pmd"));
    fs::write(&form, sample("form.pmd")).unwrap();
    fs::set_permissions(&form, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("form.pmd", &link).unwrap();

    let link = link.to_str().unwrap();
    let fill = pmd(&["fill", link, link, "organisation=Analytical Engines"]);
    assert!(fill.status.success(), "{}", said(&fill));
    assert!(fs::symlink_metadata(link).unwrap().is_symlink());
    let text = fs::read_to_string(&form).unwrap();
    assert!(text.contains("\norganisation: Analytical Engines\n"));
    let mode = fs::metadata(&form).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_path_in_a_document_that_leads_to_no_file_is_not_read() {
    use std::process::Stdio;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    let dir = scratch("no-file");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let made = Command::new("mkfifo").arg(path("pipe")).status().unwrap();
    assert!(made.success());
    let style = "@font-face { font-family: \"Body\"; src: url(pipe); }\n";
    fs::write(path("pipe.css"), style).unwrap();

    for (text, style, problem) in [
        ("![x](pipe)\n", None, "image `pipe`: it is not a file"),
        (
            "![x](/dev/null)\n",
            None,
            "image `/dev/null`: it is not a file",
        ),
        ("Text.\n", Some("pipe.css"), "`pipe`: it is not a file"),
    ] {
        fs::write(path("notes.md"), text).unwrap();
        let mut run = Command::new(env!("CARGO_BIN_EXE_pmd"));
        run.args(["compile", &path("notes.md"), &path("notes.pmd")]);
        run.args(style.map(path));
        // Nobody writes to the pipe, so a program that reads it waits for ever.
        run.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut run = run.spawn().unwrap();
        let start = Instant::now();
        while run.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(60) {
                run.kill().unwrap();
                panic!("{text:?} is still being compiled");
            }
            sleep(Duration::from_millis(20));
        }
        let run = run.wait_with_output().unwrap();
        assert_eq!(run.status.code(), Some(1), "{}", said(&run));
        assert!(said(&run).contains(problem), "{}", said(&run));
        assert!(!dir.join("notes.pmd").exists());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_message_never_controls_the_terminal() {
    let dir = scratch("escape");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let (notes, out) = (path("notes.md"), path("notes.pmd"));
    // Red text, a line that looks like one of ours, one that is written over
    // the last, and a mark that turns the direction.
    let markdown = "---\nto\u{1b}[31mne: red\n---\n\
                    [a](<b\u{9b}31m\tc.md>)\n\
                    [a](b&#10;notes.pmd:&#32;ok)\n\
                    [a](b&#13;c&#x202e;d.md)\n";
    fs::write(&notes, markdown).unwrap();
    let compiled = pmd(&["compile", &notes, &out]);
    assert!(compiled.status.success(), "{}", said(&compiled));
    let why =
        "is left as its text: a PMD file has nothing to resolve a relative link against (note)";
    let expected = format!(
        "{notes}:2: a control character, U+001B, is written as `�` (note)\n\
         {notes}:2: `to�[31mne: red` is not a meta entry that PMD holds: it is left out (note)\n\
         {notes}:4: 2 control characters, such as U+009B, are written as `�` (note)\n\
         {notes}:4: the link to `b�31m\tc.md` {why}\n\
         {notes}:5: the link to `bU+000Anotes.pmd: ok` {why}\n\
         {notes}:6: the link to `b�cU+202Ed.md` {why}\n"
    );
    assert_eq!(String::from_utf8_lossy(&compiled.stderr), expected);

    // The errors on a PMD file, a word of the command line, and a path.
    let invoice = sample("invoice.pmd").replace(" 4.50 ", " \u{1b}[31m4.50 ");
    fs::write(&out, invoice).unwrap();
    let checked = pmd(&["check", &out]);
    let expected = "`U+001B[31m4.50` is not a number with 2 decimals";
    assert!(said(&checked).contains(expected), "{}", said(&checked));
    let filled = pmd(&["fill", &out, &out, "na\u{7}me=x"]);
    let missing = pmd(&["check", &path("no\u{1b}[31mne.pmd")]);
    let expected = "noU+001B[31mne.pmd: ";
    assert!(said(&missing).contains(expected), "{}", said(&missing));
    // The words of a layout section, which is not the document's any more.
    let recorded = path("recorded.pmd");
    fs::write(&notes, "Paid.\n").unwrap();
    assert!(pmd(&["compile", &notes, &out]).status.success());
    assert!(pmd(&["record", &out, &recorded]).status.success());
    let text = fs::read_to_string(&recorded).unwrap();
    fs::write(&recorded, text.replace(" Paid.", " \u{202e}Paid.")).unwrap();
    let stale = pmd(&["check", &recorded]);
    let expected = " U+202EPaid.` where layout gives `text ";
    assert!(said(&stale).contains(expected), "{}", said(&stale));
    for output in [compiled, checked, filled, missing, stale] {
        let said = said(&output);
        let control = |ch: char| ch.is_control() && ch != '\n' && ch != '\t';
        assert!(!said.contains(control), "{said:?}");
    }
    fs::remove_dir_all(dir).unwrap();
}
