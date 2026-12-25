//! Marks of more than one cell, bulk edits, header names, column widths, and
//! find and replace, driven through real key and pointer events.

use super::*;

type Grid = Entity<CsvGrid>;

fn ready(cx: &mut TestAppContext) -> (Grid, &mut VisualTestContext) {
    let (grid, cx) = grid(cx);
    bind_editing_keys(cx);
    focus(cx, &grid);
    draw(cx);
    (grid, cx)
}

fn table(cx: &mut VisualTestContext, grid: &Grid) -> Vec<String> {
    cx.update(|_window, app| {
        let table = &grid.read(app).document.table;
        std::iter::once(table.headers())
            .chain(table.rows().iter().map(Vec::as_slice))
            .map(|row| row.join(","))
            .collect()
    })
}

fn query(cx: &mut VisualTestContext, grid: &Grid) -> String {
    cx.update(|_window, app| grid.read(app).query().to_string())
}

fn dirty(cx: &mut VisualTestContext, grid: &Grid) -> bool {
    cx.update(|_window, app| grid.read(app).is_dirty(app))
}

fn width(cx: &mut VisualTestContext, grid: &Grid, column: usize) -> f32 {
    cx.update(|_window, app| grid.read(app).column_widths[column])
}

fn copy(cx: &mut VisualTestContext, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

fn cells(from: (usize, usize), to: (usize, usize)) -> Selection {
    let at = |(position, column)| CellAt { position, column };
    Selection::Cells {
        anchor: at(from),
        head: at(to),
    }
}

/// Press, move, and release, from the centre of one element to another point.
fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    draw(cx);
}

fn centre(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} was not laid out"))
        .center()
}

fn double_click(cx: &mut VisualTestContext, selector: &'static str) {
    let half = cx.debug_bounds(selector).expect("laid out").size.width / 2.0;
    double_click_at(cx, selector, f32::from(half));
    draw(cx);
}

#[gpui::test]
fn dragging_shift_clicking_and_shift_arrows_all_mark_a_block(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    let second = cell_x(cx, &grid, 1);
    let origin = |cx: &mut VisualTestContext, row| cx.debug_bounds(row).unwrap().origin;

    let from = origin(cx, "row-0") + point(px(10.0), px(5.0));
    let to = origin(cx, "row-1") + point(px(second), px(5.0));
    drag(cx, from, to);
    assert_eq!(mark(cx, &grid), cells((0, 0), (1, 1)));

    // The drag is over, so moving on must not keep stretching the mark.
    let below = origin(cx, "row-2") + point(px(10.0), px(5.0));
    cx.simulate_mouse_move(below, None, Modifiers::none());
    assert_eq!(mark(cx, &grid), cells((0, 0), (1, 1)));

    cx.simulate_mouse_down(below, MouseButton::Left, Modifiers::shift());
    cx.simulate_mouse_up(below, MouseButton::Left, Modifiers::shift());
    assert_eq!(mark(cx, &grid), cells((0, 0), (2, 0)));

    cx.simulate_keystrokes("shift-right shift-up");
    assert_eq!(mark(cx, &grid), cells((0, 0), (1, 1)));

    let (first, last) = (centre(cx, "row-number-0"), centre(cx, "row-number-1"));
    drag(cx, first, last);
    assert_eq!(mark(cx, &grid), Selection::Rows { anchor: 0, head: 1 });

    cx.simulate_keystrokes("cmd-a cmd-c");
    assert_eq!(
        clipboard_text(cx).as_deref(),
        Some("ada\t412\ngrace\t88\nalan\t1337")
    );
}

#[gpui::test]
fn a_block_is_cut_and_pasted_somewhere_else(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);

    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("shift-down shift-right cmd-x");
    assert_eq!(
        table(cx, &grid),
        ["name,commits", ",", ",", "alan,1337"],
        "a cut empties the cells and keeps the rows"
    );

    // One row and one column past the edge, so the table has to grow both ways.
    click_at(cx, "row-2", 10.0);
    cx.simulate_keystrokes("right cmd-v");
    assert_eq!(
        table(cx, &grid),
        [
            "name,commits,column 3",
            ",,",
            ",,",
            "alan,ada,412",
            ",grace,88"
        ]
    );
    assert_eq!(mark(cx, &grid), cells((2, 1), (3, 2)));

    cx.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(
        table(cx, &grid),
        ["name,commits", "ada,412", "grace,88", "alan,1337"],
        "the cut and the paste are one undo step each"
    );
    assert!(!dirty(cx, &grid));
}

