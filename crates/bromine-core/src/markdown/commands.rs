//! What the keys and formatting commands do to the source.
//!
//! Each command is worked out here as a [`SourceEdit`]: one change to one
//! stretch of the source, and so one step to undo. The view only has to find
//! the selection and apply the result.

use std::ops::Range;

use super::line::{LineMarker, LinePrefix, blanks, quote_markers};
use super::render::{Flow, InlineFormat, InlineSpan, Node, NodeKind};
use super::{BlockKind, MarkdownDocument, RowKind};
use crate::EditKind;

/// How far Tab moves a line of code.
const CODE_INDENT: usize = 4;

/// A change to the source, and the selection it leaves behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEdit {
    pub range: Range<usize>,
    pub text: String,
    pub anchor: usize,
    pub caret: usize,
}

impl SourceEdit {
    /// Replace `range`, leaving the caret `caret` bytes into the new text.
    fn new(range: Range<usize>, text: impl Into<String>, caret: usize) -> Self {
        let caret = range.start + caret;
        Self {
            range,
            text: text.into(),
            anchor: caret,
            caret,
        }
    }

    /// Replace `range`, leaving the caret after the new text.
    fn typed(range: Range<usize>, text: impl Into<String>) -> Self {
        let text = text.into();
        let caret = text.len();
        Self::new(range, text, caret)
    }
}

/// A way to format a whole line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineFormat {
    Text,
    Heading(u8),
    Bullet,
    Ordered,
    Task,
    Quote,
}

/// A table to start from, spaced the way the table commands write one.
const EMPTY_TABLE: &str = "|     |     |\n| --- | --- |\n|     |     |";

impl MarkdownDocument {
    /// Apply an edit as an undo step of its own.
    pub fn apply(&mut self, edit: &SourceEdit, caret_before: usize) {
        if edit.range.is_empty() && edit.text.is_empty() {
            return;
        }
        self.replace(
            edit.range.clone(),
            &edit.text,
            caret_before,
            edit.caret,
            EditKind::Other,
        );
    }

    /// Return: start a new line of the same kind, or leave the list or quote
    /// when there is nothing on this one.
    pub fn newline(&self, selection: &Range<usize>) -> SourceEdit {
        let line = self.line_of(selection.start);
        let row = &self.rows[line];
        let prefix = self.prefix(line);
        let content = row.source.start + prefix.len;
        let written = self.line(line);

        if self.is_literal(line) {
            // Code keeps the indentation it is at, and with it its place in a
            // quote or a list.
            let quotes = quote_markers(written, row.quote_depth);
            let indent = blanks(&written.as_bytes()[quotes.len()..]);
            let caret = selection.start - row.source.start;
            let lead = &written[..(quotes.len() + indent).min(caret)];
            return SourceEdit::typed(selection.clone(), format!("\n{lead}"));
        }
        if selection.is_empty() && self.is_blank_line(line) {
            if prefix.marker.is_some() {
                return self
                    .is_nested(line)
                    .then(|| self.shift(selection, true))
                    .flatten()
                    .unwrap_or_else(|| self.leave(line, &written[..prefix.quote_len]));
            }
            if prefix.heading.is_some() {
                return SourceEdit::typed(content - prefix.heading_len..content, "");
            }
            if prefix.quotes > 0 {
                return self.leave(line, quote_markers(written, prefix.quotes - 1));
            }
        }
        let quotes = &written[..prefix.quote_len];
        let before = &self.source()[content.min(selection.start)..selection.start];
        if self.is_dashes(line) && selection.end == row.source.end {
            // Under a line of text these dashes make a heading of it. Whoever
            // types them and goes on to the next line wants the rule.
            return SourceEdit::typed(
                row.source.clone(),
                format!("{}\n{written}\n{quotes}", quotes.trim_end()),
            );
        }
        if prefix.heading.is_some() && prefix.marker.is_none() && before.is_empty() {
            let start = row.source.start;
            let mut edit = SourceEdit::typed(start..start, format!("{quotes}\n"));
            edit.caret = content + edit.text.len();
            edit.anchor = edit.caret;
            return edit;
        }

        // The second half starts with its text. The space before that stays on
        // the first, so that joining the two again does not run them together,
        // but only one: two spaces before a line break would mean something.
        let start = match before.trim_end() {
            "" => selection.start,
            text => content + text.len(),
        };
        let last = &self.rows[self.line_of(selection.end)].source;
        let rest = &self.source()[selection.end..last.end];
        let end = selection.end + blanks(rest.as_bytes());
        let split = start > content && end < last.end;
        let apart = start < selection.start || end > selection.end;
        let space = if split && apart { " " } else { "" };
        if prefix.marker.is_none() {
            let indent = if row.list_depth > 0 { prefix.indent } else { 0 };
            let lead = &written[..prefix.quote_len + indent];
            return SourceEdit::typed(start..end, format!("{space}\n{lead}"));
        }
        self.split_item(line, start..end, space)
    }

    /// Shift+Return: a new line in the same paragraph.
    pub fn line_break(&self, selection: &Range<usize>) -> SourceEdit {
        let line = self.line_of(selection.start);
        let prefix = self.prefix(line);
        let text = &self.source()[self.content_start(line).min(selection.start)..selection.start];
        if self.is_literal(line) || prefix.heading.is_some() || text.trim().is_empty() {
            return self.newline(selection);
        }
        let start = selection.start - (text.len() - text.trim_end().len());
        let quotes = &self.line(line)[..prefix.quote_len];
        let indent = " ".repeat(prefix.content_column);
        SourceEdit::typed(start..selection.end, format!("\\\n{quotes}{indent}"))
    }

