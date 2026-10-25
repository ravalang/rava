//! Receiving layouts use the genuine checked Local and captured Standard owners.
use super::*;
use crate::elaboration::{
    Requirement,
    checked_rows::{
        headers::{
            prepared::install::records::{OwnedNominals, nominals},
            state::{ImportedHeaderState, ImportedNominal},
        },
        storage::RetainedSize,
    },
    concepts::{CheckedComparison, CheckedMembers, Construction, MemberAccess, Representation},
};
use std::collections::BTreeSet;

const NOMINAL_SOURCE: &str = r#"domain Child
public type Node has
  next of Option of Node
  and checked of Validated of Int by positive
public type Envelope with any Item has
  value of Item
  and private secret of Int
public closed type Box with any A, B has
  value of A
  supports equality using function box key
public closed type Stone has
  id of Int
public type Answer is either
  Yes
  or No with Node
rule positive for Int =
  it > 0
public def box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =
  return box.value
"#;

fn nominal<'a>(
    values: &'a [ImportedNominal],
    identities: &Identities<'_, '_>,
    name: &str,
) -> &'a ImportedNominal {
    let declared = identity(identities, name);
    values
        .iter()
        .find(|value| &value.concept.declaration == declared.header.key())
        .unwrap()
}

fn retained_size(values: OwnedNominals, at: Span) -> usize {
    // The state visitor independently measures all owned backing. The leaf's
    // result header replaces the later Checker header during this transfer.
    let fragments = |_: &rava_source::SourceFragment| true;
    let mut size = RetainedSize::new(MAXIMUM, at, &fragments);
    size.add(size_of::<OwnedNominals>()).unwrap();
    let state = ImportedHeaderState {
        nominals: values.values,
        ..ImportedHeaderState::default()
    };
    state.add_storage(&mut size).unwrap();
    size.bytes()
}

