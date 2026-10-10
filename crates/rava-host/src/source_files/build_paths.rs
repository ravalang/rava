//! Bounded directory spelling for configured native staging.
//!
//! The OS receives initialized PATH_MAX buffers and checked NUL-terminated
//! paths. Directory descriptors remain owned through the original/resolved/
//! reopened identity comparison. See P03-D-CONFIGURED-CODEGEN.
use std::{
    ffi::{CStr, OsString},
    fs::{File, Metadata},
    io,
    mem::size_of,
    os::{
        fd::FromRawFd,
        unix::{ffi::OsStrExt, ffi::OsStringExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

const PATH_BYTES: usize = libc::PATH_MAX as usize;
pub(crate) const SCRATCH_BYTES: usize =
    2 * PATH_BYTES + 3 * size_of::<File>() + 3 * size_of::<Metadata>();
const MAX_METADATA: usize = rava_source::configuration::MAX_CONFIGURATION_BYTES;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Invalid(&'static str),
    Changed,
    Allocation,
    Limit {
        resource: &'static str,
        maximum: usize,
        observed: usize,
    },
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Invalid(detail) => f.write_str(detail),
            Self::Changed => f.write_str("the directory changed during path resolution"),
            Self::Allocation => f.write_str("directory path storage could not be reserved"),
            Self::Limit {
                resource,
                maximum,
                observed,
            } => write!(
                f,
                "{resource} requires {observed} bytes; the limit is {maximum}"
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// Resolve the current directory with fixed OS scratch and a fallible path copy.
/// The allowance includes temporary scratch and the returned PathBuf's header
/// and capacity. After return, only that header and capacity remain retained.
pub fn current_directory(remaining: usize) -> Result<PathBuf, Error> {
    resolve(None, remaining, || {})
}

/// Resolve an existing directory, preserving its identity across path lookup.
/// Directory aliases are supported. The allowance has the same meaning as
/// `current_directory`; the borrowed input path remains in the caller's receipt.
pub fn canonical_directory(path: &Path, remaining: usize) -> Result<PathBuf, Error> {
    resolve(Some(path), remaining, || {})
}

fn limit(resource: &'static str, maximum: usize, observed: usize) -> Error {
    Error::Limit {
        resource,
        maximum,
        observed,
    }
}
fn admit(maximum: usize, observed: usize) -> Result<(), Error> {
    if observed > maximum {
        Err(limit(
            "native directory resolution metadata",
            maximum,
            observed,
        ))
    } else {
        Ok(())
    }
}
fn os_error() -> Error {
    let error = io::Error::last_os_error();
    if matches!(
        error.raw_os_error(),
        Some(libc::ENAMETOOLONG | libc::ERANGE)
    ) {
        limit("native directory path", PATH_BYTES - 1, PATH_BYTES)
    } else {
        Error::Io(error)
    }
}
fn open(path: &CStr) -> Result<File, Error> {
    // The path buffer remains alive and terminated during open. O_DIRECTORY
    // rejects files/FIFOs, and O_NONBLOCK preserves nonblocking refusal.
    let descriptor = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if descriptor < 0 {
        return Err(os_error());
    }
    // A successful open transfers this unique descriptor to its File owner.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}
fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}
fn resolve(
    path: Option<&Path>,
    remaining: usize,
    after_resolution: impl FnOnce(),
) -> Result<PathBuf, Error> {
    let maximum = remaining.min(MAX_METADATA);
    let base = SCRATCH_BYTES + size_of::<PathBuf>();
    admit(maximum, base)?;
    let mut spelling = [0u8; PATH_BYTES];
    let input = path.map_or(b".".as_slice(), |path| path.as_os_str().as_bytes());
    if input.len() >= spelling.len() {
        return Err(limit("native directory path", PATH_BYTES - 1, input.len()));
    }
    if input.contains(&0) {
        return Err(Error::Invalid("directory paths cannot contain NUL"));
    }
    spelling[..input.len()].copy_from_slice(input);
    let original_spelling = CStr::from_bytes_with_nul(&spelling[..=input.len()])
        .map_err(|_| Error::Invalid("directory path needs one final NUL"))?;
    let original = open(original_spelling)?;
    let baseline = original.metadata()?;
    let mut resolved = [0u8; PATH_BYTES];
    // Both functions write into the initialized caller-owned destination.
    // realpath requires PATH_MAX bytes for its non-null destination, while
    // getcwd receives the same exact size explicitly.
    let returned = unsafe {
        if path.is_some() {
            libc::realpath(original_spelling.as_ptr(), resolved.as_mut_ptr().cast())
        } else {
            libc::getcwd(resolved.as_mut_ptr().cast(), resolved.len())
        }
    };
    if returned.is_null() {
        return Err(os_error());
    }
    if returned != resolved.as_mut_ptr().cast() {
        return Err(Error::Invalid(
            "directory resolution returned another buffer",
        ));
    }
    let resolved_spelling = CStr::from_bytes_until_nul(&resolved)
        .map_err(|_| Error::Invalid("directory resolution returned an unterminated path"))?;
    let bytes = resolved_spelling.to_bytes();
    if !bytes.starts_with(b"/") {
        return Err(Error::Invalid(
            "directory resolution requires an absolute path",
        ));
    }
    after_resolution();
    let destination = open(resolved_spelling)?;
    let reopened = open(original_spelling)?;
    if identity(&destination.metadata()?) != identity(&baseline)
        || identity(&reopened.metadata()?) != identity(&baseline)
    {
        return Err(Error::Changed);
    }
    admit(maximum, base.saturating_add(bytes.len()))?;
    let mut retained = Vec::new();
    retained
        .try_reserve_exact(bytes.len())
        .map_err(|_| Error::Allocation)?;
    admit(maximum, base.saturating_add(retained.capacity()))?;
    retained.extend_from_slice(bytes);
    Ok(PathBuf::from(OsString::from_vec(retained)))
}

#[cfg(test)]
mod tests;
