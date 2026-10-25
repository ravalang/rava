//! Diagnostic reasoning uses the checker's current scope and isolated constraints.
use super::*;
use presentation::rendered;
use rava_source::diagnostic::{
    Explanation, FactValue, Knowledge, Proposal, ProposalKind, Reason, SourceEdit,
    ValidationResult, ValidationScope,
};

#[derive(Clone, Debug)]
pub(super) enum ExpectationReason {
    Return(String),
    Argument {
        function: String,
        label: String,
    },
    Default {
        function: String,
        label: String,
    },
    Operand(String),
    Annotation(String),
    Branch(String),
    Field {
        owner: String,
        field: String,
    },
    Condition(String),
    Control(String),
    CollectionElement,
    Propagation,
    RuleSubject {
        name: String,
        subject: Ty,
    },
    RulePredicate {
        name: String,
        subject: Ty,
    },
    QuantifierPredicate {
        carrier: Ty,
        element: Ty,
    },
    QuantifierCount(String),
    QueryStage {
        operation: String,
        input: Ty,
        row: (String, Ty),
    },
}
#[derive(Clone, Debug)]
pub(super) struct Expectation {
    pub ty: Ty,
    pub reason: ExpectationReason,
    pub origin: Option<Span>,
}
impl Expectation {
    pub fn returns(ty: Ty, name: &str, origin: Span) -> Self {
        Self {
            ty,
            reason: ExpectationReason::Return(name.into()),
            origin: Some(origin),
        }
    }
    pub(super) fn description(
        &self,
        p: &presentation::Presentation<'_>,
    ) -> Result<String, Diagnostic> {
        let ty = p.ty(&self.ty)?;
        match &self.reason {
            ExpectationReason::Return(name) => {
                p.text(format_args!("`{}` promises to return {ty}.", p.name(name)?))
            }
            ExpectationReason::Argument { function, label } => {
                if function.is_empty() {
                    p.text(format_args!("The `{label}:` argument needs {ty}."))
                } else {
                    p.text(format_args!(
                        "The `{label}:` argument of `{}` needs {ty}.",
                        p.name(function)?
                    ))
                }
            }
            ExpectationReason::Default { function, label } => p.text(format_args!(
                "The default for `{label}:` in `{}` needs {ty}.",
                p.name(function)?
            )),
            ExpectationReason::Annotation(name) => {
                p.text(format_args!("`{name}` is annotated as {ty}."))
            }
            ExpectationReason::Branch(name) => p.text(format_args!(
                "The branches producing {name} need compatible results of type {ty}."
            )),
            ExpectationReason::Field { owner, field } => p.text(format_args!(
                "The `{field}` field of {} needs {ty}.",
                p.name(owner)?
            )),
            ExpectationReason::Condition(context) => {
                p.text(format_args!("{context} must answer Bool."))
            }
            ExpectationReason::Control(operation) => p.text(format_args!(
                "`{operation}` needs {ty} for its enclosing destination."
            )),
            ExpectationReason::CollectionElement => p.text(format_args!(
                "All elements of this List need the same type, {ty}."
            )),
            ExpectationReason::Propagation => p.text(format_args!(
                "Propagation must fit this function's {ty} result."
            )),
            ExpectationReason::RuleSubject { name, subject } => p.text(format_args!(
                "Rule `{}` checks {} values.",
                p.name(name)?,
                p.ty(subject)?
            )),
            ExpectationReason::RulePredicate { name, subject } => p.text(format_args!(
                "Rule `{}` must answer Bool for its {} subject.",
                p.name(name)?,
                p.ty(subject)?
            )),
            ExpectationReason::QuantifierPredicate { element, .. } => p.text(format_args!(
                "The predicate must answer Bool for each {} member.",
                p.ty(element)?
            )),
            ExpectationReason::QuantifierCount(operation) => p.text(format_args!(
                "`{operation}` needs a non-negative count of type Nat."
            )),
            ExpectationReason::QueryStage {
                operation,
                input,
                row,
            } => p.text(format_args!(
                "`{operation}` reads {} with `{}` of {} and needs {ty} here.",
                p.ty(input)?,
                row.0,
                p.ty(&row.1)?
            )),
            ExpectationReason::Operand(op) => p.text(format_args!(
                "`{op}` needs compatible operands; the other value has type {ty}."
            )),
        }
    }
}

impl ExpectationReason {
    pub(super) fn presented_fact(
        &self,
        context: presentation::Context<'_>,
        span: Span,
    ) -> Result<Option<FactValue>, Diagnostic> {
        let p =
            presentation::Presentation::prepare_iter(context, span, self.types(), self.names())?;
        self.context_fact(&p)
    }
    pub(super) fn presented_name(
        &self,
        context: presentation::Context<'_>,
        span: Span,
    ) -> Result<String, Diagnostic> {
        let p =
            presentation::Presentation::prepare_iter(context, span, self.types(), self.names())?;
        self.context_name(&p)
    }

    pub(super) fn types(&self) -> impl Iterator<Item = &Ty> + Clone {
        match self {
            Self::RuleSubject { subject, .. } | Self::RulePredicate { subject, .. } => {
                [Some(subject), None]
            }
            Self::QuantifierPredicate { carrier, element } => [Some(carrier), Some(element)],
            Self::QueryStage { input, row, .. } => [Some(input), Some(&row.1)],
            _ => [None, None],
        }
        .into_iter()
        .flatten()
    }
    pub(super) fn names(&self) -> impl Iterator<Item = &str> + Clone {
        match self {
            Self::RuleSubject { name, .. }
            | Self::RulePredicate { name, .. }
            | Self::Return(name) => Some(name.as_str()),
            Self::Argument { function, .. } | Self::Default { function, .. } => {
                Some(function.as_str())
            }
            Self::Field { owner, .. } => Some(owner.as_str()),
            _ => None,
        }
        .into_iter()
    }
    pub(super) fn context_fact(
        &self,
        p: &presentation::Presentation<'_>,
    ) -> Result<Option<FactValue>, Diagnostic> {
        Ok(Some(match self {
            Self::RuleSubject { name, subject } | Self::RulePredicate { name, subject } => {
                FactValue::Rule {
                    name: p.name(name)?,
                    subject: p.ty(subject)?,
                }
            }
            Self::QuantifierPredicate { carrier, element } => FactValue::Population {
                carrier: p.ty(carrier)?,
                element: p.ty(element)?,
                counting: if matches!(carrier, Ty::Named(name, _) if name == "Set") {
                    "distinct values"
                } else {
                    "occurrences"
                }
                .into(),
            },
            Self::QuantifierCount(operation) => {
                FactValue::Operation(p.text(format_args!("{operation}"))?)
            }
            Self::QueryStage {
                operation,
                input,
                row,
            } => FactValue::QueryStage {
                operation: p.text(format_args!("{operation}"))?,
                input: p.ty(input)?,
                output: None,
                row: Some((p.text(format_args!("{}", row.0))?, p.ty(&row.1)?)),
            },
            _ => return Ok(None),
        }))
    }
    pub(super) fn context_name(
        &self,
        p: &presentation::Presentation<'_>,
    ) -> Result<String, Diagnostic> {
        match self {
            Self::RuleSubject { name, .. } | Self::RulePredicate { name, .. } => {
                p.text(format_args!("rule `{}`", p.name(name)?))
            }
            Self::QuantifierPredicate { .. } => p.text(format_args!("this quantified predicate")),
            Self::QuantifierCount(operation) => p.text(format_args!("`{operation}`")),
            Self::QueryStage { operation, .. } => {
                p.text(format_args!("the `{operation}` callback"))
            }
            _ => p.text(format_args!("this pure expression")),
        }
    }
}

