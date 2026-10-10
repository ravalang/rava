//! The receiver consumes exactly the original inventory prepared before linking.
use super::*;
use crate::{
    elaboration::checked_rows::{RowAuthorities, calls_storage, storage::RetainedSize},
    package::local::LinkedSymbols,
    standard_intrinsics::{Calls, DeclarationOrigin},
};
use rava_core::source_ownership::{SourceDeclaration, SourceOwnership, SourceOwnershipTable};
use std::sync::Arc;

fn local_sources(originals: &[CommonSource<'_>]) -> Vec<SourceOwnership> {
    originals
        .iter()
        .map(|original| {
            crate::source_ownership::collect(
                Arc::new(original.source.clone()),
                original.declarations,
                original.owner.clone(),
            )
        })
        .collect()
}

fn name_sources(imports: &PreparedImports<'_, '_>) -> Vec<SourceOwnership> {
    let mut sources = local_sources(imports.originals);
    // This temporary vector supplies only keys to LinkedSymbols. The receiving
    // ownership table below retains the prepared views' original snapshot Arcs.
    sources.extend(imports.sources.iter().map(|source| {
        SourceOwnership {
            snapshot: Arc::new(source.snapshot().clone()),
            content_digest: source.content_digest().into(),
            module: source.owner().clone(),
            declarations: source
                .declarations()
                .map(|declaration| SourceDeclaration {
                    key: declaration.key().clone(),
                    kind: declaration.key().kind,
                    declaration_span: declaration.declaration_span(),
                })
                .collect(),
        }
    }));
    sources
}

pub(super) fn receiving(imports: &PreparedImports<'_, '_>) -> Calls {
    let sources = name_sources(imports);
    let at = imports.originals[0].source.span(0..0).unwrap();
    let symbols = Arc::new(LinkedSymbols::from_sources(&sources, 4096, Some(at)).unwrap());
    let owners = SourceOwnershipTable::new_row_with_metadata_limit(
        local_sources(imports.originals),
        Vec::new(),
        imports.row,
        imports.source_modules(),
        MAXIMUM - 4096,
    )
    .unwrap()
    .into_table();
    let mut calls = Calls {
        source_ownership: Some(Ok(Arc::new(owners))),
        linked_symbols: Some(symbols.clone()),
        ..Calls::default()
    };
    for source in sources {
        for declaration in source.declarations {
            let key = declaration.key;
            if key.name.len() != 1 {
                continue;
            }
            let public = imports.headers(&key.module).map_or_else(
                || {
                    imports
                        .originals
                        .iter()
                        .find(|source| source.owner == &key.module)
                        .unwrap()
                        .declarations
                        .public
                        .contains(&format!(
                            "{}:{}",
                            match key.kind {
                                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias =>
                                    "type",
                                SymbolKind::Function | SymbolKind::Constant => "value",
                                SymbolKind::Rule => "rule",
                                SymbolKind::Noun => "noun",
                                SymbolKind::Members => "members",
                                _ => unreachable!("top-level declaration"),
                            },
                            key.name[0]
                        ))
                },
                |headers| headers.get(&key).unwrap().public(),
            );
            let name = symbols.spelling(&key).unwrap().to_owned();
            let origin = DeclarationOrigin { key, public };
            if matches!(
                origin.key.kind,
                SymbolKind::Record | SymbolKind::Variant | SymbolKind::Alias
            ) {
                calls.declarations.insert(name, origin);
            } else {
                calls.symbols.insert((origin.key.kind, name), origin);
            }
        }
    }
    calls
}

pub(super) fn baseline(imports: &PreparedImports<'_, '_>, calls: &Calls, extra: usize) -> usize {
    let at = imports.originals[0].source.span(0..0).unwrap();
    let fragment = |_: &rava_source::SourceFragment| true;
    let mut size = RetainedSize::new(MAXIMUM, at, &fragment);
    size.add(size_of::<Calls>()).unwrap();
    calls_storage::add_calls(calls, &mut size, &|_| Ok(())).unwrap();
    imports.modules.metadata_bytes()
        + imports.store.metadata_bytes()
        + imports.metadata_bytes()
        + extra
        + size.peak_bytes()
}

#[test]
fn receiving_uses_one_complete_canonical_inventory_and_preserves_its_work() {
    let modules = graph(CHILD, None, true);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let calls = receiving(&imports);
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let retained = baseline(&imports, &calls, extra + routes.metadata_bytes());
    let at = authorities.originals[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
    budget.reserve(retained + size_of::<Budget>()).unwrap();
    imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .unwrap();
    assert_eq!(budget.used(), retained + size_of::<Budget>());
    let error = imports
        .work
        .step(crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    let error = imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
    assert_eq!(store.metadata_bytes(), imports.store.metadata_bytes());
}

#[test]
fn receiving_rejects_original_slice_names_privacy_missing_forms_and_foreign_origins() {
    let modules = graph(CHILD, None, false);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let copied: Vec<_> = routes
        .plan()
        .sources()
        .iter()
        .map(|source| CommonSource {
            owner: source.owner,
            source: source.source,
            declarations: source.declarations,
        })
        .collect();
    for mutation in 0..8 {
        let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
        let mut calls = receiving(&imports);
        let mut authorities = RowAuthorities {
            originals: routes.plan().sources(),
            graph: None,
            example_imports: None,
        };
        match mutation {
            0 => authorities.originals = &copied,
            1 => {
                let mut sources = name_sources(&imports);
                for source in &mut sources {
                    source
                        .declarations
                        .retain(|d| d.key.kind != SymbolKind::Field);
                }
                calls.linked_symbols = Some(Arc::new(
                    LinkedSymbols::from_sources(&sources, 4096, None).unwrap(),
                ));
            }
            2 => {
                let (name, origin) = calls
                    .symbols
                    .iter()
                    .find(|(_, origin)| origin.key.name == ["helper"])
                    .map(|(name, origin)| (name.clone(), origin.clone()))
                    .unwrap();
                calls.symbols.remove(&name);
                calls
                    .symbols
                    .insert((name.0, "wrong receiving name".into()), origin);
            }
            3 => {
                calls
                    .symbols
                    .values_mut()
                    .find(|origin| origin.key.name == ["helper"])
                    .unwrap()
                    .public = true;
            }
            4 => {
                calls
                    .symbols
                    .retain(|_, origin| origin.key.name != ["positive"]);
            }
            5 => {
                calls
                    .symbols
                    .values_mut()
                    .find(|origin| origin.key.name == ["helper"])
                    .unwrap()
                    .key
                    .module = ModuleIdentity::Project {
                    domain: "Foreign".into(),
                };
            }
            6 => {
                let before = calls.declarations.len();
                calls
                    .declarations
                    .retain(|_, origin| origin.key.name != ["Box"]);
                assert_eq!(calls.declarations.len() + 1, before);
            }
            7 => {
                let (name, origin) = calls
                    .symbols
                    .iter()
                    .find(|(_, origin)| origin.key.name == ["helper"])
                    .map(|(name, origin)| (name.clone(), origin.clone()))
                    .unwrap();
                calls.symbols.remove(&name);
                calls.symbols.insert((SymbolKind::Constant, name.1), origin);
            }
            _ => unreachable!(),
        }
        let at = routes.plan().sources()[0].source.span(0..0).unwrap();
        let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
        budget
            .reserve(baseline(&imports, &calls, extra + routes.metadata_bytes()))
            .unwrap();
        let error = imports
            .validate_receiver(&calls, &authorities, &mut budget)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA", "mutation {mutation}");
        validate(&error, &modules);
    }
}

#[test]
fn receiving_imports_reject_equal_byte_rewrapped_snapshots_and_keep_exact_peak() {
    let modules = graph(CHILD, None, false);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let at = authorities.originals[0].source.span(0..0).unwrap();
    let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let mut calls = receiving(&imports);
    let child = &plans.plans()[0];
    let rewrapped = SourceOwnershipTable::new_row_with_metadata_limit(
        local_sources(child.sources()),
        Vec::new(),
        child.originals().row(),
        &[],
        MAXIMUM - 4096,
    )
    .unwrap()
    .into_table();
    let changed = [rewrapped.module(imports.sources[0].owner()).unwrap()];
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_row_with_metadata_limit(
            local_sources(imports.originals),
            Vec::new(),
            imports.row,
            &changed,
            MAXIMUM - 4096,
        )
        .unwrap()
        .into_table(),
    )));
    let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
    budget.reserve(extra).unwrap();
    let error = imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);

    let calls = receiving(&imports);
    let retained = baseline(&imports, &calls, extra + routes.metadata_bytes());
    let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
    budget.reserve(retained).unwrap();
    imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .unwrap();
    let peak = budget.peak() - retained;
    assert!(peak > 0);
    for short in [false, true] {
        let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
        let calls = receiving(&imports);
        let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
        budget.reserve(MAXIMUM - peak + usize::from(short)).unwrap();
        let result = imports.validate_receiver(&calls, &authorities, &mut budget);
        if short {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, &modules);
        } else {
            result.unwrap();
            assert_eq!(budget.peak(), MAXIMUM);
            assert_eq!(budget.used(), MAXIMUM - peak);
        }
    }
}

