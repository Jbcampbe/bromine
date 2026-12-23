//! One element tree for Markdown and the HTML embedded in it.
//!
//! GitHub renders Markdown to an HTML string and parses that string as a page,
//! so a `<div align="center">` opened in one HTML block really does contain the
//! headings and paragraphs that follow it, and a stray `</p>` really is
//! ignored. Reproducing that needs the same shape: Markdown events and HTML
//! tags feed one tree builder that follows the parts of the HTML parsing rules
//! README files depend on (implied end tags, scopes, void elements).
//!
//! Every text node keeps the source range it came from, so a click on the
//! rendered page can still be turned back into a caret position.

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{
    BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd,
};

use super::parse::{parse_attributes, tag_end};

#[derive(Debug, Clone)]
pub(super) enum DomNode {
    Element(Element),
    Text(DomText),
}

#[derive(Debug, Clone)]
pub(super) struct Element {
    pub tag: String,
    pub attributes: Vec<(String, String)>,
    pub children: Vec<DomNode>,
    pub source: Range<usize>,
}

impl Element {
    fn new(tag: &str, source: Range<usize>) -> Self {
        Self {
            tag: tag.to_string(),
            attributes: Vec::new(),
            children: Vec::new(),
            source,
        }
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Text and where it came from.
///
/// When the text and its source have the same length they correspond byte for
/// byte. Otherwise (an entity, an emoji shortcode) the text is one unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DomText {
    pub text: String,
    pub source: Range<usize>,
}

pub(super) fn options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_GFM);
    options
}

/// Parse a document into the children of its body.
pub(super) fn build(source: &str) -> Vec<DomNode> {
    let mut builder = Builder::new(source);
    let body_start = builder.front_matter();
    let body = &source[body_start..];

    // A reference to a footnote that is never defined is plain text on GitHub,
    // so the definitions have to be known before the first reference is met.
    let mut defined = Vec::new();
    for event in Parser::new_ext(body, options()) {
        if let Event::Start(Tag::FootnoteDefinition(label)) = event {
            defined.push(label.to_string());
        }
    }
    builder.defined_footnotes = defined;

    for (event, range) in Parser::new_ext(body, options()).into_offset_iter() {
        builder.event(event, range.start + body_start..range.end + body_start);
    }
    builder.finish()
}

struct Footnotes {
    /// Labels in the order they were first referenced, which is the order
    /// GitHub numbers and prints them in.
    order: Vec<String>,
    references: HashMap<String, usize>,
    definitions: HashMap<String, Element>,
}

struct Builder<'a> {
    source: &'a str,
    /// The open elements, outermost first. The first is the body.
    stack: Vec<Element>,
    /// Stacks set aside while a footnote definition is collected.
    suspended: Vec<(Vec<Element>, String)>,
    footnotes: Footnotes,
    defined_footnotes: Vec<String>,
    /// The HTML of the block being read, with the source offset of each piece.
    html: Option<HtmlBuffer>,
    image: Option<(Element, String, usize)>,
    /// The `[!NOTE]` of a nested quote, waiting for its first paragraph.
    lost_marker: Option<Range<usize>>,
    table_header: bool,
    column: usize,
    alignments: Vec<pulldown_cmark::Alignment>,
}

#[derive(Default)]
struct HtmlBuffer {
    text: String,
    pieces: Vec<(usize, usize)>,
}

impl HtmlBuffer {
    fn push(&mut self, text: &str, source: usize) {
        self.pieces.push((self.text.len(), source));
        self.text.push_str(text);
    }

    fn source_offset(&self, offset: usize) -> usize {
        let index = self
            .pieces
            .partition_point(|(start, _)| *start <= offset)
            .saturating_sub(1);
        self.pieces
            .get(index)
            .map(|(start, source)| source + (offset - start))
            .unwrap_or(0)
    }

    fn source_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.source_offset(range.start);
        if range.end <= range.start {
            return start..start;
        }
        start..self.source_offset(range.end - 1) + 1
    }
}

