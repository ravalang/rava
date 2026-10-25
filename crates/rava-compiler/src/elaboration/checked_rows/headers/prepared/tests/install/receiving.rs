//! Receiving construction exercises real package linking and complete checked children.
use super::*;
use crate::{
    elaboration::{Checker, checked_rows::RowAuthorities, constants},
    package::local::all_rows::link::{
        LinkedRow,
        tests::{graph, with_row},
    },
};

fn receiving(
    parent: &str,
    child: &str,
    inspect: impl FnOnce(
        &mut Checker<'_>,
        &crate::elaboration::checked_rows::store::CheckedRowStore<'_>,
        usize,
    ),
) {
    receiving_with_local(parent, child, |_| {}, inspect);
}

fn receiving_with_local(
    parent: &str,
    child: &str,
    before: impl FnOnce(&mut Checker<'_>),
    inspect: impl FnOnce(
        &mut Checker<'_>,
        &crate::elaboration::checked_rows::store::CheckedRowStore<'_>,
        usize,
    ),
) {
    let modules = graph(parent, child, None, &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        let at = routes.plan().sources()[0].source.span(0..0).unwrap();
        let mut budget = Budget::package(MAXIMUM, at, "receiving checker fixture bytes");
        budget
            .reserve(
                extra
                    + routes.modules().metadata_bytes()
                    + routes.metadata_bytes()
                    + imports.metadata_bytes()
                    + linked.metadata_bytes(),
            )
            .unwrap();
        imports
            .validate_receiver(
                linked.calls(),
                &RowAuthorities {
                    originals: routes.plan().sources(),
                    graph: None,
                    example_imports: None,
                },
                &mut budget,
            )
            .unwrap();
        let (mut module, calls) = linked.into_parts();
        let calls = constants::initializers(&mut module, &calls).unwrap();
        let mut checker = Checker::empty(&module, false, None, &calls);
        checker.register_local_types(&module).unwrap();
        before(&mut checker);
        imports
            .initialize(&mut checker, &module, &calls, &mut budget)
            .unwrap();
        checker.check_source_bodies().unwrap();
        inspect(&mut checker, store, budget.used());
    });
}

#[test]
fn constructor_batches_preserve_local_backing_and_same_spelled_imported_owners() {
    use std::cell::RefCell;

    let child = "domain Child\npublic type Signal is either\n  Ready\n  or Waiting with Int\npublic def signal() ret Signal =\n  return Signal.Waiting with 42\n";
    let parent = "domain App\nimport Library.Child as Lib\ntype Signal is either\n  Ready\n  or Waiting with String\ndef local() ret Signal =\n  return Waiting with \"local\"\ndef imported() ret Lib.Signal =\n  return Lib.Signal.Waiting with 42\npublic def answer() ret Int =\n  return when call Lib.signal()\n    is Lib.Signal.Ready then\n      yield 0\n    is Lib.Signal.Waiting with number then\n      yield number\n";
    let original = RefCell::new(Vec::new());
    receiving_with_local(
        parent,
        child,
        |checker| {
            for (name, values) in &checker.constructors {
                original.borrow_mut().push((
                    name.clone(),
                    name.as_ptr() as usize,
                    values.as_ptr() as usize,
                    values.clone(),
                    values
                        .iter()
                        .map(|(owner, _)| owner.as_ptr() as usize)
                        .collect::<Vec<_>>(),
                ));
            }
            assert!(checker.constructors.contains_key("Waiting"));
        },
        |checker, store, _| {
            for (name, key_pointer, values_pointer, expected, owner_pointers) in
                original.borrow().iter()
            {
                let (key, values) = checker.constructors.get_key_value(name).unwrap();
                assert_eq!(key.as_ptr() as usize, *key_pointer);
                assert_eq!(values.as_ptr() as usize, *values_pointer);
                assert_eq!(values, expected);
                assert_eq!(
                    values
                        .iter()
                        .map(|(owner, _)| owner.as_ptr() as usize)
                        .collect::<Vec<_>>(),
                    *owner_pointers,
                );
            }
            let signal = checker
                .imported_headers
                .nominals
                .iter()
                .find(|value| value.concept.declaration.name == ["Signal"])
                .unwrap();
            assert!(matches!(
                &signal.concept.declaration.module,
                ModuleIdentity::Local { domain, .. } if domain == "Child"
            ));
            for (case, ordinal) in [("Ready", 0), ("Waiting", 1)] {
                assert_eq!(
                    checker.constructors[&format!("{}.{case}", signal.name)],
                    [(signal.name.clone(), ordinal)],
                );
            }
            assert_ne!(checker.constructors["Waiting"][0].0, signal.name);
            let before = store.metadata_bytes();
            crate::elaboration::ownership::check_all(checker).unwrap();
            assert_eq!(store.metadata_bytes(), before);
        },
    );
}

