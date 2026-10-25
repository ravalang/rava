//! Type failures retain source-level requirements and declaration relationships.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::{
    Label,
    diagnostic::{
        Explanation, FactValue, Knowledge, Proposal, ProposalKind, Reason, SourceEdit,
        ValidationResult, ValidationScope,
    },
};

pub(crate) fn limit(
    resource: &str,
    maximum: usize,
    observed: usize,
    rule: &'static str,
    span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::AnalysisLimit);
    e.fact(
        FactValue::Operation("checking this program".into()),
        Some(span),
    );
    e.fact(
        FactValue::Budget {
            name: resource.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        Some(span),
    );
    let mut d = issue(
        "E_LIMIT",
        rule,
        format!(
            "Checking this program reached {observed} {resource}; the supported limit is {maximum}."
        ),
        span,
    );
    d.notes.push("Reduce the nesting or expansion that reaches this limit, or split the operation into smaller explicitly typed parts.".into());
    d.explained(e)
}

pub(super) fn undetermined(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    path: &[String],
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut e = Explanation::new(Reason::UndeterminedType);
    let i = e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.facts[i].knowledge = Knowledge::Incomplete;
    e.fact(
        FactValue::Requirement {
            rule: "R015".into(),
            detail: "Every stored or returned value needs a determined type.".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::TypePath(rendered!(p.strings(path.iter().map(String::as_str)))),
        Some(span),
    );
    let mut d = issue(
        "E_UNDETERMINED_TYPE",
        "R015",
        "The available uses do not determine every part of this value’s type.",
        span,
    );
    d.notes.push(rendered!(p.text(format_args!("The current type is {}.{} Add an `as` type annotation to the binding, or provide the missing type through a typed use.", rendered!(p.ty(ty)), if path.is_empty() { String::new() } else { rendered!(p.text(format_args!(" The unresolved part is {}.", rendered!(p.join(path.iter().map(String::as_str), " → ", ""))))) }))));
    p.finish(d.explained(e))
}

pub(super) fn recursive_type(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut e = Explanation::new(Reason::RecursiveType);
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R015".into(),
            detail: "A finite inferred type cannot contain itself.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R015",
        "These uses would make this value’s type contain itself.",
        span,
    );
    d.notes.push("Separate the values that are being equated, or introduce a declared recursive data type for the recursive structure.".into());
    p.finish(d.explained(e))
}

pub(super) fn duplicate(
    presentation: presentation::Context<'_>,
    name: &str,
    namespace: &str,
    span: Span,
    previous: Option<Span>,
    code: &'static str,
    rule: &'static str,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[], &[name]));
    let shown_name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::DuplicateDeclaration);
    let use_id = e.fact(
        FactValue::Name {
            spelling: rendered!(p.name(name)),
            namespace: namespace.into(),
        },
        Some(span),
    );
    let cause = e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: rendered!(p.text(format_args!(
                "A {namespace} name must be unique in this scope."
            ))),
        },
        previous,
    );
    e.causes.push((use_id, cause));
    let mut d = issue(
        code,
        rule,
        rendered!(p.text(format_args!(
            "`{shown_name}` already names a {namespace} in this scope."
        ))),
        span,
    );
    if let Some(at) = previous {
        d.labels.push(Label {
            span: at,
            message: "The earlier declaration is here.".into(),
            primary: false,
        });
    }
    d.notes
        .push("Choose a distinct name, or use the existing declaration.".into());
    p.finish(d.explained(e))
}

pub(super) fn reserved(name: &str, namespace: &str, span: Span, rule: &'static str) -> Diagnostic {
    let mut e = Explanation::new(Reason::ReservedDeclaration);
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: namespace.into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: format!("`{name}` belongs to Rava's built-in {namespace} namespace."),
        },
        None,
    );
    let mut d = issue(
        "E_SCOPE",
        rule,
        format!("`{name}` already names a built-in {namespace}."),
        span,
    );
    d.notes
        .push("Choose another name for this declaration.".into());
    d.explained(e)
}

