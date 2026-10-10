use super::*;
use rava_source::{SourceLimit, SourceStore};

fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
    SourceStore::default()
        .add("original.rava", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
#[test]
fn complete_syntax_admits_its_exact_heap_and_traversal_peak() {
    let source = source(
        "domain App\npublic def answer() ret Json =\n  return json\"\"\"{\"value\":42}\"\"\"\n",
    );
    let module = rava_syntax::parse_complete(&source).unwrap();
    let receipt = complete_syntax_receipt(&module, &source, 1 << 25).unwrap();
    assert!(
        receipt.heap_bytes
            > module.module().tokens.capacity() * std::mem::size_of::<rava_syntax::Token>()
    );
    assert!(receipt.peak_bytes >= receipt.heap_bytes);
    let exact = complete_syntax_receipt(&module, &source, receipt.peak_bytes).unwrap();
    assert_eq!(exact.heap_bytes, receipt.heap_bytes);
    assert_eq!(
        complete_syntax_receipt(&module, &source, receipt.peak_bytes - 1)
            .err()
            .unwrap()
            .code,
        "E_LIMIT"
    );
    // A clone shares the exact backing bytes and remains a valid original authority.
    complete_syntax_receipt(&module, &source.as_ref().clone(), receipt.peak_bytes).unwrap();
}
#[test]
fn equal_text_from_another_snapshot_cannot_exclude_shared_storage() {
    let first = source("domain App\npublic def answer() ret Int =\n  return 42\n");
    let other = source(first.text());
    let module = rava_syntax::parse_complete(&first).unwrap();
    let error = complete_syntax_receipt(&module, &other, 1 << 25)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    assert!(
        error
            .labels
            .iter()
            .all(|label| other.slice(label.span).is_ok())
    );
}

#[test]
fn deep_parsed_expressions_keep_the_bounded_storage_walk() {
    let mut previous = 0;
    for depth in [1, 32, 126] {
        let text = format!(
            "domain App\npublic def answer() ret Int =\n  return 1{}\n",
            " plus 1".repeat(depth)
        );
        let source = source(&text);
        let module = rava_syntax::parse_complete(&source).unwrap();
        let receipt = complete_syntax_receipt(&module, &source, 1 << 25).unwrap();
        assert!(receipt.heap_bytes > previous);
        previous = receipt.heap_bytes;
        assert_eq!(
            complete_syntax_receipt(&module, &source, receipt.peak_bytes)
                .unwrap()
                .heap_bytes,
            receipt.heap_bytes
        );
        assert_eq!(
            complete_syntax_receipt(&module, &source, receipt.peak_bytes - 1)
                .err()
                .unwrap()
                .code,
            "E_LIMIT"
        );
    }
    let source = source(&format!(
        "domain App\npublic def answer() ret Int =\n  return 1{}\n",
        " plus 1".repeat(127)
    ));
    let errors = rava_syntax::parse_complete(&source).err().unwrap();
    assert_eq!(errors[0].code, "E_LIMIT");
}