pub(super) fn type_span(ty: &ast::Type) -> Option<Span> {
    match ty {
        ast::Type::Named(n) => Some(n.span),
        ast::Type::Applied(n) => Some(n.span),
        ast::Type::Function(f) => Some(f.span),
        _ => None,
    }
}
/// The operator as the source wrote it, when that spelling is one of the operator's own;
/// otherwise its canonical word (generated code, or a row that kept no spelling).
pub(super) fn written_operator(op: ast::Binary, written: Option<&str>) -> String {
    let spellings: &[&str] = match op {
        ast::Binary::Add => &["+", "plus"],
        ast::Binary::Subtract => &["-", "minus"],
        ast::Binary::Multiply => &["*", "times"],
        ast::Binary::Divide => &["/", "divided by"],
        ast::Binary::And => &["and"],
        ast::Binary::Or => &["or"],
        ast::Binary::Equal => &["==", "is", "is equal to"],
        ast::Binary::Unequal => &["!=", "is not", "is not equal to"],
        ast::Binary::Less => &["<", "is less than"],
        ast::Binary::LessEqual => &["<=", "is at most"],
        ast::Binary::Greater => &[">", "is greater than"],
        ast::Binary::GreaterEqual => &[">=", "is at least"],
    };
    match written {
        Some(text) if spellings.contains(&text) => text.to_owned(),
        _ => operator(op).to_owned(),
    }
}
pub(super) fn operator(op: ast::Binary) -> &'static str {
    match op {
        ast::Binary::Add => "plus",
        ast::Binary::Subtract => "minus",
        ast::Binary::Multiply => "times",
        ast::Binary::Divide => "divided by",
        ast::Binary::And => "and",
        ast::Binary::Or => "or",
        ast::Binary::Equal => "is",
        ast::Binary::Unequal => "is not",
        ast::Binary::Less => "<",
        ast::Binary::LessEqual => "<=",
        ast::Binary::Greater => ">",
        ast::Binary::GreaterEqual => ">=",
    }
}
pub(super) fn type_mismatch(
    context: presentation::Context<'_>,
    expected: &Ty,
    actual: &Ty,
    span: Span,
    origins: &[Expectation],
    path: &[String],
) -> Diagnostic {
    use presentation::rendered;
    let p = rendered!(presentation::Presentation::prepare_iter(
        context,
        span,
        [expected, actual].into_iter().chain(
            origins
                .iter()
                .flat_map(|origin| std::iter::once(&origin.ty).chain(origin.reason.types()))
        ),
        origins.iter().flat_map(|origin| origin.reason.names())
    ));
    let reason = match origins.last().map(|e| &e.reason) {
        Some(ExpectationReason::RuleSubject { .. }) => Reason::RuleSubject,
        Some(ExpectationReason::RulePredicate { .. }) => Reason::RulePredicate,
        Some(ExpectationReason::QuantifierPredicate { .. }) => Reason::QuantifierPredicate,
        Some(ExpectationReason::QuantifierCount(_)) => Reason::QuantifierCount,
        Some(ExpectationReason::QueryStage { .. }) => Reason::QueryType,
        _ => Reason::TypeMismatch,
    };
    let mut explanation = Explanation::new(reason);
    if let Some(origin) = origins.last()
        && let Some(fact) = rendered!(origin.reason.context_fact(&p))
    {
        explanation.fact(fact, origin.origin);
    }
    let expectation = explanation.fact(
        FactValue::ExpectedType {
            value: rendered!(p.ty(expected)),
            requirement: rendered!(
                origins
                    .last()
                    .map(|origin| origin.description(&p))
                    .transpose()
            )
            .unwrap_or("this expression".into()),
        },
        origins.last().and_then(|e| e.origin),
    );
    let observed = explanation.fact(FactValue::ActualType(rendered!(p.ty(actual))), Some(span));
    explanation.causes.push((observed, expectation));
    let wanted = rendered!(p.ty(expected));
    let found = rendered!(p.ty(actual));
    // A bare reason or value where an Outcome is expected: say which constructor is missing.
    let wrap = match expected {
        Ty::Named(name, args) if name == "Outcome" && args.len() == 2 => {
            if *actual == args[1] {
                Some(("imperfect", "a failure", "reason"))
            } else if *actual == args[0] {
                Some(("perfect", "a result", "value"))
            } else {
                None
            }
        }
        _ => None,
    };
    let headline = if path.is_empty() {
        match origins.last().map(|e| &e.reason) {
            Some(ExpectationReason::Return(name)) if wrap.is_some() => {
                let name = rendered!(p.name(name));
                let (word, what, part) = wrap.expect("checked above");
                rendered!(p.text(format_args!(
                    "`{name}` returns {wanted}, so {what} is written `{word} with` and then the {part}. This expression is the {part} alone."
                )))
            }
            Some(ExpectationReason::Return(name)) => {
                let name = rendered!(p.name(name));
                rendered!(p.text(format_args!("`{name}` returns {wanted}. This expression is {found}.")))
            }
            Some(ExpectationReason::Argument { label, .. }) => {
                rendered!(p.text(format_args!("`{label}:` needs {wanted}. This argument is {found}.")))
            }
            Some(ExpectationReason::Default { function, label }) => {
                rendered!(p.text(format_args!("The default for `{label}:` in `{}` needs {wanted}. This value is {found}.", rendered!(p.name(function)))))
            }
            Some(ExpectationReason::Operand(operation)) => {
                rendered!(p.text(format_args!("`{operation}` cannot combine {wanted} with {found}.")))
            }
            Some(ExpectationReason::Annotation(name)) => {
                rendered!(p.text(format_args!("`{name}` is declared as {wanted}, but its value is {found}.")))
            }
            Some(ExpectationReason::Field { owner, field }) => {
                let owner = rendered!(p.name(owner));
                rendered!(p.text(format_args!("`{owner}.{field}` needs {wanted}, but this value is {found}.")))
            }
            Some(ExpectationReason::Condition(context)) => {
                rendered!(p.text(format_args!("{context} needs Bool, but this expression is {found}.")))
            }
            // A `when` standing alone as a statement whose arms produce values: usually a
            // missing `return` or `let … be`.
            Some(ExpectationReason::Branch(_)) if *expected == Ty::Unit => rendered!(p.text(format_args!(
                "This `when` stands alone as a statement, so its arms produce nothing, but this arm produces {found}. Did you mean `return when …` or `let … be when …`?"
            ))),
            Some(ExpectationReason::Branch(name)) => rendered!(p.text(format_args!(
                "The branches producing {name} disagree: this is {found}, while another path needs {wanted}."
            ))),
            Some(ExpectationReason::Control(operation)) => {
                rendered!(p.text(format_args!("`{operation}` needs {wanted}, but this value is {found}.")))
            }
            Some(ExpectationReason::CollectionElement) => {
                rendered!(p.text(format_args!("This List needs {wanted} elements, but this element is {found}.")))
            }
            Some(ExpectationReason::Propagation) => {
                rendered!(p.text(format_args!("This propagated reason is {found}, but the function can forward {wanted}.")))
            }
            Some(ExpectationReason::RuleSubject { name, subject }) => rendered!(p.text(format_args!(
                "Rule `{}` checks {}, but this value is {found}.",
                rendered!(p.name(name)),
                rendered!(p.ty(subject))
            ))),
            Some(ExpectationReason::RulePredicate { name, .. }) => {
                let name = rendered!(p.name(name));
                rendered!(p.text(format_args!("Rule `{name}` must answer Bool; its predicate produces {found}.")))
            }
            Some(ExpectationReason::QuantifierPredicate { element, .. }) => rendered!(p.text(format_args!(
                "The predicate must answer Bool for each {}; it produces {found}.",
                rendered!(p.ty(element))
            ))),
            Some(ExpectationReason::QuantifierCount(operation)) => {
                rendered!(p.text(format_args!("`{operation}` needs a Nat count; this is {found}.")))
            }
            Some(ExpectationReason::QueryStage { operation, .. }) => {
                rendered!(p.text(format_args!("`{operation}` needs {wanted} here, but this expression produces {found}.")))
            }
            None => rendered!(p.text(format_args!("This is {found}, but {wanted} is needed here."))),
        }
    } else {
        rendered!(p.text(format_args!(
            "These types disagree: {wanted} is needed where {found} was supplied."
        )))
    };
    let mut diagnostic = issue("E_TYPE", "R015", headline, span);
    if path.is_empty()
        && matches!(origins.last().map(|e| &e.reason), Some(ExpectationReason::Operand(op)) if op == "+" || op == "plus")
    {
        let text_type = |ty: &Ty| {
            matches!(ty, Ty::String)
                || matches!(ty, Ty::Named(name, _) if ["Text", "Markdown", "Html", "Ui"].contains(&name.as_str()))
        };
        if text_type(expected) || text_type(actual) {
            diagnostic.notes.push("Join two values of the same text type. To include a number or Bool in a String, use interpolation such as `\"Total: ${amount}\"`; structured documents use their own literals and rendering functions.".into());
        }
    }
    if !path.is_empty() {
        explanation.fact(
            FactValue::TypePath(rendered!(p.strings(path.iter().map(String::as_str)))),
            Some(span),
        );
        diagnostic.notes.push(rendered!(p.text(format_args!(
            "The difference is in {}.",
            rendered!(p.join(path.iter().map(String::as_str), " → ", ""))
        ))));
    }
    for origin in origins.iter().rev().take(4) {
        let message = rendered!(origin.description(&p));
        let cause = explanation.fact(
            FactValue::Requirement {
                rule: "R015".into(),
                detail: message.clone(),
            },
            origin.origin,
        );
        explanation.causes.push((expectation, cause));
        if let Some(at) = origin.origin.filter(|at| *at != span) {
            if !diagnostic.labels.iter().any(|l| l.span == at) {
                diagnostic.labels.push(rava_source::Label {
                    span: at,
                    message,
                    primary: false,
                });
            }
        } else {
            diagnostic.notes.push(message);
        }
    }
    if let Some((word, _, part)) = wrap {
        explanation.proposals.push(Proposal {
            kind: ProposalKind::Template,
            preferred: true,
            needs_ownership_check: false,
            message: format!("Put `{word} with` before the {part}:"),
            preview: format!("{word} with ⟨{part}⟩"),
            preview_changes: vec![],
            assumption: None,
            edits: vec![],
            evidence: vec![expectation, observed],
            validation: None,
        });
    }
    if *expected == Ty::Bool && matches!(actual, Ty::Named(name, _) if name == "Outcome") {
        diagnostic.notes.push("This predicate needs a decision for both the perfect value and the imperfect reason. Handle the Outcome locally and produce Bool on each path.".into());
        explanation.proposals.push(Proposal { kind: ProposalKind::Template, preferred: false, needs_ownership_check: false, message: "Choose the decision for each possibility:".into(), preview: "when ⟨Outcome⟩\n  is perfect with value then\n    yield ⟨Bool⟩\n  is imperfect with reason then\n    yield ⟨Bool⟩".into(), preview_changes: vec![], assumption: None, edits: vec![], evidence: vec![expectation, observed], validation: None });
    }
    p.finish(diagnostic.explained(explanation))
}