    /// Backspace, where it does more than delete the character before the
    /// caret: it takes a line's marker away as a whole.
    pub fn delete_backward(&self, caret: usize) -> Option<SourceEdit> {
        if let Some((opening, closing)) = self.empty_pair(caret) {
            return Some(SourceEdit::typed(caret - opening..caret + closing, ""));
        }
        let line = self.line_of(caret);
        let row = self.rows.get(line)?;
        let prefix = self.prefix(line);
        let content = row.source.start + prefix.len;
        if caret > content || self.cell_at_offset(caret).is_some() {
            return None;
        }
        let written = self.line(line);
        if prefix.heading.is_some() {
            return Some(SourceEdit::typed(content - prefix.heading_len..content, ""));
        }
        if prefix.marker.is_some() {
            let nested = self.is_nested(line);
            let lead = &written[..prefix.quote_len + if nested { prefix.indent } else { 0 }];
            let above = !nested && self.joins_list(line.checked_sub(1));
            return Some(self.set_apart(line, content, lead, above));
        }
        if prefix.quotes > 0 && prefix.indent == 0 && !self.is_literal(line) {
            let lead = quote_markers(written, prefix.quotes - 1);
            let above = line > 0 && self.prefix(line - 1).quotes >= prefix.quotes;
            return Some(self.set_apart(line, content, lead, above));
        }
        let above = &self.rows[line.checked_sub(1)?].source;
        let end = self.text_end_of(line - 1);
        if prefix.len > 0 {
            return Some(if self.is_gap(line - 1) {
                SourceEdit::new(
                    above.start..row.source.start,
                    "",
                    content - row.source.start,
                )
            } else {
                SourceEdit::typed(end..content, "")
            });
        }
        // The mark for a line break goes with the break.
        if end < above.end {
            return Some(SourceEdit::typed(end..content, ""));
        }
        // Leaving a list put a blank line after it, so going back into the
        // list takes that away too.
        let item = line.checked_sub(2)?;
        if self.is_gap(line - 1) && self.rows[line].list_depth == 0 && self.joins_list(Some(item)) {
            return Some(SourceEdit::typed(self.rows[item].source.end..caret, ""));
        }
        None
    }

    /// Forward delete at the end of a line, which has to take the next line's
    /// marker along with the line break.
    pub fn delete_forward(&self, caret: usize) -> Option<SourceEdit> {
        let line = self.line_of(caret);
        let row = self.rows.get(line)?;
        let below = self.rows.get(line + 1)?;
        if caret < self.text_end_of(line) || self.cell_at_offset(caret).is_some() {
            return None;
        }
        if self.is_gap(line) {
            let text = self.content_start(line + 1) - below.source.start;
            return Some(SourceEdit::new(
                row.source.start..below.source.start,
                "",
                text,
            ));
        }
        let end = if self.is_gap(line + 1) {
            below.source.end
        } else {
            self.content_start(line + 1)
        };
        Some(SourceEdit::typed(caret..end, ""))
    }

    /// Delete the word before or after the caret. At the edge of a line this
    /// joins two lines, as deleting one character there would.
    pub fn delete_word(&self, caret: usize, forward: bool) -> Option<SourceEdit> {
        let reach = self.reach(caret);
        let mut range = if forward {
            caret..self.word_right(caret)
        } else {
            self.word_left(caret)..caret
        };
        if range.start < reach.start || range.end > reach.end.max(caret) {
            return None;
        }
        // The last word of formatted text takes the markers with it. Any other
        // leaves both, so the rest does not lose its format.
        visit_flows(self.page(), &range.clone(), &mut |flow| {
            for span in flow.spans.iter().filter(|span| span.format.is_some()) {
                let Some(format) = span.format else {
                    continue;
                };
                let Some(span) = self.format_span(span.source.clone(), format) else {
                    continue;
                };
                let (opens, closes) = (
                    range.start <= span.content.start,
                    range.end >= span.content.end,
                );
                if range == span.content || range.end <= span.source.start {
                    continue;
                }
                if opens && closes {
                    range.start = range.start.min(span.source.start);
                    range.end = range.end.max(span.source.end);
                } else if closes && range.start < span.content.end {
                    range.end = range.end.min(span.content.end);
                } else if opens && range.start < span.content.start {
                    range.start = span.content.start;
                }
            }
        });
        (!range.is_empty()).then(|| SourceEdit::typed(range, ""))
    }

    /// Put a line across the page after the caret's line, and the caret under
    /// it.
    pub fn insert_rule(&self, caret: usize) -> Option<SourceEdit> {
        let (range, before) = self.place_below(caret)?;
        Some(SourceEdit::typed(range, format!("{before}---\n")))
    }

    /// Put an empty table after the caret's line, and the caret in its first
    /// cell.
    pub fn insert_table(&self, caret: usize) -> Option<SourceEdit> {
        let (range, before) = self.place_below(caret)?;
        // Any line right under a table is another row of it.
        let next = self.line_of(range.end) + 1;
        let apart = next >= self.rows.len() || self.is_gap(next);
        let after = if apart { "" } else { "\n" };
        let text = format!("{before}{EMPTY_TABLE}{after}");
        Some(SourceEdit::new(range, text, before.len() + "| ".len()))
    }

    /// Where a new block goes when the caret is at `caret`, and what has to be
    /// written before it to keep it apart from the text above.
    fn place_below(&self, caret: usize) -> Option<(Range<usize>, &'static str)> {
        let mut line = self.line_of(caret);
        let block = self.block(self.rows[line].block)?;
        if block.table.is_some() {
            line = block.rows.end - 1;
        } else if self.is_literal(line) {
            return None;
        }
        let row = &self.rows[line].source;
        Some(if self.is_gap(line) {
            let apart = line == 0 || self.is_gap(line - 1);
            (row.clone(), if apart { "" } else { "\n" })
        } else {
            (row.end..row.end, "\n\n")
        })
    }

    /// Tick the tasks on some lines, or clear them when all of them are ticked.
    ///
    /// The new text is as long as what it replaces, so no caret has to move.
    pub fn tick(&self, lines: Range<usize>) -> Option<(Range<usize>, String)> {
        let tasks: Vec<(usize, bool)> = lines
            .filter_map(|line| {
                let row = self.rows.get(line)?;
                let prefix = self.prefix(line);
                let done = prefix.task?;
                let at = self.line(line)[..prefix.len].rfind('[')?;
                Some((row.source.start + at + 1, done))
            })
            .collect();
        let range = tasks.first()?.0..tasks.last()?.0 + 1;
        let mark = if tasks.iter().all(|(_, done)| *done) {
            " "
        } else {
            "x"
        };
        let mut text = self.source()[range.clone()].to_string();
        for (at, _) in tasks {
            let at = at - range.start;
            text.replace_range(at..at + 1, mark);
        }
        Some((range, text))
    }

