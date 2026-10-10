//! Exact pure loop transfers retain every completed control outcome.
use super::*;

pub(super) struct RepeatMemo<'a, 'm> {
    function: TaskFunction<'a, 'm>,
    key: TransferKey,
    expression: &'a Expr,
    depth: usize,
    input: Outcome,
    facts: ScratchId,
    flow: Flow,
}

pub(super) fn workspace() -> usize {
    size_of::<RepeatMemo<'_, '_>>()
        + size_of::<Vec<RepeatMemo<'_, '_>>>()
        + size_of::<Vec<(Node<'_>, usize)>>()
        + size_of::<[(Node<'_>, usize); 2]>()
        + size_of::<[Outcome; 2]>()
        + size_of::<Option<State>>()
        + size_of::<Flow>()
        + size_of::<[ScratchId; 6]>()
        + size_of::<[usize; 6]>()
        + size_of::<std::iter::Rev<std::slice::Iter<'_, Statement>>>()
        + size_of::<Option<&Statement>>()
        + size_of::<std::iter::Rev<std::slice::Iter<'_, Arm>>>()
        + size_of::<Option<&Arm>>()
        + size_of::<std::iter::Rev<std::slice::Iter<'_, (String, Expr)>>>()
        + size_of::<Option<&(String, Expr)>>()
        + size_of::<std::iter::Rev<std::slice::Iter<'_, Expr>>>()
        + size_of::<Option<&Expr>>()
        + size_of::<std::slice::Iter<'_, Outcome>>()
        + size_of::<Option<&Outcome>>()
}

impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    fn exact_repeat_input(
        &mut self,
        left: ScratchId,
        right: ScratchId,
        kind: u8,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        self.charge(6, at)?;
        let retained = self.all_live();
        let mut session = self.worklist.storage_session();
        let result = match kind {
            0 => session.exact_value(
                self.arena.value(left, at)?,
                self.arena.value(right, at)?,
                retained,
                at,
            )?,
            1 => session.exact_environment(
                self.arena.environment(left, at)?,
                self.arena.environment(right, at)?,
                retained,
                at,
            )?,
            2 => session.exact_store(
                self.arena.store(left, at)?,
                self.arena.store(right, at)?,
                retained,
                at,
            )?,
            3 => session.exact_generic_facts(
                self.arena.generics(left, at)?,
                self.arena.generics(right, at)?,
                retained,
                at,
            )?,
            _ => {
                return Err(failure(
                    "Repeat comparison needs its retained input kind.",
                    at,
                ));
            }
        };
        Ok(*result.value())
    }
    fn pure_push(
        &mut self,
        pending: &mut Vec<(Node<'a>, usize)>,
        node: Node<'a>,
        depth: usize,
    ) -> Result<(), Diagnostic> {
        self.grow(pending, node.span())?;
        self.charge(3, node.span())?;
        pending.push((node, depth));
        Ok(())
    }

    pub(super) fn pure_repeat(
        &mut self,
        body: &'a [Statement],
        depth: usize,
        at: Span,
    ) -> Result<bool, Diagnostic> {
        let mut pending = Vec::new();
        let result = (|| {
            self.pure_push(&mut pending, Node::Body(body, at), depth)?;
            while let Some((node, depth)) = pending.pop() {
                let at = node.span();
                self.charge(3, at)?;
                if depth > 512 {
                    return Ok(false);
                }
                match node {
                    Node::Body(body, _) => {
                        for statement in body.iter().rev() {
                            self.pure_push(&mut pending, Node::Statement(statement), depth + 1)?;
                        }
                    }
                    Node::Statement(statement) => match statement {
                        Statement::Let(_, value)
                        | Statement::Return(value)
                        | Statement::Yield(value, _)
                        | Statement::Perform(value) => {
                            self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                        }
                        Statement::Exit { value, .. } => {
                            if let Some(value) = value {
                                self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                            }
                        }
                        Statement::ForEach { .. } => return Ok(false),
                    },
                    Node::Arm(arm) => {
                        self.pure_push(&mut pending, Node::Body(&arm.body, at), depth)?;
                        if let Some(guard) = &arm.guard {
                            self.pure_push(&mut pending, Node::Expr(guard), depth + 1)?;
                        }
                    }
                    Node::Expr(expression) => match &expression.kind {
                        Kind::Literal(_) | Kind::Binding(_) => {}
                        Kind::Construct { payload, .. } => {
                            if let Some(payload) = payload {
                                self.pure_push(&mut pending, Node::Expr(payload), depth + 1)?;
                            }
                        }
                        Kind::Record(fields) => {
                            for (_, value) in fields.iter().rev() {
                                self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                            }
                        }
                        Kind::List(values) => {
                            for value in values.iter().rev() {
                                self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                            }
                        }
                        Kind::Project(value, ..)
                        | Kind::Unary(_, value)
                        | Kind::Coerce(value)
                        | Kind::Propagate(value, _) => {
                            self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                        }
                        Kind::Pair(left, right) | Kind::Binary(_, left, right) => {
                            self.pure_push(&mut pending, Node::Expr(right), depth + 1)?;
                            self.pure_push(&mut pending, Node::Expr(left), depth + 1)?;
                        }
                        Kind::Conditional(condition, left, right) => {
                            self.pure_push(&mut pending, Node::Expr(right), depth + 1)?;
                            self.pure_push(&mut pending, Node::Expr(left), depth + 1)?;
                            self.pure_push(&mut pending, Node::Expr(condition), depth + 1)?;
                        }
                        Kind::Match { subject, arms, .. } => {
                            for arm in arms.iter().rev() {
                                self.pure_push(&mut pending, Node::Arm(arm), depth)?;
                            }
                            self.pure_push(&mut pending, Node::Expr(subject), depth + 1)?;
                        }
                        Kind::Extract(value, index) => {
                            self.pure_push(&mut pending, Node::Expr(value), depth + 1)?;
                            if let Some(index) = index {
                                self.pure_push(&mut pending, Node::Expr(index), depth + 1)?;
                            }
                        }
                        Kind::Missing(_)
                        | Kind::Call { .. }
                        | Kind::Function { .. }
                        | Kind::Pipeline { .. }
                        | Kind::Repeat { .. } => return Ok(false),
                    },
                }
            }
            Ok(true)
        })();
        self.drop_vector(pending);
        result
    }

    pub(super) fn copy_outcome(
        &mut self,
        input: &Outcome,
        at: Span,
    ) -> Result<Outcome, Diagnostic> {
        self.charge(3, at)?;
        let value = self.copy(input.value, at)?;
        let state = self.state_copy(&input.state, at)?;
        Ok(Outcome {
            exit: input.exit,
            value,
            state,
        })
    }

    fn copy_repeat_flow(&mut self, index: usize, at: Span) -> Result<Flow, Diagnostic> {
        let mut result = Flow::default();
        let prepared = (|| {
            for ordinal in 0..self.repeats[index].flow.outcomes.len() {
                self.charge(7, at)?;
                let old = &self.repeats[index].flow.outcomes[ordinal];
                let borrowed = Outcome {
                    exit: old.exit,
                    value: old.value,
                    state: State {
                        environment: old.state.environment,
                        cells: old.state.cells,
                        repeated: old.state.repeated,
                    },
                };
                let copied = self.copy_outcome(&borrowed, at)?;
                self.grow(&mut result.outcomes, at)?;
                self.charge(2, at)?;
                result.outcomes.push(copied);
            }
            Ok(())
        })();
        if let Err(error) = prepared {
            self.drop_vector(result.outcomes);
            return Err(error);
        }
        Ok(result)
    }

    pub(super) fn cached_repeat(
        &mut self,
        expression: &'a Expr,
        depth: usize,
        input: &Outcome,
    ) -> Result<Option<Flow>, Diagnostic> {
        let at = expression.span;
        let function = self
            .function
            .ok_or_else(|| failure("Repeat needs its checked function.", at))?;
        let key = self
            .key
            .ok_or_else(|| failure("Repeat needs its invocation context.", at))?;
        let generic = self
            .generic
            .ok_or_else(|| failure("Repeat needs its ordered generic facts.", at))?;
        for index in (0..self.repeats.len()).rev() {
            self.charge(14, at)?;
            let old = &self.repeats[index];
            if old.function != function
                || old.key != key
                || !std::ptr::eq(old.expression, expression)
                || old.depth != depth
                || old.input.state.repeated != input.state.repeated
            {
                continue;
            }
            let (value, environment, cells, facts) = (
                old.input.value,
                old.input.state.environment,
                old.input.state.cells,
                old.facts,
            );
            if !self.exact_repeat_input(input.value, value, 0, at)?
                || !self.exact_repeat_input(input.state.environment, environment, 1, at)?
                || !self.exact_repeat_input(input.state.cells, cells, 2, at)?
                || !self.exact_repeat_input(generic, facts, 3, at)?
            {
                continue;
            }
            return self.copy_repeat_flow(index, at).map(Some);
        }
        Ok(None)
    }

    pub(super) fn retain_repeat(
        &mut self,
        expression: &'a Expr,
        depth: usize,
        input: &mut Option<Outcome>,
        flow: &Flow,
    ) -> Result<(), Diagnostic> {
        let at = expression.span;
        self.charge(6, at)?;
        if self.repeats.len() >= MAX_MATERIALIZED_TYPE_NODES {
            return Err(type_diagnostics::limit(
                "task repeat memo entries",
                MAX_MATERIALIZED_TYPE_NODES,
                self.repeats.len() + 1,
                "R058",
                at,
            ));
        }
        let function = self
            .function
            .ok_or_else(|| failure("Repeat needs its checked function.", at))?;
        let key = self
            .key
            .ok_or_else(|| failure("Repeat needs its invocation context.", at))?;
        let generic = self
            .generic
            .ok_or_else(|| failure("Repeat needs its ordered generic facts.", at))?;
        if input.is_none() {
            return Err(failure(
                "Repeat publication needs its complete initial snapshot.",
                at,
            ));
        }
        let facts = self.copy(generic, at)?;
        let mut candidate = Flow::default();
        let prepared = (|| {
            for outcome in &flow.outcomes {
                let copy = self.copy_outcome(outcome, at)?;
                self.grow(&mut candidate.outcomes, at)?;
                self.charge(2, at)?;
                candidate.outcomes.push(copy);
            }
            let mut repeats = std::mem::take(&mut self.repeats);
            let admitted = self
                .grow(&mut repeats, at)
                .and_then(|()| self.charge(10, at));
            self.repeats = repeats;
            admitted
        })();
        if let Err(error) = prepared {
            self.drop_vector(candidate.outcomes);
            return Err(error);
        }
        // Every fallible stage retains the caller's original snapshot and all
        // previous memo entries. Prepared arena owners remain counted on refusal.
        self.repeats.push(RepeatMemo {
            function,
            key,
            expression,
            depth,
            input: input.take().expect("admitted Repeat input"),
            facts,
            flow: candidate,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
