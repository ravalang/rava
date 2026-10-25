//! Bounded, explicit-frame execution of verified Rava core programs.
#![forbid(unsafe_code)]
pub mod checks;
#[cfg(test)]
mod semantic_tests;
pub mod test_execution;
use rava_core::{
    Comparison, Function, FunctionId, Operation, Register, Terminator, Type, VerifiedProgram,
};
pub use rava_runtime::{AudioLimits, Budgets, ImageLimits, ServiceLimits, TaskLimits};
use rava_runtime::{Limits, NO_PAYLOAD, ResourceLimit, Runtime, RuntimeError};

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub tasks: TaskLimits,
    pub audio: rava_runtime::AudioLimits,
    pub images: ImageLimits,
    pub services: ServiceLimits,
    pub runtime: Limits,
    /// Input budgets with host settings (Design 75 decision 5).
    pub budgets: Budgets,
    pub heap_bytes: usize,
    pub instructions: u64,
    pub live_registers: usize,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            tasks: TaskLimits::default(),
            audio: rava_runtime::AudioLimits::default(),
            images: ImageLimits::default(),
            services: ServiceLimits::default(),
            runtime: Limits::default(),
            budgets: Budgets::default(),
            heap_bytes: 64 * 1024 * 1024,
            instructions: 20_000_000,
            live_registers: 1_048_576,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub function: usize,
    pub block: usize,
    pub instruction: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Entry(Box<rava_source::Diagnostic>),
    Limit(ResourceLimit),
    Runtime(RuntimeError),
    InvalidCore(checks::Check),
    InvalidFunction,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceError {
    pub failure: Failure,
    pub location: Option<Location>,
}
impl std::fmt::Display for ReferenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.failure {
            Failure::Entry(diagnostic) => diagnostic.message.fmt(f),
            Failure::InvalidCore(check) => check.description().fmt(f),
            Failure::Limit(limit) => limit.fmt(f),
            Failure::Runtime(error) => error.fmt(f),
            Failure::InvalidFunction => write!(f, "uninitialized function value"),
        }?;
        if let Some(location) = self.location {
            write!(
                f,
                " at function {}, block {}, instruction {}",
                location.function, location.block, location.instruction
            )?;
        }
        Ok(())
    }
}
impl std::error::Error for ReferenceError {}
impl Location {
    pub fn operation(self, program: &VerifiedProgram) -> &'static str {
        let Some(block) = program
            .functions()
            .get(self.function)
            .and_then(|f| f.blocks.get(self.block))
        else {
            return "program launch";
        };
        block.instructions.get(self.instruction).map_or_else(
            || match block.terminator {
                Terminator::Return(_) => "return",
                Terminator::TailCall { .. } => "tail call",
                Terminator::Trap => "function dispatch",
                _ => "continue execution",
            },
            |i| i.operation.diagnostic_name(),
        )
    }
    pub fn source_span(self, program: &VerifiedProgram) -> Option<rava_source::Span> {
        let function = program.functions().get(self.function)?;
        Some(
            function
                .blocks
                .get(self.block)
                .and_then(|b| b.instructions.get(self.instruction))
                .map_or(function.span, |i| i.span),
        )
    }
}
impl ReferenceError {
    pub fn diagnostic(&self, program: &VerifiedProgram) -> rava_source::Diagnostic {
        use rava_runtime::diagnostics::Origin;

        let source_origin = if let Failure::Runtime(error) = &self.failure {
            match error.origin() {
                Some(Origin::Source { span, .. }) => Some(span),
                _ => None,
            }
        } else {
            None
        };
        let span = source_origin.or_else(|| self.location.and_then(|l| l.source_span(program)));
        let operation = match &self.failure {
            Failure::Runtime(error) => match error.origin() {
                Some(Origin::Source { operation, .. }) => operation,
                _ => self
                    .location
                    .map_or("program launch", |l| l.operation(program)),
            },
            _ => self
                .location
                .map_or("program launch", |l| l.operation(program)),
        };
        let mut diagnostic = match &self.failure {
            Failure::Runtime(error) => error.diagnostic("E_RUNTIME", operation),
            Failure::Limit(name) => RuntimeError::Limit(*name).diagnostic("E_LIMIT", operation),
            Failure::InvalidFunction => {
                RuntimeError::UninitializedFunction.diagnostic("E_RUNTIME", operation)
            }
            Failure::Entry(diagnostic) => diagnostic.as_ref().clone(),
            Failure::InvalidCore(check) => check.diagnostic(operation),
        };
        if let Some(span) = span {
            diagnostic.labels.push(rava_source::Label {
                span,
                message: String::new(),
                primary: true,
            });
            if let Some(explanation) = &mut diagnostic.explanation {
                for fact in &mut explanation.facts {
                    fact.origin = Some(span);
                }
            }
        }
        diagnostic
    }
}
impl From<RuntimeError> for Failure {
    fn from(value: RuntimeError) -> Self {
        Self::Runtime(value)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Statistics {
    pub instructions: u64,
    pub maximum_call_frames: usize,
    pub maximum_allocation_frames: usize,
    pub maximum_live_values: usize,
    pub maximum_heap_bytes: usize,
    pub maximum_live_registers: usize,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Execution {
    pub output: String,
    pub exit_status: u8,
    pub statistics: Statistics,
}

struct Frame {
    function: FunctionId,
    registers: Vec<Option<u64>>,
    block: usize,
    instruction: usize,
    scopes: usize,
    destination: Option<Register>,
}
struct Machine<'a> {
    program: &'a VerifiedProgram,
    runtime: Runtime,
    config: Config,
    stack: Vec<Frame>,
    register_count: usize,
    statistics: Statistics,
    location: Option<Location>,
    input: Vec<Vec<u8>>,
    /// Stack depths where nested evaluations (adapter callbacks) return.
    nested: Vec<usize>,
    /// Whether each function is the program's own rather than the bundled library's.
    own: Vec<bool>,
}
fn invalid(check: checks::Check) -> Failure {
    Failure::InvalidCore(check)
}

/// Reference callbacks: each runs the closure's dispatch function in the
/// machine and copies its result for the adapter.
struct ReferenceInvoker<'m, 'a> {
    machine: &'m mut Machine<'a>,
    callbacks: &'m [rava_runtime::adapters::CallbackEntry],
    limits: rava_adapter_sdk::Limits,
    cancellation: &'m rava_host::transport::Cancellation,
    failure: Option<Failure>,
}
impl rava_adapter_sdk::CallbackInvoker for ReferenceInvoker<'_, '_> {
    fn invoke(
        &mut self,
        slot: u32,
        depth: u64,
        arguments: Vec<rava_adapter_sdk::Value>,
    ) -> Result<rava_adapter_sdk::Value, rava_adapter_sdk::AdapterFault> {
        rava_runtime::adapters::in_callback(depth, || self.run(slot, arguments))
    }
    fn cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }
}
impl ReferenceInvoker<'_, '_> {
    fn run(
        &mut self,
        slot: u32,
        arguments: Vec<rava_adapter_sdk::Value>,
    ) -> Result<rava_adapter_sdk::Value, rava_adapter_sdk::AdapterFault> {
        let entry = self.callbacks.get(slot as usize).ok_or(
            rava_adapter_sdk::AdapterFault::implementation("stale-callback"),
        )?;
        let handles =
            self.machine
                .runtime
                .adapter_callback_arguments(&self.limits, entry, arguments)?;
        match self
            .machine
            .call_nested(FunctionId(entry.function as usize), &handles)
        {
            Ok((value, _)) => {
                self.machine
                    .runtime
                    .adapter_callback_result(&self.limits, entry, value)
            }
            Err(failure) => {
                self.failure = Some(failure);
                Err(rava_adapter_sdk::AdapterFault::Cancelled)
            }
        }
    }
}

/// Execute a pure, zero-argument `main` and render its result.
pub fn execute(program: &VerifiedProgram, config: Config) -> Result<Execution, ReferenceError> {
    let host = rava_runtime::program_host(program).map_err(|e| ReferenceError {
        failure: Failure::Runtime(e),
        location: None,
    })?;
    execute_with_host(program, config, host, vec![])
}
pub fn execute_with_requests(
    program: &VerifiedProgram,
    config: Config,
    requests: Vec<rava_host::Request>,
) -> Result<Execution, ReferenceError> {
    execute_with_requests_and_arguments(program, config, requests, &[])
}
pub fn execute_with_requests_and_arguments(
    program: &VerifiedProgram,
    config: Config,
    requests: Vec<rava_host::Request>,
    input: &[Vec<u8>],
) -> Result<Execution, ReferenceError> {
    execute_with_selections_and_arguments(program, config, requests.into(), input)
}
/// Execute `main` with grants installed from launch selections, environment
/// snapshots included, in capability-parameter order.
pub fn execute_with_selections_and_arguments(
    program: &VerifiedProgram,
    config: Config,
    launch: rava_host::LaunchSelections,
    input: &[Vec<u8>],
) -> Result<Execution, ReferenceError> {
    let selected = program.selected_entry().map_err(|d| ReferenceError {
        failure: Failure::Entry(Box::new(d)),
        location: None,
    })?;
    rava_runtime::arguments::validate_launch_input(input).map_err(|e| ReferenceError {
        failure: Failure::Runtime(RuntimeError::Launch(Box::new(e))),
        location: None,
    })?;
    if !input.is_empty()
        && !selected
            .parameters
            .iter()
            .any(|p| p.source == rava_core::entry::Input::Arguments)
    {
        return Err(ReferenceError {
            failure: Failure::Runtime(RuntimeError::Launch(Box::new(
                rava_runtime::arguments::ArgumentLaunchError::UnexpectedInput {
                    count: input.len(),
                },
            ))),
            location: None,
        });
    }
    let mut host = rava_runtime::program_host(program).map_err(|e| ReferenceError {
        failure: Failure::Runtime(e),
        location: None,
    })?;
    let grants = host
        .install_selections(launch)
        .map_err(|e| ReferenceError {
            failure: Failure::Runtime(rava_runtime::RuntimeError::Host(e)),
            location: None,
        })?;
    execute_with_host_and_arguments(program, config, host, grants, input)
}
pub fn execute_with_host(
    program: &VerifiedProgram,
    config: Config,
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
) -> Result<Execution, ReferenceError> {
    execute_with_host_and_arguments(program, config, host, grants, &[])
}
pub fn execute_with_host_and_arguments(
    program: &VerifiedProgram,
    config: Config,
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
    input: &[Vec<u8>],
) -> Result<Execution, ReferenceError> {
    let mut machine = prepare_machine(program, config, host, grants, input)?;
    machine.run().map_err(|failure| ReferenceError {
        failure,
        location: machine.location,
    })
}
fn prepare_machine<'a>(
    program: &'a VerifiedProgram,
    config: Config,
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
    input: &[Vec<u8>],
) -> Result<Machine<'a>, ReferenceError> {
    let input =
        rava_runtime::arguments::snapshot_launch_input(input).map_err(|e| ReferenceError {
            failure: Failure::Runtime(e),
            location: None,
        })?;
    // Design 61: the reference runner checks the composed adapter set before
    // evaluation; a program calling adapters needs the matching runner.
    program.check_adapter_calls().map_err(|e| ReferenceError {
        failure: Failure::Runtime(RuntimeError::Verification(Box::new(e))),
        location: None,
    })?;
    if let Some(table) = program.adapters()
        && rava_runtime::adapters::registered_digest() != Some(table.digest.as_str())
    {
        return Err(ReferenceError {
            failure: Failure::Runtime(RuntimeError::Host(rava_host::HostError::internal(
                "start the reference runner",
                "this program needs the reference runner composed for its native adapters",
            ))),
            location: None,
        });
    }
    let mut machine = Machine {
        program,
        runtime: Runtime::with_heap_budget(config.runtime, config.heap_bytes)
            .with_task_limits(config.tasks)
            .with_budgets(config.budgets)
            .with_program_sources(program.sources().to_vec()),
        config,
        stack: Vec::new(),
        register_count: 0,
        statistics: Statistics::default(),
        location: None,
        input,
        nested: Vec::new(),
        own: program
            .functions()
            .iter()
            .map(|function| !program.is_bundled(function.span))
            .collect(),
    };
    machine
        .runtime
        .set_image_limits(config.images)
        .and_then(|()| machine.runtime.set_audio_limits(config.audio))
        .map_err(|e| ReferenceError {
            failure: Failure::Runtime(e),
            location: None,
        })?;
    machine
        .runtime
        .set_service_limits(config.services)
        .map_err(|e| ReferenceError {
            failure: Failure::Runtime(e),
            location: None,
        })?;
    machine
        .runtime
        .install_host(host, grants)
        .map_err(|e| ReferenceError {
            failure: Failure::Runtime(e),
            location: None,
        })?;
    Ok(machine)
}

