//! Only the selected Local originals enter the shared rewriting implementation.
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn append(
    routes: &RowRoutes<'_, '_, '_>,
    imports: &mut PreparedImports<'_, '_>,
    namespaces: &BTreeMap<ModuleIdentity, Symbols>,
    linked_symbols: &LinkedSymbols,
    calls: &RefCell<Calls>,
    linked: &mut ast::Module,
    budget: &mut Budget,
    bridges: Option<&crate::package::bridges::BridgeTable>,
) -> Result<(), Diagnostic> {
    let namespace_index =
        super::super::names::NamespaceIndex::new(namespaces, budget, &mut |count| {
            imports.admit_work(count)
        })?;
    imports.admit_work(
        linked_symbols.entry_count().saturating_mul(32)
            + routes
                .plan()
                .sources()
                .iter()
                .map(|source| source.declarations.imports.len())
                .sum::<usize>()
            + 1,
    )?;
    let longest_alias = routes
        .plan()
        .sources()
        .iter()
        .flat_map(|source| source.declarations.imports.iter())
        .map(|import| import.alias.len())
        .max()
        .unwrap_or(0);
    let diagnostic_peak = namespaces
        .values()
        .map(Symbols::retained_bytes)
        .max()
        .unwrap_or(0)
        .saturating_mul(3)
        .saturating_add(
            linked_symbols
                .entry_count()
                .saturating_mul(3 * longest_alias),
        );
    // Core alternatives are independent of the selected module namespaces.
    let core_count = crate::catalog::PRIMITIVES.len()
        + crate::catalog::BUILTIN_TYPE_NAMES.len()
        + rava_core::resources::SHAPES.len();
    imports.admit_work(core_count + 1)?;
    let core_text = crate::catalog::PRIMITIVES
        .iter()
        .map(|p| p.name)
        .chain(crate::catalog::BUILTIN_TYPE_NAMES.iter().copied())
        .chain(rava_core::resources::SHAPES.iter().map(|s| s.name))
        .fold(0usize, |bytes, name| bytes.saturating_add(name.len() + 5));
    let diagnostic_peak = diagnostic_peak.saturating_add(
        core_count
            .saturating_mul(3 * size_of::<String>())
            .saturating_add(core_text.saturating_mul(2)),
    );
    budget.reserve(diagnostic_peak)?;
    for &index in routes.order() {
        let original = routes.plan().sources().get(index).ok_or_else(|| {
            invalid(
                budget.span(),
                "The local rewrite order needs an exact selected source.",
            )
        })?;
        let module = original.declarations;
        // Measurement and lexical-scope counting inspect only this original's
        // bounded syntax. Their retained shared work is admitted before either walk.
        imports.admit_work(
            module
                .tokens
                .len()
                .saturating_mul(32)
                .saturating_add(original.source.text().len().saturating_mul(2)),
        )?;
        imports.admit_work(module.tokens.len().saturating_mul(2).saturating_mul(
            module.functions.len() + module.rules.len() + module.constants.len(),
        ))?;
        let receipt = original_module_receipt(module, original.source, budget.remaining())
            .map_err(|error| rebase(error, budget.used(), budget.span()))?;
        let top = module.records.len()
            + module.variants.len()
            + module.aliases.len()
            + module.functions.len()
            + module.constants.len()
            + module.rules.len()
            + module.nouns.len()
            + module.members.len();
        let authored_bytes = module
            .tokens
            .iter()
            .map(|token| match &token.kind {
                ast::Kind::Word(value) | ast::Kind::Phrase(value) => value.len(),
                _ => 0,
            })
            .sum::<usize>();
        // The original clone, old/new geometric destination buffers, and
        // qualification replacements coexist. Scope sets remain live throughout
        // the same rewrite; deferred parser records join their exact original body.
        let mut owned = receipt
            .heap_bytes
            .saturating_mul(4)
            .saturating_add(module.tokens.len().saturating_mul(2 * 27))
            .saturating_add(module.public.iter().map(|s| s.len() + 27).sum::<usize>())
            .saturating_add(calls_bound(top, original.owner, authored_bytes, 26))
            .saturating_add(identity_bytes(original.owner));
        for token in &module.tokens {
            if let ast::Kind::Deferred(literal) = &token.kind {
                owned =
                    owned.saturating_add(literal.origin.text().len().saturating_mul(1024 + 2 * 26));
            }
        }
        budget.reserve(owned)?;
        let scope = scope_bound(module);
        budget.reserve(scope)?;
        let before_aliases = budget.used();
        let mut aliases = BTreeMap::new();
        let mut alias_origins = BTreeMap::new();
        let routed = routes.imports(index).ok_or_else(|| {
            invalid(
                budget.span(),
                "The local source needs its exact admitted import range.",
            )
        })?;
        if routed.len() != module.imports.len() {
            return Err(invalid(
                budget.span(),
                "Every written import needs one exact row route.",
            ));
        }
        budget.reserve(
            tree::<String, ModuleIdentity>(routed.len()) + tree::<String, Span>(routed.len()),
        )?;
        for (ordinal, route) in routed.iter().enumerate() {
            let import = route.original();
            imports.admit_work(import.alias.len() + import.domain.len() + 4)?;
            if route.source() != index
                || route.ordinal() != ordinal
                || !std::ptr::eq(import, &module.imports[ordinal])
            {
                return Err(invalid(
                    import.span,
                    "The alias needs its exact original import route.",
                ));
            }
            let target = match route.target() {
                RowTarget::Own { source } => routes
                    .plan()
                    .sources()
                    .get(*source)
                    .map(|source| source.owner),
                RowTarget::Standard { source } => routes
                    .modules()
                    .sources()
                    .get(*source)
                    .map(|source| source.module()),
                RowTarget::Dependency { module, .. } => Some(module),
            }
            .ok_or_else(|| invalid(import.span, "The alias needs its admitted original target."))?;
            if namespace_index
                .get(target, &mut |count| imports.admit_work(count))?
                .is_none()
            {
                return Err(invalid(
                    import.span,
                    "Every import target needs a selected or prepared namespace.",
                ));
            }
            budget.reserve(2 * import.alias.len() + identity_bytes(target))?;
            imports.admit_work(
                lookup_work(routed.len(), import.alias.len())
                    .saturating_mul(2)
                    .saturating_add(2 * import.alias.len() + identity_bytes(target) + 2),
            )?;
            aliases.insert(import.alias.clone(), target.clone());
            alias_origins.insert(import.alias.clone(), import.alias_span);
        }
        let alias_bytes = tree::<String, ModuleIdentity>(aliases.len())
            + tree::<String, Span>(alias_origins.len())
            + aliases
                .iter()
                .map(|(name, owner)| name.capacity() + namespace::owner_bytes(owner))
                .sum::<usize>()
            + alias_origins.keys().map(String::capacity).sum::<usize>();
        let admitted_aliases = budget.used() - before_aliases;
        if alias_bytes > admitted_aliases {
            budget.reserve(alias_bytes - admitted_aliases)?;
        } else {
            budget.release(admitted_aliases - alias_bytes);
        }
        // Missing import aliases copy their own alternative list and Core.
        imports.admit_work(aliases.len() + 1)?;
        let alias_alternatives = aliases
            .keys()
            .fold(4usize, |bytes, name| bytes.saturating_add(name.len()));
        budget.reserve(
            alias_alternatives
                .saturating_mul(2)
                .saturating_add((aliases.len() + 1).saturating_mul(3 * size_of::<String>())),
        )?;
        // The retained cursor is borrowed for this entire resolver lifetime.
        // Its RefCell only permits sequential calls from the shared rewrite.
        {
            let cursor = RefCell::new(&mut *imports);
            let charge = |count| cursor.borrow_mut().admit_work(count);
            let own_namespace = namespace_index
                .get(original.owner, &mut |count| charge(count))?
                .ok_or_else(|| {
                    invalid(
                        budget.span(),
                        "The resolver needs its exact original namespace.",
                    )
                })?;
            let origin = ModuleOrigin::Resolved;
            let diagnostic_budget = RefCell::new(&mut *budget);
            let reserve_diagnostic = |bytes| diagnostic_budget.borrow_mut().reserve(bytes);
            let resolver = Resolver {
                unqualified_root: false,
                namespace_work: Some(&charge),
                namespace_diagnostics: Some(&reserve_diagnostic),
                namespace_index: Some(&namespace_index),
                own_namespace: Some(own_namespace),
                origin: &origin,
                standard_calls: calls,
                domain: original.owner.domain().expect("Local module domain"),
                owner: original.owner,
                linked_symbols: Some(linked_symbols),
                source: original.source,
                symbols: namespaces,
                aliases,
                alias_origins,
                adapter_bridges: None,
            };
            // Design 61: the owner module's bridge bindings, with their source
            // types resolved here; a declaration of the same name collides.
            let mut module_bridges = BTreeMap::new();
            if let Some(table) = bridges {
                module_bridges = table.module(original.owner);
                for bridge in module_bridges.values_mut() {
                    if resolver.declares_value(&bridge.binding)? {
                        return Err(crate::package::native::native_error_at(
                            format!(
                                "module {} declares {}, which its native declaration reserves as a bridge binding",
                                resolver.domain, bridge.binding
                            ),
                            rava_source::native::NativeReason::InvalidConfiguration,
                            table.path(bridge),
                            bridge.origin,
                        ));
                    }
                    for (_, ty) in &mut bridge.parameters {
                        resolver.ty(ty, &BTreeSet::new())?;
                    }
                    resolver.ty(&mut bridge.result, &BTreeSet::new())?;
                }
                // Bridges are bounded by their declaration's bytes; admit two
                // copies (the module map and the retained Calls rows).
                let bytes = module_bridges.values().fold(0usize, |total, bridge| {
                    total.saturating_add(
                        1024 + 2
                            * (bridge.binding.len()
                                + bridge.key.len()
                                + bridge.adapter_key.len()
                                + bridge.path.len()),
                    )
                });
                diagnostic_budget
                    .borrow_mut()
                    .reserve(bytes.saturating_mul(2))?;
                calls
                    .borrow_mut()
                    .adapter_bridges
                    .extend(module_bridges.values().cloned());
            }
            let resolver = Resolver {
                adapter_bridges: (!module_bridges.is_empty()).then_some(&module_bridges),
                ..resolver
            };
            super::super::rewrite::append(
                &resolver,
                original.owner.clone(),
                module.clone(),
                linked,
            )?;
        }
        // Owned syntax/Calls remain in their conservative admitted capacity
        // bound. Alias trees and lexical/generic sets have now dropped.
        budget.release(budget.used() - before_aliases);
        budget.release(scope);
    }
    budget.release(diagnostic_peak);
    let index_bytes = namespace_index.metadata_bytes();
    drop(namespace_index);
    budget.release(index_bytes);
    Ok(())
}
