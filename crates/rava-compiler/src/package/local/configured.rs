//! Live physical sources retain their explicitly selected Configuration.
use super::{configured_capture::ConfiguredLocalCapture, materialized::CapturedStandard};
use crate::{
    package::{Package, PackageError},
    standard::StandardContext,
};
use rava_source::{Diagnostic, SourceSnapshot, configuration::CheckedConfiguration};
use std::{mem::size_of, path::Path, sync::Arc};

impl Package {
    /// Release a completed caller phase while preserving this graph's storage.
    pub(crate) fn release_resolved_baseline(&mut self, bytes: usize) {
        Arc::get_mut(self.resolved_sources.as_mut().expect("configured graph"))
            .expect("returned configured graph has one owner")
            .release_capture_baseline(bytes);
    }
    pub(crate) fn capture_configured(
        path: &Path,
        configuration: Arc<CheckedConfiguration>,
        standard: &StandardContext,
        retained_metadata: usize,
    ) -> Result<Self, PackageError> {
        ConfiguredLocalCapture::capture(path, configuration, retained_metadata)?
            .materialize_selected(standard, CapturedStandard::Live, 0)?
            .into_checked_package(standard)
    }
}

/// Capture only the caller's original manifest for lock-restoration diagnostics.
pub(crate) fn capture_manifest(
    path: &Path,
    retained: usize,
) -> Result<(Arc<SourceSnapshot>, usize), Diagnostic> {
    let mut budget = super::inputs::LocalMetadataBudget::from_retained(retained, None)?;
    budget.reserve(2 * size_of::<usize>(), None)?;
    let opened = super::filesystem::open_locator(path, None, &mut budget)?;
    let (source, copied) = super::filesystem::read_snapshot(
        &opened.node.manifest.file,
        &opened.node.manifest.metadata,
        path,
        crate::package::external::MAX_MANIFEST_BYTES,
        &mut budget,
        None,
    )?;
    // The locator's descriptors are released here. The snapshot remains charged.
    drop(opened);
    Ok((source, copied + 2 * size_of::<usize>()))
}

#[cfg(test)]
mod tests;
