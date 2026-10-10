use super::*;

fn observation(error: &Diagnostic) -> (String, u64, u64) {
    error
        .explanation
        .as_ref()
        .unwrap()
        .facts
        .iter()
        .find_map(|fact| {
            if let FactValue::Budget {
                name,
                maximum: Some(maximum),
                observed: Some(observed),
            } = &fact.value
            {
                Some((name.clone(), *maximum, *observed))
            } else {
                None
            }
        })
        .unwrap()
}

#[test]
fn actual_retained_storage_and_repeated_peak_share_a_complete_nonzero_baseline() {
    let child = "domain Child\npublic type Box has\n  item of Int\npublic def keep(value of Box) ret Box =\n  return value\n";
    let root = "domain App\nimport Library.Child as Lib\npublic def keep(value of Lib.Box) ret Lib.Box =\n  return value\n";
    let modules = graph(root, child, None, &[]);
    with_row(&modules, |routes, imports, store, extra| {
        let store_bytes = store.metadata_bytes();
        let preparation_bytes = imports.metadata_bytes();
        let linked = LinkedRow::new(routes, imports, extra).unwrap();
        let receipt = linked_row_receipt(
            linked.module(),
            linked.calls(),
            routes.plan().sources(),
            MAXIMUM,
        )
        .unwrap();
        assert_eq!(
            linked.metadata_bytes(),
            receipt.heap_bytes + size_of::<LinkedRow>()
                - size_of::<rava_syntax::Module>()
                - size_of::<Calls>()
        );
        let retained = linked.metadata_bytes();
        let peak = linked.peak_metadata_bytes();
        assert!(peak > retained);
        drop(linked);
        let automatic =
            modules.metadata_bytes() + routes.metadata_bytes() + imports.metadata_bytes();
        let exact = MAXIMUM - automatic - peak;
        assert!(exact > extra && extra > store.metadata_bytes());
        for _ in 0..2 {
            let exact_linked = LinkedRow::new(routes, imports, exact).unwrap();
            assert_eq!(exact_linked.metadata_bytes(), retained);
            assert_eq!(exact_linked.peak_metadata_bytes(), peak);
            drop(exact_linked);
            let error = LinkedRow::new(routes, imports, exact + 1).err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            let (_, maximum, observed) = observation(&error);
            assert_eq!(maximum as usize, MAXIMUM);
            assert!(observed > maximum);
            validate(&error, &modules);
            assert_eq!(store.metadata_bytes(), store_bytes);
            assert_eq!(imports.metadata_bytes(), preparation_bytes);
        }
    });
}

