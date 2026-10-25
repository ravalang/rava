//! Source control destinations and the requirements that connect their values.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::{
    Label,
    diagnostic::{Explanation, FactValue, Knowledge, Proposal, ProposalKind, Reason},
};

fn related(d: &mut Diagnostic, at: Option<Span>, message: String) {
    if let Some(span) = at {
        if !d.labels.iter().any(|l| l.span == span) {
            d.labels.push(Label {
                span,
                message,
                primary: false,
            });
        }
    } else {
        d.notes.push(message);
    }
}
fn template(e: &mut Explanation, message: &str, preview: String) {
    e.proposals.push(Proposal {
        kind: ProposalKind::Template,
        preferred: false,
        needs_ownership_check: false,
        message: message.into(),
        preview,
        preview_changes: vec![],
        assumption: None,
        edits: vec![],
        evidence: (0..e.facts.len()).collect(),
        validation: None,
    });
}
fn control(
    e: &mut Explanation,
    operation: &str,
    enclosing: Option<&str>,
    required: &[&str],
    at: Span,
) {
    e.fact(
        FactValue::Control {
            operation: operation.into(),
            enclosing: enclosing.map(str::to_owned),
            required_exits: required.iter().map(|v| (*v).into()).collect(),
        },
        Some(at),
    );
}

pub(super) fn completion(
    presentation: presentation::Context<'_>,
    name: &str,
    result: &Ty,
    span: Span,
    origin: Option<Span>,
    kind: Completion,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        span,
        &[result],
        &[name]
    ));
    let name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::MissingReturn);
    let known = result.is_determined();
    let result_name = if known {
        rendered!(p.ty(result))
    } else {
        "a value".into()
    };
    let placeholder = if known {
        rendered!(p.ty(result))
    } else {
        "value".into()
    };
    let (message, required, form, rule): (_, &[&str], _, _) = match kind {
        Completion::Function => (
            rendered!(p.text(format_args!(
                "`{name}` can reach its end without returning {}.",
                result_name
            ))),
            &["return"],
            rendered!(p.text(format_args!("return ⟨{placeholder}⟩"))),
            "R021",
        ),
        Completion::Arm => (
            rendered!(p.text(format_args!(
                "This arm can end without producing {result_name}."
            ))),
            &["yield", "return", "an enclosing loop exit"],
            rendered!(p.text(format_args!("yield ⟨{placeholder}⟩"))),
            "R021",
        ),
        Completion::Repeat => (
            "This repeat can reach its end without choosing the next step.".into(),
            &["next", "finish", "return"],
            rendered!(p.text(format_args!("finish ⟨{placeholder}⟩"))),
            "R048",
        ),
    };
    e.fact(
        FactValue::Control {
            operation: "reach the end".into(),
            enclosing: Some(rendered!(p.text(format_args!("{name}")))),
            required_exits: required.iter().map(|s| (*s).into()).collect(),
        },
        Some(span),
    );
    let type_fact = e.fact(
        FactValue::ExpectedType {
            value: rendered!(p.ty(result)),
            requirement: "completion of this control destination".into(),
        },
        origin,
    );
    if !known {
        e.facts[type_fact].knowledge = Knowledge::Incomplete;
    }
    let mut d = issue("E_MISSING_RETURN", rule, message, span);
    related(
        &mut d,
        origin,
        rendered!(p.text(format_args!("This destination needs {result_name}."))),
    );
    d.notes.push(match kind {
        Completion::Function => "Return a value on every path that reaches the end of this function.".into(),
        Completion::Arm => "Use `yield` to produce the match result, `return` to leave the function, or an available loop exit.".into(),
        Completion::Repeat => "Use `next` with the new state, `finish` with the result, or `return` to leave the function.".into(),
    });
    template(&mut e, "Completion shape:", form);
    p.finish(d.explained(e))
}
#[derive(Clone, Copy)]
pub(super) enum Completion {
    Function,
    Arm,
    Repeat,
}

