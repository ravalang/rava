//! The composition's `rava-reference-runner` (Design 111, implementation
//! notes): it serves one composed adapter set to `rava reference` over its
//! standard input and output. A client that names another adapter set digest
//! is refused before any call. Each call runs with panics contained, and its
//! scoped callbacks travel back to the client, which runs the Rava closure on
//! its evaluation thread.
use crate::{
    AdapterSet,
    context::{AdapterFault, CallContext, CallbackInvoker},
    value::Value,
    wire::{Message, read_message, write_message},
};
use std::{
    io::{self, Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
};

/// The exit status when the client names another adapter set.
pub const REFUSED_STATUS: i32 = 3;
/// The exit status after a protocol violation.
pub const PROTOCOL_STATUS: i32 = 4;

/// Serve `set` on standard input and output until the client closes them.
pub fn serve(set: &'static dyn AdapterSet) -> ! {
    // A panicking call is reported to the client as an execution fault; the
    // adapter's own panic text is never printed (Design 61 N23).
    std::panic::set_hook(Box::new(|_| {}));
    let stdin = io::stdin();
    let stdout = io::stdout();
    let status = match serve_on(&mut stdin.lock(), &mut stdout.lock(), set) {
        Ok(status) => status,
        Err(_) => PROTOCOL_STATUS,
    };
    std::process::exit(status)
}

/// Serve on explicit streams; returns the exit status.
pub fn serve_on(
    input: &mut impl Read,
    output: &mut impl Write,
    set: &dyn AdapterSet,
) -> io::Result<i32> {
    match read_message(input)? {
        Some(Message::Hello {
            digest,
            qualification,
        }) if digest == set.digest() && qualification == set.qualification() => {}
        Some(Message::Hello { .. }) => {
            write_message(
                output,
                &Message::Refused {
                    digest: set.digest().into(),
                },
            )?;
            return Ok(REFUSED_STATUS);
        }
        None => return Ok(0),
        Some(_) => return Ok(PROTOCOL_STATUS),
    }
    let mut limits = Vec::new();
    for adapter in 0u32.. {
        let mut operations = Vec::new();
        while let Some(limit) = set.limits(adapter, operations.len() as u32) {
            operations.push(limit);
        }
        if operations.is_empty() {
            break;
        }
        limits.push(operations);
    }
    write_message(
        output,
        &Message::Ready {
            digest: set.digest().into(),
            limits,
        },
    )?;
    loop {
        match read_message(input)? {
            None => return Ok(0),
            Some(Message::Call {
                adapter,
                operation,
                generation,
                cancelled,
                arguments,
            }) => {
                let result = match serve_call(
                    set, input, output, adapter, operation, generation, cancelled, arguments, 0,
                ) {
                    Some(result) => result,
                    None => return Ok(PROTOCOL_STATUS),
                };
                write_message(output, &Message::Result { result })?;
            }
            Some(_) => return Ok(PROTOCOL_STATUS),
        }
    }
}

/// Run one call with panics contained; None after a protocol violation.
#[allow(clippy::too_many_arguments)]
fn serve_call(
    set: &dyn AdapterSet,
    input: &mut impl Read,
    output: &mut impl Write,
    adapter: u32,
    operation: u32,
    generation: u64,
    cancelled: bool,
    arguments: Vec<Value>,
    depth: u64,
) -> Option<Result<Value, AdapterFault>> {
    let Some(limits) = set.limits(adapter, operation) else {
        return Some(Err(AdapterFault::implementation("operation")));
    };
    let mut invoker = Remote {
        set,
        input,
        output,
        cancelled,
        broken: false,
        depth,
    };
    let result = {
        let mut context =
            CallContext::new(limits, generation, Some(&mut invoker)).with_callback_depth(depth);
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            set.call(adapter, operation, arguments, &mut context)
        }));
        context.settle(outcome.unwrap_or_else(|_| Err(AdapterFault::implementation("panic"))))
    };
    if invoker.broken {
        return None;
    }
    Some(result)
}

/// The runner side of scoped callbacks: each one is a round trip to the
/// client, which may make nested adapter calls before it answers.
struct Remote<'a, R: Read, W: Write> {
    set: &'a dyn AdapterSet,
    input: &'a mut R,
    output: &'a mut W,
    cancelled: bool,
    broken: bool,
    /// The callback nesting at which nested calls arrive.
    depth: u64,
}

impl<R: Read, W: Write> CallbackInvoker for Remote<'_, R, W> {
    fn invoke(
        &mut self,
        slot: u32,
        depth: u64,
        arguments: Vec<Value>,
    ) -> Result<Value, AdapterFault> {
        if self.broken {
            return Err(AdapterFault::implementation("runner-protocol"));
        }
        self.depth = depth;
        if write_message(self.output, &Message::Callback { slot, arguments }).is_err() {
            self.broken = true;
            return Err(AdapterFault::implementation("runner-protocol"));
        }
        loop {
            match read_message(self.input) {
                Ok(Some(Message::CallbackResult { cancelled, result })) => {
                    self.cancelled = cancelled;
                    return result;
                }
                Ok(Some(Message::Call {
                    adapter,
                    operation,
                    generation,
                    cancelled,
                    arguments,
                })) => {
                    let Some(result) = serve_call(
                        self.set,
                        self.input,
                        self.output,
                        adapter,
                        operation,
                        generation,
                        cancelled,
                        arguments,
                        self.depth,
                    ) else {
                        self.broken = true;
                        return Err(AdapterFault::implementation("runner-protocol"));
                    };
                    if write_message(self.output, &Message::Result { result }).is_err() {
                        self.broken = true;
                        return Err(AdapterFault::implementation("runner-protocol"));
                    }
                }
                _ => {
                    self.broken = true;
                    return Err(AdapterFault::implementation("runner-protocol"));
                }
            }
        }
    }
    fn cancelled(&self) -> bool {
        self.cancelled
    }
}
