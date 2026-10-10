use super::super::{
    originals::{ParsedOriginals, RowPlans},
    test_support::*,
};
use super::*;
use crate::package::{
    external::MAX_METADATA_BYTES,
    local::{
        CapturedStandardInput, configured_capture::ConfiguredLocalCapture,
        materialized::CapturedStandard, snapshots::SnapshotNodeInput,
    },
};
use crate::standard::StandardContext;
use std::sync::Arc;

mod dependencies;

fn layout(extra_modules: &str, trailing: &str) -> String {
    format!(
        "{PROJECT}[modules]\nApp='left.rava'\n{extra_modules}{trailing}[build]\nschema=1\nfeatures=['other']\n[[build.configurations]]\nname='left'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='right'\ntarget='{}'\nfeatures=['other']\nprofile='development'\n[build.modules.App]\nalternatives=[{{configuration='left',path='left.rava'}},{{configuration='right',path='right.rava'}}]\n",
        rava_stdlib::TARGET,
        rava_stdlib::TARGET
    )
}
fn captured(nodes: Vec<SnapshotNodeInput>, row: Option<&str>) -> ConfiguredModuleSet {
    let capture = ConfiguredLocalCapture::from_snapshots(nodes, configuration(row), 0).unwrap();
    let selected =
        crate::standard::captured_closure(capture.identities().standard_requirements()).unwrap();
    let catalog: serde_json::Value = serde_json::from_slice(rava_stdlib::CATALOG_BYTES).unwrap();
    let inputs: Vec<_> = catalog["modules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| selected.contains(row["domain"].as_str().unwrap()))
        .map(|row| {
            let path = row["path"].as_str().unwrap();
            let payload = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|file| file.path == path)
                .unwrap();
            CapturedStandardInput {
                domain: row["domain"].as_str().unwrap().into(),
                path: path.into(),
                source: Arc::new(snapshot(
                    &format!("/captured-standard/{path}"),
                    std::str::from_utf8(payload.bytes).unwrap(),
                )),
            }
        })
        .collect();
    capture
        .materialize_selected(
            &StandardContext::from_root("/absent-route-standard"),
            CapturedStandard::Inputs(&inputs),
            0,
        )
        .unwrap()
}
fn alternative(code: &str, extras: &[(&str, &str, &str)], trailing: &str) -> ConfiguredModuleSet {
    let mappings = extras
        .iter()
        .map(|(domain, path, _)| format!("'{domain}'='{path}'\n"))
        .collect::<String>();
    let manifest = layout(&mappings, trailing);
    let mut files = vec![("left.rava", SOURCE), ("right.rava", code)];
    files.extend(extras.iter().map(|(_, path, code)| (*path, *code)));
    captured(vec![node("app", &manifest, &files, &[])], Some("left"))
}
fn extra(parsed: &ParsedOriginals<'_>, plans: &RowPlans<'_, '_>) -> usize {
    parsed.metadata_bytes() + plans.metadata_bytes() + 1024
}
fn store<'a>(modules: &ConfiguredModuleSet) -> CheckedRowStore<'a> {
    CheckedRowStore::new(
        0,
        modules.discovery().nodes()[0]
            .manifest_source()
            .span(0..0)
            .unwrap(),
    )
    .unwrap()
}
#[test]
fn routes_follow_each_row_and_canonical_local_topology() {
    let code = "domain App\nimport Zed as Last\nimport Alpha as First\npublic def answer() ret Int =\n  return 42\n";
    let modules = alternative(
        code,
        &[
            ("Zed", "zed.rava", "domain Zed\nimport Middle as Middle\n"),
            ("Middle", "middle.rava", "domain Middle\n"),
            ("Alpha", "alpha.rava", "domain Alpha\n"),
            ("Unused", "unused.rava", "domain Unused\n"),
        ],
        "",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    for plan in plans.plans() {
        let routes = RowRoutes::new(&schedule, plan, &store, &[], extra(&parsed, &plans)).unwrap();
        assert!(std::ptr::eq(routes.plan(), plan));
        assert!(std::ptr::eq(routes.modules(), &modules));
        let names: Vec<_> = routes
            .order()
            .iter()
            .map(|&i| bind::domain(plan.sources()[i].owner))
            .collect();
        if plan.originals().row().name() == Some("left") {
            assert_eq!(names, ["Alpha", "App", "Middle", "Unused", "Zed"]);
            assert!(routes.imports(1).unwrap().is_empty());
        } else {
            assert_eq!(names, ["Alpha", "Middle", "Zed", "App", "Unused"]);
            let imports = routes.imports(1).unwrap();
            assert_eq!(imports.len(), 2);
            assert_eq!(imports[0].ordinal(), 0);
            assert_eq!(imports[0].source(), 1);
            assert_eq!(imports[0].original().domain, "Zed");
            assert!(std::ptr::eq(
                imports[0].original(),
                &plan.sources()[1].declarations.imports[0]
            ));
            assert!(matches!(imports[0].target(), RowTarget::Own { source: 4 }));
            assert_eq!(
                imports[0].branch(),
                crate::package::local::imports::ImportBranch::Own
            );
            assert!(std::ptr::eq(routes.alias(1, "Last").unwrap(), &imports[0]));
            assert!(routes.alias(0, "Last").is_none());
            assert!(imports[0].binding().is_some());
        }
        assert!(routes.imports(99).is_none());
    }
}
#[test]
fn an_inactive_cycle_retains_every_original_edge() {
    let modules = alternative(
        "domain App\nimport Helper as Helper\n",
        &[(
            "Helper",
            "helper.rava",
            "domain Helper\nimport App as App\n",
        )],
        "",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    RowRoutes::new(
        &schedule,
        &plans.plans()[0],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .unwrap();
    let error = RowRoutes::new(
        &schedule,
        &plans.plans()[1],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_MODULE_CYCLE");
    validate(&error, &modules);
    assert_eq!(error.labels.len(), 2);
    assert!(error.labels.iter().any(|label| {
        plans.plans()[1].sources()[0]
            .source
            .slice(label.span)
            .is_ok()
    }));
}
#[test]
fn aliases_reject_duplicates_before_missing_targets_and_reserve_core() {
    for (code, expected) in [
        (
            "domain App\nimport Unknown as Same\nimport Missing as Same\n",
            "E_IMPORT",
        ),
        ("domain App\nimport Unknown as Core\n", "E_IMPORT"),
        ("domain App\nimport Unknown as Other\n", "E_IMPORT"),
    ] {
        let modules = alternative(code, &[], "");
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
        let store = store(&modules);
        let error = RowRoutes::new(
            &schedule,
            &plans.plans()[1],
            &store,
            &[],
            extra(&parsed, &plans),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, expected);
        validate(&error, &modules);
    }
}
#[test]
fn standard_targets_retain_captured_owner_and_explicit_admission() {
    let modules = alternative(
        "domain App\nimport Rava.String as Strings\n",
        &[],
        "[standard]\nmodules=['Rava.String']\n",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    let routes = RowRoutes::new(
        &schedule,
        &plans.plans()[1],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .unwrap();
    let target = routes.alias(0, "Strings").unwrap();
    let RowTarget::Standard { source } = target.target() else {
        panic!()
    };
    assert!(
        matches!(modules.sources()[*source].module(), ModuleIdentity::Standard { bundle_digest, domain }
        if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.String")
    );
    assert_eq!(
        target.branch(),
        crate::package::local::imports::ImportBranch::Standard
    );
    assert!(target.binding().is_some());
    let local = alternative(
        "domain App\nimport Rava.String as Strings\n",
        &[("Rava.String", "local.rava", "domain Rava.String\n")],
        "",
    );
    let schedule = RowSchedule::new(&local, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = super::tests::store(&local);
    let routes = RowRoutes::new(
        &schedule,
        &plans.plans()[1],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .unwrap();
    assert!(matches!(
        routes.alias(0, "Strings").unwrap().target(),
        RowTarget::Own { .. }
    ));
}
#[test]
fn local_and_standard_collision_keeps_both_manifest_bindings() {
    let modules = alternative(
        "domain App\nimport Rava.String as Strings\n",
        &[("Rava.String", "local.rava", "domain Rava.String\n")],
        "[standard]\nmodules=['Rava.String']\n",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    let error = RowRoutes::new(
        &schedule,
        &plans.plans()[1],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_IMPORT");
    assert!(error.message.contains("several"));
    assert_eq!(error.labels.len(), 3);
    validate(&error, &modules);
}
#[test]
fn foreign_equal_graph_plan_is_refused_and_allowances_have_exact_capacity_receipts() {
    let modules = alternative(
        "domain App\nimport Helper as Helper\n",
        &[("Helper", "helper.rava", "domain Helper\n")],
        "",
    );
    let other = alternative(
        "domain App\nimport Helper as Helper\n",
        &[("Helper", "helper.rava", "domain Helper\n")],
        "",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let foreign = RowSchedule::new(&other, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    let plan = &plans.plans()[1];
    let error = RowRoutes::new(&foreign, plan, &store, &[], extra(&parsed, &plans))
        .err()
        .unwrap();
    validate(&error, &other);
    let routes = RowRoutes::new(&schedule, plan, &store, &[], extra(&parsed, &plans)).unwrap();
    let measured = size_of::<RowRoutes<'_, '_, '_>>()
        + routes.imports.capacity() * size_of::<RowImport<'_>>()
        + routes._by_alias.capacity() * size_of::<usize>()
        + routes.ranges.capacity() * size_of::<Range<usize>>()
        + routes.order.capacity() * size_of::<usize>();
    assert_eq!(routes.metadata_bytes(), measured);
    assert!(routes.peak_metadata_bytes() > measured);
    let baseline = modules.metadata_bytes() + schedule.metadata_bytes() + store.metadata_bytes();
    let exact = MAX_METADATA_BYTES - baseline - routes.peak_metadata_bytes();
    for _ in 0..3 {
        let new = RowRoutes::new(&schedule, plan, &store, &[], exact).unwrap();
        assert_eq!(new.metadata_bytes(), measured);
        assert_eq!(new.peak_metadata_bytes(), routes.peak_metadata_bytes());
        let error = RowRoutes::new(&schedule, plan, &store, &[], exact + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, &modules);
    }
    assert_eq!(parsed.entries().len(), 3);
}
#[test]
fn sixty_four_rows_route_shared_modules_independently() {
    let features = ['a', 'b', 'c', 'd', 'e', 'f'];
    let mut manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\nHelper='helper.rava'\n[build]\nschema=1\nfeatures=['a','b','c','d','e','f']\n"
    );
    for row in 0..64 {
        let selected = features
            .iter()
            .enumerate()
            .filter(|(bit, _)| row & (1 << bit) != 0)
            .map(|(_, name)| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(",");
        manifest.push_str(&format!("[[build.configurations]]\nname='r{row:02}'\ntarget='{}'\nfeatures=[{selected}]\nprofile='development'\n", rava_stdlib::TARGET));
    }
    let modules = captured(
        vec![node(
            "app",
            &manifest,
            &[
                ("main.rava", "domain App\nimport Helper as Helper\n"),
                ("helper.rava", "domain Helper\n"),
            ],
            &[],
        )],
        Some("r00"),
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    assert_eq!(plans.plans().len(), 64);
    assert_eq!(parsed.entries().len(), 2);
    let mut bytes = None;
    for plan in plans.plans() {
        let routes = RowRoutes::new(&schedule, plan, &store, &[], extra(&parsed, &plans)).unwrap();
        assert_eq!(routes.order(), [1, 0]);
        assert!(matches!(
            routes.alias(0, "Helper").unwrap().target(),
            RowTarget::Own { source: 1 }
        ));
        if let Some(expected) = bytes {
            assert_eq!(routes.metadata_bytes(), expected);
        }
        bytes = Some(routes.metadata_bytes());
    }
}
#[test]
fn alternative_module_targets_keep_the_selected_manifest_binding() {
    let manifest = format!(
        "{}[build.modules.'Rava.String']\nalternatives=[{{configuration='left',path='left-local.rava'}},{{configuration='right',path='right-local.rava'}}]\n",
        layout(
            "'Rava.String'='left-local.rava'\n",
            "[standard]\nmodules=['Rava.String']\n"
        )
    );
    let modules = captured(
        vec![node(
            "app",
            &manifest,
            &[
                ("left.rava", SOURCE),
                ("right.rava", "domain App\nimport Rava.String as Strings\n"),
                ("left-local.rava", "domain Rava.String\n"),
                ("right-local.rava", "domain Rava.String\n"),
            ],
            &[],
        )],
        Some("left"),
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let store = store(&modules);
    let error = RowRoutes::new(
        &schedule,
        &plans.plans()[1],
        &store,
        &[],
        extra(&parsed, &plans),
    )
    .err()
    .unwrap();
    validate(&error, &modules);
    assert_eq!(error.labels.len(), 3);
    let original = modules.discovery().nodes()[0].manifest_source();
    assert!(error.labels.iter().any(|label| {
        original
            .slice(label.span)
            .is_ok_and(|text| text == "'right-local.rava'")
    }));
    assert!(!error.labels.iter().any(|label| {
        original
            .slice(label.span)
            .is_ok_and(|text| text == "'left-local.rava'")
    }));
}
