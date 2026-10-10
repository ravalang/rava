//! Ordinary canonical export is the independent equality oracle.
use super::*;
use crate::elaboration::checked_rows::{
    RowAuthorities, check_complete_row, index::CheckedRowIndex, test_support::*,
};
use crate::package::local::all_rows::schedule::RowSchedule;

const LOCAL: &str = "domain App\npublic type Box with any T has\n  item of T\npublic closed type Day has\n  ordinal of Int\nrule positive for Int =\n  it > 0\npublic alias Positive to Validated of Int by positive\npublic def identity with any T(value of T) ret T =\n  return value\npublic def make() ret Day =\n  return Day {ordinal: 42}\npublic def collect(from values of List of Int) ret List of Int =\n  return values\n";

fn local<T>(operation: impl FnOnce(&CheckedRowIndex<'_, '_>) -> T) -> T {
    let modules = modules(
        LOCAL,
        &LOCAL.replace("return value", "return value # alternative"),
    );
    let schedule = RowSchedule::new(&modules, 4096).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 4096)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let sources = [prepared.original()];
    let summary = prepared.check(&sources);
    let index = CheckedRowIndex::new(&summary, &originals, 1024 * 1024).unwrap();
    operation(&index)
}
fn member<'a>(index: &'a CheckedRowIndex<'_, '_>, name: &str) -> CheckedFunctionRef<'a> {
    index
        .functions()
        .find(|member| member.origin().declaration.name == [name])
        .unwrap()
}
fn oracle(member: CheckedFunctionRef<'_>, ty: &Ty) -> InlineType {
    let form = member
        .canonical_type(ty, member.function().span, 1024 * 1024)
        .unwrap();
    form.value().encoded_len(65_536).unwrap();
    form.value().clone()
}
fn parity(member: CheckedFunctionRef<'_>, ty: &Ty) {
    let expected = oracle(member, ty);
    let at = member.function().span;
    let mut steps = 0;
    assert!(
        equal(member, ty, Expected::Inline(&expected), at, &mut |n| {
            steps += n;
            Ok(())
        })
        .unwrap()
    );
    assert!(steps > 0);
    for allowance in [steps, steps - 1] {
        let refusal = Diagnostic::at("E_LIMIT", "R065", "exact borrowed comparison", at);
        let mut remaining = allowance;
        let result = equal(member, ty, Expected::Inline(&expected), at, &mut |n| {
            if n > remaining {
                return Err(refusal.clone());
            }
            remaining -= n;
            Ok(())
        });
        if allowance == steps {
            assert!(result.unwrap());
            assert_eq!(remaining, 0);
        } else {
            let error = result.err().unwrap();
            assert_eq!(error.code, refusal.code);
            assert_eq!(error.message, refusal.message);
            assert_eq!(error.labels, refusal.labels);
        }
    }
}

#[test]
fn borrowed_scalar_pairs_and_rule_bool_compare_complete_core_values() {
    local(|index| {
        let member = member(index, "make");
        let types = [
            Ty::Int,
            Ty::Number,
            Ty::String,
            Ty::Bool,
            Ty::Unit,
            Ty::Never,
        ];
        for ty in &types {
            for other in &types {
                let expected = oracle(member, other);
                assert_eq!(
                    equal(
                        member,
                        ty,
                        Expected::Inline(&expected),
                        member.function().span,
                        &mut |_| Ok(())
                    )
                    .unwrap(),
                    ty == other
                );
            }
            assert_eq!(
                equal(
                    member,
                    ty,
                    Expected::Bool,
                    member.function().span,
                    &mut |_| Ok(())
                )
                .unwrap(),
                ty == &Ty::Bool
            );
        }
    });
}

