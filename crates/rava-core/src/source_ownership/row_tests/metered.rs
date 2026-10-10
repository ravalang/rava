//! Work refusals preserve exact diagnostics, snapshots and construction receipts.
use super::*;

#[derive(Debug)]
enum Failure {
    Verification(VerificationError),
    Work {
        maximum: usize,
        observed: usize,
        at: Span,
    },
}
impl From<VerificationError> for Failure {
    fn from(error: VerificationError) -> Self {
        Self::Verification(error)
    }
}
#[allow(clippy::too_many_arguments)]
fn run(
    sources: Vec<SourceOwnership>,
    equivalents: Vec<EquivalentSource>,
    row: &rava_source::package_identity::ContentSourceRow<'_>,
    imported: &[CheckedSourceModule<'_>],
    maximum: usize,
    used: &mut usize,
    work_maximum: usize,
    at: Span,
) -> Result<AdmittedRowOwnership, Failure> {
    SourceOwnershipTable::new_row_with_metadata_limit_and_work(
        sources,
        equivalents,
        row,
        imported,
        maximum,
        &mut |count| {
            *used = used.saturating_add(count);
            if *used > work_maximum {
                Err(Failure::Work {
                    maximum: work_maximum,
                    observed: *used,
                    at,
                })
            } else {
                Ok(())
            }
        },
    )
}
fn compare(a: &SourceOwnershipTable, b: &SourceOwnershipTable) {
    assert_eq!(a.metadata_bytes(), b.metadata_bytes());
    assert_eq!(a.sources.len(), b.sources.len());
    assert_eq!(a.equivalents.len(), b.equivalents.len());
    assert_eq!(a.snapshots.len(), b.snapshots.len());
    assert_eq!(a.declarations, b.declarations);
    for source in &a.sources {
        let first = a.module(&source.module).unwrap();
        let second = b.module(&source.module).unwrap();
        assert_eq!(first.content_digest(), second.content_digest());
        assert!(std::ptr::eq(first.snapshot(), second.snapshot()));
        assert_eq!(
            a.owner(source.snapshot.file(), source.snapshot.revision()),
            b.owner(source.snapshot.file(), source.snapshot.revision())
        );
        for declaration in &source.declarations {
            let first = a.declaration(&declaration.key).unwrap();
            let second = b.declaration(&declaration.key).unwrap();
            assert_eq!(first.key(), second.key());
            assert_eq!(first.kind(), second.kind());
            assert_eq!(first.declaration_span(), second.declaration_span());
            assert!(std::ptr::eq(first.snapshot(), second.snapshot()));
        }
    }
    for equivalent in &a.equivalents {
        for key in a
            .sources
            .iter()
            .filter(|s| s.module == equivalent.module)
            .flat_map(|s| &s.declarations)
            .map(|d| &d.key)
        {
            let first = a
                .declaration_at(
                    key,
                    equivalent.snapshot.file(),
                    equivalent.snapshot.revision(),
                )
                .unwrap();
            let second = b
                .declaration_at(
                    key,
                    equivalent.snapshot.file(),
                    equivalent.snapshot.revision(),
                )
                .unwrap();
            assert!(std::ptr::eq(first.snapshot(), second.snapshot()));
            assert_eq!(first.declaration_span(), second.declaration_span());
        }
    }
}
fn rehashed(table: &SourceOwnershipTable) -> SourceOwnershipTable {
    let sources = table.sources.clone();
    let equivalents = table.equivalents.clone();
    let metadata = preflight(
        &sources,
        &equivalents,
        (sources.capacity(), equivalents.capacity()),
        MAX_SEMANTIC_FACTS,
        MAX,
        true,
    )
    .unwrap();
    // The unchanged raw builder receives no checked suffix and hashes every
    // retained snapshot independently of row composition's inherited proof.
    SourceOwnershipTable::build_with_peak(sources, equivalents, metadata, Some(MAX))
        .unwrap()
        .0
}

#[test]
fn imported_copy_admits_complete_text_before_owning_a_long_utf8_name() {
    let name = format!("día{}", "á".repeat(160));
    let text = format!("domain Library\r\ndef {name}() ret Int =\r\n  return 1\r\n");
    let mut store = SourceStore::default();
    let snapshot = store
        .add(
            "original-library.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let module = ModuleIdentity::Local {
        instance: "2".repeat(64),
        domain: "Library".into(),
    };
    let start = text.find(&name).unwrap();
    let at = snapshot.span(start..start + name.len()).unwrap();
    let source = SourceOwnership {
        snapshot,
        content_digest: hash(text.as_bytes()).to_string(),
        module: module.clone(),
        declarations: vec![SourceDeclaration {
            key: SymbolKey {
                module: module.clone(),
                kind: SymbolKind::Function,
                name: vec![name.clone()],
            },
            kind: SymbolKind::Function,
            declaration_span: at,
        }],
    };
    // The independent raw table validates every original identity/span and
    // hashes its physical snapshot before providing the checked view.
    let sources = vec![source];
    let metadata = preflight(
        &sources,
        &[],
        (sources.capacity(), 0),
        MAX_SEMANTIC_FACTS,
        MAX,
        true,
    )
    .unwrap();
    let table = SourceOwnershipTable::build_with_peak(sources, vec![], metadata, Some(MAX))
        .unwrap()
        .0;
    let checked = table.module(&module).unwrap();
    let original = checked.source;
    let snapshot_pointer = Arc::as_ptr(&original.snapshot);
    let name_pointer = original.declarations[0].key.name[0].as_ptr();
    let mut ledger = row::Ledger {
        used: 0,
        peak: 0,
        maximum: MAX,
    };
    let mut used = 0usize;
    let mut before_name = None;
    let copied = ledger
        .source(
            original,
            &mut index_work::Work::<Failure> {
                callback: Some(&mut |count| {
                    if count == name.len() {
                        assert!(before_name.replace(used).is_none());
                    }
                    used += count;
                    Ok(())
                }),
            },
        )
        .unwrap();
    let retained = ledger.used;
    let complete_work = used;
    let copied_name = &copied.declarations[0].key.name[0];
    assert_eq!(copied_name, &name);
    assert_ne!(copied_name.as_ptr(), name_pointer);
    assert_eq!(Arc::as_ptr(&copied.snapshot), snapshot_pointer);
    assert_eq!(copied.declarations[0].declaration_span, at);
    let owned_text_bytes = copied.content_digest.len()
        + module_storage(&copied.module)
        + module_storage(&copied.declarations[0].key.module)
        + copied_name.len();
    assert!(complete_work >= owned_text_bytes);
    let before_name = before_name.unwrap();
    let short_copy = before_name + name.len() - 1;
    for maximum in [0, short_copy, complete_work - 1, complete_work] {
        let mut ledger = row::Ledger {
            used: 0,
            peak: 0,
            maximum: MAX,
        };
        let mut used = 0usize;
        let result = ledger.source(
            original,
            &mut index_work::Work {
                callback: Some(&mut |count| {
                    used += count;
                    if used > maximum {
                        Err(Failure::Work {
                            maximum,
                            observed: used,
                            at,
                        })
                    } else {
                        Ok(())
                    }
                }),
            },
        );
        if maximum == complete_work {
            assert_eq!(
                result.unwrap().declarations[0].key,
                copied.declarations[0].key
            );
            assert_eq!(ledger.used, retained);
        } else {
            match result.unwrap_err() {
                Failure::Work {
                    maximum: actual,
                    observed,
                    at: original_at,
                } => {
                    assert_eq!(actual, maximum);
                    assert_eq!(original_at, at);
                    assert_eq!(observed, used);
                    assert!(observed > maximum);
                }
                other => panic!("{other:?}"),
            }
            if maximum == 0 {
                assert_eq!(ledger.used, 0);
            } else if maximum == short_copy {
                // The denied packet precedes the new String reservation. All
                // earlier private destinations are accounted; this one is not.
                assert_eq!(ledger.used + copied_name.capacity(), retained);
            }
        }
        assert_eq!(Arc::as_ptr(&original.snapshot), snapshot_pointer);
        assert_eq!(original.declarations[0].key.name[0].as_ptr(), name_pointer);
        assert_eq!(original.declarations[0].declaration_span, at);
    }
}

#[test]
fn metered_fixed_and_alternative_rows_match_every_retained_owner_query() {
    for alternatives in [false, true] {
        let mut f = fixture(alternatives, false);
        for second in [false, true] {
            if second && !alternatives {
                continue;
            }
            let local = if second { &f.second } else { &f.local };
            let row = f
                .graph
                .source_row(
                    &f.root,
                    alternatives.then_some(if second { "second" } else { "first" }),
                    MAX,
                )
                .unwrap();
            let copied = f
                .store
                .add(
                    "equivalent.rava",
                    local[0].snapshot.text().as_bytes(),
                    SourceLimit::default(),
                )
                .unwrap();
            let equivalent = EquivalentSource {
                snapshot: copied,
                module: local[0].module.clone(),
                representative: SnapshotRef {
                    file: local[0].snapshot.file(),
                    revision: local[0].snapshot.revision(),
                    content_digest: local[0].content_digest.clone(),
                },
            };
            let views = imported(&f);
            let plain = SourceOwnershipTable::new_row_with_metadata_limit(
                local.clone(),
                vec![equivalent.clone()],
                &row,
                &views,
                MAX,
            )
            .unwrap();
            let at = local[0].snapshot.span(0..0).unwrap();
            let mut used = 117usize;
            let metered = run(
                local.clone(),
                vec![equivalent],
                &row,
                &views,
                MAX,
                &mut used,
                usize::MAX,
                at,
            )
            .unwrap();
            compare(plain.table(), metered.table());
            compare(&rehashed(metered.table()), metered.table());
            assert!(used > 117);
            assert!(metered.peak_metadata_bytes() > plain.peak_metadata_bytes());
            assert_eq!(metered.metadata_bytes(), plain.metadata_bytes());
        }
    }
}
#[test]
fn metered_shipped_standard_headers_preserve_bundle_bytes_and_declarations() {
    let mut f = fixture(false, true);
    let payload = rava_stdlib::PAYLOAD_FILES
        .iter()
        .find(|v| v.path == "Rava/String.rava")
        .unwrap();
    let snapshot = f
        .store
        .add("String.rava", payload.bytes, SourceLimit::default())
        .unwrap();
    let module = ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.String".into(),
    };
    let mut offset = 0usize;
    let mut declarations = vec![];
    for line in snapshot.text().split_inclusive('\n') {
        if let Some(signature) = line.strip_prefix("public def ") {
            let name = signature.split('(').next().unwrap();
            let start = offset + "public def ".len();
            declarations.push(SourceDeclaration {
                key: SymbolKey {
                    module: module.clone(),
                    kind: SymbolKind::Function,
                    name: vec![name.into()],
                },
                kind: SymbolKind::Function,
                declaration_span: snapshot.span(start..start + name.len()).unwrap(),
            });
        }
        offset += line.len();
    }
    assert_eq!(declarations.len(), 45);
    let standard = SourceOwnershipTable::new(vec![SourceOwnership {
        snapshot,
        content_digest: hash(payload.bytes).to_string(),
        module: module.clone(),
        declarations,
    }])
    .unwrap();
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let mut views = imported(&f);
    views.push(standard.module(&module).unwrap());
    let plain = SourceOwnershipTable::new_row_with_metadata_limit(
        f.local.clone(),
        vec![],
        &row,
        &views,
        MAX,
    )
    .unwrap();
    let at = f.local[0].snapshot.span(0..0).unwrap();
    let mut used = 0;
    let metered = run(
        f.local.clone(),
        vec![],
        &row,
        &views,
        MAX,
        &mut used,
        usize::MAX,
        at,
    )
    .unwrap();
    compare(plain.table(), metered.table());
    compare(&rehashed(metered.table()), metered.table());
    assert!(used > 0);
    for declaration in &standard.sources[0].declarations {
        let owned = metered.table().declaration(&declaration.key).unwrap();
        assert!(std::ptr::eq(
            owned.snapshot(),
            standard.sources[0].snapshot.as_ref()
        ));
    }
    let complete_work = used;
    let peak = metered.peak_metadata_bytes();
    for maximum in [complete_work, complete_work - 1] {
        let mut used = 0;
        let result = run(
            f.local.clone(),
            vec![],
            &row,
            &views,
            MAX,
            &mut used,
            maximum,
            at,
        );
        if maximum == complete_work {
            compare(result.unwrap().table(), metered.table());
        } else {
            match result.unwrap_err() {
                Failure::Work { at: original, .. } => {
                    assert_eq!(original, at);
                    assert!(used > maximum);
                }
                other => panic!("{other:?}"),
            }
        }
    }
    for maximum in [peak, peak - 1] {
        let mut used = 0;
        let result = run(
            f.local.clone(),
            vec![],
            &row,
            &views,
            maximum,
            &mut used,
            usize::MAX,
            at,
        );
        if maximum == peak {
            compare(result.unwrap().table(), metered.table());
        } else {
            match result.unwrap_err() {
                Failure::Verification(error) => assert_eq!(
                    error.1.budget,
                    Some(("source ownership metadata bytes".into(), maximum, peak))
                ),
                other => panic!("{other:?}"),
            }
        }
    }
}

