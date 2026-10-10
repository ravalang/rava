//! The process settlement guard (Design 63 section 4; Design 112, WP06
//! increment 3). Work whose cleanup interval runs out unsettled stops the
//! process with status 1 after one fixed line on standard error; settled work
//! never does. Each stopping case runs in a child copy of this test binary.
use rava_host::process_guard::{GuardError, MAX_TICKETS, ProcessGuard, STALLED_LINE};
use std::{
    process::Command,
    time::{Duration, Instant},
};

const CHILD: &str = "RAVA_PROCESS_GUARD_CHILD";
const GRACE: Duration = Duration::from_millis(50);

/// Run one `child_` test of this binary in its own process.
fn child(name: &str) -> (Option<i32>, String, Duration) {
    let started = Instant::now();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture", "--test-threads", "1"])
        .env(CHILD, name)
        .output()
        .unwrap();
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
        started.elapsed(),
    )
}

fn selected(name: &str) -> bool {
    std::env::var(CHILD).as_deref() == Ok(name)
}

#[test]
fn child_cancelled_work_that_never_settles() {
    if !selected("child_cancelled_work_that_never_settles") {
        return;
    }
    let ticket = ProcessGuard::local().unwrap().reserve(GRACE).unwrap();
    ticket.cancel();
    std::thread::sleep(Duration::from_secs(20));
    unreachable!("the guard stops the process first");
}

#[test]
fn child_expired_deadline_with_a_dropped_ticket() {
    if !selected("child_expired_deadline_with_a_dropped_ticket") {
        return;
    }
    let ticket = ProcessGuard::local().unwrap().reserve(GRACE).unwrap();
    ticket.deadline(Instant::now());
    // Dropping does not establish settlement once the interval started.
    drop(ticket);
    std::thread::sleep(Duration::from_secs(20));
    unreachable!("the guard stops the process first");
}

#[test]
fn child_settled_work() {
    if !selected("child_settled_work") {
        return;
    }
    let guard = ProcessGuard::local().unwrap();
    let ticket = guard.reserve(GRACE).unwrap();
    ticket.cancel();
    ticket.settle();
    // A ticket dropped before its interval starts never arms the guard.
    let unstarted = guard.reserve(GRACE).unwrap();
    unstarted.deadline(Instant::now() + Duration::from_secs(3600));
    let quiet = guard.reserve(GRACE).unwrap();
    drop(quiet);
    unstarted.settle();
    std::thread::sleep(GRACE * 6);
    assert_eq!(guard.reserved(), 0);
}

#[test]
fn unsettled_work_stops_the_process_after_its_grace() {
    for name in [
        "child_cancelled_work_that_never_settles",
        "child_expired_deadline_with_a_dropped_ticket",
        "child_linked_cancellation_during_blocking_work",
        "child_observed_work_unwinds_without_settlement",
    ] {
        let (status, stderr, elapsed) = child(name);
        assert_eq!(status, Some(1), "{name}: {stderr}");
        assert!(
            stderr.ends_with(std::str::from_utf8(STALLED_LINE).unwrap()),
            "{name}: {stderr}"
        );
        assert!(elapsed < Duration::from_secs(15), "{name}: {elapsed:?}");
    }
}

#[test]
fn settled_work_never_stops_the_process() {
    let (status, stderr, _) = child("child_settled_work");
    assert_eq!(status, Some(0), "{stderr}");
    assert!(!stderr.contains(std::str::from_utf8(STALLED_LINE).unwrap()));
}

#[test]
fn the_ticket_table_is_bounded_and_reused() {
    let guard = ProcessGuard::local().unwrap();
    let before = guard.reserved();
    let mut tickets = Vec::new();
    loop {
        match guard.reserve(GRACE) {
            Ok(ticket) => tickets.push(ticket),
            Err(error) => {
                assert_eq!(error, GuardError::Full);
                break;
            }
        }
    }
    assert_eq!(tickets.len() + before, MAX_TICKETS);
    let count = tickets.len();
    for ticket in tickets {
        ticket.settle();
    }
    assert_eq!(guard.reserved(), before);
    // Released slots are reused rather than growing the table.
    let again = (0..count)
        .map(|_| guard.reserve(GRACE).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(guard.reserved(), before + count);
    for ticket in again {
        ticket.settle();
    }
}

#[test]
fn child_linked_cancellation_during_blocking_work() {
    if !selected("child_linked_cancellation_during_blocking_work") {
        return;
    }
    let parent = rava_host::transport::Cancellation::default();
    let child = rava_host::transport::Cancellation::linked(vec![parent.clone()]);
    let ticket = ProcessGuard::local().unwrap().reserve(GRACE).unwrap();
    ticket.observe(&child);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        parent.cancel();
    });
    std::thread::sleep(Duration::from_secs(20));
    ticket.settle();
    unreachable!("linked cancellation must be observed during the blocked operation");
}
#[test]
fn child_observed_work_unwinds_without_settlement() {
    if !selected("child_observed_work_unwinds_without_settlement") {
        return;
    }
    let cancellation = rava_host::transport::Cancellation::default();
    let ticket = ProcessGuard::local().unwrap().reserve(GRACE).unwrap();
    ticket.observe(&cancellation);
    drop(ticket);
    std::thread::sleep(Duration::from_secs(20));
    unreachable!("unsettled observed work must not silently lose its watchdog");
}
