//! Strict structural admission of retained local lock records.
//!
//! Semantic admission subsequently recomputes inputs against the selected package.
use rava_source::{
    canonical_input::{Document, DocumentBudget, Value},
    package_identity::InputError,
};
use std::mem::size_of;
pub(crate) mod producer;
pub(crate) mod session;
mod shape;
pub(crate) mod validation;

pub(crate) const MAXIMUM: usize = 16 * 1024 * 1024;
const METADATA: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

/// Historical graph syntax, with all decoded scratch sharing the caller's limit.
#[derive(Debug)]
pub(crate) enum GraphShapeError {
    Input(InputError),
    Metadata(usize),
}
pub(crate) fn admit_graph_shape(value: Value<'_>, retained: usize) -> Result<(), GraphShapeError> {
    if retained > METADATA {
        return Err(GraphShapeError::Metadata(retained));
    }
    let mut budget = Budget {
        used: retained,
        maximum: METADATA,
    };
    shape::graph_shape(value, &mut budget).map_err(|error| {
        if budget.used > METADATA {
            GraphShapeError::Metadata(budget.used)
        } else {
            GraphShapeError::Input(error)
        }
    })
}

pub(crate) struct LockDocument<'a> {
    document: Document<'a>,
    metadata_bytes: usize,
}
impl<'a> LockDocument<'a> {
    /// `retained` includes the baseline's byte capacity and selected Configuration.
    pub(crate) fn read(bytes: &'a [u8], retained: usize) -> Result<Self, InputError> {
        Self::read_admitted(bytes, retained).map_err(|error| match error {
            GraphShapeError::Input(error) => error,
            GraphShapeError::Metadata(_) => {
                InputError("lock metadata exceeds its remaining allowance")
            }
        })
    }
    pub(crate) fn read_admitted(bytes: &'a [u8], retained: usize) -> Result<Self, GraphShapeError> {
        need(bytes.len() <= MAXIMUM, "lock exceeds 16 MiB").map_err(GraphShapeError::Input)?;
        let mut budget = Budget {
            used: retained,
            maximum: METADATA,
        };
        let result = (|| {
            budget.reserve_document(size_of::<Self>())?;
            let document = Document::parse(bytes, &mut budget)?;
            shape::lock(document.root(), &mut budget)?;
            Ok(Self {
                document,
                metadata_bytes: budget.used,
            })
        })();
        result.map_err(|error| {
            if budget.used > METADATA {
                GraphShapeError::Metadata(budget.used)
            } else {
                GraphShapeError::Input(error)
            }
        })
    }
    pub(crate) fn root(&self) -> Value<'_> {
        self.document.root()
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn matches_configuration(
        &self,
        configuration: &rava_source::configuration::CheckedConfiguration,
    ) -> bool {
        let Ok(record) = self.root().field("configuration") else {
            return false;
        };
        let Ok(digest) = self
            .root()
            .field("configuration_digest")
            .and_then(Value::ascii)
        else {
            return false;
        };
        record.canonical_bytes()
            == configuration
                .canonical_bytes()
                .strip_suffix(b"\n")
                .unwrap_or(&[])
            && digest == configuration.digest().as_str()
    }
}
struct Budget {
    used: usize,
    maximum: usize,
}
impl DocumentBudget for Budget {
    fn reserve_document(&mut self, amount: usize) -> Result<(), InputError> {
        self.used = self.used.saturating_add(amount);
        need(
            self.used <= self.maximum,
            "lock metadata exceeds its remaining allowance",
        )
    }
}
fn need(valid: bool, reason: &'static str) -> Result<(), InputError> {
    valid.then_some(()).ok_or(InputError(reason))
}
fn text(value: Value<'_>, maximum: usize, budget: &mut Budget) -> Result<String, InputError> {
    need(
        value.text_len()? <= maximum,
        "lock text exceeds its field bound",
    )?;
    let result = value.text(budget)?;
    need(!result.contains('\0'), "lock text contains NUL")?;
    Ok(result)
}
fn checked_text(
    value: Value<'_>,
    maximum: usize,
    validate: impl FnOnce(&str) -> Result<(), InputError>,
    budget: &mut Budget,
) -> Result<(), InputError> {
    let current = text(value, maximum, budget)?;
    let result = validate(&current);
    let capacity = current.capacity();
    drop(current);
    budget.used -= capacity;
    result
}
fn digest(value: Value<'_>) -> Result<&str, InputError> {
    let value = value.ascii()?;
    need(
        rava_source::identity::valid_digest(value),
        "lock digest is invalid",
    )?;
    Ok(value)
}
fn array(value: Value<'_>, maximum: usize) -> Result<(), InputError> {
    value.array()?;
    need(
        value.count() <= maximum,
        "lock array exceeds its record bound",
    )
}
fn empty(value: Value<'_>) -> Result<(), InputError> {
    array(value, 0)
}
fn path(value: &str) -> Result<(), InputError> {
    need(
        !value.is_empty()
            && !value.contains(['\\', '\0'])
            && value
                .split('/')
                .all(|part| !matches!(part, "" | "." | "..")),
        "lock path needs relative POSIX components",
    )
}
fn ordered_digest_rows(value: Value<'_>, field: &str, maximum: usize) -> Result<(), InputError> {
    array(value, maximum)?;
    let mut previous = None;
    for row in value.array()? {
        let current = digest(row.field(field)?)?;
        need(
            previous.is_none_or(|previous| previous < current),
            "lock digest rows are duplicated or unordered",
        )?;
        previous = Some(current);
    }
    Ok(())
}
fn ordered_text_rows(
    value: Value<'_>,
    field: Option<&str>,
    maximum: usize,
    validate: impl Fn(&str) -> Result<(), InputError>,
    budget: &mut Budget,
) -> Result<(), InputError> {
    array(value, maximum)?;
    let mut previous: Option<String> = None;
    for row in value.array()? {
        let current = text(
            match field {
                Some(field) => row.field(field)?,
                None => row,
            },
            4096,
            budget,
        )?;
        validate(&current)?;
        need(
            previous.as_ref().is_none_or(|previous| previous < &current),
            "lock text rows are duplicated or unordered",
        )?;
        if let Some(previous) = previous.replace(current) {
            budget.used -= previous.capacity();
        }
    }
    if let Some(previous) = previous {
        budget.used -= previous.capacity();
    }
    Ok(())
}

#[cfg(test)]
mod tests;