    /// What typing `text` does beyond inserting it.
    ///
    /// Opening a code block closes it as well. Otherwise the rest of the
    /// document would be code until the second fence is typed.
    /// Finishing a list marker right below a list goes on with that list.
    pub fn typed(&self, selection: &Range<usize>, text: &str) -> Option<SourceEdit> {
        let caret = selection.start;
        let line = self.line_of(caret);
        let row = self.rows.get(line)?;
        if !selection.is_empty() || caret != row.source.end {
            return None;
        }
        if text == " " {
            return self.rejoin_list(line);
        }
        if text != "`" {
            return None;
        }
        let content = LinePrefix::read(self.line(line));
        if self.line(line)[content.len..].trim_start() != "``" {
            return None;
        }
        if row.kind == RowKind::Code {
            // Typing the fence that is already there goes to it instead.
            let below = self.rows.get(line + 1)?;
            let fence = self.source()[below.source.clone()].to_string();
            return (below.kind == RowKind::Fence)
                .then(|| SourceEdit::typed(row.source.start..below.source.end, fence));
        }
        if self.is_literal(line) {
            return None;
        }
        let quotes = &self.line(line)[..content.quote_len];
        let indent = " ".repeat(content.content_column);
        Some(SourceEdit::new(
            caret..caret,
            format!("`\n{quotes}{indent}```"),
            1,
        ))
    }

    /// The space that makes the marker on `line` an item of the list above it.
    ///
    /// Leaving a list puts a blank line after it, so that a paragraph there is
    /// not read as part of the last item. For another item that line is in the
    /// way: Markdown would take it for a list with space between its items, and
    /// everything above would move apart.
    fn rejoin_list(&self, line: usize) -> Option<SourceEdit> {
        let written = format!("{} ", self.line(line));
        let new = LinePrefix::read(&written);
        let marker = new.marker.filter(|_| new.len == written.len())?;
        if self.is_literal(line) || !self.is_gap(line.checked_sub(1)?) {
            return None;
        }

        let mut joins = false;
        for above in (0..line - 1).rev() {
            let row = &self.rows[above];
            if self.is_gap(above) {
                // The list has space between its items already, so this one
                // should be like the others.
                let last = (0..above).rev().find(|above| !self.is_gap(*above));
                if last.is_some_and(|last| self.rows[last].list_depth > 0) {
                    return None;
                }
                break;
            }
            if row.list_depth == 0 {
                break;
            }
            let item = self.prefix(above);
            if !row.starts_item || item.quotes != new.quotes {
                continue;
            }
            let sibling =
                item.column == new.column && item.marker.is_some_and(|item| item.is_like(marker));
            joins |= sibling || item.content_column <= new.column;
        }
        let blank = self.rows[line - 1].source.start;
        joins.then(|| SourceEdit::typed(blank..self.rows[line].source.end, written))
    }

    /// Tab and Shift+Tab: nest items, with everything under them, or indent
    /// code. Nothing else has a level to change.
    pub fn shift(&self, selection: &Range<usize>, outdent: bool) -> Option<SourceEdit> {
        let selected = self.selected_lines(selection);
        if self.is_literal(selected.start) {
            return self.shift_code(selection, selected, outdent);
        }
        let mut draft = self.draft(selected.start..selected.end);
        let stop = selected.end - draft.first;
        let mut at = selected.start - draft.first;
        let mut moved = false;
        while at < stop {
            let Some(item) = draft.lines[at].item() else {
                at += 1;
                continue;
            };
            let end = draft.item_end(at);
            let target = if outdent {
                let parent = draft.above(at).find(|above| above.column < item.column);
                match parent {
                    Some(parent) => Some(parent.column),
                    None => (item.column > 0).then_some(0),
                }
            } else {
                draft
                    .above(at)
                    .find(|above| above.column <= item.column)
                    .filter(|above| above.content > item.column)
                    .map(|above| above.content)
            };
            let Some(target) = target else {
                if !moved {
                    return None;
                }
                at = end;
                continue;
            };
            let change = target as isize - item.column as isize;
            for line in &mut draft.lines[at..end] {
                line.indent(change);
            }
            draft.lines[at].unnumbered = true;
            moved = true;
            at = end;
        }
        if !moved {
            return None;
        }
        draft.number(selected.start - draft.first);
        Some(draft.finish(self, selection))
    }

    fn shift_code(
        &self,
        selection: &Range<usize>,
        lines: Range<usize>,
        outdent: bool,
    ) -> Option<SourceEdit> {
        if lines
            .clone()
            .any(|line| self.rows[line].kind != RowKind::Code)
        {
            return None;
        }
        if !outdent && lines.len() == 1 {
            let spaces = " ".repeat(CODE_INDENT);
            return Some(SourceEdit::typed(selection.clone(), spaces));
        }
        let mut draft = self.draft(lines.clone());
        let range = lines.start - draft.first..lines.end - draft.first;
        let mut moved = false;
        for line in &mut draft.lines[range] {
            let blank = blanks(line.body.as_bytes());
            if blank == line.body.len() || outdent && blank == 0 {
                continue;
            }
            let change = CODE_INDENT as isize;
            line.indent(if outdent { -change } else { change });
            moved = true;
        }
        moved.then(|| draft.finish(self, selection))
    }

