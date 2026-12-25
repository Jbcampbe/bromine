use std::path::Path;

use super::*;

/// A document and the selection in it, which `|` marks the ends of.
fn read(marked: &str) -> (MarkdownDocument, Range<usize>) {
    let start = marked.find('|').expect("a caret is marked");
    let rest = marked.replacen('|', "", 1);
    let end = rest.find('|').unwrap_or(start);
    let source = rest.replacen('|', "", 1);
    let document = MarkdownDocument::from_str(Path::new("notes.md"), &source);
    (document, start..end)
}

/// The source after an edit, marked the same way.
fn write(mut document: MarkdownDocument, edit: Option<SourceEdit>) -> String {
    let Some(edit) = edit else {
        return "nothing".into();
    };
    document.apply(&edit, 0);
    let (start, end) = (edit.anchor.min(edit.caret), edit.anchor.max(edit.caret));
    let mut out = document.source().to_string();
    if end > start {
        out.insert(end, '|');
    }
    out.insert(start, '|');
    out
}

fn enter(marked: &str) -> String {
    let (document, selection) = read(marked);
    let edit = document.newline(&selection);
    write(document, Some(edit))
}

fn backspace(marked: &str) -> String {
    let (document, selection) = read(marked);
    let edit = document.delete_backward(selection.start);
    write(document, edit)
}

fn delete(marked: &str) -> String {
    let (document, selection) = read(marked);
    let edit = document.delete_forward(selection.start);
    write(document, edit)
}

fn tab(marked: &str, outdent: bool) -> String {
    let (document, selection) = read(marked);
    let edit = document.shift(&selection, outdent);
    write(document, edit)
}

fn inline(marked: &str, format: InlineFormat) -> String {
    let (document, selection) = read(marked);
    let edit = document.toggle_inline(&selection, format);
    write(document, edit)
}

fn line(marked: &str, format: LineFormat) -> String {
    let (document, selection) = read(marked);
    let edit = document.toggle_line(&selection, format);
    write(document, edit)
}

fn shove(marked: &str, down: bool) -> String {
    let (document, selection) = read(marked);
    let edit = document.move_lines(&selection, down);
    write(document, edit)
}

#[test]
fn return_continues_what_the_line_is() {
    assert_eq!(enter("one|"), "one\n|");
    assert_eq!(enter("- one|"), "- one\n- |");
    assert_eq!(enter("  * one|"), "  * one\n  * |");
    assert_eq!(enter("- [x] done|"), "- [x] done\n- [ ] |");
    assert_eq!(enter("1. one|"), "1. one\n2. |");
    assert_eq!(enter("> one|"), "> one\n> |");
    assert_eq!(enter("> - one|"), "> - one\n> - |");
    assert_eq!(enter("# Title|"), "# Title\n|");
}

#[test]
fn return_splits_a_line_without_keeping_the_space() {
    assert_eq!(enter("- one|two"), "- one\n- |two");
    assert_eq!(enter("- one| two"), "- one \n- |two");
    assert_eq!(enter("- one |two"), "- one \n- |two");
    assert_eq!(enter("one |two"), "one \n|two");
    assert_eq!(enter("one  |two"), "one \n|two", "not a hard break");
    assert_eq!(enter("- one |"), "- one\n- |");
    assert_eq!(enter("- |one"), "- \n- |one");
    assert_eq!(enter("- a|b\n- c|d\n"), "- a\n- |d\n");
}

#[test]
fn return_above_a_heading_moves_it_down() {
    assert_eq!(enter("# |Title"), "\n# |Title");
}

#[test]
fn return_on_an_empty_item_leaves_the_list() {
    assert_eq!(enter("- one\n- |"), "- one\n\n|");
    assert_eq!(enter("- |"), "|");
    assert_eq!(enter("- one\n- [ ] |\n"), "- one\n\n|\n");
    assert_eq!(enter("- one\n\n- |"), "- one\n\n|", "already apart");
    assert_eq!(enter("- one\n- |\n- two"), "- one\n\n|\n- two");
    assert_eq!(
        enter("1. one\n2. |\n3. two"),
        "1. one\n\n|\n\n3. two",
        "a list cannot start at 3 straight after text"
    );
    assert_eq!(enter("> - one\n> - |"), "> - one\n>\n> |");
}

