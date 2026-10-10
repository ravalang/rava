//! Native adapter calls for both engines (Design 61 sections 3–6).
//!
//! The composed program registers its adapter set once, before any module
//! code runs: native entry code through the `rava_adapter_set_<digest>` guard,
//! the composed reference runner at startup. A call copies its arguments into
//! owned SDK values within the operation's input, node and depth limits, runs
//! the adapter with panics contained, then validates the complete result
//! against the declared kind before publishing it as managed values. Faults
//! are execution faults of the call; declared failures arrive as ordinary
//! Outcome values.
mod remote;
pub use remote::RemoteSet;

use super::*;
use num_bigint::Sign;
use rava_adapter_sdk::{
    AdapterFault, AdapterSet, Bytes as AdapterBytes, CallContext, Integer, Natural, Rational,
    Resource, Value as AdapterValue,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

static ADAPTER_SET: OnceLock<&'static dyn AdapterSet> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// Register the composed adapter set. Registering the same set again is
/// allowed; a different set is refused.
pub fn register(set: &'static dyn AdapterSet) -> Result<(), &'static str> {
    if let Some(existing) = ADAPTER_SET.get() {
        return if existing.digest() == set.digest() {
            Ok(())
        } else {
            Err("another adapter set is already registered")
        };
    }
    let _ = ADAPTER_SET.set(set);
    match ADAPTER_SET.get() {
        Some(existing) if existing.digest() == set.digest() => Ok(()),
        _ => Err("another adapter set is already registered"),
    }
}

/// The registered adapter set's digest, if any.
pub fn registered_digest() -> Option<&'static str> {
    ADAPTER_SET.get().map(|set| set.digest())
}

/// Running counts against one direction's limits.
struct Counters {
    nodes: u64,
    bytes: u64,
    maximum_nodes: u64,
    maximum_depth: u64,
    maximum_bytes: u64,
    bytes_resource: Resource,
}
impl Counters {
    fn new(
        limits: &rava_adapter_sdk::Limits,
        maximum_bytes: u64,
        bytes_resource: Resource,
    ) -> Self {
        Self {
            nodes: 0,
            bytes: 0,
            maximum_nodes: limits.value_nodes,
            maximum_depth: limits.value_depth,
            maximum_bytes,
            bytes_resource,
        }
    }
    /// One logical value at `depth` occupying `bytes`, counted as the SDK's
    /// `Value::nodes`, `depth` and `copied_bytes` count it.
    fn node(&mut self, depth: u64, bytes: u64) -> Result<(), AdapterFault> {
        self.nodes += 1;
        if self.nodes > self.maximum_nodes {
            return Err(AdapterFault::Budget {
                resource: Resource::ValueNodes,
                maximum: self.maximum_nodes,
                observed: self.nodes,
            });
        }
        if depth > self.maximum_depth {
            return Err(AdapterFault::Budget {
                resource: Resource::ValueDepth,
                maximum: self.maximum_depth,
                observed: depth,
            });
        }
        self.bytes(bytes)
    }
    /// Further bytes of the value just counted.
    fn bytes(&mut self, bytes: u64) -> Result<(), AdapterFault> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > self.maximum_bytes {
            return Err(AdapterFault::Budget {
                resource: self.bytes_resource,
                maximum: self.maximum_bytes,
                observed: self.bytes,
            });
        }
        Ok(())
    }
}

fn integer(value: &BigInt) -> Integer {
    let (sign, limbs) = value.to_u32_digits();
    Integer::from_limbs(sign == Sign::Minus, limbs).expect("num-bigint digits are canonical")
}
fn big(value: &Integer) -> BigInt {
    BigInt::new(
        if value.is_negative() {
            Sign::Minus
        } else {
            Sign::Plus
        },
        value.limbs().to_vec(),
    )
}

/// The owning operation's name, for diagnostics.
fn operation_name(adapter: u32, operation: u32) -> String {
    format!("call native adapter {adapter}, operation {operation}")
}

