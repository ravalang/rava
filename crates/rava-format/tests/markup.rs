#[path = "support/report.rs"]
mod report;
use rava_format::markup::{self as m, html, markdown};
#[test]
fn url_authorities() {
    for value in [
        "http://example.org",
        "//example.org",
        "https://u:p@example.org",
        "https://@example.org",
        "https://example.org/%xx",
        "https://example.org/\\x",
        " https://example.org",
    ] {
        assert!(m::url(value, None, 4096).is_err(), "{value}");
    }
    for path in ["/reports/x", "/reports/x?q=1#here"] {
        assert!(m::url(path, Some("/reports/"), 4096).is_ok());
    }
    for path in [
        "/reports-other/x",
        "/reports/../x",
        "/reports/%2e%2E/x",
        "/reports/a%2fb",
        "/reports/%252e/x",
        "//reports/x",
    ] {
        assert!(m::url(path, Some("/reports/"), 4096).is_err(), "{path}");
    }
}
#[test]
fn entities_and_attributes() {
    assert_eq!(
        html::render(
            &html::parse("<p>&NotEqualTilde;&euro;&#x1f600;</p>", false, false, None).unwrap()
        )
        .unwrap(),
        "<p>≂̸€😀</p>"
    );
    for source in [
        "<script>x</script>",
        "<p style='x'>x</p>",
        "<a href='java&#x73;cript:bad'>x</a>",
        "<p><div>x</div></p>",
        "<table><tr><td>x</td></tr></table>",
        "<p id='a' ID='b'>x</p>",
    ] {
        assert!(html::parse(source, false, false, None).is_err(), "{source}");
    }
}
#[test]
fn markdown_roundtrips_literals() {
    for text in [
        "[attack](javascript:bad)",
        "*strong* &lt;x&gt;",
        "# header\n\n- list",
        "`code`",
        "   spaces  ",
    ] {
        let value = m::a(vec![
            m::a(vec![m::s("paragraph")]),
            m::a(vec![m::s("text"), m::s(text)]),
            m::a(vec![m::s("end"), m::s("paragraph")]),
        ]);
        let rendered = markdown::render(&value).unwrap();
        let parsed = markdown::parse(&rendered).unwrap();
        let flatten = |v| html::render(&markdown::to_html(v, None).unwrap()).unwrap();
        assert_eq!(flatten(&value), flatten(&parsed), "{text:?}: {rendered:?}");
    }
}
#[test]
fn commonmark_corpus_policy_and_roundtrip() {
    let examples: serde_json::Value =
        serde_json::from_str(include_str!("commonmark-0.31.2.json")).unwrap();
    let mut accepted = 0;
    let mut raw = 0;
    let mut failures = vec![];
    for e in examples.as_array().unwrap() {
        let source = e["markdown"].as_str().unwrap();
        match markdown::parse(source) {
            Ok(doc) => {
                accepted += 1;
                let check = (|| -> Result<(), String> {
                    let rendered = markdown::render(&doc).map_err(|x| format!("render {x:?}"))?;
                    let again = markdown::parse(&rendered)
                        .map_err(|x| format!("parse {x:?}; {rendered:?}"))?;
                    let html = |v| {
                        markdown::to_html(v, None)
                            .and_then(|n| html::render(&n))
                            .map_err(|x| x.issue)
                    };
                    if html(&doc) != html(&again) {
                        return Err(format!(
                            "before {:?} after {:?}; {rendered:?}",
                            html(&doc),
                            html(&again)
                        ));
                    }
                    Ok(())
                })();
                if let Err(error) = check {
                    failures.push(serde_json::json!({"example":e["example"],"source":source,"expected":e["html"],"error":error}));
                }
            }
            Err(e) => {
                assert_eq!(e.issue, m::Issue::UnsupportedContent);
                raw += 1;
            }
        }
    }
    report::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/qualification/m06-markup/roundtrip-failures.json"
        ),
        &serde_json::to_vec_pretty(&failures).unwrap(),
    )
    .unwrap();
    assert!(
        failures.is_empty(),
        "{} roundtrip failures: {failures:#?}",
        failures.len()
    );
    assert_eq!(accepted + raw, 652);
    println!("CommonMark corpus: {accepted} accepted, {raw} raw HTML rejections");
}

