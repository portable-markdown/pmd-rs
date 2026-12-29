use std::fmt::Write;

use crate::ast::{Align, Attrs, Block, BlockKind, Document, Encoding, Inline, Join, TableRow};

/// Serializes a document as compact JSON. Assets are listed without their data.
pub fn to_json(doc: &Document<'_>) -> String {
    let mut s = String::new();
    let _ = write!(
        s,
        "{{\"pmd\":\"{}.{}\",\"meta\":",
        doc.version.0, doc.version.1
    );
    list(&mut s, &doc.meta, |s, (key, value)| {
        s.push('[');
        string(s, key);
        s.push(',');
        string(s, value);
        s.push(']');
    });
    s.push_str(",\"body\":");
    list(&mut s, &doc.body, block);
    s.push_str(",\"assets\":");
    list(&mut s, &doc.assets, |s, asset| {
        s.push_str("{\"id\":");
        string(s, asset.id);
        s.push_str(",\"mediaType\":");
        string(s, asset.media_type);
        let encoding = match asset.encoding {
            Encoding::Utf8 => "utf8",
            Encoding::Base64 => "base64",
        };
        let _ = write!(s, ",\"encoding\":\"{encoding}\",\"line\":{}}}", asset.line);
    });
    if let Some(form) = &doc.form {
        s.push_str(",\"form\":");
        list(&mut s, &form.entries, |s, (name, value)| {
            s.push('[');
            string(s, name);
            s.push(',');
            string(s, value);
            s.push(']');
        });
    }
    if let Some(comments) = &doc.comments {
        s.push_str(",\"comments\":");
        list(&mut s, &comments.blocks, block);
    }
    let _ = write!(
        s,
        ",\"hasStyle\":{},\"hasLayout\":{},\"hasSignature\":{}}}",
        doc.style.is_some(),
        doc.layout.is_some(),
        doc.signature.is_some()
    );
    s
}

fn list<T>(s: &mut String, items: &[T], mut each: impl FnMut(&mut String, &T)) {
    s.push('[');
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        each(s, item);
    }
    s.push(']');
}

fn string(s: &mut String, value: &str) {
    s.push('"');
    for c in value.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\t' => s.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(s, "\\u{:04x}", u32::from(c));
            }
            c => s.push(c),
        }
    }
    s.push('"');
}

fn blocks(s: &mut String, items: &[Block]) {
    list(s, items, block);
}

fn inlines(s: &mut String, items: &[Inline]) {
    list(s, items, inline);
}

fn attributes(s: &mut String, attrs: &Attrs) {
    if let Some(id) = &attrs.id {
        s.push_str(",\"id\":");
        string(s, id);
    }
    if !attrs.classes.is_empty() {
        s.push_str(",\"classes\":");
        list(s, &attrs.classes, |s, class| string(s, class));
    }
    if !attrs.pairs.is_empty() {
        s.push_str(",\"attrs\":{");
        for (i, (key, value)) in attrs.pairs.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            string(s, key);
            s.push(':');
            string(s, value);
        }
        s.push('}');
    }
}

