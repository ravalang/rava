//! Two-file project publication on macOS/Linux, using pinned owned descriptors.
//!
//! Unsafe calls use checked single-component C strings and live File descriptors.
//! New descriptors immediately become owned Files; directory streams own a dup.
//! Publication is an OS no-replace directory rename, never a check/replace pair.
#![allow(unsafe_code)]
use std::{
    ffi::{CStr, CString, OsString},
    fs::{File, Metadata},
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{FileExt, MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const FILES: [&str; 2] = ["application.rava", "rava.toml"];
static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub enum Failure {
    Target,
    Changed,
    Io(io::Error),
}
#[derive(Debug)]
pub struct Error {
    pub failure: Failure,
    pub stage: &'static str,
    pub published: bool,
    pub cleanup: Option<String>,
}
fn error(stage: &'static str, failure: Failure) -> Error {
    Error {
        failure,
        stage,
        published: false,
        cleanup: None,
    }
}
fn io_error(stage: &'static str, cause: io::Error) -> Error {
    error(stage, Failure::Io(cause))
}
fn changed(stage: &'static str) -> Error {
    error(stage, Failure::Changed)
}
fn name(bytes: &[u8]) -> io::Result<CString> {
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected one ordinary path component",
        ));
    }
    CString::new(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in filename"))
}
fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}
fn open_at(parent: &File, name: &CStr, flags: i32, mode: libc::mode_t) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn open_parent(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
}
fn same_contents(file: &File, expected: &[u8]) -> io::Result<bool> {
    if file.metadata()?.len() != expected.len() as u64 {
        return Ok(false);
    }
    let mut offset = 0usize;
    let mut buffer = [0u8; 4096];
    while offset < expected.len() {
        let count = file.read_at(
            &mut buffer[..(expected.len() - offset).min(4096)],
            offset as u64,
        )?;
        if count == 0 || buffer[..count] != expected[offset..offset + count] {
            return Ok(false);
        }
        offset += count;
    }
    Ok(file.read_at(&mut buffer[..1], offset as u64)? == 0)
}

/// Read directory names against the pinned descriptor, with a tiny bounded inventory.
fn inventory(directory: &File) -> io::Result<Vec<Vec<u8>>> {
    let fd = unsafe { libc::fcntl(directory.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let failure = io::Error::last_os_error();
        unsafe {
            libc::close(fd);
        }
        return Err(failure);
    }
    struct Directory(*mut libc::DIR);
    impl Drop for Directory {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0);
            }
        }
    }
    let stream = Directory(stream);
    unsafe {
        libc::rewinddir(stream.0);
    }
    let mut names = Vec::new();
    loop {
        // The stream owns its descriptor and each entry lives until the next read.
        #[cfg(target_os = "macos")]
        unsafe {
            *libc::__error() = 0;
        }
        #[cfg(target_os = "linux")]
        unsafe {
            *libc::__errno_location() = 0;
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            let failure = io::Error::last_os_error();
            if failure.raw_os_error() != Some(0) {
                return Err(failure);
            }
            break;
        }
        let bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        if names.len() == FILES.len() {
            return Err(io::Error::other("staging directory has extra entries"));
        }
        names.push(bytes.to_vec());
    }
    names.sort();
    Ok(names)
}

struct StagedFile {
    name: CString,
    file: File,
    expected: Vec<u8>,
}

