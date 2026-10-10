//! Owned nominal layouts retain the checked form and its original provenance.
use super::super::super::{
    projection::{HeaderComparison, HeaderMembers, HeaderNominal},
    state::ImportedNominal,
};
use super::*;
use crate::elaboration::{
    checked_rows::{imports::ReboundRowType, storage::RetainedSize},
    concepts::{
        CheckedComparison, CheckedConcept, CheckedField, CheckedMembers, CheckedSelection,
        DerivedPrerequisites,
    },
};
use std::collections::BTreeSet;
pub(in crate::elaboration::checked_rows::headers::prepared) mod additional;

pub(in crate::elaboration::checked_rows::headers::prepared) struct OwnedNominals {
    pub(in crate::elaboration::checked_rows::headers::prepared) values: Vec<ImportedNominal>,
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows::headers::prepared) metadata_bytes: usize,
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows::headers::prepared) peak_metadata_bytes: usize,
}

// Each partly built concept, selection and converted type remains admitted
// beside the exact vector/box destination until its consuming move finishes.
const WORKSPACE: usize = size_of::<Budget>()
    + AdmittedHeader::type_query_workspace_bytes()
    + size_of::<Work>()
    + size_of::<ImportedNominal>()
    + size_of::<CheckedConcept>()
    + size_of::<CheckedSelection>()
    + size_of::<CheckedField>()
    + size_of::<(String, Option<Ty>, Span)>()
    + size_of::<ReboundRowType>()
    + size_of::<(Ty, usize, usize)>()
    + 2 * size_of::<SymbolKey>()
    + size_of::<DerivedPrerequisites>()
    + size_of::<RetainedSize<'static>>()
    + 3 * size_of::<Vec<usize>>()
    + 16 * size_of::<usize>();

