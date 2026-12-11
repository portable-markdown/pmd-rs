use std::process::ExitCode;
use std::{env, fs};

const USAGE: &str = "usage: pmd <command> <file> [<output>]

commands:
  check   report whether the file is valid PMD. If it has a layout section,
          also whether that is the layout of the document
  json    print the document's structure as JSON
  layout  print the layout section that the document's layout gives
  record  write the file to <output> with its layout in the layout section
  pdf     write the pages as the PDF file <output>
  svg     write each page as an SVG file into the directory <output>

pdf and svg paint from the layout section if the file has one.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (command, path, output) = match args.as_slice() {
        [command @ ("check" | "json" | "layout"), path] => (*command, *path, ""),
        [command @ ("record" | "pdf" | "svg"), path, output] => (*command, *path, *output),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let src = match fs::read_to_string(path) {
        Ok(src) => src,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::from(2);
        }
    };
    let doc = match pmd_parser::parse(&src) {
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
    let layout = match (command, &doc.layout) {
        ("check", None) => {
            println!("{path}: ok");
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
    let write = |file: &str, text: Vec<u8>| {
        fs::write(file, text).map_err(|e| {
            eprintln!("{file}: {e}");
            ExitCode::from(2)
        })
    };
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
        "record" => {
            let recorded = match pmd_parser::with_layout(&src, Some(&layout.record())) {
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
            println!("{output}: {pages} pages recorded, {after} bytes from {before}");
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
