//! The block syntax at the start of a line.
//!
//! While a line is edited its `- `, `## `, or `> ` is drawn as a bullet, a
//! larger line, or a bar, never as text. The caret therefore has no business
//! inside it, and Return, Tab, and Backspace act on it as one unit. This module
//! is the single place that knows where that syntax ends and the text begins.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::words::{word_after, word_before};

use super::{MarkdownDocument, RowKind, TableBlock};

/// A list item's bullet or number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineMarker {
    Bullet(char),
    Number { number: u64, delimiter: char },
}

impl LineMarker {
    /// The marker as it is written, without the space after it.
    pub(super) fn text(self) -> String {
        match self {
            Self::Bullet(bullet) => bullet.to_string(),
            Self::Number { number, delimiter } => format!("{number}{delimiter}"),
        }
    }

    /// Whether two items next to each other with these markers are in one list.
    pub(super) fn is_like(self, other: Self) -> bool {
        match (self, other) {
            (Self::Bullet(one), Self::Bullet(other)) => one == other,
            (
                Self::Number { delimiter: one, .. },
                Self::Number {
                    delimiter: other, ..
                },
            ) => one == other,
            _ => false,
        }
    }
}

/// What a line starts with, before its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinePrefix {
    /// How many `>` markers there are, and the bytes they and the space after
    /// each of them take.
    pub quotes: usize,
    pub quote_len: usize,
    /// The bytes of blank space after the quote markers.
    pub indent: usize,
    /// The column that space reaches, which is what nesting depends on.
    pub column: usize,
    /// The column a list item's text starts in. A line indented this far
    /// belongs to the item.
    pub content_column: usize,
    pub marker: Option<LineMarker>,
    pub task: Option<bool>,
    pub heading: Option<u8>,
    /// The bytes of the heading marker and the space after it.
    pub heading_len: usize,
    /// The bytes of all of it. The line's text starts here.
    pub len: usize,
}

impl LinePrefix {
    /// Read the prefix of one line on its own, without knowing what surrounds
    /// it. [`MarkdownDocument::prefix`] checks the result against the parser.
    pub(super) fn read(line: &str) -> Self {
        let bytes = line.as_bytes();
        let mut prefix = Self::default();
        let mut at = 0;
        loop {
            let spaces = blanks(&bytes[at..]);
            if spaces > 3 || bytes.get(at + spaces) != Some(&b'>') {
                break;
            }
            at += spaces + 1;
            if bytes.get(at) == Some(&b' ') {
                at += 1;
            }
            prefix.quotes += 1;
            prefix.quote_len = at;
        }

        prefix.len = at;
        let indent = blanks(&bytes[at..]);
        if at + indent == bytes.len() {
            // Space with nothing after it is not indenting anything.
            return prefix;
        }
        prefix.indent = indent;
        prefix.column = columns(&bytes[at..at + indent]);
        prefix.content_column = prefix.column;
        at += indent;

        if !is_rule(&line[at..])
            && let Some((marker, width)) = read_marker(&line[at..])
        {
            let spaces = blanks(&bytes[at + width..]);
            // An item without text yet has one space after its marker; any
            // more would be the start of the text.
            let empty = at + width + spaces == bytes.len();
            let spaces = if empty || spaces > 4 { 1 } else { spaces };
            at += width + spaces;
            prefix.marker = Some(marker);
            prefix.content_column += width + spaces;
            prefix.task = match line.get(at..at + 4) {
                Some("[ ] ") => Some(false),
                Some("[x] " | "[X] ") => Some(true),
                _ => None,
            };
            if prefix.task.is_some() {
                at += 4;
            }
        }

        let hashes = bytes[at..].iter().take_while(|byte| **byte == b'#').count();
        if (1..=6).contains(&hashes) && bytes.get(at + hashes) == Some(&b' ') {
            let spaces = blanks(&bytes[at + hashes..]);
            let empty = at + hashes + spaces == bytes.len();
            prefix.heading = Some(hashes as u8);
            prefix.heading_len = hashes + if empty { 1 } else { spaces };
            at += prefix.heading_len;
        }
        prefix.len = at;
        prefix
    }

