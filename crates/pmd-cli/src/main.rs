use std::path::Path;
use std::process::ExitCode;
use std::{env, fs};

use pmd_compile::{Origin, Sources};

const USAGE: &str = "usage: pmd <command> <file> [<output>] [<name>=<value>...]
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

pdf and svg paint from the layout section if the file has one. recalc and
fill record the layout again if the file has a layout section.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let usage = || {
        eprintln!("{USAGE}");
        ExitCode::from(2)
    };
    if let ["compile", markdown, output, style @ ..] = args.as_slice()
        && style.len() <= 1
    {
        return compile(markdown, output, style.first().copied());
    }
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
        println!("{}", pmd_parser::to_json(&doc));
        return ExitCode::SUCCESS;
    }

    // A viewer paints what the layout section says. Everything else lays the
    // document out.
    let painted = matches!(command, "pdf" | "svg") && doc.layout.is_some();
    let write = |file: &str, text: Vec<u8>| {
        fs::write(file, text).map_err(|e| {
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
        "layout" => println!("{}", layout.record()),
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
            for index in 0..layout.pages.len() {
                let file = format!("{output}/page-{:03}.svg", index + 1);
                if let Err(code) = write(&file, layout.page_svg(index).into_bytes()) {
                    return code;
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
        fs::read(file).map_err(|e| e.to_string())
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
    for note in &compiled.notes {
        eprintln!("{markdown}:{}: {} (note)", note.line, note.text);
    }
    // The file is valid. Whether its fonts have every character of its text
    // is for the layout to say.
    let laid_out = pmd_parser::parse(&compiled.text).and_then(|doc| pmd_layout::layout(&doc));
    let layout = match laid_out {
        Ok(layout) => layout,
        Err(e) => {
            // The built-in fonts are cut down to Latin text.
            let hint = match (e.code, style) {
                ("missing-glyph", None) => {
                    ". The built-in fonts hold Latin text: give a style sheet with a font that has it"
                }
                _ => "",
            };
            match compiled.markdown_line(e.line) {
                Some(line) => eprintln!("{markdown}:{line}: {} [{}]{hint}", e.message, e.code),
                None => {
                    eprintln!("{markdown}: the PMD file cannot be laid out: at its line {e}{hint}")
                }
            }
            return ExitCode::FAILURE;
        }
    };
    for warning in &layout.warnings {
        eprintln!("{output}:{warning} (warning)");
    }
    if let Err(e) = fs::write(output, &compiled.text) {
        eprintln!("{output}: {e}");
        return ExitCode::from(2);
    }
    let (pages, bytes) = (layout.pages.len(), compiled.text.len());
    println!("{output}: {pages} pages, {bytes} bytes");
    ExitCode::SUCCESS
}
