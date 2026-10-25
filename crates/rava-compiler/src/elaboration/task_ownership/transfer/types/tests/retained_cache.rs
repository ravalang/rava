//! Retained proofs cross independently admitted queries through exact identities.
use super::*;
mod bookkeeping;

fn cache_bytes(entries: &Vec<RetainedEmpty<'_, '_>>) -> usize {
    size_of_val(entries) + entries.capacity() * size_of::<RetainedEmpty<'_, '_>>()
}

fn head(view: CheckedRowView<'_, '_>, ty: &Ty, at: Span) -> CanonicalHead {
    let shape = semantic_shape_with_work(view, ty, at, &mut |_| Ok(())).unwrap();
    if let Some(key) = shape.declaration() {
        CanonicalHead::Checked(std::ptr::from_ref(key).addr())
    } else {
        shape
            .catalog_name()
            .map_or(CanonicalHead::Unavailable, CanonicalHead::Catalog)
    }
}

fn profile(entry: RetainedEmpty<'_, '_>) -> (RetainedKey, [usize; 3]) {
    (
        entry.key(),
        [
            entry.profile.type_levels,
            entry.profile.value_levels,
            entry.profile.nodes,
        ],
    )
}

fn query<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
) -> (AdmittedTask<Value<'a, 'm>>, usize) {
    let mut hits = 0;
    let result = Cursor::default()
        .session()
        .build_value(
            baseline(retained, incoming, ty) + cache_bytes(entries) + workspace_bytes(),
            at,
            |builder| {
                let caller = caller_authority(function, incoming, at, builder)?;
                let mut proofs = EmptyProofs::with_retained(function.view, entries, builder)?;
                let value = visit(&caller, ty, None, 0, 0, &mut proofs, builder)?;
                hits = proofs.hits;
                proofs.release(builder)?;
                builder.complete_value(value)
            },
        )
        .unwrap_or_else(|error| panic!("retained query {ty:?}: {error:#?}"));
    (result, hits)
}

#[test]
fn retained_empty_cache_reuses_a_complete_closed_query_and_reduces_total_charged_work() {
    local(EMPTY_COMPONENTS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named(nominal(view, "A"), vec![]);
        let mut entries = Vec::with_capacity(16);
        let (cold, hits) = query(function, &incoming, &ty, retained, at(source), &mut entries);
        assert!(cold.value().empty());
        assert_eq!(hits, 0);
        assert_eq!(entries.len(), 1);
        let original = profile(entries[0]);
        let pointer = entries.as_ptr();
        let cold_work = cold.work();
        drop(cold);

        // An independently owned type occurrence keeps the same qualified head.
        let warm_ty = ty.clone();
        let (warm, hits) = query(
            function,
            &incoming,
            &warm_ty,
            retained + size_of_val(&ty) + ty_backing(&ty),
            at(source),
            &mut entries,
        );
        assert!(warm.value().empty());
        assert_eq!(hits, 1);
        assert!(warm.work() < cold_work, "{} >= {cold_work}", warm.work());
        assert_eq!(entries.len(), 1);
        assert_eq!(profile(entries[0]), original);
        assert_eq!(entries.as_ptr(), pointer);
    });
}

