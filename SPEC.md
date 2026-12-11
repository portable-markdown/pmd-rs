# Portable Markdown (PMD) 0.1

Status: draft. Anything here may change before 1.0.

A PMD file is one UTF-8 text file that holds a document's content, styles, assets, page layout and signature. A program reads its structure directly, with no extraction step, and a person can read the raw text.

Version 0.1 specifies the container and the body dialect. The style and layout sections are specified in `LAYOUT.md`, which is proposed for 0.2. The signature section is reserved: a parser keeps its text and does not interpret it.

## 1. Encoding

- UTF-8, with no byte order mark.
- Lines end with LF. A carriage return anywhere in the file is an error.
- The file extension is `.pmd`.

## 2. Container

```
%PMD-0.1
%PMD:meta
title: Example
%PMD:body
# Example

Hello.
%PMD:end
```

The first line is `%PMD-<major>.<minor>`. After it, every line that begins with `%PMD:` is a section marker, wherever it appears. Sections can therefore be found without parsing what is inside them. A section's content is the lines between its marker and the next marker.

Sections appear in this order:

| Marker | Required | Content |
|:--|:--|:--|
| `%PMD:meta` | yes | Metadata |
| `%PMD:body` | yes | The document |
| `%PMD:style` | no | How the document looks (`LAYOUT.md`) |
| `%PMD:asset <id> <media-type> <encoding>` | no, repeatable | One embedded file |
| `%PMD:layout` | no | Where layout put every word and box (section 10 of `LAYOUT.md`) |
| `%PMD:form` | no | The values of the form fields |
| `%PMD:comments` | no | What readers wrote about the document |
| `%PMD:signature <arguments>` | no | Reserved |
| `%PMD:end` | yes | Nothing. It is the last line, followed by a newline |

No content line may begin with `%PMD:`. In body text, write `\%PMD:`.

### 2.1 Meta

One `key: value` entry per line. A key matches `[a-z][a-z0-9-]*`. A value is the rest of the line, trimmed, and is not empty. Keys may repeat, and order is kept.

These keys have a fixed meaning. Any other key may be used, and has none.

| Key | Value | Entries |
|:--|:--|:--|
| `title` | The document's title. | At most one |
| `author` | One author. | Any number, one per author |
| `date` | The date of the document: `YYYY-MM-DD`, optionally followed by a time and a zone, as in `2026-10-05T14:30:00Z` or `2026-10-05T14:30:00+02:00`. | At most one |
| `lang` | The language of the body, as a language tag such as `en` or `pt-BR`. | At most one |
| `subject` | What the document is about, in a sentence. | At most one |
| `keyword` | One keyword or phrase. | Any number, one per keyword |

A date is a real calendar date. A time needs a zone. A language tag is checked for its shape only: two or three letters, then any number of parts of one to eight letters or digits, each after a hyphen.

### 2.2 Assets

An asset id matches `[a-z0-9][a-z0-9._-]*` and is unique in the file. The encoding is one of:

- `utf8`: the content is the asset's text, as written.
- `base64`: standard alphabet, padded. Line breaks are ignored.

The body refers to an asset as `asset:<id>`.

### 2.3 Form

The body can hold form fields (section 3.4). The form section holds what was filled in: one `name: value` entry per line, written as a meta entry is, with at most one entry for a name. A field with no entry is empty.

| Field | Value |
|:--|:--|
| `:field` | The text typed into it, on one line. |
| `:check` | `yes` if the box is ticked, `no` if it is not. |
| `:choice` | The `value` of the one that is chosen. |

```
%PMD:body
Name: :field{name=full-name}

:check{name=terms} I accept the terms.

Size: :choice{name=size value=s} small :choice{name=size value=l} large
%PMD:form
full-name: Ada Lovelace
terms: yes
size: l
```

Filling in a form changes the form section and nothing else. The body, the style and the assets stay the same bytes, so the pages do not move, and a program reads the answers without looking for them in the text.

### 2.4 Comments

