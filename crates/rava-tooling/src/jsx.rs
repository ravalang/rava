use rava_format::markup::html::{self, Attribute, Node};
use std::ops::Range;

fn node_range(node: &Node) -> Option<Range<usize>> {
    match node {
        Node::Element { range, .. } => Some(range.clone()),
        Node::Hole(hole) => Some(hole.range.clone()),
        Node::Text(_) => None,
    }
}

fn structural(nodes: &[Node]) -> Vec<&Node> {
    nodes
        .iter()
        .filter(|node| node_range(node).is_some())
        .collect()
}

fn layout_gap(value: &str) -> bool {
    value.trim().is_empty() && value.contains(['\n', '\r'])
}

fn gaps_are_layout(source: &str, start: usize, end: usize, nodes: &[&Node]) -> bool {
    let mut at = start;
    for node in nodes {
        let range = node_range(node).expect("structural node has a range");
        let gap = &source[at..range.start];
        if !gap.is_empty() && !layout_gap(gap) {
            return false;
        }
        at = range.end;
    }
    let gap = &source[at..end];
    gap.is_empty() || layout_gap(gap)
}

fn opening_end(source: &str, start: usize, end: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut at = start;
    let mut quote = None;
    while at < end {
        let byte = bytes[at];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else if matches!(byte, b'"' | b'\'') {
            quote = Some(byte);
        } else if byte == b'>' {
            return Some(at + 1);
        }
        at += 1;
    }
    None
}

#[derive(Clone, Copy)]
struct Bounds {
    open_end: usize,
    close_start: usize,
    self_closing: bool,
}

fn bounds(source: &str, range: &Range<usize>, name: &str) -> Option<Bounds> {
    let open_end = opening_end(source, range.start, range.end)?;
    let opening = &source[range.start..open_end];
    let self_closing = opening.trim_end().ends_with("/>") || html::void(name);
    let close_start = if self_closing {
        open_end
    } else {
        let offset = source[open_end..range.end].rfind("</")?;
        open_end + offset
    };
    Some(Bounds {
        open_end,
        close_start,
        self_closing,
    })
}

fn raw_attribute<'a>(source: &'a str, attribute: &Attribute) -> &'a str {
    source[attribute.range.clone()].trim()
}

fn flat_open_tag(source: &str, name: &str, attributes: &[Attribute], self_closing: bool) -> String {
    if name.is_empty() {
        return "<>".into();
    }
    let mut out = String::new();
    out.push('<');
    out.push_str(name);
    for attribute in attributes {
        out.push(' ');
        out.push_str(raw_attribute(source, attribute));
    }
    out.push_str(if self_closing { "/>" } else { ">" });
    out
}

fn close_tag(name: &str) -> String {
    if name.is_empty() {
        "</>".into()
    } else {
        format!("</{name}>")
    }
}

fn inline_region(source: &str, start: usize, end: usize, nodes: &[Node]) -> Option<String> {
    let structural = structural(nodes);
    let mut out = String::new();
    let mut at = start;
    for node in structural {
        let range = node_range(node)?;
        let gap = &source[at..range.start];
        if !layout_gap(gap) {
            out.push_str(gap);
        }
        out.push_str(&inline_node(source, node)?);
        at = range.end;
    }
    let gap = &source[at..end];
    if !layout_gap(gap) {
        out.push_str(gap);
    }
    Some(out)
}

fn inline_node(source: &str, node: &Node) -> Option<String> {
    match node {
        Node::Hole(hole) => Some(source[hole.range.clone()].to_owned()),
        Node::Text(_) => None,
        Node::Element {
            name,
            attributes,
            children,
            range,
            ..
        } => {
            if name == "pre" {
                return Some(source[range.clone()].to_owned());
            }
            let bounds = bounds(source, range, name)?;
            let mut out = flat_open_tag(source, name, attributes, bounds.self_closing);
            if !bounds.self_closing {
                out.push_str(&inline_region(
                    source,
                    bounds.open_end,
                    bounds.close_start,
                    children,
                )?);
                out.push_str(&close_tag(name));
            }
            Some(out)
        }
    }
}

fn node_multiline(source: &str, node: &Node, depth: usize, width: usize) -> bool {
    let Node::Element {
        name,
        children,
        range,
        ..
    } = node
    else {
        return false;
    };
    if name == "pre" {
        return false;
    }
    let Some(bounds) = bounds(source, range, name) else {
        return false;
    };
    if bounds.self_closing {
        return false;
    }
    let structural = structural(children);
    if structural.is_empty()
        || !gaps_are_layout(source, bounds.open_end, bounds.close_start, &structural)
    {
        return false;
    }
    structural.len() > 1
        || structural
            .iter()
            .any(|child| matches!(child, Node::Element { .. }))
        || inline_node(source, node).is_some_and(|value| depth * 2 + value.chars().count() > width)
}

