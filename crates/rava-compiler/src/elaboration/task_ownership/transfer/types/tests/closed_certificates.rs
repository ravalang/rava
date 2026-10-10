//! Every static root is compared with an uncached, unscoped ordinary traversal.
use super::*;
use crate::elaboration::types::published_closed_empty;

#[derive(Clone, Copy, Default)]
struct Placement<'p> {
    type_depth: usize,
    value_depth: usize,
    nodes: usize,
    path: Option<&'p Path<'p>>,
}
#[derive(Clone, Copy, Debug, Default)]
struct Measured {
    type_depth: usize,
    value_depth: usize,
    nodes: usize,
    hits: usize,
    external_cut: bool,
}

#[allow(clippy::too_many_arguments)]
fn run<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    fast: bool,
    placement: Placement<'_>,
    cursor: &mut Cursor,
) -> (
    Result<AdmittedTask<Value<'a, 'm>>, Diagnostic>,
    Option<Measured>,
) {
    let mut measured = None;
    let prior_work = cursor.work;
    let prior_peak = cursor.peak;
    let full = baseline(retained, incoming, ty)
        + workspace_bytes()
        + size_of::<Measured>()
        + size_of_val(&placement);
    let result = cursor.session().build_value(full, at, |builder| {
        let caller = caller_authority(function, incoming, at, builder)?;
        let mut proofs = EmptyProofs::new(fast, builder)?;
        if fast {
            // The certificate never establishes root authority. Qualify the
            // root and original depth before preparing this test's scope.
            builder.with_shared_work(|charge| {
                semantic_shape_with_work(function.view, ty, at, charge)
            })?;
            checked_query_depth(
                placement.type_depth,
                Some(placement.value_depth),
                at,
                &mut proofs,
                builder,
            )?;
            proofs.prepare_catalog_scope(function.view, builder)?;
        } else {
            // Force the actual ordinary query path: neither namespace nor
            // retained/local/static proofs participate in this oracle.
            proofs.catalog_attempted = true;
            assert!(!proofs.enabled);
            assert!(proofs.catalog_scope.is_none());
        }
        for _ in 0..placement.nodes {
            builder.type_node(0)?;
        }
        let before = builder.materialized_nodes()?;
        let charge = builder.reserve_temporary(0)?;
        proofs.pending.push(
            PendingEmpty {
                outside: placement.path.map_or(0, |p| p.level),
                type_base: placement.type_depth,
                value_base: placement.value_depth,
                type_max: placement.type_depth,
                value_max: placement.value_depth,
                nodes_before: before,
                skipped_nodes: 0,
                eligible: true,
            },
            charge,
            builder,
        )?;
        let value = visit(
            &caller,
            ty,
            placement.path,
            placement.type_depth,
            placement.value_depth,
            &mut proofs,
            builder,
        )?;
        let frame = proofs.pending.values.pop().unwrap();
        measured = Some(Measured {
            type_depth: frame.type_max.saturating_sub(placement.type_depth),
            value_depth: frame.value_max.saturating_sub(placement.value_depth),
            nodes: builder.materialized_nodes()?.saturating_sub(before) + frame.skipped_nodes,
            hits: proofs.hits,
            external_cut: !frame.eligible,
        });
        proofs.release(builder)?;
        builder.complete_value(value)
    });
    if let Ok(value) = &result {
        assert_eq!(value.work(), cursor.work - prior_work);
        assert_eq!(
            cursor.peak,
            prior_peak.max(full + value.peak_metadata_bytes())
        );
        assert!(value.metadata_bytes() <= value.peak_metadata_bytes());
    }
    (result, measured)
}

