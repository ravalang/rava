//! Workspace failures retain immutable diagnostic objects through the editor boundary.
use rava_source::{
    Diagnostic, SourceSnapshot,
    diagnostic::{Explanation, FactValue, Reason},
};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

/// Layout diagnostics use caller coordinates, never internal formatted snapshots.
pub(crate) fn format_output(source: &SourceSnapshot, causes: &[Diagnostic]) -> Diagnostic {
    let at = source
        .span(0..0)
        .expect("the start of a source is a valid insertion point");
    let mut explanation = Explanation::new(Reason::FormatOutput);
    explanation.fact(
        FactValue::Source {
            name: source.name().into(),
            byte_offset: Some(0),
            byte_length: Some(source.text().len()),
        },
        Some(at),
    );
    explanation.fact(
        FactValue::Operation("validate formatted source".into()),
        Some(at),
    );
    explanation.fact(FactValue::Requirement {
        rule: "R068".into(),
        detail: "Formatted text must parse within the same source and syntax limits before it is returned or published.".into(),
    }, Some(at));
    let details = causes
        .iter()
        .map(|d| d.message.as_ref())
        .collect::<Vec<_>>()
        .join(" ");
    explanation.fact(
        FactValue::External {
            operation: "validate generated layout".into(),
            detail: details.clone(),
        },
        None,
    );
    for cause in causes {
        if let Some(evidence) = &cause.explanation {
            for fact in &evidence.facts {
                if matches!(fact.value, FactValue::Budget { .. }) {
                    explanation.fact(fact.value.clone(), None);
                }
            }
        }
    }
    let mut diagnostic = Diagnostic::error(
        "E_FORMAT",
        "Rava cannot produce a valid formatted layout for this file.",
    )
    .explained(explanation);
    diagnostic.rule = Some("R068");
    diagnostic.labels.push(rava_source::Label {
        span: at,
        primary: true,
        message: "The original source is preserved.".into(),
    });
    diagnostic.notes.push(details);
    diagnostic.notes.push(
        "Keep the current layout or split this source into smaller modules before formatting."
            .into(),
    );
    diagnostic
}

#[derive(Clone, Debug)]
pub struct WorkspaceError {
    pub diagnostics: Vec<Diagnostic>,
    pub sources: Vec<Arc<SourceSnapshot>>,
}
impl WorkspaceError {
    pub fn new(diagnostics: Vec<Diagnostic>, sources: Vec<Arc<SourceSnapshot>>) -> Self {
        Self {
            diagnostics,
            sources,
        }
    }
    pub fn single(diagnostic: Diagnostic) -> Self {
        Self::new(vec![diagnostic], vec![])
    }
    pub fn requirement(reason: Reason, input: &str, operation: &str, requirement: &str) -> Self {
        let mut e = Explanation::new(reason);
        e.fact(
            FactValue::Source {
                name: input.into(),
                byte_offset: None,
                byte_length: None,
            },
            None,
        );
        e.fact(FactValue::Operation(operation.into()), None);
        e.fact(
            FactValue::Requirement {
                rule: "R069".into(),
                detail: requirement.into(),
            },
            None,
        );
        let mut d = Diagnostic::error(
            "E_WORKSPACE",
            format!("Rava could not {operation} `{input}`."),
        )
        .explained(e);
        d.rule = Some("R069");
        d.notes.push(requirement.into());
        Self::single(d)
    }
    pub fn limit(name: &str, maximum: usize, observed: usize) -> Self {
        let mut e = Explanation::new(Reason::WorkspaceLimit);
        e.fact(
            FactValue::Operation("retain editor documents and analysis".into()),
            None,
        );
        e.fact(
            FactValue::Budget {
                name: name.into(),
                maximum: Some(maximum as u64),
                observed: Some(observed as u64),
            },
            None,
        );
        let mut d = Diagnostic::error(
            "E_LIMIT",
            format!("The editor needs {observed} {name}; the supported limit is {maximum}."),
        )
        .explained(e);
        d.rule = Some("R069");
        d.notes.push(
            "Reduce the open workspace or configure its cache within the supported limits.".into(),
        );
        Self::single(d)
    }
    pub fn version(uri: &str, current: i64, received: i64) -> Self {
        let mut error = Self::requirement(
            Reason::WorkspaceVersion,
            uri,
            "apply this document update",
            "A document update must have a version greater than the current open version.",
        );
        let e = error.diagnostics[0].explanation.as_mut().unwrap();
        e.fact(
            FactValue::Bounds {
                domain: "document version".into(),
                minimum: current.checked_add(1).map(|n| n.to_string()),
                maximum: Some(i64::MAX.to_string()),
                observed: received.to_string(),
            },
            None,
        );
        e.fact(
            FactValue::Name {
                spelling: current.to_string(),
                namespace: "current document version".into(),
            },
            None,
        );
        error.diagnostics[0].notes.push(format!(
            "Current version: {current}. Received version: {received}."
        ));
        error
    }
    pub fn json(&self) -> Vec<Value> {
        let sources = rava_diagnostics::Sources::new(self.sources.iter().map(Arc::as_ref));
        self.diagnostics
            .iter()
            .map(|d| rava_diagnostics::diagnostic_json(&sources, d))
            .collect()
    }
    pub fn lsp_diagnostics(&self, fallback: &str) -> BTreeMap<String, Vec<Value>> {
        let mut analysis = crate::workspace::Analysis::default();
        for source in &self.sources {
            analysis.add_source(source.clone());
        }
        analysis.add_diagnostics(&self.diagnostics, fallback);
        analysis.diagnostics
    }
}
impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.diagnostics
            .iter()
            .map(rava_diagnostics::message)
            .collect::<Vec<_>>()
            .join("\n\n")
            .fmt(f)
    }
}
impl std::error::Error for WorkspaceError {}
