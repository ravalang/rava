//! The namespace certificate lives only inside one fully admitted type query.
use super::*;

fn retained_bytes(entries: &Vec<RetainedEmpty<'_, '_>>) -> usize {
    size_of_val(entries) + entries.capacity() * size_of::<RetainedEmpty<'_, '_>>()
}

#[test]
fn namespace_scope_is_lazy_query_local_and_not_carried_by_retained_empty_hits() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Index", vec![]);
        let empty_variant = Ty::named("InitializationIssue", vec![]);
        let mut entries = Vec::with_capacity(16);
        for warm in [false, true] {
            let result = Cursor::default()
                .session()
                .build_value(
                    baseline(retained, &incoming, &ty)
                        + size_of_val(&empty_variant)
                        + ty_backing(&empty_variant)
                        + retained_bytes(&entries)
                        + workspace_bytes(),
                    at(source),
                    |builder| {
                        let caller = caller_authority(function, &incoming, at(source), builder)?;
                        let mut proofs = EmptyProofs::with_retained(view, &mut entries, builder)?;
                        assert!(!proofs.catalog_attempted && proofs.catalog_scope.is_none());
                        let scalar = visit(&caller, &Ty::Int, None, 0, 0, &mut proofs, builder)?;
                        builder.discard_value(scalar)?;
                        assert!(!proofs.catalog_attempted && proofs.catalog_scope.is_none());
                        // This variant has no payload recipe, so no speculative scan.
                        let value =
                            visit(&caller, &empty_variant, None, 0, 0, &mut proofs, builder)?;
                        builder.discard_value(value)?;
                        assert!(!proofs.catalog_attempted && proofs.catalog_scope.is_none());
                        let value = visit(&caller, &ty, None, 0, 0, &mut proofs, builder)?;
                        assert_eq!(proofs.catalog_attempted, !warm);
                        assert_eq!(proofs.catalog_scope.is_some(), !warm);
                        proofs.release(builder)?;
                        builder.complete_value(value)
                    },
                )
                .unwrap();
            assert!(result.value().empty());
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn publication<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
    retained: usize,
    at: Span,
    cursor: &mut Cursor,
    published: &mut bool,
) -> Diagnostic {
    cursor
        .session()
        .build_value(
            baseline(retained, incoming, ty) + retained_bytes(entries) + workspace_bytes(),
            at,
            |builder| {
                let _caller = caller_authority(function, incoming, at, builder)?;
                let mut proofs = EmptyProofs::with_retained(function.view, entries, builder)?;
                // Establish the same parent head and logical recipe node guard
                // that precede the production lazy-preparation seam.
                builder.with_shared_work(|charge| {
                    semantic_shape_with_work(function.view, ty, at, charge)
                })?;
                materialized_depth(0, &mut proofs, builder)?;
                proofs.prepare_catalog_scope(function.view, builder)?;
                assert!(proofs.catalog_attempted && proofs.catalog_scope.is_some());
                *published = true;
                Err(builder.reference("The complete namespace publication boundary was observed."))
            },
        )
        .err()
        .unwrap()
}

#[test]
fn namespace_preparation_refuses_every_short_work_boundary_without_touching_prior_proofs() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Index", vec![]);
        let seed = RetainedEmpty {
            view,
            head: CanonicalHead::Catalog("Seed").retained().unwrap(),
            profile: EmptyProfile {
                type_levels: 1,
                value_levels: 1,
                nodes: 2,
            },
        };
        let fresh = || {
            let mut entries = Vec::with_capacity(16);
            entries.push(seed);
            entries
        };
        let mut cursor = Cursor::default();
        let mut published = false;
        let error = publication(
            function,
            &incoming,
            &ty,
            &mut fresh(),
            retained,
            at(source),
            &mut cursor,
            &mut published,
        );
        assert_eq!(error.code, "E_METADATA");
        assert!(published);
        let work = cursor.work;
        for short in 0..=work {
            let mut entries = fresh();
            let pointer = entries.as_ptr();
            let before = entries[0].key();
            let mut cursor = Cursor {
                work: TASK_MAX_WORK - work + short,
                peak: 0,
            };
            let mut published = false;
            let error = publication(
                function,
                &incoming,
                &ty,
                &mut entries,
                retained,
                at(source),
                &mut cursor,
                &mut published,
            );
            if short == 0 {
                assert_eq!(error.code, "E_METADATA");
                assert!(published);
                assert_eq!(cursor.work, TASK_MAX_WORK);
            } else {
                validate(&error, source, "E_LIMIT", at(source));
                assert!(!published);
                assert!(cursor.work > TASK_MAX_WORK);
            }
            assert!(cursor.peak >= retained);
            assert_eq!(entries.as_ptr(), pointer);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].key(), before);
            assert_eq!(
                (
                    entries[0].profile.type_levels,
                    entries[0].profile.value_levels,
                    entries[0].profile.nodes
                ),
                (1, 1, 2)
            );
        }
    });
}

