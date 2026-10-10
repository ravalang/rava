use rava_core::*;
use rava_reference::{Config, Failure, execute};
use rava_runtime::RuntimeError;
use rava_source::{SourceLimit, SourceStore, Span};
fn compile(text: &str) -> VerifiedProgram {
    let source = SourceStore::default()
        .add(
            "reference-test.rava",
            text.as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    rava_compiler::compile(&source).unwrap_or_else(|errors| panic!("{errors:?}\n{text}"))
}
fn output(text: &str) -> String {
    execute(&compile(text), Config::default()).unwrap().output
}
fn main(body: &str, ty: &str) -> String {
    format!(
        "def main() ret {ty} =\n{}\n",
        body.lines()
            .map(|line| format!("  {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    )
}
#[test]
fn scalar_instructions_use_exact_runtime_values() {
    for (expr, ty, expected) in [
        ("6 times 7", "Int", "42\n"),
        ("0x2A", "Int", "42\n"),
        ("-5+47", "Int", "42\n"),
        ("0.1+0.2", "Number", "3/10\n"),
        ("-0.5*2.0", "Number", "-1\n"),
        ("not false", "Bool", "true\n"),
        ("41 < 42", "Bool", "true\n"),
        ("42 >= 42", "Bool", "true\n"),
        ("()", "Unit", ""),
        (
            "call concatenate(left: \"ação\", right: \"🙂\")",
            "String",
            "ação🙂\n",
        ),
        (
            "1/3",
            "Outcome of Number because ArithmeticIssue",
            "perfect(1/3)\n",
        ),
        (
            "1/0",
            "Outcome of Number because ArithmeticIssue",
            "imperfect(ArithmeticIssue.DivisionByZero)\n",
        ),
    ] {
        assert_eq!(output(&main(&format!("return {expr}"), ty)), expected);
    }
}
#[test]
fn canonical_generic_search_tree_and_closure_execute() {
    for (source, expected) in [
        (
            include_str!("../../../docs/spec/v0.1/examples/05-higher-order-search.rava"),
            "present(14)\n",
        ),
        (
            include_str!("../../../docs/spec/v0.1/examples/06-recursive-tree.rava"),
            "7\n",
        ),
        (
            include_str!("../../../docs/spec/v0.1/examples/13-closure-subject.rava"),
            "12\n",
        ),
    ] {
        assert_eq!(output(source), expected);
    }
}
#[test]
fn canonical_pipeline_keeps_success_and_missing_reason() {
    let source = include_str!("../../../docs/spec/v0.1/examples/02-outcome-pipeline.rava");
    for (key, expected) in [
        ("known", "perfect(43)\n"),
        (
            "missing",
            "imperfect(AppIssue.LookupFailed(LookupIssue.Missing))\n",
        ),
    ] {
        assert_eq!(
            output(
                &(source.to_string()
                    + &main(
                        &format!("return call compute(for: \"{key}\")"),
                        "Outcome of Int because AppIssue"
                    ))
            ),
            expected
        );
    }
}
#[test]
fn canonical_iteration_controls_complete_locally() {
    let source = include_str!("../../../docs/spec/v0.1/examples/09-iteration-controls.rava");
    assert_eq!(
        output(
            &(source.to_string()
                + &main(
                    "perform call visit(in: [0, 2, -1, 99])\nperform call position view(in: [1, 2])\nreturn 42",
                    "Int"
                ))
        ),
        "42\n"
    );
}
#[test]
fn aggregate_results_use_semantic_type_roles() {
    assert_eq!(
        output(&main(
            "return (present with 42, [1, 2])",
            "Pair of (Option of Int) and (List of Int)"
        )),
        "(present(42), [1, 2])\n"
    );
    let record = "type Box with any Item has\n  value of Item\n";
    assert_eq!(
        output(
            &(record.to_string()
                + &main(
                    "let box as Box of (Int) be Box { value: 42 }\nreturn box.value",
                    "Int"
                ))
        ),
        "42\n"
    );
}
#[test]
fn ordinary_recursive_calls_preserve_the_callers_registers() {
    let source = "def factorial(value of Int) ret Int =\n  return when value is 0 then 1 otherwise (value * call factorial(value: value-1))\ndef main() ret Int =\n  return call factorial(value: 10)\n";
    let result = execute(&compile(source), Config::default()).unwrap();
    assert_eq!(result.output, "3628800\n");
    assert_eq!(result.statistics.maximum_call_frames, 11);
}
#[test]
fn direct_and_indirect_tail_calls_replace_the_current_frame() {
    let direct = "def down(value of Int) ret Int =\n  return when value is 0 then 42 otherwise (call down(value: value-1))\ndef main() ret Int =\n  return call down(value: 10000)\n";
    let indirect = "def invoke(value of Int, using callback of Function(value of Int) ret (Int) requires []) ret Int =\n  return call callback(value: value)\ndef down(value of Int) ret Int =\n  return when value is 0 then 42 otherwise (call invoke(value: value-1, using: function down))\ndef main() ret Int =\n  return call down(value: 10000)\n";
    let config = Config {
        runtime: rava_runtime::Limits {
            frames: 1,
            values: 48,
            ..Default::default()
        },
        heap_bytes: 16384,
        ..Default::default()
    };
    for source in [direct, indirect] {
        let result = execute(&compile(source), config).unwrap();
        assert_eq!(result.output, "42\n");
        assert_eq!(result.statistics.maximum_call_frames, 1);
        assert_eq!(result.statistics.maximum_allocation_frames, 1);
    }
}
#[test]
fn repeat_reclaims_each_old_closure_environment() {
    let source = main(
        "return repeat with state be (10000, 42)\n  when state.left is 0\n    is true then\n      finish with state.right\n    is false then\n      let kept be state.right\n      let callback be function(value of Int) ret Int =\n        return kept+value\n      let chosen be call callback(value: 0)\n      next with (state.left-1, chosen)",
        "Int",
    );
    let config = Config {
        runtime: rava_runtime::Limits {
            frames: 4,
            values: 64,
            ..Default::default()
        },
        heap_bytes: 32768,
        ..Default::default()
    };
    let result = execute(&compile(&source), config).unwrap();
    assert_eq!(result.output, "42\n");
    assert!(result.statistics.maximum_live_values <= 64);
    assert!(result.statistics.maximum_heap_bytes <= 32768);
}
#[test]
fn propagation_crosses_loop_scopes_and_stops_later_work() {
    let source = "def forever() ret Int =\n  return call forever()\ndef main() ret Outcome of Int because String =\n  let result be repeat with state be 0\n    let value as Outcome of Int because String be imperfect with \"missing\"\n    let number be value?\n    finish with number\n  return perfect with call forever()\n";
    assert_eq!(output(source), "imperfect(\"missing\")\n");
}
#[test]
fn reference_instruction_and_register_budgets_are_explicit() {
    let program = compile("def main() ret Int =\n  return call main()\n");
    let err = execute(
        &program,
        Config {
            instructions: 100,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(
        err.failure,
        Failure::Limit(rava_runtime::ResourceLimit::budget(
            "reference instruction",
            100,
            Some(101)
        ))
    );
    assert!(err.location.is_some());
    let program = compile(&main("return 42", "Int"));
    let err = execute(
        &program,
        Config {
            live_registers: 0,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        matches!(err.failure, Failure::Limit(rava_runtime::ResourceLimit { resource: "live registers", maximum: Some(0), observed: Some(n), .. }) if n > 0)
    );
}
#[test]
fn runtime_limits_return_errors_with_core_locations() {
    let program = compile(&main("return 1000000", "Int"));
    let config = Config {
        runtime: rava_runtime::Limits {
            bits: 4,
            ..Default::default()
        },
        ..Default::default()
    };
    let error = execute(&program, config).unwrap_err();
    assert!(matches!(
        error.failure,
        Failure::Runtime(RuntimeError::Limit(_))
    ));
    assert!(error.location.is_some());
    let source = "def grow(value of Int) ret Int =\n  return 1+call grow(value: value+1)\ndef main() ret Int =\n  return call grow(value: 0)\n";
    let error = execute(
        &compile(source),
        Config {
            runtime: rava_runtime::Limits {
                frames: 4,
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(
        error.failure,
        Failure::Runtime(RuntimeError::budget("call frame", 4, Some(5)))
    );
}
#[test]
fn repeated_and_parallel_execution_own_separate_runtimes() {
    let program = compile(&main(
        "let value as Option of Int be present with 42\nreturn value",
        "Option of Int",
    ));
    for _ in 0..10 {
        assert_eq!(
            execute(&program, Config::default()).unwrap().output,
            "present(42)\n"
        );
    }
    std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        for _ in 0..8 {
            jobs.push(scope.spawn(|| execute(&program, Config::default()).unwrap().output));
        }
        for job in jobs {
            assert_eq!(job.join().unwrap(), "present(42)\n");
        }
    });
}
#[test]
fn launch_requirements_are_checked_before_execution() {
    let no_main = compile("def answer() ret Int =\n  return 42\n");
    assert!(matches!(
        execute(&no_main, Config::default()).unwrap_err().failure,
        Failure::Entry(_)
    ));
    let argument = compile("def main(value of Int) ret Int =\n  return value\n");
    assert!(matches!(
        execute(&argument, Config::default()).unwrap_err().failure,
        Failure::Entry(_)
    ));
    let effects = compile("def main() ret Int requires [Console] =\n  return 42\n");
    // Effects are an upper bound; declaring one does not acquire host authority.
    assert_eq!(execute(&effects, Config::default()).unwrap().output, "42\n");
}
fn span() -> Span {
    SourceStore::default()
        .add("core-reference.rava", b"", SourceLimit::default())
        .unwrap()
        .span(0..0)
        .unwrap()
}
#[test]
fn jump_arguments_are_snapshotted_before_loop_parameter_assignment() {
    let span = span();
    let registers = (0..11)
        .map(|i| RegisterInfo {
            ty: if i == 8 { Type::Bool } else { Type::Int },
            span,
            name: None,
        })
        .collect();
    let mut instructions = Vec::new();
    for (i, n) in [40, 2, 3, 0, 1].into_iter().enumerate() {
        instructions.push(Instruction {
            destination: Register(i),
            operation: Operation::Integer {
                radix: 10,
                digits: n.to_string(),
            },
            span,
        });
    }
    let f = Function {
        name: "main".into(),
        span,
        parameters: vec![],
        effects: 0,
        result_type: Type::Int,
        registers,
        blocks: vec![
            Block {
                parameters: vec![],
                instructions,
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    arguments: vec![Register(0), Register(1), Register(2)],
                },
            },
            Block {
                parameters: vec![Register(5), Register(6), Register(7)],
                instructions: vec![Instruction {
                    destination: Register(8),
                    operation: Operation::Compare(Comparison::Greater, Register(7), Register(3)),
                    span,
                }],
                terminator: Terminator::Branch {
                    condition: Register(8),
                    yes: BlockId(2),
                    no: BlockId(3),
                },
            },
            Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(9),
                    operation: Operation::Subtract(Register(7), Register(4)),
                    span,
                }],
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    arguments: vec![Register(6), Register(5), Register(9)],
                },
            },
            Block {
                parameters: vec![],
                instructions: vec![Instruction {
                    destination: Register(10),
                    operation: Operation::Subtract(Register(5), Register(6)),
                    span,
                }],
                terminator: Terminator::Return(Register(10)),
            },
        ],
    };
    assert_eq!(
        execute(&verify(vec![f]).unwrap(), Config::default())
            .unwrap()
            .output,
        "-38\n"
    );
}
#[test]
fn trap_is_a_reference_failure_with_its_block_location() {
    let f = Function {
        name: "main".into(),
        span: span(),
        parameters: vec![],
        effects: 0,
        result_type: Type::Int,
        registers: vec![],
        blocks: vec![Block {
            parameters: vec![],
            instructions: vec![],
            terminator: Terminator::Trap,
        }],
    };
    let error = execute(&verify(vec![f]).unwrap(), Config::default()).unwrap_err();
    assert_eq!(error.failure, Failure::InvalidFunction);
    assert_eq!(error.location.unwrap().block, 0);
}
