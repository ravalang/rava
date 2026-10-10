use super::*;
use crate::test_process::{self, ControlIdentity, FrameKind, WorkerChannels};
use std::{
    fs, io::Read, os::unix::fs::symlink, path::PathBuf, process::Command, sync::atomic::AtomicU64,
    time::Duration,
};

fn name() -> &'static OsStr {
    OsStr::new("capsule")
}
const WORKER: &str = "source_files::test_capsule::tests::worker";
const MODE: &str = "RAVA_READ_ONLY_CAPSULE_WORKER";
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture {
    root: PathBuf,
    directory: File,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-readonly-capsule-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self {
            directory: File::open(&root).unwrap(),
            root,
        }
    }
    fn publish(&self, bytes: &[u8]) -> ReadOnlyCapsule {
        ReadOnlyCapsule::publish(
            &self.directory,
            name(),
            bytes,
            &AtomicBool::new(false),
            MAXIMUM,
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if self.root.exists() {
            fs::remove_dir_all(&self.root).unwrap();
        }
    }
}
fn control() -> ControlIdentity {
    ControlIdentity {
        prepared_digest: "a".repeat(64),
        export_digest: "b".repeat(64),
    }
}
#[test]
fn worker() {
    if std::env::var_os(MODE).is_none() {
        return;
    }
    let mut channels = WorkerChannels::inherit().unwrap();
    let mut bytes = Vec::new();
    channels.capsule.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"capsule inherited from its anonymous descriptor\n");
    assert_eq!(channels.capsule.metadata().unwrap().nlink(), 0);
    assert!(channels.ready_and_wait_start(&control()).unwrap());
    channels
        .result(
            &control(),
            &serde_json::to_vec(&serde_json::json!({
                "schema":"rava.test-result", "version":1,
                "export_digest":control().export_digest, "test":"capsule-file",
                "assertion":"passed", "diagnostics":[],
            }))
            .unwrap(),
        )
        .unwrap();
}
#[test]
fn exact_bytes_offset_and_read_only_mode_survive_anonymous_publication() {
    let fixture = Fixture::new();
    for bytes in [
        Vec::new(),
        b"{\"escaped\":\"\\n\\u0041\"}\n\0\xff".to_vec(),
        (0..READ_BYTES * 3 + 17).map(|i| (i % 251) as u8).collect(),
    ] {
        let mut capsule = fixture.publish(&bytes);
        assert!(!fixture.root.join(name()).exists());
        assert_eq!(capsule.file().metadata().unwrap().nlink(), 0);
        assert_eq!(capsule.file().metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            unsafe { libc::fcntl(capsule.file().as_raw_fd(), libc::F_GETFL) } & libc::O_ACCMODE,
            libc::O_RDONLY
        );
        assert_eq!(
            unsafe { libc::fcntl(capsule.file().as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
            libc::FD_CLOEXEC
        );
        assert_eq!(
            unsafe { libc::lseek(capsule.file().as_raw_fd(), 0, libc::SEEK_CUR) },
            0
        );
        assert_eq!(
            capsule.file().write_at(b"x", 0).unwrap_err().raw_os_error(),
            Some(libc::EBADF)
        );
        let mut actual = Vec::new();
        capsule.file.read_to_end(&mut actual).unwrap();
        assert_eq!(actual, bytes);
        assert_eq!(capsule.metadata_bytes(), size_of::<ReadOnlyCapsule>());
        assert_eq!(
            capsule.peak_metadata_bytes(),
            capsule.metadata_bytes() + SCRATCH
        );
    }
}
#[test]
fn descriptor_passes_real_supervision_after_directory_removal() {
    let fixture = Fixture::new();
    let capsule = fixture.publish(b"capsule inherited from its anonymous descriptor\n");
    fs::remove_dir(&fixture.root).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", WORKER, "--nocapture", "--test-threads=1"])
        .env(MODE, "1");
    let result = test_process::run_admitted(
        command,
        capsule.file(),
        &control(),
        Duration::from_secs(5),
        &AtomicBool::new(false),
        MAXIMUM - capsule.metadata_bytes(),
        |kind, bytes, _| {
            assert_eq!(kind, FrameKind::Result);
            let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            assert_eq!(value["test"], "capsule-file");
            Ok(())
        },
    )
    .unwrap();
    assert!(result.metadata_limit().is_none());
    assert!(result.process().fault.is_none(), "{result:?}");
    assert_eq!(result.process().exit_code, Some(0));
    assert!(result.process().settlement.leader_reaped && result.process().settlement.group_absent);
}
#[test]
fn existing_regular_symlink_directory_and_fifo_remain_unchanged() {
    for kind in 0..4 {
        let fixture = Fixture::new();
        let path = fixture.root.join(name());
        match kind {
            0 => fs::write(&path, b"existing").unwrap(),
            1 => symlink("target", &path).unwrap(),
            2 => fs::create_dir(&path).unwrap(),
            3 => {
                assert_eq!(
                    unsafe {
                        libc::mkfifoat(fixture.directory.as_raw_fd(), c"capsule".as_ptr(), 0o600)
                    },
                    0
                );
            }
            _ => unreachable!(),
        }
        let before = fs::symlink_metadata(&path).unwrap();
        let error = ReadOnlyCapsule::publish(
            &fixture.directory,
            name(),
            b"replacement",
            &AtomicBool::new(false),
            MAXIMUM,
        )
        .err()
        .unwrap();
        assert!(matches!(error.failure, Failure::Io(_)));
        assert!(!error.partial_retained);
        let after = fs::symlink_metadata(&path).unwrap();
        assert_eq!(identity(&before), identity(&after));
        assert_eq!(revision(&before), revision(&after));
        if kind == 0 {
            assert_eq!(fs::read(&path).unwrap(), b"existing");
        }
        if kind == 1 {
            assert_eq!(fs::read_link(&path).unwrap(), PathBuf::from("target"));
        }
    }
}
#[test]
fn malformed_components_and_non_directory_fail_before_creating_a_file() {
    let fixture = Fixture::new();
    for name in [
        b"".as_slice(),
        b".",
        b"..",
        b"nested/capsule",
        b"bad\0name",
        &vec![b'x'; NAME_BYTES],
    ] {
        let error = ReadOnlyCapsule::publish(
            &fixture.directory,
            OsStr::from_bytes(name),
            b"bytes",
            &AtomicBool::new(false),
            MAXIMUM,
        )
        .err()
        .unwrap();
        assert!(matches!(error.failure, Failure::Invalid(_)));
        assert!(!error.partial_retained);
    }
    fs::write(fixture.root.join("file"), b"file").unwrap();
    let file = File::open(fixture.root.join("file")).unwrap();
    let error = ReadOnlyCapsule::publish(&file, name(), b"bytes", &AtomicBool::new(false), MAXIMUM)
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Invalid(_)));
    assert!(!fixture.root.join(name()).exists());
}
#[test]
fn write_reopen_and_cancellation_failures_remove_owned_partials() {
    for failure in 0..3 {
        let fixture = Fixture::new();
        let cancel = AtomicBool::new(false);
        let error = ReadOnlyCapsule::publish_inner(
            &fixture.directory,
            name(),
            b"capsule",
            &cancel,
            MAXIMUM,
            |event, _, _, _| {
                if failure == 0 && event == Event::Created {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                if failure == 1 && event == Event::Written {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                if failure == 2 && event == Event::Created {
                    cancel.store(true, Ordering::Release);
                }
                Ok(())
            },
        )
        .err()
        .unwrap();
        match failure {
            0 | 1 => assert!(matches!(error.failure, Failure::Io(_))),
            _ => assert!(matches!(error.failure, Failure::Cancelled)),
        }
        assert!(!error.partial_retained);
        assert!(!fixture.root.join(name()).exists());
    }
}
#[test]
fn same_length_mutation_before_and_after_readback_is_rejected() {
    for event_to_mutate in [Event::Written, Event::Readback] {
        let fixture = Fixture::new();
        let error = ReadOnlyCapsule::publish_inner(
            &fixture.directory,
            name(),
            b"original",
            &AtomicBool::new(false),
            MAXIMUM,
            |event, _, _, writer| {
                if event == event_to_mutate {
                    writer.write_all_at(b"modified", 0)?;
                }
                Ok(())
            },
        )
        .err()
        .unwrap();
        assert!(matches!(error.failure, Failure::Changed));
        assert!(!error.partial_retained);
        assert!(!fixture.root.join(name()).exists());
    }
}
#[test]
fn substituted_name_is_preserved_and_the_owned_renamed_partial_is_reported() {
    let fixture = Fixture::new();
    let error = ReadOnlyCapsule::publish_inner(
        &fixture.directory,
        name(),
        b"original",
        &AtomicBool::new(false),
        MAXIMUM,
        |event, _, _, _| {
            if event == Event::Written {
                fs::rename(
                    fixture.root.join(name()),
                    fixture.root.join("owned-partial"),
                )?;
                fs::write(fixture.root.join(name()), b"replacement")?;
                fs::set_permissions(fixture.root.join(name()), fs::Permissions::from_mode(0o600))?;
            }
            Ok(())
        },
    )
    .err()
    .unwrap();
    assert!(matches!(error.failure, Failure::Changed));
    assert!(error.partial_retained);
    assert_eq!(fs::read(fixture.root.join(name())).unwrap(), b"replacement");
    assert_eq!(
        fs::read(fixture.root.join("owned-partial")).unwrap(),
        b"original"
    );
}
#[test]
fn directory_rename_and_replacement_keep_publication_in_the_pinned_owner() {
    let fixture = Fixture::new();
    let selected = fixture.root.join("selected");
    let moved = fixture.root.join("moved");
    fs::create_dir(&selected).unwrap();
    let pinned = File::open(&selected).unwrap();
    let capsule = ReadOnlyCapsule::publish_inner(
        &pinned,
        name(),
        b"original",
        &AtomicBool::new(false),
        MAXIMUM,
        |event, _, _, _| {
            if event == Event::Created {
                fs::rename(&selected, &moved)?;
                fs::create_dir(&selected)?;
                fs::write(selected.join(name()), b"replacement")?;
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fs::read(selected.join(name())).unwrap(), b"replacement");
    assert!(!moved.join(name()).exists());
    let mut actual = [0; 8];
    capsule.file().read_exact_at(&mut actual, 0).unwrap();
    assert_eq!(&actual, b"original");
}
#[test]
fn exact_workspace_short_allowance_and_pre_cancel_have_precise_boundaries() {
    let fixture = Fixture::new();
    let baseline = fixture.publish(b"bytes");
    let peak = baseline.peak_metadata_bytes();
    let header = baseline.metadata_bytes();
    drop(baseline);
    let external = MAXIMUM - peak;
    assert!(external > 0);
    let exact = ReadOnlyCapsule::publish(
        &fixture.directory,
        name(),
        b"bytes",
        &AtomicBool::new(false),
        MAXIMUM - external,
    )
    .unwrap();
    assert_eq!(exact.peak_metadata_bytes(), peak);
    drop(exact);
    let short = ReadOnlyCapsule::publish(
        &fixture.directory,
        name(),
        b"bytes",
        &AtomicBool::new(false),
        MAXIMUM - external - 1,
    )
    .err()
    .unwrap();
    assert!(
        matches!(short.failure, Failure::Limit { maximum, observed } if maximum == peak - 1 && observed == peak)
    );
    assert!(!fixture.root.join(name()).exists());
    let cancelled = ReadOnlyCapsule::publish(
        &fixture.directory,
        name(),
        b"bytes",
        &AtomicBool::new(true),
        header,
    )
    .err()
    .unwrap();
    assert!(matches!(cancelled.failure, Failure::Cancelled));
    let short = ReadOnlyCapsule::publish(
        &fixture.directory,
        name(),
        b"bytes",
        &AtomicBool::new(true),
        header - 1,
    )
    .err()
    .unwrap();
    assert!(
        matches!(short.failure, Failure::Limit { maximum, observed } if maximum == header - 1 && observed == header)
    );
    assert!(!fixture.root.join(name()).exists());
}
