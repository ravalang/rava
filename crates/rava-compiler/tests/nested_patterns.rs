//! Nested patterns (Design 117, decision 3): payload and tuple positions hold
//! patterns, and coverage, unreachable arms and names follow the nesting.
use rava_source::{SourceLimit, SourceStore};

fn check(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("nested.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
fn run(text: &str) -> String {
    let program = check(text).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    rava_reference::execute(&program, Default::default())
        .unwrap_or_else(|failure| panic!("{failure:?}"))
        .output
}
fn refused(text: &str) -> rava_source::Diagnostic {
    check(text)
        .err()
        .unwrap_or_else(|| panic!("accepted:\n{text}"))
        .remove(0)
}

const TYPES: &str = "domain Example\ntype Color is either\n  Red\n  or Green\n  or Blue\ntype Issue is either\n  Only with Color\n";

#[test]
fn a_one_case_family_nested_in_imperfect_is_exhaustive() {
    let text = format!(
        "{TYPES}def code(of result of Outcome of Int because Issue) ret Int =\n  return when result\n    is perfect with value then\n      yield value\n    is imperfect with Issue.Only with Color.Red then\n      yield -1\n    is imperfect with Issue.Only with _ then\n      yield -2\ndef main() ret List of Int =\n  return [call code(of: perfect with 7), call code(of: imperfect with Issue.Only with Color.Red), call code(of: imperfect with Issue.Only with Color.Blue)]\n"
    );
    assert_eq!(run(&text), "[7, -1, -2]\n");
}

#[test]
fn a_missing_nested_case_is_named() {
    let text = format!(
        "{TYPES}def f(of value of Option of Color) ret Int =\n  return when value\n    is absent then\n      yield 0\n    is present with Color.Red then\n      yield 1\n    is present with Color.Green then\n      yield 2\ndef main() ret Int =\n  return 1\n"
    );
    let error = refused(&text);
    assert_eq!(error.code, "E_EXHAUSTIVE");
    assert!(error.message.contains("`present with Blue`"), "{error:?}");
    // A pair has no top-level cases, so the whole missing value is named.
    let text = format!(
        "{TYPES}def f(of value of Pair of Color and Bool) ret Int =\n  return when value\n    is (Color.Red, true) then\n      yield 0\n    is (_, false) then\n      yield 1\n    is (Color.Green, _) then\n      yield 2\ndef main() ret Int =\n  return 1\n"
    );
    let error = refused(&text);
    assert_eq!(error.code, "E_EXHAUSTIVE");
    assert!(error.message.contains("`(Blue, true)`"), "{error:?}");
}

#[test]
fn an_arm_covered_by_earlier_nested_arms_is_unreachable() {
    for arms in [
        "    is present with x then\n      yield 1\n    is present with Color.Green then\n      yield 2\n    is absent then\n      yield 0\n",
        "    is present with Color.Red then\n      yield 1\n    is present with Color.Green then\n      yield 2\n    is present with Color.Blue then\n      yield 3\n    is present with _ then\n      yield 4\n    is absent then\n      yield 0\n",
    ] {
        let text = format!(
            "{TYPES}def f(of value of Option of Color) ret Int =\n  return when value\n{arms}def main() ret Int =\n  return 1\n"
        );
        assert_eq!(refused(&text).code, "E_UNREACHABLE", "{arms}");
    }
    // A guarded nested arm covers nothing, so a later arm stays reachable.
    let text = format!(
        "{TYPES}def f(of value of Option of Color) ret Int =\n  return when value\n    is present with c where c is Color.Red then\n      yield 1\n    is present with _ then\n      yield 2\n    is absent then\n      yield 0\ndef main() ret Int =\n  return call f(of: present with Color.Red) + call f(of: present with Color.Blue) * 10\n"
    );
    assert_eq!(run(&text), "21\n");
}

#[test]
fn names_are_bound_once_per_pattern_and_underscore_binds_nothing() {
    let error = refused(
        "domain Example\ndef f(of value of Pair of Int and Int) ret Int =\n  return when value\n    is (x, x) then\n      yield x\ndef main() ret Int =\n  return 1\n",
    );
    assert_eq!(error.code, "E_SCOPE");
    assert_eq!(
        run(
            "domain Example\ndef f(of value of Pair of Int and Int) ret Int =\n  return when value\n    is (_, _) then\n      yield 3\ndef main() ret Int =\n  return call f(of: (1, 2))\n"
        ),
        "3\n"
    );
    let error = refused(
        "domain Example\ndef f(of value of Option of Int) ret Int =\n  return when value\n    is present with _ then\n      yield _\n    is absent then\n      yield 0\ndef main() ret Int =\n  return 1\n",
    );
    assert_eq!(error.code, "E_SCOPE", "{error:?}");
}

#[test]
fn nested_tuples_literals_options_and_guards_select_the_first_match() {
    let text = "domain Example\ndef f(of value of Pair of Int and (Option of Pair of Bool and Int)) ret Int =\n  return when value\n    is (0, absent) then\n      yield 0\n    is (0, present with (true, n)) then\n      yield n\n    is (k, present with (false, n)) where n > k then\n      yield n - k\n    is (k, present with (_, 7)) then\n      yield k + 7\n    is (k, _) then\n      yield k\ndef main() ret List of Int =\n  return [call f(of: (0, absent)), call f(of: (0, present with (true, 5))), call f(of: (2, present with (false, 9))), call f(of: (2, present with (false, 1))), call f(of: (2, present with (true, 7))), call f(of: (3, present with (true, 8))), call f(of: (4, absent))]\n";
    // (2, false, 1) fails the guard and the 7, so it falls through to the last arm.
    assert_eq!(run(text), "[0, 5, 7, 2, 9, 3, 4]\n");
}

#[test]
fn the_subject_is_evaluated_once() {
    // Each evaluation of the subject counts itself in a cell.
    let text = "domain Example\ndef counted(in counter of Cell of (Int)) ret Option of Pair of Int and Int requires [State] =\n  perform call write cell(to: counter, value: call read cell(from: counter) + 1)\n  return present with (1, 2)\ndef main(state state of State) ret Pair of Int and Int requires [State] =\n  let counter be call new cell(value: 0, using: state)\n  let chosen be when call counted(in: counter)\n    is present with (2, _) then\n      yield 2\n    is present with (1, 3) then\n      yield 3\n    is present with (1, y) then\n      yield y\n    is present with _ then\n      yield -1\n    is absent then\n      yield 0\n  return (chosen, call read cell(from: counter))\n";
    let program = check(text).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let execution = rava_reference::execute_with_requests(
        &program,
        Default::default(),
        vec![rava_host::Request {
            file_policy: None,
            provider: None,
            name: "state".into(),
            kind: rava_host::Kind::State,
            root: None,
            maximum: 1,
            persistence: rava_host::Persistence::Accepted,
        }],
    )
    .unwrap_or_else(|failure| panic!("{failure:?}"));
    assert_eq!(execution.output, "(2, 1)\n");
}

#[test]
fn pattern_nesting_is_bounded() {
    let mut pattern = "x".to_owned();
    for _ in 0..200 {
        pattern = format!("present with {pattern}");
    }
    let text = format!(
        "domain Example\ndef f(of value of Int) ret Int =\n  return when value\n    is {pattern} then\n      yield 1\ndef main() ret Int =\n  return 1\n"
    );
    let error = refused(&text);
    assert_eq!(error.code, "E_LIMIT", "{error:?}");
}

#[test]
fn a_nested_underscore_cannot_discard_an_owner() {
    let error = refused(
        "domain Example\ndef f(of value of Option of Stream of (Int, StreamIssue)) ret Int requires [State, FileRead] =\n  return when value\n    is present with _ then\n      yield 1\n    is absent then\n      yield 0\ndef main() ret Int =\n  return 1\n",
    );
    assert_eq!(error.code, "E_RESOURCE");
    assert_eq!(
        error.message.to_string(),
        "This part of the pattern discards a stream owner."
    );
}

#[test]
fn the_editor_lists_every_name_a_nested_pattern_binds() {
    let text = "domain Example\ndef f(of value of Option of Pair of Int and (Option of Int)) ret Int =\n  return when value\n    is present with (first, present with second) then\n      yield first + second\n    is present with (only, _) then\n      yield only\n    is absent then\n      yield 0\n";
    let source = SourceStore::default()
        .add("editor.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let module = rava_syntax::parse(&source).unwrap();
    let symbols = rava_compiler::editor::symbols(&module, text.len());
    for name in ["first", "second", "only"] {
        let symbol = symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .unwrap_or_else(|| panic!("{name}"));
        let at = text
            .find(&format!("{name},"))
            .or_else(|| text.find(&format!("{name})")));
        assert_eq!(symbol.span.range().start, at.unwrap(), "{name}");
    }
    assert!(!symbols.iter().any(|symbol| symbol.name == "_"));
}
