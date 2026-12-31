use std::collections::{HashMap, HashSet};

use crate::ast::{Attrs, Block, BlockKind, Definition, Document, Inline, asset_id};
use crate::error::Error;
use crate::hidden;
use crate::recorded::{Record, Recorded};
use crate::table::{Fix, Table};
use crate::text::text_of;

/// Checks the rules that need the whole document: ids are unique, links and
/// images point at something inside the file, assets decode, the meta keys
/// that have a meaning hold what they should, the form section fits the
/// fields of the body, and no text is hidden.
pub fn check(doc: &Document<'_>) -> Vec<Error> {
    examine(doc).0
}

/// What the cells that do not hold what their formulas give should hold.
pub(crate) fn fixes(doc: &Document<'_>) -> Vec<Fix> {
    examine(doc).1
}

fn examine(doc: &Document<'_>) -> (Vec<Error>, Vec<Fix>) {
    let mut errors = Vec::new();
    let mut ids = HashSet::new();
    collect_ids(&doc.body, &mut ids, &mut errors);
    if let Some(comments) = &doc.comments {
        // No two ids of a file are the same, but a link leads to the body.
        collect_ids(&comments.blocks, &mut ids.clone(), &mut errors);
    }
    let mut checker = Checker {
        doc,
        ids,
        fields: HashMap::new(),
        in_comments: false,
        in_table: false,
        errors,
        fixes: Vec::new(),
    };
    checker.meta();
    checker.blocks(&doc.body);
    checker.definitions(&doc.definitions);
    checker.form();
    checker.comments();
    checker.layout();
    for asset in &doc.assets {
        if let Err(e) = asset.bytes() {
            checker.errors.push(e);
        }
    }
    hidden::check(doc, &mut checker.errors);
    checker.errors.sort_by_key(|e| e.line);
    (checker.errors, checker.fixes)
}

fn collect_ids<'d>(blocks: &'d [Block], ids: &mut HashSet<&'d str>, errors: &mut Vec<Error>) {
    fn add<'d>(
        id: &'d Option<String>,
        line: usize,
        ids: &mut HashSet<&'d str>,
        errors: &mut Vec<Error>,
    ) {
        if let Some(id) = id
            && !ids.insert(id)
        {
            errors.push(Error::new(
                line,
                "duplicate-id",
                format!("id `{id}` is used more than once"),
            ));
        }
    }
    fn inline_ids<'d>(
        inlines: &'d [Inline],
        line: usize,
        ids: &mut HashSet<&'d str>,
        errors: &mut Vec<Error>,
    ) {
        for inline in inlines {
            match inline {
                Inline::Directive { attrs, content, .. } => {
                    add(&attrs.id, line, ids, errors);
                    inline_ids(content, line, ids, errors);
                }
                Inline::Emph(content)
                | Inline::Strong(content)
                | Inline::Strike(content)
                | Inline::Link { content, .. } => inline_ids(content, line, ids, errors),
                _ => {}
            }
        }
    }
    for block in blocks {
        match &block.kind {
            BlockKind::Heading { attrs, content, .. } => {
                add(&attrs.id, block.line, ids, errors);
                inline_ids(content, block.line, ids, errors);
            }
            BlockKind::Paragraph(content) => inline_ids(content, block.line, ids, errors),
            BlockKind::Directive {
                attrs, children, ..
            } => {
                add(&attrs.id, block.line, ids, errors);
                collect_ids(children, ids, errors);
            }
            BlockKind::Quote(children) => collect_ids(children, ids, errors),
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| collect_ids(item, ids, errors))
            }
            BlockKind::Table { head, rows, .. } => {
                for row in head.iter().chain(rows) {
                    add(&row.attrs.id, row.line, ids, errors);
                    for cell in &row.cells {
                        inline_ids(&cell.content, row.line, ids, errors);
                    }
                }
            }
            BlockKind::Code { .. } | BlockKind::Rule | BlockKind::Html(_) => {}
        }
    }
}

/// What a form field holds.
enum Field<'d> {
    Text,
    Check,
    /// The values of the choices in the group.
    Choice(Vec<&'d str>),
}

struct Checker<'d, 'a> {
    doc: &'d Document<'a>,
    /// The ids of the body, which links and page references name.
    ids: HashSet<&'d str>,
    /// The form fields of the body, by name.
    fields: HashMap<&'d str, Field<'d>>,
    /// The blocks being checked are those of the comments section.
    in_comments: bool,
    /// The blocks being checked are those of a `table` directive.
    in_table: bool,
    errors: Vec<Error>,
    /// What the cells that their formulas do not agree with should hold.
    fixes: Vec<Fix>,
}

/// Gathers every block by the line it starts on. Where several start on one
/// line, the innermost is kept, since it is visited last.
fn blocks_by_line<'d>(blocks: &'d [Block], found: &mut HashMap<usize, &'d Block>) {
    for block in blocks {
        found.insert(block.line, block);
        match &block.kind {
            BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                blocks_by_line(children, found)
            }
            BlockKind::List { items, .. } => {
                items.iter().for_each(|item| blocks_by_line(item, found))
            }
            _ => {}
        }
    }
}

