//! Independent stream cursor, authority and quota checks against the host API.
use rava_host::{Grant, Host, Kind, Persistence, PullIssue, ReadIssue, Request};
use std::path::PathBuf;
fn grant(host: &mut Host, name: &str, kind: Kind, maximum: usize, root: Option<PathBuf>) -> Grant {
    host.grant(Request {
        file_policy: None,
        provider: None,
        name: name.into(),
        kind,
        root,
        maximum,
        persistence: Persistence::Written,
    })
    .unwrap()
}

#[test]
fn memory_stream_preserves_binary_chunks_end_and_close_states() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 30000, None);
    let bytes = (0..20000).map(|i| (i % 256) as u8).collect::<Vec<_>>();
    host.seed(read, "data", bytes.clone()).unwrap();
    let stream = host.open_stream(read, "data").unwrap();
    let mut output = Vec::new();
    while let Some(chunk) = host.next(stream).unwrap() {
        assert!(!chunk.is_empty() && chunk.len() <= 8192);
        output.extend(chunk);
    }
    assert_eq!(output, bytes);
    assert_eq!(host.next(stream), Ok(None));
    assert_eq!(host.next(stream), Ok(None));
    host.close_stream(stream).unwrap();
    assert_eq!(host.next(stream), Err(PullIssue::Closed));
    assert_eq!(host.close_stream(stream), Err(PullIssue::Closed));
}

#[test]
fn stream_tokens_are_bound_to_the_creating_host() {
    let mut a = Host::memory();
    let mut b = Host::memory();
    let ga = grant(&mut a, "reader", Kind::FileRead, 16, None);
    let gb = grant(&mut b, "reader", Kind::FileRead, 16, None);
    a.seed(ga, "data", b"left".to_vec()).unwrap();
    b.seed(gb, "data", b"right".to_vec()).unwrap();
    let sa = a.open_stream(ga, "data").unwrap();
    let sb = b.open_stream(gb, "data").unwrap();
    assert_eq!(a.next(sb), Err(PullIssue::Denied));
    assert_eq!(b.close_stream(sa), Err(PullIssue::Denied));
    assert_eq!(a.next(sa), Ok(Some(b"left".to_vec())));
    assert_eq!(b.next(sb), Ok(Some(b"right".to_vec())));
    a.close_stream(sa).unwrap();
    b.close_stream(sb).unwrap();
}

#[test]
fn revocation_blocks_later_pulls_but_allows_cleanup() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 20000, None);
    host.seed(read, "data", vec![7; 17000]).unwrap();
    let stream = host.open_stream(read, "data").unwrap();
    assert_eq!(host.next(stream).unwrap().unwrap().len(), 8192);
    host.revoke(read).unwrap();
    assert_eq!(host.next(stream), Err(PullIssue::Denied));
    assert_eq!(host.close_stream(stream), Err(PullIssue::Denied));
    assert_eq!(host.next(stream), Err(PullIssue::Closed));
}

#[test]
fn close_failure_still_consumes_the_stream() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 16, None);
    host.seed(read, "data", b"bytes".to_vec()).unwrap();
    let stream = host.open_stream(read, "data").unwrap();
    host.inject(rava_host::Fault::Close).unwrap();
    assert_eq!(host.close_stream(stream), Err(PullIssue::Interrupted));
    assert_eq!(host.next(stream), Err(PullIssue::Closed));
    assert_eq!(host.close_stream(stream), Err(PullIssue::Closed));
}

#[test]
fn external_close_is_reported_and_releases_owned_slot_on_close() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 16, None);
    host.seed(read, "data", b"bytes".to_vec()).unwrap();
    let stream = host.open_stream(read, "data").unwrap();
    host.external_close(stream).unwrap();
    assert_eq!(host.next(stream), Err(PullIssue::Closed));
    host.close_stream(stream).unwrap();
}

#[test]
fn stream_capacity_is_recovered_by_consuming_close() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 16, None);
    host.seed(read, "data", vec![1]).unwrap();
    let streams = (0..256)
        .map(|_| host.open_stream(read, "data").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(host.open_stream(read, "data"), Err(ReadIssue::TooLarge));
    host.close_stream(streams[0]).unwrap();
    let extra = host.open_stream(read, "data").unwrap();
    assert_ne!(extra, streams[0]);
    for stream in streams.into_iter().skip(1) {
        host.close_stream(stream).unwrap();
    }
    host.close_stream(extra).unwrap();
}

#[test]
fn independent_memory_reader_and_writer_share_files_but_not_permissions() {
    let mut host = Host::memory();
    let root = PathBuf::from("virtual-root");
    let read = grant(&mut host, "reader", Kind::FileRead, 64, Some(root.clone()));
    let write = grant(&mut host, "writer", Kind::FileWrite, 64, Some(root));
    host.save(write, "data", b"shared bytes", None).unwrap();
    assert_eq!(host.read(read, "data"), Ok(b"shared bytes".to_vec()));
    host.revoke(read).unwrap();
    assert_eq!(host.read(read, "data"), Err(ReadIssue::Denied));
    host.save(write, "another", b"still authorized", None)
        .unwrap();
}

