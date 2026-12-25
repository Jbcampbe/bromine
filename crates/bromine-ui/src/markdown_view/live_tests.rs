//! Tests for writing in the page: the block being edited keeps its format, and
//! the keys do what they do in a Mac text field.

use gpui::{ClipboardItem, MouseMoveEvent, VisualTestContext, point};
use gpui::{Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext};

use super::tests::{click, draw, painted, put_caret, text, view};
use super::*;

type View = Entity<MarkdownView>;

fn caret(cx: &mut VisualTestContext, view: &View) -> usize {
    cx.update(|_window, app| view.read(app).caret())
}

fn selected(cx: &mut VisualTestContext, view: &View) -> String {
    cx.update(|_window, app| {
        let view = view.read(app);
        view.document().source()[view.selection()].to_string()
    })
}

/// Where the caret is drawn.
fn caret_at(cx: &mut VisualTestContext, view: &View) -> Bounds<Pixels> {
    cx.update(|_window, app| {
        let view = view.read(app);
        view.caret_bounds(view.caret()).expect("a caret is drawn")
    })
}

/// The source with a `|` where the caret is.
fn with_caret(cx: &mut VisualTestContext, view: &View) -> String {
    let at = caret(cx, view);
    let mut source = text(cx, view);
    source.insert(at, '|');
    source
}

fn press(cx: &mut VisualTestContext, position: Point<Pixels>, click_count: usize) {
    cx.simulate_event(MouseDownEvent {
        position,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count,
        first_mouse: false,
    });
}

fn release(cx: &mut VisualTestContext, position: Point<Pixels>, click_count: usize) {
    cx.simulate_event(MouseUpEvent {
        position,
        modifiers: Modifiers::none(),
        button: MouseButton::Left,
        click_count,
    });
}

/// A point in the middle of the character at `offset`.
fn over(cx: &mut VisualTestContext, view: &View, offset: usize) -> Point<Pixels> {
    let place = |offset| {
        cx.update(|_window, app| view.read(app).caret_bounds(offset).expect("it is drawn"))
    };
    let (start, end) = {
        let mut place = place;
        (place(offset), place(offset + 1))
    };
    point((start.left() + end.left()) / 2.0, start.center().y)
}

#[gpui::test]
fn the_block_being_edited_stays_where_it_was(cx: &mut TestAppContext) {
    let source = "# Title\n\nA line\n\n- item\n- [ ] task\n\n> quote\n\n```rust\nlet a = 1;\n```\n\n---\n\n| cell | wide |\n| :-: | - |\n| x | |\n\nend\n";
    let (view, cx) = view(cx, source);
    draw(cx);
    let tops = |cx: &mut VisualTestContext| {
        let flows = painted(cx, &view);
        // Fences are drawn above and below the code while it is edited.
        flows
            .iter()
            .map(|record| f32::from(record.bounds.center().y).round())
            .collect::<Vec<_>>()
    };
    let before = tops(cx);
    for word in [
        "Title",
        "line",
        "item",
        "task",
        "quote",
        "let",
        "---\n\n| cell",
        "cell",
        "x | |",
        "end",
    ] {
        put_caret(cx, &view, source.find(word).unwrap());
        draw(cx);
        assert_eq!(tops(cx), before, "with the caret in {word:?}");
        let rows = cx.update(|_window, app| view.read(app).row_layouts.len());
        assert_eq!(rows, 0, "no raw source for {word:?}");
    }
}

#[gpui::test]
fn text_does_not_move_until_the_button_is_up(cx: &mut TestAppContext) {
    let source = "a **bold** word\n";
    let (view, cx) = view(cx, source);
    draw(cx);
    let word = source.find("word").unwrap();
    let edge = |cx: &mut VisualTestContext| painted(cx, &view)[0].layout.right_edge();
    let before = edge(cx);
    let bold = over(cx, &view, 5);

    press(cx, bold, 1);
    draw(cx);
    assert_eq!(edge(cx), before, "the markers wait");
    release(cx, bold, 1);
    draw(cx);
    assert!(edge(cx) > before, "the markers of the word are there");

    put_caret(cx, &view, word);
    draw(cx);
    assert_eq!(edge(cx), before, "and gone again");
}

