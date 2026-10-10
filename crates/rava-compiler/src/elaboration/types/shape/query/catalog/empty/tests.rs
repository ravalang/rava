use super::*;
use crate::elaboration::types::shape::FixedMember;
use rava_core::resources::Shape;

fn span() -> rava_source::Span {
    rava_source::SourceStore::default()
        .add(
            "closed-profile.rava",
            b"",
            rava_source::SourceLimit::default(),
        )
        .unwrap()
        .span(0..0)
        .unwrap()
}

fn synthetic(catalogs: Catalogs, name: &str) -> Option<Profile> {
    let index = Index::<128, 256>::derive(catalogs);
    let syntax = syntax::Plan::<128, 512, 4_096>::derive(catalogs.resources);
    let winner = index.entries[..index.count]
        .iter()
        .position(|entry| entry.name == name)?;
    derive_one(catalogs, &index, &syntax, winner)
}

const fn resource_catalog(resources: &'static [Shape]) -> Catalogs {
    Catalogs {
        basic: CATALOGS.basic,
        tree: &[],
        resources,
        narrative: &[],
    }
}

const fn record(name: &'static str, fields: &'static [(&'static str, &'static str)]) -> Shape {
    Shape {
        name,
        generics: &[],
        kind: "record",
        constructible: true,
        fields,
    }
}

#[test]
fn independent_roots_never_reuse_an_external_recursion_cut() {
    const SHAPES: &[Shape] = &[
        record("A", &[("b", "B"), ("local", "Cell<Int>")]),
        record("B", &[("a", "A")]),
        Shape {
            name: "Cell",
            generics: &["T"],
            kind: "opaque",
            constructible: false,
            fields: &[],
        },
    ];
    assert_eq!(synthetic(resource_catalog(SHAPES), "A"), None);
    assert_eq!(synthetic(resource_catalog(SHAPES), "B"), None);
}

#[test]
fn identical_ground_cycles_cut_but_changing_arguments_decline() {
    const CYCLE: &[Shape] = &[record("A", &[("b", "B")]), record("B", &[("a", "A")])];
    for name in ["A", "B"] {
        assert_eq!(
            synthetic(resource_catalog(CYCLE), name),
            Some(Profile {
                nodes: 5,
                type_depth: 2,
                value_depth: 2
            })
        );
    }
    const GROWING: &[Shape] = &[
        record("Start", &[("loop", "Loop<Int>")]),
        Shape {
            name: "Loop",
            generics: &["T"],
            kind: "record",
            constructible: true,
            fields: &[("next", "Loop<List<T>>")],
        },
    ];
    assert_eq!(synthetic(resource_catalog(GROWING), "Start"), None);
    assert_eq!(synthetic(resource_catalog(GROWING), "Loop"), None);
}

#[test]
fn repeated_ground_occurrences_count_full_raw_trees_and_each_value() {
    const SHAPES: &[Shape] = &[record(
        "Root",
        &[("pairs", "Pair<Pair<Int,Int>,Pair<Int,Int>>")],
    )];
    assert_eq!(
        synthetic(resource_catalog(SHAPES), "Root"),
        Some(Profile {
            nodes: 25,
            type_depth: 3,
            value_depth: 3
        })
    );
}

#[test]
fn fixed_root_and_original_element_routes_match_task_semantics() {
    const ROOT: &[FixedShape] = &[FixedShape {
        name: "Self",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: &[FixedMember {
            name: "again",
            payload: Some(RecipeDefinition::Root),
        }],
    }];
    let catalogs = Catalogs {
        tree: ROOT,
        ..resource_catalog(&[])
    };
    assert_eq!(
        synthetic(catalogs, "Self"),
        Some(Profile {
            nodes: 3,
            type_depth: 1,
            value_depth: 1
        })
    );
    const SHAPES: &[Shape] = &[record(
        "Root",
        &[("items", "List<Option<Outcome<Int,Unit>>>")],
    )];
    // The List presentation Pair/Root recursion is deliberately absent.
    assert_eq!(
        synthetic(resource_catalog(SHAPES), "Root"),
        Some(Profile {
            nodes: 20,
            type_depth: 4,
            value_depth: 4
        })
    );
}

#[test]
fn scalar_tags_and_nominal_winners_are_not_normalized_together() {
    let index = Index::<128, 256>::derive(resource_catalog(&[]));
    let syntax = syntax::Plan::<1, 1, 1>::derive(&[]);
    let mut derivation = Derivation {
        catalogs: resource_catalog(&[]),
        index: &index,
        syntax: &syntax,
        terms: [Term::EMPTY; TERM_LIMIT],
        slots: [ABSENT; HASH_SLOTS],
        term_count: 0,
        work: 0,
        profile: Profile::EMPTY,
    };
    let int = derivation
        .intern(Head::Scalar(ShapeScalar::Int), [ABSENT; ARITY_LIMIT], 0)
        .unwrap();
    let number = derivation
        .intern(Head::Scalar(ShapeScalar::Number), [ABSENT; ARITY_LIMIT], 0)
        .unwrap();
    let winner = derivation.find("Nat", 0, 3).unwrap();
    let nat = derivation
        .intern(Head::Named(winner), [ABSENT; ARITY_LIMIT], 0)
        .unwrap();
    assert_ne!(int, number);
    assert_ne!(int, nat);
    assert_eq!(
        derivation.intern(Head::Scalar(ShapeScalar::Int), [ABSENT; ARITY_LIMIT], 0),
        Some(int)
    );
}

