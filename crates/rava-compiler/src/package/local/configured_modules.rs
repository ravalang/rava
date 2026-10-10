//! Selected original modules retain their complete configured capture.
use super::{
    configured_capture::ConfiguredLocalCapture,
    graph::{LocalIdentityContext, LocalIdentityGraph},
    identity::{invalid, vector},
    imports::{CheckedImport, ImportSources, check_imports},
    inputs::{LocalDiscovery, LocalMetadataBudget},
    materialized::{
        self, CapturedStandard, MaterializedModule, PhysicalModuleSource, PhysicalSourceId,
    },
};
use crate::{package::PackageError, standard::StandardContext};
#[cfg(test)]
use rava_source::package_identity::CheckedContentSelection;
use rava_source::{
    Diagnostic, Span,
    configuration::CheckedConfiguration,
    package_identity::{CheckedInstanceGraph, CompleteContentGraph, InputError, ModuleOwner},
};
use std::{mem::size_of, sync::Arc};

#[derive(Debug)]
pub(crate) struct ConfiguredModuleSet {
    pub(super) configuration: Arc<CheckedConfiguration>,
    pub(super) discovery: Arc<LocalDiscovery>,
    pub(super) _context: LocalIdentityContext,
    pub(super) _normalized: LocalIdentityGraph,
    pub(super) instances: CheckedInstanceGraph,
    pub(super) content: CompleteContentGraph,
    pub(super) physical: Vec<PhysicalModuleSource>,
    pub(super) physical_index: Vec<usize>,
    pub(super) modules: Vec<MaterializedModule>,
    pub(super) imports: Vec<CheckedImport>,
    pub(super) metadata_bytes: usize,
}
impl ConfiguredLocalCapture {
    pub(crate) fn materialize_selected(
        self,
        standard: &StandardContext,
        retained_standard: CapturedStandard<'_>,
        additional_retained: usize,
    ) -> Result<ConfiguredModuleSet, PackageError> {
        // A configured package is checked under the language its root manifest
        // selects, as an ordinary package is (Design 116).
        let profiled = standard
            .clone()
            .with_profile(self.discovery.nodes()[0].manifest().language());
        let standard = &profiled;
        // Keep the complete originals available for error projection while the
        // owned identity buffers move through shared admission.
        let discovery = self.discovery.clone();
        materialize(self, standard, retained_standard, additional_retained).map_err(|diagnostic| {
            let original = |span: Span| {
                discovery
                    .nodes()
                    .iter()
                    .find_map(|node| {
                        std::iter::once(node.manifest_source())
                            .chain(node.files().iter().map(|file| file.source()))
                            .chain(node.native().iter().filter_map(|file| file.source()))
                            .find(|source| {
                                span.file() == source.file() && span.revision() == source.revision()
                            })
                            .map(|source| Arc::new(source.clone()))
                    })
                    .or_else(|| match retained_standard {
                        CapturedStandard::Inputs(inputs) => inputs
                            .iter()
                            .find(|row| {
                                row.source.file() == span.file()
                                    && row.source.revision() == span.revision()
                            })
                            .map(|row| row.source.clone()),
                        CapturedStandard::Graph(graph) => graph
                            .sources()
                            .iter()
                            .find(|row| {
                                row.snapshot().file() == span.file()
                                    && row.snapshot().revision() == span.revision()
                            })
                            .map(|row| row.snapshot().clone()),
                        CapturedStandard::Live => None,
                    })
            };
            let mut sources = Vec::<Arc<rava_source::SourceSnapshot>>::new();
            for label in &diagnostic.labels {
                if sources.iter().all(|source| {
                    source.file() != label.span.file() || source.revision() != label.span.revision()
                }) && let Some(source) = original(label.span)
                {
                    sources.push(source);
                }
            }
            if sources.is_empty() {
                sources.extend(
                    discovery
                        .nodes()
                        .first()
                        .map(|node| Arc::new(node.manifest_source().clone())),
                );
            }
            PackageError {
                diagnostics: vec![diagnostic],
                sources,
            }
        })
    }
}
fn shared(error: InputError, at: Option<Span>) -> Diagnostic {
    if error.is_limit() {
        super::diagnostics::limit(
            "configured module metadata bytes",
            crate::package::external::MAX_METADATA_BYTES,
            crate::package::external::MAX_METADATA_BYTES + 1,
            at,
        )
    } else {
        invalid(error.0, at)
    }
}
fn materialize(
    capture: ConfiguredLocalCapture,
    standard: &StandardContext,
    retained_standard: CapturedStandard<'_>,
    additional_retained: usize,
) -> Result<ConfiguredModuleSet, Diagnostic> {
    let ConfiguredLocalCapture {
        configuration,
        discovery,
        context,
        mut identities,
    } = capture;
    let at = discovery
        .nodes()
        .first()
        .and_then(|node| node.manifest_source().span(0..0).ok());
    materialized::validate_capture(&discovery, &identities, at)?;
    let mut budget = LocalMetadataBudget::from_retained(
        identities
            .metadata_bytes()
            .saturating_add(additional_retained),
        at,
    )?;
    budget.reserve(size_of::<ConfiguredModuleSet>(), at)?;
    let instances = materialized::transfer_instances(&mut identities, &mut budget, at, |error| {
        shared(error, at)
    })?;
    let contents = materialized::transfer_contents(&mut identities, &mut budget, at)?;
    let content = CompleteContentGraph::admit_with_metadata_limit(
        &instances,
        contents,
        budget
            .remaining()
            .saturating_add(instances.metadata_bytes()),
    )
    .map_err(|error| shared(error, at))?;
    budget.reserve(content.metadata_bytes(), at)?;
    let selection = content
        .select(&configuration, budget.remaining())
        .map_err(|error| shared(error, at))?;
    let selection_bytes = selection.metadata_bytes();
    budget.reserve(selection_bytes, at)?;
    let physical_count = identities.nodes.iter().map(|node| {
        selection.sources().filter(|row| matches!(&row.module().owner, ModuleOwner::Local { instance } if instance == &node.instance_digest)).count()
    }).sum::<usize>();
    let mut physical = vector(
        physical_count + crate::standard::MAX_MODULES,
        &mut budget,
        at,
    )?;
    let mut modules = vector(
        instances.modules().len() + crate::standard::MAX_MODULES,
        &mut budget,
        at,
    )?;
    for (normalized, captured) in identities.nodes.iter().zip(discovery.nodes()) {
        for row in selection.sources().filter(|row| matches!(&row.module().owner, ModuleOwner::Local { instance } if instance == &normalized.instance_digest)) {
            let file = captured.files().iter().find(|file| file.path().as_str() == row.path()).ok_or_else(|| invalid("The selected module needs its exact captured original path.", at))?;
            materialized::append_original(normalized, captured, file, &row.module().domain, row, &mut physical, &mut modules, &mut budget, at)?;
        }
    }
    materialized::append_standard(
        &identities.standard_requirements,
        standard,
        retained_standard,
        &mut physical,
        &mut modules,
        &mut budget,
        at,
    )?;
    modules.sort_unstable_by(|a, b| a.owner.cmp(&b.owner));
    let mut physical_index = vector(physical.len(), &mut budget, at)?;
    physical_index.extend(0..physical.len());
    physical_index.sort_unstable_by_key(|&i| PhysicalSourceId::of(physical[i].snapshot()));
    if physical_index.windows(2).any(|pair| {
        PhysicalSourceId::of(physical[pair[0]].snapshot())
            == PhysicalSourceId::of(physical[pair[1]].snapshot())
    }) {
        return Err(invalid(
            "Every selected physical source needs its own original snapshot identity.",
            at,
        ));
    }
    drop(selection);
    budget.release(selection_bytes);
    let mut result = ConfiguredModuleSet {
        configuration,
        discovery,
        _context: context,
        _normalized: identities,
        instances,
        content,
        physical,
        physical_index,
        modules,
        imports: Vec::new(),
        metadata_bytes: budget.used(),
    };
    result.imports = check_imports(&result, &mut budget)?;
    // The consumed capture wrapper has transferred its fields into this set.
    budget.release(size_of::<ConfiguredLocalCapture>());
    result.metadata_bytes = budget.used();
    Ok(result)
}
impl ConfiguredModuleSet {
    pub(crate) fn normalized(&self) -> &LocalIdentityGraph {
        &self._normalized
    }
    #[cfg(test)]
    pub(crate) fn configuration(&self) -> &Arc<CheckedConfiguration> {
        &self.configuration
    }
    pub(crate) fn discovery(&self) -> &Arc<LocalDiscovery> {
        &self.discovery
    }
    /// The language the root manifest selects, under which every module of
    /// the package is checked, as for an ordinary package (Design 116).
    pub(crate) fn language(&self) -> rava_core::LanguageProfile {
        self.discovery.nodes()[0].manifest().language()
    }
    pub(crate) fn instances(&self) -> &CheckedInstanceGraph {
        &self.instances
    }
    pub(crate) fn content(&self) -> &CompleteContentGraph {
        &self.content
    }
    pub(crate) fn sources(&self) -> &[PhysicalModuleSource] {
        &self.physical
    }
    #[cfg(test)]
    pub(crate) fn imports(&self) -> &[CheckedImport] {
        &self.imports
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn selection(
        &self,
        remaining_metadata: usize,
    ) -> Result<CheckedContentSelection<'_>, InputError> {
        self.content.select(&self.configuration, remaining_metadata)
    }
}
impl ImportSources for ConfiguredModuleSet {
    fn discovery(&self) -> &LocalDiscovery {
        &self.discovery
    }
    fn sources(&self) -> &[PhysicalModuleSource] {
        &self.physical
    }
    fn modules(&self) -> &[MaterializedModule] {
        &self.modules
    }
}
