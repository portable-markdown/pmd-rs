//! Times each stage on one file: `cargo run --release --example timing -- <file>`.
use std::time::Instant;

fn main() {
    let path = std::env::args().nth(1).expect("usage: timing <file>");
    let src = std::fs::read_to_string(&path).expect("readable UTF-8 file");
    let mb = src.len() as f64 / 1e6;

    let t = Instant::now();
    let doc = pmd_parser::parse(&src).expect("valid PMD");
    let parse = t.elapsed();

    let t = Instant::now();
    let problems = pmd_parser::check(&doc).len();
    let check = t.elapsed();

    let t = Instant::now();
    let json = pmd_parser::to_json(&doc).len();
    let to_json = t.elapsed();

    println!(
        "{mb:.1} MB  parse {parse:.1?} ({:.0} MB/s)  check {check:.1?} ({problems} problems)  json {to_json:.1?} ({json} bytes)",
        mb / parse.as_secs_f64()
    );
}
