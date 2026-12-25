//! The Markdown editor.
//!
//! Markdown is shown as prose with its punctuation hidden, except for the
//! markers of the words the caret is in. That is the Bear arrangement: the page
//! looks the same while it is written as when it is read, and nothing moves
//! because the caret arrived. The source is the only truth; every edit reparses
//! the document, so row N stays line N and a click can always be turned back
//! into a byte offset.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bromine_core::{
    BlockId, CellPosition, CoreError, EditKind, InlineFormat, LineFormat, Location,
    MarkdownDocument, Node,
};
use gpui::{
    AnyElement, Bounds, Context, Div, EntityInputHandler, FocusHandle, IntoElement, MouseButton,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString, Task,
    UTF16Selection, Window, div, prelude::*, px, size, uniform_list,
};

mod editing;
#[cfg(test)]
mod live_tests;
mod motion;

use self::editing::Extent;
use self::motion::Press;
use crate::csv_grid::plural;
use crate::editor::{self, EditorState, InputBridgeElement};
use crate::markdown_flow::FlowRecord;
use crate::markdown_page::{PageCache, page_elements};
use crate::markdown_row::{RowLayouts, TextLayoutRecord};
use crate::markdown_table::table_controls;
use crate::text_actions::*;
use crate::theme;

/// The widest the prose column gets. Past this, long lines become hard to track
/// and the eye spends more time finding the start of the next line.
///
/// This is the width of a README on a GitHub repository page, so lines, rows of
/// badges, and wide tables break where their author saw them break.
pub(crate) const COLUMN_MAX_WIDTH: f32 = 894.0;

/// The padding between the column and the window edge.
const COLUMN_PADDING: f32 = 32.0;

/// The height of the read-only fallback's rows.
const FALLBACK_ROW_HEIGHT: f32 = 20.0;

/// A file over this size is opened read-only.
const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;

/// A file with more rows than this is opened read-only.
const MAX_ROWS: usize = 20_000;

/// How far a point is outside some bounds.
fn distance(bounds: &Bounds<Pixels>, position: Point<Pixels>) -> f32 {
    let beside = (bounds.left() - position.x).max(position.x - bounds.right());
    let above = (bounds.top() - position.y).max(position.y - bounds.bottom());
    f32::from(beside.max(px(0.0)) + above.max(px(0.0)))
}

/// What the page is drawn around.
///
/// This stays as it was while a mouse button is down. The markers beside the
/// caret take room, and text must not move under the pointer in the middle of a
/// click or a drag.
#[derive(Default)]
pub(crate) struct Shown {
    pub page: Arc<Vec<Node>>,
    /// Where the caret is, unless the page is only being read.
    pub caret: Option<usize>,
    pub focus: Range<usize>,
    /// The line breaks drawn as line breaks, although Markdown makes them into
    /// spaces. They are the ones typed since the caret came to this block.
    pub breaks: Vec<usize>,
}

pub struct MarkdownView {
    location: Location,
    focus_handle: FocusHandle,
    pub(crate) document: MarkdownDocument,
    pub(crate) editor: EditorState,
    pub(crate) active_block: Option<BlockId>,
    pub(crate) cell: Option<CellPosition>,
    pub(crate) shown: Shown,
    /// Line breaks typed in the block the caret is in. See [`Shown::breaks`].
    breaks: Vec<usize>,
    /// Whether the last edit added or removed a line.
    breaks_moved: bool,
    /// The block `breaks` are in.
    breaks_block: Option<BlockId>,
    /// Whether the caret is where it is because of an edit.
    typed: bool,
    /// Whether the next frame should bring the caret into view.
    follow_caret: bool,
    press: Press,
    drag_scroll: Option<Task<()>>,
    pub(crate) row_layouts: RowLayouts,
    /// The flows the last frame painted. Unlike the rows above, these are not
    /// tied to one source line.
    flows: Vec<FlowRecord>,
    pub(crate) page_cache: RefCell<PageCache>,
    /// How far each code block is scrolled sideways, by where it starts.
    pub(crate) code_scrolls: RefCell<HashMap<usize, ScrollHandle>>,
    /// The `<details>` sections, counted from the top, that are not in the
    /// state the document opens them in.
    pub(crate) toggled_details: HashSet<usize>,
    opened_at: Instant,
    animation: Option<Task<()>>,
    scroll: ScrollHandle,
    save_error: Option<SharedString>,
    read_only: Option<SharedString>,
}

