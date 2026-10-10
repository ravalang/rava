//! Content-bound admission of resolved source assertions.
use super::*;
use rava_source::package_identity::{
    CheckedContentGraph, CheckedInstanceGraph, Digest, Instance, ModuleId, ModuleOwner,
};
use std::cmp::Ordering;

pub(super) const PACKAGE_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
const MODULES: usize = 256 + 64;

#[derive(Debug)]
pub struct ResolvedSourceInputs {
    pub root: Digest,
    pub instances: Vec<(Digest, Instance)>,
    pub modules: Vec<ModuleId>,
    pub contents: Vec<InstanceContent>,
    pub source_modules: Vec<AdmittedSourceModule>,
}
#[derive(Clone, Debug)]
pub struct AdmittedSourceModule {
    pub module: ModuleIdentity,
    pub relative_path: String,
    pub length: usize,
    pub source_digest: Digest,
}

fn package_add(total: &mut usize, value: usize, maximum: usize) -> Result<(), VerificationError> {
    let observed = total.checked_add(value).unwrap_or(usize::MAX);
    if observed > maximum {
        return Err(budget("resolved source admission bytes", maximum, observed));
    }
    *total = observed;
    Ok(())
}

fn retained_assertions(
    inputs: &ResolvedSourceInputs,
    table: usize,
    maximum: usize,
) -> Result<usize, VerificationError> {
    if inputs.source_modules.len() > MODULES {
        return Err(budget(
            "resolved source module assertions",
            MODULES,
            inputs.source_modules.len(),
        ));
    }
    if inputs.contents.len() > 256 {
        return Err(budget(
            "resolved source content records",
            256,
            inputs.contents.len(),
        ));
    }
    let mut total = table;
    package_add(&mut total, size_of::<ResolvedSourceInputs>(), maximum)?;
    package_add(
        &mut total,
        inputs
            .source_modules
            .capacity()
            .saturating_mul(size_of::<AdmittedSourceModule>()),
        maximum,
    )?;
    for row in &inputs.source_modules {
        module_bytes(&row.module, true)?;
        package_add(&mut total, module_storage(&row.module), maximum)?;
        package_add(&mut total, row.relative_path.capacity(), maximum)?;
        package_add(&mut total, row.source_digest.storage_bytes(), maximum)?;
    }
    Ok(total)
}

fn retained_contents(
    contents: &[InstanceContent],
    capacity: usize,
    maximum: usize,
) -> Result<usize, VerificationError> {
    let mut total = 0;
    package_add(
        &mut total,
        capacity.saturating_mul(size_of::<InstanceContent>()),
        maximum,
    )?;
    for row in contents {
        match row {
            InstanceContent::Local {
                instance,
                canonical_content,
            } => {
                package_add(&mut total, instance.storage_bytes(), maximum)?;
                package_add(&mut total, canonical_content.capacity(), maximum)?;
            }
            InstanceContent::Published {
                instance,
                canonical_payload_index,
                canonical_manifest,
            } => {
                package_add(&mut total, instance.storage_bytes(), maximum)?;
                package_add(&mut total, canonical_payload_index.capacity(), maximum)?;
                package_add(&mut total, canonical_manifest.capacity(), maximum)?;
            }
        }
    }
    Ok(total)
}

// Match the checked content's canonical JSON order: domain, owner instance, kind.
pub(super) fn compare_module(identity: &ModuleIdentity, module: &ModuleId) -> Ordering {
    let left = match identity {
        ModuleIdentity::Published { instance, domain } => {
            (domain.as_str(), instance.as_str(), "published")
        }
        ModuleIdentity::Local { instance, domain } => (domain.as_str(), instance.as_str(), "local"),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => (domain.as_str(), bundle_digest.as_str(), "standard"),
        _ => return Ordering::Greater,
    };
    let right = match &module.owner {
        ModuleOwner::Published { instance } => {
            (module.domain.as_str(), instance.as_str(), "published")
        }
        ModuleOwner::Local { instance } => (module.domain.as_str(), instance.as_str(), "local"),
        ModuleOwner::Standard { bundle_digest } => {
            (module.domain.as_str(), bundle_digest.as_str(), "standard")
        }
    };
    left.cmp(&right)
}

pub(super) fn standard_payload(
    row: &AdmittedSourceModule,
    context: Option<&str>,
) -> Option<&'static [u8]> {
    let ModuleIdentity::Standard {
        bundle_digest,
        domain,
    } = &row.module
    else {
        return None;
    };
    if bundle_digest != rava_stdlib::BUNDLE_DIGEST || context != Some(bundle_digest.as_str()) {
        return None;
    }
    rava_stdlib::PAYLOAD_FILES
        .iter()
        .find(|file| {
            file.path == row.relative_path
                && file.path.strip_suffix(".rava").is_some_and(|path| {
                    domain
                        .bytes()
                        .map(|c| if c == b'.' { b'/' } else { c })
                        .eq(path.bytes())
                })
        })
        .map(|file| file.bytes)
}

