//! The private receiving path reuses real checked canonical identities.
use super::*;
use std::mem::size_of_val;

fn with_inventory(
    summary: &CheckedRowSummary<'_>,
    action: impl FnOnce(&[Nominal<'_>], &[Rule<'_>], &[ReceivingRigid], usize, Span),
) {
    let answer = function(summary, "answer");
    let identity = function(summary, "identity");
    let original = TypeRebinding::new(summary.view(), 1024 * 1024, answer.span).unwrap();
    // These names model the receiving namespace's distinct internal spellings;
    // every key and fingerprint below comes from this completed checked row.
    let nominal_names: Vec<_> = original
        .nominals
        .iter()
        .enumerate()
        .map(|(i, _)| format!("$receiving:nominal:{i}"))
        .collect();
    let rule_names: Vec<_> = original
        .rules
        .iter()
        .enumerate()
        .map(|(i, _)| format!("$receiving:rule:{i}"))
        .collect();
    let nominals: Vec<_> = original
        .nominals
        .iter()
        .zip(&nominal_names)
        .map(|(row, name)| Nominal { name, ..*row })
        .collect();
    let rules: Vec<_> = original
        .rules
        .iter()
        .zip(&rule_names)
        .map(|(row, name)| Rule { name, ..*row })
        .collect();
    let source_rigid = identity.source_origin.as_ref().unwrap().rigids[0];
    let rigids = [ReceivingRigid {
        id: 713,
        name: Arc::clone(&summary.checker.rigid_names[&source_rigid]),
        span: summary.checker.generic_origins[&source_rigid],
    }];
    // The completed row and all borrowed inventory backing coexist with the
    // new context. Source capture/plan/syntax owners use the row fixture's
    // admitted 1 MiB caller baseline.
    let retained = 1024 * 1024
        + summary.metadata_bytes()
        + original.metadata_bytes()
        + 2 * size_of::<Vec<String>>()
        + (nominal_names.capacity() + rule_names.capacity()) * size_of::<String>()
        + nominal_names
            .iter()
            .chain(&rule_names)
            .map(String::capacity)
            .sum::<usize>()
        + size_of::<Vec<Nominal<'_>>>()
        + nominals.capacity() * size_of::<Nominal<'_>>()
        + size_of::<Vec<Rule<'_>>>()
        + rules.capacity() * size_of::<Rule<'_>>()
        + size_of_val(&rigids);
    action(&nominals, &rules, &rigids, retained, answer.span);
}
fn expected_name<'a>(nominals: &'a [Nominal<'_>], authored: &str) -> &'a str {
    nominals
        .iter()
        .find(|entry| entry.key.name == [authored])
        .unwrap()
        .name
}

#[test]
fn canonical_originals_rebind_to_receiving_names_and_fresh_rigids() {
    with_row(MODEL, |summary, prepared| {
        with_inventory(summary, |nominals, rules, rigids, retained, at| {
            let mut inspected = 0usize;
            let mut charge = |count| {
                inspected += count;
                Ok(())
            };
            let context =
                TypeRebinding::from_inventory(nominals, rules, rigids, retained, at, &mut charge)
                    .unwrap();
            let owner = &function(summary, "answer")
                .source_origin
                .as_ref()
                .unwrap()
                .declaration;
            let types = [
                (
                    Ty::named("Account", vec![]),
                    Ty::named(expected_name(nominals, "Account"), vec![]),
                ),
                (
                    Ty::named("Day", vec![]),
                    Ty::named(expected_name(nominals, "Day"), vec![]),
                ),
                (
                    Ty::named("Box", vec![Ty::list(Ty::String)]),
                    Ty::named(expected_name(nominals, "Box"), vec![Ty::list(Ty::String)]),
                ),
                (
                    Ty::named("$Validated:positive", vec![Ty::Int]),
                    Ty::Named(format!("$Validated:{}", rules[0].name), vec![Ty::Int]),
                ),
            ];
            for (source, expected) in types {
                let form = project(summary, &source);
                let value = context
                    .rebind_with_work(
                        &form,
                        owner,
                        &[],
                        at,
                        retained + context.metadata_bytes(),
                        &mut charge,
                    )
                    .unwrap();
                assert_eq!(value.value(), &expected);
                assert!(value.peak_metadata_bytes() >= value.metadata_bytes());
            }
            let identity = function(summary, "identity");
            let original = identity.source_origin.as_ref().unwrap();
            let form = export::concept_result(
                &summary.checker,
                &identity.signature.result,
                &original.declaration,
                &original.rigids,
                at,
            )
            .unwrap();
            let parameter = Ty::Rigid {
                id: rigids[0].id,
                name: Arc::clone(&rigids[0].name),
            };
            assert_ne!(original.rigids[0], rigids[0].id);
            let value = context
                .rebind_with_work(
                    &form,
                    &original.declaration,
                    std::slice::from_ref(&parameter),
                    at,
                    retained + context.metadata_bytes(),
                    &mut charge,
                )
                .unwrap();
            assert_eq!(value.value(), &parameter);
            assert!(prepared.source.slice(rigids[0].span).is_ok());
            assert!(inspected > 0);
        });
    });
}

#[test]
fn receiving_authority_refusals_keep_the_original_span_and_work() {
    with_row(MODEL, |summary, prepared| {
        with_inventory(summary, |nominals, rules, rigids, retained, at| {
            let mut seen = 0usize;
            let mut charge = |count| {
                seen += count;
                Ok(())
            };
            let mut reversed = nominals.to_vec();
            reversed.reverse();
            let error =
                TypeRebinding::from_inventory(&reversed, rules, rigids, retained, at, &mut charge)
                    .err()
                    .unwrap();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, prepared.source);
            let context =
                TypeRebinding::from_inventory(nominals, rules, rigids, retained, at, &mut charge)
                    .unwrap();
            let identity = function(summary, "identity");
            let owner = &identity.source_origin.as_ref().unwrap().declaration;
            let form = InlineType::Parameter {
                owner: owner.clone(),
                ordinal: 0,
            };
            for parameter in [
                Ty::Rigid {
                    id: rigids[0].id + 1,
                    name: Arc::clone(&rigids[0].name),
                },
                Ty::Rigid {
                    id: rigids[0].id,
                    name: Arc::from("Different"),
                },
            ] {
                let error = context
                    .rebind_with_work(
                        &form,
                        owner,
                        &[parameter],
                        at,
                        retained + context.metadata_bytes(),
                        &mut charge,
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_METADATA");
                validate(&error, prepared.source);
                assert!(error.labels.iter().any(|label| label.span == at));
            }
            let mut form = project(summary, &Ty::named("$Validated:positive", vec![Ty::Int]));
            let InlineType::Validated { fingerprint, .. } = &mut form else {
                panic!()
            };
            *fingerprint = "0".repeat(64);
            let error = context
                .rebind_with_work(
                    &form,
                    owner,
                    &[],
                    at,
                    retained + context.metadata_bytes(),
                    &mut charge,
                )
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, prepared.source);
            assert!(seen > 0);
        });
    });
}

