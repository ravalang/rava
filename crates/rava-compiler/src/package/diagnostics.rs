//! Package evidence is produced at the failing operation or relationship.
use rava_source::{
    Diagnostic, Label, Span,
    diagnostic::{
        Explanation, FactValue, Proposal, ProposalKind, Reason, SourceEdit, ValidationResult,
        ValidationScope,
    },
};
use std::path::Path;

pub(crate) fn import_context(domain: &str, span: Span) -> Diagnostic {
    // `RavaCodec` for `Rava.Codec`: a bundled module written without its dots.
    let squeezed = |name: &str| name.replace('.', "");
    if let Some((module, _)) = rava_core::standard::MODULE_ALIASES
        .iter()
        .find(|(module, _)| *module != domain && squeezed(module) == squeezed(domain))
    {
        let mut e = Explanation::new(Reason::ImportContext);
        name(&mut e, domain, "imported domain", Some(span));
        requirement(
            &mut e,
            "R065",
            "A bundled-module import uses the catalog's dotted module name.",
            Some(span),
        );
        return finish(
            "E_IMPORT",
            "R065",
            format!("There is no module `{domain}`; did you mean `{module}`?"),
            Some(span),
            e,
            format!("Bundled modules are named with dots, as in `import {module} as …`."),
        );
    }
    let mut e = Explanation::new(Reason::ImportContext);
    name(&mut e, domain, "imported domain", Some(span));
    requirement(
        &mut e,
        "R065",
        "Imports resolve through the module mappings in an explicit package manifest.",
        Some(span),
    );
    finish(
        "E_IMPORT",
        "R065",
        format!("Importing `{domain}` needs the package manifest."),
        Some(span),
        e,
        "Run `rava check --manifest <rava.toml>` or `rava run --manifest <rava.toml>` with your package's manifest. Its module mappings identify the source for each imported domain.",
    )
}

