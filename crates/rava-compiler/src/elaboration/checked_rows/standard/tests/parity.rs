use super::*;
use crate::elaboration::checked_rows::headers::{
    AdmittedHeader, HeaderComparison, HeaderKind, HeaderMembers, HeaderNominal, HeaderSignature,
};
use crate::package::local::immutable::CapturedStandardInput;

fn signature(actual: &HeaderSignature<'_>, expected: &HeaderSignature<'_>) {
    assert_eq!(
        actual
            .parameters
            .iter()
            .map(|p| (p.label, &p.ty))
            .collect::<Vec<_>>(),
        expected
            .parameters
            .iter()
            .map(|p| (p.label, &p.ty))
            .collect::<Vec<_>>(),
    );
    assert_eq!(actual.result, expected.result);
    assert_eq!(actual.effects, expected.effects);
    assert_eq!(actual.generics, expected.generics);
    assert_eq!(actual.constraints, expected.constraints);
    assert_eq!(actual.origins.name, expected.origins.name);
    assert_eq!(actual.origins.parameters, expected.origins.parameters);
    assert_eq!(actual.origins.result, expected.origins.result);
    assert_eq!(actual.origins.constraints, expected.origins.constraints);
    assert_eq!(actual.origins.effects, expected.origins.effects);
}
fn nominal(actual: &HeaderNominal<'_>, expected: &HeaderNominal<'_>) {
    assert_eq!(
        actual
            .generics
            .iter()
            .map(|p| (&p.name, p.span))
            .collect::<Vec<_>>(),
        expected
            .generics
            .iter()
            .map(|p| (&p.name, p.span))
            .collect::<Vec<_>>(),
    );
    assert_eq!(actual.representation, expected.representation);
    assert_eq!(actual.construction, expected.construction);
    assert_eq!(actual.comparison_safe, expected.comparison_safe);
    match (&actual.members, &expected.members) {
        (HeaderMembers::Record(actual), HeaderMembers::Record(expected)) => {
            assert_eq!(actual.len(), expected.len());
            for (actual, expected) in actual.iter().zip(expected) {
                assert_eq!(actual.name, expected.name);
                assert_eq!(actual.ty, expected.ty);
                assert_eq!(actual.access, expected.access);
                assert_eq!(actual.source, expected.source);
                assert_eq!(actual.modifier, expected.modifier);
            }
        }
        (HeaderMembers::Variant(actual), HeaderMembers::Variant(expected)) => {
            assert_eq!(actual.len(), expected.len());
            for (actual, expected) in actual.iter().zip(expected) {
                assert_eq!(actual.name, expected.name);
                assert_eq!(actual.payload, expected.payload);
                assert_eq!(actual.source, expected.source);
            }
        }
        _ => panic!("ordinary nominal member kind differs"),
    }
    match (&actual.comparison, &expected.comparison) {
        (HeaderComparison::Structural, HeaderComparison::Structural)
        | (HeaderComparison::None, HeaderComparison::None) => {}
        (
            HeaderComparison::Selected {
                capability: actual_capability,
                function: actual_function,
                generic_to_owner: actual_mapping,
                result: actual_result,
                requirements: actual_requirements,
                target_span: actual_target,
                key_span: actual_key,
                clause_span: actual_clause,
            },
            HeaderComparison::Selected {
                capability: expected_capability,
                function: expected_function,
                generic_to_owner: expected_mapping,
                result: expected_result,
                requirements: expected_requirements,
                target_span: expected_target,
                key_span: expected_key,
                clause_span: expected_clause,
            },
        ) => {
            assert_eq!(actual_capability, expected_capability);
            assert_eq!(actual_function, expected_function);
            assert_eq!(actual_mapping, expected_mapping);
            assert_eq!(actual_result, expected_result);
            assert_eq!(actual_requirements, expected_requirements);
            assert_eq!(actual_target, expected_target);
            assert_eq!(actual_key, expected_key);
            assert_eq!(actual_clause, expected_clause);
        }
        _ => panic!("ordinary nominal comparison differs"),
    }
}
fn header(actual: &AdmittedHeader<'_>, expected: &AdmittedHeader<'_>) {
    assert_eq!(actual.key(), expected.key());
    assert_eq!(actual.public(), expected.public());
    assert_eq!(actual.declaration_span(), expected.declaration_span());
    assert_eq!(actual.name_span(), expected.name_span());
    match (actual.kind(), expected.kind()) {
        (HeaderKind::Nominal(actual), HeaderKind::Nominal(expected)) => nominal(actual, expected),
        (HeaderKind::Function(actual), HeaderKind::Function(expected)) => {
            signature(actual, expected)
        }
        (HeaderKind::Alias(actual), HeaderKind::Alias(expected))
        | (HeaderKind::Constant(actual), HeaderKind::Constant(expected))
        | (HeaderKind::Noun(actual), HeaderKind::Noun(expected)) => assert_eq!(actual, expected),
        (HeaderKind::Rule(actual), HeaderKind::Rule(expected)) => {
            assert_eq!(actual.subject, expected.subject);
            assert_eq!(actual.fingerprint, expected.fingerprint);
            assert_eq!(actual.dependencies, expected.dependencies);
            assert_eq!(actual.selector, expected.selector);
            assert_eq!(actual.policy, expected.policy);
            assert_eq!(actual.threshold, expected.threshold);
        }
        (
            HeaderKind::Members {
                subject: actual_subject,
                selector: actual_selector,
                signature: actual,
            },
            HeaderKind::Members {
                subject: expected_subject,
                selector: expected_selector,
                signature: expected,
            },
        ) => {
            assert_eq!(actual_subject, expected_subject);
            assert_eq!(actual_selector, expected_selector);
            signature(actual, expected);
        }
        _ => panic!("ordinary complete header kind differs"),
    }
}

