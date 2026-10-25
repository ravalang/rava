//! Settled results receive a fresh complete pass before any boundary conclusion.
use super::*;
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    pub(super) fn seed(&mut self, at: Span) -> Result<(), Diagnostic> {
        let http_transfer = self
            .roots
            .iter()
            .any(|root| has_http_transfer(root.view.checker()))
            || self
                .store
                .is_some_and(|store| store.views().any(|view| has_http_transfer(view.checker())));
        for index in 0..self.roots.len() {
            self.charge(3, at)?;
            let function = self.roots[index];
            let span = function.body().span;
            // Task dispatch and HTTP serving create isolated child runtimes.
            // Pure helpers are reached through their checked caller contexts.
            if !transfer_root(function.body(), http_transfer) {
                continue;
            }
            if self.generated_entry_forwarder(index, span)? {
                continue;
            }
            self.function = Some(function);
            self.key = None;
            let retained = self.all_live();
            let facts = types::formal_facts(
                function,
                retained,
                span,
                &mut self.worklist.storage_session(),
            )?;
            let facts = self.adopt_generics(facts, span)?;
            self.generic = Some(facts);
            let environment = self.empty_environment(span)?;
            let cells = self.empty_store(span)?;
            for parameter in &function.body().parameters {
                self.charge(1, parameter.binding.span)?;
                let value = self.typed(&parameter.binding.ty, parameter.binding.span)?;
                self.bind(
                    environment,
                    parameter.binding.id,
                    value,
                    parameter.binding.span,
                )?;
                self.remove(value, parameter.binding.span)?;
            }
            for binding in &function.body().captures {
                self.charge(1, binding.span)?;
                let value = self.typed(&binding.ty, binding.span)?;
                self.bind(environment, binding.id, value, binding.span)?;
                self.remove(value, binding.span)?;
            }
            let scratch = self.scratch();
            self.charge(5, span)?;
            self.worklist.request_with_generics(
                function,
                self.arena.environment(environment, span)?,
                self.arena.generics(facts, span)?,
                self.arena.store(cells, span)?,
                None,
                span,
                false,
                scratch,
            )?;
            self.remove(environment, span)?;
            self.remove(cells, span)?;
            self.remove(facts, span)?;
            self.generic = None;
        }
        self.function = None;
        Ok(())
    }
    pub(super) fn visit(&mut self, key: TransferKey, at: Span) -> Result<(), Diagnostic> {
        self.charge(5, at)?;
        let entry = self
            .worklist
            .view(key)
            .ok_or_else(|| failure("Replay needs its previously requested exact body.", at))?;
        let function = entry.function();
        let repeated = entry.repeated();
        let at = function.body().span;
        self.key = Some(key);
        self.function = Some(function);
        let scratch = self.scratch();
        let incoming = self.worklist.copy_incoming(key, scratch, at)?;
        let external = self.external() + incoming.metadata_bytes();
        let mut incoming = Some(incoming);
        let environment = self.arena.adopt_environment(
            &mut incoming,
            external,
            at,
            &mut self.worklist.storage_session(),
        )?;
        let scratch = self.scratch();
        let cells = self.worklist.copy_incoming_cells(key, scratch, at)?;
        let external = self.external() + cells.metadata_bytes();
        let mut cells = Some(cells);
        let cells = self.arena.adopt_store(
            &mut cells,
            external,
            at,
            &mut self.worklist.storage_session(),
        )?;
        let scratch = self.scratch();
        let facts = self.worklist.copy_incoming_generics(key, scratch, at)?;
        let facts = self.adopt_generics(facts, at)?;
        self.generic = Some(facts);
        let mut flow = self.execute(
            &function.body().body,
            State {
                environment,
                cells,
                repeated,
            },
            at,
        )?;
        let mut result = None;
        for outcome in flow.outcomes.drain(..) {
            self.charge(2, at)?;
            if !matches!(outcome.exit, Exit::Local | Exit::Return) {
                return Err(failure(
                    "A lexical control destination cannot escape its checked function.",
                    at,
                ));
            }
            if let Some(previous) = result {
                let previous: Outcome = previous;
                let value = self.join(previous.value, outcome.value, at)?;
                let cells = self.join(previous.state.cells, outcome.state.cells, at)?;
                self.drop_outcome(previous, at)?;
                self.remove(outcome.value, at)?;
                self.remove(outcome.state.cells, at)?;
                result = Some(Outcome {
                    exit: Exit::Return,
                    value,
                    state: State {
                        environment: outcome.state.environment,
                        cells,
                        repeated,
                    },
                });
            } else {
                result = Some(outcome);
            }
        }
        self.drop_vector(flow.outcomes);
        let result = match result {
            Some(outcome) => {
                self.remove(outcome.state.environment, at)?;
                Some((outcome.value, outcome.state.cells))
            }
            None => None,
        };
        let scratch = self.scratch();
        self.charge(4, at)?;
        if let Some((value, cells)) = result {
            self.worklist.publish(
                key,
                true,
                self.arena.value(value, at)?,
                self.arena.store(cells, at)?,
                scratch,
                at,
            )?;
            self.remove(value, at)?;
            self.remove(cells, at)?;
        } else {
            self.worklist.publish(
                key,
                false,
                &Value::default(),
                &CellStore::new(),
                scratch,
                at,
            )?;
        }
        self.remove(facts, at)?;
        self.generic = None;
        self.key = None;
        self.function = None;
        Ok(())
    }
    fn discard_observations(&mut self, at: Span) -> Result<(), Diagnostic> {
        let mut observations = std::mem::take(&mut self.observations);
        for observation in observations.drain(..) {
            self.charge(1, at)?;
            self.remove(observation.value, at)?;
        }
        self.drop_vector(observations);
        Ok(())
    }
    pub(super) fn settle(&mut self, at: Span) -> Result<(), Diagnostic> {
        loop {
            self.replay = false;
            loop {
                let scratch = self.scratch();
                let Some(key) = self.worklist.next(scratch, at)? else {
                    break;
                };
                self.visit(key, at)?;
            }
            self.discard_observations(at)?;
            self.replay = true;
            let mut ordinal = 0usize;
            while let Some(key) = self.worklist.discovery_key(ordinal) {
                self.charge(2, at)?;
                self.visit(key, at)?;
                ordinal += 1;
            }
            self.charge(1, at)?;
            if self.worklist.settled() {
                for index in 0..ordinal {
                    self.charge(3, at)?;
                    let key = self
                        .worklist
                        .discovery_key(index)
                        .expect("settled discovery");
                    if self
                        .worklist
                        .view(key)
                        .is_none_or(|entry| !entry.published())
                    {
                        return Err(failure(
                            "Final replay needs every reached result published.",
                            at,
                        ));
                    }
                }
                return Ok(());
            }
        }
    }
    pub(super) fn conclusions(
        &mut self,
        at: Span,
    ) -> Result<DeclarationChecks<'a, 'm>, Diagnostic> {
        let mut obligations = Vec::new();
        for index in 0..self.observations.len() {
            self.charge(2, at)?;
            let observation = &self.observations[index];
            let value = observation.value;
            let source = observation.source;
            let operation = observation.operation;
            let reason = observation.reason;
            let callback = observation.callback;
            let function = observation.function;
            let key = observation.key;
            let retained = self.all_live();
            let inspection = self.worklist.storage_session().inspect(
                self.arena.value(value, source.span)?,
                retained,
                source.span,
            )?;
            self.reserve(inspection.metadata_bytes(), source.span)?;
            if inspection.value().local {
                return Err(self.boundary(
                    function,
                    source,
                    operation,
                    reason,
                    callback,
                    inspection.value(),
                    value,
                )?);
            }
            if !inspection.value().dependencies.is_empty() {
                let scratch = self.scratch();
                if !self
                    .worklist
                    .declaration_context(key, scratch, source.span)?
                {
                    return Err(failure(
                        "A concrete task boundary needs all actual generic dependencies discharged.",
                        source.span,
                    ));
                }
                let mut dependencies = Vec::new();
                for atom in &inspection.value().dependencies {
                    self.grow(&mut dependencies, source.span)?;
                    self.charge(4, source.span)?;
                    dependencies.push(*atom);
                }
                self.grow(&mut obligations, source.span)?;
                self.charge(7, source.span)?;
                obligations.push(FormalObligation {
                    key,
                    function,
                    source,
                    operation,
                    reason,
                    callback,
                    dependencies,
                });
            }
            let bytes = inspection.metadata_bytes();
            drop(inspection);
            self.release(bytes);
        }
        let retained = self.all_live();
        let report =
            self.worklist
                .storage_session()
                .copy_obligations(&obligations, retained, at)?;
        for obligation in &mut obligations {
            let deps = std::mem::take(&mut obligation.dependencies);
            self.drop_vector(deps);
        }
        self.drop_vector(obligations);
        self.discard_observations(at)?;
        Ok(DeclarationChecks {
            obligations: report,
        })
    }
}