#[test]
fn complete_local_members_and_deep_generic_function_validated_shapes_match_oracle() {
    local(|index| {
        for member in index.functions() {
            for ty in member
                .function()
                .signature
                .parameters
                .iter()
                .map(|(_, ty)| ty)
                .chain(std::iter::once(&member.function().signature.result))
                .chain(
                    member
                        .function()
                        .signature
                        .constraints
                        .iter()
                        .map(|(ty, _)| ty),
                )
            {
                parity(member, ty);
            }
        }
        let generic = member(index, "identity");
        let rigid = generic.function().signature.result.clone();
        let mut nested = rigid;
        for _ in 0..24 {
            nested = Ty::named("Box", vec![Ty::list(nested)]);
        }
        let ty = Ty::Function(
            vec![("from \"\\é😸".into(), nested)],
            Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
            0xff,
        );
        parity(generic, &ty);
        let ordinal_ty = &generic.function().signature.result;
        assert_eq!(
            ordinal(
                generic,
                ordinal_ty,
                generic.function().span,
                &mut |_| Ok(())
            )
            .unwrap(),
            Some(0)
        );
        assert_eq!(
            ordinal(generic, &Ty::Int, generic.function().span, &mut |_| Ok(())).unwrap(),
            None
        );
        let form = oracle(member(index, "make"), &Ty::named("Day", vec![]));
        assert!(matches!(form, InlineType::Named { opaque: false, .. }));
        // Original Local comparison exposes the original complete closed type;
        // receiving access policy is checked by its separate projection.
        parity(member(index, "make"), &Ty::named("Day", vec![]));
    });
}

#[test]
fn complete_captured_standard_components_and_arguments_keep_exact_canonical_owners() {
    use crate::package::local::all_rows::standard::{ParsedStandard, StandardPlan, test_support};
    use crate::standard::StandardContext;
    let context = StandardContext::from_root("/absent-borrowed-canonical-standard");
    let modules = test_support::modules(&["Rava.Arguments", "Rava.String", "Rava.Codec"], &context);
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let (module, calls) = crate::package::resolve::standard::link(&plan, 4096).unwrap();
    let summary = check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        1024 * 1024,
    )
    .unwrap();
    let at = plan.sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(1024 * 1024, at).unwrap();
    let id = store.append_standard(summary, &plan, 1024 * 1024).unwrap();
    let summary = &store.retained_standard(&id, at).unwrap().summary;
    let receipt = store.metadata_bytes();
    let mut count = 0;
    let mut first = None;
    for body in summary.checker.functions.iter().flatten() {
        let Some(origin) = &body.source_origin else {
            continue;
        };
        let handle = store
            .standard_function(
                &id,
                &origin.declaration,
                origin.derivation,
                body.span,
                1024 * 1024,
            )
            .unwrap()
            .unwrap();
        let member = store.function(&handle, body.span).unwrap();
        first.get_or_insert(member);
        for ty in body
            .signature
            .parameters
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(&body.signature.result))
            .chain(body.signature.constraints.iter().map(|(ty, _)| ty))
        {
            parity(member, ty);
            count += 1;
        }
    }
    assert!(count > 30);
    let member = first.unwrap();
    let arguments = Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![]);
    let form = oracle(member, &arguments);
    assert!(
        matches!(form, InlineType::Named { ref declaration, ref arguments, opaque: true }
        if declaration.kind == SymbolKind::Alias && declaration.name == ["Arguments"]
            && matches!(declaration.module, ModuleIdentity::Standard { .. }) && arguments.is_empty())
    );
    parity(member, &arguments);
    assert_eq!(store.metadata_bytes(), receipt);
}

#[test]
fn owners_ordinals_keys_fingerprints_labels_effects_and_opacity_match_full_value_equality() {
    local(|index| {
        let generic = member(index, "identity");
        let ty = Ty::Function(
            vec![(
                "from".into(),
                Ty::named("Box", vec![generic.function().signature.result.clone()]),
            )],
            Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
            0xff,
        );
        let expected = oracle(generic, &ty);
        for change in 0..8 {
            let mut wrong = expected.clone();
            let InlineType::Function {
                parameters,
                result,
                effects,
            } = &mut wrong
            else {
                panic!("function");
            };
            let parameter = &mut parameters[0];
            let InlineType::Named {
                declaration,
                arguments,
                opaque,
            } = &mut parameter.ty
            else {
                panic!("Box");
            };
            match change {
                0 => parameter.label = "value".into(),
                1 => {
                    declaration.module = ModuleIdentity::Core {
                        catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                    }
                }
                2 => *opaque = true,
                3 | 4 => {
                    let InlineType::Parameter { owner, ordinal } = &mut arguments[0] else {
                        panic!("generic");
                    };
                    if change == 3 {
                        owner.name[0] = "other".into();
                    } else {
                        *ordinal += 1;
                    }
                }
                5 | 6 => {
                    let InlineType::Validated {
                        rule, fingerprint, ..
                    } = result.as_mut()
                    else {
                        panic!("Validated");
                    };
                    if change == 5 {
                        rule.name[0] = "another rule".into();
                    } else {
                        *fingerprint = "0".repeat(64);
                    }
                }
                _ => {
                    effects.pop();
                }
            }
            assert_ne!(expected, wrong);
            assert!(
                !equal(
                    generic,
                    &ty,
                    Expected::Inline(&wrong),
                    generic.function().span,
                    &mut |_| Ok(())
                )
                .unwrap()
            );
        }
    });
}