impl<'d> Checker<'d, '_> {
    /// Section 2.1: the keys with a fixed meaning.
    fn meta(&mut self) {
        let mut seen: Vec<&str> = Vec::new();
        for (index, (key, value)) in self.doc.meta.iter().enumerate() {
            // The meta marker is line 2, and every line after it is one entry.
            let line = 3 + index;
            let single = matches!(*key, "title" | "date" | "lang" | "subject");
            let problem = if single && seen.contains(key) {
                Some(format!("`{key}` may appear only once"))
            } else if *key == "date" && !is_date(value) {
                Some(format!("`{value}` is not a date such as `2026-10-05`"))
            } else if *key == "lang" && !is_language_tag(value) {
                Some(format!(
                    "`{value}` is not a language tag such as `en` or `pt-BR`"
                ))
            } else {
                None
            };
            if let Some(message) = problem {
                self.errors.push(Error::new(line, "bad-meta", message));
            }
            seen.push(key);
        }
    }

    /// Section 3.2: the attributes with a fixed meaning.
    fn attrs(&mut self, attrs: &Attrs, line: usize) {
        for (key, value) in &attrs.pairs {
            let message = match key.as_str() {
                "lang" if !is_language_tag(value) => {
                    format!("`{value}` is not a language tag such as `en` or `pt-BR`")
                }
                // Only an id or a class that is none is still among the pairs.
                "id" if attrs.id.is_some() => "an attribute block has one id".to_string(),
                "id" => format!("`{value}` is not an id such as `fig-1`"),
                "class" => format!("`{value}` is not a class such as `wide`, or several"),
                _ => continue,
            };
            self.errors.push(Error::new(line, "bad-attribute", message));
        }
    }

    fn blocks(&mut self, blocks: &'d [Block]) {
        for block in blocks {
            if let BlockKind::Heading { attrs, .. } | BlockKind::Directive { attrs, .. } =
                &block.kind
            {
                self.attrs(attrs, block.line);
            }
            if let BlockKind::Directive {
                name,
                attrs,
                children,
            } = &block.kind
                && name == "table"
            {
                match Table::read(block.line, attrs, children) {
                    Ok(table) => table.check(&mut self.errors, &mut self.fixes),
                    Err(error) => self.errors.push(error),
                }
            } else if let BlockKind::Table { head, rows, .. } = &block.kind
                && !self.in_table
            {
                // Section 3.5: a formula needs a `table` directive around its
                // table, and `for` is a part of one.
                let with_formula = |row: &&crate::ast::TableRow| {
                    let mut keys = row.attrs.pairs.iter().map(|(key, _)| key.as_str());
                    keys.any(|key| matches!(key, "is" | "for"))
                };
                for row in head.iter().chain(rows).filter(with_formula) {
                    let message = "a formula needs a `table` directive with `column` lines";
                    self.errors
                        .push(Error::new(row.line, "bad-formula", message));
                }
            }
            match &block.kind {
                BlockKind::Heading { content, .. } | BlockKind::Paragraph(content) => {
                    self.inlines(content, block.line)
                }
                BlockKind::Directive { name, children, .. } if name == "table" => {
                    self.in_table = true;
                    self.blocks(children);
                    self.in_table = false;
                }
                BlockKind::Quote(children) | BlockKind::Directive { children, .. } => {
                    self.blocks(children)
                }
                BlockKind::List { items, .. } => items.iter().for_each(|item| self.blocks(item)),
                BlockKind::Table {
                    align,
                    head,
                    rows,
                    bare,
                } => {
                    // Section 4: a row starts and ends with a pipe, and so
                    // does the delimiter row, which is the line after the
                    // last header row.
                    if *bare && let Some(last) = head.last() {
                        let message =
                            "the delimiter row of a table starts with `|` and ends with `|`";
                        self.errors
                            .push(Error::new(last.line + 1, "bad-table", message));
                    }
                    for row in head.iter().chain(rows) {
                        if row.bare {
                            let message = "a table row starts with `|`, and ends with `|` or with \
                                           an attribute block after it: a blank line ends a table";
                            self.errors.push(Error::new(row.line, "bad-table", message));
                        }
                        // Section 4: a row has a cell for each column.
                        if let Some(written) = row.written {
                            let columns = align.len();
                            let s = |count: usize| if count == 1 { "" } else { "s" };
                            let mut message = format!(
                                "row has {written} cell{} but the table has {columns} column{}",
                                s(written),
                                s(columns)
                            );
                            if written > columns {
                                message.push_str(": a pipe that is text is written `\\|`");
                            }
                            self.errors.push(Error::new(row.line, "bad-table", message));
                        }
                        self.attrs(&row.attrs, row.line);
                        for cell in &row.cells {
                            self.inlines(&cell.content, row.line);
                        }
                    }
                }
                BlockKind::Html(_) => self.html(block.line),
                // Section 4: a code block has its closing line.
                BlockKind::Code { open: true, .. } => {
                    let message = "code block is never closed";
                    self.errors
                        .push(Error::new(block.line, "unclosed-fence", message));
                }
                BlockKind::Code { .. } | BlockKind::Rule => {}
            }
        }
    }

    fn inlines(&mut self, inlines: &'d [Inline], line: usize) {
        for inline in inlines {
            match inline {
                Inline::Emph(content) | Inline::Strong(content) | Inline::Strike(content) => {
                    self.inlines(content, line)
                }
                Inline::Directive {
                    name,
                    attrs,
                    content,
                } => {
                    self.attrs(attrs, line);
                    match name.as_str() {
                        "page" | "field" | "check" | "choice" if self.in_comments => {
                            let message = format!("a comment cannot hold a `{name}`");
                            self.errors.push(Error::new(line, "bad-comment", message));
                        }
                        "page" => self.page_reference(attrs, content, line),
                        "field" | "check" | "choice" => self.field(name, attrs, content, line),
                        _ => {}
                    }
                    self.inlines(content, line);
                }
                Inline::Link {
                    target, content, ..
                } => {
                    self.target(target, false, line);
                    self.inlines(content, line);
                }
                Inline::Image { target, html, .. } => {
                    self.target(target, true, line);
                    if *html {
                        self.html(line);
                    }
                }
                Inline::Html(_) => self.html(line),
                Inline::Text(_) | Inline::Code(_) | Inline::SoftBreak | Inline::HardBreak => {}
            }
        }
    }

    /// Section 4: a link or an image names every definition, and no name
    /// has two. The body and the comments each have their own.
    fn definitions(&mut self, definitions: &[Definition]) {
        for definition in definitions {
            // A name can be long and go over lines: its start is enough.
            let words: Vec<&str> = definition.name.split_whitespace().collect();
            let mut name: String = words.join(" ").chars().take(40).collect();
            if name.len() < words.join(" ").len() {
                name.push('…');
            }
            let (code, message) = match definition.first {
                Some(line) => (
                    "duplicate-definition",
                    format!(
                        "`[{name}]` is defined on line {line} already, and that is the one that counts"
                    ),
                ),
                None if !definition.used => (
                    "unused-definition",
                    format!("no link and no image names the definition of `[{name}]`"),
                ),
                None => continue,
            };
            self.errors.push(Error::new(definition.line, code, message));
        }
    }

    /// Section 4: a document holds no HTML. The lines of one block are
    /// reported once, however many tags they hold.
    fn html(&mut self, line: usize) {
        let of_line = self.errors.iter().rev().take_while(|e| e.line == line);
        if of_line.into_iter().any(|e| e.code == "raw-html") {
            return;
        }
        let message = "HTML is not part of a document: a backslash before `<` shows it as text";
        self.errors.push(Error::new(line, "raw-html", message));
    }

    /// Section 3.4: `:field`, `:check` and `:choice`.
    fn field(&mut self, kind: &str, attrs: &'d Attrs, content: &[Inline], line: usize) {
        let pair = |key: &str| {
            let found = attrs.pairs.iter().find(|(k, _)| k == key);
            found.map(|(_, value)| value.as_str())
        };
        let problem = (|| {
            if !content.is_empty() {
                return Err(format!("a `{kind}` has no content"));
            }
            let name = pair("name")
                .filter(|name| is_field_name(name))
                .ok_or_else(|| {
                    format!("a `{kind}` needs a `name` of lowercase letters, digits and hyphens")
                })?;
            let taken = || format!("the name `{name}` is used by more than one field");
            if kind != "choice" {
                let field = if kind == "check" {
                    Field::Check
                } else {
                    Field::Text
                };
                return match self.fields.insert(name, field) {
                    None => Ok(()),
                    Some(_) => Err(taken()),
                };
            }
            let value = pair("value")
                .filter(|value| !value.is_empty())
                .ok_or("a `choice` needs a `value`")?;
            match self
                .fields
                .entry(name)
                .or_insert_with(|| Field::Choice(Vec::new()))
            {
                Field::Choice(values) if values.contains(&value) => Err(format!(
                    "two choices named `{name}` have the value `{value}`"
                )),
                Field::Choice(values) => {
                    values.push(value);
                    Ok(())
                }
                _ => Err(taken()),
            }
        })();
        if let Err(message) = problem {
            self.errors.push(Error::new(line, "bad-field", message));
        }
    }

    /// Section 2.3: the values of the fields.
    /// The layout section is well formed, and the assets it names are there.
    /// Whether it is the layout of this document is for a program that lays
    /// the document out: section 10 of `LAYOUT.md`.
    fn layout(&mut self) {
        let Some(raw) = &self.doc.layout else {
            return;
        };
        let recorded = match Recorded::read(raw) {
            Ok(recorded) => recorded,
            Err(error) => return self.errors.push(error),
        };
        let kind = |id: &str| self.doc.asset(id).map(|asset| asset.kind());
        let mut problems = Vec::new();
        for (index, face) in recorded.faces.iter().enumerate() {
            if !matches!(kind(face).as_deref(), Some("font/ttf" | "font/otf")) {
                let message = format!("face {index}: no font asset has the id `{face}`");
                problems.push((raw.line + 2 + index, message));
            }
        }
        for page in &recorded.pages {
            for record in &page.records {
                if let Record::Image { asset, .. } = record
                    && !kind(asset).is_some_and(|kind| kind.starts_with("image/"))
                {
                    let message = format!("no image asset has the id `{asset}`");
                    problems.push((page.line, message));
                }
            }
        }
        let errors = problems.into_iter();
        self.errors
            .extend(errors.map(|(line, message)| Error::new(line, "bad-layout", message)));
    }

    fn form(&mut self) {
        let Some(form) = &self.doc.form else { return };
        let mut seen = HashSet::new();
        for (index, (name, value)) in form.entries.iter().enumerate() {
            let problem = if !seen.insert(*name) {
                Some(format!("`{name}` has more than one value"))
            } else {
                match self.fields.get(name) {
                    None => Some(format!("the body has no field named `{name}`")),
                    Some(Field::Text) => None,
                    Some(Field::Check) => (!matches!(*value, "yes" | "no"))
                        .then(|| format!("`{name}` is a check, so its value is `yes` or `no`")),
                    Some(Field::Choice(values)) => (!values.contains(value))
                        .then(|| format!("no choice named `{name}` has the value `{value}`")),
                }
            };
            if let Some(message) = problem {
                let line = form.line + 1 + index;
                self.errors.push(Error::new(line, "bad-form", message));
            }
        }
    }

    /// Section 2.4: the comments.
    fn comments(&mut self) {
        let doc = self.doc;
        let Some(section) = &doc.comments else { return };
        let mut by_line = HashMap::new();
        blocks_by_line(&doc.body, &mut by_line);
        let list = doc.comment_list();
        let ids: HashSet<&str> = list.iter().filter_map(|comment| comment.id).collect();
        self.definitions(&section.definitions);

        for block in &section.blocks {
            if !matches!(&block.kind, BlockKind::Directive { name, .. } if name == "comment") {
                self.errors.push(Error::new(
                    block.line,
                    "bad-comment",
                    "the comments section holds `comment` directives and nothing else",
                ));
            }
        }
        for comment in &list {
            let mut problems: Vec<String> = Vec::new();
            if comment.by.is_none_or(str::is_empty) {
                problems.push("a comment needs `by`, the name of who wrote it".into());
            }
            if let Some(date) = comment.date.filter(|date| !is_date(date)) {
                problems.push(format!("`{date}` is not a date such as `2026-10-05`"));
            }
            let block = match (comment.at, comment.at_line()) {
                (None, _) => None,
                (Some(at), None) => {
                    problems.push(format!("`{at}` is not a line of the body"));
                    None
                }
                (Some(_), Some(line)) => {
                    let block = by_line.get(&doc.body_line(line)).copied();
                    if block.is_none() {
                        problems.push(format!("no block starts on line {line} of the body"));
                    }
                    block
                }
            };
            match (comment.quote, block) {
                (None, _) => {}
                (Some(_), None) if comment.at.is_none() => {
                    problems.push("a `quote` needs `at`, the line of its block".into())
                }
                (Some(_), None) => {}
                (Some(quote), Some(block)) => {
                    let found = match &block.kind {
                        BlockKind::Paragraph(content) | BlockKind::Heading { content, .. } => {
                            Some(text_of(content).contains(quote))
                        }
                        BlockKind::Table { head, rows, .. } => {
                            let mut cells = head.iter().chain(rows).flat_map(|row| &row.cells);
                            Some(cells.any(|cell| text_of(&cell.content).contains(quote)))
                        }
                        _ => None,
                    };
                    if quote.is_empty() || quote.contains('\u{fffc}') {
                        problems.push("a `quote` is text, and not empty".into());
                    } else if found.is_none() {
                        problems.push("a `quote` needs a paragraph, a heading or a table".into());
                    } else if found == Some(false) {
                        problems.push(format!("the block does not have the text `{quote}`"));
                    }
                }
            }
            if let Some(re) = comment.re {
                if comment.at.is_some() || comment.quote.is_some() {
                    problems.push("a reply has no `at` and no `quote`".into());
                }
                if !ids.contains(re) || comment.id == Some(re) {
                    problems.push(format!("no other comment has the id `{re}`"));
                }
            }
            for message in problems {
                self.errors
                    .push(Error::new(comment.line, "bad-comment", message));
            }
        }
        self.in_comments = true;
        self.blocks(&section.blocks);
        self.in_comments = false;
    }

    /// Section 3.4: `:page{of=<id>}`.
    fn page_reference(&mut self, attrs: &Attrs, content: &[Inline], line: usize) {
        let of = attrs.pairs.iter().find(|(key, _)| key == "of");
        let problem = match of {
            Some((_, id)) if content.is_empty() => (!self.ids.contains(id.as_str())).then(|| {
                (
                    "unknown-id",
                    format!("nothing in the body has the id `{id}`"),
                )
            }),
            _ => Some((
                "bad-directive",
                "a page reference is written `:page{of=<id>}`, with no content".to_string(),
            )),
        };
        if let Some((code, message)) = problem {
            self.errors.push(Error::new(line, code, message));
        }
    }

    fn target(&mut self, target: &str, image: bool, line: usize) {
        let problem = if let Some(id) = asset_id(target) {
            self.doc
                .asset(id)
                .is_none()
                .then(|| ("unknown-asset", format!("no asset has the id `{id}`")))
        } else if image {
            Some((
                "external-image",
                format!("images must be embedded: `{target}` is not an `asset:<id>` target"),
            ))
        } else if let Some(id) = target.strip_prefix('#') {
            (!self.ids.contains(id)).then(|| {
                (
                    "unknown-id",
                    format!("nothing in the body has the id `{id}`"),
                )
            })
        } else {
            (!has_scheme(target))
                .then(|| ("relative-link", format!("`{target}` is a relative link; a PMD file has nothing to resolve it against")))
        };
        if let Some((code, message)) = problem {
            self.errors.push(Error::new(line, code, message));
        }
    }
}

