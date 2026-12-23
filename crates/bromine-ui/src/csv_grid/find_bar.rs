//! The find and replace bar.
//!
//! Filtering answers "which rows"; finding answers "which cell", and is what a
//! replacement needs. The two stack: find only looks at rows the filter shows.

use bromine_core::{Needle, count_matches, find_next, replace_all};
use gpui::{Entity, Subscription};

use super::selection::Selection;
use super::*;
use crate::text_field::{TextField, TextFieldEvent};

/// The open bar: both fields and what the search found.
pub(super) struct FindBar {
    pub find: Entity<TextField>,
    pub replace: Entity<TextField>,
    pub match_case: bool,
    /// How many visible cells match. Counted when the text, the view, or the
    /// table changes rather than on every frame.
    pub matches: usize,
    /// The prepared search text, or `None` while the field is empty.
    pub needle: Option<Needle>,
    _events: [Subscription; 2],
}

impl CsvGrid {
    /// Open the bar, or go back to its find field when it is already open.
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        if self.find.is_none() {
            let find = cx.new(|cx| TextField::new("", "find", "find-field", cx));
            let replace = cx.new(|cx| TextField::new("", "replace with", "replace-field", cx));
            let events = [
                cx.subscribe_in(&find, window, Self::on_find_event),
                cx.subscribe_in(&replace, window, Self::on_replace_event),
            ];
            self.find = Some(FindBar {
                find,
                replace,
                match_case: false,
                matches: 0,
                needle: None,
                _events: events,
            });
        }
        if let Some(bar) = &self.find {
            bar.find.update(cx, |field, cx| field.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus(window);
        cx.notify();
    }

    /// Whether the keyboard is in one of the bar's fields.
    pub(super) fn find_is_focused(&self, window: &Window, cx: &App) -> bool {
        self.find.as_ref().is_some_and(|bar| {
            bar.find.read(cx).is_focused(window) || bar.replace.read(cx).is_focused(window)
        })
    }

    fn on_find_event(
        &mut self,
        _: &Entity<TextField>,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Changed => {
                self.notice = None;
                self.refresh_matches(cx);
            }
            TextFieldEvent::Submit => self.find_step(false, cx),
            TextFieldEvent::SubmitBackwards => self.find_step(true, cx),
            TextFieldEvent::Leave => {
                if let Some(bar) = &self.find {
                    bar.replace.update(cx, |field, cx| field.focus(window, cx));
                }
            }
            TextFieldEvent::Cancel => self.close_find(window, cx),
        }
    }

