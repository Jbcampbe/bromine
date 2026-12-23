//! What the user has marked, and how the keyboard and the pointer extend it.

use std::ops::Range;

use super::*;

/// One cell by where it is drawn: a view position and a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CellAt {
    pub position: usize,
    pub column: usize,
}

/// What the user has marked, in a spreadsheet's terms.
///
/// Rows and columns are held as the thing that was clicked rather than as a
/// rectangle of cells, because that is what copying and the row and column edits
/// act on. The anchor is where a mark began and stays put while the head moves,
/// so either end can be the smaller one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Selection {
    #[default]
    None,
    Cells {
        anchor: CellAt,
        head: CellAt,
    },
    Rows {
        anchor: usize,
        head: usize,
    },
    Columns {
        anchor: usize,
        head: usize,
    },
}

impl Selection {
    pub fn cell(position: usize, column: usize) -> Self {
        let at = CellAt { position, column };
        Self::Cells {
            anchor: at,
            head: at,
        }
    }

    pub fn row(position: usize) -> Self {
        Self::Rows {
            anchor: position,
            head: position,
        }
    }

    pub fn column(column: usize) -> Self {
        Self::Columns {
            anchor: column,
            head: column,
        }
    }

    pub fn is_none(self) -> bool {
        self == Self::None
    }

    /// The cell a mark began at, which is the one Enter edits.
    pub fn anchor(self) -> Option<CellAt> {
        let (position, column) = match self {
            Self::None => return None,
            Self::Cells { anchor, .. } => return Some(anchor),
            Self::Rows { anchor, .. } => (anchor, 0),
            Self::Columns { anchor, .. } => (0, anchor),
        };
        Some(CellAt { position, column })
    }

    /// The marked view positions, out of `total` visible rows.
    pub fn positions(self, total: usize) -> Range<usize> {
        let range = match self {
            Self::None => 0..0,
            Self::Cells { anchor, head } => span(anchor.position, head.position),
            Self::Rows { anchor, head } => span(anchor, head),
            Self::Columns { .. } => 0..total,
        };
        range.start.min(total)..range.end.min(total)
    }

    /// The marked columns, out of `total`.
    pub fn columns(self, total: usize) -> Range<usize> {
        let range = match self {
            Self::None => 0..0,
            Self::Cells { anchor, head } => span(anchor.column, head.column),
            Self::Rows { .. } => 0..total,
            Self::Columns { anchor, head } => span(anchor, head),
        };
        range.start.min(total)..range.end.min(total)
    }
}

/// Both ends included, whichever way round they are.
fn span(a: usize, b: usize) -> Range<usize> {
    a.min(b)..a.max(b) + 1
}

/// Which kind of mark the pointer is dragging out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkDrag {
    Cells,
    Rows,
    Columns,
}

impl CsvGrid {
    pub(super) fn marked_positions(&self) -> Range<usize> {
        self.selection.positions(self.view.len())
    }

    pub(super) fn marked_columns(&self) -> Range<usize> {
        self.selection.columns(self.column_count())
    }

    /// The table rows behind the marked positions, in the order they are drawn.
    pub(super) fn marked_rows(&self) -> Vec<usize> {
        self.view.indices()[self.marked_positions()].to_vec()
    }

    /// Whether the cell at this position and column is inside the mark.
    pub(super) fn cell_is_selected(&self, position: usize, column: usize) -> bool {
        self.marked_positions().contains(&position) && self.marked_columns().contains(&column)
    }

    /// Whether this is the cell the mark began at, rather than one that merely
    /// sits inside it. The two get different washes so the cell Enter would edit
    /// stays visible. A marked row or column has no such cell.
    pub(super) fn cell_is_focused(&self, position: usize, column: usize) -> bool {
        matches!(
            self.selection,
            Selection::Cells { anchor, .. } if anchor == CellAt { position, column }
        )
    }

    /// Mark the row a row number was pressed for, or extend the mark to it.
    pub(super) fn mark_row(&mut self, position: usize, extend: bool, cx: &mut Context<Self>) {
        self.commit(cx);
        let anchor = match self.selection.anchor() {
            Some(anchor) if extend => anchor.position,
            _ => position,
        };
        self.selection = Selection::Rows {
            anchor,
            head: position,
        };
        self.mark_drag = Some(MarkDrag::Rows);
        cx.notify();
    }

