//! Native build records of Designs 61, 65 and 110: authored declarations and
//! recipes, derived execution plans, host trust records and build evidence.
//!
//! Every record is canonical JSON (Design 56). A reader checks the byte limit
//! before parsing, requires canonical bytes and the record's exact fields, and
//! then checks the record's own rules. Nothing here opens a file or starts a
//! process: rava-host owns those boundaries.
mod declaration;
mod descriptor;
mod evidence;
mod inventory;
mod limits;
mod plan;
mod recipe;
mod representation;
mod time;
mod trust;

pub use declaration::*;
pub use descriptor::*;
pub use evidence::*;
pub use inventory::*;
pub use limits::*;
pub use plan::*;
pub use recipe::*;
pub use representation::*;
pub use time::Timestamp;
pub use trust::*;

use crate::package_identity::Digest;
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use sha2::{Digest as _, Sha256};
use std::fmt;

/// Design 65 section 7 reasons that native records and builds report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeReason {
    UnsupportedSchema,
    Integrity,
    InvalidConfiguration,
    UnsupportedContext,
    InputsMissing,
    NotAuthorized,
    BuildLimit,
    BuildFailed,
    PublicationFailed,
}
impl NativeReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnsupportedSchema => "unsupported_schema",
            Self::Integrity => "integrity",
            Self::InvalidConfiguration => "invalid_configuration",
            Self::UnsupportedContext => "unsupported_context",
            Self::InputsMissing => "inputs_missing",
            Self::NotAuthorized => "native_not_authorized",
            Self::BuildLimit => "build_limit",
            Self::BuildFailed => "build_failed",
            Self::PublicationFailed => "publication_failed",
        }
    }
}

/// A refused record or action: its Design 65 reason and a plain explanation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeError {
    pub reason: NativeReason,
    pub detail: String,
}
impl NativeError {
    pub fn new(reason: NativeReason, detail: impl Into<String>) -> Self {
        Self {
            reason,
            detail: detail.into(),
        }
    }
}
impl fmt::Display for NativeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.reason.as_str(), self.detail)
    }
}
impl std::error::Error for NativeError {}

pub(crate) fn invalid(detail: impl Into<String>) -> NativeError {
    NativeError::new(NativeReason::InvalidConfiguration, detail)
}
pub(crate) fn check(condition: bool, detail: impl FnOnce() -> String) -> Result<(), NativeError> {
    if condition {
        Ok(())
    } else {
        Err(invalid(detail()))
    }
}

/// The SHA-256 of `bytes` as a lowercase hexadecimal digest.
pub fn digest_bytes(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).expect("SHA-256 hexadecimal digest")
}

/// Read one canonical record whose `schema` and `version` must match exactly.
/// Returns the record and the SHA-256 of its bytes.
pub fn read_record<T: DeserializeOwned>(
    bytes: &[u8],
    maximum: usize,
    schema: &str,
) -> Result<(T, Digest), NativeError> {
    if bytes.len() > maximum {
        return Err(NativeError::new(
            NativeReason::BuildLimit,
            format!(
                "{schema} record has {} bytes; the limit is {maximum}",
                bytes.len()
            ),
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| {
        NativeError::new(
            NativeReason::UnsupportedSchema,
            format!("{schema} record is not JSON"),
        )
    })?;
    if value.get("schema").and_then(|s| s.as_str()) != Some(schema)
        || value.get("version").and_then(|v| v.as_u64()) != Some(1)
    {
        return Err(NativeError::new(
            NativeReason::UnsupportedSchema,
            format!("expected a {schema} record of version 1"),
        ));
    }
    let canonical = crate::canonical::encode(&value, maximum.saturating_add(1)).map_err(|_| {
        NativeError::new(
            NativeReason::Integrity,
            format!("{schema} record cannot be canonically encoded"),
        )
    })?;
    if canonical != bytes {
        return Err(NativeError::new(
            NativeReason::Integrity,
            format!("{schema} record bytes are not canonical JSON"),
        ));
    }
    let record = serde_json::from_value(value).map_err(|error| {
        NativeError::new(
            NativeReason::UnsupportedSchema,
            format!("{schema} record fields: {error}"),
        )
    })?;
    Ok((record, digest_bytes(bytes)))
}

/// Canonical bytes of a record, including the final LF.
pub fn encode_record<T: Serialize>(record: &T, maximum: usize) -> Result<Vec<u8>, NativeError> {
    let value = serde_json::to_value(record).map_err(|_| invalid("record cannot be encoded"))?;
    crate::canonical::encode(&value, maximum)
        .map_err(|_| NativeError::new(NativeReason::BuildLimit, "record exceeds its byte limit"))
}

/// Canonical bytes and digest of a record.
pub fn encode_with_digest<T: Serialize>(
    record: &T,
    maximum: usize,
) -> Result<(Vec<u8>, Digest), NativeError> {
    let bytes = encode_record(record, maximum)?;
    let digest = digest_bytes(&bytes);
    Ok((bytes, digest))
}

/// A nullable field that must still be present: serde's implicit `None` for a
/// missing `Option` field does not apply when a field names this function.
pub(crate) fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// A contained, normalized relative POSIX path: no empty, `.` or `..`
/// components, no absolute prefix, backslash or NUL, at most 4,096 bytes.
pub fn relative_path(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_STRING_BYTES
        && !text.starts_with('/')
        && !text.contains(['\\', '\0'])
        && text.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// A record key: nonempty UTF-8 of at most 128 bytes without NUL.
pub fn record_key(text: &str) -> bool {
    !text.is_empty() && text.len() <= 128 && !text.contains('\0')
}

/// A public string value: UTF-8 without NUL, at most 4,096 bytes.
pub fn public_text(text: &str) -> bool {
    text.len() <= MAX_STRING_BYTES && !text.contains('\0')
}

/// Whether `values` is sorted with no duplicates.
pub(crate) fn sorted_unique<T: Ord>(values: &[T]) -> bool {
    values.windows(2).all(|pair| pair[0] < pair[1])
}

#[cfg(test)]
mod tests;
