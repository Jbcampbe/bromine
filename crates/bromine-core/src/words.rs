//! Where words start and end, for moving, deleting, and selecting by word.
//!
//! An apostrophe inside a word belongs to it. Everything else that is not a
//! letter or a digit is between words, Markdown's own punctuation included, so
//! the word in `_this_` is `this`.

use std::ops::Range;

fn floor(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Whether the character at `at` is part of a word.
fn in_word(text: &str, at: usize, character: char) -> bool {
    let is_word = |character: char| character.is_alphanumeric();
    if is_word(character) {
        return true;
    }
    matches!(character, '\'' | '\u{2019}')
        && text[..at].chars().next_back().is_some_and(is_word)
        && text[at + character.len_utf8()..]
            .chars()
            .next()
            .is_some_and(is_word)
}

/// The start of the word before `offset`, or of the text.
pub fn word_before(text: &str, offset: usize) -> usize {
    let offset = floor(text, offset);
    let mut start = None;
    for (at, character) in text[..offset].char_indices().rev() {
        if in_word(text, at, character) {
            start = Some(at);
        } else if let Some(start) = start {
            return start;
        }
    }
    start.unwrap_or(0)
}

/// The end of the word after `offset`, or of the text.
pub fn word_after(text: &str, offset: usize) -> usize {
    let offset = floor(text, offset);
    let mut found = false;
    for (at, character) in text[offset..].char_indices() {
        let at = offset + at;
        if in_word(text, at, character) {
            found = true;
        } else if found {
            return at;
        }
    }
    text.len()
}

/// What a double click at `offset` selects: the word there, or else the one
/// character, or the whole of a space.
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let offset = floor(text, offset);
    let after = text[offset..].chars().next();
    let before = text[..offset].chars().next_back();
    let run = |matches: &dyn Fn(usize, char) -> bool| {
        let start = text[..offset]
            .char_indices()
            .rev()
            .take_while(|(at, character)| matches(*at, *character))
            .last()
            .map_or(offset, |(at, _)| at);
        let end = text[offset..]
            .char_indices()
            .find(|(at, character)| !matches(offset + at, *character))
            .map_or(text.len(), |(at, _)| offset + at);
        start..end
    };
    let word = run(&|at, character| in_word(text, at, character));
    if !word.is_empty() {
        return word;
    }
    match (after, before) {
        (Some(' ' | '\t'), _) => run(&|_, character| matches!(character, ' ' | '\t')),
        (Some('\n') | None, Some(before)) if before != '\n' => offset - before.len_utf8()..offset,
        (Some(after), _) if after != '\n' => offset..offset + after.len_utf8(),
        _ => offset..offset,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_by_word_stops_at_the_words() {
        assert_eq!(word_before("one two", 7), 4);
        assert_eq!(word_before("one two ", 8), 4);
        assert_eq!(word_before("one", 2), 0);
        assert_eq!(word_before("  ", 2), 0);
        assert_eq!(word_after("one two", 3), 7);
        assert_eq!(word_after("one, two", 0), 3);
        assert_eq!(word_after("one  ", 3), 5);
        assert_eq!(word_before("don't", 5), 0);
        assert_eq!(word_after("don\u{2019}t stop", 0), 7);
        assert_eq!(word_before("the 'quoted'", 12), 5);
        assert_eq!(word_before("caf\u{e9}", 5), 0);
    }

    #[test]
    fn a_double_click_selects_what_is_under_it() {
        assert_eq!(word_at("one two", 5), 4..7);
        assert_eq!(word_at("one two", 7), 4..7);
        assert_eq!(
            word_at("one two", 3),
            0..3,
            "the edge of a word is the word"
        );
        assert_eq!(word_at("**one**", 3), 2..5);
        assert_eq!(word_at("a -- b", 3), 3..4);
        assert_eq!(word_at("a   b", 2), 1..4);
        assert_eq!(word_at("one!", 4), 3..4);
        assert_eq!(word_at("", 0), 0..0);
        assert_eq!(word_at("a\n\nb", 2), 2..2);
    }
}
