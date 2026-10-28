//! Resolution, static checking, and typed control-flow lowering.
#![forbid(unsafe_code)]
use rava_core::{
    self as core, BlockId, FunctionId, Operation, Register, Terminator, Type, VerifiedProgram,
};
use rava_source::{Diagnostic, SourceSnapshot, Span};
use rava_syntax::{Binary, Expr, ExprKind, Statement, Unary};
use std::collections::{BTreeMap, BTreeSet};

pub mod catalog;
mod concept_lowering;
mod control;
pub mod editor;
mod elaboration;
pub mod failures;
mod functional;
pub mod metadata;
pub mod package;
pub mod permissions;
mod records;
mod source_ownership;
pub mod standard;
mod standard_intrinsics;
mod variants;

#[cfg(test)]
#[path = "../../rava-source/test_support/configuration.rs"]
mod configuration_fixture;

fn issue(
    code: &'static str,
    rule: &'static str,
    message: impl Into<String>,
    span: Span,
) -> Diagnostic {
    Diagnostic::at(code, rule, message, span)
}
#[derive(Clone)]
struct Signature {
    parameters: Vec<core::Parameter>,
    result: Type,
    effects: u16,
}
struct PendingBlock {
    parameters: Vec<Register>,
    instructions: Vec<core::Instruction>,
    terminator: Option<Terminator>,
}
struct Lowerer<'a> {
    types: &'a records::Types,
    signatures: &'a [Signature],
    names: &'a BTreeMap<String, FunctionId>,
    signature: &'a Signature,
    registers: Vec<core::RegisterInfo>,
    blocks: Vec<PendingBlock>,
    current: BlockId,
    bindings: BTreeMap<String, Register>,
    in_guard: bool,
    repeats: Vec<control::RepeatTarget>,
    span: Span,
    /// Whether each function is the bundled library's, and whether this one is the program's own.
    library: &'a [bool],
    own: bool,
}
enum BranchValue<'a> {
    Expression(&'a Expr),
    Bool(bool, Span),
}
impl Lowerer<'_> {
    fn register(&mut self, ty: Type, span: Span) -> Result<Register, Diagnostic> {
        if self.registers.len() >= core::MAX_REGISTERS {
            return Err(elaboration::type_diagnostics::limit(
                "registers per function",
                core::MAX_REGISTERS,
                self.registers.len() + 1,
                "R068",
                span,
            ));
        }
        let r = Register(self.registers.len());
        self.registers.push(core::RegisterInfo {
            ty,
            span,
            name: None,
        });
        Ok(r)
    }
    fn emit(&mut self, operation: Operation, ty: Type, span: Span) -> Result<Register, Diagnostic> {
        let destination = self.register(ty, span)?;
        self.blocks[self.current.0]
            .instructions
            .push(core::Instruction {
                destination,
                operation,
                span,
            });
        Ok(destination)
    }
    fn block(&mut self) -> Result<BlockId, Diagnostic> {
        if self.blocks.len() >= core::MAX_BLOCKS {
            return Err(elaboration::type_diagnostics::limit(
                "blocks per function",
                core::MAX_BLOCKS,
                self.blocks.len() + 1,
                "R068",
                self.span,
            ));
        }
        let id = BlockId(self.blocks.len());
        self.blocks.push(PendingBlock {
            parameters: vec![],
            instructions: vec![],
            terminator: None,
        });
        Ok(id)
    }
    fn finish(&mut self, terminator: Terminator) {
        self.blocks[self.current.0].terminator = Some(terminator);
    }
    fn type_of(&self, r: Register) -> Type {
        self.registers[r.0].ty
    }
    fn call(
        &mut self,
        name: &str,
        arguments: &[rava_syntax::Argument],
        span: Span,
    ) -> Result<(FunctionId, Vec<Register>), Diagnostic> {
        if let Some(binding) = self.bindings.get(name) {
            return Err(crate::failures::lowered(
                crate::failures::Check::CallableBinding,
                "E_TYPE",
                "R016",
                format!(
                    "{name} resolves to {:?}, which is not callable",
                    self.type_of(*binding)
                ),
                span,
            ));
        }
        let function = self.names.get(name).copied().ok_or_else(|| {
            crate::failures::lowered(
                crate::failures::Check::FunctionExists,
                "E_SCOPE",
                "R016",
                format!("unknown function {name}"),
                span,
            )
        })?;
        let signature = &self.signatures[function.0];
        if signature.effects & !self.signature.effects != 0
            || (self.in_guard && signature.effects != 0)
        {
            return Err(crate::failures::lowered(
                crate::failures::Check::CallEffects,
                "E_EFFECT",
                "R053",
                format!("call to {name} exceeds the effects permitted in this context"),
                span,
            ));
        }
        let mut slots = vec![None; signature.parameters.len()];
        for argument in arguments {
            let index = signature
                .parameters
                .iter()
                .position(|p| p.label == argument.label)
                .ok_or_else(|| {
                    crate::failures::lowered(
                        crate::failures::Check::CallLabelExists,
                        "E_LABEL",
                        "R016",
                        format!("unknown argument label {} for {name}", argument.label),
                        argument.span,
                    )
                })?;
            if slots[index].is_some() {
                return Err(crate::failures::lowered(
                    crate::failures::Check::UniqueCallLabel,
                    "E_LABEL",
                    "R016",
                    format!("duplicate argument label {}", argument.label),
                    argument.span,
                ));
            }
            let value = self.expr(&argument.value)?;
            self.require(
                signature.parameters[index].ty,
                self.type_of(value),
                argument.value.span,
            )?;
            slots[index] = Some(value);
        }
        let mut ordered = Vec::new();
        for (slot, parameter) in slots.into_iter().zip(&signature.parameters) {
            ordered.push(slot.ok_or_else(|| {
                crate::failures::lowered(
                    crate::failures::Check::CompleteCallLabels,
                    "E_LABEL",
                    "R016",
                    format!("missing argument label {} for {name}", parameter.label),
                    span,
                )
            })?);
        }
        Ok((function, ordered))
    }
    fn primitive_call(
        &mut self,
        name: &str,
        arguments: &[rava_syntax::Argument],
        span: Span,
    ) -> Result<Register, Diagnostic> {
        if self.bindings.contains_key(name) {
            return Err(crate::failures::lowered(
                crate::failures::Check::CallablePrimitiveBinding,
                "E_TYPE",
                "R016",
                "local scalar value is not callable",
                span,
            ));
        }
        let signature = core::primitive(name).expect("resolved primitive");
        let mut slots = vec![None; signature.parameters.len()];
        for argument in arguments {
            let index = signature
                .parameters
                .iter()
                .position(|p| p.0 == argument.label)
                .ok_or_else(|| {
                    crate::failures::lowered(
                        crate::failures::Check::PrimitiveLabelExists,
                        "E_LABEL",
                        "R016",
                        format!("unknown argument label {} for {name}", argument.label),
                        argument.span,
                    )
                })?;
            if slots[index].is_some() {
                return Err(crate::failures::lowered(
                    crate::failures::Check::UniquePrimitiveLabel,
                    "E_LABEL",
                    "R016",
                    format!("duplicate argument label {}", argument.label),
                    argument.span,
                ));
            }
            let value = self.expr(&argument.value)?;
            self.require(
                signature.parameters[index].1,
                self.type_of(value),
                argument.value.span,
            )?;
            slots[index] = Some(value);
        }
        let mut values = Vec::new();
        for (value, parameter) in slots.into_iter().zip(signature.parameters) {
            values.push(value.ok_or_else(|| {
                crate::failures::lowered(
                    crate::failures::Check::CompletePrimitiveLabels,
                    "E_LABEL",
                    "R016",
                    format!("missing argument label {} for {name}", parameter.0),
                    span,
                )
            })?);
        }
        let operation = match signature.primitive {
            core::Primitive::AsNumber => Operation::AsNumber(values[0]),
            core::Primitive::Concatenate => Operation::Concatenate(values[0], values[1]),
        };
        self.emit(operation, signature.result, span)
    }
    fn branch_value(&mut self, value: BranchValue<'_>) -> Result<Register, Diagnostic> {
        match value {
            BranchValue::Expression(e) => self.expr(e),
            BranchValue::Bool(b, s) => self.emit(Operation::Bool(b), Type::Bool, s),
        }
    }
    fn choose(
        &mut self,
        condition: Register,
        condition_span: Span,
        yes: BranchValue<'_>,
        no: BranchValue<'_>,
        span: Span,
    ) -> Result<Register, Diagnostic> {
        self.require(Type::Bool, self.type_of(condition), condition_span)?;
        let no_span = match &no {
            BranchValue::Expression(e) => e.span,
            BranchValue::Bool(_, span) => *span,
        };
        let yes_block = self.block()?;
        let no_block = self.block()?;
        let join = self.block()?;
        self.finish(Terminator::Branch {
            condition,
            yes: yes_block,
            no: no_block,
        });
        self.current = yes_block;
        let a = self.branch_value(yes)?;
        self.finish(Terminator::Jump {
            target: join,
            arguments: vec![a],
        });
        self.current = no_block;
        let b = self.branch_value(no)?;
        self.require(self.type_of(a), self.type_of(b), no_span)?;
        self.finish(Terminator::Jump {
            target: join,
            arguments: vec![b],
        });
        self.current = join;
        let result = self.register(self.type_of(a), span)?;
        self.blocks[join.0].parameters.push(result);
        Ok(result)
    }
    fn expr(&mut self, e: &Expr) -> Result<Register, Diagnostic> {
        match &e.kind {
            ExprKind::Missing(_) => Err(crate::failures::lowered(
                crate::failures::Check::CompleteExpression,
                "E_PARSE",
                "R007",
                "An expression is needed here.",
                e.span,
            )),
            ExprKind::Deferred(literal) => Err(crate::failures::lowered(
                crate::failures::Check::NormalizedLiteral,
                "E_UNAVAILABLE",
                "R003",
                format!("{} requires M{:02}", literal.kind, literal.milestone),
                e.span,
            )),
            ExprKind::Narrative(_) => Err(crate::failures::internal(
                crate::failures::Check::NarrativeExpressionRequiresElaboration,
                "R068",
                e.span,
            )),
            ExprKind::Constructor(constructor) => self.construct_variant(constructor, e.span),
            ExprKind::Record(record) => self.record_value(record, e.span),
            ExprKind::Projection(projection) => self.project(projection),
            ExprKind::String(value) => {
                self.emit(Operation::String(value.clone()), Type::String, e.span)
            }
            ExprKind::Pipeline { .. }
            | ExprKind::Match { .. }
            | ExprKind::Repeat(_)
            | ExprKind::CoreBlock { .. } => self.value(e)?.ok_or_else(|| {
                crate::failures::internal(
                    crate::failures::Check::ATerminatingBlockWasUsedAsAnOperand,
                    "R020",
                    e.span,
                )
            }),
            ExprKind::CoreList(list) => self.list_literal(list, e.span),
            ExprKind::Intrinsic(intrinsic) => self.intrinsic(intrinsic, e.span),
            ExprKind::List(_)
            | ExprKind::Pair(..)
            | ExprKind::Lambda(_)
            | ExprKind::FunctionRef { .. }
            | ExprKind::Propagate(_)
            | ExprKind::Extract(_) => Err(crate::failures::internal(
                crate::failures::Check::FunctionalSyntaxRequiresElaboration,
                "R068",
                e.span,
            )),
            ExprKind::Integer(raw) => {
                let raw = raw.replace('_', "");
                let (digits, radix) = raw
                    .strip_prefix("0x")
                    .map_or((raw.as_str(), 10), |d| (d, 16));
                self.emit(
                    Operation::Integer {
                        radix,
                        digits: digits.into(),
                    },
                    Type::Int,
                    e.span,
                )
            }
            ExprKind::Number(raw) => {
                let (numerator, denominator) = decimal_parts(raw, e.span)?;
                self.emit(
                    Operation::Number {
                        numerator,
                        denominator,
                    },
                    Type::Number,
                    e.span,
                )
            }
            ExprKind::Bool(b) => self.emit(Operation::Bool(*b), Type::Bool, e.span),
            ExprKind::Unit => self.emit(Operation::Unit, Type::Unit, e.span),
            ExprKind::Name(name) => self.bindings.get(name).copied().ok_or_else(|| {
                crate::failures::lowered(
                    crate::failures::Check::BoundName,
                    if name == "it" { "E_SUBJECT" } else { "E_SCOPE" },
                    "R018",
                    format!("unbound name {name}"),
                    e.span,
                )
            }),
            ExprKind::Unary(op, inner) => {
                let value = self.expr(inner)?;
                let operand_type = self.type_of(value);
                if *op == Unary::Not {
                    self.require(Type::Bool, operand_type, inner.span)?;
                } else {
                    require_numeric(operand_type, inner.span)?;
                }
                match op {
                    Unary::Plus => Ok(value),
                    Unary::Negate => self.emit(Operation::Negate(value), operand_type, e.span),
                    Unary::Not => self.emit(Operation::Not(value), Type::Bool, e.span),
                }
            }
            ExprKind::Binary(Binary::And, left, right) => {
                let condition = self.expr(left)?;
                let result = self.choose(
                    condition,
                    left.span,
                    BranchValue::Expression(right),
                    BranchValue::Bool(false, e.span),
                    e.span,
                )?;
                self.require(Type::Bool, self.type_of(result), right.span)?;
                Ok(result)
            }
            ExprKind::Binary(Binary::Or, left, right) => {
                let condition = self.expr(left)?;
                let result = self.choose(
                    condition,
                    left.span,
                    BranchValue::Bool(true, e.span),
                    BranchValue::Expression(right),
                    e.span,
                )?;
                self.require(Type::Bool, self.type_of(result), right.span)?;
                Ok(result)
            }
            ExprKind::Binary(op, left, right) => {
                let a = self.expr(left)?;
                let b = self.expr(right)?;
                let at = self.type_of(a);
                let bt = self.type_of(b);
                self.require(at, bt, right.span)?;
                let (operation, result) = match op {
                    Binary::Divide => {
                        return Err(crate::failures::internal(
                            crate::failures::Check::DivisionRequiresOutcomeElaboration,
                            "R010",
                            e.span,
                        ));
                    }
                    // `+` joins two Strings.
                    Binary::Add if at == Type::String => (Operation::Concatenate(a, b), at),
                    Binary::Add | Binary::Subtract | Binary::Multiply => {
                        require_numeric(at, left.span)?;
                        (
                            match op {
                                Binary::Add => Operation::Add(a, b),
                                Binary::Subtract => Operation::Subtract(a, b),
                                _ => Operation::Multiply(a, b),
                            },
                            at,
                        )
                    }
                    _ => {
                        if !matches!(op, Binary::Equal | Binary::Unequal)
                            && !self.types.supports_order(at)
                        {
                            return Err(crate::failures::lowered(
                                crate::failures::Check::OrderedOperands,
                                "E_TYPE",
                                "R015",
                                "ordered comparison requires Int, Number, or String",
                                left.span,
                            ));
                        }
                        let comparison = match op {
                            Binary::Equal => core::Comparison::Equal,
                            Binary::Unequal => core::Comparison::Unequal,
                            Binary::Less => core::Comparison::Less,
                            Binary::LessEqual => core::Comparison::LessEqual,
                            Binary::Greater => core::Comparison::Greater,
                            Binary::GreaterEqual => core::Comparison::GreaterEqual,
                            _ => unreachable!("Boolean operations lowered separately"),
                        };
                        (Operation::Compare(comparison, a, b), Type::Bool)
                    }
                };
                self.emit(operation, result, e.span)
            }
            ExprKind::Call {
                name, arguments, ..
            } if core::primitive(name).is_some() => self.primitive_call(name, arguments, e.span),
            ExprKind::Call {
                name, arguments, ..
            } => {
                let (function, arguments) = self.call(name, arguments, e.span)?;
                self.emit(
                    Operation::Call {
                        function,
                        arguments,
                    },
                    self.signatures[function.0].result,
                    e.span,
                )
            }
            ExprKind::Conditional { condition, yes, no } => {
                let condition_span = condition.span;
                let condition = self.expr(condition)?;
                self.choose(
                    condition,
                    condition_span,
                    BranchValue::Expression(yes),
                    BranchValue::Expression(no),
                    e.span,
                )
            }
        }
    }
    fn returning(&mut self, e: &Expr) -> Result<(), Diagnostic> {
        match &e.kind {
            ExprKind::CoreBlock { statements, result } => {
                self.functional_block(statements, result, true)?;
            }
            ExprKind::Repeat(repeat) => {
                self.repetition(
                    &repeat.state,
                    repeat.state_span,
                    &repeat.initial,
                    &repeat.statements,
                    true,
                )?;
            }
            ExprKind::Match { subject, arms } => {
                self.matching(subject, arms, e.span, control::MatchMode::Function)?;
            }
            ExprKind::Pipeline {
                initial,
                stages,
                result,
            } => {
                self.pipeline(initial, stages, result, true)?;
            }
            ExprKind::Call {
                name, arguments, ..
            } if core::primitive(name).is_none() => {
                let (function, arguments) = self.call(name, arguments, e.span)?;
                self.require(
                    self.signature.result,
                    self.signatures[function.0].result,
                    e.span,
                )?;
                if self.own && self.library.get(function.0).copied().unwrap_or(false) {
                    let value = self.emit(
                        Operation::Call {
                            function,
                            arguments,
                        },
                        self.signatures[function.0].result,
                        e.span,
                    )?;
                    self.finish(Terminator::Return(value));
                } else {
                    self.finish(Terminator::TailCall {
                        function,
                        arguments,
                    });
                }
            }
            ExprKind::Binary(op @ (Binary::And | Binary::Or), left, right) => {
                self.require(Type::Bool, self.signature.result, e.span)?;
                let condition = self.expr(left)?;
                self.require(Type::Bool, self.type_of(condition), left.span)?;
                let rhs = self.block()?;
                let short = self.block()?;
                let (yes, no) = if *op == Binary::And {
                    (rhs, short)
                } else {
                    (short, rhs)
                };
                self.finish(Terminator::Branch { condition, yes, no });
                self.current = rhs;
                self.returning(right)?;
                self.current = short;
                let value = self.emit(Operation::Bool(*op == Binary::Or), Type::Bool, e.span)?;
                self.finish(Terminator::Return(value));
            }
            ExprKind::Conditional { condition, yes, no } => {
                let condition_register = self.expr(condition)?;
                self.require(Type::Bool, self.type_of(condition_register), condition.span)?;
                let yes_block = self.block()?;
                let no_block = self.block()?;
                self.finish(Terminator::Branch {
                    condition: condition_register,
                    yes: yes_block,
                    no: no_block,
                });
                self.current = yes_block;
                self.returning(yes)?;
                self.current = no_block;
                self.returning(no)?;
            }
            _ => {
                let result = self.expr(e)?;
                self.require(self.signature.result, self.type_of(result), e.span)?;
                self.finish(Terminator::Return(result));
            }
        }
        Ok(())
    }
}