impl<'a> Builder<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            stack: vec![Element::new("body", 0..source.len())],
            suspended: Vec::new(),
            footnotes: Footnotes {
                order: Vec::new(),
                references: HashMap::new(),
                definitions: HashMap::new(),
            },
            defined_footnotes: Vec::new(),
            html: None,
            image: None,
            lost_marker: None,
            table_header: false,
            column: 0,
            alignments: Vec::new(),
        }
    }

    /// Turn YAML front matter into the table GitHub shows for it, and return
    /// where the document proper starts.
    fn front_matter(&mut self) -> usize {
        let Some(rest) = self.source.strip_prefix("---\n") else {
            return 0;
        };
        let Some(length) = rest
            .match_indices("---")
            .find(|(index, _)| {
                (*index == 0 || rest.as_bytes()[index - 1] == b'\n')
                    && matches!(rest.as_bytes().get(index + 3), None | Some(b'\n'))
            })
            .map(|(index, _)| index)
        else {
            return 0;
        };

        let mut entries: Vec<(DomText, DomText)> = Vec::new();
        let mut offset = 4;
        for line in rest[..length].split_inclusive('\n') {
            let start = offset;
            offset += line.len();
            let content = line.trim_end();
            if content.is_empty() || content.starts_with('#') {
                continue;
            }
            let nested = content.starts_with([' ', '-', '\t']);
            if nested {
                // A nested value belongs to the key above it.
                let Some((_, value)) = entries.last_mut() else {
                    return 0;
                };
                if !value.text.is_empty() {
                    value.text.push(' ');
                }
                value.text.push_str(content.trim());
                value.source.end = start + content.len();
                continue;
            }
            let Some(colon) = content.find(':') else {
                return 0;
            };
            let value = content[colon + 1..].trim();
            let value_start = start + content.len() - content[colon + 1..].trim_start().len();
            let unquoted = value.trim_matches(['"', '\'']);
            entries.push((
                DomText {
                    text: content[..colon].to_string(),
                    source: start..start + colon,
                },
                DomText {
                    text: unquoted.to_string(),
                    source: value_start..value_start + value.len(),
                },
            ));
        }

        let end = (4 + length + 4).min(self.source.len());
        if !entries.is_empty() {
            let source = 0..4 + length + 3;
            self.open(Element::new("table", source.clone()));
            for (row, cell) in [("thead", "th"), ("tbody", "td")] {
                self.open(Element::new(row, source.clone()));
                self.open(Element::new("tr", source.clone()));
                for (key, value) in &entries {
                    let text = if cell == "th" { key } else { value };
                    self.open(Element::new(cell, text.source.clone()));
                    self.push_node(DomNode::Text(text.clone()));
                    self.close(cell, text.source.end);
                }
                self.close("tr", source.end);
                self.close(row, source.end);
            }
            self.close("table", source.end);
        }
        end
    }

    fn event(&mut self, event: Event<'_>, range: Range<usize>) {
        if let Some((_, alt, depth)) = &mut self.image {
            match event {
                Event::Start(_) => *depth += 1,
                Event::End(_) if *depth > 0 => *depth -= 1,
                Event::End(_) => {
                    if let Some((mut element, alt, _)) = self.image.take() {
                        element.attributes.push(("alt".into(), alt));
                        self.push_node(DomNode::Element(element));
                    }
                }
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                _ => {}
            }
            return;
        }

        match event {
            Event::Start(tag) => self.start(tag, range),
            Event::End(tag) => self.end(tag, range),
            Event::Text(text) => self.text(&text, range),
            Event::Code(text) => {
                self.open(Element::new("code", range.clone()));
                self.push_code(&text, range.clone());
                self.close("code", range.end);
            }
            Event::Html(text) => {
                if let Some(html) = &mut self.html {
                    html.push(&text, range.start);
                }
            }
            Event::InlineHtml(text) => {
                let mut html = HtmlBuffer::default();
                html.push(&text, range.start);
                self.html(&html);
            }
            Event::SoftBreak => self.push_node(DomNode::Text(DomText {
                text: "\n".into(),
                source: range,
            })),
            Event::HardBreak => self.push_node(DomNode::Element(Element::new("br", range))),
            Event::Rule => {
                self.close_paragraph(range.start);
                self.push_node(DomNode::Element(Element::new("hr", range)));
            }
            Event::TaskListMarker(checked) => {
                let mut input = Element::new("task", range);
                input
                    .attributes
                    .push(("checked".into(), checked.to_string()));
                self.push_node(DomNode::Element(input));
            }
            Event::FootnoteReference(label) => self.footnote_reference(&label, range),
            Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text, range),
        }
    }

    fn start(&mut self, tag: Tag<'_>, range: Range<usize>) {
        let element = match tag {
            Tag::Paragraph => Element::new("p", range),
            Tag::Heading { level, .. } => Element::new(&level.to_string(), range),
            Tag::BlockQuote(kind) => {
                // GitHub only honours an alert at the top level. Anywhere else
                // it is a quote that begins with the marker's text.
                let top_level = self.stack.len() == 1;
                if kind.is_some() && !top_level {
                    let marker = self.source[range.clone()].find("[!").and_then(|start| {
                        let start = range.start + start;
                        let end = start + self.source[start..range.end].find(']')? + 1;
                        Some(start..end)
                    });
                    self.lost_marker = marker;
                }
                let mut quote = Element::new("blockquote", range);
                if let Some(kind) = kind.filter(|_| top_level) {
                    let kind = match kind {
                        BlockQuoteKind::Note => "note",
                        BlockQuoteKind::Tip => "tip",
                        BlockQuoteKind::Important => "important",
                        BlockQuoteKind::Warning => "warning",
                        BlockQuoteKind::Caution => "caution",
                    };
                    quote.attributes.push(("data-alert".into(), kind.into()));
                }
                quote
            }
            Tag::CodeBlock(kind) => {
                let mut code = Element::new("pre", range);
                if let CodeBlockKind::Fenced(info) = kind {
                    let language = info
                        .split(|character: char| character.is_whitespace() || character == ',')
                        .next()
                        .unwrap_or("");
                    code.attributes.push(("lang".into(), language.to_string()));
                }
                code
            }
            Tag::HtmlBlock => {
                self.html = Some(HtmlBuffer::default());
                return;
            }
            Tag::List(Some(start)) => {
                let mut list = Element::new("ol", range);
                list.attributes.push(("start".into(), start.to_string()));
                list
            }
            Tag::List(None) => Element::new("ul", range),
            Tag::Item => Element::new("li", range),
            Tag::Emphasis => Element::new("em", range),
            Tag::Strong => Element::new("strong", range),
            Tag::Strikethrough => Element::new("del", range),
            Tag::Superscript => Element::new("sup", range),
            Tag::Subscript => Element::new("sub", range),
            Tag::Link {
                link_type,
                dest_url,
                ..
            } => {
                let mut link = Element::new("a", range);
                let href = match link_type {
                    LinkType::Email => format!("mailto:{dest_url}"),
                    _ => dest_url.to_string(),
                };
                link.attributes.push(("href".into(), href));
                link
            }
            Tag::Image { dest_url, .. } => {
                let mut image = Element::new("img", range);
                image.attributes.push(("src".into(), dest_url.to_string()));
                self.image = Some((image, String::new(), 0));
                return;
            }
            Tag::Table(alignments) => {
                self.alignments = alignments;
                let mut table = Element::new("table", range);
                table
                    .attributes
                    .push(("data-markdown".into(), String::new()));
                table
            }
            Tag::TableHead => {
                self.table_header = true;
                self.column = 0;
                self.start_element(Element::new("thead", range.clone()));
                Element::new("tr", range)
            }
            Tag::TableRow => {
                self.table_header = false;
                self.column = 0;
                Element::new("tr", range)
            }
            Tag::TableCell => {
                let mut cell = Element::new(if self.table_header { "th" } else { "td" }, range);
                let align = match self.alignments.get(self.column) {
                    Some(pulldown_cmark::Alignment::Left) => Some("left"),
                    Some(pulldown_cmark::Alignment::Center) => Some("center"),
                    Some(pulldown_cmark::Alignment::Right) => Some("right"),
                    _ => None,
                };
                if let Some(align) = align {
                    cell.attributes.push(("align".into(), align.into()));
                }
                self.column += 1;
                cell
            }
            Tag::FootnoteDefinition(label) => {
                let stack = std::mem::replace(&mut self.stack, vec![Element::new("li", range)]);
                self.suspended.push((stack, label.to_string()));
                return;
            }
            Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => return,
        };
        let paragraph = element.tag == "p";
        self.start_element(element);
        if paragraph && let Some(marker) = self.lost_marker.take() {
            let line_end = marker.end..marker.end;
            self.text(&self.source[marker.clone()], marker);
            self.text("\n", line_end);
        }
    }

    fn end(&mut self, tag: TagEnd, range: Range<usize>) {
        let name = match tag {
            TagEnd::Paragraph => "p",
            TagEnd::Heading(level) => return self.close(&level.to_string(), range.end),
            TagEnd::BlockQuote(_) => "blockquote",
            TagEnd::CodeBlock => "pre",
            TagEnd::HtmlBlock => {
                if let Some(html) = self.html.take() {
                    let depth = self.stack.len();
                    let before = self.stack[0].children.len();
                    self.html(&html);
                    if depth == 1 && self.stack.len() == 1 {
                        self.wrap_images(before);
                    }
                }
                return;
            }
            TagEnd::List(true) => "ol",
            TagEnd::List(false) => "ul",
            TagEnd::Item => "li",
            TagEnd::Emphasis => "em",
            TagEnd::Strong => "strong",
            TagEnd::Strikethrough => "del",
            TagEnd::Superscript => "sup",
            TagEnd::Subscript => "sub",
            TagEnd::Link => "a",
            TagEnd::Table => "table",
            TagEnd::TableHead => {
                self.close("tr", range.end);
                "thead"
            }
            TagEnd::TableRow => "tr",
            TagEnd::TableCell => {
                if self.table_header {
                    "th"
                } else {
                    "td"
                }
            }
            TagEnd::FootnoteDefinition => {
                if let Some((stack, label)) = self.suspended.pop() {
                    self.pop_to(1, range.end);
                    if let Some(definition) = self.stack.pop() {
                        self.footnotes
                            .definitions
                            .entry(label)
                            .or_insert(definition);
                    }
                    self.stack = stack;
                }
                return;
            }
            TagEnd::Image
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => return,
        };
        self.close(name, range.end);
    }

    /// Give images written straight into the page a paragraph of their own, as
    /// GitHub does.
    fn wrap_images(&mut self, from: usize) {
        for node in &mut self.stack[0].children[from..] {
            if let DomNode::Element(image) = node
                && image.tag == "img"
            {
                let mut paragraph = Element::new("p", image.source.clone());
                paragraph.children.push(node.clone());
                *node = DomNode::Element(paragraph);
            }
        }
    }

    fn text(&mut self, text: &str, range: Range<usize>) {
        // A code block's text can skip source bytes (a quote marker, list
        // indentation), but each event covers one contiguous piece.
        if text.is_empty() {
            return;
        }
        self.push_node(DomNode::Text(DomText {
            text: text.to_string(),
            source: range,
        }));
    }

    /// Code spans report a range that includes their backticks.
    fn push_code(&mut self, text: &str, range: Range<usize>) {
        let slice = &self.source[range.clone()];
        let ticks = slice.len() - slice.trim_start_matches('`').len();
        let inner = slice.get(ticks..slice.len() - ticks).unwrap_or("");
        let start = range.start + ticks;
        // A line ending inside the span is shown as a space, which is the same
        // length, so only a stripped space or an unescaped pipe shifts bytes.
        let source = if inner.len() == text.len() {
            start..start + inner.len()
        } else if inner.len() == text.len() + 2 {
            start + 1..start + 1 + text.len()
        } else {
            start..start + inner.len()
        };
        self.push_node(DomNode::Text(DomText {
            text: text.to_string(),
            source,
        }));
    }

    fn footnote_reference(&mut self, label: &str, range: Range<usize>) {
        if !self.defined_footnotes.iter().any(|known| known == label) {
            let text = self.source[range.clone()].to_string();
            self.text(&text, range);
            return;
        }
        let number = match self.footnotes.order.iter().position(|known| known == label) {
            Some(index) => index + 1,
            None => {
                self.footnotes.order.push(label.to_string());
                self.footnotes.order.len()
            }
        };
        *self
            .footnotes
            .references
            .entry(label.to_string())
            .or_default() += 1;

        let mut link = Element::new("a", range.clone());
        link.attributes
            .push(("href".into(), format!("#fn-{label}")));
        link.children.push(DomNode::Text(DomText {
            text: format!("[{number}]"),
            source: range.clone(),
        }));
        let mut reference = Element::new("sup", range);
        reference.children.push(DomNode::Element(link));
        self.push_node(DomNode::Element(reference));
    }

    fn html(&mut self, html: &HtmlBuffer) {
        let text = html.text.as_str();
        let mut cursor = 0;
        let mut pending = 0;
        while let Some(found) = text[cursor..].find('<') {
            let start = cursor + found;
            let rest = &text[start..];

            if rest.starts_with("<!--") {
                self.html_text(html, pending..start);
                // HTML also ends a comment at `<!-->` and `<!--->`.
                let end = rest[2..].find("-->").map(|end| start + 2 + end + 3);
                cursor = end.unwrap_or(text.len());
                pending = cursor;
                continue;
            }
            let next = rest[1..].chars().next();
            let is_tag = next.is_some_and(|next| next.is_ascii_alphabetic())
                || (next == Some('/')
                    && rest[2..]
                        .chars()
                        .next()
                        .is_some_and(|next| next.is_ascii_alphabetic()));
            let is_declaration = matches!(next, Some('!' | '?'));
            if !is_tag && !is_declaration {
                cursor = start + 1;
                continue;
            }
            let Some(close) = tag_end(rest) else {
                cursor = start + 1;
                continue;
            };
            let raw = &rest[..=close];
            if is_tag && is_filtered(raw) {
                // GitHub escapes these tags, which leaves them visible.
                cursor = start + close + 1;
                continue;
            }
            self.html_text(html, pending..start);
            if is_tag {
                self.html_tag(raw, html.source_range(start..start + close + 1));
            }
            cursor = start + close + 1;
            pending = cursor;
        }
        self.html_text(html, pending..text.len());
    }

    fn html_text(&mut self, html: &HtmlBuffer, range: Range<usize>) {
        let mut cursor = range.start;
        let text = &html.text[..range.end];
        while let Some(found) = text[cursor..].find('&') {
            let start = cursor + found;
            let decoded = text[start..]
                .find(';')
                .filter(|end| *end <= 32)
                .and_then(|end| {
                    let entity = &text[start..=start + end];
                    decode_entity(entity).map(|decoded| (decoded, start + end + 1))
                });
            let Some((decoded, end)) = decoded else {
                self.push_html_text(html, cursor..start + 1);
                cursor = start + 1;
                continue;
            };
            self.push_html_text(html, cursor..start);
            self.push_node(DomNode::Text(DomText {
                text: decoded,
                source: html.source_range(start..end),
            }));
            cursor = end;
        }
        self.push_html_text(html, cursor..range.end);
    }

    fn push_html_text(&mut self, html: &HtmlBuffer, range: Range<usize>) {
        // One line at a time: a container prefix such as `> ` sits between the
        // lines in the source but not in the HTML.
        let mut start = range.start;
        for line in html.text[range].split_inclusive('\n') {
            let end = start + line.len();
            self.push_node(DomNode::Text(DomText {
                text: line.to_string(),
                source: html.source_range(start..end),
            }));
            start = end;
        }
    }

    fn html_tag(&mut self, raw: &str, source: Range<usize>) {
        let inner = raw.trim_start_matches('<').trim_end_matches('>');
        let closing = inner.starts_with('/');
        let inner = inner.trim_start_matches('/');
        let name_end = inner
            .find(|character: char| character.is_whitespace() || character == '/')
            .unwrap_or(inner.len());
        let name = inner[..name_end].to_ascii_lowercase();

        if closing {
            // HTML reads the common typo `</br>` as the tag it was meant to be.
            if name == "br" {
                self.push_node(DomNode::Element(Element::new("br", source)));
            } else {
                self.close(&name, source.end);
            }
            return;
        }
        let mut element = Element::new(&name, source);
        element.attributes = parse_attributes(&inner[name_end..]);
        if is_void(&name) {
            if name == "hr" {
                self.close_paragraph(element.source.start);
            }
            self.push_node(DomNode::Element(element));
        } else {
            self.start_element(element);
        }
    }

    /// Open an element, first closing what HTML says it implicitly closes.
    fn start_element(&mut self, element: Element) {
        let at = element.source.start;
        match element.tag.as_str() {
            "li" => self.close_implied(&["li"], &["ul", "ol"], at),
            "dt" | "dd" => self.close_implied(&["dt", "dd"], &["dl"], at),
            "td" | "th" => {
                if !self.in_scope("table", &[]) {
                    return;
                }
                self.close_implied(&["td", "th"], &["table"], at);
                if !self.in_scope("tr", &["table"]) {
                    self.open(Element::new("tr", at..at));
                }
            }
            "tr" => {
                if !self.in_scope("table", &[]) {
                    return;
                }
                self.close_implied(&["tr"], &["table"], at);
            }
            "thead" | "tbody" | "tfoot" => {
                if !self.in_scope("table", &[]) {
                    return;
                }
                self.close_implied(&["thead", "tbody", "tfoot"], &["table"], at);
            }
            "table" => {
                // Directly inside another table, and not in one of its cells,
                // a second `<table>` replaces the first.
                let nested = self.stack.last().is_some_and(|top| {
                    matches!(top.tag.as_str(), "table" | "thead" | "tbody" | "tr")
                });
                if nested {
                    self.close_implied(&["table"], &[], at);
                }
            }
            "a" => self.close_implied(&["a"], &["td", "th", "table"], at),
            _ => {}
        }
        if is_block(&element.tag) {
            self.close_paragraph(at);
        }
        self.open(element);
    }

    fn open(&mut self, element: Element) {
        self.stack.push(element);
    }

    fn in_scope(&self, tag: &str, boundaries: &[&str]) -> bool {
        self.find(|candidate| candidate == tag, boundaries)
            .is_some()
    }

    fn find(&self, matches: impl Fn(&str) -> bool, boundaries: &[&str]) -> Option<usize> {
        for (index, element) in self.stack.iter().enumerate().skip(1).rev() {
            if matches(&element.tag) {
                return Some(index);
            }
            if boundaries.contains(&element.tag.as_str()) {
                return None;
            }
        }
        None
    }

    fn close_implied(&mut self, tags: &[&str], boundaries: &[&str], at: usize) {
        if let Some(index) = self.find(|candidate| tags.contains(&candidate), boundaries) {
            self.pop_to(index, at);
        }
    }

    fn close_paragraph(&mut self, at: usize) {
        self.close_implied(&["p"], &["td", "th", "table"], at);
    }

    fn close(&mut self, tag: &str, at: usize) {
        let heading = is_heading(tag);
        let boundaries: &[&str] = match tag {
            "li" => &["ul", "ol", "td", "th", "table"],
            "table" => &[],
            "tr" | "td" | "th" | "thead" | "tbody" | "tfoot" => &["table"],
            _ => &["td", "th", "table"],
        };
        let found = self.find(
            |candidate| candidate == tag || (heading && is_heading(candidate)),
            boundaries,
        );
        let Some(index) = found else {
            return;
        };
        // An inline end tag cannot close the block it sits in, as in
        // `<b>one</p><p>two</b>`: the formatting ends, the block stays.
        if !is_block(tag)
            && !is_table_part(tag)
            && self.stack[index + 1..]
                .iter()
                .any(|open| is_block(&open.tag) || is_table_part(&open.tag))
        {
            return;
        }
        self.pop_to(index, at);
    }

    /// Close every element from `index` up.
    fn pop_to(&mut self, index: usize, at: usize) {
        while self.stack.len() > index.max(1) {
            let Some(mut element) = self.stack.pop() else {
                return;
            };
            let last_child = element
                .children
                .last()
                .map(|child| child.source().end)
                .unwrap_or(0);
            // A Markdown element already knows its extent; an HTML one only
            // knows where its start tag ended until now.
            element.source.end = element.source.end.max(at).max(last_child);
            if element.tag == "table" {
                let mut misplaced = Vec::new();
                take_misplaced(&mut element, &mut misplaced);
                for node in misplaced {
                    self.push_node(node);
                }
            }
            self.push_node(DomNode::Element(element));
        }
    }

    fn push_node(&mut self, node: DomNode) {
        let Some(parent) = self.stack.last_mut() else {
            return;
        };
        if let DomNode::Text(text) = &node {
            if text.text.is_empty() {
                return;
            }
            // The Markdown parser splits text at every character that might
            // have been syntax. Joining it again is what lets a URL with an
            // underscore be recognised as one.
            if let Some(DomNode::Text(previous)) = parent.children.last_mut()
                && previous.source.end == text.source.start
                && previous.text.len() == previous.source.len()
                && text.text.len() == text.source.len()
            {
                previous.text.push_str(&text.text);
                previous.source.end = text.source.end;
                return;
            }
        }
        parent.children.push(node);
    }

    fn finish(mut self) -> Vec<DomNode> {
        let end = self.source.len();
        self.pop_to(1, end);
        self.footnote_section();
        self.pop_to(1, end);
        let mut children = self
            .stack
            .pop()
            .map(|body| body.children)
            .unwrap_or_default();
        expand_text(self.source, &mut children, false);
        children
    }

    fn footnote_section(&mut self) {
        let mut items = Vec::new();
        // Printing a definition can only mention labels already in `order`,
        // because its references were numbered while it was read.
        for label in &self.footnotes.order {
            let Some(mut item) = self.footnotes.definitions.remove(label) else {
                continue;
            };
            let end = item.source.end;
            let count = self.footnotes.references.get(label).copied().unwrap_or(1);
            let mut links = Vec::new();
            for index in 0..count {
                links.push(DomNode::Text(DomText {
                    text: " ".into(),
                    source: end..end,
                }));
                let mut link = Element::new("a", end..end);
                link.attributes
                    .push(("href".into(), format!("#fnref-{label}")));
                link.children.push(DomNode::Text(DomText {
                    text: "\u{21a9}".into(),
                    source: end..end,
                }));
                if index > 0 {
                    let mut sup = Element::new("sup", end..end);
                    sup.children.push(DomNode::Text(DomText {
                        text: (index + 1).to_string(),
                        source: end..end,
                    }));
                    link.children.push(DomNode::Element(sup));
                }
                links.push(DomNode::Element(link));
            }
            match item.children.last_mut() {
                Some(DomNode::Element(last)) if last.tag == "p" => last.children.extend(links),
                _ => item.children.extend(links),
            }
            items.push(DomNode::Element(item));
        }
        if items.is_empty() {
            return;
        }
        let end = self.source.len();
        let mut list = Element::new("ol", end..end);
        list.children = items;
        let mut section = Element::new("footnotes", end..end);
        section.children.push(DomNode::Element(list));
        self.push_node(DomNode::Element(section));
    }
}

