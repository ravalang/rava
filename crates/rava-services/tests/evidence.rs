use rava_services::{
    contracts::*,
    evidence::{self, ServiceIdentities},
};
use rava_source::{
    diagnostic::{FactValue, Reason},
    evidence::{EvidenceBuilder, EvidenceError, OmissionCause, ReasonIdentity, ServiceProgress},
    identity::*,
};

const PRIVATE: &str = "PRIVATE_BODY_URL_RECEIPT_RECIPIENT";
fn identity(name: &str, names: &[&str]) -> (PublicTypeIdentity, Vec<PublicCaseIdentity>) {
    let module = ModuleIdentity::Core {
        catalog_digest: "a".repeat(64),
    };
    (
        PublicTypeIdentity {
            snapshot: None,
            form: InlineType::Named {
                declaration: SymbolKey {
                    module: module.clone(),
                    kind: SymbolKind::Variant,
                    name: vec![name.into()],
                },
                arguments: vec![],
                opaque: false,
            },
        },
        names
            .iter()
            .map(|case| PublicCaseIdentity {
                snapshot: None,
                key: SymbolKey {
                    module: module.clone(),
                    kind: SymbolKind::Case,
                    name: vec![name.into(), (*case).into()],
                },
            })
            .collect(),
    )
}
fn checked<T>(
    name: &str,
    names: &[&str],
    values: &[T],
    project: impl Fn(
        &T,
        ReasonIdentity<'_>,
        &mut EvidenceBuilder,
    ) -> Result<Option<usize>, EvidenceError>,
) {
    assert_eq!(names.len(), values.len());
    let (ty, cases) = identity(name, names);
    for (index, value) in values.iter().enumerate() {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        assert_eq!(
            project(
                value,
                ReasonIdentity {
                    ty: &ty,
                    cases: &cases
                },
                &mut report
            )
            .unwrap(),
            Some(0)
        );
        let report = report.finish().unwrap();
        assert!(
            matches!(&report.facts[0].value, FactValue::FailureReason {case_identity: Some(case), ..} if case == &cases[index]),
            "{name}: {}",
            names[index]
        );
        assert!(!format!("{report:?}").contains(PRIVATE));
        assert!(report.facts.iter().all(|fact| fact.origin.is_none()));
    }
}
fn ids(reason: ReasonIdentity<'_>) -> ServiceIdentities<'_> {
    ServiceIdentities {
        reason,
        termination: None,
        pending: None,
    }
}
fn advice() -> RetryAdvice<&'static str, &'static str> {
    RetryAdvice {
        after: Some(PRIVATE),
        at: Some(PRIVATE),
    }
}
fn safe() -> SafeDiagnostic {
    SafeDiagnostic {
        code: "documented-provider-code".into(),
    }
}
fn receipt() -> ServiceReceipt {
    ServiceReceipt {
        identity: PRIVATE.into(),
    }
}
fn coverage() -> InputCoverage {
    InputCoverage {
        input_identity: PRIVATE.into(),
        references: vec![PRIVATE.into()],
        complete: false,
    }
}
fn provenance() -> ServiceProvenance {
    ServiceProvenance {
        adapter: PRIVATE.into(),
        adapter_version: PRIVATE.into(),
        provider: PRIVATE.into(),
        requested_model: PRIVATE.into(),
        reported_model: Some(PRIVATE.into()),
        request_identity: Some(PRIVATE.into()),
        configuration_fingerprint: PRIVATE.into(),
        input_identity: PRIVATE.into(),
        requested_features: vec![PRIVATE.into()],
        transformations: vec![PRIVATE.into()],
    }
}
fn transcript() -> PartialTranscript<&'static str, &'static str> {
    PartialTranscript {
        content: Transcript {
            content: PRIVATE,
            segments: vec![SpeechSegment {
                start: PRIVATE,
                end: PRIVATE,
                text: PRIVATE,
                speaker: Some(PRIVATE.into()),
            }],
            language: PRIVATE.into(),
            confidence: None,
            provenance: provenance(),
        },
        coverage: coverage(),
        reason: TerminationReason::Truncated,
        commitment: CommitState::Unknown,
    }
}
fn summary() -> PartialSummary<&'static str> {
    PartialSummary {
        content: Summary {
            content: PRIVATE,
            coverage: coverage(),
            confidence: None,
            provenance: provenance(),
        },
        coverage: coverage(),
        reason: TerminationReason::ProviderStopped,
        commitment: CommitState::Rejected,
    }
}
fn delivery() -> PartialDelivery {
    PartialDelivery {
        report: DeliveryReport {
            identity: Some(PRIVATE.into()),
            recipients: vec![RecipientReport {
                recipient: PRIVATE.into(),
                state: MailObservation::Delivered,
                scope: MailScope::RecipientServer,
                receipt: Some(PRIVATE.into()),
            }],
            commitment: CommitState::Acknowledged(receipt()),
            provenance: provenance(),
        },
        reason: TerminationReason::Cancelled,
        commitment: CommitState::Unknown,
    }
}