#[test]
fn imported_empty_modes_match_consuming_queries_and_nonempty_modes_keep_borrowed_forwarding() {
    let child = "domain Child\npublic def answer() ret Int =\n  return 42\npublic def borrow(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  return ()\npublic def consume(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  when call close stream(stream: resource)\n    is perfect with closed then\n      yield ()\n    is imperfect with reason then\n      yield ()\n  return ()\n";
    let parent = "domain App\nimport Library.Child as Lib\npublic def answer() ret Int =\n  return call Lib.answer()\npublic def forward(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  return call Lib.borrow(resource: resource)\npublic def finish(resource of Stream of (Int, StreamIssue)) ret Unit requires [FileRead, State] =\n  return call Lib.consume(resource: resource)\n";
    receiving(parent, child, |checker, store, _| {
        let mut imported_count = 0;
        for (ordinal, signature) in checker.signatures.iter().enumerate() {
            let Some(slot) = checker.imported_functions.get(ordinal) else {
                continue;
            };
            imported_count += 1;
            assert!(checker.functions[ordinal].is_none());
            let at = slot.origin().declaration_span;
            let member = &store.members(slot.family(), at).unwrap()[0];
            let original = store.function(member, at).unwrap();
            let expected = original.borrowed_parameters().unwrap();
            let (name, _) = checker
                .names
                .iter()
                .find(|(_, target)| **target == ordinal)
                .unwrap();
            let actual = checker.borrowed_parameters.get(name);
            assert_eq!(actual.is_none(), expected.is_empty());
            let signature = signature.as_ref().unwrap();
            for label in signature
                .parameters
                .iter()
                .map(|(label, _)| label.as_str())
                .chain(["unrelated label"])
            {
                assert_eq!(
                    actual.is_some_and(|labels| labels.contains(label)),
                    expected.contains(label),
                );
            }
            if slot.origin().declaration.name == ["borrow"] {
                assert!(actual.unwrap().contains("resource"));
            } else {
                assert!(actual.is_none());
            }
        }
        assert_eq!(imported_count, 3);
        crate::elaboration::ownership::check_all(checker).unwrap();
        for function in checker.functions.iter().flatten() {
            let summary = checker.borrowed_parameters.get(&function.name).unwrap();
            let original = function.source_origin.as_ref().unwrap();
            assert_eq!(
                summary.contains("resource"),
                original.declaration.name == ["forward"],
            );
        }
    });
}

#[test]
fn borrowed_rule_closure_matches_the_ordinary_original_hash_and_dependencies() {
    let parent = "domain App\ntype Point has\n  x of Int\nalias Coordinate to Int\ndef positive(from value of Coordinate) ret Bool =\n  return value > 0\npublic rule valid for Point =\n  call positive(from: it.x)\npublic def answer() ret Int =\n  return 42\n";
    receiving(parent, "domain Child\n", |checker, store, retained| {
        checker.fingerprint_rules().unwrap();
        let expected: Vec<_> = checker
            .rules
            .values()
            .map(|rule| {
                let dependencies: std::collections::BTreeSet<_> =
                    rule.dependencies.iter().cloned().collect();
                (rule.fingerprint.clone(), dependencies)
            })
            .collect();
        checker.fingerprint_rules_imported(store, retained).unwrap();
        let actual: Vec<_> = checker
            .rules
            .values()
            .map(|rule| {
                let dependencies: std::collections::BTreeSet<_> =
                    rule.dependencies.iter().cloned().collect();
                (rule.fingerprint.clone(), dependencies)
            })
            .collect();
        assert_eq!(actual, expected);
    });
}