    /// Give the selected lines a format, or take it away when all of them have
    /// it already.
    pub fn toggle_line(&self, selection: &Range<usize>, format: LineFormat) -> Option<SourceEdit> {
        let selected = self.selected_lines(selection);
        let several = selected.len() > 1;
        let targets: Vec<usize> = selected
            .clone()
            .filter(|line| {
                !self.is_literal(*line)
                    && self.rows[*line].kind != RowKind::Rule
                    && !(several && self.is_gap(*line))
            })
            .collect();
        let (first, last) = (*targets.first()?, *targets.last()?);
        let has = |line: &usize| {
            let prefix = self.prefix(*line);
            match format {
                LineFormat::Text => false,
                LineFormat::Heading(level) => prefix.heading == Some(level),
                LineFormat::Bullet => {
                    matches!(prefix.marker, Some(LineMarker::Bullet(_))) && prefix.task.is_none()
                }
                LineFormat::Ordered => matches!(prefix.marker, Some(LineMarker::Number { .. })),
                LineFormat::Task => prefix.task.is_some(),
                LineFormat::Quote => prefix.quotes > 0,
            }
        };
        let remove = targets.iter().all(has);

        let mut draft = self.draft(selected.clone());
        let quoted = if format == LineFormat::Quote {
            // The blank lines in between hold one quote together.
            selected.clone().filter(|line| *line <= last).collect()
        } else {
            targets
        };
        for line in quoted {
            let at = line - draft.first;
            if format == LineFormat::Quote {
                let quote = &mut draft.lines[at].quote;
                if remove {
                    let depth = quote.matches('>').count().saturating_sub(1);
                    *quote = quote_markers(quote, depth).to_string();
                } else {
                    quote.insert_str(0, "> ");
                }
                continue;
            }
            let body = draft.lines[at].body.clone();
            let prefix = LinePrefix::read(&body);
            let text = &body[prefix.len..];
            let (quotes, rest) = body.split_at(prefix.quote_len);
            let indent = rest[..prefix.indent].to_string();
            let start = match format {
                _ if remove && self.is_nested(line) => indent,
                LineFormat::Text => String::new(),
                _ if remove => String::new(),
                LineFormat::Heading(level) => format!("{} ", "#".repeat(level.into())),
                LineFormat::Ordered => format!("{indent}1. "),
                _ => {
                    let bullet = match prefix.marker {
                        Some(LineMarker::Bullet(bullet)) => bullet,
                        _ => '-',
                    };
                    let task = if format == LineFormat::Task {
                        "[ ] "
                    } else {
                        ""
                    };
                    format!("{indent}{bullet} {task}")
                }
            };
            let before = prefix.content_column;
            let end = if prefix.marker.is_some() {
                draft.item_end(at)
            } else {
                at + 1
            };
            draft.lines[at].body = format!("{quotes}{start}{text}");
            draft.lines[at].unnumbered = format == LineFormat::Ordered && !remove;
            let after = draft.lines[at].item().map_or(0, |item| item.content);
            for line in &mut draft.lines[at + 1..end] {
                line.indent(after as isize - before as isize);
            }
        }
        draft.number(first - draft.first);

        // A line that stops being an item or a quote would still be read as
        // part of the one above it without a blank line between them.
        let leaves = match format {
            LineFormat::Quote => remove && first > 0 && self.prefix(first - 1).quotes > 0,
            LineFormat::Ordered | LineFormat::Bullet | LineFormat::Task => {
                remove && !self.is_nested(first) && self.joins_list(first.checked_sub(1))
            }
            LineFormat::Heading(_) => false,
            LineFormat::Text => {
                self.prefix(first).marker.is_some() && self.joins_list(first.checked_sub(1))
            }
        };
        if leaves {
            let quote = draft.lines[first - draft.first].quote.clone();
            draft.lines[first - draft.first].separator = Some(quote.trim_end().to_string());
        }
        Some(draft.finish(self, selection))
    }

    /// Format the selected words, or take the format away when all of them
    /// have it. With nothing selected, start formatted text at the caret or
    /// step out of the end of it.
    pub fn toggle_inline(
        &self,
        selection: &Range<usize>,
        format: InlineFormat,
    ) -> Option<SourceEdit> {
        let first = self.line_of(selection.start);
        if self.is_literal(first) && self.cell_at_offset(selection.start).is_none() {
            return None;
        }
        let spans = self.formatted(selection, format);
        let (open, close) = markers(format);
        if selection.is_empty() {
            return Some(self.toggle_at_caret(selection.start, &spans, open, close));
        }

        let segments: Vec<Range<usize>> = (first..=self.line_of(selection.end))
            .filter(|line| !self.is_literal(*line) || self.cell_near(selection.start).is_some())
            .filter_map(|line| {
                let end = self.rows[line].source.end.min(selection.end);
                let start = self.content_start(line).max(selection.start).min(end);
                self.trimmed(start..end)
            })
            .collect();
        if segments.is_empty() {
            return None;
        }
        let covering = |segment: &Range<usize>| {
            spans
                .iter()
                .find(|span| span.source.start <= segment.start && segment.end <= span.source.end)
        };

        let mut changes = Vec::new();
        let mut kept = segments[0].start..segments[segments.len() - 1].end;
        if segments.iter().all(|segment| covering(segment).is_some()) {
            for segment in &segments {
                let Some(span) = covering(segment) else {
                    continue;
                };
                self.unformat(span, segment, open, close, &mut changes);
            }
        } else {
            for segment in &segments {
                // Take in whatever is formatted already, so that the markers
                // of the two do not end up side by side.
                let mut whole = segment.clone();
                for span in &spans {
                    if span.source.start < whole.end && whole.start < span.source.end {
                        whole.start = whole.start.min(span.source.start);
                        whole.end = whole.end.max(span.source.end);
                    }
                }
                changes.push((whole.start..whole.start, open.to_string()));
                for span in &spans {
                    if whole.start <= span.source.start && span.source.end <= whole.end {
                        changes.push((span.source.start..span.content.start, String::new()));
                        changes.push((span.content.end..span.source.end, String::new()));
                    }
                }
                changes.push((whole.end..whole.end, close.to_string()));
                kept.start = kept.start.min(whole.start);
                kept.end = kept.end.max(whole.end);
            }
        }
        Some(self.combine(changes, kept))
    }

    fn toggle_at_caret(
        &self,
        caret: usize,
        spans: &[FormatSpan],
        open: &str,
        close: &str,
    ) -> SourceEdit {
        let source = self.source();
        if source[..caret].ends_with(open)
            && source[caret..].starts_with(close)
            && self.empty_pair(caret).is_some()
        {
            return SourceEdit::typed(caret - open.len()..caret + close.len(), "");
        }
        let around = spans
            .iter()
            .find(|span| span.content.start <= caret && caret <= span.content.end);
        if let Some(span) = around {
            if caret == span.content.end {
                return SourceEdit::typed(span.source.end..span.source.end, "");
            }
            let mut edit = self.combine(
                vec![
                    (span.source.start..span.content.start, String::new()),
                    (span.content.end..span.source.end, String::new()),
                ],
                caret..caret,
            );
            edit.anchor = edit.caret;
            return edit;
        }
        // Right after formatted text, carry on with it.
        if let Some(span) = spans.iter().find(|span| span.source.end == caret) {
            return SourceEdit::typed(span.content.end..span.content.end, "");
        }
        SourceEdit::new(caret..caret, format!("{open}{close}"), open.len())
    }

