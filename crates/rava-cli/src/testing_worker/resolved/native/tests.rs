//! Integration with the existing removed-source configured worker fixtures.
use super::*;
use crate::testing_worker::resolved::native;
use rava_host::configuration_inputs::native_plan::NativeLocations;
use std::{
    fs::File,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn native_binding(fixture: &Fixture, example: bool) -> Binding2 {
    let mut binding = if example {
        runnable_example(fixture)
    } else {
        clone_binding(&fixture.binding)
    };
    binding.engine = capsule::Engine::Native;
    binding
}
fn write_artifact(path: &Path) -> File {
    fs::write(path, b"opened native test artifact").unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    File::open(path).unwrap()
}

#[test]
fn native_adapter_keeps_source_free_ordinary_example_and_artifact_bindings() {
    for standalone in [false, true] {
        let fixture = fixture(standalone);
        for example in [false, true] {
            let binding = native_binding(&fixture, example);
            for row in binding
                .sources
                .rows()
                .iter()
                .filter(|row| row.kind != SourceKind2::Example)
            {
                assert!(!Path::new(&row.name).exists());
            }
            let expected_digest = binding.digest(0).unwrap();
            let mut sources = worker_sources(&binding);
            let caller = sources.resolved_metadata_bytes().unwrap();
            let locations = NativeLocations::from_rows(vec![]);
            let directory =
                rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
            let output = directory.path().join("native-test");
            let cancellation = AtomicBool::new(false);
            let prepared = native::build_with(
                binding,
                &mut sources,
                caller,
                &locations,
                &output,
                &cancellation,
                |configuration, _| {
                    assert_eq!(configuration.digest, fixture.selected.digest().as_str());
                    Ok(fixture.selected.clone())
                },
                |program, selected_locations, path, digest, _, retained| {
                    assert!(std::ptr::eq(selected_locations, &locations));
                    assert_eq!(program.configuration().digest(), fixture.selected.digest());
                    assert_eq!(digest, expected_digest);
                    assert!(retained + locations.metadata_bytes() < capsule::MAX_RESOLVED_METADATA);
                    assert_eq!(program.program().example_evidence().is_some(), example);
                    // Exercise compiled behavior while this test owns the native
                    // build boundary. Actual native execution is a separate gate.
                    let context = rava_runtime::evidence::ProjectionContext {
                        snapshot: None,
                        declaration: None,
                        operation: None,
                    };
                    let result = rava_reference::test_execution::execute_test_with_requests(
                        program.program(),
                        rava_reference::Config::default(),
                        vec![],
                        &context,
                        Default::default(),
                    );
                    assert!(result.failure.is_none());
                    assert_eq!(
                        matches!(
                            result.assertion,
                            Some(rava_runtime::evidence::TestAssertion::Passed)
                        ),
                        !example
                    );
                    let file = write_artifact(path);
                    fs::rename(path, path.with_extension("original")).unwrap();
                    fs::write(path, b"replacement build pathname").unwrap();
                    Ok(file)
                },
            )
            .unwrap_or_else(|errors| {
                panic!("standalone={standalone}, example={example}: {errors:?}")
            });
            assert_eq!(
                fs::read(prepared.path()).unwrap(),
                b"opened native test artifact"
            );
            assert_eq!(prepared.capsule().binding_digest, expected_digest);
            assert_eq!(
                prepared.capsule().artifact.as_ref().unwrap().byte_length,
                b"opened native test artifact".len() as u64
            );
            assert!(prepared.file().metadata().unwrap().is_file());
            assert!(prepared.additional_metadata_bytes() > 0);
            prepared.revalidate(&cancellation).unwrap();
            assert_eq!(prepared.evidence().unwrap().is_some(), example);
            let complete = sources.resolved_metadata_bytes().unwrap()
                + locations.metadata_bytes()
                + prepared.additional_metadata_bytes();
            assert!(complete <= capsule::MAX_RESOLVED_METADATA);
            assert_eq!(
                prepared.capsule().artifact.as_ref().unwrap(),
                prepared.artifact_identity()
            );
            let body = prepared
                .capsule()
                .encode(complete - prepared.capsule_metadata_bytes())
                .unwrap();
            assert!(!body.is_empty());
            fs::write(prepared.path(), b"changed stage").unwrap();
            let errors = prepared.revalidate(&cancellation).unwrap_err();
            errors[0].explanation.as_ref().unwrap().validate().unwrap();
        }
    }
}

#[test]
fn native_provider_source_declaration_descriptor_and_example_fail_before_build() {
    let fixture = fixture(true);
    for mutation in [
        "provider",
        "source",
        "declaration",
        "descriptor",
        "example",
        "engine",
        "limit",
        "cancel",
    ] {
        let mut binding = native_binding(&fixture, mutation == "example");
        let mut sources = worker_sources(&binding);
        match mutation {
            "source" => {
                let mut value = serde_json::to_value(&binding).unwrap();
                value["sources"][0]["name"] = "/changed/source.rava".into();
                binding = serde_json::from_value(value).unwrap();
            }
            "declaration" => binding.declaration.as_mut().unwrap().start += 1,
            "descriptor" => binding.assertion = capsule::Assertion::Rule,
            "example" => {
                binding.example_input = Some(capsule::Payload::new("domain Other\n".into()))
            }
            "engine" => binding.engine = capsule::Engine::Reference,
            _ => {}
        }
        let caller = if mutation == "limit" {
            capsule::MAX_RESOLVED_METADATA
        } else {
            sources.resolved_metadata_bytes().unwrap()
        };
        let locations = NativeLocations::from_rows(vec![]);
        let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
        let destination = directory.path().join("native");
        let cancellation = AtomicBool::new(mutation == "cancel");
        let built = AtomicBool::new(false);
        let errors = native::build_with(
            binding,
            &mut sources,
            caller,
            &locations,
            &destination,
            &cancellation,
            |_, _| {
                if mutation == "provider" {
                    Err(vec![fault("selected catalog unavailable")])
                } else {
                    Ok(fixture.selected.clone())
                }
            },
            |_, _, _, _, _, _| {
                built.store(true, Ordering::Relaxed);
                panic!("unjoined {mutation} reached native build")
            },
        )
        .err()
        .expect("rejected preparation");
        assert!(!built.load(Ordering::Relaxed));
        assert!(!destination.exists());
        for error in errors {
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
    }
}

#[test]
fn capsule_transfer_admits_the_moved_binding_once_at_the_exact_peak() {
    let fixture = fixture(true);
    let identity = capsule::ArtifactIdentity {
        sha256: "a".repeat(64),
        byte_length: 1,
    };
    let binding = native_binding(&fixture, false);
    let ordinary = native::finish_capsule(binding, &identity, 0).unwrap();
    let peak = ordinary.validate(0).unwrap().peak_metadata_bytes;
    drop(ordinary);
    let exact = capsule::MAX_RESOLVED_METADATA - peak;
    let accepted =
        native::finish_capsule(native_binding(&fixture, false), &identity, exact).unwrap();
    assert_eq!(
        accepted.validate(exact).unwrap().peak_metadata_bytes,
        capsule::MAX_RESOLVED_METADATA
    );
    drop(accepted);
    let errors =
        native::finish_capsule(native_binding(&fixture, false), &identity, exact + 1).unwrap_err();
    assert_eq!(errors[0].code, "E_LIMIT");
    errors[0].explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn native_entry_uses_configured_codegen_location_admission() {
    let fixture = fixture(true);
    let binding = native_binding(&fixture, false);
    let mut sources = worker_sources(&binding);
    let caller = sources.resolved_metadata_bytes().unwrap();
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let destination = directory.path().join("native");
    let result = native::build_native_with_configuration_provider(
        binding,
        &mut sources,
        caller,
        &NativeLocations::from_rows(vec![]),
        &destination,
        &AtomicBool::new(false),
        |_, _| Ok(fixture.selected.clone()),
    );
    let errors = result
        .err()
        .expect("configured codegen requires the selected physical tools");
    assert!(!destination.exists());
    for error in errors {
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}
