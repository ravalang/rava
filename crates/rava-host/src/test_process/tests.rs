use super::*;
use std::{
    fs::{self, OpenOptions},
    path::PathBuf,
    sync::atomic::AtomicU64,
};

const MODE: &str = "RAVA_HOST_TEST_PROCESS_WORKER";
const SIGNAL_PID: &str = "RAVA_HOST_TEST_PROCESS_SIGNAL_PID";
const WORKER: &str = "test_process::unix::tests::worker";
static NEXT: AtomicU64 = AtomicU64::new(0);
static RESTORED_SIGNAL: AtomicI32 = AtomicI32::new(0);
extern "C" fn restored_handler(signal: libc::c_int) {
    RESTORED_SIGNAL.store(signal, Ordering::Relaxed);
}

struct Fixture {
    root: PathBuf,
    capsule: File,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-test-process-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let path = root.join("capsule");
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        output.write_all(b"capsule-fixture").unwrap();
        drop(output);
        Self {
            capsule: File::open(path).unwrap(),
            root,
        }
    }
    fn run(&self, mode: &str, timeout: Duration, cancel: &AtomicBool) -> ProcessReport {
        let capsule = File::open(self.root.join("capsule")).unwrap();
        run(
            command(mode),
            &capsule,
            &identity(),
            timeout,
            cancel,
            |kind, bytes| {
                let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                if kind == FrameKind::Result && value["test"] != "fixture-test" {
                    return Err("wrong selected test");
                }
                if value["diagnostics"] != serde_json::json!([]) {
                    return Err("invalid sanitized diagnostics");
                }
                Ok(())
            },
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}
fn identity() -> ControlIdentity {
    ControlIdentity {
        prepared_digest: "a".repeat(64),
        export_digest: "b".repeat(64),
    }
}
fn command(mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", WORKER, "--nocapture", "--test-threads=1"])
        .env(MODE, mode);
    command
}
fn result(assertion: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema":"rava.test-result", "version":1, "export_digest":identity().export_digest,
        "test":"fixture-test", "assertion":assertion, "diagnostics":[]
    }))
    .unwrap()
}
fn preparation() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema":"rava.test-preparation", "version":1,
        "prepared_digest":identity().prepared_digest, "export_digest":identity().export_digest,
        "diagnostics":[]
    }))
    .unwrap()
}

#[test]
fn preparation_and_result_accept_closed_legacy_and_resolved_frames() {
    for (bytes, check) in [
        (
            preparation(),
            check_preparation as fn(&[u8], &ControlIdentity) -> bool,
        ),
        (
            result("passed"),
            check_result as fn(&[u8], &ControlIdentity) -> bool,
        ),
    ] {
        assert!(check(&bytes, &identity()));
        let mut resolved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        resolved["version"] = serde_json::json!(2);
        resolved["identity_profile"] = serde_json::json!("resolved-v2");
        resolved["snapshot"] = serde_json::json!("c".repeat(64));
        assert!(check(&serde_json::to_vec(&resolved).unwrap(), &identity()));

        for (field, invalid) in [
            ("version", serde_json::json!(1)),
            ("version", serde_json::json!(3)),
            ("identity_profile", serde_json::json!("legacy-v1")),
            ("identity_profile", serde_json::Value::Null),
            ("snapshot", serde_json::json!("c".repeat(63))),
            ("snapshot", serde_json::json!("g".repeat(64))),
            ("snapshot", serde_json::Value::Null),
            ("export_digest", serde_json::json!("d".repeat(64))),
            ("extra", serde_json::json!(true)),
        ] {
            let mut altered = resolved.clone();
            altered[field] = invalid;
            assert!(
                !check(&serde_json::to_vec(&altered).unwrap(), &identity()),
                "{field}: {altered}"
            );
        }
        for field in ["identity_profile", "snapshot"] {
            let mut altered = resolved.clone();
            altered.as_object_mut().unwrap().remove(field);
            assert!(!check(&serde_json::to_vec(&altered).unwrap(), &identity()));
        }
        let encoded = serde_json::to_string(&resolved).unwrap();
        let duplicate = format!("{{\"version\":2,{}", &encoded[1..]);
        assert!(!check(duplicate.as_bytes(), &identity()));
        let mut oversized = resolved.clone();
        oversized["diagnostics"] = serde_json::json!(["x".repeat(STATE_LIMIT)]);
        assert!(!check(
            &serde_json::to_vec(&oversized).unwrap(),
            &identity()
        ));

        resolved["version"] = serde_json::json!(2);
        resolved.as_object_mut().unwrap().remove("snapshot");
        resolved.as_object_mut().unwrap().remove("identity_profile");
        assert!(!check(&serde_json::to_vec(&resolved).unwrap(), &identity()));
    }
}

