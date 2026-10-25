use super::*;
use crate::package::local::all_rows::{
    originals::{ParsedOriginals, RowPlan, RowPlans},
    schedule::RowSchedule,
};
use rava_source::identity::SymbolKind;
mod support;
use support::*;
mod install;
mod receiver;
mod standard;

#[test]
fn preparation_keeps_empty_modules_private_names_fields_cases_and_common_semantics() {
    let other = CHILD.replace("return 1", "return 2");
    let modules = graph(CHILD, Some(&other), true);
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
    let mut prepared = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    assert!(prepared.matches_routes(&routes));
    assert_eq!(prepared.source_modules().len(), 2);
    assert!(
        prepared
            .source_modules()
            .windows(2)
            .all(|p| p[0].owner() < p[1].owner())
    );
    let keys: Vec<_> = prepared.keys().collect();
    let mut ordinary_keys: Vec<_> = prepared
        .source_modules()
        .iter()
        .flat_map(|source| source.declarations().map(|declaration| declaration.key()))
        .collect();
    ordinary_keys.sort();
    assert_eq!(prepared.keys().collect::<Vec<_>>(), ordinary_keys);

    assert!(keys.windows(2).all(|p| p[0] < p[1]));
    for (kind, name) in [
        (SymbolKind::Function, "helper"),
        (SymbolKind::Alias, "Unused"),
        (SymbolKind::Rule, "positive"),
    ] {
        assert!(
            keys.iter()
                .any(|key| key.kind == kind && key.name == [name])
        );
    }
    assert!(
        keys.iter()
            .any(|key| key.kind == SymbolKind::Field && key.name == ["Box", "item"])
    );
    assert!(
        keys.iter()
            .any(|key| key.kind == SymbolKind::Case && key.name == ["Answer", "No"])
    );
    let semantic: Vec<_> = prepared.semantic_headers().collect();
    assert!(
        semantic
            .iter()
            .any(|(form, family)| form.key().name == ["positive"] && family.is_none())
    );
    assert!(
        semantic
            .iter()
            .any(|(form, family)| form.key().name == ["entries"] && family.is_some())
    );
    assert!(
        semantic
            .iter()
            .any(|(form, _)| form.key().name == ["Secret"])
    );
    assert!(
        !semantic
            .iter()
            .any(|(form, _)| form.key().name == ["helper"] || form.key().name == ["Unused"])
    );
    for source in prepared.source_modules() {
        let view = prepared.headers(source.owner()).unwrap();
        assert!(std::ptr::eq(view.source().snapshot(), source.snapshot()));
        for header in view.declarations() {
            assert!(std::ptr::eq(view.get(header.key()).unwrap(), header));
        }
        if source.owner().domain() == Some("Empty") {
            assert_eq!(view.declarations().len(), 0);
        }
    }
    let bytes = prepared.metadata_bytes();
    for source in prepared.sources.clone() {
        let view = prepared.headers(source.owner()).unwrap();
        let expected = (
            view.source().snapshot() as *const _,
            view.declarations().len(),
            view.declarations().next().map(|header| header as *const _),
        );
        let remaining = prepared.work.remaining();
        let actual = prepared.with_headers_and_work(source.owner(), |view, work| {
            work(7).unwrap();
            let view = view.unwrap();
            (
                view.source().snapshot() as *const _,
                view.declarations().len(),
                view.declarations().next().map(|header| header as *const _),
            )
        });
        assert_eq!(actual, expected);
        assert_eq!(prepared.work.remaining(), remaining - 7);
    }
    let owner = ModuleIdentity::Project {
        domain: "Outside".into(),
    };
    let remaining = prepared.work.remaining();
    let error = prepared.with_headers_and_work(&owner, |view, work| {
        assert!(view.is_none());
        work(remaining + 1).err().unwrap()
    });
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
    assert_eq!(prepared.work.step(1).err().unwrap().code, "E_LIMIT");
    assert_eq!(prepared.metadata_bytes(), bytes);
}

