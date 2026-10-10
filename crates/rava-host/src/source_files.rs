//! Source-file publication boundary for developer tools on macOS and Linux.
//!
//! Unsafe calls use owned descriptors and checked NUL-terminated single-component
//! names. Opened descriptors immediately become Files. Buffers passed to xattr
//! calls are bounded and remain alive for the call.
#![allow(unsafe_code)]
pub mod build_paths;
pub mod build_publication;
pub mod lock;
pub mod native;
pub mod store;
pub mod test_artifact;
pub mod test_capsule;

use std::{
    ffi::{CStr, CString},
    fs::{File, Metadata},
    io::{self, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};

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
fn io_error(stage: &'static str, error: io::Error) -> Error {
    Error {
        failure: Failure::Io(error),
        stage,
        published: false,
        cleanup: None,
    }
}
fn conflict() -> Error {
    Error {
        failure: Failure::Changed,
        stage: "recheck source identity and content",
        published: false,
        cleanup: None,
    }
}
fn target() -> Error {
    Error {
        failure: Failure::Target,
        stage: "inspect target",
        published: false,
        cleanup: None,
    }
}
fn cstr(value: &[u8]) -> io::Result<CString> {
    CString::new(value).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL in filename"))
}
fn open_at(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}
fn revision(meta: &Metadata) -> (u64, i64, i64, i64, i64, u64) {
    (
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.nlink(),
    )
}
fn contents(file: &File, expected: &[u8]) -> io::Result<bool> {
    use std::os::unix::fs::FileExt;
    let mut data = vec![0; expected.len().saturating_add(1)];
    let mut count = 0;
    while count < data.len() {
        let n = file.read_at(&mut data[count..], count as u64)?;
        if n == 0 {
            break;
        }
        count += n;
    }
    // Do not depend on shared descriptor offsets when prepared files coexist.
    Ok(&data[..count] == expected)
}

fn open_directory(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
}

/// A pinned directory used to read verified toolchain inputs. Each relative
/// component is opened against its parent's descriptor without following links.
/// Files are opened nonblocking and checked before any read can block on a FIFO.
#[derive(Debug)]
pub struct SourceDirectory {
    directory: File,
}
impl SourceDirectory {
    pub fn open(path: &Path) -> io::Result<Self> {
        let directory = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !directory.metadata()?.is_dir() {
            return Err(io::Error::other("source root is not a directory"));
        }
        Ok(Self { directory })
    }
    /// Observe the already pinned root without reopening its pathname.
    pub fn metadata(&self) -> io::Result<Metadata> {
        self.directory.metadata()
    }
    pub fn open_regular(&self, relative: &Path) -> io::Result<File> {
        let parts = relative.components().collect::<Vec<_>>();
        if parts.is_empty()
            || relative
                .as_os_str()
                .as_bytes()
                .split(|byte| *byte == b'/')
                .any(|part| matches!(part, b"" | b"." | b".."))
            || parts
                .iter()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source path must contain ordinary relative components",
            ));
        }
        let mut directory = self.directory.try_clone()?;
        for (index, part) in parts.iter().enumerate() {
            let std::path::Component::Normal(name) = part else {
                unreachable!()
            };
            let name = cstr(name.as_bytes())?;
            let final_part = index + 1 == parts.len();
            let file = open_at(
                &directory,
                &name,
                libc::O_RDONLY | if final_part { 0 } else { libc::O_DIRECTORY },
            )?;
            if final_part {
                if !file.metadata()?.is_file() {
                    return Err(io::Error::other("source input is not a regular file"));
                }
                return Ok(file);
            }
            directory = file;
        }
        unreachable!()
    }
}
/// A file whose flock lock this value owns. A fork can briefly retain a
/// CLOEXEC duplicate of the open description, which shares the lock; release unlocks
/// before the descriptor closes, so this owner's exclusion ends at drop.
pub(crate) struct LockedFile(File);
impl LockedFile {
    pub(crate) fn exclusive(file: File) -> Result<Self, std::fs::TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }
    pub(crate) fn shared(file: File) -> Result<Self, std::fs::TryLockError> {
        file.try_lock_shared()?;
        Ok(Self(file))
    }
}
impl std::ops::Deref for LockedFile {
    type Target = File;
    fn deref(&self) -> &File {
        &self.0
    }
}
impl Drop for LockedFile {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
struct Target {
    dir: File,
    source: LockedFile,
    parent: PathBuf,
    name: CString,
    baseline: Metadata,
}
impl Target {
    fn open(path: &Path, expected: &[u8]) -> Result<Self, Error> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let name = path.file_name().ok_or_else(target)?;
        let name = cstr(name.as_bytes()).map_err(|e| io_error("inspect target", e))?;
        let dir = open_directory(parent).map_err(|e| io_error("open source directory", e))?;
        if !dir
            .metadata()
            .map_err(|e| io_error("inspect source directory", e))?
            .is_dir()
        {
            return Err(target());
        }
        let source = open_at(&dir, &name, libc::O_RDONLY).map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) {
                target()
            } else {
                io_error("open source without following links", e)
            }
        })?;
        let baseline = source
            .metadata()
            .map_err(|e| io_error("inspect target", e))?;
        if !baseline.is_file() || baseline.nlink() != 1 {
            return Err(target());
        }
        let source = LockedFile::exclusive(source)
            .map_err(|e| io_error("lock source for formatting", io::Error::other(e)))?;
        if !contents(&source, expected).map_err(|e| io_error("read target", e))? {
            return Err(conflict());
        }
        Ok(Self {
            dir,
            source,
            parent: parent.to_owned(),
            name,
            baseline,
        })
    }
}
/// Validate an in-place formatting target even when no replacement is necessary.
pub fn validate(path: &Path, expected: &[u8]) -> Result<(), Error> {
    Target::open(path, expected).map(|_| ())
}

