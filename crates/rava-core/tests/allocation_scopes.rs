use rava_core::*;
use rava_source::{SourceLimit, SourceStore};
fn simple() -> Function {
    let span = SourceStore::default()
        .add("scope.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap();
    Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Unit,
        effects: 0,
        registers: vec![RegisterInfo {
            ty: Type::Unit,
            span,
            name: None,
        }],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Unit,
                span,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    }
}
fn emit(f: &mut Function, block: usize, operation: Operation, ty: Type) -> Register {
    let r = Register(f.registers.len());
    f.registers.push(RegisterInfo {
        ty,
        span: f.span,
        name: None,
    });
    f.blocks[block].instructions.push(Instruction {
        destination: r,
        operation,
        span: f.span,
    });
    r
}
#[test]
fn balanced_scopes_and_function_unwinding_are_verified() {
    let mut f = simple();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let state = emit(&mut f, 0, Operation::RenewScope(Register(0)), Type::Unit);
    let result = emit(&mut f, 0, Operation::EndScope(state), Type::Unit);
    f.blocks[0].terminator = Terminator::Return(result);
    assert!(verify(vec![f]).is_ok());
    let mut f = simple();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    assert!(verify(vec![f]).is_ok());
}
#[test]
fn renewal_and_end_require_live_scopes() {
    for operation in [
        Operation::RenewScope(Register(0)),
        Operation::EndScope(Register(0)),
    ] {
        let mut f = simple();
        emit(&mut f, 0, operation, Type::Unit);
        assert!(verify(vec![f]).unwrap_err().0.contains("requires a scope"));
    }
}
#[test]
fn scope_operand_types_are_preserved() {
    let mut f = simple();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    emit(&mut f, 0, Operation::RenewScope(Register(0)), Type::Int);
    assert!(verify(vec![f]).unwrap_err().0.contains("type"));
}
#[test]
fn loop_backedge_has_one_stable_allocation_scope() {
    let mut f = simple();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    f.blocks.push(Block {
        parameters: vec![],
        instructions: vec![],
        terminator: Terminator::Jump {
            target: BlockId(1),
            arguments: vec![],
        },
    });
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(1),
        arguments: vec![],
    };
    emit(&mut f, 1, Operation::RenewScope(Register(0)), Type::Unit);
    assert_eq!(allocation_depths(&f).unwrap(), vec![0, 1]);
    assert!(verify(vec![f.clone()]).is_ok());
    emit(&mut f, 1, Operation::BeginScope, Type::Unit);
    assert!(verify(vec![f]).unwrap_err().0.contains("stacks differ"));
}
#[test]
fn branch_join_requires_identical_scope_identity() {
    let mut f = simple();
    let condition = emit(&mut f, 0, Operation::Bool(true), Type::Bool);
    for _ in 0..3 {
        f.blocks.push(Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Return(Register(0)),
        });
    }
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(1),
        no: BlockId(2),
    };
    for index in [1, 2] {
        emit(&mut f, index, Operation::BeginScope, Type::Unit);
        f.blocks[index].terminator = Terminator::Jump {
            target: BlockId(3),
            arguments: vec![],
        };
    }
    assert!(verify(vec![f]).unwrap_err().0.contains("stacks differ"));
}
#[test]
fn excessive_scope_nesting_and_bad_graphs_are_rejected() {
    let mut f = simple();
    for _ in 0..129 {
        emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    }
    assert!(verify(vec![f]).unwrap_err().0.contains("depth"));
    let mut f = simple();
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(100),
        arguments: vec![],
    };
    assert!(allocation_depths(&f).is_err());
    f.blocks.clear();
    assert!(allocation_depths(&f).is_err());
}

#[test]
fn reclaimed_handles_cannot_escape_renewed_or_ended_scopes() {
    for ending in [false, true] {
        let mut f = simple();
        emit(&mut f, 0, Operation::BeginScope, Type::Unit);
        let old = emit(
            &mut f,
            0,
            Operation::String("temporary".into()),
            Type::String,
        );
        let operation = if ending {
            Operation::EndScope(old)
        } else {
            Operation::RenewScope(old)
        };
        let retained = emit(&mut f, 0, operation, Type::String);
        f.result_type = Type::String;
        f.blocks[0].terminator = Terminator::Return(retained);
        assert!(verify(vec![f.clone()]).is_ok());
        f.blocks[0].terminator = Terminator::Return(old);
        assert!(verify(vec![f]).unwrap_err().0.contains("reclaimed"));
    }
}
#[test]
fn ending_inner_scope_keeps_outer_registers_live() {
    let mut f = simple();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let outer = emit(&mut f, 0, Operation::String("outer".into()), Type::String);
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let inner = emit(&mut f, 0, Operation::String("inner".into()), Type::String);
    emit(&mut f, 0, Operation::EndScope(inner), Type::String);
    f.result_type = Type::String;
    f.blocks[0].terminator = Terminator::Return(outer);
    assert!(verify(vec![f]).is_ok());
}
