//! Descriptor-only capsule transport in the caller's pinned private directory.
//!
//! OS calls borrow one checked NUL-terminated component and a live directory
//! File. Successful opens transfer unique descriptors; cleanup checks identity.
use crate::test_capsule::MAX_CAPSULE2_BYTES;
use std::{
    ffi::{CStr, OsStr},
    fs::{File, Metadata, Permissions},
    io,
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::FileExt, fs::MetadataExt, fs::PermissionsExt},
    },
    sync::atomic::{AtomicBool, Ordering},
};

const MAXIMUM: usize = rava_source::configuration::MAX_CONFIGURATION_BYTES;
const NAME_BYTES: usize = libc::PATH_MAX as usize;
const READ_BYTES: usize = 65_536;
struct Workspace {
    name: [u8; NAME_BYTES],
    read: [u8; READ_BYTES],
}
type Identity = (u64, u64);
type Revision = (u64, u32, i64, i64, i64, i64, u64);
// Name/read storage is shared across publication and cleanup. The remaining
// fixed records cover simultaneously live descriptors, metadata and snapshots.
const SCRATCH: usize = size_of::<Workspace>()
    + 6 * size_of::<File>()
    + 8 * size_of::<Metadata>()
    + 4 * size_of::<Revision>()
    + 2 * size_of::<Identity>()
    + size_of::<[usize; 8]>();

#[derive(Debug)]
pub enum Failure {
    Io(io::Error),
    Invalid(&'static str),
    Changed,
    Cancelled,
    Limit { maximum: usize, observed: usize },
}
#[derive(Debug)]
pub struct Error {
    pub stage: &'static str,
    pub failure: Failure,
    pub partial_retained: bool,
}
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
fn active(cancellation: &AtomicBool) -> Result<(), Error> {
    if cancellation.load(Ordering::Acquire) {
        Err(fail("publish test capsule", Failure::Cancelled))
    } else {
        Ok(())
    }
}
fn admit(maximum: usize, observed: usize) -> Result<(), Error> {
    if observed <= maximum {
        Ok(())
    } else {
        Err(fail(
            "admit test capsule publication",
            Failure::Limit { maximum, observed },
        ))
    }
}
fn identity(meta: &Metadata) -> Identity {
    (meta.dev(), meta.ino())
}
fn revision(meta: &Metadata) -> Revision {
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
    file.metadata().map_err(|e| os("inspect test capsule", e))
}
fn regular(meta: &Metadata) -> Result<(), Error> {
    if meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o177 == 0 {
        Ok(())
    } else {
        Err(fail(
            "inspect test capsule",
            Failure::Invalid("A capsule needs one private regular file."),
        ))
    }
}
fn at(directory: &File, name: &CStr, create: bool) -> Result<File, Error> {
    let flags = libc::O_NOFOLLOW
        | libc::O_NONBLOCK
        | libc::O_CLOEXEC
        | if create {
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL
        } else {
            libc::O_RDONLY
        };
    // The borrowed directory and checked component stay live through openat.
    let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        Err(os("open test capsule", io::Error::last_os_error()))
    } else {
        // This successful open transfers its new descriptor into File.
        Ok(unsafe { File::from_raw_fd(fd) })
    }
}
fn same_named(directory: &File, name: &CStr, file: &File) -> Result<(), Error> {
    let named = at(directory, name, false)?;
    let expected = metadata(file)?;
    let actual = metadata(&named)?;
    regular(&actual)?;
    if identity(&actual) == identity(&expected) && revision(&actual) == revision(&expected) {
        Ok(())
    } else {
        Err(fail("recheck test capsule name", Failure::Changed))
    }
}
fn unlink_owned(directory: &File, name: &CStr, file: &File) -> Result<(), Error> {
    let named = at(directory, name, false)?;
    if identity(&metadata(&named)?) != identity(&metadata(file)?) {
        return Err(fail("remove owned test capsule", Failure::Changed));
    }
    // The caller exclusively owns this directory's entries. Identity was checked
    // against the retained descriptor immediately before unlinking this name.
    if unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) } < 0 {
        Err(os("remove owned test capsule", io::Error::last_os_error()))
    } else {
        Ok(())
    }
}
fn cleanup(directory: &File, name: &CStr, file: &File) -> bool {
    if metadata(file).is_ok_and(|meta| meta.nlink() == 0) {
        return false;
    }
    unlink_owned(directory, name, file).is_err()
}
fn write(file: &File, bytes: &[u8], cancellation: &AtomicBool) -> Result<(), Error> {
    let mut offset = 0;
    while offset < bytes.len() {
        active(cancellation)?;
        let end = offset.saturating_add(READ_BYTES).min(bytes.len());
        match file.write_at(&bytes[offset..end], offset as u64) {
            Ok(0) => return Err(os("write test capsule", io::ErrorKind::WriteZero.into())),
            Ok(written) => offset += written,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(os("write test capsule", error)),
        }
    }
    Ok(())
}
fn verify(
    file: &File,
    bytes: &[u8],
    scratch: &mut [u8; READ_BYTES],
    cancellation: &AtomicBool,
) -> Result<(), Error> {
    let mut offset = 0;
    while offset < bytes.len() {
        active(cancellation)?;
        let wanted = (bytes.len() - offset).min(scratch.len());
        let count = match file.read_at(&mut scratch[..wanted], offset as u64) {
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(os("verify test capsule bytes", error)),
        };
        if count == 0 || scratch[..count] != bytes[offset..offset + count] {
            return Err(fail("verify test capsule bytes", Failure::Changed));
        }
        offset += count;
    }
    active(cancellation)?;
    if file
        .read_at(&mut scratch[..1], offset as u64)
        .map_err(|e| os("verify test capsule end", e))?
        != 0
    {
        return Err(fail("verify test capsule end", Failure::Changed));
    }
    Ok(())
}

