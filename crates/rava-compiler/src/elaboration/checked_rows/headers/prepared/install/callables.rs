//! Complete bodyless callable candidates use one preparation cursor and owner set.
use super::*;
use crate::elaboration::{
    Requirement, Signature,
    checked_rows::{
        headers::slots::{
            AdmittedCallable, CallableCandidate, CallableCollection, PreparedRepresentative,
            admit_prepared_callable, construction_workspace_bytes, copied_text,
            prepare_representative,
        },
        imports::{ReboundRowType, ReceivingProjection},
        index::CheckedFunctionRef,
    },
};
use rava_core::source_ownership::SourceOwnershipTable;

type Workspace<'a> = (
    &'a Identities<'a, 'a>,
    &'a TypeRebinding<'a, 'a>,
    &'a Calls,
    &'a SourceOwnershipTable,
    &'a CheckedRowStore<'a>,
    &'a mut Budget,
    &'a mut Work,
    super::authority::CallableIdentityRef<'a, 'a>,
    CheckedFunctionRef<'a>,
    PreparedRepresentative<'a, 'a, 'a, 'a>,
    ReceivingProjection<'a, 'a, 'a>,
    Signature,
    Arc<crate::elaboration::SignatureOrigins>,
    (String, Ty),
    (Ty, Requirement),
    String,
    Ty,
    ReboundRowType,
    (Ty, usize, usize),
    Vec<(String, Ty)>,
    Vec<usize>,
    Vec<String>,
    Vec<(Ty, Requirement)>,
    Span,
    [usize; 12],
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<AdmittedCallable, Diagnostic>,
    Result<CallableCandidate, Diagnostic>,
    Result<Signature, Diagnostic>,
    Result<ReboundRowType, Diagnostic>,
    Result<PreparedRepresentative<'a, 'a, 'a, 'a>, Diagnostic>,
);

pub(in crate::elaboration::checked_rows::headers::prepared) fn workspace_bytes() -> usize {
    size_of::<Workspace<'_>>()
        + AdmittedHeader::type_query_workspace_bytes()
        + callable_identity_workspace_bytes()
        + construction_workspace_bytes()
        + LinkedSymbols::query_work_metadata_bytes()
        + SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>()
        + 32 * 1024 // Bounded reference/mismatch diagnostic publication backing.
}