impl MarkdownView {
    pub fn new(
        location: impl Into<Location>,
        document: MarkdownDocument,
        cx: &mut Context<Self>,
    ) -> Self {
        let read_only = if document.text().len() > MAX_FILE_BYTES {
            Some(SharedString::from(format!(
                "read only: {} KB is over the {MAX_FILE_BYTES} byte editing limit",
                document.text().len() / 1024
            )))
        } else if document.rows().len() > MAX_ROWS {
            Some(SharedString::from(format!(
                "read only: {} rows is over the {MAX_ROWS} row editing limit",
                document.rows().len()
            )))
        } else {
            None
        };

        // A file opens as a page to read, with no caret in it. A new document is
        // there to be typed into, and without one it would be a blank window.
        let location = location.into();
        let active_block = match location {
            Location::File(_) => None,
            Location::Untitled(_) => document.block_of_offset(0),
        };

        let start = document.caret_stop(0);
        let mut view = Self {
            location,
            focus_handle: cx.focus_handle(),
            document,
            editor: EditorState::new(start),
            active_block,
            cell: None,
            shown: Shown::default(),
            breaks: Vec::new(),
            breaks_moved: false,
            breaks_block: None,
            typed: false,
            follow_caret: false,
            press: Press::default(),
            drag_scroll: None,
            row_layouts: RowLayouts::default(),
            flows: Vec::new(),
            page_cache: RefCell::default(),
            code_scrolls: RefCell::default(),
            toggled_details: HashSet::new(),
            opened_at: Instant::now(),
            animation: None,
            scroll: ScrollHandle::new(),
            save_error: None,
            read_only,
        };
        view.settle();
        view
    }

    /// The file this document is in, or its working name.
    pub fn location(&self) -> &Location {
        &self.location
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn is_dirty(&self) -> bool {
        self.document.is_dirty()
    }

    pub fn document(&self) -> &MarkdownDocument {
        &self.document
    }

    pub fn caret(&self) -> usize {
        self.editor.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.editor.selection()
    }

    pub fn active_block(&self) -> Option<BlockId> {
        self.active_block
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only.is_some()
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref().map(|error| &**error)
    }

    /// Write the document back over its file.
    ///
    /// An untitled document has none, so the workspace asks for a name and
    /// calls [`Self::save_as`] instead.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        if self.location.path().is_some() {
            let saved = self.document.save();
            self.report_save(saved, cx);
        }
    }

    /// Write the document to `path`, which is its file from then on.
    ///
    /// When the write fails the document stays where it was, so an untitled one
    /// asks for a name again.
    pub fn save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let saved = self.document.save_as(&path);
        if saved.is_ok() {
            self.location = path.into();
        }
        self.report_save(saved, cx);
    }

    fn report_save(&mut self, saved: Result<(), CoreError>, cx: &mut Context<Self>) {
        self.save_error = saved
            .err()
            .map(|error| SharedString::from(error.to_string()));
        cx.notify();
    }

    /// Record the shaped layout of a row for click and IME mapping.
    pub(crate) fn record_row(&mut self, row: usize, record: TextLayoutRecord) {
        self.row_layouts.insert(row, record);
    }

    pub(crate) fn record_flow(&mut self, record: FlowRecord) {
        self.flows.push(record);
    }

    pub(crate) fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll.offset()
    }

    /// How long the document has been open, which is what animated images are
    /// timed against.
    pub(crate) fn animation_clock(&self) -> Duration {
        self.opened_at.elapsed()
    }

    /// Redraw when a visible animation is due its next frame.
    pub(crate) fn schedule_animation_frame(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.animation.is_some() {
            return;
        }
        self.animation = Some(cx.spawn(async move |view, cx| {
            cx.background_executor().timer(delay).await;
            let _ = view.update(cx, |view, cx| {
                view.animation = None;
                cx.notify();
            });
        }));
    }

    pub(crate) fn toggle_details(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.toggled_details.remove(&index) {
            self.toggled_details.insert(index);
        }
        // A section holding the caret stays open, so let go of the caret's
        // block or the click would seem to do nothing.
        self.active_block = None;
        self.cell = None;
        self.settle();
        self.page_cache.borrow_mut().forget_heights();
        cx.notify();
    }

    /// Find the block and the table cell the caret is in.
    fn refresh_active(&mut self) {
        self.active_block = self.document.block_of_offset(self.editor.caret);
        self.cell = self.document.cell_at_offset(self.editor.caret);
    }

    /// Draw the page around the caret as it now is. Anything that changes the
    /// document has to end with this, because the page is a copy of it.
    fn settle(&mut self) {
        let caret = self.active_block.map(|_| self.editor.caret);
        let page = match caret {
            Some(caret) => self.document.page_at(caret, self.typed),
            None => self.document.page().clone(),
        };
        // An edit renumbers blocks, but moving the caret does not.
        if !self.typed && self.breaks_block != self.active_block {
            self.breaks.clear();
        }
        self.breaks_block = self.active_block;

        let line = self.document.line_of(self.editor.caret);
        let row = &self.document.rows()[line].source;
        let around = [row.start.checked_sub(1), Some(row.end)];
        let around = around.into_iter().flatten();
        let around = around.filter(|at| *at < self.document.text().len());
        if std::mem::take(&mut self.breaks_moved) {
            self.breaks.extend(around.clone());
        }
        let mut breaks = self.breaks.clone();
        if self.document.is_blank_line(line) {
            breaks.extend(around);
        }
        self.shown = Shown {
            page,
            caret,
            focus: self.editor.selection(),
            breaks,
        };
    }
}

