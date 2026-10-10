//! One explicit host selection owns configured command and editor inputs.
use super::{Package, PackageError, diagnostics, local, manifest::build::BuildManifest};
use crate::standard::StandardContext;
use local::inputs::LocalMetadataBudget;
use rava_host::{
    configuration_inputs::{
        self, HostSelection, LoadError, LocalBindings, native_plan::NativeLocations,
    },
    source_files::store::{InputStore, ObjectClass, PinnedInput, StoreError, StoreFailure},
};
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    configuration::{
        CatalogAllowance, CheckedConfiguration, CheckedToolchainCatalog, CompilerIdentity,
        ConfigurationSelection, MAX_CONFIGURATION_BYTES, NativeComposition,
    },
    native::LockedNative,
    package_identity::Digest,
};
use std::{mem::size_of, path::Path, sync::Arc};
mod errors;
mod revalidation;
use errors::{host_error, invalid, store_error};

/// The host catalog uses its separate inventory/evidence arenas. This receipt
/// covers selection, bindings and pinned cache state in the shared graph budget.
pub struct HostSession {
    selection: HostSelection,
    bindings: LocalBindings,
    catalog: Arc<CheckedToolchainCatalog>,
    store: InputStore,
    inputs: revalidation::Inputs,
    metadata_bytes: usize,
}

impl HostSession {
    pub fn open(path: &Path, retained: usize) -> Result<Self, Diagnostic> {
        let mut budget = LocalMetadataBudget::from_retained(retained, None)?;
        budget.reserve(size_of::<Self>(), None)?;
        budget.reserve(16_384 + size_of::<std::path::PathBuf>(), None)?;
        let absolute = std::path::absolute(path).map_err(|e| host_error(LoadError::Io(e), None))?;
        if absolute.capacity() > 16_384 {
            return Err(diagnostics::limit(
                "host selection path bytes",
                16_384,
                absolute.capacity() as u64,
                None,
            ));
        }
        budget.release(16_384 - absolute.capacity());
        let selected_input = revalidation::capture(&absolute, 64 * 1024, &mut budget)?;
        let selection =
            HostSelection::load(&absolute, budget.remaining()).map_err(|e| host_error(e, None))?;
        budget.reserve(
            selection
                .metadata_bytes()
                .saturating_sub(size_of::<HostSelection>()),
            None,
        )?;
        let catalog_input = revalidation::capture(
            selection.catalog_file(),
            rava_source::configuration::MAX_CATALOG_BYTES,
            &mut budget,
        )?;
        let bindings_input = revalidation::capture(
            selection.bindings_file(),
            rava_source::configuration::MAX_CATALOG_BYTES,
            &mut budget,
        )?;
        let bindings = selection
            .load_bindings(budget.remaining())
            .map_err(|e| host_error(e, None))?;
        budget.reserve(
            bindings
                .metadata_bytes()
                .saturating_sub(size_of::<LocalBindings>()),
            None,
        )?;
        let catalog = configuration_inputs::load(
            selection.catalog_file(),
            bindings.object_locations(),
            selection.approval(),
            compiler_identity(),
            CatalogAllowance::default(),
        )
        .map_err(|e| host_error(e, None))?;
        bindings
            .validate_catalog(&catalog)
            .map_err(|e| host_error(e, None))?;
        // InputStore admits its own bounded path and publication scratch. Its
        // returned receipt remains live with this session and its package graph.
        budget.reserve(
            InputStore::opening_metadata_bytes(selection.input_store()),
            None,
        )?;
        let store = InputStore::open(selection.input_store()).map_err(|e| store_error(e, None))?;
        budget.release(InputStore::opening_metadata_bytes(selection.input_store()));
        budget.reserve(
            store
                .publication_metadata_bytes()
                .saturating_sub(size_of::<InputStore>()),
            None,
        )?;
        let inputs =
            revalidation::Inputs::new(absolute, selected_input, catalog_input, bindings_input);
        inputs.check(&selection, &mut budget, &mut |_| {})?;
        // The path backing moves into the admitted session. Its temporary
        // PathBuf header now occupies the session's existing inline field.
        budget.release(size_of::<std::path::PathBuf>());
        Ok(Self {
            selection,
            bindings,
            catalog,
            store,
            inputs,
            metadata_bytes: budget.used() - retained,
        })
    }

    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    /// Verify the original host records beside every other retained owner.
    pub fn revalidate(&self, retained: usize) -> Result<(), Diagnostic> {
        let mut budget = LocalMetadataBudget::from_retained(retained, None)?;
        budget.reserve(self.metadata_bytes, None)?;
        self.inputs.check(&self.selection, &mut budget, &mut |_| {})
    }
    pub fn input_store(&self) -> &InputStore {
        &self.store
    }
    pub fn native_locations(&self) -> &NativeLocations {
        self.bindings
            .native_locations(&self.catalog)
            .expect("session admitted the complete catalog bindings")
    }

