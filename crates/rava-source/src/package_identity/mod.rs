//! Pure package identity records shared by the loader, verifier and tooling.
mod content;
pub mod document;
pub(crate) mod encoding;
mod graph;
mod graph_wire;
mod records;
mod version;
pub(crate) mod wire;
pub use content::{
    CheckedContentGraph, CheckedContentSelection, CompleteContentGraph, ContentModule,
    ContentSourceRow, InstanceContent,
};
pub use graph::CheckedInstanceGraph;
pub(crate) fn valid_domain(value: &str) -> bool {
    graph::domain(value)
}
pub use records::*;
pub use version::Version;

/// P03's package metadata allowance: the live metadata one package may hold,
/// its caller's retained baseline included. Every layer that shares that
/// baseline caps at this one value; Design 116 raised it from 32 MiB.
pub const PACKAGE_METADATA_BYTES: usize = 128 * 1024 * 1024;

const MAX_DIRECT_EDGES: usize = 64;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
