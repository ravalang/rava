use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::sync::Arc;
fn failure(text: &str, reason: Reason) -> (Arc<SourceSnapshot>, Diagnostic) {
    let source = SourceStore::default()
        .add("contracts.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let ds = rava_compiler::compile(&source).unwrap_err();
    let d = ds
        .into_iter()
        .find(|d| d.explanation.as_ref().is_some_and(|e| e.reason == reason))
        .unwrap_or_else(|| {
            panic!(
                "expected {reason:?}: {:?}",
                rava_compiler::analyze(&source).diagnostics
            )
        });
    d.explanation.as_ref().unwrap().validate().unwrap();
    (source, d)
}

#[test]
fn joining_errors_name_text_types_while_multiplication_stays_numeric() {
    for op in ["+", "plus", "*", "times"] {
        let (_, d) = failure(
            &format!(
                "def main() ret Json =\n  return json\"\"\"{{}}\"\"\" {op} json\"\"\"{{}}\"\"\"\n"
            ),
            Reason::ArithmeticOperands,
        );
        if matches!(op, "+" | "plus") {
            for ty in [
                "Int", "Number", "Nat", "String", "Text", "Markdown", "Html", "Ui",
            ] {
                assert!(d.message.contains(ty), "{d:?}");
            }
            assert!(d.notes.iter().any(|n| n.contains("interpolation")));
        } else {
            assert!(d.message.contains("Int, Number or Nat"));
            assert!(!d.message.contains("String"));
        }
        d.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn mixed_text_joins_offer_interpolation_without_implicit_conversion() {
    for expression in [
        "\"Total: \" + 3",
        "3 plus \" items\"",
        "text\"a\" + \"b\"",
        "html\"\"\"<p>a</p>\"\"\" + jsx\"\"\"<p>b</p>\"\"\"",
    ] {
        let (_, d) = failure(
            &format!("def main() ret Bool =\n  let result be {expression}\n  return true\n"),
            Reason::TypeMismatch,
        );
        assert!(d.message.contains("cannot combine"));
        assert!(
            d.notes
                .iter()
                .any(|n| n.contains("same text type") && n.contains("interpolation")),
            "{d:?}"
        );
    }
}

#[test]
fn invalid_default_type_names_the_default_and_its_parameter() {
    let (source, d) = failure(
        "def count(value of Int default true) ret Int =\n  return value\ndef main() ret Int =\n  return 0\n",
        Reason::TypeMismatch,
    );
    assert_eq!(
        d.message.as_ref(),
        "The default for `value:` in `count` needs Int. This value is Bool."
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "true");
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "Int")
    );
}

#[test]
fn replacement_requires_a_fallible_or_optional_value_with_structured_evidence() {
    let (_, d) = failure(
        "def main() ret Int =\r\n  return (1)? otherwise 0\r\n",
        Reason::TypeConstraint,
    );
    assert_eq!(d.code, "E_TYPE");
    assert!(d.message.contains("`? otherwise`"));
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value,
        FactValue::ActualType(ty) if ty == "Int")));
    assert!(e.facts.iter().any(|f| matches!(&f.value,
        FactValue::Operation(name) if name == "? otherwise")));
}

#[test]
fn string_hole_refusal_keeps_its_binding_type_and_supported_alternatives() {
    let (source, d) = failure(
        "def main() ret String =\r\n  let values be [1]\r\n  return \"é ${values}\"\r\n",
        Reason::InterpolationType,
    );
    assert_eq!(d.code, "E_TYPE");
    assert!(d.message.contains("${values}"));
    let primary = d.labels.iter().find(|label| label.primary).unwrap();
    assert_eq!(source.slice(primary.span).unwrap(), "${values}");
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value,
        FactValue::ActualType(ty) if ty == "List of Int")));
    assert!(e.facts.iter().any(|f| matches!(&f.value,
        FactValue::Alternatives { names, .. }
        if names == &["String", "Text", "Int", "Nat", "Number", "Bool"])));
}

