//! Human presentation of the same selected facts retained by schema four.
use rava_source::{
    diagnostic::{Explanation, FactValue},
    evidence::{FailureRelation, OmissionCause, PopulationExtent, WriteProgress},
    identity::{InlineType, ModuleIdentity, SymbolKey},
};
use std::fmt::Write as _;

fn symbol(key: &SymbolKey) -> String {
    let domain = match &key.module {
        ModuleIdentity::Project { domain }
        | ModuleIdentity::Local { domain, .. }
        | ModuleIdentity::Published { domain, .. }
        | ModuleIdentity::Standard { domain, .. } => Some(domain.as_str()),
        ModuleIdentity::Standalone { domain } => domain.as_deref(),
        ModuleIdentity::Core { .. } => None,
    };
    crate::text(
        &domain
            .into_iter()
            .chain(key.name.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join("."),
    )
}

fn ty(form: &InlineType) -> String {
    match form {
        InlineType::Named { declaration, .. } => symbol(declaration),
        InlineType::Opaque { .. } => "private type".into(),
        InlineType::Function { .. } => "function".into(),
        InlineType::Validated { .. } => "validated value".into(),
        InlineType::Parameter { ordinal, .. } => format!("type parameter {ordinal}"),
    }
}

pub(super) fn write(out: &mut String, explanation: &Explanation) {
    let numbered = !explanation.causes.is_empty()
        || explanation
            .facts
            .iter()
            .any(|fact| matches!(fact.value, FactValue::RelatedFailure { .. }));
    for (index, fact) in explanation.facts.iter().enumerate().take(64) {
        let line = match &fact.value {
            FactValue::FailureReason {
                type_identity,
                case_identity,
            } => {
                format!(
                    "Reason: {}.",
                    case_identity
                        .as_ref()
                        .map_or_else(|| ty(&type_identity.form), |case| symbol(&case.key))
                )
            }
            FactValue::FailureContext {
                operation,
                origin,
                context_type,
            } => {
                let operation = operation
                    .as_ref()
                    .map(|operation| format!(" for {}", symbol(&operation.key)))
                    .unwrap_or_default();
                format!(
                    "Context: {} ({}){operation}.",
                    ty(&context_type.form),
                    origin.name()
                )
            }
            FactValue::WriteProgress { state } => match state {
                WriteProgress::NoWrite => "Write progress: no bytes written.".into(),
                WriteProgress::PartialWrite { bytes } => {
                    format!("Write progress: {} bytes written.", bytes.as_str())
                }
                WriteProgress::CommitUnknown => "Write progress: commitment unknown.".into(),
            },
            FactValue::ServiceProgress {
                state,
                receipt_present,
            } => format!(
                "Service progress: {}; receipt {}.",
                state.name(),
                if *receipt_present {
                    "present"
                } else {
                    "absent"
                }
            ),
            FactValue::PersistenceProgress { completed } => {
                format!("Persistence progress: {}.", completed.name())
            }
            FactValue::RuleResult { name, passed, .. } => format!(
                "Rule {}: {}.",
                crate::text(name),
                if *passed { "satisfied" } else { "violated" }
            ),
            FactValue::PopulationObservation {
                visited,
                satisfied,
                failed,
                extent,
                total,
            } => format!(
                "Population: {} visited, {} satisfied, {} failed; {}{}.",
                visited.as_str(),
                satisfied.as_str(),
                failed.as_str(),
                match extent {
                    PopulationExtent::Complete => "complete",
                    PopulationExtent::Prefix => "prefix",
                },
                total
                    .as_ref()
                    .map(|total| format!(", total {}", total.as_str()))
                    .unwrap_or_default()
            ),
            FactValue::RelatedFailure {
                relation,
                root_fact,
            } => format!(
                "Related {} failure: evidence {}.",
                match relation {
                    FailureRelation::Cleanup => "cleanup",
                    FailureRelation::Concurrent => "concurrent",
                },
                root_fact + 1
            ),
            FactValue::EvidenceOmitted { cause, amount } => format!(
                "Evidence omitted: {}{}.",
                match cause {
                    OmissionCause::Protected => "protected",
                    OmissionCause::Unavailable => "unavailable",
                    OmissionCause::Limit => "limit reached",
                },
                amount
                    .as_ref()
                    .map(|amount| format!(" ({})", amount.as_str()))
                    .unwrap_or_default()
            ),
            _ => continue,
        };
        if numbered {
            let _ = write!(out, "\nEvidence {}: {line}\n", index + 1);
        } else {
            let _ = write!(out, "\n{line}\n");
        }
        for (_, cause) in explanation
            .causes
            .iter()
            .filter(|(child, _)| *child == index)
            .take(4)
        {
            let _ = writeln!(out, "Caused by evidence {}.", cause + 1);
        }
    }
}