#[test]
fn all_core_shape_kind_and_private_carrier_values_match_existing_projector() {
    local(|index| {
        let member = member(index, "make");
        for shape in rava_core::resources::SHAPES {
            let ty = Ty::named(shape.name, vec![Ty::Int; shape.generics.len()]);
            parity(member, &ty);
        }
        for (name, arity) in [
            ("List", 1),
            ("Set", 1),
            ("Dictionary", 2),
            ("Selector", 0),
            ("Json", 0),
            ("DataNode", 0),
            ("Pair", 2),
            ("Outcome", 2),
        ] {
            let ty = Ty::named(name, vec![Ty::Int; arity]);
            parity(member, &ty);
        }
    });
}

#[test]
fn retained_variable_chains_and_original_expanded_depth_keep_finite_bounds() {
    let source = snapshot(
        "borrowed-variable.rava",
        "def main() ret Int =\n  return 0\n",
    );
    let module = crate::elaboration::ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    let at = source.span(0..0).unwrap();
    let owner = SymbolKey {
        module: ModuleIdentity::Standalone { domain: None },
        kind: SymbolKind::Function,
        name: vec!["main".into()],
    };
    let unknown = checker.solver.fresh(at).unwrap();
    let expected = export::concept_result(&checker, &Ty::Int, &owner, &[], at).unwrap();
    assert!(
        !compare(
            &checker,
            &owner,
            &[],
            &unknown,
            Expected::Inline(&expected),
            at,
            &mut |_| Ok(())
        )
        .unwrap()
    );
    checker.solver.unify(&unknown, &Ty::Int, at).unwrap();
    assert!(
        compare(
            &checker,
            &owner,
            &[],
            &unknown,
            Expected::Inline(&expected),
            at,
            &mut |_| Ok(())
        )
        .unwrap()
    );
    let root = checker.solver.fresh(at).unwrap();
    let mut current = root.clone();
    for _ in 0..8 {
        let next = checker.solver.fresh(at).unwrap();
        checker
            .solver
            .unify(&current, &Ty::list(next.clone()), at)
            .unwrap();
        current = next;
    }
    checker.solver.unify(&current, &Ty::Int, at).unwrap();
    let expected = export::concept_result(&checker, &root, &owner, &[], at).unwrap();
    assert!(
        compare(
            &checker,
            &owner,
            &[],
            &root,
            Expected::Inline(&expected),
            at,
            &mut |_| Ok(())
        )
        .unwrap()
    );
    let mut ty = Ty::Int;
    let mut form = export::concept_result(&checker, &Ty::Int, &owner, &[], at).unwrap();
    let list = export::concept_result(&checker, &Ty::list(Ty::Int), &owner, &[], at).unwrap();
    let InlineType::Named { declaration, .. } = list else {
        panic!("List");
    };
    for _ in 0..MAX_TYPE_DEPTH {
        ty = Ty::list(ty);
        form = InlineType::Named {
            declaration: declaration.clone(),
            arguments: vec![form],
            opaque: false,
        };
    }
    let error = compare(
        &checker,
        &owner,
        &[],
        &ty,
        Expected::Inline(&form),
        at,
        &mut |_| Ok(()),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|label| label.span == at));
    error.explanation.as_ref().unwrap().validate().unwrap();
    for variables in [
        vec![Some(Ty::Var(0))],
        vec![Some(Ty::Var(1)), Some(Ty::Var(0))],
        vec![Some(Ty::list(Ty::Var(0)))],
    ] {
        checker.solver.set_retained_variables_for_test(variables);
        // A list occurrence cycle uses a matching finite prefix so the
        // borrowed visit reaches the original expanded bound before fallback.
        let form = if matches!(
            checker.solver.retained_variables()[0],
            Some(Ty::Named(_, _))
        ) {
            let mut form =
                export::concept_result(&Checker::new(&module).unwrap(), &Ty::Int, &owner, &[], at)
                    .unwrap();
            for _ in 0..MAX_TYPE_DEPTH {
                form = InlineType::Named {
                    declaration: declaration.clone(),
                    arguments: vec![form],
                    opaque: false,
                };
            }
            form
        } else {
            export::concept_result(&Checker::new(&module).unwrap(), &Ty::Int, &owner, &[], at)
                .unwrap()
        };
        let error = compare(
            &checker,
            &owner,
            &[],
            &Ty::Var(0),
            Expected::Inline(&form),
            at,
            &mut |_| Ok(()),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert!(error.labels.iter().any(|label| label.span == at));
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}

#[test]
fn expanded_variable_occurrences_keep_node_cap_with_an_admitted_canonical_form() {
    let source = snapshot("borrowed-nodes.rava", "def main() ret Int =\n  return 0\n");
    let module = crate::elaboration::ast::parse(&source).unwrap();
    let mut checker = Checker::new(&module).unwrap();
    let at = source.span(0..0).unwrap();
    let owner = SymbolKey {
        module: ModuleIdentity::Standalone { domain: None },
        kind: SymbolKind::Function,
        name: vec!["main".into()],
    };
    let mut variables = (1..=64).map(|id| Some(Ty::Var(id))).collect::<Vec<_>>();
    variables.push(Some(Ty::Int));
    checker.solver.set_retained_variables_for_test(variables);
    let parameters = (0..256)
        .map(|index| (format!("value{index}"), Ty::Int))
        .collect::<Vec<_>>();
    let concrete = Ty::Function(parameters.clone(), Box::new(Ty::Int), 0);
    let expected = export::concept_result(&checker, &concrete, &owner, &[], at).unwrap();
    expected.encoded_len(65_536).unwrap();
    let ty = Ty::Function(
        parameters
            .into_iter()
            .map(|(label, _)| (label, Ty::Var(0)))
            .collect(),
        Box::new(Ty::Int),
        0,
    );
    let error = compare(
        &checker,
        &owner,
        &[],
        &ty,
        Expected::Inline(&expected),
        at,
        &mut |_| Ok(()),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "E_LIMIT");
    assert!(error.labels.iter().any(|label| label.span == at));
    assert!(error.explanation.as_ref().unwrap().facts.iter().any(|fact| {
        matches!(&fact.value, rava_source::diagnostic::FactValue::Budget { name, .. } if name == "expanded type nodes")
    }));
    error.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn mismatch_enters_the_unchanged_original_projector_and_preserves_its_span() {
    local(|index| {
        let member = member(index, "make");
        let at = member.function().span;
        let expected = oracle(member, &Ty::Int);
        for ty in [
            Ty::named("unknown original", vec![]),
            Ty::Var(usize::MAX),
            Ty::named("$Validated:positive", vec![]),
        ] {
            let mut budget = Budget::package(MAXIMUM, at, "borrowed fallback fixture bytes");
            budget
                .reserve(1024 * 1024 + super::super::workspace_bytes())
                .unwrap();
            let result = project_equal(
                &ty,
                Expected::Inline(&expected),
                at,
                &mut budget,
                &mut |_| Ok(()),
                &mut |ty, expected, at, _, charge| super::equal(member, ty, expected, at, charge),
                &mut |ty, at, retained, charge| {
                    member
                        .canonical_type_with_work(ty, at, retained, charge)
                        .map(Form::Original)
                },
            );
            let error = result.err().unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert!(error.labels.iter().any(|label| label.span == at));
        }
        let too_large = Ty::Function(
            vec![("original label".repeat(6000), Ty::Int)],
            Box::new(Ty::Int),
            0,
        );
        let mut budget = Budget::package(MAXIMUM, at, "borrowed fallback fixture bytes");
        budget
            .reserve(1024 * 1024 + super::super::workspace_bytes())
            .unwrap();
        let error = project_equal(
            &too_large,
            Expected::Inline(&expected),
            at,
            &mut budget,
            &mut |_| Ok(()),
            &mut |ty, expected, at, _, charge| super::equal(member, ty, expected, at, charge),
            &mut |ty, at, retained, charge| {
                member
                    .canonical_type_with_work(ty, at, retained, charge)
                    .map(Form::Original)
            },
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert!(error.labels.iter().any(|label| label.span == at));
        error.explanation.as_ref().unwrap().validate().unwrap();
    });
}
