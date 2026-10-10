//! The private pipe protocol between `rava reference` and a composition's
//! `rava-reference-runner` (Design 111, implementation notes). Messages are
//! length-prefixed little-endian frames; values, faults and limits use the
//! encodings below. Both ends belong to one paired toolchain, and every frame
//! is still checked: sizes, depth, tags and canonical numbers.
use crate::{
    context::{AdapterFault, Limits, Resource},
    numbers::{Integer, Natural, Rational},
    value::{Bytes, Value},
};
use std::io::{self, Read, Write};

/// The largest frame either end sends or accepts.
pub const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;
/// The deepest value either end encodes or decodes.
pub const MAX_VALUE_DEPTH: usize = 300;

/// The SDK-registered fault checks a frame may name; any other text decodes
/// as "unregistered-check".
pub const CHECKS: &[&str] = &[
    "adapter",
    "argument",
    "arguments",
    "bool",
    "bytes",
    "callback-unavailable",
    "checkpoint-gap",
    "int",
    "list",
    "nat",
    "number",
    "operation",
    "panic",
    "position",
    "natural",
    "record",
    "record-fields",
    "runner-exited",
    "runner-protocol",
    "stale-callback",
    "string",
    "tuple",
    "unit",
    "unregistered-check",
    "unsupported-value-kind",
    "value-kind",
    "variant",
    "variant-case",
    "variant-payload",
];

fn registered(text: &str) -> &'static str {
    CHECKS
        .iter()
        .copied()
        .find(|check| *check == text)
        .unwrap_or("unregistered-check")
}

/// One protocol message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Client to runner: the adapter set digest the program was built for,
    /// and whether a qualification campaign runs it.
    Hello { digest: String, qualification: bool },
    /// Runner to client: its digest and every operation's limits.
    Ready {
        digest: String,
        limits: Vec<Vec<Limits>>,
    },
    /// Runner to client: the digests differ.
    Refused { digest: String },
    /// Client to runner: one adapter call.
    Call {
        adapter: u32,
        operation: u32,
        generation: u64,
        cancelled: bool,
        arguments: Vec<Value>,
    },
    /// Runner to client: run a scoped callback of the current call.
    Callback { slot: u32, arguments: Vec<Value> },
    /// Client to runner: a callback's result.
    CallbackResult {
        cancelled: bool,
        result: Result<Value, AdapterFault>,
    },
    /// Runner to client: the call's result.
    Result { result: Result<Value, AdapterFault> },
}

/// Write one framed message.
pub fn write_message(output: &mut impl Write, message: &Message) -> io::Result<()> {
    let mut body = Vec::new();
    encode_message(message, &mut body)?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(io::Error::other("frame exceeds its limit"));
    }
    output.write_all(&(body.len() as u32).to_le_bytes())?;
    output.write_all(&body)?;
    output.flush()
}

/// Read one framed message; None at a clean end of input.
pub fn read_message(input: &mut impl Read) -> io::Result<Option<Message>> {
    let mut length = [0u8; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_FRAME_BYTES {
        return Err(invalid("frame exceeds its limit"));
    }
    let mut body = vec![0u8; length];
    input.read_exact(&mut body)?;
    let mut reader = Reader {
        bytes: &body,
        at: 0,
    };
    let message = reader.message()?;
    if reader.at != body.len() {
        return Err(invalid("frame has trailing bytes"));
    }
    Ok(Some(message))
}

fn invalid(detail: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, detail.to_string())
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}
fn put_text(out: &mut Vec<u8>, text: &[u8]) -> io::Result<()> {
    let length = u32::try_from(text.len()).map_err(|_| invalid("text exceeds its limit"))?;
    put_u32(out, length);
    out.extend_from_slice(text);
    Ok(())
}

fn encode_message(message: &Message, out: &mut Vec<u8>) -> io::Result<()> {
    match message {
        Message::Hello {
            digest,
            qualification,
        } => {
            out.push(0);
            put_text(out, digest.as_bytes())?;
            out.push(u8::from(*qualification));
            Ok(())
        }
        Message::Ready { digest, limits } => {
            out.push(1);
            put_text(out, digest.as_bytes())?;
            put_u32(out, limits.len() as u32);
            for operations in limits {
                put_u32(out, operations.len() as u32);
                for limit in operations {
                    for field in limit_fields(limit) {
                        put_u64(out, field);
                    }
                }
            }
            Ok(())
        }
        Message::Refused { digest } => {
            out.push(2);
            put_text(out, digest.as_bytes())
        }
        Message::Call {
            adapter,
            operation,
            generation,
            cancelled,
            arguments,
        } => {
            out.push(3);
            put_u32(out, *adapter);
            put_u32(out, *operation);
            put_u64(out, *generation);
            out.push(u8::from(*cancelled));
            encode_values(arguments, out, 0)
        }
        Message::Callback { slot, arguments } => {
            out.push(4);
            put_u32(out, *slot);
            encode_values(arguments, out, 0)
        }
        Message::CallbackResult { cancelled, result } => {
            out.push(5);
            out.push(u8::from(*cancelled));
            encode_result(result, out)
        }
        Message::Result { result } => {
            out.push(6);
            encode_result(result, out)
        }
    }
}

