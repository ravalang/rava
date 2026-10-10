use super::*;
use rava_compiler::package::local;
use rava_source::package_identity::{CheckedInstanceGraph, Digest};
use rava_source::{SourceLimit, SourceStore};
use std::sync::Arc;
use std::{fs, os::unix::ffi::OsStrExt};

#[path = "../resolved/native/tests.rs"]
mod native_tests;

#[path = "../terminal/integration_tests.rs"]
mod terminal_tests;

#[path = "../parent/integration_tests.rs"]
mod parent_tests;

#[path = "../../../../rava-source/test_support/configuration.rs"]
mod configuration_fixture;

fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn captured(
    root: &std::path::Path,
    originals: &[&SourceSnapshot],
    project: serde_json::Value,
    standalone: serde_json::Value,
    selected: &CheckedConfiguration,
) -> Capture2 {
    let rows = originals.iter().enumerate().map(|(id, source)| json!({
        "id":id, "original":{"file":source.file().number(),"revision":source.revision().number()},
        "name":source.name(),"text":source.text(),"digest":metadata::digest(source.text().as_bytes())
    })).collect::<Vec<_>>();
    serde_json::from_value(json!({
        "schema":"rava.compiler-input","version":2,"identity_profile":"resolved-v2",
        "root":root.as_os_str().as_bytes(),
        "configuration":{"canonical":std::str::from_utf8(selected.canonical_bytes()).unwrap(),
            "digest":selected.digest().as_str(),"catalog_digest":selected.catalog().digest().as_str()},
        "sources":rows,"project":project,"standalone":standalone,"standard":[],
        "bundle_digest":rava_stdlib::BUNDLE_DIGEST,"compiler_digest":rava_stdlib::COMPILER_DIGEST
    })).unwrap()
}
fn standalone_capture(
    input: &SourceSnapshot,
    domain: Option<&str>,
    selected: &CheckedConfiguration,
) -> Capture2 {
    captured(
        std::path::Path::new(input.name()).parent().unwrap(),
        &[input],
        serde_json::Value::Null,
        json!({"source":0,"domain":domain}),
        selected,
    )
}
fn project_capture(text: &str, selected: &CheckedConfiguration) -> Capture2 {
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let root = fs::canonicalize(directory.path()).unwrap();
    let prefix = "[project]\nname='worker fixture'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
    let manifest = format!(
        "{prefix}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let library = format!(
        "{prefix}[package]\nname='shared'\nversion='1.0.0'\nexports=['Shared']\n[modules]\nShared='main.rava'\n"
    );
    for (path, manifest, body) in [
        ("app", manifest.as_str(), text),
        (
            "left",
            library.as_str(),
            "domain Shared\npublic def answer() ret Int =\n  return 42\n",
        ),
        (
            "right",
            library.as_str(),
            "domain Shared\npublic def answer() ret Int =\n  return 42\n",
        ),
    ] {
        fs::create_dir(root.join(path)).unwrap();
        fs::write(root.join(path).join("rava.toml"), manifest).unwrap();
        fs::write(root.join(path).join("main.rava"), body).unwrap();
    }
    let discovery = local::capture(&root.join("app/rava.toml")).unwrap();
    let context = local::LocalIdentityContext::new(
        rava_stdlib::LANGUAGE_PROFILE,
        Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
    )
    .unwrap();
    let identity = local::identify_local(&discovery, &context).unwrap();
    let graph = CheckedInstanceGraph::admit(
        identity.root().clone(),
        identity.instances().to_vec(),
        identity.modules().to_vec(),
    )
    .unwrap();
    let mut originals = discovery
        .nodes()
        .iter()
        .flat_map(|node| {
            std::iter::once(node.manifest_source())
                .chain(node.files().iter().map(|file| file.source()))
        })
        .collect::<Vec<_>>();
    originals.sort_unstable_by_key(|source| (source.file().number(), source.revision().number()));
    let index = |source: &SourceSnapshot| {
        originals
            .iter()
            .position(|other| {
                other.file() == source.file() && other.revision() == source.revision()
            })
            .unwrap()
    };
    let nodes = discovery.nodes().iter().map(|node| json!({
        "id":node.id().number(),"manifest":index(node.manifest_source()),
        "files":node.files().iter().map(|file| json!({"path":file.path().as_str(),"source":index(file.source())})).collect::<Vec<_>>(),
        "input_digest":node.input_digest().as_str(),
        "instance":identity.nodes().iter().find(|value| value.node()==node.id()).unwrap().instance_digest().as_str()
    })).collect::<Vec<_>>();
    let edges = discovery
        .edges()
        .iter()
        .map(|edge| {
            json!({
                "from":edge.from().number(),"alias":edge.alias().as_str(),"to":edge.to().number()
            })
        })
        .collect::<Vec<_>>();
    let capture = captured(
        &root.join("app"),
        &originals,
        json!({
            "root":0,"nodes":nodes,"edges":edges,
            "graph":String::from_utf8(graph.wire_bytes(32*1024*1024).unwrap()).unwrap()
        }),
        serde_json::Value::Null,
        selected,
    );
    drop(directory);
    assert!(
        originals
            .iter()
            .all(|source| !std::path::Path::new(source.name()).exists())
    );
    capture
}
struct Fixture {
    selected: Arc<CheckedConfiguration>,
    capture: Capture2,
    restored: RestoredCapture,
    export: Export,
    binding: Binding2,
}
fn fixture(standalone: bool) -> Fixture {
    let selected = Arc::new(configuration_fixture::configuration(metadata::digest));
    let text = "# Café\r\ndomain App\r\n## @rava 1\r\n## @test\r\ndef works() ret Bool =\r\n  return true\r\ndef main() ret Int =\r\n  return 42\r\n## @rava 1\r\n## @example checked test\r\n## ```rava\r\n## domain Documentation\r\n## def main() ret Bool =\r\n##   return false\r\n## ```\r\npublic def answer() ret Int =\r\n  return 42\r\n";
    let capture = if standalone {
        standalone_capture(&source("/absent/solo.rava", text), Some("App"), &selected)
    } else {
        project_capture(text, &selected)
    };
    let restored = capture.restore(selected.clone()).unwrap();
    let checked = metadata::checked_package(restored.package(), View::Local).unwrap();
    let export = export::assemble(&checked, View::Local).unwrap();
    let test = export
        .tests()
        .iter()
        .find(|test| test.key.name == ["works"])
        .unwrap();
    let at = test.declaration.unwrap();
    let mut rows = restored
        .sources()
        .iter()
        .map(|row| {
            let snapshot = row.snapshot();
            let digest = capsule::digest(snapshot.text().as_bytes());
            let (kind, key) = if row.kind() == CapturedSourceKind::Manifest {
                (
                    SourceKind2::Manifest,
                    capsule::resolved_manifest_key(&digest).unwrap(),
                )
            } else {
                (
                    SourceKind2::Module,
                    export
                        .sources
                        .physical_source((snapshot.file(), snapshot.revision()))
                        .unwrap()
                        .key
                        .clone(),
                )
            };
            capsule::SourceInput2 {
                kind,
                key,
                digest,
                original: original(row.original()),
                name: snapshot.name().into(),
                text: snapshot.text().into(),
            }
        })
        .collect::<Vec<_>>();
    rows.sort_unstable_by_key(|row| row.original);
    let selected_source = restored
        .sources()
        .iter()
        .find(|row| row.snapshot().file() == at.file())
        .unwrap();
    let physical = export
        .sources
        .physical_source((at.file(), at.revision()))
        .unwrap();
    let binding = Binding2 {
        identity_profile: "resolved-v2".into(),
        test: TestIdentity::Symbol(capsule::SymbolRef {
            snapshot: export.snapshot().into(),
            key: test.key.clone(),
        }),
        assertion: capsule::Assertion::Bool,
        export_digest: export.digest().into(),
        snapshot: export.snapshot().into(),
        toolchain: rava_runtime::test_worker::toolchain_identity(),
        engine: capsule::Engine::Reference,
        target: rava_stdlib::TARGET.into(),
        configuration: capsule::Configuration2 {
            canonical: std::str::from_utf8(selected.canonical_bytes())
                .unwrap()
                .into(),
            digest: selected.digest().as_str().into(),
            catalog_digest: selected.catalog().digest().as_str().into(),
        },
        compiler_input: capsule::Payload::new(
            String::from_utf8(capture.encode(&selected).unwrap()).unwrap(),
        ),
        example_input: None,
        root: capsule::RootIdentity {
            path: capture.root_path_bytes().to_vec(),
            device: 1,
            inode: 2,
        },
        root_manifest: capture.root_manifest_original().map(original),
        mappings: vec![],
        parameters: vec![],
        declaration: Some(capsule::Declaration2 {
            source: physical.key.clone(),
            digest: physical.digest.clone(),
            original: original(selected_source.original()),
            start: at.range().start as u64,
            end: at.range().end as u64,
        }),
        sources: capsule::SourceInputs2::from_rows(rows),
    };
    binding.admit(0).unwrap();
    Fixture {
        selected,
        capture,
        restored,
        export,
        binding,
    }
}
fn clone_binding(value: &Binding2) -> Binding2 {
    serde_json::from_value(serde_json::to_value(value).unwrap()).unwrap()
}
#[test]
fn exact_configuration_root_and_application_manifest_are_required() {
    let f = fixture(false);
    capture(&f.binding, &f.capture, &f.selected).unwrap();
    let mut changed = clone_binding(&f.binding);
    changed.configuration.catalog_digest = "a".repeat(64);
    assert!(capture(&changed, &f.capture, &f.selected).is_err());
    let mut changed = clone_binding(&f.binding);
    changed.target = "other-target".into();
    assert!(capture(&changed, &f.capture, &f.selected).is_err());
    let mut changed = clone_binding(&f.binding);
    changed.root.path = b"/absent/left".to_vec();
    assert!(capture(&changed, &f.capture, &f.selected).is_err());
    let mut changed = clone_binding(&f.binding);
    changed.root_manifest = changed
        .sources
        .rows()
        .iter()
        .find(|row| {
            row.kind == SourceKind2::Manifest && Some(row.original) != changed.root_manifest
        })
        .map(|row| row.original);
    assert!(capture(&changed, &f.capture, &f.selected).is_err());
    let f = fixture(true);
    assert!(f.binding.root_manifest.is_none());
    capture(&f.binding, &f.capture, &f.selected).unwrap();
    sources(&f.binding, &f.restored, &f.export).unwrap();
}
#[test]
fn every_original_and_its_export_key_are_checked_before_alias_binding() {
    let f = fixture(false);
    sources(&f.binding, &f.restored, &f.export).unwrap();
    let copies = f
        .binding
        .sources
        .rows()
        .iter()
        .filter(|row| row.kind == SourceKind2::Module && row.text.starts_with("domain Shared"))
        .collect::<Vec<_>>();
    assert_eq!(copies.len(), 2);
    assert_eq!(copies[0].key, copies[1].key);
    assert_ne!(copies[0].original, copies[1].original);
    assert_ne!(copies[0].name, copies[1].name);
    for field in ["name", "text", "kind", "key", "original"] {
        let mut value = serde_json::to_value(&f.binding).unwrap();
        let row = value["sources"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["kind"] == "module")
            .unwrap();
        match field {
            "name" => row["name"] = "other.rava".into(),
            "text" => row["text"] = "different bytes".into(),
            "kind" => row["kind"] = "manifest".into(),
            "key" => row["key"] = "a".repeat(64).into(),
            "original" => row["original"]["revision"] = 900.into(),
            _ => unreachable!(),
        }
        let changed: Binding2 = serde_json::from_value(value).unwrap();
        assert!(
            sources(&changed, &f.restored, &f.export).is_err(),
            "{field}"
        );
    }
    let mut value = serde_json::to_value(&f.binding).unwrap();
    value["sources"].as_array_mut().unwrap().pop();
    assert!(
        sources(
            &serde_json::from_value(value).unwrap(),
            &f.restored,
            &f.export
        )
        .is_err()
    );
    let mut changed = clone_binding(&f.binding);
    changed.snapshot = "a".repeat(64);
    assert!(sources(&changed, &f.restored, &f.export).is_err());
}
#[test]
fn declaration_uses_the_selected_original_and_checked_descriptor() {
    let f = fixture(false);
    let selected = &f.export.tests()[0];
    declaration(&f.binding, &f.restored, &f.export, selected.declaration).unwrap();
    let mut changed = clone_binding(&f.binding);
    changed.declaration.as_mut().unwrap().original.revision += 1;
    assert!(declaration(&changed, &f.restored, &f.export, selected.declaration).is_err());
    let mut changed = clone_binding(&f.binding);
    changed.declaration.as_mut().unwrap().start += 1;
    assert!(declaration(&changed, &f.restored, &f.export, selected.declaration).is_err());
    let program = f.restored.package().compile_entry(&selected.key).unwrap();
    descriptor(&f.binding, &program, 0).unwrap();
    let mut changed = clone_binding(&f.binding);
    changed.assertion = capsule::Assertion::Rule;
    assert!(descriptor(&changed, &program, 0).is_err());
}

