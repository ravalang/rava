#[path = "support/mail_host.rs"]
mod mail_host;
#[path = "support/smtp_fixture.rs"]
mod smtp_fixture;
use mail_host::*;
use rava_host::{providers::ServiceKind, transport::Cancellation};
use rava_services::{
    contracts::*,
    mail::{Attachment, Email},
};
use smtp_fixture::*;
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
fn message() -> Email {
    Email {
        subject: "Relatório 🦉".into(),
        body: "First line\n.\nÚltima linha".into(),
        html: Some("<p>Relatório</p>".into()),
        attachments: vec![Attachment {
            name: "dados.bin".into(),
            bytes: Arc::from([0, 1, 2, 255]),
            media_type: "application/octet-stream".into(),
        }],
    }
}
fn to() -> Vec<String> {
    vec!["a@example.test".into(), "b@example.test".into()]
}
fn call(setup: &Setup, key: Option<&str>) -> Result<DeliveryReport, MailIssue<u128, i128>> {
    let (h, g, _) = setup.host();
    let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
    let result = h.send_message(
        p,
        &to(),
        &message(),
        key,
        Default::default(),
        Default::default(),
    );
    assert_eq!(h.active_provider_requests(), 0);
    result
}
#[test]
fn smtp_tls_and_starttls_authentication_matrix() {
    for tls in [false, true] {
        for auth in ["plain", "login", "xoauth2", "oauthbearer", "none"] {
            let server = Server::new(Scenario {
                starttls: tls,
                ..Default::default()
            });
            let setup = Setup::smtp(server.port, if tls { "starttls" } else { "tls" }, auth);
            let (h, g, c) = setup.host();
            let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
            assert_eq!(c.calls.load(Ordering::Relaxed), usize::from(auth != "none"));
            let r = h
                .send_message(
                    p,
                    &to(),
                    &message(),
                    None,
                    Default::default(),
                    Default::default(),
                )
                .unwrap_or_else(|e| {
                    panic!(
                        "SMTP {auth} {tls}: {e:?}; peer {:?}",
                        server.observed.lock().unwrap()
                    )
                });
            assert!(matches!(r.commitment, CommitState::Acknowledged(_)));
            assert_eq!(r.recipients.len(), 2);
            assert!(
                r.recipients
                    .iter()
                    .all(|r| r.state == MailObservation::Accepted
                        && r.scope == MailScope::Submission)
            );
            assert!(r.provenance.valid());
            assert_eq!(h.active_provider_requests(), 0);
            let observed = server.observed.lock().unwrap();
            assert_eq!(observed.len(), 1);
            let o = &observed[0];
            assert!(o.tls);
            assert!(!o.clear_auth);
            assert!(auth == "none" || o.auth_valid);
            assert_eq!(
                o.commands.iter().filter(|c| c.starts_with("EHLO ")).count(),
                if tls { 2 } else { 1 }
            );
            assert!(String::from_utf8_lossy(&o.data).contains("AAEC/w=="));
            assert!(o.final_written);
        }
    }
}
#[test]
fn smtp_recipients_and_data_rejections_have_complete_reports() {
    for codes in [vec![250, 550], vec![450, 550], vec![550, 250]] {
        let server = Server::new(Scenario {
            rcpt: codes.clone(),
            ..Default::default()
        });
        let r = call(&Setup::smtp(server.port, "tls", "plain"), None);
        let Err(MailIssue::Incomplete(p)) = r else {
            panic!("expected partial {r:?}")
        };
        for (code, r) in codes.iter().zip(&p.report.recipients) {
            assert_eq!(
                r.state,
                if *code == 250 {
                    MailObservation::Accepted
                } else {
                    MailObservation::Rejected
                }
            );
        }
        assert_eq!(p.report.recipients.len(), 2);
        assert_eq!(server.count(), 1);
        if codes.iter().all(|c| *c != 250) {
            assert_eq!(p.commitment, CommitState::Rejected);
            assert!(server.observed.lock().unwrap()[0].data.is_empty());
        } else {
            assert!(matches!(p.commitment, CommitState::Acknowledged(_)));
        }
    }
    for (data_code, final_code) in [(554, 250), (354, 554), (354, 450)] {
        let server = Server::new(Scenario {
            data_code,
            final_code,
            ..Default::default()
        });
        let r = call(&Setup::smtp(server.port, "tls", "plain"), None);
        assert!(
            matches!(r,Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Rejected&&p.report.recipients.iter().all(|r|r.state==MailObservation::Rejected))
        );
    }
}
#[test]
fn smtp_interruption_boundary_and_acknowledged_quit_failure() {
    for stage in ["rcpt", "data", "final", "quit"] {
        let server = Server::new(Scenario {
            disconnect: stage,
            ..Default::default()
        });
        let r = call(&Setup::smtp(server.port, "tls", "plain"), None);
        match stage {
            "quit" => {
                assert!(matches!(r,Ok(p)if matches!(p.commitment,CommitState::Acknowledged(_))));
            }
            "final" => assert!(
                matches!(r,Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
            ),
            _ => assert!(
                matches!(r,Err(MailIssue::Incomplete(p))if p.commitment==CommitState::NotSubmitted)
            ),
        };
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn smtp_certificate_starttls_and_authentication_enforcement() {
    let server = Server::new(Default::default());
    let mut setup = Setup::smtp(server.port, "tls", "plain");
    setup.trust = false;
    assert!(matches!(call(&setup, None), Err(MailIssue::Denied)));
    assert!(
        server
            .observed
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.commands.is_empty())
    );
    let server = Server::new(Scenario {
        starttls: true,
        offer_starttls: false,
        ..Default::default()
    });
    assert!(matches!(
        call(&Setup::smtp(server.port, "starttls", "plain"), None),
        Err(MailIssue::UnsupportedFeature)
    ));
    assert!(
        server.observed.lock().unwrap()[0]
            .commands
            .iter()
            .all(|r| !r.starts_with("AUTH"))
    );
    let server = Server::new(Scenario {
        starttls: true,
        post_auth: "XOAUTH2".into(),
        ..Default::default()
    });
    assert!(matches!(
        call(&Setup::smtp(server.port, "starttls", "plain"), None),
        Err(MailIssue::UnsupportedFeature)
    ));
    for auth in ["plain", "login", "xoauth2", "oauthbearer"] {
        let server = Server::new(Scenario {
            reject_auth: true,
            ..Default::default()
        });
        assert!(matches!(
            call(&Setup::smtp(server.port, "tls", auth), None),
            Err(MailIssue::InvalidCredential)
        ));
    }
    let server = Server::new(Scenario {
        challenge_plain: true,
        ..Default::default()
    });
    assert!(call(&Setup::smtp(server.port, "tls", "plain"), None).is_ok());
}
#[test]
fn smtp_authority_validation_precedes_connect() {
    let server = Server::new(Default::default());
    let mut setup = Setup::smtp(server.port, "tls", "plain");
    setup.allowed = Some(vec![]);
    assert!(matches!(call(&setup, None), Err(MailIssue::Denied)));
    setup.allowed = None;
    assert!(matches!(
        call(&setup, Some("retry-key")),
        Err(MailIssue::UnsupportedFeature)
    ));
    setup.private = false;
    assert!(matches!(call(&setup, None), Err(MailIssue::Denied)));
    assert_eq!(server.count(), 0);
    setup.private = true;
    setup.credential = None;
    let (h, g, _) = setup.host();
    assert!(matches!(
        h.configure_provider(g, ServiceKind::Mail),
        Err(rava_host::providers::InitializationIssue::MissingCredential)
    ));
    assert_eq!(server.count(), 0);
    setup.auth = "none".into();
    let (h, g, c) = setup.host();
    h.configure_provider(g, ServiceKind::Mail).unwrap();
    assert_eq!(c.calls.load(Ordering::Relaxed), 0);
    h.provider_revoker(g).unwrap().revoke();
    assert!(h.configure_provider(g, ServiceKind::Mail).is_err());
    assert_eq!(server.count(), 0);
}
#[test]
fn smtp_malformed_replies_and_announced_limits() {
    for greeting in [
        "250 wrong greeting\r\n",
        "220 broken\n",
        "220-first\r\n221 mismatch\r\n",
        "220\r\n",
        "220 greeting\r\n",
    ] {
        let server = Server::new(Scenario {
            greeting: greeting.into(),
            ..Default::default()
        });
        let r = call(&Setup::smtp(server.port, "tls", "none"), None);
        if matches!(greeting, "220\r\n" | "220 greeting\r\n") {
            assert!(r.is_ok());
        } else {
            assert!(r.is_err());
        }
    }
    for stage in ["ehlo", "auth", "rcpt", "final"] {
        let server = Server::new(Scenario {
            malformed_at: stage,
            ..Default::default()
        });
        assert!(call(&Setup::smtp(server.port, "tls", "plain"), None).is_err());
    }
    for scenario in [
        Scenario {
            reply_padding: 600,
            ..Default::default()
        },
        Scenario {
            size: Some("1".into()),
            ..Default::default()
        },
        Scenario {
            size: Some("bad".into()),
            ..Default::default()
        },
    ] {
        let server = Server::new(scenario);
        assert!(call(&Setup::smtp(server.port, "tls", "plain"), None).is_err());
        assert!(server.observed.lock().unwrap()[0].data.is_empty());
    }
}
#[test]
fn smtp_deadline_cancellation_and_revocation_retain_state() {
    for stage in ["greeting", "final", "quit"] {
        for action in ["deadline", "cancel", "revoke"] {
            let server = Server::new(Scenario {
                delay_at: stage,
                ..Default::default()
            });
            let mut setup = Setup::smtp(server.port, "tls", "plain");
            setup.timeout = Duration::from_millis(if action == "deadline" { 150 } else { 2000 });
            let (h, g, _) = setup.host();
            let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
            let cancel = Cancellation::default();
            let revoker = h.provider_revoker(g).unwrap();
            let thread = if action != "deadline" {
                let c = cancel.clone();
                let o = server.observed.clone();
                Some(std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(1);
                    loop {
                        if o.lock().unwrap().iter().any(|r| r.stage == stage)
                            || Instant::now() > until
                        {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    if action == "cancel" {
                        c.cancel()
                    } else {
                        revoker.revoke()
                    }
                }))
            } else {
                None
            };
            let r = h.send_message(p, &to(), &message(), None, Default::default(), cancel);
            if let Some(t) = thread {
                t.join().unwrap();
            }
            assert_eq!(h.active_provider_requests(), 0);
            if stage == "greeting" {
                assert!(matches!(
                    r,
                    Err(MailIssue::Cancelled(CommitState::NotSubmitted))
                        | Err(MailIssue::DeadlineExceeded(CommitState::NotSubmitted))
                ));
            } else {
                let Err(MailIssue::Incomplete(part)) = r else {
                    panic!("{stage} {action}: {r:?}")
                };
                if stage == "final" {
                    assert_eq!(part.commitment, CommitState::Unknown);
                } else {
                    assert!(matches!(part.commitment, CommitState::Acknowledged(_)));
                }
            }
        }
    }
}

#[path = "support/mail_http.rs"]
mod mail_http;
#[test]
fn resend_sends_exact_bytes_and_provider_side_idempotency() {
    let server = mail_http::Server::ledger();
    let (h, g, _) = Setup::resend(server.port).host();
    let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
    let first = h
        .send_message(
            p,
            &to(),
            &message(),
            Some("delivery-42"),
            Default::default(),
            Default::default(),
        )
        .unwrap();
    let second = h
        .send_message(
            p,
            &to(),
            &message(),
            Some("delivery-42"),
            Default::default(),
            Default::default(),
        )
        .unwrap();
    assert_eq!(first.identity, second.identity);
    let mut changed = message();
    changed.subject = "different subject".into();
    assert!(matches!(
        h.send_message(
            p,
            &to(),
            &changed,
            Some("delivery-42"),
            Default::default(),
            Default::default()
        ),
        Err(MailIssue::IdempotencyConflict)
    ));
    assert_eq!(server.count(), 3);
    assert_eq!(h.active_provider_requests(), 0);
    for request in server.requests.lock().unwrap().iter() {
        assert_eq!(request.route, "POST /emails HTTP/1.1");
        assert!(request.authorized);
        assert_eq!(request.key.as_deref(), Some("delivery-42"));
        let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
        assert_eq!(body["attachments"][0]["content"], "AAEC/w==");
        assert_eq!(body["from"], "sender@example.test");
        assert_eq!(body["to"], serde_json::json!(to()));
    }
}
#[test]
fn resend_errors_partial_receipts_and_one_attempt() {
    for code in [200, 400, 401, 403, 409, 429, 500] {
        let mut response = mail_http::Reply::json(
            code,
            if code == 409 {
                serde_json::json!({"name":"invalid_idempotent_request"})
            } else {
                serde_json::json!({"id":"receipt-1"})
            },
        );
        response.headers.push_str("Retry-After: 2\r\n");
        let server = mail_http::Server::scripted(vec![response]);
        let result = call(&Setup::resend(server.port), None);
        match code {
            200 => assert!(matches!(result,Ok(r)if r.identity.as_deref()==Some("receipt-1"))),
            400 => assert!(matches!(result, Err(MailIssue::InvalidDocument))),
            401 => assert!(matches!(result, Err(MailIssue::InvalidCredential))),
            403 => assert!(matches!(result, Err(MailIssue::Denied))),
            409 => assert!(matches!(result, Err(MailIssue::IdempotencyConflict))),
            429 => assert!(
                matches!(result,Err(MailIssue::RateLimited(a))if a.after==Some(2_000_000_000))
            ),
            _ => assert!(
                matches!(result,Err(MailIssue::Incomplete(p))if p.commitment==CommitState::Unknown)
            ),
        };
        assert_eq!(server.count(), 1);
    }
    for value in [
        serde_json::json!({"id":"receipt-1"}),
        serde_json::json!({"wrong":true}),
    ] {
        let mut response = mail_http::Reply::json(200, value.clone());
        response.extra_length = 8;
        let server = mail_http::Server::scripted(vec![response]);
        let result = call(&Setup::resend(server.port), None);
        let Err(MailIssue::Incomplete(p)) = result else {
            panic!("expected partial {result:?}")
        };
        if value.get("id").is_some() {
            assert!(matches!(p.commitment, CommitState::Acknowledged(_)));
        } else {
            assert_eq!(p.commitment, CommitState::Unknown);
        }
        assert_eq!(server.count(), 1);
    }
}
#[test]
fn resend_deadline_cancel_and_revocation_keep_transmitted_state() {
    for after_headers in [false, true] {
        for mode in ["deadline", "cancel", "revoke"] {
            let mut response =
                mail_http::Reply::json(200, serde_json::json!({"id":"accepted-receipt"}));
            if after_headers {
                response.after = Duration::from_secs(5);
                response.extra_length = 7;
            } else {
                response.before = Duration::from_secs(5);
            }
            let server = mail_http::Server::scripted(vec![response]);
            let mut setup = Setup::resend(server.port);
            setup.timeout = Duration::from_millis(if mode == "deadline" { 150 } else { 2000 });
            let (h, g, _) = setup.host();
            let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
            let c = Cancellation::default();
            let revoker = h.provider_revoker(g).unwrap();
            let thread = if mode != "deadline" {
                let c = c.clone();
                let r = server.requests.clone();
                Some(std::thread::spawn(move || {
                    let until = Instant::now() + Duration::from_secs(1);
                    while r.lock().unwrap().is_empty() && Instant::now() < until {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                    if mode == "cancel" {
                        c.cancel()
                    } else {
                        revoker.revoke()
                    }
                }))
            } else {
                None
            };
            let result = h.send_message(p, &to(), &message(), None, Default::default(), c);
            if let Some(t) = thread {
                t.join().unwrap();
            }
            let Err(MailIssue::Incomplete(part)) = result else {
                panic!("expected uncertain/partial submission {result:?}")
            };
            if after_headers {
                assert!(matches!(part.commitment, CommitState::Acknowledged(_)));
            } else {
                assert_eq!(part.commitment, CommitState::Unknown);
            }
            assert_eq!(h.active_provider_requests(), 0);
            assert_eq!(server.count(), 1);
        }
    }
}
#[test]
fn resend_denial_empty_lists_and_cancel_do_not_connect() {
    let server = mail_http::Server::ledger();
    let mut setup = Setup::resend(server.port);
    setup.allowed = Some(vec![]);
    assert!(matches!(call(&setup, None), Err(MailIssue::Denied)));
    setup.allowed = None;
    let (h, g, _) = setup.host();
    let p = h.configure_provider(g, ServiceKind::Mail).unwrap();
    assert!(matches!(
        h.send_message(
            p,
            &[],
            &message(),
            None,
            Default::default(),
            Default::default()
        ),
        Err(MailIssue::InvalidRecipient)
    ));
    assert!(matches!(
        h.send_message(
            p,
            &to(),
            &message(),
            Some("bad key"),
            Default::default(),
            Default::default()
        ),
        Err(MailIssue::InvalidDocument)
    ));
    let c = Cancellation::default();
    c.cancel();
    assert!(matches!(
        h.send_message(p, &to(), &message(), None, Default::default(), c),
        Err(MailIssue::Cancelled(CommitState::NotSubmitted))
    ));
    assert_eq!(server.count(), 0);
}

#[test]
fn smtp_long_credentials_use_challenges_and_reject_bad_base64() {
    for mechanism in ["plain", "login", "xoauth2", "oauthbearer"] {
        let secret = "synthetic".repeat(1200);
        let server = Server::new(Scenario {
            expected_credential: secret.clone(),
            ..Default::default()
        });
        let mut setup = Setup::smtp(server.port, "tls", mechanism);
        setup.credential = Some(secret);
        assert!(call(&setup, None).is_ok());
        assert!(server.observed.lock().unwrap()[0].auth_valid);
        let server = Server::new(Scenario {
            invalid_challenge: true,
            ..Default::default()
        });
        assert!(matches!(
            call(&Setup::smtp(server.port, "tls", mechanism), None),
            Err(MailIssue::InvalidResponse)
        ));
        assert!(server.observed.lock().unwrap()[0].data.is_empty());
    }
}