The comments section holds what readers have to say about the document: notes, questions, replies and highlighted passages. It is written in the syntax of the body (section 3) and holds `comment` directives and nothing else, one for each comment. The content of the directive is the comment's text.

```
%PMD:comments
::: comment {#c1 at=12 quote="up 12%" by="Sam Lee" date=2026-10-06}
Is this before or after returns?
:::

::: comment {re=c1 by="Jane Doe" date=2026-10-07}
After returns. See [the method](#method).
:::

:: comment {at=3 quote="every region" by="Sam Lee"}
```

| Attribute | Meaning |
|:--|:--|
| `by` | Who wrote the comment. Every comment has one. |
| `date` | When it was written, as the `date` meta key is written. |
| `at` | The comment is about the block that starts on this line of the body. Line 1 is the line after `%PMD:body`. Where several blocks start on one line, as a list and the first paragraph of its first item do, it is the innermost of them. |
| `quote` | The comment is about this passage of the block named by `at`: the first place where the block's text has exactly these characters. A viewer highlights the passage. |
| `re` | The comment is a reply to the comment with this id. A reply has no `at` and no `quote`. |

A comment with neither `at` nor `re` is about the whole document. A comment with no content, written as a leaf directive, is a highlight when it has a `quote`.

A `quote` needs a block that is a paragraph, a heading or a table. In a table, the cells are searched one after another, the header row first, and the passage is in the first cell that has it. The text of a paragraph, a heading or a cell is:

- the characters of its text and of its code spans, without any markup;
- with every run of spaces, tabs and line ends as one space, and no space at the start, at the end, or on either side of a hard break;
- with a hard break as a line feed (U+000A);
- with each image, form field and page reference as one object replacement character (U+FFFC).

A quote holds neither of those two characters, so a passage never runs across a hard break, an image, a field or a page reference.

Comments are a layer over the document. Adding, changing or removing one changes the comments section and nothing else, and no comment moves a line or a page. A comment cannot hold a form field or a page reference.

## 3. Body

The body is a strict subset of CommonMark, plus tables, attributes and directives. Every body has exactly one reading. Where Markdown habits commonly produce something other than what the author meant, PMD reports an error instead of guessing.

### 3.1 Blocks

A block starts at the first column of its container. Blank lines separate blocks.

| Block | Syntax |
|:--|:--|
| Heading | `#` to `######`, a space, then text. An attribute block may end the line. |
| Paragraph | Consecutive lines of text. |
| Code block | Three or more backticks and an optional info string, closed by a line of the same number of backticks. |
| Quote | Lines beginning with `>`. The content is blocks. |
| Bulleted list | Items beginning with `- `. |
| Ordered list | Items beginning with one to nine digits and `. `. The first number is the list's start. |
| Table | Rows that start and end with a pipe. One row is a delimiter row such as `\|:--\|--:\|`, which sets the column count and alignment. The rows above it are header rows, and there is at least one. An attribute block may follow the last pipe of any other row. |
| Rule | A line that is exactly `---`. |
| Directive | `::: name {attributes}`, closed by a line of three or more colons. The content is blocks. Directives nest. |
| Leaf directive | `:: name {attributes}` on one line, with no content. |

Rules that differ from CommonMark:

- **List items:** content after the first line is indented by exactly the width of the item's marker: two spaces under `- `, three under `1. `. There is no lazy continuation.
- **Indentation:** any other indented line is an error (`bad-indent`). There are no indented code blocks.
- **List markers:** a line beginning with `* ` or `+ ` is an error (`bad-list-marker`).
- **Paragraphs:** a paragraph ends at a blank line or at the start of any other block. An ordered list interrupts a paragraph only if it starts at 1.
- **Tables:** a table starts at a line that begins with a pipe, if every line after it begins with one down to a delimiter row. The first such row is the delimiter row, and a later row of dashes is a row like any other. Every row has the same number of cells as the delimiter row. Write a literal pipe in a cell as `\|`.

