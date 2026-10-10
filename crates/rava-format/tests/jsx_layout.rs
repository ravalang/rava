use rava_format::markup::html::{self, Node};

fn text_nodes(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push(text.clone()),
            Node::Element { children, .. } => text_nodes(children, out),
            Node::Hole(_) => {}
        }
    }
}

#[test]
fn jsx_layout_newlines_are_not_ui_text() {
    let inline = html::parse(
        r#"<article><Report title="Review">${top}${body}</Report></article>"#,
        true,
        true,
        None,
    )
    .unwrap();
    let multiline = html::parse(
        "<article>\n  <Report title=\"Review\">\n    ${top}\n    ${body}\n  </Report>\n</article>",
        true,
        true,
        None,
    )
    .unwrap();
    // Source ranges differ; semantic tree shape is compared below.
    fn shape(nodes: &[Node], out: &mut String) {
        for node in nodes {
            match node {
                Node::Text(text) => {
                    out.push_str("T:");
                    out.push_str(text);
                    out.push('|');
                }
                Node::Hole(hole) => {
                    out.push_str("H:");
                    out.push_str(&hole.name);
                    out.push('|');
                }
                Node::Element {
                    name,
                    attributes,
                    children,
                    ..
                } => {
                    out.push_str("E:");
                    out.push_str(name);
                    out.push('[');
                    for attribute in attributes {
                        out.push_str(&attribute.name);
                        out.push('|');
                    }
                    out.push(']');
                    shape(children, out);
                    out.push_str("/E|");
                }
            }
        }
    }
    let mut a = String::new();
    let mut b = String::new();
    shape(&inline, &mut a);
    shape(&multiline, &mut b);
    assert_eq!(a, b);
}

#[test]
fn jsx_same_line_whitespace_remains_text() {
    let nodes = html::parse(
        "<section><span>A</span> <span>B</span></section>",
        true,
        true,
        None,
    )
    .unwrap();
    let mut text = vec![];
    text_nodes(&nodes, &mut text);
    assert!(text.iter().any(|value| value == " "));
}

#[test]
fn jsx_pre_whitespace_remains_text() {
    let nodes = html::parse("<pre>\n  x\n</pre>", true, true, None).unwrap();
    let mut text = vec![];
    text_nodes(&nodes, &mut text);
    assert_eq!(text, vec!["  x\n"]);
}

#[test]
fn html_layout_whitespace_keeps_existing_semantics() {
    let nodes = html::parse("<article>\n  <p>x</p>\n</article>", true, false, None).unwrap();
    let mut text = vec![];
    text_nodes(&nodes, &mut text);
    assert!(text.iter().any(|value| value.contains('\n')));
}
