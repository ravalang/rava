//! Statements advance only Local outcomes; loop exits keep exact destinations.
use super::*;
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn statement(
        &mut self,
        mut frame: Frame<'a>,
        statement: &'a Statement,
        child: Option<Flow>,
    ) -> Result<Instruction<'a>, Diagnostic> {
        let at = frame.node.span();
        if let Statement::ForEach {
            item,
            index,
            input,
            body,
            target,
            ..
        } = statement
        {
            if frame.phase == 0 {
                let state = frame.state.take().expect("for input");
                let depth = frame.depth + 1;
                frame.phase = 60;
                return Ok(Instruction::Child(frame, Node::Expr(input), state, depth));
            }
            if frame.phase == 60 {
                let Some(local) =
                    self.child_local_for_statement(&mut frame, child.expect("for collection"), at)?
                else {
                    return self.frame_finish(frame, Flow::default(), at);
                };
                frame.inherited = local.state.repeated;
                let zero = self.state_copy(&local.state, at)?;
                let value = self.unit(at)?;
                self.flow_add(
                    &mut frame.flow,
                    Outcome {
                        exit: Exit::Local,
                        value,
                        state: zero,
                    },
                    at,
                )?;
                frame.head = Some(local);
                frame.phase = 61;
            } else {
                let mut changed = false;
                let mut child = child.expect("for body");
                for mut outcome in child.outcomes.drain(..) {
                    self.charge(1, at)?;
                    if outcome.exit == Exit::Local || outcome.exit == Exit::Skip(*target) {
                        let head = frame.head.as_ref().expect("for head");
                        let next = Outcome {
                            exit: Exit::Local,
                            value: self.copy(head.value, at)?,
                            state: State {
                                environment: self.join(
                                    head.state.environment,
                                    outcome.state.environment,
                                    at,
                                )?,
                                cells: self.join(head.state.cells, outcome.state.cells, at)?,
                                repeated: frame.inherited,
                            },
                        };
                        changed |=
                            !self.same(head.state.environment, next.state.environment, 1, at)?
                                || !self.same(head.state.cells, next.state.cells, 2, at)?;
                        let after = self.state_copy(&next.state, at)?;
                        let value = self.unit(at)?;
                        self.flow_add(
                            &mut frame.flow,
                            Outcome {
                                exit: Exit::Local,
                                value,
                                state: after,
                            },
                            at,
                        )?;
                        let old = frame.head.replace(next).expect("for prior head");
                        self.drop_outcome(old, at)?;
                        self.drop_outcome(outcome, at)?;
                    } else if outcome.exit == Exit::Stop(*target) {
                        outcome.exit = Exit::Local;
                        outcome.state.repeated = frame.inherited;
                        self.flow_add(&mut frame.flow, outcome, at)?;
                    } else {
                        outcome.state.repeated = frame.inherited;
                        self.flow_add(&mut frame.flow, outcome, at)?;
                    }
                }
                self.drop_vector(child.outcomes);
                if !changed {
                    return self.frame_finish(frame, Flow::default(), at);
                }
            }
            let head = frame.head.as_ref().expect("for retained collection");
            let mut state = self.state_copy(&head.state, at)?;
            state.repeated = true;
            let element = self.element(head.value, at)?;
            self.bind(state.environment, item.id, element, at)?;
            self.remove(element, at)?;
            if let Some((index, _)) = index {
                let unit = self.unit(at)?;
                self.bind(state.environment, index.id, unit, at)?;
                self.remove(unit, at)?;
            }
            let depth = frame.depth;
            return Ok(Instruction::Child(
                frame,
                Node::Body(body, at),
                state,
                depth,
            ));
        }
        if frame.phase == 0 {
            let value = match statement {
                Statement::Let(_, value)
                | Statement::Return(value)
                | Statement::Yield(value, _)
                | Statement::Perform(value) => Some(value),
                Statement::Exit { value, .. } => value.as_ref(),
                Statement::ForEach { .. } => unreachable!(),
            };
            let state = frame.state.take().expect("statement input");
            if let Some(value) = value {
                let depth = frame.depth + 1;
                frame.phase = 1;
                return Ok(Instruction::Child(frame, Node::Expr(value), state, depth));
            }
            let value = self.unit(at)?;
            let flow = self.flow_one(state, value, at)?;
            return self.statement_result(frame, statement, flow, at);
        }
        self.statement_result(frame, statement, child.expect("statement value"), at)
    }
    fn child_local_for_statement(
        &mut self,
        frame: &mut Frame<'a>,
        mut child: Flow,
        at: Span,
    ) -> Result<Option<Outcome>, Diagnostic> {
        let local = self.flow_local(&mut child, at)?;
        self.flow_merge(&mut frame.flow, child, at)?;
        Ok(local)
    }
    fn statement_result(
        &mut self,
        frame: Frame<'a>,
        statement: &Statement,
        mut flow: Flow,
        at: Span,
    ) -> Result<Instruction<'a>, Diagnostic> {
        for outcome in &mut flow.outcomes {
            self.charge(1, at)?;
            if outcome.exit != Exit::Local {
                continue;
            }
            match statement {
                Statement::Let(binding, _) => {
                    self.bind(outcome.state.environment, binding.id, outcome.value, at)?;
                    self.remove(outcome.value, at)?;
                    outcome.value = self.unit(at)?;
                }
                Statement::Perform(_) => {
                    self.remove(outcome.value, at)?;
                    outcome.value = self.unit(at)?;
                }
                Statement::Return(_) => outcome.exit = Exit::Return,
                Statement::Yield(_, target) => outcome.exit = Exit::Yield(*target),
                Statement::Exit { kind, target, .. } => {
                    outcome.exit = match kind {
                        ast::LoopExit::Next => Exit::Next(*target),
                        ast::LoopExit::Finish => Exit::Finish(*target),
                        ast::LoopExit::Skip => Exit::Skip(*target),
                        ast::LoopExit::Stop => Exit::Stop(*target),
                    }
                }
                Statement::ForEach { .. } => unreachable!(),
            }
        }
        self.frame_finish(frame, flow, at)
    }
}