fn fault_error(fault: AdapterFault, adapter: u32, operation: u32) -> RuntimeError {
    let name = operation_name(adapter, operation);
    match fault {
        AdapterFault::Budget {
            resource,
            maximum,
            observed,
        } => RuntimeError::Host(rava_host::HostError::limit(
            &name,
            resource_name(resource),
            maximum as usize,
            observed as usize,
        )),
        AdapterFault::Cancelled => RuntimeError::TaskCancelled,
        AdapterFault::InvalidResult { check } | AdapterFault::Implementation { check } => {
            let mut error = rava_host::HostError::requirement(
                rava_source::diagnostic::Reason::HostInvariant,
                &name,
                format!("The native adapter broke its contract during `{name}` ({check})."),
                "Report the failure to the adapter's native maintainer; the call's result was discarded.",
            );
            // The check is the SDK's or runtime's fixed name for the broken
            // rule, never text from the adapter.
            error.fact(rava_source::diagnostic::FactValue::External {
                operation: name.clone(),
                detail: check.to_string(),
            });
            RuntimeError::Host(error)
        }
    }
}

fn resource_name(resource: Resource) -> &'static str {
    match resource {
        Resource::InputBytes => "adapter input bytes",
        Resource::OutputBytes => "adapter output bytes",
        Resource::ScratchBytes => "adapter scratch bytes",
        Resource::ForeignBytes => "adapter foreign bytes",
        Resource::ValueNodes => "adapter value nodes",
        Resource::ValueDepth => "adapter value depth",
        Resource::WorkUnits => "adapter work units",
        Resource::CallbackCalls => "adapter callback calls",
        Resource::CallbackDepth => "adapter callback depth",
    }
}

/// The registered adapter set, if any.
pub fn registered_set() -> Option<&'static dyn AdapterSet> {
    ADAPTER_SET.get().copied()
}

/// A fresh call generation for one adapter call.
pub fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed)
}

