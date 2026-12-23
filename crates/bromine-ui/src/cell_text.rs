//! Measuring and styling one line of cell text.
//!
//! Shared by the grid's cell editor and [`crate::text_field`], which draw the
//! same font at the same size and have to agree on where a caret goes.

use std::ops::Range;

use gpui::{TextRun, TextSystem, font, px};

use crate::theme;

/// The font size of cell values, in pixels.
///
/// Column widths are measured from text, so the size has to be a number this
/// module owns rather than one inherited from the rem scale: measuring at one
/// size and drawing at another would size every column wrong.
pub(crate) const CELL_FONT_SIZE: f32 = 13.0;

/// Measures cell text the way the grid draws it: one character at a time in the
/// monospace cell font.
///
/// Resolving the font once and reusing the id keeps a per-frame caret
/// measurement cheap, which is the only measurement an edit session adds.
pub(crate) struct CellMetrics<'a> {
    text_system: &'a TextSystem,
    font_id: gpui::FontId,
}

impl<'a> CellMetrics<'a> {
    pub(crate) fn new(text_system: &'a TextSystem) -> Self {
        let font_id = text_system.resolve_font(&font(theme::monospace()));
        Self {
            text_system,
            font_id,
        }
    }

    pub(crate) fn advance(&self, ch: char) -> f32 {
        let ch = if ch.is_control() { ' ' } else { ch };
        self.text_system
            .advance(self.font_id, px(CELL_FONT_SIZE), ch)
            .map(|size| f32::from(size.width))
            .unwrap_or(0.0)
    }

    pub(crate) fn prefix_width(&self, text: &str) -> f32 {
        text.chars().map(|ch| self.advance(ch)).sum()
    }

    /// The byte offset nearest the horizontal position `x` inside `text`.
    pub(crate) fn offset_for_x(&self, text: &str, x: f32) -> usize {
        let mut edge = 0.0;
        for (index, ch) in text.char_indices() {
            let width = self.advance(ch);
            if x < edge + width / 2.0 {
                return index;
            }
            edge += width;
        }
        text.len()
    }
}

/// The nearest byte boundary at or before `offset`.
pub(crate) fn clamp_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while offset > 0 && !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// A byte range clamped to the text and to character boundaries.
pub(crate) fn clamp_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = clamp_boundary(text, range.start);
    let end = clamp_boundary(text, range.end.max(start));
    start..end
}

/// Split `text` into runs so the selection is washed and a composition is
/// underlined, without changing the bytes.
///
/// `StyledText` asserts that the runs cover the text exactly, so the boundaries
/// of the selection and the composition are the only places a run may start.
pub(crate) fn text_runs(
    text: &str,
    selection: Range<usize>,
    marked: Option<Range<usize>>,
) -> Vec<TextRun> {
    let mut boundaries = vec![0, text.len(), selection.start, selection.end];
    if let Some(marked) = &marked {
        boundaries.push(marked.start);
        boundaries.push(marked.end);
    }
    boundaries.retain(|edge| *edge <= text.len());
    boundaries.sort_unstable();
    boundaries.dedup();

    let font = font(theme::monospace());
    boundaries
        .windows(2)
        .filter_map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            if start == end {
                return None;
            }
            let selected =
                !selection.is_empty() && start >= selection.start && end <= selection.end;
            let composing = marked
                .as_ref()
                .is_some_and(|marked| start >= marked.start && end <= marked.end);
            Some(TextRun {
                len: end - start,
                font: font.clone(),
                color: theme::text(),
                background_color: selected.then(theme::selection),
                underline: composing.then(|| gpui::UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(theme::accent()),
                    wavy: false,
                }),
                strikethrough: None,
            })
        })
        .collect()
}
