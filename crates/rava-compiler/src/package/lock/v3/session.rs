//! One captured lock baseline governs configured loading and publication.
use super::{LockDocument, MAXIMUM, METADATA, producer::CheckedLock, validation};
use crate::{
    package::{
        Package, PackageError,
        local::{
            self,
            envelope::{
                CheckedPriorLocalGraph, LocalSelection, restored::RestoredLocalInputs,
                restored::StoredLocalRequest,
            },
            inputs::LocalMetadataBudget,
        },
    },
    standard::StandardContext,
};
use rava_host::source_files::{
    SourceDirectory,
    lock::{self as host, Baseline},
    store::InputStore,
};
use rava_source::{
    Diagnostic, SourceSnapshot, Span, canonical_input::Value, configuration::CheckedConfiguration,
    native::LockedNative,
};
use std::{convert::Infallible, io::Read, mem::size_of, path::Path, sync::Arc};
mod migration;

struct Start {
    baseline: Baseline,
    manifest: Arc<SourceSnapshot>,
    retained: usize,
}
fn early(error: Diagnostic) -> PackageError {
    PackageError {
        diagnostics: vec![error],
        sources: vec![],
    }
}
fn with_source(source: &Arc<SourceSnapshot>, errors: Vec<Diagnostic>) -> PackageError {
    PackageError {
        diagnostics: errors,
        sources: vec![source.clone()],
    }
}
fn with_package(package: &Package, errors: Vec<Diagnostic>) -> PackageError {
    PackageError {
        diagnostics: errors,
        sources: package.sources(),
    }
}
fn invalid(at: Option<Span>, detail: &str) -> Diagnostic {
    super::producer::invalid(at, detail)
}
fn host_error(path: &Path, error: host::Error<Infallible>) -> Diagnostic {
    let failure = match error.failure {
        host::Failure::Changed => host::Failure::Changed,
        host::Failure::Target => host::Failure::Target,
        host::Failure::Limit => host::Failure::Limit,
        host::Failure::Io(e) => host::Failure::Io(e),
        host::Failure::Validation(never) => match never {},
    };
    super::super::host_publication(
        path,
        host::Error {
            failure,
            stage: error.stage,
            published: error.published,
            cleanup: error.cleanup,
        },
    )
}
impl Start {
    fn capture(
        path: &Path,
        configuration: &CheckedConfiguration,
        retained: usize,
    ) -> Result<Self, PackageError> {
        let mut budget =
            local::immutable::admit_configuration_identity(configuration, retained, None)
                .map_err(early)?;
        // Reserve the bounded path/header before the host allocates lock bytes.
        let fixed = 16_384 + size_of::<Baseline>() + size_of::<Self>();
        budget.reserve(fixed, None).map_err(early)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let baseline = Baseline::capture(parent, MAXIMUM.min(budget.remaining()))
            .map_err(|e| early(host_error(path, e)))?;
        budget.release(fixed);
        budget
            .reserve(baseline.metadata_bytes() + size_of::<Self>(), None)
            .map_err(early)?;
        let (manifest, charge) = local::capture_manifest(path, budget.used()).map_err(early)?;
        budget
            .reserve(charge, manifest.span(0..0).ok())
            .map_err(early)?;
        Ok(Self {
            baseline,
            manifest,
            retained: budget.used(),
        })
    }
    fn at(&self) -> Option<Span> {
        self.manifest.span(0..0).ok()
    }
    fn failure(&self, error: Diagnostic) -> PackageError {
        with_source(&self.manifest, vec![error])
    }
    fn compare(&self, package: &Package) -> Result<(), Diagnostic> {
        if self.manifest.text() != package.manifest_source.text() {
            return Err(super::super::conflict(
                Path::new(self.manifest.name()),
                Path::new(self.manifest.name()),
                "recheck original manifest",
                "The manifest changed between lock selection and source capture.",
                self.at(),
            ));
        }
        Ok(())
    }
}

fn configuration_charge(configuration: &CheckedConfiguration) -> usize {
    configuration.metadata_bytes() + 2 * size_of::<usize>()
}

