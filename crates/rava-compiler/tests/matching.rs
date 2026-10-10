use rava_core::{Operation, Terminator};
use rava_source::{SourceLimit, SourceStore};

fn compile(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("match.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
fn code(text: &str) -> &'static str {
    compile(text).unwrap_err()[0].code
}
fn arms(subject: &str, cases: &str, result: &str) -> String {
    format!("def main() ret {result} =\n  return when {subject}\n{cases}")
}

#[test]
fn exhaustive_bool_and_unit_patterns() {
    assert!(
        compile(&arms(
            "true",
            "    is true then\n      yield 42\n    is false then\n      yield 0\n",
            "Int"
        ))
        .is_ok()
    );
    assert!(compile(&arms("()", "    is () then\n      yield 42\n", "Int")).is_ok());
}
#[test]
fn guard_is_not_unconditional_coverage() {
    assert_eq!(
        code(&arms(
            "true",
            "    is true where true then\n      yield 42\n    is false then\n      yield 0\n",
            "Int"
        )),
        "E_EXHAUSTIVE"
    );
    assert_eq!(
        code(&arms("42", "    is 42 then\n      yield 42\n", "Int")),
        "E_EXHAUSTIVE"
    );
}
#[test]
fn duplicate_patterns_use_exact_values() {
    for (subject, first, second) in [
        ("255", "0xFF", "255"),
        ("0", "-0", "0"),
        ("0.5", "0.50", "5.0e-1"),
        ("\"é\"", "\"é\"", "\"\\u{e9}\""),
    ] {
        let source = arms(
            subject,
            &format!(
                "    is {first} then\n      yield 1\n    is {second} then\n      yield 2\n    otherwise\n      yield 3\n"
            ),
            "Int",
        );
        assert_eq!(code(&source), "E_UNREACHABLE", "{source}");
    }
}
#[test]
fn guarded_duplicate_can_fall_through() {
    assert!(compile(&arms("42", "    is 42 where false then\n      yield 1\n    is 42 then\n      yield 2\n    otherwise\n      yield 3\n", "Int")).is_ok());
}
#[test]
fn guard_requires_pure_bool_even_in_effectful_function() {
    let source = "def effect() ret Bool requires [Console] =\n  return true\ndef tested(value of Int) ret Int requires [Console] =\n  return when value\n    is 0 where call effect() then\n      yield 0\n    otherwise\n      yield 42\n";
    assert_eq!(code(source), "E_EFFECT");
    assert_eq!(
        code(&arms(
            "42",
            "    is 0 where 1 then\n      yield 0\n    otherwise\n      yield 42\n",
            "Int"
        )),
        "E_TYPE"
    );
}
#[test]
fn non_local_return_and_local_value_share_only_reachable_join_edges() {
    let source = "def tested(value of Bool) ret Int =\n  let selected be when value\n    is true then\n      return 41\n    is false then\n      yield 40\n  return selected + 2\n";
    let p = compile(source).unwrap();
    let f = &p.functions()[0];
    assert_eq!(
        f.blocks.iter().filter(|b| !b.parameters.is_empty()).count(),
        1
    );
    assert_eq!(
        f.blocks
            .iter()
            .filter(|b| matches!(b.terminator, Terminator::Jump { .. }))
            .count(),
        1
    );
}
#[test]
fn return_only_match_has_no_local_join() {
    let p = compile("def main() ret Int =\n  when true\n    is true then\n      return 42\n    is false then\n      return 0\n").unwrap();
    assert!(
        p.functions()[0]
            .blocks
            .iter()
            .all(|b| b.parameters.is_empty())
    );
}
#[test]
fn match_scrutinee_is_evaluated_once() {
    let source = "def input() ret Int =\n  return 42\ndef main() ret Int =\n  return when call input()\n    is 0 then\n      yield 0\n    is 1 then\n      yield 1\n    otherwise\n      yield 42\n";
    let p = compile(source).unwrap();
    let calls = p.functions()[1]
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter(|i| matches!(i.operation, Operation::Call { .. }))
        .count();
    assert_eq!(calls, 1);
}
#[test]
fn nested_arm_locals_shadow_and_restore() {
    let source = "def main() ret Int =\n  let original be 20\n  let value be when true\n    is true then\n      let original be 22\n      yield original\n    is false then\n      yield 0\n  return value + original\n";
    assert!(compile(source).is_ok());
    let bad = source.replace(
        "      yield original",
        "      let original be 2\n      yield original",
    );
    assert_eq!(code(&bad), "E_SCOPE");
}
#[test]
fn arm_and_function_completion_are_explicit() {
    assert_eq!(
        code(&arms(
            "true",
            "    is anything then\n      let value be 42\n",
            "Int"
        )),
        "E_MISSING_RETURN"
    );
    assert_eq!(
        code(&arms(
            "true",
            "    is anything then\n      yield 42\n      return 0\n",
            "Int"
        )),
        "E_UNREACHABLE"
    );
    assert_eq!(code("def main() ret Int =\n  yield 42\n"), "E_EXIT_TARGET");
    for exit in ["skip", "stop", "next with 1", "finish with 1"] {
        assert_eq!(
            code(&format!("def main() ret Int =\n  {exit}\n")),
            "E_EXIT_TARGET"
        );
    }
}
#[test]
fn tail_yields_preserve_native_tail_call_terminators() {
    let source = "def count(value of Int) ret Int =\n  return when value\n    is 0 then\n      yield 42\n    otherwise\n      yield call count(value: value - 1)\n";
    let p = compile(source).unwrap();
    assert!(
        p.functions()[0]
            .blocks
            .iter()
            .any(|b| matches!(b.terminator, Terminator::TailCall { .. }))
    );
}
#[test]
fn pipeline_early_return_rejects_later_call() {
    let source = "def later(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return take 10\n    then when it\n      is anything then\n        return 42\n    then call later(value: it)\n    yield it\n";
    assert_eq!(code(source), "E_UNREACHABLE");
}

#[test]
fn total_return_pipeline_cannot_supply_a_numeric_subject() {
    for tail in [
        "yield it + \"hello\"",
        "then it == \"hello\"\n    yield 1",
        "then it < \"hello\"\n    yield 1",
    ] {
        let text = format!(
            "def main() ret Int =\n  return take true\n    then when it\n      is true then\n        return 1\n      is false then\n        return 2\n    {tail}\n"
        );
        let source = SourceStore::default()
            .add("never.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&source).unwrap_err();
        assert_eq!(errors[0].code, "E_UNREACHABLE");
        let at = errors[0].labels.iter().find(|l| l.primary).unwrap().span;
        assert!(source.slice(at).unwrap().starts_with("it"));
    }
    // A terminating final expression is legal: there is no subsequent step.
    let source = "def main() ret Int =\n  return take true\n    yield when it\n      is true then\n        return 1\n      is false then\n        return 2\n";
    let program = compile(source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, rava_reference::Config::default())
            .unwrap()
            .output,
        "1\n"
    );
}
#[test]
fn wrong_pattern_and_result_report_original_site() {
    let text = arms(
        "42",
        "    is true then\n      yield 42\n    otherwise\n      yield 0\n",
        "Int",
    );
    let source = SourceStore::default()
        .add("é.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    assert_eq!(source.slice(errors[0].labels[0].span).unwrap(), "true");
}