#[test]
fn receiving_lookup_bytes_use_the_preparation_counter_before_index_searches() {
    let mut child = "domain Child\npublic def answer() ret Int =\n  return 42\n".to_owned();
    for ordinal in 0..8 {
        child.push_str(&format!(
            "def helper{ordinal}{}() ret Int =\n  return 1\n",
            "long".repeat(40)
        ));
    }
    let modules = graph(&child, None, false);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let calls = receiving(&imports);
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let at = authorities.originals[0].source.span(0..0).unwrap();
    let retained = baseline(&imports, &calls, extra + routes.metadata_bytes());
    let store_before = store.metadata_bytes();
    let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
    budget.reserve(retained).unwrap();
    // Identity construction has already used this cursor. The large metadata
    // allowance leaves the refusal specifically at the remaining lookup work.
    let remaining = imports.work.remaining();
    assert!(remaining > 2000);
    imports.work.step(remaining - 2000).unwrap();
    let error = imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    let quantity = error
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .find_map(|fact| match &fact.value {
            rava_source::diagnostic::FactValue::Budget {
                name,
                maximum: Some(maximum),
                observed: Some(observed),
                ..
            } => Some((name.as_str(), *maximum, *observed)),
            _ => None,
        })
        .unwrap();
    assert_eq!(quantity.0, "prepared import work");
    assert_eq!(
        quantity.1,
        crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64
    );
    assert!(quantity.2 > quantity.1);
    assert_eq!(store.metadata_bytes(), store_before);
    validate(&error, &modules);
}

