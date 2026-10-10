use super::*;
use rava_host::{
    configuration_inputs::{
        LoadError,
        native_preparation::{NativePhase, NativePreparationError, NativeProcessFailure},
    },
    test_process::{Fault, Settlement, Stream},
};
use rava_source::configuration::{
    ConfigurationError, ConfigurationErrorKind, ConfigurationLimit, DriverStage,
};
use std::{
    fs, io,
    mem::size_of,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
};

fn valid_diagnostic(error: BuildError) -> rava_source::Diagnostic {
    let diagnostic = error.diagnostic();
    diagnostic
        .explanation
        .as_ref()
        .expect("every configured build failure carries structured evidence")
        .validate()
        .unwrap();
    diagnostic
}

#[path = "../../../rava-source/test_support/configuration.rs"]
mod configuration_fixture;

struct Fixture(crate::TemporaryDirectory);
impl Fixture {
    fn new() -> Self {
        Self(crate::TemporaryDirectory::create(&std::env::temp_dir()).unwrap())
    }
    fn output(&self) -> PathBuf {
        self.0.path().join("program")
    }
    fn stage(&self) -> staging::Staging {
        staging::Staging::create(&self.output(), Reporting::default(), 0).unwrap()
    }
}

#[test]
fn private_stage_is_canonical_and_cleans_its_owned_contents() {
    let fixture = Fixture::new();
    let path;
    {
        let stage = fixture.stage();
        path = stage.path().clone();
        assert_eq!(path, fs::canonicalize(&path).unwrap());
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for name in ["home", "temporary", "tools"] {
            assert_eq!(
                fs::metadata(path.join(name)).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        stage
            .write_ir("; one owned source\n", metadata::MAXIMUM)
            .unwrap();
        assert!(stage.write_ir("replacement", metadata::MAXIMUM).is_err());
        assert_eq!(
            fs::read_to_string(path.join("module.ll")).unwrap(),
            "; one owned source\n"
        );
        assert_eq!(
            stage.metadata_bytes() - stage.metadata_without_plan_path(),
            size_of::<PathBuf>() + stage.path().capacity()
        );
    }
    assert!(!path.exists());
    assert!(!fixture.output().exists());
}
#[test]
fn opened_artifact_keeps_selected_bytes_after_stage_cleanup_and_alias_retarget() {
    use std::os::unix::fs::FileExt;
    let fixture = Fixture::new();
    let original = fixture.0.path().join("original");
    let alternate = fixture.0.path().join("alternate");
    let alias = fixture.0.path().join("alias");
    fs::create_dir(&original).unwrap();
    fs::create_dir(&alternate).unwrap();
    symlink(&original, &alias).unwrap();
    let output = alias.join("program");
    let stage = staging::Staging::create(&output, Reporting::default(), 0).unwrap();
    let stage_path = stage.path().clone();
    let executable = stage.path().join("application");
    fs::write(&executable, b"selected artifact").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink(&alternate, &alias).unwrap();
    fs::write(alternate.join("program"), b"other artifact").unwrap();
    let file = stage.publish_opened(&executable).unwrap();
    drop(stage);
    assert!(!stage_path.exists());
    let mut bytes = [0; 17];
    assert_eq!(file.read_at(&mut bytes, 0).unwrap(), bytes.len());
    assert_eq!(&bytes, b"selected artifact");
    assert_eq!(fs::read(original.join("program")).unwrap(), bytes);
    assert_eq!(fs::read(output).unwrap(), b"other artifact");
}

#[test]
fn existing_and_symlink_outputs_survive_staging_refusal() {
    let fixture = Fixture::new();
    fs::write(fixture.output(), b"existing").unwrap();
    assert!(staging::Staging::create(&fixture.output(), Reporting::default(), 0).is_err());
    assert_eq!(fs::read(fixture.output()).unwrap(), b"existing");
    fs::remove_file(fixture.output()).unwrap();
    let target = fixture.0.path().join("target");
    fs::write(&target, b"target").unwrap();
    symlink(&target, fixture.output()).unwrap();
    assert!(staging::Staging::create(&fixture.output(), Reporting::default(), 0).is_err());
    assert!(fixture.output().is_symlink());
    assert_eq!(fs::read(target).unwrap(), b"target");
}

#[test]
fn only_the_same_empty_placeholder_can_be_removed() {
    let fixture = Fixture::new();
    let stage = fixture.stage();
    let path = stage.path().join("module.o");
    let placeholder = stage.placeholder(&path, metadata::MAXIMUM).unwrap();
    fs::write(&path, b"changed").unwrap();
    assert!(
        placeholder
            .remove(&path, stage.output(), metadata::MAXIMUM)
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"changed");
    fs::write(&path, b"").unwrap();
    placeholder
        .remove(&path, stage.output(), metadata::MAXIMUM)
        .unwrap();
    assert!(!path.exists());
    fs::write(&path, b"actual object").unwrap();
    stage
        .regular_output(&path, false, metadata::MAXIMUM)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"actual object");
}

#[test]
fn substituted_placeholder_identity_is_preserved() {
    let fixture = Fixture::new();
    let stage = fixture.stage();
    let path = stage.path().join("module.o");
    let placeholder = stage.placeholder(&path, metadata::MAXIMUM).unwrap();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"").unwrap();
    assert!(
        placeholder
            .remove(&path, stage.output(), metadata::MAXIMUM)
            .is_err()
    );
    assert!(path.exists());
}

