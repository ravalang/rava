use super::super::super::{store::CheckedRowStore, test_support::*};
use super::*;
use crate::package::local::all_rows::schedule::RowSchedule;

const SOURCE: &str = "domain App\npublic type Team has\n  ids of List of Int\npublic type Answer is either\n  Yes\n  or No with Int\nalias Roster to Team\ndef entries(from team of Team) ret List of Int =\n  return team.ids\npublic noun team names Roster\npublic members values of Roster use entries\npublic rule positive for Int =\n  it > 0\nlet amount be 7\npublic def answer() ret Int =\n  return amount\n";
macro_rules! prepared {
    ($schedule:ident,$instance:ident,$originals:ident,$prepared:ident,$sources:ident,$at:ident) => {
        let modules = modules(SOURCE, SOURCE);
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
        let $at = $prepared[0].source.span(0..0).unwrap();
    };
}
#[test]
fn completed_headers_keep_every_kind_visibility_and_original_variant_case() {
    prepared!(schedule, instance, originals, prepared, sources, at);
    let additional_modules = modules(SIMPLE, SIMPLE);
    let additional_schedule = RowSchedule::new(&additional_modules, 0).unwrap();
    let additional_originals = additional_schedule
        .originals(
            additional_schedule.instances().next().unwrap(),
            Some("left"),
            0,
        )
        .unwrap();
    let additional_prepared = PreparedRow::new(&additional_modules, &additional_originals, false);
    let additional_sources = [additional_prepared.original()];
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let left = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let right = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let dependency = store
        .complete_dependency(&schedule, instance, &[left, right], 4096)
        .unwrap();
    assert_eq!(store.instance(&dependency, at).unwrap(), instance);
    let before = store.metadata_bytes();
    let inventory = store.headers(&dependency, at, 4096).unwrap();
    assert_eq!(inventory.instance(), instance);
    assert_eq!(inventory.declarations().len(), 9);
    assert!(
        inventory
            .declarations()
            .windows(2)
            .all(|p| p[0].key() < p[1].key())
    );
    let kinds: BTreeSet<_> = inventory
        .declarations()
        .iter()
        .map(|d| d.key().kind)
        .collect();
    assert_eq!(
        kinds,
        [
            SymbolKind::Record,
            SymbolKind::Variant,
            SymbolKind::Alias,
            SymbolKind::Function,
            SymbolKind::Constant,
            SymbolKind::Rule,
            SymbolKind::Noun,
            SymbolKind::Members
        ]
        .into_iter()
        .collect()
    );
    for entry in inventory.declarations() {
        assert!(std::ptr::eq(entry, inventory.get(entry.key()).unwrap()));
        assert!(prepared[0].source.slice(entry.declaration_span()).is_ok());
        let source = prepared[0].original();
        let mut name_span = None;
        visit_originals(&source, |original| {
            if original.kind == entry.key().kind && entry.key().name == [original.name] {
                name_span = Some(original.name_span);
            }
        });
        assert_eq!(Some(entry.name_span()), name_span);
        let name = entry.key().name[0].as_str();
        assert_eq!(
            entry.public(),
            !matches!(name, "Roster" | "entries" | "amount")
        );
        if name == "Answer" {
            let cases: Vec<_> = entry.cases().collect();
            assert_eq!(cases.iter().map(|c| c.0).collect::<Vec<_>>(), ["Yes", "No"]);
            for (_, span) in cases {
                assert!(prepared[0].source.slice(span).is_ok());
            }
        } else {
            assert_eq!(entry.cases().count(), 0);
        }
    }
    drop(inventory);
    assert_eq!(store.metadata_bytes(), before);
    store
        .append(
            additional_prepared.check(&additional_sources),
            &additional_originals,
            4096,
        )
        .unwrap();
    assert_eq!(
        store
            .headers(&dependency, at, 4096)
            .unwrap()
            .declarations()
            .len(),
        9
    );
    let other = CheckedRowStore::new(4096, at).unwrap();
    let error = other.headers(&dependency, at, 4096).err().unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, prepared[0].source);
}
#[test]
fn header_admission_has_repeatable_exact_peak_and_failure_keeps_store_owners() {
    prepared!(schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let rows = [
        store
            .append(prepared[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(prepared[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let dependency = store
        .complete_dependency(&schedule, instance, &rows, 4096)
        .unwrap();
    let initial = store.headers(&dependency, at, 8192).unwrap();
    let bytes = initial.metadata_bytes();
    let peak = initial.peak_metadata_bytes();
    assert!(peak > bytes);
    drop(initial);
    let extra = MAXIMUM - store.metadata_bytes() - peak;
    for _ in 0..3 {
        let exact = store.headers(&dependency, at, extra).unwrap();
        assert_eq!(exact.metadata_bytes(), bytes);
        assert_eq!(exact.peak_metadata_bytes(), peak);
        drop(exact);
        let error = store.headers(&dependency, at, extra + 1).err().unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared[0].source);
    }
    assert_eq!(store.row(&rows[0], at).unwrap().row_name(), Some("left"));
}
#[test]
fn omitted_substituted_and_unchecked_headers_fail_against_original_declarations() {
    prepared!(schedule, instance, originals, prepared, sources, at);
    for change in 0..7 {
        let mut summary = prepared[0].check(&sources[0]);
        let checker = &mut summary.checker;
        match change {
            0 => {
                checker
                    .standard_intrinsics
                    .symbols
                    .remove(&(SymbolKind::Function, "entries".into()));
            }
            1 => {
                checker
                    .standard_intrinsics
                    .declarations
                    .get_mut("Team")
                    .unwrap()
                    .key
                    .name[0] = "Other".into();
            }
            2 => {
                checker
                    .standard_intrinsics
                    .symbols
                    .get_mut(&(SymbolKind::Constant, "amount".into()))
                    .unwrap()
                    .public = true;
            }
            3 => {
                checker.checked_headers.aliases.clear();
            }
            4 => {
                checker.checked_headers.nouns.clear();
            }
            5 => {
                let concepts::CheckedMembers::Variant(cases) =
                    &mut checker.concepts.get_mut("Answer").unwrap().members
                else {
                    panic!()
                };
                cases.reverse();
            }
            _ => {
                checker.concepts.get_mut("Team").unwrap().declaration_span = at;
            }
        }
        let error = CommonHeaderInventory::new(&summary, instance, 4096, at)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, prepared[0].source);
    }
}

#[test]
fn source_module_borrows_complete_original_after_temporary_inventory_drops() {
    prepared!(schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let left = store
        .append(prepared[0].check(&sources[0]), &originals[0], 4096)
        .unwrap();
    let right = store
        .append(prepared[1].check(&sources[1]), &originals[1], 4096)
        .unwrap();
    let dependency = store
        .complete_dependency(&schedule, instance, &[left, right], 4096)
        .unwrap();
    let before = store.metadata_bytes();
    let module = {
        let inventory = store.headers(&dependency, at, 4096).unwrap();
        let owner = &prepared[0].owner;
        let module = inventory.source_module(owner, at).unwrap();
        assert_eq!(module.owner(), owner);
        for other in [
            ModuleIdentity::Local {
                instance: "a".repeat(64),
                domain: "App".into(),
            },
            ModuleIdentity::Local {
                instance: instance.as_str().into(),
                domain: "Missing".into(),
            },
            ModuleIdentity::Project {
                domain: "App".into(),
            },
        ] {
            let error = inventory.source_module(&other, at).unwrap_err();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, prepared[0].source);
        }
        module
    };
    assert_eq!(module.snapshot().file(), prepared[0].source.file());
    assert_eq!(module.snapshot().revision(), prepared[0].source.revision());
    assert_ne!(module.snapshot().file(), prepared[1].source.file());
    assert!(std::ptr::eq(
        module.snapshot().text(),
        prepared[0].source.text()
    ));
    assert_eq!(
        module.content_digest(),
        crate::package::hash(prepared[0].source.text().as_bytes())
    );
    assert!(
        module
            .declarations()
            .any(|d| d.key().kind == SymbolKind::Field)
    );
    assert!(
        module
            .declarations()
            .any(|d| d.key().kind == SymbolKind::Case)
    );
    for declaration in module.declarations() {
        assert_eq!(&declaration.key().module, module.owner());
        assert!(
            prepared[0]
                .source
                .slice(declaration.declaration_span())
                .is_ok()
        );
    }
    assert_eq!(store.metadata_bytes(), before);
}

#[test]
fn an_empty_original_module_remains_available_to_header_linking() {
    let modules = modules("domain App\n", "domain App\n");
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
    let at = prepared[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let rows = [
        store
            .append(prepared[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(prepared[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let dependency = store
        .complete_dependency(&schedule, instance, &rows, 4096)
        .unwrap();
    let inventory = store.headers(&dependency, at, 4096).unwrap();
    assert!(inventory.declarations().is_empty());
    let module = inventory.source_module(&prepared[0].owner, at).unwrap();
    assert_eq!(module.declarations().len(), 0);
    assert_eq!(module.snapshot().text(), "domain App\n");
}

#[test]
fn metered_exact_header_queries_preserve_borrowed_views_and_short_refusals() {
    prepared!(schedule, instance, originals, prepared, sources, at);
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let rows = [
        store
            .append(prepared[0].check(&sources[0]), &originals[0], 4096)
            .unwrap(),
        store
            .append(prepared[1].check(&sources[1]), &originals[1], 4096)
            .unwrap(),
    ];
    let dependency = store
        .complete_dependency(&schedule, instance, &rows, 4096)
        .unwrap();
    let inventory = store.headers(&dependency, at, 4096).unwrap();
    inventory.assert_charged_query_oracles(
        at,
        4096 + store.metadata_bytes() + inventory.metadata_bytes(),
    );
    let original_bytes = inventory.metadata_bytes();
    let mut missing = inventory.declarations()[0].key().clone();
    missing.name = vec!["unknown λ multiword header".into()];
    for query in inventory
        .declarations()
        .iter()
        .map(CommonHeaderRef::key)
        .chain([&missing])
    {
        let expected = inventory.get(query);
        let mut steps = 0usize;
        let actual = inventory
            .get_with_work(query, &mut |n| {
                steps += n;
                Ok(())
            })
            .unwrap();
        assert_eq!(
            actual.map(|v| v as *const _),
            expected.map(|v| v as *const _)
        );
        assert!(steps > 0);
        for shortage in [0usize, 1] {
            let maximum = steps - shortage;
            let mut consumed = 0usize;
            let result = inventory.get_with_work(query, &mut |n| {
                consumed = consumed.saturating_add(n);
                if consumed > maximum {
                    return Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        maximum as u64,
                        consumed as u64,
                        Some(at),
                    ));
                }
                Ok(())
            });
            assert_eq!(result.is_ok(), shortage == 0);
            match result {
                Ok(actual) => assert_eq!(
                    actual.map(|v| v as *const _),
                    expected.map(|v| v as *const _)
                ),
                Err(error) => {
                    assert_eq!(error.code, "E_LIMIT");
                    validate(&error, prepared[0].source);
                    assert!(error.labels.iter().any(|label| label.span == at));
                    assert!(consumed > maximum);
                }
            }
        }
        assert_eq!(inventory.metadata_bytes(), original_bytes);
    }
}

fn query_limit(at: Span, maximum: usize, consumed: usize) -> Diagnostic {
    crate::package::diagnostics::limit(
        "prepared import work",
        maximum as u64,
        consumed as u64,
        Some(at),
    )
}

// Both wrappers call this with a genuine completed inventory. The ordinary
// projector is independent of charged selection; Debug contains every header
// fact, complete type and original label as well as both storage receipts.
pub(super) fn assert_charged_query_oracles(
    inventory: &SharedHeaderInventory<'_>,
    at: Span,
    retained: usize,
) {
    let mut budget = Budget::package(MAXIMUM, at, "charged header query workspace bytes");
    budget.reserve(retained).unwrap();
    budget.reserve(query_work_metadata_bytes()).unwrap();
    let before = inventory.metadata_bytes();
    let entries = inventory.entries.as_ptr();
    let mut missing = inventory.entries[0].key.clone();
    missing.name = vec!["missing λ header".into()];
    for key in inventory
        .entries
        .iter()
        .map(CommonHeaderRef::key)
        .chain([&missing])
    {
        let expected_entry = inventory.get(key).map(|entry| entry as *const _);
        let mut steps = 0usize;
        let actual = inventory
            .get_with_work(key, &mut |n| {
                steps = steps.saturating_add(n);
                Ok(())
            })
            .unwrap();
        assert_eq!(actual.map(|entry| entry as *const _), expected_entry);
        if expected_entry.is_some() {
            let copy = key.clone();
            assert!(!std::ptr::eq(key, &copy));
            let mut copied_steps = 0usize;
            let copied = inventory
                .get_with_work(&copy, &mut |n| {
                    copied_steps = copied_steps.saturating_add(n);
                    Ok(())
                })
                .unwrap();
            assert_eq!(copied.map(|entry| entry as *const _), expected_entry);
            assert!(copied_steps > steps);
            for shortage in [0usize, 1] {
                let maximum = copied_steps - shortage;
                let mut consumed = 0usize;
                let result = inventory.get_with_work(&copy, &mut |n| {
                    consumed = consumed.saturating_add(n);
                    if consumed > maximum {
                        Err(query_limit(at, maximum, consumed))
                    } else {
                        Ok(())
                    }
                });
                if shortage == 0 {
                    assert_eq!(
                        result.unwrap().map(|entry| entry as *const _),
                        expected_entry
                    );
                } else {
                    let error = result.err().unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    assert!(error.labels.iter().any(|label| label.span == at));
                }
            }
        }
        for shortage in [0usize, 1] {
            let maximum = steps - shortage;
            let mut consumed = 0usize;
            let result = inventory.get_with_work(key, &mut |n| {
                consumed = consumed.saturating_add(n);
                if consumed > maximum {
                    Err(query_limit(at, maximum, consumed))
                } else {
                    Ok(())
                }
            });
            if shortage == 0 {
                assert_eq!(
                    result.unwrap().map(|entry| entry as *const _),
                    expected_entry
                );
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(error.labels.iter().any(|label| label.span == at));
            }
        }
        let expected = inventory.project(key, at, budget.used());
        if let Ok(header) = &expected {
            budget.reserve(header.peak_metadata_bytes()).unwrap();
            budget.release(header.peak_metadata_bytes() - header.metadata_bytes());
        }
        let mut steps = 0usize;
        let actual = inventory.project_with_work(key, at, budget.used(), &mut |n| {
            steps = steps.saturating_add(n);
            Ok(())
        });
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
        drop(actual);
        for shortage in [0usize, 1] {
            let maximum = steps - shortage;
            let mut consumed = 0usize;
            let result = inventory.project_with_work(key, at, budget.used(), &mut |n| {
                consumed = consumed.saturating_add(n);
                if consumed > maximum {
                    Err(query_limit(at, maximum, consumed))
                } else {
                    Ok(())
                }
            });
            if shortage == 0 {
                assert_eq!(format!("{result:?}"), format!("{expected:?}"));
            } else {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(error.labels.iter().any(|label| label.span == at));
            }
        }
        let bytes = expected
            .as_ref()
            .map_or(0, |header| header.metadata_bytes());
        drop(expected);
        budget.release(bytes);
    }
    let first = inventory
        .originals
        .iter()
        .find(|source| inventory.owner.owns(source.owner))
        .unwrap();
    let foreign = ModuleIdentity::Project {
        domain: "Foreign λ".into(),
    };
    let missing = match first.owner {
        ModuleIdentity::Local { instance, .. } => ModuleIdentity::Local {
            instance: instance.clone(),
            domain: "Missing λ".into(),
        },
        ModuleIdentity::Standard { bundle_digest, .. } => ModuleIdentity::Standard {
            bundle_digest: bundle_digest.clone(),
            domain: "Missing λ".into(),
        },
        _ => panic!("completed inventory owner"),
    };
    for owner in inventory
        .originals
        .iter()
        .filter(|source| inventory.owner.owns(source.owner))
        .map(|source| source.owner)
        .chain([&foreign, &missing])
    {
        let expected = inventory.source_module(owner, at);
        let mut steps = 0usize;
        let actual = inventory.source_module_with_work(owner, at, &mut |n| {
            steps = steps.saturating_add(n);
            Ok(())
        });
        match (&actual, &expected) {
            (Ok(actual), Ok(expected)) => {
                assert!(std::ptr::eq(actual.snapshot(), expected.snapshot()));
                assert!(std::ptr::eq(actual.owner(), expected.owner()));
                assert_eq!(actual.content_digest(), expected.content_digest());
            }
            (Err(actual), Err(expected)) => {
                assert_eq!(format!("{actual:?}"), format!("{expected:?}"))
            }
            _ => panic!("charged source selection must match its ordinary oracle"),
        }
        for shortage in [0usize, 1] {
            let maximum = steps - shortage;
            let mut consumed = 0usize;
            let result = inventory.source_module_with_work(owner, at, &mut |n| {
                consumed = consumed.saturating_add(n);
                if consumed > maximum {
                    Err(query_limit(at, maximum, consumed))
                } else {
                    Ok(())
                }
            });
            if shortage == 1 {
                let error = result.err().unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(error.labels.iter().any(|label| label.span == at));
            } else {
                match (result, &expected) {
                    (Ok(actual), Ok(expected)) => {
                        assert!(std::ptr::eq(actual.snapshot(), expected.snapshot()))
                    }
                    (Err(actual), Err(expected)) => {
                        assert_eq!(format!("{actual:?}"), format!("{expected:?}"))
                    }
                    _ => panic!("exact source query must match its ordinary oracle"),
                }
            }
        }
    }
    assert_eq!(inventory.metadata_bytes(), before);
    assert_eq!(inventory.entries.as_ptr(), entries);
}
