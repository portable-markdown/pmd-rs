use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::process::{self, ExitCode};

use pmd_compile::{Origin, Sources};
use pmd_layout::Refusal;

// The words of a document, which may be a stranger's, can be in any message.
// So in this file these two print a line without what a terminal would obey.
// The usage, and what is for a program to read, go through those of `std`.
macro_rules! println {
    ($($message:tt)*) => { std::println!("{}", harmless(&format!($($message)*))) };
}
macro_rules! eprintln {
    ($($message:tt)*) => { std::eprintln!("{}", harmless(&format!($($message)*))) };
}

/// How many of the characters that a document cannot be laid out with are
/// named, before the rest are counted. A document with more of them is likely
/// in a script that the layout does not support.
const NAMED: usize = 20;

const USAGE: &str = "usage: pmd <command> <file> [<output>] [<name>=<value>...]
       pmd pdf|svg --as-recorded <file> <output>
       pmd compile <markdown> <output> [<style>]

commands:
  check   report whether the file is valid PMD. If it has a layout section,
          also whether that is the layout of the document
  json    print the document's structure as JSON
  layout  print the layout section that the document's layout gives
  record  write the file to <output> with its layout in the layout section
  pdf     write the pages as the PDF file <output>
  svg     write each page as an SVG file into the directory <output>
  recalc  write the file to <output> with every cell that a formula is about
          holding what the formula gives
  fill    write the file to <output> with each form field <name> holding
          <value>. `<name>=` empties a field
  compile write the Markdown file as the PMD file <output>, with its images
          embedded. <style> is a style sheet to use in place of the built-in
          one, and the fonts it names with `url(<path>)` are embedded

