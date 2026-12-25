//! The rendered page: blocks, laid out the way GitHub's stylesheet does.
//!
//! The page is drawn from the document's render tree, the block the caret is in
//! included: it only gains the caret and the markers right beside it, which core
//! puts into its flow. HTML and paragraphs with images are the exception. There
//! the source is what is being edited, so its lines are drawn in the block's
//! place. So is any line the tree has no block for (a comment, a link's address
//! at the end of the file), so the caret is never somewhere invisible.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bromine_core::{
    AlertKind, Alignment, BlockKind, CellPosition, CodeBlock, Flow, Inline, InlineStyle,
    InlineText, Length, ListItem, Marker, Node, NodeKind, RenderCell, RenderTable, RowKind,
};
use gpui::{
    AnyElement, App, Context, Div, IntoElement, MouseButton, MouseDownEvent, TextAlign, Window,
    canvas, div, prelude::*, px,
};

use crate::markdown_flow::{
    CODE_LINE_HEIGHT, FENCE_HEIGHT, Float, FlowConstraints, FlowElement, FlowLayout, FlowStyle,
    Intrinsic, SourceLine, image_signature, layout_code, layout_flow, measure_flow,
};
use crate::markdown_image::{ImageRequest, ImageState, image_state};
use crate::markdown_row::{ShapedTextElement, row_visual};
use crate::markdown_view::MarkdownView;
use crate::theme;

const BLOCK_MARGIN: f32 = 16.0;
const LARGE_MARGIN: f32 = 24.0;
const LIST_INDENT: f32 = 32.0;
const FOOTNOTE_INDENT: f32 = 16.0;
const CODE_PADDING: f32 = 16.0;
const CELL_PADDING_X: f32 = 13.0;
const CELL_PADDING_Y: f32 = 6.0;
const QUOTE_BAR: f32 = 4.0;
const QUOTE_PADDING: f32 = 16.0;
const DETAILS_MARKER: f32 = 14.0;
const RULE_HEIGHT: f32 = 4.0;
/// The space between the items of a tight list.
const ITEM_MARGIN: f32 = 4.0;
const ALERT_PADDING: f32 = 8.0;
const ALERT_TITLE: f32 = 16.0;

/// How far outside the window blocks are still drawn, so a fast scroll does
/// not outrun them.
const OVERDRAW: f32 = 800.0;

/// Layouts kept between frames. Scrolling redraws the whole view, and breaking
/// every paragraph into lines again for each frame would make it stutter.
#[derive(Default)]
pub(crate) struct PageCache {
    page: Option<Arc<Vec<Node>>>,
    width: f32,
    flows: HashMap<usize, (FlowConstraints, Vec<u8>, Rc<FlowLayout>)>,
    intrinsics: HashMap<usize, (Vec<u8>, Intrinsic)>,
    codes: HashMap<usize, Rc<FlowLayout>>,
    /// The painted height of each top-level block, and what it was drawn from.
    heights: HashMap<usize, (Vec<u8>, f32)>,
}

impl PageCache {
    fn prepare(&mut self, page: &Arc<Vec<Node>>, width: f32) {
        let same = self
            .page
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, page));
        if !same || self.width != width {
            *self = Self {
                page: Some(page.clone()),
                width,
                ..Self::default()
            };
        }
    }

    /// Forget measured heights, after something other than the text changed
    /// what a block looks like.
    pub fn forget_heights(&mut self) {
        self.heights.clear();
    }
}

/// What a block inherits from the ones around it.
#[derive(Clone)]
struct Frame {
    width: f32,
    style: FlowStyle,
    in_list: bool,
    /// How far a list's items are indented.
    indent: f32,
    /// Headings in a `<summary>` have no line under them.
    in_summary: bool,
}

/// State threaded through one drawing of the page.
struct Painter<'a, 'b> {
    view: &'a MarkdownView,
    window: &'a mut Window,
    cx: &'a mut Context<'b, MarkdownView>,
    focused: bool,
    /// The source lines that have to be somewhere on the page, because the
    /// caret is in them, and those already shown.
    active: Vec<usize>,
    shown: HashSet<usize>,
    /// The table cell the caret is in.
    cell: Option<CellPosition>,
}

/// Blocks drawn one under the other. Neighbouring margins collapse into the
/// larger of the two, as they do on a web page.
#[derive(Default)]
struct Stack {
    elements: Vec<AnyElement>,
    bottom: f32,
    /// Space below the last visible block that has already been laid out. The
    /// margins on both sides of a block without height collapse into one.
    spent: f32,
    /// Everything drawn so far, gaps included. Floats are placed by it, so it
    /// has to agree with what layout will make of the elements.
    height: f32,
}

impl Stack {
    /// The space to leave above a block with this top margin.
    fn gap(&self, top: f32) -> f32 {
        if self.elements.is_empty() {
            0.0
        } else {
            (self.bottom.max(top) - self.spent).max(0.0)
        }
    }

    fn push(&mut self, element: AnyElement, top: f32, bottom: f32, height: f32) {
        self.add(element, top);
        self.bottom = bottom;
        self.spent = 0.0;
        self.height += height;
    }

    /// Add a block that takes no height, such as a paragraph holding nothing
    /// but a floated image.
    fn push_empty(&mut self, element: AnyElement, top: f32, bottom: f32) {
        let spent = self.spent + self.gap(top);
        self.add(element, top);
        self.bottom = self.bottom.max(top).max(bottom);
        self.spent = spent;
    }

    /// Leave room for floats that hang below the last block.
    fn clear(&mut self, floats: &[Float]) {
        let bottom = floats.iter().map(|float| float.bottom).fold(0.0, f32::max);
        if bottom > 0.0 {
            self.elements.push(div().h(px(bottom)).into_any_element());
            self.height += bottom;
        }
    }

    fn add(&mut self, element: AnyElement, top: f32) {
        if self.elements.is_empty() {
            self.elements.push(element);
        } else {
            let gap = self.gap(top);
            self.height += gap;
            self.elements
                .push(div().pt(px(gap)).child(element).into_any_element());
        }
    }
}

/// Draw the document as a list of top-level blocks.
pub(crate) fn page_elements(
    view: &MarkdownView,
    width: f32,
    focused: bool,
    window: &mut Window,
    cx: &mut Context<MarkdownView>,
) -> Vec<AnyElement> {
    let page = view.shown.page.clone();
    view.page_cache.borrow_mut().prepare(&page, width);
    let active = match view.shown.caret {
        // All of an HTML block is source together.
        Some(caret) => {
            let line = view.document.line_of(caret);
            view.document
                .block_of_offset(caret)
                .and_then(|block| view.document.block(block))
                .filter(|block| is_html(block))
                .map_or(vec![line], |block| block.rows.clone().collect())
        }
        None => Vec::new(),
    };
    let last_line = view.document.rows().len();
    let mut painter = Painter {
        view,
        window,
        cx,
        focused,
        active,
        shown: HashSet::new(),
        cell: (view.shown.caret).and_then(|caret| view.document.cell_at_offset(caret)),
    };
    let frame = Frame {
        width,
        style: FlowStyle::body(),
        in_list: false,
        indent: LIST_INDENT,
        in_summary: false,
    };
    painter.top_level(&page, &frame, 0..last_line).elements
}

/// A stretch of source as text that has no format.
fn plain_flow(source: &str, range: Range<usize>, style: InlineStyle) -> Flow {
    Flow {
        id: 0,
        inlines: vec![Inline::Text(InlineText {
            text: source[range.clone()].to_string(),
            source: range,
            style,
        })],
        alignment: Alignment::None,
        spans: Vec::new(),
    }
}

fn is_html(block: &bromine_core::Block) -> bool {
    block.html || matches!(block.kind, BlockKind::Html)
}

