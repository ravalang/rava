//! Additional receiving records retain resolved values and exact checked originals.
use super::super::*;
use super::{key, rebind, text};
use crate::elaboration::{
    Requirement, Signature, SignatureOrigins,
    checked_rows::{
        headers::{
            CheckedMembersHeader, CheckedMembersSelector, CheckedNoun,
            slots::CallableCandidate,
            state::{
                ImportedAlias, ImportedConstant, ImportedMembers, ImportedNoun, ImportedOriginal,
                ImportedRule,
            },
        },
        imports::ReboundRowType,
    },
};

pub(in crate::elaboration::checked_rows::headers::prepared) struct OwnedAdditional {
    pub(in crate::elaboration::checked_rows::headers::prepared) aliases: Vec<ImportedAlias>,
    pub(in crate::elaboration::checked_rows::headers::prepared) rules: Vec<ImportedRule>,
    pub(in crate::elaboration::checked_rows::headers::prepared) constants: Vec<ImportedConstant>,
    pub(in crate::elaboration::checked_rows::headers::prepared) nouns: Vec<ImportedNoun>,
    pub(in crate::elaboration::checked_rows::headers::prepared) members: Vec<ImportedMembers>,
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows::headers::prepared) metadata_bytes: usize,
    #[cfg(test)]
    pub(in crate::elaboration::checked_rows::headers::prepared) peak_metadata_bytes: usize,
}

type Workspace<'a> = (
    OwnedAdditional,
    ImportedAlias,
    ImportedRule,
    ImportedConstant,
    ImportedNoun,
    ImportedMembers,
    ImportedOriginal,
    CheckedNoun,
    CheckedMembersHeader,
    Signature,
    Arc<SignatureOrigins>,
    ReboundRowType,
    (Ty, usize, usize),
    (String, Ty),
    (Ty, Requirement),
    SymbolKey,
    String,
    [&'a Identity<'a, 'a>; 2],
    &'a TypeRebinding<'a, 'a>,
    &'a CallableCandidate,
    &'a CheckedRowStore<'a>,
    &'a mut Budget,
    &'a mut Work,
    &'a mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    Result<ReboundRowType, Diagnostic>,
    Result<OwnedAdditional, Diagnostic>,
    [usize; 16],
);
const WORKSPACE: usize =
    size_of::<Workspace<'static>>() + AdmittedHeader::type_query_workspace_bytes() + 32 * 1024;

