#![cfg(unix)]
use rava_host::{extensions::ResourceRef, files::*, transport::Cancellation, *};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
static SERIAL: AtomicU64 = AtomicU64::new(0);
struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "rava-file-io-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn budget(c: &Cancellation) -> Budget<'_> {
    Budget {
        maximum_entries: 1024,
        maximum_bytes: 16 << 20,
        maximum_steps: 1_000_000,
        entries: 0,
        bytes: 0,
        retained_metadata: 0,
        steps: 0,
        cancellation: c,
        active: Vec::new(),
    }
}
fn setup(memory: bool, persistence: Persistence, maximum: usize) -> (Root, Host, Grant, Grant) {
    let root = Root::new();
    let mut h = if memory {
        Host::memory()
    } else {
        Host::real_for_tests()
    };
    let mut policy = IOWorkPolicy::release(Duration::from_secs(2)).unwrap();
    policy.call_buffer_bytes = 4;
    h.install_io_work(policy).unwrap();
    let request = |kind, remove| Request {
        file_policy: Some(Policy {
            maximum_entries: 1024,
            remove,
        }),
        provider: None,
        name: format!("{kind:?}"),
        kind,
        root: Some(root.0.clone()),
        maximum,
        persistence,
    };
    let r = h.grant(request(Kind::FileRead, false)).unwrap();
    let w = h.grant(request(Kind::FileWrite, true)).unwrap();
    (root, h, r, w)
}
fn make(h: &mut Host, w: Grant, inside: &str) -> (ResourceRef, String) {
    let token = h
        .make_temporary_directory(w, inside, 1, &mut budget(&Cancellation::default()))
        .unwrap();
    let path = h
        .temporary_path(token, 1, &mut budget(&Cancellation::default()))
        .unwrap();
    (token, path)
}
#[test]
fn temporary_owner_protects_ancestors_and_finishes_once() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        h.file_change(
            w,
            "parent",
            None,
            Change::Create,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
        let (a, path) = make(&mut h, w, "parent");
        let (b, other) = make(&mut h, w, "parent");
        assert_ne!(path, other);
        assert_eq!(
            h.file_info(r, &path, &mut budget(&Cancellation::default()))
                .unwrap()
                .kind,
            EntryKind::Directory
        );
        for name in ["parent", path.as_str()] {
            assert!(matches!(
                h.file_change(
                    w,
                    name,
                    Some("moved"),
                    Change::Move,
                    &mut budget(&Cancellation::default())
                ),
                Err(Failure::Domain(Issue::Denied))
            ));
            assert!(matches!(
                h.file_change(
                    w,
                    name,
                    None,
                    Change::RemoveTree,
                    &mut budget(&Cancellation::default())
                ),
                Err(Failure::Domain(Issue::Denied))
            ));
        }
        h.save(w, &format!("{path}/value"), b"data", None).unwrap();
        assert!(h.finish_temporary_directory(a, 2, Some(w)).is_err());
        assert!(
            h.temporary_path(a, 1, &mut budget(&Cancellation::default()))
                .is_ok()
        );
        let receipt = h.finish_temporary_directory(a, 1, Some(w)).unwrap();
        assert_eq!((receipt.path.as_str(), receipt.entries), (path.as_str(), 2));
        assert_eq!(
            h.file_info(r, &path, &mut budget(&Cancellation::default())),
            Err(Failure::Domain(Issue::Missing))
        );
        assert!(h.finish_temporary_directory(a, 1, Some(w)).is_err());
        assert!(
            h.temporary_path(a, 1, &mut budget(&Cancellation::default()))
                .is_err()
        );
        assert_eq!(
            h.finish_temporary_directory(b, 1, Some(w)).unwrap().entries,
            1
        );
        h.file_change(
            w,
            "parent",
            None,
            Change::RemoveEmpty,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
    }
}
#[test]
fn revoked_wrong_and_fault_cleanup_use_only_captured_authority() {
    for memory in [false, true] {
        for mode in 0..3 {
            let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
            let (a, path) = make(&mut h, w, "");
            h.save(w, &format!("{path}/value"), b"data", None).unwrap();
            match mode {
                0 => {
                    h.revoke(w).unwrap();
                    assert!(
                        h.temporary_path(a, 1, &mut budget(&Cancellation::default()))
                            .is_err()
                    );
                    assert_eq!(
                        h.finish_temporary_directory(a, 1, Some(w)).unwrap().entries,
                        2
                    );
                }
                1 => assert!(matches!(
                    h.finish_temporary_directory(a, 1, Some(r)),
                    Err(Failure::Domain(Issue::Denied))
                )),
                _ => h.end_io_task(1),
            }
            assert_eq!(
                h.file_info(r, &path, &mut budget(&Cancellation::default())),
                Err(Failure::Domain(Issue::Missing))
            );
            assert!(
                h.temporary_path(a, 1, &mut budget(&Cancellation::default()))
                    .is_err()
            );
        }
    }
}
#[test]
fn cleanup_refusal_consumes_without_retrying_after_a_live_child_is_closed() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        let (a, path) = make(&mut h, w, "");
        let writer = h
            .open_file_writer(
                w,
                &format!("{path}/value"),
                1,
                &mut budget(&Cancellation::default()),
            )
            .unwrap()
            .unwrap();
        assert!(matches!(
            h.finish_temporary_directory(a, 1, Some(w)),
            Err(Failure::Domain(Issue::Denied))
        ));
        h.close_resource(writer, 1).unwrap().unwrap();
        h.end_io_task(1);
        assert!(
            h.file_info(r, &path, &mut budget(&Cancellation::default()))
                .is_ok()
        );
        h.file_change(
            w,
            &path,
            None,
            Change::RemoveTree,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
    }
}
#[test]
fn observed_external_replacement_is_preserved() {
    let (root, mut h, r, w) = setup(false, Persistence::Written, 64);
    let (a, path) = make(&mut h, w, "");
    std::fs::rename(root.0.join(&path), root.0.join("moved")).unwrap();
    std::fs::create_dir(root.0.join(&path)).unwrap();
    std::fs::write(root.0.join(&path).join("keep"), b"preserve").unwrap();
    assert!(matches!(
        h.finish_temporary_directory(a, 1, Some(w)),
        Err(Failure::Domain(Issue::Denied))
    ));
    assert_eq!(h.read(r, &format!("{path}/keep")).unwrap(), b"preserve");
    assert!(root.0.join("moved").is_dir());
}
#[test]
fn admission_and_cancellation_fail_before_creation() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        let c = Cancellation::default();
        let mut b = budget(&c);
        b.maximum_bytes = 1 << 20;
        assert!(matches!(
            h.make_temporary_directory(w, "", 1, &mut b),
            Err(Failure::Allocation)
        ));
        let mut b = budget(&c);
        b.maximum_steps = 0;
        assert!(matches!(
            h.make_temporary_directory(w, "", 1, &mut b),
            Err(Failure::Steps)
        ));
        c.cancel();
        assert!(matches!(
            h.make_temporary_directory(w, "", 1, &mut budget(&c)),
            Err(Failure::Domain(Issue::Interrupted(_)))
        ));
        assert!(
            h.file_listing(r, "", 1, &mut budget(&Cancellation::default()))
                .unwrap()
                .is_empty()
        );
        let (a, path) = make(&mut h, w, "");
        let readonly = h.narrow_file(w, "", Kind::FileWrite).unwrap();
        assert!(matches!(
            h.finish_temporary_directory(a, 1, Some(readonly)),
            Err(Failure::Domain(Issue::Denied))
        ));
        assert!(
            h.file_info(r, &path, &mut budget(&Cancellation::default()))
                .is_err()
        );
    }
}
#[test]
fn temporary_directory_is_private_and_durable() {
    use std::os::unix::fs::PermissionsExt;
    let (root, mut h, _, w) = setup(false, Persistence::Durable, 64);
    let (a, path) = make(&mut h, w, "");
    assert_eq!(
        std::fs::metadata(root.0.join(&path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let receipt = h.finish_temporary_directory(a, 1, Some(w)).unwrap();
    assert_eq!(receipt.persistence, Persistence::Durable);
}

#[test]
fn wrong_grant_cleanup_keeps_depth_fault_and_consumes_once() {
    for requested in [false, true] {
        let (root, mut h, _, w) = setup(false, Persistence::Written, 64);
        let (a, path) = make(&mut h, w, "");
        let mut at = root.0.join(&path);
        for _ in 0..130 {
            at.push("x");
            std::fs::create_dir(&at).unwrap();
        }
        let result = h.finish_temporary_directory(a, 1, requested.then_some(w));
        assert!(matches!(result, Err(Failure::Depth)), "{result:?}");
        assert!(
            h.temporary_path(a, 1, &mut budget(&Cancellation::default()))
                .is_err()
        );
        assert!(at.is_dir());
    }
}