/// Move content that sits in a table but in none of its cells out of it.
///
/// HTML puts such content before the table. It matters for a table that is
/// never closed, which would otherwise swallow the rest of the document.
fn take_misplaced(element: &mut Element, out: &mut Vec<DomNode>) {
    let children = std::mem::take(&mut element.children);
    for mut child in children {
        match &mut child {
            DomNode::Text(text) if text.text.trim().is_empty() => {}
            DomNode::Element(part) if matches!(part.tag.as_str(), "td" | "th") => {
                element.children.push(child);
            }
            DomNode::Element(part) if is_table_part(&part.tag) => {
                take_misplaced(part, out);
                element.children.push(child);
            }
            DomNode::Element(part) if matches!(part.tag.as_str(), "col" | "colgroup") => {}
            _ => out.push(child),
        }
    }
}

impl DomNode {
    pub fn source(&self) -> Range<usize> {
        match self {
            Self::Element(element) => element.source.clone(),
            Self::Text(text) => text.source.clone(),
        }
    }
}

/// Turn bare URLs into links and shortcodes into emoji, outside code.
fn expand_text(source: &str, nodes: &mut Vec<DomNode>, in_link: bool) {
    let mut expanded = Vec::with_capacity(nodes.len());
    let mut run = TextRun::default();
    for node in nodes.drain(..) {
        match node {
            DomNode::Element(mut element) => {
                run.expand(in_link, &mut expanded);
                if !matches!(element.tag.as_str(), "code" | "pre" | "kbd" | "samp" | "tt") {
                    let in_link = in_link || element.tag == "a";
                    expand_text(source, &mut element.children, in_link);
                }
                expanded.push(DomNode::Element(element));
            }
            DomNode::Text(text) if text.text.len() != text.source.len() => {
                run.expand(in_link, &mut expanded);
                expanded.push(DomNode::Text(text));
            }
            DomNode::Text(text) => {
                let follows = run.pieces.last().is_some_and(|last| {
                    source.get(last.source.end..text.source.start) == Some("\\")
                });
                if !follows {
                    run.expand(in_link, &mut expanded);
                }
                run.text.push_str(&text.text);
                run.pieces.push(text);
            }
        }
    }
    run.expand(in_link, &mut expanded);
    *nodes = expanded;
}

