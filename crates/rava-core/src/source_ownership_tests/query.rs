use super::*;

fn assert_declaration(
    expected: Option<CheckedSourceDeclaration<'_>>,
    actual: Option<CheckedSourceDeclaration<'_>>,
) {
    match (expected, actual) {
        (Some(expected), Some(actual)) => {
            assert!(std::ptr::eq(expected.key(), actual.key()));
            assert!(std::ptr::eq(expected.owner(), actual.owner()));
            assert!(std::ptr::eq(expected.snapshot(), actual.snapshot()));
            assert_eq!(expected.declaration_span(), actual.declaration_span());
            assert_eq!(expected.kind(), actual.kind());
            assert_eq!(expected.snapshot_ref(), actual.snapshot_ref());
        }
        (None, None) => {}
        _ => panic!("metered declaration differs from ordinary lookup"),
    }
}

fn assert_module(table: &SourceOwnershipTable, owner: &ModuleIdentity) {
    let expected = table.module(owner);
    let actual = table
        .module_with_work(owner, &mut |_| Ok::<(), usize>(()))
        .unwrap();
    match (expected, actual) {
        (Some(expected), Some(actual)) => {
            assert!(std::ptr::eq(expected.owner(), actual.owner()));
            assert!(std::ptr::eq(expected.snapshot(), actual.snapshot()));
            for (expected, actual) in expected.declarations().zip(actual.declarations()) {
                assert_declaration(Some(expected), Some(actual));
            }
            assert_eq!(expected.declarations().len(), actual.declarations().len());
        }
        (None, None) => {}
        _ => panic!("metered module differs from ordinary lookup"),
    }
}

#[test]
fn metered_queries_retain_project_and_real_standard_originals_fields_and_cases() {
    let (mut store, project, key) = fixture();
    let text = include_str!("../../../../stdlib/Rava/String.rava");
    let file = snapshot(&mut store, "stdlib/Rava/String.rava", text);
    let mut standard = owner(file, "Rava.String");
    standard.module = ModuleIdentity::Standard {
        bundle_digest: "a".repeat(64),
        domain: "Rava.String".into(),
    };
    for (kind, names, spelling) in [
        (
            SymbolKind::Record,
            vec!["ScalarRange"],
            "public type ScalarRange",
        ),
        (
            SymbolKind::Field,
            vec!["ScalarRange", "start"],
            "  start of Index",
        ),
        (
            SymbolKind::Variant,
            vec!["NormalizationForm"],
            "public type NormalizationForm",
        ),
        (
            SymbolKind::Case,
            vec!["NormalizationForm", "NFC"],
            "  NFC\n",
        ),
        (
            SymbolKind::Function,
            vec!["utf8 byte count"],
            "public def utf8 byte count",
        ),
    ] {
        let start = text.find(spelling).unwrap();
        let until = start + text[start..].find('\n').unwrap() + 1;
        let mut item = declaration(&standard, kind, names[0], start..until);
        item.key.name = names.into_iter().map(str::to_owned).collect();
        standard.declarations.push(item);
    }
    // Retain authored declaration order separately from the sorted lookup index.
    standard.declarations.reverse();
    let owners = [standard.module.clone(), project.module.clone()];
    let mut keys: Vec<_> = standard
        .declarations
        .iter()
        .map(|d| d.key.clone())
        .collect();
    keys.push(key.clone());
    let table = SourceOwnershipTable::new(vec![standard, project]).unwrap();
    let metadata = table.metadata_bytes();
    let declaration_index = table.declarations.clone();
    let index_pointer = table.declarations.as_ptr();
    let source_pointer = table.sources.as_ptr();
    let mut ordered: Vec<_> = keys.iter().collect();
    ordered.sort();
    for (ordinal, key) in ordered.iter().enumerate() {
        assert_declaration(
            table.declaration(key),
            table
                .declaration_at_with_work(ordinal, &mut |_| Ok::<(), usize>(()))
                .unwrap(),
        );
    }
    for key in &keys {
        assert_declaration(
            table.declaration(key),
            table
                .declaration_with_work(key, &mut |_| Ok::<(), usize>(()))
                .unwrap(),
        );
    }
    for owner in &owners {
        assert_module(&table, owner);
    }
    for changed in [
        SymbolKey {
            kind: SymbolKind::Builtin,
            ..key.clone()
        },
        SymbolKey {
            name: vec!["día", "missing"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
            ..key.clone()
        },
        SymbolKey {
            module: ModuleIdentity::Standalone {
                domain: Some("Example".into()),
            },
            ..key
        },
    ] {
        assert_declaration(
            table.declaration(&changed),
            table
                .declaration_with_work(&changed, &mut |_| Ok::<(), usize>(()))
                .unwrap(),
        );
    }
    assert_module(
        &table,
        &ModuleIdentity::Project {
            domain: "Missing".into(),
        },
    );
    assert_eq!(table.metadata_bytes(), metadata);
    assert_eq!(table.declarations, declaration_index);
    assert_eq!(table.declarations.as_ptr(), index_pointer);
    assert_eq!(table.sources.as_ptr(), source_pointer);
}

#[test]
fn ordinal_queries_keep_exact_views_absences_and_first_work_refusal() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let metadata = table.metadata_bytes();
    let original = table.declaration(&key).unwrap();
    let mut steps = 0;
    let actual = table
        .declaration_at_with_work(0, &mut |n| {
            steps += n;
            Ok::<(), usize>(())
        })
        .unwrap();
    assert_declaration(Some(original), actual);
    assert_eq!(steps, 20);
    for ordinal in [0, table.declaration_count(), usize::MAX] {
        let needed = if ordinal == 0 { 20 } else { 3 };
        for short in [0, 1] {
            let mut used = 17;
            let maximum = 17 + 2 * needed - short;
            let mut charge = |n| {
                used += n;
                if used > maximum {
                    Err((maximum, used))
                } else {
                    Ok(())
                }
            };
            table
                .declaration_at_with_work(ordinal, &mut charge)
                .unwrap();
            let result = table.declaration_at_with_work(ordinal, &mut charge);
            assert_eq!(result.is_ok(), short == 0);
            if let Ok(value) = result {
                assert_declaration(if ordinal == 0 { Some(original) } else { None }, value);
            }
            assert_eq!(used, 17 + 2 * needed);
        }
    }
    let mut calls = 0;
    let result = table.declaration_at_with_work(0, &mut |_| {
        calls += 1;
        Err(713)
    });
    assert_eq!(result.unwrap_err(), 713);
    assert_eq!(calls, 1);
    assert_eq!(table.metadata_bytes(), metadata);
    assert_declaration(Some(original), table.declaration(&key));
}

