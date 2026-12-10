use std::process::ExitCode;
use std::{env, fs};

const USAGE: &str = "usage: pmd <command> <file> [<directory>]

commands:
  check   report whether the file is valid PMD
  json    print the document's structure as JSON
  layout  print the position of every piece of text on every page
  svg     write each page as an SVG file into <directory>";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (command, path, dir) = match args.as_slice() {
        [command @ ("check" | "json" | "layout"), path] => (*command, *path, ""),
        ["svg", path, dir] => ("svg", *path, *dir),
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
    match command {
        "check" => println!("{path}: ok"),
        "json" => println!("{}", pmd_parser::to_json(&doc)),
        _ => {
            let layout = match pmd_layout::layout(&doc) {
                Ok(layout) => layout,
                Err(e) => {
                    eprintln!("{path}:{e}");
                    return ExitCode::FAILURE;
                }
            };
            for warning in &layout.warnings {
                eprintln!("{path}:{warning} (warning)");
            }
            if command == "layout" {
                print!("{}", layout.dump(false));
            } else {
                if let Err(e) = fs::create_dir_all(dir) {
                    eprintln!("{dir}: {e}");
                    return ExitCode::from(2);
                }
                for index in 0..layout.pages.len() {
                    let file = format!("{dir}/page-{:03}.svg", index + 1);
                    if let Err(e) = fs::write(&file, layout.page_svg(index)) {
                        eprintln!("{file}: {e}");
                        return ExitCode::from(2);
                    }
                }
                println!("{path}: {} pages written to {dir}", layout.pages.len());
            }
        }
    }
    ExitCode::SUCCESS
}
