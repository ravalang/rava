//! Embedded-format evidence is translated through its retained source fragment.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::{
    Label,
    diagnostic::{Explanation, FactValue, Proposal, ProposalKind, Reason},
};

pub(super) fn check_json_pointer(value: &str, span: Span) -> Result<(), Diagnostic> {
    let mut bytes = value.bytes();
    let valid_start = value.is_empty() || value.starts_with('/');
    let mut valid_escapes = true;
    while let Some(byte) = bytes.next() {
        if byte == b'~' && !matches!(bytes.next(), Some(b'0' | b'1')) {
            valid_escapes = false;
            break;
        }
    }
    if valid_start && valid_escapes {
        return Ok(());
    }
    let mut explanation = Explanation::new(Reason::DocumentSyntax);
    explanation.fact(
        FactValue::Document {
            format: "JSON Pointer".into(),
            context: "literal argument".into(),
        },
        Some(span),
    );
    explanation.fact(
        FactValue::Syntax {
            expected: vec![
                "an empty string or a path starting with `/`, with `~0` and `~1` escapes".into(),
            ],
            found: "an invalid JSON Pointer spelling".into(),
        },
        Some(span),
    );
    let mut diagnostic = issue(
        "E_FORMAT",
        "R059",
        "This literal is not a valid JSON Pointer.",
        span,
    );
    diagnostic.notes.push("Use an empty string for the root, `/name` for a member, `~0` for `~`, and `~1` for `/` inside a member name.".into());
    Err(diagnostic.explained(explanation))
}