/// A field name: `[a-z][a-z0-9-]*`, as a meta key is.
fn is_field_name(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A language tag, checked for its shape only: two or three letters, then
/// parts of one to eight letters or digits, each after a hyphen.
pub fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let primary = parts.next().unwrap_or("");
    matches!(primary.len(), 2 | 3)
        && primary.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            matches!(part.len(), 1..=8) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}

/// `YYYY-MM-DD`, alone or followed by `Thh:mm:ss` and `Z` or `+hh:mm`.
pub(crate) fn is_date(value: &str) -> bool {
    // Reads `digits` digits at the start of `s`.
    fn number(s: &str, digits: usize) -> Option<(u32, &str)> {
        let (head, rest) = s.split_at_checked(digits)?;
        let all_digits = head.bytes().all(|b| b.is_ascii_digit());
        all_digits
            .then(|| head.parse().ok())
            .flatten()
            .map(|n| (n, rest))
    }
    fn parse(s: &str) -> Option<()> {
        let (year, s) = number(s, 4)?;
        let (month, s) = number(s.strip_prefix('-')?, 2)?;
        let (day, s) = number(s.strip_prefix('-')?, 2)?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => 28 + u32::from(leap),
            _ => return None,
        };
        if !(1..=days).contains(&day) {
            return None;
        }
        if s.is_empty() {
            return Some(());
        }
        let (hour, s) = number(s.strip_prefix('T')?, 2)?;
        let (minute, s) = number(s.strip_prefix(':')?, 2)?;
        let (second, s) = number(s.strip_prefix(':')?, 2)?;
        if hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        if s == "Z" {
            return Some(());
        }
        let (hour, s) = number(s.strip_prefix(['+', '-'])?, 2)?;
        let (minute, s) = number(s.strip_prefix(':')?, 2)?;
        (hour <= 23 && minute <= 59 && s.is_empty()).then_some(())
    }
    parse(value).is_some()
}

