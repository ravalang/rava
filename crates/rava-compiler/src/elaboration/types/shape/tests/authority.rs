use super::*;
use rava_source::identity::{ModuleIdentity, SymbolKind};

pub(super) const RECORDS: &str = "domain App\npublic closed type Box with any T, Unused has\n  item of T\n  and next of Option of (Box of (T, Unused))\npublic type Phantom with any Used, Ignored has\n  item of Used\npublic type PrivateCarrier has\n  private value of Int\ntype ParentOnly has\n  value of Int\ntype Choice with any T is either\n  Ready\n  or More with T\nrule positive for Int =\n  it > 0\n";

fn nominal<'a>(checker: &'a Checker<'_>, authored: &str) -> (&'a str, &'a CheckedConcept) {
    checker
        .concepts
        .iter()
        .find(|(_, concept)| concept.declaration.name == [authored])
        .map(|(name, concept)| (name.as_str(), concept))
        .unwrap()
}

#[test]
fn completed_local_members_borrow_original_names_types_spans_and_caller_actuals() {
    local(RECORDS, |view, source, _| {
        let checker = view.checker();
        let at = source.span(0..0).unwrap();
        let (name, concept) = nominal(checker, "Box");
        assert!(matches!(
            concept.declaration.module,
            ModuleIdentity::Local { .. }
        ));
        let (parent_name, _) = nominal(checker, "ParentOnly");
        let ty = Ty::named(
            name,
            vec![
                Ty::named(parent_name, vec![]),
                Ty::rigid(concept.parameters[0], "CallerOnly"),
            ],
        );
        let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
        assert!(std::ptr::eq(
            shape.declaration().unwrap(),
            &concept.declaration
        ));
        assert!(std::ptr::eq(
            shape.parameters(),
            concept.parameters.as_slice()
        ));
        let Ty::Named(_, arguments) = &ty else {
            unreachable!()
        };
        assert!(std::ptr::eq(shape.arguments(), arguments.as_slice()));
        assert_eq!(shape.representation(), Some(Representation::Closed));
        assert_eq!(shape.construction(), Some(Construction::Owner));
        let CheckedMembers::Record(fields) = &concept.members else {
            unreachable!()
        };
        let ordinary = checker.fields(&ty, at).unwrap();
        let mut members = shape.members();
        for (ordinal, field) in fields.iter().enumerate() {
            let member = members.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
            assert!(std::ptr::eq(member.name(), field.name.as_str()));
            assert_eq!(member.span(), field.source);
            assert_eq!(member.modifier(), field.modifier);
            assert_eq!(member.access(), field.access);
            assert!(source.slice(member.span()).is_ok());
            assert_eq!(materialize(member.recipe().unwrap()), ordinary[ordinal].1);
        }
        assert!(members.next_with_work(&mut |_| Ok(())).unwrap().is_none());
        assert_eq!(fields[0].access, MemberAccess::Owner);
        let member = shape
            .members()
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap();
        match member
            .recipe()
            .unwrap()
            .node_with_work(&mut |_| Ok(()))
            .unwrap()
        {
            RecipeNode::Argument { ordinal, value } => {
                assert_eq!(ordinal, 0);
                assert!(std::ptr::eq(value, &arguments[0]));
            }
            _ => panic!("checked generic occurrence retains its caller ordinal"),
        }
        let actual = Ty::rigid(concept.parameters[1], "IndependentCaller");
        let swap = Ty::named(name, vec![actual, Ty::String]);
        let shape = semantic_shape_with_work(view, &swap, at, &mut |_| Ok(())).unwrap();
        let member = shape
            .members()
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap();
        let Ty::Named(_, arguments) = &swap else {
            unreachable!()
        };
        assert_eq!(materialize(member.recipe().unwrap()), arguments[0]);
        let (phantom, _) = nominal(checker, "Phantom");
        let ty = Ty::named(
            phantom,
            vec![Ty::Int, Ty::named("AbsentPhantomActual", vec![])],
        );
        let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
        let member = shape
            .members()
            .next_with_work(&mut |_| Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(materialize(member.recipe().unwrap()), Ty::Int);
        let (choice, concept) = nominal(checker, "Choice");
        let ty = Ty::named(choice, vec![Ty::Bool]);
        let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
        let CheckedMembers::Variant(cases) = &concept.members else {
            unreachable!()
        };
        let mut members = shape.members();
        let first = members.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        assert_eq!(first.span(), cases[0].2);
        assert!(first.recipe().is_none());
        let second = members.next_with_work(&mut |_| Ok(())).unwrap().unwrap();
        assert_eq!(second.span(), cases[1].2);
        assert_eq!(materialize(second.recipe().unwrap()), Ty::Bool);
        let (name, _) = nominal(checker, "Box");
        let ty = Ty::named(name, vec![Ty::Int, Ty::String]);
        assert_eq!(
            checker.source_fields(&ty, at).unwrap(),
            checker.fields(&ty, at).unwrap()
        );
        let outside = SourceStore::default()
            .add("outside-shape.rava", b"outside", SourceLimit::default())
            .unwrap();
        let outside_at = outside.span(0..7).unwrap();
        let error = checker.source_fields(&ty, outside_at).unwrap_err();
        // This snapshot is absent from the admitted original-owner table, so
        // presentation keeps its existing missing-caller refusal.
        assert_eq!(error.code, "E_CORE", "{error:?}");
        error.explanation.as_ref().unwrap().validate().unwrap();
    });
}

#[test]
fn completed_foreign_local_queries_keep_closed_private_case_and_original_span_authority() {
    use crate::elaboration::checked_rows::{RowAuthorities, check_row_with_imports};
    use crate::package::local::all_rows::link::{
        LinkedRow,
        tests::{graph, with_owned_row},
    };
    let parent =
        "domain App\nimport Library.Child as Lib\npublic def answer() ret Int =\n  return 42\n";
    let child = "domain Child\npublic closed type Box with any T has\n  item of T\npublic type Mixed with any T has\n  item of T\n  and private secret of Int\npublic type Choice with any T is either\n  Ready\n  or More with T\n";
    let modules = graph(parent, child, None, &[]);
    with_owned_row(&modules, |routes, mut imports, _store, extra| {
        let at = routes.plan().sources()[0].source.span(0..0).unwrap();
        let linked = LinkedRow::new(routes, &mut imports, extra).unwrap();
        let (module, calls) = linked.into_parts();
        let summary = check_row_with_imports(
            module,
            calls,
            RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            imports,
            extra + routes.modules().metadata_bytes() + routes.metadata_bytes(),
        )
        .unwrap_or_else(|errors| panic!("{errors:#?}"));
        let c = summary.view().checker();
        let imported = |name: &str| {
            c.imported_headers
                .nominals
                .iter()
                .find(|row| row.concept.declaration.name == [name])
                .unwrap()
        };
        let closed = imported("Box");
        let ty = Ty::named(&closed.name, vec![Ty::String]);
        assert!(std::ptr::eq(
            c.checked_concept(&closed.name).unwrap(),
            &closed.concept
        ));
        let fields = c.fields(&ty, at).unwrap();
        assert_eq!(fields[0].0, "item");
        assert_eq!(fields[0].1, Ty::String);
        let CheckedMembers::Record(original) = &closed.concept.members else {
            panic!()
        };
        assert_eq!(fields[0].2, original[0].source);
        let shape = semantic_shape_with_work(summary.view(), &ty, at, &mut |_| Ok(())).unwrap();
        assert!(std::ptr::eq(
            shape.declaration().unwrap(),
            &closed.concept.declaration
        ));
        for error in [
            c.source_fields(&ty, at).unwrap_err(),
            c.source_construction(&ty, at).unwrap_err(),
        ] {
            assert_eq!(error.code, "E_PRIVATE", "{error:?}");
            assert_eq!(error.rule, Some("R065"));
            assert!(
                error
                    .labels
                    .iter()
                    .any(|label| label.primary && label.span == at)
            );
            assert!(
                error
                    .labels
                    .iter()
                    .any(|label| !label.primary && label.span == closed.name_span)
            );
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
        let mixed = imported("Mixed");
        let ty = Ty::named(&mixed.name, vec![Ty::Bool]);
        assert_eq!(c.fields(&ty, at).unwrap().len(), 2);
        let visible = c.source_fields(&ty, at).unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].0, "item");
        assert_eq!(visible[0].1, Ty::Bool);
        c.source_field_access(&ty, "item", at).unwrap();
        assert_eq!(
            c.source_field_access(&ty, "secret", at).unwrap_err().code,
            "E_PRIVATE"
        );
        assert_eq!(
            c.source_construction(&ty, at).unwrap_err().code,
            "E_PRIVATE"
        );
        let choice = imported("Choice");
        let ty = Ty::named(&choice.name, vec![Ty::String]);
        assert_eq!(
            c.source_cases(&ty, at).unwrap(),
            vec![("Ready".into(), None), ("More".into(), Some(Ty::String))]
        );
        let shape = semantic_shape_with_work(summary.view(), &ty, at, &mut |_| Ok(())).unwrap();
        assert!(std::ptr::eq(
            shape.declaration().unwrap(),
            &choice.concept.declaration
        ));
    });
}

