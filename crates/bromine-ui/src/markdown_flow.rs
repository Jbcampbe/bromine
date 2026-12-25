//! Inline layout: text in mixed sizes with images among the words.
//!
//! GPUI shapes a line of text in one size and has no inline boxes, so a row of
//! badges, a `<kbd>` in a sentence, or a line of small inline code cannot be a
//! text element. This is a small line breaker over GPUI's shaper. It places
//! words and images on lines by the same rules a browser does (baseline
//! alignment, collapsible space at line ends, floats at the sides) and keeps
//! the source range of every piece, which is what turns a click into a caret.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use bromine_core::{
    Alignment, CodeBlock, Flow, ImagePlace, Inline, InlineImage, InlineStyle, Length, Script,
};
use gpui::{
    App, Bounds, Corners, Element, ElementId, Entity, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, LineLayout, Pixels, Point, ScrollHandle, ShapedLine,
    SharedString, StrikethroughStyle, Style, TextRun, UnderlineStyle, Window, fill, point, px,
    size,
};

use crate::markdown_image::{ImageRequest, ImageState, LoadedImage, image_state};
use crate::markdown_view::MarkdownView;
use crate::theme;

/// Code is set at 85% of the text around it, as in GitHub's stylesheet.
const CODE_SCALE: f32 = 0.85;
pub(crate) const CODE_FONT_SIZE: f32 = 13.6;
pub(crate) const CODE_LINE_HEIGHT: f32 = CODE_FONT_SIZE * 1.45;

/// A code fence is written in the padding around the code, so that showing it
/// takes no room.
const FENCE_FONT_SIZE: f32 = 11.0;
pub(crate) const FENCE_HEIGHT: f32 = 16.0;

/// How far a selection reaches past the end of a line it goes on from.
const SELECTED_LINE_BREAK: f32 = 6.0;

/// The space between a floated image and the text beside it.
const FLOAT_GAP: f32 = 20.0;

/// The typography a flow starts from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlowStyle {
    pub font_size: f32,
    pub line_height: f32,
    pub bold: bool,
    /// Code in a heading is as large as the heading.
    pub heading: bool,
    /// Figures of equal width, which GitHub uses throughout its tables.
    pub tabular: bool,
    pub color: Hsla,
}

impl FlowStyle {
    pub fn body() -> Self {
        Self {
            font_size: 16.0,
            line_height: 24.0,
            bold: false,
            heading: false,
            tabular: false,
            color: theme::text(),
        }
    }

    pub fn heading(level: u8, inherited: Self) -> Self {
        let font_size = match level {
            1 => 32.0,
            2 => 24.0,
            3 => 20.0,
            4 => 16.0,
            5 => 14.0,
            _ => 13.6,
        };
        Self {
            font_size,
            line_height: font_size * 1.25,
            bold: true,
            heading: true,
            tabular: inherited.tabular,
            color: if level == 6 {
                theme::text_muted()
            } else {
                inherited.color
            },
        }
    }
}

/// An image hanging at the side of the text, relative to the flow's top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Float {
    pub right: bool,
    pub width: f32,
    pub bottom: f32,
}

/// Everything besides the content that decides how a flow is laid out.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FlowConstraints {
    pub width: f32,
    pub style: FlowStyle,
    pub floats: Vec<Float>,
}

/// The narrowest and widest a flow can usefully be, for sizing table columns.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Intrinsic {
    pub min: f32,
    pub max: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct FlowLayout {
    pieces: Vec<Piece>,
    lines: Vec<Range<f32>>,
    pub width: f32,
    pub height: f32,
    /// Floats that reach below the last line, relative to the flow's top.
    pub floats: Vec<Float>,
    caret_height: f32,
    /// How far past the text's width the caret can stand. A table column is as
    /// wide as its widest text, so a space typed after that is in the padding.
    caret_room: f32,
}

#[derive(Debug, Clone)]
struct Piece {
    content: Content,
    bounds: Bounds<Pixels>,
    line: usize,
    source: Range<usize>,
    /// The width of a space after the piece that is not drawn, because it ends
    /// the line. The caret can still be after it.
    space: f32,
}

// Almost every piece is text, so boxing it would cost an allocation per word to
// save room in the few that are not.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
enum Content {
    Text {
        shaped: ShapedLine,
        length: usize,
        backdrop: Backdrop,
        /// How far the glyphs start inside the backdrop.
        inset: f32,
    },
    Image(LoadedImage),
    /// Room held for an image that has not arrived.
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Backdrop {
    None,
    Code,
    Keyboard,
    Mark,
    /// The outline around the label of an image that could not be loaded.
    Missing,
}

/// A word, an image, or a forced line break, before it has a place.
struct Atom {
    kind: AtomKind,
    width: f32,
    /// The space after the word, which vanishes at a line end.
    space: f32,
    /// Whether a line may end after this atom.
    breakable: bool,
}

enum AtomKind {
    Word { run: usize, text: Range<usize> },
    Image(usize),
    Break,
}

/// A stretch of text in one style, shaped as a whole to measure its words.
struct ShapedRun {
    text: String,
    source: Range<usize>,
    shaped: ShapedLine,
    style: RunStyle,
}

#[derive(Clone)]
struct RunStyle {
    text_run: TextRun,
    font_size: f32,
    /// How far the baseline moves up from the line's.
    raise: f32,
    backdrop: Backdrop,
    padding: f32,
}

struct PlacedImage<'a> {
    image: &'a InlineImage,
    state: ImageState,
    width: f32,
    height: f32,
}

struct Atoms<'a> {
    atoms: Vec<Atom>,
    /// The last two characters, while no image or break has followed them.
    tail: Option<(Option<char>, char)>,
    runs: Vec<ShapedRun>,
    images: Vec<PlacedImage<'a>>,
}

/// The image states a layout was made with, to notice when one has changed.
pub(crate) fn image_signature(flow: &Flow, window: &mut Window, cx: &mut App) -> Vec<u8> {
    flow.inlines
        .iter()
        .filter_map(|inline| match inline {
            Inline::Image(image) => {
                let request = ImageRequest::new(&image.location);
                Some(match image_state(request.as_ref(), window, cx) {
                    ImageState::Loading => 0,
                    ImageState::Failed => 1,
                    ImageState::Ready(_) => 2,
                })
            }
            _ => None,
        })
        .collect()
}

