#![cfg(unix)]
use rava_host::*;
use std::{
    os::unix::fs::symlink,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-m05-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn grant(h: &mut Host, root: &Directory, kind: Kind, persistence: Persistence) -> Grant {
    h.grant(Request {
        file_policy: None,
        provider: None,
        name: format!("{kind:?}"),
        kind,
        root: Some(root.0.clone()),
        maximum: 1_000_000,
        persistence,
    })
    .unwrap()
}
#[test]
fn regular_files_descriptor_components_and_special_files() {
    let root = Directory::new();
    let outside = Directory::new();
    std::fs::write(outside.0.join("secret"), b"outside-sentinel").unwrap();
    std::fs::create_dir(root.0.join("data")).unwrap();
    std::fs::write(root.0.join("data/plain"), b"inside").unwrap();
    symlink(&outside.0, root.0.join("link")).unwrap();
    symlink(outside.0.join("secret"), root.0.join("final-link")).unwrap();
    std::fs::hard_link(outside.0.join("secret"), root.0.join("hard")).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(root.0.join("fifo"))
            .status()
            .unwrap()
            .success()
    );
    let mut h = Host::real();
    let r = grant(&mut h, &root, Kind::FileRead, Persistence::Written);
    let w = grant(&mut h, &root, Kind::FileWrite, Persistence::Written);
    assert_eq!(h.read(r, "data/plain").unwrap(), b"inside");
    for path in ["link/secret", "final-link", "hard", "fifo"] {
        assert!(matches!(h.read(r, path), Err(ReadIssue::Denied)), "{path}");
        assert!(h.open_stream(r, path).is_err(), "{path}");
    }
    assert_eq!(
        h.save(w, "link/new", b"outside", None),
        Err(WriteIssue::Denied)
    );
    assert!(!outside.0.join("new").exists());
    assert_eq!(
        std::fs::read(outside.0.join("secret")).unwrap(),
        b"outside-sentinel"
    );
}

#[test]
fn authorized_root_parent_alias_is_resolved_once_and_resources_stay_beneath_it() {
    let base = Directory::new();
    let first = Directory::new();
    let second = Directory::new();
    for (dir, bytes) in [(&first, b"first"), (&second, b"other")] {
        std::fs::create_dir(dir.0.join("root")).unwrap();
        std::fs::write(dir.0.join("root/value"), bytes).unwrap();
    }
    let alias = base.0.join("alias");
    symlink(&first.0, &alias).unwrap();
    let mut host = Host::real();
    let grant = host
        .grant(Request {
            file_policy: None,
            provider: None,
            name: "selected".into(),
            kind: Kind::FileRead,
            root: Some(alias.join("root")),
            maximum: 1024,
            persistence: Persistence::Written,
        })
        .unwrap();
    std::fs::remove_file(&alias).unwrap();
    symlink(&second.0, &alias).unwrap();
    assert_eq!(host.read(grant, "value").unwrap(), b"first");
    symlink(second.0.join("root"), first.0.join("root/link")).unwrap();
    assert!(matches!(
        host.read(grant, "link/value"),
        Err(ReadIssue::Denied)
    ));
}
#[test]
fn staged_create_replace_and_durable_receipts() {
    let root = Directory::new();
    let mut h = Host::real();
    let w = grant(&mut h, &root, Kind::FileWrite, Persistence::Durable);
    let r = grant(&mut h, &root, Kind::FileRead, Persistence::Written);
    let receipt = h.save(w, "output", b"first", None).unwrap();
    assert_eq!(receipt.byte_count, 5);
    assert_eq!(receipt.content_hash, hash(b"first"));
    assert!(receipt.atomic);
    assert_eq!(receipt.persistence, Persistence::Durable);
    assert_eq!(
        h.save(w, "output", b"again", None),
        Err(WriteIssue::AlreadyExists)
    );
    assert_eq!(
        h.save(w, "output", b"bad", Some(&hash(b"wrong"))),
        Err(WriteIssue::Conflict)
    );
    let receipt = h
        .save(w, "output", b"second", Some(&hash(b"first")))
        .unwrap();
    assert_eq!(receipt.content_hash, hash(b"second"));
    assert_eq!(h.read(r, "output").unwrap(), b"second");
    assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
}
#[test]
fn deterministic_real_faults_report_destination_state() {
    for fault in [
        Fault::WriteAfter(2),
        Fault::BeforePublish,
        Fault::SyncFile,
        Fault::AfterPublish,
        Fault::SyncDirectory,
    ] {
        let root = Directory::new();
        let mut h = Host::real_for_tests();
        let w = grant(&mut h, &root, Kind::FileWrite, Persistence::Durable);
        h.inject(fault).unwrap();
        let result = h.save(w, "out", b"payload", None);
        match fault {
            Fault::WriteAfter(_) | Fault::BeforePublish => {
                assert_eq!(result, Err(WriteIssue::Interrupted(WriteState::NoWrite)));
                assert!(!root.0.join("out").exists());
            }
            Fault::SyncFile => {
                assert_eq!(result, Err(WriteIssue::UnsupportedGuarantee));
                assert!(!root.0.join("out").exists());
            }
            _ => {
                assert_eq!(
                    result,
                    Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
                );
                assert_eq!(std::fs::read(root.0.join("out")).unwrap(), b"payload");
            }
        }
        assert!(
            std::fs::read_dir(&root.0)
                .unwrap()
                .all(|e| e.unwrap().file_name() == "out")
        );
    }
}
#[test]
fn retained_descriptor_observes_bounded_growth_and_explicit_close() {
    let root = Directory::new();
    std::fs::write(root.0.join("input"), b"abc").unwrap();
    let mut h = Host::real_for_tests();
    let r = h
        .grant(Request {
            file_policy: None,
            provider: None,
            name: "read".into(),
            kind: Kind::FileRead,
            root: Some(root.0.clone()),
            maximum: 4,
            persistence: Persistence::Written,
        })
        .unwrap();
    let s = h.open_stream(r, "input").unwrap();
    assert_eq!(h.next(s).unwrap(), Some(b"abc".to_vec()));
    std::fs::write(root.0.join("input"), b"abcdef").unwrap();
    assert_eq!(h.next(s), Err(PullIssue::Interrupted));
    h.close_stream(s).unwrap();
    assert_eq!(h.next(s), Err(PullIssue::Closed));
    let r = grant(&mut h, &root, Kind::FileRead, Persistence::Written);
    let s = h.open_stream(r, "input").unwrap();
    h.inject(Fault::Close).unwrap();
    assert_eq!(h.close_stream(s), Err(PullIssue::Interrupted));
    assert_eq!(h.close_stream(s), Err(PullIssue::Closed));
}
#[test]
fn launch_manifest_rejects_fifo_symlink_and_oversize() {
    let root = Directory::new();
    let path = root.0.join("manifest");
    std::fs::write(&path, "[grants]").unwrap();
    assert_eq!(read_manifest(&path).unwrap(), "[grants]");
    let link = root.0.join("link");
    symlink(&path, &link).unwrap();
    assert!(read_manifest(&link).is_err());
    let fifo = root.0.join("fifo");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success()
    );
    assert!(read_manifest(&fifo).is_err());
    std::fs::write(&path, [255]).unwrap();
    assert!(read_manifest(&path).is_err());
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(16 * 1024 * 1024 + 1).unwrap();
    assert!(read_manifest(&path).is_err());
}