#[test]
fn original_generic_precedence_is_preserved() {
    const SHAPES: &[Shape] = &[
        record("Root", &[("wrapped", "Generic<Leaf>")]),
        record("Leaf", &[("value", "Bool")]),
        Shape {
            name: "Generic",
            generics: &["Int"],
            kind: "record",
            constructible: true,
            fields: &[("value", "Int")],
        },
    ];
    assert_eq!(
        synthetic(resource_catalog(SHAPES), "Root"),
        Some(Profile {
            nodes: 8,
            type_depth: 3,
            value_depth: 3
        })
    );
}

#[test]
fn unsupported_wrong_arity_local_and_special_patterns_decline() {
    for pattern in [
        "Unknown",
        "Never",
        "Pair<Int>",
        "Pair<Int,Int,Int>",
        "Nat<Int>",
        "Int<Nat>",
        "List<Unknown>",
        "Cell<Int>",
        "Stream<Int,Unit>",
        "Rava.Arguments.Arguments",
        "$Validated:Rule<Int>",
        "List<T>",
        "List<>",
        "List<Int,>",
        "List< Int>",
        "List<Int>>",
        "List<Int>.Tail",
        "broken.",
        ".broken",
        "some..name",
        "Líst<Int>",
    ] {
        let shapes = Box::leak(Box::new([
            record("Root", Box::leak(Box::new([("value", pattern)]))),
            Shape {
                name: "Cell",
                generics: &["T"],
                kind: "opaque",
                constructible: false,
                fields: &[],
            },
            Shape {
                name: "Stream",
                generics: &["T", "E"],
                kind: "opaque",
                constructible: false,
                fields: &[],
            },
        ]));
        assert_eq!(
            synthetic(resource_catalog(shapes), "Root"),
            None,
            "{pattern}"
        );
    }
    for kind in ["unknown", "Record", "", "function"] {
        let shapes = Box::leak(Box::new([Shape {
            kind,
            ..record("Root", &[])
        }]));
        assert_eq!(synthetic(resource_catalog(shapes), "Root"), None, "{kind}");
    }
    const GENERIC_BODY: &[Shape] = &[
        record("Root", &[("value", "G<Int>")]),
        Shape {
            name: "G",
            generics: &["T"],
            kind: "record",
            constructible: true,
            fields: &[("bad", "T<Nat>")],
        },
    ];
    assert_eq!(synthetic(resource_catalog(GENERIC_BODY), "Root"), None);
}

#[test]
fn fixed_functions_bad_arguments_and_oversized_arity_decline() {
    const SHAPES: &[FixedShape] = &[
        FixedShape {
            name: "Callable",
            arity: 0,
            kind: ShapeKind::Record,
            private: false,
            members: &[FixedMember {
                name: "f",
                payload: Some(RecipeDefinition::Function(
                    &[],
                    &RecipeDefinition::Scalar(ShapeScalar::Unit),
                    0,
                )),
            }],
        },
        FixedShape {
            name: "Argument",
            arity: 0,
            kind: ShapeKind::Record,
            private: false,
            members: &[FixedMember {
                name: "bad",
                payload: Some(RecipeDefinition::Argument(0)),
            }],
        },
        FixedShape {
            name: "Function",
            arity: 0,
            kind: ShapeKind::Function,
            private: false,
            members: &[],
        },
        FixedShape {
            name: "Large",
            arity: ARITY_LIMIT + 1,
            kind: ShapeKind::Record,
            private: false,
            members: &[],
        },
    ];
    let catalogs = Catalogs {
        tree: SHAPES,
        ..resource_catalog(&[])
    };
    for name in ["Callable", "Argument", "Function", "Large"] {
        assert_eq!(synthetic(catalogs, name), None, "{name}");
    }
}

#[test]
fn index_priority_selects_the_original_winner_and_exact_kind() {
    const TREE: &[FixedShape] = &[
        FixedShape {
            name: "Winner",
            arity: 0,
            kind: ShapeKind::Record,
            private: false,
            members: &[FixedMember {
                name: "bad",
                payload: Some(RecipeDefinition::Argument(0)),
            }],
        },
        FixedShape {
            name: "Winner",
            arity: 0,
            kind: ShapeKind::Variant,
            private: false,
            members: &[],
        },
    ];
    const RESOURCE: &[Shape] = &[record("Winner", &[])];
    let catalogs = Catalogs {
        tree: TREE,
        ..resource_catalog(RESOURCE)
    };
    assert_eq!(
        synthetic(catalogs, "Winner"),
        Some(Profile {
            nodes: 1,
            type_depth: 0,
            value_depth: 0
        })
    );
    // The later tree variant cannot bypass the first same-spelling tree record.
    assert_eq!(
        synthetic(
            Catalogs {
                resources: &[],
                ..catalogs
            },
            "Winner"
        ),
        None
    );
}