impl Machine<'_> {
    fn initialize(&mut self) -> Result<(), Failure> {
        for (id, record) in self.program.records().iter().enumerate() {
            let kind = Type::Record(rava_core::RecordId(id)).native_kind();
            self.runtime.schema_begin(kind, record.fields.len())?;
            for ch in record.name.chars() {
                self.runtime.schema_name(kind, None, ch as u32)?;
            }
            for (field_id, field) in record.fields.iter().enumerate() {
                self.runtime
                    .schema_field(kind, field_id, field.ty.native_kind())?;
                for ch in field.name.chars() {
                    self.runtime.schema_name(kind, Some(field_id), ch as u32)?;
                }
            }
        }
        for (id, variant) in self.program.variants().iter().enumerate() {
            let kind = Type::Variant(rava_core::VariantId(id)).native_kind();
            self.runtime
                .variant_schema_begin(kind, variant.cases.len())?;
            for ch in variant.name.chars() {
                self.runtime.variant_schema_name(kind, None, ch as u32)?;
            }
            for (case_id, case) in variant.cases.iter().enumerate() {
                self.runtime.variant_schema_case(
                    kind,
                    case_id,
                    case.payload.map_or(NO_PAYLOAD, Type::native_kind),
                )?;
                for ch in case.name.chars() {
                    self.runtime
                        .variant_schema_name(kind, Some(case_id), ch as u32)?;
                }
            }
        }
        for meta in self.program.metadata() {
            let kind = meta.ty.native_kind();
            self.runtime.type_role(kind, meta.role as u32)?;
            if let Some(nominal) = &meta.nominal {
                self.runtime.type_nominal(kind, nominal.clone())?;
            }
            if let Some(form) = &meta.form {
                self.runtime
                    .type_form(kind, form.clone(), meta.rule_public)?;
            }
            for ch in meta.display_name.chars() {
                self.runtime.type_label(kind, ch as u32)?;
            }
        }
        for rule in self.program.rules() {
            self.runtime.type_rule(rule.clone())?;
        }
        if let Some(registration) = self.program.semantic_registration() {
            self.runtime.register_semantics(registration)?;
        }
        self.runtime.seal_schemas()?;
        Ok(())
    }
    fn sample(&mut self) {
        self.statistics.maximum_call_frames =
            self.statistics.maximum_call_frames.max(self.stack.len());
        self.statistics.maximum_allocation_frames = self
            .statistics
            .maximum_allocation_frames
            .max(self.runtime.frame_count());
        self.statistics.maximum_live_values = self
            .statistics
            .maximum_live_values
            .max(self.runtime.live_values());
        self.statistics.maximum_heap_bytes = self
            .statistics
            .maximum_heap_bytes
            .max(self.runtime.charged_bytes());
        self.statistics.maximum_live_registers = self
            .statistics
            .maximum_live_registers
            .max(self.register_count);
    }
    fn new_frame(
        &mut self,
        function: FunctionId,
        arguments: &[u64],
        destination: Option<Register>,
    ) -> Result<(), Failure> {
        let f = self
            .program
            .functions()
            .get(function.0)
            .ok_or_else(|| invalid(checks::Check::UnknownFunctionIdentity))?;
        if f.parameters.len() != arguments.len() {
            return Err(invalid(checks::Check::CallArgumentCountMismatch));
        }
        let count = self
            .register_count
            .checked_add(f.registers.len())
            .ok_or(Failure::Limit(ResourceLimit::budget(
                "live registers",
                self.config.live_registers as u64,
                None,
            )))?;
        if count > self.config.live_registers {
            return Err(Failure::Limit(ResourceLimit::budget(
                "live registers",
                self.config.live_registers as u64,
                Some(count as u64),
            )));
        }
        let mut registers = Vec::new();
        registers
            .try_reserve_exact(f.registers.len())
            .map_err(|_| {
                Failure::Limit(ResourceLimit::allocation(
                    "register slots",
                    Some(f.registers.len() as u64),
                ))
            })?;
        registers.resize(f.registers.len(), None);
        for (p, value) in f.parameters.iter().zip(arguments) {
            *registers
                .get_mut(p.register.0)
                .ok_or_else(|| invalid(checks::Check::ParameterRegisterIndex))? = Some(*value);
        }
        self.stack
            .try_reserve(1)
            .map_err(|_| Failure::Limit(ResourceLimit::allocation("call frames", Some(1))))?;
        self.runtime.enter()?;
        self.runtime.live_enter()?;
        self.runtime.effect_enter(f.effects)?;
        for (p, v) in f.parameters.iter().zip(arguments) {
            self.runtime
                .live_set(p.register.0, *v, p.ty.native_kind())?;
        }
        self.register_count = count;
        self.stack.push(Frame {
            function,
            registers,
            block: 0,
            instruction: 0,
            scopes: 0,
            destination,
        });
        self.sample();
        Ok(())
    }
    fn read(&self, frame: usize, register: Register) -> Result<u64, Failure> {
        self.stack
            .get(frame)
            .and_then(|f| f.registers.get(register.0))
            .copied()
            .flatten()
            .ok_or_else(|| invalid(checks::Check::ReadOfAnUnavailableCoreRegister))
    }
    fn write(&mut self, frame: usize, register: Register, value: u64) -> Result<(), Failure> {
        let function = self
            .stack
            .get(frame)
            .ok_or_else(|| invalid(checks::Check::RootFrame))?
            .function;
        let kind = self.program.functions()[function.0].registers[register.0]
            .ty
            .native_kind();
        self.runtime.live_set(register.0, value, kind)?;
        *self
            .stack
            .get_mut(frame)
            .and_then(|f| f.registers.get_mut(register.0))
            .ok_or_else(|| invalid(checks::Check::DestinationRegisterIndex))? = Some(value);
        Ok(())
    }
    fn values(&self, frame: usize, registers: &[Register]) -> Result<Vec<u64>, Failure> {
        let mut values = Vec::new();
        values.try_reserve_exact(registers.len()).map_err(|_| {
            Failure::Limit(ResourceLimit::allocation(
                "argument slots",
                Some(registers.len() as u64),
            ))
        })?;
        for r in registers {
            values.push(self.read(frame, *r)?);
        }
        Ok(values)
    }
    fn literal(&mut self, radix: u32, digits: &str) -> Result<u64, Failure> {
        let value = self.runtime.start_integer()?;
        for ch in digits.chars() {
            self.runtime.digit(
                value,
                radix,
                ch.to_digit(radix)
                    .ok_or_else(|| invalid(checks::Check::InvalidVerifiedIntegerDigit))?,
            )?;
        }
        self.runtime.seal_integer(value)?;
        Ok(value)
    }
    fn compare(
        &mut self,
        comparison: Comparison,
        a: u64,
        b: u64,
        ty: Type,
    ) -> Result<u64, Failure> {
        let order = match ty {
            Type::Int => self.runtime.compare(a, b)?,
            Type::Number => self.runtime.number_compare(a, b)?,
            Type::String => self.runtime.string_compare(a, b)?,
            Type::Bool | Type::Unit => match a.cmp(&b) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            },
            Type::Record(_) | Type::Variant(_)
                if matches!(comparison, Comparison::Equal | Comparison::Unequal) =>
            {
                let same = self.runtime.record_equal(a, b)?;
                return Ok(u64::from(if comparison == Comparison::Equal {
                    same
                } else {
                    !same
                }));
            }
            Type::Variant(_) => self.runtime.variant_compare(a, b)?,
            Type::Record(_) => return Err(invalid(checks::Check::OrderedComparisonOfARecord)),
        };
        Ok(u64::from(match comparison {
            Comparison::Equal => order == 0,
            Comparison::Unequal => order != 0,
            Comparison::Less => order < 0,
            Comparison::LessEqual => order <= 0,
            Comparison::Greater => order > 0,
            Comparison::GreaterEqual => order >= 0,
        }))
    }
    fn operation(
        &mut self,
        index: usize,
        f: &Function,
        operation: &Operation,
        result_type: Type,
    ) -> Result<u64, Failure> {
        Ok(match operation {
            Operation::BeginSemanticWork => {
                self.runtime.begin_semantic_work()?;
                0
            }
            Operation::SemanticWorkTick => {
                self.runtime.semantic_work_tick()?;
                0
            }
            Operation::EndSemanticWork => {
                self.runtime.end_semantic_work()?;
                0
            }
            Operation::Tasks {
                function,
                arguments,
                until_imperfect,
            } => {
                let program = self.program;
                let config = self.config;
                let dispatcher = *function;
                let args = arguments
                    .iter()
                    .map(|r| Ok((self.read(index, *r)?, f.registers[r.0].ty.native_kind())))
                    .collect::<Result<Vec<_>, Failure>>()?;
                let call = rava_runtime::tasks::TaskCall {
                    arguments: args
                        .try_into()
                        .map_err(|_| invalid(checks::Check::TaskArgumentCount))?,
                    output: result_type.native_kind(),
                    callback_result: program.functions()[dispatcher.0].result_type.native_kind(),
                    until_imperfect: *until_imperfect,
                };
                let own = self.own.clone();
                self.runtime.run_task_batch(call, |runtime, closure| {
                    let mut machine = Machine {
                        program,
                        config,
                        runtime: std::mem::take(runtime)
                            .with_program_sources(program.sources().to_vec()),
                        stack: vec![],
                        register_count: 0,
                        statistics: Statistics::default(),
                        location: None,
                        input: Vec::new(),
                        nested: Vec::new(),
                        own: own.clone(),
                    };
                    let result = (|| {
                        machine.new_frame(dispatcher, &[closure], None)?;
                        machine.evaluate_frames().map(|(value, _)| value)
                    })();
                    *runtime = machine.runtime;
                    result.map_err(|failure| {
                        let error = match failure {
                            Failure::Runtime(error) => error,
                            Failure::Limit(name) => RuntimeError::Limit(name),
                            Failure::InvalidFunction => RuntimeError::UninitializedFunction,
                            _ => RuntimeError::Internal(
                                rava_runtime::checks::Check::TaskReferenceExecutionFailed,
                            ),
                        };
                        if let Some(location) = machine.location
                            && let Some(span) = location.source_span(program)
                        {
                            error.at(rava_runtime::diagnostics::Origin::Source {
                                span,
                                operation: location.operation(program),
                            })
                        } else {
                            error
                        }
                    })
                })?
            }
            Operation::HttpServe {
                function,
                arguments,
            } => {
                let program = self.program;
                let config = self.config;
                let dispatcher = *function;
                let args = arguments
                    .iter()
                    .map(|r| Ok((self.read(index, *r)?, f.registers[r.0].ty.native_kind())))
                    .collect::<Result<Vec<_>, Failure>>()?;
                let callee = &program.functions()[dispatcher.0];
                let call = rava_runtime::ServeCall {
                    arguments: args
                        .try_into()
                        .map_err(|_| invalid(checks::Check::TaskArgumentCount))?,
                    output: result_type.native_kind(),
                    closure: callee.parameters[0].ty.native_kind(),
                    request: callee.parameters[1].ty.native_kind(),
                    context: callee.parameters[2].ty.native_kind(),
                    effects: callee.effects,
                    callback_result: callee.result_type.native_kind(),
                };
                let own = self.own.clone();
                self.runtime
                    .serve_http(call, |runtime, closure, request, context| {
                        let mut machine = Machine {
                            program,
                            config,
                            runtime: std::mem::take(runtime)
                                .with_program_sources(program.sources().to_vec()),
                            stack: vec![],
                            register_count: 0,
                            statistics: Statistics::default(),
                            location: None,
                            input: Vec::new(),
                            nested: Vec::new(),
                            own: own.clone(),
                        };
                        let result = (|| {
                            machine.new_frame(dispatcher, &[closure, request, context], None)?;
                            machine.evaluate_frames().map(|(value, _)| value)
                        })();
                        *runtime = machine.runtime;
                        result.map_err(|failure| match failure {
                            Failure::Runtime(error) => error,
                            Failure::Limit(name) => RuntimeError::Limit(name),
                            Failure::InvalidFunction => RuntimeError::UninitializedFunction,
                            _ => RuntimeError::Internal(
                                rava_runtime::checks::Check::TaskReferenceExecutionFailed,
                            ),
                        })
                    })?
            }
            Operation::Workers {
                function,
                arguments,
            } => {
                let program = self.program;
                let config = self.config;
                let dispatcher = *function;
                let args = arguments
                    .iter()
                    .map(|r| Ok((self.read(index, *r)?, f.registers[r.0].ty.native_kind())))
                    .collect::<Result<Vec<_>, Failure>>()?;
                let callee = &program.functions()[dispatcher.0];
                let call = rava_runtime::WorkersCall {
                    arguments: args
                        .try_into()
                        .map_err(|_| invalid(checks::Check::TaskArgumentCount))?,
                    output: result_type.native_kind(),
                    closure: callee.parameters[0].ty.native_kind(),
                    ports: callee.parameters[1].ty.native_kind(),
                    callback_result: callee.result_type.native_kind(),
                };
                let own = self.own.clone();
                self.runtime.run_workers(call, |runtime, closure, ports| {
                    let mut machine = Machine {
                        program,
                        config,
                        runtime: std::mem::take(runtime)
                            .with_program_sources(program.sources().to_vec()),
                        stack: vec![],
                        register_count: 0,
                        statistics: Statistics::default(),
                        location: None,
                        input: Vec::new(),
                        nested: Vec::new(),
                        own: own.clone(),
                    };
                    let result = (|| {
                        machine.new_frame(dispatcher, &[closure, ports], None)?;
                        machine.evaluate_frames().map(|(value, _)| value)
                    })();
                    *runtime = machine.runtime;
                    result.map_err(|failure| match failure {
                        Failure::Runtime(error) => error,
                        Failure::Limit(name) => RuntimeError::Limit(name),
                        Failure::InvalidFunction => RuntimeError::UninitializedFunction,
                        _ => RuntimeError::Internal(
                            rava_runtime::checks::Check::TaskReferenceExecutionFailed,
                        ),
                    })
                })?
            }
            Operation::Collection {
                operation,
                arguments,
            } => {
                let args = arguments
                    .iter()
                    .map(|r| Ok((self.read(index, *r)?, f.registers[r.0].ty.native_kind())))
                    .collect::<Result<Vec<_>, Failure>>()?;
                self.runtime
                    .collection(*operation as u32, &args, result_type.native_kind())?
            }
            Operation::Adapter {
                adapter,
                operation,
                arguments,
                callbacks,
            } => {
                let args = arguments
                    .iter()
                    .map(|r| Ok((self.read(index, *r)?, f.registers[r.0].ty.native_kind())))
                    .collect::<Result<Vec<_>, Failure>>()?;
                self.adapter(
                    *adapter,
                    *operation,
                    &args,
                    callbacks,
                    result_type.native_kind(),
                )?
            }

            Operation::Integer { radix, digits } => self.literal(*radix, digits)?,
            Operation::Number {
                numerator,
                denominator,
            } => {
                let (negative, digits) = numerator
                    .strip_prefix('-')
                    .map_or((false, numerator.as_str()), |n| (true, n));
                let mut n = self.literal(10, digits)?;
                if negative {
                    n = self.runtime.negate(n)?;
                }
                let d = self.literal(10, denominator)?;
                self.runtime.number_new(n, d)?
            }
            Operation::String(text) => {
                let value = self.runtime.start_string()?;
                for ch in text.chars() {
                    self.runtime.string_push(value, ch as u32)?;
                }
                self.runtime.seal_string(value)?
            }
            Operation::Bool(value) => u64::from(*value),
            Operation::Unit => 0,
            Operation::AsNumber(r) => {
                let value = self.read(index, *r)?;
                self.runtime.as_number(value)?
            }
            Operation::Not(r) => {
                let value = self.read(index, *r)?;
                if value > 1 {
                    return Err(invalid(checks::Check::InvalidBoolValue));
                }
                1 - value
            }
            Operation::Negate(r) => {
                let value = self.read(index, *r)?;
                match f.registers[r.0].ty {
                    Type::Int => self.runtime.negate(value)?,
                    Type::Number => self.runtime.number_negate(value)?,
                    _ => return Err(invalid(checks::Check::InvalidNegationType)),
                }
            }
            Operation::Concatenate(a, b) => {
                let a = self.read(index, *a)?;
                let b = self.read(index, *b)?;
                self.runtime.concatenate(a, b)?
            }
            Operation::Add(a, b)
            | Operation::Subtract(a, b)
            | Operation::Multiply(a, b)
            | Operation::Divide(a, b) => {
                let ty = f.registers[a.0].ty;
                let a = self.read(index, *a)?;
                let b = self.read(index, *b)?;
                match (operation, ty) {
                    (Operation::Add(..), Type::Int) => self.runtime.add(a, b)?,
                    (Operation::Add(..), Type::Number) => self.runtime.number_add(a, b)?,
                    (Operation::Subtract(..), Type::Int) => self.runtime.subtract(a, b)?,
                    (Operation::Subtract(..), Type::Number) => {
                        self.runtime.number_subtract(a, b)?
                    }
                    (Operation::Multiply(..), Type::Int) => self.runtime.multiply(a, b)?,
                    (Operation::Multiply(..), Type::Number) => {
                        self.runtime.number_multiply(a, b)?
                    }
                    (Operation::Divide(..), Type::Int | Type::Number) => {
                        self.runtime.exact_divide(a, b, ty.native_kind())?
                    }
                    _ => return Err(invalid(checks::Check::InvalidArithmeticType)),
                }
            }
            Operation::Compare(op, a, b) => {
                let left = self.read(index, *a)?;
                let right = self.read(index, *b)?;
                self.compare(*op, left, right, f.registers[a.0].ty)?
            }
            Operation::ConstructRecord { record, fields } => {
                let kind = Type::Record(*record).native_kind();
                let value = self.runtime.start_record(kind)?;
                for (field, register) in fields.iter().enumerate() {
                    let item = self.read(index, *register)?;
                    self.runtime.record_set(
                        value,
                        field,
                        item,
                        f.registers[register.0].ty.native_kind(),
                    )?;
                }
                self.runtime.seal_record(value)?
            }
            Operation::ProjectField {
                value,
                record,
                field,
            } => {
                let value = self.read(index, *value)?;
                let ty = self.program.records()[record.0].fields[*field].ty;
                self.runtime.project_record(
                    value,
                    Type::Record(*record).native_kind(),
                    *field,
                    ty.native_kind(),
                )?
            }
            Operation::ConstructVariant {
                variant,
                case,
                payload,
            } => {
                let (value, kind) = if let Some(register) = payload {
                    (
                        self.read(index, *register)?,
                        f.registers[register.0].ty.native_kind(),
                    )
                } else {
                    (0, NO_PAYLOAD)
                };
                self.runtime.new_variant(
                    Type::Variant(*variant).native_kind(),
                    *case,
                    value,
                    kind,
                )?
            }
            Operation::IsCase {
                value,
                variant,
                case,
            } => {
                let value = self.read(index, *value)?;
                u64::from(self.runtime.is_variant_case(
                    value,
                    Type::Variant(*variant).native_kind(),
                    *case,
                )?)
            }
            Operation::VariantPayload {
                value,
                variant,
                case,
            } => {
                let value = self.read(index, *value)?;
                let ty = self.program.variants()[variant.0].cases[*case]
                    .payload
                    .ok_or_else(|| invalid(checks::Check::NullaryPayloadRead))?;
                self.runtime.variant_payload(
                    value,
                    Type::Variant(*variant).native_kind(),
                    *case,
                    ty.native_kind(),
                )?
            }
            Operation::BeginScope => {
                self.runtime.enter()?;
                self.stack[index].scopes += 1;
                0
            }
            Operation::RenewScope(register) => {
                let value = self.read(index, *register)?;
                self.runtime
                    .renew(value, f.registers[register.0].ty.native_kind())?
            }
            Operation::EndScope(register) => {
                if self.stack[index].scopes == 0 {
                    return Err(invalid(checks::Check::ScopeExitBeyondFunctionFrame));
                }
                let value = self.read(index, *register)?;
                let result = self
                    .runtime
                    .leave(value, f.registers[register.0].ty.native_kind())?;
                self.stack[index].scopes -= 1;
                result
            }
            Operation::Call { .. } => {
                return Err(invalid(checks::Check::CallReachedScalarInstructionDispatch));
            }
        })
    }
    /// Run one function to completion from inside an instruction, as an
    /// adapter callback does, and return its value.
    fn call_nested(
        &mut self,
        function: FunctionId,
        arguments: &[u64],
    ) -> Result<(u64, u32), Failure> {
        self.nested.push(self.stack.len());
        let result = self
            .new_frame(function, arguments, None)
            .and_then(|()| self.evaluate_frames_inner());
        self.nested.pop();
        result
    }
    /// One adapter call (Design 61 sections 3 and 5): copy the arguments,
    /// call the registered set with this machine running scoped callbacks,
    /// then publish the validated result. A Rava fault inside a callback is
    /// the call's primary failure.
    fn adapter(
        &mut self,
        adapter: u32,
        operation: u32,
        arguments: &[(u64, u32)],
        callbacks: &[rava_core::adapters::AdapterCallback],
        out: u32,
    ) -> Result<u64, Failure> {
        let program = self.program;
        let entries = callbacks
            .iter()
            .map(|callback| {
                let dispatch = program
                    .functions()
                    .get(callback.function.0)
                    .ok_or_else(|| invalid(checks::Check::UnknownFunctionIdentity))?;
                Ok((
                    callback.argument as usize,
                    rava_runtime::adapters::CallbackEntry {
                        closure: 0,
                        kind: 0,
                        function: callback.function.0 as u32,
                        parameters: dispatch
                            .parameters
                            .iter()
                            .skip(1)
                            .map(|p| p.ty.native_kind())
                            .collect(),
                        result: dispatch.result_type.native_kind(),
                    },
                ))
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        let prepared = self
            .runtime
            .adapter_prepare(adapter, operation, arguments, entries)?;
        let set = rava_runtime::adapters::registered_set()
            .ok_or_else(|| invalid(checks::Check::UnknownFunctionIdentity))?;
        let limits = prepared.limits;
        let values = prepared.values.clone();
        let callbacks = prepared.callbacks.clone();
        let cancellation = prepared.cancellation.clone();
        let mut invoker = ReferenceInvoker {
            machine: self,
            callbacks: &callbacks,
            limits,
            cancellation: &cancellation,
            failure: None,
        };
        let result =
            {
                let mut context = rava_adapter_sdk::CallContext::new(
                    limits,
                    rava_runtime::adapters::next_generation(),
                    Some(&mut invoker),
                )
                .with_callback_depth(rava_runtime::adapters::callback_depth());
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    set.call(adapter, operation, values, &mut context)
                }));
                context.settle(outcome.unwrap_or_else(|_| {
                    Err(rava_adapter_sdk::AdapterFault::implementation("panic"))
                }))
            };
        if let Some(failure) = invoker.failure.take() {
            return Err(failure);
        }
        Ok(self.runtime.adapter_publish(prepared, result, out)?)
    }
    fn evaluate_entry(&mut self) -> Result<(u64, u32), Failure> {
        let selected = self
            .program
            .selected_entry()
            .map_err(|d| Failure::Entry(Box::new(d)))?;
        let entry = selected.function;
        let main = &self.program.functions()[entry.0];
        if !self.input.is_empty()
            && !selected
                .parameters
                .iter()
                .any(|p| p.source == rava_core::entry::Input::Arguments)
        {
            return Err(RuntimeError::Launch(Box::new(
                rava_runtime::arguments::ArgumentLaunchError::UnexpectedInput {
                    count: self.input.len(),
                },
            ))
            .into());
        }
        self.initialize()?;
        let parameters = main
            .parameters
            .iter()
            .map(|p| (p.label.clone(), p.ty.native_kind()))
            .collect::<Vec<_>>();
        let arguments = self.runtime.entry_arguments(&parameters, &self.input)?;
        self.new_frame(entry, &arguments, None)?;
        self.evaluate_frames()
    }
    fn run(&mut self) -> Result<Execution, Failure> {
        let (value, kind) = self.evaluate_entry()?;
        let output = self.runtime.finish(value, kind)?;
        self.sample();
        Ok(Execution {
            output,
            exit_status: self.runtime.application_exit_status(),
            statistics: self.statistics.clone(),
        })
    }
    fn evaluate_frames(&mut self) -> Result<(u64, u32), Failure> {
        let result = self.evaluate_frames_inner();
        if result.is_err() {
            self.runtime.settle_semantic_work();
        }
        result
    }
    fn evaluate_frames_inner(&mut self) -> Result<(u64, u32), Failure> {
        loop {
            if self.statistics.instructions >= self.config.instructions {
                return Err(Failure::Limit(ResourceLimit::budget(
                    "reference instruction",
                    self.config.instructions,
                    self.statistics.instructions.checked_add(1),
                )));
            }
            self.statistics.instructions += 1;
            let index = self
                .stack
                .len()
                .checked_sub(1)
                .ok_or_else(|| invalid(checks::Check::EmptyExecutionStack))?;
            let (id, block, position) = {
                let current = &self.stack[index];
                (current.function, current.block, current.instruction)
            };
            if position == 0 {
                self.runtime.task_checkpoint()?;
            }
            self.location = Some(Location {
                function: id.0,
                block,
                instruction: position,
            });
            let program = self.program;
            let f = program
                .functions()
                .get(id.0)
                .ok_or_else(|| invalid(checks::Check::FunctionIndex))?;
            let b = f
                .blocks
                .get(block)
                .ok_or_else(|| invalid(checks::Check::BlockIndex))?;
            if let Some(instruction) = b.instructions.get(position) {
                self.stack[index].instruction += 1;
                // The program's own call into the bundled library names where a failure it
                // leads to came from.
                if let Operation::Call { function, .. } = &instruction.operation
                    && self.own.get(id.0).copied().unwrap_or(false)
                    && !self.own.get(function.0).copied().unwrap_or(true)
                {
                    self.runtime.at_program_span(instruction.span);
                }
                if let Operation::Call {
                    function,
                    arguments,
                } = &instruction.operation
                {
                    let values = self.values(index, arguments)?;
                    if let Some(construction) = program.closure_construction(*function) {
                        let (payload, payload_kind) = if let Some(record) = construction.environment
                        {
                            let kind = Type::Record(record).native_kind();
                            let payload = self.runtime.start_record(kind)?;
                            for (field, (value, slot)) in values
                                .iter()
                                .zip(&program.records()[record.0].fields)
                                .enumerate()
                            {
                                self.runtime.record_set(
                                    payload,
                                    field,
                                    *value,
                                    slot.ty.native_kind(),
                                )?;
                            }
                            (self.runtime.seal_record(payload)?, kind)
                        } else {
                            (0, NO_PAYLOAD)
                        };
                        let value = self.runtime.new_variant(
                            Type::Variant(construction.variant).native_kind(),
                            construction.case,
                            payload,
                            payload_kind,
                        )?;
                        self.write(index, instruction.destination, value)?;
                    } else {
                        self.new_frame(*function, &values, Some(instruction.destination))?;
                    }
                } else {
                    let value = self.operation(
                        index,
                        f,
                        &instruction.operation,
                        f.registers[instruction.destination.0].ty,
                    )?;
                    self.write(index, instruction.destination, value)?;
                }
                self.sample();
                #[cfg(test)]
                semantic_tests::after_instruction(
                    &instruction.operation,
                    &self.runtime,
                    &self.statistics,
                    id,
                );
                continue;
            }
            match &b.terminator {
                Terminator::Trap => return Err(Failure::InvalidFunction),
                Terminator::Return(register) => {
                    let mut value = self.read(index, *register)?;
                    let kind = f.result_type.native_kind();
                    self.runtime.live_exit()?;
                    self.runtime.effect_exit()?;
                    for _ in 0..=self.stack[index].scopes {
                        value = self.runtime.leave(value, kind)?;
                    }
                    let frame = self
                        .stack
                        .pop()
                        .ok_or_else(|| invalid(checks::Check::MissingReturningFrame))?;
                    self.register_count -= frame.registers.len();
                    if let Some(destination) = frame.destination {
                        let parent =
                            self.stack.len().checked_sub(1).ok_or_else(|| {
                                invalid(checks::Check::ReturnDestinationLacksCaller)
                            })?;
                        self.write(parent, destination, value)?;
                    } else {
                        if self.stack.len() != self.nested.last().copied().unwrap_or(0) {
                            return Err(invalid(checks::Check::MissingCallerDestination));
                        }
                        return Ok((value, kind));
                    }
                }
                Terminator::Jump { target, arguments } => {
                    let values = self.values(index, arguments)?;
                    let destination = f
                        .blocks
                        .get(target.0)
                        .ok_or_else(|| invalid(checks::Check::JumpTarget))?;
                    if values.len() != destination.parameters.len() {
                        return Err(invalid(checks::Check::JumpArgumentCount));
                    }
                    for (register, value) in destination.parameters.iter().zip(values) {
                        self.write(index, *register, value)?;
                    }
                    self.stack[index].block = target.0;
                    self.stack[index].instruction = 0;
                }
                Terminator::Branch { condition, yes, no } => {
                    let value = self.read(index, *condition)?;
                    if value > 1 {
                        return Err(invalid(checks::Check::BranchBoolRepresentation));
                    }
                    self.stack[index].block = if value == 0 { no.0 } else { yes.0 };
                    self.stack[index].instruction = 0;
                }
                Terminator::TailCall {
                    function,
                    arguments,
                } => {
                    let values = self.values(index, arguments)?;
                    let callee = &program.functions()[function.0];
                    self.runtime.tail_begin()?;
                    for (value, parameter) in values.iter().zip(&callee.parameters) {
                        if parameter.ty.is_managed() {
                            self.runtime.tail_keep(*value)?;
                        }
                    }
                    self.runtime.live_exit()?;
                    self.runtime.effect_exit()?;
                    for _ in 0..=self.stack[index].scopes {
                        self.runtime.tail_exit()?;
                    }
                    let old = self
                        .stack
                        .pop()
                        .ok_or_else(|| invalid(checks::Check::MissingTailCallFrame))?;
                    self.register_count -= old.registers.len();
                    self.new_frame(*function, &values, old.destination)?;
                }
            }
            self.sample();
        }
    }
}