#[derive(Clone)]
pub(super) struct Hole {
    pub syntax: ast::MissingExpr,
    pub ty: Ty,
    pub context: Context,
    pub other_operand: Option<usize>,
}

pub(super) struct Coverage {
    pub ty: Ty,
    pub alternatives: Option<Vec<(String, String, Option<Ty>)>>,
    pub covered: BTreeSet<String>,
    /// A value no arm matches, when nested patterns cover part of its case
    /// (Design 117).
    pub witness: Option<Witness>,
}
/// A value built from constructors, for naming what a `when` misses.
#[derive(Clone, Debug)]
pub(super) enum Witness {
    Any,
    Ctor {
        key: String,
        name: String,
        arguments: Vec<Witness>,
    },
}
impl Witness {
    fn names<'a>(&'a self, out: &mut Vec<&'a str>) {
        if let Self::Ctor {
            key,
            name,
            arguments,
        } = self
        {
            if key != "pair" {
                out.push(name);
            }
            for argument in arguments {
                argument.names(out);
            }
        }
    }
    /// The witness as a reader sees it, or as source after `is`.
    fn text(&self, p: &presentation::Presentation<'_>, source: bool) -> Result<String, Diagnostic> {
        Ok(match self {
            Self::Any => "_".into(),
            Self::Ctor { key, arguments, .. } if key == "pair" && arguments.len() == 2 => format!(
                "({}, {})",
                arguments[0].text(p, source)?,
                arguments[1].text(p, source)?
            ),
            Self::Ctor {
                name, arguments, ..
            } => {
                let base = if source {
                    p.source_spelling(name)?
                        .unwrap_or_else(|| "⟨constructor⟩".into())
                } else {
                    p.name(name)?
                };
                match arguments.first() {
                    None => base,
                    Some(Self::Any) if !source => base,
                    Some(argument) => format!("{base} with {}", argument.text(p, source)?),
                }
            }
        })
    }
}
impl Coverage {
    pub fn complete(&self) -> bool {
        self.alternatives
            .as_ref()
            .is_some_and(|cases| cases.iter().all(|(key, _, _)| self.covered.contains(key)))
    }
}

