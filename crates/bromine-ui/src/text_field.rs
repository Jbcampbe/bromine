//! A one-line text field: the find and replace boxes and the header rename.
//!
//! GPUI 0.2.2 has no text-field widget. This one is its own entity with its own
//! focus handle, so the view around it only has to listen for
//! [`TextFieldEvent`]s and never sees the keystrokes. All the editing itself is
//! the shared code in [`crate::editor`].

use std::ops::Range;
use std::path::Path;

use bromine_core::{EditKind, TextDocument};
use gpui::{
    Bounds, Context, EntityInputHandler, EventEmitter, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle,
    SharedString, StyledText, UTF16Selection, Window, div, point, prelude::*, px,
};

use crate::cell_text::{CELL_FONT_SIZE, CellMetrics, clamp_boundary, clamp_range, text_runs};
use crate::editor::{self, EditorState, TextBuffer};
use crate::text_actions::{
    Backspace, Copy, Cut, Delete, DocumentEnd, DocumentStart, End, Enter, Home, Left, Outdent,
    Paste, Redo, Right, SelectAll, SelectEnd, SelectHome, SelectLeft, SelectRight, SelectWordLeft,
    SelectWordRight, Tab, Undo, WordLeft, WordRight,
};
use crate::theme;

/// How tall the field draws itself, in pixels.
const FIELD_HEIGHT: f32 = 20.0;

/// What the view around the field may want to act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFieldEvent {
    /// The text is different now.
    Changed,
    /// Enter.
    Submit,
    /// Shift+Enter.
    SubmitBackwards,
    /// Tab or Shift+Tab.
    Leave,
    /// Escape.
    Cancel,
}

pub struct TextField {
    document: TextDocument,
    editor: EditorState,
    placeholder: &'static str,
    /// Names the field in `debug_bounds`.
    selector: &'static str,
    /// Never scrolled: it records where the field was drawn, which is what turns
    /// a click into a caret.
    bounds: ScrollHandle,
    focus_handle: FocusHandle,
}

impl EventEmitter<TextFieldEvent> for TextField {}

impl TextField {
    /// A field holding `text`, all of it selected so typing replaces it.
    pub fn new(
        text: &str,
        placeholder: &'static str,
        selector: &'static str,
        cx: &mut Context<Self>,
    ) -> Self {
        let document = TextDocument::from_str(Path::new(""), text);
        let mut editor = EditorState::default();
        editor::select_all(&document, &mut editor);
        Self {
            document,
            editor,
            placeholder,
            selector,
            bounds: ScrollHandle::new(),
            focus_handle: cx.focus_handle(),
        }
    }

    pub fn text(&self) -> &str {
        self.document.text()
    }

