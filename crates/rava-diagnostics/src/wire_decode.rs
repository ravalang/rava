//! Strict validation of the retained schema-4 diagnostic wire object.
use super::wire::WireError;
use rava_source::{diagnostic::*, evidence::*};
use serde::de::DeserializeOwned;
use serde_json::Value;
pub(crate) mod schema;
pub(crate) mod typed;
use typed::{FieldReader, ReadError};

pub(crate) fn fields(value: &Value, expected: &[&str]) -> Result<(), WireError> {
    let object = value.as_object().ok_or(WireError::Malformed)?;
    if object.len() != expected.len() || expected.iter().any(|key| !object.contains_key(*key)) {
        return Err(WireError::Invalid("diagnostic fields"));
    }
    Ok(())
}
fn read<T: DeserializeOwned>(value: &Value, key: &str) -> Result<T, WireError> {
    serde_json::from_value(value.get(key).ok_or(WireError::Malformed)?.clone())
        .map_err(|_| WireError::Malformed)
}
pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, WireError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(WireError::Malformed)
}
fn nat(value: &Value) -> Result<Natural, WireError> {
    Natural::from_decimal(value.as_str().ok_or(WireError::Malformed)?, MAX_FIELD_BYTES)
        .map_err(|_| WireError::Invalid("diagnostic Nat"))
}
fn ownership(value: &Value, key: &str) -> Result<OwnershipAction, WireError> {
    match text(value, key)? {
        "transfer" => Ok(OwnershipAction::Transfer),
        "close" => Ok(OwnershipAction::Close),
        _ => Err(WireError::Malformed),
    }
}
pub(crate) fn fact_value(value: &Value) -> Result<FactValue, WireError> {
    fact_value_with(value, &mut FieldReader::Legacy).map_err(|error| match error {
        ReadError::Wire(error) => error,
        ReadError::Limit(_) => WireError::Limit,
    })
}
pub(crate) fn fact_value_with(
    value: &Value,
    reader: &mut FieldReader<'_>,
) -> Result<FactValue, ReadError> {
    Ok(match text(value, "kind")? {
        "invariant" => {
            fields(
                value,
                &["kind", "phase", "check", "subject", "expected", "observed"],
            )?;
            FactValue::Invariant {
                phase: reader.read(value, "phase")?,
                check: reader.read(value, "check")?,
                subject: reader.read(value, "subject")?,
                expected: reader.read(value, "expected")?,
                observed: reader.read(value, "observed")?,
            }
        }
        "authority" => {
            fields(value, &["kind", "grant", "required", "available", "state"])?;
            FactValue::Authority {
                grant: reader.read(value, "grant")?,
                required: reader.read(value, "required")?,
                available: reader.read(value, "available")?,
                state: reader.read(value, "state")?,
            }
        }
        "output" => {
            fields(
                value,
                &[
                    "kind",
                    "stage",
                    "stream",
                    "requested_bytes",
                    "written_bytes",
                ],
            )?;
            FactValue::Output {
                stage: reader.read(value, "stage")?,
                stream: reader.read(value, "stream")?,
                requested_bytes: reader.read(value, "requested_bytes")?,
                written_bytes: reader.read(value, "written_bytes")?,
            }
        }
        "publication" => {
            fields(value, &["kind", "target", "stage", "published"])?;
            FactValue::Publication {
                target: reader.read(value, "target")?,
                stage: reader.read(value, "stage")?,
                published: reader.read(value, "published")?,
            }
        }
        "process" => {
            fields(
                value,
                &[
                    "kind",
                    "stage",
                    "failure",
                    "executable",
                    "launched",
                    "exit_code",
                    "signal",
                    "detail_truncated",
                ],
            )?;
            FactValue::Process {
                stage: reader.read(value, "stage")?,
                failure: reader.read(value, "failure")?,
                executable: reader.read(value, "executable")?,
                launched: reader.read(value, "launched")?,
                exit_code: reader.read(value, "exit_code")?,
                signal: reader.read(value, "signal")?,
                detail_truncated: reader.read(value, "detail_truncated")?,
            }
        }
        "document" => {
            fields(value, &["kind", "format", "context"])?;
            FactValue::Document {
                format: reader.read(value, "format")?,
                context: reader.read(value, "context")?,
            }
        }
        "bounds" => {
            fields(value, &["kind", "domain", "minimum", "maximum", "observed"])?;
            FactValue::Bounds {
                domain: reader.read(value, "domain")?,
                minimum: reader.read(value, "minimum")?,
                maximum: reader.read(value, "maximum")?,
                observed: reader.read(value, "observed")?,
            }
        }
        "query_stage" => {
            fields(value, &["kind", "operation", "input", "output", "row"])?;
            FactValue::QueryStage {
                operation: reader.read(value, "operation")?,
                input: reader.read(value, "input")?,
                output: reader.read(value, "output")?,
                row: reader.read(value, "row")?,
            }
        }
        "selection" => {
            fields(value, &["kind", "path", "segment", "owner", "traversed"])?;
            FactValue::Selection {
                path: reader.read(value, "path")?,
                segment: reader.read(value, "segment")?,
                owner: reader.read(value, "owner")?,
                traversed: reader.read(value, "traversed")?,
            }
        }
        "rule" => {
            fields(value, &["kind", "name", "subject"])?;
            FactValue::Rule {
                name: reader.read(value, "name")?,
                subject: reader.read(value, "subject")?,
            }
        }
        "population" => {
            fields(value, &["kind", "carrier", "element", "counting"])?;
            FactValue::Population {
                carrier: reader.read(value, "carrier")?,
                element: reader.read(value, "element")?,
                counting: reader.read(value, "counting")?,
            }
        }
        "control" => {
            fields(value, &["kind", "operation", "enclosing", "required_exits"])?;
            FactValue::Control {
                operation: reader.read(value, "operation")?,
                enclosing: reader.read(value, "enclosing")?,
                required_exits: reader.read(value, "required_exits")?,
            }
        }
        "type_path" => {
            fields(value, &["kind", "path"])?;
            FactValue::TypePath(reader.read(value, "path")?)
        }
        "cycle" => {
            fields(value, &["kind", "category", "nodes"])?;
            FactValue::Cycle {
                kind: reader.read(value, "category")?,
                nodes: reader.read(value, "nodes")?,
            }
        }
        "effects" => {
            fields(value, &["kind", "required", "available"])?;
            FactValue::Effects {
                required: reader.read(value, "required")?,
                available: reader.read(value, "available")?,
            }
        }
        "source" => {
            fields(value, &["kind", "name", "byte_offset", "byte_length"])?;
            FactValue::Source {
                name: reader.read(value, "name")?,
                byte_offset: reader.read(value, "byte_offset")?,
                byte_length: reader.read(value, "byte_length")?,
            }
        }
        "syntax" => {
            fields(value, &["kind", "expected", "found"])?;
            FactValue::Syntax {
                expected: reader.read(value, "expected")?,
                found: reader.read(value, "found")?,
            }
        }
        "insertion" => {
            fields(value, &["kind", "expected_type"])?;
            FactValue::Insertion {
                expected: reader.read(value, "expected_type")?,
            }
        }
        "expected_type" => {
            fields(value, &["kind", "type", "requirement"])?;
            FactValue::ExpectedType {
                value: reader.read(value, "type")?,
                requirement: reader.read(value, "requirement")?,
            }
        }
        "actual_type" => {
            fields(value, &["kind", "type"])?;
            FactValue::ActualType(reader.read(value, "type")?)
        }
        "binding" => {
            fields(value, &["kind", "name", "type", "label"])?;
            FactValue::Binding {
                name: reader.read(value, "name")?,
                value_type: reader.read(value, "type")?,
                label: reader.read(value, "label")?,
            }
        }
        "name" => {
            fields(value, &["kind", "spelling", "namespace"])?;
            FactValue::Name {
                spelling: reader.read(value, "spelling")?,
                namespace: reader.read(value, "namespace")?,
            }
        }
        "alternatives" => {
            fields(value, &["kind", "namespace", "owner", "names"])?;
            FactValue::Alternatives {
                namespace: reader.read(value, "namespace")?,
                owner: reader.read(value, "owner")?,
                names: reader.read(value, "names")?,
            }
        }
        "symbol" => {
            fields(value, &["kind", "name", "namespace", "type"])?;
            FactValue::Symbol {
                name: reader.read(value, "name")?,
                namespace: reader.read(value, "namespace")?,
                value_type: reader.read(value, "type")?,
            }
        }
        "signature" => {
            fields(value, &["kind", "name", "parameters", "result", "effects"])?;
            FactValue::Signature {
                name: reader.read(value, "name")?,
                parameters: reader.read(value, "parameters")?,
                result: reader.read(value, "result")?,
                effects: reader.read(value, "effects")?,
            }
        }
        "shape" => {
            fields(value, &["kind", "owner", "members"])?;
            FactValue::Shape {
                owner: reader.read(value, "owner")?,
                members: reader.read(value, "members")?,
            }
        }
        "arity" => {
            fields(value, &["kind", "role", "expected", "actual"])?;
            FactValue::Arity {
                role: reader.read(value, "role")?,
                expected: reader.read(value, "expected")?,
                actual: reader.read(value, "actual")?,
            }
        }
        "operation" => {
            fields(value, &["kind", "name"])?;
            FactValue::Operation(reader.read(value, "name")?)
        }
        "cases" => {
            fields(value, &["kind", "owner", "covered", "missing"])?;
            FactValue::Cases {
                owner: reader.read(value, "owner")?,
                covered: reader.read(value, "covered")?,
                missing: reader.read(value, "missing")?,
            }
        }
        "case" => {
            fields(value, &["kind", "name", "payload_type", "covered"])?;
            FactValue::Case {
                name: reader.read(value, "name")?,
                payload: reader.read(value, "payload_type")?,
                covered: reader.read(value, "covered")?,
            }
        }
        "labels" => {
            fields(value, &["kind", "accepted", "supplied"])?;
            FactValue::Labels {
                accepted: reader.read(value, "accepted")?,
                supplied: reader.read(value, "supplied")?,
            }
        }
        "transfer" => {
            fields(
                value,
                &["kind", "name", "path", "operation", "action", "conditional"],
            )?;
            FactValue::Transfer {
                name: reader.read(value, "name")?,
                path: reader.read(value, "path")?,
                operation: reader.read(value, "operation")?,
                action: ownership(value, "action")?,
                conditional: reader.read(value, "conditional")?,
            }
        }
        "budget" => {
            fields(value, &["kind", "name", "maximum", "observed"])?;
            FactValue::Budget {
                name: reader.read(value, "name")?,
                maximum: reader.read(value, "maximum")?,
                observed: reader.read(value, "observed")?,
            }
        }
        "requirement" => {
            fields(value, &["kind", "rule", "detail"])?;
            FactValue::Requirement {
                rule: reader.read(value, "rule")?,
                detail: reader.read(value, "detail")?,
            }
        }
        "external" => {
            fields(value, &["kind", "operation", "detail"])?;
            FactValue::External {
                operation: reader.read(value, "operation")?,
                detail: reader.read(value, "detail")?,
            }
        }
        _ => return new_fact(value, reader),
    })
}
fn new_fact(value: &Value, reader: &mut FieldReader<'_>) -> Result<FactValue, ReadError> {
    Ok(match text(value, "kind")? {
        "failure_reason" => {
            fields(value, &["kind", "type_identity", "case_identity"])?;
            FactValue::FailureReason {
                type_identity: reader.read(value, "type_identity")?,
                case_identity: reader.read(value, "case_identity")?,
            }
        }
        "failure_context" => {
            fields(value, &["kind", "operation", "origin", "context_type"])?;
            FactValue::FailureContext {
                operation: reader.read(value, "operation")?,
                context_type: reader.read(value, "context_type")?,
                origin: match text(value, "origin")? {
                    "producer" => ObservationOrigin::Producer,
                    "caller" => ObservationOrigin::Caller,
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        "write_progress" => {
            fields(value, &["kind", "state"])?;
            let state = &value["state"];
            FactValue::WriteProgress {
                state: match text(state, "kind")? {
                    "no_write" => {
                        fields(state, &["kind"])?;
                        WriteProgress::NoWrite
                    }
                    "commit_unknown" => {
                        fields(state, &["kind"])?;
                        WriteProgress::CommitUnknown
                    }
                    "partial_write" => {
                        fields(state, &["kind", "bytes"])?;
                        WriteProgress::PartialWrite {
                            bytes: reader.natural(&state["bytes"])?,
                        }
                    }
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        "service_progress" => {
            fields(value, &["kind", "state", "receipt_present"])?;
            FactValue::ServiceProgress {
                state: match text(value, "state")? {
                    "not_submitted" => ServiceProgress::NotSubmitted,
                    "rejected" => ServiceProgress::Rejected,
                    "acknowledged" => ServiceProgress::Acknowledged,
                    "unknown" => ServiceProgress::Unknown,
                    _ => return Err(WireError::Malformed.into()),
                },
                receipt_present: reader.read(value, "receipt_present")?,
            }
        }
        "persistence_progress" => {
            fields(value, &["kind", "completed"])?;
            FactValue::PersistenceProgress {
                completed: match text(value, "completed")? {
                    "accepted" => PersistenceProgress::Accepted,
                    "written" => PersistenceProgress::Written,
                    "durable" => PersistenceProgress::Durable,
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        "rule_result" => {
            fields(value, &["kind", "name", "fingerprint", "passed"])?;
            FactValue::RuleResult {
                name: reader.read(value, "name")?,
                fingerprint: reader.read(value, "fingerprint")?,
                passed: reader.read(value, "passed")?,
            }
        }
        "population_observation" => {
            fields(
                value,
                &["kind", "visited", "satisfied", "failed", "extent", "total"],
            )?;
            FactValue::PopulationObservation {
                visited: reader.natural(&value["visited"])?,
                satisfied: reader.natural(&value["satisfied"])?,
                failed: reader.natural(&value["failed"])?,
                total: reader.optional_natural(&value["total"])?,
                extent: match text(value, "extent")? {
                    "complete" => PopulationExtent::Complete,
                    "prefix" => PopulationExtent::Prefix,
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        "related_failure" => {
            fields(value, &["kind", "relation", "root_fact"])?;
            FactValue::RelatedFailure {
                root_fact: reader.read(value, "root_fact")?,
                relation: match text(value, "relation")? {
                    "cleanup" => FailureRelation::Cleanup,
                    "concurrent" => FailureRelation::Concurrent,
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        "evidence_omitted" => {
            fields(value, &["kind", "cause", "amount"])?;
            FactValue::EvidenceOmitted {
                amount: reader.optional_natural(&value["amount"])?,
                cause: match text(value, "cause")? {
                    "protected" => OmissionCause::Protected,
                    "unavailable" => OmissionCause::Unavailable,
                    "limit" => OmissionCause::Limit,
                    _ => return Err(WireError::Malformed.into()),
                },
            }
        }
        _ => return Err(WireError::Invalid("diagnostic fact kind").into()),
    })
}

fn explanation(value: &Value, presentation_bytes: usize) -> Result<(), WireError> {
    let reason = schema::explanation(value)?;
    let facts = schema::array(&value["facts"])?;
    let mut decoded = Explanation::new(reason);
    decoded
        .facts
        .try_reserve_exact(facts.len())
        .map_err(|_| WireError::Allocation)?;
    for fact in facts {
        schema::fact(fact)?;
        decoded.facts.push(Fact {
            value: fact_value(&fact["value"])?,
            origin: None,
            clipped_fields: read(fact, "clipped_fields")?,
            knowledge: schema::knowledge(fact)?,
        });
    }
    decoded.causes = read(value, "causes")?;
    schema::retained_facts(&decoded, presentation_bytes)?;
    decoded.validate().map_err(WireError::Invalid)?;
    schema::cause_depth(&decoded)?;
    schema::proposals(&value["proposals"], facts.len(), schema::Revisions::Local)
}

/// Validate an already bounded, duplicate-key-checked transport value. The C06
/// envelope reader retains ownership of source-snapshot attachment checks.
pub fn validate_diagnostic(value: &Value) -> Result<(), WireError> {
    let presentation_bytes = schema::diagnostic(value)?;
    if !value["explanation"].is_null() {
        explanation(&value["explanation"], presentation_bytes)?;
    }
    Ok(())
}