#[gpui::test]
fn two_clicks_select_a_word_and_three_the_paragraph(cx: &mut TestAppContext) {
    let source = "one two\nthree **four** five\n\nnext\n";
    let (view, cx) = view(cx, source);
    draw(cx);
    let position = over(cx, &view, source.find("four").unwrap());
    for count in 1..=2 {
        press(cx, position, count);
        release(cx, position, count);
        draw(cx);
    }
    assert_eq!(selected(cx, &view), "four");

    press(cx, position, 3);
    release(cx, position, 3);
    assert_eq!(selected(cx, &view), "one two\nthree **four** five");
}

#[gpui::test]
fn a_drag_after_two_clicks_goes_word_by_word(cx: &mut TestAppContext) {
    let source = "one two three four\n";
    let (view, cx) = view(cx, source);
    draw(cx);
    let two = over(cx, &view, 5);
    let three = over(cx, &view, 9);
    let one = over(cx, &view, 1);
    press(cx, two, 1);
    release(cx, two, 1);
    press(cx, two, 2);
    let drag = |cx: &mut VisualTestContext, position| {
        cx.simulate_event(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::none(),
        });
    };
    drag(cx, three);
    assert_eq!(selected(cx, &view), "two three");
    drag(cx, one);
    assert_eq!(selected(cx, &view), "one two");
    release(cx, one, 2);
    assert_eq!(selected(cx, &view), "one two");
}

#[gpui::test]
fn a_list_is_written_with_return_and_tab_alone(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "");
    cx.simulate_input("- one");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("two");
    cx.simulate_keystrokes("enter tab");
    assert_eq!(with_caret(cx, &view), "- one\n- two\n  - |");
    cx.simulate_input("three");
    cx.simulate_keystrokes("enter enter enter");
    assert_eq!(with_caret(cx, &view), "- one\n- two\n  - three\n\n|");
    cx.simulate_input("done");
    assert_eq!(text(cx, &view), "- one\n- two\n  - three\n\ndone");
}

#[gpui::test]
fn an_empty_item_is_drawn_before_it_has_text(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "- one\n");
    put_caret(cx, &view, 5);
    cx.simulate_keystrokes("enter");
    draw(cx);
    let empty = caret_at(cx, &view);
    cx.simulate_input("x");
    draw(cx);
    cx.simulate_keystrokes("left");
    draw(cx);
    assert_eq!(caret_at(cx, &view), empty, "the text starts at the caret");
}

#[gpui::test]
fn backspace_takes_a_bullet_and_then_the_line(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "one\n\n- two\n");
    put_caret(cx, &view, 7);
    cx.simulate_keystrokes("backspace");
    assert_eq!(with_caret(cx, &view), "one\n\n|two\n");
    cx.simulate_keystrokes("backspace backspace");
    assert_eq!(with_caret(cx, &view), "one|two\n");
}

#[gpui::test]
fn a_run_of_backspaces_is_one_undo_step(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "one two\n");
    put_caret(cx, &view, 7);
    cx.simulate_keystrokes("backspace backspace backspace");
    assert_eq!(text(cx, &view), "one \n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(with_caret(cx, &view), "one two|\n");
}

#[gpui::test]
fn a_line_break_shows_until_the_caret_leaves(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "one\n\nnext\n");
    put_caret(cx, &view, 3);
    let lines = |cx: &mut VisualTestContext| {
        draw(cx);
        painted(cx, &view)[0].layout.line_count()
    };
    cx.simulate_keystrokes("enter");
    assert_eq!(lines(cx), 2);
    cx.simulate_input("two");
    assert_eq!(text(cx, &view), "one\ntwo\n\nnext\n");
    assert_eq!(lines(cx), 2, "still two lines while it is written");
    cx.simulate_keystrokes("left left");
    assert_eq!(lines(cx), 2);
    put_caret(cx, &view, 10);
    assert_eq!(lines(cx), 1, "one paragraph, as on GitHub");
}

