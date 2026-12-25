//! The actions the text editors share, and the key bindings that reach them.
//!
//! The bindings are scoped to the `"TextEditor"` key context. That scope is
//! what keeps `Cmd+C` from suppressing the CSV grid's own copy listener: the
//! grid never enters the context, so the binding never matches there.

use gpui::{Action, App, KeyBinding, actions};

actions!(
    text_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        Home,
        End,
        DocumentStart,
        DocumentEnd,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectHome,
        SelectEnd,
        SelectWordLeft,
        SelectWordRight,
        SelectDocumentStart,
        SelectDocumentEnd,
        SelectAll,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteLineLeft,
        DeleteLineRight,
        Enter,
        LineBreak,
        Tab,
        Outdent,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        ToggleBold,
        ToggleItalic,
        ToggleUnderline,
        ToggleStrikethrough,
        ToggleCode,
        ToggleBulletList,
        ToggleOrderedList,
        ToggleTask,
        ToggleQuote,
        PlainText,
        InsertLink,
        InsertRule,
        InsertTable,
        TickTask,
        AddRowAbove,
        AddRowBelow,
        AddColumnBefore,
        AddColumnAfter,
        RemoveRow,
        RemoveColumn,
        ShiftLeft,
        ShiftRight,
        MoveLineUp,
        MoveLineDown,
    ]
);

/// Make the selected lines headings of one level, or plain text again.
#[derive(Debug, Clone, PartialEq, Eq, Action)]
#[action(namespace = text_editor, no_json)]
pub struct ToggleHeading {
    pub level: u8,
}

/// Bind every editing key in the `"TextEditor"` context.
///
/// A view opts in with `.key_context("TextEditor")`; nothing else in the app
/// sees these bindings.
pub fn bind_text_editor_keys(cx: &mut App) {
    const CONTEXT: &str = "TextEditor";
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some(CONTEXT)),
        KeyBinding::new("delete", Delete, Some(CONTEXT)),
        KeyBinding::new("left", Left, Some(CONTEXT)),
        KeyBinding::new("right", Right, Some(CONTEXT)),
        KeyBinding::new("up", Up, Some(CONTEXT)),
        KeyBinding::new("down", Down, Some(CONTEXT)),
        KeyBinding::new("home", Home, Some(CONTEXT)),
        KeyBinding::new("end", End, Some(CONTEXT)),
        KeyBinding::new("cmd-up", DocumentStart, Some(CONTEXT)),
        KeyBinding::new("cmd-down", DocumentEnd, Some(CONTEXT)),
        KeyBinding::new("alt-left", WordLeft, Some(CONTEXT)),
        KeyBinding::new("alt-right", WordRight, Some(CONTEXT)),
        KeyBinding::new("shift-left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("shift-right", SelectRight, Some(CONTEXT)),
        KeyBinding::new("shift-up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("shift-down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("cmd-left", Home, Some(CONTEXT)),
        KeyBinding::new("cmd-right", End, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-left", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-right", SelectEnd, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-up", SelectDocumentStart, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-down", SelectDocumentEnd, Some(CONTEXT)),
        KeyBinding::new("alt-backspace", DeleteWordLeft, Some(CONTEXT)),
        KeyBinding::new("alt-delete", DeleteWordRight, Some(CONTEXT)),
        KeyBinding::new("cmd-backspace", DeleteLineLeft, Some(CONTEXT)),
        KeyBinding::new("ctrl-k", DeleteLineRight, Some(CONTEXT)),
        KeyBinding::new("shift-home", SelectHome, Some(CONTEXT)),
        KeyBinding::new("shift-end", SelectEnd, Some(CONTEXT)),
        KeyBinding::new("shift-alt-left", SelectWordLeft, Some(CONTEXT)),
        KeyBinding::new("shift-alt-right", SelectWordRight, Some(CONTEXT)),
        KeyBinding::new("cmd-a", SelectAll, Some(CONTEXT)),
        KeyBinding::new("enter", Enter, Some(CONTEXT)),
        KeyBinding::new("tab", Tab, Some(CONTEXT)),
        KeyBinding::new("shift-tab", Outdent, Some(CONTEXT)),
        KeyBinding::new("cmd-v", Paste, Some(CONTEXT)),
        KeyBinding::new("cmd-x", Cut, Some(CONTEXT)),
        KeyBinding::new("cmd-c", Copy, Some(CONTEXT)),
        KeyBinding::new("cmd-z", Undo, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-z", Redo, Some(CONTEXT)),
        KeyBinding::new("cmd-y", Redo, Some(CONTEXT)),
    ]);
    bind_markdown_keys(cx);
}

/// Bind the formatting keys, which are the ones Bear uses.
///
/// They have a context of their own, so that they do nothing in a view whose
/// text has no format.
fn bind_markdown_keys(cx: &mut App) {
    const CONTEXT: &str = "MarkdownEditor";
    cx.bind_keys([
        KeyBinding::new("shift-enter", LineBreak, Some(CONTEXT)),
        KeyBinding::new("cmd-b", ToggleBold, Some(CONTEXT)),
        KeyBinding::new("cmd-i", ToggleItalic, Some(CONTEXT)),
        KeyBinding::new("cmd-u", ToggleUnderline, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-u", ToggleStrikethrough, Some(CONTEXT)),
        KeyBinding::new("cmd-k", InsertLink, Some(CONTEXT)),
        KeyBinding::new("cmd-l", ToggleBulletList, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-l", ToggleOrderedList, Some(CONTEXT)),
        KeyBinding::new("cmd-t", ToggleTask, Some(CONTEXT)),
        KeyBinding::new("shift-cmd-t", ToggleQuote, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-s", InsertRule, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-c", ToggleCode, Some(CONTEXT)),
        KeyBinding::new("cmd-.", TickTask, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-t", InsertTable, Some(CONTEXT)),
        KeyBinding::new("ctrl-cmd-up", AddRowAbove, Some(CONTEXT)),
        KeyBinding::new("ctrl-cmd-down", AddRowBelow, Some(CONTEXT)),
        KeyBinding::new("ctrl-cmd-left", AddColumnBefore, Some(CONTEXT)),
        KeyBinding::new("ctrl-cmd-right", AddColumnAfter, Some(CONTEXT)),
        KeyBinding::new("ctrl-cmd-backspace", RemoveRow, Some(CONTEXT)),
        KeyBinding::new("ctrl-shift-cmd-backspace", RemoveColumn, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-left", ShiftLeft, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-right", ShiftRight, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-up", MoveLineUp, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-down", MoveLineDown, Some(CONTEXT)),
        KeyBinding::new("alt-cmd-0", PlainText, Some(CONTEXT)),
    ]);
    cx.bind_keys((1..=6).map(|level| {
        KeyBinding::new(
            &format!("cmd-{level}"),
            ToggleHeading { level },
            Some(CONTEXT),
        )
    }));
}
