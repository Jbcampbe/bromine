//! Where the caret goes: arrow keys, clicks, drags, and keeping it in sight.
//!
//! Up, Down, Home, and End work on the lines the reader sees, which only the
//! last frame knows. Everything that follows from the source alone, such as
//! stepping over a `- `, is worked out in core.

use std::ops::Range;
use std::time::Duration;

use gpui::{Bounds, Context, MouseDownEvent, Pixels, Point, ScrollHandle, Window, point, px, size};

use bromine_core::{CellPosition, RowKind, word_at};

use super::{MarkdownView, distance};
use crate::markdown_flow::closest_index;
use crate::markdown_row::TextLayoutRecord;

/// How far from any text a click still finds it. This covers the padding of
/// code blocks and table cells.
const CLICK_REACH: f32 = 32.0;

/// How close to the edge of the window the caret gets before the page moves.
const CARET_MARGIN: f32 = 28.0;

/// How close to the edge of the window a drag starts to scroll the page, and
/// how far it goes each frame at most.
const DRAG_EDGE: f32 = 24.0;
const DRAG_SPEED: f32 = 24.0;

/// What a drag selects at a time, which depends on how many clicks began it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Grain {
    #[default]
    Character,
    Word,
    Paragraph,
}

/// A press of the mouse button, for the clicks and the drag that can follow it.
#[derive(Debug, Clone, Default)]
pub(super) struct Press {
    grain: Grain,
    /// The offset that was pressed. A second click means this one too, even
    /// though the markers the first one brought up may have moved the text.
    offset: usize,
    /// What the press selected, which a drag never lets go of.
    origin: Range<usize>,
    pointer: Point<Pixels>,
}

/// A line of text as the last frame drew it.
#[derive(Debug, Clone, Copy)]
struct VisualLine {
    text: LineText,
    bounds: Bounds<Pixels>,
}

#[derive(Debug, Clone, Copy)]
enum LineText {
    /// A line of one of the page's flows, by index.
    Flow { flow: usize, line: usize },
    /// A line of a row that shows its source.
    Row { row: usize, line: usize },
}

/// The line above or below `from` that is closest to `x`.
fn neighbour(lines: &[VisualLine], from: Bounds<Pixels>, down: bool, x: Pixels) -> Option<usize> {
    let beyond = |line: &VisualLine| {
        let middle = line.bounds.center().y;
        if down {
            middle > from.bottom()
        } else {
            middle < from.top()
        }
    };
    let away = |line: &VisualLine| {
        f32::from(if down {
            line.bounds.top() - from.bottom()
        } else {
            from.top() - line.bounds.bottom()
        })
    };
    let nearest = lines
        .iter()
        .filter(|line| beyond(line))
        .min_by(|a, b| away(a).total_cmp(&away(b)))?
        .bounds;
    let beside = |line: &VisualLine| {
        let outside = (line.bounds.left() - x).max(x - line.bounds.right());
        f32::from(outside.max(px(0.0)))
    };
    // Cells next to each other are on one line of the page.
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            let middle = line.bounds.center().y;
            beyond(line) && nearest.top() <= middle && middle <= nearest.bottom()
        })
        .min_by(|(_, a), (_, b)| beside(a).total_cmp(&beside(b)))
        .map(|(index, _)| index)
}

impl MarkdownView {
    /// Finish moving the caret with the keyboard.
    pub(super) fn moved(&mut self, cx: &mut Context<Self>) {
        self.document.break_undo_group();
        self.editor.dragging = false;
        self.typed = false;
        self.follow_caret = true;
        self.refresh_active();
        self.settle();
        cx.notify();
    }

    /// Move the caret to `offset`, or the selection's end when `extend`ing it.
    pub(super) fn go(&mut self, offset: usize, extend: bool, cx: &mut Context<Self>) {
        if self.read_only.is_some() {
            return;
        }
        if extend {
            self.editor.select_to(offset);
        } else {
            self.editor.move_to(self.document.caret_stop(offset));
        }
        self.moved(cx);
    }

    pub(super) fn horizontal(&mut self, right: bool, extend: bool, cx: &mut Context<Self>) {
        let selection = self.editor.selection();
        let target = match (right, extend || selection.is_empty()) {
            (false, true) => self.document.caret_left(self.editor.caret),
            (true, true) => self.document.caret_right(self.editor.caret),
            (false, false) => selection.start,
            (true, false) => selection.end,
        };
        self.go(target, extend, cx);
    }

