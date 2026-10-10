use rava_compiler::standard::StandardContext;
use rava_tooling::{
    metadata,
    workspace::{Position, ToolingWorkspace, uri_from_path},
};
use std::sync::Arc;

fn workspace() -> (ToolingWorkspace, String) {
    let uri = uri_from_path(
        &std::env::temp_dir().join(format!("rava-metadata-editor-{}.rava", std::process::id())),
    )
    .unwrap();
    (
        ToolingWorkspace::with_standard_context(StandardContext::from_root("/unused-standard")),
        uri,
    )
}
#[test]
fn metadata_errors_are_separate_and_edits_replace_export_and_source_map() {
    let (mut workspace, uri) = workspace();
    let invalid = "## @rava 2\npublic def answer() ret Int =\n  return 42\n";
    workspace.open(&uri, 1, invalid).unwrap();
    let first = workspace.analyze(&uri).unwrap();
    assert!(first.successful);
    assert!(first.diagnostics.values().all(Vec::is_empty));
    assert!(!first.semantic_json().to_string().contains("E_METADATA"));
    let diagnostics = metadata::editor::diagnostics(&first, &uri);
    assert_eq!(diagnostics[&uri][0]["source"], "rava-metadata");
    assert_eq!(diagnostics[&uri][0]["code"], "E_METADATA");
    assert_eq!(diagnostics[&uri][0]["range"]["start"]["line"], 0);
    let valid = "## @rava 1\n## Café <script>example</script>.\npublic def answer() ret Int =\n  return 42\ndef main() ret Int =\n  return call answer()\n";
    workspace.change(&uri, 2, valid).unwrap();
    let next = workspace.analyze(&uri).unwrap();
    assert!(next.successful);
    assert!(metadata::editor::diagnostics(&next, &uri).is_empty());
    assert!(!Arc::ptr_eq(&first, &next));
    let export = next.metadata().unwrap();
    assert_eq!(export.document()["tests"], serde_json::json!([]));
    let repeated = workspace.analyze(&uri).unwrap();
    assert!(Arc::ptr_eq(&next, &repeated));
    assert_eq!(
        next.metadata().unwrap().digest(),
        repeated.metadata().unwrap().digest()
    );
    let hover = next.hover(
        &uri,
        Position {
            line: 5,
            character: 15,
        },
    );
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.contains("Int"));
    assert!(
        text.contains("Café &lt;script&gt;example&lt;/script&gt;"),
        "{hover}"
    );
    assert!(first.metadata().is_err());
}

#[test]
fn metadata_local_views_retain_private_prose_only_for_resolved_local_declarations() {
    let (mut workspace, uri) = workspace();
    let source = "## @rava 1\n## Private helper documentation.\ndef helper() ret Bool =\n  return true\ndef main() ret Bool =\n  return call helper()\n";
    workspace.open(&uri, 1, source).unwrap();
    let analysis = workspace.analyze(&uri).unwrap();
    let hover = analysis.hover(
        &uri,
        Position {
            line: 5,
            character: 15,
        },
    );
    assert!(
        hover["contents"]["value"]
            .as_str()
            .unwrap()
            .contains("Private helper documentation.")
    );
    let symbol = analysis.metadata().unwrap().document()["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["key"]["name"] == serde_json::json!(["helper"]))
        .unwrap();
    assert_eq!(symbol["visibility"], "private");
}