#[test]
fn receiving_nominals_preserve_layout_access_rigids_and_selected_comparison() {
    with_source(NOMINAL_SOURCE, |imports, calls, retained| {
        let store_bytes = imports.store.metadata_bytes();
        let mut budget = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut budget,
            &mut imports.work,
        )
        .unwrap();
        let context = identities
            .rebinding(&mut budget, &mut imports.work)
            .unwrap();
        let before = budget.used();
        let owned = nominals(&identities, &context, &mut budget, &mut imports.work).unwrap();
        assert_eq!(owned.values.len(), 5);
        assert_eq!(budget.used(), before + owned.metadata_bytes);
        assert!(
            owned
                .values
                .windows(2)
                .all(|pair| pair[0].name < pair[1].name)
        );
        for value in &owned.values {
            let row = identities
                .rows
                .iter()
                .find(|row| row.header.key() == &value.concept.declaration)
                .unwrap();
            assert_eq!(value.name, row.name);
            assert_eq!(value.public, row.header.public());
            assert_eq!(value.name_span, row.header.name_span());
            assert_eq!(
                value.concept.declaration_span,
                row.header.declaration_span()
            );
            assert_eq!(value.generics.len(), row.parameters.len());
            assert_eq!(value.concept.parameters.len(), row.parameters.len());
            for (index, generic) in value.generics.iter().enumerate() {
                let expected = &identities.rigids[row.parameters.start + index];
                assert_eq!(generic.id, expected.id);
                assert_eq!(generic.name, expected.name);
                assert_eq!(generic.span, expected.span);
                assert!(!Arc::ptr_eq(&generic.name, &expected.name));
                assert_eq!(value.concept.parameters[index], expected.id);
            }
        }

        let node = nominal(&owned.values, &identities, "Node");
        assert_eq!(node.concept.representation, Representation::Ordinary);
        assert_eq!(node.concept.construction, Construction::Public);
        assert!(matches!(
            node.concept.comparison,
            CheckedComparison::Structural
        ));
        let CheckedMembers::Record(fields) = &node.concept.members else {
            panic!("recursive record")
        };
        assert_eq!(
            fields
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>(),
            ["next", "checked"]
        );
        assert!(matches!(&fields[0].ty, Ty::Named(name, arguments)
            if name == "Option" && matches!(&arguments[..], [Ty::Named(name, values)]
                if name == &node.name && values.is_empty())));
        let private = identity(&identities, "positive");
        assert!(private.family.is_none() && private.ordinal.is_none());
        assert_eq!(
            fields[1].ty,
            Ty::Named(format!("$Validated:{}", private.name), vec![Ty::Int])
        );
        assert!(
            fields
                .iter()
                .all(|field| field.access == MemberAccess::Public && field.modifier.is_none())
        );

        let envelope = nominal(&owned.values, &identities, "Envelope");
        let CheckedMembers::Record(fields) = &envelope.concept.members else {
            panic!("generic record")
        };
        assert!(matches!(&fields[0].ty, Ty::Rigid { id, name }
            if *id == envelope.concept.parameters[0] && name.as_ref() == "Item"));
        assert_eq!(fields[0].access, MemberAccess::Public);
        assert_eq!(fields[1].access, MemberAccess::Owner);
        assert_eq!(fields[1].ty, Ty::Int);
        assert!(fields[1].modifier.is_some());
        let box_row = identity(&identities, "Box");
        let box_value = nominal(&owned.values, &identities, "Box");
        let CheckedMembers::Record(fields) = &box_value.concept.members else {
            panic!("closed record")
        };
        assert_eq!(box_value.concept.representation, Representation::Closed);
        assert_eq!(box_value.concept.construction, Construction::Owner);
        assert_eq!(fields[0].access, MemberAccess::Owner);
        assert!(fields[0].modifier.is_none());
        assert_eq!(
            box_value.concept.comparison_safe.arguments,
            BTreeSet::from([0])
        );
        assert!(!box_value.concept.comparison_safe.impossible);
        let CheckedComparison::Selected(selection) = &box_value.concept.comparison else {
            panic!("selected comparison")
        };
        let function = identity(&identities, "box key");
        assert_eq!(&selection.function, function.header.key());
        assert_eq!(selection.function_index, function.ordinal.unwrap());
        assert_eq!(selection.generic_to_owner, [1, 0]);
        assert_eq!(
            selection.capability,
            rava_syntax::ComparisonCapability::Equality
        );
        let expected = Ty::Rigid {
            id: box_value.concept.parameters[0],
            name: Arc::from("A"),
        };
        assert_eq!(selection.result, expected);
        assert_eq!(selection.requirements, [(expected, Requirement::Equality)]);
        let HeaderKind::Nominal(header) = box_row.header.kind() else {
            panic!("nominal header")
        };
        let crate::elaboration::checked_rows::headers::projection::HeaderComparison::Selected {
            target_span,
            key_span,
            clause_span,
            ..
        } = &header.comparison
        else {
            panic!("comparison header")
        };
        assert_eq!(selection.target_span, *target_span);
        assert_eq!(selection.key_span, *key_span);
        assert_eq!(selection.clause_span, *clause_span);

        let stone = nominal(&owned.values, &identities, "Stone");
        assert!(matches!(stone.concept.comparison, CheckedComparison::None));
        let answer = nominal(&owned.values, &identities, "Answer");
        let CheckedMembers::Variant(cases) = &answer.concept.members else {
            panic!("variant")
        };
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].0, "Yes");
        assert!(cases[0].1.is_none());
        assert_eq!(cases[1].0, "No");
        assert_eq!(cases[1].1, Some(Ty::Named(node.name.clone(), vec![])));

        // The original checker remains the independent authority for layout,
        // modifiers and every source span after receiving type/name rebinding.
        let member = &imports
            .store
            .members(function.family.unwrap(), selection.key_span)
            .unwrap()[0];
        let checked = imports.store.function(member, selection.key_span).unwrap();
        let checker = checked.view().checker();
        for value in &owned.values {
            let original = &checker.concepts[&value.concept.declaration.name[0]];
            assert_eq!(value.concept.declaration, original.declaration);
            assert_eq!(value.concept.declaration_span, original.declaration_span);
            assert_eq!(value.concept.representation, original.representation);
            assert_eq!(value.concept.construction, original.construction);
            assert_eq!(value.concept.comparison_safe, original.comparison_safe);
            match (&value.concept.members, &original.members) {
                (CheckedMembers::Record(actual), CheckedMembers::Record(expected)) => {
                    assert_eq!(actual.len(), expected.len());
                    for (actual, expected) in actual.iter().zip(expected) {
                        assert_eq!(actual.name, expected.name);
                        assert_eq!(actual.access, expected.access);
                        assert_eq!(actual.source, expected.source);
                        assert_eq!(actual.modifier, expected.modifier);
                    }
                }
                (CheckedMembers::Variant(actual), CheckedMembers::Variant(expected)) => {
                    assert_eq!(actual.len(), expected.len());
                    for (actual, expected) in actual.iter().zip(expected) {
                        assert_eq!(actual.0, expected.0);
                        assert_eq!(actual.2, expected.2);
                    }
                }
                _ => panic!("same checked member kind"),
            }
        }
        let measured = owned.metadata_bytes;
        assert_eq!(
            measured,
            retained_size(owned, imports.originals[0].source.span(0..0).unwrap())
        );
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn nominal_construction_admits_complete_backing_at_the_exact_shared_peak() {
    with_source(NOMINAL_SOURCE, |imports, calls, retained| {
        let mut first = budget(imports, retained);
        let identities = predeclare(
            &imports.semantic,
            imports.store,
            calls,
            17,
            713,
            &mut first,
            &mut imports.work,
        )
        .unwrap();
        let context = identities.rebinding(&mut first, &mut imports.work).unwrap();
        let before = first.used();
        let owned = nominals(&identities, &context, &mut first, &mut imports.work).unwrap();
        let actual = owned.metadata_bytes;
        let peak = owned.peak_metadata_bytes;
        assert_eq!(first.used(), before + actual);
        assert!(peak > actual);
        assert_eq!(
            actual,
            retained_size(owned, imports.originals[0].source.span(0..0).unwrap())
        );
        let store_bytes = imports.store.metadata_bytes();
        for _ in 0..3 {
            let mut exact = budget(imports, MAXIMUM - peak);
            let owned = nominals(&identities, &context, &mut exact, &mut imports.work).unwrap();
            assert_eq!(owned.metadata_bytes, actual);
            assert_eq!(owned.peak_metadata_bytes, peak);
            assert_eq!(exact.peak(), MAXIMUM);
            drop(owned);
            let mut short = budget(imports, MAXIMUM - peak + 1);
            let error = nominals(&identities, &context, &mut short, &mut imports.work)
                .err()
                .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            error.explanation.as_ref().unwrap().validate().unwrap();
            assert_eq!(imports.store.metadata_bytes(), store_bytes);
        }
        imports.work.step(imports.work.remaining() - 1).unwrap();
        let mut shared = budget(imports, before);
        let error = nominals(&identities, &context, &mut shared, &mut imports.work)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        assert_eq!(imports.work.step(1).err().unwrap().code, "E_LIMIT");
        assert_eq!(imports.store.metadata_bytes(), store_bytes);
    });
}