#[test]
fn every_published_closed_certificate_dominates_the_actual_uncached_profile() {
    local(GENERICS, |view, source, retained| {
        let roots = published_closed_empty();
        assert!(roots.iter().any(|(name, _)| *name == "Transcript"));
        assert!(roots.iter().any(|(name, _)| *name == "SpeechIssue"));
        let fixture = retained
            + size_of_val(&roots)
            + roots.capacity() * size_of::<(&str, ClosedEmptyProfile)>();
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        for (name, profile) in roots.iter().copied() {
            let ty = Ty::named(name, vec![]);
            let expected = ordinary(view, &ty, at(source));
            assert!(expected.empty(), "{name}");
            drop(expected);
            for placement in [
                Placement::default(),
                Placement {
                    type_depth: 2,
                    value_depth: 3,
                    ..Default::default()
                },
            ] {
                let (cold, observed) = run(
                    function,
                    &incoming,
                    &ty,
                    fixture,
                    at(source),
                    false,
                    placement,
                    &mut Cursor::default(),
                );
                let cold = cold.unwrap_or_else(|e| panic!("ordinary {name}: {e:?}"));
                let observed = observed.unwrap();
                assert!(cold.value().empty(), "{name}");
                assert_eq!(observed.hits, 0);
                assert!(
                    observed.type_depth <= profile.type_depth,
                    "{name}: {observed:?} versus {profile:?}"
                );
                assert!(
                    observed.value_depth <= profile.value_depth,
                    "{name}: {observed:?} versus {profile:?}"
                );
                assert!(
                    observed.nodes <= profile.nodes,
                    "{name}: {observed:?} versus {profile:?}"
                );
                let (fast, observed) = run(
                    function,
                    &incoming,
                    &ty,
                    fixture + cold.metadata_bytes(),
                    at(source),
                    true,
                    placement,
                    &mut Cursor::default(),
                );
                let fast = fast.unwrap_or_else(|e| panic!("certificate {name}: {e:?}"));
                assert!(*fast.value() == *cold.value(), "{name}");
                let observed = observed.unwrap();
                assert_eq!(observed.hits, 1, "{name}");
                assert_eq!(
                    (observed.type_depth, observed.value_depth, observed.nodes),
                    (profile.type_depth, profile.value_depth, profile.nodes),
                    "{name}"
                );
            }
        }
    });
}

#[test]
fn external_variable_and_parameterized_ancestors_do_not_change_closed_facts() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Text", vec![]);
        let mut deep = Ty::Var(usize::MAX);
        for _ in 0..MAX_TYPE_DEPTH + 2 {
            deep = Ty::named("TextInline", vec![deep]);
        }
        let inventories = [
            vec![Ty::Var(usize::MAX)],
            vec![deep],
            vec![Ty::named("TextInline", vec![])],
        ];
        let fixture = retained
            + size_of_val(&inventories)
            + inventories
                .iter()
                .map(|v| v.capacity() * size_of::<Ty>() + v.iter().map(ty_backing).sum::<usize>())
                .sum::<usize>()
            + 2 * size_of::<Path<'_>>();
        let (uncut, uncut_measured) = run(
            function,
            &incoming,
            &ty,
            fixture,
            at(source),
            false,
            Placement::default(),
            &mut Cursor::default(),
        );
        assert!(uncut.unwrap().value().empty());
        let uncut_measured = uncut_measured.unwrap();
        assert_eq!(uncut_measured.hits, 0);
        assert!(!uncut_measured.external_cut);
        for (index, arguments) in inventories.iter().enumerate() {
            let variable = Path {
                parent: None,
                mark: Mark::Var(usize::MAX),
                level: 1,
            };
            let nominal = Path {
                parent: Some(&variable),
                mark: Mark::Nominal {
                    owner: Owner::Catalog("List"),
                    arguments,
                },
                level: 2,
            };
            let placement = Placement {
                path: Some(&nominal),
                ..Default::default()
            };
            let (cold, cold_measured) = run(
                function,
                &incoming,
                &ty,
                fixture,
                at(source),
                false,
                placement,
                &mut Cursor::default(),
            );
            let cold = cold.unwrap();
            let cold_measured = cold_measured.unwrap();
            assert_eq!(cold_measured.hits, 0);
            if index == 2 {
                // An exact List<TextInline> outside the Text root cuts a real
                // descendant in the ordinary path. The closed certificate is
                // independently rooted and remains Empty despite bypassing it.
                assert!(cold_measured.external_cut);
                assert!(cold_measured.nodes < uncut_measured.nodes);
            }
            let (fast, observed) = run(
                function,
                &incoming,
                &ty,
                fixture + cold.metadata_bytes(),
                at(source),
                true,
                placement,
                &mut Cursor::default(),
            );
            assert!(*fast.unwrap().value() == *cold.value());
            let observed = observed.unwrap();
            assert_eq!(observed.hits, 1);
            assert!(!observed.external_cut);
        }
        // Exact root recursion takes its original cut before static lookup.
        let path = Path {
            parent: None,
            mark: Mark::Nominal {
                owner: Owner::Catalog("Text"),
                arguments: &[],
            },
            level: 1,
        };
        let (fast, observed) = run(
            function,
            &incoming,
            &ty,
            retained + size_of_val(&path),
            at(source),
            true,
            Placement {
                path: Some(&path),
                ..Default::default()
            },
            &mut Cursor::default(),
        );
        assert!(fast.unwrap().value().empty());
        assert_eq!(observed.unwrap().hits, 0);
    });
}