fn has_scheme(target: &str) -> bool {
    target.split_once(':').is_some_and(|(scheme, _)| {
        scheme
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
    })
}

#[cfg(test)]
mod tests {
    use crate::{check, parse};

    fn meta_codes(meta: &str) -> Vec<(&'static str, usize)> {
        let src = format!("%PMD-0.1\n%PMD:meta\n{meta}\n%PMD:body\ntext\n%PMD:end\n");
        check(&parse(&src).unwrap())
            .into_iter()
            .map(|e| (e.code, e.line))
            .collect()
    }

    #[test]
    fn meta_keys_with_a_meaning_are_checked() {
        let good = "title: T\nauthor: A\nauthor: B\ndate: 2024-02-29\nlang: pt-BR\nsubject: S\nkeyword: a\nkeyword: b\nother: x\nother: y";
        assert_eq!(meta_codes(good), []);
        assert_eq!(meta_codes("date: 2026-10-05T14:30:00Z"), []);
        assert_eq!(meta_codes("date: 2026-10-05T14:30:00+02:00"), []);
        assert_eq!(meta_codes("lang: zh-Hant-TW"), []);

        assert_eq!(
            meta_codes("title: A\nauthor: B\ntitle: C"),
            [("bad-meta", 5)]
        );
        for bad in [
            "5 October 2026",
            "2026-10",
            "2026-13-01",
            "2025-02-29",
            "2026-10-05T14:30:00",
            "2026-10-05 14:30:00Z",
            "2026-10-05T24:00:00Z",
            "２０２６-10-05",
        ] {
            assert_eq!(
                meta_codes(&format!("date: {bad}")),
                [("bad-meta", 3)],
                "{bad}"
            );
        }
        for bad in ["english", "e", "en_US", "en-", "en-toolongsubtag"] {
            assert_eq!(
                meta_codes(&format!("lang: {bad}")),
                [("bad-meta", 3)],
                "{bad}"
            );
        }
    }