#[test]
fn captured_standard_nominal_keeps_its_exact_checked_original() {
    use crate::{
        elaboration::checked_rows::{RowAuthorities, standard as standard_owner},
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let context = StandardContext::from_root("/absent-receiving-nominals");
    let modules = standard_support::modules(&["Rava.String"], &context);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let local = ParsedOriginals::new(&schedule, 0).unwrap();
    let plans = RowPlans::new(&schedule, &local, 0).unwrap();
    let parsed = ParsedStandard::new(&modules, &context, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let at = plans.plans()[0].sources()[0].source.span(0..0).unwrap();
    let mut store = CheckedRowStore::new(4096, at).unwrap();
    let id = standard_owner::check_and_store(&mut store, &plan, 4096)
        .unwrap()
        .unwrap();
    let store_bytes = store.metadata_bytes();
    let extra = extra(&schedule, &local, &plans)
        + parsed.metadata_bytes()
        + plan.metadata_bytes()
        + id.metadata_bytes();
    let routes = RowRoutes::new(&schedule, &plans.plans()[0], &store, &[], extra).unwrap();
    let mut imports = PreparedImports::new(&routes, &store, &[], Some(&id), extra).unwrap();
    let calls = receiver::receiving(&imports);
    let retained = receiver::baseline(&imports, &calls, extra + routes.metadata_bytes());
    let mut budget = budget(&imports, retained + size_of::<Budget>());
    imports
        .validate_receiver(
            &calls,
            &RowAuthorities {
                originals: routes.plan().sources(),
                graph: None,
                example_imports: None,
            },
            &mut budget,
        )
        .unwrap();
    let identities = predeclare(
        &imports.semantic,
        &store,
        &calls,
        17,
        713,
        &mut budget,
        &mut imports.work,
    )
    .unwrap();
    let context = identities
        .rebinding(&mut budget, &mut imports.work)
        .unwrap();
    let owned = nominals(&identities, &context, &mut budget, &mut imports.work).unwrap();
    let range = nominal(&owned.values, &identities, "ScalarRange");
    assert!(
        matches!(&range.concept.declaration.module, ModuleIdentity::Standard { bundle_digest, domain }
        if bundle_digest == rava_stdlib::BUNDLE_DIGEST && domain == "Rava.String")
    );
    let original = plan
        .sources()
        .iter()
        .find(|source| source.owner == &range.concept.declaration.module)
        .unwrap();
    assert_eq!(
        original.source.slice(range.name_span).unwrap(),
        "ScalarRange"
    );
    assert!(
        original
            .declarations
            .records
            .iter()
            .any(|record| record.name_span == range.name_span)
    );
    let CheckedMembers::Record(fields) = &range.concept.members else {
        panic!("ScalarRange record")
    };
    assert_eq!(
        fields
            .iter()
            .map(|field| field.name.as_str())
            .collect::<Vec<_>>(),
        ["start", "until"]
    );
    assert!(
        fields
            .iter()
            .all(|field| field.access == MemberAccess::Public
                && field.modifier.is_none()
                && original.source.slice(field.source).is_ok())
    );
    let measured = owned.metadata_bytes;
    assert_eq!(measured, retained_size(owned, at));
    assert_eq!(store.metadata_bytes(), store_bytes);
}
