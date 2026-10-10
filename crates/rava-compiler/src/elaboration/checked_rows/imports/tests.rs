use super::super::{index::CheckedRowIndex, test_support::*};
use super::*;
use crate::package::local::all_rows::schedule::RowSchedule;
use rava_source::{SourceSnapshot, identity::InlineParameter};
mod inventory;

#[test]
fn six_receiving_scalars_preserve_original_canonical_facts_and_exact_work() {
    with_row(MODEL, |summary, prepared| {
        let function = function(summary, "answer");
        let at = function.span;
        let owner = &function.source_origin.as_ref().unwrap().declaration;
        let context = TypeRebinding::new(summary.view(), 4096, at).unwrap();
        for ty in [
            Ty::Int,
            Ty::Number,
            Ty::String,
            Ty::Bool,
            Ty::Unit,
            Ty::Never,
        ] {
            let expected = project(summary, &ty);
            let mut steps = 0;
            let rebound = context
                .rebind_with_work(&expected, owner, &[], at, 4096, &mut |count| {
                    steps += count;
                    Ok(())
                })
                .unwrap();
            assert_eq!(rebound.value(), &ty);
            assert_eq!(project(summary, rebound.value()), expected);
            let bytes = rebound.metadata_bytes();
            let peak = rebound.peak_metadata_bytes();
            for allowance in [steps, steps - 1] {
                let refusal = Diagnostic::at("E_LIMIT", "R065", "scalar rebinding work", at);
                let mut remaining = allowance;
                let result =
                    context.rebind_with_work(&expected, owner, &[], at, 4096, &mut |count| {
                        if count > remaining {
                            return Err(refusal.clone());
                        }
                        remaining -= count;
                        Ok(())
                    });
                if allowance == steps {
                    let value = result.unwrap();
                    assert_eq!(value.value(), &ty);
                    assert_eq!(
                        (value.metadata_bytes(), value.peak_metadata_bytes()),
                        (bytes, peak)
                    );
                    assert_eq!(remaining, 0);
                } else {
                    let error = result.err().unwrap();
                    assert_eq!(error.code, refusal.code);
                    assert_eq!(error.message, refusal.message);
                    assert_eq!(error.labels, refusal.labels);
                }
            }
            for change in 0..4 {
                let mut wrong = expected.clone();
                let InlineType::Named {
                    declaration,
                    arguments,
                    opaque,
                } = &mut wrong
                else {
                    panic!("scalar");
                };
                match change {
                    0 => declaration.kind = SymbolKind::Record,
                    1 => {
                        declaration.module = ModuleIdentity::Core {
                            catalog_digest: "0".repeat(64),
                        }
                    }
                    2 => arguments.push(expected.clone()),
                    _ => *opaque = true,
                }
                let error = context
                    .rebind_with_work(&wrong, owner, &[], at, 4096, &mut |_| Ok(()))
                    .err()
                    .unwrap();
                assert_eq!(error.code, "E_METADATA");
                validate(&error, prepared.source);
            }
        }
    });
}

