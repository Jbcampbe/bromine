//! What GitHub draws, as tests.
//!
//! Each expectation here was checked against GitHub's own renderer; see
//! `scripts/markdown-parity.py` for running whole READMEs through both.

use std::path::Path;

use super::*;

fn parse(source: &str) -> MarkdownDocument {
    MarkdownDocument::from_str(Path::new("repo/README.md"), source)
}

/// The page as one line per block, short enough to compare in a test.
fn outline(source: &str) -> String {
    let document = parse(source);
    let mut out = Vec::new();
    describe(document.page(), 0, &mut out);
    out.join("\n")
}

fn describe(nodes: &[Node], depth: usize, out: &mut Vec<String>) {
    let indent = "  ".repeat(depth);
    for node in nodes {
        match &node.kind {
            NodeKind::Paragraph(flow) => out.push(format!("{indent}p {}", inline(flow))),
            NodeKind::Heading { level, content } => {
                out.push(format!("{indent}h{level} {}", inline(content)));
            }
            NodeKind::HeadingGroup { level, children } => {
                out.push(format!("{indent}h{level}"));
                describe(children, depth + 1, out);
            }
            NodeKind::Code(code) => {
                let lines: Vec<&str> = code.lines.iter().map(|line| line.text.as_str()).collect();
                out.push(format!("{indent}code {}", lines.join("|")));
            }
            NodeKind::List { items, .. } => {
                for item in items {
                    let marker = match &item.marker {
                        Marker::Bullet(_) => "-".to_string(),
                        Marker::Number(number) => number.clone(),
                        Marker::Task(true) => "[x]".to_string(),
                        Marker::Task(false) => "[ ]".to_string(),
                    };
                    out.push(format!("{indent}{marker}"));
                    describe(&item.children, depth + 1, out);
                }
            }
            NodeKind::Quote { alert, children } => {
                out.push(match alert {
                    Some(kind) => format!("{indent}alert {kind:?}"),
                    None => format!("{indent}quote"),
                });
                describe(children, depth + 1, out);
            }
            NodeKind::Table(table) => {
                out.push(format!("{indent}table"));
                for row in &table.rows {
                    let cells: Vec<String> = row
                        .cells
                        .iter()
                        .map(|cell| {
                            let mut inner = Vec::new();
                            describe(&cell.children, 0, &mut inner);
                            inner.join("; ")
                        })
                        .collect();
                    out.push(format!("{indent}  | {}", cells.join(" | ")));
                }
            }
            NodeKind::Rule => out.push(format!("{indent}hr")),
            NodeKind::Details {
                open,
                summary,
                children,
                ..
            } => {
                out.push(format!("{indent}details open={open}"));
                describe(summary, depth + 1, out);
                out.push(format!("{indent}  --"));
                describe(children, depth + 1, out);
            }
            NodeKind::Indent(children) => {
                out.push(format!("{indent}indent"));
                describe(children, depth + 1, out);
            }
            NodeKind::Footnotes(children) => {
                out.push(format!("{indent}footnotes"));
                describe(children, depth + 1, out);
            }
        }
    }
}

fn inline(flow: &Flow) -> String {
    let mut out = String::new();
    for inline in &flow.inlines {
        match inline {
            Inline::Break => out.push('/'),
            Inline::Image(image) => {
                out.push_str(&format!("![{}]({})", image.alt, image.destination));
            }
            Inline::Text(text) => match &text.style.link {
                Some(link) => out.push_str(&format!("[{}]({link})", text.text)),
                None => out.push_str(&text.text),
            },
        }
    }
    out
}

fn first_flow(document: &MarkdownDocument) -> &Flow {
    match &document.page()[0].kind {
        NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => flow,
        other => panic!("expected text, found {other:?}"),
    }
}

#[test]
fn a_soft_line_break_is_a_space_and_a_hard_one_is_a_break() {
    assert_eq!(outline("one\ntwo\n"), "p one two");
    assert_eq!(outline("one  \ntwo\\\nthree\n"), "p one/two/three");
    assert_eq!(
        outline("one\n<br>\n<br>\n"),
        "p one//",
        "the second one leaves a blank line"
    );
}