#[test]
fn local_family_validation_admits_nested_searches_on_the_retained_work_cursor() {
    let other = CHILD.replace("return 1", "return 2");
    let modules = graph(CHILD, Some(&other), true);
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
    let entry = imports
        .semantic
        .iter()
        .find(|entry| entry.family.is_some())
        .unwrap();
    let family = entry.family.as_ref().unwrap();
    let at = entry.form.as_ref().unwrap().declaration_span();
    let member = &store.members(family, at).unwrap()[0];
    let count = store.function_lookup_count(member, at).unwrap();
    assert!(count > 0 && count < rava_core::MAX_FUNCTIONS);
    let mut query = Work::new(at);
    query.step(1).unwrap();
    query.function_lookup(count, entry.key).unwrap();
    let remaining = 2
        + (crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - query.remaining())
        - 1;
    imports
        .work
        .step(imports.work.remaining() - remaining)
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let error = semantic::validate_family(
        &store,
        bindings[0].1,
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
}

#[test]
fn complete_transitive_diamond_and_unused_dependencies_share_one_canonical_inventory() {
    let app = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let left = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Left")
    );
    let right = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Right")
    );
    let leaf = library("Leaf");
    let modules = materialize(vec![
        node(
            "app",
            &app,
            &[("main.rava", ROOT)],
            &[("Left", 1), ("Right", 2)],
        ),
        node(
            "left",
            &left,
            &[("main.rava", "domain Left\n")],
            &[("Leaf", 3)],
        ),
        node(
            "right",
            &right,
            &[("main.rava", "domain Right\n")],
            &[("Leaf", 4)],
        ),
        node(
            "leaf-a",
            &leaf,
            &[(
                "main.rava",
                "domain Leaf\npublic def leaf() ret Int =\n  return 1\n",
            )],
            &[],
        ),
        node(
            "leaf-b",
            &leaf,
            &[(
                "main.rava",
                "domain Leaf\npublic def leaf() ret Int =\n  return 1\n",
            )],
            &[],
        ),
    ]);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let all = bindings(&completed);
    let direct = direct(&modules, &completed);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(
        &schedule,
        plans.plans().last().unwrap(),
        &store,
        &direct,
        extra,
    )
    .unwrap();
    let prepared = PreparedImports::local(&routes, &store, &all, extra).unwrap();
    assert_eq!(prepared.source_modules().len(), 3);
    assert_eq!(prepared.keys().count(), 1);
    assert_eq!(prepared.semantic_headers().count(), 1);
    let error = PreparedImports::local(&routes, &store, &direct, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);
    let mut duplicate = all.clone();
    duplicate.insert(0, all[0]);
    let error = PreparedImports::local(&routes, &store, &duplicate, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);
    let mut reversed = all.clone();
    reversed.reverse();
    assert_eq!(
        PreparedImports::local(&routes, &store, &reversed, extra)
            .err()
            .unwrap()
            .code,
        "E_METADATA"
    );
    let foreign =
        CheckedRowStore::new(4096, routes.plan().sources()[0].source.span(0..0).unwrap()).unwrap();
    let error = PreparedImports::local(&routes, &foreign, &all, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &modules);
}

#[test]
fn prepared_originals_reject_equal_byte_recapture_and_foreign_route_authorities() {
    let first = graph(CHILD, None, false);
    let other = graph(CHILD, None, false);
    let schedule = RowSchedule::new(&first, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&first, &schedule, &plans);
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
    let prepared = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let other_schedule = RowSchedule::new(&other, 0).unwrap();
    let other_parsed = ParsedOriginals::new(&other_schedule, 0).unwrap();
    let other_plans = RowPlans::new(&other_schedule, &other_parsed, 0).unwrap();
    let other_routes = RowRoutes::new(
        &other_schedule,
        other_plans.plans().last().unwrap(),
        &store,
        &bindings,
        extra,
    )
    .unwrap();
    assert!(!prepared.matches_routes(&other_routes));
    let error = PreparedImports::local(&other_routes, &store, &bindings, extra)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, &other);
}

#[test]
fn complete_preparation_receipts_are_repeatable_at_exact_and_short_live_baselines() {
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
    let prepared = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let retained = prepared.metadata_bytes();
    let peak = prepared.peak_metadata_bytes();
    assert!(peak >= retained + super::super::inventory::query_work_metadata_bytes());
    let measured = size_of::<PreparedImports>()
        + prepared.inventories.capacity() * size_of::<CommonHeaderInventory>()
        + prepared
            .inventories
            .iter()
            .map(|h| h.metadata_bytes() - size_of::<CommonHeaderInventory>())
            .sum::<usize>()
        + prepared.sources.capacity() * size_of::<CheckedSourceModule>()
        + prepared.keys.capacity() * size_of::<&SymbolKey>()
        + prepared.semantic.capacity() * size_of::<PreparedHeader>()
        + prepared
            .semantic_headers()
            .map(|(form, _)| form.metadata_bytes() - size_of::<super::super::AdmittedHeader>())
            .sum::<usize>();
    assert_eq!(retained, measured);
    drop(prepared);
    let exact = MAXIMUM
        - modules.metadata_bytes()
        - routes.metadata_bytes()
        - store.metadata_bytes()
        - peak;
    for _ in 0..3 {
        let prepared = PreparedImports::local(&routes, &store, &bindings, exact).unwrap();
        assert_eq!(prepared.metadata_bytes(), retained);
        assert_eq!(prepared.peak_metadata_bytes(), peak);
        drop(prepared);
        let error = PreparedImports::local(&routes, &store, &bindings, exact + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, &modules);
    }
    assert_eq!(
        store
            .instance(
                &completed[0].1,
                routes.plan().sources()[0].source.span(0..0).unwrap()
            )
            .unwrap(),
        completed[0].0
    );
}

