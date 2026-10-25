//! Rules and collection expressions retain their source vocabulary and carrier.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::{
    Label,
    diagnostic::{
        Explanation, FactValue, Proposal, ProposalKind, Reason, SourceEdit, ValidationResult,
        ValidationScope,
    },
};

pub(super) fn nominal(
    presentation: presentation::Context<'_>,
    name: &str,
    role: &str,
    ty: &Ty,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[name]));
    let name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::VocabularyNominal);
    e.fact(
        FactValue::Name {
            spelling: rendered!(p.text(format_args!("{name}"))),
            namespace: role.into(),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    e.fact(
        FactValue::Requirement {
            rule: "R033".into(),
            detail: "Narrative vocabulary names a declared record or variant type.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_VOCABULARY",
        "R033",
        rendered!(p.text(format_args!(
            "`{name}` needs a declared record or variant as its subject; this is {}.",
            rendered!(p.ty(ty))
        ))),
        span,
    );
    d.notes.push("Name the record or variant that this vocabulary describes. Scalar values can be checked directly by a predicate rule.".into());
    p.finish(d.explained(e))
}

pub(super) fn selector(
    presentation: presentation::Context<'_>,
    name: &str,
    signature: &Signature,
    span: Span,
    origin: Span,
    collection: bool,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        signature
            .parameters
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(&signature.result)),
        [name, signature.origins.name.as_str()].into_iter()
    ));
    let shown_name = rendered!(p.name(name));
    let mut e = Explanation::new(Reason::VocabularySelector);
    e.fact(rendered!(signature.presented_fact(&p)), Some(origin));
    e.fact(
        FactValue::Requirement {
            rule: "R033".into(),
            detail: "A members selector is pure, takes one subject and returns a List or Set."
                .into(),
        },
        Some(span),
    );
    let message = if collection {
        rendered!(p.text(format_args!(
            "`{shown_name}` returns {}, but a members phrase needs a List or Set.",
            rendered!(p.ty(&signature.result))
        )))
    } else {
        rendered!(p.text(format_args!(
            "`{shown_name}` takes {} parameters and requires [{}]; a members selector needs one parameter and no effects.",
            signature.parameters.len(),
            effect_strings(signature.effects).join(", ")
        )))
    };
    let mut d = issue("E_VOCABULARY", "R033", message, span);
    d.labels.push(Label {
        span: origin,
        message: rendered!(p.text(format_args!(
            "The selector is {}.",
            rendered!(signature.presented_display(&p))
        ))),
        primary: false,
    });
    d.notes.push(
        "Use a pure function that accepts this subject and selects its List or Set of members."
            .into(),
    );
    p.finish(d.explained(e))
}