Directive names match `[a-z][a-z0-9-]*`, for inline directives too (section 3.3). The set is open. Sections 3.4 and 3.5 give a meaning to a few names, and any other name has none. The samples use `figure`, `note` and `page-break`.

### 3.2 Attributes

`{#id .class key=value key="quoted value"}`, on one line. At most one id. Keys are unique. A value with no quotes around it has no spaces, quotes or braces. In a quoted value, `\"` and `\\` are escapes. The block ends at the first closing brace outside a quoted value. A heading's trailing block that is not valid attribute syntax is part of the heading's text.

One key has a fixed meaning wherever an attribute block is allowed: `lang` gives the language of the element's content as a language tag, checked as the `lang` meta key is. It holds for everything inside the element until an element inside it sets another. Content outside any such element is in the language of the `lang` meta key, and in no stated language if there is none.

```
::: quote {lang=fr}
Longtemps, je me suis couché de bonne heure.
:::

The motto is :span[liberté, égalité, fraternité]{lang=fr}.
```

### 3.3 Inlines

| Inline | Syntax |
|:--|:--|
| Emphasis | `*text*` |
| Strong | `**text**` |
| Code | Text between runs of the same number of backticks. |
| Link | `[text](target)` |
| Image | `![alternative text](asset:id)` |
| Inline directive | `:name[content]{attributes}`. Either part may be left out, but not both. |
| Hard break | A backslash at the end of a line. |
| Escape | A backslash before any ASCII punctuation character. |

- **Emphasis:** a run of asterisks can open if the next character is not whitespace, and can close if the previous one is not. Runs pair by CommonMark's delimiter algorithm, including its rule of three. Unpaired asterisks are text.
- **Targets:** a target contains no whitespace and has no title. Parentheses in it are balanced, nested at most eight deep, or escaped.
- **Inline directives:** the name follows the colon directly, and the bracket or the attribute block follows the name directly. After `[content]`, an attribute block may follow the closing bracket directly. The content is inlines, and the brackets pair as a link's do. A colon that comes straight after a letter, a digit or another colon starts no directive, so `10:30[a]` and `a::b[c]` are text. So is a colon whose name has neither part after it, as in `:name`. An attribute block that is not valid attribute syntax is text.
- **Precedence:** code spans bind tightest, then links, images and inline directives, then emphasis.
- **Line ends:** a line end inside a paragraph is a soft break. Spaces around it are dropped.

### 3.4 Directives with a meaning

| Directive | Meaning |
|:--|:--|
| `:page{of=<id>}` | A page reference. It stands for the label of the page on which the element with that id starts, such as `12` or `iv`. It has no content. |
| `:field{name=<name>}` | A form field for one line of text. |
| `:check{name=<name>}` | A form field that is a box to tick. |
| `:choice{name=<name> value=<value>}` | One option of a form field. The choices with one name are a group, and at most one of a group is chosen. |

A page reference has no text of its own in the file: the label comes from layout, by the rules of `LAYOUT.md`. A program that reads the body without laying it out still learns which element the reference points to.

A form field has no content. Its `name` matches `[a-z][a-z0-9-]*`, as a meta key does, and its value is in the form section (section 2.3). The text that tells a reader what to fill in is ordinary text beside the field.

### 3.5 The table directive

A `table` directive holds one table, and says about it what the rows cannot: what each column holds, which columns are headers, and what the table is called. The directive's id and classes are the table's.

```
::: table {#lines header-columns=1}
:: column {name=item}
:: column {name=qty type=number}
:: column {name=price type=number decimals=2 unit=EUR}
:: column {name=net type=number decimals=2 unit=EUR}

| Item | Qty | Unit price | Net |
|:--|--:|--:|--:|
| Paper, A4 | 12 | 4.50 | 54.00 |
| Toner | 20 | 61.90 | 1238.00 |

Order lines, net of VAT.
:::
```

The directive holds, in this order, and nothing else (`bad-table`):

- **Columns:** `column` leaf directives, one for each column of the table, in the order of the columns. There may be none at all.
- **Table:** exactly one table.
- **Caption:** one paragraph, before the table or after it.

