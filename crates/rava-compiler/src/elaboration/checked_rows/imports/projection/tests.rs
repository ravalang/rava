//! Canonical parity starts from completed original rows and captured Standard.
use super::*;
use crate::elaboration::checked_rows::{
    families::CommonDependency, index::CheckedRowIndex, test_support::*,
};
use crate::package::local::all_rows::schedule::RowSchedule;
use rava_source::{SourceSnapshot, identity::InlineParameter};
use std::mem::size_of_val;

mod borrowed;

#[test]
fn index_and_effect_sorts_admit_controls_and_swaps_before_each_operation() {
    let source = rava_source::SourceStore::default()
        .add(
            "receiving-sort.rava",
            b"domain App\n",
            rava_source::SourceLimit::default(),
        )
        .unwrap();
    let at = source.span(0..0).unwrap();
    for values in [vec![], vec![713usize]] {
        let mut values = values;
        let mut used = 0;
        sort(
            &mut values,
            &mut |count| {
                used += count;
                Ok(())
            },
            |_, _, _| panic!("zero/one entries have no compared pair"),
        )
        .unwrap();
        assert_eq!(
            used, 2,
            "the complete empty/one-entry control still receives admission"
        );
        let expected = interface_concepts::reference_failure(
            "receiving sort callback",
            "The control visit exhausted the retained cursor.",
            at,
        );
        let pointer = expected.message.as_ptr();
        let mut marker = Some(expected);
        let error = sort(
            &mut values,
            &mut |_| Err(marker.take().unwrap()),
            |_, _, _| panic!("control refusal stops before comparison"),
        )
        .unwrap_err();
        assert_eq!(error.message.as_ptr(), pointer);
    }

    for _ in 0..2 {
        let mut values = ["Task".to_owned(), "Cell".to_owned()];
        let mut used = 713usize;
        sort(
            &mut values,
            &mut |count| {
                used += count;
                Ok(())
            },
            |a, b, charge| compare(a, b, charge),
        )
        .unwrap();
        assert_eq!(values, ["Cell", "Task"]);
        let exact = used;
        for shortage in [0, 1] {
            let mut values = ["Task".to_owned(), "Cell".to_owned()];
            let mut used = 713usize + shortage;
            let result = sort(
                &mut values,
                &mut |count| {
                    used += count;
                    if used > exact {
                        Err(crate::package::diagnostics::limit(
                            "prepared import work",
                            exact as u64,
                            used as u64,
                            Some(at),
                        ))
                    } else {
                        Ok(())
                    }
                },
                |a, b, charge| compare(a, b, charge),
            );
            assert_eq!(result.is_ok(), shortage == 0);
            if let Err(error) = result {
                assert_eq!(error.code, "E_LIMIT");
                assert_eq!(error.labels[0].span, at);
                error.explanation.as_ref().unwrap().validate().unwrap();
            }
            assert_eq!(used, exact + shortage);
        }
    }
    let mut values = ["Task".to_owned(), "Cell".to_owned()];
    let before = values.clone();
    let swap = 3 * size_of::<String>().div_ceil(size_of::<usize>()) + 1;
    let expected = interface_concepts::reference_failure(
        "receiving sort callback",
        "The retained cursor refused the impending owner swap.",
        at,
    );
    let pointer = expected.message.as_ptr();
    let mut marker = Some(expected);
    let error = sort(
        &mut values,
        &mut |count| {
            if count == swap {
                Err(marker.take().unwrap())
            } else {
                Ok(())
            }
        },
        |a, b, charge| compare(a, b, charge),
    )
    .unwrap_err();
    assert_eq!(error.message.as_ptr(), pointer);
    assert_eq!(values, before, "swap admission precedes the owner move");
}

const MODEL: &str = r#"domain App
type Account has
  ordinal of Int
public closed type Day has
  ordinal of Int
public type Box with any T has
  item of T
public type Node has
  next of Option of Node
rule positive for Int =
  it > 0
public alias Positive to Validated of Int by positive
public def identity with any T(value of T) ret T =
  return value
public def other with any T(value of T) ret T =
  return value
public def answer() ret Account =
  return Account {ordinal: 42}
