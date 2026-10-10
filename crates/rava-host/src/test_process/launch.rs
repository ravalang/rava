//! Captured runtime environment and descriptor-based working directory.
//!
//! Raw environment traversal is restricted to the documented startup boundary.
//! Child setup uses only fchdir against a File retained by LaunchCommand's borrow.
use super::{ControlIdentity, FrameKind, WorkerError, WorkerReport, WorkerValidationError};
use crate::source_files::build_paths;
use rava_source::configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES};
use std::{
    ffi::{CStr, OsStr, OsString},
    fs::{File, Metadata},
    io,
    marker::PhantomData,
    mem::size_of,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, ffi::OsStringExt, fs::MetadataExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};
const PATH_BYTES: usize = libc::PATH_MAX as usize;
const DIRECTORY_SCRATCH: usize = PATH_BYTES + 2 * size_of::<File>() + 3 * size_of::<Metadata>();

#[derive(Debug)]
pub enum LaunchError {
    Io(io::Error),
    Invalid(&'static str),
    Changed,
    Allocation,
    Limit(ConfigurationLimit),
}
impl From<io::Error> for LaunchError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<build_paths::Error> for LaunchError {
    fn from(value: build_paths::Error) -> Self {
        match value {
            build_paths::Error::Io(error) => Self::Io(error),
            build_paths::Error::Invalid(detail) => Self::Invalid(detail),
            build_paths::Error::Changed => Self::Changed,
            build_paths::Error::Allocation => Self::Allocation,
            build_paths::Error::Limit {
                resource,
                maximum,
                observed,
            } => Self::Limit(ConfigurationLimit {
                resource,
                maximum,
                observed,
            }),
        }
    }
}
struct Environment {
    name: OsString,
    value: OsString,
}
/// Private runtime values. Its Debug implementation intentionally exposes only receipts.
pub struct LaunchContext {
    environment: Vec<Environment>,
    directory: File,
    _path: PathBuf,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl std::fmt::Debug for LaunchContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchContext")
            .field("metadata_bytes", &self.metadata_bytes)
            .field("peak_metadata_bytes", &self.peak_metadata_bytes)
            .finish_non_exhaustive()
    }
}
/// The context borrow keeps the working-directory descriptor alive through spawn and settlement.
pub struct LaunchCommand<'a> {
    command: Command,
    _context: &'a LaunchContext,
    metadata_bytes: usize,
}
impl std::fmt::Debug for LaunchCommand<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchCommand")
            .field("metadata_bytes", &self.metadata_bytes)
            .finish_non_exhaustive()
    }
}
struct Budget {
    maximum: usize,
    used: usize,
    peak: usize,
}
impl Budget {
    fn new(maximum: usize) -> Self {
        Self {
            maximum: maximum.min(MAX_CONFIGURATION_BYTES),
            used: 0,
            peak: 0,
        }
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), LaunchError> {
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            return Err(limit(
                "runtime launch metadata bytes",
                self.maximum,
                observed,
            ));
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted launch storage");
    }
    fn copy(&mut self, value: &[u8]) -> Result<OsString, LaunchError> {
        self.reserve(value.len())?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(value.len())
            .map_err(|_| LaunchError::Allocation)?;
        self.reserve(bytes.capacity().saturating_sub(value.len()))?;
        bytes.extend_from_slice(value);
        Ok(OsString::from_vec(bytes))
    }
}
fn limit(resource: &'static str, maximum: usize, observed: usize) -> LaunchError {
    LaunchError::Limit(ConfigurationLimit {
        resource,
        maximum,
        observed,
    })
}
fn validate(name: &[u8], value: &[u8]) -> Result<(), LaunchError> {
    if name.is_empty() || name.contains(&b'=') || name.contains(&0) || value.contains(&0) {
        return Err(LaunchError::Invalid(
            "runtime environment entry is malformed",
        ));
    }
    Ok(())
}
fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}
fn open_directory(path: &Path) -> Result<File, LaunchError> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= PATH_BYTES {
        return Err(limit(
            "runtime directory path bytes",
            PATH_BYTES - 1,
            bytes.len(),
        ));
    }
    if bytes.contains(&0) {
        return Err(LaunchError::Invalid("runtime directory path contains NUL"));
    }
    let mut spelling = [0u8; PATH_BYTES];
    spelling[..bytes.len()].copy_from_slice(bytes);
    let name = CStr::from_bytes_with_nul(&spelling[..=bytes.len()])
        .map_err(|_| LaunchError::Invalid("runtime directory needs one final NUL"))?;
    // The initialized bounded path remains alive; open transfers one descriptor.
    let fd = unsafe {
        libc::open(
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
impl LaunchContext {
    /// Capture process values before any concurrent environment writer exists.
    ///
    /// # Safety
    /// Call only during single-threaded startup. No thread, signal handler or
    /// foreign library may mutate environ or its strings throughout this call.
    pub unsafe fn capture_at_startup(remaining: usize) -> Result<Self, LaunchError> {
        // The caller's startup guarantee covers the borrowed raw vector and strings.
        let entries = RawEnvironment {
            entries: unsafe { environment_pointer() },
            index: 0,
            scanned: 0,
            maximum: remaining.min(MAX_CONFIGURATION_BYTES),
            finished: false,
            _borrow: PhantomData,
        };
        Self::capture(entries, None, remaining)
    }
    /// Copy explicit environment values and pin the selected working directory.
    /// The allowance excludes the caller's borrowed inputs.
    pub fn from_values(
        environment: &[(&OsStr, &OsStr)],
        directory: &Path,
        remaining: usize,
    ) -> Result<Self, LaunchError> {
        let entries = environment
            .iter()
            .map(|(name, value)| Ok((name.as_bytes(), value.as_bytes())));
        Self::capture(entries, Some(directory), remaining)
    }
    fn capture<'a, I>(
        entries: I,
        requested: Option<&Path>,
        remaining: usize,
    ) -> Result<Self, LaunchError>
    where
        I: Iterator<Item = Result<(&'a [u8], &'a [u8]), LaunchError>> + Clone,
    {
        let mut budget = Budget::new(remaining);
        let traversal = size_of::<Budget>() + 2 * size_of::<I>();
        budget.reserve(size_of::<Self>() + traversal)?;
        let mut count = 0usize;
        let mut content = 0usize;
        for row in entries.clone() {
            let (name, value) = row?;
            count = count.saturating_add(1);
            content = content
                .saturating_add(name.len())
                .saturating_add(value.len());
            // Preflight the complete retained vector/body before allocating any entry.
            let observed = budget
                .used
                .saturating_add(count.saturating_mul(size_of::<Environment>()))
                .saturating_add(content);
            if observed > budget.maximum {
                return Err(limit(
                    "runtime launch metadata bytes",
                    budget.maximum,
                    observed,
                ));
            }
            validate(name, value)?;
        }
        budget.reserve(count.saturating_mul(size_of::<Environment>()))?;
        let mut environment = Vec::new();
        environment
            .try_reserve_exact(count)
            .map_err(|_| LaunchError::Allocation)?;
        budget.reserve(
            environment
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<Environment>()),
        )?;
        for row in entries {
            let (name, value) = row?;
            environment.push(Environment {
                name: budget.copy(name)?,
                value: budget.copy(value)?,
            });
        }
        environment.sort_unstable_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
        if environment
            .windows(2)
            .any(|pair| pair[0].name == pair[1].name)
        {
            return Err(LaunchError::Invalid(
                "runtime environment names must be unique",
            ));
        }
        budget.reserve(DIRECTORY_SCRATCH)?;
        let directory = open_directory(requested.unwrap_or(Path::new(".")))?;
        let before = directory.metadata()?;
        let path = match requested {
            Some(path) => build_paths::canonical_directory(path, budget.remaining())?,
            None => build_paths::current_directory(budget.remaining())?,
        };
        // Resolver peak is its fixed workspace, temporary PathBuf header and
        // actual returned capacity. The header is already inline in this owner.
        let resolver_peak = build_paths::SCRATCH_BYTES + size_of::<PathBuf>() + path.capacity();
        budget.reserve(resolver_peak)?;
        budget.release(build_paths::SCRATCH_BYTES + size_of::<PathBuf>());
        let reopened = open_directory(&path)?;
        if identity(&reopened.metadata()?) != identity(&before) {
            return Err(LaunchError::Changed);
        }
        drop(reopened);
        budget.release(DIRECTORY_SCRATCH + traversal);
        Ok(Self {
            environment,
            directory,
            _path: path,
            metadata_bytes: budget.used,
            peak_metadata_bytes: budget.peak,
        })
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
    /// Construct the exact captured launch. The caller retains this owner's
    /// receipt and the returned command/spawn allowance beside supervision.
    pub fn command<'a>(
        &'a self,
        executable: &Path,
        arguments: &[&OsStr],
        remaining: usize,
    ) -> Result<LaunchCommand<'a>, LaunchError> {
        let mut budget = Budget::new(remaining);
        // Bound the number of borrowed arguments before walking them, then
        // their total byte lengths before scanning contents for NUL.
        let fixed = size_of::<LaunchCommand>()
            .saturating_add(4096usize.saturating_mul(self.environment.len().saturating_add(1)))
            .saturating_add(
                4usize
                    .saturating_mul(
                        arguments
                            .len()
                            .saturating_add(self.environment.len())
                            .saturating_add(3),
                    )
                    .saturating_mul(size_of::<*const u8>()),
            );
        budget.reserve(fixed)?;
        let bytes = self.command_bytes(executable, arguments);
        budget.reserve(bytes.saturating_sub(fixed))?;
        if !executable.is_absolute()
            || executable.as_os_str().as_bytes().contains(&0)
            || arguments.iter().any(|arg| arg.as_bytes().contains(&0))
        {
            return Err(LaunchError::Invalid(
                "runtime executable and arguments are invalid",
            ));
        }
        let mut command = Command::new(executable);
        command.args(arguments).env_clear();
        for row in &self.environment {
            command.env(&row.name, &row.value);
        }
        let directory = self.directory.as_raw_fd();
        // LaunchCommand borrows the File owner through spawn/settlement. fchdir
        // is async-signal-safe and this callback precedes worker FD remapping.
        unsafe {
            command.pre_exec(move || {
                if libc::fchdir(directory) < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        Ok(LaunchCommand {
            command,
            _context: self,
            metadata_bytes: bytes,
        })
    }
    fn command_bytes(&self, executable: &Path, arguments: &[&OsStr]) -> usize {
        // Pinned Rust 1.96 Unix process implementation: program is held twice;
        // argv CString/vector growth uses four text/pointer shares. Two env
        // BTreeMaps plus spawn CStrings use eight text and 4096 bytes per entry.
        // The fixed tree share also covers both boxed pre_exec callbacks and
        // their pointer vector. Cwd is an already admitted File, with no copy.
        let program = executable.as_os_str().as_bytes().len().saturating_add(1);
        let args = arguments.iter().fold(0usize, |n, value| {
            n.saturating_add(value.as_bytes().len()).saturating_add(1)
        });
        let env = self.environment.iter().fold(0usize, |n, row| {
            n.saturating_add(row.name.as_bytes().len())
                .saturating_add(row.value.as_bytes().len())
                .saturating_add(2)
        });
        let m = self.environment.len();
        size_of::<LaunchCommand>()
            .saturating_add(
                4usize.saturating_mul(2usize.saturating_mul(program).saturating_add(args)),
            )
            .saturating_add(8usize.saturating_mul(env))
            .saturating_add(4096usize.saturating_mul(m.saturating_add(1)))
            .saturating_add(
                4usize
                    .saturating_mul(arguments.len().saturating_add(m).saturating_add(3))
                    .saturating_mul(size_of::<*const u8>()),
            )
    }
}
impl LaunchCommand<'_> {
    /// Includes opaque Command/spawn scratch, retained until the child settles.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn run(
        self,
        capsule: &File,
        identity: &ControlIdentity,
        timeout: Duration,
        cancellation: &AtomicBool,
        remaining: usize,
        validate: impl FnMut(FrameKind, &[u8], usize) -> Result<(), WorkerValidationError>,
    ) -> Result<WorkerReport, WorkerError> {
        super::run_admitted(
            self.command,
            capsule,
            identity,
            timeout,
            cancellation,
            remaining,
            validate,
        )
    }
}

