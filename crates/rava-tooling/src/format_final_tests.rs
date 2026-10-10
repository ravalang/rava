//! Exercise the second generated layout's admission separately from the first.
use super::*;
use rava_source::{SourceLimit, SourceStore};

fn compact_lists(count: usize) -> String {
    let values = ["1"; 30].join(",");
    let mut text = String::from("def main() ret Int =\n");
    for index in 0..count {
        // Fixed-width names keep every line on the same side of the width bound.
        text.push_str(&format!("  let t{index:04} be [{values}]\n"));
    }
    text.push_str("  return 42\n");
    text
}

#[test]
fn second_layout_overflow_is_rejected_with_original_source_locations() {
    // The original compact list fits in 100 columns. Pass one inserts comma
    // spaces while using the original group's width, so it remains flat. Pass
    // two sees the expanded width and breaks each list, adding lexer tokens.
    let mut store = SourceStore::default();
    store
        .add("unrelated.rava", b"", SourceLimit::default())
        .unwrap();
    let original = store
        .add(
            "second-layout.rava",
            compact_lists(2100).as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    rava_syntax::parse(&original).unwrap();
    let first = format_once(&original, FormatOptions::canonical()).unwrap();
    assert!(first.changed);
    assert!(
        first
            .text
            .contains(&format!("  let t0000 be [{}]\n", ["1"; 30].join(", ")))
    );
    let first_source = SourceStore::default()
        .add("first.rava", first.text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_syntax::parse(&first_source).unwrap();
    let first_tokens = rava_syntax::lex(&first_source).unwrap();
    assert!(first_tokens.len() < rava_syntax::MAX_TOKENS);

    let second = format_once(&first_source, FormatOptions::canonical()).unwrap();
    assert!(second.changed);
    assert!(second.text.contains("  let t0000 be [\n    1,\n"));
    let second_source = SourceStore::default()
        .add(
            "second.rava",
            second.text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let limit = rava_syntax::lex(&second_source).unwrap_err();
    assert_eq!(limit.code, "E_LIMIT");

    let errors = format(&original, FormatOptions::canonical()).unwrap_err();
    assert_eq!(errors.len(), 1);
    let error = &errors[0];
    assert_eq!(error.code, "E_FORMAT");
    assert!(!error.labels.is_empty());
    for label in &error.labels {
        original.slice(label.span).unwrap();
    }
    let explanation = error.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    for fact in &explanation.facts {
        if let Some(origin) = fact.origin {
            original.slice(origin).unwrap();
        }
    }
    let sources = rava_diagnostics::Sources::new([original.as_ref()]);
    let diagnostic = rava_diagnostics::diagnostic_json(&sources, error);
    assert_eq!(diagnostic["source"], "second-layout.rava");
    assert_eq!(diagnostic["labels"][0]["line"], 1);
}