#[test]
fn example_payload_and_evidence_use_the_exact_selected_export_input() {
    use super::super::evidence::ExampleEvidence;
    let f = fixture(false);
    let selected = &f.export.examples()[0];
    let mut binding = clone_binding(&f.binding);
    let key = super::super::example_key(&f.export, selected);
    binding.test = TestIdentity::Example(capsule::ExampleRef {
        owner: capsule::SymbolRef {
            snapshot: f.export.snapshot().into(),
            key: selected.owner.clone(),
        },
        example: selected.example.id.clone(),
    });
    binding.example_input = Some(capsule::Payload::new(selected.generated.text().into()));
    let mut rows = binding.sources.into_rows();
    rows.push(capsule::SourceInput2 {
        kind: SourceKind2::Example,
        key: key.clone(),
        digest: capsule::digest(selected.generated.text().as_bytes()),
        original: OriginalSource2 {
            file: selected.generated.file().number(),
            revision: selected.generated.revision().number(),
        },
        name: selected.generated.name().into(),
        text: selected.generated.text().into(),
    });
    rows.sort_unstable_by_key(|row| row.original);
    binding.sources = capsule::SourceInputs2::from_rows(rows);
    sources(&binding, &f.restored, &f.export).unwrap();
    example(&binding, selected, &key).unwrap();
    let mut altered = clone_binding(&binding);
    altered.example_input = Some(capsule::Payload::new("domain Other\n".into()));
    assert!(example(&altered, selected, &key).is_err());
    let prepared = f
        .restored
        .package()
        .prepare_example(selected.generated.clone())
        .unwrap();
    let checked = prepared.check().unwrap();
    let base = f.restored.package().checked_analysis_binding(3).unwrap();
    let context = prepared.evidence_context(&base, &checked).unwrap();
    ExampleEvidence::new(&context, &f.export, selected).unwrap();
    assert!(ExampleEvidence::new(&context, &f.export, &selected.clone()).is_err());
    let altered_source = source(
        selected.generated.name(),
        &selected.generated.text().replace("false", "true"),
    );
    let altered = f
        .restored
        .package()
        .prepare_example(altered_source)
        .unwrap();
    let altered_checked = altered.check().unwrap();
    let altered_context = altered.evidence_context(&base, &altered_checked).unwrap();
    assert!(ExampleEvidence::new(&altered_context, &f.export, selected).is_err());
}