fn block(s: &mut String, b: &Block) {
    let _ = write!(s, "{{\"line\":{},\"type\":", b.line);
    match &b.kind {
        BlockKind::Heading {
            level,
            attrs,
            content,
        } => {
            let _ = write!(s, "\"heading\",\"level\":{level}");
            attributes(s, attrs);
            s.push_str(",\"content\":");
            inlines(s, content);
        }
        BlockKind::Paragraph(content) => {
            s.push_str("\"paragraph\",\"content\":");
            inlines(s, content);
        }
        BlockKind::Math { tex } => {
            s.push_str("\"math\",\"tex\":");
            string(s, tex);
        }
        BlockKind::Code { info, text, .. } => {
            s.push_str("\"code\",\"info\":");
            string(s, info);
            s.push_str(",\"text\":");
            string(s, text);
        }
        BlockKind::Quote(children) => {
            s.push_str("\"quote\",\"children\":");
            blocks(s, children);
        }
        BlockKind::List {
            start,
            items,
            ticked,
        } => {
            let _ = write!(s, "\"list\",\"ordered\":{}", start.is_some());
            if let Some(n) = start {
                let _ = write!(s, ",\"start\":{n}");
            }
            s.push_str(",\"items\":");
            list(s, items, |s, item| blocks(s, item));
            // For a list with a box, what each item's box is: `null` for
            // an item that has none.
            if ticked.iter().any(Option::is_some) {
                s.push_str(",\"ticked\":");
                let each: Vec<usize> = (0..items.len()).collect();
                list(s, &each, |s, &i| {
                    s.push_str(match crate::ast::ticked(ticked, i) {
                        None => "null",
                        Some(true) => "true",
                        Some(false) => "false",
                    });
                });
            }
        }
        BlockKind::Table {
            align, head, rows, ..
        } => {
            s.push_str("\"table\",\"align\":");
            list(s, align, |s, a| {
                string(
                    s,
                    match a {
                        Align::None => "none",
                        Align::Left => "left",
                        Align::Center => "center",
                        Align::Right => "right",
                    },
                )
            });
            s.push_str(",\"head\":");
            list(s, head, table_row);
            s.push_str(",\"rows\":");
            list(s, rows, table_row);
        }
        BlockKind::Rule => s.push_str("\"rule\""),
        BlockKind::Html(text) => {
            s.push_str("\"html\",\"text\":");
            string(s, text);
        }
        BlockKind::Directive {
            name,
            attrs,
            children,
        } => {
            s.push_str("\"directive\",\"name\":");
            string(s, name);
            attributes(s, attrs);
            s.push_str(",\"children\":");
            blocks(s, children);
        }
    }
    s.push('}');
}

fn table_row(s: &mut String, row: &TableRow) {
    let _ = write!(s, "{{\"line\":{}", row.line);
    attributes(s, &row.attrs);
    s.push_str(",\"cells\":");
    list(s, &row.cells, |s, cell| match cell.join {
        Some(Join::Before) => s.push_str("{\"join\":\"before\"}"),
        Some(Join::Above) => s.push_str("{\"join\":\"above\"}"),
        None => inlines(s, &cell.content),
    });
    s.push('}');
}

fn inline(s: &mut String, i: &Inline) {
    s.push_str("{\"type\":");
    match i {
        Inline::Text(text) => {
            s.push_str("\"text\",\"text\":");
            string(s, text);
        }
        Inline::Emph(content) => {
            s.push_str("\"emph\",\"content\":");
            inlines(s, content);
        }
        Inline::Strong(content) => {
            s.push_str("\"strong\",\"content\":");
            inlines(s, content);
        }
        Inline::Strike(content) => {
            s.push_str("\"strike\",\"content\":");
            inlines(s, content);
        }
        Inline::Code(text) => {
            s.push_str("\"code\",\"text\":");
            string(s, text);
        }
        Inline::Math { tex, display } => {
            s.push_str("\"math\",\"tex\":");
            string(s, tex);
            if *display {
                s.push_str(",\"display\":true");
            }
        }
        Inline::Link {
            target,
            title,
            content,
        } => {
            s.push_str("\"link\",\"target\":");
            string(s, target);
            if !title.is_empty() {
                s.push_str(",\"title\":");
                string(s, title);
            }
            s.push_str(",\"content\":");
            inlines(s, content);
        }
        Inline::Image { target, title, alt } => {
            s.push_str("\"image\",\"target\":");
            string(s, target);
            if !title.is_empty() {
                s.push_str(",\"title\":");
                string(s, title);
            }
            s.push_str(",\"alt\":");
            string(s, alt);
        }
        Inline::Directive {
            name,
            attrs,
            content,
        } => {
            s.push_str("\"directive\",\"name\":");
            string(s, name);
            attributes(s, attrs);
            s.push_str(",\"content\":");
            inlines(s, content);
        }
        Inline::Html(text) => {
            s.push_str("\"html\",\"text\":");
            string(s, text);
        }
        Inline::SoftBreak => s.push_str("\"softbreak\""),
        Inline::HardBreak => s.push_str("\"hardbreak\""),
    }
    s.push('}');
}