    /// Take the keyboard, with everything selected.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        editor::select_all(&self.document, &mut self.editor);
        cx.notify();
    }

    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Run one editor operation and report it if the text changed.
    fn edit(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut TextDocument, &mut EditorState, &mut gpui::App),
    ) {
        let before = self.document.text().to_string();
        change(&mut self.document, &mut self.editor, cx);
        if self.document.text() != before {
            cx.emit(TextFieldEvent::Changed);
        }
        cx.notify();
    }

    /// Run one caret movement, which also ends the current undo group.
    fn navigate(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&TextDocument, &mut EditorState),
    ) {
        self.document.break_undo_group();
        change(&self.document, &mut self.editor);
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let text = one_line(&text);
        self.edit(cx, |document, editor, _| {
            editor::insert(document, editor, &text);
        });
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        match event.keystroke.key.as_str() {
            "escape" => cx.emit(TextFieldEvent::Cancel),
            "enter" if modifiers.shift && !modifiers.platform => {
                cx.emit(TextFieldEvent::SubmitBackwards)
            }
            // Everything else has to propagate: a character only reaches the
            // input handler when nobody stopped its key event.
            _ => return,
        }
        cx.stop_propagation();
    }

    fn offset_at(&self, x: Pixels, cx: &Context<Self>) -> usize {
        let metrics = CellMetrics::new(cx.text_system());
        let left = f32::from(self.bounds.bounds().origin.x);
        let x = f32::from(x) - left + self.scrolled(&metrics);
        metrics.offset_for_x(self.text(), x)
    }

    /// How far the text is shifted left to keep the caret inside the field.
    fn scrolled(&self, metrics: &CellMetrics) -> f32 {
        let width = f32::from(self.bounds.bounds().size.width);
        if width <= 0.0 {
            return 0.0;
        }
        let caret = clamp_boundary(self.text(), self.editor.caret);
        let caret_x = metrics.prefix_width(&self.text()[..caret]);
        (caret_x + metrics.advance('M').max(1.0) - width).max(0.0)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The view behind would take the focus back.
        cx.stop_propagation();
        if !self.is_focused(window) || event.click_count > 1 {
            self.focus(window, cx);
            return;
        }
        let offset = self.offset_at(event.position.x, cx);
        self.navigate(cx, |_, editor| {
            if event.modifiers.shift {
                editor.select_to(offset);
            } else {
                editor.move_to(offset);
            }
            editor.dragging = true;
        });
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.editor.dragging && event.dragging() {
            let offset = self.offset_at(event.position.x, cx);
            self.editor.select_to(offset);
            cx.notify();
        }
    }

    /// Replace a range the platform named, or the composition, or the selection.
    fn replace(&mut self, range_utf16: Option<Range<usize>>, text: &str) -> usize {
        let range = range_utf16
            .map(|range| editor::range_from_utf16(self.text(), &range))
            .or_else(|| self.editor.marked.clone())
            .unwrap_or_else(|| self.editor.selection());
        let range = clamp_range(self.text(), range);
        let start = range.start;
        let caret = self.document.buffer_replace(
            range,
            text,
            self.editor.caret,
            start + text.len(),
            EditKind::Typing,
        );
        self.editor.move_to(caret);
        start
    }
}