#[test]
fn return_on_an_empty_nested_item_goes_up_one_level() {
    assert_eq!(enter("- one\n  - two\n  - |"), "- one\n  - two\n- |");
    assert_eq!(
        enter("1. one\n   1. two\n   2. |"),
        "1. one\n   1. two\n2. |"
    );
}

#[test]
fn return_on_an_empty_quote_line_leaves_the_quote() {
    assert_eq!(enter("> one\n> |"), "> one\n\n|");
    assert_eq!(enter("> > one\n> > |"), "> > one\n>\n> |");
}

#[test]
fn return_after_dashes_makes_a_rule_rather_than_a_heading() {
    assert_eq!(enter("text\n---|"), "text\n\n---\n|");
    assert_eq!(enter("text\n\n---|"), "text\n\n---\n|");
}

#[test]
fn return_in_code_keeps_the_indentation() {
    assert_eq!(enter("```\n  a|\n```"), "```\n  a\n  |\n```");
    assert_eq!(enter("```rust|\n```"), "```rust\n|\n```");
    assert_eq!(enter("```\n- a|\n```"), "```\n- a\n|\n```");
    assert_eq!(enter("> ```\n> a|\n> ```"), "> ```\n> a\n> |\n> ```");
}

#[test]
fn numbers_follow_an_item_put_in_or_taken_out() {
    assert_eq!(enter("1. a|\n2. b\n3. c\n"), "1. a\n2. |\n3. b\n4. c\n");
    assert_eq!(enter("5. a|\n6. b"), "5. a\n6. |\n7. b");
    assert_eq!(enter("1. a|\n1. b\n1. c"), "1. a\n1. |\n1. b\n1. c");
    assert_eq!(tab("1. a\n2. b|\n3. c", false), "1. a\n   1. b|\n2. c");
    assert_eq!(tab("1. a\n   1. b|\n2. c", true), "1. a\n2. b|\n3. c");
    assert_eq!(
        enter("8. a|\n9. b\n   - under\n"),
        "8. a\n9. |\n10. b\n    - under\n",
        "what is under a wider number moves with it"
    );
}

#[test]
fn shift_return_stays_in_the_paragraph() {
    let line_break = |marked: &str| {
        let (document, selection) = read(marked);
        let edit = document.line_break(&selection);
        write(document, Some(edit))
    };
    assert_eq!(line_break("one| two"), "one\\\n| two");
    assert_eq!(line_break("- one|"), "- one\\\n  |");
    assert_eq!(line_break("> one|"), "> one\\\n> |");
    assert_eq!(line_break("# one|"), "# one\n|");
}

#[test]
fn backspace_takes_a_marker_away_whole() {
    assert_eq!(backspace("## |Title"), "|Title");
    assert_eq!(backspace("- |one"), "|one");
    assert_eq!(backspace("- [ ] |one"), "|one");
    assert_eq!(backspace("text\n- [ ] |"), "text\n|");
    assert_eq!(backspace("> |one"), "|one");
    assert_eq!(backspace("- one\n  - |two"), "- one\n  |two");
    assert_eq!(backspace("- one|"), "nothing", "an ordinary deletion");
    assert_eq!(backspace("one\n|two"), "nothing");
}

#[test]
fn a_line_that_stops_being_an_item_stays_out_of_the_one_above() {
    assert_eq!(backspace("- one\n- |two"), "- one\n\n|two");
    assert_eq!(backspace("- one\n\n|two"), "- one|two", "and goes back in");
    assert_eq!(backspace("> one\n> |two"), "> one\n\n|two");
    assert_eq!(backspace("- one\n  |two"), "- one|two");
}

#[test]
fn backspace_between_two_markers_takes_both() {
    assert_eq!(backspace("a **|** b"), "a | b");
    assert_eq!(backspace("`|`"), "|");
}

#[test]
fn delete_at_the_end_of_a_line_takes_the_next_marker() {
    assert_eq!(delete("- one|\n- two"), "- one|two");
    assert_eq!(delete("one|\n## two"), "one|two");
    assert_eq!(delete("one|\n\ntwo"), "one|\ntwo");
    assert_eq!(delete("one\n|\n- two"), "one\n- |two");
    assert_eq!(delete("o|ne"), "nothing");
}