#[test]
fn imported_rule_closure_reaches_a_private_helper_and_captured_initializer() {
    let parent = "domain App\nimport Library.Child as Lib\npublic rule valid for Int =\n  call Lib.positive(from: it)\npublic def answer() ret Int =\n  return 42\n";
    let child = "domain Child\nlet threshold be 0\ndef helper(from value of Int) ret Bool =\n  return value > threshold\npublic def positive(from value of Int) ret Bool =\n  return call helper(from: value)\n";
    receiving(parent, child, |checker, store, retained| {
        let before = store.metadata_bytes();
        checker.fingerprint_rules_imported(store, retained).unwrap();
        let rule = checker.rules.values().next().unwrap();
        assert!(rava_source::identity::valid_digest(&rule.fingerprint));
        assert!(rule.dependencies.iter().any(|name| name.contains("helper")));
        assert!(
            rule.dependencies
                .iter()
                .any(|name| name.contains("threshold"))
        );
        assert_eq!(store.metadata_bytes(), before);
    });
}

#[test]
fn imported_rule_closure_tracks_changed_private_source_and_terminates_recursive_diamonds() {
    let parent = "domain App\nimport Library.Child as Lib\npublic rule valid for Int =\n  call Lib.positive(from: it)\npublic def answer() ret Int =\n  return 42\n";
    let child = "domain Child\ndef bottom(from value of Int) ret Bool =\n  return when value > 0 then call bottom(from: value minus 1) otherwise true\ndef left(from value of Int) ret Bool =\n  return call bottom(from: value)\ndef right(from value of Int) ret Bool =\n  return call bottom(from: value)\npublic def positive(from value of Int) ret Bool =\n  return call left(from: value) and call right(from: value)\n";
    let mut hashes = Vec::new();
    for child in [
        child.to_owned(),
        child.replace("otherwise true", "otherwise false"),
    ] {
        receiving(parent, &child, |checker, store, retained| {
            checker.fingerprint_rules_imported(store, retained).unwrap();
            let rule = checker.rules.values().next().unwrap();
            assert_eq!(
                rule.dependencies
                    .iter()
                    .filter(|name| name.contains("bottom"))
                    .count(),
                1
            );
            hashes.push(rule.fingerprint.clone());
        });
    }
    assert_ne!(hashes[0], hashes[1]);
}

#[test]
fn borrowed_rule_closure_refuses_a_missing_original_at_its_authored_span() {
    let parent = "domain App\ndef positive(from value of Int) ret Bool =\n  return value > 0\npublic rule valid for Int =\n  call positive(from: it)\npublic def answer() ret Int =\n  return 42\n";
    receiving(parent, "domain Child\n", |checker, store, retained| {
        let function = checker
            .functions
            .iter_mut()
            .flatten()
            .find(|function| {
                function.source_origin.as_ref().is_some_and(|origin| {
                    origin
                        .declaration
                        .name
                        .iter()
                        .any(|name| name == "positive")
                })
            })
            .unwrap();
        let at = function.span;
        function.source_origin = None;
        let error = checker
            .fingerprint_rules_imported(store, retained)
            .unwrap_err();
        assert_eq!(error.code, "E_METADATA");
        assert!(error.labels.iter().any(|label| label.span == at));
        error.explanation.as_ref().unwrap().validate().unwrap();
    });
}

#[test]
fn borrowed_rule_closure_admits_its_exact_peak_and_refuses_one_byte_short() {
    let parent = "domain App\npublic rule valid for Int =\n  it > 0\npublic def answer() ret Int =\n  return 42\n";
    let mut peak = 0;
    receiving(parent, "domain Child\n", |checker, store, retained| {
        peak = checker.fingerprint_rules_imported(store, retained).unwrap();
    });
    assert!(peak > 0);
    for shortage in [0, 1] {
        receiving(parent, "domain Child\n", |checker, store, _| {
            let result = checker.fingerprint_rules_imported(store, MAXIMUM - peak + shortage);
            assert_eq!(result.is_ok(), shortage == 0, "{result:?}");
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
        });
    }
}