/// Writes a literal body whose lines the caller indents by `indent` columns.
struct Layout<'a> {
    source: &'a str,
    width: usize,
    indent: usize,
    out: String,
    content_break: bool,
}

impl Layout<'_> {
    fn line(&self) -> &str {
        self.out
            .rsplit_once('\n')
            .map_or(self.out.as_str(), |(_, line)| line)
    }

    fn content(&mut self, text: &str) {
        self.content_break |= text.contains(['\n', '\r']);
        self.out.push_str(text);
    }

    /// An opening tag fits when its single-line form, measured alone at the
    /// indentation of the line where it begins, stays within the width.
    fn open_tag(&mut self, name: &str, attributes: &[Attribute], self_closing: bool) {
        let flat = flat_open_tag(self.source, name, attributes, self_closing);
        self.content_break |= flat.contains(['\n', '\r']);
        let line = self.line();
        let indentation = self.indent + line.chars().take_while(|ch| *ch == ' ').count();
        if attributes.is_empty() || indentation + flat.chars().count() <= self.width {
            self.out.push_str(&flat);
            return;
        }
        let tag = " ".repeat(line.chars().count());
        self.out.push('<');
        self.out.push_str(name);
        for attribute in attributes {
            self.out.push('\n');
            self.out.push_str(&tag);
            self.out.push_str("  ");
            self.out.push_str(raw_attribute(self.source, attribute));
        }
        self.out.push('\n');
        self.out.push_str(&tag);
        self.out.push_str(if self_closing { "/>" } else { ">" });
    }

    fn inline_node(&mut self, node: &Node) -> Option<()> {
        let source = self.source;
        match node {
            Node::Hole(hole) => self.content(&source[hole.range.clone()]),
            Node::Text(_) => return None,
            Node::Element {
                name,
                attributes,
                children,
                range,
                ..
            } => {
                if name == "pre" {
                    self.content(&source[range.clone()]);
                    return Some(());
                }
                let bounds = bounds(source, range, name)?;
                self.open_tag(name, attributes, bounds.self_closing);
                if !bounds.self_closing {
                    self.inline_region(bounds.open_end, bounds.close_start, children)?;
                    self.out.push_str(&close_tag(name));
                }
            }
        }
        Some(())
    }

    fn inline_region(&mut self, start: usize, end: usize, nodes: &[Node]) -> Option<()> {
        let source = self.source;
        let mut at = start;
        for node in structural(nodes) {
            let range = node_range(node)?;
            let gap = &source[at..range.start];
            if !layout_gap(gap) {
                self.content(gap);
            }
            self.inline_node(node)?;
            at = range.end;
        }
        let gap = &source[at..end];
        if !layout_gap(gap) {
            self.content(gap);
        }
        Some(())
    }

    fn node(&mut self, node: &Node, depth: usize) -> Option<()> {
        let source = self.source;
        let Node::Element {
            name,
            attributes,
            children,
            range,
            ..
        } = node
        else {
            return self.inline_node(node);
        };
        if !node_multiline(source, node, depth, self.width) {
            return self.inline_node(node);
        }
        let bounds = bounds(source, range, name)?;
        self.open_tag(name, attributes, bounds.self_closing);
        for child in structural(children) {
            self.out.push('\n');
            self.out.push_str(&"  ".repeat(depth + 1));
            self.node(child, depth + 1)?;
        }
        self.out.push('\n');
        self.out.push_str(&"  ".repeat(depth));
        self.out.push_str(&close_tag(name));
        Some(())
    }
}