#[test]
fn return_completion_and_unreachable_work_retain_destinations() {
    let (source, d) = failure(
        "def main() ret Int =\n  let value be 42\n",
        Reason::MissingReturn,
    );
    assert!(d.message.contains("Int"));
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "Int");
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].preview,
        "return ⟨Int⟩"
    );
    let (source, d) = failure(
        "def main() ret Int =\n  return 1\n  return 2\n",
        Reason::UnreachableStatement,
    );
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "1");
    let (_, d) = failure("def main() ret Int =\n  yield 1\n", Reason::ExitTarget);
    assert!(d.message.contains("yield"));
}
#[test]
fn match_and_repeat_completion_use_their_own_result_contracts() {
    let (_, d) = failure(
        "def main() ret Int =\n  let result as Int be when true\n    is anything then\n      let value be 1\n  return result\n",
        Reason::MissingReturn,
    );
    assert!(
        d.explanation.as_ref().unwrap().proposals[0]
            .preview
            .contains("yield ⟨Int⟩")
    );
    failure(
        "def main() ret Int =\n  return repeat with state be 0\n    let value be state\n",
        Reason::MissingReturn,
    );
    let (_, d) = failure(
        "def main() ret Int =\n  return when true\n    is anything then\n      yield 1\n    is true then\n      yield 2\n",
        Reason::UnreachableArm,
    );
    assert!(d.labels.iter().any(|l| !l.primary));
}
#[test]
fn propagation_and_pending_outcomes_explain_the_actual_exit() {
    let (_, d) = failure(
        "def main() ret Int =\n  let value be (6 divided by 2)?\n  return 0\n",
        Reason::PropagationTarget,
    );
    assert!(d.message.contains("function returns Int"));
    let (source, d) = failure(
        "def main() ret Int =\n  let ratio be 6 divided by 2\n  return 0\n",
        Reason::UnconsumedResult,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "ratio");
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "0");
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Binding { value_type, .. } if value_type == "Outcome of Number because ArithmeticIssue")));
    assert!(
        e.proposals[0]
            .preview
            .contains("is imperfect with reason then")
    );
}
#[test]
fn annotation_field_and_branch_expectations_keep_their_origins() {
    let (source, d) = failure(
        "def main() ret Int =\n  let total as Int be false\n  return 0\n",
        Reason::TypeMismatch,
    );
    assert!(d.message.contains("`total`"));
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "Int")
    );
    let (_, d) = failure(
        "type Sale has\n  amount of Int\ndef main() ret Int =\n  let sale be Sale { amount: false }\n  return 0\n",
        Reason::TypeMismatch,
    );
    assert!(d.message.contains("Sale.amount"));
    let (source, d) = failure(
        "def main() ret Int =\n  let selected be when true then 1 otherwise false\n  return 0\n",
        Reason::TypeMismatch,
    );
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "1")
    );
    failure(
        "def main() ret Int =\n  let values be [1, false]\n  return 0\n",
        Reason::TypeMismatch,
    );
}
#[test]
fn duplicate_and_reserved_declarations_show_the_earlier_identity() {
    let (source, d) = failure(
        "def main() ret Int =\n  let rate be 1\n  let rate be 2\n  return rate\n",
        Reason::DuplicateDeclaration,
    );
    assert_eq!(
        source
            .position(d.labels[0].span.range().start)
            .unwrap()
            .line,
        3
    );
    assert_eq!(
        source
            .position(d.labels[1].span.range().start)
            .unwrap()
            .line,
        2
    );
    failure(
        "type Int has\n  amount of Int\ndef main() ret Int =\n  return 0\n",
        Reason::ReservedDeclaration,
    );
    failure(
        "def main() ret Int where T supports equality =\n  return 0\n",
        Reason::GenericConstraint,
    );
    failure(
        "alias A to B\nalias B to A\ndef main() ret Int =\n  return 0\n",
        Reason::AliasCycle,
    );
}
#[test]
fn inference_and_constraints_offer_only_applicable_guidance() {
    let (_, d) = failure(
        "def main() ret Int =\n  let values be []\n  return 0\n",
        Reason::UndeterminedType,
    );
    assert!(d.notes[0].contains("List"));
    let (_, d) = failure(
        "def same with any T(value of T) ret Bool =\n  return value is value\ndef main() ret Int =\n  return 0\n",
        Reason::TypeConstraint,
    );
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].preview,
        "where T supports equality"
    );
    let (_, d) = failure(
        "def main() ret Int =\n  let value be true plus false\n  return 0\n",
        Reason::ArithmeticOperands,
    );
    assert!(d.message.contains("plus"));
}
#[test]
fn effects_and_function_shapes_keep_both_sides_of_the_contract() {
    failure(
        "def main() ret Int requires [Netwrok] =\n  return 0\n",
        Reason::UnknownEffect,
    );
    failure(
        "def main() ret Int requires [Network, Network] =\n  return 0\n",
        Reason::DuplicateEffect,
    );
    let (_, d) = failure(
        "def work() ret Int requires [Network] =\n  return 1\ndef main() ret Int =\n  return call work()\n",
        Reason::RequiredEffects,
    );
    assert!(d.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, FactValue::Effects { required, available } if required == &["Network"] && available.is_empty())));
    failure(
        "def f(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  let selected as Function (from of Int) ret (Int) requires [] be function f\n  return 0\n",
        Reason::FunctionSignature,
    );
}

