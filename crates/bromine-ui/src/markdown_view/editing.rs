//! Every way the Markdown view changes its document.
//!
//! What a key does to the source is decided in core. This module picks the
//! command, applies it, and keeps what the view remembers about the text, such
//! as which line breaks were typed, pointing at the right places.

use std::ops::Range;

use bromine_core::{
    Alignment, CellPosition, EditKind, InlineFormat, LineFormat, SourceEdit, UndoOutcome,
    is_address,
};
use gpui::{ClipboardItem, Context};

use super::MarkdownView;
use crate::editor;

/// How much one press of Backspace or Delete takes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Extent {
    Character,
    Word,
    Line,
}

impl MarkdownView {
    /// Finish an edit: put the caret where it belongs and draw the new page.
    pub(super) fn edited(&mut self, anchor: usize, caret: usize, cx: &mut Context<Self>) {
        let end = self.document.text().len();
        self.editor.marked = None;
        self.editor.move_to(caret.min(end));
        self.editor.anchor = anchor.min(end);
        self.typed = true;
        self.follow_caret = true;
        self.refresh_active();
        self.settle();
        cx.notify();
    }

    /// Move the remembered line breaks along with an edit that put `inserted`
    /// in place of `removed`.
    ///
    /// Once an edit adds or removes a line, the breaks around the caret's line
    /// are remembered too. Otherwise the line being written would run into the
    /// next one as soon as it had a letter on it.
    fn track_breaks(&mut self, removed: Range<usize>, had_breaks: bool, inserted: &str) {
        self.breaks
            .retain(|at| *at < removed.start || *at >= removed.end);
        for at in &mut self.breaks {
            if *at >= removed.end {
                *at = *at - removed.len() + inserted.len();
            }
        }
        let new = inserted.match_indices('\n');
        self.breaks.extend(new.map(|(at, _)| removed.start + at));
        self.breaks_moved = had_breaks || inserted.contains('\n');
    }

    /// Apply one of the document's own edits. Returns whether there was one.
    pub(super) fn perform(&mut self, edit: Option<SourceEdit>, cx: &mut Context<Self>) -> bool {
        let Some(edit) = edit.filter(|_| self.read_only.is_none()) else {
            return false;
        };
        let had_breaks = self.document.source()[edit.range.clone()].contains('\n');
        self.document.apply(&edit, self.editor.caret);
        self.track_breaks(edit.range, had_breaks, &edit.text);
        self.edited(edit.anchor, edit.caret, cx);
        true
    }

