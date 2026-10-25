//! Rules, declared vocabulary, quantified predicates and ordered queries.
use super::*;

pub const MAX_QUERY_STAGES: usize = 128;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountBound {
    AtLeast,
    AtMost,
    Exactly,
    MoreThan,
    FewerThan,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleMode {
    Test,
    Must,
    Should,
}
#[derive(Clone, Debug)]
pub struct NounDeclaration {
    pub name: String,
    pub name_span: Span,
    pub ty: Type,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct MembersDeclaration {
    pub name: String,
    pub name_span: Span,
    pub ty: Type,
    pub selector: MembersSelector,
    pub selector_span: Span,
    pub span: Span,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MembersSelector {
    Function(String),
    Field(String),
}
impl MembersSelector {
    pub fn name(&self) -> &str {
        match self {
            Self::Function(name) | Self::Field(name) => name,
        }
    }
}
#[derive(Clone, Debug)]
pub enum RuleBody {
    Predicate {
        subject: Type,
        expression: Expr,
    },
    /// `A valid team must have at least 2 administrators`. The mode is a count, a
    /// percentage, `only` (All) or `no` (None); the words after it are a members phrase,
    /// optionally preceded by the name of a rule that qualifies its members.
    Sentence {
        mode: QuantifierMode,
        members: String,
        members_span: Span,
    },
}
#[derive(Clone, Debug)]
pub struct RuleDeclaration {
    pub name: String,
    pub name_span: Span,
    pub body: RuleBody,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub enum QuantifierMode {
    All,
    Any,
    None,
    Most,
    Count(CountBound, Expr),
    Percent(CountBound, String, Span),
}
#[derive(Clone, Debug)]
pub struct QuantifierExpr {
    pub mode: QuantifierMode,
    pub input: Expr,
    pub binding: (String, Span),
    pub predicate: Expr,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aggregate {
    Count,
    Sum,
    Average,
    Minimum,
    Maximum,
}
#[derive(Clone, Debug)]
pub enum QueryStage {
    Filter(Expr),
    Map(Expr, (String, Span)),
    Group(Expr, (String, Span)),
    Sort(Expr, bool),
    Take(Expr),
    Unique(Expr),
    Join {
        right: Expr,
        binding: (String, Span),
        condition: Expr,
        output: (String, Span),
        left: bool,
    },
    Aggregate(Aggregate, Option<Expr>, Span),
}
impl QueryStage {
    pub fn span(&self) -> Span {
        match self {
            Self::Filter(e)
            | Self::Map(e, _)
            | Self::Group(e, _)
            | Self::Sort(e, _)
            | Self::Take(e)
            | Self::Unique(e) => e.span,
            Self::Join { condition, .. } => condition.span,
            Self::Aggregate(_, _, span) => *span,
        }
    }
    fn depth(&self) -> usize {
        match self {
            Self::Filter(e)
            | Self::Map(e, _)
            | Self::Group(e, _)
            | Self::Sort(e, _)
            | Self::Take(e)
            | Self::Unique(e) => e.depth,
            Self::Join {
                right, condition, ..
            } => right.depth.max(condition.depth),
            Self::Aggregate(_, e, _) => e.as_ref().map_or(1, |e| e.depth),
        }
    }
}
#[derive(Clone, Debug)]
pub struct QueryExpr {
    pub input: Expr,
    pub binding: (String, Span),
    pub parallel: bool,
    pub stages: Vec<QueryStage>,
}
#[derive(Clone, Debug)]
pub enum NarrativeExpr {
    Text(String),
    Set {
        element: Type,
        values: Expr,
    },
    Dictionary {
        key: Type,
        value: Type,
        entries: Vec<(Expr, Expr)>,
    },
    Check {
        value: Expr,
        rule: String,
        rule_span: Span,
        mode: RuleMode,
    },
    Quantifier(QuantifierExpr),
    Query(QueryExpr),
    ExtractValue {
        key: Expr,
        input: Expr,
    },
    ExtractPath {
        path: String,
        path_span: Span,
        input: Expr,
    },
}
impl Parser {
    pub(super) fn words_until(&mut self, stops: &[&str]) -> Result<(String, Span), Diagnostic> {
        let start = self.current().span;
        if let Kind::Phrase(value) = self.current().kind.clone() {
            self.bump();
            return Ok((value, start));
        }
        let mut parts = Vec::new();
        let mut end = start;
        while let Kind::Word(value) = &self.current().kind {
            if stops.contains(&value.as_str()) || !identifier(value) {
                break;
            }
            parts.push(value.clone());
            end = self.bump().span;
        }
        if parts.is_empty() {
            return Err(self.grammar(diagnostics::Grammar::DeclaredPhrase));
        }
        Ok((parts.join(" "), joined(start, end)))
    }
    pub(super) fn rule_reference(&mut self) -> Result<(String, Span), Diagnostic> {
        let start = self.current().span;
        let mut prefix = String::new();
        while matches!(&self.current().kind,Kind::Word(v) if records::capital(v)) {
            let (name, _) = self.capital_word()?;
            self.expect(Kind::Symbol('.'))?;
            prefix.push_str(&name);
            prefix.push('.');
        }
        let (name, end) = self.words_until(&[
            "and",
            "or",
            "is",
            "then",
            "otherwise",
            "with",
            "by",
            "plus",
            "minus",
            "times",
            "divided",
            "satisfy",
            "where",
            "as",
            "of",
            "to",
            "because",
            "requires",
            "ascending",
            "descending",
            "into",
        ])?;
        Ok((prefix + &name, joined(start, end)))
    }
    pub(super) fn noun_declaration(&mut self) -> Result<NounDeclaration, Diagnostic> {
        let start = self.expect_word("noun")?.span;
        let (name, name_span) = self.ordinary()?;
        self.expect_word("names")?;
        let ty = self.ty()?;
        let end = self.expect(Kind::Newline)?.span;
        Ok(NounDeclaration {
            name,
            name_span,
            ty,
            span: joined(start, end),
        })
    }
    pub(super) fn members_declaration(&mut self) -> Result<MembersDeclaration, Diagnostic> {
        let start = self.expect_word("members")?.span;
        let (name, name_span) = self.words_until(&["of"])?;
        self.expect_word("of")?;
        let ty = self.ty()?;
        self.expect_word("use")?;
        let (selector, selector_span) = if self.word("its") {
            self.bump();
            let at = self.current().span;
            let (name, span) = self.ordinary().map_err(|_| {
                self.grammar_at(diagnostics::Grammar::MembersField, at, "E_PARSE", "R033")
            })?;
            if self.current().kind != Kind::Newline {
                return Err(self.grammar(diagnostics::Grammar::MembersField));
            }
            (MembersSelector::Field(name), span)
        } else {
            let (name, span) = self.rule_reference()?;
            (MembersSelector::Function(name), span)
        };
        let end = self.expect(Kind::Newline)?.span;
        Ok(MembersDeclaration {
            name,
            name_span,
            selector_span,
            ty,
            selector,
            span: joined(start, end),
        })
    }
    pub(super) fn rule_declaration(&mut self) -> Result<RuleDeclaration, Diagnostic> {
        let start = self.expect_word("rule")?.span;
        let (name, name_span) = self.words_until(&["for"])?;
        self.expect_word("for")?;
        let subject = self.ty()?;
        self.expect(Kind::Symbol('='))?;
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let previous = std::mem::replace(&mut self.rule_predicate, true);
        let expression = self.expr(0, 1);
        self.rule_predicate = previous;
        let expression = expression?;
        self.expect(Kind::Newline)?;
        self.newlines();
        let end = self.expect(Kind::Dedent)?.span;
        Ok(RuleDeclaration {
            name,
            name_span,
            body: RuleBody::Predicate {
                subject,
                expression,
            },
            span: joined(start, end),
        })
    }
    pub(super) fn count_bound(&mut self) -> Result<CountBound, Diagnostic> {
        Ok(if self.word("at") {
            self.bump();
            if self.word("least") {
                self.bump();
                CountBound::AtLeast
            } else {
                self.expect_word("most")?;
                CountBound::AtMost
            }
        } else if self.word("exactly") {
            self.bump();
            CountBound::Exactly
        } else if self.word("more") {
            self.bump();
            self.expect_word("than")?;
            CountBound::MoreThan
        } else {
            self.expect_word("fewer")?;
            self.expect_word("than")?;
            CountBound::FewerThan
        })
    }
    fn count_atom(&mut self, nesting: usize) -> Result<Expr, Diagnostic> {
        if !matches!(
            self.current().kind,
            Kind::Integer(_) | Kind::Word(_) | Kind::Symbol('(')
        ) {
            return Err(self.grammar(diagnostics::Grammar::CountThreshold));
        }
        let token = self.bump();
        match token.kind {
            Kind::Integer(value) => Ok(Expr::new(ExprKind::Integer(value), token.span)),
            Kind::Word(value) if identifier(&value) && !reserved(&value) => {
                Ok(Expr::new(ExprKind::Name(value), token.span))
            }
            Kind::Symbol('(') => self.group_expression(token.span, nesting + 1),
            _ => Err(self.grammar_at(
                diagnostics::Grammar::CountThreshold,
                token.span,
                "E_PARSE",
                "R007",
            )),
        }
    }
    pub(super) fn sentence_declaration(&mut self) -> Result<RuleDeclaration, Diagnostic> {
        let start = if self.word("An") {
            self.bump().span
        } else {
            self.expect_word("A")?.span
        };
        let (name, name_span) = self.words_until(&["must"])?;
        self.expect_word("must")?;
        self.expect_word("have")?;
        let mode = if self.word("only") {
            self.bump();
            QuantifierMode::All
        } else if self.word("no") {
            self.bump();
            QuantifierMode::None
        } else {
            let bound = self.count_bound()?;
            let percent = matches!(&self.current().kind, Kind::Integer(_) | Kind::Number(_))
                && self
                    .tokens
                    .get(self.pos + 1)
                    .is_some_and(|t| t.kind == Kind::Symbol('%'));
            if percent {
                let token = self.bump();
                let mark = self.bump();
                if token.span.range().end != mark.span.range().start {
                    return Err(self.grammar_at(
                        diagnostics::Grammar::PercentAdjacent,
                        mark.span,
                        "E_PARSE",
                        "R007",
                    ));
                }
                let raw = match token.kind {
                    Kind::Integer(s) | Kind::Number(s) => s,
                    _ => unreachable!(),
                };
                if !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                    return Err(self.grammar_at(
                        diagnostics::Grammar::PercentDigits,
                        token.span,
                        "E_PARSE",
                        "R007",
                    ));
                }
                QuantifierMode::Percent(bound, raw, joined(token.span, mark.span))
            } else {
                QuantifierMode::Count(bound, self.count_atom(1)?)
            }
        };
        let (members, members_span) = self.words_until(&[])?;
        let end = self.expect(Kind::Newline)?.span;
        Ok(RuleDeclaration {
            name,
            name_span,
            body: RuleBody::Sentence {
                mode,
                members,
                members_span,
            },
            span: joined(start, end),
        })
    }
    pub(super) fn narrative_atom(
        &mut self,
        word: &str,
        start: Span,
        min: u8,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        let kind = if word == "text" {
            let value = self.bump();
            if value.span.range().start != start.range().end {
                return Err(self.grammar_at(
                    diagnostics::Grammar::TextAdjacent,
                    joined(start, value.span),
                    "E_PARSE",
                    "R007",
                ));
            }
            let value = match value.kind {
                Kind::String(text) => text,
                // `text"Hello, ${name}."` is the plain Text of the joined String.
                Kind::Template(parts) => {
                    let joined_text = self.template_expression(parts, value.span)?;
                    let span = joined(start, value.span);
                    return Ok(Expr::new(
                        ExprKind::Call {
                            name: "make plain text".into(),
                            name_span: Box::new(start),
                            arguments: vec![Argument {
                                label: "from".into(),
                                span: value.span,
                                value: joined_text,
                            }],
                        },
                        span,
                    ));
                }
                _ => {
                    return Err(self.grammar_at(
                        diagnostics::Grammar::TextLiteral,
                        value.span,
                        "E_PARSE",
                        "R007",
                    ));
                }
            };
            NarrativeExpr::Text(value)
        } else if word == "a" {
            if self.word("set") {
                self.bump();
                self.expect_word("of")?;
                let element = self.ty()?;
                self.expect_word("with")?;
                let open = self.expect(Kind::Symbol('['))?.span;
                let values = self.list_expression(open, nesting + 1)?;
                NarrativeExpr::Set { element, values }
            } else {
                self.expect_word("dictionary")?;
                self.expect_word("of")?;
                let key = self.ty()?;
                self.expect_word("to")?;
                let value = self.ty()?;
                self.expect_word("with")?;
                self.expect(Kind::Symbol('{'))?;
                let mut entries = Vec::new();
                while !self.symbol('}') {
                    let k = self.expr(0, nesting + 1)?;
                    self.expect(Kind::Symbol(':'))?;
                    let v = self.expr(0, nesting + 1)?;
                    entries.push((k, v));
                    if entries.len() > 16384 {
                        return Err(self.limit("dictionary entries", 16384, entries.len()));
                    }
                    if !self.symbol(',') {
                        break;
                    }
                    self.bump();
                }
                self.expect(Kind::Symbol('}'))?;
                NarrativeExpr::Dictionary {
                    key,
                    value,
                    entries,
                }
            }
        } else {
            if min != 0 {
                return Err(self.grammar_at(
                    diagnostics::Grammar::QuantifierOperand,
                    start,
                    "E_PARSE",
                    "R007",
                ));
            }
            let mode = match word {
                "all" => QuantifierMode::All,
                "any" => QuantifierMode::Any,
                "none" => QuantifierMode::None,
                "most" => {
                    self.expect_word("of")?;
                    QuantifierMode::Most
                }
                _ => {
                    self.pos -= 1;
                    let bound = self.count_bound()?;
                    let percent =
                        matches!(&self.current().kind, Kind::Integer(_) | Kind::Number(_))
                            && self
                                .tokens
                                .get(self.pos + 1)
                                .is_some_and(|t| t.kind == Kind::Symbol('%'));
                    let mode = if percent {
                        let token = self.bump();
                        let percent = self.bump();
                        if token.span.range().end != percent.span.range().start {
                            return Err(self.grammar_at(
                                diagnostics::Grammar::PercentAdjacent,
                                percent.span,
                                "E_PARSE",
                                "R007",
                            ));
                        }
                        let raw = match token.kind {
                            Kind::Integer(s) | Kind::Number(s) => s,
                            _ => unreachable!(),
                        };
                        if !raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                            return Err(self.grammar_at(
                                diagnostics::Grammar::PercentDigits,
                                token.span,
                                "E_PARSE",
                                "R007",
                            ));
                        }
                        QuantifierMode::Percent(bound, raw, joined(token.span, percent.span))
                    } else {
                        QuantifierMode::Count(bound, self.count_atom(nesting + 1)?)
                    };
                    self.expect_word("of")?;
                    mode
                }
            };
            let input = self.expr(1, nesting + 1)?;
            self.expect_word("as")?;
            let binding = self.ordinary()?;
            self.expect_word("satisfy")?;
            let predicate = self.expr(0, nesting + 1)?;
            NarrativeExpr::Quantifier(QuantifierExpr {
                mode,
                input,
                binding,
                predicate,
            })
        };
        let end = self.tokens[self.pos.saturating_sub(1)].span;
        Ok(Expr::new(
            ExprKind::Narrative(Box::new(kind)),
            joined(start, end),
        ))
    }
    pub(super) fn query_expression(&mut self, nesting: usize) -> Result<Expr, Diagnostic> {
        let start = self.expect_word("from")?.span;
        let input = self.expr(0, nesting + 1)?;
        self.expect_word("as")?;
        let binding = self.ordinary()?;
        let parallel = if self.word("in") {
            self.bump();
            self.expect_word("parallel")?;
            true
        } else {
            false
        };
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut stages = Vec::new();
        while !matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
            let stage = if self.word("keep") {
                self.bump();
                self.expect_word("those")?;
                self.expect_word("where")?;
                QueryStage::Filter(self.expr(0, nesting + 1)?)
            } else {
                self.expect_word("then")?;
                if self.word("transform") {
                    self.bump();
                    self.expect_word("each")?;
                    self.expect_word("to")?;
                    let expr = self.expr(0, nesting + 1)?;
                    self.expect_word("as")?;
                    QueryStage::Map(expr, self.ordinary()?)
                } else if self.word("group") {
                    self.bump();
                    self.expect_word("by")?;
                    let expr = self.expr(0, nesting + 1)?;
                    self.expect_word("as")?;
                    QueryStage::Group(expr, self.ordinary()?)
                } else if self.word("sort") {
                    self.bump();
                    self.expect_word("by")?;
                    let expr = self.expr(0, nesting + 1)?;
                    let descending = if self.word("descending") {
                        self.bump();
                        true
                    } else {
                        self.expect_word("ascending")?;
                        false
                    };
                    QueryStage::Sort(expr, descending)
                } else if self.word("take") {
                    self.bump();
                    self.expect_word("first")?;
                    QueryStage::Take(self.expr(0, nesting + 1)?)
                } else if self.word("unique") {
                    self.bump();
                    self.expect_word("by")?;
                    QueryStage::Unique(self.expr(0, nesting + 1)?)
                } else if self.word("join") || self.word("left") {
                    let left = if self.word("left") {
                        self.bump();
                        true
                    } else {
                        false
                    };
                    self.expect_word("join")?;
                    self.expect_word("with")?;
                    let right = self.expr(0, nesting + 1)?;
                    self.expect_word("as")?;
                    let binding = self.ordinary()?;
                    self.expect_word("on")?;
                    let condition = self.expr(0, nesting + 1)?;
                    self.expect_word("into")?;
                    QueryStage::Join {
                        right,
                        binding,
                        condition,
                        output: self.ordinary()?,
                        left,
                    }
                } else {
                    self.expect_word("calculate")?;
                    let token = self.bump();
                    let aggregate = match &token.kind {
                        Kind::Word(s) => match s.as_str() {
                            "count" => Aggregate::Count,
                            "sum" => Aggregate::Sum,
                            "average" => Aggregate::Average,
                            "minimum" => Aggregate::Minimum,
                            "maximum" => Aggregate::Maximum,
                            _ => {
                                return Err(self.grammar_at(
                                    diagnostics::Grammar::Aggregate,
                                    token.span,
                                    "E_PARSE",
                                    "R007",
                                ));
                            }
                        },
                        _ => {
                            return Err(self.grammar_at(
                                diagnostics::Grammar::Aggregate,
                                token.span,
                                "E_PARSE",
                                "R007",
                            ));
                        }
                    };
                    let expression = if aggregate == Aggregate::Count {
                        None
                    } else {
                        self.expect_word("of")?;
                        Some(self.expr(0, nesting + 1)?)
                    };
                    QueryStage::Aggregate(aggregate, expression, token.span)
                }
            };
            stages.push(stage);
            if stages.len() > MAX_QUERY_STAGES {
                return Err(self.limit("query stages", MAX_QUERY_STAGES, stages.len()));
            }
            self.expect(Kind::Newline)?;
            self.newlines();
        }
        let end = self.expect(Kind::Dedent)?.span;
        if stages.is_empty() {
            return Err(self.grammar(diagnostics::Grammar::QueryStage));
        }
        let depth = stages
            .iter()
            .map(QueryStage::depth)
            .chain([input.depth])
            .max()
            .unwrap_or(1)
            + 1;
        if depth >= MAX_DEPTH {
            return Err(self.limit("query expression levels", MAX_DEPTH - 1, depth));
        }
        Ok(Expr {
            kind: ExprKind::Narrative(Box::new(NarrativeExpr::Query(QueryExpr {
                input,
                binding,
                parallel,
                stages,
            }))),
            span: joined(start, end),
            depth,
            operator: None,
        })
    }
}
