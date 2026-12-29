//! The structure of the body as a PDF says it, so a program can give the
//! pages to a reader who cannot see them: in the order of the body, and
//! with its headings, lists and tables known for what they are.
//!
//! The tree is built from the body. The pages then say which part of the
//! body their content is of (section 4.2 of `LAYOUT.md`), and each piece of
//! content is put under the element of its part.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write;

use pmd_parser::{Attrs, Block, BlockKind, Document, Inline, Span, Table, TableRow};

use crate::Part;

/// What an element holds, in the order it is read in.
enum Kid {
    Elem(usize),
    /// Content of a page, by the number it is marked with there.
    Marked {
        page: usize,
        mark: usize,
    },
    /// An object of a page: a link, a form field or a note.
    Object {
        page: usize,
        object: usize,
    },
}

struct Elem<'d> {
    tag: &'static str,
    parent: usize,
    kids: Vec<Kid>,
    /// More entries of its dictionary, each after a space.
    entries: String,
    /// Whether its parent holds it yet.
    held: bool,
    /// What the images of its text say, for those the pages have not shown yet.
    said: VecDeque<&'d str>,
    /// For a list, whether its items are numbered.
    numbered: Option<bool>,
    /// Whether it is written though it holds nothing of a page: the label
    /// of a list item with a box, which says the box.
    says: bool,
}

pub(crate) struct Tree<'d> {
    elems: Vec<Elem<'d>>,
    /// The line of the file before the first line of the body.
    before: usize,
    /// The element of each block of text, by the line of the body it starts on.
    texts: HashMap<usize, usize>,
    /// The element of each cell, by the line of its row and its place there.
    cells: HashMap<(usize, usize), usize>,
    /// The elements of the markers of the items that start on each line.
    markers: HashMap<usize, VecDeque<usize>>,
}

const HEADINGS: [&str; 6] = ["H1", "H2", "H3", "H4", "H5", "H6"];

/// What a cell covers when no other is joined to it.
const ALONE: Span = Span {
    columns: 1,
    rows: 1,
};

/// A text string of a PDF, as `pdf.rs` writes one.
fn string(text: &str) -> String {
    crate::pdf::text_string(text)
}

/// The images of inline content, each with what it says.
fn said<'d>(inlines: &'d [Inline], found: &mut VecDeque<&'d str>) {
    for inline in inlines {
        match inline {
            Inline::Image { alt, .. } => found.push_back(alt),
            Inline::Emph(content)
            | Inline::Strong(content)
            | Inline::Strike(content)
            | Inline::Link { content, .. }
            | Inline::Directive { content, .. } => said(content, found),
            _ => {}
        }
    }
}

impl<'d> Tree<'d> {
    /// The tree of a document, with nothing of its pages in it yet.
    pub fn new(doc: &'d Document<'d>) -> Self {
        let mut tree = Tree {
            elems: Vec::new(),
            before: doc.body_line(0),
            texts: HashMap::new(),
            cells: HashMap::new(),
            markers: HashMap::new(),
        };
        let root = tree.add(0, "Document");
        tree.blocks(root, &doc.body);
        tree
    }

    /// The element that holds everything else.
    pub fn root(&self) -> usize {
        0
    }

    fn add(&mut self, parent: usize, tag: &'static str) -> usize {
        let elem = self.child(parent, tag, String::new());
        self.hold(elem);
        elem
    }

    /// Makes an element that its parent does not hold yet.
    pub fn child(&mut self, parent: usize, tag: &'static str, entries: String) -> usize {
        self.elems.push(Elem {
            tag,
            parent,
            kids: Vec::new(),
            entries,
            held: false,
            said: VecDeque::new(),
            numbered: None,
            says: false,
        });
        self.elems.len() - 1
    }

    /// Puts an element after what its parent holds so far. The first
    /// element has no parent.
    pub fn hold(&mut self, elem: usize) {
        if elem > 0 && !std::mem::replace(&mut self.elems[elem].held, true) {
            let parent = self.elems[elem].parent;
            self.elems[parent].kids.push(Kid::Elem(elem));
        }
    }