#[derive(Clone)]
struct RawEnvironment<'a> {
    entries: *const *const libc::c_char,
    index: usize,
    scanned: usize,
    maximum: usize,
    finished: bool,
    _borrow: PhantomData<&'a CStr>,
}
impl<'a> Iterator for RawEnvironment<'a> {
    type Item = Result<(&'a [u8], &'a [u8]), LaunchError>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.finished || self.entries.is_null() {
            return None;
        }
        // Only capture_at_startup creates this iterator; its caller guarantees
        // that the complete environment vector and all strings remain live.
        let entry = unsafe { *self.entries.add(self.index) };
        if entry.is_null() {
            self.finished = true;
            return None;
        }
        self.scanned = self
            .scanned
            .saturating_add(size_of::<*const libc::c_char>());
        if self.scanned >= self.maximum {
            self.finished = true;
            return Some(Err(limit(
                "runtime environment scan bytes",
                self.maximum,
                self.scanned.saturating_add(1),
            )));
        }
        let remaining = self.maximum - self.scanned;
        let length = unsafe { libc::strnlen(entry, remaining) };
        if length == remaining {
            self.finished = true;
            return Some(Err(limit(
                "runtime environment scan bytes",
                self.maximum,
                self.maximum.saturating_add(1),
            )));
        }
        let bytes = unsafe { std::slice::from_raw_parts(entry.cast::<u8>(), length) };
        self.scanned += length + 1;
        self.index += 1;
        let Some(split) = bytes.iter().position(|byte| *byte == b'=') else {
            return Some(Err(LaunchError::Invalid(
                "runtime environment entry is malformed",
            )));
        };
        Some(Ok((&bytes[..split], &bytes[split + 1..])))
    }
}
unsafe fn environment_pointer() -> *const *const libc::c_char {
    #[cfg(target_vendor = "apple")]
    {
        let pointer = unsafe { libc::_NSGetEnviron() };
        if pointer.is_null() {
            std::ptr::null()
        } else {
            unsafe { *pointer }.cast()
        }
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        unsafe extern "C" {
            static mut environ: *const *const libc::c_char;
        }
        unsafe { environ }
    }
}

#[cfg(test)]
mod tests;
