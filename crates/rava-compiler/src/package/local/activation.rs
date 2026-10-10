//! Successful complete checking precedes the move into an executable package.
use super::{
    all_rows::{
        check::check_all_rows,
        originals::{ParsedOriginals, RowPlans},
        schedule::RowSchedule,
        standard::{ParsedStandard, StandardPlan},
    },
    configured_modules::ConfiguredModuleSet,
    graph::LocalIdentityContext,
    identity::{copy_string, vector},
    inputs::LocalMetadataBudget,
    linked_symbols::copy_owner,
    materialized::{CheckedSourceGraph, PhysicalModuleSource, PhysicalSourceId},
};
use crate::{
    package::{Package, PackageError},
    standard::StandardContext,
};
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    configuration::CheckedConfiguration,
    identity::ModuleIdentity,
    package_identity::{CheckedContentGraph, CompleteContentGraph, InstanceContent},
};
use std::{mem::size_of, sync::Arc};

/// Complete preimages retained by a materialized source graph.
#[derive(Debug)]
pub struct SourceContent(pub(super) Content);
#[derive(Debug)]
#[allow(clippy::large_enum_variant)] // Inline alternatives retain their admitted owner layout.
pub(super) enum Content {
    Ordinary(CheckedContentGraph),
    Configured {
        complete: CompleteContentGraph,
        configuration: Arc<CheckedConfiguration>,
        _context: LocalIdentityContext,
        admission: CommonAdmission,
    },
}
#[derive(Debug)]
pub(super) struct CommonAdmission {
    contracts: Vec<AdmittedModule>,
    checked_rows: usize,
    metadata_bytes: usize,
    pub(super) preview: bool,
}
#[derive(Debug)]
pub(crate) struct AdmittedModule {
    owner: ModuleIdentity,
    canonical: Vec<u8>,
    _digest: String,
}
impl AdmittedModule {
    pub(crate) fn owner(&self) -> &ModuleIdentity {
        &self.owner
    }
    pub(crate) fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }
    #[cfg(test)]
    pub(crate) fn digest(&self) -> &str {
        &self._digest
    }
}
impl SourceContent {
    pub(crate) fn is_preview(&self) -> bool {
        matches!(&self.0, Content::Configured { admission, .. } if admission.preview)
    }
    fn mark_preview(&mut self) {
        if let Content::Configured { admission, .. } = &mut self.0 {
            admission.preview = true;
        }
    }
    pub fn contents(&self) -> &[InstanceContent] {
        match &self.0 {
            Content::Ordinary(content) => content.contents(),
            Content::Configured { complete, .. } => complete.contents(),
        }
    }
    pub(super) fn configuration(&self) -> Option<&Arc<CheckedConfiguration>> {
        match &self.0 {
            Content::Ordinary(_) => None,
            Content::Configured { configuration, .. } => Some(configuration),
        }
    }
    pub(crate) fn contracts(&self) -> Option<&[AdmittedModule]> {
        match &self.0 {
            Content::Ordinary(_) => None,
            Content::Configured { admission, .. } => Some(&admission.contracts),
        }
    }
    pub(crate) fn checked_row_count(&self) -> Option<usize> {
        match &self.0 {
            Content::Ordinary(_) => None,
            Content::Configured { admission, .. } => Some(admission.checked_rows),
        }
    }
}
impl CheckedSourceGraph {
    pub(crate) fn mark_preview(&mut self) {
        self.content.mark_preview();
    }
}

