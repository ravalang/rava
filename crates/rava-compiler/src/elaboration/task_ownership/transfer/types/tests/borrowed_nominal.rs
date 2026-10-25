//! A borrowed recipe head keeps the ordinary materialized query's facts and guards.
use super::*;

type RecordedProfile = Option<(usize, usize, usize)>;

#[allow(clippy::too_many_arguments)]
fn run<'a, 'm>(
    function: TaskFunction<'a, 'm>,
    incoming: &GenericFacts<'a, 'm>,
    ty: &Ty,
    retained: usize,
    at: Span,
    borrowed: bool,
    type_depth: usize,
    value_depth: usize,
    nodes: usize,
    cursor: &mut Cursor,
) -> (
    Result<AdmittedTask<Value<'a, 'm>>, Diagnostic>,
    RecordedProfile,
) {
    let mut recorded = None;
    let result = cursor.session().build_value(
        baseline(retained, incoming, ty) + workspace_bytes(),
        at,
        |builder| {
            let caller = caller_authority(function, incoming, at, builder)?;
            let shape = builder.with_shared_work(|charge| {
                semantic_shape_with_work(function.view, ty, at, charge)
            })?;
            let recipe = shape.recipe();
            let mut proofs = EmptyProofs::new(true, builder)?;
            // Isolate the two head-materialization seams and their dynamic
            // profile publication. Static certificates have a separate oracle.
            proofs.catalog_attempted = true;
            for _ in 0..nodes {
                builder.type_node(0)?;
            }
            let value = if borrowed {
                recipe_value(
                    &caller,
                    recipe,
                    None,
                    type_depth,
                    value_depth,
                    &mut proofs,
                    builder,
                )?
            } else {
                // Independent original recipe sequence: guard, interpret,
                // materialize the complete head, visit, then drop its storage.
                checked_query_depth(type_depth, Some(value_depth), at, &mut proofs, builder)?;
                let node = builder.with_shared_work(|charge| recipe.node_with_work(charge))?;
                builder.charge(2)?;
                let temporary = materialize_node(node, type_depth, &mut proofs, builder)?;
                let value = visit(
                    &caller,
                    &temporary.value,
                    None,
                    type_depth,
                    value_depth,
                    &mut proofs,
                    builder,
                )?;
                temporary.release(builder)?;
                value
            };
            if let Ty::Named(name, _) = ty {
                recorded = proofs
                    .entries
                    .values
                    .iter()
                    .find(|entry| entry.name == *name)
                    .map(|entry| {
                        (
                            entry.profile.type_levels,
                            entry.profile.value_levels,
                            entry.profile.nodes,
                        )
                    });
            }
            proofs.release(builder)?;
            builder.complete_value(value)
        },
    );
    (result, recorded)
}

#[test]
fn borrowed_nominal_recipe_matches_materialized_head_facts_profiles_and_fallbacks() {
    local(RECORDS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let types = [
            Ty::named("Index", vec![]),
            Ty::named("Text", vec![]),
            Ty::named("SpeechIssue", vec![]),
            Ty::named("FileWriteIssue", vec![]),
            Ty::named("Nat", vec![]),
            Ty::named("FileRead", vec![]),
            Ty::named(nominal(view, "ParentOnly"), vec![]),
            Ty::named(nominal(view, "Box"), vec![Ty::Int, Ty::String]),
            Ty::named("Option", vec![Ty::named("Cell", vec![Ty::Int])]),
            Ty::Function(
                vec![("value".into(), Ty::named("Index", vec![]))],
                Box::new(Ty::named("Cell", vec![Ty::Int])),
                0,
            ),
        ];
        for ty in types {
            let expected = super::ordinary(view, &ty, at(source));
            let retained = retained + size_of_val(&expected) + value_backing(&expected);
            let (ordinary, profile) = run(
                function,
                &incoming,
                &ty,
                retained,
                at(source),
                false,
                0,
                0,
                0,
                &mut Cursor::default(),
            );
            let ordinary = ordinary.unwrap_or_else(|error| panic!("ordinary {ty:?}: {error:?}"));
            let (borrowed, borrowed_profile) = run(
                function,
                &incoming,
                &ty,
                retained + ordinary.metadata_bytes(),
                at(source),
                true,
                0,
                0,
                0,
                &mut Cursor::default(),
            );
            let borrowed = borrowed.unwrap_or_else(|error| panic!("borrowed {ty:?}: {error:?}"));
            assert!(*ordinary.value() == *borrowed.value(), "{ty:?}");
            assert!(
                expected == *borrowed.value(),
                "independent ordinary traversal: {ty:?}"
            );
            assert_eq!(profile, borrowed_profile, "{ty:?}");
            if matches!(&ty, Ty::Named(name, arguments) if name == "Text" && arguments.is_empty()) {
                assert!(borrowed.work() < ordinary.work());
            }
        }
    });
    for text in [
        EMPTY_COMPONENTS,
        "domain App\ntype A has\n  b of B\n  and cell of Cell of (Int)\ntype B has\n  a of A\npublic def mono() ret Int =\n  return 42\n",
    ] {
        local(text, |view, source, retained| {
            let function = function(view, "mono");
            let incoming = empty_facts(function);
            for authored in ["A", "B"] {
                let ty = Ty::named(nominal(view, authored), vec![]);
                let expected = super::ordinary(view, &ty, at(source));
                let retained = retained + size_of_val(&expected) + value_backing(&expected);
                let (ordinary, profile) = run(
                    function,
                    &incoming,
                    &ty,
                    retained,
                    at(source),
                    false,
                    0,
                    0,
                    0,
                    &mut Cursor::default(),
                );
                let ordinary = ordinary.unwrap();
                let (borrowed, borrowed_profile) = run(
                    function,
                    &incoming,
                    &ty,
                    retained + ordinary.metadata_bytes(),
                    at(source),
                    true,
                    0,
                    0,
                    0,
                    &mut Cursor::default(),
                );
                let borrowed = borrowed.unwrap();
                assert!(*ordinary.value() == *borrowed.value());
                assert!(expected == *borrowed.value());
                assert_eq!(profile, borrowed_profile);
            }
        });
    }
}