#[test]
fn all_47_service_reason_cases_have_exact_typed_roots_and_protected_payloads() {
    checked(
        "InitializationIssue",
        &[
            "AdapterUnavailable",
            "MissingCredential",
            "IncompatibleVersion",
            "InvalidConfiguration",
            "Denied",
            "UnsupportedFeature",
        ],
        &[
            InitializationIssue::AdapterUnavailable,
            InitializationIssue::MissingCredential,
            InitializationIssue::IncompatibleVersion,
            InitializationIssue::InvalidConfiguration,
            InitializationIssue::Denied,
            InitializationIssue::UnsupportedFeature,
        ],
        |v, i, b| evidence::initialization(v, i, b, None),
    );
    checked(
        "PendingSpeechIssue",
        &[
            "RateLimited",
            "Unavailable",
            "InvalidResponse",
            "Other",
            "QuotaExhausted",
        ],
        &[
            PendingSpeechIssue::RateLimited(advice()),
            PendingSpeechIssue::Unavailable,
            PendingSpeechIssue::InvalidResponse,
            PendingSpeechIssue::Other(safe()),
            PendingSpeechIssue::QuotaExhausted,
        ],
        |v, i, b| evidence::pending(v, i, b, None),
    );
    checked(
        "SpeechIssue",
        &[
            "UnsupportedFeature",
            "UnsupportedLanguage",
            "InvalidCredential",
            "Denied",
            "RateLimited",
            "Unavailable",
            "DeadlineExceeded",
            "Cancelled",
            "Incomplete",
            "InvalidResponse",
            "Other",
            "Pending",
            "QuotaExhausted",
        ],
        &[
            SpeechIssue::UnsupportedFeature,
            SpeechIssue::UnsupportedLanguage,
            SpeechIssue::InvalidCredential,
            SpeechIssue::Denied,
            SpeechIssue::RateLimited(advice()),
            SpeechIssue::Unavailable,
            SpeechIssue::DeadlineExceeded(CommitState::Unknown),
            SpeechIssue::Cancelled(CommitState::NotSubmitted),
            SpeechIssue::Incomplete(Box::new(transcript())),
            SpeechIssue::InvalidResponse,
            SpeechIssue::Other(safe()),
            SpeechIssue::Pending(Box::new(PendingTranscription {
                receipt: receipt(),
                issue: PendingSpeechIssue::Other(safe()),
            })),
            SpeechIssue::QuotaExhausted,
        ],
        |v, i, b| evidence::speech(v, ids(i), b, None),
    );
    checked(
        "TextServiceIssue",
        &[
            "UnsupportedFeature",
            "UnsupportedLanguage",
            "InvalidCredential",
            "Denied",
            "RateLimited",
            "Unavailable",
            "DeadlineExceeded",
            "Cancelled",
            "Incomplete",
            "Refused",
            "InvalidResponse",
            "Other",
            "QuotaExhausted",
        ],
        &[
            TextServiceIssue::UnsupportedFeature,
            TextServiceIssue::UnsupportedLanguage,
            TextServiceIssue::InvalidCredential,
            TextServiceIssue::Denied,
            TextServiceIssue::RateLimited(advice()),
            TextServiceIssue::Unavailable,
            TextServiceIssue::DeadlineExceeded(CommitState::Unknown),
            TextServiceIssue::Cancelled(CommitState::NotSubmitted),
            TextServiceIssue::Incomplete(Box::new(summary())),
            TextServiceIssue::Refused,
            TextServiceIssue::InvalidResponse,
            TextServiceIssue::Other(safe()),
            TextServiceIssue::QuotaExhausted,
        ],
        |v, i, b| evidence::text(v, ids(i), b, None),
    );
    checked(
        "MailIssue",
        &[
            "InvalidRecipient",
            "InvalidDocument",
            "InvalidCredential",
            "Denied",
            "RateLimited",
            "Unavailable",
            "DeadlineExceeded",
            "Cancelled",
            "Incomplete",
            "InvalidResponse",
            "Other",
            "UnsupportedFeature",
            "IdempotencyConflict",
            "QuotaExhausted",
        ],
        &[
            MailIssue::InvalidRecipient,
            MailIssue::InvalidDocument,
            MailIssue::InvalidCredential,
            MailIssue::Denied,
            MailIssue::RateLimited(advice()),
            MailIssue::Unavailable,
            MailIssue::DeadlineExceeded(CommitState::Unknown),
            MailIssue::Cancelled(CommitState::NotSubmitted),
            MailIssue::Incomplete(Box::new(delivery())),
            MailIssue::InvalidResponse,
            MailIssue::Other(safe()),
            MailIssue::UnsupportedFeature,
            MailIssue::IdempotencyConflict,
            MailIssue::QuotaExhausted,
        ],
        |v, i, b| evidence::mail(v, ids(i), b, None),
    );
}

