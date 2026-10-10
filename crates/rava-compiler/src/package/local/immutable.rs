//! Genuine Configuration and captured-only source admission for worker restoration.
use super::{
    configured_capture::ConfiguredLocalCapture,
    inputs::{LocalMetadataBudget, snapshot_metadata},
    materialized::CapturedStandard,
    snapshots::SnapshotNodeInput,
};
use crate::{package::Package, standard::StandardContext};
use rava_source::{Diagnostic, SourceSnapshot, Span, configuration::CheckedConfiguration};
use std::{mem::size_of, sync::Arc};

mod standalone;

pub(crate) struct CapturedStandardInput {
    pub domain: String,
    pub path: String,
    pub source: Arc<SourceSnapshot>,
}
fn invalid(at: Option<Span>, detail: &str) -> Diagnostic {
    super::diagnostics::input(None, at, "restore configured inputs", detail)
}
pub(crate) fn admit_configuration(
    configuration: &CheckedConfiguration,
    retained: usize,
    at: Option<Span>,
) -> Result<LocalMetadataBudget, Diagnostic> {
    let record = configuration.record();
    if record.root_configuration.is_some() || !record.root_features.is_empty() {
        return Err(invalid(
            at,
            "These source inputs require a Configuration with no conditional root selection.",
        ));
    }
    admit_configuration_identity(configuration, retained, at)
}
pub(crate) fn admit_configuration_identity(
    configuration: &CheckedConfiguration,
    retained: usize,
    at: Option<Span>,
) -> Result<LocalMetadataBudget, Diagnostic> {
    let record = configuration.record();
    let catalog = configuration.catalog().record();
    if record.language_profile != rava_stdlib::LANGUAGE_PROFILE
        || record.expected_standard_bundle_digest.as_str() != rava_stdlib::BUNDLE_DIGEST
        || catalog.compiler.as_str() != rava_stdlib::COMPILER_DIGEST
        || catalog.core_catalog.as_str() != rava_stdlib::CORE_CATALOG_DIGEST
        || catalog.private_bridge.as_str() != rava_stdlib::BRIDGE_DIGEST
        || catalog.release_version != rava_stdlib::TOOLCHAIN_VERSION
    {
        return Err(invalid(
            at,
            "The selected Configuration belongs to a different compiler or Standard bundle.",
        ));
    }
    let mut budget = LocalMetadataBudget::from_retained(retained, at)?;
    budget.reserve(
        configuration
            .metadata_bytes()
            .saturating_add(2 * size_of::<usize>()),
        at,
    )?;
    Ok(budget)
}
pub(super) fn admit_standard_inputs(
    inputs: &[CapturedStandardInput],
    capacity: usize,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    if inputs.len() > crate::standard::MAX_MODULES {
        return Err(invalid(
            at,
            "The captured Standard module count exceeds its limit.",
        ));
    }
    budget.reserve(
        capacity.saturating_mul(size_of::<CapturedStandardInput>()),
        at,
    )?;
    let mut bytes = 0usize;
    for (i, row) in inputs.iter().enumerate() {
        bytes = bytes.saturating_add(row.source.text().len());
        if bytes > crate::standard::MAX_SOURCE_BYTES
            || row.domain.len() > 16_384
            || row.path.len() > 16_384
            || row.source.name().len() > 16_384
            || inputs[..i].iter().any(|other| {
                other.domain == row.domain
                    || other.path == row.path
                    || (other.source.file(), other.source.revision())
                        == (row.source.file(), row.source.revision())
            })
            || !crate::standard::admits_captured(
                &row.domain,
                &row.path,
                row.source.text().as_bytes(),
            )
        {
            return Err(invalid(
                row.source.span(0..0).ok(),
                "The captured Standard inputs need unique originals and their exact catalog bytes.",
            ));
        }
        budget.reserve(
            row.domain
                .capacity()
                .saturating_add(row.path.capacity())
                .saturating_add(snapshot_metadata(&row.source))
                .saturating_add(2 * size_of::<usize>()),
            at,
        )?;
    }
    Ok(())
}
impl Package {
    pub(crate) fn from_immutable_inputs(
        nodes: Vec<SnapshotNodeInput>,
        standard: Vec<CapturedStandardInput>,
        configuration: Arc<CheckedConfiguration>,
        retained_metadata_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        let at = nodes.first().and_then(|node| node.manifest.span(0..0).ok());
        let mut budget = LocalMetadataBudget::from_retained(retained_metadata_bytes, at)?;
        admit_standard_inputs(&standard, standard.capacity(), &mut budget, at)?;
        // The sources already occupy the transport's bounded source arena. Their
        // records coexist with reconstructed nodes and remain in the metadata ledger.
        let failure = |error: crate::package::PackageError| {
            error.diagnostics.into_iter().next().unwrap_or_else(|| {
                invalid(at, "Complete input checking requires a located diagnostic.")
            })
        };
        let capture = ConfiguredLocalCapture::from_snapshots(nodes, configuration, budget.used())
            .map_err(failure)?;
        let discovery = &capture.discovery;
        for row in &standard {
            if discovery.nodes().iter().any(|node| {
                std::iter::once(node.manifest_source())
                    .chain(node.files().iter().map(|file| file.source()))
                    .chain(node.native().iter().filter_map(|file| file.source()))
                    .any(|source| {
                        (source.file(), source.revision())
                            == (row.source.file(), row.source.revision())
                    })
            }) {
                return Err(invalid(
                    at,
                    "A Standard source and a project original cannot share one source identity.",
                ));
            }
        }
        let marker = StandardContext::from_root("<captured Standard>");
        let modules = capture
            .materialize_selected(&marker, CapturedStandard::Inputs(&standard), 0)
            .map_err(failure)?;
        // The input records remain live through checking; their receipt is
        // already included in the captured module set's complete baseline.
        let mut package = modules.into_checked_package(&marker).map_err(failure)?;
        // Materialization retains the snapshots; the transport rows are consumed.
        let temporary = standard
            .capacity()
            .saturating_mul(size_of::<CapturedStandardInput>())
            .saturating_add(standard.iter().fold(0usize, |bytes, row| {
                bytes
                    .saturating_add(row.domain.capacity())
                    .saturating_add(row.path.capacity())
            }));
        drop(standard);
        Arc::get_mut(package.resolved_sources.as_mut().expect("configured graph"))
            .expect("newly activated graph has one owner")
            .release_consumed_metadata(temporary);
        Ok(package)
    }
}

#[cfg(test)]
mod tests;