thread_local! {
    /// The callback nesting on this thread: an adapter call made while a
    /// callback runs starts at that callback's depth (Design 61 section 5).
    static CALLBACK_DEPTH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The depth a new adapter call on this thread starts at.
pub fn callback_depth() -> u64 {
    CALLBACK_DEPTH.with(std::cell::Cell::get)
}

/// Run `body` as a callback at `depth`, restoring the previous depth after.
pub fn in_callback<T>(depth: u64, body: impl FnOnce() -> T) -> T {
    let previous = CALLBACK_DEPTH.with(|cell| cell.replace(depth));
    struct Restore(u64);
    impl Drop for Restore {
        fn drop(&mut self) {
            CALLBACK_DEPTH.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(previous);
    body()
}

/// One scoped callback of an adapter call (Design 61 section 5): the closure
/// value and its kind, the engine's handle for the closure's dispatch (a
/// function index in the reference engine, a trampoline site in native code),
/// and the kinds of the callback's parameters and result.
#[derive(Clone, Debug, Default)]
pub struct CallbackEntry {
    pub closure: u64,
    pub kind: u32,
    pub function: u32,
    pub parameters: Vec<u32>,
    pub result: u32,
}

/// An adapter call whose arguments are copied: the owned values, the
/// operation's limits, the call's callback table and the cancellation of the
/// task that makes it. Until publication the call holds a reservation on the
/// logical heap.
#[derive(Debug)]
pub struct PreparedCall {
    pub adapter: u32,
    pub operation: u32,
    pub values: Vec<AdapterValue>,
    pub limits: rava_adapter_sdk::Limits,
    pub callbacks: Vec<CallbackEntry>,
    pub cancellation: rava_host::transport::Cancellation,
    reserved: usize,
}

/// The invoker of a call without callbacks: it reports cancellation only.
struct Uncalled<'a>(&'a rava_host::transport::Cancellation);
impl rava_adapter_sdk::CallbackInvoker for Uncalled<'_> {
    fn invoke(
        &mut self,
        _: u32,
        _: u64,
        _: Vec<AdapterValue>,
    ) -> Result<AdapterValue, AdapterFault> {
        Err(AdapterFault::implementation("callback-unavailable"))
    }
    fn cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
}

fn copy_fault(error: Copy) -> AdapterFault {
    match error {
        Copy::Fault(fault) => fault,
        Copy::Runtime(_) => AdapterFault::implementation("value-kind"),
    }
}

impl Runtime {
    /// Call one admitted adapter operation without callbacks; the result is
    /// a managed value of `out`.
    pub fn adapter_call(
        &mut self,
        adapter: u32,
        operation: u32,
        arguments: &[(u64, u32)],
        out: u32,
    ) -> Result<u64, RuntimeError> {
        let call = self.adapter_prepare(adapter, operation, arguments, Vec::new())?;
        let set = registered_set().expect("prepared calls have a registered set");
        let mut invoker = Uncalled(&call.cancellation);
        let mut context = CallContext::new(call.limits, next_generation(), Some(&mut invoker))
            .with_callback_depth(callback_depth());
        let values = call.values.clone();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            set.call(adapter, operation, values, &mut context)
        }));
        let result =
            context.settle(outcome.unwrap_or_else(|_| Err(AdapterFault::implementation("panic"))));
        self.adapter_publish(call, result, out)
    }

    /// Copy one call's arguments into owned values within the operation's
    /// input limits; callback arguments become slots of the call's table.
    /// Before native entry the call reserves its copies and the operation's
    /// declared output, scratch and foreign bytes against the remaining
    /// logical heap (Design 61 section 5); `adapter_publish` releases them.
    /// A cancelled task makes no call.
    pub fn adapter_prepare(
        &mut self,
        adapter: u32,
        operation: u32,
        arguments: &[(u64, u32)],
        callbacks: Vec<(usize, CallbackEntry)>,
    ) -> Result<PreparedCall, RuntimeError> {
        let set = registered_set().ok_or_else(|| {
            RuntimeError::Host(rava_host::HostError::internal(
                &operation_name(adapter, operation),
                "this program calls native adapters, but no composed adapter set is registered",
            ))
        })?;
        let limits = set
            .limits(adapter, operation)
            .ok_or(RuntimeError::InvalidKind)?;
        let cancellation = self.task_cancellation();
        if cancellation.is_cancelled() {
            return Err(RuntimeError::TaskCancelled);
        }
        let mut input = Counters::new(&limits, limits.input_bytes, Resource::InputBytes);
        let mut values = Vec::with_capacity(arguments.len());
        let mut table = Vec::with_capacity(callbacks.len());
        for (index, (value, kind)) in arguments.iter().enumerate() {
            if let Some((_, entry)) = callbacks.iter().find(|(argument, _)| *argument == index) {
                input
                    .node(1, 8)
                    .map_err(|fault| fault_error(fault, adapter, operation))?;
                values.push(AdapterValue::Callback(table.len() as u32));
                table.push(CallbackEntry {
                    closure: *value,
                    kind: *kind,
                    ..entry.clone()
                });
                continue;
            }
            let copied = self
                .adapter_value(*value, *kind, 1, &mut input)
                .map_err(|error| match error {
                    Copy::Fault(fault) => fault_error(fault, adapter, operation),
                    Copy::Runtime(error) => error,
                })?;
            values.push(copied);
        }
        let reserved = [
            limits.output_bytes,
            limits.scratch_bytes,
            limits.foreign_bytes,
        ]
        .into_iter()
        .try_fold(input.bytes, u64::checked_add)
        .and_then(|total| usize::try_from(total).ok())
        .ok_or(RuntimeError::budget(
            "managed value bytes",
            self.heap_budget as u64,
            None,
        ))?;
        self.charged_bytes = self.revised_charge(0, reserved)?;
        Ok(PreparedCall {
            adapter,
            operation,
            values,
            limits,
            callbacks: table,
            cancellation,
            reserved,
        })
    }

    /// Release the call's reservation and publish its validated result. A
    /// task cancelled before publication publishes nothing, and a result
    /// that fails validation releases every value built from it.
    pub fn adapter_publish(
        &mut self,
        call: PreparedCall,
        result: Result<AdapterValue, AdapterFault>,
        out: u32,
    ) -> Result<u64, RuntimeError> {
        self.charged_bytes = self.charged_bytes.saturating_sub(call.reserved);
        let (adapter, operation) = (call.adapter, call.operation);
        let result = result.map_err(|fault| fault_error(fault, adapter, operation))?;
        if call.cancellation.is_cancelled() {
            return Err(RuntimeError::TaskCancelled);
        }
        let mut output = Counters::new(
            &call.limits,
            call.limits.output_bytes,
            Resource::OutputBytes,
        );
        self.published(|runtime| runtime.adapter_build(result, out, 1, &mut output))
            .map_err(|error| match error {
                Copy::Fault(fault) => fault_error(fault, adapter, operation),
                Copy::Runtime(error) => error,
            })
    }

    /// Run `build`; when it fails, release the values it left in the frame,
    /// so an invalid result leaves nothing behind.
    fn published<T>(
        &mut self,
        build: impl FnOnce(&mut Self) -> Result<T, Copy>,
    ) -> Result<T, Copy> {
        let mark = self
            .frames
            .last()
            .ok_or(RuntimeError::MissingFrame)?
            .owned
            .len();
        let built = build(self);
        if built.is_err() {
            let owned = self
                .frames
                .last_mut()
                .ok_or(RuntimeError::MissingFrame)?
                .owned
                .split_off(mark);
            for handle in owned {
                self.release(handle)?;
            }
        }
        built
    }

    /// A callback's arguments as managed values of its parameter kinds,
    /// validated like results; the closure comes first.
    pub fn adapter_callback_arguments(
        &mut self,
        limits: &rava_adapter_sdk::Limits,
        entry: &CallbackEntry,
        arguments: Vec<AdapterValue>,
    ) -> Result<Vec<u64>, AdapterFault> {
        if arguments.len() != entry.parameters.len() {
            return Err(AdapterFault::invalid("arguments"));
        }
        let mut output = Counters::new(limits, limits.output_bytes, Resource::OutputBytes);
        self.published(|runtime| {
            let mut handles = Vec::with_capacity(arguments.len() + 1);
            handles.push(entry.closure);
            for (value, kind) in arguments.into_iter().zip(&entry.parameters) {
                handles.push(runtime.adapter_build(value, *kind, 1, &mut output)?);
            }
            Ok(handles)
        })
        .map_err(copy_fault)
    }

    /// A callback's managed result as an owned value for the adapter.
    pub fn adapter_callback_result(
        &mut self,
        limits: &rava_adapter_sdk::Limits,
        entry: &CallbackEntry,
        value: u64,
    ) -> Result<AdapterValue, AdapterFault> {
        let mut input = Counters::new(limits, limits.input_bytes, Resource::InputBytes);
        self.adapter_value(value, entry.result, 1, &mut input)
            .map_err(copy_fault)
    }

    /// Copy one managed value into an owned SDK value.
    fn adapter_value(
        &mut self,
        value: u64,
        kind: u32,
        depth: u64,
        counters: &mut Counters,
    ) -> Result<AdapterValue, Copy> {
        self.validate_value(value, kind)?;
        match kind {
            0 => {
                let integer = integer(self.get(value)?);
                counters.node(depth, 8 + 4 * integer.limbs().len() as u64)?;
                Ok(AdapterValue::Int(integer))
            }
            1 => {
                counters.node(depth, 8)?;
                Ok(AdapterValue::Bool(value == 1))
            }
            2 => {
                counters.node(depth, 8)?;
                Ok(AdapterValue::Unit)
            }
            3 => {
                let number = self.get_number(value)?.clone();
                let numerator = integer(number.numer());
                let denominator =
                    Natural::new(integer(number.denom())).ok_or(RuntimeError::InvalidKind)?;
                counters.node(
                    depth,
                    8 + 4 * (numerator.limbs().len() + denominator.integer().limbs().len()) as u64,
                )?;
                Ok(AdapterValue::Number(
                    Rational::new(numerator, denominator).ok_or(RuntimeError::InvalidKind)?,
                ))
            }
            4 => {
                let text = self.get_string(value)?.to_string();
                counters.node(depth, 8 + text.len() as u64)?;
                Ok(AdapterValue::String(text))
            }
            kind if kind >= VARIANT_KIND_BASE => {
                counters.node(depth, 8)?;
                if self.role(kind) == 4 {
                    let (_, element) = self.list_shape(kind)?;
                    let items = self.list_values(value, kind)?;
                    let mut copied = Vec::with_capacity(items.len());
                    for item in items {
                        copied.push(self.adapter_value(item, element, depth + 1, counters)?);
                    }
                    return Ok(AdapterValue::List(copied));
                }
                let variant = self.variant(value, kind)?.clone();
                let payload = match variant.payload {
                    None => None,
                    Some(payload) => {
                        let payload_kind = self.payload_kind(kind, variant.case)?;
                        Some(Box::new(self.adapter_value(
                            payload,
                            payload_kind,
                            depth + 1,
                            counters,
                        )?))
                    }
                };
                Ok(AdapterValue::Variant {
                    case: variant.case as u32,
                    payload,
                })
            }
            kind => {
                let role = self.role(kind);
                if (6..=8).contains(&role) {
                    // Nat, Index and Position cross as their checked Int: one
                    // value, at this depth. Index and Position wrap a Nat,
                    // and a Nat wraps the Int.
                    let field = self
                        .record(value, kind)?
                        .fields
                        .first()
                        .copied()
                        .flatten()
                        .ok_or(RuntimeError::InvalidKind)?;
                    let field_kind = self.field_kind(kind, 0)?;
                    return self.adapter_value(field, field_kind, depth, counters);
                }
                counters.node(depth, 8)?;
                if role == 33 && self.display_type(kind, "") == "Bytes" {
                    let bytes = self
                        .byte_buffers
                        .get(&value)
                        .ok_or(RuntimeError::InvalidHandle)?
                        .to_vec();
                    counters.bytes(bytes.len() as u64)?;
                    return Ok(AdapterValue::Bytes(AdapterBytes::new(bytes)));
                }
                let record = self.record(value, kind)?.clone();
                let mut fields = Vec::with_capacity(record.fields.len());
                for (index, field) in record.fields.iter().enumerate() {
                    let field = field.ok_or(RuntimeError::InvalidKind)?;
                    let field_kind = self.field_kind(kind, index)?;
                    fields.push(self.adapter_value(field, field_kind, depth + 1, counters)?);
                }
                match role {
                    3 => Ok(AdapterValue::Tuple(fields)),
                    0 => Ok(AdapterValue::Record(fields)),
                    _ => Err(Copy::Fault(AdapterFault::invalid("unsupported-value-kind"))),
                }
            }
        }
    }

    /// Validate and publish one returned SDK value as a managed value of `kind`.
    fn adapter_build(
        &mut self,
        value: AdapterValue,
        kind: u32,
        depth: u64,
        counters: &mut Counters,
    ) -> Result<u64, Copy> {
        let invalid = |check| Copy::Fault(AdapterFault::invalid(check));
        match (kind, value) {
            (0, AdapterValue::Int(integer)) => {
                counters.node(depth, 8 + 4 * integer.limbs().len() as u64)?;
                Ok(self.allocate(big(&integer))?)
            }
            (1, AdapterValue::Bool(flag)) => {
                counters.node(depth, 8)?;
                Ok(u64::from(flag))
            }
            (2, AdapterValue::Unit) => {
                counters.node(depth, 8)?;
                Ok(0)
            }
            (3, AdapterValue::Number(number)) => {
                counters.node(
                    depth,
                    8 + 4
                        * (number.numerator().limbs().len()
                            + number.denominator().integer().limbs().len())
                            as u64,
                )?;
                let value = BigRational::new_raw(
                    big(number.numerator()),
                    big(number.denominator().integer()),
                );
                Ok(self.allocate_number(value)?)
            }
            (4, AdapterValue::String(text)) => {
                counters.node(depth, 8 + text.len() as u64)?;
                Ok(self.allocate_string(text)?)
            }
            (kind, AdapterValue::List(items))
                if kind >= VARIANT_KIND_BASE && self.role(kind) == 4 =>
            {
                counters.node(depth, 8)?;
                let (_, element) = self.list_shape(kind)?;
                let mut built = Vec::with_capacity(items.len());
                for item in items {
                    built.push(self.adapter_build(item, element, depth + 1, counters)?);
                }
                Ok(self.build_list(kind, &built)?)
            }
            (kind, AdapterValue::Variant { case, payload })
                if kind >= VARIANT_KIND_BASE && self.role(kind) != 4 =>
            {
                counters.node(depth, 8)?;
                let cases = self.variant_schema(kind)?.cases.len();
                if case as usize >= cases {
                    return Err(invalid("variant-case"));
                }
                let expected = self
                    .variant_schema(kind)?
                    .cases
                    .get(case as usize)
                    .and_then(|c| c.payload_kind)
                    .ok_or(RuntimeError::InvalidKind)?;
                match (payload, expected == NO_PAYLOAD) {
                    (None, true) => Ok(self.new_variant(kind, case as usize, 0, NO_PAYLOAD)?),
                    (Some(payload), false) => {
                        let built = self.adapter_build(*payload, expected, depth + 1, counters)?;
                        Ok(self.new_variant(kind, case as usize, built, expected)?)
                    }
                    _ => Err(invalid("variant-payload")),
                }
            }
            (kind, value) if (RECORD_KIND_BASE..VARIANT_KIND_BASE).contains(&kind) => {
                let role = self.role(kind);
                match (role, value) {
                    (33, AdapterValue::Bytes(bytes)) if self.display_type(kind, "") == "Bytes" => {
                        counters.node(depth, 8 + bytes.len() as u64)?;
                        Ok(self.wrapped_bytes(kind, bytes.as_slice())?)
                    }
                    // Nat, Index and Position arrive as one Int at this depth;
                    // Index and Position wrap a Nat, and a Nat wraps the Int.
                    (6..=8, AdapterValue::Int(integer)) => {
                        if integer.is_negative() || (role == 8 && integer.is_zero()) {
                            return Err(invalid(if role == 8 { "position" } else { "natural" }));
                        }
                        let field_kind = self.field_kind(kind, 0)?;
                        let inner = self.adapter_build(
                            AdapterValue::Int(integer),
                            field_kind,
                            depth,
                            counters,
                        )?;
                        Ok(self.build_record(kind, &[inner])?)
                    }
                    (0, AdapterValue::Record(fields)) | (3, AdapterValue::Tuple(fields)) => {
                        counters.node(depth, 8)?;
                        if fields.len() != self.schema(kind)?.fields.len() {
                            return Err(invalid("record-fields"));
                        }
                        let mut built = Vec::with_capacity(fields.len());
                        for (index, field) in fields.into_iter().enumerate() {
                            let field_kind = self.field_kind(kind, index)?;
                            built.push(self.adapter_build(
                                field,
                                field_kind,
                                depth + 1,
                                counters,
                            )?);
                        }
                        Ok(self.build_record(kind, &built)?)
                    }
                    _ => Err(invalid("value-kind")),
                }
            }
            _ => Err(invalid("value-kind")),
        }
    }
}

