//! Independent syntax and source-envelope qualification for the complete core.
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use rava_syntax::{Kind, parse, parse_recovering};
use std::sync::Arc;

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(
            "functional-source.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap()
}

#[test]
fn canonical_functional_sources_parse_with_original_bytes() {
    for text in [
        include_str!("../../../docs/spec/v0.1/examples/05-higher-order-search.rava"),
        include_str!("../../../docs/spec/v0.1/examples/06-recursive-tree.rava"),
        include_str!("../../../docs/spec/v0.1/examples/09-iteration-controls.rava"),
        include_str!("../../../docs/spec/v0.1/examples/13-closure-subject.rava"),
        include_str!("../../../docs/spec/v0.1/examples/02-outcome-pipeline.rava"),
    ] {
        for newline in ["\n", "\r\n", "\r"] {
            let text = text.replace('\n', newline);
            let snapshot = source(&text);
            let parsed = parse(&snapshot).unwrap();
            let rebuilt: String = parsed
                .tokens
                .iter()
                .filter(|t| !t.span.range().is_empty())
                .map(|t| snapshot.slice(t.span).unwrap())
                .collect();
            assert_eq!(rebuilt, text);
        }
    }
}

#[test]
fn functional_type_forms_remain_distinct_from_function_effects() {
    let text = "type Box with any Item has\n  value of Item\nalias Callback to Function(value of Int) ret (Option of Int) requires [Console]\ndef choose with any Item(value of Item, using callback of Function(value of Item) ret (Item) requires []) ret Item where Item supports equality =\n  return call callback(value: value)\ndef main() ret Int =\n  let callback be function(value of Int) ret Int =\n    return value\n  return call choose(value: 42, using: callback)\n";
    let parsed = parse(&source(text)).unwrap();
    assert_eq!(parsed.functions.len(), 2);
    assert_eq!(parsed.records.len(), 1);
}

#[test]
fn nested_source_types_receive_bounded_errors() {
    let mut option = "Int".to_owned();
    let mut function = "Int".to_owned();
    let mut pair = "Int".to_owned();
    for _ in 0..200 {
        option = format!("Option of ({option})");
        function = format!("Function(value of Int) ret ({function}) requires []");
        pair = format!("Pair of Int and ({pair})");
    }
    for ty in [option, function, pair] {
        let text = format!("def inspect(value of {ty}) ret Unit =\n  return ()\n");
        let result = parse(&source(&text));
        assert!(result.is_err());
        assert!(result.unwrap_err().iter().any(|d| d.code == "E_LIMIT"));
    }
}

#[test]
fn many_generic_parameters_are_bounded_before_allocation_growth() {
    let generics = (0..33)
        .map(|i| format!("Item{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let text =
        format!("def identity with any {generics}(value of Item0) ret Item0 =\n  return value\n");
    assert!(
        parse(&source(&text))
            .unwrap_err()
            .iter()
            .any(|d| d.code == "E_LIMIT")
    );
}

#[test]
fn repeated_postfix_propagation_is_rejected_at_the_second_operator() {
    let text = "def main() ret Outcome of Int because String =\n  let value as Outcome of Int because String be perfect with 42\n  return perfect with value??\n";
    let snapshot = source(text);
    let diagnostics = parse(&snapshot).unwrap_err();
    assert!(diagnostics.iter().any(|d| d.code == "E_PARSE"));
}

#[test]
fn recovering_parser_reaches_declarations_after_bad_functional_syntax() {
    let text = "def invalid(value of Option Int) ret Int =\n  return 0\nalias NumberAlias to Int\ndef main() ret Int =\n  return 42\n";
    let parsed = parse_recovering(&source(text));
    assert!(!parsed.diagnostics.is_empty());
    assert!(parsed.module.functions.iter().any(|f| f.name == "main"));
    assert!(parsed.module.tokens.iter().any(|t| t.kind == Kind::Eof));
}

#[test]
fn nested_lambdas_and_container_values_obey_the_shared_depth_limit() {
    for shape in 0..3 {
        let mut value = "42".to_owned();
        for _ in 0..160 {
            value = match shape {
                0 => format!("[({value})]"),
                1 => format!("(0, ({value}))"),
                _ => format!("present with ({value})"),
            };
        }
        let text = format!("def main() ret Int =\n  return {value}\n");
        let result = parse(&source(&text));
        assert!(result.is_err());
        assert!(result.unwrap_err().iter().any(|d| d.code == "E_LIMIT"));
    }
}