/// A fully written, metadata-preserving replacement with its source handle locked.
/// Publication requires ordinary exclusive editor ownership of the pathname;
/// POSIX rename does not provide a compare-and-swap against hostile rename writers.
pub struct Prepared {
    dir: File,
    source: LockedFile,
    output: File,
    path: PathBuf,
    parent: PathBuf,
    name: CString,
    temporary: Option<CString>,
    baseline: Metadata,
    expected: Vec<u8>,
}
impl Prepared {
    pub fn new(
        path: &Path,
        temporary_name: &str,
        expected: &[u8],
        replacement: &[u8],
    ) -> Result<Self, Error> {
        let Target {
            dir,
            source,
            parent,
            name,
            baseline,
        } = Target::open(path, expected)?;
        if temporary_name.contains('/') || temporary_name == "." || temporary_name == ".." {
            return Err(target());
        }
        let temporary =
            cstr(temporary_name.as_bytes()).map_err(|e| io_error("reserve temporary file", e))?;
        let output = open_at(
            &dir,
            &temporary,
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
        )
        .map_err(|e| io_error("reserve temporary file", e))?;
        let mut prepared = Self {
            dir,
            source,
            output,
            path: path.to_owned(),
            parent: parent.to_owned(),
            name,
            temporary: Some(temporary),
            baseline,
            expected: expected.to_vec(),
        };
        let result = (|| {
            prepared
                .output
                .write_all(replacement)
                .map_err(|e| io_error("write formatted source", e))?;
            copy_metadata(&prepared.source, &prepared.output)
                .map_err(|e| io_error("preserve file metadata", e))?;
            prepared
                .output
                .sync_all()
                .map_err(|e| io_error("synchronize formatted source", e))?;
            prepared.recheck()
        })();
        match result {
            Ok(()) => Ok(prepared),
            Err(mut error) => {
                error.cleanup = prepared.cleanup().err().map(|e| e.to_string());
                Err(error)
            }
        }
    }
    fn recheck(&self) -> Result<(), Error> {
        let dir = open_directory(&self.parent).map_err(|_| conflict())?;
        if identity(&dir.metadata().map_err(|_| conflict())?)
            != identity(&self.dir.metadata().map_err(|_| conflict())?)
        {
            return Err(conflict());
        }
        let current = open_at(&self.dir, &self.name, libc::O_RDONLY).map_err(|_| conflict())?;
        let meta = current.metadata().map_err(|_| conflict())?;
        if identity(&meta) != identity(&self.baseline)
            || revision(&meta) != revision(&self.baseline)
            || !contents(&current, &self.expected)
                .map_err(|e| io_error("recheck source content", e))?
        {
            return Err(conflict());
        }
        Ok(())
    }
    pub fn publish(mut self) -> Result<(), Error> {
        let result = (|| {
            self.recheck()?;
            let temporary = self.temporary.as_ref().expect("owned temporary");
            let checked = open_at(&self.dir, temporary, libc::O_RDONLY).map_err(|_| conflict())?;
            if identity(&checked.metadata().map_err(|_| conflict())?)
                != identity(&self.output.metadata().map_err(|_| conflict())?)
            {
                return Err(conflict());
            }
            if unsafe {
                libc::renameat(
                    self.dir.as_raw_fd(),
                    temporary.as_ptr(),
                    self.dir.as_raw_fd(),
                    self.name.as_ptr(),
                )
            } < 0
            {
                return Err(io_error("replace source file", io::Error::last_os_error()));
            }
            self.temporary = None;
            self.dir.sync_all().map_err(|error| Error {
                published: true,
                ..io_error("synchronize source directory", error)
            })
        })();
        result.map_err(|mut error| {
            error.cleanup = self.cleanup().err().map(|e| e.to_string());
            error
        })
    }
    fn cleanup(&mut self) -> io::Result<()> {
        if let Some(name) = self.temporary.take() {
            let checked = open_at(&self.dir, &name, libc::O_RDONLY)?;
            if identity(&checked.metadata()?) != identity(&self.output.metadata()?) {
                return Err(io::Error::other(
                    "formatter temporary identity changed; retained pathname",
                ));
            }
            if unsafe { libc::unlinkat(self.dir.as_raw_fd(), name.as_ptr(), 0) } < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

fn copy_metadata(source: &File, destination: &File) -> io::Result<()> {
    let meta = source.metadata()?;
    let dest = destination.metadata()?;
    if (meta.uid(), meta.gid()) != (dest.uid(), dest.gid())
        && unsafe { libc::fchown(destination.as_raw_fd(), meta.uid(), meta.gid()) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    destination.set_permissions(meta.permissions())?;
    copy_attributes(source, destination)?;
    let after = destination.metadata()?;
    if (meta.uid(), meta.gid(), meta.mode()) != (after.uid(), after.gid(), after.mode()) {
        return Err(io::Error::other("copied source metadata differs"));
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn copy_attributes(source: &File, destination: &File) -> io::Result<()> {
    let flags = libc::COPYFILE_ACL | libc::COPYFILE_XATTR;
    if unsafe {
        libc::fcopyfile(
            source.as_raw_fd(),
            destination.as_raw_fd(),
            std::ptr::null_mut(),
            flags,
        )
    } < 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
#[cfg(target_os = "linux")]
fn copy_attributes(source: &File, destination: &File) -> io::Result<()> {
    const LIMIT: usize = 16 * 1024 * 1024;
    fn names(file: &File) -> io::Result<Vec<CString>> {
        let size = unsafe { libc::flistxattr(file.as_raw_fd(), std::ptr::null_mut(), 0) };
        if size < 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(libc::ENOTSUP) {
                Ok(vec![])
            } else {
                Err(error)
            };
        }
        if size as usize > LIMIT {
            return Err(io::Error::other("extended attribute names exceed 16 MiB"));
        }
        let mut bytes = vec![0u8; size as usize];
        let count =
            unsafe { libc::flistxattr(file.as_raw_fd(), bytes.as_mut_ptr().cast(), bytes.len()) };
        if count < 0 {
            return Err(io::Error::last_os_error());
        }
        if count as usize > bytes.len() {
            return Err(io::Error::other("extended attribute list changed"));
        }
        bytes.truncate(count as usize);
        bytes
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(cstr)
            .collect()
    }
    let source_names = names(source)?;
    for name in names(destination)? {
        if !source_names.contains(&name)
            && unsafe { libc::fremovexattr(destination.as_raw_fd(), name.as_ptr()) } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    let mut total = 0usize;
    for name in source_names {
        let size =
            unsafe { libc::fgetxattr(source.as_raw_fd(), name.as_ptr(), std::ptr::null_mut(), 0) };
        if size < 0 {
            return Err(io::Error::last_os_error());
        }
        total = total.saturating_add(size as usize);
        if total > LIMIT {
            return Err(io::Error::other("extended attributes exceed 16 MiB"));
        }
        let mut bytes = vec![0u8; size as usize];
        let count = unsafe {
            libc::fgetxattr(
                source.as_raw_fd(),
                name.as_ptr(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
            )
        };
        if count < 0 {
            return Err(io::Error::last_os_error());
        }
        if count as usize != bytes.len() {
            return Err(io::Error::other("extended attribute changed"));
        }
        if unsafe {
            libc::fsetxattr(
                destination.as_raw_fd(),
                name.as_ptr(),
                bytes.as_ptr().cast(),
                bytes.len(),
                0,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn copy_attributes(_: &File, _: &File) -> io::Result<()> {
    Err(io::Error::other(
        "source metadata preservation requires macOS or Linux",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn locked_file_releases_while_a_duplicate_descriptor_stays_open() {
        use std::os::fd::{FromRawFd, OwnedFd};
        let f = Fixture::new();
        let path = f.0.join("locked");
        fs::write(&path, b"x").unwrap();
        for exclusive in [true, false] {
            let file = File::open(&path).unwrap();
            let locked = if exclusive {
                LockedFile::exclusive(file).unwrap()
            } else {
                LockedFile::shared(file).unwrap()
            };
            let duplicate = unsafe { OwnedFd::from_raw_fd(libc::dup(locked.as_raw_fd())) };
            assert!(File::open(&path).unwrap().try_lock().is_err());
            drop(locked);
            drop(LockedFile::exclusive(File::open(&path).unwrap()).unwrap());
            drop(duplicate);
        }
    }
    #[test]
    fn locked_file_releases_while_a_forked_child_is_before_exec() {
        use std::io::Read;
        use std::os::unix::process::CommandExt;
        let f = Fixture::new();
        let path = f.0.join("locked");
        fs::write(&path, b"x").unwrap();
        let locked = LockedFile::exclusive(File::open(&path).unwrap()).unwrap();
        let (ready_reader, ready_writer) = pipe_pair();
        let mut command = std::process::Command::new("/usr/bin/true");
        let ready = ready_writer.as_raw_fd();
        // The child reports that it forked, then sleeps before exec while holding every
        // descriptor the parent had open; write and nanosleep are async-signal-safe.
        unsafe {
            command.pre_exec(move || {
                libc::write(ready, b"r".as_ptr().cast(), 1);
                let pause = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 300_000_000,
                };
                libc::nanosleep(&pause, std::ptr::null_mut());
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        drop(ready_writer);
        let mut signal = [0u8; 1];
        assert_eq!((&ready_reader).read(&mut signal).unwrap(), 1);
        drop(locked);
        drop(LockedFile::exclusive(File::open(&path).unwrap()).unwrap());
        assert!(child.wait().unwrap().success());
    }
    fn pipe_pair() -> (File, File) {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "rava-source-publication-{}-{}",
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
    use std::fs;
    #[test]
    fn source_directory_pins_its_root_and_refuses_descendant_aliases() {
        use std::io::Read;
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let root = f.0.join("library");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("module")).unwrap();
        fs::write(root.join("module/source.rava"), "original").unwrap();
        symlink("module", root.join("alias")).unwrap();
        symlink("source.rava", root.join("module/alias.rava")).unwrap();
        let directory = SourceDirectory::open(&root).unwrap();
        let pinned_identity = identity(&directory.metadata().unwrap());
        for path in [
            "../outside",
            "module/../module/source.rava",
            "module/./source.rava",
            "module//source.rava",
            "alias/source.rava",
            "module/alias.rava",
            "module",
        ] {
            assert!(directory.open_regular(Path::new(path)).is_err(), "{path}");
        }
        fs::rename(&root, f.0.join("moved-library")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("module")).unwrap();
        fs::write(root.join("module/source.rava"), "replacement").unwrap();
        assert_eq!(identity(&directory.metadata().unwrap()), pinned_identity);
        assert_ne!(identity(&fs::metadata(&root).unwrap()), pinned_identity);
        let mut bytes = String::new();
        directory
            .open_regular(Path::new("module/source.rava"))
            .unwrap()
            .read_to_string(&mut bytes)
            .unwrap();
        assert_eq!(bytes, "original");
    }
    #[test]
    fn directory_aliases_are_pinned_and_fifo_parents_fail_without_blocking() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let dir = f.0.join("directory");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("source"), "original").unwrap();
        let alias = f.0.join("alias");
        symlink(&dir, &alias).unwrap();
        let prepared = Prepared::new(
            &alias.join("source"),
            ".prepared",
            b"original",
            b"formatted",
        )
        .unwrap();
        // Replacing the parent with a FIFO used to block the publication recheck.
        fs::remove_file(&alias).unwrap();
        let name = cstr(alias.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(matches!(
            prepared.publish().unwrap_err().failure,
            Failure::Changed
        ));
        assert!(
            Prepared::new(
                &alias.join("source"),
                ".prepared",
                b"original",
                b"formatted"
            )
            .is_err()
        );
        assert_eq!(fs::read(dir.join("source")).unwrap(), b"original");
        assert!(!dir.join(".prepared").exists());
        fs::remove_file(&alias).unwrap();
        symlink(&dir, &alias).unwrap();
        Prepared::new(
            &alias.join("source"),
            ".prepared",
            b"original",
            b"formatted",
        )
        .unwrap()
        .publish()
        .unwrap();
        assert_eq!(fs::read(dir.join("source")).unwrap(), b"formatted");
    }

    #[test]
    fn edit_identity_and_parent_changes_conflict_without_replacing_new_content() {
        let f = Fixture::new();
        let path = f.0.join("source.rava");
        fs::write(&path, "original").unwrap();
        let prepared = Prepared::new(&path, ".prepared", b"original", b"formatted").unwrap();
        fs::write(&path, "intervening edit").unwrap();
        assert!(matches!(
            prepared.publish().unwrap_err().failure,
            Failure::Changed
        ));
        assert_eq!(fs::read(&path).unwrap(), b"intervening edit");
        let prepared =
            Prepared::new(&path, ".prepared", b"intervening edit", b"formatted").unwrap();
        fs::rename(&path, f.0.join("original-inode")).unwrap();
        fs::write(&path, "intervening edit").unwrap();
        assert!(matches!(
            prepared.publish().unwrap_err().failure,
            Failure::Changed
        ));
        assert_eq!(fs::read(&path).unwrap(), b"intervening edit");
        assert!(!f.0.join(".prepared").exists());
        let dir = f.0.join("directory");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("source");
        fs::write(&path, "original").unwrap();
        let prepared = Prepared::new(&path, ".prepared", b"original", b"formatted").unwrap();
        fs::rename(&dir, f.0.join("moved")).unwrap();
        fs::create_dir(&dir).unwrap();
        fs::write(&path, "replacement parent").unwrap();
        assert!(matches!(
            prepared.publish().unwrap_err().failure,
            Failure::Changed
        ));
        assert_eq!(fs::read(&path).unwrap(), b"replacement parent");
        assert!(!f.0.join("moved/.prepared").exists());
    }
    #[test]
    fn formatter_unlocks_before_an_inherited_description_closes() {
        let f = Fixture::new();
        let path = f.0.join("source");
        fs::write(&path, "original").unwrap();
        let prepared = Prepared::new(&path, ".first", b"original", b"formatted").unwrap();
        let inherited = prepared.source.try_clone().unwrap();
        // A distinct open still observes the live owner's exclusive lock.
        assert!(Prepared::new(&path, ".competing", b"original", b"other").is_err());
        fs::write(&path, "intervening edit").unwrap();
        assert!(matches!(
            prepared.publish().unwrap_err().failure,
            Failure::Changed
        ));
        let next = Prepared::new(&path, ".next", b"intervening edit", b"formatted").unwrap();
        drop(next);
        assert!(contents(&inherited, b"intervening edit").unwrap());

        // The same guard is established immediately after successful locking,
        // including Target validation paths which return before Prepared exists.
        let target = Target::open(&path, b"intervening edit").unwrap();
        let inherited_target = target.source.try_clone().unwrap();
        drop(target);
        let next = Target::open(&path, b"intervening edit").unwrap();
        drop(next);
        assert!(contents(&inherited_target, b"intervening edit").unwrap());
        assert!(Target::open(&path, b"wrong expected bytes").is_err());
        assert!(Target::open(&path, b"intervening edit").is_ok());
    }
    #[test]
    fn abandoned_preparation_and_concurrent_writer_preserve_source() {
        let f = Fixture::new();
        let path = f.0.join("source");
        fs::write(&path, "original").unwrap();
        let first = Prepared::new(&path, ".first", b"original", b"formatted").unwrap();
        assert!(Prepared::new(&path, ".second", b"original", b"other").is_err());
        assert!(!f.0.join(".second").exists());
        drop(first);
        assert!(!f.0.join(".first").exists());
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_acl_and_xattrs_are_preserved() {
        let f = Fixture::new();
        let path = f.0.join("source");
        fs::write(&path, "original").unwrap();
        let file = File::open(&path).unwrap();
        let attr = cstr(b"user.rava.review").unwrap();
        let value = b"preserved metadata";
        assert_eq!(
            unsafe {
                libc::fsetxattr(
                    file.as_raw_fd(),
                    attr.as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                )
            },
            0
        );
        let acl_name = cstr(b"system.posix_acl_access").unwrap();
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, perm, id) in [
            (1u16, 6u16, u32::MAX),
            (2, 4, 12345),
            (4, 4, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        assert_eq!(
            unsafe {
                libc::fsetxattr(
                    file.as_raw_fd(),
                    acl_name.as_ptr(),
                    acl.as_ptr().cast(),
                    acl.len(),
                    0,
                )
            },
            0
        );
        Prepared::new(&path, ".prepared", b"original", b"formatted")
            .unwrap()
            .publish()
            .unwrap();
        let file = File::open(&path).unwrap();
        for (name, expected) in [(attr, value.to_vec()), (acl_name, acl)] {
            let mut bytes = vec![0u8; expected.len() + 1];
            let count = unsafe {
                libc::fgetxattr(
                    file.as_raw_fd(),
                    name.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            assert_eq!(count as usize, expected.len());
            assert_eq!(&bytes[..count as usize], &expected);
        }
    }
}
