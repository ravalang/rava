//! Callback requests borrow submitting state and retain their own outgoing state.
use super::*;
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn observe(
        &mut self,
        source: &'a Expr,
        operation: &'a str,
        reason: Reason,
        value: ScratchId,
        callback: Option<TaskFunction<'a, 'm>>,
        at: Span,
    ) -> Result<(), Diagnostic> {
        if !self.replay {
            return Ok(());
        }
        let value = self.copy(value, at)?;
        let key = self
            .key
            .ok_or_else(|| failure("A task boundary needs its exact invocation.", at))?;
        let function = self
            .function
            .ok_or_else(|| failure("A task boundary needs its checked body.", at))?;
        let mut observations = std::mem::take(&mut self.observations);
        self.grow(&mut observations, at)?;
        self.charge(7, at)?;
        observations.push(Observation {
            key,
            function,
            source,
            operation,
            reason,
            value,
            callback,
        });
        self.observations = observations;
        Ok(())
    }
    pub(super) fn callbacks(
        &mut self,
        submission: &'a Expr,
        source: &'a Expr,
        operation: &'a str,
        jobs: ScratchId,
        state: &State,
        site: CallSite,
    ) -> Result<(), Diagnostic> {
        let at = submission.span;
        self.observe(source, operation, Reason::TaskCapture, jobs, None, at)?;
        let copied = self.copy(jobs, at)?;
        let external = self.external();
        let snapshot =
            self.arena
                .take_value(copied, external, at, &mut self.worklist.storage_session())?;
        self.reserve(snapshot.metadata_bytes(), at)?;
        let mut pending = Vec::new();
        let authored = match &source.kind {
            Kind::List(items) => Some(items.len()),
            _ => None,
        };
        if let Some(count) = authored {
            self.charge(2, at)?;
            if snapshot.value().items.len() != count {
                return Err(failure(
                    "Authored task items need their original positional inventory.",
                    at,
                ));
            }
            for (ordinal, value) in snapshot.value().items.iter().enumerate().rev() {
                self.grow(&mut pending, at)?;
                self.charge(2, at)?;
                pending.push((value, Some(ordinal), 0usize));
            }
        } else {
            self.grow(&mut pending, at)?;
            pending.push((snapshot.value(), None, 0));
        }
        let mut visited = 0usize;
        while let Some((value, position, depth)) = pending.pop() {
            self.charge(2, at)?;
            visited += 1;
            if depth > 128 {
                return Err(type_diagnostics::limit(
                    "task capture value levels",
                    128,
                    depth,
                    "R058",
                    at,
                ));
            }
            if visited > MAX_MATERIALIZED_TYPE_NODES {
                return Err(type_diagnostics::limit(
                    "task capture nodes",
                    MAX_MATERIALIZED_TYPE_NODES,
                    visited,
                    "R058",
                    at,
                ));
            }
            for closure in &value.closures {
                self.charge(3, at)?;
                let scratch = self.scratch();
                let callback_site = self
                    .worklist
                    .callback_site(site, source, position, scratch)?;
                let external = self.external();
                let captures = self.arena.insert_environment(
                    &closure.captures,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?;
                let external = self.external();
                let facts = self.arena.insert_generics(
                    &closure.generic_facts,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?;
                let worker = State {
                    environment: state.environment,
                    cells: state.cells,
                    repeated: state.repeated || position.is_none(),
                };
                if let Some((returned, outgoing)) = self.request_function(
                    closure.function,
                    captures,
                    facts,
                    &[],
                    &[],
                    &worker,
                    callback_site,
                    at,
                )? {
                    self.observe(
                        source,
                        operation,
                        Reason::TaskResult,
                        returned,
                        Some(closure.function),
                        at,
                    )?;
                    self.remove(returned, at)?;
                    self.remove(outgoing, at)?;
                }
                self.remove(captures, at)?;
                self.remove(facts, at)?;
            }
            for child in value.items.iter().rev() {
                self.grow(&mut pending, at)?;
                self.charge(1, at)?;
                pending.push((child, position, depth + 1));
            }
            for child in value.fields.values().rev() {
                self.grow(&mut pending, at)?;
                self.charge(1, at)?;
                pending.push((child, position, depth + 1));
            }
        }
        self.drop_vector(pending);
        let bytes = snapshot.metadata_bytes();
        drop(snapshot);
        self.release(bytes);
        self.charge(2, at)?;
        let fallback = self.task_result(&source.ty, at)?;
        self.observe(source, operation, Reason::TaskResult, fallback, None, at)?;
        self.remove(fallback, at)
    }
}