impl EntityInputHandler for MarkdownView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let source = self.document.source();
        let range = editor::range_from_utf16(source, &range_utf16);
        let start = range.start.min(source.len());
        let end = range.end.min(source.len()).max(start);
        actual_range.replace(editor::range_to_utf16(source, &(start..end)));
        Some(source[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(editor::utf16_selection(
            self.document.source(),
            &self.editor,
        ))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.editor
            .marked
            .as_ref()
            .map(|range| editor::range_to_utf16(self.document.source(), range))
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
        let range = range_utf16
            .as_ref()
            .map(|range| editor::range_from_utf16(self.document.source(), range));
        self.type_text(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only.is_some() {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| editor::range_from_utf16(self.document.source(), range))
            .or_else(|| self.editor.marked.clone())
            .unwrap_or_else(|| self.editor.selection());
        let start = range.start;
        self.replace(range, new_text, EditKind::Typing, cx);
        if !new_text.is_empty() {
            self.editor.marked = Some(start..start + new_text.len());
        }
        if let Some(selected) = new_selected_range {
            let selected = editor::range_from_utf16(new_text, &selected);
            self.editor.move_to(start + selected.end);
            self.editor.anchor = start + selected.start;
            self.settle();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        let offset = editor::offset_from_utf16(self.document.source(), range_utf16.start);
        let nowhere = Bounds::new(element_bounds.origin, size(px(2.0), px(20.0)));
        Some(self.caret_bounds(offset).unwrap_or(nowhere))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let offset = self.offset_for_position(position);
        Some(editor::offset_to_utf16(self.document.source(), offset))
    }
}

impl MarkdownView {
    fn editor_body(&self, focused: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        // Every width on the page follows from this one, which is what lets the
        // page break lines and size tables before anything is laid out.
        let width = f32::from(window.viewport_size().width).min(COLUMN_MAX_WIDTH);
        let content = (width - 2.0 * COLUMN_PADDING).max(80.0);
        let blocks = page_elements(self, content, focused, window, cx);

        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .py(px(COLUMN_PADDING))
            .font_family(theme::prose_font())
            .child(
                // Block, not a flex column. Taffy distributes a flex column
                // against the viewport's height, so in a document taller than
                // the window every block would shrink and paint over the next.
                div().w(px(content)).block().children(blocks),
            )
    }

    fn fallback_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let line_count = self.document.text().line_count();
        uniform_list(
            "markdown-fallback",
            line_count,
            move |range, _window, cx| {
                let view = entity.read(cx);
                range
                    .map(|line| {
                        div()
                            .flex()
                            .flex_row()
                            .h(px(FALLBACK_ROW_HEIGHT))
                            .items_center()
                            .child(
                                div()
                                    .w(px(52.0))
                                    .flex_shrink_0()
                                    .pr_2()
                                    .text_color(theme::text_muted())
                                    .text_xs()
                                    .flex()
                                    .justify_end()
                                    .child(SharedString::from(format!("{}", line + 1))),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .font_family(theme::monospace())
                                    .text_xs()
                                    .child(SharedString::from(
                                        view.document.text().line_text(line).to_string(),
                                    )),
                            )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .h_full()
        .into_any_element()
    }

    fn status_strip(&self, cx: &Context<Self>) -> Div {
        let line = self.document.line_of(self.editor.caret) + 1;
        let column = self.document.text().column_of(self.editor.caret) + 1;
        let dirty = self.document.is_dirty();

        let lines = self.document.text().line_count();

        let mut strip = div()
            .debug_selector(|| "markdown-status".to_string())
            .flex()
            .flex_row()
            .flex_shrink_0()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(SharedString::from(format!("{line}:{column}"))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_muted())
                    .child(SharedString::from(format!("{lines} line{}", plural(lines)))),
            )
            .children(table_controls(self, cx))
            .child(div().flex_1());

        if let Some(error) = self.save_error.clone() {
            strip = strip.child(div().text_xs().text_color(theme::warning()).child(error));
        } else if let Some(reason) = self.read_only.clone() {
            strip = strip.child(div().text_xs().text_color(theme::warning()).child(reason));
        } else if self.document.is_lossy() {
            strip = strip.child(
                div()
                    .text_xs()
                    .text_color(theme::warning())
                    .child("read only: not valid UTF-8"),
            );
        } else {
            strip = strip.child(
                div()
                    .text_xs()
                    .text_color(if dirty {
                        theme::warning()
                    } else {
                        theme::text_muted()
                    })
                    .child(self.location.saved_state(dirty)),
            );
        }

        strip
    }
}

impl Render for MarkdownView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.row_layouts.clear();
        self.flows.clear();

        let focused = self.focus_handle.is_focused(window);
        let entity = cx.entity();
        let read_only = self.read_only.is_some();

        let mut root = div()
            .id("markdown-view")
            .debug_selector(|| "markdown-view".to_string())
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .text_color(theme::text())
            .key_context("TextEditor MarkdownEditor")
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up));

        if !read_only {
            root = navigation_actions(root, cx);
            root = editing_actions(root, cx);
            root = table_actions(root, cx);
            root = root.child(InputBridgeElement::new(entity, self.focus_handle.clone()));
        }

        let body = if read_only {
            self.fallback_body(cx).into_any_element()
        } else {
            div()
                .id("markdown-scroll")
                .debug_selector(|| "markdown-scroll".to_string())
                .flex_1()
                .min_h(px(0.0))
                .overflow_scroll()
                .track_scroll(&self.scroll)
                .cursor_text()
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_page_mouse_down))
                .child(self.editor_body(focused, window, cx))
                .into_any_element()
        };

        root.child(body).child(self.status_strip(cx))
    }
}

