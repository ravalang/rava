use super::*;

fn test_span() -> Span {
    let source = rava_source::SourceStore::default()
        .add("recipe-scalar.rava", b"scalar recipe", Default::default())
        .unwrap();
    source.span(1..7).unwrap()
}

#[test]
fn scalar_length_selector_preserves_all_names_and_exact_charged_boundaries() {
    let names = [
        "",
        "Int",
        "Bool",
        "Unit",
        "Number",
        "String",
        "Never",
        "Nat",
        "Xnt",
        "Inx",
        "Bxxx",
        "Uxxx",
        "Nxxxxx",
        "Sxxxxx",
        "BooX",
        "UniX",
        "NumbeX",
        "StrinX",
        "Xxxx",
        "Xxxxxx",
        "int",
        "bool",
        "unit",
        "number",
        "string",
        "Rava.Int",
        "Rava.Arguments.Arguments",
        "é",
        "éa",
        "Ié",
        "éaa",
        "Sétrg",
    ];
    let long_name = "Z".repeat(1024);
    for name in names.into_iter().chain([long_name.as_str()]) {
        let expected = match name {
            "Int" => Some(ShapeScalar::Int),
            "Bool" => Some(ShapeScalar::Bool),
            "Unit" => Some(ShapeScalar::Unit),
            "Number" => Some(ShapeScalar::Number),
            "String" => Some(ShapeScalar::String),
            _ => None,
        };
        let candidate = match (name.len(), name.as_bytes().first().copied()) {
            (3, _) => Some("Int"),
            (4, Some(b'B')) => Some("Bool"),
            (4, Some(b'U')) => Some("Unit"),
            (6, Some(b'N')) => Some("Number"),
            (6, Some(b'S')) => Some("String"),
            _ => None,
        };
        let overhead = if matches!(name.len(), 4 | 6) { 4 } else { 2 };
        let expected_work = if let Some(candidate) = candidate {
            let compared = name
                .bytes()
                .zip(candidate.bytes())
                .position(|(a, b)| a != b);
            overhead
                + 2
                + match compared {
                    Some(index) => 3 + 3 * (index + 1),
                    None => 5 + 3 * name.len(),
                }
        } else {
            overhead
        };
        let mut work = 0;
        let got = pattern_scalar(name, &mut |n| {
            work += n;
            Ok(())
        })
        .unwrap();
        assert_eq!(got, expected, "{name}");
        assert_eq!(work, expected_work, "{name}");
        for limit in 0..=expected_work {
            let short = limit < expected_work;
            let mut work = 0;
            let expected_error = invalid(test_span(), "The scalar selector test callback refused.");
            let result = pattern_scalar(name, &mut |n| {
                work += n;
                if work > limit {
                    Err(expected_error.clone())
                } else {
                    Ok(())
                }
            });
            if short {
                assert_eq!(
                    format!("{:?}", result.err().unwrap()),
                    format!("{expected_error:?}")
                );
                assert!(work > limit);
            } else {
                assert_eq!(result.unwrap(), expected);
                assert_eq!(work, expected_work);
            }
        }
    }
}

#[test]
fn pattern_scalar_selection_preserves_generic_and_special_carrier_precedence() {
    let at = test_span();
    let argument = [Ty::String];
    let node = TypeRecipe::pattern("Int", &["Int"], &argument, at)
        .node_with_work(&mut |_| Ok(()))
        .unwrap();
    assert!(matches!(
        node,
        RecipeNode::Argument {
            value: Ty::String,
            ..
        }
    ));
    for name in ["Int", "Bool", "Unit", "Number", "String"] {
        let text = format!("{name}<Int>");
        assert!(
            TypeRecipe::pattern(&text, &[], &[], at)
                .node_with_work(&mut |_| Ok(()))
                .is_err()
        );
    }
    let node = TypeRecipe::pattern("Rava.Arguments.Arguments", &[], &[], at)
        .node_with_work(&mut |_| Ok(()))
        .unwrap();
    assert!(matches!(
        node,
        RecipeNode::Named {
            name: crate::standard_intrinsics::ARGUMENTS_KERNEL,
            ..
        }
    ));
    assert!(
        TypeRecipe::pattern("Rava.Arguments.Arguments<Int>", &[], &[], at)
            .node_with_work(&mut |_| Ok(()))
            .is_err()
    );
    for name in ["Never", "Nat", "int", "Rava.Int"] {
        let node = TypeRecipe::pattern(name, &[], &[], at)
            .node_with_work(&mut |_| Ok(()))
            .unwrap();
        assert!(matches!(node, RecipeNode::Named { name: actual, .. } if actual == name));
    }
    for malformed in ["Int<>", "Int<", "Int>", "Int.", "é", "Int<Int>tail"] {
        let expected = pattern::parse(malformed, 0, at, &mut |_| Ok(()))
            .err()
            .unwrap();
        let actual = TypeRecipe::pattern(malformed, &["Int"], &argument, at)
            .node_with_work(&mut |_| Ok(()))
            .err()
            .unwrap();
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    }
}