#[test]
fn repeating_a_named_write_grant_keeps_its_cumulative_allowance() {
    let mut host = Host::memory();
    let first = grant(&mut host, "writer", Kind::FileWrite, 10, None);
    host.save(first, "first", b"123456", None).unwrap();
    let second = grant(&mut host, "writer", Kind::FileWrite, 10, None);
    assert_eq!(
        host.save(second, "second", b"abcdef", None),
        Err(rava_host::WriteIssue::TooLarge)
    );
}

#[test]
fn state_attenuation_is_rejected_without_changing_its_allocation_bound() {
    let mut host = Host::memory();
    let state = grant(&mut host, "state", Kind::State, 1, None);
    host.new_cell(state).unwrap();
    // M05 exposes file attenuation; State authority retains its original limit.
    assert!(host.attenuate(state, "", 1).is_err());
    assert!(host.new_cell(state).is_err());
}

#[test]
fn attenuation_preserves_write_quota_and_narrows_virtual_root() {
    let mut host = Host::memory();
    let write = grant(
        &mut host,
        "writer",
        Kind::FileWrite,
        10,
        Some(PathBuf::from("root")),
    );
    let read = grant(
        &mut host,
        "reader",
        Kind::FileRead,
        10,
        Some(PathBuf::from("root")),
    );
    host.seed_directory(write, "child").unwrap();
    let child = host.attenuate(write, "child", 10).unwrap();
    host.save(child, "data", b"123456", None).unwrap();
    assert_eq!(host.read(read, "child/data"), Ok(b"123456".to_vec()));
    assert_eq!(
        host.save(write, "data", b"abcdef", None),
        Err(rava_host::WriteIssue::TooLarge)
    );
    assert!(host.attenuate(write, "child", 11).is_err());
    assert!(host.attenuate(write, "../outside", 10).is_err());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::{
        fs,
        io::Write,
        sync::atomic::{AtomicUsize, Ordering},
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rava-stream-review-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn opened_file_stream_reads_its_descriptor_on_pull() {
        let directory = Directory::new();
        let path = directory.0.join("data");
        fs::write(&path, b"before").unwrap();
        let mut host = Host::real();
        let read = grant(
            &mut host,
            "reader",
            Kind::FileRead,
            64,
            Some(directory.0.clone()),
        );
        let stream = host.open_stream(read, "data").unwrap();
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(b"-after").unwrap();
        drop(file);
        fs::rename(&path, directory.0.join("moved")).unwrap();
        fs::write(&path, b"replacement").unwrap();
        assert_eq!(host.next(stream), Ok(Some(b"before-after".to_vec())));
        assert_eq!(host.next(stream), Ok(None));
        host.close_stream(stream).unwrap();
    }

    #[test]
    fn input_growth_over_the_stream_budget_cannot_resume_with_more_data() {
        let directory = Directory::new();
        let path = directory.0.join("data");
        fs::write(&path, b"0").unwrap();
        let mut host = Host::real();
        let read = grant(
            &mut host,
            "reader",
            Kind::FileRead,
            2,
            Some(directory.0.clone()),
        );
        let stream = host.open_stream(read, "data").unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"1234567")
            .unwrap();
        assert_eq!(host.next(stream), Err(PullIssue::Interrupted));
        for _ in 0..5 {
            assert!(
                !matches!(host.next(stream), Ok(Some(_))),
                "a stream exceeded its total-input bound after an earlier overrun"
            );
        }
        host.close_stream(stream).unwrap();
    }
}

#[test]
fn stream_read_fault_after_the_first_chunk_reaches_its_threshold() {
    let mut host = Host::memory();
    let read = grant(&mut host, "reader", Kind::FileRead, 30000, None);
    host.seed(read, "data", vec![7; 20000]).unwrap();
    let stream = host.open_stream(read, "data").unwrap();
    host.inject(rava_host::Fault::ReadAfter(9000)).unwrap();
    assert_eq!(host.next(stream).unwrap().unwrap().len(), 8192);
    assert_eq!(host.next(stream), Err(PullIssue::Interrupted));
    assert!(!matches!(host.next(stream), Ok(Some(_))));
    host.close_stream(stream).unwrap();
}

#[cfg(unix)]
#[test]
fn clean_file_end_remains_terminal_after_a_later_append() {
    use std::fs;
    use std::io::Write;
    let directory = std::env::temp_dir().join(format!(
        "rava-stream-terminal-review-{}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("data");
    fs::write(&path, b"first").unwrap();
    let mut host = Host::real();
    let read = grant(
        &mut host,
        "reader",
        Kind::FileRead,
        64,
        Some(directory.clone()),
    );
    let stream = host.open_stream(read, "data").unwrap();
    assert_eq!(host.next(stream), Ok(Some(b"first".to_vec())));
    assert_eq!(host.next(stream), Ok(None));
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"later")
        .unwrap();
    let after_end = host.next(stream);
    host.close_stream(stream).unwrap();
    fs::remove_dir_all(&directory).unwrap();
    assert_eq!(after_end, Ok(None));
}
