//! Actual supervision over the source-free configured preparation fixtures.
use super::*;
use crate::testing_worker::{NativePrepared, parent, resolved::native};
use rava_diagnostics::{
    test_sources::{ResolvedSourceInput, ResolvedSourceKind, SourceMap, SourceSelection},
    wire::AdmittedWireError,
};
use rava_host::{
    configuration_inputs::native_plan::NativeLocations,
    test_process::{self as process, FrameKind, launch::LaunchContext},
};
use rava_source::{
    configuration::MAX_CONFIGURATION_BYTES,
    diagnostic::{Explanation, FactValue, Reason},
};
use std::{
    ffi::OsStr,
    fs::File,
    io::{Read, Write},
    mem::{size_of, size_of_val},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

const MODE: &str = "RAVA_NATIVE_PARENT_FIXTURE";
const SCRIPT: &str = "#!/bin/sh\nexec \"$RAVA_NATIVE_PARENT_BINARY\" --exact testing_worker::resolved_join::tests::parent_tests::worker --nocapture --test-threads=1\n";

struct ParentFixture {
    input: Fixture,
    prepared: NativePrepared,
    sources: SourceMap,
    launch: LaunchContext,
    directory: rava_codegen::TemporaryDirectory,
    caller: usize,
}
impl ParentFixture {
    fn new(standalone: bool, example: bool, mode: &str) -> Self {
        let input = fixture(standalone);
        let mut binding = if example {
            runnable_example(&input)
        } else {
            clone_binding(&input.binding)
        };
        binding.engine = capsule::Engine::Native;
        let mut sources = worker_sources(&binding);
        let caller = sources.resolved_metadata_bytes().unwrap();
        let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
        let output = directory.path().join("native-parent");
        let prepared = native::build_with(
            binding,
            &mut sources,
            caller,
            &NativeLocations::from_rows(vec![]),
            &output,
            &AtomicBool::new(false),
            |_, _| Ok(input.selected.clone()),
            |program, _, path, _, _, _| {
                // This fixture owns only the executable producer seam. The
                // complete checked program and parent supervisor remain real.
                assert_eq!(program.program().example_evidence().is_some(), example);
                fs::write(path, SCRIPT).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
                Ok(File::open(path).unwrap())
            },
        )
        .unwrap();
        let executable = std::env::current_exe().unwrap();
        let launch = LaunchContext::from_values(
            &[
                (OsStr::new(MODE), OsStr::new(mode)),
                (
                    OsStr::new("RAVA_NATIVE_PARENT_BINARY"),
                    executable.as_os_str(),
                ),
            ],
            directory.path(),
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap();
        let caller = sources.resolved_metadata_bytes().unwrap()
            + prepared.additional_metadata_bytes()
            + launch.metadata_bytes()
            + 471;
        Self {
            input,
            prepared,
            sources,
            launch,
            directory,
            caller,
        }
    }
    fn run(
        &self,
        caller: usize,
        timeout: Duration,
        cancellation: &AtomicBool,
    ) -> Result<parent::NativeReport<'_>, parent::ParentError> {
        parent::run_native(
            &self.prepared,
            &self.sources,
            &self.launch,
            &[],
            caller,
            timeout,
            cancellation,
        )
    }
    fn write(&self, kind: FrameKind, assertion: &str, diagnostics: Vec<serde_json::Value>) {
        let capsule = self.prepared.capsule();
        let mut value = json!({"schema":"rava.test-result", "version":2,
            "identity_profile":"resolved-v2", "snapshot":capsule.binding.snapshot,
            "export_digest":capsule.binding.export_digest, "diagnostics":diagnostics});
        match kind {
            FrameKind::Result => {
                value["test"] = serde_json::to_value(&capsule.binding.test).unwrap();
                value["assertion"] = assertion.into();
            }
            FrameKind::PreparationFailure => {
                value["schema"] = "rava.test-preparation".into();
                value["prepared_digest"] = capsule.prepared_digest.clone().into();
            }
        }
        self.write_value(&value);
    }
    fn write_value(&self, value: &serde_json::Value) {
        fs::write(
            self.directory.path().join("terminal-frame"),
            serde_json::to_vec(value).unwrap(),
        )
        .unwrap();
    }
    fn span(&self, example: bool) -> rava_source::Span {
        let binding = &self.prepared.capsule().binding;
        let original = if example {
            binding
                .sources
                .rows()
                .iter()
                .find(|row| row.kind == SourceKind2::Example)
                .unwrap()
                .original
        } else {
            binding.declaration.as_ref().unwrap().original
        };
        let source = &self
            .sources
            .resolved_original(original.file, original.revision)
            .unwrap()
            .snapshot;
        source
            .span(if example {
                0..source.text().len()
            } else {
                0..0
            })
            .unwrap()
    }
    fn diagnostic(&self, example: bool, reason: Reason, message: &str) -> serde_json::Value {
        let span = self.span(example);
        let mut diagnostic = Diagnostic::at("E_TEST", "R001", message, span);
        let mut explanation = Explanation::new(reason);
        if example {
            let row = self
                .prepared
                .capsule()
                .binding
                .sources
                .rows()
                .iter()
                .find(|row| row.kind == SourceKind2::Example)
                .unwrap();
            let fact = if reason == Reason::SourceLocation {
                FactValue::Source {
                    name: row.name.clone(),
                    byte_offset: Some(span.range().start),
                    byte_length: Some(span.range().len()),
                }
            } else {
                FactValue::Operation("selected example".into())
            };
            explanation.fact(fact, Some(span));
            if reason == Reason::SourceLocation {
                explanation.fact(
                    FactValue::Requirement {
                        rule: "R001".into(),
                        detail: "Retain the authored original for this example location.".into(),
                    },
                    Some(span),
                );
            }
            explanation.validation_sources.push(span);
        }
        explanation.validate().unwrap();
        diagnostic.explanation = Some(Box::new(explanation));
        let mut value = rava_diagnostics::diagnostic_json(&self.sources.sources(), &diagnostic);
        if let Some(evidence) = self.prepared.evidence().unwrap() {
            self.sources
                .with_evidence(&evidence)
                .unwrap()
                .into_portable(&mut value)
                .unwrap();
        } else {
            self.sources.into_portable(&mut value).unwrap();
        }
        value
    }
    fn marker(&self) -> PathBuf {
        self.directory.path().join("spawned")
    }
}

fn complete(report: &parent::NativeReport<'_>) {
    assert!(report.worker().spawned());
    assert!(report.worker().process().settlement.leader_reaped);
    assert!(report.worker().process().settlement.group_absent);
    assert_eq!(report.metadata_bytes(), measured(report));
    assert!(report.peak_metadata_bytes() >= report.metadata_bytes());
}
fn measured(report: &parent::NativeReport<'_>) -> usize {
    let process = report.worker().process();
    size_of::<parent::NativeReport>()
        + process.stdout.prefix.capacity()
        + process.stderr.prefix.capacity()
        + process.result.as_ref().map_or(0, Vec::capacity)
        + process
            .preparation_failure
            .as_ref()
            .map_or(0, Vec::capacity)
        + report.terminal().map_or(0, |terminal| {
            crate::testing_worker::terminal::tests::measured_metadata(terminal)
                - size_of::<crate::testing_worker::terminal::AdmittedTerminal>()
        })
}

#[test]
fn source_free_parent_runs_standalone_and_graph_receipts_and_authored_examples() {
    for standalone in [false, true] {
        for example in [false, true] {
            let f = ParentFixture::new(standalone, example, "result");
            for row in f
                .prepared
                .capsule()
                .binding
                .sources
                .rows()
                .iter()
                .filter(|row| row.kind != SourceKind2::Example)
            {
                assert!(!Path::new(&row.name).exists());
            }
            if example {
                let value = f.diagnostic(true, Reason::SourceLocation, "Café 🌱 source location");
                f.write(FrameKind::Result, "failed", vec![value]);
            } else {
                f.write(FrameKind::Result, "passed", vec![]);
            }
            let report = f
                .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
                .unwrap();
            complete(&report);
            assert!(std::ptr::eq(report.capsule(), f.prepared.capsule()));
            assert!(std::ptr::eq(report.sources(), &f.sources));
            assert_eq!(
                report.status(),
                if example {
                    parent::ReceiptStatus::Faulted
                } else {
                    parent::ReceiptStatus::Passed
                }
            );
            assert_eq!(
                report.settlement(),
                if example {
                    parent::ReceiptSettlement::Failed
                } else {
                    parent::ReceiptSettlement::Completed
                }
            );
            assert!(report.metadata_limit().is_none());
            assert!(report.terminal_failure().is_none());
            assert!(!f.directory.path().join("worker-capsule-2").exists());
            if example {
                let terminal = report.terminal().unwrap();
                let authored = f
                    .prepared
                    .capsule()
                    .binding
                    .declaration
                    .as_ref()
                    .unwrap()
                    .original;
                let authored = &f
                    .sources
                    .resolved_original(authored.file, authored.revision)
                    .unwrap()
                    .snapshot;
                assert!(
                    terminal.diagnostics()[0]
                        .diagnostic()
                        .labels
                        .iter()
                        .all(|label| label.span.file() == authored.file())
                );
                let value = f.diagnostic(true, Reason::SourceLocation, "Café 🌱 source location");
                let evidence = f.prepared.evidence().unwrap().unwrap();
                let (code, rule) = crate::testing_render::static_names(&value).unwrap();
                let expected = f
                    .sources
                    .with_evidence(&evidence)
                    .unwrap()
                    .restore_at(&value, code, rule, &[])
                    .unwrap();
                let mut input = f.input.export.examples()[0].clone();
                input.original = authored.clone();
                let generated = f
                    .prepared
                    .capsule()
                    .binding
                    .sources
                    .rows()
                    .iter()
                    .find(|row| row.kind == SourceKind2::Example)
                    .unwrap()
                    .original;
                input.generated = f
                    .sources
                    .resolved_original(generated.file, generated.revision)
                    .unwrap()
                    .snapshot
                    .clone();
                input.example.origin = input.original.span(input.example.origin.range()).unwrap();
                for segment in &mut input.example.segments {
                    segment.original = input.original.span(segment.original.range()).unwrap();
                }
                let expected = f.input.export.map_example_diagnostic(&input, expected);
                assert_eq!(terminal.diagnostics()[0].diagnostic(), &expected);
                assert!(
                    terminal.diagnostics()[0]
                        .diagnostic()
                        .explanation
                        .as_ref()
                        .unwrap()
                        .facts
                        .iter()
                        .any(|fact| matches!(&fact.value, FactValue::Source { name, .. } if name == authored.name()))
                );
                assert_ne!(
                    authored.file(),
                    f.input.export.examples()[0].original.file()
                );
                assert!(
                    rava_diagnostics::human(
                        terminal.diagnostics()[0].diagnostic(),
                        &f.sources.sources(),
                        false
                    )
                    .contains("Café")
                );
            }
        }
    }
}

#[test]
fn parent_preparation_frame_retains_original_diagnostics_without_start_duration() {
    let f = ParentFixture::new(true, false, "preparation");
    let value = f.diagnostic(
        false,
        Reason::LibraryFailure,
        "Preparation stopped at its captured original",
    );
    f.write(FrameKind::PreparationFailure, "not_observed", vec![value]);
    let report = f
        .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
        .unwrap();
    complete(&report);
    assert_eq!(report.status(), parent::ReceiptStatus::Faulted);
    assert!(report.worker().process().duration.is_none());
    assert!(report.worker().process().preparation_failure.is_some());
    assert!(report.terminal().unwrap().assertion().is_none());
    assert_eq!(
        report.terminal().unwrap().diagnostics()[0]
            .diagnostic()
            .labels[0]
            .span,
        f.span(false)
    );
}

#[test]
fn parent_completion_uses_assertion_and_registered_diagnostic_reasons() {
    let f = ParentFixture::new(true, false, "result");
    for (assertion, reason, status) in [
        ("passed", None, parent::ReceiptStatus::Passed),
        (
            "failed",
            Some(Reason::TestAssertionFalse),
            parent::ReceiptStatus::Failed,
        ),
        (
            "failed",
            Some(Reason::TestRuleViolation),
            parent::ReceiptStatus::Failed,
        ),
        (
            "failed",
            Some(Reason::TestConcerns),
            parent::ReceiptStatus::Failed,
        ),
        (
            "failed",
            Some(Reason::LibraryFailure),
            parent::ReceiptStatus::Faulted,
        ),
        (
            "passed",
            Some(Reason::TestAssertionFalse),
            parent::ReceiptStatus::Faulted,
        ),
        ("not_observed", None, parent::ReceiptStatus::Faulted),
    ] {
        let diagnostics = reason
            .map(|reason| vec![f.diagnostic(false, reason, "Observed assertion outcome")])
            .unwrap_or_default();
        f.write(FrameKind::Result, assertion, diagnostics);
        let report = f
            .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
            .unwrap();
        complete(&report);
        assert_eq!(report.status(), status);
        assert!(report.worker().process().fault.is_none());
        assert!(report.terminal_failure().is_none());
        assert!(report.terminal().is_some());
        assert_eq!(
            report.settlement(),
            if status == parent::ReceiptStatus::Faulted {
                parent::ReceiptSettlement::Failed
            } else {
                parent::ReceiptSettlement::Completed
            }
        );
    }
}

#[test]
fn parent_rejects_selected_frame_substitutions_and_later_invalid_diagnostics() {
    let f = ParentFixture::new(true, false, "raw-result");
    f.write(FrameKind::Result, "passed", vec![]);
    let original: serde_json::Value =
        serde_json::from_slice(&fs::read(f.directory.path().join("terminal-frame")).unwrap())
            .unwrap();
    for field in ["snapshot", "export_digest", "test", "late diagnostic"] {
        let mut value = original.clone();
        match field {
            "test" => value["test"]["key"]["name"][0] = "other".into(),
            "late diagnostic" => {
                let first =
                    f.diagnostic(false, Reason::LibraryFailure, "Earlier retained diagnostic");
                let mut later = first.clone();
                later["code"] = "E_UNKNOWN_NATIVE_PARENT_FIXTURE".into();
                value["diagnostics"] = vec![first, later].into();
            }
            _ => value[field] = "f".repeat(64).into(),
        }
        f.write_value(&value);
        let report = f
            .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
            .unwrap();
        complete(&report);
        assert_eq!(report.status(), parent::ReceiptStatus::Faulted);
        assert!(report.terminal().is_none());
        assert!(report.worker().process().result.is_none());
        if field == "export_digest" {
            // The supervisor checks its control identity before the semantic callback.
            assert!(report.terminal_failure().is_none(), "{field}");
            assert_eq!(
                report.worker().process().fault,
                Some(process::Fault::Protocol(
                    "unexpected repeated or out-of-phase frame"
                )),
                "{field}"
            );
        } else {
            assert!(
                matches!(report.terminal_failure(), Some(AdmittedWireError::Wire(_))),
                "{field}"
            );
            assert_eq!(
                report.worker().process().fault,
                Some(process::Fault::Protocol(
                    "invalid resolved test terminal evidence"
                )),
                "{field}"
            );
        }
    }
}

#[test]
fn parent_exact_receipt_boundary_repeats_and_short_run_retains_a_limit() {
    let f = ParentFixture::new(true, true, "result");
    f.write(
        FrameKind::Result,
        "failed",
        vec![f.diagnostic(
            true,
            Reason::TestAssertionFalse,
            &"Café 🌱 label ".repeat(100),
        )],
    );
    let first = f
        .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
        .unwrap();
    complete(&first);
    assert_eq!(first.status(), parent::ReceiptStatus::Failed);
    let peak = first.peak_metadata_bytes();
    drop(first);
    let exact_caller = MAX_CONFIGURATION_BYTES - peak;
    assert!(exact_caller > f.caller);
    for _ in 0..2 {
        let exact = f
            .run(
                exact_caller,
                Duration::from_secs(5),
                &AtomicBool::new(false),
            )
            .unwrap();
        complete(&exact);
        assert_eq!(exact.status(), parent::ReceiptStatus::Failed);
        assert_eq!(
            exact_caller + exact.peak_metadata_bytes(),
            MAX_CONFIGURATION_BYTES
        );
    }
    match f.run(
        exact_caller + 1,
        Duration::from_secs(5),
        &AtomicBool::new(false),
    ) {
        Ok(short) => {
            complete(&short);
            assert_eq!(short.status(), parent::ReceiptStatus::Faulted);
            let limit = short
                .metadata_limit()
                .expect("short supervision keeps its complete limit");
            assert_eq!(limit.maximum, MAX_CONFIGURATION_BYTES);
            assert!(limit.observed > MAX_CONFIGURATION_BYTES);
            assert!(short.terminal().is_none());
        }
        Err(parent::ParentError::Limit(limit)) => {
            assert_eq!(limit.maximum, MAX_CONFIGURATION_BYTES);
            assert!(limit.observed > MAX_CONFIGURATION_BYTES);
        }
        Err(error) => panic!("short parent admission changed its typed failure: {error:?}"),
    }
}

#[test]
fn parent_semantic_callback_limit_retains_both_boundaries_and_settlement() {
    let f = ParentFixture::new(true, true, "result");
    let diagnostic = f.diagnostic(
        true,
        Reason::TestAssertionFalse,
        "Café 🌱 assertion from the retained generated original",
    );
    let item_bytes = serde_json::to_vec(&diagnostic).unwrap().len();
    let count = (process::STATE_LIMIT * 3 / 4 / item_bytes).clamp(1, 64);
    // Many bounded, structured diagnostics make the admitted semantic decode
    // dominate the earlier publication and borrowed envelope validation peaks.
    f.write(FrameKind::Result, "failed", vec![diagnostic; count]);
    assert!(
        fs::metadata(f.directory.path().join("terminal-frame"))
            .unwrap()
            .len()
            < process::STATE_LIMIT as u64
    );
    let first = f
        .run(f.caller, Duration::from_secs(5), &AtomicBool::new(false))
        .unwrap();
    complete(&first);
    assert_eq!(first.status(), parent::ReceiptStatus::Failed);
    assert_eq!(first.terminal().unwrap().diagnostics().len(), count);
    let peak = first.peak_metadata_bytes();
    drop(first);
    let exact_caller = MAX_CONFIGURATION_BYTES - peak;
    assert!(exact_caller > f.caller);
    let exact = f
        .run(
            exact_caller,
            Duration::from_secs(5),
            &AtomicBool::new(false),
        )
        .unwrap();
    complete(&exact);
    assert_eq!(exact.status(), parent::ReceiptStatus::Failed);
    assert_eq!(
        exact_caller + exact.peak_metadata_bytes(),
        MAX_CONFIGURATION_BYTES
    );
    drop(exact);
    let short = f
        .run(
            exact_caller + 1,
            Duration::from_secs(5),
            &AtomicBool::new(false),
        )
        .expect("semantic refusal preserves the spawned worker report");
    complete(&short);
    assert_eq!(short.status(), parent::ReceiptStatus::Faulted);
    assert!(short.terminal().is_none());
    assert!(short.worker().process().result.is_none());
    assert!(matches!(
        short.worker().process().fault,
        Some(process::Fault::Protocol(_))
    ));
    let Some(AdmittedWireError::Limit(semantic)) = short.terminal_failure() else {
        panic!("one-byte-short semantic callback preserves its typed limit")
    };
    let supervisor = short
        .worker()
        .metadata_limit()
        .expect("the supervisor retains the callback limit");
    let full = short.metadata_limit().unwrap();
    assert_eq!(full, *semantic);
    assert_eq!(full.resource, "diagnostic wire metadata bytes");
    assert_eq!(full.maximum, MAX_CONFIGURATION_BYTES);
    assert_eq!(full.observed, MAX_CONFIGURATION_BYTES + 1);
    assert_eq!(supervisor.resource, full.resource);
    assert!(supervisor.maximum < full.maximum);
    assert_eq!(supervisor.observed, supervisor.maximum + 1);
    assert_eq!(
        full.observed,
        MAX_CONFIGURATION_BYTES - supervisor.maximum + supervisor.observed
    );
    assert_eq!(
        exact_caller + 1 + short.peak_metadata_bytes(),
        MAX_CONFIGURATION_BYTES
    );
}

#[test]
fn parent_missing_receipt_cancel_and_changed_artifact_leave_spawn_marker_absent() {
    let f = ParentFixture::new(true, false, "result");
    f.write(FrameKind::Result, "passed", vec![]);
    for caller in [0, MAX_CONFIGURATION_BYTES] {
        assert!(
            f.run(caller, Duration::from_secs(5), &AtomicBool::new(false))
                .is_err()
        );
        assert!(!f.marker().exists());
    }
    assert!(
        matches!(f.run(f.caller, Duration::from_secs(5), &AtomicBool::new(true)),
        Err(parent::ParentError::Publication(error)) if matches!(error.failure, rava_host::source_files::test_capsule::Failure::Cancelled))
    );
    assert!(!f.marker().exists());
    fs::write(f.prepared.path(), "changed native artifact").unwrap();
    assert!(matches!(
        f.run(f.caller, Duration::from_secs(5), &AtomicBool::new(false)),
        Err(parent::ParentError::Artifact(_))
    ));
    assert!(!f.marker().exists());
    assert!(!f.directory.path().join("worker-capsule-2").exists());
}

#[test]
fn parent_rejects_extra_originals_and_outside_physical_selection_before_publication() {
    let f = ParentFixture::new(true, false, "result");
    f.write(FrameKind::Result, "passed", vec![]);
    let binding = &f.prepared.capsule().binding;
    let extra = source("/outside/native-parent.rava", "domain Extra\n");
    let extra_digest = metadata::digest(extra.text().as_bytes());
    let extra_key = "9".repeat(64);
    let mut inputs = binding
        .sources
        .rows()
        .iter()
        .map(|row| ResolvedSourceInput {
            kind: match row.kind {
                SourceKind2::Manifest => ResolvedSourceKind::Manifest,
                SourceKind2::Module => ResolvedSourceKind::Module,
                SourceKind2::Example => ResolvedSourceKind::Example,
            },
            key: row.key.as_str(),
            digest: row.digest.as_str(),
            original: (row.original.file, row.original.revision),
            name: row.name.as_str(),
            text: row.text.as_str(),
        })
        .collect::<Vec<_>>();
    inputs.push(ResolvedSourceInput {
        kind: ResolvedSourceKind::Module,
        key: &extra_key,
        digest: &extra_digest,
        original: (extra.file().number(), extra.revision().number()),
        name: extra.name(),
        text: extra.text(),
    });
    let outside = SourceMap::from_resolved(&binding.snapshot, inputs.iter().cloned(), 0).unwrap();
    let caller = outside.resolved_metadata_bytes().unwrap()
        + f.prepared.additional_metadata_bytes()
        + f.launch.metadata_bytes();
    assert!(matches!(
        parent::run_native(
            &f.prepared,
            &outside,
            &f.launch,
            &[],
            caller,
            Duration::from_secs(5),
            &AtomicBool::new(false)
        ),
        Err(parent::ParentError::Invalid(_))
    ));
    assert!(!f.marker().exists());
    let row = &binding.sources.rows()[0];
    let selection = [SourceSelection {
        key: &row.key,
        physical: (extra.file(), extra.revision()),
    }];
    assert!(matches!(
        parent::run_native(
            &f.prepared,
            &f.sources,
            &f.launch,
            &selection,
            f.caller + size_of_val(&selection),
            Duration::from_secs(5),
            &AtomicBool::new(false)
        ),
        Err(parent::ParentError::Invalid(_))
    ));
    assert!(!f.marker().exists());
}

#[test]
fn parent_process_faults_keep_output_counts_and_actual_settlement() {
    for mode in ["repeat", "trailing", "overflow", "timeout"] {
        let f = ParentFixture::new(true, false, mode);
        f.write(FrameKind::Result, "passed", vec![]);
        let timeout = if mode == "timeout" {
            Duration::from_millis(200)
        } else {
            Duration::from_secs(5)
        };
        let report = f.run(f.caller, timeout, &AtomicBool::new(false)).unwrap();
        complete(&report);
        match mode {
            "repeat" | "trailing" => {
                assert_eq!(report.status(), parent::ReceiptStatus::Faulted);
                assert!(matches!(
                    report.worker().process().fault,
                    Some(process::Fault::Protocol(_))
                ));
            }
            "overflow" => {
                assert_eq!(report.status(), parent::ReceiptStatus::Faulted);
                assert!(matches!(
                    report.worker().process().fault,
                    Some(process::Fault::OutputLimit(process::Stream::Stdout))
                ));
                assert!(
                    report.worker().process().stdout.observed_bytes > process::OUTPUT_LIMIT as u64
                );
                assert_eq!(
                    report.worker().process().stdout.prefix.len(),
                    process::OUTPUT_LIMIT
                );
                // The child test runner writes its banner before this fixture's output.
                assert!(
                    report
                        .worker()
                        .process()
                        .stdout
                        .prefix
                        .windows(b"raw private output".len())
                        .any(|bytes| bytes == b"raw private output")
                );
            }
            "timeout" => {
                assert_eq!(report.status(), parent::ReceiptStatus::Interrupted);
                assert_eq!(
                    report.worker().process().fault,
                    Some(process::Fault::Timeout)
                );
                assert!(report.worker().process().duration.is_some());
            }
            _ => unreachable!(),
        }
        let debug = format!("{report:?}");
        assert!(!debug.contains("raw private output"));
    }
}

#[test]
fn parent_active_cancellation_retains_observed_worker_settlement() {
    let f = ParentFixture::new(true, false, "timeout");
    f.write(FrameKind::Result, "passed", vec![]);
    let cancellation = AtomicBool::new(false);
    let marker = f.directory.path().join("active");
    std::thread::scope(|scope| {
        let (finished, completion) = std::sync::mpsc::channel::<()>();
        let request = &cancellation;
        let requester = scope.spawn(move || {
            while !marker.exists() {
                match completion.recv_timeout(Duration::from_millis(10)) {
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                        return false;
                    }
                }
            }
            request.store(true, Ordering::Release);
            true
        });
        let result = f.run(f.caller, Duration::from_secs(5), &cancellation);
        drop(finished);
        assert!(requester.join().unwrap(), "worker did not become active");
        let report = result.unwrap();
        complete(&report);
        assert_eq!(report.status(), parent::ReceiptStatus::Interrupted);
        assert_eq!(
            report.worker().process().fault,
            Some(process::Fault::Cancelled)
        );
        assert!(report.worker().process().duration.is_some());
        assert!(f.marker().exists());
    });
}

