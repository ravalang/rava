//! Polymorphic signatures, function values and finite-list syntax.
use super::*;
type ParsedEffects = (Vec<String>, Vec<Span>, Option<Span>);

fn constant_default(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Integer(_)
        | ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit => true,
        ExprKind::List(items) => items.is_empty(),
        ExprKind::Constructor(case) => case.payload.is_none(),
        ExprKind::Narrative(value) => matches!(value.as_ref(), NarrativeExpr::Text(_)),
        ExprKind::Unary(Unary::Plus | Unary::Negate, value) => {
            matches!(value.kind, ExprKind::Integer(_) | ExprKind::Number(_))
        }
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeApplication {
    pub name: String,
    pub arguments: Vec<Type>,
    pub span: Span,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionType {
    pub parameters: Vec<(String, Type)>,
    pub parameter_spans: Vec<Span>,
    pub result: Type,
    pub effects: Vec<String>,
    pub effect_spans: Vec<Span>,
    pub effects_span: Option<Span>,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct TypeParameter {
    pub name: String,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct TypeConstraint {
    pub name: String,
    pub order: bool,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct AliasDeclaration {
    pub name: String,
    pub name_span: Span,
    pub target: Type,
}
#[derive(Clone, Debug)]
pub struct ForEach {
    pub item: (String, Span),
    pub index: Option<(String, Span, bool)>,
    pub input: Expr,
    pub statements: Vec<Statement>,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct ExtractExpr {
    pub input: Expr,
    pub index: Option<Expr>,
}
#[derive(Clone, Debug)]
pub struct IntrinsicExpr {
    pub operation: Intrinsic,
    pub arguments: Vec<Expr>,
    pub result: Type,
}
#[derive(Clone, Debug)]
pub enum Intrinsic {
    Tasks {
        dispatcher: String,
        until_imperfect: bool,
    },
    /// `Rava.Work`'s `run workers`; the dispatcher runs a plan's work closure
    /// with that worker's Ports (Design 112, WP06 increment 4).
    Workers {
        dispatcher: String,
    },
    HttpServe {
        dispatcher: String,
    },
    Collection(u32),
    Divide,
    /// A call of an admitted native adapter operation (Design 61 section 3),
    /// by adapter and operation index in the program's adapter table.
    Adapter {
        adapter: u32,
        operation: u32,
        /// Each scoped callback argument's index and closure dispatch function.
        callbacks: Vec<(u32, String)>,
    },
}

impl Parser {
    pub(super) fn generic_parameters(&mut self) -> Result<Vec<TypeParameter>, Diagnostic> {
        let mut parameters = Vec::new();
        if self.word("with") {
            self.bump();
            self.expect_word("any")?;
            loop {
                let (name, span) = self.capital_word()?;
                parameters.push(TypeParameter { name, span });
                if parameters.len() > 32 {
                    return Err(self.limit("generic parameters", 32, parameters.len()));
                }
                if !self.symbol(',') {
                    break;
                }
                self.bump();
            }
        }
        Ok(parameters)
    }
    fn effect_names(&mut self) -> Result<ParsedEffects, Diagnostic> {
        let mut effects = Vec::new();
        let mut spans = Vec::new();
        let start = self.current().span;
        self.expect_word("requires")?;
        self.expect(Kind::Symbol('['))?;
        while !self.symbol(']') {
            let (name, span) = self.capital_word()?;
            effects.push(name);
            spans.push(span);
            if effects.len() > 10 {
                return Err(self.limit("declared effects", 10, effects.len()));
            }
            if !self.symbol(',') {
                break;
            }
            self.bump();
        }
        self.expect(Kind::Symbol(']'))?;
        Ok((
            effects,
            spans,
            Some(joined(start, self.tokens[self.pos - 1].span)),
        ))
    }
    fn parameters(&mut self) -> Result<Vec<Parameter>, Diagnostic> {
        self.expect(Kind::Symbol('('))?;
        let mut parameters = Vec::new();
        while !self.symbol(')') {
            let t = self.bump();
            let Kind::Word(label) = t.kind else {
                return Err(self.grammar_at(
                    diagnostics::Grammar::Label,
                    t.span,
                    "E_PARSE",
                    "R007",
                ));
            };
            if !identifier(&label) {
                return Err(self.grammar_at(
                    diagnostics::Grammar::Label,
                    t.span,
                    "E_PARSE",
                    "R007",
                ));
            }
            let (name, name_span) = if self.word("of") {
                if reserved(&label)
                    || [
                        "in", "from", "for", "with", "to", "on", "at", "using", "where", "of", "by",
                    ]
                    .contains(&label.as_str())
                {
                    return Err(self.grammar_at(
                        diagnostics::Grammar::SeparateLocalName,
                        t.span,
                        "E_LABEL",
                        "R016",
                    ));
                }
                (label.clone(), t.span)
            } else if matches!(&self.current().kind, Kind::Word(w) if records::capital(w)) {
                // `notes FileRead`: the type came where the name or `of` belongs.
                return Err(self.grammar_at(
                    diagnostics::Grammar::ParameterOf,
                    self.current().span,
                    "E_PARSE",
                    "R016",
                ));
            } else {
                self.ordinary()?
            };
            self.expect_word("of")?;
            let ty_start = self.current().span;
            let ty = self.ty()?;
            let ty_span = joined(ty_start, self.tokens[self.pos - 1].span);
            let default = if self.word("default") {
                self.bump();
                let recovered_before = self.recovered.len();
                let mut value = self.expr(0, 0)?;
                if !constant_default(&value) {
                    // Retain the signature, but make the invalid expression opaque:
                    // expanding a call in a default could recursively expand itself.
                    // The syntax diagnostic prevents construction of CompleteModule.
                    let diagnostic = self.grammar_at(
                        diagnostics::Grammar::ConstantDefault,
                        value.span,
                        "E_UNSUPPORTED_FEATURE",
                        "R016",
                    );
                    if let ExprKind::Missing(missing) = &mut value.kind {
                        // The whole value is absent: replace its generic gap report
                        // with the declaration's constant-default requirement.
                        self.recovered.truncate(recovered_before);
                        self.recover(diagnostic)?;
                        missing.role = "invalid default".into();
                    } else {
                        self.recover(diagnostic)?;
                        let hole = self.holes;
                        if hole >= MAX_DIAGNOSTICS {
                            return Err(self.limit(
                                "retained expression gaps",
                                MAX_DIAGNOSTICS,
                                hole + 1,
                            ));
                        }
                        self.holes += 1;
                        value = Expr::new(
                            ExprKind::Missing(Box::new(MissingExpr {
                                hole,
                                role: "invalid default".into(),
                                anchor: value.span,
                                related_tokens: vec![],
                            })),
                            value.span,
                        );
                    }
                }
                Some(value)
            } else {
                None
            };
            parameters.push(Parameter {
                label,
                name,
                ty,
                ty_span,
                span: t.span,
                name_span,
                default,
            });
            if parameters.len() > 64 {
                return Err(self.limit("function parameters", 64, parameters.len()));
            }
            if !self.symbol(',') {
                break;
            }
            self.bump();
        }
        self.expect(Kind::Symbol(')'))?;
        Ok(parameters)
    }
    pub(super) fn function_tail(
        &mut self,
        name: String,
        start: Span,
        generics: Vec<TypeParameter>,
        nesting: usize,
    ) -> Result<Function, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("function nesting levels", MAX_DEPTH - 1, nesting));
        }
        let parameters = self.parameters()?;
        if name.is_empty()
            && let Some(value) = parameters.iter().find_map(|p| p.default.as_ref())
        {
            return Err(self.grammar_at(
                diagnostics::Grammar::NamedDefault,
                value.span,
                "E_UNSUPPORTED_FEATURE",
                "R016",
            ));
        }
        self.expect_word("ret")?;
        let result_start = self.current().span;
        let result = self.ty()?;
        let result_span = joined(result_start, self.tokens[self.pos - 1].span);
        let (effects, effect_spans, effects_span) = if self.word("requires") {
            self.effect_names()?
        } else {
            (Vec::new(), Vec::new(), None)
        };
        let mut constraints = Vec::new();
        if self.word("where") {
            self.bump();
            loop {
                let (name, span) = self.capital_word()?;
                self.expect_word("supports")?;
                let order = if self.word("order") {
                    self.bump();
                    true
                } else {
                    self.expect_word("equality")?;
                    false
                };
                constraints.push(TypeConstraint { name, span, order });
                if constraints.len() > 64 {
                    return Err(self.limit("generic constraints", 64, constraints.len()));
                }
                if !self.word("and") {
                    break;
                }
                self.bump();
            }
        }
        self.expect(Kind::Symbol('='))?;
        let (statements, end) = self.suite(nesting)?;
        Ok(Function {
            name_span: start,
            result_span,
            name,
            span: joined(start, end),
            generics,
            constraints,
            parameters,
            result,
            effects,
            effect_spans,
            effects_span,
            statements,
        })
    }
    pub(super) fn functional_type(&mut self, nesting: usize) -> Result<Type, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("type nesting levels", MAX_DEPTH - 1, nesting));
        }
        if self.symbol('(') {
            self.bump();
            let ty = self.functional_type(nesting + 1)?;
            self.expect(Kind::Symbol(')'))?;
            return Ok(ty);
        }
        let (name, start) = self.capital_word()?;
        let (name, start) = self.constructor_path(name, start)?;
        let applied = |name: String, arguments: Vec<Type>, span: Span| {
            Type::Applied(Box::new(TypeApplication {
                name,
                arguments,
                span,
            }))
        };
        let result = match name.as_str() {
            "Function" => {
                self.expect(Kind::Symbol('('))?;
                let mut parameters = Vec::new();
                let mut parameter_spans = Vec::new();
                while !self.symbol(')') {
                    let t = self.bump();
                    let Kind::Word(label) = t.kind else {
                        return Err(self.grammar_at(
                            diagnostics::Grammar::FunctionTypeLabel,
                            t.span,
                            "E_PARSE",
                            "R007",
                        ));
                    };
                    if !identifier(&label) {
                        return Err(self.grammar_at(
                            diagnostics::Grammar::FunctionTypeLabel,
                            t.span,
                            "E_PARSE",
                            "R007",
                        ));
                    }
                    self.expect_word("of")?;
                    let ty = self.functional_type(nesting + 1)?;
                    if self.word("default") {
                        return Err(self.grammar_at(
                            diagnostics::Grammar::NamedDefault,
                            self.current().span,
                            "E_UNSUPPORTED_FEATURE",
                            "R016",
                        ));
                    }
                    parameters.push((label, ty));
                    parameter_spans.push(t.span);
                    if parameters.len() > 64 {
                        return Err(self.limit("function-type parameters", 64, parameters.len()));
                    }
                    if !self.symbol(',') {
                        break;
                    }
                    self.bump();
                }
                self.expect(Kind::Symbol(')'))?;
                self.expect_word("ret")?;
                self.expect(Kind::Symbol('('))?;
                let result = self.functional_type(nesting + 1)?;
                self.expect(Kind::Symbol(')'))?;
                let (effects, effect_spans, effects_span) = self.effect_names()?;
                Type::Function(Box::new(FunctionType {
                    parameters,
                    parameter_spans,
                    result,
                    effects,
                    effect_spans,
                    effects_span,
                    span: start,
                }))
            }
            "List" | "Option" | "Set" => {
                self.expect_word("of")?;
                applied(name, vec![self.functional_type(nesting + 1)?], start)
            }
            "Outcome" => {
                self.expect_word("of")?;
                let value = self.functional_type(nesting + 1)?;
                self.expect_word("because")?;
                let reason = self.functional_type(nesting + 1)?;
                applied(name, vec![value, reason], start)
            }
            "Dictionary" => {
                self.expect_word("of")?;
                let key = self.functional_type(nesting + 1)?;
                self.expect_word("to")?;
                let value = self.functional_type(nesting + 1)?;
                applied(name, vec![key, value], start)
            }
            "Validated" => {
                self.expect_word("of")?;
                let value = self.functional_type(nesting + 1)?;
                self.expect_word("by")?;
                let (rule, _) = self.rule_reference()?;
                applied(format!("$Validated:{rule}"), vec![value], start)
            }
            "Text" => applied(name, Vec::new(), start),
            "Pair" => {
                self.expect_word("of")?;
                let left = self.functional_type(nesting + 1)?;
                self.expect_word("and")?;
                let right = self.functional_type(nesting + 1)?;
                applied(name, vec![left, right], start)
            }
            "Nat" | "Index" | "Position" => applied(name, Vec::new(), start),
            "Int" | "Number" | "String" | "Bool" | "Unit" => {
                Type::Named(Box::new(NamedType { name, span: start }))
            }
            _ => {
                if self.word("of") {
                    self.bump();
                    self.expect(Kind::Symbol('('))?;
                    let mut args = Vec::new();
                    loop {
                        args.push(self.functional_type(nesting + 1)?);
                        if args.len() > 32 {
                            return Err(self.limit("type arguments", 32, args.len()));
                        }
                        if !self.symbol(',') {
                            break;
                        }
                        self.bump();
                    }
                    self.expect(Kind::Symbol(')'))?;
                    applied(name, args, start)
                } else {
                    Type::Named(Box::new(NamedType { name, span: start }))
                }
            }
        };
        Ok(result)
    }
    pub(super) fn alias_declaration(&mut self) -> Result<AliasDeclaration, Diagnostic> {
        self.expect_word("alias")?;
        let (name, name_span) = self.capital_word()?;
        self.expect_word("to")?;
        let target = self.ty()?;
        self.expect(Kind::Newline)?;
        Ok(AliasDeclaration {
            name,
            name_span,
            target,
        })
    }
    pub(super) fn domain_declaration(&mut self) -> Result<(String, Span), Diagnostic> {
        self.expect_word("domain")?;
        let (mut name, mut end) = self.capital_word()?;
        let start = end;
        while self.symbol('.') {
            let dot = self.bump();
            let (part, span) = self.capital_word()?;
            if end.range().end != dot.span.range().start
                || dot.span.range().end != span.range().start
            {
                return Err(self.grammar_at(
                    diagnostics::Grammar::PathAdjacency,
                    dot.span,
                    "E_PARSE",
                    "R007",
                ));
            }
            name.push('.');
            name.push_str(&part);
            end = span;
        }
        self.expect(Kind::Newline)?;
        Ok((name, joined(start, end)))
    }
    pub(super) fn list_expression(
        &mut self,
        start: Span,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        let mut elements = Vec::new();
        let mut depth = 1;
        while !self.symbol(']') {
            let value = self.expr(0, nesting + 1)?;
            depth = depth.max(value.depth + 1);
            elements.push(value);
            if elements.len() > 16384 {
                return Err(self.limit("list elements", 16384, elements.len()));
            }
            if !self.symbol(',') {
                break;
            }
            self.bump();
        }
        let end = self.expect(Kind::Symbol(']'))?.span;
        Ok(Expr {
            kind: ExprKind::List(elements),
            span: joined(start, end),
            depth,
            operator: None,
        })
    }
    pub(super) fn function_reference(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let name_span = self.current().span;
        let prefix = self.module_prefix()?;
        let name = if let Kind::Phrase(value) = self.current().kind.clone() {
            self.bump();
            value
        } else {
            let mut words = Vec::new();
            while let Kind::Word(word) = &self.current().kind {
                if !identifier(word)
                    || [
                        "then",
                        "otherwise",
                        "and",
                        "or",
                        "is",
                        "with",
                        "by",
                        "plus",
                        "minus",
                        "times",
                        "divided",
                        "satisfy",
                        "where",
                    ]
                    .contains(&word.as_str())
                    || !words.is_empty()
                        && ["as", "ascending", "descending", "into", "on"].contains(&word.as_str())
                {
                    break;
                }
                words.push(word.clone());
                self.bump();
            }
            if words.is_empty() {
                return Err(self.grammar(diagnostics::Grammar::FunctionName));
            }
            words.join(" ")
        };
        let end = self.tokens[self.pos.saturating_sub(1)].span;
        Ok(Expr::new(
            ExprKind::FunctionRef {
                name: prefix + &name,
                name_span,
            },
            joined(start, end),
        ))
    }
    pub(super) fn extract_expression(
        &mut self,
        start: Span,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        if self.word("path") {
            self.bump();
            let token = self.bump();
            let Kind::String(path) = token.kind else {
                return Err(self.grammar_at(
                    diagnostics::Grammar::LiteralPath,
                    token.span,
                    "E_PARSE",
                    "R007",
                ));
            };
            self.expect_word("from")?;
            let input = self.prefix(11, nesting + 1)?;
            let span = joined(start, input.span);
            return Ok(Expr::new(
                ExprKind::Narrative(Box::new(NarrativeExpr::ExtractPath {
                    path,
                    path_span: token.span,
                    input,
                })),
                span,
            ));
        }
        if self.word("value") {
            self.bump();
            self.expect_word("for")?;
            let key = self.prefix(11, nesting + 1)?;
            self.expect_word("from")?;
            let input = self.prefix(11, nesting + 1)?;
            let span = joined(start, input.span);
            return Ok(Expr::new(
                ExprKind::Narrative(Box::new(NarrativeExpr::ExtractValue { key, input })),
                span,
            ));
        }
        let index = if self.word("first") {
            self.bump();
            None
        } else {
            self.expect_word("item")?;
            self.expect_word("at")?;
            Some(self.prefix(11, nesting + 1)?)
        };
        self.expect_word("from")?;
        let input = self.prefix(11, nesting + 1)?;
        let end = input.span;
        let depth = input.depth.max(index.as_ref().map_or(0, |e| e.depth)) + 1;
        Ok(Expr {
            kind: ExprKind::Extract(Box::new(ExtractExpr { input, index })),
            span: joined(start, end),
            depth,
            operator: None,
        })
    }
    pub(super) fn for_each(&mut self, nesting: usize) -> Result<ForEach, Diagnostic> {
        if nesting >= MAX_DEPTH {
            return Err(self.limit("loop nesting levels", MAX_DEPTH - 1, nesting));
        }
        let start = self.expect_word("for")?.span;
        self.expect_word("each")?;
        let item = self.ordinary()?;
        let index = if self.word("with") {
            self.bump();
            self.expect_word("index")?;
            let (name, span) = self.ordinary()?;
            Some((name, span, false))
        } else if self.word("at") {
            self.bump();
            self.expect_word("position")?;
            let (name, span) = self.ordinary()?;
            Some((name, span, true))
        } else {
            None
        };
        self.expect_word("in")?;
        let input = self.expr(0, nesting + 1)?;
        let (statements, end) = self.suite(nesting + 1)?;
        Ok(ForEach {
            item,
            index,
            input,
            statements,
            span: joined(start, end),
        })
    }
}

