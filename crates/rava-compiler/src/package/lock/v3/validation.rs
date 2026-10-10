//! Recompute every retained lock field from checked original inputs.
use super::{GraphShapeError, LockDocument, METADATA, producer::CheckedLock};
use crate::package::{
    Package,
    local::{
        envelope::{CheckedLocalEnvelope, CheckedPriorLocalGraph, restored::StoredLocalRequest},
        identity,
        inputs::LocalMetadataBudget,
    },
};
use rava_host::source_files::store::InputStore;
use rava_source::{
    Diagnostic, Span,
    canonical_input::Value,
    configuration::CheckedConfiguration,
    native::{LockedNative, NativeObservation, NativeSelection},
};
use std::{mem::size_of, sync::Arc};

pub(crate) struct ValidatedLocalLock {
    checked: CheckedLock,
    native: LockedNative,
}
impl ValidatedLocalLock {
    #[cfg(test)]
    pub(crate) fn checked(&self) -> &CheckedLock {
        &self.checked
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.checked.metadata_bytes() + size_of::<Self>() + native_bytes(&self.native)
    }
    /// The lock's native selections, which the host rechecks.
    pub(crate) fn native(&self) -> &LockedNative {
        &self.native
    }
}
fn native_bytes(native: &LockedNative) -> usize {
    native.selections.capacity() * (size_of::<NativeSelection>() + 7 * 64 + 1024)
        + native.observations.capacity() * (size_of::<NativeObservation>() + 64 + 128)
}
/// The stored `native` and `observations` arrays, whose shape the document
/// reader admitted. Construction then checks them against the package.
fn stored_native(
    root: Value<'_>,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<LockedNative, Diagnostic> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StoredObservation {
        authority: String,
        #[allow(dead_code)]
        kind: String,
        next_review: rava_source::native::Timestamp,
        observed_at: rava_source::native::Timestamp,
        record_digest: rava_source::package_identity::Digest,
    }
    let rows = field(root, "native", at)?;
    let observations = field(root, "observations", at)?;
    let mut native = LockedNative {
        selections: Vec::with_capacity(rows.count()),
        observations: Vec::with_capacity(observations.count()),
    };
    budget.reserve(native_bytes(&native), at)?;
    for row in rows.array().map_err(|e| invalid(at, e.0))? {
        native.selections.push(
            serde_json::from_slice(row.canonical_bytes())
                .map_err(|_| invalid(at, "A native selection has an invalid shape."))?,
        );
    }
    for row in observations.array().map_err(|e| invalid(at, e.0))? {
        let stored: StoredObservation = serde_json::from_slice(row.canonical_bytes())
            .map_err(|_| invalid(at, "A trust observation has an invalid shape."))?;
        native.observations.push(NativeObservation {
            authority: stored.authority,
            record_digest: stored.record_digest,
            observed_at: stored.observed_at,
            next_review: stored.next_review,
        });
    }
    Ok(native)
}
fn invalid(at: Option<Span>, detail: &str) -> Diagnostic {
    super::producer::invalid(at, detail)
}
fn field<'a>(value: Value<'a>, key: &str, at: Option<Span>) -> Result<Value<'a>, Diagnostic> {
    value.field(key).map_err(|e| invalid(at, e.0))
}
fn text(value: Value<'_>, at: Option<Span>) -> Result<&str, Diagnostic> {
    value.ascii().map_err(|e| invalid(at, e.0))
}
pub(super) fn wire(
    value: Value<'_>,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<Vec<u8>, Diagnostic> {
    let bytes = value.canonical_bytes();
    let length = bytes.len().saturating_add(1);
    if length > super::MAXIMUM {
        return Err(crate::package::diagnostics::limit(
            "lock graph bytes",
            super::MAXIMUM as u64,
            length as u64,
            at,
        ));
    }
    let mut result = identity::vector(length, budget, at)?;
    result.extend_from_slice(bytes);
    result.push(b'\n');
    Ok(result)
}
pub(super) fn cached_failure(at: Option<Span>, mut error: Diagnostic) -> Diagnostic {
    // Restored snapshots belong to cache reconstruction. Locate failures in
    // the current caller's manifest, where the selected lock can be changed.
    if error.code == "E_LIMIT" {
        if let Some(at) = at {
            for label in &mut error.labels {
                label.span = at;
            }
        } else {
            error.labels.clear();
        }
        if let Some(explanation) = &mut error.explanation {
            for fact in &mut explanation.facts {
                fact.origin = at;
            }
            explanation.validation_sources.clear();
            explanation.proposals.clear();
        }
        error
    } else {
        invalid(at, &error.message)
    }
}

/// `retained` includes the Package, original lock buffer and caller-owned data.
/// The provider admits one exact host-approved Configuration in `remaining` bytes.
pub(crate) fn validate(
    package: &Package,
    bytes: &[u8],
    store: &InputStore,
    retained: usize,
    configuration: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
) -> Result<ValidatedLocalLock, Vec<Diagnostic>> {
    validate_with(package, bytes, store, retained, configuration, false)
}

/// `validate` for the previous lock a refresh restores: its recorded native
/// selections stand, as `CheckedLock::build_with_recorded_native` says.
pub(crate) fn validate_previous(
    package: &Package,
    bytes: &[u8],
    store: &InputStore,
    retained: usize,
    configuration: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
) -> Result<ValidatedLocalLock, Vec<Diagnostic>> {
    validate_with(package, bytes, store, retained, configuration, true)
}