#[gpui::test]
fn up_and_down_follow_the_lines_on_the_page(cx: &mut TestAppContext) {
    let sentence = "words to fill a line and then some ".repeat(12);
    let (view, cx) = view(cx, &format!("{sentence}\n\n# Short\n\n{sentence}\n"));
    put_caret(cx, &view, 40);
    draw(cx);
    let lines = painted(cx, &view)[0].layout.line_count();
    assert!(lines > 1, "the paragraph has to wrap");
    let start = caret_at(cx, &view);

    for line in 1..lines {
        cx.simulate_keystrokes("down");
        draw(cx);
        let now = caret_at(cx, &view);
        let moved = f32::from(now.top() - start.top());
        assert!(
            (moved - 24.0 * line as f32).abs() < 1.0,
            "line {line}: {moved}"
        );
        assert!((now.left() - start.left()).abs() < px(8.0));
    }
    cx.simulate_keystrokes("down");
    let short = text(cx, &view).find("Short").unwrap();
    assert!((short..=short + 5).contains(&caret(cx, &view)));
    cx.simulate_keystrokes("down");
    draw(cx);
    let now = caret_at(cx, &view);
    assert!(
        (now.left() - start.left()).abs() < px(8.0),
        "the column is kept"
    );

    for _ in 0..lines + 1 {
        cx.simulate_keystrokes("up");
        draw(cx);
    }
    assert_eq!(caret_at(cx, &view).top(), start.top());
    cx.simulate_keystrokes("up");
    assert_eq!(caret(cx, &view), 0, "from the first line to the start");
}

#[gpui::test]
fn the_line_keys_go_to_the_ends_of_the_line_on_the_page(cx: &mut TestAppContext) {
    let sentence = "words to fill a line and then some ".repeat(12);
    let (view, cx) = view(cx, &format!("- {}\n", sentence.trim()));
    put_caret(cx, &view, 200);
    draw(cx);
    let top = caret_at(cx, &view).top();

    cx.simulate_keystrokes("cmd-left");
    draw(cx);
    let start = caret(cx, &view);
    assert_eq!(caret_at(cx, &view).top(), top);
    cx.simulate_keystrokes("cmd-right");
    draw(cx);
    assert_eq!(caret_at(cx, &view).top(), top, "not the start of the next");
    assert!(caret(cx, &view) > start + 20);
    cx.simulate_keystrokes("shift-cmd-left");
    assert_eq!(selected(cx, &view).len(), caret_len(cx, &view, start));

    cx.simulate_keystrokes("cmd-up cmd-left");
    assert_eq!(caret(cx, &view), 2, "after the bullet");
}

fn caret_len(cx: &mut VisualTestContext, view: &View, start: usize) -> usize {
    cx.update(|_window, app| view.read(app).selection().end - start)
}

#[gpui::test]
fn the_caret_is_brought_into_view(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, &"A paragraph.\n\n".repeat(200));
    draw(cx);
    let visible = |cx: &mut VisualTestContext| {
        draw(cx);
        draw(cx);
        let caret = caret_at(cx, &view);
        let page = cx.update(|_window, app| view.read(app).scroll.bounds());
        assert!(
            page.top() <= caret.top() && caret.bottom() <= page.bottom(),
            "the caret is at {caret:?} and the page at {page:?}"
        );
    };
    cx.simulate_keystrokes("cmd-down");
    visible(cx);
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("more");
    visible(cx);
    for _ in 0..60 {
        cx.simulate_keystrokes("up");
        draw(cx);
    }
    visible(cx);
    cx.simulate_keystrokes("cmd-up");
    visible(cx);
}

#[gpui::test]
fn words_and_lines_can_be_deleted(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "- one two three\n");
    put_caret(cx, &view, 15);
    cx.simulate_keystrokes("alt-backspace");
    assert_eq!(with_caret(cx, &view), "- one two |\n");
    cx.simulate_keystrokes("cmd-backspace");
    assert_eq!(with_caret(cx, &view), "- |\n");
    cx.simulate_keystrokes("cmd-backspace");
    assert_eq!(with_caret(cx, &view), "|\n", "then the bullet");
}

#[gpui::test]
fn the_format_keys_go_on_and_off(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "word\n");
    put_caret(cx, &view, 0);
    for (keys, formatted) in [
        ("cmd-b", "**word**\n"),
        ("cmd-i", "*word*\n"),
        ("cmd-u", "<ins>word</ins>\n"),
        ("shift-cmd-u", "~~word~~\n"),
        ("cmd-l", "- word\n"),
        ("shift-cmd-l", "1. word\n"),
        ("cmd-t", "- [ ] word\n"),
        ("shift-cmd-t", "> word\n"),
        ("cmd-2", "## word\n"),
        ("alt-cmd-c", "`word`\n"),
    ] {
        let end = text(cx, &view).trim_end().len();
        put_caret(cx, &view, end);
        cx.simulate_keystrokes("shift-cmd-left");
        cx.simulate_keystrokes(keys);
        assert_eq!(text(cx, &view), formatted, "{keys}");
        assert_eq!(selected(cx, &view), "word", "{keys}");
        cx.simulate_keystrokes(keys);
        assert_eq!(text(cx, &view), "word\n", "{keys} again");
    }
}