#[test]
fn publication_is_create_only_and_requires_a_regular_executable() {
    let fixture = Fixture::new();
    let stage = fixture.stage();
    let path = stage.path().join("application");
    fs::write(&path, b"binary").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(
        stage
            .regular_output(&path, true, metadata::MAXIMUM)
            .is_err()
    );
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    stage
        .regular_output(&path, true, metadata::MAXIMUM)
        .unwrap();
    fs::write(fixture.output(), b"concurrent publisher").unwrap();
    assert!(stage.publish(&path, metadata::MAXIMUM).is_err());
    assert_eq!(fs::read(fixture.output()).unwrap(), b"concurrent publisher");
    fs::remove_file(fixture.output()).unwrap();
    stage.publish(&path, metadata::MAXIMUM).unwrap();
    assert_eq!(fs::read(fixture.output()).unwrap(), b"binary");
    fs::remove_file(&path).unwrap();
    symlink(fixture.output(), &path).unwrap();
    assert!(
        stage
            .regular_output(&path, true, metadata::MAXIMUM)
            .is_err()
    );
}

#[test]
fn parent_alias_retarget_keeps_publication_in_the_selected_directory() {
    let fixture = Fixture::new();
    let selected = fixture.0.path().join("selected");
    let other = fixture.0.path().join("other");
    let alias = fixture.0.path().join("alias");
    fs::create_dir(&selected).unwrap();
    fs::create_dir(&other).unwrap();
    symlink(&selected, &alias).unwrap();
    let requested = alias.join("program");
    let stage = staging::Staging::create(&requested, Reporting::default(), 0).unwrap();
    let executable = stage.path().join("application");
    fs::write(&executable, b"selected executable").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    stage.publish(&executable, metadata::MAXIMUM).unwrap();
    assert_eq!(stage.output(), requested);
    assert_eq!(
        fs::read(selected.join("program")).unwrap(),
        b"selected executable"
    );
    assert!(!other.join("program").exists());
    assert_eq!(fs::read_link(alias).unwrap(), other);
}

