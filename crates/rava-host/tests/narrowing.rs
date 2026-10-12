//! Narrowing to one file, to fewer actions and to smaller totals; environment names and console
//! totals.
use rava_host::{
    files::{Actions, Budget, Failure, Issue, Narrowing, Policy, Scope},
    transport::Cancellation,
    *,
};

fn request(kind: Kind, policy: Policy, maximum: usize) -> Request {
    Request {
        file_policy: Some(policy),
        provider: None,
        name: format!("{kind:?}"),
        kind,
        root: None,
        maximum,
        persistence: Persistence::Written,
    }
}

fn reads(read_total: Option<u64>) -> Policy {
    Policy {
        actions: Actions::ALL_READ,
        read_total,
        ..Policy::default()
    }
}

fn writes() -> Policy {
    Policy {
        actions: Actions::LEGACY_WRITE.union(Actions::REMOVE),
        ..Policy::default()
    }
}

fn narrow(h: &mut Host, g: Grant, narrowing: Narrowing<'_>, kind: Kind) -> files::Result<Grant> {
    let cancellation = Cancellation::default();
    let mut b = Budget {
        maximum_entries: usize::MAX,
        maximum_bytes: 16 << 20,
        maximum_steps: 1_000_000,
        entries: 0,
        bytes: 0,
        retained_metadata: 0,
        steps: 0,
        cancellation: &cancellation,
        active: Vec::new(),
    };
    h.narrow_file_with(g, narrowing, kind, &mut b)
}

fn info(h: &Host, g: Grant, path: &str) -> files::Result<files::Info> {
    let cancellation = Cancellation::default();
    let mut b = Budget {
        maximum_entries: usize::MAX,
        maximum_bytes: 16 << 20,
        maximum_steps: 1_000_000,
        entries: 0,
        bytes: 0,
        retained_metadata: 0,
        steps: 0,
        cancellation: &cancellation,
        active: Vec::new(),
    };
    h.file_info(g, path, &mut b)
}

/// A memory host with `a/file`, `a/other` and an empty folder `a/b`.
fn files(read_total: Option<u64>) -> (Host, Grant, Grant) {
    let mut h = Host::memory();
    let r = h
        .grant(request(Kind::FileRead, reads(read_total), 1 << 20))
        .unwrap();
    let w = h
        .grant(request(Kind::FileWrite, writes(), 1 << 20))
        .unwrap();
    h.seed_directory(r, "a/b").unwrap();
    h.seed(r, "a/file", b"0123456789".to_vec()).unwrap();
    h.seed(r, "a/other", b"other".to_vec()).unwrap();
    (h, r, w)
}

#[test]
fn narrow_to_file_keeps_single_file_actions() {
    let (mut h, r, w) = files(None);
    let file = narrow(&mut h, r, Narrowing::File("a/file"), Kind::FileRead).unwrap();
    assert_eq!(h.read(file, "").unwrap(), b"0123456789");
    assert_eq!(h.read(file, "file").unwrap(), b"0123456789");
    assert!(info(&h, file, "").is_ok(), "inspect is kept");
    assert_eq!(h.read(file, "other"), Err(ReadIssue::Denied));
    assert_eq!(
        narrow(&mut h, file, Narrowing::Folder("b"), Kind::FileRead),
        Err(Failure::Domain(Issue::Denied)),
        "an exact grant narrows no further to a folder"
    );
    assert_eq!(
        narrow(&mut h, r, Narrowing::File("a/missing"), Kind::FileRead),
        Err(Failure::Domain(Issue::Missing))
    );
    assert_eq!(
        narrow(&mut h, r, Narrowing::File("a/b"), Kind::FileRead),
        Err(Failure::Domain(Issue::IsADirectory))
    );
    // A write grant may name a file that does not exist yet, and keeps no rename.
    let new = narrow(&mut h, w, Narrowing::File("a/new"), Kind::FileWrite).unwrap();
    assert!(h.save(new, "", b"made", None).is_ok());
    assert_eq!(h.read(r, "a/new").unwrap(), b"made");
    assert_eq!(
        h.save(new, "elsewhere", b"x", None),
        Err(WriteIssue::Denied)
    );
    assert!(
        narrow(
            &mut h,
            new,
            Narrowing::Actions(Actions::RENAME),
            Kind::FileWrite
        )
        .is_err(),
        "rename does not apply to one file"
    );
}

#[test]
fn restrict_keeps_only_listed_actions() {
    let (mut h, r, _) = files(None);
    let read_only = narrow(&mut h, r, Narrowing::Actions(Actions::READ), Kind::FileRead).unwrap();
    assert_eq!(h.read(read_only, "a/other").unwrap(), b"other");
    assert!(
        info(&h, read_only, "a/other").is_err(),
        "inspect was not listed"
    );
    assert_eq!(
        narrow(
            &mut h,
            read_only,
            Narrowing::Actions(Actions::INSPECT),
            Kind::FileRead
        ),
        Err(Failure::Domain(Issue::Denied)),
        "an action the grant does not hold"
    );
    let nothing = narrow(
        &mut h,
        r,
        Narrowing::Actions(Actions::READ.intersection(Actions::LIST)),
        Kind::FileRead,
    )
    .unwrap();
    assert_eq!(h.read(nothing, "a/other"), Err(ReadIssue::Denied));
}

#[test]
fn a_narrowed_total_charges_every_ledger() {
    let (mut h, r, _) = files(Some(15));
    let first = narrow(&mut h, r, Narrowing::Total(10), Kind::FileRead).unwrap();
    let second = narrow(&mut h, r, Narrowing::Total(10), Kind::FileRead).unwrap();
    assert_eq!(h.read(first, "a/file").unwrap().len(), 10);
    assert_eq!(
        h.read(first, "a/other"),
        Err(ReadIssue::TooLarge),
        "first's 10 is spent"
    );
    assert_eq!(h.read(second, "a/other").unwrap(), b"other");
    assert_eq!(
        h.read(second, "a/other"),
        Err(ReadIssue::TooLarge),
        "the root's 15 is spent"
    );
}

