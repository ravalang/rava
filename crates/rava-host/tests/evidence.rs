use rava_host::{Persistence, ReadIssue, WriteIssue, WriteState, evidence};
use rava_source::{
    diagnostic::{FactValue, Reason},
    evidence::{EvidenceBuilder, OmissionCause, ReasonIdentity, WriteProgress},
    identity::{
        InlineType, ModuleIdentity, PublicCaseIdentity, PublicTypeIdentity, SymbolKey, SymbolKind,
    },
};

fn identities(name: &str, cases: &[&str]) -> (PublicTypeIdentity, Vec<PublicCaseIdentity>) {
    let module = ModuleIdentity::Core {
        catalog_digest: "a".repeat(64),
    };
    let ty = PublicTypeIdentity {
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
    };
    let cases = cases
        .iter()
        .map(|case| PublicCaseIdentity {
            snapshot: None,
            key: SymbolKey {
                module: module.clone(),
                kind: SymbolKind::Case,
                name: vec![name.into(), (*case).into()],
            },
        })
        .collect();
    (ty, cases)
}

#[test]
fn every_file_reason_case_retains_exact_identity_and_protects_payloads() {
    let names = [
        "Missing",
        "Denied",
        "TooLarge",
        "InvalidPath",
        "Interrupted",
        "Other",
    ];
    let (ty, cases) = identities("FileReadIssue", &names);
    let values = [
        ReadIssue::Missing,
        ReadIssue::Denied,
        ReadIssue::TooLarge,
        ReadIssue::InvalidPath,
        ReadIssue::Interrupted(b"PRIVATE_READ_BYTES".to_vec()),
        ReadIssue::Other("safe-read-code"),
    ];
    for (index, value) in values.iter().enumerate() {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        assert_eq!(
            evidence::file_read(
                value,
                ReasonIdentity {
                    ty: &ty,
                    cases: &cases
                },
                &mut report,
                None
            )
            .unwrap(),
            Some(0)
        );
        let report = report.finish().unwrap();
        assert!(
            matches!(&report.facts[0].value, FactValue::FailureReason {case_identity: Some(case), ..} if case == &cases[index])
        );
        assert!(!format!("{report:?}").contains("PRIVATE_READ_BYTES"));
    }
    let names = [
        "Denied",
        "AlreadyExists",
        "Conflict",
        "TooLarge",
        "UnsupportedGuarantee",
        "Interrupted",
        "Other",
    ];
    let (ty, cases) = identities("FileWriteIssue", &names);
    let values = [
        WriteIssue::Denied,
        WriteIssue::AlreadyExists,
        WriteIssue::Conflict,
        WriteIssue::TooLarge,
        WriteIssue::UnsupportedGuarantee,
        WriteIssue::Interrupted(WriteState::CommitUnknown),
        WriteIssue::Other("safe-write-code"),
    ];
    for (index, value) in values.iter().enumerate() {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        evidence::file_write(
            value,
            ReasonIdentity {
                ty: &ty,
                cases: &cases,
            },
            &mut report,
            None,
        )
        .unwrap();
        let report = report.finish().unwrap();
        assert!(
            matches!(&report.facts[0].value, FactValue::FailureReason {case_identity: Some(case), ..} if case == &cases[index])
        );
        assert_eq!(
            report
                .facts
                .iter()
                .filter(|f| matches!(f.value, FactValue::WriteProgress { .. }))
                .count(),
            usize::from(index == 5)
        );
    }
}

#[test]
fn write_and_persistence_progress_follow_only_actual_observations() {
    let values = [
        WriteState::NoWrite,
        WriteState::PartialWrite {
            byte_count: 9001,
            content_hash: "PRIVATE_HASH".into(),
        },
        WriteState::CommitUnknown,
    ];
    for (index, value) in values.iter().enumerate() {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        evidence::write_progress(value, &mut report, None).unwrap();
        let report = report.finish().unwrap();
        match (&report.facts[0].value, index) {
            (
                FactValue::WriteProgress {
                    state: WriteProgress::NoWrite,
                },
                0,
            ) => {}
            (
                FactValue::WriteProgress {
                    state: WriteProgress::PartialWrite { bytes },
                },
                1,
            ) => assert_eq!(bytes.as_str(), "9001"),
            (
                FactValue::WriteProgress {
                    state: WriteProgress::CommitUnknown,
                },
                2,
            ) => {}
            _ => panic!("wrong progress: {report:?}"),
        }
        assert!(!format!("{report:?}").contains("PRIVATE_HASH"));
        assert_eq!(
            report.facts.iter().any(|f| matches!(
                f.value,
                FactValue::EvidenceOmitted {
                    cause: OmissionCause::Protected,
                    amount: None
                }
            )),
            index == 1
        );
    }
    for (value, expected) in [
        (Persistence::Accepted, "accepted"),
        (Persistence::Written, "written"),
        (Persistence::Durable, "durable"),
    ] {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        evidence::persistence(value, &mut report, None).unwrap();
        let report = report.finish().unwrap();
        assert!(
            matches!(&report.facts[0].value, FactValue::PersistenceProgress {completed} if completed.name() == expected)
        );
    }
}

#[test]
fn near_capacity_partial_write_never_returns_a_trimmed_fact_index() {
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
    let state = WriteState::PartialWrite {
        byte_count: 1,
        content_hash: "PRIVATE_HASH".into(),
    };
    assert_eq!(
        evidence::write_progress(&state, &mut report, None).unwrap(),
        None
    );
    assert!(report.stopped());
    let report = report.finish().unwrap();
    assert!(
        report
            .facts
            .iter()
            .all(|f| !matches!(f.value, FactValue::WriteProgress { .. }))
    );
    assert!(report.facts.iter().any(|f| matches!(
        f.value,
        FactValue::EvidenceOmitted {
            cause: OmissionCause::Protected,
            amount: None
        }
    )));
    assert!(report.facts.iter().any(|f| matches!(
        f.value,
        FactValue::EvidenceOmitted {
            cause: OmissionCause::Limit,
            ..
        }
    )));
}
