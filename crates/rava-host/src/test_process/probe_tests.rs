use super::tests::{Fixture, settled, wait_for};
use super::*;
use std::mem::size_of;

fn shell(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(script);
    command
}
fn execute(script: &str, stdout: usize, stderr: usize) -> ProbeReport {
    probe(
        shell(script),
        &AtomicBool::new(false),
        stdout,
        stderr,
        3 * 1024 * 1024,
    )
    .unwrap()
}
fn receipt(report: &ProbeReport) {
    assert_eq!(
        report.metadata_bytes(),
        size_of::<ProbeReport>()
            + report.stdout.prefix.capacity()
            + report.process.stderr.prefix.capacity()
    );
}

#[test]
fn captures_exact_binary_streams_and_preserves_nonzero_status() {
    let report = execute(
        "printf '\\000\\377A'; printf '\\000\\376B' >&2; exit 7",
        3,
        3,
    );
    settled(&report.process);
    assert_eq!(report.stdout.prefix, [0, 255, b'A']);
    assert_eq!(report.process.stderr.prefix, [0, 254, b'B']);
    assert_eq!(report.stdout.observed_bytes, 3);
    assert_eq!(report.process.stderr.observed_bytes, 3);
    assert_eq!(report.process.exit_code, Some(7));
    assert!(!report.stdout.exceeded);
    assert!(!report.process.stderr.exceeded);
    assert!(report.process.fault.is_none());
    receipt(&report);
}

#[test]
fn a_byte_beyond_either_allowance_is_a_terminal_fault() {
    for (script, stdout, stderr, stream) in [
        ("printf abc; printf xyz >&2", 2, 3, Stream::Stdout),
        ("printf abc; printf xyz >&2", 3, 2, Stream::Stderr),
        ("printf a", 0, 0, Stream::Stdout),
        ("printf b >&2", 0, 0, Stream::Stderr),
    ] {
        let report = execute(script, stdout, stderr);
        settled(&report.process);
        assert_eq!(
            report.process.fault,
            Some(Fault::OutputLimit(stream)),
            "{report:?}"
        );
        assert!(report.stdout.prefix.len() <= stdout);
        assert!(report.process.stderr.prefix.len() <= stderr);
        receipt(&report);
    }
    let report = execute(":", 0, 0);
    assert!(report.process.fault.is_none());
    settled(&report.process);
    receipt(&report);
}

#[test]
fn interleaved_pipes_are_drained_to_completion() {
    let report = execute(
        "i=0; while [ $i -lt 8192 ]; do printf abcdefgh; printf 12345678 >&2; i=$((i+1)); done",
        65536,
        65536,
    );
    settled(&report.process);
    assert!(report.process.fault.is_none(), "{report:?}");
    assert_eq!(report.stdout.prefix, b"abcdefgh".repeat(8192));
    assert_eq!(report.process.stderr.prefix, b"12345678".repeat(8192));
    receipt(&report);
}

#[test]
fn overflow_settles_a_term_resistant_writer() {
    let report = execute(
        "trap '' TERM; while :; do printf abcdefgh; printf 12345678 >&2; done",
        32,
        32,
    );
    settled(&report.process);
    assert!(
        matches!(report.process.fault, Some(Fault::OutputLimit(_))),
        "{report:?}"
    );
    assert!(report.process.settlement.term_requested);
    assert!(report.process.settlement.kill_requested);
    assert_eq!(report.process.signal, Some(libc::SIGKILL));
    receipt(&report);
}

#[test]
fn reports_actual_signal_and_spawn_failure() {
    let report = execute("kill -KILL $$", 0, 0);
    settled(&report.process);
    assert_eq!(report.process.signal, Some(libc::SIGKILL));
    assert!(report.process.exit_code.is_none());
    assert!(report.process.fault.is_none());
    assert!(matches!(
        probe(
            Command::new("/rava/absent-probe"),
            &AtomicBool::new(false),
            0,
            0,
            65536
        ),
        Err(ProbeError::Io(_))
    ));
}

#[test]
fn pre_cancelled_report_admits_only_its_header() {
    let header = size_of::<ProbeReport>();
    let result = probe(
        Command::new("/rava/absent-probe"),
        &AtomicBool::new(true),
        usize::MAX,
        usize::MAX,
        header - 1,
    );
    assert!(
        matches!(result, Err(ProbeError::Limit(limit)) if limit.observed == header && limit.maximum == header - 1)
    );
    let report = probe(
        Command::new("/rava/absent-probe"),
        &AtomicBool::new(true),
        usize::MAX,
        usize::MAX,
        header,
    )
    .unwrap();
    assert!(!report.process.spawned);
    assert!(report.process.cancelled);
    assert!(report.process.settlement.group_absent);
    assert_eq!(report.metadata_bytes(), header);
    receipt(&report);
}

#[test]
fn metadata_and_stream_limits_are_checked_before_spawning() {
    let fixture = Fixture::new();
    let marker = fixture.marker("probe-spawned");
    let command = || {
        let mut command = shell("printf spawned > \"$1\"");
        command.arg("probe").arg(&marker);
        command
    };
    let exact = size_of::<ProbeReport>() + DRAIN_BYTES + 17 + 31;
    let result = probe(command(), &AtomicBool::new(false), 17, 31, exact - 1);
    assert!(matches!(result, Err(ProbeError::Limit(limit)) if limit.observed == exact));
    assert!(!marker.exists());
    for (stdout, stderr) in [
        (MAX_PROBE_STREAM_BYTES + 1, 0),
        (0, MAX_PROBE_STREAM_BYTES + 1),
        (usize::MAX, usize::MAX),
    ] {
        assert!(matches!(
            probe(
                command(),
                &AtomicBool::new(false),
                stdout,
                stderr,
                usize::MAX
            ),
            Err(ProbeError::Limit(_))
        ));
        assert!(!marker.exists());
    }
    let report = probe(command(), &AtomicBool::new(false), 17, 31, exact).unwrap();
    assert!(marker.exists());
    settled(&report.process);
    assert!(report.process.fault.is_none());
    assert_eq!(report.metadata_bytes() + DRAIN_BYTES, exact);
    receipt(&report);
    // Exercise the actual stream ceiling, as well as the small exact boundary.
    let report = probe(
        shell(":"),
        &AtomicBool::new(false),
        MAX_PROBE_STREAM_BYTES,
        MAX_PROBE_STREAM_BYTES,
        usize::MAX,
    )
    .unwrap();
    receipt(&report);
}

#[test]
fn active_probe_cancellation_settles_its_descendant() {
    let fixture = Fixture::new();
    let cancellation = AtomicBool::new(false);
    let (report, ready) = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let ready = wait_for(&fixture.marker("ready"));
            cancellation.store(true, Ordering::Release);
            ready
        });
        let report = probe(
            fixture.command("active"),
            &cancellation,
            65536,
            1024,
            131072,
        )
        .unwrap();
        (report, watcher.join().unwrap())
    });
    assert!(ready);
    settled(&report.process);
    assert!(report.process.cancelled);
    assert!(report.process.settlement.term_requested);
    assert!(report.process.settlement.kill_requested);
    assert!(report.process.fault.is_none(), "{report:?}");
    assert!(fixture.marker("descendant-reaped").exists());
    receipt(&report);
}