pub struct PreparedProject {
    selected_parent: PathBuf,
    parent: File,
    destination: CString,
    stage_name: CString,
    stage_path: PathBuf,
    stage: File,
    files: Vec<StagedFile>,
    published: bool,
    settled: bool,
}
impl PreparedProject {
    pub fn prepare(destination: &Path, files: &[(&str, &[u8])]) -> Result<Self, Error> {
        if files.len() != FILES.len()
            || FILES.iter().any(|expected| {
                files
                    .iter()
                    .filter(|(actual, _)| actual == expected)
                    .count()
                    != 1
            })
        {
            return Err(error("selection", Failure::Target));
        }
        let raw = destination.as_os_str().as_bytes();
        let leaf = raw.rsplit(|byte| *byte == b'/').next().unwrap_or_default();
        let destination_name = name(leaf).map_err(|cause| io_error("selection", cause))?;
        let absolute =
            std::path::absolute(destination).map_err(|cause| io_error("selection", cause))?;
        let selected_parent = absolute
            .parent()
            .ok_or_else(|| error("selection", Failure::Target))?
            .to_owned();
        let parent = open_parent(&selected_parent).map_err(|cause| io_error("selection", cause))?;
        // fstatat with AT_SYMLINK_NOFOLLOW sees dangling links as existing entries.
        let mut status = std::mem::MaybeUninit::<libc::stat>::uninit();
        let exists = unsafe {
            libc::fstatat(
                parent.as_raw_fd(),
                destination_name.as_ptr(),
                status.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if exists == 0 {
            return Err(error("selection", Failure::Target));
        }
        let absent = io::Error::last_os_error();
        if absent.kind() != io::ErrorKind::NotFound {
            return Err(io_error("selection", absent));
        }

        let mut attempts = 0;
        let stage_name = loop {
            if attempts == 64 {
                return Err(io_error(
                    "staging",
                    io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "exclusive staging names are occupied",
                    ),
                ));
            }
            attempts += 1;
            let candidate = name(
                format!(
                    ".rava-init-{}-{}",
                    std::process::id(),
                    NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
                )
                .as_bytes(),
            )
            .unwrap();
            let result = unsafe { libc::mkdirat(parent.as_raw_fd(), candidate.as_ptr(), 0o700) };
            if result == 0 {
                break candidate;
            }
            let cause = io::Error::last_os_error();
            if cause.kind() != io::ErrorKind::AlreadyExists {
                return Err(io_error("staging", cause));
            }
        };
        let stage_path = selected_parent.join(OsString::from_vec(stage_name.as_bytes().to_vec()));
        let stage = open_at(&parent, &stage_name, libc::O_RDONLY | libc::O_DIRECTORY, 0).map_err(
            |cause| {
                let mut failure = io_error("staging", cause);
                failure.cleanup = Some(stage_path.display().to_string());
                failure
            },
        )?;
        let mut prepared = Self {
            selected_parent,
            parent,
            destination: destination_name,
            stage_name,
            stage_path,
            stage,
            files: Vec::new(),
            published: false,
            settled: false,
        };
        for expected_name in FILES {
            let (_, expected) = files
                .iter()
                .find(|(actual, _)| *actual == expected_name)
                .unwrap();
            let result = (|| {
                let name = name(expected_name.as_bytes()).unwrap();
                let file = open_at(
                    &prepared.stage,
                    &name,
                    libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
                    0o600,
                )?;
                prepared.files.push(StagedFile {
                    name,
                    file,
                    expected: expected.to_vec(),
                });
                let staged = prepared.files.last_mut().unwrap();
                staged.file.write_all(expected)?;
                staged.file.sync_all()
            })();
            if let Err(cause) = result {
                let mut failure = io_error("writing", cause);
                prepared.cleanup_error(&mut failure);
                return Err(failure);
            }
        }
        Ok(prepared)
    }
    pub fn staging_path(&self) -> &Path {
        &self.stage_path
    }

    fn check_stage(&self, complete: bool) -> Result<(), Error> {
        let reopened = open_at(
            &self.parent,
            &self.stage_name,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )
        .map_err(|_| changed("publication"))?;
        if identity(
            &reopened
                .metadata()
                .map_err(|cause| io_error("publication", cause))?,
        ) != identity(
            &self
                .stage
                .metadata()
                .map_err(|cause| io_error("publication", cause))?,
        ) {
            return Err(changed("publication"));
        }
        let names = inventory(&self.stage).map_err(|_| changed("publication"))?;
        let mut expected_names = self
            .files
            .iter()
            .map(|file| file.name.as_bytes().to_vec())
            .collect::<Vec<_>>();
        expected_names.sort();
        if names != expected_names || complete && names.len() != FILES.len() {
            return Err(changed("publication"));
        }
        for staged in &self.files {
            let reopened = open_at(&self.stage, &staged.name, libc::O_RDONLY, 0)
                .map_err(|_| changed("publication"))?;
            let current = reopened
                .metadata()
                .map_err(|cause| io_error("publication", cause))?;
            let owned = staged
                .file
                .metadata()
                .map_err(|cause| io_error("publication", cause))?;
            if !current.is_file()
                || current.nlink() != 1
                || identity(&current) != identity(&owned)
                || !same_contents(&reopened, &staged.expected)
                    .map_err(|cause| io_error("publication", cause))?
            {
                return Err(changed("publication"));
            }
        }
        Ok(())
    }
    fn recheck(&self) -> Result<(), Error> {
        let selected = open_parent(&self.selected_parent).map_err(|_| changed("publication"))?;
        if identity(
            &selected
                .metadata()
                .map_err(|cause| io_error("publication", cause))?,
        ) != identity(
            &self
                .parent
                .metadata()
                .map_err(|cause| io_error("publication", cause))?,
        ) {
            return Err(changed("publication"));
        }
        self.check_stage(true)
    }
    fn cleanup(&mut self) -> Result<(), Error> {
        if self.published || self.settled {
            return Ok(());
        }
        self.check_stage(false)?;
        for staged in &self.files {
            if unsafe { libc::unlinkat(self.stage.as_raw_fd(), staged.name.as_ptr(), 0) } != 0 {
                return Err(io_error("staging", io::Error::last_os_error()));
            }
        }
        if unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.stage_name.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        } != 0
        {
            return Err(io_error("staging", io::Error::last_os_error()));
        }
        self.settled = true;
        Ok(())
    }
    fn cleanup_error(&mut self, failure: &mut Error) {
        if let Err(cleanup) = self.cleanup() {
            failure.cleanup = Some(format!(
                "{} ({:?})",
                self.stage_path.display(),
                cleanup.failure
            ));
        }
    }
    pub fn abort(mut self) -> Result<(), Error> {
        let result = self.cleanup();
        self.settled = true;
        result.map_err(|mut failure| {
            failure.cleanup = Some(self.stage_path.display().to_string());
            failure
        })
    }
    pub fn publish(self) -> Result<(), Error> {
        self.publish_sync(File::sync_all)
    }
    fn publish_sync(
        mut self,
        synchronize_parent: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<(), Error> {
        let before = self
            .recheck()
            .and_then(|()| {
                self.stage
                    .sync_all()
                    .map_err(|cause| io_error("synchronization", cause))
            })
            .and_then(|()| self.recheck());
        if let Err(mut failure) = before {
            self.cleanup_error(&mut failure);
            self.settled = true;
            return Err(failure);
        }
        let result = rename_no_replace(&self.parent, &self.stage_name, &self.destination);
        if let Err(cause) = result {
            let mut failure = io_error("publication", cause);
            self.cleanup_error(&mut failure);
            self.settled = true;
            return Err(failure);
        }
        self.published = true;
        self.settled = true;
        synchronize_parent(&self.parent).map_err(|cause| {
            let mut failure = io_error("synchronization", cause);
            failure.published = true;
            failure
        })
    }
}
impl Drop for PreparedProject {
    fn drop(&mut self) {
        if !self.settled {
            let _ = self.cleanup();
        }
    }
}

fn rename_no_replace(parent: &File, from: &CStr, to: &CStr) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            parent.as_raw_fd(),
            from.as_ptr(),
            parent.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "ri-{}-{}",
                std::process::id(),
                NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    const INPUT: [(&str, &[u8]); 2] = [
        ("rava.toml", b"manifest\n"),
        ("application.rava", b"source\n"),
    ];