#[test]
fn checked_original_substitution_and_incomplete_layout_refuse_before_catalog_fallback() {
    local(RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let at = source.span(0..0).unwrap();
        let (name, _) = nominal(&checker, "Box");
        let name = name.to_owned();
        let ty = Ty::named(&name, vec![Ty::Int, Ty::String]);
        let before = checker.fields(&ty, at).unwrap();
        let original = checker.concepts.remove(&name).unwrap();
        assert_eq!(checker.fields(&ty, at).unwrap(), before); // Retained source AST fallback.
        assert!(
            semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&checker),
                &ty,
                at,
                &mut |_| Ok(())
            )
            .is_err()
        );
        checker.concepts.insert(name.clone(), original);
        checker.concepts.get_mut(&name).unwrap().declaration_span = at;
        let error = semantic_shape_with_work(
            checked_rows::CheckedRowView::new(&checker),
            &ty,
            at,
            &mut |_| Ok(()),
        )
        .err()
        .unwrap();
        assert_eq!(error.code, "E_METADATA");
        assert_eq!(error.labels[0].span, at);
        checker.concepts.get_mut(&name).unwrap().declaration.kind = SymbolKind::Variant;
        assert!(
            semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&checker),
                &ty,
                at,
                &mut |_| Ok(())
            )
            .is_err()
        );
    });
    local(RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let (name, _) = nominal(&checker, "PrivateCarrier");
        let name = name.to_owned();
        let original = checker.concepts.remove(&name).unwrap();
        let origin = checker
            .standard_intrinsics
            .declarations
            .remove(&name)
            .unwrap();
        // The exact checked owner remains authoritative even when a borrowed
        // receiving spelling equals a catalog resource name.
        checker.concepts.insert("Cell".into(), original);
        checker
            .standard_intrinsics
            .declarations
            .insert("Cell".into(), origin);
        let ty = Ty::named("Cell", vec![]);
        let shape = semantic_shape_with_work(
            checked_rows::CheckedRowView::new(&checker),
            &ty,
            source.span(0..0).unwrap(),
            &mut |_| Ok(()),
        )
        .unwrap();
        assert_eq!(shape.kind(), ShapeKind::Record);
        assert!(shape.resource().is_none() && shape.declaration().is_some());
    });
}