pub fn compile(source: &SourceSnapshot) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    compile_with_context(source, &standard::StandardContext::capture())
        .map_err(|error| error.diagnostics)
}

/// Current-revision analysis of complete or damaged source. Partial bindings
/// carry their status explicitly and cannot be used to construct verified core.
#[derive(Debug)]
pub struct AnalysisReport {
    pub diagnostics: Vec<Diagnostic>,
    pub bindings: Vec<(Span, String, rava_source::diagnostic::Knowledge)>,
}
pub fn analyze(source: &SourceSnapshot) -> AnalysisReport {
    let strict = rava_syntax::parse_recovering(source);
    let module = if strict.complete().is_some() {
        strict.module.clone()
    } else {
        rava_syntax::parse_for_editor(source).module
    };
    let (mut semantic, bindings) = elaboration::diagnostics::analyze(module.clone());
    let mut diagnostics = strict.diagnostics;
    diagnostics.retain(|d| {
        !semantic.iter().any(|s| {
            s.explanation
                .as_ref()
                .is_some_and(|e| e.reason == rava_source::diagnostic::Reason::MissingExpression)
                && d.labels.first().map(|l| l.span) == s.labels.first().map(|l| l.span)
        })
    });
    drop_missing_returns_beside_syntax(&mut semantic, &diagnostics);
    diagnostics.extend(semantic);
    if diagnostics.is_empty()
        && let Err(errors) = compile_module(source, module, &[])
    {
        diagnostics = errors;
    }

    AnalysisReport {
        diagnostics: finish_diagnostics(&[source], diagnostics),
        bindings,
    }
}