pub(super) fn field_selector(
    presentation: presentation::Context<'_>,
    name: &str,
    ty: &Ty,
    required: &str,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut explanation = Explanation::new(Reason::TypeConstraint);
    explanation.fact(
        FactValue::Operation("members field selection".into()),
        Some(span),
    );
    explanation.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    explanation.fact(
        FactValue::Requirement {
            rule: "R033".into(),
            detail: required.into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R033",
        rendered!(p.text(format_args!(
            "`its {name}` needs {required}; this is {}.",
            rendered!(p.ty(ty))
        ))),
        span,
    );
    d.notes.push("Use a direct List or Set field of an ordinary record, or select the collection with a pure function.".into());
    p.finish(d.explained(explanation))
}

pub(super) fn sentence_name(name: &str, span: Span) -> Diagnostic {
    let mut e = Explanation::new(Reason::SentenceQualifier);
    e.fact(
        FactValue::Name {
            spelling: name.into(),
            namespace: "sentence rule".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Syntax {
            expected: vec!["a qualifier followed by a declared noun".into()],
            found: name.into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_VOCABULARY",
        "R034",
        format!("`{name}` has no qualifier before its noun."),
        span,
    );
    d.notes.push("Give the rule a phrase containing its qualifier and noun: `A ⟨qualifier⟩ ⟨noun⟩ must have …`. The full phrase is the rule's name.".into());
    d.explained(e)
}

pub(super) fn sentence_threshold(span: Span) -> Diagnostic {
    let mut e = Explanation::new(Reason::SentenceThreshold);
    e.fact(
        FactValue::Syntax {
            expected: vec!["a non-negative integer literal".into()],
            found: "an expression instead of a literal".into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R034".into(),
            detail: "A sentence declaration records its count as a literal.".into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R034",
        "This sentence rule needs a literal count.",
        span,
    );
    d.notes.push("Write the required non-negative count here. For a count computed from a value, use a predicate rule containing a quantified expression.".into());
    d.explained(e)
}

pub(super) fn percentage(value: &str, span: Span) -> Diagnostic {
    let mut e = Explanation::new(Reason::QuantifierPercentage);
    e.fact(
        FactValue::Bounds {
            domain: "percentage".into(),
            minimum: Some("0".into()),
            maximum: Some("100".into()),
            observed: value.into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_RANGE",
        "R037",
        format!("`{value}%` is outside the percentage range, 0% through 100%."),
        span,
    );
    d.notes.push("Choose the intended percentage within that range. To compare an absolute number of matching values, use a count quantifier.".into());
    d.explained(e)
}

pub(super) fn input(
    presentation: presentation::Context<'_>,
    ty: &Ty,
    quantifier: bool,
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[ty], &[]));
    let mut e = Explanation::new(if quantifier {
        Reason::QuantifierInput
    } else {
        Reason::QueryInput
    });
    e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
    let (required, rule) = if quantifier {
        ("List or Set", "R036")
    } else {
        ("an ordered List", "R039")
    };
    e.fact(
        FactValue::Requirement {
            rule: rule.into(),
            detail: required.into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        rule,
        rendered!(p.text(format_args!(
            "This {} needs {required}; its input is {}.",
            if quantifier { "quantifier" } else { "query" },
            rendered!(p.ty(ty))
        ))),
        span,
    );
    d.notes.push(if quantifier { "Select the collection whose members should be tested. A List counts occurrences; a Set counts distinct values.".into() } else { "Supply a List with the required encounter order. For a Set, choose an explicit conversion and ordering before starting the query.".into() });
    p.finish(d.explained(e))
}

pub(super) fn terminal(
    presentation: presentation::Context<'_>,
    operation: &str,
    input: &Ty,
    output: Option<&Ty>,
    span: Span,
    next: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        std::iter::once(input).chain(output.into_iter()),
        std::iter::empty()
    ));
    let mut e = Explanation::new(Reason::QueryTerminal);
    e.fact(
        FactValue::QueryStage {
            operation: operation.into(),
            input: rendered!(p.ty(input)),
            output: rendered!(output.map(|ty| p.ty(ty)).transpose()),
            row: None,
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R041".into(),
            detail: "An aggregate finishes the query and produces its result.".into(),
        },
        Some(next),
    );
    let mut d = issue(
        "E_QUERY_TERMINAL",
        "R041",
        rendered!(p.text(format_args!(
            "`{operation}` finishes this query; the following stage has no rows to process."
        ))),
        span,
    );
    d.labels.push(Label {
        span: next,
        message: "This stage follows the aggregate.".into(),
        primary: false,
    });
    d.notes.push("Move the row-processing stage before `calculate`, or bind the aggregate result and use it in a separate expression.".into());
    p.finish(d.explained(e))
}

pub(super) enum PathProblem {
    Empty,
    Spelling,
    Opaque,
    UnknownField,
}
struct CorrectedPath<'a> {
    path: &'a str,
    segment: usize,
    replacement: &'a str,
}
impl std::fmt::Display for CorrectedPath<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("\"")?;
        for (index, original) in self.path.split('.').enumerate() {
            if index > 0 {
                f.write_str(".")?;
            }
            let value = if index == self.segment {
                self.replacement
            } else {
                original
            };
            for character in value.chars() {
                match character {
                    '\\' => f.write_str("\\\\")?,
                    '"' => f.write_str("\\\"")?,
                    character => write!(f, "{character}")?,
                }
            }
        }
        f.write_str("\"")
    }
}
pub(super) fn path(
    checker: &Checker,
    problem: PathProblem,
    path: &str,
    segment: usize,
    owner: &Ty,
    fields: &[(String, Ty, Span)],
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        checker.presentation_context(),
        span,
        std::iter::once(owner).chain(fields.iter().map(|(_, ty, _)| ty)),
        std::iter::empty()
    ));
    let reason = match problem {
        PathProblem::Empty | PathProblem::Spelling => Reason::PathSyntax,
        PathProblem::Opaque => Reason::PathOpaque,
        PathProblem::UnknownField => Reason::PathField,
    };
    let field = path.split('.').nth(segment).unwrap_or_default();
    let mut traversed = rendered!(p.vector(path.split('.').take(segment).count()));
    for part in path.split('.').take(segment) {
        traversed.push(rendered!(p.text(format_args!("{part}"))));
    }
    let mut members = rendered!(p.vector(fields.len()));
    for (name, ty, _) in fields {
        members.push((
            rendered!(p.text(format_args!("{name}"))),
            rendered!(p.ty(ty)),
        ));
    }
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Selection {
            path: rendered!(p.text(format_args!("{path}"))),
            segment,
            owner: rendered!(p.ty(owner)),
            traversed,
        },
        Some(span),
    );
    e.fact(
        FactValue::Shape {
            owner: rendered!(p.ty(owner)),
            members,
        },
        Some(span),
    );
    if matches!(problem, PathProblem::UnknownField) && checker.assistance_enabled {
        let initial_work = checker.assistance_work.get();
        e.assistance_truncated = fields.len() > 256;
        let mut candidates = rendered!(p.vector(fields.len().min(256)));
        for (name, ty, origin) in fields.iter().take(256) {
            let work = field
                .len()
                .min(128)
                .saturating_mul(name.len().min(128))
                .max(1);
            if !checker.charge_assistance(work) {
                e.assistance_truncated = true;
                break;
            }
            if let Some(distance) = diagnostics::spelling_distance(field, name) {
                candidates.push((distance, name, ty, origin));
            }
        }
        e.assistance_work = checker.assistance_work.get().saturating_sub(initial_work);
        candidates.sort_unstable_by_key(|(distance, name, _, _)| (*distance, *name));
        for (distance, name, ty, origin) in candidates.iter().take(3) {
            let symbol = e.fact(
                FactValue::Symbol {
                    name: rendered!(p.text(format_args!("{name}"))),
                    namespace: "field".into(),
                    value_type: Some(rendered!(p.ty(ty))),
                },
                Some(**origin),
            );
            let literal = rendered!(p.text(format_args!(
                "{}",
                CorrectedPath {
                    path,
                    segment,
                    replacement: name
                }
            )));
            e.proposals.push(Proposal {
                kind: ProposalKind::Hint,
                preferred: candidates.first().is_some_and(|first| first.1 == *name)
                    && candidates.get(1).is_none_or(|other| other.0 != *distance),
                needs_ownership_check: false,
                message: rendered!(p.text(format_args!(
                    "Did you mean `{name}` of {}?",
                    rendered!(p.ty(ty))
                ))),
                preview: String::new(),
                preview_changes: vec![],
                assumption: None,
                edits: vec![SourceEdit {
                    span,
                    replacement: literal,
                }],
                evidence: vec![0, symbol],
                validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
            });
        }
    }
    let mut field_help = rendered!(p.vector(fields.len()));
    for (name, ty, _) in fields {
        field_help.push(rendered!(
            p.text(format_args!("`{name}` of {}", rendered!(p.ty(ty))))
        ));
    }
    let (headline, help) = match problem {
        PathProblem::Empty => ("This extraction path has no field to select.".into(), "Write at least one field name inside the path string.".into()),
        PathProblem::Spelling => (rendered!(p.text(format_args!("`{field}` is not a field name in this path."))), "Separate ordinary field names with dots: `⟨field⟩.⟨field⟩`. Empty segments and arbitrary expressions cannot be used as field names.".into()),
        PathProblem::Opaque => (rendered!(p.text(format_args!("The path reaches {}; its fields are private.", rendered!(p.ty(owner))))), "Use this type's public accessor, then extract from the returned value.".into()),
        PathProblem::UnknownField => (rendered!(p.text(format_args!("The path asks for `{field}`, but {} has no such field.", rendered!(p.ty(owner))))), rendered!(p.text(format_args!("At this step the available fields are {}.", rendered!(p.join(field_help.iter().map(String::as_str), ", ", "")))))),
    };
    let mut d = issue("E_TYPE", "R045", headline, span);
    d.notes.push(help);
    if segment > 0 {
        d.notes.push(rendered!(p.text(format_args!(
            "The preceding path `{}` leads to {}.",
            rendered!(p.join(path.split('.').take(segment), ".", "")),
            rendered!(p.ty(owner))
        ))));
    }
    p.finish(d.explained(e))
}