#[test]
fn validated_carrier_joins_exact_local_rule_fingerprint_subject_and_original() {
    local(RECORDS, |view, source, _| {
        let checker = view.checker();
        let at = source.span(0..0).unwrap();
        let (name, rule) = checker.rules.iter().next().unwrap();
        let ty = Ty::named(&format!("$Validated:{name}"), vec![Ty::Int]);
        let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
        let authority = shape.validation_rule().unwrap();
        assert!(std::ptr::eq(authority.subject(), &rule.subject));
        assert!(std::ptr::eq(
            authority.fingerprint(),
            rule.fingerprint.as_str()
        ));
        assert_eq!(authority.span(), rule.declaration.span);
        assert_eq!(authority.declaration().unwrap().kind, SymbolKind::Rule);
        assert_eq!(
            materialize(
                shape
                    .members()
                    .next_with_work(&mut |_| Ok(()))
                    .unwrap()
                    .unwrap()
                    .recipe()
                    .unwrap()
            ),
            Ty::Int
        );
        for ty in [
            Ty::named("$Validated:absent", vec![Ty::Int]),
            Ty::named(&format!("$Validated:{name}"), vec![]),
        ] {
            assert!(semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).is_err());
        }
        let mut changed = checker.clone();
        changed.rules.get_mut(name).unwrap().fingerprint = "bad".into();
        assert!(
            semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&changed),
                &ty,
                at,
                &mut |_| Ok(())
            )
            .is_err()
        );
        changed.rules.get_mut(name).unwrap().fingerprint = rule.fingerprint.clone();
        changed.rules.get_mut(name).unwrap().declaration.span = at;
        assert!(
            semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&changed),
                &ty,
                at,
                &mut |_| Ok(())
            )
            .is_err()
        );
    });
}

