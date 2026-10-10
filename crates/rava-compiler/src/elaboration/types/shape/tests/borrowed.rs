use super::*;
use crate::package::interface::admission::Budget;
use rava_source::identity::{ModuleIdentity, SymbolKind};

fn same_shape(ordinary: SemanticShape<'_>, borrowed: SemanticShape<'_>) {
    assert_eq!(borrowed.kind(), ordinary.kind());
    assert_eq!(borrowed.catalog_name(), ordinary.catalog_name());
    assert_eq!(borrowed.source_private(), ordinary.source_private());
    assert_eq!(borrowed.representation(), ordinary.representation());
    assert_eq!(borrowed.construction(), ordinary.construction());
    assert_eq!(borrowed.parameters(), ordinary.parameters());
    assert_eq!(borrowed.arguments(), ordinary.arguments());
    assert!(borrowed.arguments().is_empty());
    match (ordinary.declaration(), borrowed.declaration()) {
        (Some(a), Some(b)) => assert!(std::ptr::eq(a, b)),
        (None, None) => {}
        _ => panic!("borrowed root changed its checked declaration"),
    }
    match (ordinary.resource(), borrowed.resource()) {
        (Some(a), Some(b)) => assert!(std::ptr::eq(a, b)),
        (None, None) => {}
        _ => panic!("borrowed root changed its resource authority"),
    }
    match (ordinary.validation_rule(), borrowed.validation_rule()) {
        (Some(a), Some(b)) => {
            assert!(std::ptr::eq(a.subject(), b.subject()));
            assert!(std::ptr::eq(a.fingerprint(), b.fingerprint()));
            assert_eq!(a.span(), b.span());
            assert_eq!(a.declaration(), b.declaration());
        }
        (None, None) => {}
        _ => panic!("borrowed root changed its validation authority"),
    }
    assert_eq!(
        materialize(borrowed.recipe()),
        materialize(ordinary.recipe())
    );
    let mut ordinary = ordinary.members();
    let mut borrowed = borrowed.members();
    loop {
        match (
            ordinary.next_with_work(&mut |_| Ok(())).unwrap(),
            borrowed.next_with_work(&mut |_| Ok(())).unwrap(),
        ) {
            (Some(a), Some(b)) => {
                assert!(std::ptr::eq(a.name(), b.name()));
                assert_eq!(a.span(), b.span());
                assert_eq!(a.modifier(), b.modifier());
                assert_eq!(a.access(), b.access());
                assert_eq!(a.recipe().map(materialize), b.recipe().map(materialize));
            }
            (None, None) => break,
            _ => panic!("borrowed root changed its member inventory or order"),
        }
    }
    assert!(borrowed.next_with_work(&mut |_| Ok(())).unwrap().is_none());
}

fn compare(view: checked_rows::CheckedRowView<'_, '_>, name: &str, at: Span) {
    let ty = Ty::named(name, vec![]);
    let mut ordinary_work = 0;
    let ordinary = semantic_shape_with_work(view, &ty, at, &mut |count| {
        ordinary_work += count;
        Ok(())
    })
    .unwrap();
    let mut borrowed_work = 0;
    let borrowed =
        semantic_shape_root_with_work(view, ShapeRoot::Nominal(name), at, &mut |count| {
            borrowed_work += count;
            Ok(())
        })
        .unwrap();
    assert!(borrowed_work > 0);
    assert_eq!(borrowed_work, ordinary_work);
    let RecipeNode::Named {
        name: retained,
        arguments,
    } = borrowed.recipe().node_with_work(&mut |_| Ok(())).unwrap()
    else {
        panic!("the borrowed root keeps its original nominal spelling")
    };
    assert!(std::ptr::eq(retained, name));
    assert!(arguments.is_empty_with_work(&mut |_| Ok(())).unwrap());
    same_shape(ordinary, borrowed);
}

fn same_refusal(view: checked_rows::CheckedRowView<'_, '_>, name: &str, at: Span) {
    let ty = Ty::named(name, vec![]);
    let ordinary = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(()))
        .err()
        .unwrap();
    let borrowed =
        semantic_shape_root_with_work(view, ShapeRoot::Nominal(name), at, &mut |_| Ok(()))
            .err()
            .unwrap();
    assert_eq!(format!("{borrowed:?}"), format!("{ordinary:?}"), "{name}");
    assert_eq!(borrowed.code, "E_METADATA", "{name}");
    assert_eq!(borrowed.labels[0].span, at, "{name}");
    borrowed.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn every_zero_argument_provider_matches_owned_nominal_heads_members_and_authority() {
    checked("domain App\n", |checker, source| {
        let view = checked_rows::CheckedRowView::new(checker);
        let at = source.span(1..7).unwrap();
        for inventory in [
            basic::SHAPES,
            tree::SEMANTIC_SHAPES,
            narrative::SEMANTIC_SHAPES,
        ] {
            let mut count = 0;
            for shape in inventory.iter().filter(|shape| shape.arity == 0) {
                compare(view, shape.name, at);
                count += 1;
            }
            assert!(count > 0, "every fixed provider participates");
        }
        let mut resources = 0;
        for shape in crate::elaboration::resources::semantic_shapes()
            .iter()
            .filter(|shape| shape.generics.is_empty())
        {
            compare(view, shape.name, at);
            resources += 1;
        }
        assert!(resources > 0);
        compare(view, "Nat", at);
    });
}