    /// Take a format off part of the text that has it, leaving the rest.
    fn unformat(
        &self,
        span: &FormatSpan,
        segment: &Range<usize>,
        open: &str,
        close: &str,
        changes: &mut Vec<(Range<usize>, String)>,
    ) {
        // The markers of another format around the same words are not words.
        let words = |text: &str| !text.trim_matches([' ', '*', '_', '~', '`']).is_empty();
        let before = &self.source()[span.content.start..segment.start.max(span.content.start)];
        let after = &self.source()[segment.end.min(span.content.end)..span.content.end];
        let before = if words(before) {
            before.trim_end().len()
        } else {
            0
        };
        let after = if words(after) {
            after.trim_start().len()
        } else {
            0
        };
        if before == 0 {
            changes.push((span.source.start..span.content.start, String::new()));
        } else {
            let at = span.content.start + before;
            changes.push((at..at, close.to_string()));
        }
        if after == 0 {
            changes.push((span.content.end..span.source.end, String::new()));
        } else {
            let at = span.content.end - after;
            changes.push((at..at, open.to_string()));
        }
    }

    /// Make a link of the selection, with the caret where its address goes.
    ///
    /// `address` is for a link whose address is known, such as one that has
    /// been pasted over the words.
    pub fn link(&self, selection: &Range<usize>, address: Option<&str>) -> Option<SourceEdit> {
        let line = self.line_of(selection.start);
        let one_line = self.line_of(selection.end) == line;
        if self.is_literal(line) && self.cell_at_offset(selection.start).is_none() || !one_line {
            return None;
        }
        let range = self.trimmed(selection.clone()).unwrap_or(selection.clone());
        let label = &self.source()[range.clone()];
        if let Some(address) = address {
            return (!label.is_empty())
                .then(|| SourceEdit::typed(range.clone(), format!("[{label}]({address})")));
        }
        Some(if is_address(label) {
            SourceEdit::new(range.clone(), format!("[]({label})"), 1)
        } else if label.is_empty() {
            SourceEdit::new(range.clone(), "[]()", 1)
        } else {
            SourceEdit::new(range.clone(), format!("[{label}]()"), label.len() + 3)
        })
    }

    /// Move the selected items, or the blocks the selection is in, past the
    /// one above or below.
    pub fn move_lines(&self, selection: &Range<usize>, down: bool) -> Option<SourceEdit> {
        let selected = self.selected_lines(selection);
        if self.prefix(selected.start).marker.is_some() || self.rows[selected.start].list_depth > 0
        {
            return self.move_item(selection, selected.start, down);
        }
        let page = self.page().clone();
        let first = page
            .iter()
            .position(|node| node.lines.end > selected.start)?;
        let last = page
            .iter()
            .rposition(|node| node.lines.start < selected.end)?
            .max(first);
        if page[first].lines.start >= selected.end {
            return None;
        }
        let (above, below) = if down {
            (first..last + 1, last + 1..last + 2)
        } else {
            (first.checked_sub(1)?..first, first..last + 1)
        };
        let block = |nodes: Range<usize>| -> Option<Range<usize>> {
            let start = page.get(nodes.start)?.lines.start;
            let end = page.get(nodes.end - 1)?.lines.end;
            Some(self.rows[start].source.start..self.rows[end - 1].source.end)
        };
        let (above, below) = (block(above)?, block(below)?);
        let source = self.source();
        let text = format!(
            "{}{}{}",
            &source[below.clone()],
            &source[above.end..below.start],
            &source[above.clone()]
        );
        let change = if down {
            below.end as isize - above.end as isize
        } else {
            above.start as isize - below.start as isize
        };
        let place = |offset: usize| offset.saturating_add_signed(change);
        Some(SourceEdit {
            range: above.start..below.end,
            text,
            anchor: place(selection.start),
            caret: place(selection.end),
        })
    }

    fn move_item(&self, selection: &Range<usize>, line: usize, down: bool) -> Option<SourceEdit> {
        let mut draft = self.draft(line..line + 1);
        let mut at = line - draft.first;
        while draft.lines[at].item().is_none() {
            at = at.checked_sub(1)?;
        }
        let column = draft.lines[at].item()?.column;
        let sibling = |draft: &Draft, at: usize| {
            draft
                .lines
                .get(at)
                .and_then(DraftLine::item)
                .is_some_and(|item| item.column == column)
        };
        let (above, below) = if down {
            let mut next = draft.item_end(at);
            while draft.lines.get(next).is_some_and(DraftLine::is_blank) {
                next += 1;
            }
            (at, next)
        } else {
            let previous = (0..at).rev().find(|at| {
                draft.lines[*at]
                    .item()
                    .is_some_and(|item| item.column <= column)
            })?;
            (previous, at)
        };
        if !sibling(&draft, above) || !sibling(&draft, below) {
            return None;
        }
        draft.swap_numbers(above, below);
        let gap = draft.item_end(above);
        let end = draft.item_end(below);
        let block = &mut draft.lines[above..end];
        // Turn "above, gap, below" into "below, gap, above".
        let (first, between, last) = (gap - above, below - gap, end - below);
        block.reverse();
        block[..last].reverse();
        block[last..last + between].reverse();
        block[last + between..last + between + first].reverse();
        draft.number(above);
        let place = |offset: usize| {
            let line = self.line_of(offset);
            let at = line - draft.first;
            let moved = if at < gap {
                at + (end - gap)
            } else {
                at.saturating_sub(below - above)
            };
            (moved, self.rows[line].source.end - offset)
        };
        let (anchor, caret) = (place(selection.start), place(selection.end));
        Some(draft.finish_at(self, anchor, caret))
    }