#[gpui::test]
fn an_address_pasted_over_words_links_them(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "see this\n");
    put_caret(cx, &view, 8);
    cx.simulate_keystrokes("shift-alt-left");
    cx.write_to_clipboard(ClipboardItem::new_string("https://example.com".into()));
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(text(cx, &view), "see [this](https://example.com)\n");
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(text(cx, &view), "see this\n");
}

#[gpui::test]
fn ticking_a_task_leaves_the_caret_alone(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "text\n\n- [ ] task\n");
    put_caret(cx, &view, 2);
    draw(cx);
    click(cx, "md-task-2");
    assert_eq!(with_caret(cx, &view), "te|xt\n\n- [x] task\n");
}

#[gpui::test]
fn a_table_can_be_filled_in_and_left_from_the_keyboard(cx: &mut TestAppContext) {
    let source = "| a | b |\n| --- | --- |\n| c | d |\n";
    let (view, cx) = view(cx, source);
    put_caret(cx, &view, source.find('d').unwrap());
    draw(cx);
    cx.simulate_keystrokes("tab");
    cx.simulate_input("e f");
    assert_eq!(
        text(cx, &view).lines().count(),
        4,
        "a row for the next cell"
    );
    let written = text(cx, &view);
    assert!(
        written.lines().last().unwrap().starts_with("| e f "),
        "{written}"
    );

    cx.simulate_keystrokes("enter");
    cx.simulate_input("after");
    assert!(
        text(cx, &view).ends_with("|\n\nafter\n"),
        "{}",
        text(cx, &view)
    );
}

#[gpui::test]
fn a_table_is_made_and_shaped_from_the_keyboard(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "one\n");
    put_caret(cx, &view, 3);
    let mut then = |keys: &str, typed: &str| {
        cx.simulate_keystrokes(keys);
        cx.simulate_input(typed);
        draw(cx);
        let written = text(cx, &view);
        let cells = |line: &str| {
            let cells = line.trim_matches('|').split('|').map(str::trim);
            cells.collect::<Vec<_>>().join(",")
        };
        written.lines().skip(2).map(cells).collect::<Vec<_>>()
    };
    assert_eq!(then("alt-cmd-t", "a"), ["a,", "---,---", ","]);
    assert_eq!(then("tab", "b"), ["a,b", "---,---", ","]);
    assert_eq!(then("tab", "c"), ["a,b", "---,---", "c,"]);
    assert_eq!(then("ctrl-cmd-down", "d"), ["a,b", "---,---", "c,", "d,"]);
    assert_eq!(
        then("ctrl-cmd-up", "e"),
        ["a,b", "---,---", "c,", "e,", "d,"]
    );
    assert_eq!(
        then("ctrl-cmd-backspace", ""),
        ["a,b", "---,---", "c,", "d,"]
    );
    assert_eq!(
        then("ctrl-cmd-right", "f"),
        ["a,,b", "---,---,---", "c,,", "d,f,"]
    );
    assert_eq!(
        then("ctrl-shift-cmd-backspace", ""),
        ["a,b", "---,---", "c,", "d,"]
    );
}

#[gpui::test]
fn the_caret_moves_through_a_table_as_it_looks(cx: &mut TestAppContext) {
    let source = "top\n\n| ab | cd |\n| -- | -: |\n| ef | gh |\n\nend\n";
    let (view, cx) = view(cx, source);
    let at = |text: &str| source.find(text).unwrap();
    put_caret(cx, &view, at("ab") + 1);
    draw(cx);
    let first = caret_at(cx, &view);

    // Down skips the line that is only there to align the columns.
    cx.simulate_keystrokes("down");
    draw(cx);
    assert_eq!(caret(cx, &view), at("ef") + 1);
    assert!(caret_at(cx, &view).top() > first.top());
    cx.simulate_keystrokes("down");
    assert!(caret(cx, &view) >= at("end"), "out of the table");
    cx.simulate_keystrokes("up up");
    assert_eq!(caret(cx, &view), at("ab") + 1, "and back to where it was");

    // Left and right go from cell to cell without stopping at the pipes.
    put_caret(cx, &view, at("ab") + 2);
    cx.simulate_keystrokes("right");
    assert_eq!(caret(cx, &view), at("cd"));
    cx.simulate_keystrokes("left");
    assert_eq!(caret(cx, &view), at("ab") + 2);

    // The caret lands where the click was, in the right column's own text.
    let between = |view: &MarkdownView| view.caret_bounds(at("gh") + 1).expect("it is drawn");
    let target = cx.update(|_window, app| between(view.read(app)).center());
    cx.simulate_click(target, Modifiers::default());
    assert_eq!(caret(cx, &view), at("gh") + 1);
}

