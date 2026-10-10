//! Local bodies compose with completed checked namespaces through one inventory.
use super::{
    names::{Resolver, Symbols},
    storage::{
        calls_bound, identity_bytes, local_namespace_work, namespace_bound, scope_bound, tree,
    },
    *,
};
use crate::{
    elaboration::checked_rows::{
        headers::{PreparedImports, PreparedModuleRef},
        syntax_receipt::{linked_row_receipt, original_module_receipt},
    },
    package::{
        interface::admission::{Budget, MAXIMUM},
        local::{
            LinkedSymbols,
            all_rows::{
                link::LinkedRow,
                ownership::RowOwnership,
                routes::{RowRoutes, RowTarget},
            },
        },
    },
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_core::source_ownership::{CheckedSourceModule, SourceOwnershipTable};
use rava_source::identity::{SymbolKey, SymbolKind};
use std::{cell::RefCell, mem::size_of};

mod namespace;
mod rewrite;
mod symbols;

const RESOURCE: &str = "linked row metadata bytes";
// Both result headers coexist with the inline construction owners at transfer.
// Counting, diagnostic alternatives and the bounded syntax walk share this
// named scratch allowance; original and imported bytes remain caller-owned.
const WORKSPACE: usize = size_of::<Budget>()
    + size_of::<RefCell<Calls>>()
    + size_of::<BTreeMap<ModuleIdentity, Symbols>>()
    + size_of::<Vec<&SymbolKey>>()
    + size_of::<LinkedSymbols>()
    + size_of::<RowOwnership>()
    + size_of::<Arc<LinkedSymbols>>()
    + size_of::<Arc<SourceOwnershipTable>>()
    + size_of::<Resolver>()
    + size_of::<ModuleOrigin>()
    + 2 * size_of::<ast::Module>()
    + size_of::<RefCell<&mut PreparedImports>>()
    + size_of::<RefCell<&mut Budget>>()
    + size_of::<[&RefCell<&mut Budget>; 2]>()
    + size_of::<[&dyn Fn(usize) -> Result<(), Diagnostic>; 2]>()
    + size_of::<[usize; 8]>()
    + size_of::<(ast::Module, Calls, usize, usize)>()
    + namespace::WORKSPACE
    + symbols::WORKSPACE
    + rava_syntax::MAX_DEPTH * 128
    + 32 * 1024;

pub(crate) fn link(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    additional_retained: usize,
    bridges: Option<&crate::package::bridges::BridgeTable>,
) -> Result<(ast::Module, Calls, usize, usize), Diagnostic> {
    let originals = routes.plan().sources();
    let at = originals[0].source.span(0..0).expect("captured row start");
    if !imports.matches_routes(routes) {
        return Err(invalid(
            at,
            "Linking needs the exact routes and selected original preparation.",
        ));
    }
    let baseline = routes
        .modules()
        .metadata_bytes()
        .saturating_add(routes.metadata_bytes())
        .saturating_add(imports.metadata_bytes())
        .saturating_add(additional_retained);
    let mut budget = Budget::package(MAXIMUM, at, RESOURCE);
    budget.reserve(baseline)?;
    // Exact-prefix queries retain their concrete callback/error frames through
    // each returned borrowed view and the final receiving table transfer.
    let query_workspace = LinkedSymbols::query_work_metadata_bytes()
        .saturating_add(SourceOwnershipTable::query_work_metadata_bytes::<Diagnostic>());
    budget.reserve(size_of::<LinkedRow>() + WORKSPACE + query_workspace)?;
    let (owners, linked_symbols) = symbols::collect(routes, imports, &mut budget)?;
    let calls = RefCell::new(Calls {
        profile: routes.modules().language(),
        ..Calls::default()
    });
    let namespaces = namespace::collect(routes, imports, &linked_symbols, &calls, &mut budget)?;
    imports.admit_work(linked_symbols.entry_count().saturating_mul(32) + namespaces.len())?;
    let namespace_bytes = namespace::retained(&namespaces);
    let mut module = ast::Module::default();
    rewrite::append(
        routes,
        imports,
        &namespaces,
        &linked_symbols,
        &calls,
        &mut module,
        &mut budget,
        bridges,
    )?;
    calls
        .borrow_mut()
        .adapter_bridges
        .sort_by_key(|bridge| (bridge.adapter, bridge.operation));
    // Resolver and per-source aliases have already dropped. Only their admitted
    // syntax/Calls capacity allowance remains available for final measurement.
    drop(namespaces);
    budget.release(namespace_bytes);
    let mut calls = calls.into_inner();
    // Admit the complete final structural walk, including each original-fragment
    // join and indexed local wrapper lookup, before measuring retained owners.
    imports.admit_work(originals.len())?;
    let measurement_work =
        originals.iter().fold(
            (calls.declarations.len() + calls.symbols.len()).saturating_mul(64)
                + originals
                    .len()
                    .saturating_mul(binary_work(owners.source_count(), 64)),
            |count, original| {
                count
                    .saturating_add(original.source.text().len().saturating_mul(2))
                    .saturating_add(
                        original.declarations.tokens.len().saturating_mul(
                            48usize.saturating_add(originals.len().saturating_mul(4)),
                        ),
                    )
            },
        );
    imports.admit_work(measurement_work)?;
    let names = crate::elaboration::presentation::NamePresentation::checked_row(
        routes,
        linked_symbols.clone(),
        owners.clone(),
        budget.used(),
        &module.public,
        &mut |work| imports.admit_work(work),
    )?;
    budget.reserve(names.metadata_bytes())?;
    calls.presentation = Some(Arc::new(names));
    calls.linked_symbols = Some(linked_symbols);
    calls.source_ownership = Some(Ok(owners));
    let receipt = linked_row_receipt(&module, &calls, originals, MAXIMUM - baseline)
        .map_err(|error| rebase(error, baseline, at))?;
    let extra_header = size_of::<LinkedRow>() - size_of::<ast::Module>() - size_of::<Calls>();
    let metadata_bytes = receipt.heap_bytes.saturating_add(extra_header);
    let measurement_peak = receipt.peak_bytes.saturating_add(extra_header);
    // Retained syntax/Calls have been admitted conservatively before every clone
    // and rewrite. Measuring actual capacities must stay within those live owners
    // and their named walk workspace, including the result header.
    if measurement_peak > budget.used() - baseline {
        return Err(budget.failure(baseline.saturating_add(measurement_peak)));
    }
    let peak_metadata_bytes = budget.peak() - baseline;
    Ok((module, calls, metadata_bytes, peak_metadata_bytes))
}

fn lookup_work(count: usize, bytes: usize) -> usize {
    crate::package::interface::admission::btree_comparisons(count)
        .saturating_mul(2usize.saturating_mul(bytes.saturating_add(2)))
        .saturating_add(1)
}
fn binary_work(count: usize, bytes: usize) -> usize {
    (count.checked_ilog2().unwrap_or(0) as usize + 2)
        .saturating_mul(2usize.saturating_mul(bytes.saturating_add(2)))
}
fn key_bytes(key: &SymbolKey) -> usize {
    key.name
        .iter()
        .fold(identity_bytes(&key.module) + 8, |bytes, name| {
            bytes.saturating_add(name.len() + 1)
        })
}
fn invalid(at: Span, detail: &str) -> Diagnostic {
    crate::elaboration::interface_concepts::reference_failure("linked Local row", detail, at)
}
fn rebase(error: Diagnostic, baseline: usize, at: Span) -> Diagnostic {
    if let Some(explanation) = &error.explanation {
        for fact in &explanation.facts {
            if let FactValue::Budget {
                name,
                maximum: Some(maximum),
                observed: Some(observed),
            } = &fact.value
                && name == "checked-row metadata bytes"
            {
                return crate::package::diagnostics::limit(
                    RESOURCE,
                    baseline.saturating_add(*maximum as usize) as u64,
                    baseline.saturating_add(*observed as usize) as u64,
                    Some(at),
                );
            }
        }
    }
    error
}
