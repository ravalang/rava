use super::*;
use crate::elaboration::checked_rows::{CheckedRowSummary, test_support::*};
use crate::package::local::all_rows::schedule::RowSchedule;
use rava_source::package_identity::Digest;

const SOURCE: &str = "domain App\npublic type Team has\n  ids of List of Int\n  and private secret of String\npublic type Answer is either\n  Yes\n  or No with Int\nalias Roster to Team\ndef entries(from team of Team) ret List of Int =\n  return team.ids\npublic noun team names Roster\npublic members values of Roster use entries\npublic rule positive for Int =\n  it > 0\nalias Positive to Validated of Int by positive\nlet amount be 7\npublic def answer() ret Int =\n  return amount\n";

fn with_row(text: &str, f: impl FnOnce(&mut CheckedRowSummary<'_>, &PreparedRow<'_>, &Digest)) {
    let modules = modules(text, text);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = schedule.originals(instance, Some("left"), 0).unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let sources = [prepared.original()];
    let mut summary = prepared.check(&sources);
    f(&mut summary, &prepared, instance);
}
fn key<'s>(inventory: &CommonHeaderInventory<'s>, name: &str) -> &'s SymbolKey {
    inventory
        .declarations()
        .iter()
        .find(|e| e.key().name == [name])
        .unwrap()
        .key()
}
fn named(form: &InlineType, name: &str) {
    let InlineType::Named { declaration, .. } = form else {
        panic!("{form:?}")
    };
    assert_eq!(declaration.name, [name]);
}
fn parameter(form: &InlineType, owner: &SymbolKey, ordinal: usize) {
    assert_eq!(
        form,
        &InlineType::Parameter {
            owner: owner.clone(),
            ordinal
        }
    );
}

#[test]
fn every_header_kind_preserves_original_policy_and_complete_types() {
    with_row(SOURCE, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        for entry in inventory.declarations() {
            let header = inventory
                .project(entry.key(), at, 4096 + inventory.metadata_bytes())
                .unwrap();
            assert_eq!(header.key(), entry.key());
            assert_eq!(header.public(), entry.public());
            assert_eq!(header.declaration_span(), entry.declaration_span());
            assert_eq!(header.name_span(), entry.name_span());
            assert!(prepared.source.slice(header.declaration_span()).is_ok());
            assert!(prepared.source.slice(header.name_span()).is_ok());
            assert!(header.peak_metadata_bytes() >= header.metadata_bytes());
            match (entry.key().name[0].as_str(), header.kind()) {
                ("Team", HeaderKind::Nominal(n)) => {
                    assert!(matches!(
                        n.representation,
                        concepts::Representation::Ordinary
                    ));
                    assert!(matches!(n.construction, concepts::Construction::Owner));
                    assert!(matches!(n.comparison, HeaderComparison::Structural));
                    assert!(n.generics.is_empty());
                    let HeaderMembers::Record(fields) = &n.members else {
                        panic!()
                    };
                    assert_eq!(
                        fields.iter().map(|f| f.name).collect::<Vec<_>>(),
                        ["ids", "secret"]
                    );
                    named(&fields[0].ty, "List");
                    named(&fields[1].ty, "String");
                    assert!(matches!(fields[1].access, concepts::MemberAccess::Owner));
                    assert!(fields[1].modifier.is_some());
                    assert!(
                        fields
                            .iter()
                            .all(|f| prepared.source.slice(f.source).is_ok())
                    );
                    assert!(!n.comparison_safe.impossible);
                }
                ("Answer", HeaderKind::Nominal(n)) => {
                    let HeaderMembers::Variant(cases) = &n.members else {
                        panic!()
                    };
                    assert_eq!(
                        cases.iter().map(|c| c.name).collect::<Vec<_>>(),
                        ["Yes", "No"]
                    );
                    assert!(cases[0].payload.is_none());
                    named(cases[1].payload.as_ref().unwrap(), "Int");
                    assert!(
                        cases
                            .iter()
                            .all(|c| prepared.source.slice(c.source).is_ok())
                    );
                }
                ("Roster", HeaderKind::Alias(ty)) | ("team", HeaderKind::Noun(ty)) => {
                    named(ty, "Team")
                }
                (
                    "Positive",
                    HeaderKind::Alias(InlineType::Validated {
                        value,
                        rule,
                        fingerprint,
                    }),
                ) => {
                    named(value, "Int");
                    assert_eq!(rule, key(&inventory, "positive"));
                    assert_eq!(
                        fingerprint.as_str(),
                        summary.checker.rules["positive"].fingerprint
                    );
                }
                ("entries", HeaderKind::Function(s)) => {
                    assert_eq!(s.parameters[0].label, "from");
                    named(&s.parameters[0].ty, "Team");
                    named(&s.result, "List");
                    assert_eq!(s.origins.name, "entries");
                }
                ("answer", HeaderKind::Function(s)) => {
                    assert!(s.parameters.is_empty());
                    named(&s.result, "Int");
                }
                ("amount", HeaderKind::Constant(ty)) => named(ty, "Int"),
                ("positive", HeaderKind::Rule(r)) => {
                    named(&r.subject, "Int");
                    assert!(rava_source::identity::valid_digest(r.fingerprint));
                    assert_eq!(
                        r.dependencies,
                        summary.checker.rules["positive"].dependencies
                    );
                    assert!(r.selector.is_none() && r.policy.is_none() && r.threshold.is_none());
                }
                (
                    "values",
                    HeaderKind::Members {
                        subject,
                        selector,
                        signature,
                    },
                ) => {
                    named(subject, "Team");
                    assert_eq!(*selector, key(&inventory, "entries"));
                    assert_eq!(signature.parameters[0].label, "from");
                    named(&signature.result, "List");
                    assert!(!inventory.get(selector).unwrap().public());
                }
                _ => panic!("wrong header kind for {:?}", entry.key()),
            }
        }
    });
}