#[test]
fn badges_on_neighbouring_lines_are_one_paragraph() {
    assert_eq!(
        outline("[![a](a.svg)](https://a.test)\n[![b](b.svg)](https://b.test)\n"),
        "p ![a](a.svg) ![b](b.svg)"
    );
}

#[test]
fn an_html_block_can_wrap_markdown() {
    assert_eq!(
        outline("<div align=\"center\">\n\n# Title\n\n**bold** text\n\n</div>\n\nafter\n"),
        "h1 Title\np bold text\np after"
    );
    let document = parse("<div align=\"center\">\n\n# Title\n\n</div>\n");
    assert_eq!(first_flow(&document).alignment, Alignment::Center);
}

#[test]
fn a_paragraph_nobody_closed_ends_at_the_next_block() {
    assert_eq!(
        outline("<p align=\"center\">one\n<h2>two</h2>\nthree\n"),
        "p one\nh2 two\np three"
    );
}

#[test]
fn an_empty_heading_is_kept_as_the_divider_it_draws() {
    assert_eq!(outline("one\n\n<h1></h1>\n\ntwo\n"), "p one\nh1 \np two");
    assert_eq!(outline("#\n"), "h1 ");
}

#[test]
fn an_html_heading_can_hold_paragraphs() {
    let source = "<h1>\n  <img src=\"a.png\">\n\n  [Docs](b) | [Chat](c)\n</h1>\n";
    assert_eq!(
        outline(source),
        "h1\n  p ![](a.png)\n  p [Docs](b) | [Chat](c)"
    );
}

#[test]
fn details_hold_their_summary_and_body() {
    assert_eq!(
        outline("<details>\n<summary>More</summary>\n\n- item\n\n</details>\n"),
        "details open=false\n  p More\n  --\n  -\n    p item"
    );
    assert!(outline("<details open><summary>S</summary>x</details>").contains("open=true"));
}

#[test]
fn alerts_are_only_recognised_at_the_top_level() {
    assert_eq!(
        outline("> [!WARNING]\n> Careful\n"),
        "alert Warning\n  p Careful"
    );
    assert_eq!(
        outline("- > [!NOTE]\n  > inner\n"),
        "-\n  quote\n    p [!NOTE] inner"
    );
}

#[test]
fn task_items_carry_a_box() {
    assert_eq!(
        outline("- [x] done\n- [ ] open\n- plain\n"),
        "[x]\n  p done\n[ ]\n  p open\n-\n  p plain"
    );
}

#[test]
fn an_ordered_list_keeps_its_start() {
    assert_eq!(
        outline("3. three\n4. four\n"),
        "3.\n  p three\n4.\n  p four"
    );
}

#[test]
fn bare_addresses_become_links() {
    assert_eq!(
        outline("See https://a.test/x. Or www.b.test\n"),
        "p See [https://a.test/x](https://a.test/x). Or [www.b.test](http://www.b.test)"
    );
    assert_eq!(
        outline("Mail <me@a.test>\n"),
        "p Mail [me@a.test](mailto:me@a.test)"
    );
    assert_eq!(outline("`https://a.test`\n"), "p https://a.test");
}

#[test]
fn a_github_issue_address_is_shortened() {
    assert_eq!(
        outline("https://github.com/o/r/pull/12\n"),
        "p [o/r#12](https://github.com/o/r/pull/12)"
    );
}

#[test]
fn unsafe_links_lose_their_target() {
    assert_eq!(outline("[x](javascript:alert)\n"), "p x");
    assert_eq!(outline("<a href=\"data:text/html,x\">y</a>\n"), "p y");
    assert_eq!(outline("[z](docs/z.md)\n"), "p [z](docs/z.md)");
}

#[test]
fn emoji_names_are_drawn_where_github_draws_them() {
    assert_eq!(outline(":rocket: go\n"), "p \u{1f680} go");
    assert_eq!(outline("a:rocket: b\n"), "p a:rocket: b");
    assert_eq!(outline("`:rocket:`\n"), "p :rocket:");
    assert_eq!(outline(":not_an_emoji:\n"), "p :not_an_emoji:");
}