pub(super) fn exit_target(
    presentation: presentation::Context<'_>,
    operation: &str,
    enclosing: &str,
    span: Span,
    ctx: &Context,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        span,
        &[&ctx.result],
        &[]
    ));
    let mut e = Explanation::new(Reason::ExitTarget);
    control(&mut e, operation, None, &[enclosing], span);
    e.fact(
        FactValue::Requirement {
            rule: "R020".into(),
            detail: rendered!(p.text(format_args!(
                "`{operation}` needs an enclosing {enclosing} in this function."
            ))),
        },
        None,
    );
    let mut d = issue(
        "E_EXIT_TARGET",
        "R020",
        rendered!(p.text(format_args!("`{operation}` belongs inside a {enclosing}."))),
        span,
    );
    d.notes.push(rendered!(p.text(format_args!(
        "Place `{operation}` inside its {enclosing}. To leave this function, use `return` with {}.",
        rendered!(p.ty(&ctx.result))
    ))));
    p.finish(d.explained(e))
}

pub(super) fn unreachable_statement(span: Span, previous: Option<Span>) -> Diagnostic {
    unreachable(span, previous, "statement", "block")
}

pub(super) fn unreachable_pipeline(span: Span, previous: Span) -> Diagnostic {
    unreachable(span, Some(previous), "pipeline step", "pipeline")
}

fn unreachable(span: Span, previous: Option<Span>, step: &str, context: &str) -> Diagnostic {
    let mut e = Explanation::new(Reason::UnreachableStatement);
    control(
        &mut e,
        &format!("execute this {step}"),
        Some(context),
        &[],
        span,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R021".into(),
            detail: "The preceding expression transfers control on every path.".into(),
        },
        previous,
    );
    let mut d = issue(
        "E_UNREACHABLE",
        "R021",
        format!("This {step} cannot run after the preceding control transfer."),
        span,
    );
    related(
        &mut d,
        previous,
        format!("Every path leaves the current {context} here."),
    );
    d.notes.push(format!(
        "Move work that must run before the transfer, or remove the unreachable {step}."
    ));
    d.explained(e)
}

pub(super) fn unreachable_arm(
    presentation: presentation::Context<'_>,
    subject: &Ty,
    span: Span,
    covered: &[String],
    origins: &[Span],
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[subject], &[]));
    let mut e = Explanation::new(Reason::UnreachableArm);
    e.fact(FactValue::ActualType(rendered!(p.ty(subject))), Some(span));
    e.fact(
        FactValue::Cases {
            owner: rendered!(p.ty(subject)),
            covered: rendered!(p.strings(covered.iter().map(String::as_str))),
            missing: vec![],
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R023".into(),
            detail:
                "Earlier unguarded patterns already handle every value that can reach this arm."
                    .into(),
        },
        origins.last().copied(),
    );
    let mut d = issue(
        "E_UNREACHABLE",
        "R023",
        "Earlier unguarded patterns already handle these values.",
        span,
    );
    for origin in origins.iter().take(3) {
        related(
            &mut d,
            Some(*origin),
            "This earlier pattern covers the value.".into(),
        );
    }
    d.notes.push(
        "Remove this arm, or put the more specific pattern before the arm that covers it.".into(),
    );
    p.finish(d.explained(e))
}

pub(super) fn propagation_target(
    presentation: presentation::Context<'_>,
    result: &Ty,
    span: Span,
    ctx: &Context,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[result], &[]));
    let mut e = Explanation::new(Reason::PropagationTarget);
    control(
        &mut e,
        "?",
        Some("function"),
        &["return an imperfect Outcome"],
        span,
    );
    e.fact(
        FactValue::ActualType(rendered!(p.ty(result))),
        ctx.return_expectation.as_ref().and_then(|e| e.origin),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R027".into(),
            detail:
                "Propagation forwards the imperfect reason through the function's Outcome result."
                    .into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R027",
        rendered!(p.text(format_args!(
            "`?` needs to forward an imperfect Outcome, but this function returns {}.",
            rendered!(p.ty(result))
        ))),
        span,
    );
    related(
        &mut d,
        ctx.return_expectation.as_ref().and_then(|e| e.origin),
        rendered!(p.text(format_args!(
            "The declared result is {}.",
            rendered!(p.ty(result))
        ))),
    );
    d.notes.push("Handle the Outcome here with `when`, or give the function an Outcome result whose reason type matches the operation.".into());
    p.finish(d.explained(e))
}

