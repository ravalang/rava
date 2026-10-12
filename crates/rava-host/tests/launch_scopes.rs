#![cfg(unix)]
//! File scopes, actions and read totals from launch policies.
use rava_host::{files::*, transport::Cancellation, *};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-launch-scopes-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("a.txt"), b"alpha").unwrap();
        std::fs::create_dir(path.join("sub")).unwrap();
        std::fs::write(path.join("sub/b.txt"), b"beta").unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn policy(actions: Actions, scope: Scope) -> Policy {
    Policy {
        maximum_entries: 1024,
        actions,
        scope,
        bounded_streams: false,
        maximum_stream_bytes: None,
        read_total: None,
    }
}
fn request(root: PathBuf, kind: Kind, policy: Policy) -> Request {
    Request {
        file_policy: Some(policy),
        provider: None,
        name: format!("{kind:?}-{:?}-{:?}", policy.actions, policy.scope),
        kind,
        root: Some(root),
        maximum: usize::MAX,
        persistence: Persistence::Written,
    }
}
fn budget(c: &Cancellation) -> Budget<'_> {
    Budget {
        maximum_entries: usize::MAX,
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
fn info(h: &Host, g: Grant, path: &str) -> std::result::Result<Info, Failure> {
    h.file_info(g, path, &mut budget(&Cancellation::default()))
}
fn list(h: &Host, g: Grant, path: &str, depth: usize) -> std::result::Result<Vec<Item>, Failure> {
    h.file_listing(g, path, depth, &mut budget(&Cancellation::default()))
}
fn change(
    h: &Host,
    g: Grant,
    path: &str,
    destination: Option<&str>,
    action: Change,
) -> std::result::Result<ChangeReceipt, Failure> {
    h.file_change(
        g,
        path,
        destination,
        action,
        &mut budget(&Cancellation::default()),
    )
}
fn denied<T: std::fmt::Debug>(result: std::result::Result<T, Failure>) {
    assert!(
        matches!(result, Err(Failure::Domain(Issue::Denied))),
        "{result:?}"
    );
}

#[test]
fn each_read_action_is_checked_separately() {
    let root = Directory::new();
    let mut h = Host::real();
    let read = h
        .grant(request(
            root.0.clone(),
            Kind::FileRead,
            policy(Actions::READ, Scope::Tree),
        ))
        .unwrap();
    assert_eq!(h.read(read, "a.txt").unwrap(), b"alpha");
    denied(info(&h, read, "a.txt"));
    denied(list(&h, read, "", 1));
    let inspect = h
        .grant(request(
            root.0.clone(),
            Kind::FileRead,
            policy(Actions::INSPECT.union(Actions::LIST), Scope::Tree),
        ))
        .unwrap();
    assert_eq!(h.read(inspect, "a.txt"), Err(ReadIssue::Denied));
    assert_eq!(info(&h, inspect, "a.txt").unwrap().size, 5);
    assert_eq!(list(&h, inspect, "", 1).unwrap().len(), 2);
}

#[test]
fn each_write_action_is_checked_separately() {
    let root = Directory::new();
    let mut h = Host::real();
    let grant = |h: &mut Host, actions| {
        h.grant(request(
            root.0.clone(),
            Kind::FileWrite,
            policy(actions, Scope::Tree),
        ))
        .unwrap()
    };
    let create = grant(&mut h, Actions::CREATE);
    assert!(h.save(create, "new.txt", b"one", None).is_ok());
    let digest = hash(b"one");
    assert_eq!(
        h.save(create, "new.txt", b"two", Some(&digest)),
        Err(WriteIssue::Denied)
    );
    assert!(change(&h, create, "made", None, Change::Create).is_ok());
    denied(change(
        &h,
        create,
        "new.txt",
        Some("moved.txt"),
        Change::Move,
    ));
    denied(change(&h, create, "new.txt", None, Change::RemoveFile));
    let replace = grant(&mut h, Actions::REPLACE);
    assert_eq!(
        h.save(replace, "other.txt", b"x", None),
        Err(WriteIssue::Denied)
    );
    assert!(h.save(replace, "new.txt", b"two", Some(&digest)).is_ok());
    denied(change(&h, replace, "made2", None, Change::Create));
    let rename = grant(&mut h, Actions::RENAME);
    assert!(change(&h, rename, "new.txt", Some("moved.txt"), Change::Move).is_ok());
    denied(change(&h, rename, "moved.txt", None, Change::RemoveFile));
    let remove = grant(&mut h, Actions::REMOVE);
    assert!(change(&h, remove, "moved.txt", None, Change::RemoveFile).is_ok());
    assert!(!root.0.join("moved.txt").exists());
}

#[test]
fn a_folder_without_recursion_covers_only_its_own_entries() {
    let root = Directory::new();
    let mut h = Host::real();
    let read = h
        .grant(request(
            root.0.clone(),
            Kind::FileRead,
            policy(Actions::ALL_READ, Scope::Direct),
        ))
        .unwrap();
    assert_eq!(h.read(read, "a.txt").unwrap(), b"alpha");
    assert_eq!(h.read(read, "sub/b.txt"), Err(ReadIssue::Denied));
    assert!(info(&h, read, "sub").is_ok());
    denied(info(&h, read, "sub/b.txt"));
    let entries = list(&h, read, "", 8).unwrap();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries.iter().all(|item| item.depth <= 1));
    denied(list(&h, read, "sub", 1));
    assert!(h.narrow_file(read, "sub", Kind::FileRead).is_err());
}

