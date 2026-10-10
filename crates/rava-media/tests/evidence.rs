use rava_media::{AudioIssue, evidence::audio_issue};
use rava_source::{
    diagnostic::{FactValue, Reason},
    evidence::{EvidenceBuilder, ReasonIdentity},
    identity::*,
};

#[test]
fn every_audio_reason_case_is_exact_and_has_no_media_content() {
    let names = [
        "UnsupportedContainer",
        "UnsupportedCodec",
        "MalformedMedia",
        "LimitExceeded",
        "AmbiguousTracks",
    ];
    let values = [
        AudioIssue::UnsupportedContainer,
        AudioIssue::UnsupportedCodec,
        AudioIssue::MalformedMedia,
        AudioIssue::LimitExceeded,
        AudioIssue::AmbiguousTracks,
    ];
    let module = ModuleIdentity::Core {
        catalog_digest: "a".repeat(64),
    };
    let ty = PublicTypeIdentity {
        snapshot: None,
        form: InlineType::Named {
            declaration: SymbolKey {
                module: module.clone(),
                kind: SymbolKind::Variant,
                name: vec!["AudioIssue".into()],
            },
            arguments: vec![],
            opaque: false,
        },
    };
    let cases: Vec<_> = names
        .iter()
        .map(|name| PublicCaseIdentity {
            snapshot: None,
            key: SymbolKey {
                module: module.clone(),
                kind: SymbolKind::Case,
                name: vec!["AudioIssue".into(), (*name).into()],
            },
        })
        .collect();
    for (index, value) in values.iter().enumerate() {
        let mut report = EvidenceBuilder::new(Reason::LibraryFailure).unwrap();
        audio_issue(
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
        assert_eq!(report.facts.len(), 1);
        assert!(
            matches!(&report.facts[0].value, FactValue::FailureReason {case_identity: Some(case), ..} if case == &cases[index])
        );
    }
}