/// All selected Standard bytes are compared through bounded streaming buffers.
fn standard_unchanged(package: &Package, standard: &StandardContext) -> Result<(), Diagnostic> {
    standard_unchanged_with(package, standard, |_| {})
}
fn standard_unchanged_with(
    package: &Package,
    standard: &StandardContext,
    mut after_read: impl FnMut(&Path),
) -> Result<(), Diagnostic> {
    use std::os::unix::fs::MetadataExt;
    let revision = |m: &std::fs::Metadata| {
        (
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
            m.nlink(),
        )
    };
    let selected = package.modules.values().any(|m| {
        matches!(
            m.owner(),
            rava_source::identity::ModuleIdentity::Standard { .. }
        )
    });
    if !selected {
        return Ok(());
    }
    let at = package.manifest_source.span(0..0).ok();
    let requested = standard
        .selected_root()
        .ok_or_else(|| invalid(at, "The selected Standard root is unavailable."))?;
    let root = std::fs::canonicalize(requested)
        .map_err(|_| invalid(at, "The selected Standard root is unavailable."))?;
    let directory = SourceDirectory::open(&root)
        .map_err(|_| invalid(at, "The selected Standard root cannot be reopened."))?;
    let root_before = directory
        .metadata()
        .map_err(|_| invalid(at, "The selected Standard root cannot be inspected."))?;
    let mut compare = |path: &Path, expected: &[u8]| -> Result<(), Diagnostic> {
        let mut file = directory
            .open_regular(path)
            .map_err(|_| invalid(at, "A selected Standard input cannot be reopened."))?;
        let before = file
            .metadata()
            .map_err(|_| invalid(at, "A selected Standard input cannot be inspected."))?;
        let mut buffer = [0; 64 * 1024];
        let mut offset = 0usize;
        loop {
            let count = file
                .read(&mut buffer)
                .map_err(|_| invalid(at, "A selected Standard input cannot be rechecked."))?;
            if count == 0 {
                break;
            }
            let end = offset.saturating_add(count);
            if expected.get(offset..end) != Some(&buffer[..count]) {
                return Err(invalid(
                    at,
                    "The selected Standard input changed before lock settlement.",
                ));
            }
            offset = end;
        }
        if offset != expected.len() {
            return Err(invalid(
                at,
                "The selected Standard input changed before lock settlement.",
            ));
        }
        after_read(path);
        let after = file
            .metadata()
            .map_err(|_| invalid(at, "A selected Standard input cannot be inspected again."))?;
        let selected = directory
            .open_regular(path)
            .and_then(|f| f.metadata())
            .map_err(|_| invalid(at, "A selected Standard input cannot be selected again."))?;
        if revision(&before) != revision(&after) || revision(&before) != revision(&selected) {
            return Err(invalid(
                at,
                "The selected Standard input changed during lock settlement.",
            ));
        }
        Ok(())
    };
    compare(Path::new("catalog.json"), rava_stdlib::CATALOG_BYTES)?;
    for unit in package.modules.values().filter(|m| {
        matches!(
            m.owner(),
            rava_source::identity::ModuleIdentity::Standard { .. }
        )
    }) {
        compare(Path::new(&unit.path), unit.source.text().as_bytes())?;
    }
    let final_root = std::fs::canonicalize(requested).map_err(|_| {
        invalid(
            at,
            "The selected Standard root changed during lock settlement.",
        )
    })?;
    let after = SourceDirectory::open(&final_root)
        .and_then(|d| d.metadata())
        .map_err(|_| invalid(at, "The selected Standard root cannot be selected again."))?;
    if final_root != root || root_before.dev() != after.dev() || root_before.ino() != after.ino() {
        return Err(invalid(
            at,
            "The selected Standard root changed during lock settlement.",
        ));
    }
    Ok(())
}
fn revalidate(
    package: &Package,
    standard: &StandardContext,
    retained: usize,
) -> Result<(), Diagnostic> {
    let graph = package.resolved_sources().expect("configured graph");
    let at = package.manifest_source.span(0..0).ok();
    let mut budget =
        LocalMetadataBudget::from_retained(retained.max(package.metadata_bytes()), at)?;
    budget.reserve(host::PUBLICATION_SCRATCH_BYTES + 64 * 1024 + 2 * 16_384, at)?;
    local::revalidate_with_retained(
        graph.discovery(),
        budget
            .used()
            .saturating_sub(graph.discovery().metadata_bytes()),
    )
    .map_err(|mut errors| errors.remove(0))?;
    standard_unchanged(package, standard)
}

