//! One private checker receives the complete checked import candidate.
use super::super::super::state::ImportedHeaderState;
use super::*;
use crate::elaboration::{Binding, Checker, Function, Signature, concepts::CheckedMembers};
use std::{collections::BTreeSet, mem::align_of};
mod constructors;

fn tree<K, V>(count: usize) -> usize {
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment;
    (1 + count.saturating_sub(1) / 5).saturating_mul(node)
}
fn copied(value: &str, budget: &mut Budget, work: &mut Work) -> Result<String, Diagnostic> {
    copied_with_prefix("", value, budget, work)
}
fn copied_with_prefix(
    prefix: &str,
    value: &str,
    budget: &mut Budget,
    work: &mut Work,
) -> Result<String, Diagnostic> {
    let length = prefix.len().saturating_add(value.len());
    work.step(length.saturating_add(1))?;
    budget.reserve(length)?;
    let mut result = String::new();
    result
        .try_reserve_exact(length)
        .map_err(|_| budget.failure(MAXIMUM.saturating_add(1)))?;
    budget.reserve(result.capacity().saturating_sub(length))?;
    result.push_str(prefix);
    result.push_str(value);
    Ok(result)
}

impl PreparedImports<'_, '_> {
    pub(in crate::elaboration::checked_rows) fn initialize(
        &mut self,
        checker: &mut Checker<'_>,
        module: &crate::elaboration::ast::Module,
        calls: &Calls,
        budget: &mut Budget,
    ) -> Result<(), Diagnostic> {
        let local_count = module.functions.len();
        let workspace = size_of::<ImportedHeaderState>()
            + size_of::<Signature>()
            + size_of::<Function>()
            + size_of::<Binding>()
            + 16 * size_of::<usize>();
        budget.reserve(workspace)?;
        self.work.step(8)?;
        let identities = predeclare(
            &self.semantic,
            self.store,
            calls,
            local_count,
            checker.next_rigid,
            budget,
            &mut self.work,
        )?;
        let context = identities.rebinding(budget, &mut self.work)?;
        let nominals = records::nominals(&identities, &context, budget, &mut self.work)?;
        let callable = callables::callables(
            &identities,
            &context,
            calls,
            self.store,
            budget,
            &mut self.work,
        )?;
        let additional = records::additional::additional(
            &identities,
            &context,
            &callable,
            self.store,
            budget,
            &mut self.work,
        )?;
        let total = identities.next_ordinal;
        let rigid_count = identities.rigids.len();
        // Allocate both final vectors before any local signature is published.
        checker.signatures = budget.vector::<Result<Signature, Diagnostic>>(total)?;
        checker.functions = budget.vector::<Option<Function>>(total)?;
        budget.reserve(
            tree::<String, usize>(total)
                + tree::<usize, Arc<str>>(checker.rigid_names.len() + rigid_count)
                + tree::<usize, Span>(checker.generic_origins.len() + rigid_count)
                + tree::<usize, crate::elaboration::Requirement>(rigid_count)
                + tree::<String, BTreeSet<String>>(total),
        )?;
        for rigid in &identities.rigids {
            self.work.step(
                8 + crate::package::interface::admission::btree_comparisons(
                    checker.rigid_names.len(),
                ) * 2,
            )?;
            if checker
                .rigid_names
                .insert(rigid.id, Arc::clone(&rigid.name))
                .is_some()
                || checker
                    .generic_origins
                    .insert(rigid.id, rigid.span)
                    .is_some()
            {
                return Err(invalid(
                    "Imported generic IDs keep their fresh receiving interval.",
                    rigid.span,
                ));
            }
        }
        checker.next_rigid = identities.next_rigid;
        checker.imported_headers = ImportedHeaderState {
            nominals: nominals.values,
            aliases: additional.aliases,
            rules: additional.rules,
            constants: additional.constants,
            nouns: additional.nouns,
            members: additional.members,
        };
        checker.register_local_signatures(module)?;
        if checker.signatures.len() != local_count || checker.functions.len() != local_count {
            return Err(invalid(
                "Local callable ordinals keep the reserved prefix.",
                budget.span(),
            ));
        }
        let (first, signatures, slots) = callable.into_parts();
        if first != local_count {
            return Err(invalid(
                "The imported callable interval follows the complete local prefix.",
                budget.span(),
            ));
        }
        for signature in signatures {
            for (ty, requirement) in &signature.constraints {
                self.work.step(
                    2 + crate::package::interface::admission::btree_comparisons(
                        checker.rigid_requirements.len(),
                    ),
                )?;
                let Ty::Rigid { id, .. } = ty else {
                    return Err(invalid(
                        "A declared generic requirement uses its receiving parameter.",
                        budget.span(),
                    ));
                };
                checker.rigid_requirements.insert(*id, *requirement);
            }
            checker.signatures.push(Ok(signature));
            checker.functions.push(None);
        }
        checker.imported_functions = slots;
        for row in &identities.rows {
            let Some(ordinal) = row.ordinal else { continue };
            let prefix = if matches!(row.header.kind(), HeaderKind::Constant(_)) {
                "$init:"
            } else {
                ""
            };
            let name = copied_with_prefix(prefix, row.name, budget, &mut self.work)?;
            self.work.tree_name_lookup(checker.names.len(), &name)?;
            if checker.names.insert(name, ordinal).is_some() {
                return Err(invalid(
                    "Imported functions keep distinct receiving names.",
                    row.header.name_span(),
                ));
            }
            self.work.step(3)?;
            let borrowed = row.borrowed.ok_or_else(|| {
                invalid(
                    "An imported callable keeps its completed ownership summary.",
                    row.header.declaration_span(),
                )
            })?;
            // Preparation already checked this exact immutable family summary.
            // An absent receiving entry has the same consuming mode as an empty
            // set; completed bodies retain their explicit summary in the store.
            if borrowed.is_empty() {
                continue;
            }
            let name = copied_with_prefix(prefix, row.name, budget, &mut self.work)?;
            budget.reserve(tree::<String, ()>(borrowed.len()))?;
            let mut labels = BTreeSet::new();
            for label in borrowed {
                self.work.tree_name_lookup(labels.len(), label)?;
                labels.insert(copied(label, budget, &mut self.work)?);
            }
            self.work
                .tree_name_lookup(checker.borrowed_parameters.len(), &name)?;
            checker.borrowed_parameters.insert(name, labels);
        }
        constructors::install(
            &mut checker.constructors,
            &checker.imported_headers.nominals,
            budget,
            &mut self.work,
        )?;
        budget.reserve(tree::<String, Binding>(
            checker.globals.len() + checker.imported_headers.constants.len(),
        ))?;
        for constant in &checker.imported_headers.constants {
            self.work
                .tree_name_lookup(checker.globals.len(), &constant.original.name)?;
            if checker.globals.contains_key(&constant.original.name) {
                return Err(invalid(
                    "An imported constant keeps one receiving binding.",
                    constant.original.name_span,
                ));
            }
            let name = copied(&constant.original.name, budget, &mut self.work)?;
            let binding_name = copied(&constant.original.name, budget, &mut self.work)?;
            let fragments = |_: &rava_source::SourceFragment| false;
            let mut size = crate::elaboration::checked_rows::storage::RetainedSize::new(
                budget.remaining(),
                constant.original.name_span,
                &fragments,
            );
            crate::elaboration::checked_rows::typed_storage::add_type(&constant.ty, &mut size)?;
            // The admitted heap size bounds every copied type node and text byte;
            // include the inline root for a scalar type with no heap allocation.
            self.work
                .step(size.bytes().saturating_add(size_of::<Ty>()))?;
            budget.reserve(size.peak_bytes())?;
            let binding = Binding {
                id: checker.next_binding,
                name: binding_name,
                ty: constant.ty.clone(),
                span: constant.original.name_span,
                parameter: None,
                incomplete: false,
            };
            checker.next_binding += 1;
            self.work.tree_name_lookup(checker.globals.len(), &name)?;
            checker.globals.insert(name, binding);
        }
        checker
            .imported_functions
            .validate_families(checker, self.store, budget.span())?;
        checker.register_rules()?;
        #[cfg(test)]
        if std::env::var_os("RAVA_TRACE_PREPARED_WORK").is_some() {
            eprintln!(
                "prepared complete work={} imports={} borrowed_modes={} constructors={} globals={}",
                self.work.used(),
                identities
                    .rows
                    .iter()
                    .filter(|row| row.ordinal.is_some())
                    .count(),
                checker.borrowed_parameters.len(),
                checker.constructors.len(),
                checker.globals.len(),
            );
        }
        budget.release(workspace);
        Ok(())
    }
}
