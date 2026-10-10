//! The receiving tables preserve the preparation's exact originals and names.
use super::*;
use crate::{
    elaboration::checked_rows::RowAuthorities,
    package::local::LinkedSymbols,
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_core::source_ownership::{CheckedSourceDeclaration, SourceOwnershipTable};
use rava_source::identity::SymbolKind;
use std::sync::Arc;

const WORKSPACE: usize = size_of::<(&LinkedSymbols, &SourceOwnershipTable)>()
    + size_of::<&mut Work>()
    + size_of::<[usize; 8]>()
    + size_of::<(SymbolKind, String)>()
    + 2 * size_of::<CheckedSourceModule<'static>>()
    + 2 * size_of::<CheckedSourceDeclaration<'static>>()
    + size_of::<OriginalJoinWorkspace<'static>>()
    + size_of::<JoinWorkspace<'static>>()
    + size_of::<GroupedQueryWorkspace<'static>>();

type GroupedQueryWorkspace<'a> = (
    &'a [ModuleRange<'a>],
    &'a [Join<'a>],
    &'a ModuleIdentity,
    &'a SymbolKey,
    &'a ModuleRange<'a>,
    [&'a mut Work; 2],
    [usize; 6],
    Span,
    Result<&'a ModuleRange<'a>, Diagnostic>,
    Result<usize, Diagnostic>,
);

type OriginalJoinWorkspace<'a> = (
    [&'a CheckedSourceDeclaration<'a>; 2],
    &'a mut Work,
    Span,
    [usize; 2],
    Result<(), Diagnostic>,
);

