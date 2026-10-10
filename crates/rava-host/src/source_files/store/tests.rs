use super::*;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rava-input-store-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
    fn store(&self) -> InputStore {
        InputStore::open(&self.0).unwrap()
    }
    fn path(&self, class: ObjectClass, digest: &str) -> PathBuf {
        match class {
            ObjectClass::Object => self.0.join("objects/sha256").join(digest),
            ObjectClass::Index => self.0.join("indexes").join(format!("{digest}.json")),
        }
    }
    fn pending(&self) -> Vec<PathBuf> {
        [self.0.join("objects/sha256"), self.0.join("indexes")]
            .into_iter()
            .flat_map(|dir| fs::read_dir(dir).unwrap())
            .map(|entry| entry.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .as_bytes()
                    .starts_with(b".rava.input-")
            })
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn key(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

#[test]
fn exact_objects_indexes_reuse_and_pins() {
    let f = Fixture::new();
    let store = f.store();
    for class in [ObjectClass::Object, ObjectClass::Index] {
        let bytes = b"{\"content\":42}\n";
        let digest = key(bytes);
        assert!(store.put(class, &digest, bytes, bytes.len()).unwrap());
        assert!(!store.put(class, &digest, bytes, bytes.len()).unwrap());
        let input = store
            .read(class, &digest, bytes.len(), bytes.len())
            .unwrap();
        assert_eq!(input.bytes(), bytes);
        assert_eq!(input.capacity(), bytes.len());
        let other = File::open(f.path(class, &digest)).unwrap();
        assert!(other.try_lock().is_err());
        assert!(!store.put(class, &digest, bytes, bytes.len()).unwrap());
        drop(input);
        other.try_lock().unwrap();
        other.unlock().unwrap();
    }
    assert!(f.pending().is_empty());
}
#[test]
fn transferred_pin_keeps_object_ownership_until_its_consumer_drops() {
    let f = Fixture::new();
    let store = f.store();
    for class in [ObjectClass::Object, ObjectClass::Index] {
        let bytes = b"retained source";
        let digest = key(bytes);
        store.put(class, &digest, bytes, bytes.len()).unwrap();
        let input = store
            .read(class, &digest, bytes.len(), bytes.len())
            .unwrap();
        assert_eq!(input.bytes(), bytes);
        let pin = input.into_pin();
        let other = File::open(f.path(class, &digest)).unwrap();
        assert!(other.try_lock().is_err());
        assert!(!store.put(class, &digest, bytes, bytes.len()).unwrap());
        drop(pin);
        other.try_lock().unwrap();
        other.unlock().unwrap();
    }
}

#[test]
fn bounded_digest_reads_admit_length_and_retain_the_checked_pin() {
    let f = Fixture::new();
    let store = f.store();
    for bytes in [b"".as_slice(), b"four"] {
        let digest = key(bytes);
        assert!(matches!(
            store
                .read_bounded(ObjectClass::Object, &digest, bytes.len())
                .err()
                .unwrap()
                .failure,
            StoreFailure::Missing
        ));
        store
            .put(ObjectClass::Object, &digest, bytes, bytes.len())
            .unwrap();
        let pin = store
            .read_bounded(ObjectClass::Object, &digest, bytes.len())
            .unwrap();
        assert_eq!(pin.bytes(), bytes);
        let file = File::open(f.path(ObjectClass::Object, &digest)).unwrap();
        assert!(file.try_lock().is_err());
        drop(pin);
        file.try_lock().unwrap();
        file.unlock().unwrap();
    }
    let digest = key(b"four");
    assert!(matches!(
        store
            .read_bounded(ObjectClass::Object, &digest, 3)
            .err()
            .unwrap()
            .failure,
        StoreFailure::Limit
    ));
    write(&f.path(ObjectClass::Object, &digest), b"evil");
    assert!(matches!(
        store
            .read_bounded(ObjectClass::Object, &digest, 4)
            .err()
            .unwrap()
            .failure,
        StoreFailure::Integrity
    ));
}
#[test]
fn digest_length_and_capacity_boundaries_preserve_objects() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"four");
    assert!(store.put(ObjectClass::Object, &digest, b"evil", 4).is_err());
    assert!(store.put(ObjectClass::Object, &digest, b"four", 3).is_err());
    assert!(!f.path(ObjectClass::Object, &digest).exists());
    store.put(ObjectClass::Object, &digest, b"four", 4).unwrap();
    for (length, maximum) in [(4, 3), (3, 4), (5, 5)] {
        assert!(
            store
                .read(ObjectClass::Object, &digest, length, maximum)
                .is_err()
        );
    }
    assert_eq!(
        store
            .read(ObjectClass::Object, &digest, 4, 4)
            .unwrap()
            .bytes(),
        b"four"
    );
    write(&f.path(ObjectClass::Object, &digest), b"evil");
    assert!(matches!(
        store
            .read(ObjectClass::Object, &digest, 4, 4)
            .err()
            .unwrap()
            .failure,
        StoreFailure::Integrity
    ));
    assert!(matches!(
        store
            .put(ObjectClass::Object, &digest, b"four", 4)
            .unwrap_err()
            .failure,
        StoreFailure::Integrity
    ));
    assert_eq!(
        fs::read(f.path(ObjectClass::Object, &digest)).unwrap(),
        b"evil"
    );
}
#[test]
fn missing_empty_and_invalid_names() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"");
    assert!(matches!(
        store
            .read(ObjectClass::Object, &digest, 0, 0)
            .err()
            .unwrap()
            .failure,
        StoreFailure::Missing
    ));
    store.put(ObjectClass::Object, &digest, b"", 0).unwrap();
    assert!(
        store
            .read(ObjectClass::Object, &digest, 0, 0)
            .unwrap()
            .bytes()
            .is_empty()
    );
    for invalid in ["../outside", &"A".repeat(64), &"a".repeat(63)] {
        assert!(store.put(ObjectClass::Object, invalid, b"", 0).is_err());
    }
}
#[test]
fn symlinks_hardlinks_fifo_and_executables_are_refused() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"one");
    let path = f.path(ObjectClass::Object, &digest);
    let original = f.0.join("original");
    write(&original, b"one");
    symlink(&original, &path).unwrap();
    assert!(store.read(ObjectClass::Object, &digest, 3, 3).is_err());
    fs::remove_file(&path).unwrap();
    fs::hard_link(&original, &path).unwrap();
    assert!(store.read(ObjectClass::Object, &digest, 3, 3).is_err());
    fs::remove_file(&path).unwrap();
    let fifo = cstr(path.as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(store.read(ObjectClass::Object, &digest, 3, 3).is_err());
    assert!(store.put(ObjectClass::Object, &digest, b"one", 3).is_err());
    fs::remove_file(&path).unwrap();
    write(&path, b"one");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(store.read(ObjectClass::Object, &digest, 3, 3).is_err());
    assert_eq!(fs::read(original).unwrap(), b"one");
}
#[test]
fn root_modes_aliases_and_descendant_replacement_are_checked() {
    let outer = Fixture::new();
    let root = outer.0.join("cache");
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let alias = outer.0.join("alias");
    symlink(&root, &alias).unwrap();
    assert!(InputStore::open(&alias).is_err());
    let outer_alias = outer.0.join("outer-alias");
    symlink(&outer.0, &outer_alias).unwrap();
    assert!(InputStore::open(&outer_alias.join("cache")).is_err());
    assert!(InputStore::open(&root.join("..").join("cache")).is_err());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o770)).unwrap();
    assert!(InputStore::open(&root).is_err());
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let store = InputStore::open(&root).unwrap();
    fs::rename(root.join("objects/sha256"), root.join("old-hashes")).unwrap();
    symlink("../old-hashes", root.join("objects/sha256")).unwrap();
    assert!(store.put(ObjectClass::Object, &key(b"x"), b"x", 1).is_err());
    fs::remove_file(root.join("objects/sha256")).unwrap();
    fs::rename(root.join("old-hashes"), root.join("objects/sha256")).unwrap();
    fs::rename(&root, outer.0.join("moved")).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    assert!(store.put(ObjectClass::Object, &key(b"x"), b"x", 1).is_err());
    assert!(fs::read_dir(root).unwrap().next().is_none());
}
#[test]
fn guard_release_is_explicit_with_an_inherited_description() {
    let f = Fixture::new();
    let store = f.store();
    let guard = Guard::acquire(&store.root, true).unwrap();
    let inherited = guard.file.try_clone().unwrap();
    assert!(Guard::acquire(&store.root, true).is_err());
    drop(guard);
    let next = Guard::acquire(&store.root, true).unwrap();
    drop(inherited);
    assert!(Guard::acquire(&store.root, true).is_err());
    drop(next);
    assert!(store.put(ObjectClass::Object, &key(b"x"), b"x", 1).unwrap());
}
#[test]
fn separate_guard_descriptions_serialize_and_reject_replacement() {
    let f = Fixture::new();
    let store = f.store();
    let guard = Guard::acquire(&store.root, true).unwrap();
    assert!(store.put(ObjectClass::Object, &key(b"x"), b"x", 1).is_err());
    assert!(store.read(ObjectClass::Object, &key(b"x"), 1, 1).is_err());
    drop(guard);
    let error = store
        .put_with(
            ObjectClass::Object,
            &key(b"x"),
            b"x",
            1,
            || {
                fs::rename(f.0.join(".rava.cache.guard"), f.0.join("old-guard"))?;
                write(&f.0.join(".rava.cache.guard"), b"");
                Ok(())
            },
            |dir| dir.sync_all(),
        )
        .unwrap_err();
    assert!(!error.published);
    assert!(f.pending().is_empty());
    assert!(!f.path(ObjectClass::Object, &key(b"x")).exists());
}
#[test]
fn create_only_publication_preserves_intervening_destination() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"one");
    let path = f.path(ObjectClass::Object, &digest);
    let error = store
        .put_with(
            ObjectClass::Object,
            &digest,
            b"one",
            3,
            || {
                write(&path, b"other");
                Ok(())
            },
            |dir| dir.sync_all(),
        )
        .unwrap_err();
    assert!(!error.published);
    assert_eq!(fs::read(path).unwrap(), b"other");
    assert!(f.pending().is_empty());
}
#[test]
fn sync_failure_reports_publication_and_validation_failure_cleans_its_stage() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"one");
    let error = store
        .put_with(
            ObjectClass::Object,
            &digest,
            b"one",
            3,
            || Err(io::Error::other("validation")),
            |dir| dir.sync_all(),
        )
        .unwrap_err();
    assert!(!error.published);
    assert!(f.pending().is_empty());
    assert!(!f.path(ObjectClass::Object, &digest).exists());
    let error = store
        .put_with(
            ObjectClass::Object,
            &digest,
            b"one",
            3,
            || Ok(()),
            |_| Err(io::Error::other("sync")),
        )
        .unwrap_err();
    assert!(error.published);
    assert_eq!(
        fs::read(f.path(ObjectClass::Object, &digest)).unwrap(),
        b"one"
    );
    assert!(f.pending().is_empty());
}
#[test]
fn replaced_staging_path_survives_failed_publication() {
    let f = Fixture::new();
    let store = f.store();
    let digest = key(b"one");
    let error = store
        .put_with(
            ObjectClass::Object,
            &digest,
            b"one",
            3,
            || {
                let pending = f.pending().pop().unwrap();
                fs::rename(&pending, f.0.join("original-stage"))?;
                write(&pending, b"other");
                Ok(())
            },
            |dir| dir.sync_all(),
        )
        .unwrap_err();
    assert!(!error.published);
    assert!(error.cleanup.is_some());
    assert_eq!(fs::read(&f.pending()[0]).unwrap(), b"other");
}
#[cfg(target_os = "macos")]
#[test]
fn extended_cache_acl_is_refused() {
    let f = Fixture::new();
    let output = std::process::Command::new("/bin/chmod")
        .arg("+a")
        .arg("everyone allow readattr")
        .arg(&f.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(InputStore::open(&f.0).is_err());
}

#[cfg(target_os = "linux")]
#[test]
fn extended_cache_acl_is_refused() {
    let f = Fixture::new();
    let root = File::open(&f.0).unwrap();
    let mut acl = 2u32.to_le_bytes().to_vec();
    // A zero ACL mask leaves mode0700 while retaining an extended named entry.
    for (tag, perm, id) in [
        (1u16, 7u16, u32::MAX),
        (2, 4, 12345),
        (4, 0, u32::MAX),
        (16, 0, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(perm.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    assert_eq!(
        unsafe {
            libc::fsetxattr(
                root.as_raw_fd(),
                c"system.posix_acl_access".as_ptr(),
                acl.as_ptr().cast(),
                acl.len(),
                0,
            )
        },
        0
    );
    assert_eq!(root.metadata().unwrap().mode() & 0o777, 0o700);
    assert!(InputStore::open(&f.0).is_err());
}

#[test]
fn cache_writer_child() {
    let Some(path) = std::env::var_os("RAVA_INPUT_STORE_CHILD") else {
        return;
    };
    let path = PathBuf::from(path);
    let store = InputStore::open(&path).unwrap();
    let _guard = Guard::acquire(&store.root, true).unwrap();
    fs::write(path.join("child-ready"), b"ready").unwrap();
    std::thread::sleep(std::time::Duration::from_secs(30));
}

#[test]
fn killed_writer_releases_kernel_ownership() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let f = Fixture::new();
    let store = f.store();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "source_files::store::tests::cache_writer_child",
            "--nocapture",
        ])
        .env("RAVA_INPUT_STORE_CHILD", &f.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f.0.join("child-ready").exists()
        && Instant::now() < deadline
        && child.try_wait().unwrap().is_none()
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    let ready = f.0.join("child-ready").exists();
    let refused = store
        .put(ObjectClass::Object, &key(b"new"), b"new", 3)
        .is_err();
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    child.wait().unwrap();
    assert!(ready, "child failed to acquire the writer guard");
    assert!(refused);
    assert!(
        store
            .put(ObjectClass::Object, &key(b"new"), b"new", 3)
            .unwrap()
    );
}
#[test]
fn pins_release_while_a_duplicate_descriptor_stays_open() {
    // A forked child shares a pin's open description until exec.
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let f = Fixture::new();
    let store = f.store();
    let bytes = b"{\"content\":7}\n";
    let digest = key(bytes);
    store
        .put(ObjectClass::Object, &digest, bytes, bytes.len())
        .unwrap();
    let path = f.path(ObjectClass::Object, &digest);
    let input = store
        .read(ObjectClass::Object, &digest, bytes.len(), bytes.len())
        .unwrap();
    let duplicate = unsafe { OwnedFd::from_raw_fd(libc::dup(input._file.as_raw_fd())) };
    drop(input);
    drop(LockedFile::exclusive(File::open(&path).unwrap()).unwrap());
    drop(duplicate);
    let pin = store
        .read(ObjectClass::Object, &digest, bytes.len(), bytes.len())
        .unwrap()
        .into_pin();
    let duplicate = unsafe { OwnedFd::from_raw_fd(libc::dup(pin._file.as_raw_fd())) };
    drop(pin);
    drop(LockedFile::exclusive(File::open(&path).unwrap()).unwrap());
    drop(duplicate);
}
