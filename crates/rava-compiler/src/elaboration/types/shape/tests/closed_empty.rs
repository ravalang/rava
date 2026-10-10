//! Direct qualification of the original catalog's closed Empty certificates.
use super::*;
use crate::elaboration::checked_rows::headers::ImportedNominal;
use rava_source::identity::{ModuleIdentity, SymbolKind};

fn closed(
    view: checked_rows::CheckedRowView<'_, '_>,
    scope: Option<&CatalogScope<'_, '_>>,
    shape: &SemanticShape<'_>,
) -> Option<ClosedEmptyProfile> {
    let mut work = 0;
    let result = closed_catalog_empty_with_work(view, scope, shape, &mut |count| {
        work += count;
        Ok(())
    })
    .unwrap();
    assert!(work > 0);
    result
}

fn nominal_name(checker: &Checker<'_>) -> String {
    checker
        .concepts
        .iter()
        .find(|(_, concept)| concept.declaration.name == ["PrivateCarrier"])
        .unwrap()
        .0
        .clone()
}

fn same_refusal(
    view: checked_rows::CheckedRowView<'_, '_>,
    root: ShapeRoot<'_>,
    scope: Option<&CatalogScope<'_, '_>>,
    at: Span,
) {
    let ordinary = semantic_shape_root_with_work(view, root, at, &mut |_| Ok(()))
        .err()
        .expect("ordinary root authority refuses this input");
    let scoped = semantic_shape_scoped_with_work(view, root, scope, at, &mut |_| Ok(()))
        .err()
        .expect("a certificate cannot repair root authority");
    assert_eq!(ordinary, scoped);
    assert_eq!(ordinary.code, "E_METADATA");
    assert!(ordinary.labels.iter().all(|label| label.span == at));
    ordinary.explanation.as_ref().unwrap().validate().unwrap();
}

#[test]
fn closed_helper_requires_a_current_same_row_scope_for_fixed_and_resource_roots() {
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let foreign = view.checker().clone();
        let foreign_view = checked_rows::CheckedRowView::new(&foreign);
        let foreign_scope = CatalogScope::prepare(foreign_view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        for name in ["Index", "Transcript"] {
            let ty = Ty::named(name, vec![]);
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            let profile = closed(view, Some(&scope), &shape).unwrap();
            assert!(profile.nodes > 0);
            assert!(closed(view, None, &shape).is_none());
            assert!(closed(view, Some(&foreign_scope), &shape).is_none());
            assert!(closed(foreign_view, Some(&scope), &shape).is_none());
            let fresh = semantic_shape_with_work(foreign_view, &ty, at, &mut |_| Ok(())).unwrap();
            assert_eq!(
                closed(foreign_view, Some(&foreign_scope), &fresh),
                Some(profile)
            );
        }
    });
}

#[test]
fn closed_helper_declines_every_inventory_collision_and_preserves_root_refusal() {
    local(super::authority::RECORDS, |view, source, _| {
        let checker = view.checker();
        let name = nominal_name(checker);
        let at = source.span(1..7).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let original =
            semantic_shape_root_with_work(view, ShapeRoot::Nominal("Index"), at, &mut |_| Ok(()))
                .unwrap();
        assert!(closed(view, Some(&scope), &original).is_some());
        for inventory in 0..4 {
            let mut changed = checker.clone();
            match inventory {
                0 => {
                    changed
                        .concepts
                        .insert("Index".into(), checker.concepts[&name].clone());
                }
                1 => {
                    let Declaration::Record(declaration) = &checker.declarations[&name] else {
                        unreachable!()
                    };
                    changed.imported_headers.nominals.push(
                        ImportedNominal::from_checked_monomorphic_for_test(
                            checker.concepts[&name].clone(),
                            "Index".into(),
                            true,
                            declaration.name_span,
                        ),
                    );
                    changed
                        .imported_headers
                        .nominals
                        .sort_by(|a, b| a.name.cmp(&b.name));
                }
                2 => {
                    changed
                        .declarations
                        .insert("Index".into(), checker.declarations[&name].clone());
                }
                _ => {
                    changed.standard_intrinsics.declarations.insert(
                        "Index".into(),
                        checker.standard_intrinsics.declarations[&name].clone(),
                    );
                }
            }
            let changed = checked_rows::CheckedRowView::new(&changed);
            let own = CatalogScope::prepare(changed, &mut |_| Ok(())).unwrap();
            assert!(own.is_none(), "inventory {inventory}");
            assert!(closed(changed, own.as_ref(), &original).is_none());
            assert!(closed(changed, Some(&scope), &original).is_none());
            same_refusal(changed, ShapeRoot::Nominal("Index"), own.as_ref(), at);
            same_refusal(changed, ShapeRoot::Nominal("Index"), Some(&scope), at);
        }
    });
}

