//! Lossless variant syntax, contextual names and parser budgets.
use rava_source::{SourceLimit, SourceStore};
use rava_syntax::{ExprKind, Statement, parse, parse_recovering};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("variant.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
#[test]
fn variant_declarations_preserve_cases_and_trivia() {
    let text = "type Response is either\r\n  Found with Int\r\n  # preserved 🙂\r\n  or Missing\r\ndef main() ret Response =\r\n  return Response.Found with 42";
    let src = source(text);
    let module = parse(&src).unwrap();
    assert_eq!(module.variants.len(), 1);
    assert_eq!(module.variants[0].cases.len(), 2);
    let reconstructed: String = module
        .tokens
        .iter()
        .filter(|t| !t.span.range().is_empty())
        .map(|t| src.slice(t.span).unwrap())
        .collect();
    assert_eq!(reconstructed, text);
}
#[test]
fn constructor_payload_contains_its_entire_expression() {
    let module = parse(&source(
        "def main() ret Choice =\n  return Value with 40+2\n",
    ))
    .unwrap();
    let Statement::Return(expr) = &module.functions[0].statements[0] else {
        panic!()
    };
    let ExprKind::Constructor(value) = &expr.kind else {
        panic!()
    };
    assert!(matches!(
        value.payload.as_ref().unwrap().kind,
        ExprKind::Binary(..)
    ));
}
#[test]
fn nullary_cases_are_operator_operands() {
    parse(&source("def main() ret Bool =\n  return Low < High\n")).unwrap();
    assert!(
        parse(&source(
            "def main() ret Bool =\n  return Low == High with 42\n"
        ))
        .is_err()
    );
    parse(&source(
        "def main() ret Bool =\n  return Low == (High with 42)\n",
    ))
    .unwrap();
}
#[test]
fn qualified_case_paths_require_adjacent_dots() {
    for expr in ["Lookup .Missing", "Lookup. Missing", "Lookup . Missing"] {
        assert_eq!(
            parse(&source(&format!(
                "def main() ret Lookup =\n  return {expr}\n"
            )))
            .unwrap_err()[0]
                .code,
            "E_PARSE"
        );
    }
    parse(&source(
        "def main() ret Lookup =\n  return Lookup.Missing\n",
    ))
    .unwrap();
}
#[test]
fn incomplete_cases_and_payload_bindings_recover() {
    let parsed = parse_recovering(&source(
        "type Broken is either\n  First with\ntype Good is either\n  Ready\ndef main() ret Good =\n  return Ready\n",
    ));
    assert!(!parsed.diagnostics.is_empty());
    assert_eq!(parsed.module.variants.len(), 1);
    assert_eq!(parsed.module.functions.len(), 1);
    assert!(parse(&source("def read(value of Choice) ret Int =\n  return when value\n    is Value with it then\n      yield 42\n")).is_err());
}
#[test]
fn variant_limits_cover_cases_names_and_nested_constructors() {
    let cases = (0..129)
        .map(|i| format!("  {}Case{i}\n", if i == 0 { "" } else { "or " }))
        .collect::<String>();
    assert_eq!(
        parse(&source(&("type Many is either\n".to_string() + &cases))).unwrap_err()[0].code,
        "E_LIMIT"
    );
    let text = format!("type Long is either\n  {}\n", "A".repeat(257));
    assert_eq!(parse(&source(&text)).unwrap_err()[0].code, "E_LIMIT");
    for count in [1, 8, 32, 64, 96, 120] {
        let text = format!(
            "def main() ret Chain =\n  return {}End\n",
            "Link with ".repeat(count)
        );
        parse(&source(&text)).unwrap();
    }
    let text = format!(
        "def main() ret Chain =\n  return {}End\n",
        "Link with ".repeat(200)
    );
    assert_eq!(parse(&source(&text)).unwrap_err()[0].code, "E_LIMIT");
}
