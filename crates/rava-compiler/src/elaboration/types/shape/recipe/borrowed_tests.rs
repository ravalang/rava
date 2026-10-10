use super::*;

fn at() -> Span {
    let source = rava_source::SourceStore::default()
        .add(
            "borrowed-arguments.rava",
            b"argument cursor",
            Default::default(),
        )
        .unwrap();
    source.span(1..8).unwrap()
}

fn arguments(recipe: TypeRecipe<'_>) -> RecipeArguments<'_> {
    let RecipeNode::Named { arguments, .. } = recipe.node_with_work(&mut |_| Ok(())).unwrap()
    else {
        panic!("the test recipe is nominal")
    };
    arguments
}

fn materialize(recipe: TypeRecipe<'_>) -> Ty {
    match recipe.node_with_work(&mut |_| Ok(())).unwrap() {
        RecipeNode::Scalar(scalar) => scalar.materialize(),
        RecipeNode::Argument { value, .. } => value.clone(),
        RecipeNode::Var(id) => Ty::Var(id),
        RecipeNode::Rigid { id, name } => Ty::rigid(id, name),
        RecipeNode::Named {
            name,
            mut arguments,
        } => {
            let mut values = vec![];
            while let Some(child) = arguments.next_with_work(&mut |_| Ok(())).unwrap() {
                values.push(materialize(child));
            }
            Ty::named(name, values)
        }
        RecipeNode::Function {
            mut parameters,
            result,
            effects,
        } => {
            let mut values = vec![];
            while let Some((label, child)) = parameters.next_with_work(&mut |_| Ok(())).unwrap() {
                values.push((label.to_owned(), materialize(child)));
            }
            Ty::Function(values, Box::new(materialize(result)), effects)
        }
    }
}

fn inspect(mut cursor: RecipeArguments<'_>, expected: &[Ty], step: usize) {
    for expected in expected {
        for _ in 0..3 {
            let before = cursor.index;
            let mut work = 0;
            assert!(
                !cursor
                    .is_empty_with_work(&mut |count| {
                        work += count;
                        Ok(())
                    })
                    .unwrap()
            );
            assert_eq!(work, step);
            assert_eq!(cursor.index, before);
        }
        let child = cursor.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        assert_eq!(&materialize(child), expected);
    }
    for _ in 0..3 {
        let before = cursor.index;
        let mut work = 0;
        assert!(
            cursor
                .is_empty_with_work(&mut |count| {
                    work += count;
                    Ok(())
                })
                .unwrap()
        );
        assert_eq!(work, step);
        assert_eq!(cursor.index, before);
        assert!(cursor.next_with_work(&mut |_| Ok(())).unwrap().is_none());
    }
}

#[test]
fn checked_empty_probes_preserve_every_child_caller_argument_and_exhaustion() {
    let at = at();
    let actuals = [Ty::named("Caller", vec![])];
    let parameters = [19];
    let checked = Ty::named("Pair", vec![Ty::rigid(19, "T"), Ty::String]);
    inspect(
        arguments(TypeRecipe::checked(&checked, &parameters, &actuals, at)),
        &[actuals[0].clone(), Ty::String],
        6,
    );
    let empty = Ty::named("Empty", vec![]);
    inspect(arguments(TypeRecipe::checked(&empty, &[], &[], at)), &[], 6);
    inspect(
        arguments(TypeRecipe::root(ShapeRoot::Nominal("Borrowed"), at)),
        &[],
        6,
    );
    // Inspect the same first child directly as well: substitution remains the
    // exact caller borrow, rather than an owned or callee-interpreted value.
    let mut cursor = arguments(TypeRecipe::checked(&checked, &parameters, &actuals, at));
    assert!(!cursor.is_empty_with_work(&mut |_| Ok(())).unwrap());
    let node = cursor
        .next_with_work(&mut |_| Ok(()))
        .unwrap()
        .unwrap()
        .node_with_work(&mut |_| Ok(()))
        .unwrap();
    let RecipeNode::Argument { ordinal, value } = node else {
        panic!()
    };
    assert_eq!(ordinal, 0);
    assert!(std::ptr::eq(value, &actuals[0]));
}

#[test]
fn fixed_empty_probes_preserve_argument_and_recursive_root_order() {
    static CHILDREN: &[RecipeDefinition] = &[RecipeDefinition::Argument(0), RecipeDefinition::Root];
    static RECIPE: RecipeDefinition = RecipeDefinition::Named("Pair", CHILDREN);
    static EMPTY: RecipeDefinition = RecipeDefinition::Named("Empty", &[]);
    let at = at();
    let actuals = [Ty::Int];
    let root = Ty::named("List", actuals.to_vec());
    inspect(
        arguments(TypeRecipe::fixed(
            &RECIPE,
            &actuals,
            ShapeRoot::Type(&root),
            at,
        )),
        &[Ty::Int, root.clone()],
        6,
    );
    inspect(
        arguments(TypeRecipe::fixed(
            &RECIPE,
            &actuals,
            ShapeRoot::Nominal("Text"),
            at,
        )),
        &[Ty::Int, Ty::named("Text", vec![])],
        6,
    );
    inspect(
        arguments(TypeRecipe::fixed(
            &EMPTY,
            &actuals,
            ShapeRoot::Type(&root),
            at,
        )),
        &[],
        6,
    );
}

#[test]
fn pattern_empty_probes_preserve_nested_slices_generics_and_exhaustion() {
    let at = at();
    let actuals = [Ty::Bool];
    inspect(
        arguments(TypeRecipe::pattern(
            "Pair<T,List<Int>>",
            &["T"],
            &actuals,
            at,
        )),
        &[Ty::Bool, Ty::named("List", vec![Ty::Int])],
        8,
    );
    inspect(
        arguments(TypeRecipe::pattern("NoArguments", &[], &[], at)),
        &[],
        8,
    );
    inspect(
        arguments(TypeRecipe::pattern(
            "Triple<Int,Pair<String,Bool>,Unit>",
            &[],
            &[],
            at,
        )),
        &[
            Ty::Int,
            Ty::named("Pair", vec![Ty::String, Ty::Bool]),
            Ty::Unit,
        ],
        8,
    );
}

fn callback_boundaries(cursor: &RecipeArguments<'_>, expected: bool, work: usize) {
    for maximum in 0..=work {
        let mut used = 0;
        let expected_error = invalid(
            cursor.at,
            "The argument-emptiness callback refused this exact inspection.",
        );
        let pointer = expected_error.message.as_ptr();
        let mut marker = Some(expected_error);
        let result = cursor.is_empty_with_work(&mut |count| {
            used += count;
            if used > maximum {
                Err(marker.take().unwrap())
            } else {
                Ok(())
            }
        });
        if maximum == work {
            assert_eq!(result.unwrap(), expected);
            assert_eq!(used, work);
        } else {
            let error = result.unwrap_err();
            assert_eq!(error.message.as_ptr(), pointer);
            assert_eq!(error.labels[0].span, cursor.at);
            assert!(used > maximum && used <= work);
        }
        assert_eq!(
            cursor.is_empty_with_work(&mut |_| Ok(())).unwrap(),
            expected
        );
    }
}

#[test]
fn every_probe_charges_before_inspection_and_preserves_cursors_after_callback_refusal() {
    static FIXED: RecipeDefinition = RecipeDefinition::Named(
        "Pair",
        &[
            RecipeDefinition::Scalar(ShapeScalar::Int),
            RecipeDefinition::Scalar(ShapeScalar::Bool),
        ],
    );
    let at = at();
    let checked = Ty::named("Pair", vec![Ty::Int, Ty::Bool]);
    let root = ShapeRoot::Nominal("Root");
    let mut checked = arguments(TypeRecipe::checked(&checked, &[], &[], at));
    let mut fixed = arguments(TypeRecipe::fixed(&FIXED, &[], root, at));
    let mut pattern = arguments(TypeRecipe::pattern("Pair<Int,Bool>", &[], &[], at));
    for (cursor, work) in [(&mut checked, 6), (&mut fixed, 6), (&mut pattern, 8)] {
        for expected in [Ty::Int, Ty::Bool] {
            callback_boundaries(cursor, false, work);
            assert_eq!(
                materialize(cursor.next_with_work(&mut |_| Ok(())).unwrap().unwrap()),
                expected
            );
        }
        callback_boundaries(cursor, true, work);
        assert!(cursor.next_with_work(&mut |_| Ok(())).unwrap().is_none());
    }
}

#[test]
fn emptiness_does_not_validate_or_consume_malformed_checked_and_fixed_children() {
    static BAD_FIXED: RecipeDefinition =
        RecipeDefinition::Named("Outer", &[RecipeDefinition::Argument(1)]);
    let at = at();
    let bad_function = Ty::Function(vec![], Box::new(Ty::Unit), 1 << 10);
    let outer = Ty::named("Outer", vec![bad_function]);
    for mut cursor in [
        arguments(TypeRecipe::checked(&outer, &[], &[], at)),
        arguments(TypeRecipe::fixed(
            &BAD_FIXED,
            &[],
            ShapeRoot::Nominal("Root"),
            at,
        )),
    ] {
        for _ in 0..3 {
            assert!(!cursor.is_empty_with_work(&mut |_| Ok(())).unwrap());
        }
        let child = cursor.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        let error = child.node_with_work(&mut |_| Ok(())).err().unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, at);
        assert!(cursor.is_empty_with_work(&mut |_| Ok(())).unwrap());
    }
}