fn worker_sources(binding: &Binding2) -> rava_diagnostics::test_sources::SourceMap {
    use rava_diagnostics::test_sources::{ResolvedSourceInput, ResolvedSourceKind, SourceMap};
    SourceMap::from_resolved(
        &binding.snapshot,
        binding
            .sources
            .rows()
            .iter()
            .map(|row| ResolvedSourceInput {
                kind: match row.kind {
                    SourceKind2::Manifest => ResolvedSourceKind::Manifest,
                    SourceKind2::Module => ResolvedSourceKind::Module,
                    SourceKind2::Example => ResolvedSourceKind::Example,
                },
                key: &row.key,
                digest: &row.digest,
                original: (row.original.file, row.original.revision),
                name: &row.name,
                text: &row.text,
            }),
        binding.admit(0).unwrap().metadata_bytes,
    )
    .unwrap()
}
fn runnable_example(f: &Fixture) -> Binding2 {
    let input = &f.export.examples()[0];
    let mut binding = clone_binding(&f.binding);
    binding.test = TestIdentity::Example(capsule::ExampleRef {
        owner: capsule::SymbolRef {
            snapshot: f.export.snapshot().into(),
            key: input.owner.clone(),
        },
        example: input.example.id.clone(),
    });
    binding.example_input = Some(capsule::Payload::new(input.generated.text().into()));
    let physical = f
        .export
        .sources
        .physical_source((input.example.origin.file(), input.example.origin.revision()))
        .unwrap();
    let original_source = f
        .restored
        .sources()
        .iter()
        .find(|row| {
            row.snapshot().file() == input.example.origin.file()
                && row.snapshot().revision() == input.example.origin.revision()
        })
        .unwrap();
    binding.declaration = Some(capsule::Declaration2 {
        source: physical.key.clone(),
        digest: physical.digest.clone(),
        original: original(original_source.original()),
        start: input.example.origin.range().start as u64,
        end: input.example.origin.range().end as u64,
    });
    let mut rows = binding.sources.into_rows();
    rows.push(capsule::SourceInput2 {
        kind: SourceKind2::Example,
        key: super::super::example_key(&f.export, input),
        digest: capsule::digest(input.generated.text().as_bytes()),
        original: OriginalSource2 {
            file: input.generated.file().number(),
            revision: input.generated.revision().number(),
        },
        name: input.generated.name().into(),
        text: input.generated.text().into(),
    });
    rows.sort_unstable_by_key(|row| row.original);
    binding.sources = capsule::SourceInputs2::from_rows(rows);
    binding
}
#[test]
fn resolved_example_declaration_requires_the_exact_authored_origin() {
    for standalone in [false, true] {
        let f = fixture(standalone);
        let mut binding = runnable_example(&f);
        binding.admit(0).unwrap();
        let origin = f.export.examples()[0].example.origin;
        declaration(&binding, &f.restored, &f.export, Some(origin)).unwrap();
        let selected = binding.declaration.as_mut().unwrap();
        selected.start += 1;
        binding.admit(0).unwrap();
        assert!(declaration(&binding, &f.restored, &f.export, Some(origin)).is_err());
    }
}

