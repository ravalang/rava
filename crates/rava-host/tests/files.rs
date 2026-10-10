#![cfg(unix)]
use rava_host::{files::*, transport::Cancellation, *};
use std::{
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-files124-{}-{}",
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
fn request(root: &Directory, kind: Kind, remove: bool, limit: usize) -> Request {
    Request {
        file_policy: Some(Policy {
            maximum_entries: limit,
            remove,
        }),
        provider: None,
        name: format!("{kind:?}-{remove}-{limit}"),
        kind,
        root: Some(root.0.clone()),
        maximum: 1 << 20,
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
fn mutation(
    h: &Host,
    g: Grant,
    path: &str,
    dest: Option<&str>,
    action: Change,
) -> std::result::Result<ChangeReceipt, Failure> {
    h.file_change(g, path, dest, action, &mut budget(&Cancellation::default()))
}
fn list(h: &Host, g: Grant, path: &str, depth: usize) -> Vec<Item> {
    h.file_listing(g, path, depth, &mut budget(&Cancellation::default()))
        .unwrap()
}

#[test]
fn directory_changes_and_traversal_agree_for_real_and_memory() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
        let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
        assert_eq!(
            mutation(&h, w, "a/deep", None, Change::CreateParents)
                .unwrap()
                .entries,
            2
        );
        assert_eq!(
            mutation(&h, w, "a/deep", None, Change::CreateParents)
                .unwrap()
                .entries,
            0
        );
        h.save(w, "a/z", b"z", None).unwrap();
        h.save(w, "a/deep/b", b"b", None).unwrap();
        let rows = list(&h, r, "", 3);
        assert_eq!(
            rows.iter()
                .map(|i| (i.parent.clone(), i.name.clone(), i.depth))
                .collect::<Vec<_>>(),
            vec![
                (vec![], b"a".to_vec(), 1),
                (vec![b"a".to_vec()], b"deep".to_vec(), 2),
                (vec![b"a".to_vec(), b"deep".to_vec()], b"b".to_vec(), 3),
                (vec![b"a".to_vec()], b"z".to_vec(), 2)
            ]
        );
        assert!(list(&h, r, "", 0).is_empty());
        assert_eq!(list(&h, r, "", 1).len(), 1);
        assert!(matches!(
            mutation(&h, w, "a", None, Change::RemoveEmpty),
            Err(Failure::Domain(Issue::NotEmpty))
        ));
        assert!(matches!(
            mutation(&h, w, "a", None, Change::RemoveFile),
            Err(Failure::Domain(Issue::IsADirectory))
        ));
        assert!(matches!(
            mutation(&h, w, "a/z", Some("a/deep/b"), Change::Move),
            Err(Failure::Domain(Issue::AlreadyExists))
        ));
        assert_eq!(h.read(r, "a/z").unwrap(), b"z");
        assert_eq!(h.read(r, "a/deep/b").unwrap(), b"b");
        mutation(&h, w, "a/deep", Some("a/moved"), Change::Move).unwrap();
        assert_eq!(h.read(r, "a/moved/b").unwrap(), b"b");
        assert_eq!(
            mutation(&h, w, "a", None, Change::RemoveTree)
                .unwrap()
                .entries,
            4
        );
        assert!(list(&h, r, "", 3).is_empty());
    }
}
#[test]
fn removal_authority_and_entry_limits_precede_deletion() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let denied = h.grant(request(&root, Kind::FileWrite, false, 32)).unwrap();
        let w = h.grant(request(&root, Kind::FileWrite, true, 2)).unwrap();
        let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
        mutation(&h, w, "folder", None, Change::Create).unwrap();
        h.save(w, "folder/a", b"a", None).unwrap();
        h.save(w, "folder/b", b"b", None).unwrap();
        assert!(matches!(
            mutation(&h, denied, "folder/a", None, Change::RemoveFile),
            Err(Failure::Domain(Issue::Denied))
        ));
        assert!(matches!(
            mutation(&h, w, "", None, Change::RemoveTree),
            Err(Failure::Domain(Issue::Denied))
        ));
        assert!(matches!(
            mutation(&h, w, "folder", None, Change::RemoveTree),
            Err(Failure::Domain(Issue::TooManyEntries))
        ));
        assert_eq!(list(&h, r, "folder", 1).len(), 2);
        assert_eq!(h.read(r, "folder/a").unwrap(), b"a");
    }
}
#[test]
fn raw_ancestors_and_links_preserve_names_and_external_files() {
    let root = Directory::new();
    let outside = Directory::new();
    std::fs::write(outside.0.join("sentinel"), b"safe").unwrap();
    let raw = std::ffi::OsStr::from_bytes(b"\xff");
    let raw = match std::fs::create_dir(root.0.join(raw)) {
        Ok(()) => raw,
        Err(e) if cfg!(target_os = "macos") && e.raw_os_error() == Some(libc::EILSEQ) => {
            // APFS rejects ill-formed UTF-8 before an entry exists. The memory
            // host's separate raw-name test exercises the preserved byte form.
            eprintln!("qualification volume refuses raw byte names with EILSEQ");
            let raw = std::ffi::OsStr::new("é");
            std::fs::create_dir(root.0.join(raw)).unwrap();
            raw
        }
        Err(e) => panic!("create raw name: {e}"),
    };
    std::fs::write(root.0.join(raw).join("inside"), b"data").unwrap();
    symlink(&outside.0, root.0.join("link")).unwrap();
    let mut h = Host::real();
    let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
    let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
    let rows = list(&h, r, "", 3);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].info.kind, EntryKind::Link);
    assert_eq!(rows[2].parent, vec![raw.as_bytes().to_vec()]);
    assert!(matches!(
        h.file_listing(r, "link", 2, &mut budget(&Cancellation::default())),
        Err(Failure::Domain(Issue::LinkInPath))
    ));
    mutation(&h, w, "link", None, Change::RemoveFile).unwrap();
    assert_eq!(std::fs::read(outside.0.join("sentinel")).unwrap(), b"safe");
    std::fs::create_dir(root.0.join("holder")).unwrap();
    std::fs::rename(root.0.join(raw), root.0.join("holder").join(raw)).unwrap();
    assert_eq!(
        mutation(&h, w, "holder", None, Change::RemoveTree)
            .unwrap()
            .entries,
        3
    );
}
#[test]
fn cancellation_revocation_and_narrowing_prevent_later_changes() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
        mutation(&h, w, "child", None, Change::Create).unwrap();
        let narrow = h.narrow_file(w, "child", Kind::FileWrite).unwrap();
        assert!(h.narrow_file(w, "missing", Kind::FileWrite).is_err());
        assert!(h.narrow_file(w, "../outside", Kind::FileWrite).is_err());
        let c = Cancellation::default();
        c.cancel();
        assert!(matches!(
            h.file_change(narrow, "new", None, Change::Create, &mut budget(&c)),
            Err(Failure::Domain(Issue::Interrupted(Progress {
                completed: 0,
                uncertain: false
            })))
        ));
        h.revoke(w).unwrap();
        assert!(matches!(
            mutation(&h, narrow, "new", None, Change::Create),
            Err(Failure::Domain(Issue::Denied))
        ));
    }
}
#[test]
fn strict_paths_and_host_budgets_fail_before_publication() {
    for invalid in [
        "/a", "../a", "a/../b", "a//b", "a/./b", "a\\b", "a:b", "a\0b",
    ] {
        assert!(path(invalid).is_err(), "{invalid:?}");
    }
    let root = Directory::new();
    let mut h = Host::real();
    std::fs::write(root.0.join("a"), b"a").unwrap();
    let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
    let c = Cancellation::default();
    let mut b = budget(&c);
    b.maximum_bytes = 2048;
    assert_eq!(h.file_listing(r, "", 1, &mut b), Err(Failure::Allocation));
    let mut b = budget(&c);
    b.maximum_steps = 0;
    assert_eq!(h.file_listing(r, "", 1, &mut b), Err(Failure::Steps));
    assert_eq!(std::fs::read(root.0.join("a")).unwrap(), b"a");
}
#[test]
fn manifest_file_policy_defaults_types_and_identity() {
    let base =
        "[grants.files]\nkind='file-write'\nroot='.'\nmaximum_bytes=100\npersistence='written'\n";
    let selected = selections(
        base,
        std::path::Path::new("."),
        &["using=files".into()],
        &[("using".into(), "FileWrite".into())],
    )
    .unwrap();
    assert_eq!(selected[0].file_policy, Some(Policy::default()));
    let parse = |tail: &str| {
        selections(
            &format!("{base}{tail}"),
            std::path::Path::new("."),
            &["using=files".into()],
            &[("using".into(), "FileWrite".into())],
        )
    };
    for wrong in ["remove=1", "maximum_entries=0", "maximum_entries='3'"] {
        assert!(parse(wrong).is_err());
    }
    assert_eq!(
        parse("remove=true\nmaximum_entries=3").unwrap()[0].file_policy,
        Some(Policy {
            maximum_entries: 3,
            remove: true
        })
    );
    let root = Directory::new();
    let mut h = Host::memory();
    let original = request(&root, Kind::FileWrite, false, 3);
    h.grant(original.clone()).unwrap();
    let mut changed = original;
    changed.file_policy.as_mut().unwrap().remove = true;
    assert!(h.grant(changed).is_err());
}
#[test]
fn directory_durability_and_depth_guard_are_explicit() {
    let root = Directory::new();
    let mut h = Host::real();
    let mut request = request(&root, Kind::FileWrite, true, 512);
    request.persistence = Persistence::Durable;
    let w = h.grant(request).unwrap();
    assert_eq!(
        mutation(&h, w, "new", None, Change::Create)
            .unwrap()
            .persistence,
        Persistence::Durable
    );
    let deep = root.0.join(vec!["d"; 130].join("/"));
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("sentinel"), b"keep").unwrap();
    assert!(matches!(
        mutation(&h, w, "d", None, Change::RemoveTree),
        Err(Failure::Depth)
    ));
    assert_eq!(std::fs::read(deep.join("sentinel")).unwrap(), b"keep");
}

