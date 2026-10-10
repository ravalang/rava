//! Host-instance isolation and operation-state tests using independent expected bytes.
use rava_host::{
    Fault, Grant, Host, Kind, Persistence, ReadIssue, Request, WriteIssue, WriteState, hash,
};

fn grant(host: &mut Host, kind: Kind, maximum: usize, persistence: Persistence) -> Grant {
    host.grant(Request {
        file_policy: None,
        provider: None,
        name: format!("review-{kind:?}"),
        kind,
        root: None,
        maximum,
        persistence,
    })
    .unwrap()
}

#[test]
fn grants_are_bound_to_one_host_and_resource_kind() {
    let mut left = Host::memory();
    let mut right = Host::memory();
    for kind in [Kind::FileRead, Kind::FileWrite, Kind::State, Kind::Clock] {
        let a = grant(&mut left, kind, 16, Persistence::Written);
        let b = grant(&mut right, kind, 16, Persistence::Written);
        assert!(left.validate(a, kind).is_ok());
        assert!(right.validate(b, kind).is_ok());
        assert!(left.validate(b, kind).is_err());
        assert!(right.validate(a, kind).is_err());
        for other in [Kind::FileRead, Kind::FileWrite, Kind::State, Kind::Clock] {
            if other != kind {
                assert!(left.validate(a, other).is_err());
            }
        }
    }
}

#[test]
fn foreign_host_release_does_not_expand_a_state_grant() {
    let mut left = Host::memory();
    let mut right = Host::memory();
    let a = grant(&mut left, Kind::State, 1, Persistence::Written);
    let b = grant(&mut right, Kind::State, 1, Persistence::Written);
    left.new_cell(a).unwrap();
    assert!(left.new_cell(a).is_err());
    left.release_cell(b);
    assert!(
        left.new_cell(a).is_err(),
        "foreign grant released an unrelated host's live cell"
    );
    left.release_cell(a);
    left.new_cell(a).unwrap();
}

#[test]
fn revoked_grants_fail_every_resource_operation() {
    let mut host = Host::memory();
    let read = grant(&mut host, Kind::FileRead, 16, Persistence::Written);
    host.seed(read, "file", b"secret".to_vec()).unwrap();
    host.revoke(read).unwrap();
    assert_eq!(host.read(read, "file"), Err(ReadIssue::Denied));
    let write = grant(&mut host, Kind::FileWrite, 16, Persistence::Written);
    host.revoke(write).unwrap();
    assert_eq!(
        host.save(write, "file", b"data", None),
        Err(WriteIssue::Denied)
    );
    let state = grant(&mut host, Kind::State, 16, Persistence::Written);
    host.revoke(state).unwrap();
    assert!(host.new_cell(state).is_err());
    let clock = grant(&mut host, Kind::Clock, 1, Persistence::Written);
    host.set_clock(Some(42)).unwrap();
    host.revoke(clock).unwrap();
    assert!(host.now(clock).is_err());
}

#[test]
fn read_interruptions_preserve_the_exact_partial_bytes() {
    let mut host = Host::memory();
    let read = grant(&mut host, Kind::FileRead, 64, Persistence::Written);
    let bytes = b"abc\0\xffdef".to_vec();
    host.seed(read, "file", bytes.clone()).unwrap();
    for count in 0..=bytes.len() + 2 {
        host.inject(Fault::ReadAfter(count)).unwrap();
        let expected = if count <= bytes.len() {
            Err(ReadIssue::Interrupted(bytes[..count].to_vec()))
        } else {
            // EOF before the armed threshold completes the read normally.
            Ok(bytes.clone())
        };
        assert_eq!(host.read(read, "file"), expected);
        assert_eq!(host.read(read, "file"), Ok(bytes.clone()));
    }
}