#[test]
fn pattern_probe_leaves_malformed_child_validation_and_exact_refusal_to_fallback() {
    let at = at();
    // Syntactically balanced outer patterns can still contain a semantic
    // scalar-arity error. The probe cannot reinterpret or skip that child.
    let recipe = TypeRecipe::pattern("Outer<Int<Bool>,String>", &[], &[], at);
    let mut probed = arguments(recipe);
    let mut oracle = arguments(recipe);
    for _ in 0..3 {
        assert!(!probed.is_empty_with_work(&mut |_| Ok(())).unwrap());
    }
    let error = probed
        .next_with_work(&mut |_| Ok(()))
        .unwrap()
        .unwrap()
        .node_with_work(&mut |_| Ok(()))
        .err()
        .unwrap();
    let expected = oracle
        .next_with_work(&mut |_| Ok(()))
        .unwrap()
        .unwrap()
        .node_with_work(&mut |_| Ok(()))
        .err()
        .unwrap();
    assert_eq!(format!("{error:?}"), format!("{expected:?}"));
    assert_eq!(error.labels[0].span, at);
    inspect(probed, &[Ty::String], 8);
    // Malformed raw cursors cannot arise after the parser, but their empty
    // discriminator must not turn a next() refusal into apparent exhaustion.
    for body in [",Int", "Int>", "List<Int"] {
        let mut probed = RecipeArguments {
            values: Arguments::Pattern(pattern::Children::new(body, &[], &[], 1)),
            index: 0,
            at,
        };
        let mut oracle = RecipeArguments {
            values: probed.values,
            index: 0,
            at,
        };
        for _ in 0..3 {
            assert!(!probed.is_empty_with_work(&mut |_| Ok(())).unwrap());
        }
        let error = probed.next_with_work(&mut |_| Ok(())).err().unwrap();
        let expected = oracle.next_with_work(&mut |_| Ok(())).err().unwrap();
        assert_eq!(format!("{error:?}"), format!("{expected:?}"));
        assert_eq!(error.labels[0].span, at);
        assert!(!probed.is_empty_with_work(&mut |_| Ok(())).unwrap());
    }
}

