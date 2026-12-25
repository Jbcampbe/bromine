//! The controls for the table the caret is in.
//!
//! The page draws the table itself, the same way whether it is being edited or
//! not. The delimiter row and the pipes never show: alignment is a property
//! edited here, not punctuation the reader should have to read. The controls
//! are in the status strip rather than over the table, so that going into a
//! table neither moves the text around it nor covers any.

use bromine_core::Alignment;
use gpui::{Context, Div, Stateful, div, prelude::*};

use crate::markdown_view::MarkdownView;
use crate::theme;

/// The controls, while the caret is in a table.
pub(crate) fn table_controls(view: &MarkdownView, cx: &Context<MarkdownView>) -> Option<Div> {
    let cell = view.cell?;
    let alignment = view
        .document
        .tables()
        .get(cell.table)?
        .alignments
        .get(cell.column)
        .copied()
        .unwrap_or(Alignment::None);

    let button = |id: &'static str, label: &'static str| -> Stateful<Div> {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .px_1p5()
            .rounded_sm()
            .cursor_pointer()
            .text_xs()
            .text_color(theme::text_muted())
            .hover(|element| element.text_color(theme::text()))
            .child(label)
    };
    let align = |id: &'static str, label: &'static str, to: Alignment| {
        // Pressing the one that is on takes it off again.
        let active = alignment == to;
        let next = if active { Alignment::None } else { to };
        button(id, label)
            .when(active, |element| {
                element.bg(theme::selection()).text_color(theme::accent())
            })
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.table_align(next, cx);
            }))
    };

    let controls =
        div()
            .debug_selector(|| "table-toolbar".to_string())
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .pl_2()
            .border_l_1()
            .border_color(theme::border())
            .child(button("table-add-row", "+ row").on_click(
                cx.listener(move |this, _event, _window, cx| this.table_add_row(true, cx)),
            ))
            .child(
                button("table-remove-row", "\u{2212} row").on_click(
                    cx.listener(move |this, _event, _window, cx| this.table_remove_row(cx)),
                ),
            )
            .child(button("table-add-column", "+ column").on_click(
                cx.listener(move |this, _event, _window, cx| this.table_add_column(true, cx)),
            ))
            .child(button("table-remove-column", "\u{2212} column").on_click(
                cx.listener(move |this, _event, _window, cx| this.table_remove_column(cx)),
            ))
            .child(align("table-align-left", "left", Alignment::Left))
            .child(align("table-align-center", "center", Alignment::Center))
            .child(align("table-align-right", "right", Alignment::Right));
    Some(controls)
}
