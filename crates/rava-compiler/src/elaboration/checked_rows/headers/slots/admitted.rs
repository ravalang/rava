//! Complete callable validation precedes creation of the private receiving slot.
use super::*;
use crate::elaboration::checked_rows::{
    headers::{
        CallableIdentityRef,
        projection::{AdmittedHeader, HeaderKind, HeaderSignature},
    },
    imports::{ReceivingProjection, ReceivingRowType},
    index::{AdmittedRowType, CheckedFunctionRef},
};
use crate::package::{interface::admission::Budget, local::LinkedSymbols};
use rava_core::source_ownership::{CheckedSourceDeclaration, SnapshotRef, SourceOwnershipTable};
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey};
use std::{cmp::Ordering, mem::size_of};

mod canonical;
mod collect;
mod members;
mod owned;

pub(in crate::elaboration::checked_rows) use collect::{CallableCandidate, CallableCollection};

#[cfg(test)]
pub(in crate::elaboration::checked_rows) fn representative<'a>(
    identity: &CallableIdentityRef<'_, '_>,
    store: &'a CheckedRowStore<'_>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<CheckedFunctionRef<'a>, Diagnostic> {
    members::representative(identity, store, charge)
}

/// Only the charged first-token query produces this immutable scoped witness.
pub(in crate::elaboration::checked_rows) struct PreparedRepresentative<
    'view,
    'header,
    'forms,
    'originals,
> {
    identity: &'view CallableIdentityRef<'header, 'forms>,
    store: &'view CheckedRowStore<'originals>,
    member: CheckedFunctionRef<'view>,
}
impl<'view, 'header, 'forms, 'originals>
    PreparedRepresentative<'view, 'header, 'forms, 'originals>
{
    pub(in crate::elaboration::checked_rows) fn member(&self) -> CheckedFunctionRef<'view> {
        self.member
    }
    fn member_for(
        &self,
        identity: &CallableIdentityRef<'header, 'forms>,
        store: &CheckedRowStore<'originals>,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CheckedFunctionRef<'view>, Diagnostic> {
        charge(3)?;
        if !std::ptr::eq(self.identity, identity) || !std::ptr::eq(self.store, store) {
            return Err(invalid(
                "A prepared representative keeps its exact callable identity and checked store.",
                identity.header().declaration_span(),
            ));
        }
        Ok(self.member)
    }
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows) fn member_for_test(
        &self,
        identity: &CallableIdentityRef<'header, 'forms>,
        store: &CheckedRowStore<'originals>,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<CheckedFunctionRef<'view>, Diagnostic> {
        self.member_for(identity, store, charge)
    }
}

/// The complete caller workspace holds this carrier and the original query.
pub(in crate::elaboration::checked_rows) fn prepare_representative<
    'view,
    'header,
    'forms,
    'originals,