#[test]
fn receiving_context_and_conversion_use_shared_exact_storage_and_work() {
    with_row(MODEL, |summary, prepared| {
        with_inventory(summary, |nominals, rules, rigids, retained, at| {
            let store_receipt = summary.metadata_bytes();
            let mut performed = 0usize;
            let mut charge = |count| {
                performed += count;
                Ok(())
            };
            let context =
                TypeRebinding::from_inventory(nominals, rules, rigids, retained, at, &mut charge)
                    .unwrap();
            let context_peak = context.peak_metadata_bytes();
            let owner = &function(summary, "answer")
                .source_origin
                .as_ref()
                .unwrap()
                .declaration;
            let form = project(
                summary,
                &Ty::Function(
                    vec![("from input".into(), Ty::named("Box", vec![Ty::String]))],
                    Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
                    (1 << 2) | (1 << 5),
                ),
            );
            let result = context
                .rebind_with_work(
                    &form,
                    owner,
                    &[],
                    at,
                    retained + context.metadata_bytes(),
                    &mut charge,
                )
                .unwrap();
            let output_peak = result.peak_metadata_bytes();
            assert!(context_peak > context.metadata_bytes());
            assert!(output_peak > result.metadata_bytes());
            for _ in 0..2 {
                let exact = TypeRebinding::from_inventory(
                    nominals,
                    rules,
                    rigids,
                    MAXIMUM - context_peak,
                    at,
                    &mut |_| Ok(()),
                )
                .unwrap();
                assert_eq!(exact.metadata_bytes(), context.metadata_bytes());
                drop(exact);
                let error = TypeRebinding::from_inventory(
                    nominals,
                    rules,
                    rigids,
                    MAXIMUM - context_peak + 1,
                    at,
                    &mut |_| Ok(()),
                )
                .err()
                .unwrap();
                assert_eq!(error.code, "E_LIMIT");
                validate(&error, prepared.source);
                let exact =
                    context
                        .rebind_with_work(&form, owner, &[], at, MAXIMUM - output_peak, &mut |_| {
                            Ok(())
                        })
                        .unwrap();
                assert_eq!(exact.value(), result.value());
                drop(exact);
                let error = context
                    .rebind_with_work(
                        &form,
                        owner,
                        &[],
                        at,
                        MAXIMUM - output_peak + 1,
                        &mut |_| Ok(()),
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_LIMIT");
                validate(&error, prepared.source);
            }
            for limit in [performed, performed - 1] {
                let mut seen = 0usize;
                let mut charge = |count| {
                    seen = seen.saturating_add(count);
                    if seen > limit {
                        Err(crate::package::diagnostics::limit(
                            "prepared import work",
                            limit as u64,
                            seen as u64,
                            Some(at),
                        ))
                    } else {
                        Ok(())
                    }
                };
                let exact = TypeRebinding::from_inventory(
                    nominals,
                    rules,
                    rigids,
                    retained,
                    at,
                    &mut charge,
                )
                .unwrap();
                let output = exact.rebind_with_work(
                    &form,
                    owner,
                    &[],
                    at,
                    retained + exact.metadata_bytes(),
                    &mut charge,
                );
                if limit == performed {
                    assert_eq!(output.unwrap().value(), result.value());
                } else {
                    let error = output.err().unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    validate(&error, prepared.source);
                }
                assert_eq!(seen, performed);
            }
            assert_eq!(summary.metadata_bytes(), store_receipt);
        });
    });
}

#[test]
fn canonical_refusals_keep_inspected_work_and_original_locations() {
    with_row(MODEL, |summary, prepared| {
        with_inventory(summary, |nominals, rules, rigids, retained, at| {
            let receipt = summary.metadata_bytes();
            let context =
                TypeRebinding::from_inventory(nominals, rules, rigids, retained, at, &mut |_| {
                    Ok(())
                })
                .unwrap();
            let owner = &function(summary, "answer")
                .source_origin
                .as_ref()
                .unwrap()
                .declaration;
            let mut malformed = project(summary, &Ty::Int);
            let InlineType::Named { declaration, .. } = &mut malformed else {
                panic!()
            };
            declaration.name.clear();
            let excessive = InlineType::Function {
                parameters: vec![],
                result: Box::new(InlineType::Opaque { token: 0 }),
                // One more than the ten effects of language 0.0.2.
                effects: vec!["Clock".into(); 11],
            };
            for (form, code) in [(&malformed, "E_METADATA"), (&excessive, "E_LIMIT")] {
                let mut inspected = 0usize;
                let error = context
                    .rebind_with_work(
                        form,
                        owner,
                        &[],
                        at,
                        retained + context.metadata_bytes(),
                        &mut |count| {
                            inspected += count;
                            Ok(())
                        },
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, code);
                assert!(inspected > 0 && inspected < 65_536);
                validate(&error, prepared.source);
                assert!(error.labels.iter().any(|label| label.span == at));

                let mut refused_work = 0usize;
                let error = context
                    .rebind_with_work(
                        form,
                        owner,
                        &[],
                        at,
                        retained + context.metadata_bytes(),
                        &mut |count| {
                            refused_work += count;
                            Err(crate::package::diagnostics::limit(
                                "prepared import work",
                                0,
                                refused_work as u64,
                                Some(at),
                            ))
                        },
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(refused_work > 0);
                validate(&error, prepared.source);
            }

            // Named arguments have no canonical 256-element admission shortcut.
            // A low remaining cursor must stop their borrowed traversal before
            // validation or arity resolution can inspect the full collection.
            let mut wide = project(summary, &Ty::list(Ty::Int));
            let InlineType::Named { arguments, .. } = &mut wide else {
                panic!()
            };
            *arguments = vec![InlineType::Opaque { token: 0 }; 257];
            assert!(wide.encoded_len(65_536).is_ok());
            let mut inspected = 0usize;
            let allowance = 4096usize;
            let error = context
                .rebind_with_work(
                    &wide,
                    owner,
                    &[],
                    at,
                    retained + context.metadata_bytes(),
                    &mut |count| {
                        inspected += count;
                        if inspected > allowance {
                            Err(crate::package::diagnostics::limit(
                                "prepared import work",
                                allowance as u64,
                                inspected as u64,
                                Some(at),
                            ))
                        } else {
                            Ok(())
                        }
                    },
                )
                .err()
                .unwrap();
            assert_eq!(error.code, "E_LIMIT");
            assert!(inspected > allowance);
            validate(&error, prepared.source);
            assert_eq!(summary.metadata_bytes(), receipt);
        });
    });
}

#[test]
fn every_core_lookup_admits_comparison_work_before_use() {
    with_row(MODEL, |summary, prepared| {
        with_inventory(summary, |nominals, rules, rigids, retained, at| {
            let receipt = summary.metadata_bytes();
            let context =
                TypeRebinding::from_inventory(nominals, rules, rigids, retained, at, &mut |_| {
                    Ok(())
                })
                .unwrap();
            let owner = &function(summary, "answer")
                .source_origin
                .as_ref()
                .unwrap()
                .declaration;
            // Refuse before the first borrowed Core-facts query. Nat exercises
            // the fixed vocabulary; TaskEvent uses the resource shape catalog.
            for ty in [Ty::named("Nat", vec![]), Ty::named("TaskEvent", vec![])] {
                let form = project(summary, &ty);
                let InlineType::Named { declaration, .. } = &form else {
                    panic!()
                };
                let mut canonical = 0usize;
                canonical_work(
                    &form,
                    &mut |count| {
                        canonical += count;
                        Ok(())
                    },
                    at,
                )
                .unwrap();
                assert!(canonical < 65_536);
                let allowance = canonical + 1 + key_work(declaration);
                let mut inspected = 0usize;
                let error = context
                    .rebind_with_work(
                        &form,
                        owner,
                        &[],
                        at,
                        retained + context.metadata_bytes(),
                        &mut |count| {
                            inspected += count;
                            if inspected > allowance {
                                Err(crate::package::diagnostics::limit(
                                    "prepared import work",
                                    allowance as u64,
                                    inspected as u64,
                                    Some(at),
                                ))
                            } else {
                                Ok(())
                            }
                        },
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_LIMIT");
                assert!(inspected > allowance);
                validate(&error, prepared.source);
                assert!(error.labels.iter().any(|label| label.span == at));
                let mut admitted_work = 0usize;
                let value = context
                    .rebind_with_work(
                        &form,
                        owner,
                        &[],
                        at,
                        retained + context.metadata_bytes(),
                        &mut |count| {
                            admitted_work += count;
                            Ok(())
                        },
                    )
                    .unwrap();
                assert_eq!(value.value(), &ty);
                assert!(admitted_work >= inspected);
            }
            assert_eq!(summary.metadata_bytes(), receipt);
        });
    });
}
