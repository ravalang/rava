use rava_format::{Evidence, JsonSyntax};

#[test]
fn syntax_expectations_and_decoded_duplicate_origins_are_retained() {
    let e = rava_format::parse("{\"a\" 1}", false).unwrap_err();
    assert!(matches!(
        e.evidence,
        Evidence::JsonSyntax {
            problem: JsonSyntax::ObjectColon,
            found: Some('1')
        }
    ));
    let e = rava_format::parse(r#"{"a":1,"\u0061":2}"#, false).unwrap_err();
    assert!(
        matches!(e.evidence, Evidence::DuplicateKey { key, previous: Some(range) } if key == "a" && range == (1..4))
    );
}

#[test]
fn allocation_and_profile_limits_keep_their_known_measurements() {
    let e = rava_format::parse_bounded("[1]", false, 300).unwrap_err();
    assert!(
        matches!(e.evidence, Evidence::Budget { resource: "parser storage bytes", maximum: Some(300), observed: Some(n) } if n > 300)
    );
    let e = rava_format::parse("1e4097", false).unwrap_err();
    assert!(matches!(
        e.evidence,
        Evidence::Budget {
            resource: "exponent magnitude",
            maximum: Some(4096),
            observed: Some(4097)
        }
    ));
    let text = " ".repeat(rava_format::MAX_INPUT + 1);
    let e = rava_format::parse(&text, false).unwrap_err();
    assert!(
        matches!(e.evidence, Evidence::Budget { resource: "input bytes", maximum: Some(max), observed: Some(n) } if max == rava_format::MAX_INPUT && n == text.len())
    );
}

#[test]
fn markup_preserves_entities_in_original_bytes_and_dollar_decoding_order() {
    use rava_format::markup::{Evidence as M, html};
    for newline in ["\n", "\r\n", "\r"] {
        for source in [
            format!("<p>é$${{literal}}{newline}&unknown;</p>"),
            format!("<p title=\"é$${{literal}}{newline}&unknown;\"/>"),
        ] {
            let e = html::parse(&source, true, false, None).unwrap_err();
            assert_eq!(&source[e.range], "&unknown;");
            assert!(matches!(e.evidence, M::Syntax { .. }));
        }
    }
    let source = "<p>$${name} &#36;{name}</p>";
    let nodes = html::parse(source, true, false, None).unwrap();
    assert_eq!(html::render(&nodes).unwrap(), "<p>${name} ${name}</p>");
    let source = "<p title=\"$${name} &#36;{name}\"/>";
    let nodes = html::parse(source, true, false, None).unwrap();
    assert_eq!(
        html::render(&nodes).unwrap(),
        "<p title=\"${name} ${name}\"></p>"
    );
}

#[test]
fn markup_delimiters_and_duplicates_keep_both_locations() {
    use rava_format::markup::{Evidence as M, html};
    let source = "<section><p>text</section>";
    let e = html::parse(source, true, false, None).unwrap_err();
    assert_eq!(&source[e.range], "</section>");
    assert!(
        matches!(e.evidence, M::ClosingTag { expected: Some(expected), opener: Some(at), .. } if expected == "p" && &source[at.clone()] == "<p")
    );
    let source = "<p>text";
    let e = html::parse(source, true, false, None).unwrap_err();
    assert_eq!(e.range, source.len()..source.len());
    let source = "<p CLASS=\"x\" class=\"y\"/>";
    let e = html::parse(source, true, false, None).unwrap_err();
    assert_eq!(&source[e.range], "class");
    assert!(
        matches!(e.evidence, M::DuplicateAttribute { name, previous } if name == "class" && &source[previous.clone()] == "CLASS")
    );
}

#[test]
fn markup_profiles_report_the_actual_rejected_relationship() {
    use rava_format::markup::{Evidence as M, html, markdown};
    let e = html::parse("<ul><p>text</p></ul>", false, false, None).unwrap_err();
    assert!(
        matches!(e.evidence, M::Profile { context, allowed, .. } if context == "children of <ul>" && allowed == ["<li>"])
    );
    let e = html::parse("<p onclick=\"x\"/>", false, false, None).unwrap_err();
    assert!(
        matches!(e.evidence, M::Profile { construct, context, allowed } if construct == "onclick" && context == "attribute of <p>" && allowed.contains(&"title".into()))
    );
    let e = markdown::template("<p>raw</p>").unwrap_err();
    assert!(matches!(e.evidence, M::Profile { construct, .. } if construct == "raw HTML"));
    let e = markdown::template("[label](${target})").unwrap_err();
    assert!(matches!(e.evidence, M::Profile { context, .. } if context.contains("link")));
}

#[test]
fn url_evidence_distinguishes_the_rule_and_preserves_length_measurements() {
    use rava_format::markup::{self as m, Evidence as M, UrlProblem as P};
    for (value, prefix, problem) in [
        ("http://example.test/", None, P::HttpsRequired),
        ("https://user:secret@example.test/", None, P::Credentials),
        ("/assets/a", None, P::NamespaceRequired),
        ("/other/a", Some("/assets/"), P::OutsideNamespace),
        ("/assets/../a", Some("/assets/"), P::DotSegment),
        ("/assets/%2fa", Some("/assets/"), P::EncodedSeparator),
        ("/assets/%zz", Some("/assets/"), P::PercentEscape),
        ("/assets/%ff", Some("/assets/"), P::Encoding),
    ] {
        let e = m::url(value, prefix, 4096).unwrap_err();
        assert!(
            matches!(e.evidence, M::Url { problem: p, .. } if p == problem),
            "{e:?}"
        );
    }
    let e = m::url("https://example.test/", None, 10).unwrap_err();
    assert!(matches!(
        e.evidence,
        M::Url {
            problem: P::Length,
            maximum: Some(10),
            observed: Some(21),
            ..
        }
    ));
    let source = "<a href=\"https://example.test/%zz\">x</a>";
    let e = m::html::parse(source, false, false, None).unwrap_err();
    assert_eq!(&source[e.range], "https://example.test/%zz");
}

#[test]
fn markup_limits_retain_measured_input_and_output_demand() {
    use rava_format::markup::{self as m, Evidence as M};
    let e =
        m::html::parse(&"x".repeat(rava_format::MAX_INPUT + 1), false, false, None).unwrap_err();
    assert!(
        matches!(e.evidence, M::Budget { resource: "input bytes", maximum: Some(m), observed: Some(n) } if m == rava_format::MAX_INPUT && n == m+1)
    );
    let mut out = "x".repeat(rava_format::MAX_OUTPUT);
    let e = m::append(&mut out, "é").unwrap_err();
    assert!(
        matches!(e.evidence, M::Budget { resource: "output bytes", maximum: Some(m), observed: Some(n) } if m == rava_format::MAX_OUTPUT && n == m+2)
    );
}
