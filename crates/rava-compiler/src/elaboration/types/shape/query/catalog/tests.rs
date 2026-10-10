use super::super::{
    Checker, Members, ShapeRoot, Ty, ast, checked_rows, semantic_shape_with_work, type_diagnostics,
};
use super::*;
use crate::standard_intrinsics::Calls;
use rava_source::{SourceLimit, SourceStore};
use std::collections::BTreeSet;

// The selector before indexing: each provider's first same-spelling row owns
// the result, and only the first tree row participates in the variant tier.
fn prior(catalogs: Catalogs, name: &str) -> Option<(Provider, usize)> {
    if let Some(ordinal) = catalogs.basic.iter().position(|shape| shape.name == name) {
        return Some((Provider::Basic, ordinal));
    }
    if name == NAT_NAME {
        return Some((Provider::Nat, 0));
    }
    let tree = catalogs.tree.iter().position(|shape| shape.name == name);
    if let Some(ordinal) = tree
        && catalogs.tree[ordinal].kind == ShapeKind::Variant
    {
        return Some((Provider::Tree, ordinal));
    }
    if let Some(ordinal) = catalogs
        .resources
        .iter()
        .position(|shape| shape.name == name)
    {
        return Some((Provider::Resource, ordinal));
    }
    if let Some(ordinal) = catalogs
        .narrative
        .iter()
        .position(|shape| shape.name == name)
    {
        return Some((Provider::Narrative, ordinal));
    }
    tree.map(|ordinal| (Provider::Tree, ordinal))
}

fn names(catalogs: Catalogs) -> BTreeSet<&'static str> {
    catalogs
        .basic
        .iter()
        .map(|shape| shape.name)
        .chain([NAT_NAME])
        .chain(catalogs.tree.iter().map(|shape| shape.name))
        .chain(catalogs.resources.iter().map(|shape| shape.name))
        .chain(catalogs.narrative.iter().map(|shape| shape.name))
        .collect()
}

fn key(entry: Option<&Entry>) -> Option<(Provider, usize)> {
    entry.map(|entry| (entry.provider, entry.ordinal))
}

fn identity(selection: Option<Selection>) -> Option<(u8, usize)> {
    selection.map(|selection| match selection {
        Selection::Fixed(shape) => (0, shape as *const FixedShape as usize),
        Selection::Nat => (1, 0),
        Selection::Resource(shape) => (2, shape as *const rava_core::resources::Shape as usize),
    })
}

fn checked(inspect: impl FnOnce(&Checker<'_>, &rava_source::SourceSnapshot)) {
    let source = SourceStore::default()
        .add("catalog.rava", b"domain App\n", SourceLimit::default())
        .unwrap();
    let module = ast::parse(&source).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &Calls::default()).unwrap();
    checker.check_all().unwrap();
    inspect(&checker, &source);
}

#[test]
fn every_catalog_winner_matches_prior_priority_and_length_partition() {
    let names = names(CATALOGS);
    assert_eq!(INDEX.count, names.len());
    for entry in &INDEX.entries[..INDEX.count] {
        assert_eq!(
            Some((entry.provider, entry.ordinal)),
            prior(CATALOGS, entry.name)
        );
        assert_eq!(
            key(INDEX.find(entry.name, &mut |_| Ok(())).unwrap()),
            prior(CATALOGS, entry.name)
        );
    }
    for pair in INDEX.entries[..INDEX.count].windows(2) {
        assert_eq!(name_order(pair[0].name, pair[1].name), Ordering::Less);
    }
    let mut end = 0;
    for (length, bucket) in INDEX.buckets.iter().enumerate() {
        assert_eq!(bucket.start, end);
        assert!(bucket.start <= bucket.end && bucket.end <= INDEX.count);
        assert!(
            INDEX.entries[bucket.start..bucket.end]
                .iter()
                .all(|entry| entry.name.len() == length)
        );
        end = bucket.end;
    }
    assert_eq!(end, INDEX.count);
    assert_eq!(
        LENGTH_COUNT,
        names.iter().map(|name| name.len()).max().unwrap() + 1
    );
    for name in names {
        assert_eq!(
            key(INDEX.find(name, &mut |_| Ok(())).unwrap()),
            prior(CATALOGS, name),
            "{name}"
        );
    }
}