"#;

fn with_rows<T>(
    action: impl FnOnce(&CheckedRowSummary<'_>, &CheckedRowSummary<'_>, &SourceSnapshot, usize) -> T,
) -> T {
    let alternate = MODEL.replace("return value", "return value # another original");
    let modules = modules(MODEL, &alternate);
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
    let rows = [
        prepared[0].check(&sources[0]),
        prepared[1].check(&sources[1]),
    ];
    let indices = [
        CheckedRowIndex::new(&rows[0], &originals[0], 1024 * 1024).unwrap(),
        CheckedRowIndex::new(&rows[1], &originals[1], 1024 * 1024).unwrap(),
    ];
    let borrowed = [&indices[0], &indices[1]];
    let dependency = CommonDependency::new(&schedule, instance, &borrowed, 1024 * 1024).unwrap();
    assert_eq!(dependency.rows().len(), 2);
    let retained = 1024 * 1024
        + rows
            .iter()
            .map(CheckedRowSummary::metadata_bytes)
            .sum::<usize>()
        + indices
            .iter()
            .map(CheckedRowIndex::metadata_bytes)
            .sum::<usize>()
        + dependency.metadata_bytes();
    action(&rows[0], &rows[1], prepared[0].source, retained)
}

fn function<'a>(summary: &'a CheckedRowSummary<'_>, name: &str) -> &'a Function {
    summary
        .checker
        .functions
        .iter()
        .flatten()
        .find(|function| {
            function
                .source_origin
                .as_ref()
                .is_some_and(|origin| origin.declaration.name == [name])
        })
        .unwrap()
}

fn with_inventory<T>(
    summary: &CheckedRowSummary<'_>,
    rigids: &[ReceivingRigid],
    at: Span,
    retained: usize,
    action: impl FnOnce(&TypeRebinding<'_, '_>, usize) -> T,
) -> T {
    let original = TypeRebinding::new(summary.view(), retained, at).unwrap();
    // Name order deliberately differs from canonical key order. The kernel
    // spelling stays under its already validated Standard alias exception.
    let nominal_names: Vec<_> = original
        .nominals
        .iter()
        .enumerate()
        .map(|(index, row)| {
            if row.name == crate::standard_intrinsics::ARGUMENTS_KERNEL {
                row.name.into()
            } else {
                format!("$receiving:nominal:λ:{}", original.nominals.len() - index)
            }
        })
        .collect();
    let rule_names: Vec<_> = original
        .rules
        .iter()
        .enumerate()
        .map(|(index, _)| format!("$receiving:rule:λ:{}", original.rules.len() - index))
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
    let retained = retained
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
        + size_of_val(rigids);
    let context =
        TypeRebinding::from_inventory(&nominals, &rules, rigids, retained, at, &mut |_| Ok(()))
            .unwrap();
    action(&context, retained + context.metadata_bytes())
}

fn fresh(summary: &CheckedRowSummary<'_>) -> [ReceivingRigid; 2] {
    ["identity", "other"].map(|name| {
        let function = function(summary, name);
        let source = function.source_origin.as_ref().unwrap().rigids[0];
        ReceivingRigid {
            id: if name == "identity" { 713 } else { 714 },
            name: Arc::clone(&summary.checker.rigid_names[&source]),
            span: summary.checker.generic_origins[&source],
        }
    })
}

// Independent physical output inventory: inline headers belong to the carrier,
// vector/box capacity and every nested string belong to their owning form.
fn key_backing(key: &SymbolKey) -> usize {
    let module = match &key.module {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.capacity(),
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.capacity() + domain.capacity(),
    };
    module
        + key.name.capacity() * size_of::<String>()
        + key.name.iter().map(String::capacity).sum::<usize>()
}
fn backing(form: &InlineType) -> usize {
    match form {
        InlineType::Named {
            declaration,
            arguments,
            ..
        } => {
            key_backing(declaration)
                + arguments.capacity() * size_of::<InlineType>()
                + arguments.iter().map(backing).sum::<usize>()
        }
        InlineType::Parameter { owner, .. } => key_backing(owner),
        InlineType::Function {
            parameters,
            result,
            effects,
        } => {
            parameters.capacity() * size_of::<InlineParameter>()
                + parameters
                    .iter()
                    .map(|parameter| parameter.label.capacity() + backing(&parameter.ty))
                    .sum::<usize>()
                + size_of::<InlineType>()
                + backing(result)
                + effects.capacity() * size_of::<String>()
                + effects.iter().map(String::capacity).sum::<usize>()
        }
        InlineType::Validated {
            value,
            rule,
            fingerprint,
        } => size_of::<InlineType>() + backing(value) + key_backing(rule) + fingerprint.capacity(),
        InlineType::Opaque { .. } => 0,
    }
}

