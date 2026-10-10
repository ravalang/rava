use super::super::test_support::*;
use super::*;
use crate::package::external::MAX_METADATA_BYTES;

fn configured(left: &str, right: &str) -> ConfiguredModuleSet {
    let manifest = format!(
        "{PROJECT}[modules]\nApp='left.rava'\n[build]\nschema=1\nfeatures=['other']\n[[build.configurations]]\nname='left'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='right'\ntarget='{}'\nfeatures=['other']\nprofile='development'\n[build.modules.App]\nalternatives=[{{configuration='left',path='left.rava'}},{{configuration='right',path='right.rava'}}]\n",
        rava_stdlib::TARGET,
        rava_stdlib::TARGET
    );
    materialize(
        vec![node(
            "app",
            &manifest,
            &[("left.rava", left), ("right.rava", right)],
            &[],
        )],
        Some("left"),
    )
}
fn fixed() -> ConfiguredModuleSet {
    let manifest = format!("{PROJECT}[modules]\nApp='main.rava'\n");
    materialize(
        vec![node("app", &manifest, &[("main.rava", SOURCE)], &[])],
        None,
    )
}
#[test]
fn fixed_and_alternative_plans_borrow_their_exact_complete_originals() {
    for modules in [fixed(), alternatives()] {
        let schedule = RowSchedule::new(&modules, 128).unwrap();
        let parsed = ParsedOriginals::new(&schedule, 256).unwrap();
        let plans = RowPlans::new(&schedule, &parsed, 256).unwrap();
        assert_eq!(parsed.entries().len(), schedule.sources().len());
        for plan in plans.plans() {
            for (original, common) in plan.originals().sources().iter().zip(plan.sources()) {
                let entry = parsed.get(original.content()).unwrap();
                assert!(std::ptr::eq(common.source, original.captured().source()));
                assert!(std::ptr::eq(common.declarations, entry.syntax().module()));
                assert!(std::ptr::eq(common.owner, entry.owner()));
                assert!(entry.syntax().belongs_to(common.source));
            }
        }
    }
}
#[test]
fn sixty_four_configurations_share_one_parsed_fixed_source() {
    let features = ["a", "b", "c", "d", "e", "f"];
    let mut manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[build]\nschema=1\nfeatures=['a','b','c','d','e','f']\n"
    );
    for row in 0..64 {
        let selected = features
            .iter()
            .enumerate()
            .filter(|(bit, _)| row & (1 << bit) != 0)
            .map(|(_, name)| format!("'{name}'"))
            .collect::<Vec<_>>()
            .join(",");
        manifest.push_str(&format!("[[build.configurations]]\nname='r{row:02}'\ntarget='{}'\nfeatures=[{selected}]\nprofile='development'\n",rava_stdlib::TARGET));
    }
    let modules = materialize(
        vec![node("app", &manifest, &[("main.rava", SOURCE)], &[])],
        Some("r00"),
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    assert_eq!(parsed.entries().len(), 1);
    assert_eq!(plans.plans().len(), 64);
    for (index, plan) in plans.plans().iter().enumerate() {
        assert_eq!(
            plan.originals().row().name(),
            Some(format!("r{index:02}").as_str())
        );
        assert!(std::ptr::eq(
            plan.sources()[0].declarations,
            parsed.entries()[0].syntax().module()
        ));
    }
}
#[test]
fn malformed_inactive_alternative_keeps_its_original_parser_diagnostics() {
    let modules = configured(
        SOURCE,
        "domain App\npublic def answer() ret Int =\n  return 6 times\n",
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let error = ParsedOriginals::new(&schedule, 0).err().unwrap();
    let bad = modules.discovery().nodes()[0]
        .files()
        .iter()
        .find(|file| file.path().as_str() == "right.rava")
        .unwrap()
        .source();
    let expected = rava_syntax::parse_complete(bad).err().unwrap();
    assert_eq!(error.len(), expected.len());
    for (actual, expected) in error.iter().zip(expected) {
        assert_eq!(actual.code, expected.code);
        assert_eq!(actual.message, expected.message);
        assert_eq!(actual.labels, expected.labels);
        validate(actual, &modules);
    }
}
#[test]
fn wrong_domain_in_an_inactive_alternative_points_to_its_declaration() {
    let modules = configured(SOURCE, &SOURCE.replace("domain App", "domain Different"));
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let errors = ParsedOriginals::new(&schedule, 0).err().unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code, "E_MANIFEST");
    validate(&errors[0], &modules);
    let bad = modules.discovery().nodes()[0]
        .files()
        .iter()
        .find(|file| file.path().as_str() == "right.rava")
        .unwrap()
        .source();
    assert!(
        errors[0]
            .labels
            .iter()
            .any(|label| bad.slice(label.span).is_ok_and(|text| text == "Different"))
    );
}
#[test]
fn equal_alternative_bytes_keep_distinct_snapshots_and_syntax() {
    let modules = configured(SOURCE, SOURCE);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    assert_eq!(parsed.entries().len(), 2);
    let left = &parsed.entries()[0];
    let right = &parsed.entries()[1];
    assert_eq!(left.owner(), right.owner());
    assert_eq!(
        left.original().captured().source().text(),
        right.original().captured().source().text()
    );
    assert_ne!(
        left.original().captured().source().file(),
        right.original().captured().source().file()
    );
    assert!(!std::ptr::eq(
        left.syntax().module(),
        right.syntax().module()
    ));
}
#[test]
fn foreign_captured_graphs_with_equal_bytes_are_refused() {
    let left = fixed();
    let right = fixed();
    let a = RowSchedule::new(&left, 0).unwrap();
    let b = RowSchedule::new(&right, 0).unwrap();
    let parsed = ParsedOriginals::new(&a, 0).unwrap();
    assert!(parsed.get(&b.sources()[0]).is_none());
    assert!(a.original_for(&b.sources()[0]).is_err());
    let error = RowPlans::new(&b, &parsed, 0).err().unwrap();
    validate(&error, &right);
}
#[test]
fn parsed_and_plan_receipts_have_repeatable_exact_peaks() {
    let modules = alternatives();
    let schedule = RowSchedule::new(&modules, 17).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 257).unwrap();
    let parsed_peak = parsed.peak_metadata_bytes();
    let baseline = modules.metadata_bytes() + schedule.metadata_bytes();
    let extra = MAX_METADATA_BYTES - baseline - parsed_peak;
    for _ in 0..2 {
        let measured = ParsedOriginals::new(&schedule, extra).unwrap();
        assert_eq!(measured.metadata_bytes(), parsed.metadata_bytes());
        assert_eq!(measured.peak_metadata_bytes(), parsed_peak);
    }
    let error = ParsedOriginals::new(&schedule, extra + 1).err().unwrap();
    assert_eq!(error[0].code, "E_LIMIT");
    validate(&error[0], &modules);
    let plans = RowPlans::new(&schedule, &parsed, 257).unwrap();
    let extra =
        MAX_METADATA_BYTES - baseline - parsed.metadata_bytes() - plans.peak_metadata_bytes();
    for _ in 0..2 {
        let measured = RowPlans::new(&schedule, &parsed, extra).unwrap();
        assert_eq!(measured.metadata_bytes(), plans.metadata_bytes());
        assert_eq!(measured.peak_metadata_bytes(), plans.peak_metadata_bytes());
    }
    let error = RowPlans::new(&schedule, &parsed, extra + 1).err().unwrap();
    assert_eq!(error.code, "E_LIMIT");
    validate(&error, &modules);
    // A refused plan leaves every borrowed owner and earlier plan intact.
    assert_eq!(parsed.entries().len(), 2);
    assert_eq!(plans.plans().len(), 2);
}