pub(super) fn admit(
    sources: &[SourceOwnership],
    mut inputs: ResolvedSourceInputs,
    table_bytes: usize,
    maximum: usize,
) -> Result<(), VerificationError> {
    let maximum = maximum.min(PACKAGE_BYTES);
    let external = retained_assertions(&inputs, table_bytes, maximum)?;
    let mut during_graph = external;
    package_add(
        &mut during_graph,
        retained_contents(&inputs.contents, inputs.contents.capacity(), maximum)?,
        maximum,
    )?;
    let graph = CheckedInstanceGraph::admit_with_metadata_limit(
        inputs.root,
        inputs.instances,
        inputs.modules,
        maximum - during_graph,
    )
    .map_err(|_| err(V::InvalidResolvedSourceGraph))?;
    let content =
        CheckedContentGraph::admit_with_metadata_limit(&graph, inputs.contents, maximum - external)
            .map_err(|_| err(V::InvalidResolvedSourceContent))?;
    let mut peak = external;
    package_add(&mut peak, graph.metadata_bytes(), maximum)?;
    package_add(&mut peak, content.metadata_bytes(), maximum)?;

    inputs
        .source_modules
        .sort_unstable_by(|a, b| a.module.cmp(&b.module));
    if inputs.source_modules.len() != sources.len()
        || inputs
            .source_modules
            .windows(2)
            .any(|rows| rows[0].module == rows[1].module)
    {
        return Err(err(V::InvalidResolvedSourceMapping));
    }
    let mut nonstandard = 0;
    let mut standard_count = 0;
    let mut standard_bytes = 0usize;
    let standard_context = graph
        .semantic_context()
        .standard_bundle_digest
        .as_ref()
        .map(Digest::as_str);
    for row in &inputs.source_modules {
        if matches!(row.module, ModuleIdentity::Standard { .. }) {
            standard_count += 1;
            let bytes = standard_payload(row, standard_context)
                .ok_or_else(|| err(V::InvalidResolvedSourceMapping))?;
            standard_bytes = standard_bytes
                .checked_add(bytes.len())
                .ok_or_else(|| err(V::InvalidResolvedSourceMapping))?;
            if row.length != bytes.len()
                || !digest_matches(bytes, row.source_digest.as_str())
                || standard_count > 64
                || standard_bytes > 4 * 1024 * 1024
            {
                return Err(err(V::InvalidResolvedSourceMapping));
            }
        } else {
            nonstandard += 1;
            let index = content
                .modules()
                .binary_search_by(|candidate| {
                    compare_module(&row.module, candidate.module()).reverse()
                })
                .map_err(|_| err(V::InvalidResolvedSourceMapping))?;
            let admitted = &content.modules()[index];
            if row.relative_path != admitted.path()
                || u64::try_from(row.length).ok() != Some(admitted.length())
                || row.source_digest != *admitted.digest()
            {
                return Err(err(V::InvalidResolvedSourceMapping));
            }
        }
    }
    if nonstandard != content.modules().len() {
        return Err(err(V::InvalidResolvedSourceMapping));
    }
    for source in sources {
        let at = |error: VerificationError| error.at(source_anchor(source));
        let index = inputs
            .source_modules
            .binary_search_by(|row| row.module.cmp(&source.module))
            .map_err(|_| at(err(V::InvalidResolvedSourceMapping)))?;
        let row = &inputs.source_modules[index];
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
            && standard_payload(row, standard_context) != Some(source.snapshot.text().as_bytes())
        {
            return Err(at(err(V::InvalidResolvedSourceMapping)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_lookup_order_matches_canonical_module_bytes() {
        let mut cases = Vec::new();
        for domain in ["A", "A.B", "Z"] {
            for instance in ["0".repeat(64), "f".repeat(64)] {
                for published in [false, true] {
                    let digest = Digest::parse(&instance).unwrap();
                    let (identity, owner) = if published {
                        (
                            ModuleIdentity::Published {
                                instance: instance.clone(),
                                domain: domain.into(),
                            },
                            ModuleOwner::Published { instance: digest },
                        )
                    } else {
                        (
                            ModuleIdentity::Local {
                                instance: instance.clone(),
                                domain: domain.into(),
                            },
                            ModuleOwner::Local { instance: digest },
                        )
                    };
                    let module = ModuleId {
                        owner,
                        domain: domain.into(),
                    };
                    let bytes = rava_source::canonical::encode(
                        &serde_json::to_value(&module).unwrap(),
                        4096,
                    )
                    .unwrap();
                    cases.push((identity, module, bytes));
                }
            }
        }
        for (left, _, left_bytes) in &cases {
            for (_, right, right_bytes) in &cases {
                assert_eq!(compare_module(left, right), left_bytes.cmp(right_bytes));
            }
        }
    }

    #[test]
    fn package_storage_uses_exact_aggregate_byte_boundary() {
        let mut used = PACKAGE_BYTES - 1;
        package_add(&mut used, 1, PACKAGE_BYTES).unwrap();
        let failure = package_add(&mut used, 1, PACKAGE_BYTES).unwrap_err();
        assert_eq!(failure.1.check, V::SourceOwnershipBudgetExceeded);
        assert_eq!(
            failure.1.budget,
            Some((
                "resolved source admission bytes".into(),
                PACKAGE_BYTES,
                PACKAGE_BYTES + 1
            ))
        );
    }
}