#[test]
fn save_receipts_report_bytes_and_normalized_path() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 128, Persistence::Durable);
    let bytes = "Olá 😀\n".as_bytes();
    host.seed_directory(write, "folder").unwrap();
    let receipt = host.save(write, "./folder/./data", bytes, None).unwrap();
    assert_eq!(receipt.path, "folder/data");
    assert_eq!(receipt.byte_count, bytes.len());
    assert_eq!(receipt.content_hash, hash(bytes));
    assert_eq!(receipt.persistence, Persistence::Durable);
    assert!(receipt.atomic);
    assert_eq!(
        host.save(write, "folder/data", b"replacement", None),
        Err(WriteIssue::AlreadyExists)
    );
}

#[test]
fn cumulative_successful_writes_respect_the_grant_limit() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 10, Persistence::Written);
    host.save(write, "first", b"123456", None).unwrap();
    assert_eq!(
        host.save(write, "second", b"abcdef", None),
        Err(WriteIssue::TooLarge)
    );
}

#[test]
fn failed_staging_preserves_the_existing_destination() {
    for fault in [
        Fault::WriteAfter(0),
        Fault::WriteAfter(2),
        Fault::BeforePublish,
    ] {
        let mut host = Host::memory();
        let write = grant(&mut host, Kind::FileWrite, 128, Persistence::Written);
        host.save(write, "file", b"original", None).unwrap();
        host.inject(fault).unwrap();
        assert_eq!(
            host.save(write, "file", b"replacement", Some(&hash(b"original"))),
            Err(WriteIssue::Interrupted(WriteState::NoWrite))
        );
        host.save(write, "file", b"final", Some(&hash(b"original")))
            .unwrap();
    }
}

#[test]
fn unpublished_create_can_be_retried_as_a_create() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 128, Persistence::Written);
    host.inject(Fault::BeforePublish).unwrap();
    assert_eq!(
        host.save(write, "file", b"content", None),
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    );
    host.save(write, "file", b"content", None).unwrap();
}

#[test]
fn published_but_unacknowledged_write_keeps_commit_unknown() {
    for fault in [Fault::AfterPublish, Fault::SyncDirectory] {
        let mut host = Host::memory();
        let write = grant(&mut host, Kind::FileWrite, 128, Persistence::Durable);
        host.inject(fault).unwrap();
        assert_eq!(
            host.save(write, "file", b"content", None),
            Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
        );
        assert_eq!(
            host.save(write, "file", b"retry", None),
            Err(WriteIssue::AlreadyExists)
        );
        host.save(write, "file", b"final", Some(&hash(b"content")))
            .unwrap();
    }
}

#[test]
fn failed_data_sync_leaves_an_existing_file_unchanged() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 128, Persistence::Durable);
    host.save(write, "file", b"before", None).unwrap();
    host.inject(Fault::SyncFile).unwrap();
    assert_eq!(
        host.save(write, "file", b"after", Some(&hash(b"before"))),
        Err(WriteIssue::UnsupportedGuarantee)
    );
    host.save(write, "file", b"after", Some(&hash(b"before")))
        .unwrap();
}

#[test]
fn real_hosts_do_not_enable_test_faults_or_test_clocks() {
    let mut host = Host::real();
    assert!(host.inject(Fault::BeforePublish).is_err());
    assert!(host.set_clock(Some(0)).is_err());
}

#[test]
fn fixed_clocks_require_clock_grants_and_keep_signed_values() {
    let mut host = Host::memory();
    let clock = grant(&mut host, Kind::Clock, 1, Persistence::Written);
    let state = grant(&mut host, Kind::State, 1, Persistence::Written);
    for time in [i128::MIN, -1, 0, 1, i128::MAX] {
        host.set_clock(Some(time)).unwrap();
        assert_eq!(host.now(clock), Ok(time));
        assert!(host.now(state).is_err());
    }
    host.set_clock(None).unwrap();
    assert!(host.now(clock).is_err());
}