/// The size to draw an image at.
///
/// GitHub turns a `height` attribute into a maximum, so an image is never
/// stretched to reach it, and lets the height follow from the width otherwise.
fn image_size(image: &InlineImage, state: &ImageState, available: f32) -> (f32, f32) {
    let width = image.width.map(|width| match width {
        Length::Pixels(pixels) => pixels.min(available),
        Length::Fraction(fraction) => fraction.min(1.0) * available,
    });
    let limit = image.height.and_then(|height| match height {
        Length::Pixels(pixels) => Some(pixels),
        Length::Fraction(_) => None,
    });
    let ImageState::Ready(LoadedImage {
        width: natural_width,
        height: natural_height,
        ..
    }) = state
    else {
        // Hold about the right room, so the page moves less when it arrives.
        let height = limit.unwrap_or(20.0);
        return (width.unwrap_or(height).min(available), height);
    };
    let (natural_width, natural_height) = (natural_width.max(1.0), natural_height.max(1.0));
    let limit = limit.unwrap_or(f32::MAX);
    match width {
        Some(width) => (width, (width * natural_height / natural_width).min(limit)),
        None => {
            let scale = (available / natural_width)
                .min(limit / natural_height)
                .min(1.0);
            (natural_width * scale, natural_height * scale)
        }
    }
}

fn is_wide(character: char) -> bool {
    matches!(character as u32,
        0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFF60)
}

/// Where a line may end inside a stretch without spaces.
///
/// The rules for ASCII are the ones Chromium follows, found by trying every
/// pair of characters in it. It never ends a line at a slash.
fn break_after(previous: Option<char>, character: char, next: Option<char>) -> bool {
    let Some(next) = next else {
        return is_wide(character);
    };
    // Closing punctuation stays with the character before it.
    if "、。，．）」』】！？：；".contains(next) {
        return false;
    }
    if is_wide(character) || is_wide(next) {
        return !"（「『【".contains(character);
    }
    if next == '\u{2014}' {
        return true;
    }
    match character {
        // A hyphen before a digit may be a minus sign.
        '-' if next.is_ascii_digit() => {
            previous.is_some_and(|previous| previous.is_ascii_alphanumeric())
        }
        '-' => !"!$),./:;?]}".contains(next),
        '?' => !"!\"'),./:;?]}".contains(next),
        _ if "(<[{".contains(next) => "!\"#%&)*+,.:;=>\\]|}~".contains(character),
        '\u{2013}' | '\u{2014}' | '\u{2026}' => true,
        _ => false,
    }
}

fn collect<'a>(
    flow: &'a Flow,
    style: FlowStyle,
    available: f32,
    window: &mut Window,
    cx: &mut App,
) -> Atoms<'a> {
    let mut out = Atoms {
        atoms: Vec::new(),
        tail: None,
        runs: Vec::new(),
        images: Vec::new(),
    };
    for inline in &flow.inlines {
        if !matches!(inline, Inline::Text(_)) {
            out.tail = None;
        }
        match inline {
            Inline::Break => out.atoms.push(Atom {
                kind: AtomKind::Break,
                width: 0.0,
                space: 0.0,
                breakable: true,
            }),
            Inline::Text(text) => {
                out.push_text(&text.text, text.source.clone(), &text.style, style, window);
            }
            Inline::Image(image) => {
                let request = ImageRequest::new(&image.location);
                let state = image_state(request.as_ref(), window, cx);
                if matches!(state, ImageState::Failed) {
                    out.push_missing(image, style, window);
                    continue;
                }
                let (width, height) = image_size(image, &state, available);
                if let Some(last) = out.atoms.last_mut() {
                    last.breakable = true;
                }
                out.atoms.push(Atom {
                    kind: AtomKind::Image(out.images.len()),
                    width,
                    space: 0.0,
                    breakable: true,
                });
                out.images.push(PlacedImage {
                    image,
                    state,
                    width,
                    height,
                });
            }
        }
    }
    out
}

