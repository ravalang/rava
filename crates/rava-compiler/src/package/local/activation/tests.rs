use super::*;
use crate::package::local::{
    configured_capture::ConfiguredLocalCapture, snapshots::SnapshotNodeInput,
};
use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{Explanation, FactValue, Proposal, ProposalKind, Reason, SourceEdit},
};

use crate::configuration_fixture;

#[test]
fn retained_originals_include_fact_validation_and_edit_sources_without_labels() {
    let mut sources = SourceStore::default();
    let mut source = |name: &str, text: &str| {
        sources
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
            .as_ref()
            .clone()
    };
    let manifest = source(
        "/app/rava.toml",
        "[project]\nname='evidence'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n'App.Types'='types.rava'\n'App.Other'='other.rava'\n",
    );
    let application = source(
        "/app/main.rava",
        "domain App\r\n# café 🌱\r\ndef main() ret Int =\r\n  return 42\r\n",
    );
    let types = source(
        "/app/types.rava",
        "domain App.Types\npublic type Box has\n  value of Int\n",
    );
    let other = source(
        "/app/other.rava",
        "domain App.Other\npublic def helper() ret Int =\n  return 21\n",
    );
    let capture = ConfiguredLocalCapture::from_snapshots(
        vec![SnapshotNodeInput {
            manifest: manifest.clone(),
            files: vec![
                ("main.rava".into(), application.clone()),
                ("other.rava".into(), other.clone()),
                ("types.rava".into(), types.clone()),
            ],
            local_edges: vec![],
        }],
        Arc::new(configuration_fixture::configuration(crate::package::hash)),
        0,
    )
    .unwrap();
    let primary = application.span(0..6).unwrap();
    let fact = types.span(0..6).unwrap();
    let validation = other.span(0..6).unwrap();
    let edit = manifest.span(0..9).unwrap();
    let mut diagnostic = Diagnostic::at("E_TYPE", "R015", "original sources", primary);
    let mut explanation = Explanation::new(Reason::TypeMismatch);
    explanation.fact(
        FactValue::Operation("read the original field".into()),
        Some(fact),
    );
    explanation.validation_sources.push(validation);
    explanation.proposals.push(Proposal {
        kind: ProposalKind::Hint,
        preferred: false,
        needs_ownership_check: true,
        message: "update the original declaration".into(),
        preview: String::new(),
        preview_changes: vec![],
        assumption: None,
        edits: vec![SourceEdit {
            span: edit,
            replacement: "[project]".into(),
        }],
        evidence: vec![0],
        validation: None,
    });
    diagnostic.explanation = Some(Box::new(explanation));
    let retained = original_sources(capture.discovery(), &[], &[diagnostic]);
    assert_eq!(retained.len(), 4);
    for (original, span) in [
        (&application, primary),
        (&types, fact),
        (&other, validation),
        (&manifest, edit),
    ] {
        let found = retained
            .iter()
            .find(|source| source.file() == original.file())
            .unwrap();
        assert_eq!(found.revision(), original.revision());
        assert_eq!(found.slice(span).unwrap(), original.slice(span).unwrap());
        assert_eq!(found.text(), original.text());
    }
}