#[test]
fn retained_empty_cache_isolates_identical_nominal_names_in_distinct_checked_rows() {
    local(RECORDS, |original, source, retained| {
        let name = nominal(original, "ParentOnly");
        let mut checker = original.checker().clone();
        let crate::elaboration::concepts::CheckedMembers::Record(fields) =
            &mut checker.concepts.get_mut(name).unwrap().members
        else {
            unreachable!()
        };
        fields[0].ty = Ty::Int;
        let safe = CheckedRowView::new(&checker);
        let ty = Ty::named(name, vec![]);
        let mut entries = Vec::with_capacity(16);
        let safe_function = function(safe, "mono");
        let incoming = empty_facts(safe_function);
        let (empty, hits) = query(
            safe_function,
            &incoming,
            &ty,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(empty.value().empty());
        assert_eq!(hits, 0);
        drop(empty);
        let original_entry = profile(entries[0]);

        let original_function = function(original, "mono");
        let (local, hits) = query(
            original_function,
            &incoming,
            &ty,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(local.value().fields["hidden"].local);
        assert_eq!(hits, 0);
        assert_eq!(entries.len(), 1);
        assert_eq!(profile(entries[0]), original_entry);
        drop(local);

        let (warm, hits) = query(
            safe_function,
            &incoming,
            &ty,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(warm.value().empty());
        assert_eq!(hits, 1);
    });
}

#[test]
fn retained_empty_cache_keeps_imported_nominal_heads_and_names_distinct() {
    use checked_rows::headers::ImportedNominal;
    let text = "domain App\ntype Safe has\n  item of Int\ntype Owned has\n  item of Cell of (Int)\npublic def mono() ret Int =\n  return 42\n";
    local(text, |view, source, retained| {
        let mut checker = view.checker().clone();
        let names = [nominal(view, "Safe"), nominal(view, "Owned")];
        for name in names {
            let concept = checker.concepts.remove(name).unwrap();
            let Declaration::Record(declaration) = checker.declarations.remove(name).unwrap()
            else {
                unreachable!()
            };
            checker.imported_headers.nominals.push(
                ImportedNominal::from_checked_monomorphic_for_test(
                    concept,
                    name.to_owned(),
                    false,
                    declaration.name_span,
                ),
            );
        }
        checker
            .imported_headers
            .nominals
            .sort_by(|a, b| a.name.cmp(&b.name));
        let imported = CheckedRowView::new(&checker);
        let function = function(imported, "mono");
        let incoming = empty_facts(function);
        let mut entries = Vec::with_capacity(16);
        let safe = Ty::named(names[0], vec![]);
        let owned = Ty::named(names[1], vec![]);
        let (empty, hits) = query(
            function,
            &incoming,
            &safe,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(empty.value().empty());
        assert_eq!(hits, 0);
        drop(empty);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].head,
            head(imported, &safe, at(source)).retained().unwrap()
        );
        let (local, hits) = query(
            function,
            &incoming,
            &owned,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(local.value().fields["item"].local);
        assert_eq!(hits, 0);
        assert_eq!(entries.len(), 1);
        drop(local);
        let (warm, hits) = query(
            function,
            &incoming,
            &safe,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(warm.value().empty());
        assert_eq!(hits, 1);
    });
}

#[test]
fn retained_empty_cache_canonicalizes_catalog_spelling_and_preserves_checked_precedence() {
    local(RECORDS, |view, source, retained| {
        let mut entries = Vec::with_capacity(16);
        let caller = function(view, "mono");
        let incoming = empty_facts(caller);
        let index = Ty::named("Index", vec![]);
        let (cold, _) = query(
            caller,
            &incoming,
            &index,
            retained,
            at(source),
            &mut entries,
        );
        assert!(cold.value().empty());
        drop(cold);
        assert!(matches!(entries[0].head, RetainedHead::Catalog { .. }));
        let independent = Ty::named("Index", vec![]);
        let (warm, hits) = query(
            caller,
            &incoming,
            &independent,
            retained,
            at(source),
            &mut entries,
        );
        assert!(warm.value().empty());
        assert_eq!(hits, 1);
        drop(warm);

        let mut checker = view.checker().clone();
        let name = nominal(view, "ParentOnly");
        let concept = checker.concepts.remove(name).unwrap();
        let origin = checker
            .standard_intrinsics
            .declarations
            .remove(name)
            .unwrap();
        checker.concepts.insert("Index".into(), concept);
        checker
            .standard_intrinsics
            .declarations
            .insert("Index".into(), origin);
        let checked = CheckedRowView::new(&checker);
        let (owned, hits) = query(
            function(checked, "mono"),
            &incoming,
            &index,
            retained * 2,
            at(source),
            &mut entries,
        );
        assert!(owned.value().fields["hidden"].local);
        assert_eq!(hits, 0);
        assert_eq!(entries.len(), 1);
    });
}

#[test]
fn retained_empty_cache_keeps_a_static_catalog_head_separate_in_two_immutable_rows() {
    local(GENERICS, |view, source, retained| {
        let checker = view.checker().clone();
        let second = CheckedRowView::new(&checker);
        let first_function = function(view, "mono");
        let second_function = function(second, "mono");
        let incoming = empty_facts(first_function);
        let ty = Ty::named("Index", vec![]);
        let first_head = head(view, &ty, at(source)).retained().unwrap();
        let second_head = head(second, &ty, at(source)).retained().unwrap();
        assert_eq!(first_head, second_head);
        let mut entries = Vec::with_capacity(16);
        for (function, expected_hits) in [
            (first_function, 0),
            (second_function, 0),
            (first_function, 1),
            (second_function, 1),
        ] {
            let (value, hits) = query(
                function,
                &incoming,
                &ty,
                retained * 2,
                at(source),
                &mut entries,
            );
            assert!(value.value().empty());
            assert_eq!(hits, expected_hits);
        }
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].head, first_head);
        assert_eq!(entries[1].head, first_head);
        assert_ne!(entries[0].key().0, entries[1].key().0);
    });
}

#[test]
fn retained_empty_cache_excludes_variable_and_rigid_signature_dependencies() {
    let text = "domain App\ntype Holder has\n  callback of Int\npublic def carry with any T(first of T) ret T =\n  return first\n";
    local(text, |view, source, retained| {
        for (variable, in_parameter) in [(false, false), (false, true), (true, false), (true, true)]
        {
            let original = function(view, "carry");
            let mut checker = view.checker().clone();
            checker
                .solver
                .set_retained_variables_for_test(vec![Some(Ty::Int)]);
            let name = nominal(view, "Holder");
            let crate::elaboration::concepts::CheckedMembers::Record(fields) =
                &mut checker.concepts.get_mut(name).unwrap().members
            else {
                unreachable!()
            };
            let dependency = if variable {
                Ty::Var(0)
            } else {
                rigid(original, 0)
            };
            fields[0].ty = Ty::Function(
                vec![(
                    "ignored".into(),
                    if in_parameter {
                        dependency.clone()
                    } else {
                        Ty::Int
                    },
                )],
                Box::new(if in_parameter { Ty::Unit } else { dependency }),
                0,
            );
            let function = function(CheckedRowView::new(&checker), "carry");
            let incoming = empty_facts(function);
            let ty = Ty::named(name, vec![]);
            let mut entries = Vec::with_capacity(16);
            for _ in 0..2 {
                let (value, hits) = query(
                    function,
                    &incoming,
                    &ty,
                    retained * 2,
                    at(source),
                    &mut entries,
                );
                assert!(value.value().empty());
                assert_eq!(hits, 0);
                assert!(entries.is_empty());
            }
        }
    });
}

#[test]
fn retained_empty_cache_excludes_external_recursion_cuts_between_queries() {
    let text = "domain App\ntype A has\n  b of B\n  and cell of Cell of (Int)\ntype B has\n  a of A\npublic def mono() ret Int =\n  return 42\n";
    local(text, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let mut entries = Vec::with_capacity(16);
        for name in ["A", "B", "A"] {
            let ty = Ty::named(nominal(view, name), vec![]);
            let (value, hits) = query(function, &incoming, &ty, retained, at(source), &mut entries);
            assert!(!value.value().empty());
            assert_eq!(hits, 0);
            assert!(entries.is_empty());
        }
    });
}

#[test]
fn retained_empty_cache_profiles_fall_back_at_original_type_value_and_node_limits() {
    local(EMPTY_COMPONENTS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named(nominal(view, "A"), vec![]);
        let mut entries = Vec::with_capacity(16);
        drop(query(function, &incoming, &ty, retained, at(source), &mut entries).0);
        let original = profile(entries[0]);
        let canonical = head(view, &ty, at(source));
        for resource in ["type", "value", "nodes"] {
            let complete =
                baseline(retained, &incoming, &ty) + cache_bytes(&entries) + workspace_bytes();
            let result = Cursor::default()
                .session()
                .build_value(complete, at(source), |builder| {
                    let caller = caller_authority(function, &incoming, at(source), builder)?;
                    let mut proofs = EmptyProofs::with_retained(view, &mut entries, builder)?;
                    let (type_depth, value_depth) = match resource {
                        "type" => (MAX_TYPE_DEPTH - 1, 0),
                        "value" => (0, MAX_TYPE_DEPTH),
                        _ => {
                            let nodes = builder.materialized_nodes()?;
                            for _ in nodes..MAX_MATERIALIZED_TYPE_NODES - original.1[2] + 1 {
                                builder.type_node(0)?;
                            }
                            (0, 0)
                        }
                    };
                    assert!(
                        proofs
                            .lookup(
                                nominal(view, "A"),
                                canonical,
                                type_depth,
                                value_depth,
                                builder
                            )?
                            .is_none()
                    );
                    assert_eq!(proofs.hits, 0);
                    visit(
                        &caller,
                        &ty,
                        None,
                        type_depth,
                        value_depth,
                        &mut proofs,
                        builder,
                    )?;
                    panic!("ordinary traversal must retain its original limit");
                });
            let error = result.err().unwrap();
            validate(&error, source, "E_LIMIT", at(source));
            match resource {
                "type" => budget_fact(
                    &error,
                    "task capture type levels",
                    MAX_TYPE_DEPTH - 1,
                    MAX_TYPE_DEPTH,
                ),
                "value" => budget_fact(
                    &error,
                    "task capture type levels",
                    MAX_TYPE_DEPTH,
                    MAX_TYPE_DEPTH + 1,
                ),
                _ => budget_fact(
                    &error,
                    "task capture nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    MAX_MATERIALIZED_TYPE_NODES + 1,
                ),
            }
            assert_eq!(entries.len(), 1);
            assert_eq!(profile(entries[0]), original);
        }
    });
}

