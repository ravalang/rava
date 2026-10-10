//! One admitted original table supplies every local and checked canonical key.
use super::*;
use std::mem::size_of_val;

// The copied view Vec owns only store references. Its header, borrowed slice,
// callback capture/bridge and new Result layout coexist with the row owners.
pub(super) const WORKSPACE: usize = size_of::<Vec<CheckedSourceModule<'_>>>()
    + size_of::<&[CheckedSourceModule<'_>]>()
    + size_of::<&mut PreparedImports<'_, '_>>()
    + size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
    + size_of::<Result<RowOwnership, Diagnostic>>().saturating_sub(size_of::<RowOwnership>())
    + size_of::<Result<(Arc<SourceOwnershipTable>, Arc<LinkedSymbols>), Diagnostic>>();

pub(super) fn collect(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    budget: &mut Budget,
) -> Result<(Arc<SourceOwnershipTable>, Arc<LinkedSymbols>), Diagnostic> {
    let originals = routes.plan().sources();
    let at = budget.span();
    // Core collection checks snapshots, authored declarations and canonical
    // strings. Admit these bounded visits before entering its owner transfer.
    let mut collection_work = 0usize;
    let mut maximum_owner = 0usize;
    for original in originals {
        imports.admit_work(original.declarations.tokens.len() + 1)?;
        let owner_bytes = identity_bytes(original.owner);
        maximum_owner = maximum_owner.max(owner_bytes);
        collection_work = collection_work
            .saturating_add(original.source.text().len().saturating_mul(4))
            .saturating_add(original.declarations.tokens.len().saturating_mul(8));
    }
    for index in 0..imports.source_modules().len() {
        let source = imports.source_modules()[index];
        imports.admit_work(source.declarations().len().saturating_mul(4) + 1)?;
        let owner_bytes = identity_bytes(source.owner());
        maximum_owner = maximum_owner.max(owner_bytes);
        // The checked imported view retains its immutable snapshot's digest.
        // Core still compares Standard payload bytes, while copied records join
        // that exact wrapper/digest instead of hashing the same text twice.
        collection_work = collection_work.saturating_add(source.snapshot().text().len());
        // Core admits the actual imported digest/owner/name copies through the
        // same cursor. The sealed view already owns their validated identities;
        // no enclosing repeated full-key allowance is needed for that copy.
        if matches!(source.owner(), ModuleIdentity::Standard { .. }) {
            collection_work = collection_work.saturating_add(
                rava_stdlib::PAYLOAD_FILES
                    .len()
                    .saturating_mul(owner_bytes + 2),
            );
        }
    }
    let source_count = originals.len() + imports.source_modules().len();
    // Mapping, local preflight and raw hashes retain their enclosing admission.
    // Core meters imported owner/name copies and index visits/comparisons.
    collection_work = collection_work.saturating_add(
        source_count
            .saturating_mul(source_count + routes.plan().originals().row().declared_sources().len())
            .saturating_mul(maximum_owner + 68),
    );
    imports.admit_work(collection_work)?;
    imports.admit_work(imports.source_modules().len().saturating_add(1))?;
    let mut views = budget.vector(imports.source_modules().len())?;
    views.extend_from_slice(imports.source_modules());
    let view_bytes = views.capacity() * size_of::<CheckedSourceModule<'_>>();
    let ownership = RowOwnership::collect_with_work(
        routes,
        &views,
        budget.used() - routes.modules().metadata_bytes() - routes.metadata_bytes(),
        &mut |count| imports.admit_work(count),
    )?;
    // The construction peak coexists with the complete copied view buffer.
    budget.reserve(ownership.peak_metadata_bytes())?;
    budget.release(ownership.peak_metadata_bytes() - ownership.metadata_bytes());
    drop(views);
    budget.release(view_bytes);
    let table = ownership.table().as_ref();
    if table.source_count() != originals.len() + imports.source_modules().len() {
        return Err(invalid(
            at,
            "The original table needs every selected and prepared module.",
        ));
    }
    let before_keys = budget.used();
    let mut keys = budget.vector(table.declaration_count())?;
    for original in originals {
        let source = table
            .module_with_work(original.owner, &mut |count| imports.admit_work(count))?
            .ok_or_else(|| invalid(at, "Each local original needs its admitted module owner."))?;
        let captured = original.source;
        imports.admit_work(12)?;
        if source.snapshot().file() != captured.file()
            || source.snapshot().revision() != captured.revision()
            || !std::ptr::eq(source.snapshot().text(), captured.text())
        {
            return Err(invalid(
                at,
                "Local module keys need their exact captured backing.",
            ));
        }
        for declaration in source.declarations() {
            imports.admit_work(key_bytes(declaration.key()) + 1)?;
            keys.push(declaration.key());
        }
    }
    for index in 0..imports.source_modules().len() {
        let original = imports.source_modules()[index];
        let source = table
            .module_with_work(original.owner(), &mut |count| imports.admit_work(count))?
            .ok_or_else(|| {
                invalid(
                    at,
                    "Each prepared module needs its admitted original owner.",
                )
            })?;
        // Imported wrappers are shared with the admitted completed store. A
        // recaptured equal-byte wrapper supplies a different authority.
        imports.admit_work(8)?;
        if !std::ptr::eq(source.snapshot(), original.snapshot())
            || source.declarations().len() != original.declarations().len()
        {
            return Err(invalid(
                at,
                "Prepared module keys need their exact stored originals.",
            ));
        }
        for (declaration, expected) in source.declarations().zip(original.declarations()) {
            imports.admit_work(key_bytes(expected.key()).saturating_mul(2) + 1)?;
            imports.admit_work(10)?;
            if declaration.key() != expected.key()
                || declaration.declaration_span() != expected.declaration_span()
            {
                return Err(invalid(
                    at,
                    "Prepared declaration keys must match the admitted table.",
                ));
            }
            keys.push(declaration.key());
        }
    }
    if keys.len() != table.declaration_count() {
        return Err(invalid(
            at,
            "The receiving name inventory must cover every original declaration.",
        ));
    }
    let admitted = LinkedSymbols::admit_keys_with_work(
        keys.iter().copied(),
        budget.used(),
        Some(at),
        |count| imports.admit_work(count),
    )?;
    // Candidate/owner/index buffers have dropped inside the constructor. The
    // returned wrapper and destination Arc coexist with this borrowed key Vec.
    budget.reserve(admitted.peak_metadata_bytes())?;
    budget.release(admitted.peak_metadata_bytes() - admitted.metadata_bytes());
    let wrapper_header = size_of_val(&admitted);
    let linked = Arc::new(admitted.into_symbols());
    budget.release(wrapper_header);
    let key_bytes = keys.capacity() * size_of::<&SymbolKey>();
    drop(keys);
    debug_assert_eq!(
        budget.used() - before_keys - linked.metadata_bytes(),
        key_bytes
    );
    budget.release(key_bytes);
    let owners = ownership.into_table();
    budget.release(size_of::<RowOwnership>());
    Ok((owners, linked))
}
