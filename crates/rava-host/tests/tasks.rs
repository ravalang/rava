use rava_host::tasks::*;
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering},
};
#[test]
fn admission_zero_and_empty_are_explicit() {
    let authority = TaskAuthority::new(2).unwrap();
    let called = AtomicUsize::new(0);
    for (count, max, stop) in [
        (2, 0, Stop::InvalidLimit),
        (0, 1, Stop::Completed),
        (1, 3, Stop::AdmissionDenied),
    ] {
        let b = run(
            authority.clone(),
            count,
            max,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            |_, _| {
                called.fetch_add(1, Ordering::SeqCst);
                Completion::Settled {
                    value: 0,
                    imperfect: false,
                }
            },
        );
        assert_eq!(b.stop, stop);
    }
    assert_eq!(called.load(Ordering::SeqCst), 0);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn actually_overlaps_and_preserves_submission_slots() {
    let authority = TaskAuthority::new(4).unwrap();
    let barrier = Barrier::new(4);
    let b = run(
        authority.clone(),
        4,
        4,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |i, _| {
            barrier.wait();
            std::thread::sleep(std::time::Duration::from_millis((3 - i) as u64 * 4));
            Completion::Settled {
                value: i * 3,
                imperfect: i == 1,
            }
        },
    );
    assert_eq!(b.stop, Stop::Completed);
    assert_eq!(authority.peak(), 4);
    for (i, v) in b.results.into_iter().enumerate() {
        assert!(
            matches!(v,Some(Completion::Settled{value,imperfect}) if value==i*3 && imperfect==(i==1))
        );
    }
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
    let settled: Vec<_> = b
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Settled)
        .map(|e| e.index)
        .collect();
    assert_ne!(settled, vec![0, 1, 2, 3]);
}
#[test]
fn stop_on_imperfect_leaves_indexed_unstarted_suffix() {
    let authority = TaskAuthority::new(1).unwrap();
    let b = run(
        authority,
        8,
        1,
        Policy::UntilImperfect,
        TaskLimits::default(),
        None,
        |i, _| Completion::Settled {
            value: i,
            imperfect: i == 2,
        },
    );
    assert_eq!(b.stop, Stop::Imperfect(2));
    assert!(b.results[..3].iter().all(Option::is_some));
    assert!(b.results[3..].iter().all(Option::is_none));
}
#[test]
fn nested_batch_under_one_worker_releases_parent_execution_permit() {
    let authority = TaskAuthority::new(1).unwrap();
    let b = run(
        authority.clone(),
        3,
        1,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |i, ctx| {
            let nested = run(
                authority.clone(),
                2,
                1,
                Policy::CollectAll,
                TaskLimits::default(),
                Some(&ctx),
                |j, _| Completion::Settled {
                    value: j,
                    imperfect: false,
                },
            );
            assert_eq!(nested.stop, Stop::Completed);
            assert_eq!(ctx.depth(), 1);
            Completion::Settled {
                value: i,
                imperfect: false,
            }
        },
    );
    assert_eq!(b.stop, Stop::Completed);
    assert_eq!(authority.peak(), 1);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn cancellation_closes_admission_and_retains_settled_work() {
    let authority = TaskAuthority::new(1).unwrap();
    let revoker = TaskRevoker::from(authority.clone());
    let b = run(
        authority.clone(),
        6,
        1,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |i, ctx| {
            if i == 1 {
                revoker.revoke();
                assert!(ctx.is_cancelled());
            }
            Completion::Settled {
                value: i,
                imperfect: false,
            }
        },
    );
    assert_eq!(b.stop, Stop::Cancelled);
    assert!(b.results[..2].iter().all(Option::is_some));
    assert!(b.results[2..].iter().all(Option::is_none));
    assert!(
        b.events
            .iter()
            .any(|e| e.kind == EventKind::CancellationAcknowledged)
    );
    assert_eq!(authority.active(), 0);
}
#[test]
fn host_fault_retains_results_and_has_finite_cleanup() {
    let authority = TaskAuthority::new(1).unwrap();
    let b = run(
        authority.clone(),
        4,
        1,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |i, ctx| {
            if i == 1 {
                ctx.external_started();
                Completion::Interrupted {
                    diagnostic: "test-host",
                    external: true,
                    cancelled: false,
                }
            } else {
                Completion::Settled {
                    value: i,
                    imperfect: false,
                }
            }
        },
    );
    assert_eq!(b.stop, Stop::HostInterruption("test-host"));
    assert!(matches!(
        b.results[0],
        Some(Completion::Settled { value: 0, .. })
    ));
    assert!(matches!(
        b.results[1],
        Some(Completion::Interrupted { external: true, .. })
    ));
    assert!(!authority.is_revoked());
    assert_eq!(authority.active(), 0);
}
#[test]
fn resident_depth_and_cleanup_limits_are_configurable() {
    let authority = TaskAuthority::new(2).unwrap();
    let limits = TaskLimits {
        resident_workers: 1,
        ..TaskLimits::default()
    };
    let b = run(
        authority.clone(),
        2,
        2,
        Policy::CollectAll,
        limits,
        None,
        |_, _| Completion::Settled {
            value: 0,
            imperfect: false,
        },
    );
    assert_eq!(b.stop, Stop::AdmissionDenied);
    let b = run(
        authority.clone(),
        1,
        1,
        Policy::CollectAll,
        TaskLimits {
            depth: 1,
            cleanup_steps: 2,
            ..limits
        },
        None,
        |_, ctx| {
            let b = run(
                authority.clone(),
                1,
                1,
                Policy::CollectAll,
                TaskLimits { depth: 1, ..limits },
                Some(&ctx),
                |_, _| Completion::Settled {
                    value: 0,
                    imperfect: false,
                },
            );
            assert_eq!(b.stop, Stop::AdmissionDenied);
            ctx.cancellation().cancel();
            assert!(ctx.checkpoint());
            assert!(ctx.checkpoint());
            assert!(!ctx.checkpoint());
            Completion::Settled {
                value: 0,
                imperfect: false,
            }
        },
    );
    assert_eq!(b.stop, Stop::Cancelled);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn repeated_batches_release_every_permit() {
    let authority = TaskAuthority::new(3).unwrap();
    for _ in 0..100 {
        let b = run(
            authority.clone(),
            7,
            3,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            |i, _| Completion::Settled {
                value: i,
                imperfect: i % 2 == 1,
            },
        );
        assert_eq!(b.stop, Stop::Completed);
        assert_eq!(authority.active(), 0);
        assert_eq!(authority.resident(), 0);
    }
}

fn grant(kind: rava_host::Kind, name: &str, maximum: usize) -> rava_host::Request {
    rava_host::Request {
        file_policy: None,
        kind,
        name: name.into(),
        maximum,
        root: None,
        provider: None,
        persistence: rava_host::Persistence::Written,
    }
}
#[test]
fn child_hosts_preserve_shared_state_quota_and_revocation() {
    use rava_host::{Host, Kind};
    let mut host = Host::memory();
    let state = host.grant(grant(Kind::State, "state", 2)).unwrap();
    let authority = host.grant(grant(Kind::TaskAuthority, "tasks", 2)).unwrap();
    let mut child = host.fork_task().unwrap();
    host.new_cell(state).unwrap();
    child.new_cell(state).unwrap();
    assert!(host.new_cell(state).is_err());
    child.release_cell(state);
    host.new_cell(state).unwrap();
    host.revoke(state).unwrap();
    assert!(child.validate(state, Kind::State).is_err());
    let revoker = host.task_revoker(authority).unwrap();
    revoker.revoke();
    assert!(child.task_authority(authority).is_err());
}
#[test]
fn child_file_writes_share_cumulative_allowance() {
    use rava_host::{Host, Kind, WriteIssue};
    let mut host = Host::memory();
    let mut request = grant(Kind::FileWrite, "files", 6);
    request.root = Some("root".into());
    let files = host.grant(request).unwrap();
    let mut child = host.fork_task().unwrap();
    host.save(files, "first", b"1234", None).unwrap();
    assert_eq!(
        child.save(files, "second", b"123", None).unwrap_err(),
        WriteIssue::TooLarge
    );
    child.save(files, "second", b"12", None).unwrap();
    assert_eq!(
        host.save(files, "third", b"1", None).unwrap_err(),
        WriteIssue::TooLarge
    );
}
#[test]
fn task_manifest_mapping_is_explicit() {
    let requests = rava_host::selections(
        "[grants.workers]\nkind='task'\nmaximum_tasks=3\n",
        std::path::Path::new("."),
        &["using=workers".into()],
        &[("using".into(), "TaskAuthority".into())],
    )
    .unwrap();
    assert_eq!(requests[0].kind, rava_host::Kind::TaskAuthority);
    assert_eq!(requests[0].maximum, 3);
}
#[test]
fn denied_huge_count_does_not_allocate_job_slots() {
    let authority = TaskAuthority::new(1).unwrap();
    let batch = run(
        authority,
        usize::MAX,
        0,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |_, _| Completion::Settled {
            value: (),
            imperfect: false,
        },
    );
    assert_eq!(batch.total, usize::MAX);
    assert!(batch.results.is_empty());
    assert_eq!(batch.stop, Stop::InvalidLimit);
}

#[test]
fn simultaneous_batches_share_the_same_global_worker_limit() {
    let authority = TaskAuthority::new(2).unwrap();
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let a = authority.clone();
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let b = run(
                    a,
                    20,
                    2,
                    Policy::CollectAll,
                    TaskLimits::default(),
                    None,
                    |i, _| {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        Completion::Settled {
                            value: i,
                            imperfect: false,
                        }
                    },
                );
                assert_eq!(b.stop, Stop::Completed);
            });
        }
    });
    assert_eq!(authority.peak(), 2);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn nested_saturated_parents_complete_or_report_resident_admission() {
    let authority = TaskAuthority::new(3).unwrap();
    let barrier = Barrier::new(3);
    let result = run(
        authority.clone(),
        3,
        3,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |_, context| {
            barrier.wait();
            let child = run(
                authority.clone(),
                3,
                3,
                Policy::CollectAll,
                TaskLimits::default(),
                Some(&context),
                |i, _| Completion::Settled {
                    value: i,
                    imperfect: false,
                },
            );
            assert_eq!(child.stop, Stop::Completed);
            Completion::Settled {
                value: (),
                imperfect: false,
            }
        },
    );
    assert_eq!(result.stop, Stop::Completed);
    assert_eq!(authority.peak(), 3);
    assert_eq!(authority.active(), 0);
}
#[test]
fn undersized_worker_stack_is_denied_before_spawn() {
    let authority = TaskAuthority::new(1).unwrap();
    let b: Batch<()> = run(
        authority,
        1,
        1,
        Policy::CollectAll,
        TaskLimits {
            stack_bytes: 65536,
            ..TaskLimits::default()
        },
        None,
        |_, _| panic!("must not run"),
    );
    assert_eq!(b.stop, Stop::AdmissionDenied);
    assert!(b.results.is_empty());
}
