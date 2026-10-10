use rava_services::{
    configure,
    contracts::*,
    intelligence::{Response, ServiceLimits},
    mail::*,
    provider::{AdapterBinding, ProviderRequest, origin},
};
use serde_json::json;
use std::{collections::BTreeMap, sync::Arc};
fn email() -> Email {
    Email {
        subject: "Olá — reunião 🦉".into(),
        body: "Line 1\n.\nLine 3".into(),
        html: Some("<p>Olá</p>".into()),
        attachments: vec![Attachment {
            name: "relatório 🦉.txt".into(),
            media_type: "application/octet-stream".into(),
            bytes: Arc::from([0, 1, 2, 255]),
        }],
    }
}
fn config() -> rava_services::Configuration {
    configure(
        "resend-mail",
        "1.0.0",
        Some(&json!({"sender":"sender@example.test"})),
        &["send"],
    )
    .unwrap()
}
fn recipients_list() -> Vec<String> {
    vec!["a@example.test".into(), "B@example.test".into()]
}
#[test]
fn mailbox_normalization_and_injection_matrix() {
    for value in [
        "a+b@example.test",
        "a/b%tag@example.test",
        "a!#$&'*+-=?^_`{|}~@example.test",
        "a@localhost",
    ] {
        assert_eq!(recipient(value).unwrap(), value);
    }
    assert_eq!(recipient("Lina@EXAMPLE.TEST").unwrap(), "Lina@example.test");
    assert_eq!(
        recipient("a@bücher.example").unwrap(),
        "a@xn--bcher-kva.example"
    );
    for value in [
        "",
        "@a.test",
        "a@",
        "a..b@x.test",
        ".a@x.test",
        "a.@x.test",
        "a@-x.test",
        "a@x-.test",
        "a@x..test",
        "a@x.test\r\nBcc:a@y",
        "Name <a@x.test>",
        "a@x.test,b@y.test",
        "a\0@x.test",
        "á@x.test",
        "\"a b\"@x.test",
        "a@[127.0.0.1]",
        "a@%65x.test",
        "a@x.test/path",
        "a@x.test@other.test",
    ] {
        assert!(recipient(value).is_err(), "{value:?}");
    }
    assert!(recipient(&format!("{}@x.test", "a".repeat(65))).is_err());
}
#[test]
fn recipient_lists_are_explicit_and_unique() {
    let l = ServiceLimits::default();
    assert!(recipients(&[], l).is_err());
    assert!(recipients(&["a@x.test".into(), "a@x.test".into()], l).is_err());
    assert!(recipients(&["a@X.test".into()], l).is_err());
    assert!(recipients(&recipients_list(), l).is_ok());
    assert!(recipients(&recipients_list(), ServiceLimits { units: 1, ..l }).is_err());
    let mut c = config();
    c.canonical["allowed_recipients"] = json!([]);
    assert!(authorized(&c, &recipients_list()).is_err());
    c.canonical["allowed_recipients"] = json!(["a@EXAMPLE.test", "B@example.test"]);
    assert_eq!(
        authorized(&c, &recipients_list()).unwrap(),
        "sender@example.test"
    );
}
#[test]
fn checked_email_and_attachment_boundaries() {
    let l = ServiceLimits::default();
    assert!(validate(&email(), l).is_ok());
    for name in ["", ".", "..", "a/b", "a\\b", "a\r\nX:1", "a\0"] {
        assert!(attachment(name, "text/plain").is_err());
    }
    for ty in [
        "",
        "plain",
        "text/",
        "/text",
        "a/b/c",
        "text/plain;foo=1",
        "text/plain\r\nX:1",
    ] {
        assert!(attachment("file", ty).is_err());
    }
    for subject in ["a\rBcc:x", "a\nBcc:x", "a\0", "a\t"] {
        let mut e = email();
        e.subject = subject.into();
        assert!(validate(&e, l).is_err());
    }
    let mut e = email();
    e.subject.clear();
    assert!(validate(&e, l).is_ok());
    e.attachments.push(e.attachments[0].clone());
    assert!(validate(&e, l).is_err());
    let e = Email {
        subject: String::new(),
        body: String::new(),
        html: None,
        attachments: vec![],
    };
    assert!(validate(&e, l).is_err());
    for l in [
        ServiceLimits {
            request_bytes: 2,
            ..l
        },
        ServiceLimits {
            scratch_bytes: 16,
            ..l
        },
        ServiceLimits {
            output_bytes: 1,
            ..l
        },
    ] {
        assert!(validate(&email(), l).is_err());
    }
}
#[test]
fn mime_has_bounded_crlf_lines_and_original_binary_payload() {
    let e = email();
    let args = recipients_list();
    let m = mime(
        &e,
        &args,
        "sender@example.test",
        "id@rava.invalid",
        "Sun, 20 Sep 2026 12:00:00 +0000",
        ServiceLimits::default(),
    )
    .unwrap();
    let s = String::from_utf8(m).unwrap();
    assert!(s.is_ascii());
    assert!(s.contains("AAEC/w==\r\n"));
    assert!(s.contains("multipart/alternative"));
    assert!(s.contains("multipart/mixed"));
    assert!(s.contains("filename*0*=utf-8''relat%C3%B3rio%20%F0%9F%A6%89.txt"));
    assert!(s.contains("Subject: =?UTF-8?B?"));
    for line in s.split_inclusive('\n') {
        assert!(line.ends_with("\r\n"));
        assert!(line.len() <= 998);
    }
    assert_eq!(
        s,
        mime(
            &e,
            &args,
            "sender@example.test",
            "id@rava.invalid",
            "Sun, 20 Sep 2026 12:00:00 +0000",
            ServiceLimits::default()
        )
        .map(|v| String::from_utf8(v).unwrap())
        .unwrap()
    );
    let mut e = e;
    e.subject = "🦉é".repeat(100);
    e.attachments[0].name = "📄".repeat(80);
    let m = mime(
        &e,
        &args,
        "sender@example.test",
        "id@rava.invalid",
        "Sun, 20 Sep 2026 12:00:00 +0000",
        ServiceLimits::default(),
    )
    .unwrap();
    for l in m.split(|b| *b == b'\n') {
        assert!(l.len() <= 998);
    }
}
#[test]
fn mime_rejects_header_and_resource_overruns() {
    for id in ["<bad>", "a\r\nBcc:x", "no-at-sign"] {
        assert!(
            mime(
                &email(),
                &recipients_list(),
                "sender@example.test",
                id,
                "Sun, 20 Sep 2026 12:00:00 +0000",
                ServiceLimits::default()
            )
            .is_err()
        );
    }
    assert!(
        mime(
            &email(),
            &recipients_list(),
            "sender@example.test",
            "id@rava.invalid",
            "now\r\nX:1",
            ServiceLimits::default()
        )
        .is_err()
    );
    let e = email();
    let bytes = mime(
        &e,
        &recipients_list(),
        "sender@example.test",
        "id@rava.invalid",
        "Sun, 20 Sep 2026 12:00:00 +0000",
        ServiceLimits::default(),
    )
    .unwrap();
    assert!(
        mime(
            &e,
            &recipients_list(),
            "sender@example.test",
            "id@rava.invalid",
            "Sun, 20 Sep 2026 12:00:00 +0000",
            ServiceLimits {
                request_bytes: bytes.len() - 1,
                ..Default::default()
            }
        )
        .is_err()
    );
}
#[test]
fn json_bytes_key_and_identity_are_deterministic() {
    let c = config();
    let e = email();
    let to = recipients_list();
    let (a, r) = resend_request(&c, &e, &to, Default::default()).unwrap();
    let (b, _) = resend_request(&c, &e, &to, Default::default()).unwrap();
    assert_eq!(a, b);
    let v: serde_json::Value = serde_json::from_slice(&a).unwrap();
    assert_eq!(v["attachments"][0]["content"], "AAEC/w==");
    assert!(v["attachments"][0].get("path").is_none());
    assert_eq!(v["text"], e.body);
    assert_eq!(r.commitment, CommitState::NotSubmitted);
    assert!(r.provenance.valid());
    assert_ne!(
        r.provenance.input_identity,
        input_identity(&e, &["other@example.test".into()], "sender@example.test")
    );
    for key in ["", "has space", "a\r\n", "🔑"] {
        assert!(!valid_key(key));
    }
    assert!(valid_key(&"a".repeat(256)));
    assert!(!valid_key(&"a".repeat(257)));
}
#[test]
fn resend_outcomes_keep_commitment_and_recipient_scope() {
    let c = config();
    let (_, r) = resend_request(&c, &email(), &recipients_list(), Default::default()).unwrap();
    let h: BTreeMap<String, Vec<String>> =
        [("content-type".into(), vec!["application/json".into()])].into();
    let good = resend_response(
        r.clone(),
        Response {
            status: 200,
            headers: &h,
            body: br#"{"id":"message-1"}"#,
        },
        Default::default(),
    )
    .unwrap();
    assert!(matches!(good.commitment, CommitState::Acknowledged(_)));
    assert!(
        good.recipients
            .iter()
            .all(|r| r.state == MailObservation::Accepted && r.scope == MailScope::Submission)
    );
    for body in [
        b"{".as_slice(),
        br#"{"id":""}"#,
        br#"{"id":"a","id":"b"}"#,
        br#"{"id":null}"#,
        br#"{"id":"bad\nvalue"}"#,
        b"\xff",
    ] {
        assert!(
            matches!(resend_response(r.clone(),Response{status:200,headers:&h,body},Default::default()),Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
        );
    }
    assert!(matches!(
        resend_response(
            r.clone(),
            Response {
                status: 409,
                headers: &h,
                body: br#"{"name":"invalid_idempotent_request"}"#
            },
            Default::default()
        ),
        Err(MailIssue::IdempotencyConflict)
    ));
    assert!(
        matches!(resend_response(r,Response{status:500,headers:&h,body:b"{}"},Default::default()),Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
    );
}
fn smtp_config() -> serde_json::Value {
    json!({"sender":"sender@example.test","security":"starttls","authentication":"plain","username":"user@example.test","ehlo_name":"client.example.test"})
}
#[test]
fn smtp_configuration_is_strict_and_endpoint_bound() {
    let c = smtp_config();
    assert!(configure("smtp-mail", "1.0.0", Some(&c), &["send"]).is_ok());
    for key in c.as_object().unwrap().keys() {
        let mut b = c.clone();
        b.as_object_mut().unwrap().remove(key);
        assert!(configure("smtp-mail", "1.0.0", Some(&b), &["send"]).is_err());
    }
    for (field, value) in [
        ("security", "cleartext"),
        ("authentication", "auto"),
        ("username", "bad\r\n"),
        ("ehlo_name", "bad\r\n"),
    ] {
        let mut b = c.clone();
        b[field] = json!(value);
        assert!(configure("smtp-mail", "1.0.0", Some(&b), &["send"]).is_err());
    }
    let request = ProviderRequest {
        operations: vec!["send".into()],
        origins: vec!["smtp://SMTP.EXAMPLE.TEST:587".into()],
        credential_env: "TEST_KEY".into(),
        maximum_bytes: 1000,
        timeout_nanoseconds: 1000000000,
        adapter: Some(AdapterBinding {
            name: "mail".into(),
            implementation: "smtp-mail".into(),
            version: "1.0.0".into(),
            config: Some(c),
        }),
    };
    assert!(request.validate().is_ok());
    assert_eq!(
        origin(&request.origins[0]).unwrap(),
        "smtp://smtp.example.test:587"
    );
    for endpoint in [
        "smtps://smtp.example.test:465",
        "smtp://smtp.example.test",
        "smtp://smtp.example.test:0",
        "smtp://user:pass@smtp.example.test:587",
        "smtp://smtp.example.test:587/path",
        "smtp://smtp.example.test:587?x=y",
    ] {
        let mut b = request.clone();
        b.origins = vec![endpoint.into()];
        assert!(b.validate().is_err(), "{endpoint}");
    }
    let mut b = request;
    b.adapter.as_mut().unwrap().implementation = "resend-mail".into();
    b.adapter.as_mut().unwrap().config = Some(json!({"sender":"sender@example.test"}));
    assert!(b.validate().is_err());
}

#[test]
fn resend_named_conflicts_distinguish_temporary_work_and_changed_payload() {
    let (_, r) =
        resend_request(&config(), &email(), &recipients_list(), Default::default()).unwrap();
    let headers: BTreeMap<String, Vec<String>> =
        [("content-type".into(), vec!["application/json".into()])].into();
    for name in [
        "invalid_idempotent_request",
        "concurrent_idempotent_requests",
        "resource_locked",
        "unknown",
    ] {
        let body = json!({"name":name}).to_string();
        let result = resend_response(
            r.clone(),
            Response {
                status: 409,
                headers: &headers,
                body: body.as_bytes(),
            },
            Default::default(),
        );
        match name {
            "invalid_idempotent_request" => {
                assert!(matches!(result, Err(MailIssue::IdempotencyConflict)))
            }
            "unknown" => assert!(
                matches!(result,Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
            ),
            _ => assert!(matches!(result, Err(MailIssue::Unavailable))),
        }
    }
    for body in [
        b"{}".as_slice(),
        b"{",
        br#"{"name":"invalid_idempotent_request","name":"resource_locked"}"#,
        b"\xff",
    ] {
        assert!(
            matches!(resend_response(r.clone(),Response{status:409,headers:&headers,body},Default::default()),Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
        );
    }
}