#[test]
fn closed_certificate_profile_misses_use_original_depth_and_node_fallbacks() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let roots = published_closed_empty();
        let profile = roots.iter().find(|(name, _)| *name == "Index").unwrap().1;
        let ty = Ty::named("Index", vec![]);
        let fixture = retained
            + size_of_val(&roots)
            + roots.capacity() * size_of::<(&str, ClosedEmptyProfile)>();
        for placement in [
            Placement {
                type_depth: MAX_TYPE_DEPTH - 1 - profile.type_depth,
                ..Default::default()
            },
            Placement {
                value_depth: MAX_TYPE_DEPTH - profile.value_depth,
                ..Default::default()
            },
            Placement {
                nodes: MAX_MATERIALIZED_TYPE_NODES - profile.nodes,
                ..Default::default()
            },
        ] {
            let (result, observed) = run(
                function,
                &incoming,
                &ty,
                fixture,
                at(source),
                true,
                placement,
                &mut Cursor::default(),
            );
            assert!(result.unwrap().value().empty());
            assert_eq!(observed.unwrap().hits, 1);
        }
        for placement in [
            Placement {
                type_depth: MAX_TYPE_DEPTH - profile.type_depth,
                ..Default::default()
            },
            Placement {
                value_depth: MAX_TYPE_DEPTH - profile.value_depth + 1,
                ..Default::default()
            },
            Placement {
                nodes: MAX_MATERIALIZED_TYPE_NODES - profile.nodes + 1,
                ..Default::default()
            },
            Placement {
                nodes: MAX_MATERIALIZED_TYPE_NODES,
                ..Default::default()
            },
        ] {
            let (cold, _) = run(
                function,
                &incoming,
                &ty,
                fixture,
                at(source),
                false,
                placement,
                &mut Cursor::default(),
            );
            let (fast, observed) = run(
                function,
                &incoming,
                &ty,
                fixture,
                at(source),
                true,
                placement,
                &mut Cursor::default(),
            );
            match (cold, fast) {
                (Ok(a), Ok(b)) => {
                    assert!(*a.value() == *b.value());
                    assert_eq!(observed.unwrap().hits, 0);
                }
                (Err(a), Err(b)) => {
                    assert_eq!(a, b);
                    validate(&a, source, "E_LIMIT", at(source));
                    assert!(a.explanation.as_ref().unwrap().facts.iter().all(|fact| {
                        !matches!(
                            &fact.value,
                            FactValue::Budget { name, .. } if name == "task capture analysis steps"
                        )
                    }));
                }
                _ => panic!("static profile miss changed ordinary outcome"),
            }
        }
    });
}

#[test]
fn closed_certificate_shared_work_exact_and_short_keep_original_byte_receipts() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Index", vec![]);
        let mut probe = Cursor::default();
        let (result, observed) = run(
            function,
            &incoming,
            &ty,
            retained,
            at(source),
            true,
            Placement::default(),
            &mut probe,
        );
        let result = result.unwrap();
        assert_eq!(observed.unwrap().hits, 1);
        let work = result.work();
        assert_eq!(work, probe.work);
        assert!(probe.peak > retained);
        drop(result);
        for short in [0, 1] {
            let mut cursor = Cursor {
                work: TASK_MAX_WORK - work + short,
                peak: 0,
            };
            let (result, observed) = run(
                function,
                &incoming,
                &ty,
                retained,
                at(source),
                true,
                Placement::default(),
                &mut cursor,
            );
            if short == 0 {
                assert!(result.unwrap().value().empty());
                assert_eq!(observed.unwrap().hits, 1);
                assert_eq!(cursor.work, TASK_MAX_WORK);
            } else {
                let error = result.err().unwrap();
                validate(&error, source, "E_LIMIT", at(source));
                budget_fact(
                    &error,
                    "task capture analysis steps",
                    TASK_MAX_WORK,
                    cursor.work,
                );
                assert_eq!(cursor.work, TASK_MAX_WORK + 1);
            }
            assert!(cursor.peak >= retained);
        }
    });
}