/// Text that reads as one string but was written in pieces, because a
/// backslash escape (`:film\_projector:`) sits between them.
#[derive(Default)]
struct TextRun {
    text: String,
    pieces: Vec<DomText>,
}

impl TextRun {
    /// The parts of `range`, each still matching its source byte for byte.
    fn slices(&self, range: Range<usize>) -> Vec<DomText> {
        let mut slices = Vec::new();
        let mut start = 0;
        for piece in &self.pieces {
            let end = start + piece.text.len();
            let overlap = range.start.max(start)..range.end.min(end);
            if overlap.start < overlap.end {
                let within = overlap.start - start..overlap.end - start;
                slices.push(DomText {
                    text: piece.text[within.clone()].to_string(),
                    source: piece.source.start + within.start..piece.source.start + within.end,
                });
            }
            start = end;
        }
        slices
    }

    fn source_range(&self, range: Range<usize>) -> Range<usize> {
        let slices = self.slices(range);
        match (slices.first(), slices.last()) {
            (Some(first), Some(last)) => first.source.start..last.source.end,
            _ => 0..0,
        }
    }

    fn expand(&mut self, in_link: bool, out: &mut Vec<DomNode>) {
        let mut cursor = 0;
        while cursor < self.text.len() {
            let link = (!in_link)
                .then(|| next_autolink(&self.text, cursor))
                .flatten();
            let end = link
                .as_ref()
                .map_or(self.text.len(), |(range, _)| range.start);
            self.expand_emoji(cursor..end, out);
            let Some((range, destination)) = link else {
                break;
            };
            let source = self.source_range(range.clone());
            let mut anchor = Element::new("a", source.clone());
            let label = github_reference(&destination);
            anchor.attributes.push(("href".into(), destination));
            anchor.children = match label {
                Some(text) => vec![DomNode::Text(DomText { text, source })],
                None => self
                    .slices(range.clone())
                    .into_iter()
                    .map(DomNode::Text)
                    .collect(),
            };
            out.push(DomNode::Element(anchor));
            cursor = range.end;
        }
        self.text.clear();
        self.pieces.clear();
    }

