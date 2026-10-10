//! Explicit local snapshots preserve physical sources separately from content owners.
mod accounting;
pub(crate) mod activation;
pub use activation::SourceContent;
pub(crate) mod all_rows;
mod captured_manifest;
pub(crate) mod configured_capture;
pub(crate) use accounting::admit_manifest;
mod configured;
pub(crate) mod configured_modules;
mod diagnostics;
pub(crate) use diagnostics::input as editor_input;
mod discovery;
pub(crate) mod envelope;
mod filesystem;
mod graph;
pub(crate) mod identity;
pub(crate) mod immutable;
mod imports;
pub(crate) mod inputs;
mod linked_symbols;
mod materialized;
mod order;
mod physical_projection;
pub(crate) mod snapshots;
pub(crate) use configured::capture_manifest;
pub(crate) fn revalidate_editor_with_retained(
    discovery: &LocalDiscovery,
    retained: usize,
) -> Result<(), Vec<rava_source::Diagnostic>> {
    filesystem::revalidate_editor(discovery, retained).map_err(|error| vec![error])
}
pub use discovery::{capture, revalidate};
pub(crate) use discovery::{capture_with_retained, revalidate_with_retained};
pub use graph::{LocalIdentityContext, LocalIdentityGraph, NormalizedLocalNode, identify_local};
pub use inputs::{
    CapturedLocalEdge, CapturedLocalFile, CapturedLocalNode, CapturedNativeFile, LocalDiscovery,
    LocalNode, LocalRole, RelativeInputPath,
};
pub(crate) use physical_projection::route_matches;
#[cfg(test)]
mod tests {
    pub(crate) mod identity;
    mod materialized;
    mod resolved_scenarios;
}
#[cfg(test)]
#[path = "tests/discovery.rs"]
mod discovery_tests;

pub(crate) use linked_symbols::LinkedSymbols;
pub use materialized::{CheckedSourceGraph, PhysicalModuleSource, PhysicalSourceId, SourceRole};

#[cfg(test)]
pub(crate) use materialized::CapturedStandard;
#[cfg(test)]
pub(crate) use materialized::materialize_local;
pub(crate) use materialized::replay_source;

pub(crate) use immutable::CapturedStandardInput;

pub(crate) use imports::{CheckedImport, check_example_imports, check_standalone_example_imports};

pub(crate) use inputs::snapshot_metadata;
