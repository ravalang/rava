//! Semantic JSX comparison shared by the formatter fuzz target.
pub fn jsx_shape(nodes: &[rava_format::markup::html::Node]) -> String {
    use rava_format::markup::html::{AttributeValue, Node};
    fn walk(nodes: &[Node], out: &mut String) {
        for node in nodes {
            match node {
                Node::Text(text) => {
                    out.push_str("T(");
                    out.push_str(text);
                    out.push(')');
                }
                Node::Hole(hole) => {
                    out.push_str("H(");
                    out.push_str(&hole.name);
                    out.push(')');
                }
                Node::Element {
                    name,
                    attributes,
                    children,
                    ..
                } => {
                    out.push_str("E(");
                    out.push_str(name);
                    for attribute in attributes {
                        out.push('|');
                        out.push_str(&attribute.name);
                        out.push('=');
                        match &attribute.value {
                            AttributeValue::Text(value) => {
                                out.push_str("T:");
                                out.push_str(value);
                            }
                            AttributeValue::Url(value) => {
                                out.push_str("U:");
                                out.push_str(&value.text);
                            }
                            AttributeValue::Hole(hole) => {
                                out.push_str("H:");
                                out.push_str(&hole.name);
                            }
                        }
                    }
                    out.push('[');
                    walk(children, out);
                    out.push_str("])");
                }
            }
        }
    }
    let mut out = String::new();
    walk(nodes, &mut out);
    out
}