fn round_trip(
    context: &TypeRebinding<'_, '_>,
    operation: &ReceivingProjection<'_, '_, '_>,
    form: &InlineType,
    owner: &SymbolKey,
    parameters: &[Ty],
    at: Span,
    retained: usize,
) {
    let mut work = 1001usize;
    let mut charge = |count| {
        work += count;
        Ok(())
    };
    let receiving = context
        .rebind_with_work(form, owner, parameters, at, retained, &mut charge)
        .unwrap();
    let ids: Vec<_> = parameters
        .iter()
        .map(|value| {
            let Ty::Rigid { id, .. } = value else {
                panic!("fresh parameter")
            };
            *id
        })
        .collect();
    let result = operation
        .project_with_work(
            receiving.value(),
            owner,
            &ids,
            at,
            retained
                + receiving.metadata_bytes()
                + size_of::<Vec<usize>>()
                + ids.capacity() * size_of::<usize>(),
            &mut charge,
        )
        .unwrap();
    assert_eq!(result.value(), form);
    assert_eq!(
        result.metadata_bytes(),
        size_of::<ReceivingRowType>() + backing(result.value())
    );
    assert!(result.peak_metadata_bytes() > result.metadata_bytes());
    assert!(work > 1001);
    let baseline = retained
        + receiving.metadata_bytes()
        + result.metadata_bytes()
        + size_of::<Vec<usize>>()
        + ids.capacity() * size_of::<usize>();
    borrowed::exact_comparison(
        operation,
        receiving.value(),
        form,
        owner,
        &ids,
        at,
        baseline,
    );
}

#[test]
fn complete_local_originals_round_trip_nominals_rules_functions_and_fresh_parameters() {
    with_rows(|summary, alternate, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        let rigids = fresh(summary);
        assert_eq!(rigids[0].name, rigids[1].name);
        assert_ne!(rigids[0].span, rigids[1].span);
        with_inventory(
            summary,
            &rigids,
            answer.span,
            retained,
            |context, retained| {
                let operation = context
                    .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                    .unwrap();
                assert!(operation.nominals.windows(2).all(|pair| {
                    context.nominals[pair[0]].name < context.nominals[pair[1]].name
                }));
                let receipt = summary.metadata_bytes();
                let types = [
                    Ty::Int,
                    Ty::Number,
                    Ty::String,
                    Ty::Bool,
                    Ty::Unit,
                    Ty::Never,
                    Ty::named("Account", vec![]),
                    Ty::named("Day", vec![]),
                    Ty::named("Node", vec![]),
                    Ty::named("Box", vec![Ty::list(Ty::String)]),
                    Ty::named("$Validated:positive", vec![Ty::Int]),
                    Ty::named("Dictionary", vec![Ty::String, Ty::Int]),
                    Ty::Function(
                        vec![
                            ("from value".into(), Ty::named("Box", vec![Ty::Int])),
                            ("λ".into(), Ty::String),
                        ],
                        Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
                        0xff,
                    ),
                ];
                for ty in types {
                    let form =
                        export::concept_result(&summary.checker, &ty, owner, &[], answer.span)
                            .unwrap();
                    let other = function(alternate, "answer");
                    let alternative = export::concept_result(
                        &alternate.checker,
                        &ty,
                        &other.source_origin.as_ref().unwrap().declaration,
                        &[],
                        other.span,
                    )
                    .unwrap();
                    assert_eq!(form, alternative);
                    round_trip(
                        context,
                        &operation,
                        &form,
                        owner,
                        &[],
                        answer.span,
                        retained
                            + operation.metadata_bytes()
                            + size_of::<Ty>()
                            + ty_backing(&ty)
                            + 2 * size_of::<InlineType>()
                            + backing(&form)
                            + backing(&alternative),
                    );
                }
                for (index, name) in ["identity", "other"].iter().enumerate() {
                    let function = function(summary, name);
                    let origin = function.source_origin.as_ref().unwrap();
                    let form = export::concept_result(
                        &summary.checker,
                        &function.signature.result,
                        &origin.declaration,
                        &origin.rigids,
                        function.span,
                    )
                    .unwrap();
                    let parameter = Ty::Rigid {
                        id: rigids[index].id,
                        name: Arc::clone(&rigids[index].name),
                    };
                    assert_ne!(origin.rigids[0], rigids[index].id);
                    round_trip(
                        context,
                        &operation,
                        &form,
                        &origin.declaration,
                        std::slice::from_ref(&parameter),
                        function.span,
                        retained
                            + operation.metadata_bytes()
                            + size_of::<Ty>()
                            + size_of::<InlineType>()
                            + backing(&form),
                    );
                    assert!(source.slice(rigids[index].span).is_ok());
                }
                assert_eq!(summary.metadata_bytes(), receipt);
            },
        );
    });
}

