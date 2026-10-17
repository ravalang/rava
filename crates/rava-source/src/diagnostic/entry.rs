//! The same launch requirement for native and reference execution.
use super::{Explanation, FactValue, Proposal, ProposalKind, Reason};
use crate::{Diagnostic, Label, Span};
pub fn package_selection(candidates: &[String]) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageEntry);
    e.fact(
        FactValue::Name {
            spelling: "main".into(),
            namespace: "package entry".into(),
        },
        None,
    );
    e.fact(
        FactValue::Alternatives {
            namespace: "compiled function".into(),
            owner: None,
            names: candidates.to_vec(),
        },
        None,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R065".into(),
            detail:
                "A default package entry requires exactly one monomorphic, zero-parameter main."
                    .into(),
        },
        None,
    );
    let mut d =
        Diagnostic::error("E_ENTRY", "This package needs an explicit entry function.").explained(e);
    d.rule = Some("R065");
    d.notes.push("Select the function to run with `--entry Domain.function`. Capability parameters also need explicit grant selections at launch.".into());
    if !candidates.is_empty() {
        d.notes
            .push(format!("Compiled functions: {}.", candidates.join(", ")));
    }
    d
}
pub fn missing() -> Diagnostic {
    let mut e = Explanation::new(Reason::EntryRequirement);
    e.fact(FactValue::Operation("launch main".into()), None);
    e.fact(
        FactValue::Name {
            spelling: "main".into(),
            namespace: "entry function".into(),
        },
        None,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R073".into(),
            detail: "Running a program requires an entry function named main.".into(),
        },
        None,
    );
    e.proposals.push(Proposal {
        kind: ProposalKind::Template,
        preferred: false,
        needs_ownership_check: false,
        message: "Add an entry function that calls the program you want to run:".into(),
        preview: "def main() ret Unit =\n  ⟨program operations⟩\n  return ()".into(),
        preview_changes: vec![],
        assumption: None,
        edits: vec![],
        evidence: vec![0, 1, 2],
        validation: None,
    });
    let mut d = Diagnostic::error("E_ENTRY", "This program has no `main` to run.").explained(e);
    d.rule = Some("R073");
    d
}
pub fn parameters(invalid: &[(String, String, Span)], allowed: &[&str]) -> Diagnostic {
    let mut e = Explanation::new(Reason::EntryRequirement);
    e.fact(FactValue::Operation("launch main".into()), None);
    e.fact(
        FactValue::Requirement {
            rule: "R073".into(),
            detail: "The launcher supplies capabilities to main through explicit grants.".into(),
        },
        None,
    );
    e.fact(
        FactValue::Alternatives {
            namespace: "entry capability".into(),
            owner: Some("main".into()),
            names: allowed.iter().map(|s| (*s).into()).collect(),
        },
        None,
    );
    let mut d = Diagnostic::error(
        "E_ENTRY",
        "The launcher cannot supply these ordinary values to `main`.",
    );
    d.rule = Some("R073");
    for (label, ty, span) in invalid {
        e.fact(
            FactValue::Binding {
                name: label.clone(),
                value_type: ty.clone(),
                label: Some(label.clone()),
            },
            Some(*span),
        );
        d.labels.push(Label {
            span: *span,
            message: format!("`{label}:` requires {ty}; the launcher supplies capabilities"),
            primary: d.labels.is_empty(),
        });
    }
    d.notes.push("Accept a capability here and read the needed input through it, or move the ordinary parameter to a function called by `main`.".into());
    d.explained(e)
}

/// An `Option of` grant entry parameter in a language before 0.0.3, which first admits it.
pub fn optional_grant_language(label: &str, ty: &str, span: Span, language: &str) -> Diagnostic {
    let mut e = Explanation::new(Reason::EntryRequirement);
    e.fact(FactValue::Operation("launch main".into()), None);
    e.fact(
        FactValue::Requirement {
            rule: "R073".into(),
            detail: "An optional grant parameter needs language 0.0.3.".into(),
        },
        Some(span),
    );
    let mut d = Diagnostic::error(
        "E_ENTRY",
        format!("`{label}:` is an optional grant, which language {language} does not admit."),
    );
    d.rule = Some("R073");
    d.labels.push(Label {
        span,
        message: format!("`{label}:` is {ty}"),
        primary: true,
    });
    d.notes.push(
        "Select `language = \"0.0.3\"` in rava.toml, or take the grant itself and require it."
            .into(),
    );
    d.explained(e)
}