/// Borrowed selected-source authority shared by preparation and activated graphs.
pub(crate) struct SelectedGraph<'a> {
    pub(crate) content: &'a CompleteContentGraph,
    pub(crate) configuration: &'a CheckedConfiguration,
    pub(crate) sources: &'a [PhysicalModuleSource],
    pub(crate) physical_index: &'a [usize],
    pub(crate) metadata_bytes: usize,
    pub(crate) at: Span,
}
impl SelectedGraph<'_> {
    pub(crate) fn representative(&self, id: PhysicalSourceId) -> Option<&PhysicalModuleSource> {
        let source = |id| {
            self.physical_index
                .binary_search_by_key(&id, |&index| {
                    PhysicalSourceId::of(self.sources[index].snapshot())
                })
                .ok()
                .map(|index| &self.sources[self.physical_index[index]])
        };
        source(source(id)?.representative())
    }
}
impl ConfiguredModuleSet {
    #[cfg(test)]
    pub(crate) fn selected_graph(&self) -> SelectedGraph<'_> {
        SelectedGraph {
            content: self.content(),
            configuration: self.configuration(),
            sources: self.sources(),
            physical_index: &self.physical_index,
            metadata_bytes: self.metadata_bytes(),
            at: self.discovery().nodes()[0]
                .manifest_source()
                .span(0..0)
                .expect("manifest start"),
        }
    }
    pub(crate) fn into_checked_package(
        self,
        standard: &StandardContext,
    ) -> Result<Package, PackageError> {
        // The root manifest's language, as in materialization (Design 116).
        let profiled = standard.clone().with_profile(self.language());
        let standard = &profiled;
        // Capture and selected materialization have already admitted the caller's
        // retained owners in self.metadata_bytes; every phase keeps that baseline.
        let checked = match check(&self, standard) {
            Ok(checked) => checked,
            Err(diagnostics) => return Err(self.diagnostics(diagnostics)),
        };
        let at = self.discovery().nodes()[0]
            .manifest_source()
            .span(0..0)
            .ok();
        let transferred = (|| {
            let mut budget = LocalMetadataBudget::from_retained(
                self.metadata_bytes().saturating_add(checked.metadata_bytes),
                at,
            )?;
            let before = budget.used();
            budget.reserve(
                size_of::<Vec<Arc<SourceSnapshot>>>() + size_of::<Arc<super::LocalDiscovery>>(),
                at,
            )?;
            let mut standards = vector(
                self.sources()
                    .iter()
                    .filter(|source| source.node().is_none())
                    .count(),
                &mut budget,
                at,
            )?;
            standards.extend(
                self.sources()
                    .iter()
                    .filter(|source| source.node().is_none())
                    .map(|source| Arc::clone(source.snapshot())),
            );
            let temporary = budget.used() - before;
            budget.reserve(size_of::<CheckedSourceGraph>(), at)?;
            // The complete checked owners have dropped. Fields move once, while
            // their old containing headers coexist with the graph destination.
            budget.release(size_of::<ConfiguredModuleSet>() + size_of::<CommonAdmission>());
            Ok::<_, Diagnostic>((budget.used(), standards, temporary))
        })();
        let (metadata_bytes, standards, temporary) = match transferred {
            Ok(bytes) => bytes,
            Err(error) => return Err(self.diagnostics(vec![error])),
        };
        let originals = Arc::clone(self.discovery());
        let ConfiguredModuleSet {
            configuration,
            discovery,
            _context,
            _normalized,
            instances,
            content,
            physical,
            physical_index,
            modules,
            imports,
            ..
        } = self;
        let graph = CheckedSourceGraph {
            discovery,
            normalized: _normalized,
            instances,
            content: SourceContent(Content::Configured {
                complete: content,
                configuration,
                _context,
                admission: checked,
            }),
            physical,
            physical_index,
            modules,
            imports,
            metadata_bytes,
        };
        let converted = graph.into_package(standard).map_err(|error| {
            let mut sources = original_sources(&originals, &[], std::slice::from_ref(&error));
            for source in &standards {
                if diagnostic_spans(&error).any(|span| {
                    span.file() == source.file() && span.revision() == source.revision()
                }) {
                    sources.push(Arc::clone(source));
                }
            }
            PackageError {
                sources,
                diagnostics: vec![error],
            }
        });
        drop(standards);
        drop(originals);
        let mut package = converted?;
        Arc::get_mut(package.resolved_sources.as_mut().expect("activated graph"))
            .expect("newly activated graph has one owner")
            .release_consumed_metadata(temporary);
        Ok(package)
    }
    pub(super) fn diagnostics(&self, diagnostics: Vec<Diagnostic>) -> PackageError {
        PackageError {
            sources: original_sources(self.discovery(), self.sources(), &diagnostics),
            diagnostics,
        }
    }
}
impl CheckedSourceGraph {
    pub(crate) fn selected_graph(&self) -> Option<SelectedGraph<'_>> {
        let Content::Configured {
            complete,
            configuration,
            ..
        } = &self.content.0
        else {
            return None;
        };
        Some(SelectedGraph {
            content: complete,
            configuration,
            sources: self.sources(),
            physical_index: &self.physical_index,
            metadata_bytes: self.metadata_bytes(),
            at: self.discovery().nodes()[0]
                .manifest_source()
                .span(0..0)
                .expect("manifest start"),
        })
    }
}

