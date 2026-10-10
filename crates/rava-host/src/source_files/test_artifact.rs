//! Copy an opened native test into its pinned capsule directory.
//!
//! OS calls borrow checked NUL-terminated names and owned directory descriptors.
//! The source File stays caller-owned; this guard owns only its new destination.
use super::build_paths;
use crate::test_capsule::ArtifactIdentity;
use sha2::{Digest, Sha256};
use std::{
    ffi::{CStr, OsStr, OsString},
    fmt::Write as _,
    fs::{File, Metadata, Permissions},
    io,
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{FileExt, MetadataExt, PermissionsExt},
        },
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const MAX_PATH: usize = 4096;
const CHUNK: usize = 65_536;
const MAXIMUM: usize = rava_source::configuration::MAX_CONFIGURATION_BYTES;
// Copy/hash buffers may overlap in stack frames. Keep both plus pathname,
// descriptor, metadata, digest and OS conversion storage admitted throughout.
const SCRATCH: usize = 2 * CHUNK
    + MAX_PATH
    + 1
    + 6 * size_of::<File>()
    + 8 * size_of::<Metadata>()
    + 2 * size_of::<Sha256>()
    + 1024;

#[derive(Debug)]
pub enum Failure {
    Io(io::Error),
    Invalid(&'static str),
    Changed,
    Cancelled,
    Allocation,
    Limit { maximum: usize, observed: usize },
}
#[derive(Debug)]
pub struct Error {
    pub stage: &'static str,
    pub failure: Failure,
    pub partial_retained: bool,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.stage)?;
        match &self.failure {
            Failure::Io(error) => error.fmt(f),
            Failure::Invalid(detail) => f.write_str(detail),
            Failure::Changed => f.write_str("the selected directory or artifact changed"),
            Failure::Cancelled => f.write_str("test preparation was cancelled"),
            Failure::Allocation => f.write_str("artifact storage could not be reserved"),
            Failure::Limit { maximum, observed } => write!(
                f,
                "artifact metadata needs {observed} bytes; the limit is {maximum}"
            ),
        }
    }
}
impl std::error::Error for Error {}
fn fail(stage: &'static str, failure: Failure) -> Error {
    Error {
        stage,
        failure,
        partial_retained: false,
    }
}
fn os(stage: &'static str, error: io::Error) -> Error {
    fail(stage, Failure::Io(error))
}
fn admit(maximum: usize, observed: usize) -> Result<(), Error> {
    if observed > maximum {
        Err(fail(
            "admit native test artifact",
            Failure::Limit { maximum, observed },
        ))
    } else {
        Ok(())
    }
}
fn active(cancellation: &AtomicBool) -> Result<(), Error> {
    if cancellation.load(Ordering::Acquire) {
        Err(fail("prepare native test artifact", Failure::Cancelled))
    } else {
        Ok(())
    }
}
fn identity(meta: &Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}
fn revision(meta: &Metadata) -> (u64, u32, i64, i64, i64, i64, u64) {
    (
        meta.len(),
        meta.mode(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.nlink(),
    )
}
fn metadata(file: &File) -> Result<Metadata, Error> {
    file.metadata()
        .map_err(|e| os("inspect native test artifact", e))
}
fn regular(meta: &Metadata) -> Result<(), Error> {
    if meta.is_file() && meta.mode() & 0o111 != 0 {
        Ok(())
    } else {
        Err(fail(
            "inspect native test artifact",
            Failure::Invalid("A test artifact must be a regular executable."),
        ))
    }
}
fn component(value: &OsStr) -> Result<&[u8], Error> {
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_PATH
        || bytes.contains(&0)
        || bytes.contains(&b'/')
        || matches!(bytes, b"." | b"..")
    {
        Err(fail(
            "inspect artifact name",
            Failure::Invalid("A test artifact needs a bounded single-component name without NUL."),
        ))
    } else {
        Ok(bytes)
    }
}
fn path_buffer<'a>(path: &Path, buffer: &'a mut [u8; MAX_PATH + 1]) -> Result<&'a CStr, Error> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() > MAX_PATH || bytes.contains(&0) {
        return Err(fail(
            "inspect artifact directory",
            Failure::Invalid("A test artifact directory needs a bounded path without NUL."),
        ));
    }
    buffer[..bytes.len()].copy_from_slice(bytes);
    buffer[bytes.len()] = 0;
    Ok(CStr::from_bytes_with_nul(&buffer[..=bytes.len()]).expect("checked terminated path"))
}
fn opened(fd: i32, stage: &'static str) -> Result<File, Error> {
    if fd < 0 {
        Err(os(stage, io::Error::last_os_error()))
    } else {
        // A successful open transfers this unique descriptor into File.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn directory(path: &Path) -> Result<File, Error> {
    let mut buffer = [0; MAX_PATH + 1];
    let path = path_buffer(path, &mut buffer)?;
    // The checked path buffer remains live during the no-follow directory open.
    opened(
        unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY
                    | libc::O_DIRECTORY
                    | libc::O_NOFOLLOW
                    | libc::O_NONBLOCK
                    | libc::O_CLOEXEC,
            )
        },
        "open artifact directory",
    )
}
fn at(parent: &File, name: &CStr, create: bool) -> Result<File, Error> {
    let flags = libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC
        | if create {
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL
        } else {
            libc::O_RDONLY
        };
    // The pinned directory and terminated component remain borrowed through openat.
    opened(
        unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o700) },
        "open staged test artifact",
    )
}
fn bytes(capacity: usize, used: usize, maximum: usize) -> Result<Vec<u8>, Error> {
    admit(maximum, used.saturating_add(capacity))?;
    let mut value = Vec::new();
    value
        .try_reserve_exact(capacity)
        .map_err(|_| fail("reserve artifact path", Failure::Allocation))?;
    admit(maximum, used.saturating_add(value.capacity()))?;
    Ok(value)
}
fn path_error(error: build_paths::Error) -> Error {
    fail(
        "resolve artifact directory",
        match error {
            build_paths::Error::Io(e) => Failure::Io(e),
            build_paths::Error::Invalid(detail) => Failure::Invalid(detail),
            build_paths::Error::Changed => Failure::Changed,
            build_paths::Error::Allocation => Failure::Allocation,
            build_paths::Error::Limit {
                maximum, observed, ..
            } => Failure::Limit { maximum, observed },
        },
    )
}