#[test]
fn retained_empty_cache_profiles_admit_exact_margins_and_fall_back_one_unit_beyond() {
    local(EMPTY_COMPONENTS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named(nominal(view, "A"), vec![]);
        let canonical = head(view, &ty, at(source));
        let mut entries = Vec::with_capacity(16);
        drop(query(function, &incoming, &ty, retained, at(source), &mut entries).0);
        let original = profile(entries[0]);
        let recorded = entries[0].profile;
        assert!(recorded.type_levels > 0 && recorded.value_levels > 0 && recorded.nodes > 1);
        for resource in ["type", "value", "nodes"] {
            let complete =
                baseline(retained, &incoming, &ty) + cache_bytes(&entries) + workspace_bytes();
            let result = Cursor::default()
                .session()
                .build_value(complete, at(source), |builder| {
                    let mut proofs = EmptyProofs::with_retained(view, &mut entries, builder)?;
                    let (type_depth, value_depth) = match resource {
                        "type" => (MAX_TYPE_DEPTH - recorded.type_levels - 1, 0),
                        "value" => (0, MAX_TYPE_DEPTH - recorded.value_levels),
                        _ => {
                            let nodes = builder.materialized_nodes()?;
                            for _ in nodes..MAX_MATERIALIZED_TYPE_NODES - recorded.nodes {
                                builder.type_node(0)?;
                            }
                            (0, 0)
                        }
                    };
                    assert!(
                        proofs
                            .lookup(
                                nominal(view, "A"),
                                canonical,
                                type_depth,
                                value_depth,
                                builder
                            )?
                            .is_some()
                    );
                    assert_eq!(proofs.hits, 1);
                    let (type_depth, value_depth) = match resource {
                        "type" => (type_depth + 1, value_depth),
                        "value" => (type_depth, value_depth + 1),
                        _ => {
                            builder.type_node(0)?;
                            (type_depth, value_depth)
                        }
                    };
                    assert!(
                        proofs
                            .lookup(
                                nominal(view, "A"),
                                canonical,
                                type_depth,
                                value_depth,
                                builder
                            )?
                            .is_none()
                    );
                    assert_eq!(proofs.hits, 1);
                    proofs.release(builder)?;
                    let value = builder.empty(0)?;
                    builder.complete_value(value)
                })
                .unwrap();
            assert!(result.value().empty());
            assert_eq!(entries.len(), 1);
            assert_eq!(profile(entries[0]), original);
        }
    });
}

