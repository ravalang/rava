//! Caller-admitted ownership for private diagnostic and worker JSON.
use super::{MAX_ENCODED_BYTES, WireError};
use rava_source::configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fmt,
    mem::{align_of, size_of, size_of_val},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmittedWireError {
    Wire(WireError),
    Limit(ConfigurationLimit),
}

impl From<WireError> for AdmittedWireError {
    fn from(error: WireError) -> Self {
        Self::Wire(error)
    }
}

/// Immutable decoded JSON and its owned allocation allowance. String and array
/// storage use actual capacities; map storage uses the pinned BTree node bound.
#[derive(Debug)]
pub struct AdmittedValue {
    value: Value,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
/// A descendant of one immutable, bounded decoded owner.
#[derive(Clone, Copy)]
pub struct AdmittedValueRef<'a> {
    value: &'a Value,
    owner: &'a AdmittedValue,
}
impl<'a> AdmittedValueRef<'a> {
    pub fn value(self) -> &'a Value {
        self.value
    }
    pub fn get(self, key: &str) -> Option<Self> {
        self.value.get(key).map(|value| Self {
            value,
            owner: self.owner,
        })
    }
    pub fn at(self, index: usize) -> Option<Self> {
        self.value.get(index).map(|value| Self {
            value,
            owner: self.owner,
        })
    }
}
impl AdmittedValue {
    /// `bytes` and every other caller owner remain in the external baseline.
    pub fn decode(
        bytes: &[u8],
        wire_limit: usize,
        remaining_metadata: usize,
    ) -> Result<Self, AdmittedWireError> {
        if bytes.len() > wire_limit.min(MAX_ENCODED_BYTES) {
            return Err(AdmittedWireError::Wire(WireError::Limit));
        }
        let mut budget = Budget::new(remaining_metadata);
        budget.reserve(size_of::<Self>())?;
        let mut parser = serde_json::Deserializer::from_slice(bytes);
        // SliceRead never transfers an owned string: escaped text uses the
        // parser's reusable byte buffer, and unescaped text borrows the input.
        let scratch = 3 * bytes.len().max(8) + size_of_val(&parser) + WORKSPACE;
        budget.reserve(scratch)?;
        let parsed = ValueSeed(&mut budget)
            .deserialize(&mut parser)
            .and_then(|value| parser.end().map(|()| value));
        drop(parser);
        let value = parsed.map_err(|_| {
            budget
                .failure
                .unwrap_or(AdmittedWireError::Wire(WireError::Malformed))
        })?;
        budget.release(scratch);
        Ok(Self {
            value,
            metadata_bytes: budget.used,
            peak_metadata_bytes: budget.peak,
        })
    }
    pub fn root(&self) -> AdmittedValueRef<'_> {
        AdmittedValueRef {
            value: &self.value,
            owner: self,
        }
    }
    pub fn value(&self) -> &Value {
        &self.value
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

// Cargo pins serde_json 1.0.151 with the default BTree map and inline Number.
// These layout checks stop a feature-unification change from silently selecting
// the larger IndexMap or arbitrary-precision String representation.
const _: () = assert!(size_of::<Map<String, Value>>() == size_of::<BTreeMap<String, Value>>());
const _: () = assert!(size_of::<serde_json::Number>() <= 2 * size_of::<u64>());

// Rust 1.96 alloc/collections/btree/node.rs: 11 key/value slots, one parent
// pointer, two u16 fields, and 12 child pointers for an internal node. Charging
// all component alignments individually also covers Rust's leaf-field ordering
// and the outer repr(C) alignment. A nonempty n-key tree uses at most n occupied
// nodes; one more allowance covers an insertion's temporary new root. Splits
// move slots and keep String/Value children in their existing allocations.
const fn padded<T>() -> usize {
    size_of::<T>() + align_of::<T>() - 1
}
const NODE_BYTES: usize =
    13 * padded::<usize>() + 2 * padded::<u16>() + 11 * (padded::<String>() + padded::<Value>());
// Each active visitor owns either container header, a child Value and key, plus
// its seed/access references and counters. Serde's pinned recursion limit is 128.
// The error envelope covers ErrorImpl (code/line/column), its Box and our bounded
// static custom messages; parsing never formats a caller-controlled value.
const FRAME_BYTES: usize = size_of::<ArrayBuilder>()
    + size_of::<MapBuilder>()
    + 2 * size_of::<Value>()
    + 2 * size_of::<String>()
    + size_of::<[usize; 8]>();
const ERROR_BYTES: usize = 2 * (size_of::<String>() + 4 * size_of::<usize>()) + 128;
const WORKSPACE: usize = 128 * FRAME_BYTES + size_of::<Budget>() + ERROR_BYTES;

struct Budget {
    maximum: usize,
    used: usize,
    peak: usize,
    failure: Option<AdmittedWireError>,
}
impl Budget {
    fn new(maximum: usize) -> Self {
        Self {
            maximum: maximum.min(MAX_CONFIGURATION_BYTES),
            used: 0,
            peak: 0,
            failure: None,
        }
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), AdmittedWireError> {
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            let error = AdmittedWireError::Limit(ConfigurationLimit {
                resource: "diagnostic wire metadata bytes",
                maximum: self.maximum,
                observed,
            });
            self.failure.get_or_insert(error);
            return Err(error);
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    fn admit<E: de::Error>(&mut self, bytes: usize) -> Result<(), E> {
        self.reserve(bytes)
            .map_err(|_| E::custom("diagnostic wire metadata limit"))
    }
    fn allocation<E: de::Error>(&mut self) -> E {
        self.failure
            .get_or_insert(AdmittedWireError::Wire(WireError::Allocation));
        E::custom("diagnostic wire allocation")
    }
    fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("owned diagnostic wire allocation");
    }
    fn text<E: de::Error>(&mut self, text: &str) -> Result<String, E> {
        self.admit(text.len())?;
        let mut output = String::new();
        output
            .try_reserve_exact(text.len())
            .map_err(|_| self.allocation::<E>())?;
        self.admit(output.capacity() - text.len())?;
        output.push_str(text);
        Ok(output)
    }
}
struct ArrayBuilder(Vec<Value>);
impl ArrayBuilder {
    fn push<E: de::Error>(&mut self, value: Value, budget: &mut Budget) -> Result<(), E> {
        if self.0.len() == self.0.capacity() {
            let old = self.0.capacity();
            let capacity = old.saturating_mul(2).max(4);
            let bytes = capacity.saturating_mul(size_of::<Value>());
            budget.admit(bytes)?;
            let mut replacement = Vec::new();
            replacement
                .try_reserve_exact(capacity)
                .map_err(|_| budget.allocation::<E>())?;
            budget.admit((replacement.capacity() - capacity) * size_of::<Value>())?;
            replacement.append(&mut self.0);
            let previous = std::mem::replace(&mut self.0, replacement);
            drop(previous);
            budget.release(old * size_of::<Value>());
        }
        self.0.push(value);
        Ok(())
    }
}
struct MapBuilder(Map<String, Value>);
struct ValueSeed<'a>(&'a mut Budget);
struct KeySeed<'a>(&'a mut Budget);
impl<'de> DeserializeSeed<'de> for ValueSeed<'_> {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for ValueSeed<'_> {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unique-key JSON")
    }
    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        serde_json::Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| E::custom("nonfinite JSON"))
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        self.0.text(value).map(Value::String)
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        self.visit_unit()
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut output = ArrayBuilder(Vec::new());
        while let Some(value) = input.next_element_seed(ValueSeed(&mut *self.0))? {
            output.push(value, self.0)?;
        }
        Ok(Value::Array(output.0))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let mut output = MapBuilder(Map::new());
        while let Some(key) = input.next_key_seed(KeySeed(&mut *self.0))? {
            if output.0.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON key"));
            }
            self.0.admit(if output.0.is_empty() {
                2 * NODE_BYTES
            } else {
                NODE_BYTES
            })?;
            let value = input.next_value_seed(ValueSeed(&mut *self.0))?;
            output.0.insert(key, value);
        }
        Ok(Value::Object(output.0))
    }
}
impl<'de> DeserializeSeed<'de> for KeySeed<'_> {
    type Value = String;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<String, D::Error> {
        deserializer.deserialize_str(self)
    }
}
impl<'de> Visitor<'de> for KeySeed<'_> {
    type Value = String;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON object key")
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<String, E> {
        self.0.text(value)
    }
}

#[cfg(test)]
mod tests;
