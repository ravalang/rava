//! Independent boundary cases for the verified core consumed by native codegen.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore};

fn simple() -> Function {
    let snapshot = SourceStore::default()
        .add("verification.rava", b"", SourceLimit::default())
        .unwrap();
    let span = snapshot.span(0..0).unwrap();
    Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers: vec![RegisterInfo {
            ty: Type::Int,
            span,
            name: None,
        }],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "42".into(),
                },
                span,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}

fn rejected(function: Function, fragment: &str) {
    let error = verify(vec![function]).unwrap_err();
    assert!(
        error.0.contains(fragment),
        "expected {fragment:?}, received {error}"
    );
}

fn branch() -> Function {
    let mut f = simple();
    let span = f.span;
    f.registers = [Type::Bool, Type::Int, Type::Int, Type::Int]
        .into_iter()
        .map(|ty| RegisterInfo {
            ty,
            span,
            name: None,
        })
        .collect();
    f.blocks = vec![
        Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Bool(true),
                span,
            }],
            terminator: Terminator::Branch {
                condition: Register(0),
                yes: BlockId(1),
                no: BlockId(2),
            },
        },
        Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(1),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "42".into(),
                },
                span,
            }],
            terminator: Terminator::Jump {
                target: BlockId(3),
                arguments: vec![Register(1)],
            },
        },
        Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(2),
                operation: Operation::Integer {
                    radix: 10,
                    digits: "7".into(),
                },
                span,
            }],
            terminator: Terminator::Jump {
                target: BlockId(3),
                arguments: vec![Register(2)],
            },
        },
        Block {
            parameters: vec![Register(3)],
            instructions: vec![],
            terminator: Terminator::Return(Register(3)),
        },
    ];
    f
}

#[test]
fn valid_branch_arguments_and_dominance() {
    assert!(verify(vec![branch()]).is_ok());
    let mut f = branch();
    f.blocks[3].terminator = Terminator::Return(Register(1));
    rejected(f, "dominate");
    let mut f = branch();
    f.blocks[1].terminator = Terminator::Jump {
        target: BlockId(3),
        arguments: vec![Register(2)],
    };
    rejected(f, "dominate");
}

#[test]
fn block_argument_shape_and_type() {
    let mut f = branch();
    f.blocks[1].terminator = Terminator::Jump {
        target: BlockId(3),
        arguments: vec![],
    };
    rejected(f, "arity");
    let mut f = branch();
    f.blocks[1].terminator = Terminator::Jump {
        target: BlockId(3),
        arguments: vec![Register(0)],
    };
    rejected(f, "type");
    let mut f = branch();
    f.blocks[0].terminator = Terminator::Branch {
        condition: Register(0),
        yes: BlockId(3),
        no: BlockId(1),
    };
    rejected(f, "unreachable");
}

#[test]
fn invalid_graph_dimensions() {
    let mut f = simple();
    f.blocks.clear();
    rejected(f, "dimensions");
    let mut f = simple();
    f.blocks.resize(MAX_BLOCKS + 1, f.blocks[0].clone());
    rejected(f, "dimensions");
    let mut f = simple();
    f.registers
        .resize(MAX_REGISTERS + 1, f.registers[0].clone());
    rejected(f, "dimensions");
    let mut f = simple();
    f.parameters.resize(
        MAX_PARAMETERS + 1,
        Parameter {
            label: "value".into(),
            register: Register(0),
            ty: Type::Int,
            span: f.span,
        },
    );
    rejected(f, "dimensions");
    assert!(
        verify(vec![simple(); MAX_FUNCTIONS + 1])
            .unwrap_err()
            .0
            .contains("budget")
    );
}

#[test]
fn invalid_edges_and_unreachable_blocks() {
    let mut f = simple();
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(usize::MAX),
        arguments: vec![],
    };
    rejected(f, "destination");
    let mut f = simple();
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(0),
        arguments: vec![],
    };
    rejected(f, "entry block");
    let mut f = simple();
    f.blocks.push(Block {
        parameters: vec![],
        instructions: vec![],
        terminator: Terminator::Return(Register(0)),
    });
    rejected(f, "unreachable");
}

#[test]
fn registers_have_one_definition_before_use() {
    let mut f = simple();
    f.blocks[0].instructions.clear();
    rejected(f, "definition");
    let mut f = simple();
    f.blocks[0].instructions[0].destination = Register(usize::MAX);
    rejected(f, "identity");
    let mut f = simple();
    let duplicate = f.blocks[0].instructions[0].clone();
    f.blocks[0].instructions.push(duplicate);
    rejected(f, "more than once");
    let mut f = simple();
    f.blocks[0].instructions[0].operation = Operation::Add(Register(0), Register(0));
    rejected(f, "dominate");
    let mut f = simple();
    f.blocks[0].terminator = Terminator::Return(Register(usize::MAX));
    rejected(f, "undefined");
}

#[test]
fn invalid_literals_are_rejected_before_codegen() {
    for (radix, digits) in [
        (0, "1"),
        (2, "10"),
        (10, ""),
        (16, "GG"),
        (10, "1_0"),
        (10, "-1"),
        (10, "1e3"),
        (10, "１"),
        (10, "0\nret void"),
    ] {
        let mut f = simple();
        f.blocks[0].instructions[0].operation = Operation::Integer {
            radix,
            digits: digits.into(),
        };
        rejected(f, "integer constant");
    }
    let mut f = simple();
    f.blocks[0].instructions[0].operation = Operation::Integer {
        radix: 10,
        digits: "1".repeat(4097),
    };
    rejected(f, "integer constant");
}

