//! Every alternative joins its own completed owner and original declaration.
use super::*;
use crate::elaboration::checked_rows::{
    index::CheckedRowIndex,
    store::{FamilyOwner, FunctionOwner},
};

fn borrowed<'a>(
    member: CheckedFunctionRef<'a>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<&'a BTreeSet<String>, Diagnostic> {
    charge(4 + usize::BITS as usize)?;
    let checker = member.view().checker();
    let name = &member.function().name;
    let comparisons =
        crate::package::interface::admission::btree_comparisons(checker.borrowed_parameters.len());
    charge(comparisons.saturating_mul(name.len().saturating_mul(2).saturating_add(2)))?;
    member.borrowed_parameters()
}

pub(super) fn representative<'a>(
    identity: &CallableIdentityRef<'_, '_>,
    store: &'a CheckedRowStore<'_>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedFunctionRef<'a>, Diagnostic> {
    let at = identity.header().declaration_span();
    charge(5)?;
    let members = store.members(identity.family(), at)?;
    let first = members
        .first()
        .ok_or_else(|| invalid("A callable family needs its completed representative.", at))?;
    store.function_with_work(first, at, charge)
}

pub(super) fn validate<'store, 'header, 'forms, 'originals>(
    receiving: &Signature,
    identity: &CallableIdentityRef<'header, 'forms>,
    store: &'store CheckedRowStore<'originals>,
    prepared: Option<&PreparedRepresentative<'store, 'header, 'forms, 'originals>>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedFunctionRef<'store>, Diagnostic> {
    let at = identity.header().declaration_span();
    charge(5)?;
    let members = store.members(identity.family(), at)?;
    let local = match &identity.family().owner {
        FamilyOwner::Local(dependency) => {
            charge(3)?;
            let rows = store.dependency_rows(dependency, at)?;
            if rows.len() != members.len() {
                return Err(invalid(
                    "A callable family retains every completed alternative exactly once.",
                    at,
                ));
            }
            Some(rows)
        }
        FamilyOwner::Standard(_) => {
            if members.len() != 1 {
                return Err(invalid(
                    "A captured Standard callable has one concrete checked implementation.",
                    at,
                ));
            }
            None
        }
    };
    let first = members
        .first()
        .ok_or_else(|| invalid("A callable family needs its completed representative.", at))?;
    let representative = match prepared {
        Some(prepared) => prepared.member_for(identity, store, charge)?,
        None => store.function_with_work(first, at, charge)?,
    };
    let expected_borrowed = borrowed(representative, charge)?;
    for (index, token) in members.iter().enumerate() {
        charge(4)?;
        // The first token is the exact immutable token resolved above. Reuse
        // that checked view; every later member needs its own charged lookup.
        let actual = if index == 0 {
            representative
        } else {
            store.function_with_work(token, at, charge)?
        };
        match (&identity.family().owner, &token.owner, local) {
            (FamilyOwner::Local(_), FunctionOwner::Local(_), Some(rows)) => {
                charge(5)?;
                let expected = &rows[index];
                let row = store.row(expected, at)?;
                charge(2)?;
                if !std::ptr::eq(row.view().checker(), actual.view().checker()) {
                    return Err(invalid(
                        "A callable member uses its exact completed checker.",
                        at,
                    ));
                }
                if row.function_with_work(
                    identity.header().key(),
                    &actual.origin().derivation,
                    charge,
                )? != Some(actual)
                {
                    return Err(invalid(
                        "A callable member needs its exact declaration and derivation membership.",
                        at,
                    ));
                }
            }
            (FamilyOwner::Standard(expected), FunctionOwner::Standard(actual), None) => {
                charge(3)?;
                if !Arc::ptr_eq(&expected.token, &actual.token) {
                    return Err(invalid(
                        "A Standard callable member retains the exact captured Standard owner.",
                        at,
                    ));
                }
            }
            _ => {
                return Err(invalid(
                    "A callable family preserves its Local or Standard owner variant.",
                    at,
                ));
            }
        }
        let origin = actual.origin();
        let derivation = match identity.header().kind() {
            HeaderKind::Constant(_) => SourceDerivation::SourceLowering { ordinal: 0 },
            _ => SourceDerivation::Body,
        };
        charge(6)?;
        if origin.derivation != derivation
            || LinkedSymbols::compare_key_with_work(
                &origin.declaration,
                identity.header().key(),
                &mut |count| charge(count),
            )? != Ordering::Equal
        {
            return Err(invalid(
                "A callable member keeps its prepared canonical declaration and allowed derivation.",
                origin.declaration_span,
            ));
        }
        let checker = actual.view().checker();
        charge(2)?;
        let owners = checker
            .standard_intrinsics
            .source_ownership()?
            .ok_or_else(|| {
                invalid(
                    "A callable member retains its admitted original source ownership.",
                    origin.declaration_span,
                )
            })?;
        join_original(owners, origin, origin.declaration_span, charge)?;
        let signature = &actual.function().signature;
        charge(4 + 2 * signature.rigids.len())?;
        if origin.rigids != signature.rigids
            || signature.rigids.len() != identity.rigids().len()
            || signature.generic_names.len() != identity.rigids().len()
        {
            return Err(invalid(
                "A callable member keeps its successful declared-order generic identities.",
                origin.declaration_span,
            ));
        }
        for (offset, rigid) in signature.rigids.iter().enumerate() {
            charge(4 + usize::BITS as usize)?;
            let comparisons = crate::package::interface::admission::btree_comparisons(
                checker.generic_origins.len(),
            );
            charge(2 * comparisons)?;
            let span = checker.generic_origins.get(rigid).copied().ok_or_else(|| {
                invalid(
                    "Every callable generic retains its original declaration span.",
                    origin.declaration_span,
                )
            })?;
            charge(12)?;
            let whole = origin.declaration_span;
            if span.file() != whole.file()
                || span.revision() != whole.revision()
                || span.range().start < whole.range().start
                || span.range().end > whole.range().end
                || index == 0 && span != identity.rigids()[offset].span
            {
                return Err(invalid(
                    "A callable generic span belongs to its own admitted original declaration.",
                    span,
                ));
            }
        }
        if index == 0 {
            charge(8)?;
            if origin.declaration_span != at || !Arc::ptr_eq(&receiving.origins, &signature.origins)
            {
                return Err(invalid(
                    "The prepared representative supplies the exact receiving origins and declaration span.",
                    at,
                ));
            }
            if let HeaderKind::Function(prepared) = identity.header().kind()
                && !std::ptr::eq(prepared.origins, signature.origins.as_ref())
            {
                return Err(invalid(
                    "The prepared signature borrows its representative's exact origin record.",
                    at,
                ));
            }
        }
        let actual_borrowed = if index == 0 {
            expected_borrowed
        } else {
            borrowed(actual, charge)?
        };
        charge(3)?;
        if expected_borrowed.len() != actual_borrowed.len() {
            return Err(invalid(
                "Every callable alternative retains the agreed borrowing labels.",
                origin.declaration_span,
            ));
        }
        for (left, right) in expected_borrowed.iter().zip(actual_borrowed) {
            if LinkedSymbols::compare_text_with_work(left, right, &mut |count| charge(count))?
                != Ordering::Equal
            {
                return Err(invalid(
                    "Every callable alternative retains the agreed borrowing labels.",
                    origin.declaration_span,
                ));
            }
        }
        if let Some(component) = canonical::original(actual, identity, budget, charge)? {
            charge(3_000)?;
            let left = local.map(|rows| store.row(&rows[0], at)).transpose()?;
            let right = local.map(|rows| store.row(&rows[index], at)).transpose()?;
            return Err(crate::package::diagnostics::interface_mismatch(
                clipped(
                    identity
                        .header()
                        .key()
                        .name
                        .last()
                        .map_or("operation", String::as_str),
                    512,
                ),
                clipped(
                    left.as_ref()
                        .and_then(CheckedRowIndex::row_name)
                        .unwrap_or("fixed source"),
                    128,
                ),
                clipped(
                    right
                        .as_ref()
                        .and_then(CheckedRowIndex::row_name)
                        .unwrap_or("fixed source"),
                    128,
                ),
                component,
                "the prepared canonical signature",
                "a different checked signature",
                representative.origin().declaration_span,
                origin.declaration_span,
            ));
        }
    }
    Ok(representative)
}
fn clipped(value: &str, maximum: usize) -> &str {
    let mut end = value.len().min(maximum);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}