pdf and svg paint from the layout section if the file has one, and write
nothing unless it is the layout of the document. With --as-recorded they
paint the section as it is, and do not check it. recalc and fill record
the layout again if the file has a layout section.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let usage = || {
        std::eprintln!("{USAGE}");
        ExitCode::from(2)
    };
    if let ["compile", markdown, output, style @ ..] = args.as_slice()
        && style.len() <= 1
    {
        return compile(markdown, output, style.first().copied());
    }
    // The one option there is comes right after its command.
    let (args, as_recorded) = match args.as_slice() {
        [command @ ("pdf" | "svg"), "--as-recorded", rest @ ..] => {
            ([&[*command], rest].concat(), true)
        }
        _ => (args, false),
    };
    let (command, path, output, values) = match args.as_slice() {
        [command @ ("check" | "json" | "layout"), path] => (*command, *path, "", &[][..]),
        [
            command @ ("record" | "pdf" | "svg" | "recalc"),
            path,
            output,
        ] => (*command, *path, *output, &[][..]),
        ["fill", path, output, values @ ..] if !values.is_empty() => {
            ("fill", *path, *output, values)
        }
        _ => return usage(),
    };
    let read = match fs::read_to_string(path) {
        Ok(read) => read,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::from(2);
        }
    };
    // The commands that change the text do so first, so that what they write
    // is checked as any other file is.
    let changed = match command {
        "recalc" => pmd_parser::recalculated(&read).map(Some),
        "fill" => {
            let mut text = Ok(read.clone());
            for value in values {
                let Some((name, value)) = value.split_once('=') else {
                    return usage();
                };
                text = text.and_then(|text| pmd_parser::with_field(&text, name, Some(value)));
            }
            text.map(Some)
        }
        _ => Ok(None),
    };
    let changed = match changed {
        Ok(changed) => changed,
        Err(e) => {
            eprintln!("{path}:{e}");
            return ExitCode::FAILURE;
        }
    };
    let edit = changed.is_some();
    let src = changed.as_deref().unwrap_or(&read);
    let doc = match pmd_parser::parse(src) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("{path}:{e}");
            return ExitCode::FAILURE;
        }
    };
    let problems = pmd_parser::check(&doc);
    if !problems.is_empty() {
        for problem in &problems {
            eprintln!("{path}:{problem}");
        }
        return ExitCode::FAILURE;
    }
    if command == "json" {
        std::println!("{}", pmd_parser::to_json(&doc));
        return ExitCode::SUCCESS;
    }

    // A viewer paints what the layout section says. Everything else lays the
    // document out.
    let painted = matches!(command, "pdf" | "svg") && doc.layout.is_some();
    // The pages are for someone else to read, so the section is painted only
    // if it is the layout of the document, or if that is what was asked for.
    if let (true, false, Some(section)) = (painted, as_recorded, &doc.layout) {
        let confirmed = pmd_layout::layout(&doc).and_then(|layout| layout.confirm(section));
        if let Err(e) = confirmed {
            eprintln!("{path}:{e}");
            eprintln!(
                "{path}: nothing is written. `pmd record` records the layout again, and \
                 `pmd {command} --as-recorded` paints the section as it is"
            );
            return ExitCode::FAILURE;
        }
    }
    if painted && as_recorded {
        eprintln!("{path}: the layout section is not checked against the document (warning)");
    }
    let write = |file: &str, text: Vec<u8>| {
        write_file(file, &text).map_err(|e| {
            eprintln!("{file}: {e}");
            ExitCode::from(2)
        })
    };
    // How many lines of the file a change of its text left different.
    let differing = |text: &str| {
        let same = read.lines().zip(text.lines()).filter(|(a, b)| a == b);
        read.lines().count().max(text.lines().count()) - same.count()
    };
    let said = |lines: usize| match (command, lines, values.len()) {
        (_, 0, _) => "nothing to change".to_string(),
        ("recalc", 1, _) => "1 line worked out again".to_string(),
        ("recalc", lines, _) => format!("{lines} lines worked out again"),
        (_, _, 1) => "1 field filled in".to_string(),
        (_, _, fields) => format!("{fields} fields filled in"),
    };
    let layout = match (command, &doc.layout) {
        ("check", None) => {
            println!("{path}: ok");
            return ExitCode::SUCCESS;
        }
        // With no layout section, the changed text is the whole of the answer.
        (_, None) if edit => {
            if let Err(code) = write(output, src.as_bytes().to_vec()) {
                return code;
            }
            println!("{output}: {}", said(differing(src)));
            return ExitCode::SUCCESS;
        }
        _ if painted => pmd_layout::paint(&doc),
        _ => pmd_layout::layout(&doc),
    };
    let layout = match layout {
        Ok(layout) => layout,
        Err(e) => {
            eprintln!("{path}:{e}");
            return ExitCode::FAILURE;
        }
    };
    for warning in &layout.warnings {
        eprintln!("{path}:{warning} (warning)");
    }
    match command {
        "check" => {
            let confirmed = doc.layout.as_ref().map(|section| layout.confirm(section));
            if let Some(Err(e)) = confirmed {
                eprintln!("{path}:{e}");
                return ExitCode::FAILURE;
            }
            println!("{path}: ok, and its layout section is the layout of the document");
        }
        "layout" => std::println!("{}", layout.record()),
        "record" | "recalc" | "fill" => {
            let recorded = match pmd_parser::with_layout(src, Some(&layout.record())) {
                Ok(recorded) => recorded,
                Err(e) => {
                    eprintln!("{path}:{e}");
                    return ExitCode::FAILURE;
                }
            };
            let (before, after) = (src.len(), recorded.len());
            if let Err(code) = write(output, recorded.into_bytes()) {
                return code;
            }
            let pages = layout.pages.len();
            if edit {
                let said = said(differing(src));
                println!("{output}: {said}, {pages} pages recorded again");
            } else {
                println!("{output}: {pages} pages recorded, {after} bytes from {before}");
            }
        }
        "pdf" => {
            let pdf = match layout.pdf(&doc) {
                Ok(pdf) => pdf,
                Err(e) => {
                    eprintln!("{path}:{e}");
                    return ExitCode::FAILURE;
                }
            };
            let bytes = pdf.len();
            if let Err(code) = write(output, pdf) {
                return code;
            }
            let pages = layout.pages.len();
            println!("{output}: {pages} pages, {bytes} bytes");
        }
        _ => {
            if let Err(e) = fs::create_dir_all(output) {
                eprintln!("{output}: {e}");
                return ExitCode::from(2);
            }
            // Pages of a run before can be made again, so they are written over.
            for index in 0..layout.pages.len() {
                let file = format!("{output}/page-{:03}.svg", index + 1);
                if let Err(e) = fs::write(&file, layout.page_svg(index)) {
                    eprintln!("{file}: {e}");
                    return ExitCode::from(2);
                }
            }
            let source = if painted {
                " from the layout section"
            } else {
                ""
            };
            let pages = layout.pages.len();
            println!("{path}: {pages} pages written to {output}{source}");
        }
    }
    ExitCode::SUCCESS
}