/// Exact capsule bytes after the writable handle and directory entry are gone.
pub struct ReadOnlyCapsule {
    file: File,
    peak_metadata_bytes: usize,
}
impl ReadOnlyCapsule {
    /// Caller retains the pinned directory and encoded transport arena. This
    /// allowance covers only this output and the bounded publication workspace.
    pub fn publish(
        directory: &File,
        name: &OsStr,
        bytes: &[u8],
        cancellation: &AtomicBool,
        remaining_metadata: usize,
    ) -> Result<Self, Error> {
        Self::publish_inner(
            directory,
            name,
            bytes,
            cancellation,
            remaining_metadata,
            #[cfg(test)]
            |_, _, _, _| Ok(()),
        )
    }
    fn publish_inner(
        directory: &File,
        name: &OsStr,
        bytes: &[u8],
        cancellation: &AtomicBool,
        remaining_metadata: usize,
        #[cfg(test)] mut observe: impl FnMut(Event, &File, &CStr, &File) -> io::Result<()>,
    ) -> Result<Self, Error> {
        let maximum = remaining_metadata.min(MAXIMUM);
        admit(maximum, size_of::<Self>())?;
        active(cancellation)?;
        let peak = size_of::<Self>() + SCRATCH;
        admit(maximum, peak)?;
        if bytes.len() > MAX_CAPSULE2_BYTES {
            return Err(fail(
                "inspect encoded capsule length",
                Failure::Limit {
                    maximum: MAX_CAPSULE2_BYTES,
                    observed: bytes.len(),
                },
            ));
        }
        let name = name.as_bytes();
        if name.is_empty()
            || name.len() >= NAME_BYTES
            || name.contains(&0)
            || name.contains(&b'/')
            || matches!(name, b"." | b"..")
        {
            return Err(fail(
                "inspect test capsule name",
                Failure::Invalid("A capsule needs one bounded filename without NUL."),
            ));
        }
        if !metadata(directory)?.is_dir() {
            return Err(fail(
                "inspect test capsule directory",
                Failure::Invalid("A capsule needs its caller's pinned directory."),
            ));
        }
        let mut workspace = Workspace {
            name: [0; NAME_BYTES],
            read: [0; READ_BYTES],
        };
        workspace.name[..name.len()].copy_from_slice(name);
        let name = CStr::from_bytes_with_nul(&workspace.name[..=name.len()])
            .expect("checked capsule component");
        let writer = at(directory, name, true)?;
        let mut writable = Some(writer);
        let mut reader = None;
        let mut unlinked = false;
        let result = (|| {
            let writer = writable.as_ref().expect("owned capsule writer");
            writer
                .set_permissions(Permissions::from_mode(0o600))
                .map_err(|e| os("set private capsule permissions", e))?;
            regular(&metadata(writer)?)?;
            #[cfg(test)]
            observe(Event::Created, directory, name, writer)
                .map_err(|e| os("write test capsule", e))?;
            write(writer, bytes, cancellation)?;
            let baseline = metadata(writer)?;
            regular(&baseline)?;
            if baseline.len() != bytes.len() as u64 {
                return Err(fail("inspect written test capsule", Failure::Changed));
            }
            #[cfg(test)]
            observe(Event::Written, directory, name, writer)
                .map_err(|e| os("open read-only test capsule", e))?;
            reader = Some(at(directory, name, false)?);
            let read_only = reader.as_ref().expect("owned read-only capsule");
            let observed = metadata(read_only)?;
            regular(&observed)?;
            if identity(&observed) != identity(&baseline)
                || revision(&observed) != revision(&baseline)
            {
                return Err(fail("join read-only test capsule", Failure::Changed));
            }
            verify(read_only, bytes, &mut workspace.read, cancellation)?;
            #[cfg(test)]
            observe(Event::Readback, directory, name, writer)
                .map_err(|e| os("settle test capsule bytes", e))?;
            if revision(&metadata(writer)?) != revision(&baseline)
                || revision(&metadata(read_only)?) != revision(&baseline)
            {
                return Err(fail("settle test capsule revision", Failure::Changed));
            }
            same_named(directory, name, read_only)?;
            drop(writable.take());
            active(cancellation)?;
            same_named(directory, name, read_only)?;
            unlink_owned(directory, name, read_only)?;
            unlinked = true;
            let settled = metadata(read_only)?;
            if !settled.is_file()
                || settled.nlink() != 0
                || settled.len() != bytes.len() as u64
                || identity(&settled) != identity(&baseline)
            {
                return Err(fail("settle anonymous test capsule", Failure::Changed));
            }
            active(cancellation)?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(Self {
                file: reader.expect("settled read-only capsule"),
                peak_metadata_bytes: peak,
            }),
            Err(mut error) => {
                if !unlinked {
                    let owned = writable
                        .as_ref()
                        .or(reader.as_ref())
                        .expect("owned capsule");
                    error.partial_retained = cleanup(directory, name, owned);
                }
                Err(error)
            }
        }
    }
    pub fn file(&self) -> &File {
        &self.file
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>()
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Event {
    Created,
    Written,
    Readback,
}
#[cfg(test)]
mod tests;
