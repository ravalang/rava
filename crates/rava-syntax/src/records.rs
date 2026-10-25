//! Record declarations, field bindings, and postfix field access.
use super::*;
pub const MAX_RECORD_FIELDS: usize = 128;
pub const MAX_RECORD_NAME: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedType {
    pub name: String,
    pub span: Span,
}
#[derive(Clone, Debug)]
pub struct RecordDeclaration {
    pub closed_span: Option<Span>,
    pub generics: Vec<TypeParameter>,
    pub name: String,
    pub name_span: Span,
    pub span: Span,
    pub fields: Vec<RecordField>,
}
#[derive(Clone, Debug)]
pub struct RecordField {
    pub private_span: Option<Span>,
    pub name: String,
    pub span: Span,
    pub ty: Type,
}
#[derive(Clone, Debug)]
pub struct RecordExpr {
    pub name: String,
    pub name_span: Span,
    pub fields: Vec<Argument>,
}
#[derive(Clone, Debug)]
pub struct ProjectionExpr {
    pub value: Expr,
    pub field: String,
    pub field_span: Span,
}
#[derive(Clone, Debug)]
pub struct FieldPattern {
    pub field: String,
    pub field_span: Span,
    pub local: String,
    pub local_span: Span,
}

pub(super) fn capital(name: &str) -> bool {
    name.bytes().next().is_some_and(|c| c.is_ascii_uppercase())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
impl Parser {
    pub(super) fn subject_projection(&mut self, start: Span) -> Result<Expr, Diagnostic> {
        let (field, field_span) = self.record_field_name()?;
        let value = Expr {
            kind: ExprKind::Name("it".into()),
            span: start,
            depth: 1,
            operator: None,
        };
        Ok(Expr {
            kind: ExprKind::Projection(Box::new(ProjectionExpr {
                value,
                field,
                field_span,
            })),
            span: joined(start, field_span),
            depth: 2,
            operator: None,
        })
    }
    pub(super) fn record_declaration(
        &mut self,
        header: concepts::NominalHeader,
    ) -> Result<(RecordDeclaration, Vec<TypeComparison>), Diagnostic> {
        self.expect_word("has")?;
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut fields = Vec::new();
        let mut comparisons = Vec::new();
        while !matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
            if header.closed_span.is_some() && self.inline_comparison_start() {
                if fields.is_empty() {
                    return Err(self.grammar(diagnostics::Grammar::RecordField));
                }
                comparisons.push(self.comparison_clause(
                    &header.name,
                    header.name_span,
                    ComparisonPlacement::Inline,
                )?);
                self.newlines();
                continue;
            }
            if !comparisons.is_empty() {
                return Err(self.grammar(diagnostics::Grammar::ComparisonFinal));
            }
            if fields.len() >= MAX_RECORD_FIELDS {
                return Err(self.limit("record fields", MAX_RECORD_FIELDS, fields.len() + 1));
            }
            if fields.is_empty() {
                if self.word("and") {
                    self.recover(self.record_field_join(true))?;
                    self.bump();
                }
            } else if self.word("and") {
                self.bump();
            } else if !self.legacy_record_fields {
                self.recover(self.record_field_join(false))?;
            }
            let private_span = if self.word("private") && !self.following_word("of") {
                if header.closed_span.is_some() {
                    return Err(self.grammar(diagnostics::Grammar::ClosedMember));
                }
                Some(self.bump().span)
            } else {
                None
            };
            if self.word("public") && !self.following_word("of") {
                return Err(self.grammar(diagnostics::Grammar::PublicMember));
            }
            let (field, field_span) = self.record_field_name()?;
            if field.len() > MAX_RECORD_NAME {
                return Err(self.limit("field-name bytes", MAX_RECORD_NAME, field.len()));
            }
            self.expect_word("of")?;
            let ty = self.ty()?;
            self.expect(Kind::Newline)?;
            fields.push(RecordField {
                private_span,
                name: field,
                span: field_span,
                ty,
            });
            self.newlines();
        }
        if fields.is_empty() {
            return Err(self.grammar(diagnostics::Grammar::RecordField));
        }
        let end = self.expect(Kind::Dedent)?.span;
        Ok((
            RecordDeclaration {
                closed_span: header.closed_span,
                generics: header.generics,
                name: header.name,
                name_span: header.name_span,
                span: joined(header.start, end),
                fields,
            },
            comparisons,
        ))
    }
    pub(super) fn record_value(
        &mut self,
        name: String,
        start: Span,
        nesting: usize,
    ) -> Result<Expr, Diagnostic> {
        self.expect(Kind::Symbol('{'))?;
        let mut fields = Vec::new();
        let mut depth = 1;
        if !self.symbol('}') {
            loop {
                if fields.len() >= MAX_RECORD_FIELDS {
                    return Err(self.limit("record fields", MAX_RECORD_FIELDS, fields.len() + 1));
                }
                let (label, span) = self.record_field_name()?;
                self.expect(Kind::Symbol(':'))?;
                let value = self.expr(0, nesting + 1)?;
                depth = depth.max(value.depth + 1);
                fields.push(Argument { label, span, value });
                if !self.symbol(',') {
                    break;
                }
                self.bump();
                if self.symbol('}') {
                    break;
                }
            }
        }
        let end = self.expect(Kind::Symbol('}'))?.span;
        Ok(Expr {
            kind: ExprKind::Record(Box::new(RecordExpr {
                name,
                name_span: start,
                fields,
            })),
            span: joined(start, end),
            depth,
            operator: None,
        })
    }
    fn record_field_name(&mut self) -> Result<(String, Span), Diagnostic> {
        if self.word("perfect") || self.word("imperfect") {
            let token = self.bump();
            let Kind::Word(name) = token.kind else {
                unreachable!()
            };
            Ok((name, token.span))
        } else {
            self.ordinary()
        }
    }
    pub(super) fn projection(&mut self, mut value: Expr) -> Result<Expr, Diagnostic> {
        while self.symbol('.') || self.current().kind == Kind::Possessive {
            let token = self.bump();
            if token.kind == Kind::Possessive
                && matches!(&value.kind, ExprKind::Name(name) if name == "it")
            {
                return Err(self.grammar_at(
                    diagnostics::Grammar::SubjectProjection,
                    token.span,
                    "E_PARSE",
                    "R018",
                ));
            }
            let (field, field_span) = self.record_field_name()?;
            let depth = value.depth + 1;
            if depth >= MAX_DEPTH {
                return Err(self.limit("projection levels", MAX_DEPTH - 1, depth));
            }
            let span = joined(value.span, field_span);
            value = Expr {
                kind: ExprKind::Projection(Box::new(ProjectionExpr {
                    value,
                    field,
                    field_span,
                })),
                span,
                depth,
                operator: None,
            };
        }
        Ok(value)
    }
    pub(super) fn field_pattern(&mut self) -> Result<Pattern, Diagnostic> {
        let start = self.expect_word("has")?.span;
        if self.word("first") {
            self.bump();
            self.expect_word("as")?;
            let head = self.ordinary()?;
            self.expect_word("and")?;
            self.expect_word("rest")?;
            self.expect_word("as")?;
            let tail = self.ordinary()?;
            return Ok(Pattern {
                span: joined(start, tail.1),
                kind: PatternKind::Cons { head, tail },
            });
        }
        if !self.word("fields") {
            return Err(self.grammar(diagnostics::Grammar::FieldPattern));
        }
        self.bump();
        self.expect(Kind::Symbol('('))?;
        let mut fields = Vec::new();
        loop {
            if fields.len() >= MAX_RECORD_FIELDS {
                return Err(self.limit(
                    "record-pattern fields",
                    MAX_RECORD_FIELDS,
                    fields.len() + 1,
                ));
            }
            let (field, field_span) = self.record_field_name()?;
            self.expect_word("as")?;
            let (local, local_span) = self.ordinary()?;
            fields.push(FieldPattern {
                field,
                field_span,
                local,
                local_span,
            });
            if !self.symbol(',') {
                break;
            }
            self.bump();
        }
        let end = self.expect(Kind::Symbol(')'))?.span;
        Ok(Pattern {
            kind: PatternKind::Fields(fields),
            span: joined(start, end),
        })
    }
    pub(super) fn named_type(&mut self, nesting: usize) -> Result<Type, Diagnostic> {
        self.functional_type(nesting)
    }
}