#[test]
fn tab_nests_an_item_under_the_one_above() {
    assert_eq!(tab("- a\n- b|", false), "- a\n  - b|");
    assert_eq!(tab("1. a\n- |", false), "1. a\n   - |");
    assert_eq!(tab("- a\n- b|\n  - c", false), "- a\n  - b|\n    - c");
    assert_eq!(
        tab("- a|", false),
        "nothing",
        "there is nothing to nest under"
    );
    assert_eq!(tab("- a\n  - b|", false), "nothing");
    assert_eq!(tab("text|", false), "nothing");
    assert_eq!(tab("- a\n- |b\n- c|", false), "- a\n  - |b\n  - c|");
}

#[test]
fn shift_tab_moves_an_item_out() {
    assert_eq!(tab("- a\n  - b|\n    - c", true), "- a\n- b|\n  - c");
    assert_eq!(tab("- a|", true), "nothing");
}

#[test]
fn tab_indents_code() {
    assert_eq!(tab("```\na|\n```", false), "```\na    |\n```");
    assert_eq!(tab("```\n|a\nb|\n```", false), "```\n    |a\n    b|\n```");
    assert_eq!(tab("```\n    a|\n```", true), "```\na|\n```");
}

#[test]
fn a_format_goes_on_and_comes_off() {
    use InlineFormat::*;
    assert_eq!(inline("a |b| c", Bold), "a **|b|** c");
    assert_eq!(inline("a **|b|** c", Bold), "a |b| c");
    assert_eq!(inline("a |**b**| c", Bold), "a |b| c");
    assert_eq!(inline("a |b| c", Italic), "a *|b|* c");
    assert_eq!(inline("**|b|**", Italic), "***|b|***");
    assert_eq!(inline("***|b|***", Bold), "*|b|*");
    assert_eq!(inline("***|b|***", Italic), "**|b|**");
    assert_eq!(inline("__|b|__", Bold), "|b|");
    assert_eq!(inline("|b|", Strikethrough), "~~|b|~~");
    assert_eq!(inline("|b|", Underline), "<ins>|b|</ins>");
    assert_eq!(inline("<ins>|b|</ins>", Underline), "|b|");
    assert_eq!(inline("|b|", Code), "`|b|`");
    assert_eq!(inline("`|b|`", Code), "|b|");
    assert_eq!(
        inline("a| b |c", Bold),
        "a **|b|** c",
        "never around a space"
    );
}

#[test]
fn a_format_covers_text_that_partly_has_it() {
    use InlineFormat::*;
    assert_eq!(inline("|a **b** c|", Bold), "**|a b c|**");
    assert_eq!(inline("**a |b| c**", Bold), "**a** |b| **c**");
    assert_eq!(inline("**|a| b**", Bold), "|a| **b**");
    assert_eq!(inline("- |a\n- b|", Bold), "- **|a**\n- **b|**");
    assert_eq!(inline("- **|a**\n- **b|**", Bold), "- |a\n- b|");
}

#[test]
fn a_format_without_a_selection_is_for_what_comes_next() {
    use InlineFormat::*;
    assert_eq!(inline("a |", Bold), "a **|**");
    assert_eq!(inline("a **|**", Bold), "a |");
    assert_eq!(inline("a **b|**", Bold), "a **b**|");
    assert_eq!(inline("a **b**|", Bold), "a **b|**");
    assert_eq!(inline("a **b|c**", Bold), "a b|c");
    assert_eq!(inline("```\na|\n```", Bold), "nothing");
}

#[test]
fn a_line_format_goes_on_and_comes_off() {
    use LineFormat::*;
    assert_eq!(line("a|", Heading(2)), "## a|");
    assert_eq!(line("## a|", Heading(2)), "a|");
    assert_eq!(line("## a|", Heading(3)), "### a|");
    assert_eq!(line("- a|", Heading(1)), "# a|");
    assert_eq!(line("a|", Bullet), "- a|");
    assert_eq!(line("- a|", Bullet), "a|");
    assert_eq!(line("|", Bullet), "- |");
    assert_eq!(line("- a|", Task), "- [ ] a|");
    assert_eq!(line("- [x] a|", Task), "a|");
    assert_eq!(line("- [ ] a|", Bullet), "- a|");
    assert_eq!(line("|a\nb|", Ordered), "1. |a\n2. b|");
    assert_eq!(line("1. a\nb|", Ordered), "1. a\n2. b|");
    assert_eq!(line("|a\n\nb|", Quote), "> |a\n> \n> b|");
    assert_eq!(line("> a|", Quote), "a|");
    assert_eq!(line("- a\n- b|", Bullet), "- a\n\nb|");
    assert_eq!(line("- a|\n  - b", Ordered), "1. a|\n   - b");
    assert_eq!(line("### a|", Text), "a|");
}

