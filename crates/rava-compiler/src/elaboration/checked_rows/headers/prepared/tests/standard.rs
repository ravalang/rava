//! Preparation uses the real once-checked captured Standard union.
use super::*;
use crate::{
    elaboration::checked_rows::{RowAuthorities, standard as standard_owner},
    package::local::all_rows::standard::{
        PARSE_COUNT, ParsedStandard, StandardPlan, test_support as standard_support,
    },
    standard::StandardContext,
};

const DOMAINS: &[&str] = &["Rava.Arguments", "Rava.String"];

fn owned_bytes(imports: &PreparedImports<'_, '_>) -> usize {
    size_of::<PreparedImports>()
        + imports.inventories.capacity() * size_of::<CommonHeaderInventory>()
        + imports
            .inventories
            .iter()
            .map(|headers| headers.metadata_bytes() - size_of::<CommonHeaderInventory>())
            .sum::<usize>()
        + imports.standard.as_ref().map_or(0, |headers| {
            headers.metadata_bytes() - size_of::<StandardHeaderInventory>()
        })
        + imports.sources.capacity() * size_of::<CheckedSourceModule>()
        + imports.keys.capacity() * size_of::<&SymbolKey>()
        + imports.semantic.capacity() * size_of::<PreparedHeader>()
        + imports
            .semantic_headers()
            .map(|(form, _)| {
                form.metadata_bytes() - size_of::<super::super::super::AdmittedHeader>()
            })
            .sum::<usize>()
}