pub(super) fn finish(
    code: &'static str,
    rule: &'static str,
    message: impl Into<String>,
    span: Option<Span>,
    explanation: Explanation,
    help: impl Into<String>,
) -> Diagnostic {
    let mut d = Diagnostic::error(code, message);
    d.rule = Some(rule);
    if let Some(span) = span {
        d.labels.push(Label {
            span,
            message: String::new(),
            primary: true,
        });
    }
    let help = help.into();
    if !help.is_empty() {
        d.notes.push(help);
    }
    d.explained(explanation)
}
pub(super) fn source(e: &mut Explanation, path: &Path, span: Option<Span>) {
    e.fact(
        FactValue::Source {
            name: path.display().to_string(),
            byte_offset: None,
            byte_length: None,
        },
        span,
    );
}
pub(super) fn requirement(e: &mut Explanation, rule: &str, detail: &str, span: Option<Span>) {
    e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: detail.into(),
        },
        span,
    );
}
pub(super) fn name(e: &mut Explanation, name: &str, namespace: &str, span: Option<Span>) {
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: namespace.into(),
        },
        span,
    );
}
pub(super) fn related(d: &mut Diagnostic, at: Span, message: impl Into<String>) {
    d.labels.push(Label {
        span: at,
        message: message.into(),
        primary: false,
    });
}
pub(super) fn io(
    code: &'static str,
    operation: &str,
    path: &Path,
    error: impl std::fmt::Display,
    span: Option<Span>,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageIo);
    e.fact(FactValue::Operation(operation.into()), span);
    source(&mut e, path, span);
    let detail = error.to_string();
    e.fact(
        FactValue::External {
            operation: operation.into(),
            detail: detail.clone(),
        },
        None,
    );
    finish(
        code,
        "R065",
        format!("Rava could not {operation} `{}`.", path.display()),
        span,
        e,
        detail,
    )
}
pub(super) fn input(
    code: &'static str,
    operation: &str,
    path: &Path,
    error: super::InputFailure,
    span: Option<Span>,
) -> Diagnostic {
    let requirement_text = match error {
        super::InputFailure::Io(error) => return io(code, operation, path, error, span),
        super::InputFailure::NotRegular => {
            "The package input must be a regular file with no final symbolic link."
        }
        super::InputFailure::Changed => {
            "The opened file must be the same filesystem object that was inspected."
        }
    };
    let mut e = Explanation::new(Reason::PackageInput);
    source(&mut e, path, span);
    e.fact(FactValue::Operation(operation.into()), span);
    requirement(&mut e, "R065", requirement_text, span);
    finish(
        code,
        "R065",
        format!(
            "`{}` no longer identifies the expected regular file.",
            path.display()
        ),
        span,
        e,
        requirement_text,
    )
}
pub(crate) fn limit(resource: &str, maximum: u64, observed: u64, span: Option<Span>) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageLimit);
    e.fact(FactValue::Operation("load this package".into()), span);
    e.fact(
        FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum),
            observed: Some(observed),
        },
        span,
    );
    finish(
        "E_LIMIT",
        "R065",
        format!("This package needs {observed} {resource}; the supported limit is {maximum}."),
        span,
        e,
        "Reduce the package input or divide it into smaller packages.",
    )
}
pub(crate) fn path(
    code: &'static str,
    domain: &str,
    path: &Path,
    requirement_text: &str,
    span: Option<Span>,
    previous: Option<Span>,
) -> Diagnostic {
    let reason = if previous.is_some() {
        Reason::ModuleCollision
    } else {
        Reason::ModulePath
    };
    let mut e = Explanation::new(reason);
    name(&mut e, domain, "module", span);
    source(&mut e, path, span);
    requirement(&mut e, "R065", requirement_text, previous.or(span));
    let mut d = finish(
        code,
        "R065",
        requirement_text,
        span,
        e,
        if code == "E_STANDARD_LIBRARY" {
            "Restore the standard library shipped with this compiler. If RAVA_STANDARD_LIBRARY is set, point it to the absolute directory of that matching installation.".into()
        } else {
            format!(
                "Module `{domain}` maps to `{}`. Update its [modules] entry in rava.toml.",
                path.display()
            )
        },
    );
    if let Some(previous) = previous {
        related(&mut d, previous, "The conflicting module mapping is here.");
    }
    d
}
pub(super) fn alias(
    alias: &str,
    span: Span,
    previous: Option<Span>,
    requirement_text: &str,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::ImportAlias);
    name(&mut e, alias, "import alias", Some(span));
    requirement(&mut e, "R065", requirement_text, previous);
    let mut d = finish(
        "E_IMPORT",
        "R065",
        format!("`{alias}` cannot name this import or declaration."),
        Some(span),
        e,
        requirement_text,
    );
    if let Some(previous) = previous {
        related(&mut d, previous, "This name is already used here.");
    }
    d
}
pub(super) fn unknown(
    name_text: &str,
    namespace: &str,
    owner: &str,
    alternatives: Vec<String>,
    span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageName);
    e.assistance_truncated = alternatives.len() > 256;
    name(&mut e, name_text, namespace, Some(span));
    e.fact(
        FactValue::Alternatives {
            namespace: namespace.into(),
            owner: Some(owner.into()),
            names: alternatives.iter().take(256).cloned().collect(),
        },
        Some(span),
    );
    let mut ranked = alternatives
        .iter()
        .take(256)
        .filter_map(|name| {
            crate::elaboration::diagnostics::spelling_distance(name_text, name)
                .map(|distance| (distance, name))
        })
        .collect::<Vec<_>>();
    ranked.sort();
    for (distance, candidate) in ranked.iter().take(5) {
        let fact = e.fact(
            FactValue::Symbol {
                name: (*candidate).clone(),
                namespace: namespace.into(),
                value_type: None,
            },
            None,
        );
        e.proposals.push(Proposal {
            kind: ProposalKind::Hint,
            preferred: ranked.first().is_some_and(|(best, name)| {
                best == distance
                    && *name == *candidate
                    && ranked.get(1).is_none_or(|(next, _)| next != best)
            }),
            needs_ownership_check: true,
            message: format!("Did you mean `{candidate}` from `{owner}`?"),
            preview: String::new(),
            preview_changes: vec![],
            assumption: None,
            edits: vec![SourceEdit {
                span,
                replacement: (*candidate).clone(),
            }],
            evidence: vec![fact],
            validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
        });
    }
    let help = if alternatives.is_empty() {
        format!(
            "No accessible {namespace} names are available in `{owner}`. Check the import and the declaration's public visibility."
        )
    } else {
        format!(
            "Accessible {namespace} names in `{owner}` include: {}.",
            alternatives
                .iter()
                .take(8)
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    finish(
        "E_SCOPE",
        "R065",
        format!("`{name_text}` does not name a {namespace} here."),
        Some(span),
        e,
        help,
    )
}

mod unknown_work;
pub(super) const fn unknown_work_metadata_bytes() -> usize {
    unknown_work::metadata_bytes()
}
pub(super) fn unknown_with_work(
    name_text: &str,
    namespace: &str,
    owner: &str,
    alternatives: Vec<String>,
    span: Span,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Diagnostic, Diagnostic> {
    unknown_work::build(name_text, namespace, owner, alternatives, span, charge)
}
pub(crate) fn private(
    name_text: &str,
    namespace: &str,
    domain: &str,
    span: Span,
    declaration: Option<Span>,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackagePrivate);
    name(&mut e, name_text, namespace, Some(span));
    requirement(
        &mut e,
        "R065",
        &format!("Only public {namespace} declarations can be used outside `{domain}`."),
        declaration,
    );
    let mut d = finish(
        "E_PRIVATE",
        "R065",
        format!("`{name_text}` is private to `{domain}`."),
        Some(span),
        e,
        "Use the module's public interface, or mark this declaration public if it is intended to be part of that interface.",
    );
    if let Some(declaration) = declaration {
        related(&mut d, declaration, "The private declaration is here.");
    }
    d
}
pub(super) fn internal(detail: &str, rule: &'static str, span: Span) -> Diagnostic {
    let mut d =
        crate::failures::internal(crate::failures::Check::PackageRepresentation, rule, span);
    d.message = "Rava could not preserve the package's internal source representation.".into();
    if let Some(e) = &mut d.explanation
        && let FactValue::Invariant { observed, .. } = &mut e.facts[1].value
    {
        *observed = Some(detail.into());
    }

    d.notes.insert(0, detail.into());
    d
}
pub(super) fn entry(
    selected: &str,
    alternatives: Vec<String>,
    requirement_text: &str,
    span: Option<Span>,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageEntry);
    name(&mut e, selected, "entry function", span);
    e.fact(
        FactValue::Alternatives {
            namespace: "entry function".into(),
            owner: Some("package".into()),
            names: alternatives.iter().take(256).cloned().collect(),
        },
        None,
    );
    requirement(&mut e, "R065", requirement_text, span);
    finish(
        "E_ENTRY",
        "R065",
        format!("`{selected}` cannot serve as this package's entry function."),
        span,
        e,
        if alternatives.is_empty() {
            requirement_text.into()
        } else {
            format!(
                "{requirement_text} Available choices: {}.",
                alternatives
                    .iter()
                    .take(8)
                    .map(|s| format!("`{s}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        },
    )
}

/// Arguments are bounded by the compiler's admitted common-contract comparison.
#[allow(clippy::too_many_arguments)]
pub(crate) fn interface_mismatch(
    declaration: &str,
    expected_row: &str,
    observed_row: &str,
    component: &str,
    expected: &str,
    observed: &str,
    expected_span: Span,
    observed_span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::PackageInterfaceMismatch);
    name(&mut e, declaration, "declaration", Some(observed_span));
    e.fact(
        FactValue::Invariant {
            phase: "conditional source checking".into(),
            check: component.into(),
            subject: Some(declaration.into()),
            expected: Some(expected.into()),
            observed: Some(observed.into()),
        },
        Some(observed_span),
    );
    requirement(
        &mut e,
        "R065",
        &format!(
            "Configuration rows `{expected_row}` and `{observed_row}` must provide the same declaration contract."
        ),
        Some(expected_span),
    );
    let mut d = finish(
        "E_INTERFACE",
        "R065",
        format!(
            "`{declaration}` has a different {component} in `{observed_row}` and `{expected_row}`."
        ),
        Some(observed_span),
        e,
        format!(
            "Make the {component} for `{declaration}` agree across these rows. Expected {expected}; found {observed}."
        ),
    );
    related(
        &mut d,
        expected_span,
        format!("`{expected_row}` defines the compared contract here."),
    );
    d
}