#[test]
fn retained_commitment_is_independent_from_reason_names_and_receipts_are_protected() {
    for (state, expected, present) in [
        (
            CommitState::NotSubmitted,
            ServiceProgress::NotSubmitted,
            false,
        ),
        (CommitState::Rejected, ServiceProgress::Rejected, false),
        (
            CommitState::Acknowledged(receipt()),
            ServiceProgress::Acknowledged,
            true,
        ),
        (CommitState::Unknown, ServiceProgress::Unknown, false),
    ] {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        evidence::commitment(&state, &mut report, None).unwrap();
        let report = report.finish().unwrap();
        assert!(
            matches!(report.facts[0].value, FactValue::ServiceProgress {state, receipt_present} if state == expected && receipt_present == present)
        );
        assert_eq!(
            report.facts.iter().any(|f| matches!(
                f.value,
                FactValue::EvidenceOmitted {
                    cause: OmissionCause::Protected,
                    amount: None
                }
            )),
            present
        );
        assert!(!format!("{report:?}").contains(PRIVATE));
    }
    // A nested delivery report does not replace the partial operation's actual
    // retained commitment or imply that its acknowledged receipt is current.
    let names = [
        "InvalidRecipient",
        "InvalidDocument",
        "InvalidCredential",
        "Denied",
        "RateLimited",
        "Unavailable",
        "DeadlineExceeded",
        "Cancelled",
        "Incomplete",
        "InvalidResponse",
        "Other",
        "UnsupportedFeature",
        "IdempotencyConflict",
        "QuotaExhausted",
    ];
    let (ty, cases) = identity("MailIssue", &names);
    let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    evidence::mail::<(), ()>(
        &MailIssue::Incomplete(Box::new(delivery())),
        ids(ReasonIdentity {
            ty: &ty,
            cases: &cases,
        }),
        &mut report,
        None,
    )
    .unwrap();
    let report = report.finish().unwrap();
    assert!(report.facts.iter().any(|f| matches!(
        f.value,
        FactValue::ServiceProgress {
            state: ServiceProgress::Unknown,
            receipt_present: false
        }
    )));
    assert!(!report.facts.iter().any(|f| matches!(
        f.value,
        FactValue::ServiceProgress {
            state: ServiceProgress::Acknowledged,
            ..
        }
    )));
}

#[test]
fn typed_causes_follow_root_and_do_not_invent_pending_commitment() {
    let names = [
        "UnsupportedFeature",
        "UnsupportedLanguage",
        "InvalidCredential",
        "Denied",
        "RateLimited",
        "Unavailable",
        "DeadlineExceeded",
        "Cancelled",
        "Incomplete",
        "InvalidResponse",
        "Other",
        "Pending",
    ];
    let (ty, cases) = identity("SpeechIssue", &names);
    let (pending_ty, pending_cases) = identity(
        "PendingSpeechIssue",
        &["RateLimited", "Unavailable", "InvalidResponse", "Other"],
    );
    let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    let value = SpeechIssue::<(), (), ()>::Pending(Box::new(PendingTranscription {
        receipt: receipt(),
        issue: PendingSpeechIssue::Unavailable,
    }));
    evidence::speech(
        &value,
        ServiceIdentities {
            reason: ReasonIdentity {
                ty: &ty,
                cases: &cases,
            },
            pending: Some(ReasonIdentity {
                ty: &pending_ty,
                cases: &pending_cases,
            }),
            termination: None,
        },
        &mut report,
        None,
    )
    .unwrap();
    let report = report.finish().unwrap();
    assert_eq!(report.causes, [(0, 1)]);
    assert!(
        matches!(&report.facts[1].value, FactValue::FailureReason {case_identity: Some(case), ..} if case == &pending_cases[1])
    );
    assert!(
        !report
            .facts
            .iter()
            .any(|f| matches!(f.value, FactValue::ServiceProgress { .. }))
    );
}

#[test]
fn partial_failure_stops_before_its_discarded_typed_suffix() {
    let names = [
        "UnsupportedFeature",
        "UnsupportedLanguage",
        "InvalidCredential",
        "Denied",
        "RateLimited",
        "Unavailable",
        "DeadlineExceeded",
        "Cancelled",
        "Incomplete",
        "InvalidResponse",
        "Other",
        "Pending",
    ];
    let (ty, cases) = identity("SpeechIssue", &names);
    let (bad_ty, bad_cases) = identity("TerminationReason", &["Wrong", "Wrong", "Wrong", "Wrong"]);
    let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
    for _ in 0..63 {
        report
            .push(
                &FactValue::Operation("observed".into()),
                None,
                rava_source::diagnostic::Knowledge::Established,
            )
            .unwrap();
    }
    let value = SpeechIssue::<_, _, ()>::Incomplete(Box::new(transcript()));
    let result = evidence::speech(
        &value,
        ServiceIdentities {
            reason: ReasonIdentity {
                ty: &ty,
                cases: &cases,
            },
            termination: Some(ReasonIdentity {
                ty: &bad_ty,
                cases: &bad_cases,
            }),
            pending: None,
        },
        &mut report,
        None,
    );
    // Visiting the discarded termination would reject its deliberately invalid
    // descriptor. The first omission already exhausted this traversal.
    assert_eq!(result.unwrap(), None);
    assert!(report.stopped());
    let report = report.finish().unwrap();
    assert!(
        report
            .facts
            .iter()
            .all(|f| !matches!(f.value, FactValue::ServiceProgress { .. }))
    );
}
