use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{Knowledge, Reason, ValidationResult, ValidationScope},
};
fn source(text: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("partial.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
const GOOD: &str =
    "def intact(value of Int, factor of Int) ret Int =\n  return value times facto\n";
#[test]
fn broken_signatures_keep_independent_functions_and_scoped_hints() {
    let s = source(&format!(
        "def broken(value of Missing) ret Int =\n  return value\ndef dependent() ret Int =\n  return call broken(value: 1)\n{GOOD}"
    ));
    let diagnostics = rava_compiler::compile(&s).unwrap_err();
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.explanation.as_ref().unwrap().reason == Reason::UnknownType)
    );
    let hint = diagnostics
        .iter()
        .find(|d| d.explanation.as_ref().unwrap().reason == Reason::UnknownBinding)
        .unwrap();
    let e = hint.explanation.as_ref().unwrap();
    assert!(
        e.proposals
            .iter()
            .any(|p| p.edits[0].replacement == "factor")
    );
    assert_eq!(
        e.proposals[0].validation,
        Some((ValidationScope::EnclosingBody, ValidationResult::Checked))
    );
}
#[test]
fn invalid_record_dependencies_report_the_cause_once_and_keep_independent_errors() {
    let s = source(&format!(
        "type Wrapper has\n  item of Broken\ntype Broken has\n  item of Missing\ndef dependent(value of Wrapper) ret Wrapper =\n  return value\n{GOOD}"
    ));
    let report = rava_compiler::analyze(&s);
    assert_eq!(report.diagnostics.len(), 2, "{:?}", report.diagnostics);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("factor"))
    );
    assert!(rava_compiler::compile(&s).is_err());
}
#[test]
fn duplicate_function_signatures_are_unavailable_to_dependent_uses() {
    let s = source(&format!(
        "def broken() ret Int =\n  return 1\ndef broken() ret Bool =\n  return true\ndef dependent() ret Int =\n  return call broken()\n{GOOD}"
    ));
    let report = rava_compiler::analyze(&s);
    assert_eq!(report.diagnostics.len(), 2, "{:?}", report.diagnostics);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.explanation.as_ref().unwrap().reason == Reason::DuplicateDeclaration)
    );
}
#[test]
fn independent_rules_and_functions_continue_after_a_failed_rule() {
    let s = source(&format!(
        "rule first for Int =\n  1\nrule second for Int =\n  missing\n{GOOD}"
    ));
    let report = rava_compiler::analyze(&s);
    assert_eq!(report.diagnostics.len(), 3, "{:?}", report.diagnostics);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.message.contains("factor"))
    );
}
#[test]
fn partial_binding_status_follows_holes_instead_of_the_whole_file() {
    let s = source(
        "def damaged(value of Int) ret Int =\n  let missing be value times\n  let copied be missing\n  let known be 42\n  return known\ndef intact() ret Int =\n  let answer be 42\n  return answer\n",
    );
    let report = rava_compiler::analyze(&s);
    let status = |name| {
        report
            .bindings
            .iter()
            .find(|(span, _, _)| s.slice(*span).unwrap() == name)
            .unwrap()
            .2
    };
    assert_eq!(status("missing"), Knowledge::Incomplete);
    assert_eq!(status("copied"), Knowledge::Incomplete);
    assert_eq!(status("known"), Knowledge::Established);
    assert_eq!(status("answer"), Knowledge::Established);
}
#[test]
fn large_sources_stop_speculation_before_copying_and_parsing_each_candidate() {
    let s = source(&format!("{}{GOOD}", "# context\n".repeat(2000)));
    let ds = rava_compiler::compile(&s).unwrap_err();
    let e = ds[0].explanation.as_ref().unwrap();
    assert!(e.assistance_truncated);
    assert!(e.assistance_work <= 50_000);
    assert!(!e.proposals.is_empty());
    assert!(
        e.proposals
            .iter()
            .all(|p| p.validation
                == Some((ValidationScope::Constraint, ValidationResult::Incomplete)))
    );
}

#[test]
fn independent_constraints_and_outcome_obligations_survive_another_error() {
    let s = source(
        "def first() ret Int =\n  return missing\ndef numeric() ret Bool =\n  return true plus false\ndef pending() ret Int =\n  let ratio be 6 divided by 2\n  return 0\n",
    );
    let ds = rava_compiler::analyze(&s).diagnostics;
    assert!(ds.iter().any(|d| d.code == "E_SCOPE"), "{ds:?}");
    assert!(ds.iter().any(|d| d.code == "E_TYPE"), "{ds:?}");
    assert!(ds.iter().any(|d| d.code == "E_UNCONSUMED_RESULT"), "{ds:?}");
}

#[test]
fn ownership_is_checked_in_intact_bodies_with_independent_damage() {
    let s = source(
        "def broken() ret Int =\n  return missing\ndef release(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  when call close stream(stream: resource)\n    is perfect with closed then\n      yield ()\n    is imperfect with reason then\n      yield ()\n  return ()\ndef bad(stream of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  perform call release(resource: stream)\n  perform call release(resource: stream)\n  return ()\n",
    );
    let ds = rava_compiler::analyze(&s).diagnostics;
    assert!(ds.iter().any(|d| d.code == "E_SCOPE"), "{ds:?}");
    assert!(
        ds.iter().any(|d| d
            .explanation
            .as_ref()
            .is_some_and(|e| e.reason == Reason::OwnershipUse)),
        "{ds:?}"
    );
}

#[test]
fn suggestions_use_the_same_function_effect_coercion_as_ordinary_calls() {
    let s = source(
        "def accept(using task of Function(value of Int) ret (Int) requires [Network]) ret Int =\n  return 42\ndef main() ret Int =\n  let callback be function(value of Int) ret Int =\n    return value\n  return call accept(using: callbac)\n",
    );
    let ds = rava_compiler::compile(&s).unwrap_err();
    let hint = ds
        .iter()
        .find(|d| {
            d.explanation
                .as_ref()
                .is_some_and(|e| e.reason == Reason::UnknownBinding)
        })
        .unwrap();
    let e = hint.explanation.as_ref().unwrap();
    assert!(
        e.proposals
            .iter()
            .any(|p| p.edits[0].replacement == "callback"
                && p.validation
                    == Some((ValidationScope::EnclosingBody, ValidationResult::Checked))),
        "{e:?}"
    );
}
