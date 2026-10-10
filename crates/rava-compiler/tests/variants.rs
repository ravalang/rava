//! Source-level variant identities, matching and original-byte diagnostics.
use rava_core::{Operation, Type, VerifiedProgram};
use rava_source::{Diagnostic, SourceLimit, SourceStore};

const CHOICE: &str =
    "type Choice is either\n  Value with Int\n  or Missing\n  or Failed with String\n";
fn compile(text: &str) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    let source = SourceStore::default()
        .add("variant.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
fn main_body(body: &str, ty: &str) -> String {
    format!("def main() ret {ty} =\n  {body}\n")
}
fn rejects(text: &str, code: &str) {
    let errors = compile(text).unwrap_err();
    assert_eq!(errors[0].code, code, "{text}\n{errors:?}");
}

#[test]
fn closed_variant_layout_preserves_payloads_and_source_order() {
    let p = compile(&(CHOICE.to_string() + &main_body("return Value with 42", "Choice"))).unwrap();
    assert_eq!(p.variants()[0].name, "Choice");
    assert_eq!(
        p.variants()[0]
            .cases
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Value", "Missing", "Failed"]
    );
    assert_eq!(p.variants()[0].cases[0].payload, Some(Type::Int));
    assert_eq!(p.variants()[0].cases[1].payload, None);
    assert!(
        p.functions()[0].blocks[0]
            .instructions
            .iter()
            .any(|i| matches!(i.operation, Operation::ConstructVariant { case: 0, .. }))
    );
}
#[test]
fn every_scalar_payload_and_explicit_unit_is_typed() {
    for (ty, value) in [
        ("Int", "42"),
        ("Number", "0.1"),
        ("String", "\"ação🙂\""),
        ("Bool", "true"),
        ("Unit", "()"),
    ] {
        let text = format!(
            "type Wrapper is either\n  Wrapped with {ty}\ndef unwrap(value of Wrapper) ret {ty} =\n  return when value\n    is Wrapped with payload then\n      yield payload\ndef main() ret {ty} =\n  return call unwrap(value: Wrapped with {value})\n"
        );
        compile(&text).unwrap();
    }
}
#[test]
fn recursive_record_and_variant_types_share_one_registry() {
    compile(include_str!("../../../examples/native/variant-tree.rava")).unwrap();
    compile("type First is either\n  One with Second\n  or End\ntype Second is either\n  Two with First\ndef main() ret First =\n  return End\n").unwrap();
}
#[test]
fn qualified_cases_resolve_shared_unqualified_names() {
    let types =
        "type First is either\n  Shared with Int\ntype Second is either\n  Shared with String\n";
    compile(&(types.to_string() + "def unwrap(value of First) ret Int =\n  return when value\n    is First.Shared with payload then\n      yield payload\ndef main() ret Int =\n  return call unwrap(value: First.Shared with 42)\n")).unwrap();
    rejects(
        &(types.to_string() + &main_body("return Shared with 42", "First")),
        "E_AMBIGUOUS_CONSTRUCTOR",
    );
    rejects(
        &(types.to_string()
            + "def unwrap(value of First) ret Int =\n  return when value\n    is Shared with payload then\n      yield payload\n"),
        "E_AMBIGUOUS_CONSTRUCTOR",
    );
}
#[test]
fn constructor_and_pattern_payload_arity_match_declarations() {
    for body in [
        "return Value",
        "return Missing with 42",
        "return Value with true",
    ] {
        rejects(&(CHOICE.to_string() + &main_body(body, "Choice")), "E_TYPE");
    }
    for pattern in ["Value", "Missing with payload"] {
        let body = format!(
            "{CHOICE}def inspect(value of Choice) ret Int =\n  return when value\n    is {pattern} then\n      yield 42\n    otherwise\n      yield 0\n"
        );
        rejects(&body, "E_TYPE");
    }
}
#[test]
fn nominal_mismatches_have_type_diagnostics() {
    let text = format!("{CHOICE}type Other is either\n  Elsewhere\n");
    rejects(
        &(text.clone() + &main_body("return Elsewhere", "Choice")),
        "E_TYPE",
    );
    rejects(
        &(text.clone() + &main_body("return Missing == Elsewhere", "Bool")),
        "E_TYPE",
    );
    rejects(
        &(text
            + "def inspect(value of Choice) ret Int =\n  return when value\n    is Elsewhere then\n      yield 1\n    otherwise\n      yield 0\n"),
        "E_TYPE",
    );
}
#[test]
fn exhaustive_matching_requires_all_unguarded_cases() {
    let prefix = format!("{CHOICE}def inspect(value of Choice) ret Int =\n  return when value\n");
    rejects(
        &(prefix.clone()
            + "    is Value with number then\n      yield number\n    is Missing then\n      yield 0\n"),
        "E_EXHAUSTIVE",
    );
    rejects(
        &(prefix.clone()
            + "    is Value with number where number > 0 then\n      yield number\n    is Missing then\n      yield 0\n    is Failed with reason then\n      yield 0\n"),
        "E_EXHAUSTIVE",
    );
    compile(&(prefix + "    is Value with number where number > 0 then\n      yield number\n    is Value with number then\n      yield 0 - number\n    is Missing then\n      yield 0\n    is Failed with reason then\n      yield 0\n")).unwrap();
}
#[test]
fn duplicate_qualified_cases_and_exhausted_wildcards_are_unreachable() {
    for arms in [
        "    is Missing then\n      yield 0\n    is Choice.Missing then\n      yield 1\n    otherwise\n      yield 2\n",
        "    is anything then\n      yield 0\n    is Value with number then\n      yield number\n",
    ] {
        rejects(
            &format!("{CHOICE}def inspect(value of Choice) ret Int =\n  return when value\n{arms}"),
            "E_UNREACHABLE",
        );
    }
}
#[test]
fn payload_bindings_are_local_and_preserve_outer_subjects() {
    compile(&(CHOICE.to_string() + "def inspect(value of Int) ret Int =\n  return when Value with 2\n    is Value with extra then\n      yield it + extra\n    otherwise\n      yield 0\n")).unwrap();
    rejects(
        &(CHOICE.to_string()
            + "def inspect(value of Choice) ret Int =\n  let selected be when value\n    is Value with hidden then\n      yield hidden\n    otherwise\n      yield 0\n  return hidden\n"),
        "E_SCOPE",
    );
    rejects(
        &(CHOICE.to_string()
            + "def inspect(value of Choice) ret Int =\n  return when value\n    is Value with number where number then\n      yield number\n    otherwise\n      yield 0\n"),
        "E_TYPE",
    );
}
#[test]
fn enums_order_by_cases_and_payload_variants_use_equality() {
    compile(
        "type Priority is either\n  Low\n  or High\ndef main() ret Bool =\n  return Low < High\n",
    )
    .unwrap();
    rejects(
        &(CHOICE.to_string() + &main_body("return Missing < Missing", "Bool")),
        "E_TYPE",
    );
    compile(
        &(CHOICE.to_string() + &main_body("return (Value with 42) == (Value with 42)", "Bool")),
    )
    .unwrap();
}
#[test]
fn declarations_and_unknown_cases_have_precise_errors() {
    for text in [
        "type Same is either\n  A\ntype Same is either\n  B\n",
        "type Same has\n  value of Int\ntype Same is either\n  A\n",
        "type Named is either\n  Same\n  or Same\n",
        "type Int is either\n  A\n",
    ] {
        rejects(text, "E_SCOPE");
    }
    rejects(
        "type MissingPayload is either\n  A with Unknown\n",
        "E_TYPE",
    );
    rejects(
        &(CHOICE.to_string() + &main_body("return Unknown", "Choice")),
        "E_SCOPE",
    );
    rejects(
        &(CHOICE.to_string() + &main_body("return Choice.Unknown", "Choice")),
        "E_SCOPE",
    );
}
#[test]
fn payload_constructor_boundaries_follow_the_grammar() {
    compile(&(CHOICE.to_string() + &main_body("return Value with 40+2", "Choice"))).unwrap();
    compile(&(CHOICE.to_string() + &main_body("return (Value with 1) is (Value with 2)", "Bool")))
        .unwrap();
    rejects(
        &(CHOICE.to_string() + &main_body("return Missing is Value with 2", "Bool")),
        "E_PARSE",
    );
    rejects(
        &(CHOICE.to_string() + &main_body("return Choice . Missing", "Choice")),
        "E_PARSE",
    );
}
#[test]
fn wrong_payload_diagnostic_uses_original_bytes() {
    for newline in ["\n", "\r\n", "\r"] {
        let text =
            ("# ação 🙂\n".to_string() + CHOICE + &main_body("return Value with true", "Choice"))
                .replace('\n', newline);
        let errors = compile(&text).unwrap_err();
        assert_eq!(errors[0].code, "E_TYPE");
        let label = errors[0].labels.iter().find(|l| l.primary).unwrap();
        let index = text.find("true").unwrap();
        assert_eq!(label.span.range(), index..index + 4);
    }
}
#[test]
fn variant_state_can_change_case_without_changing_nominal_type() {
    let text = format!(
        "{CHOICE}def main() ret Int =\n  return repeat with state be Value with 3\n    when state\n      is Value with count then\n        next with when count == 0 then Missing otherwise (Value with count-1)\n      is Missing then\n        finish with 42\n      is Failed with reason then\n        finish with 0\n"
    );
    compile(&text).unwrap();
}