/// A function whose body has a syntax error may only look as if it can reach its end without
/// returning: recovery dropped the rest of the body. That report is removed.
pub(crate) fn drop_missing_returns_beside_syntax(
    semantic: &mut Vec<Diagnostic>,
    syntax: &[Diagnostic],
) {
    semantic.retain(|d| {
        d.code != "E_MISSING_RETURN"
            || !syntax
                .iter()
                .any(|parse| match (d.labels.first(), parse.labels.first()) {
                    (Some(d), Some(p)) => {
                        d.span.file() == p.span.file()
                            && d.span.range().contains(&p.span.range().start)
                    }
                    _ => false,
                })
    });
}

fn finish_diagnostics(
    sources: &[&SourceSnapshot],
    diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    finish_diagnostics_using(
        sources,
        diagnostics,
        |_, _, module, syntax, changed, remaining| {
            elaboration::diagnostics::trial(module, syntax, changed, remaining)
        },
    )
}
fn finish_diagnostics_using(
    sources: &[&SourceSnapshot],
    mut diagnostics: Vec<Diagnostic>,
    mut trial: impl FnMut(
        &SourceSnapshot,
        &std::sync::Arc<SourceSnapshot>,
        rava_syntax::Module,
        &[Diagnostic],
        Span,
        &mut usize,
    ) -> elaboration::diagnostics::Trial,
) -> Vec<Diagnostic> {
    let spent = diagnostics
        .iter()
        .filter_map(|d| d.explanation.as_ref())
        .fold(0usize, |sum, e| sum.saturating_add(e.assistance_work));
    let mut remaining = 50_000usize.saturating_sub(spent);
    for diagnostic in &mut diagnostics {
        if let Some(explanation) = &mut diagnostic.explanation {
            explanation.validation_sources =
                sources.iter().map(|s| s.span(0..0).unwrap()).collect();
            explanation.proposals.retain_mut(|proposal| {
                use elaboration::diagnostics::Trial;
                use rava_source::diagnostic::{ProposalKind, ValidationResult, ValidationScope};
                if proposal.kind == ProposalKind::Template {
                    return true;
                }
                let Some(edit) = proposal.edits.first() else {
                    return true;
                };
                let Some(source) = sources
                    .iter()
                    .find(|s| s.file() == edit.span.file() && s.revision() == edit.span.revision())
                else {
                    return !proposal.needs_ownership_check;
                };
                if edit.span.range().is_empty()
                    && edit.span.range().start > 0
                    && edit.replacement.contains('\n')
                    && !source.text()[..edit.span.range().start].ends_with('\n')
                {
                    proposal.edits[0].replacement.insert(0, '\n');
                }
                let edit = &proposal.edits[0];
                if proposal.edits.iter().any(|e| {
                    e.span.file() != source.file()
                        || e.span.revision() != source.revision()
                        || source.slice(e.span).is_err()
                }) {
                    return false;
                }
                // Charge copying, both possible parses, snapshots and each edit before
                // allocating a speculative source. One byte visit is one work unit.
                let source_work = source.text().len().saturating_mul(6 + proposal.edits.len());
                let replacement_work = proposal.edits.iter().fold(0usize, |n, e| {
                    n.saturating_add(e.replacement.len().saturating_mul(6))
                });
                let cost = source_work.saturating_add(replacement_work).max(1);
                if cost >= remaining {
                    explanation.assistance_work += remaining;
                    remaining = 0;
                    proposal.validation =
                        Some((ValidationScope::Constraint, ValidationResult::Incomplete));
                    return !proposal.needs_ownership_check;
                }
                remaining -= cost;
                explanation.assistance_work += cost;
                let mut text = source.text().to_owned();
                let mut edits: Vec<_> = proposal.edits.iter().collect();
                edits.sort_by_key(|e| std::cmp::Reverse(e.span.range().start));
                let mut last = text.len();
                for edit in edits {
                    if edit.span.range().end > last {
                        return false;
                    }
                    text.replace_range(edit.span.range(), &edit.replacement);
                    last = edit.span.range().start;
                }
                let mut store = rava_source::SourceStore::default();
                let Ok(patched) = store.add(
                    source.name(),
                    text.as_bytes(),
                    rava_source::SourceLimit::default(),
                ) else {
                    return false;
                };
                let mut parsed = rava_syntax::parse_recovering(&patched);
                if !parsed.diagnostics.is_empty() {
                    parsed.module = rava_syntax::parse_for_editor(&patched).module;
                }
                let changed = patched
                    .span(edit.span.range().start..edit.span.range().start + edit.replacement.len())
                    .unwrap();
                let trial_work = remaining;
                let trial = trial(
                    source,
                    &patched,
                    parsed.module,
                    &parsed.diagnostics,
                    changed,
                    &mut remaining,
                );
                explanation.assistance_work += trial_work.saturating_sub(remaining);
                match trial {
                    Trial::Checked => {
                        proposal.validation =
                            Some((ValidationScope::EnclosingBody, ValidationResult::Checked));
                        true
                    }
                    Trial::Rejected => false,
                    _ => {
                        proposal.validation =
                            Some((ValidationScope::Constraint, ValidationResult::Incomplete));
                        !proposal.needs_ownership_check
                    }
                }
            });
            explanation.assistance_truncated |= remaining == 0;
            explanation.proposals.truncate(3);
            for proposal in &mut explanation.proposals {
                if !proposal.preview.is_empty() {
                    continue;
                }
                if let Some(edit) = proposal.edits.first()
                    && let Some(source) = sources.iter().find(|s| {
                        s.file() == edit.span.file() && s.revision() == edit.span.revision()
                    })
                    && let Ok(position) = source.position(edit.span.range().start)
                    && let Some(line) = source.line_text(position.line)
                {
                    let start = position.byte_column - 1;
                    let end = start + edit.span.range().len();
                    if end <= line.len()
                        && line.is_char_boundary(start)
                        && line.is_char_boundary(end)
                    {
                        let preview =
                            format!("{}{}{}", &line[..start], edit.replacement, &line[end..]);
                        let indent = preview.len() - preview.trim_start().len();
                        let changed = start.saturating_sub(indent);
                        proposal.preview_changes =
                            std::iter::once(changed..changed + edit.replacement.len()).collect();
                        proposal.preview = preview.trim().into();
                    }
                }
            }
        }
        elaboration::diagnostics::refresh_headline(diagnostic);
    }
    diagnostics.truncate(rava_syntax::MAX_DIAGNOSTICS);
    diagnostics
}
/// Compile a successfully parsed module whose spans belong to `source`.
/// Editor caches retain the parser's immutable snapshot alongside this module.
pub fn compile_parsed(
    source: &SourceSnapshot,
    module: rava_syntax::CompleteModule,
) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    if !module.belongs_to(source) {
        let span = module.module().tokens.first().map(|t| t.span);
        let mut diagnostic = failures::diagnostic(failures::Check::ParsedSnapshot, "R071", span);
        if let Some(e) = &mut diagnostic.explanation
            && let Some(rava_source::diagnostic::Fact {
                value:
                    rava_source::diagnostic::FactValue::Invariant {
                        expected, observed, ..
                    },
                ..
            }) = e.facts.get_mut(1)
        {
            *expected = Some(format!(
                "{:?} revision {:?}",
                source.file(),
                source.revision()
            ));
            *observed = span.map(|s| format!("{:?} revision {:?}", s.file(), s.revision()));
        }

        return Err(vec![diagnostic]);
    }
    let module = module.into_module();
    if !module.imports.is_empty() {
        return compile_with_context(source, &standard::StandardContext::capture())
            .map_err(|error| error.diagnostics);
    }
    compile_module(source, module, &[]).map_err(|d| finish_diagnostics(&[source], d))
}
/// Compile using one explicit library selection, retaining all original inputs
/// if loading or checking reports a diagnostic in an imported module.
pub fn compile_with_context(
    source: &SourceSnapshot,
    context: &standard::StandardContext,
) -> Result<VerifiedProgram, package::PackageError> {
    // Keep the existing single-file path when no imports require a graph. In
    // particular, an unused or unavailable library installation is immaterial.
    let parsed = rava_syntax::parse_recovering(source);
    if parsed.module.imports.is_empty() {
        let checked = match parsed.complete() {
            Some(module) => {
                compile_module_for(context.profile(), source, module.module().clone(), &[])
                    .map_err(|diagnostics| finish_diagnostics(&[source], diagnostics))
            }
            None => Err(analyze(source).diagnostics),
        };
        return checked.map_err(|diagnostics| package::PackageError {
            diagnostics,
            sources: vec![std::sync::Arc::new(source.clone())],
        });
    }
    let package =
        package::Package::standalone_with_context(std::sync::Arc::new(source.clone()), context)?;
    package
        .compile(None)
        .map_err(|diagnostics| package::PackageError {
            diagnostics,
            sources: package.sources(),
        })
}
fn compile_module(
    source: &SourceSnapshot,
    module: rava_syntax::Module,
    sources: &[std::sync::Arc<SourceSnapshot>],
) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    compile_module_for(core::LanguageProfile::CURRENT, source, module, sources)
}
fn compile_module_for(
    profile: core::LanguageProfile,
    source: &SourceSnapshot,
    module: rava_syntax::Module,
    sources: &[std::sync::Arc<SourceSnapshot>],
) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    let mut calls = standalone_calls(source, &module);
    calls.profile = profile;
    compile_module_with_standard(source, module, sources, &calls, &[])
}
fn standalone_calls(
    source: &SourceSnapshot,
    module: &rava_syntax::Module,
) -> standard_intrinsics::Calls {
    // Direct compilation retains the same original declaration identities as
    // the standalone linker, without discovering an unused library installation.
    use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};
    let identity = ModuleIdentity::Standalone {
        domain: module.domain.clone(),
    };
    let mut calls = standard_intrinsics::Calls {
        source_ownership: Some(source_ownership::check(vec![source_ownership::collect(
            std::sync::Arc::new(source.clone()),
            module,
            identity.clone(),
        )])),
        ..Default::default()
    };
    for (name, kind) in module
        .records
        .iter()
        .map(|d| (&d.name, SymbolKind::Record))
        .chain(
            module
                .variants
                .iter()
                .map(|d| (&d.name, SymbolKind::Variant)),
        )
        .chain(module.aliases.iter().map(|d| (&d.name, SymbolKind::Alias)))
    {
        calls.declarations.insert(
            name.clone(),
            standard_intrinsics::DeclarationOrigin {
                key: SymbolKey {
                    module: identity.clone(),
                    kind,
                    name: vec![name.clone()],
                },
                public: module.public.contains(&format!("type:{name}")),
            },
        );
    }
    for (name, kind, category) in module
        .functions
        .iter()
        .map(|declaration| (&declaration.name, SymbolKind::Function, "value"))
        .chain(
            module
                .rules
                .iter()
                .map(|declaration| (&declaration.name, SymbolKind::Rule, "rule")),
        )
        .chain(
            module
                .nouns
                .iter()
                .map(|declaration| (&declaration.name, SymbolKind::Noun, "noun")),
        )
        .chain(
            module
                .members
                .iter()
                .map(|declaration| (&declaration.name, SymbolKind::Members, "members")),
        )
        .chain(
            module
                .constants
                .iter()
                .filter_map(|declaration| match declaration {
                    rava_syntax::Statement::Let { name, .. } => {
                        Some((name, SymbolKind::Constant, "value"))
                    }
                    _ => None,
                }),
        )
    {
        calls.symbols.insert(
            (kind, name.clone()),
            standard_intrinsics::DeclarationOrigin {
                key: SymbolKey {
                    module: identity.clone(),
                    kind,
                    name: vec![name.clone()],
                },
                public: module.public.contains(&format!("{category}:{name}")),
            },
        );
    }
    calls
}
fn compile_module_with_standard(
    source: &SourceSnapshot,
    module: rava_syntax::Module,
    sources: &[std::sync::Arc<SourceSnapshot>],
    standard_intrinsics: &standard_intrinsics::Calls,
    bundled: &[rava_source::FileId],
) -> Result<VerifiedProgram, Vec<Diagnostic>> {
    let prepared = elaboration::prepare_with_standard(module, standard_intrinsics)?;
    standard_intrinsics
        .source_ownership()
        .map_err(|error| vec![error])?;
    let module = &prepared.module;
    let mut types = records::Types::collect(module, sources)?;
    let mut names = BTreeMap::new();
    let mut signatures = Vec::new();
    let mut diagnostics = Vec::new();
    for (index, function) in module.functions.iter().enumerate() {
        if core::primitive(&function.name).is_some() {
            diagnostics.push(crate::failures::lowered(
                crate::failures::Check::ReservedFunctionName,
                "E_SCOPE",
                "R016",
                "this name belongs to a prelude operation",
                function.span,
            ));
        }
        if names
            .insert(function.name.clone(), FunctionId(index))
            .is_some()
        {
            diagnostics.push(crate::failures::lowered(
                crate::failures::Check::UniqueFunctionName,
                "E_SCOPE",
                "R016",
                "duplicate function name",
                function.span,
            ));
        }
        let mut labels = BTreeSet::new();
        let mut locals = BTreeSet::new();
        let mut parameters = Vec::new();
        for (index, p) in function.parameters.iter().enumerate() {
            if !labels.insert(&p.label) {
                diagnostics.push(crate::failures::lowered(
                    crate::failures::Check::UniqueParameterLabel,
                    "E_LABEL",
                    "R016",
                    "duplicate parameter label",
                    p.span,
                ));
            }
            if !locals.insert(&p.name) {
                diagnostics.push(crate::failures::lowered(
                    crate::failures::Check::UniqueParameterBinding,
                    "E_SCOPE",
                    "R017",
                    "duplicate parameter binding",
                    p.span,
                ));
            }
            parameters.push(core::Parameter {
                label: p.label.clone(),
                register: Register(index),
                ty: match types.resolve(&p.ty) {
                    Ok(ty) => ty,
                    Err(error) => {
                        diagnostics.push(error);
                        Type::Unit
                    }
                },
                span: p.span,
            });
        }
        let mut effects = 0u16;
        for effect in &function.effects {
            if let Some(index) = standard_intrinsics
                .profile
                .effect_names()
                .iter()
                .position(|e| e == effect)
            {
                let bit = 1 << index;
                if effects & bit != 0 {
                    diagnostics.push(crate::failures::lowered(
                        crate::failures::Check::UniqueEffect,
                        "E_EFFECT",
                        "R053",
                        "duplicate effect declaration",
                        function.span,
                    ));
                }
                effects |= bit;
            } else {
                diagnostics.push(crate::failures::lowered(
                    crate::failures::Check::KnownEffect,
                    "E_EFFECT",
                    "R053",
                    format!("unknown effect {effect}"),
                    function.span,
                ));
            }
        }
        signatures.push(Signature {
            parameters,
            result: match types.resolve(&function.result) {
                Ok(ty) => ty,
                Err(error) => {
                    diagnostics.push(error);
                    Type::Unit
                }
            },
            effects,
        });
    }
    if !diagnostics.is_empty() {
        diagnostics.truncate(100);
        return Err(diagnostics);
    }
    // Package compilation supplies its manifest as the diagnostic source. Core
    // metadata belongs to the retained Rava snapshots, including fallback spans.
    let anchor = sources
        .first()
        .map_or(source, |snapshot| snapshot.as_ref())
        .span(0..0)
        .expect("valid source span");
    let mut metadata = elaboration::concept_projection::metadata(&prepared, &types, &names, anchor)
        .map_err(|e| vec![e])?;
    let mut concepts = elaboration::concept_projection::input(
        &prepared,
        &types,
        &names,
        &metadata,
        standard_intrinsics,
        anchor,
    )
    .map_err(|e| vec![e])?;
    types.semantic_order = concepts
        .comparison_plans
        .iter()
        .filter(|p| {
            p.capability == core::concepts::ComparisonCapability::Order
                && p.kind != core::concepts::PlanKind::None
        })
        .map(|p| p.ty)
        .collect();
    let rules = prepared
        .rules
        .iter()
        .map(|rule| {
            Ok(core::RuleMetadata {
                key: rule.origin.key.clone(),
                fingerprint: rule.fingerprint.clone(),
                public: rule.origin.public,
                subject: types.resolve(&rule.subject)?.native_kind(),
            })
        })
        .collect::<Result<Vec<_>, Diagnostic>>()
        .map_err(|e| vec![e])?;
    // Whether each function is the bundled library's. A tail call from the program's own code
    // into the library is lowered as a call and a return, so the call keeps its place in the
    // source for a failure it leads to.
    let library = module
        .functions
        .iter()
        .map(|function| {
            bundled.contains(&function.span.file())
                || standard_intrinsics
                    .symbols
                    .get(&(
                        rava_source::identity::SymbolKind::Function,
                        function.name.clone(),
                    ))
                    .is_some_and(|origin| {
                        matches!(
                            origin.key.module,
                            rava_source::identity::ModuleIdentity::Standard { .. }
                        )
                    })
        })
        .collect::<Vec<_>>();
    let mut functions = Vec::new();
    for (index, function) in module.functions.iter().enumerate() {
        if core::primitive(&function.name).is_some() {
            diagnostics.push(crate::failures::lowered(
                crate::failures::Check::ReservedNativeFunctionName,
                "E_SCOPE",
                "R016",
                "this name belongs to a prelude operation",
                function.span,
            ));
        }
        match lower_function(
            function,
            &signatures[index],
            &signatures,
            &names,
            &types,
            (&library, index),
        ) {
            Ok(f) => functions.push(f),
            Err(e) => diagnostics.push(e),
        }
        if diagnostics.len() >= 100 {
            break;
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let context = core::concepts::lowering::Context {
        functions: &functions,
        records: &types.records,
        variants: &types.variants,
        metadata: &metadata,
        rules: &rules,
        origins: &concepts.function_origins,
    };
    functions = functions
        .iter()
        .zip(&concepts.function_origins)
        .map(|(function, origin)| {
            if let core::concepts::FunctionOrigin::Generated {
                recipe: core::concepts::GeneratedRecipe::ExistingLowering(recipe),
            } = origin
            {
                core::concepts::lowering::instantiate(&context, recipe, function)
                    .map(|canonical| canonical.unwrap_or_else(|| function.clone()))
                    .map_err(|e| e.at(function.span).diagnostic())
            } else {
                Ok(function.clone())
            }
        })
        .collect::<Result<_, Diagnostic>>()
        .map_err(|e| vec![e])?;
    let context = core::concepts::templates::Context {
        records: &types.records,
        variants: &types.variants,
        metadata: &metadata,
        plans: &concepts.comparison_plans,
    };
    let dispatch = concept_lowering::prepare(&functions, &context).map_err(|e| vec![e])?;
    elaboration::concept_projection::extend_carriers(
        &mut types,
        &mut metadata,
        &mut concepts,
        &dispatch.carriers,
        dispatch.carrier_anchor().unwrap_or(anchor),
    )
    .map_err(|e| vec![e])?;
    let context = core::concepts::templates::Context {
        records: &types.records,
        variants: &types.variants,
        metadata: &metadata,
        plans: &concepts.comparison_plans,
    };
    concept_lowering::apply(
        &mut functions,
        &mut concepts.function_origins,
        &context,
        dispatch,
    )
    .map_err(|e| vec![e])?;
    let retained;
    let sources = if sources.is_empty() {
        retained = [std::sync::Arc::new(source.clone())];
        retained.as_slice()
    } else {
        sources
    };
    core::concepts::verify_with_concepts_and_rules_for(
        standard_intrinsics.profile,
        functions,
        types.records,
        types.variants,
        metadata,
        sources,
        concepts,
        rules,
    )
    .and_then(|p| p.with_explanations(prepared.explanations))
    .and_then(|p| p.with_semantic_facts(prepared.semantic_facts))
    .map_err(|e| vec![e.diagnostic()])
}
fn lower_function(
    f: &rava_syntax::Function,
    signature: &Signature,
    signatures: &[Signature],
    names: &BTreeMap<String, FunctionId>,
    types: &records::Types,
    (library, index): (&[bool], usize),
) -> Result<core::Function, Diagnostic> {
    let mut lower = Lowerer {
        types,
        signatures,
        names,
        signature,
        library,
        own: !library.get(index).copied().unwrap_or(false),
        registers: vec![],
        blocks: vec![],
        current: BlockId(0),
        bindings: BTreeMap::new(),
        in_guard: false,
        repeats: Vec::new(),
        span: f.span,
    };
    lower.block()?;
    for p in &f.parameters {
        let register = lower.register(types.resolve(&p.ty)?, p.span)?;
        lower.registers[register.0].name = Some(p.name.clone());
        lower.bindings.insert(p.name.clone(), register);
    }
    if f.parameters.len() == 1 {
        lower.bindings.insert("it".into(), Register(0));
    }
    lower.statements(
        &f.statements,
        &mut control::YieldTarget::Forbidden,
        f.parameters.iter().map(|p| p.name.clone()).collect(),
    )?;
    let mut blocks = Vec::new();
    for block in lower.blocks {
        let terminator = block.terminator.ok_or_else(|| {
            crate::failures::lowered(
                crate::failures::Check::FunctionCompletes,
                "E_MISSING_RETURN",
                "R021",
                "function path requires an explicit return",
                f.span,
            )
        })?;
        blocks.push(core::Block {
            parameters: block.parameters,
            instructions: block.instructions,
            terminator,
        });
    }
    Ok(core::Function {
        name: f.name.clone(),
        span: f.span,
        parameters: signature.parameters.clone(),
        result_type: signature.result,
        effects: signature.effects,
        registers: lower.registers,
        blocks,
    })
}

fn require_numeric(ty: Type, span: Span) -> Result<(), Diagnostic> {
    if matches!(ty, Type::Int | Type::Number) {
        Ok(())
    } else {
        Err(crate::failures::lowered(
            crate::failures::Check::NumericOperands,
            "E_TYPE",
            "R010",
            format!("expected Int or Number, found {ty:?}"),
            span,
        ))
    }
}

fn decimal_parts(raw: &str, span: Span) -> Result<(String, String), Diagnostic> {
    let raw = raw.replace('_', "");
    let mut parts = raw.split(['e', 'E']);
    let mantissa = parts.next().expect("literal mantissa");
    let exponent_text = parts.next().unwrap_or("0");
    let exponent = exponent_text.parse::<i32>().ok().filter(|v| (-4096..=4096).contains(v)).ok_or_else(|| {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let mut e = Explanation::new(Reason::AnalysisLimit);
        e.fact(FactValue::Operation("expand the decimal literal".into()), Some(span));
        e.fact(FactValue::Budget { name: "decimal exponent magnitude".into(), maximum: Some(4096), observed: exponent_text.trim_start_matches(['+', '-']).parse::<u64>().ok() }, Some(span));
        e.fact(FactValue::Bounds { domain: "decimal exponent".into(), minimum: Some("-4096".into()), maximum: Some("4096".into()), observed: exponent_text.into() }, Some(span));
        let mut d = issue("E_LIMIT", "R009", "This decimal exponent is outside the supported range of −4096 through 4096.", span).explained(e);
        d.notes.push("Use a smaller exponent, or express the calculation as smaller exact arithmetic steps.".into());
        d
    })?;
    let (whole, fraction) = mantissa.split_once('.').expect("validated decimal point");
    let mut numerator = format!("{whole}{fraction}");
    let scale = i32::try_from(fraction.len()).expect("bounded literal length") - exponent;
    let denominator = if scale >= 0 {
        format!("1{}", "0".repeat(scale as usize))
    } else {
        numerator.push_str(&"0".repeat((-scale) as usize));
        "1".into()
    };
    let numerator = numerator.trim_start_matches('0');
    let numerator = if numerator.is_empty() {
        "0".into()
    } else {
        numerator.to_owned()
    };
    Ok((numerator, denominator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(s: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("test", s.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    fn code(s: &str) -> &'static str {
        compile(&source(s)).unwrap_err()[0].code
    }
    #[test]
    fn type_error_span() {
        let s = source("def main() ret Int =\n  return true\n");
        let e = compile(&s).unwrap_err();
        assert_eq!(e[0].code, "E_TYPE");
        assert_eq!(s.slice(e[0].labels[0].span).unwrap(), "true");
    }
    #[test]
    fn missing_return_and_unreachable() {
        assert_eq!(
            code("def main() ret Int =\n  let n be 1"),
            "E_MISSING_RETURN"
        );
        assert_eq!(
            code("def main() ret Int =\n  return 1\n  return 2"),
            "E_UNREACHABLE"
        );
    }
    #[test]
    fn checks_all_functions() {
        assert_eq!(
            code("def bad() ret Int =\n  return true\ndef main() ret Int =\n  return 42"),
            "E_TYPE"
        );
    }
    #[test]
    fn labels_order_and_tail_call() {
        let p=compile(&source("def add(first a of Int, second b of Int) ret Int =\n  return a + b\ndef main() ret Int =\n  return call add(second: 2, first: 1)")).unwrap();
        let main = &p.functions()[1];
        assert!(
            matches!(&main.blocks[0].terminator,Terminator::TailCall{arguments,..} if arguments==&vec![Register(1),Register(0)])
        );
    }
    #[test]
    fn label_errors() {
        for args in ["first: 1", "first: 1, first: 2", "first: 1, wrong: 2"] {
            assert_eq!(
                code(&format!(
                    "def add(first a of Int, second b of Int) ret Int =\n  return a + b\ndef main() ret Int =\n  return call add({args})"
                )),
                "E_LABEL"
            );
        }
    }

    #[test]
    fn default_arguments_fill_only_omitted_direct_labels() {
        let declaration =
            "def add(first a of Int, second b of Int default 2) ret Int =\n  return a + b\n";
        for args in ["first: 40", "second: 1, first: 41"] {
            compile(&source(&format!(
                "{declaration}def main() ret Int =\n  return call add({args})\n"
            )))
            .unwrap();
        }
        for args in [
            "",
            "second: 2",
            "first: 1, second: 2, second: 3",
            "first: 1, wrong: 2",
        ] {
            assert_eq!(
                code(&format!(
                    "{declaration}def main() ret Int =\n  return call add({args})\n"
                )),
                "E_LABEL"
            );
        }
        assert_eq!(
            code(&format!(
                "{declaration}def main() ret Int =\n  let f be function add\n  return call f(first: 40)\n"
            )),
            "E_LABEL"
        );
    }

    #[test]
    fn default_arguments_validate_unused_declarations_and_generic_literals() {
        assert_eq!(
            code(
                "def bad(value of Int default true) ret Int =\n  return value\ndef main() ret Int =\n  return 0\n"
            ),
            "E_TYPE"
        );
        for default in ["1 + 2", "call answer()", "other", "[1]", "present with 1"] {
            assert_eq!(
                code(&format!(
                    "def bad(value of Int default {default}) ret Int =\n  return value\n"
                )),
                "E_UNSUPPORTED_FEATURE"
            );
        }
        compile(&source("def values with any Item(in items of List of Item default []) ret List of Item =\n  return items\ndef main() ret List of Int =\n  return call values()\n")).unwrap();
        compile(&source("def value with any Item(in item of Option of Item default absent) ret Option of Item =\n  return item\ndef main() ret Option of Int =\n  return call value()\n")).unwrap();
        assert_eq!(
            code(
                "def bad with any Item(value of Item default 1) ret Item =\n  return value\ndef main() ret Int =\n  return 0\n"
            ),
            "E_TYPE"
        );
    }
    #[test]
    fn subject_and_scope() {
        assert_eq!(code("def main() ret Int =\n  return it"), "E_SUBJECT");
        assert_eq!(code("def main() ret Int =\n  return missing"), "E_SCOPE");
        assert!(compile(&source("def identity(value of Int) ret Int =\n  return it")).is_ok());
    }
    #[test]
    fn branches_and_short_circuit() {
        assert!(compile(&source("def choose(value of Int) ret Int =\n  let x be when value > 0 then 42 otherwise -1\n  return x\ndef main() ret Bool =\n  return false and (call choose(value: 1) > 0)")).is_ok());
    }
    #[test]
    fn rejects_bad_condition_and_order() {
        assert_eq!(
            code("def main() ret Int =\n  return when 1 then 2 otherwise 3"),
            "E_TYPE"
        );
        assert_eq!(
            code("def main() ret Bool =\n  return true < false"),
            "E_TYPE"
        );
    }
    #[test]
    fn effects_propagate() {
        assert_eq!(
            code(
                "def operation() ret Unit requires [Console] =\n  return ()\ndef main() ret Unit =\n  return call operation()"
            ),
            "E_EFFECT"
        );
    }
    #[test]
    fn empty_library() {
        assert!(compile(&source("")).unwrap().entry().is_none());
    }
}

#[cfg(test)]
mod number_checks {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(s: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("number", s.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn literals_expand_from_digits() {
        let span = source("").span(0..0).unwrap();
        assert_eq!(
            decimal_parts("1.25e2", span).unwrap(),
            ("125".into(), "1".into())
        );
        assert_eq!(
            decimal_parts("0.1e-2", span).unwrap(),
            ("1".into(), "1000".into())
        );
        assert_eq!(
            decimal_parts("1_000.0_1", span).unwrap(),
            ("100001".into(), "100".into())
        );
        assert_eq!(
            decimal_parts("1.0e999999999999999999", span)
                .unwrap_err()
                .code,
            "E_LIMIT"
        );
        assert_eq!(decimal_parts("1.0e4097", span).unwrap_err().code, "E_LIMIT");
    }
    #[test]
    fn mixed_numeric_types_require_conversion() {
        assert_eq!(
            compile(&source(
                "def main() ret Number =\n  let value be 1\n  return value + 0.2\n"
            ))
            .unwrap_err()[0]
                .code,
            "E_TYPE"
        );
        assert!(compile(&source("def main() ret Number =\n  return 1 + 0.2\n")).is_ok());
        assert!(
            compile(&source(
                "def main() ret Number =\n  let value be 1\n  return (call as number(value: value)) + 0.2\n"
            ))
            .is_ok()
        );
    }
    #[test]
    fn intrinsic_labels_and_name_are_checked() {
        for call in [
            "call as number(other: 1)",
            "call as number(value: 1, value: 2)",
            "call as number()",
        ] {
            assert_eq!(
                compile(&source(&format!(
                    "def main() ret Number =\n  return {call}"
                )))
                .unwrap_err()[0]
                    .code,
                "E_LABEL"
            );
        }
        assert_eq!(
            compile(&source(
                "def as number(value of Int) ret Int =\n  return value"
            ))
            .unwrap_err()[0]
                .code,
            "E_SCOPE"
        );
    }
    #[test]
    fn short_circuit_tail_calls_use_terminators() {
        let p = compile(&source(
            "def repeat(flag of Bool) ret Bool =\n  return flag or call repeat(flag: false)\n",
        ))
        .unwrap();
        assert!(
            p.functions()[0]
                .blocks
                .iter()
                .any(|b| matches!(b.terminator, Terminator::TailCall { .. }))
        );
    }
}

#[cfg(test)]
mod scope_regressions {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("scope", text.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn scalar_local_shadows_global_function() {
        let s = source(
            "def answer() ret Int =\n  return 42\ndef main() ret Int =\n  let answer be 6\n  return call answer()\n",
        );
        assert_eq!(compile(&s).unwrap_err()[0].code, "E_TYPE");
    }
    #[test]
    fn scalar_parameter_shadows_global_function() {
        let s = source(
            "def answer() ret Int =\n  return 42\ndef main(answer of Int) ret Int =\n  return call answer()\n",
        );
        assert_eq!(compile(&s).unwrap_err()[0].code, "E_TYPE");
    }
    #[test]
    fn conditional_diagnostics_use_reference_site() {
        let text = "def main() ret Int =\n  let flag be 1\n  let answer be when flag then 42 otherwise 0\n  return answer\n";
        let s = source(text);
        let e = compile(&s).unwrap_err();
        assert_eq!(
            e[0].labels[0].span.range().start,
            text.find("when flag").unwrap() + 5
        );
        let text = "def main() ret Int =\n  let flag be true\n  let answer be when true then 42 otherwise flag\n  return answer\n";
        let s = source(text);
        let e = compile(&s).unwrap_err();
        assert_eq!(
            e[0].labels[0].span.range().start,
            text.find("otherwise flag").unwrap() + 10
        );
    }
}

#[cfg(test)]
mod pipeline_checks {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    fn source(text: &str) -> std::sync::Arc<SourceSnapshot> {
        SourceStore::default()
            .add("pipeline", text.as_bytes(), SourceLimit::default())
            .unwrap()
    }
    #[test]
    fn pipeline_accepts_type_changes() {
        assert!(compile(&source("def main() ret String =\n  return take 6\n    then it * 7\n    then when it == 42 then \"answer\" otherwise \"other\"\n    yield call concatenate(left: it, right: \"!\")\n")).is_ok());
    }
    #[test]
    fn subject_is_restored_after_pipeline() {
        let p=compile(&source("def combine changed(value of Int) ret Int =\n  let changed be take 100\n    then it + 1\n    yield it\n  return it + changed\n")).unwrap();
        let f = &p.functions()[0];
        let last = f.blocks[0].instructions.last().unwrap();
        assert!(matches!(last.operation, Operation::Add(Register(0), _)));
        assert_eq!(
            compile(&source(
                "def main() ret Int =\n  let n be take 1\n    yield it\n  return it\n"
            ))
            .unwrap_err()[0]
                .code,
            "E_SUBJECT"
        );
    }
    #[test]
    fn pipeline_yield_can_tail_call() {
        let p=compile(&source("def identity(value of String) ret String =\n  return value\ndef main() ret String =\n  return take \"value\"\n    yield call identity(value: it)\n")).unwrap();
        assert!(matches!(
            p.functions()[1].blocks[0].terminator,
            Terminator::TailCall { .. }
        ));
    }
    #[test]
    fn string_operations_have_specific_types() {
        for expr in [
            "\"hello\" + 1",
            "-\"hi\"",
            "call concatenate(left: 4, right: \"hi\")",
            "\"hi\" is 1",
        ] {
            assert_eq!(
                compile(&source(&format!(
                    "def main() ret String =\n  return {expr}\n"
                )))
                .unwrap_err()[0]
                    .code,
                "E_TYPE"
            );
        }
        assert!(compile(&source("def main() ret Bool =\n  return \"α\" < \"β\"\n")).is_ok());
        // `+` joins two Strings.
        let joined = compile(&source(
            "def main() ret String =\n  return \"hello\" + \"world\"\n",
        ))
        .unwrap();
        assert!(matches!(
            joined.functions()[0].blocks[0]
                .instructions
                .last()
                .unwrap()
                .operation,
            Operation::Concatenate(Register(0), Register(1))
        ));
    }
    #[test]
    fn primitive_signature_drives_label_order() {
        let p=compile(&source("def main() ret String =\n  return call concatenate(right: \"second\", left: \"first\")\n")).unwrap();
        assert!(matches!(
            p.functions()[0].blocks[0]
                .instructions
                .last()
                .unwrap()
                .operation,
            Operation::Concatenate(Register(1), Register(0))
        ));
    }
}
