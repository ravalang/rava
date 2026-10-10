//! Unix descriptor boundary. Each unsafe call passes owned live descriptors and
//! NUL-terminated local names; returned descriptors immediately gain File ownership.
#![allow(unsafe_code)]
use super::*;
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Seek, Write},
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
};
fn cstr(s: &[u8]) -> std::io::Result<CString> {
    CString::new(s).map_err(|_| std::io::Error::from_raw_os_error(libc::EINVAL))
}
pub(super) fn open_at(fd: i32, name: &[u8], flags: i32) -> std::io::Result<File> {
    let name = cstr(name)?;
    let fd = unsafe {
        libc::openat(
            fd,
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
pub(super) fn open_root(path: &Path) -> std::io::Result<File> {
    open_at(
        libc::AT_FDCWD,
        path.as_os_str().as_bytes(),
        libc::O_RDONLY | libc::O_DIRECTORY,
    )
}
pub(super) fn parent(root: &File, path: &str) -> std::io::Result<(File, String)> {
    let mut current = root.try_clone()?;
    let parts = path.split('/').collect::<Vec<_>>();
    for part in &parts[..parts.len() - 1] {
        let child = open_at(
            current.as_raw_fd(),
            part.as_bytes(),
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
        let parent = open_at(child.as_raw_fd(), b"..", libc::O_RDONLY | libc::O_DIRECTORY)?;
        if identity(&parent)? != identity(&current)? {
            return Err(std::io::Error::from_raw_os_error(libc::EACCES));
        }
        current = child;
    }
    Ok((current, parts.last().unwrap().to_string()))
}
pub(super) fn identity(file: &File) -> std::io::Result<(u64, u64)> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}
fn hash_open(mut file: File, maximum: usize) -> Result<String, ReadIssue> {
    let before = regular(&file).map_err(read_error)?;
    if before.len() > maximum as u64 {
        return Err(ReadIssue::TooLarge);
    }
    let mut hash = Sha256::new();
    let mut count = 0usize;
    let mut buffer = [0u8; 8192];
    loop {
        let n = file.read(&mut buffer).map_err(read_error)?;
        if n == 0 {
            break;
        }
        count = count.checked_add(n).ok_or(ReadIssue::TooLarge)?;
        if count > maximum {
            return Err(ReadIssue::TooLarge);
        }
        hash.update(&buffer[..n]);
    }
    let after = regular(&file).map_err(read_error)?;
    if before.len() != after.len()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
    {
        return Err(ReadIssue::Other("changed-file"));
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn regular(f: &File) -> std::io::Result<std::fs::Metadata> {
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(std::io::Error::from_raw_os_error(libc::EACCES));
    }
    Ok(m)
}
fn read_error(e: std::io::Error) -> ReadIssue {
    match e.raw_os_error() {
        Some(libc::ENOENT) => ReadIssue::Missing,
        Some(libc::EACCES | libc::EPERM | libc::ELOOP | libc::ENOTDIR) => ReadIssue::Denied,
        _ => ReadIssue::Other("host-read"),
    }
}
pub(super) fn read(
    root: &File,
    path: &str,
    maximum: usize,
    fault: Option<Fault>,
) -> Result<Vec<u8>, ReadIssue> {
    let (dir, name) = parent(root, path).map_err(read_error)?;
    let file = open_at(dir.as_raw_fd(), name.as_bytes(), libc::O_RDONLY).map_err(read_error)?;
    read_open(file, maximum, fault)
}
fn read_open(mut file: File, maximum: usize, fault: Option<Fault>) -> Result<Vec<u8>, ReadIssue> {
    let before = regular(&file).map_err(read_error)?;
    if before.len() > maximum as u64 {
        return Err(ReadIssue::TooLarge);
    }
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        if let Some(Fault::ReadAfter(n)) = fault
            && bytes.len() >= n
        {
            return Err(ReadIssue::Interrupted(bytes));
        }
        let want = if let Some(Fault::ReadAfter(n)) = fault {
            buffer.len().min(n.saturating_sub(bytes.len()))
        } else {
            buffer.len()
        };
        let n = match file.read(&mut buffer[..want]) {
            Ok(n) => n,
            Err(_) => return Err(ReadIssue::Interrupted(bytes)),
        };
        if n == 0 {
            break;
        }
        if bytes.len().saturating_add(n) > maximum {
            return Err(ReadIssue::TooLarge);
        }
        bytes
            .try_reserve_exact(n)
            .map_err(|_| ReadIssue::TooLarge)?;
        bytes.extend_from_slice(&buffer[..n]);
    }
    let after = regular(&file).map_err(read_error)?;
    if before.len() != after.len()
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
    {
        return Err(ReadIssue::Interrupted(bytes));
    }
    Ok(bytes)
}
struct Lock<'a>(&'a File);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}
struct Stage<'a> {
    dir: &'a File,
    name: CString,
}
impl Drop for Stage<'_> {
    fn drop(&mut self) {
        unsafe { libc::unlinkat(self.dir.as_raw_fd(), self.name.as_ptr(), 0) };
    }
}
pub(super) fn sync_data(file: &File) -> std::io::Result<()> {
    file.sync_all()?;
    #[cfg(target_os = "macos")]
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_FULLFSYNC) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
pub(super) fn save(
    root: &File,
    path: &str,
    bytes: &[u8],
    expected: Option<&str>,
    persistence: Persistence,
    maximum: usize,
    fault: Option<Fault>,
) -> Result<Receipt, WriteIssue> {
    let no_write = || WriteIssue::Interrupted(WriteState::NoWrite);
    let unknown = || WriteIssue::Interrupted(WriteState::CommitUnknown);
    let (dir, name) = parent(root, path).map_err(|_| WriteIssue::Denied)?;
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } < 0 {
        return Err(WriteIssue::Conflict);
    }
    let _lock = Lock(&dir);
    let dest = cstr(name.as_bytes()).map_err(|_| WriteIssue::Denied)?;
    let identity = if let Some(want) = expected {
        let old = open_at(dir.as_raw_fd(), name.as_bytes(), libc::O_RDONLY)
            .map_err(|_| WriteIssue::Conflict)?;
        let meta = regular(&old).map_err(|_| WriteIssue::Denied)?;
        let data = hash_open(old, maximum).map_err(|_| WriteIssue::Conflict)?;
        if data != want.to_ascii_lowercase() {
            return Err(WriteIssue::Conflict);
        }
        Some((meta.dev(), meta.ino()))
    } else {
        None
    };
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let mut staged = None;
    for _ in 0..128 {
        let name = format!(
            ".rava-stage-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        match open_at(
            dir.as_raw_fd(),
            name.as_bytes(),
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
        ) {
            Ok(f) => {
                staged = Some((name, f));
                break;
            }
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => {}
            Err(_) => return Err(WriteIssue::Denied),
        }
    }
    let (stage, mut file) = staged.ok_or_else(no_write)?;
    let stage = Stage {
        dir: &dir,
        name: cstr(stage.as_bytes()).map_err(|_| no_write())?,
    };
    if let Some(Fault::WriteAfter(n)) = fault {
        file.write_all(&bytes[..n.min(bytes.len())])
            .map_err(|_| no_write())?;
        return Err(no_write());
    }
    file.write_all(bytes).map_err(|_| no_write())?;
    if file.metadata().map_err(|_| no_write())?.len() != bytes.len() as u64 {
        return Err(no_write());
    }
    file.rewind().map_err(|_| no_write())?;
    if hash_open(file.try_clone().map_err(|_| no_write())?, maximum).map_err(|_| no_write())?
        != hash(bytes)
    {
        return Err(no_write());
    }
    if persistence == Persistence::Durable {
        if fault == Some(Fault::SyncFile) {
            return Err(WriteIssue::UnsupportedGuarantee);
        }
        sync_data(&file).map_err(|_| WriteIssue::UnsupportedGuarantee)?;
    }
    if fault == Some(Fault::BeforePublish) {
        return Err(no_write());
    }
    let (checked_dir, _) = parent(root, path).map_err(|_| no_write())?;
    if self::identity(&checked_dir).map_err(|_| no_write())?
        != self::identity(&dir).map_err(|_| no_write())?
    {
        return Err(no_write());
    }
    if let Some(identity) = identity {
        let current = open_at(dir.as_raw_fd(), name.as_bytes(), libc::O_RDONLY)
            .map_err(|_| WriteIssue::Conflict)?;
        let meta = regular(&current).map_err(|_| WriteIssue::Denied)?;
        if (meta.dev(), meta.ino()) != identity {
            return Err(WriteIssue::Conflict);
        }
        let current = hash_open(current, maximum).map_err(|_| WriteIssue::Conflict)?;
        if current != expected.unwrap().to_ascii_lowercase() {
            return Err(WriteIssue::Conflict);
        }
        if unsafe {
            libc::renameat(
                dir.as_raw_fd(),
                stage.name.as_ptr(),
                dir.as_raw_fd(),
                dest.as_ptr(),
            )
        } < 0
        {
            return Err(no_write());
        }
    } else if unsafe {
        libc::linkat(
            dir.as_raw_fd(),
            stage.name.as_ptr(),
            dir.as_raw_fd(),
            dest.as_ptr(),
            0,
        )
    } < 0
    {
        return Err(
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
                WriteIssue::AlreadyExists
            } else {
                WriteIssue::Denied
            },
        );
    }
    drop(stage);
    if fault == Some(Fault::AfterPublish) {
        return Err(unknown());
    }
    if persistence == Persistence::Durable {
        if fault == Some(Fault::SyncDirectory) {
            return Err(unknown());
        }
        dir.sync_all().map_err(|_| unknown())?;
    }
    Ok(Receipt {
        path: path.into(),
        byte_count: bytes.len(),
        content_hash: hash(bytes),
        persistence: if persistence == Persistence::Accepted {
            Persistence::Written
        } else {
            persistence
        },
        atomic: true,
    })
}