#[test]
fn a_shared_physical_diamond_has_one_parsed_leaf_and_dependency_first_plans() {
    let app = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let library = |domain: &str| {
        format!(
            "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n{domain}='main.rava'\n"
        )
    };
    let left = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Left")
    );
    let right = format!(
        "{}[dependencies.Leaf]\npath='../leaf/rava.toml'\n",
        library("Right")
    );
    let leaf = library("Leaf");
    let modules = materialize(
        vec![
            node(
                "app",
                &app,
                &[("main.rava", SOURCE)],
                &[("Left", 1), ("Right", 2)],
            ),
            node(
                "left",
                &left,
                &[("main.rava", &SOURCE.replace("App", "Left"))],
                &[("Leaf", 3)],
            ),
            node(
                "right",
                &right,
                &[("main.rava", &SOURCE.replace("App", "Right"))],
                &[("Leaf", 4)],
            ),
            node(
                "leaf-a",
                &leaf,
                &[("main.rava", &SOURCE.replace("App", "Leaf"))],
                &[],
            ),
            node(
                "leaf-b",
                &leaf,
                &[("main.rava", &SOURCE.replace("App", "Leaf"))],
                &[],
            ),
        ],
        None,
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    assert_eq!(modules.discovery().nodes().len(), 5);
    assert_eq!(parsed.entries().len(), 4);
    assert_eq!(plans.plans().len(), 4);
    assert_eq!(
        plans.plans()[0].sources()[0].declarations.domain.as_deref(),
        Some("Leaf")
    );
    assert_eq!(
        plans.plans()[3].sources()[0].declarations.domain.as_deref(),
        Some("App")
    );
    for (plan, instance) in plans.plans().iter().zip(schedule.instances()) {
        assert_eq!(plan.originals().row().instance(), instance);
    }
}