pub(super) fn generic_constraint(
    name: &str,
    parameters: &[ast::TypeParameter],
    span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::GenericConstraint);
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "generic parameter".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Alternatives {
            namespace: "generic parameter".into(),
            owner: None,
            names: parameters.iter().map(|p| p.name.clone()).collect(),
        },
        None,
    );
    e.fact(
        FactValue::Requirement {
            rule: "R014".into(),
            detail: "A constraint names a generic parameter declared by this function.".into(),
        },
        None,
    );
    let mut d = issue(
        "E_TYPE",
        "R014",
        format!("`{name}` is not a generic parameter of this function."),
        span,
    );
    d.notes.push(if parameters.is_empty() { "Declare the parameter after `with`, then use its name in the constraint.".into() } else { format!("This function declares {}. Apply the constraint to the parameter whose values need equality or ordering.", parameters.iter().map(|p| format!("`{}`", p.name)).collect::<Vec<_>>().join(", ")) });
    d.explained(e)
}

pub(super) fn alias_cycle(
    presentation: presentation::Context<'_>,
    name: &str,
    path: &[String],
    declarations: &BTreeMap<String, ast::AliasDeclaration>,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::empty(),
        std::iter::once(name).chain(path.iter().map(String::as_str))
    ));
    let shown_name = rendered!(p.name(name));
    let mut cycle = rendered!(p.vector(path.len().saturating_add(1)));
    for name in path {
        cycle.push(rendered!(p.name(name)));
    }
    cycle.push(rendered!(p.name(name)));
    let mut e = Explanation::new(Reason::AliasCycle);
    e.fact(
        FactValue::Cycle {
            kind: "type alias".into(),
            nodes: rendered!(p.strings(cycle.iter().map(String::as_str))),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R013".into(),
            detail: "An alias must expand to a finite type expression.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R013",
        rendered!(p.text(format_args!(
            "Expanding `{shown_name}` returns to the same alias."
        ))),
        span,
    );
    d.notes.push(rendered!(p.text(format_args!("The expansion follows {}. Use a declared record or variant for a recursive data structure.", rendered!(p.join(cycle.iter().map(String::as_str), " → ", "`"))))));
    for entry in path.iter().take(3) {
        if let Some(alias) = declarations.get(entry)
            && alias.name_span != span
        {
            d.labels.push(Label {
                span: alias.name_span,
                message: rendered!(p.text(format_args!(
                    "`{}` is declared here.",
                    rendered!(p.name(entry))
                ))),
                primary: false,
            });
        }
    }
    p.finish(d.explained(e))
}

