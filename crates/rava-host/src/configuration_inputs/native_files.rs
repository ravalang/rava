//! Physical regular-file observations for the selected native invocation.
//! Alias, namespace, host and driver checks join these observations before use.
use super::native_plan::{BoundNativePlan, absolute};
use super::{Ledger, LoadError, MAX_PATH, PATH_SCRATCH, check_limit, io_error};
use crate::hashing::Sha256;
use crate::source_files::native::Directory;
use rava_source::{
    configuration::{
        CheckedToolchainCatalog, InventoryFile, MAX_CONFIGURATION_BYTES, MAX_FILES, MAX_OBJECTS,
    },
    package_identity::Digest,
};
use std::{
    cmp::Ordering,
    fs::{self, Metadata},
    mem::size_of,
    os::unix::{
        ffi::OsStrExt,
        fs::{FileExt, MetadataExt},
    },
    path::{Path, PathBuf},
};

mod namespaces;
mod verified;
pub use namespaces::ObservedNativeNamespaces;
pub use verified::VerifiedCache;
use verified::{
    CACHE_HEADER_BYTES, SealedCaches, SharedCache, VerifiedFile, VerifiedRecord, header_uuid,
    same_shared_cache,
};

const READ_BYTES: usize = 64 * 1024;
const MAX_HASH_BYTES: u64 = 16 * 1024 * 1024 * 1024;
type RootIdentity = (u64, u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FileIdentity {
    device: u64,
    inode: u64,
    length: u64,
    mode: u32,
    links: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
impl FileIdentity {
    fn new(meta: &Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            length: meta.len(),
            mode: meta.mode(),
            links: meta.nlink(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

#[derive(Debug)]
struct Root<'a> {
    inventory: &'a Digest,
    selected: &'a Path,
    canonical: PathBuf,
    directory: Directory,
    identity: RootIdentity,
}
impl Root<'_> {
    fn revalidate(&self) -> Result<(), LoadError> {
        let selected = fs::metadata(self.selected).map_err(io_error)?;
        let canonical = Directory::open_absolute(&self.canonical).map_err(io_error)?;
        let metadata = canonical.metadata().map_err(io_error)?;
        if !selected.is_dir()
            || (selected.dev(), selected.ino()) != self.identity
            || (metadata.dev(), metadata.ino()) != self.identity
        {
            return Err(LoadError::Changed);
        }
        Ok(())
    }
}
#[derive(Debug)]
struct FileObservation<'a> {
    root: usize,
    expected: &'a InventoryFile,
    identity: Option<FileIdentity>,
}

/// This file-only state still needs namespace, host and driver-plan validation.
#[derive(Debug)]
pub struct ObservedNativeFiles<'a> {
    plan: &'a BoundNativePlan<'a>,
    roots: Vec<Root<'a>>,
    files: Vec<FileObservation<'a>>,
    metadata_bytes: usize,
    maximum: usize,
}
impl<'a> ObservedNativeFiles<'a> {
    /// Observe the plan's native files, reusing this user's verified records
    /// for files whose identity is unchanged.
    pub fn observe(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        Self::observe_verified(
            plan,
            remaining_metadata,
            MAX_HASH_BYTES,
            &mut |_| {},
            user_cache().as_ref(),
            Some(&SealedCaches::host()),
        )
    }
    /// Observe without verified records: every file is hashed.
    #[cfg(test)]
    fn observe_with(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
        maximum_hash: u64,
        after_read: &mut impl FnMut(usize),
    ) -> Result<Self, LoadError> {
        Self::observe_verified(
            plan,
            remaining_metadata,
            maximum_hash,
            after_read,
            None,
            None,
        )
    }
    fn observe_verified(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
        maximum_hash: u64,
        after_read: &mut impl FnMut(usize),
        cache: Option<&VerifiedCache>,
        sealed: Option<&SealedCaches>,
    ) -> Result<Self, LoadError> {
        let maximum = remaining_metadata.min(MAX_CONFIGURATION_BYTES);
        let mut ledger = Ledger {
            used: 0,
            maximum,
            resource: "native file observation bytes",
        };
        ledger.reserve(size_of::<Self>())?;
        let catalog = plan.configuration().catalog();
        let selected = selected(plan, &mut ledger)?;
        let mut roots = vector(selected.len(), &mut ledger)?;
        for inventory in &selected {
            let rows = plan.locations().rows();
            let index = rows
                .binary_search_by(|row| row.inventory.cmp(inventory))
                .map_err(|_| LoadError::InputsMissing)?;
            let path = rows[index].root.as_path();
            // std canonicalization is bounded by the platform path API. Keep
            // its result allowance and the subsequent literal-walk scratch live.
            ledger.reserve(MAX_PATH + PATH_SCRATCH)?;
            let canonical = fs::canonicalize(path).map_err(io_error)?;
            absolute(&canonical, true)?;
            if canonical.capacity() > MAX_PATH {
                ledger.reserve(canonical.capacity() - MAX_PATH)?;
            } else {
                ledger.release(MAX_PATH - canonical.capacity());
            }
            let directory = Directory::open_absolute(&canonical).map_err(io_error)?;
            let metadata = directory.metadata().map_err(io_error)?;
            let root = Root {
                inventory,
                selected: path,
                canonical,
                directory,
                identity: (metadata.dev(), metadata.ino()),
            };
            root.revalidate()?;
            roots.push(root);
            ledger.release(PATH_SCRATCH);
        }
        let selected_capacity = selected.capacity() * size_of::<&Digest>();
        drop(selected);
        ledger.release(selected_capacity);
        let count = roots.iter().try_fold(0usize, |count, root| {
            let next = count.saturating_add(inventory_files(catalog, root.inventory).len());
            check_limit("native observed file count", MAX_FILES, next)?;
            Ok::<_, LoadError>(next)
        })?;
        let mut files = vector(count, &mut ledger)?;
        for (index, root) in roots.iter().enumerate() {
            for expected in inventory_files(catalog, root.inventory) {
                files.push(FileObservation {
                    root: index,
                    expected,
                    identity: None,
                });
            }
        }
        files.sort_unstable_by(|left, right| file_order(&roots, left, right));
        for pair in files.windows(2) {
            if file_order(&roots, &pair[0], &pair[1]) == Ordering::Equal
                && !same_requirement(pair[0].expected, pair[1].expected)
            {
                return Err(LoadError::Invalid(
                    "one physical native input has conflicting inventories",
                ));
            }
        }
        files.dedup_by(|right, left| file_order(&roots, left, right) == Ordering::Equal);
        let mut result = Self {
            plan,
            roots,
            files,
            metadata_bytes: ledger.used,
            maximum,
        };
        result.check_files(maximum_hash, after_read, cache, sealed)?;
        Ok(result)
    }
    pub fn plan(&self) -> &BoundNativePlan<'a> {
        self.plan
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn inventory_count(&self) -> usize {
        self.roots.len()
    }
    pub fn unique_file_count(&self) -> usize {
        self.files.len()
    }

    /// Reopen paths and compare every retained identity. The bytes were hashed
    /// when observed, and any write changes a file's change time, so a second
    /// hash adds nothing.
    pub fn revalidate_files(&mut self) -> Result<(), LoadError> {
        self.revalidate_revisions()
    }
    fn revalidate_revisions(&self) -> Result<(), LoadError> {
        let mut ledger = Ledger {
            used: self.metadata_bytes,
            maximum: self.maximum,
            resource: "native file observation bytes",
        };
        ledger.reserve(PATH_SCRATCH)?;
        for root in &self.roots {
            root.revalidate()?;
        }
        for row in &self.files {
            let file = self.roots[row.root]
                .directory
                .open_regular(Path::new(&row.expected.path))
                .map_err(io_error)?;
            if Some(FileIdentity::new(&file.metadata().map_err(io_error)?)) != row.identity {
                return Err(LoadError::Changed);
            }
        }
        for root in &self.roots {
            root.revalidate()?;
        }
        Ok(())
    }
    fn check_files(
        &mut self,
        maximum_hash: u64,
        after_read: &mut impl FnMut(usize),
        cache: Option<&VerifiedCache>,
        sealed: Option<&SealedCaches>,
    ) -> Result<(), LoadError> {
        let mut ledger = Ledger {
            used: self.metadata_bytes,
            maximum: self.maximum,
            resource: "native file observation bytes",
        };
        ledger.reserve(READ_BYTES + PATH_SCRATCH)?;
        for root in &self.roots {
            root.revalidate()?;
        }
        let records: Vec<Option<VerifiedRecord>> = self
            .roots
            .iter()
            .map(|root| cache.and_then(|cache| cache.load(root.inventory, &root.canonical)))
            .collect();
        let mut verified: Vec<Vec<VerifiedFile>> = self.roots.iter().map(|_| Vec::new()).collect();
        let mut buffer = [0u8; READ_BYTES];
        let mut hashed = 0u64;
        for (index, row) in self.files.iter_mut().enumerate() {
            let root = &self.roots[row.root];
            let file = root
                .directory
                .open_regular(Path::new(&row.expected.path))
                .map_err(io_error)?;
            let before = file.metadata().map_err(io_error)?;
            let identity = FileIdentity::new(&before);
            if before.len() != row.expected.length
                || (before.mode() & 0o111 != 0) != row.expected.executable
                || row.identity.is_some_and(|old| old != identity)
            {
                return Err(LoadError::Changed);
            }
            let sealed_cache =
                sealed.filter(|sealed| sealed.holds(&root.canonical, &row.expected.path, &before));
            let previous = records[row.root]
                .as_ref()
                .and_then(|record| record.file(&row.expected.path))
                .filter(|file| file.digest == row.expected.digest.as_str());
            let mut header = [0u8; CACHE_HEADER_BYTES];
            // An unchanged identity keeps the earlier verification; a sealed
            // shared cache file also keeps it under its recorded UUID and OS build.
            let kept = match previous {
                Some(previous) if previous.identity() == identity => {
                    Some(previous.shared_cache.clone())
                }
                Some(previous)
                    if sealed_cache.is_some_and(|sealed| {
                        read_header(&file, &mut header)
                            && same_shared_cache(
                                previous,
                                before.len(),
                                &header,
                                sealed.os_build.as_deref(),
                            )
                    }) =>
                {
                    Some(previous.shared_cache.clone())
                }
                _ => None,
            };
            let shared_cache = match kept {
                Some(shared_cache) => shared_cache,
                None => {
                    hashed = hashed.checked_add(row.expected.length).ok_or_else(|| {
                        super::limit("native hash work bytes", maximum_hash as usize, usize::MAX)
                    })?;
                    if hashed > maximum_hash {
                        return Err(super::limit(
                            "native hash work bytes",
                            maximum_hash as usize,
                            hashed as usize,
                        ));
                    }
                    let mut hasher = Sha256::new();
                    let mut offset = 0u64;
                    loop {
                        let count = file.read_at(&mut buffer, offset).map_err(io_error)?;
                        if count == 0 {
                            break;
                        }
                        if let Some(missing) = CACHE_HEADER_BYTES.checked_sub(offset as usize) {
                            let start = offset as usize;
                            let copied = missing.min(count);
                            header[start..start + copied].copy_from_slice(&buffer[..copied]);
                        }
                        offset = offset.checked_add(count as u64).ok_or(LoadError::Changed)?;
                        if offset > before.len() {
                            return Err(LoadError::Changed);
                        }
                        hasher.update(&buffer[..count]);
                    }
                    after_read(index);
                    if offset != before.len()
                        || !digest_matches(&hasher.finish(), &row.expected.digest)
                        || FileIdentity::new(&file.metadata().map_err(io_error)?) != identity
                    {
                        return Err(LoadError::Changed);
                    }
                    sealed_cache.and_then(|sealed| {
                        Some(SharedCache {
                            uuid: header_uuid(&header)?,
                            os_build: sealed.os_build.clone()?,
                        })
                    })
                }
            };
            let reopened = root
                .directory
                .open_regular(Path::new(&row.expected.path))
                .map_err(io_error)?;
            if FileIdentity::new(&reopened.metadata().map_err(io_error)?) != identity {
                return Err(LoadError::Changed);
            }
            row.identity = Some(identity);
            verified[row.root].push(VerifiedFile::new(
                &row.expected.path,
                &row.expected.digest,
                identity,
                shared_cache,
            ));
        }
        for root in &self.roots {
            root.revalidate()?;
        }
        if let Some(cache) = cache {
            for ((root, previous), files) in self.roots.iter().zip(&records).zip(verified) {
                if let Some(record) = VerifiedRecord::new(root.inventory, &root.canonical, files)
                    && previous.as_ref() != Some(&record)
                {
                    cache.store(&record);
                }
            }
        }
        Ok(())
    }
}

/// This user's verified records; unit tests opt in explicitly.
fn user_cache() -> Option<VerifiedCache> {
    if cfg!(test) {
        None
    } else {
        VerifiedCache::user()
    }
}

/// Fill `header` from the start of `file`; false when the file is shorter.
fn read_header(file: &fs::File, header: &mut [u8; CACHE_HEADER_BYTES]) -> bool {
    let mut filled = 0;
    while filled < header.len() {
        match file.read_at(&mut header[filled..], filled as u64) {
            Ok(0) | Err(_) => return false,
            Ok(count) => filled += count,
        }
    }
    true
}

fn selected<'a>(
    plan: &'a BoundNativePlan<'a>,
    ledger: &mut Ledger,
) -> Result<Vec<&'a Digest>, LoadError> {
    let configuration = plan.configuration();
    let catalog = configuration.catalog();
    let chain = &configuration.record().toolchain;
    let cc = chain
        .native_tools
        .iter()
        .find(|tool| tool.key == "cc")
        .expect("admitted native invocation selects cc");
    let tool = catalog
        .native_tool(&cc.digest)
        .expect("admitted native tool");
    let target = catalog
        .target_image(&chain.target_image)
        .expect("admitted target image");
    let count = 3usize
        .saturating_add(tool.data.len())
        .saturating_add(target.prerequisites.len());
    check_limit(
        "native selected inventory references",
        2 * MAX_OBJECTS + 3,
        count,
    )?;
    let mut result = vector(count, ledger)?;
    result.extend([&chain.runtime, &cc.digest, &target.sysroot]);
    result.extend(tool.data.iter().map(|data| &data.inventory));
    result.extend(target.prerequisites.iter().map(|data| &data.inventory));
    result.sort_unstable();
    result.dedup();
    check_limit("native selected inventory count", MAX_OBJECTS, result.len())?;
    Ok(result)
}
fn inventory_files<'a>(
    catalog: &'a CheckedToolchainCatalog,
    digest: &Digest,
) -> &'a [InventoryFile] {
    if let Some(record) = catalog.artifact(digest) {
        &record.files
    } else if let Some(record) = catalog.native_tool(digest) {
        &record.files
    } else {
        &catalog
            .tool_data(digest)
            .expect("admitted physical inventory")
            .files
    }
}
fn vector<T>(count: usize, ledger: &mut Ledger) -> Result<Vec<T>, LoadError> {
    ledger.reserve(count.saturating_mul(size_of::<T>()))?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| ledger.allocation())?;
    ledger.reserve(
        values
            .capacity()
            .saturating_sub(count)
            .saturating_mul(size_of::<T>()),
    )?;
    Ok(values)
}
fn physical_path<'a>(root: &'a Path, path: &'a str) -> impl Iterator<Item = u8> + 'a {
    let separator: &[u8] = if root == Path::new("/") { b"" } else { b"/" };
    root.as_os_str()
        .as_bytes()
        .iter()
        .chain(separator)
        .copied()
        .chain(path.bytes())
}
fn file_order(
    roots: &[Root<'_>],
    left: &FileObservation<'_>,
    right: &FileObservation<'_>,
) -> Ordering {
    physical_path(&roots[left.root].canonical, &left.expected.path).cmp(physical_path(
        &roots[right.root].canonical,
        &right.expected.path,
    ))
}
fn same_requirement(left: &InventoryFile, right: &InventoryFile) -> bool {
    left.length == right.length
        && left.digest == right.digest
        && left.executable == right.executable
}
fn digest_matches(bytes: &[u8], expected: &Digest) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let text = expected.as_str().as_bytes();
    bytes.iter().enumerate().all(|(i, byte)| {
        text[2 * i] == HEX[(byte >> 4) as usize] && text[2 * i + 1] == HEX[(byte & 15) as usize]
    })
}

#[cfg(test)]
pub(super) mod tests;
