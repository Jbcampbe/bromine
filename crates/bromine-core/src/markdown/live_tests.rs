use std::path::Path;

use super::*;

/// The page around a caret, one line per line shown, with the markers that are
/// visible in braces and the caret as `|`.
fn show(marked: &str, breaks: bool) -> String {
    show_after(marked, breaks, true)
}

fn show_after(marked: &str, breaks: bool, typed: bool) -> String {
    let start = marked.find('|').expect("a caret is marked");
    let rest = marked.replacen('|', "", 1);
    let end = rest.find('|').unwrap_or(start);
    let source = rest.replacen('|', "", 1);
    let document = MarkdownDocument::from_str(Path::new("notes.md"), &source);
    let newlines: Vec<usize> = source.match_indices('\n').map(|(at, _)| at).collect();
    let page = document.page_at(end, typed);
    let mut out = Vec::new();
    outline(
        &document,
        &page,
        &(start..end),
        if breaks { &newlines } else { &[] },
        &mut out,
    );
    out.join("\n")
}

fn outline(
    document: &MarkdownDocument,
    nodes: &[Node],
    focus: &Range<usize>,
    breaks: &[usize],
    out: &mut Vec<String>,
) {
    for node in nodes {
        let lines = node.lines.clone();
        match &node.kind {
            NodeKind::Paragraph(flow) => {
                out.push(live(document, flow, lines, focus, breaks));
            }
            NodeKind::Heading { level, content } => {
                let text = live(document, content, lines, focus, breaks);
                out.push(format!("h{level} {text}"));
            }
            NodeKind::List { items, .. } => {
                for item in items {
                    let first = out.len();
                    outline(document, &item.children, focus, breaks, out);
                    for (index, line) in out[first..].iter_mut().enumerate() {
                        *line = format!("{} {line}", if index == 0 { "•" } else { " " });
                    }
                }
            }
            NodeKind::Quote { children, .. } => {
                let first = out.len();
                outline(document, children, focus, breaks, out);
                for line in &mut out[first..] {
                    *line = format!("> {line}");
                }
            }
            NodeKind::Code(code) => out.push(format!("code of {}", code.lines.len())),
            NodeKind::Rule => out.push("rule".into()),
            _ => out.push("other".into()),
        }
    }
}

fn live(
    document: &MarkdownDocument,
    flow: &Flow,
    lines: Range<usize>,
    focus: &Range<usize>,
    breaks: &[usize],
) -> String {
    let flow = if lines.contains(&document.line_of(focus.end)) {
        document.live_flow(flow, lines.clone(), focus, breaks)
    } else {
        flow.clone()
    };
    let mut out = String::new();
    let mut shown = focus.is_empty();
    let mut put = false;
    for inline in &flow.inlines {
        match inline {
            Inline::Text(text) => {
                let mut piece = text.text.clone();
                let exact = text.text.len() == text.source.len();
                if shown && !put && text.source.start <= focus.end && focus.end <= text.source.end {
                    let at = if exact {
                        focus.end - text.source.start
                    } else {
                        0
                    };
                    let later = flow.inlines.iter().any(|other| {
                        matches!(other, Inline::Text(other) if other.source.start == focus.end
                            && other.source.start > text.source.start)
                    });
                    if !later {
                        piece.insert(at, '|');
                        put = true;
                    }
                }
                if text.style.marker {
                    out.push_str(&format!("{{{piece}}}"));
                } else {
                    out.push_str(&piece);
                }
            }
            Inline::Image(_) => out.push('#'),
            Inline::Break => out.push('/'),
        }
    }
    shown = shown && !put;
    if shown && lines.contains(&document.line_of(focus.end)) {
        out.push_str(" (caret lost)");
    }
    out
}

#[test]
fn only_the_span_the_caret_touches_shows_its_markers() {
    assert_eq!(show("a **b** c *d*|", false), "a b c {*}d{*|}");
    assert_eq!(show("a **|b** c *d*", false), "a {**}|b{**} c d");
    assert_eq!(show("a| **b** c", false), "a| b c");
    assert_eq!(show("a |**b** c", false), "a {|**}b{**} c");
    assert_eq!(show("~~a~~ `b|`", false), "a {`}b{|`}");
    assert_eq!(show("***a|***", false), "{***}a{|***}");
}

#[test]
fn a_selection_shows_the_markers_around_it() {
    assert_eq!(show("a **|b|** c", false), "a {**}b{**} c");
    assert_eq!(show("|a **b|** c", false), "a b c");
}

#[test]
fn a_long_address_waits_for_the_caret() {
    let link = "[words|](https://example.com/a/long/one) end";
    assert_eq!(show(link, false), "{[}words{|](…)} end");
    let link = "[words](https://exa|mple.com/a/long/one) end";
    assert_eq!(
        show(link, false),
        "{[}words{](https://exa|mple.com/a/long/one)} end"
    );
    assert_eq!(show("[words](https://a.b) end|", false), "words end|");
}

#[test]
fn block_markers_are_never_text() {
    assert_eq!(show("## Title|", false), "h2 Title|");
    assert_eq!(show("- one\n- tw|o", false), "• one\n• tw|o");
    assert_eq!(show("- [ ] ta|sk", false), "• ta|sk");
    assert_eq!(show("> quo|te\n> more", false), "> quo|te more");
}

