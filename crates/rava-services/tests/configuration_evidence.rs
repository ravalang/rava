use rava_services::{configure, provider::ProviderRequest};
use rava_source::diagnostic::{FactValue, Reason};
use serde_json::{Value, json};
fn good() -> Value {
    json!({"model":"explicit", "language":"pt", "maximum_output_tokens":128, "summary_policy":"complete"})
}
#[test]
fn configuration_facts_cover_missing_unknown_type_choice_bounds_and_relationships() {
    for (key, value, expected) in [
        ("extra", json!(0), Reason::ServiceConfigUnknown),
        (
            "summary_policy",
            json!("unknown"),
            Reason::ServiceConfigChoice,
        ),
        (
            "maximum_output_tokens",
            json!(100001),
            Reason::ServiceConfigBounds,
        ),
        ("language", json!("auto"), Reason::ServiceConfigValue),
    ] {
        let mut config = good();
        config[key] = value;
        let error = configure("openai-text", "1.0.0", Some(&config), &["summarize"]).unwrap_err();
        assert_eq!(error.path, ["config", key]);
        let d = error.diagnostic("E_MANIFEST");
        let e = d.explanation.unwrap();
        e.validate().unwrap();
        assert_eq!(e.reason, expected);
    }
    let mut config = good();
    config.as_object_mut().unwrap().remove("language");
    let e = configure("openai-text", "1.0.0", Some(&config), &["summarize"])
        .unwrap_err()
        .diagnostic("E_MANIFEST")
        .explanation
        .unwrap();
    assert_eq!(e.reason, Reason::ServiceConfigMissing);
    e.validate().unwrap();
    let speech =
        json!({"model":"whisper-1", "language":"auto", "timestamps":"true", "diarization":false});
    let e = configure("openai-speech", "1.0.0", Some(&speech), &["transcribe"])
        .unwrap_err()
        .diagnostic("E_MANIFEST")
        .explanation
        .unwrap();
    assert_eq!(e.reason, Reason::ServiceConfigType);
    e.validate().unwrap();
    let e = configure("openai-text", "1.0.0", Some(&good()), &["transcribe"])
        .unwrap_err()
        .diagnostic("E_MANIFEST")
        .explanation
        .unwrap();
    assert_eq!(e.reason, Reason::ServiceConfigRelationship);
    e.validate().unwrap();
}
#[test]
fn manifest_paths_keep_binding_identity_and_never_copy_credential_contents() {
    let mut manifest = json!({"grants":{"api.main":{"kind":"provider","operations":["summarize"],"endpoints":["https://example.test"],"credential_env":"API_SECRET","maximum_bytes":1024,"timeout_nanoseconds":1000}},"adapters":{"summary.main":{"grant":"api.main","implementation":"openai-text","version":"1.0.0","config":good()}}});
    manifest["adapters"]["summary.main"]["config"]["maximum_output_tokens"] = json!(0);
    let e = ProviderRequest::from_manifest(&manifest, "api.main").unwrap_err();
    assert_eq!(
        e.path,
        [
            "adapters",
            "summary.main",
            "config",
            "maximum_output_tokens"
        ]
    );
    assert!(
        e.diagnostic("E_MANIFEST")
            .explanation
            .unwrap()
            .facts
            .iter()
            .any(|f| matches!(&f.value, FactValue::Bounds { observed, .. } if observed == "0"))
    );
    manifest["adapters"]["summary.main"]["config"] = good();
    manifest["adapters"]["summary.main"]["config"]["api_key"] = json!("private-test-secret");
    let e = ProviderRequest::from_manifest(&manifest, "api.main").unwrap_err();
    assert_eq!(
        e.diagnostic("E_MANIFEST").explanation.unwrap().reason,
        Reason::ServiceConfigSecret
    );
    assert!(!format!("{e:?} {e}").contains("private-test-secret"));
    let e = rava_services::provider::origin("https://user:private-test-secret@example.test/")
        .unwrap_err();
    assert!(!format!("{e:?} {e}").contains("private-test-secret"));
}
#[test]
fn nested_configuration_limits_and_duplicate_origins_are_structured() {
    let mut deep = json!(true);
    for _ in 0..9 {
        deep = json!([deep]);
    }
    let e = configure("absent", "1", Some(&deep), &[])
        .unwrap_err()
        .diagnostic("E_MANIFEST")
        .explanation
        .unwrap();
    assert_eq!(e.reason, Reason::ServiceConfigBounds);
    e.validate().unwrap();
    let manifest = json!({"grants":{"api":{"kind":"provider","operations":["send"],"endpoints":["https://example.test", "https://EXAMPLE.test/"],"credential_env":"SECRET","maximum_bytes":1024,"timeout_nanoseconds":1000}}});
    let e = ProviderRequest::from_manifest(&manifest, "api").unwrap_err();
    assert_eq!(e.path, ["grants", "api", "endpoints", "1"]);
    let e = e.diagnostic("E_MANIFEST").explanation.unwrap();
    assert_eq!(e.reason, Reason::ServiceConfigDuplicate);
    e.validate().unwrap();
}
