//! Print the page a Markdown file renders to, as a normalized outline.
//!
//! `scripts/markdown-parity.py` prints the same outline for the HTML GitHub
//! renders, so a plain text diff shows where the two disagree.

use bromine_core::{
    AlertKind, Alignment, Flow, Inline, InlineStyle, Length, MarkdownDocument, Marker, Node,
    NodeKind, Script,
};

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: markdown_outline <file.md>");
    let document = MarkdownDocument::load(path.as_ref()).expect("the file loads");
    let mut out = String::new();
    nodes(document.page(), 0, &mut out);
    print!("{out}");
}

fn line(out: &mut String, depth: usize, text: &str) {
    out.push_str(&"  ".repeat(depth));
    out.push_str(text.trim_end());
    out.push('\n');
}

fn nodes(list: &[Node], depth: usize, out: &mut String) {
    for node in list {
        match &node.kind {
            NodeKind::Paragraph(content) => line(out, depth, &format!("P{}", flow(content))),
            NodeKind::Heading { level, content } => {
                line(out, depth, &format!("H{level}{}", flow(content)));
            }
            NodeKind::HeadingGroup { level, children } => {
                for child in children {
                    match &child.kind {
                        NodeKind::Paragraph(content) => {
                            line(out, depth, &format!("H{level}{}", flow(content)));
                        }
                        _ => nodes(std::slice::from_ref(child), depth, out),
                    }
                }
            }
            NodeKind::Code(code) => {
                line(out, depth, "CODE");
                for code_line in &code.lines {
                    line(out, depth + 1, &format!("|{}", code_line.text));
                }
            }
            NodeKind::List { items, .. } => {
                line(out, depth, "LIST");
                for item in items {
                    let marker = match &item.marker {
                        Marker::Bullet(level) => format!("bullet{}", (*level).min(2)),
                        Marker::Number(number) => number.clone(),
                        Marker::Task(checked) => format!("task {checked}"),
                    };
                    line(out, depth + 1, &format!("ITEM {marker}"));
                    nodes(&item.children, depth + 2, out);
                }
            }
            NodeKind::Quote { alert, children } => {
                let kind = match alert {
                    None => "QUOTE",
                    Some(AlertKind::Note) => "ALERT note",
                    Some(AlertKind::Tip) => "ALERT tip",
                    Some(AlertKind::Important) => "ALERT important",
                    Some(AlertKind::Warning) => "ALERT warning",
                    Some(AlertKind::Caution) => "ALERT caution",
                };
                line(out, depth, kind);
                nodes(children, depth + 1, out);
            }
            NodeKind::Table(table) => {
                line(out, depth, &format!("TABLE{}", align(table.alignment)));
                for row in &table.rows {
                    line(out, depth + 1, "ROW");
                    for cell in &row.cells {
                        let kind = if cell.header { "TH" } else { "TD" };
                        line(
                            out,
                            depth + 2,
                            &format!("{kind} {}x{}", cell.column_span, cell.row_span),
                        );
                        nodes(&cell.children, depth + 3, out);
                    }
                }
            }
            NodeKind::Rule => line(out, depth, "RULE"),
            NodeKind::Details {
                open,
                summary,
                children,
                ..
            } => {
                line(out, depth, &format!("DETAILS {open}"));
                line(out, depth + 1, "SUMMARY");
                nodes(summary, depth + 2, out);
                nodes(children, depth + 1, out);
            }
            NodeKind::Indent(children) => {
                line(out, depth, "INDENT");
                nodes(children, depth + 1, out);
            }
            NodeKind::Footnotes(children) => {
                line(out, depth, "FOOTNOTES");
                nodes(children, depth + 1, out);
            }
        }
    }
}

fn align(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::None | Alignment::Left => "",
        Alignment::Center => "[center]",
        Alignment::Right => "[right]",
    }
}

fn length(length: Option<Length>) -> String {
    match length {
        None => "auto".into(),
        Some(Length::Pixels(pixels)) => format!("{pixels}"),
        Some(Length::Fraction(fraction)) => format!("{:.0}%", fraction * 100.0),
    }
}

fn flow(flow: &Flow) -> String {
    let mut out = format!("{} ", align(flow.alignment));
    let mut style = String::new();
    for inline in &flow.inlines {
        let next = match inline {
            Inline::Break => {
                out.push('\u{23ce}');
                continue;
            }
            Inline::Text(text) => describe(&text.style),
            Inline::Image(image) => describe(&InlineStyle {
                link: image.link.clone(),
                ..InlineStyle::default()
            }),
        };
        if next != style {
            out.push_str(&format!("{{{next}}}"));
            style = next;
        }
        match inline {
            Inline::Text(text) => out.push_str(&text.text),
            Inline::Image(image) => {
                let float = match image.float {
                    Alignment::Left => " left",
                    Alignment::Right => " right",
                    _ => "",
                };
                out.push_str(&format!(
                    "<image \"{}\" {}x{}{float}>",
                    image
                        .alt
                        .replace('\\', "\\\\")
                        .replace('"', "\\\"")
                        .replace('\n', "\\n"),
                    length(image.width),
                    length(image.height),
                ));
            }
            Inline::Break => {}
        }
    }
    out
}

fn describe(style: &InlineStyle) -> String {
    let mut parts = Vec::new();
    for (set, name) in [
        (style.bold, "b"),
        (style.italic, "i"),
        (style.code, "code"),
        (style.keyboard, "kbd"),
        (style.strikethrough, "del"),
        (style.underline, "ins"),
        (style.highlighted, "mark"),
        (style.script == Script::Super, "sup"),
        (style.script == Script::Sub, "sub"),
    ] {
        if set {
            parts.push(name.to_string());
        }
    }
    if let Some(link) = &style.link {
        // GitHub rewrites relative links and re-encodes the rest, so only
        // absolute destinations are comparable, and only loosely.
        let absolute = link.contains("://") || link.starts_with("mailto:");
        parts.push(if absolute {
            format!("link={}", link.trim_end_matches('/'))
        } else {
            "link".into()
        });
    }
    parts.join(",")
}