#[test]
fn nested_constraints_name_the_member_that_prevents_equality() {
    let (source, d) = failure(
        "type Package has\n  callback of Function (value of Int) ret (Int) requires []\ndef same(left of Package, right of Package) ret Bool =\n  return left is right\ndef main() ret Int =\n  return 0\n",
        Reason::TypeConstraint,
    );
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::TypePath(path) if path == &["field `callback`".to_string()])));
    assert!(
        d.notes
            .iter()
            .any(|n| n.contains("callback") && n.contains("Function"))
    );
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap().contains("callback"))
    );
}
#[test]
fn effect_tokens_and_contract_origins_remain_exact() {
    let (source, d) = failure(
        "def main() ret Int requires [Netwrok] =\n  return 0\n",
        Reason::UnknownEffect,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "Netwrok");
    assert_eq!(
        d.explanation.as_ref().unwrap().proposals[0].edits[0].replacement,
        "Network"
    );
    let (source, d) = failure(
        "def main() ret Int requires [Network, Network] =\n  return 0\n",
        Reason::DuplicateEffect,
    );
    assert_eq!(source.slice(d.labels[0].span).unwrap(), "Network");
    assert_eq!(source.slice(d.labels[1].span).unwrap(), "Network");
    assert!(d.labels[0].span.range().start > d.labels[1].span.range().start);
    let (source, d) = failure(
        "def fetch() ret Int requires [Network] =\n  return 1\ndef main() ret Int requires [Clock] =\n  return call fetch()\n",
        Reason::RequiredEffects,
    );
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "requires [Clock]")
    );
    assert!(
        d.labels
            .iter()
            .any(|l| !l.primary && source.slice(l.span).unwrap() == "requires [Network]")
    );
}
#[test]
fn unknown_match_result_stays_incomplete_and_does_not_borrow_subject_origin() {
    let (source, d) = failure(
        "def main() ret Int =\n  let result be when true\n    is anything then\n      let value be 1\n  return 0\n",
        Reason::MissingReturn,
    );
    let e = d.explanation.as_ref().unwrap();
    assert!(
        e.facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::ExpectedType { .. })
                && f.knowledge == rava_source::diagnostic::Knowledge::Incomplete)
    );
    assert_eq!(e.proposals[0].preview, "yield ⟨value⟩");
    assert!(
        d.labels
            .iter()
            .all(|l| l.primary || source.slice(l.span).unwrap() != "true")
    );
}