#[test]
fn nonempty_fallback_callback_refusal_keeps_the_first_child_for_retry() {
    static FIXED: RecipeDefinition = RecipeDefinition::Named(
        "Pair",
        &[
            RecipeDefinition::Scalar(ShapeScalar::Int),
            RecipeDefinition::Scalar(ShapeScalar::Bool),
        ],
    );
    let at = at();
    let checked = Ty::named("Pair", vec![Ty::Int, Ty::Bool]);
    for cursor in [
        arguments(TypeRecipe::checked(&checked, &[], &[], at)),
        arguments(TypeRecipe::fixed(
            &FIXED,
            &[],
            ShapeRoot::Nominal("Root"),
            at,
        )),
        arguments(TypeRecipe::pattern("Pair<Int,Bool>", &[], &[], at)),
    ] {
        let copy = || RecipeArguments {
            values: cursor.values,
            index: cursor.index,
            at,
        };
        let mut work = 0;
        let expected = copy()
            .next_with_work(&mut |count| {
                work += count;
                Ok(())
            })
            .unwrap()
            .unwrap();
        assert_eq!(materialize(expected), Ty::Int);
        for maximum in [0, work - 1] {
            let mut retry = copy();
            assert!(!retry.is_empty_with_work(&mut |_| Ok(())).unwrap());
            let marker = invalid(at, "The original nonempty fallback callback refused.");
            let pointer = marker.message.as_ptr();
            let mut marker = Some(marker);
            let mut used = 0;
            let error = retry
                .next_with_work(&mut |count| {
                    used += count;
                    if used > maximum {
                        Err(marker.take().unwrap())
                    } else {
                        Ok(())
                    }
                })
                .err()
                .unwrap();
            assert_eq!(error.message.as_ptr(), pointer);
            assert_eq!(error.labels[0].span, at);
            inspect(
                retry,
                &[Ty::Int, Ty::Bool],
                match cursor.values {
                    Arguments::Pattern(_) => 8,
                    _ => 6,
                },
            );
        }
    }
}