pub(in crate::elaboration::checked_rows::headers::prepared) fn additional(
    identities: &Identities<'_, '_>,
    context: &TypeRebinding<'_, '_>,
    callables: &CallableCandidate,
    store: &CheckedRowStore<'_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<OwnedAdditional, Diagnostic> {
    #[cfg(test)]
    let before = budget.used();
    budget.reserve(size_of::<OwnedAdditional>() + WORKSPACE)?;
    work.step(identities.rows.len().saturating_add(5))?;
    let mut counts = [0usize; 5];
    for row in &identities.rows {
        let index = match row.header.kind() {
            HeaderKind::Alias(_) => 0,
            HeaderKind::Rule(_) => 1,
            HeaderKind::Constant(_) => 2,
            HeaderKind::Noun(_) => 3,
            HeaderKind::Members { .. } | HeaderKind::FieldMembers { .. } => 4,
            _ => continue,
        };
        counts[index] += 1;
    }
    let mut aliases = budget.vector(counts[0])?;
    let mut rules = budget.vector(counts[1])?;
    let mut constants = budget.vector(counts[2])?;
    let mut nouns = budget.vector(counts[3])?;
    let mut members = budget.vector(counts[4])?;
    for row in &identities.rows {
        work.step(3)?;
        let at = row.header.declaration_span();
        match row.header.kind() {
            HeaderKind::Alias(target) => aliases.push(ImportedAlias {
                original: original(row, budget, work)?,
                parameters: budget.vector(0)?,
                target: rebind(target, row, identities, context, at, budget, work)?,
            }),
            HeaderKind::Rule(header) => {
                let function = match (row.family, row.ordinal) {
                    (None, None) => None,
                    (Some(_), Some(_)) => Some(admitted(row, callables, store, work)?.0),
                    _ => {
                        return Err(invalid(
                            "An imported rule retains its family and ordinal together.",
                            at,
                        ));
                    }
                };
                let mut dependencies = budget.vector(header.dependencies.len())?;
                for dependency in header.dependencies {
                    dependencies.push(text(dependency, budget, work)?);
                }
                rules.push(ImportedRule {
                    original: original(row, budget, work)?,
                    subject: rebind(&header.subject, row, identities, context, at, budget, work)?,
                    fingerprint: text(header.fingerprint, budget, work)?,
                    dependencies,
                    selector: optional(header.selector, budget, work)?,
                    policy: optional(header.policy, budget, work)?,
                    threshold: optional(header.threshold, budget, work)?,
                    function,
                });
            }
            HeaderKind::Constant(ty) => constants.push(ImportedConstant {
                original: original(row, budget, work)?,
                ty: rebind(ty, row, identities, context, at, budget, work)?,
                initializer: admitted(row, callables, store, work)?.0,
            }),
            HeaderKind::Noun(subject) => nouns.push(ImportedNoun {
                original: original(row, budget, work)?,
                checked: CheckedNoun {
                    subject: rebind(subject, row, identities, context, at, budget, work)?,
                    name_span: row.header.name_span(),
                    declaration_span: at,
                },
            }),
            HeaderKind::FieldMembers {
                subject,
                field,
                collection,
            } => {
                members.push(ImportedMembers {
                    original: original(row, budget, work)?,
                    selector: None,
                    checked: CheckedMembersHeader {
                        subject: rebind(subject, row, identities, context, at, budget, work)?,
                        selector: CheckedMembersSelector::Field {
                            name: text(field, budget, work)?,
                            collection: rebind(
                                collection, row, identities, context, at, budget, work,
                            )?,
                        },
                        name_span: row.header.name_span(),
                        declaration_span: at,
                    },
                });
            }
            HeaderKind::Members {
                subject, selector, ..
            } => {
                let index = work::find(&identities.rows, |candidate| {
                    work.keys(candidate.header.key(), selector)?;
                    Ok(candidate.header.key().cmp(selector))
                })?
                .ok_or_else(|| {
                    invalid(
                        "Imported members need their prepared selector identity.",
                        at,
                    )
                })?;
                let selected = &identities.rows[index];
                work.step(3)?;
                if !matches!(selected.header.kind(), HeaderKind::Function(_)) {
                    return Err(invalid(
                        "Imported members use their separately admitted function selector.",
                        at,
                    ));
                }
                let (ordinal, selected_signature) = admitted(selected, callables, store, work)?;
                let checked = signature_value(
                    row.header,
                    selector,
                    &selected_signature.origins,
                    context,
                    at,
                    budget,
                    work,
                )?;
                members.push(ImportedMembers {
                    original: original(row, budget, work)?,
                    selector: Some(key(selector, budget, work)?),
                    checked: CheckedMembersHeader {
                        subject: rebind(subject, row, identities, context, at, budget, work)?,
                        selector: CheckedMembersSelector::Function {
                            function: ordinal,
                            signature: checked,
                        },
                        name_span: row.header.name_span(),
                        declaration_span: at,
                    },
                });
            }
            _ => {}
        }
    }
    sort(&mut aliases, |value| &value.original, work)?;
    sort(&mut rules, |value| &value.original, work)?;
    sort(&mut constants, |value| &value.original, work)?;
    sort(&mut nouns, |value| &value.original, work)?;
    sort(&mut members, |value| &value.original, work)?;
    budget.release(WORKSPACE);
    Ok(OwnedAdditional {
        aliases,
        rules,
        constants,
        nouns,
        members,
        #[cfg(test)]
        metadata_bytes: budget.used() - before,
        #[cfg(test)]
        peak_metadata_bytes: budget.peak().saturating_sub(before),
    })
}

