//! The implemented semantic corpus follows its canonical diagnostic expectations.
use rava_source::{SourceLimit, SourceStore};
#[test]
fn all_semantic_fixtures_retain_their_classification() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/spec/v0.1");
    let rows: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("conformance/static-expectations.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 31);
    for row in rows.as_array().unwrap() {
        let path = root.join(row["path"].as_str().unwrap());
        let text = std::fs::read(&path).unwrap();
        let source = SourceStore::default()
            .add(path.to_string_lossy(), &text, SourceLimit::default())
            .unwrap();
        let diagnostics = rava_compiler::compile(&source).unwrap_err();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.code == row["expected_diagnostic"].as_str().unwrap()),
            "{}: {diagnostics:?}",
            path.display()
        );
        for d in diagnostics {
            for label in d.labels {
                source.slice(label.span).unwrap();
            }
        }
    }
}
