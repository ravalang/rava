use super::*;
use crate::elaboration::checked_rows::headers::ImportedNominal;
use rava_source::{SourceLimit, SourceStore};

fn populated(inspect: impl FnOnce(&Checker<'_>, Span)) {
    let source = SourceStore::default()
        .add(
            "scope-work.rava",
            b"domain App\ntype Local has\n  value of Int\n",
            SourceLimit::default(),
        )
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let calls = crate::standalone_calls(&source, &module);
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.check_all().unwrap();
    let concept = checker.concepts.values().next().unwrap().clone();
    let declaration = checker.declarations.values().next().unwrap().clone();
    let Declaration::Record(record) = &declaration else {
        unreachable!()
    };
    let at = record.name_span;
    // Every inventory is populated independently. These are namespace-only
    // fixtures; layout queries below use original catalog owners.
    for ordinal in 0..12 {
        let name = format!("$scope-local-{ordinal:03}");
        checker.concepts.insert(name.clone(), concept.clone());
        checker
            .declarations
            .insert(name.clone(), declaration.clone());
        checker.standard_intrinsics.declarations.insert(
            name.clone(),
            DeclarationOrigin {
                key: concept.declaration.clone(),
                public: false,
            },
        );
        checker
            .imported_headers
            .nominals
            .push(ImportedNominal::from_checked_monomorphic_for_test(
                concept.clone(),
                name,
                false,
                at,
            ));
    }
    inspect(&checker, at);
}

// Refuse at every callback, including final publication. The consumed prefix
// must be exact, the diagnostic must propagate unchanged, and no callback may
// run after refusal. An exact budget must reproduce the successful trace.
fn every_callback(
    at: Span,
    mut run: impl FnMut(&mut dyn FnMut(usize) -> Result<(), Diagnostic>) -> Result<(), Diagnostic>,
) {
    let mut expected = Vec::new();
    run(&mut |count| {
        assert!(count > 0);
        expected.push(count);
        Ok(())
    })
    .unwrap();
    assert!(!expected.is_empty());
    let total: usize = expected.iter().sum();
    let mut exact = Vec::new();
    let mut used = 0;
    run(&mut |count| {
        exact.push(count);
        used += count;
        assert!(used <= total);
        Ok(())
    })
    .unwrap();
    assert_eq!(exact, expected);
    assert_eq!(used, total);
    let mut prefix = 0;
    for (ordinal, count) in expected.iter().copied().enumerate() {
        prefix += count;
        let maximum = prefix - 1;
        let mut observed = Vec::new();
        let mut used = 0;
        let error = run(&mut |count| {
            observed.push(count);
            used += count;
            if used > maximum {
                Err(type_diagnostics::limit(
                    "catalog scope steps",
                    maximum,
                    used,
                    "R058",
                    at,
                ))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(observed, expected[..=ordinal]);
        assert_eq!(used, prefix);
        let expected_error =
            type_diagnostics::limit("catalog scope steps", maximum, used, "R058", at);
        assert_eq!(format!("{error:?}"), format!("{expected_error:?}"));
        assert_eq!(error.labels[0].span, at);
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
    // Failures neither publish a partial certificate nor poison a fresh retry.
    run(&mut |_| Ok(())).unwrap();
}

#[test]
fn nonempty_constructor_admits_every_callback_before_scope_publication() {
    populated(|checker, at| {
        let view = checked_rows::CheckedRowView::new(checker);
        every_callback(at, |charge| {
            let scope = CatalogScope::prepare(view, charge)?;
            assert!(scope.is_some());
            Ok(())
        });
        for inventory in 0..4 {
            let mut collision = checker.clone();
            match inventory {
                0 => {
                    let concept = collision.concepts.values().next().unwrap().clone();
                    collision.concepts.insert("Index".into(), concept);
                }
                1 => collision.imported_headers.nominals.last_mut().unwrap().name = "Index".into(),
                2 => {
                    let declaration = collision.declarations.values().next().unwrap().clone();
                    collision.declarations.insert("Index".into(), declaration);
                }
                _ => {
                    let origin = collision
                        .standard_intrinsics
                        .declarations
                        .values()
                        .next()
                        .unwrap()
                        .clone();
                    collision
                        .standard_intrinsics
                        .declarations
                        .insert("Index".into(), origin);
                }
            }
            let view = checked_rows::CheckedRowView::new(&collision);
            every_callback(at, |charge| {
                assert!(CatalogScope::prepare(view, charge)?.is_none());
                Ok(())
            });
        }
        let mut failed = checker.clone();
        failed.standard_intrinsics.source_ownership =
            Some(Err(invalid(at, "scope test failed ownership")));
        every_callback(at, |charge| {
            assert!(
                CatalogScope::prepare(checked_rows::CheckedRowView::new(&failed), charge)?
                    .is_none()
            );
            Ok(())
        });
    });
}

#[test]
fn selection_has_three_distinct_results_and_uses_exact_checker_identity() {
    populated(|checker, at| {
        let view = checked_rows::CheckedRowView::new(checker);
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let cloned = checker.clone();
        let foreign = checked_rows::CheckedRowView::new(&cloned);
        let mut work = Vec::new();
        assert!(
            scope
                .select(foreign, "Index", &mut |count| {
                    work.push(count);
                    Ok(())
                })
                .unwrap()
                .is_none()
        );
        assert_eq!(
            work,
            [4],
            "foreign row stops before catalog identity or spelling lookup"
        );
        for name in [
            crate::standard_intrinsics::ARGUMENTS_KERNEL,
            "$Validated:",
            "$Validated:rule",
        ] {
            assert!(scope.select(view, name, &mut |_| Ok(())).unwrap().is_none());
        }
        for name in [
            "",
            "unknown-λ",
            "a-name-longer-than-every-static-catalog-spelling-by-a-wide-margin",
        ] {
            assert!(matches!(
                scope.select(view, name, &mut |_| Ok(())).unwrap(),
                Some(None)
            ));
        }
        // A new wrapper for the same immutable checker is eligible; an equal
        // cloned row is not. The scope is not tied to the wrapper's address.
        let same_row = checked_rows::CheckedRowView::new(checker);
        assert!(matches!(
            scope.select(same_row, "Index", &mut |_| Ok(())).unwrap(),
            Some(Some(catalog::Selection::Fixed(_)))
        ));
        assert!(matches!(
            scope.select(view, "Nat", &mut |_| Ok(())).unwrap(),
            Some(Some(catalog::Selection::Nat))
        ));
        for (view, name) in [
            (view, "Index"),
            (view, "Nat"),
            (view, "TaskIssue"),
            (view, "unknown-λ"),
            (view, ""),
            (view, "$Validated:rule"),
            (view, crate::standard_intrinsics::ARGUMENTS_KERNEL),
            (foreign, "Index"),
        ] {
            every_callback(at, |charge| {
                scope.select(view, name, charge)?;
                Ok(())
            });
        }
    });
}

#[test]
fn scoped_semantic_lookup_propagates_each_refusal_without_ordinary_fallback() {
    populated(|checker, at| {
        let view = checked_rows::CheckedRowView::new(checker);
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        for ty in [
            Ty::named("Index", vec![]),
            Ty::named("Pair", vec![Ty::Int, Ty::String]),
            Ty::named("Nat", vec![]),
            Ty::named("TaskIssue", vec![Ty::Int, Ty::String]),
        ] {
            every_callback(at, |charge| {
                semantic_shape_scoped_with_work(
                    view,
                    ShapeRoot::Type(&ty),
                    Some(&scope),
                    at,
                    charge,
                )?;
                Ok(())
            });
        }
        for ty in [
            Ty::named("Index", vec![Ty::Int]),
            Ty::named("Pair", vec![]),
            Ty::named("unknown-λ", vec![]),
            Ty::named("$Validated:absent", vec![Ty::Int]),
            Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![]),
        ] {
            every_callback(at, |charge| {
                match semantic_shape_scoped_with_work(
                    view,
                    ShapeRoot::Type(&ty),
                    Some(&scope),
                    at,
                    charge,
                ) {
                    Err(error) if error.code == "E_METADATA" => Ok(()),
                    Err(error) => Err(error),
                    Ok(_) => panic!("this malformed or unowned head must refuse"),
                }
            });
        }
    });
}

#[test]
fn tree_inventory_scans_cover_pinned_height_boundaries_and_deleted_roots() {
    populated(|_, at| {
        let identity = catalog::Identity::new(&mut |_| Ok(())).unwrap();
        for count in [0, 1, 10, 11, 12, 70, 71, 72, 430, 431] {
            let entries = (0..count)
                .map(|index| (format!("$scope-{index:04}"), index))
                .collect::<BTreeMap<_, _>>();
            assert!(disjoint_tree(&entries, identity, &mut |_| Ok(())).unwrap());
            // Charge accounting is independent of payload size and a name
            // outside the static length buckets still pays iterator work.
            let long = entries
                .keys()
                .map(|name| (format!("{name}{}", "x".repeat(128)), ()))
                .collect::<BTreeMap<_, _>>();
            assert!(disjoint_tree(&long, identity, &mut |_| Ok(())).unwrap());
            if matches!(count, 0 | 10 | 11 | 71) {
                every_callback(at, |charge| {
                    assert!(disjoint_tree(&entries, identity, charge)?);
                    Ok(())
                });
            }
        }
        let mut deleted = (0..12)
            .map(|index| (format!("$scope-{index:04}"), index))
            .collect::<BTreeMap<_, _>>();
        deleted.remove("$scope-0011");
        assert_eq!(deleted.len(), 11);
        every_callback(at, |charge| {
            assert!(disjoint_tree(&deleted, identity, charge)?);
            Ok(())
        });
        for (count, expected) in [
            (0, 1),
            (10, 1),
            (11, 2),
            (70, 2),
            (71, 3),
            (430, 3),
            (431, 4),
        ] {
            assert_eq!(tree_levels(count, &mut |_| Ok(())).unwrap(), expected);
        }
        assert!(tree_levels(usize::MAX, &mut |_| Ok(())).unwrap() > 1);
    });
}

#[test]
fn fixed_workspace_includes_full_preparation_and_three_way_selection_carriers() {
    assert_eq!(
        preparation_workspace_bytes(),
        size_of::<PreparationWorkspace<'_, '_>>() + catalog::workspace_bytes()
    );
    assert!(catalog::workspace_bytes() > size_of::<catalog::Identity>());
    assert!(
        size_of::<PreparationWorkspace<'_, '_>>()
            >= size_of::<(
                CatalogScope<'_, '_>,
                Option<CatalogScope<'_, '_>>,
                std::collections::btree_map::Keys<'_, String, CheckedConcept>,
                std::collections::btree_map::Keys<'_, String, Declaration>,
                std::collections::btree_map::Keys<'_, String, DeclarationOrigin>,
                std::ops::Range<usize>,
                &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
                [Result<Option<CatalogScope<'_, '_>>, Diagnostic>; 2],
            )>()
    );
    assert!(
        selection_workspace_bytes()
            >= size_of::<(
                &CatalogScope<'_, '_>,
                checked_rows::CheckedRowView<'_, '_>,
                Option<Option<catalog::Selection>>,
                [Result<Option<Option<catalog::Selection>>, Diagnostic>; 2],
            )>()
    );
    assert!(
        super::super::workspace_bytes() >= catalog::workspace_bytes() + selection_workspace_bytes()
    );
    // Certificate storage is exactly the row loan and immutable index identity,
    // not a retained query root, Ty, argument slice or source span.
    assert_eq!(
        size_of::<CatalogScope<'_, '_>>(),
        size_of::<checked_rows::CheckedRowView<'_, '_>>() + size_of::<catalog::Identity>()
    );
}
