//! Independent admission/settlement invariants against the already-built host crate.
use rava_host::tasks::*;
use std::sync::{
    Barrier,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

#[test]
fn simultaneous_batches_share_one_active_bound() {
    let authority = TaskAuthority::new(2).unwrap();
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let gate = Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            let a = authority.clone();
            let gate = &gate;
            let active = &active;
            let peak = &peak;
            scope.spawn(move || {
                gate.wait();
                let result = run(
                    a,
                    6,
                    2,
                    Policy::CollectAll,
                    TaskLimits::default(),
                    None,
                    |index, _| {
                        let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(2));
                        active.fetch_sub(1, Ordering::SeqCst);
                        Completion::Settled {
                            value: index,
                            imperfect: index == 2,
                        }
                    },
                );
                assert_eq!(result.stop, Stop::Completed);
                assert!(result.results.iter().all(Option::is_some));
            });
        }
    });
    assert!(peak.load(Ordering::SeqCst) <= 2);
    assert!(peak.load(Ordering::SeqCst) > 0);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn failfast_drains_started_sibling_without_admitting_suffix() {
    let authority = TaskAuthority::new(2).unwrap();
    let gate = Barrier::new(2);
    let result = run(
        authority.clone(),
        5,
        2,
        Policy::UntilImperfect,
        TaskLimits::default(),
        None,
        |index, _| {
            assert!(index < 2, "admitted after imperfect settlement");
            gate.wait();
            if index == 0 {
                while authority.active() > 1 {
                    std::thread::yield_now();
                }
            }
            Completion::Settled {
                value: index,
                imperfect: index == 1,
            }
        },
    );
    assert_eq!(result.stop, Stop::Imperfect(1));
    assert!(matches!(
        result.results[0],
        Some(Completion::Settled {
            value: 0,
            imperfect: false
        })
    ));
    assert!(matches!(
        result.results[1],
        Some(Completion::Settled {
            value: 1,
            imperfect: true
        })
    ));
    assert!(result.results[2..].iter().all(Option::is_none));
    assert_eq!(authority.active(), 0);
    assert!(!authority.is_revoked());
}
#[test]
fn saturated_parents_and_nested_children_complete() {
    let authority = TaskAuthority::new(2).unwrap();
    let gate = Barrier::new(2);
    let result = run(
        authority.clone(),
        2,
        2,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |outer, context| {
            gate.wait();
            let inner = run(
                authority.clone(),
                3,
                2,
                Policy::CollectAll,
                TaskLimits::default(),
                Some(&context),
                |index, _| Completion::Settled {
                    value: index,
                    imperfect: false,
                },
            );
            assert_eq!(inner.stop, Stop::Completed);
            assert!(inner.results.iter().all(Option::is_some));
            Completion::Settled {
                value: outer,
                imperfect: false,
            }
        },
    );
    assert_eq!(result.stop, Stop::Completed);
    assert_eq!(authority.peak(), 2);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn resident_exhaustion_keeps_parent_permit_reusable() {
    let authority = TaskAuthority::new(1).unwrap();
    let limits = TaskLimits {
        resident_workers: 1,
        ..TaskLimits::default()
    };
    for _ in 0..4 {
        let result = run(
            authority.clone(),
            1,
            1,
            Policy::CollectAll,
            limits,
            None,
            |_, context| {
                let inner: Batch<()> = run(
                    authority.clone(),
                    1,
                    1,
                    Policy::CollectAll,
                    limits,
                    Some(&context),
                    |_, _| panic!("resident bound admitted an impossible child"),
                );
                assert_eq!(inner.stop, Stop::AdmissionDenied);
                assert_eq!(authority.active(), 1);
                Completion::Settled {
                    value: 42,
                    imperfect: false,
                }
            },
        );
        assert_eq!(result.stop, Stop::Completed);
        assert_eq!(authority.active(), 0);
        assert_eq!(authority.resident(), 0);
    }
}
#[test]
fn nested_revocation_wakes_permit_waiters_and_drains_scope() {
    let authority = TaskAuthority::new(2).unwrap();
    let gate = Barrier::new(2);
    let children = Barrier::new(2);
    let result = run(
        authority.clone(),
        2,
        2,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |outer, context| {
            gate.wait();
            let inner = run(
                authority.clone(),
                3,
                1,
                Policy::CollectAll,
                TaskLimits::default(),
                Some(&context),
                |index, child| {
                    if index == 0 {
                        children.wait();
                        if outer == 0 {
                            authority.revoke();
                        } else {
                            while !authority.is_revoked() {
                                std::thread::yield_now();
                            }
                        }
                    }
                    Completion::Settled {
                        value: child.is_cancelled(),
                        imperfect: false,
                    }
                },
            );
            assert!(matches!(
                inner.stop,
                Stop::Cancelled | Stop::AdmissionDenied
            ));
            Completion::Settled {
                value: outer,
                imperfect: false,
            }
        },
    );
    assert_eq!(result.stop, Stop::Cancelled);
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn interruption_preserves_completed_prefix_and_external_state() {
    let authority = TaskAuthority::new(1).unwrap();
    let result = run(
        authority.clone(),
        4,
        1,
        Policy::CollectAll,
        TaskLimits::default(),
        None,
        |index, context| {
            if index == 1 {
                context.external_started();
                std::panic::resume_unwind(Box::new("simulated worker fault"));
            }
            Completion::Settled {
                value: 42,
                imperfect: false,
            }
        },
    );
    assert_eq!(result.stop, Stop::HostInterruption("task-panic"));
    assert!(matches!(
        result.results[0],
        Some(Completion::Settled { value: 42, .. })
    ));
    assert!(matches!(
        result.results[1],
        Some(Completion::Interrupted { external: true, .. })
    ));
    assert!(result.results[2..].iter().all(Option::is_none));
    assert!(!authority.is_revoked());
    assert_eq!(authority.active(), 0);
    assert_eq!(authority.resident(), 0);
}
#[test]
fn rejected_job_count_retains_total_without_allocating_slots() {
    let authority = TaskAuthority::new(1).unwrap();
    let limits = TaskLimits {
        jobs: 2,
        ..TaskLimits::default()
    };
    let result = run(
        authority,
        9,
        1,
        Policy::UntilImperfect,
        limits,
        None,
        |_, _| Completion::Settled {
            value: (),
            imperfect: false,
        },
    );
    assert_eq!(result.stop, Stop::AdmissionDenied);
    assert_eq!(result.total, 9);
    assert!(result.results.is_empty());
}
