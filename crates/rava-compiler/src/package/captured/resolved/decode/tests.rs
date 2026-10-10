use super::*;
use crate::configuration_fixture;
fn configuration() -> CheckedConfiguration {
    configuration_fixture::configuration(hash)
}
fn capture(configuration: &CheckedConfiguration) -> Capture2 {
    let text = "# Café 😀\rdef main() ret Int =\r  return 42\r".to_owned();
    Capture2 {
        schema: "rava.compiler-input".into(),
        version: 2,
        identity_profile: "resolved-v2".into(),
        root: b"/capture".to_vec(),
        configuration: Configuration {
            canonical: std::str::from_utf8(configuration.canonical_bytes())
                .unwrap()
                .into(),
            digest: configuration.digest().as_str().into(),
            catalog_digest: configuration.catalog().digest().as_str().into(),
        },
        sources: vec![Original {
            id: 0,
            original: OriginalId {
                file: 1,
                revision: 0,
            },
            name: "/capture/Café 😀.rava".into(),
            digest: hash(text.as_bytes()),
            text,
        }],
        project: None,
        standalone: Some(Standalone {
            source: 0,
            domain: None,
        }),
        standard: vec![],
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
    }
}
#[test]
fn closed_decoder_round_trips_pretty_reordered_and_unicode_escaped_transport() {
    let config = configuration();
    let capture = capture(&config);
    let bytes = capture.encode(&config).unwrap();
    assert_eq!(super::version(&bytes).unwrap(), 2);
    let decoded = Capture2::decode(&bytes, &config, 0).unwrap();
    assert_eq!(decoded.encode(&config).unwrap(), bytes);
    let pretty = serde_json::to_string_pretty(&serde_json::to_value(&capture).unwrap()).unwrap();
    let escaped = pretty
        .replace("\"version\"", "\"vers\\u0069on\"")
        .replace('😀', "\\uD83D\\uDE00")
        .replace('é', "\\u00e9");
    assert_eq!(super::version(escaped.as_bytes()).unwrap(), 2);
    let decoded = Capture2::decode(escaped.as_bytes(), &config, 0).unwrap();
    assert_eq!(decoded.encode(&config).unwrap(), bytes);
    let restored = decoded.restore(Arc::new(config)).unwrap();
    restored.package().compile(None).unwrap();
    assert_eq!(
        restored.sources()[0].snapshot().text(),
        capture.sources[0].text
    );
}
#[test]
fn closed_decoder_rejects_missing_duplicate_unknown_null_and_integer_fields() {
    let config = configuration();
    let original = serde_json::to_value(capture(&config)).unwrap();
    let mut cases = Vec::new();
    let mut value = original.clone();
    value.as_object_mut().unwrap().remove("project");
    cases.push(value);
    let mut value = original.clone();
    value["standalone"]
        .as_object_mut()
        .unwrap()
        .remove("domain");
    cases.push(value);
    let mut value = original.clone();
    value["standalone"]["unknown"] = true.into();
    cases.push(value);
    let mut value = original.clone();
    value["sources"][0]["original"]["file"] = (-1).into();
    cases.push(value);
    let mut value = original.clone();
    value["sources"][0]["id"] = 0.5.into();
    cases.push(value);
    let mut value = original.clone();
    value["standalone"]["source"] = u64::MAX.into();
    cases.push(value);
    let mut value = original.clone();
    value["root"] = serde_json::json!([256]);
    cases.push(value);
    let mut value = original.clone();
    value["root"] = serde_json::json!([0]);
    cases.push(value);
    let mut value = original.clone();
    value["configuration"]["digest"] = "a".repeat(64).into();
    cases.push(value);
    let mut value = original.clone();
    value["compiler_digest"] = "b".repeat(64).into();
    cases.push(value);
    let mut value = original.clone();
    value["sources"][0]["text"] = "different".into();
    cases.push(value);
    for value in cases {
        assert!(
            Capture2::decode(&serde_json::to_vec(&value).unwrap(), &config, 0).is_err(),
            "{value}"
        );
    }
    let wire = serde_json::to_string(&original).unwrap();
    for wire in [
        wire.replace("\"version\":2", "\"version\":2,\"vers\\u0069on\":2"),
        wire.replace("\"source\":0", "\"source\":0,\"source\":0"),
        wire.replace("\"source\":0", "\"source\":18446744073709551616"),
    ] {
        assert!(Capture2::decode(wire.as_bytes(), &config, 0).is_err());
    }
}
#[test]
fn version_probe_reads_legacy_without_owned_sources_and_rejects_malformed_json() {
    let legacy = br#"{"version":1,"root":[47],"manifest":{"name":"rava.toml","text":"","digest":"d"},"standalone":null,"modules":[{"domain":"App","path":"main.rava","standard":false,"source":{"name":"main.rava","text":"","digest":"d"}}],"bundle_digest":"b","compiler_digest":"c"}"#;
    assert_eq!(super::version(legacy).unwrap(), 1);
    for value in [
        br#"{"version":2,"text":"\uD800"}"#.as_slice(),
        br#"{"version":2,"text":"\uDC00"}"#,
        br#"{"version":2,"text":"\uD800\u0041"}"#,
        br#"{"version":2,"text":"\q"}"#,
        b"{\"version\":2,\"text\":\"\xff\"}",
        b"{\"version\":2,\"text\":\"\n\"}",
        b"{\"version\":2,}",
        b"{\"version\":2} extra",
        b"{\"version\":02}",
        b"{\"version\":4294967296}",
        b"{\"version\":true}",
        b"{}",
    ] {
        assert!(super::version(value).is_err(), "{value:?}");
    }
    let nested = |arrays: usize| {
        format!(
            "{{\"version\":2,\"value\":{}0{}}}",
            "[".repeat(arrays),
            "]".repeat(arrays)
        )
    };
    assert_eq!(super::version(nested(63).as_bytes()).unwrap(), 2);
    assert!(super::version(nested(64).as_bytes()).is_err());
    assert!(document::version(legacy, legacy.len() - 1).is_err());
    assert_eq!(document::version(legacy, legacy.len()).unwrap(), 1);
}
#[test]
fn borrowed_index_and_owned_capture_include_retained_metadata() {
    let wire = br#"{"version":2,"sources":["a","b"]}"#;
    let mut budget = Budget::new(0).unwrap();
    let document = Document::parse(wire, &mut budget).unwrap();
    let measured = budget.used;
    drop(document);
    assert!(Document::parse(wire, &mut Budget::new(MAX_METADATA - measured).unwrap()).is_ok());
    assert!(Document::parse(wire, &mut Budget::new(MAX_METADATA - measured + 1).unwrap()).is_err());
    let config = configuration();
    let bytes = capture(&config).encode(&config).unwrap();
    let mut low = 0;
    let mut high = MAX_METADATA;
    while low < high {
        let next = low + (high - low).div_ceil(2);
        if Capture2::decode(&bytes, &config, next).is_ok() {
            low = next;
        } else {
            high = next - 1;
        }
    }
    assert!(low > 0);
    assert!(Capture2::decode(&bytes, &config, low).is_ok());
    assert!(Capture2::decode(&bytes, &config, low + 1).is_err());
}
#[test]
fn source_role_and_arena_limits_are_admitted_before_copies() {
    let config = configuration();
    let mut value = serde_json::to_value(capture(&config)).unwrap();
    value["standard"] =
        serde_json::json!([{"domain":"Standard.String","path":"String.rava","source":0}]);
    assert!(Capture2::decode(&serde_json::to_vec(&value).unwrap(), &config, 0).is_err());
    value["standard"] = serde_json::json!([]);
    value["sources"][0]["text"] = "a".repeat(MAX_PROJECT + 1).into();
    assert!(Capture2::decode(&serde_json::to_vec(&value).unwrap(), &config, 0).is_err());
    value["sources"][0]["text"] = "".into();
    value["sources"][0]["name"] = "a".repeat(MAX_NAME + 1).into();
    assert!(Capture2::decode(&serde_json::to_vec(&value).unwrap(), &config, 0).is_err());
}
