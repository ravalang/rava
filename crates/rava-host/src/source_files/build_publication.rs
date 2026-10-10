//! Configured native publication through pinned parent and stage descriptors.
//!
//! Every OS pathname is a checked, live NUL-terminated buffer. Directory and
//! executable descriptors have unique File owners. See P03-D-CONFIGURED-CODEGEN.
use std::{
    ffi::{CStr, OsStr},
    fs::{File, Metadata},
    io,
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::Path,
};

const MAX_PATH: usize = 4096;
const SCRATCH: usize = 2 * (MAX_PATH + 1) + 6 * size_of::<File>() + 8 * size_of::<Metadata>() + 128;
const MAXIMUM: usize = rava_source::configuration::MAX_CONFIGURATION_BYTES;

#[derive(Debug)]
pub enum Failure {
    Io(io::Error),
    Invalid(&'static str),
    Changed,
    Allocation,
    Limit { maximum: usize, observed: usize },
}
#[derive(Debug)]
pub struct Error {
    pub failure: Failure,
    pub stage: &'static str,
    pub published: bool,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: ", self.stage)?;
        match &self.failure {
            Failure::Io(error) => error.fmt(f),
            Failure::Invalid(detail) => f.write_str(detail),
            Failure::Changed => {
                f.write_str("the selected directory or executable identity changed")
            }
            Failure::Allocation => f.write_str("publication storage could not be reserved"),
            Failure::Limit { maximum, observed } => {
                write!(
                    f,
                    "publication metadata needs {observed} bytes; the limit is {maximum}"
                )
            }
        }
    }
}
impl std::error::Error for Error {}
fn fail(stage: &'static str, failure: Failure) -> Error {
    Error {
        stage,
        failure,
        published: false,
    }
}
fn os(stage: &'static str, error: io::Error) -> Error {
    fail(stage, Failure::Io(error))
}
fn admit(maximum: usize, observed: usize) -> Result<(), Error> {
    if observed > maximum {
        Err(fail(
            "admit native publication",
            Failure::Limit { maximum, observed },
        ))
    } else {
        Ok(())
    }
}
fn component(name: &OsStr) -> Result<&[u8], Error> {
    let bytes = name.as_bytes();
    if bytes.is_empty()
        || bytes.len() > MAX_PATH
        || bytes.contains(&0)
        || bytes.contains(&b'/')
        || matches!(bytes, b"." | b"..")
    {
        Err(fail(
            "inspect native publication name",
            Failure::Invalid(
                "Native publication needs a bounded single-component name without NUL.",
            ),
        ))
    } else {
        Ok(bytes)
    }
}
fn buffer<'a>(bytes: &[u8], storage: &'a mut [u8; MAX_PATH + 1]) -> Result<&'a CStr, Error> {
    if bytes.len() > MAX_PATH || bytes.contains(&0) {
        return Err(fail(
            "inspect native publication path",
            Failure::Invalid("Native publication needs a bounded path without NUL."),
        ));
    }
    storage[..bytes.len()].copy_from_slice(bytes);
    storage[bytes.len()] = 0;
    Ok(CStr::from_bytes_with_nul(&storage[..=bytes.len()]).expect("checked path and final NUL"))
}
fn name(bytes: &[u8], used: &mut usize, maximum: usize) -> Result<Vec<u8>, Error> {
    *used = used.saturating_add(bytes.len() + 1);
    admit(maximum, *used)?;
    let mut value = Vec::new();
    value
        .try_reserve_exact(bytes.len() + 1)
        .map_err(|_| fail("reserve native publication names", Failure::Allocation))?;
    *used = used.saturating_add(value.capacity().saturating_sub(bytes.len() + 1));
    admit(maximum, *used)?;
    value.extend_from_slice(bytes);
    value.push(0);
    Ok(value)
}
fn cstr(value: &[u8]) -> &CStr {
    CStr::from_bytes_with_nul(value).expect("retained checked component")
}
fn opened(descriptor: i32, stage: &'static str) -> Result<File, Error> {
    if descriptor < 0 {
        Err(os(stage, io::Error::last_os_error()))
    } else {
        // The successful OS call transfers this unique descriptor to File.
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }
}
fn directory(path: &CStr) -> Result<File, Error> {
    // The checked path buffer is live for this call; the final component is a
    // directory and cannot be followed as a symbolic link.
    opened(
        unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY
                    | libc::O_DIRECTORY
                    | libc::O_NOFOLLOW
                    | libc::O_CLOEXEC
                    | libc::O_NONBLOCK,
            )
        },
        "open native output parent",
    )
}
fn at(parent: &File, name: &CStr, directory: bool) -> Result<File, Error> {
    let flags = libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | if directory { libc::O_DIRECTORY } else { 0 };
    // The descriptor is borrowed from its live File owner; name is terminated.
    opened(
        unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) },
        if directory {
            "open native stage"
        } else {
            "open native executable"
        },
    )
}
fn metadata(file: &File) -> Result<Metadata, Error> {
    file.metadata()
        .map_err(|error| os("inspect native publication identity", error))
}
fn identity(value: &Metadata) -> (u64, u64) {
    (value.dev(), value.ino())
}
fn revision(value: &Metadata) -> (u64, i64, i64, u32) {
    (value.len(), value.mtime(), value.mtime_nsec(), value.mode())
}
fn original_revision(value: &Metadata) -> (u64, i64, i64, u32, i64, i64, u64) {
    (
        value.len(),
        value.mtime(),
        value.mtime_nsec(),
        value.mode(),
        value.ctime(),
        value.ctime_nsec(),
        value.nlink(),
    )
}
fn regular(value: &Metadata) -> Result<(), Error> {
    if value.is_file() && value.mode() & 0o111 != 0 {
        Ok(())
    } else {
        Err(fail(
            "inspect native executable",
            Failure::Invalid("The selected linker must produce a regular executable."),
        ))
    }
}