    /// Whether the characters on a line are what they are, so that nothing on
    /// it is a marker.
    fn is_literal(&self, line: usize) -> bool {
        self.rows.get(line).is_some_and(|row| {
            matches!(
                row.kind,
                RowKind::Code
                    | RowKind::Fence
                    | RowKind::Html
                    | RowKind::TableRow { .. }
                    | RowKind::TableDelimiter
            )
        })
    }

    /// Whether a line is the `---` that makes a heading of the line above.
    fn is_dashes(&self, line: usize) -> bool {
        let row = &self.rows[line];
        let text = &self.line(line)[self.prefix(line).quote_len..].trim();
        text.len() >= 3
            && text.bytes().all(|byte| byte == b'-')
            && row.kind == RowKind::Paragraph
            && self
                .block(row.block)
                .is_some_and(|block| matches!(block.kind, BlockKind::Heading(_)))
    }

    /// Whether an item is inside another one.
    fn is_nested(&self, line: usize) -> bool {
        let draft = self.draft(line..line + 1);
        let at = line - draft.first;
        draft.lines[at]
            .item()
            .is_some_and(|item| draft.above(at).any(|above| above.content <= item.column))
    }

    /// Whether text straight after this line would be read as part of a list.
    fn joins_list(&self, line: Option<usize>) -> bool {
        line.is_some_and(|line| {
            self.rows[line].list_depth > 0 || self.prefix(line).marker.is_some()
        })
    }

    /// End a list or a quote on a line that has only its marker, going on with
    /// `lead` in its place.
    fn leave(&self, line: usize, lead: &str) -> SourceEdit {
        let above = line.checked_sub(1).is_some_and(|above| {
            !self.is_gap(above) && !matches!(self.rows[above].kind, RowKind::Heading(_))
        });
        let end = self.rows[line].source.end;
        self.set_apart(line, end, lead, above)
    }

    /// Replace the start of a line, up to `content`, with `lead`. A blank line
    /// goes `above` it if asked for, and below it if the next line would
    /// otherwise be read as part of the same paragraph.
    fn set_apart(&self, line: usize, content: usize, lead: &str, above: bool) -> SourceEdit {
        let row = &self.rows[line];
        let blank = lead.trim_end();
        let mut text = String::new();
        if above {
            text.push_str(blank);
            text.push('\n');
        }
        text.push_str(lead);
        let caret = text.len();
        let numbered = |line: usize| matches!(self.prefix(line).marker, Some(LineMarker::Number { number, .. }) if number != 1);
        let mut end = content;
        if line + 1 < self.rows.len() && numbered(line + 1) {
            text.push_str(&self.source()[content..row.source.end]);
            text.push('\n');
            text.push_str(blank);
            end = row.source.end;
        }
        SourceEdit::new(row.source.start..end, text, caret)
    }

    /// Go on with the rest of an item in a new one. `space` ends the first.
    fn split_item(&self, line: usize, split: Range<usize>, space: &str) -> SourceEdit {
        let prefix = self.prefix(line);
        let written = self.line(line);
        let row = &self.rows[line];
        let Some(marker) = prefix.marker else {
            return SourceEdit::typed(split, "\n");
        };
        let marker = marker.text();
        let lead = &written[prefix.quote_len..prefix.quote_len + prefix.indent];
        let after_marker = &written[prefix.quote_len + prefix.indent + marker.len()..];
        let spaces = &after_marker[..blanks(after_marker.as_bytes()).clamp(1, 4)];
        let task = if prefix.task.is_some() { "[ ] " } else { "" };
        let start = format!("{lead}{marker}{spaces}{task}");

        let last = self.line_of(split.end);
        let rest = &self.source()[split.end..self.rows[last].source.end];
        let mut draft = self.draft(line..last + 1);
        let at = line - draft.first;
        let quote = draft.lines[at].quote.clone();
        let kept = &self.source()[row.source.start + prefix.quote_len..split.start];
        draft.lines[at].body = format!("{kept}{space}");
        let new = DraftLine {
            body: format!("{start}{rest}"),
            unnumbered: matches!(prefix.marker, Some(LineMarker::Number { .. })),
            ..DraftLine::text(quote)
        };
        draft.lines.splice(at + 1..at + 1 + last - line, [new]);
        draft.number(at);
        draft.finish_at(self, (at + 1, rest.len()), (at + 1, rest.len()))
    }

    /// Copy the lines around `lines` that can be affected by changing them:
    /// the whole list, when they are in one.
    fn draft(&self, lines: Range<usize>) -> Draft {
        let in_list = |line: usize| self.joins_list(Some(line));
        let mut first = lines.start;
        let mut probe = lines.start;
        while probe > 0 && (in_list(probe - 1) || self.is_gap(probe - 1)) {
            probe -= 1;
            if in_list(probe) {
                first = probe;
            }
        }
        let mut last = lines.end;
        let mut probe = lines.end;
        while probe < self.rows.len() && (in_list(probe) || self.is_gap(probe)) {
            probe += 1;
            if in_list(probe - 1) {
                last = probe;
            }
        }
        let depth = self.prefix(lines.start).quotes;
        let lines: Vec<DraftLine> = (first..last)
            .map(|line| {
                let written = self.line(line);
                let quote = quote_markers(written, depth);
                DraftLine {
                    body: written[quote.len()..].to_string(),
                    literal: self.is_literal(line),
                    ..DraftLine::text(quote.to_string())
                }
            })
            .collect();
        Draft {
            first,
            replaced: lines.len(),
            lines,
        }
    }

    fn trimmed(&self, range: Range<usize>) -> Option<Range<usize>> {
        let text = &self.source()[range.clone()];
        let start = range.start + text.len() - text.trim_start().len();
        let end = range.start + text.trim_end().len();
        (start < end).then_some(start..end)
    }

    /// The stretches of text with a format that touch a selection.
    fn formatted(&self, selection: &Range<usize>, format: InlineFormat) -> Vec<FormatSpan> {
        let mut spans = Vec::new();
        visit_flows(self.page(), selection, &mut |flow| {
            for InlineSpan { source, .. } in flow
                .spans
                .iter()
                .filter(|span| span.format == Some(format))
                .filter(|span| {
                    span.source.start <= selection.end && selection.start <= span.source.end
                })
            {
                spans.extend(self.format_span(source.clone(), format));
            }
        });
        spans.sort_by_key(|span: &FormatSpan| span.source.start);
        spans
    }

