use super::*;
use std::fs;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-lock-baseline-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn root(&self) -> PathBuf {
        self.0.join("application")
    }
    fn setup(&self) -> PathBuf {
        let root = self.root();
        fs::create_dir(&root).unwrap();
        root
    }
    fn pending(&self) -> Vec<PathBuf> {
        fs::read_dir(self.root())
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".rava.lock.pending-")
            })
            .collect()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn publish(baseline: &Baseline, bytes: &[u8]) -> Result<(), Error<&'static str>> {
    baseline.publish(bytes, || Ok(()))
}
#[test]
fn read_only_revalidation_retains_absence_bytes_and_directory_identity() {
    let f = Fixture::new();
    let root = f.setup();
    let absent = Baseline::capture(&root, 128).unwrap();
    absent.revalidate().unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::write(root.join("rava.lock"), b"first\n").unwrap();
    assert!(!absent.revalidate().unwrap_err().published);
    let existing = Baseline::capture(&root, 128).unwrap();
    existing.revalidate().unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    fs::write(root.join("replacement"), b"first\n").unwrap();
    fs::rename(root.join("replacement"), root.join("rava.lock")).unwrap();
    assert!(!existing.revalidate().unwrap_err().published);
    let current = Baseline::capture(&root, 128).unwrap();
    fs::rename(&root, f.0.join("original-directory")).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("rava.lock"), b"first\n").unwrap();
    assert!(!current.revalidate().unwrap_err().published);
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"first\n");
}
#[test]
fn captured_absence_and_existing_bytes_publish_exactly() {
    let f = Fixture::new();
    let root = f.setup();
    let absent = Baseline::capture(&root, 128).unwrap();
    assert!(absent.bytes().is_none());
    publish(&absent, b"first\n").unwrap();
    let previous = Baseline::capture(&root, 128).unwrap();
    assert_eq!(previous.bytes(), Some(b"first\n".as_slice()));
    publish(&previous, b"second\n").unwrap();
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"second\n");
    assert!(f.pending().is_empty());
}
#[test]
fn intervening_writer_preserves_its_bytes() {
    let f = Fixture::new();
    let root = f.setup();
    for initial in [None, Some(b"previous".as_slice())] {
        if let Some(bytes) = initial {
            fs::write(root.join("rava.lock"), bytes).unwrap();
        }
        let baseline = Baseline::capture(&root, 128).unwrap();
        fs::write(root.join("rava.lock"), b"intervening").unwrap();
        let error = publish(&baseline, b"replacement").unwrap_err();
        assert!(!error.published);
        assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"intervening");
        fs::remove_file(root.join("rava.lock")).unwrap();
    }
}
#[test]
fn same_byte_path_replacement_conflicts() {
    let f = Fixture::new();
    let root = f.setup();
    fs::write(root.join("rava.lock"), b"same").unwrap();
    let baseline = Baseline::capture(&root, 128).unwrap();
    fs::rename(root.join("rava.lock"), root.join("old")).unwrap();
    fs::write(root.join("rava.lock"), b"same").unwrap();
    assert!(publish(&baseline, b"next").is_err());
}
#[test]
fn moved_application_cannot_publish_into_replacement_directory() {
    let f = Fixture::new();
    let root = f.setup();
    let baseline = Baseline::capture(&root, 128).unwrap();
    fs::rename(&root, f.0.join("moved")).unwrap();
    fs::create_dir(&root).unwrap();
    assert!(publish(&baseline, b"next").is_err());
    assert!(!root.join("rava.lock").exists());
    assert!(!f.0.join("moved/rava.lock").exists());
}
#[test]
fn failed_source_revalidation_keeps_prior_and_cleans_temporary() {
    let f = Fixture::new();
    let root = f.setup();
    fs::write(root.join("rava.lock"), b"prior").unwrap();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let error = baseline
        .publish(b"next", || Err("source changed"))
        .unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Validation("source changed")
    ));
    assert!(!error.published);
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"prior");
    assert!(f.pending().is_empty());
}
#[test]
fn baseline_and_root_are_rechecked_after_validation() {
    let f = Fixture::new();
    let root = f.setup();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let error = baseline
        .publish(b"next", || {
            fs::write(root.join("rava.lock"), b"concurrent").unwrap();
            Ok::<_, &str>(())
        })
        .unwrap_err();
    assert!(!error.published);
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"concurrent");
    assert!(f.pending().is_empty());
}
#[test]
fn replaced_pending_file_is_preserved_and_never_published() {
    let f = Fixture::new();
    let root = f.setup();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let error = baseline
        .publish(b"next", || {
            let path = f.pending().pop().unwrap();
            fs::rename(&path, root.join("original-pending")).unwrap();
            fs::write(&path, b"replacement").unwrap();
            Ok::<_, &str>(())
        })
        .unwrap_err();
    assert!(!error.published);
    assert!(error.cleanup.is_some());
    assert!(!root.join("rava.lock").exists());
    assert_eq!(
        fs::read(f.pending().pop().unwrap()).unwrap(),
        b"replacement"
    );
}
#[test]
fn symlink_hardlink_and_guard_contention_are_refused() {
    let f = Fixture::new();
    let root = f.setup();
    fs::write(root.join("target"), b"prior").unwrap();
    std::os::unix::fs::symlink("target", root.join("rava.lock")).unwrap();
    assert!(Baseline::capture(&root, 128).is_err());
    fs::remove_file(root.join("rava.lock")).unwrap();
    fs::hard_link(root.join("target"), root.join("rava.lock")).unwrap();
    assert!(Baseline::capture(&root, 128).is_err());
    fs::remove_file(root.join("rava.lock")).unwrap();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let guard = LockedFile::exclusive(
        open_at(&baseline.directory, GUARD, libc::O_RDWR | libc::O_CREAT).unwrap(),
    )
    .unwrap();
    assert!(publish(&baseline, b"next").is_err());
    drop(guard);
    publish(&baseline, b"next").unwrap();
}
#[test]
fn exact_input_and_output_limit_is_enforced() {
    let f = Fixture::new();
    let root = f.setup();
    fs::write(root.join("rava.lock"), b"four").unwrap();
    assert!(Baseline::capture(&root, 3).is_err());
    let baseline = Baseline::capture(&root, 4).unwrap();
    assert!(publish(&baseline, b"large").is_err());
    publish(&baseline, b"fits").unwrap();
}

