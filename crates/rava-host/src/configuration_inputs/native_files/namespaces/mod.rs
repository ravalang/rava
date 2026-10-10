//! Observed namespace membership for an already selected native input set.
use super::*;
use crate::source_files::native::{EntryKind, EntryObservation};
use rava_source::configuration::{
    AliasKind, InventorySearch, MACOS_CACHE_DIRECTORY, MACOS_CACHE_PREFIX, SearchQuery, ToolData,
    ToolDataRole, supported_macos_cache_name,
};
use std::{ffi::OsStr, io};

mod resolve;
mod search;
mod state;
use state::{Store, Work};

const MAX_OBSERVATIONS: usize = 65_536;
const MAX_WORK: usize = 64 * 1024 * 1024;

/// Physical namespace observations; host compatibility and driver validation
/// are separate prerequisites for executing the selected native plan.
#[derive(Debug)]
pub struct ObservedNativeNamespaces<'a> {
    files: ObservedNativeFiles<'a>,
    store: Store,
    metadata_bytes: usize,
    maximum: usize,
}
impl<'a> ObservedNativeNamespaces<'a> {
    pub fn observe(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
    ) -> Result<Self, LoadError> {
        Self::observe_with(plan, remaining_metadata, MAX_WORK)
    }
    fn observe_with(
        plan: &'a BoundNativePlan<'a>,
        remaining_metadata: usize,
        max_work: usize,
    ) -> Result<Self, LoadError> {
        let maximum = remaining_metadata.min(MAX_CONFIGURATION_BYTES);
        let header = size_of::<Self>() - size_of::<ObservedNativeFiles<'a>>();
        check_limit("native namespace observation bytes", maximum, header)?;
        let files = ObservedNativeFiles::observe(plan, maximum - header)?;
        let metadata_bytes = files.metadata_bytes() + header;
        let mut result = Self {
            files,
            store: Store::default(),
            metadata_bytes,
            maximum,
        };
        result.check_namespaces(max_work)?;
        result.files.revalidate_revisions()?;
        Ok(result)
    }
    pub fn plan(&self) -> &BoundNativePlan<'a> {
        self.files.plan()
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn observation_count(&self) -> usize {
        self.store.rows.len()
    }
    pub fn revalidate(&mut self) -> Result<(), LoadError> {
        self.revalidate_with_scratch(self.maximum.saturating_sub(self.metadata_bytes))
    }
    pub fn revalidate_with_scratch(&mut self, remaining: usize) -> Result<(), LoadError> {
        self.recheck(remaining, true)
    }
    pub fn revalidate_revisions_with_scratch(&mut self, remaining: usize) -> Result<(), LoadError> {
        self.recheck(remaining, false)
    }
    fn recheck(&mut self, remaining: usize, contents: bool) -> Result<(), LoadError> {
        let original_maximum = self.maximum;
        let original_files_maximum = self.files.maximum;
        self.maximum = self
            .maximum
            .min(self.metadata_bytes.saturating_add(remaining));
        let result = self.check_namespaces(MAX_WORK).and_then(|()| {
            if contents {
                self.files.revalidate_files()
            } else {
                self.files.revalidate_revisions()
            }
        });
        self.maximum = original_maximum;
        self.files.maximum = original_files_maximum;
        result
    }
    pub fn canonical_locations(
        &self,
        remaining: usize,
    ) -> Result<super::super::native_plan::NativeLocations, LoadError> {
        use super::super::native_plan::{NativeLocation, NativeLocations};
        let mut ledger = Ledger {
            used: 0,
            maximum: remaining.min(MAX_CONFIGURATION_BYTES),
            resource: "native canonical location bytes",
        };
        ledger.reserve(size_of::<NativeLocations>() + PATH_SCRATCH)?;
        let mut rows = vector(self.files.roots.len(), &mut ledger)?;
        for root in &self.files.roots {
            root.revalidate()?;
            let text = root.inventory.as_str();
            ledger.reserve(text.len())?;
            let mut digest = String::new();
            digest
                .try_reserve_exact(text.len())
                .map_err(|_| ledger.allocation())?;
            ledger.reserve(digest.capacity().saturating_sub(text.len()))?;
            digest.push_str(text);
            let inventory = Digest::try_from(digest).expect("observed inventory digest");
            let length = root.canonical.as_os_str().as_bytes().len();
            ledger.reserve(length)?;
            let mut path = std::ffi::OsString::new();
            path.try_reserve_exact(length)
                .map_err(|_| ledger.allocation())?;
            ledger.reserve(path.capacity().saturating_sub(length))?;
            path.push(root.canonical.as_os_str());
            rows.push(NativeLocation {
                inventory,
                root: path.into(),
            });
        }
        Ok(NativeLocations::from_rows(rows))
    }
    pub(in crate::configuration_inputs) fn check_canonical_locations(
        &self,
        locations: &super::super::native_plan::NativeLocations,
    ) -> Result<(), LoadError> {
        if locations.rows().len() != self.files.roots.len() {
            return Err(LoadError::Changed);
        }
        for (root, supplied) in self.files.roots.iter().zip(locations.rows()) {
            if root.inventory != &supplied.inventory || root.canonical != supplied.root {
                return Err(LoadError::Changed);
            }
        }
        Ok(())
    }
    fn check_namespaces(&mut self, max_work: usize) -> Result<(), LoadError> {
        let mut ledger = Ledger {
            used: self.metadata_bytes,
            maximum: self.maximum,
            resource: "native namespace observation bytes",
        };
        ledger.reserve(PATH_SCRATCH)?;
        let mut work = Work {
            used: 0,
            maximum: max_work,
        };
        work.charge(self.store.rows.len() + 1)?;
        self.store.begin();
        for (index, root) in self.files.roots.iter().enumerate() {
            root.revalidate()?;
            let Some(data) = self
                .files
                .plan
                .configuration()
                .catalog()
                .tool_data(root.inventory)
            else {
                continue;
            };
            let mut pass = Pass {
                root,
                index,
                store: &mut self.store,
                ledger: &mut ledger,
                work: &mut work,
            };
            for alias in &data.aliases {
                let resolved = pass.resolve(&alias.path)?;
                let kind = match alias.kind {
                    AliasKind::File => EntryKind::File,
                    AliasKind::Directory => EntryKind::Directory,
                };
                if resolved.kind != Some(kind) || resolved.path != alias.target {
                    return Err(LoadError::Changed);
                }
                pass.release(resolved);
            }
            pass.searches(data)?;
            root.revalidate()?;
        }
        work.charge(self.store.rows.len() + 1)?;
        self.store.finish()?;
        // A returned state supports full revalidation under the same allowance.
        ledger.reserve(READ_BYTES)?;
        ledger.release(READ_BYTES + PATH_SCRATCH);
        self.metadata_bytes = ledger.used;
        self.files.maximum = self.maximum - (self.metadata_bytes - self.files.metadata_bytes);
        Ok(())
    }
}
struct Pass<'p, 'a> {
    root: &'p Root<'a>,
    index: usize,
    store: &'p mut Store,
    ledger: &'p mut Ledger,
    work: &'p mut Work,
}
struct Resolved {
    path: String,
    kind: Option<EntryKind>,
}
impl Pass<'_, '_> {
    fn release(&mut self, resolved: Resolved) {
        self.ledger.release(resolved.path.capacity());
    }
    fn record(&mut self, path: &str, value: state::Value) -> Result<(), LoadError> {
        self.store
            .record(self.index, path, value, self.ledger, self.work)
    }
    fn directory(&mut self, path: &str) -> Result<Directory, LoadError> {
        self.work.charge(path.len() + 1)?;
        let directory = self
            .root
            .directory
            .open_relative(Path::new(path))
            .map_err(io_error)?;
        let metadata = directory.metadata().map_err(io_error)?;
        self.record(
            path,
            state::Value::Directory((metadata.dev(), metadata.ino())),
        )?;
        Ok(directory)
    }
    fn reopened(&mut self, path: &str, directory: &Directory) -> Result<(), LoadError> {
        let current = self.directory(path)?;
        if FileIdentity::new(&current.metadata().map_err(io_error)?)
            != FileIdentity::new(&directory.metadata().map_err(io_error)?)
        {
            return Err(LoadError::Changed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