#[test]
fn rule_only_validated_dependencies_keep_the_private_predicate_and_ordinary_parity() {
    let rules = "rule positive for Int =\n  it > 0\npublic alias Positive to Validated of Int by positive\n";
    let parent = "domain App\nimport Library.Child as Lib\npublic rule big for Lib.Positive =\n  its value > 1\npublic def answer() ret Int =\n  return 42\n";
    let mut imported = Vec::new();
    let mut ordinary = Vec::new();
    for rules in [rules.to_owned(), rules.replace("it > 0", "it >= 0")] {
        receiving(
            parent,
            &format!("domain Child\n{rules}"),
            |checker, store, retained| {
                checker.fingerprint_rules_imported(store, retained).unwrap();
                let rule = checker.rules.values().next().unwrap();
                imported.push(rule.fingerprint.clone());
            },
        );
        let parent = format!(
            "domain App\n{rules}public rule big for Positive =\n  its value > 1\npublic def answer() ret Int =\n  return 42\n"
        );
        receiving(&parent, "domain Child\n", |checker, store, retained| {
            checker.fingerprint_rules().unwrap();
            let expected: Vec<_> = checker
                .rules
                .values()
                .map(|rule| rule.fingerprint.clone())
                .collect();
            let big = checker
                .rules
                .values()
                .find(|rule| checker.authored_rule_name(&rule.declaration.name) == "big")
                .unwrap();
            ordinary.push(big.fingerprint.clone());
            checker.fingerprint_rules_imported(store, retained).unwrap();
            assert_eq!(
                checker
                    .rules
                    .values()
                    .map(|rule| rule.fingerprint.clone())
                    .collect::<Vec<_>>(),
                expected
            );
        });
    }
    assert_ne!(imported[0], imported[1]);
    assert_ne!(ordinary[0], ordinary[1]);
}

#[test]
fn called_narrative_rules_preserve_their_vocabulary_in_both_fingerprint_paths() {
    let parent = "domain App\ntype Team has\n  values of List of Int\ndef member ids(from team of Team) ret Set of Int =\n  return call unique values(in: team's values)\nnoun team names Team\nmembers identifiers of Team use member ids\nA valid team must have at least 1 identifiers\npublic rule approved for Team =\n  it satisfies valid team\npublic def answer() ret Int =\n  return 42\n";
    receiving(parent, "domain Child\n", |checker, store, retained| {
        checker.fingerprint_rules().unwrap();
        let expected: Vec<_> = checker
            .rules
            .values()
            .map(|rule| rule.fingerprint.clone())
            .collect();
        checker.fingerprint_rules_imported(store, retained).unwrap();
        assert_eq!(
            checker
                .rules
                .values()
                .map(|rule| rule.fingerprint.clone())
                .collect::<Vec<_>>(),
            expected
        );
    });
}