// Restricted Damerau-Levenshtein: insertion, deletion, replacement and adjacent
// transposition. Identifier length and matrix size are bounded before allocating.
pub(crate) fn spelling_distance(left: &str, right: &str) -> Option<usize> {
    let a: Vec<_> = left.chars().take(129).collect();
    let b: Vec<_> = right.chars().take(129).collect();
    if a.len() > 128 || b.len() > 128 {
        return None;
    }
    let limit = if a.len() <= 3 { 1 } else { 2 };
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut before = previous.clone();
    for (i, ac) in a.iter().enumerate() {
        let mut row = vec![i + 1; b.len() + 1];
        for (j, bc) in b.iter().enumerate() {
            row[j + 1] = (row[j] + 1)
                .min(previous[j + 1] + 1)
                .min(previous[j] + usize::from(ac != bc));
            if i > 0 && j > 0 && *ac == b[j - 1] && a[i - 1] == *bc {
                row[j + 1] = row[j + 1].min(before[j - 1] + 1);
            }
        }
        before = previous;
        previous = row;
    }
    (previous[b.len()] <= limit).then_some(previous[b.len()])
}

mod spelling_work;
pub(crate) const fn spelling_distance_work_metadata_bytes() -> usize {
    spelling_work::metadata_bytes()
}
pub(crate) fn spelling_distance_with_work(
    left: &str,
    right: &str,
    charge: &mut impl FnMut(usize) -> Result<(), Diagnostic>,
) -> Result<Option<usize>, Diagnostic> {
    spelling_work::distance(left, right, charge)
}

struct Candidate {
    source_spelling: String,
    binding: Binding,
    ty: Ty,
    exact: bool,
    distance: usize,
    depth: usize,
    projection: Option<(String, Span)>,
    repeats_operand: bool,
}
impl Candidate {
    fn expression(&self) -> String {
        self.projection.as_ref().map_or_else(
            || self.source_spelling.clone(),
            |(field, _)| format!("{}.{field}", self.source_spelling),
        )
    }
    fn rank(&self) -> (bool, usize, std::cmp::Reverse<usize>, bool, bool) {
        (
            !self.exact,
            self.distance,
            std::cmp::Reverse(self.depth),
            self.repeats_operand,
            self.binding.parameter.is_none(),
        )
    }
}

