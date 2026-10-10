//! Caller-owned ledgers bound raw inputs, decoded records and transient indices.
use super::*;
use crate::package_identity::{
    Digest, InputError,
    document::{DocumentBudget, Value},
    encoding::{self, Record},
};
use std::{fmt, mem::size_of};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigurationErrorKind {
    Shape,
    Limit,
    Identity,
    Unsupported,
    Approval,
    Missing,
    Closure,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigurationLimit {
    pub resource: &'static str,
    pub maximum: usize,
    pub observed: usize,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigurationError {
    pub kind: ConfigurationErrorKind,
    pub field: &'static str,
    pub detail: &'static str,
    pub limit: Option<ConfigurationLimit>,
}
impl fmt::Display for ConfigurationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.field, self.detail)
    }
}
impl std::error::Error for ConfigurationError {}
pub(super) fn fail(
    kind: ConfigurationErrorKind,
    field: &'static str,
    detail: &'static str,
) -> ConfigurationError {
    ConfigurationError {
        kind,
        field,
        detail,
        limit: None,
    }
}
pub(super) fn require(
    value: bool,
    field: &'static str,
    detail: &'static str,
) -> Result<(), ConfigurationError> {
    value
        .then_some(())
        .ok_or_else(|| fail(ConfigurationErrorKind::Shape, field, detail))
}
pub(super) fn bound(
    resource: &'static str,
    maximum: usize,
    observed: usize,
) -> Result<(), ConfigurationError> {
    if observed <= maximum {
        return Ok(());
    }
    Err(ConfigurationError {
        kind: ConfigurationErrorKind::Limit,
        field: resource,
        detail: "configured input exceeds the admitted allowance",
        limit: Some(ConfigurationLimit {
            resource,
            maximum,
            observed,
        }),
    })
}
pub(super) struct Ledger {
    used: usize,
    maximum: usize,
    resource: &'static str,
    document_failure: Option<ConfigurationError>,
    namespace_work: usize,
}
impl Ledger {
    pub(super) fn new(resource: &'static str, maximum: usize, ceiling: usize) -> Self {
        Self {
            used: 0,
            maximum: maximum.min(ceiling),
            resource,
            document_failure: None,
            namespace_work: 0,
        }
    }
    pub(super) fn namespace_work(&mut self, bytes: usize) -> Result<(), ConfigurationError> {
        self.namespace_work = self.namespace_work.saturating_add(bytes);
        bound(
            "inventory namespace comparison bytes",
            64 * 1024 * 1024,
            self.namespace_work,
        )
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> Result<(), ConfigurationError> {
        let next = self.used.saturating_add(bytes);
        bound(self.resource, self.maximum, next)?;
        self.used = next;
        Ok(())
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted configured storage");
    }
    pub(super) fn used(&self) -> usize {
        self.used
    }
    pub(super) fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, ConfigurationError> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| self.allocation())?;
        Ok(result)
    }
    fn allocation(&self) -> ConfigurationError {
        fail(
            ConfigurationErrorKind::Limit,
            self.resource,
            "configured storage could not be reserved",
        )
    }
    pub(super) fn copy(&mut self, text: &str) -> Result<String, ConfigurationError> {
        self.reserve(text.len())?;
        let mut output = String::new();
        output
            .try_reserve_exact(text.len())
            .map_err(|_| self.allocation())?;
        output.push_str(text);
        Ok(output)
    }
    pub(super) fn text(
        &mut self,
        value: Value<'_>,
        field: &'static str,
    ) -> Result<String, ConfigurationError> {
        let length = self.input(value.text_len(), field)?;
        bound("configured string bytes", MAX_STRING_BYTES, length)?;
        let decoded = value.text(self);
        self.input(decoded, field)
    }
    pub(super) fn digest(
        &mut self,
        value: Value<'_>,
        field: &'static str,
    ) -> Result<Digest, ConfigurationError> {
        let text = self.text(value, field)?;
        Digest::try_from(text).map_err(|e| fail(ConfigurationErrorKind::Shape, field, e.0))
    }
    pub(super) fn input<T>(
        &mut self,
        value: Result<T, InputError>,
        field: &'static str,
    ) -> Result<T, ConfigurationError> {
        value.map_err(|error| {
            self.document_failure
                .take()
                .unwrap_or_else(|| fail(ConfigurationErrorKind::Shape, field, error.0))
        })
    }
    pub(super) fn encode(&mut self, record: &impl Record) -> Result<Vec<u8>, ConfigurationError> {
        let length = encoding::measured_len(record, usize::MAX)
            .map_err(|e| fail(ConfigurationErrorKind::Shape, "canonical record", e.0))?;
        self.reserve(length)?;
        encoding::bytes(record, length).map_err(|_| self.allocation())
    }
}
impl DocumentBudget for Ledger {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.reserve(bytes).map_err(|error| {
            self.document_failure = Some(error);
            InputError("configured canonical index exceeds its allowance")
        })
    }
}