    fn expand_emoji(&self, range: Range<usize>, out: &mut Vec<DomNode>) {
        let mut pending = range.start;
        let mut cursor = range.start;
        while let Some(found) = self.text[cursor..range.end].find(':') {
            let start = cursor + found;
            cursor = start + 1;
            // `10:30:15` and `(:x:` are not shortcodes to GitHub: one has to
            // follow a space, another emoji, or nothing.
            let separated = start == pending
                || self.text[pending..start]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_whitespace);
            let Some(length) = self.text[cursor..range.end].find(':') else {
                break;
            };
            if !separated {
                continue;
            }
            let name = &self.text[cursor..cursor + length];
            let end = cursor + length + 1;
            let source = self.source_range(start..end);
            let replacement = if let Some(emoji) = emojis::get_by_shortcode(name) {
                DomNode::Text(DomText {
                    text: emoji.as_str().to_string(),
                    source,
                })
            } else if CUSTOM_EMOJI.contains(&name) {
                let mut image = Element::new("img", source);
                image.attributes = vec![
                    (
                        "src".into(),
                        format!("https://github.githubassets.com/images/icons/emoji/{name}.png"),
                    ),
                    ("alt".into(), format!(":{name}:")),
                    ("width".into(), "20".into()),
                    ("height".into(), "20".into()),
                    ("align".into(), "absmiddle".into()),
                ];
                DomNode::Element(image)
            } else {
                continue;
            };
            out.extend(self.slices(pending..start).into_iter().map(DomNode::Text));
            out.push(replacement);
            pending = end;
            cursor = end;
        }
        out.extend(
            self.slices(pending..range.end)
                .into_iter()
                .map(DomNode::Text),
        );
    }
}

