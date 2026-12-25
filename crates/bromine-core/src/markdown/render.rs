//! The page a Markdown document renders to.
//!
//! The rows in [`super::Row`] describe source lines, which is what an editor
//! needs. A reader needs the other shape: paragraphs whose soft line breaks are
//! spaces, badges side by side, tables with formatted cells, blocks nested in
//! blocks. This module turns the element tree into that shape and applies the
//! same rules GitHub's stylesheet and sanitizer do, so the view only has to
//! draw it.

use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use super::dom::{self, DomNode, Element, is_heading, is_table_part};
use super::highlight::{Token, highlight};
use super::parse::{parse_alignment, resolve_image};
use super::{Alignment, ImageLocation};

/// One block of the rendered page.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    /// The source this block came from, tags and markers included.
    pub source: Range<usize>,
    /// The source lines it came from.
    pub lines: Range<usize>,
    /// Whether the block is set apart from its neighbours by a margin. Loose
    /// text in a `<div>` and the content of a tight list item are not.
    pub margin: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    Paragraph(Flow),
    Heading {
        level: u8,
        content: Flow,
    },
    /// A heading written in HTML that holds several paragraphs, such as a logo
    /// with a line of links under it.
    HeadingGroup {
        level: u8,
        children: Vec<Node>,
    },
    Code(CodeBlock),
    List {
        ordered: bool,
        items: Vec<ListItem>,
    },
    Quote {
        alert: Option<AlertKind>,
        children: Vec<Node>,
    },
    Table(RenderTable),
    Rule,
    Details {
        /// How many sections start before this one. Unlike its offset, this
        /// stays the same while the text above it is edited.
        index: usize,
        open: bool,
        summary: Vec<Node>,
        children: Vec<Node>,
    },
    /// A definition's body, indented under its term.
    Indent(Vec<Node>),
    Footnotes(Vec<Node>),
}

/// A run of inline content that wraps as one paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct Flow {
    /// Unique within one parse of the document, so a view can cache layouts.
    pub id: usize,
    pub inlines: Vec<Inline>,
    pub alignment: Alignment,
    /// The source of each inline element in the flow, markers and tags
    /// included, which is what says which hidden markers belong together.
    pub spans: Vec<InlineSpan>,
}

/// An inline element, with its markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSpan {
    pub source: Range<usize>,
    pub format: Option<InlineFormat>,
}

/// A way to format words that has a command of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineFormat {
    Bold,
    Italic,
    Strikethrough,
    /// Markdown has no underline. GitHub keeps `<ins>`, which draws one.
    Underline,
    Code,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text(InlineText),
    Image(InlineImage),
    Break,
}

