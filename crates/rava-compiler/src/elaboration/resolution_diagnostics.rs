//! Resolver evidence is built where names and signatures are still available.
use super::presentation::{Presentation, rendered};
use super::*;
use rava_source::diagnostic::{
    Explanation, FactValue, Proposal, ProposalKind, Reason, SourceEdit, ValidationResult,
    ValidationScope,
};

/// Candidate views borrow checker inventories until the bounded candidate scan.
enum CandidateName<'a> {
    Borrowed(&'a str),
    Joined(&'a str, &'a str, &'a str),
    Case(&'a str, &'a str),
    Component(&'a str),
}
enum CandidateType<'a> {
    None,
    Borrowed(&'a Ty),
    Inferred(&'a Ty),
    Signature(&'a Signature),
    Owned(Ty),
}
impl CandidateType<'_> {
    fn types(&self) -> impl Iterator<Item = &Ty> + Clone {
        let (parameters, result): (&[(String, Ty)], Option<&Ty>) = match self {
            Self::Signature(signature) => (&signature.parameters, Some(&signature.result)),
            Self::Borrowed(ty) | Self::Inferred(ty) => (&[], Some(ty)),
            Self::Owned(ty) => (&[], Some(ty)),
            Self::None => (&[], None),
        };
        parameters.iter().map(|(_, ty)| ty).chain(result)
    }
    fn display(&self, p: &Presentation<'_>) -> Result<Option<String>, Diagnostic> {
        match self {
            Self::None => Ok(None),
            Self::Signature(signature) => p
                .function_type(&signature.parameters, &signature.result, signature.effects)
                .map(Some),
            Self::Borrowed(ty) | Self::Inferred(ty) => p.ty(ty).map(Some),
            Self::Owned(ty) => p.ty(ty).map(Some),
        }
    }
}
pub(super) struct Candidate<'a> {
    name: CandidateName<'a>,
    ty: CandidateType<'a>,
    origin: Option<Span>,
}
impl<'a> Candidate<'a> {
    pub(super) fn value(name: &'a str, ty: Option<&'a Ty>, origin: Option<Span>) -> Self {
        Self {
            name: CandidateName::Borrowed(name),
            ty: ty.map_or(CandidateType::None, CandidateType::Borrowed),
            origin,
        }
    }
    pub(super) fn signature(name: &'a str, signature: &'a Signature, origin: Option<Span>) -> Self {
        Self {
            name: CandidateName::Borrowed(name),
            ty: CandidateType::Signature(signature),
            origin,
        }
    }
    pub(super) fn case(
        owner: &'a str,
        case: &'a str,
        ty: Option<&'a Ty>,
        origin: Option<Span>,
    ) -> Self {
        Self {
            name: CandidateName::Case(owner, case),
            ty: ty.map_or(CandidateType::None, CandidateType::Borrowed),
            origin,
        }
    }
    pub(super) fn component(name: &'a str, origin: Option<Span>) -> Self {
        Self {
            name: CandidateName::Component(name),
            ty: CandidateType::None,
            origin,
        }
    }
}
type CandidateInput<'a> = Candidate<'a>;
enum CandidateDisplay<'a> {
    Symbol,
    Case(&'a str),
    Component,
}
struct AdmittedCandidate<'a> {
    name: std::borrow::Cow<'a, str>,
    display: CandidateDisplay<'a>,
    ty: CandidateType<'a>,
    origin: Option<Span>,
}
impl AdmittedCandidate<'_> {
    fn display(&self, p: &Presentation<'_>, spelling: &str) -> Result<String, Diagnostic> {
        match self.display {
            CandidateDisplay::Symbol => p.name(&self.name),
            CandidateDisplay::Case(case) => p.text(format_args!("{}.{case}", p.name(&self.name)?)),
            CandidateDisplay::Component => p.text(format_args!("{spelling}")),
        }
    }
}

