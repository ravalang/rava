use super::super::test_support::*;
use super::*;
use crate::{
    package::local::{
        CapturedStandard, configured_capture::ConfiguredLocalCapture, snapshots::SnapshotNodeInput,
    },
    standard::StandardContext,
};
use rava_core::source_ownership::SourceDerivation;
use rava_source::{
    configuration::{BuildProfile, ConfigurationSelection, MAX_CONFIGURATION_BYTES},
    identity::SymbolKind,
};

macro_rules! pair {
    ($left:expr, $right:expr, $schedule:ident, $instance:ident, $rows:ident) => {
        pair!(
            $left,
            $right,
            $schedule,
            $instance,
            $rows,
            |_: &mut [PreparedRow<'_>]| {},
            |_: &mut [CheckedRowSummary<'_>]| {}
        );
    };
    ($left:expr, $right:expr, $schedule:ident, $instance:ident, $rows:ident, $prepare:expr, $change:expr) => {
        let modules = modules($left, $right);
        let $schedule = RowSchedule::new(&modules, 0).unwrap();
        let $instance = $schedule.instances().next().unwrap();
        let originals = [
            $schedule.originals($instance, Some("left"), 0).unwrap(),
            $schedule.originals($instance, Some("right"), 0).unwrap(),
        ];
        let mut prepared = [
            PreparedRow::new(&modules, &originals[0], false),
            PreparedRow::new(&modules, &originals[1], true),
        ];
        ($prepare)(&mut prepared);
        let sources = [[prepared[0].original()], [prepared[1].original()]];
        let mut summaries = [
            prepared[0].check(&sources[0]),
            prepared[1].check(&sources[1]),
        ];
        ($change)(&mut summaries);
        let indexes = [
            CheckedRowIndex::new(&summaries[0], &originals[0], 4096).unwrap(),
            CheckedRowIndex::new(&summaries[1], &originals[1], 4096).unwrap(),
        ];
        let $rows = [&indexes[0], &indexes[1]];
    };
}
fn explanation(error: &Diagnostic) {
    error.explanation.as_ref().unwrap().validate().unwrap();
}
#[test]
fn complete_families_keep_distinct_implementations_and_shared_contracts() {
    pair!(
        SIMPLE,
        &SIMPLE.replace("42", "6 times 7"),
        schedule,
        instance,
        rows
    );
    let dependency = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
    assert_eq!(dependency.instance(), instance);
    assert_eq!(dependency.rows().len(), 2);
    assert!(std::ptr::eq(dependency.common(), rows[0].common()));
    let key = rows[0].public_operations().next().unwrap().0.key.clone();
    let family = dependency.family(&key).unwrap();
    assert_eq!(family.declaration(), &key);
    assert_eq!(family.members().len(), 2);
    assert!(family.members()[0] != family.members()[1]);
    assert_ne!(
        family.members()[0].origin().source.file,
        family.members()[1].origin().source.file
    );
    assert!(family.borrowed_parameters().is_empty());
    for (member, row) in family.members().iter().zip(rows) {
        assert!(*member == row.function(&key, &SourceDerivation::Body).unwrap());
    }
}
#[test]
fn incomplete_reordered_duplicate_extra_and_foreign_rows_retain_manifest_anchor() {
    pair!(SIMPLE, SIMPLE, schedule, instance, rows);
    for wrong in [
        vec![],
        vec![rows[0]],
        vec![rows[1], rows[0]],
        vec![rows[0], rows[0]],
        vec![rows[0], rows[1], rows[1]],
    ] {
        let error = CommonDependency::new(&schedule, instance, &wrong, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, schedule.manifest_source(instance).unwrap());
    }
    let other = modules_named("foreign", &SIMPLE.replace("42", "43"), SIMPLE);
    let other_schedule = RowSchedule::new(&other, 0).unwrap();
    let other_instance = other_schedule.instances().next().unwrap();
    assert_ne!(instance, other_instance);
    let error = CommonDependency::new(&other_schedule, other_instance, &rows, 4096)
        .err()
        .unwrap();
    validate(
        &error,
        other_schedule.manifest_source(other_instance).unwrap(),
    );
}
#[test]
fn private_layout_and_public_rule_dependency_disagreement_preserve_both_sources() {
    let layout =
        "domain App\ntype Hidden has\n  value of Int\npublic def answer() ret Int =\n  return 42\n";
    let rule = "domain App\nalias Scalar to Int\ndef positive(from number of Scalar) ret Bool =\n  return number > 0\npublic rule accepted for Int =\n  call positive(from: it)\n";
    for (left, right) in [
        (layout, layout.replace("value of Int", "value of Bool")),
        (rule, rule.replace("number > 0", "number > 1")),
    ] {
        pair!(left, &right, schedule, instance, rows);
        let error = CommonDependency::new(&schedule, instance, &rows, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_INTERFACE");
        explanation(&error);
        assert!(
            error
                .labels
                .iter()
                .any(|l| l.span.file() != error.labels[0].span.file())
        );
        for label in &error.labels {
            assert!(rows.iter().flat_map(|row| row.functions()).any(|function| {
                function.origin().source.file == label.span.file()
                    && function.origin().source.revision == label.span.revision()
            }));
        }
    }
}
#[test]
fn rules_initializers_and_private_derived_bodies_keep_their_own_visibility() {
    let full = "domain App\nlet amount be 7\ndef accepted(from number of Int) ret Bool =\n  return number > 0\npublic rule positive for Int =\n  call accepted(from: it)\npublic def identity with any T(value of T) ret T =\n  return value\npublic def answer() ret Bool =\n  let predicate be function(value of Int) ret Bool =\n    return call accepted(from: value)\n  return call predicate(value: amount)\n";
    pair!(
        full,
        &full.replace("amount be 7", "amount be 9"),
        schedule,
        instance,
        rows,
        |prepared: &mut [PreparedRow<'_>]| {
            for row in prepared {
                row.module.public.insert("value:amount".into());
                row.calls
                    .symbols
                    .get_mut(&(SymbolKind::Constant, "amount".into()))
                    .unwrap()
                    .public = true;
            }
        },
        |_: &mut [CheckedRowSummary<'_>]| {}
    );
    let dependency = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
    assert_eq!(dependency.families.len(), 4);
    for (origin, derivation) in rows[0].public_operations() {
        let family = dependency.family(&origin.key).unwrap();
        assert_eq!(family.members().len(), 2);
        assert!(
            family
                .members()
                .iter()
                .all(|member| member.origin().derivation == derivation)
        );
    }
    assert!(rows[0].functions().any(|member| member.function().lambda));
    let helper = rows[0]
        .functions()
        .find(|member| member.origin().declaration.name == ["accepted"])
        .unwrap();
    assert!(dependency.family(&helper.origin().declaration).is_none());
    let constant = dependency
        .families
        .iter()
        .find(|f| f.declaration.kind == SymbolKind::Constant)
        .unwrap();
    assert_eq!(
        constant.members()[0].origin().derivation,
        SourceDerivation::SourceLowering { ordinal: 0 }
    );
}
#[test]
fn missing_public_member_and_missing_ownership_summary_are_rejected() {
    for mutation in 0..2 {
        pair!(
            SIMPLE,
            SIMPLE,
            schedule,
            instance,
            rows,
            |_: &mut [PreparedRow<'_>]| {},
            |summaries: &mut [CheckedRowSummary<'_>]| {
                if mutation == 0 {
                    summaries[1]
                        .checker
                        .standard_intrinsics
                        .symbols
                        .get_mut(&(SymbolKind::Function, "answer".into()))
                        .unwrap()
                        .public = false;
                } else {
                    summaries[1].checker.borrowed_parameters.remove("answer");
                }
            }
        );
        let error = CommonDependency::new(&schedule, instance, &rows, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        explanation(&error);
    }
}
#[test]
fn affine_borrowing_agrees_across_helpers_and_consuming_alternative_reports_parameter() {
    let borrowed = "domain App\ndef handle(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  return ()\npublic def operate(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  return call handle(resource: resource)\n";
    let consumed = borrowed.replacen("  return ()", "  when call close stream(stream: resource)\n    is perfect with closed then\n      yield ()\n    is imperfect with reason then\n      yield ()\n  return ()", 1);
    {
        pair!(borrowed, borrowed, schedule, instance, rows);
        let dependency = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
        assert!(
            dependency.families[0]
                .borrowed_parameters()
                .contains("resource")
        );
    }
    pair!(borrowed, &consumed, schedule, instance, rows);
    let error = CommonDependency::new(&schedule, instance, &rows, 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_INTERFACE");
    assert!(error.message.contains("resource"));
    assert!(
        error
            .labels
            .iter()
            .any(|l| l.span.file() != error.labels[0].span.file())
    );
    explanation(&error);
}
#[test]
fn exact_allowance_and_one_byte_short_keep_additional_receipts_stable() {
    pair!(SIMPLE, SIMPLE, schedule, instance, rows);
    let dependency = CommonDependency::new(&schedule, instance, &rows, 8192).unwrap();
    let bytes = dependency.metadata_bytes();
    let peak = dependency.peak_metadata_bytes();
    assert!(peak > bytes);
    assert!(bytes > size_of::<CommonDependency>());
    drop(dependency);
    for _ in 0..3 {
        let exact = CommonDependency::new(&schedule, instance, &rows, MAXIMUM - peak).unwrap();
        assert_eq!(exact.metadata_bytes(), bytes);
        assert_eq!(exact.peak_metadata_bytes(), peak);
        let error = CommonDependency::new(&schedule, instance, &rows, MAXIMUM - peak + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        explanation(&error);
        assert!(!error.labels.is_empty());
        assert!(error.labels.iter().all(|label| {
            schedule
                .manifest_source(instance)
                .unwrap()
                .slice(label.span)
                .is_ok()
                || rows.iter().any(|row| {
                    row.view()
                        .checker()
                        .standard_intrinsics
                        .source_ownership()
                        .unwrap()
                        .unwrap()
                        .snapshot(label.span.file(), label.span.revision())
                        .is_some_and(|source| source.slice(label.span).is_ok())
                })
        }));
    }
}

const SEMANTIC: &str = "domain App\npublic type Team has\n  ids of List of Int\npublic closed type Token has\n  code of Int\n  supports order using function key\ndef entries(from team of Team) ret List of Int =\n  return team.ids\npublic members entries of Team use entries\npublic members values of Team use entries\ndef key(from token of Token) ret Int =\n  return token.code\ndef unrelated() ret Int =\n  return 99\npublic def answer() ret Int =\n  return 42\n";

#[test]
fn public_members_and_closed_comparison_retain_private_operation_families_once() {
    pair!(
        SEMANTIC,
        &SEMANTIC.replace("return 42", "return 6 times 7"),
        schedule,
        instance,
        rows
    );
    let dependency = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
    let names: Vec<_> = dependency
        .families
        .iter()
        .map(|f| f.declaration.name[0].as_str())
        .collect();
    assert_eq!(names, ["answer", "entries", "key"]);
    assert!(dependency.families.iter().all(|f| f.members.len() == 2));
    for private in ["entries", "key"] {
        assert!(
            !rows[0]
                .public_operations()
                .any(|(origin, _)| origin.key.name == [private])
        );
    }
    let bytes = dependency.metadata_bytes();
    let peak = dependency.peak_metadata_bytes();
    assert!(peak > bytes);
    drop(dependency);
    for _ in 0..2 {
        let exact = CommonDependency::new(&schedule, instance, &rows, MAXIMUM - peak).unwrap();
        assert_eq!(exact.metadata_bytes(), bytes);
        let error = CommonDependency::new(&schedule, instance, &rows, MAXIMUM - peak + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        explanation(&error);
    }
}

#[test]
fn private_nominal_comparisons_follow_the_complete_common_contract() {
    let private = "domain App\nclosed type Hidden has\n  code of Int\n  supports order using function key\ndef key(from value of Hidden) ret Int =\n  return value.code\ndef other key(from value of Hidden) ret Int =\n  return value.code\ndef helper() ret Int =\n  return 1\npublic def answer() ret Int =\n  return 42\n";
    pair!(
        private,
        &private.replace("return 1", "return 2"),
        schedule,
        instance,
        rows
    );
    let same = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
    assert_eq!(same.families.len(), 2);
    assert!(same.families.iter().any(|f| f.declaration.name == ["key"]));
    drop(same);
    let changed = private.replace("using function key", "using function other key");
    pair!(private, &changed, schedule, instance, rows);
    // Every nominal, including an unreachable private one, carries its checked
    // comparison in the established common contract.
    let owner = rows[0].module_owners().next().unwrap();
    let error = rows[0]
        .common()
        .compare_module(
            rows[1].common(),
            owner,
            CommonRows {
                expected: Some("left"),
                observed: Some("right"),
            },
            MAXIMUM,
        )
        .unwrap_err();
    assert_eq!(error.code, "E_INTERFACE");
    explanation(&error);
    assert_eq!(
        CommonDependency::new(&schedule, instance, &rows, 4096)
            .err()
            .unwrap()
            .code,
        "E_INTERFACE"
    );
}

#[test]
fn missing_or_substituted_successful_selector_headers_are_rejected() {
    for mutation in 0..3 {
        pair!(
            SEMANTIC,
            SEMANTIC,
            schedule,
            instance,
            rows,
            |_: &mut [PreparedRow<'_>]| {},
            |summaries: &mut [CheckedRowSummary<'_>]| {
                let checker = &mut summaries[1].checker;
                let key = checker
                    .checked_headers
                    .members
                    .keys()
                    .next()
                    .unwrap()
                    .clone();
                match mutation {
                    0 => {
                        checker.checked_headers.members.remove(&key);
                    }
                    1 => {
                        let headers::CheckedMembersSelector::Function { function, .. } =
                            &mut checker
                                .checked_headers
                                .members
                                .get_mut(&key)
                                .unwrap()
                                .selector
                        else {
                            panic!()
                        };
                        *function = checker.names["unrelated"];
                    }
                    _ => {
                        checker
                            .checked_headers
                            .members
                            .get_mut(&key)
                            .unwrap()
                            .name_span = checker.module.members[1].name_span;
                    }
                }
            }
        );
        let error = CommonDependency::new(&schedule, instance, &rows, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        explanation(&error);
    }
}

#[test]
fn private_semantic_signatures_and_borrowing_are_compared_from_checked_bodies() {
    for mutation in 0..6 {
        pair!(
            SEMANTIC,
            SEMANTIC,
            schedule,
            instance,
            rows,
            |_: &mut [PreparedRow<'_>]| {},
            |summaries: &mut [CheckedRowSummary<'_>]| {
                let checker = &mut summaries[1].checker;
                let ordinal = checker.names["key"];
                let function = checker.functions[ordinal].as_mut().unwrap();
                let signature = &mut function.signature;
                match mutation {
                    0 => signature.result = Ty::String,
                    1 => signature.parameters[0].0 = "value".into(),
                    2 => signature.parameters[0].1 = Ty::Int,
                    3 => signature.effects ^= 1,
                    4 => {
                        signature.rigids.push(9999);
                        signature.generic_names.push("Added".into());
                        function.source_origin.as_mut().unwrap().rigids.push(9999);
                    }
                    _ => {
                        checker
                            .borrowed_parameters
                            .get_mut("key")
                            .unwrap()
                            .insert("from".into());
                    }
                }
            }
        );
        let error = CommonDependency::new(&schedule, instance, &rows, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_INTERFACE", "mutation {mutation}: {error:?}");
        explanation(&error);
        assert!(
            error
                .labels
                .iter()
                .any(|label| label.span.file() != error.labels[0].span.file())
        );
    }
}

#[test]
fn generic_signature_comparison_uses_original_ordinals_and_requirement_sets() {
    let generic = "domain App\npublic def same with any T(left of T, right of T) ret Bool where T supports equality =\n  return left == right\n";
    let extra = generic.replace(
        "domain App\n",
        "domain App\ndef identity with any U(value of U) ret U =\n  return value\n",
    );
    pair!(generic, &extra, schedule, instance, rows);
    CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
    // Compare the retained body independently of the already projected common
    // document, checking the retained signature before durable family transfer.
    pair!(
        generic,
        generic,
        schedule,
        instance,
        rows,
        |_: &mut [PreparedRow<'_>]| {},
        |summaries: &mut [CheckedRowSummary<'_>]| {
            summaries[1]
                .checker
                .functions
                .iter_mut()
                .flatten()
                .next()
                .unwrap()
                .signature
                .constraints
                .clear();
        }
    );
    let error = CommonDependency::new(&schedule, instance, &rows, 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_INTERFACE");
    assert!(error.message.contains("requirement"));
    explanation(&error);
}

#[test]
fn child_owned_selector_resolves_in_the_child_family_without_a_parent_copy() {
    use crate::standard_intrinsics::DeclarationOrigin;
    use rava_core::source_ownership::{AdmittedSourceModule, SourceOwnershipTable};
    use rava_source::identity::ModuleIdentity;
    let project = "[project]\nname='family'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
    let root_manifest = format!(
        "{project}[modules]\nApp='main.rava'\n[dependencies.Child]\npath='../child/rava.toml'\n"
    );
    let child_manifest = format!(
        "{project}[package]\nname='child'\nversion='1.0.0'\nexports=['Child']\n[modules]\nChild='main.rava'\n"
    );
    let root_source = "domain App\npublic members values of ChildTeam use child entries\n";
    let child_source = "domain Child\npublic type ChildTeam has\n  ids of List of Int\npublic def child entries(from team of ChildTeam) ret List of Int =\n  return team.ids\n";
    let configuration = plain_configuration();
    let modules = ConfiguredLocalCapture::from_snapshots(
        vec![
            SnapshotNodeInput {
                manifest: snapshot("/family/app/rava.toml", &root_manifest),
                files: vec![(
                    "main.rava".into(),
                    snapshot("/family/app/main.rava", root_source),
                )],
                local_edges: vec![("Child".into(), 1)],
            },
            SnapshotNodeInput {
                manifest: snapshot("/family/child/rava.toml", &child_manifest),
                files: vec![(
                    "main.rava".into(),
                    snapshot("/family/child/main.rava", child_source),
                )],
                local_edges: vec![],
            },
        ],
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
    let instances: Vec<_> = schedule.instances().collect();
    let child = schedule.originals(instances[0], None, 0).unwrap();
    let parent = schedule.originals(instances[1], None, 0).unwrap();
    let rows = [&child, &parent];
    let owners: Vec<_> = rows
        .iter()
        .map(|row| ModuleIdentity::Local {
            instance: row.row().instance().as_str().into(),
            domain: row.sources()[0].content().module().domain.clone(),
        })
        .collect();
    let syntax: Vec<_> = rows
        .iter()
        .map(|row| ast::parse(row.sources()[0].captured().source()).unwrap())
        .collect();
    let sources: Vec<_> = rows
        .iter()
        .zip(&owners)
        .zip(&syntax)
        .map(|((row, owner), declarations)| CommonSource {
            owner,
            source: row.sources()[0].captured().source(),
            declarations,
        })
        .collect();
    // Distinct authored names keep this fixture's existing unqualified linking exact.
    let mut linked = syntax[1].clone();
    linked.records.extend(syntax[0].records.iter().cloned());
    linked.functions.extend(syntax[0].functions.iter().cloned());
    linked.public.extend(syntax[0].public.iter().cloned());
    let ownership: Vec<_> = sources
        .iter()
        .map(|source| {
            crate::source_ownership::collect(
                Arc::new(source.source.clone()),
                source.declarations,
                source.owner.clone(),
            )
        })
        .collect();
    let mut calls = Calls::default();
    for (source, originals) in sources.iter().zip(&ownership) {
        for declaration in originals
            .declarations
            .iter()
            .filter(|d| d.key.name.len() == 1)
        {
            let key = &declaration.key;
            let category = match key.kind {
                SymbolKind::Function => "value",
                SymbolKind::Members => "members",
                _ => "type",
            };
            let origin = DeclarationOrigin {
                key: key.clone(),
                public: source
                    .declarations
                    .public
                    .contains(&format!("{category}:{}", key.name[0])),
            };
            if key.kind == SymbolKind::Record {
                calls.declarations.insert(key.name[0].clone(), origin);
            } else {
                calls
                    .symbols
                    .insert((key.kind, key.name[0].clone()), origin);
            }
        }
    }
    let selection = modules.content().select(&configuration, MAXIMUM).unwrap();
    let assertions: Vec<_> = rows
        .iter()
        .zip(&owners)
        .map(|(row, owner)| {
            let original = &row.sources()[0];
            AdmittedSourceModule {
                module: owner.clone(),
                relative_path: original.content().path().into(),
                length: original.captured().source().text().len(),
                source_digest: original.content().digest().clone(),
            }
        })
        .collect();
    calls.source_ownership = Some(Ok(Arc::new(
        SourceOwnershipTable::new_selected_with_metadata_limit(
            ownership,
            vec![],
            &selection,
            &assertions,
            MAXIMUM,
        )
        .unwrap(),
    )));
    let summary = check_complete_row(
        linked.clone(),
        calls.clone(),
        RowAuthorities {
            originals: &sources,
            graph: None,
            example_imports: None,
        },
        1 << 20,
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let child_index = CheckedRowIndex::new(&summary, &child, 4096).unwrap();
    let parent_index = CheckedRowIndex::new(&summary, &parent, 4096).unwrap();
    let child_rows = [&child_index];
    let parent_rows = [&parent_index];
    let child_family =
        CommonDependency::new(&schedule, child.row().instance(), &child_rows, 4096).unwrap();
    let parent_family =
        CommonDependency::new(&schedule, parent.row().instance(), &parent_rows, 4096).unwrap();
    let selector = child_index.public_operations().next().unwrap().0;
    assert_eq!(selector.key.name, ["child entries"]);
    assert!(child_family.family(&selector.key).is_some());
    assert!(parent_family.family(&selector.key).is_none());
    assert!(parent_family.families.is_empty());
    let at = sources[0].source.span(0..0).unwrap();
    let child_headers =
        headers::CommonHeaderInventory::new(&summary, child.row().instance(), 4096, at).unwrap();
    let parent_headers =
        headers::CommonHeaderInventory::new(&summary, parent.row().instance(), 4096, at).unwrap();
    assert_eq!(child_headers.declarations().len(), 2);
    assert_eq!(parent_headers.declarations().len(), 1);
    assert!(child_headers.get(&selector.key).is_some());
    assert!(parent_headers.get(&selector.key).is_none());
    let phrase = parent_headers.declarations()[0].key();
    let projected = parent_headers.project(phrase, at, 4096).unwrap();
    let headers::HeaderKind::Members {
        subject,
        selector: projected_selector,
        signature,
    } = projected.kind()
    else {
        panic!()
    };
    assert_eq!(*projected_selector, &selector.key);
    let rava_source::identity::InlineType::Named { declaration, .. } = subject else {
        panic!()
    };
    assert_eq!(declaration.module, owners[0]);
    assert_eq!(declaration.name, ["ChildTeam"]);
    assert_eq!(signature.parameters[0].label, "from");
    assert_eq!(signature.parameters[0].ty, *subject);
    assert!(child_family.family(projected_selector).is_some());
    assert!(parent_family.family(projected_selector).is_none());

    drop(projected);
    drop(parent_headers);
    drop(child_headers);
    drop(parent_family);
    drop(child_family);
    drop(parent_index);
    drop(child_index);
    let mut store = super::super::store::CheckedRowStore::new(4096, at).unwrap();
    let row = store.append(summary, &child, 4096).unwrap();
    let dependency = store
        .complete_dependency(&schedule, child.row().instance(), &[row], 4096)
        .unwrap();
    let mut receiver = check_complete_row(
        linked,
        calls,
        RowAuthorities {
            originals: &sources,
            graph: None,
            example_imports: None,
        },
        1 << 20,
    )
    .unwrap();
    let ordinal = receiver.checker.names["child entries"];
    let key = receiver.checker.functions[ordinal]
        .as_ref()
        .unwrap()
        .source_origin
        .as_ref()
        .unwrap()
        .declaration
        .clone();
    let family = store.family(&dependency, &key, at, 4096).unwrap().unwrap();
    headers::install_for_test(&mut receiver.checker, &store, family, ordinal, at);
    assert!(receiver.checker.functions[ordinal].is_none());
    let parent_index = CheckedRowIndex::new(&receiver, &parent, 4096).unwrap();
    let parent_indices = [&parent_index];
    let parent_family =
        CommonDependency::new(&schedule, parent.row().instance(), &parent_indices, 4096).unwrap();
    assert!(parent_family.family(&key).is_none());
    let inventory =
        headers::CommonHeaderInventory::new(&receiver, parent.row().instance(), 4096, at).unwrap();
    let projected = inventory
        .project(inventory.declarations()[0].key(), at, 4096)
        .unwrap();
    let headers::HeaderKind::Members {
        selector,
        signature,
        ..
    } = projected.kind()
    else {
        panic!()
    };
    assert_eq!(*selector, &key);
    assert_eq!(signature.parameters[0].label, "from");
}

#[test]
fn fixed_and_sixty_four_declared_rows_preserve_complete_coverage() {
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
        let summary = prepared.check(&source);
        // All rows here select the same original path, so the frozen source check
        // is reusable while each handle keeps its exact separate row authority.
        let indexes: Vec<_> = originals
            .iter()
            .map(|original| CheckedRowIndex::new(&summary, original, 4096).unwrap())
            .collect();
        let rows: Vec<_> = indexes.iter().collect();
        let dependency = CommonDependency::new(&schedule, instance, &rows, 4096).unwrap();
        assert_eq!(dependency.rows().len(), count);
        assert_eq!(dependency.families[0].members().len(), count);
        assert!(
            dependency.families[0]
                .members()
                .windows(2)
                .all(|p| p[0] != p[1])
        );
    }
}