/// Compiles the Markdown file to the PMD file `output`. Nothing is written
/// if the file would not be valid, or could not be laid out.
fn compile(markdown: &str, output: &str, style: Option<&str>) -> ExitCode {
    let read = |path: &str| {
        fs::read_to_string(path).map_err(|e| {
            eprintln!("{path}: {e}");
            ExitCode::from(2)
        })
    };
    let source = match read(markdown) {
        Ok(source) => source,
        Err(code) => return code,
    };
    let sheet = match style.map(read).transpose() {
        Ok(sheet) => sheet,
        Err(code) => return code,
    };
    // A path is relative to the file that names it.
    let beside =
        |file: &str, path: &str| Path::new(file).parent().unwrap_or(Path::new("")).join(path);
    let load = |origin: Origin, path: &str| {
        let file = match origin {
            Origin::Markdown => beside(markdown, path),
            Origin::Style => beside(style.unwrap_or(""), path),
        };
        // The document chose this path. Reading a pipe or a device that it
        // names may never end.
        match fs::metadata(&file) {
            Ok(found) if !found.is_file() => Err("it is not a file".to_string()),
            _ => fs::read(file).map_err(|e| e.to_string()),
        }
    };
    let sources = Sources {
        style: sheet.as_deref(),
        load: &load,
    };
    let compiled = match pmd_compile::compile(&source, &sources) {
        Ok(compiled) => compiled,
        Err(e) => {
            eprintln!("{markdown}:{e}");
            return ExitCode::FAILURE;
        }
    };
    // The file is valid. Whether it can be laid out, with the characters and
    // the fonts it has, is for the layout to say.
    let laid_out = pmd_parser::parse(&compiled.text)
        .map_err(|error| vec![Refusal { ch: None, error }])
        .and_then(|doc| {
            pmd_layout::layout(&doc).map_err(|error| pmd_layout::refusals(&doc, error))
        });
    let layout = match laid_out {
        Ok(layout) => layout,
        // The notes are left out: they are on a file that is not written.
        Err(refusals) => {
            let count = refusals
                .iter()
                .filter(|refusal| refusal.ch.is_some())
                .count();
            let named = if count > NAMED + 1 { NAMED } else { count };
            for (index, Refusal { ch, error }) in refusals.iter().enumerate() {
                let line = match ch {
                    Some(_) if index >= named => continue,
                    Some(ch) => compiled.markdown_line_of(error.line, *ch),
                    None => compiled.markdown_line(error.line),
                };
                match line {
                    Some(line) => {
                        eprintln!("{markdown}:{line}: {} [{}]", error.message, error.code);
                    }
                    None => {
                        eprintln!(
                            "{markdown}: the PMD file cannot be laid out: at its line {error}"
                        )
                    }
                }
            }
            if count > named {
                let more = count - named;
                eprintln!("{markdown}: {more} more characters cannot be laid out");
            }
            return ExitCode::FAILURE;
        }
    };
    for note in &compiled.notes {
        eprintln!("{markdown}:{}: {} (note)", note.line, note.text);
    }
    for warning in &layout.warnings {
        eprintln!("{output}:{warning} (warning)");
    }
    if let Err(e) = write_file(output, compiled.text.as_bytes()) {
        eprintln!("{output}: {e}");
        return ExitCode::from(2);
    }
    let (pages, bytes) = (layout.pages.len(), compiled.text.len());
    println!("{output}: {pages} pages, {bytes} bytes");
    ExitCode::SUCCESS
}

/// A message with each control character but the tab shown by its number, and
/// each mark that turns the direction of the text after it. They could change
/// the colours of the terminal, write over another line, or begin one that
/// looks like ours.
fn harmless(message: &str) -> String {
    let mut harmless = String::with_capacity(message.len());
    for ch in message.chars() {
        let obeyed = ch.is_control() && ch != '\t'
            || matches!(
                ch,
                '\u{61c}'
                    | '\u{200e}'..='\u{200f}'
                    // The first two of these end a line.
                    | '\u{2028}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            );
        match obeyed {
            true => harmless.push_str(&format!("U+{:04X}", u32::from(ch))),
            false => harmless.push(ch),
        }
    }
    harmless
}

/// Writes a file. One that is there already, which may be the one that was
/// read, is replaced whole or not at all.
fn write_file(path: &str, bytes: &[u8]) -> io::Result<()> {
    // Through a link, the file that it leads to is replaced and the link
    // stays. What is no file, such as a pipe, is written to as it is.
    match fs::canonicalize(path) {
        Ok(there) if there.is_file() => replace(&there, bytes)
            .map_err(|e| io::Error::new(e.kind(), format!("{e}. The file is as it was"))),
        _ => fs::write(path, bytes),
    }
}

/// Puts a file that holds `bytes` in the place of the file `there`. It is
/// made beside it first, so if the disk is full or the program is stopped,
/// the old file is still there.
fn replace(there: &Path, bytes: &[u8]) -> io::Result<()> {
    // A file that may not be written to may not be replaced.
    OpenOptions::new().write(true).open(there)?;
    let beside = there.with_file_name(format!(".pmd-{}.tmp", process::id()));
    File::create_new(&beside).map_err(|e| {
        let why = format!("no new file can be made beside it: {e}");
        io::Error::new(e.kind(), why)
    })?;
    let replaced = (|| {
        // What the old file has besides its text comes along: who may read
        // it and, on macOS, its tags.
        fs::copy(there, &beside)?;
        let mut file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&beside)?;
        file.write_all(bytes)?;
        match file.sync_all() {
            // A disk on a network may not say when it holds the bytes.
            Err(e) if e.kind() != io::ErrorKind::Unsupported => Err(e),
            _ => fs::rename(&beside, there),
        }
    })();
    if replaced.is_err() {
        let _ = fs::remove_file(&beside);
    }
    replaced
}
