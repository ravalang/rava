use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, OwnershipAction, Reason},
};
const RELEASE: &str = "def release owned(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  when call close stream(stream: resource)\n    is perfect with closed then\n      yield ()\n    is imperfect with reason then\n      yield ()\n  return ()\n\n";
fn source(body: &str) -> std::sync::Arc<rava_source::SourceSnapshot> {
    SourceStore::default()
        .add("ownership.rava", body.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn program(body: &str) -> String {
    format!(
        "{RELEASE}def scenario(stream of Stream of (Int, StreamIssue), flag of Bool) ret Unit requires [FileRead, State] =\n{body}\n  return ()\ndef main() ret Int =\n  return 0\n"
    )
}
fn failure(source: &rava_source::SourceSnapshot) -> rava_source::Diagnostic {
    let diagnostics = rava_compiler::compile(source).unwrap_err();
    assert_eq!(diagnostics[0].code, "E_RESOURCE", "{diagnostics:?}");
    diagnostics[0]
        .explanation
        .as_ref()
        .unwrap()
        .validate()
        .unwrap();
    diagnostics.into_iter().next().unwrap()
}
#[test]
fn transfer_points_to_the_consuming_call_and_retains_the_use() {
    let code = program(
        "  perform call release owned(resource: stream)\n  perform call release owned(resource: stream)",
    );
    let source = source(&code);
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.message.as_ref(),
        "`stream` has already been transferred."
    );
    let evidence = diagnostic.explanation.as_ref().unwrap();
    assert_eq!(evidence.reason, Reason::OwnershipUse);
    let transfer = evidence.facts.iter().find(|fact| matches!(&fact.value, FactValue::Transfer { action: OwnershipAction::Transfer, conditional: false, operation, .. } if operation == "release owned(resource:)" )).unwrap();
    assert_eq!(
        source.slice(transfer.origin.unwrap()).unwrap(),
        "call release owned(resource: stream)"
    );
    assert_eq!(source.slice(diagnostic.labels[0].span).unwrap(), "stream");
    assert!(transfer.origin.unwrap().range().end < diagnostic.labels[0].span.range().start);
    let output = rava_diagnostics::human(
        &diagnostic,
        &rava_diagnostics::Sources::new([source.as_ref()]),
        false,
    );
    assert!(output.starts_with("`stream` has already been transferred.\n"));
    assert!(output.contains("Move this use before the transfer"));
}
#[test]
fn a_recorded_close_is_distinct_from_a_transfer() {
    let code = program(
        "  when call close stream(stream: stream)\n    is perfect with closed then\n      yield ()\n    is imperfect with reason then\n      yield ()\n  perform call release owned(resource: stream)",
    );
    let source = source(&code);
    let diagnostic = failure(&source);
    assert_eq!(diagnostic.message.as_ref(), "`stream` was already closed.");
    let evidence = diagnostic.explanation.as_ref().unwrap();
    assert!(evidence.facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::Transfer {
            action: OwnershipAction::Close,
            conditional: false,
            ..
        }
    )));
    assert!(
        diagnostic
            .notes
            .iter()
            .any(|note| note.contains("before closing"))
    );
    let json = rava_diagnostics::diagnostic_json(
        &rava_diagnostics::Sources::new([source.as_ref()]),
        &diagnostic,
    );
    assert!(json.to_string().contains("\"action\":\"close\""));
}
#[test]
fn branch_transfer_names_its_condition_without_claiming_it_always_happens() {
    let code = program(
        "  when flag\n    is true then\n      perform call release owned(resource: stream)\n      yield ()\n    otherwise\n      yield ()\n  perform call release owned(resource: stream)",
    );
    let source = source(&code);
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.message.as_ref(),
        "`stream` may already have been transferred on this path."
    );
    let evidence = diagnostic.explanation.as_ref().unwrap();
    assert!(evidence.facts.iter().any(|fact| matches!(
        fact.value,
        FactValue::Transfer {
            conditional: true,
            ..
        }
    )));
    assert!(evidence.facts.iter().any(|fact| matches!(&fact.value, FactValue::Control { operation, .. } if operation == "when this arm is selected")));
    assert!(
        diagnostic
            .labels
            .iter()
            .any(|label| source.slice(label.span).unwrap().starts_with("is true"))
    );
}
#[test]
fn aggregate_path_does_not_blame_the_independent_field() {
    let code = format!(
        "{RELEASE}type Owners has\n  left of Stream of (Int, StreamIssue)\n  and right of Stream of (Int, StreamIssue)\ndef scenario(owners of Owners) ret Unit requires [FileRead, State] =\n  perform call release owned(resource: owners.left)\n  perform call release owned(resource: owners.left)\n  perform call release owned(resource: owners.right)\n  return ()\ndef main() ret Int =\n  return 0\n"
    );
    let source = source(&code);
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.message.as_ref(),
        "`owners.left` has already been transferred."
    );
    assert!(
        diagnostic
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| matches!(&fact.value, FactValue::Transfer { path, .. } if path == "left"))
    );
}
#[test]
fn unsettled_local_retains_its_definition_and_actual_return() {
    let source = source(&program("  let saved be stream"));
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.explanation.as_ref().unwrap().reason,
        Reason::OwnershipScope
    );
    assert_eq!(
        diagnostic.message.as_ref(),
        "`saved` still owns a stream at this return."
    );
    assert_eq!(source.slice(diagnostic.labels[0].span).unwrap(), "()");
    assert!(
        diagnostic
            .labels
            .iter()
            .any(|label| source.slice(label.span).unwrap().contains("saved"))
    );
}
#[test]
fn all_saved_owner_failures_have_a_registered_evidence_schema() {
    for json in [
        include_str!("fixtures/resource-ownership.json"),
        include_str!("fixtures/resource-collections.json"),
    ] {
        let cases: serde_json::Value = serde_json::from_str(json).unwrap();
        for case in cases
            .as_array()
            .unwrap()
            .iter()
            .filter(|case| !case["valid"].as_bool().unwrap())
        {
            let source = source(case["source"].as_str().unwrap());
            let diagnostic = failure(&source);
            assert_eq!(
                diagnostic.explanation.as_ref().unwrap().family,
                rava_source::diagnostic::Family::Ownership,
                "{}",
                case["name"]
            );
        }
    }
}
#[test]
fn task_capture_keeps_callback_binding_and_cell_creation_origins() {
    let source = source(include_str!("fixtures/tasks/cell-write-transfer.rava"));
    let diagnostic = failure(&source);
    let evidence = diagnostic.explanation.as_ref().unwrap();
    assert_eq!(evidence.reason, Reason::TaskCapture);
    assert!(
        evidence.facts.iter().any(
            |fact| matches!(&fact.value, FactValue::Binding { name, .. } if name == "payload")
        )
    );
    assert!(evidence.facts.iter().any(
        |fact| matches!(&fact.value, FactValue::Operation(name) if name == "create task-local Cell")
    ));
    assert!(diagnostic.labels.iter().any(|label| {
        source
            .slice(label.span)
            .unwrap()
            .contains("new cell(value: 42")
    }));
}
