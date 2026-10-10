use super::*;
use crate::test_process::{FrameKind, WorkerChannels};
use std::{
    fs,
    os::unix::fs::symlink,
    sync::atomic::{AtomicU64, Ordering},
};
const MAXIMUM: usize = MAX_CONFIGURATION_BYTES;
const MODE: &str = "RAVA_LAUNCH_FIXTURE";
const WORKER: &str = "test_process::launch::tests::worker";
const BYTE_NAME: &[u8] = b"RAVA_\xff";
const BYTE_VALUE: &[u8] = b"private\xfe=value";
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    capsule: File,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-launch-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("selected")).unwrap();
        fs::write(root.join("selected/original"), b"fixture").unwrap();
        fs::write(root.join("capsule"), b"fixture-capsule").unwrap();
        Self {
            capsule: File::open(root.join("capsule")).unwrap(),
            root,
        }
    }
    fn context(&self) -> LaunchContext {
        let metadata = fs::metadata(self.root.join("selected")).unwrap();
        let device = metadata.dev().to_string();
        let inode = metadata.ino().to_string();
        LaunchContext::from_values(
            &[
                (OsStr::new(MODE), OsStr::new("check")),
                (OsStr::new("EMPTY"), OsStr::new("")),
                (OsStr::new("EXPECTED_DEVICE"), OsStr::new(&device)),
                (OsStr::new("EXPECTED_INODE"), OsStr::new(&inode)),
                (OsStr::from_bytes(BYTE_NAME), OsStr::from_bytes(BYTE_VALUE)),
            ],
            &self.root.join("selected"),
            MAXIMUM,
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}
fn control_identity() -> ControlIdentity {
    ControlIdentity {
        prepared_digest: "a".repeat(64),
        export_digest: "b".repeat(64),
    }
}
fn execute(context: &LaunchContext, capsule: &File) -> WorkerReport {
    let path = std::env::current_exe().unwrap();
    let command = context
        .command(
            &path,
            &[
                OsStr::new("--exact"),
                OsStr::new(WORKER),
                OsStr::new("--nocapture"),
                OsStr::new("--test-threads=1"),
            ],
            MAXIMUM - context.metadata_bytes(),
        )
        .unwrap();
    let remaining = MAXIMUM - context.metadata_bytes() - command.metadata_bytes();
    command
        .run(
            capsule,
            &control_identity(),
            Duration::from_secs(10),
            &AtomicBool::new(false),
            remaining,
            |kind, bytes, _| {
                if kind != FrameKind::Result {
                    return Err(WorkerValidationError::Invalid(
                        "unexpected fixture preparation",
                    ));
                }
                let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                if value["test"] != "launch-fixture" || value["assertion"] != "passed" {
                    return Err(WorkerValidationError::Invalid("fixture identity differs"));
                }
                Ok(())
            },
        )
        .unwrap()
}
fn settled(report: &WorkerReport) {
    assert!(report.spawned());
    assert!(report.metadata_limit().is_none(), "{report:?}");
    assert!(report.process().settlement.leader_reaped, "{report:?}");
    assert!(report.process().settlement.group_absent, "{report:?}");
    assert_eq!(report.process().exit_code, Some(0), "{report:?}");
    assert_eq!(report.process().fault, None, "{report:?}");
}
// This fixture uses only the captured values supplied by its parent. Raw startup
// capture is exercised by the separate first-in-main example, outside libtest.
#[test]
fn worker() {
    if std::env::var_os(MODE).as_deref() != Some(OsStr::new("check")) {
        return;
    }
    assert_eq!(std::env::var_os("EMPTY").unwrap(), OsStr::new(""));
    assert_eq!(
        std::env::var_os(OsStr::from_bytes(BYTE_NAME))
            .unwrap()
            .as_bytes(),
        BYTE_VALUE
    );
    assert!(std::env::var_os("HOME").is_none());
    assert_eq!(fs::read("original").unwrap(), b"fixture");
    let cwd = fs::metadata(".").unwrap();
    assert_eq!(
        cwd.dev().to_string(),
        std::env::var("EXPECTED_DEVICE").unwrap()
    );
    assert_eq!(
        cwd.ino().to_string(),
        std::env::var("EXPECTED_INODE").unwrap()
    );
    let mut channels = WorkerChannels::inherit().unwrap();
    assert!(channels.ready_and_wait_start(&control_identity()).unwrap());
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema":"rava.test-result", "version":1, "export_digest":control_identity().export_digest,
        "test":"launch-fixture", "assertion":"passed", "diagnostics":[],
    }))
    .unwrap();
    channels.result(&control_identity(), &bytes).unwrap();
    std::process::exit(0);
}
#[test]
fn byte_preserving_context_and_cleared_worker_share_one_snapshot() {
    let fixture = Fixture::new();
    let context = fixture.context();
    assert_eq!(context.environment.len(), 5);
    assert!(
        context
            .environment
            .windows(2)
            .all(|rows| rows[0].name < rows[1].name)
    );
    assert_eq!(
        context.metadata_bytes(),
        size_of::<LaunchContext>()
            + context.environment.capacity() * size_of::<Environment>()
            + context._path.capacity()
            + context
                .environment
                .iter()
                .map(|row| row.name.capacity() + row.value.capacity())
                .sum::<usize>()
    );
    assert!(!format!("{context:?}").contains("private"));
    for _ in 0..2 {
        settled(&execute(&context, &fixture.capsule));
    }
    let empty = LaunchContext::from_values(&[], &fixture.root, MAXIMUM).unwrap();
    assert!(empty.environment.is_empty());
}
#[test]
fn malformed_duplicate_and_nul_values_refuse_before_command() {
    let fixture = Fixture::new();
    for entries in [
        vec![(OsStr::new(""), OsStr::new("value"))],
        vec![(OsStr::new("a=b"), OsStr::new("value"))],
        vec![(OsStr::new("a\0"), OsStr::new("value"))],
        vec![(OsStr::new("a"), OsStr::new("value\0"))],
        vec![
            (OsStr::new("a"), OsStr::new("first")),
            (OsStr::new("a"), OsStr::new("second")),
        ],
    ] {
        assert!(matches!(
            LaunchContext::from_values(&entries, &fixture.root, MAXIMUM),
            Err(LaunchError::Invalid(_))
        ));
    }
    assert!(LaunchContext::from_values(&[], &fixture.root.join("missing"), MAXIMUM).is_err());
    assert!(LaunchContext::from_values(&[], &fixture.root.join("capsule"), MAXIMUM).is_err());
    let context = fixture.context();
    assert!(
        context
            .command(Path::new("relative"), &[], MAXIMUM)
            .is_err()
    );
    assert!(
        context
            .command(Path::new("/bin/echo"), &[OsStr::new("a\0b")], MAXIMUM)
            .is_err()
    );
    assert!(
        context
            .command(Path::new("/bin/ec\0ho"), &[], MAXIMUM)
            .is_err()
    );
}
#[test]
fn directory_alias_retarget_and_rename_keep_the_opened_directory() {
    let fixture = Fixture::new();
    let alias = fixture.root.join("alias");
    symlink("selected", &alias).unwrap();
    let base = fixture.context();
    let rows = base
        .environment
        .iter()
        .map(|row| (row.name.as_os_str(), row.value.as_os_str()))
        .collect::<Vec<_>>();
    let context = LaunchContext::from_values(&rows, &alias, MAXIMUM).unwrap();
    fs::create_dir(fixture.root.join("other")).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink("other", &alias).unwrap();
    settled(&execute(&context, &fixture.capsule));
    let before = identity(&context.directory.metadata().unwrap());
    fs::rename(fixture.root.join("selected"), fixture.root.join("renamed")).unwrap();
    fs::create_dir(fixture.root.join("selected")).unwrap();
    assert_eq!(identity(&context.directory.metadata().unwrap()), before);
    assert_ne!(
        identity(&fs::metadata(fixture.root.join("selected")).unwrap()),
        before
    );
    settled(&execute(&context, &fixture.capsule));
}
#[test]
fn context_and_command_exact_allowances_are_measured_before_allocation() {
    let fixture = Fixture::new();
    let entries = [(OsStr::new("SECRET"), OsStr::from_bytes(b"\xffprivate\xfe"))];
    let context = LaunchContext::from_values(&entries, &fixture.root, MAXIMUM - 4096).unwrap();
    let exact = context.peak_metadata_bytes();
    let baseline = MAXIMUM - exact;
    let exact_context =
        LaunchContext::from_values(&entries, &fixture.root, MAXIMUM - baseline).unwrap();
    assert_eq!(exact_context.metadata_bytes(), context.metadata_bytes());
    assert!(matches!(
        LaunchContext::from_values(&entries, &fixture.root, MAXIMUM - baseline - 1),
        Err(LaunchError::Limit(_))
    ));
    let executable = Path::new("/bin/sh");
    let marker = fixture.root.join("unspawned");
    let args = [
        OsStr::new("-c"),
        OsStr::new("printf started > \"$1\""),
        OsStr::new("marker"),
        marker.as_os_str(),
    ];
    let command = context
        .command(executable, &args, MAXIMUM - context.metadata_bytes())
        .unwrap();
    let exact = command.metadata_bytes();
    assert!(context.command(executable, &args, exact).is_ok());
    assert!(matches!(
        context.command(executable, &args, exact - 1),
        Err(LaunchError::Limit(_))
    ));
    assert!(!marker.exists());
    assert!(!format!("{command:?}").contains("private"));
}
#[test]
fn raw_scanner_bounds_and_static_errors_use_only_explicit_fixture_storage() {
    use std::ffi::CString;
    let first = CString::new(b"A=\xff=private".as_slice()).unwrap();
    let malformed = CString::new("missing").unwrap();
    let rows = [first.as_ptr(), malformed.as_ptr(), std::ptr::null()];
    let mut scan = RawEnvironment {
        entries: rows.as_ptr(),
        index: 0,
        scanned: 0,
        maximum: MAXIMUM,
        finished: false,
        _borrow: PhantomData,
    };
    assert_eq!(
        scan.next().unwrap().unwrap(),
        (b"A".as_slice(), b"\xff=private".as_slice())
    );
    assert!(matches!(scan.next().unwrap(), Err(LaunchError::Invalid(_))));
    assert!(scan.next().is_none());
    let mut scan = RawEnvironment {
        entries: rows.as_ptr(),
        index: 0,
        scanned: 0,
        maximum: 10,
        finished: false,
        _borrow: PhantomData,
    };
    assert!(matches!(scan.next().unwrap(), Err(LaunchError::Limit(_))));
    assert!(scan.next().is_none());
}

#[test]
fn borrowed_byte_and_entry_bounds_precede_content_scans() {
    let fixture = Fixture::new();
    let oversized = vec![0u8; 8192];
    assert!(matches!(
        LaunchContext::from_values(
            &[(OsStr::new("A"), OsStr::from_bytes(&oversized))],
            &fixture.root,
            4096,
        ),
        Err(LaunchError::Limit(_))
    ));
    let context = fixture.context();
    assert!(matches!(
        context.command(
            Path::new("relative"),
            &[OsStr::from_bytes(&oversized)],
            20_000
        ),
        Err(LaunchError::Limit(_))
    ));
    let arguments = vec![OsStr::new(""); 8192];
    assert!(matches!(
        context.command(Path::new("relative"), &arguments, 4096),
        Err(LaunchError::Limit(_))
    ));
}