#[test]
fn checked_digest_requires_its_exact_snapshot_and_full_digest_on_the_shared_cursor() {
    let mut f = fixture(false, false);
    let owner = f.child_first.sources[0].module.clone();
    let checked = f.child_first.module(&owner).unwrap();
    let original = checked.source.clone();
    let pointer = Arc::as_ptr(&original.snapshot);
    let mut changed_digest = original.clone();
    changed_digest.content_digest = "0".repeat(64);
    let mut foreign = original.clone();
    foreign.snapshot = f
        .store
        .add(
            "equal-byte-foreign.rava",
            original.snapshot.text().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    assert_eq!(foreign.snapshot.text(), original.snapshot.text());
    assert!(!std::ptr::eq(foreign.snapshot.as_ref(), checked.snapshot()));
    for (source, expected) in [
        (&original, true),
        (&changed_digest, false),
        (&foreign, false),
    ] {
        let mut measured = 0usize;
        let result = {
            let mut charge = |count| {
                measured += count;
                Ok::<(), usize>(())
            };
            checked_digest(
                source,
                checked,
                &mut index_work::Work {
                    callback: Some(&mut charge),
                },
            )
            .unwrap()
        };
        assert_eq!(result, expected);
        assert!(measured >= 6);
        for maximum in [measured, measured - 1] {
            let mut used = 937usize;
            let result = {
                let mut charge = |count| {
                    used += count;
                    if used > 937 + maximum {
                        Err(used)
                    } else {
                        Ok(())
                    }
                };
                checked_digest(
                    source,
                    checked,
                    &mut index_work::Work {
                        callback: Some(&mut charge),
                    },
                )
            };
            if maximum == measured {
                assert_eq!(result.unwrap(), expected);
                assert_eq!(used, 937 + measured);
            } else {
                assert_eq!(result.unwrap_err(), used);
                assert!(used > 937 + maximum);
            }
        }
        if !expected {
            // Exercise the actual builder refusal after valid raw preflight.
            // Equal foreign bytes keep valid ranges under their own wrapper.
            let mut candidate = source.clone();
            for declaration in &mut candidate.declarations {
                declaration.declaration_span = candidate
                    .snapshot
                    .span(declaration.declaration_span.range())
                    .unwrap();
            }
            let at = source_anchor(&candidate);
            let sources = vec![candidate];
            let metadata = preflight(
                &sources,
                &[],
                (sources.capacity(), 0),
                MAX_SEMANTIC_FACTS,
                MAX,
                true,
            )
            .unwrap();
            let error = SourceOwnershipTable::build_with_peak_and_work(
                sources,
                vec![],
                metadata,
                Some(MAX),
                0,
                &[checked],
                &mut index_work::Work::<VerificationError> { callback: None },
            )
            .unwrap_err();
            assert_eq!(error.1.check, V::SourceContentDigestMismatch);
            assert_eq!(error.1.span, Some(at));
        }
    }
    assert_eq!(Arc::as_ptr(&original.snapshot), pointer);
    assert!(std::ptr::eq(original.snapshot.as_ref(), checked.snapshot()));
    assert!(digest_matches(
        original.snapshot.text().as_bytes(),
        checked.content_digest()
    ));
}

#[test]
fn raw_and_local_sources_still_hash_the_original_bytes_before_admission() {
    let mut f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let mut local = f.local.clone();
    let mut changed = local[0].snapshot.text().as_bytes().to_vec();
    changed[0] = b'x';
    local[0].snapshot = f
        .store
        .add("changed-local.rava", &changed, SourceLimit::default())
        .unwrap();
    let snapshot = local[0].snapshot.clone();
    for declaration in &mut local[0].declarations {
        declaration.declaration_span = snapshot.span(declaration.declaration_span.range()).unwrap();
    }
    assert_eq!(local[0].content_digest, f.local[0].content_digest);
    let at = snapshot.span(0..0).unwrap();
    let mut used = 0usize;
    match run(
        local.clone(),
        vec![],
        &row,
        &[],
        MAX,
        &mut used,
        usize::MAX,
        at,
    )
    .unwrap_err()
    {
        Failure::Verification(error) => {
            assert_eq!(error.1.check, V::InvalidResolvedSourceMapping);
            assert_eq!(error.1.span, Some(at));
        }
        other => panic!("{other:?}"),
    }
    let mut raw = local.remove(0);
    raw.module = ModuleIdentity::Standalone {
        domain: Some("Application".into()),
    };
    for declaration in &mut raw.declarations {
        declaration.key.module = raw.module.clone();
    }
    let error = SourceOwnershipTable::new(vec![raw]).unwrap_err();
    assert_eq!(error.1.check, V::SourceContentDigestMismatch);
    assert_eq!(error.1.span, Some(at));
    assert_eq!(f.local[0].snapshot.text().as_bytes()[0], b'd');
}
#[test]
fn exact_and_short_shared_work_keep_the_original_error_and_prior_source_owners() {
    let f = fixture(false, false);
    let views = imported(&f);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let at = f.local[0].declarations[1].declaration_span;
    let mut measured = 937;
    run(
        f.local.clone(),
        vec![],
        &row,
        &views,
        MAX,
        &mut measured,
        usize::MAX,
        at,
    )
    .unwrap();
    for maximum in [measured, measured - 1] {
        let mut used = 937;
        let result = run(
            f.local.clone(),
            vec![],
            &row,
            &views,
            MAX,
            &mut used,
            maximum,
            at,
        );
        if maximum == measured {
            assert!(result.is_ok());
            assert_eq!(used, measured);
        } else {
            match result.unwrap_err() {
                Failure::Work {
                    maximum: got,
                    observed,
                    at: original,
                } => {
                    assert_eq!(got, maximum);
                    assert_eq!(original, at);
                    assert_eq!(observed, used);
                    assert!(used > maximum);
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(
            f.child_first
                .module(&f.child_first.sources[0].module)
                .is_some()
        );
        assert_eq!(f.local[0].snapshot.slice(at).unwrap(), "value of Int");
    }
}
#[test]
fn metered_metadata_peak_and_actual_spare_indexes_have_exact_byte_boundaries() {
    struct Spare(usize);
    impl Drop for Spare {
        fn drop(&mut self) {
            TEST_INDEX_SPARE.with(|value| value.set(self.0));
        }
    }
    let f = fixture(false, false);
    let views = imported(&f);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    let at = f.local[0].snapshot.span(0..0).unwrap();
    for spare in [0, 19] {
        for indexes in [0, 7] {
            let _guard = Spare(TEST_INDEX_SPARE.with(|value| value.replace(indexes)));
            let mut used = 0;
            let first = run(
                local_copy(&f.local, spare),
                vec![],
                &row,
                &views,
                MAX,
                &mut used,
                usize::MAX,
                at,
            )
            .unwrap();
            let peak = first.peak_metadata_bytes();
            let retained = first.metadata_bytes();
            assert!(peak > retained);
            assert_eq!(
                first.table.snapshots.capacity(),
                first.table.snapshots.len() + indexes
            );
            assert_eq!(
                first.table.declarations.capacity(),
                first.table.declarations.len() + indexes
            );
            drop(first);
            let mut used = 0;
            let exact = run(
                local_copy(&f.local, spare),
                vec![],
                &row,
                &views,
                peak,
                &mut used,
                usize::MAX,
                at,
            )
            .unwrap();
            assert_eq!(exact.peak_metadata_bytes(), peak);
            assert_eq!(exact.metadata_bytes(), retained);
            drop(exact);
            let mut used = 0;
            match run(
                local_copy(&f.local, spare),
                vec![],
                &row,
                &views,
                peak - 1,
                &mut used,
                usize::MAX,
                at,
            )
            .unwrap_err()
            {
                Failure::Verification(error) => assert_eq!(
                    error.1.budget,
                    Some(("source ownership metadata bytes".into(), peak - 1, peak))
                ),
                other => panic!("{other:?}"),
            }
        }
    }
}
#[test]
fn duplicate_and_invalid_declarations_keep_their_verification_kind_and_original_span() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    for duplicate in [false, true] {
        let mut local = f.local.clone();
        if duplicate {
            let repeated = local[0].declarations[1].clone();
            local[0].declarations.push(repeated);
        } else {
            local[0].declarations[1].declaration_span = local[0].snapshot.span(0..0).unwrap();
        }
        let plain = SourceOwnershipTable::new_row_with_metadata_limit(
            local.clone(),
            vec![],
            &row,
            &[],
            MAX,
        )
        .unwrap_err();
        let mut used = 0;
        let at = f.local[0].declarations[1].declaration_span;
        match run(local, vec![], &row, &[], MAX, &mut used, usize::MAX, at).unwrap_err() {
            Failure::Verification(error) => {
                assert_eq!(error.1.check, plain.1.check);
                assert_eq!(error.1, plain.1);
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn distinct_span_duplicates_select_the_first_repeated_original_ordinal_in_both_sorters() {
    let f = fixture(false, false);
    let row = f.graph.source_row(&f.root, None, MAX).unwrap();
    for extras in [0, 31] {
        let mut local = f.local.clone();
        let first = local[0].declarations[1].clone();
        let mut second = first.clone();
        second.declaration_span = local[0].declarations[4].declaration_span;
        let mut third = first.clone();
        third.declaration_span = local[0].declarations[0].declaration_span;
        assert_ne!(first.declaration_span, second.declaration_span);
        assert_ne!(second.declaration_span, third.declaration_span);
        let expected = second.declaration_span;
        local[0].declarations = vec![first.clone(), second, third];
        for index in 0..extras {
            let mut extra = first.clone();
            extra.key.name[1] = format!("extra {index}");
            local[0].declarations.push(extra);
        }
        let plain = SourceOwnershipTable::new_row_with_metadata_limit(
            local.clone(),
            vec![],
            &row,
            &[],
            MAX,
        )
        .unwrap_err();
        assert_eq!(plain.1.check, V::DuplicateSourceDeclaration);
        assert_eq!(plain.1.span, Some(expected));
        let mut used = 0;
        match run(
            local,
            vec![],
            &row,
            &[],
            MAX,
            &mut used,
            usize::MAX,
            expected,
        )
        .unwrap_err()
        {
            Failure::Verification(error) => assert_eq!(error.1, plain.1),
            other => panic!("{other:?}"),
        }
    }
}
