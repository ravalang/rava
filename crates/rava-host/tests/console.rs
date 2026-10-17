use rava_host::{
    console::{Channel, ConsoleActions, Issue, TerminalInfo},
    extensions::ResourceRef,
    files::Budget,
    io::{DomainValue, IoStop},
    transport::Cancellation,
    *,
};
fn budget(c: &Cancellation) -> Budget<'_> {
    Budget {
        maximum_entries: usize::MAX,
        maximum_bytes: 8 << 20,
        maximum_steps: 100_000,
        entries: 0,
        bytes: 0,
        retained_metadata: 0,
        steps: 0,
        cancellation: c,
        active: Vec::new(),
    }
}
fn request(name: &str, maximum: usize) -> Request {
    Request {
        name: name.into(),
        kind: Kind::Console,
        root: None,
        maximum,
        persistence: Persistence::Written,
        provider: None,
        file_policy: None,
    }
}
fn setup(input: &[u8], maximum: usize) -> (Host, Grant, std::sync::Arc<console::MemoryConsole>) {
    let mut h = Host::memory();
    let fixture = h
        .install_console_memory(
            input.to_vec(),
            [
                TerminalInfo {
                    terminal: true,
                    columns: Some(93),
                },
                TerminalInfo::default(),
                TerminalInfo::default(),
            ],
        )
        .unwrap();
    h.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let g = h.grant(request("terminal", maximum)).unwrap();
    (h, g, fixture)
}
/// A launch policy's console grant with `actions`.
fn policy_setup(
    input: &[u8],
    maximum: usize,
    actions: ConsoleActions,
) -> (Host, Grant, std::sync::Arc<console::MemoryConsole>) {
    let mut h = Host::memory();
    let fixture = h
        .install_console_memory(input.to_vec(), [TerminalInfo::default(); 3])
        .unwrap();
    h.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let mut selections = LaunchSelections::from(vec![request("terminal", maximum)]);
    selections.console.insert("terminal".into(), actions);
    let g = h.install_selections(selections).unwrap()[0];
    (h, g, fixture)
}
fn open(h: &Host, g: Grant, c: Channel) -> ResourceRef {
    h.open_console(g, c, 1, &mut budget(&Cancellation::default()))
        .unwrap()
        .unwrap()
}
#[test]
fn test_io_registration_preserves_console_acquisition_and_transfers() {
    let (mut h, g, fixture) = setup(b"input", 32);
    h.install_test_io().unwrap();
    assert!(h.has_test_io());
    let c = Cancellation::default();
    let reader = open(&h, g, Channel::Input);
    assert_eq!(
        h.read_bytes(reader, 1, Some(5), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(b"input".to_vec())
    );
    h.close_resource(reader, 1).unwrap().unwrap();
    for channel in [Channel::Output, Channel::Error] {
        let writer = open(&h, g, channel);
        // Console stream operations check that a stream belongs to a console grant.
        assert_eq!(h.stream_grant_kind(writer), Some("Console"));
        h.write_bytes(writer, 1, b"output", Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap();
        assert_eq!(fixture.output(channel), b"output");
        h.close_resource(writer, 1).unwrap().unwrap();
        assert_eq!(
            h.stream_grant_kind(writer),
            None,
            "a closed stream names no grant"
        );
    }
}
#[test]
fn raw_input_preserves_invalid_utf8_and_sticky_eof() {
    let (h, g, _) = setup(b"a\xff\n", 8);
    let c = Cancellation::default();
    let reader = open(&h, g, Channel::Input);
    assert_eq!(
        h.console_terminal(g, Channel::Input, &mut budget(&c))
            .unwrap()
            .unwrap(),
        TerminalInfo {
            terminal: true,
            columns: Some(93)
        }
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(0), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::InvalidLimit
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(2), Ok(EffectiveWait::Immediate), &c)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::UnsupportedWait
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(2), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(vec![b'a', 255])
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(2), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(vec![b'\n'])
    );
    for _ in 0..2 {
        assert_eq!(
            h.read_bytes(reader, 1, Some(2), Ok(EffectiveWait::Unbounded), &c)
                .unwrap()
                .unwrap(),
            None
        );
    }
    h.close_resource(reader, 1).unwrap().unwrap();
    assert!(h.close_resource(reader, 1).is_err());
}
#[test]
fn quota_prefix_repeated_flush_and_cross_channel_spending_are_exact() {
    let (h, g, fixture) = setup(b"ab", 3);
    let c = Cancellation::default();
    let output = open(&h, g, Channel::Output);
    let stopped = h
        .write_bytes(output, 1, b"12345", Ok(EffectiveWait::Unbounded), &c)
        .unwrap()
        .unwrap_err();
    assert_eq!((stopped.accepted, stopped.uncertain), (3, 0));
    assert_eq!(
        stopped.reason,
        IoStop::Domain(DomainValue::Console(Issue::TooLarge))
    );
    assert_eq!(fixture.output(Channel::Output), b"123");
    for _ in 0..2 {
        assert_eq!(
            h.flush_writer(output, 1, Ok(EffectiveWait::Unbounded), &c)
                .unwrap()
                .unwrap(),
            DomainValue::ConsoleReceipt(3)
        );
    }
    let input = open(&h, g, Channel::Input);
    assert_eq!(
        h.read_bytes(input, 1, Some(1), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Domain(DomainValue::Console(Issue::TooLarge))
    );
    h.close_resource(input, 1).unwrap().unwrap();
    h.close_resource(output, 1).unwrap().unwrap();
    let second = open(&h, g, Channel::Error);
    assert_eq!(
        h.write_bytes(second, 1, b"x", Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap_err()
            .accepted,
        0
    );
    h.close_resource(second, 1).unwrap().unwrap();
}
#[test]
fn leases_cross_grants_and_tasks_and_revocation_still_permits_close() {
    let (mut h, g, _) = setup(b"", 16);
    let other = h.grant(request("other", 16)).unwrap();
    let writer = open(&h, g, Channel::Output);
    let child = h.fork_task().unwrap();
    let c = Cancellation::default();
    assert_eq!(
        child
            .open_console(other, Channel::Output, 2, &mut budget(&c))
            .unwrap(),
        Err(Issue::Busy)
    );
    h.revoke(g).unwrap();
    assert_eq!(
        h.write_bytes(writer, 1, b"x", Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Denied
    );
    h.close_resource(writer, 1).unwrap().unwrap();
    let next = child
        .open_console(other, Channel::Output, 2, &mut budget(&c))
        .unwrap()
        .unwrap();
    child.close_resource(next, 2).unwrap().unwrap();
}
#[test]
fn cancelled_and_underfunded_acquisition_leave_the_channel_available() {
    let (h, g, _) = setup(b"", 16);
    let c = Cancellation::default();
    let mut b = budget(&c);
    b.maximum_bytes = 1;
    assert!(matches!(
        h.open_console(g, Channel::Error, 1, &mut b),
        Err(files::Failure::Allocation)
    ));
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(
        h.open_console(g, Channel::Error, 1, &mut budget(&cancelled))
            .is_err()
    );
    let writer = open(&h, g, Channel::Error);
    assert_eq!(
        h.write_bytes(writer, 1, b"x", Ok(EffectiveWait::Unbounded), &cancelled)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Cancelled
    );
    h.close_resource(writer, 1).unwrap().unwrap();
}
#[test]
fn fully_spent_input_quota_requires_eof_to_have_been_observed() {
    let (h, g, _) = setup(b"a", 1);
    let c = Cancellation::default();
    let reader = open(&h, g, Channel::Input);
    assert_eq!(
        h.read_bytes(reader, 1, Some(1), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(vec![b'a'])
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(1), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap_err()
            .reason,
        IoStop::Domain(DomainValue::Console(Issue::TooLarge))
    );
    h.close_resource(reader, 1).unwrap().unwrap();
}

#[test]
fn guarded_acquisition_and_terminal_query_refuse_before_descriptor_work() {
    const CHILD: &str = "RAVA_CONSOLE_GUARD_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "guarded_acquisition_and_terminal_query_refuse_before_descriptor_work",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let (h, g, _) = setup(&[], 8);
    let c = Cancellation::default();
    let guard = process_guard::ProcessGuard::local().unwrap();
    let mut tickets = Vec::new();
    while let Ok(ticket) = guard.reserve(RELEASE_CLEANUP_GRACE) {
        tickets.push(ticket);
    }
    assert_eq!(
        h.console_terminal(g, Channel::Output, &mut budget(&c)),
        Err(files::Failure::GuardUnavailable)
    );
    assert_eq!(
        h.open_console(g, Channel::Output, 1, &mut budget(&c)),
        Err(files::Failure::GuardUnavailable)
    );
    tickets.pop().unwrap().settle();
    assert_eq!(
        h.open_console(g, Channel::Output, 1, &mut budget(&c)),
        Err(files::Failure::GuardUnavailable)
    );
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        h.console_terminal(g, Channel::Output, &mut budget(&cancelled)),
        Err(files::Failure::Domain(files::Issue::Interrupted(_)))
    ));
    for ticket in tickets {
        ticket.settle();
    }
    assert_eq!(guard.reserved(), 0);
    let owner = open(&h, g, Channel::Output);
    h.close_resource(owner, 1).unwrap().unwrap();
    assert_eq!(guard.reserved(), 0);
}

#[test]
fn a_policy_grant_opens_only_the_channels_its_actions_name() {
    let c = Cancellation::default();
    let write_only = ConsoleActions {
        read: false,
        write: true,
    };
    let (h, g, _) = policy_setup(b"", 8, write_only);
    assert_eq!(
        h.open_console(g, Channel::Input, 1, &mut budget(&c))
            .unwrap(),
        Err(Issue::Denied)
    );
    assert_eq!(
        h.console_terminal(g, Channel::Input, &mut budget(&c))
            .unwrap(),
        Err(Issue::Denied)
    );
    for channel in [Channel::Output, Channel::Error] {
        assert!(
            h.console_terminal(g, channel, &mut budget(&c))
                .unwrap()
                .is_ok()
        );
        let writer = open(&h, g, channel);
        h.close_resource(writer, 1).unwrap().unwrap();
    }
    let read_only = ConsoleActions {
        read: true,
        write: false,
    };
    let (mut h, g, _) = policy_setup(b"", 8, read_only);
    for channel in [Channel::Output, Channel::Error] {
        assert_eq!(
            h.open_console(g, channel, 1, &mut budget(&c)).unwrap(),
            Err(Issue::Denied)
        );
        assert_eq!(
            h.console_terminal(g, channel, &mut budget(&c)).unwrap(),
            Err(Issue::Denied)
        );
    }
    let reader = open(&h, g, Channel::Input);
    h.close_resource(reader, 1).unwrap().unwrap();
    let limited = h.limit_console(g, 4).unwrap();
    assert_eq!(
        h.open_console(limited, Channel::Output, 1, &mut budget(&c))
            .unwrap(),
        Err(Issue::Denied),
        "a narrowed grant keeps its parent's actions"
    );
    let reader = open(&h, limited, Channel::Input);
    h.close_resource(reader, 1).unwrap().unwrap();
    let (h, g, _) = policy_setup(b"", 8, ConsoleActions::default());
    for channel in [Channel::Input, Channel::Output, Channel::Error] {
        assert_eq!(
            h.open_console(g, channel, 1, &mut budget(&c)).unwrap(),
            Err(Issue::Denied)
        );
    }
}

#[test]
fn a_policy_total_counts_written_bytes_only() {
    let (h, g, fixture) = policy_setup(b"abcdef", 3, ConsoleActions::BOTH);
    let c = Cancellation::default();
    let reader = open(&h, g, Channel::Input);
    assert_eq!(
        h.read_bytes(reader, 1, Some(6), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(b"abcdef".to_vec()),
        "reading standard input is not counted"
    );
    assert_eq!(
        h.read_bytes(reader, 1, Some(6), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        None
    );
    h.close_resource(reader, 1).unwrap().unwrap();
    let output = open(&h, g, Channel::Output);
    let stopped = h
        .write_bytes(output, 1, b"12345", Ok(EffectiveWait::Unbounded), &c)
        .unwrap()
        .unwrap_err();
    assert_eq!(stopped.accepted, 3);
    assert_eq!(
        stopped.reason,
        IoStop::Domain(DomainValue::Console(Issue::TooLarge))
    );
    assert_eq!(fixture.output(Channel::Output), b"123");
    h.close_resource(output, 1).unwrap().unwrap();
}

#[test]
fn limit_console_counts_written_bytes_only() {
    let (mut h, g, fixture) = setup(b"abcdefgh", 64);
    let limited = h.limit_console(g, 2).unwrap();
    let c = Cancellation::default();
    let reader = open(&h, limited, Channel::Input);
    assert_eq!(
        h.read_bytes(reader, 1, Some(8), Ok(EffectiveWait::Unbounded), &c)
            .unwrap()
            .unwrap(),
        Some(b"abcdefgh".to_vec())
    );
    h.close_resource(reader, 1).unwrap().unwrap();
    let output = open(&h, limited, Channel::Output);
    let stopped = h
        .write_bytes(output, 1, b"xyz", Ok(EffectiveWait::Unbounded), &c)
        .unwrap()
        .unwrap_err();
    assert_eq!(stopped.accepted, 2);
    assert_eq!(fixture.output(Channel::Output), b"xy");
    h.close_resource(output, 1).unwrap().unwrap();
    // The legacy root counted the eight bytes read and the two written against its 64.
    let rest = open(&h, g, Channel::Error);
    let stopped = h
        .write_bytes(rest, 1, &[b'.'; 60], Ok(EffectiveWait::Unbounded), &c)
        .unwrap()
        .unwrap_err();
    assert_eq!(stopped.accepted, 54);
    h.close_resource(rest, 1).unwrap().unwrap();
}