pub(in crate::elaboration::checked_rows::headers::prepared) fn nominals(
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<OwnedNominals, Diagnostic> {
    #[cfg(test)]
    let before = budget.used();
    budget.reserve(size_of::<OwnedNominals>() + WORKSPACE)?;
    work.step(identities.rows.len())?;
    let count = identities
        .rows
        .iter()
        .filter(|row| matches!(row.header.kind(), HeaderKind::Nominal(_)))
        .count();
    let mut values = budget.vector(count)?;
    for row in &identities.rows {
        work.step(1)?;
        let HeaderKind::Nominal(header) = row.header.kind() else {
            continue;
        };
        let mut parameters = budget.vector(row.parameters.len())?;
        let mut generics = budget.vector(row.parameters.len())?;
        for generic in &identities.rigids[row.parameters.clone()] {
            work.step(1 + generic.name.len())?;
            budget.reserve(2 * size_of::<usize>() + generic.name.len())?;
            generics.push(ReceivingRigid {
                id: generic.id,
                name: Arc::from(generic.name.as_ref()),
                span: generic.span,
            });
            parameters.push(generic.id);
        }
        let members = members(header, row, identities, context, budget, work)?;
        let comparison = comparison(header, row, identities, context, budget, work)?;
        let comparison_safe = prerequisites(
            &header.comparison_safe.arguments,
            header.comparison_safe.impossible,
            row.parameters.len(),
            row.header.declaration_span(),
            budget,
            work,
        )?;
        values.push(ImportedNominal {
            name: text(row.name, budget, work)?,
            public: row.header.public(),
            name_span: row.header.name_span(),
            generics,
            concept: CheckedConcept {
                declaration: key(row.header.key(), budget, work)?,
                declaration_span: row.header.declaration_span(),
                representation: header.representation,
                parameters,
                members,
                construction: header.construction,
                comparison,
                comparison_safe,
            },
        });
    }
    work::sort(&mut values, |left, right| {
        work.step(1 + left.name.len() + right.name.len())?;
        Ok(left.name.cmp(&right.name))
    })?;
    for pair in values.windows(2) {
        work.step(1 + pair[0].name.len() + pair[1].name.len())?;
        if pair[0].name == pair[1].name {
            return Err(invalid(
                "Every imported nominal needs one receiving name.",
                pair[1].name_span,
            ));
        }
    }
    budget.release(WORKSPACE);
    Ok(OwnedNominals {
        values,
        #[cfg(test)]
        metadata_bytes: budget.used() - before,
        #[cfg(test)]
        peak_metadata_bytes: budget.peak().saturating_sub(before),
    })
}

fn members(
    header: &HeaderNominal<'_>,
    row: &Identity<'_, '_>,
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<CheckedMembers, Diagnostic> {
    match &header.members {
        HeaderMembers::Record(fields) => {
            let mut values = budget.vector(fields.len())?;
            for field in fields {
                work.step(1)?;
                values.push(CheckedField {
                    name: text(field.name, budget, work)?,
                    ty: rebind(
                        &field.ty,
                        row,
                        identities,
                        context,
                        field.source,
                        budget,
                        work,
                    )?,
                    access: field.access,
                    source: field.source,
                    modifier: field.modifier,
                });
            }
            Ok(CheckedMembers::Record(values))
        }
        HeaderMembers::Variant(cases) => {
            let mut values = budget.vector(cases.len())?;
            for case in cases {
                work.step(1)?;
                values.push((
                    text(case.name, budget, work)?,
                    case.payload
                        .as_ref()
                        .map(|value| {
                            rebind(value, row, identities, context, case.source, budget, work)
                        })
                        .transpose()?,
                    case.source,
                ));
            }
            Ok(CheckedMembers::Variant(values))
        }
    }
}

fn comparison(
    header: &HeaderNominal<'_>,
    row: &Identity<'_, '_>,
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<CheckedComparison, Diagnostic> {
    let HeaderComparison::Selected {
        capability,
        function,
        generic_to_owner,
        result,
        requirements,
        target_span,
        key_span,
        clause_span,
    } = &header.comparison
    else {
        return Ok(match &header.comparison {
            HeaderComparison::Structural => CheckedComparison::Structural,
            _ => CheckedComparison::None,
        });
    };
    let index = work::find(&identities.rows, |candidate| {
        work.keys(candidate.header.key(), function)?;
        Ok(candidate.header.key().cmp(function))
    })?
    .ok_or_else(|| {
        invalid(
            "A selected comparison needs its prepared receiving function.",
            *key_span,
        )
    })?;
    let selected = &identities.rows[index];
    let ordinal = selected
        .ordinal
        .filter(|_| selected.family.is_some())
        .ok_or_else(|| {
            invalid(
                "A comparison selection needs an admitted bodyless family slot.",
                *key_span,
            )
        })?;
    work.step(
        generic_to_owner
            .len()
            .saturating_mul(generic_to_owner.len() + 1),
    )?;
    if !matches!(selected.header.kind(), HeaderKind::Function(_))
        || generic_to_owner.len() != row.parameters.len()
        || selected.parameters.len() != generic_to_owner.len()
        || generic_to_owner.iter().enumerate().any(|(index, value)| {
            *value >= row.parameters.len() || generic_to_owner[..index].contains(value)
        })
    {
        return Err(invalid(
            "A selected comparison retains its complete declared generic mapping.",
            *key_span,
        ));
    }
    let mut mapping = budget.vector(generic_to_owner.len())?;
    mapping.extend(generic_to_owner.iter().copied());
    let mut required = budget.vector(requirements.len())?;
    for (value, requirement) in requirements {
        work.step(1)?;
        required.push((
            rebind(value, row, identities, context, *key_span, budget, work)?,
            *requirement,
        ));
    }
    let selection = CheckedSelection {
        capability: *capability,
        function: key(function, budget, work)?,
        function_index: ordinal,
        generic_to_owner: mapping,
        result: rebind(result, row, identities, context, *key_span, budget, work)?,
        requirements: required,
        target_span: *target_span,
        key_span: *key_span,
        clause_span: *clause_span,
    };
    budget.reserve(size_of::<CheckedSelection>())?;
    Ok(CheckedComparison::Selected(Box::new(selection)))
}

fn prerequisites(
    values: &BTreeSet<usize>,
    impossible: bool,
    arity: usize,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<DerivedPrerequisites, Diagnostic> {
    work.step(values.len().saturating_mul(2).saturating_add(1))?;
    if values.iter().any(|ordinal| *ordinal >= arity) {
        return Err(invalid(
            "Comparison prerequisites use the nominal's declared argument order.",
            at,
        ));
    }
    let fragments = |_: &rava_source::SourceFragment| true;
    let mut size = RetainedSize::new(MAXIMUM, at, &fragments);
    size.set(values)?;
    budget.reserve(size.bytes())?;
    Ok(DerivedPrerequisites {
        impossible,
        arguments: values.clone(),
    })
}

fn rebind(
    form: &InlineType,
    row: &Identity<'_, '_>,
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Ty, Diagnostic> {
    let admitted = row
        .header
        .admitted_type(form, at, &mut |count| work.step(count))?;
    let value = context.rebind_admitted_with_work(
        admitted,
        row.header.key(),
        &identities.parameters[row.parameters.clone()],
        at,
        budget.used(),
        &mut |count| work.step(count),
    )?;
    budget.reserve(value.peak_metadata_bytes())?;
    budget.release(value.peak_metadata_bytes() - value.metadata_bytes());
    let (value, _, _) = value.into_parts();
    // The converted Ty moves into an admitted field/case/selection. Its temporary
    // result header is also covered by WORKSPACE through this consuming transfer.
    budget.release(size_of::<ReboundRowType>());
    Ok(value)
}

fn text(value: &str, budget: &mut Budget, work: &mut Work) -> Result<String, Diagnostic> {
    work.step(1 + value.len())?;
    budget.reserve(value.len())?;
    let mut result = String::new();
    result.try_reserve_exact(value.len()).map_err(|_| {
        budget.failure(
            budget
                .used()
                .saturating_add(budget.remaining())
                .saturating_add(1),
        )
    })?;
    budget.reserve(result.capacity().saturating_sub(value.len()))?;
    result.push_str(value);
    Ok(result)
}

fn key(value: &SymbolKey, budget: &mut Budget, work: &mut Work) -> Result<SymbolKey, Diagnostic> {
    work.keys(value, value)?;
    let mut name = budget.vector(value.name.len())?;
    for piece in &value.name {
        name.push(text(piece, budget, work)?);
    }
    let module = match &value.module {
        ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
            domain: domain
                .as_ref()
                .map(|value| text(value, budget, work))
                .transpose()?,
        },
        ModuleIdentity::Project { domain } => ModuleIdentity::Project {
            domain: text(domain, budget, work)?,
        },
        ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
            catalog_digest: text(catalog_digest, budget, work)?,
        },
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => ModuleIdentity::Standard {
            bundle_digest: text(bundle_digest, budget, work)?,
            domain: text(domain, budget, work)?,
        },
        ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
            instance: text(instance, budget, work)?,
            domain: text(domain, budget, work)?,
        },
        ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
            instance: text(instance, budget, work)?,
            domain: text(domain, budget, work)?,
        },
    };
    Ok(SymbolKey {
        module,
        kind: value.kind,
        name,
    })
}