pub(super) fn context(
    presentation: presentation::Context<'_>,
    diagnostic: &mut Diagnostic,
    fact: FactValue,
    at: Span,
) -> Result<(), Diagnostic> {
    let p = Presentation::prepare(presentation, at, &[], &[])?;
    let message = match &fact {
        FactValue::QueryStage {
            operation,
            input,
            row,
            ..
        } => {
            let detail = match row {
                Some((name, ty)) => p.text(format_args!(" Its row `{name}` has type {ty}."))?,
                None => String::new(),
            };
            p.text(format_args!("`{operation}` receives {input}.{detail}"))?
        }
        FactValue::Population {
            carrier,
            element,
            counting,
        } => p.text(format_args!(
            "This quantifier tests {element} members from {carrier}, counting {counting}."
        ))?,
        FactValue::Rule { name, subject } => {
            p.text(format_args!("Rule `{name}` checks {subject} values."))?
        }
        FactValue::Selection {
            path,
            segment,
            owner,
            ..
        } => p.text(format_args!(
            "In path `{path}`, segment {} is selected from {owner}.",
            segment + 1
        ))?,
        _ => return Ok(()),
    };
    if let Some(e) = &mut diagnostic.explanation
        && !e.facts.iter().any(|f| f.value == fact)
    {
        e.fact(fact, Some(at));
    }
    if !diagnostic.notes.contains(&message) {
        diagnostic.notes.push(message);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrected_paths_stream_the_original_literal_escaping() {
        for (path, segment, replacement) in [
            ("user.nae", 1, "name"),
            ("café.nae", 1, "name"),
            ("user.nae", 1, "quoted\"and\\slashed"),
        ] {
            let mut pieces: Vec<_> = path.split('.').collect();
            pieces[segment] = replacement;
            let expected = format!(
                "\"{}\"",
                pieces.join(".").replace('\\', "\\\\").replace('"', "\\\"")
            );
            assert_eq!(
                CorrectedPath {
                    path,
                    segment,
                    replacement
                }
                .to_string(),
                expected
            );
        }
    }
    #[test]
    fn path_and_effect_spelling_share_the_analysis_budget_and_candidate_bound() {
        let source = rava_source::SourceStore::default()
            .add("bounded.rava", b"", rava_source::SourceLimit::default())
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let checker = Checker::with_options(&module, true, None).unwrap();
        let span = source.span(0..0).unwrap();
        let mut fields: Vec<_> = (0..256)
            .map(|i| (format!("field{i}"), Ty::Int, span))
            .collect();
        fields.push(("amount".into(), Ty::Int, span));
        let d = path(
            &checker,
            PathProblem::UnknownField,
            "amont",
            0,
            &Ty::named("Sale", vec![]),
            &fields,
            span,
        );
        let e = d.explanation.unwrap();
        assert!(e.assistance_truncated);
        assert!(e.assistance_work > 0);
        assert!(e.proposals.is_empty());
        checker.assistance_work.set(49_999);
        let d = path(
            &checker,
            PathProblem::UnknownField,
            "amont",
            0,
            &Ty::named("Sale", vec![]),
            &fields[256..],
            span,
        );
        let e = d.explanation.unwrap();
        assert!(e.assistance_truncated && e.proposals.is_empty());
        assert_eq!(e.assistance_work, 1);
        let d = type_diagnostics::effect_name(&checker, "Netwok", &[], span, None);
        let e = d.explanation.unwrap();
        assert_eq!(e.reason, Reason::UnknownEffect);
        assert!(e.assistance_truncated && e.proposals.is_empty());
        assert_eq!(e.assistance_work, 0);
        assert_eq!(checker.assistance_work.get(), 50_000);
    }
}