impl MarkdownView {
    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editor.dragging {
            return;
        }
        if event.dragging() {
            self.drag_to(event.position, cx);
        } else {
            // The button came up somewhere that did not tell us.
            self.release(cx);
        }
    }

    fn on_mouse_up(&mut self, _event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.release(cx);
    }
}

type Root = gpui::Stateful<Div>;

/// Listen for an action by calling the view with `cx`.
fn on<A: gpui::Action>(
    root: Root,
    cx: &Context<MarkdownView>,
    run: impl Fn(&mut MarkdownView, &mut Context<MarkdownView>) + 'static,
) -> Root {
    root.on_action(cx.listener(move |view, _: &A, _window, cx| run(view, cx)))
}

fn navigation_actions(root: Root, cx: &Context<MarkdownView>) -> Root {
    let root = on::<Left>(root, cx, |view, cx| view.horizontal(false, false, cx));
    let root = on::<Right>(root, cx, |view, cx| view.horizontal(true, false, cx));
    let root = on::<SelectLeft>(root, cx, |view, cx| view.horizontal(false, true, cx));
    let root = on::<SelectRight>(root, cx, |view, cx| view.horizontal(true, true, cx));
    let root = on::<Up>(root, cx, |view, cx| view.vertical(false, false, cx));
    let root = on::<Down>(root, cx, |view, cx| view.vertical(true, false, cx));
    let root = on::<SelectUp>(root, cx, |view, cx| view.vertical(false, true, cx));
    let root = on::<SelectDown>(root, cx, |view, cx| view.vertical(true, true, cx));
    let root = on::<Home>(root, cx, |view, cx| view.line_edge(false, false, cx));
    let root = on::<End>(root, cx, |view, cx| view.line_edge(true, false, cx));
    let root = on::<SelectHome>(root, cx, |view, cx| view.line_edge(false, true, cx));
    let root = on::<SelectEnd>(root, cx, |view, cx| view.line_edge(true, true, cx));

    let root = on::<WordLeft>(root, cx, |view, cx| {
        view.go(view.document.word_left(view.editor.caret), false, cx)
    });
    let root = on::<WordRight>(root, cx, |view, cx| {
        view.go(view.document.word_right(view.editor.caret), false, cx)
    });
    let root = on::<SelectWordLeft>(root, cx, |view, cx| {
        view.go(view.document.word_left(view.editor.caret), true, cx)
    });
    let root = on::<SelectWordRight>(root, cx, |view, cx| {
        view.go(view.document.word_right(view.editor.caret), true, cx)
    });

    let root = on::<DocumentStart>(root, cx, |view, cx| view.go(0, false, cx));
    let root = on::<SelectDocumentStart>(root, cx, |view, cx| view.go(0, true, cx));
    let root = on::<DocumentEnd>(root, cx, |view, cx| {
        view.go(view.document.text_end(), false, cx)
    });
    let root = on::<SelectDocumentEnd>(root, cx, |view, cx| {
        view.go(view.document.text_end(), true, cx)
    });
    on::<SelectAll>(root, cx, |view, cx| {
        editor::select_all(&view.document, &mut view.editor);
        view.moved(cx);
        // Selecting everything is no reason to go to the end of it.
        view.follow_caret = false;
    })
}

fn editing_actions(root: Root, cx: &Context<MarkdownView>) -> Root {
    let root = on::<Backspace>(root, cx, |view, cx| {
        view.erase(false, Extent::Character, cx)
    });
    let root = on::<Delete>(root, cx, |view, cx| view.erase(true, Extent::Character, cx));
    let root = on::<DeleteWordLeft>(root, cx, |view, cx| view.erase(false, Extent::Word, cx));
    let root = on::<DeleteWordRight>(root, cx, |view, cx| view.erase(true, Extent::Word, cx));
    let root = on::<DeleteLineLeft>(root, cx, |view, cx| view.erase(false, Extent::Line, cx));
    let root = on::<DeleteLineRight>(root, cx, |view, cx| view.erase(true, Extent::Line, cx));
    let root = on::<Enter>(root, cx, MarkdownView::enter);
    let root = on::<LineBreak>(root, cx, MarkdownView::line_break);
    let root = on::<Tab>(root, cx, |view, cx| view.indent(false, cx));
    let root = on::<Outdent>(root, cx, |view, cx| view.indent(true, cx));
    let root = on::<ShiftRight>(root, cx, |view, cx| view.indent(false, cx));
    let root = on::<ShiftLeft>(root, cx, |view, cx| view.indent(true, cx));
    let root = on::<MoveLineUp>(root, cx, |view, cx| view.move_lines(false, cx));
    let root = on::<MoveLineDown>(root, cx, |view, cx| view.move_lines(true, cx));

    let root = on::<Copy>(root, cx, |view, cx| view.copy(cx));
    let root = on::<Cut>(root, cx, MarkdownView::cut);
    let root = on::<Paste>(root, cx, MarkdownView::paste);
    let root = on::<Undo>(root, cx, |view, cx| view.step_history(false, cx));
    let root = on::<Redo>(root, cx, |view, cx| view.step_history(true, cx));

    let root = on::<ToggleBold>(root, cx, |view, cx| {
        view.format_words(InlineFormat::Bold, cx)
    });
    let root = on::<ToggleItalic>(root, cx, |view, cx| {
        view.format_words(InlineFormat::Italic, cx)
    });
    let root = on::<ToggleUnderline>(root, cx, |view, cx| {
        view.format_words(InlineFormat::Underline, cx)
    });
    let root = on::<ToggleStrikethrough>(root, cx, |view, cx| {
        view.format_words(InlineFormat::Strikethrough, cx)
    });
    let root = on::<ToggleCode>(root, cx, |view, cx| {
        view.format_words(InlineFormat::Code, cx)
    });

    let root = on::<ToggleBulletList>(root, cx, |view, cx| {
        view.format_lines(LineFormat::Bullet, cx)
    });
    let root = on::<ToggleOrderedList>(root, cx, |view, cx| {
        view.format_lines(LineFormat::Ordered, cx)
    });
    let root = on::<ToggleTask>(root, cx, |view, cx| view.format_lines(LineFormat::Task, cx));
    let root = on::<ToggleQuote>(root, cx, |view, cx| {
        view.format_lines(LineFormat::Quote, cx)
    });
    let root = on::<PlainText>(root, cx, |view, cx| view.format_lines(LineFormat::Text, cx));
    let root = root.on_action(cx.listener(|view, heading: &ToggleHeading, _window, cx| {
        view.format_lines(LineFormat::Heading(heading.level), cx)
    }));
    let root = on::<InsertLink>(root, cx, MarkdownView::insert_link);
    let root = on::<InsertRule>(root, cx, MarkdownView::insert_rule);
    let root = on::<InsertTable>(root, cx, MarkdownView::insert_table);
    on::<TickTask>(root, cx, |view, cx| {
        let lines = view.document.selected_lines(&view.editor.selection());
        view.toggle_tasks(lines, cx)
    })
}

