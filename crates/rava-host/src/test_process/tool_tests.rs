use super::*;
use std::{
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    sync::atomic::AtomicU64,
};

const MODE: &str = "RAVA_HOST_PREPARATION_TOOL_FIXTURE";
const ROOT: &str = "RAVA_HOST_PREPARATION_TOOL_ROOT";
const WORKER: &str = "test_process::unix::tool::tests::worker";
static NEXT: AtomicU64 = AtomicU64::new(0);
static TERMINATED: AtomicBool = AtomicBool::new(false);

extern "C" fn terminate(_: libc::c_int) {
    TERMINATED.store(true, Ordering::Release);
}

pub(super) struct Fixture(PathBuf);
impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-preparation-tool-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    pub(super) fn command(&self, mode: &str) -> Command {
        command(&self.0, mode)
    }
    pub(super) fn marker(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn command(root: &Path, mode: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", WORKER, "--nocapture", "--test-threads=1"])
        .env(MODE, mode)
        .env(ROOT, root);
    command
}
fn marker(path: &Path, contents: &str) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap();
    file.write_all(contents.as_bytes()).unwrap();
}
pub(super) fn wait_for(path: &Path) -> bool {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}
pub(super) fn settled(report: &ToolReport) {
    assert!(report.spawned, "{report:?}");
    assert!(report.settlement.leader_reaped, "{report:?}");
    assert!(report.settlement.group_absent, "{report:?}");
}

// The entry exits directly, so the subprocess test harness cannot append output
// or perform a second owner cleanup after the fixture's terminal condition.
#[test]
fn worker() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
    match mode.as_str() {
        "output" => {
            std::io::stdout().write_all(b"discarded stdout").unwrap();
            std::io::stderr().write_all(&vec![b'x'; 160_000]).unwrap();
            std::process::exit(7);
        }
        "delayed" => {
            std::thread::sleep(Duration::from_millis(80));
            std::io::stderr().write_all(b"prepared").unwrap();
            std::process::exit(0);
        }
        "descendant" => {
            // Install before publishing readiness; cancellation must exercise
            // the owner's TERM/grace/KILL path rather than a startup race.
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
            }
            marker(&root.join("descendant"), &std::process::id().to_string());
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(19);
        }
        "active" | "exit-with-descendant" => {
            unsafe {
                libc::signal(libc::SIGTERM, terminate as *const () as usize);
            }
            let mut child = command(&root, "descendant").spawn().unwrap();
            assert!(wait_for(&root.join("descendant")));
            assert_eq!(
                unsafe { libc::getpgid(child.id() as libc::pid_t) },
                std::process::id() as libc::pid_t
            );
            marker(&root.join("ready"), &std::process::id().to_string());
            if mode == "exit-with-descendant" {
                std::process::exit(0);
            }
            while !TERMINATED.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            // Reap this direct child before our supervisor's final KILL. This
            // exercises the entire owned group without depending on PID 1 to
            // reap an orphan during the cancellation test.
            child.kill().unwrap();
            child.wait().unwrap();
            marker(&root.join("descendant-reaped"), "settled");
            std::thread::sleep(Duration::from_secs(30));
            std::process::exit(23);
        }
        _ => panic!("unknown tool fixture"),
    }
}

#[test]
fn pre_cancelled_tool_never_spawns() {
    let report = run(
        Command::new("/rava/no-such-preparation-tool"),
        &AtomicBool::new(true),
        1024,
    )
    .unwrap();
    assert!(report.cancelled);
    assert!(!report.spawned);
    assert!(report.exit_code.is_none());
    assert!(report.stderr.prefix.is_empty());
    assert!(report.settlement.group_absent);
    assert!(!report.settlement.term_requested);
}

#[test]
fn stderr_retains_exact_prefix_and_drains_beyond_limit() {
    let fixture = Fixture::new();
    for limit in [0, 16_384, 160_000] {
        let report = run(fixture.command("output"), &AtomicBool::new(false), limit).unwrap();
        settled(&report);
        assert_eq!(report.exit_code, Some(7));
        assert_eq!(report.signal, None);
        assert_eq!(report.stderr.prefix, vec![b'x'; limit]);
        assert_eq!(report.stderr.observed_bytes, 160_000);
        assert_eq!(report.stderr.exceeded, limit < 160_000);
        assert!(!report.cancelled);
        assert!(report.fault.is_none(), "{report:?}");
    }
}

#[test]
fn preparation_has_no_execution_deadline() {
    let fixture = Fixture::new();
    let report = run(fixture.command("delayed"), &AtomicBool::new(false), 100).unwrap();
    settled(&report);
    assert_eq!(report.exit_code, Some(0));
    assert_eq!(report.stderr.prefix, b"prepared");
    assert!(report.fault.is_none());
}

#[test]
fn active_cancellation_settles_tool_and_descendant() {
    let fixture = Fixture::new();
    let cancellation = AtomicBool::new(false);
    let (report, ready) = std::thread::scope(|scope| {
        let request = scope.spawn(|| {
            let ready = wait_for(&fixture.marker("ready"));
            // The fixture watchdog also requests ordinary owned cancellation
            // when readiness failed, so a failed test cannot leave the tool.
            cancellation.store(true, Ordering::Release);
            ready
        });
        let report = run(fixture.command("active"), &cancellation, 1024).unwrap();
        (report, request.join().unwrap())
    });
    assert!(ready);
    settled(&report);
    assert!(report.cancelled);
    assert!(report.settlement.term_requested);
    assert!(report.settlement.kill_requested);
    assert_eq!(report.signal, Some(libc::SIGKILL));
    assert!(report.fault.is_none(), "{report:?}");
    assert!(fixture.marker("descendant-reaped").exists());
    let pid: u32 = fs::read_to_string(fixture.marker("ready"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(!group(pid, 0).unwrap());
}

#[test]
fn leader_exit_with_remaining_descendant_is_settled_and_rejected() {
    let fixture = Fixture::new();
    let report = run(
        fixture.command("exit-with-descendant"),
        &AtomicBool::new(false),
        1024,
    )
    .unwrap();
    settled(&report);
    assert_eq!(report.exit_code, Some(0));
    assert_eq!(report.fault, Some(Fault::Settlement));
    assert!(report.settlement.term_requested);
    assert!(report.settlement.kill_requested);
    assert!(!report.cancelled);
}
