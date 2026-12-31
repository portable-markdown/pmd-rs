//! Changes to the text of a file that a tool makes for its writer.

use crate::attrs::parse_attrs;
use crate::block::parts_cells;
use crate::check::fixes;
use crate::container::parse;
use crate::error::Error;

/// The file `src` with every cell that a formula is about holding what the
/// formula gives: section 3.5 of `SPEC.md`. A cell keeps its width where the
/// new number fits in it. Nothing else in the file changes.
///
/// A formula reads the numbers as the cells hold them, so a cell that is
/// worked out from another one is right one round after it. The rounds end
/// when no cell is left to change.
pub fn recalculated(src: &str) -> Result<String, Error> {
    let mut text = src.to_string();
    // Each round but the last puts at least one cell right for good, unless
    // the formulas go round in a circle, which the count of lines ends.
    let rounds = text.split('\n').count();
    for _ in 0..rounds {
        let fixes = fixes(&parse(&text)?);
        if fixes.is_empty() {
            break;
        }
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let mut changed = false;
        for fix in &fixes {
            let Some(line) = lines.get_mut(fix.line - 1) else {
                continue;
            };
            if let Some(written) = with_cell(line, fix.column, &fix.value) {
                changed |= written != *line;
                *line = written;
            }
        }
        if !changed {
            break;
        }
        text = lines.join("\n");
    }
    Ok(text)
}