The `header-columns` attribute of the directive says how many columns, counted from the first, hold the headers of their rows. It is a whole number from 0, which is the default, to the number of columns.

A `column` line has these attributes, all optional. It may have classes. It has no id and no other attribute (`bad-column`).

| Attribute | Value |
|:--|:--|
| `name` | A name for the column, matching `[a-z][a-z0-9_]*`. No two columns of a table have the same name. |
| `type` | What the column's cells hold: `text`, which is the default, `number` or `date`. |
| `decimals` | For a number column, how many digits each number has after its decimal point: 0, which is the default, to 9. |
| `unit` | For a number column, what its numbers measure, such as `EUR`, `kg` or `%`. PMD 0.1 does not interpret it. A currency is best given by its ISO 4217 code, and another unit by its UCUM code. |
| `is` | For a number column, the formula that its cells follow, as described under Formulas below. |

A column's type holds for its cells in the rows below the delimiter row. Header rows are text in every column. A cell that breaks these rules is an error (`bad-cell`):

- **Text:** inlines, as in any table.
- **Number:** the cell is empty, or it holds one number and nothing else, written in the only way this section allows: `-` if the number is below zero, the digits before the decimal point, and then, if `decimals` is not 0, a point and exactly `decimals` digits. There is at least one digit before the point, and no zero before it unless it is the only digit. There is no `+`, no space, no separator between groups of digits and no exponent. Zero has no `-`. The number has at most 18 digits in all. With two decimals, `1238.00`, `-0.05` and `0.00` are numbers, and `1238`, `1,238.00`, `.50` and `-0.00` are not.
- **Date:** the cell is empty, or it holds one date and nothing else, written as the `date` meta key is.

A number or a date is written as plain text: no emphasis around it and no escapes in it. A program can therefore read a typed column from the rows as they are written, and two tables with the same numbers have the same bytes. What a number looks like on the page, such as its decimal mark, is a matter of style (`LAYOUT.md`).

#### Joined cells

A cell can take the room of several places of the table, across columns, down rows, or both. Each of the other places it takes holds only `<`, which joins the cell before it in its row, or only `^`, which joins the cell above it in its column.

```
::: table {header-columns=1}
| Region | 2025 | <   | 2026 | <   |
| ^      | Net  | VAT | Net  | VAT |
|:--|--:|--:|--:|--:|
| North  | 120  | 26  | 140  | 31  |
| South  | 80   | 18  | no figures | < |
:::
```

Here `Region` is two rows tall, each year is two columns wide, and so is `no figures`.

- **Where:** only in the table of a `table` directive. In a table with no directive around it, a cell that holds `<` or `^` holds that text.
- **As text:** in a `table` directive, a cell that is to show `<` or `^` and nothing else is written with an escape: `\<` or `\^`.
- **Chains:** a place that joins a place which itself joins a cell belongs to that cell. A cell two columns wide and two rows tall has `<` after it, and below it a `^` followed by a `<` or by another `^`.
- **Shape:** the places of a cell make a rectangle with the cell in its first row and first column (`bad-table`). A `<` is never the first cell of a row (`bad-table`).
- **Header rows:** no cell is partly in the header rows and partly below them. A `^` is neither in the first header row nor in the first row below the delimiter row (`bad-table`).
- **Types and formulas:** a place that joins a cell holds no text, no number and no date. A formula reads it as an empty cell, and a column's formula is not about it. A cell that takes several columns is held to the type of the first of them, and takes its alignment and classes from that column's line.

#### Formulas

A formula says how a number follows from other numbers of its table. The number is still written in its cell, so a program that shows the document works nothing out. The formula is a claim about the number, and a checker confirms it: a cell that does not hold what its formula gives is an error (`wrong-value`).