#[test]
fn resolved_reference_preparation_runs_ordinary_and_example_from_captured_sources() {
    for standalone in [false, true] {
        let fixture = fixture(standalone);
        for example in [false, true] {
            let binding = if example {
                runnable_example(&fixture)
            } else {
                clone_binding(&fixture.binding)
            };
            let mut sources = worker_sources(&binding);
            let retained = binding.admit(0).unwrap().metadata_bytes
                + sources.resolved_metadata_bytes().unwrap();
            let prepared = super::super::resolved::prepare(
                &binding,
                &mut sources,
                retained,
                |expected, remaining| {
                    assert!(remaining < capsule::MAX_RESOLVED_METADATA);
                    assert_eq!(expected.digest, fixture.selected.digest().as_str());
                    Ok(fixture.selected.clone())
                },
            )
            .unwrap_or_else(|errors| {
                panic!("standalone={standalone}, example={example}: {errors:?}")
            });
            assert!(prepared.additional_metadata > 0);
            let evidence = prepared.evidence().unwrap();
            assert_eq!(evidence.is_some(), example);
            let context = rava_runtime::evidence::ProjectionContext {
                snapshot: Some(
                    prepared
                        .program
                        .example_evidence()
                        .map_or(binding.snapshot.as_str(), |context| {
                            context.analysis_snapshot()
                        }),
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
            match result.assertion.unwrap() {
                rava_runtime::evidence::TestAssertion::Passed => assert!(!example),
                rava_runtime::evidence::TestAssertion::Failed(diagnostic) => {
                    assert!(example);
                    let projection = sources.with_evidence(evidence.as_ref().unwrap()).unwrap();
                    let value = rava_diagnostics::wire::encode_diagnostic(
                        &sources.sources(),
                        &diagnostic,
                        rava_host::test_process::STATE_LIMIT,
                    )
                    .unwrap();
                    let mut value = rava_diagnostics::wire::decode_value(
                        &value,
                        rava_host::test_process::STATE_LIMIT,
                    )
                    .unwrap();
                    projection.into_portable(&mut value).unwrap();
                }
            }
        }
    }
}
#[test]
fn resolved_reference_provider_precedes_source_decode_and_shared_limit_allocation() {
    let fixture = fixture(true);
    let mut binding = clone_binding(&fixture.binding);
    binding.compiler_input = capsule::Payload::new(r#"{"version":2,"unexpected":true}"#.into());
    let mut sources = worker_sources(&binding);
    let retained =
        binding.admit(0).unwrap().metadata_bytes + sources.resolved_metadata_bytes().unwrap();
    let expected = fault("inputs_missing: selected host catalog");
    let mut called = false;
    let failure = super::super::resolved::prepare(&binding, &mut sources, retained, |_, _| {
        called = true;
        Err(vec![expected.clone()])
    })
    .err()
    .unwrap();
    assert!(called);
    assert_eq!(format!("{failure:?}"), format!("{:?}", vec![expected]));
    let mut called = false;
    let failure = super::super::resolved::prepare(
        &binding,
        &mut sources,
        capsule::MAX_RESOLVED_METADATA,
        |_, _| {
            called = true;
            Ok(fixture.selected.clone())
        },
    )
    .err()
    .unwrap();
    assert!(!called);
    assert_eq!(failure[0].code, "E_LIMIT");
}

#[test]
fn preparation_metadata_and_export_failures_remap_every_original_span_before_aliases() {
    use rava_source::diagnostic::{FactValue, Proposal, ProposalKind, SourceEdit};
    let f = fixture(false);
    let sources = worker_sources(&f.binding);
    originals(&f.binding, &f.restored).unwrap();
    // A caller already holding the whole package allowance.
    let mut failures = metadata::checked_package_with_retained(
        f.restored.package(),
        View::Local,
        rava_source::package_identity::PACKAGE_METADATA_BYTES,
    )
    .err()
    .unwrap();
    let checked = metadata::checked_package(f.restored.package(), View::Local).unwrap();
    failures.extend(
        export::assemble_with_retained(
            &checked,
            View::Local,
            rava_source::package_identity::PACKAGE_METADATA_BYTES,
        )
        .err()
        .unwrap(),
    );
    let source = f
        .restored
        .sources()
        .iter()
        .find(|row| row.snapshot().text().contains("Café"))
        .unwrap()
        .snapshot();
    let start = source.text().find("Café").unwrap();
    let side = source.span(start..start + "Café".len()).unwrap();
    for error in &mut failures {
        error.labels.push(rava_source::Label {
            span: side,
            message: "same original".into(),
            primary: false,
        });
        let explanation = error.explanation.as_mut().unwrap();
        explanation.fact(
            FactValue::Source {
                name: source.name().into(),
                byte_offset: Some(start),
                byte_length: Some("Café".len()),
            },
            Some(side),
        );
        explanation.validation_sources.push(side);
        explanation.proposals.push(Proposal {
            kind: ProposalKind::Hint,
            preferred: false,
            needs_ownership_check: false,
            message: "retained proposal".into(),
            preview: "Cafe".into(),
            preview_changes: vec![],
            assumption: None,
            edits: vec![SourceEdit {
                span: side,
                replacement: "Cafe".into(),
            }],
            evidence: vec![],
            validation: None,
        });
    }
    let mapped = super::super::resolved::remap_errors(failures, &f.restored, &sources);
    assert_eq!(mapped.len(), 2);
    for error in mapped {
        assert_eq!(error.code, "E_LIMIT");
        for label in &error.labels {
            assert!(sources.sources().get(label.span).is_some());
        }
        let explanation = error.explanation.unwrap();
        let span = explanation.facts.last().unwrap().origin.unwrap();
        assert_eq!(
            sources.sources().get(span).unwrap().slice(span).unwrap(),
            "Café"
        );
        assert_eq!(explanation.proposals[0].edits[0].span, span);
        assert_eq!(explanation.validation_sources.last(), Some(&span));
    }
    let foreign = SourceStore::default()
        .add("foreign.rava", b"x", SourceLimit::default())
        .unwrap();
    let mut error = Diagnostic::at("E_TYPE", "R001", "foreign", side);
    error.labels.push(rava_source::Label {
        span: foreign.span(0..1).unwrap(),
        message: String::new(),
        primary: false,
    });
    let mapped = super::super::resolved::remap_errors(vec![error], &f.restored, &sources);
    assert_eq!(mapped.len(), 1);
    assert_eq!(mapped[0].code, "E_TEST");
    assert!(sources.sources().get(mapped[0].labels[0].span).is_some());
}

#[test]
fn descriptor_copy_peak_counts_owned_parameters_and_rejects_one_byte_short() {
    let f = fixture(true);
    let input = source(
        "/absent/descriptor.rava",
        "domain Descriptor\ndef main(before first of State, after second of State, using third of State, next fourth of State, final fifth of State) ret Bool =\n  return true\n",
    );
    let capture = standalone_capture(&input, Some("Descriptor"), &f.selected);
    let restored = capture.restore(f.selected.clone()).unwrap();
    let program = restored.package().compile(None).unwrap();
    let checked = program.selected_test_entry().unwrap();
    let mut binding = clone_binding(&f.binding);
    binding.parameters = checked
        .entry
        .parameters
        .iter()
        .map(|parameter| capsule::Parameter {
            label: parameter.label.clone(),
            kind: match &parameter.source {
                rava_core::entry::Input::Grant(kind) => kind.clone(),
                _ => panic!("test descriptor grant"),
            },
        })
        .collect();
    assert_eq!(binding.parameters.len(), 5);
    let actual = std::mem::size_of::<rava_core::entry::TestEntry>()
        + checked.entry.parameters.capacity() * std::mem::size_of::<rava_core::entry::Parameter>()
        + checked
            .entry
            .parameters
            .iter()
            .map(|parameter| {
                parameter.label.capacity()
                    + match &parameter.source {
                        rava_core::entry::Input::Grant(kind) => kind.capacity(),
                        _ => 0,
                    }
            })
            .sum::<usize>();
    let peak = descriptor_metadata(&program);
    assert!(peak > actual);
    descriptor(&binding, &program, capsule::MAX_RESOLVED_METADATA - peak).unwrap();
    let error = descriptor(
        &binding,
        &program,
        capsule::MAX_RESOLVED_METADATA - peak + 1,
    )
    .unwrap_err();
    assert_eq!(error[0].code, "E_LIMIT");
}
