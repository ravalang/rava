//! Call state, budgets, faults and scoped callbacks (Design 61 section 5).
use crate::value::Value;
use std::marker::PhantomData;

/// SDK-registered budget identifiers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    InputBytes,
    OutputBytes,
    ScratchBytes,
    ForeignBytes,
    ValueNodes,
    ValueDepth,
    WorkUnits,
    CallbackCalls,
    CallbackDepth,
}

/// A terminal fault of one adapter call. Checks are SDK-registered
/// identifiers, never native text.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdapterFault {
    Budget {
        resource: Resource,
        maximum: u64,
        observed: u64,
    },
    Cancelled,
    InvalidResult {
        check: &'static str,
    },
    Implementation {
        check: &'static str,
    },
}
impl AdapterFault {
    pub fn invalid(check: &'static str) -> Self {
        Self::InvalidResult { check }
    }
    pub fn implementation(check: &'static str) -> Self {
        Self::Implementation { check }
    }
}

/// Design 61 `Limits` of one operation; zero permits no such work.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Limits {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub scratch_bytes: u64,
    pub foreign_bytes: u64,
    pub value_nodes: u64,
    pub value_depth: u64,
    pub work_units: u64,
    pub callback_calls: u64,
    pub callback_depth: u64,
    pub checkpoint_work_gap: u64,
}

/// The paired runtime's side of a call: it runs checked Rava closures for
/// callbacks and reports task cancellation.
pub trait CallbackInvoker {
    /// Run callback `slot` at callback nesting `depth` (1 for a callback of
    /// an outermost call). Adapter calls the callback makes start at `depth`.
    fn invoke(
        &mut self,
        slot: u32,
        depth: u64,
        arguments: Vec<Value>,
    ) -> Result<Value, AdapterFault>;
    fn cancelled(&self) -> bool;
}

/// The only interface an adapter has during a call: scratch reservations,
/// work checkpoints and scoped callbacks. No host, handle or environment.
pub struct CallContext<'a> {
    limits: Limits,
    generation: u64,
    work_used: u64,
    since_checkpoint: u64,
    scratch_used: u64,
    callback_calls: u64,
    callback_depth: u64,
    invoker: Option<&'a mut dyn CallbackInvoker>,
    fault: Option<AdapterFault>,
}

impl<'a> CallContext<'a> {
    /// For the paired runtime: one context per adapter call.
    pub fn new(
        limits: Limits,
        generation: u64,
        invoker: Option<&'a mut dyn CallbackInvoker>,
    ) -> Self {
        Self {
            limits,
            generation,
            work_used: 0,
            since_checkpoint: 0,
            scratch_used: 0,
            callback_calls: 0,
            callback_depth: 0,
            invoker,
            fault: None,
        }
    }

