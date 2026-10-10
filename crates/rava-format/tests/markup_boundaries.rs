//! Independent format boundary probes for the fixed M06-02 contract.
use rava_format::{
    Value,
    markup::{self as m, html, markdown},
};

#[test]
fn grant_namespaces_and_https_authorities_use_the_same_character_policy() {
    for bad in [
        "/reports\\bad/",
        "/reports bad/",
        "/reports\n/",
        "/reports\t/",
        "/reports\0/",
    ] {
        assert!(
            m::namespace(bad).is_err(),
            "invalid namespace accepted: {bad:?}"
        );
    }
    for bad in [
        "https:///example.com/",
        "https:///@example.com/",
        "https://user@example.com/",
        "https://example.com/%0a",
    ] {
        assert!(
            m::url(bad, None, 4096).is_err(),
            "invalid authority accepted: {bad:?}"
        );
    }
    assert!(m::namespace("/reports/").is_ok());
    assert!(
        m::url(
            "/reports/report-42?mode=read#summary",
            Some("/reports/"),
            4096
        )
        .is_ok()
    );
}

#[test]
fn html_decodes_syntax_once_and_escapes_literal_text_once() {
    let source = "<p>&amp;lt;script&amp;gt; &#36;{missing} &NotEqualTilde;</p>";
    let nodes = html::parse(source, false, false, None).unwrap();
    let encoded = html::render(&nodes).unwrap();
    assert_eq!(encoded, "<p>&amp;lt;script&amp;gt; ${missing} ≂̸</p>");
    let second = html::parse(&encoded, false, false, None).unwrap();
    assert_eq!(html::render(&second).unwrap(), encoded);
}

#[test]
fn unsafe_url_entities_are_rejected_after_decoding() {
    for source in [
        "<a href=\"java&#x73;cript:alert(1)\">x</a>",
        "<a href=\"&#47;&#47;example.com\">x</a>",
        "<a href=\"https://example.com/%0a\">x</a>",
    ] {
        assert!(html::parse(source, false, false, None).is_err(), "{source}");
    }
}

#[test]
fn html_rejects_nested_items_that_browser_tree_construction_repairs() {
    assert!(
        html::parse(
            "<ul><li><div><li>second</li></div></li></ul>",
            false,
            false,
            None
        )
        .is_err()
    );
    assert!(
        html::parse(
            "<ul><li>first<ul><li>nested</li></ul></li></ul>",
            false,
            false,
            None
        )
        .is_ok()
    );
}

#[test]
fn markdown_adaptation_reports_original_bytes_after_interpolation() {
    for prefix in ["${value}\n\n", "$$ ${value}\r\n\r\n", "é ${value}\n\n"] {
        let source = format!("{prefix}<script>bad</script>\n");
        let error = markdown::template(&source).unwrap_err();
        assert_eq!(error.range.start, prefix.len(), "{source:?}");
        assert!(source.is_char_boundary(error.range.end));
    }
}

#[test]
fn decoded_marker_looking_content_remains_literal_text() {
    let source = "&#57344;rava0z0&#57345; ${value}\n";
    assert!(markdown::template(source).is_ok());
}

#[test]
fn private_markdown_events_enforce_structural_context() {
    let s = |v: &str| Value::String(v.to_owned());
    let record = |op: &str| Value::Array(vec![s(op)]);
    let end = |op: &str| Value::Array(vec![s("end"), s(op)]);
    for events in [
        vec![record("item"), end("item")],
        vec![
            record("emphasis"),
            record("paragraph"),
            end("paragraph"),
            end("emphasis"),
        ],
        vec![
            record("paragraph"),
            record("blockquote"),
            end("blockquote"),
            end("paragraph"),
        ],
    ] {
        assert!(markdown::validate(&Value::Array(events)).is_err());
    }
}

#[test]
fn exact_logical_html_node_count() {
    let source = "<br>".repeat(rava_format::MAX_NODES);
    assert!(html::parse(&source, false, false, None).is_ok());
    assert_eq!(
        html::parse(&(source + "<br>"), false, false, None)
            .unwrap_err()
            .issue,
        rava_format::markup::Issue::Limit
    );
}