>(
    identity: &'view CallableIdentityRef<'header, 'forms>,
    store: &'view CheckedRowStore<'originals>,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<PreparedRepresentative<'view, 'header, 'forms, 'originals>, Diagnostic> {
    charge(3)?;
    let member = members::representative(identity, store, charge)?;
    Ok(PreparedRepresentative {
        identity,
        store,
        member,
    })
}

pub(in crate::elaboration::checked_rows) fn construction_workspace_bytes() -> usize {
    members::workspace_bytes() + owned::workspace_bytes()
}

pub(in crate::elaboration::checked_rows) fn copied_text(
    value: &str,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<String, Diagnostic> {
    owned::text(value, budget, charge)
}

pub(in crate::elaboration::checked_rows) struct AdmittedCallable {
    signature: Signature,
    slot: ImportedFunctionSlot,
}
impl AdmittedCallable {
    pub(in crate::elaboration::checked_rows) fn ordinal(&self) -> usize {
        self.slot.ordinal
    }
    pub(in crate::elaboration::checked_rows) fn into_parts(
        self,
    ) -> (Signature, ImportedFunctionSlot) {
        (self.signature, self.slot)
    }
}

type Workspace<'a> = (
    Signature,
    ImportedFunctionSlot,
    CheckedOrigin,
    SnapshotRef,
    CheckedFunctionRef<'a>,
    Option<&'a PreparedRepresentative<'a, 'a, 'a, 'a>>,
    &'a CallableIdentityRef<'a, 'a>,
    &'a SourceOwnershipTable,
    &'a ReceivingProjection<'a, 'a, 'a>,
    &'a CheckedRowStore<'a>,
    [&'a Signature; 2],
    [&'a AdmittedHeader<'a>; 2],
    Span,
    [usize; 12],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<AdmittedCallable, Diagnostic>,
    Result<(), Diagnostic>,
);
const ERROR_BYTES: usize = 32 * 1024;
fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>()
        + LinkedSymbols::query_work_metadata_bytes()
        + SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>()
        + canonical::workspace_bytes()
        + members::workspace_bytes()
        + owned::workspace_bytes()
        + ERROR_BYTES
}

/// `signature` backing and every original/preparation/context owner are already
/// in the caller's Budget. Only new slot backing and this wrapper transfer out.
#[cfg(test)]
#[allow(clippy::too_many_arguments)] // Retained ordinary admission oracle uses explicit borrowed authorities.
pub(in crate::elaboration::checked_rows) fn admit_callable(
    signature: Signature,
    identity: &CallableIdentityRef<'_, '_>,
    owners: &SourceOwnershipTable,
    projection: &ReceivingProjection<'_, '_, '_>,
    store: &CheckedRowStore<'_>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<AdmittedCallable, Diagnostic> {
    admit(
        signature, identity, owners, projection, store, None, budget, charge,
    )
}

#[allow(clippy::too_many_arguments)] // The exact first-query witness joins the same borrowed authorities.
pub(in crate::elaboration::checked_rows) fn admit_prepared_callable<
    'view,
    'header,
    'forms,
    'originals,
>(
    signature: Signature,
    identity: &'view CallableIdentityRef<'header, 'forms>,
    owners: &SourceOwnershipTable,
    projection: &ReceivingProjection<'_, '_, '_>,
    store: &'view CheckedRowStore<'originals>,
    prepared: &PreparedRepresentative<'view, 'header, 'forms, 'originals>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<AdmittedCallable, Diagnostic> {
    admit(
        signature,
        identity,
        owners,
        projection,
        store,
        Some(prepared),
        budget,
        charge,
    )
}

#[allow(clippy::too_many_arguments)] // Both paths retain explicit original and receiving authorities.
fn admit<'view, 'header, 'forms, 'originals>(
    signature: Signature,
    identity: &'view CallableIdentityRef<'header, 'forms>,
    owners: &SourceOwnershipTable,
    projection: &ReceivingProjection<'_, '_, '_>,
    store: &'view CheckedRowStore<'originals>,
    prepared: Option<&PreparedRepresentative<'view, 'header, 'forms, 'originals>>,
    budget: &mut Budget,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<AdmittedCallable, Diagnostic> {
    let workspace = workspace_bytes();
    budget.reserve(size_of::<AdmittedCallable>() + workspace)?;
    let at = identity.header().declaration_span();
    charge(8)?;
    if signature.rigids.len() != identity.rigids().len()
        || signature.generic_names.len() != identity.rigids().len()
        || signature.parameters.len() > rava_core::MAX_PARAMETERS
        || signature.effects & !((1u16 << rava_core::EFFECT_NAMES.len()) - 1) != 0
    {
        return Err(invalid(
            "A receiving signature keeps its sealed declared-order generic authority and finite parameters.",
            at,
        ));
    }
    for ((actual, name), expected) in signature
        .rigids
        .iter()
        .zip(&signature.generic_names)
        .zip(identity.rigids())
    {
        charge(3)?;
        if *actual != expected.id
            || LinkedSymbols::compare_text_with_work(name, &expected.name, &mut |count| {
                charge(count)
            })? != Ordering::Equal
        {
            return Err(invalid(
                "Every receiving generic belongs to this exact predeclared callable.",
                expected.span,
            ));
        }
    }
    canonical::receiving(&signature, identity, projection, budget, charge)?;
    let representative = members::validate(&signature, identity, store, prepared, budget, charge)?;
    charge(3)?;
    if !Arc::ptr_eq(
        &signature.origins,
        &representative.function().signature.origins,
    ) {
        return Err(invalid(
            "A receiving signature retains its family's exact representative origins Arc.",
            at,
        ));
    }
    let origin = representative.origin();
    members::join_original(owners, origin, at, charge)?;
    let copied = owned::origin(origin, &signature.rigids, budget, charge)?;
    charge(4)?;
    let slot = ImportedFunctionSlot {
        ordinal: identity.ordinal(),
        family: identity.family().clone(),
        origin: copied,
    };
    budget.release(workspace);
    Ok(AdmittedCallable { signature, slot })
}
