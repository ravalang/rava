//! Preflight the owned header data copied by a fresh query checker.
use super::*;
use rava_source::identity::{ModuleIdentity, SymbolKey};

struct Bytes(usize);
impl Bytes {
    fn add(&mut self, bytes: usize) -> Option<()> {
        self.0 = self.0.checked_add(bytes)?;
        (self.0 <= MAX_BYTES.min(MAX_WORK * 8)).then_some(())
    }
    fn text(&mut self, value: &str) -> Option<()> {
        self.add(64 + value.len())
    }
    fn ty(&mut self, solver: &Solver, value: &Ty) -> Option<()> {
        self.add(
            solver
                .resolution_cost(
                    value,
                    MAX_BYTES.min(MAX_WORK * 8).saturating_sub(self.0) / 8,
                )?
                .checked_mul(8)?,
        )
    }
    fn syntax(&mut self, value: &ast::Type) -> Option<()> {
        self.add(std::mem::size_of::<ast::Type>() + 32)?;
        match value {
            ast::Type::Applied(value) => {
                self.text(&value.name)?;
                for argument in &value.arguments {
                    self.syntax(argument)?;
                }
            }
            ast::Type::Function(value) => {
                for (label, ty) in &value.parameters {
                    self.text(label)?;
                    self.syntax(ty)?;
                }
                self.syntax(&value.result)?;
                for effect in &value.effects {
                    self.text(effect)?;
                }
                self.add(64 * value.parameter_spans.len() + 64 * value.effect_spans.len())?;
            }
            ast::Type::Named(value) => self.text(&value.name)?,
            _ => {}
        }
        Some(())
    }
    fn key(&mut self, key: &SymbolKey) -> Option<()> {
        self.add(128)?;
        match &key.module {
            ModuleIdentity::Project { domain } | ModuleIdentity::Standard { domain, .. } => {
                self.text(domain)?
            }
            ModuleIdentity::Standalone {
                domain: Some(domain),
            } => self.text(domain)?,
            _ => {}
        }
        for name in &key.name {
            self.text(name)?;
        }
        Some(())
    }
}
pub(super) fn headers(checker: &Checker<'_>) -> Option<usize> {
    let mut bytes = Bytes(0);
    bytes.add(
        checker
            .signatures
            .len()
            .checked_mul(std::mem::size_of::<Option<Function>>())?,
    )?;
    for signature in &checker.signatures {
        bytes.add(256)?;
        if let Ok(signature) = signature {
            for (label, ty) in &signature.parameters {
                bytes.text(label)?;
                bytes.ty(&checker.solver, ty)?;
            }
            bytes.ty(&checker.solver, &signature.result)?;
            for (ty, _) in &signature.constraints {
                bytes.ty(&checker.solver, ty)?;
            }
            for name in &signature.generic_names {
                bytes.text(name)?;
            }
            bytes.add(8 * signature.rigids.len())?;
        }
    }
    for name in checker.names.keys().chain(checker.invalid_types.keys()) {
        bytes.text(name)?;
    }
    for (name, declaration) in &checker.declarations {
        bytes.text(name)?;
        for parameter in declaration.generics() {
            bytes.text(&parameter.name)?;
        }
        match declaration {
            Declaration::Record(record) => {
                bytes.text(&record.name)?;
                bytes.add(128)?;
                for field in &record.fields {
                    bytes.text(&field.name)?;
                    bytes.syntax(&field.ty)?;
                    bytes.add(128)?;
                }
            }
            Declaration::Variant(variant) => {
                bytes.text(&variant.name)?;
                bytes.add(128)?;
                for case in &variant.cases {
                    bytes.text(&case.name)?;
                    if let Some(ty) = &case.payload {
                        bytes.syntax(ty)?;
                    }
                    bytes.add(128)?;
                }
            }
        }
    }
    for (name, alias) in &checker.aliases {
        bytes.text(name)?;
        bytes.text(&alias.name)?;
        bytes.syntax(&alias.target)?;
    }
    for (name, values) in &checker.constructors {
        bytes.text(name)?;
        for (name, _) in values {
            bytes.text(name)?;
        }
    }
    for (name, parameters) in &checker.borrowed_parameters {
        bytes.text(name)?;
        for name in parameters {
            bytes.text(name)?;
        }
    }
    bytes.add(
        64 * checker.rigid_requirements.len()
            + 64 * checker.rigid_names.len()
            + 32 * checker.comparison_safety.borrow().len(),
    )?;
    for (name, rule) in &checker.rules {
        bytes.text(name)?;
        if !partial::resolved(&rule.subject) {
            return None;
        }
        bytes.ty(&checker.solver, &rule.subject)?;
        // The rule owns its declaration and predicate syntax; each source byte
        // admits room for both trees, including zero-width synthetic nodes.
        bytes.add(rule.declaration.span.range().len().checked_mul(256)?)?;
        for value in rule
            .selector
            .iter()
            .chain(&rule.policy)
            .chain(&rule.threshold)
            .chain(std::iter::once(&rule.fingerprint))
            .chain(&rule.dependencies)
        {
            bytes.text(value)?;
        }
    }
    for (name, concept) in &checker.concepts {
        bytes.text(name)?;
        bytes.key(&concept.declaration)?;
        bytes.add(
            256 + 32 * concept.parameters.len() + 32 * concept.comparison_safe.arguments.len(),
        )?;
        match &concept.members {
            concepts::CheckedMembers::Record(fields) => {
                for field in fields {
                    if !partial::resolved(&field.ty) {
                        return None;
                    }
                    bytes.text(&field.name)?;
                    bytes.ty(&checker.solver, &field.ty)?;
                    bytes.add(128)?;
                }
            }
            concepts::CheckedMembers::Variant(cases) => {
                for (name, ty, _) in cases {
                    bytes.text(name)?;
                    if let Some(ty) = ty {
                        if !partial::resolved(ty) {
                            return None;
                        }
                        bytes.ty(&checker.solver, ty)?;
                    }
                    bytes.add(64)?;
                }
            }
        }
        if let concepts::CheckedComparison::Selected(selection) = &concept.comparison {
            bytes.key(&selection.function)?;
            bytes.ty(&checker.solver, &selection.result)?;
            for (ty, _) in &selection.requirements {
                bytes.ty(&checker.solver, ty)?;
            }
            bytes.add(128 + 8 * selection.generic_to_owner.len())?;
        }
    }
    let calls = &checker.standard_intrinsics;
    for (_, intrinsic) in &calls.entries {
        bytes.text(&intrinsic.domain)?;
        bytes.add(256)?;
    }
    for (name, origin) in calls
        .declarations
        .iter()
        .chain(&calls.initializer_origins)
        .chain(&calls.entry_origins)
    {
        bytes.text(name)?;
        bytes.key(&origin.key)?;
    }
    for ((_, name), origin) in &calls.symbols {
        bytes.text(name)?;
        bytes.key(&origin.key)?;
    }
    if calls.source_ownership.as_ref().is_some_and(Result::is_err) {
        return None;
    }
    Some(bytes.0.div_ceil(8))
}