/// Text in one style. When `text` and `source` have equal lengths they match
/// byte for byte; otherwise the text stands for the source as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct InlineText {
    pub text: String,
    pub source: Range<usize>,
    pub style: InlineStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub keyboard: bool,
    pub strikethrough: bool,
    pub underline: bool,
    pub highlighted: bool,
    pub script: Script,
    pub link: Option<Arc<str>>,
    /// Punctuation that is only shown because the caret is beside it. A parse
    /// never makes any; see [`super::MarkdownDocument::live_flow`].
    pub marker: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Script {
    #[default]
    Normal,
    Super,
    Sub,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineImage {
    pub alt: String,
    pub destination: String,
    pub location: ImageLocation,
    pub width: Option<Length>,
    pub height: Option<Length>,
    /// `Left` or `Right` when `align` asks text to flow around the image.
    pub float: Alignment,
    pub place: ImagePlace,
    pub link: Option<Arc<str>>,
    pub source: Range<usize>,
}

/// Where an image sits on the line it is part of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImagePlace {
    /// Standing on the baseline.
    #[default]
    Baseline,
    /// Its centre on the baseline.
    Centered,
    /// Its centre halfway up the lowercase letters.
    Middle,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Pixels(f32),
    /// A fraction of the available width, where 1.0 is all of it.
    Fraction(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeBlock {
    pub language: String,
    pub lines: Vec<CodeLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CodeLine {
    pub text: String,
    /// The length of each token, covering `text` exactly.
    pub tokens: Vec<(usize, Token)>,
    /// Where the line is in the source. As with [`InlineText`], a range as long
    /// as the text matches it byte for byte.
    pub source: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub marker: Marker,
    pub children: Vec<Node>,
    pub source: Range<usize>,
    /// The source lines it came from.
    pub lines: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Marker {
    /// A bullet, by nesting level: disc, circle, then square.
    Bullet(usize),
    Number(String),
    Task(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderTable {
    /// Whether this came from Markdown pipes, and so has an editable grid.
    pub markdown: bool,
    pub alignment: Alignment,
    pub rows: Vec<RenderRow>,
    pub columns: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderRow {
    pub cells: Vec<RenderCell>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RenderCell {
    /// The grid column, after making room for cells spanning from above.
    pub column: usize,
    pub column_span: usize,
    pub row_span: usize,
    pub header: bool,
    pub width: Option<Length>,
    pub children: Vec<Node>,
    pub source: Range<usize>,
}

/// Render a document to blocks.
pub(super) fn render(source: &str, base_dir: &Path) -> Vec<Node> {
    let mut converter = Converter {
        source,
        base_dir,
        next_flow: 0,
        next_details: 0,
    };
    let mut out = Output::default();
    let context = Context::default();
    converter.walk_all(&dom::build(source), &context, &mut out);
    converter.flush(&mut out, &context);

    let starts: Vec<usize> = std::iter::once(0)
        .chain(source.match_indices('\n').map(|(index, _)| index + 1))
        .collect();
    find_lines(&mut out.nodes, &|range: &Range<usize>| {
        // A block's source includes the line break that ends it.
        let last = range.end.saturating_sub(1).max(range.start);
        let line = |offset: usize| starts.partition_point(|start| *start <= offset);
        line(range.start) - 1..line(last)
    });
    out.nodes
}

fn find_lines(nodes: &mut [Node], lines_of: &impl Fn(&Range<usize>) -> Range<usize>) {
    for node in nodes {
        node.lines = lines_of(&node.source);
        match &mut node.kind {
            NodeKind::List { items, .. } => {
                for item in items {
                    item.lines = lines_of(&item.source);
                    find_lines(&mut item.children, lines_of);
                }
            }
            NodeKind::Table(table) => {
                for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                    find_lines(&mut cell.children, lines_of);
                }
            }
            NodeKind::Details {
                summary, children, ..
            } => {
                find_lines(summary, lines_of);
                find_lines(children, lines_of);
            }
            NodeKind::HeadingGroup { children, .. }
            | NodeKind::Quote { children, .. }
            | NodeKind::Indent(children)
            | NodeKind::Footnotes(children) => find_lines(children, lines_of),
            NodeKind::Paragraph(_)
            | NodeKind::Heading { .. }
            | NodeKind::Code(_)
            | NodeKind::Rule => {}
        }
    }
}

/// What an element inherits from the ones around it.
#[derive(Clone, Default)]
struct Context {
    style: InlineStyle,
    alignment: Alignment,
    heading: Option<u8>,
    list_depth: usize,
    ordered_depth: usize,
}

/// Blocks finished so far, plus the inline run still being collected.
#[derive(Default)]
struct Output {
    nodes: Vec<Node>,
    inlines: Vec<Inline>,
    spans: Vec<InlineSpan>,
    /// The task box of the list item being read.
    task: Option<bool>,
}

struct Converter<'a> {
    source: &'a str,
    base_dir: &'a Path,
    next_flow: usize,
    next_details: usize,
}

impl Converter<'_> {
    fn walk_all(&mut self, nodes: &[DomNode], context: &Context, out: &mut Output) {
        for node in nodes {
            match node {
                DomNode::Text(text) => out.inlines.push(Inline::Text(InlineText {
                    text: text.text.clone(),
                    source: text.source.clone(),
                    style: context.style.clone(),
                })),
                DomNode::Element(element) => self.walk(element, context, out),
            }
        }
    }

    fn walk(&mut self, element: &Element, context: &Context, out: &mut Output) {
        let tag = element.tag.as_str();
        match tag {
            "br" => out.inlines.push(Inline::Break),
            "img" => self.image(element, None, context, out),
            "picture" => self.picture(element, context, out),
            "task" => out.task = Some(element.attribute("checked") == Some("true")),
            // GitHub's sanitizer removes these together with their content.
            "video" | "audio" | "object" | "svg" | "math" | "select" | "button" | "canvas" => {}
            "rp" | "wbr" | "input" => {}
            _ if is_rendered_block(tag) => {
                self.flush(out, context);
                self.block(element, context, out);
            }
            _ if is_table_part(tag) => {
                self.flush(out, context);
                self.walk_all(&element.children, context, out);
                self.flush(out, context);
            }
            _ => self.inline(element, context, out),
        }
    }

    fn inline(&mut self, element: &Element, context: &Context, out: &mut Output) {
        out.spans.push(InlineSpan {
            source: element.source.clone(),
            format: match element.tag.as_str() {
                "b" | "strong" => Some(InlineFormat::Bold),
                "i" | "em" => Some(InlineFormat::Italic),
                "code" => Some(InlineFormat::Code),
                "s" | "strike" | "del" => Some(InlineFormat::Strikethrough),
                "ins" => Some(InlineFormat::Underline),
                _ => None,
            },
        });
        let mut inner = context.clone();
        let style = &mut inner.style;
        match element.tag.as_str() {
            "b" | "strong" => style.bold = true,
            "i" | "em" | "cite" | "var" => style.italic = true,
            "code" | "tt" | "samp" => style.code = true,
            "kbd" => style.keyboard = true,
            "s" | "strike" | "del" => style.strikethrough = true,
            "ins" => style.underline = true,
            "mark" => style.highlighted = true,
            "sup" => style.script = Script::Super,
            "sub" => style.script = Script::Sub,
            "a" => {
                if let Some(href) = element.attribute("href").filter(|href| is_safe_link(href)) {
                    style.link = Some(Arc::from(href));
                }
            }
            _ => {}
        }
        let quoted = element.tag == "q";
        let mark = |text: &str, at: usize| {
            Inline::Text(InlineText {
                text: text.into(),
                source: at..at,
                style: context.style.clone(),
            })
        };
        if quoted {
            out.inlines.push(mark("\u{201c}", element.source.start));
        }
        self.walk_all(&element.children, &inner, out);
        if quoted {
            out.inlines.push(mark("\u{201d}", element.source.end));
        }
    }

    fn picture(&mut self, element: &Element, context: &Context, out: &mut Output) {
        // The app has one, dark, palette, so the dark source is the one GitHub
        // would pick for a reader with the same preference.
        let mut chosen = None;
        for child in &element.children {
            let DomNode::Element(child) = child else {
                continue;
            };
            match child.tag.as_str() {
                "source" if chosen.is_none() => {
                    let media = child.attribute("media").unwrap_or("");
                    let applies = media.is_empty()
                        || media.contains("prefers-color-scheme: dark")
                        || media.contains("prefers-color-scheme:dark");
                    if applies && !media.contains("width") {
                        chosen = child
                            .attribute("srcset")
                            .and_then(|set| set.split_whitespace().next())
                            .map(|url| url.trim_end_matches(',').to_string());
                    }
                }
                "img" => self.image(child, chosen.take(), context, out),
                "source" => {}
                _ => self.walk(child, context, out),
            }
        }
    }

    fn image(
        &mut self,
        element: &Element,
        replacement: Option<String>,
        context: &Context,
        out: &mut Output,
    ) {
        let Some(destination) = replacement
            .or_else(|| element.attribute("src").map(String::from))
            .filter(|destination| !destination.is_empty())
        else {
            return;
        };
        if destination.ends_with("#gh-light-mode-only") {
            return;
        }
        let align = element
            .attribute("align")
            .unwrap_or("")
            .to_ascii_lowercase();
        out.inlines.push(Inline::Image(InlineImage {
            alt: element.attribute("alt").unwrap_or("").to_string(),
            location: self.locate(&destination),
            destination,
            width: element.attribute("width").and_then(parse_length),
            // A percentage height has no definite container to measure.
            height: element
                .attribute("height")
                .and_then(parse_length)
                .filter(|height| matches!(height, Length::Pixels(_))),
            float: match align.as_str() {
                "left" => Alignment::Left,
                "right" => Alignment::Right,
                _ => Alignment::None,
            },
            place: image_place(&align, element.attribute("valign")),
            link: context.style.link.clone(),
            source: element.source.clone(),
        }));
    }

    fn locate(&self, destination: &str) -> ImageLocation {
        let destination = destination.trim();
        if destination.starts_with("//") {
            return ImageLocation::Remote(format!("https:{destination}"));
        }
        if destination.contains("://") {
            return resolve_image(self.base_dir, &destination.replace(' ', "%20"));
        }
        // A relative URL is a path plus an optional query and fragment, with
        // its special characters percent-encoded.
        let path = destination
            .find(['?', '#'])
            .map_or(destination, |end| &destination[..end]);
        let path = decode_percent(path.strip_prefix("./").unwrap_or(path));
        let Some(rooted) = path.strip_prefix('/') else {
            return resolve_image(self.base_dir, &path);
        };
        // GitHub reads a leading slash as the repository root.
        let root = self
            .base_dir
            .ancestors()
            .find(|directory| directory.join(".git").exists())
            .unwrap_or(self.base_dir);
        let candidate = root.join(rooted);
        if candidate.exists() || !Path::new(&path).exists() {
            ImageLocation::Local(candidate)
        } else {
            ImageLocation::Local(path.into())
        }
    }

    fn block(&mut self, element: &Element, context: &Context, out: &mut Output) {
        let mut inner = context.clone();
        if let Some(alignment) = element.attribute("align").and_then(parse_alignment) {
            inner.alignment = alignment;
        }
        let tag = element.tag.as_str();
        let source = element.source.clone();

        let kind = match tag {
            "p" => {
                let before = out.nodes.len();
                self.walk_all(&element.children, &inner, out);
                self.flush(out, &inner);
                if let Some(node) = out.nodes.get_mut(before) {
                    node.margin = true;
                    node.source = source;
                }
                return;
            }
            _ if is_heading(tag) => {
                inner.heading = tag[1..].parse().ok();
                let before = out.nodes.len();
                self.walk_all(&element.children, &inner, out);
                self.flush(out, &inner);
                if out.nodes.len() == before {
                    // An empty `<h1>` still has the rule under it, and many
                    // READMEs use one as a divider.
                    let content = self.flow(Vec::new(), Vec::new(), &inner);
                    out.nodes.push(Node {
                        kind: NodeKind::Heading {
                            level: inner.heading.unwrap_or(1),
                            content,
                        },
                        source,
                        lines: 0..0,
                        margin: true,
                    });
                } else if let [node] = &mut out.nodes[before..] {
                    node.source = source;
                } else {
                    let mut children = out.nodes.split_off(before);
                    for node in &mut children {
                        if let NodeKind::Heading { content, .. } = &node.kind {
                            node.kind = NodeKind::Paragraph(content.clone());
                        }
                    }
                    out.nodes.push(Node {
                        kind: NodeKind::HeadingGroup {
                            level: inner.heading.unwrap_or(1),
                            children,
                        },
                        source,
                        lines: 0..0,
                        margin: true,
                    });
                }
                return;
            }
            "pre" => NodeKind::Code(self.code_block(element)),
            "ul" | "ol" => self.list(element, &inner),
            "blockquote" => {
                let alert = match element.attribute("data-alert") {
                    Some("note") => Some(AlertKind::Note),
                    Some("tip") => Some(AlertKind::Tip),
                    Some("important") => Some(AlertKind::Important),
                    Some("warning") => Some(AlertKind::Warning),
                    Some("caution") => Some(AlertKind::Caution),
                    _ => None,
                };
                NodeKind::Quote {
                    alert,
                    children: self.children(&element.children, &inner),
                }
            }
            "table" => NodeKind::Table(self.table(element, context)),
            "hr" => NodeKind::Rule,
            "details" => {
                let index = self.next_details;
                self.next_details += 1;
                let mut summary = Vec::new();
                let mut rest = Vec::new();
                for child in &element.children {
                    match child {
                        DomNode::Element(child) if child.tag == "summary" && summary.is_empty() => {
                            summary = self.children(&child.children, &inner);
                        }
                        _ => rest.push(child.clone()),
                    }
                }
                if summary.is_empty() {
                    let mut label = Output::default();
                    label.inlines.push(Inline::Text(InlineText {
                        text: "Details".into(),
                        source: source.start..source.start,
                        style: InlineStyle::default(),
                    }));
                    self.flush(&mut label, &inner);
                    summary = label.nodes;
                }
                NodeKind::Details {
                    index,
                    open: element.attribute("open").is_some(),
                    summary,
                    children: self.children(&rest, &inner),
                }
            }
            "dt" => {
                inner.style.bold = true;
                inner.style.italic = true;
                let before = out.nodes.len();
                self.walk_all(&element.children, &inner, out);
                self.flush(out, &inner);
                if let Some(node) = out.nodes.get_mut(before) {
                    node.margin = true;
                }
                return;
            }
            "dd" => NodeKind::Indent(self.children(&element.children, &inner)),
            "footnotes" => NodeKind::Footnotes(self.children(&element.children, &inner)),
            // Everything else (`div`, a stray `li`) only groups.
            _ => {
                self.walk_all(&element.children, &inner, out);
                self.flush(out, &inner);
                return;
            }
        };
        out.nodes.push(Node {
            kind,
            source,
            lines: 0..0,
            margin: true,
        });
    }

    fn children(&mut self, nodes: &[DomNode], context: &Context) -> Vec<Node> {
        let mut out = Output::default();
        self.walk_all(nodes, context, &mut out);
        self.flush(&mut out, context);
        out.nodes
    }

    fn list(&mut self, element: &Element, context: &Context) -> NodeKind {
        let ordered = element.tag == "ol";
        let mut inner = context.clone();
        inner.list_depth += 1;
        inner.ordered_depth = if ordered {
            context.ordered_depth + 1
        } else {
            0
        };
        let mut number = element
            .attribute("start")
            .and_then(|start| start.trim().parse::<i64>().ok())
            .unwrap_or(1);
        // GitHub's stylesheet: a list numbered inside any list is roman, and
        // one inside two levels of list is lettered.
        let numbering = match context.list_depth {
            0 => Numbering::Decimal,
            1 => Numbering::Roman,
            _ => Numbering::Letters,
        };

        let mut items = Vec::new();
        for child in &element.children {
            let (nodes, source) = match child {
                DomNode::Element(item) if item.tag == "li" => {
                    if let Some(value) = item
                        .attribute("value")
                        .and_then(|value| value.trim().parse::<i64>().ok())
                    {
                        number = value;
                    }
                    (item.children.as_slice(), item.source.clone())
                }
                DomNode::Text(text) if text.text.trim().is_empty() => continue,
                // Content outside any item is indented but has no marker of
                // its own; it reads as part of the item before it.
                other => {
                    let nodes = self.children(std::slice::from_ref(other), &inner);
                    let end = other.source().end;
                    match items.last_mut() {
                        Some(ListItem {
                            children, source, ..
                        }) => {
                            children.extend(nodes);
                            source.end = end;
                        }
                        None => items.push(ListItem {
                            marker: Marker::Number(String::new()),
                            children: nodes,
                            source: other.source(),
                            lines: 0..0,
                        }),
                    }
                    continue;
                }
            };

            let mut out = Output::default();
            self.walk_all(nodes, &inner, &mut out);
            self.flush(&mut out, &inner);
            let marker = match out.task {
                Some(checked) => Marker::Task(checked),
                None if ordered => Marker::Number(numbering.format(number)),
                None => Marker::Bullet(context.list_depth),
            };
            number += 1;
            items.push(ListItem {
                marker,
                children: out.nodes,
                source,
                lines: 0..0,
            });
        }
        NodeKind::List { ordered, items }
    }

    fn table(&mut self, element: &Element, context: &Context) -> RenderTable {
        let mut rows = Vec::new();
        // For each column, how many more rows a cell from above still covers.
        let mut spans: Vec<usize> = Vec::new();
        self.table_rows(element, context, None, &mut spans, &mut rows);
        let columns = rows
            .iter()
            .flat_map(|row: &RenderRow| &row.cells)
            .map(|cell| cell.column + cell.column_span)
            .max()
            .unwrap_or(0);
        RenderTable {
            markdown: element.attribute("data-markdown").is_some(),
            // `align` on a container centres the tables in it as well.
            alignment: element
                .attribute("align")
                .and_then(parse_alignment)
                .unwrap_or(context.alignment),
            rows,
            columns,
        }
    }

    fn table_rows(
        &mut self,
        element: &Element,
        context: &Context,
        alignment: Option<Alignment>,
        spans: &mut Vec<usize>,
        rows: &mut Vec<RenderRow>,
    ) {
        for child in &element.children {
            let DomNode::Element(child) = child else {
                continue;
            };
            let alignment = child
                .attribute("align")
                .and_then(parse_alignment)
                .or(alignment);
            if child.tag != "tr" {
                if is_table_part(&child.tag) {
                    self.table_rows(child, context, alignment, spans, rows);
                }
                continue;
            }

            let mut cells = Vec::new();
            let mut column = 0;
            for cell in &child.children {
                let DomNode::Element(cell) = cell else {
                    continue;
                };
                if !matches!(cell.tag.as_str(), "td" | "th") {
                    continue;
                }
                while spans.get(column).is_some_and(|rows| *rows > 0) {
                    column += 1;
                }
                let span = |name: &str| {
                    cell.attribute(name)
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 1000)
                };
                let (column_span, row_span) = (span("colspan"), span("rowspan"));
                if spans.len() < column + column_span {
                    spans.resize(column + column_span, 0);
                }
                spans[column..column + column_span].fill(row_span);

                let header = cell.tag == "th";
                let mut inner = Context {
                    alignment: cell
                        .attribute("align")
                        .and_then(parse_alignment)
                        .or(alignment)
                        .unwrap_or(if header {
                            Alignment::Center
                        } else {
                            Alignment::None
                        }),
                    ..Context::default()
                };
                inner.style = context.style.clone();
                inner.style.bold |= header;
                cells.push(RenderCell {
                    column,
                    column_span,
                    row_span,
                    header,
                    width: cell.attribute("width").and_then(parse_length),
                    children: self.children(&cell.children, &inner),
                    source: cell.source.clone(),
                });
                column += column_span;
            }
            for remaining in spans.iter_mut() {
                *remaining = remaining.saturating_sub(1);
            }
            rows.push(RenderRow { cells });
        }
    }

    fn code_block(&mut self, element: &Element) -> CodeBlock {
        let mut lines = vec![(String::new(), None::<usize>)];
        collect_code(&element.children, &mut lines);
        // The line break before a closing fence ends the last line; it does
        // not start another.
        if lines.len() > 1 && lines.last().is_some_and(|(text, _)| text.is_empty()) {
            lines.pop();
        }
        // GitHub also trims blank lines before the fence of highlighted code.
        while element
            .attribute("lang")
            .is_some_and(|lang| !lang.is_empty())
            && lines.len() > 1
            && lines.last().is_some_and(|(text, _)| text.trim().is_empty())
        {
            lines.pop();
        }
        // HTML drops a line break straight after `<pre>`.
        let from_html = self.source[element.source.clone()].starts_with('<');
        if from_html && lines.len() > 1 && lines[0].0.is_empty() {
            lines.remove(0);
        }

        let language = element.attribute("lang").unwrap_or("").to_string();
        let texts: Vec<&str> = lines.iter().map(|(text, _)| text.as_str()).collect();
        let tokens = highlight(&language, &texts);
        let mut previous = element.source.start;
        let lines = lines
            .iter()
            .zip(tokens)
            .map(|((text, source), tokens)| {
                previous = source.unwrap_or(previous);
                // Entities and tags inside a `<pre>` make the line shorter
                // than what was written, so only its start is known.
                let range = previous..previous + text.len();
                let matches = self.source.get(range.clone()) == Some(text.as_str());
                CodeLine {
                    text: text.clone(),
                    tokens,
                    source: if matches { range } else { previous..previous },
                }
            })
            .collect();
        CodeBlock { language, lines }
    }

    /// End the inline run and make a block of it, unless it is only space.
    fn flush(&mut self, out: &mut Output, context: &Context) {
        let inlines = collapse_whitespace(std::mem::take(&mut out.inlines));
        let spans = std::mem::take(&mut out.spans);
        if inlines.is_empty() {
            return;
        }

        let sources = inlines.iter().filter_map(|inline| match inline {
            Inline::Text(text) if !text.text.is_empty() => Some(&text.source),
            Inline::Image(image) => Some(&image.source),
            _ => None,
        });
        let source = sources
            .clone()
            .map(|source| source.start)
            .min()
            .zip(sources.map(|source| source.end).max())
            .map(|(start, end)| start..end)
            .unwrap_or_else(|| {
                let at = out.nodes.last().map_or(0, |node| node.source.end);
                at..at
            });

        let content = self.flow(inlines, spans, context);
        out.nodes.push(Node {
            kind: match context.heading {
                Some(level) => NodeKind::Heading { level, content },
                None => NodeKind::Paragraph(content),
            },
            source,
            lines: 0..0,
            margin: false,
        });
    }

    fn flow(&mut self, inlines: Vec<Inline>, spans: Vec<InlineSpan>, context: &Context) -> Flow {
        self.next_flow += 1;
        Flow {
            id: self.next_flow,
            inlines,
            alignment: context.alignment,
            spans,
        }
    }
}

fn collect_code(nodes: &[DomNode], lines: &mut Vec<(String, Option<usize>)>) {
    for node in nodes {
        match node {
            DomNode::Element(element) if element.tag == "br" => lines.push((String::new(), None)),
            DomNode::Element(element) => collect_code(&element.children, lines),
            DomNode::Text(text) => {
                let mut offset = text.source.start;
                for (index, part) in text.text.split('\n').enumerate() {
                    if index > 0 {
                        lines.push((String::new(), None));
                    }
                    if let Some((line, source)) = lines.last_mut() {
                        // An indented block arrives in pieces with the indent
                        // left out, so the piece holding the first characters
                        // says where the line is, not the one that ended the
                        // line before it.
                        if line.is_empty() && (source.is_none() || !part.is_empty()) {
                            *source = Some(offset);
                        }
                        line.push_str(part);
                    }
                    offset += part.len() + 1;
                }
            }
        }
    }
}

/// Collapse runs of whitespace to one space and trim each line's ends, the way
/// a browser lays out inline text.
fn collapse_whitespace(inlines: Vec<Inline>) -> Vec<Inline> {
    let is_space = |character: char| matches!(character, ' ' | '\n' | '\t' | '\r');
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    // Whether the next space would follow another space or start a line.
    let mut after_space = true;

    for inline in inlines {
        let text = match inline {
            Inline::Text(text) => text,
            Inline::Break => {
                trim_trailing_space(&mut out);
                out.push(Inline::Break);
                after_space = true;
                continue;
            }
            Inline::Image(image) => {
                // A floated image is out of the line, so it does not separate
                // the spaces on either side of it.
                if image.float == Alignment::None {
                    after_space = false;
                }
                out.push(Inline::Image(image));
                continue;
            }
        };

        let aligned = text.text.len() == text.source.len();
        let mut push = |range: Range<usize>, content: &str| {
            let source = if aligned {
                text.source.start + range.start..text.source.start + range.end
            } else {
                text.source.clone()
            };
            if let Some(Inline::Text(previous)) = out.last_mut()
                && previous.style == text.style
                && previous.source.end == source.start
                && previous.text.len() == previous.source.len()
                && content.len() == source.len()
            {
                previous.text.push_str(content);
                previous.source.end = source.end;
                return;
            }
            out.push(Inline::Text(InlineText {
                text: content.to_string(),
                source,
                style: text.style.clone(),
            }));
        };

        let mut cursor = 0;
        while cursor < text.text.len() {
            let rest = &text.text[cursor..];
            let word = rest.find(is_space).unwrap_or(rest.len());
            if word > 0 {
                push(cursor..cursor + word, &rest[..word]);
                after_space = false;
                cursor += word;
                continue;
            }
            let space = rest
                .find(|character| !is_space(character))
                .unwrap_or(rest.len());
            if !after_space {
                push(cursor..cursor + space, " ");
                after_space = true;
            }
            cursor += space;
        }
    }
    trim_trailing_space(&mut out);
    out
}

/// Where an image sits on its line. Browsers still honour both attributes, and
/// tell `middle` in one apart from `middle` in the other.
fn image_place(align: &str, valign: Option<&str>) -> ImagePlace {
    match align {
        "middle" | "center" => return ImagePlace::Centered,
        "absmiddle" => return ImagePlace::Middle,
        "top" | "texttop" => return ImagePlace::Top,
        "absbottom" => return ImagePlace::Bottom,
        _ => {}
    }
    match valign.unwrap_or("").to_ascii_lowercase().as_str() {
        "middle" => ImagePlace::Middle,
        "top" => ImagePlace::Top,
        "bottom" => ImagePlace::Bottom,
        _ => ImagePlace::Baseline,
    }
}

fn trim_trailing_space(inlines: &mut Vec<Inline>) {
    // Skip back over floats: they are not part of the line.
    let Some(index) = inlines.iter().rposition(
        |inline| !matches!(inline, Inline::Image(image) if image.float != Alignment::None),
    ) else {
        return;
    };
    if let Inline::Text(text) = &mut inlines[index]
        && text.text.ends_with(' ')
    {
        let aligned = text.text.len() == text.source.len();
        text.text.pop();
        if aligned {
            text.source.end -= 1;
        }
        if text.text.is_empty() {
            inlines.remove(index);
        }
    }
}

enum Numbering {
    Decimal,
    Roman,
    Letters,
}

impl Numbering {
    fn format(&self, number: i64) -> String {
        match self {
            Self::Roman if (1..4000).contains(&number) => {
                let mut rest = number;
                let mut out = String::new();
                for (value, digits) in [
                    (1000, "m"),
                    (900, "cm"),
                    (500, "d"),
                    (400, "cd"),
                    (100, "c"),
                    (90, "xc"),
                    (50, "l"),
                    (40, "xl"),
                    (10, "x"),
                    (9, "ix"),
                    (5, "v"),
                    (4, "iv"),
                    (1, "i"),
                ] {
                    while rest >= value {
                        out.push_str(digits);
                        rest -= value;
                    }
                }
                format!("{out}.")
            }
            Self::Letters if number > 0 => {
                let mut rest = number;
                let mut out = Vec::new();
                while rest > 0 {
                    rest -= 1;
                    out.push(char::from(b'a' + (rest % 26) as u8));
                    rest /= 26;
                }
                out.push('.');
                out.rotate_right(1);
                out.iter().rev().collect()
            }
            _ => format!("{number}."),
        }
    }
}

/// Elements that are still blocks once GitHub has sanitized the page. The rest
/// (`center`, `figure`) lose their tag and keep their content.
fn is_rendered_block(tag: &str) -> bool {
    is_heading(tag)
        || matches!(
            tag,
            "blockquote"
                | "dd"
                | "details"
                | "div"
                | "dl"
                | "dt"
                | "footnotes"
                | "hr"
                | "li"
                | "ol"
                | "p"
                | "pre"
                | "section"
                | "summary"
                | "table"
                | "ul"
        )
}

/// Whether GitHub's sanitizer keeps a destination: relative links and a few
/// schemes. `<ip:port>` parses as a link to an `ip:` address, for example.
fn is_safe_link(destination: &str) -> bool {
    let before_path = destination.split(['/', '#', '?']).next().unwrap_or("");
    match before_path.split_once(':') {
        Some((scheme, _)) => ["http", "https", "mailto", "xmpp"]
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known)),
        None => !destination.is_empty(),
    }
}

/// Read an HTML dimension: `200`, `200px`, or `50%`.
fn parse_length(value: &str) -> Option<Length> {
    let value = value.trim();
    let digits = value
        .find(|character: char| !(character.is_ascii_digit() || character == '.'))
        .unwrap_or(value.len());
    let number = value[..digits].parse::<f32>().ok().filter(|n| *n > 0.0)?;
    Some(if value[digits..].trim_start().starts_with('%') {
        Length::Fraction(number / 100.0)
    } else {
        Length::Pixels(number)
    })
}

fn decode_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let decoded = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match decoded {
            Some(byte) => {
                out.push(byte);
                index += 3;
            }
            None => {
                out.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}
