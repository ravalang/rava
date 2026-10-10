use super::super::{
    originals::{ParsedOriginals, RowPlans},
    schedule::RowSchedule,
    test_support::*,
};
use super::*;
use crate::{
    elaboration::checked_rows::store::CheckedRowStore,
    package::local::configured_modules::ConfiguredModuleSet,
};
use rava_source::{diagnostic::FactValue, identity::SymbolKind};

fn checked<T>(
    modules: &ConfiguredModuleSet,
    operation: impl FnOnce(&RowRoutes<'_, '_, '_>, usize) -> T,
) -> T {
    let schedule = RowSchedule::new(modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let at = modules.discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .unwrap();
    let store = CheckedRowStore::new(0, at).unwrap();
    let extra = schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes()
        + store.metadata_bytes()
        + 2048;
    let routes = RowRoutes::new(
        &schedule,
        &plans.plans()[0],
        &store,
        &[],
        parsed.metadata_bytes() + plans.metadata_bytes() + 2048,
    )
    .unwrap();
    operation(&routes, extra)
}
fn rich() -> ConfiguredModuleSet {
    materialize(
        vec![node(
            "app",
            &format!("{PROJECT}[modules]\nApp='main.rava'\n'App.Empty'='empty.rava'\n"),
            &[
                (
                    "main.rava",
                    "domain App\r\n# olá\r\ntype Item has\r\n  value of Int\r\ntype Choice is either\r\n  Ready\r\npublic def answer() ret Int =\r\n  return 42\r\n",
                ),
                ("empty.rava", "domain App.Empty\r\n"),
            ],
            &[],
        )],
        None,
    )
}
fn observation(error: &Diagnostic) -> (u64, u64) {
    error
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .find_map(|fact| {
            if let FactValue::Budget {
                maximum: Some(maximum),
                observed: Some(observed),
                ..
            } = fact.value
            {
                Some((maximum, observed))
            } else {
                None
            }
        })
        .unwrap()
}
#[test]
fn collected_row_retains_exact_originals_empty_modules_and_field_case_keys() {
    let modules = rich();
    checked(&modules, |routes, extra| {
        let row = RowOwnership::collect(routes, &[], extra).unwrap();
        for common in routes.plan().sources() {
            let view = row.table().module(common.owner).unwrap();
            assert_eq!(view.snapshot().file(), common.source.file());
            assert_eq!(view.snapshot().revision(), common.source.revision());
            assert!(std::ptr::eq(view.snapshot().name(), common.source.name()));
            assert!(std::ptr::eq(view.snapshot().text(), common.source.text()));
            assert_eq!(
                view.content_digest(),
                crate::package::hash(common.source.text().as_bytes())
            );
            for declaration in view.declarations() {
                assert!(common.source.slice(declaration.declaration_span()).is_ok());
            }
            if let ModuleIdentity::Local { domain, .. } = common.owner {
                if domain == "App.Empty" {
                    assert_eq!(view.declarations().len(), 0);
                } else {
                    let kinds: Vec<_> = view
                        .declarations()
                        .map(|declaration| declaration.key().kind)
                        .collect();
                    assert!(kinds.contains(&SymbolKind::Field));
                    assert!(kinds.contains(&SymbolKind::Case));
                    assert!(view.snapshot().text().contains("olá\r\n"));
                }
            }
        }
        assert_eq!(
            row.metadata_bytes(),
            size_of::<RowOwnership>()
                + ARC_CONTROL
                + row.table().metadata_bytes()
                + routes.plan().sources().len() * (size_of::<SourceSnapshot>() + ARC_CONTROL)
        );
        let pointer = Arc::as_ptr(row.table());
        let transferred = row.into_table();
        assert_eq!(Arc::as_ptr(&transferred), pointer);
    });
}
#[test]
fn equal_byte_alternatives_keep_the_selected_path_and_physical_snapshot() {
    let modules = alternatives();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let left = &plans.plans()[0];
    let right = &plans.plans()[1];
    assert_eq!(
        left.sources()[0].source.text(),
        right.sources()[0].source.text()
    );
    assert_ne!(
        left.originals().sources()[0].content().path(),
        right.originals().sources()[0].content().path()
    );
    let fallback = modules.discovery().nodes()[0].manifest_source();
    originals(left.originals(), left.sources(), fallback).unwrap();
    let failure = originals(left.originals(), right.sources(), fallback).unwrap_err();
    validate(&failure, &modules);
    assert!(
        left.sources()[0]
            .source
            .slice(failure.labels[0].span)
            .is_ok()
    );
    for plan in plans.plans() {
        let store = CheckedRowStore::new(0, fallback.span(0..0).unwrap()).unwrap();
        let extra = schedule.metadata_bytes()
            + parsed.metadata_bytes()
            + plans.metadata_bytes()
            + store.metadata_bytes();
        let routes = RowRoutes::new(
            &schedule,
            plan,
            &store,
            &[],
            parsed.metadata_bytes() + plans.metadata_bytes(),
        )
        .unwrap();
        let owned = RowOwnership::collect(&routes, &[], extra).unwrap();
        assert_eq!(
            owned
                .table()
                .module(plan.sources()[0].owner)
                .unwrap()
                .snapshot()
                .file(),
            plan.sources()[0].source.file()
        );
    }
}
#[test]
fn original_join_rejects_missing_extra_foreign_owner_and_changed_snapshot() {
    let modules = rich();
    checked(&modules, |routes, _| {
        let plan = routes.plan();
        let fallback = modules.discovery().nodes()[0].manifest_source();
        let copied = || {
            plan.sources()
                .iter()
                .map(|source| CommonSource {
                    owner: source.owner,
                    source: source.source,
                    declarations: source.declarations,
                })
                .collect::<Vec<_>>()
        };
        let mut missing = copied();
        missing.pop();
        validate(
            &originals(plan.originals(), &missing, fallback).unwrap_err(),
            &modules,
        );
        let mut extra = copied();
        extra.push(CommonSource {
            owner: plan.sources()[0].owner,
            source: plan.sources()[0].source,
            declarations: plan.sources()[0].declarations,
        });
        validate(
            &originals(plan.originals(), &extra, fallback).unwrap_err(),
            &modules,
        );
        let foreign = ModuleIdentity::Local {
            instance: "e".repeat(64),
            domain: "App".into(),
        };
        let mut wrong = copied();
        wrong[0].owner = &foreign;
        validate(
            &originals(plan.originals(), &wrong, fallback).unwrap_err(),
            &modules,
        );
        let changed = snapshot("/changed/main.rava", plan.sources()[0].source.text());
        let mut wrong = copied();
        wrong[0].source = &changed;
        validate(
            &originals(plan.originals(), &wrong, fallback).unwrap_err(),
            &modules,
        );
        let mut wrong = copied();
        wrong.swap(0, 1);
        validate(
            &originals(plan.originals(), &wrong, fallback).unwrap_err(),
            &modules,
        );
    });
}
#[test]
fn imported_checked_modules_keep_their_original_identity_and_capacity() {
    let child_manifest = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='library.rava'\n"
    );
    let root_manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies]\nLibrary={{path='../library'}}\n"
    );
    let modules = materialize(
        vec![
            node(
                "app",
                &root_manifest,
                &[("main.rava", SOURCE)],
                &[("Library", 1)],
            ),
            node(
                "library",
                &child_manifest,
                &[(
                    "library.rava",
                    "domain Library\npublic def value() ret Int =\n  return 7\n",
                )],
                &[],
            ),
        ],
        None,
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let at = modules.discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .unwrap();
    let store = CheckedRowStore::new(0, at).unwrap();
    let extra = schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes()
        + store.metadata_bytes();
    let child = plans
        .plans()
        .iter()
        .find(|plan| plan.sources()[0].declarations.domain.as_deref() == Some("Library"))
        .unwrap();
    let child_routes = RowRoutes::new(
        &schedule,
        child,
        &store,
        &[],
        parsed.metadata_bytes() + plans.metadata_bytes(),
    )
    .unwrap();
    let child_owners = RowOwnership::collect(&child_routes, &[], extra).unwrap();
    let view = child_owners
        .table()
        .module(child.sources()[0].owner)
        .unwrap();
    let root = plans
        .plans()
        .iter()
        .find(|plan| plan.sources()[0].declarations.domain.as_deref() == Some("App"))
        .unwrap();
    let root_routes = RowRoutes::new(
        &schedule,
        root,
        &store,
        &[],
        parsed.metadata_bytes() + plans.metadata_bytes() + child_owners.metadata_bytes(),
    )
    .unwrap();
    let imported = [view];
    let owned = RowOwnership::collect(
        &root_routes,
        &imported,
        extra
            + child_routes.metadata_bytes()
            + child_owners.metadata_bytes()
            + size_of_val(&imported),
    )
    .unwrap();
    let retained = owned.table().module(view.owner()).unwrap();
    assert!(std::ptr::eq(retained.snapshot(), view.snapshot()));
    assert_eq!(retained.declarations().len(), view.declarations().len());
    assert_eq!(
        child_owners
            .table()
            .module(view.owner())
            .unwrap()
            .content_digest(),
        view.content_digest()
    );
}
#[test]
fn complete_peak_and_arc_overlap_obey_exact_and_one_byte_short_allowances() {
    let modules = rich();
    checked(&modules, |routes, extra| {
        let baseline = modules.metadata_bytes() + routes.metadata_bytes() + extra;
        let initial = RowOwnership::collect(routes, &[], extra).unwrap();
        let peak = initial.peak_metadata_bytes();
        let retained = initial.metadata_bytes();
        assert!(peak > retained);
        drop(initial);
        for _ in 0..3 {
            let exact = RowOwnership::with_limit(routes, &[], extra, baseline + peak).unwrap();
            assert_eq!(exact.metadata_bytes(), retained);
            assert_eq!(exact.peak_metadata_bytes(), peak);
            drop(exact);
            let error = RowOwnership::with_limit(routes, &[], extra, baseline + peak - 1)
                .err()
                .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, &modules);
            let (maximum, observed) = observation(&error);
            assert_eq!(maximum as usize, baseline + peak - 1);
            assert!(observed > maximum);
        }
    });
}
#[test]
fn core_failures_keep_original_spans_and_metadata_limits_keep_complete_totals() {
    let source = snapshot("/original/á.rava", "domain App\n");
    let at = source.span(3..5).unwrap();
    let fallback = source.span(0..0).unwrap();
    let identity =
        VerificationError::new(rava_core::verification::Check::InvalidResolvedSourceMapping).at(at);
    let error = core_error(identity, 400, fallback);
    assert_eq!(error.labels[0].span, at);
    error.explanation.as_ref().unwrap().validate().unwrap();
    for (resource, expected) in [
        ("source ownership metadata bytes", (500, 501)),
        ("row source modules", (100, 101)),
    ] {
        let core =
            VerificationError::new(rava_core::verification::Check::SourceOwnershipBudgetExceeded)
                .budget(resource, 100, 101)
                .at(at);
        let error = core_error(core, 400, fallback);
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(observation(&error), expected);
        assert_eq!(error.labels[0].span, at);
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn metered_adapter_preserves_exact_originals_and_nonzero_peak_boundaries() {
    let modules = materialize(
        vec![node(
            "app",
            &format!("{PROJECT}[modules]\nApp='main.rava'\n'App.Empty'='empty.rava'\n"),
            &[
                (
                    "main.rava",
                    "domain App\r\n# olá\r\ntype Item has\r\n  value of Int\r\ntype Choice is either\r\n  Ready\r\npublic def answer() ret Int =\r\n  return 42\r\n",
                ),
                ("empty.rava", "domain App.Empty\r\n"),
            ],
            &[],
        )],
        None,
    );
    checked(&modules, |routes, extra| {
        let baseline = modules.metadata_bytes() + routes.metadata_bytes() + extra;
        let ordinary = RowOwnership::collect(routes, &[], extra).unwrap();
        let mut measured = 713usize;
        let metered = RowOwnership::collect_with_work(routes, &[], extra, &mut |count| {
            measured += count;
            Ok(())
        })
        .unwrap();
        assert!(measured > 713);
        assert_eq!(metered.metadata_bytes(), ordinary.metadata_bytes());
        assert!(metered.peak_metadata_bytes() > ordinary.peak_metadata_bytes());
        for original in routes.plan().sources() {
            let actual = metered.table().module(original.owner).unwrap();
            let expected = ordinary.table().module(original.owner).unwrap();
            assert!(std::ptr::eq(
                actual.snapshot().name(),
                original.source.name()
            ));
            assert!(std::ptr::eq(
                actual.snapshot().text(),
                original.source.text()
            ));
            assert_eq!(actual.snapshot().file(), expected.snapshot().file());
            assert_eq!(actual.snapshot().revision(), expected.snapshot().revision());
            assert_eq!(actual.declarations().len(), expected.declarations().len());
            for (actual, expected) in actual.declarations().zip(expected.declarations()) {
                assert_eq!(actual.key(), expected.key());
                assert_eq!(actual.declaration_span(), expected.declaration_span());
            }
        }
        let peak = metered.peak_metadata_bytes();
        let retained = metered.metadata_bytes();
        drop(metered);
        drop(ordinary);
        for _ in 0..2 {
            let mut used = 713usize;
            let exact =
                RowOwnership::with_work_limit(routes, &[], extra, baseline + peak, &mut |count| {
                    used += count;
                    Ok(())
                })
                .unwrap();
            assert_eq!(used, measured);
            assert_eq!(exact.metadata_bytes(), retained);
            assert_eq!(exact.peak_metadata_bytes(), peak);
            drop(exact);
            let error =
                RowOwnership::with_work_limit(routes, &[], extra, baseline + peak - 1, &mut |_| {
                    Ok(())
                })
                .err()
                .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(
                observation(&error),
                ((baseline + peak - 1) as u64, (baseline + peak) as u64)
            );
            validate(&error, &modules);
        }
        let original = routes.plan().sources()[0].source;
        let at = original.span(0..0).unwrap();
        let error = crate::package::diagnostics::limit(
            "prepared import work",
            1_000_000,
            1_000_001,
            Some(at),
        );
        let mut attempted = 0usize;
        let returned = RowOwnership::collect_with_work(routes, &[], extra, &mut |count| {
            attempted += count;
            Err(error.clone())
        })
        .err()
        .unwrap();
        assert!(attempted > 0);
        assert_eq!(returned, error);
        validate(&returned, &modules);
        assert_eq!(original.slice(at).unwrap(), "");
        let after = RowOwnership::collect_with_work(routes, &[], extra, &mut |_| Ok(())).unwrap();
        assert_eq!(after.metadata_bytes(), retained);
        assert_eq!(after.peak_metadata_bytes(), peak);
    });
}