#[test]
fn borrowed_zero_arguments_keep_unknown_validated_kernel_and_all_catalog_arity_guards() {
    checked("domain App\n", |checker, source| {
        let view = checked_rows::CheckedRowView::new(checker);
        let at = source.span(1..7).unwrap();
        for name in [
            "absent-λ",
            "",
            "$Validated:absent",
            crate::standard_intrinsics::ARGUMENTS_KERNEL,
        ] {
            same_refusal(view, name, at);
        }
        for inventory in [
            basic::SHAPES,
            tree::SEMANTIC_SHAPES,
            narrative::SEMANTIC_SHAPES,
        ] {
            for shape in inventory.iter().filter(|shape| shape.arity != 0) {
                same_refusal(view, shape.name, at);
            }
        }
        for shape in crate::elaboration::resources::semantic_shapes()
            .iter()
            .filter(|shape| !shape.generics.is_empty())
        {
            same_refusal(view, shape.name, at);
        }
    });
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let checker = view.checker();
        let generic = checker
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["Box"])
            .unwrap()
            .0;
        same_refusal(view, generic, at);
        let rule = checker.rules.keys().next().unwrap();
        same_refusal(view, &format!("$Validated:{rule}"), at);
    });
}

#[test]
fn borrowed_checked_heads_keep_original_members_and_same_spelling_precedence() {
    let text = format!(
        "{}type ZeroChoice is either\n  Ready\n  or More with Int\n",
        super::authority::RECORDS
    );
    local(&text, |view, source, _| {
        let at = source.span(1..7).unwrap();
        for (name, concept) in &view.checker().concepts {
            if concept.parameters.is_empty() {
                compare(view, name, at);
            }
        }
        let mut checker = view.checker().clone();
        let name = checker
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["PrivateCarrier"])
            .unwrap()
            .0
            .clone();
        let original = checker.concepts.remove(&name).unwrap();
        let origin = checker
            .standard_intrinsics
            .declarations
            .remove(&name)
            .unwrap();
        checker.concepts.insert("Cell".into(), original);
        checker
            .standard_intrinsics
            .declarations
            .insert("Cell".into(), origin);
        let view = checked_rows::CheckedRowView::new(&checker);
        compare(view, "Cell", at);
        let shape =
            semantic_shape_root_with_work(view, ShapeRoot::Nominal("Cell"), at, &mut |_| Ok(()))
                .unwrap();
        assert_eq!(shape.kind(), ShapeKind::Record);
        assert!(shape.resource().is_none());
        assert_eq!(shape.declaration().unwrap().name, ["PrivateCarrier"]);
        let member = shape
            .members()
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert!(source.slice(member.span()).unwrap().contains("value"));
        assert_eq!(source.slice(member.modifier().unwrap()).unwrap(), "private");
        assert_eq!(member.access(), MemberAccess::Owner);
        checker.concepts.remove("Cell");
        same_refusal(checked_rows::CheckedRowView::new(&checker), "Cell", at);
        // Even a complete static zero-argument record cannot fill in an
        // incomplete source declaration that has the same receiving spelling.
        let declaration = checker.declarations.remove(&name).unwrap();
        checker.declarations.insert("Index".into(), declaration);
        same_refusal(checked_rows::CheckedRowView::new(&checker), "Index", at);
    });
}