#[derive(Clone, Debug)]
pub struct CoreListExpr {
    pub list: String,
    pub link: String,
    pub elements: Vec<Expr>,
}

impl Parser {
    pub(super) fn unary_expression(
        &mut self,
        op: Unary,
        start: Span,
        min: u8,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        if op == Unary::Not && min > 4 {
            return Err(self.grammar_at(
                diagnostics::Grammar::NotOperand,
                start,
                "E_PARSE",
                "R007",
            ));
        }
        let inner = self.expr(if op == Unary::Not { 4 } else { 11 }, nesting + 1)?;
        Ok(Expr {
            span: joined(start, inner.span),
            depth: inner.depth + 1,
            operator: None,
            kind: ExprKind::Unary(op, Box::new(inner)),
        })
    }
    pub(super) fn group_expression(
        &mut self,
        start: Span,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        if self.symbol(')') {
            let end = self.bump().span;
            return Ok(Expr::new(ExprKind::Unit, joined(start, end)));
        }
        let mut left = self.expr(0, nesting + 1)?;
        if self.symbol(',') {
            self.bump();
            let right = self.expr(0, nesting + 1)?;
            let end = self.expect(Kind::Symbol(')'))?.span;
            Ok(Expr {
                span: joined(start, end),
                depth: left.depth.max(right.depth) + 1,
                operator: None,
                kind: ExprKind::Pair(Box::new(left), Box::new(right)),
            })
        } else {
            left.span = joined(start, self.expect(Kind::Symbol(')'))?.span);
            Ok(left)
        }
    }
    /// `(step)? because Case` passes a failure on as the named case of the caller's
    /// reason. It reads as the match that rewraps the step's failure, followed by the
    /// ordinary `?`: `when step is perfect with value then yield perfect with value; is
    /// imperfect with issue then yield imperfect with Case with issue`. The checker then
    /// holds `Case` to the enclosing function's reason type and its payload to the step's.
    fn passed_on_because(&mut self, step: Expr, mark: Span) -> Result<Expr, Diagnostic> {
        let because = self.bump().span;
        let token = self.bump();
        let first = match &token.kind {
            Kind::Word(word) if records::capital(word) => word.clone(),
            _ => {
                return Err(self.grammar_at(
                    diagnostics::Grammar::BecauseCase,
                    token.span,
                    "E_PARSE",
                    "R027",
                ));
            }
        };
        let (case, case_span) = self.constructor_path(first, token.span)?;
        let span = joined(step.span, case_span);
        let value = ("_passed_value".to_owned(), mark);
        let issue = ("_passed_issue".to_owned(), because);
        let name = |(text, at): &(String, Span)| Expr::new(ExprKind::Name(text.clone()), *at);
        let construct = |constructor: &str, at: Span, payload: Expr| {
            Expr::new(
                ExprKind::Constructor(Box::new(variants::ConstructorExpr {
                    name: constructor.into(),
                    name_span: at,
                    payload: Some(payload),
                })),
                at,
            )
        };
        let arm = |constructor: &str, binding: &(String, Span), result: Expr| MatchArm {
            pattern: Pattern {
                kind: PatternKind::Constructor(variants::ConstructorPattern::binding(
                    constructor.into(),
                    span,
                    Some(binding.clone()),
                )),
                span,
            },
            guard: None,
            statements: vec![Statement::Yield(result)],
            span,
        };
        let perfect = arm("perfect", &value, construct("perfect", mark, name(&value)));
        let imperfect = arm(
            "imperfect",
            &issue,
            construct(
                "imperfect",
                case_span,
                construct(&case, case_span, name(&issue)),
            ),
        );
        let depth = step.depth + 3;
        if depth >= MAX_DEPTH {
            return Err(self.limit("postfix expression levels", MAX_DEPTH - 1, depth));
        }
        let mut result = Expr::new(
            ExprKind::Match {
                subject: Box::new(step),
                arms: vec![perfect, imperfect],
            },
            span,
        );
        result.depth = depth;
        Ok(result)
    }
    /// `(step)? otherwise replacement` is the step's value when it succeeded and the
    /// replacement when it did not. It reads as the match `when step is
    /// perfect with value then yield value; is anything then yield replacement`, where the
    /// checker reads the first arm as `perfect` for an Outcome and `present` for an Option.
    /// The replacement is evaluated only in its arm.
    fn replaced_otherwise(&mut self, step: Expr, mark: Span) -> Result<Expr, Diagnostic> {
        let otherwise = self.bump().span;
        let replacement = self.expr(11, step.depth + 1)?;
        let span = joined(step.span, replacement.span);
        let depth = step.depth.max(replacement.depth) + 3;
        let value = ("_replaced_value".to_owned(), mark);
        let success = MatchArm {
            pattern: Pattern {
                kind: PatternKind::Constructor(variants::ConstructorPattern::binding(
                    REPLACED_SUCCESS.into(),
                    mark,
                    Some(value.clone()),
                )),
                span: mark,
            },
            guard: None,
            statements: vec![Statement::Yield(Expr::new(ExprKind::Name(value.0), mark))],
            span: mark,
        };
        let failure = MatchArm {
            pattern: Pattern {
                kind: PatternKind::Anything,
                span: otherwise,
            },
            guard: None,
            statements: vec![Statement::Yield(replacement)],
            span: joined(otherwise, span),
        };
        if depth >= MAX_DEPTH {
            return Err(self.limit("postfix expression levels", MAX_DEPTH - 1, depth));
        }
        let mut result = Expr::new(
            ExprKind::Match {
                subject: Box::new(step),
                arms: vec![success, failure],
            },
            span,
        );
        result.depth = depth;
        Ok(result)
    }
    /// A string literal with holes is the `concatenate` of its pieces in order, each hole
    /// written as text by the checker.
    pub(super) fn template_expression(
        &mut self,
        parts: Vec<TemplatePart>,
        span: Span,
    ) -> Result<Expr, Diagnostic> {
        let mut pieces = parts.into_iter().map(|part| match part {
            TemplatePart::Text(text) => Expr::new(ExprKind::String(text), span),
            TemplatePart::Hole(name, place) => {
                let mut value = Expr::new(
                    ExprKind::Call {
                        name: HOLE_TEXT.into(),
                        name_span: Box::new(place),
                        arguments: vec![Argument {
                            label: "value".into(),
                            span: place,
                            value: Expr::new(ExprKind::Name(name), place),
                        }],
                    },
                    place,
                );
                value.depth = 2;
                value
            }
        });
        let mut joined_value = pieces
            .next()
            .unwrap_or_else(|| Expr::new(ExprKind::String(String::new()), span));
        for piece in pieces {
            let depth = joined_value.depth.max(piece.depth) + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("string hole pieces", MAX_DEPTH - 1, depth));
            }
            joined_value = Expr {
                depth,
                ..Expr::new(
                    ExprKind::Call {
                        name: "concatenate".into(),
                        name_span: Box::new(span),
                        arguments: vec![
                            Argument {
                                label: "left".into(),
                                span,
                                value: joined_value,
                            },
                            Argument {
                                label: "right".into(),
                                span,
                                value: piece,
                            },
                        ],
                    },
                    span,
                )
            };
        }
        Ok(joined_value)
    }
    pub(super) fn postfix_expression(&mut self, value: Expr) -> Result<Expr, Diagnostic> {
        let mut value = self.projection(value)?;
        if self.symbol('?') {
            let end = self.bump().span;
            let depth = value.depth + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("postfix expression levels", MAX_DEPTH - 1, depth));
            }
            if self.word("otherwise") {
                return self.replaced_otherwise(value, end);
            }
            if self.word("because") {
                value = self.passed_on_because(value, end)?;
            }
            let depth = value.depth + 1;
            value = Expr {
                span: joined(value.span, end),
                depth,
                operator: None,
                kind: ExprKind::Propagate(Box::new(value)),
            };
            if self.symbol('?') {
                return Err(self.grammar(diagnostics::Grammar::RepeatedPropagation));
            }
        }
        Ok(value)
    }
}

