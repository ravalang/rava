//! Lexical value-block exits and exhaustive scalar matching.
use super::*;
use num_bigint::BigInt;
use num_rational::BigRational;
use rava_syntax::{LoopExit, MatchArm, PatternKind};

#[derive(Clone, Copy)]
pub(super) enum MatchMode {
    Value,
    Function,
    Statement,
}

pub(super) struct RepeatTarget {
    header: BlockId,
    state_type: Type,
    result: Option<(BlockId, Register)>,
    tail: bool,
}

pub(super) enum YieldTarget {
    Forbidden,
    Local(Option<(BlockId, Register)>),
    Function,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum PatternKey {
    Variant(core::VariantId, usize),
    Int(BigInt),
    Number(BigRational),
    String(String),
    Bool(bool),
    Unit,
}
impl PatternKey {
    fn ty(&self) -> Type {
        match self {
            Self::Variant(id, _) => Type::Variant(*id),
            Self::Int(_) => Type::Int,
            Self::Number(_) => Type::Number,
            Self::String(_) => Type::String,
            Self::Bool(_) => Type::Bool,
            Self::Unit => Type::Unit,
        }
    }
    fn literal(e: &Expr) -> Result<Self, Diagnostic> {
        Ok(match &e.kind {
            ExprKind::Integer(raw) => {
                let raw = raw.replace('_', "");
                let (digits, radix) = raw
                    .strip_prefix("0x")
                    .map_or((raw.as_str(), 10), |s| (s, 16));
                Self::Int(
                    BigInt::parse_bytes(digits.as_bytes(), radix)
                        .expect("validated integer pattern"),
                )
            }
            ExprKind::Number(raw) => {
                let (numerator, denominator) = decimal_parts(raw, e.span)?;
                Self::Number(BigRational::new(
                    BigInt::parse_bytes(numerator.as_bytes(), 10).expect("validated numerator"),
                    BigInt::parse_bytes(denominator.as_bytes(), 10)
                        .expect("positive decimal denominator"),
                ))
            }
            ExprKind::Unary(Unary::Negate, inner) => match Self::literal(inner)? {
                Self::Int(n) => Self::Int(-n),
                Self::Number(n) => Self::Number(-n),
                _ => {
                    return Err(crate::failures::internal(
                        crate::failures::Check::NegativeIntegerPatternExpected,
                        "R023",
                        e.span,
                    ));
                }
            },
            ExprKind::String(value) => Self::String(value.clone()),
            ExprKind::Bool(value) => Self::Bool(*value),
            ExprKind::Unit => Self::Unit,
            _ => {
                return Err(crate::failures::internal(
                    crate::failures::Check::LiteralPatternExpected,
                    "R023",
                    e.span,
                ));
            }
        })
    }
}

fn check_coverage(
    subject_type: Type,
    arms: &[MatchArm],
    span: Span,
    types: &records::Types,
) -> Result<(), Diagnostic> {
    let mut covered = BTreeSet::new();
    let mut complete = false;
    for arm in arms {
        let key = match &arm.pattern.kind {
            PatternKind::Empty | PatternKind::Cons { .. } | PatternKind::Pair { .. } => {
                return Err(crate::failures::internal(
                    crate::failures::Check::CollectionPatternRequiresNormalization,
                    "R023",
                    arm.pattern.span,
                ));
            }
            PatternKind::Name(_) => {
                return Err(crate::failures::internal(
                    crate::failures::Check::NestedPatternRequiresNormalization,
                    "R023",
                    arm.pattern.span,
                ));
            }
            PatternKind::Anything => None,
            PatternKind::Constructor(pattern) => {
                let (id, case) = types.check_variant_pattern(subject_type, pattern)?;
                Some(PatternKey::Variant(id, case))
            }
            PatternKind::Fields(fields) => {
                types.pattern_fields(subject_type, fields, arm.pattern.span)?;
                None
            }
            PatternKind::Literal(e) => {
                let key = PatternKey::literal(e)?;
                types.require(subject_type, key.ty(), e.span)?;
                Some(key)
            }
        };
        if complete || key.as_ref().is_some_and(|key| covered.contains(key)) {
            return Err(crate::failures::lowered(
                crate::failures::Check::ReachableMatchArm,
                "E_UNREACHABLE",
                "R023",
                "earlier unguarded patterns cover this arm",
                arm.pattern.span,
            ));
        }
        if arm.guard.is_none() {
            match key {
                None => complete = true,
                Some(key) => {
                    covered.insert(key);
                }
            }
            complete |= match subject_type {
                Type::Bool => {
                    covered.contains(&PatternKey::Bool(false))
                        && covered.contains(&PatternKey::Bool(true))
                }
                Type::Unit => covered.contains(&PatternKey::Unit),
                Type::Variant(id) => covered.len() == types.variants[id.0].cases.len(),
                _ => false,
            };
        }
    }
    if complete {
        Ok(())
    } else {
        Err(crate::failures::lowered(
            crate::failures::Check::ExhaustiveMatch,
            "E_EXHAUSTIVE",
            "R023",
            format!(
                "match leaves {subject_type:?} values uncovered; add the remaining cases or otherwise"
            ),
            span,
        ))
    }
}

impl Lowerer<'_> {
    /// A local result is present only on paths continuing after this value block.
    pub(super) fn value(&mut self, e: &Expr) -> Result<Option<Register>, Diagnostic> {
        match &e.kind {
            ExprKind::CoreBlock { statements, result } => {
                self.functional_block(statements, result, false)
            }
            ExprKind::Repeat(repeat) => self.repetition(
                &repeat.state,
                repeat.state_span,
                &repeat.initial,
                &repeat.statements,
                false,
            ),
            ExprKind::Match { subject, arms } => {
                self.matching(subject, arms, e.span, MatchMode::Value)
            }
            ExprKind::Pipeline {
                initial,
                stages,
                result,
            } => self.pipeline(initial, stages, result, false),
            _ => self.expr(e).map(Some),
        }
    }

