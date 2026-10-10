//! Deterministic I/O faults around the actual owned worker state machine.
use super::*;
use std::mem::size_of;

const ALLOWANCE: usize = 2 * 1024 * 1024;

fn operations(operation: Operation, phase: FailurePhase, kind: io::ErrorKind) -> Operations {
    Operations {
        failure: Some(InjectedFailure {
            operation,
            phase,
            kind,
        }),
        ..Operations::default()
    }
}
fn valid(kind: FrameKind, bytes: &[u8], _: usize) -> Result<(), WorkerValidationError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    if kind == FrameKind::Result && value["test"] != "fixture-test" {
        return Err(WorkerValidationError::Invalid("wrong selected test"));
    }
    Ok(())
}
fn admitted(fixture: &Fixture, mode: &str, ops: &mut Operations) -> WorkerReport {
    let capsule = File::open(fixture.root.join("capsule")).unwrap();
    run_admitted_with_operations(
        command(mode),
        &capsule,
        &identity(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        ALLOWANCE,
        ops,
        valid,
    )
    .expect("post-spawn I/O retains an admitted report")
}
fn legacy(fixture: &Fixture, mode: &str, ops: &mut Operations) -> ProcessReport {
    let capsule = File::open(fixture.root.join("capsule")).unwrap();
    run_with_operations(
        command(mode),
        &capsule,
        &identity(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        None,
        ops,
        valid,
    )
    .expect("the legacy path also retains post-spawn process facts")
}
fn receipt(value: &WorkerReport) {
    let report = value.process();
    assert!(value.spawned());
    assert!(value.metadata_limit().is_none());
    assert_eq!(
        value.metadata_bytes(),
        size_of::<WorkerReport>()
            + report.stdout.prefix.capacity()
            + report.stderr.prefix.capacity()
            + report.result.as_ref().map_or(0, Vec::capacity)
            + report.preparation_failure.as_ref().map_or(0, Vec::capacity)
    );
    assert!(value.peak_metadata_bytes() >= value.metadata_bytes());
    assert!(value.peak_metadata_bytes() <= ALLOWANCE);
}
fn observed(report: &ProcessReport, kind: io::ErrorKind, started: bool) {
    assert_eq!(report.fault, Some(Fault::Io(kind)), "{report:?}");
    settled(report);
    assert_eq!(report.duration.is_some(), started, "{report:?}");
    assert!(
        report.exit_code.is_some() || report.signal.is_some(),
        "{report:?}"
    );
}

fn stages() -> Vec<(Operation, FailurePhase, io::ErrorKind)> {
    use FailurePhase::{AfterStart, BeforeStart};
    use Operation::*;
    vec![
        (TakeStdout, BeforeStart, io::ErrorKind::InvalidData),
        (TakeStderr, BeforeStart, io::ErrorKind::InvalidData),
        (
            StateNonblocking,
            BeforeStart,
            io::ErrorKind::PermissionDenied,
        ),
        (
            StdoutNonblocking,
            BeforeStart,
            io::ErrorKind::PermissionDenied,
        ),
        (
            StderrNonblocking,
            BeforeStart,
            io::ErrorKind::PermissionDenied,
        ),
        (CaptureStdout, BeforeStart, io::ErrorKind::Other),
        (CaptureStderr, BeforeStart, io::ErrorKind::Other),
        (CaptureStdout, AfterStart, io::ErrorKind::Other),
        (CaptureStderr, AfterStart, io::ErrorKind::Other),
        (StartConstruction, BeforeStart, io::ErrorKind::OutOfMemory),
        (StartWrite, BeforeStart, io::ErrorKind::BrokenPipe),
        (Wait, BeforeStart, io::ErrorKind::Other),
        (Wait, AfterStart, io::ErrorKind::Other),
        (Poll, BeforeStart, io::ErrorKind::Other),
        (Poll, AfterStart, io::ErrorKind::Other),
    ]
}

#[test]
fn admitted_io_at_each_post_spawn_stage_retains_actual_settlement() {
    let fixture = Fixture::new();
    for (operation, phase, kind) in stages() {
        let mut ops = operations(operation, phase, kind);
        let started = matches!(phase, FailurePhase::AfterStart);
        let report = admitted(&fixture, if started { "hang" } else { "good" }, &mut ops);
        assert!(ops.triggered, "{operation:?}");
        receipt(&report);
        observed(report.process(), kind, started);
        assert!(report.process().result.is_none());
    }
}

#[test]
fn legacy_io_at_each_post_spawn_stage_returns_the_shared_process_report() {
    let fixture = Fixture::new();
    for (operation, phase, kind) in stages() {
        let mut ops = operations(operation, phase, kind);
        let started = matches!(phase, FailurePhase::AfterStart);
        let report = legacy(&fixture, if started { "hang" } else { "good" }, &mut ops);
        assert!(ops.triggered, "{operation:?}");
        observed(&report, kind, started);
        assert!(report.result.is_none());
    }
}

#[test]
fn incomplete_start_header_and_body_keep_duration_absent_on_both_paths() {
    let fixture = Fixture::new();
    for remaining in [1, 4 + 5] {
        for bounded in [false, true] {
            let mut ops = Operations {
                partial_start: Some(remaining),
                ..Operations::default()
            };
            if bounded {
                let report = admitted(&fixture, "good", &mut ops);
                receipt(&report);
                observed(report.process(), io::ErrorKind::BrokenPipe, false);
                assert!(report.process().result.is_none());
            } else {
                let report = legacy(&fixture, "good", &mut ops);
                observed(&report, io::ErrorKind::BrokenPipe, false);
                assert!(report.result.is_none());
            }
            assert!(ops.triggered);
        }
    }
}

fn retained(report: &ProcessReport) {
    observed(report, io::ErrorKind::Other, true);
    assert_eq!(report.result.as_deref(), Some(result("passed").as_slice()));
    assert!(
        report
            .stdout
            .prefix
            .windows(16)
            .any(|value| value == b"retained stdout\n")
    );
    assert!(
        report
            .stderr
            .prefix
            .windows(16)
            .any(|value| value == b"retained stderr\n")
    );
    assert_eq!(
        report.stdout.observed_bytes,
        report.stdout.prefix.len() as u64
    );
    assert_eq!(
        report.stderr.observed_bytes,
        report.stderr.prefix.len() as u64
    );
}
#[test]
fn later_capture_wait_and_poll_faults_preserve_accepted_frame_and_prefixes() {
    let fixture = Fixture::new();
    for operation in [
        Operation::CaptureStdout,
        Operation::CaptureStderr,
        Operation::Wait,
        Operation::Poll,
    ] {
        let mut ops = operations(operation, FailurePhase::Retained, io::ErrorKind::Other);
        let report = admitted(&fixture, "retained-before-fault", &mut ops);
        assert!(ops.triggered, "{operation:?}");
        receipt(&report);
        retained(report.process());
        let mut ops = operations(operation, FailurePhase::Retained, io::ErrorKind::Other);
        let report = legacy(&fixture, "retained-before-fault", &mut ops);
        assert!(ops.triggered, "{operation:?}");
        retained(&report);
    }
}

#[test]
fn io_fault_records_term_grace_kill_and_observed_signal_for_an_ignoring_worker() {
    let fixture = Fixture::new();
    let mut ops = operations(
        Operation::Wait,
        FailurePhase::Retained,
        io::ErrorKind::Other,
    );
    let began = Instant::now();
    let report = admitted(&fixture, "retained-ignore-term", &mut ops);
    assert!(ops.triggered);
    receipt(&report);
    observed(report.process(), io::ErrorKind::Other, true);
    assert!(report.process().settlement.term_requested);
    assert!(report.process().settlement.kill_requested);
    assert_eq!(report.process().signal, Some(libc::SIGKILL));
    assert!(began.elapsed() >= TERM_GRACE);
    assert!(began.elapsed() < TERM_GRACE + REAP_LIMIT + Duration::from_secs(1));
}

#[test]
fn later_io_preserves_the_first_protocol_fault_and_callback_limit() {
    let fixture = Fixture::new();
    let capsule = File::open(fixture.root.join("capsule")).unwrap();
    let mut ops = operations(Operation::Wait, FailurePhase::Faulted, io::ErrorKind::Other);
    let mut granted = 0;
    let report = run_admitted_with_operations(
        command("good"),
        &capsule,
        &identity(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        ALLOWANCE,
        &mut ops,
        |_, _, remaining| {
            granted = remaining;
            Err(WorkerValidationError::Limit(
                rava_source::configuration::ConfigurationLimit {
                    resource: "retained semantic fixture",
                    maximum: remaining,
                    observed: remaining + 1,
                },
            ))
        },
    )
    .unwrap();
    assert!(ops.triggered);
    assert!(report.spawned());
    settled(report.process());
    assert!(matches!(report.process().fault, Some(Fault::Protocol(_))));
    assert!(report.process().result.is_none());
    let limit = report.metadata_limit().unwrap();
    assert_eq!(limit.resource, "retained semantic fixture");
    assert_eq!(limit.maximum, granted);
    assert_eq!(limit.observed, granted + 1);
    let mut ops = operations(Operation::Wait, FailurePhase::Faulted, io::ErrorKind::Other);
    let report = legacy(&fixture, "wrong-test", &mut ops);
    assert!(ops.triggered);
    settled(&report);
    assert_eq!(report.fault, Some(Fault::Protocol("wrong selected test")));
}

#[test]
fn prespawn_errors_remain_typed_and_do_not_visit_post_spawn_operations() {
    let fixture = Fixture::new();
    let absent = fixture.root.join("absent-worker");
    let mut ops = operations(
        Operation::Wait,
        FailurePhase::BeforeStart,
        io::ErrorKind::Other,
    );
    let error = run_admitted_with_operations(
        Command::new(&absent),
        &fixture.capsule,
        &identity(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        ALLOWANCE,
        &mut ops,
        valid,
    )
    .unwrap_err();
    assert!(matches!(error, WorkerError::Io(error) if error.kind() == io::ErrorKind::NotFound));
    assert!(!ops.triggered);
    let error = run_with_operations(
        Command::new(&absent),
        &fixture.capsule,
        &identity(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        None,
        &mut ops,
        valid,
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotFound);
    assert!(!ops.triggered);
}