#[test]
fn narrowed_roots_follow_identity_across_rename_and_task_copy() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
        let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
        mutation(&h, w, "a", None, Change::Create).unwrap();
        h.save(w, "a/value", b"original", None).unwrap();
        let narrowed = h.narrow_file(r, "a", Kind::FileRead).unwrap();
        let mut task = h.fork_task().unwrap();
        mutation(&h, w, "a", Some("b"), Change::Move).unwrap();
        mutation(&h, w, "a", None, Change::Create).unwrap();
        h.save(w, "a/value", b"replacement", None).unwrap();
        assert_eq!(h.read(narrowed, "value").unwrap(), b"original");
        assert_eq!(task.read(narrowed, "value").unwrap(), b"original");
        mutation(&h, w, "b", None, Change::RemoveTree).unwrap();
        mutation(&h, w, "b", None, Change::Create).unwrap();
        h.save(w, "b/value", b"third", None).unwrap();
        assert!(h.read(narrowed, "value").is_err());
        assert!(task.read(narrowed, "value").is_err());
    }
}
#[test]
fn empty_directories_remain_and_cannot_be_overwritten_by_core_save() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
        let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
        mutation(&h, w, "d", None, Change::Create).unwrap();
        h.save(w, "d/value", b"value", None).unwrap();
        mutation(&h, w, "d/value", None, Change::RemoveFile).unwrap();
        assert_eq!(list(&h, r, "", 1)[0].info.kind, EntryKind::Directory);
        assert!(h.save(w, "d", b"collision", None).is_err());
        assert!(list(&h, r, "d", 1).is_empty());
    }
}
#[test]
fn namespace_entry_counts_ignore_memory_backing_work_and_existing_parents() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let setup = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
        let w = h.grant(request(&root, Kind::FileWrite, true, 1)).unwrap();
        mutation(&h, setup, "a/deep", None, Change::CreateParents).unwrap();
        h.save(setup, "a/deep/value", b"1", None).unwrap();
        assert_eq!(
            mutation(&h, w, "a/deep/new", None, Change::CreateParents)
                .unwrap()
                .entries,
            1
        );
        assert_eq!(
            mutation(&h, w, "a", Some("b"), Change::Move)
                .unwrap()
                .entries,
            1
        );
    }
}

