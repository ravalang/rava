//! Independent active-case, nominal-layout and control-flow verification.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};

const V: VariantId = VariantId(0);
fn span() -> Span {
    SourceStore::default()
        .add("variant-core.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn layout(name: &str, payloads: &[Option<Type>]) -> VariantType {
    let s = span();
    VariantType {
        name: name.into(),
        span: s,
        cases: payloads
            .iter()
            .enumerate()
            .map(|(i, p)| VariantCase {
                name: format!("Case{i}"),
                payload: *p,
                span: s,
            })
            .collect(),
    }
}
fn graph() -> Function {
    Function {
        name: "main".into(),
        span: span(),
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers: vec![],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}
fn register(f: &mut Function, ty: Type) -> Register {
    let r = Register(f.registers.len());
    f.registers.push(RegisterInfo {
        ty,
        span: f.span,
        name: None,
    });
    r
}
fn parameter(f: &mut Function, label: &str, ty: Type) -> Register {
    let r = register(f, ty);
    f.parameters.push(Parameter {
        label: label.into(),
        register: r,
        ty,
        span: f.span,
    });
    r
}
fn block(f: &mut Function, types: &[Type]) -> (usize, Vec<Register>) {
    let registers: Vec<_> = types.iter().map(|t| register(f, *t)).collect();
    let index = f.blocks.len();
    f.blocks.push(Block {
        parameters: registers.clone(),
        instructions: vec![],
        terminator: Terminator::Return(Register(0)),
    });
    (index, registers)
}
fn emit(f: &mut Function, b: usize, op: Operation, ty: Type) -> Register {
    let r = register(f, ty);
    f.blocks[b].instructions.push(Instruction {
        destination: r,
        operation: op,
        span: f.span,
    });
    r
}
fn integer(f: &mut Function, b: usize, n: u32) -> Register {
    emit(
        f,
        b,
        Operation::Integer {
            radix: 10,
            digits: n.to_string(),
        },
        Type::Int,
    )
}
fn construct(f: &mut Function, b: usize, case: usize, value: Option<Register>) -> Register {
    emit(
        f,
        b,
        Operation::ConstructVariant {
            variant: V,
            case,
            payload: value,
        },
        Type::Variant(V),
    )
}
fn payload(f: &mut Function, b: usize, value: Register, case: usize) -> Register {
    emit(
        f,
        b,
        Operation::VariantPayload {
            value,
            variant: V,
            case,
        },
        Type::Int,
    )
}
fn checked(f: Function, n: usize) -> Result<VerifiedProgram, VerificationError> {
    verify_with_data(
        vec![f],
        vec![],
        vec![layout("Choice", &vec![Some(Type::Int); n])],
    )
}
fn branch_function() -> Function {
    let mut f = graph();
    let value = parameter(&mut f, "value", Type::Variant(V));
    let test = emit(
        &mut f,
        0,
        Operation::IsCase {
            value,
            variant: V,
            case: 0,
        },
        Type::Bool,
    );
    let (yes, _) = block(&mut f, &[]);
    let (no, _) = block(&mut f, &[]);
    f.blocks[0].terminator = Terminator::Branch {
        condition: test,
        yes: BlockId(yes),
        no: BlockId(no),
    };
    let left = payload(&mut f, yes, value, 0);
    let right = payload(&mut f, no, value, 1);
    f.blocks[yes].terminator = Terminator::Return(left);
    f.blocks[no].terminator = Terminator::Return(right);
    f
}

#[test]
fn constructed_case_establishes_its_payload() {
    let mut f = graph();
    let n = integer(&mut f, 0, 42);
    let v = construct(&mut f, 0, 0, Some(n));
    let x = payload(&mut f, 0, v, 0);
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 2).is_ok());
}
#[test]
fn an_unknown_case_requires_refinement() {
    let mut f = graph();
    let v = parameter(&mut f, "value", Type::Variant(V));
    let x = payload(&mut f, 0, v, 0);
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 2).unwrap_err().0.contains("established case"));
}
#[test]
fn a_single_case_type_has_an_available_payload() {
    let mut f = graph();
    let v = parameter(&mut f, "value", Type::Variant(V));
    let x = payload(&mut f, 0, v, 0);
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 1).is_ok());
}
#[test]
fn true_and_false_case_edges_refine_a_two_case_type() {
    assert!(checked(branch_function(), 2).is_ok());
}
#[test]
fn excluding_one_case_of_three_does_not_identify_the_payload() {
    assert!(
        checked(branch_function(), 3)
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn reversed_payload_read_is_rejected_on_the_tested_edge() {
    let mut f = branch_function();
    if let Operation::VariantPayload { ref mut case, .. } = f.blocks[1].instructions[0].operation {
        *case = 1;
    }
    assert!(checked(f, 2).unwrap_err().0.contains("established case"));
}
#[test]
fn unguarded_boolean_branch_does_not_establish_a_case() {
    let mut f = graph();
    let value = parameter(&mut f, "value", Type::Variant(V));
    let condition = parameter(&mut f, "condition", Type::Bool);
    let (yes, _) = block(&mut f, &[]);
    let (no, _) = block(&mut f, &[]);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(yes),
        no: BlockId(no),
    };
    let x = payload(&mut f, yes, value, 0);
    let n = integer(&mut f, no, 0);
    f.blocks[yes].terminator = Terminator::Return(x);
    f.blocks[no].terminator = Terminator::Return(n);
    assert!(checked(f, 2).is_err());
}
#[test]
fn joining_different_cases_requires_a_new_case_test() {
    let mut f = graph();
    let condition = parameter(&mut f, "condition", Type::Bool);
    let (yes, _) = block(&mut f, &[]);
    let (no, _) = block(&mut f, &[]);
    let (join, params) = block(&mut f, &[Type::Variant(V)]);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(yes),
        no: BlockId(no),
    };
    for (b, case) in [(yes, 0), (no, 1)] {
        let n = integer(&mut f, b, 42);
        let v = construct(&mut f, b, case, Some(n));
        f.blocks[b].terminator = Terminator::Jump {
            target: BlockId(join),
            arguments: vec![v],
        };
    }
    let value = payload(&mut f, join, params[0], 0);
    f.blocks[join].terminator = Terminator::Return(value);
    assert!(checked(f, 2).is_err());
}
#[test]
fn joining_the_same_case_preserves_refinement() {
    let mut f = graph();
    let condition = parameter(&mut f, "condition", Type::Bool);
    let (yes, _) = block(&mut f, &[]);
    let (no, _) = block(&mut f, &[]);
    let (join, params) = block(&mut f, &[Type::Variant(V)]);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(yes),
        no: BlockId(no),
    };
    for b in [yes, no] {
        let n = integer(&mut f, b, 42);
        let v = construct(&mut f, b, 0, Some(n));
        f.blocks[b].terminator = Terminator::Jump {
            target: BlockId(join),
            arguments: vec![v],
        };
    }
    let value = payload(&mut f, join, params[0], 0);
    f.blocks[join].terminator = Terminator::Return(value);
    assert!(checked(f, 2).is_ok());
}
fn alternating_loop(eager: bool) -> Function {
    let mut f = graph();
    let n = integer(&mut f, 0, 42);
    let first = construct(&mut f, 0, 0, Some(n));
    let (header, p) = block(&mut f, &[Type::Variant(V)]);
    let (body, _) = block(&mut f, &[]);
    let (exit, _) = block(&mut f, &[]);
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![first],
    };
    if eager {
        payload(&mut f, header, p[0], 0);
    }
    let condition = emit(
        &mut f,
        header,
        Operation::IsCase {
            value: p[0],
            variant: V,
            case: 0,
        },
        Type::Bool,
    );
    f.blocks[header].terminator = Terminator::Branch {
        condition,
        yes: BlockId(body),
        no: BlockId(exit),
    };
    let carried = payload(&mut f, body, p[0], 0);
    let next = construct(&mut f, body, 1, Some(carried));
    f.blocks[body].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![next],
    };
    let result = payload(&mut f, exit, p[0], 1);
    f.blocks[exit].terminator = Terminator::Return(result);
    f
}
#[test]
fn loop_backedge_preserves_only_valid_case_facts() {
    assert!(checked(alternating_loop(false), 2).is_ok());
}
#[test]
fn initial_loop_case_does_not_escape_its_iteration() {
    assert!(
        checked(alternating_loop(true), 2)
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn block_arguments_are_transferred_simultaneously() {
    let mut f = graph();
    let n = integer(&mut f, 0, 42);
    let a = construct(&mut f, 0, 0, Some(n));
    let b = construct(&mut f, 0, 1, Some(n));
    let (join, p) = block(&mut f, &[Type::Variant(V), Type::Variant(V)]);
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(join),
        arguments: vec![b, a],
    };
    let x = payload(&mut f, join, p[0], 1);
    let y = payload(&mut f, join, p[1], 0);
    let sum = emit(&mut f, join, Operation::Add(x, y), Type::Int);
    f.blocks[join].terminator = Terminator::Return(sum);
    assert!(checked(f, 2).is_ok());
}
#[test]
fn the_last_case_in_a_128_case_layout_is_checked_without_overflow() {
    let mut f = graph();
    let v = parameter(&mut f, "value", Type::Variant(V));
    let condition = emit(
        &mut f,
        0,
        Operation::IsCase {
            value: v,
            variant: V,
            case: 127,
        },
        Type::Bool,
    );
    let (yes, _) = block(&mut f, &[]);
    let (no, _) = block(&mut f, &[]);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(yes),
        no: BlockId(no),
    };
    let x = payload(&mut f, yes, v, 127);
    let zero = integer(&mut f, no, 0);
    f.blocks[yes].terminator = Terminator::Return(x);
    f.blocks[no].terminator = Terminator::Return(zero);
    assert!(checked(f, 128).is_ok());
}
#[test]
fn constructed_case_and_payload_access_pairs_are_checked() {
    for constructed in 0..16 {
        for accessed in 0..16 {
            let mut f = graph();
            let n = integer(&mut f, 0, 42);
            let v = construct(&mut f, 0, constructed, Some(n));
            let x = payload(&mut f, 0, v, accessed);
            f.blocks[0].terminator = Terminator::Return(x);
            let result = std::panic::catch_unwind(|| checked(f, 16));
            assert!(result.is_ok());
            assert_eq!(
                result.unwrap().is_ok(),
                constructed == accessed,
                "{constructed} -> {accessed}"
            );
        }
    }
}
#[test]
fn invalid_case_and_nominal_ids_are_rejected_before_bit_operations() {
    for id in [0, 1, 1024, usize::MAX] {
        for case in [0, 1, 128, usize::MAX] {
            let mut f = graph();
            let n = integer(&mut f, 0, 42);
            let v = emit(
                &mut f,
                0,
                Operation::ConstructVariant {
                    variant: VariantId(id),
                    case,
                    payload: Some(n),
                },
                Type::Variant(VariantId(id)),
            );
            let x = emit(
                &mut f,
                0,
                Operation::VariantPayload {
                    value: v,
                    variant: VariantId(id),
                    case,
                },
                Type::Int,
            );
            f.blocks[0].terminator = Terminator::Return(x);
            let result = std::panic::catch_unwind(|| checked(f, 1));
            assert!(result.is_ok());
            assert_eq!(result.unwrap().is_ok(), id == 0 && case == 0);
        }
    }
}
#[test]
fn nullary_and_unit_payloads_have_distinct_arity() {
    let layouts = vec![layout("Signal", &[None, Some(Type::Unit)])];
    for (case, provided, expected) in [
        (0, false, true),
        (0, true, false),
        (1, false, false),
        (1, true, true),
    ] {
        let mut f = graph();
        let unit = emit(&mut f, 0, Operation::Unit, Type::Unit);
        let v = construct(&mut f, 0, case, provided.then_some(unit));
        f.result_type = Type::Variant(V);
        f.blocks[0].terminator = Terminator::Return(v);
        assert_eq!(
            verify_with_data(vec![f], vec![], layouts.clone()).is_ok(),
            expected
        );
    }
}
#[test]
fn payload_type_and_read_type_match_the_declared_case() {
    let mut f = graph();
    let n = emit(&mut f, 0, Operation::Bool(true), Type::Bool);
    let v = construct(&mut f, 0, 0, Some(n));
    f.result_type = Type::Variant(V);
    f.blocks[0].terminator = Terminator::Return(v);
    assert!(checked(f, 1).is_err());
    let mut f = graph();
    let n = integer(&mut f, 0, 42);
    let v = construct(&mut f, 0, 0, Some(n));
    let x = emit(
        &mut f,
        0,
        Operation::VariantPayload {
            value: v,
            variant: V,
            case: 0,
        },
        Type::Bool,
    );
    f.result_type = Type::Bool;
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 1).is_err());
}
#[test]
fn layout_names_cases_and_references_are_validated() {
    for name in ["", "lower", "Bad..Name", "Int", "Outcome", "Choice\0"] {
        assert!(
            verify_with_data(vec![], vec![], vec![layout(name, &[None])]).is_err(),
            "{name:?}"
        );
    }
    for payload in [Type::Variant(VariantId(1)), Type::Record(RecordId(0))] {
        assert!(
            verify_with_data(vec![], vec![], vec![layout("Choice", &[Some(payload)])]).is_err()
        );
    }
    let mut duplicate = layout("Choice", &[None, None]);
    duplicate.cases[1].name = duplicate.cases[0].name.clone();
    assert!(verify_with_data(vec![], vec![], vec![duplicate]).is_err());
    assert!(verify_with_data(vec![], vec![], vec![layout("Empty", &[])]).is_err());
    assert!(verify_with_data(vec![], vec![], vec![layout("TooMany", &vec![None; 129])]).is_err());
}
#[test]
fn recursive_record_variant_tables_share_one_namespace() {
    let s = span();
    let records = vec![RecordType {
        name: "Link".into(),
        span: s,
        fields: vec![RecordField {
            name: "tail".into(),
            ty: Type::Variant(V),
            span: s,
        }],
    }];
    let variants = vec![layout("Chain", &[None, Some(Type::Record(RecordId(0)))])];
    assert!(verify_with_data(vec![], records.clone(), variants).is_ok());
    assert!(verify_with_data(vec![], records, vec![layout("Link", &[None])]).is_err());
}
#[test]
fn scoped_variant_return_keeps_the_case_fact() {
    let mut f = graph();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let n = integer(&mut f, 0, 42);
    let v = construct(&mut f, 0, 0, Some(n));
    let kept = emit(&mut f, 0, Operation::EndScope(v), Type::Variant(V));
    let x = payload(&mut f, 0, kept, 0);
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 2).is_ok());
}
#[test]
fn reclaimed_variant_handles_are_rejected_even_after_case_refinement() {
    let mut f = graph();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let n = integer(&mut f, 0, 42);
    let v = construct(&mut f, 0, 0, Some(n));
    let unit = emit(&mut f, 0, Operation::Unit, Type::Unit);
    emit(&mut f, 0, Operation::EndScope(unit), Type::Unit);
    let x = payload(&mut f, 0, v, 0);
    f.blocks[0].terminator = Terminator::Return(x);
    assert!(checked(f, 2).unwrap_err().0.contains("reclaimed"));
}
