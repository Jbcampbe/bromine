//! Edits over a rectangle of cells: copy, paste, clear, and fill.
//!
//! A rectangle is a list of table rows and a range of columns. The rows are a
//! list because the grid sorts and filters without moving data, so rows that sit
//! next to each other on screen can be anywhere in the file.
//!
//! Every edit goes through [`TableEdits`], and each function is one undo step.

use std::ops::Range;

use crate::{CoreError, Table, TableEdits};

/// The rectangle as tab-separated text, which spreadsheets paste into shape.
///
/// A value that holds a tab or a line break is quoted, or it would come back as
/// several cells. One plain cell is copied bare, so it can be pasted into any
/// other app without surprise quotes.
pub fn copy_block(table: &Table, rows: &[usize], columns: Range<usize>) -> String {
    let single = rows.len() == 1 && columns.len() == 1;
    let mut text = String::new();
    for (index, &row) in rows.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        for column in columns.clone() {
            if column > columns.start {
                text.push('\t');
            }
            let value = table.get(row, column).unwrap_or_default();
            if value.contains(['\t', '\n', '\r']) || (!single && value.starts_with('"')) {
                text.push('"');
                text.push_str(&value.replace('"', "\"\""));
                text.push('"');
            } else {
                text.push_str(value);
            }
        }
    }
    // The reader drops one final line break, because most apps add one. When
    // the last row is itself empty, that break is data and has to survive.
    if rows.len() > 1 && text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Read clipboard text as rows of cells.
///
/// Tabs separate cells and line breaks separate rows. Text with neither is one
/// cell, exactly as it stands.
pub fn parse_block(text: &str) -> Vec<Vec<String>> {
    if text.is_empty() {
        return Vec::new();
    }
    if !text.contains(['\t', '\n', '\r']) {
        return vec![vec![text.to_string()]];
    }

    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut rest = text;
    loop {
        let (value, after) = parse_field(rest);
        row.push(value);
        if let Some(next) = after.strip_prefix('\t') {
            rest = next;
            continue;
        }
        rows.push(std::mem::take(&mut row));
        rest = match strip_line_break(after) {
            Some(next) if !next.is_empty() => next,
            _ => return rows,
        };
    }
}

/// One cell, and the text from its separator on.
fn parse_field(text: &str) -> (String, &str) {
    if let Some(quoted) = text.strip_prefix('"')
        && let Some((value, after)) = parse_quoted(quoted)
    {
        return (value, after);
    }
    let end = text.find(['\t', '\n', '\r']).unwrap_or(text.len());
    (text[..end].to_string(), &text[end..])
}

/// A quoted cell, or `None` when the quotes are ordinary characters.
///
/// Prose such as `"yes" she said` starts with a quote and is not a quoted cell:
/// the closing quote has to be the last thing before a separator.
fn parse_quoted(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut rest = text;
    loop {
        let quote = rest.find('"')?;
        value.push_str(&rest[..quote]);
        rest = &rest[quote + 1..];
        if let Some(next) = rest.strip_prefix('"') {
            value.push('"');
            rest = next;
        } else if rest.is_empty() || rest.starts_with(['\t', '\n', '\r']) {
            return Some((value, rest));
        } else {
            return None;
        }
    }
}

fn strip_line_break(text: &str) -> Option<&str> {
    text.strip_prefix("\r\n")
        .or_else(|| text.strip_prefix('\n'))
        .or_else(|| text.strip_prefix('\r'))
}

/// Where a paste landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pasted {
    /// The table rows that were written, in the order they were pasted.
    pub rows: Vec<usize>,
    pub columns: Range<usize>,
}

