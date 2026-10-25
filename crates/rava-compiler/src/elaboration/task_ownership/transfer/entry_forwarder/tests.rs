use super::super::tests::{checked, input, local_roots, transfer};
use super::*;
use crate::standard_intrinsics::DeclarationOrigin;
use rava_core::source_ownership::SnapshotRef;

const PROGRAM: &str = "def entry(first x of Int, second y of Int, using workers of TaskAuthority) ret Int requires [Task] =\n  return x + y\ndef main(first a of Int, second b of Int, using workers of TaskAuthority) ret Int requires [Task] =\n  return call entry(first:a,second:b,using:workers)\n";

fn attest(checker: &mut Checker<'_>) {
    let original = checker.functions[0].as_ref().unwrap();
    let span = original.span;
    let declaration = SymbolKey {
        module: ModuleIdentity::Project {
            domain: "Entry".into(),
        },
        kind: SymbolKind::Function,
        name: vec!["entry".into()],
    };
    let origin = source_origins::CheckedOrigin {
        declaration: declaration.clone(),
        source: SnapshotRef {
            file: span.file(),
            revision: span.revision(),
            content_digest: "checked-fixture".into(),
        },
        declaration_span: span,
        derivation: SourceDerivation::Body,
        rigids: Vec::new(),
    };
    checker.functions[0].as_mut().unwrap().source_origin = Some(origin.clone());
    let wrapper = checker.functions[1].as_mut().unwrap();
    wrapper.source_origin = Some(source_origins::CheckedOrigin {
        derivation: SourceDerivation::SourceLowering { ordinal: 0 },
        ..origin
    });
    checker.standard_intrinsics.entry_origins.insert(
        wrapper.name.clone(),
        DeclarationOrigin {
            key: declaration,
            public: false,
        },
    );
}

fn eligible(checker: &Checker<'_>) -> bool {
    let roots = local_roots(checker);
    let at = roots[1].body().span;
    transfer(&roots, at)
        .generated_entry_forwarder(1, at)
        .unwrap()
}

#[test]
fn exact_capability_forwarder_omits_only_the_generated_seed() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    assert!(!eligible(&checker), "authored calls remain ordinary");
    attest(&mut checker);
    assert!(eligible(&checker));
    let roots = local_roots(&checker);
    let at = roots[1].body().span;
    let mut pass = transfer(&roots, at);
    pass.seed(at).unwrap();
    assert!(
        pass.worklist
            .view(pass.worklist.discovery_key(0).unwrap())
            .unwrap()
            .function()
            == roots[0]
    );
    assert!(pass.worklist.discovery_key(1).is_none());
    pass.settle(at).unwrap();
    assert!(pass.replay);
}

#[test]
fn network_roots_keep_user_dependencies_unknown_origins_and_task_effects() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    attest(&mut checker);
    let body = checker.functions[0].as_mut().unwrap();
    body.signature.effects = 4;
    assert!(!transfer_root(body, false));
    assert!(transfer_root(body, true));
    body.source_origin.as_mut().unwrap().declaration.module = ModuleIdentity::Standard {
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        domain: "Rava.HttpClient".into(),
    };
    assert!(!transfer_root(body, true));
    body.signature.effects |= 128;
    assert!(transfer_root(body, false));
    assert!(transfer_root(body, true));
    body.signature.effects = 4;
    body.source_origin.as_mut().unwrap().declaration.module = ModuleIdentity::Standard {
        bundle_digest: "different-bundle".into(),
        domain: "Rava.HttpClient".into(),
    };
    assert!(transfer_root(body, true));
    body.source_origin = None;
    assert!(transfer_root(body, true));
}