#[test]
fn a_line_without_text_is_already_what_it_will_be() {
    assert_eq!(show("## |", false), "h2 |");
    assert_eq!(show("- |", false), "• |");
    assert_eq!(show("text\n- |", false), "text\n• |");
    assert_eq!(show("- one\n  - |", false), "• one\n  • |");
    assert_eq!(show("one\n\n|\n\ntwo", false), "one\n|\ntwo");
    assert_eq!(show("> one\n>\n> |", false), "> one\n> |");
    assert_eq!(show("|", false), "|");
    assert_eq!(
        show("****|", false),
        "****|",
        "after the markers, not between"
    );
    assert_eq!(show("**|**", false), "{**|**}");
}

#[test]
fn punctuation_stays_text_until_something_follows() {
    assert_eq!(show("text\n-|", true), "text/-|");
    assert_eq!(show("text\n--|", true), "text/--|");
    assert_eq!(show("-|", false), "-|");
    assert_eq!(show("#|", false), "#|");
    assert_eq!(show("1.|", false), "1.|");
    assert_eq!(show("text\n\n---|", false), "text\n---|");
    assert_eq!(show_after("text\n\n---|", false, false), "text\nrule");
}

#[test]
fn a_typed_line_break_is_shown_as_one() {
    assert_eq!(show("one\n|", true), "one/|");
    assert_eq!(show("one\ntwo|", true), "one/two|");
    assert_eq!(show("one\ntwo|", false), "one two|");
    assert_eq!(show("one\n|\ntwo", true), "one/|/two");
    assert_eq!(show("- one\n  |", true), "• one/|");
    assert_eq!(show("one\\\ntwo|", false), "one/two|");
    assert_eq!(show("one\\|\ntwo", false), "one{\\|}/two");
    assert_eq!(show("one  \n|", false), "one/|");
}

#[test]
fn spaces_are_kept_while_they_are_typed() {
    assert_eq!(show("one |", false), "one |");
    assert_eq!(show("one  |", false), "one  |");
    assert_eq!(show("one  two|", false), "one  two|");
    assert_eq!(show("- one |", false), "• one |");
    assert_eq!(show("one | \ntwo", false), "one | /two");
}

#[test]
fn what_the_page_replaces_is_edited_as_written() {
    assert_eq!(show("a &amp;| b", false), "a &amp;| b");
    assert_eq!(show("a &amp; b|", false), "a & b|");
    assert_eq!(show("a \\*| b", false), "a *| b");
    assert_eq!(show("a |\\* b", false), "a {|\\}* b");
    assert_eq!(show("a <!-- c| --> b", false), "a {<!-- c| --> }b");
}

#[test]
fn an_underline_that_makes_a_heading_shows_with_the_caret() {
    assert_eq!(show_after("Title|\n---", false, false), "h2 Title|");
    assert_eq!(show_after("Title\n-|--", false, false), "h2 Title/{-|--}");
}

#[test]
fn blank_lines_at_the_end_of_code_are_drawn() {
    assert_eq!(show("```rust\na\n|\n```", false), "code of 2");
    assert_eq!(show("```rust\n|\n```", false), "code of 1");
}

/// The placeholder must leave no trace: every offset on the page has to be one
/// of the real source.
#[test]
fn the_page_around_a_caret_has_the_offsets_of_the_source() {
    let source =
        "# A\n\n- one\n- \n\n> q\n\n| a | b |\n| - | - |\n| c | d |\n\n```rs\nx\n\n```\n\nend\n";
    let document = MarkdownDocument::from_str(Path::new("notes.md"), source);
    let mut checked = 0;
    for caret in 0..=source.len() {
        let page = document.page_at(document.caret_stop(caret), true);
        fn check(nodes: &[Node], source: &str, checked: &mut usize) {
            for node in nodes {
                assert!(source.get(node.source.clone()).is_some(), "{node:?}");
                match &node.kind {
                    NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => {
                        for inline in &flow.inlines {
                            if let Inline::Text(text) = inline {
                                assert!(!text.text.contains('\u{200b}'));
                                let written = source[text.source.clone()].replace('\n', " ");
                                assert_eq!(text.text, written);
                                *checked += 1;
                            }
                        }
                    }
                    NodeKind::Code(code) => {
                        for line in &code.lines {
                            assert_eq!(line.text, source[line.source.clone()]);
                            let tokens: usize = line.tokens.iter().map(|(length, _)| length).sum();
                            assert_eq!(tokens, line.text.len());
                        }
                    }
                    NodeKind::List { items, .. } => {
                        for item in items {
                            check(&item.children, source, checked);
                        }
                    }
                    NodeKind::Quote { children, .. } => check(children, source, checked),
                    NodeKind::Table(table) => {
                        for cell in table.rows.iter().flat_map(|row| &row.cells) {
                            check(&cell.children, source, checked);
                        }
                    }
                    _ => {}
                }
            }
        }
        check(&page, source, &mut checked);
    }
    assert!(checked > source.len());
}
