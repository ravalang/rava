use super::*;
use crate::elaboration::checked_rows::headers::ImportedNominal;
use crate::package::interface::admission::Budget;
use rava_source::identity::{ModuleIdentity, SymbolKind};
use std::collections::BTreeSet;

fn nominal_name(checker: &Checker<'_>, authored: &str) -> String {
    checker
        .concepts
        .iter()
        .find(|(_, concept)| concept.declaration.name == [authored])
        .unwrap()
        .0
        .clone()
}

fn install_imported(checker: &mut Checker<'_>, authored: &str) -> String {
    let name = nominal_name(checker, authored);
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
    checker
        .imported_headers
        .nominals
        .sort_by(|a, b| a.name.cmp(&b.name));
    name
}

fn same_shape(ordinary: SemanticShape<'_>, scoped: SemanticShape<'_>) {
    assert_eq!(scoped.kind(), ordinary.kind());
    assert_eq!(scoped.catalog_name(), ordinary.catalog_name());
    assert_eq!(scoped.source_private(), ordinary.source_private());
    assert_eq!(scoped.representation(), ordinary.representation());
    assert_eq!(scoped.construction(), ordinary.construction());
    assert_eq!(scoped.parameters(), ordinary.parameters());
    assert!(std::ptr::eq(scoped.parameters(), ordinary.parameters()));
    assert_eq!(scoped.arguments(), ordinary.arguments());
    assert!(std::ptr::eq(scoped.arguments(), ordinary.arguments()));
    assert_eq!(scoped.at, ordinary.at);
    match (ordinary.members, scoped.members) {
        (Members::Empty, Members::Empty) => {}
        (Members::Checked(a), Members::Checked(b)) => assert!(std::ptr::eq(a, b)),
        (Members::Fixed(a), Members::Fixed(b)) => assert!(std::ptr::eq(a, b)),
        (Members::Resource(a), Members::Resource(b)) => assert!(std::ptr::eq(a, b)),
        _ => panic!("the scope changed the original member provider"),
    }
    match (ordinary.declaration(), scoped.declaration()) {
        (Some(a), Some(b)) => assert!(std::ptr::eq(a, b)),
        (None, None) => {}
        _ => panic!("the scope changed checked declaration authority"),
    }
    match (ordinary.resource(), scoped.resource()) {
        (Some(a), Some(b)) => assert!(std::ptr::eq(a, b)),
        (None, None) => {}
        _ => panic!("the scope changed original catalog authority"),
    }
    match (ordinary.validation_rule(), scoped.validation_rule()) {
        (Some(a), Some(b)) => {
            assert!(std::ptr::eq(a.subject(), b.subject()));
            assert!(std::ptr::eq(a.fingerprint(), b.fingerprint()));
            assert_eq!(a.span(), b.span());
            assert_eq!(a.declaration(), b.declaration());
        }
        (None, None) => {}
        _ => panic!("the scope changed validation authority"),
    }
    assert_eq!(materialize(scoped.recipe()), materialize(ordinary.recipe()));
    let mut ordinary = ordinary.members();
    let mut scoped = scoped.members();
    loop {
        match (
            ordinary.next_with_work(&mut |_| Ok(())).unwrap(),
            scoped.next_with_work(&mut |_| Ok(())).unwrap(),
        ) {
            (Some(a), Some(b)) => {
                assert!(std::ptr::eq(a.name(), b.name()));
                assert_eq!(a.span(), b.span());
                assert_eq!(a.modifier(), b.modifier());
                assert_eq!(a.access(), b.access());
                assert_eq!(a.recipe().map(materialize), b.recipe().map(materialize));
            }
            (None, None) => break,
            _ => panic!("the scope changed the member inventory or order"),
        }
    }
    assert!(scoped.next_with_work(&mut |_| Ok(())).unwrap().is_none());
}