/// Write `block` with its top-left cell at the first of `rows` and at
/// `selected_columns.start`.
///
/// `rows` is every visible row from the top of the selection down, and
/// `selected_rows` says how many of them are selected. When the selection is a
/// whole number of blocks tall or wide, the block repeats to fill it. A block
/// that runs off the bottom or the right edge adds the rows and columns it needs.
pub fn paste_block(
    edits: &mut TableEdits,
    table: &mut Table,
    rows: &[usize],
    selected_rows: usize,
    selected_columns: Range<usize>,
    block: &[Vec<String>],
) -> Result<Pasted, CoreError> {
    let block_height = block.len();
    let block_width = block.iter().map(Vec::len).max().unwrap_or(0);
    let first = selected_columns.start;
    if block_height == 0 || block_width == 0 {
        return Ok(Pasted {
            rows: Vec::new(),
            columns: first..first,
        });
    }
    let height = repeated(block_height, selected_rows);
    let width = repeated(block_width, selected_columns.len());

    edits.transaction(table, |edits, table| {
        while table.column_count() < first + width {
            let index = table.column_count();
            edits.insert_column(table, index, format!("column {}", index + 1));
        }
        let mut targets: Vec<usize> = rows.iter().copied().take(height).collect();
        let missing = height - targets.len();
        if missing > 0 {
            let blank = vec![String::new(); table.column_count()];
            let start = edits.insert_rows(table, table.row_count(), vec![blank; missing]);
            targets.extend(start..start + missing);
        }

        let mut cells = Vec::with_capacity(height * width);
        for (y, &row) in targets.iter().enumerate() {
            let source = &block[y % block_height];
            for x in 0..width {
                let value = source.get(x % block_width).cloned().unwrap_or_default();
                cells.push((row, first + x, value));
            }
        }
        edits.set_cells(table, cells)?;
        Ok(Pasted {
            rows: targets,
            columns: first..first + width,
        })
    })
}

/// How far a block runs along one axis of a selection.
fn repeated(block: usize, selected: usize) -> usize {
    if selected > 0 && selected.is_multiple_of(block) {
        selected
    } else {
        block
    }
}

/// Empty every cell in the rectangle. Returns how many cells changed.
pub fn clear_block(
    edits: &mut TableEdits,
    table: &mut Table,
    rows: &[usize],
    columns: Range<usize>,
) -> Result<usize, CoreError> {
    let cells = rows
        .iter()
        .flat_map(|&row| {
            columns
                .clone()
                .map(move |column| (row, column, String::new()))
        })
        .collect();
    edits.set_cells(table, cells)
}

/// Copy `source`'s values into every one of `rows`. Returns how many changed.
pub fn fill_down(
    edits: &mut TableEdits,
    table: &mut Table,
    source: usize,
    rows: &[usize],
    columns: Range<usize>,
) -> Result<usize, CoreError> {
    let mut cells = Vec::with_capacity(rows.len() * columns.len());
    for &row in rows {
        for column in columns.clone() {
            let value = table.get(source, column).unwrap_or_default();
            cells.push((row, column, value.to_string()));
        }
    }
    edits.set_cells(table, cells)
}

