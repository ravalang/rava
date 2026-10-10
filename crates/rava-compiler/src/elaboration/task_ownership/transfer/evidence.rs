//! Registered task evidence is admitted beside settled observations and rows.
use super::super::storage::report::Inspection;
use super::*;
use crate::package::interface::admission::Budget;
use rava_source::diagnostic::{Explanation, Knowledge};
use std::cell::{Cell, RefCell};

pub(super) fn workspace() -> usize {
    size_of::<Diagnostic>()
        + size_of::<Explanation>()
        + size_of::<[Option<TaskFunction<'_, '_>>; 4]>()
        + size_of::<presentation::Presentation<'_>>() * 2
        + size_of::<Ty>()
        + size_of::<[String; 5]>()
        + size_of::<Cell<usize>>()
        + size_of::<RefCell<Budget>>()
        + size_of::<[usize; 10]>()
}
impl<'roots, 'a, 'm, 'originals> Transfer<'roots, 'a, 'm, 'originals> {
    fn text(&mut self, input: &str, at: Span) -> Result<String, Diagnostic> {
        self.charge(1 + input.len(), at)?;
        self.reserve(input.len(), at)?;
        let mut result = String::new();
        result.try_reserve_exact(input.len()).map_err(|_| {
            type_diagnostics::limit(
                "task summary metadata bytes",
                MAXIMUM,
                MAXIMUM + 1,
                "R058",
                at,
            )
        })?;
        self.reserve(result.capacity() - input.len(), at)?;
        result.push_str(input);
        Ok(result)
    }
    fn render_peak(&mut self, budget: &RefCell<Budget>) {
        let peak = budget.borrow().peak();
        let session = self.worklist.storage_session();
        *session.peak = (*session.peak).max(peak);
    }
    fn surface(
        &mut self,
        function: TaskFunction<'a, 'm>,
        ty: &Ty,
        at: Span,
    ) -> Result<String, Diagnostic> {
        self.charge(1, at)?;
        let budget = RefCell::new(Budget::package(MAXIMUM, at, "task evidence metadata bytes"));
        budget.borrow_mut().reserve(self.all_live())?;
        let before = self.worklist.work();
        let cursor = Cell::new(before);
        let original = function.view.checker().presentation_context();
        let context = presentation::Context {
            names: original.names,
            work: Some(&cursor),
            checking_work: 0,
            maximum_work: Some(MAX_WORK),
        };
        let produced = (|| {
            let p = presentation::Presentation::prepare_admitted(context, at, &[], &[], &budget)?;
            let resolved = p.resolved_type(&function.view.checker().solver, ty)?;
            if !resolved.is_determined() {
                return p.text(format_args!("unknown"));
            }
            let p = presentation::Presentation::prepare_admitted(
                context,
                at,
                &[&resolved],
                &[],
                &budget,
            )?;
            p.ty(&resolved)
        })();
        self.render_peak(&budget);
        self.charge(cursor.get().saturating_sub(before), at)?;
        let result = produced?;
        self.reserve(result.capacity(), at)?;
        Ok(result)
    }
    fn display_name(
        &mut self,
        function: TaskFunction<'a, 'm>,
        name: &str,
        at: Span,
    ) -> Result<String, Diagnostic> {
        self.charge(1, at)?;
        let budget = RefCell::new(Budget::package(MAXIMUM, at, "task evidence metadata bytes"));
        budget.borrow_mut().reserve(self.all_live())?;
        let before = self.worklist.work();
        let cursor = Cell::new(before);
        let original = function.view.checker().presentation_context();
        let context = presentation::Context {
            names: original.names,
            work: Some(&cursor),
            checking_work: 0,
            maximum_work: Some(MAX_WORK),
        };
        let produced =
            presentation::Presentation::prepare_admitted(context, at, &[], &[name], &budget)
                .and_then(|p| p.name(name));
        self.render_peak(&budget);
        self.charge(cursor.get().saturating_sub(before), at)?;
        let value = produced?;
        self.reserve(value.capacity(), at)?;
        Ok(value)
    }
    fn allocation_span(
        &mut self,
        allocation: Site,
        owner: usize,
        at: Span,
    ) -> Result<Option<Span>, Diagnostic> {
        let mut index = 0;
        while let Some(key) = self.worklist.discovery_key(index) {
            self.charge(3, at)?;
            index += 1;
            if key.function.row != owner {
                continue;
            }
            let function = self
                .worklist
                .view(key)
                .ok_or_else(|| failure("Cell evidence needs its actual checked owner.", at))?
                .function();
            if let Some(owners) = function
                .view
                .checker()
                .standard_intrinsics
                .source_ownership
                .as_ref()
                .and_then(|owners| owners.as_ref().ok())
            {
                self.charge(2, at)?;
                if let Some(snapshot) = owners.snapshot(allocation.0, allocation.1) {
                    return snapshot
                        .span(allocation.2..allocation.3)
                        .map(Some)
                        .map_err(|_| {
                            failure("Cell evidence needs its original source range.", at)
                        });
                }
            }
            let mut start = None;
            let mut end = None;
            for token in &function.view.checker().module.tokens {
                self.charge(4, at)?;
                if token.span.file() == allocation.0 && token.span.revision() == allocation.1 {
                    if token.span.range().start == allocation.2 {
                        start = Some(token.span.start_anchor());
                    }
                    if token.span.range().end == allocation.3 {
                        end = Some(token.span.end_anchor());
                    }
                }
            }
            if let (Some(start), Some(end)) = (start, end) {
                return start
                    .join(end)
                    .map(Some)
                    .map_err(|_| failure("Cell evidence keeps one original source revision.", at));
            }
        }
        Ok(None)
    }
    // Exact borrowed inputs keep caller, result and receipt ownership explicit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn boundary(
        &mut self,
        function: TaskFunction<'a, 'm>,
        source: &'a Expr,
        operation: &str,
        reason: Reason,
        callback: Option<TaskFunction<'a, 'm>>,
        inspection: &Inspection<'a, 'm>,
        value: ScratchId,
    ) -> Result<Diagnostic, Diagnostic> {
        let at = source.span;
        let result = reason == Reason::TaskResult;
        // Bounded fact and label inventories are reserved before Explanation::fact
        // and issue() can grow their vectors. Text/type owners have own receipts.
        let fixed = 64 * 1024;
        self.reserve(fixed, at)?;
        self.charge(32, at)?;
        let mut evidence = Explanation::new(reason);
        evidence
            .facts
            .try_reserve_exact(40)
            .map_err(|_| failure("Task evidence needs its admitted fact backing.", at))?;
        let actual = if result {
            if let Some(callback) = callback {
                self.surface(
                    callback,
                    &callback.body().signature.result,
                    callback.body().span,
                )?
            } else {
                self.charge(4, at)?;
                let head = function.view.checker().solver.resolved_head(&source.ty);
                let ty = match head {
                    Some(Ty::Named(_, arguments)) => arguments
                        .first()
                        .and_then(|ty| function.view.checker().solver.resolved_head(ty)),
                    _ => None,
                };
                match ty {
                    Some(Ty::Function(_, returned, _)) => self.surface(function, returned, at)?,
                    _ => self.surface(function, &source.ty, at)?,
                }
            }
        } else {
            self.surface(function, &source.ty, at)?
        };
        let fact = evidence.fact(FactValue::ActualType(actual), Some(at));
        if matches!(&evidence.facts[fact].value,FactValue::ActualType(value) if value=="unknown") {
            evidence.facts[fact].knowledge = Knowledge::Incomplete;
        }
        evidence.fact(FactValue::Operation(self.text(operation, at)?), Some(at));
        let help = if result {
            "Return ordinary immutable data; keep each Cell and stream inside the task that owns it."
        } else {
            "Pass immutable input to each task, then create and settle its Cell or stream inside that task."
        };
        evidence.fact(
            FactValue::Requirement {
                rule: self.text("R058", at)?,
                detail: self.text(help, at)?,
            },
            None,
        );
        let message = if result {
            "This task result contains a Cell or stream owned by the worker."
        } else {
            "These tasks capture a Cell or stream owned by the submitting task."
        };
        let mut diagnostic = issue("E_RESOURCE", "R058", self.text(message, at)?, at);
        diagnostic
            .labels
            .try_reserve_exact(32)
            .map_err(|_| failure("Task evidence needs its admitted label backing.", at))?;
        diagnostic.notes.push(self.text(help, at)?);
        let copied = self.copy(value, at)?;
        let external = self.external();
        let snapshot =
            self.arena
                .take_value(copied, external, at, &mut self.worklist.storage_session())?;
        self.reserve(snapshot.metadata_bytes(), at)?;
        let mut ids = [None; 4];
        let mut count = 0;
        for id in inspection.callbacks.iter().copied().chain(callback) {
            self.charge(2, at)?;
            let mut duplicate = false;
            for old in ids.iter().take(count) {
                self.charge(2, at)?;
                if *old == Some(id) {
                    duplicate = true;
                    break;
                }
            }
            if !duplicate && count < 3 {
                ids[count] = Some(id);
                count += 1;
            }
        }
        for id in ids.into_iter().take(count).flatten() {
            let body = id.body();
            self.charge(2, at)?;
            let name = if body.lambda {
                self.text("task callback", body.span)?
            } else {
                self.display_name(id, &body.name, body.span)?
            };
            let mut parameters = Vec::new();
            for (label, ty) in &body.signature.parameters {
                self.grow(&mut parameters, body.span)?;
                let label = self.text(label, body.span)?;
                let ty = self.surface(id, ty, body.span)?;
                parameters.push((label, ty));
            }
            let returned = self.surface(id, &body.signature.result, body.span)?;
            let mut effects = Vec::new();
            for (ordinal, name) in rava_core::EFFECT_NAMES.iter().enumerate() {
                self.charge(1, body.span)?;
                if body.signature.effects & (1 << ordinal) != 0 {
                    self.grow(&mut effects, body.span)?;
                    effects.push(self.text(name, body.span)?);
                }
            }
            evidence.fact(
                FactValue::Signature {
                    name,
                    parameters,
                    result: returned,
                    effects,
                },
                Some(body.span),
            );
            diagnostic.labels.push(Label {
                span: body.span,
                message: self.text("this callback runs in the worker task", body.span)?,
                primary: false,
            });
            for binding in body.captures.iter().take(8) {
                self.charge(2, binding.span)?;
                let mut pending = Vec::new();
                self.grow(&mut pending, binding.span)?;
                pending.push(snapshot.value());
                let mut local = false;
                while let Some(value) = pending.pop() {
                    self.charge(1, binding.span)?;
                    for closure in &value.closures {
                        self.charge(2, binding.span)?;
                        if closure.function == id {
                            self.charge(
                                1 + crate::package::interface::admission::btree_comparisons(
                                    closure.captures.len(),
                                ),
                                binding.span,
                            )?;
                            if let Some(capture) = closure.captures.get(&binding.id) {
                                let retained = self.all_live();
                                let info = self.worklist.storage_session().inspect(
                                    capture,
                                    retained,
                                    binding.span,
                                )?;
                                if info.value().local {
                                    local = true;
                                }
                            }
                        }
                    }
                    for child in value.items.iter().chain(value.fields.values()) {
                        self.grow(&mut pending, binding.span)?;
                        pending.push(child);
                    }
                }
                self.drop_vector(pending);
                if local {
                    let name = self.text(&binding.name, binding.span)?;
                    let ty = self.surface(id, &binding.ty, binding.span)?;
                    let label = binding
                        .parameter
                        .as_ref()
                        .map(|names| self.text(&names.1, binding.span))
                        .transpose()?;
                    let message_bound = 2 * (name.len() + ty.len() + 40);
                    self.reserve(message_bound, binding.span)?;
                    self.charge(name.len() + ty.len() + 40, binding.span)?;
                    let label_message = format!("`{name}` is captured here as {ty}");
                    self.reserve(
                        label_message.capacity().saturating_sub(message_bound),
                        binding.span,
                    )?;
                    self.release(message_bound.saturating_sub(label_message.capacity()));
                    evidence.fact(
                        FactValue::Binding {
                            name,
                            value_type: ty,
                            label,
                        },
                        Some(binding.span),
                    );
                    diagnostic.labels.push(Label {
                        span: binding.span,
                        message: label_message,
                        primary: false,
                    });
                }
            }
        }
        let bytes = snapshot.metadata_bytes();
        drop(snapshot);
        self.release(bytes);
        for &(allocation, owner) in &inspection.allocations {
            if let Some(span) = self.allocation_span(allocation, owner, at)? {
                evidence.fact(
                    FactValue::Operation(self.text("create task-local Cell", span)?),
                    Some(span),
                );
                diagnostic.labels.push(Label {
                    span,
                    message: self.text("this Cell belongs to the task that creates it", span)?,
                    primary: false,
                });
            }
        }
        self.charge(1, at)?;
        evidence
            .validate()
            .map_err(|_| failure("Task refusal keeps its complete registered evidence.", at))?;
        Ok(diagnostic.explained(evidence))
    }
}