impl Atoms<'_> {
    /// An image that cannot be shown leaves its name, so a missing file is
    /// something to read rather than a hole in the page.
    fn push_missing(&mut self, image: &InlineImage, style: FlowStyle, window: &mut Window) {
        let label = if image.alt.trim().is_empty() {
            image.destination.as_str()
        } else {
            image.alt.trim()
        };
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        let inline = InlineStyle {
            link: image.link.clone(),
            ..InlineStyle::default()
        };
        let small = FlowStyle {
            font_size: 12.0,
            color: theme::text_muted(),
            ..style
        };
        if let Some(last) = self.atoms.last_mut() {
            last.breakable = true;
        }
        let first = self.runs.len();
        self.push_text(&label, image.source.clone(), &inline, small, window);
        if let Some(run) = self.runs.get_mut(first) {
            run.style.backdrop = Backdrop::Missing;
            run.style.padding = 6.0;
            self.pad(first);
        }
        if let Some(last) = self.atoms.last_mut() {
            last.breakable = true;
        }
    }

    fn push_text(
        &mut self,
        text: &str,
        source: Range<usize>,
        inline: &InlineStyle,
        base: FlowStyle,
        window: &mut Window,
    ) {
        let mut font_size = base.font_size;
        let mut raise = 0.0;
        match inline.script {
            Script::Normal => {}
            Script::Super => {
                font_size *= 0.75;
                raise = font_size * 0.5;
            }
            Script::Sub => {
                font_size *= 0.75;
                raise = -font_size * 0.25;
            }
        }
        let mut face = theme::prose();
        let mut backdrop = Backdrop::None;
        let mut padding = 0.0;
        if inline.keyboard {
            face = theme::code();
            font_size = 11.0;
            backdrop = Backdrop::Keyboard;
            padding = 4.0;
        } else if inline.code {
            face = theme::code();
            backdrop = Backdrop::Code;
            if base.heading {
                padding = font_size * 0.2;
            } else {
                font_size *= CODE_SCALE;
                padding = font_size * 0.4;
            }
        } else if inline.highlighted {
            backdrop = Backdrop::Mark;
        }
        if inline.bold || base.bold {
            face.weight = FontWeight::SEMIBOLD;
        }
        if base.tabular {
            face.features = theme::tabular_figures();
        }
        if inline.italic {
            face = face.italic();
        }
        let color = if inline.marker {
            theme::marker()
        } else if inline.link.is_some() {
            theme::accent()
        } else {
            base.color
        };
        let text_run = TextRun {
            len: text.len(),
            font: face,
            color,
            background_color: None,
            underline: (inline.underline || inline.link.is_some()).then_some(UnderlineStyle {
                color: Some(color),
                thickness: px(1.0),
                wavy: false,
            }),
            strikethrough: inline.strikethrough.then_some(StrikethroughStyle {
                color: Some(color),
                thickness: px(1.0),
            }),
        };
        let run = RunStyle {
            text_run,
            font_size,
            raise,
            backdrop,
            padding,
        };
        let shaped = shape(text, font_size, &run.text_run, window);
        let emoji = match backdrop {
            Backdrop::None => emoji_clusters(&shaped, text),
            _ => Vec::new(),
        };
        if emoji.is_empty() {
            self.push_run(text, source, run, shaped);
            return;
        }

        // The system pads emoji to well over their font size and browsers do
        // not, so each is set by itself, exactly one em wide.
        let exact = text.len() == source.len();
        let part = |range: &Range<usize>| {
            if exact {
                source.start + range.start..source.start + range.end
            } else {
                source.clone()
            }
        };
        let mut start = 0;
        let end = text.len()..text.len();
        for cluster in emoji.into_iter().chain(std::iter::once(end)) {
            let before = start..cluster.start;
            if !before.is_empty() {
                let text = &text[before.clone()];
                let shaped = shape(text, font_size, &run.text_run, window);
                self.push_run(text, part(&before), run.clone(), shaped);
            }
            if !cluster.is_empty() {
                let mut run = run.clone();
                run.text_run.underline = None;
                run.text_run.font = theme::emoji();
                let text = &text[cluster.clone()];
                let shaped = shape(text, font_size, &run.text_run, window);
                self.push_run(text, part(&cluster), run, shaped);
                if let Some(atom) = self.atoms.last_mut() {
                    atom.width = font_size;
                }
            }
            start = cluster.end;
        }
    }

    /// Split a run into words.
    fn push_run(&mut self, text: &str, source: Range<usize>, style: RunStyle, shaped: ShapedLine) {
        let run = self.runs.len();
        // The place where the style changes can be a place to end a line too.
        if let (Some((before, last)), Some(first)) = (self.tail, text.chars().next())
            && first != ' '
            && last != ' '
            && break_after(before, last, Some(first))
            && let Some(atom) = self.atoms.last_mut()
        {
            atom.breakable = true;
        }
        let mut reversed = text.chars().rev();
        if let Some(last) = reversed.next() {
            let before = reversed.next().or(self.tail.map(|(_, last)| last));
            self.tail = Some((before, last));
        }

        let mut start = 0;
        let mut previous = None;
        let mut characters = text.char_indices().peekable();
        while let Some((index, character)) = characters.next() {
            let end = index + character.len_utf8();
            let next = characters.peek().map(|(_, next)| *next);
            if character == ' ' && style.backdrop == Backdrop::Code {
                // GitHub never drops a space in code, so one that does not fit
                // takes the word before it along to the next line.
                self.word(run, start..end, &shaped, None);
                if let Some(atom) = self.atoms.last_mut() {
                    atom.breakable = true;
                }
                start = end;
            } else if character == ' ' {
                // The space belongs to the word before it. A run that starts
                // with one gets an empty word to carry it.
                self.word(run, start..index, &shaped, Some(end));
                start = end;
            } else if next != Some(' ') && break_after(previous, character, next) {
                self.word(run, start..end, &shaped, None);
                if let Some(atom) = self.atoms.last_mut() {
                    atom.breakable = true;
                }
                start = end;
            }
            previous = Some(character);
        }
        // An empty text has one empty word, which gives a line without any
        // text its height and the caret a place on it.
        if start < text.len() || text.is_empty() {
            self.word(run, start..text.len(), &shaped, None);
        }
        self.runs.push(ShapedRun {
            text: text.to_string(),
            source,
            shaped,
            style,
        });
        self.pad(run);
    }

    fn word(&mut self, run: usize, text: Range<usize>, shaped: &ShapedLine, space: Option<usize>) {
        let start = f32::from(shaped.x_for_index(text.start));
        let end = f32::from(shaped.x_for_index(text.end));
        let space_end = space.map_or(end, |space| f32::from(shaped.x_for_index(space)));
        self.atoms.push(Atom {
            kind: AtomKind::Word { run, text },
            width: end - start,
            space: space_end - end,
            breakable: space.is_some(),
        });
    }

    /// Widen a run's first and last words by its backdrop's padding.
    fn pad(&mut self, run: usize) {
        let padding = self.runs[run].style.padding;
        if padding == 0.0 {
            return;
        }
        let belongs = |atom: &&mut Atom| matches!(&atom.kind, AtomKind::Word { run: owner, .. } if *owner == run);
        if let Some(first) = self.atoms.iter_mut().find(belongs) {
            first.width += padding;
        }
        if let Some(last) = self.atoms.iter_mut().rev().find(belongs) {
            last.width += padding;
        }
    }
}

/// Symbols that are plain text by default and still show as emoji on GitHub,
/// because no font it lists before the emoji font has them.
const EMOJI_SYMBOLS: &str = "ℹ↩↪⌨⏭⏮⏯⏱⏲⏸⏹⏺◻◼☀☁☂☃☄☎☘☝☠☢☣☦☪☮☯☸♟♨♻♾⚒⚔⚖⚗⚙⚛⚜⚧⚰⚱⛈⛏⛑⛓⛩⛰⛱⛴⛷⛸⛹\
    ✂✉✌✍✏✒✔✖✝✡✳✴❄❇❣❤➡⬅⬆⬇〰〽㊗㊙";

fn prefers_emoji(cluster: &str) -> bool {
    let Some(first) = cluster.chars().next().filter(|first| !first.is_ascii()) else {
        return false;
    };
    // One selector asks for the text form, and the other already asks for this.
    !cluster.contains(['\u{fe0e}', '\u{fe0f}'])
        && (EMOJI_SYMBOLS.contains(first) || matches!(first as u32, 0x1F300..=0x1FAFF))
}

/// The emoji in a shaped line, as ranges of its text.
fn emoji_clusters(shaped: &ShapedLine, text: &str) -> Vec<Range<usize>> {
    let mut glyphs: Vec<(usize, bool)> = shaped
        .runs
        .iter()
        .flat_map(|run| &run.glyphs)
        .map(|glyph| (glyph.index, glyph.is_emoji))
        .collect();
    glyphs.sort_unstable();
    let ends = glyphs
        .iter()
        .skip(1)
        .map(|(index, _)| *index)
        .chain([text.len()]);
    glyphs
        .iter()
        .zip(ends)
        .filter(|((start, is_emoji), end)| {
            start < end && (*is_emoji || prefers_emoji(&text[*start..*end]))
        })
        .map(|((start, _), end)| *start..end)
        .collect()
}

fn shape(text: &str, font_size: f32, run: &TextRun, window: &mut Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        ..run.clone()
    };
    window.text_system().shape_line(
        SharedString::from(text.to_string()),
        px(font_size),
        &[run],
        None,
    )
}