impl Signature {
    pub(super) fn presented_fact(
        &self,
        names: &presentation::Presentation<'_>,
    ) -> Result<FactValue, Diagnostic> {
        let mut parameters = names.vector(self.parameters.len())?;
        for (label, ty) in &self.parameters {
            parameters.push((names.text(format_args!("{label}"))?, names.ty(ty)?));
        }
        let mut effects = names.vector(self.effects.count_ones() as usize)?;
        for (i, effect) in rava_core::EFFECT_NAMES.iter().enumerate() {
            if self.effects & (1 << i) != 0 {
                effects.push(names.text(format_args!("{effect}"))?);
            }
        }
        Ok(FactValue::Signature {
            name: names.name(&self.origins.name)?,
            parameters,
            result: names.ty(&self.result)?,
            effects,
        })
    }
    pub(super) fn presented_display(
        &self,
        names: &presentation::Presentation<'_>,
    ) -> Result<String, Diagnostic> {
        names.signature(self)
    }
}

impl Checker<'_> {
    pub(super) fn unknown_type(
        &self,
        name: &str,
        span: Span,
        parameters: &BTreeMap<String, Ty>,
    ) -> Diagnostic {
        let core = name.starts_with("Core.");
        let parameters = parameters
            .iter()
            .filter(|_| !core)
            .map(|(name, ty)| CandidateInput {
                name: CandidateName::Borrowed(name),
                ty: CandidateType::Borrowed(ty),
                origin: None,
            });
        let declarations = self
            .declarations
            .iter()
            .filter(|_| !core)
            .map(|(name, declaration)| CandidateInput {
                name: CandidateName::Borrowed(name),
                ty: CandidateType::None,
                origin: Some(declaration.span()),
            });
        let aliases = self
            .aliases
            .iter()
            .filter(|_| !core)
            .map(|(name, declaration)| CandidateInput {
                name: CandidateName::Borrowed(name),
                ty: CandidateType::None,
                origin: Some(declaration.name_span),
            });
        let builtins = crate::catalog::BUILTIN_TYPE_NAMES
            .iter()
            .copied()
            .chain(rava_core::resources::SHAPES.iter().map(|shape| shape.name))
            .map(|name| CandidateInput {
                name: if core {
                    CandidateName::Joined("Core.", "", name)
                } else {
                    CandidateName::Borrowed(name)
                },
                ty: CandidateType::None,
                origin: None,
            });
        self.name_problem_inputs(
            Reason::UnknownType,
            if core { "E_SCOPE" } else { "E_TYPE" },
            name,
            span,
            parameters
                .chain(declarations)
                .chain(aliases)
                .chain(builtins),
            None,
        )
    }

    pub(super) fn constructor_problem(
        &self,
        name: &str,
        span: Span,
        ambiguous: bool,
    ) -> Diagnostic {
        let core = name.strip_prefix("Core.");
        let lookup = core.unwrap_or(name);
        let qualifier = lookup.rsplit_once('.').map(|(name, _)| name);
        let ambiguous_cases = self
            .constructors
            .get(lookup)
            .into_iter()
            .flatten()
            .filter(|(owner, _)| ambiguous && self.source_case_visible(owner, span))
            .map(|(owner, _)| CandidateInput {
                name: CandidateName::Case(owner, lookup),
                ty: CandidateType::None,
                origin: self.declarations.get(owner).map(Declaration::span),
            });
        let cases = self.constructors.iter().filter_map(|(candidate, owners)| {
            if ambiguous
                || owners.len() != 1
                || candidate.rsplit_once('.').map(|(name, _)| name) != qualifier
            {
                return None;
            }
            let owner = &owners[0].0;
            if !self.source_case_visible(owner, span)
                || (core.is_some()
                    && !rava_core::reserved_type_name(owner)
                    && builtin_arity(owner).is_none())
            {
                return None;
            }
            Some(CandidateInput {
                name: if core.is_some() {
                    CandidateName::Joined("Core.", "", candidate)
                } else {
                    CandidateName::Borrowed(candidate)
                },
                ty: CandidateType::None,
                origin: self.declarations.get(owner).map(Declaration::span),
            })
        });
        let builtins = ["present", "absent", "perfect", "imperfect"]
            .into_iter()
            .filter(|_| !ambiguous && qualifier.is_none())
            .map(|name| CandidateInput {
                name: CandidateName::Borrowed(name),
                ty: CandidateType::None,
                origin: None,
            });
        self.name_problem_inputs(
            if ambiguous {
                Reason::AmbiguousConstructor
            } else {
                Reason::UnknownConstructor
            },
            if ambiguous {
                "E_AMBIGUOUS_CONSTRUCTOR"
            } else {
                "E_SCOPE"
            },
            name,
            span,
            ambiguous_cases.chain(cases).chain(builtins),
            None,
        )
    }

    pub(super) fn no_fields(&self, ty: &Ty, span: Span) -> Diagnostic {
        let p = rendered!(self.presentation(span, &[ty], &[]));
        let mut e = Explanation::new(Reason::NoFields);
        e.fact(FactValue::ActualType(rendered!(p.ty(ty))), Some(span));
        p.finish(
            issue(
                "E_TYPE",
                "R044",
                rendered!(p.text(format_args!(
                    "{} has no record fields to select.",
                    rendered!(p.ty(ty))
                ))),
                span,
            )
            .explained(e),
        )
    }

    pub(super) fn name_problem<'a>(
        &self,
        reason: Reason,
        code: &'static str,
        name: &str,
        span: Span,
        candidates: impl IntoIterator<Item = Candidate<'a>>,
    ) -> Diagnostic {
        self.name_problem_inputs(reason, code, name, span, candidates, None)
    }
    fn name_problem_inputs<'a>(
        &self,
        reason: Reason,
        code: &'static str,
        name: &str,
        span: Span,
        candidates: impl IntoIterator<Item = CandidateInput<'a>>,
        scope: Option<&Context>,
    ) -> Diagnostic {
        let namespace = match reason {
            Reason::UnknownNoun => "noun",
            Reason::UnknownMembers => "members phrase",
            Reason::UnknownRule => "rule",
            Reason::UnknownSelector => "selector function",
            Reason::UnknownComponent => "JSX component",
            Reason::UnknownFunction => "function",
            Reason::UnknownType => "type",
            Reason::UnknownConstructor | Reason::AmbiguousConstructor => "constructor",
            _ => unreachable!("resolver namespace requires a registered name reason"),
        };
        if let Some(error) =
            self.invalid_vocabulary
                .get(&(span.file(), namespace.into(), name.into()))
        {
            return error.clone();
        }
        let rule = if matches!(reason, Reason::UnknownNoun | Reason::UnknownMembers) {
            "R034"
        } else if reason == Reason::UnknownRule {
            "R031"
        } else if reason == Reason::UnknownSelector {
            "R033"
        } else if reason == Reason::UnknownComponent {
            "R060"
        } else if name.starts_with("Core.") {
            "R065"
        } else if reason == Reason::UnknownFunction {
            "R016"
        } else {
            "R013"
        };
        let ambiguous = reason == Reason::AmbiguousConstructor;
        // Both preparations borrow the same analysis-owned byte ledger and
        // solver work counter. Candidate storage remains charged while the
        // complete comparison batch is prepared and rendered.
        let storage = rendered!(self.presentation(span, &[], &[]));
        let mut visible = rendered!(storage.vector(257));
        let mut budget_truncated = false;
        let initial_work = self.assistance_work.get();
        let mut scanned = 0;
        for candidate in candidates.into_iter().take(257) {
            scanned += 1;
            if scanned > 256 {
                break;
            }
            let (candidate_name, display) = match candidate.name {
                CandidateName::Borrowed(name) => {
                    (std::borrow::Cow::Borrowed(name), CandidateDisplay::Symbol)
                }
                CandidateName::Joined(first, separator, last) => (
                    std::borrow::Cow::Owned(rendered!(
                        storage.text(format_args!("{first}{separator}{last}"))
                    )),
                    CandidateDisplay::Symbol,
                ),
                CandidateName::Case(owner, case) => (
                    std::borrow::Cow::Borrowed(owner),
                    CandidateDisplay::Case(case),
                ),
                CandidateName::Component(name) => (
                    std::borrow::Cow::Borrowed(name),
                    CandidateDisplay::Component,
                ),
            };
            let mut candidate = AdmittedCandidate {
                name: candidate_name,
                display,
                ty: candidate.ty,
                origin: candidate.origin,
            };
            let Some(mut spelling) = rendered!(storage.source_spelling(&candidate.name)) else {
                continue;
            };
            match candidate.display {
                CandidateDisplay::Symbol => {}
                CandidateDisplay::Case(case) => {
                    spelling = rendered!(storage.text(format_args!("{spelling}.{case}")));
                }
                CandidateDisplay::Component => {
                    let (prefix, last) = spelling.rsplit_once('.').unwrap_or(("", &spelling));
                    if prefix != name.rsplit_once('.').map_or("", |(prefix, _)| prefix)
                        || !last.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        continue;
                    }
                    let mut chars = last.chars();
                    let Some(first) = chars.next().filter(char::is_ascii_lowercase) else {
                        continue;
                    };
                    spelling = rendered!(storage.text(format_args!(
                        "{}{}{}{}",
                        prefix,
                        if prefix.is_empty() { "" } else { "." },
                        first.to_ascii_uppercase(),
                        chars.as_str()
                    )));
                }
            }
            let binding_name = spelling
                .split_once('.')
                .map_or(spelling.as_str(), |(head, _)| head);
            if scope.is_some_and(|scope| {
                scope
                    .bindings
                    .get(binding_name)
                    .is_some_and(|binding| Some(binding.span) != candidate.origin)
            }) {
                continue;
            }
            let work = name
                .len()
                .min(128)
                .saturating_mul(spelling.len().min(128))
                .max(1);
            if !self.charge_assistance(work) {
                budget_truncated = true;
                break;
            }
            if let CandidateType::Inferred(ty) = candidate.ty {
                candidate.ty =
                    CandidateType::Owned(rendered!(storage.resolved_type(&self.solver, ty)));
            }
            visible.push((candidate, spelling));
        }
        let truncated = scanned > 256 || budget_truncated;
        visible.truncate(256);
        let p = rendered!(Presentation::prepare_iter(
            self.presentation_context(),
            span,
            visible.iter().flat_map(|(c, _)| c.ty.types()),
            std::iter::once(name).chain(visible.iter().map(|(c, _)| c.name.as_ref()))
        ));
        let shown_name = rendered!(p.name(name));
        let mut explanation = Explanation::new(reason);
        explanation.fact(
            FactValue::Name {
                spelling: rendered!(p.name(name)),
                namespace: namespace.into(),
            },
            Some(span),
        );
        explanation.assistance_truncated = truncated;
        explanation.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
        explanation.fact(
            FactValue::Alternatives {
                namespace: namespace.into(),
                owner: name.rsplit_once('.').map(|(n, _)| n.into()),
                names: rendered!(p.strings(visible.iter().map(|(_, spelling)| spelling.as_str()))),
            },
            Some(span),
        );
        let mut ranked = rendered!(p.vector(visible.len()));
        for (ordinal, (candidate, spelling)) in visible.into_iter().enumerate() {
            let distance = if ambiguous {
                Some(0)
            } else {
                diagnostics::spelling_distance(name, &spelling)
            };
            if let Some(distance) = distance {
                ranked.push((distance, candidate, spelling, ordinal));
            }
        }
        ranked.sort_unstable_by(|(da, _, a, oa), (db, _, b, ob)| (da, a, oa).cmp(&(db, b, ob)));
        if self.assistance_enabled {
            for (_, candidate, spelling, _) in ranked.iter().take(5) {
                let index = explanation.fact(
                    FactValue::Symbol {
                        name: rendered!(candidate.display(&p, spelling)),
                        namespace: namespace.into(),
                        value_type: rendered!(candidate.ty.display(&p)),
                    },
                    candidate.origin,
                );
                explanation.proposals.push(Proposal {
                    kind: ProposalKind::Hint,
                    preferred: !ambiguous
                        && ranked.first().is_some_and(|(distance, first, _, _)| {
                            first.name == candidate.name
                                && ranked.get(1).is_none_or(|(next, _, _, _)| next != distance)
                        }),
                    needs_ownership_check: false,
                    message: rendered!(p.text(format_args!(
                        "{} `{}`{}.",
                        if ambiguous {
                            "Qualify the constructor as"
                        } else {
                            "Did you mean"
                        },
                        spelling,
                        if let Some(ty) = rendered!(candidate.ty.display(&p)) {
                            rendered!(p.text(format_args!(" of type {ty}")))
                        } else {
                            String::new()
                        }
                    ))),
                    preview: String::new(),
                    preview_changes: Vec::new(),
                    assumption: None,
                    edits: vec![SourceEdit {
                        span,
                        replacement: rendered!(p.text(format_args!("{spelling}"))),
                    }],
                    evidence: vec![index],
                    validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
                });
            }
        }
        let mut d = issue(
            code,
            rule,
            if ambiguous {
                rendered!(p.text(format_args!(
                    "`{shown_name}` names more than one constructor. Which one belongs here?"
                )))
            } else {
                rendered!(p.text(format_args!(
                    "There is no {namespace} named `{shown_name}` here."
                )))
            },
            span,
        )
        .explained(explanation);
        if ranked.is_empty() {
            d.notes.push(rendered!(p.text(format_args!(
                "Check the {namespace} spelling and the declarations available in this module."
            ))));
        }
        p.finish(d)
    }

    pub(super) fn unknown_function(&self, name: &str, span: Span, ctx: &Context) -> Diagnostic {
        let core = name.starts_with("Core.");
        let functions = self
            .names
            .iter()
            .filter(|_| !core)
            .filter_map(|(name, index)| {
                let signature = self.checked_signature(*index).ok()?;
                Some(CandidateInput {
                    name: CandidateName::Borrowed(name),
                    ty: CandidateType::Signature(signature),
                    origin: self.callable_location(*index),
                })
            });
        let bindings = ctx
            .bindings
            .values()
            .filter(|binding| {
                !core
                    && matches!(
                        self.solver.resolved_head(&binding.ty),
                        Some(Ty::Function(..))
                    )
            })
            .map(|binding| CandidateInput {
                name: CandidateName::Borrowed(&binding.name),
                ty: CandidateType::Inferred(&binding.ty),
                origin: Some(binding.span),
            });
        let primitives = crate::catalog::PRIMITIVES
            .iter()
            .filter(|p| p.available)
            .map(|primitive| CandidateInput {
                name: if core {
                    CandidateName::Joined("Core.", "", primitive.name)
                } else {
                    CandidateName::Borrowed(primitive.name)
                },
                ty: CandidateType::None,
                origin: None,
            });
        self.name_problem_inputs(
            Reason::UnknownFunction,
            "E_SCOPE",
            name,
            span,
            functions.chain(bindings).chain(primitives),
            Some(ctx),
        )
    }

    pub(super) fn argument_problem(
        &self,
        reason: Reason,
        name: &str,
        span: Span,
        args: &[ast::Argument],
        sig: &Signature,
    ) -> Diagnostic {
        let p = rendered!(Presentation::prepare_iter(
            self.presentation_context(),
            span,
            sig.parameters
                .iter()
                .map(|(_, ty)| ty)
                .chain(std::iter::once(&sig.result)),
            std::iter::once(sig.origins.name.as_str())
        ));
        let accepted = rendered!(p.strings(sig.parameters.iter().map(|(n, _)| n.as_str())));
        let supplied = rendered!(p.strings(args.iter().map(|a| a.label.as_str())));
        let mut missing = rendered!(p.vector(accepted.len()));
        for n in &accepted {
            if !supplied.contains(n) && !sig.origins.defaults.contains_key(n) {
                missing.push(rendered!(p.text(format_args!("{n}"))));
            }
        }
        let mut missing_labels = rendered!(p.vector(missing.len()));
        for n in &missing {
            missing_labels.push(rendered!(p.text(format_args!("`{n}:`"))));
        }
        let headline = match reason {
            Reason::UnknownArgument => {
                rendered!(p.text(format_args!("`{name}:` is not an argument of this call.")))
            }
            Reason::DuplicateArgument => {
                rendered!(p.text(format_args!("`{name}:` was supplied more than once.")))
            }
            Reason::MissingArguments => rendered!(p.text(format_args!(
                "This call still needs {}.",
                rendered!(p.join(missing_labels.iter().map(String::as_str), " and ", ""))
            ))),
            _ => unreachable!(),
        };
        let mut e = Explanation::new(reason);
        e.fact(
            FactValue::Name {
                spelling: name.into(),
                namespace: "argument label".into(),
            },
            Some(span),
        );
        e.fact(FactValue::Labels { accepted, supplied }, Some(span));
        e.fact(rendered!(sig.presented_fact(&p)), sig.origins.result);
        if reason == Reason::UnknownArgument && self.assistance_enabled {
            let initial_work = self.assistance_work.get();
            e.assistance_truncated |= sig.parameters.len() > 256;
            for (label, ty) in sig.parameters.iter().take(256) {
                let work = name
                    .len()
                    .min(128)
                    .saturating_mul(label.len().min(128))
                    .max(1);
                if !self.charge_assistance(work) {
                    e.assistance_truncated = true;
                    break;
                }
                if args.iter().any(|a| a.label == *label)
                    || diagnostics::spelling_distance(name, label).is_none()
                {
                    continue;
                }
                let evidence = e.fact(
                    FactValue::ExpectedType {
                        value: rendered!(p.ty(ty)),
                        requirement: rendered!(p.text(format_args!("the `{label}:` argument"))),
                    },
                    sig.origins.parameters.get(label).copied(),
                );
                e.proposals.push(Proposal {
                    kind: ProposalKind::Hint,
                    preferred: false,
                    needs_ownership_check: false,
                    message: rendered!(p.text(format_args!(
                        "Did you mean `{label}:`? It takes {}.",
                        rendered!(p.ty(ty))
                    ))),
                    preview: String::new(),
                    preview_changes: Vec::new(),
                    assumption: None,
                    edits: vec![SourceEdit {
                        span,
                        replacement: label.clone(),
                    }],
                    evidence: vec![evidence],
                    validation: None,
                });
            }
            e.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
            e.proposals.truncate(5);
        } else if reason == Reason::MissingArguments {
            let mut forms = rendered!(p.vector(missing.len()));
            for n in &missing {
                if let Some((n, t)) = sig.parameters.iter().find(|(l, _)| l == n) {
                    forms.push(rendered!(
                        p.text(format_args!("{n}: ⟨{}⟩", rendered!(p.ty(t))))
                    ));
                }
            }
            e.proposals.push(Proposal {
                kind: ProposalKind::Template,
                preferred: false,
                needs_ownership_check: false,
                message: "Supply the remaining labelled arguments:".into(),
                preview: rendered!(p.join(forms.iter().map(String::as_str), ", ", "")),
                preview_changes: Vec::new(),
                assumption: None,
                edits: Vec::new(),
                evidence: Vec::new(),
                validation: None,
            });
        }
        let mut d = issue("E_LABEL", "R016", headline, span).explained(e);
        d.notes.push(rendered!(p.text(format_args!(
            "The call accepts: {}.",
            rendered!(sig.presented_display(&p))
        ))));
        if reason == Reason::DuplicateArgument {
            if let Some(first) = args.iter().find(|a| a.label == name && a.span != span) {
                d.labels.push(rava_source::Label {
                    span: first.span,
                    primary: false,
                    message: rendered!(p.text(format_args!("`{name}:` was first supplied here."))),
                });
            }
        } else if let Some(origin) = sig.origins.result {
            d.labels.push(rava_source::Label {
                span: origin,
                primary: false,
                message: "The function's declared result.".into(),
            });
        }
        p.finish(d)
    }

    pub(super) fn field_problem(
        &self,
        reason: Reason,
        owner: &Ty,
        name: &str,
        span: Span,
        fields: &[(String, Ty, Span)],
        supplied: &[String],
    ) -> Diagnostic {
        let p = rendered!(Presentation::prepare_iter(
            self.presentation_context(),
            span,
            std::iter::once(owner).chain(fields.iter().map(|(_, ty, _)| ty)),
            std::iter::empty()
        ));
        let mut members = rendered!(p.vector(fields.len()));
        let mut field_help = rendered!(p.vector(fields.len()));
        for (n, t, _) in fields {
            members.push((rendered!(p.text(format_args!("{n}"))), rendered!(p.ty(t))));
            field_help.push(rendered!(
                p.text(format_args!("`{n}` of {}", rendered!(p.ty(t))))
            ));
        }
        let mut e = Explanation::new(reason);
        e.facts = rendered!(p.vector(3 + fields.len().min(5)));
        e.fact(
            FactValue::Name {
                spelling: rendered!(p.text(format_args!("{name}"))),
                namespace: "field".into(),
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
        e.fact(
            FactValue::Labels {
                accepted: rendered!(p.strings(fields.iter().map(|(n, _, _)| n.as_str()))),
                supplied: rendered!(p.strings(supplied.iter().map(String::as_str))),
            },
            Some(span),
        );
        let headline = match reason {
            Reason::UnknownField => {
                rendered!(p.text(format_args!(
                    "{} has no field named `{name}`.",
                    rendered!(p.ty(owner))
                )))
            }
            Reason::DuplicateField => rendered!(p.text(format_args!(
                "`{name}` is supplied more than once in this {}.",
                rendered!(p.ty(owner))
            ))),
            Reason::MissingFields => {
                rendered!(p.text(format_args!(
                    "This {} still needs its `{name}` field.",
                    rendered!(p.ty(owner))
                )))
            }
            _ => unreachable!(),
        };
        if reason == Reason::UnknownField && self.assistance_enabled {
            let initial_work = self.assistance_work.get();
            let mut truncated = fields.len() > 256;
            let mut ranked = rendered!(p.vector(fields.len().min(256)));
            for (ordinal, (n, ty, origin)) in fields.iter().take(256).enumerate() {
                let allowed = self
                    .charge_assistance(name.len().min(128).saturating_mul(n.len().min(128)).max(1));
                if !allowed {
                    truncated = true;
                    break;
                }
                if let Some(distance) = diagnostics::spelling_distance(name, n) {
                    ranked.push((distance, n, ordinal, ty, origin));
                }
            }
            e.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
            e.assistance_truncated |= truncated;
            ranked.sort_unstable_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
            e.proposals = rendered!(p.vector(ranked.len().min(5)));
            for (_, n, _, t, origin) in ranked.into_iter().take(5) {
                let evidence = e.fact(
                    FactValue::Symbol {
                        name: rendered!(p.text(format_args!("{n}"))),
                        namespace: "field".into(),
                        value_type: Some(rendered!(p.ty(t))),
                    },
                    Some(*origin),
                );
                let mut edits = rendered!(p.vector(1));
                edits.push(SourceEdit {
                    span,
                    replacement: rendered!(p.text(format_args!("{n}"))),
                });
                let mut evidence_rows = rendered!(p.vector(1));
                evidence_rows.push(evidence);
                e.proposals.push(Proposal {
                    kind: ProposalKind::Hint,
                    preferred: false,
                    needs_ownership_check: true,
                    message: rendered!(p.text(format_args!(
                        "Did you mean `{n}`? It is {} on {}.",
                        rendered!(p.ty(t)),
                        rendered!(p.ty(owner))
                    ))),
                    preview: String::new(),
                    preview_changes: Vec::new(),
                    assumption: None,
                    edits,
                    evidence: evidence_rows,
                    validation: Some((ValidationScope::Constraint, ValidationResult::Incomplete)),
                });
            }
        }
        let mut d = issue("E_TYPE", "R044", headline, span).explained(e);
        d.notes.push(rendered!(p.text(format_args!(
            "Fields on {}: {}.",
            rendered!(p.ty(owner)),
            rendered!(p.join(field_help.iter().map(String::as_str), ", ", ""))
        ))));
        p.finish(d)
    }

    pub(super) fn type_arity(
        &self,
        name: &str,
        expected: usize,
        actual: usize,
        span: Span,
    ) -> Diagnostic {
        let p = rendered!(self.presentation(span, &[], &[name]));
        let shown_name = rendered!(p.name(name));
        let mut e = Explanation::new(Reason::TypeArity);
        e.fact(
            FactValue::Name {
                spelling: rendered!(p.name(name)),
                namespace: "type".into(),
            },
            Some(span),
        );
        e.fact(
            FactValue::Arity {
                role: "type arguments".into(),
                expected,
                actual,
            },
            Some(span),
        );
        p.finish(
            issue(
                "E_TYPE",
                "R014",
                rendered!(p.text(format_args!(
                    "`{shown_name}` needs {expected} type arguments; {actual} were supplied."
                ))),
                span,
            )
            .explained(e),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_scan_stops_before_materializing_the_overflow_candidate() {
        let source = rava_source::SourceStore::default()
            .add("candidates.rava", b"", Default::default())
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let checker = Checker::with_options(&module, true, None).unwrap();
        let at = source.span(0..0).unwrap();
        let visited = std::cell::Cell::new(0);
        // Resolving this sentinel would access an absent solver variable. It
        // exists only to establish truncation after the admitted 256 rows.
        let overflow = Ty::Var(usize::MAX);
        let candidates = (0..10_000).map(|index| {
            visited.set(visited.get() + 1);
            CandidateInput {
                name: CandidateName::Borrowed("amount"),
                ty: if index == 256 {
                    CandidateType::Inferred(&overflow)
                } else {
                    CandidateType::None
                },
                origin: None,
            }
        });
        let diagnostic = checker.name_problem_inputs(
            Reason::UnknownType,
            "E_TYPE",
            "amoun",
            at,
            candidates,
            None,
        );
        assert_eq!(visited.get(), 257);
        let explanation = diagnostic.explanation.unwrap();
        assert!(explanation.assistance_truncated);
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value, FactValue::Alternatives { names, .. } if names.len() == 256
        )));
    }

    #[test]
    fn inferred_function_candidate_retains_its_resolved_signature() {
        let source = rava_source::SourceStore::default()
            .add("inferred-candidate.rava", b"", Default::default())
            .unwrap();
        let module = ast::parse(&source).unwrap();
        let mut checker = Checker::with_options(&module, true, None).unwrap();
        let at = source.span(0..0).unwrap();
        let variable = checker.solver.fresh(at).unwrap();
        let parameter = checker.solver.fresh(at).unwrap();
        let function = Ty::Function(
            vec![("from".into(), parameter.clone())],
            Box::new(Ty::String),
            0,
        );
        checker.solver.unify(&variable, &function, at).unwrap();
        checker.solver.unify(&parameter, &Ty::Int, at).unwrap();
        assert!(matches!(
            checker.solver.resolved_head(&variable),
            Some(Ty::Function(..))
        ));
        let expected = checker
            .solver
            .resolve_checked(&variable, at)
            .unwrap()
            .display();
        let diagnostic = checker.name_problem_inputs(
            Reason::UnknownFunction,
            "E_SCOPE",
            "transfor",
            at,
            [CandidateInput {
                name: CandidateName::Borrowed("transform"),
                ty: CandidateType::Inferred(&variable),
                origin: None,
            }],
            None,
        );
        let explanation = diagnostic.explanation.unwrap();
        assert!(explanation.facts.iter().any(|fact| matches!(
            &fact.value, FactValue::Symbol { name, value_type: Some(ty), .. }
                if name == "transform" && ty == &expected
        )));
    }
}