    /// The same line, taken to hold nothing but text after its quote markers.
    fn text_only(&self, keep_indent: bool) -> Self {
        let indent = if keep_indent { self.indent } else { 0 };
        let column = if keep_indent { self.column } else { 0 };
        Self {
            quotes: self.quotes,
            quote_len: self.quote_len,
            indent,
            column,
            content_column: column,
            len: self.quote_len + indent,
            ..Self::default()
        }
    }
}

/// The first `count` quote markers of a line, with the space after each.
pub(super) fn quote_markers(line: &str, count: usize) -> &str {
    let bytes = line.as_bytes();
    let mut at = 0;
    for _ in 0..count {
        let spaces = blanks(&bytes[at..]);
        if bytes.get(at + spaces) != Some(&b'>') {
            break;
        }
        at += spaces + 1;
        if bytes.get(at) == Some(&b' ') {
            at += 1;
        }
    }
    &line[..at]
}

/// How many bytes of blank space some text starts with.
pub(super) fn blanks(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

fn columns(blank: &[u8]) -> usize {
    blank.iter().fold(0, |column, byte| match byte {
        b'\t' => (column / 4 + 1) * 4,
        _ => column + 1,
    })
}

/// Whether a line is a `---`, `***`, or `___` rule rather than a list item.
fn is_rule(text: &str) -> bool {
    let mut characters = text.chars().filter(|character| !character.is_whitespace());
    let Some(first @ ('-' | '*' | '_')) = characters.next() else {
        return false;
    };
    let mut count = 1;
    for character in characters {
        if character != first {
            return false;
        }
        count += 1;
    }
    count >= 3
}

/// A bullet or number at the start of `text`, and its length. It only counts
/// once the space after it has been typed.
fn read_marker(text: &str) -> Option<(LineMarker, usize)> {
    let bytes = text.as_bytes();
    let (marker, width) = match *bytes.first()? {
        bullet @ (b'-' | b'*' | b'+') => (LineMarker::Bullet(bullet as char), 1),
        b'0'..=b'9' => {
            let digits = bytes
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            let delimiter = *bytes.get(digits)?;
            if digits > 9 || !matches!(delimiter, b'.' | b')') {
                return None;
            }
            let marker = LineMarker::Number {
                number: text[..digits].parse().ok()?,
                delimiter: delimiter as char,
            };
            (marker, digits + 1)
        }
        _ => return None,
    };
    matches!(bytes.get(width), Some(b' ' | b'\t')).then_some((marker, width))
}

impl MarkdownDocument {
    /// The source of one line, without its line break.
    pub fn line(&self, line: usize) -> &str {
        self.rows
            .get(line)
            .map_or("", |row| &self.source()[row.source.clone()])
    }

    /// The block syntax a line starts with, or none where the line is code, a
    /// table, or HTML and those characters are only characters.
    pub fn prefix(&self, line: usize) -> LinePrefix {
        let Some(row) = self.rows.get(line) else {
            return LinePrefix::default();
        };
        let prefix = LinePrefix::read(self.line(line));
        match row.kind {
            RowKind::Code | RowKind::Fence if row.quote_depth > 0 => prefix.text_only(false),
            RowKind::Code
            | RowKind::Fence
            | RowKind::Html
            | RowKind::Rule
            | RowKind::TableRow { .. }
            | RowKind::TableDelimiter => LinePrefix::default(),
            _ if prefix.marker.is_none() || row.starts_item => prefix,
            // The parser does not see an item here. It will once the text is
            // typed, unless this is a number that cannot follow a paragraph.
            _ if self.is_pending_item(line, &prefix) => prefix,
            _ => prefix.text_only(true),
        }
    }

    fn is_pending_item(&self, line: usize, prefix: &LinePrefix) -> bool {
        let empty = self.line(line)[prefix.len..].trim().is_empty();
        let starts = matches!(
            prefix.marker,
            Some(LineMarker::Bullet(_) | LineMarker::Number { number: 1, .. })
        );
        empty && starts
    }

    /// Where a line's text starts, after its block syntax.
    pub fn content_start(&self, line: usize) -> usize {
        self.rows.get(line).map_or(0, |row| {
            (row.source.start + self.prefix(line).len).min(row.source.end)
        })
    }

    /// The nearest place to `offset` that a caret can be.
    pub fn caret_stop(&self, offset: usize) -> usize {
        let offset = offset.min(self.source().len());
        offset.max(self.content_start(self.line_of(offset)))
    }

    /// Whether a line has nothing on it after its block syntax.
    pub fn is_blank_line(&self, line: usize) -> bool {
        self.line(line)[self.prefix(line).len..].trim().is_empty()
    }

    /// Where the caret goes with one press of the left arrow.
    pub fn caret_left(&self, offset: usize) -> usize {
        if let Some((table, cell)) = self.cell_around(offset) {
            if offset > cell.start {
                return self.grapheme_before(offset).max(cell.start);
            }
            let before = table.cells().rfind(|other| other.source.end < cell.start);
            return match before {
                Some(cell) => cell.source.end,
                None => self.end_of_line_above(table.lines.start, offset),
            };
        }
        let line = self.line_of(offset);
        let start = self.content_start(line);
        if offset > start {
            return self.grapheme_before(offset).max(start);
        }
        self.end_of_line_above(line, offset)
    }

    /// Where the caret goes with one press of the right arrow.
    pub fn caret_right(&self, offset: usize) -> usize {
        if let Some((table, cell)) = self.cell_around(offset) {
            if offset < cell.end {
                return self.grapheme_after(offset).min(cell.end);
            }
            let mut cells = table.cells();
            return match cells.find(|other| other.source.start > cell.end) {
                Some(cell) => cell.source.start,
                None => self.start_of_line_below(table.lines.end, offset),
            };
        }
        let line = self.line_of(offset);
        let end = self.text_end_of(line);
        if offset < end {
            return self.grapheme_after(offset).min(end);
        }
        self.start_of_line_below(line + 1, offset)
    }

    /// Where the text of a line ends, before a `\` or the spaces that only say
    /// that the next line is one too.
    pub fn text_end_of(&self, line: usize) -> usize {
        let Some(row) = self.rows.get(line) else {
            return self.source().len();
        };
        let end = row.source.end;
        let goes_on = row.kind == RowKind::Paragraph || row.kind == RowKind::ListItem;
        let joined = self
            .rows
            .get(line + 1)
            .is_some_and(|below| below.kind == RowKind::Paragraph && !self.is_gap(line + 1));
        if !goes_on || !joined {
            return end;
        }
        let text = &self.source()[self.content_start(line)..end];
        let slashes = text.len() - text.trim_end_matches('\\').len();
        let spaces = text.len() - text.trim_end_matches(' ').len();
        match (slashes, spaces) {
            (slashes, _) if slashes % 2 == 1 => end - 1,
            (_, spaces) if spaces >= 2 && spaces < text.len() => end - spaces,
            _ => end,
        }
    }

    /// Where the caret goes one word to the left. It never stops inside a
    /// line's marker, and stops at the end of each table cell.
    pub fn word_left(&self, offset: usize) -> usize {
        let at = if offset > self.reach(offset).start {
            offset
        } else {
            self.caret_left(offset)
        };
        let reach = self.reach(at);
        let start = reach.start.min(at);
        start + word_before(&self.source()[start..at], at - start)
    }

    /// Where the caret goes one word to the right.
    pub fn word_right(&self, offset: usize) -> usize {
        let at = if offset < self.reach(offset).end {
            offset
        } else {
            self.caret_right(offset)
        };
        let end = self.reach(at).end.max(at);
        at + word_after(&self.source()[at..end], 0)
    }

    /// The text the caret can move through without leaving its line or its
    /// table cell.
    pub fn reach(&self, offset: usize) -> Range<usize> {
        if let Some((_, cell)) = self.cell_around(offset) {
            return cell;
        }
        let line = self.line_of(offset);
        self.content_start(line)..self.text_end_of(line)
    }

    /// The end of the document's text.
    ///
    /// A file's last line break only ends its last line. It takes another one
    /// for there to be an empty line to type on.
    pub fn text_end(&self) -> usize {
        let last = self.rows.len().saturating_sub(1);
        match last.checked_sub(1) {
            Some(above) if self.is_gap(last) && !self.is_gap(above) => self.rows[above].source.end,
            _ => self.source().len(),
        }
    }

    /// The gap between two blocks is one step wide however it is written,
    /// because it is one space on the page.
    fn end_of_line_above(&self, line: usize, stay: usize) -> usize {
        let above = (0..line)
            .rev()
            .find(|line| !self.is_gap(*line) && !self.is_delimiter(*line));
        let Some(row) = above.and_then(|line| self.rows.get(line)) else {
            return if self.is_gap(0) && line > 0 { 0 } else { stay };
        };
        match (above, self.cell_near(row.source.end)) {
            (_, Some(cell)) => cell.end,
            (Some(line), None) => self.text_end_of(line),
            (None, None) => row.source.end,
        }
    }

    fn start_of_line_below(&self, line: usize, stay: usize) -> usize {
        let below =
            (line..self.rows.len()).find(|line| !self.is_gap(*line) && !self.is_delimiter(*line));
        let Some(line) = below else {
            return self.text_end().max(stay);
        };
        let start = self.content_start(line);
        self.cell_near(start).map_or(start, |cell| cell.start)
    }

    fn is_delimiter(&self, line: usize) -> bool {
        self.rows[line].kind == RowKind::TableDelimiter
    }

    fn cell_around(&self, offset: usize) -> Option<(&TableBlock, Range<usize>)> {
        let position = self.cell_at_offset(offset)?;
        let table = self.tables.get(position.table)?;
        let cell = table.cell(position.row, position.column)?;
        Some((table, cell.source.clone()))
    }

    /// The table cell closest to an offset on the same line, for a caret that
    /// would land on a `|`.
    pub fn cell_near(&self, offset: usize) -> Option<Range<usize>> {
        let line = self.line_of(offset);
        let table = self.table_of_block(self.rows.get(line)?.block)?;
        let line = &self.rows[line].source;
        table
            .cells()
            .filter(|cell| line.start <= cell.source.start && cell.source.end <= line.end)
            .min_by_key(|cell| {
                cell.source.start.saturating_sub(offset) + offset.saturating_sub(cell.source.end)
            })
            .map(|cell| cell.source.clone())
    }

    fn grapheme_before(&self, offset: usize) -> usize {
        self.source()[..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn grapheme_after(&self, offset: usize) -> usize {
        self.source()[offset..]
            .graphemes(true)
            .next()
            .map_or(offset, |grapheme| offset + grapheme.len())
    }

    /// The lines a selection touches. One that ends at the very start of a line
    /// does not include that line.
    pub fn selected_lines(&self, selection: &Range<usize>) -> Range<usize> {
        let first = self.line_of(selection.start);
        let mut last = self.line_of(selection.end);
        if last > first && selection.end <= self.content_start(last) {
            last -= 1;
        }
        first..last + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn prefix(source: &str, line: usize) -> LinePrefix {
        MarkdownDocument::from_str(Path::new("notes.md"), source).prefix(line)
    }

    #[test]
    fn a_prefix_ends_where_the_text_starts() {
        for (line, len) in [
            ("text", 0),
            ("# Title", 2),
            ("###   Title", 6),
            ("- item", 2),
            ("  * item", 4),
            ("12. item", 4),
            ("3) item", 3),
            ("- [ ] task", 6),
            ("- [x] task", 6),
            ("> quote", 2),
            ("> > quote", 4),
            ("> - [ ] task", 8),
            ("- # heading in an item", 4),
            // Not finished, so still text.
            ("#", 0),
            ("-", 0),
            ("1.", 0),
            ("#hashtag", 0),
            ("####### seven", 0),
            // Rules, not items.
            ("- - -", 0),
            ("* * *", 0),
        ] {
            assert_eq!(LinePrefix::read(line).len, len, "{line:?}");
        }
    }

    #[test]
    fn an_empty_item_has_one_space_after_its_marker() {
        assert_eq!(LinePrefix::read("- ").len, 2);
        assert_eq!(LinePrefix::read("-   ").len, 2);
        assert_eq!(LinePrefix::read("## ").len, 3);
        assert_eq!(LinePrefix::read("- [ ] ").len, 6);
    }

    #[test]
    fn markers_inside_code_and_tables_are_text() {
        assert_eq!(prefix("```\n- not an item\n```\n", 1).len, 0);
        assert_eq!(prefix("    - indented code\n", 0).len, 0);
        assert_eq!(prefix("| - a | b |\n| --- | --- |\n", 0).len, 0);
        assert_eq!(prefix("> ```\n> - x\n> ```\n", 1).len, 2, "only the quote");
    }

    #[test]
    fn a_marker_under_a_paragraph_counts_before_its_text_is_typed() {
        assert!(prefix("text\n- ", 1).marker.is_some());
        assert!(prefix("text\n1. ", 1).marker.is_some());
        assert!(
            prefix("text\n2. ", 1).marker.is_none(),
            "only a list from 1 can follow a paragraph"
        );
        assert!(prefix("text\n2. two", 1).marker.is_none());
    }

    #[test]
    fn the_caret_stops_at_the_text_and_steps_over_the_marker() {
        let document = MarkdownDocument::from_str(Path::new("notes.md"), "one\n- two\n");
        assert_eq!(document.caret_stop(4), 6);
        assert_eq!(document.caret_stop(7), 7);
        assert_eq!(document.caret_left(6), 3, "to the end of the line above");
        assert_eq!(document.caret_left(7), 6);
        assert_eq!(document.caret_right(3), 6);
    }

    #[test]
    fn the_space_between_two_blocks_is_one_step() {
        let document = MarkdownDocument::from_str(Path::new("notes.md"), "one\n\n\n# two\n");
        assert_eq!(document.caret_right(3), 8);
        assert_eq!(document.caret_left(8), 3);
        assert_eq!(
            document.caret_right(11),
            11,
            "the last line break ends the line"
        );
        assert_eq!(document.caret_left(0), 0);
    }

    #[test]
    fn a_blank_line_at_the_end_can_be_reached() {
        let document = MarkdownDocument::from_str(Path::new("notes.md"), "one\n\n");
        assert_eq!(document.text_end(), 5);
        assert_eq!(document.caret_right(3), 5);
        assert_eq!(document.caret_left(5), 3);
    }

    #[test]
    fn the_caret_walks_through_a_table_by_cell() {
        let source = "a\n\n| b | c |\n| - | - |\n| d | e |\n\nf\n";
        let document = MarkdownDocument::from_str(Path::new("notes.md"), source);
        let at = |text: &str| source.find(text).unwrap();
        let mut caret = 1;
        for text in ["b", "c", "d", "e", "f"] {
            caret = document.caret_right(caret);
            assert_eq!(caret, at(text), "to {text}");
            caret = document.caret_right(caret);
            assert_eq!(caret, at(text) + 1, "past {text}");
        }
        for text in ["f", "e", "d", "c", "b", "a"] {
            caret = document.caret_left(caret);
            assert_eq!(caret, at(text), "back over {text}");
            caret = document.caret_left(caret);
        }
        assert_eq!(caret, 0);
    }

    #[test]
    fn a_hard_line_break_is_not_a_place_for_the_caret() {
        let document =
            MarkdownDocument::from_str(Path::new("notes.md"), "one\\\ntwo  \nthree\n\nfour\\\n");
        assert_eq!(document.caret_left(5), 3);
        assert_eq!(document.caret_right(3), 5);
        assert_eq!(document.caret_right(8), 11);
        let last = document.source().trim_end().len();
        assert_eq!(document.text_end_of(4), last, "nothing to break before");
    }

    #[test]
    fn moving_by_word_stays_out_of_markers() {
        let document = MarkdownDocument::from_str(
            Path::new("notes.md"),
            "one two\n\n- [ ] three four\n\n| a b | c |\n| - | - |\n",
        );
        let three = document.source().find("three").unwrap();
        assert_eq!(document.word_left(three + 5), three);
        assert_eq!(
            document.word_left(three),
            4,
            "the last word of the line above"
        );
        assert_eq!(document.word_right(7), three + 5);
        assert_eq!(document.word_left(0), 0);
        let cell = document.source().find("a b").unwrap();
        assert_eq!(document.word_right(cell + 3), cell + 7);
        assert_eq!(document.word_left(cell + 6), cell + 2);
    }
}