#[test]
fn replaced_parent_or_stage_is_preserved_during_refusal_and_cleanup() {
    for replace_parent in [false, true] {
        let fixture = Fixture::new();
        let parent = fixture.0.path().join("selected");
        fs::create_dir(&parent).unwrap();
        let stage =
            staging::Staging::create(&parent.join("program"), Reporting::default(), 0).unwrap();
        let original = stage.path().clone();
        let executable = original.join("application");
        fs::write(&executable, b"owned executable").unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let retained = if replace_parent {
            let moved = fixture.0.path().join("moved-parent");
            fs::rename(&parent, &moved).unwrap();
            fs::create_dir(&parent).unwrap();
            fs::create_dir(&original).unwrap();
            moved.join(original.file_name().unwrap())
        } else {
            let moved = parent.join("moved-stage");
            fs::rename(&original, &moved).unwrap();
            fs::create_dir(&original).unwrap();
            moved
        };
        fs::write(original.join("keep"), b"replacement directory").unwrap();
        let error = stage.publish(&executable, metadata::MAXIMUM).unwrap_err();
        valid_diagnostic(error);
        drop(stage);
        assert_eq!(
            fs::read(original.join("keep")).unwrap(),
            b"replacement directory"
        );
        assert_eq!(
            fs::read(retained.join("application")).unwrap(),
            b"owned executable"
        );
        assert!(!parent.join("program").exists());
    }
}

#[test]
fn path_storage_exact_boundary_and_failed_stage_leave_no_output() {
    let path = Path::new("/admitted/δ/program");
    let need = path.as_os_str().len();
    let mut exact = metadata::Budget::new(metadata::MAXIMUM - need).unwrap();
    assert_eq!(exact.copy_path(path).unwrap(), path);
    assert_eq!(exact.remaining(), 0);
    let mut short = metadata::Budget::new(metadata::MAXIMUM - need + 1).unwrap();
    assert_eq!(short.copy_path(path).unwrap_err().code, "E_LIMIT");
    let fixture = Fixture::new();
    let error =
        staging::Staging::create(&fixture.output(), Reporting::default(), metadata::MAXIMUM)
            .err()
            .expect("no stage allowance");
    assert_eq!(error.code, "E_LIMIT");
    assert!(fs::read_dir(fixture.0.path()).unwrap().next().is_none());
}

#[test]
fn configured_failures_preserve_status_limits_and_safe_catalog_identity() {
    let config = configuration_fixture::configuration(rava_compiler::package::hash);
    let limit = errors::input(
        &config,
        LoadError::Configuration(ConfigurationError {
            kind: ConfigurationErrorKind::Limit,
            field: "probe allowance",
            detail: "bounded metadata",
            limit: Some(ConfigurationLimit {
                resource: "probe metadata bytes",
                maximum: 512,
                observed: 513,
            }),
        }),
    )
    .diagnostic();
    assert_eq!(limit.code, "E_LIMIT");
    assert!(limit.message.contains("513"));
    limit.explanation.as_ref().unwrap().validate().unwrap();
    let failed = errors::preparation(
        &config,
        NativePreparationError::Process(NativeProcessFailure {
            stage: DriverStage::Link,
            phase: NativePhase::Probe,
            spawned: true,
            cancelled: false,
            exit_code: None,
            signal: Some(15),
            fault: Some(Fault::OutputLimit(Stream::Stdout)),
            settlement: Settlement {
                term_requested: true,
                kill_requested: false,
                leader_reaped: true,
                group_absent: true,
            },
        }),
    )
    .diagnostic();
    assert!(failed.message.contains("signal 15"));
    assert!(failed.message.contains("link plan"));
    failed.explanation.as_ref().unwrap().validate().unwrap();
    let rendered = format!("{failed:?}");
    assert!(rendered.contains(config.catalog().digest().as_str()));
    assert!(!rendered.contains("RAVA_CLANG"));
    assert!(!rendered.contains("RAVA_RUNTIME_LIB"));
    errors::cancelled(&config)
        .diagnostic()
        .explanation
        .unwrap()
        .validate()
        .unwrap();
}