impl Checker<'_> {
    pub(super) fn no_subject(
        &self,
        span: Span,
        ctx: &Context,
        expected: Option<&Ty>,
    ) -> Diagnostic {
        let mut e = Explanation::new(Reason::NoSubject);
        e.fact(
            FactValue::Name {
                spelling: "it".into(),
                namespace: "subject".into(),
            },
            Some(span),
        );
        e.fact(FactValue::Requirement { rule: "R018".into(), detail: "An implicit subject must be introduced by this scope's parameter or narrative stage.".into() }, Some(span));
        let initial_work = self.assistance_work.get();
        let (candidates, truncated) = self.binding_candidates(ctx, expected, None, None, span);
        e.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
        e.assistance_truncated = truncated;
        rendered!(self.add_candidates(&mut e, &candidates, span, false));
        let mut d = issue(
            "E_SUBJECT",
            "R018",
            "`it` has no subject in this scope. Which value do you mean?",
            span,
        )
        .explained(e);
        d.notes.push("Name the value directly, or introduce a subject in the enclosing function or narrative stage.".into());
        d
    }

    fn line_anchor(&self, at: Span) -> Span {
        self.module
            .tokens
            .iter()
            .filter(|t| {
                t.span.file() == at.file()
                    && t.span.revision() == at.revision()
                    && t.kind == ast::Kind::Newline
                    && t.span.range().end <= at.range().start
            })
            .max_by_key(|t| t.span.range().end)
            .map(|t| t.span.end_anchor())
            .unwrap_or(at.start_anchor())
    }

    pub(super) fn missing_cases(
        &self,
        subject: &Expr,
        arms: &[ast::MatchArm],
        result: &Ty,
        ctx: &Context,
        span: Span,
        coverage: Coverage,
    ) -> Diagnostic {
        let ty = self
            .solver
            .resolve_checked(result, span)
            .unwrap_or(result.clone());
        let alternatives = coverage.alternatives.as_deref().unwrap_or(&[]);
        let mut witness_names = Vec::new();
        if let Some(witness) = &coverage.witness {
            witness.names(&mut witness_names);
        }
        let p = rendered!(presentation::Presentation::prepare_iter(
            self.presentation_context(),
            subject.span,
            [&coverage.ty, &ty].into_iter().chain(
                alternatives
                    .iter()
                    .filter_map(|(_, _, payload)| payload.as_ref())
            ),
            alternatives
                .iter()
                .map(|(_, name, _)| name.as_str())
                .chain(witness_names.iter().copied())
                .chain(match &subject.kind {
                    Kind::Binding(binding) => Some(binding.name.as_str()),
                    _ => None,
                })
        ));
        // The missing value inside a case that nested arms cover in part.
        let nested = match &coverage.witness {
            Some(witness @ Witness::Ctor { key, arguments, .. })
                if !coverage.covered.contains(key)
                    && arguments.iter().any(|a| !matches!(a, Witness::Any)) =>
            {
                Some((key.clone(), witness))
            }
            _ => None,
        };
        // A pair or other type without top-level cases: the witness is the
        // whole missing value.
        let lone = match &coverage.witness {
            Some(witness @ Witness::Ctor { .. }) if alternatives.is_empty() => Some(witness),
            _ => None,
        };
        let value_name = match &subject.kind {
            Kind::Binding(binding) => {
                rendered!(p.text(format_args!("`{}`", rendered!(p.name(&binding.name)))))
            }
            _ => "this value".into(),
        };
        let mut covered = rendered!(
            p.vector(
                alternatives
                    .iter()
                    .filter(|(key, _, _)| coverage.covered.contains(key))
                    .count()
            )
        );
        let mut missing = rendered!(
            p.vector(
                alternatives
                    .iter()
                    .filter(|(key, _, _)| !coverage.covered.contains(key))
                    .count()
            )
        );
        for (key, name, _) in alternatives {
            if coverage.covered.contains(key) {
                covered.push(rendered!(p.name(name)));
            } else if let Some((_, witness)) = nested.as_ref().filter(|(k, _)| k == key) {
                missing.push(rendered!(witness.text(&p, false)));
            } else {
                missing.push(rendered!(p.name(name)));
            }
        }
        if let Some(witness) = lone {
            missing.push(rendered!(witness.text(&p, false)));
        }
        let absent = missing.as_slice() == ["absent"];
        let headline = if absent {
            ctx.producing
                .as_ref()
                .map(|name| format!("What should `{name}` be when {value_name} is absent?"))
                .unwrap_or_else(|| format!("What should happen when {value_name} is absent?"))
        } else if missing.is_empty() {
            format!("What should happen for the other values of {value_name}?")
        } else {
            format!(
                "What should happen when {value_name} is {}?",
                missing
                    .iter()
                    .map(|n| format!("`{n}`"))
                    .collect::<Vec<_>>()
                    .join(" or ")
            )
        };
        let mut diagnostic = issue("E_EXHAUSTIVE", "R023", headline, subject.span);
        let mut explanation = Explanation::new(Reason::MissingCases);
        explanation.fact(
            FactValue::Cases {
                owner: rendered!(p.ty(&coverage.ty)),
                covered: rendered!(p.strings(covered.iter().map(String::as_str))),
                missing: rendered!(p.strings(missing.iter().map(String::as_str))),
            },
            Some(subject.span),
        );
        for (key, name, payload) in alternatives {
            explanation.fact(
                FactValue::Case {
                    name: rendered!(p.name(name)),
                    payload: rendered!(payload.as_ref().map(|ty| p.ty(ty)).transpose()),
                    covered: coverage.covered.contains(key),
                },
                Some(subject.span),
            );
        }
        explanation.fact(
            FactValue::ExpectedType {
                value: rendered!(self.display_type(&ty, span)),
                requirement: "the result of this `when`".into(),
            },
            Some(span),
        );
        let details = if absent {
            arms.iter().find_map(|arm| match &arm.pattern.kind {
                ast::PatternKind::Constructor(c) if c.name == "present" => c.bound_name().map(|(name,_)| format!("The present branch uses `{name}`, but the absent case has no branch.")),
                _ => None,
            }).unwrap_or("The absent case has no branch.".into())
        } else if lone.is_some() {
            format!("Still needed: {}.", missing.join(", "))
        } else if alternatives.is_empty() {
            "Individual patterns cannot cover every value of this type. Use `otherwise` for the remaining values.".into()
        } else {
            format!(
                "Covered: {}. Still needed: {}.",
                covered.join(", "),
                missing.join(", ")
            )
        };
        diagnostic.notes.push(format!(
            "{value_name} is {}. {details}",
            rendered!(p.ty(&coverage.ty))
        ));
        diagnostic.notes.push(format!("A branch that produces this result needs {}. It can also return from the function instead.", rendered!(p.ty(&ty))));
        for arm in arms {
            if let Some(guard) = &arm.guard {
                let message =
                    "This guarded branch only handles values for which its condition is true.";
                explanation.fact(
                    FactValue::Requirement {
                        rule: "R023".into(),
                        detail: message.into(),
                    },
                    Some(guard.span),
                );
                diagnostic.labels.push(rava_source::Label {
                    span: guard.span,
                    message: message.into(),
                    primary: false,
                });
            }
        }
        let anchor = self.line_anchor(span.end_anchor());
        let indentation = arms.first().map_or(2, |a| {
            a.pattern.span.range().start - self.line_anchor(a.pattern.span).range().start
        });
        let indent = " ".repeat(indentation.min(256));
        let patterns: Result<Vec<_>, Diagnostic> = if let Some(witness) = lone {
            witness
                .text(&p, true)
                .and_then(|text| p.text(format_args!("is {text} then")))
                .map(|pattern| vec![(pattern, None)])
        } else if alternatives.is_empty() {
            Ok(vec![("otherwise".into(), None)])
        } else {
            alternatives
                .iter()
                .filter(|(k, _, _)| !coverage.covered.contains(k))
                .take(3)
                .map(|(key, name, payload)| {
                    if let Some((_, witness)) = nested.as_ref().filter(|(k, _)| k == key) {
                        return Ok((
                            p.text(format_args!("is {} then", witness.text(&p, true)?))?,
                            payload.as_ref(),
                        ));
                    }
                    let pattern = if name == "cons" {
                        "has first as first and rest as rest then".into()
                    } else {
                        p.text(format_args!(
                            "is {}{} then",
                            p.source_spelling(name)?
                                .as_deref()
                                .unwrap_or("⟨constructor⟩"),
                            if payload.is_some() {
                                " with detail"
                            } else {
                                ""
                            }
                        ))?
                    };
                    Ok((pattern, payload.as_ref()))
                })
                .collect::<Result<Vec<_>, Diagnostic>>()
        };
        let initial_work = self.assistance_work.get();
        for (pattern, _) in rendered!(patterns) {
            let (candidates, truncated) = self.binding_candidates(ctx, Some(&ty), None, None, span);
            explanation.assistance_truncated |= truncated;
            if let Some(candidate) = candidates.first() {
                let before = explanation.proposals.len();
                rendered!(self.add_candidates(
                    &mut explanation,
                    std::slice::from_ref(candidate),
                    anchor,
                    false,
                ));
                let proposal = &mut explanation.proposals[before];
                proposal.preview = format!("{pattern}\n  yield {}", candidate.expression());
                let start = proposal.preview.len() - candidate.expression().len();
                proposal.preview_changes = std::iter::once(start..proposal.preview.len()).collect();
                proposal.edits[0].replacement = format!(
                    "{indent}{pattern}\n{indent}  yield {}\n",
                    candidate.expression()
                );
                proposal.preferred = false;
            } else {
                let example = absent && ty == Ty::Int;
                let value = if example {
                    "0".into()
                } else {
                    format!("⟨{}⟩", rendered!(p.ty(&ty)))
                };
                let preview = format!("{pattern}\n  yield {value}");
                explanation.proposals.push(Proposal {
                    kind: if example {
                        ProposalKind::Example
                    } else {
                        ProposalKind::Template
                    },
                    preferred: false,
                    needs_ownership_check: false,
                    message: String::new(),
                    assumption: example.then(|| "If absent should mean zero, add:".into()),
                    preview_changes: std::iter::once(0..preview.len()).collect(),
                    preview,
                    edits: if example {
                        vec![SourceEdit {
                            span: anchor,
                            replacement: format!("{indent}{pattern}\n{indent}  yield 0\n"),
                        }]
                    } else {
                        Vec::new()
                    },
                    evidence: Vec::new(),
                    validation: None,
                });
            }
        }
        explanation.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
        p.finish(diagnostic.explained(explanation))
    }
    pub(super) fn expr_expected(
        &mut self,
        e: &ast::Expr,
        ctx: &mut Context,
        expectation: Expectation,
    ) -> Result<Expr, Diagnostic> {
        self.solver.expectations.push(expectation.clone());
        let value = self.expr(e, ctx, Some(expectation.ty));
        self.solver.expectations.pop();
        value
    }
    pub(super) fn charge_assistance(&self, work: usize) -> bool {
        let used = self.assistance_work.get();
        let next = used.saturating_add(work);
        self.assistance_work.set(next.min(50_000));
        next < 50_000
    }
    fn binding_candidates(
        &self,
        ctx: &Context,
        expected: Option<&Ty>,
        spelling: Option<&str>,
        other: Option<usize>,
        span: Span,
    ) -> (Vec<Candidate>, bool) {
        if !self.assistance_enabled {
            return (Vec::new(), false);
        }
        let sort_work = ctx
            .bindings
            .len()
            .saturating_mul(1 + ctx.bindings.len().max(1).ilog2() as usize);
        if !self.charge_assistance(sort_work) {
            return (Vec::new(), true);
        }
        let mut bindings: Vec<_> = ctx
            .bindings
            .iter()
            .filter(|(name, b)| **name == b.name)
            .map(|(_, b)| b)
            .collect();
        bindings.sort_by_key(|b| {
            (
                std::cmp::Reverse(ctx.binding_depths.get(&b.id).copied().unwrap_or(0)),
                std::cmp::Reverse(b.id),
            )
        });
        let mut truncated = bindings.len() > 256;
        let mut inspected = 0;
        let mut candidates = Vec::new();
        let p = match self.presentation(span, &[], &[]) {
            Ok(p) => p,
            Err(_) => return (Vec::new(), true),
        };
        for binding in bindings.into_iter().take(256) {
            if inspected == 256 {
                truncated = true;
                break;
            }
            inspected += 1;
            let before = p.work();
            let source_spelling = match p.source_spelling(&binding.name) {
                Ok(Some(name))
                    if ctx
                        .bindings
                        .get(&name)
                        .is_none_or(|other| other.id == binding.id) =>
                {
                    name
                }
                Ok(_) => continue,
                Err(_) => {
                    truncated = true;
                    break;
                }
            };
            if !self.charge_assistance(p.work().saturating_sub(before)) {
                truncated = true;
                break;
            }
            let name_work = spelling.map_or(1, |n| {
                n.len()
                    .min(64)
                    .saturating_mul(source_spelling.len().min(64))
                    .max(1)
            });
            if !self.charge_assistance(name_work) {
                truncated = true;
                break;
            }
            let distance = if let Some(spelling) = spelling {
                let Some(distance) = spelling_distance(spelling, &source_spelling) else {
                    continue;
                };
                distance
            } else {
                0
            };
            let Ok(ty) = self.solver.resolve_checked(&binding.ty, span) else {
                continue;
            };
            let exact = !binding.incomplete
                && self.solver.determined(&ty, span).is_ok()
                && expected
                    .is_none_or(|e| self.solver.resolve_checked(e, span).is_ok_and(|e| e == ty));
            candidates.push(Candidate {
                source_spelling: source_spelling.clone(),
                binding: binding.clone(),
                ty: ty.clone(),
                exact,
                distance,
                depth: ctx.binding_depths.get(&binding.id).copied().unwrap_or(0),
                projection: None,
                repeats_operand: other == Some(binding.id),
            });
            if spelling.is_none() && !narrative::private_carrier(&ty) {
                for (field, field_ty, origin) in self.source_fields(&ty, span).unwrap_or_default() {
                    if inspected == 256 {
                        truncated = true;
                        break;
                    }
                    inspected += 1;
                    if !self.charge_assistance(1) {
                        truncated = true;
                        break;
                    }
                    let Ok(field_ty) = self.solver.resolve_checked(&field_ty, span) else {
                        continue;
                    };
                    let exact = !binding.incomplete
                        && self.solver.determined(&field_ty, span).is_ok()
                        && expected.is_none_or(|e| {
                            self.solver
                                .resolve_checked(e, span)
                                .is_ok_and(|e| e == field_ty)
                        });
                    candidates.push(Candidate {
                        source_spelling: source_spelling.clone(),
                        binding: binding.clone(),
                        ty: field_ty,
                        exact,
                        distance: 0,
                        depth: ctx.binding_depths.get(&binding.id).copied().unwrap_or(0),
                        projection: Some((field, origin)),
                        repeats_operand: false,
                    });
                }
            }
        }
        candidates.sort_by_key(|c| (c.rank(), c.binding.id));
        candidates.truncate(5);
        candidates.retain(|candidate| {
            if self.assistance_work.get() >= 50_000 {
                truncated = true;
                return false;
            }
            let clone_work = self
                .solver
                .clone_work(50_000usize.saturating_sub(self.assistance_work.get()));
            if !self.charge_assistance(clone_work) {
                truncated = true;
                return false;
            }
            let mut solver = self.solver.clone();
            let initial = solver.work();
            solver.limit_work(initial + 50_000 - self.assistance_work.get());
            let compatible = expected
                .is_none_or(|expected| solver.coerce_types(&candidate.ty, expected, span).is_ok());
            self.assistance_work
                .set(self.assistance_work.get() + solver.work().saturating_sub(initial));
            compatible
        });
        (candidates, truncated)
    }

    fn add_candidates(
        &self,
        explanation: &mut Explanation,
        candidates: &[Candidate],
        span: Span,
        insertion: bool,
    ) -> Result<(), Diagnostic> {
        let p = presentation::Presentation::prepare_iter(
            self.presentation_context(),
            span,
            candidates
                .iter()
                .flat_map(|candidate| [&candidate.ty, &candidate.binding.ty]),
            candidates.iter().flat_map(|candidate| {
                std::iter::once(candidate.binding.name.as_str()).chain(
                    candidate
                        .binding
                        .parameter
                        .as_deref()
                        .map(|(function, _)| function.as_str()),
                )
            }),
        )?;
        for candidate in candidates.iter().take(5) {
            let binding = &candidate.binding;
            let binding_name = p.name(&binding.name)?;
            let ty = p.ty(&candidate.ty)?;
            let origin = explanation.fact(
                FactValue::Binding {
                    name: p.text(format_args!("{binding_name}"))?,
                    value_type: p.ty(&self
                        .solver
                        .resolve_checked(&binding.ty, span)
                        .unwrap_or_else(|_| binding.ty.clone()))?,
                    label: binding.parameter.as_deref().map(|(_, l)| l.clone()),
                },
                Some(binding.span),
            );
            if binding.incomplete {
                explanation.facts[origin].knowledge =
                    rava_source::diagnostic::Knowledge::Incomplete;
            }
            if !candidate.exact {
                explanation.facts[origin].knowledge = Knowledge::Incomplete;
            }
            let description = if let Some((field, at)) = &candidate.projection {
                explanation.fact(
                    FactValue::Symbol {
                        name: field.clone(),
                        namespace: "field".into(),
                        value_type: Some(ty.clone()),
                    },
                    Some(*at),
                );
                format!(
                    "`{}.{field}` is {ty}, selected from `{}`.",
                    binding_name, binding_name
                )
            } else if let Some((function, label)) = binding.parameter.as_deref() {
                let owner = if function.is_empty() {
                    "this function".into()
                } else {
                    p.text(format_args!("`{}`", p.name(function)?))?
                };
                format!(
                    "`{}` is an {ty} parameter of {owner}, supplied through `{label}:`.",
                    binding_name
                )
            } else {
                format!("`{}` is an available {ty} binding.", binding_name)
            };
            explanation.proposals.push(Proposal {
                preferred: candidates.first().is_some_and(|first| {
                    first.binding.id == binding.id
                        && first.projection == candidate.projection
                        && candidates
                            .get(1)
                            .is_none_or(|next| next.rank() != first.rank())
                }),
                needs_ownership_check: ownership::affine(self, &candidate.ty, span).unwrap_or(true),
                kind: ProposalKind::Hint,
                message: description,
                preview: String::new(),
                preview_changes: Vec::new(),
                assumption: None,
                edits: vec![SourceEdit {
                    span,
                    replacement: format!(
                        "{}{}",
                        if insertion { " " } else { "" },
                        candidate.expression()
                    ),
                }],
                evidence: vec![origin],
                validation: Some((
                    ValidationScope::Constraint,
                    if candidate.exact {
                        ValidationResult::Checked
                    } else {
                        ValidationResult::Incomplete
                    },
                )),
            });
        }
        self.charge_assistance(p.work());
        explanation.assistance_truncated |= self.assistance_work.get() >= 50_000;
        Ok(())
    }

    pub(super) fn unknown_binding(
        &self,
        name: &str,
        span: Span,
        ctx: &Context,
        expected: Option<&Ty>,
    ) -> Diagnostic {
        let mut explanation = Explanation::new(Reason::UnknownBinding);
        explanation.fact(
            FactValue::Name {
                spelling: name.into(),
                namespace: "binding".into(),
            },
            Some(span),
        );
        if let Some(ty) = expected.and_then(|t| self.solver.resolve_checked(t, span).ok()) {
            explanation.fact(
                FactValue::ExpectedType {
                    value: rendered!(self.display_type(&ty, span)),
                    requirement: "this expression".into(),
                },
                Some(span),
            );
        }
        let initial_work = self.assistance_work.get();
        let (candidates, truncated) =
            self.binding_candidates(ctx, expected, Some(name), None, span);
        explanation.assistance_work = self.assistance_work.get().saturating_sub(initial_work);
        explanation.assistance_truncated = truncated;
        let headline = if let Some(first) = candidates.first().filter(|first| {
            candidates
                .get(1)
                .is_none_or(|next| next.rank() != first.rank())
        }) {
            format!(
                "`{name}` is not defined here. Did you mean `{}`?",
                first.expression()
            )
        } else {
            format!("`{name}` is not defined here.")
        };
        rendered!(self.add_candidates(&mut explanation, &candidates, span, false));
        let mut diagnostic = issue("E_SCOPE", "R017", headline, span).explained(explanation);
        if candidates.is_empty() {
            diagnostic
                .notes
                .push("Check the spelling, or define this binding before using it.".into());
        }
        diagnostic
    }

    pub(super) fn hole_diagnostics(&self, from: usize) -> Vec<Diagnostic> {
        self.holes
            .iter()
            .skip(from)
            // The parser already explains the invalid default at its source.
            // Its opaque hole preserves the signature without cascading errors.
            .filter(|hole| hole.syntax.role != "invalid default")
            .map(|hole| {
                let span = hole.syntax.anchor;
                let ty = self
                    .solver
                    .resolve_checked(&hole.ty, span)
                    .unwrap_or(hole.ty.clone());
                let determined = self.solver.determined(&ty, span).is_ok();
                let p = rendered!(self.presentation(span, &[&ty], &[]));
                let operation = hole
                    .syntax
                    .related_tokens
                    .iter()
                    .map(|t| match &t.kind {
                        ast::Kind::Word(word) => word.clone(),
                        ast::Kind::Symbol(c) => c.to_string(),
                        ast::Kind::Compare(c) => c.to_string(),
                        _ => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let mut explanation = Explanation::new(Reason::MissingExpression);
                let gap = explanation.fact(
                    FactValue::Insertion {
                        expected: if determined {
                            Some(rendered!(p.ty(&ty)))
                        } else {
                            None
                        },
                    },
                    Some(span),
                );
                explanation.facts[gap].knowledge = Knowledge::Incomplete;
                explanation.fact(
                    FactValue::ExpectedType {
                        value: rendered!(self.display_type(&ty, span)),
                        requirement: hole.syntax.role.clone(),
                    },
                    hole.syntax.related_tokens.first().map(|t| t.span),
                );
                if !operation.is_empty() {
                    explanation.fact(
                        FactValue::Operation(operation.clone()),
                        hole.syntax.related_tokens.first().map(|t| t.span),
                    );
                }
                let initial_work = self.assistance_work.get();
                let (candidates, truncated) = self.binding_candidates(
                    &hole.context,
                    Some(&ty),
                    None,
                    hole.other_operand,
                    span,
                );
                explanation.assistance_work =
                    self.assistance_work.get().saturating_sub(initial_work);
                explanation.assistance_truncated = truncated;
                let after = if operation.is_empty() {
                    "here".into()
                } else {
                    format!("after `{operation}`")
                };
                let headline = if let Some(first) = candidates.first().filter(|first| {
                    candidates
                        .get(1)
                        .is_none_or(|next| next.rank() != first.rank())
                }) {
                    format!("Did you mean `{}` {after}?", first.expression())
                } else if determined {
                    format!("Which {} belongs {after}?", rendered!(p.ty(&ty)))
                } else {
                    format!("What belongs {after}?")
                };
                rendered!(self.add_candidates(&mut explanation, &candidates, span, true));
                issue("E_PARSE", "R007", headline, span).explained(explanation)
            })
            .collect()
    }
}

pub(crate) fn analyze(
    module: ast::Module,
) -> (
    Vec<Diagnostic>,
    Vec<(Span, String, rava_source::diagnostic::Knowledge)>,
) {
    analyze_with_standard(module, &Default::default())
}

pub(crate) fn analyze_with_standard(
    mut module: ast::Module,
    standard_intrinsics: &crate::standard_intrinsics::Calls,
) -> (
    Vec<Diagnostic>,
    Vec<(Span, String, rava_source::diagnostic::Knowledge)>,
) {
    let standard_intrinsics = &match constants::initializers(&mut module, standard_intrinsics) {
        Ok(standard) => standard,
        Err(errors) => return (errors, Vec::new()),
    };
    analyze_prepared_with_standard(&module, standard_intrinsics)
}

pub(super) fn analyze_prepared_with_standard(
    module: &ast::Module,
    standard_intrinsics: &crate::standard_intrinsics::Calls,
) -> (
    Vec<Diagnostic>,
    Vec<(Span, String, rava_source::diagnostic::Knowledge)>,
) {
    let mut checker = match Checker::with_standard(module, true, None, standard_intrinsics) {
        Ok(c) => c,
        Err(d) => return (vec![d], Vec::new()),
    };
    checker.standard_intrinsics = standard_intrinsics.clone();
    checker.analyzing = true;
    checker.editor_bindings = Some(Vec::new());
    if let Err(d) = checker.check_all() {
        checker.diagnostics.push(d);
    }
    let mut diagnostics = checker.diagnostics.clone();
    diagnostics.extend(checker.hole_diagnostics(0));
    diagnostics.truncate(ast::MAX_DIAGNOSTICS);
    // Expanding one bad default at several call sites can repeat the exact
    // declaration diagnostic. Compare the complete evidence, including spans;
    // distinct causes remain separate. Work is bounded by MAX_DIAGNOSTICS.
    let mut unique = Vec::with_capacity(diagnostics.len());
    for diagnostic in diagnostics {
        if !unique.contains(&diagnostic) {
            unique.push(diagnostic);
        }
    }
    let mut diagnostics = unique;
    let attributed = diagnostics
        .iter()
        .filter_map(|d| d.explanation.as_ref())
        .map(|e| e.assistance_work)
        .sum::<usize>();
    if let Some(e) = diagnostics.iter_mut().find_map(|d| d.explanation.as_mut()) {
        e.assistance_work += checker.assistance_work.get().saturating_sub(attributed);
        e.assistance_truncated |= checker.assistance_work.get() >= 50_000;
    }
    let bindings = checker
        .editor_bindings
        .as_ref()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            checker
                .solver
                .resolve_checked(&b.ty, b.span)
                .ok()
                .and_then(|ty| {
                    Some((
                        b.span,
                        checker.display_type(&ty, b.span).ok()?,
                        if b.incomplete || checker.solver.determined(&ty, b.span).is_err() {
                            rava_source::diagnostic::Knowledge::Incomplete
                        } else {
                            rava_source::diagnostic::Knowledge::Established
                        },
                    ))
                })
        })
        .collect();
    (diagnostics, bindings)
}