/// Pinned publication directories and their bounded, lifetime-reserved scratch.
pub struct PinnedPublication {
    parent: File,
    stage: File,
    stage_name: Vec<u8>,
    output_name: Vec<u8>,
}
impl PinnedPublication {
    /// The canonical stage path remains borrowed from the caller. The returned
    /// receipt includes fixed scratch used by publication and cleanup checks.
    pub fn capture(stage: &Path, output: &OsStr, remaining: usize) -> Result<Self, Error> {
        let maximum = remaining.min(MAXIMUM);
        let mut used = size_of::<Self>() + SCRATCH;
        admit(maximum, used)?;
        let (parent, stage_name) = parts(stage)?;
        let output = component(output)?;
        let mut storage = [0; MAX_PATH + 1];
        let parent = directory(buffer(parent.as_os_str().as_bytes(), &mut storage)?)?;
        let stage_name = name(stage_name, &mut used, maximum)?;
        let output_name = name(output, &mut used, maximum)?;
        let stage_file = at(&parent, cstr(&stage_name), true)?;
        let result = Self {
            parent,
            stage: stage_file,
            stage_name,
            output_name,
        };
        result.revalidate(stage)?;
        debug_assert_eq!(used, result.metadata_bytes());
        Ok(result)
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>() + self.stage_name.capacity() + self.output_name.capacity() + SCRATCH
    }
    pub fn revalidate(&self, stage: &Path) -> Result<(), Error> {
        let (parent, stage_name) = parts(stage)?;
        if stage_name != cstr(&self.stage_name).to_bytes() {
            return Err(fail("recheck native stage", Failure::Changed));
        }
        let mut storage = [0; MAX_PATH + 1];
        let reopened_parent = directory(buffer(parent.as_os_str().as_bytes(), &mut storage)?)?;
        let reopened_stage = at(&self.parent, cstr(&self.stage_name), true)?;
        if identity(&metadata(&reopened_parent)?) != identity(&metadata(&self.parent)?)
            || identity(&metadata(&reopened_stage)?) != identity(&metadata(&self.stage)?)
        {
            return Err(fail(
                "recheck native publication directories",
                Failure::Changed,
            ));
        }
        Ok(())
    }
    pub fn publish(&self, stage: &Path, source: &OsStr) -> Result<(), Error> {
        self.publish_opened(stage, source).map(drop)
    }
    /// Return the exact published executable opened by the final identity check.
    /// The caller retains `size_of::<File>()` after this guard's receipt ends.
    pub fn publish_opened(&self, stage: &Path, source: &OsStr) -> Result<File, Error> {
        self.publish_inner(stage, source, || {}, || {})
    }
    fn publish_inner(
        &self,
        stage: &Path,
        source: &OsStr,
        before_link: impl FnOnce(),
        after_link: impl FnOnce(),
    ) -> Result<File, Error> {
        self.revalidate(stage)?;
        let mut storage = [0; MAX_PATH + 1];
        let source = buffer(component(source)?, &mut storage)?;
        let file = at(&self.stage, source, false)?;
        let baseline = metadata(&file)?;
        regular(&baseline)?;
        before_link();
        self.revalidate(stage)?;
        let current = at(&self.stage, source, false)?;
        let current_meta = metadata(&current)?;
        if identity(&current_meta) != identity(&baseline)
            || original_revision(&current_meta) != original_revision(&baseline)
        {
            return Err(fail("recheck native executable", Failure::Changed));
        }
        // Both names and both directory descriptors remain live. Flags zero
        // preserves create-only hard-link semantics without following a source
        // symbolic link; the stage has exclusive build pathname ownership.
        if unsafe {
            libc::linkat(
                self.stage.as_raw_fd(),
                source.as_ptr(),
                self.parent.as_raw_fd(),
                cstr(&self.output_name).as_ptr(),
                0,
            )
        } < 0
        {
            return Err(os("publish native executable", io::Error::last_os_error()));
        }
        after_link();
        let settle = || {
            self.revalidate(stage)?;
            let published = at(&self.parent, cstr(&self.output_name), false)?;
            let published_meta = metadata(&published)?;
            let current = at(&self.stage, source, false)?;
            let source_meta = metadata(&current)?;
            regular(&published_meta)?;
            if identity(&published_meta) != identity(&baseline)
                || revision(&published_meta) != revision(&baseline)
                || published_meta.nlink() != baseline.nlink().saturating_add(1)
                || identity(&source_meta) != identity(&baseline)
                || revision(&source_meta) != revision(&baseline)
                || revision(&metadata(&file)?) != revision(&baseline)
            {
                return Err(fail("recheck published executable", Failure::Changed));
            }
            Ok(published)
        };
        settle().map_err(|mut error| {
            error.published = true;
            error
        })
    }
}
fn parts(stage: &Path) -> Result<(&Path, &[u8]), Error> {
    if !stage.is_absolute()
        || stage.as_os_str().len() > MAX_PATH
        || stage.as_os_str().as_bytes().contains(&0)
    {
        return Err(fail(
            "inspect native stage path",
            Failure::Invalid("Native publication requires the admitted absolute stage path."),
        ));
    }
    let parent = stage.parent().ok_or_else(|| {
        fail(
            "inspect native stage path",
            Failure::Invalid("The native stage needs a parent directory."),
        )
    })?;
    let name = stage.file_name().ok_or_else(|| {
        fail(
            "inspect native stage path",
            Failure::Invalid("The native stage needs a directory name."),
        )
    })?;
    Ok((parent, component(name)?))
}

#[cfg(test)]
mod tests;
