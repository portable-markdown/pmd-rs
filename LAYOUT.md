# PMD style and layout

Status: draft, proposed for PMD 0.2. The `pmd-layout` crate implements it for left-to-right text.

This document specifies the `%PMD:style` section and the rules that turn a body and its style into pages. `SPEC.md` specifies the container and the body.

## 1. Goal

Layout is a pure function of the file's bytes and the layout version. Two renderers given the same file produce the same pages, with every line and page break in the same place and every box at the same coordinates.

The guarantee covers geometry, not the colour of each pixel. Renderers may smooth the edges of glyphs and lines differently, and may decode a lossy image with small differences.

Four rules make that possible:

- **Nothing comes from outside the file.** Fonts and images are embedded assets. There are no system fonts and no fallback fonts.
- **All arithmetic is on integers.** Lengths are whole numbers of units, and every division states how it rounds. Floating point is never used.
- **Reference data is pinned.** Unicode properties come from Unicode 16.0.0. A later layout version may move to a later Unicode version.
- **Nothing is worked around.** Where a browser would substitute or guess, PMD reports an error or follows one stated rule.

The layout model is deliberately small: one column of blocks, flowing down pages of one size. Text runs horizontally, from left to right or from right to left. There are no floats, no positioned boxes, no multi-column layout, no footnotes and no vertical text.

### 1.1 Layout version

The rules in this document are layout version 1. The layout version is separate from the file format version, so that a file laid out under older rules can still be verified after the rules change. A file records the layout version it was laid out with in its `%PMD:layout` section (section 10).

### 1.2 Who implements what

| Role | What it needs from this document |
|:--|:--|
| Reader | Nothing. A program that wants the content parses the body and ignores style. |
| Compiler | Everything. It runs layout and records the result in the layout section (section 10). |
| Verifier | Everything. It runs layout again and compares the result with the recorded one. |
| Viewer | Fonts, shaping (section 6.4), measuring (section 6.5) and the layout section. It paints each word and box where the section says. It does not read the style section, and it does not break lines, size boxes or cut pages. |

## 2. Units

One unit is 1/1000 of a point, and a point is 1/72 of an inch. Every computed length is a whole number of units.

| Written unit | Units |
|:--|:--|
| `pt` | 1000 |
| `in` | 72000 |
| `px` | 750 |
| `mm` | 360000/127 |
| `cm` | 3600000/127 |
| `em` | The element's computed `font-size`. For `font-size` itself, the parent's. |
| `%` | A fraction of the reference length given for the property. |

A number has at most four decimal places. A written length is converted exactly and then rounded half up to a whole unit. Unless a rule says otherwise, every division in this document rounds half up.

## 3. Style section

The style section uses CSS syntax and a closed subset of CSS. Anything outside the subset is an error (`bad-style`): an unknown property, an unknown selector form or a value a property does not accept. It is never ignored, because ignoring it would let two renderers disagree.

```css
@font-face { font-family: "Source Serif"; src: url(asset:serif-regular); font-weight: 400; font-style: normal; }
@font-face { font-family: "Source Serif"; src: url(asset:serif-bold); font-weight: 700; font-style: normal; }

@page { size: A4; margin: 25mm; @bottom-center { content: counter(page) " / " counter(pages); } }

body { font-family: "Source Serif"; font-size: 11pt; }
h1.cover { font-size: 28pt; break-after: page; }
note { border-inline-start: 2pt solid #2e6e5a; padding-inline-start: 10pt; }
```

### 3.1 Elements

Style applies to a tree of elements built from the body.

| Body construct | Element |
|:--|:--|
| The whole body | `body` |
| Heading of level 1 to 6 | `h1` to `h6` |
| Paragraph | `p` |
| Code block | `pre` |
| Quote | `blockquote` |
| Bulleted list, ordered list, list item | `ul`, `ol`, `li` |
| Table, row, header cell, other cell | `table`, `tr`, `th`, `td` |
| `table` directive, its caption | `table`, `caption` |
| Rule | `hr` |
| Directive, leaf directive | An element named after the directive |
| Emphasis, strong, code span, link, image | `em`, `strong`, `code`, `a`, `img` |
| Inline directive | An element named after the directive |

Three inline directives are form fields, and their elements are `field`, `check` and `choice` (section 5.1).

A header cell is a cell of a header row, or of one of the header columns that a `table` directive names.

An element takes its id and classes from its attribute block, and a table row from the block that ends it. A cell has the classes of its column's `column` line, if the table has such lines, so `td.amount` selects the cells of a column that has the class `amount`. A `table` directive and the table it holds are one element, so a table gets its id and classes from the directive, and a table with no directive has none. Any other directive, and any inline directive, may not use the name of another element in this table (`reserved-name`).

Every element has a fixed role: `em`, `strong`, `code`, `a`, `img` and the element of an inline directive are inline, and every other element is a block. There is no `display` property. One name may serve a directive and an inline directive. A selector with that name matches both, and each takes from the rule the properties that apply to its role.

### 3.2 Selectors

A selector is a type (`p`), a class (`.wide`), an id (`#intro`), a compound of those (`h1.cover`), or compounds joined by the descendant combinator (`blockquote p`). Selectors may be grouped with commas. There are no pseudo-classes, pseudo-elements or attribute selectors.

Specificity is counted as in CSS: ids, then classes, then types. Between rules of equal specificity the later one wins. The default stylesheet (section 9) comes before the document's style. There is no `!important`.

### 3.3 Properties