    fn codes(body: &str, tail: &str) -> Vec<(&'static str, usize)> {
        let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n{tail}%PMD:end\n");
        check(&parse(&src).unwrap())
            .into_iter()
            .map(|e| (e.code, e.line))
            .collect()
    }

    #[test]
    fn a_layout_section_is_well_formed_and_names_assets_of_the_file() {
        let assets = "%PMD:asset f font/ttf base64\naGk=\n%PMD:asset p image/png base64\naGk=\n";
        let layout = |records: &str| format!("{assets}%PMD:layout\nversion 1\n{records}\n");
        let good = layout("face f\npage 10 10 1\nimage 0 0 1 1 p\nfont 0 1000 000000\ntext 5 0 a");
        assert_eq!(codes("a", &good), []);
        // The marker is on line 9, so the first face is on line 11.
        assert_eq!(
            codes("a", &layout("face p\nface g\npage 10 10 1")),
            [("bad-layout", 11), ("bad-layout", 12)]
        );
        assert_eq!(
            codes("a", &layout("face f\npage 10 10 1\nimage 0 0 1 1 f")),
            [("bad-layout", 12)]
        );
        assert_eq!(codes("a", &layout("page 10 10")), [("bad-layout", 11)]);
        // A media type is the same in capital letters.
        let good = good
            .replace("font/ttf", "Font/TTF")
            .replace("image/png", "IMAGE/png");
        assert_eq!(codes("a", &good), []);
        assert_eq!(
            codes("a", "%PMD:layout\nversion 7\n"),
            [("unsupported-layout", 6)]
        );
    }

    #[test]
    fn valid_references_pass() {
        let body = "# A {#a}\n\n[up](#a) [out](https://example.com) [mail](mailto:a@example.com) ![pic](asset:p) [file](asset:p)\n\n:span[here]{#b} and [there](#b)";
        assert_eq!(codes(body, "%PMD:asset p image/png base64\naGk=\n"), []);
    }

    #[test]
    fn the_case_of_letters_counts_in_an_asset_id_and_not_before_it() {
        let asset = "%PMD:asset p image/png base64\naGk=\n";
        let good = "![a](ASSET:p) [b](Asset:p) ![c][d]\n\n[d]: aSSeT:p";
        assert_eq!(codes(good, asset), []);
        let bad = "![a](ASSET:P)\n\n[b](asset:P)\n\n![c](ASSET:)\n\n[d](ASSET:x)";
        assert_eq!(
            codes(bad, asset),
            [4, 6, 8, 10].map(|line| ("unknown-asset", line))
        );
    }

    #[test]
    fn inline_directives_are_checked_like_other_content() {
        let body = "# A {#a}\n\n:x[one]{#a} :x[*:y[two]{#b}*]\n\n| h |\n|--|\n| :z{#b} [k](#c) |\n\n:x[[l](m.pmd)]";
        assert_eq!(
            codes(body, ""),
            [
                ("duplicate-id", 6),
                ("duplicate-id", 10),
                ("unknown-id", 10),
                ("relative-link", 12)
            ]
        );
    }

    #[test]
    fn a_target_given_by_a_definition_is_checked_where_it_is_used() {
        let body = "[a] and [b][a]\n\n![c][d]\n\n[e]\n\n[a]: other.pmd\n[d]: https://example.com/w.png \"t\"\n[e]: #nowhere\n[f]: unused.pmd";
        assert_eq!(
            codes(body, ""),
            [
                ("relative-link", 4),
                ("relative-link", 4),
                ("external-image", 6),
                ("unknown-id", 8),
                // The target of one that nothing names is not looked at.
                ("unused-definition", 13)
            ]
        );
    }

    #[test]
    fn html_is_reported_once_for_the_lines_of_a_block() {
        let body = "a <b>c</b> [d](e.pmd) <i>\n\n<div>\nf\n</div>\n\n\\<b> `<b>` 1<2\n\n- g <!-- h -->\n\n| <br> |\n|--|\n| <br> <br> |";
        assert_eq!(
            codes(body, ""),
            [
                ("raw-html", 4),
                ("relative-link", 4),
                ("raw-html", 6),
                ("raw-html", 12),
                ("raw-html", 14),
                ("raw-html", 16)
            ]
        );
        let comments = "%PMD:comments\n::: comment {by=A}\n<b>\n:::\n";
        assert_eq!(codes("a", comments), [("raw-html", 7)]);
    }

    #[test]
    fn html_in_the_text_of_an_image_is_reported() {
        let asset = "%PMD:asset p image/png base64\naGk=\n";
        for image in [
            "![a <b>c</b>](asset:p)",
            "![<!-- a -->](asset:p)",
            "![a *b :c[<i>]*](asset:p)",
            "![a ![b <i>](asset:p) c](asset:p)",
            "[![<br>](asset:p)](to:a) <br>",
            "![a <b>][p]\n\n[p]: asset:p",
        ] {
            assert_eq!(codes(image, asset), [("raw-html", 4)], "{image}");
        }
        for image in [
            r"![a \<b>](asset:p)",
            "![`<b>` 1<2 <https://a.b/>](asset:p)",
        ] {
            assert_eq!(codes(image, asset), [], "{image}");
        }
    }