    pub(super) fn pipeline(
        &mut self,
        initial: &Expr,
        stages: &[Expr],
        result: &Expr,
        tail: bool,
    ) -> Result<Option<Register>, Diagnostic> {
        let saved = self.bindings.get("it").copied();
        let output = (|| {
            let mut current = self.expr(initial)?;
            for stage in stages {
                self.bindings.insert("it".into(), current);
                let Some(next) = self.value(stage)? else {
                    return Ok(None);
                };
                current = next;
            }
            self.bindings.insert("it".into(), current);
            if tail {
                self.returning(result)?;
                Ok(None)
            } else {
                self.value(result)
            }
        })();
        match saved {
            Some(outer) => {
                self.bindings.insert("it".into(), outer);
            }
            None => {
                self.bindings.remove("it");
            }
        }
        output
    }

    pub(super) fn statements(
        &mut self,
        statements: &[Statement],
        target: &mut YieldTarget,
        mut locals: BTreeSet<String>,
    ) -> Result<(), Diagnostic> {
        for statement in statements {
            if self.blocks[self.current.0].terminator.is_some() {
                return Err(crate::failures::lowered(
                    crate::failures::Check::ReachableStatement,
                    "E_UNREACHABLE",
                    "R021",
                    "statement follows an unconditional transfer",
                    statement.span(),
                ));
            }
            match statement {
                Statement::Let {
                    name,
                    span,
                    annotation,
                    value,
                } => {
                    if !locals.insert(name.clone()) {
                        return Err(crate::failures::lowered(
                            crate::failures::Check::UniqueLocalBinding,
                            "E_SCOPE",
                            "R017",
                            "duplicate local binding",
                            *span,
                        ));
                    }
                    let expected = annotation
                        .as_ref()
                        .map(|t| self.types.resolve(t))
                        .transpose()?;
                    if let Some(register) = self.value(value)? {
                        if let Some(expected) = expected {
                            self.require(expected, self.type_of(register), value.span)?;
                        }
                        if self.registers[register.0].name.is_none() {
                            self.registers[register.0].name = Some(name.clone());
                        }
                        self.bindings.insert(name.clone(), register);
                    }
                }
                Statement::Return(e) => self.returning(e)?,
                Statement::Yield(e) => self.yielding(e, target)?,
                Statement::Perform(e) => {
                    if let Some(value) = self.value(e)? {
                        self.require(Type::Unit, self.type_of(value), e.span)?;
                    }
                }
                Statement::Match(e) => {
                    let ExprKind::Match { subject, arms } = &e.kind else {
                        return Err(crate::failures::internal(
                            crate::failures::Check::MatchStatementExpected,
                            "R023",
                            e.span,
                        ));
                    };
                    if let Some(value) =
                        self.matching(subject, arms, e.span, MatchMode::Statement)?
                    {
                        self.require(Type::Unit, self.type_of(value), e.span)?;
                    }
                }
                Statement::CoreExit {
                    kind,
                    value,
                    depth,
                    span,
                } => self.loop_exit_at(*kind, value, *depth, *span)?,
                Statement::CoreTrap(_) => self.finish(Terminator::Trap),
                Statement::ForEach(loop_) => {
                    return Err(crate::failures::internal(
                        crate::failures::Check::ForEachRequiresNormalization,
                        "R047",
                        loop_.span,
                    ));
                }
                Statement::LoopExit { kind, value, span } => {
                    self.loop_exit(*kind, value.as_ref(), *span)?
                }
            }
        }
        Ok(())
    }

