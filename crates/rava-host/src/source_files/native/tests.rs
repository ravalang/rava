use super::*;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-native-observation-{}-{}",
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

fn root(fixture: &Fixture) -> PathBuf {
    fs::canonicalize(&fixture.0).unwrap()
}
fn names(directory: &Directory, limit: usize) -> io::Result<Vec<std::ffi::OsString>> {
    let mut names = Vec::new();
    directory.visit_names(limit, |name| {
        names.push(name.to_owned());
        Ok(())
    })?;
    names.sort();
    Ok(names)
}

#[test]
fn literal_walks_and_opened_files_keep_original_identity() {
    let fixture = Fixture::new();
    let root = root(&fixture).join("café tools 🌱");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/input file"), "original").unwrap();
    let directory = Directory::open_absolute(&root).unwrap();
    let empty = directory.open_relative(Path::new("")).unwrap();
    assert_eq!(
        directory.metadata().unwrap().ino(),
        empty.metadata().unwrap().ino()
    );
    assert!(
        Directory::open_absolute(Path::new("/"))
            .unwrap()
            .metadata()
            .unwrap()
            .is_dir()
    );
    let original = directory.open_regular(Path::new("lib/input file")).unwrap();
    fs::rename(&root, root.with_file_name("moved")).unwrap();
    fs::create_dir(&root).unwrap();
    fs::write(root.join("replacement"), "changed").unwrap();
    assert_eq!(names(&directory, 1).unwrap(), ["lib"]);
    assert_eq!(
        names(&Directory::open_absolute(&root).unwrap(), 1).unwrap(),
        ["replacement"]
    );
    let mut text = String::new();
    directory
        .open_regular(Path::new("lib/input file"))
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "original");
    assert_eq!(original.metadata().unwrap().len(), 8);
}

#[test]
fn path_grammar_bounds_precede_filesystem_access() {
    for path in [
        "",
        "relative",
        "//tmp",
        "/tmp/",
        "/tmp//a",
        "/tmp/./a",
        "/tmp/../a",
        "/tmp/\0a",
    ] {
        assert_eq!(
            Directory::open_absolute(Path::new(path))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
            "{path:?}"
        );
    }
    let ceiling = format!("/{}", "x".repeat(MAX_PATH_BYTES - 1));
    assert!(validate(Path::new(&ceiling), true, true).is_ok());
    assert!(validate(Path::new(&(ceiling + "x")), true, true).is_err());
    let components = format!("/{}", vec!["x"; MAX_COMPONENTS].join("/"));
    assert!(validate(Path::new(&components), true, true).is_ok());
    assert!(validate(Path::new(&(components + "/x")), true, true).is_err());
    let fixture = Fixture::new();
    let directory = Directory::open_absolute(&root(&fixture)).unwrap();
    for path in ["", "/input", "a/", "a//b", "a/./b", "../b", "a/../b"] {
        assert_eq!(
            directory.open_regular(Path::new(path)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
    for name in ["", ".", "..", "a/b", "a\0b"] {
        assert_eq!(
            directory.inspect(OsStr::new(name)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn symlink_components_and_fifo_inputs_are_refused_without_following() {
    let fixture = Fixture::new();
    let root = root(&fixture);
    fs::create_dir(root.join("real")).unwrap();
    fs::create_dir(root.join("real/nested")).unwrap();
    fs::write(root.join("real/nested/file"), "content").unwrap();
    symlink("real", root.join("alias")).unwrap();
    symlink("nested", root.join("real/link")).unwrap();
    symlink("file", root.join("real/nested/alias")).unwrap();
    let directory = Directory::open_absolute(&root).unwrap();
    assert!(Directory::open_absolute(&root.join("alias")).is_err());
    assert!(Directory::open_absolute(&root.join("alias/nested")).is_err());
    assert!(Directory::open_absolute(&root.join("real/link")).is_err());
    for path in [
        "alias/nested/file",
        "real/link/file",
        "real/nested/alias",
        "real",
    ] {
        assert!(directory.open_regular(Path::new(path)).is_err());
    }
    let fifo = cstr(root.join("fifo").as_os_str().as_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(directory.open_regular(Path::new("fifo")).is_err());
    assert!(directory.open_relative(Path::new("fifo")).is_err());
    assert_eq!(
        directory.inspect(OsStr::new("fifo")).unwrap().kind,
        EntryKind::Other
    );
    assert_eq!(
        directory.inspect(OsStr::new("absent")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

#[test]
fn observations_and_link_buffers_keep_bytes_and_metadata() {
    let fixture = Fixture::new();
    let root = root(&fixture);
    fs::write(root.join("file"), "hello").unwrap();
    fs::set_permissions(root.join("file"), fs::Permissions::from_mode(0o750)).unwrap();
    fs::create_dir(root.join("dir")).unwrap();
    symlink("../café/file", root.join("link")).unwrap();
    let directory = Directory::open_absolute(&root).unwrap();
    let entry = directory.inspect(OsStr::new("file")).unwrap();
    let metadata = directory
        .open_regular(Path::new("file"))
        .unwrap()
        .metadata()
        .unwrap();
    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(
        (entry.device, entry.inode, entry.length, entry.links),
        (
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.nlink()
        )
    );
    assert_eq!(entry.mode, metadata.mode());
    assert_eq!(
        (
            entry.modified_seconds,
            entry.modified_nanoseconds,
            entry.changed_seconds,
            entry.changed_nanoseconds
        ),
        (
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec()
        )
    );
    assert_eq!(
        directory.inspect(OsStr::new("dir")).unwrap().kind,
        EntryKind::Directory
    );
    assert_eq!(
        directory.inspect(OsStr::new("link")).unwrap().kind,
        EntryKind::Link
    );
    let mut buffer = [0u8; MAX_PATH_BYTES + 1];
    assert_eq!(
        directory
            .read_link(OsStr::new("link"), &mut buffer)
            .unwrap(),
        "../café/file"
    );
    assert!(
        directory
            .read_link(OsStr::new("file"), &mut buffer)
            .is_err()
    );
    buffer.fill(b'x');
    assert_eq!(
        link_result(&buffer, MAX_PATH_BYTES).unwrap().len(),
        MAX_PATH_BYTES
    );
    assert!(link_result(&buffer, MAX_PATH_BYTES + 1).is_err());
    assert!(link_result(&buffer, 0).is_err());
    buffer[0] = 0;
    assert!(link_result(&buffer, 1).is_err());
}

#[test]
fn directory_visits_are_bounded_repeatable_and_independent() {
    let fixture = Fixture::new();
    let root = root(&fixture);
    let directory = Directory::open_absolute(&root).unwrap();
    assert_eq!(directory.visit_names(0, |_| unreachable!()).unwrap(), 0);
    for name in ["z", "café 🌱", "a"] {
        fs::write(root.join(name), "").unwrap();
    }
    for _ in 0..3 {
        assert_eq!(names(&directory, 3).unwrap(), ["a", "café 🌱", "z"]);
    }
    let mut visits = 0;
    assert!(
        directory
            .visit_names(2, |_| {
                visits += 1;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(visits, 2);
    assert!(
        directory
            .visit_names(MAX_DIRECTORY_ENTRIES + 1, |_| unreachable!())
            .is_err()
    );
    let error = directory
        .visit_names(3, |_| {
            Err(io::Error::new(io::ErrorKind::Interrupted, "visitor"))
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert_eq!(
        directory
            .visit_names(3, |_| {
                assert_eq!(names(&directory, 3)?.len(), 3);
                Ok(())
            })
            .unwrap(),
        3
    );
    assert_eq!(names(&directory, 3).unwrap().len(), 3);
}
