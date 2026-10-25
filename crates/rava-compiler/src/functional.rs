//! Lowered functional blocks and list assembly over verified native operations.
use super::*;
impl Lowerer<'_> {
    pub(super) fn functional_block(
        &mut self,
        statements: &[Statement],
        result: &Expr,
        tail: bool,
    ) -> Result<Option<Register>, Diagnostic> {
        let outer = self.bindings.clone();
        let lowered = (|| {
            self.statements(
                statements,
                &mut control::YieldTarget::Forbidden,
                BTreeSet::new(),
            )?;
            if self.blocks[self.current.0].terminator.is_some() {
                return Ok(None);
            }
            if tail {
                self.returning(result)?;
                Ok(None)
            } else {
                self.value(result)
            }
        })();
        self.bindings = outer;
        lowered
    }
    pub(super) fn list_literal(
        &mut self,
        list: &rava_syntax::CoreListExpr,
        span: Span,
    ) -> Result<Register, Diagnostic> {
        let Some(Type::Variant(variant)) = self.types.names.get(&list.list).copied() else {
            return Err(crate::failures::internal(
                crate::failures::Check::NormalizedListTypeIsMissing,
                "R014",
                span,
            ));
        };
        let Some(Type::Record(link)) = self.types.names.get(&list.link).copied() else {
            return Err(crate::failures::internal(
                crate::failures::Check::NormalizedListLinkIsMissing,
                "R014",
                span,
            ));
        };
        let mut elements = Vec::new();
        for element in &list.elements {
            elements.push(self.expr(element)?);
        }
        let mut value = self.emit(
            Operation::ConstructVariant {
                variant,
                case: 0,
                payload: None,
            },
            Type::Variant(variant),
            span,
        )?;
        for element in elements.into_iter().rev() {
            let node = self.emit(
                Operation::ConstructRecord {
                    record: link,
                    fields: vec![element, value],
                },
                Type::Record(link),
                span,
            )?;
            value = self.emit(
                Operation::ConstructVariant {
                    variant,
                    case: 1,
                    payload: Some(node),
                },
                Type::Variant(variant),
                span,
            )?;
        }
        Ok(value)
    }
    pub(super) fn intrinsic(
        &mut self,
        intrinsic: &rava_syntax::IntrinsicExpr,
        span: Span,
    ) -> Result<Register, Diagnostic> {
        match &intrinsic.operation {
            rava_syntax::Intrinsic::Collection(code) => {
                let operation =
                    core::CollectionOp::from_code(*code).map_err(|e| e.at(span).diagnostic())?;
                let arguments = intrinsic
                    .arguments
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = self.types.resolve(&intrinsic.result)?;
                self.emit(
                    Operation::Collection {
                        operation,
                        arguments,
                    },
                    ty,
                    span,
                )
            }
            rava_syntax::Intrinsic::Adapter {
                adapter,
                operation,
                callbacks,
            } => {
                let arguments = intrinsic
                    .arguments
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Result<Vec<_>, _>>()?;
                let callbacks = callbacks
                    .iter()
                    .map(|(argument, dispatch)| {
                        let function = *self.names.get(dispatch).ok_or_else(|| {
                            crate::failures::internal(
                                crate::failures::Check::MissingTaskDispatcher,
                                "R058",
                                span,
                            )
                        })?;
                        Ok(rava_core::adapters::AdapterCallback {
                            argument: *argument,
                            function,
                        })
                    })
                    .collect::<Result<Vec<_>, Diagnostic>>()?;
                let ty = self.types.resolve(&intrinsic.result)?;
                self.emit(
                    Operation::Adapter {
                        adapter: *adapter,
                        operation: *operation,
                        arguments,
                        callbacks,
                    },
                    ty,
                    span,
                )
            }
            rava_syntax::Intrinsic::Tasks {
                dispatcher,
                until_imperfect,
            } => {
                let function = *self.names.get(dispatcher).ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::MissingTaskDispatcher,
                        "R058",
                        span,
                    )
                })?;
                let arguments = intrinsic
                    .arguments
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = self.types.resolve(&intrinsic.result)?;
                self.emit(
                    Operation::Tasks {
                        function,
                        arguments,
                        until_imperfect: *until_imperfect,
                    },
                    ty,
                    span,
                )
            }
            rava_syntax::Intrinsic::HttpServe { dispatcher } => {
                let function = *self.names.get(dispatcher).ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::MissingTaskDispatcher,
                        "R058",
                        span,
                    )
                })?;
                let arguments = intrinsic
                    .arguments
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = self.types.resolve(&intrinsic.result)?;
                self.emit(
                    Operation::HttpServe {
                        function,
                        arguments,
                    },
                    ty,
                    span,
                )
            }
            rava_syntax::Intrinsic::Workers { dispatcher } => {
                let function = *self.names.get(dispatcher).ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::MissingTaskDispatcher,
                        "R058",
                        span,
                    )
                })?;
                let arguments = intrinsic
                    .arguments
                    .iter()
                    .map(|e| self.expr(e))
                    .collect::<Result<Vec<_>, _>>()?;
                let ty = self.types.resolve(&intrinsic.result)?;
                self.emit(
                    Operation::Workers {
                        function,
                        arguments,
                    },
                    ty,
                    span,
                )
            }
            rava_syntax::Intrinsic::Divide => {
                if intrinsic.arguments.len() != 2 {
                    return Err(crate::failures::internal(
                        crate::failures::Check::DivisionRequiresTwoOperands,
                        "R010",
                        span,
                    ));
                }
                let left = self.expr(&intrinsic.arguments[0])?;
                let right = self.expr(&intrinsic.arguments[1])?;
                self.emit(Operation::Divide(left, right), Type::Number, span)
            }
        }
    }
}
