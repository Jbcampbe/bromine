//! The page while it is being edited.
//!
//! The block the caret is in keeps its formatting, as it does in Bear. Two
//! things make that possible without the text ever being somewhere the reader
//! cannot see it:
//!
//! - [`MarkdownDocument::page_at`] renders the page as if one invisible letter
//!   had been typed at the caret, and takes the letter out again. An empty list
//!   item, heading, or paragraph is then drawn where its text is about to be,
//!   so the page does not move when the first letter arrives.
//! - [`MarkdownDocument::live_flow`] puts back the markers of the one span the
//!   caret touches, so they can be edited, and leaves the rest hidden.

use std::ops::Range;
use std::sync::Arc;

use super::line::blanks;
use super::render::{self, Flow, Inline, InlineSpan, InlineStyle, InlineText, Node, NodeKind};
use super::{MarkdownDocument, RowKind};

/// Stands for the letter about to be typed. It is not white space to Markdown,
/// so it does what a letter would do to the block around it.
const PLACEHOLDER: char = '\u{200b}';

/// A link's address longer than this is shortened until the caret is in it.
const LONGEST_ADDRESS: usize = 12;

impl MarkdownDocument {
    /// The page to draw while the caret is at `caret`.
    ///
    /// `typed` says the caret is there because of an edit. Markdown takes a `-`
    /// under a line of text for a heading and a `#` alone for an empty one, so
    /// punctuation that has just been typed is shown as text until it is
    /// followed by something.
    pub fn page_at(&self, caret: usize, typed: bool) -> Arc<Vec<Node>> {
        if !self.needs_placeholder(caret, typed) {
            return self.page.clone();
        }
        let mut source = String::with_capacity(self.source().len() + PLACEHOLDER.len_utf8());
        source.push_str(&self.source()[..caret]);
        source.push(PLACEHOLDER);
        source.push_str(&self.source()[caret..]);
        let mut page = render::render(&source, super::base_dir(&self.text));
        for node in &mut page {
            remove_placeholder(node, caret);
        }
        Arc::new(page)
    }

    fn needs_placeholder(&self, caret: usize, typed: bool) -> bool {
        let line = self.line_of(caret);
        let Some(row) = self.rows.get(line) else {
            return false;
        };
        if caret < self.content_start(line) || !self.source().is_char_boundary(caret) {
            return false;
        }
        match row.kind {
            RowKind::Fence | RowKind::Html | RowKind::TableRow { .. } | RowKind::TableDelimiter => {
                return false;
            }
            // Blank lines at the end of a code block are not drawn otherwise.
            RowKind::Code => return self.is_fenced(line) && self.is_blank_line(line),
            _ => {}
        }
        if self.is_blank_line(line) || self.empty_pair(caret).is_some() {
            return true;
        }
        let text = &self.source()[self.content_start(line)..row.source.end];
        typed && caret == row.source.end && is_unfinished(text)
    }

    /// Whether a line is in a code block that has fences around it.
    pub(super) fn is_fenced(&self, line: usize) -> bool {
        self.rows
            .get(line)
            .and_then(|row| self.block(row.block))
            .is_some_and(|block| {
                matches!(block.kind, super::BlockKind::Code { fenced: true, .. }) && !block.html
            })
    }

    /// The length of the marker on either side of the caret, when there is
    /// nothing between the two.
    pub(super) fn empty_pair(&self, caret: usize) -> Option<(usize, usize)> {
        let (before, after) = self.source().split_at(caret);
        if before.ends_with("<ins>") && after.starts_with("</ins>") {
            return Some(("<ins>".len(), "</ins>".len()));
        }
        let marker = after.chars().next().filter(|next| "*_~`".contains(*next))?;
        let opening = before.len() - before.trim_end_matches(marker).len();
        let closing = after.len() - after.trim_start_matches(marker).len();
        let paired = match marker {
            '~' => opening == 2,
            '`' => opening == 1,
            _ => opening <= 3,
        };
        (opening > 0 && opening == closing && paired).then_some((opening, closing))
    }