#[test]
fn worker() {
    let Some(mode) = std::env::var_os(MODE) else {
        return;
    };
    fs::write("spawned", b"started").unwrap();
    let mut channels = process::WorkerChannels::inherit().unwrap();
    let mut bytes = Vec::new();
    channels.capsule.read_to_end(&mut bytes).unwrap();
    let capsule = capsule::Capsule2::decode(&bytes, 0).unwrap();
    assert_eq!(capsule.binding.engine, capsule::Engine::Native);
    let identity = process::ControlIdentity {
        prepared_digest: capsule.prepared_digest,
        export_digest: capsule.binding.export_digest,
    };
    let frame = fs::read("terminal-frame").unwrap();
    if mode == "preparation" {
        channels.preparation_failure(&identity, &frame).unwrap();
        return;
    }
    assert!(channels.ready_and_wait_start(&identity).unwrap());
    match mode.to_str().unwrap() {
        "overflow" => {
            let mut output = vec![b'x'; process::OUTPUT_LIMIT + 1];
            output[..b"raw private output".len()].copy_from_slice(b"raw private output");
            let _ = std::io::stdout().lock().write_all(&output);
        }
        "timeout" => {
            fs::write("active", b"started").unwrap();
            std::thread::sleep(Duration::from_secs(10));
        }
        "raw-result" => {
            // Bypass the checked sender so the supervisor receives the altered
            // frame, including an invalid control identity.
            let mut state = File::options().write(true).open("/dev/fd/4").unwrap();
            state
                .write_all(&(frame.len() as u32).to_be_bytes())
                .unwrap();
            state.write_all(&frame).unwrap();
            return;
        }
        "repeat" | "trailing" => {
            // The paired private protocol's state descriptor is 4. Open a
            // second write handle before the ordinary terminal closes its own.
            let mut repeated = File::options().write(true).open("/dev/fd/4").unwrap();
            channels.result(&identity, &frame).unwrap();
            if mode == "repeat" {
                let _ = repeated.write_all(&(frame.len() as u32).to_be_bytes());
                let _ = repeated.write_all(&frame);
            } else {
                let _ = repeated.write_all(b"x");
            }
            return;
        }
        "result" => {}
        other => panic!("unknown native parent fixture mode {other}"),
    }
    channels.result(&identity, &frame).unwrap();
}
