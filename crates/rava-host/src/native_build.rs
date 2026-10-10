//! Native builds under `native-host-v1`.
//!
//! The trust root holds the host's admission policy, admissions,
//! qualification campaigns and composition tools. A build copies verified
//! inputs into read-only private staging, runs each step in its own process
//! group under the recipe's limits with a clean environment, validates the
//! declared outputs and writes a build record. Qualification products stay
//! under the output root they were built in and never enter an ordinary
//! cache.
pub mod bindings;
mod cargo;
pub mod composition;
pub mod identity;
mod outputs;
mod run;
mod staging;
mod supervisor;
pub mod tools;
pub mod trust_root;

pub use outputs::initializer_members;
pub use rava_source::native::{NativeError, NativeReason};
pub use run::{BuildRequest, BuildResult, StepReport, run_build};
pub use staging::{InputSources, TreeSource, remove_tree};

pub(crate) fn host_failure(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::BuildFailed, detail)
}

#[cfg(test)]
mod tests;
