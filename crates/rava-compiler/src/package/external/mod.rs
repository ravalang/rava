//! Pure package selection over explicitly admitted immutable metadata (Design 62).
//!
//! The loader supplies checked source/manifest projections and compatibility.
//! This boundary preserves their origins and produces a selection for subsequent
//! source materialization and package-instance assembly.
mod identity;
mod model;
mod resolver;
mod version;

pub use identity::*;
pub use model::*;
pub use resolver::resolve;
pub use version::Requirement;

#[cfg(test)]
mod tests;