```
::: table
:: column {name=item}
:: column {name=qty type=number}
:: column {name=price type=number decimals=2 unit=EUR}
:: column {name=net type=number decimals=2 unit=EUR is="qty * price"}

| Item | Qty | Unit price | Net |
|:--|--:|--:|--:|
| Paper, A4 | 12 | 4.50 | 54.00 |
| Toner | 20 | 61.90 | 1238.00 |
| Subtotal | | | 1292.00 | {name=subtotal is="sum(above)"}
| VAT 22% | | | 284.24 | {name=vat is="round(subtotal * 0.22, 2)"}
| Total | | | 1576.24 | {is="subtotal + vat"}
:::
```

A formula is the value of an `is` attribute, in one of two places:

- **On a `column` line:** the formula of a number column. It is about the column's cell in every row below the delimiter row that has no formula of its own.
- **In the attribute block that ends a row:** the formula of a row below the delimiter row. It is about every cell of the row that is in a number column and is not empty. Such a row may also have a `name`, which matches `[a-z][a-z0-9_]*`. No two rows of a table have the same name, and no row has the name of a column (`bad-table`).

A header row has no `name` and no `is` (`bad-table`). A row has a formula only in a `table` directive with `column` lines (`bad-formula`).

A formula is written by this grammar. Spaces may stand between its parts, but not inside a number or a name.

```
formula  = term { ( "+" | "-" ) term }
term     = factor { ( "*" | "/" ) factor }
factor   = "-" factor | number | cell | function | "(" formula ")"
number   = digits [ "." digits ]
cell     = name [ "@" name ]
function = ( "sum" | "count" | "min" | "max" ) "(" "above" ")"
         | "abs" "(" formula ")"
         | "round" "(" formula "," digit ")"
```

A `cell` names one cell, which must be in a number column:

- **In a column's formula,** `name` is the cell of the column with that name, in the row being checked.
- **In a row's formula,** `name` is the cell of the row with that name, in the column being checked.
- **In both,** `column@row` is the cell of that column in that row.

`above` is for a row's formula only. It stands for the cells of the column being checked, in the rows above the formula's row: back to the row after the nearest row above that has a formula, or to the first row below the delimiter row. In the example, the subtotal sums the two order lines.

The value of a formula is worked out exactly:

- **Numbers:** every value is a fraction, so `1 / 3 * 3` is exactly 1. A number written in a formula has at most 18 digits. Written in lowest terms, the numerator and the denominator of every value are below 10^18, the values in the middle of a formula included.
- **No value:** a cell that is empty has no value. A formula that reads one has no value, and neither has one that divides by zero.
- **Functions:** `sum` adds the cells of `above` that are not empty, and is 0 if there are none. `count` is how many there are. `min` and `max` are the least and the greatest of them, and have no value if there are none. `abs(x)` is `x` without its sign. `round(x, n)` is `x` rounded to `n` decimals.
- **Rounding:** a formula's value is rounded once, at the end, to the `decimals` of the column of the cell being checked. A value exactly half way between two numbers goes to the one further from zero, so 0.125 is 0.13 with two decimals and -0.125 is -0.13. `round` rounds the same way.

The cell must then hold exactly the rounded value, written as this section writes numbers. If the formula has no value, the cell must be empty. A formula that cannot be read, or that names a cell the table does not have, is an error (`bad-formula`). So is one that meets a number too large, in a value or in a rounded result of more than 18 digits.

A formula reads the numbers as the cells hold them, not as other formulas would give them. In the example, the VAT is checked against the subtotal that the file states, and the subtotal against the two lines above it. Each cell is therefore checked by itself: no formula has to be worked out before another, and a document is valid exactly when every stated number agrees with its formula. Because every cell holds a number that is already rounded, a sum of cells never differs from its total by a rounding error.

### 3.6 Not in 0.1

Raw HTML, setext headings, `~~~` fences, `_` emphasis, link titles, reference links, autolinks, footnotes, strikethrough, task lists and math. Text that uses their syntax is read as plain text.

## 4. Validity

A file that parses is valid when all of these also hold:

