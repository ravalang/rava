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
        .map(|i| format!("  field{i} of Int\n"))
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