#[test]
fn borrowed_checked_and_imported_heads_reject_changed_original_owner_span_and_kind() {
    use checked_rows::headers::ImportedNominal;
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let checker = view.checker();
        let name = checker
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["PrivateCarrier"])
            .unwrap()
            .0
            .clone();
        for mutation in 0..3 {
            let mut changed = checker.clone();
            let concept = changed.concepts.get_mut(&name).unwrap();
            match mutation {
                0 => concept.declaration_span = at,
                1 => concept.declaration.kind = SymbolKind::Variant,
                _ => {
                    concept.declaration.module = ModuleIdentity::Project {
                        domain: "App".into(),
                    }
                }
            }
            same_refusal(checked_rows::CheckedRowView::new(&changed), &name, at);
        }
        let mut checker = checker.clone();
        let concept = checker.concepts.remove(&name).unwrap();
        let Declaration::Record(declaration) = checker.declarations.remove(&name).unwrap() else {
            unreachable!()
        };
        let public = checker.standard_intrinsics.declarations[&name].public;
        checker
            .imported_headers
            .nominals
            .push(ImportedNominal::from_checked_monomorphic_for_test(
                concept,
                name.clone(),
                public,
                declaration.name_span,
            ));
        compare(checked_rows::CheckedRowView::new(&checker), &name, at);
        for mutation in 0..5 {
            let mut changed = checker.clone();
            match mutation {
                0 => {
                    changed.imported_headers.nominals[0]
                        .concept
                        .declaration_span = at
                }
                1 => {
                    changed.imported_headers.nominals[0]
                        .concept
                        .declaration
                        .kind = SymbolKind::Variant
                }
                2 => {
                    changed.imported_headers.nominals[0]
                        .concept
                        .declaration
                        .module = ModuleIdentity::Project {
                        domain: "App".into(),
                    }
                }
                3 => changed.standard_intrinsics.source_ownership = None,
                _ => {
                    changed.standard_intrinsics.declarations.remove(&name);
                }
            }
            same_refusal(checked_rows::CheckedRowView::new(&changed), &name, at);
        }
    });
}

#[test]
fn borrowed_standard_and_kernel_heads_keep_exact_original_authority() {
    use crate::package::local::all_rows::standard::test_support as support;
    let package = support::ordinary(&["Rava.Arguments", "Rava.String"]);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.check_all().unwrap();
    let (name, concept) = checker
        .concepts
        .iter()
        .find(|(_, concept)| concept.declaration.name == ["ScalarRange"])
        .unwrap();
    let at = concept.declaration_span;
    let view = checked_rows::CheckedRowView::new(&checker);
    compare(view, name, at);
    let kernel = crate::standard_intrinsics::ARGUMENTS_KERNEL;
    compare(view, kernel, at);
    let shape =
        semantic_shape_root_with_work(view, ShapeRoot::Nominal(kernel), at, &mut |_| Ok(()))
            .unwrap();
    assert_eq!(shape.kind(), ShapeKind::Opaque);
    assert!(shape.resource().is_none());
    for mutation in 0..4 {
        let mut changed = checker.clone();
        match mutation {
            0 => {
                changed
                    .standard_intrinsics
                    .declarations
                    .get_mut(kernel)
                    .unwrap()
                    .key
                    .module = ModuleIdentity::Project {
                    domain: "Rava.Arguments".into(),
                }
            }
            1 => {
                changed
                    .standard_intrinsics
                    .declarations
                    .get_mut(kernel)
                    .unwrap()
                    .public = true
            }
            2 => changed.standard_intrinsics.source_ownership = None,
            _ => {
                changed.standard_intrinsics.declarations.remove(kernel);
            }
        }
        same_refusal(checked_rows::CheckedRowView::new(&changed), kernel, at);
    }
}

#[test]
fn fixed_recursive_roots_reconstruct_borrowed_names_and_preserve_list_actuals() {
    checked("domain App\n", |checker, source| {
        let at = source.span(1..7).unwrap();
        let name = String::from("Text");
        let root = TypeRecipe::fixed(&RecipeDefinition::Root, &[], ShapeRoot::Nominal(&name), at);
        let RecipeNode::Named {
            name: retained,
            mut arguments,
        } = root.node_with_work(&mut |_| Ok(())).unwrap()
        else {
            panic!()
        };
        assert!(std::ptr::eq(retained, name.as_str()));
        assert!(arguments.is_empty_with_work(&mut |_| Ok(())).unwrap());
        assert!(arguments.next_with_work(&mut |_| Ok(())).unwrap().is_none());
        assert_eq!(materialize(root), Ty::named(&name, vec![]));
        let function = Ty::Function(vec![("input".into(), Ty::String)], Box::new(Ty::Int), 0);
        assert_eq!(
            materialize(TypeRecipe::fixed(
                &RecipeDefinition::Root,
                &[],
                ShapeRoot::Type(&function),
                at
            )),
            function,
        );
        let actual = Ty::named("Option", vec![Ty::String]);
        let list = Ty::named("List", vec![actual.clone()]);
        let view = checked_rows::CheckedRowView::new(checker);
        let shape =
            semantic_shape_root_with_work(view, ShapeRoot::Type(&list), at, &mut |_| Ok(()))
                .unwrap();
        let mut members = shape.members();
        assert!(
            members
                .next_with_work(&mut |_| Ok(()))
                .unwrap()
                .unwrap()
                .recipe()
                .is_none()
        );
        let cons = members
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap()
            .recipe()
            .unwrap();
        assert_eq!(
            materialize(cons),
            Ty::named("Pair", vec![actual, list.clone()])
        );
        let RecipeNode::Named { mut arguments, .. } = cons.node_with_work(&mut |_| Ok(())).unwrap()
        else {
            panic!()
        };
        assert!(!arguments.is_empty_with_work(&mut |_| Ok(())).unwrap());
        arguments.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        let recursive = arguments.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        let RecipeNode::Named {
            name,
            mut arguments,
        } = recursive.node_with_work(&mut |_| Ok(())).unwrap()
        else {
            panic!()
        };
        let Ty::Named(original_name, actuals) = &list else {
            unreachable!()
        };
        assert!(std::ptr::eq(name, original_name.as_str()));
        let first = arguments.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        assert_eq!(materialize(first), actuals[0]);
        assert!(arguments.is_empty_with_work(&mut |_| Ok(())).unwrap());
    });
}