fn validate_with(
    package: &Package,
    bytes: &[u8],
    store: &InputStore,
    retained: usize,
    mut configuration: impl FnMut(&str, usize) -> Result<Arc<CheckedConfiguration>, Diagnostic>,
    recorded: bool,
) -> Result<ValidatedLocalLock, Vec<Diagnostic>> {
    let at = package.manifest_source.span(0..0).ok();
    let mut budget = LocalMetadataBudget::from_retained(retained.max(package.metadata_bytes()), at)
        .map_err(|e| vec![e])?;
    let setup = (|| -> Result<_, Diagnostic> {
        budget.reserve(size_of::<ValidatedLocalLock>(), at)?;
        let document = LockDocument::read_admitted(bytes, budget.used()).map_err(|e| match e {
            GraphShapeError::Input(e) => invalid(at, e.0),
            GraphShapeError::Metadata(observed) => crate::package::diagnostics::limit(
                "lock validation metadata bytes",
                METADATA as u64,
                observed as u64,
                at,
            ),
        })?;
        budget = LocalMetadataBudget::from_retained(document.metadata_bytes(), at)?;
        let current = package
            .configuration()
            .ok_or_else(|| invalid(at, "Lock validation requires a selected Configuration."))?;
        let graph = package
            .resolved_sources()
            .ok_or_else(|| invalid(at, "Lock validation requires checked local sources."))?;
        if !document.matches_configuration(current) {
            return Err(invalid(
                at,
                "The lock selects a different Configuration from this package.",
            ));
        }
        let selected = field(document.root(), "graph", at)?;
        let request = StoredLocalRequest::open(
            store,
            text(field(selected, "request_digest", at)?, at)?,
            budget.used(),
            at,
        )?;
        budget.reserve(request.metadata_bytes(), at)?;
        if request.configuration_digest() != current.digest() {
            return Err(invalid(
                at,
                "The retained request selects a different Configuration from this lock.",
            ));
        }
        let graph_bytes = wire(selected, &mut budget, at)?;
        Ok((document, current, graph, request, graph_bytes))
    })()
    .map_err(|e| vec![e])?;
    let (document, current, graph, request, graph_bytes) = setup;
    let view = request.inspect(budget.used(), at).map_err(|e| vec![e])?;
    budget
        .reserve(view.metadata_bytes(), at)
        .map_err(|e| vec![e])?;
    let previous = view.previous();
    let prior = (|| -> Result<_, Diagnostic> {
        if previous.null() {
            return Ok(None);
        }
        let previous_bytes = wire(previous, &mut budget, at)?;
        let key = text(field(previous, "request_digest", at)?, at)?;
        let prior_request = StoredLocalRequest::open(store, key, budget.used(), at)?;
        let prior_digest = text(
            field(previous, "selected_build_configuration_digest", at)?,
            at,
        )?;
        if prior_request.configuration_digest().as_str() != prior_digest {
            return Err(invalid(
                at,
                "The previous graph and retained request select different Configurations.",
            ));
        }
        let reused = prior_digest == current.digest().as_str();
        let prior_configuration = if reused {
            current.clone()
        } else {
            configuration(
                prior_digest,
                budget
                    .remaining()
                    .saturating_sub(prior_request.metadata_bytes()),
            )?
        };
        if prior_configuration.digest().as_str() != prior_digest {
            return Err(invalid(
                at,
                "The Configuration provider returned a different retained selection.",
            ));
        }
        let retained = if reused {
            budget
                .used()
                .checked_sub(current.metadata_bytes() + 2 * size_of::<usize>())
                .ok_or_else(|| {
                    invalid(
                        at,
                        "The current Configuration receipt is absent from the package baseline.",
                    )
                })?
        } else {
            budget.used()
        };
        let restored = prior_request
            .restore(store, prior_configuration, retained, at)
            .map_err(|e| cached_failure(at, e))?;
        budget = LocalMetadataBudget::from_retained(restored.metadata_bytes(), at)?;
        Ok(Some((restored, previous_bytes)))
    })()
    .map_err(|e| vec![e])?;
    let prior_checked = match &prior {
        Some((restored, previous_bytes)) => {
            let p = restored.package();
            let checked = CheckedPriorLocalGraph::admit(
                p.resolved_sources().expect("restored local graph"),
                p.configuration().expect("restored Configuration"),
                previous_bytes,
                budget.remaining(),
            )
            .map_err(|e| vec![cached_failure(at, e)])?;
            budget
                .reserve(size_of::<CheckedPriorLocalGraph<'_>>(), at)
                .map_err(|e| vec![e])?;
            Some(checked)
        }
        None => None,
    };
    let envelope = CheckedLocalEnvelope::verify_stored(
        graph,
        current,
        request.bytes(),
        &graph_bytes,
        prior_checked.as_ref(),
        budget.remaining(),
    )
    .map_err(|e| vec![e])?;
    budget
        .reserve(envelope.metadata_bytes(), at)
        .map_err(|e| vec![e])?;
    let native = stored_native(document.root(), &mut budget, at).map_err(|e| vec![e])?;
    let checked = if recorded {
        CheckedLock::build_with_recorded_native(package, &envelope, budget.remaining(), &native)?
    } else {
        CheckedLock::build_with_native(package, &envelope, budget.remaining(), &native)?
    };
    if !checked.matches(&document) {
        return Err(vec![invalid(
            at,
            "The retained lock differs from the complete source and interface data checked for this package.",
        )]);
    }
    Ok(ValidatedLocalLock { checked, native })
}

#[cfg(test)]
mod tests;
