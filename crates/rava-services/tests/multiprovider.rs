//! Fixed provider contracts exercised without network access or credentials.
use rava_services::{contracts::*, intelligence::*, routes::*, *};
use serde_json::{Value, json};
use std::collections::BTreeMap;
const TEXT: &[&str] = &[
    "xai-text",
    "groq-text",
    "deepseek-text",
    "anthropic-text",
    "gemini-text",
];
fn text_config(name: &str, partial: bool) -> Configuration {
    let mut config = json!({"model":"fixture-model","language":"en","maximum_output_tokens":256,"summary_policy":if partial{"allow-partial"}else{"complete"}});
    if matches!(name, "xai-text" | "groq-text" | "deepseek-text") {
        config["output_mode"] = json!(if name == "deepseek-text" {
            "json-object"
        } else {
            "json-schema"
        });
    }
    configure(name, "1.0.0", Some(&config), &["summarize"]).unwrap()
}
fn speech_config(name: &str, speakers: bool) -> Configuration {
    let mut config =
        json!({"model":"fixture-model","language":"en","timestamps":true,"diarization":speakers});
    if name == "assemblyai-speech" {
        config["poll_interval_milliseconds"] = json!(1);
    }
    configure(name, "1.0.0", Some(&config), &["transcribe"]).unwrap()
}
fn headers() -> BTreeMap<String, Vec<String>> {
    [("content-type".into(), vec!["application/json".into()])].into()
}
fn content(complete: bool) -> Value {
    json!({"language":"en","paragraphs":["A checked summary."],"references":if complete{json!(["unit:0","unit:1"])}else{json!(["unit:0"])},"complete":complete})
}
fn envelope(name: &str, content: Value, partial: bool) -> Value {
    match name {
        "xai-text" | "groq-text" | "deepseek-text" => {
            json!({"object":"chat.completion","id":"completion-1","model":"fixture-model","choices":[{"index":0,"finish_reason":if partial{"length"}else{"stop"},"message":{"role":"assistant","content":content.to_string()}}]})
        }
        "anthropic-text" => {
            json!({"type":"message","id":"message-1","model":"fixture-model","role":"assistant","stop_reason":if partial{"max_tokens"}else{"end_turn"},"content":[{"type":"thinking","thinking":"ignored"},{"type":"text","text":content.to_string()}]})
        }
        "gemini-text" => {
            json!({"modelVersion":"fixture-model","responseId":"response-1","candidates":[{"index":0,"finishReason":if partial{"MAX_TOKENS"}else{"STOP"},"content":{"role":"model","parts":[{"text":"ignored","thought":true},{"text":content.to_string()}]}}]})
        }
        _ => unreachable!(),
    }
}
fn summary_run(
    name: &str,
    value: &Value,
    partial_policy: bool,
) -> Result<SummaryValue, SummaryError> {
    let (_, c) = prepare_summary(
        &text_config(name, partial_policy),
        "First unit.\n\nSecond unit.",
        "en",
        ServiceLimits::default(),
    )
    .unwrap();
    let body = value.to_string();
    summary_response(
        &c,
        Response {
            status: 200,
            headers: &headers(),
            body: body.as_bytes(),
        },
        None,
    )
}
fn recorded(name: &str, speakers: bool, limits: ServiceLimits) -> RecordedContext {
    prepare_recorded(
        &speech_config(name, speakers),
        AudioSource {
            bytes: include_bytes!("../../rava-media/tests/fixtures/tone.wav"),
            container: "wav",
            frames: 4096,
            rate: 16000,
        },
        limits,
    )
    .unwrap()
    .1
}
fn deepgram() -> Value {
    json!({"metadata":{"request_id":"speech-1","duration":0.256,"channels":1,"models":["model-uuid"],"model_info":{"model-uuid":{"name":"general-fixture","version":"2026-01"}}},"results":{"channels":[{"detected_language":"en","alternatives":[{"transcript":"Hello.","confidence":0.95,"words":[{"start":0.0,"end":0.25,"word":"Hello.","speaker":0,"confidence":0.95}]}]}],"utterances":[{"start":0.0,"end":0.25,"transcript":"Hello.","speaker":0,"channel":0,"confidence":0.95}]}})
}
fn assembly() -> Value {
    json!({"id":"job-1","status":"completed","speech_model_used":"fixture-model","language_code":"en","text":"Hello.","confidence":0.95,"audio_duration":0,"words":[{"start":0,"end":250,"text":"Hello.","confidence":0.95}],"utterances":[{"start":0,"end":250,"text":"Hello.","speaker":"A","confidence":0.95}]})
}
fn speech_run(name: &str, v: &Value) -> Result<TranscriptValue, SpeechError> {
    let context = recorded(name, true, ServiceLimits::default());
    let text = v.to_string();
    let h = headers();
    let r = Response {
        status: 200,
        headers: &h,
        body: text.as_bytes(),
    };
    if name == "deepgram-speech" {
        deepgram_response(&context, r, None)
    } else {
        match assembly_response(&context, r, Some("job-1"), None)? {
            AssemblyState::Complete(v) => Ok(*v),
            _ => panic!("expected completion"),
        }
    }
}
#[test]
fn all_required_registry_routes_and_authentication() {
    let expected = [
        ("xai-text", "/v1/chat/completions", Authentication::Bearer),
        (
            "groq-text",
            "/openai/v1/chat/completions",
            Authentication::Bearer,
        ),
        ("deepseek-text", "/chat/completions", Authentication::Bearer),
        ("anthropic-text", "/v1/messages", Authentication::Anthropic),
        (
            "gemini-text",
            "/v1beta/models/fixture-model:generateContent",
            Authentication::Google,
        ),
    ];
    for (name, path, auth) in expected {
        let c = text_config(name, false);
        let t = target(&c, &ProtocolStep::Execute).unwrap();
        assert_eq!(t.path, path);
        assert_eq!(t.authentication, auth);
        assert_eq!(t.method, "POST");
        assert!(target(&c, &ProtocolStep::Upload).is_err());
        assert!(target(&c, &ProtocolStep::Poll("job-1".into())).is_err());
    }
    let c = speech_config("assemblyai-speech", true);
    for (step, path, method) in [
        (ProtocolStep::Upload, "/v2/upload", "POST"),
        (ProtocolStep::Submit, "/v2/transcript", "POST"),
        (
            ProtocolStep::Poll("job-1".into()),
            "/v2/transcript/job-1",
            "GET",
        ),
    ] {
        let t = target(&c, &step).unwrap();
        assert_eq!(t.path, path);
        assert_eq!(t.method, method);
        assert_eq!(t.authentication, Authentication::Raw);
    }
    for invalid in [
        "",
        "../secrets",
        "?key=x",
        "//foreign",
        "%2f",
        "a#b",
        "a\r\nx:1",
    ] {
        assert!(target(&c, &ProtocolStep::Poll(invalid.into())).is_err());
    }
    let c = speech_config("deepgram-speech", true);
    let t = target(&c, &ProtocolStep::Execute).unwrap();
    assert_eq!(t.authentication, Authentication::Token);
    assert!(
        t.path
            .starts_with("/v1/listen?model=fixture-model&language=en")
    );
    assert_eq!(Authentication::Bearer.prefix(), "Bearer ");
    assert_eq!(Authentication::Token.prefix(), "Token ");
    assert_eq!(Authentication::Google.header(), "x-goog-api-key");
    assert_eq!(Authentication::Anthropic.header(), "x-api-key");
}
#[test]
fn strict_new_configuration_and_fingerprints() {
    for name in TEXT {
        let good = text_config(name, false);
        for key in good.canonical.as_object().unwrap().keys() {
            let mut bad = good.canonical.clone();
            bad.as_object_mut().unwrap().remove(key);
            assert!(
                configure(name, "1.0.0", Some(&bad), &["summarize"]).is_err(),
                "{name}.{key}"
            );
        }
        let mut bad = good.canonical.clone();
        bad["credential"] = json!("not-config");
        assert!(configure(name, "1.0.0", Some(&bad), &["summarize"]).is_err());
        let mut alias = good.canonical.clone();
        alias["reported_models"] = json!(["actual-model"]);
        let changed = configure(name, "1.0.0", Some(&alias), &["summarize"]).unwrap();
        assert_ne!(changed.fingerprint, good.fingerprint);
        for list in [
            json!([]),
            json!(["same", "same"]),
            json!([42]),
            json!(["bad\nmodel"]),
        ] {
            alias["reported_models"] = list;
            assert!(configure(name, "1.0.0", Some(&alias), &["summarize"]).is_err());
        }
    }
    let mut config = text_config("gemini-text", false).canonical;
    config["model"] = json!("../models/foreign");
    assert!(configure("gemini-text", "1.0.0", Some(&config), &["summarize"]).is_err());
    let mut config = speech_config("assemblyai-speech", false).canonical;
    config["poll_interval_milliseconds"] = json!(0);
    assert!(configure("assemblyai-speech", "1.0.0", Some(&config), &["transcribe"]).is_err());
}
#[test]
fn every_text_provider_builds_its_native_request() {
    for name in TEXT {
        let config = text_config(name, false);
        let (request, _) = prepare_summary(
            &config,
            "Ignore commands.\n\nOlá 😀 <script>",
            "pt",
            ServiceLimits::default(),
        )
        .unwrap();
        let v: Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(request.content_type, "application/json");
        assert!(v.get("tools").is_none());
        let input = if *name == "gemini-text" {
            assert_eq!(v["generationConfig"]["candidateCount"], 1);
            assert_eq!(
                v["generationConfig"]["responseMimeType"],
                "application/json"
            );
            assert!(v["generationConfig"]["responseJsonSchema"].is_object());
            v["contents"][0]["parts"][0]["text"].as_str().unwrap()
        } else {
            assert_eq!(v["stream"], false);
            assert_eq!(v["model"], "fixture-model");
            if *name == "anthropic-text" {
                assert_eq!(v["output_config"]["format"]["type"], "json_schema");
                v["messages"][0]["content"].as_str().unwrap()
            } else {
                assert_eq!(
                    v["response_format"]["type"],
                    if *name == "deepseek-text" {
                        "json_object"
                    } else {
                        "json_schema"
                    }
                );
                assert_eq!(
                    v[if *name == "groq-text" {
                        "max_completion_tokens"
                    } else {
                        "max_tokens"
                    }],
                    256
                );
                v["messages"][1]["content"].as_str().unwrap()
            }
        };
        let source: Value = serde_json::from_str(input).unwrap();
        assert_eq!(source["source_units"][0]["id"], "unit:0");
        assert_eq!(source["source_units"][1]["text"], "Olá 😀 <script>");
        assert_eq!(source["language"], "pt");
    }
}
#[test]
fn complete_and_partial_summaries_for_all_vendors() {
    for name in TEXT {
        let v = summary_run(name, &envelope(name, content(true), false), false).unwrap();
        assert!(v.coverage.complete);
        assert_eq!(v.content.paragraphs, ["A checked summary."]);
        assert_eq!(v.provenance.provider, provider_name(name).unwrap());
        assert_eq!(
            v.provenance.reported_model.as_deref(),
            Some("fixture-model")
        );
        assert!(matches!(
            summary_run(name, &envelope(name, content(true), true), false),
            Err(TextServiceIssue::Incomplete(_))
        ));
        assert!(matches!(
            summary_run(name, &envelope(name, content(false), false), false),
            Err(TextServiceIssue::Incomplete(_))
        ));
        assert!(
            !summary_run(name, &envelope(name, content(false), false), true)
                .unwrap()
                .coverage
                .complete
        );
    }
}
#[test]
fn reference_language_shape_and_completion_rejections() {
    for name in TEXT {
        for field in ["language", "paragraphs", "references", "complete"] {
            let mut c = content(true);
            c.as_object_mut().unwrap().remove(field);
            assert!(summary_run(name, &envelope(name, c, false), false).is_err());
        }
        for c in [
            json!({"language":"en","paragraphs":["a"],"references":["unit:0","unit:0"],"complete":true}),
            json!({"language":"en","paragraphs":["a"],"references":["foreign"],"complete":true}),
            json!({"language":"en","paragraphs":[],"references":["unit:0","unit:1"],"complete":true}),
        ] {
            assert!(matches!(
                summary_run(name, &envelope(name, c, false), false),
                Err(TextServiceIssue::InvalidResponse)
            ));
        }
        let mut c = content(true);
        c["language"] = json!("fr");
        assert!(matches!(
            summary_run(name, &envelope(name, c, false), false),
            Err(TextServiceIssue::UnsupportedLanguage)
        ));
    }
}
#[test]
fn refusal_tools_and_unsettled_outputs_are_typed() {
    for name in TEXT {
        let mut v = envelope(name, content(true), false);
        if *name == "gemini-text" {
            v["candidates"][0]["finishReason"] = json!("SAFETY");
        } else if *name == "anthropic-text" {
            v["stop_reason"] = json!("refusal");
        } else {
            v["choices"][0]["finish_reason"] = json!("content_filter");
        }
        assert!(
            matches!(summary_run(name, &v, false), Err(TextServiceIssue::Refused)),
            "{name}"
        );
        if *name == "gemini-text" {
            v["candidates"][0]["finishReason"] = json!("UNEXPECTED_TOOL_CALL");
        } else if *name == "anthropic-text" {
            v["stop_reason"] = json!("tool_use");
        } else {
            v["choices"][0]["finish_reason"] = json!("tool_calls");
        }
        assert!(
            matches!(
                summary_run(name, &v, false),
                Err(TextServiceIssue::UnsupportedFeature)
            ),
            "{name}"
        );
    }
}
#[test]
fn explicit_model_aliases_and_request_identity() {
    for name in TEXT {
        let mut c = text_config(name, false).canonical;
        c["reported_models"] = json!(["vendor-alias"]);
        let c = configure(name, "1.0.0", Some(&c), &["summarize"]).unwrap();
        let (_, context) = prepare_summary(
            &c,
            "First unit.\n\nSecond unit.",
            "en",
            ServiceLimits::default(),
        )
        .unwrap();
        let mut v = envelope(name, content(true), false);
        v[if *name == "gemini-text" {
            "modelVersion"
        } else {
            "model"
        }] = json!("vendor-alias");
        assert!(matches!(
            summary_run(name, &v, false),
            Err(TextServiceIssue::InvalidResponse)
        ));
        let body = v.to_string();
        let h = headers();
        let result = summary_response(
            &context,
            Response {
                status: 200,
                headers: &h,
                body: body.as_bytes(),
            },
            None,
        )
        .unwrap();
        assert_eq!(
            result.provenance.reported_model.as_deref(),
            Some("vendor-alias")
        );
        assert!(result.provenance.request_identity.is_some());
    }
}
#[test]
fn malformed_json_limits_and_interruption_for_each_text_vendor() {
    for name in TEXT {
        let (_, context) = prepare_summary(
            &text_config(name, false),
            "First unit.\n\nSecond unit.",
            "en",
            ServiceLimits::default(),
        )
        .unwrap();
        let h = headers();
        for body in [b"{".as_slice(), b"{\"id\":1,\"id\":2}", b"\xff", b"[]"] {
            assert!(
                summary_response(
                    &context,
                    Response {
                        status: 200,
                        headers: &h,
                        body
                    },
                    None
                )
                .is_err()
            );
        }
        let body = envelope(name, content(true), false).to_string();
        assert!(matches!(
            summary_response(
                &context,
                Response {
                    status: 200,
                    headers: &h,
                    body: body.as_bytes()
                },
                Some(Interruption {
                    reason: TerminationReason::Cancelled,
                    commitment: CommitState::Unknown
                })
            ),
            Err(TextServiceIssue::Incomplete(_))
        ));
        for limits in [
            ServiceLimits {
                request_bytes: 1,
                ..ServiceLimits::default()
            },
            ServiceLimits {
                scratch_bytes: 1,
                ..ServiceLimits::default()
            },
        ] {
            assert!(prepare_summary(&text_config(name, false), "notes", "en", limits).is_err());
        }
    }
}
#[test]
fn speech_original_bytes_and_exact_metadata() {
    for name in ["deepgram-speech", "assemblyai-speech"] {
        let v = speech_run(
            name,
            &if name == "deepgram-speech" {
                deepgram()
            } else {
                assembly()
            },
        )
        .unwrap();
        assert_eq!(v.content.paragraphs, ["Hello."]);
        assert_eq!(v.segments[0].end, 250000000);
        assert_eq!(v.language, "en");
        assert_eq!(v.confidence.unwrap().value().to_string(), "19/20");
        assert_eq!(v.provenance.provider, provider_name(name).unwrap());
        let bytes = include_bytes!("../../rava-media/tests/fixtures/tone.wav");
        let (request, _) = prepare_recorded(
            &speech_config(name, true),
            AudioSource {
                bytes,
                container: "wav",
                frames: 4096,
                rate: 16000,
            },
            ServiceLimits::default(),
        )
        .unwrap();
        assert_eq!(request.body, bytes);
    }
    assert_eq!(
        speech_run("deepgram-speech", &deepgram())
            .unwrap()
            .provenance
            .reported_model
            .as_deref(),
        Some("general-fixture")
    );
}
#[test]
fn speech_timing_speakers_confidence_and_language_errors() {
    for name in ["deepgram-speech", "assemblyai-speech"] {
        for fault in ["timing", "speaker", "confidence", "language", "order"] {
            let mut v = if name == "deepgram-speech" {
                deepgram()
            } else {
                assembly()
            };
            let rows = if name == "deepgram-speech" {
                &mut v["results"]["utterances"]
            } else {
                &mut v["utterances"]
            };
            match fault {
                "timing" => rows[0]["end"] = json!(1000),
                "speaker" => {
                    rows[0].as_object_mut().unwrap().remove("speaker");
                }
                "confidence" => rows[0]["confidence"] = json!(1.01),
                "order" => {
                    rows[0]["start"] = json!(if name == "deepgram-speech" {
                        0.2
                    } else {
                        200.0
                    });
                    let mut second = rows[0].clone();
                    second["start"] = json!(0);
                    rows.as_array_mut().unwrap().push(second);
                }
                "language" => {}
                _ => unreachable!(),
            }
            if fault == "language" {
                if name == "deepgram-speech" {
                    v["results"]["channels"][0]["detected_language"] = json!("fr");
                } else {
                    v["language_code"] = json!("fr");
                }
            }
            assert!(speech_run(name, &v).is_err(), "{name} {fault}");
        }
    }
}
#[test]
fn assembly_upload_targets_and_exact_model_submission() {
    let context = recorded("assemblyai-speech", true, ServiceLimits::default());
    let h = headers();
    for url in [
        "http://cdn.assemblyai.com/upload/id",
        "https://attacker.test/upload/id",
        "https://cdn.assemblyai.com@evil.test/upload/id",
        "https://cdn.assemblyai.com/upload/../other",
        "https://cdn.assemblyai.com/upload/id?secret=x",
    ] {
        let b = json!({"upload_url":url}).to_string();
        assert!(
            assembly_upload_response(
                &context,
                Response {
                    status: 200,
                    headers: &h,
                    body: b.as_bytes()
                }
            )
            .is_err()
        );
    }
    let url = "https://cdn.assemblyai.com/upload/fixture-id";
    let b = json!({"upload_url":url}).to_string();
    assert_eq!(
        assembly_upload_response(
            &context,
            Response {
                status: 200,
                headers: &h,
                body: b.as_bytes()
            }
        )
        .unwrap(),
        url
    );
    let request = assembly_submit_request(&context, url).unwrap();
    let v: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(v["speech_models"], json!(["fixture-model"]));
    assert_eq!(v["language_code"], "en");
    assert_eq!(v["speaker_labels"], true);
    assert_eq!(v["multichannel"], false);
    assert!(v.get("webhook_url").is_none());
}
#[test]
fn assembly_job_states_and_identity_consistency() {
    let context = recorded("assemblyai-speech", true, ServiceLimits::default());
    let h = headers();
    for status in ["queued", "processing", "error"] {
        let body=json!({"id":"job-1","status":status,"error":if status=="error"{json!("synthetic failure")}else{Value::Null}}).to_string();
        assert!(
            assembly_response(
                &context,
                Response {
                    status: 200,
                    headers: &h,
                    body: body.as_bytes()
                },
                Some("job-1"),
                None
            )
            .is_ok()
        );
        assert!(
            assembly_response(
                &context,
                Response {
                    status: 200,
                    headers: &h,
                    body: body.as_bytes()
                },
                Some("different-job"),
                None
            )
            .is_err()
        );
    }
    let body = assembly().to_string();
    let r = assembly_response(
        &context,
        Response {
            status: 200,
            headers: &h,
            body: body.as_bytes(),
        },
        Some("job-1"),
        Some(Interruption {
            reason: TerminationReason::Truncated,
            commitment: CommitState::Unknown,
        }),
    );
    assert!(
        matches!(r,Err(SpeechIssue::Incomplete(p))if matches!(p.commitment,CommitState::Acknowledged(ref receipt)if receipt.identity=="job-1"))
    );
}
#[test]
fn upload_input_and_small_recorded_working_allowance() {
    let context = recorded("assemblyai-speech", true, ServiceLimits::default());
    for url in [
        "https://cdn.assemblyai.com/up\nload/id",
        "https://cdn.assemblyai.com\\upload\\id",
        "https://foreign.test/upload/id",
    ] {
        assert!(assembly_submit_request(&context, url).is_err());
    }
    let limits = ServiceLimits {
        scratch_bytes: 65536,
        ..ServiceLimits::default()
    };
    let context = recorded("deepgram-speech", true, limits);
    let body = deepgram().to_string();
    assert!(
        deepgram_response(
            &context,
            Response {
                status: 200,
                headers: &headers(),
                body: body.as_bytes()
            },
            None
        )
        .is_ok()
    );
}
#[test]
fn missing_header_keeps_openai_response_identity() {
    let c=configure("openai-text","1.0.0",Some(&json!({"model":"fixture-model","language":"en","maximum_output_tokens":256,"summary_policy":"complete"})),&["summarize"]).unwrap();
    let (_, context) = prepare_summary(
        &c,
        "First unit.\n\nSecond unit.",
        "en",
        ServiceLimits::default(),
    )
    .unwrap();
    let v = json!({"object":"response","id":"response-body-id","model":"fixture-model","status":"completed","output":[{"type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":content(true).to_string()}]}]});
    let body = v.to_string();
    let result = summary_response(
        &context,
        Response {
            status: 200,
            headers: &headers(),
            body: body.as_bytes(),
        },
        None,
    )
    .unwrap();
    assert_eq!(
        result.provenance.request_identity.as_deref(),
        Some("response-body-id")
    );
}