    fn format_span(&self, source: Range<usize>, format: InlineFormat) -> Option<FormatSpan> {
        let text = self.source().get(source.clone())?;
        let (open, close) = if text.starts_with('<') {
            (text.find('>')? + 1, text.len() - text.rfind("</")?)
        } else {
            let first = text.chars().next()?;
            let run = text.len() - text.trim_start_matches(first).len();
            let length = match format {
                InlineFormat::Italic => 1,
                InlineFormat::Bold => 2,
                _ => run,
            };
            (length, length)
        };
        (open + close <= text.len()).then(|| FormatSpan {
            content: source.start + open..source.end - close,
            source,
        })
    }

    /// Join separate changes into one edit that keeps `selected` selected.
    fn combine(
        &self,
        mut changes: Vec<(Range<usize>, String)>,
        selected: Range<usize>,
    ) -> SourceEdit {
        changes.sort_by_key(|(range, _)| (range.start, range.end));
        let start = changes
            .first()
            .map_or(selected.start, |(range, _)| range.start);
        let end = changes.iter().map(|(range, _)| range.end).max();
        let end = end.unwrap_or(start);
        let mut text = String::new();
        let mut cursor = start;
        let (mut anchor, mut caret) = (selected.start, selected.end);
        for (range, with) in &changes {
            text.push_str(&self.source()[cursor..range.start]);
            text.push_str(with);
            cursor = range.end;
            let place = |offset: usize, at: &mut usize, includes: bool| {
                // An insertion at the edge of the selection stays outside it.
                if range.end < offset || range.end == offset && includes {
                    *at = *at + with.len() - range.len();
                } else if range.start < offset {
                    *at = *at + range.start - offset;
                }
            };
            place(selected.start, &mut anchor, true);
            place(selected.end, &mut caret, !range.is_empty());
        }
        SourceEdit {
            range: start..end,
            text,
            anchor,
            caret,
        }
    }
}

/// Formatted text: all of it, and what is between its markers.
#[derive(Debug, Clone)]
struct FormatSpan {
    source: Range<usize>,
    content: Range<usize>,
}

fn markers(format: InlineFormat) -> (&'static str, &'static str) {
    match format {
        InlineFormat::Bold => ("**", "**"),
        InlineFormat::Italic => ("*", "*"),
        InlineFormat::Strikethrough => ("~~", "~~"),
        InlineFormat::Underline => ("<ins>", "</ins>"),
        InlineFormat::Code => ("`", "`"),
    }
}

/// Whether some text is an address to link to rather than words to link from.
pub fn is_address(text: &str) -> bool {
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| text.len() > scheme.len() && text.starts_with(scheme))
        && !text.contains(char::is_whitespace)
}

fn visit_flows(nodes: &[Node], touching: &Range<usize>, visit: &mut impl FnMut(&Flow)) {
    for node in nodes {
        match &node.kind {
            NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => visit(flow),
            // Notes are drawn at the end, wherever their source is.
            NodeKind::Footnotes(children) => visit_flows(children, touching, visit),
            _ if node.source.start > touching.end || node.source.end < touching.start => {}
            NodeKind::List { items, .. } => {
                for item in items {
                    visit_flows(&item.children, touching, visit);
                }
            }
            NodeKind::Table(table) => {
                for cell in table.rows.iter().flat_map(|row| &row.cells) {
                    visit_flows(&cell.children, touching, visit);
                }
            }
            NodeKind::Details {
                summary, children, ..
            } => {
                visit_flows(summary, touching, visit);
                visit_flows(children, touching, visit);
            }
            NodeKind::HeadingGroup { children, .. }
            | NodeKind::Quote { children, .. }
            | NodeKind::Indent(children) => visit_flows(children, touching, visit),
            NodeKind::Code(_) | NodeKind::Rule => {}
        }
    }
}

/// Some whole lines while they are being rewritten.
struct Draft {
    /// The line of the document the draft starts at, and how many it replaces.
    first: usize,
    replaced: usize,
    lines: Vec<DraftLine>,
}

struct DraftLine {
    /// The quote markers around the list, which the rest is measured from.
    quote: String,
    body: String,
    /// Whether this is code, where a marker is only text.
    literal: bool,
    /// Whether this item is new to its list and still needs a number.
    unnumbered: bool,
    /// A blank line to put above this one.
    separator: Option<String>,
}

/// A list item's place in its list.
struct Item {
    column: usize,
    content: usize,
    marker: LineMarker,
}

impl DraftLine {
    fn text(quote: String) -> Self {
        Self {
            quote,
            body: String::new(),
            literal: false,
            unnumbered: false,
            separator: None,
        }
    }

    fn item(&self) -> Option<Item> {
        if self.literal {
            return None;
        }
        let prefix = LinePrefix::read(&self.body);
        Some(Item {
            column: prefix.column,
            content: prefix.content_column,
            marker: prefix.marker.filter(|_| prefix.quotes == 0)?,
        })
    }

    fn is_blank(&self) -> bool {
        self.body.trim().is_empty()
    }

    fn column(&self) -> usize {
        let indent = blanks(self.body.as_bytes());
        self.body[..indent]
            .bytes()
            .fold(0, |column, byte| match byte {
                b'\t' => (column / 4 + 1) * 4,
                _ => column + 1,
            })
    }

    fn indent(&mut self, change: isize) {
        if self.is_blank() || change == 0 {
            return;
        }
        let column = self.column().saturating_add_signed(change);
        let text = self.body.trim_start_matches([' ', '\t']);
        self.body = format!("{}{text}", " ".repeat(column));
    }

    fn number(&self) -> Option<u64> {
        match self.item()?.marker {
            LineMarker::Number { number, .. } => Some(number),
            LineMarker::Bullet(_) => None,
        }
    }
}