#[test]
fn changed_pending_contents_and_guard_are_rejected_after_validation() {
    for guard in [false, true] {
        let f = Fixture::new();
        let root = f.setup();
        let baseline = Baseline::capture(&root, 128).unwrap();
        let error = baseline
            .publish(b"next", || {
                if guard {
                    fs::rename(root.join(".rava.lock.guard"), root.join("old-guard")).unwrap();
                    fs::write(root.join(".rava.lock.guard"), b"").unwrap();
                } else {
                    fs::write(f.pending().pop().unwrap(), b"evil").unwrap();
                }
                Ok::<_, &str>(())
            })
            .unwrap_err();
        assert!(!error.published);
        assert!(!root.join("rava.lock").exists());
        assert!(f.pending().is_empty());
    }
}
#[test]
fn moved_root_during_validation_uses_pinned_cleanup() {
    let f = Fixture::new();
    let root = f.setup();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let moved = f.0.join("moved");
    let error = baseline
        .publish(b"next", || {
            fs::rename(&root, &moved).unwrap();
            fs::create_dir(&root).unwrap();
            Ok::<_, &str>(())
        })
        .unwrap_err();
    assert!(!error.published);
    assert!(!root.join("rava.lock").exists());
    assert!(!moved.join("rava.lock").exists());
    assert!(fs::read_dir(moved).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".rava.lock.pending-")
    }));
}
#[test]
fn directory_sync_failure_retains_published_state_and_new_bytes() {
    let f = Fixture::new();
    let root = f.setup();
    let baseline = Baseline::capture(&root, 128).unwrap();
    let error = baseline
        .publish_with_sync(
            b"next",
            || Ok::<_, &str>(()),
            |directory| {
                assert_eq!(
                    identity(&directory.metadata().unwrap()),
                    baseline.root_identity
                );
                Err(io::Error::other("injected directory sync failure"))
            },
        )
        .unwrap_err();
    assert!(error.published);
    assert_eq!(error.stage, "synchronize lock directory");
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"next");
    assert!(f.pending().is_empty());
}

#[test]
fn legacy_publication_captures_under_the_guard_and_shares_settlement() {
    let f = Fixture::new();
    let root = f.setup();
    fs::write(root.join("rava.lock"), b"prior").unwrap();
    let directory = SourceDirectory::open(&root).unwrap().directory;
    let guard = acquire::<&str>(&directory).unwrap();
    // A competing writer is reported before attempting to read an invalid prior.
    fs::remove_file(root.join("rava.lock")).unwrap();
    fs::create_dir(root.join("rava.lock")).unwrap();
    let error = publish_current(&root, 128, b"next", || Ok::<_, &str>(())).unwrap_err();
    assert_eq!(error.stage, "reserve lock publication");
    drop(guard);
    fs::remove_dir(root.join("rava.lock")).unwrap();
    fs::write(root.join("rava.lock"), b"changed before capture").unwrap();
    publish_current(&root, 128, b"next", || Ok::<_, &str>(())).unwrap();
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"next");
    let error = publish_current(&root, 128, b"rejected", || Err("source changed")).unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Validation("source changed")
    ));
    assert_eq!(fs::read(root.join("rava.lock")).unwrap(), b"next");
    assert!(f.pending().is_empty());
}
#[test]
fn publications_succeed_while_children_fork_and_exec() {
    // A child forked while a publication guard is locked holds a duplicate of
    // its open description until exec; releasing the guard must not wait for that duplicate.
    use std::os::unix::process::CommandExt;
    use std::sync::{Arc, atomic::AtomicBool};
    let f = Fixture::new();
    let root = f.setup();
    let stop = Arc::new(AtomicBool::new(false));
    let spawner = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let mut command = std::process::Command::new("/usr/bin/true");
                // nanosleep is async-signal-safe; the pause widens the fork-to-exec window.
                unsafe {
                    command.pre_exec(|| {
                        let pause = libc::timespec {
                            tv_sec: 0,
                            tv_nsec: 2_000_000,
                        };
                        libc::nanosleep(&pause, std::ptr::null_mut());
                        Ok(())
                    });
                }
                let _ = command.status();
            }
        })
    };
    let outcome = std::panic::catch_unwind(|| {
        for round in 0..200 {
            let first = Baseline::capture(&root, 128).unwrap();
            publish(&first, format!("{round} first\n").as_bytes()).unwrap();
            let second = Baseline::capture(&root, 128).unwrap();
            publish(&second, format!("{round} second\n").as_bytes()).unwrap();
        }
    });
    stop.store(true, Ordering::Relaxed);
    spawner.join().unwrap();
    outcome.unwrap();
}