/// Charge expression data before the checker allocates a typed tree or expands
/// narrative/embedded syntax. Context copies are included at branching nodes.
pub(super) fn expression(
    solver: &Solver,
    expression: &ast::Expr,
    context: &Context,
    expected: Option<&Ty>,
) -> Option<usize> {
    let mut bytes = Bytes(std::mem::size_of::<ast::Expr>() * 2);
    if let Some(ty) = expected {
        bytes.ty(solver, ty)?;
    }
    match &expression.kind {
        ast::ExprKind::Name(name) => {
            bytes.text(name)?;
            if let Some(binding) = context.bindings.get(name) {
                bytes.ty(solver, &binding.ty)?;
                bytes.text(&binding.name)?;
            }
        }
        ast::ExprKind::String(value)
        | ast::ExprKind::Number(value)
        | ast::ExprKind::Integer(value) => bytes.text(value)?,
        ast::ExprKind::List(values) => {
            bytes.add(values.len().checked_mul(std::mem::size_of::<Expr>())?)?;
        }
        ast::ExprKind::Deferred(value) => {
            bytes.add(value.value.len().checked_mul(256)?)?;
            for (name, replacement, _) in &value.bindings {
                bytes.text(name)?;
                bytes.text(replacement)?;
            }
        }
        ast::ExprKind::Lambda(_)
        | ast::ExprKind::Narrative(_)
        | ast::ExprKind::Missing(_)
        | ast::ExprKind::Match { .. }
        | ast::ExprKind::Conditional { .. }
        | ast::ExprKind::Repeat(_)
        | ast::ExprKind::CoreBlock { .. }
        | ast::ExprKind::Pipeline { .. } => {
            // These forms can copy source subtrees and the lexical context.
            bytes.add(expression.span.range().len().checked_mul(256)?)?;
            for (name, binding) in &context.bindings {
                bytes.text(name)?;
                bytes.text(&binding.name)?;
                bytes.ty(solver, &binding.ty)?;
                bytes.add(128)?;
            }
            for name in &context.locals {
                bytes.text(name)?;
            }
            for (name, ty) in &context.generic_names {
                bytes.text(name)?;
                bytes.ty(solver, ty)?;
            }
            bytes.ty(solver, &context.result)?;
        }
        _ => {}
    }
    Some(bytes.0.div_ceil(8))
}

/// Instantiation owns an original signature, its expansion and requirement types.
/// Signature origins and rigid display names are shared through Arc.
pub(super) fn signature(solver: &Solver, signature: &Signature) -> Option<usize> {
    let mut bytes = Bytes(256);
    for (label, ty) in &signature.parameters {
        bytes.text(label)?;
        bytes.ty(solver, ty)?;
    }
    bytes.ty(solver, &signature.result)?;
    for (ty, _) in &signature.constraints {
        bytes.ty(solver, ty)?;
    }
    for name in &signature.generic_names {
        bytes.text(name)?;
    }
    bytes.add(signature.rigids.len().checked_mul(256)?)?;
    bytes.0.div_ceil(8).checked_mul(3)
}
