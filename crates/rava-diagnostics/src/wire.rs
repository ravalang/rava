//! Bounded schema-4 diagnostic encoding for owned test transport.
use crate::Sources;
pub use crate::wire_decode::validate_diagnostic;
use rava_source::{Diagnostic, Severity, Span, diagnostic::*, evidence::WriteProgress};
use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};
use std::io::Write;

mod admitted;
pub use admitted::{AdmittedValue, AdmittedValueRef, AdmittedWireError};

pub const MAX_ENCODED_BYTES: usize = 65_536;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Limit,
    Allocation,
    Invalid(&'static str),
    Malformed,
}

macro_rules! fields {
    ($serializer:expr; $($key:literal => $value:expr),+ $(,)?) => {{
        let mut object = $serializer.serialize_map(Some([$($key),+].len()))?;
        $(object.serialize_entry($key, &$value)?;)+
        object.end()
    }};
}
struct Seq<I>(I);
impl<I> Serialize for Seq<I>
where
    I: Clone + Iterator,
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (min, max) = self.0.size_hint();
        let mut sequence = serializer.serialize_seq((Some(min) == max).then_some(min))?;
        for item in self.0.clone() {
            sequence.serialize_element(&item)?;
        }
        sequence.end()
    }
}
struct WriteState<'a>(&'a WriteProgress);
impl Serialize for WriteState<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            WriteProgress::NoWrite => fields!(serializer; "kind" => "no_write"),
            WriteProgress::CommitUnknown => fields!(serializer; "kind" => "commit_unknown"),
            WriteProgress::PartialWrite { bytes } => {
                fields!(serializer; "kind" => "partial_write", "bytes" => bytes.as_str())
            }
        }
    }
}
struct ValueRef<'a>(&'a FactValue);
impl Serialize for ValueRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            FactValue::FailureReason {
                type_identity,
                case_identity,
            } => {
                fields!(serializer; "kind" => "failure_reason","type_identity" => type_identity,"case_identity" => case_identity)
            }
            FactValue::FailureContext {
                operation,
                origin,
                context_type,
            } => {
                fields!(serializer; "kind" => "failure_context","operation" => operation,"origin" => origin.name(),"context_type" => context_type)
            }
            FactValue::WriteProgress { state } => {
                fields!(serializer; "kind" => "write_progress", "state" => WriteState(state))
            }
            FactValue::ServiceProgress {
                state,
                receipt_present,
            } => {
                fields!(serializer; "kind" => "service_progress","state" => state.name(),"receipt_present" => receipt_present)
            }
            FactValue::PersistenceProgress { completed } => {
                fields!(serializer; "kind" => "persistence_progress","completed" => completed.name())
            }
            FactValue::RuleResult {
                name,
                fingerprint,
                passed,
            } => {
                fields!(serializer; "kind" => "rule_result","name" => name,"fingerprint" => fingerprint,"passed" => passed)
            }
            FactValue::PopulationObservation {
                visited,
                satisfied,
                failed,
                extent,
                total,
            } => {
                fields!(serializer; "kind" => "population_observation","visited" => visited.as_str(),"satisfied" => satisfied.as_str(),"failed" => failed.as_str(),"extent" => extent.name(),"total" => total.as_ref().map(|n|n.as_str()))
            }
            FactValue::RelatedFailure {
                relation,
                root_fact,
            } => {
                fields!(serializer; "kind" => "related_failure","relation" => relation.name(),"root_fact" => root_fact)
            }
            FactValue::EvidenceOmitted { cause, amount } => {
                fields!(serializer; "kind" => "evidence_omitted","cause" => cause.name(),"amount" => amount.as_ref().map(|n|n.as_str()))
            }
            FactValue::Invariant {
                phase,
                check,
                subject,
                expected,
                observed,
            } => {
                fields!(serializer; "kind" => "invariant", "phase" => phase,"check" => check,"subject" => subject,"expected" => expected,"observed" => observed)
            }
            FactValue::Authority {
                grant,
                required,
                available,
                state,
            } => {
                fields!(serializer; "kind" => "authority","grant" => grant,"required" => required,"available" => available,"state" => state)
            }
            FactValue::Output {
                stage,
                stream,
                requested_bytes,
                written_bytes,
            } => {
                fields!(serializer; "kind" => "output", "stage" => stage, "stream" => stream, "requested_bytes" => requested_bytes, "written_bytes" => written_bytes)
            }
            FactValue::Publication {
                target,
                stage,
                published,
            } => {
                fields!(serializer; "kind" => "publication","target" => target,"stage" => stage,"published" => published)
            }
            FactValue::Process {
                stage,
                failure,
                executable,
                launched,
                exit_code,
                signal,
                detail_truncated,
            } => {
                fields!(serializer; "kind" => "process","stage" => stage,"failure" => failure,"executable" => executable,"launched" => launched,"exit_code" => exit_code,"signal" => signal,"detail_truncated" => detail_truncated)
            }
            FactValue::Document { format, context } => {
                fields!(serializer; "kind" => "document","format" => format,"context" => context)
            }
            FactValue::Bounds {
                domain,
                minimum,
                maximum,
                observed,
            } => {
                fields!(serializer; "kind" => "bounds","domain" => domain,"minimum" => minimum,"maximum" => maximum,"observed" => observed)
            }
            FactValue::QueryStage {
                operation,
                input,
                output,
                row,
            } => {
                fields!(serializer; "kind" => "query_stage","operation" => operation,"input" => input,"output" => output,"row" => row)
            }
            FactValue::Selection {
                path,
                segment,
                owner,
                traversed,
            } => {
                fields!(serializer; "kind" => "selection","path" => path,"segment" => segment,"owner" => owner,"traversed" => traversed)
            }
            FactValue::Rule { name, subject } => {
                fields!(serializer; "kind" => "rule","name" => name,"subject" => subject)
            }
            FactValue::Population {
                carrier,
                element,
                counting,
            } => {
                fields!(serializer; "kind" => "population","carrier" => carrier,"element" => element,"counting" => counting)
            }
            FactValue::Control {
                operation,
                enclosing,
                required_exits,
            } => {
                fields!(serializer; "kind" => "control","operation" => operation,"enclosing" => enclosing,"required_exits" => required_exits)
            }
            FactValue::TypePath(path) => fields!(serializer; "kind" => "type_path","path" => path),
            FactValue::Cycle { kind, nodes } => {
                fields!(serializer; "kind" => "cycle","category" => kind,"nodes" => nodes)
            }
            FactValue::Effects {
                required,
                available,
            } => {
                fields!(serializer; "kind" => "effects","required" => required,"available" => available)
            }
            FactValue::Source {
                name,
                byte_offset,
                byte_length,
            } => {
                fields!(serializer; "kind" => "source","name" => name,"byte_offset" => byte_offset,"byte_length" => byte_length)
            }
            FactValue::Syntax { expected, found } => {
                fields!(serializer; "kind" => "syntax","expected" => expected,"found" => found)
            }
            FactValue::Insertion { expected } => {
                fields!(serializer; "kind" => "insertion","expected_type" => expected)
            }
            FactValue::ExpectedType { value, requirement } => {
                fields!(serializer; "kind" => "expected_type","type" => value,"requirement" => requirement)
            }
            FactValue::ActualType(value) => {
                fields!(serializer; "kind" => "actual_type","type" => value)
            }
            FactValue::Binding {
                name,
                value_type,
                label,
            } => {
                fields!(serializer; "kind" => "binding","name" => name,"type" => value_type,"label" => label)
            }
            FactValue::Name {
                spelling,
                namespace,
            } => {
                fields!(serializer; "kind" => "name","spelling" => spelling,"namespace" => namespace)
            }
            FactValue::Alternatives {
                namespace,
                owner,
                names,
            } => {
                fields!(serializer; "kind" => "alternatives","namespace" => namespace,"owner" => owner,"names" => names)
            }
            FactValue::Symbol {
                name,
                namespace,
                value_type,
            } => {
                fields!(serializer; "kind" => "symbol","name" => name,"namespace" => namespace,"type" => value_type)
            }
            FactValue::Signature {
                name,
                parameters,
                result,
                effects,
            } => {
                fields!(serializer; "kind" => "signature","name" => name,"parameters" => parameters,"result" => result,"effects" => effects)
            }
            FactValue::Shape { owner, members } => {
                fields!(serializer; "kind" => "shape","owner" => owner,"members" => members)
            }
            FactValue::Arity {
                role,
                expected,
                actual,
            } => {
                fields!(serializer; "kind" => "arity","role" => role,"expected" => expected,"actual" => actual)
            }
            FactValue::Operation(value) => {
                fields!(serializer; "kind" => "operation","name" => value)
            }
            FactValue::Cases {
                owner,
                covered,
                missing,
            } => {
                fields!(serializer; "kind" => "cases","owner" => owner,"covered" => covered,"missing" => missing)
            }
            FactValue::Case {
                name,
                payload,
                covered,
            } => {
                fields!(serializer; "kind" => "case","name" => name,"payload_type" => payload,"covered" => covered)
            }
            FactValue::Labels { accepted, supplied } => {
                fields!(serializer; "kind" => "labels","accepted" => accepted,"supplied" => supplied)
            }
            FactValue::Transfer {
                name,
                path,
                operation,
                action,
                conditional,
            } => {
                fields!(serializer; "kind" => "transfer","name" => name,"path" => path,"operation" => operation,"action" => action.name(),"conditional" => conditional)
            }
            FactValue::Budget {
                name,
                maximum,
                observed,
            } => {
                fields!(serializer; "kind" => "budget","name" => name,"maximum" => maximum,"observed" => observed)
            }
            FactValue::Requirement { rule, detail } => {
                fields!(serializer; "kind" => "requirement","rule" => rule,"detail" => detail)
            }
            FactValue::External { operation, detail } => {
                fields!(serializer; "kind" => "external","operation" => operation,"detail" => detail)
            }
        }
    }
}

