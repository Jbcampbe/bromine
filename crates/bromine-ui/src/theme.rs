//! The palette.
//!
//! Every colour the UI draws lives here, so restyling is a one-file change and
//! the views stay about layout. Values are written as `hsla` rather than hex so
//! they can be nudged by eye without a conversion step.

use std::sync::Arc;

use bromine_core::{AlertKind, Token};
use gpui::{Font, FontFeatures, Hsla, font, hsla};

/// The window behind everything else.
pub fn background() -> Hsla {
    hsla(0.611, 0.08, 0.10, 1.0)
}

/// Bars and headers that sit above the background.
pub fn surface() -> Hsla {
    hsla(0.611, 0.08, 0.145, 1.0)
}

/// A surface that is currently doing something, such as a sorted column header.
pub fn surface_active() -> Hsla {
    hsla(0.611, 0.10, 0.20, 1.0)
}

/// Every second data row, so long rows stay readable across.
pub fn row_alternate() -> Hsla {
    hsla(0.611, 0.08, 0.125, 1.0)
}

/// Lines between major regions.
pub fn border() -> Hsla {
    hsla(0.611, 0.08, 0.22, 1.0)
}

/// Lines between cells, which should be quieter than region borders.
pub fn border_subtle() -> Hsla {
    hsla(0.611, 0.08, 0.175, 1.0)
}

/// Body text.
pub fn text() -> Hsla {
    hsla(0.611, 0.10, 0.88, 1.0)
}

/// Labels and secondary counts.
pub fn text_muted() -> Hsla {
    hsla(0.611, 0.07, 0.58, 1.0)
}

/// Markdown's own punctuation, shown beside the caret. It is there to be edited
/// rather than read.
pub fn marker() -> Hsla {
    hsla(0.611, 0.07, 0.46, 1.0)
}

/// Emphasis, such as the sorted column.
pub fn accent() -> Hsla {
    hsla(0.55, 0.70, 0.65, 1.0)
}

/// Something the user needs to know about the data itself.
pub fn warning() -> Hsla {
    hsla(0.09, 0.80, 0.62, 1.0)
}

/// The scrollbar thumbs. Quiet enough to ignore until it is looked for, but
/// present enough to find.
pub fn scrollbar() -> Hsla {
    hsla(0.611, 0.08, 0.34, 1.0)
}

/// The wash behind a marked cell, row, or column. Translucent so the row's own
/// background and the alternating stripes still read through it.
pub fn selection() -> Hsla {
    hsla(0.55, 0.70, 0.65, 0.16)
}

/// The wash behind the one cell that was clicked, which has to stand out from
/// the row or column it sits in.
pub fn selection_strong() -> Hsla {
    hsla(0.55, 0.70, 0.65, 0.30)
}

/// The wash behind selected prose. Unlike a marked cell it is drawn under the
/// text, so it can be strong enough to see at a glance.
pub fn selection_text() -> Hsla {
    hsla(0.55, 0.60, 0.50, 0.38)
}

/// The wash behind inline code and fenced code blocks.
pub fn code_surface() -> Hsla {
    hsla(0.611, 0.08, 0.16, 1.0)
}

/// The vertical bar beside a blockquote.
pub fn quote_bar() -> Hsla {
    hsla(0.611, 0.08, 0.30, 1.0)
}

/// The box standing in for an image that cannot be shown.
pub fn image_placeholder() -> Hsla {
    hsla(0.611, 0.08, 0.13, 1.0)
}

/// Text marked with `<mark>`.
pub fn highlight() -> Hsla {
    hsla(0.12, 0.70, 0.45, 0.35)
}

/// The colour of one kind of code token.
pub fn code_token(token: Token) -> Hsla {
    match token {
        Token::Plain => text(),
        Token::Comment => text_muted(),
        Token::String => hsla(0.57, 0.90, 0.80, 1.0),
        Token::Keyword => hsla(0.01, 0.95, 0.72, 1.0),
        Token::Constant => hsla(0.58, 0.95, 0.74, 1.0),
        Token::Function => hsla(0.74, 0.85, 0.80, 1.0),
        Token::Tag | Token::Inserted => hsla(0.36, 0.60, 0.66, 1.0),
        Token::Variable => hsla(0.08, 0.95, 0.67, 1.0),
        Token::Deleted => hsla(0.01, 0.95, 0.80, 1.0),
    }
}

/// The bar, icon, and title of a GitHub alert.
pub fn alert(kind: AlertKind) -> Hsla {
    match kind {
        AlertKind::Note => hsla(0.59, 0.85, 0.62, 1.0),
        AlertKind::Tip => hsla(0.36, 0.55, 0.50, 1.0),
        AlertKind::Important => hsla(0.72, 0.85, 0.72, 1.0),
        AlertKind::Warning => hsla(0.11, 0.70, 0.50, 1.0),
        AlertKind::Caution => hsla(0.01, 0.90, 0.63, 1.0),
    }
}

/// The font for prose in the Markdown view: the system font, which is also
/// the first choice in GitHub's stylesheet.
pub fn prose_font() -> &'static str {
    ".SystemUIFont"
}

/// [`prose_font`] as a font to shape text with.
pub fn prose() -> Font {
    font(prose_font())
}

/// Figures that all take the same width.
pub fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

/// The font emoji are drawn with.
pub fn emoji() -> Font {
    font("Apple Color Emoji")
}

/// [`monospace`] as a font to shape text with.
pub fn code() -> Font {
    font(monospace())
}

/// The font for cell values and column headers.
///
/// Values are monospaced so digit columns line up and can be compared by eye.
/// Chrome stays in the system font, which is easier to read at small sizes.
/// Menlo ships with macOS; GPUI falls back to its default if it is missing.
pub fn monospace() -> &'static str {
    "Menlo"
}