    pub fn tag(&self, elem: usize) -> &'static str {
        self.elems[elem].tag
    }

    /// The element that the content of a part of the body goes under.
    /// Each marker of a line is asked for once.
    pub fn part(&mut self, part: Part) -> Option<usize> {
        match part {
            Part::None => None,
            Part::Text(line) => self.texts.get(&line).copied(),
            Part::Cell(line, cell) => self.cells.get(&(line, cell)).copied(),
            Part::Marker(line) => self.markers.get_mut(&line)?.pop_front(),
        }
    }

    /// What the next image of an element's text says.
    pub fn next_said(&mut self, elem: usize) -> Option<&'d str> {
        self.elems[elem].said.pop_front()
    }

    /// Adds content of a page to an element.
    pub fn mark(&mut self, elem: usize, page: usize, mark: usize) {
        self.elems[elem].kids.push(Kid::Marked { page, mark });
    }

    /// Adds an object of a page to an element.
    pub fn object(&mut self, elem: usize, page: usize, object: usize) {
        self.elems[elem].kids.push(Kid::Object { page, object });
    }

    fn line(&self, line: usize) -> usize {
        line.saturating_sub(self.before)
    }

    /// The language that an attribute block gives its element.
    fn lang(&mut self, elem: usize, attrs: &Attrs) {
        if let Some((_, lang)) = attrs.pairs.iter().find(|(key, _)| key == "lang") {
            let _ = write!(self.elems[elem].entries, " /Lang {}", string(lang));
        }
    }

    fn text(&mut self, elem: usize, line: usize, inlines: &'d [Inline]) {
        said(inlines, &mut self.elems[elem].said);
        let line = self.line(line);
        self.texts.insert(line, elem);
    }

    fn blocks(&mut self, parent: usize, blocks: &'d [Block]) {
        for block in blocks {
            let line = block.line;
            match &block.kind {
                BlockKind::Heading {
                    level,
                    attrs,
                    content,
                } => {
                    let level = usize::from(*level).clamp(1, 6);
                    let heading = self.add(parent, HEADINGS[level - 1]);
                    self.lang(heading, attrs);
                    self.text(heading, line, content);
                }
                BlockKind::Paragraph(content) => {
                    let paragraph = self.add(parent, "P");
                    self.text(paragraph, line, content);
                }
                BlockKind::Math { tex } => {
                    let formula = self.add(parent, "Formula");
                    self.elems[formula].entries = format!(" /ActualText {}", string(tex));
                    self.text(formula, line, &[]);
                }
                BlockKind::Code { .. } | BlockKind::Html(_) => {
                    let paragraph = self.add(parent, "P");
                    let code = self.add(paragraph, "Code");
                    self.text(code, line, &[]);
                }
                BlockKind::Quote(children) => {
                    let quote = self.add(parent, "BlockQuote");
                    self.blocks(quote, children);
                }
                BlockKind::List {
                    start,
                    items,
                    ticked,
                } => {
                    let list = self.add(parent, "L");
                    self.elems[list].numbered = Some(start.is_some());
                    for (index, item) in items.iter().enumerate() {
                        // An item starts where its first block does.
                        let line = item.first().map_or(line, |block| block.line);
                        let (item_elem, line) = (self.add(list, "LI"), self.line(line));
                        // The box of an item is rectangles, which say
                        // nothing: its label says a ballot box, U+2610, or
                        // one with a cross in it, U+2612. No marker of the
                        // page is of it.
                        match pmd_parser::ticked(ticked, index) {
                            None => {
                                let marker = self.add(item_elem, "Lbl");
                                self.markers.entry(line).or_default().push_back(marker);
                            }
                            Some(ticked) => {
                                let says = match ticked {
                                    true => " /ActualText <FEFF2612>",
                                    false => " /ActualText <FEFF2610>",
                                };
                                let marker = self.child(item_elem, "Lbl", says.to_string());
                                self.elems[marker].says = true;
                                self.hold(marker);
                            }
                        }
                        let body = self.add(item_elem, "LBody");
                        self.blocks(body, item);
                    }
                }
                BlockKind::Rule => {}
                BlockKind::Directive {
                    name,
                    attrs,
                    children,
                } => {
                    let table = match name.as_str() {
                        "table" => Table::read(line, attrs, children).ok(),
                        _ => None,
                    };
                    match table {
                        Some(table) => {
                            let elem = self.table(parent, &table);
                            self.lang(elem, attrs);
                        }
                        None => {
                            let part = self.add(parent, "Div");
                            self.lang(part, attrs);
                            self.blocks(part, children);
                        }
                    }
                }
                BlockKind::Table { .. } => {
                    if let Some(table) = Table::bare(block) {
                        self.table(parent, &table);
                    }
                }
            }
        }
    }

    fn table(&mut self, parent: usize, table: &Table<'d>) -> usize {
        let elem = self.add(parent, "Table");
        let caption = |tree: &mut Self, above: bool| {
            if let Some(caption) = table.caption.filter(|caption| caption.above == above) {
                let caption_elem = tree.add(elem, "Caption");
                tree.text(caption_elem, caption.line, caption.content);
            }
        };
        caption(self, true);
        let spans = table.spans().ok().flatten();
        let parts: [(&'static str, &'d [TableRow], bool); 2] =
            [("THead", table.head, true), ("TBody", table.rows, false)];
        for (tag, rows, head) in parts {
            if rows.is_empty() {
                continue;
            }
            let spans = spans.as_ref().map(|spans| match head {
                true => &spans.head,
                false => &spans.rows,
            });
            let group = self.add(elem, tag);
            for (index, row) in rows.iter().enumerate() {
                let row_elem = self.add(group, "TR");
                self.lang(row_elem, &row.attrs);
                let line = self.line(row.line);
                for (column, cell) in row.cells.iter().enumerate() {
                    let span = spans.map_or(ALONE, |spans| spans[index][column]);
                    if span.columns == 0 {
                        // The place is part of another cell.
                        continue;
                    }
                    // A header says whether it is over a column or before a row.
                    let scope = match (head, column < table.header_columns) {
                        (true, _) => Some("Column"),
                        (false, true) => Some("Row"),
                        (false, false) => None,
                    };
                    let tag = if scope.is_some() { "TH" } else { "TD" };
                    let cell_elem = self.add(row_elem, tag);
                    let mut says = String::new();
                    if let Some(scope) = scope {
                        let _ = write!(says, " /Scope /{scope}");
                    }
                    if span.columns > 1 {
                        let _ = write!(says, " /ColSpan {}", span.columns);
                    }
                    if span.rows > 1 {
                        let _ = write!(says, " /RowSpan {}", span.rows);
                    }
                    if !says.is_empty() {
                        self.elems[cell_elem].entries = format!(" /A << /O /Table{says} >>");
                    }
                    said(&cell.content, &mut self.elems[cell_elem].said);
                    self.cells.insert((line, column), cell_elem);
                }
            }
        }
        caption(self, false);
        elem
    }

    /// Writes the tree. `pages` holds the object of each page, `marked`
    /// the element of each piece of marked content of each page, and
    /// `objects_of` the element of each object that is in the tree, in the
    /// order of the numbers the objects say they have, which come after
    /// those of the pages. Gives the object of the tree's root, or `None`
    /// if nothing of the pages is in the tree.
    pub fn write(
        self,
        objects: &mut crate::pdf::Objects,
        pages: &[usize],
        marked: &[Vec<usize>],
        objects_of: &[usize],
    ) -> Option<usize> {
        // An element is written if it holds something of a page. A cell is
        // written though it is empty, so every row has its cells, and so is
        // the label of a list item with a box.
        let count = self.elems.len();
        let mut kept = vec![false; count];
        let mut any = false;
        for index in (0..count).rev() {
            let elem = &self.elems[index];
            let content = |kid: &Kid| !matches!(kid, Kid::Elem(_));
            any |= elem.kids.iter().any(content);
            kept[index] |=
                elem.kids.iter().any(content) || matches!(elem.tag, "TD" | "TH") || elem.says;
            if kept[index] && index > 0 {
                kept[elem.parent] = true;
            }
        }
        if !any {
            return None;
        }
        kept[0] = true;
        let root = objects.reserve();
        let ids: Vec<usize> = kept
            .iter()
            .map(|kept| if *kept { objects.reserve() } else { 0 })
            .collect();

        for (index, elem) in self
            .elems
            .iter()
            .enumerate()
            .filter(|(index, _)| kept[*index])
        {
            let parent = if index == 0 { root } else { ids[elem.parent] };
            // The page of the first thing of a page that the element holds.
            let page = elem.kids.iter().find_map(|kid| match kid {
                Kid::Marked { page, .. } | Kid::Object { page, .. } => Some(*page),
                Kid::Elem(_) => None,
            });
            let mut body = format!("<< /S /{} /P {parent} 0 R", elem.tag);
            if let Some(page) = page {
                let _ = write!(body, " /Pg {} 0 R", pages[page]);
            }
            body.push_str(&elem.entries);
            // A list says how its items are marked, if they are.
            let labelled = |kid: &Kid| {
                match kid {
                Kid::Elem(item) => self.elems[*item]
                    .kids
                    .iter()
                    .any(|kid| matches!(kid, Kid::Elem(label) if kept[*label] && self.elems[*label].tag == "Lbl")),
                _ => false,
            }
            };
            if let Some(numbered) = elem.numbered.filter(|_| elem.kids.iter().any(labelled)) {
                let numbering = if numbered { "Decimal" } else { "Disc" };
                let _ = write!(body, " /A << /O /List /ListNumbering /{numbering} >>");
            }
            let mut kids = Vec::with_capacity(elem.kids.len());
            for kid in &elem.kids {
                match kid {
                    Kid::Elem(kid) if kept[*kid] => kids.push(format!("{} 0 R", ids[*kid])),
                    Kid::Elem(_) => {}
                    Kid::Marked { page: on, mark } if Some(*on) == page => {
                        kids.push(mark.to_string())
                    }
                    Kid::Marked { page: on, mark } => kids.push(format!(
                        "<< /Type /MCR /Pg {} 0 R /MCID {mark} >>",
                        pages[*on]
                    )),
                    Kid::Object { page: on, object } if Some(*on) == page => {
                        kids.push(format!("<< /Type /OBJR /Obj {object} 0 R >>"))
                    }
                    Kid::Object { page: on, object } => kids.push(format!(
                        "<< /Type /OBJR /Pg {} 0 R /Obj {object} 0 R >>",
                        pages[*on]
                    )),
                }
            }
            match kids.as_slice() {
                [] => {}
                [kid] => {
                    let _ = write!(body, " /K {kid}");
                }
                kids => {
                    let _ = write!(body, " /K [{}]", kids.join(" "));
                }
            }
            body.push_str(" >>");
            objects.set(ids[index], body);
        }

        // From a page and a number there, and from an object, to the element.
        let mut parents = String::new();
        for (page, marked) in marked.iter().enumerate() {
            let elems: Vec<String> = marked
                .iter()
                .map(|elem| format!("{} 0 R", ids[*elem]))
                .collect();
            let _ = write!(parents, "{page} [{}] ", elems.join(" "));
        }
        for (index, elem) in objects_of.iter().enumerate() {
            let _ = write!(parents, "{} {} 0 R ", pages.len() + index, ids[*elem]);
        }
        let parents = objects.add(format!("<< /Nums [{}] >>", parents.trim_end()));
        let next = pages.len() + objects_of.len();
        objects.set(
            root,
            format!(
                "<< /Type /StructTreeRoot /K {} 0 R /ParentTree {parents} 0 R /ParentTreeNextKey {next} >>",
                ids[0]
            ),
        );
        Some(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::Objects;

    const SOURCE: &str = "%PMD-0.1\n%PMD:meta\ntitle: T\n%PMD:body\n# One {lang=fr}\n\n\
        Text ![a chart](asset:c) more.\n\n- - inner\n- second\n\n\
        ::: table\n| A | < |\n|:--|:--|\n| c | d |\n:::\n\n::: note {lang=de}\nIn a note.\n:::\n\n\
        ```\ncode\n```\n\n---\n%PMD:end\n";

    #[test]
    fn the_tree_is_the_body_with_what_the_pages_show_of_it() {
        let doc = pmd_parser::parse(SOURCE).unwrap();
        let mut tree = Tree::new(&doc);
        let mut part = |part: Part| tree.part(part);
        let (heading, text) = (part(Part::Text(1)).unwrap(), part(Part::Text(3)).unwrap());
        // Two items start on line 5, and each has its marker once.
        let outer = part(Part::Marker(5)).unwrap();
        let inner = part(Part::Marker(5)).unwrap();
        assert!(outer != inner && part(Part::Marker(5)).is_none());
        let item = part(Part::Text(5)).unwrap();
        let (head, cell) = (
            part(Part::Cell(9, 0)).unwrap(),
            part(Part::Cell(11, 0)).unwrap(),
        );
        // A place that is part of another cell is no cell.
        assert_eq!(part(Part::Cell(9, 1)), None);
        let (note, code) = (part(Part::Text(15)).unwrap(), part(Part::Text(18)).unwrap());
        assert_eq!((part(Part::Text(2)), part(Part::None)), (None, None));
        let tags = [heading, text, outer, item, head, cell, note, code].map(|elem| tree.tag(elem));
        assert_eq!(tags, ["H1", "P", "Lbl", "P", "TH", "TD", "P", "Code"]);
        assert_eq!(tree.next_said(text), Some("a chart"));
        assert_eq!(tree.next_said(text), None);

        // The first page shows the heading, the text with a link after its
        // first words, and the list. The second shows a cell and the note.
        tree.mark(heading, 0, 0);
        tree.mark(text, 0, 1);
        let link = tree.child(text, "Link", String::new());
        tree.hold(link);
        tree.hold(link);
        tree.mark(link, 0, 2);
        tree.object(link, 0, 50);
        tree.mark(text, 0, 3);
        tree.mark(outer, 0, 4);
        tree.mark(inner, 0, 5);
        tree.mark(item, 0, 6);
        tree.mark(head, 1, 0);
        tree.mark(note, 1, 1);
        tree.mark(note, 0, 7);
        let mut objects = Objects::default();
        let (page, next) = (objects.reserve(), objects.reserve());
        let marked = [
            vec![heading, text, link, text, outer, inner, item, note],
            vec![head, note],
        ];
        let root = tree.write(&mut objects, &[page, next], &marked, &[link]);
        assert_eq!(root, Some(3));
        let written = |body: &Vec<u8>| String::from_utf8(body.clone()).unwrap();
        let bodies: Vec<String> = objects.bodies.iter().skip(2).map(written).collect();
        // What nothing of the pages is of, is not written: the second item,
        // the code and the rule. A cell is, so a row has its cells.
        let expected = "\
<< /Type /StructTreeRoot /K 4 0 R /ParentTree 27 0 R /ParentTreeNextKey 3 >>
<< /S /Document /P 3 0 R /K [5 0 R 6 0 R 7 0 R 16 0 R 24 0 R] >>
<< /S /H1 /P 4 0 R /Pg 1 0 R /Lang (fr) /K 0 >>
<< /S /P /P 4 0 R /Pg 1 0 R /K [1 26 0 R 3] >>
<< /S /L /P 4 0 R /A << /O /List /ListNumbering /Disc >> /K 8 0 R >>
<< /S /LI /P 7 0 R /K [9 0 R 10 0 R] >>
<< /S /Lbl /P 8 0 R /Pg 1 0 R /K 4 >>
<< /S /LBody /P 8 0 R /K 11 0 R >>
<< /S /L /P 10 0 R /A << /O /List /ListNumbering /Disc >> /K 12 0 R >>
<< /S /LI /P 11 0 R /K [13 0 R 14 0 R] >>
<< /S /Lbl /P 12 0 R /Pg 1 0 R /K 5 >>
<< /S /LBody /P 12 0 R /K 15 0 R >>
<< /S /P /P 14 0 R /Pg 1 0 R /K 6 >>
<< /S /Table /P 4 0 R /K [17 0 R 20 0 R] >>
<< /S /THead /P 16 0 R /K 18 0 R >>
<< /S /TR /P 17 0 R /K 19 0 R >>
<< /S /TH /P 18 0 R /Pg 2 0 R /A << /O /Table /Scope /Column /ColSpan 2 >> /K 0 >>
<< /S /TBody /P 16 0 R /K 21 0 R >>
<< /S /TR /P 20 0 R /K [22 0 R 23 0 R] >>
<< /S /TD /P 21 0 R >>
<< /S /TD /P 21 0 R >>
<< /S /Div /P 4 0 R /Lang (de) /K 25 0 R >>
<< /S /P /P 24 0 R /Pg 2 0 R /K [1 << /Type /MCR /Pg 1 0 R /MCID 7 >>] >>
<< /S /Link /P 6 0 R /Pg 1 0 R /K [2 << /Type /OBJR /Obj 50 0 R >>] >>
<< /Nums [0 [5 0 R 6 0 R 26 0 R 6 0 R 9 0 R 13 0 R 15 0 R 25 0 R] 1 [19 0 R 25 0 R] 2 26 0 R] >>";
        assert_eq!(bodies.join("\n"), expected);
    }

    #[test]
    fn a_tree_with_nothing_of_the_pages_is_not_written() {
        let doc = pmd_parser::parse(SOURCE).unwrap();
        let tree = Tree::new(&doc);
        let mut objects = Objects::default();
        assert_eq!(tree.write(&mut objects, &[], &[], &[]), None);
        assert!(objects.bodies.is_empty());
    }
}