#[test]
fn failed_core_memory_saves_leave_the_namespace_unchanged() {
    let root = Directory::new();
    let mut h = Host::memory();
    let w = h.grant(request(&root, Kind::FileWrite, false, 32)).unwrap();
    let r = h.grant(request(&root, Kind::FileRead, false, 32)).unwrap();
    h.save(w, "a", b"file", None).unwrap();
    assert!(h.save(w, "a/b", b"bad", None).is_err());
    assert!(
        h.save(w, "new/file", b"bad", Some(&hash(b"missing")))
            .is_err()
    );
    let rows = list(&h, r, "", 3);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, b"a");
    assert_eq!(rows[0].info.kind, EntryKind::File);
}
#[test]
fn zero_depth_checks_cancellation_and_steps_before_traversal() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let r = h.grant(request(&root, Kind::FileRead, false, 1)).unwrap();
        let c = Cancellation::default();
        c.cancel();
        assert!(matches!(
            h.file_listing(r, "", 0, &mut budget(&c)),
            Err(Failure::Domain(Issue::Interrupted(_)))
        ));
        let c = Cancellation::default();
        let mut b = budget(&c);
        b.maximum_steps = 0;
        assert_eq!(h.file_listing(r, "", 0, &mut b), Err(Failure::Steps));
    }
}
#[test]
fn remove_empty_reports_nonempty_without_enumeration_allowance() {
    for memory in [false, true] {
        let root = Directory::new();
        let mut h = if memory { Host::memory() } else { Host::real() };
        let w = h.grant(request(&root, Kind::FileWrite, true, 1)).unwrap();
        mutation(&h, w, "d", None, Change::Create).unwrap();
        h.save(w, "d/a", b"a", None).unwrap();
        h.save(w, "d/b", b"b", None).unwrap();
        assert!(matches!(
            mutation(&h, w, "d", None, Change::RemoveEmpty),
            Err(Failure::Domain(Issue::NotEmpty))
        ));
    }
}
#[test]
fn a_partial_step_exhaustion_stays_an_execution_fault() {
    let root = Directory::new();
    let mut h = Host::real();
    let w = h.grant(request(&root, Kind::FileWrite, true, 32)).unwrap();
    let c = Cancellation::default();
    let mut b = budget(&c);
    b.maximum_steps = 13;
    assert!(matches!(
        h.file_change(w, "a/b", None, Change::CreateParents, &mut b),
        Err(Failure::ExecutionProgress {
            fault: ExecutionLimit::Steps,
            progress: Progress {
                completed: 1,
                uncertain: false
            }
        })
    ));
    assert!(root.0.join("a").is_dir());
    assert!(!root.0.join("a/b").exists());
}
#[test]
fn vector_growth_admits_simultaneous_buffers_and_sort_visits_bytes() {
    for limit in [96, 95] {
        let c = Cancellation::default();
        let mut b = budget(&c);
        b.maximum_bytes = limit;
        let mut v = Vec::<u64>::new();
        for n in 0..4 {
            b.push(&mut v, n).unwrap();
        }
        let result = b.push(&mut v, 4);
        if limit == 96 {
            result.unwrap();
            assert_eq!(v.capacity(), 8);
            assert_eq!(b.bytes, 64);
        } else {
            assert_eq!(result, Err(Failure::Allocation));
            assert_eq!(v, [0, 1, 2, 3]);
        }
    }
    let c = Cancellation::default();
    let mut b = budget(&c);
    let mut values = (0..257u64).rev().collect::<Vec<_>>();
    b.sort(&mut values, |a, z, b| {
        b.visit(1)?;
        Ok(a.cmp(z))
    })
    .unwrap();
    assert_eq!(values, (0..257).collect::<Vec<_>>());
    assert!(b.steps < 5000);
    let mut b = budget(&c);
    b.maximum_steps = 3;
    assert_eq!(b.compare(b"aaaa", b"aaab"), Err(Failure::Steps));
}

