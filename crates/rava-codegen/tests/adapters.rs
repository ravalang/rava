//! Native adapter calls (Design 61 section 3, Design 111): entry code calls
//! the adapter-set guard before module initialization, and each call passes
//! its arguments without pointers.
use rava_core::{adapters::*, *};
use rava_source::{SourceLimit, SourceStore};

const DIGEST: &str = "6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a";

fn program(table: bool) -> VerifiedProgram {
    let source = SourceStore::default()
        .add("adapter.rava", b"adapter", SourceLimit::default())
        .unwrap();
    let span = source.span(0..7).unwrap();
    let register = |ty| RegisterInfo {
        ty,
        span,
        name: None,
    };
    let main = Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::String,
        effects: 0,
        registers: vec![
            register(Type::Int),
            register(Type::Bool),
            register(Type::String),
        ],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![
                Instruction {
                    destination: Register(0),
                    operation: Operation::Integer {
                        radix: 10,
                        digits: "41".into(),
                    },
                    span,
                },
                Instruction {
                    destination: Register(1),
                    operation: Operation::Bool(true),
                    span,
                },
                Instruction {
                    destination: Register(2),
                    operation: Operation::Adapter {
                        adapter: 0,
                        operation: 0,
                        arguments: vec![Register(0), Register(1)],
                        callbacks: vec![],
                    },
                    span,
                },
            ],
            terminator: Terminator::Return(Register(2)),
        }],
    };
    let program = verify(vec![main]).unwrap();
    if !table {
        return program;
    }
    program
        .with_adapters(AdapterTable {
            digest: DIGEST.into(),
            qualification: false,
            adapters: vec![AdapterSignatures {
                owner: "local:Witness".into(),
                key: "witness".into(),
                operations: vec![AdapterOperation {
                    key: "describe".into(),
                    signature: Some(CoreSignature {
                        parameters: vec![("value".into(), Type::Int), ("flag".into(), Type::Bool)],
                        result: Type::String,
                    }),
                }],
            }],
        })
        .unwrap()
}

#[test]
fn entry_calls_the_guard_first_and_calls_pass_handles_and_kinds() {
    let ir = rava_codegen::emit(&program(true)).unwrap();
    let guard = format!("call void @rava_adapter_set_{DIGEST}()");
    assert!(ir.contains(&format!("declare void @rava_adapter_set_{DIGEST}()")));
    let entry = &ir[ir.find("define i32 @main(").expect("entry")..];
    let init = entry
        .find("call void @rava_init()")
        .expect("runtime initialization");
    let at = entry.find(&guard).expect("guard call");
    assert!(
        init < at,
        "the guard runs after runtime start and before module code"
    );
    assert!(
        ir.contains("call void @rava_adapter_begin(i32 0, i32 0, i32 2)"),
        "{ir}"
    );
    assert!(ir.contains("call void @rava_adapter_argument(i64 %r0, i32 0)"));
    assert!(ir.contains("call void @rava_adapter_argument(i64 %r1, i32 1)"));
    assert!(ir.contains("= call i64 @rava_adapter_end(i32 4)"));
}

#[test]
fn a_program_without_adapters_has_no_guard_and_a_call_needs_its_table() {
    let source = SourceStore::default()
        .add("plain.rava", b"plain", SourceLimit::default())
        .unwrap();
    let span = source.span(0..5).unwrap();
    let plain = verify(vec![Function {
        name: "main".into(),
        span,
        parameters: vec![],
        result_type: Type::Bool,
        effects: 0,
        registers: vec![RegisterInfo {
            ty: Type::Bool,
            span,
            name: None,
        }],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![Instruction {
                destination: Register(0),
                operation: Operation::Bool(true),
                span,
            }],
            terminator: Terminator::Return(Register(0)),
        }],
    }])
    .unwrap();
    let ir = rava_codegen::emit(&plain).unwrap();
    assert!(
        !ir.contains("rava_adapter"),
        "a program without adapters is unchanged"
    );
    let error = format!("{:?}", rava_codegen::emit(&program(false)).unwrap_err());
    assert!(error.contains("adapter"), "{error}");
}