| Property | Values | Inherited |
|:--|:--|:--|
| `font-family` | One or more quoted family names, in order of preference | yes |
| `font-size` | Length, or a percentage of the parent's font size | yes |
| `font-weight` | `100` to `900` in hundreds, `normal` (400), `bold` (700) | yes |
| `font-style` | `normal`, `italic` | yes |
| `font-feature-settings` | `normal`, or a list such as `"tnum", "liga" 0` | yes |
| `line-height` | A number that multiplies the font size, or a length | yes |
| `color` | `#rgb` or `#rrggbb` | yes |
| `direction` | `ltr`, `rtl` | yes |
| `text-align` | `start`, `end`, `center`, `justify` | yes |
| `text-indent` | Length | yes |
| `text-decoration` | `none`, `underline` | yes |
| `orphans`, `widows` | A whole number of at least 1 | yes |
| `list-style-type` | `disc`, `decimal`, `none` | yes |
| `number-decimal`, `number-minus` | A quoted mark (section 7.3) | yes |
| `number-group` | `none`, or a quoted mark (section 7.3) | yes |
| `background-color` | A colour, or `transparent` | no |
| `margin-top`, `margin-bottom` | Length | no |
| `margin-inline-start`, `margin-inline-end` | Length, or `auto` on a block with a width | no |
| `padding-top`, `-bottom`, `-inline-start`, `-inline-end` | Length | no |
| `border-top`, `-bottom`, `-inline-start`, `-inline-end` | `none`, or `<length> solid <colour>` | no |
| `width` | `auto`, a length, or a percentage of the container's content width | no |
| `height` | `auto`, or a length. Images only | no |
| `break-before`, `break-after` | `auto`, `page`, `avoid` | no |
| `break-inside` | `auto`, `avoid` | no |
| `page-label` | A counter style, optionally followed by the number of the first page (section 3.7) | no |

A colour is in the sRGB colour space, with two hexadecimal digits each for red, green and blue. `#rgb` is short for `#rrggbb` with each digit doubled.

`margin` and `padding` are accepted as shorthands, with one value for all four sides, or two values: the first for top and bottom, the second for start and end. `border` sets all four sides.

`direction`, margins, padding, borders, `width`, the break properties and `page-label` apply to blocks only, except that `width` and `height` apply to `img`, and `width`, borders and start and end padding apply to form fields (section 5.1). Table rows and cells have no margins and no `width`. On a table row, `background-color` is the only one of these properties that applies.

A `line-height` given as a number is inherited as that number, so each element multiplies its own font size.

### 3.4 Start and end

Horizontal properties are named by start and end, not by left and right. An element's start side is the left when its `direction` is `ltr`, and the right when it is `rtl`. There are no left and right properties, so one stylesheet serves both directions.

`direction` is normally set once, on `body`. Positions in the finished layout are physical: they are measured from the top left corner of the page.

### 3.5 Fonts

A font is an embedded asset with the media type `font/ttf` or `font/otf`. An `@font-face` rule names it with `src: url(asset:<id>)` and gives it a family, a weight and a style.

- **Outlines:** TrueType or CFF outlines only. A variable font, a font collection or a colour font is an error (`bad-font`).
- **Matching:** an element uses the face whose family, weight and style match exactly. Bold and italic are never synthesised. If no listed family has a matching face, it is an error (`no-font`).
- **Fallback:** for each character, the first family in `font-family` whose matching face has a glyph for it is used. If none has one, it is an error (`missing-glyph`).
- **Subsetting:** a compiler should subset each font to the glyphs the document uses. Layout does not depend on whether it does.

### 3.6 Pages

`@page` sets `size` and `margin`, which are the same on every page.

- **Physical sides:** page margins and margin boxes use left and right, because paper does not change with the text's direction. `margin` takes one to four lengths, as in CSS.
- **Size:** `A4`, `A5`, `letter` or `legal`, optionally followed by `landscape`, or two lengths for width and height.
- **Margin boxes:** `@top-left`, `@top-center`, `@top-right`, `@bottom-left`, `@bottom-center` and `@bottom-right` each hold one line of text. A margin box is written inside `@page`.
- **First page:** `@page :first` holds margin boxes only. On the first page, a box it declares is used in place of the general box in the same position.
- **Later rules:** a margin box declared again replaces the earlier one whole. A later `size` or `margin` replaces the earlier value.

A margin box has a `content` and may set these text properties: `font-family`, `font-size`, `font-weight`, `font-style`, `font-feature-settings`, `line-height`, `color` and `text-decoration`. Any other property is an error. A margin box takes the rest of its text style from `body`, and its `em` is the font size of `body`.

`content` is `none`, or one or more of these parts, separated by spaces and joined with nothing between them:

| Part | Gives |
|:--|:--|
| `"text"` | The text between the quotes. It may not contain a double quote, a backslash or a line end. Its spaces are kept. |
| `counter(page)` | The number of the page (section 3.7). |
| `counter(pages)` | The number of the last page numbered in one run with the page. In a document with no `page-label`, that is the number of pages. |
| `meta(<key>)` | The first value of that key in the meta section. A key the document does not have is an error (`unknown-meta`). |

A counter may name a style: `counter(page, lower-roman)`. The styles are `decimal`, `lower-roman` and `upper-roman`. A counter that names none is written in the style of the page's label. A number above 3999 is written in decimal in every style.

The content is laid out as one line of left-to-right text by the rules of section 6, with no line breaking. The line is as tall as the box's `line-height`, and it is centred vertically in its margin: the top margin for the `top` boxes, the bottom margin for the others. Halving the spare height rounds down.

Left boxes start at the content area's left edge, right boxes end at its right edge, and centre boxes are centred on it, with halving rounded down. A line wider than the content area is reported as a warning (`overfull-line`). Boxes on the same side are not kept from overlapping.

Margin boxes are painted after the body and never affect its flow, so the number of pages is known before any of them is laid out.

### 3.7 Page labels

Every page has a number and a label. The label is the number written in a counter style, and it is what a reader sees: in a margin box, in a page reference (section 8.4) and in a viewer. Without a `page-label`, the pages are numbered from 1 and labelled in `decimal`.