fn ty_backing(ty: &Ty) -> usize {
    match ty {
        Ty::Named(name, arguments) => {
            name.capacity()
                + arguments.capacity() * size_of::<Ty>()
                + arguments.iter().map(ty_backing).sum::<usize>()
        }
        Ty::Function(parameters, result, _) => {
            parameters.capacity() * size_of::<(String, Ty)>()
                + parameters
                    .iter()
                    .map(|(label, ty)| label.capacity() + ty_backing(ty))
                    .sum::<usize>()
                + size_of::<Ty>()
                + ty_backing(result)
        }
        _ => 0, // Rigid name backing remains in the live checked inventory.
    }
}

#[test]
fn receiving_projection_and_output_have_independent_exact_capacity_and_work_boundaries() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        let rigids = fresh(summary);
        with_inventory(
            summary,
            &rigids,
            answer.span,
            retained,
            |context, retained| {
                let mut measured = 713usize;
                let operation = context
                    .receiving_projection(answer.span, retained, &mut |count| {
                        measured += count;
                        Ok(())
                    })
                    .unwrap();
                let index_work = measured - 713;
                assert_eq!(
                    operation.metadata_bytes(),
                    size_of::<ReceivingProjection<'_, '_, '_>>()
                        + (operation.nominals.capacity() + operation.rules.capacity())
                            * size_of::<usize>()
                );
                let input = Ty::Function(
                    vec![("from λ".into(), Ty::named(context.nominals[0].name, vec![]))],
                    Box::new(Ty::named(
                        &format!("$Validated:{}", context.rules[0].name),
                        vec![Ty::Int],
                    )),
                    0xff,
                );
                let live =
                    retained + operation.metadata_bytes() + size_of::<Ty>() + ty_backing(&input);
                let result = operation
                    .project_with_work(&input, owner, &[], answer.span, live, &mut |count| {
                        measured += count;
                        Ok(())
                    })
                    .unwrap();
                let total_work = measured - 713;
                let result_peak = result.peak_metadata_bytes();
                assert_eq!(
                    result.metadata_bytes(),
                    size_of::<ReceivingRowType>() + backing(result.value())
                );
                let index_peak = operation.peak_metadata_bytes();
                assert!(index_work > 0 && total_work > index_work);
                for _ in 0..2 {
                    let exact = context
                        .receiving_projection(answer.span, MAXIMUM - index_peak, &mut |_| Ok(()))
                        .unwrap();
                    assert_eq!(exact.metadata_bytes(), operation.metadata_bytes());
                    drop(exact);
                    let error = context
                        .receiving_projection(
                            answer.span,
                            MAXIMUM - index_peak + 1,
                            &mut |_| Ok(()),
                        )
                        .err()
                        .unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    validate(&error, source);
                    let exact = operation
                        .project_with_work(
                            &input,
                            owner,
                            &[],
                            answer.span,
                            MAXIMUM - result_peak,
                            &mut |_| Ok(()),
                        )
                        .unwrap();
                    assert_eq!(exact.value(), result.value());
                    assert_eq!(exact.metadata_bytes(), result.metadata_bytes());
                    drop(exact);
                    let error = operation
                        .project_with_work(
                            &input,
                            owner,
                            &[],
                            answer.span,
                            MAXIMUM - result_peak + 1,
                            &mut |_| Ok(()),
                        )
                        .err()
                        .unwrap();
                    assert_eq!(error.code, "E_LIMIT");
                    validate(&error, source);
                }
                for shortage in [0, 1] {
                    let prefix = 1_000_000 - total_work + shortage;
                    let mut performed = prefix;
                    let mut charge = |count| {
                        performed += count;
                        if performed > 1_000_000 {
                            Err(crate::package::diagnostics::limit(
                                "prepared import work",
                                1_000_000,
                                performed as u64,
                                Some(answer.span),
                            ))
                        } else {
                            Ok(())
                        }
                    };
                    let second = context
                        .receiving_projection(
                            answer.span,
                            live + result.metadata_bytes(),
                            &mut charge,
                        )
                        .unwrap();
                    let output = second.project_with_work(
                        &input,
                        owner,
                        &[],
                        answer.span,
                        live + result.metadata_bytes() + second.metadata_bytes(),
                        &mut charge,
                    );
                    assert_eq!(output.is_ok(), shortage == 0);
                    if let Err(error) = output {
                        assert_eq!(error.code, "E_LIMIT");
                        validate(&error, source);
                    }
                    assert_eq!(performed, 1_000_000 + shortage);
                }
            },
        );
    });
}

