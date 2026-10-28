use rava_source::{SourceLimit, SourceStore};
fn check(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("functional.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
#[test]
fn contextual_number_literals_survive_the_simple_module_path() {
    // Keep each module independent: unrelated syntax requiring normalization
    // would hide the simple-module shortcut that previously lost these literals.
    for (source, expected) in [
        (
            "def price(units of Number) ret Number =\n  return units * 0.1\ndef main() ret Number =\n  return call price(units: 3)\n",
            "0.3\n",
        ),
        ("def main() ret Number =\n  return -3\n", "-3\n"),
        ("def main() ret Number =\n  return 0xFF\n", "255\n"),
        (
            "def main() ret Number =\n  return 123_456_789_012_345_678_901_234_567_890\n",
            "123456789012345678901234567890\n",
        ),
        (
            "def main() ret Number =\n  let amount as Number be 3\n  return amount\n",
            "3\n",
        ),
        ("def main() ret Bool =\n  return 0.0 == 0\n", "true\n"),
        ("def main() ret Bool =\n  return -3 == -3.0\n", "true\n"),
        ("def main() ret Number =\n  return 0.1 * 3\n", "0.3\n"),
        ("def main() ret Number =\n  return 3 * 0.1\n", "0.3\n"),
        (
            "def main() ret Bool =\n  return when 0.0\n    is 0 then\n      yield true\n    otherwise\n      yield false\n",
            "true\n",
        ),
    ] {
        assert_eq!(run(source), expected, "{source}");
    }
}

#[test]
fn contextual_number_literals_do_not_convert_int_bindings_or_expressions() {
    for source in [
        "def main() ret Number =\n  let units be 3\n  return units\n",
        "def main() ret Number =\n  return 1 + 2\n",
    ] {
        let diagnostics = check(source).unwrap_err();
        assert_eq!(diagnostics[0].code, "E_TYPE", "{diagnostics:?}");
        assert_eq!(diagnostics[0].rule, Some("R015"), "{diagnostics:?}");
        assert!(diagnostics[0].message.contains("This expression is Int"));
    }
}
#[test]
fn canonical_functional_modules_reach_verified_core() {
    for file in [
        "02-outcome-pipeline.rava",
        "03-recovery-is-data.rava",
        "05-higher-order-search.rava",
        "06-recursive-tree.rava",
        "13-closure-subject.rava",
    ] {
        let source =
            std::fs::read_to_string(format!("../../docs/spec/v0.1/examples/{file}")).unwrap();
        let result = check(&source);
        assert!(result.is_ok(), "{file}: {:?}", result.err());
    }
}
#[test]
fn optional_constructor_types_resolve_from_later_uses() {
    let source = "def read(value of Option of Int) ret Int =\n  return when value\n    is present with item then\n      yield item\n    is absent then\n      yield 42\ndef main() ret Int =\n  let value be absent\n  return call read(value: value)\n";
    assert!(check(source).is_ok(), "{:?}", check(source).err());
}
#[test]
fn generic_bodies_require_their_declared_constraints() {
    let bad = "def same with any Item(left of Item, right of Item) ret Bool =\n  return left is right\ndef main() ret Int =\n  return 42\n";
    let errors = check(bad).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    let good = bad.replace("ret Bool =", "ret Bool where Item supports equality =");
    assert!(check(&good).is_ok(), "{:?}", check(&good).err());
}
#[test]
fn outcome_binding_obligations_follow_branch_completion() {
    let source = "type Issue is either\n  Missing\ndef choose(flag of Bool) ret Int =\n  let result as Outcome of Int because Issue be perfect with 42\n  when flag\n    is true then\n      return when result\n        is perfect with value then\n          yield value\n        is imperfect with reason then\n          yield 0\n    is false then\n      return 0\n";
    assert_eq!(check(source).unwrap_err()[0].code, "E_UNCONSUMED_RESULT");
}
#[test]
fn aliases_are_transparent_and_cycles_are_rejected() {
    assert!(check("alias Count to Int\ndef main() ret Count =\n  return 42\n").is_ok());
    assert_eq!(
        check("alias Left to Right\nalias Right to Left\ndef main() ret Int =\n  return 42\n")
            .unwrap_err()[0]
            .code,
        "E_TYPE"
    );
}
#[test]
fn indexed_iteration_and_lexical_exits_reach_core() {
    let source = "def main() ret Int =\n  for each item with index offset in [1,2,42]\n    when item < 2\n      is true then\n        skip\n      is false then\n        return item\n  return 0\n";
    assert!(check(source).is_ok(), "{:?}", check(source).err());
}

#[test]
fn function_boundaries_report_unavailable_subjects_consistently() {
    for source in [
        "def main() ret Int =\n  let callback be function() ret Int =\n    return it\n  return 42\n",
        "def main() ret Int =\n  let callback be function(left of Int, right of Int) ret Int =\n    return it\n  return 42\n",
    ] {
        let errors = check(source).unwrap_err();
        assert_eq!(errors[0].code, "E_SUBJECT");
        assert_eq!(errors[0].rule, Some("R018"));
        let span = errors[0].labels[0].span.range();
        assert_eq!(&source[span], "it");
    }
}

#[test]
fn shared_inferred_pair_types_stop_before_exponential_materialization() {
    let mut source = String::from("def main() ret Int =\n  let value0 be 42\n");
    for i in 1..24 {
        source.push_str(&format!(
            "  let value{i} be (value{}, value{})\n",
            i - 1,
            i - 1
        ));
    }
    source.push_str("  return 42\n");
    let diagnostics = check(&source).unwrap_err();
    assert_eq!(diagnostics[0].code, "E_LIMIT");
    assert_eq!(diagnostics[0].rule, Some("R015"));
}
#[test]
fn doubled_alias_expansion_is_bounded_before_lowering() {
    let mut source = String::from("alias Type0 to Int\n");
    for i in 1..24 {
        source.push_str(&format!(
            "alias Type{i} to Pair of Type{} and Type{}\n",
            i - 1,
            i - 1
        ));
    }
    source.push_str("def main() ret Int =\n  return 42\n");
    let diagnostics = check(&source).unwrap_err();
    assert_eq!(diagnostics[0].code, "E_LIMIT");
}
#[test]
fn generic_type_fanout_obeys_materialization_limits() {
    let mut source = String::from(
        "def duplicate with any Item(value of Item) ret Pair of Item and Item =\n  return (value, value)\ndef main() ret Int =\n  let value0 be 42\n",
    );
    for i in 1..24 {
        source.push_str(&format!(
            "  let value{i} be call duplicate(value: value{})\n",
            i - 1
        ));
    }
    source.push_str("  return 42\n");
    let diagnostics = check(&source).unwrap_err();
    assert_eq!(diagnostics[0].code, "E_LIMIT");
}

#[test]
fn local_closure_initializers_cannot_capture_uninitialized_cycles() {
    for source in [
        "def main() ret Int =\n  let callback be function() ret Int =\n    return call callback()\n  return 42\n",
        "def main() ret Int =\n  let first be function() ret Int =\n    return call second()\n  let second be function() ret Int =\n    return call first()\n  return 42\n",
    ] {
        assert_eq!(check(source).unwrap_err()[0].code, "E_SCOPE");
    }
}

#[test]
fn prelude_names_require_distinct_local_declarations() {
    let source = "def total(for amount of Int, plus extra of Int) ret Int =\n  return amount+extra\ndef main() ret Int =\n  return 42\n";
    assert_eq!(check(source).unwrap_err()[0].code, "E_SCOPE");
    let source = "def combine amounts(for amount of Int, plus extra of Int) ret Int =\n  return amount+extra\ndef main() ret Int =\n  return call combine amounts(plus: 2, for: 40)\n";
    check(source).unwrap();
}

#[test]
fn every_prelude_function_name_is_reserved_in_scalar_and_functional_sources() {
    for name in [
        "as number",
        "concatenate",
        "as natural",
        "as integer",
        "index",
        "position",
        "as index",
        "as position",
        "size",
        "append",
        "concatenate lists",
        "total",
        "average",
        "minimum",
        "maximum",
        "map outcomes",
        "process sequentially",
    ] {
        for body in ["return 42", "let values be [42]\n  return 42"] {
            let source =
                format!("def {name}() ret Int =\n  return 42\ndef main() ret Int =\n  {body}\n");
            assert_eq!(check(&source).unwrap_err()[0].code, "E_SCOPE", "{name}");
        }
    }
}

fn run(text: &str) -> String {
    let program = check(text).unwrap_or_else(|errors| panic!("{errors:?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap_or_else(|failure| panic!("{failure:?}"))
        .output
}

#[test]
fn default_arguments_run_direct_pipeline_and_function_value_calls() {
    assert_eq!(
        run(include_str!("fixtures/concepts/default-arguments.rava")),
        format!("[{}]\n", ["true"; 9].join(", "))
    );
}

#[test]
fn literal_strings_are_values_without_binding_lookups() {
    let source = "def main() ret String =\n  let literal be literal\"${missing} costs $$5\"\n  return literal\n";
    assert_eq!(run(source), "${missing} costs $$5\n");
}

#[test]
fn collection_values_use_spaced_braces() {
    for (ty, value, expected) in [
        ("Set of Int", "a set of Int with [1, 2]", "set { 1, 2 }\n"),
        ("Set of Int", "a set of Int with []", "set {}\n"),
        (
            "Dictionary of Int to String",
            "a dictionary of Int to String with { 1: \"one\" }",
            "dictionary { 1: \"one\" }\n",
        ),
        (
            "Dictionary of Int to String",
            "a dictionary of Int to String with {}",
            "dictionary {}\n",
        ),
    ] {
        assert_eq!(
            run(&format!("def main() ret {ty} =\n  return {value}\n")),
            expected
        );
    }
}

#[test]
fn temporal_extrema_select_by_exact_nanoseconds() {
    let durations = "def chosen(from delays of List of Duration, expected of Duration, least of Bool) ret Bool =\n  let picked be when least\n    is true then\n      yield call minimum(in: delays)\n    is false then\n      yield call maximum(in: delays)\n  return when picked\n    is present with value then\n      yield value is expected\n    is absent then\n      yield false\ndef main() ret List of Bool =\n  let delays be [2 hours, 1 second, 3 minutes]\n  return [call chosen(from: delays, expected: 1 second, least: true), call chosen(from: delays, expected: 2 hours, least: true), call chosen(from: delays, expected: 2 hours, least: false), call chosen(from: delays, expected: 1 second, least: false)]\n";
    assert_eq!(run(durations), "[true, false, true, false]\n");
    let instants = "def chosen(from instants of List of Instant, expected of Instant, least of Bool) ret Bool =\n  let picked be when least\n    is true then\n      yield call minimum(in: instants)\n    is false then\n      yield call maximum(in: instants)\n  return when picked\n    is present with value then\n      yield value is expected\n    is absent then\n      yield false\ndef main() ret List of Bool =\n  let instants be [call instant(nanoseconds: 5), call instant(nanoseconds: -3), call instant(nanoseconds: 2)]\n  return [call chosen(from: instants, expected: call instant(nanoseconds: -3), least: true), call chosen(from: instants, expected: call instant(nanoseconds: 5), least: true), call chosen(from: instants, expected: call instant(nanoseconds: 5), least: false), call chosen(from: instants, expected: call instant(nanoseconds: -3), least: false)]\n";
    assert_eq!(run(instants), "[true, false, true, false]\n");
}

#[test]
fn empty_temporal_extrema_are_absent() {
    for (element, operation) in [
        ("Duration", "minimum"),
        ("Duration", "maximum"),
        ("Instant", "minimum"),
        ("Instant", "maximum"),
    ] {
        let source = format!(
            "def main() ret Option of {element} =\n  let values as List of {element} be []\n  return call {operation}(in: values)\n"
        );
        assert_eq!(run(&source), "absent\n", "{operation} over {element}");
    }
}

#[test]
fn queries_order_and_aggregate_duration_keys() {
    let sorted = "def main() ret List of Bool =\n  let ascending as List of Duration be from [2 hours, 1 second, 3 minutes] as delay\n    then sort by delay ascending\n  let descending as List of Duration be from [2 hours, 1 second, 3 minutes] as delay\n    then sort by delay descending\n  return [ascending is [1 second, 3 minutes, 2 hours], descending is [2 hours, 3 minutes, 1 second], ascending is [2 hours, 1 second, 3 minutes]]\n";
    assert_eq!(run(sorted), "[true, true, false]\n");
    let aggregated = "def main() ret List of Bool =\n  let least as Option of Duration be from [2 hours, 1 second, 3 minutes] as delay\n    then calculate minimum of delay\n  let greatest as Option of Duration be from [2 hours, 1 second, 3 minutes] as delay\n    then calculate maximum of delay\n  return [least is (present with 1 second), greatest is (present with 2 hours), least is (present with 2 hours)]\n";
    assert_eq!(run(aggregated), "[true, true, false]\n");
}

#[test]
fn nat_arithmetic_is_closed_and_everything_else_is_refused() {
    // Design 117, decision 2: `+` and `*` on two Nats give a Nat.
    let header = "def nat(of value of Int) ret Nat =\n  return when call as natural(value: value)\n    is perfect with n then\n      yield n\n    is imperfect with _ then\n      yield 0\n";
    let main = "def main() ret Int =\n  return 1\n";
    for body in [
        "def f(of count of Nat) ret Nat =\n  return count + 1\n",
        "def f(of count of Nat) ret Nat =\n  return count * count plus 2\n",
        "def f(of count of Nat) ret Int =\n  return call as integer(value: count) - 1\n",
    ] {
        check(&format!("{header}{body}{main}")).unwrap_or_else(|errors| panic!("{body}{errors:?}"));
    }
    for (body, message) in [
        (
            "def f(of count of Nat) ret Nat =\n  return count - 1\n",
            "`-` needs Int or Number; Nat does not provide it.",
        ),
        (
            "def f(of count of Nat) ret Nat =\n  return count minus count\n",
            "`minus` needs Int or Number; Nat does not provide it.",
        ),
        (
            "def f(of count of Nat, by step of Int) ret Nat =\n  return count + step\n",
            "`+` cannot combine Nat with Int.",
        ),
        (
            "def f(of count of Nat) ret Nat =\n  return -count\n",
            "`negation` needs Int or Number; Nat does not provide it.",
        ),
        (
            "def f(of position of Index) ret Index =\n  return position + position\n",
            "`+` needs two values of the same type: Int, Number, Nat, String, Text, Markdown, Html or Ui; Index does not provide it.",
        ),
        (
            "def f(of count of Nat) ret Outcome of Number because ArithmeticIssue =\n  return count / count\n",
            "`/` needs Int or Number; Nat does not provide it.",
        ),
    ] {
        let errors = check(&format!("{header}{body}{main}")).unwrap_err();
        assert_eq!(errors[0].code, "E_TYPE", "{body}");
        assert_eq!(errors[0].message.to_string(), message, "{body}");
        if message.contains("Nat does not provide") {
            assert!(
                errors[0]
                    .notes
                    .iter()
                    .any(|note| note.contains("`as integer`")),
                "{body}{:?}",
                errors[0].notes
            );
        }
    }
}