    #[test]
    fn successful_publication_has_exact_two_files() {
        let temp = Temp::new();
        let destination = temp.0.join("project");
        let prepared = PreparedProject::prepare(&destination, &INPUT).unwrap();
        let staging = prepared.staging_path().to_owned();
        prepared.publish().unwrap();
        assert!(!staging.exists());
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        for (name, bytes) in INPUT {
            assert_eq!(fs::read(destination.join(name)).unwrap(), bytes);
        }
    }
    #[test]
    fn parent_sync_failure_preserves_published_project() {
        let temp = Temp::new();
        let destination = temp.0.join("project");
        let prepared = PreparedProject::prepare(&destination, &INPUT).unwrap();
        let failure = prepared
            .publish_sync(|_| Err(io::Error::other("injected directory sync failure")))
            .unwrap_err();
        assert!(failure.published);
        assert_eq!(failure.stage, "synchronization");
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 2);
        for (name, expected) in INPUT {
            assert_eq!(fs::read(destination.join(name)).unwrap(), expected);
        }
    }
    #[test]
    fn every_existing_leaf_is_preserved_including_dangling_link() {
        let temp = Temp::new();
        fs::write(temp.0.join("file"), "keep").unwrap();
        fs::create_dir(temp.0.join("empty")).unwrap();
        symlink("missing", temp.0.join("link")).unwrap();
        for name in ["file", "empty", "link"] {
            assert!(PreparedProject::prepare(&temp.0.join(name), &INPUT).is_err());
        }
        assert_eq!(fs::read_to_string(temp.0.join("file")).unwrap(), "keep");
        assert_eq!(
            fs::read_link(temp.0.join("link")).unwrap(),
            Path::new("missing")
        );
    }
    #[test]
    fn concurrent_preparations_have_one_publisher() {
        let temp = Temp::new();
        let destination = temp.0.join("project");
        let a = PreparedProject::prepare(&destination, &INPUT).unwrap();
        let b = PreparedProject::prepare(&destination, &INPUT).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let second = barrier.clone();
        let thread = std::thread::spawn(move || {
            second.wait();
            a.publish()
        });
        barrier.wait();
        let result = b.publish();
        assert_ne!(result.is_ok(), thread.join().unwrap().is_ok());
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 1);
    }
    #[test]
    fn swapped_or_edited_stage_is_preserved_and_never_published() {
        for substitution in ["content", "identity", "extra", "link", "fifo", "directory"] {
            let temp = Temp::new();
            let destination = temp.0.join("project");
            let prepared = PreparedProject::prepare(&destination, &INPUT).unwrap();
            let stage = prepared.staging_path().to_owned();
            let file = stage.join("application.rava");
            match substitution {
                "content" => fs::write(&file, "changed").unwrap(),
                "identity" => {
                    fs::remove_file(&file).unwrap();
                    fs::write(&file, b"source\n").unwrap();
                }
                "extra" => fs::write(stage.join("extra"), "keep").unwrap(),
                "link" => {
                    fs::remove_file(&file).unwrap();
                    symlink("missing", &file).unwrap();
                }
                "fifo" => {
                    fs::remove_file(&file).unwrap();
                    let path = CString::new(file.as_os_str().as_bytes()).unwrap();
                    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
                }
                _ => {
                    fs::rename(&stage, stage.with_extension("old")).unwrap();
                    fs::create_dir(&stage).unwrap();
                }
            }
            let failure = prepared.publish().unwrap_err();
            assert!(!failure.published);
            assert!(failure.cleanup.is_some());
            assert!(!destination.exists());
            assert!(stage.exists());
        }
    }
    #[test]
    fn selected_parent_alias_is_rechecked_and_pinned_cleanup_stays_owned() {
        let temp = Temp::new();
        let first = temp.0.join("first");
        let second = temp.0.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let alias = temp.0.join("alias");
        symlink(&first, &alias).unwrap();
        let prepared = PreparedProject::prepare(&alias.join("project"), &INPUT).unwrap();
        fs::remove_file(&alias).unwrap();
        symlink(&second, &alias).unwrap();
        assert!(prepared.publish().is_err());
        assert_eq!(fs::read_dir(first).unwrap().count(), 0);
        assert_eq!(fs::read_dir(second).unwrap().count(), 0);
    }
    #[test]
    fn invalid_leaves_and_explicit_abort_publish_nothing() {
        let temp = Temp::new();
        for leaf in ["", ".", ".."] {
            assert!(
                PreparedProject::prepare(
                    &PathBuf::from(format!("{}/{leaf}", temp.0.display())),
                    &INPUT
                )
                .is_err()
            );
        }
        PreparedProject::prepare(&temp.0.join("project"), &INPUT)
            .unwrap()
            .abort()
            .unwrap();
        assert_eq!(fs::read_dir(&temp.0).unwrap().count(), 0);
    }
}