#[test]
fn retained_empty_cache_fallback_publication_deduplicates_an_existing_identity() {
    local(GENERICS, |view, source, retained| {
        let mut entries = Vec::with_capacity(16);
        let head = CanonicalHead::Catalog("Index");
        entries.push(RetainedEmpty {
            view,
            head: head.retained().unwrap(),
            profile: EmptyProfile {
                type_levels: MAX_TYPE_DEPTH - 1,
                value_levels: 1,
                nodes: 2,
            },
        });
        let original = profile(entries[0]);
        let pointer = entries.as_ptr();
        let result = Cursor::default()
            .session()
            .build_value(
                retained + cache_bytes(&entries) + workspace_bytes(),
                at(source),
                |builder| {
                    let mut proofs = EmptyProofs::with_retained(view, &mut entries, builder)?;
                    assert!(proofs.lookup("Index", head, 1, 0, builder)?.is_none());
                    let pending = proofs.begin(0, 1, 0, builder)?;
                    let value = builder.empty(0)?;
                    proofs.finish(pending, "Index", head, &value, builder)?;
                    proofs.release(builder)?;
                    builder.complete_value(value)
                },
            )
            .unwrap();
        assert!(result.value().empty());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries.as_ptr(), pointer);
        assert_eq!(profile(entries[0]), original);
    });
}