#[test]
fn malformed_types_and_generic_authorities_refuse_at_original_spans_without_mutation() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        let rigids = fresh(summary);
        let original = TypeRebinding::new(summary.view(), retained, answer.span).unwrap();
        let error = original
            .receiving_projection(
                answer.span,
                retained + original.metadata_bytes(),
                &mut |_| Ok(()),
            )
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, source);
        with_inventory(
            summary,
            &rigids,
            answer.span,
            retained,
            |context, retained| {
                let operation = context
                    .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                    .unwrap();
                let receipt = summary.metadata_bytes();
                let rule_name = &format!("$Validated:{}", context.rules[0].name);
                let tests = [
                    (Ty::Var(0), vec![]),
                    (Ty::named("$receiving:missing", vec![]), vec![]),
                    (Ty::named(context.nominals[0].name, vec![Ty::Int]), vec![]),
                    (Ty::named(rule_name, vec![]), vec![]),
                    (Ty::named(rule_name, vec![Ty::Int, Ty::Int]), vec![]),
                    (Ty::named("$Validated:missing", vec![Ty::Int]), vec![]),
                    (
                        Ty::Rigid {
                            id: 713,
                            name: Arc::clone(&rigids[0].name),
                        },
                        vec![],
                    ),
                    (
                        Ty::Rigid {
                            id: 714,
                            name: Arc::clone(&rigids[1].name),
                        },
                        vec![713],
                    ),
                    (
                        Ty::Rigid {
                            id: 713,
                            name: Arc::from("Wrong"),
                        },
                        vec![713],
                    ),
                    (Ty::Int, vec![713, 713]),
                    (Ty::Int, vec![715]),
                    (Ty::Function(vec![], Box::new(Ty::Unit), 1 << 10), vec![]),
                ];
                for (ty, parameters) in tests {
                    let mut inspected = 19usize;
                    let error = operation
                        .project_with_work(
                            &ty,
                            owner,
                            &parameters,
                            answer.span,
                            retained
                                + operation.metadata_bytes()
                                + size_of::<Ty>()
                                + ty_backing(&ty)
                                + size_of::<Vec<usize>>()
                                + parameters.capacity() * size_of::<usize>(),
                            &mut |count| {
                                inspected += count;
                                Ok(())
                            },
                        )
                        .err()
                        .unwrap();
                    assert_eq!(error.code, "E_METADATA");
                    validate(&error, source);
                    assert!(error.labels.iter().any(|label| label.span == answer.span));
                    assert!(inspected > 19);
                }
                assert_eq!(summary.metadata_bytes(), receipt);
            },
        );
    });
}

