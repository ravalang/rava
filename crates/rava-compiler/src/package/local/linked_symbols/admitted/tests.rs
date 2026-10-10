use super::*;

fn owners() -> Vec<ModuleIdentity> {
    vec![
        ModuleIdentity::Project {
            domain: "Plain".into(),
        },
        ModuleIdentity::Project {
            domain: "quote\"slash\\😸".into(),
        },
        ModuleIdentity::Project {
            domain: "é".into()
        },
        ModuleIdentity::Project {
            domain: "λ".into()
        },
        ModuleIdentity::Standalone { domain: None },
        ModuleIdentity::Standalone {
            domain: Some("λ".into()),
        },
        ModuleIdentity::Standalone {
            domain: Some("plain".into()),
        },
        ModuleIdentity::Local {
            instance: "a".repeat(64),
            domain: "Zebra".into(),
        },
        ModuleIdentity::Local {
            instance: "b".repeat(64),
            domain: "Alpha".into(),
        },
        ModuleIdentity::Published {
            instance: "a".repeat(64),
            domain: "Library".into(),
        },
        ModuleIdentity::Core {
            catalog_digest: "a".repeat(64),
        },
        ModuleIdentity::Core {
            catalog_digest: "b".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Rava.String".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Rava.É".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "b".repeat(64),
            domain: "Rava.Arguments".into(),
        },
    ]
}
fn keys() -> Vec<SymbolKey> {
    let mut keys = Vec::new();
    for module in owners() {
        for kind in [
            SymbolKind::Function,
            SymbolKind::Record,
            SymbolKind::Variant,
            SymbolKind::Alias,
            SymbolKind::Noun,
            SymbolKind::Members,
            SymbolKind::Rule,
            SymbolKind::Constant,
            SymbolKind::Field,
            SymbolKind::Case,
            SymbolKind::Builtin,
        ] {
            for name in [
                vec!["prefix"],
                vec!["prefix", "tail"],
                vec!["prefixa"],
                vec!["café"],
                vec!["λ", "😸"],
                vec!["quote\"slash\\", "last"],
            ] {
                keys.push(SymbolKey {
                    module: module.clone(),
                    kind,
                    name: name.into_iter().map(str::to_owned).collect(),
                });
            }
        }
    }
    keys
}

// Caller-owned input is counted by physical backing, independently of the
// destination's canonical/conservative copied-string receipt.
fn baseline(keys: &Vec<SymbolKey>) -> usize {
    let mut bytes = size_of::<Vec<SymbolKey>>() + keys.capacity() * size_of::<SymbolKey>();
    for key in keys {
        bytes += key.name.capacity() * size_of::<String>();
        bytes += key.name.iter().map(String::capacity).sum::<usize>();
        bytes += match &key.module {
            ModuleIdentity::Project { domain } => domain.capacity(),
            ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
            ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => bundle_digest.capacity() + domain.capacity(),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                instance.capacity() + domain.capacity()
            }
        };
    }
    bytes + 4096
}
fn same(actual: &LinkedSymbols, expected: &LinkedSymbols, keys: &[SymbolKey]) {
    let mut ordinary = keys.to_vec();
    ordinary.sort();
    assert_eq!(actual.by_module, expected.by_module);
    let mut next = 0;
    for range in &actual.by_module {
        assert_eq!(range.start, next);
        assert!(range.start < range.end);
        let owner = &actual.rows[range.start].key.module;
        assert!(
            actual.rows[range.clone()]
                .iter()
                .all(|row| &row.key.module == owner)
        );
        next = range.end;
    }
    assert_eq!(next, actual.rows.len());
    let actual_keys: Vec<_> = actual.entries().map(|(_, key)| key).collect();
    assert_eq!(actual_keys, ordinary.iter().collect::<Vec<_>>());
    let mut canonical: Vec<_> = keys
        .iter()
        .map(|key| {
            (
                rava_source::canonical::encode(&serde_json::to_value(key).unwrap(), 16_384)
                    .unwrap(),
                key,
            )
        })
        .collect();
    canonical.sort_by(|a, b| a.0.cmp(&b.0));
    for (ordinal, (bytes, key)) in canonical.iter().enumerate() {
        let spelling = format!("$rava_link${ordinal:016}");
        assert_eq!(actual.spelling(key), Some(spelling.as_str()));
        assert_eq!(actual.key(&spelling), Some(*key));
        assert_eq!(actual.canonical(&spelling), Some(bytes.as_slice()));
        assert_eq!(actual.spelling(key), expected.spelling(key));
        assert_eq!(
            actual.spelling_with_work(key, &mut |_| Ok(())).unwrap(),
            expected.spelling(key)
        );
        if key.name.len() == 1 {
            assert_eq!(
                actual
                    .spelling_for_with_work(&key.module, key.kind, &key.name[0], &mut |_| Ok(()))
                    .unwrap(),
                expected.spelling_for(&key.module, key.kind, &key.name[0])
            );
        }
        assert_eq!(actual.display(key), expected.display(key));
    }
}

