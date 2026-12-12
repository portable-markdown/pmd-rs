# pmd-rs

The reference implementation of [Portable Markdown](https://github.com/portable-markdown/spec) (PMD) in Rust: a parser and checker, the layout rules, and export to PDF and SVG.

## Crates

| Crate | What it does |
|:--|:--|
| `pmd-parser` | Reads a PMD file, checks that it is valid, and reads and writes the layout section. It has no dependencies. |
| `pmd-style` | Reads the style section and works out the style of each element. |
| `pmd-layout` | Lays a document out on pages, records and confirms the layout section, and writes the pages as PDF or SVG. |
| `pmd-cli` | The `pmd` command. |
| `pmd-web` | The same code as a WebAssembly module, for viewers on the web. |

## The specification

The specification and the sample documents are in the `spec` directory, which is the [`spec`](https://github.com/portable-markdown/spec) repository as a submodule. The tests read the samples from there, so clone with it:

```
git clone --recurse-submodules git@github.com:portable-markdown/pmd-rs.git
```

In a clone without it, run `git submodule update --init`.

## Use

```
cargo run --release -p pmd-cli -- <command> <file> [<output>] [<name>=<value>...]
```

| Command | What it does |
|:--|:--|
| `check` | Reports whether the file is valid PMD. If it has a layout section, also whether that is the layout of the document. |
| `json` | Prints the document's structure as JSON. |
| `layout` | Prints the layout section that the document's layout gives. |
| `record` | Writes the file to `<output>` with its layout in the layout section. |
| `pdf` | Writes the pages as the PDF file `<output>`. The PDF is tagged. It says that it is PDF/UA-1 (ISO 14289-1) if the document has a title, a language and headings whose levels follow one another, and the command says what is missing if not. |
| `svg` | Writes each page as an SVG file into the directory `<output>`. |
| `recalc` | Writes the file to `<output>` with every cell that a formula is about holding what the formula gives. |
| `fill` | Writes the file to `<output>` with each form field `<name>` holding `<value>`: `pmd fill form.pmd filled.pmd email=ada@example.org day-1=yes`. `<name>=` empties a field. |

`pdf` and `svg` paint from the layout section if the file has one. `recalc` and `fill` record the layout again if the file has a layout section, and write nothing if the file they would write is not valid.

## On the web

The `pmd-web` crate compiles to a WebAssembly module that imports nothing:

```
rustup target add wasm32-unknown-unknown
cargo build -p pmd-web --target wasm32-unknown-unknown --release
```

The repository of the same name, [`pmd-web`](https://github.com/portable-markdown/pmd-web), builds on it: JavaScript that opens a file with the module, and the `<pmd-view>` element, which shows a file on a web page. The site at [portablemarkdown.com](https://portablemarkdown.com) is the [`site`](https://github.com/portable-markdown/site) repository.

## Tests

```
cargo test
```

One test is not run with the others, because it needs [veraPDF](https://verapdf.org): it checks that the PDF of each sample passes the checks for PDF/UA-1 that a program can make. Run it with `VERAPDF=/path/to/verapdf cargo test -p pmd-layout -- --ignored`.

The layout of each sample is recorded in `crates/pmd-layout/tests/recorded`. After a deliberate change to the layout rules, record them again with `PMD_BLESS=1 cargo test -p pmd-layout recorded_layout`.

## Licence

MIT. See [`LICENSE`](LICENSE).
