use rava_source::{SourceLimit, SourceStore};
use rava_syntax::{ExprKind, Kind, Statement, parse, parse_recovering};
fn source(s: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("record-source.rava", s.as_bytes(), SourceLimit::default())
        .unwrap()
}
#[test]
fn lossless_projection_and_record_tokens_keep_original_bytes() {
    let text = "type Boxed has\r\n  value of Int\r\n# ação 🙂\r\ndef read(boxed of Boxed) ret Int =\r\n  return boxed's value";
    let src = source(text);
    let module = parse(&src).unwrap();
    let rebuilt: String = module
        .tokens
        .iter()
        .filter(|t| !t.span.range().is_empty())
        .map(|t| src.slice(t.span).unwrap())
        .collect();
    assert_eq!(rebuilt, text);
    assert!(module.tokens.iter().any(|t| t.kind == Kind::Possessive));
}
#[test]
fn postfix_projection_binds_before_arithmetic() {
    let module = parse(&source(
        "def read(boxed of Boxed) ret Int =\n  return boxed.value + 1\n",
    ))
    .unwrap();
    let Statement::Return(expr) = &module.functions[0].statements[0] else {
        panic!()
    };
    let ExprKind::Binary(_, left, _) = &expr.kind else {
        panic!()
    };
    assert!(matches!(left.kind, ExprKind::Projection(_)));
}
#[test]
fn empty_malformed_and_duplicate_syntax_boundaries() {
    for text in [
        "type Boxed has\n",
        "type boxed has\n  value of Int\n",
        "def read() ret Int =\n  return Boxed { value: 1,, }\n",
        "def read() ret Int =\n  return Boxed { value: 1 }.\n",
        "def read(boxed of Boxed) ret Int =\n  return it's value\n",
    ] {
        assert!(parse(&source(text)).is_err(), "{text}");
    }
}
#[test]
fn declaration_recovery_reaches_records_and_functions() {
    let parsed = parse_recovering(&source(
        "type Broken has\n  value Int\ntype Boxed has\n  value of Int\ndef read(value of Int) ret Int =\n  return value\n",
    ));
    assert_eq!(parsed.diagnostics.len(), 1);
    assert_eq!(parsed.module.records.len(), 1);
    assert_eq!(parsed.module.functions.len(), 1);
}
#[test]
fn deeply_nested_records_and_projection_are_bounded() {
    let mut value = String::from("0");
    for _ in 0..200 {
        value = format!("Boxed {{ value: {value} }}");
    }
    let text = format!("def main() ret Int =\n  return {value}\n");
    assert_eq!(parse(&source(&text)).unwrap_err()[0].code, "E_LIMIT");
    let text = format!(
        "def main() ret Int =\n  return boxed{}\n",
        ".value".repeat(200)
    );
    assert_eq!(parse(&source(&text)).unwrap_err()[0].code, "E_LIMIT");
}
#[test]
fn record_field_and_name_limits_are_reported() {
    let fields = (0..129)
        .map(|i| format!("  {}field{i} of Int\n", if i == 0 { "" } else { "and " }))
        .collect::<String>();
    assert_eq!(
        parse(&source(&(String::from("type Many has\n") + &fields))).unwrap_err()[0].code,
        "E_LIMIT"
    );
    assert_eq!(
        parse(&source(&format!(
            "type {} has\n  value of Int\n",
            "A".repeat(257)
        )))
        .unwrap_err()[0]
            .code,
        "E_LIMIT"
    );
}

#[test]
fn field_joins_preserve_types_visibility_and_comparison_clauses() {
    let text = "type Contact with any T has\n  name of String\n  # The pair's and belongs to its type.\n  and pair of Pair of T and Bool\n  and private note of String\nclosed type Token has\n  value of Int\n  and version of Int\n  supports equality using function key\n";
    let module = parse(&source(text)).unwrap();
    assert_eq!(module.records[0].fields.len(), 3);
    assert!(module.records[0].fields[2].private_span.is_some());
    assert_eq!(module.records[1].fields.len(), 2);
    assert_eq!(module.comparisons.len(), 1);
}

#[test]
fn missing_and_has_an_exact_insertion_in_original_crlf_source() {
    let text = "# ação 🙂\r\ntype Contact has\r\n  name of String\r\n  # owner note\r\n  private note of String\r\n";
    let src = source(text);
    let errors = parse(&src).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].rule, Some("R013"));
    assert_eq!(errors[0].code, "E_PARSE");
    let proposal = &errors[0].explanation.as_ref().unwrap().proposals[0];
    let edit = &proposal.edits[0];
    let at = text.find("private note").unwrap();
    assert_eq!(edit.span.range(), at..at);
    assert_eq!(edit.replacement, "and ");
    let mut fixed = text.to_owned();
    fixed.replace_range(edit.span.range(), &edit.replacement);
    assert!(parse(&source(&fixed)).is_ok());
    assert!(
        rava_syntax::parse_for_formatting(&src)
            .diagnostics
            .is_empty()
    );
}

#[test]
fn first_field_join_has_a_removal_that_preserves_indentation() {
    let text = "type Contact has\n  and private note of String\n";
    let errors = parse(&source(text)).unwrap_err();
    let edit = &errors[0].explanation.as_ref().unwrap().proposals[0].edits[0];
    assert_eq!(&text[edit.span.range()], "and ");
    let mut fixed = text.to_owned();
    fixed.replace_range(edit.span.range(), &edit.replacement);
    assert_eq!(fixed, "type Contact has\n  private note of String\n");
    assert!(parse(&source(&fixed)).is_ok());
}

#[test]
fn nested_value_forms_fit_the_standard_test_thread_stack() {
    for depth in [1, 8, 32, 64, 96, 120] {
        for form in 0..3 {
            let mut value = String::from("1");
            for _ in 0..depth {
                value = match form {
                    0 => format!("call identity(value: {value})"),
                    1 => format!("Boxed {{ value: {value} }}"),
                    _ => format!("when true then {value} otherwise 0"),
                };
            }
            let text = format!("def main() ret Int =\n  return {value}\n");
            assert!(parse(&source(&text)).is_ok(), "depth={depth}, form={form}");
        }
    }
}
