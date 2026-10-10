use super::*;
use crate::{
    package::local::{
        all_rows::{
            originals::ParsedOriginals,
            standard::{ParsedStandard, test_support as standard_support},
            test_support::*,
        },
        configured_modules::ConfiguredModuleSet,
    },
    standard::StandardContext,
};

fn with_inputs(
    modules: &ConfiguredModuleSet,
    action: impl FnOnce(&RowSchedule<'_>, &RowPlans<'_, '_>, &StandardPlan<'_, '_>, usize),
) {
    let schedule = RowSchedule::new(modules, 8192).unwrap();
    let parsed = ParsedOriginals::new(&schedule, 8192).unwrap();
    let plans = RowPlans::new(&schedule, &parsed, 8192).unwrap();
    let context = StandardContext::from_root("/absent-complete-driver-standard");
    let parsed_standard = ParsedStandard::new(modules, &context, 8192).unwrap();
    let standard = StandardPlan::new(&parsed_standard, 8192).unwrap();
    let retained = modules.metadata_bytes()
        + schedule.metadata_bytes()
        + parsed.metadata_bytes()
        + plans.metadata_bytes()
        + parsed_standard.metadata_bytes()
        + standard.metadata_bytes()
        + 8192;
    action(&schedule, &plans, &standard, retained);
}
fn receipt(rows: &CheckedPackageRows<'_>) -> usize {
    size_of::<CheckedPackageRows<'_>>()
        + rows.completed.capacity() * size_of::<Completed<'_>>()
        + rows.store.metadata_bytes()
        - size_of::<CheckedRowStore<'_>>()
}
fn diamond(root: &str, alternative: &str, standard: &[&str]) -> ConfiguredModuleSet {
    let project = format!(
        "{PROJECT}[modules]\nApp='main.rava'\nOwn='own.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
    );
    let library = |domain: &str| {
        format!(
            "{PROJECT}[package]\nname='{}'\nversion='1.0.0'\nexports=['{domain}']\n[modules]\n{domain}='main.rava'\n",
            domain.to_ascii_lowercase()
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
    let selected = standard
        .iter()
        .map(|name| format!("'{name}'"))
        .collect::<Vec<_>>()
        .join(",");
    let leaf = format!(
        "{}[standard]\nmodules=[{selected}]\n[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='mac'\ntarget='aarch64-apple-darwin'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='linux'\ntarget='aarch64-unknown-linux-gnu'\nfeatures=[]\nprofile='development'\n[build.modules.Leaf]\nalternatives=[{{configuration='mac',path='main.rava'}},{{configuration='linux',path='other.rava'}}]\n",
        library("Leaf")
    );
    let left_source = "domain Left\nimport Leaf.Leaf as Child\ndef helper() ret Int =\n  return call Child.answer()\npublic def answer() ret Int =\n  return call helper()\n";
    let right_source = left_source.replace("domain Left", "domain Right");
    let first = "domain Leaf\ndef helper() ret Int =\n  return 1\npublic def answer() ret Int =\n  return call helper()\n";
    let context = StandardContext::from_root("/absent-driver-diamond-standard");
    standard_support::capture(
        vec![
            node(
                "driver-app",
                &project,
                &[
                    ("main.rava", root),
                    (
                        "own.rava",
                        "domain Own\npublic def answer() ret Int =\n  return 7\n",
                    ),
                ],
                &[("Left", 1), ("Right", 2)],
            ),
            node(
                "driver-left",
                &left,
                &[("main.rava", left_source)],
                &[("Leaf", 3)],
            ),
            node(
                "driver-right",
                &right,
                &[("main.rava", &right_source)],
                &[("Leaf", 4)],
            ),
            node(
                "driver-leaf-a",
                &leaf,
                &[("main.rava", first), ("other.rava", alternative)],
                &[],
            ),
            node(
                "driver-leaf-b",
                &leaf,
                &[("main.rava", first), ("other.rava", alternative)],
                &[],
            ),
        ],
        standard_support::inputs(standard),
        &context,
    )
    .unwrap()
}
const ROOT: &str = "domain App\nimport Left.Left as A\nimport Right.Right as B\nimport Own as Local\npublic def answer() ret Int =\n  return call A.answer()\npublic def other() ret Int =\n  return call B.answer()\npublic def own() ret Int =\n  return call Local.answer()\n";
const ALTERNATE: &str = "domain Leaf\ndef helper() ret Int =\n  return 2\npublic def answer() ret Int =\n  return call helper()\n";

#[test]
fn dependency_first_diamond_checks_alternative_rows_and_completed_parents_once() {
    let modules = diamond(ROOT, ALTERNATE, &[]);
    with_inputs(&modules, |schedule, plans, standard, retained| {
        assert_eq!(schedule.instances().count(), 4);
        assert_eq!(modules.discovery().nodes().len(), 5);
        assert_eq!(plans.plans().len(), 5);
        let rows = check_all_rows(schedule, plans, standard, retained)
            .unwrap_or_else(|errors| panic!("{errors:#?}"));
        assert_eq!(rows.checked_row_count(), 5);
        assert_eq!(rows.completed().count(), 4);
        assert!(rows.standard().is_none());
        assert_eq!(rows.metadata_bytes(), receipt(&rows));
        assert!(rows.peak_metadata_bytes() >= rows.metadata_bytes());
        assert!(
            rows.completed
                .windows(2)
                .all(|pair| pair[0].instance < pair[1].instance)
        );
        let at = budget_span(schedule);
        for (instance, handle) in rows.completed() {
            assert_eq!(rows.store().instance(handle, at).unwrap(), instance);
            assert!(
                !rows
                    .store()
                    .common(handle, at)
                    .unwrap()
                    .modules()
                    .is_empty()
            );
        }
        let root = rows.dependency(modules.instances().root()).unwrap();
        let common = rows.store().common(root, at).unwrap();
        assert_eq!(
            common.modules().len(),
            2,
            "own module imports stay in the single root row"
        );
    });
}
fn budget_span(schedule: &RowSchedule<'_>) -> Span {
    schedule.modules().discovery().nodes()[0]
        .manifest_source()
        .span(0..0)
        .unwrap()
}

#[test]
fn captured_standard_used_only_by_a_child_has_one_retained_union_owner() {
    let modules = diamond(ROOT, ALTERNATE, &["Rava.Arguments", "Rava.String"]);
    with_inputs(&modules, |schedule, plans, standard, retained| {
        assert!(!standard.is_empty());
        let rows = check_all_rows(schedule, plans, standard, retained)
            .unwrap_or_else(|errors| panic!("{errors:#?}"));
        let id = rows.standard().unwrap();
        assert!(
            rows.store()
                .standard_matches(id, &modules, budget_span(schedule))
                .unwrap()
        );
        let common = rows
            .store()
            .standard_common(id, budget_span(schedule))
            .unwrap();
        assert_eq!(common.modules().len(), standard.sources().len());
        assert_eq!(rows.checked_row_count(), plans.plans().len());
        assert_eq!(rows.completed().count(), schedule.instances().count());
        assert_eq!(rows.metadata_bytes(), receipt(&rows));
    });
}

#[test]
fn an_inactive_semantic_failure_keeps_its_original_alternative_source() {
    let bad = ALTERNATE.replace("return 2", "return true");
    let modules = diamond(ROOT, &bad, &[]);
    with_inputs(&modules, |schedule, plans, standard, retained| {
        let error = check_all_rows(schedule, plans, standard, retained)
            .err()
            .unwrap();
        assert!(error.iter().any(|error| error.code == "E_TYPE"));
        let source = modules.discovery().nodes()[3]
            .files()
            .iter()
            .find(|file| file.path().as_str() == "other.rava")
            .unwrap()
            .source();
        assert!(
            error
                .iter()
                .flat_map(|error| &error.labels)
                .any(|label| source.slice(label.span).is_ok())
        );
        for error in &error {
            validate(error, &modules);
        }
    });
}

#[test]
fn a_late_parent_failure_preserves_all_completed_child_store_receipts() {
    let modules = diamond(
        &ROOT.replace("return call A.answer()", "return true"),
        ALTERNATE,
        &[],
    );
    with_inputs(&modules, |schedule, plans, standard, retained| {
        let (mut rows, mut budget) = initialize(schedule, plans, standard, retained).unwrap();
        let error = populate(schedule, plans, standard, &mut rows, &mut budget)
            .err()
            .unwrap();
        assert_eq!(rows.completed().count(), 3);
        assert_eq!(rows.checked_row_count(), 4);
        assert!(rows.dependency(modules.instances().root()).is_none());
        assert!(rows.store.metadata_bytes() > size_of::<CheckedRowStore<'_>>());
        let at = budget_span(schedule);
        for (instance, handle) in rows.completed() {
            assert_eq!(rows.store.instance(handle, at).unwrap(), instance);
            assert!(!rows.store.common(handle, at).unwrap().modules().is_empty());
        }
        for error in &error {
            validate(error, &modules);
        }
    });
}

#[test]
fn complete_driver_receipts_have_nonzero_exact_and_one_byte_short_boundaries() {
    let modules = alternatives();
    with_inputs(&modules, |schedule, plans, standard, retained| {
        let measured = check_all_rows(schedule, plans, standard, retained)
            .unwrap_or_else(|errors| panic!("{errors:#?}"));
        let (bytes, peak) = (measured.metadata_bytes(), measured.peak_metadata_bytes());
        assert_eq!(bytes, receipt(&measured));
        drop(measured);
        assert!(retained > 0 && peak > bytes && retained + peak <= MAXIMUM);
        let exact = MAXIMUM - peak;
        let value = check_all_rows(schedule, plans, standard, exact)
            .unwrap_or_else(|errors| panic!("{errors:#?}"));
        assert_eq!(
            (value.metadata_bytes(), value.peak_metadata_bytes()),
            (bytes, peak)
        );
        drop(value);
        let errors = check_all_rows(schedule, plans, standard, exact + 1)
            .err()
            .unwrap();
        assert_eq!(errors[0].code, "E_LIMIT");
        for error in &errors {
            validate(error, &modules);
        }
    });
}

#[test]
fn a_foreign_captured_standard_plan_refuses_before_creating_any_row() {
    let modules = alternatives();
    let other = alternatives();
    with_inputs(&modules, |schedule, plans, _, retained| {
        let context = StandardContext::from_root("/absent-driver-foreign-standard");
        let parsed = ParsedStandard::new(&other, &context, 0).unwrap();
        let standard = StandardPlan::new(&parsed, 0).unwrap();
        let errors = check_all_rows(
            schedule,
            plans,
            &standard,
            retained + other.metadata_bytes() + parsed.metadata_bytes() + standard.metadata_bytes(),
        )
        .err()
        .unwrap();
        assert_eq!(errors[0].code, "E_METADATA");
        validate(&errors[0], &modules);
    });
}