#[cfg(test)]
mod tests {
    use crate::{parse, to_json};

    #[test]
    fn a_joined_place_says_which_cell_it_joins() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\n::: table\n| a | < |\n|--|--|\n| b | c |\n| ^ | \\^ |\n:::\n%PMD:end\n";
        let json = to_json(&parse(src).unwrap());
        assert!(json.contains(r#""cells":[[{"type":"text","text":"a"}],{"join":"before"}]"#));
        assert!(json.contains(r#""cells":[{"join":"above"},[{"type":"text","text":"^"}]]"#));
    }

    #[test]
    fn a_list_says_which_items_have_a_box() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\n- a\n- [ ] b\n- [x] c\n\n1. d\n%PMD:end\n";
        let json = to_json(&parse(src).unwrap());
        let boxed = concat!(
            r#"{"line":4,"type":"list","ordered":false,"items":["#,
            r#"[{"line":4,"type":"paragraph","content":[{"type":"text","text":"a"}]}],"#,
            r#"[{"line":5,"type":"paragraph","content":[{"type":"text","text":"b"}]}],"#,
            r#"[{"line":6,"type":"paragraph","content":[{"type":"text","text":"c"}]}]],"#,
            r#""ticked":[null,false,true]}"#
        );
        assert!(json.contains(boxed), "{json}");
        // A list with no box says nothing of boxes.
        assert_eq!(json.matches("\"ticked\"").count(), 1);
    }

    #[test]
    fn html_is_given_as_the_text_it_is() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\na <b>\n\n<div>\n\"c\"\n%PMD:end\n";
        assert_eq!(
            to_json(&parse(src).unwrap()),
            concat!(
                r#"{"pmd":"0.1","meta":[],"body":["#,
                r#"{"line":4,"type":"paragraph","content":[{"type":"text","text":"a "},{"type":"html","text":"<b>"}]},"#,
                r#"{"line":6,"type":"html","text":"<div>\n\"c\""}"#,
                r#"],"assets":[],"#,
                r#""hasStyle":false,"hasLayout":false,"hasSignature":false}"#
            )
        );
    }

    #[test]
    fn math_keeps_its_tex_and_display_kind() {
        let src = "%PMD-0.1\n%PMD:meta\n%PMD:body\na $x^2$\n\n$$\ny^2\n$$\n%PMD:end\n";
        let json = to_json(&parse(src).unwrap());
        assert!(json.contains(r#"{"type":"math","tex":"x^2"}"#), "{json}");
        assert!(
            json.contains(r#"{"line":6,"type":"math","tex":"y^2"}"#),
            "{json}"
        );
    }

    #[test]
    fn serializes_structure_and_escapes_strings() {
        let src = "%PMD-0.1\n%PMD:meta\ntitle: A \"B\"\n%PMD:body\n# T {#t .c k=v}\n\na\\\n`b\\c`\n%PMD:asset p text/plain utf8\nx\n%PMD:form\nn: v\n%PMD:end\n";
        assert_eq!(
            to_json(&parse(src).unwrap()),
            concat!(
                r#"{"pmd":"0.1","meta":[["title","A \"B\""]],"body":["#,
                r#"{"line":5,"type":"heading","level":1,"id":"t","classes":["c"],"attrs":{"k":"v"},"content":[{"type":"text","text":"T"}]},"#,
                r#"{"line":7,"type":"paragraph","content":[{"type":"text","text":"a"},{"type":"hardbreak"},{"type":"code","text":"b\\c"}]}"#,
                r#"],"assets":[{"id":"p","mediaType":"text/plain","encoding":"utf8","line":9}],"#,
                r#""form":[["n","v"]],"#,
                r#""hasStyle":false,"hasLayout":false,"hasSignature":false}"#
            )
        );
    }
}