pub(super) fn constraint(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    requirement: Requirement,
    span: Span,
    origin: Option<Span>,
    operation: Option<&str>,
    failure: &ConstraintFailure,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        span,
        &[ty, &failure.ty],
        &[]
    ));
    let mut e = Explanation::new(if requirement.arithmetic() {
        Reason::ArithmeticOperands
    } else {
        Reason::TypeConstraint
    });
    let expected = match requirement {
        Requirement::Equality => "equality",
        Requirement::Order => "ordering",
        Requirement::Numeric => "Int or Number",
        Requirement::Additive if matches!(operation, Some("+" | "plus")) => {
            "two values of the same type: Int, Number, Nat, String, Text, Markdown, Html or Ui"
        }
        Requirement::Additive => "Int, Number or Nat",
        Requirement::Collection => "List, Set or Dictionary",
    };
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R015".into(),
            detail: expected.into(),
        },
        origin,
    );
    let operation = operation.unwrap_or("this operation");
    e.fact(FactValue::Operation(operation.into()), Some(span));
    let mut d = issue(
        "E_TYPE",
        "R015",
        rendered!(p.text(format_args!(
            "`{operation}` needs {expected}; {} does not provide it.",
            rendered!(p.ty(ty))
        ))),
        span,
    );
    if let Some(at) = origin.filter(|at| *at != span) {
        d.labels.push(Label {
            span: at,
            message: rendered!(p.text(format_args!("The {expected} requirement begins here."))),
            primary: false,
        });
    }
    if !failure.path.is_empty() {
        let actual = e.fact(
            FactValue::ActualType(rendered!(p.ty(&failure.ty))),
            failure.origin,
        );
        let path = e.fact(
            FactValue::TypePath(rendered!(
                p.strings(failure.path.iter().map(String::as_str))
            )),
            failure.origin,
        );
        e.causes.push((0, actual));
        e.causes.push((actual, path));
        d.notes.push(rendered!(p.text(format_args!(
            "Within {}, {} has type {}, which does not support {expected}.",
            rendered!(p.ty(ty)),
            rendered!(p.join(failure.path.iter().map(String::as_str), " → ", "")),
            rendered!(p.ty(&failure.ty))
        ))));
        if let Some(at) = failure.origin {
            d.labels.push(Label {
                span: at,
                message: rendered!(p.text(format_args!(
                    "This part requires {}.",
                    rendered!(p.ty(&failure.ty))
                ))),
                primary: false,
            });
        }
    }
    match (&failure.ty, requirement) {
        (Ty::Rigid { name, .. }, Requirement::Equality | Requirement::Order) => {
            let capability = if requirement == Requirement::Order { "order" } else { "equality" };
            e.proposals.push(Proposal { kind: ProposalKind::Template, preferred: false, needs_ownership_check: false,
                message: "If this generic operation requires that capability, declare it:".into(), preview: rendered!(p.text(format_args!("where {name} supports {capability}"))), preview_changes: vec![], assumption: None, edits: vec![], evidence: vec![0, 1], validation: None });
        }
        (Ty::Named(name, _), Requirement::Numeric) if name == "Nat" => d.notes.push("Only `+` and `*` apply to two Nats, because their results cannot be negative. Convert with `as integer` for other arithmetic.".into()),
        (_, Requirement::Additive) if matches!(operation, "+" | "plus") => d.notes.push("Add numbers or join text values of the same type. For a String containing other values, use interpolation such as `\"Total: ${amount}\"`.".into()),
        (_, Requirement::Numeric | Requirement::Additive) => d.notes.push("Use numeric operands. When the value contains an amount, select that numeric field explicitly.".into()),
        (_, Requirement::Order) => d.notes.push("Select an ordered key, such as an Int, Number or String, and compare that key.".into()),
        (_, Requirement::Equality) => d.notes.push("Compare values or selected fields that support equality. Functions and capability handles have no structural equality.".into()),
        (_, Requirement::Collection) => d.notes.push("Use the List, Set or Dictionary view required by this operation.".into()),
    }
    p.finish(d.explained(e))
}

pub(super) fn function_signature(
    presentation: presentation::Context<'_>,
    expected: &Ty,
    actual: &Ty,
    span: Span,
    code: &'static str,
    rule: &'static str,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(
        presentation,
        span,
        &[expected, actual],
        &[]
    ));
    fn signature(ty: &Ty) -> Option<(&[(String, Ty)], u16)> {
        match ty {
            Ty::Function(parameters, _, effects) => Some((parameters, *effects)),
            Ty::Named(name, args) if name == "List" => args.first().and_then(signature),
            _ => None,
        }
    }
    let (accepted, available) = signature(expected).expect("expected callable shape");
    let (supplied, required) = signature(actual).expect("actual callable shape");
    let mut e = Explanation::new(Reason::FunctionSignature);
    e.fact(
        FactValue::ExpectedType {
            value: rendered!(p.ty(expected)),
            requirement: "expected function signature".into(),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(actual))), Some(span));
    e.fact(
        FactValue::Labels {
            accepted: rendered!(p.strings(accepted.iter().map(|(label, _)| label.as_str()))),
            supplied: rendered!(p.strings(supplied.iter().map(|(label, _)| label.as_str()))),
        },
        Some(span),
    );
    e.fact(
        FactValue::Effects {
            required: effect_strings(required),
            available: effect_strings(available),
        },
        Some(span),
    );
    let mut d = issue(
        code,
        rule,
        "This function value does not fit the labels or effects required here.",
        span,
    );
    d.notes.push(rendered!(p.text(format_args!(
        "Needed: {}. Supplied: {}.",
        rendered!(p.ty(expected)),
        rendered!(p.ty(actual))
    ))));
    d.notes.push("Use a function with the expected labels and permitted effects. A wrapper can map argument labels explicitly.".into());
    p.finish(d.explained(e))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn required_effects(
    presentation: presentation::Context<'_>,
    name: &str,
    required: u16,
    available: u16,
    span: Span,
    origin: Option<Span>,
    requirement_origin: Option<Span>,
    guard_context: Option<&str>,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[], &[name]));
    let shown_name = rendered!(p.name(name));
    let guard = guard_context.is_some();
    let permitted = if guard { 0 } else { available };
    let missing = effect_strings(required & !permitted);
    let mut e = Explanation::new(Reason::RequiredEffects);
    e.fact(
        FactValue::Operation(rendered!(p.name(name))),
        requirement_origin.or(Some(span)),
    );
    e.fact(
        FactValue::Effects {
            required: effect_strings(required),
            available: effect_strings(permitted),
        },
        origin,
    );
    let mut d = issue(
        "E_EFFECT",
        "R053",
        rendered!(p.text(format_args!(
            "`{shown_name}` needs {}, which {} does not permit.",
            missing
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", "),
            guard_context.unwrap_or("this function")
        ))),
        span,
    );
    if let Some(span) = origin {
        d.labels.push(Label {
            span,
            message: rendered!(p.text(format_args!(
                "Available effects: [{}].",
                effect_strings(permitted).join(", ")
            ))),
            primary: false,
        });
    }
    if let Some(at) = requirement_origin.filter(|at| Some(*at) != origin) {
        d.labels.push(Label {
            span: at,
            message: rendered!(p.text(format_args!(
                "`{shown_name}` declares [{}].",
                effect_strings(required).join(", ")
            ))),
            primary: false,
        });
    }
    d.notes.push(if guard { rendered!(p.text(format_args!("Evaluate the effectful operation outside {} and pass its result into the pure expression.", guard_context.unwrap()))) } else { rendered!(p.text(format_args!("If this function should perform the operation, include {} in its `requires` declaration. Its callers must permit those effects too.", missing.iter().map(|s|format!("`{s}`")).collect::<Vec<_>>().join(", ")))) });
    p.finish(d.explained(e))
}

