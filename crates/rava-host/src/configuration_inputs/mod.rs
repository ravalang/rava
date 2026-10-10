//! Explicit host location bindings for an immutable, selected toolchain catalog.
use crate::source_files::SourceDirectory;
use rava_source::{
    configuration::{
        CatalogAllowance, CatalogInput, CatalogObjectIndex, CheckedToolchainCatalog,
        CompilerIdentity, ConfigurationError, ConfigurationErrorKind, ConfigurationLimit,
        HostCatalogSelection, InventoryInput, MAX_CATALOG_BYTES, MAX_EVIDENCE_BYTES,
        MAX_INVENTORY_BYTES, MAX_OBJECTS, ObjectKind,
    },
    package_identity::Digest,
};
use std::{
    fmt,
    fs::Metadata,
    io,
    mem::size_of,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileExt, MetadataExt},
    },
    path::{Component, Path, PathBuf},
    sync::Arc,
};

const ARC_HEADER: usize = 2 * size_of::<usize>();
const MAX_PATH: usize = 4096;
const MAX_COMPONENTS: usize = 128;
const PATH_SCRATCH: usize = MAX_PATH + 1 + MAX_COMPONENTS * size_of::<Component<'static>>();
pub mod composed_runtime;
mod host_selection;
mod local_bindings;
pub mod native_driver;
pub mod native_files;
pub mod native_host;
pub mod native_plan;
pub mod native_preparation;
mod selected;
pub use host_selection::HostSelection;
pub use local_bindings::LocalBindings;
pub use selected::{CatalogBinding, RetainedConfiguration, load_selected};

#[derive(Debug)]
pub struct ObjectLocation {
    pub digest: Digest,
    pub path: PathBuf,
}
/// Keeps the original allocation capacity visible to the loading boundary.
#[derive(Debug)]
pub struct ObjectLocations(Vec<ObjectLocation>);
impl ObjectLocations {
    pub fn from_rows(rows: Vec<ObjectLocation>) -> Self {
        Self(rows)
    }
    pub fn rows(&self) -> &[ObjectLocation] {
        &self.0
    }
}

