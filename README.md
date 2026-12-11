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
cargo run --release -p pmd-cli -- <command> <file> [<output>]
```

| Command | What it does |
|:--|:--|
| `check` | Reports whether the file is valid PMD. If it has a layout section, also whether that is the layout of the document. |
| `json` | Prints the document's structure as JSON. |
| `layout` | Prints the layout section that the document's layout gives. |
| `record` | Writes the file to `<output>` with its layout in the layout section. |
| `pdf` | Writes the pages as the PDF file `<output>`. |
| `svg` | Writes each page as an SVG file into the directory `<output>`. |

`pdf` and `svg` paint from the layout section if the file has one.

## Tests

```
cargo test
```

The layout of each sample is recorded in `crates/pmd-layout/tests/recorded`. After a deliberate change to the layout rules, record them again with `PMD_BLESS=1 cargo test -p pmd-layout recorded_layout`.

## Licence

MIT. See [`LICENSE`](LICENSE).