fn original(
    row: &Identity<'_, '_>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<ImportedOriginal, Diagnostic> {
    work.step(4)?;
    Ok(ImportedOriginal {
        name: text(row.name, budget, work)?,
        key: key(row.header.key(), budget, work)?,
        _public: row.header.public(),
        declaration_span: row.header.declaration_span(),
        name_span: row.header.name_span(),
    })
}

fn admitted<'a>(
    row: &Identity<'_, '_>,
    callables: &'a CallableCandidate,
    store: &CheckedRowStore<'_>,
    work: &mut Work,
) -> Result<(usize, &'a Signature), Diagnostic> {
    work.step(8)?;
    let at = row.header.declaration_span();
    let failure = || {
        invalid(
            "A receiving record needs its exact admitted callable family and ordinal.",
            at,
        )
    };
    let ordinal = row.ordinal.ok_or_else(failure)?;
    let family = row.family.ok_or_else(failure)?;
    let signature = callables.signature(ordinal).ok_or_else(failure)?;
    work.step(4 * (callables.signatures().len().checked_ilog2().unwrap_or(0) as usize + 2))?;
    let slot = callables.slots().get(ordinal).ok_or_else(failure)?;
    work.keys(&slot.origin().declaration, row.header.key())?;
    work.step(16)?;
    if &slot.origin().declaration != row.header.key()
        || slot.origin().declaration_span != at
        || !std::ptr::eq(
            store.members(slot.family(), at)?,
            store.members(family, at)?,
        )
    {
        return Err(failure());
    }
    Ok((ordinal, signature))
}

fn signature_value(
    admitted_header: &AdmittedHeader<'_>,
    selector: &SymbolKey,
    origins: &Arc<SignatureOrigins>,
    context: &TypeRebinding<'_, '_>,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Signature, Diagnostic> {
    work.step(6)?;
    let HeaderKind::Members {
        signature: header, ..
    } = admitted_header.kind()
    else {
        return Err(invalid(
            "A specialized signature retains its admitted members header.",
            at,
        ));
    };
    if !header.generics.is_empty()
        || header.effects != 0
        || header.parameters.len() != 1
        || !std::ptr::eq(header.origins, origins.as_ref())
    {
        return Err(invalid(
            "Imported members retain a monomorphic pure unary specialization and exact selector origins.",
            at,
        ));
    }
    let mut parameters = budget.vector(header.parameters.len())?;
    for parameter in &header.parameters {
        work.step(3)?;
        work.tree_name_lookup(header.origins.parameters.len(), parameter.label)?;
        let span = header
            .origins
            .parameters
            .get(parameter.label)
            .copied()
            .unwrap_or(at);
        parameters.push((
            text(parameter.label, budget, work)?,
            specialized(
                &parameter.ty,
                admitted_header,
                selector,
                context,
                span,
                budget,
                work,
            )?,
        ));
    }
    let result = specialized(
        &header.result,
        admitted_header,
        selector,
        context,
        header.origins.result.unwrap_or(at),
        budget,
        work,
    )?;
    let mut constraints = budget.vector(header.constraints.len())?;
    for (index, (ty, requirement)) in header.constraints.iter().enumerate() {
        work.step(3)?;
        let span = header.origins.constraints.get(index).copied().unwrap_or(at);
        constraints.push((
            specialized(ty, admitted_header, selector, context, span, budget, work)?,
            *requirement,
        ));
    }
    Ok(Signature {
        origins: Arc::clone(origins),
        parameters,
        result,
        effects: header.effects,
        rigids: budget.vector(0)?,
        generic_names: budget.vector(0)?,
        constraints,
    })
}

fn specialized(
    form: &InlineType,
    header: &AdmittedHeader<'_>,
    selector: &SymbolKey,
    context: &TypeRebinding<'_, '_>,
    at: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Ty, Diagnostic> {
    let admitted = header.admitted_type(form, at, &mut |count| work.step(count))?;
    let value = context.rebind_admitted_with_work(
        admitted,
        selector,
        &[],
        at,
        budget.used(),
        &mut |count| work.step(count),
    )?;
    budget.reserve(value.peak_metadata_bytes())?;
    budget.release(value.peak_metadata_bytes() - value.metadata_bytes());
    let (value, _, _) = value.into_parts();
    budget.release(size_of::<ReboundRowType>());
    Ok(value)
}

fn optional(
    value: Option<&str>,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Option<String>, Diagnostic> {
    value.map(|value| text(value, budget, work)).transpose()
}

fn sort<T>(
    values: &mut [T],
    original: impl Fn(&T) -> &ImportedOriginal,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    work::sort(values, |left, right| {
        let (left, right) = (original(left), original(right));
        work.step(1 + left.name.len() + right.name.len())?;
        Ok(left.name.cmp(&right.name))
    })?;
    for pair in values.windows(2) {
        let (left, right) = (original(&pair[0]), original(&pair[1]));
        work.step(1 + left.name.len() + right.name.len())?;
        if left.name == right.name {
            return Err(invalid(
                "Every imported record needs one receiving name in its declaration kind.",
                right.name_span,
            ));
        }
    }
    Ok(())
}
