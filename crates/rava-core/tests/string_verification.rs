use rava_core::{resources::Pattern, strings::OPERATIONS};

#[test]
fn string_descriptors_accept_qualified_nominal_types() {
    for operation in OPERATIONS {
        for (_, argument) in operation.parameters {
            Pattern::try_parse(argument).unwrap();
        }
        Pattern::try_parse(operation.result).unwrap();
    }
    let parsed = Pattern::try_parse(
        "Outcome<Option<Rava.String.ScalarRange>,Rava.String.StringSearchIssue>",
    )
    .unwrap();
    assert_eq!(
        parsed.arguments[0].arguments[0].name,
        "Rava.String.ScalarRange"
    );
}

#[test]
fn qualified_descriptors_reject_missing_segments_and_invalid_delimiters() {
    for invalid in [
        "",
        "<Int>",
        ".String",
        "Rava.",
        "Rava..String",
        "Rava/String",
        "Option<Rava..String>",
        "Option<Rava.String",
        "Option<Rava.String>>",
    ] {
        assert!(Pattern::try_parse(invalid).is_err(), "{invalid}");
    }
}