#[test]
fn entities_are_decoded_in_html_and_markdown() {
    assert_eq!(outline("a &amp; b &copy;\n"), "p a & b \u{a9}");
    assert_eq!(outline("<p>a &amp; b</p>\n"), "p a & b");
}

#[test]
fn a_script_is_shown_as_text_and_a_comment_is_not_shown() {
    assert!(outline("<script>alert(1)</script>\n").contains("<script>"));
    assert_eq!(outline("a <!-- hidden --> b\n"), "p a b");
    assert_eq!(outline("<!-- hidden -->\n\ntext\n"), "p text");
}

#[test]
fn html_tables_keep_their_cells_and_spans() {
    assert_eq!(
        outline("<table><tr><td>a<td>b<tr><td colspan=2>c</table>\n"),
        "table\n  | p a | p b\n  | p c"
    );
    let document =
        parse("<table><tr><td rowspan=2>a</td><td>b</td></tr><tr><td>c</td></tr></table>");
    let NodeKind::Table(table) = &document.page()[0].kind else {
        panic!("expected a table");
    };
    assert_eq!(table.columns, 2);
    assert_eq!(
        table.rows[1].cells[0].column, 1,
        "the row span pushes the cell over"
    );
}

#[test]
fn markdown_table_cells_are_formatted() {
    assert_eq!(
        outline("| a | b |\n| --- | :-: |\n| [x](https://x.test) | `y` |\n"),
        "table\n  | p a | p b\n  | p [x](https://x.test) | p y"
    );
}

#[test]
fn a_footnote_is_numbered_and_collected_at_the_end() {
    let page = outline("Text[^n]\n\n[^n]: The note\n\nMore\n");
    assert!(page.starts_with("p Text"), "{page}");
    assert!(page.contains("footnotes"), "{page}");
    assert!(
        page.find("More").unwrap() < page.find("The note").unwrap(),
        "{page}"
    );
    assert_eq!(
        outline("Text[^gone]\n"),
        "p Text[^gone]",
        "an undefined reference"
    );
}

#[test]
fn the_dark_variant_of_a_picture_is_chosen() {
    let source = "<picture>\n\
        <source media=\"(prefers-color-scheme: dark)\" srcset=\"dark.png\">\n\
        <source media=\"(prefers-color-scheme: light)\" srcset=\"light.png\">\n\
        <img alt=\"Logo\" src=\"light.png\">\n</picture>\n";
    assert_eq!(outline(source), "p ![Logo](dark.png)");
}

#[test]
fn image_sizes_and_floats_are_read() {
    let document = parse("<img src=\"a.png\" width=\"50%\" align=\"right\">text\n");
    let Inline::Image(image) = &first_flow(&document).inlines[0] else {
        panic!("expected an image");
    };
    assert_eq!(image.width, Some(Length::Fraction(0.5)));
    assert_eq!(image.float, Alignment::Right);
}

#[test]
fn an_image_is_placed_by_either_attribute() {
    let place = |attributes: &str| {
        let document = parse(&format!("<img src=\"a.png\" {attributes}>\n"));
        match &first_flow(&document).inlines[0] {
            Inline::Image(image) => image.place,
            other => panic!("expected an image, found {other:?}"),
        }
    };
    assert_eq!(place(""), ImagePlace::Baseline);
    assert_eq!(place("align=\"middle\""), ImagePlace::Centered);
    assert_eq!(place("align=\"top\""), ImagePlace::Top);
    assert_eq!(place("valign=\"middle\""), ImagePlace::Middle);
    assert_eq!(place("valign=\"center\""), ImagePlace::Baseline);
}

#[test]
fn a_table_follows_the_alignment_around_it() {
    let source = "<div align=\"center\">\n\n| a |\n| - |\n| b |\n\n</div>\n";
    let document = parse(source);
    let table = document.page().iter().find_map(|node| match &node.kind {
        NodeKind::Table(table) => Some(table),
        _ => None,
    });
    assert_eq!(table.map(|table| table.alignment), Some(Alignment::Center));
}

