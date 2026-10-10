//! Isolated startup-capture qualification; run with --self-test.
#![allow(unsafe_code)]
use rava_host::test_process::{
    ControlIdentity, FrameKind, WorkerChannels, WorkerValidationError,
    launch::{LaunchContext, LaunchError},
};
use rava_source::configuration::MAX_CONFIGURATION_BYTES as MAXIMUM;
use std::{
    ffi::{CString, OsStr},
    fs::{self, File},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Command, ExitCode},
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn main() -> ExitCode {
    // This executable has started no threads or foreign libraries which mutate
    // the environment. Capture precedes argument handling and the test harness.
    let captured = unsafe { LaunchContext::capture_at_startup(MAXIMUM) };
    let mode = std::env::args_os().nth(1);
    if mode.as_deref() == Some(OsStr::new("--capture-only")) {
        return match captured {
            Ok(_) => ExitCode::SUCCESS,
            Err(LaunchError::Invalid(_)) => ExitCode::from(2),
            Err(_) => ExitCode::from(3),
        };
    }
    captured.expect("startup fixture context");
    if mode.as_deref() == Some(OsStr::new("--worker")) {
        worker();
        return ExitCode::SUCCESS;
    }
    assert_eq!(mode.as_deref(), Some(OsStr::new("--self-test")));
    self_test();
    println!("launch startup: 8 cases passed");
    ExitCode::SUCCESS
}
struct RawCommand {
    program: CString,
    _arguments: Vec<CString>,
    argv: Vec<*const libc::c_char>,
    _environment: Vec<CString>,
    envp: Vec<*const libc::c_char>,
}
// The pointer arrays reference immutable CString buffers owned by this same
// test-only value; moving it preserves those buffers and concurrent reads.
unsafe impl Send for RawCommand {}
unsafe impl Sync for RawCommand {}
impl RawCommand {
    fn new(path: &Path, environment: &[&[u8]]) -> Self {
        let program = CString::new(path.as_os_str().as_bytes()).unwrap();
        let arguments = vec![program.clone(), CString::new("--capture-only").unwrap()];
        let mut argv = arguments
            .iter()
            .map(|word| word.as_ptr())
            .collect::<Vec<_>>();
        argv.push(std::ptr::null());
        let environment = environment
            .iter()
            .map(|word| CString::new(*word).unwrap())
            .collect::<Vec<_>>();
        let mut envp = environment
            .iter()
            .map(|word| word.as_ptr())
            .collect::<Vec<_>>();
        envp.push(std::ptr::null());
        Self {
            program,
            _arguments: arguments,
            argv,
            _environment: environment,
            envp,
        }
    }
    unsafe fn exec(&self) -> io::Error {
        // All arrays are terminated and every referenced buffer remains owned.
        unsafe {
            libc::execve(
                self.program.as_ptr(),
                self.argv.as_ptr(),
                self.envp.as_ptr(),
            );
        }
        io::Error::last_os_error()
    }
}
fn control_identity() -> ControlIdentity {
    ControlIdentity {
        prepared_digest: "a".repeat(64),
        export_digest: "b".repeat(64),
    }
}
fn worker() {
    assert_eq!(
        std::env::var_os(OsStr::from_bytes(b"RAVA_\xff"))
            .unwrap()
            .as_bytes(),
        b"value\xfe=kept"
    );
    assert_eq!(std::env::var_os("EMPTY").unwrap(), "");
    assert!(std::env::var_os("HOME").is_none());
    assert_eq!(fs::read("original").unwrap(), b"fixture");
    let mut channels = WorkerChannels::inherit().unwrap();
    assert!(channels.ready_and_wait_start(&control_identity()).unwrap());
    let result = serde_json::to_vec(&serde_json::json!({
        "schema":"rava.test-result", "version":1, "export_digest":control_identity().export_digest,
        "test":"launch-capture", "assertion":"passed", "diagnostics":[],
    }))
    .unwrap();
    channels.result(&control_identity(), &result).unwrap();
}
fn self_test() {
    let executable = std::env::current_exe().unwrap();
    for (environment, expected) in [
        (vec![], 0),
        (vec![b"A=value".as_slice(), b"EMPTY=".as_slice()], 0),
        (vec![b"RAVA_\xff=value\xfe=kept".as_slice()], 0),
        (vec![b"A=first".as_slice(), b"A=second".as_slice()], 2),
        (vec![b"MALFORMED".as_slice()], 2),
        (vec![b"=empty-name".as_slice()], 2),
        (vec![b"".as_slice()], 2),
    ] {
        let raw = RawCommand::new(&executable, &environment);
        let mut command = Command::new(&executable);
        // execve uses only the prebuilt fixture arrays after fork, with no
        // allocation or environment mutation in the child callback.
        unsafe {
            command.pre_exec(move || Err(raw.exec()));
        }
        assert_eq!(command.status().unwrap().code(), Some(expected));
    }
    let original_cwd = std::env::current_dir().unwrap();
    let root = std::env::temp_dir().join(format!(
        "rava-launch-startup-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let selected = root.join("selected");
    fs::create_dir(&selected).unwrap();
    fs::write(selected.join("original"), b"fixture").unwrap();
    fs::write(root.join("capsule"), b"fixture").unwrap();
    let capsule = File::open(root.join("capsule")).unwrap();
    let context = LaunchContext::from_values(
        &[
            (
                OsStr::from_bytes(b"RAVA_\xff"),
                OsStr::from_bytes(b"value\xfe=kept"),
            ),
            (OsStr::new("EMPTY"), OsStr::new("")),
        ],
        &selected,
        MAXIMUM,
    )
    .unwrap();
    // This standalone helper has no other threads. Child cwd comes from the
    // retained descriptor even after the parent moves and replaces its pathname.
    std::env::set_current_dir(&root).unwrap();
    fs::rename(&selected, root.join("renamed")).unwrap();
    fs::create_dir(&selected).unwrap();
    let command = context
        .command(
            &executable,
            &[OsStr::new("--worker")],
            MAXIMUM - context.metadata_bytes(),
        )
        .unwrap();
    let remaining = MAXIMUM - context.metadata_bytes() - command.metadata_bytes();
    let report = command
        .run(
            &capsule,
            &control_identity(),
            Duration::from_secs(10),
            &AtomicBool::new(false),
            remaining,
            |kind, bytes, _| {
                let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                if kind != FrameKind::Result || value["test"] != "launch-capture" {
                    return Err(WorkerValidationError::Invalid("fixture terminal differs"));
                }
                Ok(())
            },
        )
        .unwrap();
    assert!(report.metadata_limit().is_none());
    assert_eq!(report.process().fault, None, "{report:?}");
    assert_eq!(report.process().exit_code, Some(0));
    assert!(report.process().settlement.leader_reaped && report.process().settlement.group_absent);
    std::env::set_current_dir(original_cwd).unwrap();
    drop(context);
    drop(capsule);
    fs::remove_dir_all(root).unwrap();
}