`page-label` on a block starts a new run of pages at the page that holds the block's anchor (section 4.1). That page takes the number the property gives, or 1 if it gives none. Each page after it takes the next number. All of them are labelled in the property's style, until another run starts. If several such blocks have their anchors on one page, the last of them in the body decides.

```
front { page-label: lower-roman; }
main { break-before: page; page-label: decimal 1; }
```

The number is a whole number from 1 to 999999.

## 4. Boxes

Each block element produces a box with a content area, padding, a border and margins. The page's content area is the page minus its margins, and it contains the `body` box.

- **Width:** a block's content width is its container's content width minus its own horizontal margins, borders and padding, unless `width` sets it.
- **Narrow blocks:** a block with a `width` sits at the start side of its container, by the container's direction. Free horizontal space goes to whichever of `margin-inline-start` and `margin-inline-end` is `auto`, and is split equally if both are. Halving rounds down, and the end margin takes the remainder.
- **Vertical spacing:** the space between two neighbouring blocks is the larger of the first block's `margin-bottom` and the second's `margin-top`.
- **Trimmed margins:** the `margin-top` of a container's first block and the `margin-bottom` of its last block are dropped. Margins never pass through a container's edge.
- **Height:** a block's content height is the sum of what it contains. There is no `height` property for blocks.

Borders are drawn inside the box's border area. Backgrounds cover the content and padding areas.

### 4.1 Anchors

Every element with an id has an anchor: the point on a page where the element starts. A viewer goes there when a link to `#id` is followed, and a page reference (section 8.4) gives the label of the page it is on.

- **Blocks:** the anchor is the top corner of the block's border box, on its start side, on the page where the box starts. A table with a caption above it has its anchor at the top corner of the caption's border box.
- **Table rows:** the anchor is the top corner of the row, on its start side.
- **Inline elements:** the anchor is at the top of the line that holds the element's first character, at the start edge of the content area of the block or cell the line is in. An element with no content takes the character after it in the block. If no character is after it, its anchor is on the block's last line.
- **No text:** in a block whose only content is inline elements with no content, the anchors are where the top of the block's first line would be.

Header rows that are repeated (section 8.3) keep their anchors on the page where the table starts.

A heading has a place as well, whether or not it has an id: the point where a block's anchor is. From the places of the headings a viewer makes an outline of the document, and goes to a heading that the reader picks there. Headings are counted from 0 in the order of the body, wherever they are: also in a quote, a list or a directive.

### 4.2 Parts of the body

The layout says which part of the body each word, image, form field and link of a page is of. A viewer can then go from a place on a page to the line of the body that says it, and a program can give the pages to a reader who cannot see them, in the order and with the structure of the body.

A part is known by a line of the body, counted from 1 as the `at` of a comment counts (section 2.4 of `SPEC.md`):

- **Blocks of text:** a heading, a paragraph, a code block and a caption are each known by the line they start on. No two of them start on one line.
- **Cells:** a cell of a table is known by the line of its row and by its number in the row. Every place of a row counts, from 0, also a place that is part of another cell.
- **Markers:** the marker of a list item is known by the line the item starts on. Where items start on one line, as in `- - a`, each marker is stated by itself, and that of the outer item comes first.
- **No part:** what layout adds to a page is of no part of the body. That is the text of the margin boxes (section 3.6), and a header row where it is painted again (section 8.3).

Rectangles are of no part: they are backgrounds, borders and lines, and say nothing.

### 4.3 Language of a passage

An inline element may state the language of its content with a `lang` attribute (section 3.2 of `SPEC.md`). The layout says so for the words and images inside the element, so that a program that reads the pages aloud knows where another language starts and where it ends. A `lang` attribute that is not a language tag states nothing.

The language that a heading, a block, a table row or the meta section states is not said again in the layout: it is known from the part of the body that a word is of.

## 5. Images

An image is an embedded asset with the media type `image/png`, `image/jpeg` or `image/svg+xml`. An image whose size cannot be read, or whose width or height is zero, is an error (`bad-image`).

- **Intrinsic size:** one image pixel is 1 `px`. Resolution metadata in the file is ignored.
- **Colour:** pixel values are taken as sRGB. A colour profile in the file is ignored.
- **SVG:** the size comes from the `width` and `height` attributes of the root element, if both are lengths: a number, optionally followed by `px`, `pt`, `in`, `mm` or `cm`. Otherwise it is the width and height of the `viewBox`, in `px`. Numbers are read to six decimal places. An SVG with neither is an error (`bad-image`).
- **Sizing:** with `width` and `height` both `auto`, the image has its intrinsic size. With one of them set, the other keeps the aspect ratio. With both set, the image is stretched to them. A percentage `width` is a share of the available width.
- **Available width:** the content width of the image's block. In a table cell, whose width is not yet known when the image is sized, it is the table's available width less the cell's horizontal padding and borders.
- **Fitting:** an image wider than the available width is scaled down to it, keeping the aspect ratio it has by then.
- **Rounding:** each of these divisions rounds half up.
- **Placement:** an image is an inline box that sits on the baseline of its line.

A PNG decodes to the same pixels everywhere. A JPEG may differ by a small amount per pixel between decoders, which does not affect layout.

Which SVG features a renderer must support is not yet specified.

### 5.1 Form fields

A form field is an inline box of a fixed size, like an image. Its size comes from the style and never from its value, so filling in a form moves nothing: every line and every page stays where it was.

| Element | Width | Height | Position |
|:--|:--|:--|:--|
| `field` | `width`, or 12em if it is `auto` | Its `line-height` | Its top is above the baseline by as much as the baseline of a line in the field's own style is below that line's top (section 6.8). |
| `check`, `choice` | `width`, or 0.8em if it is `auto` | The same as its width | It sits on the baseline. |

