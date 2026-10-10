#![cfg(unix)]
use rava_host::{extensions::ResourceRef, files::*, io::*, transport::Cancellation, *};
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
fn reader(h: &mut Host, r: Grant, p: &str) -> ResourceRef {
    h.open_file_reader(r, p, 1, &mut budget(&Cancellation::default()))
        .unwrap()
        .unwrap()
}
fn writer(h: &mut Host, w: Grant, p: &str) -> ResourceRef {
    h.open_file_writer(w, p, 1, &mut budget(&Cancellation::default()))
        .unwrap()
        .unwrap()
}
fn write(h: &Host, w: ResourceRef, b: &[u8]) -> std::result::Result<(), WriteStop> {
    h.write_bytes(
        w,
        1,
        b,
        Ok(EffectiveWait::Unbounded),
        &Cancellation::default(),
    )
    .unwrap()
}
fn flush(h: &Host, w: ResourceRef) -> std::result::Result<DomainValue, FlushStop> {
    h.flush_writer(w, 1, Ok(EffectiveWait::Unbounded), &Cancellation::default())
        .unwrap()
}
fn receipt(value: DomainValue) -> Receipt {
    if let DomainValue::FileReceipt(receipt) = value {
        *receipt
    } else {
        panic!("wrong receipt")
    }
}
#[test]
fn stream_publication_is_create_only_repeatable_and_immutable() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        let stream = writer(&mut h, w, "file");
        write(&h, stream, b"abcdefghij").unwrap();
        assert_eq!(h.read(r, "file"), Err(ReadIssue::Missing));
        let a = receipt(flush(&h, stream).unwrap());
        assert_eq!(
            (
                a.byte_count,
                a.content_hash.as_str(),
                a.persistence,
                a.atomic
            ),
            (10, hash(b"abcdefghij").as_str(), Persistence::Written, true)
        );
        assert_eq!(receipt(flush(&h, stream).unwrap()), a);
        assert_eq!(
            write(&h, stream, b"late").unwrap_err().reason,
            IoStop::Closed
        );
        assert!(write(&h, stream, b"").is_ok());
        h.close_resource(stream, 1).unwrap().unwrap();
        assert_eq!(h.read(r, "file").unwrap(), b"abcdefghij");
        assert!(h.close_resource(stream, 1).is_err());
        let stream = reader(&mut h, r, "file");
        let mut all = Vec::new();
        while let Some(bytes) = h
            .read_bytes(
                stream,
                1,
                Some(4),
                Ok(EffectiveWait::Unbounded),
                &Cancellation::default(),
            )
            .unwrap()
            .unwrap()
        {
            all.extend(bytes);
        }
        assert_eq!(all, b"abcdefghij");
        h.close_resource(stream, 1).unwrap().unwrap();
    }
}
#[test]
fn closing_or_faulting_discards_a_stage_and_keeps_spent_quota() {
    for memory in [false, true] {
        let (root, mut h, r, w) = setup(memory, Persistence::Written, 6);
        let a = writer(&mut h, w, "first");
        write(&h, a, b"abcd").unwrap();
        assert_eq!(
            h.close_resource(a, 1).unwrap(),
            Err(DomainValue::FileClose("unflushed"))
        );
        assert_eq!(h.read(r, "first"), Err(ReadIssue::Missing));
        let b = writer(&mut h, w, "second");
        let stop = write(&h, b, b"WXYZ").unwrap_err();
        assert_eq!(stop.accepted, 2);
        assert_eq!(stop.uncertain, 0);
        assert!(matches!(
            stop.reason,
            IoStop::Domain(DomainValue::FileWrite(WriteIssue::TooLarge))
        ));
        assert_eq!(receipt(flush(&h, b).unwrap()).byte_count, 2);
        h.close_resource(b, 1).unwrap().unwrap();
        assert_eq!(h.read(r, "second").unwrap(), b"WX");
        let c = writer(&mut h, w, "discard");
        h.end_io_task(1);
        assert!(h.close_resource(c, 1).is_err());
        assert_eq!(h.read(r, "discard"), Err(ReadIssue::Missing));
        assert!(std::fs::read_dir(&root.0).unwrap().all(|p| {
            !p.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".rava-stage-")
        }));
    }
}
#[test]
fn waits_cancel_revocation_and_task_checks_precede_driver_effects() {
    for memory in [false, true] {
        let (_root, mut h, _r, w) = setup(memory, Persistence::Written, 64);
        h.file_change(
            w,
            "folder",
            None,
            Change::Create,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
        let n = h.narrow_file(w, "folder", Kind::FileWrite).unwrap();
        let stream = writer(&mut h, n, "file");
        for wait in [
            EffectiveWait::Immediate,
            EffectiveWait::Until(std::time::Instant::now() + Duration::from_secs(1)),
        ] {
            assert_eq!(
                h.write_bytes(stream, 1, b"x", Ok(wait), &Cancellation::default())
                    .unwrap()
                    .unwrap_err()
                    .reason,
                IoStop::UnsupportedWait
            );
            assert_eq!(
                h.flush_writer(stream, 1, Ok(wait), &Cancellation::default())
                    .unwrap()
                    .unwrap_err()
                    .reason,
                IoStop::UnsupportedWait
            );
        }
        let c = Cancellation::default();
        c.cancel();
        assert_eq!(
            h.write_bytes(stream, 1, b"x", Ok(EffectiveWait::Unbounded), &c)
                .unwrap()
                .unwrap_err()
                .reason,
            IoStop::Cancelled
        );
        assert!(
            h.write_bytes(stream, 2, b"x", Ok(EffectiveWait::Unbounded), &c)
                .is_err()
        );
        h.revoke(w).unwrap();
        assert_eq!(write(&h, stream, b"").unwrap_err().reason, IoStop::Denied);
        assert_eq!(flush(&h, stream).unwrap_err().reason, IoStop::Denied);
        h.close_resource_cancellable(stream, 1, &c)
            .unwrap()
            .unwrap();
    }
}
#[test]
fn publication_failure_retains_exact_durability_and_freezes_content() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Durable, 64);
        h.inject(Fault::SyncDirectory).unwrap();
        let stream = writer(&mut h, w, "file");
        write(&h, stream, b"data").unwrap();
        let failure = flush(&h, stream).unwrap_err();
        assert!(matches!(
            failure.reason,
            IoStop::Domain(DomainValue::FileWrite(WriteIssue::UnsupportedGuarantee))
        ));
        let completed = receipt(failure.completed.unwrap());
        assert_eq!(completed.persistence, Persistence::Written);
        assert_eq!(h.read(r, "file").unwrap(), b"data");
        assert_eq!(
            write(&h, stream, b"more").unwrap_err().reason,
            IoStop::Closed
        );
        assert_eq!(
            receipt(flush(&h, stream).unwrap()).persistence,
            Persistence::Durable
        );
        h.close_resource(stream, 1).unwrap().unwrap();
        assert_eq!(h.read(r, "file").unwrap(), b"data");
    }
}
#[test]
fn publication_refuses_an_existing_destination_and_discards_only_the_stage() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        let stream = writer(&mut h, w, "file");
        write(&h, stream, b"new").unwrap();
        h.save(w, "file", b"original", None).unwrap();
        assert!(matches!(
            flush(&h, stream).unwrap_err().reason,
            IoStop::Domain(DomainValue::FileWrite(WriteIssue::AlreadyExists))
        ));
        assert_eq!(
            h.close_resource(stream, 1).unwrap(),
            Err(DomainValue::FileClose("unflushed"))
        );
        assert_eq!(h.read(r, "file").unwrap(), b"original");
    }
}
#[test]
fn live_stage_lease_prevents_wider_grant_ancestor_moves_and_core_replacement() {
    for memory in [false, true] {
        let (root, mut h, _r, w) = setup(memory, Persistence::Written, 64);
        h.file_change(
            w,
            "folder",
            None,
            Change::Create,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
        let n = h.narrow_file(w, "folder", Kind::FileWrite).unwrap();
        let stream = writer(&mut h, n, "file");
        let mut fork = h.fork_task().unwrap();
        assert_eq!(
            fork.file_change(
                w,
                "folder",
                Some("moved"),
                Change::Move,
                &mut budget(&Cancellation::default())
            )
            .unwrap_err(),
            Failure::Domain(Issue::Denied)
        );
        if !memory {
            let stage = std::fs::read_dir(root.0.join("folder"))
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .to_string();
            assert_eq!(
                fork.save(n, &stage, b"replacement", Some(&hash(b""))),
                Err(WriteIssue::Denied)
            );
        }
        h.close_resource(stream, 1).unwrap().unwrap();
        fork.file_change(
            w,
            "folder",
            Some("moved"),
            Change::Move,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
    }
}
#[test]
fn forks_before_first_file_open_share_the_resource_table() {
    let (_root, mut h, r, w) = setup(true, Persistence::Written, 64);
    let fork = h.fork_task().unwrap();
    let stream = writer(&mut h, w, "file");
    write(&fork, stream, b"shared").unwrap();
    flush(&fork, stream).unwrap();
    fork.close_resource(stream, 1).unwrap().unwrap();
    assert_eq!(h.read(r, "file").unwrap(), b"shared");
}
#[test]
fn injected_read_and_close_failures_keep_the_typed_domain() {
    for memory in [false, true] {
        let (_root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        h.save(w, "file", b"abcdef", None).unwrap();
        h.inject(Fault::ReadAfter(3)).unwrap();
        let stream = reader(&mut h, r, "file");
        assert_eq!(
            h.read_bytes(
                stream,
                1,
                Some(4),
                Ok(EffectiveWait::Unbounded),
                &Cancellation::default()
            )
            .unwrap()
            .unwrap(),
            Some(b"abc".to_vec())
        );
        assert!(matches!(
            h.read_bytes(
                stream,
                1,
                Some(4),
                Ok(EffectiveWait::Unbounded),
                &Cancellation::default()
            )
            .unwrap()
            .unwrap_err()
            .reason,
            IoStop::Domain(DomainValue::FileRead(ReadIssue::Interrupted(_)))
        ));
        h.close_resource(stream, 1).unwrap().unwrap();
        h.inject(Fault::Close).unwrap();
        let stream = reader(&mut h, r, "file");
        assert_eq!(
            h.close_resource(stream, 1).unwrap(),
            Err(DomainValue::FileClose("file-close"))
        );
        assert!(h.close_resource(stream, 1).is_err());
    }
}

#[test]
fn guard_exhaustion_refuses_effects_and_reserved_cleanup_still_settles() {
    if std::env::var_os("RAVA_FILES_IO_GUARD_FULL_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "guard_exhaustion_refuses_effects_and_reserved_cleanup_still_settles",
                "--exact",
                "--nocapture",
                "--test-threads",
                "1",
            ])
            .env("RAVA_FILES_IO_GUARD_FULL_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let (root, mut h, r, w) = setup(false, Persistence::Written, 64);
    let stream = writer(&mut h, w, "file");
    let guard = rava_host::process_guard::ProcessGuard::local().unwrap();
    let mut tickets = Vec::new();
    while let Ok(ticket) = guard.reserve(Duration::from_secs(2)) {
        tickets.push(ticket);
    }
    assert_eq!(
        h.open_file_writer(w, "other", 1, &mut budget(&Cancellation::default())),
        Err(Failure::GuardUnavailable)
    );
    let fault = IoFault(rava_host::extensions::Refusal::GuardUnavailable);
    assert_eq!(
        h.write_bytes(
            stream,
            1,
            b"never",
            Ok(EffectiveWait::Unbounded),
            &Cancellation::default()
        ),
        Err(fault)
    );
    assert_eq!(
        h.flush_writer(
            stream,
            1,
            Ok(EffectiveWait::Unbounded),
            &Cancellation::default()
        ),
        Err(fault)
    );
    assert_eq!(h.close_resource(stream, 1), Err(fault));
    assert!(write(&h, stream, b"").is_ok());
    h.end_io_task(1);
    for ticket in tickets {
        ticket.settle();
    }
    assert!(std::fs::read_dir(&root.0).unwrap().next().is_none());
    assert_eq!(h.read(r, "file"), Err(ReadIssue::Missing));
    assert_eq!(
        h.save(w, "all-quota", &[0; 64], None).unwrap().byte_count,
        64
    );
}

#[test]
fn existing_files_and_directories_are_refused_before_staging() {
    for memory in [false, true] {
        let (root, mut h, r, w) = setup(memory, Persistence::Written, 64);
        h.save(w, "existing", b"old", None).unwrap();
        h.file_change(
            w,
            "directory",
            None,
            Change::Create,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
        for path in ["existing", "directory"] {
            assert_eq!(
                h.open_file_writer(w, path, 1, &mut budget(&Cancellation::default())),
                Ok(Err(WriteIssue::AlreadyExists))
            );
        }
        assert_eq!(h.read(r, "existing").unwrap(), b"old");
        assert!(std::fs::read_dir(&root.0).unwrap().all(|p| {
            !p.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".rava-stage-")
        }));
    }
}
#[test]
fn concurrent_opens_reserve_directions_and_count_nonfile_adapters() {
    let (_root, mut h, r, w) = setup(true, Persistence::Written, 64);
    let mut policy = h.io_work().unwrap().clone();
    policy.io_directions_per_task = 2;
    h.install_io_work(policy).unwrap();
    h.install_test_io().unwrap();
    let test_reader = h.memory_reader(1, vec![], 1, None).unwrap();
    h.save(w, "input", b"old", None).unwrap();
    let ready = std::sync::Arc::new(std::sync::Barrier::new(3));
    let mut workers = Vec::new();
    for n in 0..2 {
        let mut child = h.fork_task().unwrap();
        let ready = ready.clone();
        workers.push(std::thread::spawn(move || {
            ready.wait();
            child.open_file_writer(
                w,
                &format!("output{n}"),
                1,
                &mut budget(&Cancellation::default()),
            )
        }));
    }
    ready.wait();
    let outcomes = workers
        .into_iter()
        .map(|w| w.join().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes.iter().filter(|x| matches!(x, Ok(Ok(_)))).count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|x| **x == Err(Failure::Directions))
            .count(),
        1
    );
    assert_eq!(
        h.open_file_reader(r, "input", 1, &mut budget(&Cancellation::default())),
        Err(Failure::Directions)
    );
    for token in outcomes
        .into_iter()
        .filter_map(|x| x.ok().and_then(|y| y.ok()))
    {
        h.close_resource(token, 1).unwrap().unwrap();
    }
    let file_reader = reader(&mut h, r, "input");
    h.close_resource(file_reader, 1).unwrap().unwrap();
    h.close_resource(test_reader, 1).unwrap().unwrap();
}
#[test]
fn core_save_and_files_change_admit_lease_lookup_before_effects() {
    let (_root, mut h, r, w) = setup(true, Persistence::Written, 64);
    let stream = writer(&mut h, w, "staged");
    let c = Cancellation::default();
    let mut limited = budget(&c);
    limited.maximum_steps = 0;
    assert_eq!(
        h.save_in_task_bounded(w, "new", b"data", None, None, &mut limited),
        Err(Failure::Steps)
    );
    assert_eq!(h.read(r, "new"), Err(ReadIssue::Missing));
    let mut limited = budget(&c);
    limited.maximum_bytes = 1;
    assert_eq!(
        h.save_in_task_bounded(w, "new", b"data", None, None, &mut limited),
        Err(Failure::Allocation)
    );
    assert_eq!(h.read(r, "new"), Err(ReadIssue::Missing));
    h.close_resource(stream, 1).unwrap().unwrap();
}

#[test]
fn equivalent_memory_root_spellings_preserve_ownership_protection() {
    for root in ["/sandbox/", "/sandbox/./", "sandbox/."] {
        let mut h = Host::memory();
        h.install_io_work(IOWorkPolicy::release(Duration::from_secs(2)).unwrap())
            .unwrap();
        let w = h
            .grant(Request {
                file_policy: Some(Policy {
                    maximum_entries: 64,
                    remove: true,
                }),
                provider: None,
                name: "writer".into(),
                kind: Kind::FileWrite,
                root: Some(PathBuf::from(root)),
                maximum: 64,
                persistence: Persistence::Written,
            })
            .unwrap();
        h.file_change(
            w,
            "folder",
            None,
            Change::Create,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
        let narrow = h.narrow_file(w, "folder", Kind::FileWrite).unwrap();
        let stream = writer(&mut h, narrow, "file");
        for action in [Change::Move, Change::RemoveTree, Change::RemoveEmpty] {
            assert_eq!(
                h.file_change(
                    w,
                    "folder",
                    Some("moved"),
                    action,
                    &mut budget(&Cancellation::default())
                )
                .unwrap_err(),
                Failure::Domain(Issue::Denied),
                "root {root}"
            );
        }
        h.close_resource(stream, 1).unwrap().unwrap();
        h.file_change(
            w,
            "folder",
            Some("moved"),
            Change::Move,
            &mut budget(&Cancellation::default()),
        )
        .unwrap();
    }
}
#[test]
fn test_adapters_observe_file_direction_limits_and_roll_back_partial_pipes() {
    let (_root, mut h, _r, w) = setup(true, Persistence::Written, 64);
    let mut policy = h.io_work().unwrap().clone();
    policy.io_directions_per_task = 1;
    h.install_io_work(policy).unwrap();
    h.install_test_io().unwrap();
    let file = writer(&mut h, w, "file");
    assert!(h.memory_reader(1, vec![], 1, None).is_err());
    assert!(h.memory_pipe(1, 1, 1).is_err());
    h.close_resource(file, 1).unwrap().unwrap();
    assert!(h.memory_pipe(1, 1, 1).is_err());
    let file = writer(&mut h, w, "again");
    h.close_resource(file, 1).unwrap().unwrap();
}
