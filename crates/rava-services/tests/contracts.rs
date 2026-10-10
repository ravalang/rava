use rava_services::*;
use serde_json::{Value, json};
fn speech() -> Value {
    json!({"model":"whisper-1","language":"auto","timestamps":true,"diarization":false})
}
fn check(v: &Value) -> Result<Configuration, rava_services::configuration::ConfigError> {
    configure("openai-speech", "1.0.0", Some(v), &["transcribe"])
}
#[test]
fn registry_exposes_payload_execution_independently() {
    assert_eq!(ADAPTERS.len(), 11);
    for d in ADAPTERS {
        assert_eq!(d.availability, Availability::Executable);
        assert_eq!(d.version, "1.0.0");
        assert_eq!(d.schema, "1");
    }
    assert_eq!(ADAPTERS[2].idempotency_seconds, Some(86400));
}
#[test]
fn required_unknown_types() {
    let good = speech();
    assert!(check(&good).is_ok());
    for key in ["model", "language", "timestamps", "diarization"] {
        let mut v = good.clone();
        v.as_object_mut().unwrap().remove(key);
        assert!(check(&v).is_err(), "{key}");
        let mut v = good.clone();
        v[key] = json!(123);
        assert!(check(&v).is_err(), "{key}");
    }
    let mut v = good;
    v["surprise"] = json!(true);
    assert!(check(&v).is_err());
    assert!(configure("openai-speech", "1.0.0", None, &["transcribe"]).is_err());
    assert!(configure("openai-speech", "1.0.0", Some(&speech()), &["summarize"]).is_err());
}
#[test]
fn feature_matrix() {
    for model in [
        "whisper-1",
        "gpt-4o-transcribe",
        "gpt-4o-mini-transcribe",
        "gpt-4o-transcribe-diarize",
        "unknown",
    ] {
        for timestamps in [false, true] {
            for diarization in [false, true] {
                let v = json!({"model":model,"language":"auto","timestamps":timestamps,"diarization":diarization});
                let expected = match model {
                    "whisper-1" => !diarization,
                    "gpt-4o-transcribe" | "gpt-4o-mini-transcribe" => !timestamps && !diarization,
                    "gpt-4o-transcribe-diarize" => timestamps && diarization,
                    _ => false,
                };
                assert_eq!(check(&v).is_ok(), expected, "{v}");
            }
        }
    }
}
#[test]
fn stable_secret_free_fingerprint() {
    let a = speech();
    let b: Value = serde_json::from_str(
        r#"{"diarization":false,"timestamps":true,"language":"auto","model":"whisper-1"}"#,
    )
    .unwrap();
    assert_eq!(
        check(&a).unwrap().fingerprint,
        check(&b).unwrap().fingerprint
    );
    let mut c = a;
    c["language"] = json!("pt");
    assert_ne!(
        check(&b).unwrap().fingerprint,
        check(&c).unwrap().fingerprint
    );
    for key in ["api_key", "secret", "credential_env", "password", "token"] {
        assert!(configure("absent", "1", Some(&json!({key:"x"})), &[]).is_err());
    }
}
#[test]
fn missing_and_version_absence() {
    for (name, version) in [("absent", "1"), ("openai-speech", "2.0.0")] {
        let c = configure(name, version, None, &[]).unwrap();
        assert!(c.descriptor.is_none());
    }
    assert_ne!(
        configure("absent", "1", None, &[]).unwrap().fingerprint,
        configure("absent", "2", None, &[]).unwrap().fingerprint
    );
}
#[test]
fn text_and_mail_schemas() {
    let mut v = json!({"model":"explicit-model","language":"pt","maximum_output_tokens":1024,"summary_policy":"complete"});
    assert!(configure("openai-text", "1.0.0", Some(&v), &["summarize"]).is_ok());
    for n in [0, 100001] {
        v["maximum_output_tokens"] = json!(n);
        assert!(configure("openai-text", "1.0.0", Some(&v), &["summarize"]).is_err());
    }
    for (s, valid) in [
        ("sender@example.invalid", true),
        ("a@b\r\nBcc: x", false),
        ("empty", false),
        ("a@@b", false),
    ] {
        assert_eq!(
            configure(
                "resend-mail",
                "1.0.0",
                Some(&json!({"sender":s})),
                &["send"]
            )
            .is_ok(),
            valid
        );
    }
}
#[test]
fn exact_confidence_and_metadata() {
    use num_rational::BigRational;
    for (n, d, ok) in [
        (-1, 10, false),
        (0, 1, true),
        (1, 3, true),
        (1, 1, true),
        (11, 10, false),
    ] {
        let r = BigRational::new(n.into(), d.into());
        assert_eq!(Confidence::new(r.clone()).is_some(), ok);
        if ok {
            assert_eq!(Confidence::new(r.clone()).unwrap().value(), &r);
        }
    }
    assert!(valid_segment(0, 0, 0));
    assert!(valid_segment(1, 2, 3));
    for (s, e, d) in [(-1, 2, 3), (2, 1, 3), (0, 4, 3)] {
        assert!(!valid_segment(s, e, d));
    }
    assert!(!valid_identifier(""));
    assert!(!valid_identifier("secret\n"));
    assert!(valid_identifier("request-1"));
}

#[test]
fn provenance_metadata_is_bounded() {
    use rava_services::contracts::ServiceProvenance;
    let mut p = ServiceProvenance {
        adapter: "openai-speech".into(),
        adapter_version: "1.0.0".into(),
        provider: "openai".into(),
        requested_model: "whisper-1".into(),
        reported_model: None,
        request_identity: None,
        configuration_fingerprint: "a".repeat(64),
        input_identity: "input-sha256".into(),
        requested_features: vec![],
        transformations: vec![],
    };
    assert!(p.valid());
    p.request_identity = Some("bad\n".into());
    assert!(!p.valid());
    p.request_identity = None;
    p.configuration_fingerprint = "invalid".into();
    assert!(!p.valid());
}