#[test]
fn every_selected_descriptor_retains_its_original_provider_identity() {
    for name in names(CATALOGS) {
        let actual = lookup(name, &mut |_| Ok(())).unwrap().unwrap();
        match (prior(CATALOGS, name).unwrap(), actual) {
            ((Provider::Basic, ordinal), Selection::Fixed(actual)) => {
                assert!(std::ptr::eq(actual, &basic_shapes()[ordinal]))
            }
            ((Provider::Tree, ordinal), Selection::Fixed(actual)) => {
                assert!(std::ptr::eq(actual, &tree_shapes()[ordinal]))
            }
            ((Provider::Narrative, ordinal), Selection::Fixed(actual)) => {
                assert!(std::ptr::eq(actual, &narrative_shapes()[ordinal]))
            }
            ((Provider::Resource, ordinal), Selection::Resource(actual)) => {
                assert!(std::ptr::eq(actual, &resources::semantic_shapes()[ordinal]))
            }
            ((Provider::Nat, 0), Selection::Nat) => {}
            _ => panic!("Wrong original provider for {name}"),
        }
    }
}

#[test]
fn every_provider_preserves_shape_layout_privacy_and_terminal_arity_errors() {
    checked(|checker, source| {
        let view = checked_rows::CheckedRowView::new(checker);
        let at = source.span(0..6).unwrap();
        for name in names(CATALOGS) {
            let selected = lookup(name, &mut |_| Ok(())).unwrap().unwrap();
            let (arity, message) = match &selected {
                Selection::Fixed(fixed) => (
                    fixed.arity,
                    "A fixed shape requires its complete ordered argument inventory.",
                ),
                Selection::Nat => (
                    0,
                    "A named shape needs an exact completed nominal or checked builtin owner and arity.",
                ),
                Selection::Resource(resource) => (
                    resource.generics.len(),
                    "A resource shape requires its complete catalog argument inventory.",
                ),
            };
            let ty = Ty::named(name, vec![Ty::Int; arity]);
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            assert!(shape.declaration().is_none(), "{name}");
            assert_eq!(shape.arguments().len(), arity);
            assert!(matches!(shape.root, ShapeRoot::Type(root) if std::ptr::eq(root, &ty)));
            match selected {
                Selection::Fixed(fixed) => {
                    assert_eq!(shape.kind(), fixed.kind, "{name}");
                    assert_eq!(shape.source_private(), fixed.private, "{name}");
                    assert_eq!(shape.catalog_name(), Some(fixed.name));
                    assert!(shape.resource().is_none());
                    let Members::Fixed(members) = shape.members else {
                        panic!("{name}")
                    };
                    assert!(std::ptr::eq(members, fixed.members), "{name}");
                }
                Selection::Nat => {
                    assert_eq!(shape.kind(), ShapeKind::Scalar);
                    assert_eq!(shape.catalog_name(), None);
                    assert!(shape.resource().is_none());
                    assert!(matches!(shape.members, Members::Empty));
                }
                Selection::Resource(resource) => {
                    let kind = match resource.kind {
                        "record" => ShapeKind::Record,
                        "variant" => ShapeKind::Variant,
                        "opaque" => ShapeKind::Opaque,
                        kind => panic!("Unregistered catalog kind {kind}"),
                    };
                    assert_eq!(shape.kind(), kind);
                    assert_eq!(shape.source_private(), kind == ShapeKind::Opaque);
                    assert_eq!(shape.catalog_name(), Some(resource.name));
                    assert!(std::ptr::eq(shape.resource().unwrap(), resource));
                    match shape.members {
                        Members::Empty => assert_eq!(kind, ShapeKind::Opaque),
                        Members::Resource(actual) => {
                            assert_ne!(kind, ShapeKind::Opaque);
                            assert!(std::ptr::eq(actual, resource));
                        }
                        _ => panic!("Wrong member source for {name}"),
                    }
                }
            }
            let wrong = Ty::named(name, vec![Ty::Int; arity + 1]);
            let error = semantic_shape_with_work(view, &wrong, at, &mut |_| Ok(()))
                .err()
                .unwrap();
            let expected = super::super::invalid(at, message);
            assert_eq!(error.code, expected.code, "{name}");
            assert_eq!(error.message, expected.message, "{name}");
            assert_eq!(error.labels[0].span, at, "{name}");
        }
    });
}

