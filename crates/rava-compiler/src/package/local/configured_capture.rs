//! Complete configured originals and identities, awaiting all-row source checking.
use super::{
    LocalDiscovery, LocalIdentityContext, LocalIdentityGraph,
    captured_manifest::CaptureMode,
    discovery, identify_local,
    immutable::admit_configuration_identity,
    inputs::LocalMetadataBudget,
    snapshots::{NativeIdentity, SnapshotNodeInput, admit_snapshots_mode},
};
#[cfg(test)]
use super::{LocalNode, inputs::CapturedLocalFile};
use crate::package::PackageError;
#[cfg(test)]
use crate::package::manifest::build::BuildSelection;
use rava_source::{Diagnostic, SourceSnapshot, configuration::CheckedConfiguration};
use std::{mem::size_of, path::Path, sync::Arc};
pub(super) mod records;

#[derive(Debug)]
pub(crate) struct ConfiguredLocalCapture {
    pub(super) configuration: Arc<CheckedConfiguration>,
    pub(super) discovery: Arc<LocalDiscovery>,
    pub(super) context: LocalIdentityContext,
    pub(super) identities: LocalIdentityGraph,
}
#[cfg(test)]
pub(crate) struct SelectedSources<'a> {
    node: &'a super::CapturedLocalNode,
    selection: BuildSelection<'a>,
}
#[cfg(test)]
impl<'a> SelectedSources<'a> {
    pub(crate) fn files(&self) -> impl Iterator<Item = (&str, &'a CapturedLocalFile)> + '_ {
        self.selection.modules().map(|(domain, path)| {
            let file = self
                .node
                .files()
                .iter()
                .find(|file| file.path().as_str() == path)
                .expect("selected source is part of the checked complete union");
            (domain, file)
        })
    }
}
fn early(error: Diagnostic) -> PackageError {
    PackageError {
        diagnostics: vec![error],
        sources: vec![],
    }
}
// Failed preflight can reuse an original snapshot after the owned input table
// has been released. Its table/node storage covers the diagnostic Arc/vector
// headers, so the source anchor survives without extending the failed peak.
fn original_error(error: Diagnostic, source: Option<SourceSnapshot>) -> PackageError {
    PackageError {
        diagnostics: vec![error],
        sources: source.into_iter().map(Arc::new).collect(),
    }
}
fn input_error(error: Diagnostic, input: Vec<SnapshotNodeInput>) -> PackageError {
    let source = input.into_iter().next().map(|node| node.manifest);
    original_error(error, source)
}
fn discovery_error(error: Diagnostic, discovery: LocalDiscovery) -> PackageError {
    let source = discovery
        .nodes
        .into_iter()
        .next()
        .map(|node| node.manifest_source);
    drop(discovery.edges);
    drop(discovery.locators);
    original_error(error, source)
}
impl ConfiguredLocalCapture {
    fn admission(
        configuration: &CheckedConfiguration,
        retained: usize,
    ) -> Result<(LocalMetadataBudget, LocalIdentityContext), Diagnostic> {
        let mut budget = admit_configuration_identity(configuration, retained, None)?;
        let record = configuration.record();
        budget.reserve(
            size_of::<Self>()
                + 2 * size_of::<usize>()
                + record.language_profile.len()
                + record.expected_standard_bundle_digest.as_str().len(),
            None,
        )?;
        let context = LocalIdentityContext::new(
            &record.language_profile,
            record.expected_standard_bundle_digest.clone(),
        )
        .map_err(|error| {
            super::diagnostics::input(None, None, "select the local semantic context", error.0)
        })?;
        Ok((budget, context))
    }
    pub(crate) fn capture(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        retained: usize,
    ) -> Result<Self, PackageError> {
        let (budget, context) = Self::admission(&configuration, retained).map_err(early)?;
        let discovery =
            discovery::capture_mode(path, budget.used(), CaptureMode::Configured(&configuration))?;
        Self::finish(configuration, context, discovery)
    }
    /// `retained` excludes Configuration and the separately admitted input rows.
    pub(crate) fn from_snapshots(
        input: Vec<SnapshotNodeInput>,
        configuration: Arc<CheckedConfiguration>,
        retained: usize,
    ) -> Result<Self, PackageError> {
        Self::from_snapshots_with_native(input, Vec::new(), configuration, retained)
    }
    /// `from_snapshots` for a retained request whose nodes list native inputs:
    /// `native[i]` are node `i`'s identities, attached as captured, without
    /// bytes, and checked against its manifest's `[native].inputs`.
    pub(crate) fn from_snapshots_with_native(
        input: Vec<SnapshotNodeInput>,
        native: Vec<Vec<NativeIdentity>>,
        configuration: Arc<CheckedConfiguration>,
        retained: usize,
    ) -> Result<Self, PackageError> {
        let pending = super::snapshots::pending_storage(&input, input.capacity());
        let (mut budget, context) =
            Self::admission(&configuration, retained.saturating_add(pending)).map_err(early)?;
        let before = budget.used();
        let count = input
            .iter()
            .fold(0usize, |n, node| n.saturating_add(1 + node.files.len()));
        let at = input.first().and_then(|node| node.manifest.span(0..0).ok());
        let sources = (|| {
            let mut sources = super::identity::vector(count, &mut budget, at)?;
            budget.reserve(
                count.saturating_mul(size_of::<SourceSnapshot>() + 2 * size_of::<usize>()),
                at,
            )?;
            for node in &input {
                sources.push(Arc::new(node.manifest.clone()));
                sources.extend(
                    node.files
                        .iter()
                        .map(|(_, source)| Arc::new(source.clone())),
                );
            }
            Ok::<_, Diagnostic>(sources)
        })();
        let sources = match sources {
            Ok(sources) => sources,
            Err(error) => return Err(input_error(error, input)),
        };
        let evidence = budget.used() - before;
        // The immutable adapter immediately admits these same owned rows. Move
        // their reservation across that call without retaining a second charge.
        budget.release(pending);
        let mut discovery = match admit_snapshots_mode(
            input,
            budget.used(),
            CaptureMode::Configured(&configuration),
        ) {
            Ok(discovery) => discovery,
            Err(error) => {
                return Err(PackageError {
                    diagnostics: vec![error],
                    sources,
                });
            }
        };
        if let Err(error) = attach_native(&mut discovery, native) {
            return Err(PackageError {
                diagnostics: vec![error],
                sources,
            });
        }
        drop(sources);
        discovery.metadata_bytes -= evidence;
        Self::finish(configuration, context, discovery)
    }
    fn finish(
        configuration: Arc<CheckedConfiguration>,
        context: LocalIdentityContext,
        mut discovery: LocalDiscovery,
    ) -> Result<Self, PackageError> {
        let before = discovery.metadata_bytes();
        let at = discovery
            .nodes()
            .first()
            .and_then(|node| node.manifest_source().span(0..0).ok());
        let sources = (|| {
            let mut budget = LocalMetadataBudget::from_retained(before, at)?;
            let mut sources = super::identity::vector(discovery.nodes().len(), &mut budget, at)?;
            budget.reserve(
                discovery
                    .nodes()
                    .len()
                    .saturating_mul(size_of::<SourceSnapshot>() + 2 * size_of::<usize>()),
                at,
            )?;
            sources.extend(
                discovery
                    .nodes()
                    .iter()
                    .map(|node| Arc::new(node.manifest_source().clone())),
            );
            Ok::<_, Diagnostic>((sources, budget.used() - before))
        })();
        let (sources, evidence) = match sources {
            Ok(sources) => sources,
            Err(error) => return Err(discovery_error(error, discovery)),
        };
        discovery.metadata_bytes += evidence;
        let mut identities = match identify_local(&discovery, &context) {
            Ok(identities) => identities,
            Err(diagnostics) => {
                return Err(PackageError {
                    diagnostics,
                    sources,
                });
            }
        };
        drop(sources);
        discovery.metadata_bytes -= evidence;
        identities.metadata_bytes -= evidence;
        Ok(Self {
            configuration,
            discovery: Arc::new(discovery),
            context,
            identities,
        })
    }
    #[cfg(test)]
    pub(crate) fn configuration(&self) -> &Arc<CheckedConfiguration> {
        &self.configuration
    }
    #[cfg(test)]
    pub(crate) fn discovery(&self) -> &Arc<LocalDiscovery> {
        &self.discovery
    }
    pub(crate) fn identities(&self) -> &LocalIdentityGraph {
        &self.identities
    }
    #[cfg(test)]
    pub(crate) fn context(&self) -> &LocalIdentityContext {
        &self.context
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.identities.metadata_bytes()
    }
    #[cfg(test)]
    pub(crate) fn selected(&self, node: LocalNode) -> Result<SelectedSources<'_>, Diagnostic> {
        let node = self
            .discovery
            .nodes()
            .iter()
            .find(|row| row.id() == node)
            .ok_or_else(|| {
                super::diagnostics::input(
                    None,
                    None,
                    "select captured source files",
                    "The selected node must belong to this complete capture.",
                )
            })?;
        let manifest = node
            .manifest
            .build_manifest()
            .expect("configured capture mode");
        Ok(SelectedSources {
            node,
            selection: manifest.select(&self.configuration, node.role())?,
        })
    }
    #[cfg(test)]
    pub(crate) fn revalidate(&self, extra: usize) -> Result<(), Vec<Diagnostic>> {
        let beyond_discovery = self
            .metadata_bytes()
            .saturating_sub(self.discovery.metadata_bytes())
            .saturating_add(extra);
        discovery::revalidate_with_retained(&self.discovery, beyond_discovery)
    }
}

