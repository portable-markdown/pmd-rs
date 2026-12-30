# @portable-markdown/cli

The `pmd` command of [Portable Markdown](https://portablemarkdown.com) (PMD): check a PMD file, lay it out, export it to PDF or SVG, and compile Markdown to PMD.

```
npx @portable-markdown/cli compile notes.md notes.pmd
npx @portable-markdown/cli pdf notes.pmd notes.pdf
```

Or install it, and the command is `pmd`:

```
npm install --global @portable-markdown/cli
pmd check notes.pmd
```

| Command | What it does |
|:--|:--|
| `check` | Reports whether the file is valid PMD, and whether its layout section is the layout of the document. |
| `json` | Prints the document's structure as JSON. |
| `layout` | Prints the layout section that the document's layout gives. |
| `record` | Writes the file to `<output>` with its layout in the layout section. |
| `pdf` | Writes the pages as the PDF file `<output>`. |
| `svg` | Writes each page as an SVG file into the directory `<output>`. |
| `recalc` | Writes the file to `<output>` with the cells that formulas are about holding what they give. |
| `fill` | Writes the file to `<output>` with form fields filled: `pmd fill form.pmd filled.pmd email=ada@example.org`. |
| `compile` | Writes a Markdown file as the PMD file `<output>`. |

The package runs a native build of `pmd`, which npm installs for your platform: macOS, Linux and Windows, on x64 and arm64. Elsewhere, build it with Rust, `cargo install portable-markdown`, and set `PMD_BINARY` to its path.

The source, and the documentation of each command, are at <https://github.com/portable-markdown/pmd-rs>.

## Licence

MIT. The binary embeds Noto fonts, under the SIL Open Font License 1.1, and data of Unicode (Unicode License v3) and of the HTML Standard (CC BY 4.0); see the repository.