#[test]
fn unavailable_namespace_scope_is_attempted_once_and_preserves_retained_proofs() {
    local(RECORDS, |original, source, retained| {
        let mut checker = original.checker().clone();
        // Rename one receiving declaration rather than growing an unadmitted
        // inventory. The other original owners and complete layouts stay live.
        let name = nominal(original, "ParentOnly");
        let declaration = checker.declarations.remove(name).unwrap();
        checker.declarations.insert("Index".into(), declaration);
        let view = CheckedRowView::new(&checker);
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Pair", vec![Ty::Int, Ty::Int]);
        let seed = RetainedEmpty {
            view: original,
            head: CanonicalHead::Catalog("Seed").retained().unwrap(),
            profile: EmptyProfile {
                type_levels: 1,
                value_levels: 1,
                nodes: 2,
            },
        };
        let mut work = [0; 2];
        for attempts in 1..=2 {
            let mut entries = Vec::with_capacity(16);
            entries.push(seed);
            let pointer = entries.as_ptr();
            let key = entries[0].key();
            // Admit both the original fixture and its live cloned row, plus
            // the cache capacity, root actuals and complete query workspace.
            // Renaming to the shorter Index key adds no owned payload bytes.
            let fixture = retained * 2 + size_of_val(&checker) + size_of_val(&work);
            let result = Cursor::default()
                .session()
                .build_value(
                    baseline(fixture, &incoming, &ty)
                        + retained_bytes(&entries)
                        + workspace_bytes(),
                    at(source),
                    |builder| {
                        let _caller = caller_authority(function, &incoming, at(source), builder)?;
                        let mut proofs = EmptyProofs::with_retained(view, &mut entries, builder)?;
                        builder.with_shared_work(|charge| {
                            semantic_shape_with_work(view, &ty, at(source), charge)
                        })?;
                        materialized_depth(0, &mut proofs, builder)?;
                        assert!(!proofs.catalog_attempted && proofs.catalog_scope.is_none());
                        for _ in 0..attempts {
                            proofs.prepare_catalog_scope(view, builder)?;
                            assert!(proofs.catalog_attempted);
                            assert!(proofs.catalog_scope.is_none());
                            let retained = proofs.retained.as_ref().unwrap();
                            assert_eq!(retained.entries.as_ptr(), pointer);
                            assert_eq!(retained.entries.len(), 1);
                            assert_eq!(retained.entries[0].key(), key);
                            assert_eq!(
                                (
                                    retained.entries[0].profile.type_levels,
                                    retained.entries[0].profile.value_levels,
                                    retained.entries[0].profile.nodes,
                                ),
                                (1, 1, 2),
                            );
                        }
                        proofs.release(builder)?;
                        let value = builder.empty(0)?;
                        builder.complete_value(value)
                    },
                )
                .unwrap();
            assert!(result.value().empty());
            work[attempts - 1] = result.work();
            assert_eq!(entries.as_ptr(), pointer);
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].key(), key);
        }
        assert!(work[0] > 2);
        assert_eq!(
            work[1],
            // Explicit dispatch2 plus the original ValueBuilder checked-call2.
            work[0] + 4,
            "an unavailable scope must never rescan its inventories"
        );
    });
}