// Stop immediately after publication so an exact/short budget measures that
// commit boundary separately from later query completion and owner cleanup.
#[allow(clippy::too_many_arguments)] // Test inputs retain the exact publication owners and cursor.
fn publication<'a, 'm>(
    view: CheckedRowView<'a, 'm>,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
    name: &str,
    retained: usize,
    at: Span,
    cursor: &mut Cursor,
    published: &mut bool,
) -> Diagnostic {
    cursor
        .session()
        .build_value(
            retained + cache_bytes(entries) + workspace_bytes(),
            at,
            |builder| {
                let mut proofs = EmptyProofs::with_retained(view, entries, builder)?;
                let pending = proofs.begin(0, 0, 0, builder)?;
                let value = builder.empty(0)?;
                proofs.finish(
                    pending,
                    name,
                    CanonicalHead::Catalog("Position"),
                    &value,
                    builder,
                )?;
                *published = true;
                Err(builder.reference("The publication boundary has been observed."))
            },
        )
        .err()
        .unwrap()
}

fn prior<'a, 'm>(view: CheckedRowView<'a, 'm>) -> Vec<RetainedEmpty<'a, 'm>> {
    let mut entries = Vec::with_capacity(16);
    entries.push(RetainedEmpty {
        view,
        head: CanonicalHead::Catalog("Index").retained().unwrap(),
        profile: EmptyProfile {
            type_levels: 1,
            value_levels: 1,
            nodes: 2,
        },
    });
    entries
}

#[test]
fn retained_empty_cache_publication_admits_exact_work_and_keeps_prior_records_one_step_short() {
    local(GENERICS, |view, source, retained| {
        let mut probe = Cursor::default();
        let mut published = false;
        let mut entries = prior(view);
        let error = publication(
            view,
            &mut entries,
            "Position",
            retained,
            at(source),
            &mut probe,
            &mut published,
        );
        assert_eq!(error.code, "E_METADATA");
        assert!(published);
        assert_eq!(entries.len(), 2);
        let work = probe.work;
        drop(entries);

        let mut entries = prior(view);
        let original = profile(entries[0]);
        let mut exact = Cursor {
            work: TASK_MAX_WORK - work,
            peak: 0,
        };
        let mut published = false;
        let error = publication(
            view,
            &mut entries,
            "Position",
            retained,
            at(source),
            &mut exact,
            &mut published,
        );
        assert_eq!(error.code, "E_METADATA");
        assert!(published);
        assert_eq!(exact.work, TASK_MAX_WORK);
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|entry| profile(*entry) == original));
        drop(entries);

        let mut entries = prior(view);
        let pointer = entries.as_ptr();
        let original = profile(entries[0]);
        let mut short = Cursor {
            work: TASK_MAX_WORK - work + 1,
            peak: 0,
        };
        let mut published = false;
        let error = publication(
            view,
            &mut entries,
            "Position",
            retained,
            at(source),
            &mut short,
            &mut published,
        );
        validate(&error, source, "E_LIMIT", at(source));
        budget_fact(
            &error,
            "task capture analysis steps",
            TASK_MAX_WORK,
            TASK_MAX_WORK + 1,
        );
        assert!(!published);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries.as_ptr(), pointer);
        assert_eq!(profile(entries[0]), original);
    });
}