pub(super) fn guard_transfer(span: Span, context: &str) -> Diagnostic {
    let mut e = Explanation::new(Reason::GuardTransfer);
    control(&mut e, "?", Some(context), &["produce Bool locally"], span);
    e.fact(
        FactValue::Requirement {
            rule: "R027".into(),
            detail: "This pure callback must complete locally; propagation cannot return from its enclosing function."
                .into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_EXIT_TARGET",
        "R027",
        format!("{context} must answer locally; `?` can leave the function."),
        span,
    );
    d.notes.push(
        "Handle the Outcome outside the pure predicate, then pass the resulting value into it."
            .into(),
    );
    d.explained(e)
}

pub(super) fn unconsumed(
    presentation: presentation::Context<'_>,
    binding: &Binding,
    ty: &Ty,
    exit: Exit,
    at: Option<Span>,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        at.unwrap_or(binding.span),
        &[ty],
        &[]
    ));
    let mut e = Explanation::new(Reason::UnconsumedResult);
    e.fact(
        FactValue::Binding {
            name: binding.name.clone(),
            value_type: rendered!(p.ty(ty)),
            label: binding.parameter.as_ref().map(|p| p.1.clone()),
        },
        Some(binding.span),
    );
    let destination = match exit {
        Exit::Return => "return from the function",
        Exit::Yield(_) => "yield from the arm",
        Exit::Next(_) => "start the next repeat step",
        Exit::Finish(_) => "finish the repeat",
        Exit::Skip(_) => "skip the current item",
        Exit::Stop(_) => "stop the iteration",
        Exit::Local => "leave this scope",
    };
    control(
        &mut e,
        destination,
        Some("current scope"),
        &["consume or forward the result"],
        at.unwrap_or(binding.span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R021".into(),
            detail: rendered!(p.text(format_args!(
                "Every path must inspect or forward `{}` before leaving its scope.",
                binding.name
            ))),
        },
        Some(binding.span),
    );
    let mut d = issue(
        "E_UNCONSUMED_RESULT",
        "R021",
        rendered!(p.text(format_args!(
            "`{}` is still unhandled on a path that can {destination}.",
            binding.name
        ))),
        binding.span,
    );
    d.notes.push(rendered!(p.text(format_args!("`{}` has type {}. Inspect it with `when`, pass it to a consumer, or return it from a function with a compatible result.", binding.name, rendered!(p.ty(ty))))));
    related(
        &mut d,
        at,
        "The result is still pending on this exit.".into(),
    );
    if let Ty::Named(name, args) = ty
        && name == "Outcome"
        && args.len() == 2
    {
        template(
            &mut e,
            "Handle both possibilities:",
            rendered!(p.text(format_args!(
                "when {}\n  is perfect with value then\n    ⟨handle {}⟩\n  is imperfect with reason then\n    ⟨handle {}⟩",
                binding.name,
                rendered!(p.ty(&args[0])),
                rendered!(p.ty(&args[1]))
            ))),
        );
    }
    p.finish(d.explained(e))
}

/// `? otherwise` after a value that is neither an Outcome nor an Option.
pub(super) fn replacement_subject(
    presentation: presentation::Context<'_>,
    actual: &Ty,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[actual], &[]));
    let mut e = Explanation::new(Reason::TypeConstraint);
    e.fact(FactValue::ActualType(rendered!(p.ty(actual))), Some(span));
    e.fact(FactValue::Operation("? otherwise".into()), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R026".into(),
            detail: "A replacement needs an Outcome or an Option before `? otherwise`.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R026",
        rendered!(p.text(format_args!(
            "`? otherwise` replaces a failed Outcome or an absent Option, but this value is {}.",
            rendered!(p.ty(actual))
        ))),
        span,
    );
    d.notes.push("Write `? otherwise` after a value that can fail or be absent, such as a call that returns an Outcome; choose between other values with `when`.".into());
    p.finish(d.explained(e))
}

/// A hole in a string literal whose binding has no text form.
pub(super) fn hole_type(
    presentation: presentation::Context<'_>,
    name: &str,
    actual: &Ty,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        span,
        &[actual],
        &[name]
    ));
    let name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::InterpolationType);
    e.fact(
        FactValue::Document {
            format: "String".into(),
            context: "interpolation".into(),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(actual))), Some(span));
    e.fact(
        FactValue::Alternatives {
            namespace: "insertion type".into(),
            owner: Some("String".into()),
            names: ["String", "Text", "Int", "Nat", "Number", "Bool"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R012",
        rendered!(p.text(format_args!(
            "The hole `${{{name}}}` holds {}, which has no text form.",
            rendered!(p.ty(actual))
        ))),
        span,
    );
    d.notes.push("A hole takes a String, a Text, an Int, a Nat, a Number or a Bool. Bind the part you want to show with `let` first, such as one field of a record.".into());
    p.finish(d.explained(e))
}