    /// Restore one exact retained Configuration through this host-approved catalog.
    /// `remaining` already excludes all other live owners, including this session.
    pub fn restore_configuration(
        &self,
        digest: &str,
        remaining: usize,
    ) -> Result<Arc<CheckedConfiguration>, Diagnostic> {
        let maximum = remaining.min(MAX_CONFIGURATION_BYTES);
        let fixed = size_of::<PinnedInput>() + size_of::<Digest>() + 64 + 2 * size_of::<usize>();
        let allowance = maximum.checked_sub(fixed).ok_or_else(|| {
            diagnostics::limit(
                "configuration restoration metadata bytes",
                maximum as u64,
                fixed as u64,
                None,
            )
        })?;
        let expected =
            Digest::parse(digest).map_err(|e| invalid(None, "retained Configuration", e.0))?;
        let input = self
            .store
            .read_bounded(ObjectClass::Object, digest, allowance)
            .map_err(|e| store_error(e, None))?;
        let available = allowance.checked_sub(input.capacity()).ok_or_else(|| {
            diagnostics::limit(
                "configuration restoration metadata bytes",
                maximum as u64,
                (fixed + input.capacity()) as u64,
                None,
            )
        })?;
        let configuration = self
            .catalog
            .select_canonical(input.bytes(), &expected, available)
            .map_err(|e| host_error(e.into(), None))?;
        Ok(Arc::new(configuration))
    }

    /// The returned graph receipt includes this session and `retained`.
    pub fn load_package(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        retained: usize,
    ) -> Result<Package, PackageError> {
        self.load_package_with(path, row, standard, retained, None)
    }

    /// Load a locked graph with native code under the host's composition
    /// tools. The lock's native selections are on the package for the host to
    /// recheck against its current policy (Design 111).
    pub fn load_native_package(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        retained: usize,
        composition: &NativeComposition,
    ) -> Result<Package, PackageError> {
        self.load_package_with(path, row, standard, retained, Some(composition))
    }

    fn load_package_with(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        retained: usize,
        composition: Option<&NativeComposition>,
    ) -> Result<Package, PackageError> {
        let selected = self.select_manifest(path, row, retained, composition)?;
        let mut package = Package::load_configured(
            path,
            selected.configuration,
            standard,
            &self.store,
            selected.retained,
            |digest, remaining| self.restore_configuration(digest, remaining),
        )?;
        if package.manifest_source.text() != selected.source.text() {
            return Err(PackageError {
                diagnostics: vec![selection_changed(&selected.source)],
                sources: vec![selected.source],
            });
        }
        super::native::check_context(&package).map_err(|diagnostic| PackageError {
            diagnostics: vec![diagnostic],
            sources: package.sources(),
        })?;
        package.release_resolved_baseline(selected.source_charge);
        Ok(package)
    }

    /// Resolve a package graph that composes native code with the host's
    /// composition tools, and the lock it would publish (Design 65 section
    /// 6). The lock is returned in memory for qualification inputs; nothing
    /// is written and no prior lock is consulted.
    pub fn native_package(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        retained: usize,
        composition: &NativeComposition,
    ) -> Result<(Package, Vec<u8>), PackageError> {
        let selected = self.select_manifest(path, row, retained, Some(composition))?;
        let (mut package, lock) =
            Package::qualification_lock(path, selected.configuration, standard, selected.retained)?;
        if package.manifest_source.text() != selected.source.text() {
            return Err(PackageError {
                diagnostics: vec![selection_changed(&selected.source)],
                sources: vec![selected.source],
            });
        }
        super::native::check_context(&package).map_err(|diagnostic| PackageError {
            diagnostics: vec![diagnostic],
            sources: package.sources(),
        })?;
        package.release_resolved_baseline(selected.source_charge);
        Ok((package, lock))
    }

    /// Publish a complete v3 lock after validating its captured previous baseline.
    pub fn update_lock(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        migrate: bool,
        retained: usize,
    ) -> Result<Package, PackageError> {
        self.update_lock_with(path, row, standard, migrate, retained, None, &mut |_| {
            Ok(LockedNative::default())
        })
    }