pub(crate) enum Trial {
    Checked,
    Incomplete,
    Rejected,
}
/// Run the ordinary checker in fresh state. No normalization or execution occurs.
pub(crate) fn trial(
    module: ast::Module,
    syntax: &[Diagnostic],
    changed: Span,
    remaining: &mut usize,
) -> Trial {
    trial_with_standard(module, syntax, changed, remaining, &Default::default())
}

pub(crate) fn trial_with_standard(
    mut module: ast::Module,
    syntax: &[Diagnostic],
    changed: Span,
    remaining: &mut usize,
    standard_intrinsics: &crate::standard_intrinsics::Calls,
) -> Trial {
    if *remaining == 0 {
        return Trial::Incomplete;
    }
    let standard_intrinsics = &match constants::initializers(&mut module, standard_intrinsics) {
        Ok(standard) => standard,
        Err(_) => return Trial::Incomplete,
    };
    let Some(index) = module.functions.iter().position(|f| {
        f.span.file() == changed.file()
            && f.span.range().start <= changed.range().start
            && changed.range().end <= f.span.range().end
    }) else {
        return Trial::Incomplete;
    };
    let body = module.functions[index].span;
    let influence = module.functions[index]
        .statements
        .iter()
        .map(ast::Statement::span)
        .filter(|span| {
            span.range().start <= changed.range().start && span.range().end >= changed.range().end
        })
        .min_by_key(|span| span.range().len())
        .unwrap_or(body);
    if syntax.iter().flat_map(|d| &d.labels).any(|l| {
        l.primary && l.span.file() == body.file() && body.range().contains(&l.span.range().start)
    }) {
        return Trial::Incomplete;
    }
    let mut checker =
        match Checker::with_standard(&module, true, Some(*remaining), standard_intrinsics) {
            Ok(c) => c,
            Err(d)
                if d.code != "E_LIMIT"
                    && d.labels.iter().any(|l| {
                        l.primary
                            && l.span.file() == changed.file()
                            && l.span.range().start <= changed.range().end
                            && l.span.range().end >= changed.range().start
                    }) =>
            {
                *remaining = 0;
                return Trial::Rejected;
            }
            Err(_) => {
                *remaining = 0;
                return Trial::Incomplete;
            }
        };
    checker.standard_intrinsics = standard_intrinsics.clone();
    checker.assistance_enabled = false;
    checker.solver.limit_work(*remaining);
    let checked = (|| {
        checker.check_declarations()?;
        checker.check_rules()?;
        checker.check_function(index)?;
        checker.check_requirements()?;
        for function in checker.functions.iter().flatten() {
            checker.check_determined_stmts(&function.body)?;
            obligations::check(&checker, function)?;
        }
        ownership::check_all(&mut checker)?;
        task_ownership::check_all(&checker)
    })();
    *remaining = remaining.saturating_sub(checker.solver.work());
    match checked {
        Ok(()) if checker.holes.is_empty() => Trial::Checked,
        Err(d)
            if d.code != "E_LIMIT"
                && d.labels.iter().any(|l| {
                    l.primary
                        && l.span.file() == body.file()
                        && l.span.range().start >= body.range().start
                        && l.span.range().end <= body.range().end
                })
                && (matches!(d.code, "E_RESOURCE" | "E_TASK_OWNER" | "E_EFFECT")
                    || d.labels.iter().any(|l| {
                        l.primary
                            && l.span.range().start <= influence.range().end
                            && l.span.range().end >= influence.range().start
                    })) =>
        {
            Trial::Rejected
        }
        _ => Trial::Incomplete,
    }
}