#[test]
fn low_remaining_work_is_retained_across_namespace_refusal() {
    let root = "domain App\ndef one() ret Int =\n  return 1\npublic def answer() ret Int =\n  return call one()\n";
    let modules = materialize(
        vec![node(
            "app",
            &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
            &[("main.rava", root)],
            &[],
        )],
        None,
    );
    with_row(&modules, |routes, imports, store, extra| {
        let store_bytes = store.metadata_bytes();
        let preparation_bytes = imports.metadata_bytes();
        imports
            .admit_work(crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK - 3_000)
            .unwrap();
        let error = LinkedRow::new(routes, imports, extra).err().unwrap();
        assert_eq!(error.code, "E_LIMIT");
        let (resource, maximum, observed) = observation(&error);
        assert_eq!(resource, "prepared import work");
        assert_eq!(
            maximum,
            crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64
        );
        assert!(observed > maximum);
        validate(&error, &modules);
        assert_eq!(imports.admit_work(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(store.metadata_bytes(), store_bytes);
        assert_eq!(imports.metadata_bytes(), preparation_bytes);
    });
}

#[test]
fn complete_local_and_standard_linking_use_exact_and_short_existing_work_cursors() {
    let local = "domain App\nimport Library.Child as Lib\npublic def preserve(value of Lib.Box of (Int)) ret Lib.Box of (Int) =\n  return value\n";
    let standard = "domain App\nimport Rava.String as Strings\nimport Rava.Arguments as Args\npublic def preserve(value of Args.Arguments) ret Args.Arguments =\n  return value\npublic def count() ret Nat =\n  return call Strings.scalar count(of: \"é\")\n";
    for (root, domains) in [
        (local, &[][..]),
        (standard, &["Rava.Arguments", "Rava.String"][..]),
    ] {
        let modules = graph(root, CHILD, None, domains);
        let (used, retained, peak) = with_row(&modules, |routes, imports, _, extra| {
            let before = imports.work_remaining_for_test();
            let linked = LinkedRow::new(routes, imports, extra).unwrap();
            (
                before - imports.work_remaining_for_test(),
                linked.metadata_bytes(),
                linked.peak_metadata_bytes(),
            )
        });
        assert!(used > 0 && used < crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK);
        for shortage in [0, 1] {
            with_row(&modules, |routes, imports, store, extra| {
                let stored = store.metadata_bytes();
                let prepared = imports.metadata_bytes();
                let remaining = imports.work_remaining_for_test();
                assert!(remaining >= used);
                imports.admit_work(remaining - used + shortage).unwrap();
                let result = LinkedRow::new(routes, imports, extra);
                if shortage == 0 {
                    let linked = result.unwrap();
                    assert_eq!(linked.metadata_bytes(), retained);
                    assert_eq!(linked.peak_metadata_bytes(), peak);
                    let originals = linked.calls().source_ownership().unwrap().unwrap();
                    for source in imports.source_modules() {
                        let actual = originals.module(source.owner()).unwrap();
                        assert!(std::ptr::eq(actual.snapshot(), source.snapshot()));
                    }
                    let names = linked.calls().linked_symbols.as_ref().unwrap();
                    assert_eq!(names.entry_count(), originals.declaration_count());
                    for kind in [SymbolKind::Field, SymbolKind::Case] {
                        assert!(names.entries().any(|(_, key)| key.kind == kind));
                    }
                    assert!(linked.module().variants.is_empty());
                    assert!(linked.module().rules.is_empty());
                } else {
                    let error = result.err().unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    let (resource, maximum, observed) = observation(&error);
                    assert_eq!(resource, "prepared import work");
                    assert_eq!(
                        maximum,
                        crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64
                    );
                    assert!(observed > maximum);
                    validate(&error, &modules);
                }
                assert_eq!(imports.work_remaining_for_test(), 0);
                assert_eq!(imports.admit_work(1).err().unwrap().code, "E_LIMIT");
                assert_eq!(store.metadata_bytes(), stored);
                assert_eq!(imports.metadata_bytes(), prepared);
            });
        }
    }
}

#[test]
fn complete_linking_and_receiver_queries_share_one_exact_or_short_work_cursor() {
    let local = "domain App\nimport Library.Child as Lib\npublic def preserve(value of Lib.Box of (Int)) ret Lib.Box of (Int) =\n  return value\n";
    let standard = "domain App\nimport Rava.String as Strings\nimport Rava.Arguments as Args\npublic def preserve(value of Args.Arguments) ret Args.Arguments =\n  return value\npublic def count() ret Nat =\n  return call Strings.scalar count(of: \"é\")\n";
    for (root, domains) in [
        (local, &[][..]),
        (standard, &["Rava.Arguments", "Rava.String"][..]),
    ] {
        let modules = graph(root, CHILD, None, domains);
        let (link_work, receiver_work, retained, peak) =
            with_row(&modules, |routes, imports, _, extra| {
                let before = imports.work_remaining_for_test();
                let linked = LinkedRow::new(routes, imports, extra).unwrap();
                let after_link = imports.work_remaining_for_test();
                receiver_result(routes, imports, &linked, extra).unwrap();
                (
                    before - after_link,
                    after_link - imports.work_remaining_for_test(),
                    linked.metadata_bytes(),
                    linked.peak_metadata_bytes(),
                )
            });
        assert!(link_work > 0 && receiver_work > 1);
        let used = link_work + receiver_work;
        assert!(used < crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK);
        for shortage in [0, 1] {
            with_row(&modules, |routes, imports, store, extra| {
                let stored = store.metadata_bytes();
                let prepared = imports.metadata_bytes();
                let remaining = imports.work_remaining_for_test();
                assert!(remaining > used);
                imports.admit_work(remaining - used + shortage).unwrap();
                // A single shared cursor covers constructor, namespace, rewrite
                // and the independent complete original/name receiving gate.
                let linked = LinkedRow::new(routes, imports, extra).unwrap();
                assert_eq!(linked.metadata_bytes(), retained);
                assert_eq!(linked.peak_metadata_bytes(), peak);
                assert_eq!(imports.work_remaining_for_test(), receiver_work - shortage,);
                let result = receiver_result(routes, imports, &linked, extra);
                if shortage == 0 {
                    result.unwrap();
                    let owners = linked.calls().source_ownership().unwrap().unwrap();
                    for source in imports.source_modules() {
                        let actual = owners.module(source.owner()).unwrap();
                        assert!(std::ptr::eq(actual.snapshot(), source.snapshot()));
                    }
                    let names = linked.calls().linked_symbols.as_ref().unwrap();
                    assert_eq!(names.entry_count(), owners.declaration_count());
                    assert!(
                        names
                            .entries()
                            .any(|(_, key)| key.kind == SymbolKind::Field)
                    );
                    assert!(names.entries().any(|(_, key)| key.kind == SymbolKind::Case));
                    assert!(linked.module().variants.is_empty());
                    assert!(linked.module().rules.is_empty());
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "E_LIMIT");
                    let (resource, maximum, observed) = observation(&error);
                    assert_eq!(resource, "prepared import work");
                    assert_eq!(
                        maximum,
                        crate::elaboration::checked_rows::headers::PREPARED_IMPORT_WORK as u64
                    );
                    assert!(observed > maximum);
                    validate(&error, &modules);
                }
                assert_eq!(imports.work_remaining_for_test(), 0);
                assert_eq!(imports.admit_work(1).err().unwrap().code, "E_LIMIT");
                assert_eq!(store.metadata_bytes(), stored);
                assert_eq!(imports.metadata_bytes(), prepared);
            });
        }
    }
}
