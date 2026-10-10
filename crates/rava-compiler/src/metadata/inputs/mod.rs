//! One canonical Inputs projection shared by exports and checked analysis bindings.
use super::*;
use rava_source::diagnostic::{Explanation, FactValue, Reason};
use serde::Serialize;
use serde_json::Value;
use std::mem::size_of;
mod storage;

/// Measure a borrowed canonical JSON tree before allocating its decoded values.
pub fn canonical_inputs_decoded_storage(bytes: &[u8], maximum: usize) -> Result<usize, usize> {
    storage::decoded(bytes, maximum)
}

const MAX_METADATA: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

pub struct CanonicalInputs {
    document: Value,
    bytes: Vec<u8>,
    snapshot: String,
}
impl CanonicalInputs {
    pub fn document(&self) -> &Value {
        &self.document
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn snapshot(&self) -> &str {
        &self.snapshot
    }
    pub fn into_document(self) -> (Value, String) {
        (self.document, self.snapshot)
    }
}

/// Canonical Inputs admitted alongside the caller's complete live metadata.
pub struct AdmittedInputs {
    inputs: CanonicalInputs,
    metadata_bytes: usize,
}
impl AdmittedInputs {
    pub fn inputs(&self) -> &CanonicalInputs {
        &self.inputs
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn into_parts(self) -> (CanonicalInputs, usize) {
        (self.inputs, self.metadata_bytes)
    }
    /// Release the canonical preimage while retaining the exported Inputs tree.
    pub fn into_document_parts(self) -> (Value, String, usize) {
        let bytes = self.metadata_bytes - self.inputs.bytes.capacity();
        (self.inputs.document, self.inputs.snapshot, bytes)
    }
}

/// `retained_metadata_bytes` includes the caller, checked model and graph.
pub fn canonical_inputs_with_retained(
    checked: &CheckedMetadata,
    version: u64,
    retained_metadata_bytes: usize,
) -> Result<AdmittedInputs, Diagnostic> {
    project_admitted(checked, version, MAX_METADATA, retained_metadata_bytes)
}

pub fn canonical_inputs(
    checked: &CheckedMetadata,
    version: u64,
) -> Result<CanonicalInputs, Diagnostic> {
    project(checked, version, MAX_METADATA)
}

#[derive(Serialize)]
struct Header<'a> {
    toolchain: &'a Toolchain,
    language_profile: &'a str,
    configuration_digest: &'a str,
    modules: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    identity_profile: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    package_graph: Option<()>,
}
#[derive(Serialize)]
struct Row<'a> {
    module: (),
    source_digest: &'a str,
    interface_digest: &'a str,
}
fn project(
    checked: &CheckedMetadata,
    version: u64,
    maximum: usize,
) -> Result<CanonicalInputs, Diagnostic> {
    let mut retained = storage::retained_inputs(&checked.inputs);
    if let MetadataIdentity::ResolvedV2(Some(graph)) = &checked.identity {
        retained = retained
            .saturating_add(graph.metadata_bytes())
            .saturating_add(2 * size_of::<usize>());
    }
    project_admitted(checked, version, maximum, retained).map(|value| value.inputs)
}
fn project_admitted(
    checked: &CheckedMetadata,
    version: u64,
    maximum: usize,
    retained: usize,
) -> Result<AdmittedInputs, Diagnostic> {
    let context = checked.wire_context().map_err(|_| {
        failure(
            checked,
            Reason::MetadataReference,
            "A metadata identity differs from its checked package profile.",
        )
    })?;
    if !matches!(version, 1 | 3)
        || version == 1 && (checked.requires_schema3 || context.profile() != "project-v1")
    {
        return Err(failure(
            checked,
            Reason::MetadataVersion,
            "This checked model requires an available metadata schema; source concepts use version 3.",
        ));
    }
    let mut budget = Budget {
        checked,
        used: 0,
        maximum: maximum.min(MAX_METADATA),
    };
    budget.add(retained)?;
    budget.add(size_of::<AdmittedInputs>())?;
    let header = Header {
        toolchain: &checked.inputs.toolchain,
        language_profile: &checked.inputs.language_profile,
        configuration_digest: &checked.inputs.configuration_digest,
        modules: [],
        identity_profile: (version == 3).then_some(context.profile()),
        package_graph: (version == 3).then_some(()),
    };
    let mut document = budget.value(&header)?;
    if version == 3
        && let Some(graph) = context.graph()
    {
        let length = graph.wire_len(MAX_EXPORT_BYTES).map_err(|_| {
            limit(
                checked,
                "canonical Inputs bytes",
                MAX_EXPORT_BYTES,
                MAX_EXPORT_BYTES + 1,
            )
        })?;
        budget.add(length)?;
        let bytes = graph.wire_bytes(length).map_err(|_| {
            failure(
                checked,
                Reason::MetadataReference,
                "The checked package graph could not be encoded.",
            )
        })?;
        budget.add(bytes.capacity().saturating_sub(length))?;
        document["package_graph"] = budget.decoded(&bytes)?;
        budget.release(bytes.capacity());
    }
    let mut rows: Vec<(Vec<u8>, Value)> = budget.vector(checked.inputs.modules.len())?;
    for module in &checked.inputs.modules {
        let length = context
            .module_len(&module.module, MAX_EXPORT_BYTES)
            .map_err(|_| {
                failure(
                    checked,
                    Reason::MetadataReference,
                    "An Inputs module differs from its checked package profile.",
                )
            })?;
        budget.add(length)?;
        let bytes = context.encode_module(&module.module, length).map_err(|_| {
            failure(
                checked,
                Reason::MetadataReference,
                "An Inputs module could not be encoded.",
            )
        })?;
        budget.add(bytes.capacity().saturating_sub(length))?;
        let identity = budget.decoded(&bytes)?;
        let mut row = budget.value(&Row {
            module: (),
            source_digest: &module.source_digest,
            interface_digest: &module.interface_digest,
        })?;
        row["module"] = identity;
        rows.push((bytes, row));
    }
    rows.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if rows.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(failure(
            checked,
            Reason::MetadataReference,
            "Inputs contain duplicate module identities.",
        ));
    }
    let mut modules = budget.vector(rows.len())?;
    let rows_storage = rows.capacity() * size_of::<(Vec<u8>, Value)>();
    for (bytes, row) in rows {
        budget.release(bytes.capacity());
        modules.push(row);
    }
    budget.release(rows_storage);
    document["modules"] = Value::Array(modules);
    // One measured borrowed-entry workspace remains live beside the tree and
    // the growing canonical output.
    let length =
        rava_source::canonical::encoded_len(&document, MAX_EXPORT_BYTES).map_err(|_| {
            limit(
                checked,
                "canonical Inputs bytes",
                MAX_EXPORT_BYTES,
                MAX_EXPORT_BYTES + 1,
            )
        })?;
    let mut prepared = rava_source::canonical::Prepared::new(&document, length, budget.remaining())
        .map_err(|_| budget.limit(budget.maximum.saturating_add(1)))?;
    let scratch = prepared.metadata_bytes();
    budget.add(scratch)?;
    let output = length.max(8).saturating_mul(3);
    budget.add(output.saturating_add(64))?;
    let bytes = prepared.encode().map_err(|_| {
        failure(
            checked,
            Reason::MetadataReference,
            "Inputs could not be canonically encoded.",
        )
    })?;
    if bytes.capacity() > output {
        budget.add(bytes.capacity() - output)?;
    }
    let mut snapshot = String::new();
    snapshot
        .try_reserve_exact(64)
        .map_err(|_| budget.limit(budget.maximum + 1))?;
    budget.add(snapshot.capacity().saturating_sub(64))?;
    {
        use sha2::{Digest, Sha256};
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for byte in Sha256::digest(&bytes) {
            snapshot.push(HEX[usize::from(byte >> 4)] as char);
            snapshot.push(HEX[usize::from(byte & 15)] as char);
        }
    }
    drop(prepared);
    budget.release(scratch);
    if output > bytes.capacity() {
        budget.release(output - bytes.capacity());
    }
    Ok(AdmittedInputs {
        inputs: CanonicalInputs {
            document,
            bytes,
            snapshot,
        },
        metadata_bytes: budget.used - retained,
    })
}

