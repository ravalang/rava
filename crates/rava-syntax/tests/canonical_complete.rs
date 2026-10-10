use rava_source::{SourceLimit, SourceStore};
use std::{fs, path::PathBuf};
fn check(text: &str) -> Result<(), String> {
    let source = SourceStore::default()
        .add("canonical.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let parsed = rava_syntax::parse(&source).map_err(|d| format!("{d:?}"))?;
    let rebuilt: String = parsed
        .tokens
        .iter()
        .filter(|t| !t.span.range().is_empty())
        .map(|t| source.slice(t.span).unwrap())
        .collect();
    assert_eq!(rebuilt, text);
    Ok(())
}
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/spec/v0.1")
}
#[test]
fn all_twenty_examples_and_eight_specification_fences() {
    let mut count = 0;
    for entry in fs::read_dir(root().join("examples")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "rava") {
            let text = fs::read_to_string(&path).unwrap();
            for newline in ["\n", "\r\n", "\r"] {
                check(&text.replace('\n', newline))
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            count += 1;
        }
    }
    assert_eq!(count, 20);
    let spec = fs::read_to_string(root().join("SPECIFICATION.md")).unwrap();
    let fences: Vec<_> = spec
        .split("```rava\n")
        .skip(1)
        .map(|s| s.split("```").next().unwrap())
        .collect();
    assert_eq!(fences.len(), 8);
    for (i, text) in fences.iter().enumerate() {
        check(text).unwrap_or_else(|e| panic!("fence {i}: {e}"));
    }
}
#[test]
fn canonical_syntax_negatives() {
    for entry in fs::read_dir(root().join("conformance/syntax-negative")).unwrap() {
        let path = entry.unwrap().path();
        assert!(
            check(&fs::read_to_string(&path).unwrap()).is_err(),
            "{}",
            path.display()
        );
    }
}
#[test]
fn canonical_lexical_corpus() {
    let cases: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("conformance/lexical-cases.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cases.as_array().unwrap().len(), 22);
    for case in cases.as_array().unwrap() {
        assert_eq!(
            check(case["source"].as_str().unwrap()).is_ok(),
            case["accept"].as_bool().unwrap(),
            "{}",
            case["name"]
        );
    }
}
