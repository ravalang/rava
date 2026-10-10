//! Expression operands preserve written order and exact nonlocal destinations.
use super::*;
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    fn strict_child(expression: &'a Expr, index: usize) -> Option<&'a Expr> {
        match &expression.kind {
            Kind::Construct { payload, .. } => payload.as_deref().filter(|_| index == 0),
            Kind::Record(fields) => fields.get(index).map(|(_, e)| e),
            Kind::List(items) => items.get(index),
            Kind::Pair(left, right) | Kind::Binary(_, left, right) => match index {
                0 => Some(left),
                1 => Some(right),
                _ => None,
            },
            Kind::Project(value, ..)
            | Kind::Unary(_, value)
            | Kind::Coerce(value)
            | Kind::Propagate(value, _) => Some(value.as_ref()).filter(|_| index == 0),
            Kind::Extract(value, index_value) => {
                if let Some(index_value) = index_value {
                    match index {
                        0 => Some(index_value),
                        1 => Some(value),
                        _ => None,
                    }
                } else {
                    Some(value.as_ref()).filter(|_| index == 0)
                }
            }
            Kind::Function {
                target: Target::Local(value),
                ..
            } => Some(value.as_ref()).filter(|_| index == 0),
            Kind::Call {
                target: Target::Local(target),
                arguments,
            } => {
                if index == 0 {
                    Some(target)
                } else {
                    arguments.get(index - 1).map(|(_, e)| e)
                }
            }
            Kind::Call { arguments, .. } => arguments.get(index).map(|(_, e)| e),
            _ => None,
        }
    }
    fn child_local(
        &mut self,
        frame: &mut Frame<'a>,
        mut child: Flow,
        at: Span,
    ) -> Result<Option<Outcome>, Diagnostic> {
        let local = self.flow_local(&mut child, at)?;
        self.flow_merge(&mut frame.flow, child, at)?;
        Ok(local)
    }
    pub(super) fn expression(
        &mut self,
        mut frame: Frame<'a>,
        expression: &'a Expr,
        child: Option<Flow>,
    ) -> Result<Instruction<'a>, Diagnostic> {
        let at = expression.span;
        if frame.phase == 0
            && frame.index == 0
            && child.is_none()
            && matches!(
                expression.kind,
                Kind::Construct { .. } | Kind::Record(_) | Kind::List(_) | Kind::Pair(..)
            )
        {
            let environment = frame
                .state
                .as_ref()
                .expect("aggregate input state")
                .environment;
            if let Some(value) = self.pure_aggregate(environment, expression, frame.depth)? {
                let state = frame.state.take().expect("aggregate input owner");
                let result = self.flow_one(state, value, at)?;
                return self.frame_finish(frame, result, at);
            }
        }
        match &expression.kind {
            Kind::Project(input, name, _) if matches!(input.kind, Kind::Binding(_)) => {
                let Kind::Binding(binding) = &input.kind else {
                    unreachable!("bound projection input")
                };
                self.charge(2, input.span)?;
                if frame.depth + 1 > 512 {
                    return Err(type_diagnostics::limit(
                        "task checked IR levels",
                        512,
                        frame.depth + 1,
                        "R058",
                        input.span,
                    ));
                }
                let state = frame.state.take().expect("bound projection state");
                let value = self.binding_project(state.environment, binding, name, at)?;
                let result = self.flow_one(state, value, at)?;
                return self.frame_finish(frame, result, at);
            }
            Kind::Conditional(condition, left, right) => {
                return match frame.phase {
                    0 => {
                        let state = frame.state.take().expect("conditional input");
                        let depth = frame.depth + 1;
                        frame.phase = 20;
                        Ok(Instruction::Child(
                            frame,
                            Node::Expr(condition),
                            state,
                            depth,
                        ))
                    }
                    20 => {
                        let Some(local) =
                            self.child_local(&mut frame, child.expect("condition flow"), at)?
                        else {
                            return self.frame_finish(frame, Flow::default(), at);
                        };
                        let state = self.state_copy(&local.state, at)?;
                        frame.saved = Some(local);
                        let depth = frame.depth + 1;
                        frame.phase = 21;
                        Ok(Instruction::Child(frame, Node::Expr(left), state, depth))
                    }
                    21 => {
                        self.flow_merge(&mut frame.flow, child.expect("left branch"), at)?;
                        self.charge(2, at)?;
                        // The left branch owns its copy; the last branch can
                        // consume the untouched original state.
                        let saved = frame.saved.take().expect("conditional base");
                        self.remove(saved.value, at)?;
                        let state = saved.state;
                        let depth = frame.depth + 1;
                        frame.phase = 22;
                        Ok(Instruction::Child(frame, Node::Expr(right), state, depth))
                    }
                    _ => {
                        self.flow_merge(&mut frame.flow, child.expect("right branch"), at)?;
                        self.frame_finish(frame, Flow::default(), at)
                    }
                };
            }
            Kind::Match {
                subject,
                arms,
                target,
            } => {
                if frame.phase == 0 {
                    let state = frame.state.take().expect("match input");
                    let depth = frame.depth + 1;
                    frame.phase = 30;
                    return Ok(Instruction::Child(frame, Node::Expr(subject), state, depth));
                }
                if frame.phase == 30 {
                    let Some(local) =
                        self.child_local(&mut frame, child.expect("match subject"), at)?
                    else {
                        return self.frame_finish(frame, Flow::default(), at);
                    };
                    frame.saved = Some(local);
                    frame.phase = 31;
                } else if let Some(mut child) = child {
                    for outcome in &mut child.outcomes {
                        self.charge(1, at)?;
                        if outcome.exit == Exit::Yield(*target) {
                            outcome.exit = Exit::Local;
                        }
                    }
                    self.flow_merge(&mut frame.flow, child, at)?;
                    frame.index += 1;
                }
                if frame.index == arms.len() {
                    return self.frame_finish(frame, Flow::default(), at);
                }
                self.charge(6, at)?;
                let source = frame.saved.as_ref().expect("match subject owner");
                let final_arm = frame.index + 1 == arms.len();
                let state = if final_arm {
                    None
                } else {
                    Some(self.state_copy(&source.state, at)?)
                };
                self.pattern(
                    &arms[frame.index].pattern,
                    source.value,
                    state.as_ref().unwrap_or(&source.state).environment,
                    at,
                )?;
                // Pattern binding finishes before the saved subject is retired.
                // Every preceding arm already owns its independent state.
                let state = if let Some(state) = state {
                    state
                } else {
                    let saved = frame.saved.take().expect("final match subject owner");
                    self.remove(saved.value, at)?;
                    saved.state
                };
                let depth = frame.depth;
                let node = Node::Arm(&arms[frame.index]);
                return Ok(Instruction::Child(frame, node, state, depth));
            }
            Kind::Pipeline {
                initial,
                stages,
                subject,
                result,
            } => {
                if frame.phase == 0 {
                    let state = frame.state.take().expect("pipeline input");
                    let depth = frame.depth + 1;
                    frame.phase = 40;
                    return Ok(Instruction::Child(frame, Node::Expr(initial), state, depth));
                }
                if frame.phase == 42 {
                    return self.frame_finish(frame, child.expect("pipeline result"), at);
                }
                let Some(local) =
                    self.child_local(&mut frame, child.expect("pipeline stage"), at)?
                else {
                    return self.frame_finish(frame, Flow::default(), at);
                };
                if frame.phase == 41 {
                    frame.index += 1;
                }
                let binding = stages
                    .get(frame.index)
                    .map_or(subject, |(binding, _)| binding);
                self.bind(local.state.environment, binding.id, local.value, at)?;
                self.remove(local.value, at)?;
                let next = if let Some((_, stage)) = stages.get(frame.index) {
                    frame.phase = 41;
                    stage
                } else {
                    frame.phase = 42;
                    result
                };
                let depth = frame.depth + 1;
                return Ok(Instruction::Child(
                    frame,
                    Node::Expr(next),
                    local.state,
                    depth,
                ));
            }
            Kind::Repeat {
                state,
                initial,
                body,
                target,
            } => {
                if frame.phase == 0 {
                    let input = frame.state.take().expect("repeat input");
                    let depth = frame.depth + 1;
                    frame.phase = 50;
                    return Ok(Instruction::Child(frame, Node::Expr(initial), input, depth));
                }
                if frame.phase == 50 {
                    let Some(local) =
                        self.child_local(&mut frame, child.expect("repeat initial"), at)?
                    else {
                        return self.frame_finish(frame, Flow::default(), at);
                    };
                    self.prune(local.value, at)?;
                    self.charge(1, at)?;
                    if frame.flow.outcomes.is_empty() {
                        if let Some(flow) = self.cached_repeat(expression, frame.depth, &local)? {
                            self.drop_outcome(local, at)?;
                            return self.frame_finish(frame, flow, at);
                        }
                        #[cfg(test)]
                        let route = !self.ordinary_repeats;
                        #[cfg(not(test))]
                        let route = true;
                        if route
                            && let Some(flow) =
                                self.routed_repeat(expression, frame.depth, &local)?
                        {
                            let mut initial = Some(local);
                            self.retain_repeat(expression, frame.depth, &mut initial, &flow)?;
                            return self.frame_finish(frame, flow, at);
                        }
                        if self.pure_repeat(body, frame.depth, at)? {
                            frame.saved = Some(self.copy_outcome(&local, at)?);
                        }
                    }
                    frame.inherited = local.state.repeated;
                    frame.head = Some(local);
                    frame.phase = 51;
                } else {
                    let mut changed = false;
                    let mut child = child.expect("repeat body");
                    for mut outcome in child.outcomes.drain(..) {
                        self.charge(1, at)?;
                        match outcome.exit {
                            Exit::Next(id) if id == *target => {
                                self.prune(outcome.value, at)?;
                                let head = frame.head.as_mut().expect("repeat head");
                                let value_changed =
                                    self.join_value_in_place(head.value, outcome.value, at)?;
                                let cells = self.join(head.state.cells, outcome.state.cells, at)?;
                                changed |=
                                    value_changed || !self.same(head.state.cells, cells, 2, at)?;
                                // Only the explicit state and Cell store feed the
                                // fixed point. Each iteration starts in the original
                                // lexical environment, with a fresh state binding.
                                let old_cells = std::mem::replace(&mut head.state.cells, cells);
                                self.remove(old_cells, at)?;
                                self.drop_outcome(outcome, at)?;
                            }
                            Exit::Finish(id) if id == *target => {
                                let environment = self.copy(
                                    frame
                                        .head
                                        .as_ref()
                                        .expect("repeat lexical environment")
                                        .state
                                        .environment,
                                    at,
                                )?;
                                let body_environment =
                                    std::mem::replace(&mut outcome.state.environment, environment);
                                self.remove(body_environment, at)?;
                                outcome.exit = Exit::Local;
                                outcome.state.repeated = frame.inherited;
                                self.flow_add(&mut frame.flow, outcome, at)?;
                            }
                            Exit::Local => self.drop_outcome(outcome, at)?,
                            _ => {
                                outcome.state.repeated = frame.inherited;
                                self.flow_add(&mut frame.flow, outcome, at)?;
                            }
                        }
                    }
                    self.drop_vector(child.outcomes);
                    if !changed {
                        if frame.saved.is_some() {
                            self.retain_repeat(
                                expression,
                                frame.depth,
                                &mut frame.saved,
                                &frame.flow,
                            )?;
                        }
                        return self.frame_finish(frame, Flow::default(), at);
                    }
                }
                let head = frame.head.as_ref().expect("repeat admitted head");
                let mut next = self.state_copy(&head.state, at)?;
                next.repeated = true;
                self.bind(next.environment, state.id, head.value, at)?;
                frame.index += 1;
                let depth = frame.depth;
                return Ok(Instruction::Child(frame, Node::Body(body, at), next, depth));
            }
            _ => {}
        }
        if let Some(child) = child {
            let Some(local) = self.child_local(&mut frame, child, at)? else {
                return self.frame_finish(frame, Flow::default(), at);
            };
            self.grow(&mut frame.values, at)?;
            self.charge(2, at)?;
            frame.values.push(local.value);
            frame.state = Some(local.state);
            frame.index += 1;
            if let Kind::Binary(operation, _, _) = &expression.kind
                && matches!(operation, ast::Binary::And | ast::Binary::Or)
                && frame.index == 1
            {
                let state =
                    self.state_copy(frame.state.as_ref().expect("short circuit state"), at)?;
                let value = self.unit(at)?;
                self.flow_add(
                    &mut frame.flow,
                    Outcome {
                        exit: Exit::Local,
                        value,
                        state,
                    },
                    at,
                )?;
            }
        }
        if let Some(next) = Self::strict_child(expression, frame.index) {
            let state = frame.state.take().expect("strict operand state");
            let depth = frame.depth + 1;
            frame.phase = 1;
            return Ok(Instruction::Child(frame, Node::Expr(next), state, depth));
        }
        let state = frame
            .state
            .take()
            .ok_or_else(|| failure("A completing expression needs its local state.", at))?;
        let mut values = std::mem::take(&mut frame.values);
        let value = match &expression.kind {
            Kind::Missing(_) => {
                return Err(failure(
                    "Task analysis requires a complete checked expression.",
                    at,
                ));
            }
            Kind::Literal(_) => self.unit(at)?,
            Kind::Binding(binding) => self.binding(state.environment, binding, at)?,
            Kind::Construct { .. } | Kind::List(_) | Kind::Record(_) | Kind::Pair(..) => {
                self.aggregate_operands(&values, &expression.kind, at)?
            }
            Kind::Project(_, name, _) => self.project(values[0], name, at)?,
            Kind::Coerce(_) => self.copy(values[0], at)?,
            Kind::Unary(..) | Kind::Binary(..) => self.unit(at)?,
            Kind::Function {
                target: Target::Named(ordinal, arguments),
                ..
            } => {
                let result = self.function_value(expression, *ordinal, arguments, state)?;
                for id in values.drain(..) {
                    self.remove(id, at)?;
                }
                self.drop_vector(values);
                return self.frame_finish(frame, result, at);
            }
            Kind::Function {
                target: Target::Local(_),
                ..
            } => self.copy(values[0], at)?,
            Kind::Function { .. } => self.unit(at)?,
            Kind::Call { target, arguments } => {
                let offset = usize::from(matches!(target, Target::Local(_)));
                let local = if offset == 1 { Some(values[0]) } else { None };
                let result = self.invoke(
                    expression,
                    target,
                    arguments,
                    &values[offset..],
                    local,
                    state,
                )?;
                for id in values.drain(..) {
                    self.remove(id, at)?;
                }
                self.drop_vector(values);
                return self.frame_finish(frame, result, at);
            }
            Kind::Propagate(..) => {
                let success = self.element(values[0], at)?;
                let failure_value = self.copy(values[0], at)?;
                let failed_state = self.state_copy(&state, at)?;
                self.flow_add(
                    &mut frame.flow,
                    Outcome {
                        exit: Exit::Return,
                        value: failure_value,
                        state: failed_state,
                    },
                    at,
                )?;
                success
            }
            Kind::Extract(..) => {
                let child = self.element(*values.last().expect("extract input"), at)?;
                let root = self.unit(at)?;
                self.aggregate(root, child, None, at)?;
                self.remove(child, at)?;
                root
            }
            Kind::Conditional(..)
            | Kind::Match { .. }
            | Kind::Pipeline { .. }
            | Kind::Repeat { .. } => unreachable!("specialized continuation"),
        };
        for id in values.drain(..) {
            self.remove(id, at)?;
        }
        self.drop_vector(values);
        let result = self.flow_one(state, value, at)?;
        self.frame_finish(frame, result, at)
    }
    fn pattern(
        &mut self,
        pattern: &'a Pattern,
        value: ScratchId,
        environment: ScratchId,
        at: Span,
    ) -> Result<(), Diagnostic> {
        match pattern {
            Pattern::Bind(binding) => self.bind(environment, binding.id, value, at)?,
            Pattern::Case {
                payload: Some(payload),
                ..
            } => {
                let item = self.element(value, at)?;
                self.pattern(payload, item, environment, at)?;
                self.remove(item, at)?;
            }
            Pattern::Fields(fields, _) => {
                for (name, binding) in fields {
                    let child = self.project(value, name, at)?;
                    self.bind(environment, binding.id, child, at)?;
                    self.remove(child, at)?;
                }
            }
            Pattern::Cons { head, tail, .. } => {
                let child = self.element(value, at)?;
                self.bind(environment, head.id, child, at)?;
                self.bind(environment, tail.id, value, at)?;
                self.remove(child, at)?;
            }
            Pattern::Pair { left, right, .. } => {
                for (name, side) in [("left", left), ("right", right)] {
                    let child = self.project(value, name, at)?;
                    self.pattern(side, child, environment, at)?;
                    self.remove(child, at)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn arm(
        &mut self,
        mut frame: Frame<'a>,
        arm: &'a Arm,
        child: Option<Flow>,
    ) -> Result<Instruction<'a>, Diagnostic> {
        let at = arm.span;
        if frame.phase == 2 {
            return self.frame_finish(frame, child.expect("arm body"), at);
        }
        if let Some(child) = child {
            let Some(local) = self.child_local(&mut frame, child, at)? else {
                return self.frame_finish(frame, Flow::default(), at);
            };
            self.remove(local.value, at)?;
            frame.state = Some(local.state);
        }
        let state = frame.state.take().expect("arm local state");
        if frame.phase == 0
            && let Some(guard) = &arm.guard
        {
            frame.phase = 1;
            let depth = frame.depth + 1;
            return Ok(Instruction::Child(frame, Node::Expr(guard), state, depth));
        }
        frame.phase = 2;
        let depth = frame.depth;
        Ok(Instruction::Child(
            frame,
            Node::Body(&arm.body, at),
            state,
            depth,
        ))
    }
}
