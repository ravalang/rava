use super::*;
use std::{
    fs,
    os::unix::fs::symlink,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-build-paths-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn current_and_relative_directory_share_the_existing_identity() {
    let expected = std::env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(current_directory(MAX_METADATA).unwrap(), expected);
    assert_eq!(
        canonical_directory(Path::new("."), MAX_METADATA).unwrap(),
        expected
    );
}

#[test]
fn canonical_directory_preserves_alias_traversal_and_unicode() {
    let fixture = Fixture::new();
    let path = fixture.0.join("diretório");
    fs::create_dir(&path).unwrap();
    fs::create_dir(path.join("child")).unwrap();
    symlink(&path, fixture.0.join("alias")).unwrap();
    let original = fixture.0.join("alias/child/..");
    assert_eq!(
        canonical_directory(&original, MAX_METADATA).unwrap(),
        path.canonicalize().unwrap()
    );
    assert!(fixture.0.join("alias").is_symlink());
}

#[test]
fn path_input_and_os_failures_remain_distinct() {
    let fixture = Fixture::new();
    let file = fixture.0.join("file");
    fs::write(&file, b"value").unwrap();
    for path in [&file, &fixture.0.join("missing")] {
        assert!(matches!(
            canonical_directory(path, MAX_METADATA),
            Err(Error::Io(_))
        ));
    }
    let nul = PathBuf::from(OsString::from_vec(b"some\0path".to_vec()));
    assert!(matches!(
        canonical_directory(&nul, MAX_METADATA),
        Err(Error::Invalid(_))
    ));
    let long = PathBuf::from("x".repeat(PATH_BYTES));
    assert!(matches!(
        canonical_directory(&long, MAX_METADATA),
        Err(Error::Limit { resource: "native directory path", maximum, observed })
            if maximum == PATH_BYTES - 1 && observed == PATH_BYTES
    ));
}

#[test]
fn resolution_admits_fixed_scratch_and_exact_returned_capacity() {
    let fixture = Fixture::new();
    let resolved = canonical_directory(&fixture.0, MAX_METADATA).unwrap();
    let exact = SCRATCH_BYTES + size_of::<PathBuf>() + resolved.capacity();
    assert_eq!(canonical_directory(&fixture.0, exact).unwrap(), resolved);
    assert!(matches!(
        canonical_directory(&fixture.0, exact - 1),
        Err(Error::Limit { resource: "native directory resolution metadata", maximum, observed })
            if maximum == exact - 1 && observed == exact
    ));
    assert!(matches!(
        current_directory(0),
        Err(Error::Limit { maximum: 0, .. })
    ));
}

#[test]
fn replacing_the_directory_between_resolution_and_reopen_is_detected() {
    let fixture = Fixture::new();
    let original = fixture.0.join("original");
    fs::create_dir(&original).unwrap();
    let result = resolve(Some(&original), MAX_METADATA, || {
        fs::rename(&original, fixture.0.join("retained")).unwrap();
        fs::create_dir(&original).unwrap();
    });
    assert!(matches!(result, Err(Error::Changed)));
}

#[test]
fn retargeting_the_original_alias_after_resolution_is_detected() {
    let fixture = Fixture::new();
    let first = fixture.0.join("first");
    let second = fixture.0.join("second");
    let alias = fixture.0.join("alias");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    symlink(&first, &alias).unwrap();
    let result = resolve(Some(&alias), MAX_METADATA, || {
        fs::remove_file(&alias).unwrap();
        symlink(&second, &alias).unwrap();
    });
    assert!(matches!(result, Err(Error::Changed)));
}
