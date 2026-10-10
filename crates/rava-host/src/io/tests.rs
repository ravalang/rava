use super::*;

fn host() -> Host {
    let mut host = Host::memory();
    host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    host.install_test_io().unwrap();
    host
}

const TASK: TaskId = 1;
const IMMEDIATE: Result<EffectiveWait, WaitIssue> = Ok(EffectiveWait::Immediate);
const UNBOUNDED: Result<EffectiveWait, WaitIssue> = Ok(EffectiveWait::Unbounded);

fn read(
    host: &Host,
    token: ResourceRef,
    maximum: usize,
    wait: Result<EffectiveWait, WaitIssue>,
) -> Result<Option<Vec<u8>>, ReadStop> {
    host.read_bytes(token, TASK, Some(maximum), wait, &Cancellation::default())
        .unwrap()
}

#[test]
fn the_registration_needs_the_policy_and_is_absent_until_installed() {
    let mut plain = Host::memory();
    assert!(plain.install_test_io().is_err());
    assert!(!plain.has_test_io());
    assert!(plain.memory_reader(TASK, b"x".to_vec(), 1, None).is_err());
    let mut real = Host::real();
    real.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    assert!(!real.has_test_io());
    assert!(real.memory_reader(TASK, b"x".to_vec(), 1, None).is_err());
    real.install_test_io().unwrap();
    assert!(real.has_test_io());
    let reader = real.memory_reader(TASK, b"x".to_vec(), 1, None).unwrap();
    assert_eq!(read(&real, reader, 1, IMMEDIATE), Ok(Some(b"x".to_vec())));
}

#[test]
fn reads_return_one_to_maximum_bytes_then_absent_at_the_end() {
    let host = host();
    let reader = host
        .memory_reader(TASK, b"abcdef".to_vec(), 4, None)
        .unwrap();
    // A zero or oversized maximum is InvalidLimit, even at the end.
    for maximum in [0, 1024 * 1024 + 1] {
        assert_eq!(
            read(&host, reader, maximum, IMMEDIATE),
            Err(ReadStop {
                reason: IoStop::InvalidLimit,
                content: Vec::new()
            })
        );
    }
    assert_eq!(read(&host, reader, 3, IMMEDIATE), Ok(Some(b"abc".to_vec())));
    assert_eq!(read(&host, reader, 8, IMMEDIATE), Ok(Some(b"def".to_vec())));
    assert_eq!(read(&host, reader, 8, IMMEDIATE), Ok(None));
    assert_eq!(read(&host, reader, 8, IMMEDIATE), Ok(None));
    assert_eq!(host.close_resource(reader, TASK).unwrap(), Ok(()));
    // A closed resource's token is stale.
    assert_eq!(
        host.read_bytes(reader, TASK, Some(1), IMMEDIATE, &Cancellation::default()),
        Err(IoFault(Refusal::Stale))
    );
}

#[test]
fn a_failing_read_returns_the_bytes_it_obtained_exactly_once() {
    let host = host();
    let reader = host
        .memory_reader(TASK, b"abcdef".to_vec(), 8, Some(4))
        .unwrap();
    assert_eq!(
        read(&host, reader, 8, IMMEDIATE),
        Err(ReadStop {
            reason: IoStop::Domain(DomainValue::Text("injected read failure".into())),
            content: b"abcd".to_vec()
        })
    );
    // The cursor moved past the returned bytes; they are never read again.
    assert_eq!(
        read(&host, reader, 8, IMMEDIATE).unwrap_err().content,
        Vec::<u8>::new()
    );
}

