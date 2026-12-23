//! The column headers: renaming one, and dragging its edge to resize it.

use gpui::{CursorStyle, Entity, Subscription};

use super::selection::Selection;
use super::*;
use crate::text_field::{TextField, TextFieldEvent};

/// The narrowest a column can be dragged. Narrower than a measured column may
/// be, because this one was asked for.
const MIN_DRAGGED_WIDTH: f32 = 28.0;

/// How wide the strip that catches a resize drag is, in pixels.
const RESIZE_HANDLE: f32 = 7.0;

/// A header being renamed. The name stays a draft until it is committed, so
/// Escape has nothing to undo.
pub(super) struct HeaderEdit {
    pub column: usize,
    pub field: Entity<TextField>,
    before: String,
    _events: Subscription,
}

/// A column edge being dragged.
#[derive(Clone, Copy)]
pub(super) struct Resize {
    column: usize,
    /// Where the pointer went down and how wide the column was then. Working
    /// from the start of the drag keeps the edge under the pointer after it has
    /// been past the minimum and back.
    start_x: Pixels,
    start_width: f32,
}

impl CsvGrid {
    /// Open the name of `column` for editing.
    pub(super) fn start_renaming(
        &mut self,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let Some(name) = self.document.table.header(column) else {
            return;
        };
        let field = cx.new(|cx| TextField::new(name, "", "header-field", cx));
        // Read back rather than kept from the table: the field normalises line
        // breaks, and that alone must not count as a rename.
        let before = field.read(cx).text().to_string();
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            TextFieldEvent::Submit | TextFieldEvent::SubmitBackwards | TextFieldEvent::Leave => {
                this.commit_header(cx);
                this.focus(window);
            }
            TextFieldEvent::Cancel => {
                this.header_edit = None;
                this.focus(window);
                cx.notify();
            }
            // The tab shows whether there is unsaved work, and a draft is.
            TextFieldEvent::Changed => cx.notify(),
        });
        field.update(cx, |field, cx| field.focus(window, cx));
        self.header_edit = Some(HeaderEdit {
            column,
            field,
            before,
            _events: events,
        });
        self.selection = Selection::column(column);
        self.notice = None;
        self.save_error = None;
        self.reveal_column(column);
        cx.notify();
    }

    /// Close an open rename, keeping the new name.
    pub(super) fn commit_header(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.header_edit.take() else {
            return;
        };
        // The field is about to disappear with the keyboard focus still in it,
        // and not every caller has a window to move the focus with.
        self.refocus = true;
        let name = edit.field.read(cx).text().to_string();
        if name != edit.before
            && self
                .edits
                .set_header(&mut self.document.table, edit.column, &name)
                .is_ok()
        {
            self.measure_again(edit.column, cx);
            self.save_error = None;
        }
        cx.notify();
    }

    /// Whether an open rename holds a name that is not in the table yet.
    pub(super) fn has_header_draft(&self, cx: &App) -> bool {
        self.header_edit
            .as_ref()
            .is_some_and(|edit| edit.field.read(cx).text() != edit.before)
    }

    /// A click sorts by the column and a double click renames it.
    ///
    /// The first click of a double click has already sorted by the time the
    /// second arrives, so the sort it replaced is put back.
    pub(super) fn click_header(
        &mut self,
        column: usize,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match click_count {
            0 | 1 => {
                let before = self.view.sort();
                self.toggle_sort(column, cx);
                self.sort_before_click = before;
            }
            2 => {
                let before = self.sort_before_click;
                self.view.set_sort(&self.document.table, before);
                self.start_renaming(column, window, cx);
            }
            _ => {}
        }
    }

    /// Fit one column to its contents, unless its width was set by hand.
    pub(super) fn measure_again(&mut self, column: usize, cx: &App) {
        let dragged = self.dragged_widths.get(column).copied().flatten();
        if let Some(width) = self.column_widths.get_mut(column) {
            *width = dragged
                .unwrap_or_else(|| measure_column(&self.document.table, column, cx.text_system()));
        }
    }

    /// The strip along a column's right edge that resizes it.
    pub(super) fn resize_handle(
        &self,
        strip: &'static str,
        column: usize,
        cx: &Context<Self>,
    ) -> Div {
        let active = self.resize.is_some_and(|resize| resize.column == column);
        div()
            .debug_selector(move || format!("resize-{strip}-{column}"))
            .absolute()
            .top(px(0.0))
            .bottom(px(0.0))
            .right(px(0.0))
            .w(px(RESIZE_HANDLE))
            .cursor(CursorStyle::ResizeLeftRight)
            .border_r_1()
            .border_color(if active {
                theme::accent()
            } else {
                theme::border()
            })
            .hover(|el| el.border_color(theme::accent()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The header underneath would sort or mark the column.
                    cx.stop_propagation();
                    this.focus(window);
                    if event.click_count == 2 {
                        this.fit_column(column, cx);
                    } else {
                        this.start_resizing(column, event.position.x, cx);
                    }
                }),
            )
    }

    fn start_resizing(&mut self, column: usize, x: Pixels, cx: &mut Context<Self>) {
        if let Some(&width) = self.column_widths.get(column) {
            self.resize = Some(Resize {
                column,
                start_x: x,
                start_width: width,
            });
            cx.notify();
        }
    }

    /// Follow the pointer. The whole grid listens, because a drag leaves the
    /// handle almost at once.
    pub(super) fn drag_resize(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(resize) = self.resize else {
            return;
        };
        if !event.dragging() {
            self.resize = None;
            cx.notify();
            return;
        }
        let moved = f32::from(event.position.x - resize.start_x);
        let width = (resize.start_width + moved).max(MIN_DRAGGED_WIDTH);
        if let (Some(shown), Some(dragged)) = (
            self.column_widths.get_mut(resize.column),
            self.dragged_widths.get_mut(resize.column),
        ) {
            *shown = width;
            *dragged = Some(width);
            cx.notify();
        }
    }

    /// Forget a dragged width and go back to fitting the contents.
    fn fit_column(&mut self, column: usize, cx: &mut Context<Self>) {
        self.resize = None;
        if let Some(dragged) = self.dragged_widths.get_mut(column) {
            *dragged = None;
        }
        self.measure_again(column, cx);
        cx.notify();
    }
}