    /// A flow as it is drawn with the caret or the selection at `focus`.
    ///
    /// `lines` are the source lines the flow comes from. `breaks` are the line
    /// breaks to show as such rather than as the spaces they will become, which
    /// are the ones typed since the caret came to this block.
    pub fn live_flow(
        &self,
        flow: &Flow,
        lines: Range<usize>,
        focus: &Range<usize>,
        breaks: &[usize],
    ) -> Flow {
        let start = self.content_start(lines.start);
        let end = self
            .rows
            .get(lines.end.saturating_sub(1))
            .map_or(start, |row| row.source.end.max(start));
        self.live_text(flow, start..end, focus, breaks)
    }

    /// The same for a flow that comes from part of a line, such as the text of
    /// a table cell.
    pub fn live_text(
        &self,
        flow: &Flow,
        Range { start, end }: Range<usize>,
        focus: &Range<usize>,
        breaks: &[usize],
    ) -> Flow {
        let mut writer = Writer {
            document: self,
            source: self.source(),
            spans: &flow.spans,
            focus,
            breaks,
            out: Vec::with_capacity(flow.inlines.len() + 4),
            cursor: start,
        };
        for (index, inline) in flow.inlines.iter().enumerate() {
            match inline {
                Inline::Text(text) => writer.text(text),
                Inline::Image(image) => {
                    writer.gap(image.source.start);
                    writer.push(inline.clone());
                    writer.cursor = writer.cursor.max(image.source.end);
                }
                Inline::Break => {
                    let next = flow.inlines[index + 1..]
                        .iter()
                        .find_map(|inline| match inline {
                            Inline::Text(text) => Some(text.source.start),
                            Inline::Image(image) => Some(image.source.start),
                            Inline::Break => None,
                        })
                        .unwrap_or(end);
                    writer.forced_break(next);
                }
            }
        }
        writer.tail(end);
        Flow {
            id: flow.id,
            inlines: writer.out,
            alignment: flow.alignment,
            spans: flow.spans.clone(),
        }
    }
}