fn table_actions(root: Root, cx: &Context<MarkdownView>) -> Root {
    let root = on::<AddRowAbove>(root, cx, |view, cx| view.table_add_row(false, cx));
    let root = on::<AddRowBelow>(root, cx, |view, cx| view.table_add_row(true, cx));
    let root = on::<AddColumnBefore>(root, cx, |view, cx| view.table_add_column(false, cx));
    let root = on::<AddColumnAfter>(root, cx, |view, cx| view.table_add_column(true, cx));
    let root = on::<RemoveRow>(root, cx, MarkdownView::table_remove_row);
    on::<RemoveColumn>(root, cx, MarkdownView::table_remove_column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point};
    use std::path::Path;

    pub(super) fn view<'a>(
        cx: &'a mut TestAppContext,
        source: &str,
    ) -> (Entity<MarkdownView>, &'a mut VisualTestContext) {
        let document = MarkdownDocument::from_str(Path::new("notes.md"), source);
        let (view, cx) = cx.add_window_view(|_window, cx| {
            MarkdownView::new(PathBuf::from("notes.md"), document, cx)
        });
        cx.update(|_window, app| crate::text_actions::bind_text_editor_keys(app));
        let handle = cx.update(|_window, app| view.read(app).focus_handle().clone());
        cx.update(|window, _app| handle.focus(window));
        (view, cx)
    }

    pub(super) fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            window.draw(cx).clear();
        });
    }

    pub(super) fn text(cx: &mut VisualTestContext, view: &Entity<MarkdownView>) -> String {
        cx.update(|_window, app| view.read(app).document().source().to_string())
    }

    pub(super) fn put_caret(
        cx: &mut VisualTestContext,
        view: &Entity<MarkdownView>,
        offset: usize,
    ) {
        cx.update(|_window, app| {
            view.update(app, |view, cx| view.go(offset, false, cx));
        });
    }

    pub(super) fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let bounds = cx.debug_bounds(selector).expect("the element is drawn");
        let position = bounds.center();
        cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
    }

    #[gpui::test]
    fn typing_inserts_at_the_caret_and_marks_the_document_dirty(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "# Title\n\nHello world\n");
        put_caret(cx, &view, 9);

        cx.simulate_input("Oh ");

        assert_eq!(text(cx, &view), "# Title\n\nOh Hello world\n");
        assert_eq!(cx.update(|_window, app| view.read(app).caret()), 12);
        assert!(cx.update(|_window, app| view.read(app).is_dirty()));
    }

    #[gpui::test]
    fn typed_text_is_one_undo_step(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "Hello\n");
        put_caret(cx, &view, 0);

        cx.simulate_input("abc");
        assert_eq!(text(cx, &view), "abcHello\n");

        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text(cx, &view), "Hello\n");
        assert_eq!(cx.update(|_window, app| view.read(app).caret()), 0);
    }

    /// Typing at the end of the file, undoing, then redoing used to crash.
    #[gpui::test]
    fn typing_at_the_end_can_be_undone_and_redone(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "Hello");
        put_caret(cx, &view, 5);
        cx.simulate_input(" world");

        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text(cx, &view), "Hello");
        cx.simulate_keystrokes("shift-cmd-z");
        draw(cx);

        assert_eq!(text(cx, &view), "Hello world");
        assert_eq!(cx.update(|_window, app| view.read(app).caret()), 11);
    }

    #[gpui::test]
    fn a_click_places_the_caret_in_the_clicked_text(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "abcdef\n");
        draw(cx);
        let bounds = cx.debug_bounds("md-row-0").expect("the row is drawn");
        let position = point(bounds.left() + px(40.0), bounds.top() + px(4.0));
        cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());

        let caret = cx.update(|_window, app| view.read(app).caret());
        assert!(caret > 0 && caret <= 6, "caret landed at {caret}");
        assert_eq!(
            cx.update(|_window, app| view.read(app).active_block()),
            Some(BlockId(0))
        );
    }

    /// Every flow the last frame painted, top to bottom.
    pub(super) fn painted(
        cx: &mut VisualTestContext,
        view: &Entity<MarkdownView>,
    ) -> Vec<FlowRecord> {
        cx.update(|_window, app| {
            let mut flows = view.read(app).flows.clone();
            flows.sort_by_key(|record| i64::from(f32::from(record.bounds.top()) as i32));
            flows
        })
    }

    /// A document taller than the window must scroll, not squeeze its blocks.
    /// Each block's shaped text has to fit inside the block, or wrapped lines
    /// are painted on top of the block that follows.
    #[gpui::test]
    fn wrapped_blocks_keep_their_height_in_a_long_document(cx: &mut TestAppContext) {
        // The test platform's shaper gives every glyph a narrow fixed advance,
        // so the sentence repeats until it wraps in the test window as well.
        let sentence = "A list item long enough to wrap onto several lines once it is \
                        shaped, with `inline code`, **bold text**, and plain prose after it. ";
        let item = format!("- {}\n", sentence.repeat(4));
        let source = format!("## Heading\n\n{}\nend\n", item.repeat(40));
        let (view, cx) = view(cx, &source);
        draw(cx);

        let window_height = cx.update(|window, _app| window.viewport_size().height);
        let records = painted(cx, &view);
        let bottom = records.last().map(|record| record.bounds.bottom()).unwrap();
        assert!(
            bottom > window_height,
            "the document should be taller than the window ({bottom:?} <= {window_height:?})"
        );

        // Keeping the height must not cost the wrapping: a block sized from its
        // text's unwrapped width runs past the column on a single line.
        let mut wrapped = 0;
        for record in &records {
            assert!(
                record.layout.right_edge() <= record.layout.width + 1.0,
                "text reaches {} in a block {} wide",
                record.layout.right_edge(),
                record.layout.width
            );
            wrapped += usize::from(record.layout.line_count() > 1);
        }
        assert!(wrapped >= 40, "only {wrapped} items wrapped");

        for pair in records.windows(2) {
            assert!(
                pair[0].bounds.top() + px(pair[0].layout.height) <= pair[1].bounds.top() + px(1.0),
                "text ends at {:?} but the next block starts at {:?}",
                pair[0].bounds.top() + px(pair[0].layout.height),
                pair[1].bounds.top()
            );
        }
    }

    /// Blocks far below the window are left blank, and the blank space has to
    /// be exactly as tall as the block, or the page jumps while scrolling.
    #[gpui::test]
    fn a_block_out_of_sight_keeps_its_height(cx: &mut TestAppContext) {
        let paragraph = "Words that fill a line. ".repeat(60);
        let source = format!("{paragraph}\n\n").repeat(60);
        let (view, cx) = view(cx, &source);
        cx.update(|_window, app| view.read(app).page_cache.borrow_mut().forget_heights());
        draw(cx);
        let height = cx.update(|_window, app| view.read(app).scroll.max_offset().height);
        let everything = painted(cx, &view).len();
        assert_eq!(everything, 60, "blocks of unknown height are all drawn");

        draw(cx);
        let kept = cx.update(|_window, app| view.read(app).scroll.max_offset().height);

        assert!(
            painted(cx, &view).len() < everything,
            "blocks outside the window are skipped"
        );
        assert!(
            (kept - height).abs() < px(1.0),
            "{height:?} became {kept:?}"
        );
    }

    #[gpui::test]
    fn images_in_a_paragraph_share_a_line(cx: &mut TestAppContext) {
        let badge = "[![b](missing-badge.svg)](https://example.com)";
        let (view, cx) = view(cx, &format!("{badge}\n{badge} {badge}\n"));
        draw(cx);

        let flows = painted(cx, &view);
        assert_eq!(flows.len(), 1);
        assert_eq!(flows[0].layout.line_count(), 1);
    }

    #[gpui::test]
    fn clicking_a_summary_opens_and_closes_its_section(cx: &mut TestAppContext) {
        let source = "<details>\n<summary>More</summary>\n\nHidden text\n\n</details>\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        assert_eq!(painted(cx, &view).len(), 1, "only the summary is drawn");

        click(cx, "md-details-0");
        draw(cx);
        assert_eq!(painted(cx, &view).len(), 2, "the section is open");

        click(cx, "md-details-0");
        draw(cx);
        assert_eq!(painted(cx, &view).len(), 1, "the section is closed again");
        assert_eq!(text(cx, &view), source, "opening a section is not an edit");
        assert!(!cx.update(|_window, app| view.read(app).is_dirty()));
    }

    #[gpui::test]
    fn an_open_section_stays_open_while_text_above_it_is_typed(cx: &mut TestAppContext) {
        let source = "Top\n\n<details>\n<summary>More</summary>\n\nHidden text\n\n</details>\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        click(cx, "md-details-2");
        draw(cx);
        assert_eq!(painted(cx, &view).len(), 3, "the section is open");

        put_caret(cx, &view, 3);
        cx.simulate_input("most");
        draw(cx);
        assert!(text(cx, &view).starts_with("Topmost\n"));
        assert_eq!(
            painted(cx, &view).len(),
            3,
            "the summary, its text, and the line being typed"
        );
    }

    /// The title of an alert takes room, so losing it moves everything below.
    #[gpui::test]
    fn editing_in_an_alert_keeps_its_title(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "> [!TIP]\n> # One\n> two\n\nend\n");
        draw(cx);
        let end = |cx: &mut VisualTestContext| painted(cx, &view).last().unwrap().bounds.top();
        let before = end(cx);

        put_caret(cx, &view, 20);
        draw(cx);
        let moved = f32::from(end(cx) - before).abs();
        assert!(moved < 16.0, "the text below moved by {moved}");
    }

    /// The caret has to land in the word under the pointer even though the
    /// markers before it are not drawn.
    #[gpui::test]
    fn a_click_past_hidden_markers_lands_in_the_word_under_it(cx: &mut TestAppContext) {
        let source = "**bold** and `code` then [link](https://example.com) end\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        let record = painted(cx, &view).remove(0);

        for word in ["bold", "and", "code", "then", "link", "end"] {
            let start = source.find(word).unwrap();
            let middle = start + word.len() / 2;
            let position = record
                .layout
                .position_of(middle)
                .expect("the word is drawn");
            let hit = record.layout.source_for_point(position);
            assert_eq!(hit, Some(middle), "a click on {word:?}");
        }
    }

    #[gpui::test]
    fn a_click_in_empty_space_goes_to_the_nearest_text(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "First\n\nSecond\n");
        draw(cx);
        let last = painted(cx, &view).last().unwrap().bounds;
        let click_at = |cx: &mut VisualTestContext, position| {
            cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());
            cx.update(|_window, app| view.read(app).editor.caret)
        };

        let below = point(last.right() - px(2.0), last.bottom() + px(200.0));
        assert_eq!(click_at(cx, below), 13, "the end of the last line");

        draw(cx);
        let first = painted(cx, &view)[0].bounds;
        let above = point(first.left() + px(1.0), first.top() - px(10.0));
        assert_eq!(click_at(cx, above), 0, "the start of the first line");
    }

    #[gpui::test]
    fn enter_continues_a_list(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "- one\n");
        put_caret(cx, &view, 5);

        cx.simulate_keystrokes("enter");

        assert_eq!(text(cx, &view), "- one\n- \n");
    }

    #[gpui::test]
    fn enter_continues_an_ordered_list_with_the_next_number(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "1. one\n");
        put_caret(cx, &view, 6);

        cx.simulate_keystrokes("enter");

        assert_eq!(text(cx, &view), "1. one\n2. \n");
    }

    #[gpui::test]
    fn clicking_a_checkbox_toggles_the_source(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "- [ ] task\n");
        draw(cx);
        click(cx, "md-task-0");

        assert_eq!(text(cx, &view), "- [x] task\n");
        assert!(cx.update(|_window, app| view.read(app).is_dirty()));
    }

    #[gpui::test]
    fn html_blocks_draw_their_text_without_their_tags(cx: &mut TestAppContext) {
        let (view, cx) = view(
            cx,
            "<p align=\"center\">\n  <strong>Hello</strong> <em>world</em>\n</p>\n",
        );
        draw(cx);

        let rows = cx.update(|_window, app| {
            view.read(app)
                .document()
                .rows()
                .iter()
                .map(|row| (row.text.clone(), row.alignment))
                .collect::<Vec<_>>()
        });
        let text = rows
            .iter()
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .join("");
        assert!(!text.contains('<'), "HTML tags must stay hidden: {text:?}");
        assert!(text.contains("Hello world"), "{text:?}");
        assert!(
            rows.iter()
                .any(|(_, alignment)| *alignment == bromine_core::Alignment::Center)
        );
    }

    #[gpui::test]
    fn an_html_image_draws_on_its_own_row(cx: &mut TestAppContext) {
        let document = MarkdownDocument::from_str(
            Path::new("fixtures/html.md"),
            "<p align=\"center\">\n  <img src=\"diagram.svg\" width=\"64\" alt=\"Diagram\">\n</p>\n",
        );
        let (view, cx) = cx.add_window_view(|_window, cx| {
            MarkdownView::new(PathBuf::from("fixtures/html.md"), document, cx)
        });
        cx.update(|_window, app| crate::text_actions::bind_text_editor_keys(app));
        let handle = cx.update(|_window, app| view.read(app).focus_handle().clone());
        cx.update(|window, _app| handle.focus(window));

        draw(cx);

        let image = cx.update(|_window, app| {
            view.read(app)
                .document()
                .rows()
                .iter()
                .find_map(|row| row.image.clone())
        });
        let image = image.expect("the HTML image becomes an image row");
        assert_eq!(image.width, Some(64));
        assert!(matches!(
            image.location,
            bromine_core::ImageLocation::Local(path) if path.ends_with("fixtures/diagram.svg")
        ));
    }

    #[gpui::test]
    fn a_table_cell_edit_never_writes_over_a_pipe(cx: &mut TestAppContext) {
        let source = "| a | b |\n| --- | --- |\n| c | d |\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        // Past the letter, so the caret goes after it.
        let bounds = cx
            .debug_bounds("table-cell-0-1-1")
            .expect("the cell is drawn");
        let position = point(bounds.right() - px(4.0), bounds.center().y);
        cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::none());

        assert_eq!(
            cx.update(|_window, app| view.read(app).cell),
            Some(CellPosition {
                table: 0,
                row: 1,
                column: 1,
            })
        );

        cx.simulate_input("x");
        let edited = text(cx, &view);
        assert!(edited.contains("| c | dx |"), "{edited}");
        assert_eq!(edited.matches('|').count(), source.matches('|').count());
    }

    #[gpui::test]
    fn tab_moves_to_the_next_table_cell(cx: &mut TestAppContext) {
        let source = "| a | b |\n| --- | --- |\n| c | d |\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        click(cx, "table-cell-0-1-0");

        cx.simulate_keystrokes("tab");
        assert_eq!(
            cx.update(|_window, app| view.read(app).cell),
            Some(CellPosition {
                table: 0,
                row: 1,
                column: 1,
            })
        );

        cx.simulate_keystrokes("shift-tab");
        assert_eq!(
            cx.update(|_window, app| view.read(app).cell),
            Some(CellPosition {
                table: 0,
                row: 1,
                column: 0,
            })
        );
    }

    #[gpui::test]
    fn the_table_toolbar_adds_and_removes_rows_and_columns(cx: &mut TestAppContext) {
        let source = "| a | b |\n| --- | --- |\n| c | d |\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        click(cx, "table-cell-0-1-0");
        draw(cx);

        click(cx, "table-add-column");
        draw(cx);
        let edited = text(cx, &view);
        assert_eq!(edited.lines().next().unwrap().matches('|').count(), 4);

        click(cx, "table-remove-column");
        draw(cx);
        assert_eq!(
            text(cx, &view).lines().next().unwrap().matches('|').count(),
            3
        );

        click(cx, "table-add-row");
        draw(cx);
        assert_eq!(text(cx, &view).lines().count(), 4);

        click(cx, "table-remove-row");
        assert_eq!(text(cx, &view).lines().count(), 3);
    }

    #[gpui::test]
    fn the_alignment_buttons_rewrite_the_delimiter_row(cx: &mut TestAppContext) {
        let source = "| a | b |\n| --- | --- |\n| c | d |\n";
        let (view, cx) = view(cx, source);
        draw(cx);
        click(cx, "table-cell-0-1-0");
        draw(cx);

        click(cx, "table-align-center");

        let edited = text(cx, &view);
        assert!(edited.contains(":-:"), "{edited}");
    }

    #[gpui::test]
    fn bold_wraps_the_selection_and_leaves_it_selected(cx: &mut TestAppContext) {
        let (view, cx) = view(cx, "word\n");
        put_caret(cx, &view, 4);
        cx.simulate_keystrokes("shift-left shift-left");

        cx.simulate_keystrokes("cmd-b");

        assert_eq!(text(cx, &view), "wo**rd**\n");
        assert_eq!(cx.update(|_window, app| view.read(app).selection()), 4..6);
    }

    #[gpui::test]
    fn a_document_over_the_row_limit_is_read_only(cx: &mut TestAppContext) {
        let source = "a\n".repeat(MAX_ROWS + 1);
        let (view, cx) = view(cx, &source);

        assert!(cx.update(|_window, app| view.read(app).is_read_only()));
        draw(cx);

        put_caret(cx, &view, 0);
        cx.simulate_input("x");
        assert_eq!(text(cx, &view), source);
    }

    #[gpui::test]
    fn save_writes_the_file_and_clears_dirty(cx: &mut TestAppContext) {
        let directory =
            std::env::temp_dir().join(format!("bromine-markdown-save-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("the temporary directory is created");
        let path = directory.join("notes.md");
        std::fs::write(&path, "# Title\n").expect("the file is written");

        let document = MarkdownDocument::load(&path).expect("the file loads");
        let (view, cx) =
            cx.add_window_view(|_window, cx| MarkdownView::new(path.clone(), document, cx));
        cx.update(|_window, app| crate::text_actions::bind_text_editor_keys(app));
        let handle = cx.update(|_window, app| view.read(app).focus_handle().clone());
        cx.update(|window, _app| handle.focus(window));

        cx.simulate_input("X");
        assert!(cx.update(|_window, app| view.read(app).is_dirty()));

        cx.update(|_window, app| view.update(app, |view, cx| view.save(cx)));

        assert!(!cx.update(|_window, app| view.read(app).is_dirty()));
        assert_eq!(
            std::fs::read_to_string(&path).expect("the file reads back"),
            "# XTitle\n"
        );

        std::fs::remove_dir_all(&directory).expect("the temporary directory is removed");
    }
}
