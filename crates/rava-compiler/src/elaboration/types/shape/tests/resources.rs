use super::*;

#[test]
fn every_catalog_pattern_matches_the_retained_ordinary_pattern_materializer() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        for resource in crate::elaboration::resources::semantic_shapes() {
            let arguments: Vec<_> = resource
                .generics
                .iter()
                .enumerate()
                .map(|(ordinal, _)| Ty::rigid(100 + ordinal, format!("Caller{ordinal}")))
                .collect();
            let ty = Ty::named(resource.name, arguments.clone());
            let shape = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(checker),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .unwrap();
            assert!(std::ptr::eq(shape.resource().unwrap(), resource));
            let fields = crate::elaboration::resources::fields(resource.name, &arguments, true);
            let cases = crate::elaboration::resources::cases(resource.name, &arguments);
            for (ordinal, (name, text)) in resource.fields.iter().enumerate() {
                let borrowed = (!text.is_empty()).then(|| {
                    materialize(TypeRecipe::pattern(text, resource.generics, &arguments, at))
                });
                if let Some(fields) = &fields {
                    assert_eq!(
                        (name.to_string(), borrowed.unwrap()),
                        fields[ordinal],
                        "{}.{name}",
                        resource.name
                    );
                } else {
                    assert_eq!(
                        (name.to_string(), borrowed),
                        cases.as_ref().unwrap()[ordinal],
                        "{}.{name}",
                        resource.name
                    );
                }
            }
            let mut members = shape.members();
            if resource.kind == "opaque" {
                assert_eq!(shape.kind(), ShapeKind::Opaque);
                assert!(members.next_with_work(&mut |_| Ok(())).unwrap().is_none());
                assert!(
                    crate::elaboration::resources::fields(resource.name, &arguments, false)
                        .is_none()
                );
            } else {
                let mut actual = vec![];
                while let Some(member) = members.next_with_work(&mut |_| Ok(())).unwrap() {
                    assert_eq!(member.span(), at);
                    assert_eq!(member.access(), MemberAccess::Public);
                    actual.push((member.name().to_owned(), member.recipe().map(materialize)));
                }
                let expected = cases.unwrap_or_else(|| {
                    fields
                        .unwrap()
                        .into_iter()
                        .map(|(name, ty)| (name, Some(ty)))
                        .collect()
                });
                assert_eq!(actual, expected, "{}", resource.name);
            }
            for (ordinal, generic) in resource.generics.iter().enumerate() {
                match TypeRecipe::pattern(generic, resource.generics, &arguments, at)
                    .node_with_work(&mut |_| Ok(()))
                    .unwrap()
                {
                    RecipeNode::Argument {
                        ordinal: found,
                        value,
                    } => {
                        assert_eq!(found, ordinal);
                        assert!(std::ptr::eq(value, &arguments[ordinal]));
                    }
                    _ => panic!("resource generic must retain its exact caller argument"),
                }
            }
        }
    });
}

#[test]
fn catalog_cursor_refuses_malformed_arity_depth_and_wide_patterns_at_the_trigger() {
    checked("domain App\n", |_, source| {
        let at = source.span(0..0).unwrap();
        for text in [
            "",
            "A<>",
            "A<B,>",
            "A<,B>",
            "A<B",
            "A<B>>",
            "A<B>C",
            "A..B",
            "A<B C>",
            "é",
            "Int<Bool>",
            "Rava.Arguments.Arguments<Int>",
        ] {
            let error = TypeRecipe::pattern(text, &[], &[], at)
                .node_with_work(&mut |_| Ok(()))
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA", "{text}");
            assert_eq!(error.labels[0].span, at);
        }
        let deep = format!(
            "{}Int{}",
            "List<".repeat(MAX_TYPE_DEPTH),
            ">".repeat(MAX_TYPE_DEPTH)
        );
        assert!(
            TypeRecipe::pattern(&deep, &[], &[], at)
                .node_with_work(&mut |_| Ok(()))
                .is_err()
        );
        let too_long = "A".repeat(16_385);
        assert!(
            TypeRecipe::pattern(&too_long, &[], &[], at)
                .node_with_work(&mut |_| Ok(()))
                .is_err()
        );
        let wide = format!(
            "Wide<{}>",
            std::iter::repeat_n("Int", 512)
                .collect::<Vec<_>>()
                .join(",")
        );
        let RecipeNode::Named { mut arguments, .. } = TypeRecipe::pattern(&wide, &[], &[], at)
            .node_with_work(&mut |_| Ok(()))
            .unwrap()
        else {
            panic!("wide named recipe")
        };
        let mut count = 0;
        while let Some(argument) = arguments.next_with_work(&mut |_| Ok(())).unwrap() {
            assert_eq!(materialize(argument), Ty::Int);
            count += 1;
        }
        assert_eq!(count, 512);
        let arguments = [Ty::Int];
        assert!(
            TypeRecipe::pattern("T", &["T", "E"], &arguments, at)
                .node_with_work(&mut |_| Ok(()))
                .is_err()
        );
        assert!(
            TypeRecipe::pattern("T<Int>", &["T"], &arguments, at)
                .node_with_work(&mut |_| Ok(()))
                .is_err()
        );
    });
}

#[test]
fn private_structures_expose_cell_stream_and_function_recipes_without_resource_aliasing() {
    checked("domain App\n", |checker, source| {
        let at = source.span(0..0).unwrap();
        let view = checked_rows::CheckedRowView::new(checker);
        for ty in [
            Ty::named("Set", vec![Ty::named("Cell", vec![Ty::Int])]),
            Ty::named(
                "Dictionary",
                vec![Ty::String, Ty::named("Stream", vec![Ty::Int, Ty::String])],
            ),
        ] {
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            assert_eq!(shape.kind(), ShapeKind::Record);
            assert!(shape.source_private() && shape.resource().is_none());
            let ordinary = checker.fields(&ty, at).unwrap();
            let member = shape
                .members()
                .next_with_work(&mut |_| Ok(()))
                .unwrap()
                .unwrap();
            assert_eq!(materialize(member.recipe().unwrap()), ordinary[0].1);
        }
        for (name, arguments) in [
            ("Cell", vec![Ty::Int]),
            ("Stream", vec![Ty::Int, Ty::String]),
        ] {
            let ty = Ty::named(name, arguments);
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            assert_eq!(shape.kind(), ShapeKind::Opaque);
            assert_eq!(shape.resource().unwrap().name, name);
        }
    });
}