#[test]
fn installed_nominal_borrows_the_single_genuine_checked_record_and_private_member() {
    use checked_rows::headers::ImportedNominal;
    local(RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let (name, _) = nominal(&checker, "PrivateCarrier");
        let name = name.to_owned();
        let ty = Ty::named(&name, vec![]);
        let ordinary = checker.fields(&ty, source.span(0..0).unwrap()).unwrap();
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
        let imported = &checker.imported_headers.nominals[0];
        let at = source.span(0..0).unwrap();
        let shape = semantic_shape_with_work(
            checked_rows::CheckedRowView::new(&checker),
            &ty,
            at,
            &mut |_| Ok(()),
        )
        .unwrap();
        assert!(std::ptr::eq(
            shape.declaration().unwrap(),
            &imported.concept.declaration
        ));
        assert_eq!(shape.kind(), ShapeKind::Record);
        assert_eq!(shape.construction(), Some(Construction::Owner));
        assert_eq!(shape.representation(), Some(Representation::Ordinary));
        let CheckedMembers::Record(fields) = &imported.concept.members else {
            unreachable!()
        };
        let member = {
            let mut cursor = shape.members();
            cursor.next_with_work(&mut |_| Ok(())).unwrap().unwrap()
        };
        assert!(std::ptr::eq(member.name(), fields[0].name.as_str()));
        assert_eq!(member.access(), MemberAccess::Owner);
        assert_eq!(member.span(), fields[0].source);
        assert_eq!(source.slice(member.modifier().unwrap()).unwrap(), "private");
        assert_eq!(materialize(member.recipe().unwrap()), ordinary[0].1);

        let mut changed = checker.clone();
        changed.imported_headers.nominals[0]
            .concept
            .declaration
            .module = ModuleIdentity::Project {
            domain: "App".into(),
        };
        for changed in [
            changed,
            {
                let mut changed = checker.clone();
                changed.imported_headers.nominals[0]
                    .concept
                    .declaration_span = at;
                changed
            },
            {
                let mut changed = checker.clone();
                changed.standard_intrinsics.source_ownership = None;
                changed
            },
        ] {
            let error = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&changed),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, at);
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
        assert_eq!(source.slice(imported.name_span).unwrap(), "PrivateCarrier");
        assert_eq!(imported.concept.declaration_span, declaration.span);
    });
}

