//! Descriptor-relative publication of a lock captured before input selection.
//!
//! OS calls receive owned directory descriptors and fixed single-component names.
//! This child uses the documented source_files OS boundary and safe caller APIs.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_LOCK_BYTES: usize = 16 * 1024 * 1024;
/// Maximum concurrently retained comparison scratch during publication.
pub const PUBLICATION_SCRATCH_BYTES: usize = 64 * 1024;
const LOCK: &CStr = c"rava.lock";
const GUARD: &CStr = c".rava.lock.guard";

#[derive(Debug)]
pub enum Failure<E> {
    Changed,
    Target,
    Limit,
    Io(io::Error),
    Validation(E),
}
#[derive(Debug)]
pub struct Error<E> {
    pub failure: Failure<E>,
    pub stage: &'static str,
    pub published: bool,
    pub cleanup: Option<String>,
}
impl<E> Error<E> {
    fn new(stage: &'static str, failure: Failure<E>) -> Self {
        Self {
            failure,
            stage,
            published: false,
            cleanup: None,
        }
    }
    fn io(stage: &'static str, error: io::Error) -> Self {
        Self::new(stage, Failure::Io(error))
    }
}
struct Prior {
    file: File,
    metadata: Metadata,
    bytes: Vec<u8>,
}
/// Pins the application directory and the exact prior lock before discovery.
/// Original bytes are borrowed by the schema adapter and never reselected here.
pub struct Baseline {
    directory: File,
    root: PathBuf,
    root_identity: (u64, u64),
    prior: Option<Prior>,
    maximum: usize,
}
fn regular(file: &File) -> io::Result<Metadata> {
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a lock or publication guard must be a regular file with one link",
        ));
    }
    Ok(metadata)
}
fn same(before: &Metadata, after: &Metadata) -> bool {
    identity(before) == identity(after) && revision(before) == revision(after)
}
fn same_bytes(file: &File, expected: &[u8]) -> io::Result<bool> {
    use std::os::unix::fs::FileExt;
    let mut scratch = [0u8; PUBLICATION_SCRATCH_BYTES];
    for (index, part) in expected.chunks(scratch.len()).enumerate() {
        let offset = (index * scratch.len()) as u64;
        file.read_exact_at(&mut scratch[..part.len()], offset)?;
        if &scratch[..part.len()] != part {
            return Ok(false);
        }
    }
    let mut end = [0];
    Ok(file.read_at(&mut end, expected.len() as u64)? == 0)
}
fn optional(dir: &File) -> io::Result<Option<File>> {
    match open_at(dir, LOCK, libc::O_RDONLY) {
        Ok(file) => {
            regular(&file)?;
            Ok(Some(file))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
fn read_prior(file: File, maximum: usize) -> io::Result<Prior> {
    use std::os::unix::fs::FileExt;
    let metadata = regular(&file)?;
    let length = usize::try_from(metadata.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
    if length > maximum {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| io::Error::other("lock input storage could not be reserved"))?;
    if bytes.capacity() > maximum {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    bytes.resize(length, 0);
    file.read_exact_at(&mut bytes, 0)?;
    let mut end = [0];
    if file.read_at(&mut end, length as u64)? != 0 || !same(&metadata, &file.metadata()?) {
        return Err(io::Error::other("lock input changed while being captured"));
    }
    Ok(Prior {
        file,
        metadata,
        bytes,
    })
}
struct Guard {
    _file: LockedFile,
    identity: Metadata,
}
fn acquire<E>(directory: &File) -> Result<Guard, Error<E>> {
    let file = open_at(directory, GUARD, libc::O_RDWR | libc::O_CREAT)
        .map_err(|e| Error::io("reserve lock publication", e))?;
    let identity = regular(&file).map_err(|e| Error::io("inspect lock guard", e))?;
    let file =
        LockedFile::exclusive(file).map_err(|e| Error::io("reserve lock publication", e.into()))?;
    Ok(Guard {
        _file: file,
        identity,
    })
}
fn pin<E>(root: &Path) -> Result<(PathBuf, File), Error<E>> {
    let stage = "capture lock baseline";
    let length = root.as_os_str().as_bytes().len();
    if length > 16_384 {
        return Err(Error::new(stage, Failure::Limit));
    }
    let mut owned = PathBuf::new();
    owned
        .try_reserve_exact(length)
        .map_err(|_| Error::new(stage, Failure::Limit))?;
    if owned.capacity() > 16_384 {
        return Err(Error::new(stage, Failure::Limit));
    }
    owned.push(root);
    let directory = SourceDirectory::open(root)
        .map_err(|e| Error::io(stage, e))?
        .directory;
    Ok((owned, directory))
}
/// Legacy publication captures its prior lock after acquiring kernel ownership.
/// The explicit-baseline API retains its earlier, before-discovery capture point.
pub fn publish_current<E>(
    root: &Path,
    maximum: usize,
    bytes: &[u8],
    revalidate: impl FnOnce() -> Result<(), E>,
) -> Result<(), Error<E>> {
    let (root, directory) = pin(root)?;
    let guard = acquire(&directory)?;
    let baseline = Baseline::capture_pinned(root, directory, maximum)?;
    baseline.publish_owned(bytes, revalidate, |directory| directory.sync_all(), guard)
}
impl Baseline {
    pub fn capture(root: &Path, maximum: usize) -> Result<Self, Error<std::convert::Infallible>> {
        let (root, directory) = pin(root)?;
        Self::capture_pinned(root, directory, maximum)
    }
    fn capture_pinned<E>(root: PathBuf, directory: File, maximum: usize) -> Result<Self, Error<E>> {
        let stage = "capture lock baseline";
        let maximum = maximum.min(MAX_LOCK_BYTES);
        let root_identity = identity(&directory.metadata().map_err(|e| Error::io(stage, e))?);
        let prior = optional(&directory)
            .and_then(|file| file.map(|file| read_prior(file, maximum)).transpose())
            .map_err(|e| Error::io(stage, e))?;
        let baseline = Self {
            directory,
            root,
            root_identity,
            prior,
            maximum,
        };
        baseline.check().map_err(|e| Error::io(stage, e))?;
        Ok(baseline)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        self.prior.as_ref().map(|prior| prior.bytes.as_slice())
    }
    pub fn metadata_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.root.capacity()
            + self
                .prior
                .as_ref()
                .map_or(0, |prior| prior.bytes.capacity())
    }
    /// Compare the selected directory and original lock without publishing.
    pub fn revalidate(&self) -> Result<(), Error<std::convert::Infallible>> {
        self.check()
            .map_err(|e| Error::io("recheck lock baseline", e))
    }
    fn check(&self) -> io::Result<()> {
        use std::os::unix::fs::FileExt;
        let current_root = SourceDirectory::open(&self.root)?;
        if identity(&current_root.metadata()?) != self.root_identity {
            return Err(io::Error::other(
                "the selected application directory changed",
            ));
        }
        match (&self.prior, optional(&self.directory)?) {
            (None, None) => Ok(()),
            (Some(prior), Some(current)) => {
                if !same(&prior.metadata, &regular(&current)?)
                    || !same(&prior.metadata, &prior.file.metadata()?)
                {
                    return Err(io::Error::other("the prior lock identity changed"));
                }
                // Compare without allocating another complete lock buffer.
                let mut scratch = [0u8; PUBLICATION_SCRATCH_BYTES];
                for (index, expected) in prior.bytes.chunks(scratch.len()).enumerate() {
                    let offset = (index * scratch.len()) as u64;
                    current.read_exact_at(&mut scratch[..expected.len()], offset)?;
                    if &scratch[..expected.len()] != expected {
                        return Err(io::Error::other("the prior lock bytes changed"));
                    }
                }
                if !same(&prior.metadata, &current.metadata()?) {
                    return Err(io::Error::other("the prior lock changed during comparison"));
                }
                Ok(())
            }
            _ => Err(io::Error::other("the prior lock presence changed")),
        }
    }
    pub fn publish<E>(
        &self,
        bytes: &[u8],
        revalidate: impl FnOnce() -> Result<(), E>,
    ) -> Result<(), Error<E>> {
        self.publish_with_sync(bytes, revalidate, |directory| directory.sync_all())
    }
    fn publish_with_sync<E>(
        &self,
        bytes: &[u8],
        revalidate: impl FnOnce() -> Result<(), E>,
        sync_directory: impl FnOnce(&File) -> io::Result<()>,
    ) -> Result<(), Error<E>> {
        self.check()
            .map_err(|e| Error::io("recheck lock baseline", e))?;
        let guard = acquire(&self.directory)?;
        self.publish_owned(bytes, revalidate, sync_directory, guard)
    }
    fn publish_owned<E>(
        &self,
        bytes: &[u8],
        revalidate: impl FnOnce() -> Result<(), E>,
        sync_directory: impl FnOnce(&File) -> io::Result<()>,
        guard: Guard,
    ) -> Result<(), Error<E>> {
        if bytes.len() > self.maximum {
            return Err(Error::new("admit lock output", Failure::Limit));
        }
        self.check()
            .map_err(|e| Error::io("recheck lock baseline", e))?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut reserved = None;
        for _ in 0..128 {
            let name = CString::new(format!(
                ".rava.lock.pending-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ))
            .expect("fixed temporary name");
            match open_at(
                &self.directory,
                &name,
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
            ) {
                Ok(file) => {
                    reserved = Some((name, file));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(Error::io("reserve pending lock", error)),
            }
        }
        let (name, mut file) =
            reserved.ok_or_else(|| Error::new("reserve pending lock", Failure::Limit))?;
        let temporary_identity =
            identity(&regular(&file).map_err(|e| Error::io("inspect pending lock", e))?);
        let mut temporary = Temporary {
            directory: &self.directory,
            name,
            expected: temporary_identity,
            armed: true,
        };
        let result = (|| {
            file.write_all(bytes)
                .map_err(|e| Error::io("write pending lock", e))?;
            file.sync_all()
                .map_err(|e| Error::io("synchronize pending lock", e))?;
            let written_identity =
                regular(&file).map_err(|e| Error::io("inspect pending lock", e))?;
            revalidate()
                .map_err(|e| Error::new("recheck package inputs", Failure::Validation(e)))?;
            self.check()
                .map_err(|e| Error::io("recheck lock baseline", e))?;
            let current_guard = open_at(&self.directory, GUARD, libc::O_RDONLY)
                .map_err(|e| Error::io("recheck lock guard", e))?;
            if identity(&regular(&current_guard).map_err(|e| Error::io("recheck lock guard", e))?)
                != identity(&guard.identity)
            {
                return Err(Error::new("recheck lock guard", Failure::Changed));
            }
            let current_temp = open_at(&self.directory, &temporary.name, libc::O_RDONLY)
                .map_err(|e| Error::io("recheck pending lock", e))?;
            if !same(
                &written_identity,
                &regular(&current_temp).map_err(|e| Error::io("recheck pending lock", e))?,
            ) || !same(
                &written_identity,
                &file
                    .metadata()
                    .map_err(|e| Error::io("recheck pending lock", e))?,
            ) {
                return Err(Error::new("recheck pending lock", Failure::Changed));
            }
            if !same_bytes(&current_temp, bytes)
                .map_err(|e| Error::io("recheck pending lock bytes", e))?
                || !same(
                    &written_identity,
                    &current_temp
                        .metadata()
                        .map_err(|e| Error::io("recheck pending lock bytes", e))?,
                )
            {
                return Err(Error::new("recheck pending lock bytes", Failure::Changed));
            }
            let result = unsafe {
                libc::renameat(
                    self.directory.as_raw_fd(),
                    temporary.name.as_ptr(),
                    self.directory.as_raw_fd(),
                    LOCK.as_ptr(),
                )
            };
            if result != 0 {
                return Err(Error::io("publish lock", io::Error::last_os_error()));
            }
            temporary.armed = false;
            sync_directory(&self.directory).map_err(|e| Error {
                failure: Failure::Io(e),
                stage: "synchronize lock directory",
                published: true,
                cleanup: None,
            })
        })();
        match (result, temporary.remove()) {
            (Err(mut error), Err(cleanup)) => {
                error.cleanup = Some(cleanup.to_string());
                Err(error)
            }
            (result, _) => result,
        }
    }
}
struct Temporary<'a> {
    directory: &'a File,
    name: CString,
    expected: (u64, u64),
    armed: bool,
}
impl Temporary<'_> {
    fn remove(&mut self) -> io::Result<()> {
        if !self.armed {
            return Ok(());
        }
        match open_at(self.directory, &self.name, libc::O_RDONLY) {
            Ok(file) if identity(&file.metadata()?) == self.expected => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                self.armed = false;
                return Ok(());
            }
            Err(error) => return Err(error),
            _ => {
                self.armed = false;
                return Err(io::Error::other(
                    "pending lock pathname changed before cleanup",
                ));
            }
        }
        let result = unsafe { libc::unlinkat(self.directory.as_raw_fd(), self.name.as_ptr(), 0) };
        if result != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::NotFound {
                return Err(error);
            }
        }
        self.armed = false;
        Ok(())
    }
}
impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[cfg(test)]
mod tests;
