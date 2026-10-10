//! Owned Unix file staging. Every unsafe call uses a live parent descriptor and
//! a checked NUL-terminated local name. The shared host lease excludes cooperating
//! Rava namespace writers; Design 124 states the external-writer boundary.
#![allow(unsafe_code)]
use super::*;
use std::{
    ffi::CString,
    fs::File,
    io::{Read, Seek, Write},
    os::fd::AsRawFd,
};
pub(super) struct Stage {
    pub parent: File,
    pub file: Option<File>,
    root: File,
    path: String,
    name: CString,
    destination: Vec<u8>,
    published: bool,
}
impl Stage {
    pub(super) fn create(root: &File, path: &str) -> Result<Self, WriteIssue> {
        match crate::files_unix::entry_identity(root, path) {
            Ok(_) => return Err(WriteIssue::AlreadyExists),
            Err(files::Failure::Domain(files::Issue::Missing)) => {}
            Err(_) => return Err(WriteIssue::Denied),
        }
        let (parent, target) = unix::parent(root, path).map_err(|_| WriteIssue::Denied)?;
        // Duplicate and prepare every fallible input before creating a stage.
        let root = root.try_clone().map_err(|_| WriteIssue::Denied)?;
        let path = path.to_string();
        let destination = target.into_bytes();
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        for _ in 0..128 {
            let name = CString::new(format!(
                ".rava-stage-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ))
            .unwrap();
            match unix::open_at(
                parent.as_raw_fd(),
                name.as_bytes(),
                libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            ) {
                Ok(file) => {
                    return Ok(Self {
                        parent,
                        file: Some(file),
                        root,
                        path,
                        name,
                        destination,
                        published: false,
                    });
                }
                Err(e) if e.raw_os_error() == Some(libc::EEXIST) => {}
                Err(_) => return Err(WriteIssue::Denied),
            }
        }
        Err(WriteIssue::Interrupted(WriteState::NoWrite))
    }
    fn file(&mut self) -> Result<&mut File, WriteIssue> {
        self.file.as_mut().ok_or(WriteIssue::Denied)
    }
    pub(super) fn write(&mut self, bytes: &[u8], offset: usize) -> std::io::Result<usize> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::from_raw_os_error(libc::EBADF))?;
        file.seek(std::io::SeekFrom::Start(offset as u64))?;
        file.write(bytes)
    }
    pub(super) fn publish(
        &mut self,
        count: usize,
        digest: &str,
        cancellation: &transport::Cancellation,
        active: &[Arc<AtomicBool>],
    ) -> Result<(), WriteIssue> {
        let parent = unix::parent(&self.root, &self.path)
            .map_err(|_| WriteIssue::Denied)?
            .0;
        if unix::identity(&parent).map_err(|_| WriteIssue::Denied)?
            != unix::identity(&self.parent).map_err(|_| WriteIssue::Denied)?
        {
            return Err(WriteIssue::Denied);
        }
        let file = self.file()?;
        let metadata = file.metadata().map_err(|_| WriteIssue::Denied)?;
        if metadata.len() != count as u64 {
            return Err(WriteIssue::Conflict);
        }
        file.rewind().map_err(|_| WriteIssue::Denied)?;
        let mut hasher = Sha256::new();
        let mut bytes = [0u8; 8192];
        let mut read = 0usize;
        while read < count {
            if cancellation.is_cancelled() {
                return Err(WriteIssue::Interrupted(WriteState::NoWrite));
            }
            if active.iter().any(|flag| !flag.load(Ordering::Acquire)) {
                return Err(WriteIssue::Denied);
            }
            let limit = bytes.len().min(count - read);
            let n = file
                .read(&mut bytes[..limit])
                .map_err(|_| WriteIssue::Denied)?;
            if n == 0 {
                return Err(WriteIssue::Conflict);
            }
            read += n;
            hasher.update(&bytes[..n]);
        }
        if format!("{:x}", hasher.finalize()) != digest {
            return Err(WriteIssue::Conflict);
        }
        let named = unix::open_at(
            self.parent.as_raw_fd(),
            self.name.as_bytes(),
            libc::O_RDONLY,
        )
        .map_err(|_| WriteIssue::Denied)?;
        if unix::identity(&named).map_err(|_| WriteIssue::Denied)?
            != unix::identity(self.file.as_ref().unwrap()).map_err(|_| WriteIssue::Denied)?
        {
            return Err(WriteIssue::Denied);
        }
        if cancellation.is_cancelled() {
            return Err(WriteIssue::Interrupted(WriteState::NoWrite));
        }
        if active.iter().any(|flag| !flag.load(Ordering::Acquire)) {
            return Err(WriteIssue::Denied);
        }
        crate::files_unix::rename(
            &self.parent,
            self.name.as_bytes(),
            &self.parent,
            &self.destination,
        )
        .map_err(|error| match error {
            files::Failure::Domain(files::Issue::AlreadyExists) => WriteIssue::AlreadyExists,
            _ => WriteIssue::Denied,
        })?;
        self.published = true;
        Ok(())
    }
    pub(super) fn sync_file(&self) -> Result<(), WriteIssue> {
        unix::sync_data(self.file.as_ref().ok_or(WriteIssue::Denied)?)
            .map_err(|_| WriteIssue::UnsupportedGuarantee)
    }
    pub(super) fn sync_parent(&self) -> Result<(), WriteIssue> {
        self.parent
            .sync_all()
            .map_err(|_| WriteIssue::UnsupportedGuarantee)
    }
    pub(super) fn close(&mut self) -> Result<(), ()> {
        let mut result = Ok(());
        if !self.published && self.file.is_some() {
            let matches = unix::open_at(
                self.parent.as_raw_fd(),
                self.name.as_bytes(),
                libc::O_RDONLY,
            )
            .and_then(|named| {
                Ok(unix::identity(&named)? == unix::identity(self.file.as_ref().unwrap())?)
            });
            match matches {
                Ok(true) => {
                    if unsafe { libc::unlinkat(self.parent.as_raw_fd(), self.name.as_ptr(), 0) } < 0
                    {
                        result = Err(());
                    }
                }
                Ok(false) | Err(_) => result = Err(()),
            }
        }
        if let Some(file) = self.file.take()
            && unix::close(file).is_err()
        {
            result = Err(());
        }
        result
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.close();
    }
}
