use rava_services::provider::{ProviderRequest, origin};
use serde_json::{Value, json};
fn manifest() -> Value {
    json!({"grants":{"p":{"kind":"provider","operations":["summarize"],"endpoints":["https://EXAMPLE.invalid:443/"],"credential_env":"RAVA_MISSING_TEST_KEY","maximum_bytes":1024,"timeout_nanoseconds":5000000}},"adapters":{"summary":{"implementation":"openai-text","version":"1.0.0","grant":"p","config":{"model":"test","language":"pt","maximum_output_tokens":16,"summary_policy":"complete"}}}})
}
#[test]
fn pure_request_normalizes_and_preserves_binding() {
    let r = ProviderRequest::from_manifest(&manifest(), "p").unwrap();
    assert_eq!(r.origins, ["https://example.invalid"]);
    assert_eq!(r.operations, ["summarize"]);
    assert_eq!(r.adapter.unwrap().name, "summary");
}
#[test]
fn origins_have_exact_authority_boundaries() {
    assert_eq!(
        origin("https://example.invalid:443/").unwrap(),
        "https://example.invalid"
    );
    assert_eq!(origin("https://[::1]:8443").unwrap(), "https://[::1]:8443");
    for bad in [
        "http://example.invalid",
        "https://name:password@example.invalid",
        "https://example.invalid/path",
        "https://example.invalid?query",
        "https://example.invalid#fragment",
        "https://example.invalid\\x",
        "https://example.invalid\n",
        "https:///",
        "",
    ] {
        assert!(origin(bad).is_err(), "{bad:?}");
    }
}
#[test]
fn invalid_grant_dimensions_and_unknown_fields_are_rejected() {
    for (key, value) in [
        ("operations", json!([])),
        ("operations", json!(["summarize", "summarize"])),
        ("operations", json!(["unknown"])),
        ("endpoints", json!([])),
        (
            "endpoints",
            json!(["https://example.invalid", "https://EXAMPLE.invalid:443/"]),
        ),
        ("maximum_bytes", json!(0)),
        ("maximum_bytes", json!(-1)),
        ("timeout_nanoseconds", json!(0)),
        ("credential_env", json!("bad-name")),
        ("credential_env", json!("")),
        ("endpoints", json!([1])),
    ] {
        let mut m = manifest();
        m["grants"]["p"][key] = value;
        assert!(ProviderRequest::from_manifest(&m, "p").is_err(), "{key}");
    }
    let mut m = manifest();
    m["grants"]["p"]["unknown"] = json!(true);
    assert!(ProviderRequest::from_manifest(&m, "p").is_err());
}
#[test]
fn missing_duplicate_and_unavailable_bindings_are_distinct() {
    let mut m = manifest();
    m.as_object_mut().unwrap().remove("adapters");
    assert!(
        ProviderRequest::from_manifest(&m, "p")
            .unwrap()
            .adapter
            .is_none()
    );
    let mut m = manifest();
    m["adapters"]["other"] = m["adapters"]["summary"].clone();
    assert!(ProviderRequest::from_manifest(&m, "p").is_err());
    let mut m = manifest();
    m["adapters"]["summary"]["implementation"] = json!("uninstalled");
    m["adapters"]["summary"]
        .as_object_mut()
        .unwrap()
        .remove("config");
    assert!(ProviderRequest::from_manifest(&m, "p").is_ok());
}
#[test]
fn malformed_declarative_values_return_errors_without_panics() {
    for value in [
        json!(null),
        json!(true),
        json!(0),
        json!([]),
        json!({}),
        json!({"grants":[]}),
        json!({"grants":{"p":[]}}),
    ] {
        assert!(ProviderRequest::from_manifest(&value, "p").is_err());
    }
    let original = manifest();
    for key in [
        "kind",
        "operations",
        "endpoints",
        "credential_env",
        "maximum_bytes",
        "timeout_nanoseconds",
    ] {
        let mut m = original.clone();
        m["grants"]["p"].as_object_mut().unwrap().remove(key);
        assert!(ProviderRequest::from_manifest(&m, "p").is_err());
    }
}