#[test]
fn full_standard_headers_and_checked_origins_match_the_ordinary_complete_package() {
    let context = StandardContext::from_root("/absent-public-parity");
    let modules = modules(ALL, &context);
    let parsed = ParsedStandard::new(&modules, &context, 0).unwrap();
    let plan = StandardPlan::new(&parsed, 0).unwrap();
    let summary = checked(&plan);
    let inputs = plan
        .entries()
        .iter()
        .map(|original| CapturedStandardInput {
            domain: original.owner().domain().unwrap().into(),
            path: original.captured().relative_path().into(),
            source: original.captured().snapshot().clone(),
        })
        .collect();
    let ordinary = ordinary_with_inputs(ALL, inputs);
    let (module, calls) = ordinary.linked_with_standard(true, None).unwrap();
    let originals: Vec<_> = ordinary
        .modules
        .values()
        .map(|unit| CommonSource {
            owner: unit.owner(),
            source: &unit.source,
            declarations: &unit.ast,
        })
        .collect();
    let expected = check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: &originals,
            graph: None,
            example_imports: None,
        },
        4096,
    )
    .unwrap();
    for actual in summary.common().modules() {
        let expected = expected.common().module(actual.owner()).unwrap();
        assert_eq!(actual.canonical_bytes(), expected.canonical_bytes());
        assert_eq!(actual.digest(), expected.digest());
    }
    let inventory = StandardHeaderInventory::new(&summary, &plan, 4096, at(&plan)).unwrap();
    let other =
        StandardHeaderInventory::ordinary_for_test(&expected, &plan, 4096, at(&plan)).unwrap();
    assert_eq!(inventory.declarations().len(), other.declarations().len());
    for source in plan.sources() {
        assert!(std::ptr::eq(
            other
                .source_module(source.owner, at(&plan))
                .unwrap()
                .snapshot(),
            source.source
        ));
    }
    for entry in inventory.declarations() {
        let actual = inventory
            .project(entry.key(), at(&plan), 4096 + inventory.metadata_bytes())
            .unwrap();
        let expected = other
            .project(entry.key(), at(&plan), 4096 + other.metadata_bytes())
            .unwrap();
        header(&actual, &expected);
        let original = plan
            .sources()
            .iter()
            .find(|source| source.owner == &entry.key().module)
            .unwrap();
        let names =
            original
                .declarations
                .functions
                .iter()
                .map(|declaration| {
                    (
                        SymbolKind::Function,
                        &declaration.name,
                        declaration.name_span,
                    )
                })
                .chain(original.declarations.records.iter().map(|declaration| {
                    (SymbolKind::Record, &declaration.name, declaration.name_span)
                }))
                .chain(original.declarations.variants.iter().map(|declaration| {
                    (
                        SymbolKind::Variant,
                        &declaration.name,
                        declaration.name_span,
                    )
                }))
                .chain(original.declarations.aliases.iter().map(|declaration| {
                    (SymbolKind::Alias, &declaration.name, declaration.name_span)
                }));
        let (_, _, name_span) = names
            .into_iter()
            .find(|(kind, name, _)| {
                *kind == entry.key().kind
                    && entry.key().name.as_slice() == std::slice::from_ref(*name)
            })
            .unwrap();
        assert_eq!(actual.name_span(), name_span);
        assert_eq!(entry.name_span(), name_span);
        assert!(actual.peak_metadata_bytes() >= actual.metadata_bytes());
    }
    let mut functions = 0;
    let mut lambdas = 0;
    for actual in summary.checker.functions.iter().flatten() {
        let origin = actual.source_origin.as_ref().unwrap();
        let other = expected
            .checker
            .functions
            .iter()
            .flatten()
            .find(|function| {
                function.source_origin.as_ref().is_some_and(|other| {
                    other.declaration == origin.declaration && other.derivation == origin.derivation
                })
            })
            .unwrap();
        let other_origin = other.source_origin.as_ref().unwrap();
        assert_eq!(origin.declaration, other_origin.declaration);
        assert_eq!(origin.source, other_origin.source);
        assert_eq!(origin.declaration_span, other_origin.declaration_span);
        assert_eq!(origin.derivation, other_origin.derivation);
        assert_eq!(origin.rigids.len(), other_origin.rigids.len());
        assert_eq!(origin.rigids, actual.signature.rigids);
        assert_eq!(other_origin.rigids, other.signature.rigids);
        if origin.derivation == SourceDerivation::Body {
            assert_eq!(actual.name, other.name);
        }
        assert_eq!(actual.span, other.span);
        functions += 1;
        lambdas += usize::from(matches!(origin.derivation, SourceDerivation::Lambda { .. }));
    }
    assert!(functions > 0 && lambdas >= 4);
}