    pub(super) fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if self.read_only.is_some() {
            return;
        }
        let selection = self.editor.selection();
        let from = match (extend, down) {
            (true, _) => self.editor.caret,
            (false, true) => selection.end,
            (false, false) => selection.start,
        };
        let place = self.place(from);
        let x = self
            .editor
            .desired_x
            .or(place.map(|(_, caret)| f32::from(caret.left())));
        let lines = self.visual_lines();
        let target = place.zip(x).and_then(|((line, _), x)| {
            let line = lines[neighbour(&lines, line.bounds, down, px(x))?];
            self.offset_on(line.text, px(x))
        });
        // Past the last line there is still the end of that line to go to.
        let target = target.unwrap_or(match (down, extend) {
            (true, _) => self.document.text_end().max(from),
            (false, _) => 0,
        });
        self.go(target, extend, cx);
        self.editor.desired_x = x;
    }

    /// Go to the start or the end of the line the reader sees.
    pub(super) fn line_edge(&mut self, end: bool, extend: bool, cx: &mut Context<Self>) {
        let line = self.line_around(self.editor.caret);
        self.go(if end { line.end } else { line.start }, extend, cx);
    }

    /// The source shown by the line that an offset is on.
    pub(super) fn line_around(&self, offset: usize) -> Range<usize> {
        self.place(offset)
            .and_then(|(line, _)| self.line_source(line.text))
            .unwrap_or_else(|| {
                let line = self.document.line_of(offset);
                self.document.content_start(line)..self.document.text_end_of(line)
            })
    }

    /// Every line of text the last frame drew.
    fn visual_lines(&self) -> Vec<VisualLine> {
        let mut lines = Vec::new();
        for (flow, record) in self.flows.iter().enumerate() {
            lines.extend(
                record
                    .layout
                    .line_bounds()
                    .enumerate()
                    .map(|(line, bounds)| VisualLine {
                        text: LineText::Flow { flow, line },
                        bounds: bounds + record.bounds.origin,
                    }),
            );
        }
        for (row, record) in &self.row_layouts {
            lines.extend((0..shaped_lines(record)).map(|line| VisualLine {
                text: LineText::Row { row: *row, line },
                bounds: shaped_line_bounds(record, line),
            }));
        }
        lines
    }

    /// The line an offset was drawn on, and where a caret there goes.
    fn place(&self, offset: usize) -> Option<(VisualLine, Bounds<Pixels>)> {
        let row = self.document.line_of(offset);
        if let Some(record) = self.row_layouts.get(&row) {
            let index = offset - self.document.rows()[row].source.start;
            let index = index.min(record.line.len());
            let at = record.line.position_for_index(index, record.line_height)?;
            let line = (f32::from(at.y) / f32::from(record.line_height)).round() as usize;
            let caret = Bounds::new(record.bounds.origin + at, size(px(2.0), record.line_height));
            let line = VisualLine {
                text: LineText::Row { row, line },
                bounds: shaped_line_bounds(record, line),
            };
            return Some((line, caret));
        }

        let (flow, record) = self
            .flows
            .iter()
            .enumerate()
            .min_by_key(|(_, record)| record.layout.distance(offset))?;
        let (line, caret) = record.layout.caret_line(offset)?;
        let bounds = record.layout.line_bounds().nth(line)?;
        let line = VisualLine {
            text: LineText::Flow { flow, line },
            bounds: bounds + record.bounds.origin,
        };
        Some((line, caret + record.bounds.origin))
    }

    /// The offset closest to `x` on a line.
    fn offset_on(&self, line: LineText, x: Pixels) -> Option<usize> {
        match line {
            LineText::Flow { flow, line } => {
                let record = self.flows.get(flow)?;
                let x = x - record.bounds.left();
                record.layout.source_on_line(line, x)
            }
            LineText::Row { row, line } => {
                let record = self.row_layouts.get(&row)?;
                let y = record.line_height * (line as f32 + 0.5);
                self.row_offset(row, record, point(x - record.bounds.left(), y))
            }
        }
    }

    fn row_offset(
        &self,
        row: usize,
        record: &TextLayoutRecord,
        local: Point<Pixels>,
    ) -> Option<usize> {
        let source = &self.document.rows().get(row)?.source;
        let line = &record.line;
        let (Ok(mut index) | Err(mut index)) =
            line.closest_index_for_position(local, record.line_height);
        if index == line.len() {
            // Only the last visual line gets here, and it may have wrapped.
            let end = line.position_for_index(index, record.line_height)?;
            let shape = &line.unwrapped_layout;
            index = closest_index(shape, shape.width - (end.x - local.x));
        }
        Some((source.start + index).min(source.end))
    }

    /// The source a line shows, with the hidden markers at either end of it.
    fn line_source(&self, text: LineText) -> Option<Range<usize>> {
        match text {
            LineText::Flow { flow, line } => {
                let layout = &self.flows.get(flow)?.layout;
                let shown = layout.line_source(line)?;
                let above = line
                    .checked_sub(1)
                    .and_then(|line| layout.line_source(line));
                let below = layout.line_source(line + 1);
                let content = self.document.reach(shown.start).start;
                let start = if above.is_none_or(|above| above.end < content) {
                    content.min(shown.start)
                } else {
                    shown.start
                };
                let content = self.document.reach(shown.end).end;
                let end = if below.is_none_or(|below| below.start > content) {
                    content.max(shown.end)
                } else {
                    shown.end
                };
                Some(start..end)
            }
            LineText::Row { row, line } => {
                let start = self.offset_on(text, px(-1.0e5))?;
                let end = self.offset_on(text, px(1.0e5))?;
                // The end of a wrapped line is the start of the next one, so
                // the caret has to stop just short of it.
                let wrapped = line + 1 < shaped_lines(self.row_layouts.get(&row)?);
                Some(
                    start..if wrapped {
                        self.document.caret_left(end)
                    } else {
                        end
                    },
                )
            }
        }
    }

    /// Where a caret at `offset` is in the window.
    pub(super) fn caret_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        self.place(offset).map(|(_, caret)| caret)
    }

    /// The offset under a point, or nearest to it when the point is no further
    /// than `reach` from some text.
    fn hit(&self, position: Point<Pixels>, reach: f32) -> Option<usize> {
        let shaped = (self.row_layouts.iter())
            .map(|(row, record)| (distance(&record.bounds, position), *row, record))
            .min_by(|(a, ..), (b, ..)| a.total_cmp(b));
        let flow = self
            .flows
            .iter()
            .map(|record| (distance(&record.bounds, position), record))
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        let nearer = match (&shaped, &flow) {
            (Some((shaped, ..)), Some((flow, _))) => shaped <= flow,
            _ => shaped.is_some(),
        };
        if nearer {
            let (away, row, record) = shaped?;
            return (away < reach)
                .then(|| self.row_offset(row, record, position - record.bounds.origin))?;
        }
        let (away, record) = flow?;
        (away < reach).then(|| {
            let local = position - record.bounds.origin;
            record.layout.source_for_point(local)
        })?
    }

    pub(super) fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        self.hit(position, f32::MAX).unwrap_or(self.editor.caret)
    }

    /// A click in the space between blocks goes to the text nearest to it, and
    /// one below the last goes to the end. Whatever has a use for a click stops
    /// it before here.
    pub(super) fn on_page_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let below = self
            .visual_lines()
            .iter()
            .all(|line| line.bounds.bottom() < event.position.y);
        let offset = if below {
            self.document.text_end()
        } else {
            self.offset_for_position(event.position)
        };
        self.press(offset, event, window, cx);
    }

    /// A click on a block. `fallback` is where the block starts, for a click
    /// that is on none of its text.
    pub(crate) fn on_block_mouse_down(
        &mut self,
        fallback: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.hit(event.position, CLICK_REACH).unwrap_or(fallback);
        self.press(offset, event, window, cx);
    }

    pub(crate) fn on_cell_mouse_down(
        &mut self,
        position: CellPosition,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.cell_source(position);
        let offset = self.hit(event.position, CLICK_REACH);
        let offset = match (source, offset) {
            (Some(cell), Some(offset)) => offset.clamp(cell.start, cell.end),
            (Some(cell), None) => cell.start,
            (None, _) => return,
        };
        self.press(offset, event, window, cx);
    }

    fn press(
        &mut self,
        offset: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only.is_some() {
            return;
        }
        cx.stop_propagation();
        self.focus(window);
        self.document.break_undo_group();
        self.editor.marked = None;
        self.editor.dragging = true;
        self.typed = false;
        let grain = match event.click_count {
            0 | 1 => Grain::Character,
            2 => Grain::Word,
            _ => Grain::Paragraph,
        };
        let offset = if grain == Grain::Character {
            self.document.caret_stop(offset)
        } else {
            self.press.offset
        };
        if event.modifiers.shift {
            self.editor.select_to(offset);
            let anchor = self.editor.anchor;
            self.press = Press {
                offset,
                origin: anchor..anchor,
                pointer: event.position,
                ..Press::default()
            };
        } else {
            let origin = self.grain_at(grain, offset);
            self.editor.move_to(origin.end);
            self.editor.anchor = origin.start;
            self.press = Press {
                grain,
                offset,
                origin,
                pointer: event.position,
            };
        }
        self.refresh_active();
        cx.notify();
    }

    /// What one click, or two or three, selects at an offset.
    fn grain_at(&self, grain: Grain, offset: usize) -> Range<usize> {
        let document = &self.document;
        let line = document.line_of(offset);
        let cell = document.cell_at_offset(offset);
        let cell = cell.and_then(|position| self.cell_source(position));
        let code = document
            .rows()
            .get(line)
            .is_some_and(|row| matches!(row.kind, RowKind::Code | RowKind::Fence));
        match grain {
            Grain::Character => offset..offset,
            Grain::Word => {
                let line = document.content_start(line)..document.rows()[line].source.end;
                let line = cell.unwrap_or(line);
                let text = &document.source()[line.clone()];
                let word = word_at(text, offset.saturating_sub(line.start));
                line.start + word.start..line.start + word.end
            }
            Grain::Paragraph => {
                if let Some(cell) = cell {
                    return cell;
                }
                let line = document.content_start(line)..document.text_end_of(line);
                let flow = match self.place(offset) {
                    Some((line, _)) if !code => match line.text {
                        LineText::Flow { flow, .. } => self.flows.get(flow),
                        LineText::Row { .. } => None,
                    },
                    _ => None,
                };
                let Some(shown) = flow.and_then(|record| record.layout.source()) else {
                    return line;
                };
                let first = document.content_start(document.line_of(shown.start));
                let last = document.text_end_of(document.line_of(shown.end));
                first.min(line.start)..last.max(line.end)
            }
        }
    }

    /// Carry a drag on to the pointer.
    pub(super) fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.press.pointer = position;
        let offset = self.offset_for_position(position);
        let reached = self.grain_at(self.press.grain, offset);
        let origin = &self.press.origin;
        let (anchor, caret) = if reached.start < origin.start {
            (origin.end, reached.start)
        } else {
            (origin.start, reached.end.max(origin.end))
        };
        self.editor.select_to(caret);
        self.editor.anchor = anchor;
        self.refresh_active();
        cx.notify();
        self.scroll_drag(cx);
    }

    /// Scroll while a drag is held at the edge of the window.
    fn scroll_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag_scroll.is_some() || !self.editor.dragging {
            return;
        }
        let view = self.scroll.bounds();
        let y = self.press.pointer.y;
        let over = (y - (view.bottom() - px(DRAG_EDGE))).max(px(0.0))
            + (y - (view.top() + px(DRAG_EDGE))).min(px(0.0));
        if !self.scroll_by(over.clamp(px(-DRAG_SPEED), px(DRAG_SPEED))) {
            return;
        }
        cx.notify();
        self.drag_scroll = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            let _ = view.update(cx, |view, cx| {
                view.drag_scroll = None;
                if view.editor.dragging {
                    view.drag_to(view.press.pointer, cx);
                }
            });
        }));
    }

    pub(super) fn release(&mut self, cx: &mut Context<Self>) {
        if self.editor.dragging {
            self.editor.dragging = false;
            self.settle();
            cx.notify();
        }
    }

    /// Move the page up by `distance`, as far as it goes. Returns whether it
    /// moved.
    fn scroll_by(&mut self, distance: Pixels) -> bool {
        let offset = self.scroll.offset();
        let lowest = -self.scroll.max_offset().height.max(px(0.0));
        let y = (offset.y - distance).clamp(lowest, px(0.0));
        let moves = (y - offset.y).abs() > px(0.5);
        if moves {
            self.scroll.set_offset(point(offset.x, y));
        }
        moves
    }

    /// Take note of where the caret was painted, and bring it into view if a
    /// key has just moved it. `beside` scrolls the text sideways, if it can.
    pub(crate) fn record_caret(
        &mut self,
        caret: Bounds<Pixels>,
        beside: Option<&ScrollHandle>,
        cx: &mut Context<Self>,
    ) {
        if !std::mem::take(&mut self.follow_caret) {
            return;
        }
        let view = self.scroll.bounds();
        let margin = px(CARET_MARGIN).min(view.size.height / 4.0);
        let over = (caret.bottom() + margin - view.bottom()).max(px(0.0))
            + (caret.top() - margin - view.top()).min(px(0.0));
        let mut moved = self.scroll_by(over);
        if let Some(handle) = beside {
            let view = handle.bounds();
            let margin = px(CARET_MARGIN).min(view.size.width / 4.0);
            let over = (caret.right() + margin - view.right()).max(px(0.0))
                + (caret.left() - margin - view.left()).min(px(0.0));
            let offset = handle.offset();
            let furthest = -handle.max_offset().width.max(px(0.0));
            let x = (offset.x - over).clamp(furthest, px(0.0));
            if (x - offset.x).abs() > px(0.5) {
                handle.set_offset(point(x, offset.y));
                moved = true;
            }
        }
        if moved {
            // Asking for another frame does nothing while this one is drawn.
            let view = cx.entity_id();
            cx.defer(move |cx| cx.notify(view));
        }
    }
}

fn shaped_lines(record: &TextLayoutRecord) -> usize {
    let height = record.line.size(record.line_height).height;
    (f32::from(height) / f32::from(record.line_height)).round() as usize
}

fn shaped_line_bounds(record: &TextLayoutRecord, line: usize) -> Bounds<Pixels> {
    let top = record.line_height * line as f32;
    Bounds::new(
        record.bounds.origin + point(px(0.0), top),
        size(record.bounds.size.width, record.line_height),
    )
}
