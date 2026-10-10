//! Resolved occurrences retained for rule dependency and original-type queries.
use super::{super::semantic::Origins, storage::RetainedSize};
use rava_core::{SemanticArgument, SemanticFact, SemanticFactDetails};
use rava_source::Diagnostic;

pub(super) fn add_origins(values: &Origins, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    size.map(values)?;
    for ((_, _, _, _, role), fact) in values {
        size.text(role)?;
        add_fact(fact, size)?;
    }
    Ok(())
}
fn optional(value: &Option<String>, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    if let Some(value) = value {
        size.text(value)?;
    }
    Ok(())
}
fn add_fact(value: &SemanticFact, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    let SemanticFact {
        kind: _,
        span: _,
        definition: _,
        identity,
        display_type,
        effects,
        details,
    } = value;
    size.text(identity)?;
    optional(display_type, size)?;
    size.vector(effects)?;
    for effect in effects {
        size.text(effect)?;
    }
    match details {
        SemanticFactDetails::Declaration { role } | SemanticFactDetails::Reference { role } => {
            size.text(role)
        }
        SemanticFactDetails::Call {
            arguments,
            type_arguments,
        } => {
            size.vector(arguments)?;
            for SemanticArgument {
                label,
                parameter,
                ty,
                span: _,
            } in arguments
            {
                size.text(label)?;
                size.text(parameter)?;
                size.text(ty)?;
            }
            size.vector(type_arguments)?;
            for (parameter, ty) in type_arguments {
                size.text(parameter)?;
                size.text(ty)?;
            }
            Ok(())
        }
        SemanticFactDetails::Projection { owner_type, field } => {
            size.text(owner_type)?;
            size.text(field)
        }
        SemanticFactDetails::QueryStage {
            row_binding,
            row_type,
            input_type,
            output_type,
            parallel_requested: _,
            execution_schedule: _,
        } => {
            size.text(row_binding)?;
            size.text(row_type)?;
            size.text(input_type)?;
            size.text(output_type)
        }
        SemanticFactDetails::Vocabulary {
            selector,
            counting_policy,
            threshold,
            fingerprint,
            dependencies,
        } => {
            for value in [selector, counting_policy, threshold, fingerprint] {
                optional(value, size)?;
            }
            size.vector(dependencies)?;
            for dependency in dependencies {
                size.text(dependency)?;
            }
            Ok(())
        }
        SemanticFactDetails::Exit {
            target_kind,
            target,
        } => {
            size.text(target_kind)?;
            size.text(target)
        }
    }
}

#[cfg(test)]
mod tests;
