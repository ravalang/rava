use rava_host::{
    time::{Failure, Issue},
    transport::Cancellation,
    *,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
fn setup(reading: Option<u64>) -> (Host, Grant) {
    let mut h = Host::memory();
    h.set_monotonic(reading).unwrap();
    let g = h
        .grant(Request {
            name: "clock".into(),
            kind: Kind::Clock,
            root: None,
            maximum: 1,
            persistence: Persistence::Accepted,
            provider: None,
            file_policy: None,
        })
        .unwrap();
    (h, g)
}
#[test]
fn virtual_waits_share_clock_without_rewinding() {
    let (mut h, g) = setup(Some(100));
    let c = Cancellation::default();
    let a = h.fork_task().unwrap();
    let b = h.fork_task().unwrap();
    let watch = h.stopwatch(g, &c).unwrap();
    a.timer_wait_for(g, Some(25), &c).unwrap();
    assert_eq!(h.elapsed(g, watch, &c), Ok(25));
    assert_eq!(b.timer_read(g, None), Ok(125));
    b.timer_wait_until(
        g,
        Deadline {
            domain: h.clock_domain(),
            instant: 110,
        },
        &c,
    )
    .unwrap();
    assert_eq!(h.timer_read(g, None), Ok(125));
    h.set_monotonic(Some(99)).unwrap();
    assert_eq!(a.elapsed(g, watch, &c), Err(Issue::Unavailable));
}
#[test]
fn schedules_skip_burst_exact_deadline_and_overflow() {
    let (mut h, g) = setup(Some(100));
    let c = Cancellation::default();
    let skip = h.schedule(g, Some(10), true, &c).unwrap();
    let burst = h.schedule(g, Some(10), false, &c).unwrap();
    h.set_monotonic(Some(135)).unwrap();
    let tick = h.next_tick(g, skip, &c).unwrap();
    assert_eq!(
        (tick.missed, tick.schedule.next, h.timer_read(g, None)),
        (3, 150, Ok(140))
    );
    let tick = h.next_tick(g, burst, &c).unwrap();
    assert_eq!(
        (tick.missed, tick.schedule.next, h.timer_read(g, None)),
        (0, 120, Ok(140))
    );
    h.set_monotonic(Some(110)).unwrap();
    let tick = h.next_tick(g, skip, &c).unwrap();
    assert_eq!((tick.missed, tick.schedule.next), (0, 120));
    assert_eq!(h.schedule(g, Some(0), false, &c), Err(Issue::InvalidLimit));
    h.set_monotonic(Some(i64::MAX as u64 - 5)).unwrap();
    assert_eq!(h.schedule(g, Some(6), false, &c), Err(Issue::InvalidLimit));
    let s = h.schedule(g, Some(5), true, &c).unwrap();
    assert_eq!(
        h.next_tick(g, s, &c),
        Err(Failure::Domain(Issue::InvalidLimit))
    );
    assert_eq!(h.timer_read(g, None), Ok(i64::MAX as u64 - 5));
}
#[test]
fn clock_authority_availability_range_and_cancel_precedence() {
    let (mut h, g) = setup(None);
    let c = Cancellation::default();
    c.cancel();
    assert_eq!(
        h.timer_wait_for(g, None, &c),
        Err(Failure::Domain(Issue::Unavailable))
    );
    h.set_monotonic(Some(0)).unwrap();
    assert_eq!(
        h.timer_wait_for(g, None, &c),
        Err(Failure::Domain(Issue::InvalidLimit))
    );
    assert_eq!(
        h.timer_wait_for(g, Some(0), &c),
        Err(Failure::Domain(Issue::Cancelled))
    );
    let (_, foreign) = setup(Some(0));
    assert_eq!(
        h.timer_wait_for(foreign, None, &c),
        Err(Failure::Domain(Issue::Denied))
    );
    let other = h.clock_domain() + 1;
    assert_eq!(
        h.timer_wait_until(
            g,
            Deadline {
                domain: other,
                instant: 0
            },
            &c
        ),
        Err(Failure::Domain(Issue::Denied))
    );
    h.revoke(g).unwrap();
    assert_eq!(
        h.timer_wait_for(g, None, &c),
        Err(Failure::Domain(Issue::Denied))
    );
}
fn real() -> (Host, Grant) {
    let mut h = Host::real();
    let g = h
        .grant(Request {
            name: "clock".into(),
            kind: Kind::Clock,
            root: None,
            maximum: 1,
            persistence: Persistence::Accepted,
            provider: None,
            file_policy: None,
        })
        .unwrap();
    (h, g)
}
#[test]
fn real_wait_cancels_and_revokes_promptly() {
    for revoked in [false, true] {
        let (mut h, g) = real();
        let worker = h.fork_task().unwrap();
        let c = Cancellation::default();
        let child = c.clone();
        let start = Instant::now();
        let thread =
            std::thread::spawn(move || worker.timer_wait_for(g, Some(5_000_000_000), &child));
        std::thread::sleep(Duration::from_millis(20));
        if revoked {
            h.revoke(g).unwrap();
        } else {
            c.cancel();
        }
        assert_eq!(
            thread.join().unwrap(),
            Err(Failure::Domain(if revoked {
                Issue::Denied
            } else {
                Issue::Cancelled
            }))
        );
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
#[test]
fn a_settled_wait_disarms_guard_before_waiting_for_scheduler_capacity() {
    use rava_host::tasks::{self, Completion, Policy, TaskAuthority, TaskLimits};
    // A subprocess would be stopped by the real guard if the timer's ticket
    // remained armed while its scheduler lease queued beyond cleanup grace.
    if std::env::var_os("RAVA_TIME_GUARD_CHILD").is_none() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("a_settled_wait_disarms_guard_before_waiting_for_scheduler_capacity")
            .env("RAVA_TIME_GUARD_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        );
        return;
    }
    let (mut host, g) = real();
    host.install_io_work(IOWorkPolicy::release(Duration::from_millis(40)).unwrap())
        .unwrap();
    let hosts = [host.fork_task().unwrap(), host.fork_task().unwrap()];
    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let authority = TaskAuthority::new(1).unwrap();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            tasks::run(
                authority.clone(),
                1,
                1,
                Policy::CollectAll,
                TaskLimits::default(),
                None,
                |_, context| {
                    let suspension = context.suspend();
                    started.store(true, Ordering::Release);
                    hosts[0]
                        .timer_wait_for(g, Some(30_000_000), &context.cancellation())
                        .unwrap();
                    finished.store(true, Ordering::Release);
                    drop(suspension);
                    Completion::Settled {
                        value: 0,
                        imperfect: false,
                    }
                },
            )
        });
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let second = tasks::run(
            authority.clone(),
            1,
            1,
            Policy::CollectAll,
            TaskLimits::default(),
            None,
            |_, _| {
                std::thread::sleep(Duration::from_millis(130));
                assert!(finished.load(Ordering::Acquire));
                Completion::Settled {
                    value: 1,
                    imperfect: false,
                }
            },
        );
        assert_eq!(second.stop, tasks::Stop::Completed);
        assert_eq!(first.join().unwrap().stop, tasks::Stop::Completed);
    });
}
#[test]
fn skipped_count_overflow_is_typed_and_preserves_the_clock() {
    if std::env::var_os("RAVA_TIME_OVERFLOW_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "skipped_count_overflow_is_typed_and_preserves_the_clock",
            ])
            .env("RAVA_TIME_OVERFLOW_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let (h, g) = setup(Some(u64::MAX));
    let s = time::Schedule {
        domain: h.clock_domain(),
        next: 0,
        interval: 1,
        skip: true,
    };
    let before = process_guard::ProcessGuard::local().unwrap().reserved();
    assert_eq!(
        h.next_tick(g, s, &Cancellation::default()),
        Err(Failure::Domain(Issue::InvalidLimit))
    );
    assert_eq!(h.timer_read(g, None), Ok(u64::MAX));
    assert_eq!(
        process_guard::ProcessGuard::local().unwrap().reserved(),
        before
    );
}