#[gpui::test]
fn a_paste_into_a_sorted_view_lands_on_the_rows_that_were_shown(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click(cx, "header-1");
    draw(cx);
    assert_eq!(column_values(cx, &grid, 0), ["grace", "ada", "alan"]);

    copy(cx, "GRACE\nADA");
    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("cmd-v");
    assert_eq!(
        table(cx, &grid),
        ["name,commits", "ADA,412", "GRACE,88", "alan,1337"]
    );
}

#[gpui::test]
fn pasting_a_block_with_nothing_marked_says_what_to_do(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    for block in ["x\ty", "x\ny"] {
        copy(cx, block);
        cx.simulate_keystrokes("cmd-v");
        assert!(!dirty(cx, &grid));
        assert_eq!(query(cx, &grid), "", "a block is not a filter");
        assert!(cx.update(|_window, app| grid.read(app).notice.is_some()));
    }

    // The next paste that works takes the complaint away.
    copy(cx, "ada");
    cx.simulate_keystrokes("cmd-v");
    assert!(cx.update(|_window, app| grid.read(app).notice.is_none()));
}

#[gpui::test]
fn pasting_with_nothing_marked_goes_into_the_filter(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    // The line break a copied line brings along is not part of the search.
    copy(cx, "la\n");
    cx.simulate_keystrokes("a cmd-v");

    assert_eq!(query(cx, &grid), "ala", "it lands after what was typed");
    assert_eq!(column_values(cx, &grid, 0), ["alan"]);
    assert!(!dirty(cx, &grid));
}

#[gpui::test]
fn clicking_the_search_box_takes_the_paste_away_from_the_mark(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    copy(cx, "grace");
    click_at(cx, "row-0", 10.0);
    draw(cx);

    click(cx, "search-box");
    assert_eq!(mark(cx, &grid), Selection::None);
    cx.simulate_keystrokes("cmd-v");

    assert_eq!(query(cx, &grid), "grace");
    assert_eq!(column_values(cx, &grid, 0), ["grace"]);
    assert!(!dirty(cx, &grid), "the marked cell kept its value");
}

#[gpui::test]
fn clicking_the_search_box_keeps_what_was_typed_into_a_cell(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("enter");
    draw(cx);
    cx.simulate_input("!");
    draw(cx);

    click(cx, "search-box");
    copy(cx, "ada!");
    cx.simulate_keystrokes("cmd-v");

    assert_eq!(table(cx, &grid)[1], "ada!,412");
    assert_eq!(query(cx, &grid), "ada!");
}

#[gpui::test]
fn pasting_reaches_the_find_field(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    cx.simulate_keystrokes("cmd-f");
    draw(cx);
    copy(cx, "grace");
    cx.simulate_keystrokes("cmd-v enter");

    assert_eq!(mark(cx, &grid), cells((1, 0), (1, 0)));
    assert_eq!(query(cx, &grid), "");
}

#[gpui::test]
fn backspace_empties_a_mark_and_edits_the_filter_without_one(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    cx.simulate_keystrokes("a l");
    assert_eq!(query(cx, &grid), "al");
    cx.simulate_keystrokes("backspace");
    assert_eq!(query(cx, &grid), "a");
    assert!(!dirty(cx, &grid));

    draw(cx);
    click(cx, "row-number-0");
    cx.simulate_keystrokes("backspace");
    assert_eq!(query(cx, &grid), "a", "the filter is left alone");
    assert_eq!(table(cx, &grid)[1], ",");
}

#[gpui::test]
fn filling_copies_the_edge_of_the_mark_across_it(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("shift-down shift-down cmd-d");
    assert_eq!(
        table(cx, &grid),
        ["name,commits", "ada,412", "ada,88", "ada,1337"]
    );
    assert_eq!(mark(cx, &grid), cells((0, 0), (2, 0)));

    // One cell takes the value beside it.
    cx.simulate_keystrokes("down right cmd-r");
    assert_eq!(table(cx, &grid)[2], "ada,ada");
}

#[gpui::test]
fn double_clicking_a_header_renames_it_and_leaves_the_sort_alone(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click(cx, "header-0");
    draw(cx);
    let sort = cx.update(|_window, app| grid.read(app).sort());
    assert!(sort.is_some());

    double_click(cx, "header-1");
    assert_eq!(cx.update(|_window, app| grid.read(app).sort()), sort);

    // The old name is selected, so typing replaces it, and none of it filters.
    cx.simulate_keystrokes("t o t a l");
    assert!(dirty(cx, &grid), "a draft is unsaved work");
    assert_eq!(table(cx, &grid)[0], "name,commits");
    assert_eq!(query(cx, &grid), "");

    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(table(cx, &grid)[0], "name,total");

    cx.simulate_keystrokes("cmd-z");
    assert_eq!(table(cx, &grid)[0], "name,commits");
    assert!(!dirty(cx, &grid));
}

