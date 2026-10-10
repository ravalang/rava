//! The invoking user and the output root builds write under. The user comes
//! from `geteuid` and free space from `statvfs`; both are OS calls with owned,
//! initialized buffers and no retained pointers.
#![allow(unsafe_code)]
use rava_source::native::{NativeError, NativeReason};
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

pub fn effective_uid() -> u32 {
    // geteuid cannot fail and reads no memory.
    unsafe { libc::geteuid() }
}

/// An existing owner-only (mode 0700) directory that holds build products.
pub struct OutputRoot {
    pub path: PathBuf,
}

impl OutputRoot {
    pub fn open(path: &Path) -> Result<Self, NativeError> {
        let refuse = |detail: String| NativeError::new(NativeReason::NotAuthorized, detail);
        let path = std::fs::canonicalize(path)
            .map_err(|error| refuse(format!("cannot open the output root: {error}")))?;
        let metadata = std::fs::symlink_metadata(&path)
            .map_err(|error| refuse(format!("cannot inspect the output root: {error}")))?;
        if !metadata.is_dir() {
            return Err(refuse("the output root is not a directory".into()));
        }
        if metadata.uid() != effective_uid() {
            return Err(refuse("the output root belongs to another user".into()));
        }
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(refuse(
                "the output root must be owner-only (mode 0700)".into(),
            ));
        }
        if path.to_str().is_none() {
            return Err(refuse("the output root path is not UTF-8".into()));
        }
        Ok(Self { path })
    }
}

/// Bytes available to this user on the filesystem holding `path`.
pub fn free_bytes(path: &Path) -> Result<u64, NativeError> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| NativeError::new(NativeReason::BuildFailed, "path contains NUL"))?;
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // The owned, zeroed struct and the live C string outlive the call.
    if unsafe { libc::statvfs(name.as_ptr(), &mut stats) } != 0 {
        return Err(NativeError::new(
            NativeReason::BuildFailed,
            format!(
                "cannot read free space: {}",
                std::io::Error::last_os_error()
            ),
        ));
    }
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}
