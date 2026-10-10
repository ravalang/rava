//! Ownership explanations retain the value, path, operation and reachable exit.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::{
    Label,
    diagnostic::{Explanation, FactValue, OwnershipAction, Reason},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Condition {
    pub span: Span,
    pub description: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Transfer {
    pub span: Span,
    pub operation: String,
    pub action: OwnershipAction,
    pub conditions: Vec<Condition>,
}
fn binding(e: &mut Explanation, b: &Binding, p: &Presentation<'_>) -> Result<usize, Diagnostic> {
    Ok(e.fact(
        FactValue::Binding {
            name: p.name(&b.name)?,
            value_type: p.ty(&b.ty)?,
            label: b
                .parameter
                .as_ref()
                .map(|label| p.text(format_args!("{}", label.1)))
                .transpose()?,
        },
        Some(b.span),
    ))
}
fn requirement(e: &mut Explanation, rule: &str, detail: &str) -> usize {
    e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: detail.into(),
        },
        None,
    )
}
fn related(d: &mut Diagnostic, span: Span, message: impl Into<String>) {
    if !d.labels.iter().any(|l| l.span == span) {
        d.labels.push(Label {
            span,
            message: message.into(),
            primary: false,
        });
    }
}
fn displayed_path(p: &Presentation<'_>, b: &Binding, path: &str) -> Result<String, Diagnostic> {
    p.text(format_args!(
        "{}{}{path}",
        p.name(&b.name)?,
        if path.is_empty() { "" } else { "." }
    ))
}
pub(super) fn unavailable(
    presentation: presentation::Context<'_>,
    b: &Binding,
    path: &str,
    transfers: &[Transfer],
    noun: &str,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::once(&b.ty),
        std::iter::once(b.name.as_str())
            .chain(transfers.iter().take(4).map(|t| t.operation.as_str()))
    ));
    let name = rendered!(displayed_path(&p, b, path));
    let conditional = transfers.iter().any(|t| !t.conditions.is_empty());
    let closed =
        !transfers.is_empty() && transfers.iter().all(|t| t.action == OwnershipAction::Close);
    let message = match (closed, conditional) {
        (true, false) => rendered!(p.text(format_args!("`{name}` was already closed."))),
        (true, true) => rendered!(p.text(format_args!(
            "`{name}` may already have been closed on this path."
        ))),
        (false, false) => rendered!(p.text(format_args!("`{name}` has already been transferred."))),
        (false, true) => rendered!(p.text(format_args!(
            "`{name}` may already have been transferred on this path."
        ))),
    };
    let mut e = Explanation::new(Reason::OwnershipUse);
    let definition = rendered!(binding(&mut e, b, &p));
    let mut d = issue("E_RESOURCE", "R052", message, span);
    for transfer in transfers.iter().take(4) {
        let cause = e.fact(
            FactValue::Transfer {
                name: rendered!(p.name(&b.name)),
                path: rendered!(p.text(format_args!("{path}"))),
                operation: rendered!(p.name(&transfer.operation)),
                action: transfer.action,
                conditional: !transfer.conditions.is_empty(),
            },
            Some(transfer.span),
        );
        e.causes.push((cause, definition));
        related(
            &mut d,
            transfer.span,
            rendered!(p.text(format_args!(
                "`{name}` {} here by `{}`",
                if transfer.action == OwnershipAction::Close {
                    "is closed"
                } else {
                    "is transferred"
                },
                rendered!(p.name(&transfer.operation))
            ))),
        );
        for condition in transfer.conditions.iter().take(2) {
            let condition_fact = e.fact(
                FactValue::Control {
                    operation: rendered!(p.text(format_args!("{}", condition.description))),
                    enclosing: None,
                    required_exits: vec![],
                },
                Some(condition.span),
            );
            e.causes.push((cause, condition_fact));
            related(
                &mut d,
                condition.span,
                rendered!(p.text(format_args!("{}", condition.description))),
            );
        }
    }
    // Every removed ownership path records its consuming operation before removal.
    debug_assert!(!transfers.is_empty());
    requirement(
        &mut e,
        "R052",
        &format!("An owned {noun} can be transferred or closed once on each reachable path."),
    );
    d.notes.push(if closed {
        format!("Use the {noun} before closing it, or open another {noun} for the later operation.")
    } else {
        "Move this use before the transfer, or pass ownership back explicitly before using it again.".into()
    });
    p.finish(d.explained(e))
}
pub(super) fn unsettled(
    presentation: presentation::Context<'_>,
    b: &Binding,
    paths: &BTreeSet<String>,
    exit: &str,
    noun: &str,
    span: Span,
    conditions: &[Condition],
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::once(&b.ty),
        std::iter::once(b.name.as_str())
    ));
    let mut names = rendered!(p.vector(paths.len().min(8)));
    for path in paths.iter().take(8) {
        names.push(rendered!(displayed_path(&p, b, path)));
    }
    let root = rendered!(p.name(&b.name));
    let mut e = Explanation::new(Reason::OwnershipScope);
    rendered!(binding(&mut e, b, &p));
    e.fact(
        FactValue::Control {
            operation: rendered!(p.text(format_args!("{exit}"))),
            enclosing: None,
            required_exits: vec![format!("close the {noun}"), "transfer its ownership".into()],
        },
        Some(span),
    );
    e.fact(
        FactValue::Alternatives {
            namespace: "live ownership path".into(),
            owner: Some(rendered!(p.name(&b.name))),
            names: rendered!(p.strings(names.iter().map(String::as_str))),
        },
        Some(b.span),
    );
    requirement(
        &mut e,
        "R052",
        &format!("Every owned {noun} must be closed or transferred before leaving its scope."),
    );
    let mut d = issue(
        "E_RESOURCE",
        "R052",
        rendered!(p.text(format_args!(
            "`{}` still owns a {noun} at this {exit}.",
            names.first().unwrap_or(&root)
        ))),
        span,
    );
    related(
        &mut d,
        b.span,
        rendered!(p.text(format_args!(
            "`{}` becomes available here as {}",
            rendered!(p.name(&b.name)),
            rendered!(p.ty(&b.ty))
        ))),
    );
    for condition in conditions.iter().take(2) {
        related(
            &mut d,
            condition.span,
            rendered!(p.text(format_args!("{}", condition.description))),
        );
    }
    d.notes.push(format!("Close the remaining {noun} and handle the close Outcome, or return it to the caller that will own it."));
    p.finish(d.explained(e))
}
pub(super) fn operation(
    checker: &Checker<'_>,
    reason: Reason,
    ty: &Ty,
    operation: &str,
    message: impl Into<String>,
    help: &str,
    span: Span,
) -> Diagnostic {
    let rule = if matches!(reason, Reason::TaskCapture | Reason::TaskResult) {
        "R058"
    } else {
        "R052"
    };
    let mut e = Explanation::new(reason);
    let resolved = checker.solver.resolve_checked(ty, span).ok();
    let known = resolved.as_ref().is_some_and(Ty::is_determined);
    let p = rendered!(Presentation::prepare_iter(
        checker.presentation_context(),
        span,
        resolved.iter(),
        std::iter::empty()
    ));
    let value = match resolved.as_ref().filter(|ty| ty.is_determined()) {
        Some(ty) => rendered!(p.ty(ty)),
        None => "unknown".into(),
    };
    let fact = e.fact(FactValue::ActualType(value), Some(span));
    if !known {
        e.facts[fact].knowledge = rava_source::diagnostic::Knowledge::Incomplete;
    }
    e.fact(FactValue::Operation(operation.into()), Some(span));
    requirement(&mut e, rule, help);
    let mut d = issue("E_RESOURCE", rule, message, span);
    d.notes.push(help.into());
    p.finish(d.explained(e))
}
pub(super) fn capture(checker: &Checker<'_>, b: &Binding, noun: &str, span: Span) -> Diagnostic {
    let mut resolved = b.clone();
    if let Ok(ty) = checker.solver.resolve_checked(&b.ty, b.span) {
        resolved.ty = ty;
    }
    let b = &resolved;
    let p = rendered!(checker.presentation(span, &[&b.ty], &[&b.name]));
    let mut e = Explanation::new(Reason::OwnershipCapture);
    rendered!(binding(&mut e, b, &p));
    e.fact(
        FactValue::Operation("create a reusable function".into()),
        Some(span),
    );
    requirement(
        &mut e,
        "R052",
        &format!(
            "A reusable function cannot capture a {noun} whose ownership can be consumed once."
        ),
    );
    let mut d = issue(
        "E_RESOURCE",
        "R052",
        rendered!(p.text(format_args!(
            "This reusable function captures the owned {noun} in `{}`.",
            rendered!(p.name(&b.name))
        ))),
        span,
    );
    related(&mut d, b.span, "the captured owner is declared here");
    d.notes.push(format!(
        "Pass the {noun} as an explicit parameter so each call receives its owner."
    ));
    p.finish(d.explained(e))
}
pub(super) fn iteration(
    presentation: presentation::Context<'_>,
    b: &Binding,
    operation: &str,
    noun: &str,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::once(&b.ty),
        std::iter::once(b.name.as_str())
    ));
    let mut e = Explanation::new(Reason::OwnershipIteration);
    rendered!(binding(&mut e, b, &p));
    e.fact(
        FactValue::Control {
            operation: operation.into(),
            enclosing: None,
            required_exits: vec!["preserve outer ownership for the next iteration".into()],
        },
        Some(span),
    );
    requirement(
        &mut e,
        "R052",
        "Each repeated iteration needs the ownership that it consumes.",
    );
    let mut d = issue(
        "E_RESOURCE",
        "R052",
        rendered!(p.text(format_args!(
            "The next iteration could use `{}` after its ownership was transferred.",
            rendered!(p.name(&b.name))
        ))),
        span,
    );
    related(
        &mut d,
        b.span,
        "this owner comes from outside the iteration",
    );
    d.notes.push(format!(
        "Carry the owner explicitly in repeat state, or give each iteration its own {noun}."
    ));
    p.finish(d.explained(e))
}
pub(super) fn remainder(checker: &Checker<'_>, ty: &Ty, noun: &str, span: Span) -> Diagnostic {
    let mut e = Explanation::new(Reason::OwnershipRemainder);
    let resolved = checker.solver.resolve_checked(ty, span).ok();
    let known = resolved.as_ref().is_some_and(Ty::is_determined);
    let p = rendered!(Presentation::prepare_iter(
        checker.presentation_context(),
        span,
        resolved.iter(),
        std::iter::empty()
    ));
    let value = match resolved.as_ref().filter(|ty| ty.is_determined()) {
        Some(ty) => rendered!(p.ty(ty)),
        None => "unknown".into(),
    };
    let fact = e.fact(FactValue::ActualType(value), Some(span));
    if !known {
        e.facts[fact].knowledge = rava_source::diagnostic::Knowledge::Incomplete;
    }
    e.fact(
        FactValue::Control {
            operation: "leave this iteration early".into(),
            enclosing: Some("for each".into()),
            required_exits: vec![format!("settle the remaining {noun} owners")],
        },
        Some(span),
    );
    requirement(
        &mut e,
        "R052",
        "An early loop exit must preserve ownership of unvisited elements.",
    );
    let mut d = issue(
        "E_RESOURCE",
        "R052",
        format!("This exit leaves unvisited {noun} owners in the collection."),
        span,
    );
    d.notes.push("Process every remaining owner, or match the collection explicitly and pass its remaining tail to the next owner.".into());
    p.finish(d.explained(e))
}
