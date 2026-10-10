//! Original host records remain pinned while an immutable session is in use.
use super::*;
use rava_host::source_files::SourceDirectory;
use sha2::{Digest as _, Sha256};
use std::{
    fs::{File, Metadata},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileExt, MetadataExt},
    },
    path::{Component, PathBuf},
};

const READ_BYTES: usize = 64 * 1024;
const MAX_PATH: usize = 4096;
const MAX_COMPONENTS: usize = 128;
const PATH_WORKSPACE: usize = MAX_PATH + 1 + MAX_COMPONENTS * size_of::<Component<'static>>();
const ERROR_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Revision {
    device: u64,
    inode: u64,
    length: u64,
    mode: u32,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl Revision {
    fn new(value: &Metadata) -> Self {
        Self {
            device: value.dev(),
            inode: value.ino(),
            length: value.len(),
            mode: value.mode(),
            links: value.nlink(),
            modified: (value.mtime(), value.mtime_nsec()),
            changed: (value.ctime(), value.ctime_nsec()),
        }
    }
}

pub(super) struct Snapshot {
    file: File,
    revision: Revision,
    digest: [u8; 32],
}
pub(super) struct Inputs {
    selected: PathBuf,
    files: [Snapshot; 3],
}
// Capture/result headers, the streaming hasher, current/reopened descriptors,
// all metadata results and the ordinary SourceDirectory path buffers overlap.
const WORKSPACE: usize = READ_BYTES
    + PATH_WORKSPACE
    + ERROR_BYTES
    + size_of::<Inputs>()
    + 4 * size_of::<Snapshot>()
    + size_of::<SourceDirectory>()
    + 3 * size_of::<File>()
    + 4 * size_of::<Metadata>()
    + 2 * size_of::<Sha256>()
    + size_of::<[u8; 32]>()
    + size_of::<[&Path; 3]>()
    + size_of::<Result<(), Diagnostic>>()
    + 16 * size_of::<usize>();

fn failure(error: io::Error) -> Diagnostic {
    let error = if error.kind() == io::ErrorKind::NotFound {
        LoadError::InputsMissing
    } else {
        LoadError::Io(error)
    };
    host_error(error, None)
}
fn changed() -> Diagnostic {
    invalid(
        None,
        "host session",
        "A retained host selection, catalog or local binding changed. Refresh the configured project with its current host selection.",
    )
}
fn relative(path: &Path) -> Result<&Path, Diagnostic> {
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() > MAX_PATH {
        return Err(diagnostics::limit(
            "host session path bytes",
            MAX_PATH as u64,
            bytes.len() as u64,
            None,
        ));
    }
    if !path.is_absolute()
        || bytes.contains(&0)
        || bytes[1..]
            .split(|b| *b == b'/')
            .any(|part| part.is_empty() || part == b"." || part == b"..")
    {
        return Err(host_error(
            LoadError::Invalid("host session paths must be absolute ordinary components"),
            None,
        ));
    }
    let value = path.strip_prefix("/").map_err(|_| changed())?;
    let count = value.components().count();
    if count > MAX_COMPONENTS {
        return Err(diagnostics::limit(
            "host session path components",
            MAX_COMPONENTS as u64,
            count as u64,
            None,
        ));
    }
    Ok(value)
}

fn digest(file: &File, length: u64) -> Result<[u8; 32], Diagnostic> {
    let mut buffer = [0; READ_BYTES];
    let mut hasher = Sha256::new();
    let mut offset = 0u64;
    loop {
        // One extra byte detects growth while retaining the original byte cap.
        let maximum = usize::try_from(length.saturating_sub(offset).saturating_add(1))
            .unwrap_or(READ_BYTES)
            .min(READ_BYTES);
        let count = match file.read_at(&mut buffer[..maximum], offset) {
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(failure(error)),
        };
        if count == 0 {
            break;
        }
        offset = offset.checked_add(count as u64).ok_or_else(changed)?;
        if offset > length {
            return Err(changed());
        }
        hasher.update(&buffer[..count]);
    }
    if offset != length {
        return Err(changed());
    }
    Ok(hasher.finalize().into())
}

pub(super) fn capture(
    path: &Path,
    maximum: usize,
    budget: &mut LocalMetadataBudget,
) -> Result<Snapshot, Diagnostic> {
    budget.reserve(WORKSPACE, None)?;
    let path = relative(path)?;
    let root = SourceDirectory::open(Path::new("/")).map_err(failure)?;
    let file = root.open_regular(path).map_err(failure)?;
    let revision = Revision::new(&file.metadata().map_err(failure)?);
    if revision.length > maximum as u64 {
        return Err(diagnostics::limit(
            "host session input bytes",
            maximum as u64,
            revision.length,
            None,
        ));
    }
    let digest = digest(&file, revision.length)?;
    let reopened = root.open_regular(path).map_err(failure)?;
    if Revision::new(&file.metadata().map_err(failure)?) != revision
        || Revision::new(&reopened.metadata().map_err(failure)?) != revision
    {
        return Err(changed());
    }
    drop(reopened);
    drop(root);
    budget.release(WORKSPACE);
    Ok(Snapshot {
        file,
        revision,
        digest,
    })
}

impl Inputs {
    pub(super) fn new(
        selected: PathBuf,
        selection: Snapshot,
        catalog: Snapshot,
        bindings: Snapshot,
    ) -> Self {
        Self {
            selected,
            files: [selection, catalog, bindings],
        }
    }
    pub(super) fn check(
        &self,
        selection: &HostSelection,
        budget: &mut LocalMetadataBudget,
        after_read: &mut impl FnMut(usize),
    ) -> Result<(), Diagnostic> {
        budget.reserve(WORKSPACE, None)?;
        let root = SourceDirectory::open(Path::new("/")).map_err(failure)?;
        let paths = [
            self.selected.as_path(),
            selection.catalog_file().as_path(),
            selection.bindings_file(),
        ];
        for (index, (original, path)) in self.files.iter().zip(paths).enumerate() {
            let path = relative(path)?;
            let current = root.open_regular(path).map_err(failure)?;
            if Revision::new(&original.file.metadata().map_err(failure)?) != original.revision
                || Revision::new(&current.metadata().map_err(failure)?) != original.revision
            {
                return Err(changed());
            }
            let actual = digest(&current, original.revision.length)?;
            after_read(index);
            let reopened = root.open_regular(path).map_err(failure)?;
            if actual != original.digest
                || Revision::new(&original.file.metadata().map_err(failure)?) != original.revision
                || Revision::new(&current.metadata().map_err(failure)?) != original.revision
                || Revision::new(&reopened.metadata().map_err(failure)?) != original.revision
            {
                return Err(changed());
            }
        }
        // Detect an earlier record changing while a later record was streamed.
        for (original, path) in self.files.iter().zip(paths) {
            let current = root.open_regular(relative(path)?).map_err(failure)?;
            if Revision::new(&original.file.metadata().map_err(failure)?) != original.revision
                || Revision::new(&current.metadata().map_err(failure)?) != original.revision
            {
                return Err(changed());
            }
        }
        drop(root);
        budget.release(WORKSPACE);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