    /// Mark the column a letter was pressed for, or extend the mark to it.
    pub(super) fn mark_column(&mut self, column: usize, extend: bool, cx: &mut Context<Self>) {
        self.commit(cx);
        let anchor = match self.selection.anchor() {
            Some(anchor) if extend => anchor.column,
            _ => column,
        };
        self.selection = Selection::Columns {
            anchor,
            head: column,
        };
        self.mark_drag = Some(MarkDrag::Columns);
        cx.notify();
    }

    /// Mark one cell, or extend the mark to it.
    pub(super) fn mark_cell(
        &mut self,
        position: usize,
        column: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let head = CellAt { position, column };
        let anchor = match self.selection.anchor() {
            Some(anchor) if extend => anchor,
            _ => head,
        };
        self.selection = Selection::Cells { anchor, head };
        self.mark_drag = Some(MarkDrag::Cells);
        cx.notify();
    }

    /// Stretch the mark to the element under a dragging pointer.
    ///
    /// The release can happen outside the window, where nothing hears it, so a
    /// move without the button down ends the drag as well.
    pub(super) fn drag_mark(
        &mut self,
        kind: MarkDrag,
        target: CellAt,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.mark_drag != Some(kind) {
            return;
        }
        if !event.dragging() {
            self.mark_drag = None;
            return;
        }
        let before = self.selection;
        match &mut self.selection {
            Selection::Cells { head, .. } if kind == MarkDrag::Cells => *head = target,
            Selection::Rows { head, .. } if kind == MarkDrag::Rows => *head = target.position,
            Selection::Columns { head, .. } if kind == MarkDrag::Columns => *head = target.column,
            _ => return,
        }
        if self.selection != before {
            cx.notify();
        }
    }

    pub(super) fn mark_everything(&mut self, cx: &mut Context<Self>) {
        let (rows, columns) = (self.view.len(), self.column_count());
        if rows == 0 || columns == 0 {
            return;
        }
        self.selection = Selection::Cells {
            anchor: CellAt {
                position: 0,
                column: 0,
            },
            head: CellAt {
                position: rows - 1,
                column: columns - 1,
            },
        };
        cx.notify();
    }

    /// Move the mark one cell, turning any other kind of mark into a cell.
    pub(super) fn move_selection(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let (rows, columns) = (self.view.len(), self.column_count());
        if rows == 0 || columns == 0 {
            return;
        }
        let from = self.selection.anchor().unwrap_or(CellAt {
            position: 0,
            column: 0,
        });
        let position = step(from.position, dy, rows);
        let column = step(from.column, dx, columns);
        self.selection = Selection::cell(position, column);
        self.reveal(position, column);
        cx.notify();
    }

    /// Move the far end of the mark, keeping where it began.
    pub(super) fn extend_selection(&mut self, dx: isize, dy: isize, cx: &mut Context<Self>) {
        let (rows, columns) = (self.view.len(), self.column_count());
        if rows == 0 || columns == 0 {
            return;
        }
        match &mut self.selection {
            Selection::None => return self.move_selection(0, 0, cx),
            Selection::Cells { head, .. } => {
                head.position = step(head.position, dy, rows);
                head.column = step(head.column, dx, columns);
                let head = *head;
                self.reveal(head.position, head.column);
            }
            Selection::Rows { head, .. } => {
                *head = step(*head, dy, rows);
                let head = *head;
                self.reveal_row(head);
            }
            Selection::Columns { head, .. } => {
                *head = step(*head, dx, columns);
                let head = *head;
                self.reveal_column(head);
            }
        }
        cx.notify();
    }

    /// Mark the rectangle a bulk edit wrote, wherever its rows are drawn now.
    ///
    /// Sorting and filtering can scatter or hide the rows an edit touched. When
    /// they no longer sit together there is no rectangle to mark, so the mark
    /// falls back to the first of them that still shows.
    pub(super) fn mark_written(&mut self, rows: &[usize], columns: Range<usize>) {
        let written: std::collections::HashSet<usize> = rows.iter().copied().collect();
        let positions: Vec<usize> = self
            .view
            .indices()
            .iter()
            .enumerate()
            .filter_map(|(position, row)| written.contains(row).then_some(position))
            .collect();
        let (Some(&first), Some(&last)) = (positions.first(), positions.last()) else {
            self.selection = Selection::None;
            return;
        };
        if columns.is_empty() {
            self.selection = Selection::None;
            return;
        }
        let together = positions.len() == rows.len() && last - first + 1 == positions.len();
        self.selection = if together {
            Selection::Cells {
                anchor: CellAt {
                    position: first,
                    column: columns.start,
                },
                head: CellAt {
                    position: last,
                    column: columns.end - 1,
                },
            }
        } else {
            Selection::cell(first, columns.start)
        };
    }

