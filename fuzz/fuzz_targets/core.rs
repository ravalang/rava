#![no_main]
use libfuzzer_sys::fuzz_target;
use rava_core::{
    Block, BlockId, Function, Instruction, Operation, Register, RegisterInfo, Terminator, Type,
};
use rava_source::{SourceLimit, SourceStore};

fuzz_target!(|bytes: &[u8]| {
    if bytes.len() > 1024 {
        return;
    }
    let source = SourceStore::default()
        .add("core.rava", b"0", SourceLimit { max_bytes: 1 })
        .unwrap();
    let span = source.span(0..1).unwrap();
    let registers = (0..32)
        .map(|_| RegisterInfo {
            ty: Type::Int,
            span,
            name: None,
        })
        .collect();
    let mut instructions = Vec::new();
    for chunk in bytes.chunks_exact(4).take(64) {
        let operation = match chunk[0] % 5 {
            0 => Operation::Integer {
                radix: 10,
                digits: chunk[1].to_string(),
            },
            1 => Operation::Bool(chunk[1] % 2 == 0),
            2 => Operation::Negate(Register(chunk[1] as usize)),
            3 => Operation::Add(Register(chunk[1] as usize), Register(chunk[2] as usize)),
            _ => Operation::Integer {
                radix: chunk[1] as u32,
                digits: String::from_utf8_lossy(&chunk[2..]).into_owned(),
            },
        };
        instructions.push(Instruction {
            destination: Register(chunk[3] as usize),
            operation,
            span,
        });
    }
    let last = bytes.last().copied().unwrap_or(0) as usize;
    let terminator = if last % 2 == 0 {
        Terminator::Return(Register(last / 2))
    } else {
        Terminator::Jump {
            target: BlockId(last / 2),
            arguments: vec![],
        }
    };
    let function = Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Int,
        effects: 0,
        registers,
        blocks: vec![Block {
            parameters: vec![],
            instructions,
            terminator,
        }],
    };
    if let Ok(program) = rava_core::verify(vec![function]) {
        rava_codegen::emit(&program).unwrap();
    }
});
