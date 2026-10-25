//! Calls bind written arguments to each exact checked member and retain dependencies.
use super::*;
use crate::elaboration::checked_rows::store::StoredFunction;
const MAX_CAPTURE_INITIALIZERS: usize = 256;
pub(super) fn workspace() -> usize {
    type CaptureFrame<'a, 'm> = (
        // Both preparation helpers stay live while the next original
        // initializer recursively prepares its complete capture inventory.
        [TaskFunction<'a, 'm>; 3],
        [Option<TaskFunction<'a, 'm>>; 2],
        [&'a Binding; 2],
        [&'a str; 3],
        [&'a State; 2],
        [ScratchId; 12],
        Option<(ScratchId, ScratchId)>,
        CallSite,
        Option<CallSite>,
        [Span; 4],
        std::collections::btree_map::Iter<'a, String, Binding>,
        std::collections::btree_map::Iter<'a, String, usize>,
        [usize; 12],
        Result<Option<ScratchId>, Diagnostic>,
    );
    (MAX_CAPTURE_INITIALIZERS + 1) * size_of::<CaptureFrame<'_, '_>>()
}
struct Bodies<'a, 'm, 'originals> {
    local: Option<TaskFunction<'a, 'm>>,
    members: Option<&'a [StoredFunction]>,
    store: Option<&'a CheckedRowStore<'originals>>,
}
impl<'a, 'm> Bodies<'a, 'm, '_> {
    fn len(&self) -> usize {
        self.members
            .map_or(usize::from(self.local.is_some()), <[StoredFunction]>::len)
    }
    fn function(&self, index: usize, at: Span) -> Result<TaskFunction<'a, 'm>, Diagnostic> {
        if let Some(members) = self.members {
            let member = members
                .get(index)
                .ok_or_else(|| failure("An imported call needs its actual retained member.", at))?;
            Ok(TaskFunction::retained(
                self.store
                    .ok_or_else(|| {
                        failure("Imported task dispatch needs its live checked store.", at)
                    })?
                    .function(member, at)?,
            ))
        } else {
            self.local
                .filter(|_| index == 0)
                .ok_or_else(|| failure("A local call needs its exact checked body.", at))
        }
    }
}
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    fn bodies(
        &mut self,
        ordinal: usize,
        at: Span,
    ) -> Result<Bodies<'a, 'm, 'originals>, Diagnostic> {
        let caller = self
            .function
            .ok_or_else(|| failure("A call needs its current checked owner.", at))?;
        self.charge(
            16 + caller
                .view
                .checker()
                .signatures
                .len()
                .checked_ilog2()
                .unwrap_or(0) as usize,
            at,
        )?;
        if let Some(slot) = caller.view.imported_function(ordinal) {
            let store = self.store.ok_or_else(|| {
                failure(
                    "Imported task dispatch needs its exact live checked store.",
                    at,
                )
            })?;
            caller.view.callable(ordinal, at)?;
            Ok(Bodies {
                local: None,
                members: Some(store.members(slot.family(), at)?),
                store: Some(store),
            })
        } else {
            Ok(Bodies {
                local: Some(TaskFunction::new(caller.view, ordinal, at)?),
                members: None,
                store: None,
            })
        }
    }
    fn actuals(
        &mut self,
        callee: TaskFunction<'a, 'm>,
        arguments: &[Ty],
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        let caller = self
            .function
            .ok_or_else(|| failure("Generic actuals need their caller owner.", at))?;
        let generics = self
            .generic
            .ok_or_else(|| failure("Generic actuals need their caller ordinal facts.", at))?;
        self.charge(2, at)?;
        let retained = self.all_live();
        let input = self.arena.generics(generics, at)?;
        let facts = types::actual_facts(
            caller,
            input,
            callee,
            arguments,
            retained,
            at,
            &mut self.worklist.storage_session(),
        )?;
        self.adopt_generics(facts, at)
    }
    fn capture_environment(
        &mut self,
        function: TaskFunction<'a, 'm>,
        facts: ScratchId,
        state: &State,
        site: Option<CallSite>,
        at: Span,
        depth: usize,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        self.charge(3, at)?;
        if depth > MAX_CAPTURE_INITIALIZERS {
            return Err(type_diagnostics::limit(
                "task constant capture levels",
                MAX_CAPTURE_INITIALIZERS,
                depth,
                "R058",
                at,
            ));
        }
        let result = self.empty_environment(at)?;
        let same_owner = std::ptr::eq(
            function.view.checker(),
            self.function
                .ok_or_else(|| failure("Capture preparation needs its caller owner.", at))?
                .view
                .checker(),
        );
        for binding in &function.body().captures {
            self.charge(1 + binding.name.len(), at)?;
            let value = if same_owner {
                let external = self.external();
                match self.arena.copy_binding(
                    state.environment,
                    binding.id,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )? {
                    Some(value) => value,
                    None => self.typed_for(function, facts, &binding.ty, binding.span)?,
                }
            } else {
                let Some(value) = self.original_capture(
                    function,
                    binding,
                    state,
                    site.ok_or_else(|| {
                        failure("An original capture needs its actual caller role.", at)
                    })?,
                    depth + 1,
                )?
                else {
                    self.remove(result, at)?;
                    return Ok(None);
                };
                value
            };
            self.bind(result, binding.id, value, at)?;
            self.remove(value, at)?;
        }
        Ok(Some(result))
    }
    fn original_capture(
        &mut self,
        function: TaskFunction<'a, 'm>,
        binding: &'a Binding,
        state: &State,
        site: CallSite,
        depth: usize,
    ) -> Result<Option<ScratchId>, Diagnostic> {
        let at = binding.span;
        let checker = function.view.checker();
        let mut global = None;
        for (name, candidate) in &checker.globals {
            self.charge(3, at)?;
            if candidate.id == binding.id {
                self.charge(2 + name.len() + binding.name.len(), at)?;
                if candidate.span != binding.span || name != &binding.name {
                    return Err(failure(
                        "An imported capture needs its exact original global binding.",
                        at,
                    ));
                }
                global = Some(name.as_str());
                break;
            }
        }
        let name = global.ok_or_else(|| {
            failure(
                "An imported named callable needs its closed original global capture.",
                at,
            )
        })?;
        let mut initializer = None;
        for (spelling, ordinal) in &checker.names {
            self.charge(7 + spelling.len() + name.len(), at)?;
            if spelling.strip_prefix("$init:") == Some(name) {
                initializer = Some(TaskFunction::new(function.view, *ordinal, at)?);
                break;
            }
        }
        let initializer = initializer.ok_or_else(|| {
            failure(
                "An original global capture needs its checked initializer body.",
                at,
            )
        })?;
        self.charge(3, at)?;
        if !initializer.body().signature.rigids.is_empty()
            || !initializer.body().parameters.is_empty()
            || initializer.body().signature.effects != 0
        {
            return Err(failure(
                "An original constant initializer must remain pure and monomorphic.",
                at,
            ));
        }
        let retained = self.all_live();
        let facts = types::formal_facts(
            initializer,
            retained,
            at,
            &mut self.worklist.storage_session(),
        )?;
        let facts = self.adopt_generics(facts, at)?;
        let Some(captures) =
            self.capture_environment(initializer, facts, state, Some(site), at, depth)?
        else {
            self.remove(facts, at)?;
            return Ok(None);
        };
        // The dependency remains the actual caller's checked role. Its source
        // span is distinct from this original binding's diagnostic span.
        self.charge(1, at)?;
        let returned = self.request_function(
            initializer,
            captures,
            facts,
            &[],
            &[],
            state,
            site,
            site.span(),
        )?;
        self.remove(captures, at)?;
        self.remove(facts, at)?;
        if let Some((value, cells)) = returned {
            // A checked pure initializer has no State transfer. Its owned
            // result retains the exact original closures and capture facts.
            self.remove(cells, at)?;
            Ok(Some(value))
        } else {
            Ok(None)
        }
    }
    pub(super) fn function_value(
        &mut self,
        expression: &'a Expr,
        ordinal: usize,
        generic_arguments: &[Ty],
        state: State,
    ) -> Result<Flow, Diagnostic> {
        let bodies = self.bodies(ordinal, expression.span)?;
        let mut result = self.unit(expression.span)?;
        for index in 0..bodies.len() {
            self.charge(1, expression.span)?;
            let function = bodies.function(index, expression.span)?;
            let facts = self.actuals(function, generic_arguments, expression.span)?;
            self.charge(3, expression.span)?;
            let site = if !std::ptr::eq(
                function.view.checker(),
                self.function.expect("checked caller").view.checker(),
            ) && !function.body().captures.is_empty()
            {
                let key = self.key.ok_or_else(|| {
                    failure(
                        "A function value needs its actual caller invocation.",
                        expression.span,
                    )
                })?;
                Some(self.worklist.call_site(key, expression, self.scratch())?)
            } else {
                None
            };
            let Some(captures) =
                self.capture_environment(function, facts, &state, site, expression.span, 0)?
            else {
                self.remove(facts, expression.span)?;
                self.remove(result, expression.span)?;
                self.drop_state(state, expression.span)?;
                return Ok(Flow::default());
            };
            let external = self.external();
            let closure = self.arena.closure(
                function,
                captures,
                facts,
                external,
                expression.span,
                &mut self.worklist.storage_session(),
            )?;
            self.charge(1, expression.span)?;
            if index == 0 {
                self.remove(result, expression.span)?;
                result = closure;
            } else {
                let joined = self.join(result, closure, expression.span)?;
                self.remove(result, expression.span)?;
                self.remove(closure, expression.span)?;
                result = joined;
            }
            self.remove(captures, expression.span)?;
            self.remove(facts, expression.span)?;
        }
        self.flow_one(state, result, expression.span)
    }
    // Exact borrowed inputs keep caller, result and receipt ownership explicit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn request_function(
        &mut self,
        function: TaskFunction<'a, 'm>,
        captures: ScratchId,
        facts: ScratchId,
        labels: &'a [(String, Expr)],
        values: &[ScratchId],
        state: &State,
        site: CallSite,
        at: Span,
    ) -> Result<Option<(ScratchId, ScratchId)>, Diagnostic> {
        let env = self.copy(captures, at)?;
        if labels.len() != values.len() || function.body().parameters.len() != labels.len() {
            return Err(failure(
                "A checked call needs its complete labelled actual arguments.",
                at,
            ));
        }
        for parameter in &function.body().parameters {
            let mut found = None;
            for (index, (label, _)) in labels.iter().enumerate() {
                self.charge(1 + label.len() + parameter.label.len(), at)?;
                if *label == parameter.label {
                    found = Some(values[index]);
                    break;
                }
            }
            self.bind(
                env,
                parameter.binding.id,
                found.ok_or_else(|| {
                    failure("The checked parameter needs its exact authored label.", at)
                })?,
                at,
            )?;
        }
        let scratch = self.scratch();
        self.charge(6, at)?;
        let key = self.worklist.request_with_generics(
            function,
            self.arena.environment(env, at)?,
            self.arena.generics(facts, at)?,
            self.arena.store(state.cells, at)?,
            Some(site),
            at,
            state.repeated,
            scratch,
        )?;
        self.remove(env, at)?;
        let scratch = self.scratch();
        let returned = self.worklist.copy_returned(key, scratch, at)?;
        let Some(returned) = returned else {
            return Ok(None);
        };
        let value = self.adopt_value(returned, at)?;
        let scratch = self.scratch();
        let cells = self
            .worklist
            .copy_outgoing_cells(key, scratch, at)?
            .ok_or_else(|| {
                failure(
                    "A normally returning dependency needs its outgoing Cell owner.",
                    at,
                )
            })?;
        let external = self.external() + cells.metadata_bytes();
        let mut cells = Some(cells);
        let cells = self.arena.adopt_store(
            &mut cells,
            external,
            at,
            &mut self.worklist.storage_session(),
        )?;
        Ok(Some((value, cells)))
    }
    pub(super) fn invoke(
        &mut self,
        expression: &'a Expr,
        target: &'a Target,
        labels: &'a [(String, Expr)],
        values: &[ScratchId],
        local: Option<ScratchId>,
        state: State,
    ) -> Result<Flow, Diagnostic> {
        let at = expression.span;
        let caller = self
            .key
            .ok_or_else(|| failure("A call needs its exact transfer context.", at))?;
        let scratch = self.scratch();
        let site = self.worklist.call_site(caller, expression, scratch)?;
        let mut output = Flow::default();
        match target {
            Target::Named(ordinal, arguments) => {
                let bodies = self.bodies(*ordinal, at)?;
                for index in 0..bodies.len() {
                    self.charge(1, at)?;
                    let function = bodies.function(index, at)?;
                    let facts = self.actuals(function, arguments, at)?;
                    let Some(captures) =
                        self.capture_environment(function, facts, &state, Some(site), at, 0)?
                    else {
                        self.remove(facts, at)?;
                        continue;
                    };
                    if let Some((value, cells)) = self.request_function(
                        function, captures, facts, labels, values, &state, site, at,
                    )? {
                        let environment = self.copy(state.environment, at)?;
                        self.flow_add(
                            &mut output,
                            Outcome {
                                exit: Exit::Local,
                                value,
                                state: State {
                                    environment,
                                    cells,
                                    repeated: state.repeated,
                                },
                            },
                            at,
                        )?;
                    }
                    self.remove(captures, at)?;
                    self.remove(facts, at)?;
                }
            }
            Target::Local(_) => {
                let local = local.ok_or_else(|| {
                    failure(
                        "A local call needs its target evaluated before arguments.",
                        at,
                    )
                })?;
                let copy = self.copy(local, at)?;
                let external = self.external();
                let snapshot = self.arena.take_value(
                    copy,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?;
                self.reserve(snapshot.metadata_bytes(), at)?;
                let mut stack = Vec::new();
                self.grow(&mut stack, at)?;
                stack.push(snapshot.value());
                let mut count = 0;
                while let Some(value) = stack.pop() {
                    self.charge(1, at)?;
                    for closure in &value.closures {
                        count += 1;
                        self.charge(2, at)?;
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
                        if let Some((value, cells)) = self.request_function(
                            closure.function,
                            captures,
                            facts,
                            labels,
                            values,
                            &state,
                            site,
                            at,
                        )? {
                            let environment = self.copy(state.environment, at)?;
                            self.flow_add(
                                &mut output,
                                Outcome {
                                    exit: Exit::Local,
                                    value,
                                    state: State {
                                        environment,
                                        cells,
                                        repeated: state.repeated,
                                    },
                                },
                                at,
                            )?;
                        }
                        self.remove(captures, at)?;
                        self.remove(facts, at)?;
                    }
                    for child in value.fields.values().chain(value.items.iter()) {
                        self.grow(&mut stack, at)?;
                        self.charge(1, at)?;
                        stack.push(child);
                    }
                }
                self.drop_vector(stack);
                let bytes = snapshot.metadata_bytes();
                drop(snapshot);
                self.release(bytes);
                if count == 0 {
                    let value = self.typed(&expression.ty, at)?;
                    let environment = self.copy(state.environment, at)?;
                    let cells = self.copy(state.cells, at)?;
                    self.flow_add(
                        &mut output,
                        Outcome {
                            exit: Exit::Local,
                            value,
                            state: State {
                                environment,
                                cells,
                                repeated: state.repeated,
                            },
                        },
                        at,
                    )?;
                }
            }
            Target::Primitive(name, _) => {
                return self.primitive(expression, name, labels, values, state, site);
            }
            Target::Standard(intrinsic, _)
                if intrinsic.operation == rava_core::CollectionOp::HttpServe =>
            {
                for label in ["with", "handling"] {
                    let value = self.argument(labels, values, label, at)?;
                    let source = labels
                        .iter()
                        .find(|(name, _)| name == label)
                        .map(|(_, source)| source)
                        .ok_or_else(|| {
                            failure(
                                "Serving needs its checked context and handler arguments.",
                                at,
                            )
                        })?;
                    self.observe(source, "serve", Reason::TaskCapture, value, None, at)?;
                }
                let value = self.typed(&expression.ty, at)?;
                return self.flow_one(state, value, at);
            }
            Target::Standard(..) | Target::Adapter(..) => {
                let value = self.typed(&expression.ty, at)?;
                return self.flow_one(state, value, at);
            }
        }
        self.drop_state(state, at)?;
        Ok(output)
    }
    fn argument(
        &mut self,
        labels: &[(String, Expr)],
        values: &[ScratchId],
        name: &str,
        at: Span,
    ) -> Result<ScratchId, Diagnostic> {
        for (index, (label, _)) in labels.iter().enumerate() {
            self.charge(1 + label.len() + name.len(), at)?;
            if label == name {
                return values.get(index).copied().ok_or_else(|| {
                    failure("An argument needs its corresponding admitted value.", at)
                });
            }
        }
        Err(failure(
            "A checked primitive needs its declared argument label.",
            at,
        ))
    }
    fn primitive(
        &mut self,
        expression: &'a Expr,
        name: &'a str,
        labels: &'a [(String, Expr)],
        values: &[ScratchId],
        state: State,
        site: CallSite,
    ) -> Result<Flow, Diagnostic> {
        let at = expression.span;
        let value = match name {
            "new cell" => {
                let contents = self.argument(labels, values, "value", at)?;
                let key = self
                    .key
                    .ok_or_else(|| failure("A Cell allocation needs its exact invocation.", at))?;
                let allocation = CellSite {
                    owner: key.function.row,
                    allocation: super::site(at),
                    calls: Vec::new(),
                    context: Some(key),
                };
                let external = self.external();
                self.arena.create_cell(
                    state.cells,
                    contents,
                    &allocation,
                    state.repeated,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?
            }
            "write cell" => {
                let handles = self.argument(labels, values, "to", at)?;
                let contents = self.argument(labels, values, "value", at)?;
                let external = self.external();
                self.arena.write_cell(
                    state.cells,
                    handles,
                    contents,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?;
                self.unit(at)?
            }
            "read cell" => {
                let handles = self.argument(labels, values, "from", at)?;
                let fallback = self.typed(&expression.ty, at)?;
                let external = self.external();
                let value = self.arena.read_cell(
                    state.cells,
                    handles,
                    fallback,
                    external,
                    at,
                    &mut self.worklist.storage_session(),
                )?;
                self.remove(fallback, at)?;
                value
            }
            "run tasks" | "run until imperfect" => {
                let jobs = self.argument(labels, values, "in", at)?;
                let source = labels
                    .iter()
                    .find(|(label, _)| label == "in")
                    .map(|(_, expr)| expr)
                    .ok_or_else(|| {
                        failure("Task submission needs its original job expression.", at)
                    })?;
                self.callbacks(expression, source, name, jobs, &state, site)?;
                self.typed(&expression.ty, at)?
            }
            _ => {
                let mut result = self.typed(&expression.ty, at)?;
                if [
                    "append",
                    "concatenate",
                    "concatenate lists",
                    "collect perfect",
                    "partition outcomes",
                    "map outcomes",
                    "process sequentially",
                    "process until imperfect",
                    "unique values",
                    "ordered values",
                    "ordered entries",
                    "checked dictionary",
                ]
                .contains(&name)
                {
                    for value in values {
                        let next = self.join(result, *value, at)?;
                        self.remove(result, at)?;
                        result = next;
                    }
                }
                result
            }
        };
        self.flow_one(state, value, at)
    }
}