#[test]
fn duplicate_receiving_names_and_prefix_refusals_keep_exact_callback_diagnostic() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let rigids = fresh(summary);
        with_inventory(
            summary,
            &rigids,
            answer.span,
            retained,
            |context, retained| {
                let duplicate = vec![
                    Nominal {
                        name: "same",
                        ..context.nominals[0]
                    },
                    Nominal {
                        name: "same",
                        ..context.nominals[1]
                    },
                ];
                let additional =
                    size_of::<Vec<Nominal<'_>>>() + duplicate.capacity() * size_of::<Nominal<'_>>();
                let second = TypeRebinding::from_inventory(
                    &duplicate,
                    &context.rules,
                    &rigids,
                    retained + additional,
                    answer.span,
                    &mut |_| Ok(()),
                )
                .unwrap();
                let error = second
                    .receiving_projection(
                        answer.span,
                        retained + additional + second.metadata_bytes(),
                        &mut |_| Ok(()),
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_METADATA");
                validate(&error, source);
                let expected = crate::package::diagnostics::limit(
                    "saved receiving work",
                    47,
                    48,
                    Some(answer.span),
                );
                let mut inspected = 0;
                let error = context
                    .receiving_projection(answer.span, retained, &mut |count| {
                        inspected += count;
                        if inspected > 5 {
                            Err(expected.clone())
                        } else {
                            Ok(())
                        }
                    })
                    .err()
                    .unwrap();
                assert_eq!(format!("{error:?}"), format!("{expected:?}"));
                validate(&error, source);
                let mut calls = 0;
                let result = compare("é😸\\\"same", "é😸\\\"tail", &mut |count| {
                    calls += count;
                    Ok(())
                })
                .unwrap();
                assert_eq!(result, "é😸\\\"same".cmp("é😸\\\"tail"));
                assert_eq!(calls, 2 + 2 * ("é😸\\\"".len() + 1));
                let mut short = 0;
                let error = compare("é😸\\\"same", "é😸\\\"tail", &mut |count| {
                    short += count;
                    if short >= calls {
                        Err(expected.clone())
                    } else {
                        Ok(())
                    }
                })
                .err()
                .unwrap();
                assert_eq!(short, calls);
                assert_eq!(format!("{error:?}"), format!("{expected:?}"));
            },
        );
    });
}