pub(super) fn json(literal: &ast::DeferredLiteral, error: rava_format::Error) -> Diagnostic {
    use rava_format::{Evidence, JsonSyntax};
    let mut span = literal
        .origin
        .subspan(error.range)
        .unwrap_or(literal.origin.span());
    let reason = match &error.evidence {
        Evidence::JsonSyntax { .. } => Reason::DocumentSyntax,
        Evidence::DuplicateKey { .. } => Reason::DocumentDuplicateKey,
        Evidence::Budget { .. } => Reason::DocumentLimit,
        Evidence::Number { .. } => Reason::DocumentNumber,
        Evidence::Value { .. } => Reason::DocumentValue,
    };
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Document {
            format: "JSON".into(),
            context: "native literal".into(),
        },
        Some(literal.origin.span()),
    );
    let (headline, help) = match error.evidence {
        Evidence::JsonSyntax { problem, found } => {
            e.fact(
                FactValue::Syntax {
                    expected: problem.expected().iter().map(|s| (*s).into()).collect(),
                    found: found
                        .map(|c| format!("`{c}`"))
                        .unwrap_or("the end of the literal".into()),
                },
                Some(span),
            );
            match problem {
                JsonSyntax::ObjectColon => {
                    span = span.start_anchor();
                    e.fact(FactValue::Insertion { expected: Some(":".into()) }, Some(span));
                    ("This JSON key needs `:` before its value.".into(), "Separate the key and value with a colon: `\"⟨key⟩\": ⟨value⟩`.".into())
                }
                JsonSyntax::Value => ("This JSON position needs a value.".into(), "Use null, true or false, a number, a quoted string, an array, an object, or a supported `${binding}` insertion.".into()),
                JsonSyntax::ObjectKey => ("A JSON object key needs double quotes.".into(), "Write the key as a quoted string, followed by `:` and its value.".into()),
                JsonSyntax::Separator(close) => (format!("This JSON entry needs a comma or `{close}` after it."), format!("Use a comma to add another entry, or `{close}` to finish this {}.", if close == '}' { "object" } else { "array" })),
                JsonSyntax::QuotedHole => ("This JSON insertion is inside a quoted string or key.".into(), "Insert the binding in a complete value position, such as `\"name\": ${name}`. JSON supplies the correct quotes and escaping for a String value.".into()),
                JsonSyntax::HoleStart | JsonSyntax::HoleName => ("This JSON insertion needs one binding name.".into(), "Use `${name}`. Bind a computed expression before the literal, then insert that binding.".into()),
                JsonSyntax::TrailingInput => ("The JSON document is complete, but more input follows it.".into(), "Keep one root JSON value. Put several values in an array if they belong together.".into()),
                JsonSyntax::StringEnd => ("This JSON string has no closing double quote.".into(), "Close the string with `\"`; escape an embedded quote as `\\\"`.".into()),
                JsonSyntax::StringControl => ("This JSON string contains an unescaped control character.".into(), "Use an escape such as `\\n`, `\\r` or `\\t` for the intended character.".into()),
                JsonSyntax::Escape | JsonSyntax::HexDigits => ("This JSON escape is incomplete or unsupported.".into(), format!("Use {}.", problem.expected().join(" or "))),
                JsonSyntax::LowSurrogate | JsonSyntax::InvalidLowSurrogate | JsonSyntax::UnpairedSurrogate => ("These JSON Unicode escapes do not form a character.".into(), "Pair a high-surrogate escape with a low surrogate from DC00 through DFFF, or write the Unicode character directly.".into()),
                JsonSyntax::IntegerDigits | JsonSyntax::FractionDigits | JsonSyntax::ExponentDigits => ("This JSON number stops before its digits are complete.".into(), "Supply the missing decimal digits after the sign, decimal point, or exponent marker shown here.".into()),
                JsonSyntax::Encoding => ("This JSON input is not valid UTF-8.".into(), "Decode or transcode the input to UTF-8 before parsing it.".into()),
            }
        }
        Evidence::DuplicateKey { key, previous } => {
            e.fact(
                FactValue::Name {
                    spelling: key.clone(),
                    namespace: "JSON object key".into(),
                },
                Some(span),
            );
            if let Some(previous) = previous.and_then(|range| literal.origin.subspan(range).ok()) {
                e.fact(
                    FactValue::Name {
                        spelling: key.clone(),
                        namespace: "JSON object key".into(),
                    },
                    Some(previous),
                );
            }
            (format!("`{key}` appears twice in this JSON object."), "Keep one value for this key, or choose a different key for the other value. Escaped spellings that decode to the same key count as duplicates.".into())
        }
        Evidence::Budget {
            resource,
            maximum,
            observed,
        } => {
            e.fact(
                FactValue::Budget {
                    name: resource.into(),
                    maximum: maximum.map(|n| n as u64),
                    observed: observed.map(|n| n as u64),
                },
                Some(span),
            );
            (
                match (maximum, observed) {
                    (Some(maximum), Some(observed)) => format!(
                        "This JSON operation needs {observed} {resource}; the supported limit is {maximum}."
                    ),
                    (Some(maximum), None) => {
                        format!("This JSON operation exceeds its {resource} limit of {maximum}.")
                    }
                    _ => "Memory could not be reserved for this JSON operation.".into(),
                },
                "Reduce the document, nesting, or exact-number expansion that reaches this limit."
                    .into(),
            )
        }
        Evidence::Number { requirement } => {
            e.fact(
                FactValue::Requirement {
                    rule: "R059".into(),
                    detail: requirement.into(),
                },
                Some(span),
            );
            (format!("This JSON number needs {requirement}."), "Use a finite decimal representation. Choose a rounding policy explicitly when converting an exact fraction that does not terminate.".into())
        }
        Evidence::Value { requirement } => {
            e.fact(
                FactValue::Requirement {
                    rule: "R060".into(),
                    detail: requirement.into(),
                },
                Some(span),
            );
            (
                "This JSON value is not ready to serialize.".into(),
                requirement.into(),
            )
        }
    };
    let code = if reason == Reason::DocumentLimit {
        "E_LIMIT"
    } else {
        "E_FORMAT"
    };
    let mut d = issue(code, "R059", headline, span);
    d.notes.push(help);
    if reason == Reason::DocumentDuplicateKey {
        for fact in e.facts.iter().skip(2) {
            if let Some(at) = fact.origin {
                d.labels.push(Label {
                    span: at,
                    message: "The first spelling of this key is here.".into(),
                    primary: false,
                });
            }
        }
    }
    d.explained(e)
}