#[cfg(unix)]
mod filesystem {
    use super::*;
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::{
            Arc, Barrier,
            atomic::{AtomicUsize, Ordering},
        },
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rava-host-resource-review-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn file_grant(host: &mut Host, kind: Kind, root: &Path) -> Grant {
        host.grant(Request {
            file_policy: None,
            provider: None,
            name: "files".into(),
            kind,
            root: Some(root.into()),
            maximum: 4096,
            persistence: Persistence::Written,
        })
        .unwrap()
    }

    #[test]
    fn different_host_grants_observe_the_same_os_resource() {
        let directory = Directory::new();
        let mut writer = Host::real();
        let mut reader = Host::real();
        let write = file_grant(&mut writer, Kind::FileWrite, &directory.0);
        let read = file_grant(&mut reader, Kind::FileRead, &directory.0);
        let bytes = b"independent file bytes\0\xff";
        let receipt = writer.save(write, "file", bytes, None).unwrap();
        assert_eq!(receipt.content_hash, hash(bytes));
        assert_eq!(reader.read(read, "file"), Ok(bytes.to_vec()));
        assert_eq!(fs::read(directory.0.join("file")).unwrap(), bytes);
    }

    #[test]
    fn simultaneous_create_publishes_exactly_one_complete_file() {
        let directory = Directory::new();
        let barrier = Arc::new(Barrier::new(16));
        let threads = (0..16)
            .map(|i| {
                let root = directory.0.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut host = Host::real();
                    let grant = file_grant(&mut host, Kind::FileWrite, &root);
                    let content = format!("writer-{i}").into_bytes();
                    barrier.wait();
                    (content.clone(), host.save(grant, "target", &content, None))
                })
            })
            .collect::<Vec<_>>();
        let results = threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>();
        let winners = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .collect::<Vec<_>>();
        assert_eq!(winners.len(), 1);
        for (_, result) in &results {
            assert!(
                result.is_ok()
                    || matches!(
                        result,
                        Err(WriteIssue::AlreadyExists | WriteIssue::Conflict)
                    )
            );
        }
        assert_eq!(fs::read(directory.0.join("target")).unwrap(), winners[0].0);
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn simultaneous_expected_hash_replacements_have_one_winner() {
        let directory = Directory::new();
        fs::write(directory.0.join("target"), b"original").unwrap();
        let barrier = Arc::new(Barrier::new(16));
        let threads = (0..16)
            .map(|i| {
                let root = directory.0.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    let mut host = Host::real();
                    let grant = file_grant(&mut host, Kind::FileWrite, &root);
                    let content = format!("replacement-{i}").into_bytes();
                    barrier.wait();
                    (
                        content.clone(),
                        host.save(grant, "target", &content, Some(&hash(b"original"))),
                    )
                })
            })
            .collect::<Vec<_>>();
        let results = threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>();
        let winners = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .collect::<Vec<_>>();
        assert_eq!(winners.len(), 1);
        for (_, result) in &results {
            assert!(result.is_ok() || *result == Err(WriteIssue::Conflict));
        }
        assert_eq!(fs::read(directory.0.join("target")).unwrap(), winners[0].0);
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    }

    #[test]
    fn descriptor_root_survives_path_renaming_without_switching_resources() {
        let directory = Directory::new();
        let root = directory.0.join("root");
        let moved = directory.0.join("moved");
        fs::create_dir(&root).unwrap();
        let mut host = Host::real();
        let grant = file_grant(&mut host, Kind::FileWrite, &root);
        fs::rename(&root, &moved).unwrap();
        fs::create_dir(&root).unwrap();
        host.save(grant, "target", b"anchored", None).unwrap();
        assert_eq!(fs::read(moved.join("target")).unwrap(), b"anchored");
        assert!(!root.join("target").exists());
    }

    #[test]
    fn intermediate_symlink_cannot_redirect_a_write_outside_the_root() {
        let directory = Directory::new();
        let root = directory.0.join("root");
        let external = directory.0.join("external");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&external).unwrap();
        std::os::unix::fs::symlink(&external, root.join("linked")).unwrap();
        let mut host = Host::real();
        let grant = file_grant(&mut host, Kind::FileWrite, &root);
        assert_eq!(
            host.save(grant, "linked/target", b"forbidden", None),
            Err(WriteIssue::Denied)
        );
        assert!(!external.join("target").exists());
    }

    #[test]
    fn externally_held_publication_lock_returns_a_bounded_conflict() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        use std::sync::mpsc;
        use std::time::Duration;
        let directory = Directory::new();
        let mut holder=Command::new("python3")
            .args(["-u","-c","import fcntl,os,sys; fd=os.open(sys.argv[1],os.O_RDONLY); fcntl.flock(fd,fcntl.LOCK_EX); print('READY',flush=True); sys.stdin.read(1); fcntl.flock(fd,fcntl.LOCK_UN); os.close(fd)"])
            .arg(&directory.0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        BufReader::new(holder.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "READY\n");
        let root = directory.0.clone();
        let (sender, receiver) = mpsc::channel();
        let writer = std::thread::spawn(move || {
            let mut host = Host::real();
            let grant = file_grant(&mut host, Kind::FileWrite, &root);
            sender
                .send(host.save(grant, "target", b"bounded", None))
                .unwrap();
        });
        let observed = receiver.recv_timeout(Duration::from_secs(2));
        // Release the owned holder and join both processes before asserting.
        holder.stdin.take().unwrap().write_all(b"x").unwrap();
        assert!(holder.wait().unwrap().success());
        writer.join().unwrap();
        assert_eq!(
            observed,
            Ok(Err(WriteIssue::Conflict)),
            "publication waited indefinitely for another lock owner"
        );
        assert!(!directory.0.join("target").exists());
    }
}