#[cfg(test)]
mod tests;

/// Attach each restored node's native identities. A node lists them exactly
/// when its manifest declares `[native].inputs`, and in that order.
fn attach_native(
    discovery: &mut LocalDiscovery,
    native: Vec<Vec<NativeIdentity>>,
) -> Result<(), Diagnostic> {
    if native.is_empty() {
        return Ok(());
    }
    let mut budget = LocalMetadataBudget::from_retained(discovery.metadata_bytes, None)?;
    let before = budget.used();
    for (node, rows) in discovery.nodes.iter_mut().zip(native) {
        let at = node.manifest_source().span(0..0).ok();
        let (declared, declarations) = node
            .manifest()
            .native
            .as_ref()
            .map(|table| (table.inputs.clone(), table.declarations.clone()))
            .unwrap_or_default();
        if rows.len() != declared.len()
            || rows.iter().zip(&declared).any(|(row, path)| {
                &row.path != path || row.source.is_some() != declarations.contains(path)
            })
        {
            return Err(super::diagnostics::input(
                Some(node.manifest_source()),
                at,
                "restore captured inputs",
                "The retained native inputs differ from the manifest's [native] inputs.",
            ));
        }
        if rows.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        for row in rows {
            super::inputs::RelativeInputPath::validate(&row.path, node.manifest_source(), at)?;
            budget.reserve(
                super::inputs::canonical_string_bytes(&row.path)
                    .saturating_add(66)
                    .saturating_add(size_of::<super::inputs::CapturedNativeFile>())
                    .saturating_add(row.source.as_ref().map_or(0, |_| row.length as usize)),
                at,
            )?;
            files.push(super::inputs::CapturedNativeFile {
                path: super::inputs::RelativeInputPath::checked(row.path),
                length: row.length,
                digest: row.digest,
                physical: None,
                source: row.source,
            });
        }
        node.attach_native(files, &mut budget)?;
    }
    discovery.metadata_bytes += budget.used() - before;
    Ok(())
}