impl Package {
    pub(crate) fn load_configured(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        store: &InputStore,
        retained: usize,
        provider: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
    ) -> Result<Self, PackageError> {
        let start = Start::capture(path, &configuration, retained)?;
        let bytes = start.baseline.bytes().ok_or_else(|| {
            let mut error = invalid(start.at(), "This configured package needs rava.lock. Run rava lock for the selected Configuration.");
            error.code = "E_LOCK_MISSING";
            start.failure(error)
        })?;
        let baseline = start.retained - configuration_charge(&configuration);
        let mut package = Self::capture_configured(path, configuration, standard, baseline)?;
        start
            .compare(&package)
            .map_err(|e| with_package(&package, vec![e]))?;
        // The graph already includes the original lock buffer through Start.
        let checked =
            validation::validate(&package, bytes, store, package.metadata_bytes(), provider)
                .map_err(|e| with_package(&package, e))?;
        if !checked.native().is_empty() {
            package.locked_native = Some((
                rava_source::native::digest_bytes(bytes),
                checked.native().clone(),
            ));
        }
        let active = package
            .metadata_bytes()
            .saturating_add(checked.metadata_bytes());
        revalidate(&package, standard, active).map_err(|e| with_package(&package, vec![e]))?;
        start
            .baseline
            .revalidate()
            .map_err(|e| with_package(&package, vec![host_error(path, e)]))?;
        drop(checked);
        drop(start);
        package.release_resolved_baseline(baseline - retained);
        Ok(package)
    }
}

struct Previous {
    inputs: RestoredLocalInputs,
    graph: Vec<u8>,
}
fn previous(
    start: &Start,
    current: &Arc<CheckedConfiguration>,
    store: &InputStore,
    provider: &mut impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
) -> Result<Option<Previous>, Diagnostic> {
    let Some(bytes) = start.baseline.bytes() else {
        return Ok(None);
    };
    let at = start.at();
    let document = LockDocument::read_admitted(bytes, start.retained).map_err(|e| match e {
        super::GraphShapeError::Input(e) => invalid(at, e.0),
        super::GraphShapeError::Metadata(observed) => crate::package::diagnostics::limit(
            "lock session metadata bytes",
            METADATA as u64,
            observed as u64,
            at,
        ),
    })?;
    let mut budget = LocalMetadataBudget::from_retained(document.metadata_bytes(), at)?;
    let value = document
        .root()
        .field("graph")
        .map_err(|e| invalid(at, e.0))?;
    let graph = validation::wire(value, &mut budget, at)?;
    let key = value
        .field("request_digest")
        .and_then(Value::ascii)
        .map_err(|e| invalid(at, e.0))?;
    let request = StoredLocalRequest::open(store, key, budget.used(), at)?;
    let same = request.configuration_digest() == current.digest();
    let configuration = if same {
        current.clone()
    } else {
        provider(
            request.configuration_digest().as_str(),
            budget.remaining().saturating_sub(request.metadata_bytes()),
        )?
    };
    if !document.matches_configuration(&configuration) {
        return Err(invalid(
            at,
            "The previous lock and request require the same host-approved Configuration.",
        ));
    }
    let graph_charge = graph.capacity() + size_of::<Previous>();
    // Release parser indexes before restoring the old source closure.
    drop(document);
    let baseline = start.retained.saturating_add(graph_charge)
        - if same {
            configuration_charge(current)
        } else {
            0
        };
    let inputs = request
        .restore(store, configuration, baseline, at)
        .map_err(|e| validation::cached_failure(at, e))?;
    let checked = validation::validate_previous(
        inputs.package(),
        bytes,
        store,
        inputs.metadata_bytes(),
        provider,
    )
    .map_err(|mut errors| validation::cached_failure(at, errors.remove(0)))?;
    drop(checked);
    Ok(Some(Previous { inputs, graph }))
}

