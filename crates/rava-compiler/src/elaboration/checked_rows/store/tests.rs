use super::super::test_support::*;
use super::*;
use crate::package::local::{
    CapturedStandard, configured_capture::ConfiguredLocalCapture, snapshots::SnapshotNodeInput,
};
use crate::standard::StandardContext;
use rava_core::source_ownership::SourceDerivation;
use rava_source::configuration::{BuildProfile, ConfigurationSelection, MAX_CONFIGURATION_BYTES};

macro_rules! pair {
    ($text:expr, $schedule:ident, $instance:ident, $originals:ident, $prepared:ident, $sources:ident, $at:ident) => {
        let modules = modules($text, $text);
        let $schedule = RowSchedule::new(&modules, 0).unwrap();
        let $instance = $schedule.instances().next().unwrap();
        let $originals = [
            $schedule.originals($instance, Some("left"), 0).unwrap(),
            $schedule.originals($instance, Some("right"), 0).unwrap(),
        ];
        let $prepared = [
            PreparedRow::new(&modules, &$originals[0], false),
            PreparedRow::new(&modules, &$originals[1], true),
        ];
        let $sources = [[$prepared[0].original()], [$prepared[1].original()]];
        let $at = row_span(&$originals[0]);
    };
}
fn state(store: &CheckedRowStore<'_>) -> (usize, usize, usize, usize) {
    (
        store.rows.len(),
        store.dependencies.len(),
        store.metadata_bytes(),
        store.peak_metadata_bytes(),
    )
}
fn error<T>(result: Result<T, Diagnostic>, code: &str) -> Diagnostic {
    let error = result.err().expect("rejected");
    assert_eq!(error.code, code);
    error.explanation.as_ref().unwrap().validate().unwrap();
    error
}