const fn fixed(name: &'static str, arity: usize, kind: ShapeKind) -> FixedShape {
    FixedShape {
        name,
        arity,
        kind,
        private: false,
        members: &[],
    }
}
const fn resource(name: &'static str) -> rava_core::resources::Shape {
    rava_core::resources::Shape {
        name,
        generics: &["T"],
        kind: "record",
        constructible: true,
        fields: &[],
    }
}
const SYNTHETIC: Catalogs = Catalogs {
    basic: &[
        fixed("Shared", 5, ShapeKind::Variant),
        fixed("Nat", 2, ShapeKind::Record),
        fixed("Duplicate", 7, ShapeKind::Record),
        fixed("Duplicate", 8, ShapeKind::Variant),
    ],
    tree: &[
        fixed("Shared", 1, ShapeKind::Record),
        fixed("Nat", 1, ShapeKind::Variant),
        fixed("VariantFirst", 3, ShapeKind::Variant),
        fixed("VariantFirst", 4, ShapeKind::Record),
        fixed("RecordFirst", 6, ShapeKind::Record),
        fixed("RecordFirst", 9, ShapeKind::Variant),
        fixed("ResourceFirst", 10, ShapeKind::Record),
        fixed("NarrativeFirst", 11, ShapeKind::Record),
        fixed("TreeOnly", 12, ShapeKind::Record),
        fixed("TreeOnly", 13, ShapeKind::Variant),
    ],
    resources: &[
        resource("Shared"),
        resource("Nat"),
        resource("VariantFirst"),
        resource("RecordFirst"),
        resource("ResourceFirst"),
    ],
    narrative: &[
        fixed("Shared", 14, ShapeKind::Record),
        fixed("Nat", 1, ShapeKind::Record),
        fixed("VariantFirst", 15, ShapeKind::Record),
        fixed("RecordFirst", 16, ShapeKind::Record),
        fixed("ResourceFirst", 17, ShapeKind::Record),
        fixed("NarrativeFirst", 18, ShapeKind::Record),
    ],
};

