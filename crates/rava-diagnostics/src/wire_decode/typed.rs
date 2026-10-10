//! Typed fact ownership beside an already admitted wire tree.
use super::{Value, WireError};
#[cfg(test)]
use crate::wire::AdmittedValueRef;
use crate::wire::AdmittedWireError;
use rava_source::{
    configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES},
    diagnostic::FactValue,
    evidence::{EvidenceError, MAX_FIELD_BYTES, Natural},
    identity::{InlineParameter, InlineType, ModuleIdentity, SymbolKey},
};
use serde::de::DeserializeOwned;
use std::mem::size_of;

mod identity;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) type ReadError = AdmittedWireError;

#[cfg(test)]
#[derive(Debug)]
pub(crate) struct AdmittedFact {
    value: FactValue,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
#[cfg(test)]
impl AdmittedFact {
    pub(crate) fn decode(value: AdmittedValueRef<'_>, remaining: usize) -> Result<Self, ReadError> {
        let mut budget = Budget::new(remaining);
        budget.reserve(size_of::<Self>())?;
        budget.reserve(WORKSPACE)?;
        let value = super::fact_value_with(value.value(), &mut FieldReader::Admitted(&mut budget))?;
        budget.release(WORKSPACE);
        Ok(Self {
            value,
            metadata_bytes: budget.used,
            peak_metadata_bytes: budget.peak,
        })
    }
    pub(crate) fn value(&self) -> &FactValue {
        &self.value
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}

// One recursive InlineType frame can hold a partial variant, its typed child,
// parameter/key/module constructors and their String/vector/borrowed iterators.
// Scalar and tag reads borrow Value directly and return static errors.
// The wire parser admits at most 128 nested containers. The independent type
// guard below checks before descending even through a malformed shape.
const MAX_DEPTH: usize = 128;
const FRAME_BYTES: usize = 2 * size_of::<InlineType>()
    + size_of::<InlineParameter>()
    + size_of::<SymbolKey>()
    + size_of::<ModuleIdentity>()
    + 2 * size_of::<Vec<Value>>()
    + 2 * size_of::<String>()
    + size_of::<std::slice::Iter<'static, Value>>()
    + 12 * size_of::<usize>();
pub(crate) const WORKSPACE: usize = MAX_DEPTH * FRAME_BYTES
    + size_of::<Budget>()
    + size_of::<FieldReader<'static>>()
    + size_of::<FactValue>()
    + 2 * (size_of::<String>() + 4 * size_of::<usize>())
    + 128;

pub(crate) enum FieldReader<'a> {
    Legacy,
    Admitted(&'a mut Budget),
}
impl FieldReader<'_> {
    pub(crate) fn read<T: Field>(&mut self, value: &Value, key: &str) -> Result<T, ReadError> {
        let value = value.get(key).ok_or(WireError::Malformed)?;
        match self {
            Self::Legacy => {
                serde_json::from_value(value.clone()).map_err(|_| WireError::Malformed.into())
            }
            Self::Admitted(budget) => T::read(value, budget),
        }
    }
    pub(crate) fn natural(&mut self, value: &Value) -> Result<Natural, ReadError> {
        match self {
            Self::Legacy => super::nat(value).map_err(Into::into),
            Self::Admitted(budget) => {
                let text = value.as_str().ok_or(WireError::Malformed)?;
                if text.len() > MAX_FIELD_BYTES {
                    return Err(WireError::Invalid("diagnostic Nat").into());
                }
                budget.reserve(text.len())?;
                let value =
                    Natural::from_decimal(text, MAX_FIELD_BYTES).map_err(|error| match error {
                        EvidenceError::Allocation => WireError::Allocation,
                        _ => WireError::Invalid("diagnostic Nat"),
                    })?;
                budget.reserve(value.allocation_bytes() - text.len())?;
                Ok(value)
            }
        }
    }
    pub(crate) fn optional_natural(&mut self, value: &Value) -> Result<Option<Natural>, ReadError> {
        if value.is_null() {
            Ok(None)
        } else {
            self.natural(value).map(Some)
        }
    }
}

pub(crate) struct Budget {
    maximum: usize,
    used: usize,
    peak: usize,
    depth: usize,
    resource: &'static str,
}
impl Budget {
    pub(crate) fn new(maximum: usize) -> Self {
        Self {
            maximum: maximum.min(MAX_CONFIGURATION_BYTES),
            used: 0,
            peak: 0,
            depth: 0,
            resource: "typed diagnostic evidence metadata bytes",
        }
    }
    pub(crate) fn for_diagnostic(maximum: usize) -> Self {
        Self {
            resource: "restored diagnostic metadata bytes",
            ..Self::new(maximum)
        }
    }
    pub(crate) fn for_projection(maximum: usize) -> Self {
        Self {
            resource: "projected diagnostic metadata bytes",
            ..Self::new(maximum)
        }
    }
    pub(crate) fn used(&self) -> usize {
        self.used
    }
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }
    pub(crate) fn field<T: Field>(&mut self, value: &Value, key: &str) -> Result<T, ReadError> {
        FieldReader::Admitted(self).read(value, key)
    }
    pub(crate) fn fact(&mut self, value: &Value) -> Result<FactValue, ReadError> {
        super::fact_value_with(value, &mut FieldReader::Admitted(self))
    }
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), ReadError> {
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            return Err(ReadError::Limit(ConfigurationLimit {
                resource: self.resource,
                maximum: self.maximum,
                observed,
            }));
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    pub(crate) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("owned typed evidence allocation");
    }
    pub(crate) fn vector<T>(&mut self, len: usize) -> Result<Vec<T>, ReadError> {
        self.reserve(len.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(len)
            .map_err(|_| WireError::Allocation)?;
        self.reserve((result.capacity() - len).saturating_mul(size_of::<T>()))?;
        Ok(result)
    }
}
pub(crate) trait Field: DeserializeOwned + Sized {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError>;
}
impl Field for bool {
    fn read(value: &Value, _: &mut Budget) -> Result<Self, ReadError> {
        value.as_bool().ok_or(WireError::Malformed.into())
    }
}
macro_rules! unsigned {
    ($($ty:ty),+ $(,)?) => { $(impl Field for $ty {
        fn read(value: &Value, _: &mut Budget) -> Result<Self, ReadError> {
            value.as_u64().and_then(|n| n.try_into().ok()).ok_or(WireError::Malformed.into())
        }
    })+ };
}
unsigned!(usize, u64, u32);
impl Field for i32 {
    fn read(value: &Value, _: &mut Budget) -> Result<Self, ReadError> {
        value
            .as_i64()
            .and_then(|n| n.try_into().ok())
            .ok_or(WireError::Malformed.into())
    }
}
impl Field for rava_source::identity::SymbolKind {
    fn read(value: &Value, _: &mut Budget) -> Result<Self, ReadError> {
        let tag = match value {
            Value::String(tag) => tag.as_str(),
            Value::Object(object) if object.len() == 1 => {
                let (tag, value) = object.iter().next().expect("one unit variant");
                if !value.is_null() {
                    return Err(WireError::Malformed.into());
                }
                tag.as_str()
            }
            _ => return Err(WireError::Malformed.into()),
        };
        Ok(match tag {
            "function" => Self::Function,
            "record" => Self::Record,
            "variant" => Self::Variant,
            "alias" => Self::Alias,
            "noun" => Self::Noun,
            "members" => Self::Members,
            "rule" => Self::Rule,
            "constant" => Self::Constant,
            "field" => Self::Field,
            "case" => Self::Case,
            "builtin" => Self::Builtin,
            _ => return Err(WireError::Malformed.into()),
        })
    }
}
impl Field for String {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let value = value.as_str().ok_or(WireError::Malformed)?;
        budget.reserve(value.len())?;
        let mut result = String::new();
        result
            .try_reserve_exact(value.len())
            .map_err(|_| WireError::Allocation)?;
        budget.reserve(result.capacity() - value.len())?;
        result.push_str(value);
        Ok(result)
    }
}
impl<T: Field> Field for Option<T> {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        if value.is_null() {
            Ok(None)
        } else {
            T::read(value, budget).map(Some)
        }
    }
}
impl<T: Field> Field for Vec<T> {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let input = value.as_array().ok_or(WireError::Malformed)?;
        let mut output = budget.vector(input.len())?;
        for value in input {
            output.push(T::read(value, budget)?);
        }
        Ok(output)
    }
}
impl<A: Field, B: Field> Field for (A, B) {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        let input = value
            .as_array()
            .filter(|input| input.len() == 2)
            .ok_or(WireError::Malformed)?;
        Ok((A::read(&input[0], budget)?, B::read(&input[1], budget)?))
    }
}
impl<T: Field> Field for Box<T> {
    fn read(value: &Value, budget: &mut Budget) -> Result<Self, ReadError> {
        budget.reserve(size_of::<T>())?;
        Ok(Box::new(T::read(value, budget)?))
    }
}
