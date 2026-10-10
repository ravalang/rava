//! Predeclared receiving identities borrow one prepared canonical inventory.
use super::super::projection::{AdmittedHeader, HeaderKind};
use super::*;
use crate::{
    elaboration::{
        Ty,
        checked_rows::{
            imports::{Nominal, ReceivingRigid, Rule, TypeRebinding},
            store::StoredFamilyId,
        },
    },
    package::local::LinkedSymbols,
    standard_intrinsics::Calls,
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::identity::{InlineType, SymbolKind};
use std::{collections::BTreeSet, ops::Range, sync::Arc};

mod authority;
pub(super) mod callables;
mod receiving;
pub(super) mod records;
pub(in crate::elaboration::checked_rows) use authority::{
    CallableIdentityRef, callable_identity_workspace_bytes,
};

pub(super) struct Identity<'prepared, 'store> {
    pub(super) header: &'prepared AdmittedHeader<'store>,
    pub(super) family: Option<&'prepared StoredFamilyId>,
    pub(super) borrowed: Option<&'store BTreeSet<String>>,
    pub(super) name: &'prepared str,
    pub(super) parameters: Range<usize>,
    pub(super) ordinal: Option<usize>,
}
pub(super) struct Identities<'prepared, 'store> {
    pub(super) rows: Vec<Identity<'prepared, 'store>>,
    pub(super) rigids: Vec<ReceivingRigid>,
    pub(super) parameters: Vec<Ty>,
    pub(super) next_ordinal: usize,
    pub(super) next_rigid: usize,
    #[cfg(test)]
    pub(super) metadata_bytes: usize,
    #[cfg(test)]
    pub(super) peak_metadata_bytes: usize,
}

// Borrowed form/family/signature cursors, each Arc move, and the named result
// headers coexist with their already admitted vector destinations.
const WORKSPACE: usize = size_of::<Budget>()
    + size_of::<Work>()
    + size_of::<Identity<'static, 'static>>()
    + size_of::<ReceivingRigid>()
    + size_of::<Ty>()
    + size_of::<crate::elaboration::checked_rows::index::CheckedFunctionRef<'static>>()
    + 4 * size_of::<Vec<usize>>()
    + 16 * size_of::<usize>()
    + CheckedRowStore::function_query_workspace_bytes();

// Forward/reverse name queries keep their exact borrowed results beside the
// callback and independent returned-key equality. No search estimate remains.
const NAME_WORKSPACE: usize = LinkedSymbols::query_work_metadata_bytes()
    + size_of::<&mut dyn FnMut(usize) -> Result<(), Diagnostic>>()
    + size_of::<Result<Option<&'static str>, Diagnostic>>()
    + size_of::<Result<Option<&'static SymbolKey>, Diagnostic>>();

/// The caller has validated Calls against this exact preparation and includes
/// all its live owners in Budget. No checker table is modified by this leaf.
pub(super) fn predeclare<'prepared, 'store: 'prepared>(
    entries: &'prepared [PreparedHeader<'store>],
    store: &CheckedRowStore<'_>,
    calls: &'prepared Calls,
    first_ordinal: usize,
    first_rigid: usize,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<Identities<'prepared, 'store>, Diagnostic> {
    #[cfg(test)]
    let before = budget.used();
    budget.reserve(size_of::<Identities<'_, '_>>() + WORKSPACE + NAME_WORKSPACE)?;
    work.step(entries.len())?;
    let (mut count, mut generic_count, mut callable_count) = (0usize, 0usize, 0usize);
    for entry in entries {
        let Some(form) = &entry.form else { continue };
        count += 1;
        generic_count = generic_count.saturating_add(match form.kind() {
            HeaderKind::Nominal(value) => value.generics.len(),
            HeaderKind::Function(value) => value.generics.len(),
            _ => 0,
        });
        callable_count += usize::from(entry.family.is_some());
    }
    let next_rigid = first_rigid.checked_add(generic_count).ok_or_else(|| {
        invalid(
            "Receiving generic identities need an available fresh rigid range.",
            budget.span(),
        )
    })?;
    let next_ordinal = first_ordinal.saturating_add(callable_count);
    if next_ordinal > rava_core::MAX_FUNCTIONS {
        return Err(crate::package::diagnostics::limit(
            "receiving function slots",
            rava_core::MAX_FUNCTIONS as u64,
            next_ordinal as u64,
            Some(budget.span()),
        ));
    }
    let linked = calls.linked_symbols.as_ref().ok_or_else(|| {
        invalid(
            "Receiving identities need their one admitted canonical name inventory.",
            budget.span(),
        )
    })?;
    let mut rows = budget.vector(count)?;
    let mut rigids = budget.vector(generic_count)?;
    let mut parameters = budget.vector(generic_count)?;
    let mut ordinal = first_ordinal;
    for entry in entries {
        let Some(form) = &entry.form else { continue };
        if work.compare_keys(entry.key, form.key())? != Ordering::Equal {
            return Err(invalid(
                "A receiving identity needs its exact prepared declaration.",
                form.name_span(),
            ));
        }
        let name = linked
            .spelling_with_work(entry.key, &mut |count| work.step(count))?
            .ok_or_else(|| {
                invalid(
                    "Each prepared declaration needs its admitted receiving spelling.",
                    form.name_span(),
                )
            })?;
        let reverse = linked.key_with_work(name, &mut |count| work.step(count))?;
        work.keys(entry.key, entry.key)?;
        if reverse != Some(entry.key) {
            return Err(invalid(
                "A receiving spelling needs its exact canonical reverse identity.",
                form.name_span(),
            ));
        }
        let start = rigids.len();
        if let HeaderKind::Nominal(value) = form.kind() {
            if entry.family.is_some()
                || !matches!(entry.key.kind, SymbolKind::Record | SymbolKind::Variant)
            {
                return Err(invalid(
                    "A nominal predeclaration needs its checked nominal header.",
                    form.name_span(),
                ));
            }
            for generic in value.generics {
                work.step(1)?;
                push_rigid(
                    &mut rigids,
                    &mut parameters,
                    first_rigid,
                    &generic.name,
                    generic.span,
                    budget,
                    work,
                )?;
            }
        }
        if let Some(family) = &entry.family {
            work.step(3)?;
            let members = store.members(family, form.declaration_span())?;
            let member = members.first().ok_or_else(|| {
                invalid(
                    "An imported callable needs its completed implementation family.",
                    form.declaration_span(),
                )
            })?;
            let function =
                store.function_with_work(member, form.declaration_span(), &mut |count| {
                    work.step(count)
                })?;
            let origin = function.origin();
            work.keys(&origin.declaration, entry.key)?;
            let derivation = match form.kind() {
                HeaderKind::Function(_) | HeaderKind::Rule(_) => SourceDerivation::Body,
                HeaderKind::Constant(_) => SourceDerivation::SourceLowering { ordinal: 0 },
                _ => {
                    return Err(invalid(
                        "Only checked callable headers receive a bodyless slot.",
                        form.name_span(),
                    ));
                }
            };
            if &origin.declaration != entry.key
                || origin.declaration_span != form.declaration_span()
                || origin.derivation != derivation
            {
                return Err(invalid(
                    "A bodyless slot needs the exact original family declaration.",
                    form.declaration_span(),
                ));
            }
            let signature = &function.function().signature;
            match form.kind() {
                HeaderKind::Function(projected) => {
                    work.step(signature.rigids.len() + origin.rigids.len())?;
                    if projected.generics.len() != signature.generic_names.len()
                        || signature.rigids.len() != projected.generics.len()
                        || origin.rigids != signature.rigids
                        || !std::ptr::eq(projected.origins, signature.origins.as_ref())
                    {
                        return Err(invalid(
                            "An imported signature needs its original generic order and provenance.",
                            form.declaration_span(),
                        ));
                    }
                    let checker = function.view().checker();
                    for ((name, original_name), rigid) in projected
                        .generics
                        .iter()
                        .zip(&signature.generic_names)
                        .zip(&signature.rigids)
                    {
                        work.step(1 + name.len() + original_name.len())?;
                        if name != original_name {
                            return Err(invalid(
                                "Imported generic names retain their declared order.",
                                form.declaration_span(),
                            ));
                        }
                        work.step(
                            11 * (checker.generic_origins.len().checked_ilog2().unwrap_or(0)
                                as usize
                                + 2),
                        )?;
                        let span = checker.generic_origins.get(rigid).copied().ok_or_else(|| {
                            invalid("Every imported generic needs its exact original parameter span.", form.declaration_span())
                        })?;
                        push_rigid(
                            &mut rigids,
                            &mut parameters,
                            first_rigid,
                            name,
                            span,
                            budget,
                            work,
                        )?;
                    }
                }
                _ if !signature.rigids.is_empty() || !signature.generic_names.is_empty() => {
                    return Err(invalid(
                        "Checked rule and initializer families are monomorphic.",
                        form.declaration_span(),
                    ));
                }
                _ => {}
            }
        } else if matches!(
            form.kind(),
            HeaderKind::Function(_) | HeaderKind::Constant(_)
        ) {
            return Err(invalid(
                "A checked function or constant needs its admitted family.",
                form.declaration_span(),
            ));
        }
        let receiving_ordinal = entry.family.as_ref().map(|_| {
            let assigned = ordinal;
            ordinal += 1;
            assigned
        });
        work.step(2)?;
        if entry.family.is_some() != entry.borrowed.is_some() {
            return Err(invalid(
                "A receiving callable retains its completed family's ownership summary.",
                form.declaration_span(),
            ));
        }
        rows.push(Identity {
            header: form,
            family: entry.family.as_ref(),
            borrowed: entry.borrowed,
            name,
            parameters: start..rigids.len(),
            ordinal: receiving_ordinal,
        });
    }
    debug_assert_eq!(ordinal, next_ordinal);
    debug_assert_eq!(rigids.len(), generic_count);
    budget.release(WORKSPACE + NAME_WORKSPACE);
    Ok(Identities {
        rows,
        rigids,
        parameters,
        next_ordinal,
        next_rigid,
        #[cfg(test)]
        metadata_bytes: budget.used() - before,
        #[cfg(test)]
        peak_metadata_bytes: budget.peak().saturating_sub(before),
    })
}