pub(super) fn insertion(
    presentation: presentation::Context<'_>,
    format: &str,
    context: &str,
    actual: &Ty,
    accepted: &[&str],
    span: Span,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare(presentation, span, &[actual], &[]));
    let mut e = Explanation::new(Reason::InterpolationType);
    e.fact(
        FactValue::Document {
            format: format.into(),
            context: context.into(),
        },
        Some(span),
    );
    e.fact(FactValue::ActualType(rendered!(p.ty(actual))), Some(span));
    e.fact(
        FactValue::Alternatives {
            namespace: "insertion type".into(),
            owner: Some(format.into()),
            names: accepted.iter().map(|s| (*s).into()).collect(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R060",
        rendered!(p.text(format_args!(
            "This {format} {context} cannot insert {} directly.",
            rendered!(p.ty(actual))
        ))),
        span,
    );
    d.notes.push(rendered!(p.text(format_args!(
        "Accepted values: {}. Convert or select the intended representation before inserting it.",
        accepted
            .iter()
            .map(|ty| format!("`{ty}`"))
            .collect::<Vec<_>>()
            .join(", ")
    ))));
    if *actual == Ty::Number && accepted.contains(&"FiniteDecimal") {
        d.notes.push("`call finite decimal(value: …)` checks whether this exact Number has a finite decimal representation. Handle its Outcome and insert the perfect FiniteDecimal value.".into());
        e.proposals.push(Proposal { kind: ProposalKind::Template, preferred: false, needs_ownership_check: false, message: "Check the number before constructing the JSON:".into(), preview: "when call finite decimal(value: ⟨Number⟩)\n  is perfect with decimal then\n    ⟨construct JSON using decimal⟩\n  is imperfect with reason then\n    ⟨handle JsonIssue⟩".into(), preview_changes: vec![], assumption: None, edits: vec![], evidence: vec![1, 2], validation: None });
    }
    if *actual == Ty::String && accepted == ["SafeUrl"] {
        d.notes.push("`call safe url(from: …)` checks an HTTPS URL. For an application path, use `call safe application url(from: …, using: …)` with ApplicationUrls. Handle the Outcome and insert its perfect SafeUrl value.".into());
        e.proposals.push(Proposal { kind: ProposalKind::Template, preferred: false, needs_ownership_check: false,
            message: "For an HTTPS address, check the URL before constructing the document:".into(),
            preview: "when call safe url(from: ⟨String⟩)\n  is perfect with url then\n    ⟨construct the document using url⟩\n  is imperfect with reason then\n    ⟨handle FormatIssue⟩".into(),
            preview_changes: vec![], assumption: Some("The address is intended to use HTTPS.".into()), edits: vec![], evidence: vec![1, 2], validation: None });
    }
    p.finish(d.explained(e))
}

pub(super) fn internal(format: &str, rule: &'static str, detail: &str, span: Span) -> Diagnostic {
    let mut d =
        crate::failures::internal(crate::failures::Check::DocumentRepresentation, rule, span);
    d.message = format!("Rava could not finish checking this {format} literal.").into();
    if let Some(e) = &mut d.explanation
        && let FactValue::Invariant {
            subject, observed, ..
        } = &mut e.facts[1].value
    {
        *subject = Some(format.into());
        *observed = Some(detail.into());
    }

    d.notes.insert(0, detail.into());
    d
}

pub(super) fn markup(
    literal: &ast::DeferredLiteral,
    error: rava_format::markup::Error,
) -> Diagnostic {
    use rava_format::markup::{Evidence, Issue};
    let format = format_name(&literal.kind);
    let span = literal
        .origin
        .subspan(error.range)
        .unwrap_or(literal.origin.span());
    let reason = match error.evidence {
        Evidence::Syntax { .. } | Evidence::ClosingTag { .. } => Reason::DocumentSyntax,
        Evidence::Profile { .. } => Reason::MarkupProfile,
        Evidence::DuplicateAttribute { .. } => Reason::DocumentDuplicateAttribute,
        Evidence::Url { .. } => Reason::MarkupUrl,
        Evidence::Budget { .. } => Reason::DocumentLimit,
        Evidence::Data { .. } => Reason::DocumentValue,
    };
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Document {
            format: format.into(),
            context: "native literal".into(),
        },
        Some(literal.origin.span()),
    );
    let mut labels = vec![];
    let (headline, help) = match error.evidence {
        Evidence::ClosingTag {
            expected,
            found,
            opener,
        } => {
            let spelling = expected.as_ref().map(|n| format!("</{n}>"));
            e.fact(
                FactValue::Syntax {
                    expected: vec![spelling.clone().unwrap_or("an opening tag".into())],
                    found: found
                        .as_ref()
                        .map(|n| format!("</{n}>"))
                        .unwrap_or("the end of the literal".into()),
                },
                Some(span),
            );
            if let Some(opener) = opener.and_then(|r| literal.origin.subspan(r).ok()) {
                e.fact(
                    FactValue::Requirement {
                        rule: "R059".into(),
                        detail: "the closing tag must match this opening tag".into(),
                    },
                    Some(opener),
                );
                labels.push(Label {
                    span: opener,
                    primary: false,
                    message: "This element starts here.".into(),
                });
            }
            if let Some(spelling) = &spelling {
                if span.range().is_empty() {
                    e.fact(
                        FactValue::Insertion {
                            expected: Some(spelling.clone()),
                        },
                        Some(span),
                    );
                }
                e.proposals.push(Proposal {
                    kind: ProposalKind::Hint,
                    preferred: true,
                    needs_ownership_check: false,
                    message: "Use the matching closing tag:".into(),
                    preview: String::new(),
                    preview_changes: vec![],
                    assumption: None,
                    edits: vec![rava_source::diagnostic::SourceEdit {
                        span,
                        replacement: spelling.clone(),
                    }],
                    evidence: vec![1],
                    validation: Some((
                        rava_source::diagnostic::ValidationScope::Constraint,
                        rava_source::diagnostic::ValidationResult::Incomplete,
                    )),
                });
            }
            match (expected, found) {
                (Some(n), Some(found)) => (format!("Did you mean `</{n}>` to close `<{n}>`?"), format!("This closing tag currently names `<{found}>`.")),
                (Some(n), None) => (format!("`<{n}>` still needs its closing tag `</{n}>`."), "Close this element before the literal ends.".into()),
                (None, Some(n)) => (format!("`</{n}>` has no opening tag here."), "Add the matching opening tag, or remove this closing tag if the element is already complete.".into()),
                (None, None) => unreachable!("a closing-tag error retains its missing or observed tag"),
            }
        }

        Evidence::Syntax {
            expected,
            found,
            opener,
        } => {
            let need = expected.join(" or ");
            e.fact(
                FactValue::Syntax {
                    expected,
                    found: found.clone().unwrap_or("the end of the literal".into()),
                },
                Some(span),
            );
            if span.range().is_empty() {
                e.fact(
                    FactValue::Insertion {
                        expected: Some(need.clone()),
                    },
                    Some(span),
                );
            }
            if let Some(opener) = opener.and_then(|r| literal.origin.subspan(r).ok()) {
                e.fact(
                    FactValue::Requirement {
                        rule: "R059".into(),
                        detail: format!("the construct opened here needs {need}"),
                    },
                    Some(opener),
                );
                labels.push(Label {
                    span: opener,
                    primary: false,
                    message: "This construct starts here.".into(),
                });
            }
            (
                format!("This {format} position needs {need}."),
                found
                    .map(|f| format!("Found `{f}` here."))
                    .unwrap_or_else(|| "Complete this construct before the literal ends.".into()),
            )
        }
        Evidence::Profile {
            construct,
            context,
            allowed,
        } => {
            e.fact(
                FactValue::Name {
                    spelling: construct.clone(),
                    namespace: context.clone(),
                },
                Some(span),
            );
            e.fact(
                FactValue::Alternatives {
                    namespace: context.clone(),
                    owner: Some(format.into()),
                    names: allowed.clone(),
                },
                Some(span),
            );
            (
                format!("`{construct}` is outside Rava's supported {context}."),
                format!("Use {}.", allowed.join(", ")),
            )
        }
        Evidence::DuplicateAttribute { name, previous } => {
            e.fact(
                FactValue::Name {
                    spelling: name.clone(),
                    namespace: "HTML attribute".into(),
                },
                Some(span),
            );
            if let Ok(previous) = literal.origin.subspan(previous) {
                e.fact(
                    FactValue::Name {
                        spelling: name.clone(),
                        namespace: "HTML attribute".into(),
                    },
                    Some(previous),
                );
                labels.push(Label {
                    span: previous,
                    primary: false,
                    message: format!("`{name}` was first supplied here."),
                });
            }
            (format!("`{name}` appears twice on this element."), "Keep one value for the attribute. HTML attribute names are compared without letter case.".into())
        }
        Evidence::Url {
            problem,
            prefix,
            maximum,
            observed,
        } => {
            use rava_format::markup::UrlProblem;
            e.fact(
                FactValue::Requirement {
                    rule: "R059".into(),
                    detail: problem.requirement().into(),
                },
                Some(span),
            );
            if let Some(prefix) = prefix {
                e.fact(
                    FactValue::Name {
                        spelling: prefix,
                        namespace: "approved URL namespace".into(),
                    },
                    Some(span),
                );
            }
            if maximum.is_some() {
                e.fact(
                    FactValue::Budget {
                        name: "URL bytes".into(),
                        maximum: maximum.map(|n| n as u64),
                        observed: observed.map(|n| n as u64),
                    },
                    Some(span),
                );
            }
            let help = match problem {
                UrlProblem::NamespaceRequired => "Use an absolute HTTPS URL here. For a relative URL, construct a SafeUrl through an approved namespace and insert that binding into the complete attribute value.".into(),
                UrlProblem::Credentials => "Supply authentication through the service configuration; keep credentials out of the URL.".into(),
                UrlProblem::HttpsRequired => "Use HTTPS. For a local path, construct a SafeUrl through an approved namespace before inserting it.".into(),
                _ => format!("Provide {}.", problem.requirement()),
            };
            (
                format!("This {format} URL needs {}.", problem.requirement()),
                help,
            )
        }
        Evidence::Budget {
            resource,
            maximum,
            observed,
        } => {
            e.fact(
                FactValue::Budget {
                    name: resource.into(),
                    maximum: maximum.map(|n| n as u64),
                    observed: observed.map(|n| n as u64),
                },
                Some(span),
            );
            let message = match (maximum, observed) {
                (Some(m), Some(n)) => format!(
                    "This {format} operation needs {n} {resource}; the supported limit is {m}."
                ),
                (Some(m), None) => {
                    format!("This {format} operation exceeds its {resource} limit of {m}.")
                }
                _ => format!("Memory could not be reserved for this {format} operation."),
            };
            (
                message,
                "Reduce the document or the expansion that reaches this limit.".into(),
            )
        }
        Evidence::Data { expected } => {
            e.fact(
                FactValue::Requirement {
                    rule: "R059".into(),
                    detail: expected.into(),
                },
                Some(span),
            );
            (
                format!("This {format} value needs {expected}."),
                "Construct the value through the checked document operations.".into(),
            )
        }
    };
    let mut d = issue(
        if error.issue == Issue::Limit {
            "E_LIMIT"
        } else {
            "E_FORMAT"
        },
        "R059",
        headline,
        span,
    );
    d.notes.push(help);
    d.labels.extend(labels);
    d.explained(e)
}