pub(super) fn join_original(
    owners: &SourceOwnershipTable,
    origin: &CheckedOrigin,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    let original = owners
        .declaration_with_work(&origin.declaration, &mut |count| charge(count))?
        .ok_or_else(|| {
            invalid(
                "A callable needs its own exact admitted original declaration.",
                at,
            )
        })?;
    charge(18)?;
    let digest = original.content_digest();
    charge(
        digest
            .len()
            .saturating_add(origin.source.content_digest.len())
            .saturating_add(2),
    )?;
    if original.kind() != origin.declaration.kind
        || original.declaration_span() != origin.declaration_span
        || original.snapshot().file() != origin.source.file
        || original.snapshot().revision() != origin.source.revision
        || digest != origin.source.content_digest
    {
        return Err(invalid(
            "A callable retains its own original key, snapshot and declaration span.",
            at,
        ));
    }
    // The charged declaration lookup already compared the complete original key.
    Ok(())
}
type Workspace<'a> = (
    [&'a CheckedOrigin; 2],
    [&'a Signature; 2],
    [&'a BTreeSet<String>; 2],
    [CheckedFunctionRef<'a>; 2],
    Option<&'a PreparedRepresentative<'a, 'a, 'a, 'a>>,
    [CheckedRowIndex<'a, 'a>; 2],
    CheckedSourceDeclaration<'a>,
    Option<CheckedRowIndex<'a, 'a>>,
    Result<CheckedRowIndex<'a, 'a>, Diagnostic>,
    Result<CheckedFunctionRef<'a>, Diagnostic>,
    Result<CheckedSourceDeclaration<'a>, Diagnostic>,
    Result<Option<&'static str>, Diagnostic>,
    Span,
    [usize; 12],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
);
pub(super) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>() + CheckedRowStore::function_query_workspace_bytes()
}