pub(super) fn effect_name(
    checker: &Checker,
    name: &str,
    declared: &[String],
    span: Span,
    previous: Option<Span>,
) -> Diagnostic {
    let duplicate = previous.is_some();
    let mut e = Explanation::new(if duplicate {
        Reason::DuplicateEffect
    } else {
        Reason::UnknownEffect
    });
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "effect".into(),
        },
        Some(span),
    );
    if duplicate {
        e.fact(
            FactValue::Effects {
                required: vec![name.into()],
                available: declared.to_vec(),
            },
            Some(span),
        );
    } else {
        e.fact(
            FactValue::Alternatives {
                namespace: "effect".into(),
                owner: None,
                names: checker
                    .standard_intrinsics
                    .profile
                    .effect_names()
                    .iter()
                    .map(|name| (*name).into())
                    .collect(),
            },
            None,
        );
    }
    if !duplicate && checker.assistance_enabled {
        let initial_work = checker.assistance_work.get();
        let mut candidates = Vec::new();
        for candidate in checker
            .standard_intrinsics
            .profile
            .effect_names()
            .iter()
            .copied()
        {
            if declared.iter().any(|d| d == candidate) {
                continue;
            }
            let work = name.len().min(128).saturating_mul(candidate.len()).max(1);
            if !checker.charge_assistance(work) {
                e.assistance_truncated = true;
                break;
            }
            if let Some(distance) = diagnostics::spelling_distance(name, candidate) {
                candidates.push((distance, candidate));
            }
        }
        e.assistance_work = checker.assistance_work.get().saturating_sub(initial_work);
        candidates.sort();
        for (distance, candidate) in candidates.iter().take(3) {
            e.proposals.push(Proposal {
                kind: ProposalKind::Hint,
                preferred: candidates.first().is_some_and(|first| {
                    first.1 == *candidate
                        && candidates.get(1).is_none_or(|second| second.0 != *distance)
                }),
                needs_ownership_check: false,
                message: format!("Did you mean `{candidate}`?"),
                preview: String::new(),
                preview_changes: vec![],
                assumption: None,
                edits: vec![SourceEdit {
                    span,
                    replacement: (*candidate).into(),
                }],
                evidence: vec![0, 1],
                validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
            });
        }
    }
    let mut d = issue(
        "E_EFFECT",
        "R053",
        if duplicate {
            format!("`{name}` appears more than once in this effect declaration.")
        } else if rava_core::EFFECT_NAMES.contains(&name) {
            format!(
                "`{name}` is an effect of language {}.",
                rava_core::LanguageProfile::V0_2.language()
            )
        } else {
            format!("`{name}` is not a declared Rava effect.")
        },
        span,
    );
    if let Some(at) = previous {
        d.labels.push(Label {
            span: at,
            message: "The first occurrence is here.".into(),
            primary: false,
        });
    }
    d.notes.push(if duplicate {
        "List each required effect once.".into()
    } else {
        format!(
            "Available effects: {}.",
            checker
                .standard_intrinsics
                .profile
                .effect_names()
                .iter()
                .map(|s| format!("`{s}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    });
    d.explained(e)
}

pub(super) fn variant_required(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut e = Explanation::new(Reason::VariantRequired);
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R023".into(),
            detail: "Constructor patterns need a variant with declared cases.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R023",
        rendered!(p.text(format_args!(
            "{} has no variant cases to match here.",
            rendered!(p.ty(ty))
        ))),
        span,
    );
    d.notes.push("Use a literal or record-field pattern supported by the subject, or match the variant value you intended.".into());
    p.finish(d.explained(e))
}

pub(super) fn record_required(
    presentation: presentation::Context<'_>,
    name: &str,
    span: Span,
    origin: Option<Span>,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[], &[name]));
    let shown_name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::RecordRequired);
    e.fact(
        FactValue::Name {
            spelling: rendered!(p.name(name)),
            namespace: "record type".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R013".into(),
            detail: "Braced field construction requires a declared constructible record type."
                .into(),
        },
        origin,
    );
    let mut d = issue(
        "E_TYPE",
        "R013",
        rendered!(p.text(format_args!(
            "`{shown_name}` cannot be constructed with named fields."
        ))),
        span,
    );
    if let Some(span) = origin {
        d.labels.push(Label {
            span,
            message: "This is its type declaration.".into(),
            primary: false,
        });
    }
    d.notes.push("Use a record declared with `type … has`. A variant is constructed by naming one of its cases and supplying its payload with `with`.".into());
    p.finish(d.explained(e))
}