    #[test]
    fn a_definition_is_named_and_is_the_only_one_of_its_name() {
        // Named by a link, by an image, with other letters, and from a cell.
        let good = "[a] ![b][B] [c d][]\n\n| [e] |\n|--|\n\n[a]: to:a\n[b]: asset:b\n[C  D]: to:c\n[e]:\n  to:e";
        let asset = "%PMD:asset b image/png base64\naGk=\n";
        assert_eq!(codes(good, asset), []);
        // One that nothing names, and a second one of a name, which is the
        // error it gets whether or not the first is named.
        let bad = "[a]\n\n[a]: to:a\n[b]: to:b\n[A]: to:other\n[b]:\n  to:b\n\n> [c]: to:c\n\n[c][nowhere] \\[b]";
        assert_eq!(
            codes(bad, ""),
            [
                ("unused-definition", 7),
                ("duplicate-definition", 8),
                ("duplicate-definition", 9),
                ("unused-definition", 12)
            ]
        );
        // The comments have their own: one of the body is not named by them.
        let comments =
            "%PMD:comments\n::: comment {by=A}\n[a] and [b]\n\n[b]: to:b\n[c]: to:c\n:::\n";
        assert_eq!(
            codes("[a]: to:a", comments),
            [("unused-definition", 4), ("unused-definition", 10)]
        );
        let message = |body: &str| {
            let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n%PMD:end\n");
            check(&parse(&src).unwrap())[0].message.clone()
        };
        assert_eq!(
            message("[old  name]: to:a"),
            "no link and no image names the definition of `[old name]`"
        );
        assert_eq!(
            message("[a]\n\n[a]: to:a\n[a]: to:b"),
            "`[a]` is defined on line 6 already, and that is the one that counts"
        );
    }

    #[test]
    fn a_table_row_has_a_cell_for_each_column() {
        let body = "| a | b |\n|---|---|\n| 1 |\n| 1 | 2 |\n| 1 | 2 | 3 |\n\n> | a |\n> |---|\n> | 1 | 2 |";
        assert_eq!(
            codes(body, ""),
            [("bad-table", 6), ("bad-table", 8), ("bad-table", 12)]
        );
        let comments = "%PMD:comments\n::: comment {by=A}\n| a |\n|---|\n| 1 | 2 |\n:::\n";
        assert_eq!(codes("text", comments), [("bad-table", 9)]);
        // In a `table` directive too, where the row has the cells that are
        // read: no other error follows from those it is written with.
        let table = "::: table\n:: column {type=number}\n| a |\n|---|\n| 1 | x |\n:::";
        assert_eq!(codes(table, ""), [("bad-table", 8)]);
        let message = |body: &str| {
            let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n%PMD:end\n");
            check(&parse(&src).unwrap())[0].message.clone()
        };
        assert_eq!(
            message("| a | b |\n|---|---|\n| 1 |"),
            "row has 1 cell but the table has 2 columns"
        );
        assert_eq!(
            message("| a |\n|---|\n| b | c |"),
            "row has 2 cells but the table has 1 column: a pipe that is text is written `\\|`"
        );
        // A delimiter row under a row with other cells makes no table, and
        // the lines are text: nothing is reported.
        assert_eq!(codes("| a | b |\n|---|\n| 1 |", ""), []);
    }

    #[test]
    fn a_table_row_starts_and_ends_with_a_pipe() {
        // The header row, the delimiter row, and a row without the first
        // pipe, the last, or both: each is reported on its line.
        let body = "a | b\n--- | ---\n| c | d\ne | f |\n| g | h |\ni | j";
        let lines = [4, 5, 6, 7, 9].map(|line| ("bad-table", line));
        assert_eq!(codes(body, ""), lines);
        // A line of text straight after a table is a row of it, with one
        // cell: it is reported for its pipes and for its cells.
        let body = "| a | b |\n|---|---|\n| 1 | 2 |\nTable 1: the numbers.";
        assert_eq!(codes(body, ""), [("bad-table", 7), ("bad-table", 7)]);
        // In a quote, in the comments and in a `table` directive too.
        assert_eq!(codes("> | a |\n> -|\n> | 1 |", ""), [("bad-table", 5)]);
        let comments = "%PMD:comments\n::: comment {by=A}\n| a |\n|---|\n| 1\n:::\n";
        assert_eq!(codes("text", comments), [("bad-table", 9)]);
        let table = "::: table\n| a |\n|---|\n1 |\n:::";
        assert_eq!(codes(table, ""), [("bad-table", 7)]);
        let messages = |body: &str| -> Vec<String> {
            let src = format!("%PMD-0.1\n%PMD:meta\n%PMD:body\n{body}\n%PMD:end\n");
            let errors = check(&parse(&src).unwrap());
            errors.into_iter().map(|error| error.message).collect()
        };
        assert_eq!(
            messages("| a |\n-|\n1"),
            [
                "the delimiter row of a table starts with `|` and ends with `|`",
                "a table row starts with `|`, and ends with `|` or with an attribute block \
                 after it: a blank line ends a table"
            ]
        );
        // With a pipe at both ends, and an attribute block after the last,
        // nothing is reported.
        assert_eq!(codes("| a |\n|---|\n| 1 | {#one}\n\ntext", ""), []);
    }

    #[test]
    fn a_code_block_with_no_closing_line_is_reported_where_it_starts() {
        let body = "```\na\n```\n\n    b\n\n> ~~~ c\n> d\n\n- ```\n\ne\n\n````\nf\n```";
        assert_eq!(
            codes(body, ""),
            [
                ("unclosed-fence", 10),
                ("unclosed-fence", 13),
                ("unclosed-fence", 17)
            ]
        );
    }

    #[test]
    fn a_lang_attribute_is_a_language_tag() {
        let good = "# T {lang=en-GB}\n\n::: q {lang=fr}\n:span[x]{lang=zh-Hant} :span{lang=de}\n:::\n\n:: leaf {lang=it}";
        assert_eq!(codes(good, ""), []);
        let bad = "# T {lang=english}\n\n::: q {lang=\"fr FR\"}\n:span[*:span{lang=e}*]{lang=fr}\n:::\n\n:: leaf {lang=it_IT}";
        assert_eq!(
            codes(bad, ""),
            [
                ("bad-attribute", 4),
                ("bad-attribute", 6),
                ("bad-attribute", 7),
                ("bad-attribute", 10)
            ]
        );
    }

