//! Independent typed-core tests for nominal cases and payload access.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore, Span};
fn span() -> Span {
    SourceStore::default()
        .add("variant-core", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
fn layouts(count: usize) -> Vec<VariantType> {
    let s = span();
    vec![VariantType {
        name: "Choice".into(),
        span: s,
        cases: (0..count)
            .map(|i| VariantCase {
                name: format!("Case{i}"),
                payload: Some(Type::Int),
                span: s,
            })
            .collect(),
    }]
}
fn function(blocks: usize) -> Function {
    let s = span();
    Function {
        name: "main".into(),
        span: s,
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers: vec![],
        blocks: (0..blocks)
            .map(|_| Block {
                parameters: vec![],
                instructions: vec![],
                terminator: Terminator::Return(Register(0)),
            })
            .collect(),
    }
}
fn reg(f: &mut Function, ty: Type) -> Register {
    let r = Register(f.registers.len());
    f.registers.push(RegisterInfo {
        ty,
        span: f.span,
        name: None,
    });
    r
}
fn emit(f: &mut Function, b: usize, ty: Type, op: Operation) -> Register {
    let r = reg(f, ty);
    f.blocks[b].instructions.push(Instruction {
        destination: r,
        operation: op,
        span: f.span,
    });
    r
}
fn parameter(f: &mut Function, ty: Type) -> Register {
    let r = reg(f, ty);
    f.parameters.push(Parameter {
        label: format!("arg{}", r.0),
        register: r,
        ty,
        span: f.span,
    });
    r
}
fn integer(f: &mut Function, b: usize) -> Register {
    emit(
        f,
        b,
        Type::Int,
        Operation::Integer {
            radix: 10,
            digits: "42".into(),
        },
    )
}
const ID: VariantId = VariantId(0);
const TY: Type = Type::Variant(ID);
fn guarded() -> Function {
    let mut f = function(3);
    let value = parameter(&mut f, TY);
    let test = emit(
        &mut f,
        0,
        Type::Bool,
        Operation::IsCase {
            value,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[0].terminator = Terminator::Branch {
        condition: test,
        yes: BlockId(1),
        no: BlockId(2),
    };
    for (block, case) in [(1, 0), (2, 1)] {
        let payload = emit(
            &mut f,
            block,
            Type::Int,
            Operation::VariantPayload {
                value,
                variant: ID,
                case,
            },
        );
        f.blocks[block].terminator = Terminator::Return(payload);
    }
    f
}
#[test]
fn known_constructor_establishes_its_case() {
    let mut f = function(1);
    let value = integer(&mut f, 0);
    let variant = emit(
        &mut f,
        0,
        TY,
        Operation::ConstructVariant {
            variant: ID,
            case: 0,
            payload: Some(value),
        },
    );
    let payload = emit(
        &mut f,
        0,
        Type::Int,
        Operation::VariantPayload {
            value: variant,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[0].terminator = Terminator::Return(payload);
    assert!(verify_with_data(vec![f.clone()], vec![], layouts(2)).is_ok());
    f.blocks[0].instructions[2].operation = Operation::VariantPayload {
        value: variant,
        variant: ID,
        case: 1,
    };
    assert!(
        verify_with_data(vec![f], vec![], layouts(2))
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn unguarded_parameter_payload_is_rejected() {
    let mut f = function(1);
    let value = parameter(&mut f, TY);
    let payload = emit(
        &mut f,
        0,
        Type::Int,
        Operation::VariantPayload {
            value,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[0].terminator = Terminator::Return(payload);
    assert!(
        verify_with_data(vec![f], vec![], layouts(2))
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn true_and_false_edges_narrow_a_two_case_variant() {
    verify_with_data(vec![guarded()], vec![], layouts(2)).unwrap();
}
#[test]
fn false_edge_retains_all_other_cases() {
    assert!(
        verify_with_data(vec![guarded()], vec![], layouts(3))
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn wrong_true_branch_payload_is_rejected() {
    let mut f = guarded();
    f.blocks[1].instructions[0].operation = Operation::VariantPayload {
        value: Register(0),
        variant: ID,
        case: 1,
    };
    assert!(verify_with_data(vec![f], vec![], layouts(2)).is_err());
}
#[test]
fn joins_merge_case_possibilities() {
    let mut f = function(4);
    let condition = parameter(&mut f, Type::Bool);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(1),
        no: BlockId(2),
    };
    let input = reg(&mut f, TY);
    f.blocks[3].parameters.push(input);
    for (block, case) in [(1, 0), (2, 1)] {
        let value = integer(&mut f, block);
        let node = emit(
            &mut f,
            block,
            TY,
            Operation::ConstructVariant {
                variant: ID,
                case,
                payload: Some(value),
            },
        );
        f.blocks[block].terminator = Terminator::Jump {
            target: BlockId(3),
            arguments: vec![node],
        };
    }
    let payload = emit(
        &mut f,
        3,
        Type::Int,
        Operation::VariantPayload {
            value: input,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[3].terminator = Terminator::Return(payload);
    assert!(
        verify_with_data(vec![f], vec![], layouts(2))
            .unwrap_err()
            .0
            .contains("established case")
    );
}
#[test]
fn loop_backedges_expand_state_case_facts() {
    let mut f = function(4);
    let n = integer(&mut f, 0);
    let initial = emit(
        &mut f,
        0,
        TY,
        Operation::ConstructVariant {
            variant: ID,
            case: 0,
            payload: Some(n),
        },
    );
    let state = reg(&mut f, TY);
    f.blocks[1].parameters.push(state);
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(1),
        arguments: vec![initial],
    };
    let done = emit(
        &mut f,
        1,
        Type::Bool,
        Operation::IsCase {
            value: state,
            variant: ID,
            case: 1,
        },
    );
    f.blocks[1].terminator = Terminator::Branch {
        condition: done,
        yes: BlockId(2),
        no: BlockId(3),
    };
    let result = emit(
        &mut f,
        2,
        Type::Int,
        Operation::VariantPayload {
            value: state,
            variant: ID,
            case: 1,
        },
    );
    f.blocks[2].terminator = Terminator::Return(result);
    let value = emit(
        &mut f,
        3,
        Type::Int,
        Operation::VariantPayload {
            value: state,
            variant: ID,
            case: 0,
        },
    );
    let next = emit(
        &mut f,
        3,
        TY,
        Operation::ConstructVariant {
            variant: ID,
            case: 1,
            payload: Some(value),
        },
    );
    f.blocks[3].terminator = Terminator::Jump {
        target: BlockId(1),
        arguments: vec![next],
    };
    verify_with_data(vec![f], vec![], layouts(3)).unwrap();
}
#[test]
fn unknown_case_indices_are_rejected_before_flow_analysis() {
    for case in [2, 127, 128, usize::MAX] {
        let mut f = guarded();
        f.blocks[0].instructions[0].operation = Operation::IsCase {
            value: Register(0),
            variant: ID,
            case,
        };
        assert!(verify_with_data(vec![f], vec![], layouts(2)).is_err());
    }
}
#[test]
fn constructor_payload_arity_and_type_are_checked() {
    for payload in [None, Some(Register(0))] {
        let mut f = function(1);
        let flag = emit(&mut f, 0, Type::Bool, Operation::Bool(true));
        assert_eq!(flag, Register(0));
        let value = emit(
            &mut f,
            0,
            TY,
            Operation::ConstructVariant {
                variant: ID,
                case: 0,
                payload,
            },
        );
        f.result_type = TY;
        f.blocks[0].terminator = Terminator::Return(value);
        assert!(verify_with_data(vec![f], vec![], layouts(2)).is_err());
    }
}
#[test]
fn unknown_nominal_ids_and_cross_table_collisions_are_rejected() {
    let mut f = guarded();
    f.parameters[0].ty = Type::Variant(VariantId(usize::MAX));
    f.registers[0].ty = f.parameters[0].ty;
    assert!(verify_with_data(vec![f], vec![], layouts(2)).is_err());
    let s = span();
    let records = vec![RecordType {
        name: "Choice".into(),
        span: s,
        fields: vec![RecordField {
            name: "value".into(),
            ty: Type::Int,
            span: s,
        }],
    }];
    assert!(verify_with_data(vec![], records, layouts(2)).is_err());
}
#[test]
fn recursive_record_variant_layouts_are_valid() {
    let s = span();
    let records = vec![RecordType {
        name: "Branch".into(),
        span: s,
        fields: vec![RecordField {
            name: "child".into(),
            ty: TY,
            span: s,
        }],
    }];
    let mut variants = layouts(2);
    variants[0].cases[0].payload = Some(Type::Record(RecordId(0)));
    variants[0].cases[1].payload = None;
    verify_with_data(vec![], records, variants).unwrap();
}
#[test]
fn variant_names_cases_and_dimensions_are_checked() {
    for name in ["", "lower", "Int", "Bad..Name"] {
        let mut v = layouts(1);
        v[0].name = name.into();
        assert!(verify_with_data(vec![], vec![], v).is_err());
    }
    for count in [0, 129] {
        assert!(verify_with_data(vec![], vec![], layouts(count)).is_err());
    }
    let mut v = layouts(2);
    v[0].cases[1].name = v[0].cases[0].name.clone();
    assert!(verify_with_data(vec![], vec![], v).is_err());
    let mut v = layouts(1);
    v[0].cases[0].payload = Some(Type::Variant(VariantId(1)));
    assert!(verify_with_data(vec![], vec![], v).is_err());
}
#[test]
fn single_case_payload_needs_no_runtime_dispatch() {
    let mut f = function(1);
    let value = parameter(&mut f, TY);
    let result = emit(
        &mut f,
        0,
        Type::Int,
        Operation::VariantPayload {
            value,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[0].terminator = Terminator::Return(result);
    verify_with_data(vec![f], vec![], layouts(1)).unwrap();
}
#[test]
fn malformed_payload_indices_never_panic() {
    for id in 0..8 {
        for case in 0..16 {
            let mut f = guarded();
            f.blocks[1].instructions[0].operation = Operation::VariantPayload {
                value: Register(0),
                variant: VariantId(id),
                case,
            };
            let result = std::panic::catch_unwind(|| verify_with_data(vec![f], vec![], layouts(2)));
            assert!(result.is_ok());
            assert_eq!(result.unwrap().is_ok(), id == 0 && case == 0);
        }
    }
}

#[test]
fn a_case_test_with_one_shared_successor_keeps_both_possibilities() {
    let mut f = function(2);
    let value = parameter(&mut f, TY);
    let condition = emit(
        &mut f,
        0,
        Type::Bool,
        Operation::IsCase {
            value,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(1),
        no: BlockId(1),
    };
    let payload = emit(
        &mut f,
        1,
        Type::Int,
        Operation::VariantPayload {
            value,
            variant: ID,
            case: 0,
        },
    );
    f.blocks[1].terminator = Terminator::Return(payload);
    assert!(
        verify_with_data(vec![f], vec![], layouts(2))
            .unwrap_err()
            .0
            .contains("established case")
    );
}

#[test]
fn the_last_bit_of_a_128_case_variant_is_tracked() {
    let mut f = function(3);
    let value = parameter(&mut f, TY);
    let condition = emit(
        &mut f,
        0,
        Type::Bool,
        Operation::IsCase {
            value,
            variant: ID,
            case: 127,
        },
    );
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(1),
        no: BlockId(2),
    };
    let payload = emit(
        &mut f,
        1,
        Type::Int,
        Operation::VariantPayload {
            value,
            variant: ID,
            case: 127,
        },
    );
    f.blocks[1].terminator = Terminator::Return(payload);
    let fallback = integer(&mut f, 2);
    f.blocks[2].terminator = Terminator::Return(fallback);
    verify_with_data(vec![f], vec![], layouts(128)).unwrap();
}
