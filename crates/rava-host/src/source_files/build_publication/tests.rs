use super::*;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
    stage: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-publication-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = fs::canonicalize(root).unwrap();
        let stage = root.join("stage");
        fs::create_dir(&stage).unwrap();
        Self { root, stage }
    }
    fn pin(&self) -> PinnedPublication {
        PinnedPublication::capture(&self.stage, OsStr::new("program"), MAXIMUM).unwrap()
    }
    fn executable(&self) {
        fs::write(self.stage.join("application"), b"owned executable").unwrap();
        fs::set_permissions(
            self.stage.join("application"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[test]
fn descriptor_publication_preserves_regular_identity_and_existing_destinations() {
    let fixture = Fixture::new();
    fixture.executable();
    let pin = fixture.pin();
    pin.publish(&fixture.stage, OsStr::new("application"))
        .unwrap();
    assert_eq!(
        fs::read(fixture.root.join("program")).unwrap(),
        b"owned executable"
    );
    assert_eq!(
        identity(&fs::metadata(fixture.root.join("program")).unwrap()),
        identity(&fs::metadata(fixture.stage.join("application")).unwrap())
    );
    let error = pin
        .publish(&fixture.stage, OsStr::new("application"))
        .unwrap_err();
    assert!(!error.published);
    assert!(
        matches!(error.failure, Failure::Io(ref e) if e.kind() == io::ErrorKind::AlreadyExists)
    );
    fs::remove_file(fixture.root.join("program")).unwrap();
    symlink("preserved", fixture.root.join("program")).unwrap();
    assert!(
        pin.publish(&fixture.stage, OsStr::new("application"))
            .is_err()
    );
    assert_eq!(
        fs::read_link(fixture.root.join("program")).unwrap(),
        Path::new("preserved")
    );
}
#[test]
fn opened_publication_survives_stage_cleanup_and_published_path_replacement() {
    use std::os::unix::fs::FileExt;
    let fixture = Fixture::new();
    fixture.executable();
    let pin = fixture.pin();
    let source_identity = identity(&fs::metadata(fixture.stage.join("application")).unwrap());
    let file = pin
        .publish_opened(&fixture.stage, OsStr::new("application"))
        .unwrap();
    drop(pin);
    fs::remove_dir_all(&fixture.stage).unwrap();
    fs::rename(fixture.root.join("program"), fixture.root.join("original")).unwrap();
    fs::write(fixture.root.join("program"), b"replacement").unwrap();
    assert_eq!(identity(&file.metadata().unwrap()), source_identity);
    let mut bytes = [0; 16];
    assert_eq!(file.read_at(&mut bytes, 0).unwrap(), bytes.len());
    assert_eq!(&bytes, b"owned executable");
    assert_eq!(
        fs::read(fixture.root.join("program")).unwrap(),
        b"replacement"
    );
}
#[test]
fn renamed_parent_and_replaced_stage_reject_before_publication() {
    let fixture = Fixture::new();
    fixture.executable();
    let pin = fixture.pin();
    let old_stage = fixture.root.join("old-stage");
    fs::rename(&fixture.stage, &old_stage).unwrap();
    fs::create_dir(&fixture.stage).unwrap();
    fs::write(fixture.stage.join("keep"), b"replacement").unwrap();
    assert!(
        pin.publish(&fixture.stage, OsStr::new("application"))
            .is_err()
    );
    assert_eq!(
        fs::read(fixture.stage.join("keep")).unwrap(),
        b"replacement"
    );
    assert!(!fixture.root.join("program").exists());

    let other = Fixture::new();
    other.executable();
    let pin = other.pin();
    let moved = fixture.root.join("moved-parent");
    fs::rename(&other.root, &moved).unwrap();
    fs::create_dir(&other.root).unwrap();
    fs::write(other.root.join("keep"), b"new parent").unwrap();
    assert!(
        pin.publish(&other.stage, OsStr::new("application"))
            .is_err()
    );
    assert!(!moved.join("program").exists());
    assert!(!other.root.join("program").exists());
    assert_eq!(fs::read(other.root.join("keep")).unwrap(), b"new parent");
}
#[test]
fn changed_source_and_concurrent_destination_preserve_both_files() {
    let fixture = Fixture::new();
    fixture.executable();
    let pin = fixture.pin();
    let error = pin
        .publish_inner(
            &fixture.stage,
            OsStr::new("application"),
            || {
                fs::rename(
                    fixture.stage.join("application"),
                    fixture.stage.join("original"),
                )
                .unwrap();
                fixture.executable();
            },
            || {},
        )
        .unwrap_err();
    assert!(matches!(error.failure, Failure::Changed));
    assert!(!error.published);
    assert!(!fixture.root.join("program").exists());
    let error = pin
        .publish_inner(
            &fixture.stage,
            OsStr::new("application"),
            || {
                fs::write(fixture.root.join("program"), b"other publisher").unwrap();
            },
            || {},
        )
        .unwrap_err();
    assert!(!error.published);
    assert_eq!(
        fs::read(fixture.root.join("program")).unwrap(),
        b"other publisher"
    );
}
#[test]
fn final_identity_failure_retains_completed_publication_fact() {
    let fixture = Fixture::new();
    fixture.executable();
    let pin = fixture.pin();
    let error = pin
        .publish_inner(
            &fixture.stage,
            OsStr::new("application"),
            || {},
            || {
                fs::rename(&fixture.stage, fixture.root.join("old-stage")).unwrap();
                fs::create_dir(&fixture.stage).unwrap();
            },
        )
        .unwrap_err();
    assert!(error.published);
    assert_eq!(
        fs::read(fixture.root.join("program")).unwrap(),
        b"owned executable"
    );
}
#[test]
fn publication_requires_an_unchanged_regular_executable() {
    let fixture = Fixture::new();
    let pin = fixture.pin();
    let source = fixture.stage.join("application");
    fs::write(&source, b"not executable").unwrap();
    assert!(
        pin.publish(&fixture.stage, OsStr::new("application"))
            .is_err()
    );
    fs::remove_file(&source).unwrap();
    symlink("elsewhere", &source).unwrap();
    assert!(
        pin.publish(&fixture.stage, OsStr::new("application"))
            .is_err()
    );
    fs::remove_file(&source).unwrap();
    fs::create_dir(&source).unwrap();
    assert!(
        pin.publish(&fixture.stage, OsStr::new("application"))
            .is_err()
    );
    assert!(!fixture.root.join("program").exists());
}
#[test]
fn exact_receipt_and_name_boundaries_precede_publication() {
    let fixture = Fixture::new();
    let pin = fixture.pin();
    let receipt = pin.metadata_bytes();
    drop(pin);
    assert_eq!(
        PinnedPublication::capture(&fixture.stage, OsStr::new("program"), receipt)
            .unwrap()
            .metadata_bytes(),
        receipt
    );
    let error = PinnedPublication::capture(&fixture.stage, OsStr::new("program"), receipt - 1)
        .err()
        .unwrap();
    assert!(matches!(error.failure, Failure::Limit { .. }));
    for value in ["", ".", "..", "a/b", "bad\0name"] {
        assert!(PinnedPublication::capture(&fixture.stage, OsStr::new(value), MAXIMUM).is_err());
    }
    let long = "x".repeat(MAX_PATH + 1);
    assert!(PinnedPublication::capture(&fixture.stage, OsStr::new(&long), MAXIMUM).is_err());
    assert!(!fixture.root.join("program").exists());
}
