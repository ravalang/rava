use super::*;
use rava_source::configuration::{CheckedConfiguration, MAX_CONFIGURATION_BYTES};

/// Explicit host approval and locations, retained separately from program input.
pub struct CatalogBinding<'a> {
    pub catalog_path: &'a PathBuf,
    pub locations: &'a ObjectLocations,
    pub selection: &'a HostCatalogSelection,
}
pub struct RetainedConfiguration<'a> {
    pub catalog: &'a Digest,
    pub canonical: &'a [u8],
    pub digest: &'a Digest,
}

pub fn load_selected(
    binding: CatalogBinding<'_>,
    compiler: CompilerIdentity<'_>,
    expected: RetainedConfiguration<'_>,
    allowance: CatalogAllowance,
    remaining_metadata: usize,
) -> Result<Arc<CheckedConfiguration>, LoadError> {
    if expected.catalog != binding.selection.catalog_digest() {
        return Err(ConfigurationError {
            kind: ConfigurationErrorKind::Approval,
            field: "catalog",
            detail: "the retained catalog differs from this explicit host selection",
            limit: None,
        }
        .into());
    }
    let maximum = remaining_metadata.min(MAX_CONFIGURATION_BYTES);
    let remaining = maximum
        .checked_sub(ARC_HEADER)
        .ok_or_else(|| limit("configuration restoration bytes", maximum, ARC_HEADER))?;
    let catalog = load(
        binding.catalog_path,
        binding.locations,
        binding.selection,
        compiler,
        allowance,
    )?;
    let configuration = catalog.select_canonical(expected.canonical, expected.digest, remaining)?;
    Ok(Arc::new(configuration))
}
