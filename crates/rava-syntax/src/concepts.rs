//! Source representation modifiers and owner-selected comparison clauses.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonCapability {
    Equality,
    Order,
}

#[derive(Clone, Debug)]
pub enum ComparisonPlacement {
    Inline,
    Standalone,
    Grouped { header_span: Span, block_span: Span },
}

#[derive(Clone, Debug)]
pub struct TypeComparison {
    pub target: String,
    pub target_span: Span,
    pub capability: ComparisonCapability,
    pub capability_span: Span,
    pub key: String,
    pub key_span: Span,
    pub clause_span: Span,
    pub span: Span,
    pub placement: ComparisonPlacement,
}

pub(super) struct NominalHeader {
    pub start: Span,
    pub closed_span: Option<Span>,
    pub name: String,
    pub name_span: Span,
    pub generics: Vec<TypeParameter>,
}

pub(super) enum ParsedNominal {
    Record(RecordDeclaration),
    Variant(VariantDeclaration),
}

impl Parser {
    pub(super) fn nominal_start(&self) -> bool {
        self.word("type") || self.word("closed") && self.following_word("type")
    }

    pub(super) fn following_word(&self, word: &str) -> bool {
        self.tokens
            .get(self.pos + 1)
            .is_some_and(|token| matches!(&token.kind, Kind::Word(found) if found == word))
    }

    pub(super) fn comparison_start(&self) -> bool {
        matches!(&self.current().kind, Kind::Word(name) if records::capital(name))
            && self.following_word("supports")
    }

    pub(super) fn comparison_group_start(&self) -> bool {
        self.word("for")
            && self.tokens.get(self.pos + 1).is_some_and(
                |token| matches!(&token.kind, Kind::Word(name) if records::capital(name)),
            )
    }

    pub(super) fn inline_comparison_start(&self) -> bool {
        self.word("supports") && (self.following_word("equality") || self.following_word("order"))
    }

    pub(super) fn nominal_declaration(
        &mut self,
    ) -> Result<(ParsedNominal, Vec<TypeComparison>), Diagnostic> {
        let start = self.current().span;
        let closed_span = self.word("closed").then(|| self.bump().span);
        self.expect_word("type")?;
        let (name, name_span) = self.capital_word()?;
        let generics = self.generic_parameters()?;
        let header = NominalHeader {
            start,
            closed_span,
            name,
            name_span,
            generics,
        };
        if self.word("has") {
            self.record_declaration(header)
                .map(|(record, clauses)| (ParsedNominal::Record(record), clauses))
        } else {
            self.variant_declaration(header)
                .map(|(variant, clauses)| (ParsedNominal::Variant(variant), clauses))
        }
    }

    pub(super) fn comparison_clause(
        &mut self,
        target: &str,
        target_span: Span,
        placement: ComparisonPlacement,
    ) -> Result<TypeComparison, Diagnostic> {
        let start = self.expect_word("supports")?.span;
        let capability = if self.word("equality") {
            ComparisonCapability::Equality
        } else if self.word("order") {
            ComparisonCapability::Order
        } else {
            return Err(self.grammar(diagnostics::Grammar::ComparisonCapability));
        };
        let capability_span = self.bump().span;
        self.expect_word("using")?;
        self.expect_word("function")?;
        if matches!(
            self.current().kind,
            Kind::Newline | Kind::Dedent | Kind::Eof
        ) {
            return Err(self.grammar(diagnostics::Grammar::ComparisonKey));
        }
        let (key, key_span) = self.phrase(true)?;
        self.expect(Kind::Newline)?;
        let clause_span = joined(start, key_span);
        let span = if matches!(placement, ComparisonPlacement::Standalone) {
            joined(target_span, key_span)
        } else {
            clause_span
        };
        Ok(TypeComparison {
            target: target.into(),
            target_span,
            capability,
            capability_span,
            key,
            key_span,
            clause_span,
            span,
            placement,
        })
    }

    pub(super) fn standalone_comparison(&mut self) -> Result<TypeComparison, Diagnostic> {
        let (target, target_span) = self.capital_word()?;
        self.comparison_clause(&target, target_span, ComparisonPlacement::Standalone)
    }

    pub(super) fn grouped_comparisons(&mut self) -> Result<Vec<TypeComparison>, Diagnostic> {
        let start = self.expect_word("for")?.span;
        let (target, target_span) = self.capital_word()?;
        let header_span = joined(start, target_span);
        self.expect(Kind::Newline)?;
        self.newlines();
        self.expect(Kind::Indent)?;
        self.newlines();
        let mut clauses = Vec::new();
        loop {
            clauses.push(self.comparison_clause(
                &target,
                target_span,
                ComparisonPlacement::Grouped {
                    header_span,
                    block_span: header_span,
                },
            )?);
            self.newlines();
            if matches!(self.current().kind, Kind::Dedent | Kind::Eof) {
                break;
            }
        }
        let end = self.expect(Kind::Dedent)?.span;
        for clause in &mut clauses {
            clause.placement = ComparisonPlacement::Grouped {
                header_span,
                block_span: joined(start, end),
            };
        }
        Ok(clauses)
    }
}