#[test]
fn projection_outlives_the_temporary_inventory_and_uses_successful_alias_resolution() {
    with_row(SOURCE, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        // The successful retained value is authoritative after checking.
        summary.checker.aliases.clear();
        let header = {
            let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
            inventory
                .project(
                    key(&inventory, "Roster"),
                    at,
                    4096 + inventory.metadata_bytes(),
                )
                .unwrap()
        };
        let HeaderKind::Alias(ty) = header.kind() else {
            panic!()
        };
        named(ty, "Team");
        assert_eq!(header.key().name, ["Roster"]);
    });
}

#[test]
fn shifted_generic_rigids_keep_canonical_owner_order_labels_effects_and_constraints() {
    let left = "domain App\npublic def same with any T(left of T, right of T) ret Bool where T supports equality =\n  return left == right\npublic def callback(value of Function (item of Int) ret (Int) requires [State]) ret Function (item of Int) ret (Int) requires [State] =\n  return value\n";
    let right = left.replace(
        "domain App\n",
        "domain App\ndef identity with any U(value of U) ret U =\n  return value\n",
    );
    let modules = modules(left, &right);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 0).unwrap(),
        schedule.originals(instance, Some("right"), 0).unwrap(),
    ];
    let prepared = [
        PreparedRow::new(&modules, &originals[0], false),
        PreparedRow::new(&modules, &originals[1], true),
    ];
    let sources = [[prepared[0].original()], [prepared[1].original()]];
    let summaries = [
        prepared[0].check(&sources[0]),
        prepared[1].check(&sources[1]),
    ];
    let mut forms = Vec::new();
    let mut rigids = Vec::new();
    for (summary, prepared) in summaries.iter().zip(&prepared) {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        let header = inventory
            .project(key(&inventory, "same"), at, 4096)
            .unwrap();
        let HeaderKind::Function(s) = header.kind() else {
            panic!()
        };
        assert_eq!(
            s.parameters.iter().map(|p| p.label).collect::<Vec<_>>(),
            ["left", "right"]
        );
        assert_eq!(s.generics, ["T"]);
        assert_eq!(s.effects, 0);
        assert_eq!(s.constraints.len(), 1);
        for p in &s.parameters {
            parameter(&p.ty, header.key(), 0);
        }
        parameter(&s.constraints[0].0, header.key(), 0);
        let checked = summary.checker.functions[summary.checker.names["same"]]
            .as_ref()
            .unwrap();
        rigids.push(checked.signature.rigids.clone());
        assert_eq!(
            s.parameters[0].ty,
            export::concept_result(
                &summary.checker,
                &checked.signature.parameters[0].1,
                header.key(),
                &checked.signature.rigids,
                at
            )
            .unwrap()
        );
        forms.push(s.parameters[0].ty.clone());
        let callback = inventory
            .project(key(&inventory, "callback"), at, 4096)
            .unwrap();
        let HeaderKind::Function(s) = callback.kind() else {
            panic!()
        };
        let InlineType::Function {
            parameters,
            effects,
            ..
        } = &s.parameters[0].ty
        else {
            panic!()
        };
        assert_eq!(parameters[0].label, "item");
        assert_eq!(effects, &["State"]);
        assert_eq!(s.parameters[0].ty, s.result);
    }
    assert_ne!(rigids[0], rigids[1]);
    assert_eq!(forms[0], forms[1]);
}

