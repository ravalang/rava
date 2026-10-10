//! Ownership bound to a private complete-content selection proof.
use super::*;
use rava_source::package_identity::CheckedContentSelection;

impl SourceOwnershipTable {
    pub fn new_selected_with_metadata_limit(
        sources: Vec<SourceOwnership>,
        equivalents: Vec<EquivalentSource>,
        selection: &CheckedContentSelection<'_>,
        source_modules: &[AdmittedSourceModule],
        maximum: usize,
    ) -> Result<Self, VerificationError> {
        let maximum = maximum.min(resolved::PACKAGE_BYTES).min(MAX_SCHEMA_BYTES);
        let metadata_bytes = preflight(
            &sources,
            &equivalents,
            (sources.capacity(), equivalents.capacity()),
            MAX_SEMANTIC_FACTS,
            maximum,
            true,
        )?;
        admit(&sources, selection, source_modules)?;
        Self::build_with_limit(sources, equivalents, metadata_bytes, Some(maximum))
    }
}
pub(super) fn admit(
    sources: &[SourceOwnership],
    selection: &CheckedContentSelection<'_>,
    assertions: &[AdmittedSourceModule],
) -> Result<(), VerificationError> {
    if assertions.len() > 320 || assertions.len() != sources.len() {
        return Err(err(V::InvalidResolvedSourceMapping));
    }
    let standard_context = selection
        .semantic_context()
        .standard_bundle_digest
        .as_ref()
        .map(|digest| digest.as_str());
    let mut nonstandard = 0;
    let mut standard_count = 0;
    let mut standard_bytes = 0usize;
    for (index, row) in assertions.iter().enumerate() {
        module_bytes(&row.module, true)?;
        if assertions[..index]
            .iter()
            .any(|earlier| earlier.module == row.module)
        {
            return Err(err(V::InvalidResolvedSourceMapping));
        }
        if matches!(row.module, ModuleIdentity::Standard { .. }) {
            standard_count += 1;
            let bytes = resolved::standard_payload(row, standard_context)
                .ok_or_else(|| err(V::InvalidResolvedSourceMapping))?;
            standard_bytes = standard_bytes.saturating_add(bytes.len());
            if row.length != bytes.len()
                || !digest_matches(bytes, row.source_digest.as_str())
                || standard_count > 64
                || standard_bytes > 4 * 1024 * 1024
            {
                return Err(err(V::InvalidResolvedSourceMapping));
            }
        } else {
            nonstandard += 1;
            let selected = selection
                .sources()
                .find(|candidate| resolved::compare_module(&row.module, candidate.module()).is_eq())
                .ok_or_else(|| err(V::InvalidResolvedSourceMapping))?;
            if selected.path() != row.relative_path
                || selected.length() != row.length as u64
                || selected.digest() != &row.source_digest
            {
                return Err(err(V::InvalidResolvedSourceMapping));
            }
        }
    }
    if nonstandard != selection.sources().count() {
        return Err(err(V::InvalidResolvedSourceMapping));
    }
    for source in sources {
        let at = |failure: VerificationError| failure.at(source_anchor(source));
        let row = assertions
            .iter()
            .find(|row| row.module == source.module)
            .ok_or_else(|| at(err(V::InvalidResolvedSourceMapping)))?;
        if row.length != source.snapshot.text().len()
            || row.source_digest.as_str() != source.content_digest
            || !digest_matches(
                source.snapshot.text().as_bytes(),
                row.source_digest.as_str(),
            )
        {
            return Err(at(err(V::InvalidResolvedSourceMapping)));
        }
        if matches!(source.module, ModuleIdentity::Standard { .. })
            && resolved::standard_payload(row, standard_context)
                != Some(source.snapshot.text().as_bytes())
        {
            return Err(at(err(V::InvalidResolvedSourceMapping)));
        }
    }
    Ok(())
}