fn compare<'a, 'm>(
    view: checked_rows::CheckedRowView<'a, 'm>,
    root: ShapeRoot<'a>,
    scope: Option<&CatalogScope<'_, '_>>,
    at: Span,
) -> SemanticShape<'a> {
    let ordinary = semantic_shape_root_with_work(view, root, at, &mut |_| Ok(())).unwrap();
    let scoped = semantic_shape_scoped_with_work(view, root, scope, at, &mut |_| Ok(())).unwrap();
    same_shape(ordinary, scoped);
    scoped
}

fn same_refusal(
    view: checked_rows::CheckedRowView<'_, '_>,
    root: ShapeRoot<'_>,
    scope: Option<&CatalogScope<'_, '_>>,
    at: Span,
) {
    let ordinary = semantic_shape_root_with_work(view, root, at, &mut |_| Ok(()))
        .err()
        .expect("ordinary authority must refuse this input");
    let scoped = semantic_shape_scoped_with_work(view, root, scope, at, &mut |_| Ok(()))
        .err()
        .expect("the scope cannot repair refused authority");
    assert_eq!(format!("{scoped:?}"), format!("{ordinary:?}"));
    assert_eq!(scoped.code, "E_METADATA");
    assert_eq!(scoped.labels[0].span, at);
    scoped.explanation.as_ref().unwrap().validate().unwrap();
}

// Independent provider-priority oracle. Do not use the optimized selector to
// decide which descriptor the scoped resolver should return.
#[derive(Clone, Copy)]
enum Winner {
    Fixed(&'static FixedShape),
    Nat,
    Resource(&'static rava_core::resources::Shape),
}
fn winner(name: &str) -> Winner {
    if let Some(shape) = basic::SHAPES.iter().find(|shape| shape.name == name) {
        return Winner::Fixed(shape);
    }
    if name == "Nat" {
        return Winner::Nat;
    }
    let tree = tree::SEMANTIC_SHAPES
        .iter()
        .find(|shape| shape.name == name);
    if let Some(shape) = tree.filter(|shape| shape.kind == ShapeKind::Variant) {
        return Winner::Fixed(shape);
    }
    if let Some(shape) = crate::elaboration::resources::semantic_shapes()
        .iter()
        .find(|shape| shape.name == name)
    {
        return Winner::Resource(shape);
    }
    if let Some(shape) = narrative::SEMANTIC_SHAPES
        .iter()
        .find(|shape| shape.name == name)
    {
        return Winner::Fixed(shape);
    }
    Winner::Fixed(tree.unwrap())
}
fn catalog_names() -> BTreeSet<&'static str> {
    basic::SHAPES
        .iter()
        .map(|shape| shape.name)
        .chain(["Nat"])
        .chain(tree::SEMANTIC_SHAPES.iter().map(|shape| shape.name))
        .chain(
            crate::elaboration::resources::semantic_shapes()
                .iter()
                .map(|shape| shape.name),
        )
        .chain(narrative::SEMANTIC_SHAPES.iter().map(|shape| shape.name))
        .collect()
}

#[test]
fn every_catalog_winner_keeps_original_identity_fresh_actuals_members_and_errors() {
    local(super::authority::RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        install_imported(&mut checker, "PrivateCarrier");
        let view = checked_rows::CheckedRowView::new(&checker);
        assert!(!checker.concepts.is_empty());
        assert!(!checker.declarations.is_empty());
        assert!(!checker.imported_headers.nominals.is_empty());
        assert!(!checker.standard_intrinsics.declarations.is_empty());
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let at = source.span(1..7).unwrap();
        for name in catalog_names() {
            let expected = winner(name);
            let arity = match expected {
                Winner::Fixed(shape) => shape.arity,
                Winner::Nat => 0,
                Winner::Resource(shape) => shape.generics.len(),
            };
            // Reuse only the namespace certificate, never a root or its actuals.
            for seed in [Ty::Int, Ty::named("Option", vec![Ty::String])] {
                let actuals = (0..arity)
                    .map(|index| {
                        if index % 2 == 0 {
                            seed.clone()
                        } else {
                            Ty::Bool
                        }
                    })
                    .collect();
                let ty = Ty::named(name, actuals);
                let shape = compare(view, ShapeRoot::Type(&ty), Some(&scope), at);
                assert!(shape.declaration().is_none(), "{name}");
                assert!(matches!(shape.root, ShapeRoot::Type(root) if std::ptr::eq(root, &ty)));
                match expected {
                    Winner::Fixed(fixed) => {
                        assert_eq!(shape.kind(), fixed.kind, "{name}");
                        assert_eq!(shape.source_private(), fixed.private, "{name}");
                        let Members::Fixed(members) = shape.members else {
                            panic!("{name}")
                        };
                        assert_eq!(members.len(), fixed.members.len(), "{name}");
                        assert_eq!(shape.catalog_name(), Some(fixed.name));
                    }
                    Winner::Nat => {
                        assert_eq!(shape.kind(), ShapeKind::Scalar);
                        assert!(shape.catalog_name().is_none());
                        assert!(matches!(shape.members, Members::Empty));
                    }
                    Winner::Resource(resource) => {
                        assert!(std::ptr::eq(shape.resource().unwrap(), resource), "{name}");
                        assert_eq!(shape.source_private(), resource.kind == "opaque");
                    }
                }
            }
            for wrong_arity in [arity + 1, arity.saturating_sub(1)] {
                if wrong_arity == arity {
                    continue;
                }
                let wrong = Ty::named(name, vec![Ty::Int; wrong_arity]);
                same_refusal(view, ShapeRoot::Type(&wrong), Some(&scope), at);
            }
            if arity == 0 {
                compare(view, ShapeRoot::Nominal(name), Some(&scope), at);
            } else {
                same_refusal(view, ShapeRoot::Nominal(name), Some(&scope), at);
            }
        }
    });
}