#[test]
fn long_memory_root_metadata_has_exact_admission() {
    let mut h = Host::memory();
    let g = h
        .grant(Request {
            file_policy: None,
            provider: None,
            name: "long-root".into(),
            kind: Kind::FileRead,
            root: Some(PathBuf::from("x".repeat(3000))),
            maximum: 1 << 20,
            persistence: Persistence::Written,
        })
        .unwrap();
    let c = Cancellation::default();
    let mut exact = budget(&c);
    exact.maximum_bytes = 2048 + 6000;
    assert_eq!(
        h.file_info(g, "", &mut exact).unwrap().kind,
        EntryKind::Directory
    );
    assert_eq!(exact.bytes, 8048);
    for limit in [2048, 8047] {
        let mut below = budget(&c);
        below.maximum_bytes = limit;
        assert_eq!(h.file_info(g, "", &mut below), Err(Failure::Allocation));
    }
}

#[test]
fn long_descendant_move_refuses_before_namespace_or_root_changes() {
    fn fixture() -> (Host, Grant, Grant, Grant, Vec<String>) {
        let mut h = Host::memory();
        let request = |kind| Request {
            file_policy: Some(Policy {
                maximum_entries: 32,
                remove: true,
            }),
            provider: None,
            name: format!("{kind:?}"),
            kind,
            root: None,
            maximum: 1 << 20,
            persistence: Persistence::Written,
        };
        let w = h.grant(request(Kind::FileWrite)).unwrap();
        let mut rr = request(Kind::FileRead);
        rr.file_policy.as_mut().unwrap().remove = false;
        let r = h.grant(rr).unwrap();
        let mut paths = Vec::new();
        for n in 0..3 {
            let folder = format!("source/{n}{}/{}", "x".repeat(250), "y".repeat(250));
            h.seed_directory(w, &folder).unwrap();
            let file = format!("{folder}/{}", "z".repeat(250));
            h.seed(w, &file, b"preserve".to_vec()).unwrap();
            paths.push(file);
        }
        let narrowed = h.narrow_file(r, "source", Kind::FileRead).unwrap();
        (h, w, r, narrowed, paths)
    }
    let c = Cancellation::default();
    // Locate the admission boundary using fresh, identical namespaces.
    let (mut low, mut high) = (0, 200_000);
    while low < high {
        let mid = low + (high - low) / 2;
        let (mut h, w, r, narrow, paths) = fixture();
        let mut b = budget(&c);
        b.maximum_bytes = mid;
        match h.file_change(w, "source", Some("destination"), Change::Move, &mut b) {
            Ok(_) => high = mid,
            Err(Failure::Allocation) => {
                for p in &paths {
                    assert_eq!(h.read(r, p).unwrap(), b"preserve");
                    assert_eq!(
                        h.read(narrow, p.strip_prefix("source/").unwrap()).unwrap(),
                        b"preserve"
                    );
                }
                assert!(matches!(
                    h.file_info(r, "destination", &mut budget(&c)),
                    Err(Failure::Domain(Issue::Missing))
                ));
                low = mid + 1;
            }
            e => panic!("unexpected admission result {e:?}"),
        }
    }
    let (mut h, w, r, narrow, paths) = fixture();
    let mut b = budget(&c);
    b.maximum_bytes = low;
    h.file_change(w, "source", Some("destination"), Change::Move, &mut b)
        .unwrap();
    for p in paths {
        let suffix = p.strip_prefix("source/").unwrap();
        assert_eq!(
            h.read(r, &format!("destination/{suffix}")).unwrap(),
            b"preserve"
        );
        assert_eq!(h.read(narrow, suffix).unwrap(), b"preserve");
    }
}