struct Location<'a, 's>(&'a Sources<'s>, Span, Option<&'a rava_source::Label>);
impl Serialize for Location<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let source = self.0.get(self.1);
        let start = source.and_then(|s| s.position(self.1.range().start).ok());
        let end = source.and_then(|s| s.position(self.1.range().end).ok());
        let mut object = serializer.serialize_map(Some(if self.2.is_some() { 13 } else { 11 }))?;
        object.serialize_entry("source", &source.map(|s| s.name()))?;
        object.serialize_entry("file_id", &self.1.file().number())?;
        object.serialize_entry("revision", &self.1.revision().number())?;
        object.serialize_entry("start", &self.1.range().start)?;
        object.serialize_entry("end", &self.1.range().end)?;
        object.serialize_entry("line", &start.map(|p| p.line))?;
        object.serialize_entry("column", &start.map(|p| p.scalar_column))?;
        object.serialize_entry("utf16_column", &start.map(|p| p.utf16_column))?;
        object.serialize_entry("end_line", &end.map(|p| p.line))?;
        object.serialize_entry("end_column", &end.map(|p| p.scalar_column))?;
        object.serialize_entry("end_utf16_column", &end.map(|p| p.utf16_column))?;
        if let Some(label) = self.2 {
            object.serialize_entry("primary", &label.primary)?;
            object.serialize_entry("message", &label.message)?;
        }
        object.end()
    }
}
struct FactRef<'a, 's>(&'a Sources<'s>, &'a Fact);
impl Serialize for FactRef<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fact = self.1;
        fields!(serializer; "value" => ValueRef(&fact.value), "clipped_fields" => &fact.clipped_fields,
            "origin" => fact.origin.map(|s| Location(self.0, s, None)),
            "knowledge" => match fact.knowledge {Knowledge::Established => "established", Knowledge::Incomplete => "incomplete", Knowledge::Conflicting => "conflicting"})
    }
}
struct EditRef<'a, 's>(&'a Sources<'s>, &'a SourceEdit);
impl Serialize for EditRef<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        fields!(serializer; "location" => Location(self.0, self.1.span, None), "replacement" => &self.1.replacement)
    }
}
struct Revision(Span);
impl Serialize for Revision {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        fields!(serializer; "file_id" => self.0.file().number(), "revision" => self.0.revision().number())
    }
}
struct Validation<'a>(
    &'a Explanation,
    &'a Proposal,
    ValidationScope,
    ValidationResult,
);
impl Serialize for Validation<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut object = serializer.serialize_map(Some(3))?;
        object.serialize_entry(
            "scope",
            &match self.2 {
                ValidationScope::Constraint => "constraint",
                ValidationScope::EnclosingBody => "enclosing_body",
            },
        )?;
        object.serialize_entry(
            "result",
            &match self.3 {
                ValidationResult::Checked => "checked",
                ValidationResult::Incomplete => "incomplete",
            },
        )?;
        if self.0.validation_sources.is_empty() {
            object.serialize_entry(
                "source_revisions",
                &Seq(self.1.edits.iter().map(|e| Revision(e.span))),
            )?;
        } else {
            object.serialize_entry(
                "source_revisions",
                &Seq(self.0.validation_sources.iter().copied().map(Revision)),
            )?;
        }
        object.end()
    }
}
struct ProposalRef<'a, 's>(&'a Sources<'s>, &'a Explanation, &'a Proposal);
impl Serialize for ProposalRef<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let p = self.2;
        fields!(serializer; "kind" => match p.kind {ProposalKind::Hint => "hint", ProposalKind::Example => "example", ProposalKind::Template => "template"},
            "message" => &p.message, "preview" => &p.preview,
            "preview_changes" => Seq(p.preview_changes.iter().map(|r| [r.start, r.end])),
            "assumption" => &p.assumption, "evidence" => &p.evidence,
            "edits" => Seq(p.edits.iter().map(|e| EditRef(self.0, e))),
            "validation" => p.validation.map(|(scope, result)| Validation(self.1, p, scope, result)))
    }
}
struct ExplanationRef<'a, 's>(&'a Sources<'s>, &'a Explanation);
impl Serialize for ExplanationRef<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let e = self.1;
        fields!(serializer; "schema_version" => ANALYSIS_SCHEMA_VERSION,
            "source_presentation" => match e.source_presentation {SourcePresentation::Excerpt => "excerpt", SourcePresentation::LocationOnly => "location_only"},
            "reason" => e.reason.id(), "family" => e.family.name(),
            "facts" => Seq(e.facts.iter().map(|f| FactRef(self.0, f))), "causes" => &e.causes,
            "assistance_truncated" => e.assistance_truncated, "assistance_work" => e.assistance_work,
            "proposals" => Seq(e.proposals.iter().map(|p| ProposalRef(self.0, e, p))))
    }
}
struct Clipping<'a>(&'a Diagnostic);
impl Serialize for Clipping<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        fields!(serializer; "message" => self.0.presentation_clipping.message,
            "notes" => Seq((0..self.0.notes.len()).map(|i| self.0.presentation_clipping.notes.get(i).copied().unwrap_or(false))))
    }
}
/// A borrowed schema-4 value suitable for the C06 bounded frame writer.
pub struct DiagnosticRef<'a, 's> {
    pub sources: &'a Sources<'s>,
    pub diagnostic: &'a Diagnostic,
}
impl Serialize for DiagnosticRef<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let d = self.diagnostic;
        let primary = d.labels.iter().find(|l| l.primary).or(d.labels.first());
        fields!(serializer; "code" => d.code, "rule" => d.rule,
            "severity" => match d.severity {Severity::Error => "error", Severity::Warning => "warning"},
            "message" => &d.message, "presentation_clipping" => Clipping(d),
            "source" => primary.and_then(|l| self.sources.get(l.span)).map(|s| s.name()),
            "labels" => Seq(d.labels.iter().map(|l| Location(self.sources, l.span, Some(l)))),
            "notes" => &d.notes, "explanation" => d.explanation.as_ref().map(|e| ExplanationRef(self.sources, e)))
    }
}