#[test]
fn code_lines_map_to_their_source() {
    let source = "- item\n\n  ```rust\n  let a = 1;\n\n  // b\n  ```\n";
    let document = parse(source);
    let NodeKind::List { items, .. } = &document.page()[0].kind else {
        panic!("expected a list");
    };
    let NodeKind::Code(code) = &items[0].children[1].kind else {
        panic!("expected code, found {:?}", items[0].children);
    };
    assert_eq!(code.language, "rust");
    for line in &code.lines {
        assert_eq!(&source[line.source.clone()], line.text);
        let covered: usize = line.tokens.iter().map(|(length, _)| length).sum();
        assert_eq!(covered, line.text.len());
    }
}

#[test]
fn code_that_does_not_match_its_source_only_claims_a_position() {
    let document = parse("<pre>a &lt; b\nplain</pre>\n");
    let NodeKind::Code(code) = &document.page()[0].kind else {
        panic!("expected code");
    };
    assert_eq!(code.lines[0].text, "a < b");
    assert!(code.lines[0].source.is_empty());
    assert_eq!(&document.source()[code.lines[1].source.clone()], "plain");
}

#[test]
fn an_edit_is_rendered_again() {
    let mut document = parse("one\n");
    document.replace(3..3, " **two**", 3, 11, crate::EditKind::Other);
    assert_eq!(inline(first_flow(&document)), "one two");
}

/// The line lookup is an index over the rows, and has to give the answer
/// counting would.
#[test]
fn a_line_is_found_for_every_offset() {
    for source in ["", "\n", "a", "a\n\nb \u{1f680}\n", "x\n```\n\u{e9}\n```"] {
        let document = parse(source);
        for offset in 0..=source.len() {
            assert_eq!(
                document.line_of(offset),
                document.text().line_of(offset),
                "offset {offset} in {source:?}"
            );
        }
    }
}

fn flows<'a>(nodes: &'a [Node], out: &mut Vec<&'a Flow>) {
    for node in nodes {
        match &node.kind {
            NodeKind::Paragraph(flow) | NodeKind::Heading { content: flow, .. } => out.push(flow),
            NodeKind::List { items, .. } => {
                items.iter().for_each(|item| flows(&item.children, out));
            }
            NodeKind::Table(table) => {
                let cells = table.rows.iter().flat_map(|row| &row.cells);
                cells.for_each(|cell| flows(&cell.children, out));
            }
            NodeKind::Details {
                summary, children, ..
            } => {
                flows(summary, out);
                flows(children, out);
            }
            NodeKind::Quote { children, .. }
            | NodeKind::Indent(children)
            | NodeKind::HeadingGroup { children, .. }
            | NodeKind::Footnotes(children) => flows(children, out),
            NodeKind::Code(_) | NodeKind::Rule => {}
        }
    }
}

/// A click becomes a caret through these ranges. A range off by a byte puts
/// the caret in the wrong place, or inside a character, which panics.
#[test]
fn text_maps_to_the_source_it_came_from() {
    for fixture in ["notes.md", "html.md"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .join(fixture);
        let document = MarkdownDocument::load(&path).expect("the fixture loads");
        let source = document.source();
        let mut found = Vec::new();
        flows(document.page(), &mut found);
        assert!(!found.is_empty());
        for inline in found.iter().flat_map(|flow| &flow.inlines) {
            let Inline::Text(text) = inline else { continue };
            let slice = source
                .get(text.source.clone())
                .expect("a range on character boundaries");
            if text.text.len() == slice.len() && !slice.contains('\n') {
                assert_eq!(text.text, slice, "in {fixture}");
            }
        }
    }
}

/// While someone types, every half-finished state of the document is parsed.
#[test]
fn every_prefix_of_a_document_renders() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/html.md");
    let source = std::fs::read_to_string(path).expect("the fixture reads");
    let boundaries = source.char_indices().map(|(index, _)| index);
    for end in boundaries.step_by(7) {
        let document = parse(&source[..end]);
        for node in document.page().iter() {
            assert!(source.get(node.source.clone()).is_some());
        }
    }
}
