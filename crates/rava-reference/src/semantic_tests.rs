//! Failure settlement through compiler-generated comparison execution.
use super::*;
use rava_core::concepts::{FunctionOrigin, GeneratedRecipe};
use rava_source::{SourceLimit, SourceStore};
use std::{cell::RefCell, rc::Rc};

type Observer = Box<dyn FnMut(&Operation, &Runtime, &Statistics, FunctionId)>;
thread_local! {
    static OBSERVER: RefCell<Option<Observer>> = RefCell::new(None);
}
pub(super) fn after_instruction(
    operation: &Operation,
    runtime: &Runtime,
    statistics: &Statistics,
    function: FunctionId,
) {
    OBSERVER.with_borrow_mut(|observer| {
        if let Some(observer) = observer {
            observer(operation, runtime, statistics, function);
        }
    });
}
struct Observation;
impl Observation {
    fn install(observer: Observer) -> Self {
        OBSERVER.with_borrow_mut(|slot| {
            assert!(slot.is_none());
            *slot = Some(observer);
        });
        Self
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        OBSERVER.with_borrow_mut(|slot| *slot = None);
    }
}
#[derive(Default)]
struct Entered {
    helpers: Vec<FunctionId>,
    frames: usize,
    values: usize,
    heap_bytes: usize,
    instructions: u64,
}
fn observe(
    entered: Rc<RefCell<Entered>>,
    cancellation: Option<rava_host::transport::Cancellation>,
) -> Observation {
    Observation::install(Box::new(move |operation, runtime, statistics, function| {
        if matches!(operation, Operation::BeginSemanticWork) {
            let mut entered = entered.borrow_mut();
            entered.helpers.push(function);
            entered.frames = entered.frames.max(runtime.frame_count());
            entered.values = entered.values.max(runtime.live_values());
            entered.heap_bytes = entered.heap_bytes.max(runtime.charged_bytes());
            entered.instructions = statistics.instructions;
            if entered.helpers.len() == 2
                && let Some(token) = &cancellation
            {
                token.cancel();
            }
        }
    }))
}
fn program(body: &str) -> VerifiedProgram {
    let text = format!(
        "closed type Token has\n  value of Int\n  supports equality using function token key\ndef token key(from token of Token) ret Int =\n  return {body}\ndef main() ret Bool =\n  let left be Token {{value: 1}}\n  let right be Token {{value: 1}}\n  return [left] == [right]\n"
    );
    let source = SourceStore::default()
        .add("settlement.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
fn entered_nested_helpers(program: &VerifiedProgram, entered: &Entered) {
    assert!(entered.helpers.len() >= 2);
    assert_ne!(entered.helpers[0], entered.helpers[1]);
    for helper in &entered.helpers {
        assert!(matches!(
            program.concepts().unwrap().origin(*helper),
            Some(FunctionOrigin::Generated {
                recipe: GeneratedRecipe::Comparison(_)
            })
        ));
    }
    assert!(entered.frames >= 2);
    assert!(entered.values > 0 && entered.heap_bytes > 0);
    assert!(entered.instructions > 2);
}
fn settled(runtime: &mut Runtime) {
    assert!(matches!(
        runtime.semantic_work_tick(),
        Err(RuntimeError::Internal(
            rava_runtime::checks::Check::SemanticWorkRegionMissing
        ))
    ));
    assert!(matches!(
        runtime.end_semantic_work(),
        Err(RuntimeError::Internal(
            rava_runtime::checks::Check::SemanticWorkRegionMissing
        ))
    ));
}

#[test]
fn generated_nested_comparison_cancellation_settles_at_the_engine_boundary() {
    let program = program("token.value");
    let config = Config {
        tasks: TaskLimits {
            cleanup_steps: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let token = rava_host::transport::Cancellation::default();
    let entered = Rc::new(RefCell::new(Entered::default()));
    let observation = observe(entered.clone(), Some(token.clone()));
    let mut machine =
        prepare_machine(&program, config, rava_host::Host::real(), vec![], &[]).unwrap();
    machine.runtime.set_execution_cancellation(token).unwrap();
    let failure = machine.run().unwrap_err();
    assert_eq!(failure, Failure::Runtime(RuntimeError::TaskCancelled));
    entered_nested_helpers(&program, &entered.borrow());
    assert_eq!(entered.borrow().helpers.len(), 2);
    settled(&mut machine.runtime);
    // Frame entry floors were settled too; the cancelled token remains installed.
    machine.runtime.begin_semantic_work().unwrap();
    machine.runtime.end_semantic_work().unwrap();
    assert!(machine.statistics.maximum_live_registers > 0);
    drop(observation);
}

#[test]
fn generated_key_faults_and_instruction_limits_release_the_complete_work_allowance() {
    for (body, resource_fault) in [
        ("65536 times 65536", true),
        ("call token key(from: token)", false),
    ] {
        let program = program(body);
        let config = Config {
            runtime: Limits {
                bits: 32,
                ..Default::default()
            },
            instructions: 200,
            ..Default::default()
        };
        let entered = Rc::new(RefCell::new(Entered::default()));
        let observation = observe(entered.clone(), None);
        let mut machine =
            prepare_machine(&program, config, rava_host::Host::real(), vec![], &[]).unwrap();
        let failure = machine.run().unwrap_err();
        if resource_fault {
            assert!(
                matches!(failure, Failure::Runtime(RuntimeError::Limit(ref limit))
                if limit.resource == "integer multiplication work bits")
            );
        } else {
            assert!(
                matches!(failure, Failure::Limit(ref limit) if limit.resource == "reference instruction")
            );
        }
        entered_nested_helpers(&program, &entered.borrow());
        settled(&mut machine.runtime);
        machine.runtime.begin_semantic_work().unwrap();
        for _ in 0..rava_core::concepts::registration::MAX_WORK {
            machine.runtime.semantic_work_tick().unwrap();
        }
        assert!(matches!(
            machine.runtime.semantic_work_tick(),
            Err(RuntimeError::Limit(ref limit)) if limit.resource == "semantic comparison work"
        ));
        machine.runtime.end_semantic_work().unwrap();
        settled(&mut machine.runtime);
        drop(observation);
    }
}