impl Draft {
    /// The items above a line, nearest first.
    fn above(&self, at: usize) -> impl Iterator<Item = Item> + '_ {
        self.lines[..at].iter().rev().filter_map(DraftLine::item)
    }

    /// The line after an item and everything under it.
    fn item_end(&self, at: usize) -> usize {
        let Some(item) = self.lines[at].item() else {
            return at + 1;
        };
        let mut end = at + 1;
        for (index, line) in self.lines.iter().enumerate().skip(at + 1) {
            if line.is_blank() {
                continue;
            }
            let lazy = index == end && line.item().is_none() && !line.literal;
            if line.column() < item.content && !lazy {
                break;
            }
            end = index + 1;
        }
        end
    }

    /// Number the ordered lists that reach `from` or go past it.
    fn number(&mut self, from: usize) {
        for list in self.ordered_lists() {
            if list.last().is_none_or(|last| *last < from) {
                continue;
            }
            let numbers: Vec<Option<u64>> = list
                .iter()
                .map(|at| {
                    self.lines[*at]
                        .number()
                        .filter(|_| !self.lines[*at].unnumbered)
                })
                .collect();
            let mut written = numbers.iter().flatten();
            // Some people give every item the same number and leave the
            // counting to the reader's browser.
            let same = match (written.next(), written.next()) {
                (Some(first), Some(second)) if first == second => Some(*first),
                _ => None,
            };
            let start = same.or(numbers[0]).unwrap_or(1);
            for (position, at) in list.iter().enumerate() {
                let number = match same {
                    Some(number) => number,
                    None => start + position as u64,
                };
                self.set_number(*at, number);
            }
        }
    }

    /// The items of each ordered list, by line.
    fn ordered_lists(&self) -> Vec<Vec<usize>> {
        struct Level {
            column: usize,
            content: usize,
            kind: char,
            list: usize,
        }
        let mut lists: Vec<Vec<usize>> = Vec::new();
        let mut levels: Vec<Level> = Vec::new();
        for (at, line) in self.lines.iter().enumerate() {
            let Some(item) = line.item() else {
                // A paragraph after a blank line ends the lists it is not in.
                let after_blank = at > 0 && self.lines[at - 1].is_blank();
                if after_blank && !line.is_blank() {
                    levels.retain(|level| line.column() >= level.content);
                }
                continue;
            };
            let kind = match item.marker {
                LineMarker::Bullet(bullet) => bullet,
                LineMarker::Number { delimiter, .. } => delimiter,
            };
            while levels.len() > 1 && item.column < levels[levels.len() - 2].content {
                levels.pop();
            }
            match levels.last_mut() {
                Some(level) if item.column < level.content => {
                    if level.kind != kind {
                        lists.push(Vec::new());
                        level.list = lists.len() - 1;
                        level.kind = kind;
                    }
                    level.column = item.column;
                    level.content = item.content;
                    lists[level.list].push(at);
                }
                _ => {
                    lists.push(vec![at]);
                    levels.push(Level {
                        column: item.column,
                        content: item.content,
                        kind,
                        list: lists.len() - 1,
                    });
                }
            }
        }
        lists.retain(|list| {
            list.first()
                .is_some_and(|at| self.lines[*at].number().is_some())
        });
        lists
    }

    /// Change an item's number, moving what is under it when the new one is
    /// wider or narrower.
    fn set_number(&mut self, at: usize, number: u64) {
        let end = self.item_end(at);
        let line = &mut self.lines[at];
        line.unnumbered = false;
        let Some(Item {
            marker: marker @ LineMarker::Number { delimiter, .. },
            ..
        }) = line.item()
        else {
            return;
        };
        let old = marker.text();
        let new = LineMarker::Number { number, delimiter }.text();
        let start = blanks(line.body.as_bytes());
        line.body.replace_range(start..start + old.len(), &new);
        let change = new.len() as isize - old.len() as isize;
        for line in &mut self.lines[at + 1..end] {
            line.indent(change);
        }
    }

    fn swap_numbers(&mut self, first: usize, second: usize) {
        if let (Some(a), Some(b)) = (self.lines[first].number(), self.lines[second].number()) {
            self.set_number(first, b);
            self.set_number(second, a);
        }
    }

    /// The edit that puts the draft in place of its lines, with the selection
    /// where it was in the text.
    fn finish(self, document: &MarkdownDocument, selection: &Range<usize>) -> SourceEdit {
        let place = |offset: usize| {
            let line = document.line_of(offset);
            let at = line - self.first;
            (at, document.rows[line].source.end - offset)
        };
        let (anchor, caret) = (place(selection.start), place(selection.end));
        self.finish_at(document, anchor, caret)
    }

    /// The same, with each end of the selection given as a line and the length
    /// of the text after it, which changes at the start of the line leave be.
    fn finish_at(
        self,
        document: &MarkdownDocument,
        anchor: (usize, usize),
        caret: (usize, usize),
    ) -> SourceEdit {
        let rows = &document.rows[self.first..self.first + self.replaced];
        let (start, end) = match (rows.first(), rows.last()) {
            (Some(first), Some(last)) => (first.source.start, last.source.end),
            _ => (0, 0),
        };
        let mut text = String::new();
        let mut ends = Vec::with_capacity(self.lines.len());
        for (index, line) in self.lines.iter().enumerate() {
            if index > 0 {
                text.push('\n');
            }
            if let Some(separator) = &line.separator {
                text.push_str(separator);
                text.push('\n');
            }
            text.push_str(&line.quote);
            text.push_str(&line.body);
            ends.push(text.len());
        }
        let place = |(line, after): (usize, usize)| {
            start + ends.get(line).map_or(0, |end| end.saturating_sub(after))
        };
        let (anchor, caret) = (place(anchor), place(caret));

        // Leave out what stayed the same at either end.
        let old = &document.source()[start..end];
        let same = |(a, b): &(char, char)| a == b;
        let before: usize = (old.chars().zip(text.chars()))
            .take_while(same)
            .map(|(character, _)| character.len_utf8())
            .sum();
        let after: usize = (old[before..].chars().rev())
            .zip(text[before..].chars().rev())
            .take_while(same)
            .map(|(character, _)| character.len_utf8())
            .sum();
        SourceEdit {
            range: start + before..end - after,
            text: text[before..text.len() - after].to_string(),
            anchor,
            caret,
        }
    }
}

#[cfg(test)]
mod tests;
