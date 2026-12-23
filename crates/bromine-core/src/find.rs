//! Find and replace over the cells of a table.
//!
//! Every search takes a [`RowView`], because what the user can find is what the
//! user can see: a replace-all must not touch rows the filter is hiding.

use std::ops::Range;

use crate::{CoreError, RowView, Table, TableEdits};

/// Text to look for, prepared once so a search over a large file stays cheap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needle {
    text: String,
    /// The lowercase characters, used only when case is ignored.
    folded: Vec<char>,
    match_case: bool,
}

impl Needle {
    /// `None` for empty text, which would match everywhere and mean nothing.
    pub fn new(text: &str, match_case: bool) -> Option<Self> {
        (!text.is_empty()).then(|| Self {
            text: text.to_string(),
            folded: text.chars().flat_map(char::to_lowercase).collect(),
            match_case,
        })
    }

    /// Whether `value` contains the text.
    pub fn is_in(&self, value: &str) -> bool {
        self.find(value, 0).is_some()
    }

    /// `value` with every match replaced, or `None` when there is no match.
    pub fn replace(&self, value: &str, replacement: &str) -> Option<String> {
        let mut result = String::new();
        let mut copied = 0;
        while let Some(range) = self.find(value, copied) {
            result.push_str(&value[copied..range.start]);
            result.push_str(replacement);
            copied = range.end;
        }
        if copied == 0 {
            return None;
        }
        result.push_str(&value[copied..]);
        Some(result)
    }

    /// The first match at or after the byte offset `from`.
    fn find(&self, value: &str, from: usize) -> Option<Range<usize>> {
        let rest = &value[from..];
        let length = self.text.len();
        if self.match_case {
            let start = from + rest.find(&self.text)?;
            return Some(start..start + length);
        }
        if self.text.is_ascii() {
            // ASCII bytes never occur inside a longer UTF-8 character, so a
            // match on bytes is always a match on whole characters.
            let start = from
                + rest
                    .as_bytes()
                    .windows(length)
                    .position(|window| window.eq_ignore_ascii_case(self.text.as_bytes()))?;
            return Some(start..start + length);
        }
        // Lowercasing can change how many bytes a character takes, so offsets
        // have to come from the original text rather than a lowercase copy.
        rest.char_indices().find_map(|(offset, _)| {
            let start = from + offset;
            self.folded_match(&value[start..])
                .map(|length| start..start + length)
        })
    }

    /// The byte length of a case-insensitive match at the start of `value`.
    fn folded_match(&self, value: &str) -> Option<usize> {
        let mut wanted = self.folded.iter();
        for (offset, ch) in value.char_indices() {
            if wanted.as_slice().is_empty() {
                return Some(offset);
            }
            for lower in ch.to_lowercase() {
                if wanted.next() != Some(&lower) {
                    return None;
                }
            }
        }
        wanted.as_slice().is_empty().then_some(value.len())
    }
}

/// How many visible cells contain the text.
pub fn count_matches(table: &Table, view: &RowView, needle: &Needle) -> usize {
    view.indices()
        .iter()
        .filter_map(|&row| table.row(row))
        .flatten()
        .filter(|value| needle.is_in(value))
        .count()
}

/// The next matching cell in reading order, as a view position and a column.
///
/// The search starts after `from` and wraps around, reaching `from` itself last,
/// so a single match is still found when it is the cell already marked.
pub fn find_next(
    table: &Table,
    view: &RowView,
    needle: &Needle,
    from: Option<(usize, usize)>,
    backwards: bool,
) -> Option<(usize, usize)> {
    let columns = table.column_count();
    let total = view.len() * columns;
    if total == 0 {
        return None;
    }
    let start = match from {
        Some((position, column)) => (position * columns + column).min(total - 1),
        None if backwards => 0,
        None => total - 1,
    };
    (1..=total)
        .map(|step| {
            let step = if backwards { total - step } else { step };
            let cell = (start + step) % total;
            (cell / columns, cell % columns)
        })
        .find(|&(position, column)| {
            view.table_row(position)
                .and_then(|row| table.get(row, column))
                .is_some_and(|value| needle.is_in(value))
        })
}

/// Replace every match in the visible cells as one undo step.
///
/// Returns how many cells changed.
pub fn replace_all(
    edits: &mut TableEdits,
    table: &mut Table,
    view: &RowView,
    needle: &Needle,
    replacement: &str,
) -> Result<usize, CoreError> {
    let mut cells = Vec::new();
    for &row in view.indices() {
        for (column, value) in table.row(row).unwrap_or_default().iter().enumerate() {
            if let Some(value) = needle.replace(value, replacement) {
                cells.push((row, column, value));
            }
        }
    }
    edits.set_cells(table, cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table::new(
            vec!["name".into(), "city".into()],
            [["Ada", "London"], ["Alan", "Wilmslow"], ["Grace", "london"]]
                .map(|row| row.map(String::from).to_vec())
                .to_vec(),
        )
    }

    fn needle(text: &str) -> Needle {
        Needle::new(text, false).expect("the text is not empty")
    }

    #[test]
    fn replacing_respects_the_case_option() {
        assert_eq!(needle("a").replace("Aba", "x").as_deref(), Some("xbx"));
        let exact = Needle::new("a", true).unwrap();
        assert_eq!(exact.replace("Aba", "x").as_deref(), Some("Abx"));
        assert_eq!(exact.replace("B", "x"), None);
        assert_eq!(Needle::new("", false), None);
    }

    #[test]
    fn a_replacement_that_contains_the_text_is_not_searched_again() {
        assert_eq!(needle("a").replace("aa", "aa").as_deref(), Some("aaaa"));
        assert_eq!(needle("aa").replace("aaa", "b").as_deref(), Some("ba"));
    }

    #[test]
    fn matching_keeps_whole_characters_outside_ascii() {
        assert_eq!(needle("É").replace("caféS", "e").as_deref(), Some("cafeS"));
        // This capital lowercases to two characters and three bytes.
        assert_eq!(needle("é").replace("İé!", "e").as_deref(), Some("İe!"));
        assert_eq!(needle("s").replace("éSé", "z").as_deref(), Some("ézé"));
    }

    #[test]
    fn find_next_walks_both_ways_and_wraps() {
        let table = table();
        let view = RowView::new(&table);
        let london = needle("london");
        let next = |from, backwards| find_next(&table, &view, &london, from, backwards);

        assert_eq!(next(None, false), Some((0, 1)));
        assert_eq!(next(Some((0, 1)), false), Some((2, 1)));
        assert_eq!(next(Some((2, 1)), false), Some((0, 1)));
        assert_eq!(next(Some((0, 1)), true), Some((2, 1)));
        assert_eq!(next(None, true), Some((2, 1)));

        let once = needle("wilm");
        assert_eq!(
            find_next(&table, &view, &once, Some((1, 1)), false),
            Some((1, 1))
        );
        assert_eq!(find_next(&table, &view, &needle("zzz"), None, false), None);
        assert_eq!(count_matches(&table, &view, &london), 2);
    }

    #[test]
    fn replace_all_leaves_filtered_rows_alone_and_undoes_in_one_step() {
        let mut table = table();
        let mut edits = TableEdits::default();
        let mut view = RowView::new(&table);
        view.set_query(&table, "grace");

        let changed = replace_all(&mut edits, &mut table, &view, &needle("london"), "NYC");
        assert_eq!(changed.unwrap(), 1);
        assert_eq!(table.get(0, 1), Some("London"));
        assert_eq!(table.get(2, 1), Some("NYC"));

        edits.undo(&mut table);
        assert_eq!(table, self::table());
    }
}
