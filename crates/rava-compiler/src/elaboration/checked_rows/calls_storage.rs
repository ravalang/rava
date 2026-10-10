//! Owned linker attestations; source and route authorities remain caller-owned.
use super::storage::RetainedSize;
use crate::{
    elaboration::presentation::NamePresentation,
    standard_intrinsics::{Calls, DeclarationOrigin, StandardIntrinsic},
};
use rava_source::{
    Diagnostic,
    identity::{ModuleIdentity, SymbolKey},
};
use std::{collections::BTreeMap, mem::size_of};

/// Newly collected Local originals retain shallow Arc snapshot wrappers. Shared
/// imported modules stay charged under their completed checked-store owners.
pub(super) fn add_original_wrappers(
    calls: &Calls,
    originals: &[crate::package::interface::common::CommonSource<'_>],
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    let Some(table) = calls.source_ownership()? else {
        return Ok(());
    };
    for original in originals {
        if !matches!(original.owner, ModuleIdentity::Local { .. }) {
            continue;
        }
        let snapshot = table
            .snapshot(original.source.file(), original.source.revision())
            .ok_or_else(|| {
                crate::elaboration::interface_concepts::reference_failure(
                    "checked original snapshot",
                    "The local wrapper needs its admitted captured snapshot.",
                    original.source.span(0..0).expect("original span"),
                )
            })?;
        if !std::ptr::eq(snapshot, original.source) {
            size.add(size_of::<rava_source::SourceSnapshot>() + 2 * size_of::<usize>())?;
        }
    }
    Ok(())
}

/// The containing Checker already accounts for the inline Calls header.
pub(super) fn add_calls(
    calls: &Calls,
    size: &mut RetainedSize<'_>,
    presentation_inputs: &dyn Fn(&NamePresentation) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let Calls {
        // An inline value inside the header the Checker already counts.
        profile: _,
        test_registration: _,
        linked_symbols,
        presentation,
        entries,
        adapter_calls,
        adapter_bridges,
        declarations,
        symbols,
        initializer_origins,
        entry_origins,
        source_ownership,
    } = calls;
    if let Some(Err(diagnostic)) = source_ownership {
        return Err(diagnostic.clone());
    }
    if let Some(presentation) = presentation {
        // This check joins graph/import authorities and the presentation's
        // shared symbol/owner tables to the same caller and Calls allocations.
        presentation_inputs(presentation)?;
    }
    if let Some(symbols) = linked_symbols {
        // These existing receipts include their Arc counters already.
        size.shared_receipt(symbols, symbols.metadata_bytes() - 2 * size_of::<usize>())?;
    }
    if let Some(presentation) = presentation {
        size.shared_receipt(
            presentation,
            presentation.metadata_bytes() - 2 * size_of::<usize>(),
        )?;
    }
    if let Some(Ok(owners)) = source_ownership {
        // Ownership-table receipts exclude the Arc counters and snapshot bytes.
        size.shared_receipt(owners, owners.metadata_bytes())?;
    }
    size.vector(entries)?;
    for (_, intrinsic) in entries {
        add_intrinsic(intrinsic, size)?;
    }
    size.vector(adapter_calls)?;
    for (_, bridge) in adapter_calls {
        add_bridge(bridge, size)?;
    }
    size.vector(adapter_bridges)?;
    for bridge in adapter_bridges {
        add_bridge(bridge, size)?;
    }
    add_origins(declarations, size)?;
    size.map(symbols)?;
    for ((_, name), origin) in symbols {
        size.text(name)?;
        add_origin(origin, size)?;
    }
    add_origins(initializer_origins, size)?;
    add_origins(entry_origins, size)
}
pub(super) fn add_bridge(
    bridge: &crate::standard_intrinsics::AdapterBridge,
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    let crate::standard_intrinsics::AdapterBridge {
        adapter: _,
        operation: _,
        owner,
        path,
        adapter_key,
        key,
        binding,
        parameters,
        result,
        callback_policy: _,
        origin: _,
    } = bridge;
    match owner {
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            size.text(instance)?;
            size.text(domain)?;
        }
        _ => {}
    }
    size.text(path)?;
    size.text(adapter_key)?;
    size.text(key)?;
    size.text(binding)?;
    size.vector(parameters)?;
    for (label, ty) in parameters {
        size.text(label)?;
        super::syntax_storage::add_type(ty, size)?;
    }
    super::syntax_storage::add_type(result, size)
}
fn add_origins(
    origins: &BTreeMap<String, DeclarationOrigin>,
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    size.map(origins)?;
    for (name, origin) in origins {
        size.text(name)?;
        add_origin(origin, size)?;
    }
    Ok(())
}
fn add_origin(origin: &DeclarationOrigin, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    let DeclarationOrigin { key, public: _ } = origin;
    add_key(key, size)
}
/// Count heap storage; its containing allocation accounts for the key header.
pub(super) fn add_key(key: &SymbolKey, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    let SymbolKey {
        module,
        kind: _,
        name,
    } = key;
    match module {
        ModuleIdentity::Project { domain } => size.text(domain)?,
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            size.text(instance)?;
            size.text(domain)?;
        }
        ModuleIdentity::Standalone { domain } => {
            if let Some(domain) = domain {
                size.text(domain)?;
            }
        }
        ModuleIdentity::Core { catalog_digest } => size.text(catalog_digest)?,
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => {
            size.text(bundle_digest)?;
            size.text(domain)?;
        }
    }
    size.vector(name)?;
    for part in name {
        size.text(part)?;
    }
    Ok(())
}
/// Count owned provenance strings; the operation is an inline enum.
pub(super) fn add_intrinsic(
    intrinsic: &StandardIntrinsic,
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    let StandardIntrinsic {
        operation: _,
        bundle_digest,
        source_digest,
        domain,
    } = intrinsic;
    size.text(bundle_digest)?;
    size.text(source_digest)?;
    size.text(domain)
}

#[cfg(test)]
mod tests;