    pub(super) fn repetition(
        &mut self,
        state: &str,
        state_span: Span,
        initial: &Expr,
        statements: &[Statement],
        tail: bool,
    ) -> Result<Option<Register>, Diagnostic> {
        let initial_value = self.expr(initial)?;
        let state_type = self.type_of(initial_value);
        let outer = self.bindings.clone();
        self.emit(Operation::BeginScope, Type::Unit, state_span)?;
        let header = self.block()?;
        let current = self.register(state_type, state_span)?;
        self.registers[current.0].name = Some(state.to_owned());
        self.blocks[header.0].parameters.push(current);
        self.finish(Terminator::Jump {
            target: header,
            arguments: vec![initial_value],
        });
        self.current = header;
        self.bindings.insert(state.to_owned(), current);
        self.repeats.push(RepeatTarget {
            header,
            state_type,
            result: None,
            tail,
        });
        let checked = self.statements(
            statements,
            &mut YieldTarget::Forbidden,
            BTreeSet::from([state.to_owned()]),
        );
        let target = self.repeats.pop().expect("active repeat");
        self.bindings = outer;
        checked?;
        if self.blocks[self.current.0].terminator.is_none() {
            return Err(crate::failures::lowered(
                crate::failures::Check::RepeatCompletes,
                "E_MISSING_RETURN",
                "R048",
                "repeat body must use next, finish, or return",
                state_span,
            ));
        }
        match target.result {
            Some((block, result)) => {
                self.current = block;
                Ok(Some(result))
            }
            None => Ok(None),
        }
    }

    fn loop_exit(
        &mut self,
        kind: LoopExit,
        expression: Option<&Expr>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if matches!(kind, LoopExit::Skip | LoopExit::Stop) || self.repeats.is_empty() {
            return Err(crate::failures::lowered(
                crate::failures::Check::LoopDestination,
                "E_EXIT_TARGET",
                "R020",
                format!("{kind:?} requires its enclosing loop"),
                span,
            ));
        }
        let expression = expression.ok_or_else(|| {
            crate::failures::internal(
                crate::failures::Check::StateResultExpressionRequired,
                "R048",
                span,
            )
        })?;
        self.loop_exit_at(kind, expression, 0, span)
    }
    pub(super) fn loop_exit_at(
        &mut self,
        kind: LoopExit,
        expression: &Expr,
        depth: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let index = self.repeats.len().checked_sub(depth + 1).ok_or_else(|| {
            crate::failures::internal(
                crate::failures::Check::NormalizedLoopTargetIsUnavailable,
                "R020",
                span,
            )
        })?;
        let target = &self.repeats[index];
        if kind == LoopExit::Finish && target.tail {
            return self.returning(expression);
        }
        let (header, state_type) = (target.header, target.state_type);
        let Some(mut value) = self.value(expression)? else {
            return Ok(());
        };
        for _ in 0..depth {
            value = self.emit(Operation::EndScope(value), self.type_of(value), span)?;
        }
        if kind == LoopExit::Next {
            self.require(state_type, self.type_of(value), expression.span)?;
            let retained = self.emit(Operation::RenewScope(value), state_type, span)?;
            self.finish(Terminator::Jump {
                target: header,
                arguments: vec![retained],
            });
        } else if kind == LoopExit::Finish {
            let result_type = self.type_of(value);
            let retained = self.emit(Operation::EndScope(value), result_type, span)?;
            let (block, result) = match self.repeats[index].result {
                Some(pair) => pair,
                None => {
                    let block = self.block()?;
                    let result = self.register(result_type, expression.span)?;
                    self.blocks[block.0].parameters.push(result);
                    self.repeats[index].result = Some((block, result));
                    (block, result)
                }
            };
            self.require(self.type_of(result), result_type, expression.span)?;
            self.finish(Terminator::Jump {
                target: block,
                arguments: vec![retained],
            });
        } else {
            return Err(crate::failures::internal(
                crate::failures::Check::ForEachExitRequiresNormalization,
                "R020",
                span,
            ));
        }
        Ok(())
    }

