use super::*;
use std::{fs, os::unix::fs::symlink, sync::atomic::AtomicU64};

struct Fixture {
    root: PathBuf,
    source: PathBuf,
    output: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-artifact-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let source = root.join("compiled");
        fs::write(&source, b"original opened executable").unwrap();
        fs::set_permissions(&source, Permissions::from_mode(0o700)).unwrap();
        let output = root.join("executable");
        Self {
            root,
            source,
            output,
        }
    }
    fn source(&self) -> File {
        File::open(&self.source).unwrap()
    }
    fn destination(&self) -> Destination {
        Destination::capture(&self.output, MAXIMUM).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn copied_identity_uses_the_opened_source_after_its_path_is_replaced() {
    let fixture = Fixture::new();
    let opened = fixture.source();
    let expected = crate::test_capsule::hash_file(&opened).unwrap();
    fs::rename(&fixture.source, fixture.root.join("old-build")).unwrap();
    fs::write(&fixture.source, b"replacement build pathname").unwrap();
    let artifact = fixture
        .destination()
        .copy_from(&opened, &AtomicBool::new(false))
        .unwrap();
    assert_eq!(artifact.identity(), &expected);
    assert_eq!(artifact.path(), fixture.output);
    assert_eq!(
        fs::read(artifact.path()).unwrap(),
        b"original opened executable"
    );
    assert_eq!(
        fs::read(&fixture.source).unwrap(),
        b"replacement build pathname"
    );
    assert_eq!(artifact.file().metadata().unwrap().mode() & 0o777, 0o700);
    assert_ne!(
        identity(&opened.metadata().unwrap()),
        identity(&artifact.file().metadata().unwrap())
    );
    artifact.revalidate(&AtomicBool::new(false)).unwrap();
}

#[test]
fn staged_guard_retains_only_a_read_only_executable_handle() {
    let fixture = Fixture::new();
    let artifact = fixture
        .destination()
        .copy_from(&fixture.source(), &AtomicBool::new(false))
        .unwrap();
    // F_GETFL inspects the live borrowed descriptor without modifying it.
    let flags = unsafe { libc::fcntl(artifact.file().as_raw_fd(), libc::F_GETFL) };
    assert_ne!(flags, -1);
    assert_eq!(flags & libc::O_ACCMODE, libc::O_RDONLY);
    assert_eq!(
        artifact
            .file()
            .write_at(b"changed", 0)
            .unwrap_err()
            .raw_os_error(),
        Some(libc::EBADF)
    );
    artifact.revalidate(&AtomicBool::new(false)).unwrap();
}

#[test]
fn staged_executable_launches_while_its_guard_remains_alive() {
    let fixture = Fixture::new();
    fs::write(&fixture.source, b"#!/bin/sh\nprintf 'staged-ready\\n'\n").unwrap();
    let artifact = fixture
        .destination()
        .copy_from(&fixture.source(), &AtomicBool::new(false))
        .unwrap();
    let result = std::process::Command::new(artifact.path())
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"staged-ready\n");
    assert!(result.stderr.is_empty());
    artifact.revalidate(&AtomicBool::new(false)).unwrap();
}

#[test]
fn multi_chunk_copy_and_empty_executable_have_exact_hashes() {
    for length in [0, CHUNK * 2 + 23] {
        let fixture = Fixture::new();
        let bytes = (0..length).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        fs::write(&fixture.source, &bytes).unwrap();
        let source = fixture.source();
        let expected = crate::test_capsule::hash_file(&source).unwrap();
        let artifact = fixture
            .destination()
            .copy_from(&source, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(artifact.identity(), &expected);
        assert_eq!(fs::read(artifact.path()).unwrap(), bytes);
        artifact.revalidate(&AtomicBool::new(false)).unwrap();
    }
}

#[test]
fn retargeted_parent_alias_keeps_the_captured_canonical_destination() {
    let fixture = Fixture::new();
    let selected = fixture.root.join("selected");
    let other = fixture.root.join("other");
    let alias = fixture.root.join("alias");
    fs::create_dir(&selected).unwrap();
    fs::create_dir(&other).unwrap();
    symlink(&selected, &alias).unwrap();
    let destination = Destination::capture(&alias.join("test"), MAXIMUM).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink(&other, &alias).unwrap();
    let artifact = destination
        .copy_from(&fixture.source(), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(artifact.path(), selected.join("test"));
    assert!(!other.join("test").exists());
    artifact.revalidate(&AtomicBool::new(false)).unwrap();
}

#[test]
fn existing_or_concurrently_created_destination_is_preserved() {
    let fixture = Fixture::new();
    let destination = fixture.destination();
    fs::write(&fixture.output, b"existing").unwrap();
    let error = destination
        .copy_from(&fixture.source(), &AtomicBool::new(false))
        .err()
        .unwrap();
    assert!(
        matches!(error.failure, Failure::Io(ref e) if e.kind() == io::ErrorKind::AlreadyExists)
    );
    assert_eq!(fs::read(&fixture.output).unwrap(), b"existing");
    fs::remove_file(&fixture.output).unwrap();
    symlink("preserved-target", &fixture.output).unwrap();
    assert!(
        fixture
            .destination()
            .copy_from(&fixture.source(), &AtomicBool::new(false))
            .is_err()
    );
    assert_eq!(
        fs::read_link(&fixture.output).unwrap(),
        Path::new("preserved-target")
    );
}

#[test]
fn cancellation_and_changed_source_remove_only_the_owned_partial_file() {
    let fixture = Fixture::new();
    let cancelled = AtomicBool::new(true);
    let error = fixture
        .destination()
        .copy_from(&fixture.source(), &cancelled)
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert!(!fixture.output.exists());

    cancelled.store(false, Ordering::Relaxed);
    let error = fixture
        .destination()
        .copy_inner(&fixture.source(), &cancelled, || {
            cancelled.store(true, Ordering::Relaxed)
        })
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Cancelled));
    assert!(!error.partial_retained);
    assert!(!fixture.output.exists());

    cancelled.store(false, Ordering::Relaxed);
    let error = fixture
        .destination()
        .copy_inner(&fixture.source(), &cancelled, || {
            fs::write(&fixture.source, b"changed").unwrap()
        })
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Changed));
    assert!(!error.partial_retained);
    assert!(!fixture.output.exists());
}