#[gpui::test]
fn escape_keeps_the_old_header_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click(cx, "letter-0");
    cx.simulate_keystrokes("enter");
    draw(cx);
    cx.simulate_keystrokes("x escape");
    draw(cx);
    assert_eq!(table(cx, &grid)[0], "name,commits");
    assert!(!dirty(cx, &grid));

    cx.simulate_keystrokes("a");
    assert_eq!(query(cx, &grid), "a");
}

#[gpui::test]
fn saving_during_a_rename_writes_the_new_name_and_keeps_the_keyboard(cx: &mut TestAppContext) {
    let directory = std::env::temp_dir().join(format!("bromine-rename-{}", std::process::id()));
    std::fs::create_dir_all(&directory).expect("the temporary directory is created");
    let path = directory.join("rename.csv");
    std::fs::write(&path, "name,commits\nada,412\n").expect("the fixture is written");
    let (grid, cx) = cx.add_window_view(|_window, cx| {
        CsvGrid::new(path.clone(), load_csv(&path).expect("it loads"), cx)
    });
    bind_editing_keys(cx);
    focus(cx, &grid);
    draw(cx);

    double_click(cx, "header-0");
    cx.simulate_keystrokes("w h o");
    cx.update(|_window, app| grid.update(app, |grid, cx| grid.save(cx)));
    draw(cx);

    assert!(!dirty(cx, &grid));
    assert_eq!(
        std::fs::read_to_string(&path).expect("it is readable"),
        "who,commits\nada,412\n"
    );
    cx.simulate_keystrokes("a");
    assert_eq!(query(cx, &grid), "a", "the grid has the keyboard again");
    std::fs::remove_dir_all(&directory).expect("the temporary directory is removed");
}