/// The row `line` of a table with `value` in its cell `column`, counted
/// from zero. The cells are found as the parser finds them: `\|` is no end
/// of a cell, and neither is a pipe in the attribute block that ends the row.
fn with_cell(line: &str, column: usize, value: &str) -> Option<String> {
    let bytes = line.as_bytes();
    let first = line.find('|')? + 1;
    let (mut start, mut cell) = (first, 0);
    for at in first..bytes.len() {
        if !parts_cells(bytes, at) {
            continue;
        }
        if cell == column {
            let held = &line[start..at];
            let after = held.len() - held.trim_end().len();
            // The number keeps its right edge, and the cell its width.
            let after = if held.trim().is_empty() {
                1
            } else {
                after.max(1)
            };
            let before = held.len().saturating_sub(after + value.len()).max(1);
            let mut out = String::with_capacity(line.len() + value.len());
            out.push_str(&line[..start]);
            out.extend(std::iter::repeat_n(' ', before));
            out.push_str(value);
            out.extend(std::iter::repeat_n(' ', after));
            out.push_str(&line[at..]);
            return Some(out);
        }
        cell += 1;
        start = at + 1;
        // The row ends here, short of the cell that was asked for.
        if parse_attrs(line[start..].trim_matches([' ', '\t'])).is_some() {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;

    const INVOICE: &str = "%PMD-0.1\n%PMD:meta\ntitle: Invoice\n%PMD:body\n\
        ::: table\n\
        :: column {name=item}\n\
        :: column {name=qty type=number}\n\
        :: column {name=price type=number decimals=2}\n\
        :: column {name=net type=number decimals=2 is=\"qty * price\"}\n\
        \n\
        | Item  | Qty | Price |     Net |\n\
        |:------|----:|------:|--------:|\n\
        | Paper |  12 |  4.50 |   54.00 |\n\
        | Toner |  20 | 61.90 | 1238.00 |\n\
        | Sum   |   < |     < | 1292.00 | {name=subtotal for=net is=\"sum(above)\"}\n\
        | VAT   |   < |     < |  284.24 | {name=vat for=net is=\"round(subtotal * 0.22, 2)\"}\n\
        | Total |   < |     < | 1576.24 | {for=net is=\"subtotal + vat\"}\n\
        :::\n%PMD:end\n";

    fn codes(src: &str) -> Vec<&'static str> {
        let errors = check(&parse(src).unwrap());
        errors.iter().map(|error| error.code).collect()
    }

    #[test]
    fn a_file_whose_numbers_are_right_is_given_back_as_it_is() {
        assert_eq!(recalculated(INVOICE).unwrap(), INVOICE);
    }

    #[test]
    fn a_cell_that_was_emptied_holds_its_number_again() {
        // The total's cell, and then a line's, which the subtotal sums.
        for (held, wrong) in [("| 1576.24 |", 1), ("|   54.00 |", 2)] {
            let emptied = INVOICE.replace(held, "|         |");
            assert_eq!(codes(&emptied), ["wrong-value"].repeat(wrong), "{held}");
            assert_eq!(recalculated(&emptied).unwrap(), INVOICE, "{held}");
        }
    }

    #[test]
    fn a_row_with_no_pipe_at_its_start_is_left_as_it_is() {
        // Its cells are not where a row has them, and nothing is put in one.
        let bare = INVOICE.replace(
            "| Paper |  12 |  4.50 |   54.00 |",
            "Paper |  12 |  4.50 |   55.00 |",
        );
        assert_eq!(codes(&bare), ["wrong-value", "bad-table", "wrong-value"]);
        let settled = recalculated(&bare).unwrap();
        assert!(settled.contains("Paper |  12 |  4.50 |   55.00 |"));
        assert_eq!(codes(&settled), ["wrong-value", "bad-table"]);
    }

    #[test]
    fn a_changed_number_goes_through_every_cell_that_is_worked_out_from_it() {
        let changed = INVOICE.replace("|  20 |", "|  21 |");
        assert_eq!(codes(&changed), ["wrong-value"]);
        let settled = recalculated(&changed).unwrap();
        assert_eq!(codes(&settled), [] as [&str; 0]);
        let rows: Vec<&str> = settled
            .lines()
            .filter(|line| line.starts_with('|'))
            .collect();
        assert_eq!(
            rows[3..],
            [
                "| Toner |  21 | 61.90 | 1299.90 |",
                "| Sum   |   < |     < | 1353.90 | {name=subtotal for=net is=\"sum(above)\"}",
                "| VAT   |   < |     < |  297.86 | {name=vat for=net is=\"round(subtotal * 0.22, 2)\"}",
                "| Total |   < |     < | 1651.76 | {for=net is=\"subtotal + vat\"}",
            ]
        );
        // Nothing but those four cells is different.
        let same = |(a, b): &(&str, &str)| a == b;
        assert_eq!(
            changed
                .lines()
                .zip(settled.lines())
                .filter(|pair| !same(pair))
                .count(),
            4
        );
    }

    #[test]
    fn a_pipe_in_the_attribute_block_of_a_row_ends_no_cell() {
        let row = r#"| Total | 2 | {for=net is="sum(above)" note="net | gross"}"#;
        assert_eq!(
            with_cell(row, 1, "7").unwrap(),
            r#"| Total | 7 | {for=net is="sum(above)" note="net | gross"}"#
        );
        // The row is short: it has no third cell to hold the number.
        assert_eq!(with_cell(row, 2, "7"), None);
        assert_eq!(with_cell(&format!("{row}  "), 2, "7"), None);
        // What is not an attribute block is a cell.
        assert_eq!(
            with_cell("| Total | {x | y} |", 1, "7").unwrap(),
            "| Total |  7 | y} |"
        );

        // Nothing of such a row is lost, and the checker says what is wrong.
        let total = r#"| Total |   < |     < | 1576.24 | {for=net is="subtotal + vat"}"#;
        let short = r#"| Total |   < |     < | {for=net is="subtotal + vat" note="net | gross"}"#;
        let changed = INVOICE.replace(total, short);
        assert_eq!(recalculated(&changed).unwrap(), changed);
        assert_eq!(codes(&changed), ["wrong-value", "bad-table"]);
    }

    #[test]
    fn a_cell_grows_for_a_number_that_does_not_fit_and_an_empty_one_is_filled() {
        assert_eq!(
            with_cell("| a | 1.00 |", 1, "1000.00").unwrap(),
            "| a | 1000.00 |"
        );
        assert_eq!(with_cell("| a || b |", 1, "7").unwrap(), "| a | 7 | b |");
        assert_eq!(with_cell("| a |      |", 1, "7").unwrap(), "| a |    7 |");
        assert_eq!(with_cell("| a | 1.00 |", 1, "").unwrap(), "| a |      |");
        assert_eq!(
            with_cell(r"> | a \| b | 1 | {.sum}", 1, "22").unwrap(),
            r"> | a \| b | 22 | {.sum}"
        );
        assert_eq!(with_cell("| a | 1 |", 2, "7"), None);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_changed() {
        assert_eq!(recalculated("%PMD-0.1\n").unwrap_err().code, "missing-end");
    }
}