pub(crate) fn refresh_headline(d: &mut Diagnostic) {
    let Some(e) = &d.explanation else { return };
    let preferred = e
        .proposals
        .first()
        .filter(|p| p.preferred)
        .and_then(|p| p.edits.first())
        .map(|edit| edit.replacement.trim());
    match e.reason {
        Reason::UnknownBinding => {
            if let Some(name) = e.facts.iter().find_map(|f| {
                if let FactValue::Name { spelling, .. } = &f.value {
                    Some(spelling)
                } else {
                    None
                }
            }) {
                d.message = format!(
                    "`{name}` is not defined here.{}",
                    preferred
                        .map(|name| format!(" Did you mean `{name}`?"))
                        .unwrap_or_default()
                )
                .into();
            }
        }
        Reason::MissingExpression => {
            let after = e
                .facts
                .iter()
                .find_map(|f| {
                    if let FactValue::Operation(op) = &f.value {
                        Some(format!("after `{op}`"))
                    } else {
                        None
                    }
                })
                .unwrap_or("here".into());
            let ty = e.facts.iter().find_map(|f| {
                if let FactValue::Insertion { expected } = &f.value {
                    expected.as_deref()
                } else {
                    None
                }
            });
            d.message = if let Some(name) = preferred {
                format!("Did you mean `{name}` {after}?")
            } else if let Some(ty) = ty {
                format!("Which {ty} belongs {after}?")
            } else {
                format!("What belongs {after}?")
            }
            .into();
        }
        _ => {}
    }
}