/// Punctuation that means something to Markdown by itself, and may still become
/// the start of something else.
fn is_unfinished(text: &str) -> bool {
    let text = text.trim();
    let all = |marker: char| !text.is_empty() && text.chars().all(|found| found == marker);
    let digits = text.trim_end_matches(['.', ')']);
    matches!(text, "+" | "*")
        || all('-')
        || all('=')
        || all('*')
        || all('_')
        || (all('#') && text.len() <= 6)
        || (digits.len() + 1 == text.len()
            && !digits.is_empty()
            && digits.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Builds a live flow, keeping track of how much of the source it has covered.
struct Writer<'a> {
    document: &'a MarkdownDocument,
    source: &'a str,
    spans: &'a [InlineSpan],
    focus: &'a Range<usize>,
    breaks: &'a [usize],
    out: Vec<Inline>,
    cursor: usize,
}

impl Writer<'_> {
    fn touches(&self, range: &Range<usize>) -> bool {
        range.start <= self.focus.start && self.focus.end <= range.end
    }

    fn text(&mut self, text: &InlineText) {
        self.gap(text.source.start);
        let written = &self.source[text.source.clone()];
        // The curly quotes around a `<q>` stand for nothing in the source.
        let added = written.is_empty() && !text.text.is_empty();
        if added || text.source.start < self.cursor && !written.is_empty() {
            self.push(Inline::Text(text.clone()));
            return;
        }
        if text.text.len() == written.len() {
            self.exact(text);
        } else if written.trim().is_empty() {
            self.gap(text.source.end);
        } else if self.touches(&text.source) && !written.contains('\n') {
            // An entity or an emoji's name is edited as it is written.
            self.push_text(text.source.clone(), written, &text.style);
        } else {
            self.push(Inline::Text(text.clone()));
        }
        self.cursor = self.cursor.max(text.source.end);
    }

    /// Text that matches its source, except that line breaks became spaces.
    fn exact(&mut self, text: &InlineText) {
        let mut start = 0;
        for (index, _) in self.source[text.source.clone()].match_indices('\n') {
            let at = text.source.start + index;
            if !self.breaks.contains(&at) {
                continue;
            }
            self.push_text(
                text.source.start + start..at,
                &text.text[start..index],
                &text.style,
            );
            self.line_break(at + 1);
            start = index + 1;
        }
        self.push_text(
            text.source.start + start..text.source.end,
            &text.text[start..],
            &text.style,
        );
    }

    /// Cover the source up to `end`, which the page does not show. Block
    /// syntax at the start of a line never is shown; the rest is while the
    /// caret touches it.
    fn gap(&mut self, end: usize) {
        while self.cursor < end {
            let at = self.cursor;
            if self.source[..at].ends_with('\n') {
                let start = self.text_start(at);
                if start > at {
                    self.cursor = start.min(end);
                    continue;
                }
            }
            let rest = &self.source[at..end];
            if rest.starts_with('\n') {
                self.soft_break(at);
                self.cursor = at + 1;
                continue;
            }
            let line_end = at + rest.find('\n').unwrap_or(rest.len());
            // A boundary between two elements separates their markers.
            let stop = self
                .spans
                .iter()
                .flat_map(|span| [span.source.start, span.source.end])
                .filter(|edge| (at + 1..line_end).contains(edge))
                .min()
                .unwrap_or(line_end);
            self.hidden(at..stop);
            self.cursor = stop;
        }
    }

    /// One stretch of source on one line that the page leaves out.
    fn hidden(&mut self, range: Range<usize>) {
        let written = &self.source[range.clone()];
        if written.trim().is_empty() {
            // Between two words these are the spaces a page draws as one. At
            // the end of a line they are nothing, until the caret is there.
            let after = &self.source[range.end..];
            let ends_line = after.is_empty() || after.starts_with('\n');
            if !ends_line || self.touches(&range) {
                let spaces = " ".repeat(written.len());
                let style = self.style();
                self.push_text(range, &spaces, &style);
            }
            return;
        }
        let owner = self
            .spans
            .iter()
            .map(|span| &span.source)
            .filter(|span| span.start <= range.start && range.end <= span.end)
            .min_by_key(|span| span.len());
        if !self.touches(owner.unwrap_or(&range)) {
            return;
        }
        let marker = InlineStyle {
            marker: true,
            ..InlineStyle::default()
        };
        // A long address would push the rest of the paragraph around whenever
        // the caret passes the link, so it waits until the caret goes into it.
        let inside = range.start < self.focus.start && self.focus.end < range.end;
        if written.starts_with("](") && written.len() > LONGEST_ADDRESS + 3 && !inside {
            self.push(Inline::Text(InlineText {
                text: "](\u{2026})".into(),
                source: range,
                style: marker,
            }));
            return;
        }
        self.push_text(range, written, &marker);
    }

    /// The style of the text so far, for a space that continues it.
    fn style(&self) -> InlineStyle {
        match self.out.last() {
            Some(Inline::Text(text)) if !text.style.marker && !text.style.code => {
                text.style.clone()
            }
            _ => InlineStyle::default(),
        }
    }

    fn soft_break(&mut self, at: usize) {
        if self.breaks.contains(&at) {
            self.line_break(at + 1);
            return;
        }
        let after_space = match self.out.last() {
            Some(Inline::Text(text)) => text.text.is_empty() || text.text.ends_with(' '),
            Some(Inline::Image(_)) => false,
            Some(Inline::Break) | None => true,
        };
        if !after_space || self.focus.start == at {
            let style = self.style();
            self.push_text(at..at + 1, " ", &style);
        }
    }

    /// A line break the page has too. The source of it may be a `\`, two
    /// spaces, or a tag, with or without a line break after it.
    fn forced_break(&mut self, next: usize) {
        let next = next.max(self.cursor);
        let newline = self.source[self.cursor..next].find('\n');
        match newline {
            Some(index) => {
                let at = self.cursor + index;
                self.gap(at);
                self.cursor = at + 1;
            }
            None => self.gap(next),
        }
        self.line_break(self.cursor);
    }

    /// End the line, leaving a place for the caret on the next one in case
    /// nothing follows.
    fn line_break(&mut self, after: usize) {
        // An empty text before this is a line of its own, so it stays.
        self.out.push(Inline::Break);
        self.out.push(empty_text(self.text_start(after)));
    }

    /// Where the text of the line starting at `at` begins. Space before it is
    /// indentation, even when the text has yet to be typed.
    fn text_start(&self, at: usize) -> usize {
        let start = self
            .document
            .content_start(self.document.line_of(at))
            .max(at);
        start + blanks(&self.source.as_bytes()[start..])
    }

    /// Cover what follows the last visible text. Whole lines of it, such as the
    /// `---` that makes a heading of the line above, appear with the caret.
    fn tail(&mut self, end: usize) {
        while let Some(index) = self.source[self.cursor.min(end)..end].find('\n') {
            let at = self.cursor + index;
            self.gap(at);
            if self.focus.end <= at {
                self.cursor = end;
                break;
            }
            self.line_break(at + 1);
            self.cursor = at + 1;
        }
        self.gap(end);
        if self.out.is_empty() {
            self.out.push(empty_text(end));
        }
    }

    fn push(&mut self, inline: Inline) {
        self.drop_empty_text();
        self.out.push(inline);
    }

    fn push_text(&mut self, source: Range<usize>, text: &str, style: &InlineStyle) {
        if text.is_empty() && !self.out.is_empty() {
            return;
        }
        if let Some(Inline::Text(last)) = self.out.last_mut()
            && last.style == *style
            && last.source.end == source.start
            && last.text.len() == last.source.len()
            && text.len() == source.len()
            && !last.text.is_empty()
        {
            last.text.push_str(text);
            last.source.end = source.end;
            return;
        }
        self.drop_empty_text();
        self.out.push(Inline::Text(InlineText {
            text: text.to_string(),
            source,
            style: style.clone(),
        }));
    }

    /// An empty text only holds a line open, so real text replaces it.
    fn drop_empty_text(&mut self) {
        if matches!(self.out.last(), Some(Inline::Text(text)) if text.text.is_empty()) {
            self.out.pop();
        }
    }
}