pub(super) fn attenuate(root: &File, sub: &str) -> std::io::Result<File> {
    let mut root = root.try_clone()?;
    for part in sub.split('/').filter(|s| !s.is_empty()) {
        root = open_at(
            root.as_raw_fd(),
            part.as_bytes(),
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?;
    }
    Ok(root)
}
pub(super) fn manifest(path: &Path) -> std::io::Result<String> {
    let mut file = open_at(libc::AT_FDCWD, path.as_os_str().as_bytes(), libc::O_RDONLY)?;
    let m = file.metadata()?;
    if !m.is_file() || m.len() > 16 * 1024 * 1024 {
        return Err(std::io::Error::from_raw_os_error(libc::EINVAL));
    }
    let mut data = String::new();
    (&mut file)
        .take(16 * 1024 * 1024 + 1)
        .read_to_string(&mut data)?;
    let after = file.metadata()?;
    if data.len() > 16 * 1024 * 1024
        || after.len() != m.len()
        || after.mtime() != m.mtime()
        || after.mtime_nsec() != m.mtime_nsec()
    {
        return Err(std::io::Error::from_raw_os_error(libc::EINVAL));
    }
    Ok(data)
}

pub(super) fn open_stream(root: &File, path: &str, maximum: usize) -> Result<File, ReadIssue> {
    let (dir, name) = parent(root, path).map_err(read_error)?;
    let f = open_at(dir.as_raw_fd(), name.as_bytes(), libc::O_RDONLY).map_err(read_error)?;
    let meta = regular(&f).map_err(read_error)?;
    if meta.len() > maximum as u64 {
        return Err(ReadIssue::TooLarge);
    }
    Ok(f)
}

/// Consume ownership before close; POSIX close errors must never be retried.
pub(super) fn close(file: File) -> std::io::Result<()> {
    let fd = file.into_raw_fd();
    if unsafe { libc::close(fd) } < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}
