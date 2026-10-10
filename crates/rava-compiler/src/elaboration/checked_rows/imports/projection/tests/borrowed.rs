//! Independent ordinary projection remains the receiving comparison oracle.
use super::*;

#[allow(clippy::too_many_arguments)] // All exact inventory owners and ledgers are explicit in the fixture.
pub(super) fn exact_comparison(
    operation: &ReceivingProjection<'_, '_, '_>,
    value: &Ty,
    expected: &InlineType,
    owner: &SymbolKey,
    parameters: &[usize],
    at: Span,
    baseline: usize,
) {
    let mut budget = Budget::package(MAXIMUM, at, "borrowed receiving fixture bytes");
    budget.reserve(baseline).unwrap();
    let mut work = 0usize;
    assert!(
        operation
            .equal_with_work(
                value,
                expected,
                owner,
                parameters,
                at,
                &mut budget,
                &mut |n| {
                    work += n;
                    Ok(())
                }
            )
            .unwrap()
    );
    assert_eq!(
        budget.used(),
        baseline,
        "the comparison retains no owned output"
    );
    let workspace = super::super::borrowed::workspace_bytes();
    assert_eq!(budget.peak(), baseline + workspace);
    for allowance in [work, work - 1] {
        let refusal = Diagnostic::at("E_LIMIT", "R065", "receiving exact work", at);
        let pointer = refusal.message.as_ptr();
        let mut marker = Some(refusal);
        let mut remaining = allowance;
        let mut budget = Budget::package(MAXIMUM, at, "borrowed receiving fixture bytes");
        budget.reserve(baseline).unwrap();
        let result = operation.equal_with_work(
            value,
            expected,
            owner,
            parameters,
            at,
            &mut budget,
            &mut |count| {
                if count > remaining {
                    return Err(marker.take().unwrap());
                }
                remaining -= count;
                Ok(())
            },
        );
        if allowance == work {
            assert!(result.unwrap());
            assert_eq!(remaining, 0);
            assert_eq!(budget.used(), baseline);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.message.as_ptr(), pointer);
            assert_eq!(error.labels[0].span, at);
        }
    }
    assert!(baseline <= MAXIMUM - workspace);
    for shortage in [0, 1] {
        let mut budget = Budget::package(MAXIMUM, at, "borrowed receiving fixture bytes");
        budget.reserve(MAXIMUM - workspace + shortage).unwrap();
        let mut work = 0;
        let result = operation.equal_with_work(
            value,
            expected,
            owner,
            parameters,
            at,
            &mut budget,
            &mut |n| {
                work += n;
                Ok(())
            },
        );
        if shortage == 0 {
            assert!(result.unwrap());
            assert_eq!(budget.peak(), MAXIMUM);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert_eq!(error.labels[0].span, at);
            assert_eq!(work, 0, "workspace refusal precedes every type inspection");
        }
    }
}

fn compare_owned(
    operation: &ReceivingProjection<'_, '_, '_>,
    value: &Ty,
    expected: &InlineType,
    owner: &SymbolKey,
    parameters: &[usize],
    at: Span,
    retained: usize,
) -> Result<bool, Diagnostic> {
    let mut budget = Budget::package(MAXIMUM, at, "receiving mismatch fixture bytes");
    budget.reserve(retained)?;
    if operation.equal_with_work(
        value,
        expected,
        owner,
        parameters,
        at,
        &mut budget,
        &mut |_| Ok(()),
    )? {
        return Ok(true);
    }
    let owned =
        operation.project_with_work(value, owner, parameters, at, retained, &mut |_| Ok(()))?;
    Ok(owned.value() == expected)
}

