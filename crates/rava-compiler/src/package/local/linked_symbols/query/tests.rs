use super::*;

fn symbols() -> (Vec<SymbolKey>, LinkedSymbols) {
    let mut keys = Vec::new();
    for module in [
        ModuleIdentity::Local {
            instance: "a".repeat(64),
            domain: "Library".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "b".repeat(64),
            domain: "Rava.String".into(),
        },
        ModuleIdentity::Standalone { domain: None },
    ] {
        for (kind, name) in [
            (SymbolKind::Function, vec!["café"]),
            (SymbolKind::Field, vec!["Range", "start"]),
            (SymbolKind::Case, vec!["Choice", "😸"]),
        ] {
            keys.push(SymbolKey {
                module: module.clone(),
                kind,
                name: name.into_iter().map(str::to_owned).collect(),
            });
        }
    }
    let linked = LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
    (keys, linked)
}

#[test]
fn fallible_queries_borrow_the_same_keys_spellings_and_absences() {
    let (keys, linked) = symbols();
    let receipt = linked.metadata_bytes();
    for key in &keys {
        let ordinary = linked.spelling(key).unwrap();
        let actual = linked
            .spelling_with_work(key, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert!(std::ptr::eq(ordinary, actual));
        let actual_key = linked
            .key_with_work(actual, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert!(std::ptr::eq(linked.key(ordinary).unwrap(), actual_key));
    }
    let mut missing = keys[0].clone();
    for change in 0..3 {
        match change {
            0 => missing.kind = SymbolKind::Builtin,
            1 => missing.name.push("missing".into()),
            _ => {
                missing.module = ModuleIdentity::Project {
                    domain: "Absent".into(),
                }
            }
        }
        assert_eq!(
            linked
                .spelling_with_work(&missing, &mut |_| Ok(()))
                .unwrap(),
            linked.spelling(&missing),
        );
    }
    for missing in ["", "$rava_link$", "$rava_link$9999999999999999", "café"] {
        assert_eq!(
            linked.key_with_work(missing, &mut |_| Ok(())).unwrap(),
            linked.key(missing),
        );
    }
    assert_eq!(linked.metadata_bytes(), receipt);
}

#[test]
fn query_work_is_shared_exact_and_one_step_short_without_touching_the_table() {
    let (keys, linked) = symbols();
    let spelling = linked.spelling(&keys[0]).unwrap();
    let mut needed = 0usize;
    linked
        .spelling_with_work(&keys[0], &mut |count| {
            needed += count;
            Ok(())
        })
        .unwrap();
    linked
        .key_with_work(spelling, &mut |count| {
            needed += count;
            Ok(())
        })
        .unwrap();
    assert!(needed > 0);
    for maximum in [needed * 2, needed * 2 - 1] {
        let mut used = 0usize;
        let mut charge = |count| {
            used = used.saturating_add(count);
            if used > maximum {
                Err(crate::package::diagnostics::limit(
                    "prepared import work",
                    maximum as u64,
                    used as u64,
                    None,
                ))
            } else {
                Ok(())
            }
        };
        for pass in 0..2 {
            linked.spelling_with_work(&keys[0], &mut charge).unwrap();
            let result = linked.key_with_work(spelling, &mut charge);
            assert_eq!(result.is_ok(), pass == 0 || maximum == needed * 2);
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
            }
        }
        assert_eq!(used, needed * 2);
    }
    assert_eq!(linked.key(spelling), Some(&keys[0]));
}

#[test]
fn first_refusal_and_unused_query_suffixes_preserve_error_and_input() {
    let (keys, linked) = symbols();
    let expected = crate::package::diagnostics::limit("prepared import work", 3, 4, None);
    let mut calls = 0usize;
    let result = linked.spelling_with_work(&keys[0], &mut |_| {
        calls += 1;
        Err(expected.clone())
    });
    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(calls, 1);
    let result = linked.key_with_work("anything", &mut |_| {
        calls += 1;
        Err(expected.clone())
    });
    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(calls, 2);
    let measure_key = |name: &str| {
        let mut key = keys[0].clone();
        key.module = ModuleIdentity::Project {
            domain: name.into(),
        };
        let mut used = 0usize;
        assert!(
            linked
                .spelling_with_work(&key, &mut |count| {
                    used += count;
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        used
    };
    assert_eq!(measure_key("Z"), measure_key(&"Z".repeat(10_000)));
    let measure_spelling = |name: &str| {
        let mut used = 0usize;
        assert!(
            linked
                .key_with_work(name, &mut |count| {
                    used += count;
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        used
    };
    assert_eq!(measure_spelling("Z"), measure_spelling(&"Z".repeat(10_000)));
    assert_eq!(
        linked.key(linked.spelling(&keys[0]).unwrap()),
        Some(&keys[0])
    );
}

#[test]
fn empty_queries_admit_their_finite_control_and_named_workspace() {
    let (_, linked) = symbols();
    let key = linked.rows[0].key.clone();
    let empty =
        LinkedSymbols::new(std::iter::empty(), &mut LocalMetadataBudget::new(), None).unwrap();
    let mut used = 0usize;
    assert!(
        empty
            .spelling_with_work(&key, &mut |count| {
                used += count;
                Ok(())
            })
            .unwrap()
            .is_none()
    );
    assert!(
        empty
            .key_with_work("absent", &mut |count| {
                used += count;
                Ok(())
            })
            .unwrap()
            .is_none()
    );
    assert_eq!(used, 7);
    assert!(LinkedSymbols::query_work_metadata_bytes() > size_of::<Diagnostic>());
}

#[test]
fn borrowed_component_queries_match_full_keys_and_preserve_short_refusals() {
    let (keys, linked) = symbols();
    for key in &keys {
        for name in [&key.name[0], "missing λ"] {
            let expected = linked.spelling_for(&key.module, key.kind, name);
            let mut needed = 0;
            let found = linked
                .spelling_for_with_work(&key.module, key.kind, name, &mut |n| {
                    needed += n;
                    Ok(())
                })
                .unwrap();
            assert_eq!(found, expected);
            if let (Some(found), Some(expected)) = (found, expected) {
                assert!(std::ptr::eq(found, expected));
            }
            assert!(needed > 0);
            for short in [0, 1] {
                let mut used = 13;
                let maximum = 13 + needed - short;
                let result = linked.spelling_for_with_work(&key.module, key.kind, name, &mut |n| {
                    used += n;
                    if used > maximum {
                        Err(crate::package::diagnostics::limit(
                            "prepared import work",
                            maximum as u64,
                            used as u64,
                            None,
                        ))
                    } else {
                        Ok(())
                    }
                });
                assert_eq!(result.is_ok(), short == 0);
                assert_eq!(used, 13 + needed);
            }
        }
    }
}

#[test]
fn encoded_reverse_ordinals_match_ordinary_lookup_for_valid_and_malformed_names() {
    let (_, linked) = symbols();
    let mut names = linked
        .entries()
        .map(|(name, _)| name.to_owned())
        .collect::<Vec<_>>();
    names.extend(
        [
            "$rava_link$0000000000000009",
            "$rava_link$0000000000000000tail",
            "$rava_link$000000000000000",
            "$rava_link$000000000000000x",
            "$rava_link$9999999999999999",
            "$rava_link$00000000000000é",
            "$rava_link$000000000000000-",
            "$rava_link$+000000000000000",
            "$rava_link$٠٠٠٠٠٠٠٠",
            "$Rava_link$0000000000000000",
            "",
        ]
        .map(str::to_owned),
    );
    for name in names {
        let expected = linked.key(&name);
        let mut required = 0;
        let actual = linked
            .key_with_work(&name, &mut |n| {
                required += n;
                Ok(())
            })
            .unwrap();
        assert_eq!(actual, expected, "{name}");
        if let (Some(actual), Some(expected)) = (actual, expected) {
            assert!(std::ptr::eq(actual, expected));
        }
        for short in [0, 1] {
            let mut used = 937usize;
            let maximum = used + required - short;
            let marker = crate::package::diagnostics::limit(
                "reverse names",
                maximum as u64,
                (maximum + 1) as u64,
                None,
            );
            let result = linked.key_with_work(&name, &mut |n| {
                used += n;
                if used > maximum {
                    Err(marker.clone())
                } else {
                    Ok(())
                }
            });
            if short == 0 {
                assert_eq!(result.unwrap(), expected);
            } else {
                assert_eq!(result.unwrap_err(), marker);
            }
            assert_eq!(used, 937 + required);
        }
    }
}

#[test]
fn shared_identity_comparisons_admit_pointer_checks_and_preserve_value_equality() {
    let (keys, _) = symbols();
    let key = &keys[0];
    let copy = key.clone();
    let mut shared_work = 0;
    assert_eq!(
        LinkedSymbols::compare_key_with_work(key, key, &mut |n| {
            shared_work += n;
            Ok(())
        })
        .unwrap(),
        Ordering::Equal
    );
    assert_eq!(shared_work, 2);
    let mut copied_work = 0;
    assert_eq!(
        LinkedSymbols::compare_key_with_work(key, &copy, &mut |n| {
            copied_work += n;
            Ok(())
        })
        .unwrap(),
        Ordering::Equal
    );
    assert!(copied_work > shared_work);
    let expected = crate::package::diagnostics::limit("prepared import work", 1, 2, None);
    let error =
        LinkedSymbols::compare_key_with_work(key, key, &mut |_| Err(expected.clone())).unwrap_err();
    assert_eq!(error, expected);
    let left = "é😸".to_owned();
    let right = left.clone();
    for other in [left.as_str(), right.as_str(), "é😹", "é"] {
        assert_eq!(
            LinkedSymbols::compare_text_with_work(&left, other, &mut |_| Ok(())).unwrap(),
            left.as_str().cmp(other)
        );
    }
}