#[test]
fn an_exact_file_grant_names_its_file_by_the_root_path() {
    let root = Directory::new();
    let mut h = Host::real();
    let read = h
        .grant(request(
            root.0.join("a.txt"),
            Kind::FileRead,
            policy(Actions::ALL_READ, Scope::Exact),
        ))
        .unwrap();
    assert_eq!(h.read(read, "").unwrap(), b"alpha");
    assert_eq!(h.read(read, "sub/b.txt"), Err(ReadIssue::Denied));
    assert_eq!(h.read(read, "a.txt").unwrap(), b"alpha");
    assert_eq!(h.read(read, "b.txt"), Err(ReadIssue::Denied));
    assert_eq!(info(&h, read, "").unwrap().size, 5);
    assert!(matches!(
        list(&h, read, "", 1),
        Err(Failure::Domain(Issue::NotADirectory))
    ));
    assert!(h.narrow_file(read, "", Kind::FileRead).is_err());

    let write = h
        .grant(request(
            root.0.join("report.json"),
            Kind::FileWrite,
            policy(Actions::CREATE.union(Actions::REPLACE), Scope::Exact),
        ))
        .unwrap();
    assert!(h.save(write, "", b"{}", None).is_ok());
    assert_eq!(std::fs::read(root.0.join("report.json")).unwrap(), b"{}");
    assert_eq!(h.save(write, "a.txt", b"x", None), Err(WriteIssue::Denied));
    assert!(h.save(write, "", b"[]", Some(&hash(b"{}"))).is_ok());
}

#[test]
fn a_read_total_is_shared_by_every_read_of_the_grant() {
    let root = Directory::new();
    let mut h = Host::real();
    let mut limited = policy(Actions::ALL_READ, Scope::Tree);
    limited.read_total = Some(8);
    let read = h
        .grant(request(root.0.clone(), Kind::FileRead, limited))
        .unwrap();
    assert_eq!(h.read(read, "a.txt").unwrap(), b"alpha");
    // Three bytes remain, so a four-byte file is refused and charges nothing.
    assert_eq!(h.read(read, "sub/b.txt"), Err(ReadIssue::TooLarge));
    let child = h.narrow_file(read, "sub", Kind::FileRead).unwrap();
    assert_eq!(h.read(child, "b.txt"), Err(ReadIssue::TooLarge));
    std::fs::write(root.0.join("c.txt"), b"abc").unwrap();
    assert_eq!(h.read(read, "c.txt").unwrap(), b"abc");
    assert_eq!(h.read(read, "c.txt"), Err(ReadIssue::TooLarge));
}

#[test]
fn launch_policies_are_validated_against_their_kind() {
    let root = Directory::new();
    let mut h = Host::real();
    let mut removal = policy(Actions::READ.union(Actions::REMOVE), Scope::Tree);
    assert!(
        h.grant(request(root.0.clone(), Kind::FileRead, removal))
            .is_err()
    );
    removal = policy(Actions::CREATE, Scope::Tree);
    removal.read_total = Some(1);
    assert!(
        h.grant(request(root.0.clone(), Kind::FileWrite, removal))
            .is_err()
    );
    let exact = policy(Actions::READ, Scope::Exact);
    assert!(
        h.grant(request(PathBuf::from("/"), Kind::FileRead, exact))
            .is_err()
    );
}

#[test]
fn core_streams_keep_the_scope_and_the_read_total() {
    let root = Directory::new();
    std::fs::write(root.0.join("other.txt"), b"other").unwrap();
    let mut h = Host::real();
    let exact = h
        .grant(request(
            root.0.join("a.txt"),
            Kind::FileRead,
            policy(Actions::ALL_READ, Scope::Exact),
        ))
        .unwrap();
    let stream = h.open_stream(exact, "").unwrap();
    assert_eq!(h.next(stream).unwrap(), Some(b"alpha".to_vec()));
    h.close_stream(stream).unwrap();
    assert!(h.open_stream(exact, "a.txt").is_ok());
    assert_eq!(h.open_stream(exact, "other.txt"), Err(ReadIssue::Denied));
    assert_eq!(h.open_stream(exact, "sub/b.txt"), Err(ReadIssue::Denied));

    let mut limited = policy(Actions::ALL_READ, Scope::Tree);
    limited.read_total = Some(7);
    let tree = h
        .grant(request(root.0.clone(), Kind::FileRead, limited))
        .unwrap();
    let first = h.open_stream(tree, "a.txt").unwrap();
    assert_eq!(h.next(first).unwrap(), Some(b"alpha".to_vec()));
    // Two bytes remain, so a five-byte file is refused before it opens.
    assert_eq!(h.open_stream(tree, "other.txt"), Err(ReadIssue::TooLarge));
}