pub(super) fn format_name(kind: &str) -> &'static str {
    match kind {
        "html" => "HTML",
        "jsx" => "JSX",
        "markdown" => "Markdown",
        _ => "JSON",
    }
}

pub(super) fn placement(
    format: &str,
    context: &str,
    requirement: &str,
    help: &str,
    span: Span,
) -> Diagnostic {
    let mut e = Explanation::new(Reason::InterpolationPlacement);
    e.fact(
        FactValue::Document {
            format: format.into(),
            context: context.into(),
        },
        Some(span),
    );
    e.fact(
        FactValue::Requirement {
            rule: "R060".into(),
            detail: requirement.into(),
        },
        Some(span),
    );
    let mut d = issue(
        "E_TYPE",
        "R060",
        format!("This {format} insertion needs {requirement}."),
        span,
    );
    d.notes.push(help.into());
    d.explained(e)
}

pub(super) fn component(
    presentation: presentation::Context<'_>,
    name: &str,
    sig: &Signature,
    span: Span,
    origin: Span,
    requirement: &str,
    code: &'static str,
) -> Diagnostic {
    let p = rendered!(Presentation::prepare_iter(
        presentation,
        span,
        sig.parameters
            .iter()
            .map(|(_, ty)| ty)
            .chain(std::iter::once(&sig.result)),
        [name, sig.origins.name.as_str()].into_iter()
    ));
    let shown_name = rendered!(p.name(name));
    let reason = if code == "E_PRIVATE" {
        Reason::ComponentVisibility
    } else {
        Reason::ComponentContract
    };
    let mut e = Explanation::new(reason);
    e.fact(
        FactValue::Name {
            spelling: rendered!(p.name(name)),
            namespace: "JSX component".into(),
        },
        Some(span),
    );
    e.fact(rendered!(sig.presented_fact(&p)), Some(origin));
    e.fact(
        FactValue::Requirement {
            rule: "R060".into(),
            detail: requirement.into(),
        },
        Some(span),
    );
    let mut d = issue(
        code,
        "R060",
        rendered!(p.text(format_args!(
            "`{shown_name}` needs {requirement} to be used as a component."
        ))),
        span,
    );
    d.notes.push(rendered!(p.text(format_args!(
        "The function currently declares: {}.",
        rendered!(sig.presented_display(&p))
    ))));
    d.notes.push("A component is a public, pure function taking `properties:` as a record and `children:` as List of Ui, and returning Ui.".into());
    d.labels.push(Label {
        span: origin,
        primary: false,
        message: "The component function is declared here.".into(),
    });
    p.finish(d.explained(e))
}

#[cfg(test)]
mod evidence_tests {
    use super::*;
    #[test]
    fn number_and_value_failures_preserve_embedded_source_and_requirements() {
        let source = rava_source::SourceStore::default()
            .add(
                "native.rava",
                b"json\"\"\"0\"\"\"",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let tokens = ast::lex(&source).unwrap();
        let ast::Kind::Deferred(literal) = &tokens[0].kind else {
            panic!("literal")
        };
        for (error, reason) in [
            (
                rava_format::number(&num_rational::BigRational::new(1.into(), 3.into()))
                    .unwrap_err(),
                Reason::DocumentNumber,
            ),
            (
                rava_format::render(&rava_format::Value::Hole("value".into(), 0..1), false)
                    .unwrap_err(),
                Reason::DocumentValue,
            ),
        ] {
            let d = json(literal, error);
            let e = d.explanation.as_ref().unwrap();
            assert_eq!(e.reason, reason);
            e.validate().unwrap();
            assert_eq!(d.labels[0].span.file(), source.file());
            assert!(!d.notes.is_empty());
        }
    }
}