    fn on_replace_event(
        &mut self,
        _: &Entity<TextField>,
        event: &TextFieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TextFieldEvent::Changed => {}
            TextFieldEvent::Submit => self.replace_one(cx),
            TextFieldEvent::SubmitBackwards => self.find_step(true, cx),
            TextFieldEvent::Leave => {
                if let Some(bar) = &self.find {
                    bar.find.update(cx, |field, cx| field.focus(window, cx));
                }
            }
            TextFieldEvent::Cancel => self.close_find(window, cx),
        }
    }

    /// Count the matches again. Cheap when the bar is closed.
    pub(super) fn refresh_matches(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = &mut self.find else {
            return;
        };
        bar.needle = Needle::new(bar.find.read(cx).text(), bar.match_case);
        bar.matches = bar.needle.as_ref().map_or(0, |needle| {
            count_matches(&self.document.table, &self.view, needle)
        });
        cx.notify();
    }

    fn toggle_match_case(&mut self, cx: &mut Context<Self>) {
        if let Some(bar) = &mut self.find {
            bar.match_case = !bar.match_case;
        }
        self.refresh_matches(cx);
    }

    /// Mark the next match, or the previous one, wrapping at the ends.
    pub(super) fn find_step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(needle) = self.find.as_ref().and_then(|bar| bar.needle.as_ref()) else {
            return;
        };
        let from = self
            .selection
            .anchor()
            // A marked row or column is not a cell already looked at, so the
            // search has to include the cell it starts from.
            .filter(|_| matches!(self.selection, Selection::Cells { .. }))
            .map(|at| (at.position, at.column));
        if let Some((position, column)) =
            find_next(&self.document.table, &self.view, needle, from, backwards)
        {
            self.selection = Selection::cell(position, column);
            self.reveal(position, column);
            cx.notify();
        }
    }

    /// Replace inside the marked cell when it matches, then go to the next one.
    ///
    /// The first press with nothing found yet only moves, so a value is never
    /// changed before the user has seen which one it is.
    fn replace_one(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(bar) = &self.find else {
            return;
        };
        let Some(needle) = bar.needle.as_ref() else {
            return;
        };
        let with = bar.replace.read(cx).text();
        let target = match self.selection {
            Selection::Cells { anchor, head } if anchor == head => self
                .view
                .table_row(anchor.position)
                .map(|row| (anchor, row)),
            _ => None,
        };
        if let Some((at, row)) = target
            && let Some(value) = self
                .document
                .table
                .get(row, at.column)
                .and_then(|value| needle.replace(value, with))
        {
            // The next match is looked up first: a replacement can move or hide
            // its own row, and the search has to carry on from where it was.
            let next = find_next(
                &self.document.table,
                &self.view,
                needle,
                Some((at.position, at.column)),
                false,
            )
            .and_then(|(position, column)| Some((self.view.table_row(position)?, column)));
            let cells = vec![(row, at.column, value)];
            match self.edits.set_cells(&mut self.document.table, cells) {
                Ok(0) => {}
                Ok(_) => self.after_structure_change(cx),
                Err(error) => return self.tell(error.to_string(), cx),
            }
            if let Some((position, column)) =
                next.and_then(|(row, column)| Some((self.view.position_of(row)?, column)))
            {
                self.selection = Selection::cell(position, column);
                self.reveal(position, column);
            }
            cx.notify();
            return;
        }
        self.find_step(false, cx);
    }

    fn replace_every(&mut self, cx: &mut Context<Self>) {
        self.commit(cx);
        let Some(bar) = &self.find else {
            return;
        };
        let Some(needle) = bar.needle.as_ref() else {
            return;
        };
        let with = bar.replace.read(cx).text();
        let result = replace_all(
            &mut self.edits,
            &mut self.document.table,
            &self.view,
            needle,
            with,
        );
        match result {
            Ok(count) => {
                if count > 0 {
                    self.after_structure_change(cx);
                }
                self.tell(format!("replaced in {count} cell{}", plural(count)), cx);
            }
            Err(error) => self.tell(error.to_string(), cx),
        }
    }

    /// The bar itself, drawn between the filter and the grid.
    pub(super) fn find_bar(&self, cx: &Context<Self>) -> Option<Div> {
        let bar = self.find.as_ref()?;
        let count = match (&bar.needle, bar.matches) {
            (None, _) => String::new(),
            (Some(_), 0) => "no matches".to_string(),
            (Some(_), 1) => "1 cell matches".to_string(),
            (Some(_), count) => format!("{count} cells match"),
        };
        let field = |field: &Entity<TextField>| {
            div()
                .w(px(180.0))
                .min_w(px(60.0))
                .px_2()
                .py_1()
                .border_1()
                .border_color(theme::border())
                .bg(theme::background())
                .child(field.clone())
        };

        Some(
            div()
                .debug_selector(|| "find-bar".to_string())
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .gap_1()
                .px_3()
                .py_1()
                .bg(theme::surface())
                .border_b_1()
                .border_color(theme::border())
                .child(field(&bar.find))
                .child(
                    self.edit_button("match-case", "Aa", Self::toggle_match_case, cx)
                        .when(!bar.match_case, |el| el.text_color(theme::text_muted())),
                )
                .child(self.edit_button(
                    "find-previous",
                    "\u{2191}",
                    |this, cx| this.find_step(true, cx),
                    cx,
                ))
                .child(self.edit_button(
                    "find-next",
                    "\u{2193}",
                    |this, cx| this.find_step(false, cx),
                    cx,
                ))
                .child(field(&bar.replace))
                .child(self.edit_button("replace-one", "replace", Self::replace_one, cx))
                .child(self.edit_button("replace-all", "replace all", Self::replace_every, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_xs()
                        .text_color(theme::text_muted())
                        .child(SharedString::from(count)),
                )
                .child(
                    div()
                        .id("close-find")
                        .debug_selector(|| "close-find".to_string())
                        .px_2()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(theme::accent())
                        .child("done")
                        .on_click(
                            cx.listener(|this, _event, window, cx| this.close_find(window, cx)),
                        ),
                ),
        )
    }
}