fn inspect_borrowed(
    view: checked_rows::CheckedRowView<'_, '_>,
    name: &str,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    fn visit(
        recipe: TypeRecipe<'_>,
        charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        match recipe.node_with_work(charge)? {
            RecipeNode::Named { mut arguments, .. } => {
                let empty = arguments.is_empty_with_work(charge)?;
                let mut seen = false;
                while let Some(child) = arguments.next_with_work(charge)? {
                    seen = true;
                    visit(child, charge)?;
                }
                assert_eq!(empty, !seen);
            }
            RecipeNode::Function {
                mut parameters,
                result,
                ..
            } => {
                while let Some((_, child)) = parameters.next_with_work(charge)? {
                    visit(child, charge)?;
                }
                visit(result, charge)?;
            }
            _ => {}
        }
        Ok(())
    }
    let shape = semantic_shape_root_with_work(view, ShapeRoot::Nominal(name), at, charge)?;
    visit(shape.recipe(), charge)?;
    let mut members = shape.members();
    while let Some(member) = members.next_with_work(charge)? {
        if let Some(recipe) = member.recipe() {
            visit(recipe, charge)?;
        }
    }
    Ok(())
}

#[test]
fn borrowed_complete_queries_keep_exact_work_and_nonzero_workspace_boundaries() {
    local(super::authority::RECORDS, |view, source, baseline| {
        let at = source.span(1..7).unwrap();
        let checked_name = view
            .checker()
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["PrivateCarrier"])
            .unwrap()
            .0;
        for name in [checked_name.as_str(), "Text", "DataNode", "Concern", "Nat"] {
            let mut measured = 713;
            inspect_borrowed(view, name, at, &mut |count| {
                measured += count;
                Ok(())
            })
            .unwrap();
            assert!(measured > 713);
            for maximum in [measured, measured - 1] {
                let mut used = 713;
                let result = inspect_borrowed(view, name, at, &mut |count| {
                    used += count;
                    if used > maximum {
                        Err(type_diagnostics::limit(
                            "borrowed shape steps",
                            maximum,
                            used,
                            "R058",
                            at,
                        ))
                    } else {
                        Ok(())
                    }
                });
                if maximum == measured {
                    result.unwrap();
                    assert_eq!(used, measured);
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, "E_LIMIT");
                    assert_eq!(error.labels[0].span, at);
                    assert!(used > maximum);
                    error.explanation.as_ref().unwrap().validate().unwrap();
                }
                compare(view, name, at);
            }
        }
        let input = baseline + size_of::<ShapeRoot<'_>>();
        let query = shape_query_workspace_bytes();
        let retained = size_of::<SemanticShape<'_>>()
            + size_of::<ShapeMembers<'_>>()
            + size_of::<Option<ShapeMember<'_>>>()
            + size_of::<TypeRecipe<'_>>();
        let traversal = retained + shape_recipe_workspace_bytes();
        let total = input + query.max(traversal);
        assert!(baseline > 0 && query > size_of::<ShapeRoot<'_>>());
        let mut exact = Budget::new(total, at);
        exact.reserve(input).unwrap();
        exact.reserve(query).unwrap();
        let shape =
            semantic_shape_root_with_work(view, ShapeRoot::Nominal(checked_name), at, &mut |_| {
                Ok(())
            })
            .unwrap();
        exact.release(query);
        exact.reserve(traversal).unwrap();
        materialize(shape.recipe());
        assert_eq!(exact.peak(), total);
        let mut short = Budget::new(total - 1, at);
        short.reserve(input).unwrap();
        let error = match short.reserve(query) {
            Err(error) => error,
            Ok(()) => {
                short.release(query);
                short.reserve(traversal).unwrap_err()
            }
        };
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, at);
        let explanation = error.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value,
            rava_source::diagnostic::FactValue::Budget {
                name,
                maximum: Some(maximum),
                observed: Some(observed),
            } if name == "resolved interface metadata bytes"
                && *maximum == (total - 1) as u64 && *observed == total as u64
        )));
        compare(view, checked_name, at);
    });
}