#[test]
fn substituted_partial_entry_survives_failed_settlement() {
    let fixture = Fixture::new();
    let error = fixture
        .destination()
        .copy_inner(&fixture.source(), &AtomicBool::new(false), || {
            fs::rename(&fixture.output, fixture.root.join("owned-copy")).unwrap();
            fs::write(&fixture.output, b"preserved replacement").unwrap();
            fs::set_permissions(&fixture.output, Permissions::from_mode(0o700)).unwrap();
        })
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Changed));
    assert!(error.partial_retained);
    assert_eq!(fs::read(&fixture.output).unwrap(), b"preserved replacement");
    assert_eq!(
        fs::read(fixture.root.join("owned-copy")).unwrap(),
        b"original opened executable"
    );
}

#[test]
fn parent_replacement_and_later_artifact_mutation_are_detected() {
    let fixture = Fixture::new();
    let source = fixture.source();
    let destination = fixture.destination();
    let moved = fixture.root.with_extension("moved");
    fs::rename(&fixture.root, &moved).unwrap();
    fs::create_dir(&fixture.root).unwrap();
    fs::write(fixture.root.join("keep"), b"replacement directory").unwrap();
    assert!(
        destination
            .copy_from(&source, &AtomicBool::new(false))
            .is_err()
    );
    assert!(!moved.join("executable").exists());
    assert_eq!(
        fs::read(fixture.root.join("keep")).unwrap(),
        b"replacement directory"
    );
    fs::remove_dir_all(moved).unwrap();

    let second = Fixture::new();
    let artifact = second
        .destination()
        .copy_from(&second.source(), &AtomicBool::new(false))
        .unwrap();
    fs::write(&second.output, b"new bytes").unwrap();
    assert!(matches!(
        artifact
            .revalidate(&AtomicBool::new(false))
            .unwrap_err()
            .failure,
        Failure::Changed
    ));
}

#[test]
fn exact_retained_receipt_and_invalid_names_fail_before_file_creation() {
    let fixture = Fixture::new();
    let destination = fixture.destination();
    let required = destination.metadata_bytes();
    drop(destination);
    let exact = Destination::capture(&fixture.output, required).unwrap();
    assert_eq!(exact.metadata_bytes(), required);
    let artifact = exact
        .copy_from(&fixture.source(), &AtomicBool::new(false))
        .unwrap();
    assert_eq!(artifact.metadata_bytes(), required);
    let error = Destination::capture(&fixture.output, required - 1)
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Limit { .. }));
    for name in [b"".as_slice(), b"..", b"a/b", b"a\0b"] {
        assert!(component(OsStr::from_bytes(name)).is_err());
    }
    assert!(component(OsStr::from_bytes(&vec![b'x'; MAX_PATH + 1])).is_err());
}

#[test]
fn source_must_be_regular_and_executable_before_destination_creation() {
    let fixture = Fixture::new();
    fs::set_permissions(&fixture.source, Permissions::from_mode(0o600)).unwrap();
    assert!(
        fixture
            .destination()
            .copy_from(&fixture.source(), &AtomicBool::new(false))
            .is_err()
    );
    assert!(!fixture.output.exists());
    assert!(
        fixture
            .destination()
            .copy_from(&File::open(&fixture.root).unwrap(), &AtomicBool::new(false))
            .is_err()
    );
    assert!(!fixture.output.exists());
}