#[test]
fn closed_certificate_metadata_exact_and_one_byte_short_use_real_retained_padding() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Transcript", vec![]);
        let base = retained + size_of::<Vec<u8>>();
        let original = (
            incoming.as_ptr(),
            generic_backing(&incoming),
            ty_backing(&ty),
        );
        let mut probe = Cursor::default();
        let (result, observed) = run(
            function,
            &incoming,
            &ty,
            base,
            at(source),
            true,
            Placement::default(),
            &mut probe,
        );
        let result = result.unwrap();
        assert_eq!(observed.unwrap().hits, 1);
        let work = result.work();
        let bytes = result.metadata_bytes();
        let remaining = TASK_MAX_METADATA - probe.peak;
        assert!(remaining > 0);
        drop(result);

        for short in [false, true] {
            let mut padding = Vec::<u8>::new();
            padding
                .try_reserve_exact(remaining + usize::from(short))
                .unwrap();
            assert_eq!(padding.capacity(), remaining + usize::from(short));
            let mut cursor = Cursor { work: 17, peak: 0 };
            let (result, observed) = run(
                function,
                &incoming,
                &ty,
                base + padding.capacity(),
                at(source),
                true,
                Placement::default(),
                &mut cursor,
            );
            if short {
                let error = result.err().unwrap();
                validate(&error, source, "E_LIMIT", at(source));
                budget_fact(
                    &error,
                    "task summary metadata bytes",
                    TASK_MAX_METADATA,
                    TASK_MAX_METADATA + 1,
                );
                assert!(cursor.work > 17);
                assert!(cursor.work <= 17 + work);
                assert!(cursor.peak > base + padding.capacity());
                assert!(cursor.peak <= TASK_MAX_METADATA);
            } else {
                let result = result.unwrap();
                assert!(result.value().empty());
                assert_eq!(observed.unwrap().hits, 1);
                assert_eq!(result.metadata_bytes(), bytes);
                assert_eq!(result.work(), work);
                assert_eq!(cursor.work, 17 + work);
                assert_eq!(cursor.peak, TASK_MAX_METADATA);
            }
            assert_eq!(incoming.as_ptr(), original.0);
            assert_eq!(generic_backing(&incoming), original.1);
            assert_eq!(ty_backing(&ty), original.2);
        }
    });
}

fn retained_certificate<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    entries: &mut Vec<RetainedEmpty<'a, 'm>>,
    cursor: &mut Cursor,
) -> (
    Result<AdmittedTask<Value<'a, 'm>>, Diagnostic>,
    usize,
    usize,
) {
    let full = baseline(retained, incoming, ty)
        + workspace_bytes()
        + size_of_val(entries)
        + entries.capacity() * size_of::<RetainedEmpty<'a, 'm>>()
        + size_of::<usize>();
    let mut hits = 0;
    let result = cursor.session().build_value(full, at, |builder| {
        let caller = caller_authority(function, incoming, at, builder)?;
        let mut proofs = EmptyProofs::with_retained(function.view, entries, builder)?;
        builder
            .with_shared_work(|charge| semantic_shape_with_work(function.view, ty, at, charge))?;
        checked_query_depth(0, Some(0), at, &mut proofs, builder)?;
        proofs.prepare_catalog_scope(function.view, builder)?;
        let value = visit(&caller, ty, None, 0, 0, &mut proofs, builder)?;
        hits = proofs.hits;
        proofs.release(builder)?;
        builder.complete_value(value)
    });
    (result, hits, full)
}

#[test]
fn closed_certificate_work_refusal_preserves_preexisting_retained_proofs() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Transcript", vec![]);
        let prior = RetainedEmpty {
            view,
            head: CanonicalHead::Catalog("Index").retained().unwrap(),
            profile: EmptyProfile {
                type_levels: 1,
                value_levels: 1,
                nodes: 3,
            },
        };
        let mut entries = Vec::with_capacity(4);
        entries.push(prior);
        let mut probe = Cursor::default();
        let (result, hits, full) = retained_certificate(
            function,
            &incoming,
            &ty,
            retained,
            at(source),
            &mut entries,
            &mut probe,
        );
        let result = result.unwrap();
        assert!(result.value().empty());
        assert_eq!(hits, 1);
        let work = result.work();
        assert_eq!(probe.work, work);
        assert_eq!(probe.peak, full + result.peak_metadata_bytes());
        drop(result);
        assert_eq!(entries.len(), 1);
        let pointer = entries.as_ptr();
        let mut cursor = Cursor {
            work: TASK_MAX_WORK - work + 1,
            peak: 0,
        };
        let (result, hits, full) = retained_certificate(
            function,
            &incoming,
            &ty,
            retained,
            at(source),
            &mut entries,
            &mut cursor,
        );
        let error = result.err().unwrap();
        validate(&error, source, "E_LIMIT", at(source));
        budget_fact(
            &error,
            "task capture analysis steps",
            TASK_MAX_WORK,
            TASK_MAX_WORK + 1,
        );
        assert_eq!(cursor.work, TASK_MAX_WORK + 1);
        assert!(cursor.peak > full);
        // Completion is the final charged operation, so this refusal follows
        // actual static use and cannot be a retained hit for Transcript.
        assert_eq!(hits, 1);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries.as_ptr(), pointer);
        assert_eq!(entries[0].key(), prior.key());
        assert_eq!(entries[0].profile.type_levels, prior.profile.type_levels);
        assert_eq!(entries[0].profile.value_levels, prior.profile.value_levels);
        assert_eq!(entries[0].profile.nodes, prior.profile.nodes);
    });
}