#[test]
fn every_attestation_signature_and_argument_mismatch_keeps_ordinary_seeding() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    for case in 0..37 {
        let mut checker = checked(&module);
        attest(&mut checker);
        match case {
            0 => checker.standard_intrinsics.entry_origins.clear(),
            1 => checker
                .standard_intrinsics
                .entry_origins
                .get_mut("main")
                .unwrap()
                .key
                .name[0]
                .push('x'),
            2 => checker.functions[1].as_mut().unwrap().source_origin = None,
            3 => {
                checker.functions[1]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .derivation = SourceDerivation::Body
            }
            4 => {
                checker.functions[1]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .derivation = SourceDerivation::SourceLowering { ordinal: 1 }
            }
            5 => {
                checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .derivation = SourceDerivation::SourceLowering { ordinal: 0 }
            }
            6 => {
                checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .declaration
                    .module = ModuleIdentity::Local {
                    instance: "foreign".into(),
                    domain: "Entry".into(),
                }
            }
            7 => checker.functions[0]
                .as_mut()
                .unwrap()
                .source_origin
                .as_mut()
                .unwrap()
                .source
                .content_digest
                .push('x'),
            8 => checker.functions[0].as_mut().unwrap().signature.effects = 0,
            9 => checker.functions[1].as_mut().unwrap().signature.effects |= 64,
            10 | 11 => {
                let f = checker.functions[case - 10].as_mut().unwrap();
                f.captures.push(f.parameters[0].binding.clone());
            }
            12 | 13 => checker.functions[case - 12]
                .as_mut()
                .unwrap()
                .signature
                .rigids
                .push(9),
            14 | 15 => checker.functions[case - 14]
                .as_mut()
                .unwrap()
                .signature
                .generic_names
                .push("T".into()),
            16 => {
                let f = checker.functions[1].as_mut().unwrap();
                f.body.push(f.body[0].clone());
            }
            17 => checker.functions[1].as_mut().unwrap().parameters.swap(0, 1),
            18 => checker.functions[0].as_mut().unwrap().parameters[0]
                .label
                .push('x'),
            19 => {
                checker.functions[0].as_mut().unwrap().parameters[0]
                    .binding
                    .ty = Ty::Bool
            }
            20 => checker.functions[1].as_mut().unwrap().signature.parameters[0].1 = Ty::Bool,
            21 => checker.functions[1].as_mut().unwrap().lambda = true,
            22 => checker.functions[0].as_mut().unwrap().source_origin = None,
            23 => checker.functions[0]
                .as_mut()
                .unwrap()
                .source_origin
                .as_mut()
                .unwrap()
                .rigids
                .push(9),
            28 | 29 => checker.functions[case - 28]
                .as_mut()
                .unwrap()
                .signature
                .constraints
                .push((Ty::Int, Requirement::Equality)),
            30 => checker.functions[1]
                .as_mut()
                .unwrap()
                .source_origin
                .as_mut()
                .unwrap()
                .rigids
                .push(9),
            31 => checker.functions[0].as_mut().unwrap().lambda = true,
            32 => {
                checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .declaration_span = checker.functions[1].as_ref().unwrap().span
            }
            33 => {
                let original = checker.functions[0]
                    .as_ref()
                    .unwrap()
                    .source_origin
                    .as_ref()
                    .unwrap()
                    .declaration_span;
                let mut store = rava_source::SourceStore::default();
                let _first = store
                    .add("first", b"a", rava_source::SourceLimit::default())
                    .unwrap();
                let second = store
                    .add("second", b"b", rava_source::SourceLimit::default())
                    .unwrap();
                checker.functions[0]
                    .as_mut()
                    .unwrap()
                    .source_origin
                    .as_mut()
                    .unwrap()
                    .source
                    .file = second.span(0..1).unwrap().file();
                assert_ne!(
                    checker.functions[0]
                        .as_ref()
                        .unwrap()
                        .source_origin
                        .as_ref()
                        .unwrap()
                        .source
                        .file,
                    original.file()
                );
            }
            24..=27 | 34..=36 => {
                let Statement::Return(expression) =
                    &mut checker.functions[1].as_mut().unwrap().body[0]
                else {
                    panic!()
                };
                let Kind::Call { target, arguments } = &mut expression.kind else {
                    panic!()
                };
                match case {
                    24 => arguments.swap(0, 1),
                    34 => arguments[2].0.push('x'),
                    35 => arguments[2].1.ty = Ty::Bool,
                    36 => {
                        let Kind::Binding(binding) = &mut arguments[2].1.kind else {
                            panic!()
                        };
                        binding.ty = Ty::Bool;
                    }
                    25 => arguments[2].1.kind = Kind::Literal(ast::ExprKind::Unit),
                    26 => {
                        let Kind::Binding(binding) = &mut arguments[2].1.kind else {
                            panic!()
                        };
                        binding.id += 100;
                    }
                    27 => {
                        let Target::Named(_, actuals) = target else {
                            panic!()
                        };
                        actuals.push(Ty::Int);
                    }
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
        assert!(!eligible(&checker), "case {case}");
    }
}

#[test]
fn target_must_be_an_earlier_root_in_the_exact_row() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    attest(&mut checker);
    let mut foreign = checked(&module);
    attest(&mut foreign);
    let local = local_roots(&checker);
    let other = local_roots(&foreign);
    let at = local[1].body().span;
    for roots in [
        vec![local[1], local[0]],
        vec![other[0], local[1]],
        vec![local[1]],
    ] {
        let index = usize::from(roots.len() == 2 && roots[0] == other[0]);
        assert!(
            !transfer(&roots, at)
                .generated_entry_forwarder(index, at)
                .unwrap()
        );
    }
}

#[test]
fn exact_and_short_shared_work_preserve_original_span_and_do_not_omit_on_failure() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    attest(&mut checker);
    let roots = local_roots(&checker);
    let at = roots[1].body().span;
    let mut measured = transfer(&roots, at);
    let before = measured.worklist.work();
    assert!(measured.generated_entry_forwarder(1, at).unwrap());
    let cost = measured.worklist.work() - before;
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        *pass.worklist.storage_session().work = MAX_WORK - cost + usize::from(short);
        let result = pass.generated_entry_forwarder(1, at);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
        } else {
            assert!(result.unwrap());
            assert_eq!(pass.worklist.work(), MAX_WORK);
        }
        assert!(pass.worklist.discovery_key(0).is_none());
    }
}