#[test]
fn empty_standard_and_no_dependencies_keep_the_row_authority() {
    let modules = materialize(vec![node(
        "app",
        &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
        &[("main.rava", ROOT)],
        &[],
    )]);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let (store, completed) = complete(&modules, &schedule, &plans);
    let extra = extra(&schedule, &parsed, &plans);
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let prepared = PreparedImports::local(&routes, &store, &[], extra).unwrap();
    assert!(completed.is_empty() && prepared.source_modules().is_empty());
    assert_eq!(prepared.keys().len(), 0);
    assert_eq!(prepared.semantic_headers().count(), 0);
    assert!(prepared.matches_routes(&routes));
}

#[test]
fn preparation_work_uses_one_exact_original_span_counter() {
    let source =
        crate::elaboration::checked_rows::test_support::snapshot("/prepared/work.rava", ROOT);
    let at = source.span(0..0).unwrap();
    let mut work = Work::new(at);
    work.step(crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK)
        .unwrap();
    let error = work.step(1).err().unwrap();
    assert_eq!(error.code, "E_LIMIT");
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}

#[test]
fn private_rule_identity_comparison_reports_both_original_alternatives() {
    let left = "domain Child\nalias Subject to Int\nrule chosen for Subject =\n  it > 0\npublic def answer() ret Int =\n  return 42\n";
    let changed_definition = left.replace("it > 0", "it > 1");
    let changed_subject = left
        .replace("Subject to Int", "Subject to Bool")
        .replace("it > 0", "it");
    for right in [&changed_definition, &changed_subject] {
        let modules = graph(left, Some(right), false);
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let (store, completed) = complete(&modules, &schedule, &plans);
        let at = plans.plans().last().unwrap().sources()[0]
            .source
            .span(0..0)
            .unwrap();
        let dependency = &completed[0].1;
        assert_eq!(store.dependency_rows(dependency, at).unwrap().len(), 2);
        let headers = store.headers(dependency, at, 0).unwrap();
        let rule = headers
            .declarations()
            .iter()
            .find(|header| header.key().kind == SymbolKind::Rule)
            .unwrap();
        assert!(
            store
                .family(dependency, rule.key(), at, 0)
                .unwrap()
                .is_none()
        );
        let first = headers.project(rule.key(), at, 0).unwrap();
        let mut budget = Budget::package(MAXIMUM, at, "prepared import metadata bytes");
        budget
            .reserve(store.metadata_bytes() + headers.metadata_bytes() + first.metadata_bytes())
            .unwrap();
        let mut work = Work::new(at);
        let error =
            semantic::compare_private_rule(&store, dependency, &first, &mut budget, &mut work)
                .err()
                .unwrap();
        assert_eq!(error.code, "E_INTERFACE");
        assert_eq!(error.labels.len(), 2);
        assert_ne!(error.labels[0].span.file(), error.labels[1].span.file());
        validate(&error, &modules);
    }
}

#[test]
fn recursive_nominals_and_generic_selected_members_close_before_validation() {
    let child = "domain Child\npublic type Node has\n  next of Option of Node\n  and mark of Validated of Int by positive\nrule positive for Int =\n  it > 0\npublic type Team with any T has\n  ids of List of T\ndef entries with any T(from team of Team of (T)) ret List of T =\n  return team.ids\npublic members values of Team of (Int) use entries\n";
    let modules = graph(child, None, false);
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
    let prepared = PreparedImports::local(&routes, &store, &bindings, extra).unwrap();
    let forms: Vec<_> = prepared.semantic_headers().collect();
    assert!(
        forms
            .iter()
            .any(|(form, family)| form.key().name == ["positive"] && family.is_none())
    );
    assert!(
        forms
            .iter()
            .any(|(form, family)| form.key().name == ["entries"] && family.is_some())
    );
    for name in ["Node", "Team", "values"] {
        assert!(forms.iter().any(|(form, _)| form.key().name == [name]));
    }
}