#[test]
fn installed_private_rule_identity_and_callable_keep_exact_checked_authority() {
    use checked_rows::headers::{ImportedOriginal, ImportedRule};
    local(RECORDS, |view, source, _| {
        let mut checker = view.checker().clone();
        let name = checker.rules.keys().next().unwrap().clone();
        let rule = checker.rules.remove(&name).unwrap();
        let function = rule.function;
        let origin = &checker.standard_intrinsics.symbols[&(SymbolKind::Rule, name.clone())];
        assert!(!origin.public);
        checker.imported_headers.rules.push(ImportedRule {
            original: ImportedOriginal {
                name: name.clone(),
                key: origin.key.clone(),
                _public: origin.public,
                name_span: rule.declaration.name_span,
                declaration_span: rule.declaration.span,
            },
            subject: rule.subject,
            fingerprint: rule.fingerprint,
            dependencies: rule.dependencies,
            selector: rule.selector,
            policy: rule.policy,
            threshold: rule.threshold,
            function: None,
        });
        let at = source.span(0..0).unwrap();
        let ty = Ty::named(&format!("$Validated:{name}"), vec![Ty::Int]);
        for callable in [None, Some(function)] {
            checker.imported_headers.rules[0].function = callable;
            let imported = &checker.imported_headers.rules[0];
            let authority = {
                let shape = semantic_shape_with_work(
                    checked_rows::CheckedRowView::new(&checker),
                    &ty,
                    at,
                    &mut |_| Ok(()),
                )
                .unwrap();
                assert_eq!(shape.kind(), ShapeKind::Record);
                let member = shape
                    .members()
                    .next_with_work(&mut |_| Ok(()))
                    .unwrap()
                    .unwrap();
                assert_eq!(materialize(member.recipe().unwrap()), Ty::Int);
                shape.validation_rule().unwrap()
            };
            assert!(std::ptr::eq(authority.subject(), &imported.subject));
            assert!(std::ptr::eq(
                authority.fingerprint(),
                imported.fingerprint.as_str()
            ));
            assert_eq!(authority.declaration().unwrap(), &imported.original.key);
            assert_eq!(authority.span(), imported.original.declaration_span);
        }
        for changed in [
            {
                let mut changed = checker.clone();
                changed.imported_headers.rules[0].original.key.module = ModuleIdentity::Project {
                    domain: "App".into(),
                };
                changed
            },
            {
                let mut changed = checker.clone();
                changed.imported_headers.rules[0].original.declaration_span = at;
                changed
            },
            {
                let mut changed = checker.clone();
                changed.imported_headers.rules[0].fingerprint = "bad".into();
                changed
            },
            {
                let mut changed = checker.clone();
                changed.standard_intrinsics.source_ownership = None;
                changed
            },
        ] {
            let error = semantic_shape_with_work(
                checked_rows::CheckedRowView::new(&changed),
                &ty,
                at,
                &mut |_| Ok(()),
            )
            .err()
            .unwrap();
            assert_eq!(error.code, "E_METADATA");
            assert_eq!(error.labels[0].span, at);
            error.explanation.as_ref().unwrap().validate().unwrap();
        }
        assert_eq!(
            source
                .slice(checker.imported_headers.rules[0].original.name_span)
                .unwrap(),
            "positive"
        );
    });
}

#[test]
fn captured_standard_nominal_and_arguments_keep_exact_original_authority() {
    use crate::package::local::all_rows::standard::test_support as support;
    let package = support::ordinary(&["Rava.Arguments", "Rava.String"]);
    let (module, calls) = package.linked_with_standard(true, None).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &calls).unwrap();
    checker.check_all().unwrap();
    let (name, concept) = nominal(&checker, "ScalarRange");
    let at = concept.declaration_span;
    let ty = Ty::named(name, vec![]);
    let view = checked_rows::CheckedRowView::new(&checker);
    let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
    assert!(std::ptr::eq(
        shape.declaration().unwrap(),
        &concept.declaration
    ));
    assert!(
        matches!(&shape.declaration().unwrap().module, ModuleIdentity::Standard { domain, .. } if domain == "Rava.String")
    );
    let ty = Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![]);
    let shape = semantic_shape_with_work(view, &ty, at, &mut |_| Ok(())).unwrap();
    assert_eq!(shape.kind(), ShapeKind::Opaque);
    assert!(shape.resource().is_none());
    let mut changed = checker.clone();
    changed
        .standard_intrinsics
        .declarations
        .get_mut(crate::standard_intrinsics::ARGUMENTS_KERNEL)
        .unwrap()
        .key
        .module = ModuleIdentity::Project {
        domain: "Rava.Arguments".into(),
    };
    assert!(
        semantic_shape_with_work(
            checked_rows::CheckedRowView::new(&changed),
            &ty,
            at,
            &mut |_| Ok(())
        )
        .is_err()
    );
}
