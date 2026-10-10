//! Rava adapter SDK, source contract 1 (Design 61 sections 4 and 5).
//!
//! Adapters receive owned, checked copies of Rava values and return owned
//! values that the runtime validates before publishing. They see no runtime
//! handle, managed pointer, host or environment: only a [`CallContext`] for
//! budgets, checkpoints and scoped callbacks. Generated bindings convert
//! between these primitives and their own role types; the runtime converts
//! between managed values and [`Value`].
#![forbid(unsafe_code)]
mod context;
mod numbers;
pub mod serve;
mod value;
pub mod wire;

pub use context::{AdapterFault, CallContext, Callback, CallbackInvoker, Limits, Resource};
pub use numbers::{Index, Integer, Natural, Position, Rational};
pub use value::{Bytes, Value, ValueKind};

/// The SDK source contract this crate implements.
pub const CONTRACT: u64 = 1;

/// One composed adapter set: the generated dispatcher the runtime calls for
/// every admitted operation, by adapter and operation index.
pub trait AdapterSet: Sync {
    /// The adapter set digest this composition was built for.
    fn digest(&self) -> &'static str;
    /// Whether this is a qualification composition, which only a
    /// qualification campaign may use (Design 61 section 2).
    fn qualification(&self) -> bool {
        false
    }
    /// Each adapter's operation limits, by adapter then operation index.
    fn limits(&self, adapter: u32, operation: u32) -> Option<Limits>;
    /// Call one operation with checked owned arguments.
    fn call(
        &self,
        adapter: u32,
        operation: u32,
        arguments: Vec<Value>,
        context: &mut CallContext<'_>,
    ) -> Result<Value, AdapterFault>;
}

/// Conversion between generated owned types and [`Value`]. Generated bindings
/// implement it for each reachable record, variant and tuple type.
pub trait Representable: Sized {
    fn into_value(self) -> Value;
    fn from_value(value: Value) -> Result<Self, AdapterFault>;
}

impl Representable for () {
    fn into_value(self) -> Value {
        Value::Unit
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Unit => Ok(()),
            _ => Err(AdapterFault::invalid("unit")),
        }
    }
}
impl Representable for bool {
    fn into_value(self) -> Value {
        Value::Bool(self)
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Bool(flag) => Ok(flag),
            _ => Err(AdapterFault::invalid("bool")),
        }
    }
}
impl Representable for String {
    fn into_value(self) -> Value {
        Value::String(self)
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::String(text) => Ok(text),
            _ => Err(AdapterFault::invalid("string")),
        }
    }
}
impl Representable for Bytes {
    fn into_value(self) -> Value {
        Value::Bytes(self)
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Bytes(bytes) => Ok(bytes),
            _ => Err(AdapterFault::invalid("bytes")),
        }
    }
}
impl Representable for Integer {
    fn into_value(self) -> Value {
        Value::Int(self)
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Int(integer) => Ok(integer),
            _ => Err(AdapterFault::invalid("int")),
        }
    }
}
impl Representable for Natural {
    fn into_value(self) -> Value {
        Value::Int(self.into_integer())
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Int(integer) => {
                Natural::new(integer).ok_or_else(|| AdapterFault::invalid("nat"))
            }
            _ => Err(AdapterFault::invalid("nat")),
        }
    }
}
impl Representable for Index {
    fn into_value(self) -> Value {
        Value::Int(self.into_natural().into_integer())
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        Natural::from_value(value).map(Index::new)
    }
}
impl Representable for Position {
    fn into_value(self) -> Value {
        Value::Int(self.into_natural().into_integer())
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        Natural::from_value(value)
            .and_then(|n| Position::new(n).ok_or_else(|| AdapterFault::invalid("position")))
    }
}
impl Representable for Rational {
    fn into_value(self) -> Value {
        Value::Number(self)
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Number(number) => Ok(number),
            _ => Err(AdapterFault::invalid("number")),
        }
    }
}
impl<T: Representable> Representable for Vec<T> {
    fn into_value(self) -> Value {
        Value::List(self.into_iter().map(Representable::into_value).collect())
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::List(items) => items.into_iter().map(T::from_value).collect(),
            _ => Err(AdapterFault::invalid("list")),
        }
    }
}
impl<A: Representable, B: Representable> Representable for (A, B) {
    fn into_value(self) -> Value {
        Value::Tuple(vec![self.0.into_value(), self.1.into_value()])
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        match value {
            Value::Tuple(items) if items.len() == 2 => {
                let mut items = items.into_iter();
                let first = A::from_value(items.next().expect("two items"))?;
                Ok((first, B::from_value(items.next().expect("two items"))?))
            }
            _ => Err(AdapterFault::invalid("tuple")),
        }
    }
}
/// An untyped value passes through unchanged, as a runner forwards it.
impl Representable for Value {
    fn into_value(self) -> Value {
        self
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        Ok(value)
    }
}
impl<T: Representable> Representable for Box<T> {
    fn into_value(self) -> Value {
        (*self).into_value()
    }
    fn from_value(value: Value) -> Result<Self, AdapterFault> {
        T::from_value(value).map(Box::new)
    }
}

#[cfg(test)]
mod tests;