fn diagnostic_spans(diagnostic: &Diagnostic) -> impl Iterator<Item = Span> + '_ {
    diagnostic
        .labels
        .iter()
        .map(|label| label.span)
        .chain(diagnostic.explanation.iter().flat_map(|explanation| {
            explanation
                .facts
                .iter()
                .filter_map(|fact| fact.origin)
                .chain(explanation.validation_sources.iter().copied())
                .chain(
                    explanation
                        .proposals
                        .iter()
                        .flat_map(|proposal| proposal.edits.iter().map(|edit| edit.span)),
                )
        }))
}

fn original_sources(
    discovery: &super::LocalDiscovery,
    physical: &[PhysicalModuleSource],
    diagnostics: &[Diagnostic],
) -> Vec<Arc<SourceSnapshot>> {
    let mut sources = Vec::new();
    for span in diagnostics.iter().flat_map(diagnostic_spans) {
        let id = PhysicalSourceId {
            file: span.file(),
            revision: span.revision(),
        };
        if sources
            .iter()
            .any(|source: &Arc<SourceSnapshot>| PhysicalSourceId::of(source) == id)
        {
            continue;
        }
        if let Some(source) = discovery
            .nodes()
            .iter()
            .flat_map(|node| {
                std::iter::once(node.manifest_source())
                    .chain(node.files().iter().map(|file| file.source()))
                    .chain(node.native().iter().filter_map(|file| file.source()))
            })
            .find(|source| PhysicalSourceId::of(source) == id)
        {
            sources.push(Arc::new(source.clone()));
        } else if let Some(source) = physical
            .iter()
            .find(|source| PhysicalSourceId::of(source.snapshot()) == id)
        {
            sources.push(Arc::clone(source.snapshot()));
        }
    }
    sources
}

fn check(
    modules: &ConfiguredModuleSet,
    standard: &StandardContext,
) -> Result<CommonAdmission, Vec<Diagnostic>> {
    let schedule = RowSchedule::new(modules, 0).map_err(|error| vec![error])?;
    let originals = ParsedOriginals::new(&schedule, 0)?;
    let plans = RowPlans::new(&schedule, &originals, 0).map_err(|error| vec![error])?;
    let local = schedule.metadata_bytes() + originals.metadata_bytes() + plans.metadata_bytes();
    let standard_originals = ParsedStandard::new(modules, standard, local)?;
    let standard_plan =
        StandardPlan::new(&standard_originals, local).map_err(|error| vec![error])?;
    let retained = modules.metadata_bytes()
        + local
        + standard_originals.metadata_bytes()
        + standard_plan.metadata_bytes();
    let rows = check_all_rows(&schedule, &plans, &standard_plan, retained)?;
    let before = retained + rows.metadata_bytes();
    let at = modules.discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .ok();
    let copied = (|| {
        let mut budget = LocalMetadataBudget::from_retained(before, at)?;
        budget.reserve(
            size_of::<CommonAdmission>() + size_of::<LocalMetadataBudget>(),
            at,
        )?;
        let mut contracts = vector(modules.instances().modules().len(), &mut budget, at)?;
        for (_, dependency) in rows.completed() {
            for module in rows
                .store()
                .common(dependency, at.expect("manifest start"))?
                .modules()
            {
                if contracts.len() == modules.instances().modules().len() {
                    return Err(super::identity::invalid(
                        "Complete checking exceeded its admitted nominal module inventory.",
                        at,
                    ));
                }
                let owner = copy_owner(module.owner(), &mut budget, at)?;
                let mut canonical = vector(module.canonical_bytes().len(), &mut budget, at)?;
                canonical.extend_from_slice(module.canonical_bytes());
                let digest = copy_string(module.digest(), &mut budget, at)?;
                contracts.push(AdmittedModule {
                    owner,
                    canonical,
                    _digest: digest,
                });
            }
        }
        contracts.sort_unstable_by(|a, b| a.owner.cmp(&b.owner));
        if contracts.len() != modules.instances().modules().len()
            || contracts
                .windows(2)
                .any(|pair| pair[0].owner == pair[1].owner)
        {
            return Err(super::identity::invalid(
                "Complete checking needs one common contract per nominal module.",
                at,
            ));
        }
        budget.release(size_of::<LocalMetadataBudget>());
        Ok(CommonAdmission {
            preview: false,
            contracts,
            checked_rows: rows.checked_row_count(),
            metadata_bytes: budget.used() - before,
        })
    })();
    copied.map_err(|error| vec![error])
}

#[cfg(test)]
mod tests;