fn limit_fields(limit: &Limits) -> [u64; 10] {
    [
        limit.input_bytes,
        limit.output_bytes,
        limit.scratch_bytes,
        limit.foreign_bytes,
        limit.value_nodes,
        limit.value_depth,
        limit.work_units,
        limit.callback_calls,
        limit.callback_depth,
        limit.checkpoint_work_gap,
    ]
}

fn encode_result(result: &Result<Value, AdapterFault>, out: &mut Vec<u8>) -> io::Result<()> {
    match result {
        Ok(value) => {
            out.push(0);
            encode_value(value, out, 0)
        }
        Err(fault) => {
            out.push(1);
            encode_fault(fault, out)
        }
    }
}

fn encode_fault(fault: &AdapterFault, out: &mut Vec<u8>) -> io::Result<()> {
    match fault {
        AdapterFault::Budget {
            resource,
            maximum,
            observed,
        } => {
            out.push(0);
            out.push(*resource as u8);
            put_u64(out, *maximum);
            put_u64(out, *observed);
            Ok(())
        }
        AdapterFault::Cancelled => {
            out.push(1);
            Ok(())
        }
        AdapterFault::InvalidResult { check } => {
            out.push(2);
            put_text(out, check.as_bytes())
        }
        AdapterFault::Implementation { check } => {
            out.push(3);
            put_text(out, check.as_bytes())
        }
    }
}

fn encode_values(values: &[Value], out: &mut Vec<u8>, depth: usize) -> io::Result<()> {
    put_u32(out, values.len() as u32);
    for value in values {
        encode_value(value, out, depth + 1)?;
    }
    Ok(())
}

fn encode_integer(integer: &Integer, out: &mut Vec<u8>) {
    out.push(u8::from(integer.is_negative()));
    put_u32(out, integer.limbs().len() as u32);
    for limb in integer.limbs() {
        put_u32(out, *limb);
    }
}

