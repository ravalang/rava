//! Terminal readers exercise the same complete, source-free worker fixtures.
use super::*;
use crate::testing_worker::terminal::{AdmittedTerminal, TerminalAssertion, restore_terminal};
use rava_diagnostics::{
    test_sources::SourceMap,
    wire::{AdmittedValue, AdmittedWireError},
};
use rava_host::test_process::{FrameKind, STATE_LIMIT};
use rava_source::{
    configuration::MAX_CONFIGURATION_BYTES,
    diagnostic::{Explanation, FactValue, Reason},
};
use serde_json::Value;
use std::mem::size_of;

fn frame(capsule: &capsule::Capsule2, kind: FrameKind, diagnostics: Vec<Value>) -> Value {
    let mut value = json!({"schema":"rava.test-result", "version":2,
        "identity_profile":"resolved-v2", "snapshot":capsule.binding.snapshot,
        "export_digest":capsule.binding.export_digest, "diagnostics":diagnostics});
    match kind {
        FrameKind::Result => {
            value["test"] = serde_json::to_value(&capsule.binding.test).unwrap();
            value["assertion"] = "passed".into();
        }
        FrameKind::PreparationFailure => {
            value["schema"] = "rava.test-preparation".into();
            value["prepared_digest"] = capsule.prepared_digest.clone().into();
        }
    }
    value
}
fn diagnostic(sources: &SourceMap, binding: &Binding2) -> Value {
    let original = binding.sources.rows()[0].original;
    let row = sources
        .resolved_original(original.file, original.revision)
        .unwrap();
    let span = row.snapshot.span(0..0).unwrap();
    let mut diagnostic = Diagnostic::at("E_TEST", "R001", "Café 🌱 test failure", span);
    let mut explanation = Explanation::new(Reason::LibraryFailure);
    explanation.fact(FactValue::Operation("selected test".into()), Some(span));
    diagnostic.explanation = Some(Box::new(explanation));
    let mut value = rava_diagnostics::diagnostic_json(&sources.sources(), &diagnostic);
    sources.into_portable(&mut value).unwrap();
    value
}
fn read(
    capsule: &capsule::Capsule2,
    sources: &SourceMap,
    kind: FrameKind,
    value: &Value,
    remaining: usize,
) -> Result<AdmittedTerminal, AdmittedWireError> {
    restore_terminal(
        capsule,
        sources,
        None,
        &[],
        kind,
        &serde_json::to_vec(value).unwrap(),
        remaining,
    )
}
#[test]
fn terminal_originals_and_rendered_content_match_legacy_in_both_ownership_modes() {
    for standalone in [false, true] {
        let fixture = fixture(standalone);
        let sources = worker_sources(&fixture.binding);
        let capsule = capsule::Capsule2::new(clone_binding(&fixture.binding), None, 0).unwrap();
        let diagnostic = diagnostic(&sources, &fixture.binding);
        let legacy = sources
            .restore(&diagnostic, "E_TEST", Some("R001"))
            .unwrap();
        for kind in [FrameKind::PreparationFailure, FrameKind::Result] {
            let value = frame(&capsule, kind, vec![diagnostic.clone()]);
            let restored = read(&capsule, &sources, kind, &value, MAX_CONFIGURATION_BYTES).unwrap();
            assert_eq!(
                restored.assertion(),
                if kind == FrameKind::Result {
                    Some(TerminalAssertion::Passed)
                } else {
                    None
                }
            );
            assert_eq!(restored.diagnostics().len(), 1);
            assert_eq!(restored.diagnostics()[0].diagnostic(), &legacy);
            assert_eq!(
                rava_diagnostics::diagnostic_json(
                    &sources.sources(),
                    restored.diagnostics()[0].diagnostic()
                ),
                rava_diagnostics::diagnostic_json(&sources.sources(), &legacy)
            );
            assert!(restored.peak_metadata_bytes() > restored.metadata_bytes());
        }
    }
}
#[test]
fn terminal_envelope_rejects_every_identity_substitution_before_diagnostics() {
    let fixture = fixture(true);
    let sources = worker_sources(&fixture.binding);
    let capsule = capsule::Capsule2::new(clone_binding(&fixture.binding), None, 0).unwrap();
    for kind in [FrameKind::PreparationFailure, FrameKind::Result] {
        let original = frame(&capsule, kind, vec![]);
        for field in [
            "schema",
            "version",
            "identity_profile",
            "snapshot",
            "export_digest",
            "diagnostics",
            "extra",
            "missing",
        ] {
            let mut value = original.clone();
            match field {
                "version" => value[field] = 1.into(),
                "diagnostics" => value[field] = json!({}),
                "extra" => value[field] = true.into(),
                "missing" => {
                    value.as_object_mut().unwrap().remove("snapshot");
                }
                _ => value[field] = "different".into(),
            }
            assert!(
                read(&capsule, &sources, kind, &value, MAX_CONFIGURATION_BYTES).is_err(),
                "{kind:?} {field}"
            );
        }
        let other = if kind == FrameKind::Result {
            FrameKind::PreparationFailure
        } else {
            FrameKind::Result
        };
        assert!(
            read(
                &capsule,
                &sources,
                other,
                &original,
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
        );
        let other_sources = SourceMap::new("0".repeat(64)).unwrap();
        assert!(
            read(
                &capsule,
                &other_sources,
                kind,
                &original,
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
        );
        let encoded = serde_json::to_string(&original).unwrap();
        let duplicate = encoded.replacen('{', "{\"version\":2,", 1);
        assert!(
            restore_terminal(
                &capsule,
                &sources,
                None,
                &[],
                kind,
                duplicate.as_bytes(),
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
        );
    }
    let mut preparation = frame(&capsule, FrameKind::PreparationFailure, vec![]);
    preparation["prepared_digest"] = "0".repeat(64).into();
    assert!(
        read(
            &capsule,
            &sources,
            FrameKind::PreparationFailure,
            &preparation,
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
    for field in ["test", "assertion"] {
        let mut result = frame(&capsule, FrameKind::Result, vec![]);
        if field == "test" {
            result["test"]["key"]["name"] = json!(["other"]);
        } else {
            result["assertion"] = "unknown".into();
        }
        assert!(
            read(
                &capsule,
                &sources,
                FrameKind::Result,
                &result,
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
        );
    }
    for (text, expected) in [
        ("passed", TerminalAssertion::Passed),
        ("failed", TerminalAssertion::Failed),
        ("not_observed", TerminalAssertion::NotObserved),
    ] {
        let mut result = frame(&capsule, FrameKind::Result, vec![]);
        result["assertion"] = text.into();
        assert_eq!(
            read(
                &capsule,
                &sources,
                FrameKind::Result,
                &result,
                MAX_CONFIGURATION_BYTES
            )
            .unwrap()
            .assertion(),
            Some(expected)
        );
    }
}
#[test]
fn every_terminal_diagnostic_must_restore_and_use_a_registered_name() {
    let fixture = fixture(true);
    let sources = worker_sources(&fixture.binding);
    let capsule = capsule::Capsule2::new(clone_binding(&fixture.binding), None, 0).unwrap();
    let valid = diagnostic(&sources, &fixture.binding);
    for field in ["code", "rule", "source", "range", "extra"] {
        let mut changed = valid.clone();
        match field {
            "code" => changed["code"] = "E_PRIVATE_UNREGISTERED".into(),
            "rule" => changed["rule"] = "R_PRIVATE_UNREGISTERED".into(),
            "source" => changed["labels"][0]["source_hash"] = "0".repeat(64).into(),
            "range" => changed["labels"][0]["end"] = u64::MAX.into(),
            "extra" => changed["extra"] = true.into(),
            _ => unreachable!(),
        }
        let value = frame(&capsule, FrameKind::Result, vec![valid.clone(), changed]);
        assert!(
            read(
                &capsule,
                &sources,
                FrameKind::Result,
                &value,
                MAX_CONFIGURATION_BYTES
            )
            .is_err(),
            "{field}"
        );
    }
    let value = frame(&capsule, FrameKind::Result, vec![valid]);
    let bytes = serde_json::to_string(&value).unwrap();
    let duplicate = bytes.replacen("\"code\":", "\"code\":\"E_TEST\",\"code\":", 1);
    assert_ne!(duplicate, bytes);
    assert!(
        restore_terminal(
            &capsule,
            &sources,
            None,
            &[],
            FrameKind::Result,
            duplicate.as_bytes(),
            MAX_CONFIGURATION_BYTES
        )
        .is_err()
    );
}
#[test]
fn terminal_peak_composes_wire_and_prior_diagnostics_then_releases_wire_storage() {
    use rava_diagnostics::test_sources::AdmittedDiagnostic;
    let fixture = fixture(true);
    let sources = worker_sources(&fixture.binding);
    let capsule = capsule::Capsule2::new(clone_binding(&fixture.binding), None, 0).unwrap();
    let mut diagnostic = diagnostic(&sources, &fixture.binding);
    diagnostic["message"] = "Café 🌱 retained message ".repeat(150).into();
    let value = frame(&capsule, FrameKind::Result, vec![diagnostic.clone(); 3]);
    let bytes = serde_json::to_vec(&value).unwrap();
    assert!(bytes.len() < STATE_LIMIT);
    let live = capsule.validate(0).unwrap().metadata_bytes
        + sources.resolved_metadata_bytes().unwrap()
        + bytes.capacity();
    let baseline = restore_terminal(
        &capsule,
        &sources,
        None,
        &[],
        FrameKind::Result,
        &bytes,
        MAX_CONFIGURATION_BYTES - live,
    )
    .unwrap();
    let expected = crate::testing_worker::terminal::tests::measured_metadata(&baseline);
    assert_eq!(baseline.metadata_bytes(), expected);
    let peak = baseline.peak_metadata_bytes();
    let wire = AdmittedValue::decode(&bytes, STATE_LIMIT, MAX_CONFIGURATION_BYTES).unwrap();
    assert!(peak >= baseline.metadata_bytes() + wire.metadata_bytes());
    drop(wire);
    drop(baseline);
    for _ in 0..3 {
        let exact = restore_terminal(
            &capsule,
            &sources,
            None,
            &[],
            FrameKind::Result,
            &bytes,
            peak,
        )
        .unwrap();
        assert_eq!(exact.peak_metadata_bytes(), peak);
        assert_eq!(exact.metadata_bytes(), expected);
    }
    match restore_terminal(
        &capsule,
        &sources,
        None,
        &[],
        FrameKind::Result,
        &bytes,
        peak - 1,
    )
    .unwrap_err()
    {
        AdmittedWireError::Limit(limit) => {
            assert_eq!(limit.maximum, peak - 1);
            assert!(limit.observed > limit.maximum);
        }
        error => panic!("expected composed metadata limit, got {error:?}"),
    }
    let one = frame(&capsule, FrameKind::Result, vec![diagnostic]);
    let one = read(
        &capsule,
        &sources,
        FrameKind::Result,
        &one,
        MAX_CONFIGURATION_BYTES,
    )
    .unwrap();
    assert!(peak > one.peak_metadata_bytes() + 2 * size_of::<AdmittedDiagnostic>());
}
#[test]
fn selected_example_terminal_uses_the_checked_context_and_original_generated_snapshot() {
    for standalone in [false, true] {
        let fixture = fixture(standalone);
        let binding = runnable_example(&fixture);
        let mut sources = worker_sources(&binding);
        let retained =
            binding.admit(0).unwrap().metadata_bytes + sources.resolved_metadata_bytes().unwrap();
        let prepared =
            crate::testing_worker::resolved::prepare(&binding, &mut sources, retained, |_, _| {
                Ok(fixture.selected.clone())
            })
            .unwrap();
        let evidence = prepared.evidence().unwrap().unwrap();
        let context = rava_runtime::evidence::ProjectionContext {
            snapshot: Some(
                prepared
                    .program
                    .example_evidence()
                    .unwrap()
                    .analysis_snapshot(),
            ),
            declaration: None,
            operation: None,
        };
        let result = rava_reference::test_execution::execute_test_with_requests(
            &prepared.program,
            rava_reference::Config::default(),
            vec![],
            &context,
            Default::default(),
        );
        assert!(result.failure.is_none());
        let rava_runtime::evidence::TestAssertion::Failed(diagnostic) = result.assertion.unwrap()
        else {
            panic!("fixture assertion must fail")
        };
        let projection = sources.with_evidence(&evidence).unwrap();
        let mut value = rava_diagnostics::diagnostic_json(&sources.sources(), &diagnostic);
        projection.into_portable(&mut value).unwrap();
        let (code, rule) = crate::testing_render::static_names(&value).unwrap();
        let expected = projection.restore_at(&value, code, rule, &[]).unwrap();
        let capsule = capsule::Capsule2::new(clone_binding(&binding), None, 0).unwrap();
        let mut result = frame(&capsule, FrameKind::Result, vec![value]);
        result["assertion"] = "failed".into();
        let bytes = serde_json::to_vec(&result).unwrap();
        let restored = restore_terminal(
            &capsule,
            &sources,
            Some(&evidence),
            &[],
            FrameKind::Result,
            &bytes,
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
        assert_eq!(restored.assertion(), Some(TerminalAssertion::Failed));
        assert_eq!(restored.diagnostics()[0].diagnostic(), &expected);
        let mapped = restored
            .project_example(&capsule, &sources, &evidence, MAX_CONFIGURATION_BYTES)
            .unwrap();
        let legacy = legacy_example_projection(&fixture, &binding, &sources, expected);
        assert_eq!(mapped.diagnostics()[0].diagnostic(), &legacy);
        let authored = binding.declaration.as_ref().unwrap().original;
        let authored = &sources
            .resolved_original(authored.file, authored.revision)
            .unwrap()
            .snapshot;
        assert_ne!(
            authored.file(),
            fixture.export.examples()[0].original.file()
        );
        assert!(
            legacy
                .labels
                .iter()
                .all(|label| label.span.file() == authored.file())
        );
        assert_eq!(
            mapped.metadata_bytes(),
            crate::testing_worker::terminal::tests::measured_metadata(&mapped)
        );
        result["test"]["example"] = "different-example".into();
        assert!(
            restore_terminal(
                &capsule,
                &sources,
                Some(&evidence),
                &[],
                FrameKind::Result,
                &serde_json::to_vec(&result).unwrap(),
                MAX_CONFIGURATION_BYTES
            )
            .is_err()
        );
    }
}

// The legacy mapper receives the same physical originals as the admitted reader.
// Rebase only the fixture, preserving its independent label/fact mapping path.
fn legacy_example_projection(
    fixture: &Fixture,
    binding: &Binding2,
    sources: &SourceMap,
    diagnostic: Diagnostic,
) -> Diagnostic {
    let mut export = fixture.export.clone();
    for row in binding.sources.rows() {
        if row.kind == SourceKind2::Module {
            let physical = sources
                .resolved_original(row.original.file, row.original.revision)
                .unwrap();
            export
                .sources
                .bind_equivalent(&row.key, physical.snapshot.clone())
                .unwrap();
        }
    }
    let mut input = fixture.export.examples()[0].clone();
    let authored = binding.declaration.as_ref().unwrap().original;
    input.original = sources
        .resolved_original(authored.file, authored.revision)
        .unwrap()
        .snapshot
        .clone();
    let generated = binding
        .sources
        .rows()
        .iter()
        .find(|row| row.kind == SourceKind2::Example)
        .unwrap()
        .original;
    input.generated = sources
        .resolved_original(generated.file, generated.revision)
        .unwrap()
        .snapshot
        .clone();
    input.example.origin = input.original.span(input.example.origin.range()).unwrap();
    for segment in &mut input.example.segments {
        segment.original = input.original.span(segment.original.range()).unwrap();
    }
    export.map_example_diagnostic(&input, diagnostic)
}
fn with_prepared_example(
    standalone: bool,
    check: impl FnOnce(
        &Fixture,
        &Binding2,
        &SourceMap,
        &crate::testing_worker::evidence::ExampleEvidence<'_>,
    ),
) {
    let fixture = fixture(standalone);
    let binding = runnable_example(&fixture);
    let mut sources = worker_sources(&binding);
    let retained =
        binding.admit(0).unwrap().metadata_bytes + sources.resolved_metadata_bytes().unwrap();
    let prepared =
        crate::testing_worker::resolved::prepare(&binding, &mut sources, retained, |_, _| {
            Ok(fixture.selected.clone())
        })
        .unwrap();
    let evidence = prepared.evidence().unwrap().unwrap();
    check(&fixture, &binding, &sources, &evidence);
}
fn generated_diagnostic(binding: &Binding2, sources: &SourceMap, message: &str) -> Diagnostic {
    let original = binding
        .sources
        .rows()
        .iter()
        .find(|row| row.kind == SourceKind2::Example)
        .unwrap()
        .original;
    let generated = &sources
        .resolved_original(original.file, original.revision)
        .unwrap()
        .snapshot;
    let span = generated.span(0..generated.text().len()).unwrap();
    let mut diagnostic = Diagnostic::at("E_TEST", "R001", "Example failed", span);
    diagnostic.labels[0].message = message.into();
    let mut explanation = Explanation::new(Reason::SourceLocation);
    explanation.fact(FactValue::Operation("selected example".into()), Some(span));
    explanation.fact(
        FactValue::Source {
            name: generated.name().into(),
            byte_offset: Some(0),
            byte_length: Some(generated.text().len()),
        },
        Some(span),
    );
    explanation.validation_sources.push(span);
    explanation.fact(
        FactValue::Requirement {
            rule: "R001".into(),
            detail: "Retain the authored original for this example location.".into(),
        },
        Some(span),
    );
    explanation.validate().unwrap();
    diagnostic.explanation = Some(Box::new(explanation));
    diagnostic
}
#[test]
fn example_projection_retains_every_diagnostic_at_the_exact_projection_boundary() {
    for standalone in [false, true] {
        with_prepared_example(standalone, |fixture, binding, sources, evidence| {
            let capsule = capsule::Capsule2::new(clone_binding(binding), None, 0).unwrap();
            let originals = [
                generated_diagnostic(binding, sources, "first failure"),
                generated_diagnostic(binding, sources, &"Later Café 🌱 label ".repeat(200)),
            ];
            let values = originals
                .iter()
                .map(|diagnostic| {
                    let mut value =
                        rava_diagnostics::diagnostic_json(&sources.sources(), diagnostic);
                    sources
                        .with_evidence(evidence)
                        .unwrap()
                        .into_portable(&mut value)
                        .unwrap();
                    value
                })
                .collect::<Vec<_>>();
            // Validation-source revisions travel inside validated proposals.
            // Compare both projection paths after the same portable-wire restoration.
            let restored_originals = values
                .iter()
                .zip(&originals)
                .map(|(value, original)| {
                    let original_explanation = original.explanation.as_ref().unwrap();
                    assert!(original_explanation.proposals.is_empty());
                    assert!(!original_explanation.validation_sources.is_empty());
                    let (code, rule) = crate::testing_render::static_names(value).unwrap();
                    let restored = sources
                        .with_evidence(evidence)
                        .unwrap()
                        .restore_at(value, code, rule, &[])
                        .unwrap();
                    let explanation = restored.explanation.as_ref().unwrap();
                    assert!(explanation.validation_sources.is_empty());
                    assert_eq!(restored.labels, original.labels);
                    assert_eq!(explanation.facts, original_explanation.facts);
                    restored
                })
                .collect::<Vec<_>>();
            let bytes = serde_json::to_vec(&frame(&capsule, FrameKind::Result, values)).unwrap();
            assert!(bytes.len() < STATE_LIMIT);
            let restore = || {
                restore_terminal(
                    &capsule,
                    sources,
                    Some(evidence),
                    &[],
                    FrameKind::Result,
                    &bytes,
                    MAX_CONFIGURATION_BYTES,
                )
                .unwrap()
            };
            let restored = restore();
            let mut low = restored.metadata_bytes();
            drop(restored);
            let mut high = MAX_CONFIGURATION_BYTES;
            while low < high {
                let middle = low + (high - low) / 2;
                match restore().project_example(&capsule, sources, evidence, middle) {
                    Ok(_) => high = middle,
                    Err(AdmittedWireError::Limit(_)) => low = middle + 1,
                    Err(error) => panic!("unexpected projection error: {error:?}"),
                }
            }
            for _ in 0..3 {
                let mapped = restore()
                    .project_example(&capsule, sources, evidence, low)
                    .unwrap();
                assert_eq!(
                    mapped.metadata_bytes(),
                    crate::testing_worker::terminal::tests::measured_metadata(&mapped)
                );
                assert_eq!(mapped.diagnostics().len(), 2);
                for ((actual, restored), original) in mapped
                    .diagnostics()
                    .iter()
                    .zip(&restored_originals)
                    .zip(&originals)
                {
                    let expected =
                        legacy_example_projection(fixture, binding, sources, restored.clone());
                    assert_eq!(actual.diagnostic(), &expected);
                    assert!(actual.diagnostic().labels.len() > original.labels.len());
                }
            }
            match restore()
                .project_example(&capsule, sources, evidence, low - 1)
                .unwrap_err()
            {
                AdmittedWireError::Limit(limit) => {
                    assert_eq!(limit.maximum, low - 1);
                    assert!(limit.observed > limit.maximum);
                    assert_eq!(limit.resource, "projected diagnostic metadata bytes");
                }
                error => panic!("expected projection metadata limit: {error:?}"),
            }
        });
    }
}
#[test]
fn example_projection_rejects_substituted_selection_and_original_routes() {
    for standalone in [false, true] {
        with_prepared_example(standalone, |_, binding, sources, evidence| {
            let capsule = capsule::Capsule2::new(clone_binding(binding), None, 0).unwrap();
            let mut value = rava_diagnostics::diagnostic_json(
                &sources.sources(),
                &generated_diagnostic(binding, sources, "crossing label"),
            );
            sources
                .with_evidence(evidence)
                .unwrap()
                .into_portable(&mut value)
                .unwrap();
            let bytes =
                serde_json::to_vec(&frame(&capsule, FrameKind::Result, vec![value])).unwrap();
            let restore = || {
                restore_terminal(
                    &capsule,
                    sources,
                    Some(evidence),
                    &[],
                    FrameKind::Result,
                    &bytes,
                    MAX_CONFIGURATION_BYTES,
                )
                .unwrap()
            };
            for mutation in [
                "snapshot",
                "export",
                "example",
                "owner",
                "range",
                "source",
                "digest",
                "author original",
                "generated name",
                "generated key",
                "generated digest",
                "generated bytes",
                "payload",
            ] {
                let mut changed: capsule::Capsule2 =
                    serde_json::from_value(serde_json::to_value(&capsule).unwrap()).unwrap();
                match mutation {
                    "snapshot" => changed.binding.snapshot = "0".repeat(64),
                    "export" => changed.binding.export_digest = "0".repeat(64),
                    "example" => {
                        let TestIdentity::Example(selected) = &mut changed.binding.test else {
                            unreachable!()
                        };
                        selected.example.push('x');
                    }
                    "owner" => {
                        let TestIdentity::Example(selected) = &mut changed.binding.test else {
                            unreachable!()
                        };
                        selected.owner.key.name.push("other".into());
                    }
                    "range" => changed.binding.declaration.as_mut().unwrap().start += 1,
                    "source" => {
                        changed.binding.declaration.as_mut().unwrap().source = "0".repeat(64)
                    }
                    "digest" => {
                        changed.binding.declaration.as_mut().unwrap().digest = "0".repeat(64)
                    }
                    "author original" => {
                        changed.binding.declaration.as_mut().unwrap().original = changed
                            .binding
                            .sources
                            .rows()
                            .iter()
                            .find(|row| row.kind == SourceKind2::Example)
                            .unwrap()
                            .original
                    }
                    "payload" => changed
                        .binding
                        .example_input
                        .as_mut()
                        .unwrap()
                        .text
                        .push(' '),
                    _ => {
                        let mut rows = changed.binding.sources.into_rows();
                        let row = rows
                            .iter_mut()
                            .find(|row| row.kind == SourceKind2::Example)
                            .unwrap();
                        match mutation {
                            "generated name" => row.name.push('x'),
                            "generated key" => row.key = "0".repeat(64),
                            "generated digest" => row.digest = "0".repeat(64),
                            "generated bytes" => row.text.push(' '),
                            _ => unreachable!(),
                        }
                        changed.binding.sources = capsule::SourceInputs2::from_rows(rows);
                    }
                }
                assert!(
                    restore()
                        .project_example(&changed, sources, evidence, MAX_CONFIGURATION_BYTES)
                        .is_err(),
                    "{standalone} {mutation}"
                );
            }
            let outside = SourceMap::new(capsule.binding.snapshot.clone()).unwrap();
            assert!(
                restore()
                    .project_example(&capsule, &outside, evidence, MAX_CONFIGURATION_BYTES)
                    .is_err()
            );
        });
    }
}
