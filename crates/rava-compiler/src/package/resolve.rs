//! Scope-aware symbol resolution over separately parsed syntax trees.
use super::*;
#[derive(Clone, Copy, Eq, PartialEq)]
enum StandaloneNames {
    Original,
    LegacyProject,
    Canonical,
}
mod names;
mod rewrite;
pub(crate) mod row;
pub(crate) mod standard;
mod storage;
use names::{Resolver, Symbols};

impl Package {
    /// Borrow the checked target without copying the caller's import map.
    pub fn import_target<'a>(
        &'a self,
        unit: &'a ModuleUnit,
        alias: &str,
    ) -> Option<&'a ModuleIdentity> {
        if let Some(graph) = &self.resolved_sources {
            let physical = local::PhysicalSourceId::of(&unit.source);
            let imports = graph.imports();
            let start = imports.partition_point(|row| row.physical_source() < physical);
            let end = imports.partition_point(|row| row.physical_source() <= physical);
            imports[start..end]
                .iter()
                .find(|row| row.alias() == alias)
                .map(|row| row.target())
        } else {
            let import = unit
                .ast
                .imports
                .iter()
                .find(|import| import.alias == alias)?;
            self.modules
                .values()
                .find(|target| target.domain == import.domain)
                .map(ModuleUnit::owner)
        }
    }
    pub fn import_targets(&self, unit: &ModuleUnit) -> BTreeMap<String, ModuleIdentity> {
        if let Some(graph) = &self.resolved_sources {
            let physical = local::PhysicalSourceId::of(&unit.source);
            graph
                .imports()
                .iter()
                .filter(|i| i.physical_source() == physical)
                .map(|i| (i.alias().to_owned(), i.target().clone()))
                .collect()
        } else {
            unit.ast
                .imports
                .iter()
                .filter_map(|import| {
                    self.modules
                        .values()
                        .find(|target| target.domain == import.domain)
                        .map(|target| (import.alias.clone(), target.owner().clone()))
                })
                .collect()
        }
    }

    pub(crate) fn linked_with_standard(
        &self,
        complete: bool,
        replacement: Option<(
            rava_source::FileId,
            &std::sync::Arc<rava_source::SourceSnapshot>,
            &ast::Module,
        )>,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_for_selection(complete, replacement, false)
    }
    /// `extra_retained_bytes` excludes the checked graph, which is counted here.
    pub(crate) fn linked_with_standard_with_metadata_limit(
        &self,
        complete: bool,
        replacement: Option<(rava_source::FileId, &Arc<SourceSnapshot>, &ast::Module)>,
        extra_retained_bytes: usize,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_with_retained(complete, replacement, false, extra_retained_bytes)
    }
    pub(super) fn linked_for_selection(
        &self,
        complete: bool,
        replacement: Option<(
            rava_source::FileId,
            &std::sync::Arc<rava_source::SourceSnapshot>,
            &ast::Module,
        )>,
        qualify_standalone: bool,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_with_retained(complete, replacement, qualify_standalone, 0)
    }
    pub(super) fn linked_with_example_retained(
        &self,
        example: &example::PreparedExample<'_>,
        extra_retained_bytes: usize,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_inputs(
            true,
            None,
            StandaloneNames::Original,
            example.metadata_bytes.saturating_add(extra_retained_bytes),
            Some(example),
        )
    }
    pub(super) fn linked_with_retained(
        &self,
        complete: bool,
        replacement: Option<(rava_source::FileId, &Arc<SourceSnapshot>, &ast::Module)>,
        qualify_standalone: bool,
        extra_retained_bytes: usize,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_inputs(
            complete,
            replacement,
            if qualify_standalone {
                StandaloneNames::LegacyProject
            } else {
                StandaloneNames::Original
            },
            extra_retained_bytes,
            None,
        )
    }
    pub(super) fn linked_canonical_standalone(
        &self,
        extra_retained_bytes: usize,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        self.linked_inputs(
            true,
            None,
            StandaloneNames::Canonical,
            extra_retained_bytes,
            None,
        )
    }
    fn linked_inputs(
        &self,
        complete: bool,
        replacement: Option<(rava_source::FileId, &Arc<SourceSnapshot>, &ast::Module)>,
        standalone_names: StandaloneNames,
        extra_retained_bytes: usize,
        example: Option<&example::PreparedExample<'_>>,
    ) -> Result<(ast::Module, crate::standard_intrinsics::Calls), Diagnostic> {
        let standard_calls = std::cell::RefCell::new(crate::standard_intrinsics::Calls {
            profile: self.standard_context.profile(),
            test_registration: self.standard_context.test_registration(),
            ..Default::default()
        });
        fn syntax<'a>(
            unit: &'a ModuleUnit,
            complete: bool,
            replacement: Option<(
                rava_source::FileId,
                &std::sync::Arc<rava_source::SourceSnapshot>,
                &'a ast::Module,
            )>,
        ) -> Result<&'a ast::Module, Diagnostic> {
            match replacement {
                Some((file, _, module)) if unit.source.file() == file => Ok(module),
                _ => unit.syntax(complete),
            }
        }
        let mut symbols = BTreeMap::new();
        let at = self.manifest_source.span(0..0).expect("manifest start");
        let mut owner_budget = interface::admission::Budget::package(
            external::MAX_METADATA_BYTES,
            at,
            "source ownership metadata bytes",
        );
        owner_budget.reserve(self.metadata_bytes().saturating_add(extra_retained_bytes))?;
        let mut source_owners = owner_budget.vector(
            self.modules
                .len()
                .saturating_add(usize::from(example.is_some())),
        )?;
        for (owner, u) in self.modules.iter().chain(
            example
                .into_iter()
                .map(|example| (example.unit.owner(), &example.unit)),
        ) {
            let domain = &u.domain;
            let source_ast = syntax(u, complete, replacement)?;
            let s = Symbols::local(domain, source_ast)?;
            let source = match replacement {
                Some((file, patched, _)) if u.source.file() == file => patched,
                _ => &u.source,
            };
            source_owners.push(crate::source_ownership::collect_with_budget(
                source.clone(),
                source_ast,
                owner,
                (standalone_names == StandaloneNames::LegacyProject
                    && matches!(owner, ModuleIdentity::Standalone { .. }))
                .then_some(domain.as_str()),
                &mut owner_budget,
            )?);
            symbols.insert(owner.clone(), s);
        }
        let linked_symbols = (self.resolved_sources.is_some() || example.is_some())
            .then(|| {
                local::LinkedSymbols::from_sources(
                    &source_owners,
                    // from_sources retains and charges these original rows
                    // throughout its own symbol-index construction.
                    self.metadata_bytes().saturating_add(extra_retained_bytes),
                    self.manifest_source.span(0..0).ok(),
                )
                .map(Arc::new)
            })
            .transpose()?;
        let mut linked = ast::Module::default();
        let bridge_table = self.bridge_table()?;
        for unit in self
            .order
            .iter()
            .map(|owner| &self.modules[owner])
            .chain(example.into_iter().map(|example| &example.unit))
        {
            let owner = unit.owner();
            let domain = &unit.domain;
            let m = syntax(unit, complete, replacement)?.clone();
            let original_source = &unit.source;
            let source = match replacement {
                Some((file, patched, _)) if original_source.file() == file => patched,
                _ => original_source,
            };
            let r = Resolver {
                namespace_work: None,
                namespace_diagnostics: None,
                namespace_index: None,
                own_namespace: None,
                unqualified_root: standalone_names == StandaloneNames::Original
                    && example.is_none()
                    && self.standalone_root.as_deref() == Some(domain.as_str()),
                origin: &unit.origin,
                owner,
                linked_symbols: linked_symbols.as_deref(),
                standard_calls: &standard_calls,
                adapter_bridges: None,
                source,
                alias_origins: m
                    .imports
                    .iter()
                    .map(|i| (i.alias.clone(), i.alias_span))
                    .collect(),
                domain,
                symbols: &symbols,
                aliases: if let Some(example) =
                    example.filter(|example| example.unit.owner() == owner)
                {
                    example
                        .imports
                        .iter()
                        .map(|import| (import.alias().to_owned(), import.target().clone()))
                        .collect()
                } else if self.resolved_sources.is_some() {
                    self.import_targets(unit)
                } else {
                    m.imports
                        .iter()
                        .filter_map(|i| {
                            self.modules
                                .values()
                                .find(|u| u.domain == i.domain)
                                .map(|u| (i.alias.clone(), u.owner().clone()))
                        })
                        .collect()
                },
            };
            let module_identity = if standalone_names == StandaloneNames::LegacyProject
                && matches!(owner, ModuleIdentity::Standalone { .. })
            {
                ModuleIdentity::Project {
                    domain: domain.clone(),
                }
            } else {
                owner.clone()
            };
            // Design 61: the owner module's bridges, with their source types
            // resolved in this module; a declaration of the same name collides.
            let mut bridges = BTreeMap::new();
            if let Some(table) = &bridge_table {
                bridges = table.module(owner);
                for bridge in bridges.values_mut() {
                    if r.declares_value(&bridge.binding)? {
                        return Err(native::native_error_at(
                            format!(
                                "module {domain} declares {}, which its native declaration reserves as a bridge binding",
                                bridge.binding
                            ),
                            rava_source::native::NativeReason::InvalidConfiguration,
                            table.path(bridge),
                            bridge.origin,
                        ));
                    }
                    for (_, ty) in &mut bridge.parameters {
                        r.ty(ty, &BTreeSet::new())?;
                    }
                    r.ty(&mut bridge.result, &BTreeSet::new())?;
                }
                standard_calls
                    .borrow_mut()
                    .adapter_bridges
                    .extend(bridges.values().cloned());
            }
            let r = Resolver {
                adapter_bridges: (!bridges.is_empty()).then_some(&bridges),
                ..r
            };
            rewrite::append(&r, module_identity, m, &mut linked)?;
        }
        let mut calls = standard_calls.into_inner();
        calls
            .adapter_bridges
            .sort_by_key(|bridge| (bridge.adapter, bridge.operation));
        calls.linked_symbols = linked_symbols;
        calls.source_ownership = Some(match self.resolved_sources.as_deref() {
            Some(graph) if example.is_some() => {
                crate::source_ownership::check_resolved_with_example(
                    source_owners,
                    graph,
                    calls
                        .linked_symbols
                        .as_ref()
                        .map_or(0, |s| s.metadata_bytes())
                        .saturating_add(extra_retained_bytes),
                )
            }
            Some(graph) => crate::source_ownership::check_resolved(
                source_owners,
                graph,
                calls
                    .linked_symbols
                    .as_ref()
                    .map_or(0, |s| s.metadata_bytes())
                    .saturating_add(extra_retained_bytes),
            ),
            None if example.is_some() => crate::source_ownership::check_standalone_with_example(
                source_owners,
                external::MAX_METADATA_BYTES
                    .saturating_sub(self.metadata_bytes())
                    .saturating_sub(extra_retained_bytes)
                    .saturating_sub(
                        calls
                            .linked_symbols
                            .as_ref()
                            .map_or(0, |s| s.metadata_bytes()),
                    ),
            ),
            None if self.immutable_metadata_bytes != 0 => {
                crate::source_ownership::check_with_remaining(
                    source_owners,
                    external::MAX_METADATA_BYTES
                        .saturating_sub(self.immutable_metadata_bytes)
                        .saturating_sub(extra_retained_bytes),
                )
            }
            None => crate::source_ownership::check(source_owners),
        });
        if let (Some(symbols), Some(Ok(owners))) = (&calls.linked_symbols, &calls.source_ownership)
        {
            use crate::elaboration::presentation::NamePresentation;
            let at = self.manifest_source.span(0..0).expect("manifest start");
            let names = match (&self.resolved_sources, example) {
                (None, Some(example)) => NamePresentation::standalone_example(
                    self.metadata_bytes(),
                    symbols.clone(),
                    owners.clone(),
                    extra_retained_bytes,
                    &linked.public,
                    at,
                    example.imports.clone(),
                ),
                (Some(graph), Some(example)) => NamePresentation::new_with_example(
                    graph.clone(),
                    symbols.clone(),
                    owners.clone(),
                    extra_retained_bytes,
                    &linked.public,
                    at,
                    Some(example.imports.clone()),
                ),
                (Some(graph), None) => NamePresentation::new(
                    graph.clone(),
                    symbols.clone(),
                    owners.clone(),
                    extra_retained_bytes,
                    &linked.public,
                    at,
                ),
                (None, None) => {
                    unreachable!("standalone canonical names require a generated consumer")
                }
            }?;
            calls.presentation = Some(Arc::new(names));
        }
        Ok((linked, calls))
    }
}
