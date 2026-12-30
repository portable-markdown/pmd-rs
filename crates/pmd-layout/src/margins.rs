//! Page margin boxes: section 3.6 of `LAYOUT.md`.

use pmd_parser::{Document, Error};
use pmd_style::{ContentPart, MarginPosition, Page, Stylesheet, TextAlign};

use crate::fonts::Fonts;
use crate::text::{self, ParaBuilder, Problem, Shaper};
use crate::{Item, PageNumber};

/// Adds the margin boxes to every page. They are painted after the body and
/// do not move it, so the number of pages is already final.
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint(
    doc: &Document<'_>,
    sheet: &Stylesheet,
    fonts: &Fonts,
    shaper: &mut Shaper,
    page: Page,
    numbers: &[PageNumber],
    pages: &mut [Vec<Item>],
    warnings: &mut Vec<Error>,
) -> Result<(), Error> {
    let left = page.margin_left;
    let content_width = page.width - page.margin_left - page.margin_right;
    // The rule of each box that was already reported as too wide.
    let mut reported: Vec<usize> = Vec::new();

    for (index, items) in pages.iter_mut().enumerate() {
        for position in MarginPosition::ALL {
            let Some(margin_box) = sheet.margin_box(position, index == 0) else {
                continue;
            };
            let line = margin_box.line;
            let fail = |(code, message): Problem| Error::new(line, code, message);

            let mut content = String::new();
            for part in &margin_box.content {
                match part {
                    ContentPart::Text(text) => content.push_str(text),
                    // Without a style of its own, a counter is written as the page's label is.
                    ContentPart::Page(style) => {
                        let style = style.unwrap_or(numbers[index].style);
                        content.push_str(&style.format(numbers[index].number))
                    }
                    ContentPart::Pages(style) => {
                        let style = style.unwrap_or(numbers[index].style);
                        content.push_str(&style.format(numbers[index].last))
                    }
                    ContentPart::Meta(key) => {
                        content.push_str(doc.meta_value(key).ok_or_else(|| {
                            let message = format!("the meta section has no `{key}`");
                            Error::new(line, "unknown-meta", message)
                        })?)
                    }
                }
            }
            if content.is_empty() {
                continue;
            }

            // One line of text, with its spaces kept and no line breaking.
            let style = sheet.margin_box_style(margin_box);
            let mut builder = ParaBuilder::new(true);
            let span = builder.span(style.clone(), false, fonts);
            content.chars().for_each(|ch| builder.push(span, ch));
            let prepared = text::prepare(line, builder.finish(), fonts, shaper).map_err(fail)?;

            let width = prepared.width();
            if width > content_width && !reported.contains(&line) {
                reported.push(line);
                warnings.push(Error::new(
                    line,
                    "overfull-line",
                    "a margin box is wider than the page's content area",
                ));
            }
            let x = match position.align() {
                TextAlign::Center => left + (content_width - width).div_euclid(2),
                TextAlign::End => left + content_width - width,
                TextAlign::Start | TextAlign::Justify => left,
            };
            // The line is centred vertically in its margin.
            let (margin_top, margin) = if position.is_top() {
                (0, page.margin_top)
            } else {
                (page.height - page.margin_bottom, page.margin_bottom)
            };
            let line_top = margin_top + (margin - style.line_height()).div_euclid(2);
            let baseline = line_top + text::baseline(&style, fonts).map_err(fail)?;
            items.extend(prepared.place_at(x, baseline, fonts));
        }
    }
    Ok(())
}
