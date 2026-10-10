use rava_core::{Operation, Terminator};
use rava_source::{SourceLimit, SourceStore};
fn compile(text: &str) -> Result<rava_core::VerifiedProgram, Vec<rava_source::Diagnostic>> {
    let source = SourceStore::default()
        .add("repeat.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source)
}
fn code(text: &str) -> &'static str {
    compile(text).unwrap_err()[0].code
}

#[test]
fn repeat_header_carries_one_typed_state_parameter() {
    let p=compile("def main() ret Int =\n  return repeat with state be 4\n    when state\n      is 0 then\n        finish with 42\n      otherwise\n        next with state - 1\n").unwrap();
    let f = &p.functions()[0];
    assert_eq!(f.blocks[1].parameters.len(), 1);
    assert_eq!(
        f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| matches!(i.operation, Operation::BeginScope))
            .count(),
        1
    );
    assert_eq!(
        f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .filter(|i| matches!(i.operation, Operation::RenewScope(_)))
            .count(),
        1
    );
    assert!(
        rava_core::allocation_depths(f)
            .unwrap()
            .iter()
            .all(|n| *n <= 1)
    );
}
#[test]
fn local_finish_ends_scope_and_passes_a_live_result() {
    let p=compile("def main() ret Int =\n  let result be repeat with state be 40\n    finish with state\n  return result + 2\n").unwrap();
    let f = &p.functions()[0];
    assert!(
        f.blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .any(|i| matches!(i.operation, Operation::EndScope(_)))
    );
    assert_eq!(*rava_core::allocation_depths(f).unwrap().last().unwrap(), 0);
}
#[test]
fn state_and_result_type_constraints_are_independent() {
    assert!(
        compile(
            "def main() ret String =\n  return repeat with state be 1\n    finish with \"done\"\n"
        )
        .is_ok()
    );
    assert_eq!(
        code("def main() ret Int =\n  return repeat with state be 1\n    next with false\n"),
        "E_TYPE"
    );
    assert_eq!(
        code("def main() ret Int =\n  return repeat with state be 1\n    finish with false\n"),
        "E_TYPE"
    );
}
#[test]
fn repeat_yield_boundary_keeps_nested_match_yields_local() {
    assert_eq!(
        code("def main() ret Int =\n  return repeat with state be 1\n    yield 42\n"),
        "E_EXIT_TARGET"
    );
    assert!(compile("def main() ret Int =\n  return repeat with state be 1\n    let answer be when state\n      is anything then\n        yield 42\n    finish with answer\n").is_ok());
}
#[test]
fn diverging_repeat_has_no_synthetic_local_value() {
    let p =
        compile("def main() ret Int =\n  return repeat with state be ()\n    next with state\n")
            .unwrap();
    assert!(
        p.functions()[0]
            .blocks
            .iter()
            .all(|b| !matches!(b.terminator, Terminator::Return(_)))
    );
}
#[test]
fn repeat_keeps_the_surrounding_subject() {
    assert!(compile("def value(input of Int) ret Int =\n  return repeat with state be 1\n    finish with it\n").is_ok());
    assert_eq!(
        code("def main() ret Int =\n  return repeat with state be 1\n    finish with it\n"),
        "E_SUBJECT"
    );
}
#[test]
fn all_reachable_paths_require_a_control_exit() {
    assert_eq!(
        code("def main() ret Int =\n  return repeat with state be 1\n    perform ()\n"),
        "E_MISSING_RETURN"
    );
    assert_eq!(
        code(
            "def main() ret Int =\n  return repeat with state be 1\n    next with state\n    finish with state\n"
        ),
        "E_UNREACHABLE"
    );
}
#[test]
fn tail_calls_leave_active_scopes_through_native_unwinding() {
    let source = "def count(value of Int) ret Int =\n  return repeat with state be value\n    finish with call count(value: state - 1)\n";
    let p = compile(source).unwrap();
    let f = &p.functions()[0];
    let depths = rava_core::allocation_depths(f).unwrap();
    assert!(
        f.blocks
            .iter()
            .enumerate()
            .any(|(i, b)| depths[i] == 1 && matches!(b.terminator, Terminator::TailCall { .. }))
    );
}
#[test]
fn nested_repeat_finishes_do_not_close_outer_scopes() {
    let source = "def main() ret Int =\n  let result be repeat with state be 20\n    let inner be repeat with state be 22\n      finish with state\n    finish with inner + state\n  return result\n";
    let p = compile(source).unwrap();
    let f = &p.functions()[0];
    let depths = rava_core::allocation_depths(f).unwrap();
    assert!(depths.contains(&2));
    assert_eq!(*depths.last().unwrap(), 0);
}
#[test]
fn next_type_error_identifies_its_value_expression() {
    let text = "def main() ret Int =\r\n  return repeat with state be 1\r\n    next with false\r\n";
    let source = SourceStore::default()
        .add("repeat.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let errors = rava_compiler::compile(&source).unwrap_err();
    assert_eq!(errors[0].code, "E_TYPE");
    assert_eq!(source.slice(errors[0].labels[0].span).unwrap(), "false");
}