#[test]
fn collision_in_each_complete_inventory_prevents_scope_publication() {
    local(super::authority::RECORDS, |view, source, _| {
        let checker = view.checker();
        let name = nominal_name(checker, "PrivateCarrier");
        let at = source.span(1..7).unwrap();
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
            assert!(
                CatalogScope::prepare(changed, &mut |_| Ok(()))
                    .unwrap()
                    .is_none(),
                "inventory {inventory}"
            );
            // An incomplete or unmatched original receiving declaration must
            // retain the ordinary error rather than recover through Index.
            same_refusal(changed, ShapeRoot::Nominal("Index"), None, at);
        }
        assert!(
            CatalogScope::prepare(view, &mut |_| Ok(()))
                .unwrap()
                .is_some()
        );
    });
}

#[test]
fn nonnominal_origin_collision_declines_conservatively_without_changing_fallback() {
    local(super::authority::RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let name = nominal_name(&checker, "PrivateCarrier");
        let at = source.span(1..7).unwrap();
        for kind in [SymbolKind::Alias, SymbolKind::Function, SymbolKind::Rule] {
            let mut origin = checker.standard_intrinsics.declarations[&name].clone();
            origin.key.kind = kind;
            checker
                .standard_intrinsics
                .declarations
                .insert("Index".into(), origin);
            let view = checked_rows::CheckedRowView::new(&checker);
            let scope = CatalogScope::prepare(view, &mut |_| Ok(())).unwrap();
            assert!(scope.is_none());
            let shape = compare(view, ShapeRoot::Nominal("Index"), scope.as_ref(), at);
            assert_eq!(shape.catalog_name(), Some("Index"));
            assert!(shape.declaration().is_none());
        }
    });
}

#[test]
fn absent_catalog_names_still_resolve_checked_imported_and_generic_source_authority() {
    local(super::authority::RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let imported = install_imported(&mut checker, "PrivateCarrier");
        let view = checked_rows::CheckedRowView::new(&checker);
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let at = source.span(1..7).unwrap();
        for (name, concept) in &checker.concepts {
            let ty = Ty::named(name, vec![Ty::String; concept.parameters.len()]);
            let shape = compare(view, ShapeRoot::Type(&ty), Some(&scope), at);
            assert!(std::ptr::eq(
                shape.declaration().unwrap(),
                &concept.declaration
            ));
        }
        let shape = compare(view, ShapeRoot::Nominal(&imported), Some(&scope), at);
        assert_eq!(shape.construction(), Some(Construction::Owner));
        let member = shape
            .members()
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(member.access(), MemberAccess::Owner);
        assert_eq!(source.slice(member.modifier().unwrap()).unwrap(), "private");
        assert!(source.slice(member.span()).unwrap().contains("value"));
        let rule = checker.rules.keys().next().unwrap();
        let ty = Ty::named(&format!("$Validated:{rule}"), vec![Ty::Int]);
        compare(view, ShapeRoot::Type(&ty), Some(&scope), at);
    });
}