fn empty_text(at: usize) -> Inline {
    Inline::Text(InlineText {
        text: String::new(),
        source: at..at,
        style: InlineStyle::default(),
    })
}

/// Take the placeholder at `at` out of a node and move what follows it back.
fn remove_placeholder(node: &mut Node, at: usize) {
    shift(&mut node.source, at);
    let each = |nodes: &mut Vec<Node>| {
        for node in nodes {
            remove_placeholder(node, at);
        }
    };
    match &mut node.kind {
        NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => {
            for span in &mut flow.spans {
                shift(&mut span.source, at);
            }
            for inline in &mut flow.inlines {
                match inline {
                    Inline::Text(text) => {
                        if let Some(index) = text.text.find(PLACEHOLDER)
                            && text.source.contains(&at)
                        {
                            text.text.remove(index);
                        }
                        shift(&mut text.source, at);
                    }
                    Inline::Image(image) => shift(&mut image.source, at),
                    Inline::Break => {}
                }
            }
        }
        NodeKind::Code(code) => {
            for line in &mut code.lines {
                if let Some(index) = line.text.find(PLACEHOLDER)
                    && line.source.contains(&at)
                {
                    line.text.remove(index);
                    let mut end = 0;
                    for (length, _) in &mut line.tokens {
                        end += *length;
                        if index < end {
                            *length -= PLACEHOLDER.len_utf8();
                            break;
                        }
                    }
                }
                shift(&mut line.source, at);
            }
        }
        NodeKind::List { items, .. } => {
            for item in items {
                shift(&mut item.source, at);
                each(&mut item.children);
            }
        }
        NodeKind::Table(table) => {
            for cell in table.rows.iter_mut().flat_map(|row| &mut row.cells) {
                shift(&mut cell.source, at);
                each(&mut cell.children);
            }
        }
        NodeKind::Details {
            summary, children, ..
        } => {
            each(summary);
            each(children);
        }
        NodeKind::HeadingGroup { children, .. }
        | NodeKind::Quote { children, .. }
        | NodeKind::Indent(children)
        | NodeKind::Footnotes(children) => each(children),
        NodeKind::Rule => {}
    }
}

fn shift(range: &mut Range<usize>, at: usize) {
    let back = |offset: usize| {
        if offset <= at {
            offset
        } else {
            offset.saturating_sub(PLACEHOLDER.len_utf8()).max(at)
        }
    };
    *range = back(range.start)..back(range.end);
}

impl MarkdownDocument {
    /// Whether a line only separates the blocks around it. It has no text to
    /// put a caret in, and shows on the page as the space between them.
    pub fn is_gap(&self, line: usize) -> bool {
        let Some(row) = self.rows.get(line) else {
            return false;
        };
        let drawn = matches!(
            row.kind,
            RowKind::Code
                | RowKind::Fence
                | RowKind::Html
                | RowKind::Rule
                | RowKind::TableRow { .. }
                | RowKind::TableDelimiter
        );
        let prefix = self.prefix(line);
        !drawn && prefix.marker.is_none() && prefix.heading.is_none() && self.is_blank_line(line)
    }
}