#[test]
fn returned_original_equality_has_its_own_exact_and_short_shared_work_admission() {
    let modules = graph(CHILD, None, false);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let calls = receiving(&imports);
    let owners = calls.source_ownership.as_ref().unwrap().as_ref().unwrap();
    let expected = imports
        .source_modules()
        .iter()
        .flat_map(|source| source.declarations())
        .find(|declaration| declaration.key().kind == SymbolKind::Field)
        .unwrap();
    let at = routes.plan().sources()[0].source.span(0..0).unwrap();
    let mut measured = Work::new(at);
    let actual = owners
        .declaration_with_work(expected.key(), &mut |count| measured.step(count))
        .unwrap()
        .unwrap();
    let query_work =
        crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - measured.remaining();
    super::super::receiver::original_declaration(&actual, &expected, &mut measured, at).unwrap();
    let equality_work = crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK
        - measured.remaining()
        - query_work;
    assert!(query_work > 0 && equality_work > expected.content_digest().len());
    assert!(std::ptr::eq(actual.snapshot(), expected.snapshot()));
    let stored = store.metadata_bytes();
    let concurrent = baseline(&imports, &calls, extra + routes.metadata_bytes())
        - modules.metadata_bytes()
        - stored
        - routes.metadata_bytes();
    for shortage in [0, 1] {
        // The first preparation and receiving Calls stay live with the borrowed
        // exact originals; count them beside this second preparation.
        let mut imports = PreparedImports::local(&routes, &store, &bindings, concurrent).unwrap();
        let prepared = imports.metadata_bytes();
        let remaining = imports.work.remaining();
        assert!(remaining > query_work + equality_work);
        imports
            .work
            .step(remaining - query_work - equality_work + shortage)
            .unwrap();
        let actual = owners
            .declaration_with_work(expected.key(), &mut |count| imports.work.step(count))
            .unwrap()
            .unwrap();
        assert_eq!(imports.work.remaining(), equality_work - shortage);
        let result =
            super::super::receiver::original_declaration(&actual, &expected, &mut imports.work, at);
        if shortage == 0 {
            result.unwrap();
            assert_eq!(actual.declaration_span(), expected.declaration_span());
            assert_eq!(actual.content_digest(), expected.content_digest());
            assert!(std::ptr::eq(actual.snapshot(), expected.snapshot()));
        } else {
            let error = result.unwrap_err();
            assert_eq!(
                error,
                crate::package::diagnostics::limit(
                    "prepared import work",
                    crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64,
                    crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64 + 1,
                    Some(at),
                )
            );
            validate(&error, &modules);
        }
        assert_eq!(imports.work.remaining(), 0);
        assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(store.metadata_bytes(), stored);
        assert_eq!(imports.metadata_bytes(), prepared);
    }
}

