//! Edits that act on the whole mark: the clipboard, clearing, filling, and
//! adding, removing, moving, and duplicating rows and columns.
//!
//! The changes themselves are in `bromine-core`. What is here is which cells the
//! mark means and where the mark goes afterwards.

use bromine_core::{clear_block, copy_block, fill_down, fill_right, parse_block, paste_block};

use super::selection::Selection;
use super::*;

impl CsvGrid {
    /// Say something in the status strip without changing anything.
    pub(super) fn tell(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(message.into());
        cx.notify();
    }

    /// The mark as text, or `None` when nothing is marked.
    fn selection_text(&self) -> Option<String> {
        let rows = self.marked_rows();
        let columns = self.marked_columns();
        (!rows.is_empty() && !columns.is_empty())
            .then(|| copy_block(&self.document.table, &rows, columns))
    }

    /// Copy the marked cells as tab-separated text, which is what a spreadsheet
    /// or another editor pastes back into shape. Returns whether it did.
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selection_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    pub(super) fn cut_selection(&mut self, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.clear_selection(cx);
        }
    }

    /// Empty the marked cells. The rows and columns themselves stay.
    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        let (rows, columns) = (self.marked_rows(), self.marked_columns());
        let result = clear_block(
            &mut self.edits,
            &mut self.document.table,
            &rows,
            columns.clone(),
        );
        self.after_bulk_edit(result, &rows, columns, cx);
    }

    /// Paste the clipboard over the mark, growing the table when it runs off the
    /// edge, or into the filter when nothing is marked.
    pub(super) fn paste_block(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let block = parse_block(&text);
        if block.is_empty() {
            return;
        }
        if self.selection.is_none() {
            match block.as_slice() {
                // One value, which is all a filter can match. Copying a line
                // often brings its line break along, and reading the block has
                // already dropped it.
                [row] if row.len() == 1 => {
                    self.notice = None;
                    self.append_to_query(&row[0], cx);
                }
                // A block was meant for the table, and as a filter it would
                // only hide every row.
                _ => self.tell("mark a cell to paste more than one value", cx),
            }
            return;
        }

        let positions = self.marked_positions();
        let rows = self.view.indices()[positions.start..].to_vec();
        let columns = self.marked_columns();
        let result = paste_block(
            &mut self.edits,
            &mut self.document.table,
            &rows,
            positions.len(),
            columns,
            &block,
        );
        match result {
            Ok(pasted) => {
                self.after_structure_change(cx);
                self.mark_written(&pasted.rows, pasted.columns);
            }
            Err(error) => self.tell(error.to_string(), cx),
        }
    }

    /// Copy the top marked row down over the rest of the mark. With one row
    /// marked, the row above it is what gets copied.
    pub(super) fn fill_down(&mut self, cx: &mut Context<Self>) {
        let positions = self.marked_positions();
        let source = match positions.len() {
            0 => return,
            1 if positions.start == 0 => return,
            1 => positions.start - 1,
            _ => positions.start,
        };
        let Some(source) = self.view.table_row(source) else {
            return;
        };
        let (rows, columns) = (self.marked_rows(), self.marked_columns());
        let result = fill_down(
            &mut self.edits,
            &mut self.document.table,
            source,
            &rows,
            columns.clone(),
        );
        self.after_bulk_edit(result, &rows, columns, cx);
    }

    /// Copy the leftmost marked column across the rest of the mark. With one
    /// column marked, the column to its left is what gets copied.
    pub(super) fn fill_right(&mut self, cx: &mut Context<Self>) {
        let columns = self.marked_columns();
        let source = match columns.len() {
            0 => return,
            1 if columns.start == 0 => return,
            1 => columns.start - 1,
            _ => columns.start,
        };
        let rows = self.marked_rows();
        let result = fill_right(
            &mut self.edits,
            &mut self.document.table,
            &rows,
            source,
            columns.clone(),
        );
        self.after_bulk_edit(result, &rows, columns, cx);
    }

    /// Redraw after many cells changed, and keep the mark on them.
    fn after_bulk_edit(
        &mut self,
        result: Result<usize, CoreError>,
        rows: &[usize],
        columns: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(0) => {}
            Ok(_) => {
                let before = self.selection;
                self.after_structure_change(cx);
                // A marked row or column is still that row or column unless the
                // edit re-sorted or hid something.
                let same_rows = self
                    .view
                    .indices()
                    .get(before.positions(self.view.len()))
                    .is_some_and(|shown| shown == rows);
                if same_rows {
                    self.selection = before;
                } else {
                    self.mark_written(rows, columns);
                }
            }
            Err(error) => self.tell(error.to_string(), cx),
        }
    }

    /// Insert an empty row below the mark, or at the end of the file.
    pub(super) fn insert_row(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        // Below in the file, not on screen: a sorted view's next row can be
        // anywhere in the file, and "after this row" is the part that is kept.
        let index = match self.selection {
            Selection::Cells { .. } | Selection::Rows { .. } => self.marked_rows().last().copied(),
            _ => None,
        }
        .map_or(self.total_row_count(), |row| row + 1);
        self.insert_blank_row(index, cx);
    }

    /// Insert an empty row above the mark, or at the top of the file.
    pub(super) fn insert_row_above(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let index = match self.selection {
            Selection::Cells { .. } | Selection::Rows { .. } => self.marked_rows().first().copied(),
            _ => None,
        }
        .unwrap_or(0);
        self.insert_blank_row(index, cx);
    }

    fn insert_blank_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = self.edits.insert_row(&mut self.document.table, index);
        self.after_structure_change(cx);
        match self.view.position_of(index) {
            Some(position) => {
                self.selection = Selection::row(position);
                self.reveal(position, 0);
            }
            None => self.tell("the filter is hiding the new row", cx),
        }
    }

    /// Remove every marked row.
    pub(super) fn delete_row(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        // A marked column covers every row, and that is not a request to empty
        // the file.
        if matches!(self.selection, Selection::Columns { .. }) {
            return;
        }
        let rows = self.marked_rows();
        if rows.is_empty() {
            return;
        }
        let first = self.marked_positions().start;
        if self
            .edits
            .remove_rows(&mut self.document.table, rows)
            .is_ok()
        {
            self.after_structure_change(cx);
            // Whatever moved up into the gap is marked, so the keyboard keeps
            // its place.
            if let Some(last) = self.view.len().checked_sub(1) {
                self.selection = Selection::row(first.min(last));
            }
        }
    }

    /// Insert an empty column right of the mark, or at the right edge.
    pub(super) fn insert_column(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let index = match self.selection {
            Selection::Cells { .. } | Selection::Columns { .. } => self.marked_columns().end,
            _ => self.column_count(),
        };
        self.insert_blank_column(index, cx);
    }

    /// Insert an empty column left of the mark, or at the left edge.
    pub(super) fn insert_column_left(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        self.insert_blank_column(self.marked_columns().start, cx);
    }

    fn insert_blank_column(&mut self, index: usize, cx: &mut Context<Self>) {
        let name = format!("column {}", index + 1);
        let index = self
            .edits
            .insert_column(&mut self.document.table, index, name);
        self.after_structure_change(cx);
        // Marked, so Enter goes straight to giving it a real name.
        self.selection = Selection::column(index);
        self.reveal_column(index);
    }

    /// Remove every marked column.
    pub(super) fn delete_column(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        if matches!(self.selection, Selection::Rows { .. }) {
            return;
        }
        let columns = self.marked_columns();
        if columns.is_empty() {
            return;
        }
        let first = columns.start;
        if self
            .edits
            .remove_columns(&mut self.document.table, columns)
            .is_ok()
        {
            self.after_structure_change(cx);
            if let Some(last) = self.column_count().checked_sub(1) {
                self.selection = Selection::column(first.min(last));
            }
        }
    }

    /// Remove the marked columns when columns are marked, and the marked rows
    /// otherwise.
    pub(super) fn delete_marked(&mut self, cx: &mut Context<Self>) {
        if matches!(self.selection, Selection::Columns { .. }) {
            self.delete_column(cx);
        } else {
            self.delete_row(cx);
        }
    }

    /// Copy the marked columns, or else the marked rows, to just after
    /// themselves, and mark the copy.
    pub(super) fn duplicate(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        if matches!(self.selection, Selection::Columns { .. }) {
            let columns = self.marked_columns();
            let result = self
                .edits
                .duplicate_columns(&mut self.document.table, columns.clone());
            if result.is_ok() {
                self.after_structure_change(cx);
                self.selection = Selection::Columns {
                    anchor: columns.end,
                    head: columns.end + columns.len() - 1,
                };
                self.reveal_column(columns.end);
            }
            return;
        }

        let rows = self.marked_rows();
        let Some(&last) = rows.iter().max() else {
            return;
        };
        let copies: Vec<Vec<String>> = rows
            .iter()
            .filter_map(|&row| self.document.table.row(row).map(<[String]>::to_vec))
            .collect();
        let count = copies.len();
        let start = self
            .edits
            .insert_rows(&mut self.document.table, last + 1, copies);
        self.after_structure_change(cx);
        let copied: Vec<usize> = (start..start + count).collect();
        self.mark_written(&copied, 0..self.column_count());
        // Whole rows were copied, so whole rows are marked.
        if let Selection::Cells { anchor, head } = self.selection {
            self.selection = Selection::Rows {
                anchor: anchor.position,
                head: head.position,
            };
            self.reveal(anchor.position, 0);
        }
    }

    /// Move the marked rows one place up (`-1`) or down (`1`).
    pub(super) fn move_rows(&mut self, by: isize, cx: &mut Context<Self>) {
        self.commit(cx);
        if self.selection.is_none() || matches!(self.selection, Selection::Columns { .. }) {
            return;
        }
        // The neighbour on screen is only the neighbour in the file while the
        // view is in file order, and moving past a hidden row would look like
        // nothing happened.
        if self.view.sort().is_some() || !self.query().trim().is_empty() {
            self.tell("clear the sort and the filter to move rows", cx);
            return;
        }
        let rows = self.marked_positions();
        let Some(to) = moved(&rows, by, self.view.len()) else {
            return;
        };
        if self
            .edits
            .move_rows(&mut self.document.table, rows.start, rows.len(), to)
            .is_ok()
        {
            let mark = shifted(self.selection, by, 0);
            self.after_structure_change(cx);
            self.selection = mark;
            self.reveal(if by < 0 { to } else { to + rows.len() - 1 }, 0);
        }
    }

    /// Move the marked columns one place left (`-1`) or right (`1`).
    pub(super) fn move_columns(&mut self, by: isize, cx: &mut Context<Self>) {
        self.commit(cx);
        if self.selection.is_none() || matches!(self.selection, Selection::Rows { .. }) {
            return;
        }
        let columns = self.marked_columns();
        let Some(to) = moved(&columns, by, self.column_count()) else {
            return;
        };
        if self
            .edits
            .move_columns(&mut self.document.table, columns.start, columns.len(), to)
            .is_ok()
        {
            let mark = shifted(self.selection, 0, by);
            self.after_structure_change(cx);
            self.selection = mark;
            self.reveal_column(if by < 0 { to } else { to + columns.len() - 1 });
        }
    }
}

/// Where a run starts after moving by one, or `None` at the edge.
fn moved(run: &Range<usize>, by: isize, count: usize) -> Option<usize> {
    let to = run.start.checked_add_signed(by)?;
    (!run.is_empty() && to + run.len() <= count).then_some(to)
}

/// The same mark, moved along with the cells it was on.
fn shifted(selection: Selection, rows: isize, columns: isize) -> Selection {
    let shift = |at: CellAt| CellAt {
        position: at.position.saturating_add_signed(rows),
        column: at.column.saturating_add_signed(columns),
    };
    match selection {
        Selection::None => Selection::None,
        Selection::Cells { anchor, head } => Selection::Cells {
            anchor: shift(anchor),
            head: shift(head),
        },
        Selection::Rows { anchor, head } => Selection::Rows {
            anchor: anchor.saturating_add_signed(rows),
            head: head.saturating_add_signed(rows),
        },
        Selection::Columns { anchor, head } => Selection::Columns {
            anchor: anchor.saturating_add_signed(columns),
            head: head.saturating_add_signed(columns),
        },
    }
}