fn encode_value(value: &Value, out: &mut Vec<u8>, depth: usize) -> io::Result<()> {
    if depth > MAX_VALUE_DEPTH {
        return Err(invalid("value exceeds the depth limit"));
    }
    match value {
        Value::Unit => out.push(0),
        Value::Bool(flag) => {
            out.push(1);
            out.push(u8::from(*flag));
        }
        Value::Int(integer) => {
            out.push(2);
            encode_integer(integer, out);
        }
        Value::Number(number) => {
            out.push(3);
            encode_integer(number.numerator(), out);
            encode_integer(number.denominator().integer(), out);
        }
        Value::String(text) => {
            out.push(4);
            put_text(out, text.as_bytes())?;
        }
        Value::Bytes(bytes) => {
            out.push(5);
            put_text(out, bytes.as_slice())?;
        }
        Value::List(items) => {
            out.push(6);
            encode_values(items, out, depth)?;
        }
        Value::Tuple(items) => {
            out.push(7);
            encode_values(items, out, depth)?;
        }
        Value::Record(fields) => {
            out.push(8);
            encode_values(fields, out, depth)?;
        }
        Value::Variant { case, payload } => {
            out.push(9);
            put_u32(out, *case);
            match payload {
                None => out.push(0),
                Some(payload) => {
                    out.push(1);
                    encode_value(payload, out, depth + 1)?;
                }
            }
        }
        Value::Callback(slot) => {
            out.push(10);
            put_u32(out, *slot);
        }
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> io::Result<&[u8]> {
        let end = self
            .at
            .checked_add(count)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| invalid("frame ends early"))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }
    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn flag(&mut self) -> io::Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(invalid("flag is not 0 or 1")),
        }
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("eight bytes"),
        ))
    }
    /// A count no larger than the remaining bytes could hold.
    fn count(&mut self) -> io::Result<usize> {
        let count = self.u32()? as usize;
        if count > self.bytes.len() - self.at {
            return Err(invalid("count exceeds the frame"));
        }
        Ok(count)
    }
    fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let length = self.count()?;
        Ok(self.take(length)?.to_vec())
    }
    fn text(&mut self) -> io::Result<String> {
        String::from_utf8(self.bytes()?).map_err(|_| invalid("text is not UTF-8"))
    }
    fn message(&mut self) -> io::Result<Message> {
        Ok(match self.byte()? {
            0 => Message::Hello {
                digest: self.text()?,
                qualification: self.flag()?,
            },
            1 => {
                let digest = self.text()?;
                let adapters = self.count()?;
                let mut limits = Vec::with_capacity(adapters);
                for _ in 0..adapters {
                    let operations = self.count()?;
                    let mut row = Vec::with_capacity(operations);
                    for _ in 0..operations {
                        row.push(Limits {
                            input_bytes: self.u64()?,
                            output_bytes: self.u64()?,
                            scratch_bytes: self.u64()?,
                            foreign_bytes: self.u64()?,
                            value_nodes: self.u64()?,
                            value_depth: self.u64()?,
                            work_units: self.u64()?,
                            callback_calls: self.u64()?,
                            callback_depth: self.u64()?,
                            checkpoint_work_gap: self.u64()?,
                        });
                    }
                    limits.push(row);
                }
                Message::Ready { digest, limits }
            }
            2 => Message::Refused {
                digest: self.text()?,
            },
            3 => Message::Call {
                adapter: self.u32()?,
                operation: self.u32()?,
                generation: self.u64()?,
                cancelled: self.flag()?,
                arguments: self.values(0)?,
            },
            4 => Message::Callback {
                slot: self.u32()?,
                arguments: self.values(0)?,
            },
            5 => Message::CallbackResult {
                cancelled: self.flag()?,
                result: self.result()?,
            },
            6 => Message::Result {
                result: self.result()?,
            },
            _ => return Err(invalid("unknown message")),
        })
    }
    fn result(&mut self) -> io::Result<Result<Value, AdapterFault>> {
        match self.byte()? {
            0 => Ok(Ok(self.value(0)?)),
            1 => Ok(Err(self.fault()?)),
            _ => Err(invalid("unknown result tag")),
        }
    }
    fn fault(&mut self) -> io::Result<AdapterFault> {
        Ok(match self.byte()? {
            0 => {
                let resource = match self.byte()? {
                    0 => Resource::InputBytes,
                    1 => Resource::OutputBytes,
                    2 => Resource::ScratchBytes,
                    3 => Resource::ForeignBytes,
                    4 => Resource::ValueNodes,
                    5 => Resource::ValueDepth,
                    6 => Resource::WorkUnits,
                    7 => Resource::CallbackCalls,
                    8 => Resource::CallbackDepth,
                    _ => return Err(invalid("unknown resource")),
                };
                AdapterFault::Budget {
                    resource,
                    maximum: self.u64()?,
                    observed: self.u64()?,
                }
            }
            1 => AdapterFault::Cancelled,
            2 => AdapterFault::InvalidResult {
                check: registered(&self.text()?),
            },
            3 => AdapterFault::Implementation {
                check: registered(&self.text()?),
            },
            _ => return Err(invalid("unknown fault")),
        })
    }
    fn values(&mut self, depth: usize) -> io::Result<Vec<Value>> {
        let count = self.count()?;
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            values.push(self.value(depth + 1)?);
        }
        Ok(values)
    }
    fn integer(&mut self) -> io::Result<Integer> {
        let negative = self.flag()?;
        let count = self.count()?;
        let mut limbs = Vec::with_capacity(count);
        for _ in 0..count {
            limbs.push(self.u32()?);
        }
        Integer::from_limbs(negative, limbs).ok_or_else(|| invalid("integer is not canonical"))
    }
    fn value(&mut self, depth: usize) -> io::Result<Value> {
        if depth > MAX_VALUE_DEPTH {
            return Err(invalid("value exceeds the depth limit"));
        }
        Ok(match self.byte()? {
            0 => Value::Unit,
            1 => Value::Bool(self.flag()?),
            2 => Value::Int(self.integer()?),
            3 => {
                let numerator = self.integer()?;
                let denominator = Natural::new(self.integer()?)
                    .ok_or_else(|| invalid("denominator is negative"))?;
                Value::Number(
                    Rational::new(numerator, denominator)
                        .ok_or_else(|| invalid("rational is not canonical"))?,
                )
            }
            4 => Value::String(self.text()?),
            5 => Value::Bytes(Bytes::new(self.bytes()?)),
            6 => Value::List(self.values(depth)?),
            7 => Value::Tuple(self.values(depth)?),
            8 => Value::Record(self.values(depth)?),
            9 => {
                let case = self.u32()?;
                let payload = if self.flag()? {
                    Some(Box::new(self.value(depth + 1)?))
                } else {
                    None
                };
                Value::Variant { case, payload }
            }
            10 => Value::Callback(self.u32()?),
            _ => return Err(invalid("unknown value tag")),
        })
    }
}
