# pmd-rs

The reference implementation of [Portable Markdown](https://github.com/portable-markdown/spec) (PMD) in Rust: a parser and checker, the layout rules, export to PDF and SVG, and a compiler from Markdown.

## Crates

| Crate | What it does |
|:--|:--|
| `pmd-parser` | Reads a PMD file, checks that it is valid, and reads and writes the layout section. It has no dependencies. |
| `pmd-font` | Reads the tables of a font file, makes smaller font files, and makes a font of boxes for characters that no font has. |
| `pmd-style` | Reads the style section and works out the style of each element. |
| `pmd-layout` | Lays a document out on pages, records and confirms the layout section, and writes the pages as PDF or SVG. |
| `pmd-compile` | Compiles a Markdown file to a PMD file. |
| `portable-markdown` | The `pmd` command, in `crates/pmd-cli`. |
| `pmd-web` | The same code as a WebAssembly module, for viewers on the web. It is not published as a crate. |

## Install

With Rust:

```
cargo install portable-markdown
```

With Node, for macOS, Linux and Windows, on x64 and arm64:

```
npm install --global @portable-markdown/cli
```

or once, `npx @portable-markdown/cli <command> <file>`. Each installs the `pmd` command. The [releases](https://github.com/portable-markdown/pmd-rs/releases) have the same binaries to download. How a release is made is in [`RELEASING.md`](RELEASING.md).

## The specification

The specification and the sample documents are in the `spec` directory, which is the [`spec`](https://github.com/portable-markdown/spec) repository as a submodule. The tests read the samples from there, so clone with it:

```
git clone --recurse-submodules https://github.com/portable-markdown/pmd-rs.git
```

In a clone without it, run `git submodule update --init`.

## Use

```
pmd <command> <file> [<output>] [<name>=<value>...]
```

From a clone, `cargo run --release -p portable-markdown -- <command> ...` runs the same.

| Command | What it does |
|:--|:--|
| `check` | Reports whether the file is valid PMD. If it has a layout section, also whether that is the layout of the document. |
| `json` | Prints the document's structure as JSON. |
| `layout` | Prints the layout section that the document's layout gives. |
| `record` | Writes the file to `<output>` with its layout in the layout section. |
| `pdf` | Writes the pages as the PDF file `<output>`. |
| `svg` | Writes each page as an SVG file into the directory `<output>`. |
| `recalc` | Writes the file to `<output>` with every cell that a formula is about holding what the formula gives. |
| `fill` | Writes the file to `<output>` with each form field `<name>` holding `<value>`: `pmd fill form.pmd filled.pmd email=ada@example.org day-1=yes`. `<name>=` empties a field. |
| `compile` | Writes a Markdown file as the PMD file `<output>`: `pmd compile notes.md notes.pmd`. A third argument is a style sheet to use in place of the built-in one. |

`pdf` and `svg` paint from the layout section if the file has one, and write nothing unless it is the layout of the document: a section that no longer fits, after a change made by hand, would show what the document does not say. `pmd pdf --as-recorded <file> <output>`, and the same for `svg`, paints the section as it is and does not check it. `recalc` and `fill` record the layout again if the file has a layout section, and write nothing if the file they would write is not valid.

`<output>` may be `<file>` itself, or another file that is there already. It is replaced only when the new one is whole: if the disk is full, the old one stays as it was.

## From Markdown

`pmd compile notes.md notes.pmd` reads CommonMark with pipe tables, struck text, task lists and footnotes, and writes the same document in the stricter syntax of PMD: `#` headings, `*` emphasis, `-` bullets, links with their targets in place, exact indentation.

- **Meta:** the front matter, between two `---` lines at the top, gives the meta entries. With no `title` there, the first heading of level 1 is the title.
- **Images:** an image named by a path is embedded. An image at a URL is left as a link.
- **Links:** a link to a heading by the name GitHub gives it, such as `#getting-started`, gives that heading its id. So does a link to a place that HTML names, as in `<a name="install"></a>`: the heading that the name is in or above has the id, or else the text there has it, in a `:span`. An id can have letters of every script, so a heading `Für alle` gets `für-alle`. A link to another file is left as its text. An address that the text holds as it is, such as `https://example.org`, `www.example.org` or `me@example.org`, is written as a link, as GitHub Flavored Markdown reads it.
- **Fonts:** the built-in style embeds the faces the text needs of Noto Serif and Noto Sans Mono, cut down to Latin text. The characters they lack come from whole Noto fonts that the program holds: more Latin letters, Greek, Cyrillic, mathematics, arrows, box drawings, symbols, and emoji in one colour. The file gets a small font with only those it uses. A style sheet given as the third argument takes the place of the built-in one, and the font files it names with `url(<path>)` are embedded.
- **Characters without a font:** no built-in font has those of Chinese, Japanese and Korean. The page shows a box with the number of the character, such as 7D19 for `紙`, and a note names the character and its lines. One that is not to be seen, such as a variation selector, has a note and no box. The text of the file keeps the character.
- **Hidden text:** some characters show on no page and can still spell a sentence for a program to read. Three or more of them in a row are left out, and so is each of the tag characters U+E0000 to U+E007F that is not in the emoji of a flag. A note says how many they were and what they spell. An SVG image loses them too, and a style sheet that has some is refused.
- **Control characters:** no page shows one, and a terminal obeys some of them. A PMD file has none but the tab and the line feed, so `�` stands for each of the others, with a note. A style sheet that has one is refused.
- **What PMD has no syntax for:** HTML is not valid in a PMD file. It is kept as the text it is, with a backslash before each `<`, apart from comments, which are left out, `<br>`, which is a line break, and an `<a>` that names a place. Math is kept as text too.

What the compiler leaves out or changes is printed as a note with its line. A file that would not be valid PMD, or that cannot be laid out, is not written, and the error names the line of the Markdown. A text cannot be laid out if some of it is in a script that the layout does not support, such as Arabic, or if the fonts of your style sheet lack one of its characters. Each of these characters is named once, with the first line that has it.

## On the web

The `pmd-web` crate compiles to a WebAssembly module that imports nothing:

```
cargo build -p pmd-web --target wasm32-unknown-unknown --release
```

The module is `target/wasm32-unknown-unknown/release/pmd_web.wasm`. rustup installs the target, which `rust-toolchain.toml` names, and `just wasm` runs the same build.

The repository of the same name, [`pmd-web`](https://github.com/portable-markdown/pmd-web), builds on it: JavaScript that opens a file with the module, and the `<pmd-view>` element, which shows a file on a web page. The site at [portablemarkdown.com](https://portablemarkdown.com) is the [`site`](https://github.com/portable-markdown/site) repository.

## Tests

```
just check
```

That checks the formatting with `cargo fmt --all --check`, runs clippy with `cargo clippy --workspace --all-targets --locked -- -D warnings`, the tests with `cargo nextest run --workspace --locked`, the examples in the documentation with `cargo test --doc --workspace --locked`, and `cargo deny check` on the dependencies (`deny.toml`), builds the WebAssembly module, and stops at the first that fails. `just --list` gives a recipe for each, such as `just test`. It needs [`just`](https://github.com/casey/just), [`cargo-nextest`](https://nexte.st) and [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny). `rust-toolchain.toml` pins the Rust that cargo uses here, 1.100.1, with clippy and rustfmt. GitHub runs the same check on every push and pull request (`.github/workflows/check.yml`).

The layout of each sample is recorded in `crates/pmd-layout/tests/recorded`. After a deliberate change to the layout rules, record them again with `PMD_BLESS=1 cargo test -p pmd-layout recorded_layout`.

How the parser reads each example of the CommonMark specification, beside a CommonMark reader, is recorded in `crates/pmd-compile/tests/commonmark/readings.txt`. After a deliberate change to the parser, record the readings again with `PMD_BLESS=1 cargo test -p pmd-compile --test commonmark`, and look at the lines that changed: one that no longer says `same` is a step back.

## Licence

MIT. See [`LICENSE`](LICENSE).

One file of the tests is not part of that. [`crates/pmd-compile/tests/commonmark/examples.txt`](crates/pmd-compile/tests/commonmark/examples.txt) holds the Markdown of the examples of the [CommonMark specification](https://spec.commonmark.org/) by John MacFarlane, which is under the [Creative Commons Attribution-ShareAlike 4.0 International License](https://creativecommons.org/licenses/by-sa/4.0/), and so is that file.

Nor are the fonts that the compiler embeds, in [`crates/pmd-compile/fonts`](crates/pmd-compile/fonts). They are Noto fonts, under the [SIL Open Font License 1.1](crates/pmd-compile/fonts/OFL.txt).

The parser holds a table of the characters that Unicode 16.0.0 puts in its general categories of punctuation and of symbols, in [`crates/pmd-parser/src/unicode.rs`](crates/pmd-parser/src/unicode.rs). It comes from the Unicode Character Database, © Unicode, Inc., under the [Unicode License v3](https://www.unicode.org/license.txt).

It also holds the names of characters of the [HTML Standard](https://html.spec.whatwg.org/multipage/named-characters.html), in [`crates/pmd-parser/src/entities.txt`](crates/pmd-parser/src/entities.txt). The standard is © WHATWG (Apple, Google, Mozilla, Microsoft), under the [Creative Commons Attribution 4.0 International License](https://creativecommons.org/licenses/by/4.0/).
