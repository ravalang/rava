use super::*;
use crate::package::interface::admission::Budget;

const LIMIT: usize = 100_000;
struct Meter {
    used: usize,
    maximum: usize,
    at: Span,
}
impl Meter {
    fn charge(&mut self, count: usize) -> Result<(), Diagnostic> {
        self.used = self.used.saturating_add(count);
        if self.used > self.maximum {
            return Err(type_diagnostics::limit(
                "task shape work",
                self.maximum,
                self.used,
                "R058",
                self.at,
            ));
        }
        Ok(())
    }
}
fn visit(
    recipe: TypeRecipe<'_>,
    at: Span,
    charge: &mut dyn FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    match recipe.node_with_work(charge)? {
        RecipeNode::Named { mut arguments, .. } => {
            while let Some(argument) = arguments.next_with_work(charge)? {
                visit(argument, at, charge)?;
            }
        }
        RecipeNode::Function {
            mut parameters,
            result,
            ..
        } => {
            while let Some((_, parameter)) = parameters.next_with_work(charge)? {
                visit(parameter, at, charge)?;
            }
            visit(result, at, charge)?;
        }
        RecipeNode::Argument { value, .. } => {
            visit(TypeRecipe::checked(value, &[], &[], at), at, charge)?
        }
        _ => {}
    }
    Ok(())
}
fn inspect(
    view: checked_rows::CheckedRowView<'_, '_>,
    ty: &Ty,
    at: Span,
    meter: &mut Meter,
) -> Result<(), Diagnostic> {
    let mut charge = |count| meter.charge(count);
    let shape = semantic_shape_with_work(view, ty, at, &mut charge)?;
    let mut members = shape.members();
    while let Some(member) = members.next_with_work(&mut charge)? {
        if let Some(recipe) = member.recipe() {
            visit(recipe, at, &mut charge)?;
        }
    }
    Ok(())
}

#[test]
fn complete_local_shape_uses_one_existing_cursor_at_exact_and_one_step_short_work() {
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(0..0).unwrap();
        let checker = view.checker();
        let name = checker
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["Box"])
            .unwrap()
            .0;
        let ty = Ty::named(name, vec![Ty::Int, Ty::String]);
        let before = checker.fields(&ty, at).unwrap();
        let mut measured = Meter {
            used: 713,
            maximum: LIMIT,
            at,
        };
        inspect(view, &ty, at, &mut measured).unwrap();
        let work = measured.used - 713;
        assert!(work > 0 && work < LIMIT - 713);
        for _ in 0..2 {
            let mut exact = Meter {
                used: LIMIT - work,
                maximum: LIMIT,
                at,
            };
            inspect(view, &ty, at, &mut exact).unwrap();
            assert_eq!(exact.used, LIMIT);
            let mut short = Meter {
                used: LIMIT - work + 1,
                maximum: LIMIT,
                at,
            };
            let error = inspect(view, &ty, at, &mut short).unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(short.used > LIMIT);
            assert_eq!(error.labels[0].span, at);
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!(checker.fields(&ty, at).unwrap(), before);
        }
    });
}

#[test]
fn reported_query_and_recipe_workspace_stay_in_the_full_nonzero_caller_baseline() {
    local(super::authority::RECORDS, |view, source, baseline| {
        let at = source.span(0..0).unwrap();
        let checker = view.checker();
        let (name, concept) = checker
            .concepts
            .iter()
            .find(|(_, concept)| concept.declaration.name == ["Box"])
            .unwrap();
        let mut owned_name = String::with_capacity(name.len() + 43);
        owned_name.push_str(name);
        let mut owned_arguments = Vec::with_capacity(11);
        owned_arguments.extend([Ty::Int, Ty::String]);
        let ty = Ty::Named(owned_name, owned_arguments);
        let Ty::Named(name, arguments) = &ty else {
            unreachable!()
        };
        assert!(name.capacity() > name.len() && arguments.capacity() > arguments.len());
        let input =
            baseline + size_of::<Ty>() + name.capacity() + arguments.capacity() * size_of::<Ty>();
        let query = shape_query_workspace_bytes();
        let recipe = shape_recipe_workspace_bytes();
        let retained_frames = size_of::<SemanticShape<'_>>()
            + size_of::<ShapeMembers<'_>>()
            + size_of::<Option<ShapeMember<'_>>>()
            + size_of::<TypeRecipe<'_>>();
        let complete = input + query.max(retained_frames + recipe);
        assert!(query > size_of::<SemanticShape<'_>>() && recipe > size_of::<TypeRecipe<'_>>());
        for _ in 0..2 {
            let mut budget = Budget::new(complete, at);
            budget.reserve(input).unwrap();
            budget.reserve(query).unwrap();
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            assert!(std::ptr::eq(
                shape.declaration().unwrap(),
                &concept.declaration
            ));
            budget.release(query);
            budget.reserve(retained_frames + recipe).unwrap();
            let mut cursor = shape.members();
            while let Some(member) = cursor.next_with_work(&mut |_| Ok(())).unwrap() {
                materialize(member.recipe().unwrap());
            }
            assert_eq!(budget.peak(), complete);
            let mut short = Budget::new(complete - 1, at);
            short.reserve(input).unwrap();
            let first = short.reserve(query);
            let error = match first {
                Err(error) => error,
                Ok(()) => {
                    short.release(query);
                    short.reserve(retained_frames + recipe).unwrap_err()
                }
            };
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, at);
            let explanation = error.explanation.as_ref().unwrap();
            explanation.validate().unwrap();
            assert_eq!(
                explanation.reason,
                rava_source::diagnostic::Reason::MetadataLimit
            );
            assert!(explanation.facts.iter().any(|fact| matches!(
                &fact.value,
                rava_source::diagnostic::FactValue::Budget {
                    name,
                    maximum: Some(maximum),
                    observed: Some(observed),
                } if name == "resolved interface metadata bytes"
                    && *maximum == (complete - 1) as u64
                    && *observed == complete as u64
            )));
            assert!(std::ptr::eq(view.checker(), checker));
        }
    });
}