#[test]
fn ranked_prefixes_preserve_independent_full_json_derived_order_and_ordinals() {
    let mut keys = keys();
    keys.reserve(37);
    keys[0].name.reserve(12);
    keys[0].name[0].reserve(31);
    let retained = baseline(&keys);
    let expected = LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
    let admitted =
        LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |_| Ok(())).unwrap();
    assert_eq!(
        admitted.metadata_bytes()
            - size_of::<AdmittedLinkedSymbols>()
            - admitted.symbols.by_module.capacity() * size_of::<std::ops::Range<usize>>(),
        expected.metadata_bytes()
            - expected.by_module.capacity() * size_of::<std::ops::Range<usize>>()
    );
    assert!(admitted.peak_metadata_bytes() > admitted.metadata_bytes());
    same(&admitted.symbols, &expected, &keys);
    keys.reverse();
    let second =
        LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |_| Ok(())).unwrap();
    same(&second.symbols, &expected, &keys);
    let charge = second.metadata_bytes();
    let symbols = second.into_symbols();
    assert_eq!(
        charge - symbols.metadata_bytes(),
        size_of::<AdmittedLinkedSymbols>()
    );
}

#[test]
fn construction_peak_counts_spare_owner_buffers_final_overlap_and_exact_short_limits() {
    let mut keys = keys();
    keys.truncate(30); // several kinds share the one owner; owner buffers retain spare capacity.
    keys.reserve(81);
    let retained = baseline(&keys);
    let first =
        LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |_| Ok(())).unwrap();
    let peak = first.peak_metadata_bytes();
    let final_bytes = first.metadata_bytes();
    assert!(peak > final_bytes + storage::<Candidate>(keys.len()));
    let maximum = crate::package::external::MAX_METADATA_BYTES;
    drop(first);
    for _ in 0..2 {
        let exact =
            LinkedSymbols::admit_keys_with_work(keys.iter(), maximum - peak, None, |_| Ok(()))
                .unwrap();
        assert_eq!(exact.metadata_bytes(), final_bytes);
        assert_eq!(exact.peak_metadata_bytes(), peak);
        drop(exact);
        let error =
            LinkedSymbols::admit_keys_with_work(keys.iter(), maximum - peak + 1, None, |_| Ok(()))
                .unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
    }
    let input_capacity = keys.capacity();
    assert_eq!(baseline(&keys), retained);
    assert_eq!(keys.capacity(), input_capacity);
}

#[test]
fn admitted_construction_keeps_nonzero_exact_work_and_first_refusal() {
    let keys = keys();
    let retained = baseline(&keys);
    let mut needed = 0usize;
    LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |count| {
        needed += count;
        Ok(())
    })
    .unwrap();
    assert!(needed > 0);
    for maximum in [needed, needed - 1] {
        let mut used = 0usize;
        let result = LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |count| {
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
        });
        assert_eq!(result.is_ok(), maximum == needed);
        assert_eq!(used, needed);
    }
    let expected = crate::package::diagnostics::limit("prepared import work", 9, 10, None);
    let mut calls = 0usize;
    let error = LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |_| {
        calls += 1;
        Err(expected.clone())
    })
    .unwrap_err();
    assert_eq!(calls, 1);
    assert_eq!(error, expected);
    assert_eq!(keys.len(), 990);
}

