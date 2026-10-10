//! Standalone types, as native declarations write them (Design 61 section 2).
use rava_source::{SourceLimit, SourceStore};
use rava_syntax::{Type, parse_type};

fn parse(text: &str) -> Result<Type, rava_source::Diagnostic> {
    let source = SourceStore::default()
        .add("type", text.as_bytes(), SourceLimit::default())
        .unwrap();
    parse_type(&source)
}

#[test]
fn complete_types_parse_with_their_original_ranges() {
    let Type::Named(int) = parse("Int").unwrap() else {
        panic!("a named type");
    };
    assert_eq!((int.name.as_str(), int.span.range()), ("Int", 0..3));
    let Type::Applied(outcome) = parse("Outcome of Reading because ReadingIssue").unwrap() else {
        panic!("an applied type");
    };
    assert_eq!(outcome.name, "Outcome");
    assert_eq!(outcome.arguments.len(), 2);
    let Type::Function(function) =
        parse("Function(value of Int) ret (Outcome of Int because ReadingIssue) requires []")
            .unwrap()
    else {
        panic!("a function type");
    };
    assert_eq!(function.parameters[0].0, "value");
    let Type::Applied(list) = parse("  List of Witness.Reading").unwrap() else {
        panic!("a list");
    };
    assert_eq!(
        list.span.range().start,
        2,
        "spans are offsets in the given text"
    );
}

#[test]
fn trailing_text_and_empty_text_are_refused() {
    let error = parse("Int Int").unwrap_err();
    assert_eq!(error.code, "E_PARSE");
    assert_eq!(error.labels[0].span.range(), 4..7);
    assert!(parse("").is_err());
    assert!(parse("def main() ret Int = 1").is_err());
}