#[test]
fn prefix_and_pattern_refusals_preserve_the_exact_callback_error_before_later_bytes() {
    checked("domain App\n", |_, source| {
        let at = source.span(0..0).unwrap();
        let left = format!("A{}", "\"\\λ".repeat(4096));
        let right = format!("B{}", "\"\\λ".repeat(4096));
        let mut used = 713usize;
        assert!(
            !query::text_equal(&left, &right, &mut |count| {
                used += count;
                Ok(())
            })
            .unwrap()
        );
        assert!(used < 730);
        let mut exact = 0usize;
        assert!(
            query::text_equal(&left, &left, &mut |count| {
                exact += count;
                Ok(())
            })
            .unwrap()
        );
        let expected = interface_concepts::reference_failure(
            "exact shape callback",
            "The retained shape cursor refused this byte visit.",
            at,
        );
        let pointer = expected.message.as_ptr();
        let mut marker = Some(expected);
        let mut used = 0usize;
        let error = query::text_equal(&left, &left, &mut |count| {
            used += count;
            if used >= exact {
                Err(marker.take().unwrap())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.message.as_ptr(), pointer);
        assert_eq!(used, exact);
        let recipe = TypeRecipe::pattern("List<Pair<Int,String>>", &[], &[], at);
        let mut measured = 0usize;
        recipe
            .node_with_work(&mut |count| {
                measured += count;
                Ok(())
            })
            .unwrap();
        for maximum in [4, 8, measured - 1] {
            let mut meter = Meter {
                used: 0,
                maximum,
                at,
            };
            let error = recipe
                .node_with_work(&mut |count| meter.charge(count))
                .err()
                .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert!(meter.used > maximum && meter.used <= measured);
        }
    });
}

#[test]
fn malformed_and_missing_shapes_keep_located_reference_evidence_and_bounded_publication() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        for ty in [
            Ty::Var(0),
            Ty::rigid(3, "Caller"),
            Ty::named("absent-λ", vec![]),
            Ty::named("Pair", vec![Ty::Int]),
            Ty::named("Cell", vec![]),
            Ty::Function(vec![], Box::new(Ty::Unit), 1 << 10),
        ] {
            let error = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, at);
            error.explanation.as_ref().unwrap().validate().unwrap();
            let explanation = error.explanation.as_ref().unwrap();
            let text: usize = explanation
                .facts
                .iter()
                .map(|fact| match &fact.value {
                    rava_source::diagnostic::FactValue::Source { name, .. } => name.capacity(),
                    rava_source::diagnostic::FactValue::Requirement { rule, detail } => {
                        rule.capacity() + detail.capacity()
                    }
                    _ => 0,
                })
                .sum();
            let actual = size_of::<Diagnostic>()
                + size_of::<rava_source::diagnostic::Explanation>()
                + size_of::<rava_source::PresentationClipping>()
                + error.message.len()
                + error.labels.capacity() * size_of::<rava_source::Label>()
                + explanation.facts.capacity() * size_of::<rava_source::diagnostic::Fact>()
                + text;
            assert!(actual <= error_publication_bytes());
        }
        let ty = Ty::Int;
        assert_eq!(
            semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(())
            )
            .unwrap()
            .kind(),
            ShapeKind::Scalar
        );
    });
}