/// Shortcodes GitHub draws as its own pictures, having no Unicode character.
const CUSTOM_EMOJI: [&str; 21] = [
    "accessibility",
    "atom",
    "basecamp",
    "basecampy",
    "bowtie",
    "dependabot",
    "electron",
    "feelsgood",
    "finnadie",
    "fishsticks",
    "goberserk",
    "godmode",
    "hurtrealbad",
    "neckbeard",
    "octocat",
    "rage1",
    "rage2",
    "rage3",
    "rage4",
    "shipit",
    "trollface",
];

/// The short form GitHub shows for a bare link to an issue or pull request.
///
/// GitHub drops the repository name inside that same repository. A file on disk
/// does not reliably say which repository it belongs to, so it is always kept.
fn github_reference(url: &str) -> Option<String> {
    let path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("http://github.com/"))?;
    let (path, fragment) = path.split_once('#').unwrap_or((path, ""));
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let kind = parts.next()?;
    let number = parts.next()?;
    if !matches!(kind, "issues" | "pull" | "discussions")
        || number.is_empty()
        || !number.bytes().all(|byte| byte.is_ascii_digit())
        || parts.next().is_some()
    {
        return None;
    }
    let comment = match fragment {
        "" => "",
        fragment if fragment.starts_with("issuecomment") => " (comment)",
        fragment if fragment.starts_with("discussioncomment") => " (comment)",
        _ => return None,
    };
    Some(format!("{owner}/{name}#{number}{comment}"))
}

