//! Owned boundary values (Design 61 section 4). The runtime copies managed
//! values into these before native entry and validates every returned value
//! before publishing it.
use crate::numbers::{Integer, Rational};

/// An owned, arbitrary byte sequence; never decoded as text.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub struct Bytes(Vec<u8>);
impl Bytes {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One owned value. Records hold fields in declaration order; variants hold a
/// case index in declaration order and an optional payload. A callback is a
/// slot in the current call's callback table, valid only during that call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    Unit,
    Bool(bool),
    Int(Integer),
    Number(Rational),
    String(String),
    Bytes(Bytes),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Record(Vec<Value>),
    Variant {
        case: u32,
        payload: Option<Box<Value>>,
    },
    Callback(u32),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ValueKind {
    Unit,
    Bool,
    Int,
    Number,
    String,
    Bytes,
    List,
    Tuple,
    Record,
    Variant,
    Callback,
}

impl Value {
    pub fn kind(&self) -> ValueKind {
        match self {
            Self::Unit => ValueKind::Unit,
            Self::Bool(_) => ValueKind::Bool,
            Self::Int(_) => ValueKind::Int,
            Self::Number(_) => ValueKind::Number,
            Self::String(_) => ValueKind::String,
            Self::Bytes(_) => ValueKind::Bytes,
            Self::List(_) => ValueKind::List,
            Self::Tuple(_) => ValueKind::Tuple,
            Self::Record(_) => ValueKind::Record,
            Self::Variant { .. } => ValueKind::Variant,
            Self::Callback(_) => ValueKind::Callback,
        }
    }

    /// Logical nodes: every occurrence counts, shared or not.
    pub fn nodes(&self) -> u64 {
        1 + match self {
            Self::List(items) | Self::Tuple(items) | Self::Record(items) => {
                items.iter().map(Value::nodes).sum()
            }
            Self::Variant {
                payload: Some(payload),
                ..
            } => payload.nodes(),
            _ => 0,
        }
    }

    /// Nesting depth; a scalar has depth one.
    pub fn depth(&self) -> u64 {
        1 + match self {
            Self::List(items) | Self::Tuple(items) | Self::Record(items) => {
                items.iter().map(Value::depth).max().unwrap_or(0)
            }
            Self::Variant {
                payload: Some(payload),
                ..
            } => payload.depth(),
            _ => 0,
        }
    }

    /// Bytes this value occupies when copied: text, bytes and number limbs,
    /// plus a fixed eight bytes per node.
    pub fn copied_bytes(&self) -> u64 {
        8 + match self {
            Self::String(text) => text.len() as u64,
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::Int(integer) => 4 * integer.limbs().len() as u64,
            Self::Number(number) => {
                4 * (number.numerator().limbs().len()
                    + number.denominator().integer().limbs().len()) as u64
            }
            Self::List(items) | Self::Tuple(items) | Self::Record(items) => {
                items.iter().map(Value::copied_bytes).sum()
            }
            Self::Variant {
                payload: Some(payload),
                ..
            } => payload.copied_bytes(),
            _ => 0,
        }
    }
}