#[gpui::test]
fn a_click_goes_to_the_nearer_side_of_a_letter(cx: &mut TestAppContext) {
    let source = "one two\n\n<div>\n\n<b>raw\n";
    let (view, cx) = view(cx, source);
    // The source of an HTML block is only drawn while the caret is in it.
    put_caret(cx, &view, source.find("<b>").unwrap());
    draw(cx);
    for word in ["one", "two", "raw"] {
        let start = source.find(word).unwrap();
        for at in start..=start + word.len() {
            let found = cx.update(|_window, app| {
                let view = view.read(app);
                let place = view.caret_bounds(at).expect("it is drawn");
                view.offset_for_position(place.center())
            });
            assert_eq!(found, at, "in {word:?}");
        }
    }
}

#[gpui::test]
fn the_caret_shows_a_space_typed_in_a_cell(cx: &mut TestAppContext) {
    let source = "| ab | c |\n| - | - |\n| d | e |\n";
    let (view, cx) = view(cx, source);
    put_caret(cx, &view, source.find("ab").unwrap() + 2);
    draw(cx);
    let before = caret_at(cx, &view);
    cx.simulate_input(" ");
    draw(cx);
    let after = caret_at(cx, &view);
    assert_eq!(after.top(), before.top());
    assert!(after.left() > before.left(), "{before:?} {after:?}");
}

#[gpui::test]
fn going_on_with_a_list_does_not_spread_it_out(cx: &mut TestAppContext) {
    let (view, cx) = view(cx, "- one\n- two\n- three\n");
    put_caret(cx, &view, "- one\n- two\n- three".len());
    draw(cx);
    let (one, two) = (over(cx, &view, 3), over(cx, &view, 9));
    cx.simulate_keystrokes("enter enter");
    for letter in ["-", " ", "[", " ", "]", " ", "x"] {
        cx.simulate_input(letter);
        draw(cx);
        assert_eq!(over(cx, &view, 3), one, "after {letter:?}");
        assert_eq!(over(cx, &view, 9), two, "after {letter:?}");
    }
    assert_eq!(text(cx, &view), "- one\n- two\n- three\n- [ ] x\n");
}

/// The page is a copy of the source, so an edit that is not followed by a new
/// one would draw text that is no longer there.
#[gpui::test]
fn every_edit_draws_the_new_page(cx: &mut TestAppContext) {
    let source = "# Title\n\n- [ ] one\n- two\n\n| a | b |\n| - | - |\n| c | d |\n\n```\ncode\n```\n\nend **bold**\n";
    let (view, cx) = view(cx, source);
    draw(cx);
    let keys = [
        "backspace",
        "enter",
        "tab",
        "shift-tab",
        "cmd-b",
        "alt-backspace",
        "delete",
        "cmd-z",
        "shift-cmd-z",
        "alt-cmd-up",
        "alt-cmd-down",
        "cmd-l",
        "shift-enter",
        "cmd-backspace",
        "alt-cmd-s",
        "alt-cmd-t",
        "cmd-.",
        "ctrl-cmd-up",
        "ctrl-cmd-right",
        "ctrl-cmd-backspace",
        "ctrl-shift-cmd-backspace",
        "cmd-k",
        "alt-delete",
        "ctrl-k",
    ];
    for start in (0..source.len()).step_by(3) {
        for key in keys {
            put_caret(cx, &view, start);
            cx.simulate_keystrokes(key);
            draw(cx);
            cx.simulate_input("x");
            draw(cx);
            for motion in [
                "up",
                "down",
                "cmd-left",
                "cmd-right",
                "alt-left",
                "alt-right",
            ] {
                cx.simulate_keystrokes(motion);
            }
            draw(cx);
            // Back to where this began, however many steps that took.
            for _ in 0..4 {
                if text(cx, &view) != source {
                    cx.simulate_keystrokes("cmd-z");
                    draw(cx);
                }
            }
            assert_eq!(text(cx, &view), source, "{key} at {start}");
        }
    }
}
