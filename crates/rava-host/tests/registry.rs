//! The live grant registry, lineage and reclamation.
use rava_host::{files::Failure, *};

fn read_request(name: &str) -> Request {
    Request {
        file_policy: None,
        provider: None,
        name: name.into(),
        kind: Kind::FileRead,
        root: None,
        maximum: 1 << 20,
        persistence: Persistence::Written,
    }
}

/// A memory host with a read grant over `a/file`, `a/b/file` and the sibling `s/file`.
fn host() -> (Host, Grant) {
    let mut h = Host::memory();
    let r = h.grant(read_request("files")).unwrap();
    for folder in ["a", "a/b", "s"] {
        h.seed_directory(r, folder).unwrap();
        h.seed(r, &format!("{folder}/file"), folder.as_bytes().to_vec())
            .unwrap();
    }
    (h, r)
}

fn state(h: &Host, g: Grant) -> Option<String> {
    let error = h.validate(g, Kind::FileRead).err()?;
    let diagnostic = error.diagnostic("E_GRANT");
    Some(format!("{diagnostic:?}"))
}

fn slot(g: Grant) -> u128 {
    g.number() & 0xff
}

#[test]
fn a_stale_grant_is_refused() {
    let (mut h, r) = host();
    let first = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    h.release(first);
    let state = state(&h, first).expect("a released, unused grant is reclaimed");
    assert!(state.contains("stale"), "{state}");
    assert!(h.read(first, "file").is_err());
    let second = h.narrow_file(r, "s", Kind::FileRead).unwrap();
    assert_eq!(slot(second), slot(first), "the slot is reused");
    assert_ne!(second.number(), first.number(), "with a new generation");
    assert_eq!(h.read(second, "file").unwrap(), b"s");
    assert!(h.read(first, "file").is_err());
}

#[test]
fn a_launch_grant_keeps_its_slot() {
    let (mut h, r) = host();
    h.release(r);
    assert_eq!(h.read(r, "a/file").unwrap(), b"a");
}

#[test]
fn a_child_outlives_its_parents_slot() {
    let (mut h, r) = host();
    let a = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    let b = h.narrow_file(a, "b", Kind::FileRead).unwrap();
    h.release(a);
    assert!(state(&h, a).is_some_and(|s| s.contains("stale")));
    assert_eq!(h.read(b, "file").unwrap(), b"a/b");
    h.revoke(r).unwrap();
    assert!(
        h.read(b, "file").is_err(),
        "the root's revocation still reaches the child"
    );
}

#[test]
fn an_open_stream_holds_its_grant() {
    let (mut h, r) = host();
    let a = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    let stream = h.open_stream(a, "file").unwrap();
    h.release(a);
    assert_eq!(state(&h, a), None, "an open stream keeps the grant live");
    assert_eq!(h.next(stream).unwrap(), Some(b"a".to_vec()));
    h.close_stream(stream).unwrap();
    assert!(state(&h, a).is_some_and(|s| s.contains("stale")));
}

#[test]
fn reclaiming_is_not_revoking() {
    let (mut h, r) = host();
    let a = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    let mut task = h.fork_task().unwrap();
    h.release(a);
    assert!(h.read(a, "file").is_err());
    assert_eq!(
        task.read(a, "file").unwrap(),
        b"a",
        "the task host's copy keeps its revocation flag and storage"
    );
}

#[test]
fn revoking_a_parent_revokes_descendants_only() {
    let (mut h, r) = host();
    let a = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    let b = h.narrow_file(a, "b", Kind::FileRead).unwrap();
    let s = h.narrow_file(r, "s", Kind::FileRead).unwrap();
    h.revoke(a).unwrap();
    assert!(h.read(a, "file").is_err());
    assert!(h.read(b, "file").is_err());
    assert_eq!(h.read(s, "file").unwrap(), b"s");
    assert_eq!(h.read(r, "a/file").unwrap(), b"a");
}

#[test]
fn the_thirty_third_narrowing_faults() {
    let mut h = Host::memory();
    let r = h.grant(read_request("deep")).unwrap();
    let mut path = String::new();
    for _ in 0..=MAXIMUM_NARROWINGS {
        path = if path.is_empty() {
            "d".into()
        } else {
            format!("{path}/d")
        };
        h.seed_directory(r, &path).unwrap();
    }
    let mut current = r;
    for _ in 0..MAXIMUM_NARROWINGS {
        current = h.narrow_file(current, "d", Kind::FileRead).unwrap();
    }
    assert_eq!(
        h.narrow_file(current, "d", Kind::FileRead),
        Err(Failure::GrantLimit {
            resource: "grant lineage depth",
            limit: MAXIMUM_NARROWINGS
        })
    );
}

#[test]
fn a_full_registry_faults_and_reclaims_first() {
    let (mut h, r) = host();
    let held: Vec<Grant> = (1..MAXIMUM_LIVE_GRANTS)
        .map(|_| h.narrow_file(r, "a", Kind::FileRead).unwrap())
        .collect();
    assert_eq!(
        h.narrow_file(r, "a", Kind::FileRead),
        Err(Failure::GrantLimit {
            resource: "live grants",
            limit: MAXIMUM_LIVE_GRANTS
        })
    );
    // A released grant whose stream is still open is not reclaimed; the next one is.
    let stream = h.open_stream(held[0], "file").unwrap();
    h.release(held[0]);
    assert!(h.narrow_file(r, "a", Kind::FileRead).is_err());
    h.release(held[1]);
    let next = h.narrow_file(r, "a", Kind::FileRead).unwrap();
    assert_eq!(slot(next), slot(held[1]));
    assert_eq!(h.next(stream).unwrap(), Some(b"a".to_vec()));
}

#[test]
fn a_million_narrowings_reuse_slots() {
    let (mut h, r) = host();
    let kept = h.narrow_file(r, "s", Kind::FileRead).unwrap();
    for _ in 0..1_000_000 {
        let a = h.narrow_file(r, "a", Kind::FileRead).unwrap();
        assert_eq!(h.read(a, "file").unwrap(), b"a");
        h.release(a);
    }
    assert_eq!(h.read(kept, "file").unwrap(), b"s");
}