#[test]
fn closed_helper_cannot_rescue_incomplete_or_corrupt_original_root_authority() {
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let original =
            semantic_shape_root_with_work(view, ShapeRoot::Nominal("Index"), at, &mut |_| Ok(()))
                .unwrap();
        let name = nominal_name(view.checker());
        let mut shadow = view.checker().clone();
        let concept = shadow.concepts.remove(&name).unwrap();
        let origin = shadow
            .standard_intrinsics
            .declarations
            .remove(&name)
            .unwrap();
        shadow.concepts.insert("Index".into(), concept);
        shadow
            .standard_intrinsics
            .declarations
            .insert("Index".into(), origin);
        let complete = checked_rows::CheckedRowView::new(&shadow);
        let checked =
            semantic_shape_root_with_work(complete, ShapeRoot::Nominal("Index"), at, &mut |_| {
                Ok(())
            })
            .unwrap();
        assert!(checked.declaration().is_some());
        assert!(closed(complete, None, &checked).is_none());
        assert!(closed(complete, Some(&scope), &checked).is_none());

        for mutation in 0..7 {
            let mut changed = shadow.clone();
            match mutation {
                0 => changed.concepts.get_mut("Index").unwrap().declaration_span = at,
                1 => {
                    changed.concepts.get_mut("Index").unwrap().declaration.kind =
                        SymbolKind::Variant
                }
                2 => {
                    changed
                        .concepts
                        .get_mut("Index")
                        .unwrap()
                        .declaration
                        .module = ModuleIdentity::Project {
                        domain: "App".into(),
                    }
                }
                3 => {
                    changed.concepts.remove("Index");
                }
                4 => {
                    changed.standard_intrinsics.declarations.remove("Index");
                }
                5 => {
                    // Imported roots cannot use the source-only fallback when
                    // their complete original-owner table is absent.
                    let concept = changed.concepts.remove("Index").unwrap();
                    let Declaration::Record(declaration) = &changed.declarations[&name] else {
                        unreachable!()
                    };
                    changed.imported_headers.nominals.push(
                        ImportedNominal::from_checked_monomorphic_for_test(
                            concept,
                            "Index".into(),
                            true,
                            declaration.name_span,
                        ),
                    );
                    changed
                        .imported_headers
                        .nominals
                        .sort_by(|a, b| a.name.cmp(&b.name));
                    changed.standard_intrinsics.source_ownership = None;
                }
                _ => {
                    changed.standard_intrinsics.source_ownership =
                        Some(Err(invalid(at, "original owner refused")))
                }
            }
            let changed = checked_rows::CheckedRowView::new(&changed);
            let own = CatalogScope::prepare(changed, &mut |_| Ok(())).unwrap();
            assert!(own.is_none(), "mutation {mutation}");
            assert!(closed(changed, own.as_ref(), &original).is_none());
            assert!(closed(changed, Some(&scope), &original).is_none());
            same_refusal(changed, ShapeRoot::Nominal("Index"), own.as_ref(), at);
            same_refusal(changed, ShapeRoot::Nominal("Index"), Some(&scope), at);
        }
    });
}

#[test]
fn closed_helper_checks_fresh_arity_kind_and_exact_original_provider() {
    static OTHER_INDEX: FixedShape = FixedShape {
        name: "Index",
        arity: 0,
        kind: ShapeKind::Record,
        private: false,
        members: basic::SHAPES[1].members,
    };
    static OTHER_TRANSCRIPT: rava_core::resources::Shape = rava_core::resources::Shape {
        name: "Transcript",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[],
    };
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        for name in ["Index", "Transcript"] {
            let ty = Ty::named(name, vec![]);
            let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
            assert!(closed(view, Some(&scope), &shape).is_some());
            let wrong = Ty::named(name, vec![Ty::Int]);
            same_refusal(view, ShapeRoot::Type(&wrong), Some(&scope), at);
            let arguments = [Ty::Int];
            let wrong = SemanticShape {
                arguments: &arguments,
                ..shape
            };
            assert!(closed(view, Some(&scope), &wrong).is_none());
            for kind in [ShapeKind::Scalar, ShapeKind::Function, ShapeKind::Opaque] {
                assert!(closed(view, Some(&scope), &SemanticShape { kind, ..shape }).is_none());
            }
            assert!(
                closed(
                    view,
                    Some(&scope),
                    &SemanticShape {
                        catalog_selection: None,
                        ..shape
                    }
                )
                .is_none()
            );
            let selected = if name == "Index" {
                let Some(query::CatalogSelection::Fixed(original)) = shape.catalog_selection else {
                    unreachable!()
                };
                assert!(!std::ptr::eq(original, &OTHER_INDEX));
                query::CatalogSelection::Fixed(&OTHER_INDEX)
            } else {
                assert!(!std::ptr::eq(shape.resource().unwrap(), &OTHER_TRANSCRIPT));
                query::CatalogSelection::Resource(&OTHER_TRANSCRIPT)
            };
            let wrong = SemanticShape {
                catalog_selection: Some(selected),
                ..shape
            };
            assert_eq!(wrong.catalog_name(), shape.catalog_name());
            assert!(closed(view, Some(&scope), &wrong).is_none());
        }
    });
}

#[test]
fn closed_helper_propagates_every_refused_charge_without_publishing_a_profile() {
    local(super::authority::RECORDS, |view, source, _| {
        let at = source.span(1..7).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let shape =
            semantic_shape_root_with_work(view, ShapeRoot::Nominal("Transcript"), at, &mut |_| {
                Ok(())
            })
            .unwrap();
        let mut charges = Vec::new();
        let expected = closed_catalog_empty_with_work(view, Some(&scope), &shape, &mut |count| {
            charges.push(count);
            Ok(())
        })
        .unwrap()
        .unwrap();
        assert!(expected.nodes > 0);
        assert!(charges.iter().sum::<usize>() > 0);
        for refused in 0..charges.len() {
            let refusal = invalid(at, "closed certificate charge refused");
            let mut calls = 0;
            let mut work = 0;
            let actual = closed_catalog_empty_with_work(view, Some(&scope), &shape, &mut |count| {
                assert_eq!(count, charges[calls]);
                work += count;
                calls += 1;
                if calls == refused + 1 {
                    Err(refusal.clone())
                } else {
                    Ok(())
                }
            });
            assert_eq!(actual.unwrap_err(), refusal);
            assert_eq!(calls, refused + 1);
            assert_eq!(work, charges[..=refused].iter().sum::<usize>());
        }
        assert_eq!(closed(view, Some(&scope), &shape), Some(expected));
    });
}