    /// Publish the lock of a graph with native code: the host's composition
    /// tools select the configuration, and `native` gives the admitted
    /// selections once the package is captured (Design 111).
    #[allow(clippy::too_many_arguments)]
    pub fn update_native_lock(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        migrate: bool,
        retained: usize,
        composition: &NativeComposition,
        native: &mut dyn FnMut(&Package) -> Result<LockedNative, Diagnostic>,
    ) -> Result<Package, PackageError> {
        self.update_lock_with(
            path,
            row,
            standard,
            migrate,
            retained,
            Some(composition),
            native,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn update_lock_with(
        &self,
        path: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        migrate: bool,
        retained: usize,
        composition: Option<&NativeComposition>,
        native: &mut dyn FnMut(&Package) -> Result<LockedNative, Diagnostic>,
    ) -> Result<Package, PackageError> {
        let selected = self.select_manifest(path, row, retained, composition)?;
        let mut package = Package::update_selected_configured_lock(
            path,
            selected.configuration,
            standard,
            &self.store,
            selected.retained,
            |digest, remaining| self.restore_configuration(digest, remaining),
            &selected.source,
            migrate,
            native,
        )?;
        package.release_resolved_baseline(selected.source_charge);
        Ok(package)
    }

    fn select_manifest(
        &self,
        path: &Path,
        row: Option<&str>,
        retained: usize,
        composition: Option<&NativeComposition>,
    ) -> Result<Selection, PackageError> {
        let mut budget = LocalMetadataBudget::from_retained(retained, None).map_err(early)?;
        budget
            .reserve(
                self.metadata_bytes + size_of::<Selection>() + size_of::<[&str; 6]>(),
                None,
            )
            .map_err(early)?;
        let (source, source_charge) =
            local::capture_manifest(path, budget.used()).map_err(early)?;
        let at = source.span(0..0).ok();
        let failure = |diagnostic| PackageError {
            diagnostics: vec![diagnostic],
            sources: vec![source.clone()],
        };
        budget.reserve(source_charge, at).map_err(&failure)?;
        let manifest = BuildManifest::parse(&source, budget.used()).map_err(&failure)?;
        budget
            .reserve(manifest.metadata_bytes(), at)
            .map_err(&failure)?;
        let mut features = [""; 6];
        let count = match (manifest.build(), row) {
            (Some(build), Some(name)) => {
                let selected = build
                    .configurations()
                    .iter()
                    .find(|candidate| candidate.name() == name)
                    .ok_or_else(|| {
                        failure(invalid(
                            at,
                            "configuration",
                            "Choose a configuration declared in this manifest's build table.",
                        ))
                    })?;
                if selected.target() != self.selection.target()
                    || selected.profile() != self.selection.profile()
                {
                    return Err(failure(invalid(
                        at,
                        "configuration",
                        "This build row needs a host selection with its declared target and profile.",
                    )));
                }
                for (slot, value) in features.iter_mut().zip(selected.features()) {
                    *slot = value;
                }
                selected.features().len()
            }
            (None, None) => 0,
            (Some(_), None) => {
                return Err(failure(invalid(
                    at,
                    "configuration",
                    "Select this manifest's build row with --configuration NAME.",
                )));
            }
            (None, Some(_)) => {
                return Err(failure(invalid(
                    at,
                    "configuration",
                    "This manifest has no named build rows. Select its host toolchain without --configuration.",
                )));
            }
        };
        budget
            .reserve(2 * size_of::<usize>(), at)
            .map_err(&failure)?;
        let input = ConfigurationSelection {
            root_configuration: row,
            root_features: &features[..count],
            target: self.selection.target(),
            profile: self.selection.profile(),
        };
        let configuration = match composition {
            None => self.catalog.select(input, budget.remaining()),
            Some(composition) => self
                .catalog
                .select_native(input, composition, budget.remaining()),
        }
        .map_err(|e| failure(host_error(e.into(), at)))?;
        manifest
            .select(&configuration, local::LocalRole::Application)
            .map_err(failure)?;
        // Parsed manifest and borrowed selection frames drop here. Package capture
        // admits the Configuration allocation once, alongside the original source.
        Ok(Selection {
            configuration: Arc::new(configuration),
            source,
            source_charge: source_charge + size_of::<Selection>(),
            retained: retained + self.metadata_bytes + source_charge + size_of::<Selection>(),
        })
    }
}
struct Selection {
    configuration: Arc<CheckedConfiguration>,
    source: Arc<SourceSnapshot>,
    source_charge: usize,
    retained: usize,
}
fn early(diagnostic: Diagnostic) -> PackageError {
    PackageError {
        diagnostics: vec![diagnostic],
        sources: vec![],
    }
}
fn selection_changed(source: &SourceSnapshot) -> Diagnostic {
    invalid(
        source.span(0..0).ok(),
        "configuration",
        "The manifest changed after configuration selection. Repeat the command with the current manifest.",
    )
}
fn compiler_identity() -> CompilerIdentity<'static> {
    CompilerIdentity {
        release_version: rava_stdlib::TOOLCHAIN_VERSION,
        language_profile: rava_stdlib::LANGUAGE_PROFILE,
        compiler: rava_stdlib::COMPILER_DIGEST,
        core_catalog: rava_stdlib::CORE_CATALOG_DIGEST,
        private_bridge: rava_stdlib::BRIDGE_DIGEST,
        standard_bundle: rava_stdlib::BUNDLE_DIGEST,
    }
}

#[cfg(test)]
pub(crate) mod tests;