#[test]
fn borrowed_type_comparison_is_exact_bounded_and_does_not_unfold_variables() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let checker = checked(&module);
    let roots = local_roots(&checker);
    let at = roots[1].body().span;
    let nested = Ty::Function(
        vec![("using".into(), Ty::named("List", vec![Ty::Var(7)]))],
        Box::new(Ty::Bool),
        128,
    );
    for (other, expected) in [
        (nested.clone(), true),
        (
            Ty::Function(
                vec![("using".into(), Ty::named("List", vec![Ty::Var(8)]))],
                Box::new(Ty::Bool),
                128,
            ),
            false,
        ),
        (
            Ty::Function(
                vec![("with".into(), Ty::named("List", vec![Ty::Var(7)]))],
                Box::new(Ty::Bool),
                128,
            ),
            false,
        ),
        (
            Ty::Function(
                vec![("using".into(), Ty::named("List", vec![Ty::Var(7)]))],
                Box::new(Ty::Int),
                128,
            ),
            false,
        ),
        (
            Ty::Function(
                vec![("using".into(), Ty::named("List", vec![Ty::Var(7)]))],
                Box::new(Ty::Bool),
                64,
            ),
            false,
        ),
    ] {
        assert_eq!(
            transfer(&roots, at)
                .forwarding_type(&nested, &other, 0, &mut 0, at)
                .unwrap(),
            expected
        );
    }
    for (depth, nodes, expected) in [
        (MAX_TYPE_DEPTH - 1, MAX_MATERIALIZED_TYPE_NODES - 1, true),
        (MAX_TYPE_DEPTH, 0, false),
        (0, MAX_MATERIALIZED_TYPE_NODES, false),
    ] {
        assert_eq!(
            transfer(&roots, at)
                .forwarding_type(&Ty::Int, &Ty::Int, depth, &mut { nodes }, at)
                .unwrap(),
            expected
        );
    }
}

#[test]
fn qualification_workspace_obeys_exact_and_short_metadata_limits() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    attest(&mut checker);
    let roots = local_roots(&checker);
    let at = roots[1].body().span;
    let mut measured = transfer(&roots, at);
    measured.generated_entry_forwarder(1, at).unwrap();
    let peak = measured.worklist.peak_metadata_bytes();
    for short in [false, true] {
        let mut pass = transfer(&roots, at);
        // Model already-live caller metadata; admission occurs at the next charge.
        pass.dynamic += MAXIMUM - peak + usize::from(short);
        let result = pass.generated_entry_forwarder(1, at);
        if short {
            let error = result.unwrap_err();
            assert_eq!(error.code, "E_LIMIT");
            assert!(error.labels.iter().all(|label| label.span == at));
        } else {
            assert!(result.unwrap());
            assert_eq!(pass.worklist.peak_metadata_bytes(), MAXIMUM);
        }
    }
}