#[gpui::test]
fn rows_have_shortcuts_for_every_structural_edit(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    let names = |cx: &mut VisualTestContext| {
        table(cx, &grid)[1..]
            .iter()
            .map(|row| row.split(',').next().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };

    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("cmd-enter");
    assert_eq!(names(cx), ["ada", "", "grace", "alan"]);
    assert_eq!(mark(cx, &grid), Selection::row(1));
    cx.simulate_keystrokes("cmd-shift-enter");
    assert_eq!(names(cx), ["ada", "", "", "grace", "alan"]);
    cx.simulate_keystrokes("shift-down cmd-backspace");
    assert_eq!(names(cx), ["ada", "grace", "alan"]);

    click_at(cx, "row-0", 10.0);
    cx.simulate_keystrokes("shift-down alt-down");
    assert_eq!(names(cx), ["alan", "ada", "grace"]);
    assert_eq!(mark(cx, &grid), cells((1, 0), (2, 0)));
    cx.simulate_keystrokes("alt-down");
    assert_eq!(names(cx), ["alan", "ada", "grace"], "the edge stops a move");
    cx.simulate_keystrokes("alt-up");
    assert_eq!(names(cx), ["ada", "grace", "alan"]);

    cx.simulate_keystrokes("cmd-shift-d");
    assert_eq!(names(cx), ["ada", "grace", "ada", "grace", "alan"]);
    assert_eq!(mark(cx, &grid), Selection::Rows { anchor: 2, head: 3 });
}

#[gpui::test]
fn columns_have_shortcuts_for_every_structural_edit(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    let headers = |cx: &mut VisualTestContext| table(cx, &grid)[0].clone();

    click(cx, "letter-0");
    cx.simulate_keystrokes("cmd-shift-d");
    assert_eq!(headers(cx), "name,name,commits");
    cx.simulate_keystrokes("alt-right");
    assert_eq!(headers(cx), "name,commits,name");
    assert_eq!(mark(cx, &grid), Selection::column(2));
    cx.simulate_keystrokes("cmd-backspace");
    assert_eq!(headers(cx), "name,commits");
    cx.simulate_keystrokes("cmd-alt-left");
    assert_eq!(headers(cx), "name,column 2,commits");
    cx.simulate_keystrokes("cmd-alt-right");
    assert_eq!(headers(cx), "name,column 2,column 3,commits");

    // From a cell, the column needs its own shortcut: plain Cmd+Backspace takes
    // the row.
    cx.simulate_keystrokes("down cmd-alt-backspace");
    assert_eq!(headers(cx), "name,column 2,commits");
}

#[gpui::test]
fn rows_do_not_move_while_the_view_is_sorted(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click(cx, "header-1");
    draw(cx);
    click(cx, "row-number-0");
    cx.simulate_keystrokes("alt-down");
    assert!(!dirty(cx, &grid));
    assert!(cx.update(|_window, app| grid.read(app).notice.is_some()));

    draw(cx);
    click(cx, "edit-clear-sort");
    draw(cx);
    assert_eq!(column_values(cx, &grid, 0), ["ada", "grace", "alan"]);
    click(cx, "row-number-0");
    cx.simulate_keystrokes("alt-down");
    assert_eq!(column_values(cx, &grid, 0), ["grace", "ada", "alan"]);
}

#[gpui::test]
fn the_sort_and_a_dragged_width_follow_their_column(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    click(cx, "header-1");
    draw(cx);
    let fitted = width(cx, &grid, 1);

    let edge = centre(cx, "resize-letter-1");
    drag(cx, edge, edge + point(px(80.0), px(120.0)));
    assert_eq!(width(cx, &grid, 1), fitted + 80.0);
    assert_eq!(
        cx.update(|_window, app| grid.read(app).sort().map(|key| key.direction)),
        Some(Direction::Ascending),
        "a resize is not a header click"
    );

    let sorted = |cx: &mut VisualTestContext| {
        cx.update(|_window, app| grid.read(app).sort().map(|key| key.column))
    };
    click(cx, "letter-0");
    cx.simulate_keystrokes("cmd-alt-left");
    assert_eq!(sorted(cx), Some(2));
    assert_eq!(width(cx, &grid, 2), fitted + 80.0);

    cx.simulate_keystrokes("cmd-z");
    assert_eq!(sorted(cx), Some(1));
    assert_eq!(width(cx, &grid, 1), fitted + 80.0);

    draw(cx);
    double_click(cx, "resize-name-1");
    assert_eq!(width(cx, &grid, 1), fitted, "a double click fits it again");
}

#[gpui::test]
fn a_column_cannot_be_dragged_away_to_nothing(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    let edge = centre(cx, "resize-name-0");
    drag(cx, edge, point(px(0.0), edge.y));
    assert!(width(cx, &grid, 0) >= 20.0);
}

#[gpui::test]
fn find_walks_the_matches_without_filtering(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    cx.simulate_keystrokes("cmd-f");
    draw(cx);
    cx.simulate_keystrokes("A shift-a backspace");
    assert_eq!(query(cx, &grid), "");
    assert_eq!(visible_rows(cx, &grid), 3);
    assert_eq!(
        cx.update(|_window, app| grid.read(app).find.as_ref().map(|bar| bar.matches)),
        Some(3)
    );

    cx.simulate_keystrokes("enter");
    assert_eq!(mark(cx, &grid), Selection::cell(0, 0));
    cx.simulate_keystrokes("enter cmd-g");
    assert_eq!(mark(cx, &grid), Selection::cell(2, 0));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(mark(cx, &grid), Selection::cell(1, 0));

    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.update(|_window, app| grid.read(app).find.is_none()));
    cx.simulate_keystrokes("down");
    assert_eq!(mark(cx, &grid), Selection::cell(2, 0));
}

#[gpui::test]
fn replace_changes_the_marked_match_and_replace_all_the_rest(cx: &mut TestAppContext) {
    let (grid, cx) = ready(cx);
    cx.simulate_keystrokes("cmd-f");
    draw(cx);
    cx.simulate_keystrokes("a tab o enter");
    assert!(!dirty(cx, &grid), "the first press only shows the match");
    assert_eq!(mark(cx, &grid), Selection::cell(0, 0));

    cx.simulate_keystrokes("enter");
    assert_eq!(column_values(cx, &grid, 0), ["odo", "grace", "alan"]);
    assert_eq!(mark(cx, &grid), Selection::cell(1, 0));

    draw(cx);
    click(cx, "edit-replace-all");
    assert_eq!(column_values(cx, &grid, 0), ["odo", "groce", "olon"]);

    // Back in the grid, the whole replace-all is one step.
    click(cx, "close-find");
    draw(cx);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(column_values(cx, &grid, 0), ["odo", "grace", "alan"]);
}

#[gpui::test]
fn the_arrow_keys_scroll_the_mark_into_view(cx: &mut TestAppContext) {
    let (grid, cx) = tall_grid(cx);
    bind_editing_keys(cx);
    focus(cx, &grid);
    draw(cx);
    for _ in 0..60 {
        cx.simulate_keystrokes("down");
    }
    let (offset, height) = cx.update(|_window, app| {
        let scroll = &grid.read(app).body_scroll;
        (
            f32::from(scroll.offset().y),
            f32::from(scroll.bounds().size.height),
        )
    });
    let top = 60.0 * ROW_HEIGHT + offset;
    assert!(offset < 0.0 && top >= 0.0 && top + ROW_HEIGHT <= height + 0.5);
}
