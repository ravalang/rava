//! Regressions for outcome consumption through guarded matches and pipelines.
use rava_source::{SourceLimit, SourceSnapshot, SourceStore};
use std::sync::Arc;

fn snapshot(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}

fn output(name: &str, text: &str) -> String {
    let program = rava_compiler::compile(&snapshot(name, text))
        .unwrap_or_else(|errors| panic!("{name}: {errors:?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap_or_else(|failure| panic!("{name}: {failure:?}"))
        .output
}

#[test]
fn constants_read_through_calls_carry_no_caller_obligation() {
    let text = r###"let config as Outcome of Int because String be perfect with 42
def reader() ret Int =
  return when config
    is perfect with value then
      yield value
    is imperfect with reason then
      yield 0
def caller() ret Int =
  return call reader()
def main() ret Int =
  return call caller()
"###;
    assert_eq!(output("constant_through_calls", text), "42\n");
}

#[test]
fn constants_inspected_directly_are_consumed_in_place() {
    let text = r###"let config as Outcome of Int because String be perfect with 42
def main() ret Int =
  return when config
    is perfect with value then
      yield value
    is imperfect with reason then
      yield 0
"###;
    assert_eq!(output("constant_direct_when", text), "42\n");
}

#[test]
fn constants_bound_by_let_keep_their_obligation() {
    let text = r###"let config as Outcome of Int because String be perfect with 42
def reader() ret Int =
  let copy be config
  return 0
def main() ret Int =
  return call reader()
"###;
    let source = snapshot("constant_let_unused", text);
    let errors = rava_compiler::compile(&source).expect_err("constant_let_unused");
    let error = errors
        .iter()
        .find(|error| error.code == "E_UNCONSUMED_RESULT" && error.rule == Some("R021"))
        .unwrap_or_else(|| panic!("{errors:?}"));
    assert!(
        error.message.starts_with("`copy` is still unhandled"),
        "{}",
        error.message
    );
    let labelled: Vec<_> = error
        .labels
        .iter()
        .map(|label| source.slice(label.span).unwrap())
        .collect();
    assert!(labelled.contains(&"copy"), "{labelled:?}");
    assert!(
        labelled.iter().all(|text| !text.contains("call reader()")),
        "{labelled:?}"
    );
}

const CASES: &[(&str, &str, Option<&str>)] = &[
    (
        "pipeline_nested_success",
        r###"type Fault is either
  Missing

def source() ret Outcome of (Outcome of Int because Fault) because Fault =
  return perfect with perfect with 42
def compute() ret Outcome of Int because Fault =
  let result be take call source()?
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result
def main() ret Outcome of Int because Fault =
  return call compute()
"###,
        None,
    ),
    (
        "pipeline_nested_inner_failure",
        r###"type Fault is either
  Missing

def source() ret Outcome of (Outcome of Int because Fault) because Fault =
  return perfect with imperfect with Missing
def compute() ret Outcome of Int because Fault =
  let result be take call source()?
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result
def main() ret Outcome of Int because Fault =
  return call compute()
"###,
        None,
    ),
    (
        "pipeline_nested_outer_failure",
        r###"type Fault is either
  Missing

def source() ret Outcome of (Outcome of Int because Fault) because Fault =
  return imperfect with Missing
def compute() ret Outcome of Int because Fault =
  let result be take call source()?
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result
def main() ret Outcome of Int because Fault =
  return call compute()
"###,
        None,
    ),
    (
        "pipeline_later_outcome_success",
        r###"type Fault is either
  Missing

def source() ret Outcome of Int because Fault =
  return perfect with 41
def compute() ret Outcome of Int because Fault =
  let result be take 0
    then call source()?
    then perfect with it
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result + 1
def main() ret Outcome of Int because Fault =
  return call compute()
"###,
        None,
    ),
    (
        "pipeline_later_outcome_failure",
        r###"type Fault is either
  Missing

def source() ret Outcome of Int because Fault =
  return imperfect with Missing
def compute() ret Outcome of Int because Fault =
  let result be take 0
    then call source()?
    then perfect with it
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result + 1
def main() ret Outcome of Int because Fault =
  return call compute()
"###,
        None,
    ),
    (
        "pipeline_live_subject_still_requires_consumption",
        r###"type Fault is either
  Missing

def source() ret Outcome of (Outcome of Int because Fault) because Fault =
  return perfect with perfect with 42
def main() ret Outcome of Int because Fault =
  let result be take call source()?
    then 42
    yield it
  return perfect with result
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
    (
        "pipeline_keeps_existing_return_path_obligations",
        r###"type Fault is either
  Missing

def source() ret Outcome of (Outcome of Int because Fault) because Fault =
  return perfect with perfect with 42
def main() ret Outcome of Int because Fault =
  let ignored as Outcome of Int because Fault be perfect with 1
  let result be take call source()?
    then when it
      is perfect with value then
        yield value
      is imperfect with reason then
        return imperfect with reason
    yield it
  return perfect with result
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
    (
        "guard_wildcard_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when true
    is anything where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_wildcard_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when true
    is anything where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_pair_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when (1, 2)
    is (left_value, right_value) where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_pair_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when (1, 2)
    is (left_value, right_value) where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_record_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Box has
  value of Int

def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when Box { value: 1 }
    has fields (value as field) where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_record_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Box has
  value of Int

def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when Box { value: 1 }
    has fields (value as field) where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_unit_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when ()
    is () where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_unit_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when ()
    is () where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_single_variant_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Switch is either
  Only

def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when Only
    is Only where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_single_variant_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Switch is either
  Only

def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when Only
    is Only where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_boolean_cases_true_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when true
    is true where call accepts(from: result) then
      yield 42
    is false where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_boolean_cases_true_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when true
    is true where call accepts(from: result) then
      yield 42
    is false where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_boolean_cases_false_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when false
    is true where call accepts(from: result) then
      yield 42
    is false where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_boolean_cases_false_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when false
    is true where call accepts(from: result) then
      yield 42
    is false where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_list_cases_empty_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let values as List of Int be []
  let result as Outcome of Int because Fault be perfect with 42
  return when values
    is empty where call accepts(from: result) then
      yield 42
    has first as head and rest as tail where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_list_cases_empty_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let values as List of Int be []
  let result as Outcome of Int because Fault be imperfect with Missing
  return when values
    is empty where call accepts(from: result) then
      yield 42
    has first as head and rest as tail where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_list_cases_nonempty_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let values as List of Int be [1]
  let result as Outcome of Int because Fault be perfect with 42
  return when values
    is empty where call accepts(from: result) then
      yield 42
    has first as head and rest as tail where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_list_cases_nonempty_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def main() ret Int =
  let values as List of Int be [1]
  let result as Outcome of Int because Fault be imperfect with Missing
  return when values
    is empty where call accepts(from: result) then
      yield 42
    has first as head and rest as tail where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_variant_cases_yes_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Choice is either
  Yes with Int
  or No

def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when Yes with 1
    is Yes with value where call accepts(from: result) then
      yield 42
    is No where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_variant_cases_yes_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Choice is either
  Yes with Int
  or No

def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when Yes with 1
    is Yes with value where call accepts(from: result) then
      yield 42
    is No where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_variant_cases_no_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Choice is either
  Yes with Int
  or No

def main() ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when No
    is Yes with value where call accepts(from: result) then
      yield 42
    is No where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_all_variant_cases_no_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
type Choice is either
  Yes with Int
  or No

def main() ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when No
    is Yes with value where call accepts(from: result) then
      yield 42
    is No where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
"###,
        None,
    ),
    (
        "guard_same_case_fallback_true",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when flag
    is true where call accepts(from: result) then
      yield 42
    is true then
      yield 0
    is false then
      yield when call accepts(from: result) then 42 otherwise 0
def main() ret Int =
  return call choose(flag: true)
"###,
        None,
    ),
    (
        "guard_same_case_fallback_false",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when flag
    is true where call accepts(from: result) then
      yield 42
    is true then
      yield 0
    is false then
      yield when call accepts(from: result) then 42 otherwise 0
def main() ret Int =
  return call choose(flag: false)
"###,
        None,
    ),
    (
        "guard_equivalent_exact_number_literal",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(number of Number) ret Int =
  let result as Outcome of Int because Fault be imperfect with Missing
  return when number
    is 0.50 where call accepts(from: result) then
      yield 42
    is 5.0e-1 then
      yield 0
    otherwise
      yield when call accepts(from: result) then 42 otherwise 0
def main() ret Int =
  return call choose(number: 0.5)
"###,
        None,
    ),
    (
        "guard_refutable_case_can_bypass_consumption",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when flag
    is true where call accepts(from: result) then
      yield 42
    otherwise
      yield 0
def main() ret Int =
  return call choose(flag: false)
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
    (
        "guard_only_one_partition_consumes",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when flag
    is true where call accepts(from: result) then
      yield 42
    is false where false then
      yield 43
    otherwise
      yield 0
def main() ret Int =
  return call choose(flag: false)
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
    (
        "guard_short_circuit_or_skips_consumption",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when flag
    is anything where true or call accepts(from: result) then
      yield 42
    otherwise
      yield 0
def main() ret Int =
  return call choose(flag: false)
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
    (
        "guard_short_circuit_and_skips_consumption",
        r###"type Fault is either
  Missing

def accepts(from result of Outcome of Int because Fault) ret Bool =
  return when result
    is perfect with value then
      yield value > 0
    is imperfect with reason then
      yield false
def choose(flag of Bool) ret Int =
  let result as Outcome of Int because Fault be perfect with 42
  return when flag
    is anything where false and call accepts(from: result) then
      yield 42
    otherwise
      yield 0
def main() ret Int =
  return call choose(flag: false)
"###,
        Some("E_UNCONSUMED_RESULT"),
    ),
];

#[test]
fn guarded_and_propagated_results_complete_on_their_own_paths() {
    for (name, text, expected) in CASES {
        if expected.is_some() {
            continue;
        }
        let source = SourceStore::default()
            .add(*name, text.as_bytes(), SourceLimit::default())
            .unwrap();
        let result = rava_compiler::compile(&source);
        assert!(result.is_ok(), "{name}: {result:?}");
    }
}

#[test]
fn skipped_guard_and_ignored_subject_paths_keep_their_obligations() {
    for (name, text, expected) in CASES {
        let Some(expected) = expected else {
            continue;
        };
        let source = SourceStore::default()
            .add(*name, text.as_bytes(), SourceLimit::default())
            .unwrap();
        let errors = rava_compiler::compile(&source).expect_err(name);
        assert!(
            errors
                .iter()
                .any(|error| error.code == *expected && error.rule == Some("R021")),
            "{name}: {errors:?}"
        );
    }
}

fn partition_model(patterns: [Option<bool>; 2], guards: [u8; 2], fallback: u8) -> bool {
    for subject in [false, true] {
        for conditions in [[false, false], [false, true], [true, false], [true, true]] {
            let mut consumed = 0;
            let mut completed = false;
            for i in 0..2 {
                if patterns[i].is_none_or(|pattern| pattern == subject) {
                    consumed |= guards[i];
                    if conditions[i] {
                        // A selected arm consumes both results before yielding.
                        completed = true;
                        break;
                    }
                }
            }
            if !completed && consumed | fallback != 3 {
                return false;
            }
        }
    }
    true
}

fn guard_source(mask: u8, condition: &str) -> String {
    match mask {
        0 => condition.to_owned(),
        1 => format!("call inspect(from: first, choice: {condition})"),
        2 => format!("call inspect(from: second, choice: {condition})"),
        _ => format!("call inspect both(first: first, second: second, choice: {condition})"),
    }
}

fn consume_source(mask: u8) -> String {
    let mut text = String::new();
    if mask & 1 != 0 {
        text.push_str("      let used_first be call inspect(from: first, choice: true)\n");
    }
    if mask & 2 != 0 {
        text.push_str("      let used_second be call inspect(from: second, choice: true)\n");
    }
    text
}

#[test]
fn every_two_guard_boolean_partition_matches_the_completion_model() {
    let helpers = r#"def inspect(from result of Outcome of Int because String, choice of Bool) ret Bool =
  when result
    is perfect with value then
      yield ()
    is imperfect with reason then
      yield ()
  return choice

def inspect both(first of Outcome of Int because String, second of Outcome of Int because String, choice of Bool) ret Bool =
  let used_first be call inspect(from: first, choice: choice)
  let used_second be call inspect(from: second, choice: choice)
  return choice

"#;
    let mut cases = 0;
    for first_pattern in [Some(false), Some(true), None] {
        for second_pattern in [Some(false), Some(true), None] {
            for first_guard in 0..4 {
                for second_guard in 0..4 {
                    for fallback in 0..4 {
                        let patterns = [first_pattern, second_pattern];
                        let masks = [first_guard, second_guard];
                        let mut text = helpers.to_owned();
                        text.push_str("def choose(subject of Bool, guard_first of Bool, guard_second of Bool, first of Outcome of Int because String, second of Outcome of Int because String) ret Int =\n  return when subject\n");
                        for i in 0..2 {
                            let pattern = match patterns[i] {
                                Some(true) => "true",
                                Some(false) => "false",
                                None => "anything",
                            };
                            let condition = if i == 0 {
                                "guard_first"
                            } else {
                                "guard_second"
                            };
                            text.push_str(&format!(
                                "    is {pattern} where {} then\n",
                                guard_source(masks[i], condition)
                            ));
                            text.push_str(&consume_source(3));
                            text.push_str("      yield 42\n");
                        }
                        text.push_str("    otherwise\n");
                        text.push_str(&consume_source(fallback));
                        text.push_str("      yield 0\n");
                        let source = SourceStore::default()
                            .add("guard-matrix.rava", text.as_bytes(), SourceLimit::default())
                            .unwrap();
                        let result = rava_compiler::compile(&source);
                        let expected = partition_model(patterns, masks, fallback);
                        assert_eq!(
                            result.is_ok(),
                            expected,
                            "patterns={patterns:?}, guard masks={masks:?}, fallback={fallback}: {result:?}"
                        );
                        if let Err(errors) = result {
                            assert!(
                                errors
                                    .iter()
                                    .any(|error| error.code == "E_UNCONSUMED_RESULT"),
                                "{errors:?}"
                            );
                        }
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 576);
}
