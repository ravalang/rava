//! Snapshot-bound call assistance using canonical compiler types.
use super::*;
use crate::editor::{CallAssistance, Compatibility};
use std::sync::Arc;
mod budget;
mod lookup;

const MAX_CALLS: usize = 256;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_CANDIDATES: usize = 256;
const MAX_WORK: usize = 50_000;

#[derive(Clone, Debug)]
struct Scope {
    call: Span,
    bindings: BTreeMap<String, Binding>,
    generics: BTreeMap<String, Ty>,
    result: Ty,
    expected: Option<Ty>,
    effects: u16,
    in_guard: bool,
    bytes: usize,
}
type SpanKey = (rava_source::FileId, rava_source::RevisionId, usize, usize);
fn key(span: Span) -> SpanKey {
    (
        span.file(),
        span.revision(),
        span.range().start,
        span.range().end,
    )
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Query {
    callee: SpanKey,
    cursor: SpanKey,
    active: Option<String>,
    candidates: Vec<SpanKey>,
}
#[derive(Debug, Default)]
pub(super) struct CallStore {
    scopes: BTreeMap<SpanKey, Arc<Scope>>,
    bytes: usize,
    results: BTreeMap<Query, (CallAssistance, usize)>,
    result_bytes: usize,
}

/// Header meaning comes from the same inference pass as the lexical scopes.
/// Queries create fresh solvers, retaining only canonical types and rigid IDs.
#[derive(Clone)]
pub(super) struct Headers {
    signatures: Vec<Result<Signature, Diagnostic>>,
    names: BTreeMap<String, usize>,
    declarations: BTreeMap<String, Declaration>,
    aliases: BTreeMap<String, ast::AliasDeclaration>,
    constructors: BTreeMap<String, Vec<(String, usize)>>,
    rigid_requirements: BTreeMap<usize, Requirement>,
    rigid_names: BTreeMap<usize, Arc<str>>,
    invalid_types: BTreeMap<String, Diagnostic>,
    borrowed_parameters: BTreeMap<String, BTreeSet<String>>,
    next_rigid: usize,
    next_binding: usize,
    cost: usize,
    comparison_safety: BTreeSet<usize>,
}
impl std::fmt::Debug for Headers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorHeaders")
            .field("cost", &self.cost)
            .finish()
    }
}
fn unavailable() -> Diagnostic {
    Diagnostic::error(
        "E_TYPE",
        "This declaration is unavailable in the checked snapshot.",
    )
}
impl Headers {
    pub(super) fn retain(checker: &Checker<'_>) -> Option<Self> {
        let cost = budget::headers(checker)?;
        let mut signatures = checker
            .signatures
            .iter()
            .map(|signature| match signature {
                Ok(signature) => Ok(signature.clone()),
                Err(_) => Err(unavailable()),
            })
            .collect::<Vec<_>>();
        for signature in &mut signatures {
            let normalized = (|| {
                let signature = signature.as_mut().ok()?;
                let at = signature
                    .origins
                    .result
                    .or_else(|| checker.module.tokens.first().map(|token| token.span))?;
                for (_, ty) in &mut signature.parameters {
                    *ty = checker.solver.resolve_checked(ty, at).ok()?;
                    if !partial::resolved(ty) {
                        return None;
                    }
                }
                signature.result = checker.solver.resolve_checked(&signature.result, at).ok()?;
                if !partial::resolved(&signature.result) {
                    return None;
                }
                for (ty, _) in &mut signature.constraints {
                    *ty = checker.solver.resolve_checked(ty, at).ok()?;
                    if !partial::resolved(ty) {
                        return None;
                    }
                }
                Some(())
            })();
            if normalized.is_none() {
                *signature = Err(unavailable());
            }
        }
        Some(Self {
            signatures,
            names: checker.names.clone(),
            declarations: checker.declarations.clone(),
            aliases: checker.aliases.clone(),
            constructors: checker.constructors.clone(),
            rigid_requirements: checker.rigid_requirements.clone(),
            rigid_names: checker.rigid_names.clone(),
            invalid_types: checker
                .invalid_types
                .keys()
                .map(|name| (name.clone(), unavailable()))
                .collect(),
            borrowed_parameters: checker.borrowed_parameters.clone(),
            next_rigid: checker.next_rigid,
            next_binding: checker.next_binding,
            cost,
            comparison_safety: checker.comparison_safety.borrow().clone(),
        })
    }
    fn checker<'a>(&self, context: &'a EditorReceivers, at: Span) -> Option<Checker<'a>> {
        self.checker_with_work(context, at, 0)
    }
    fn checker_with_work<'a>(
        &self,
        context: &'a EditorReceivers,
        at: Span,
        initial: usize,
    ) -> Option<Checker<'a>> {
        let cost = self.cost.checked_add(initial)?;
        if cost >= MAX_WORK {
            return None;
        }
        let mut solver = Solver::default();
        solver.presentation = context.standard.presentation.clone();
        solver.limit_work(MAX_WORK);
        solver.reserve_trial(cost, at).ok()?;
        Some(Checker {
            source_ordinals: BTreeMap::new(),
            standard_intrinsics: context.standard.clone(),
            assistance_enabled: false,
            assistance_work: Default::default(),
            contextual_numbers: false,
            analyzing: false,
            diagnostics: Vec::new(),
            holes: Vec::new(),
            globals: BTreeMap::new(),
            checking_constants: Vec::new(),
            initialization: Vec::new(),
            rules: context.rules.clone(),
            narrative_type_requests: Default::default(),
            query_origins: Vec::new(),
            argument_origins: Vec::new(),
            semantic_origins: Default::default(),
            generic_origins: BTreeMap::new(),
            rigid_names: self.rigid_names.clone(),
            editor_bindings: None,
            editor_calls: None,
            incomplete_reads: 0,
            module: checked_rows::ModuleStorage::Borrowed(&context.module),
            solver,
            signatures: self.signatures.clone(),
            invalid_types: self.invalid_types.clone(),
            invalid_vocabulary: BTreeMap::new(),
            checked_headers: Default::default(),
            imported_functions: Default::default(),
            imported_headers: Default::default(),
            failed_globals: BTreeMap::new(),
            functions: vec![None; self.signatures.len()],
            borrowed_parameters: self.borrowed_parameters.clone(),
            names: self.names.clone(),
            declarations: self.declarations.clone(),
            aliases: self.aliases.clone(),
            constructors: self.constructors.clone(),
            rigid_requirements: self.rigid_requirements.clone(),
            requirements: Vec::new(),
            concepts: context.concepts.clone(),
            comparison_safety: self.comparison_safety.clone().into(),
            generic_instances: Vec::new(),
            next_rigid: self.next_rigid,
            next_binding: self.next_binding,
            next_target: 0,
        })
    }
}
impl Checker<'_> {
    pub(super) fn retain_editor_call(
        &self,
        callee: Span,
        call: Span,
        expected: Option<&Ty>,
        ctx: &Context,
    ) {
        let Some(store) = &self.editor_calls else {
            return;
        };
        let Ok(mut store) = store.lock() else {
            return;
        };
        if store.scopes.len() >= MAX_CALLS || store.scopes.contains_key(&key(callee)) {
            return;
        }
        let mut bytes = std::mem::size_of::<Scope>();
        let mut bindings = BTreeMap::new();
        for (name, binding) in &ctx.bindings {
            let remaining = MAX_BYTES.saturating_sub(store.bytes).saturating_sub(bytes);
            if self
                .solver
                .resolution_cost(&binding.ty, remaining / 8)
                .is_none()
            {
                return;
            }
            let Ok(ty) = self.solver.resolve_checked(&binding.ty, binding.span) else {
                continue;
            };
            if !partial::resolved(&ty) || binding.incomplete {
                continue;
            }
            bytes = bytes.saturating_add(
                name.len()
                    + binding.name.len()
                    + editor_type_bytes(&ty)
                    + std::mem::size_of::<Binding>()
                    + 64,
            );
            if store.bytes.saturating_add(bytes) > MAX_BYTES {
                return;
            }
            let mut binding = binding.clone();
            binding.ty = ty;
            bindings.insert(name.clone(), binding);
        }
        let mut generics = BTreeMap::new();
        for (name, ty) in &ctx.generic_names {
            let remaining = MAX_BYTES.saturating_sub(store.bytes).saturating_sub(bytes);
            if self.solver.resolution_cost(ty, remaining / 8).is_none() {
                return;
            }
            let Ok(ty) = self.solver.resolve_checked(ty, callee) else {
                return;
            };
            if !partial::resolved(&ty) {
                return;
            }
            bytes = bytes.saturating_add(name.len() + editor_type_bytes(&ty) + 64);
            if store.bytes.saturating_add(bytes) > MAX_BYTES {
                return;
            }
            generics.insert(name.clone(), ty);
        }
        if self
            .solver
            .resolution_cost(
                &ctx.result,
                MAX_BYTES.saturating_sub(store.bytes).saturating_sub(bytes) / 8,
            )
            .is_none()
        {
            return;
        }
        let Ok(result) = self.solver.resolve_checked(&ctx.result, callee) else {
            return;
        };
        if !partial::resolved(&result) {
            return;
        }
        bytes = bytes.saturating_add(editor_type_bytes(&result));
        if store.bytes.saturating_add(bytes) > MAX_BYTES {
            return;
        }
        let expected = expected.and_then(|ty| {
            self.solver.resolution_cost(
                ty,
                MAX_BYTES.saturating_sub(store.bytes).saturating_sub(bytes) / 8,
            )?;
            self.solver
                .resolve_checked(ty, callee)
                .ok()
                .filter(partial::resolved)
        });
        bytes = bytes.saturating_add(expected.as_ref().map_or(0, editor_type_bytes));
        if store.bytes.saturating_add(bytes) > MAX_BYTES {
            return;
        }
        store.bytes += bytes;
        store.scopes.insert(
            key(callee),
            Arc::new(Scope {
                call,
                bindings,
                generics,
                result,
                expected,
                effects: ctx.effects,
                in_guard: ctx.in_guard,
                bytes,
            }),
        );
    }
}
impl Scope {
    fn context_work(&self) -> usize {
        self.bindings
            .keys()
            .fold(self.bytes, |bytes, name| {
                bytes.saturating_add(name.len() + 64)
            })
            .div_ceil(8)
    }
    fn context(&self) -> Context {
        Context {
            source_origin: None,
            depth: 1,
            binding_depths: BTreeMap::new(),
            producing: None,
            return_expectation: None,
            bindings: self.bindings.clone(),
            locals: self.bindings.keys().cloned().collect(),
            used: BTreeSet::new(),
            generic_names: self.generics.clone(),
            rigids: Vec::new(),
            result: self.result.clone(),
            effects: self.effects,
            in_guard: self.in_guard,
            effects_origin: None,
            pure_context: None,
            yield_target: None,
            control_origins: BTreeMap::new(),
            repeats: Vec::new(),
            fors: Vec::new(),
        }
    }
}
fn contains(outer: Span, inner: Span) -> bool {
    outer.file() == inner.file()
        && outer.revision() == inner.revision()
        && outer.range().start <= inner.range().start
        && outer.range().end >= inner.range().end
}
impl EditorReceivers {
    pub(crate) fn call_assistance(
        &self,
        callee: Span,
        cursor: Span,
        active: Option<&str>,
        candidates: &[Span],
    ) -> Option<CallAssistance> {
        self.call_assistance_with_work(callee, cursor, active, candidates, 0)
    }
    pub(crate) fn call_assistance_with_work(
        &self,
        callee: Span,
        cursor: Span,
        active: Option<&str>,
        candidates: &[Span],
        mapping_work: usize,
    ) -> Option<CallAssistance> {
        if mapping_work >= MAX_WORK
            || candidates.len() > MAX_CANDIDATES
            || active.is_some_and(|s| s.len() > 256)
            || !cursor.range().is_empty()
        {
            return None;
        }
        let query_cost = mapping_work + candidates.len() + active.map_or(0, str::len) + 1;
        if query_cost >= MAX_WORK {
            return None;
        }
        let query = Query {
            callee: key(callee),
            cursor: key(cursor),
            active: active.map(str::to_owned),
            candidates: candidates.iter().copied().map(key).collect(),
        };
        let scope = {
            let store = self.calls.lock().ok()?;
            let scope = store.scopes.get(&key(callee))?.clone();
            if !contains(scope.call, cursor) || cursor.range().start < callee.range().end {
                return None;
            }
            if let Some((value, bytes)) = store.results.get(&query) {
                return (query_cost + bytes.div_ceil(8) <= MAX_WORK).then(|| value.clone());
            }
            scope
        };
        let headers = self.headers.as_ref()?;
        let mut checker =
            headers.checker_with_work(self, callee, query_cost + scope.context_work())?;
        let (name, arguments) = lookup::find(&self.module, callee, &mut checker.solver)?;
        let mut ctx = scope.context();
        let sig =
            if let Some((_, intrinsic)) = self.standard.iter().find(|(span, _)| *span == callee) {
                checker.standard_signature(intrinsic, callee).ok()?
            } else {
                checker.callable(name, callee, &mut ctx).ok()?.1
            };
        if let Some(expected) = &scope.expected {
            let remaining = checker.solver.trial_remaining()?.saturating_add(1);
            let cost = checker.solver.clone_work(remaining)
                + checker.solver.resolution_cost(&sig.result, remaining)?
                + editor_type_bytes(expected).div_ceil(8);
            checker.solver.reserve_trial(cost, callee).ok()?;
            let mut trial = checker.solver.clone();
            if trial.coerce_types(&sig.result, expected, callee).is_ok() {
                checker.solver = trial;
            } else {
                checker.solver.retain_work(trial.work());
            }
        }
        let mut seen = BTreeSet::new();
        for arg in arguments {
            if Some(arg.label.as_str()) == active || !seen.insert(&arg.label) {
                continue;
            }
            let Some((_, expected)) = sig.parameters.iter().find(|(label, _)| label == &arg.label)
            else {
                continue;
            };
            // Each sibling starts from immutable headers plus the current
            // solver. Trial-local expressions and proof facts stay in the trial.
            let requirement_cost = checker
                .requirements
                .iter()
                .map(|r| (editor_type_bytes(&r.ty) + r.operation.len() + 128).div_ceil(8))
                .sum::<usize>();
            let cost = headers.cost
                + scope.context_work()
                + checker
                    .solver
                    .clone_work(checker.solver.trial_remaining()?.saturating_add(1))
                + requirement_cost;
            checker.solver.reserve_trial(cost, arg.span).ok()?;
            let mut trial = headers.checker(self, arg.span)?;
            trial.solver = checker.solver.clone();
            trial.requirements = checker.requirements.clone();
            let base_requirements = trial.requirements.len();
            let mut context = scope.context();
            let result = trial
                .expr(&arg.value, &mut context, Some(expected.clone()))
                .and_then(|value| trial.coerce(value, expected));
            let concrete = result.as_ref().is_ok_and(|value| {
                trial
                    .solver
                    .resolve_checked(&value.ty, arg.span)
                    .is_ok_and(|ty| partial::resolved(&ty))
            });
            let valid = concrete
                && trial.holes.is_empty()
                && trial.next_rigid == headers.next_rigid
                && trial.editor_requirements(arg.span, base_requirements)
                    == Compatibility::Compatible;
            if valid {
                checker.solver = trial.solver;
            } else {
                checker.solver.retain_work(trial.solver.work());
            }
        }

        let parameters = sig
            .parameters
            .iter()
            .map(|(label, ty)| {
                Some((
                    label.clone(),
                    crate::editor::parameter_display(
                        &display(&mut checker.solver, ty, callee)?,
                        sig.origins.defaults.get(label),
                    ),
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        let result = display(&mut checker.solver, &sig.result, callee)?;
        let expected = active
            .and_then(|label| sig.parameters.iter().find(|(l, _)| l == label))
            .map(|(_, ty)| ty);
        let expected_type = expected.and_then(|ty| {
            let cost = checker
                .solver
                .resolution_cost(ty, checker.solver.trial_remaining()?.saturating_add(1))?;
            checker.solver.reserve_trial(cost, callee).ok()?;
            checker
                .solver
                .resolve_checked(ty, callee)
                .ok()
                .filter(partial::resolved)
                .and_then(|ty| checker.solver.display_type(&ty, callee).ok())
        });
        let mut values = Vec::new();
        for candidate in candidates {
            if checker.solver.trial_remaining() == Some(0) {
                values.push((*candidate, Compatibility::Unknown));
                continue;
            }
            let mut matching = None;
            for binding in scope.bindings.values() {
                if checker.solver.reserve_trial(1, cursor).is_err() {
                    break;
                }
                if binding.span == *candidate {
                    matching = Some(binding);
                    break;
                }
            }
            let compatibility = if let (Some(expected), Some(binding)) = (expected, matching) {
                let remaining = checker.solver.trial_remaining()?.saturating_add(1);
                let cost = checker.solver.clone_work(remaining)
                    + checker.comparison_safety.borrow().len()
                    + checker
                        .solver
                        .resolution_cost(&binding.ty, remaining)
                        .unwrap_or(remaining)
                    + checker
                        .solver
                        .resolution_cost(expected, remaining)
                        .unwrap_or(remaining);
                if checker.solver.reserve_trial(cost, cursor).is_err() {
                    Compatibility::Unknown
                } else {
                    // Only the solver and proof facts can change in this trial.
                    // Header maps and sibling inference stay shared in this query.
                    let mut saved_solver = checker.solver.clone();
                    let safety = checker.comparison_safety.borrow().clone();
                    let requests = std::mem::take(checker.narrative_type_requests.get_mut());
                    let origins = std::mem::take(checker.semantic_origins.get_mut());
                    let checked = checker.solver.coerce_types(&binding.ty, expected, cursor);
                    let compatibility = match checked {
                        Err(error) if error.code == "E_LIMIT" => Compatibility::Unknown,
                        Err(_) => Compatibility::Incompatible,
                        Ok(_) => checker.editor_requirements(cursor, 0),
                    };
                    saved_solver.retain_work(checker.solver.work());
                    checker.solver = saved_solver;
                    *checker.comparison_safety.get_mut() = safety;
                    *checker.narrative_type_requests.get_mut() = requests;
                    *checker.semantic_origins.get_mut() = origins;
                    compatibility
                }
            } else {
                Compatibility::Unknown
            };
            values.push((*candidate, compatibility));
        }
        let response = CallAssistance {
            parameters,
            result,
            effects: effect_strings(sig.effects),
            expected: expected_type,
            candidates: values,
        };
        let bytes = std::mem::size_of::<CallAssistance>()
            + response
                .parameters
                .iter()
                .map(|(l, t)| l.len() + t.len() + 64)
                .sum::<usize>()
            + response.result.len()
            + response.effects.iter().map(String::len).sum::<usize>()
            + response.expected.as_ref().map_or(0, String::len)
            + query.candidates.len() * std::mem::size_of::<Span>()
            + response.candidates.len() * std::mem::size_of::<(Span, Compatibility)>()
            + 256;
        if let Ok(mut store) = self.calls.lock()
            && store.results.len() < MAX_CALLS
            && store.result_bytes.saturating_add(bytes) <= MAX_BYTES
            && checker
                .solver
                .reserve_trial(bytes.div_ceil(8), callee)
                .is_ok()
        {
            store.result_bytes += bytes;
            store.results.insert(query, (response.clone(), bytes));
        }
        Some(response)
    }
}
fn display(solver: &mut Solver, ty: &Ty, at: Span) -> Option<String> {
    let cost = solver.resolution_cost(ty, solver.trial_remaining()?.saturating_add(1))?;
    solver.reserve_trial(cost, at).ok()?;
    solver
        .display_type(&solver.resolve_checked(ty, at).ok()?, at)
        .ok()
}
impl Checker<'_> {
    pub(super) fn reserve_editor_callable(
        &mut self,
        name: &str,
        context: &Context,
        at: Span,
    ) -> Result<(), Diagnostic> {
        if self.solver.trial_remaining().is_some() {
            self.solver.reserve_trial(name.len().div_ceil(8) + 32, at)?;
            if !context.bindings.contains_key(name)
                && !self.names.contains_key(name)
                && !primitive_name(name)
                && !name.strip_prefix("Core.").is_some_and(primitive_name)
            {
                return Err(unavailable());
            }
        }
        Ok(())
    }
    pub(super) fn reserve_editor_signature(
        &mut self,
        index: usize,
        at: Span,
    ) -> Result<(), Diagnostic> {
        if self.solver.trial_remaining().is_some() {
            let cost = budget::signature(&self.solver, self.checked_signature(index)?)
                .unwrap_or(MAX_WORK + 1);
            self.solver.reserve_trial(cost, at)?;
        }
        Ok(())
    }
    pub(super) fn reserve_editor_callable_binding(
        &mut self,
        binding: &Binding,
        at: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(remaining) = self.solver.trial_remaining() {
            let cost = self
                .solver
                .resolution_cost(&binding.ty, remaining.saturating_add(1))
                .unwrap_or(MAX_WORK + 1)
                .saturating_mul(3)
                .saturating_add(binding.name.len().div_ceil(8) * 2 + 64);
            self.solver.reserve_trial(cost, at)?;
        }
        Ok(())
    }
    pub(super) fn reserve_editor_expression(
        &mut self,
        expression: &ast::Expr,
        context: &Context,
        expected: Option<&Ty>,
    ) -> Result<(), Diagnostic> {
        if self.solver.trial_remaining().is_none() {
            return Ok(());
        }
        let cost =
            budget::expression(&self.solver, expression, context, expected).unwrap_or(MAX_WORK + 1);
        self.solver.reserve_trial(cost, expression.span)?;
        if matches!(&expression.kind, ast::ExprKind::Name(name) if !context.bindings.contains_key(name))
        {
            return Err(unavailable());
        }
        Ok(())
    }
    fn editor_requirements(&mut self, at: Span, allow_unresolved_before: usize) -> Compatibility {
        for i in 0..self.requirements.len() {
            let required = &self.requirements[i];
            let remaining = self.solver.trial_remaining().unwrap_or(0);
            if remaining == 0 {
                return Compatibility::Unknown;
            }
            let Some(cost) = self.solver.resolution_cost(&required.ty, remaining) else {
                return Compatibility::Unknown;
            };
            if self.solver.reserve_trial(cost, at).is_err() {
                return Compatibility::Unknown;
            }
            let Ok(ty) = self.solver.resolve_checked(&required.ty, at) else {
                return Compatibility::Unknown;
            };
            if !partial::resolved(&ty) {
                if i < allow_unresolved_before {
                    continue;
                }
                return Compatibility::Unknown;
            }
            let remaining = self.solver.trial_remaining().unwrap_or(0);
            let start = MAX_INFERENCE_WORK.saturating_sub(remaining);
            let mut work = start;
            let result = if matches!(
                required.requirement,
                Requirement::Equality | Requirement::Order
            ) {
                self.comparison_failure_with_work(&ty, required.requirement, at, &mut work)
            } else {
                if self
                    .solver
                    .reserve_trial(editor_type_bytes(&ty), at)
                    .is_err()
                {
                    return Compatibility::Unknown;
                }
                self.constraint_failure(&ty, required.requirement, &mut BTreeSet::new(), 0, at)
            };
            if self
                .solver
                .reserve_trial(work.saturating_sub(start), at)
                .is_err()
            {
                return Compatibility::Unknown;
            }
            match result {
                Ok(None) => {}
                Ok(Some(_)) => return Compatibility::Incompatible,
                Err(_) => return Compatibility::Unknown,
            }
        }
        let start = MAX_INFERENCE_WORK.saturating_sub(self.solver.trial_remaining().unwrap_or(0));
        let mut work = start;
        let result = self.check_inferred_comparison_safety_with_work(&mut work);
        if self
            .solver
            .reserve_trial(work.saturating_sub(start), at)
            .is_err()
        {
            return Compatibility::Unknown;
        }
        match result {
            Ok(()) => Compatibility::Compatible,
            Err(error) if error.code == "E_LIMIT" => Compatibility::Unknown,
            Err(_) => Compatibility::Incompatible,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};

    #[test]
    fn query_budget_covers_header_copy_and_sibling_literal_expansion() {
        let text = "def choose(first left of String, second right of String) ret String =\n  return left\ndef inspect(words of String) ret String =\n  return call choose(first: \"x\", second: )\n";
        let mut sources = SourceStore::default();
        let source = sources
            .add("budget.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let module = ast::parse_for_editor(&source).module;
        let callee_start = text.find("call choose").unwrap() + 5;
        let callee = source.span(callee_start..callee_start + 6).unwrap();
        let cursor_at = text.find("second: )").unwrap() + 8;
        let cursor = source.span(cursor_at..cursor_at).unwrap();
        let mut context = EditorReceivers::new(module, &Default::default()).unwrap();
        assert!(
            context
                .call_assistance(callee, cursor, Some("second"), &[])
                .is_some()
        );
        context.calls.lock().unwrap().results.clear();
        let cost = context.headers.as_ref().unwrap().cost;
        context.headers.as_mut().unwrap().cost = MAX_WORK;
        assert!(
            context
                .call_assistance(callee, cursor, Some("second"), &[])
                .is_none()
        );
        context.headers.as_mut().unwrap().cost = cost;
        let ast::Statement::Return(expression) = &mut context.module.functions[1].statements[0]
        else {
            panic!("return")
        };
        let ast::ExprKind::Call { arguments, .. } = &mut expression.kind else {
            panic!("call")
        };
        arguments[0].value.kind = ast::ExprKind::String("x".repeat(MAX_WORK * 8));
        assert!(
            context
                .call_assistance(callee, cursor, Some("second"), &[])
                .is_none()
        );
        assert!(context.calls.lock().unwrap().results.is_empty());
    }

    #[test]
    fn query_budget_includes_locals_set_and_selected_signature_copies() {
        let long_name = "x".repeat(150_000);
        let text = format!(
            "def use(value of Int) ret Unit =\n  return ()\ndef inspect(from {long_name} of Int, other short of Int) ret Unit =\n  return call use(value: )\n"
        );
        let mut sources = SourceStore::default();
        let source = sources
            .add("long-local.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let module = ast::parse_for_editor(&source).module;
        assert_eq!(module.functions.len(), 2);
        let context = EditorReceivers::new(module, &Default::default()).unwrap();
        let start = text.find("call use").unwrap() + 5;
        let callee = source.span(start..start + 3).unwrap();
        let gap = text.rfind("value: ").unwrap() + 7;
        let scope = context.calls.lock().unwrap().scopes[&key(callee)].clone();
        assert!(scope.bytes / 8 < MAX_WORK);
        assert!(scope.context_work() > MAX_WORK);
        assert!(
            context
                .call_assistance(callee, source.span(gap..gap).unwrap(), Some("value"), &[])
                .is_none()
        );

        let text = "def use(value of Int) ret Unit =\n  return ()\ndef inspect() ret Unit =\n  return call use(value: )\n";
        let source = sources
            .add(
                "long-signature.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let mut context =
            EditorReceivers::new(ast::parse_for_editor(&source).module, &Default::default())
                .unwrap();
        let headers = context.headers.as_mut().unwrap();
        let index = headers.names["use"];
        headers.signatures[index].as_mut().unwrap().parameters[0].0 = "x".repeat(150_000);
        headers.cost += 150_000 / 8;
        assert!(headers.cost < MAX_WORK);
        let start = text.find("call use").unwrap() + 5;
        let gap = text.rfind("value: ").unwrap() + 7;
        assert!(
            context
                .call_assistance(
                    source.span(start..start + 3).unwrap(),
                    source.span(gap..gap).unwrap(),
                    None,
                    &[]
                )
                .is_none()
        );
    }

    #[test]
    fn retained_calls_and_query_cache_stop_at_their_entry_bounds() {
        let body = "  perform call use()\n".repeat(MAX_CALLS + 2);
        let text = format!(
            "def use() ret Unit =\n  return ()\ndef inspect() ret Unit =\n{body}  return ()\n"
        );
        let mut sources = SourceStore::default();
        let source = sources
            .add("many.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let context =
            EditorReceivers::new(ast::parse_for_editor(&source).module, &Default::default())
                .unwrap();
        assert_eq!(context.calls.lock().unwrap().scopes.len(), MAX_CALLS);
        assert!(context.calls.lock().unwrap().bytes <= MAX_BYTES);
        let start = text.rfind("call use").unwrap() + 5;
        assert!(
            context
                .call_assistance(
                    source.span(start..start + 3).unwrap(),
                    source.span(start + 4..start + 4).unwrap(),
                    None,
                    &[]
                )
                .is_none()
        );

        let text = format!(
            "def use(value of Int) ret Unit =\n  return ()\ndef inspect(count of Int) ret Unit =\n  return call use(value: {})\n",
            " ".repeat(MAX_CALLS + 2)
        );
        let source = sources
            .add("cache.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let context =
            EditorReceivers::new(ast::parse_for_editor(&source).module, &Default::default())
                .unwrap();
        let start = text.find("call use").unwrap() + 5;
        let callee = source.span(start..start + 3).unwrap();
        let gap = text.rfind("value: ").unwrap() + 7;
        for offset in 0..MAX_CALLS + 2 {
            let cursor = source.span(gap + offset..gap + offset).unwrap();
            assert!(
                context
                    .call_assistance(callee, cursor, Some("value"), &[])
                    .is_some()
            );
        }
        let store = context.calls.lock().unwrap();
        assert_eq!(store.results.len(), MAX_CALLS);
        assert!(store.result_bytes <= MAX_BYTES);
    }

    #[test]
    fn solver_copy_estimation_stops_before_wide_type_allocation() {
        let mut solver = Solver::default();
        let ty = Ty::Function(
            (0..10_000)
                .map(|i| (format!("label{i}"), Ty::Int))
                .collect(),
            Box::new(Ty::Int),
            0,
        );
        solver.expectations.push(diagnostics::Expectation {
            ty,
            reason: diagnostics::ExpectationReason::CollectionElement,
            origin: None,
        });
        assert_eq!(solver.clone_work(100), 100);
    }

    #[test]
    fn call_queries_validate_scope_snapshot_and_candidate_independence() {
        let text = "def choose with any T(first left of T, second right of T) ret T =\n  return left\ndef inspect(count of Int, words of String) ret Int =\n  return call choose(first: count, second: )\ndef later(hidden of Int) ret Int =\n  return hidden\n";
        let mut sources = SourceStore::default();
        let source = sources
            .add("calls.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let module = ast::parse_for_editor(&source).module;
        let parameters = &module.functions[1].parameters;
        let candidates = [
            parameters[0].name_span,
            parameters[1].name_span,
            module.functions[2].parameters[0].name_span,
        ];
        let callee_start = text.find("call choose").unwrap() + 5;
        let callee = source.span(callee_start..callee_start + 6).unwrap();
        let cursor_at = text.find("second: )").unwrap() + 8;
        let cursor = source.span(cursor_at..cursor_at).unwrap();
        let context = EditorReceivers::new(module, &Default::default()).unwrap();
        let response = context
            .call_assistance(callee, cursor, Some("second"), &candidates)
            .unwrap();
        assert_eq!(response.expected.as_deref(), Some("Int"));
        assert_eq!(
            response
                .candidates
                .iter()
                .map(|(_, c)| *c)
                .collect::<Vec<_>>(),
            [
                Compatibility::Compatible,
                Compatibility::Incompatible,
                Compatibility::Unknown
            ]
        );
        assert!(
            context
                .call_assistance_with_work(callee, cursor, Some("second"), &candidates, MAX_WORK)
                .is_none()
        );
        assert!(
            context
                .call_assistance_with_work(
                    callee,
                    cursor,
                    Some("second"),
                    &candidates,
                    MAX_WORK - 1
                )
                .is_none()
        );
        let reversed = candidates.into_iter().rev().collect::<Vec<_>>();
        let response = context
            .call_assistance(callee, cursor, Some("second"), &reversed)
            .unwrap();
        assert_eq!(
            response
                .candidates
                .iter()
                .map(|(_, c)| *c)
                .collect::<Vec<_>>(),
            [
                Compatibility::Unknown,
                Compatibility::Incompatible,
                Compatibility::Compatible
            ]
        );
        let other = sources
            .add("other.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(
            context
                .call_assistance(
                    callee,
                    other.span(cursor_at..cursor_at).unwrap(),
                    Some("second"),
                    &candidates
                )
                .is_none()
        );
        assert!(
            context
                .call_assistance(
                    callee,
                    source.span(0..0).unwrap(),
                    Some("second"),
                    &candidates
                )
                .is_none()
        );
        assert!(
            context
                .call_assistance(
                    callee,
                    cursor,
                    Some("second"),
                    &vec![candidates[0]; MAX_CANDIDATES + 1]
                )
                .is_none()
        );
        let revised = sources
            .revise(source.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(
            context
                .call_assistance(
                    callee,
                    revised.span(cursor_at..cursor_at).unwrap(),
                    Some("second"),
                    &candidates
                )
                .is_none()
        );
        let invalid_candidate = revised.span(candidates[0].range()).unwrap();
        let response = context
            .call_assistance(callee, cursor, Some("second"), &[invalid_candidate])
            .unwrap();
        assert_eq!(response.candidates[0].1, Compatibility::Unknown);
        assert!(context.calls.lock().unwrap().results.len() <= MAX_CALLS);
    }

    #[test]
    fn default_arguments_are_shown_without_changing_expected_editor_types() {
        let text = "def answer(value of Int default 42) ret Int =\n  return value\ndef main() ret Int =\n  return call answer(value: )\n";
        let source = SourceStore::default()
            .add("defaults.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let module = ast::parse_for_editor(&source).module;
        let start = text.find("call answer").unwrap() + 5;
        let at = text.find("value: )").unwrap() + 7;
        let context = EditorReceivers::new(module, &Default::default()).unwrap();
        let response = context
            .call_assistance(
                source.span(start..start + 6).unwrap(),
                source.span(at..at).unwrap(),
                Some("value"),
                &[],
            )
            .unwrap();
        assert_eq!(
            response.parameters,
            [("value".into(), "Int default 42".into())]
        );
        assert_eq!(response.expected.as_deref(), Some("Int"));
    }
}
