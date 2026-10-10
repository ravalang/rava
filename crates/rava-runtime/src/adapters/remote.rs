//! The reference engine's adapter set (Design 111, implementation notes): a
//! composition's `rava-reference-runner`, started once per run. A runner that
//! serves another adapter set digest, or a qualification composition where an
//! admitted one is expected, stops the run before evaluation. Each adapter
//! call travels to the runner; each scoped callback comes back and runs here,
//! on the evaluation thread; nested calls from callbacks reuse the channel.
use rava_adapter_sdk::{
    AdapterFault, AdapterSet, CallContext, Callback, Limits, Value,
    wire::{Message, read_message, write_message},
};
use std::{
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Mutex,
};

struct Channel {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    broken: bool,
}

pub struct RemoteSet {
    digest: &'static str,
    qualification: bool,
    limits: Vec<Vec<Limits>>,
    channel: Mutex<Channel>,
}

impl RemoteSet {
    /// Start `runner` and check that it serves `digest` in this mode.
    pub fn start(runner: &Path, digest: &str, qualification: bool) -> Result<Self, String> {
        let mut child = Command::new(runner)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("cannot start the reference runner: {error}"))?;
        let mut input = child.stdin.take().expect("piped input");
        let mut output = child.stdout.take().expect("piped output");
        let refused = |child: &mut Child| {
            let _ = child.kill();
            let _ = child.wait();
        };
        if write_message(
            &mut input,
            &Message::Hello {
                digest: digest.into(),
                qualification,
            },
        )
        .is_err()
        {
            refused(&mut child);
            return Err("the reference runner closed its input".into());
        }
        match read_message(&mut output) {
            Ok(Some(Message::Ready {
                digest: served,
                limits,
            })) if served == digest => Ok(Self {
                digest: Box::leak(served.into_boxed_str()),
                qualification,
                limits,
                channel: Mutex::new(Channel {
                    child,
                    input,
                    output,
                    broken: false,
                }),
            }),
            Ok(Some(Message::Refused { digest: served })) => {
                refused(&mut child);
                Err(format!(
                    "the reference runner serves adapter set {served}{}, not {digest}",
                    if qualification {
                        " outside a qualification campaign"
                    } else {
                        ""
                    }
                ))
            }
            _ => {
                refused(&mut child);
                Err("the reference runner did not complete its handshake".into())
            }
        }
    }

    fn broken(&self) -> AdapterFault {
        if let Ok(mut channel) = self.channel.lock() {
            channel.broken = true;
        }
        AdapterFault::implementation("runner-exited")
    }
}

impl Drop for RemoteSet {
    fn drop(&mut self) {
        if let Ok(channel) = self.channel.get_mut() {
            let _ = channel.child.kill();
            let _ = channel.child.wait();
        }
    }
}

impl AdapterSet for RemoteSet {
    fn digest(&self) -> &'static str {
        self.digest
    }
    fn qualification(&self) -> bool {
        self.qualification
    }
    fn limits(&self, adapter: u32, operation: u32) -> Option<Limits> {
        self.limits
            .get(adapter as usize)?
            .get(operation as usize)
            .copied()
    }
    fn call(
        &self,
        adapter: u32,
        operation: u32,
        arguments: Vec<Value>,
        context: &mut CallContext<'_>,
    ) -> Result<Value, AdapterFault> {
        {
            let Ok(mut channel) = self.channel.lock() else {
                return Err(AdapterFault::implementation("runner-exited"));
            };
            if channel.broken {
                return Err(AdapterFault::implementation("runner-exited"));
            }
            let message = Message::Call {
                adapter,
                operation,
                generation: context.generation(),
                cancelled: context.cancelled(),
                arguments,
            };
            if write_message(&mut channel.input, &message).is_err() {
                channel.broken = true;
                return Err(AdapterFault::implementation("runner-exited"));
            }
        }
        loop {
            // The lock is not held while a callback runs, so a callback's own
            // adapter calls can use the channel.
            let message = {
                let Ok(mut channel) = self.channel.lock() else {
                    return Err(AdapterFault::implementation("runner-exited"));
                };
                read_message(&mut channel.output)
            };
            match message {
                Ok(Some(Message::Result { result })) => return result,
                Ok(Some(Message::Callback { slot, arguments })) => {
                    let result = Callback::<Value>::bind(slot, context).invoke(context, arguments);
                    let Ok(mut channel) = self.channel.lock() else {
                        return Err(AdapterFault::implementation("runner-exited"));
                    };
                    let reply = Message::CallbackResult {
                        cancelled: context.cancelled(),
                        result,
                    };
                    if write_message(&mut channel.input, &reply).is_err() {
                        channel.broken = true;
                        return Err(AdapterFault::implementation("runner-exited"));
                    }
                }
                _ => return Err(self.broken()),
            }
        }
    }
}