#[test]
fn opaque_children_count_a_value_but_not_their_storage_members() {
    const SHAPES: &[Shape] = &[
        record("Root", &[("opaque", "Handle")]),
        Shape {
            name: "Handle",
            generics: &[],
            kind: "opaque",
            constructible: false,
            fields: &[("private", "Unknown")],
        },
    ];
    assert_eq!(
        synthetic(resource_catalog(SHAPES), "Root"),
        Some(Profile {
            nodes: 3,
            type_depth: 1,
            value_depth: 1
        })
    );
    assert_eq!(synthetic(resource_catalog(SHAPES), "Handle"), None);
}

#[test]
fn derived_syntax_matches_independent_parser_and_full_depth_limit() {
    let mut texts: Vec<String> = [
        "Int",
        "one.two<Three,Four<Five>>",
        "1_Type",
        "A<>B",
        "A<B><C>",
        "A<B,>",
        "A<B,,C>",
        "A<B>.C",
        "a.",
        ".a",
        "a..b",
        "A< B>",
        "é",
        "",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for depth in [DEPTH_LIMIT - 2, DEPTH_LIMIT - 1, DEPTH_LIMIT] {
        texts.push(format!("{}Nat{}", "List<".repeat(depth), ">".repeat(depth)));
    }
    texts.push("A".repeat(16_384));
    texts.push("A".repeat(16_385));
    for text in texts {
        let text = Box::leak(text.into_boxed_str());
        let shapes = Box::leak(Box::new([record(
            "Root",
            Box::leak(Box::new([("field", text as &str)])),
        )]));
        let plan = syntax::Plan::<1, 1, 512>::derive(shapes);
        let at = span();
        let ordinary =
            crate::elaboration::types::shape::pattern::parse(text, 0, at, &mut |_| Ok(()));
        assert_eq!(plan.fields[0].nodes.count != 0, ordinary.is_ok(), "{text}");
    }
}

#[test]
fn published_profiles_bind_actual_descriptors_and_lookup_charges_are_exact() {
    let published = published();
    assert!(published.iter().any(|(name, _)| *name == "Transcript"));
    assert!(published.iter().any(|(name, _)| *name == "SpeechIssue"));
    for (name, expected) in published {
        let selection = super::super::lookup(name, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let mut cost = 0;
        assert_eq!(
            profile_for(name, &selection, &mut |count| {
                cost += count;
                Ok(())
            })
            .unwrap(),
            Some(expected)
        );
        let mut remaining = cost;
        assert_eq!(
            profile_for(name, &selection, &mut |count| {
                remaining -= count;
                Ok(())
            })
            .unwrap(),
            Some(expected)
        );
        assert_eq!(remaining, 0);
        let mut remaining = cost - 1;
        assert!(
            profile_for(name, &selection, &mut |count| {
                if count > remaining {
                    Err(crate::elaboration::types::shape::invalid(
                        span(),
                        "closed profile test work refused",
                    ))
                } else {
                    remaining -= count;
                    Ok(())
                }
            })
            .is_err()
        );
        match selection {
            Selection::Resource(original) => {
                let copied = Box::leak(Box::new(*original));
                assert_eq!(
                    profile_for(name, &Selection::Resource(copied), &mut |_| Ok(())).unwrap(),
                    None
                );
            }
            Selection::Fixed(original) => {
                let copied = Box::leak(Box::new(FixedShape {
                    name: original.name,
                    arity: original.arity,
                    kind: original.kind,
                    private: original.private,
                    members: original.members,
                }));
                assert_eq!(
                    profile_for(name, &Selection::Fixed(copied), &mut |_| Ok(())).unwrap(),
                    None
                );
            }
            Selection::Nat => panic!("A scalar root cannot publish a certificate"),
        }
    }
}

#[test]
fn finite_derivation_work_exhaustion_is_unavailable() {
    let index = Index::<128, 256>::derive(resource_catalog(&[]));
    let syntax = syntax::Plan::<1, 1, 1>::derive(&[]);
    let mut derivation = Derivation {
        catalogs: resource_catalog(&[]),
        index: &index,
        syntax: &syntax,
        terms: [Term::EMPTY; TERM_LIMIT],
        slots: [ABSENT; HASH_SLOTS],
        term_count: 0,
        work: WORK_LIMIT,
        profile: Profile::EMPTY,
    };
    assert_eq!(derivation.find("Nat", 0, 3), None);
    assert_eq!(
        derivation.intern(Head::Scalar(ShapeScalar::Int), [ABSENT; ARITY_LIMIT], 0),
        None
    );
}
