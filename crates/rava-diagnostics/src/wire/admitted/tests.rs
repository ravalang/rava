use super::*;
use crate::{Sources, wire};
use rava_source::{Diagnostic, Label, SourceLimit, SourceStore, diagnostic::*};

fn parity(bytes: &[u8]) {
    let old = wire::decode_value(bytes, MAX_ENCODED_BYTES);
    let new = AdmittedValue::decode(bytes, MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES);
    match (old, new) {
        (Ok(old), Ok(new)) => assert_eq!(&old, new.value()),
        (Err(WireError::Malformed), Err(AdmittedWireError::Wire(WireError::Malformed))) => {}
        (old, new) => panic!("decoder parity: {old:?} / {new:?}"),
    }
}
#[test]
fn primitive_escaped_duplicate_and_numeric_grammar_matches_existing_decoder() {
    for bytes in [
        "null",
        "true",
        "false",
        "[]",
        "{}",
        "\"\"",
        "\"Ana\\nÅ\\u0041\"",
        "[0,-1,18446744073709551615,-9223372036854775808,1.25,1e100]",
        "18446744073709551616",
        "-9223372036854775809",
        "1e400",
        "-0.0",
        r#"{"a":0,"\u0061":1}"#,
        r#"{"nested":{"x":[],"x":{}}}"#,
        r#"{"\uD834\uDD1E":"🎵","empty":[],"object":{}}"#,
        "",
        "{",
        "[",
        "[true,]",
        "01",
        "1 2",
        "null trailing",
        "{1:0}",
        r#""\uD800""#,
        "[[false], {\"a\": [true]}]",
    ] {
        parity(bytes.as_bytes());
    }
    parity(&[b'"', 0xff, b'"']);
}
#[test]
fn recursion_boundary_matches_the_pinned_parser() {
    for depth in [1, 64, 126, 127, 128, 129, 200] {
        parity(format!("{}null{}", "[".repeat(depth), "]".repeat(depth)).as_bytes());
        parity(format!("{}null{}", "{\"a\":".repeat(depth), "}".repeat(depth)).as_bytes());
    }
}
#[test]
fn complete_schema_diagnostic_and_both_terminal_versions_match() {
    let mut store = SourceStore::default();
    let source = store
        .add(
            "messages.rava",
            b"def main() ret Int =\n  return 42\n",
            SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(29..31).unwrap();
    let mut diagnostic = Diagnostic::at("E_TEST", "R001", "A useful diagnostic.", at);
    diagnostic.labels.push(Label {
        span: at,
        message: "related origin".into(),
        primary: false,
    });
    let mut explanation = Explanation::new(Reason::LibraryFailure);
    explanation.fact(FactValue::Operation("check".into()), Some(at));
    diagnostic.explanation = Some(Box::new(explanation));
    let sources = Sources::new([source.as_ref()]);
    let bytes = wire::encode_diagnostic(&sources, &diagnostic, MAX_ENCODED_BYTES).unwrap();
    parity(&bytes);
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    for version in [1, 2] {
        let mut frame = serde_json::json!({"schema":"rava.test-result","version":version,
            "export_digest":"a".repeat(64),"test":{"name":"a test"},"assertion":"failed","diagnostics":[value.clone()]});
        if version == 2 {
            frame["identity_profile"] = "resolved-v2".into();
            frame["snapshot"] = "b".repeat(64).into();
        }
        parity(&serde_json::to_vec(&frame).unwrap());
    }
}
#[test]
fn exact_wire_and_metadata_limits_include_nonzero_caller_baselines() {
    let bytes = format!("\"{}\"", "x".repeat(MAX_ENCODED_BYTES - 2));
    let value = AdmittedValue::decode(bytes.as_bytes(), MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES)
        .unwrap();
    let peak = value.peak_metadata_bytes();
    assert!(peak > value.metadata_bytes());
    for _ in 0..3 {
        let caller = MAX_CONFIGURATION_BYTES - peak;
        let exact = AdmittedValue::decode(
            bytes.as_bytes(),
            MAX_ENCODED_BYTES,
            MAX_CONFIGURATION_BYTES - caller,
        )
        .unwrap();
        assert_eq!(exact.metadata_bytes(), value.metadata_bytes());
        match AdmittedValue::decode(bytes.as_bytes(), MAX_ENCODED_BYTES, peak - 1).unwrap_err() {
            AdmittedWireError::Limit(limit) => {
                assert_eq!(limit.maximum, peak - 1);
                assert_eq!(limit.observed, peak);
            }
            error => panic!("{error:?}"),
        }
    }
    assert_eq!(
        AdmittedValue::decode(bytes.as_bytes(), bytes.len() - 1, MAX_CONFIGURATION_BYTES)
            .unwrap_err(),
        AdmittedWireError::Wire(WireError::Limit)
    );
    assert_eq!(
        AdmittedValue::decode(&vec![b'x'; MAX_ENCODED_BYTES + 1], usize::MAX, 0).unwrap_err(),
        AdmittedWireError::Wire(WireError::Limit)
    );
    assert!(matches!(
        AdmittedValue::decode(b"null", MAX_ENCODED_BYTES, 0),
        Err(AdmittedWireError::Limit(_))
    ));
}
#[test]
fn nested_arrays_keep_old_new_and_child_owners_live_during_growth() {
    let mut budget = Budget::new(MAX_CONFIGURATION_BYTES);
    let mut array = ArrayBuilder(Vec::new());
    for _ in 0..4 {
        array
            .push::<serde_json::Error>(Value::Null, &mut budget)
            .unwrap();
    }
    let old = array.0.capacity();
    let child = budget.text::<serde_json::Error>(&"x".repeat(512)).unwrap();
    let retained_before = budget.used;
    array
        .push::<serde_json::Error>(Value::String(child), &mut budget)
        .unwrap();
    assert_eq!(
        budget.peak,
        retained_before + array.0.capacity() * size_of::<Value>()
    );
    assert_eq!(budget.used, budget.peak - old * size_of::<Value>());
    let bytes = b"[[0,1,2,3,[0,1,2,3,4]], [1,2,3,4,5,6,7,8,9], []]";
    let value = AdmittedValue::decode(bytes, MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES).unwrap();
    assert_eq!(
        value.value(),
        &wire::decode_value(bytes, MAX_ENCODED_BYTES).unwrap()
    );
    assert!(matches!(
        AdmittedValue::decode(bytes, MAX_ENCODED_BYTES, value.peak_metadata_bytes() - 1),
        Err(AdmittedWireError::Limit(_))
    ));
}
#[test]
fn large_map_splits_retain_documented_node_and_key_allowance() {
    let input: Value = (0..1024)
        .map(|i| (format!("key-{i:04}"), Value::Null))
        .collect::<Map<_, _>>()
        .into();
    let bytes = serde_json::to_vec(&input).unwrap();
    let value = AdmittedValue::decode(&bytes, MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES).unwrap();
    assert_eq!(value.value(), &input);
    assert_eq!(
        value.metadata_bytes(),
        size_of::<AdmittedValue>() + 1025 * NODE_BYTES + 1024 * 8
    );
    let exact =
        AdmittedValue::decode(&bytes, MAX_ENCODED_BYTES, value.peak_metadata_bytes()).unwrap();
    assert_eq!(exact.metadata_bytes(), value.metadata_bytes());
    assert!(matches!(
        AdmittedValue::decode(&bytes, MAX_ENCODED_BYTES, value.peak_metadata_bytes() - 1),
        Err(AdmittedWireError::Limit(_))
    ));
}
#[test]
fn escaped_equivalent_duplicate_is_rejected_before_allocating_shadowed_value() {
    let bytes = format!("{{\"a\":0,\"\\u0061\":[{}]}}", vec!["0"; 8192].join(","));
    let original =
        AdmittedValue::decode(b"{\"a\":0}", MAX_ENCODED_BYTES, MAX_CONFIGURATION_BYTES).unwrap();
    let allowance = original.peak_metadata_bytes() + 3 * bytes.len() + 8;
    assert_eq!(
        AdmittedValue::decode(bytes.as_bytes(), MAX_ENCODED_BYTES, allowance).unwrap_err(),
        AdmittedWireError::Wire(WireError::Malformed)
    );
    let unique = bytes.replace("\\u0061", "b");
    assert!(matches!(
        AdmittedValue::decode(unique.as_bytes(), MAX_ENCODED_BYTES, allowance),
        Err(AdmittedWireError::Limit(_))
    ));
}