- **Ids:** no two headings, directives or table rows share an id, inline directives included (`duplicate-id`). The ids of comments count with those of the body.
- **Images:** every image target is `asset:<id>` (`external-image`).
- **Assets:** every `asset:<id>` target names an asset in the file (`unknown-asset`), and every base64 asset decodes (`bad-base64`).
- **Meta:** a key that allows one entry has at most one, a `date` is a date, and a `lang` is a language tag (`bad-meta`).
- **Attributes:** a `lang` attribute is a language tag (`bad-attribute`).
- **Internal links:** every `#id` target names an id in the body (`unknown-id`).
- **Fields:** every `field`, `check` and `choice` inline directive has a `name` and no content, and a `choice` has a `value`. A name belongs to one `field`, to one `check`, or to the `choice`s of one group, whose values all differ (`bad-field`).
- **Form:** every entry of the form section names a field of the body, and no name has two entries. The value of a check is `yes` or `no`, and the value of a group of choices is the `value` of one of them (`bad-form`).
- **Comments:** the comments section follows the rules of section 2.4: only `comment` directives, each with a `by`, a `date` that is a date, an `at` that names a line where a block starts, a `quote` that is in that block's text, and a `re` that names another comment (`bad-comment`). Links and images in a comment are checked as those of the body are.
- **Tables:** every `table` directive follows the rules of section 3.5: what it holds, how its rows are named and how its cells are joined (`bad-table`), its `column` lines (`bad-column`) and the cells of its typed columns (`bad-cell`).
- **Formulas:** every formula follows the grammar of section 3.5 and names cells its table has (`bad-formula`), and every cell that a formula is about holds what the formula gives (`wrong-value`).
- **Layout:** a layout section is written as section 10 of `LAYOUT.md` says (`bad-layout`), for a layout version the program knows (`unsupported-layout`), and the faces and images it names are assets of the file (`bad-layout`). Whether it is the layout of the document is for a program that lays the document out (`stale-layout`).
- **Page references:** every `page` inline directive has an `of` attribute and no content (`bad-directive`), and its `of` names an id in the body (`unknown-id`).
- **Other links:** every other target has a URL scheme (`relative-link`).

## 5. Limits

- Quotes, list items and directives nest at most 32 deep (`too-deep`).
- Emphasis, links and inline directives nest at most 32 deep. Deeper markers are text.
- A formula is at most 255 bytes long, and its brackets and minus signs nest at most 32 deep (`bad-formula`).

## 6. Open questions

- **Name:** "Portable Markdown", PMD for short, with the extension `.pmd`. Other formats have used the extension, among them Adobe PageMaker documents, so the first line of the file identifies a PMD file, not the extension alone.
- **Binary assets:** base64 adds a third to their size. A binary tail after the text would be smaller, but the file would no longer be plain text.
- **Canonical form:** the exact bytes a signature covers. A form is often filled in after its author signed it, so a signature must be able to cover the document without the form section, and a second one the document with it.
- **More fields:** text of several lines, dates, lists to pick from, and fields that must be filled in.
- **Comments and edits:** a comment finds its block by the line it starts on, so editing the body can leave comments pointing at the wrong block or at none. The checker reports those whose line or quote no longer matches. Whether a comment should also be able to name an id, which survives edits, is open.
- **Formulas:** conditions, a reference to the row before, which a running balance needs, and sums over rows chosen by name. Whether a total may differ from its formula by a stated tolerance, as some invoicing rules allow, or must always state its rounding difference in a row of its own, as 0.1 requires.
- **Units:** a column's `unit` is kept but not checked, and nothing is shown from it.
- **Table data:** whether a table's rows may also be given as CSV, for tables that a program writes and nobody reads in the source. 0.1 has pipe rows only, so that there is one way to write a table.
- **Style and layout:** `LAYOUT.md` is a draft of the style language and layout rules, proposed for 0.2.
- **Layout and later changes:** filling in the form or adding a comment makes the layout section stale. Whether the records that come from those two sections should stand apart from the rest, so that a signature can cover the rest, is open.