/// Destination authority captured before configured native building begins.
pub struct Destination {
    directory: File,
    parent: PathBuf,
    path: PathBuf,
    name: Vec<u8>,
    maximum: usize,
}
/// The copied executable, its exact identity and its pinned capsule directory.
pub struct StagedArtifact {
    destination: Destination,
    file: File,
    identity: ArtifactIdentity,
}
impl Destination {
    /// Reserve the complete eventual artifact header and fixed scratch here.
    /// The source File is borrowed later and remains in the caller's receipt.
    pub fn capture(destination: &Path, remaining: usize) -> Result<Self, Error> {
        let maximum = remaining.min(MAXIMUM);
        let mut used = size_of::<StagedArtifact>() + 64 + SCRATCH;
        admit(maximum, used)?;
        let name = component(destination.file_name().ok_or_else(|| {
            fail(
                "inspect artifact destination",
                Failure::Invalid("The artifact destination needs a filename."),
            )
        })?)?;
        let input_parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        // Resolution borrows the already-reserved scratch before any retained
        // path/name owners are allocated.
        let parent = build_paths::canonical_directory(input_parent, maximum - (used - SCRATCH))
            .map_err(path_error)?;
        used = used.saturating_add(parent.capacity());
        admit(maximum, used)?;
        let prefix = parent.as_os_str().as_bytes();
        let separator = usize::from(!prefix.ends_with(b"/"));
        let length = prefix
            .len()
            .saturating_add(separator)
            .saturating_add(name.len());
        if length > MAX_PATH {
            return Err(fail(
                "inspect artifact destination",
                Failure::Invalid("The artifact path exceeds the platform path bound."),
            ));
        }
        let mut path = bytes(length, used, maximum)?;
        path.extend_from_slice(prefix);
        if separator != 0 {
            path.push(b'/');
        }
        path.extend_from_slice(name);
        used = used.saturating_add(path.capacity());
        let mut retained_name = bytes(name.len() + 1, used, maximum)?;
        retained_name.extend_from_slice(name);
        retained_name.push(0);
        let result = Self {
            directory: directory(&parent)?,
            parent,
            path: OsString::from_vec(path).into(),
            name: retained_name,
            maximum,
        };
        result.revalidate_parent()?;
        admit(maximum, result.metadata_bytes())?;
        Ok(result)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<StagedArtifact>()
            + self.parent.capacity()
            + self.path.capacity()
            + self.name.capacity()
            + 64
            + SCRATCH
    }
    fn name(&self) -> &CStr {
        CStr::from_bytes_with_nul(&self.name).expect("checked component")
    }
    fn revalidate_parent(&self) -> Result<(), Error> {
        let reopened = directory(&self.parent)?;
        if identity(&metadata(&reopened)?) == identity(&metadata(&self.directory)?) {
            Ok(())
        } else {
            Err(fail("recheck artifact directory", Failure::Changed))
        }
    }
    fn revalidate_file(&self, file: &File) -> Result<File, Error> {
        self.revalidate_parent()?;
        let reopened = at(&self.directory, self.name(), false)?;
        let retained = metadata(file)?;
        let named = metadata(&reopened)?;
        regular(&named)?;
        if identity(&retained) == identity(&named) && revision(&retained) == revision(&named) {
            Ok(reopened)
        } else {
            Err(fail("recheck staged artifact", Failure::Changed))
        }
    }
    fn remove_partial(&self, file: &File) -> Result<(), Error> {
        let named = at(&self.directory, self.name(), false)?;
        if identity(&metadata(&named)?) != identity(&metadata(file)?) {
            return Err(fail("remove partial test artifact", Failure::Changed));
        }
        // Only this owned entry is removed in the pinned directory. The capsule
        // directory has exclusive pathname ownership during preparation.
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.name().as_ptr(), 0) } < 0 {
            Err(os(
                "remove partial test artifact",
                io::Error::last_os_error(),
            ))
        } else {
            Ok(())
        }
    }
    pub fn copy_from(
        self,
        source: &File,
        cancellation: &AtomicBool,
    ) -> Result<StagedArtifact, Error> {
        self.copy_inner(source, cancellation, || {})
    }
    fn copy_inner(
        self,
        source: &File,
        cancellation: &AtomicBool,
        copied: impl FnOnce(),
    ) -> Result<StagedArtifact, Error> {
        active(cancellation)?;
        self.revalidate_parent()?;
        let source_revision = metadata(source)?;
        regular(&source_revision)?;
        let file = at(&self.directory, self.name(), true)?;
        let result = (|| {
            file.set_permissions(Permissions::from_mode(0o700))
                .map_err(|e| os("set artifact permissions", e))?;
            let (digest, length) = copy(source, &file, cancellation)?;
            copied();
            active(cancellation)?;
            let (actual, copied_length) = hashed(&file, cancellation)?;
            if actual != digest || copied_length != length {
                return Err(fail("verify copied artifact", Failure::Changed));
            }
            if revision(&metadata(source)?) != revision(&source_revision) {
                return Err(fail("recheck copied source artifact", Failure::Changed));
            }
            let read_only = self.revalidate_file(&file)?;
            let mut sha256 = String::new();
            sha256
                .try_reserve_exact(64)
                .map_err(|_| fail("reserve artifact digest", Failure::Allocation))?;
            admit(
                self.maximum,
                self.metadata_bytes()
                    .saturating_add(sha256.capacity().saturating_sub(64)),
            )?;
            for byte in digest {
                write!(&mut sha256, "{byte:02x}").expect("reserved hexadecimal String");
            }
            active(cancellation)?;
            Ok((
                read_only,
                ArtifactIdentity {
                    sha256,
                    byte_length: length,
                },
            ))
        })();
        match result {
            Ok((read_only, identity)) => {
                // Close the copy writer before the caller can execute this inode.
                drop(file);
                Ok(StagedArtifact {
                    destination: self,
                    file: read_only,
                    identity,
                })
            }
            Err(mut error) => {
                error.partial_retained = self.remove_partial(&file).is_err();
                Err(error)
            }
        }
    }
}
impl StagedArtifact {
    /// The caller keeps this already-admitted directory owner through settlement.
    pub fn directory(&self) -> &File {
        &self.destination.directory
    }
    pub fn path(&self) -> &Path {
        self.destination.path()
    }
    pub fn file(&self) -> &File {
        &self.file
    }
    pub fn identity(&self) -> &ArtifactIdentity {
        &self.identity
    }
    pub fn metadata_bytes(&self) -> usize {
        self.destination.metadata_bytes() + self.identity.sha256.capacity().saturating_sub(64)
    }
    pub fn revalidate(&self, cancellation: &AtomicBool) -> Result<(), Error> {
        active(cancellation)?;
        self.destination.revalidate_file(&self.file)?;
        let (digest, length) = hashed(&self.file, cancellation)?;
        let mut hex = [0; 64];
        const DIGITS: &[u8] = b"0123456789abcdef";
        for (i, byte) in digest.iter().enumerate() {
            hex[2 * i] = DIGITS[(byte >> 4) as usize];
            hex[2 * i + 1] = DIGITS[(byte & 15) as usize];
        }
        if length != self.identity.byte_length || hex != self.identity.sha256.as_bytes() {
            return Err(fail("verify staged artifact identity", Failure::Changed));
        }
        self.destination.revalidate_file(&self.file)?;
        active(cancellation)
    }
}
fn copy(
    source: &File,
    destination: &File,
    cancellation: &AtomicBool,
) -> Result<([u8; 32], u64), Error> {
    let baseline = metadata(source)?;
    regular(&baseline)?;
    let mut hash = Sha256::new();
    let mut offset = 0;
    let mut bytes = [0; CHUNK];
    while offset < baseline.len() {
        active(cancellation)?;
        let wanted = (baseline.len() - offset).min(CHUNK as u64) as usize;
        let count = source
            .read_at(&mut bytes[..wanted], offset)
            .map_err(|e| os("read opened artifact", e))?;
        if count == 0 {
            return Err(fail("read opened artifact", Failure::Changed));
        }
        let mut written = 0;
        while written < count {
            active(cancellation)?;
            let count = destination
                .write_at(&bytes[written..count], offset + written as u64)
                .map_err(|e| os("write staged artifact", e))?;
            if count == 0 {
                return Err(os("write staged artifact", io::ErrorKind::WriteZero.into()));
            }
            written += count;
        }
        hash.update(&bytes[..count]);
        offset += count as u64;
    }
    if source
        .read_at(&mut bytes[..1], offset)
        .map_err(|e| os("check artifact length", e))?
        != 0
        || revision(&metadata(source)?) != revision(&baseline)
    {
        return Err(fail("recheck opened artifact", Failure::Changed));
    }
    Ok((hash.finalize().into(), offset))
}
fn hashed(file: &File, cancellation: &AtomicBool) -> Result<([u8; 32], u64), Error> {
    let baseline = metadata(file)?;
    regular(&baseline)?;
    let mut hash = Sha256::new();
    let mut offset = 0;
    let mut bytes = [0; CHUNK];
    while offset < baseline.len() {
        active(cancellation)?;
        let wanted = (baseline.len() - offset).min(CHUNK as u64) as usize;
        let count = file
            .read_at(&mut bytes[..wanted], offset)
            .map_err(|e| os("hash staged artifact", e))?;
        if count == 0 {
            return Err(fail("hash staged artifact", Failure::Changed));
        }
        hash.update(&bytes[..count]);
        offset += count as u64;
    }
    if file
        .read_at(&mut bytes[..1], offset)
        .map_err(|e| os("check staged length", e))?
        != 0
        || revision(&metadata(file)?) != revision(&baseline)
    {
        return Err(fail("recheck staged artifact", Failure::Changed));
    }
    Ok((hash.finalize().into(), offset))
}

#[cfg(test)]
mod tests;
