use super::*;
use rava_source::diagnostic::{Explanation, FactValue, Reason};

pub(super) fn invalid(at: Option<Span>, name: &str, detail: &str) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::BackendToolchain);
    explanation.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "configured host input".into(),
        },
        at,
    );
    diagnostics::requirement(&mut explanation, "R065", detail, at);
    diagnostics::finish(
        "E_TOOLCHAIN",
        "R065",
        detail,
        at,
        explanation,
        "Review the explicitly selected host catalog, configuration and local input paths, then repeat the command.",
    )
}
pub(super) fn host_error(error: LoadError, at: Option<Span>) -> Diagnostic {
    match error {
        LoadError::Configuration(error) if error.limit.is_some() => {
            let limit = error.limit.unwrap();
            diagnostics::limit(
                limit.resource,
                limit.maximum as u64,
                limit.observed as u64,
                at,
            )
        }
        LoadError::Configuration(error) => invalid(at, error.field, error.detail),
        LoadError::InputsMissing => invalid(
            at,
            "host input",
            "A file required by the selected host catalog is missing.",
        ),
        LoadError::Changed => invalid(
            at,
            "host input",
            "A selected host input changed while Rava was reading it.",
        ),
        LoadError::Invalid(detail) => invalid(at, "host selection", detail),
        LoadError::Io(error) => invalid(
            at,
            "host input",
            &format!("Rava could not read the selected host input: {error}."),
        ),
    }
}
pub(super) fn store_error(error: StoreError, at: Option<Span>) -> Diagnostic {
    let detail = match error.failure {
        StoreFailure::Missing => "The selected input cache is missing a required file or directory.".into(),
        StoreFailure::Invalid => "The input cache needs a private directory owned by this user and ordinary, singly linked files.".into(),
        StoreFailure::Changed => "A retained cache input changed during this command.".into(),
        StoreFailure::Integrity => "A retained input differs from its recorded digest.".into(),
        StoreFailure::Limit => "The retained input exceeds the available metadata allowance.".into(),
        StoreFailure::Io(error) => format!("Rava could not read the selected input cache: {error}."),
    };
    invalid(at, error.stage, &detail)
}