#[test]
fn synthetic_duplicate_priorities_keep_the_first_tree_and_provider_arity() {
    let cases = [
        SYNTHETIC,
        Catalogs {
            basic: &[],
            ..SYNTHETIC
        },
        Catalogs {
            resources: &[],
            ..SYNTHETIC
        },
        Catalogs {
            resources: &[],
            narrative: &[],
            ..SYNTHETIC
        },
    ];
    for catalogs in cases {
        let index = Index::<64, 32>::derive(catalogs);
        for name in names(catalogs) {
            assert_eq!(
                key(index.find(name, &mut |_| Ok(())).unwrap()),
                prior(catalogs, name),
                "{name}"
            );
        }
    }
    let index = Index::<64, 32>::derive(SYNTHETIC);
    for (name, expected) in [
        ("Shared", (Provider::Basic, 0)),
        ("Nat", (Provider::Basic, 1)),
        ("Duplicate", (Provider::Basic, 2)),
        ("VariantFirst", (Provider::Tree, 2)),
        ("RecordFirst", (Provider::Resource, 3)),
        ("ResourceFirst", (Provider::Resource, 4)),
        ("NarrativeFirst", (Provider::Narrative, 5)),
        ("TreeOnly", (Provider::Tree, 8)),
    ] {
        assert_eq!(
            key(index.find(name, &mut |_| Ok(())).unwrap()),
            Some(expected),
            "{name}"
        );
    }
    // The later variant's arity cannot substitute for the first record's
    // arity, even when only the tree provider remains.
    let only_tree = Index::<64, 32>::derive(Catalogs {
        basic: &[],
        resources: &[],
        narrative: &[],
        ..SYNTHETIC
    });
    let winner = only_tree
        .find("RecordFirst", &mut |_| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(winner.ordinal, 4);
    assert_eq!(SYNTHETIC.tree[winner.ordinal].arity, 6);
    assert_eq!(
        key(only_tree.find("Nat", &mut |_| Ok(())).unwrap()),
        Some((Provider::Nat, 0))
    );
}

fn boundary_queries() -> BTreeSet<String> {
    let mut queries = names(CATALOGS)
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    queries.extend([
        String::new(),
        "λ".into(),
        "😸".into(),
        "Unknown".into(),
        "A".repeat(LENGTH_COUNT),
        "A".repeat(256),
    ]);
    for (length, bucket) in INDEX.buckets.iter().enumerate() {
        queries.insert("!".repeat(length));
        queries.insert("~".repeat(length));
        if bucket.start < bucket.end {
            for ordinal in [
                bucket.start,
                bucket.start + (bucket.end - bucket.start) / 2,
                bucket.end - 1,
            ] {
                let name = INDEX.entries[ordinal].name;
                queries.insert(format!("{name}\0"));
                queries.insert(format!("{name}x"));
            }
        }
    }
    queries
}

#[test]
fn all_bucket_hits_and_misses_preserve_exact_and_one_step_short_work() {
    checked(|_, source| {
        let at = source.span(2..6).unwrap();
        for query in boundary_queries() {
            let mut used = 713usize;
            let expected = identity(
                lookup(&query, &mut |count| {
                    used += count;
                    Ok(())
                })
                .unwrap(),
            );
            let work = used - 713;
            assert!(work > 0, "{query:?}");
            assert_eq!(
                key(INDEX.find(&query, &mut |_| Ok(())).unwrap()),
                prior(CATALOGS, &query)
            );
            for maximum in [used, used - 1] {
                let mut repeated = 713usize;
                let result = lookup(&query, &mut |count| {
                    repeated += count;
                    if repeated > maximum {
                        Err(type_diagnostics::limit(
                            "catalog selection work",
                            maximum,
                            repeated,
                            "R015",
                            at,
                        ))
                    } else {
                        Ok(())
                    }
                });
                assert_eq!(repeated, used, "{query:?}");
                if maximum == used {
                    assert_eq!(identity(result.unwrap()), expected, "{query:?}");
                } else {
                    let error = result.err().unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    assert_eq!(error.labels[0].span, at);
                    error.explanation.as_ref().unwrap().validate().unwrap();
                }
            }
        }
    });
}

#[test]
fn each_admission_refusal_returns_before_later_catalog_steps() {
    checked(|_, source| {
        let at = source.span(0..6).unwrap();
        for query in boundary_queries() {
            let mut charges = Vec::new();
            lookup(&query, &mut |count| {
                charges.push(count);
                Ok(())
            })
            .unwrap();
            for stop in 0..charges.len() {
                let mut calls = 0;
                let result = lookup(&query, &mut |count| {
                    assert_eq!(count, charges[calls]);
                    let current = calls;
                    calls += 1;
                    if current == stop {
                        Err(super::super::invalid(
                            at,
                            "original catalog callback refusal",
                        ))
                    } else {
                        Ok(())
                    }
                });
                let error = result.err().unwrap();
                assert_eq!(calls, stop + 1);
                assert_eq!(error.message.as_ref(), "original catalog callback refusal");
                assert_eq!(error.labels[0].span, at);
            }
        }
    });
}

#[test]
fn empty_providers_derive_only_nat_and_reject_exact_other_spellings() {
    const EMPTY: Catalogs = Catalogs {
        basic: &[],
        tree: &[],
        resources: &[],
        narrative: &[],
    };
    const EMPTY_INDEX: Index<1, 4> = Index::derive(EMPTY);
    assert_eq!(EMPTY_INDEX.count, 1);
    for query in ["Nat", "", "Na", "NAt", "Nax", "Nat\0", "Naturals"] {
        assert_eq!(
            key(EMPTY_INDEX.find(query, &mut |_| Ok(())).unwrap()),
            prior(EMPTY, query)
        );
    }
}