fn push_rigid(
    rigids: &mut Vec<ReceivingRigid>,
    parameters: &mut Vec<Ty>,
    first: usize,
    name: &str,
    span: Span,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<(), Diagnostic> {
    work.step(1 + name.len())?;
    if name.is_empty() {
        return Err(invalid(
            "A receiving generic retains its original written name.",
            span,
        ));
    }
    budget.reserve(2 * size_of::<usize>() + name.len())?;
    let name: Arc<str> = Arc::from(name);
    let id = first + rigids.len();
    parameters.push(Ty::Rigid {
        id,
        name: name.clone(),
    });
    rigids.push(ReceivingRigid { id, name, span });
    Ok(())
}

impl Identities<'_, '_> {
    /// Borrowed indexes share the existing finite converter and preparation work.
    /// The returned context owns its receipt until it drops after conversion.
    pub(super) fn rebinding<'a>(
        &'a self,
        budget: &mut Budget,
        work: &mut Work,
    ) -> Result<TypeRebinding<'a, 'static>, Diagnostic> {
        work.step(self.rows.len())?;
        let before = budget.used();
        budget.reserve(2 * size_of::<Vec<usize>>())?;
        let mut nominals = budget.vector(self.rows.len())?;
        let mut rules = budget.vector(self.rows.len())?;
        for row in &self.rows {
            work.step(1)?;
            match row.header.kind() {
                HeaderKind::Nominal(_) => nominals.push(Nominal {
                    key: row.header.key(),
                    name: row.name,
                    arity: row.parameters.len(),
                    opaque: !row.header.public()
                        && matches!(row.header.key().module, ModuleIdentity::Standard { .. }),
                }),
                HeaderKind::Alias(InlineType::Named {
                    declaration,
                    arguments,
                    opaque,
                }) => {
                    work.keys(declaration, row.header.key())?;
                    let key = row.header.key();
                    work.keys(key, key)?;
                    // Each bundled carrier's public alias stands for its kernel.
                    if let Some(carrier) = rava_core::standard::CARRIERS.iter().find(|carrier| {
                        matches!(&key.module, ModuleIdentity::Standard { bundle_digest, domain }
                            if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == carrier.domain)
                            && key.kind == SymbolKind::Alias
                            && key.name == [carrier.alias]
                    }) {
                        if declaration != key || !arguments.is_empty() || !opaque {
                            return Err(invalid(
                                &format!("{} needs its exact admitted opaque alias.", carrier.alias),
                                row.header.declaration_span(),
                            ));
                        }
                        nominals.push(Nominal {
                            key,
                            name: crate::standard_intrinsics::kernel_binding(carrier),
                            arity: 0,
                            opaque: true,
                        });
                    }
                }
                HeaderKind::Rule(value) => rules.push(Rule {
                    key: row.header.key(),
                    name: row.name,
                    fingerprint: value.fingerprint,
                }),
                _ => {}
            }
        }
        let temporary = budget.used() - before;
        let context = TypeRebinding::from_inventory(
            &nominals,
            &rules,
            &self.rigids,
            budget.used(),
            budget.span(),
            &mut |count| work.step(count),
        )?;
        budget.reserve(context.peak_metadata_bytes())?;
        budget.release(context.peak_metadata_bytes() - context.metadata_bytes());
        drop(nominals);
        drop(rules);
        budget.release(temporary);
        Ok(context)
    }
}