#[test]
fn a_read_before_a_save_preserves_the_targeted_write_fault() {
    let mut host = Host::memory();
    let read = grant(&mut host, Kind::FileRead, 64, Persistence::Written);
    let write = grant(&mut host, Kind::FileWrite, 64, Persistence::Written);
    host.seed(read, "input", b"input data".to_vec()).unwrap();
    host.inject(Fault::BeforePublish).unwrap();
    assert_eq!(host.read(read, "input"), Ok(b"input data".to_vec()));
    assert_eq!(
        host.save(write, "output", b"computed", None),
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    );
}

#[test]
fn a_save_before_a_read_preserves_the_targeted_read_fault() {
    let mut host = Host::memory();
    let read = grant(&mut host, Kind::FileRead, 64, Persistence::Written);
    let write = grant(&mut host, Kind::FileWrite, 64, Persistence::Written);
    host.seed(read, "input", b"input data".to_vec()).unwrap();
    host.inject(Fault::ReadAfter(3)).unwrap();
    host.save(write, "output", b"unrelated", None).unwrap();
    assert_eq!(
        host.read(read, "input"),
        Err(ReadIssue::Interrupted(b"inp".to_vec()))
    );
}

#[test]
fn committed_unknown_bytes_still_spend_the_grant_allowance() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 7, Persistence::Durable);
    host.inject(Fault::AfterPublish).unwrap();
    assert_eq!(
        host.save(write, "first", b"content", None),
        Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
    );
    assert_eq!(
        host.save(write, "second", b"x", None),
        Err(WriteIssue::TooLarge)
    );
}

#[test]
fn unpublished_staging_does_not_spend_the_grant_allowance() {
    let mut host = Host::memory();
    let write = grant(&mut host, Kind::FileWrite, 7, Persistence::Written);
    host.inject(Fault::BeforePublish).unwrap();
    assert_eq!(
        host.save(write, "first", b"content", None),
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    );
    host.save(write, "second", b"content", None).unwrap();
}