#[test]
fn retained_empty_cache_publication_admits_exact_metadata_and_keeps_prior_records_one_byte_short() {
    local(GENERICS, |view, source, retained| {
        let name = "p".repeat(8192);
        let base = retained + size_of_val(&name) + name.capacity() + size_of::<Vec<u8>>();
        let mut entries = prior(view);
        let mut probe = Cursor::default();
        let mut published = false;
        publication(
            view,
            &mut entries,
            &name,
            base,
            at(source),
            &mut probe,
            &mut published,
        );
        assert!(published);
        let remaining = TASK_MAX_METADATA - probe.peak;
        drop(entries);

        for short in [false, true] {
            let mut padding = Vec::<u8>::new();
            padding
                .try_reserve_exact(remaining + usize::from(short))
                .unwrap();
            assert_eq!(padding.capacity(), remaining + usize::from(short));
            let mut entries = prior(view);
            let pointer = entries.as_ptr();
            let original = profile(entries[0]);
            let mut cursor = Cursor::default();
            let mut published = false;
            let error = publication(
                view,
                &mut entries,
                &name,
                base + padding.capacity(),
                at(source),
                &mut cursor,
                &mut published,
            );
            if short {
                validate(&error, source, "E_LIMIT", at(source));
                budget_fact(
                    &error,
                    "task summary metadata bytes",
                    TASK_MAX_METADATA,
                    TASK_MAX_METADATA + 1,
                );
                assert!(!published);
                assert_eq!(entries.len(), 1);
                assert_eq!(entries.as_ptr(), pointer);
                assert_eq!(profile(entries[0]), original);
            } else {
                assert_eq!(error.code, "E_METADATA");
                assert!(published);
                assert_eq!(cursor.peak, TASK_MAX_METADATA);
                assert_eq!(entries.len(), 2);
                assert!(entries.iter().any(|entry| profile(*entry) == original));
            }
        }
    });
}

#[test]
fn retained_empty_cache_hit_and_miss_work_remain_logarithmic_with_unrelated_entries() {
    local(GENERICS, |view, source, retained| {
        for count in [1usize, 8, 64, 512, MAX_MATERIALIZED_TYPE_NODES] {
            // Unrelated fixed-size identities isolate index cost from the
            // semantic producer; the index never dereferences these addresses.
            let mut entries = (0..count)
                .map(|index| RetainedEmpty {
                    view,
                    head: RetainedHead::Checked(index * 2 + 2),
                    profile: EmptyProfile {
                        type_levels: 1,
                        value_levels: 1,
                        nodes: 2,
                    },
                })
                .collect::<Vec<_>>();
            for hit in [false, true] {
                let queried = CanonicalHead::Checked(if hit {
                    count / 2 * 2 + 2
                } else {
                    count * 2 + 3
                });
                let mut cursor = Cursor::default();
                let result = cursor
                    .session()
                    .build_value(
                        retained + cache_bytes(&entries) + workspace_bytes(),
                        at(source),
                        |builder| {
                            let mut proofs =
                                EmptyProofs::with_retained(view, &mut entries, builder)?;
                            assert_eq!(
                                proofs
                                    .lookup("unrelated", queried, 0, 0, builder)?
                                    .is_some(),
                                hit
                            );
                            assert_eq!(proofs.hits, usize::from(hit));
                            proofs.release(builder)?;
                            let value = builder.empty(0)?;
                            builder.complete_value(value)
                        },
                    )
                    .unwrap();
                let levels = (usize::BITS - count.leading_zeros()) as usize;
                assert!(
                    result.work() <= 256 + 14 * levels,
                    "count={count}, hit={hit}, work={}",
                    result.work()
                );
                assert_eq!(entries.len(), count);
            }
        }
    });
}

#[test]
fn retained_empty_cache_full_index_miss_uses_ordinary_traversal_and_keeps_prior_records() {
    let text = "domain App\ntype Empty has\n  first of Int\n  and second of String\npublic def mono() ret Int =\n  return 42\n";
    local(text, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named(nominal(view, "Empty"), vec![]);
        // This saturated index uses unrelated catalog keys. The checked query
        // traverses its real members, completes an Empty proof locally, and
        // keeps normal behavior when retained publication has no free slot.
        let mut entries = (0..MAX_MATERIALIZED_TYPE_NODES)
            .map(|address| RetainedEmpty {
                view,
                head: RetainedHead::Catalog {
                    address,
                    length: usize::MAX,
                },
                profile: EmptyProfile {
                    type_levels: 1,
                    value_levels: 1,
                    nodes: 2,
                },
            })
            .collect::<Vec<_>>();
        let pointer = entries.as_ptr();
        let first = profile(entries[0]);
        let last = profile(entries[MAX_MATERIALIZED_TYPE_NODES - 1]);
        let (value, hits) = query(function, &incoming, &ty, retained, at(source), &mut entries);
        assert!(value.value().empty());
        assert_eq!(hits, 0);
        assert_eq!(entries.len(), MAX_MATERIALIZED_TYPE_NODES);
        assert_eq!(entries.as_ptr(), pointer);
        assert_eq!(profile(entries[0]), first);
        assert_eq!(profile(entries[MAX_MATERIALIZED_TYPE_NODES - 1]), last);
    });
}
