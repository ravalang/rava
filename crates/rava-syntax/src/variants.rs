//! Variant declarations, constructor boundaries and payload-binding patterns.
use super::*;
#[derive(Clone, Debug)]
pub struct VariantDeclaration {
    pub closed_span: Option<Span>,
    pub generics: Vec<TypeParameter>,
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub cases: Vec<VariantCase>,
}
#[derive(Clone, Debug)]
pub struct VariantCase {
    pub name: String,
    pub span: Span,
    pub payload: Option<Type>,
}
#[derive(Clone, Debug)]
pub struct ConstructorExpr {
    pub name: String,
    pub name_span: Span,
    pub payload: Option<Expr>,
}
#[derive(Clone, Debug)]
pub struct ConstructorPattern {
    pub name: String,
    pub name_span: Span,
    /// The pattern after `with`: a name, `_` or a nested pattern (Design 117).
    pub payload: Option<Box<super::Pattern>>,
}
impl ConstructorPattern {
    /// A constructor pattern whose payload, if any, binds one name.
    pub fn binding(name: String, name_span: Span, binding: Option<(String, Span)>) -> Self {
        Self {
            name,
            name_span,
            payload: binding.map(|(name, span)| Box::new(super::Pattern::name(name, span))),
        }
    }
    /// The name the payload binds when it is only a name.
    pub fn bound_name(&self) -> Option<(&str, Span)> {
        self.payload.as_deref().and_then(super::Pattern::bound_name)
    }
}
impl Parser {
    pub(super) fn variant_declaration(
        &mut self,
        header: concepts::NominalHeader,
    ) -> Result<(VariantDeclaration, Vec<TypeComparison>), Diagnostic> {
        self.expect_word("is")?;
        self.expect_word("either")?;
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut cases = Vec::new();
        loop {
            if cases.len() >= 128 {
                return Err(self.limit("variant cases", 128, cases.len() + 1));
            }
            let (case, span) = self.capital_word()?;
            let payload = if self.word("with") {
                self.bump();
                Some(self.ty()?)
            } else {
                None
            };
            self.expect(Kind::Newline)?;
            cases.push(VariantCase {
                name: case,
                span,
                payload,
            });
            self.newlines();
            if !self.word("or") {
                break;
            }
            self.bump();
        }
        let mut comparisons = Vec::new();
        if header.closed_span.is_some() {
            while self.inline_comparison_start() {
                comparisons.push(self.comparison_clause(
                    &header.name,
                    header.name_span,
                    ComparisonPlacement::Inline,
                )?);
                self.newlines();
            }
        }
        if !comparisons.is_empty() && !matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
            return Err(self.grammar(diagnostics::Grammar::ComparisonFinal));
        }
        let end = self.expect(Kind::Dedent)?.span;
        Ok((
            VariantDeclaration {
                closed_span: header.closed_span,
                generics: header.generics,
                name: header.name,
                name_span: header.name_span,
                span: joined(header.start, end),
                cases,
            },
            comparisons,
        ))
    }
    pub(super) fn capital_word(&mut self) -> Result<(String, Span), Diagnostic> {
        let token = self.bump();
        if let Kind::Word(name) = token.kind
            && records::capital(&name)
        {
            if name.len() > MAX_RECORD_NAME {
                return Err(self.limit("type-or-case-name bytes", MAX_RECORD_NAME, name.len()));
            }
            return Ok((name, token.span));
        }
        Err(self.grammar_at(
            diagnostics::Grammar::CapitalName,
            token.span,
            "E_PARSE",
            "R013",
        ))
    }
    pub(super) fn constructor_path(
        &mut self,
        first: String,
        start: Span,
    ) -> Result<(String, Span), Diagnostic> {
        let mut name = first;
        let mut end = start;
        let mut components = 1;
        while self.symbol('.')
            && self
                .tokens
                .get(self.pos + 1)
                .is_some_and(|t| matches!(&t.kind, Kind::Word(w) if records::capital(w)))
        {
            let dot = self.bump();
            let (part, part_span) = self.capital_word()?;
            if end.range().end != dot.span.range().start
                || dot.span.range().end != part_span.range().start
            {
                return Err(self.grammar_at(
                    diagnostics::Grammar::PathAdjacency,
                    dot.span,
                    "E_PARSE",
                    "R008",
                ));
            }
            components += 1;
            if components > 128 {
                return Err(self.limit("qualified-path components", 128, components));
            }
            name.push('.');
            name.push_str(&part);
            end = part_span;
        }
        Ok((name, joined(start, end)))
    }
    pub(super) fn constructor_expression(
        &mut self,
        first: String,
        start: Span,
        min: u8,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        let (name, name_span) = self.constructor_path(first, start)?;
        if self.symbol('{') {
            return self.record_value(name, name_span, nesting);
        }
        let payload = if self.word("with") {
            if min != 0 {
                return Err(self.grammar_at(
                    diagnostics::Grammar::ConstructorOperand,
                    name_span,
                    "E_PARSE",
                    "R007",
                ));
            }
            self.bump();
            Some(self.expr(0, nesting + 1)?)
        } else {
            // `imperfect Issue.Case with issue`: a value right after a case lacks its `with`.
            let value_follows = match &self.current().kind {
                Kind::Word(word) => {
                    records::capital(word)
                        || !matches!(
                            word.as_str(),
                            "then"
                                | "is"
                                | "and"
                                | "or"
                                | "otherwise"
                                | "plus"
                                | "minus"
                                | "times"
                                | "divided"
                                | "with"
                                | "satisfies"
                                | "must"
                                | "should"
                                | "where"
                                | "as"
                                | "of"
                                | "be"
                                | "because"
                                | "not"
                                | "to"
                                | "at"
                                | "from"
                                | "in"
                                | "by"
                                | "for"
                        )
                }
                Kind::String(_) | Kind::Template(_) | Kind::Integer(_) | Kind::Number(_) => true,
                Kind::Symbol('(') | Kind::Symbol('[') => true,
                _ => false,
            };
            if value_follows {
                return Err(self.grammar_at(
                    if name == "imperfect" {
                        diagnostics::Grammar::ImperfectWith
                    } else {
                        diagnostics::Grammar::ConstructorWith
                    },
                    joined(name_span, self.current().span),
                    "E_PARSE",
                    "R013",
                ));
            }
            None
        };
        let depth = payload.as_ref().map_or(1, |e| e.depth + 1);
        if depth >= MAX_DEPTH {
            return Err(self.limit("variant expression levels", MAX_DEPTH - 1, depth));
        }
        let span = payload
            .as_ref()
            .map_or(name_span, |p| joined(name_span, p.span));
        Ok(Expr {
            kind: ExprKind::Constructor(Box::new(ConstructorExpr {
                name,
                name_span,
                payload,
            })),
            span,
            depth,
            operator: None,
        })
    }
    pub(super) fn constructor_pattern(
        &mut self,
        name: String,
        span: Span,
        start: Span,
        depth: usize,
    ) -> Result<Pattern, Diagnostic> {
        let (name, name_span) = self.constructor_path(name, span)?;
        let payload = if self.word("with") {
            self.bump();
            Some(Box::new(self.nested_pattern(depth + 1)?))
        } else {
            None
        };
        let end = payload.as_ref().map_or(name_span, |p| p.span);
        Ok(Pattern {
            kind: PatternKind::Constructor(ConstructorPattern {
                name,
                name_span,
                payload,
            }),
            span: joined(start, end),
        })
    }
}