#[test]
fn borrowed_nominal_recipe_keeps_original_logical_depth_and_node_refusals() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Index", vec![]);
        for (depth, value_depth, nodes) in [
            (MAX_TYPE_DEPTH, 0, 0),
            (0, MAX_TYPE_DEPTH + 1, 0),
            (0, 0, MAX_MATERIALIZED_TYPE_NODES),
        ] {
            let mut errors = Vec::new();
            for borrowed in [false, true] {
                let (result, _) = run(
                    function,
                    &incoming,
                    &ty,
                    retained,
                    at(source),
                    borrowed,
                    depth,
                    value_depth,
                    nodes,
                    &mut Cursor::default(),
                );
                let error = result.err().expect("original logical bound must refuse");
                validate(&error, source, "E_LIMIT", at(source));
                errors.push(error);
            }
            assert_eq!(format!("{:?}", errors[0]), format!("{:?}", errors[1]));
        }
    });
}

#[test]
fn borrowed_nominal_recipe_admits_exact_and_short_work_and_metadata() {
    local(GENERICS, |view, source, retained| {
        let function = function(view, "mono");
        let incoming = empty_facts(function);
        let ty = Ty::named("Text", vec![]);
        let mut probe = Cursor::default();
        let (result, _) = run(
            function,
            &incoming,
            &ty,
            retained,
            at(source),
            true,
            0,
            0,
            0,
            &mut probe,
        );
        let result = result.unwrap();
        let work = result.work();
        let peak = probe.peak;
        drop(result);
        for short in [false, true] {
            let mut cursor = Cursor {
                work: TASK_MAX_WORK - work + usize::from(short),
                peak: 0,
            };
            let (result, _) = run(
                function,
                &incoming,
                &ty,
                retained,
                at(source),
                true,
                0,
                0,
                0,
                &mut cursor,
            );
            if short {
                validate(&result.err().unwrap(), source, "E_LIMIT", at(source));
                assert!(cursor.work > TASK_MAX_WORK);
            } else {
                assert!(result.is_ok());
                assert_eq!(cursor.work, TASK_MAX_WORK);
            }
        }
        // Admit a real padding allocation alongside the same retained inputs.
        let mut baseline_probe = Cursor::default();
        drop(
            run(
                function,
                &incoming,
                &ty,
                retained + size_of::<Vec<u8>>(),
                at(source),
                true,
                0,
                0,
                0,
                &mut baseline_probe,
            )
            .0
            .unwrap(),
        );
        assert!(baseline_probe.peak >= peak);
        let remaining = TASK_MAX_METADATA - baseline_probe.peak;
        for short in [false, true] {
            let mut padding = Vec::<u8>::new();
            padding
                .try_reserve_exact(remaining + usize::from(short))
                .unwrap();
            assert_eq!(padding.capacity(), remaining + usize::from(short));
            let mut cursor = Cursor::default();
            let (result, _) = run(
                function,
                &incoming,
                &ty,
                retained + size_of_val(&padding) + padding.capacity(),
                at(source),
                true,
                0,
                0,
                0,
                &mut cursor,
            );
            if short {
                validate(&result.err().unwrap(), source, "E_LIMIT", at(source));
            } else {
                assert!(result.is_ok());
                assert_eq!(cursor.peak, TASK_MAX_METADATA);
            }
        }
    });
}