#[test]
fn resolved_frames_retain_preparation_identity_and_assertion_checks() {
    let mut preparation: serde_json::Value = serde_json::from_slice(&preparation()).unwrap();
    let mut result: serde_json::Value = serde_json::from_slice(&result("passed")).unwrap();
    for value in [&mut preparation, &mut result] {
        value["version"] = serde_json::json!(2);
        value["identity_profile"] = serde_json::json!("resolved-v2");
        value["snapshot"] = serde_json::json!("c".repeat(64));
    }
    preparation["prepared_digest"] = serde_json::json!("d".repeat(64));
    assert!(!check_preparation(
        &serde_json::to_vec(&preparation).unwrap(),
        &identity()
    ));
    result["assertion"] = serde_json::json!("unknown");
    assert!(!check_result(
        &serde_json::to_vec(&result).unwrap(),
        &identity()
    ));
}
fn settled(report: &ProcessReport) {
    assert!(report.settlement.leader_reaped, "{report:?}");
    assert!(report.settlement.group_absent, "{report:?}");
}

// This test is also the owned subprocess entry. It does nothing in the ordinary
// test runner. Each spawned worker exits directly so libtest does not append its
// own result after the private protocol has completed.
#[test]
fn worker() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    if let Some(signal) = mode.strip_prefix("signal-owner-") {
        let signal: i32 = signal.parse().unwrap();
        // This whole handler lifecycle lives in an owned subprocess, so the
        // test runner and parallel tests retain their original signal actions.
        unsafe {
            libc::signal(signal, restored_handler as *const () as usize);
        }
        let owner = SignalCancellation::install().unwrap();
        assert!(!owner.cancellation().load(Ordering::Acquire));
        assert_eq!(owner.signal(), None);
        assert_eq!(
            SignalCancellation::install().err().unwrap().kind(),
            io::ErrorKind::AlreadyExists
        );
        let fixture = Fixture::new();
        let report = fixture.run(
            &format!("signal-parent-{signal}"),
            Duration::from_secs(3),
            owner.cancellation(),
        );
        assert_eq!(report.fault, Some(Fault::Cancelled));
        assert_eq!(owner.signal(), Some(signal));
        settled(&report);
        assert!(report.settlement.term_requested);
        assert!(report.settlement.kill_requested);
        drop(owner);
        unsafe {
            libc::raise(signal);
        }
        assert_eq!(RESTORED_SIGNAL.load(Ordering::Relaxed), signal);
        let second = SignalCancellation::install().unwrap();
        assert!(!second.cancellation().load(Ordering::Acquire));
        assert_eq!(second.signal(), None);
        drop(second);
        drop(fixture);
        std::process::exit(0);
    }
    if mode == "descendant-fds" {
        for fd in [CAPSULE, STATE, CONTROL] {
            assert_eq!(
                flags(fd, libc::F_GETFD).unwrap_err().raw_os_error(),
                Some(libc::EBADF)
            );
        }
        std::process::exit(0);
    }
    if mode == "descendant-wait" {
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
        }
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(19);
    }
    let mut channels = WorkerChannels::inherit().unwrap();
    if mode.starts_with("signal-parent-") {
        let mut pid = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(std::env::var_os(SIGNAL_PID).unwrap())
            .unwrap();
        pid.write_all(&std::process::id().to_be_bytes()).unwrap();
    }
    for fd in [CAPSULE, STATE, CONTROL] {
        assert_ne!(flags(fd, libc::F_GETFD).unwrap() & libc::FD_CLOEXEC, 0);
    }
    let mut capsule = String::new();
    channels.capsule.read_to_string(&mut capsule).unwrap();
    assert_eq!(capsule, "capsule-fixture");
    let identity = identity();
    match mode.as_str() {
        "preparation-hang" => {
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
            }
            channels
                .preparation_failure(&identity, &preparation())
                .unwrap();
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(19);
        }
        "preparation-descendant" => {
            let child = command("descendant-wait")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            // The supervisor owns this group even when its leader exits before
            // START. Keep the child live until that supervisor settles it.
            std::mem::drop(child);
            channels
                .preparation_failure(&identity, &preparation())
                .unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "preparation" => {
            channels
                .preparation_failure(&identity, &preparation())
                .unwrap();
            assert!(channels.state.is_none());
            drop(channels);
            std::process::exit(0);
        }
        "delayed-preparation" => std::thread::sleep(Duration::from_millis(160)),
        "cancel-preparation" => {
            let mut byte = [0];
            assert_eq!(channels.control.read(&mut byte).unwrap(), 0);
            drop(channels);
            std::process::exit(0);
        }
        "wrong-ready" => {
            let wrong = ControlIdentity {
                export_digest: "c".repeat(64),
                ..identity.clone()
            };
            frame_write(
                channels.state.as_mut().unwrap(),
                &control(&wrong, "ready").unwrap(),
                STATE_LIMIT,
            )
            .unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "before-start" => {
            frame_write(
                channels.state.as_mut().unwrap(),
                &result("passed"),
                STATE_LIMIT,
            )
            .unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "empty" => {
            drop(channels);
            std::process::exit(0);
        }
        "partial-header" => {
            channels.state.as_mut().unwrap().write_all(&[0, 0]).unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "oversized" => {
            channels
                .state
                .as_mut()
                .unwrap()
                .write_all(&((STATE_LIMIT + 1) as u32).to_be_bytes())
                .unwrap();
            drop(channels);
            std::process::exit(0);
        }
        _ => {}
    }
    if matches!(
        mode.as_str(),
        "hang" | "cancel" | "descendant-settlement" | "retained-ignore-term"
    ) {
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
        }
    }
    if !channels.ready_and_wait_start(&identity).unwrap() {
        std::process::exit(0);
    }
    if let Some(signal) = mode.strip_prefix("signal-parent-") {
        let signal: i32 = signal.parse().unwrap();
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
            assert_eq!(libc::kill(libc::getppid(), signal), 0);
        }
        std::thread::sleep(Duration::from_secs(30));
        std::process::exit(19);
    }
    match mode.as_str() {
        "hang" => {
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
            }
            std::thread::sleep(Duration::from_secs(30));
        }
        "signal" => unsafe {
            libc::raise(libc::SIGKILL);
        },
        "cancel" => {
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
            }
            while !channels.control_cancelled().unwrap() {
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(channels);
            std::process::exit(0);
        }
        "descendant-settlement" => {
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
            }
            let mut child = command("descendant-wait")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            // The descendant restores SIGTERM at entry. Its ordinary wait also
            // has a bound; the worker retains and reaps this exact child.
            while !channels.control_cancelled().unwrap() {
                std::thread::sleep(Duration::from_millis(2));
            }
            let _ = child.kill();
            child.wait().unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "descendant-fds" => unreachable!(),
        "check-descendant-fds" => {
            assert!(
                command("descendant-fds")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        "stderr-limit" | "stderr-over" => {
            let count = OUTPUT_LIMIT + usize::from(mode == "stderr-over");
            std::io::stderr().write_all(&vec![b'e'; count]).unwrap();
        }
        "both-streams" => {
            let stdout =
                std::thread::spawn(|| std::io::stdout().write_all(&vec![b'o'; 24_000]).unwrap());
            let stderr =
                std::thread::spawn(|| std::io::stderr().write_all(&vec![b'e'; 24_000]).unwrap());
            stdout.join().unwrap();
            stderr.join().unwrap();
        }
        "retained-before-fault" | "retained-ignore-term" => {
            std::io::stdout().write_all(b"retained stdout\n").unwrap();
            std::io::stderr().write_all(b"retained stderr\n").unwrap();
            channels.result(&identity, &result("passed")).unwrap();
            if mode == "retained-ignore-term" {
                std::thread::sleep(Duration::from_secs(30));
                std::process::exit(19);
            }
            while !channels.control_cancelled().unwrap() {
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(channels);
            std::process::exit(0);
        }
        "wrong-test" => {
            let mut value: serde_json::Value = serde_json::from_slice(&result("passed")).unwrap();
            value["test"] = serde_json::json!("other-test");
            channels
                .result(&identity, &serde_json::to_vec(&value).unwrap())
                .unwrap();
            drop(channels);
            std::process::exit(0);
        }
        "maximum-repeat" => {
            let mut value: serde_json::Value = serde_json::from_slice(&result("passed")).unwrap();
            let length = serde_json::to_vec(&value).unwrap().len();
            value["test"] =
                serde_json::Value::String("x".repeat(STATE_LIMIT - length + "fixture-test".len()));
            let bytes = serde_json::to_vec(&value).unwrap();
            assert_eq!(bytes.len(), STATE_LIMIT);
            frame_write(channels.state.as_mut().unwrap(), &bytes, STATE_LIMIT).unwrap();
            let _ = frame_write(channels.state.as_mut().unwrap(), &bytes, STATE_LIMIT);
            drop(channels);
            std::process::exit(0);
        }
        "repeat" => {
            let bytes = result("passed");
            frame_write(channels.state.as_mut().unwrap(), &bytes, STATE_LIMIT).unwrap();
            frame_write(channels.state.as_mut().unwrap(), &bytes, STATE_LIMIT).unwrap();
            drop(channels);
            std::process::exit(0);
        }
        _ => {}
    }
    channels
        .result(
            &identity,
            &result(if mode == "false" { "failed" } else { "passed" }),
        )
        .unwrap();
    assert!(channels.state.is_none());
    drop(channels);
    if mode == "cleanup-failure" {
        // Keep the completed result observable before the separate cleanup exit.
        std::thread::sleep(Duration::from_millis(30));
    }
    std::process::exit(if mode == "cleanup-failure" { 7 } else { 0 });
}

#[test]
fn parent_signals_request_owned_cancellation_and_restore_handlers_after_reaping() {
    struct Owner {
        child: Child,
        worker: Option<u32>,
        settled: bool,
    }
    impl Owner {
        fn settle(&mut self) {
            if let Some(pid) = self.worker {
                let _ = group(pid, libc::SIGKILL);
            }
            // Leave the supervisor alive to reap the owned worker first.
            let start = Instant::now();
            while self.child.try_wait().ok().flatten().is_none() && start.elapsed() < REAP_LIMIT {
                std::thread::sleep(Duration::from_millis(5));
            }
            if self.child.try_wait().ok().flatten().is_none() {
                let _ = self.child.kill();
            }
            let _ = self.child.wait();
            if let Some(pid) = self.worker {
                let start = Instant::now();
                while group(pid, 0).unwrap_or(false) && start.elapsed() < REAP_LIMIT {
                    let _ = group(pid, libc::SIGKILL);
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            self.settled = true;
        }
    }
    impl Drop for Owner {
        fn drop(&mut self) {
            if !self.settled {
                self.settle();
            }
        }
    }
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let fixture = Fixture::new();
        let path = fixture.root.join("signal-worker-pid");
        let child = command(&format!("signal-owner-{signal}"))
            .env(SIGNAL_PID, &path)
            .spawn()
            .unwrap();
        let mut owner = Owner {
            child,
            worker: None,
            settled: false,
        };
        // The execution watchdog starts after this owned handshake establishes
        // the nested process group. Startup preparation retains its ordinary
        // no-deadline contract, and early owner exit is observed separately.
        loop {
            if let Ok(bytes) = fs::read(&path)
                && let Ok(bytes) = <[u8; 4]>::try_from(bytes.as_slice())
            {
                owner.worker = Some(u32::from_be_bytes(bytes));
                break;
            }
            if let Some(status) = owner.child.try_wait().unwrap() {
                panic!("signal owner exited before its worker handshake: {status}");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let started = Instant::now();
        loop {
            if let Some(status) = owner.child.try_wait().unwrap() {
                assert!(status.success());
                assert!(!group(owner.worker.unwrap(), 0).unwrap());
                owner.settled = true;
                break;
            }
            if started.elapsed() > Duration::from_secs(10) {
                owner.settle();
                assert!(
                    !group(owner.worker.unwrap(), 0).unwrap(),
                    "nested worker remains"
                );
                panic!("signal owner did not settle");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn worker_protocol_retains_assertion_and_checks_real_settlement() {
    let fixture = Fixture::new();
    for mode in ["good", "false", "check-descendant-fds", "both-streams"] {
        let report = fixture.run(mode, Duration::from_secs(5), &AtomicBool::new(false));
        assert_eq!(report.fault, None, "{mode}: {report:?}");
        assert!(report.result.is_some());
        assert!(report.duration.is_some());
        assert_eq!(report.exit_code, Some(0));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(report.result.as_ref().unwrap()).unwrap()["assertion"],
            if mode == "false" { "failed" } else { "passed" }
        );
        if mode == "both-streams" {
            assert_eq!(report.stderr.observed_bytes, 24_000);
            assert!(report.stdout.prefix.iter().filter(|&&b| b == b'o').count() >= 24_000);
        }
        settled(&report);
    }
}

#[test]
fn preparation_is_outside_execution_budget_and_failure_has_no_start() {
    let fixture = Fixture::new();
    let report = fixture.run(
        "preparation",
        Duration::from_millis(50),
        &AtomicBool::new(false),
    );
    assert_eq!(report.fault, None, "{report:?}");
    assert!(report.preparation_failure.is_some());
    assert!(report.result.is_none());
    assert!(report.duration.is_none());
    settled(&report);
    let wall = Instant::now();
    let report = fixture.run(
        "delayed-preparation",
        Duration::from_millis(100),
        &AtomicBool::new(false),
    );
    assert_eq!(report.fault, None, "{report:?}");
    assert!(wall.elapsed() >= Duration::from_millis(160));
    assert!(report.duration.unwrap() < Duration::from_millis(100));
    settled(&report);
}

#[test]
fn protocol_rejects_wrong_identity_phases_partial_frames_and_nested_mismatch() {
    let fixture = Fixture::new();
    for mode in [
        "wrong-ready",
        "before-start",
        "empty",
        "partial-header",
        "oversized",
        "repeat",
        "wrong-test",
    ] {
        let report = fixture.run(mode, Duration::from_secs(5), &AtomicBool::new(false));
        assert!(
            matches!(report.fault, Some(Fault::Protocol(_))),
            "{mode}: {report:?}"
        );
        settled(&report);
    }
}

#[test]
fn timeout_signal_and_cleanup_failure_cannot_pass() {
    let fixture = Fixture::new();
    let report = fixture.run("hang", Duration::from_millis(50), &AtomicBool::new(false));
    assert_eq!(report.fault, Some(Fault::Timeout), "{report:?}");
    assert!(report.settlement.term_requested && report.settlement.kill_requested);
    settled(&report);
    let report = fixture.run("signal", Duration::from_secs(5), &AtomicBool::new(false));
    assert!(report.fault.is_some());
    assert_eq!(report.signal, Some(libc::SIGKILL));
    settled(&report);
    let report = fixture.run(
        "cleanup-failure",
        Duration::from_secs(5),
        &AtomicBool::new(false),
    );
    assert_eq!(report.fault, Some(Fault::Exit(Some(7))), "{report:?}");
    assert!(report.result.is_some());
    settled(&report);
}

#[test]
fn cancellation_during_preparation_execution_and_descendants_settles_owned_scope() {
    let fixture = Fixture::new();
    for mode in ["cancel-preparation", "cancel", "descendant-settlement"] {
        let cancel = AtomicBool::new(false);
        let report = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(160));
                cancel.store(true, Ordering::Release);
            });
            fixture.run(mode, Duration::from_secs(5), &cancel)
        });
        assert_eq!(report.fault, Some(Fault::Cancelled), "{mode}: {report:?}");
        settled(&report);
    }
}

#[test]
fn console_cap_accepts_exact_boundary_and_faults_first_excess_byte() {
    let fixture = Fixture::new();
    let report = fixture.run(
        "stderr-limit",
        Duration::from_secs(5),
        &AtomicBool::new(false),
    );
    assert_eq!(report.fault, None, "{report:?}");
    assert_eq!(report.stderr.prefix, vec![b'e'; OUTPUT_LIMIT]);
    assert_eq!(report.stderr.observed_bytes, OUTPUT_LIMIT as u64);
    settled(&report);
    let report = fixture.run(
        "stderr-over",
        Duration::from_secs(5),
        &AtomicBool::new(false),
    );
    assert_eq!(
        report.fault,
        Some(Fault::OutputLimit(Stream::Stderr)),
        "{report:?}"
    );
    assert_eq!(report.stderr.prefix, vec![b'e'; OUTPUT_LIMIT]);
    assert_eq!(report.stderr.observed_bytes, OUTPUT_LIMIT as u64 + 1);
    settled(&report);
    // The shared capture routine has the same exact cap for stdout and stderr.
    for count in [OUTPUT_LIMIT, OUTPUT_LIMIT + 1, OUTPUT_LIMIT * 3] {
        let bytes = vec![b'x'; count];
        let mut reader = bytes.as_slice();
        let mut kept = Capture::default();
        while !capture(&mut reader, &mut kept).unwrap() {}
        assert_eq!(kept.observed_bytes, count as u64);
        assert_eq!(kept.prefix, bytes[..OUTPUT_LIMIT]);
        assert_eq!(kept.exceeded, count > OUTPUT_LIMIT);
    }
}

#[test]
fn framing_is_fragment_safe_and_admits_length_before_allocation() {
    let (mut reader, mut writer) = pipe().unwrap();
    nonblocking(reader.as_raw_fd()).unwrap();
    let bytes = control(&identity(), "ready").unwrap();
    let mut framed = (bytes.len() as u32).to_be_bytes().to_vec();
    framed.extend_from_slice(&bytes);
    let mut decoder = Decoder::default();
    for (index, byte) in framed.iter().enumerate() {
        writer.write_all(&[*byte]).unwrap();
        let (received, eof) = decoder.read(&mut reader, None).unwrap();
        assert!(!eof);
        if index + 1 == framed.len() {
            assert_eq!(received, Some(bytes.clone()));
        } else {
            assert!(received.is_none());
        }
    }
    drop(writer);
    // A concurrently forked child can hold its close-on-exec writer until exec.
    // The nonblocking decoder reports WouldBlock until that last copy closes.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (received, eof) = decoder.read(&mut reader, None).unwrap();
        assert!(received.is_none());
        if eof {
            break;
        }
        assert!(Instant::now() < deadline, "pipe writer did not reach EOF");
        std::thread::sleep(Duration::from_millis(1));
    }
    for length in [0, STATE_LIMIT as u32 + 1, u32::MAX] {
        let (mut reader, mut writer) = pipe().unwrap();
        writer.write_all(&length.to_be_bytes()).unwrap();
        let mut decoder = Decoder::default();
        assert_eq!(
            decoder.read(&mut reader, None).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(decoder.body.capacity(), 0);
    }
}

#[test]
fn exact_frames_reject_duplicates_unknowns_and_encoded_escape_expansion() {
    let identity = identity();
    let ready = String::from_utf8(control(&identity, "ready").unwrap()).unwrap();
    assert!(ready.ends_with('\n'));
    assert!(!ready[..ready.len() - 1].contains('\n'));
    for prefix in ["\"phase\":\"ready\",", "\"extra\":true,"] {
        assert!(!check_control(
            format!("{{{prefix}{}", &ready[1..]).as_bytes(),
            &identity,
            "ready"
        ));
    }
    assert!(!check_control(ready.as_bytes(), &identity, "start"));
    let mut oversized: serde_json::Value = serde_json::from_slice(&result("passed")).unwrap();
    oversized["test"] = serde_json::json!("\u{0001}".repeat(12_000));
    let encoded = serde_json::to_vec(&oversized).unwrap();
    assert!(encoded.len() > STATE_LIMIT);
    assert!(!check_result(&encoded, &identity));
    let (_reader, mut writer) = pipe().unwrap();
    assert_eq!(
        frame_write(&mut writer, &encoded, STATE_LIMIT)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn capsule_must_be_read_only_and_timeout_is_validated_before_spawn() {
    let fixture = Fixture::new();
    let writable = OpenOptions::new()
        .read(true)
        .write(true)
        .open(fixture.root.join("capsule"))
        .unwrap();
    assert_eq!(
        run(
            command("good"),
            &writable,
            &identity(),
            DEFAULT_TIMEOUT,
            &AtomicBool::new(false),
            |_, _| Ok(())
        )
        .unwrap_err()
        .kind(),
        io::ErrorKind::InvalidData
    );
    for timeout in [Duration::ZERO, Duration::from_millis(3_600_001)] {
        assert_eq!(
            run(
                command("good"),
                &fixture.capsule,
                &identity(),
                timeout,
                &AtomicBool::new(false),
                |_, _| Ok(())
            )
            .unwrap_err()
            .kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn terminal_preparation_failure_bounds_remaining_descendant_settlement() {
    let fixture = Fixture::new();
    let began = Instant::now();
    let report = fixture.run(
        "preparation-descendant",
        DEFAULT_TIMEOUT,
        &AtomicBool::new(false),
    );
    assert_eq!(report.fault, Some(Fault::Settlement), "{report:?}");
    assert!(report.preparation_failure.is_some());
    assert!(report.duration.is_none());
    assert!(report.settlement.term_requested);
    assert!(report.settlement.leader_reaped);
    // A container init may defer reaping an orphaned, already killed descendant.
    // That uncertainty remains a settlement fault and cannot hang preparation.
    assert!(began.elapsed() < Duration::from_secs(12));
}

#[test]
fn terminal_preparation_failure_bounds_a_still_live_leader() {
    let fixture = Fixture::new();
    let began = Instant::now();
    let report = fixture.run("preparation-hang", DEFAULT_TIMEOUT, &AtomicBool::new(false));
    assert_eq!(report.fault, Some(Fault::Settlement), "{report:?}");
    assert!(report.preparation_failure.is_some());
    assert!(report.duration.is_none());
    assert!(report.settlement.term_requested && report.settlement.kill_requested);
    settled(&report);
    assert!(began.elapsed() >= REAP_LIMIT);
    assert!(began.elapsed() < Duration::from_secs(12));
}

#[path = "admission_tests.rs"]
mod admission_tests;

#[path = "post_spawn_tests.rs"]
mod post_spawn_tests;