#[test]
fn selected_generic_comparison_projects_in_nominal_owner_order() {
    let source = "domain App\npublic closed type Box with any A, B has\n  value of A\n  supports equality using function box key\ndef box key with any Y, X(from box of Box of (X, Y)) ret X where X supports equality =\n  return box.value\n";
    with_row(source, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        let header = inventory.project(key(&inventory, "Box"), at, 4096).unwrap();
        let HeaderKind::Nominal(n) = header.kind() else {
            panic!()
        };
        assert_eq!(
            n.generics
                .iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        let HeaderMembers::Record(fields) = &n.members else {
            panic!()
        };
        parameter(&fields[0].ty, header.key(), 0);
        let HeaderComparison::Selected {
            capability,
            function,
            generic_to_owner,
            result,
            requirements,
            target_span,
            key_span,
            clause_span,
        } = &n.comparison
        else {
            panic!()
        };
        assert_eq!(*capability, ast::ComparisonCapability::Equality);
        assert_eq!(*function, key(&inventory, "box key"));
        assert_eq!(*generic_to_owner, [1, 0]);
        parameter(result, header.key(), 0);
        parameter(&requirements[0].0, header.key(), 0);
        for value in [&fields[0].ty, result, &requirements[0].0] {
            let admitted = header.admitted_type(value, at, &mut |_| Ok(())).unwrap();
            assert!(std::ptr::eq(admitted.value(), value));
            assert!(admitted.value().encoded_len(65_536).is_ok());
        }
        for span in [target_span, key_span, clause_span] {
            assert!(prepared.source.slice(*span).is_ok());
        }
        assert!(!inventory.get(function).unwrap().public());
    });
}

#[test]
fn exact_header_roots_inherit_their_canonical_admission_and_refuse_equal_copies() {
    with_row(SOURCE, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        let mut roots = 0;
        for entry in inventory.declarations() {
            let header = inventory
                .project(entry.key(), at, 4096 + inventory.metadata_bytes())
                .unwrap();
            let forms: Vec<&InlineType> = match header.kind() {
                HeaderKind::Nominal(value) => match &value.members {
                    HeaderMembers::Record(fields) => fields.iter().map(|field| &field.ty).collect(),
                    HeaderMembers::Variant(cases) => cases
                        .iter()
                        .filter_map(|case| case.payload.as_ref())
                        .collect(),
                },
                HeaderKind::Alias(value)
                | HeaderKind::Constant(value)
                | HeaderKind::Noun(value) => vec![value],
                HeaderKind::Function(value) => value
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.ty)
                    .chain([&value.result])
                    .chain(value.constraints.iter().map(|(value, _)| value))
                    .collect(),
                HeaderKind::Rule(value) => vec![&value.subject],
                HeaderKind::FieldMembers {
                    subject,
                    collection,
                    ..
                } => vec![subject, collection],
                HeaderKind::Members {
                    subject, signature, ..
                } => [subject]
                    .into_iter()
                    .chain(signature.parameters.iter().map(|parameter| &parameter.ty))
                    .chain([&signature.result])
                    .chain(signature.constraints.iter().map(|(value, _)| value))
                    .collect(),
            };
            for value in forms {
                roots += 1;
                let mut used = 0;
                let admitted = header
                    .admitted_type(value, at, &mut |count| {
                        used += count;
                        Ok(())
                    })
                    .unwrap();
                assert!(std::ptr::eq(admitted.value(), value));
                assert!(admitted.value().encoded_len(65_536).is_ok());
                assert!(used > 0);
                let copy = value.clone();
                let error = header
                    .admitted_type(&copy, at, &mut |_| Ok(()))
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_METADATA");
                assert_eq!(error.labels[0].span, at);
                validate(&error, prepared.source);
                for short in [0, 1] {
                    let mut remaining = used - short;
                    let result = header.admitted_type(value, at, &mut |count| {
                        if count > remaining {
                            return Err(crate::package::diagnostics::limit(
                                "header root work",
                                used as u64 - short as u64,
                                used as u64,
                                Some(at),
                            ));
                        }
                        remaining -= count;
                        Ok(())
                    });
                    if short == 0 {
                        assert!(std::ptr::eq(result.unwrap().value(), value));
                    } else {
                        let error = result.err().unwrap();
                        assert_eq!((error.code, error.labels[0].span), ("E_LIMIT", at));
                        validate(&error, prepared.source);
                    }
                }
            }
        }
        assert_eq!(roots, 14);
    });
}