#[test]
fn receiving_nominal_rule_function_and_rigid_mutations_preserve_owned_parity() {
    with_rows(|summary, _, source, retained| {
        let identity = function(summary, "identity");
        let origin = identity.source_origin.as_ref().unwrap();
        let rigids = fresh(summary);
        with_inventory(
            summary,
            &rigids,
            identity.span,
            retained,
            |context, retained| {
                let operation = context
                    .receiving_projection(identity.span, retained, &mut |_| Ok(()))
                    .unwrap();
                let ty = Ty::Function(
                    vec![
                        ("λ label".into(), identity.signature.result.clone()),
                        ("nominal".into(), Ty::named("Box", vec![Ty::Int])),
                    ],
                    Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
                    0xff,
                );
                let expected = export::concept_result(
                    &summary.checker,
                    &ty,
                    &origin.declaration,
                    &origin.rigids,
                    identity.span,
                )
                .unwrap();
                let parameters = [Ty::Rigid {
                    id: rigids[0].id,
                    name: Arc::clone(&rigids[0].name),
                }];
                let ids = [rigids[0].id];
                let retained = retained
                    + operation.metadata_bytes()
                    + size_of::<Ty>()
                    + ty_backing(&ty)
                    + size_of::<InlineType>()
                    + backing(&expected);
                let receiving = context
                    .rebind_with_work(
                        &expected,
                        &origin.declaration,
                        &parameters,
                        identity.span,
                        retained,
                        &mut |_| Ok(()),
                    )
                    .unwrap();
                let retained = retained + receiving.metadata_bytes();
                exact_comparison(
                    &operation,
                    receiving.value(),
                    &expected,
                    &origin.declaration,
                    &ids,
                    identity.span,
                    retained,
                );
                for change in 0..7 {
                    let mut wrong = expected.clone();
                    let InlineType::Function {
                        parameters,
                        result,
                        effects,
                    } = &mut wrong
                    else {
                        panic!("function");
                    };
                    let InlineType::Parameter { owner, ordinal } = &mut parameters[0].ty else {
                        panic!("parameter");
                    };
                    let InlineType::Validated {
                        rule, fingerprint, ..
                    } = result.as_mut()
                    else {
                        panic!("validation");
                    };
                    match change {
                        0 => owner.name.push("another declaration".into()),
                        1 => *ordinal += 1,
                        2 => rule.name.push("another rule".into()),
                        3 => fingerprint.replace_range(0..1, "f"),
                        4 => {
                            let InlineType::Named { opaque, .. } = &mut parameters[1].ty else {
                                panic!("nominal");
                            };
                            *opaque = !*opaque;
                        }
                        5 => parameters[0].label.push('λ'),
                        _ => effects.reverse(),
                    }
                    if change == 3 && wrong == expected {
                        let InlineType::Function { result, .. } = &mut wrong else {
                            unreachable!()
                        };
                        let InlineType::Validated { fingerprint, .. } = result.as_mut() else {
                            unreachable!()
                        };
                        fingerprint.replace_range(0..1, "0");
                    }
                    let mut budget =
                        Budget::package(MAXIMUM, identity.span, "receiving mutation fixture bytes");
                    let live = retained + size_of::<InlineType>() + backing(&wrong);
                    budget.reserve(live).unwrap();
                    assert!(
                        !operation
                            .equal_with_work(
                                receiving.value(),
                                &wrong,
                                &origin.declaration,
                                &ids,
                                identity.span,
                                &mut budget,
                                &mut |_| Ok(())
                            )
                            .unwrap()
                    );
                    let ordinary = operation
                        .project_with_work(
                            receiving.value(),
                            &origin.declaration,
                            &ids,
                            identity.span,
                            live,
                            &mut |_| Ok(()),
                        )
                        .unwrap();
                    assert_ne!(ordinary.value(), &wrong);
                    assert_eq!(ordinary.value(), &expected);
                }
                let rigid = Ty::Rigid {
                    id: rigids[0].id,
                    name: Arc::from("changed rigid"),
                };
                let form = export::concept_result(
                    &summary.checker,
                    &identity.signature.result,
                    &origin.declaration,
                    &origin.rigids,
                    identity.span,
                )
                .unwrap();
                let error = compare_owned(
                    &operation,
                    &rigid,
                    &form,
                    &origin.declaration,
                    &ids,
                    identity.span,
                    retained,
                )
                .err()
                .unwrap();
                assert_eq!(error.code, "E_METADATA");
                validate(&error, source);
            },
        );
    });
}

#[test]
fn every_core_resource_shape_retains_ordinary_receiving_arity_kind_and_opacity() {
    with_rows(|summary, _, _, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        with_inventory(summary, &[], answer.span, retained, |context, retained| {
            let operation = context
                .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                .unwrap();
            for (name, arity) in rava_core::resources::SHAPES
                .iter()
                .map(|shape| (shape.name, shape.generics.len()))
                .chain([
                    ("List", 1),
                    ("Set", 1),
                    ("Dictionary", 2),
                    ("Selector", 0),
                    ("Json", 0),
                    ("DataNode", 0),
                    ("Pair", 2),
                    ("Outcome", 2),
                ])
            {
                let ty = Ty::named(name, vec![Ty::Int; arity]);
                let form =
                    export::concept_result(&summary.checker, &ty, owner, &[], answer.span).unwrap();
                round_trip(
                    context,
                    &operation,
                    &form,
                    owner,
                    &[],
                    answer.span,
                    retained
                        + operation.metadata_bytes()
                        + size_of::<Ty>()
                        + ty_backing(&ty)
                        + size_of::<InlineType>()
                        + backing(&form),
                );
            }
        });
    });
}

#[test]
fn receiving_mismatch_fallback_retains_unresolved_depth_node_and_byte_diagnostics() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        with_inventory(summary, &[], answer.span, retained, |context, retained| {
            let operation = context
                .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                .unwrap();
            let expected =
                export::concept_result(&summary.checker, &Ty::Int, owner, &[], answer.span)
                    .unwrap();
            let mut deep = Ty::Int;
            for _ in 0..MAX_TYPE_DEPTH {
                deep = Ty::list(deep);
            }
            let mut parameters = Vec::new();
            for _ in 0..rava_core::MAX_PARAMETERS {
                let mut value = Ty::Int;
                for _ in 0..66 {
                    value = Ty::list(value);
                }
                parameters.push(("value".into(), value));
            }
            let wide = Ty::Function(parameters, Box::new(Ty::Unit), 0);
            let large = Ty::Function(vec![("λ".repeat(35_000), Ty::Int)], Box::new(Ty::Unit), 0);
            for value in [
                Ty::Var(0),
                deep,
                wide,
                large,
                Ty::named("unknown receiving", vec![]),
            ] {
                let live = retained
                    + operation.metadata_bytes()
                    + size_of::<InlineType>()
                    + backing(&expected)
                    + size_of::<Ty>()
                    + ty_backing(&value);
                let error =
                    compare_owned(&operation, &value, &expected, owner, &[], answer.span, live)
                        .err()
                        .unwrap();
                let ordinary = operation
                    .project_with_work(&value, owner, &[], answer.span, live, &mut |_| Ok(()))
                    .err()
                    .unwrap();
                assert_eq!(
                    (
                        error.code,
                        &error.message,
                        &error.labels,
                        &error.explanation
                    ),
                    (
                        ordinary.code,
                        &ordinary.message,
                        &ordinary.labels,
                        &ordinary.explanation
                    )
                );
                validate(&ordinary, source);
            }
        });
    });
}
