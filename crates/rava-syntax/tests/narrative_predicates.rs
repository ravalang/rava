use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use rava_syntax::{Binary, Expr, ExprKind, RuleBody, Statement, parse, parse_for_editor};
use std::sync::Arc;

fn source(text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add("predicates.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}

fn predicate(text: &str) -> Expr {
    let module = parse(&source(&format!("rule valid for Int =\n  {text}\n"))).unwrap();
    let RuleBody::Predicate { expression, .. } = &module.rules[0].body else {
        panic!("predicate rule")
    };
    expression.clone()
}

#[test]
fn equality_aliases_keep_the_existing_operator_and_equal_binding() {
    for (text, operation) in [
        ("it is equal to 7", Binary::Equal),
        ("it is not equal to 7", Binary::Unequal),
        ("it is equal", Binary::Equal),
        ("it is not equal", Binary::Unequal),
    ] {
        let ExprKind::Binary(actual, _, right) = predicate(text).kind else {
            panic!("comparison: {text}")
        };
        assert_eq!(actual, operation);
        if text.ends_with("equal") {
            assert!(matches!(&right.kind, ExprKind::Name(name) if name == "equal"));
        }
    }
    let text = "def main() ret Bool =\n  return 7 is equal to 7 and 8 is not equal to 7\n";
    assert!(parse(&source(text)).is_ok());
}

#[test]
fn continuation_uses_an_empty_original_span_and_retains_precedence() {
    let text =
        "# é😀\r\nrule valid for Int =\r\n  it > 0 and is equal to 1 + 2 * 3 and is not 8\r\n";
    let original = source(text);
    let module = parse(&original).unwrap();
    let RuleBody::Predicate { expression, .. } = &module.rules[0].body else {
        panic!()
    };
    let ExprKind::Binary(Binary::And, first, last) = &expression.kind else {
        panic!()
    };
    let ExprKind::Binary(Binary::And, _, middle) = &first.kind else {
        panic!()
    };
    for (comparison, phrase) in [(middle, "is equal to"), (last, "is not")] {
        let ExprKind::Binary(_, subject, _) = &comparison.kind else {
            panic!()
        };
        assert!(matches!(&subject.kind, ExprKind::Name(name) if name == "it"));
        let at = text.find(phrase).unwrap();
        assert_eq!(subject.span.range(), at..at);
        assert_eq!(original.slice(subject.span).unwrap(), "");
    }
    let ExprKind::Binary(Binary::Equal, _, right) = &middle.kind else {
        panic!()
    };
    let ExprKind::Binary(Binary::Add, _, product) = &right.kind else {
        panic!()
    };
    assert!(matches!(
        product.kind,
        ExprKind::Binary(Binary::Multiply, _, _)
    ));
}

#[test]
fn continuation_boundaries_and_restarts_are_explicit() {
    for text in [
        "it > 0 and is 7",
        "it > 0 and is (-1)",
        "it > (0 + 1) and is not 8",
        "it > call threshold(value: (0)) and is not 8",
        "(it > 0 and is not 8)",
        "(it > 0 and is\n    equal to 7)",
        "(it is not # comment\n    equal # comment\n    to 8 and is\n    (7))",
        "it > 0 or it < 0 and is not 8",
        "it > 0 and true and it < 10 and is not 8",
    ] {
        predicate(text);
    }
    for text in [
        "(it > 0) and is not 8",
        "(it > 0 and it < 10) and is not 8",
        "it > 0 and true and is not 8",
        "it > 0 or is not 8",
        "it.value > 0 and is not 8",
        "not it > 0 and is not 8",
        "is equal to 8",
    ] {
        let input = source(&format!("rule valid for Int =\n  {text}\n"));
        let errors = parse(&input).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|d| d.message.as_ref() == "Write the subject of this comparison."),
            "{text}: {errors:?}"
        );
        let first = &errors[0];
        assert_eq!(input.slice(first.labels[0].span).unwrap(), "is");
    }
    let errors = parse(&source(
        "def main(value of Int) ret Bool =\n  return value > 0 and is not 8\n",
    ))
    .unwrap_err();
    assert!(
        errors
            .iter()
            .any(|d| d.message.as_ref() == "Write the subject of this comparison.")
    );
}

#[test]
fn existing_binding_is_retains_its_parse() {
    for tail in [
        "is",
        "is == true",
        "is is true",
        "is - 1 == 0",
        "is plus 1 == 2",
        "is.value",
        "is?",
    ] {
        let text = format!("rule valid for Int =\n  it > 0 and {tail}\n");
        let module = parse(&source(&text)).unwrap();
        let RuleBody::Predicate { expression, .. } = &module.rules[0].body else {
            panic!()
        };
        let ExprKind::Binary(Binary::And, _, right) = &expression.kind else {
            panic!()
        };
        assert_eq!(right.span.range().start, text.find(tail).unwrap());
        assert!(!right.span.range().is_empty());
    }
    let module = parse(&source(
        "def main() ret Bool =\n  let is be true\n  return is\n",
    ))
    .unwrap();
    assert!(
        matches!(&module.functions[0].statements[1], Statement::Return(Expr { kind: ExprKind::Name(name), .. }) if name == "is")
    );
    for comment in ["", " # the binding ends here"] {
        let text = format!(
            "let is be true\nrule valid for Int =\n  it > 0 and is{comment}\ndef main() ret Bool =\n  return 7 satisfies valid\n"
        );
        parse(&source(&text)).unwrap();
    }
}

#[test]
fn an_anonymous_function_body_is_outside_rule_expression_syntax() {
    let text = "rule valid for Int =\n  call use(value: function(item of Int) ret Bool =\n    return it > 0 and is not 8\n  )\n";
    assert!(parse(&source(text)).is_err());
}

#[test]
fn incomplete_alias_retains_every_operator_token_and_end_anchor() {
    for phrase in ["is equal to", "is not equal to"] {
        for prefix in ["it ", "it > 0 and "] {
            let text = format!("# é😀\r\nrule valid for Int =\r\n  {prefix}{phrase}\r\n");
            let original = source(&text);
            let parsed = parse_for_editor(&original);
            let RuleBody::Predicate { expression, .. } = &parsed.module.rules[0].body else {
                panic!()
            };
            let comparison = if let ExprKind::Binary(Binary::And, _, right) = &expression.kind {
                right.as_ref()
            } else {
                expression
            };
            let ExprKind::Binary(_, _, right) = &comparison.kind else {
                panic!()
            };
            let ExprKind::Missing(missing) = &right.kind else {
                panic!()
            };
            let end = text.find(phrase).unwrap() + phrase.len();
            assert_eq!(missing.anchor.range(), end..end);
            assert_eq!(missing.role, "right operand");
            let words = missing
                .related_tokens
                .iter()
                .map(|t| original.slice(t.span).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(words.join(" "), phrase);
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|d| d.labels[0].span.range() == (end..end))
            );
        }
    }
}