/// Find the next bare URL or email address, as GFM's autolink extension does.
fn next_autolink(text: &str, from: usize) -> Option<(Range<usize>, String)> {
    let bytes = text.as_bytes();
    for index in from..bytes.len() {
        let rest = &bytes[index..];
        match bytes[index] {
            b'h' | b'H' | b'w' | b'W' | b'f' | b'F' => {
                let starts = |prefix: &str| {
                    rest.len() > prefix.len()
                        && rest[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
                };
                let www = starts("www.");
                let scheme = ["http://", "https://", "ftp://"]
                    .into_iter()
                    .find(|scheme| starts(scheme));
                if !www && scheme.is_none() {
                    continue;
                }
                let previous = index.checked_sub(1).map(|previous| bytes[previous]);
                let allowed = if www {
                    previous.is_none_or(|previous| {
                        previous.is_ascii_whitespace() || b"*_~(<".contains(&previous)
                    })
                } else {
                    previous.is_none_or(|previous| !previous.is_ascii_alphanumeric())
                };
                if !allowed {
                    continue;
                }
                let end = index + link_length(&text[index..]);
                let host_start = index + scheme.map_or(0, str::len);
                if !valid_domain(&text[host_start.min(end)..end], !www) {
                    continue;
                }
                let url = &text[index..end];
                let destination = if www {
                    format!("http://{url}")
                } else {
                    url.to_string()
                };
                return Some((index..end, destination));
            }
            b'@' => {
                let local = bytes[from..index]
                    .iter()
                    .rev()
                    .take_while(|byte| byte.is_ascii_alphanumeric() || b".+-_".contains(byte))
                    .count();
                let mut end = index + 1;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || b".-_".contains(&bytes[end]))
                {
                    end += 1;
                }
                while end > index && bytes[end - 1] == b'.' {
                    end -= 1;
                }
                let domain = &text[index + 1..end];
                if local == 0
                    || !domain.contains('.')
                    || domain.ends_with(['-', '_'])
                    || domain.starts_with('.')
                {
                    continue;
                }
                let range = index - local..end;
                let destination = format!("mailto:{}", &text[range.clone()]);
                return Some((range, destination));
            }
            _ => {}
        }
    }
    None
}