#[test]
fn imported_callable_slots_follow_local_generics_and_keep_original_bodies_in_store() {
    let child =
        "domain Child\npublic def keep with any T(from value of T) ret T =\n  return value\n";
    let parent = "domain App\nimport Library.Child as Lib\npublic def local with any U(from value of U) ret U =\n  return call Lib.keep(from: value)\npublic def answer() ret Int =\n  return call local(from: 42)\n";
    let modules = graph(parent, child, None, &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let store_bytes = store.metadata_bytes();
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        let at = routes.plan().sources()[0].source.span(0..0).unwrap();
        let mut budget = Budget::package(MAXIMUM, at, "receiving checker fixture bytes");
        budget
            .reserve(
                extra
                    + routes.modules().metadata_bytes()
                    + routes.metadata_bytes()
                    + imports.metadata_bytes()
                    + linked.metadata_bytes(),
            )
            .unwrap();
        imports
            .validate_receiver(
                linked.calls(),
                &RowAuthorities {
                    originals: routes.plan().sources(),
                    graph: None,
                    example_imports: None,
                },
                &mut budget,
            )
            .unwrap();
        let (mut module, calls) = linked.into_parts();
        let calls = constants::initializers(&mut module, &calls).unwrap();
        let local_count = module.functions.len();
        let mut checker = Checker::empty(&module, false, None, &calls);
        checker.register_local_types(&module).unwrap();
        imports
            .initialize(&mut checker, &module, &calls, &mut budget)
            .unwrap();
        assert_eq!(local_count, 2);
        assert_eq!(checker.functions.len(), 3);
        assert!(checker.functions[local_count].is_none());
        assert!(checker.imported_functions.get(local_count).is_some());
        let imported_rigid = checker.signatures[local_count].as_ref().unwrap().rigids[0];
        let local_rigid = checker.signatures[0].as_ref().unwrap().rigids[0];
        assert_ne!(imported_rigid, local_rigid);
        checker.check_source_bodies().unwrap();
        assert!(checker.functions[..local_count].iter().all(Option::is_some));
        assert!(checker.functions[local_count].is_none());
        checker
            .imported_functions
            .validate_families(&checker, store, at)
            .unwrap();
        assert_eq!(store.metadata_bytes(), store_bytes);
        for function in checker.functions.iter().flatten() {
            assert_eq!(function.span.file(), at.file());
        }
    });
}

#[test]
fn field_members_rebind_imported_record_layouts_without_selector_callables() {
    let child = "domain Child\npublic type Team with any Item has\n  ids of List of Item\npublic members values of Team of (Int) use its ids\n";
    let parent = "domain App\nimport Library.Child as Lib\nnoun team names Lib.Team of (Int)\nmembers people of Lib.Team of (Int) use its ids\nrule positive for Int =\n  it > 0\npublic A small team must have at most 3 positive people\npublic def answer() ret Int =\n  return 42\n";
    receiving(parent, child, |checker, store, retained| {
        let imported = checker
            .imported_headers
            .members
            .iter()
            .find(|m| m.original.key.name == ["values"])
            .unwrap();
        assert!(imported.selector.is_none());
        let crate::elaboration::checked_rows::headers::CheckedMembersSelector::Field {
            name,
            collection,
        } = &imported.checked.selector
        else {
            panic!()
        };
        assert_eq!(name, "ids");
        assert_eq!(collection, &Ty::list(Ty::Int));
        let before = store.metadata_bytes();
        checker.fingerprint_rules_imported(store, retained).unwrap();
        let rule = checker
            .rules
            .values()
            .find(|rule| rule.members_phrase.is_some())
            .unwrap();
        assert!(rule.dependencies.iter().any(|name| name.contains("Team")));
        assert!(rava_source::identity::valid_digest(&rule.fingerprint));
        assert_eq!(store.metadata_bytes(), before);
    });
}

#[test]
fn qualified_field_members_keep_local_fingerprint_parity() {
    let parent = "domain App\ntype Team has\n  ids of List of Int\nnoun team names Team\nmembers people of Team use its ids\nrule positive for Int =\n  it > 0\npublic A small team must have at most 3 positive people\npublic def answer() ret Int =\n  return 42\n";
    let mut hashes = Vec::new();
    for parent in [parent.to_owned(), parent.replace("ids", "people")] {
        receiving(&parent, "domain Child\n", |checker, store, retained| {
            checker.fingerprint_rules().unwrap();
            let expected: Vec<_> = checker
                .rules
                .values()
                .map(|rule| rule.fingerprint.clone())
                .collect();
            checker.fingerprint_rules_imported(store, retained).unwrap();
            assert_eq!(
                checker
                    .rules
                    .values()
                    .map(|rule| rule.fingerprint.clone())
                    .collect::<Vec<_>>(),
                expected
            );
            hashes.push(
                checker
                    .rules
                    .values()
                    .find(|rule| rule.members_phrase.is_some())
                    .unwrap()
                    .fingerprint
                    .clone(),
            );
        });
    }
    assert_ne!(hashes[0], hashes[1]);
}
