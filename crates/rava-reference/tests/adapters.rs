//! Adapter calls in the reference engine (Design 61 sections 3–6): the
//! registered set must match the program's table, results are validated
//! before publication, and faults end the run.
use rava_adapter_sdk::{AdapterFault, AdapterSet, CallContext, Integer, Limits, Value};
use rava_core::{adapters::*, *};
use rava_reference::{Config, Failure, execute};
use rava_runtime::RuntimeError;
use rava_source::{SourceLimit, SourceStore};

const DIGEST: &str = "6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a";

/// Operation 0 adds one; 1 returns a String for an Int; 2 panics; 3 returns
/// an Int larger than its output allowance.
struct TestSet;
impl AdapterSet for TestSet {
    fn digest(&self) -> &'static str {
        DIGEST
    }
    fn limits(&self, adapter: u32, operation: u32) -> Option<Limits> {
        (adapter == 0 && operation < 4).then_some(Limits {
            input_bytes: 64,
            output_bytes: 64,
            value_nodes: 4,
            value_depth: 2,
            ..Limits::default()
        })
    }
    fn call(
        &self,
        _adapter: u32,
        operation: u32,
        arguments: Vec<Value>,
        _context: &mut CallContext<'_>,
    ) -> Result<Value, AdapterFault> {
        let [Value::Int(value)] = arguments.as_slice() else {
            return Err(AdapterFault::implementation("arguments"));
        };
        match operation {
            0 => {
                let mut limbs = value.limbs().to_vec();
                limbs[0] += 1;
                Ok(Value::Int(Integer::from_limbs(false, limbs).unwrap()))
            }
            1 => Ok(Value::String("forty-two".into())),
            2 => panic!("adapter defect"),
            _ => Ok(Value::Int(
                Integer::from_limbs(false, vec![u32::MAX; 64]).unwrap(),
            )),
        }
    }
}
static SET: TestSet = TestSet;

fn program(operation: u32, digest: Option<&str>) -> VerifiedProgram {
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
        result_type: Type::Int,
        effects: 0,
        registers: vec![register(Type::Int), register(Type::Int)],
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
                    operation: Operation::Adapter {
                        adapter: 0,
                        operation,
                        arguments: vec![Register(0)],
                        callbacks: vec![],
                    },
                    span,
                },
            ],
            terminator: Terminator::Return(Register(1)),
        }],
    };
    let program = verify(vec![main]).unwrap();
    match digest {
        None => program,
        Some(digest) => program
            .with_adapters(AdapterTable {
                digest: digest.into(),
                qualification: false,
                adapters: vec![AdapterSignatures {
                    owner: "local:Witness".into(),
                    key: "witness".into(),
                    operations: (0..4)
                        .map(|index| AdapterOperation {
                            key: format!("operation-{index}"),
                            signature: Some(CoreSignature {
                                parameters: vec![("value".into(), Type::Int)],
                                result: Type::Int,
                            }),
                        })
                        .collect(),
                }],
            })
            .unwrap(),
    }
}

fn failure(operation: u32, digest: Option<&str>) -> String {
    rava_runtime::adapters::register(&SET).unwrap();
    match execute(&program(operation, digest), Config::default()) {
        Ok(result) => panic!("expected a failure, got {:?}", result.output),
        Err(error) => match error.failure {
            Failure::Runtime(RuntimeError::Host(error)) => error.to_string(),
            Failure::Runtime(RuntimeError::Verification(error)) => format!("verification: {error}"),
            other => format!("{other:?}"),
        },
    }
}

#[test]
fn a_registered_set_serves_the_program_table() {
    rava_runtime::adapters::register(&SET).unwrap();
    let result = execute(&program(0, Some(DIGEST)), Config::default()).unwrap();
    assert_eq!(result.output, "42\n");
}

#[test]
fn a_program_without_its_table_or_with_another_set_does_not_start() {
    assert!(
        failure(0, None).starts_with("verification:"),
        "{}",
        failure(0, None)
    );
    let other = "7".repeat(64);
    let message = failure(0, Some(&other));
    assert!(
        message.contains("reference runner composed for its native adapters"),
        "{message}"
    );
}

#[test]
fn malformed_results_panics_and_budgets_are_execution_faults() {
    let wrong = failure(1, Some(DIGEST));
    assert!(
        wrong.contains("broke its contract") && wrong.contains("value-kind"),
        "{wrong}"
    );
    let panicked = failure(2, Some(DIGEST));
    assert!(
        panicked.contains("broke its contract") && panicked.contains("panic"),
        "{panicked}"
    );
    let budget = failure(3, Some(DIGEST));
    assert!(budget.contains("adapter output bytes"), "{budget}");
}

#[test]
fn registering_another_set_is_refused() {
    struct Other;
    impl AdapterSet for Other {
        fn digest(&self) -> &'static str {
            "8888888888888888888888888888888888888888888888888888888888888888"
        }
        fn limits(&self, _: u32, _: u32) -> Option<Limits> {
            None
        }
        fn call(
            &self,
            _: u32,
            _: u32,
            _: Vec<Value>,
            _: &mut CallContext<'_>,
        ) -> Result<Value, AdapterFault> {
            Err(AdapterFault::implementation("unused"))
        }
    }
    static OTHER: Other = Other;
    rava_runtime::adapters::register(&SET).unwrap();
    assert!(rava_runtime::adapters::register(&OTHER).is_err());
    assert_eq!(rava_runtime::adapters::registered_digest(), Some(DIGEST));
}