/// Measure a flow without choosing a width for it.
pub(crate) fn measure_flow(
    flow: &Flow,
    style: FlowStyle,
    window: &mut Window,
    cx: &mut App,
) -> Intrinsic {
    let content = collect(flow, style, f32::MAX, window, cx);
    let mut out = Intrinsic::default();
    let (mut line, mut line_space, mut cluster) = (0.0_f32, 0.0_f32, 0.0_f32);
    let mut opening = 0.0;
    for atom in &content.atoms {
        let mut width = atom.width;
        match &atom.kind {
            AtomKind::Break => {
                (line, line_space, cluster) = (0.0, 0.0, 0.0);
                continue;
            }
            AtomKind::Image(index) => {
                let placed = &content.images[*index];
                if matches!(placed.image.width, Some(Length::Fraction(_))) {
                    // A share of the column cannot also decide the column.
                    width = match &placed.state {
                        ImageState::Ready(loaded) => loaded.width,
                        _ => 0.0,
                    };
                }
                // Images shrink to fit, so they never hold a column open.
                cluster = 0.0;
            }
            AtomKind::Word { run, text } => {
                let run = &content.runs[*run];
                if text.start == 0 {
                    opening = if cluster == 0.0 {
                        run.style.padding
                    } else {
                        0.0
                    };
                } else if text.end < run.text.len() {
                    // Chromium counts the padding that code opens with along
                    // with whichever of its words is widest.
                    out.min = out.min.max(cluster + atom.width + opening);
                }
                cluster += atom.width;
            }
        }
        out.min = out.min.max(cluster);
        line += line_space + width;
        line_space = atom.space;
        out.max = out.max.max(line);
        if atom.breakable {
            cluster = 0.0;
        }
    }
    out
}

/// Break a flow into lines.
pub(crate) fn layout_flow(
    flow: &Flow,
    constraints: &FlowConstraints,
    window: &mut Window,
    cx: &mut App,
) -> FlowLayout {
    let style = constraints.style;
    let content = collect(flow, style, constraints.width, window, cx);
    let strut = {
        let text_system = window.text_system();
        let font_id = text_system.resolve_font(&theme::prose());
        let ascent = f32::from(text_system.ascent(font_id, px(style.font_size)));
        // The platform reports descent as a distance on some fonts and as a
        // coordinate below the baseline on others.
        let descent = f32::from(text_system.descent(font_id, px(style.font_size))).abs();
        let above = (style.line_height - ascent - descent) / 2.0 + ascent;
        (above, style.line_height - above)
    };

    let mut breaker = Breaker {
        content: &content,
        no_content: flow.inlines.is_empty(),
        alignment: flow.alignment,
        width: constraints.width,
        strut,
        x_height: style.font_size * 0.5,
        floats: constraints.floats.clone(),
        layout: FlowLayout {
            pieces: Vec::new(),
            lines: Vec::new(),
            width: constraints.width,
            height: 0.0,
            floats: Vec::new(),
            caret_height: (style.font_size * 1.3).min(style.line_height),
            caret_room: if style.tabular { 10.0 } else { 0.0 },
        },
        line: Vec::new(),
        line_width: 0.0,
        pending_space: 0.0,
        pending_floats: Vec::new(),
    };

    let mut index = 0;
    while index < content.atoms.len() {
        // Atoms up to the next opportunity to break move as one.
        let mut end = index + 1;
        while end < content.atoms.len()
            && !content.atoms[end - 1].breakable
            && !matches!(content.atoms[end].kind, AtomKind::Break)
        {
            end += 1;
        }
        breaker.place(index..end, window);
        index = end;
    }
    breaker.finish(window)
}

/// An atom, or part of a word too long for any line, on the current line.
#[derive(Clone)]
struct Placed {
    atom: usize,
    /// Which bytes of the run's text, for a word.
    text: Range<usize>,
    x: f32,
    width: f32,
}

struct Breaker<'a> {
    content: &'a Atoms<'a>,
    /// Whether the flow was given nothing at all to lay out.
    no_content: bool,
    alignment: Alignment,
    width: f32,
    strut: (f32, f32),
    x_height: f32,
    floats: Vec<Float>,
    layout: FlowLayout,
    line: Vec<Placed>,
    line_width: f32,
    pending_space: f32,
    pending_floats: Vec<usize>,
}