#[test]
fn exact_and_one_step_short_queries_keep_a_persistent_cursor_and_original_table() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let mut single = 0;
    table
        .declaration_with_work(&key, &mut |count| {
            single += count;
            Ok::<(), usize>(())
        })
        .unwrap();
    assert!(single > 0);
    for maximum in [single * 2, single * 2 - 1] {
        let mut used = 0;
        let mut charge = |count| {
            used += count;
            if used > maximum { Err(used) } else { Ok(()) }
        };
        let first = table.declaration_with_work(&key, &mut charge).unwrap();
        assert_declaration(table.declaration(&key), first);
        let second = table.declaration_with_work(&key, &mut charge);
        assert_eq!(second.is_ok(), maximum == single * 2);
        if let Err(refused) = second {
            assert_eq!(refused, single * 2);
        }
        assert_eq!(used, single * 2);
    }
    let mut total = 0;
    table
        .module_with_work(&key.module, &mut |count| {
            total += count;
            Ok::<(), usize>(())
        })
        .unwrap();
    for maximum in [total, total - 1] {
        let mut used = 0;
        let result = table.module_with_work(&key.module, &mut |count| {
            used += count;
            if used > maximum { Err(used) } else { Ok(()) }
        });
        assert_eq!(result.is_ok(), maximum == total);
        assert_eq!(used, total);
    }
    assert_module(&table, &key.module);
    assert_declaration(table.declaration(&key), table.declaration(&key));
}

#[test]
fn first_callback_refusal_preserves_the_generic_error_owner() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let marker = Arc::new(());
    let mut calls = 0;
    let result = table.declaration_with_work(&key, &mut |_| {
        calls += 1;
        Err(marker.clone())
    });
    assert!(Arc::ptr_eq(&marker, &result.unwrap_err()));
    assert_eq!(calls, 1);
    let result = table.module_with_work(&key.module, &mut |_| {
        calls += 1;
        Err(marker.clone())
    });
    assert!(Arc::ptr_eq(&marker, &result.unwrap_err()));
    assert_eq!(calls, 2);
    assert!(table.declaration(&key).is_some());
}

#[test]
fn mismatched_prefixes_leave_long_query_tails_unvisited() {
    let (_, source, key) = fixture();
    let table = SourceOwnershipTable::new(vec![source]).unwrap();
    let measure_key = |key: &SymbolKey| {
        let mut used = 0;
        assert!(
            table
                .declaration_with_work(key, &mut |count| {
                    used += count;
                    Ok::<(), usize>(())
                })
                .unwrap()
                .is_none()
        );
        used
    };
    let mut short = key.clone();
    short.name = vec!["z".into()];
    let mut long = short.clone();
    long.name[0] = "z".repeat(10_000);
    assert_eq!(measure_key(&short), measure_key(&long));
    short.kind = SymbolKind::Field;
    long.kind = SymbolKind::Field;
    assert_eq!(measure_key(&short), measure_key(&long));
    let measure_owner = |owner: &ModuleIdentity| {
        let mut used = 0;
        assert!(
            table
                .module_with_work(owner, &mut |count| {
                    used += count;
                    Ok::<(), usize>(())
                })
                .unwrap()
                .is_none()
        );
        used
    };
    assert_eq!(
        measure_owner(&ModuleIdentity::Project { domain: "Z".into() }),
        measure_owner(&ModuleIdentity::Project {
            domain: "Z".repeat(10_000)
        }),
    );
}

#[test]
fn empty_tables_and_modules_charge_finite_work_and_concrete_error_workspace() {
    let (mut store, source, key) = fixture();
    let empty = SourceOwnershipTable::new(vec![]).unwrap();
    let mut used = 0;
    assert!(
        empty
            .declaration_with_work(&key, &mut |count| {
                used += count;
                Ok::<(), usize>(())
            })
            .unwrap()
            .is_none()
    );
    assert!(used > 0);
    assert_module(&empty, &key.module);
    let text = snapshot(&mut store, "empty.rava", "domain Empty\n");
    let empty_source = owner(text, "Empty");
    let empty_owner = empty_source.module.clone();
    let table = SourceOwnershipTable::new(vec![source, empty_source]).unwrap();
    assert_module(&table, &empty_owner);
    assert_eq!(table.module(&empty_owner).unwrap().declarations().len(), 0);
    assert!(SourceOwnershipTable::query_work_metadata_bytes::<()>() > 0);
    assert!(
        SourceOwnershipTable::query_work_metadata_bytes::<[u8; 8192]>()
            > SourceOwnershipTable::query_work_metadata_bytes::<()>() + 8192
    );
}