/// Lays out a `jsx` literal body for the multiline form, whose body lines the
/// caller indents by `indent` columns. `None` keeps the literal's source bytes.
pub(crate) fn multiline_body(source: &str, width: usize, indent: usize) -> Option<String> {
    let nodes = html::parse(source, true, true, None).ok()?;
    let structural = structural(&nodes);
    if structural.is_empty() || !gaps_are_layout(source, 0, source.len(), &structural) {
        return None;
    }

    let mut layout = Layout {
        source,
        width,
        indent,
        out: String::new(),
        content_break: false,
    };
    for (index, node) in structural.iter().enumerate() {
        if index > 0 {
            layout.out.push('\n');
        }
        layout.node(node, 0)?;
    }
    // The caller indents every body line, which would change content that spans lines.
    if layout.content_break {
        return None;
    }
    // Several top-level nodes, multiline children and broken opening tags all
    // produce more than one line.
    let needs_multiline = layout.out.contains('\n')
        || inline_region(source, 0, source.len(), &nodes)
            .is_some_and(|value| value.chars().count() > width);
    needs_multiline.then_some(layout.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Body lines of a literal returned from a function body sit at column 4.
    const BODY: usize = 4;

    /// Reads a body back the way the formatter publishes it and lays it out again.
    fn relayout(body: &str, indent: usize) -> Option<String> {
        let mut literal = String::from("\n");
        for line in body.lines() {
            literal.push_str(&" ".repeat(indent));
            literal.push_str(line);
            literal.push('\n');
        }
        literal.push_str(&" ".repeat(indent.saturating_sub(2)));
        multiline_body(&literal, 100, indent)
    }

    fn assert_layout(source: &str, indent: usize, expected: &str) {
        let body = multiline_body(source, 100, indent).expect("multiline literal");
        assert_eq!(body, expected);
        assert_eq!(relayout(&body, indent).as_deref(), Some(expected));
        assert!(
            body.lines()
                .all(|line| indent + line.chars().count() <= 100)
        );
    }

    #[test]
    fn nested_component_becomes_multiline() {
        let source = r#"<article><Report title="Review">${top}${body}</Report></article>"#;
        assert_eq!(
            multiline_body(source, 100, 0).unwrap(),
            "<article>\n  <Report title=\"Review\">\n    ${top}\n    ${body}\n  </Report>\n</article>"
        );
    }

    #[test]
    fn short_leaf_stays_inline() {
        assert!(multiline_body("<h2>${title}</h2>", 100, BODY).is_none());
        assert!(multiline_body("<p>Ready for review.</p>", 100, BODY).is_none());
    }

    #[test]
    fn meaningful_same_line_space_prevents_structural_reflow() {
        assert!(multiline_body("<span>A</span> <span>B</span>", 100, BODY).is_none());
    }

    #[test]
    fn pre_is_opaque() {
        assert!(multiline_body("<pre>\n  x\n</pre>", 100, BODY).is_none());
    }

    #[test]
    fn wide_element_breaks_attributes_before_its_multiline_children() {
        assert_layout(
            concat!(
                r#"<section class="summary-panel" id="quarterly-review-summary" "#,
                r#"data-owner="finance" aria-label="Quarterly review">"#,
                r#"<h2>${title}</h2>${body}</section>"#,
            ),
            BODY,
            concat!(
                "<section\n",
                "  class=\"summary-panel\"\n",
                "  id=\"quarterly-review-summary\"\n",
                "  data-owner=\"finance\"\n",
                "  aria-label=\"Quarterly review\"\n",
                ">\n",
                "  <h2>${title}</h2>\n",
                "  ${body}\n",
                "</section>",
            ),
        );
    }

    #[test]
    fn wide_element_keeps_its_text_directly_after_the_closing_bracket() {
        let source = concat!(
            r#"<a href="${destination}" class="primary" "#,
            r#"title="Open the quarterly report in a new view" data-track="report-open">"#,
            "Open report</a>",
        );
        let expected = concat!(
            "<a\n",
            "  href=\"${destination}\"\n",
            "  class=\"primary\"\n",
            "  title=\"Open the quarterly report in a new view\"\n",
            "  data-track=\"report-open\"\n",
            ">Open report</a>",
        );
        assert_layout(source, BODY, expected);

        let text = |value: &str| {
            let nodes = html::parse(value, true, true, None).unwrap();
            let Some(Node::Element { children, .. }) = nodes.first() else {
                panic!("element");
            };
            children.clone()
        };
        assert_eq!(text(source), text(expected));
        assert_eq!(text(expected), vec![Node::Text("Open report".into())]);
    }

    #[test]
    fn wide_self_closing_tag_ends_with_its_own_line() {
        assert_layout(
            concat!(
                r#"<img src="${cover}" alt="Cover of the quarterly revenue review" "#,
                r#"width="640" height="480" loading="lazy"/>"#,
            ),
            BODY,
            concat!(
                "<img\n",
                "  src=\"${cover}\"\n",
                "  alt=\"Cover of the quarterly revenue review\"\n",
                "  width=\"640\"\n",
                "  height=\"480\"\n",
                "  loading=\"lazy\"\n",
                "/>",
            ),
        );
    }

    #[test]
    fn wide_component_tag_breaks_inside_its_parent() {
        assert_layout(
            concat!(
                r#"<article><Report title="Quarterly revenue review" "#,
                r#"subtitle="Prepared for the finance committee" owner="${owner}">"#,
                r#"${top}${body}</Report><Avatar person="${owner}"/></article>"#,
            ),
            BODY,
            concat!(
                "<article>\n",
                "  <Report\n",
                "    title=\"Quarterly revenue review\"\n",
                "    subtitle=\"Prepared for the finance committee\"\n",
                "    owner=\"${owner}\"\n",
                "  >\n",
                "    ${top}\n",
                "    ${body}\n",
                "  </Report>\n",
                "  <Avatar person=\"${owner}\"/>\n",
                "</article>",
            ),
        );
    }

    #[test]
    fn opening_tag_at_the_width_stays_inline_and_one_column_over_breaks() {
        // `<div class="` and `">` take 14 columns around the attribute value.
        let at_width = "x".repeat(100 - BODY - 14);
        assert_layout(
            &format!(r#"<div class="{at_width}"><p>Ready</p></div>"#),
            BODY,
            &format!("<div class=\"{at_width}\">\n  <p>Ready</p>\n</div>"),
        );

        let over = "x".repeat(100 - BODY - 14 + 1);
        assert_layout(
            &format!(r#"<div class="{over}"><p>Ready</p></div>"#),
            BODY,
            &format!("<div\n  class=\"{over}\"\n>\n  <p>Ready</p>\n</div>"),
        );

        // One level deeper, the same tag measures two more columns.
        let nested = "x".repeat(100 - BODY - 2 - 14);
        assert_layout(
            &format!(r#"<section><div class="{nested}"><p>Ready</p></div></section>"#),
            BODY,
            &format!(
                "<section>\n  <div class=\"{nested}\">\n    <p>Ready</p>\n  </div>\n</section>"
            ),
        );
        assert_layout(
            &format!(r#"<section><div class="{nested}x"><p>Ready</p></div></section>"#),
            BODY,
            &format!(
                "<section>\n  <div\n    class=\"{nested}x\"\n  >\n    <p>Ready</p>\n  </div>\n</section>"
            ),
        );
    }

    #[test]
    fn literal_indentation_counts_towards_the_width() {
        let value = "x".repeat(100 - BODY - 14);
        let source = format!(r#"<div class="{value}"><p>Ready</p></div>"#);
        assert!(
            multiline_body(&source, 100, BODY)
                .unwrap()
                .starts_with("<div class")
        );
        assert!(
            multiline_body(&source, 100, BODY + 2)
                .unwrap()
                .starts_with("<div\n  class")
        );
    }

    #[test]
    fn wide_tag_alone_moves_a_single_leaf_into_the_multiline_form() {
        let source = r#"<a href="${destination}" class="primary" title="Open the quarterly revenue report" data-track="report-open">Open</a>"#;
        let body = multiline_body(source, 100, BODY).unwrap();
        assert!(body.starts_with("<a\n  href=\"${destination}\"\n"));
        assert!(body.ends_with("\n>Open</a>"));

        let short = r#"<a href="${destination}" class="primary">Open</a>"#;
        assert!(multiline_body(short, 100, BODY).is_none());
    }

    #[test]
    fn tag_after_text_aligns_attributes_with_its_own_bracket() {
        let source = concat!(
            r#"<p>Read <a href="${destination}" class="primary" "#,
            r#"title="Open the quarterly revenue report" data-track="report-open">the report</a> today.</p>"#,
        );
        assert_layout(
            source,
            BODY,
            concat!(
                "<p>Read <a\n",
                "          href=\"${destination}\"\n",
                "          class=\"primary\"\n",
                "          title=\"Open the quarterly revenue report\"\n",
                "          data-track=\"report-open\"\n",
                "        >the report</a> today.</p>",
            ),
        );
    }

    #[test]
    fn content_spanning_lines_keeps_the_literal_source() {
        let wide = concat!(
            r#"<a href="${destination}" class="primary" "#,
            r#"title="Open the quarterly revenue report" data-track="report-open">"#,
        );
        assert!(multiline_body(&format!("{wide}Open\nreport</a>"), 100, BODY).is_none());
        assert!(
            multiline_body(
                "<section title=\"Quarterly\nreview\"><p>Ready</p><p>Later</p></section>",
                100,
                BODY
            )
            .is_none()
        );
        assert!(
            multiline_body(
                &format!("<section>{wide}Open</a><pre>\n  kept\n</pre></section>"),
                100,
                BODY
            )
            .is_none()
        );
    }
}
