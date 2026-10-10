use rava_diagnostics::native::{EncodeError, MAX_BYTES, Site, Source, Table};
use rava_source::{SourceLimit, SourceStore};
#[test]
fn metadata_validation_and_measured_encoding_limits_are_distinct() {
    let invalid = Table {
        version: 2,
        ..Table::default()
    };
    assert!(matches!(
        invalid.encode_checked(),
        Err(EncodeError::Invalid(_))
    ));
    let source = SourceStore::default()
        .add(
            "native.rava",
            "x".repeat(4096).as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let site = Site {
        source: 0,
        bytes: 0..1,
        start: source.position(0).unwrap().into(),
        end: source.position(1).unwrap().into(),
        operation: "read literal".into(),
        excerpt: rava_diagnostics::locate(&source, source.span(0..1).unwrap()).unwrap(),
    };
    let table = Table {
        version: 1,
        sources: vec![Source {
            name: "native.rava".into(),
            file_id: source.file().number(),
            revision: 0,
            hash: "0".repeat(64),
            bytes: 4096,
        }],
        sites: vec![site; 4096],
    };
    assert!(
        matches!(table.encode_checked(), Err(EncodeError::Limit { maximum: MAX_BYTES, observed }) if observed > MAX_BYTES)
    );
}

#[test]
fn pooled_operations_have_a_bounded_decoded_identity_size() {
    let mut wire = serde_json::json!({
        "version": 2,
        "sources": [{"name":"a.rava","file_id":1,"revision":0,"hash":"0".repeat(64),"bytes":1}],
        "operations": ["x".repeat(4096)],
        "sites": []
    });
    let site = serde_json::json!([
        [0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 0],
        [1, "x", 0, 1, 0, 0],
        null
    ]);
    wire["sites"] = vec![site; 4096].into();
    let bytes = serde_json::to_vec(&wire).unwrap();
    assert!(bytes.len() < MAX_BYTES);
    assert!(Table::decode(&bytes).unwrap_err().contains("Expanded"));
}
