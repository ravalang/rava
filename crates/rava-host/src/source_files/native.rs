//! Descriptor-relative native inventory observations on macOS and Linux.
//!
//! P03-E-NATIVE-FILES documents this OS boundary. Syscalls receive owned file
//! descriptors, checked single-component C strings and bounded caller buffers.
//! Successful fdopendir calls transfer ownership to a stream closed by RAII.
#![allow(unsafe_code)]

use super::{cstr, open_at};
use std::{
    ffi::OsStr,
    fs::{File, Metadata},
    io,
    mem::MaybeUninit,
    os::{
        fd::{AsRawFd, IntoRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::Path,
    ptr::NonNull,
};

pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_COMPONENTS: usize = 128;
pub const MAX_DIRECTORY_ENTRIES: usize = 65_536;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryKind {
    File,
    Directory,
    Link,
    Other,
}

/// A no-follow observation of one directory entry, including its permissions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryObservation {
    pub kind: EntryKind,
    pub device: u64,
    pub inode: u64,
    pub mode: u32,
    pub links: u64,
    pub length: u64,
    pub modified_seconds: i64,
    pub modified_nanoseconds: i64,
    pub changed_seconds: i64,
    pub changed_nanoseconds: i64,
}

#[derive(Debug)]
pub struct Directory {
    file: File,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn validate(path: &Path, absolute: bool, empty: bool) -> io::Result<&[u8]> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() > MAX_PATH_BYTES || bytes.contains(&0) {
        return Err(invalid(
            "native path exceeds its byte bound or contains NUL",
        ));
    }
    let parts = if absolute {
        bytes
            .strip_prefix(b"/")
            .ok_or_else(|| invalid("native root must be absolute"))?
    } else {
        bytes
    };
    if parts.is_empty() && empty {
        return Ok(parts);
    }
    let mut count = 0;
    for part in parts.split(|b| *b == b'/') {
        count += 1;
        component(part)?;
    }
    if count > MAX_COMPONENTS {
        return Err(invalid("native path exceeds its component bound"));
    }
    Ok(parts)
}
fn component(bytes: &[u8]) -> io::Result<()> {
    if bytes.is_empty()
        || bytes.len() > MAX_PATH_BYTES
        || matches!(bytes, b"." | b"..")
        || bytes.contains(&b'/')
        || bytes.contains(&0)
    {
        return Err(invalid("native entry must be one ordinary component"));
    }
    Ok(())
}
fn child_directory(parent: &File, name: &[u8]) -> io::Result<File> {
    open_at(parent, &cstr(name)?, libc::O_RDONLY | libc::O_DIRECTORY)
}
fn walk(mut file: File, path: &[u8]) -> io::Result<File> {
    if !path.is_empty() {
        for part in path.split(|byte| *byte == b'/') {
            file = child_directory(&file, part)?;
        }
    }
    Ok(file)
}

impl Directory {
    /// Open every absolute component literally, starting at the filesystem root.
    pub fn open_absolute(path: &Path) -> io::Result<Self> {
        let path = validate(path, true, true)?;
        let root = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open("/")?;
        Ok(Self {
            file: walk(root, path)?,
        })
    }

    /// The empty relative path opens a fresh handle for this pinned directory.
    pub fn open_relative(&self, path: &Path) -> io::Result<Self> {
        let path = validate(path, false, true)?;
        Ok(Self {
            file: walk(child_directory(&self.file, b".")?, path)?,
        })
    }

    pub fn metadata(&self) -> io::Result<Metadata> {
        self.file.metadata()
    }

    pub fn open_regular(&self, path: &Path) -> io::Result<File> {
        let path = validate(path, false, false)?;
        let (parent, name) = match path.iter().rposition(|byte| *byte == b'/') {
            Some(index) => (&path[..index], &path[index + 1..]),
            None => (&b""[..], path),
        };
        let directory = self.open_relative(Path::new(OsStr::from_bytes(parent)))?;
        let file = open_at(&directory.file, &cstr(name)?, libc::O_RDONLY)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("native input must be a regular file"));
        }
        Ok(file)
    }

    pub fn inspect(&self, name: &OsStr) -> io::Result<EntryObservation> {
        component(name.as_bytes())?;
        let name = cstr(name.as_bytes())?;
        let mut value = MaybeUninit::<libc::stat>::uninit();
        // The initialized stat is consumed only after a successful syscall.
        if unsafe {
            libc::fstatat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                value.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        let value = unsafe { value.assume_init() };
        observation(&value)
    }

    pub fn read_link<'a>(
        &self,
        name: &OsStr,
        buffer: &'a mut [u8; MAX_PATH_BYTES + 1],
    ) -> io::Result<&'a OsStr> {
        component(name.as_bytes())?;
        let name = cstr(name.as_bytes())?;
        let count = unsafe {
            libc::readlinkat(
                self.file.as_raw_fd(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        if count < 0 {
            return Err(io::Error::last_os_error());
        }
        link_result(buffer, count as usize)
    }

    /// Names are borrowed until the callback returns; each call has its own offset.
    pub fn visit_names(
        &self,
        maximum: usize,
        mut visit: impl FnMut(&OsStr) -> io::Result<()>,
    ) -> io::Result<usize> {
        if maximum > MAX_DIRECTORY_ENTRIES {
            return Err(invalid("native directory ceiling exceeds its entry bound"));
        }
        let file = child_directory(&self.file, b".")?;
        // fdopendir owns the descriptor only on success. Keep File on failure.
        let pointer = unsafe { libc::fdopendir(file.as_raw_fd()) };
        let pointer = NonNull::new(pointer).ok_or_else(io::Error::last_os_error)?;
        let _ = file.into_raw_fd();
        let stream = Stream(pointer);
        let mut count = 0;
        loop {
            unsafe { *errno() = 0 };
            let entry = unsafe { libc::readdir(stream.0.as_ptr()) };
            if entry.is_null() {
                let error = unsafe { *errno() };
                return if error == 0 {
                    Ok(count)
                } else {
                    Err(io::Error::from_raw_os_error(error))
                };
            }
            // d_name belongs to this stream and stays valid through this callback.
            // Use this record's length: readdir may return a short variable-size
            // record even when libc's dirent declares a larger d_name array.
            let available = (unsafe { (*entry).d_reclen } as usize)
                .checked_sub(std::mem::offset_of!(libc::dirent, d_name))
                .filter(|length| (1..=MAX_PATH_BYTES + 1).contains(length))
                .ok_or_else(|| io::Error::other("native entry record has an invalid length"))?;
            let raw = unsafe {
                std::slice::from_raw_parts(
                    std::ptr::addr_of!((*entry).d_name).cast::<u8>(),
                    available,
                )
            };
            let length = raw
                .iter()
                .position(|byte| *byte == 0)
                .ok_or_else(|| io::Error::other("native entry name is not terminated"))?;
            let bytes = &raw[..length];
            if matches!(bytes, b"." | b"..") {
                continue;
            }
            component(bytes)?;
            if count == maximum {
                return Err(invalid("native directory exceeds its entry allowance"));
            }
            count += 1;
            visit(OsStr::from_bytes(bytes))?;
        }
    }
}

fn link_result(buffer: &[u8; MAX_PATH_BYTES + 1], count: usize) -> io::Result<&OsStr> {
    if count == 0 || count > MAX_PATH_BYTES || buffer[..count].contains(&0) {
        return Err(invalid(
            "native link target exceeds its bound or is malformed",
        ));
    }
    Ok(OsStr::from_bytes(&buffer[..count]))
}

// Darwin and Linux expose stat scalar fields through different integer aliases.
#[allow(clippy::unnecessary_cast)]
fn observation(value: &libc::stat) -> io::Result<EntryObservation> {
    Ok(EntryObservation {
        kind: match value.st_mode & libc::S_IFMT {
            libc::S_IFREG => EntryKind::File,
            libc::S_IFDIR => EntryKind::Directory,
            libc::S_IFLNK => EntryKind::Link,
            _ => EntryKind::Other,
        },
        device: value.st_dev as u64,
        inode: value.st_ino as u64,
        mode: value.st_mode as u32,
        links: value.st_nlink as u64,
        length: u64::try_from(value.st_size)
            .map_err(|_| io::Error::other("native entry has a negative byte length"))?,
        modified_seconds: value.st_mtime as i64,
        modified_nanoseconds: value.st_mtime_nsec as i64,
        changed_seconds: value.st_ctime as i64,
        changed_nanoseconds: value.st_ctime_nsec as i64,
    })
}

#[cfg(target_os = "macos")]
unsafe fn errno() -> *mut libc::c_int {
    unsafe { libc::__error() }
}
#[cfg(target_os = "linux")]
unsafe fn errno() -> *mut libc::c_int {
    unsafe { libc::__errno_location() }
}

struct Stream(NonNull<libc::DIR>);
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

#[cfg(test)]
mod tests;
