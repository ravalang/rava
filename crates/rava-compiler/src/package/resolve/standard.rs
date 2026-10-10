//! Complete captured Standard bodies keep the ordinary package resolver's names.
use super::{
    names::{Resolver, Symbols},
    rewrite,
    storage::{identity_bytes, namespace_bound, scope_bound, tree},
    *,
};
use crate::{
    elaboration::checked_rows::{
        standard::linked_receipt, syntax_receipt::complete_syntax_receipt,
    },
    package::interface::admission::{Budget, MAXIMUM},
    package::local::all_rows::standard::StandardPlan,
    standard_intrinsics::{Calls, DeclarationOrigin, StandardIntrinsic},
};
use rava_core::source_ownership::SourceOwnership;
use rava_source::identity::SymbolKind;
use std::{cell::RefCell, mem::size_of};
mod ownership;

pub(crate) fn link(
    plan: &StandardPlan<'_, '_>,
    retained: usize,
) -> Result<(ast::Module, Calls), Diagnostic> {
    let at = plan.sources()[0]
        .source
        .span(0..0)
        .expect("complete Standard original");
    plan.validate(at)?;
    let mut budget = Budget::package(MAXIMUM, at, "captured Standard linking metadata bytes");
    budget.reserve(retained)?;
    let headers = size_of::<Budget>()
        + size_of::<RefCell<Calls>>()
        + size_of::<BTreeMap<ModuleIdentity, Symbols>>()
        + size_of::<ast::Module>()
        + size_of::<Vec<SourceOwnership>>()
        + size_of::<Resolver>()
        + size_of::<ast::Module>()
        + size_of::<ModuleOrigin>();
    budget.reserve(headers)?;
    // The immutable compiled payload has already been checked. Pre-admit both
    // rewritten owners, namespace/call trees, qualification growth, all scope
    // clones and original ownership before the first corresponding allocation.
    let counting = rava_syntax::MAX_DEPTH * 128;
    budget.reserve(counting)?;
    let mut workspace = tree::<ModuleIdentity, Symbols>(plan.sources().len());
    let maximum_domain = plan
        .sources()
        .iter()
        .map(|s| s.owner.domain().unwrap().len())
        .max()
        .unwrap_or(0);
    let mut scope_peak = 0usize;
    for entry in plan.entries() {
        let module = entry.syntax().module();
        let receipt = complete_syntax_receipt(
            entry.syntax(),
            entry.captured().snapshot(),
            budget.remaining(),
        )?;
        // Root vectors can retain old/new geometric buffers while the current
        // complete module clone and earlier rewritten modules remain live.
        workspace = workspace
            .saturating_add(receipt.heap_bytes.saturating_mul(4))
            .saturating_add(namespace_bound(module))
            .saturating_add(identity_bytes(entry.owner()))
            .saturating_add(module.tokens.len().saturating_mul(2 * (maximum_domain + 1)))
            .saturating_add(
                module
                    .public
                    .iter()
                    .map(|s| s.len() + maximum_domain + 1)
                    .sum::<usize>(),
            );
        let top = module.records.len()
            + module.variants.len()
            + module.aliases.len()
            + module.functions.len()
            + module.rules.len()
            + module.nouns.len()
            + module.members.len()
            + module.constants.len()
            + 1;
        let longest = module
            .tokens
            .iter()
            .map(|token| match &token.kind {
                ast::Kind::Word(v) | ast::Kind::Phrase(v) => v.len(),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
            .max(
                rava_core::standard::CARRIERS
                    .iter()
                    .map(|carrier| carrier.kernel.len())
                    .max()
                    .unwrap_or(0),
            );
        workspace = workspace
            .saturating_add(tree::<String, DeclarationOrigin>(top))
            .saturating_add(tree::<(SymbolKind, String), DeclarationOrigin>(top))
            .saturating_add(top.saturating_mul(
                identity_bytes(entry.owner())
                    + 2 * longest
                    + maximum_domain
                    + 1
                    + size_of::<String>(),
            ))
            .saturating_add(tree::<String, ModuleIdentity>(module.imports.len()))
            .saturating_add(tree::<String, Span>(module.imports.len()))
            .saturating_add(
                module
                    .imports
                    .iter()
                    .map(|i| 2 * i.alias.len() + rava_stdlib::BUNDLE_DIGEST.len() + i.domain.len())
                    .sum::<usize>(),
            );
        let calls = module
            .tokens
            .iter()
            .filter(
                |token| matches!(&token.kind, ast::Kind::Word(name) if name.starts_with("_rava_")),
            )
            .count();
        workspace = workspace.saturating_add(
            calls
                .max(4)
                .saturating_mul(2 * size_of::<(Span, StandardIntrinsic)>() + 128 + maximum_domain),
        );
        for token in &module.tokens {
            if let ast::Kind::Deferred(literal) = &token.kind {
                // Deferred parser records and rebound hole names are bounded by
                // their exact captured original body, including geometric arrays.
                workspace = workspace.saturating_add(
                    literal
                        .origin
                        .text()
                        .len()
                        .saturating_mul(1024 + 2 * maximum_domain),
                );
            }
        }
        scope_peak = scope_peak.max(scope_bound(module));
    }
    // Source syntax has the existing bounded depth; these stack frames share the
    // same logical workspace while scope counting and rewriting are active.
    workspace = workspace.saturating_add(scope_peak);
    budget.reserve(workspace)?;
    let collection_start = budget.used();
    let mut source_owners = budget.vector(plan.sources().len())?;
    let mut collection_bytes = budget.used() - collection_start;
    let mut symbols = BTreeMap::new();
    for entry in plan.entries() {
        let captured = entry.captured();
        let collection_start = budget.used();
        source_owners.push(crate::source_ownership::collect_with_budget(
            captured.snapshot().clone(),
            entry.syntax().module(),
            entry.owner(),
            None,
            &mut budget,
        )?);
        collection_bytes += budget.used() - collection_start;
        symbols.insert(
            entry.owner().clone(),
            Symbols::local(entry.owner().domain().unwrap(), entry.syntax().module())?,
        );
    }
    let standard_calls = RefCell::new(Calls {
        profile: plan.modules().language(),
        ..Calls::default()
    });
    let mut linked = ast::Module::default();
    for &ordinal in plan.order() {
        let entry = &plan.entries()[ordinal];
        let module = entry.syntax().module();
        let captured = entry.captured();
        let ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } = entry.owner()
        else {
            unreachable!("validated Standard owner")
        };
        // The exact catalog digest joins the already checked compiled bytes.
        let source_digest = &crate::standard::captured_entry(domain)
            .expect("catalog original")
            .sha256;
        budget.reserve(bundle_digest.len() + domain.len() + source_digest.len())?;
        let origin = ModuleOrigin::Standard {
            bundle_digest: bundle_digest.clone(),
            domain: domain.clone(),
            source_digest: source_digest.clone(),
        };
        let resolver = Resolver {
            namespace_work: None,
            namespace_diagnostics: None,
            namespace_index: None,
            own_namespace: None,
            unqualified_root: false,
            origin: &origin,
            owner: entry.owner(),
            linked_symbols: None,
            standard_calls: &standard_calls,
            adapter_bridges: None,
            source: captured.snapshot(),
            domain,
            symbols: &symbols,
            alias_origins: module
                .imports
                .iter()
                .map(|i| (i.alias.clone(), i.alias_span))
                .collect(),
            aliases: module
                .imports
                .iter()
                .map(|i| {
                    (
                        i.alias.clone(),
                        plan.sources()
                            .iter()
                            .find(|s| s.owner.domain() == Some(i.domain.as_str()))
                            .expect("complete imports")
                            .owner
                            .clone(),
                    )
                })
                .collect(),
        };
        rewrite::append(
            &resolver,
            entry.owner().clone(),
            module.clone(),
            &mut linked,
        )?;
        drop(resolver);
        let origin_bytes = bundle_digest.len() + domain.len() + source_digest.len();
        drop(origin);
        budget.release(origin_bytes);
    }
    drop(symbols);
    let mut calls = standard_calls.into_inner();
    // Collection charges are transferred to the table, with the admitted
    // rewrite workspace and captured originals still live throughout validation.
    let owners = ownership::admit(source_owners, collection_bytes, &mut budget)?;
    calls.source_ownership = Some(Ok(owners));
    let receipt = linked_receipt(&linked, &calls, plan, MAXIMUM.saturating_sub(retained))?;
    // The conservative workspace must dominate retained Calls/syntax as well as
    // their measurement scratch; a future compiled payload retains this check.
    if receipt.peak_bytes > budget.used().saturating_sub(retained) {
        return Err(crate::elaboration::interface_concepts::reference_failure(
            "captured Standard linking storage",
            "The compiled Standard rewrite workspace must dominate its retained syntax and Calls receipt.",
            at,
        ));
    }
    Ok((linked, calls))
}

#[cfg(test)]
mod tests;