- **Width:** the width is the whole box, borders and padding included. A percentage is a share of the available width, which is found as for an image, and a box wider than the available width is made as wide as it. An em is the field's own font size, and 0.8em rounds half up.
- **Box:** the borders are drawn inside the box, and the background fills it inside them, as for a block.
- **Value of a field:** the value from the form section is one line of left-to-right text in the field's style, with its spaces kept and no line breaking. It starts at the box's left edge, after the border and the padding there, and it stands on the baseline of the line the field is in. A value wider than the room between the box's borders and padding is reported as a warning (`overfull-field`) and is painted whole.
- **Value of a check or choice:** a check whose value is `yes`, and the choice whose `value` is its group's value, hold a square in the element's `color`. The square is in from each edge of the box by a quarter of the box's width, rounded half up.
- **Empty fields:** a field with no value shows its box only.

A value is text like any other: a character that no face of the field's `font-family` has is an error (`missing-glyph`). A document with fields should therefore embed whole fonts for them, not fonts cut down to the characters of its own text.

The layout gives the box of every field, with its name, so a viewer can put a control over it. It also gives the field's font: the primary face of the field's style (section 6.8), its font size, its colour and its font features. That is how text that is typed into the field looks, and the colour is the colour of the square of a `check` or a `choice`. A document with a field and no face for the field's style is an error (`no-font`).

What a field shows comes after its box in the layout, in this order: the background and the borders, and then the value. A viewer that puts a control over a field takes the value away from the page by these rules.

- **Words of a value:** the words of a `field`'s value come after its box, and only rectangles stand between the box and them. Together they spell the value of the form section without its spaces, so a viewer counts them off against the value. They may reach past the box, if the value is wider than its room.
- **Square:** the square of a `check` or a `choice` is the rectangle after its box that is a quarter of the box's width in from each of its edges.

## 6. Text

Text layout applies to the inline content of `p`, `h1` to `h6`, `th`, `td` and `pre`. A list item holds blocks, not text of its own.

### 6.1 Preparing the text

- **Spaces:** a soft break becomes one space. Runs of spaces and tabs collapse to one space. Spaces at the start and end of the block are removed.
- **Code blocks:** in `pre`, spaces and line ends are kept. A line end forces a new line. A tab advances to the next multiple of eight space widths from the start of the line.
- **Hard breaks:** a hard break forces a new line.

### 6.2 Scripts in scope

Layout version 1 lays out text in these scripts: Latin, Greek, Cyrillic, Armenian, Georgian, Hebrew, Han, Hiragana, Katakana and Hangul, with common punctuation, digits and symbols. A character from any other script is an error (`unsupported-script`).

Scripts that need contextual shaping, such as Arabic and Devanagari, and scripts whose line breaking needs a dictionary, such as Thai, are left to a later layout version. The direction rules in section 6.3 already allow for them.

### 6.3 Direction

A block's text can mix left-to-right and right-to-left runs. Each character gets an embedding level from the Unicode bidirectional algorithm (UAX #9). An even level reads from left to right, and an odd level from right to left.

- **Base level:** the block's `direction` sets the paragraph level: 0 for `ltr` and 1 for `rtl`. It is never guessed from the text.
- **Scope:** the whole block is one paragraph. A hard break is treated as a line separator, and an inline image or a form field as an object replacement character (U+FFFC).
- **Controls:** the Unicode directional marks, embeddings, overrides and isolates in the text are honoured, and take no width.
- **Elements:** inline elements such as `em`, `a` and `code` have no effect on direction.
- **Mirroring:** a character at an odd level that has a mirrored counterpart, such as a bracket, is replaced by it before shaping.

A block whose `direction` is `ltr`, and that contains no right-to-left characters and no directional controls, is at level 0 throughout. A renderer can skip this section for it.

### 6.4 Segments and shaping