#[test]
fn the_same_domain_in_two_instances_keeps_two_parsed_owners() {
    let app = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let library = format!(
        "{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Shared']\n[modules]\nShared='main.rava'\n"
    );
    let shared = SOURCE.replace("App", "Shared");
    let modules = materialize(
        vec![
            node(
                "app",
                &app,
                &[("main.rava", SOURCE)],
                &[("Left", 1), ("Right", 2)],
            ),
            node("left", &library, &[("main.rava", &shared)], &[]),
            node(
                "right",
                &library,
                &[("main.rava", &shared.replace("42", "43"))],
                &[],
            ),
        ],
        None,
    );
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let shared = parsed
        .entries()
        .iter()
        .filter(|entry| entry.syntax().module().domain.as_deref() == Some("Shared"))
        .collect::<Vec<_>>();
    assert_eq!(shared.len(), 2);
    assert_ne!(shared[0].owner(), shared[1].owner());
    assert_eq!(plans.plans().len(), 3);
    assert!(
        parsed
            .entries()
            .iter()
            .all(|entry| std::ptr::eq(parsed.get(entry.original().content()).unwrap(), entry))
    );
}

#[test]
fn immutable_plans_outlive_a_real_checked_row_store() {
    use crate::{
        elaboration::checked_rows::{RowAuthorities, check_complete_row, store::CheckedRowStore},
        standard_intrinsics::{Calls, DeclarationOrigin},
    };
    use rava_core::source_ownership::{AdmittedSourceModule, SourceOwnershipTable};
    use rava_source::identity::SymbolKind;
    use std::sync::Arc;
    let modules = fixed();
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 0).unwrap();
    let plan = &plans.plans()[0];
    let original = &plan.originals().sources()[0];
    let common = &plan.sources()[0];
    let owned = crate::source_ownership::collect(
        Arc::new(common.source.clone()),
        common.declarations,
        common.owner.clone(),
    );
    let function = owned
        .declarations
        .iter()
        .find(|d| d.key.kind == SymbolKind::Function)
        .unwrap();
    let mut calls = Calls::default();
    calls.symbols.insert(
        (SymbolKind::Function, "answer".into()),
        DeclarationOrigin {
            key: function.key.clone(),
            public: true,
        },
    );
    let selected_configuration = configuration(None);
    let selection = modules
        .content()
        .select(&selected_configuration, MAX_METADATA_BYTES)
        .unwrap();
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            vec![owned],
            vec![],
            &selection,
            &[AdmittedSourceModule {
                module: common.owner.clone(),
                relative_path: original.content().path().into(),
                length: common.source.text().len(),
                source_digest: original.content().digest().clone(),
            }],
            MAX_METADATA_BYTES,
        )
        .unwrap(),
    )));
    let baseline = modules.metadata_bytes()
        + schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes();
    let row = check_complete_row(
        common.declarations.clone(),
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        baseline,
    )
    .unwrap();
    let at = common.source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(baseline, at).unwrap();
    let row_id = store.append(row, plan.originals(), baseline).unwrap();
    assert_eq!(store.row(&row_id, at).unwrap().row_name(), None);
    let dependency = store
        .complete_dependency(
            &schedule,
            plan.originals().row().instance(),
            std::slice::from_ref(&row_id),
            baseline + row_id.metadata_bytes(),
        )
        .unwrap();
    assert!(
        store
            .common(&dependency, at)
            .unwrap()
            .module(common.owner)
            .is_some()
    );
}