#[test]
fn lines_move_past_their_neighbours() {
    assert_eq!(shove("- a|\n- b", true), "- b\n- a|");
    assert_eq!(shove("- a\n  - x\n- b|", false), "- b|\n- a\n  - x");
    assert_eq!(shove("1. a\n2. b|", false), "1. b|\n2. a");
    assert_eq!(shove("- a|", true), "nothing");
    assert_eq!(shove("- a\n  - b|", false), "nothing");
    assert_eq!(shove("one|\n\ntwo\n\nthree", true), "two\n\none|\n\nthree");
    assert_eq!(shove("one\n\n# two|\n", false), "# two|\n\none\n");
}

#[test]
fn a_link_is_made_from_words_or_from_an_address() {
    let link = |marked: &str, address| {
        let (document, selection) = read(marked);
        let edit = document.link(&selection, address);
        write(document, edit)
    };
    assert_eq!(link("a |b| c", None), "a [b](|) c");
    assert_eq!(link("|https://a.b|", None), "[|](https://a.b)");
    assert_eq!(link("a |", None), "a [|]()");
    assert_eq!(
        link("a |b| c", Some("https://a.b")),
        "a [b](https://a.b)| c"
    );
}

#[test]
fn opening_a_code_block_closes_it() {
    let tick = |marked: &str| {
        let (document, selection) = read(marked);
        let edit = document.typed(&selection, "`");
        write(document, edit)
    };
    assert_eq!(tick("``|"), "```|\n```");
    assert_eq!(tick("text\n``|\n\nmore"), "text\n```|\n```\n\nmore");
    assert_eq!(tick("- ``|"), "- ```|\n  ```");
    assert_eq!(tick("a ``|"), "nothing");
    assert_eq!(
        tick("```\ncode\n``|\n```\n"),
        "```\ncode\n```|\n",
        "the fence that is already there"
    );
}

#[test]
fn a_new_table_stands_apart_from_the_text_around_it() {
    let table = |marked: &str| {
        let (document, selection) = read(marked);
        let edit = document.insert_table(selection.start);
        write(document, edit)
    };
    let empty = "| |    |     |\n| --- | --- |\n|     |     |";
    assert_eq!(table("|"), empty);
    assert_eq!(table("one|"), format!("one\n\n{empty}"));
    assert_eq!(table("one|\ntwo"), format!("one\n\n{empty}\n\ntwo"));
    assert_eq!(table("one\n\n|\n\ntwo"), format!("one\n\n{empty}\n\ntwo"));
    assert_eq!(table("```\na|\n```"), "nothing");
}

#[test]
fn tasks_are_ticked_together() {
    let tick = |source: &str, lines| {
        let document = MarkdownDocument::from_str(Path::new("notes.md"), source);
        let (range, text) = document.tick(lines)?;
        let mut source = source.to_string();
        source.replace_range(range, &text);
        Some(source)
    };
    let ticked = |source, lines| tick(source, lines).expect("there is a task");
    assert_eq!(ticked("- [ ] a", 0..1), "- [x] a");
    assert_eq!(ticked("- [X] a", 0..1), "- [ ] a");
    assert_eq!(
        ticked("- [x] a\n- b [ ]\n  - [ ] c\n- [ ] d", 0..3),
        "- [x] a\n- b [ ]\n  - [x] c\n- [ ] d"
    );
    assert_eq!(ticked("- [x] a\n- [x] b", 0..2), "- [ ] a\n- [ ] b");
    assert_eq!(tick("text\n- a", 0..2), None);
}

#[test]
fn backspace_undoes_a_return_in_the_middle_of_a_line() {
    for marked in ["one |two", "- one |two", "- one|two", "> 1. one |two"] {
        let mut now = enter(marked);
        while now.contains('\n') {
            // The view deletes one character when no rule of ours applies.
            now = match backspace(&now).as_str() {
                "nothing" => now.replace("\n|", "|"),
                edited => edited.to_string(),
            };
        }
        assert_eq!(now, marked);
    }
}

