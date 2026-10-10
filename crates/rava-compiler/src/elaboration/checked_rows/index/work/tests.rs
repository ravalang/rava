//! Metered original projection uses genuine completed Local and Standard rows.
use super::*;
use crate::elaboration::checked_rows::{families::CommonDependency, test_support::*};
use crate::package::local::all_rows::schedule::RowSchedule;
use rava_source::{Diagnostic, SourceSnapshot, diagnostic::FactValue, identity::InlineParameter};
use std::mem::size_of_val;

const SOURCE: &str = "domain App\r\nalias Scalar to Int\r\ntype Account has\r\n  ordinal of Int\r\npublic type Box with any T has\r\n  item of T\r\npublic closed type Day has\r\n  ordinal of Int\r\nlet minimum be 0\r\ndef accepted(from number of Scalar) ret Bool =\r\n  return number > minimum\r\nrule positive for Int =\r\n  call accepted(from: it)\r\npublic alias Positive to Validated of Int by positive\r\ndef identity with any T(value of T) ret T =\r\n  return value\r\npublic def make() ret Account =\r\n  return Account {ordinal: 42}\r\npublic def accepts(from candidate of Scalar) ret Bool =\r\n  let predicate be function(value of Int) ret Bool =\r\n    return call accepted(from: value)\r\n  return call predicate(value: call identity(value: candidate))\r\n";