impl Breaker<'_> {
    /// The left edge and width available at the current height.
    fn track(&self) -> (f32, f32) {
        let top = self.layout.height;
        let side = |right: bool| {
            self.floats
                .iter()
                .filter(|float| float.right == right && float.bottom > top + 0.5)
                .map(|float| float.width)
                .fold(0.0, f32::max)
        };
        let left = side(false);
        (left, (self.width - left - side(true)).max(0.0))
    }

    fn place(&mut self, atoms: Range<usize>, window: &mut Window) {
        let first = &self.content.atoms[atoms.start];
        match &first.kind {
            AtomKind::Break => {
                self.end_line(true, window);
                return;
            }
            AtomKind::Image(index)
                if self.content.images[*index].image.float != Alignment::None =>
            {
                // A float met halfway along a line starts below that line.
                if self.line.is_empty() {
                    self.float(*index);
                } else {
                    self.pending_floats.push(*index);
                }
                return;
            }
            _ => {}
        }

        let cluster: f32 = self.content.atoms[atoms.clone()]
            .iter()
            .map(|atom| atom.width)
            .sum();
        // A table column is exactly as wide as its content was measured to be,
        // so allow for the rounding on the way back.
        let limit = |breaker: &Self| breaker.track().1 + 0.01;
        if !self.line.is_empty() && self.line_width + self.pending_space + cluster > limit(self) {
            self.end_line(false, window);
        }
        // Text that does not fit beside a float goes below it.
        while self.line.is_empty() && cluster > limit(self) && self.track().1 < self.width {
            let top = self.layout.height;
            let next = self
                .floats
                .iter()
                .map(|float| float.bottom)
                .filter(|bottom| *bottom > top + 0.5)
                .fold(f32::MAX, f32::min);
            if next == f32::MAX {
                break;
            }
            self.layout.height = next;
        }

        for index in atoms {
            let atom = &self.content.atoms[index];
            let text = match &atom.kind {
                AtomKind::Word { text, .. } => text.clone(),
                _ => 0..0,
            };
            if cluster > limit(self) && !text.is_empty() {
                self.place_long_word(index, text, window);
            } else {
                self.push(index, text, atom.width);
            }
            self.pending_space = atom.space;
        }
    }

    fn push(&mut self, atom: usize, text: Range<usize>, width: f32) {
        let x = self.line_width + self.pending_space;
        self.pending_space = 0.0;
        self.line_width = x + width;
        self.line.push(Placed {
            atom,
            text,
            x,
            width,
        });
    }

    /// Break a word wherever it stops fitting, as `overflow-wrap` does.
    fn place_long_word(&mut self, atom: usize, text: Range<usize>, window: &mut Window) {
        let AtomKind::Word { run, .. } = &self.content.atoms[atom].kind else {
            return;
        };
        let run = &self.content.runs[*run];
        let x = |index: usize| f32::from(run.shaped.x_for_index(index));
        let mut start = text.start;
        while start < text.end {
            let room =
                self.track().1 - self.line_width - self.pending_space - run.style.padding * 2.0;
            let mut end = start;
            for (offset, character) in run.text[start..text.end].char_indices() {
                let next = start + offset + character.len_utf8();
                if x(next) - x(start) > room && (end > start || !self.line.is_empty()) {
                    break;
                }
                end = next;
                if x(next) - x(start) > room {
                    break;
                }
            }
            if end > start {
                let mut width = x(end) - x(start);
                if start == 0 {
                    width += run.style.padding;
                }
                if end == run.text.len() {
                    width += run.style.padding;
                }
                self.push(atom, start..end, width);
            }
            if end < text.end {
                self.end_line(false, window);
            }
            start = end;
        }
    }

    fn float(&mut self, index: usize) {
        let placed = &self.content.images[index];
        let right = placed.image.float == Alignment::Right;
        let top = self.layout.height;
        let beside = self
            .floats
            .iter()
            .filter(|float| float.right == right && float.bottom > top + 0.5)
            .map(|float| float.width)
            .fold(0.0, f32::max);
        let x = if right {
            self.width - beside - placed.width
        } else {
            beside
        };
        self.layout.pieces.push(Piece {
            content: image_content(&placed.state),
            bounds: rect(x, top, placed.width, placed.height),
            line: self.layout.lines.len(),
            source: placed.image.source.clone(),
            space: 0.0,
        });
        self.floats.push(Float {
            right,
            width: beside + placed.width + FLOAT_GAP,
            bottom: top + placed.height,
        });
    }

    /// How far an image reaches above the baseline, unless it hangs from an
    /// edge of the line instead.
    fn rise(&self, image: &PlacedImage) -> Option<f32> {
        match image.image.place {
            ImagePlace::Baseline => Some(image.height),
            ImagePlace::Centered => Some(image.height / 2.0),
            ImagePlace::Middle => Some((image.height + self.x_height) / 2.0),
            ImagePlace::Top | ImagePlace::Bottom => None,
        }
    }

    /// Give the finished line a height and its pieces their positions.
    fn end_line(&mut self, forced: bool, window: &mut Window) {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() && !forced {
            return;
        }
        let (left, available) = self.track();
        let slack = (available - self.line_width).max(0.0);
        let shift = left
            + match self.alignment {
                Alignment::Center => slack / 2.0,
                Alignment::Right => slack,
                _ => 0.0,
            };

        // The strut keeps a line of small text or low images full height.
        let (mut above, mut below) = self.strut;
        let images = || {
            line.iter()
                .filter_map(|placed| match &self.content.atoms[placed.atom].kind {
                    AtomKind::Image(index) => Some(&self.content.images[*index]),
                    _ => None,
                })
        };
        for image in images() {
            if let Some(rise) = self.rise(image) {
                above = above.max(rise);
                below = below.max(image.height - rise);
            }
        }
        // These hang from an edge of the line, so its height comes first.
        for image in images() {
            match image.image.place {
                ImagePlace::Top => below = below.max(image.height - above),
                ImagePlace::Bottom => above = above.max(image.height - below),
                _ => {}
            }
        }
        let top = self.layout.height;
        let baseline = top + above;
        let row = self.layout.lines.len();

        let mut index = 0;
        while index < line.len() {
            let placed = &line[index];
            match &self.content.atoms[placed.atom].kind {
                AtomKind::Image(image) => {
                    let image = &self.content.images[*image];
                    let image_top = match self.rise(image) {
                        Some(rise) => baseline - rise,
                        None if image.image.place == ImagePlace::Top => top,
                        None => baseline + below - image.height,
                    };
                    self.layout.pieces.push(Piece {
                        content: image_content(&image.state),
                        bounds: rect(shift + placed.x, image_top, image.width, image.height),
                        line: row,
                        source: image.image.source.clone(),
                        space: 0.0,
                    });
                    index += 1;
                }
                AtomKind::Word { run: owner, .. } => {
                    // Neighbouring words of one run are drawn together, with
                    // the space up to the next piece, so an underline or a
                    // backdrop has no gaps.
                    let mut last = index;
                    while let Some(next) = line.get(last + 1) {
                        match &self.content.atoms[next.atom].kind {
                            AtomKind::Word { run, .. } if run == owner => last += 1,
                            _ => break,
                        }
                    }
                    let run = &self.content.runs[*owner];
                    let end = match line.get(last + 1) {
                        Some(next) => next.x,
                        None => line[last].x + line[last].width,
                    };
                    let start = placed.text.start;
                    let mut stop = line[last].text.end;
                    let spaced = run.text[stop..].starts_with(' ');
                    if last + 1 < line.len() && spaced {
                        stop += 1;
                    }
                    let mut piece = self.text_piece(
                        run,
                        start..stop,
                        shift + placed.x,
                        end - placed.x,
                        baseline,
                        row,
                        window,
                    );
                    if last + 1 == line.len() && spaced {
                        piece.space = self.content.atoms[line[last].atom].space;
                    }
                    self.layout.pieces.push(piece);
                    index = last + 1;
                }
                AtomKind::Break => index += 1,
            }
        }

        self.layout.height = top + above + below;
        self.layout.lines.push(top..self.layout.height);
        self.line_width = 0.0;
        self.pending_space = 0.0;
        for index in std::mem::take(&mut self.pending_floats) {
            self.float(index);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_piece(
        &self,
        run: &ShapedRun,
        text: Range<usize>,
        x: f32,
        width: f32,
        baseline: f32,
        line: usize,
        window: &mut Window,
    ) -> Piece {
        let content = &run.text[text.clone()];
        let style = &run.style;
        let shaped = if style.backdrop == Backdrop::None && prefers_emoji(content) {
            // Without the selector the system draws these as text, even in the
            // emoji font.
            let selected = format!("{content}\u{fe0f}");
            shape(&selected, style.font_size, &style.text_run, window)
        } else {
            shape(content, style.font_size, &style.text_run, window)
        };
        let ascent = f32::from(shaped.ascent);
        let height = ascent + f32::from(shaped.descent);
        let source = if run.text.len() == run.source.len() {
            run.source.start + text.start..run.source.start + text.end
        } else {
            run.source.clone()
        };
        Piece {
            bounds: rect(x, baseline - run.style.raise - ascent, width, height),
            content: Content::Text {
                shaped,
                length: content.len(),
                backdrop: run.style.backdrop,
                inset: if text.start == 0 {
                    run.style.padding
                } else {
                    0.0
                },
            },
            line,
            source,
            space: 0.0,
        }
    }

    fn finish(mut self, window: &mut Window) -> FlowLayout {
        // A flow without a line has no height: an empty heading is only the
        // rule under it, and a paragraph around a floated image is nothing.
        // A lone `<br>` is a line with nothing on it.
        let blank_line = !self.no_content && self.content.atoms.is_empty();
        self.end_line(blank_line, window);
        for index in std::mem::take(&mut self.pending_floats) {
            self.float(index);
        }
        let bottom = self.layout.height;
        self.layout.floats = self
            .floats
            .into_iter()
            .filter(|float| float.bottom > bottom + 0.5)
            .collect();
        self.layout
    }
}

fn image_content(state: &ImageState) -> Content {
    match state {
        ImageState::Ready(image) => Content::Image(image.clone()),
        _ => Content::Pending,
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

/// A line of source on its own, such as a code fence.
pub(crate) struct SourceLine<'a> {
    pub text: &'a str,
    pub start: usize,
}

/// Lay out a code block: one unwrapped line of text per line of code, between
/// the fences to show, if any.
pub(crate) fn layout_code(
    code: &CodeBlock,
    fences: (Option<SourceLine>, Option<SourceLine>),
    window: &mut Window,
) -> FlowLayout {
    let mut layout = FlowLayout {
        pieces: Vec::with_capacity(code.lines.len()),
        lines: Vec::with_capacity(code.lines.len()),
        width: 0.0,
        height: 0.0,
        floats: Vec::new(),
        caret_height: CODE_LINE_HEIGHT - 2.0,
        caret_room: 2.0,
    };
    let run = |length: usize, color: Hsla| TextRun {
        len: length,
        font: theme::code(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if let Some(fence) = fences.0 {
        layout.push_fence(&fence, &run(fence.text.len(), theme::marker()), window);
    }
    for line in &code.lines {
        let row = layout.lines.len();
        let top = layout.height;
        let mut x = 0.0;
        let mut column = 0;
        for part in split_tabs(&line.text, &line.tokens) {
            // The shaper gives a tab no width, so it is drawn as the spaces up
            // to the next tab stop, in a piece that stands for the tab.
            let source = if line.source.len() == line.text.len() {
                line.source.start + part.range.start..line.source.start + part.range.end
            } else {
                line.source.clone()
            };
            let tab = " ".repeat(4 - column % 4);
            let text = if part.tab {
                tab.as_str()
            } else {
                &line.text[part.range.clone()]
            };
            column += text.chars().count();
            let runs: Vec<TextRun> = if part.tab {
                vec![run(text.len(), theme::text())]
            } else {
                part.tokens
                    .iter()
                    .map(|(length, token)| run(*length, theme::code_token(*token)))
                    .collect()
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(text.to_string()),
                px(CODE_FONT_SIZE),
                &runs,
                None,
            );
            let width = f32::from(shaped.width);
            let height = f32::from(shaped.ascent + shaped.descent);
            layout.pieces.push(Piece {
                bounds: rect(x, top + (CODE_LINE_HEIGHT - height) / 2.0, width, height),
                content: Content::Text {
                    shaped,
                    length: text.len(),
                    backdrop: Backdrop::None,
                    inset: 0.0,
                },
                line: row,
                source,
                space: 0.0,
            });
            x += width;
        }
        layout.width = layout.width.max(x.ceil());
        layout.height += CODE_LINE_HEIGHT;
        layout.lines.push(top..layout.height);
    }
    if let Some(fence) = fences.1 {
        layout.push_fence(&fence, &run(fence.text.len(), theme::marker()), window);
    }
    layout
}

impl FlowLayout {
    fn push_fence(&mut self, fence: &SourceLine, run: &TextRun, window: &mut Window) {
        let shaped = shape(fence.text, FENCE_FONT_SIZE, run, window);
        let width = f32::from(shaped.width);
        let height = f32::from(shaped.ascent + shaped.descent);
        let top = self.height;
        self.pieces.push(Piece {
            bounds: rect(0.0, top + (FENCE_HEIGHT - height) / 2.0, width, height),
            content: Content::Text {
                shaped,
                length: fence.text.len(),
                backdrop: Backdrop::None,
                inset: 0.0,
            },
            line: self.lines.len(),
            source: fence.start..fence.start + fence.text.len(),
            space: 0.0,
        });
        self.width = self.width.max(width.ceil());
        self.height += FENCE_HEIGHT;
        self.lines.push(top..self.height);
    }
}

/// Part of a line of code: either one tab or a stretch without any.
struct CodePart {
    range: Range<usize>,
    tab: bool,
    tokens: Vec<(usize, bromine_core::Token)>,
}

fn split_tabs(text: &str, tokens: &[(usize, bromine_core::Token)]) -> Vec<CodePart> {
    let mut parts = Vec::new();
    let mut start = 0;
    for piece in text.split_inclusive('\t') {
        let body = piece.trim_end_matches('\t').len();
        if body > 0 {
            let range = start..start + body;
            let mut at = 0;
            let tokens = tokens
                .iter()
                .filter_map(|(length, token)| {
                    let token_range = at..at + length;
                    at += length;
                    let from = token_range.start.max(range.start);
                    let to = token_range.end.min(range.end);
                    (from < to).then(|| (to - from, *token))
                })
                .collect();
            parts.push(CodePart {
                range,
                tab: false,
                tokens,
            });
        }
        if body < piece.len() {
            parts.push(CodePart {
                range: start + body..start + piece.len(),
                tab: true,
                tokens: Vec::new(),
            });
        }
        start += piece.len();
    }
    if parts.is_empty() {
        parts.push(CodePart {
            range: 0..0,
            tab: false,
            tokens: Vec::new(),
        });
    }
    parts
}

impl Piece {
    /// The horizontal position of a source offset inside this piece.
    fn x_for_source(&self, offset: usize) -> Pixels {
        match &self.content {
            Content::Text {
                shaped,
                length,
                inset,
                ..
            } => {
                let index = if *length == self.source.len() {
                    offset.saturating_sub(self.source.start).min(*length)
                } else if offset >= self.source.end {
                    *length
                } else {
                    0
                };
                self.bounds.left() + px(*inset) + shaped.x_for_index(index)
            }
            _ if offset >= self.source.end => self.bounds.right(),
            _ => self.bounds.left(),
        }
    }

    fn source_for_x(&self, x: Pixels) -> usize {
        match &self.content {
            Content::Text {
                shaped,
                length,
                inset,
                ..
            } if *length == self.source.len() => {
                let local = x - self.bounds.left() - px(*inset);
                self.source.start + closest_index(shaped, local).min(*length)
            }
            _ if x > self.bounds.center().x => self.source.end,
            _ => self.source.start,
        }
    }
}

/// The byte offset in a shaped line that is closest to `x`.
///
/// GPUI's own answer for anything past the start of the last letter is the end
/// of the line. Every word here is shaped by itself, so a click on the left
/// half of the last letter of any word would put the caret behind it.
pub(crate) fn closest_index(line: &LineLayout, x: Pixels) -> usize {
    let closest = line.closest_index_for_x(x);
    let last = line.runs.last().and_then(|run| run.glyphs.last());
    match last {
        Some(last) if closest == line.len && x - last.position.x < line.width - x => last.index,
        _ => closest,
    }
}

impl FlowLayout {
    /// The source offset closest to a point relative to the flow's origin.
    pub fn source_for_point(&self, position: Point<Pixels>) -> Option<usize> {
        // An image can be taller than its neighbours or hang beside the text,
        // so a direct hit wins over the nearest line.
        if let Some(hit) = self
            .pieces
            .iter()
            .find(|piece| piece.bounds.contains(&position))
        {
            return Some(hit.source_for_x(position.x));
        }
        let y = f32::from(position.y);
        let line = self
            .lines
            .iter()
            .position(|line| y < line.end)
            .unwrap_or(self.lines.len().saturating_sub(1));
        self.pieces
            .iter()
            .filter(|piece| piece.line == line)
            .min_by_key(|piece| horizontal_distance(piece, position.x))
            .map(|piece| piece.source_for_x(position.x))
    }

    /// The offset closest to `x` on one line.
    pub fn source_on_line(&self, line: usize, x: Pixels) -> Option<usize> {
        self.pieces
            .iter()
            .filter(|piece| piece.line == line)
            .min_by_key(|piece| horizontal_distance(piece, x))
            .map(|piece| piece.source_for_x(x))
    }

    /// The source the whole flow shows.
    pub fn source(&self) -> Option<Range<usize>> {
        let start = self.pieces.iter().map(|piece| piece.source.start).min()?;
        let end = self.pieces.iter().map(|piece| piece.source.end).max()?;
        Some(start..end)
    }

    /// The source a line shows, from its first character to its last.
    pub fn line_source(&self, line: usize) -> Option<Range<usize>> {
        let pieces = || self.pieces.iter().filter(|piece| piece.line == line);
        let start = pieces().map(|piece| piece.source.start).min()?;
        let end = pieces().map(|piece| piece.source.end).max()?;
        Some(start..end)
    }

    /// Where each line is, relative to the flow's origin.
    pub fn line_bounds(&self) -> impl Iterator<Item = Bounds<Pixels>> + '_ {
        self.lines.iter().enumerate().map(|(index, line)| {
            let pieces = || self.pieces.iter().filter(|piece| piece.line == index);
            let left = pieces().map(|piece| f32::from(piece.bounds.left()));
            let right = pieces().map(|piece| f32::from(piece.bounds.right()));
            let left = left.fold(f32::MAX, f32::min).min(self.width);
            let right = right.fold(left, f32::max);
            rect(left, line.start, right - left, line.end - line.start)
        })
    }

    /// How far a source offset is from the nearest one this flow shows.
    pub fn distance(&self, offset: usize) -> usize {
        self.pieces
            .iter()
            .map(|piece| {
                piece.source.start.saturating_sub(offset) + offset.saturating_sub(piece.source.end)
            })
            .min()
            .unwrap_or(usize::MAX)
    }

    /// The caret for a source offset, relative to the flow's origin.
    ///
    /// Where a line wraps, the offset after the space is the start of the next
    /// line and the one before it is the end of this one. An offset that is not
    /// shown, such as one in a hidden marker, goes to the nearest that is.
    pub fn caret(&self, offset: usize) -> Option<Bounds<Pixels>> {
        self.caret_line(offset).map(|(_, caret)| caret)
    }

    /// The caret for a source offset, and the line it is on.
    pub fn caret_line(&self, offset: usize) -> Option<(usize, Bounds<Pixels>)> {
        let holds = |piece: &&Piece| piece.source.start <= offset && offset <= piece.source.end;
        let (x, line) = if let Some(piece) = self.pieces.iter().rfind(holds) {
            (piece.x_for_source(offset), piece.line)
        } else {
            let before = self
                .pieces
                .iter()
                .filter(|piece| piece.source.end < offset)
                .max_by_key(|piece| (piece.source.end, piece.line));
            let after = || {
                self.pieces
                    .iter()
                    .filter(|piece| piece.source.start > offset)
                    .min_by_key(|piece| piece.source.start)
            };
            match before {
                Some(piece) => {
                    let space = if piece.source.end + 1 == offset {
                        px(piece.space)
                    } else {
                        px(0.0)
                    };
                    (piece.bounds.right() + space, piece.line)
                }
                None => after().map(|piece| (piece.bounds.left(), piece.line))?,
            }
        };
        let extent = self.lines.get(line)?;
        let height = self.caret_height.min(extent.end - extent.start);
        let top = extent.start + (extent.end - extent.start - height) / 2.0;
        let furthest = self.width.max(2.0) - 2.0 + self.caret_room;
        let x = f32::from(x).clamp(0.0, furthest);
        Some((line, rect(x, top, 2.0, height)))
    }

    /// The part of each line that comes from a stretch of source.
    fn covered(&self, source: &Range<usize>) -> Vec<(usize, f32, f32)> {
        let mut out: Vec<(usize, f32, f32)> = Vec::new();
        for piece in &self.pieces {
            if piece.source.start >= source.end || piece.source.end < source.start {
                continue;
            }
            let left = piece.x_for_source(source.start).max(piece.bounds.left());
            let right = piece.x_for_source(source.end).min(piece.bounds.right());
            let (left, right) = (f32::from(left), f32::from(right.max(left)));
            match out.iter_mut().find(|(line, ..)| *line == piece.line) {
                Some((_, start, end)) => {
                    *start = start.min(left);
                    *end = end.max(right);
                }
                None => out.push((piece.line, left, right)),
            }
        }
        // Going on past the end of a line shows as a little space after it.
        for (line, _, right) in &mut out {
            if self
                .line_source(*line)
                .is_some_and(|shown| source.end > shown.end)
            {
                *right += SELECTED_LINE_BREAK;
            }
        }
        out
    }
}

impl FlowLayout {
    /// How far right the widest line reaches.
    pub fn right_edge(&self) -> f32 {
        self.pieces
            .iter()
            .map(|piece| f32::from(piece.bounds.right()))
            .fold(0.0, f32::max)
    }
}

#[cfg(test)]
impl FlowLayout {
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Where a source offset is drawn, relative to the flow's origin.
    pub fn position_of(&self, offset: usize) -> Option<Point<Pixels>> {
        self.pieces
            .iter()
            .find(|piece| piece.source.contains(&offset))
            .map(|piece| point(piece.x_for_source(offset), piece.bounds.center().y))
    }
}

fn horizontal_distance(piece: &Piece, x: Pixels) -> i32 {
    let distance = (piece.bounds.left() - x).max(x - piece.bounds.right());
    f32::from(distance.max(px(0.0))).round() as i32
}

/// A flow the last frame painted, and where.
#[derive(Clone)]
pub(crate) struct FlowRecord {
    pub layout: Rc<FlowLayout>,
    pub bounds: Bounds<Pixels>,
}

/// Paints a finished layout and records it for hit testing.
pub(crate) struct FlowElement {
    pub view: Entity<MarkdownView>,
    pub layout: Rc<FlowLayout>,
    pub selection: Range<usize>,
    /// The caret, when it is in this flow.
    pub caret: Option<usize>,
    /// Text an input method has yet to settle on.
    pub marked: Option<Range<usize>>,
    /// What scrolls the text sideways, if anything does.
    pub scroller: Option<ScrollHandle>,
}

impl IntoElement for FlowElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for FlowElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = px(self.layout.width).into();
        style.size.height = px(self.layout.height).into();
        style.flex_shrink = 0.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = window.content_mask().bounds;
        let elapsed = self.view.read(cx).animation_clock();
        let mut next_frame: Option<Duration> = None;
        let place = |area: Bounds<Pixels>| Bounds::new(bounds.origin + area.origin, area.size);

        // Backdrops first, or they would cover the selection.
        for piece in &self.layout.pieces {
            paint_backdrop(piece, place(piece.bounds), window);
        }
        if !self.selection.is_empty() {
            for (line, left, right) in self.layout.covered(&self.selection) {
                let line = &self.layout.lines[line];
                let area = rect(left, line.start, right - left, line.end - line.start);
                window.paint_quad(fill(place(area), theme::selection_text()));
            }
        }
        for piece in &self.layout.pieces {
            let area = Bounds::new(bounds.origin + piece.bounds.origin, piece.bounds.size);
            if area.bottom() < visible.top() || area.top() > visible.bottom() {
                continue;
            }
            paint_piece(piece, area, elapsed, &mut next_frame, window, cx);
        }
        if let Some(marked) = &self.marked {
            for (line, left, right) in self.layout.covered(marked) {
                let bottom = self.layout.lines[line].end;
                let area = rect(left, bottom - 3.0, right - left, 1.0);
                window.paint_quad(fill(place(area), theme::accent()));
            }
        }
        let caret = self
            .caret
            .and_then(|caret| self.layout.caret(caret))
            .map(place);
        if let Some(caret) = caret
            && self.selection.is_empty()
        {
            window.paint_quad(fill(caret, theme::accent()));
        }

        let record = FlowRecord {
            layout: self.layout.clone(),
            bounds,
        };
        self.view.update(cx, |view, cx| {
            view.record_flow(record);
            if let Some(caret) = caret {
                view.record_caret(caret, self.scroller.as_ref(), cx);
            }
            if let Some(delay) = next_frame {
                view.schedule_animation_frame(delay, cx);
            }
        });
    }
}

fn paint_piece(
    piece: &Piece,
    area: Bounds<Pixels>,
    elapsed: Duration,
    next_frame: &mut Option<Duration>,
    window: &mut Window,
    cx: &mut App,
) {
    match &piece.content {
        Content::Pending => {}
        Content::Image(image) => {
            let (frame, next) = image.frame_at(elapsed);
            if let Some(next) = next {
                *next_frame = Some(next_frame.map_or(next, |soonest| soonest.min(next)));
            }
            let _ = window.paint_image(area, Corners::default(), image.data.clone(), frame, false);
        }
        Content::Text { shaped, inset, .. } => {
            let origin = area.origin + point(px(*inset), px(0.0));
            let _ = shaped.paint(origin, area.size.height, window, cx);
        }
    }
}

fn paint_backdrop(piece: &Piece, area: Bounds<Pixels>, window: &mut Window) {
    let Content::Text { backdrop, .. } = &piece.content else {
        return;
    };
    let pad = |y: f32| {
        Bounds::new(
            area.origin - point(px(0.0), px(y)),
            size(area.size.width, area.size.height + px(2.0 * y)),
        )
    };
    let backdrop = match backdrop {
        Backdrop::None => return,
        Backdrop::Code => fill(pad(2.0), theme::code_surface()).corner_radii(px(6.0)),
        Backdrop::Mark => fill(area, theme::highlight()),
        Backdrop::Keyboard => fill(pad(3.0), theme::surface())
            .corner_radii(px(6.0))
            .border_widths(px(1.0))
            .border_color(theme::border()),
        Backdrop::Missing => fill(pad(3.0), theme::image_placeholder())
            .corner_radii(px(4.0))
            .border_widths(px(1.0))
            .border_color(theme::border()),
    };
    window.paint_quad(backdrop);
}

#[cfg(test)]
mod tests {
    use bromine_core::ImageLocation;

    use super::*;

    /// Mark every place a line may end with a `|`.
    fn breaks(text: &str) -> String {
        let characters: Vec<char> = text.chars().collect();
        let mut out = String::new();
        for (index, character) in characters.iter().enumerate() {
            let previous = index.checked_sub(1).map(|index| characters[index]);
            out.push(*character);
            if let Some(next) = characters.get(index + 1)
                && break_after(previous, *character, Some(*next))
            {
                out.push('|');
            }
        }
        out
    }

    #[test]
    fn a_line_ends_where_chromium_ends_it() {
        assert_eq!(breaks("CI/CD-Jobs"), "CI/CD-|Jobs");
        assert_eq!(breaks("a/b/c.html"), "a/b/c.html", "never at a slash");
        assert_eq!(breaks("UTF-8"), "UTF-|8");
        assert_eq!(breaks("(-8)"), "(-8)", "this may be a minus sign");
        assert_eq!(breaks("https://a.b/c?d=e"), "https://a.b/c?|d=e");
        assert_eq!(breaks("foo[bar](baz)"), "foo[bar]|(baz)");
        assert_eq!(breaks("one\u{2014}two"), "one|\u{2014}|two");
        assert_eq!(breaks("中文，字"), "中|文，|字");
    }

    #[test]
    fn a_symbol_is_drawn_as_an_emoji_where_github_draws_one() {
        assert!(prefers_emoji("\u{2714}"));
        assert!(prefers_emoji("\u{27a1}"));
        assert!(!prefers_emoji("\u{2713}"), "the system font has this one");
        assert!(!prefers_emoji("\u{2714}\u{fe0e}"), "asks to stay text");
        assert!(!prefers_emoji("1"));
    }

    #[test]
    fn an_image_is_never_stretched_to_its_height() {
        let image = |width, height| InlineImage {
            alt: String::new(),
            destination: String::new(),
            location: ImageLocation::Remote(String::new()),
            width,
            height,
            float: Alignment::None,
            place: ImagePlace::Baseline,
            link: None,
            source: 0..0,
        };
        let pixels = |length| Some(Length::Pixels(length));
        // Before it has loaded, the written size holds its place.
        let size = |image| image_size(&image, &ImageState::Failed, 800.0);
        assert_eq!(size(image(pixels(300.0), pixels(90.0))), (300.0, 90.0));
        assert_eq!(
            size(image(Some(Length::Fraction(0.5)), None)),
            (400.0, 20.0)
        );
        assert_eq!(size(image(pixels(2000.0), None)), (800.0, 20.0));
    }
}