#[test]
fn a_larger_narrowed_total_is_refused() {
    let (mut h, r, w) = files(Some(15));
    assert_eq!(
        narrow(&mut h, r, Narrowing::Total(16), Kind::FileRead),
        Err(Failure::Domain(Issue::Denied))
    );
    let small = narrow(&mut h, w, Narrowing::Total(5), Kind::FileWrite).unwrap();
    assert_eq!(
        narrow(&mut h, small, Narrowing::Total(6), Kind::FileWrite),
        Err(Failure::Domain(Issue::Denied))
    );
    assert!(h.save(small, "four", b"four", None).is_ok());
    assert_eq!(h.save(small, "two", b"22", None), Err(WriteIssue::TooLarge));
    assert!(
        h.save(w, "two", b"22", None).is_ok(),
        "the parent has no such total"
    );
}

#[test]
fn narrowing_a_folder_scope_reaches_only_its_own_entries() {
    let mut h = Host::memory();
    let tree = h
        .grant(request(Kind::FileRead, reads(None), 1 << 20))
        .unwrap();
    h.seed_directory(tree, "a/b").unwrap();
    h.seed(tree, "a/b/deep", b"deep".to_vec()).unwrap();
    let direct = h
        .grant(Request {
            name: "direct".into(),
            ..request(
                Kind::FileRead,
                Policy {
                    scope: Scope::Direct,
                    ..reads(None)
                },
                1 << 20,
            )
        })
        .unwrap();
    assert_eq!(
        narrow(&mut h, direct, Narrowing::File("a/b/deep"), Kind::FileRead),
        Err(Failure::Domain(Issue::Denied))
    );
}

#[test]
fn narrow_environment_shares_the_snapshot() {
    let mut h = Host::memory();
    h.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
        .unwrap();
    let grant = h
        .environment_grant_with(
            EnvironmentRequest {
                name: "settings".into(),
                names: vec!["APP_MODE".into(), "LEVEL".into()],
                maximum_bytes: 64,
            },
            &[
                ("APP_MODE".into(), Some(b"live".to_vec())),
                ("LEVEL".into(), Some(b"3".to_vec())),
            ],
        )
        .unwrap();
    let narrowed = h.narrow_environment(grant, &["APP_MODE".into()]).unwrap();
    assert_eq!(
        h.environment_value(narrowed, "APP_MODE"),
        EnvironmentLookup::Found(EnvironmentValue::Present("live".into()))
    );
    assert_eq!(
        h.environment_value(narrowed, "LEVEL"),
        EnvironmentLookup::Denied
    );
    assert_eq!(
        h.narrow_environment(narrowed, &["LEVEL".into()]),
        Err(NarrowingIssue::Denied)
    );
    assert_eq!(
        h.narrow_environment(grant, &["not valid".into()]),
        Err(NarrowingIssue::InvalidName)
    );
    let none = h.narrow_environment(grant, &[]).unwrap();
    assert_eq!(
        h.environment_value(none, "APP_MODE"),
        EnvironmentLookup::Denied
    );
    h.revoke(grant).unwrap();
    assert_eq!(
        h.environment_value(narrowed, "APP_MODE"),
        EnvironmentLookup::Denied
    );
}

#[test]
fn limit_console_refuses_a_larger_total() {
    let mut h = Host::memory();
    let console = h
        .grant(Request {
            file_policy: None,
            provider: None,
            name: "terminal".into(),
            kind: Kind::Console,
            root: None,
            maximum: 64,
            persistence: Persistence::Written,
        })
        .unwrap();
    let limited = h.limit_console(console, 10).unwrap();
    assert_eq!(h.limit_console(limited, 11), Err(NarrowingIssue::Denied));
    assert_eq!(h.limit_console(console, 65), Err(NarrowingIssue::Denied));
    assert!(h.limit_console(limited, 0).is_ok());
}

#[test]
fn an_expired_grant_is_denied_without_a_clock_grant() {
    let mut h = Host::memory();
    h.set_monotonic(Some(1_000)).unwrap();
    let mut selections =
        LaunchSelections::from(vec![request(Kind::FileRead, reads(None), 1 << 20)]);
    selections.lifetimes.insert("FileRead".into(), 60);
    let grant = h.install_selections(selections).unwrap()[0];
    h.seed(grant, "file", b"data".to_vec()).unwrap();
    let narrowed = narrow(
        &mut h,
        grant,
        Narrowing::Actions(Actions::READ),
        Kind::FileRead,
    )
    .unwrap();
    h.set_monotonic(Some(1_000 + 59_999_999_999)).unwrap();
    assert_eq!(h.read(grant, "file").unwrap(), b"data");
    h.set_monotonic(Some(1_000 + 60_000_000_000)).unwrap();
    let state = format!("{:?}", h.validate(grant, Kind::FileRead).unwrap_err());
    assert!(state.contains("expired"), "{state}");
    assert_eq!(h.read(grant, "file"), Err(ReadIssue::Denied));
    assert_eq!(
        h.read(narrowed, "file"),
        Err(ReadIssue::Denied),
        "narrowings inherit the lifetime"
    );
}

#[test]
fn a_lifetime_needs_a_monotonic_reading() {
    let mut h = Host::memory();
    let mut selections =
        LaunchSelections::from(vec![request(Kind::FileRead, reads(None), 1 << 20)]);
    selections.lifetimes.insert("FileRead".into(), 60);
    assert!(h.install_selections(selections).is_err());
}