#[test]
fn absent_foreign_or_changed_checked_components_keep_registered_original_failures() {
    for mutation in 0..7 {
        with_row(SOURCE, |summary, prepared, instance| {
            let at = prepared.source.span(0..0).unwrap();
            let checker = &mut summary.checker;
            let name = match mutation {
                0 => {
                    checker.functions[checker.names["answer"]] = None;
                    "answer"
                }
                1 => {
                    checker.functions[checker.names["answer"]]
                        .as_mut()
                        .unwrap()
                        .source_origin
                        .as_mut()
                        .unwrap()
                        .declaration
                        .name = vec!["other".into()];
                    "answer"
                }
                2 => {
                    let index = checker.rules["positive"].function;
                    checker.functions[index] = None;
                    "positive"
                }
                3 => {
                    checker
                        .rules
                        .get_mut("positive")
                        .unwrap()
                        .fingerprint
                        .clear();
                    "positive"
                }
                4 => {
                    checker.functions[checker.names["$init:amount"]] = None;
                    "amount"
                }
                5 => {
                    checker.globals.remove("amount");
                    "amount"
                }
                _ => "answer",
            };
            let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
            let mut requested = key(&inventory, name).clone();
            if mutation == 6 {
                requested.name[0] = "foreign".into();
            }
            let error = inventory.project(&requested, at, 4096).err().unwrap();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, prepared.source);
        });
    }
}

#[test]
fn several_owned_forms_keep_exact_peak_and_repeatable_receipts_with_live_predecessor() {
    let source = "domain App\npublic type Bundle has\n  first of List of List of String\n  and second of Function (from of String) ret (List of Int) requires [State]\n  and third of List of String\n";
    with_row(source, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        let key = key(&inventory, "Bundle");
        let baseline = 8192 + inventory.metadata_bytes() + summary.metadata_bytes();
        let previous = inventory.project(key, at, baseline).unwrap();
        let initial = inventory
            .project(key, at, baseline + previous.metadata_bytes())
            .unwrap();
        let bytes = initial.metadata_bytes();
        let peak = initial.peak_metadata_bytes();
        assert!(peak > bytes);
        assert!(bytes > size_of::<AdmittedHeader<'_>>());
        drop(initial);
        let exact = MAXIMUM - peak;
        for _ in 0..3 {
            let repeated = inventory.project(key, at, exact).unwrap();
            assert_eq!(repeated.metadata_bytes(), bytes);
            assert_eq!(repeated.peak_metadata_bytes(), peak);
            drop(repeated);
            let error = inventory.project(key, at, exact + 1).err().unwrap();
            assert_eq!(error.code, "E_LIMIT");
            validate(&error, prepared.source);
        }
        assert_eq!(previous.key(), key);
    });
}

#[test]
fn generic_selector_and_members_phrase_preserve_distinct_checked_signatures() {
    let source = "domain App\npublic type Team with any T has\n  ids of List of T\ndef entries with any T(from team of Team of (T)) ret List of T =\n  return team.ids\npublic members values of Team of (Int) use entries\n";
    with_row(source, |summary, prepared, instance| {
        let at = prepared.source.span(0..0).unwrap();
        let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
        let function = inventory
            .project(key(&inventory, "entries"), at, 4096)
            .unwrap();
        let members = inventory
            .project(
                key(&inventory, "values"),
                at,
                4096 + function.metadata_bytes(),
            )
            .unwrap();
        let HeaderKind::Function(declared) = function.kind() else {
            panic!()
        };
        let HeaderKind::Members {
            subject,
            selector,
            signature: specialized,
        } = members.kind()
        else {
            panic!()
        };
        assert_eq!(*selector, function.key());
        assert_eq!(declared.generics, ["T"]);
        assert!(specialized.generics.is_empty());
        let InlineType::Named {
            arguments: generic_args,
            ..
        } = &declared.result
        else {
            panic!()
        };
        parameter(&generic_args[0], function.key(), 0);
        let InlineType::Named {
            arguments: concrete_args,
            ..
        } = &specialized.result
        else {
            panic!()
        };
        named(&concrete_args[0], "Int");
        assert_eq!(*subject, specialized.parameters[0].ty);
        assert!(std::ptr::eq(declared.origins, specialized.origins));
        assert_eq!(
            declared.origins.result,
            Some(prepared.module.functions[0].result_span)
        );
        assert_eq!(
            declared.origins.parameters["from"],
            prepared.module.functions[0].parameters[0].ty_span
        );
        assert!(prepared.source.slice(members.declaration_span()).is_ok());
    });
}

#[test]
fn field_members_project_checked_collection_without_a_callable() {
    with_row(
        &SOURCE.replace("use entries", "use its ids"),
        |summary, prepared, instance| {
            let at = prepared.source.span(0..0).unwrap();
            let inventory = CommonHeaderInventory::new(summary, instance, 4096, at).unwrap();
            let projected = inventory
                .project(key(&inventory, "values"), at, 4096)
                .unwrap();
            let HeaderKind::FieldMembers {
                subject,
                field,
                collection,
            } = projected.kind()
            else {
                panic!()
            };
            named(subject, "Team");
            assert_eq!(*field, "ids");
            named(collection, "List");
            projected
                .admitted_type(subject, at, &mut |_| Ok(()))
                .unwrap();
            projected
                .admitted_type(collection, at, &mut |_| Ok(()))
                .unwrap();
        },
    );
}