#[derive(Debug)]
pub enum LoadError {
    InputsMissing,
    Changed,
    Invalid(&'static str),
    Io(io::Error),
    Configuration(ConfigurationError),
}
impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputsMissing => {
                f.write_str("inputs_missing: a selected catalog input is unavailable")
            }
            Self::Changed => f.write_str("a selected catalog input changed while being read"),
            Self::Invalid(detail) => f.write_str(detail),
            Self::Io(error) => error.fmt(f),
            Self::Configuration(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for LoadError {}
impl From<ConfigurationError> for LoadError {
    fn from(error: ConfigurationError) -> Self {
        Self::Configuration(error)
    }
}
fn io_error(error: io::Error) -> LoadError {
    if error.kind() == io::ErrorKind::NotFound {
        LoadError::InputsMissing
    } else {
        LoadError::Io(error)
    }
}
fn limit(resource: &'static str, maximum: usize, observed: usize) -> LoadError {
    ConfigurationError {
        kind: ConfigurationErrorKind::Limit,
        field: resource,
        detail: "selected catalog inputs exceed their admitted allowance",
        limit: Some(ConfigurationLimit {
            resource,
            maximum,
            observed,
        }),
    }
    .into()
}
fn check_limit(resource: &'static str, maximum: usize, observed: usize) -> Result<(), LoadError> {
    if observed > maximum {
        return Err(limit(resource, maximum, observed));
    }
    Ok(())
}
struct Ledger {
    used: usize,
    maximum: usize,
    resource: &'static str,
}
impl Ledger {
    fn reserve(&mut self, bytes: usize) -> Result<(), LoadError> {
        let total = self.used.saturating_add(bytes);
        check_limit(self.resource, self.maximum, total)?;
        self.used = total;
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted host input storage");
    }
    fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    fn allocation(&self) -> LoadError {
        LoadError::Invalid("selected catalog storage could not be reserved")
    }
}
fn relative(path: &Path) -> Result<&Path, LoadError> {
    let bytes = path.as_os_str().as_bytes();
    check_limit("catalog input path bytes", MAX_PATH, bytes.len())?;
    if !path.is_absolute()
        || bytes.contains(&0)
        || bytes[1..]
            .split(|b| *b == b'/')
            .any(|part| part.is_empty() || part == b"." || part == b"..")
    {
        return Err(LoadError::Invalid(
            "catalog input paths must be absolute ordinary components",
        ));
    }
    let relative = path
        .strip_prefix("/")
        .map_err(|_| LoadError::Invalid("catalog input path needs a filesystem root"))?;
    check_limit(
        "catalog input path components",
        MAX_COMPONENTS,
        relative.components().count(),
    )?;
    Ok(relative)
}
fn identity(metadata: &Metadata) -> (u64, u64, u64, i64, i64, i64, i64, u64) {
    (
        metadata.dev(),
        metadata.ino(),
        metadata.len(),
        metadata.mtime(),
        metadata.mtime_nsec(),
        metadata.ctime(),
        metadata.ctime_nsec(),
        metadata.nlink(),
    )
}
fn read(
    root: &SourceDirectory,
    path: &Path,
    expected: Option<u64>,
    maximum: usize,
    ledger: &mut Ledger,
) -> Result<Arc<[u8]>, LoadError> {
    read_observed(root, path, expected, maximum, ledger, || {})
}
fn read_observed(
    root: &SourceDirectory,
    path: &Path,
    expected: Option<u64>,
    maximum: usize,
    ledger: &mut Ledger,
    after_read: impl FnOnce(),
) -> Result<Arc<[u8]>, LoadError> {
    let path = relative(path)?;
    ledger.reserve(PATH_SCRATCH)?;
    let file = root.open_regular(path).map_err(io_error)?;
    let before = file.metadata().map_err(io_error)?;
    if expected.is_some_and(|length| length != before.len()) {
        return Err(LoadError::Changed);
    }
    let length = usize::try_from(before.len())
        .map_err(|_| limit("catalog input bytes", maximum, usize::MAX))?;
    check_limit("catalog input bytes", maximum, length)?;
    ledger.reserve(length.saturating_add(1))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length + 1)
        .map_err(|_| ledger.allocation())?;
    // Account for any capacity above the exact reservation reported by Vec.
    ledger.reserve(bytes.capacity() - (length + 1))?;
    bytes.resize(length + 1, 0);
    let mut offset = 0;
    while offset < bytes.len() {
        match file.read_at(&mut bytes[offset..], offset as u64) {
            Ok(0) => break,
            Ok(count) => offset += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(io_error(error)),
        }
    }
    after_read();
    if offset != length || identity(&before) != identity(&file.metadata().map_err(io_error)?) {
        return Err(LoadError::Changed);
    }
    let current = root.open_regular(path).map_err(io_error)?;
    if identity(&before) != identity(&current.metadata().map_err(io_error)?) {
        return Err(LoadError::Changed);
    }
    ledger.reserve(length.saturating_add(ARC_HEADER))?;
    let retained = Arc::<[u8]>::from(&bytes[..length]);
    let temporary = bytes.capacity();
    drop(bytes);
    ledger.release(temporary + PATH_SCRATCH);
    Ok(retained)
}
fn copy_digest(digest: &Digest, ledger: &mut Ledger) -> Result<Digest, LoadError> {
    ledger.reserve(64)?;
    let mut text = String::new();
    text.try_reserve_exact(64)
        .map_err(|_| ledger.allocation())?;
    ledger.reserve(text.capacity() - 64)?;
    text.push_str(digest.as_str());
    Digest::try_from(text).map_err(|_| LoadError::Invalid("invalid admitted catalog digest"))
}

/// Reads only canonical record objects. Native executables, archives and SDK
/// files are opened later by the separate build-preparation boundary.
pub fn load(
    catalog_path: &PathBuf,
    locations: &ObjectLocations,
    selected: &HostCatalogSelection,
    compiler: CompilerIdentity<'_>,
    allowance: CatalogAllowance,
) -> Result<Arc<CheckedToolchainCatalog>, LoadError> {
    check_limit("catalog object locations", MAX_OBJECTS, locations.0.len())?;
    relative(catalog_path)?;
    let mut inventory = Ledger {
        used: 0,
        maximum: allowance.inventory.min(MAX_INVENTORY_BYTES),
        resource: "host catalog inventory bytes",
    };
    let mut evidence = Ledger {
        used: 0,
        maximum: allowance.evidence.min(MAX_EVIDENCE_BYTES),
        resource: "host catalog evidence bytes",
    };
    inventory.reserve(
        size_of::<ObjectLocations>()
            + locations
                .0
                .capacity()
                .saturating_mul(size_of::<ObjectLocation>())
            + selected.metadata_bytes()
            + catalog_path.capacity(),
    )?;
    for location in &locations.0 {
        relative(&location.path)?;
        inventory.reserve(
            location
                .digest
                .storage_bytes()
                .saturating_add(location.path.capacity()),
        )?;
    }
    if !locations
        .0
        .windows(2)
        .all(|pair| pair[0].digest < pair[1].digest)
    {
        return Err(LoadError::Invalid(
            "catalog object locations must have distinct ordered digests",
        ));
    }
    // Return Arc storage remains live during the complete shared admission.
    inventory.reserve(ARC_HEADER)?;
    let external = inventory.used;
    inventory.reserve(size_of::<CatalogInput>())?;
    let root = SourceDirectory::open(Path::new("/")).map_err(io_error)?;
    let catalog = read(&root, catalog_path, None, MAX_CATALOG_BYTES, &mut inventory)?;
    let index =
        CatalogObjectIndex::read(&catalog, selected.catalog_digest(), inventory.remaining())?;
    inventory.reserve(index.metadata_bytes())?;
    if index.objects().len() != locations.0.len()
        || !index
            .objects()
            .iter()
            .zip(&locations.0)
            .all(|(object, location)| object.digest == location.digest)
    {
        return Err(LoadError::Invalid(
            "catalog object locations must exactly cover the selected index",
        ));
    }
    inventory.reserve(
        index
            .objects()
            .len()
            .saturating_mul(size_of::<InventoryInput>()),
    )?;
    let mut objects = Vec::new();
    objects
        .try_reserve_exact(index.objects().len())
        .map_err(|_| inventory.allocation())?;
    inventory.reserve(
        (objects.capacity() - index.objects().len()).saturating_mul(size_of::<InventoryInput>()),
    )?;
    for (object, location) in index.objects().iter().zip(&locations.0) {
        let digest = copy_digest(&object.digest, &mut inventory)?;
        let arena = if object.kind == ObjectKind::Evidence {
            &mut evidence
        } else {
            &mut inventory
        };
        let bytes = read(
            &root,
            &location.path,
            Some(object.length),
            arena.maximum,
            arena,
        )?;
        objects.push(InventoryInput {
            digest,
            kind: object.kind,
            bytes,
        });
    }
    let temporary = index.metadata_bytes();
    drop(index);
    inventory.release(temporary);
    let checked = CheckedToolchainCatalog::admit(
        CatalogInput { catalog, objects },
        selected,
        compiler,
        CatalogAllowance {
            inventory: inventory.maximum - external,
            evidence: evidence.maximum,
        },
    )?;
    Ok(Arc::new(checked))
}

#[cfg(test)]
mod tests;