#[test]
fn complete_grouped_receiver_preserves_exact_work_and_rejects_reordered_keys() {
    let modules = graph(CHILD, None, true);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let at = authorities.originals[0].source.span(0..0).unwrap();
    let stored = store.metadata_bytes();
    let needed = {
        let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
        assert!(imports.sources.iter().any(|source| {
            source.owner().domain() == Some("Empty") && source.declarations().len() == 0
        }));
        let calls = receiving(&imports);
        let retained = baseline(&imports, &calls, extra + routes.metadata_bytes());
        let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
        budget.reserve(retained).unwrap();
        let before = imports.work.remaining();
        imports
            .validate_receiver(&calls, &authorities, &mut budget)
            .unwrap();
        assert_eq!(budget.used(), retained);
        before - imports.work.remaining()
    };
    assert!(needed > 0);
    for shortage in [0, 1] {
        let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
        let calls = receiving(&imports);
        let prepared = imports.metadata_bytes();
        let owners = calls.source_ownership.as_ref().unwrap().as_ref().unwrap();
        let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
        budget
            .reserve(baseline(&imports, &calls, extra + routes.metadata_bytes()))
            .unwrap();
        imports
            .work
            .step(imports.work.remaining() - needed + shortage)
            .unwrap();
        let result = imports.validate_receiver(&calls, &authorities, &mut budget);
        if shortage == 0 {
            result.unwrap();
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, &modules);
        }
        assert_eq!(imports.work.remaining(), 0);
        assert_eq!(store.metadata_bytes(), stored);
        assert_eq!(imports.metadata_bytes(), prepared);
        for source in &imports.sources {
            let original = owners.module(source.owner()).unwrap();
            assert!(std::ptr::eq(original.snapshot(), source.snapshot()));
            assert_eq!(original.content_digest(), source.content_digest());
        }
    }
    let mut imports = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let calls = receiving(&imports);
    assert!(imports.keys.len() > 1);
    imports.keys.swap(0, 1);
    let mut budget = Budget::package(MAXIMUM, at, "receiver inventory metadata bytes");
    budget
        .reserve(baseline(&imports, &calls, extra + routes.metadata_bytes()))
        .unwrap();
    let error = imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .unwrap_err();
    assert_eq!(error.code, "E_METADATA");
    assert_eq!(
        error.message.as_ref(),
        "Prepared keys need the exact ordered imported receiving inventory."
    );
    validate(&error, &modules);
    assert_eq!(store.metadata_bytes(), stored);
}