fn margins(node: &Node, in_list: bool) -> (f32, f32) {
    match &node.kind {
        NodeKind::Heading { .. } | NodeKind::HeadingGroup { .. } => (LARGE_MARGIN, BLOCK_MARGIN),
        NodeKind::Rule => (LARGE_MARGIN, LARGE_MARGIN),
        NodeKind::Footnotes(_) => (0.0, 0.0),
        NodeKind::List { .. } if in_list => (0.0, 0.0),
        NodeKind::Paragraph(_) if node.margin && in_list => (BLOCK_MARGIN, BLOCK_MARGIN),
        _ if node.margin => (0.0, BLOCK_MARGIN),
        _ => (0.0, 0.0),
    }
}

/// A block's margins together with those of the content at its edges, which
/// collapse through a list because it has no padding or border of its own.
fn outer_margins(node: &Node, in_list: bool) -> (f32, f32) {
    let (top, bottom) = margins(node, in_list);
    match &node.kind {
        NodeKind::List { items, .. } => {
            let first = items
                .first()
                .map_or(0.0, |item| leading(&item.children, true));
            let last = items
                .last()
                .map_or(0.0, |item| trailing(&item.children, true));
            (top.max(first), bottom.max(last))
        }
        _ => (top, bottom),
    }
}

fn leading(nodes: &[Node], in_list: bool) -> f32 {
    nodes
        .first()
        .map_or(0.0, |node| outer_margins(node, in_list).0)
}

fn trailing(nodes: &[Node], in_list: bool) -> f32 {
    nodes
        .last()
        .map_or(0.0, |node| outer_margins(node, in_list).1)
}

impl Painter<'_, '_> {
    fn touches_active(&self, lines: &Range<usize>) -> bool {
        self.active.iter().any(|line| lines.contains(line))
    }

    /// Whether these lines are drawn around the caret, and it is still there.
    fn is_editing(&self, lines: &Range<usize>) -> bool {
        self.touches_active(lines) && lines.contains(&self.view.document.line_of(self.view.caret()))
    }