/// A copy failure: an adapter fault (budget or malformed value) or a runtime error.
enum Copy {
    Fault(AdapterFault),
    Runtime(RuntimeError),
}
impl From<AdapterFault> for Copy {
    fn from(fault: AdapterFault) -> Self {
        Self::Fault(fault)
    }
}
impl From<RuntimeError> for Copy {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

#[cfg(test)]
mod fault_evidence {
    use rava_adapter_sdk::{AdapterFault, Resource};

    /// Every adapter fault renders as a diagnostic with complete evidence;
    /// debug builds refuse to print incomplete evidence.
    #[test]
    fn adapter_faults_carry_complete_evidence() {
        for fault in [
            AdapterFault::implementation("panic"),
            AdapterFault::InvalidResult { check: "shape" },
            AdapterFault::Budget {
                resource: Resource::WorkUnits,
                maximum: 64,
                observed: 65,
            },
            AdapterFault::Budget {
                resource: Resource::CallbackDepth,
                maximum: 1,
                observed: 2,
            },
        ] {
            let diagnostic = super::fault_error(fault.clone(), 0, 4)
                .diagnostic("E_HOST_RUNTIME", "call native adapter");
            let explanation = diagnostic.explanation.as_ref().expect("explained");
            assert_eq!(explanation.validate(), Ok(()), "{fault:?}");
        }
    }
}
