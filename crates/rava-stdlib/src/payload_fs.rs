//! Descriptor boundary for identity inputs and payload delivery (Design 56).
//!
//! A selected root is opened once. Every interior component is an ordinary name
//! opened relative to an owned directory descriptor with NOFOLLOW/NONBLOCK.
//! New files use EXCL; metadata is checked before reading. Raw descriptors become
//! owned Files immediately. Directory streams own their descriptor until Drop;
//! readdir names are copied before the next call. No raw pointer escapes a call.
#![allow(unsafe_code)]
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, IntoRawFd},
        unix::{ffi::OsStrExt, fs::OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
fn name(bytes: &[u8]) -> io::Result<CString> {
    if bytes.is_empty()
        || matches!(bytes, b"." | b"..")
        || bytes.contains(&b'/')
        || bytes.contains(&b'\\')
    {
        return Err(invalid(
            "payload path must contain ordinary relative components",
        ));
    }
    CString::new(bytes).map_err(|_| invalid("NUL in payload path"))
}
fn open_at(directory: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0o644,
        )
    };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn mkdir(directory: &File, name: &CStr) -> io::Result<()> {
    if unsafe { libc::mkdirat(directory.as_raw_fd(), name.as_ptr(), 0o755) } != 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(crate) struct Directory(File);
impl Directory {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        Ok(Self(
            File::options()
                .read(true)
                .custom_flags(
                    libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK,
                )
                .open(path)?,
        ))
    }
    pub(crate) fn create(path: &Path) -> io::Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let parent = Self::open(parent)?;
        let name = name(
            path.file_name()
                .ok_or_else(|| invalid("missing payload directory name"))?
                .as_bytes(),
        )?;
        mkdir(&parent.0, &name)?;
        Ok(Self(open_at(
            &parent.0,
            &name,
            libc::O_RDONLY | libc::O_DIRECTORY,
        )?))
    }
    fn parent(&self, path: &Path, create: bool) -> io::Result<(File, CString)> {
        let parts = path
            .as_os_str()
            .as_bytes()
            .split(|b| *b == b'/')
            .map(name)
            .collect::<io::Result<Vec<_>>>()?;
        let mut directory = self.0.try_clone()?;
        for part in &parts[..parts.len() - 1] {
            if create {
                match mkdir(&directory, part) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error),
                }
            }
            directory = open_at(&directory, part, libc::O_RDONLY | libc::O_DIRECTORY)?;
        }
        Ok((directory, parts.last().unwrap().clone()))
    }
    pub(crate) fn read(&self, path: &Path, limit: usize) -> io::Result<Vec<u8>> {
        let (parent, name) = self.parent(path, false)?;
        let file = open_at(&parent, &name, libc::O_RDONLY)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() > limit as u64 {
            return Err(invalid("payload input must be a bounded regular file"));
        }
        let mut bytes = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(invalid("payload input exceeds size limit"));
        }
        Ok(bytes)
    }
    pub(crate) fn write_new(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let (parent, name) = self.parent(path, true)?;
        open_at(
            &parent,
            &name,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )?
        .write_all(bytes)
    }
    pub(crate) fn inventory(&self, limit: usize) -> io::Result<BTreeSet<PathBuf>> {
        let mut found = BTreeSet::new();
        let mut entries = 0;
        self.walk(Path::new(""), &mut found, &mut entries, limit)?;
        Ok(found)
    }
    fn walk(
        &self,
        relative: &Path,
        found: &mut BTreeSet<PathBuf>,
        entries: &mut usize,
        limit: usize,
    ) -> io::Result<()> {
        // Opening '.' obtains an independent directory offset, unlike dup().
        let file = open_at(&self.0, c".", libc::O_RDONLY | libc::O_DIRECTORY)?;
        let fd = file.into_raw_fd();
        let stream = unsafe { libc::fdopendir(fd) };
        if stream.is_null() {
            let error = io::Error::last_os_error();
            drop(unsafe { File::from_raw_fd(fd) });
            return Err(error);
        }
        struct Stream(*mut libc::DIR);
        impl Drop for Stream {
            fn drop(&mut self) {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
        let stream = Stream(stream);
        loop {
            // errno is thread-local on the two supported release platforms.
            #[cfg(target_os = "macos")]
            let errno = unsafe { libc::__error() };
            #[cfg(target_os = "linux")]
            let errno = unsafe { libc::__errno_location() };
            unsafe {
                *errno = 0;
            }
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                if unsafe { *errno } != 0 {
                    return Err(io::Error::last_os_error());
                }
                break;
            }
            let bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }
                .to_bytes()
                .to_vec();
            if matches!(bytes.as_slice(), b"." | b"..") {
                continue;
            }
            *entries += 1;
            if *entries > limit {
                return Err(invalid("payload inventory exceeds limit"));
            }
            let name = name(&bytes)?;
            let file = open_at(&self.0, &name, libc::O_RDONLY)?;
            let metadata = file.metadata()?;
            let path = relative.join(std::ffi::OsStr::from_bytes(&bytes));
            found.insert(path.clone());
            if metadata.is_dir() {
                Self(file).walk(&path, found, entries, limit)?;
            } else if !metadata.is_file() {
                return Err(invalid("payload contains a non-regular entry"));
            }
        }
        Ok(())
    }
}