/// How much of `text` belongs to the URL it starts with. Trailing punctuation
/// and an unbalanced closing parenthesis belong to the sentence around it.
fn link_length(text: &str) -> usize {
    let mut url = text
        .find(|character: char| character.is_whitespace() || matches!(character, '<' | '>'))
        .map_or(text, |end| &text[..end]);
    loop {
        let Some(last) = url.chars().last() else {
            return 0;
        };
        match last {
            '?' | '!' | '.' | ',' | ':' | '*' | '_' | '~' | '\'' | '"' => {
                url = &url[..url.len() - 1];
            }
            ')' if url.matches(')').count() > url.matches('(').count() => {
                url = &url[..url.len() - 1];
            }
            ';' => {
                let entity = url[..url.len() - 1].rfind('&').filter(|start| {
                    let name = &url[start + 1..url.len() - 1];
                    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric())
                });
                url = &url[..entity.unwrap_or(url.len() - 1)];
            }
            _ => return url.len(),
        }
    }
}

fn valid_domain(text: &str, allow_short: bool) -> bool {
    let end = text
        .find(|character: char| !(character.is_alphanumeric() || "-_.".contains(character)))
        .unwrap_or(text.len());
    let domain = &text[..end];
    if domain.is_empty() || (!allow_short && !domain.contains('.')) {
        return false;
    }
    domain
        .rsplit('.')
        .take(2)
        .all(|segment| !segment.contains('_'))
}

/// Decode one entity, `&` and `;` included.
///
/// The Markdown parser already carries HTML's table of named entities but does
/// not export it, so a name it might know is handed to it as a document.
fn decode_entity(entity: &str) -> Option<String> {
    let name = entity.strip_prefix('&')?.strip_suffix(';')?;
    if name.is_empty()
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '#')
    {
        return None;
    }
    // The leading letter keeps an entity for a space from being trimmed as
    // indentation.
    let decoded: String = Parser::new(&format!("x{entity}"))
        .filter_map(|event| match event {
            Event::Text(text) => Some(text.to_string()),
            _ => None,
        })
        .collect();
    let decoded = decoded.strip_prefix('x')?;
    (decoded != entity).then(|| decoded.to_string())
}

/// Tags GFM's tag filter escapes instead of passing through.
fn is_filtered(raw: &str) -> bool {
    let name = raw.trim_start_matches(['<', '/']);
    let end = name
        .find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    matches!(
        name[..end].to_ascii_lowercase().as_str(),
        "title"
            | "textarea"
            | "style"
            | "xmp"
            | "iframe"
            | "noembed"
            | "noframes"
            | "script"
            | "plaintext"
    )
}

fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub(super) fn is_heading(tag: &str) -> bool {
    matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

pub(super) fn is_table_part(tag: &str) -> bool {
    matches!(tag, "thead" | "tbody" | "tfoot" | "tr" | "td" | "th")
}

/// Elements that end an open paragraph when they start.
pub(super) fn is_block(tag: &str) -> bool {
    is_heading(tag)
        || matches!(
            tag,
            "address"
                | "article"
                | "aside"
                | "blockquote"
                | "center"
                | "details"
                | "dd"
                | "dir"
                | "div"
                | "dl"
                | "dt"
                | "fieldset"
                | "figcaption"
                | "figure"
                | "footer"
                | "footnotes"
                | "form"
                | "header"
                | "hr"
                | "li"
                | "main"
                | "menu"
                | "nav"
                | "ol"
                | "p"
                | "pre"
                | "section"
                | "summary"
                | "table"
                | "ul"
        )
}
