//! No-follow toolchain-source reads retain descriptor ownership on Unix hosts.
use rava_host::source_files::SourceDirectory;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-standard-source-handles-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn descendant_paths_are_relative_ordinary_components_and_regular_files() {
    let f = Fixture::new();
    fs::create_dir(f.0.join("module")).unwrap();
    fs::write(f.0.join("module/source.rava"), b"verified bytes").unwrap();
    let directory = SourceDirectory::open(&f.0).unwrap();
    for path in [
        "",
        "/absolute",
        ".",
        "..",
        "module/../module/source.rava",
        "module/./source.rava",
        "module//source.rava",
        "module/source.rava/",
        "module",
        "module/source\0.rava",
        "absent",
    ] {
        assert!(directory.open_regular(Path::new(path)).is_err(), "{path:?}");
    }
    let mut text = String::new();
    directory
        .open_regular(Path::new("module/source.rava"))
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "verified bytes");
}

#[test]
fn root_and_descendant_symlinks_are_refused_and_pinned_files_survive_rename() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let root = f.0.join("library");
    fs::create_dir_all(root.join("module")).unwrap();
    fs::write(root.join("module/source.rava"), b"original").unwrap();
    symlink(&root, f.0.join("root-alias")).unwrap();
    assert!(SourceDirectory::open(&f.0.join("root-alias")).is_err());
    symlink("module", root.join("directory-alias")).unwrap();
    symlink("source.rava", root.join("module/file-alias")).unwrap();
    let directory = SourceDirectory::open(&root).unwrap();
    for path in ["directory-alias/source.rava", "module/file-alias"] {
        assert!(directory.open_regular(Path::new(path)).is_err());
    }
    let mut opened = directory
        .open_regular(Path::new("module/source.rava"))
        .unwrap();
    fs::rename(&root, f.0.join("moved")).unwrap();
    fs::create_dir_all(root.join("module")).unwrap();
    fs::write(root.join("module/source.rava"), b"replacement").unwrap();
    let mut original = String::new();
    opened.read_to_string(&mut original).unwrap();
    assert_eq!(original, "original");
    let mut pinned = String::new();
    directory
        .open_regular(Path::new("module/source.rava"))
        .unwrap()
        .read_to_string(&mut pinned)
        .unwrap();
    assert_eq!(pinned, "original");
}

#[test]
fn fifo_sources_and_parents_are_refused_without_reading() {
    let f = Fixture::new();
    let pipe = f.0.join("pipe");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let directory = SourceDirectory::open(&f.0).unwrap();
    assert!(SourceDirectory::open(&pipe).is_err());
    assert!(directory.open_regular(Path::new("pipe")).is_err());
    assert!(
        directory
            .open_regular(Path::new("pipe/source.rava"))
            .is_err()
    );
}