#[test]
fn charged_function_queries_preserve_original_membership_and_exact_work() {
    pair!(
        "domain App\npublic def alpha() ret Int =\n  return 1\npublic def middle() ret Int =\n  return 2\npublic def zeta() ret Int =\n  return 3\n",
        schedule,
        instance,
        originals,
        prepared,
        sources,
        at
    );
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let row = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let index = store.row(&row, at).unwrap();
    let mut foreign = CheckedRowStore::new(4096, at).unwrap();
    let foreign_row = foreign
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let foreign_index = foreign.row(&foreign_row, at).unwrap();
    for original in index.functions() {
        let handle = store.retain_function(&row, original, at, 4096).unwrap();
        let mut work = 0;
        let metered = store
            .function_with_work(&handle, at, &mut |count| {
                work += count;
                Ok(())
            })
            .unwrap();
        assert!(metered == original);
        assert!(metered == store.function(&handle, at).unwrap());
        assert!(work > 0);
        let sentinel = Diagnostic::at("E_LIMIT", "R065", "exact caller query budget", at);
        for allowance in [work, work - 1] {
            let mut remaining = allowance;
            let result = store.function_with_work(&handle, at, &mut |count| {
                if count > remaining {
                    return Err(sentinel.clone());
                }
                remaining -= count;
                Ok(())
            });
            if allowance == work {
                assert!(result.unwrap() == original);
                assert_eq!(remaining, 0);
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.message, sentinel.message);
                assert_eq!(error.labels, sentinel.labels);
            }
        }
        let found = index
            .function_with_work(
                &original.origin().declaration,
                &original.origin().derivation,
                &mut |_| Ok(()),
            )
            .unwrap();
        assert!(found == Some(original));
        let mut missing = original.origin().declaration.clone();
        missing.name.push("missing".into());
        assert!(
            index
                .function_with_work(&missing, &original.origin().derivation, &mut |_| Ok(()))
                .unwrap()
                .is_none()
        );
        let other = foreign_index.functions().next().unwrap();
        let wrong_owner = foreign
            .retain_function(&foreign_row, other, at, 4096)
            .unwrap();
        assert!(
            store
                .function_with_work(&wrong_owner, at, &mut |_| Ok(()))
                .is_err()
        );
        let invalid = StoredFunction {
            owner: handle.owner.clone(),
            ordinal: usize::MAX,
        };
        assert!(
            store
                .function_with_work(&invalid, at, &mut |_| Ok(()))
                .is_err()
        );
    }
}
#[test]
fn row_and_family_handles_keep_exact_owners_after_pointer_growth() {
    pair!(SIMPLE, schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let first = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let index = store.row(&first, at).unwrap();
    let member = index.functions().next().unwrap();
    let key = member.origin().declaration.clone();
    let body = member.function() as *const Function;
    let function = store.retain_function(&first, member, at, 4096).unwrap();
    assert_eq!(function.metadata_bytes(), size_of::<StoredFunction>());
    assert_eq!(
        store.function_lookup_count(&function, at).unwrap(),
        index.functions().count()
    );
    let second = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    assert_eq!(
        body,
        store.function(&function, at).unwrap().function() as *const Function
    );
    assert_eq!(store.row(&first, at).unwrap().row_name(), Some("left"));
    let dependency = store
        .complete_dependency(&schedule, instance, &[first.clone(), second.clone()], 4096)
        .unwrap();
    let family = store.family(&dependency, &key, at, 4096).unwrap().unwrap();
    let members = store.members(&family, at).unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(
        store.function(&members[0], at).unwrap().function() as *const Function,
        body
    );
    assert_ne!(
        store
            .function(&members[0], at)
            .unwrap()
            .origin()
            .source
            .file,
        store
            .function(&members[1], at)
            .unwrap()
            .origin()
            .source
            .file
    );
    assert!(std::ptr::eq(
        store.common(&dependency, at).unwrap(),
        store.row(&first, at).unwrap().common()
    ));
    let mut absent = key.clone();
    absent.name = vec!["absent".into()];
    assert!(
        store
            .family(&dependency, &absent, at, 4096)
            .unwrap()
            .is_none()
    );
}
#[test]
fn foreign_future_and_wrong_member_handles_fail_at_original_span() {
    pair!(SIMPLE, schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let first = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let second = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let other = CheckedRowStore::new(4096, at).unwrap();
    validate(
        &error(other.row(&first, at), "E_METADATA"),
        prepared[0].source,
    );
    let mut future = first.clone();
    future.ordinal = usize::MAX;
    validate(
        &error(store.row(&future, at), "E_METADATA"),
        prepared[0].source,
    );
    let index = store.row(&first, at).unwrap();
    let member = index.functions().next().unwrap();
    error(
        store.retain_function(&second, member, at, 4096),
        "E_METADATA",
    );
    let mut function = store.retain_function(&first, member, at, 4096).unwrap();
    validate(
        &error(other.function_lookup_count(&function, at), "E_METADATA"),
        prepared[0].source,
    );
    function.ordinal = usize::MAX;
    error(store.function(&function, at), "E_METADATA");
    validate(
        &error(store.function_lookup_count(&function, at), "E_METADATA"),
        prepared[0].source,
    );
    let key = member.origin().declaration.clone();
    let mut dependency = store
        .complete_dependency(&schedule, instance, &[first, second], 4096)
        .unwrap();
    let mut family = store.family(&dependency, &key, at, 4096).unwrap().unwrap();
    error(other.members(&family, at), "E_METADATA");
    family.ordinal = usize::MAX;
    error(store.members(&family, at), "E_METADATA");
    dependency.ordinal = usize::MAX;
    error(store.common(&dependency, at), "E_METADATA");
    error(store.headers(&dependency, at, 4096), "E_METADATA");
    error(store.instance(&dependency, at), "E_METADATA");
}
#[test]
fn failed_mutations_preserve_prior_rows_receipts_and_completion_state() {
    pair!(SIMPLE, schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let first = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let before = state(&store);
    error(
        store.append(prepared[0].check(&sources[0]), &originals[0], 4096),
        "E_METADATA",
    );
    assert_eq!(state(&store), before);
    error(
        store.complete_dependency(&schedule, instance, std::slice::from_ref(&first), 4096),
        "E_METADATA",
    );
    assert_eq!(state(&store), before);
    error(
        store.append(prepared[1].check(&sources[1]), &originals[1], MAXIMUM),
        "E_LIMIT",
    );
    assert_eq!(state(&store), before);
    let second = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let ids = [first, second];
    let before = state(&store);
    error(
        store.complete_dependency(&schedule, instance, &[ids[1].clone(), ids[0].clone()], 4096),
        "E_METADATA",
    );
    error(
        store.complete_dependency(&schedule, instance, &[ids[0].clone(), ids[0].clone()], 4096),
        "E_METADATA",
    );
    error(
        store.complete_dependency(&schedule, instance, &ids, MAXIMUM),
        "E_LIMIT",
    );
    assert_eq!(state(&store), before);
    store
        .complete_dependency(&schedule, instance, &ids, 4096)
        .unwrap();
    let completed = state(&store);
    error(
        store.complete_dependency(&schedule, instance, &ids, 4096),
        "E_METADATA",
    );
    error(
        store.append(prepared[1].check(&sources[1]), &originals[1], 4096),
        "E_METADATA",
    );
    assert_eq!(state(&store), completed);
}
#[test]
fn exact_and_one_byte_short_admission_includes_growth_and_returned_handle() {
    pair!(SIMPLE, schedule, instance, originals, prepared, sources, at);
    let empty = CheckedRowStore::new(4096, at).unwrap();
    let new_peak = empty.peak_metadata_bytes();
    assert!(CheckedRowStore::new(MAXIMUM - new_peak, at).is_ok());
    error(CheckedRowStore::new(MAXIMUM - new_peak + 1, at), "E_LIMIT");
    let mut probe = empty;
    let first = probe
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let append_peak = probe.peak_metadata_bytes();
    let append_bytes = probe.metadata_bytes();
    assert!(append_peak > append_bytes + first.metadata_bytes());
    let second = probe
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let second_peak = probe.peak_metadata_bytes();
    let key = probe
        .row(&first, at)
        .unwrap()
        .functions()
        .next()
        .unwrap()
        .origin()
        .declaration
        .clone();
    let dep = probe
        .complete_dependency(&schedule, instance, &[first, second], 4096)
        .unwrap();
    let complete_peak = probe.peak_metadata_bytes();
    let complete_bytes = probe.metadata_bytes();
    for _ in 0..2 {
        let mut store = CheckedRowStore::new(4096, at).unwrap();
        let before = state(&store);
        error(
            store.append(
                prepared[0].check(&sources[0]),
                &originals[0],
                MAXIMUM - append_peak + 1,
            ),
            "E_LIMIT",
        );
        assert_eq!(state(&store), before);
        let left = store
            .append(
                prepared[0].check(&sources[0]),
                &originals[0],
                MAXIMUM - append_peak,
            )
            .unwrap();
        assert_eq!(store.metadata_bytes(), append_bytes);
        let before = state(&store);
        error(
            store.append(
                prepared[1].check(&sources[1]),
                &originals[1],
                MAXIMUM - second_peak + 1,
            ),
            "E_LIMIT",
        );
        assert_eq!(state(&store), before);
        let right = store
            .append(
                prepared[1].check(&sources[1]),
                &originals[1],
                MAXIMUM - second_peak,
            )
            .unwrap();
        let ids = [left, right];
        let before = state(&store);
        error(
            store.complete_dependency(&schedule, instance, &ids, MAXIMUM - complete_peak + 1),
            "E_LIMIT",
        );
        assert_eq!(state(&store), before);
        let dependency = store
            .complete_dependency(&schedule, instance, &ids, MAXIMUM - complete_peak)
            .unwrap();
        assert_eq!(store.metadata_bytes(), complete_bytes);
        let lookup_peak =
            store.metadata_bytes() + size_of::<Budget>() + size_of::<StoredFamilyId>();
        let family = store
            .family(&dependency, &key, at, MAXIMUM - lookup_peak)
            .unwrap()
            .unwrap();
        assert_eq!(family.metadata_bytes(), size_of::<StoredFamilyId>());
        error(
            store.family(&dependency, &key, at, MAXIMUM - lookup_peak + 1),
            "E_LIMIT",
        );
    }
    assert_eq!(dep.metadata_bytes(), size_of::<StoredDependencyId>());
}
#[test]
fn private_helpers_rules_initializers_and_lambdas_keep_source_identity() {
    let text = "domain App\nlet amount be 7\ndef positive(from number of Int) ret Bool =\n  return number > 0\npublic rule accepted for Int =\n  call positive(from: it)\npublic def answer() ret Bool =\n  let predicate be function(value of Int) ret Bool =\n    return call positive(from: value)\n  return call predicate(value: amount)\n";
    pair!(text, schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let first = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let second = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let index = store.row(&first, at).unwrap();
    let functions: Vec<_> = index
        .functions()
        .map(|member| {
            let origin = member.origin();
            let id = store.retain_function(&first, member, at, 4096).unwrap();
            assert!(std::ptr::eq(
                origin,
                store.function(&id, at).unwrap().origin()
            ));
            id
        })
        .collect();
    assert!(
        functions
            .iter()
            .any(|id| store.function(id, at).unwrap().function().lambda)
    );
    assert!(functions.iter().any(|id| matches!(
        store.function(id, at).unwrap().origin().derivation,
        SourceDerivation::SourceLowering { ordinal: 0 }
    )));
    let private_key = index
        .functions()
        .find(|f| f.origin().declaration.name == ["positive"])
        .unwrap()
        .origin()
        .declaration
        .clone();
    let dependency = store
        .complete_dependency(&schedule, instance, &[first, second], 4096)
        .unwrap();
    assert!(
        store
            .family(&dependency, &private_key, at, 4096)
            .unwrap()
            .is_none()
    );
    for id in functions {
        assert_eq!(
            store.function(&id, at).unwrap().origin().source.file,
            prepared[0].source.file()
        );
    }
}

#[test]
fn fixed_and_sixty_four_rows_keep_handles_across_every_growth() {
    for count in [1, 64] {
        let mut manifest = "[project]\nname='family'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n".to_string();
        if count == 64 {
            manifest.push_str("[build]\nschema=1\nfeatures=['a','b','c','d','e','f']\n");
            for row in (0..64).rev() {
                let features = ['a', 'b', 'c', 'd', 'e', 'f']
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| row & (1 << bit) != 0)
                    .map(|(_, name)| format!("'{name}'"))
                    .collect::<Vec<_>>()
                    .join(",");
                manifest.push_str(&format!("[[build.configurations]]\nname='r{row:02}'\ntarget='{}'\nfeatures=[{features}]\nprofile='development'\n", rava_stdlib::TARGET));
            }
        }
        let configuration = if count == 1 {
            plain_configuration()
        } else {
            Arc::new(
                plain_configuration()
                    .catalog()
                    .select(
                        ConfigurationSelection {
                            root_configuration: Some("r00"),
                            root_features: &[],
                            target: rava_stdlib::TARGET,
                            profile: BuildProfile::Development,
                        },
                        MAX_CONFIGURATION_BYTES,
                    )
                    .unwrap(),
            )
        };
        let modules = ConfiguredLocalCapture::from_snapshots(
            vec![SnapshotNodeInput {
                manifest: snapshot("/family/rava.toml", &manifest),
                files: vec![("main.rava".into(), snapshot("/family/main.rava", SIMPLE))],
                local_edges: vec![],
            }],
            configuration.clone(),
            2048,
        )
        .unwrap()
        .materialize_selected(
            &StandardContext::from_root("/absent-family-standard"),
            CapturedStandard::Inputs(&[]),
            512,
        )
        .unwrap();
        let schedule = RowSchedule::new(&modules, 0).unwrap();
        let instance = schedule.instances().next().unwrap();
        let originals: Vec<_> = schedule
            .row_names(instance)
            .unwrap()
            .map(|name| schedule.originals(instance, name, 0).unwrap())
            .collect();
        let prepared = PreparedRow::new_for_configuration(&modules, &originals[0], &configuration);
        let source = [prepared.original()];
        let at = row_span(&originals[0]);
        let mut store = CheckedRowStore::new(8192, at).unwrap();
        let mut ids = Vec::new();
        let mut bodies = Vec::new();
        for original in &originals {
            let id = store
                .append(prepared.check(&source), original, 8192)
                .unwrap();
            let row = store.row(&id, at).unwrap();
            let function = row.functions().next().unwrap();
            let body = function.function() as *const Function;
            let handle = store.retain_function(&id, function, at, 8192).unwrap();
            ids.push(id);
            bodies.push((handle, body));
        }
        let key = store
            .function(&bodies[0].0, at)
            .unwrap()
            .origin()
            .declaration
            .clone();
        let dep = store
            .complete_dependency(&schedule, instance, &ids, 8192)
            .unwrap();
        let family = store.family(&dep, &key, at, 8192).unwrap().unwrap();
        assert_eq!(store.members(&family, at).unwrap().len(), count);
        for ((id, (handle, pointer)), name) in ids
            .iter()
            .zip(&bodies)
            .zip(schedule.row_names(instance).unwrap())
        {
            assert_eq!(store.row(id, at).unwrap().row_name(), name);
            assert_eq!(
                store.function(handle, at).unwrap().function() as *const Function,
                *pointer
            );
        }
        assert!(
            store
                .members(&family, at)
                .unwrap()
                .windows(2)
                .all(|pair| matches!((&pair[0].owner, &pair[1].owner), (FunctionOwner::Local(a), FunctionOwner::Local(b)) if a.ordinal != b.ordinal))
        );
    }
}

#[test]
fn common_contract_failure_leaves_all_checked_implementations_available() {
    let left =
        "domain App\ntype Hidden has\n  value of Int\npublic def answer() ret Int =\n  return 42\n";
    let right = left.replace("value of Int", "value of Bool");
    let modules = modules(left, &right);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 0).unwrap(),
        schedule.originals(instance, Some("right"), 0).unwrap(),
    ];
    let prepared = [
        PreparedRow::new(&modules, &originals[0], false),
        PreparedRow::new(&modules, &originals[1], true),
    ];
    let sources = [[prepared[0].original()], [prepared[1].original()]];
    let at = row_span(&originals[0]);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let ids = [
        store
            .append(prepared[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(prepared[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let before = state(&store);
    let failure = error(
        store.complete_dependency(&schedule, instance, &ids, 4096),
        "E_INTERFACE",
    );
    assert_eq!(state(&store), before);
    for (id, original) in ids.iter().zip(&prepared) {
        let row = store.row(id, at).unwrap();
        assert_eq!(
            row.functions().next().unwrap().origin().source.file,
            original.source.file()
        );
        assert!(
            failure
                .labels
                .iter()
                .any(|label| label.span.file() == original.source.file())
        );
    }
}
