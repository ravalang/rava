//! One Worker2 terminal frame joined to retained capsule and original sources.
use super::evidence::ExampleEvidence;
use rava_diagnostics::{
    test_sources::{AdmittedDiagnostic, EvidenceSources, SourceMap, SourceSelection},
    wire::{AdmittedValue, AdmittedWireError, WireError},
};
use rava_host::{
    test_capsule::{Capsule2, ExampleRef, SymbolRef, TestIdentity},
    test_process::{FrameKind, STATE_LIMIT},
};
use rava_source::{
    configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES},
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
};
use serde_json::Value;
use std::mem::size_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TerminalAssertion {
    Passed,
    Failed,
    NotObserved,
}
#[derive(Debug)]
pub(crate) struct AdmittedTerminal {
    assertion: Option<TerminalAssertion>,
    diagnostics: Vec<AdmittedDiagnostic>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
impl AdmittedTerminal {
    pub(crate) fn assertion(&self) -> Option<TerminalAssertion> {
        self.assertion
    }
    pub(crate) fn diagnostics(&self) -> &[AdmittedDiagnostic] {
        &self.diagnostics
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
struct Budget {
    maximum: usize,
    used: usize,
    peak: usize,
}
impl Budget {
    fn reserve(&mut self, bytes: usize) -> Result<(), AdmittedWireError> {
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            return Err(AdmittedWireError::Limit(ConfigurationLimit {
                resource: "test terminal metadata bytes",
                maximum: self.maximum,
                observed,
            }));
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted terminal owner");
    }
    fn child<T>(&self, result: Result<T, AdmittedWireError>) -> Result<T, AdmittedWireError> {
        result.map_err(|error| match error {
            AdmittedWireError::Limit(limit) => AdmittedWireError::Limit(ConfigurationLimit {
                resource: limit.resource,
                maximum: self.maximum,
                observed: self.used.saturating_add(limit.observed),
            }),
            other => other,
        })
    }
    fn retain(&mut self, bytes: usize, peak: usize) -> Result<(), AdmittedWireError> {
        let temporary = peak.checked_sub(bytes).expect("child retained below peak");
        self.reserve(peak)?;
        self.release(temporary);
        Ok(())
    }
}
// SourceMap::with_evidence uses the pinned SHA-256 core (eight words, block
// counter, one block buffer), digest/hex arrays and borrowed alias iterators.
// Include compression word/round storage beside those values. The reader's
// other frames hold only references, container headers and scalar loop state.
const HASH_WORKSPACE: usize = size_of::<([u32; 8], u64, [u8; 64], usize)>()
    + size_of::<[u8; 96]>()
    + 4 * size_of::<[u32; 16]>();
const WORKSPACE: usize = HASH_WORKSPACE
    + size_of::<Budget>()
    + size_of::<Option<EvidenceSources<'static>>>()
    + size_of::<AdmittedDiagnostic>()
    + 4 * size_of::<std::slice::Iter<'static, Value>>()
    + 32 * size_of::<usize>();
fn invalid(detail: &'static str) -> AdmittedWireError {
    WireError::Invalid(detail).into()
}
fn fields(value: &Value, names: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == names.len() && names.iter().all(|name| object.contains_key(*name))
    })
}
fn module(value: &Value, expected: &ModuleIdentity) -> bool {
    let origin = value["origin"].as_str();
    match expected {
        ModuleIdentity::Project { domain } => {
            fields(value, &["origin", "domain"])
                && origin == Some("project")
                && value["domain"].as_str() == Some(domain)
        }
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => {
            fields(value, &["origin", "instance", "domain"])
                && origin
                    == Some(if matches!(expected, ModuleIdentity::Local { .. }) {
                        "local"
                    } else {
                        "published"
                    })
                && value["instance"].as_str() == Some(instance)
                && value["domain"].as_str() == Some(domain)
        }
        ModuleIdentity::Standalone { domain } => {
            fields(value, &["origin", "domain"])
                && origin == Some("standalone")
                && match domain {
                    Some(domain) => value["domain"].as_str() == Some(domain),
                    None => value["domain"].is_null(),
                }
        }
        ModuleIdentity::Core { catalog_digest } => {
            fields(value, &["origin", "catalog_digest"])
                && origin == Some("core")
                && value["catalog_digest"].as_str() == Some(catalog_digest)
        }
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => {
            fields(value, &["origin", "bundle_digest", "domain"])
                && origin == Some("standard")
                && value["bundle_digest"].as_str() == Some(bundle_digest)
                && value["domain"].as_str() == Some(domain)
        }
    }
}
fn key(value: &Value, expected: &SymbolKey) -> bool {
    let kind = match expected.kind {
        SymbolKind::Function => "function",
        SymbolKind::Record => "record",
        SymbolKind::Variant => "variant",
        SymbolKind::Alias => "alias",
        SymbolKind::Noun => "noun",
        SymbolKind::Members => "members",
        SymbolKind::Rule => "rule",
        SymbolKind::Constant => "constant",
        SymbolKind::Field => "field",
        SymbolKind::Case => "case",
        SymbolKind::Builtin => "builtin",
    };
    fields(value, &["module", "kind", "name"])
        && value["kind"].as_str() == Some(kind)
        && module(&value["module"], &expected.module)
        && value["name"].as_array().is_some_and(|names| {
            names.len() == expected.name.len()
                && names
                    .iter()
                    .zip(&expected.name)
                    .all(|(a, b)| a.as_str() == Some(b))
        })
}
fn symbol(value: &Value, expected: &SymbolRef) -> bool {
    fields(value, &["snapshot", "key"])
        && value["snapshot"].as_str() == Some(&expected.snapshot)
        && key(&value["key"], &expected.key)
}
fn same_test(value: &Value, expected: &TestIdentity) -> bool {
    match expected {
        TestIdentity::Symbol(expected) => symbol(value, expected),
        TestIdentity::Example(ExampleRef { owner, example }) => {
            fields(value, &["owner", "example"])
                && symbol(&value["owner"], owner)
                && value["example"].as_str() == Some(example)
        }
    }
}
fn envelope(
    capsule: &Capsule2,
    sources: &SourceMap,
    kind: FrameKind,
    value: &Value,
) -> Result<Option<TerminalAssertion>, AdmittedWireError> {
    let binding = &capsule.binding;
    if capsule.version != 2
        || capsule.schema != "rava.test-capsule"
        || binding.identity_profile != "resolved-v2"
        || sources.snapshot() != binding.snapshot
        || value["version"].as_u64() != Some(2)
        || value["identity_profile"] != "resolved-v2"
        || value["snapshot"].as_str() != Some(&binding.snapshot)
        || value["export_digest"].as_str() != Some(&binding.export_digest)
    {
        return Err(invalid(
            "terminal frame differs from its capsule profile or snapshot",
        ));
    }
    let assertion = match kind {
        FrameKind::PreparationFailure => {
            if !fields(
                value,
                &[
                    "schema",
                    "version",
                    "identity_profile",
                    "snapshot",
                    "export_digest",
                    "prepared_digest",
                    "diagnostics",
                ],
            ) || value["schema"] != "rava.test-preparation"
                || value["prepared_digest"].as_str() != Some(&capsule.prepared_digest)
            {
                return Err(invalid("preparation frame differs from its capsule"));
            }
            None
        }
        FrameKind::Result => {
            if !fields(
                value,
                &[
                    "schema",
                    "version",
                    "identity_profile",
                    "snapshot",
                    "export_digest",
                    "test",
                    "assertion",
                    "diagnostics",
                ],
            ) || value["schema"] != "rava.test-result"
                || !same_test(&value["test"], &binding.test)
            {
                return Err(invalid("result frame differs from its selected test"));
            }
            Some(match value["assertion"].as_str() {
                Some("passed") => TerminalAssertion::Passed,
                Some("failed") => TerminalAssertion::Failed,
                Some("not_observed") => TerminalAssertion::NotObserved,
                _ => return Err(invalid("terminal assertion")),
            })
        }
    };
    if !value["diagnostics"].is_array() {
        return Err(invalid("terminal diagnostic array"));
    }
    Ok(assertion)
}

/// Caller counts capsule, SourceMap, selection, checked evidence and raw bytes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn restore_terminal(
    capsule: &Capsule2,
    sources: &SourceMap,
    evidence: Option<&ExampleEvidence<'_>>,
    selection: &[SourceSelection<'_>],
    kind: FrameKind,
    bytes: &[u8],
    remaining_metadata: usize,
) -> Result<AdmittedTerminal, AdmittedWireError> {
    let mut budget = Budget {
        maximum: remaining_metadata.min(MAX_CONFIGURATION_BYTES),
        used: 0,
        peak: 0,
    };
    budget.reserve(size_of::<AdmittedTerminal>() + WORKSPACE)?;
    let input = budget.child(AdmittedValue::decode(
        bytes,
        STATE_LIMIT,
        budget.remaining(),
    ))?;
    budget.retain(input.metadata_bytes(), input.peak_metadata_bytes())?;
    let assertion = envelope(capsule, sources, kind, input.value())?;
    let diagnostics = {
        let checked = evidence
            .map(|context| sources.with_evidence(context))
            .transpose()?;
        let values = input
            .root()
            .get("diagnostics")
            .expect("checked diagnostic array");
        let count = values
            .value()
            .as_array()
            .expect("checked diagnostic array")
            .len();
        budget.reserve(count.saturating_mul(size_of::<AdmittedDiagnostic>()))?;
        let mut diagnostics = Vec::new();
        diagnostics
            .try_reserve_exact(count)
            .map_err(|_| WireError::Allocation)?;
        budget.reserve(
            (diagnostics.capacity() - count).saturating_mul(size_of::<AdmittedDiagnostic>()),
        )?;
        for index in 0..count {
            let value = values.at(index).expect("checked diagnostic index");
            let (code, rule) = crate::testing_render::static_names(value.value())?;
            let diagnostic = budget.child(if let Some(checked) = &checked {
                checked.restore_admitted_at(value, code, rule, selection, budget.remaining())
            } else {
                sources.restore_admitted_at(value, code, rule, selection, budget.remaining())
            })?;
            budget.retain(
                diagnostic.metadata_bytes(),
                diagnostic.peak_metadata_bytes(),
            )?;
            diagnostics.push(diagnostic);
            budget.release(size_of::<AdmittedDiagnostic>());
        }
        diagnostics
    };
    let wire_bytes = input.metadata_bytes();
    drop(input);
    budget.release(wire_bytes);
    budget.release(WORKSPACE);
    Ok(AdmittedTerminal {
        assertion,
        diagnostics,
        metadata_bytes: budget.used,
        peak_metadata_bytes: budget.peak,
    })
}

#[cfg(test)]
pub(super) mod tests;

const PROJECTION_WORKSPACE: usize = WORKSPACE
    + size_of::<rava_diagnostics::test_sources::example::ExampleProjection<'static>>()
    + 2 * size_of::<rava_source::canonical::records::Writer<'static>>()
    + 3 * size_of::<
        [(
            &'static str,
            &'static dyn rava_source::canonical::records::Record,
        ); 3],
    >()
    + 64;
impl AdmittedTerminal {
    /// Includes this whole terminal; capsule, original map and prepared evidence
    /// stay in the caller's external baseline through every element replacement.
    pub(crate) fn project_example(
        mut self,
        capsule: &Capsule2,
        sources: &SourceMap,
        evidence: &ExampleEvidence<'_>,
        allowance_including_self: usize,
    ) -> Result<Self, AdmittedWireError> {
        let mut budget = Budget {
            maximum: allowance_including_self.min(MAX_CONFIGURATION_BYTES),
            used: 0,
            peak: 0,
        };
        budget.reserve(self.metadata_bytes)?;
        budget.reserve(PROJECTION_WORKSPACE)?;
        {
            let projection = evidence.projection(capsule, sources)?;
            for diagnostic in &mut self.diagnostics {
                let previous = diagnostic.metadata_bytes();
                let external = budget
                    .used
                    .checked_sub(previous)
                    .expect("terminal contains exact diagnostic owner");
                diagnostic
                    .project_example(&projection, sources, budget.maximum - external)
                    .map_err(|error| match error {
                        AdmittedWireError::Limit(limit) => {
                            AdmittedWireError::Limit(ConfigurationLimit {
                                resource: limit.resource,
                                maximum: budget.maximum,
                                observed: external.saturating_add(limit.observed),
                            })
                        }
                        other => other,
                    })?;
                budget.release(previous);
                budget.retain(
                    diagnostic.metadata_bytes(),
                    diagnostic.peak_metadata_bytes(),
                )?;
            }
        }
        budget.release(PROJECTION_WORKSPACE);
        self.metadata_bytes = budget.used;
        self.peak_metadata_bytes = self.peak_metadata_bytes.max(budget.peak);
        Ok(self)
    }
}