#[test]
fn generated_entry_retains_safe_and_unsafe_boundary_results_and_spans() {
    for unsafe_capture in [false, true] {
        let value = if unsafe_capture {
            "call read cell(from:payload)"
        } else {
            "7"
        };
        let text = format!(
            "alias JobResult to Outcome of Int because String\nalias Job to Function () ret (JobResult) requires [State]\ndef entry(using workers of TaskAuthority, state state of State) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  let payload be call new cell(value:42,using:state)\n  let job be function() ret JobResult requires [State] =\n    return perfect with {value}\n  return when call run tasks(in:[job],maximum:1,using:workers)\n    is perfect with values then\n      yield true\n    is imperfect with issue then\n      yield false\ndef main(using workers of TaskAuthority, state state of State) ret Bool requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task] =\n  return call entry(using:workers,state:state)\n"
        );
        let source = input(&text);
        let module = ast::parse(&source).unwrap();
        let mut checker = checked(&module);
        let ordinary = {
            let roots = local_roots(&checker);
            check(&roots, None, 4096, roots[1].body().span)
                .map(|_| ())
                .map_err(|e| (e.code, e.labels.iter().map(|l| l.span).collect::<Vec<_>>()))
        };
        attest(&mut checker);
        assert!(eligible(&checker));
        let roots = local_roots(&checker);
        let optimized = check(&roots, None, 4096, roots[1].body().span)
            .map(|_| ())
            .map_err(|e| (e.code, e.labels.iter().map(|l| l.span).collect::<Vec<_>>()));
        assert_eq!(ordinary.is_err(), unsafe_capture);
        assert_eq!(optimized, ordinary);
    }
}

#[test]
fn changed_source_revision_and_imported_header_slot_are_ineligible() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    attest(&mut checker);
    let revised = source
        .revised(PROGRAM.as_bytes(), rava_source::SourceLimit::default())
        .unwrap();
    checker.functions[0]
        .as_mut()
        .unwrap()
        .source_origin
        .as_mut()
        .unwrap()
        .source
        .revision = revised.revision();
    assert!(!eligible(&checker));
    // Imported callables occupy a Named ordinal without a local checked body.
    checker.functions[0] = None;
    let roots = local_roots(&checker);
    let at = roots[0].body().span;
    assert!(
        !transfer(&roots, at)
            .generated_entry_forwarder(0, at)
            .unwrap()
    );
}

#[test]
fn actual_deep_and_wide_types_fall_back_without_a_shared_budget_error() {
    let source = input(PROGRAM);
    let module = ast::parse(&source).unwrap();
    let mut deep = Ty::Int;
    for _ in 0..MAX_TYPE_DEPTH {
        deep = Ty::named("List", vec![deep]);
    }
    let wide = Ty::named(
        "BoundedComparisonFixture",
        vec![Ty::Int; MAX_MATERIALIZED_TYPE_NODES],
    );
    for ty in [deep, wide] {
        let mut checker = checked(&module);
        attest(&mut checker);
        for f in checker.functions.iter_mut().take(2).flatten() {
            f.parameters[0].binding.ty = ty.clone();
            f.signature.parameters[0].1 = ty.clone();
        }
        let Statement::Return(expression) = &mut checker.functions[1].as_mut().unwrap().body[0]
        else {
            panic!()
        };
        let Kind::Call { arguments, .. } = &mut expression.kind else {
            panic!()
        };
        arguments[0].1.ty = ty.clone();
        let Kind::Binding(binding) = &mut arguments[0].1.kind else {
            panic!()
        };
        binding.ty = ty;
        assert!(
            !eligible(&checker),
            "profile exhaustion must be conservative ineligibility"
        );
    }
}

#[test]
fn network_only_roots_need_a_serving_boundary_in_the_checked_graph() {
    let source = input("def main() ret Int requires [Network] =\n  return 42\n");
    let module = ast::parse(&source).unwrap();
    let mut checker = checked(&module);
    {
        let roots = local_roots(&checker);
        let at = roots[0].body().span;
        let mut pass = transfer(&roots, at);
        pass.seed(at).unwrap();
        assert!(pass.worklist.discovery_key(0).is_none());
    }
    let at = checker.functions[0].as_ref().unwrap().span;
    checker.standard_intrinsics.entries.push((
        at,
        crate::standard_intrinsics::StandardIntrinsic {
            operation: rava_core::CollectionOp::HttpServe,
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            source_digest: "checked-fixture".into(),
            domain: "Rava.HttpServer".into(),
        },
    ));
    let roots = local_roots(&checker);
    let mut pass = transfer(&roots, at);
    pass.seed(at).unwrap();
    assert!(pass.worklist.discovery_key(0).is_some());
}
