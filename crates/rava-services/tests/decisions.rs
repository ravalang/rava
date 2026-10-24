//! Decisions: questions checked before sending, the request's shape, and replies checked
//! against the questions asked, with replies recorded from the provider on 24 October 2026.
use rava_services::{intelligence::*, *};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn config() -> Configuration {
    configure(
        "openai-decisions",
        "1.0.0",
        Some(&json!({"model": "gpt-6-luna"})),
        &["decide"],
    )
    .unwrap()
}
fn predicate(name: &str) -> DecisionQuestion {
    DecisionQuestion::Predicate {
        name: name.into(),
        ask: "Does the photo show a car or van?".into(),
        image: None,
    }
}
fn choice(name: &str, values: &[&str]) -> DecisionQuestion {
    DecisionQuestion::Choice {
        name: name.into(),
        ask: "What is the main subject?".into(),
        choices: values
            .iter()
            .map(|v| ((*v).into(), format!("A {v}")))
            .collect(),
        image: None,
    }
}
fn score(name: &str) -> DecisionQuestion {
    DecisionQuestion::Score {
        name: name.into(),
        ask: "How urgent is it?".into(),
        levels: vec![
            ("Low".into(), "No time pressure".into()),
            ("Medium".into(), "Soon".into()),
            ("High".into(), "Now".into()),
        ],
        image: None,
    }
}
fn reply(
    context: &DecisionContext,
    status: u16,
    body: &Value,
) -> Result<DecisionsValue, DecisionIssue> {
    let headers: BTreeMap<String, Vec<String>> =
        [("content-type".into(), vec!["application/json".into()])].into();
    let body = body.to_string();
    decisions_response(
        context,
        Response {
            status,
            headers: &headers,
            body: body.as_bytes(),
        },
    )
}

#[test]
fn the_request_carries_each_question_kind_and_the_evidence_in_order() {
    let image = rava_media::images::decode_image(
        std::sync::Arc::from(
            include_bytes!("../../rava-media/tests/fixtures/images/square.png").as_slice(),
        ),
        &Default::default(),
    )
    .unwrap();
    let (request, _) = prepare_decisions(
        &config(),
        &[
            predicate("car"),
            choice("subject", &["vehicle", "animal"]),
            score("urgency"),
        ],
        &[
            DecisionEvidence::Words("A photo from a folder.".into()),
            DecisionEvidence::Picture(image),
            DecisionEvidence::Data("{\"shop\":1}".into()),
        ],
        ServiceLimits::default(),
    )
    .unwrap();
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["model"], "gpt-6-luna");
    let parts = &body["input"][0]["content"];
    assert_eq!(parts[0]["type"], "input_text");
    assert!(
        parts[1]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(parts[2], json!({"type": "input_json", "data": {"shop": 1}}));
    assert_eq!(body["questions"][0]["type"], "predicate");
    assert_eq!(
        body["questions"][1]["choices"][1],
        json!({"value": "animal", "description": "A animal"})
    );
    assert_eq!(body["questions"][2]["levels"][2]["label"], "High");
}

#[test]
fn broken_questions_are_refused_before_sending() {
    for (questions, problem) in [
        (vec![], "between 1 and 400"),
        (
            vec![predicate("car"), predicate("car")],
            "two questions have this name",
        ),
        (
            vec![choice("subject", &["vehicle"])],
            "at least two choices",
        ),
        (
            vec![choice("subject", &["vehicle", "vehicle"])],
            "appears twice",
        ),
        (vec![predicate("")], "needs a name"),
    ] {
        let issue =
            prepare_decisions(&config(), &questions, &[], ServiceLimits::default()).unwrap_err();
        assert!(
            matches!(&issue, DecisionIssue::InvalidQuestion { problem: p, .. } if p.contains(problem)),
            "{issue:?}"
        );
    }
    let many = (0..401)
        .map(|i| predicate(&format!("q{i}")))
        .collect::<Vec<_>>();
    assert!(prepare_decisions(&config(), &many, &[], ServiceLimits::default()).is_err());
}

#[test]
fn the_recorded_replies_become_exact_answers() {
    let (_, context) = prepare_decisions(
        &config(),
        &[
            predicate("budget"),
            choice("first_step", &["routes", "budget", "flyers", "other"]),
            score("urgency"),
        ],
        &[DecisionEvidence::Words("A meeting.".into())],
        ServiceLimits::default(),
    )
    .unwrap();
    // The answers given for a real meeting on 24 October 2026.
    let body = json!({"model": "gpt-6-luna", "answers": [
        {"type": "predicate", "name": "budget", "probability": 1.0},
        {"type": "choice", "name": "first_step", "choice": "routes", "probabilities": [{"value": "routes", "probability": 0.75}, {"value": "budget", "probability": 0.25}, {"value": "flyers", "probability": 0.0}, {"value": "other", "probability": 0.0}], "confidence": 0.75},
        {"type": "score", "name": "urgency", "score": 1.3, "probabilities": [{"value": 0, "label": "Low", "probability": 0.1}, {"value": 1, "label": "Medium", "probability": 0.5}, {"value": 2, "label": "High", "probability": 0.4}], "confidence": 0.55}
    ], "usage": {"input_tokens": 1654}});
    let value = reply(&context, 200, &body).unwrap();
    assert_eq!(
        value.provenance.reported_model.as_deref(),
        Some("gpt-6-luna")
    );
    assert!(
        matches!(&value.answers[1], DecisionAnswer::Chosen { choice, confidence, .. } if choice == "routes" && confidence.to_string() == "3/4")
    );
    assert!(
        matches!(&value.answers[2], DecisionAnswer::Scored { score, probabilities, .. } if score.to_string() == "13/10" && probabilities[2].0 == "High")
    );
}