impl Package {
    #[cfg(test)]
    pub(crate) fn update_configured_lock(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        store: &InputStore,
        retained: usize,
        provider: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
    ) -> Result<Self, PackageError> {
        Self::update_configured_lock_with(
            path,
            configuration,
            standard,
            store,
            retained,
            provider,
            |_| {},
        )
    }
    #[cfg(test)]
    fn update_configured_lock_with(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        store: &InputStore,
        retained: usize,
        provider: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
        before_publish: impl FnOnce(&Package),
    ) -> Result<Self, PackageError> {
        Self::update_configured_selection(
            path,
            configuration,
            standard,
            store,
            retained,
            provider,
            None,
            before_publish,
            &mut |_| Ok(LockedNative::default()),
        )
    }

    /// The lock this package would publish, built in memory for qualification
    /// inputs (Design 65 section 6). No prior lock is read and nothing is
    /// published; the qualification harness alone consumes the result.
    pub(crate) fn qualification_lock(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        retained: usize,
    ) -> Result<(Self, Vec<u8>), PackageError> {
        let start = Start::capture(path, &configuration, retained)?;
        let baseline = start.retained - configuration_charge(&configuration);
        let mut package = Self::capture_configured(path, configuration, standard, baseline)?;
        start
            .compare(&package)
            .map_err(|e| with_package(&package, vec![e]))?;
        let bytes = (|| -> Result<Vec<u8>, Vec<Diagnostic>> {
            let at = package.manifest_source.span(0..0).ok();
            let mut budget = LocalMetadataBudget::from_retained(package.metadata_bytes(), at)
                .map_err(|e| vec![e])?;
            let envelope = LocalSelection::begin(package.configuration().unwrap(), None)
                .and_then(|s| s.finish(package.resolved_sources().unwrap(), budget.remaining()))
                .map_err(|e| vec![e])?;
            budget
                .reserve(envelope.metadata_bytes(), at)
                .map_err(|e| vec![e])?;
            let lock =
                CheckedLock::build_for_qualification(&package, &envelope, budget.remaining())?;
            Ok(lock.bytes().to_vec())
        })()
        .map_err(|e| with_package(&package, e))?;
        drop(start);
        package.release_resolved_baseline(baseline - retained);
        Ok((package, bytes))
    }

