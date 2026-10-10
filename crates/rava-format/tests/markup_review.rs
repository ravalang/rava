//! Small regression inputs from the independent M06-02 format review.
use rava_format::markup::{self, html, markdown};

#[test]
fn html_character_references_apply_mapping_before_control_validation() {
    let nodes = html::parse("<p>&#128;</p>", false, false, None).unwrap();
    assert_eq!(html::render(&nodes).unwrap(), "<p>€</p>");
}
#[test]
fn html_numeric_carriage_return_survives_render_parse() {
    let nodes = html::parse("<p>&#13;</p>", false, false, None).unwrap();
    let encoded = html::render(&nodes).unwrap();
    assert_eq!(encoded, "<p>&#13;</p>");
    let again = html::parse(&encoded, false, false, None).unwrap();
    assert_eq!(html::data(&nodes).unwrap(), html::data(&again).unwrap());
}
#[test]
fn attribute_escaped_dollars_remain_literal_and_decoded_dollars_are_data() {
    for (body, want) in [
        (
            "<p title=\"$${missing}\">x</p>",
            "<p title=\"${missing}\">x</p>",
        ),
        ("<p title=\"&#36;&#36;\">x</p>", "<p title=\"$$\">x</p>"),
    ] {
        let nodes = html::parse(body, true, false, None).unwrap();
        assert_eq!(html::render(&nodes).unwrap(), want);
    }
}
#[test]
fn invalid_utf8_percent_sequences_do_not_become_application_paths() {
    for path in [
        "/reports/%ff",
        "/reports/%c0%ae",
        "/reports/%e0%80%af",
        "/reports/%ed%a0%80",
    ] {
        assert!(
            markup::url(path, Some("/reports/"), 4096).is_err(),
            "{path}"
        );
    }
    assert!(markup::url("/reports/%C3%A7", Some("/reports/"), 4096).is_ok());
}
#[test]
fn template_hole_names_use_the_ordinary_identifier_contract() {
    for input in ["${Value}", "${é}", "${_é}"] {
        assert!(markup::hole(input, 0).is_err(), "{input}");
    }
    for input in ["${value}", "${_value1}"] {
        assert!(markup::hole(input, 0).is_ok(), "{input}");
    }
}
#[test]
fn malformed_template_positions_are_checked_without_slicing_panics() {
    for (input, at) in [("é", 1), ("", 0), ("${x}", 999), ("x", 0)] {
        let result = std::panic::catch_unwind(|| markup::hole(input, at));
        assert!(result.is_ok(), "input={input:?} at={at}");
        assert!(result.unwrap().is_err());
    }
}
#[test]
fn marker_entity_spelling_does_not_create_or_reject_a_template_hole() {
    let source = "&#xE000;rava0z0&#xE001; ${value}";
    let parts = markdown::template(source).unwrap();
    assert_eq!(
        parts
            .iter()
            .filter(|p| matches!(p, markdown::Part::Hole(..)))
            .count(),
        1
    );
}

#[test]
fn markdown_failure_after_a_hole_uses_original_source_offsets() {
    let source = "Hello ${name}\n\n<script>x</script>";
    let error = markdown::template(source).unwrap_err();
    assert_eq!(error.range.start, source.find("<script>").unwrap());
    assert!(error.range.end <= source.len());
}