#[test]
fn return_and_instruction_types_are_checked() {
    let mut f = simple();
    f.result_type = Type::Bool;
    rejected(f, "return type");
    let mut f = simple();
    f.blocks[0].instructions[0].operation = Operation::Bool(true);
    rejected(f, "result type");
    let mut f = simple();
    f.blocks[0].instructions[0].operation = Operation::Unit;
    rejected(f, "result type");
}

#[test]
fn register_origins_keep_source_revision_identity() {
    let mut f = simple();
    f.registers[0].span = simple().span;
    rejected(f, "source revision");
}

#[test]
fn parameter_binding_and_labels_are_checked() {
    let mut f = simple();
    f.blocks[0].instructions.clear();
    f.parameters.push(Parameter {
        label: "value".into(),
        register: Register(0),
        ty: Type::Int,
        span: f.span,
    });
    assert!(verify(vec![f.clone()]).is_ok());
    let mut duplicated = f.clone();
    duplicated.parameters.push(duplicated.parameters[0].clone());
    rejected(duplicated, "label");
    let mut wrong = f.clone();
    wrong.parameters[0].ty = Type::Bool;
    rejected(wrong, "type");
    let mut wrong = f.clone();
    wrong.parameters[0].register = Register(999);
    rejected(wrong, "identity");
    f.blocks[0].parameters.push(Register(0));
    rejected(f, "entry block");
}

#[test]
fn calls_check_target_arity_type_effects_and_tail_result() {
    let mut callee = simple();
    callee.name = "callee".into();
    let mut caller = simple();
    caller.blocks[0].terminator = Terminator::TailCall {
        function: FunctionId(1),
        arguments: vec![],
    };
    assert!(verify(vec![caller.clone(), callee.clone()]).is_ok());
    let mut bad = caller.clone();
    bad.blocks[0].terminator = Terminator::TailCall {
        function: FunctionId(99),
        arguments: vec![],
    };
    assert!(
        verify(vec![bad, callee.clone()])
            .unwrap_err()
            .0
            .contains("function identity")
    );
    let mut bad = caller.clone();
    bad.blocks[0].terminator = Terminator::TailCall {
        function: FunctionId(1),
        arguments: vec![Register(0)],
    };
    assert!(
        verify(vec![bad, callee.clone()])
            .unwrap_err()
            .0
            .contains("arity")
    );
    let mut effectful = callee.clone();
    effectful.effects = 1;
    assert!(
        verify(vec![caller.clone(), effectful.clone()])
            .unwrap_err()
            .0
            .contains("effects")
    );
    let mut allowed = caller.clone();
    allowed.effects = 1;
    assert!(verify(vec![allowed, effectful]).is_ok());
    caller.result_type = Type::Bool;
    assert!(
        verify(vec![caller, callee])
            .unwrap_err()
            .0
            .contains("tail return type")
    );
}

#[test]
fn effect_bits_and_function_names_are_unique() {
    let mut f = simple();
    f.effects = 1 << 8;
    rejected(f, "effect bit");
    assert!(
        verify(vec![simple(), simple()])
            .unwrap_err()
            .0
            .contains("duplicate function")
    );
}

#[test]
fn mutated_core_inputs_report_results_without_panicking() {
    let mut state = 20260919_u64;
    for _ in 0..10000 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let mut f = branch();
        let id = ((state >> 32) % 12) as usize;
        match state % 8 {
            0 => f.blocks[0].terminator = Terminator::Return(Register(id)),
            1 => {
                f.blocks[1].terminator = Terminator::Jump {
                    target: BlockId(id),
                    arguments: vec![Register(1)],
                }
            }
            2 => f.blocks[0].instructions[0].destination = Register(id),
            3 => f.blocks[3].parameters = vec![Register(id)],
            4 => f.blocks[2].instructions[0].operation = Operation::Negate(Register(id)),
            5 => {
                f.blocks[3].terminator = Terminator::TailCall {
                    function: FunctionId(id),
                    arguments: vec![],
                }
            }
            6 => {
                f.blocks[2].terminator = Terminator::Branch {
                    condition: Register(id),
                    yes: BlockId(1),
                    no: BlockId(3),
                }
            }
            _ => f.registers[1].ty = [Type::Int, Type::Bool, Type::Unit][id % 3],
        }
        let observed = std::panic::catch_unwind(|| verify(vec![f]));
        assert!(
            observed.is_ok(),
            "core mutation panicked at seed state {state}"
        );
    }
}

#[test]
fn compiler_only_list_operations_return_errors_for_direct_core_instructions() {
    for (operation, arity) in [
        (CollectionOp::ListPrepend, 2),
        (CollectionOp::ListReverse, 1),
    ] {
        for count in [arity, arity + 1] {
            let mut f = simple();
            let span = f.span;
            f.registers.push(f.registers[0].clone());
            f.blocks[0].instructions.push(Instruction {
                destination: Register(1),
                operation: Operation::Collection {
                    operation,
                    arguments: vec![Register(0); count],
                },
                span,
            });
            f.blocks[0].terminator = Terminator::Return(Register(1));
            let error = verify(vec![f]).expect_err("compiler-only runtime operation");
            assert_eq!(
                error.1.check,
                if count == arity {
                    rava_core::verification::Check::InvalidOperationIdentity
                } else {
                    rava_core::verification::Check::CollectionArgumentCountMismatch
                }
            );
            assert!(!operation.diagnostic_name().is_empty());
        }
    }
}