fn local<T>(
    action: impl FnOnce(&CheckedRowIndex<'_, '_>, &CheckedRowIndex<'_, '_>, &SourceSnapshot, usize) -> T,
) -> T {
    let alternate = SOURCE.replace("return value", "return value # alternative original");
    let modules = modules(SOURCE, &alternate);
    let schedule = RowSchedule::new(&modules, 4096).unwrap();
    let instance = schedule.instances().next().unwrap();
    let originals = [
        schedule.originals(instance, Some("left"), 4096).unwrap(),
        schedule.originals(instance, Some("right"), 4096).unwrap(),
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
        + modules.metadata_bytes()
        + rows
            .iter()
            .map(CheckedRowSummary::metadata_bytes)
            .sum::<usize>()
        + indices
            .iter()
            .map(CheckedRowIndex::metadata_bytes)
            .sum::<usize>()
        + dependency.metadata_bytes();
    action(&indices[0], &indices[1], prepared[0].source, retained)
}
fn function<'a>(index: &'a CheckedRowIndex<'_, '_>, name: &str) -> CheckedFunctionRef<'a> {
    index
        .functions()
        .find(|function| function.origin().declaration.name == [name])
        .unwrap()
}
fn key_backing(key: &SymbolKey) -> usize {
    let module = match &key.module {
        ModuleIdentity::Project { domain } => domain.capacity(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.capacity() + domain.capacity(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::capacity),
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
        _ => 0, // Rigid names retain their checked Arc owner in the row baseline.
    }
}
fn validate(error: &Diagnostic, source: &SourceSnapshot, span: Span) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(error.labels.iter().any(|label| label.span == span));
    assert!(
        error
            .labels
            .iter()
            .all(|label| source.slice(label.span).is_ok())
    );
}
fn limit(error: &Diagnostic, resource: &str) {
    assert_eq!(error.code, "E_LIMIT");
    assert!(
        error
            .explanation
            .as_ref()
            .unwrap()
            .facts
            .iter()
            .any(|fact| {
                matches!(&fact.value, FactValue::Budget { name, .. } if name == resource)
            })
    );
}
fn parity(function: CheckedFunctionRef<'_>, ty: &Ty, retained: usize, work: &mut usize) {
    let span = function.function().span;
    let ordinary = function.canonical_type(ty, span, retained).unwrap();
    let form = function
        .canonical_type_with_work(
            ty,
            span,
            retained + ordinary.metadata_bytes(),
            &mut |steps| {
                *work += steps;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(form.value(), ordinary.value());
    assert_eq!(form.metadata_bytes(), ordinary.metadata_bytes());
    assert!(form.metadata_bytes() >= size_of::<AdmittedRowType>() + backing(form.value()));
    assert!(form.peak_metadata_bytes() >= form.metadata_bytes());
}

#[test]
fn complete_local_alternatives_private_rules_initializers_lambdas_and_generics_keep_parity() {
    local(|left, right, _, retained| {
        let receipts = [left.metadata_bytes(), right.metadata_bytes()];
        let mut work = 713;
        for original in left.functions() {
            let alternative = right
                .function(
                    &original.origin().declaration,
                    &original.origin().derivation,
                )
                .unwrap();
            for (first, second) in std::iter::once((
                &original.function().signature.result,
                &alternative.function().signature.result,
            ))
            .chain(
                original
                    .function()
                    .signature
                    .parameters
                    .iter()
                    .zip(&alternative.function().signature.parameters)
                    .map(|((_, first), (_, second))| (first, second)),
            ) {
                parity(original, first, retained, &mut work);
                let a = original
                    .canonical_type_with_work(
                        first,
                        original.function().span,
                        retained,
                        &mut |_| Ok(()),
                    )
                    .unwrap();
                let b = alternative
                    .canonical_type_with_work(
                        second,
                        alternative.function().span,
                        retained + a.metadata_bytes(),
                        &mut |_| Ok(()),
                    )
                    .unwrap();
                assert_eq!(a.value(), b.value());
                assert_ne!(
                    original.origin().source.file,
                    alternative.origin().source.file
                );
            }
        }
        assert!(left.functions().any(|function| function.function().lambda));
        assert!(
            left.functions()
                .any(|function| function.origin().declaration.kind == SymbolKind::Constant)
        );
        let owner = function(left, "make");
        let types = [
            Ty::Named("Account".into(), vec![]),
            Ty::Named("Day".into(), vec![]),
            Ty::Named(
                "Box".into(),
                vec![Ty::Named("List".into(), vec![Ty::String])],
            ),
            Ty::Named("$Validated:positive".into(), vec![Ty::Int]),
            Ty::Named("Dictionary".into(), vec![Ty::String, Ty::Int]),
            Ty::Function(
                vec![("from λ\"\\😸".into(), Ty::Int)],
                Box::new(Ty::String),
                0xff,
            ),
        ];
        let input = size_of_val(&types) + types.iter().map(ty_backing).sum::<usize>();
        for ty in &types {
            parity(owner, ty, retained + input, &mut work);
        }
        let generic = function(left, "identity");
        let form = generic
            .canonical_type_with_work(
                &generic.function().signature.result,
                generic.function().span,
                retained + input,
                &mut |_| Ok(()),
            )
            .unwrap();
        assert!(
            matches!(form.value(), InlineType::Parameter { owner, ordinal: 0 } if owner == &generic.origin().declaration)
        );
        assert!(work > 713 && work < 1_000_000);
        assert_eq!([left.metadata_bytes(), right.metadata_bytes()], receipts);
    });
}

#[test]
fn captured_standard_original_types_and_the_compiled_arguments_carrier_use_real_handles() {
    use crate::{
        package::local::all_rows::standard::{
            ParsedStandard, StandardPlan, test_support as standard_support,
        },
        standard::StandardContext,
    };
    let standard = StandardContext::from_root("/absent-original-type-work-standard");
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
    let at = plan.sources()[0].source.span(0..0).unwrap();
    let external =
        1024 * 1024 + modules.metadata_bytes() + parsed.metadata_bytes() + plan.metadata_bytes();
    let mut store = store::CheckedRowStore::new(external, at).unwrap();
    let id = store.append_standard(summary, &plan, external).unwrap();
    let summary = &store.retained_standard(&id, at).unwrap().summary;
    let retained = external + store.metadata_bytes() + id.metadata_bytes();
    let receipt = store.metadata_bytes();
    let mut work = 713;
    let mut count = 0;
    for body in summary.checker.functions.iter().flatten() {
        let Some(origin) = &body.source_origin else {
            continue;
        };
        let handle = store
            .standard_function(
                &id,
                &origin.declaration,
                origin.derivation,
                body.span,
                retained,
            )
            .unwrap()
            .unwrap();
        let member = store.function(&handle, body.span).unwrap();
        let baseline = retained + handle.metadata_bytes();
        for ty in std::iter::once(&body.signature.result)
            .chain(body.signature.parameters.iter().map(|(_, ty)| ty))
        {
            parity(member, ty, baseline, &mut work);
            count += 1;
        }
    }
    assert!(count > 10 && work > 713 && work < 1_000_000);
    let body = summary
        .checker
        .functions
        .iter()
        .flatten()
        .find(|body| body.source_origin.is_some())
        .unwrap();
    let origin = body.source_origin.as_ref().unwrap();
    let handle = store
        .standard_function(
            &id,
            &origin.declaration,
            origin.derivation,
            body.span,
            retained,
        )
        .unwrap()
        .unwrap();
    let member = store.function(&handle, body.span).unwrap();
    let kernel = Ty::Named(crate::standard_intrinsics::ARGUMENTS_KERNEL.into(), vec![]);
    parity(
        member,
        &kernel,
        retained + handle.metadata_bytes() + size_of::<Ty>() + ty_backing(&kernel),
        &mut work,
    );
    let form = member
        .canonical_type_with_work(
            &kernel,
            body.span,
            retained + handle.metadata_bytes(),
            &mut |_| Ok(()),
        )
        .unwrap();
    assert!(
        matches!(form.value(), InlineType::Named { declaration, arguments, opaque: true } if declaration.kind == SymbolKind::Alias && declaration.name == ["Arguments"] && arguments.is_empty())
    );
    let malformed = Ty::Named(
        crate::standard_intrinsics::ARGUMENTS_KERNEL.into(),
        vec![Ty::Named("late".repeat(16_384), vec![])],
    );
    let mut visited = 713;
    let error = member
        .canonical_type_with_work(
            &malformed,
            body.span,
            retained
                + handle.metadata_bytes()
                + form.metadata_bytes()
                + size_of::<Ty>()
                + ty_backing(&malformed),
            &mut |steps| {
                visited += steps;
                Ok(())
            },
        )
        .err()
        .unwrap();
    assert_eq!(error.code, "E_METADATA");
    let source = plan
        .sources()
        .iter()
        .find(|source| source.source.file() == body.span.file())
        .unwrap();
    validate(&error, source.source, body.span);
    assert!(visited > 713 && visited < 4096);
    assert_eq!(store.metadata_bytes(), receipt);
}

#[test]
fn original_output_receipts_and_workspace_have_repeatable_nonzero_exact_short_boundaries() {
    local(|index, _, source, retained| {
        let member = function(index, "make");
        let span = member.function().span;
        let ty = Ty::Function(
            vec![(
                "from \"\\é😸".repeat(32),
                Ty::Named("Box".into(), vec![Ty::Int]),
            )],
            Box::new(Ty::Named("$Validated:positive".into(), vec![Ty::Int])),
            0xff,
        );
        let input = size_of::<Ty>() + ty_backing(&ty);
        let mut work = 713;
        let probe = member
            .canonical_type_with_work(&ty, span, retained + input, &mut |steps| {
                work += steps;
                Ok(())
            })
            .unwrap();
        let peak = probe.peak_metadata_bytes();
        let bytes = probe.metadata_bytes();
        let physical = size_of::<AdmittedRowType>() + backing(probe.value());
        assert!(bytes >= physical && peak > bytes);
        let expected = member
            .canonical_type(&ty, span, retained + input + bytes)
            .unwrap();
        assert_eq!(bytes, expected.metadata_bytes());
        assert_eq!(probe.value(), expected.value());
        assert!(peak >= expected.peak_metadata_bytes() + export::row_work::workspace());
        drop(probe);
        drop(expected);
        for _ in 0..3 {
            let exact = MAXIMUM - peak;
            assert!(exact > retained + input);
            let mut repeated_work = 713;
            let form = member
                .canonical_type_with_work(&ty, span, exact, &mut |steps| {
                    repeated_work += steps;
                    Ok(())
                })
                .unwrap();
            assert_eq!(
                (
                    form.metadata_bytes(),
                    form.peak_metadata_bytes(),
                    repeated_work
                ),
                (bytes, peak, work)
            );
            assert_eq!(
                size_of::<AdmittedRowType>() + backing(form.value()),
                physical
            );
            drop(form);
            let error = member
                .canonical_type_with_work(&ty, span, exact + 1, &mut |_| Ok(()))
                .err()
                .unwrap();
            validate(&error, source, span);
            limit(&error, "checked-row type metadata bytes");
        }
    });
}

#[test]
fn one_persistent_work_cursor_preserves_exact_short_refusal_and_callback_identity() {
    local(|index, _, source, retained| {
        let member = function(index, "make");
        let span = member.function().span;
        let ty = Ty::Function(
            vec![("é😸\"\\".repeat(80), Ty::Named("Account".into(), vec![]))],
            Box::new(Ty::Bool),
            0,
        );
        let input = size_of::<Ty>() + ty_backing(&ty);
        let mut cost = 0;
        member
            .canonical_type_with_work(&ty, span, retained + input, &mut |steps| {
                cost += steps;
                Ok(())
            })
            .unwrap();
        assert!(cost > 713 && cost < 1_000_000);
        for shortage in [0, 1] {
            let mut work = 1_000_000 - cost + shortage;
            let result =
                member.canonical_type_with_work(&ty, span, retained + input, &mut |steps| {
                    work += steps;
                    if work > 1_000_000 {
                        Err(crate::package::diagnostics::limit(
                            "prepared import work",
                            1_000_000,
                            work as u64,
                            Some(span),
                        ))
                    } else {
                        Ok(())
                    }
                });
            assert_eq!(result.is_ok(), shortage == 0);
            assert_eq!(work, 1_000_000 + shortage);
            if let Err(error) = result {
                validate(&error, source, span);
                limit(&error, "prepared import work");
            }
        }
        let error =
            crate::package::diagnostics::limit("retained test cursor", 713, 714, Some(span));
        let expected = format!("{error:?}");
        let mut remaining = 8;
        let returned = member
            .canonical_type_with_work(&ty, span, retained + input, &mut |steps| {
                if steps > remaining {
                    return Err(error.clone());
                }
                remaining -= steps;
                Ok(())
            })
            .err()
            .unwrap();
        assert_eq!(format!("{returned:?}"), expected);
        assert_eq!(remaining, 0);
    });
}

#[test]
fn followed_variables_and_generic_owners_use_the_members_exact_retained_authority() {
    local(|index, _, source, retained| {
        let member = function(index, "make");
        let span = member.function().span;
        let variables = member.checker.solver.retained_variables();
        let followed = variables.iter().position(Option::is_some).unwrap();
        let mut work = 713;
        parity(
            member,
            &Ty::Var(followed),
            retained + size_of::<Ty>(),
            &mut work,
        );
        let generic = function(index, "identity");
        let before = index.metadata_bytes();
        let mut work = 713;
        let error = member
            .canonical_type_with_work(
                &generic.function().signature.result,
                span,
                retained,
                &mut |steps| {
                    work += steps;
                    Ok(())
                },
            )
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, source, span);
        assert!(work > 713);
        let ty = Ty::Function(
            vec![
                ("first".into(), Ty::Var(usize::MAX)),
                ("late".repeat(16_384), Ty::String),
            ],
            Box::new(Ty::Bool),
            0,
        );
        let mut visited = 713;
        let error = member
            .canonical_type_with_work(
                &ty,
                span,
                retained + size_of::<Ty>() + ty_backing(&ty),
                &mut |steps| {
                    visited += steps;
                    Ok(())
                },
            )
            .err()
            .unwrap();
        assert_eq!(error.code, "E_METADATA");
        validate(&error, source, span);
        assert!(visited > 713 && visited < 2048);
        assert_eq!(index.metadata_bytes(), before);
    });
}

#[test]
fn malformed_validated_and_core_lookup_refusals_stop_before_the_unadmitted_tail() {
    local(|index, _, source, retained| {
        let member = function(index, "make");
        let span = member.function().span;
        let before = index.metadata_bytes();
        let malformed = [
            Ty::Named("$Validated:positive".into(), vec![]),
            Ty::Named(
                "$Validated:positive".into(),
                vec![Ty::Int, Ty::Named("late".repeat(16_384), vec![])],
            ),
        ];
        for ty in &malformed {
            let mut visited = 713;
            let error = member
                .canonical_type_with_work(
                    ty,
                    span,
                    retained
                        + size_of_val(&malformed)
                        + malformed.iter().map(ty_backing).sum::<usize>(),
                    &mut |steps| {
                        visited += steps;
                        Ok(())
                    },
                )
                .err()
                .unwrap();
            assert_eq!(error.code, "E_METADATA");
            validate(&error, source, span);
            assert!(visited > 713 && visited < 1024);
        }
        let core = Ty::Named("List".into(), vec![Ty::Int]);
        let mut visited = 0;
        let mut largest = 0;
        member
            .canonical_type_with_work(
                &core,
                span,
                retained + size_of::<Ty>() + ty_backing(&core),
                &mut |steps| {
                    visited += steps;
                    largest = largest.max(steps);
                    Ok(())
                },
            )
            .unwrap();
        assert!(largest > 256 && visited > largest);
        let mut remaining = 256;
        let error =
            crate::package::diagnostics::limit("prepared import work", 256, 257, Some(span));
        let expected = format!("{error:?}");
        let refused = member
            .canonical_type_with_work(
                &core,
                span,
                retained + size_of::<Ty>() + ty_backing(&core),
                &mut |steps| {
                    if steps > remaining {
                        Err(error.clone())
                    } else {
                        remaining -= steps;
                        Ok(())
                    }
                },
            )
            .err()
            .unwrap();
        assert_eq!(format!("{refused:?}"), expected);
        assert_eq!(index.metadata_bytes(), before);
    });
}

#[test]
fn finite_depth_node_and_canonical_byte_limits_keep_original_spans_and_consumed_work() {
    local(|index, _, source, retained| {
        let member = function(index, "make");
        let span = member.function().span;
        let mut deep = Ty::Int;
        for _ in 0..MAX_TYPE_DEPTH {
            deep = Ty::Named("List".into(), vec![deep]);
        }
        let parameters = (0..256)
            .map(|i| {
                let mut ty = Ty::Int;
                for _ in 0..66 {
                    ty = Ty::Named("List".into(), vec![ty]);
                }
                (format!("value {i}"), ty)
            })
            .collect();
        let wide = Ty::Function(parameters, Box::new(Ty::Bool), 0);
        let long = Ty::Function(vec![("é😸".repeat(12_000), Ty::Int)], Box::new(Ty::Bool), 0);
        // All three unchanged inputs coexist during each projection attempt.
        let complete = retained
            + 3 * size_of::<Ty>()
            + ty_backing(&deep)
            + ty_backing(&wide)
            + ty_backing(&long);
        for (ty, resource) in [
            (&deep, "expanded type levels"),
            (&wide, "expanded type nodes"),
            (&long, "checked-row canonical type bytes"),
        ] {
            let mut work = 713;
            let error = member
                .canonical_type_with_work(ty, span, complete, &mut |steps| {
                    work += steps;
                    Ok(())
                })
                .err()
                .unwrap();
            validate(&error, source, span);
            limit(&error, resource);
            assert!(work > 713);
        }
    });
}