    /// Lay the page out, leaving blocks far outside the window as blank space
    /// of the height they had when they were last drawn.
    fn top_level(&mut self, nodes: &[Node], frame: &Frame, lines: Range<usize>) -> Stack {
        let scroll = -f32::from(self.view.scroll_offset().y);
        let window_height = f32::from(self.window.viewport_size().height);
        let visible = scroll - OVERDRAW..scroll + window_height + OVERDRAW;

        let mut stack = Stack::default();
        let mut floats: Vec<Float> = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let node_lines = node.lines.clone();
            self.flush_active(lines.start..node_lines.start, &mut stack);
            let (top, bottom) = outer_margins(node, false);
            let gap = stack.gap(top);
            let y = stack.height + gap;
            shift_floats(&mut floats, gap);

            let mut images = Vec::new();
            collect_images(node, &mut |request| {
                let state = image_state(Some(request), self.window, self.cx);
                images.push(match state {
                    ImageState::Loading => 0,
                    ImageState::Failed => 1,
                    ImageState::Ready(_) => 2,
                });
            });
            let known = self
                .view
                .page_cache
                .borrow()
                .heights
                .get(&index)
                .filter(|(drawn_with, _)| *drawn_with == images)
                .map(|(_, height)| *height);
            let active = self.touches_active(&node_lines);
            if let Some(height) = known
                && !active
                && floats.is_empty()
                && !contains_float(node)
                && (y + height < visible.start || y > visible.end)
            {
                let blank = div().h(px(height)).into_any_element();
                stack.push(blank, top, bottom, height);
                continue;
            }

            let before = stack.elements.len();
            self.node(node, frame, &mut floats, &mut stack);
            if stack.elements.len() == before {
                continue;
            }
            // Remember what was actually painted rather than an estimate, so
            // swapping a block for blank space never moves the page.
            if let Some(element) = stack.elements.pop() {
                let entity = self.cx.entity();
                let recorder = canvas(
                    move |bounds, _window, cx| {
                        entity.update(cx, |view, _cx| {
                            let height = f32::from(bounds.size.height) - gap;
                            let mut cache = view.page_cache.borrow_mut();
                            if active {
                                cache.heights.remove(&index);
                            } else {
                                cache.heights.insert(index, (images.clone(), height));
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full();
                stack.elements.push(
                    div()
                        .relative()
                        .child(recorder)
                        .child(element)
                        .into_any_element(),
                );
            }
        }
        self.flush_active(lines, &mut stack);
        stack.clear(&floats);
        stack
    }

    /// Draw blocks that nothing outside flows into: a table cell.
    fn contained(&mut self, nodes: &[Node], frame: &Frame) -> Stack {
        let mut floats = Vec::new();
        let mut stack = self.nodes(nodes, frame, 0..0, &mut floats);
        stack.clear(&floats);
        stack
    }

    /// Draw blocks beside the floats hanging next to them, and leave behind
    /// the floats that reach further down.
    fn nodes(
        &mut self,
        nodes: &[Node],
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
    ) -> Stack {
        let mut stack = Stack::default();
        for node in nodes {
            let node_lines = node.lines.clone();
            self.flush_active(lines.start..node_lines.start, &mut stack);
            shift_floats(floats, stack.gap(outer_margins(node, frame.in_list).0));
            self.node(node, frame, floats, &mut stack);
        }
        self.flush_active(lines, &mut stack);
        stack
    }

    /// Draw a container's content, which starts `left` and `right` in from the
    /// edges the floats are measured from.
    fn inset_nodes(
        &mut self,
        nodes: &[Node],
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
        (left, right): (f32, f32),
    ) -> Stack {
        let inset = |float: &Float| if float.right { right } else { left };
        let mut inner: Vec<Float> = floats
            .iter()
            .map(|float| Float {
                width: float.width - inset(float),
                ..*float
            })
            .filter(|float| float.width > 0.0)
            .collect();
        let stack = self.nodes(nodes, frame, lines, &mut inner);
        *floats = inner
            .iter()
            .map(|float| Float {
                width: float.width + inset(float),
                ..*float
            })
            .collect();
        stack
    }

    /// Draw the active lines in `lines` that nothing has drawn yet.
    fn flush_active(&mut self, lines: Range<usize>, stack: &mut Stack) {
        let pending: Vec<usize> = self
            .active
            .iter()
            .copied()
            .filter(|line| lines.contains(line) && !self.shown.contains(line))
            .collect();
        if !pending.is_empty() {
            let (element, height) = self.source_lines(&pending);
            stack.push(element, 0.0, BLOCK_MARGIN, height);
        }
    }

    /// The block's source, one line of text per line, markers and all.
    ///
    /// The height is for lines that do not wrap, which is all that is known
    /// before layout.
    fn source_lines(&mut self, lines: &[usize]) -> (AnyElement, f32) {
        self.shown.extend(lines.iter().copied());
        let mut height = 0.0;
        let mut rows = Vec::with_capacity(lines.len());
        for line in lines {
            let (row, line_height) = self.source_line(*line);
            rows.push(row);
            height += line_height;
        }
        (div().w_full().children(rows).into_any_element(), height)
    }

    fn source_line(&self, index: usize) -> (AnyElement, f32) {
        let row = &self.view.document.rows()[index];
        let start = row.source.start;
        let visual = row_visual(self.view, index, self.focused);
        let shaped = ShapedTextElement::new(
            self.cx.entity(),
            index,
            visual.text,
            visual.runs,
            visual.font_size,
            visual.line_height,
            visual.caret,
            TextAlign::Left,
        );
        let code = matches!(row.kind, RowKind::Code | RowKind::Fence);
        let element = div()
            .debug_selector(move || format!("md-row-{index}"))
            .w_full()
            .min_h(px(visual.line_height))
            .when(code, |element| {
                element.bg(theme::code_surface()).px(px(CODE_PADDING))
            })
            .child(shaped)
            .on_mouse_down(
                MouseButton::Left,
                self.cx
                    .listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.on_block_mouse_down(start, event, window, cx)
                    }),
            )
            .into_any_element();
        (element, visual.line_height)
    }

    fn node(&mut self, node: &Node, frame: &Frame, floats: &mut Vec<Float>, stack: &mut Stack) {
        let lines = node.lines.clone();
        let (top, bottom) = outer_margins(node, frame.in_list);
        let container = matches!(
            node.kind,
            NodeKind::List { .. }
                | NodeKind::Quote { .. }
                | NodeKind::Details { .. }
                | NodeKind::Indent(_)
                | NodeKind::Footnotes(_)
                | NodeKind::HeadingGroup { .. }
        );

        let editing = !container && self.touches_active(&lines);
        if editing && self.is_source(node) {
            // Several blocks can share the active lines (all the tags of one
            // HTML block); the source is drawn once, in place of the first.
            let run = self.active_run(&lines);
            if run.is_empty() {
                return;
            }
            let mut top = top;
            if let NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } = &node.kind
                && has_images(flow)
            {
                // Keep the pictures in view while their markup is edited.
                let layout = self.flow_layout(flow, frame, &[]);
                let element = self.flow_element(&layout, node);
                shift_floats(floats, layout.height);
                stack.push(element, top, 4.0, layout.height);
                top = 0.0;
            }
            let (element, height) = self.source_lines(&run);
            shift_floats(floats, height);
            stack.push(element, top, bottom, height);
            return;
        }
        if editing {
            self.shown.extend(lines.clone());
        }

        let (element, height) = match &node.kind {
            NodeKind::Paragraph(flow) => {
                let layout = self.text_layout(flow, node, frame, floats);
                *floats = layout.floats.clone();
                shift_floats(floats, layout.height);
                let element = self.flow_element(&layout, node);
                if layout.height == 0.0 {
                    stack.push_empty(element, top, bottom);
                    return;
                }
                (element, layout.height)
            }
            NodeKind::Heading { level, content } => {
                let inner = Frame {
                    style: FlowStyle::heading(*level, frame.style),
                    ..frame.clone()
                };
                let layout = self.text_layout(content, node, &inner, floats);
                let ruled = *level <= 2 && !frame.in_summary;
                let padding = if ruled {
                    inner.style.font_size * 0.3
                } else {
                    0.0
                };
                let height = layout.height + if ruled { padding + 1.0 } else { 0.0 };
                *floats = layout.floats.clone();
                shift_floats(floats, height);
                let element = div()
                    .w_full()
                    .when(ruled, |element| {
                        element
                            .pb(px(padding))
                            .border_b_1()
                            .border_color(theme::border())
                    })
                    .child(self.flow_element(&layout, node))
                    .into_any_element();
                (element, height)
            }
            NodeKind::Code(_) | NodeKind::Table(_) | NodeKind::Rule => {
                // These keep clear of a float: they start beside it, in the
                // width that is left.
                let (left, right) = float_insets(floats);
                let width = (frame.width - left - right).max(80.0);
                let (element, height) = match &node.kind {
                    NodeKind::Code(code) => self.code(code, node),
                    NodeKind::Table(table) => {
                        let inner = Frame {
                            width,
                            ..frame.clone()
                        };
                        self.table(table, node, &inner)
                    }
                    _ => self.rule(node, width),
                };
                shift_floats(floats, height);
                let element = div().pl(px(left)).pr(px(right)).child(element);
                (element.into_any_element(), height)
            }
            _ => {
                // The text inside a container flows around a float like any
                // other. At the left the whole container moves over instead,
                // or its bullets and bars would be drawn on top of the image.
                let left = float_insets(floats).0;
                let inner = Frame {
                    width: (frame.width - left).max(80.0),
                    ..frame.clone()
                };
                let mut beside: Vec<Float> =
                    floats.iter().filter(|float| float.right).copied().collect();
                let (element, height) = self.container(node, &inner, lines, &mut beside);
                floats.retain(|float| !float.right);
                shift_floats(floats, height);
                floats.extend(beside);
                (div().pl(px(left)).child(element).into_any_element(), height)
            }
        };
        stack.push(element, top, bottom, height);
    }

    /// Whether a block shows its source while it is edited.
    fn is_source(&self, node: &Node) -> bool {
        let document = &self.view.document;
        let html = document
            .rows()
            .get(node.lines.start)
            .and_then(|row| document.block(row.block))
            .is_some_and(is_html);
        html || match &node.kind {
            NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => has_images(flow),
            _ => false,
        }
    }

    /// A line across the page. While the caret is on it, its source is written
    /// over it, which leaves everything around it where it was.
    fn rule(&mut self, node: &Node, width: f32) -> (AnyElement, f32) {
        let editing = self.touches_active(&node.lines);
        let line = &self.view.document.rows()[node.lines.start].source;
        let source = if editing {
            line.clone()
        } else {
            line.end..line.end
        };
        let style = InlineStyle {
            marker: true,
            ..InlineStyle::default()
        };
        let flow = plain_flow(self.view.document.source(), source, style);
        let constraints = FlowConstraints {
            width,
            style: FlowStyle::body(),
            floats: Vec::new(),
        };
        let layout = Rc::new(layout_flow(&flow, &constraints, self.window, self.cx));
        let top = (RULE_HEIGHT - layout.height) / 2.0;
        let element = div()
            .w_full()
            .h(px(RULE_HEIGHT))
            .bg(theme::border())
            .relative()
            .child(
                div()
                    .absolute()
                    .top(px(top))
                    .left(px(0.0))
                    .when(editing, |element| {
                        element.pr(px(8.0)).child(
                            div()
                                .absolute()
                                .size_full()
                                .w(px(layout.right_edge() + 8.0))
                                .bg(theme::background()),
                        )
                    })
                    .child(self.flow_element(&layout, node)),
            )
            .into_any_element();
        (element, RULE_HEIGHT)
    }

    /// Draw a block that holds other blocks, leaving in `floats` the ones that
    /// reach below it.
    fn container(
        &mut self,
        node: &Node,
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
    ) -> (AnyElement, f32) {
        match &node.kind {
            NodeKind::List { items, .. } => self.list(items, frame, lines, floats),
            NodeKind::Quote { alert, children } => {
                self.quote(*alert, children, frame, lines, floats)
            }
            NodeKind::Details {
                index,
                open,
                summary,
                children,
            } => self.details(*index, *open, summary, children, frame, lines, floats),
            NodeKind::Indent(children) => {
                let inner = Frame {
                    width: frame.width - BLOCK_MARGIN,
                    ..frame.clone()
                };
                let insets = (BLOCK_MARGIN, 0.0);
                let stack = self.inset_nodes(children, &inner, lines, floats, insets);
                let element = div().pl(px(BLOCK_MARGIN)).children(stack.elements);
                (element.into_any_element(), stack.height)
            }
            NodeKind::HeadingGroup { level, children } => {
                let inner = Frame {
                    style: FlowStyle::heading(*level, frame.style),
                    ..frame.clone()
                };
                let stack = self.nodes(children, &inner, lines, floats);
                let ruled = *level <= 2 && !frame.in_summary;
                let element = div().w_full().children(stack.elements);
                if !ruled {
                    return (element.into_any_element(), stack.height);
                }
                // The rule keeps the last margin inside the heading.
                let padding = trailing(children, false) + inner.style.font_size * 0.3;
                let element = element
                    .pb(px(padding))
                    .border_b_1()
                    .border_color(theme::border());
                (element.into_any_element(), stack.height + padding + 1.0)
            }
            NodeKind::Footnotes(children) => {
                let inner = Frame {
                    style: FlowStyle {
                        font_size: 12.0,
                        line_height: 18.0,
                        color: theme::text_muted(),
                        ..frame.style
                    },
                    indent: FOOTNOTE_INDENT,
                    ..frame.clone()
                };
                shift_floats(floats, BLOCK_MARGIN + 1.0);
                let stack = self.nodes(children, &inner, lines, floats);
                let element = div()
                    .w_full()
                    .pt(px(BLOCK_MARGIN))
                    .border_t_1()
                    .border_color(theme::border())
                    .children(stack.elements);
                (
                    element.into_any_element(),
                    stack.height + BLOCK_MARGIN + 1.0,
                )
            }
            // `node` draws these itself.
            NodeKind::Paragraph(_)
            | NodeKind::Heading { .. }
            | NodeKind::Code(_)
            | NodeKind::Table(_)
            | NodeKind::Rule => (div().into_any_element(), 0.0),
        }
    }

    /// The unbroken run of active lines around `lines`, unless already shown.
    fn active_run(&self, lines: &Range<usize>) -> Vec<usize> {
        let Some(at) = self.active.iter().position(|line| lines.contains(line)) else {
            return Vec::new();
        };
        let mut start = at;
        while start > 0 && self.active[start - 1] + 1 == self.active[start] {
            start -= 1;
        }
        let mut end = at + 1;
        while end < self.active.len() && self.active[end] == self.active[end - 1] + 1 {
            end += 1;
        }
        self.active[start..end]
            .iter()
            .copied()
            .filter(|line| !self.shown.contains(line))
            .collect()
    }

    fn caret_listener(
        &self,
        fallback: usize,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        self.cx
            .listener(move |this, event: &MouseDownEvent, window, cx| {
                this.on_block_mouse_down(fallback, event, window, cx);
            })
    }

    fn flow_layout(&mut self, flow: &Flow, frame: &Frame, floats: &[Float]) -> Rc<FlowLayout> {
        let constraints = FlowConstraints {
            width: frame.width,
            style: frame.style,
            floats: floats.to_vec(),
        };
        let signature = image_signature(flow, self.window, self.cx);
        if let Some((known, images, layout)) = self.view.page_cache.borrow().flows.get(&flow.id)
            && *known == constraints
            && *images == signature
        {
            return layout.clone();
        }
        let layout = Rc::new(layout_flow(flow, &constraints, self.window, self.cx));
        self.view
            .page_cache
            .borrow_mut()
            .flows
            .insert(flow.id, (constraints, signature, layout.clone()));
        layout
    }

    /// Lay out a block's text, with the markers beside the caret if it is the
    /// block being edited.
    fn text_layout(
        &mut self,
        flow: &Flow,
        node: &Node,
        frame: &Frame,
        floats: &[Float],
    ) -> Rc<FlowLayout> {
        if !self.touches_active(&node.lines) {
            return self.flow_layout(flow, frame, floats);
        }
        let view = self.view;
        let live = view.document.live_flow(
            flow,
            node.lines.clone(),
            &view.shown.focus,
            &view.shown.breaks,
        );
        self.lay_out(&live, frame, floats)
    }

    /// Lay out a flow that is only good for this frame.
    fn lay_out(&mut self, flow: &Flow, frame: &Frame, floats: &[Float]) -> Rc<FlowLayout> {
        let constraints = FlowConstraints {
            width: frame.width,
            style: frame.style,
            floats: floats.to_vec(),
        };
        Rc::new(layout_flow(flow, &constraints, self.window, self.cx))
    }

    fn flow_element(&self, layout: &Rc<FlowLayout>, node: &Node) -> AnyElement {
        let line = node.lines.start;
        div()
            .debug_selector(move || format!("md-row-{line}"))
            .w_full()
            .child(self.painted(layout.clone(), self.is_editing(&node.lines)))
            .on_mouse_down(MouseButton::Left, self.caret_listener(node.source.start))
            .into_any_element()
    }

    /// A layout as an element, with whatever of the selection is in it.
    ///
    /// `editing` says this is the text that is drawn around the caret. Without
    /// that the caret is only here if it is on some text that is: while the
    /// mouse button is down it can be in any block.
    fn painted(&self, layout: Rc<FlowLayout>, editing: bool) -> FlowElement {
        let view = self.view;
        let caret = view.caret();
        let here = self.focused
            && view.active_block.is_some()
            && (editing || (view.editor.dragging && layout.distance(caret) == 0));
        FlowElement {
            view: self.cx.entity(),
            layout,
            selection: view.selection(),
            caret: here.then_some(caret),
            marked: view.editor.marked.clone(),
            scroller: None,
        }
    }

    fn code_layout(&mut self, code: &CodeBlock, node: &Node) -> Rc<FlowLayout> {
        if self.touches_active(&node.lines) {
            let view = self.view;
            let document = &view.document;
            let fence = |line: usize| {
                let row = document.rows().get(line)?;
                let written = &document.source()[row.source.clone()];
                let start = written.find(['`', '~'])?;
                (row.kind == RowKind::Fence).then(|| SourceLine {
                    text: &written[start..],
                    start: row.source.start + start,
                })
            };
            let (first, last) = (node.lines.start, node.lines.end - 1);
            let closing = (last > first).then(|| fence(last)).flatten();
            return Rc::new(layout_code(code, (fence(first), closing), self.window));
        }
        let key = node.source.start;
        if let Some(layout) = self.view.page_cache.borrow().codes.get(&key) {
            return layout.clone();
        }
        let layout = Rc::new(layout_code(code, (None, None), self.window));
        self.view
            .page_cache
            .borrow_mut()
            .codes
            .insert(key, layout.clone());
        layout
    }

    fn code(&mut self, code: &CodeBlock, node: &Node) -> (AnyElement, f32) {
        let start = node.source.start;
        let layout = self.code_layout(code, node);
        let first_line = node.lines.start;
        // Fences are written in the padding, so showing them moves nothing.
        let height = code.lines.len() as f32 * CODE_LINE_HEIGHT + 2.0 * CODE_PADDING;
        let fences = ((layout.height - code.lines.len() as f32 * CODE_LINE_HEIGHT) / FENCE_HEIGHT)
            .round() as usize;
        let handle = self
            .view
            .code_scrolls
            .borrow_mut()
            .entry(start)
            .or_default()
            .clone();
        let mut text = self.painted(layout.clone(), self.is_editing(&node.lines));
        text.scroller = Some(handle.clone());
        let mut scroller = div()
            .id(("md-code", start))
            .debug_selector(move || format!("md-row-{first_line}"))
            .w_full()
            .rounded(px(6.0))
            .bg(theme::code_surface())
            .overflow_x_scroll()
            .track_scroll(&handle)
            .on_mouse_down(MouseButton::Left, self.caret_listener(start))
            .child(
                // The padding is part of what scrolls, so the end of a long
                // line gets the same space as its start.
                div()
                    .px(px(CODE_PADDING))
                    .pt(px(if fences > 0 { 0.0 } else { CODE_PADDING }))
                    .pb(px(if fences > 1 { 0.0 } else { CODE_PADDING }))
                    .w(px(layout.width + 2.0 * CODE_PADDING))
                    .child(text),
            );
        // Without this a vertical wheel turns into a sideways scroll here
        // instead of moving the page.
        scroller.style().restrict_scroll_to_axis = Some(true);
        (scroller.into_any_element(), height)
    }

    fn list(
        &mut self,
        items: &[ListItem],
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
    ) -> (AnyElement, f32) {
        let indent = frame.indent;
        let inner = Frame {
            width: (frame.width - indent).max(80.0),
            in_list: true,
            indent: LIST_INDENT,
            ..frame.clone()
        };
        let mut stack = Stack::default();
        for (index, item) in items.iter().enumerate() {
            let item_lines = item.lines.clone();
            self.flush_active(lines.start..item_lines.start, &mut stack);
            let mut top = leading(&item.children, true);
            if index > 0 {
                top = top.max(ITEM_MARGIN);
            }
            let bottom = trailing(&item.children, true);
            shift_floats(floats, stack.gap(top));

            let first_line = item_lines.start;
            // The source of an item has its marker in it already.
            let source = self.active.contains(&first_line)
                && item
                    .children
                    .first()
                    .is_some_and(|child| self.is_source(child));
            let insets = (indent, 0.0);
            let mut content = self.inset_nodes(&item.children, &inner, item_lines, floats, insets);
            if content.elements.is_empty() {
                content = self.empty_item(item, &inner);
            }
            // An item without content is still a line with a marker on it.
            let height = content.height.max(frame.style.line_height);
            let gutter = self.marker(&item.marker, first_line, source, frame);
            let element = div()
                .flex()
                .flex_row()
                .w_full()
                .child(gutter)
                .child(
                    div()
                        .w(px(inner.width))
                        .flex_shrink_0()
                        .children(content.elements),
                )
                .into_any_element();
            stack.push(element, top, bottom, height);
        }
        self.flush_active(lines, &mut stack);
        let element = div().w_full().children(stack.elements);
        (element.into_any_element(), stack.height)
    }

    /// A place to click on an item without any text.
    fn empty_item(&mut self, item: &ListItem, frame: &Frame) -> Stack {
        let document = &self.view.document;
        let at = document.content_start(item.lines.start);
        let flow = plain_flow(document.source(), at..at, InlineStyle::default());
        let layout = self.lay_out(&flow, frame, &[]);
        let height = layout.height;
        let node = Node {
            kind: NodeKind::Paragraph(flow),
            source: at..at,
            lines: item.lines.clone(),
            margin: false,
        };
        let mut stack = Stack::default();
        stack.push(self.flow_element(&layout, &node), 0.0, 0.0, height);
        stack
    }

    fn marker(&self, marker: &Marker, line: usize, source: bool, frame: &Frame) -> Div {
        let style = frame.style;
        let gutter = div()
            .w(px(frame.indent))
            .h(px(style.line_height))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .pr(px(match marker {
                _ if frame.indent < LIST_INDENT => 4.0,
                Marker::Task(_) => 10.4,
                _ => 9.0,
            }))
            .text_color(style.color);
        // A checkbox is a control rather than punctuation, so it stays when
        // the item's source is showing.
        if let Marker::Task(checked) = marker {
            let checked = *checked;
            return gutter.child(
                div()
                    .debug_selector(move || format!("md-task-{line}"))
                    .size(px(13.0))
                    .rounded(px(3.0))
                    .border_1()
                    .border_color(theme::text_muted())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.0))
                    .when(checked, |element| {
                        element
                            .bg(theme::accent())
                            .border_color(theme::accent())
                            .text_color(theme::background())
                    })
                    .child(if checked { "\u{2713}" } else { "" })
                    .on_mouse_down(
                        MouseButton::Left,
                        self.cx.listener(move |this, _event, _window, cx| {
                            cx.stop_propagation();
                            this.toggle_tasks(line..line + 1, cx)
                        }),
                    ),
            );
        }
        if source {
            return gutter;
        }
        match marker {
            Marker::Number(number) => gutter
                .text_size(px(style.font_size))
                .whitespace_nowrap()
                .child(number.clone()),
            Marker::Bullet(level) => {
                let dot = div().size(px(5.0));
                gutter.child(match level {
                    0 => dot.rounded_full().bg(style.color),
                    1 => dot.rounded_full().border_1().border_color(style.color),
                    _ => dot.bg(style.color),
                })
            }
            Marker::Task(_) => gutter,
        }
    }

    fn quote(
        &mut self,
        alert: Option<AlertKind>,
        children: &[Node],
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
    ) -> (AnyElement, f32) {
        let mut inner = Frame {
            width: (frame.width - QUOTE_BAR - 2.0 * QUOTE_PADDING).max(80.0),
            in_list: false,
            ..frame.clone()
        };
        if alert.is_none() {
            inner.style.color = theme::text_muted();
        }
        // The marker's own line shows its source in place of the title. Editing
        // any other line leaves the title alone, so the page does not jump.
        let editing = self.touches_active(&(lines.start..lines.start + 1));
        // The title's margin and the first block's collapse into one.
        let title_margin = BLOCK_MARGIN.max(leading(children, false));
        let title = match alert {
            Some(_) if !editing => ALERT_TITLE + title_margin,
            _ => 0.0,
        };
        let padding = if alert.is_some() { ALERT_PADDING } else { 0.0 };
        shift_floats(floats, title + padding);
        let insets = (QUOTE_BAR + QUOTE_PADDING, QUOTE_PADDING);
        let stack = self.inset_nodes(children, &inner, lines, floats, insets);
        shift_floats(floats, padding);
        let height = stack.height + title + 2.0 * padding;
        let color = alert.map_or(theme::quote_bar(), theme::alert);
        let element = div()
            .w_full()
            .border_l(px(QUOTE_BAR))
            .border_color(color)
            .px(px(QUOTE_PADDING))
            .when_some(alert, |element, kind| {
                let (icon, title) = alert_label(kind);
                element.py(px(padding)).when(!editing, |element| {
                    element.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .pb(px(title_margin))
                            .text_color(color)
                            .text_size(px(16.0))
                            .line_height(px(ALERT_TITLE))
                            .font_family(theme::prose_font())
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(self.icon(icon, kind))
                            .child(title),
                    )
                })
            })
            .children(stack.elements)
            .into_any_element();
        (element, height)
    }

    /// One of GitHub's own 16-point icons, in the alert's colour.
    fn icon(&self, path: &'static str, kind: AlertKind) -> AnyElement {
        let color: gpui::Rgba = theme::alert(kind).into();
        let channel = |value: f32| (value * 255.0).round() as u8;
        let source = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" \
             viewBox=\"0 0 16 16\"><path fill=\"#{:02x}{:02x}{:02x}\" d=\"{path}\"/></svg>",
            channel(color.r),
            channel(color.g),
            channel(color.b),
        );
        let request = ImageRequest::Svg(source.into());
        gpui::img(move |window: &mut Window, cx: &mut App| {
            match image_state(Some(&request), window, cx) {
                ImageState::Ready(image) => Some(Ok(image.data)),
                _ => None,
            }
        })
        .size(px(16.0))
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn details(
        &mut self,
        index: usize,
        open: bool,
        summary: &[Node],
        children: &[Node],
        frame: &Frame,
        lines: Range<usize>,
        floats: &mut Vec<Float>,
    ) -> (AnyElement, f32) {
        let first_line = lines.start;
        // The caret can walk into a closed section; showing the lines it is on
        // means opening it.
        let editing = self.touches_active(&lines);
        let open = open != self.view.toggled_details.contains(&index) || editing;

        let inner = Frame {
            width: (frame.width - DETAILS_MARKER).max(80.0),
            in_list: false,
            ..frame.clone()
        };
        let mut stack = Stack::default();
        self.flush_active(lines.start..first_line + 1, &mut stack);
        let summary_active = summary.iter().any(|node| self.touches_active(&node.lines));
        if !summary_active {
            let insets = (DETAILS_MARKER, 0.0);
            let nothing = first_line..first_line;
            let label = Frame {
                in_summary: true,
                ..inner.clone()
            };
            let heading = self.inset_nodes(summary, &label, nothing, floats, insets);
            // The marker sits on the first line, whatever size that line is.
            let line_height = match summary.first().map(|node| &node.kind) {
                Some(NodeKind::Heading { level, .. }) => {
                    FlowStyle::heading(*level, frame.style).line_height
                }
                _ => frame.style.line_height,
            };
            let element = div()
                .id(("md-details", index))
                .debug_selector(move || format!("md-details-{first_line}"))
                .flex()
                .flex_row()
                .w_full()
                .cursor_pointer()
                .capture_any_mouse_down(self.cx.listener(
                    move |this, event: &MouseDownEvent, _window, cx| {
                        if event.button == MouseButton::Left {
                            cx.stop_propagation();
                            this.toggle_details(index, cx);
                        }
                    },
                ))
                .child(
                    div()
                        .w(px(DETAILS_MARKER))
                        .h(px(line_height))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .text_size(px(10.0))
                        .text_color(frame.style.color)
                        .child(if open { "\u{25bc}" } else { "\u{25b6}" }),
                )
                .child(div().w(px(inner.width)).children(heading.elements));
            let height = heading.height.max(line_height);
            stack.push(element.into_any_element(), 0.0, heading.bottom, height);
        }
        if open {
            let top = leading(children, false);
            shift_floats(floats, stack.gap(top));
            let body = self.nodes(children, frame, lines, floats);
            if !body.elements.is_empty() {
                let content = div().w_full().children(body.elements).into_any_element();
                stack.push(content, top, body.bottom, body.height);
            }
        }
        let element = div().w_full().children(stack.elements);
        (element.into_any_element(), stack.height)
    }

    fn table(&mut self, table: &RenderTable, node: &Node, frame: &Frame) -> (AnyElement, f32) {
        let mut frame = frame.clone();
        frame.style.tabular = true;
        let frame = &frame;
        let grid = table
            .markdown
            .then(|| {
                let line = self.view.document.line_of(node.source.start);
                self.view
                    .document
                    .tables()
                    .iter()
                    .position(|table| table.lines.start == line)
            })
            .flatten();
        let widths = self.column_widths(table, grid, frame);
        let total: f32 = widths.iter().sum::<f32>() + 1.0;

        // Which columns a cell from an earlier row still covers.
        let mut covered = vec![0usize; table.columns];
        let mut rows = Vec::with_capacity(table.rows.len());
        let mut height = 1.0;
        for (row_index, row) in table.rows.iter().enumerate() {
            let mut cells = Vec::with_capacity(row.cells.len());
            let mut column = 0;
            let mut row_height = 2.0 * CELL_PADDING_Y + 1.0;
            for cell in &row.cells {
                while column < cell.column {
                    cells.push(blank_cell(widths[column], covered[column] > 0));
                    column += 1;
                }
                let span = column..(column + cell.column_span).min(table.columns);
                let width: f32 = widths[span.clone()].iter().sum();
                let (element, cell_height) = self.cell(cell, width, frame, grid, row_index);
                cells.push(element);
                row_height = row_height.max(cell_height);
                covered[span.clone()].fill(cell.row_span);
                column = span.end;
            }
            while column < table.columns {
                cells.push(blank_cell(widths[column], covered[column] > 0));
                column += 1;
            }
            height += row_height;
            for rows in &mut covered {
                *rows = rows.saturating_sub(1);
            }
            rows.push(
                div()
                    .flex()
                    .flex_row()
                    .w(px(total))
                    .when(row_index % 2 == 0 && row_index > 0, |element| {
                        element.bg(theme::row_alternate())
                    })
                    .children(cells),
            );
        }

        let body = div()
            .w(px(total))
            .flex_shrink_0()
            .border_r_1()
            .border_b_1()
            .border_color(theme::border())
            .children(rows);
        let mut scroller = div()
            .id(("md-table", node.source.start))
            .w_full()
            .flex()
            .flex_row()
            .overflow_x_scroll()
            .when(total <= frame.width, |element| match table.alignment {
                Alignment::Center => element.justify_center(),
                Alignment::Right => element.justify_end(),
                _ => element,
            })
            .child(body);
        scroller.style().restrict_scroll_to_axis = Some(true);
        (scroller.into_any_element(), height)
    }

    fn cell(
        &mut self,
        cell: &RenderCell,
        width: f32,
        frame: &Frame,
        grid: Option<usize>,
        row: usize,
    ) -> (AnyElement, f32) {
        let inner = Frame {
            width: (width - 2.0 * CELL_PADDING_X - 1.0).max(1.0),
            in_list: false,
            ..frame.clone()
        };
        let position = grid.map(|table| CellPosition {
            table,
            row,
            column: cell.column,
        });
        // The caret is in one cell of the row, so the others are not being
        // edited even though they are on its line.
        let active = std::mem::take(&mut self.active);
        let fresh = position.and_then(|position| self.cell_flow(cell, position));
        let content = match &fresh {
            Some(flow) => {
                let layout = self.lay_out(flow, &inner, &[]);
                let editing = self.cell == position && self.view.cell == position;
                let mut stack = Stack::default();
                let height = layout.height;
                let element = self.painted(layout, editing).into_any_element();
                stack.push(element, 0.0, 0.0, height);
                stack
            }
            None => self.contained(&cell.children, &inner),
        };
        self.active = active;
        // Nothing outside the cell collapses with its first margin.
        let top = leading(&cell.children, false);
        let height = top + content.height + 2.0 * CELL_PADDING_Y + 1.0;
        let column = cell.column;
        let start = cell.source.start;
        let element = div()
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_center()
            .border_l_1()
            .border_t_1()
            .border_color(theme::border())
            .px(px(CELL_PADDING_X))
            .py(px(CELL_PADDING_Y))
            .min_h(px(2.0 * CELL_PADDING_Y + 1.0))
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .pt(px(top))
                    .children(content.elements),
            );
        let element = match grid {
            // A click has to reach the grid editor with its cell, before the
            // text inside takes it as an ordinary caret position.
            Some(table) => element
                .debug_selector(move || format!("table-cell-{table}-{row}-{column}"))
                .capture_any_mouse_down(self.cx.listener(
                    move |this, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left {
                            cx.stop_propagation();
                            let cell = CellPosition { table, row, column };
                            this.on_cell_mouse_down(cell, event, window, cx);
                        }
                    },
                ))
                .into_any_element(),
            None => element
                .on_mouse_down(MouseButton::Left, self.caret_listener(start))
                .into_any_element(),
        };
        (element, height)
    }

    /// The text of a Markdown table's cell, when it is not simply the one that
    /// was rendered: the cell is being edited, or it is empty and needs a place
    /// for the caret.
    fn cell_flow(&self, cell: &RenderCell, position: CellPosition) -> Option<Flow> {
        let view = self.view;
        let source = view.cell_source(position)?;
        let editing = self.cell == Some(position);
        let rendered = match cell.children.as_slice() {
            [node] => match &node.kind {
                NodeKind::Paragraph(flow) if !has_images(flow) => Some(flow),
                _ => None,
            },
            _ => None,
        };
        if let Some(flow) = rendered {
            let live = || (view.document).live_text(flow, source, &view.shown.focus, &[]);
            return editing.then(live);
        }
        if !editing && !cell.children.is_empty() {
            return None;
        }
        let table = view.document.tables().get(position.table)?;
        let mut flow = plain_flow(view.document.source(), source, InlineStyle::default());
        flow.alignment = table.alignments.get(position.column).copied()?;
        Some(flow)
    }

    fn column_widths(
        &mut self,
        table: &RenderTable,
        grid: Option<usize>,
        frame: &Frame,
    ) -> Vec<f32> {
        let chrome = 2.0 * CELL_PADDING_X + 1.0;
        let blank = Column {
            min: chrome,
            max: chrome,
            ..Column::default()
        };
        let mut columns = vec![blank; table.columns];
        let mut spanning = Vec::new();
        let cells = table
            .rows
            .iter()
            .enumerate()
            .flat_map(|(index, row)| row.cells.iter().map(move |cell| (index, cell)));
        for (row, cell) in cells {
            let style = FlowStyle {
                tabular: true,
                ..frame.style
            };
            let fresh = grid.and_then(|table| {
                let column = cell.column;
                self.cell_flow(cell, CellPosition { table, row, column })
            });
            let content = match &fresh {
                Some(flow) => measure_flow(flow, style, self.window, self.cx),
                None => self.measure_nodes(&cell.children, style),
            };
            let mut wants = Column {
                min: content.min + chrome,
                max: content.max + chrome,
                ..Column::default()
            };
            match cell.width {
                Some(Length::Pixels(pixels)) => {
                    wants.max = pixels.max(wants.min);
                    wants.fixed = true;
                }
                Some(Length::Fraction(share)) => wants.share = Some(share),
                None => {}
            }
            if cell.column_span == 1 {
                columns[cell.column].include(wants);
            } else {
                let end = (cell.column + cell.column_span).min(table.columns);
                spanning.push((cell.column..end, wants));
            }
        }
        for (span, wants) in spanning {
            let columns = &mut columns[span];
            let min: f32 = columns.iter().map(|column| column.min).sum();
            let max: f32 = columns.iter().map(|column| column.max).sum();
            for column in columns {
                let part = column.max / max.max(1.0);
                column.min += (wants.min - min).max(0.0) * part;
                column.max += (wants.max - max).max(0.0) * part;
                column.max = column.max.max(column.min);
            }
        }
        share_width(&columns, frame.width - 1.0)
    }

    fn measure_nodes(&mut self, nodes: &[Node], style: FlowStyle) -> Intrinsic {
        let mut out = Intrinsic::default();
        for node in nodes {
            let wants = self.measure_node(node, style);
            out.min = out.min.max(wants.min);
            out.max = out.max.max(wants.max);
        }
        out
    }

    fn measure_node(&mut self, node: &Node, style: FlowStyle) -> Intrinsic {
        let widen = |wants: Intrinsic, by: f32| Intrinsic {
            min: wants.min + by,
            max: wants.max + by,
        };
        match &node.kind {
            NodeKind::Paragraph(flow) => self.measure_flow(flow, style),
            NodeKind::Heading { level, content } => {
                self.measure_flow(content, FlowStyle::heading(*level, style))
            }
            NodeKind::Code(code) => {
                let width = self.code_layout(code, node).width;
                let width = width + 2.0 * CODE_PADDING;
                Intrinsic {
                    min: width.min(160.0),
                    max: width,
                }
            }
            NodeKind::List { items, .. } => {
                let mut out = Intrinsic::default();
                for item in items {
                    let wants = self.measure_nodes(&item.children, style);
                    out.min = out.min.max(wants.min);
                    out.max = out.max.max(wants.max);
                }
                widen(out, LIST_INDENT)
            }
            NodeKind::Quote { children, .. } => widen(
                self.measure_nodes(children, style),
                QUOTE_BAR + 2.0 * QUOTE_PADDING,
            ),
            NodeKind::Table(table) => {
                let frame = Frame {
                    width: f32::MAX,
                    style,
                    in_list: false,
                    indent: LIST_INDENT,
                    in_summary: false,
                };
                let max = self.column_widths(table, None, &frame).iter().sum::<f32>() + 1.0;
                Intrinsic {
                    min: max.min(160.0),
                    max,
                }
            }
            NodeKind::Rule => Intrinsic::default(),
            NodeKind::Details {
                summary, children, ..
            } => {
                let summary = widen(self.measure_nodes(summary, style), DETAILS_MARKER);
                let body = self.measure_nodes(children, style);
                Intrinsic {
                    min: summary.min.max(body.min),
                    max: summary.max.max(body.max),
                }
            }
            NodeKind::HeadingGroup { level, children } => {
                self.measure_nodes(children, FlowStyle::heading(*level, style))
            }
            NodeKind::Indent(children) => widen(self.measure_nodes(children, style), BLOCK_MARGIN),
            NodeKind::Footnotes(children) => self.measure_nodes(children, style),
        }
    }

    fn measure_flow(&mut self, flow: &Flow, style: FlowStyle) -> Intrinsic {
        let signature = image_signature(flow, self.window, self.cx);
        if let Some((images, wants)) = self.view.page_cache.borrow().intrinsics.get(&flow.id)
            && *images == signature
        {
            return *wants;
        }
        let wants = measure_flow(flow, style, self.window, self.cx);
        self.view
            .page_cache
            .borrow_mut()
            .intrinsics
            .insert(flow.id, (signature, wants));
        wants
    }
}

