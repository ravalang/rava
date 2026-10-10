//! Independent allocation-scope graph cases for native repeat lowering.
use rava_core::*;
use rava_source::{SourceLimit, SourceStore};

fn graph() -> Function {
    let span = SourceStore::default()
        .add("scope.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap();
    Function {
        name: "main".into(),
        span,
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
fn emit(function: &mut Function, block: usize, operation: Operation, ty: Type) -> Register {
    let register = Register(function.registers.len());
    function.registers.push(RegisterInfo {
        ty,
        span: function.span,
        name: None,
    });
    function.blocks[block].instructions.push(Instruction {
        destination: register,
        operation,
        span: function.span,
    });
    register
}
fn constant(function: &mut Function, block: usize) -> Register {
    emit(
        function,
        block,
        Operation::Integer {
            radix: 10,
            digits: "42".into(),
        },
        Type::Int,
    )
}
fn extra(function: &mut Function) -> usize {
    let id = function.blocks.len();
    function.blocks.push(Block {
        parameters: vec![],
        instructions: vec![],
        terminator: Terminator::Return(Register(0)),
    });
    id
}

#[test]
fn returns_unwind_open_scopes() {
    let mut f = graph();
    for _ in 0..4 {
        emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    }
    let value = constant(&mut f, 0);
    f.blocks[0].terminator = Terminator::Return(value);
    assert!(verify(vec![f]).is_ok());
}
#[test]
fn renewal_and_end_require_a_live_scope() {
    for renewal in [true, false] {
        let mut f = graph();
        let value = constant(&mut f, 0);
        let op = if renewal {
            Operation::RenewScope(value)
        } else {
            Operation::EndScope(value)
        };
        let returned = emit(&mut f, 0, op, Type::Int);
        f.blocks[0].terminator = Terminator::Return(returned);
        assert!(verify(vec![f]).is_err());
    }
}
#[test]
fn ending_a_scope_preserves_returned_operand_type() {
    let mut f = graph();
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let value = constant(&mut f, 0);
    let ended = emit(&mut f, 0, Operation::EndScope(value), Type::Int);
    f.blocks[0].terminator = Terminator::Return(ended);
    assert!(verify(vec![f.clone()]).is_ok());
    f.registers[ended.0].ty = Type::Bool;
    assert!(verify(vec![f]).is_err());
}
#[test]
fn open_scope_identity_must_agree_at_joins() {
    let mut f = graph();
    let value = constant(&mut f, 0);
    let condition = emit(&mut f, 0, Operation::Bool(true), Type::Bool);
    let left = extra(&mut f);
    let right = extra(&mut f);
    let join = extra(&mut f);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(left),
        no: BlockId(right),
    };
    emit(&mut f, left, Operation::BeginScope, Type::Unit);
    emit(&mut f, right, Operation::BeginScope, Type::Unit);
    for block in [left, right] {
        f.blocks[block].terminator = Terminator::Jump {
            target: BlockId(join),
            arguments: vec![],
        };
    }
    f.blocks[join].terminator = Terminator::Return(value);
    let error = verify(vec![f]).unwrap_err();
    assert!(error.0.contains("scope stacks"), "{error}");
}
#[test]
fn balanced_branch_scopes_can_join() {
    let mut f = graph();
    let value = constant(&mut f, 0);
    let condition = emit(&mut f, 0, Operation::Bool(true), Type::Bool);
    let left = extra(&mut f);
    let right = extra(&mut f);
    let join = extra(&mut f);
    f.blocks[0].terminator = Terminator::Branch {
        condition,
        yes: BlockId(left),
        no: BlockId(right),
    };
    for block in [left, right] {
        emit(&mut f, block, Operation::BeginScope, Type::Unit);
        emit(&mut f, block, Operation::EndScope(value), Type::Int);
        f.blocks[block].terminator = Terminator::Jump {
            target: BlockId(join),
            arguments: vec![],
        };
    }
    f.blocks[join].terminator = Terminator::Return(value);
    assert!(verify(vec![f]).is_ok());
}
#[test]
fn scope_growth_on_a_backedge_is_rejected() {
    let mut f = graph();
    constant(&mut f, 0);
    let header = extra(&mut f);
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![],
    };
    emit(&mut f, header, Operation::BeginScope, Type::Unit);
    f.blocks[header].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![],
    };
    assert!(verify(vec![f]).unwrap_err().0.contains("scope stacks"));
}
#[test]
fn renewal_preserves_a_loop_scope_identity() {
    let mut f = graph();
    let initial = constant(&mut f, 0);
    emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    let header = extra(&mut f);
    f.blocks[0].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![],
    };
    emit(&mut f, header, Operation::RenewScope(initial), Type::Int);
    f.blocks[header].terminator = Terminator::Jump {
        target: BlockId(header),
        arguments: vec![],
    };
    let p = verify(vec![f]).unwrap();
    assert_eq!(allocation_depths(&p.functions()[0]).unwrap(), [0, 1]);
}
#[test]
fn allocation_nesting_budget_is_checked() {
    let mut f = graph();
    for _ in 0..129 {
        emit(&mut f, 0, Operation::BeginScope, Type::Unit);
    }
    let value = constant(&mut f, 0);
    f.blocks[0].terminator = Terminator::Return(value);
    assert!(verify(vec![f]).unwrap_err().0.contains("scope depth"));
}
#[test]
fn sequential_scopes_can_reuse_a_branch_without_stacking() {
    let mut f = graph();
    let value = constant(&mut f, 0);
    for _ in 0..256 {
        emit(&mut f, 0, Operation::BeginScope, Type::Unit);
        emit(&mut f, 0, Operation::EndScope(value), Type::Int);
    }
    f.blocks[0].terminator = Terminator::Return(value);
    assert!(verify(vec![f]).is_ok());
}
#[test]
fn scope_graph_mutations_return_diagnostics_without_panicking() {
    for depth in 0..32 {
        for removes in 0..34 {
            let mut f = graph();
            let value = constant(&mut f, 0);
            for _ in 0..depth {
                emit(&mut f, 0, Operation::BeginScope, Type::Unit);
            }
            for _ in 0..removes {
                emit(&mut f, 0, Operation::EndScope(value), Type::Int);
            }
            f.blocks[0].terminator = Terminator::Return(value);
            let observed = std::panic::catch_unwind(|| verify(vec![f]));
            assert!(observed.is_ok());
            assert_eq!(observed.unwrap().is_ok(), removes <= depth);
        }
    }
}