    #[test]
    fn an_id_attribute_is_an_id_and_a_class_attribute_holds_classes() {
        let good = "# T {id=t class='a b'}\n\n[to](#t) :span{id=s} [to](#s)\n\n\
                    ::: table\n:: column {class=num}\n| a |\n|---|\n| 1 | {id=r}\n:::\n\n[to](#r)";
        assert_eq!(codes(good, ""), []);
        let bad = "# T {id='a b'}\n\n# T {#x id=x}\n\n::: q {class='a.b'}\n:span{id=''}\n:::\n\n\
                   ::: table\n:: column {class='a,b'}\n| a |\n|---|\n| 1 | {class=#c}\n:::";
        assert_eq!(
            codes(bad, ""),
            [4, 6, 8, 9, 13, 16].map(|line| ("bad-attribute", line))
        );
        // It is one id, in whichever form.
        let twice = "# T {id=t}\n\n# T {#t}";
        assert_eq!(codes(twice, ""), [("duplicate-id", 6)]);
        // A column has none.
        let column = "::: table\n:: column {id=c}\n| a |\n|---|\n| 1 |\n:::";
        assert_eq!(codes(column, ""), [("bad-column", 5)]);
    }

    #[test]
    fn a_table_directive_holds_one_table_and_its_caption() {
        let table = "| a |\n|--|\n| 1 |";
        for body in [
            format!("::: table {{#t .wide}}\n{table}\n:::"),
            format!("::: table\nA caption.\n\n{table}\n:::"),
            format!("::: table\n{table}\n\nA caption\nof two lines.\n:::"),
        ] {
            assert_eq!(codes(&body, ""), [], "{body}");
        }
        for (body, line) in [
            ("::: table\n:::".to_string(), 4),
            ("::: table\nOnly a caption.\n:::".to_string(), 4),
            (format!("::: table\n{table}\n\n{table}\n:::"), 9),
            (format!("::: table\nOne.\n\n{table}\n\nTwo.\n:::"), 11),
            (format!("::: table\n{table}\n\n- a list\n:::"), 9),
            (format!("::: table\n# Title\n\n{table}\n:::"), 5),
        ] {
            assert_eq!(codes(&body, ""), [("bad-table", line)], "{body}");
        }
    }

    /// The codes for a `table` directive with these lines before a table of
    /// a text column, a number column and a date column, and this last row.
    fn table_codes(attrs: &str, columns: &str, row: &str) -> Vec<(&'static str, usize)> {
        let table = format!("| Item | Net | Due |\n|--|--|--|\n{row}");
        codes(&format!("::: table {attrs}\n{columns}\n{table}\n:::"), "")
    }

    const COLUMNS: &str = ":: column {name=item}\n:: column {name=net type=number decimals=2 unit=EUR .num}\n:: column {type=date}";

    #[test]
    fn columns_are_declared_one_by_one_before_the_table() {
        assert_eq!(table_codes("", COLUMNS, "| a | 1.00 | 2026-10-05 |"), []);
        assert_eq!(table_codes("{header-columns=1}", COLUMNS, "| a | | |"), []);
        assert_eq!(table_codes("{header-columns=3}", "", "| a | b | c |"), []);
        for (attrs, columns, line) in [
            ("", ":: column\n:: column", 5),
            ("", ":: column\n:: column\n:: column\n:: column", 5),
            ("", ":: column {#id}\n:: column\n:: column", 5),
            ("", ":: column {name=Net}\n:: column\n:: column", 5),
            ("", ":: column {name=net-total}\n:: column\n:: column", 5),
            (
                "",
                ":: column {name=a}\n:: column {name=b}\n:: column {name=a}",
                7,
            ),
            ("", ":: column {type=money}\n:: column\n:: column", 5),
            ("", ":: column\n:: column {decimals=2}\n:: column", 6),
            (
                "",
                ":: column\n:: column {type=date unit=day}\n:: column",
                6,
            ),
            (
                "",
                ":: column {type=number decimals=10}\n:: column\n:: column",
                5,
            ),
            (
                "",
                ":: column {type=number decimals=02}\n:: column\n:: column",
                5,
            ),
            (
                "",
                ":: column {type=number unit=\"\"}\n:: column\n:: column",
                5,
            ),
            ("", ":: column {width=3}\n:: column\n:: column", 5),
        ] {
            let found = table_codes(attrs, columns, "| a | b | c |");
            assert_eq!(found, [("bad-column", line)], "{columns}");
        }
        for attrs in [
            "{header-columns=4}",
            "{header-columns=one}",
            "{header-columns=01}",
        ] {
            let found = table_codes(attrs, "", "| a | b | c |");
            assert_eq!(found, [("bad-table", 4)], "{attrs}");
        }
        // A column line after the table or the caption is too late.
        let late = "::: table\nCaption.\n\n:: column\n\n| a |\n|--|\n:::";
        assert_eq!(codes(late, ""), [("bad-column", 7)]);
        // With three colons it can hold something, and is an error then.
        let holds = |text: &str| format!("::: table\n::: column\n{text}:::\n| a |\n|--|\n:::");
        assert_eq!(codes(&holds(""), ""), []);
        assert_eq!(codes(&holds("b\n"), ""), [("bad-column", 5)]);
    }

    #[test]
    fn the_cells_of_a_column_are_of_its_type() {
        for row in [
            "| a | 1238.00 | 2026-10-05 |",
            "| a | -0.05 | 2024-02-29 |",
            "| *a* `b` | | |",
        ] {
            assert_eq!(table_codes("", COLUMNS, row), [], "{row}");
        }
        for row in [
            "| a | 1238 | |",
            "| a | 1238.0 | |",
            "| a | 1,238.00 | |",
            "| a | 1238,00 | |",
            "| a | 01.00 | |",
            "| a | +1.00 | |",
            "| a | -0.00 | |",
            "| a | **1.00** | |",
            "| a | 1\\.00 | |",
            "| a | n/a | |",
            "| a | | 05/10/2026 |",
            "| a | | 2026-02-30 |",
            "| a | | *2026-10-05* |",
        ] {
            assert_eq!(table_codes("", COLUMNS, row), [("bad-cell", 10)], "{row}");
        }
        // Header rows are not held to the types, and each bad cell is reported.
        let two = "| a | x | y |\n| b | 2.00 | 2026-01-01 |\n| c | 3 | 2026-01-01 |";
        assert_eq!(
            table_codes("", COLUMNS, two),
            [("bad-cell", 10), ("bad-cell", 10), ("bad-cell", 12)]
        );
    }