#[test]
fn escaped_unicode_name_scan_is_admitted_before_computing_its_encoded_allowance() {
    let source = rava_source::SourceStore::default()
        .add(
            "names-λ.rava",
            b"domain App\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..6).unwrap();
    let keys = vec![SymbolKey {
        module: ModuleIdentity::Project {
            domain: "App".into(),
        },
        kind: SymbolKind::Function,
        name: vec!["quoted\"slash\\é😸".repeat(256)],
    }];
    let retained = baseline(&keys);
    let raw = keys[0].name[0].len();
    let before_scan = 1 + 2 + keys[0].name.len() + 4;
    let encoded_name =
        rava_source::canonical::encode(&serde_json::Value::String(keys[0].name[0].clone()), 65_536)
            .unwrap();
    let encoded = (64 + encoded_name.len() - 1) * 12 + "App".len() * 6 + 128;
    let initial_work = 4096usize;
    for shortage in [1, 0] {
        let maximum = initial_work + before_scan + raw - shortage;
        let mut used = initial_work;
        let mut admissions = Vec::new();
        let error = LinkedSymbols::admit_keys_with_work(keys.iter(), retained, Some(at), |count| {
            admissions.push(count);
            used = used.saturating_add(count);
            if used > maximum {
                Err(crate::package::diagnostics::limit(
                    "prepared import work",
                    maximum as u64,
                    used as u64,
                    Some(at),
                ))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        let observed = initial_work + before_scan + raw + if shortage == 0 { encoded } else { 0 };
        assert_eq!(
            error,
            crate::package::diagnostics::limit(
                "prepared import work",
                maximum as u64,
                observed as u64,
                Some(at),
            )
        );
        assert_eq!(used, observed);
        assert_eq!(&admissions[..4], &[1, 2, 5, raw]);
        assert_eq!(admissions.len(), if shortage == 1 { 4 } else { 5 });
        if shortage == 0 {
            assert_eq!(admissions[4], encoded);
        }
        assert_eq!(baseline(&keys), retained);
        assert_eq!(keys[0].name[0], "quoted\"slash\\é😸".repeat(256));
    }
}

#[test]
fn cached_module_records_keep_cloned_and_distinct_complete_owner_keys() {
    let mut original_owners = owners();
    original_owners[9] = ModuleIdentity::Published {
        instance: "a".repeat(64),
        domain: "Zebra".into(),
    };
    original_owners[14] = ModuleIdentity::Standard {
        bundle_digest: "b".repeat(64),
        domain: "Rava.String".into(),
    };
    let keys: Vec<_> = original_owners
        .iter()
        .flat_map(|module| {
            [SymbolKind::Function, SymbolKind::Field, SymbolKind::Case].map(|kind| SymbolKey {
                module: module.clone(),
                kind,
                name: vec!["same\"slash\\λ".into(), "café😸".into()],
            })
        })
        .collect();
    let retained = baseline(&keys);
    let expected = LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), None).unwrap();
    let actual =
        LinkedSymbols::admit_keys_with_work(keys.iter(), retained, None, |_| Ok(())).unwrap();
    same(&actual.symbols, &expected, &keys);

    let mut ledger = Ledger::new(retained, None).unwrap();
    ledger.reserve(WORKSPACE).unwrap();
    let mut cached = Owners::new(keys.len(), &mut ledger).unwrap();
    for (index, group) in keys.chunks_exact(3).enumerate() {
        let first = cached
            .intern(&group[0].module, &mut ledger, &mut |_| Ok(()))
            .unwrap();
        assert_eq!(first, index);
        let canonical = cached.records[first].canonical.as_ptr();
        for clone in &group[1..] {
            assert!(!std::ptr::eq(&group[0].module, &clone.module));
            assert_eq!(clone.module, group[0].module);
            let reused = cached
                .intern(&clone.module, &mut ledger, &mut |_| Ok(()))
                .unwrap();
            assert_eq!(reused, first);
            assert_eq!(cached.records[reused].canonical.as_ptr(), canonical);
        }
        let ordinary = rava_source::canonical::encode(
            &serde_json::to_value(&original_owners[index]).unwrap(),
            16_384,
        )
        .unwrap();
        assert_eq!(cached.records[first].canonical, ordinary);
    }
    assert_eq!(cached.records.len(), original_owners.len());
    // These pairs differ only in a complete origin discriminator or digest;
    // the same authored names retain separate canonical keys and spellings.
    for (left, right) in [(7, 9), (10, 11), (12, 14)] {
        assert_ne!(
            actual.symbols.spelling(&keys[left * 3]),
            actual.symbols.spelling(&keys[right * 3])
        );
    }
    assert_eq!(baseline(&keys), retained);
}

#[test]
fn cached_module_copy_refuses_before_output_allocation_at_the_original_span() {
    let source = rava_source::SourceStore::default()
        .add(
            "owner-λ.rava",
            b"domain App\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..6).unwrap();
    let keys = vec![SymbolKey {
        module: ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: format!("Rava.{}", "quoted\"slash\\é😸".repeat(128)),
        },
        kind: SymbolKind::Function,
        name: vec!["call".into(), "café".into()],
    }];
    keys[0].validate().unwrap();
    let retained = baseline(&keys);
    let original_name = keys[0].name[0].as_ptr();
    let mut ledger = Ledger::new(retained, Some(at)).unwrap();
    ledger.reserve(WORKSPACE).unwrap();
    let mut cached = Owners::new(1, &mut ledger).unwrap();
    let owner = cached
        .intern(&keys[0].module, &mut ledger, &mut |_| Ok(()))
        .unwrap();
    let encoded = &cached.records[owner].canonical;
    let original_owner = encoded.as_ptr();
    let expected =
        rava_source::canonical::encode(&serde_json::to_value(&keys[0]).unwrap(), 65_536).unwrap();
    let module_bytes = encoded.len() - 1;
    let needed = 3 + module_bytes + 8;
    let before = ledger.budget.used();
    for shortage in [0, 1] {
        let maximum = needed - shortage;
        let mut used = 0usize;
        let mut admissions = Vec::new();
        let result = cached_key(
            &keys[0],
            &cached.records[owner],
            &mut ledger,
            &mut |count| {
                admissions.push(count);
                used += count;
                if used > maximum {
                    Err(crate::package::diagnostics::limit(
                        "prepared import work",
                        maximum as u64,
                        used as u64,
                        Some(at),
                    ))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(admissions, [3, module_bytes + 8]);
        assert_eq!(used, needed);
        if shortage == 0 {
            let output = result.unwrap();
            assert_eq!(output, expected);
            let bytes = storage::<u8>(output.capacity());
            assert_eq!(ledger.budget.used(), before + bytes);
            drop(output);
            ledger.release(bytes);
        } else {
            assert_eq!(
                result.unwrap_err(),
                crate::package::diagnostics::limit(
                    "prepared import work",
                    maximum as u64,
                    needed as u64,
                    Some(at),
                )
            );
        }
        assert_eq!(ledger.budget.used(), before);
        assert_eq!(cached.records[owner].canonical.as_ptr(), original_owner);
        assert_eq!(keys[0].name[0].as_ptr(), original_name);
        assert_eq!(baseline(&keys), retained);
    }
}

#[test]
fn cached_module_writer_keeps_invalid_original_owner_refusals() {
    let source = rava_source::SourceStore::default()
        .add(
            "invalid-owner-λ.rava",
            b"domain App\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..6).unwrap();
    for module in [
        ModuleIdentity::Project { domain: "".into() },
        ModuleIdentity::Standalone {
            domain: Some("".into()),
        },
        ModuleIdentity::Core {
            catalog_digest: "G".repeat(64),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(63),
            domain: "Rava.String".into(),
        },
        ModuleIdentity::Standard {
            bundle_digest: "a".repeat(64),
            domain: "Other.String".into(),
        },
        ModuleIdentity::Local {
            instance: "a".repeat(63),
            domain: "App".into(),
        },
        ModuleIdentity::Published {
            instance: "a".repeat(64),
            domain: "App..Invalid".into(),
        },
    ] {
        let keys = vec![SymbolKey {
            module,
            kind: SymbolKind::Function,
            name: vec!["same".into()],
        }];
        let retained = baseline(&keys);
        let original = keys.as_ptr();
        let ordinary =
            LinkedSymbols::new(keys.iter(), &mut LocalMetadataBudget::new(), Some(at)).unwrap_err();
        let actual =
            LinkedSymbols::admit_keys_with_work(keys.iter(), retained, Some(at), |_| Ok(()))
                .unwrap_err();
        assert_eq!(actual, ordinary);
        assert!(actual.labels.iter().any(|label| label.span == at));
        assert_eq!(keys.as_ptr(), original);
        assert_eq!(baseline(&keys), retained);
    }
}

struct IncorrectLength<'a> {
    actual: std::slice::Iter<'a, SymbolKey>,
    declared: usize,
}
impl<'a> Iterator for IncorrectLength<'a> {
    type Item = &'a SymbolKey;
    fn next(&mut self) -> Option<Self::Item> {
        self.actual.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.declared, Some(self.declared))
    }
}
impl ExactSizeIterator for IncorrectLength<'_> {
    fn len(&self) -> usize {
        self.declared
    }
}

#[test]
fn empty_invalid_duplicate_and_declared_length_failures_keep_original_spans() {
    let source = rava_source::SourceStore::default()
        .add(
            "keys-λ.rava",
            b"domain App\r\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..6).unwrap();
    let mut keys = keys();
    keys.truncate(1);
    let duplicate = [&keys[0], &keys[0]];
    let ordinary = LinkedSymbols::new(
        duplicate.into_iter(),
        &mut LocalMetadataBudget::new(),
        Some(at),
    )
    .unwrap_err();
    let actual = LinkedSymbols::admit_keys_with_work(
        duplicate.into_iter(),
        baseline(&keys),
        Some(at),
        |_| Ok(()),
    )
    .unwrap_err();
    assert_eq!(actual, ordinary);
    let mut invalid_key = keys[0].clone();
    invalid_key.name[0].push('\n');
    let ordinary = LinkedSymbols::new(
        std::iter::once(&invalid_key),
        &mut LocalMetadataBudget::new(),
        Some(at),
    )
    .unwrap_err();
    let actual = LinkedSymbols::admit_keys_with_work(
        std::iter::once(&invalid_key),
        baseline(&keys),
        Some(at),
        |_| Ok(()),
    )
    .unwrap_err();
    assert_eq!(actual, ordinary);
    for declared in [0, 2] {
        let error = LinkedSymbols::admit_keys_with_work(
            IncorrectLength {
                actual: keys.iter(),
                declared,
            },
            baseline(&keys),
            Some(at),
            |_| Ok(()),
        )
        .unwrap_err();
        assert!(error.labels.iter().any(|label| label.span == at));
        assert!(error.message.contains("cardinality"));
    }
    let empty = LinkedSymbols::admit_keys_with_work(std::iter::empty(), 4096, Some(at), |_| Ok(()))
        .unwrap();
    assert_eq!(empty.symbols.entry_count(), 0);
    assert!(empty.peak_metadata_bytes() > empty.metadata_bytes());
    assert_eq!(empty.into_symbols().key("absent"), None);
}