/// Copy each row's value in `source` across `columns`. Returns how many changed.
pub fn fill_right(
    edits: &mut TableEdits,
    table: &mut Table,
    rows: &[usize],
    source: usize,
    columns: Range<usize>,
) -> Result<usize, CoreError> {
    let mut cells = Vec::with_capacity(rows.len() * columns.len());
    for &row in rows {
        let value = table.get(row, source).unwrap_or_default();
        for column in columns.clone() {
            cells.push((row, column, value.to_string()));
        }
    }
    edits.set_cells(table, cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        rows(&[&["1", "2", "3"], &["4", "5", "6"], &["7", "8", "9"]])
    }

    fn rows(values: &[&[&str]]) -> Table {
        let width = values[0].len();
        Table::new(
            (0..width).map(|column| format!("h{column}")).collect(),
            values
                .iter()
                .map(|row| row.iter().map(|value| value.to_string()).collect())
                .collect(),
        )
    }

    fn block(values: &[&[&str]]) -> Vec<Vec<String>> {
        rows(values).rows().to_vec()
    }

    #[test]
    fn copying_and_parsing_give_the_same_cells_back() {
        let blocks: &[&[&[&str]]] = &[
            &[&["a", "b"], &["c", "d"]],
            &[&["tab\there", "line\nbreak"], &["\"quoted\"", "say \"hi\""]],
            &[&["a"], &[""], &[""]],
            &[&["", ""], &["", ""]],
            &[&["\r\n"]],
            &[&["\"lone"]],
        ];
        for values in blocks {
            let table = rows(values);
            let every: Vec<usize> = (0..table.row_count()).collect();
            let text = copy_block(&table, &every, 0..table.column_count());
            assert_eq!(parse_block(&text), block(values), "through {text:?}");
        }
    }

    #[test]
    fn text_from_other_apps_is_read_the_way_it_looks() {
        assert_eq!(
            parse_block("a\tb\r\nc\td\r\n"),
            block(&[&["a", "b"], &["c", "d"]])
        );
        assert_eq!(
            parse_block("\"yes\" she said\nno"),
            block(&[&["\"yes\" she said"], &["no"]])
        );
        assert_eq!(parse_block("a\n\nb"), block(&[&["a"], &[""], &["b"]]));
        assert!(parse_block("").is_empty());
    }

    #[test]
    fn a_paste_past_the_edges_grows_the_table_in_one_step() {
        let mut table = table();
        let mut edits = TableEdits::default();
        let values = block(&[&["a", "b"], &["c", "d"]]);

        let pasted = paste_block(&mut edits, &mut table, &[2], 1, 2..3, &values).unwrap();

        assert_eq!(pasted.rows, [2, 3]);
        assert_eq!(pasted.columns, 2..4);
        assert_eq!(table.row(2).unwrap(), ["7", "8", "a", "b"]);
        assert_eq!(table.row(3).unwrap(), ["", "", "c", "d"]);
        assert_eq!(table.header(3), Some("column 4"));

        edits.undo(&mut table);
        assert_eq!(table, self::table());
        assert!(!edits.can_undo());
    }

    #[test]
    fn a_paste_repeats_only_when_it_fits_the_selection_exactly() {
        let mut filled = table();
        let mut edits = TableEdits::default();
        let one = block(&[&["x"]]);
        paste_block(&mut edits, &mut filled, &[0, 1, 2], 3, 0..2, &one).unwrap();
        assert_eq!(
            filled,
            rows(&[&["x", "x", "3"], &["x", "x", "6"], &["x", "x", "9"]])
        );

        let mut uneven = table();
        let two = block(&[&["x"], &["y"]]);
        paste_block(&mut edits, &mut uneven, &[0, 1, 2], 3, 0..1, &two).unwrap();
        assert_eq!(
            uneven,
            rows(&[&["x", "2", "3"], &["y", "5", "6"], &["7", "8", "9"]])
        );
    }

    #[test]
    fn a_paste_follows_the_rows_it_is_given_rather_than_file_order() {
        let mut table = table();
        let mut edits = TableEdits::default();
        let values = block(&[&["a"], &["b"]]);
        paste_block(&mut edits, &mut table, &[2, 0], 1, 0..1, &values).unwrap();
        assert_eq!(table.get(2, 0), Some("a"));
        assert_eq!(table.get(0, 0), Some("b"));
    }

    #[test]
    fn clearing_and_filling_touch_only_the_rectangle() {
        let mut table = table();
        let mut edits = TableEdits::default();

        assert_eq!(
            clear_block(&mut edits, &mut table, &[0, 1], 0..1).unwrap(),
            2
        );
        assert_eq!(
            table,
            rows(&[&["", "2", "3"], &["", "5", "6"], &["7", "8", "9"]])
        );
        edits.undo(&mut table);

        assert_eq!(
            fill_down(&mut edits, &mut table, 0, &[1, 2], 1..3).unwrap(),
            4
        );
        assert_eq!(
            table,
            rows(&[&["1", "2", "3"], &["4", "2", "3"], &["7", "2", "3"]])
        );
        edits.undo(&mut table);

        fill_right(&mut edits, &mut table, &[0, 2], 0, 1..3).unwrap();
        assert_eq!(
            table,
            rows(&[&["1", "1", "1"], &["4", "5", "6"], &["7", "7", "7"]])
        );
    }
}