struct Budget<'a> {
    checked: &'a CheckedMetadata,
    used: usize,
    maximum: usize,
}
impl Budget<'_> {
    fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    fn add(&mut self, amount: usize) -> Result<(), Diagnostic> {
        let observed = self.used.saturating_add(amount);
        if observed > self.maximum {
            return Err(self.limit(observed));
        }
        self.used = observed;
        Ok(())
    }
    fn release(&mut self, amount: usize) {
        self.used -= amount;
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.add(count.saturating_mul(size_of::<T>()))?;
        let mut rows = Vec::new();
        rows.try_reserve_exact(count)
            .map_err(|_| self.limit(self.maximum + 1))?;
        self.add(
            rows.capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(rows)
    }
    fn value(&mut self, value: &impl Serialize) -> Result<Value, Diagnostic> {
        let bytes = projected_json_storage(value, self.remaining())
            .map_err(|n| self.limit(self.used.saturating_add(n)))?;
        self.add(bytes)?;
        serde_json::to_value(value).map_err(|_| {
            failure(
                self.checked,
                Reason::MetadataReference,
                "Inputs projection could not be represented.",
            )
        })
    }
    fn decoded(&mut self, bytes: &[u8]) -> Result<Value, Diagnostic> {
        // Serde's reusable escaped-string buffer may grow geometrically. Its
        // maximum is bounded by the already admitted canonical input length.
        let scratch = bytes.len().saturating_mul(2).max(8);
        self.add(scratch)?;
        let storage = storage::decoded(bytes, self.remaining())
            .map_err(|n| self.limit(self.used.saturating_add(n)))?;
        self.add(storage)?;
        let value = serde_json::from_slice(bytes).map_err(|_| {
            failure(
                self.checked,
                Reason::MetadataReference,
                "A canonical Inputs record could not be decoded.",
            )
        })?;
        self.release(scratch);
        Ok(value)
    }
    fn limit(&self, observed: usize) -> Diagnostic {
        limit(
            self.checked,
            "canonical Inputs metadata bytes",
            self.maximum,
            observed,
        )
    }
}
fn limit(checked: &CheckedMetadata, name: &str, maximum: usize, observed: usize) -> Diagnostic {
    let mut error = failure(
        checked,
        Reason::MetadataLimit,
        "Canonical Inputs exceed their admitted allowance.",
    );
    if let Some(explanation) = &mut error.explanation {
        explanation.fact(
            FactValue::Budget {
                name: name.into(),
                maximum: Some(maximum as u64),
                observed: Some(observed as u64),
            },
            error.labels.first().map(|l| l.span),
        );
    }
    error
}

fn failure(checked: &CheckedMetadata, reason: Reason, detail: &str) -> Diagnostic {
    let source = checked
        .sources
        .first()
        .map(|source| source.snapshot.as_ref());
    let span = source.and_then(|s| s.span(0..0).ok());
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: source.map_or("metadata input", SourceSnapshot::name).into(),
            byte_offset: span.map(|_| 0),
            byte_length: span.map(|_| 0),
        },
        span,
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59".into(),
            detail: detail.into(),
        },
        span,
    );
    let diagnostic = span.map_or_else(
        || Diagnostic::error("E_METADATA", detail),
        |span| Diagnostic::at("E_METADATA", "Design 59", detail, span),
    );
    diagnostic.explained(explanation)
}

#[cfg(test)]
mod tests;