    /// Publish the lock; `native` gives the host's selections for a graph
    /// with native code once the package is captured (Design 111).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn update_selected_configured_lock(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        store: &InputStore,
        retained: usize,
        provider: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
        selected_manifest: &SourceSnapshot,
        migrate: bool,
        native: &mut dyn FnMut(&Package) -> Result<LockedNative, Diagnostic>,
    ) -> Result<Self, PackageError> {
        Self::update_configured_selection(
            path,
            configuration,
            standard,
            store,
            retained,
            provider,
            Some((selected_manifest, migrate)),
            |_| {},
            native,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn update_configured_selection(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        store: &InputStore,
        retained: usize,
        mut provider: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
        selection: Option<(&SourceSnapshot, bool)>,
        before_publish: impl FnOnce(&Package),
        native: &mut dyn FnMut(&Package) -> Result<LockedNative, Diagnostic>,
    ) -> Result<Self, PackageError> {
        let start = Start::capture(path, &configuration, retained)?;
        if let Some((selected, _)) = selection
            && selected.text() != start.manifest.text()
        {
            return Err(start.failure(invalid(
                start.at(),
                "The manifest changed after configuration selection. Repeat the lock command.",
            )));
        }
        let migration = if selection.is_some_and(|(_, migrate)| migrate) {
            Some(migration::validate(&start, path, standard)?)
        } else {
            None
        };
        let previous = if migration.is_some() {
            None
        } else {
            previous(&start, &configuration, store, &mut provider).map_err(|e| start.failure(e))?
        };
        let retained_old = previous.as_ref().map_or_else(
            || {
                migration
                    .as_ref()
                    .map_or(start.retained, |legacy| legacy.package.metadata_bytes())
            },
            |p| p.inputs.metadata_bytes(),
        );
        let baseline = retained_old - configuration_charge(&configuration);
        let mut package = Self::capture_configured(path, configuration, standard, baseline)?;
        start
            .compare(&package)
            .map_err(|e| with_package(&package, vec![e]))?;
        let result = (|| -> Result<(rava_source::package_identity::Digest, LockedNative), Vec<Diagnostic>> {
            let at = package.manifest_source.span(0..0).ok();
            let native = native(&package).map_err(|e| vec![e])?;
            let mut budget = LocalMetadataBudget::from_retained(package.metadata_bytes(), at)
                .map_err(|e| vec![e])?;
            let checked_previous = if let Some(previous) = &previous {
                let old = previous.inputs.package();
                let checked = CheckedPriorLocalGraph::admit(
                    old.resolved_sources().unwrap(),
                    old.configuration().unwrap(),
                    &previous.graph,
                    budget.remaining(),
                )
                .map_err(|e| vec![validation::cached_failure(at, e)])?;
                budget
                    .reserve(size_of::<CheckedPriorLocalGraph<'_>>(), at)
                    .map_err(|e| vec![e])?;
                Some(checked)
            } else {
                None
            };
            let envelope =
                LocalSelection::begin(package.configuration().unwrap(), checked_previous.as_ref())
                    .and_then(|s| s.finish(package.resolved_sources().unwrap(), budget.remaining()))
                    .map_err(|e| vec![e])?;
            budget
                .reserve(envelope.metadata_bytes(), at)
                .map_err(|e| vec![e])?;
            let lock = CheckedLock::build_and_retain_with_native(
                &package,
                &envelope,
                store,
                budget.remaining(),
                &native,
            )?;
            budget
                .reserve(lock.metadata_bytes(), at)
                .map_err(|e| vec![e])?;
            revalidate(&package, standard, budget.used()).map_err(|e| vec![e])?;
            if let Some(legacy) = &migration {
                revalidate_legacy(legacy, standard, budget.used()).map_err(|e| vec![e])?;
            }
            before_publish(&package);
            start
                .baseline
                .publish(lock.bytes(), || {
                    revalidate(&package, standard, budget.used())
                        .and_then(|()| {
                            if let Some(legacy) = &migration {
                                revalidate_legacy(legacy, standard, budget.used())
                            } else {
                                Ok(())
                            }
                        })
                        .map_err(|e| {
                            if e.code == "E_LIMIT" {
                                e
                            } else {
                                super::super::conflict(
                                    path,
                                    path,
                                    "recheck package inputs",
                                    &e.message,
                                    at,
                                )
                            }
                        })
                })
                .map_err(|e| vec![super::super::host_publication(path, e)])?;
            Ok((rava_source::native::digest_bytes(lock.bytes()), native))
        })();
        let (digest, native) = result.map_err(|e| with_package(&package, e))?;
        if !native.is_empty() {
            package.locked_native = Some((digest, native));
        }
        drop(previous);
        drop(migration);
        drop(start);
        package.release_resolved_baseline(baseline - retained);
        Ok(package)
    }
}

fn revalidate_legacy(
    legacy: &migration::Legacy,
    standard: &StandardContext,
    retained: usize,
) -> Result<(), Diagnostic> {
    let at = legacy.package.manifest_source.span(0..0).ok();
    let mut budget = LocalMetadataBudget::from_retained(retained, at)?;
    budget.reserve(64 * 1024 + 2 * 16_384, at)?;
    legacy.revalidate(
        budget
            .used()
            .checked_sub(legacy.package.metadata_bytes())
            .expect("retained migration baseline"),
    )?;
    standard_unchanged(&legacy.package, standard)
}

#[cfg(test)]
mod tests;