pub(super) fn private_carrier(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    field: &str,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut e = Explanation::new(Reason::PrivateCarrier);
    e.fact(
        FactValue::Name {
            spelling: field.into(),
            namespace: "field".into(),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R044".into(),
            detail: "This carrier exposes a typed public interface instead of direct fields."
                .into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R044",
        rendered!(p.text(format_args!(
            "{} exposes its contents through operations; `{field}` is not a public field.",
            rendered!(p.ty(ty))
        ))),
        span,
    );
    d.notes
        .push("Use the accessor or conversion operation provided for this type.".into());
    p.finish(d.explained(e))
}

pub(super) fn pattern_payload(
    presentation: presentation::Context<'_>,
    name: &str,
    owner: &Ty,
    payload: Option<&Ty>,
    supplied: bool,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::once(owner).chain(payload.into_iter()),
        std::iter::once(name)
    ));
    let shown_name = rendered!(p.name(name));
    let insertion = rendered!(p.source_spelling(name));
    let constructor = insertion.as_deref().unwrap_or("⟨constructor⟩");
    let mut e = Explanation::new(Reason::PayloadArity);
    e.fact(
        FactValue::Name {
            spelling: rendered!(p.name(name)),
            namespace: "constructor pattern".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Arity {
            role: "payload binding".into(),
            expected: usize::from(payload.is_some()),
            actual: usize::from(supplied),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(owner))), Some(span));
    let message = if let Some(payload) = payload {
        e.fact(
            FactValue::ExpectedType {
                value: rendered!(p.ty(payload)),
                requirement: "constructor payload binding".into(),
            },
            Some(span),
        );
        rendered!(p.text(format_args!(
            "`{shown_name}` carries {}. Give that value a local name after `with`.",
            rendered!(p.ty(payload))
        )))
    } else {
        rendered!(p.text(format_args!(
            "`{shown_name}` carries no value to bind. Remove `with` and its local name."
        )))
    };
    let mut d = issue("E_TYPE", "R023", message, span).explained(e);
    d.notes.push(if let Some(payload) = payload {
        rendered!(p.text(format_args!(
            "Use `is {constructor} with ⟨local name⟩ then`. The name is available as {} inside this arm.",
            rendered!(p.ty(payload))
        )))
    } else {
        rendered!(p.text(format_args!("Use `is {constructor} then`, followed by the arm's body.")))
    });
    p.finish(d)
}