Break opportunities are found with the Unicode line breaking algorithm (UAX #14) in its default form. A segment is the text between two neighbouring opportunities, including the spaces that end it.

A segment is divided into shaping units. A shaping unit is the longest stretch of a segment with one face, one font size, one script, one embedding level and one set of font features.

Each shaping unit is shaped on its own:

1. Each character maps to a glyph through the face's `cmap` table.
2. The `GSUB` lookups of the enabled features apply, in lookup order, as the OpenType specification describes.
3. The `GPOS` lookups of the enabled features apply in the same way.

A unit at an odd level is shaped as right-to-left text, and its glyphs are placed from right to left.

The features enabled by default are `ccmp`, `rlig`, `liga`, `clig`, `calt`, `kern`, `mark` and `mkmk`. `font-feature-settings` adds to or removes from that set. The face's default language system for the script is used, whatever language the `lang` meta key or a `lang` attribute states: the language of a passage is for readers and does not change its layout. In `pre` and `code`, `liga`, `clig` and `calt` are off by default.

Because units are shaped separately, kerning and ligatures never cross a break opportunity or a change of font. This costs a little typographic quality, and in return a segment's width never depends on what is next to it.

### 6.5 Measuring

A shaping unit's width is the sum of its glyph advances and positioning adjustments in font design units, multiplied by the font size and divided by the face's units per em. That one division rounds half up. A glyph's position inside the unit is computed the same way from the running sum, so rounding errors never accumulate.

A segment's width is the sum of its shaping units. Its trailing spaces are measured separately.

### 6.6 Breaking lines

The available width is the block's content width, less `text-indent` on the first line. The indent is on the start side.

Lines are broken in reading order. Direction has no effect on which segments fall on which line.

Segments are placed in order. A segment is added to the current line if the line's width with it, not counting the segment's trailing spaces, is at most the available width. Otherwise it starts a new line. The first segment on a line is always added, even if it is too wide.

- **Overfull lines:** a segment wider than the available width overflows the block. A compiler reports it as a warning (`overfull-line`). No break is invented inside a segment.
- **Hanging spaces:** spaces at the end of a line take no width and are not painted.
- **Soft hyphens:** U+00AD is a break opportunity with no width. If the line breaks there, a hyphen-minus (U+002D) is added to the end of the line, and its width counts when testing whether the segment fits.
- **Hyphenation:** there is no automatic hyphenation.
- **Text that layout makes:** there is no break opportunity inside the label of a page reference (section 8.4) or inside a number in a column of numbers (section 7.3).

### 6.7 Ordering and aligning lines

Once a line's content is chosen, it is put in visual order by rules L1 and L2 of UAX #9: spaces at the end of the line take the paragraph level, and then runs are reversed by level. Shaping units are placed from left to right in that order.

- **Start, end, centre:** the free space goes on the end side, on the start side, or half on each side. Halving rounds down, and the right side takes the remainder.
- **Justify:** the free space is shared equally among the line's spaces, not counting hanging ones. Sharing rounds down, and the leftmost spaces take one extra unit each until the remainder is used. A line with no spaces, the last line of a block and a line that ends in a forced break are aligned to the start.

### 6.8 Line boxes

Every line of a block has the block's computed `line-height` as its height. The block's primary face is the first family in its `font-family`. Its ascent is the `hhea` ascender and its descent is the size of the `hhea` descender, both scaled to the block's font size.

The spare height is the line height minus the ascent and the descent. The baseline is below the top of the line by half the spare height, rounded down, plus the ascent. Text in other faces or sizes sits on the same baseline and does not change the line's height.

An inline image or a form field that reaches further above the baseline than the line does makes the line taller by the difference, and the baseline moves down by as much. One that reaches further below the baseline than the line does makes the line taller by that difference, below the baseline.

An underline is drawn at the position and thickness given by the face's `post` table, scaled to the font size.

An inline element with a `background-color` paints it behind its content, on each line the content is on. Across, the background runs from the left end of the element's first glyph, space or inline box on the line to the right end of its last. Up and down, it runs from the ascent above the baseline to the descent below it, both of the element's primary face at the element's font size. Spaces that hang at the end of a line have no background. An inline element inside it has the same background, unless it sets one of its own. The backgrounds of a line are painted before its text.

The default stylesheet gives a background to an inline directive named `mark`, so `:mark[these words]` is a highlight.

### 6.9 Comments

The comments section (section 2.4 of `SPEC.md`) never moves anything: the body is laid out as if the section were not there. Layout then gives each comment its place on the pages, so that a viewer can show it there, and paints the passages that comments quote.

- **A comment on a block:** its place is a point, the block's top corner as section 4.1 gives it for an anchor.
- **A comment with a quote:** its place is a box on every line that holds part of the quoted passage. Across, the box runs from the left end of the passage's first glyph on the line to the right end of its last, with the spaces between them and without spaces that hang at the end of the line. Up and down, it runs as the background of an inline element named `mark` would, if one were written in that block or cell (section 6.8).
- **Painting:** if that `mark` element has a `background-color`, each box is painted in it, after the backgrounds of the line's inline elements and before the line's text. The default stylesheet gives `mark` a background, so a quoted passage is highlighted unless the style says otherwise.
- **Inside a ligature:** where a passage starts or ends inside a glyph that stands for several characters, its edge is at the left end of the next glyph.
- **Text that layout makes:** the label of a page reference is not text of the body. A quote is never found in it.
- **Numbers:** a number that is not shown as it is written (section 7.3) is one passage. A quote found in the number as it is written has the whole number as shown for its place. A quote is never found in what is only shown, such as a group mark.
- **No place:** a comment about the whole document and a reply have no place of their own. A header row that is repeated (section 8.3) keeps the places in it on the page where the table starts.

A quote that is not in its block's text is an error (`bad-comment`), as it is for the checker.

### 6.10 Links

Layout gives each link its place on the pages, so that a viewer can take the reader where the link leads. A link of the body leads to its target. A page reference (section 8.4) is a link as well, and leads to `#` and the id it names.

- **Place:** a box on every line that holds part of the link's content. Across, the box runs from the left end of the content's first glyph, space or inline box on the line to the right end of its last, without spaces that hang at the end of the line. Up and down, it runs as the background of the link's element would (section 6.8).
- **Painting:** nothing is painted for a link. How a link looks is what the style gives its element. Among the items of a line, the boxes of its links come after the places of its comments and before its text.
- **No place:** a link whose target is empty or holds a control character has no place.

## 7. Lists and tables

### 7.1 Lists

A list item is a box that holds the item's blocks. The space between its blocks follows section 4, so an item's first paragraph has no margin above it.

A list item's marker is text in the item's own font: `•` (U+2022) for `disc`, and the item's number followed by a full stop for `decimal`. Numbers count up from the list's start, or from 1 in a bulleted list. With `none` there is no marker.

The marker is laid out as text with the item's direction, in the list's start padding. It ends half an em before the start edge of the item's content, and halving the em rounds down. It sits on the baseline of the item's first line. If the item does not start with a line of text, the marker sits where the baseline of a line of the item's own text would be, at the top of the item.

A marker wider than the space before the item overflows toward the start side. It never moves the item's content.

### 7.2 Tables

A cell is a box with padding and borders, and its content is laid out as text. Columns run from the table's start side, so the first column is on the right in a right-to-left table.

A column's alignment in the body replaces the `text-align` its cells would inherit. A column of numbers that the delimiter row gives no alignment is aligned to the end, header cells included. A rule that sets `text-align` on the cell itself overrides the column's alignment. The body's left and right alignment mean start and end.

Each column has a minimum width and a maximum width:

- **Minimum:** the widest segment in any of its cells, plus that cell's horizontal padding and borders. A segment that ends in a soft hyphen counts with the hyphen it would show.
- **Maximum:** the widest line of any of its cells when the content is broken only at forced breaks, plus that cell's horizontal padding and borders. It is never less than the minimum.

Let `W` be the table's `width`, or the container's content width if it is `auto`. Column widths are then:

1. **Everything fits:** if the maximums sum to at most `W`, each column gets its maximum. If the table's `width` is not `auto`, the remaining space is shared among columns in proportion to their maximums, or equally if every maximum is zero.
2. **Some wrapping:** otherwise, if the minimums sum to at most `W`, each column starts at its minimum, and its room is its maximum minus its minimum. The space left is `W` minus the minimums. While some unsettled column's room is at most the space left divided by the number of unsettled columns, rounded down, every such column is settled at its maximum, and its room is taken from the space left. The columns still unsettled then share the space left in proportion to their rooms. This keeps a short column on one line next to a column of long text.
3. **Too wide:** otherwise each column gets its minimum, the table overflows, and a compiler reports a warning (`overfull-line`).

Shares round down, and the first columns take one extra unit each until the remainder is used.

A cell that takes several columns (section 3.5 of `SPEC.md`) does not count toward the minimum and maximum of any one of them. Such cells are looked at after all the others, row by row from the top and along each row from its start:

1. **Minimums:** if the cell's minimum is more than the minimums of its columns together, the difference is shared equally among those columns.
2. **Maximums:** every column's maximum is then raised to its minimum if it is less. If the cell's maximum is more than the maximums of its columns together, the difference is shared equally in the same way, again row by row.

All the minimums are settled before any maximum is. The cell is as wide as its columns together.

The table's content width is the sum of its column widths, so a table whose `width` is `auto` is only as wide as its columns need. It is then placed like any block with a width (section 4): `auto` margins centre it.

A row is as tall as the tallest of its cells that take one row, and every such cell is that tall. A row with no such cell has no height yet. A cell that takes several rows is as tall as its rows together. If it needs more than that, the last of its rows grows by what is missing. Such cells are looked at in the order of the row they end in, from the top, and along that row from its start. Cell content is aligned to the top of the cell.

A place that is part of another cell has no box, no text and no borders of its own. A cell of several columns or rows has the style of a cell in its first column and first row. It is painted with the last of its rows, and so over the backgrounds of the rows above that one. Cells sit side by side with no gap and no overlap. Each cell draws its borders inside its own box, so two borders on a shared edge lie next to each other and are not merged.

The caption of a `table` directive is a block of text. It is above the table's box if it comes before the table in the body, and below it if it comes after. Its container starts where the table's border box starts and is as wide, so a caption wraps at the width of its table. The table's margins are around the two together, and the space between them is the caption's margin on that side. The table's borders, padding and background do not take in the caption. The table's `width` is that of its columns, as it is without a caption.

To rule a grid with single lines, give the cells a top and a start border and the table a bottom and an end border:

```css
th, td { border-top: 0.5pt solid #000; border-inline-start: 0.5pt solid #000; }
table { border-bottom: 0.5pt solid #000; border-inline-end: 0.5pt solid #000; }
```

### 7.3 Numbers

A cell of a body row in a column of numbers (section 3.5 of `SPEC.md`) holds a number written in one fixed way, such as `-1234567.50`. Three properties of the cell say how it is shown:

| Property | What it sets | Initial value |
|:--|:--|:--|
| `number-decimal` | The mark in place of the point | `"."` |
| `number-group` | The mark between groups of three digits, counted from the point toward the start of the number. `none` for no groups | `none` |
| `number-minus` | The mark in place of the minus sign | `"-"` |

```css
table { number-decimal: ","; number-group: "."; number-minus: "−"; }
```

With that rule, `-1234567.50` is shown as `−1.234.567,50`. Digits after the point are never grouped, and no digit is added, dropped or changed.

A mark is one or more characters between double quotes. None of them is a digit or a control character, and there is no way to write a double quote or a backslash in a mark. The marks are text in the cell's font, so a character that the font lacks is an error as it is anywhere else (section 3.5).

The properties are inherited, so a rule on `table` or on `body` sets them for every column, and a class on a `column` line sets them for one. They apply to nothing else: text outside such a cell, a header cell, and a cell that does not hold a number are shown as they are written. The body is not changed, and a formula reads the number as it is written.

## 8. Pagination

Because every page has the same content width, the body is first laid out as one continuous column. The column is then cut into pages. Where a block sits in the column never depends on which page it lands on. Only the text of a page reference depends on the pages, and section 8.4 says how.

### 8.1 Where a cut may fall

A cut may fall:

- between two neighbouring blocks;
- between two lines of a paragraph, heading, list item or code block;
- between two rows of a table.

A cut may not fall:

- inside a line, an image or a table row;
- between two rows that one cell takes;
- inside an element with `break-inside: avoid`;
- after an element with `break-after: avoid`, or before one with `break-before: avoid`;
- between a table's header rows, or between the last of them and the row after it;
- between a table and its caption;
- between lines where it would leave fewer than `orphans` lines of the block before the cut, or fewer than `widows` after it.

A cut must fall before an element with `break-before: page` and after one with `break-after: page`.

### 8.2 Choosing cuts

Starting from the top of the content that remains, the page ends at the first forced cut, if the content up to it fits the page's content height. Otherwise it ends at the last permitted cut at which the content fits.

If no permitted cut fits, the page ends at the first permitted cut and overflows. A compiler reports this as a warning (`overfull-page`).

### 8.3 At a cut

- **Spacing:** the margin between blocks at a cut is dropped on both sides. Margins stay dropped until something on the page has height, so an empty block at the top of a page, such as a `page-break` directive, does not push the content below it down.
- **Split containers:** a container split by a cut keeps its side borders, padding and background on both pages. Its top and bottom borders and padding appear only at its real start and end.
- **Tables:** the header rows are repeated at the top of each continuation, and their height counts toward that page.
- **Remaining space:** pages are not stretched. Space left over stays at the bottom.

### 8.4 Page references

An inline directive named `page` with an `of` attribute, as in `:page{of=results}`, is a page reference. It is an inline element named `page`, and its text is the label of the page that holds the anchor of the element with that id. The text is laid out as any other text is.

The text of a reference takes room, and room decides where lines and pages end, so a reference can move the anchor it names. Layout therefore runs in passes over the whole body:

1. The first pass sets the text of every reference to `0`.
2. Each later pass sets the text of every reference to the label that the pass before it found for the reference's anchor.
3. Layout ends with the first pass that finds every anchor on a page with the label its references were set to. A document with no references needs one pass, and most documents with references need two or three.
4. If the eighth pass is not such a pass, layout fails (`unstable-reference`). This happens when the labels of two neighbouring pages differ in width and each of the two widths moves the anchor to the page with the other.

A reference to an id that nothing in the body has is an error (`unknown-id`). So is a reference with content or without `of` (`bad-directive`).

A table of contents needs nothing more than this. It is an ordinary table or list, with a link and a page reference for each entry:

```
| Section | Page |
|:--|--:|
| [Results](#results) | :page{of=results} |
| [Method](#method) | :page{of=method} |
```

## 9. Default stylesheet

```css
@page { size: A4; margin: 25mm; }

body { font-size: 11pt; font-weight: 400; font-style: normal; line-height: 1.4; color: #000;
       direction: ltr; text-align: start; text-indent: 0; orphans: 2; widows: 2; list-style-type: disc; }

p, pre, blockquote, ul, ol, table, figure, note { margin-top: 0.8em; margin-bottom: 0.8em; }

h1 { font-size: 2em; }
h2 { font-size: 1.5em; }
h3 { font-size: 1.2em; }
h4, h5, h6 { font-size: 1em; }
h1, h2, h3, h4, h5, h6 { font-weight: 700; line-height: 1.2; margin-top: 1.4em; margin-bottom: 0.6em;
                         break-after: avoid; break-inside: avoid; }

strong, th { font-weight: 700; }
em { font-style: italic; }
a { text-decoration: underline; }
pre { direction: ltr; }

blockquote { margin-inline-start: 1.5em; }
ul, ol { padding-inline-start: 1.5em; }
ul { list-style-type: disc; }
ol { list-style-type: decimal; }
li, li p, li ul, li ol { margin-top: 0.25em; margin-bottom: 0.25em; }

th, td { padding: 0.25em 0.5em; }
caption { margin-top: 0.4em; margin-bottom: 0.4em; }
hr { border-top: 0.5pt solid #000; margin-top: 1.2em; margin-bottom: 1.2em; }

field { border-bottom: 0.5pt solid #000; }
check, choice { border: 0.5pt solid #000; }

mark { background-color: #ffe98a; }
figure { break-inside: avoid; }
page-break { break-before: page; }
```

`figure`, `note` and `page-break` are directive names. The body dialect gives them no meaning, and these rules give them conventional styling.

The default stylesheet sets no `font-family`. A document's style must set one, and must embed the faces its text uses: regular, and bold and italic wherever the body uses them.

## 10. The layout section

The `%PMD:layout` section records the pages that layout gives: where every word, box and image is. It is a copy of a result and never a source. Layout does not read it, and a program that wants the content of the document reads the body.

The section is there for three readers:

- **A viewer** paints the pages from it, and needs none of the rules that break lines, size boxes and cut pages.
- **A verifier** lays the document out and compares. The file then carries proof that it looks the same wherever it is opened.
- **A later reader** still sees the pages as their author did, even when the layout rules have moved on to another version.

### 10.1 Records

Each line of the section is one record: a name, then its values, with one space between each two. There are no other spaces, no empty lines and no comments.

- **Number:** a whole number of units (section 2): digits, with `-` before them if it is below zero. There is no `+` and no zero before another digit, and zero is `0`.
- **Colour:** six hexadecimal digits for red, green and blue, with letters in lower case.
- **Word:** text with at least one character. A space in it is written `\s` and a backslash `\\`.

Places are measured from the top left corner of the page, across and down. A baseline is given by how far down it is.

| Record | What it says |
|:--|:--|
| `version <n>` | The layout version (section 1.1). It is the first line. |
| `face <asset>` | A font face, by the id of its font asset. The faces follow the version, and are numbered from 0 in the order they stand in. |
| `page <width> <height> <label>` | A page of that size starts. The label is the page's number as section 3.7 writes it. The records up to the next `page` are on this page. |
| `rect <x> <y> <width> <height> <colour>` | A filled rectangle. Backgrounds, borders, underlines and the highlights of quoted passages are all rectangles. |
| `font <face> <size> <colour> <features>` | The font of the words and the form fields that follow on the page: the number of a face, the font size, the colour of the text, and then any number of features. |
| `text <baseline> <x> <word> ...` | Words on one baseline, in the font in force. Each word comes after the place of its left end. |
| `image <x> <y> <width> <height> <asset>` | An image asset, stretched to fill the rectangle. |
| `anchor <x> <y> <id>` | The place of the element with that id (section 4.1). Nothing is painted for it. |
| `comment <x> <y> <width> <height> <n>` | A place where a comment applies (section 6.9). Comments are counted from 0 in the order of the comments section. Nothing is painted for it. |
| `field <x> <y> <width> <height> <name>` | The box of a form field (section 5.1), whose font is the font in force. The record of a `choice` ends with one more word, the value it stands for. What the field shows, such as its border and its value, is in the records after it. |
| `heading <x> <y> <n>` | The place of a heading (section 4.1). Headings are counted from 0 in the order of the body. Nothing is painted for it. |
| `link <x> <y> <width> <height> <target>` | The part of a link on one line (section 6.10), and where the link leads: `#` and an id of the body, or a URL. Nothing is painted for it. |
| `block <line>` | The part of the body that the words, images, form fields and links that follow on the page are of (section 4.2): the block of text that starts on that line of the body. `block <line> <cell>` is a cell of the table row on that line, and `block 0` is no part. A page starts with no part in force. Nothing is painted for it. |
| `marker <line>` | As `block`, for the marker of the list item that starts on that line. |
| `lang <tag>` | The language that an inline element gives the words and images that follow on the page (section 4.3), as a language tag. `lang` with no tag ends it: what follows is in the language of its part. A page starts with none in force. Nothing is painted for it. |

A feature is written `<tag>=<value>`, as in `tnum=1` or `liga=0`. A `font` record lists the features that `font-feature-settings` sets, after `liga=0 clig=0 calt=0` if the words are in `pre` or `code` (section 6.4). They apply in the order written, on top of the features that are on by default.

A word is one shaping unit (section 6.4). A viewer shapes it by itself, from left to right, with the face and the features of the font in force, and places its glyphs by section 6.5 from the word's left end on the baseline. Nothing else is needed to paint the word as layout placed it.

The records of a page are in painting order: a record is painted over the ones before it.

This is the layout section of a page with a heading and one line of text:

```
%PMD:layout
version 1
face serif-regular
face serif-bold
page 595276 841890 1
anchor 70866 70866 top
font 1 20000 000000
text 90626 70866 Invoice 150846 2026-0412
font 0 11000 000000
text 118834 70866 Due 93611 in 107086 30 124325 days.
rect 70866 120466 66934 550 000000
```

### 10.2 One way to write a layout

A layout has exactly one layout section, so that comparing two of them is comparing their bytes:

- **Faces:** one `face` record for each `@font-face` rule of the style section, in the order of the rules, whether or not a word uses the face.
- **Pages:** every page in order, each with every item that sections 4 to 8 place on it.
- **Fonts:** a `font` record stands before the first word or form field of a page, and before every word or form field whose face, size, colour or features are not those of the font in force. There is no other `font` record.
- **Parts:** a `block` record stands before every word, image, form field and link whose part of the body is not the part in force, and a `marker` record before the first word of every marker. There is no other such record. It stands before the `font` record, if the same word needs both.
- **Languages:** a `lang` record stands before every word and image whose language, as an inline element states it or not, is not the one in force. There is no other `lang` record. It stands after a `block` or `marker` record and before a `font` record, if the same word needs them.
- **Words:** a word is added to the record before it if that record is a `text` record with the word's baseline and the word needs no `font` record. Otherwise it starts a `text` record.
- **End:** there is no line after the last record.

### 10.3 Using the section

A program that reads the section checks its form (`bad-layout`) and its version (`unsupported-layout`), and that every face names a font asset and every image an image asset (`bad-layout`). That much needs no layout.

- **Verifying:** a verifier lays the document out, writes the section that this gives, and compares it with the section in the file. Any difference is an error (`stale-layout`).
- **Viewing:** a viewer paints the records and takes them at their word. The words in the section repeat text of the body, so a file can be made whose section shows something that its body does not say. Only verifying finds that. A viewer that has not verified a file should not show it as verified, and a program that wants what the document says reads the body, never the section.
- **Changing the file:** the section records the layout of the file as it is, with the values of its form and the places of its comments. A program that changes any other section records the layout again or takes the section out. Filling in a field moves nothing (section 5.1), so only the records of what that field shows change. A comment moves nothing either (section 6.9), and adds only its own `comment` and `rect` records.

For running text the section is about two to three times as long as the text it places.

## 11. Open questions

- **Shaping reference:** section 6.4 leans on the OpenType specification, which leaves some behaviour to implementations. Until there is a conformance suite, the reference implementation's output is the tie-breaker.
- **More scripts:** Arabic, which needs letter joining; other contextual scripts such as Devanagari; and dictionary-broken scripts such as Thai.
- **Isolating inline elements:** whether `code` and `a` should be isolated from the direction of the text around them by default.
- **Line breaking quality:** first-fit breaking is simple and fast, but an optimal method gives better justified text. So would hyphenation, at the cost of shipping dictionaries.
- **Monospace code:** whether `pre` and `code` should require their own `font-family`.
- **A modern image format:** JPEG XL or WebP as an option beside PNG and JPEG, for smaller files. Either adds a decoder to every viewer and a conversion step to PDF export.
- **SVG profile:** the subset of SVG a renderer must paint identically.
- **More about numbers:** the unit of a column is declared but not shown. Negative numbers in brackets, groups of other sizes, and digits other than `0` to `9` have no property. Nothing stops a style from giving `number-decimal` and `number-group` the same mark.
- **Column widths:** a style cannot give a column a fixed width or a share of the table's width. Section 7.2 works every width out from the cells.
- **Tables across pages:** a row is never cut, so a row taller than a page overflows it. A table has no rows that are repeated at the bottom of each page, and nothing says on a continuation that the table goes on.
- **Cells:** content is always at the top of its cell. A style cannot address one cell, or a cell by how many columns it takes, so a heading over several columns is aligned as its first column is.
- **Leaders:** a row of dots between an entry in a table of contents and its page number.
- **Links on the page:** the layout gives every id its anchor, but not yet the area that each link covers, which a viewer needs to make links work.
- **Comments on paper:** comments have places on the pages but are not printed. A way to lay them out, in the margin or on pages of their own, is not specified.
- **Footnotes and floats:** both break the rule that a block's position never depends on its page.
- **Records of right-to-left text:** a `text` record gives the left end of each word. How it gives the direction a word is shaped in is not specified, since right-to-left layout is not implemented.
- **Layout section and signatures:** the section changes when a form is filled in or a comment is added. A signature made before that cannot cover those records, unless they are kept apart from the rest.