#[test]
fn every_input_and_path_failure_has_complete_diagnostic_evidence() {
    use rava_host::source_files::build_paths::Error as PathError;
    let config = configuration_fixture::configuration(rava_compiler::package::hash);
    let inputs = [
        LoadError::InputsMissing,
        LoadError::Changed,
        LoadError::Invalid("The selected driver command must match its recorded arguments."),
        LoadError::Io(io::ErrorKind::PermissionDenied.into()),
        LoadError::Configuration(ConfigurationError {
            kind: ConfigurationErrorKind::Identity,
            field: "selected target",
            detail: "The program and native target must belong to the same Configuration.",
            limit: None,
        }),
    ];
    for input in inputs {
        let diagnostic = valid_diagnostic(errors::input(&config, input));
        assert_eq!(diagnostic.code, "E_TOOLCHAIN");
        assert!(format!("{diagnostic:?}").contains(config.catalog().digest().as_str()));
    }
    let paths = [
        PathError::Io(io::ErrorKind::PermissionDenied.into()),
        PathError::Changed,
        PathError::Invalid("The output directory must have a complete absolute path."),
        PathError::Allocation,
        PathError::Limit {
            resource: "path bytes",
            maximum: 4096,
            observed: 4097,
        },
    ];
    for path in paths {
        valid_diagnostic(errors::path("resolve the output directory", path));
    }
    valid_diagnostic(metadata::Budget::new(0).unwrap().allocation());
    valid_diagnostic(metadata::limit("metadata bytes", 512, 513));
    valid_diagnostic(crate::failure::io(
        "E_OUTPUT",
        "publish the executable at",
        Path::new("program"),
        io::Error::from(io::ErrorKind::AlreadyExists),
    ));
    valid_diagnostic(crate::failure::output(
        "inspect native build output",
        Path::new("program"),
        "The selected linker must produce a regular executable.",
        "Check the selected native toolchain and its recorded build plan.",
    ));
}

#[test]
fn every_preparation_failure_preserves_its_actual_process_observation() {
    let config = configuration_fixture::configuration(rava_compiler::package::hash);
    for stage in [DriverStage::Compile, DriverStage::Link] {
        for phase in [NativePhase::Probe, NativePhase::Execution] {
            let setup = valid_diagnostic(errors::preparation(
                &config,
                NativePreparationError::Io {
                    stage,
                    phase,
                    error: io::ErrorKind::PermissionDenied.into(),
                },
            ));
            assert!(!format!("{setup:?}").contains("Process {"));
            for (cancelled, exit_code, signal, fault, expected) in [
                (false, Some(7), None, None, "exit status 7"),
                (false, None, Some(9), Some(Fault::Signal(9)), "signal 9"),
                (true, None, None, Some(Fault::Cancelled), "cancelled"),
                (
                    false,
                    Some(0),
                    None,
                    Some(Fault::Settlement),
                    "could not complete",
                ),
            ] {
                let diagnostic = valid_diagnostic(errors::preparation(
                    &config,
                    NativePreparationError::Process(NativeProcessFailure {
                        stage,
                        phase,
                        spawned: true,
                        cancelled,
                        exit_code,
                        signal,
                        fault,
                        settlement: Settlement {
                            term_requested: cancelled,
                            kill_requested: signal == Some(9),
                            leader_reaped: true,
                            group_absent: true,
                        },
                    }),
                ));
                assert!(diagnostic.message.contains(expected), "{diagnostic:?}");
                assert!(format!("{diagnostic:?}").contains("Process {"));
            }
        }
    }
    for error in [
        NativePreparationError::Input(LoadError::Changed),
        NativePreparationError::Cancelled,
        NativePreparationError::State,
    ] {
        valid_diagnostic(errors::preparation(&config, error));
    }
}

#[test]
fn publication_diagnostics_preserve_completed_publication_and_required_facts() {
    use rava_host::source_files::build_publication::{Error, Failure};
    for failure in [
        Failure::Io(io::ErrorKind::AlreadyExists.into()),
        Failure::Invalid("The executable must remain a regular file."),
        Failure::Changed,
        Failure::Allocation,
        Failure::Limit {
            maximum: 256,
            observed: 257,
        },
    ] {
        valid_diagnostic(errors::publication(
            Path::new("program"),
            Error {
                stage: "publish native executable",
                failure,
                published: false,
            },
        ));
    }
    let diagnostic = valid_diagnostic(errors::publication(
        Path::new("program"),
        Error {
            stage: "recheck published executable",
            failure: Failure::Changed,
            published: true,
        },
    ));
    assert!(
        diagnostic
            .notes
            .iter()
            .any(|note| note.contains("was published"))
    );
    assert!(format!("{diagnostic:?}").contains("Create-only publication completed"));
}