    #[test]
    fn a_page_reference_names_an_id_and_holds_nothing() {
        let good = "# A {#a}\n\nsee :page{of=a} and :page{of=b .wide}\n\n:span[x]{#b}";
        assert_eq!(codes(good, ""), []);
        let bad = "# A {#a}\n\n:page{of=c}\n\n:page[12]{of=a}\n\n:page{to=a}\n\n:page[]";
        assert_eq!(
            codes(bad, ""),
            [
                ("unknown-id", 6),
                ("bad-directive", 8),
                ("bad-directive", 10),
                ("bad-directive", 12)
            ]
        );
    }

    #[test]
    fn fields_have_names_and_the_form_section_fits_them() {
        let body = "Name: :field{name=full-name .wide}\n\n:check{name=agree} I agree\n\n:choice{name=size value=s} S :choice{name=size value=\"extra large\"} XL";
        assert_eq!(codes(body, ""), []);
        let form = "%PMD:form\nfull-name: Ada Lovelace\nagree: yes\nsize: extra large\n";
        assert_eq!(codes(body, form), []);
        assert_eq!(codes(body, "%PMD:form\n"), []);

        let bad = "%PMD:form\nagree: maybe\nsize: m\nother: x\nfull-name: A\nfull-name: B\n";
        assert_eq!(
            codes(body, bad),
            [
                ("bad-form", 10),
                ("bad-form", 11),
                ("bad-form", 12),
                ("bad-form", 14)
            ]
        );

        for (bad, count) in [
            (":field[text]{name=a}", 1),
            (":field{.wide}", 1),
            (":field{name=Full_Name}", 1),
            (":field{name=a} :field{name=a}", 1),
            (":field{name=a} :check{name=a}", 1),
            (":check{name=a} :choice{name=a value=x}", 1),
            (":choice{name=a}", 1),
            (":choice{name=a value=\"\"}", 1),
            (":choice{name=a value=x} :choice{name=a value=x}", 1),
            ("| h |\n|--|\n| *:check{name=a}* :check{name=a} |", 1),
        ] {
            let found = codes(bad, "");
            assert_eq!(found.len(), count, "{bad}");
            assert!(found.iter().all(|(code, _)| *code == "bad-field"), "{bad}");
        }
    }

    /// The codes for a body of `text`, a list and a table, with these comments.
    fn comment_codes(comments: &str) -> Vec<(&'static str, usize)> {
        let body = "# Head {#head}\n\nSome *plain* text\nhere.\n\n- one\n- two\n\n| a | b |\n|--|--|\n| c d | e |\n\n```\ncode\n```";
        codes(body, &format!("%PMD:comments\n{comments}\n"))
    }

    #[test]
    fn comments_point_at_blocks_and_at_their_text() {
        let good = ":: comment {by=A}\n\n::: comment {#c1 at=3 quote=\"plain text here\" by=\"A B\" date=2026-10-05}\nWhy? See [the head](#head).\n:::\n\n:: comment {re=c1 by=C}\n\n:: comment {at=1 quote=Head by=A}\n\n:: comment {at=6 quote=one by=A}\n\n:: comment {at=9 quote=\"c d\" by=A}\n\n:: comment {at=13 by=A}";
        assert_eq!(comment_codes(good), []);

        for bad in [
            "text",
            "::: note\ntext\n:::",
            ":: comment",
            ":: comment {by=\"\"}",
            ":: comment {by=A date=yesterday}",
            ":: comment {by=A at=0}",
            ":: comment {by=A at=x}",
            ":: comment {by=A at=2}",
            ":: comment {by=A at=99}",
            ":: comment {by=A quote=text}",
            ":: comment {by=A at=3 quote=\"\"}",
            ":: comment {by=A at=3 quote=missing}",
            ":: comment {by=A at=3 quote=\"*plain*\"}",
            ":: comment {by=A at=13 quote=code}",
            ":: comment {by=A at=9 quote=\"d e\"}",
            ":: comment {by=A re=nobody}",
            ":: comment {#me by=A re=me}",
            ":: comment {#c1 by=A}\n\n:: comment {by=A re=c1 at=3}",
            "::: comment {by=A}\nsee :page{of=head}\n:::",
            "::: comment {by=A}\n:field{name=n}\n:::",
        ] {
            let found = comment_codes(bad);
            assert_eq!(found.len(), 1, "{bad}: {found:?}");
            assert_eq!(found[0].0, "bad-comment", "{bad}");
        }
        // Comments share their ids with the body, and their links are checked.
        assert_eq!(
            comment_codes(":: comment {#head by=A}"),
            [("duplicate-id", 20)]
        );
        assert_eq!(
            comment_codes("::: comment {by=A}\n[x](#nowhere)\n:::"),
            [("unknown-id", 21)]
        );
    }

    #[test]
    fn no_link_leads_to_the_id_of_a_comment() {
        // Neither from the body nor from a comment, nor does a page
        // reference: a comment is no part of the document's pages.
        let comments = "%PMD:comments\n::: comment {#c by=A}\n:span[b]{#d} [e](#c)\n:::\n";
        assert_eq!(codes("text", comments), [("unknown-id", 7)]);
        assert_eq!(
            codes("[a](#c) :page{of=d}", &comments.replace("[e](#c)", "")),
            [("unknown-id", 4), ("unknown-id", 4)]
        );
        // The ids of both are counted together.
        assert_eq!(
            codes("# A {#c}", &comments.replace("[e](#c)", "")),
            [("duplicate-id", 6)]
        );
    }

    #[test]
    fn broken_references_are_reported_in_line_order() {
        let body = "# A {#a}\n\n::: note {#a}\n[x](#b) ![y](asset:z)\n\n- ![w](https://example.com/w.png)\n- [v](other.pmd)\n:::";
        assert_eq!(
            codes(body, "%PMD:asset p image/png base64\n!!!\n"),
            [
                ("duplicate-id", 6),
                ("unknown-id", 7),
                ("unknown-asset", 7),
                ("external-image", 9),
                ("relative-link", 10),
                ("bad-base64", 13)
            ]
        );
    }
}
