//! Re-verify a valid compiled stream program after invalid ownership rewrites.
mod support;
use rava_core::{CollectionOp, Instruction, Operation, Register, VerifiedProgram};
use rava_source::{SourceLimit, SourceStore};

fn program() -> VerifiedProgram {
    let text = include_str!("../../../examples/runtime/stream.rava");
    let source = SourceStore::default()
        .add("stream.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
fn rebuilt(
    p: &VerifiedProgram,
    functions: Vec<rava_core::Function>,
) -> Result<VerifiedProgram, rava_core::VerificationError> {
    support::reverify(
        p,
        functions,
        p.records().to_vec(),
        p.variants().to_vec(),
        p.metadata().to_vec(),
    )
}
// Hand-built CFG fixtures isolate the legacy affine-flow verifier. Compiled
// source mutations above use the complete concept transaction.
fn legacy_cfg(
    p: &VerifiedProgram,
    functions: Vec<rava_core::Function>,
) -> Result<VerifiedProgram, rava_core::VerificationError> {
    let mut metadata = p.metadata().to_vec();
    for row in &mut metadata {
        row.semantics = None;
    }
    rava_core::verify_with_metadata(
        functions,
        p.records().to_vec(),
        p.variants().to_vec(),
        metadata,
    )
}
#[test]
fn verified_core_rejects_duplicate_close_and_borrow_after_close() {
    let p = program();
    assert!(rebuilt(&p, p.functions().to_vec()).is_ok());
    let next_type = p
        .functions()
        .iter()
        .find_map(|f| {
            f.blocks.iter().find_map(|b| {
                b.instructions.iter().find_map(|i| match &i.operation {
                    Operation::Collection { operation, .. } if *operation as u32 == 60 => {
                        Some(f.registers[i.destination.0].ty)
                    }
                    _ => None,
                })
            })
        })
        .unwrap();
    for borrow in [false, true] {
        let mut fs = p.functions().to_vec();
        let mut changed = false;
        for f in &mut fs {
            for b in &mut f.blocks {
                let Some(pos)=b.instructions.iter().position(|i|matches!(&i.operation,Operation::Collection{operation,..} if *operation as u32==61)) else {continue};
                let source = b.instructions[pos].clone();
                let mut info = f.registers[source.destination.0].clone();
                let operation = if borrow {
                    info.ty = next_type;
                    let Operation::Collection { arguments, .. } = source.operation else {
                        unreachable!()
                    };
                    Operation::Collection {
                        operation: CollectionOp::from_code(60).unwrap(),
                        arguments,
                    }
                } else {
                    source.operation
                };
                let destination = Register(f.registers.len());
                f.registers.push(info);
                b.instructions.insert(
                    pos + 1,
                    Instruction {
                        destination,
                        operation,
                        span: source.span,
                    },
                );
                changed = true;
                break;
            }
            if changed {
                break;
            }
        }
        assert!(changed);
        let result = rebuilt(&p, fs);
        assert!(
            result.is_err(),
            "{} accepted",
            if borrow {
                "borrow after close"
            } else {
                "double close"
            }
        );
    }
}

#[test]
fn cfg_edges_cannot_duplicate_or_drop_an_owner() {
    use rava_core::*;
    let p = program();
    let span = p.functions()[0].span;
    let stream = p
        .metadata()
        .iter()
        .find(|m| m.display_name.starts_with("Stream of "))
        .unwrap()
        .ty;
    let closed = p
        .functions()
        .iter()
        .flat_map(|f| {
            f.blocks.iter().flat_map(move |b| {
                b.instructions.iter().filter_map(move |i| {
                    matches!(
                        i.operation,
                        Operation::Collection {
                            operation: CollectionOp::CloseStream,
                            ..
                        }
                    )
                    .then_some(f.registers[i.destination.0].ty)
                })
            })
        })
        .next()
        .unwrap();
    let info = |ty| RegisterInfo {
        ty,
        span,
        name: None,
    };
    let instruction = |destination, operation| Instruction {
        destination: Register(destination),
        operation,
        span,
    };
    let close = |destination| {
        instruction(
            destination,
            Operation::Collection {
                operation: CollectionOp::CloseStream,
                arguments: vec![Register(0)],
            },
        )
    };
    let mut f = Function {
        name: "branch".into(),
        span,
        effects: 65,
        result_type: Type::Unit,
        parameters: vec![
            Parameter {
                label: "owner".into(),
                register: Register(0),
                ty: stream,
                span,
            },
            Parameter {
                label: "condition".into(),
                register: Register(1),
                ty: Type::Bool,
                span,
            },
        ],
        registers: vec![
            info(stream),
            info(Type::Bool),
            info(closed),
            info(Type::Unit),
            info(Type::Unit),
            info(closed),
        ],
        blocks: vec![
            Block {
                parameters: vec![],
                instructions: vec![],
                terminator: Terminator::Branch {
                    condition: Register(1),
                    yes: BlockId(1),
                    no: BlockId(2),
                },
            },
            Block {
                parameters: vec![],
                instructions: vec![close(2), instruction(3, Operation::Unit)],
                terminator: Terminator::Return(Register(3)),
            },
            Block {
                parameters: vec![],
                instructions: vec![instruction(4, Operation::Unit)],
                terminator: Terminator::Return(Register(4)),
            },
        ],
    };
    f.registers.pop();
    let rejected = legacy_cfg(&p, vec![f.clone()]).unwrap_err();
    assert!(rejected.0.contains("resource"), "{rejected:?}");
    f.registers.push(info(closed));
    f.blocks[2].instructions.insert(0, close(5));
    assert!(legacy_cfg(&p, vec![f]).is_ok());
    let duplicate = Function {
        name: "duplicate edge".into(),
        span,
        effects: 65,
        result_type: Type::Unit,
        parameters: vec![Parameter {
            label: "owner".into(),
            register: Register(0),
            ty: stream,
            span,
        }],
        registers: vec![
            info(stream),
            info(stream),
            info(stream),
            info(closed),
            info(closed),
            info(Type::Unit),
        ],
        blocks: vec![
            Block {
                parameters: vec![],
                instructions: vec![],
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    arguments: vec![Register(0), Register(0)],
                },
            },
            Block {
                parameters: vec![Register(1), Register(2)],
                instructions: vec![
                    instruction(
                        3,
                        Operation::Collection {
                            operation: CollectionOp::CloseStream,
                            arguments: vec![Register(1)],
                        },
                    ),
                    instruction(
                        4,
                        Operation::Collection {
                            operation: CollectionOp::CloseStream,
                            arguments: vec![Register(2)],
                        },
                    ),
                    instruction(5, Operation::Unit),
                ],
                terminator: Terminator::Return(Register(5)),
            },
        ],
    };
    assert!(
        legacy_cfg(&p, vec![duplicate])
            .unwrap_err()
            .0
            .contains("resource")
    );
}

#[test]
fn local_close_outcomes_preserve_list_tail_owners() {
    let single = include_str!("fixtures/list-owner-close.rava");
    let multi = single.replace(
        "let owners be [stream]",
        r#"let other be when call open stream(using: SourceAdapter { items: [30] })
    is perfect with value then
      yield value
    is imperfect with reason then
      when call close stream(stream: stream)
        is perfect with done then
          yield ()
        is imperfect with failed then
          yield ()
      return false
  let owners be [stream, other]"#,
    );
    let concatenated = multi.replace(
        "[stream, other]",
        "call concatenate lists(left: [stream], right: [other])",
    );
    let appended = multi.replace("[stream, other]", "call append(value: other, to: [stream])");
    let measured = multi
        .replace(
            "  for each owner in owners",
            "  let count be call size(of: owners)\n  for each owner in owners",
        )
        .replace("  return true", "  return count is 2");
    for text in [single, &multi, &concatenated, &appended, &measured] {
        let source = SourceStore::default()
            .add("list-owners.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let p = rava_compiler::compile(&source).unwrap();
        assert!(rebuilt(&p, p.functions().to_vec()).is_ok());
        assert_eq!(
            rava_reference::execute(&p, rava_reference::Config::default())
                .unwrap()
                .output,
            "true\n"
        );
    }
}

#[test]
fn verified_core_rejects_lossy_take_of_stream_payloads() {
    let text = include_str!("fixtures/list-owner-close.rava")
        .replace(
            "  for each owner in owners",
            "  let count be call size(of: owners)\n  for each owner in owners",
        )
        .replace("  return true", "  return count is 1");
    let source = SourceStore::default()
        .add("take-owner.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let p = rava_compiler::compile(&source).unwrap();
    let mut functions = p.functions().to_vec();
    let mut changed = false;
    for function in &mut functions {
        for block in &mut function.blocks {
            let Some(index) = block.instructions.iter().position(|i| {
                matches!(
                    i.operation,
                    Operation::Collection {
                        operation: CollectionOp::Size,
                        ..
                    }
                )
            }) else {
                continue;
            };
            let size = block.instructions[index].clone();
            let Operation::Collection { arguments, .. } = &size.operation else {
                unreachable!()
            };
            let list = arguments[0];
            let destination = Register(function.registers.len());
            function.registers.push(function.registers[list.0].clone());
            block.instructions.insert(
                index + 1,
                Instruction {
                    destination,
                    span: size.span,
                    operation: Operation::Collection {
                        operation: CollectionOp::Take,
                        arguments: vec![list, size.destination],
                    },
                },
            );
            changed = true;
            break;
        }
    }
    assert!(changed);
    let error = rebuilt(&p, functions.clone()).unwrap_err();
    assert_eq!(
        error.1.check,
        rava_core::verification::Check::ConceptGeneratedRecipeUnavailable,
        "{error:?}"
    );
    assert!(legacy_cfg(&p, functions).unwrap_err().0.contains("affine"));
}

#[test]
fn provisional_borrow_summaries_settle_in_either_order_and_reject_duplicate_owners() {
    use rava_core::*;
    let p = program();
    let span = p.functions()[0].span;
    let stream = p
        .metadata()
        .iter()
        .find(|m| m.display_name.starts_with("Stream of "))
        .unwrap()
        .ty;
    let closed = p
        .functions()
        .iter()
        .flat_map(|f| {
            f.blocks.iter().flat_map(move |b| {
                b.instructions.iter().filter_map(move |i| {
                    matches!(
                        i.operation,
                        Operation::Collection {
                            operation: CollectionOp::CloseStream,
                            ..
                        }
                    )
                    .then_some(f.registers[i.destination.0].ty)
                })
            })
        })
        .next()
        .unwrap();
    let info = |ty| RegisterInfo {
        ty,
        span,
        name: None,
    };
    let parameter = |register, label: &str, ty| Parameter {
        register: Register(register),
        label: label.into(),
        ty,
        span,
    };
    for reversed in [false, true] {
        for duplicate in [false, true] {
            let helper = Function {
                name: "transfer".into(),
                span,
                result_type: stream,
                effects: if duplicate { 65 } else { 0 },
                parameters: if duplicate {
                    vec![parameter(0, "left", stream), parameter(1, "right", stream)]
                } else {
                    vec![parameter(0, "owner", stream)]
                },
                registers: if duplicate {
                    vec![info(stream), info(stream), info(closed)]
                } else {
                    vec![info(stream)]
                },
                blocks: vec![Block {
                    parameters: vec![],
                    instructions: if duplicate {
                        vec![Instruction {
                            destination: Register(2),
                            operation: Operation::Collection {
                                operation: CollectionOp::CloseStream,
                                arguments: vec![Register(1)],
                            },
                            span,
                        }]
                    } else {
                        vec![]
                    },
                    terminator: Terminator::Return(Register(0)),
                }],
            };
            let caller = Function {
                name: "caller".into(),
                span,
                result_type: stream,
                effects: if duplicate { 65 } else { 0 },
                parameters: vec![
                    parameter(0, "owner", stream),
                    parameter(1, "again", Type::Bool),
                ],
                registers: vec![
                    info(stream),
                    info(Type::Bool),
                    info(stream),
                    info(Type::Bool),
                    info(Type::Bool),
                    info(stream),
                ],
                blocks: vec![
                    Block {
                        parameters: vec![],
                        instructions: vec![],
                        terminator: Terminator::Jump {
                            target: BlockId(1),
                            arguments: vec![Register(0), Register(1)],
                        },
                    },
                    Block {
                        parameters: vec![Register(2), Register(3)],
                        instructions: vec![],
                        terminator: Terminator::Branch {
                            condition: Register(3),
                            yes: BlockId(2),
                            no: BlockId(3),
                        },
                    },
                    Block {
                        parameters: vec![],
                        instructions: vec![
                            Instruction {
                                destination: Register(4),
                                operation: Operation::Bool(false),
                                span,
                            },
                            Instruction {
                                destination: Register(5),
                                operation: Operation::Call {
                                    function: FunctionId(if reversed { 0 } else { 1 }),
                                    arguments: if duplicate {
                                        vec![Register(2), Register(2)]
                                    } else {
                                        vec![Register(2)]
                                    },
                                },
                                span,
                            },
                        ],
                        terminator: Terminator::Jump {
                            target: BlockId(1),
                            arguments: vec![Register(5), Register(4)],
                        },
                    },
                    Block {
                        parameters: vec![],
                        instructions: vec![],
                        terminator: Terminator::Return(Register(2)),
                    },
                ],
            };
            let functions = if reversed {
                vec![helper, caller]
            } else {
                vec![caller, helper]
            };
            let result = legacy_cfg(&p, functions);
            if duplicate {
                let error = result.unwrap_err();
                assert_eq!(
                    error.1.check,
                    verification::Check::ResourceOwnerUsedAfterMoveOrClose,
                    "{error:?}"
                );
            } else {
                result.unwrap();
            }
        }
    }
}