    /// A call made from inside a callback starts at that callback's depth,
    /// so depth limits apply across nested calls (Design 61 section 5).
    pub fn with_callback_depth(mut self, depth: u64) -> Self {
        self.callback_depth = depth;
        self
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// The latched fault, once any SDK action has faulted.
    pub fn fault(&self) -> Option<&AdapterFault> {
        self.fault.as_ref()
    }

    /// The call's result once the adapter has returned. A latched fault is
    /// the call's primary failure, so a native success or another fault
    /// returned after it is discarded (Design 61 section 5).
    pub fn settle(&self, returned: Result<Value, AdapterFault>) -> Result<Value, AdapterFault> {
        match &self.fault {
            Some(fault) => Err(fault.clone()),
            None => returned,
        }
    }

    /// This call's generation, which binds its callbacks.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the paired runtime reports the task cancelled. Checkpoints
    /// poll this; a runtime forwarding a call elsewhere passes it on.
    pub fn cancelled(&self) -> bool {
        self.invoker
            .as_ref()
            .is_some_and(|invoker| invoker.cancelled())
    }

    fn latch(&mut self, fault: AdapterFault) -> AdapterFault {
        if self.fault.is_none() {
            self.fault = Some(fault.clone());
        }
        self.fault.clone().unwrap_or(fault)
    }

    fn live(&self) -> Result<(), AdapterFault> {
        match &self.fault {
            Some(fault) => Err(fault.clone()),
            None => Ok(()),
        }
    }

    /// Debit `units` of declared work and poll cancellation. Work between
    /// checkpoints may not exceed the admitted gap.
    pub fn checkpoint(&mut self, units: u64) -> Result<(), AdapterFault> {
        self.live()?;
        let used = self.work_used.saturating_add(units);
        if used > self.limits.work_units {
            return Err(self.latch(AdapterFault::Budget {
                resource: Resource::WorkUnits,
                maximum: self.limits.work_units,
                observed: used,
            }));
        }
        if units > self.limits.checkpoint_work_gap {
            return Err(self.latch(AdapterFault::implementation("checkpoint-gap")));
        }
        self.work_used = used;
        self.since_checkpoint = 0;
        if self.cancelled() {
            return Err(self.latch(AdapterFault::Cancelled));
        }
        Ok(())
    }

    pub fn remaining_work(&self) -> u64 {
        self.limits.work_units.saturating_sub(self.work_used)
    }

    /// Reserve native scratch bytes against the operation's allowance.
    pub fn reserve_scratch(&mut self, bytes: u64) -> Result<(), AdapterFault> {
        self.live()?;
        let used = self.scratch_used.saturating_add(bytes);
        if used > self.limits.scratch_bytes {
            return Err(self.latch(AdapterFault::Budget {
                resource: Resource::ScratchBytes,
                maximum: self.limits.scratch_bytes,
                observed: used,
            }));
        }
        self.scratch_used = used;
        Ok(())
    }

    pub fn release_scratch(&mut self, bytes: u64) {
        self.scratch_used = self.scratch_used.saturating_sub(bytes);
    }

    fn invoke(
        &mut self,
        slot: u32,
        generation: u64,
        arguments: Vec<Value>,
    ) -> Result<Value, AdapterFault> {
        self.live()?;
        if generation != self.generation {
            return Err(self.latch(AdapterFault::implementation("stale-callback")));
        }
        let calls = self.callback_calls + 1;
        if calls > self.limits.callback_calls {
            return Err(self.latch(AdapterFault::Budget {
                resource: Resource::CallbackCalls,
                maximum: self.limits.callback_calls,
                observed: calls,
            }));
        }
        let depth = self.callback_depth + 1;
        if depth > self.limits.callback_depth {
            return Err(self.latch(AdapterFault::Budget {
                resource: Resource::CallbackDepth,
                maximum: self.limits.callback_depth,
                observed: depth,
            }));
        }
        self.callback_calls = calls;
        self.callback_depth = depth;
        let result = match self.invoker.as_mut() {
            Some(invoker) => invoker.invoke(slot, depth, arguments),
            None => Err(AdapterFault::implementation("callback-unavailable")),
        };
        self.callback_depth -= 1;
        result.map_err(|fault| self.latch(fault))
    }
}

/// Ties a callback to its call's lifetime; the raw pointer keeps it neither
/// `Send` nor `Sync`.
type CallScope<'call, Output> = PhantomData<(&'call (), *const (), fn() -> Output)>;

/// A scoped callback parameter: valid only during its call, on its thread.
/// It is neither `Clone`, `Send` nor `Sync`.
pub struct Callback<'call, Output> {
    slot: u32,
    generation: u64,
    _call: CallScope<'call, Output>,
}

impl<'call, Output: crate::Representable> Callback<'call, Output> {
    /// For generated bindings: bind a callback slot of the current call.
    pub fn bind(slot: u32, context: &CallContext<'_>) -> Self {
        Self {
            slot,
            generation: context.generation,
            _call: PhantomData,
        }
    }

    /// Run the Rava callback with its arguments in parameter order.
    pub fn invoke(
        &self,
        context: &mut CallContext<'_>,
        arguments: Vec<Value>,
    ) -> Result<Output, AdapterFault> {
        let value = context.invoke(self.slot, self.generation, arguments)?;
        Output::from_value(value).map_err(|fault| context.latch(fault))
    }
}