#[test]
fn a_new_item_right_after_a_list_goes_on_with_it() {
    let space = |marked: &str| {
        let (document, selection) = read(marked);
        let edit = document.typed(&selection, " ");
        write(document, edit)
    };
    assert_eq!(space("- a\n- b\n\n-|"), "- a\n- b\n- |");
    assert_eq!(space("- a\n  - b\n\n-|\n\nend"), "- a\n  - b\n- |\n\nend");
    assert_eq!(space("text\n\n1. a\n\n2.|"), "text\n\n1. a\n2. |");
    assert_eq!(space("- a\n\n  -|"), "- a\n  - |");
    assert_eq!(space("> - a\n>\n> -|"), "> - a\n> - |");
    // These items have space between them, so the new one should too.
    assert_eq!(space("- a\n\n- b\n\n-|"), "nothing");
    // These are not the list above, or not a list at all.
    assert_eq!(space("- a\n\n1.|"), "nothing");
    assert_eq!(space("- a\n\n\n-|"), "nothing");
    assert_eq!(space("text\n\n-|"), "nothing");
    assert_eq!(space("- a\n\nb -|"), "nothing");
    assert_eq!(space("-|"), "nothing");
}

/// Every command leaves a document its own undo can restore exactly.
#[test]
fn a_command_is_one_step_to_undo() {
    let source = "1. a\n2. b\n   - c\n3. d\n";
    let mut document = MarkdownDocument::from_str(Path::new("notes.md"), source);
    let edit = document.shift(&(9..9), false).expect("the item nests");
    document.apply(&edit, 9);
    assert_eq!(document.source(), "1. a\n   1. b\n      - c\n2. d\n");
    let undone = document.undo().expect("there is a step to undo");
    assert_eq!(document.source(), source);
    assert_eq!(undone.caret, 9);
    assert!(document.undo().is_none());
}

#[test]
fn joining_lines_takes_the_line_break_mark_too() {
    assert_eq!(backspace("one\\\n|two"), "one|two");
    assert_eq!(backspace("one  \n|two"), "one|two");
    assert_eq!(backspace("- one\\\n  |two"), "- one|two");
    assert_eq!(delete("one|\\\ntwo"), "one|two");
}

#[test]
fn deleting_a_word_leaves_no_half_of_a_format() {
    let word = |marked: &str, forward: bool| {
        let (document, selection) = read(marked);
        let edit = document.delete_word(selection.start, forward);
        write(document, edit)
    };
    assert_eq!(word("one two|", false), "one |");
    assert_eq!(word("one |two", true), "one |");
    assert_eq!(word("a **bold**|", false), "a |");
    assert_eq!(word("a **bold|**", false), "a **|**");
    assert_eq!(word("a **two bold**|", false), "a **two |**");
    assert_eq!(word("a |**two bold**", true), "a **| bold**");
    assert_eq!(
        word("- |one", false),
        "nothing",
        "that is the marker's turn"
    );
    assert_eq!(word("one\n|two", false), "nothing");
    assert_eq!(word("- one|", false), "- |");
}

#[test]
fn a_rule_goes_under_the_line_being_written() {
    let rule = |marked: &str| {
        let (document, selection) = read(marked);
        let edit = document.insert_rule(selection.start);
        write(document, edit)
    };
    assert_eq!(rule("on|e\n\ntwo"), "one\n\n---\n|\n\ntwo");
    assert_eq!(rule("one\n|"), "one\n\n---\n|");
    assert_eq!(rule("|"), "---\n|");

    // A pipe is not a caret here.
    let source = "| a | b |\n| - | - |\n| c | d |\n\nend";
    let mut document = MarkdownDocument::from_str(Path::new("notes.md"), source);
    let edit = document.insert_rule(2).expect("a rule fits under a table");
    document.apply(&edit, 2);
    assert_eq!(
        document.source(),
        "| a | b |\n| - | - |\n| c | d |\n\n---\n\n\nend",
        "after the table, not through it"
    );
    assert_eq!(rule("```\na|\n```"), "nothing");
}