#[test]
fn a_pipe_carries_writes_and_reports_exact_progress() {
    let host = host();
    let (reader, writer) = host.memory_pipe(TASK, 4, 8).unwrap();
    let write = |content: &[u8], wait| {
        host.write_bytes(writer, TASK, content, wait, &Cancellation::default())
            .unwrap()
    };
    // Nothing written yet: Immediate cannot wait for input.
    assert_eq!(
        read(&host, reader, 8, IMMEDIATE).unwrap_err().reason,
        IoStop::WouldBlock
    );
    // An empty write succeeds before any wait.
    assert_eq!(write(b"", Err(WaitIssue::UnsupportedWait)), Ok(()));
    // A full queue accepts a prefix under Immediate; the rest is untouched.
    assert_eq!(
        write(b"hello", IMMEDIATE),
        Err(WriteStop {
            reason: IoStop::WouldBlock,
            accepted: 4,
            uncertain: 0
        })
    );
    assert_eq!(
        read(&host, reader, 8, IMMEDIATE),
        Ok(Some(b"hell".to_vec()))
    );
    assert_eq!(write(b"o", UNBOUNDED), Ok(()));
    assert_eq!(
        host.flush_writer(writer, TASK, IMMEDIATE, &Cancellation::default())
            .unwrap(),
        Ok(DomainValue::Text("5 bytes".into()))
    );
    // Closing the writer ends the input once the queue drains.
    assert_eq!(host.close_resource(writer, TASK).unwrap(), Ok(()));
    assert_eq!(read(&host, reader, 8, UNBOUNDED), Ok(Some(b"o".to_vec())));
    assert_eq!(read(&host, reader, 8, UNBOUNDED), Ok(None));
    assert_eq!(host.close_resource(reader, TASK).unwrap(), Ok(()));
}

#[test]
fn a_closed_reader_closes_its_pipe_for_the_writer() {
    let host = host();
    let (reader, writer) = host.memory_pipe(TASK, 4, 8).unwrap();
    assert_eq!(host.close_resource(reader, TASK).unwrap(), Ok(()));
    assert_eq!(
        host.write_bytes(writer, TASK, b"x", UNBOUNDED, &Cancellation::default())
            .unwrap(),
        Err(WriteStop {
            reason: IoStop::Closed,
            accepted: 0,
            uncertain: 0
        })
    );
    assert_eq!(host.close_resource(writer, TASK).unwrap(), Ok(()));
}

#[test]
fn revocation_denies_use_and_still_admits_close() {
    let host = host();
    let (reader, writer) = host.memory_pipe(TASK, 4, 8).unwrap();
    host.revoke_test_io().unwrap();
    assert_eq!(
        read(&host, reader, 1, IMMEDIATE),
        Err(ReadStop {
            reason: IoStop::Denied,
            content: Vec::new()
        })
    );
    assert_eq!(
        host.write_bytes(writer, TASK, b"x", IMMEDIATE, &Cancellation::default())
            .unwrap(),
        Err(WriteStop {
            reason: IoStop::Denied,
            accepted: 0,
            uncertain: 0
        })
    );
    assert_eq!(host.close_resource(reader, TASK).unwrap(), Ok(()));
    assert_eq!(host.close_resource(writer, TASK).unwrap(), Ok(()));
    // Nothing more can be acquired under the revoked grant.
    assert!(host.memory_reader(TASK, b"x".to_vec(), 1, None).is_err());
}

#[test]
fn tokens_belong_to_their_task_and_waits_are_checked_before_io() {
    let host = host();
    let (reader, writer) = host.memory_pipe(TASK, 4, 8).unwrap();
    assert_eq!(
        host.read_bytes(reader, 2, Some(1), IMMEDIATE, &Cancellation::default()),
        Err(IoFault(Refusal::WrongTask))
    );
    for (issue, reason) in [
        (WaitIssue::InvalidLimit, IoStop::InvalidLimit),
        (WaitIssue::UnsupportedWait, IoStop::UnsupportedWait),
    ] {
        assert_eq!(
            read(&host, reader, 1, Err(issue)).unwrap_err().reason,
            reason
        );
    }
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        host.write_bytes(writer, TASK, b"x", UNBOUNDED, &cancelled)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Cancelled
    );
    // A deadline that passes while a read waits ends it.
    let soon = Ok(EffectiveWait::Until(
        Instant::now() + Duration::from_millis(30),
    ));
    assert_eq!(
        read(&host, reader, 1, soon).unwrap_err().reason,
        IoStop::DeadlineExceeded
    );
    // A cancellation requested while a read waits ends it.
    let waiting = Cancellation::default();
    let later = waiting.clone();
    let canceller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        later.cancel();
    });
    assert_eq!(
        host.read_bytes(reader, TASK, Some(1), UNBOUNDED, &waiting)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Cancelled
    );
    canceller.join().unwrap();
}