#[test]
fn captured_standard_preserves_declared_opacity_and_the_arguments_alias() {
    use crate::{
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let standard = StandardContext::from_root("/absent-receiving-projection-standard");
    let modules = standard_support::modules(&["Rava.Arguments", "Rava.String"], &standard);
    let parsed = ParsedStandard::new(&modules, &standard, 4096).unwrap();
    let plan = StandardPlan::new(&parsed, 4096).unwrap();
    let (module, calls) = crate::package::resolve::standard::link(&plan, 4096).unwrap();
    let summary = check_complete_row(
        module,
        calls,
        RowAuthorities {
            originals: plan.sources(),
            graph: None,
            example_imports: None,
        },
        1024 * 1024,
    )
    .unwrap();
    let source = plan.sources()[0].source;
    let at = source.span(0..0).unwrap();
    let external = 1024 * 1024 + parsed.metadata_bytes() + plan.metadata_bytes();
    let mut store =
        crate::elaboration::checked_rows::store::CheckedRowStore::new(external, at).unwrap();
    let id = store.append_standard(summary, &plan, external).unwrap();
    let summary = &store.retained_standard(&id, at).unwrap().summary;
    let retained = external + store.metadata_bytes() + id.metadata_bytes();
    let receipt = summary.metadata_bytes();
    with_inventory(summary, &[], at, retained, |context, retained| {
        let operation = context
            .receiving_projection(at, retained, &mut |_| Ok(()))
            .unwrap();
        assert!(
            context
                .nominals
                .iter()
                .any(|row| row.name == crate::standard_intrinsics::ARGUMENTS_KERNEL)
        );
        let owner = summary
            .checker
            .functions
            .iter()
            .flatten()
            .find_map(|function| function.source_origin.as_ref())
            .unwrap()
            .declaration
            .clone();
        let originals =
            TypeRebinding::new(summary.view(), retained + operation.metadata_bytes(), at).unwrap();
        for original in &originals.nominals {
            let ty = Ty::named(original.name, vec![Ty::Int; original.arity]);
            let form = export::concept_result(&summary.checker, &ty, &owner, &[], at).unwrap();
            round_trip(
                context,
                &operation,
                &form,
                &owner,
                &[],
                at,
                retained
                    + operation.metadata_bytes()
                    + originals.metadata_bytes()
                    + size_of::<SymbolKey>()
                    + key_backing(&owner)
                    + size_of::<Ty>()
                    + ty_backing(&ty)
                    + size_of::<InlineType>()
                    + backing(&form),
            );
            let InlineType::Named {
                declaration,
                opaque,
                ..
            } = &form
            else {
                panic!("nominal form")
            };
            assert_eq!(declaration, original.key);
            assert_eq!(*opaque, original.opaque);
        }
        assert_eq!(summary.metadata_bytes(), receipt);
    });
}

#[test]
fn finite_depth_node_and_canonical_byte_refusals_keep_work_and_original_locations() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        with_inventory(summary, &[], answer.span, retained, |context, retained| {
            let operation = context
                .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                .unwrap();
            let mut deep = Ty::Int;
            for _ in 0..MAX_TYPE_DEPTH {
                deep = Ty::list(deep);
            }
            let mut parameters = Vec::new();
            for _ in 0..rava_core::MAX_PARAMETERS {
                let mut ty = Ty::Int;
                for _ in 0..66 {
                    ty = Ty::list(ty);
                }
                parameters.push(("value".into(), ty));
            }
            let wide = Ty::Function(parameters, Box::new(Ty::Unit), 0);
            let large = Ty::Function(vec![("λ".repeat(35_000), Ty::Int)], Box::new(Ty::Unit), 0);
            for (ty, resource) in [
                (deep, "receiving type depth"),
                (wide, "receiving type nodes"),
                (large, "receiving canonical type bytes"),
            ] {
                let mut inspected = 713usize;
                let error = operation
                    .project_with_work(
                        &ty,
                        owner,
                        &[],
                        answer.span,
                        retained + operation.metadata_bytes() + size_of::<Ty>() + ty_backing(&ty),
                        &mut |count| {
                            inspected += count;
                            Ok(())
                        },
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_LIMIT");
                validate(&error, source);
                assert!(format!("{:?}", error.explanation).contains(resource));
                assert!(inspected > 713);
            }
        });
    });
}

#[test]
fn early_unresolved_and_malformed_validation_refusals_leave_the_later_work_unvisited() {
    with_rows(|summary, _, source, retained| {
        let answer = function(summary, "answer");
        let owner = &answer.source_origin.as_ref().unwrap().declaration;
        with_inventory(summary, &[], answer.span, retained, |context, retained| {
            let operation = context
                .receiving_projection(answer.span, retained, &mut |_| Ok(()))
                .unwrap();
            let late = "unvisited-λ".repeat(4096);
            let malformed = Ty::named(
                &format!("$Validated:{}", context.rules[0].name),
                vec![Ty::Var(0), Ty::named(&late, vec![])],
            );
            let early = Ty::Function(
                vec![("value".into(), Ty::Var(0)), (late, Ty::Int)],
                Box::new(Ty::Unit),
                0,
            );
            for ty in [malformed, early] {
                let mut inspected = 713usize;
                let error = operation
                    .project_with_work(
                        &ty,
                        owner,
                        &[],
                        answer.span,
                        retained + operation.metadata_bytes() + size_of::<Ty>() + ty_backing(&ty),
                        &mut |count| {
                            inspected += count;
                            Ok(())
                        },
                    )
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_METADATA");
                validate(&error, source);
                assert!(
                    inspected > 713 && inspected < 1024,
                    "late text remained unvisited: {inspected}"
                );
            }
        });
    });
}