pub(in crate::elaboration::checked_rows::headers::prepared) fn callables(
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    calls: &Calls,
    store: &CheckedRowStore<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<CallableCandidate, Diagnostic> {
    work.step(identities.rows.len().saturating_add(5))?;
    let count = identities
        .rows
        .iter()
        .filter(|row| row.ordinal.is_some())
        .count();
    let first = identities.next_ordinal.checked_sub(count).ok_or_else(|| {
        invalid(
            "A callable candidate keeps its complete predeclared ordinal interval.",
            budget.span(),
        )
    })?;
    let mut collection =
        CallableCollection::new(first, count, workspace_bytes(), budget, &mut |count| {
            work.step(count)
        })?;
    work.step(2)?;
    let owners = calls.source_ownership()?.ok_or_else(|| {
        invalid(
            "A receiving callable needs the admitted original ownership table.",
            budget.span(),
        )
    })?;
    // One borrowed-name index owner serves every signature in this operation.
    let projection = context
        .receiving_projection(budget.span(), budget.used(), &mut |count| work.step(count))?;
    budget.reserve(projection.peak_metadata_bytes())?;
    budget.release(projection.peak_metadata_bytes() - projection.metadata_bytes());
    for index in 0..identities.rows.len() {
        let Some(identity) =
            identities.callable_identity(index, budget.span(), &mut |count| work.step(count))?
        else {
            continue;
        };
        let representative =
            prepare_representative(&identity, store, &mut |count| work.step(count))?;
        let signature = signature(&identity, context, representative.member(), budget, work)?;
        let callable = admit_prepared_callable(
            signature,
            &identity,
            owners,
            &projection,
            store,
            &representative,
            budget,
            &mut |count| work.step(count),
        )?;
        collection.push(callable, budget, &mut |count| work.step(count))?;
    }
    let bytes = projection.metadata_bytes();
    drop(projection);
    budget.release(bytes);
    collection.finish(budget, &mut |count| work.step(count))
}

fn signature(
    identity: &super::authority::CallableIdentityRef<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    member: CheckedFunctionRef<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Signature, Diagnostic> {
    let header = identity.header();
    let at = header.declaration_span();
    let original = &member.function().signature;
    work.step(8)?;
    if member.origin().declaration_span != at
        || matches!(header.kind(), HeaderKind::Function(prepared) if !std::ptr::eq(prepared.origins, original.origins.as_ref()))
    {
        return Err(invalid(
            "A receiving signature retains its exact prepared representative and origins.",
            at,
        ));
    }
    let mut rigids = budget.vector(identity.rigids().len())?;
    let mut generic_names = budget.vector(identity.rigids().len())?;
    for rigid in identity.rigids() {
        work.step(2)?;
        rigids.push(rigid.id);
        generic_names.push(copied_text(&rigid.name, budget, &mut |count| {
            work.step(count)
        })?);
    }
    let (parameters, result, effects, constraints) = match header.kind() {
        HeaderKind::Function(prepared) => {
            work.step(5)?;
            let mut parameters = budget.vector(prepared.parameters.len())?;
            for parameter in &prepared.parameters {
                work.step(3)?;
                work.tree_name_lookup(prepared.origins.parameters.len(), parameter.label)?;
                let span = prepared
                    .origins
                    .parameters
                    .get(parameter.label)
                    .copied()
                    .unwrap_or(at);
                let label = copied_text(parameter.label, budget, &mut |count| work.step(count))?;
                let ty = rebind(&parameter.ty, identity, context, span, budget, work)?;
                parameters.push((label, ty));
            }
            work.step(2)?;
            let result = rebind(
                &prepared.result,
                identity,
                context,
                prepared.origins.result.unwrap_or(at),
                budget,
                work,
            )?;
            let mut constraints = budget.vector(prepared.constraints.len())?;
            for (index, (ty, requirement)) in prepared.constraints.iter().enumerate() {
                work.step(4)?;
                let span = prepared
                    .origins
                    .constraints
                    .get(index)
                    .copied()
                    .unwrap_or(at);
                constraints.push((
                    rebind(ty, identity, context, span, budget, work)?,
                    *requirement,
                ));
            }
            (parameters, result, prepared.effects, constraints)
        }
        HeaderKind::Rule(rule) => {
            work.step(3)?;
            let mut parameters = budget.vector(1)?;
            parameters.push((
                copied_text("value", budget, &mut |count| work.step(count))?,
                rebind(&rule.subject, identity, context, at, budget, work)?,
            ));
            (parameters, Ty::Bool, 0, budget.vector(0)?)
        }
        HeaderKind::Constant(ty) => {
            work.step(2)?;
            (
                budget.vector(0)?,
                rebind(ty, identity, context, at, budget, work)?,
                0,
                budget.vector(0)?,
            )
        }
        _ => {
            return Err(invalid(
                "A sealed callable has its function, rule or initializer header.",
                at,
            ));
        }
    };
    work.step(4)?;
    Ok(Signature {
        parameters,
        result,
        effects,
        rigids,
        generic_names,
        constraints,
        origins: Arc::clone(&original.origins),
    })
}

#[cfg(test)]
pub(in crate::elaboration::checked_rows::headers::prepared) fn signature_for_test(
    identity: &super::authority::CallableIdentityRef<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    store: &CheckedRowStore<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Signature, Diagnostic> {
    let member = crate::elaboration::checked_rows::headers::slots::representative(
        identity,
        store,
        &mut |count| work.step(count),
    )?;
    signature(identity, context, member, budget, work)
}

fn rebind(
    form: &InlineType,
    identity: &super::authority::CallableIdentityRef<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Ty, Diagnostic> {
    let admitted = identity
        .header()
        .admitted_type(form, at, &mut |count| work.step(count))?;
    let result = context.rebind_admitted_with_work(
        admitted,
        identity.header().key(),
        identity.parameters(),
        at,
        budget.used(),
        &mut |count| work.step(count),
    )?;
    budget.reserve(result.peak_metadata_bytes())?;
    budget.release(result.peak_metadata_bytes() - result.metadata_bytes());
    let (value, _, _) = result.into_parts();
    // The owned Ty and its copied rigid-name backing move into the admitted
    // signature field; the temporary result header leaves the live receipt.
    budget.release(size_of::<ReboundRowType>());
    Ok(value)
}