    fn yielding(&mut self, e: &Expr, target: &mut YieldTarget) -> Result<(), Diagnostic> {
        match target {
            YieldTarget::Forbidden => Err(crate::failures::lowered(
                crate::failures::Check::YieldDestination,
                "E_EXIT_TARGET",
                "R020",
                "yield requires an enclosing match arm or pipeline",
                e.span,
            )),
            YieldTarget::Function => self.returning(e),
            YieldTarget::Local(merge) => {
                let Some(value) = self.value(e)? else {
                    return Ok(());
                };
                let (block, result) = match *merge {
                    Some(pair) => pair,
                    None => {
                        let block = self.block()?;
                        let result = self.register(self.type_of(value), e.span)?;
                        self.blocks[block.0].parameters.push(result);
                        *merge = Some((block, result));
                        (block, result)
                    }
                };
                self.require(self.type_of(result), self.type_of(value), e.span)?;
                self.finish(Terminator::Jump {
                    target: block,
                    arguments: vec![value],
                });
                Ok(())
            }
        }
    }

    pub(super) fn matching(
        &mut self,
        subject: &Expr,
        arms: &[MatchArm],
        span: Span,
        mode: MatchMode,
    ) -> Result<Option<Register>, Diagnostic> {
        let scrutinee = self.expr(subject)?;
        check_coverage(self.type_of(scrutinee), arms, subject.span, self.types)?;
        let outer = self.bindings.clone();
        let output = (|| {
            let mut target = if matches!(mode, MatchMode::Function) {
                YieldTarget::Function
            } else {
                YieldTarget::Local(None)
            };
            for (index, arm) in arms.iter().enumerate() {
                self.bindings.clone_from(&outer);
                let next = if index + 1 == arms.len() {
                    None
                } else {
                    Some(self.block()?)
                };
                if let Some(next) = next {
                    let condition = match &arm.pattern.kind {
                        PatternKind::Literal(literal) => {
                            let candidate = self.expr(literal)?;
                            Some(self.emit(
                                Operation::Compare(core::Comparison::Equal, scrutinee, candidate),
                                Type::Bool,
                                arm.pattern.span,
                            )?)
                        }
                        PatternKind::Constructor(pattern) => {
                            let (variant, case) = self
                                .types
                                .check_variant_pattern(self.type_of(scrutinee), pattern)?;
                            Some(self.emit(
                                Operation::IsCase {
                                    value: scrutinee,
                                    variant,
                                    case,
                                },
                                Type::Bool,
                                pattern.name_span,
                            )?)
                        }
                        _ => None,
                    };
                    if let Some(condition) = condition {
                        let matched = self.block()?;
                        self.finish(Terminator::Branch {
                            condition,
                            yes: matched,
                            no: next,
                        });
                        self.current = matched;
                    }
                }
                let pattern_locals = match &arm.pattern.kind {
                    PatternKind::Fields(fields) => {
                        self.bind_fields(scrutinee, fields, arm.pattern.span)?
                    }
                    PatternKind::Constructor(pattern) => self.bind_variant(scrutinee, pattern)?,
                    _ => BTreeSet::new(),
                };
                if let Some(guard) = &arm.guard {
                    let next = next.ok_or_else(|| {
                        crate::failures::internal(
                            crate::failures::Check::ExhaustiveDispatchRequiresAnUnguardedFinalArm,
                            "R023",
                            span,
                        )
                    })?;
                    let previous = self.in_guard;
                    self.in_guard = true;
                    let checked = self.expr(guard);
                    self.in_guard = previous;
                    let condition = checked?;
                    self.require(Type::Bool, self.type_of(condition), guard.span)?;
                    let body = self.block()?;
                    self.finish(Terminator::Branch {
                        condition,
                        yes: body,
                        no: next,
                    });
                    self.current = body;
                }
                self.statements(&arm.statements, &mut target, pattern_locals)?;
                if self.blocks[self.current.0].terminator.is_none() {
                    return Err(crate::failures::lowered(
                        crate::failures::Check::MatchArmCompletes,
                        "E_MISSING_RETURN",
                        "R021",
                        "match arm must yield a result or transfer control",
                        arm.span,
                    ));
                }
                if let Some(next) = next {
                    self.current = next;
                }
            }
            match target {
                YieldTarget::Local(Some((block, value))) => {
                    self.current = block;
                    Ok(Some(value))
                }
                _ => Ok(None),
            }
        })();
        self.bindings = outer;
        output
    }
}
