use rava_host::*;
fn request(kind: Kind) -> Request {
    Request {
        file_policy: None,
        provider: None,
        name: "test".into(),
        kind,
        root: None,
        maximum: 64,
        persistence: Persistence::Written,
    }
}
#[test]
fn typed_lifetimes() {
    let mut h = Host::memory();
    let c = h.grant(request(Kind::Clock)).unwrap();
    h.set_clock(Some(-1)).unwrap();
    assert_eq!(h.now(c).unwrap(), -1);
    assert!(h.validate(c, Kind::State).is_err());
    let other = Host::memory();
    assert!(other.now(c).is_err());
    h.revoke(c).unwrap();
    assert!(h.now(c).is_err());
}
#[test]
fn deterministic_write_and_read_states() {
    let mut h = Host::memory();
    let w = h.grant(request(Kind::FileWrite)).unwrap();
    let r = h.save(w, "a", b"ok", None).unwrap();
    assert_eq!(r.byte_count, 2);
    assert_eq!(r.content_hash, hash(b"ok"));
    assert_eq!(h.save(w, "a", b"new", None), Err(WriteIssue::AlreadyExists));
    assert_eq!(
        h.save(w, "a", b"new", Some(&hash(b"old"))),
        Err(WriteIssue::Conflict)
    );
    h.inject(Fault::WriteAfter(1)).unwrap();
    assert_eq!(
        h.save(w, "b", b"ok", None),
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    );
    h.inject(Fault::AfterPublish).unwrap();
    assert_eq!(
        h.save(w, "b", b"ok", None),
        Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
    );
    assert_eq!(h.save(w, "b", b"ok", None), Err(WriteIssue::AlreadyExists));
}
#[test]
fn paths_and_limits() {
    for p in ["", "/etc/passwd", "../a", "a/../b", "a\\b", "a\0b", "C:/a"] {
        assert!(relative(p).is_err(), "{p:?}");
    }
    assert_eq!(relative("./a//b").unwrap(), "a/b");
    let mut h = Host::memory();
    let r = h.grant(request(Kind::FileRead)).unwrap();
    h.seed(r, "large", vec![0; 65]).unwrap();
    assert_eq!(h.read(r, "large"), Err(ReadIssue::TooLarge));
    h.seed(r, "small", b"hello".to_vec()).unwrap();
    h.inject(Fault::ReadAfter(2)).unwrap();
    assert_eq!(
        h.read(r, "small"),
        Err(ReadIssue::Interrupted(b"he".to_vec()))
    );
}
#[test]
fn production_has_no_fault_switch() {
    assert!(Host::real().inject(Fault::AfterPublish).is_err());
}
#[test]
fn selection_is_read_only() {
    let doc = "[grants.data]\nkind='file-read'\nroot='/definitely/absent'\nmaximum_bytes=10\n";
    let r = selections(
        doc,
        std::path::Path::new("."),
        &["input=data".into()],
        &[("input".into(), "FileRead".into())],
    )
    .unwrap();
    assert_eq!(r.len(), 1);
    assert!(
        selections(
            doc,
            std::path::Path::new("."),
            &[],
            &[("input".into(), "FileRead".into())]
        )
        .is_err()
    );
}