#[test]
fn unknown_kernel_validated_and_wrong_arities_keep_original_byte_diagnostics() {
    // The query span follows a multibyte original prefix; it is never a scalar
    // character offset or an invented temporary type's source location.
    checked("domain App\n", |checker, _| {
        let source = SourceStore::default()
            .add(
                "scope-at.rava",
                "éλ tail".as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let at = source.span(5..9).unwrap();
        assert_eq!(source.slice(at).unwrap(), "tail");
        let view = checked_rows::CheckedRowView::new(checker);
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let long = "unregistered".repeat(1024);
        for name in [
            "",
            "λ",
            "absent-λ",
            long.as_str(),
            "$Validated:absent",
            crate::standard_intrinsics::ARGUMENTS_KERNEL,
        ] {
            same_refusal(view, ShapeRoot::Nominal(name), Some(&scope), at);
            let ty = Ty::named(name, vec![Ty::Int]);
            same_refusal(view, ShapeRoot::Type(&ty), Some(&scope), at);
        }
        for ty in [Ty::Var(17), Ty::rigid(23, "CallerOnly")] {
            same_refusal(view, ShapeRoot::Type(&ty), Some(&scope), at);
        }
    });
}

#[test]
fn foreign_row_scope_cannot_override_checked_shadow_or_incomplete_layout() {
    local(super::authority::RECORDS, |view, source, _| {
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let mut checker = view.checker().clone();
        let name = nominal_name(&checker, "PrivateCarrier");
        let original = checker.concepts.remove(&name).unwrap();
        let origin = checker
            .standard_intrinsics
            .declarations
            .remove(&name)
            .unwrap();
        checker.concepts.insert("Index".into(), original);
        checker
            .standard_intrinsics
            .declarations
            .insert("Index".into(), origin);
        let at = source.span(1..7).unwrap();
        let shape = compare(
            checked_rows::CheckedRowView::new(&checker),
            ShapeRoot::Nominal("Index"),
            Some(&scope),
            at,
        );
        assert_eq!(shape.declaration().unwrap().name, ["PrivateCarrier"]);
        assert!(shape.catalog_name().is_none());
        for mutation in 0..3 {
            let mut changed = checker.clone();
            let concept = changed.concepts.get_mut("Index").unwrap();
            match mutation {
                0 => concept.declaration_span = at,
                1 => concept.declaration.kind = SymbolKind::Variant,
                _ => {
                    concept.declaration.module = ModuleIdentity::Project {
                        domain: "App".into(),
                    }
                }
            }
            same_refusal(
                checked_rows::CheckedRowView::new(&changed),
                ShapeRoot::Nominal("Index"),
                Some(&scope),
                at,
            );
        }
        checker.concepts.remove("Index");
        same_refusal(
            checked_rows::CheckedRowView::new(&checker),
            ShapeRoot::Nominal("Index"),
            Some(&scope),
            at,
        );
        checker.standard_intrinsics.declarations.remove("Index");
        let declaration = checker.declarations.remove(&name).unwrap();
        checker.declarations.insert("Index".into(), declaration);
        same_refusal(
            checked_rows::CheckedRowView::new(&checker),
            ShapeRoot::Nominal("Index"),
            Some(&scope),
            at,
        );
    });
}

#[test]
fn scoped_imported_lookup_keeps_owner_kind_span_and_missing_ownership_guards() {
    local(super::authority::RECORDS, |view, source, _| {
        let foreign_scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let mut checker = view.checker().clone();
        let name = install_imported(&mut checker, "PrivateCarrier");
        let at = source.span(1..7).unwrap();
        for mutation in 0..6 {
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
                4 => {
                    changed.standard_intrinsics.declarations.remove(&name);
                }
                _ => changed.imported_headers.nominals.clear(),
            }
            let changed_view = checked_rows::CheckedRowView::new(&changed);
            let own_scope = CatalogScope::prepare(changed_view, &mut |_| Ok(()))
                .unwrap()
                .unwrap();
            for scope in [&own_scope, &foreign_scope] {
                same_refusal(changed_view, ShapeRoot::Nominal(&name), Some(scope), at);
            }
        }
    });
}