    /// Scroll just far enough to show a cell.
    pub(super) fn reveal(&mut self, position: usize, column: usize) {
        self.reveal_row(position);
        self.reveal_column(column);
    }

    fn reveal_row(&mut self, position: usize) {
        let viewport = f32::from(self.body_scroll.bounds().size.height);
        let content = self.view.len() as f32 * ROW_HEIGHT;
        let top = position as f32 * ROW_HEIGHT;
        let mut offset = self.body_scroll.offset();
        offset.y = px(revealed(
            f32::from(offset.y),
            viewport,
            content,
            top,
            ROW_HEIGHT,
        ));
        self.scroll_to(offset);
    }

    pub(super) fn reveal_column(&mut self, column: usize) {
        let viewport = f32::from(self.body_scroll.bounds().size.width);
        let left: f32 = self.column_widths.iter().take(column).sum();
        let width = self.column_widths.get(column).copied().unwrap_or_default();
        let mut offset = self.body_scroll.offset();
        offset.x = px(revealed(
            f32::from(offset.x),
            viewport,
            self.total_width(),
            left,
            width,
        ));
        self.scroll_to(offset);
    }

    /// Scroll the rows, taking the header and the row numbers along on the one
    /// axis each of them shares.
    pub(super) fn scroll_to(&self, offset: Point<Pixels>) {
        self.header_scroll.set_offset(point(offset.x, px(0.0)));
        self.gutter_scroll.set_offset(point(px(0.0), offset.y));
        self.body_scroll.set_offset(offset);
    }
}

/// One step along an axis of `count` items, stopping at the ends.
fn step(from: usize, by: isize, count: usize) -> usize {
    from.saturating_add_signed(by).min(count - 1)
}

/// The scroll offset that shows an item, as close to `offset` as possible.
///
/// Offsets are zero or negative, the way a `ScrollHandle` counts them. An item
/// larger than the viewport shows its start.
fn revealed(offset: f32, viewport: f32, content: f32, start: f32, length: f32) -> f32 {
    if viewport <= 0.0 {
        // Nothing has been laid out yet, so nothing can be out of view.
        return offset;
    }
    let shown = offset.min(viewport - start - length).max(-start);
    shown.clamp(-(content - viewport).max(0.0), 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revealing_scrolls_only_as_far_as_it_must() {
        // A 100 px window over 1000 px of 10 px items.
        assert_eq!(revealed(0.0, 100.0, 1000.0, 50.0, 10.0), 0.0);
        assert_eq!(revealed(0.0, 100.0, 1000.0, 100.0, 10.0), -10.0);
        assert_eq!(revealed(-500.0, 100.0, 1000.0, 40.0, 10.0), -40.0);
        assert_eq!(revealed(0.0, 100.0, 1000.0, 990.0, 10.0), -900.0);
        assert_eq!(revealed(0.0, 100.0, 1000.0, 200.0, 300.0), -200.0);
        assert_eq!(revealed(-7.0, 0.0, 1000.0, 500.0, 10.0), -7.0);
    }

    #[test]
    fn a_mark_covers_the_same_cells_whichever_end_it_began_at() {
        let (a, b) = (
            CellAt {
                position: 4,
                column: 1,
            },
            CellAt {
                position: 2,
                column: 3,
            },
        );
        for (anchor, head) in [(a, b), (b, a)] {
            let mark = Selection::Cells { anchor, head };
            assert_eq!(mark.positions(10), 2..5);
            assert_eq!(mark.columns(10), 1..4);
        }
        assert_eq!(Selection::column(1).positions(3), 0..3);
        assert_eq!(Selection::row(1).columns(4), 0..4);
        assert!(Selection::None.positions(3).is_empty());
    }
}
