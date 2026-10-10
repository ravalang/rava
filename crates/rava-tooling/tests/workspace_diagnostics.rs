use rava_source::diagnostic::{FactValue, Reason};
use rava_tooling::workspace::{ToolingWorkspace, path_from_uri};

#[test]
fn formatting_limit_keeps_current_buffer_coordinates_and_returns_no_edits() {
    let uri = format!("file:///tmp/rava-format-limit-{}.rava", std::process::id());
    let mut workspace = ToolingWorkspace::default();
    workspace
        .open(&uri, 1, "def main() ret Int =\n  return 42\n")
        .unwrap();
    let mut text = String::from("def main() ret Int =\n");
    for i in 0..5 {
        text.push_str(&format!("  let a{i} be [{}]\n", vec!["1"; 14000].join(",")));
    }
    text.push_str("  return 42\n");
    workspace.change(&uri, 2, &text).unwrap();
    let error = workspace.format(&uri).unwrap_err();
    assert_eq!(
        error.diagnostics[0].explanation.as_ref().unwrap().reason,
        Reason::FormatOutput
    );
    let current = workspace.source(&uri).unwrap();
    for label in &error.diagnostics[0].labels {
        current.slice(label.span).unwrap();
    }
    let diagnostics = error.lsp_diagnostics(&uri);
    assert_eq!(diagnostics[&uri][0]["range"]["start"]["line"], 0);
    assert_eq!(diagnostics[&uri][0]["range"]["start"]["character"], 0);
    assert_eq!(current.text(), text);
    assert_eq!(workspace.documents()[&uri].version, 2);
}

#[test]
fn workspace_uri_state_version_and_cache_limits_keep_their_requirements() {
    for uri in [
        "relative",
        "https://example.test/a",
        "file:///tmp/a.rava?revision=1",
    ] {
        let error = path_from_uri(uri).unwrap_err();
        let d = &error.diagnostics[0];
        d.explanation.as_ref().unwrap().validate().unwrap();
        assert_eq!(d.explanation.as_ref().unwrap().reason, Reason::WorkspaceUri);
        assert!(d.labels.is_empty());
    }
    let uri = format!(
        "file:///tmp/rava-workspace-evidence-{}.rava",
        std::process::id()
    );
    let mut workspace = ToolingWorkspace::default();
    let closed = workspace.close(&uri).unwrap_err();
    assert_eq!(
        closed.diagnostics[0].explanation.as_ref().unwrap().reason,
        Reason::WorkspaceState
    );
    closed.diagnostics[0]
        .explanation
        .as_ref()
        .unwrap()
        .validate()
        .unwrap();
    workspace
        .open(&uri, 7, "def main() ret Int =\n  return 42\n")
        .unwrap();
    let error = workspace.change(&uri, 6, "damaged").unwrap_err();
    let e = error.diagnostics[0].explanation.as_ref().unwrap();
    assert_eq!(e.reason, Reason::WorkspaceVersion);
    e.validate().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::Bounds { minimum: Some(n), observed, .. } if n == "8" && observed == "6")));
    assert_eq!(workspace.documents()[&uri].version, 7);
    assert!(
        workspace.documents()[&uri]
            .source
            .text()
            .contains("return 42")
    );
    let error = ToolingWorkspace::with_cache_limits(1025, 1).err().unwrap();
    assert_eq!(
        error.diagnostics[0].explanation.as_ref().unwrap().reason,
        Reason::WorkspaceLimit
    );
}

#[test]
fn missing_snapshot_location_remains_an_editor_operation_failure() {
    let error = rava_tooling::failure::WorkspaceError::requirement(
        Reason::WorkspaceLocation,
        "file:///tmp/source.rava",
        "locate the formatting replacement",
        "The replacement must belong to the current immutable source snapshot.",
    );
    error.diagnostics[0]
        .explanation
        .as_ref()
        .unwrap()
        .validate()
        .unwrap();
    let data = error.json();
    assert_eq!(data[0]["explanation"]["reason"], "tools.workspace_location");
    assert!(data[0]["labels"].as_array().unwrap().is_empty());
    assert!(
        error
            .to_string()
            .contains("current immutable source snapshot")
    );
}
#[test]
fn cached_formatter_errors_preserve_their_source_revision_and_all_evidence() {
    let uri = format!(
        "file:///tmp/rava-format-revision-evidence-{}.rava",
        std::process::id()
    );
    let mut workspace = ToolingWorkspace::default();
    workspace
        .open(&uri, 1, "# café 🌱\r\ndef main(\r\n")
        .unwrap();
    let error = workspace.format(&uri).unwrap_err();
    assert!(!error.diagnostics.is_empty());
    assert_eq!(error.sources.len(), 1);
    for d in &error.diagnostics {
        d.explanation.as_ref().unwrap().validate().unwrap();
    }
    let data = error.json();
    assert!(
        data[0]["labels"][0]["source"]
            .as_str()
            .unwrap()
            .ends_with(".rava")
    );
    assert!(!data[0]["labels"][0]["revision"].is_null());
    assert_eq!(data, workspace.format(&uri).unwrap_err().json());
    workspace
        .change(&uri, 2, "def main() ret Int =\n  return 42\n")
        .unwrap();
    assert!(workspace.format(&uri).is_ok());
    assert_eq!(error.json(), data);
}

#[test]
fn editor_messages_escape_controls_without_losing_multiline_guidance() {
    let mut d = rava_source::Diagnostic::error("E_IO", "file \u{1b}[2J");
    d.notes.push("first line\nsecond line".into());
    let message = rava_diagnostics::message(&d);
    assert!(!message.contains('\u{1b}'));
    assert!(message.contains("\\u{1b}[2J"));
    assert!(message.contains("first line\nsecond line"));
}