#[test]
fn failed_original_ownership_never_publishes_scope_or_repairs_checked_authority() {
    local(super::authority::RECORDS, |view, source, _| {
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let mut changed = view.checker().clone();
        let name = nominal_name(&changed, "PrivateCarrier");
        let at = source.span(1..7).unwrap();
        changed.standard_intrinsics.source_ownership =
            Some(Err(invalid(at, "test original ownership failure")));
        let changed = checked_rows::CheckedRowView::new(&changed);
        assert!(
            CatalogScope::prepare(changed, &mut |_| Ok(()))
                .unwrap()
                .is_none()
        );
        same_refusal(changed, ShapeRoot::Nominal(&name), Some(&scope), at);
        compare(changed, ShapeRoot::Nominal("Index"), None, at);
    });
}

#[test]
fn successful_kernel_uses_ordinary_attestation_even_with_a_prepared_scope() {
    use crate::package::local::all_rows::standard::test_support as support;
    let package = support::ordinary(&["Rava.Arguments", "Rava.String"]);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.check_all().unwrap();
    let name = nominal_name(&checker, "ScalarRange");
    let at = checker.concepts[&name].declaration_span;
    let view = checked_rows::CheckedRowView::new(&checker);
    let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
        .unwrap()
        .unwrap();
    let kernel = crate::standard_intrinsics::ARGUMENTS_KERNEL;
    let shape = compare(view, ShapeRoot::Nominal(kernel), Some(&scope), at);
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
        let changed_view = checked_rows::CheckedRowView::new(&changed);
        let own_scope = CatalogScope::prepare(changed_view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        same_refusal(
            changed_view,
            ShapeRoot::Nominal(kernel),
            Some(&own_scope),
            at,
        );
        same_refusal(changed_view, ShapeRoot::Nominal(kernel), Some(&scope), at);
    }
}

#[test]
fn scope_workspace_is_nonzero_and_exact_metadata_admission_precedes_construction() {
    local(super::authority::RECORDS, |view, source, baseline| {
        let at = source.span(1..7).unwrap();
        let retained =
            size_of::<CatalogScope<'_, '_>>() + size_of::<Option<CatalogScope<'_, '_>>>();
        let preparation = catalog_scope_workspace_bytes();
        let lookup = shape_query_workspace_bytes();
        assert!(preparation > retained);
        assert!(lookup > size_of::<SemanticShape<'_>>());
        let live = baseline + retained;
        let total = live + preparation.max(lookup);
        let mut exact = Budget::new(total, at);
        exact.reserve(live).unwrap();
        exact.reserve(preparation).unwrap();
        let scope = CatalogScope::prepare(view, &mut |_| Ok(()))
            .unwrap()
            .unwrap();
        exact.release(preparation);
        exact.reserve(lookup).unwrap();
        compare(view, ShapeRoot::Nominal("Index"), Some(&scope), at);
        assert_eq!(exact.peak(), total);
        let mut short = Budget::new(total - 1, at);
        short.reserve(live).unwrap();
        let error = match short.reserve(preparation) {
            Err(error) => error,
            Ok(()) => {
                short.release(preparation);
                short.reserve(lookup).unwrap_err()
            }
        };
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, at);
        let explanation = error.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value,
            rava_source::diagnostic::FactValue::Budget { name, maximum: Some(maximum), observed: Some(observed) }
                if name == "resolved interface metadata bytes" && *maximum == (total - 1) as u64 && *observed == total as u64
        )));
    });
}