/// Line breaks become spaces: a field has one line, and a search for two lines
/// pasted from elsewhere is still best served by keeping the words.
fn one_line(text: &str) -> String {
    text.trim_end_matches(['\r', '\n'])
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.is_focused(window);
        let text = self.text().to_string();
        let metrics = CellMetrics::new(cx.text_system());
        let scrolled = self.scrolled(&metrics);
        let caret = clamp_boundary(&text, self.editor.caret);
        let caret_x = metrics.prefix_width(&text[..caret]);
        let selection = if focused {
            clamp_range(&text, self.editor.selection())
        } else {
            caret..caret
        };
        let marked = self
            .editor
            .marked
            .clone()
            .map(|range| clamp_range(&text, range));
        let runs = text_runs(&text, selection, marked);
        let empty = text.is_empty();
        let selector = self.selector;

        div()
            .id(selector)
            .debug_selector(move || selector.to_string())
            .relative()
            .w_full()
            .min_w(px(0.0))
            .h(px(FIELD_HEIGHT))
            .overflow_hidden()
            .track_scroll(&self.bounds)
            .cursor_text()
            .font_family(theme::monospace())
            .text_size(px(CELL_FONT_SIZE))
            .text_color(theme::text())
            .key_context("TextEditor")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &Backspace, _, cx| {
                this.edit(cx, |document, editor, _| {
                    editor::backspace(document, editor)
                })
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| {
                this.edit(cx, |document, editor, _| editor::delete(document, editor))
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| this.edit(cx, editor::cut)))
            .on_action(cx.listener(|this, _: &Undo, _, cx| {
                this.edit(cx, |document, editor, _| {
                    editor::undo(document, editor);
                })
            }))
            .on_action(cx.listener(|this, _: &Redo, _, cx| {
                this.edit(cx, |document, editor, _| {
                    editor::redo(document, editor);
                })
            }))
            .on_action(cx.listener(Self::paste))
            .on_action(
                cx.listener(|this, _: &Copy, _, cx| editor::copy(&this.document, &this.editor, cx)),
            )
            .on_action(cx.listener(|this, _: &Left, _, cx| {
                this.navigate(cx, |document, editor| editor::left(document, editor, false))
            }))
            .on_action(cx.listener(|this, _: &Right, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::right(document, editor, false)
                })
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                this.navigate(cx, |document, editor| editor::left(document, editor, true))
            }))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                this.navigate(cx, |document, editor| editor::right(document, editor, true))
            }))
            .on_action(cx.listener(|this, _: &WordLeft, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::word_left(document, editor, false)
                })
            }))
            .on_action(cx.listener(|this, _: &WordRight, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::word_right(document, editor, false)
                })
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::word_left(document, editor, true)
                })
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::word_right(document, editor, true)
                })
            }))
            .on_action(cx.listener(|this, _: &Home, _, cx| {
                this.navigate(cx, |_, editor| editor::document_start(editor, false))
            }))
            .on_action(cx.listener(|this, _: &DocumentStart, _, cx| {
                this.navigate(cx, |_, editor| editor::document_start(editor, false))
            }))
            .on_action(cx.listener(|this, _: &SelectHome, _, cx| {
                this.navigate(cx, |_, editor| editor::document_start(editor, true))
            }))
            .on_action(cx.listener(|this, _: &End, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::document_end(document, editor, false)
                })
            }))
            .on_action(cx.listener(|this, _: &DocumentEnd, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::document_end(document, editor, false)
                })
            }))
            .on_action(cx.listener(|this, _: &SelectEnd, _, cx| {
                this.navigate(cx, |document, editor| {
                    editor::document_end(document, editor, true)
                })
            }))
            .on_action(
                cx.listener(|this, _: &SelectAll, _, cx| this.navigate(cx, editor::select_all)),
            )
            .on_action(cx.listener(|_, _: &Enter, _, cx| cx.emit(TextFieldEvent::Submit)))
            .on_action(cx.listener(|_, _: &Tab, _, cx| cx.emit(TextFieldEvent::Leave)))
            .on_action(cx.listener(|_, _: &Outdent, _, cx| cx.emit(TextFieldEvent::Leave)))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.editor.dragging = false),
            )
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(-scrolled))
                    .h(px(FIELD_HEIGHT))
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .map(|el| {
                        if empty {
                            el.text_color(theme::text_muted())
                                .child(SharedString::from(self.placeholder))
                        } else {
                            el.child(StyledText::new(text).with_runs(runs))
                        }
                    }),
            )
            .when(focused, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(2.0))
                        .left(px(caret_x - scrolled))
                        .w(px(1.0))
                        .h(px(FIELD_HEIGHT - 4.0))
                        .bg(theme::accent()),
                )
            })
            .child(div().absolute().top(px(0.0)).left(px(0.0)).w_full().child(
                editor::InputBridgeElement::new(cx.entity(), self.focus_handle.clone()),
            ))
    }
}

/// What makes IME, the character palette, and plain typing reach the field.
impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.text();
        let range = clamp_range(text, editor::range_from_utf16(text, &range_utf16));
        actual_range.replace(editor::range_to_utf16(text, &range));
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(editor::utf16_selection(self.text(), &self.editor))
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.editor
            .marked
            .as_ref()
            .map(|range| editor::range_to_utf16(self.text(), range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.editor.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range_utf16, &one_line(text));
        self.editor.marked = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let new_text = one_line(new_text);
        let start = self.replace(range_utf16, &new_text);
        self.editor.marked = (!new_text.is_empty()).then(|| start..start + new_text.len());
        if let Some(selected) = new_selected_range {
            let selected = editor::range_from_utf16(&new_text, &selected);
            self.editor.select_to(start + selected.end);
        }
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let text = self.text();
        let offset = clamp_boundary(text, editor::offset_from_utf16(text, range_utf16.start));
        let metrics = CellMetrics::new(cx.text_system());
        let x = metrics.prefix_width(&text[..offset]) - self.scrolled(&metrics);
        Some(Bounds::new(
            point(element_bounds.origin.x + px(x), element_bounds.origin.y),
            gpui::size(px(2.0), px(FIELD_HEIGHT)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_at(position.x, cx);
        Some(editor::offset_to_utf16(self.text(), offset))
    }
}