#[test]
fn real_standard_snapshots_keys_and_singletons_join_the_receiving_inventory() {
    let context = StandardContext::from_root("/absent-prepared-standard-owner");
    let modules = standard_support::modules(DOMAINS, &context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    PARSE_COUNT.with(|count| count.set(0));
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    standard_owner::CHECK_COUNT.with(|count| count.set(0));
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let extra = extra(&schedule, &local, &plans)
        + parsed.metadata_bytes()
        + plan.metadata_bytes()
        + id.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &[], Some(&id), extra).unwrap();
    assert_eq!(imports.metadata_bytes(), owned_bytes(&imports));
    assert!(imports.inventories.is_empty() && imports.standard.is_some());
    assert_eq!(imports.source_modules().len(), plan.sources().len());
    assert!(
        imports
            .sources
            .windows(2)
            .all(|pair| pair[0].owner() < pair[1].owner())
    );
    assert!(imports.keys.windows(2).all(|pair| pair[0] < pair[1]));
    let mut ordinary_keys: Vec<_> = imports
        .source_modules()
        .iter()
        .flat_map(|source| source.declarations().map(|declaration| declaration.key()))
        .collect();
    ordinary_keys.sort();
    assert_eq!(imports.keys().collect::<Vec<_>>(), ordinary_keys);

    for original in plan.sources() {
        let source = imports.headers(original.owner).unwrap();
        assert!(std::ptr::eq(source.source().snapshot(), original.source));
        for declaration in source.source().declarations() {
            assert!(imports.keys().any(|key| key == declaration.key()));
        }
        for declaration in source.declarations() {
            assert!(std::ptr::eq(
                source.get(declaration.key()).unwrap(),
                declaration
            ));
        }
    }
    let headers = imports.standard.as_ref().unwrap();
    headers.assert_charged_query_oracles(
        at,
        modules.metadata_bytes() + store.metadata_bytes() + imports.metadata_bytes() + extra,
    );
    for original in plan.sources() {
        assert!(std::ptr::eq(
            headers
                .source_module(original.owner, at)
                .unwrap()
                .snapshot(),
            original.source,
        ));
    }
    for entry in headers.declarations() {
        assert!(std::ptr::eq(headers.get(entry.key()).unwrap(), entry));
    }
    for original in plan.sources() {
        let expected = imports
            .headers(original.owner)
            .unwrap()
            .declarations()
            .len();
        let remaining = imports.work.remaining();
        imports.with_headers_and_work(original.owner, |view, work| {
            work(3).unwrap();
            let view = view.unwrap();
            assert!(std::ptr::eq(view.source().snapshot(), original.source));
            assert_eq!(view.declarations().len(), expected);
        });
        assert_eq!(imports.work.remaining(), remaining - 3);
    }
    assert!(imports.keys().any(|key| key.kind == SymbolKind::Field));
    assert!(imports.keys().any(|key| key.kind == SymbolKind::Case));
    for (form, family) in imports.semantic_headers() {
        assert!(matches!(form.key().module, ModuleIdentity::Standard { .. }));
        if let Some(family) = family {
            let members = store.members(family, at).unwrap();
            assert_eq!(members.len(), 1);
            assert_eq!(
                &store
                    .function(&members[0], at)
                    .unwrap()
                    .origin()
                    .declaration,
                form.key()
            );
        }
    }
    let calls = super::receiver::receiving(&imports);
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let mut budget = Budget::package(MAXIMUM, at, "receiver Standard inventory metadata bytes");
    budget
        .reserve(super::receiver::baseline(
            &imports,
            &calls,
            extra + routes.metadata_bytes(),
        ))
        .unwrap();
    imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .unwrap();
    let entry = imports
        .semantic
        .iter()
        .find(|entry| entry.family.is_some())
        .unwrap();
    let family = entry.family.as_ref().unwrap();
    let member = &store.members(family, at).unwrap()[0];
    let count = store.function_lookup_count(member, at).unwrap();
    assert!(count > 0 && count < rava_core::MAX_FUNCTIONS);
    let mut query = Work::new(at);
    query.step(1).unwrap();
    query.function_lookup(count, entry.key).unwrap();
    let remaining = 1
        + (crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - query.remaining())
        - 1;
    imports
        .work
        .step(imports.work.remaining() - remaining)
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let error = semantic::validate_standard_family(
        &store,
        &id,
        imports.standard.as_ref().unwrap(),
        entry.key,
        family,
        &mut imports.work,
        at,
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
    assert_eq!(imports.work.remaining(), 0);
    assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
    assert_eq!(store.metadata_bytes(), store_bytes);
    PARSE_COUNT.with(|count| assert_eq!(count.get(), plan.sources().len()));
    standard_owner::CHECK_COUNT.with(|count| assert_eq!(count.get(), 1));
}

#[test]
fn standard_handles_need_exact_capture_store_and_nonempty_inventory() {
    let context = StandardContext::from_root("/absent-prepared-standard-substitutions");
    let modules = standard_support::modules(&["Rava.Arguments"], &context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let extra = extra(&schedule, &local, &plans) + parsed.metadata_bytes() + plan.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let error = PreparedImports::new(&routes, &store, &[], None, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);
    let mut foreign = CheckedRowStore::new(4096, at).unwrap();
    let foreign_id = standard_owner::check_and_store(&mut foreign, &plan, 4096)
        .unwrap()
        .unwrap();
    let error = PreparedImports::new(&routes, &store, &[], Some(&foreign_id), extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);

    let equal = standard_support::modules(&["Rava.Arguments"], &context);
    let equal_schedule = RowSchedule::new(&equal, 0).unwrap();
    let equal_local = ParsedOriginals::new(&equal_schedule, 0).unwrap();
    let equal_plans = RowPlans::new(&equal_schedule, &equal_local, 0).unwrap();
    let equal_routes =
        RowRoutes::new(&equal_schedule, &equal_plans.plans()[0], &store, &[], 4096).unwrap();
    let error = PreparedImports::new(&equal_routes, &store, &[], Some(&id), 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &equal);

    let empty = standard_support::modules(&[], &context);
    let empty_schedule = RowSchedule::new(&empty, 0).unwrap();
    let empty_local = ParsedOriginals::new(&empty_schedule, 0).unwrap();
    let empty_plans = RowPlans::new(&empty_schedule, &empty_local, 0).unwrap();
    let empty_routes =
        RowRoutes::new(&empty_schedule, &empty_plans.plans()[0], &store, &[], 4096).unwrap();
    let error = PreparedImports::new(&empty_routes, &store, &[], Some(&id), 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &empty);
    assert!(
        PreparedImports::new(&empty_routes, &store, &[], None, 4096)
            .unwrap()
            .sources
            .is_empty()
    );
}

#[test]
fn standard_preparation_receipts_repeat_at_exact_and_short_live_baselines() {
    let context = StandardContext::from_root("/absent-prepared-standard-budget");
    let modules = standard_support::modules(DOMAINS, &context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let extra = extra(&schedule, &local, &plans) + parsed.metadata_bytes() + plan.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let imports = PreparedImports::new(&routes, &store, &[], Some(&id), extra).unwrap();
    let retained = imports.metadata_bytes();
    let peak = imports.peak_metadata_bytes();
    assert_eq!(retained, owned_bytes(&imports));
    assert!(peak >= retained + super::super::super::inventory::query_work_metadata_bytes());
    drop(imports);
    let exact = MAXIMUM
        - modules.metadata_bytes()
        - routes.metadata_bytes()
        - store.metadata_bytes()
        - peak;
    for _ in 0..2 {
        let imports = PreparedImports::new(&routes, &store, &[], Some(&id), exact).unwrap();
        assert_eq!(imports.metadata_bytes(), retained);
        assert_eq!(imports.peak_metadata_bytes(), peak);
        drop(imports);
        let error = PreparedImports::new(&routes, &store, &[], Some(&id), exact + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, &modules);
    }
}

#[test]
fn local_and_standard_equal_type_names_keep_distinct_canonical_origins() {
    let context = StandardContext::from_root("/absent-prepared-standard-local");
    let mut nodes = standard_support::nodes(DOMAINS, ROOT);
    nodes[0].manifest = crate::elaboration::checked_rows::test_support::snapshot(
        "/prepared/app/rava.toml",
        &format!(
            "{PROJECT}[modules]\nApp='main.rava'\n[standard]\nmodules=['Rava.Arguments','Rava.String']\n[dependencies.Child]\npath='../child/rava.toml'\n"
        ),
    );
    nodes[0].local_edges.push(("Child".into(), 1));
    nodes.push(node(
        "child",
        &library("Child"),
        &[("main.rava", "domain Child\npublic type ScalarRange has\n  value of Int\npublic def answer() ret Int =\n  return 42\n")],
        &[],
    ));
    let modules =
        standard_support::capture(nodes, standard_support::inputs(DOMAINS), &context).unwrap();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let (mut store, completed) = complete(&modules, &schedule, &plans);
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let bindings = bindings(&completed);
    let extra = extra(&schedule, &local, &plans) + parsed.metadata_bytes() + plan.metadata_bytes();
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &bindings, Some(&id), extra).unwrap();
    let equal: Vec<_> = imports
        .keys()
        .filter(|key| key.kind == SymbolKind::Record && key.name == ["ScalarRange"])
        .collect();
    assert_eq!(equal.len(), 2);
    assert!(matches!(equal[0].module, ModuleIdentity::Local { .. }));
    assert!(matches!(equal[1].module, ModuleIdentity::Standard { .. }));
    let calls = super::receiver::receiving(&imports);
    assert_ne!(
        calls.linked_symbols.as_ref().unwrap().spelling(equal[0]),
        calls.linked_symbols.as_ref().unwrap().spelling(equal[1])
    );
    let authorities = RowAuthorities {
        originals: routes.plan().sources(),
        graph: None,
        example_imports: None,
    };
    let at = authorities.originals[0].source.span(0..0).unwrap();
    let mut budget = Budget::package(MAXIMUM, at, "receiver Standard inventory metadata bytes");
    budget
        .reserve(super::receiver::baseline(
            &imports,
            &calls,
            extra + routes.metadata_bytes(),
        ))
        .unwrap();
    imports
        .validate_receiver(&calls, &authorities, &mut budget)
        .unwrap();
}