fn semantic_html(nodes: Vec<html::Node>, container: &str) -> rava_format::Value {
    let mut nodes = html::from_data(&html::data(&nodes).unwrap()).unwrap();
    fn clean(nodes: &mut Vec<html::Node>, container: &str) {
        if matches!(container, "" | "ul" | "ol" | "blockquote") || container=="li" && nodes.iter().any(|n|matches!(n,html::Node::Element{name,..} if matches!(name.as_str(),"p"|"pre"|"ul"|"ol"|"blockquote"|"hr"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6"))) {
            nodes.retain(|n| !matches!(n,html::Node::Text(t) if t.trim().is_empty()));
        }
        if container == "li" {
            for i in 0..nodes.len() {
                let before_block=nodes.get(i+1).is_some_and(|n|matches!(n,html::Node::Element{name,..} if matches!(name.as_str(),"ul"|"ol"|"p"|"pre"|"blockquote"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6")));
                let after_block = i > 0
                    && matches!(&nodes[i-1],html::Node::Element{name,..} if matches!(name.as_str(),"ul"|"ol"|"p"|"pre"|"blockquote"|"h1"|"h2"|"h3"|"h4"|"h5"|"h6"));
                if after_block
                    && let html::Node::Text(t) = &mut nodes[i]
                    && t.starts_with('\n')
                {
                    t.remove(0);
                }
                if before_block
                    && let html::Node::Text(t) = &mut nodes[i]
                    && t.ends_with('\n')
                {
                    t.pop();
                }
            }
        }
        for node in nodes {
            if let html::Node::Element { name, children, .. } = node {
                clean(children, name);
            }
        }
    }
    clean(&mut nodes, container);
    fn urls(nodes: &mut [html::Node]) {
        for node in nodes {
            if let html::Node::Element {
                attributes,
                children,
                ..
            } = node
            {
                for attr in attributes {
                    if let html::AttributeValue::Url(u) = &mut attr.value {
                        u.text = u.text.replace("%5B", "[").replace("%5D", "]");
                    }
                }
                urls(children);
            }
        }
    }
    urls(&mut nodes);
    html::data(&nodes).unwrap()
}
#[test]
fn commonmark_official_expected_html() {
    let examples: serde_json::Value =
        serde_json::from_str(include_str!("commonmark-0.31.2.json")).unwrap();
    let mut rows = vec![];
    for e in examples.as_array().unwrap() {
        let result = markdown::parse(e["markdown"].as_str().unwrap())
            .and_then(|v| markdown::to_html(&v, None));
        let classification = match result {
            Ok(nodes) => {
                let expected = html::parse(e["html"].as_str().unwrap(), false, false, None)
                    .unwrap_or_else(|err| {
                        panic!("official example {} HTML rejected: {err:?}", e["example"])
                    });
                assert_eq!(
                    semantic_html(nodes, ""),
                    semantic_html(expected, ""),
                    "official CommonMark example {}",
                    e["example"]
                );
                "matched"
            }
            Err(err) => match err.issue {
                m::Issue::UnsafeUrl => "unsafe_url",
                m::Issue::UnsupportedContent => "unsupported_content",
                other => panic!("example {} unexpected {other:?}", e["example"]),
            },
        };
        rows.push(serde_json::json!({"example":e["example"],"section":e["section"],"classification":classification}));
    }
    assert_eq!(rows.len(), 652);
    let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/qualification/m06-markup/commonmark-results.json");
    report::write(target, &serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
    for class in ["matched", "unsafe_url", "unsupported_content"] {
        println!(
            "CommonMark {class}: {}",
            rows.iter().filter(|r| r["classification"] == class).count()
        );
    }
}

#[test]
fn golden_comparator_retains_inline_whitespace() {
    let parse = |s| semantic_html(html::parse(s, false, false, None).unwrap(), "");
    assert_ne!(
        parse("<li><em>a</em> <em>b</em></li>"),
        parse("<li><em>a</em><em>b</em></li>")
    );
    assert_ne!(
        parse("<li>A paragraph\nwith two lines.</li>"),
        parse("<li>A paragraphwith two lines.</li>")
    );
}
#[test]
fn code_eof_and_pre_initial_line() {
    for source in [
        "    code\n    &more",
        "    code\n    &more\n",
        "```\ncode\n&more",
    ] {
        assert_eq!(
            html::render(&markdown::to_html(&markdown::parse(source).unwrap(), None).unwrap())
                .unwrap(),
            "<pre><code>code\n&amp;more\n</code></pre>"
        );
    }
    let nodes = vec![html::Node::Element {
        name: "pre".into(),
        attributes: vec![],
        children: vec![html::Node::Text("\nhello".into())],
        range: 0..0,
        closing: None,
    }];
    assert_eq!(
        html::data(&nodes).unwrap(),
        html::data(&html::parse(&html::render(&nodes).unwrap(), false, false, None).unwrap())
            .unwrap()
    );
}

#[test]
fn empty_insertions_and_unicode_text_have_commonmark_normal_forms() {
    for tag in ["emphasis", "strong"] {
        let value = m::a(vec![
            m::a(vec![m::s("paragraph")]),
            m::a(vec![m::s(tag)]),
            m::a(vec![m::s("text"), m::s("")]),
            m::a(vec![m::s("end"), m::s(tag)]),
            m::a(vec![m::s("end"), m::s("paragraph")]),
        ]);
        assert_eq!(markdown::normalize(&value).unwrap(), m::a(vec![]));
    }
    for text in ["\u{80}", "\u{9f}", "\r", "😀"] {
        let value = m::a(vec![
            m::a(vec![m::s("paragraph")]),
            m::a(vec![m::s("text"), m::s(text)]),
            m::a(vec![m::s("end"), m::s("paragraph")]),
        ]);
        let value = markdown::normalize(&value).unwrap();
        assert_eq!(
            markdown::parse(&markdown::render(&value).unwrap()).unwrap(),
            value
        );
    }
}