#[test]
fn shared_files_cumulative_budget_and_attenuation() {
    let mut h = Host::memory();
    let mut writer = request(Kind::FileWrite);
    writer.maximum = 10;
    let w = h.grant(writer.clone()).unwrap();
    assert_eq!(h.grant(writer).unwrap(), w);
    let mut reader = request(Kind::FileRead);
    reader.name = "reader".into();
    let r = h.grant(reader).unwrap();
    h.seed_directory(w, "sub").unwrap();
    let child = h.attenuate(w, "sub", 10).unwrap();
    h.save(w, "a", b"123456", None).unwrap();
    assert_eq!(h.read(r, "a").unwrap(), b"123456");
    assert_eq!(
        h.save(child, "b", b"12345", None),
        Err(WriteIssue::TooLarge)
    );
    h.inject(Fault::BeforePublish).unwrap();
    assert_eq!(
        h.save(child, "b", b"1234", None),
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    );
    h.save(child, "b", b"1234", None).unwrap();
    assert_eq!(h.read(r, "sub/b").unwrap(), b"1234");
    assert_eq!(h.save(w, "c", b"x", None), Err(WriteIssue::TooLarge));
    h.revoke(w).unwrap();
    assert!(h.validate(child, Kind::FileWrite).is_err());
    assert_eq!(h.read(r, "a").unwrap(), b"123456");
}
#[test]
fn commit_unknown_reserves_bytes_and_replacement_charges_new_content() {
    let mut h = Host::memory();
    let mut req = request(Kind::FileWrite);
    req.maximum = 6;
    let w = h.grant(req).unwrap();
    h.inject(Fault::AfterPublish).unwrap();
    assert_eq!(
        h.save(w, "a", b"abc", None),
        Err(WriteIssue::Interrupted(WriteState::CommitUnknown))
    );
    h.save(w, "a", b"xyz", Some(&hash(b"abc"))).unwrap();
    assert_eq!(h.save(w, "b", b"x", None), Err(WriteIssue::TooLarge));
}
#[test]
fn cross_host_cell_release_cannot_change_quota() {
    let mut a = Host::memory();
    let mut b = Host::memory();
    let mut req = request(Kind::State);
    req.maximum = 1;
    let ga = a.grant(req.clone()).unwrap();
    let gb = b.grant(req).unwrap();
    a.new_cell(ga).unwrap();
    b.new_cell(gb).unwrap();
    b.release_cell(ga);
    assert!(b.new_cell(gb).is_err());
    b.release_cell(gb);
    b.new_cell(gb).unwrap();
    b.revoke(gb).unwrap();
    b.release_cell(gb);
    assert!(b.new_cell(gb).is_err());
}
#[test]
fn streams_pull_bound_revoke_and_consume_close_on_failure() {
    let mut h = Host::memory();
    let mut req = request(Kind::FileRead);
    req.maximum = 20_000;
    let r = h.grant(req).unwrap();
    let bytes = (0..18000).map(|i| (i % 256) as u8).collect::<Vec<_>>();
    h.seed(r, "data", bytes.clone()).unwrap();
    let s = h.open_stream(r, "data").unwrap();
    let mut actual = vec![];
    while let Some(chunk) = h.next(s).unwrap() {
        assert!(chunk.len() <= 8192);
        actual.extend(chunk);
    }
    assert_eq!(actual, bytes);
    h.inject(Fault::Close).unwrap();
    assert_eq!(h.close_stream(s), Err(PullIssue::Interrupted));
    assert_eq!(h.next(s), Err(PullIssue::Closed));
    assert_eq!(h.close_stream(s), Err(PullIssue::Closed));
    let s = h.open_stream(r, "data").unwrap();
    h.revoke(r).unwrap();
    assert_eq!(h.next(s), Err(PullIssue::Denied));
    assert_eq!(h.close_stream(s), Err(PullIssue::Denied));
    assert_eq!(h.next(s), Err(PullIssue::Closed));
}
#[test]
fn sync_faults_are_only_applied_at_durable_stages() {
    for persistence in [
        Persistence::Accepted,
        Persistence::Written,
        Persistence::Durable,
    ] {
        let mut h = Host::memory();
        let mut req = request(Kind::FileWrite);
        req.persistence = persistence;
        let w = h.grant(req).unwrap();
        h.inject(Fault::SyncFile).unwrap();
        let result = h.save(w, "a", b"abc", None);
        if persistence == Persistence::Durable {
            assert_eq!(result, Err(WriteIssue::UnsupportedGuarantee));
        } else {
            assert_eq!(result.unwrap().persistence, Persistence::Written);
        }
    }
}

#[test]
fn memory_stream_retains_snapshot_and_bounds_every_pull() {
    let mut h = Host::memory();
    let r = h.grant(request(Kind::FileRead)).unwrap();
    h.seed(r, "data", b"original".to_vec()).unwrap();
    let s = h.open_stream(r, "data").unwrap();
    h.seed(r, "data", b"replacement".to_vec()).unwrap();
    assert_eq!(h.read_bounded(r, "data", 5), Err(ReadIssue::TooLarge));
    assert_eq!(h.next_bounded(s, 3).unwrap(), Some(b"ori".to_vec()));
    assert_eq!(h.next_bounded(s, 3).unwrap(), Some(b"gin".to_vec()));
    assert_eq!(h.next_bounded(s, 3).unwrap(), Some(b"al".to_vec()));
    assert_eq!(h.next_bounded(s, 3).unwrap(), None);
    h.close_stream(s).unwrap();
    let s = h.open_stream(r, "data").unwrap();
    assert_eq!(h.next_bounded(s, 0), Err(PullIssue::Interrupted));
    assert_eq!(h.next(s), Err(PullIssue::Closed));
    h.close_stream(s).unwrap();
    assert_eq!(h.read_bounded(r, "data", 11).unwrap(), b"replacement");
}