struct JoinedHeader {
    public: bool,
    span: Span,
}
struct Join<'a> {
    key: &'a SymbolKey,
    name: &'a str,
    declaration: CheckedSourceDeclaration<'a>,
    header: Option<JoinedHeader>,
    imported: bool,
    receiving_origin: bool,
}
struct ModuleRange<'a> {
    owner: &'a ModuleIdentity,
    start: usize,
    end: usize,
    imported: bool,
}
type JoinWorkspace<'a> = (
    Vec<ModuleRange<'a>>,
    std::collections::btree_map::Iter<'a, String, DeclarationOrigin>,
    std::collections::btree_map::Iter<'a, (SymbolKind, String), DeclarationOrigin>,
    [ModuleRange<'a>; 2],
    [Option<&'a ModuleRange<'a>>; 2],
    Result<&'a ModuleRange<'a>, Diagnostic>,
    Vec<Join<'a>>,
    Join<'a>,
    Option<JoinedHeader>,
    [&'a SymbolKey; 3],
    [&'a Join<'a>; 3],
    [&'a str; 2],
    [usize; 12],
    [Ordering; 2],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<Option<&'a CommonHeaderRef<'a>>, Diagnostic>,
    Result<usize, Diagnostic>,
    Result<(), Diagnostic>,
);

#[allow(clippy::too_many_arguments)]
pub(super) fn validate(
    originals: &[CommonSource<'_>],
    sources: &[CheckedSourceModule<'_>],
    keys: &[&SymbolKey],
    inventories: &[CommonHeaderInventory<'_>],
    standard: Option<&StandardHeaderInventory<'_>>,
    semantic: &[PreparedHeader<'_>],
    calls: &Calls,
    authorities: &RowAuthorities<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    let at = budget.span();
    let workspace = WORKSPACE
        .saturating_add(LinkedSymbols::query_work_metadata_bytes())
        .saturating_add(SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>());
    budget.reserve(workspace)?;
    if !std::ptr::eq(originals, authorities.originals) {
        return Err(invalid(
            "The receiving row needs the preparation's exact local original slice.",
            at,
        ));
    }
    let Some(Ok(owners)) = &calls.source_ownership else {
        return Err(invalid(
            "The receiving row needs its admitted original ownership Arc.",
            at,
        ));
    };
    let symbols = calls
        .linked_symbols
        .as_ref()
        .ok_or_else(|| invalid("The receiving row needs the prepared canonical names.", at))?;
    let symbol_count = symbols.entry_count();
    work.step(symbol_count)?;
    if let Some(presentation) = &calls.presentation {
        let retained = presentation.retained_dependencies();
        if !Arc::ptr_eq(owners, retained.owners) || !Arc::ptr_eq(symbols, retained.symbols) {
            return Err(invalid(
                "Receiving names and presentation must retain the same original ownership and symbol Arcs.",
                at,
            ));
        }
        authorities.presentation(calls, presentation, at)?;
    }
    work.step(originals.len() + sources.len())?;
    if owners.source_count() != originals.len().saturating_add(sources.len()) {
        return Err(invalid(
            "Receiving ownership must cover exactly its local and prepared imported originals.",
            at,
        ));
    }
    for original in originals {
        work.snapshot_lookup(owners.source_count())?;
        let source = owners
            .snapshot(original.source.file(), original.source.revision())
            .ok_or_else(|| invalid("The local row needs its admitted original snapshot.", at))?;
        work.owners(original.owner, original.owner)?;
        work.step(source.name().len() + original.source.name().len())?;
        work.snapshot_lookup(owners.source_count())?;
        if owners.owner(source.file(), source.revision()) != Some(original.owner)
            || source.name() != original.source.name()
            || !std::ptr::eq(source.text(), original.source.text())
        {
            return Err(invalid(
                "The receiving local row must retain its exact captured snapshot and backing bytes.",
                at,
            ));
        }
    }
    for expected in sources {
        let snapshot = expected.snapshot();
        work.snapshot_lookup(owners.source_count())?;
        let actual = owners
            .snapshot(snapshot.file(), snapshot.revision())
            .ok_or_else(|| {
                invalid(
                    "Every imported module needs its prepared original snapshot.",
                    at,
                )
            })?;
        work.owners(expected.owner(), expected.owner())?;
        work.snapshot_lookup(owners.source_count())?;
        if owners.owner(snapshot.file(), snapshot.revision()) != Some(expected.owner())
            || !std::ptr::eq(actual, snapshot)
        {
            return Err(invalid(
                "Receiving imports must share their prepared snapshot wrappers and original module owners.",
                at,
            ));
        }
        let actual = owners
            .module_with_work(expected.owner(), &mut |count| work.step(count))?
            .ok_or_else(|| {
                invalid(
                    "The receiving imported module needs its prepared declarations.",
                    at,
                )
            })?;
        work.step(actual.declarations().len() + expected.declarations().len())?;
        work.step(8 + actual.content_digest().len() + expected.content_digest().len())?;
        if actual.content_digest() != expected.content_digest()
            || actual.declarations().len() != expected.declarations().len()
        {
            return Err(invalid(
                "Receiving imported module inventories must match the preparation exactly.",
                at,
            ));
        }
    }
    if symbol_count != owners.declaration_count() {
        return Err(invalid(
            "Receiving canonical names must cover the exact admitted declaration inventory.",
            at,
        ));
    }
    let mut joins = budget.vector(symbol_count)?;
    let mut ranges: Vec<ModuleRange<'_>> = budget.vector(owners.source_count())?;
    work.step(inventories.len() + 3)?;
    let mut headers = inventories
        .iter()
        .flat_map(|h| h.declarations())
        .chain(standard.into_iter().flat_map(|h| h.declarations()));
    let header_workspace = std::mem::size_of_val(&headers)
        + size_of::<Option<&CommonHeaderRef<'_>>>()
        + size_of::<usize>();
    budget.reserve(header_workspace)?;
    let mut imported_count = 0usize;
    let mut header_count = 0usize;
    for (ordinal, (name, key)) in symbols.entries().enumerate() {
        work.step(8)?;
        let declaration = owners
            .declaration_at_with_work(ordinal, &mut |n| work.step(n))?
            .ok_or_else(|| {
                invalid(
                    "Every receiving canonical key needs its admitted original declaration.",
                    at,
                )
            })?;
        if LinkedSymbols::compare_key_with_work(declaration.key(), key, &mut |n| work.step(n))?
            != Ordering::Equal
        {
            return Err(invalid(
                "The complete receiving order needs its exact original canonical key.",
                at,
            ));
        }
        let reverse = symbols
            .key_with_work(name, &mut |n| work.step(n))?
            .ok_or_else(|| {
                invalid(
                    "Every receiving spelling needs its exact reverse canonical key.",
                    at,
                )
            })?;
        work.step(1)?;
        if !std::ptr::eq(reverse, key) {
            return Err(invalid(
                "Receiving spelling and canonical key must round-trip exactly.",
                at,
            ));
        }
        work.step(3)?;
        let same_owner = match ranges.last() {
            Some(previous) => {
                LinkedSymbols::compare_owner_with_work(previous.owner, &key.module, &mut |n| {
                    work.step(n)
                })? == Ordering::Equal
            }
            None => false,
        };
        let imported = if same_owner {
            work.step(3)?;
            let range = ranges.last_mut().expect("existing exact owner range");
            range.end = ordinal + 1;
            range.imported
        } else {
            let imported = imported(originals, sources, &key.module, work, at)?;
            work.step(size_of::<ModuleRange>() / size_of::<usize>() + 3)?;
            ranges.push(ModuleRange {
                owner: &key.module,
                start: ordinal,
                end: ordinal + 1,
                imported,
            });
            imported
        };
        let header = if imported {
            imported_count += 1;
            if matches!(key.kind, SymbolKind::Field | SymbolKind::Case) {
                None
            } else {
                work.step(3)?;
                let expected = headers.next().ok_or_else(|| {
                    invalid(
                        "Every imported top-level origin needs its next prepared header.",
                        at,
                    )
                })?;
                work.step(12)?;
                if LinkedSymbols::compare_key_with_work(
                    expected.key(),
                    declaration.key(),
                    &mut |n| work.step(n),
                )? != Ordering::Equal
                    || declaration.declaration_span() != expected.declaration_span()
                {
                    return Err(invalid(
                        "The imported origin must retain its prepared privacy flag and declaration span.",
                        at,
                    ));
                }
                header_count += 1;
                Some(JoinedHeader {
                    public: expected.public(),
                    span: expected.declaration_span(),
                })
            }
        } else {
            None
        };
        work.step(size_of::<Join>() / size_of::<usize>() + 3)?;
        joins.push(Join {
            key,
            name,
            declaration,
            header,
            imported,
            receiving_origin: false,
        });
    }
    work.step(2)?;
    if headers.next().is_some() {
        return Err(invalid(
            "Every prepared header needs its exact receiving origin.",
            at,
        ));
    }
    drop(headers);
    budget.release(header_workspace);
    // LinkedSymbols supplies this complete vector in exact derived-key order.
    // Confirm each adjacent join instead of sorting an already ordered owner.
    for pair in joins.windows(2) {
        work.step(2)?;
        if LinkedSymbols::compare_key_with_work(pair[0].key, pair[1].key, &mut |n| work.step(n))?
            != Ordering::Less
        {
            return Err(invalid(
                "Receiving joins need unique exact canonical-key order.",
                at,
            ));
        }
    }
    work.step(inventories.len() + 4)?;
    let headers = inventories
        .iter()
        .map(|h| h.declarations().len())
        .sum::<usize>()
        + standard.map_or(0, |h| h.declarations().len());
    if imported_count != keys.len() || header_count != headers {
        return Err(invalid(
            "Receiving imported keys and top-level headers need complete one-to-one original joins.",
            at,
        ));
    }
    for expected in sources {
        work.step(1)?;
        if expected.declarations().len() == 0 {
            continue;
        }
        let range = owner_range(&ranges, expected.owner(), work, at)?;
        for declaration in expected.declarations() {
            // Core admission binds every member of this immutable checked
            // module to its owner. Reuse that exact owner join for its members.
            work.step(2)?;
            let actual = &joins[joined_name(&joins, range, declaration.key(), work, at)?];
            if !actual.imported {
                return Err(invalid(
                    "Every prepared declaration needs its imported original join.",
                    at,
                ));
            }
            original_declaration(&actual.declaration, &declaration, work, at)?;
        }
    }
    // Both inventories have canonical-key order and their exact cardinalities
    // matched above. Join each full key once rather than searching it again.
    work.step(1)?;
    let mut next_key = 0usize;
    for actual in &joins {
        work.step(2)?;
        if !actual.imported {
            continue;
        }
        work.step(3)?;
        let key = keys[next_key];
        if LinkedSymbols::compare_key_with_work(actual.key, key, &mut |n| work.step(n))?
            != Ordering::Equal
        {
            return Err(invalid(
                "Prepared keys need the exact ordered imported receiving inventory.",
                at,
            ));
        }
        next_key += 1;
    }
    for (name, origin) in &calls.declarations {
        // A bundled carrier's kernel retains its exact Standard exception.
        if carrier_kernel(name, origin, keys, work)? {
            continue;
        }
        let ordinal = origin_join(&joins, &ranges, origin, work, at)?;
        let original = &joins[ordinal];
        if original.imported {
            if !matches!(
                origin.key.kind,
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
            ) {
                return Err(invalid(
                    "An imported type spelling needs its checked declaration category.",
                    at,
                ));
            }
            receiving_name(original, name, work, at)?;
            work.step(2)?;
            joins[ordinal].receiving_origin = true;
        }
    }
    for ((kind, name), origin) in &calls.symbols {
        let ordinal = origin_join(&joins, &ranges, origin, work, at)?;
        let original = &joins[ordinal];
        if original.imported {
            if *kind != origin.key.kind
                || matches!(
                    kind,
                    SymbolKind::Record
                        | SymbolKind::Variant
                        | SymbolKind::Alias
                        | SymbolKind::Builtin
                        | SymbolKind::Field
                        | SymbolKind::Case
                )
            {
                return Err(invalid(
                    "An imported symbol spelling needs its checked declaration category.",
                    at,
                ));
            }
            receiving_name(original, name, work, at)?;
            work.step(2)?;
            joins[ordinal].receiving_origin = true;
        }
    }
    for origin in calls
        .initializer_origins
        .values()
        .chain(calls.entry_origins.values())
    {
        origin_join(&joins, &ranges, origin, work, at)?;
    }
    for entry in semantic.iter().filter(|entry| entry.form.is_some()) {
        let original = &joins[joined(&joins, &ranges, entry.key, work, at)?];
        work.step(2)?;
        if !original.receiving_origin {
            return Err(invalid(
                "Every prepared semantic header needs its original receiving declaration.",
                at,
            ));
        }
        // Only the complete Calls checks above set this exact join's receipt,
        // after validating the full key, category, privacy and receiving name.
    }
    let bytes = joins.capacity() * size_of::<Join>() + ranges.capacity() * size_of::<ModuleRange>();
    drop(joins);
    drop(ranges);
    budget.release(bytes);
    budget.release(workspace);
    Ok(())
}

pub(super) fn original_declaration(
    actual: &CheckedSourceDeclaration<'_>,
    expected: &CheckedSourceDeclaration<'_>,
    work: &mut Work,
    at: Span,
) -> Result<(), Diagnostic> {
    // Four original Span components, both digest byte walks/lengths, snapshot
    // pointers and comparison control are independent of the exact key search.
    work.step(16 + actual.content_digest().len() + expected.content_digest().len())?;
    if actual.declaration_span() != expected.declaration_span()
        || actual.content_digest() != expected.content_digest()
        || !std::ptr::eq(actual.snapshot(), expected.snapshot())
    {
        return Err(invalid(
            "Receiving imported declarations must retain their exact prepared spans and snapshots.",
            at,
        ));
    }
    Ok(())
}

fn imported(
    originals: &[CommonSource<'_>],
    sources: &[CheckedSourceModule<'_>],
    owner: &ModuleIdentity,
    work: &mut Work,
    at: Span,
) -> Result<bool, Diagnostic> {
    if work::find(sources, |source| {
        work.owners(source.owner(), owner)?;
        Ok(source.owner().cmp(owner))
    })?
    .is_some()
    {
        return Ok(true);
    }
    for original in originals {
        work.owners(original.owner, owner)?;
        if original.owner == owner {
            return Ok(false);
        }
    }
    Err(invalid(
        "A receiving origin must belong to its exact local row or prepared imported inventory.",
        at,
    ))
}
fn joined(
    joins: &[Join<'_>],
    ranges: &[ModuleRange<'_>],
    key: &SymbolKey,
    work: &mut Work,
    at: Span,
) -> Result<usize, Diagnostic> {
    let range = owner_range(ranges, &key.module, work, at)?;
    joined_name(joins, range, key, work, at)
}
fn owner_range<'ranges, 'owner>(
    ranges: &'ranges [ModuleRange<'owner>],
    owner: &ModuleIdentity,
    work: &mut Work,
    at: Span,
) -> Result<&'ranges ModuleRange<'owner>, Diagnostic> {
    work.step(2)?;
    let (mut start, mut end) = (0, ranges.len());
    let mut matched = None;
    while start < end {
        work.step(5)?;
        let middle = start + (end - start) / 2;
        match LinkedSymbols::compare_owner_with_work(ranges[middle].owner, owner, &mut |n| {
            work.step(n)
        })? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => {
                matched = Some(&ranges[middle]);
                break;
            }
        }
    }
    matched.ok_or_else(|| invalid("Every receiving origin needs its exact original owner.", at))
}
fn joined_name(
    joins: &[Join<'_>],
    range: &ModuleRange<'_>,
    key: &SymbolKey,
    work: &mut Work,
    at: Span,
) -> Result<usize, Diagnostic> {
    work.step(2)?;
    let (mut start, mut end) = (range.start, range.end);
    while start < end {
        work.step(5)?;
        let middle = start + (end - start) / 2;
        match LinkedSymbols::compare_key_name_with_work(joins[middle].key, key, &mut |n| {
            work.step(n)
        })? {
            Ordering::Less => start = middle + 1,
            Ordering::Greater => end = middle,
            Ordering::Equal => return Ok(middle),
        }
    }
    Err(invalid(
        "Every receiving origin needs its admitted exact original join.",
        at,
    ))
}
fn origin_join(
    joins: &[Join<'_>],
    ranges: &[ModuleRange<'_>],
    origin: &DeclarationOrigin,
    work: &mut Work,
    at: Span,
) -> Result<usize, Diagnostic> {
    let ordinal = joined(joins, ranges, &origin.key, work, at)?;
    let original = &joins[ordinal];
    if original.imported {
        let header = original.header.as_ref().ok_or_else(|| {
            invalid(
                "An imported origin must name its admitted original top-level declaration.",
                at,
            )
        })?;
        // joined compared this caller's full owner/kind/name against the
        // immutable key already joined to the prepared header above.
        work.step(12)?;
        if header.public != origin.public || header.span != original.declaration.declaration_span()
        {
            return Err(invalid(
                "The imported origin must retain its prepared privacy flag and declaration span.",
                at,
            ));
        }
    }
    Ok(ordinal)
}
fn receiving_name(
    original: &Join<'_>,
    name: &str,
    work: &mut Work,
    at: Span,
) -> Result<(), Diagnostic> {
    if LinkedSymbols::compare_text_with_work(original.name, name, &mut |n| work.step(n))?
        != Ordering::Equal
    {
        return Err(invalid(
            "An imported declaration must use its single receiving spelling.",
            at,
        ));
    }
    Ok(())
}
fn carrier_kernel(
    name: &str,
    origin: &DeclarationOrigin,
    keys: &[&SymbolKey],
    work: &mut Work,
) -> Result<bool, Diagnostic> {
    let mut found = None;
    for carrier in rava_core::standard::CARRIERS {
        if LinkedSymbols::compare_text_with_work(
            name,
            crate::standard_intrinsics::kernel_binding(carrier),
            &mut |n| work.step(n),
        )? == Ordering::Equal
        {
            found = Some(carrier);
            break;
        }
    }
    let Some(carrier) = found else {
        return Ok(false);
    };
    work.keys(&origin.key, &origin.key)?;
    if origin.public
        || origin.key.kind != SymbolKind::Builtin
        || origin.key.name != [carrier.kernel]
        || !matches!(&origin.key.module, ModuleIdentity::Standard { bundle_digest, domain }
            if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == carrier.domain)
    {
        return Ok(false);
    }
    for key in keys {
        work.keys(key, &origin.key)?;
        if key.module == origin.key.module
            && key.kind == SymbolKind::Alias
            && key.name == [carrier.alias]
        {
            return Ok(true);
        }
    }
    Ok(false)
}