const MODEL: &str = "domain App\ntype Account has\n  ordinal of Int\npublic closed type Day has\n  ordinal of Int\npublic type Box with any T has\n  item of T\npublic rule positive for Int =\n  it > 0\npublic def identity with any T(value of T) ret T =\n  return value\npublic def answer() ret Account =\n  return Account {ordinal: 42}\n";
fn with_row(text: &str, f: impl FnOnce(&mut CheckedRowSummary<'_>, &PreparedRow<'_>)) {
    let modules = modules(text, text);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let mut summary = prepared.check(&rows);
    f(&mut summary, &prepared);
}
fn function<'a>(summary: &'a CheckedRowSummary<'_>, name: &str) -> &'a Function {
    summary
        .checker
        .functions
        .iter()
        .flatten()
        .find(|f| {
            f.source_origin
                .as_ref()
                .is_some_and(|o| o.declaration.name == [name])
        })
        .unwrap()
}
fn project(summary: &CheckedRowSummary<'_>, ty: &Ty) -> InlineType {
    let f = function(summary, "answer");
    export::concept_result(
        &summary.checker,
        ty,
        &f.source_origin.as_ref().unwrap().declaration,
        &[],
        f.span,
    )
    .unwrap()
}
fn invalid_form(
    context: &TypeRebinding<'_, '_>,
    form: &InlineType,
    owner: &SymbolKey,
    at: Span,
    source: &SourceSnapshot,
) {
    let error = context
        .rebind_value(form, owner, &[], at, 4096)
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    validate(&error, source);
    assert!(error.labels.iter().any(|label| label.span == at));
}
#[test]
fn admitted_private_public_closed_and_generic_types_round_trip() {
    let modules = modules(MODEL, MODEL);
    let schedule = RowSchedule::new(&modules, 0).unwrap();
    let originals = schedule
        .originals(schedule.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let prepared = PreparedRow::new(&modules, &originals, false);
    let rows = [prepared.original()];
    let summary = prepared.check(&rows);
    let index = CheckedRowIndex::new(&summary, &originals, 4096).unwrap();
    let answer = index
        .functions()
        .find(|f| f.origin().declaration.name == ["answer"])
        .unwrap();
    let context = TypeRebinding::new(summary.view(), 4096, answer.function().span).unwrap();
    let types = [
        Ty::Named("Account".into(), vec![]),
        Ty::Named("Day".into(), vec![]),
        Ty::Named("Box".into(), vec![Ty::list(Ty::String)]),
        Ty::Named("$Validated:positive".into(), vec![Ty::Int]),
        Ty::Function(
            vec![("from value".into(), Ty::Int)],
            Box::new(Ty::String),
            (1 << 2) | (1 << 5),
        ),
        Ty::named("Dictionary", vec![Ty::String, Ty::Int]),
    ];
    for ty in types {
        let form = answer
            .canonical_type(&ty, answer.function().span, 4096 + context.metadata_bytes())
            .unwrap();
        let rebound = context
            .rebind(
                &form,
                &answer.origin().declaration,
                &[],
                answer.function().span,
                4096 + context.metadata_bytes() + form.metadata_bytes(),
            )
            .unwrap();
        assert_eq!(rebound.value(), &ty);
        assert_eq!(&project(&summary, rebound.value()), form.value());
        let (value, retained, peak) = rebound.into_parts();
        assert_eq!(value, ty);
        assert!(retained > 0 && peak >= retained);
    }
}
#[test]
fn same_spelled_nominal_in_another_package_instance_is_rejected() {
    let a = modules_named("first", MODEL, MODEL);
    let different_body = MODEL.replace("42", "6 times 7");
    let b = modules_named("second", &different_body, &different_body);
    let sa = RowSchedule::new(&a, 0).unwrap();
    let sb = RowSchedule::new(&b, 0).unwrap();
    let oa = sa
        .originals(sa.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let ob = sb
        .originals(sb.instances().next().unwrap(), Some("left"), 0)
        .unwrap();
    let a = PreparedRow::new(&a, &oa, false);
    let b = PreparedRow::new(&b, &ob, false);
    let ra = [a.original()];
    let rb = [b.original()];
    let ca = a.check(&ra);
    let cb = b.check(&rb);
    assert_ne!(a.owner, b.owner);
    let form = project(&ca, &Ty::named("Account", vec![]));
    let f = function(&cb, "answer");
    let context = TypeRebinding::new(cb.view(), 4096, f.span).unwrap();
    invalid_form(
        &context,
        &form,
        &f.source_origin.as_ref().unwrap().declaration,
        f.span,
        b.source,
    );
}
#[test]
fn generic_ordinal_rebinds_to_receiving_rigid_and_concrete_types() {
    with_row(MODEL, |summary, prepared| {
        let f = function(summary, "identity");
        let at = f.span;
        let origin = f.source_origin.as_ref().unwrap();
        let owner = origin.declaration.clone();
        let form = export::concept_result(
            &summary.checker,
            &f.signature.result,
            &owner,
            &origin.rigids,
            at,
        )
        .unwrap();
        let receiving = Ty::Rigid {
            id: 713,
            name: Arc::from("Receiving"),
        };
        summary
            .checker
            .rigid_names
            .insert(713, Arc::from("Receiving"));
        let context = TypeRebinding::new(summary.view(), 4096, at).unwrap();
        for parameter in [receiving, Ty::list(Ty::Int)] {
            let result = context
                .rebind_value(&form, &owner, std::slice::from_ref(&parameter), at, 4096)
                .unwrap();
            assert_eq!(result.value(), &parameter);
        }
        for wrong in [
            Ty::Var(0),
            Ty::Rigid {
                id: 714,
                name: Arc::from("Receiving"),
            },
            Ty::named("Missing", vec![]),
            Ty::Function(vec![], Box::new(Ty::Int), 1 << 12),
        ] {
            let error = context
                .rebind_value(&form, &owner, &[wrong], at, 4096)
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, prepared.source);
        }
        invalid_form(&context, &form, &owner, at, prepared.source);
        let mut other = owner.clone();
        other.name = vec!["answer".into()];
        let error = context
            .rebind_value(&form, &other, &[Ty::Int], at, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, prepared.source);
    });
}
#[test]
fn canonical_nominal_rule_and_effect_mutations_keep_original_spans() {
    with_row(MODEL, |summary, prepared| {
        let f = function(summary, "answer");
        let owner = &f.source_origin.as_ref().unwrap().declaration;
        let context = TypeRebinding::new(summary.view(), 4096, f.span).unwrap();
        let record = project(summary, &Ty::named("Account", vec![]));
        let mut forms = vec![InlineType::Opaque { token: 1 }];
        for mutation in 0..4 {
            let mut form = record.clone();
            let InlineType::Named {
                declaration,
                arguments,
                opaque,
            } = &mut form
            else {
                panic!()
            };
            match mutation {
                0 => *opaque = !*opaque,
                1 => arguments.push(project(summary, &Ty::Int)),
                2 => declaration.kind = SymbolKind::Variant,
                _ => declaration.name = vec!["Missing".into()],
            }
            forms.push(form);
        }
        let mut core = project(summary, &Ty::Int);
        if let InlineType::Named { declaration, .. } = &mut core {
            declaration.module = ModuleIdentity::Core {
                catalog_digest: "0".repeat(64),
            };
        }
        forms.push(core);
        let validated = project(summary, &Ty::named("$Validated:positive", vec![Ty::Int]));
        for wrong_rule in [false, true] {
            let mut form = validated.clone();
            if let InlineType::Validated {
                rule, fingerprint, ..
            } = &mut form
            {
                if wrong_rule {
                    rule.name = vec!["absent rule".into()];
                } else {
                    *fingerprint = "0".repeat(64);
                }
            }
            forms.push(form);
        }
        for effects in [
            vec!["Network", "Console"],
            vec!["Network", "Network"],
            vec!["Unknown"],
        ] {
            forms.push(InlineType::Function {
                parameters: vec![],
                result: Box::new(project(summary, &Ty::Int)),
                effects: effects.into_iter().map(str::to_owned).collect(),
            });
        }
        for form in forms {
            invalid_form(&context, &form, owner, f.span, prepared.source);
        }
    });
}
#[test]
fn context_and_output_admission_accept_exact_and_refuse_one_byte_short() {
    with_row(MODEL, |summary, prepared| {
        let f = function(summary, "answer");
        let at = f.span;
        let owner = &f.source_origin.as_ref().unwrap().declaration;
        let context = TypeRebinding::new(summary.view(), 8192, at).unwrap();
        let bytes = context.peak_metadata_bytes();
        let exact = TypeRebinding::new(summary.view(), MAXIMUM - bytes, at).unwrap();
        assert_eq!(exact.metadata_bytes(), context.metadata_bytes());
        let error = TypeRebinding::new(summary.view(), MAXIMUM - bytes + 1, at)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
        let form = project(
            summary,
            &Ty::Function(
                vec![("from input".into(), Ty::list(Ty::String))],
                Box::new(Ty::Int),
                0,
            ),
        );
        let output = context
            .rebind_value(&form, owner, &[], at, 8192 + bytes)
            .unwrap();
        let cost = output.peak_metadata_bytes();
        assert!(output.metadata_bytes() <= cost);
        for _ in 0..3 {
            assert_eq!(
                context
                    .rebind_value(&form, owner, &[], at, MAXIMUM - cost)
                    .unwrap()
                    .value(),
                output.value()
            );
        }
        let error = context
            .rebind_value(&form, owner, &[], at, MAXIMUM - cost + 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
    });
}
#[test]
fn broad_canonical_and_substituted_work_limits_have_typed_failures() {
    with_row(MODEL, |summary, prepared| {
        let f = function(summary, "answer");
        let at = f.span;
        let owner = &f.source_origin.as_ref().unwrap().declaration;
        let context = TypeRebinding::new(summary.view(), 4096, at).unwrap();
        let int = project(summary, &Ty::Int);
        let broad = InlineType::Function {
            parameters: (0..512)
                .map(|i| InlineParameter {
                    label: format!("argument{i}"),
                    ty: int.clone(),
                })
                .collect(),
            result: Box::new(int.clone()),
            effects: vec![],
        };
        let error = context
            .rebind_value(&broad, owner, &[], at, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
        let parameter = InlineType::Parameter {
            owner: owner.clone(),
            ordinal: 0,
        };
        let mut deep = Ty::Int;
        for _ in 0..MAX_TYPE_DEPTH {
            deep = Ty::list(deep);
        }
        let error = context
            .rebind_value(&parameter, owner, &[deep], at, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
        let wide = Ty::Function(
            (0..MAX_MATERIALIZED_TYPE_NODES)
                .map(|_| ("x".into(), Ty::Int))
                .collect(),
            Box::new(Ty::Int),
            0,
        );
        let error = context
            .rebind_value(&parameter, owner, &[wide], at, 4096)
            .err()
            .unwrap();
        assert_eq!(error.code, "E_LIMIT");
        validate(&error, prepared.source);
    });
}

#[test]
fn captured_standard_arguments_keep_the_public_alias_identity() {
    use crate::package::{Package, local::CapturedStandardInput};
    use rava_source::{SourceLimit, SourceStore};
    let text = "domain App\nimport Rava.Arguments as Args\npublic def answer(from value of Args.Arguments) ret Args.Arguments =\n  return value\n";
    let snapshot = |path: &str, bytes: &[u8]| {
        SourceStore::default()
            .add(path, bytes, SourceLimit::default())
            .unwrap()
    };
    let catalog: serde_json::Value = serde_json::from_slice(rava_stdlib::CATALOG_BYTES).unwrap();
    let modules = catalog["modules"].as_array().unwrap();
    let mut selected = std::collections::BTreeSet::new();
    let mut pending = vec!["Rava.Arguments".to_owned()];
    while let Some(domain) = pending.pop() {
        if !selected.insert(domain.clone()) {
            continue;
        }
        let row = modules.iter().find(|r| r["domain"] == domain).unwrap();
        pending.extend(
            row["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned()),
        );
    }
    let standard = modules
        .iter()
        .filter(|r| selected.contains(r["domain"].as_str().unwrap()))
        .map(|r| {
            let path = r["path"].as_str().unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|f| f.path == path)
                .unwrap()
                .bytes;
            CapturedStandardInput {
                domain: r["domain"].as_str().unwrap().into(),
                path: path.into(),
                source: snapshot(&format!("/captured-standard/{path}"), bytes),
            }
        })
        .collect();
    let package = Package::from_immutable_standalone(
        snapshot("/retained/app.rava", text.as_bytes()),
        Some("App"),
        standard,
        plain_configuration(),
        0,
    )
    .unwrap();
    let (mut module, calls) = package.linked_with_standard(true, None).unwrap();
    let initialized = constants::initializers(&mut module, &calls).unwrap();
    let mut checker = Checker::with_standard(&module, false, None, &initialized).unwrap();
    checker.check_all().unwrap();
    assert!(checker.diagnostics.is_empty(), "{:?}", checker.diagnostics);
    let f = checker
        .functions
        .iter()
        .flatten()
        .find(|f| {
            f.source_origin
                .as_ref()
                .is_some_and(|o| o.declaration.name == ["answer"])
        })
        .unwrap();
    let owner = &f.source_origin.as_ref().unwrap().declaration;
    let ty = Ty::named(crate::standard_intrinsics::ARGUMENTS_KERNEL, vec![]);
    let form = export::concept_result(&checker, &ty, owner, &[], f.span).unwrap();
    assert!(
        matches!(&form, InlineType::Named { declaration, opaque: true, .. } if declaration.kind == SymbolKind::Alias && declaration.name == ["Arguments"])
    );
    let context = TypeRebinding::new(CheckedRowView::new(&checker), 4096, f.span).unwrap();
    assert_eq!(
        context
            .rebind_value(&form, owner, &[], f.span, 4096)
            .unwrap()
            .value(),
        &ty
    );
}

#[test]
fn canonical_identity_rebinds_changed_local_nominal_and_rule_names() {
    with_row(MODEL, |summary, prepared| {
        let f = function(summary, "answer");
        let owner = f.source_origin.as_ref().unwrap().declaration.clone();
        let at = f.span;
        let original = project(
            summary,
            &Ty::Function(
                vec![("value".into(), Ty::named("Account", vec![]))],
                Box::new(Ty::named("$Validated:positive", vec![Ty::Int])),
                0,
            ),
        );
        let record = summary.checker.declarations.remove("Account").unwrap();
        summary
            .checker
            .declarations
            .insert("$import:Account".into(), record);
        let origin = summary
            .checker
            .standard_intrinsics
            .declarations
            .remove("Account")
            .unwrap();
        summary
            .checker
            .standard_intrinsics
            .declarations
            .insert("$import:Account".into(), origin);
        let rule = summary.checker.rules.remove("positive").unwrap();
        summary
            .checker
            .rules
            .insert("$import:positive".into(), rule);
        let origin = summary
            .checker
            .standard_intrinsics
            .symbols
            .remove(&(SymbolKind::Rule, "positive".into()))
            .unwrap();
        summary
            .checker
            .standard_intrinsics
            .symbols
            .insert((SymbolKind::Rule, "$import:positive".into()), origin);
        let context = TypeRebinding::new(summary.view(), 4096, at).unwrap();
        let rebound = context
            .rebind_value(&original, &owner, &[], at, 4096)
            .unwrap();
        assert_eq!(
            rebound.value(),
            &Ty::Function(
                vec![("value".into(), Ty::named("$import:Account", vec![]))],
                Box::new(Ty::named("$Validated:$import:positive", vec![Ty::Int])),
                0
            )
        );
        assert_eq!(project(summary, rebound.value()), original);
        assert!(prepared.source.slice(at).is_ok());
    });
}