#[test]
fn replies_that_do_not_match_the_questions_are_refused() {
    let (_, context) = prepare_decisions(
        &config(),
        &[choice("subject", &["vehicle", "animal"])],
        &[],
        ServiceLimits::default(),
    )
    .unwrap();
    for body in [
        json!({"answers": []}),
        json!({"answers": [{"type": "choice", "name": "other", "choice": "vehicle", "probabilities": [], "confidence": 1.0}]}),
        json!({"answers": [{"type": "choice", "name": "subject", "choice": "bicycle", "probabilities": [], "confidence": 1.0}]}),
        json!({"answers": [{"type": "predicate", "name": "subject", "probability": 0.5}]}),
        json!({"answers": [{"type": "choice", "name": "subject", "choice": "vehicle", "probabilities": [{"value": "vehicle", "probability": 1.5}], "confidence": 1.0}]}),
    ] {
        assert!(
            matches!(
                reply(&context, 200, &body),
                Err(DecisionIssue::InvalidResponse)
            ),
            "{body}"
        );
    }
    let declined = reply(
        &context,
        200,
        &json!({"answers": [{"type": "refusal", "name": "subject"}]}),
    )
    .unwrap();
    assert!(matches!(&declined.answers[0], DecisionAnswer::Declined { name } if name == "subject"));
}

#[test]
fn an_account_out_of_credit_is_quota_exhausted() {
    let (_, context) = prepare_decisions(
        &config(),
        &[predicate("car")],
        &[],
        ServiceLimits::default(),
    )
    .unwrap();
    // The reply given on 24 October 2026 before the account had credit.
    let body = json!({"error": {"message": "You have no credits remaining.", "type": "insufficient_quota", "param": null, "code": "credit_balance_exhausted"}});
    assert!(matches!(
        reply(&context, 429, &body),
        Err(DecisionIssue::QuotaExhausted)
    ));
}

#[test]
fn image_occurrences_obey_the_exact_request_limit_and_keep_their_bytes() {
    use base64::Engine;
    let bytes = include_bytes!("../../rava-media/tests/fixtures/images/square.png");
    let image = rava_media::images::decode_image(
        std::sync::Arc::from(bytes.as_slice()),
        &Default::default(),
    )
    .unwrap();
    let questions = [DecisionQuestion::Predicate {
        name: "picture".into(),
        ask: "Red?".into(),
        image: Some(image.clone()),
    }];
    let evidence = [
        DecisionEvidence::Picture(image.clone()),
        DecisionEvidence::Picture(image),
    ];
    let (request, _) =
        prepare_decisions(&config(), &questions, &evidence, ServiceLimits::default()).unwrap();
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    let expected = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    assert_eq!(body["input"][0]["content"][0]["image_url"], expected);
    assert_eq!(body["input"][0]["content"][1]["image_url"], expected);
    assert_eq!(
        body["questions"][0]["instructions"][1]["image_url"],
        expected
    );
    assert!(
        prepare_decisions(
            &config(),
            &questions,
            &evidence,
            ServiceLimits {
                request_bytes: request.body.len(),
                ..Default::default()
            }
        )
        .is_ok()
    );
    assert!(matches!(
        prepare_decisions(
            &config(),
            &questions,
            &evidence,
            ServiceLimits {
                request_bytes: request.body.len() - 1,
                ..Default::default()
            }
        ),
        Err(DecisionIssue::Other(_))
    ));
    assert!(matches!(
        prepare_decisions(
            &config(),
            &questions,
            &evidence,
            ServiceLimits {
                scratch_bytes: request.body.len(),
                ..Default::default()
            }
        ),
        Err(DecisionIssue::Other(_))
    ));
}

#[test]
fn json_evidence_is_validated_without_an_intermediate_tree() {
    for text in ["{", "null true", "{\"x\":]", "[1,]"] {
        assert!(matches!(
            prepare_decisions(
                &config(),
                &[predicate("one")],
                &[DecisionEvidence::Data(text.into())],
                ServiceLimits::default()
            ),
            Err(DecisionIssue::InvalidQuestion { .. })
        ));
    }
    let question = DecisionQuestion::Choice {
        name: "large".into(),
        ask: "Which?".into(),
        choices: vec![("a".repeat(40_000), "A".into()), ("b".into(), "B".into())],
        image: None,
    };
    assert!(matches!(
        prepare_decisions(
            &config(),
            &[question],
            &[],
            ServiceLimits {
                scratch_bytes: 65_536,
                ..Default::default()
            }
        ),
        Err(DecisionIssue::Other(_))
    ));
}
