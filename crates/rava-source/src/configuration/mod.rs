//! Immutable configured build inputs and their expected catalog records.
mod admission;
mod catalog;
mod closure;
mod encoding;
mod namespace;
mod parser;
mod records;
mod selection;
mod semantic;
pub use admission::{ConfigurationError, ConfigurationErrorKind, ConfigurationLimit};
pub use catalog::{
    ApprovedCatalogRow, CatalogAllowance, CatalogInput, CatalogObjectIndex,
    CheckedToolchainCatalog, CompilerIdentity, HostCatalogSelection, InventoryInput,
};
pub use closure::loader::{
    CACHE_BASE as MACOS_CACHE_PREFIX, CACHE_DIRECTORY as MACOS_CACHE_DIRECTORY,
    cache_name as supported_macos_cache_name,
};
pub use records::*;
pub use selection::{CheckedConfiguration, ConfigurationSelection, NativeComposition};

pub const MAX_INVENTORY_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_EVIDENCE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CONFIGURATION_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_CATALOG_BYTES: usize = 1024 * 1024;
pub const MAX_OBJECTS: usize = 4096;
pub const MAX_FILES: usize = 65_536;
pub const MAX_STRING_BYTES: usize = 4096;
pub const MAX_ARGUMENTS: usize = 4096;
pub const MAX_COMMANDS: usize = 256;

#[cfg(test)]
mod tests;