/// What a table column asks for.
#[derive(Debug, Clone, Copy, Default)]
struct Column {
    min: f32,
    max: f32,
    /// Whether `max` is a width the author wrote.
    fixed: bool,
    /// The share of the table's width the author asked for.
    share: Option<f32>,
}

impl Column {
    fn include(&mut self, cell: Self) {
        self.min = self.min.max(cell.min);
        // A written width replaces what the content would like, but the widest
        // written width in the column wins.
        self.max = match (self.fixed, cell.fixed) {
            (true, false) => self.max,
            (false, true) => cell.max,
            _ => self.max.max(cell.max),
        }
        .max(self.min);
        self.fixed |= cell.fixed;
        self.share = match (self.share, cell.share) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
}

/// Divide a table's width among its columns by the algorithm browsers use for
/// `table-layout: auto`.
///
/// The table is as wide as its content likes, up to `available`. From every
/// column at its minimum, width is given first to the columns asking for a
/// share, then to those with a written width, then to the rest, each group
/// growing in step. Whatever is left over widens the columns without a request.
fn share_width(columns: &[Column], available: f32) -> Vec<f32> {
    let sum = |size: &dyn Fn(&Column) -> f32| columns.iter().map(size).sum::<f32>();
    let min = sum(&|column| column.min);

    let shares = sum(&|column| column.share.unwrap_or(0.0)).min(1.0);
    let others = sum(&|column| {
        if column.share.is_some() {
            0.0
        } else {
            column.max
        }
    });
    let mut wanted = sum(&|column| column.max);
    for column in columns {
        if let Some(share) = column.share.filter(|share| *share > 0.0) {
            wanted = wanted.max(column.max / share);
        }
    }
    if shares > 0.0 && others > 0.0 {
        wanted = wanted.max(others / (1.0 - shares).max(0.001));
    }
    let total = wanted.min(available).max(min);

    // The largest size each column takes when its own group is served.
    let goals: Vec<f32> = columns
        .iter()
        .map(|column| match column.share {
            Some(share) => (share * total).max(column.min),
            None => column.max,
        })
        .collect();
    let mut widths: Vec<f32> = columns.iter().map(|column| column.min).collect();
    let mut left = total - min;
    let group = |column: &Column| match column {
        Column { share: Some(_), .. } => 0,
        Column { fixed: true, .. } => 1,
        _ => 2,
    };
    for turn in 0..3 {
        let members: Vec<usize> = (0..columns.len())
            .filter(|index| group(&columns[*index]) == turn)
            .collect();
        let growth: f32 = members
            .iter()
            .map(|index| goals[*index] - widths[*index])
            .sum();
        if growth <= 0.0 {
            continue;
        }
        let part = (left / growth).clamp(0.0, 1.0);
        for index in members {
            widths[index] += (goals[index] - widths[index]) * part;
        }
        left -= growth * part;
    }

    if left > 0.01
        && let Some(turn) = columns.iter().map(group).max()
    {
        let weight = |column: &Column| match column.share {
            _ if group(column) != turn => 0.0,
            Some(share) => share,
            None => column.max,
        };
        let weights = sum(&weight).max(0.001);
        for (width, column) in widths.iter_mut().zip(columns) {
            *width += left * weight(column) / weights;
        }
    }
    widths
}

/// Move floats up by the height of what was just placed beside them.
fn shift_floats(floats: &mut Vec<Float>, height: f32) {
    for float in floats.iter_mut() {
        float.bottom -= height;
    }
    floats.retain(|float| float.bottom > 0.5);
}

fn float_insets(floats: &[Float]) -> (f32, f32) {
    let widest = |right: bool| {
        floats
            .iter()
            .filter(|float| float.right == right)
            .map(|float| float.width)
            .fold(0.0, f32::max)
    };
    (widest(false), widest(true))
}

fn blank_cell(width: f32, continues: bool) -> AnyElement {
    div()
        .w(px(width))
        .flex_shrink_0()
        .border_l_1()
        .border_color(theme::border())
        .when(!continues, |element| element.border_t_1())
        .into_any_element()
}

fn has_images(flow: &Flow) -> bool {
    flow.inlines
        .iter()
        .any(|inline| matches!(inline, Inline::Image(_)))
}

fn contains_float(node: &Node) -> bool {
    match &node.kind {
        NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => flow
            .inlines
            .iter()
            .any(|inline| matches!(inline, Inline::Image(image) if image.float != Alignment::None)),
        _ => false,
    }
}

fn collect_images(node: &Node, visit: &mut impl FnMut(&ImageRequest)) {
    let mut children = |nodes: &[Node]| {
        for node in nodes {
            collect_images(node, visit);
        }
    };
    match &node.kind {
        NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => {
            for inline in &flow.inlines {
                if let Inline::Image(image) = inline
                    && let Some(request) = ImageRequest::new(&image.location)
                {
                    visit(&request);
                }
            }
        }
        NodeKind::List { items, .. } => {
            for item in items {
                children(&item.children);
            }
        }
        NodeKind::Table(table) => {
            for cell in table.rows.iter().flat_map(|row| &row.cells) {
                children(&cell.children);
            }
        }
        NodeKind::Details {
            summary,
            children: body,
            ..
        } => {
            children(summary);
            children(body);
        }
        NodeKind::Quote {
            children: nodes, ..
        }
        | NodeKind::HeadingGroup {
            children: nodes, ..
        }
        | NodeKind::Indent(nodes)
        | NodeKind::Footnotes(nodes) => children(nodes),
        NodeKind::Code(_) | NodeKind::Rule => {}
    }
}

/// GitHub's icon and title for an alert. The paths are from Octicons, which
/// GitHub publishes under the MIT licence.
fn alert_label(kind: AlertKind) -> (&'static str, &'static str) {
    match kind {
        AlertKind::Note => (
            "M0 8a8 8 0 1 1 16 0A8 8 0 0 1 0 8Zm8-6.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13ZM6.5 7.75A.75.75 0 0 1 7.25 7h1a.75.75 0 0 1 .75.75v2.75h.25a.75.75 0 0 1 0 1.5h-2a.75.75 0 0 1 0-1.5h.25v-2h-.25a.75.75 0 0 1-.75-.75ZM8 6a1 1 0 1 1 0-2 1 1 0 0 1 0 2Z",
            "Note",
        ),
        AlertKind::Tip => (
            "M8 1.5c-2.363 0-4 1.69-4 3.75 0 .984.424 1.625.984 2.304l.214.253c.223.264.47.556.673.848.284.411.537.896.621 1.49a.75.75 0 0 1-1.484.211c-.04-.282-.163-.547-.37-.847a8.456 8.456 0 0 0-.542-.68c-.084-.1-.173-.205-.268-.32C3.201 7.75 2.5 6.766 2.5 5.25 2.5 2.31 4.863 0 8 0s5.5 2.31 5.5 5.25c0 1.516-.701 2.5-1.328 3.259-.095.115-.184.22-.268.319-.207.245-.383.453-.541.681-.208.3-.33.565-.37.847a.751.751 0 0 1-1.485-.212c.084-.593.337-1.078.621-1.489.203-.292.45-.584.673-.848.075-.088.147-.173.213-.253.561-.679.985-1.32.985-2.304 0-2.06-1.637-3.75-4-3.75ZM5.75 12h4.5a.75.75 0 0 1 0 1.5h-4.5a.75.75 0 0 1 0-1.5ZM6 15.25a.75.75 0 0 1 .75-.75h2.5a.75.75 0 0 1 0 1.5h-2.5a.75.75 0 0 1-.75-.75Z",
            "Tip",
        ),
        AlertKind::Important => (
            "M0 1.75C0 .784.784 0 1.75 0h12.5C15.216 0 16 .784 16 1.75v9.5A1.75 1.75 0 0 1 14.25 13H8.06l-2.573 2.573A1.458 1.458 0 0 1 3 14.543V13H1.75A1.75 1.75 0 0 1 0 11.25Zm1.75-.25a.25.25 0 0 0-.25.25v9.5c0 .138.112.25.25.25h2a.75.75 0 0 1 .75.75v2.19l2.72-2.72a.749.749 0 0 1 .53-.22h6.5a.25.25 0 0 0 .25-.25v-9.5a.25.25 0 0 0-.25-.25Zm7 2.25v2.5a.75.75 0 0 1-1.5 0v-2.5a.75.75 0 0 1 1.5 0ZM9 9a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z",
            "Important",
        ),
        AlertKind::Warning => (
            "M6.457 1.047c.659-1.234 2.427-1.234 3.086 0l6.082 11.378A1.75 1.75 0 0 1 14.082 15H1.918a1.75 1.75 0 0 1-1.543-2.575Zm1.763.707a.25.25 0 0 0-.44 0L1.698 13.132a.25.25 0 0 0 .22.368h12.164a.25.25 0 0 0 .22-.368Zm.53 3.996v2.5a.75.75 0 0 1-1.5 0v-2.5a.75.75 0 0 1 1.5 0ZM9 11a1 1 0 1 1-2 0 1 1 0 0 1 2 0Z",
            "Warning",
        ),
        AlertKind::Caution => (
            "M4.47.22A.749.749 0 0 1 5 0h6c.199 0 .389.079.53.22l4.25 4.25c.141.14.22.331.22.53v6a.749.749 0 0 1-.22.53l-4.25 4.25A.749.749 0 0 1 11 16H5a.749.749 0 0 1-.53-.22L.22 11.53A.749.749 0 0 1 0 11V5c0-.199.079-.389.22-.53Zm.84 1.28L1.5 5.31v5.38l3.81 3.81h5.38l3.81-3.81V5.31L10.69 1.5ZM8 4a.75.75 0 0 1 .75.75v3.5a.75.75 0 0 1-1.5 0v-3.5A.75.75 0 0 1 8 4Zm0 8a1 1 0 1 1 0-2 1 1 0 0 1 0 2Z",
            "Caution",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The widths a browser gave the same columns in a table 830px wide.
    #[test]
    fn columns_share_a_table_as_a_browser_shares_it() {
        let column = |min: f32, max: f32| Column {
            min,
            max,
            ..Column::default()
        };
        let half = Column {
            share: Some(0.5),
            ..column(50.0, 120.0)
        };
        let written = Column {
            fixed: true,
            ..column(50.0, 200.0)
        };
        let cases: [(&[Column], &[f32]); 5] = [
            (
                &[
                    column(60.0, 300.0),
                    column(100.0, 900.0),
                    column(80.0, 200.0),
                ],
                &[182.1, 506.9, 141.0],
            ),
            // Content that fits leaves the table narrow.
            (
                &[column(60.0, 200.0), column(100.0, 300.0)],
                &[200.0, 300.0],
            ),
            (&[half, column(70.0, 300.0)], &[300.0, 300.0]),
            (&[written, column(70.0, 900.0)], &[200.0, 630.0]),
            // Content that cannot shrink makes the table scroll.
            (
                &[column(400.0, 900.0), column(600.0, 900.0)],
                &[400.0, 600.0],
            ),
        ];
        for (columns, expected) in cases {
            let widths = share_width(columns, 830.0);
            assert!(
                widths
                    .iter()
                    .zip(expected)
                    .all(|(width, expected)| (width - expected).abs() < 0.1),
                "{widths:?} should be {expected:?}"
            );
        }
    }
}