impl Parser {
    pub(super) fn module_prefix(&mut self) -> Result<String, Diagnostic> {
        let mut prefix = String::new();
        while matches!(&self.current().kind, Kind::Word(w) if records::capital(w)) {
            let (part, _) = self.capital_word()?;
            self.expect(Kind::Symbol('.'))?;
            prefix.push_str(&part);
            prefix.push('.');
            if prefix.len() > 1024 {
                return Err(self.limit("qualified-name bytes", 1024, prefix.len()));
            }
        }
        Ok(prefix)
    }
    pub(super) fn import_declaration(&mut self) -> Result<Import, Diagnostic> {
        let start = self.expect_word("import")?.span;
        let (name, name_span) = self.capital_word()?;
        let (domain, domain_span) = self.constructor_path(name, name_span)?;
        self.expect_word("as")?;
        let (alias, alias_span) = self.capital_word()?;
        let end = self.expect(Kind::Newline)?.span;
        Ok(Import {
            domain,
            domain_span,
            alias,
            alias_span,
            span: joined(start, end),
        })
    }
    pub(super) fn constant_declaration(&mut self) -> Result<Statement, Diagnostic> {
        self.expect_word("let")?;
        let (name, span) = self.ordinary()?;
        let annotation = if self.word("as") {
            self.bump();
            Some(self.ty()?)
        } else {
            None
        };
        self.expect_word("be")?;
        let value = self.rhs(0)?;
        Ok(Statement::Let {
            name,
            span,
            annotation,
            value,
        })
    }
}