struct Bounded {
    bytes: Vec<u8>,
    limit: usize,
    failure: Option<WireError>,
}
impl Write for Bounded {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let requested = self.bytes.len().checked_add(bytes.len());
        let Some(requested) = requested.filter(|&n| n <= self.limit) else {
            self.failure = Some(WireError::Limit);
            return Err(std::io::Error::other("diagnostic encoded-byte limit"));
        };
        if requested > self.bytes.capacity() {
            let capacity = self
                .bytes
                .capacity()
                .max(256)
                .saturating_mul(2)
                .max(requested)
                .min(self.limit);
            if self
                .bytes
                .try_reserve_exact(capacity - self.bytes.len())
                .is_err()
            {
                self.failure = Some(WireError::Allocation);
                return Err(std::io::Error::other("diagnostic allocation"));
            }
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub fn encode_diagnostic(
    sources: &Sources<'_>,
    diagnostic: &Diagnostic,
    limit: usize,
) -> Result<Vec<u8>, WireError> {
    if let Some(explanation) = &diagnostic.explanation {
        if explanation.facts.len() > rava_source::evidence::MAX_FACTS
            || explanation.causes.len() > rava_source::evidence::MAX_EDGES
        {
            return Err(WireError::Limit);
        }
        explanation.validate().map_err(WireError::Invalid)?;
    }
    if diagnostic.presentation_clipping.notes.len() > diagnostic.notes.len() {
        return Err(WireError::Invalid("presentation clipping length"));
    }
    let mut output = Bounded {
        bytes: Vec::new(),
        limit: limit.min(MAX_ENCODED_BYTES),
        failure: None,
    };
    let value = DiagnosticRef {
        sources,
        diagnostic,
    };
    serde_json::to_writer(&mut output, &value)
        .map_err(|_| output.failure.unwrap_or(WireError::Malformed))?;
    Ok(output.bytes)
}

/// Input size is checked before parser allocation; duplicate object members are
/// rejected before schema validation can observe a shadowed field.
pub fn decode_diagnostic(bytes: &[u8]) -> Result<serde_json::Value, WireError> {
    let value = decode_value(bytes, MAX_ENCODED_BYTES)?;
    validate_diagnostic(&value)?;
    Ok(value)
}

/// Strict bounded JSON for the surrounding private test envelope. Its caller
/// validates the envelope schema after duplicate-member rejection.
pub fn decode_value(bytes: &[u8], limit: usize) -> Result<serde_json::Value, WireError> {
    if bytes.len() > limit.min(MAX_ENCODED_BYTES) {
        return Err(WireError::Limit);
    }
    let value = serde_json::from_slice::<UniqueValue>(bytes)
        .map_err(|_| WireError::Malformed)?
        .0;
    Ok(value)
}

/// Optional evidence is narrowed on the retained diagnostic itself, so every
/// later consumer sees the same facts and explicit Limit marker. The C06 caller
/// supplies the remaining byte allowance after its mandatory envelope fields.
pub fn encode_narrowed(
    sources: &Sources<'_>,
    diagnostic: &mut Diagnostic,
    limit: usize,
) -> Result<Vec<u8>, WireError> {
    loop {
        match encode_diagnostic(sources, diagnostic, limit) {
            Ok(bytes) => return Ok(bytes),
            Err(WireError::Limit) => {}
            Err(error) => return Err(error),
        }
        let Some(explanation) = diagnostic.explanation.as_mut() else {
            return Err(WireError::Limit);
        };
        let removed_note = diagnostic.notes.pop().is_some();
        if removed_note {
            diagnostic
                .presentation_clipping
                .notes
                .truncate(diagnostic.notes.len());
        }
        let removed_proposal = !removed_note && explanation.proposals.pop().is_some();
        let changed =
            rava_source::evidence::narrow_retained(explanation, !removed_note && !removed_proposal)
                .map_err(|error| match error {
                    rava_source::evidence::EvidenceError::Allocation => WireError::Allocation,
                    rava_source::evidence::EvidenceError::Limit => WireError::Limit,
                    rava_source::evidence::EvidenceError::Invalid(message) => {
                        WireError::Invalid(message)
                    }
                })?;
        if !changed {
            return Err(WireError::Limit);
        }
    }
}

struct UniqueValue(serde_json::Value);
impl<'de> serde::Deserialize<'de> for UniqueValue {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueValue;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unique-key JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
                serde_json::Number::from_f64(value)
                    .map(|n| UniqueValue(n.into()))
                    .ok_or_else(|| E::custom("nonfinite JSON"))
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
                Ok(UniqueValue(value.into()))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(UniqueValue(serde_json::Value::Null))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                self.visit_unit()
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut input: A,
            ) -> Result<Self::Value, A::Error> {
                let mut values = Vec::new();
                while let Some(UniqueValue(value)) = input.next_element()? {
                    values.push(value);
                }
                Ok(UniqueValue(values.into()))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut input: A,
            ) -> Result<Self::Value, A::Error> {
                use serde::de::Error;
                let mut values = serde_json::Map::new();
                while let Some(key) = input.next_key::<String>()? {
                    if values.contains_key(&key) {
                        return Err(A::Error::custom("duplicate JSON key"));
                    }
                    values.insert(key, input.next_value::<UniqueValue>()?.0);
                }
                Ok(UniqueValue(values.into()))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}