    /// Replace some text, keeping a table cell's pipes out of reach.
    ///
    /// A cell's source range excludes its pipes and padding, so a selection that
    /// starts in one cell and ends in another is clamped to the cell the caret
    /// is in. That is the only place an edit can safely land.
    pub(super) fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) {
        if self.read_only.is_some() {
            return;
        }
        let length = self.document.text().len();
        let start = range.start.min(length);
        let range = start..range.end.clamp(start, length);
        let before = self.editor.caret;

        if let Some((position, cell)) = self.current_cell() {
            let start = range.start.clamp(cell.start, cell.end);
            let end = range.end.clamp(start, cell.end);
            let within = start - cell.start..end - cell.start;
            if let Some(edit) = self
                .document
                .replace_cell(position, within, text, before, kind)
            {
                self.breaks.clear();
                self.edited(edit.caret, edit.caret, cx);
            }
            return;
        }

        let had_breaks = self.document.source()[range.clone()].contains('\n');
        let after = range.start + text.len();
        let caret = self
            .document
            .replace(range.clone(), text, before, after, kind);
        self.track_breaks(range, had_breaks, text);
        self.edited(caret, caret, cx);
    }

    /// Put in text that has just been typed, or been settled on by an input
    /// method.
    pub(super) fn type_text(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        if range.is_none() && self.editor.marked.is_none() && self.cell.is_none() {
            let edit = self.document.typed(&self.editor.selection(), text);
            if self.perform(edit, cx) {
                return;
            }
        }
        let range = range
            .or_else(|| self.editor.marked.clone())
            .unwrap_or_else(|| self.editor.selection());
        self.replace(range, text, EditKind::Typing, cx);
    }

    pub(super) fn erase(&mut self, forward: bool, extent: Extent, cx: &mut Context<Self>) {
        if self.read_only.is_some() {
            return;
        }
        let kind = if forward {
            EditKind::Delete
        } else {
            EditKind::Backspace
        };
        let selection = self.editor.selection();
        if !selection.is_empty() {
            self.replace(selection, "", kind, cx);
            return;
        }

        let caret = self.editor.caret;
        match extent {
            Extent::Word => {
                let edit = self.document.delete_word(caret, forward);
                if self.perform(edit, cx) {
                    return;
                }
            }
            Extent::Line => {
                let line = self.line_around(caret);
                let range = if forward {
                    caret..line.end.max(caret)
                } else {
                    line.start.min(caret)..caret
                };
                if !range.is_empty() {
                    self.replace(range, "", EditKind::Other, cx);
                    return;
                }
            }
            Extent::Character => {}
        }

        if self.cell.is_none() {
            let edit = if forward {
                self.document.delete_forward(caret)
            } else {
                self.document.delete_backward(caret)
            };
            if self.perform(edit, cx) {
                return;
            }
        }
        let source = self.document.source();
        let range = if forward {
            caret..editor::grapheme_after(source, caret)
        } else {
            editor::grapheme_before(source, caret)..caret
        };
        let range = match self.current_cell() {
            Some((_, cell)) => {
                range.start.clamp(cell.start, cell.end)..range.end.clamp(cell.start, cell.end)
            }
            None => range,
        };
        if !range.is_empty() {
            self.replace(range, "", kind, cx);
        }
    }

    pub(super) fn enter(&mut self, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            self.next_table_row(cx);
            return;
        }
        let edit = self.document.newline(&self.editor.selection());
        self.perform(Some(edit), cx);
    }

    pub(super) fn line_break(&mut self, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            return;
        }
        let edit = self.document.line_break(&self.editor.selection());
        self.perform(Some(edit), cx);
    }

    pub(super) fn indent(&mut self, outdent: bool, cx: &mut Context<Self>) {
        if self.cell.is_some() {
            self.navigate_cell(outdent, cx);
            return;
        }
        let edit = self.document.shift(&self.editor.selection(), outdent);
        self.perform(edit, cx);
    }

    pub(super) fn format_words(&mut self, format: InlineFormat, cx: &mut Context<Self>) {
        let selection = self.selection_in_cell();
        let edit = self.document.toggle_inline(&selection, format);
        self.perform(edit, cx);
    }

    pub(super) fn format_lines(&mut self, format: LineFormat, cx: &mut Context<Self>) {
        if self.cell.is_none() {
            let edit = (self.document).toggle_line(&self.editor.selection(), format);
            self.perform(edit, cx);
        }
    }

    pub(super) fn insert_link(&mut self, cx: &mut Context<Self>) {
        let edit = self.document.link(&self.selection_in_cell(), None);
        self.perform(edit, cx);
    }

    pub(super) fn insert_rule(&mut self, cx: &mut Context<Self>) {
        let edit = self.document.insert_rule(self.editor.caret);
        self.perform(edit, cx);
    }

    pub(super) fn insert_table(&mut self, cx: &mut Context<Self>) {
        let edit = self.document.insert_table(self.editor.caret);
        self.perform(edit, cx);
    }

    pub(super) fn move_lines(&mut self, down: bool, cx: &mut Context<Self>) {
        let edit = self.document.move_lines(&self.editor.selection(), down);
        self.perform(edit, cx);
    }

    /// The selection, as much of it as is in the table cell being edited.
    fn selection_in_cell(&self) -> Range<usize> {
        let selection = self.editor.selection();
        match self.current_cell() {
            Some((_, cell)) => {
                let start = selection.start.clamp(cell.start, cell.end);
                start..selection.end.clamp(start, cell.end)
            }
            None => selection,
        }
    }

    pub(super) fn copy(&self, cx: &mut Context<Self>) {
        if self.editor.has_selection() {
            let text = self.document.text().slice(self.editor.selection());
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
        }
    }

    pub(super) fn cut(&mut self, cx: &mut Context<Self>) {
        if self.read_only.is_none() && self.editor.has_selection() {
            self.copy(cx);
            self.replace(self.editor.selection(), "", EditKind::Other, cx);
        }
    }

    pub(super) fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        // An address pasted over some words is where they should lead.
        let address = text.trim();
        if self.editor.has_selection() && is_address(address) {
            let selection = self.selection_in_cell();
            let words = &self.document.source()[selection.clone()];
            if !is_address(words.trim()) {
                let edit = self.document.link(&selection, Some(address));
                if self.perform(edit, cx) {
                    return;
                }
            }
        }
        self.replace(self.editor.selection(), &text, EditKind::Other, cx);
    }

    pub(super) fn step_history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only.is_some() {
            return;
        }
        let before = self.document.text().len();
        let outcome = if redo {
            self.document.redo()
        } else {
            self.document.undo()
        };
        let Some(UndoOutcome { caret, range }) = outcome else {
            return;
        };
        let replaced = (before + range.len()).saturating_sub(self.document.text().len());
        let text = self.document.source()[range.clone()].to_string();
        self.track_breaks(range.start..range.start + replaced, false, &text);
        self.edited(caret, caret, cx);
    }

    /// Tick or untick a task. The caret stays where it is, because a checkbox
    /// is a control rather than text.
    pub(crate) fn toggle_tasks(&mut self, lines: Range<usize>, cx: &mut Context<Self>) {
        let Some((range, text)) = self.document.tick(lines) else {
            return;
        };
        if self.read_only.is_some() {
            return;
        }
        let caret = self.editor.caret;
        self.document.break_undo_group();
        self.document
            .replace(range, &text, caret, caret, EditKind::Other);
        self.settle();
        cx.notify();
    }

    pub(super) fn current_cell(&self) -> Option<(CellPosition, Range<usize>)> {
        let position = self.cell?;
        Some((position, self.cell_source(position)?))
    }

    /// The source a table cell shows.
    pub(crate) fn cell_source(&self, position: CellPosition) -> Option<Range<usize>> {
        let table = self.document.tables().get(position.table)?;
        let cell = table.cell(position.row, position.column)?;
        Some(if self.cell == Some(position) {
            cell.text_around(self.editor.caret)
        } else {
            cell.source.clone()
        })
    }

    /// Put the caret at the end of a cell.
    fn go_to_cell(&mut self, position: CellPosition, cx: &mut Context<Self>) {
        let table = self.document.tables().get(position.table);
        let Some(cell) = table.and_then(|table| table.cell(position.row, position.column)) else {
            return;
        };
        self.editor.move_to(cell.source.end);
        self.moved(cx);
    }

    /// Go to the next cell or the one before. Going past the last one adds a
    /// row, so that a table can be filled in without leaving the keyboard.
    fn navigate_cell(&mut self, back: bool, cx: &mut Context<Self>) {
        let Some(position) = self.cell else {
            return;
        };
        let Some(table) = self.document.tables().get(position.table) else {
            return;
        };
        let columns = table.column_count().max(1);
        let rows = table.row_count();
        let current = position.row * columns + position.column;
        let target = if back {
            current.saturating_sub(1)
        } else {
            current + 1
        };
        let target = CellPosition {
            table: position.table,
            row: target / columns,
            column: target % columns,
        };
        if target.row >= rows {
            let added = self.document.add_table_row(position.table, rows - 1);
            if added.is_none() {
                return;
            }
            self.after_table_edit(target, cx);
        }
        self.go_to_cell(target, cx);
    }

    /// Return goes down a column, and out of the table at the bottom.
    fn next_table_row(&mut self, cx: &mut Context<Self>) {
        let Some(position) = self.cell else {
            return;
        };
        let Some(table) = self.document.tables().get(position.table) else {
            return;
        };
        if position.row + 1 < table.row_count() {
            let below = CellPosition {
                row: position.row + 1,
                ..position
            };
            self.go_to_cell(below, cx);
            return;
        }
        let last = table.lines.end - 1;
        let end = self.document.rows()[last].source.end;
        let edit = SourceEdit {
            range: end..end,
            text: "\n\n".into(),
            anchor: end + 2,
            caret: end + 2,
        };
        self.perform(Some(edit), cx);
    }

    /// Add a row next to the caret's, and go to it. Nothing goes above the
    /// header.
    pub(crate) fn table_add_row(&mut self, below: bool, cx: &mut Context<Self>) {
        let Some(mut cell) = self.cell else {
            return;
        };
        cell.row = if below { cell.row + 1 } else { cell.row.max(1) };
        if self
            .document
            .add_table_row(cell.table, cell.row - 1)
            .is_some()
        {
            self.after_table_edit(cell, cx);
        }
    }

    pub(crate) fn table_remove_row(&mut self, cx: &mut Context<Self>) {
        let Some(cell) = self.cell.filter(|cell| cell.row > 0) else {
            return;
        };
        if self
            .document
            .remove_table_row(cell.table, cell.row - 1)
            .is_some()
        {
            self.after_table_edit(cell, cx);
        }
    }

    /// Add a column next to the caret's, and go to it.
    pub(crate) fn table_add_column(&mut self, after: bool, cx: &mut Context<Self>) {
        let Some(mut cell) = self.cell else {
            return;
        };
        cell.column += usize::from(after);
        if self
            .document
            .add_table_column(cell.table, cell.column)
            .is_some()
        {
            self.after_table_edit(cell, cx);
        }
    }

    pub(crate) fn table_remove_column(&mut self, cx: &mut Context<Self>) {
        let Some(cell) = self.cell else {
            return;
        };
        if self
            .document
            .remove_table_column(cell.table, cell.column)
            .is_some()
        {
            self.after_table_edit(cell, cx);
        }
    }

    pub(crate) fn table_align(&mut self, alignment: Alignment, cx: &mut Context<Self>) {
        let Some(cell) = self.cell else {
            return;
        };
        if self
            .document
            .set_table_alignment(cell.table, cell.column, alignment)
            .is_some()
        {
            self.after_table_edit(cell, cx);
        }
    }

    /// Put the caret in a cell of the table that was just written anew, or in
    /// the nearest one that is left.
    fn after_table_edit(&mut self, cell: CellPosition, cx: &mut Context<Self>) {
        self.breaks.clear();
        let caret = self.document.tables().get(cell.table).and_then(|table| {
            let row = cell.row.min(table.row_count().saturating_sub(1));
            let column = cell.column.min(table.column_count().saturating_sub(1));
            Some(table.cell(row, column)?.source.start)
        });
        let caret = caret.unwrap_or(self.editor.caret);
        self.edited(caret, caret, cx);
    }
}
