//! Shared bounds for source namespaces and complete local syntax rewriting.
use super::*;
use rava_source::identity::SymbolKind;
use std::mem::{align_of, size_of};

/// A conservative B-tree receipt uses the pinned toolchain's sparsest nodes.
pub(super) fn tree<K, V>(count: usize) -> usize {
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment;
    (1 + count.saturating_sub(1) / 5).saturating_mul(node)
}
pub(super) fn namespace_bound(module: &ast::Module) -> usize {
    let types = module.records.len() + module.variants.len() + module.aliases.len();
    let values = module.functions.len() + module.constants.len();
    let rules = module.rules.len();
    let count = types + values + rules;
    let cases = module
        .variants
        .iter()
        .map(|variant| variant.cases.len())
        .sum::<usize>();
    let names = module
        .records
        .iter()
        .map(|d| &d.name)
        .chain(module.variants.iter().map(|d| &d.name))
        .chain(module.aliases.iter().map(|d| &d.name))
        .chain(module.functions.iter().map(|d| &d.name))
        .chain(module.rules.iter().map(|d| &d.name))
        .chain(module.constants.iter().filter_map(|d| match d {
            ast::Statement::Let { name, .. } => Some(name),
            _ => None,
        }));
    tree::<String, ()>(types)
        + tree::<String, ()>(values)
        + tree::<String, ()>(rules)
        + tree::<String, ()>(module.public.len())
        + tree::<(String, String), SymbolKind>(count)
        + tree::<(String, String), Span>(count)
        + tree::<String, Vec<String>>(cases)
        + names
            .map(|name| 3 * name.len() + 2 * "value".len())
            .sum::<usize>()
        + module.public.iter().map(String::len).sum::<usize>()
        + module
            .variants
            .iter()
            .flat_map(|v| {
                v.cases
                    .iter()
                    .map(move |case| case.name.len() + v.name.len() + 4 * size_of::<String>())
            })
            .sum::<usize>()
}
pub(super) fn identity_bytes(owner: &ModuleIdentity) -> usize {
    match owner {
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => bundle_digest.len() + domain.len(),
        ModuleIdentity::Local { instance, domain }
        | ModuleIdentity::Published { instance, domain } => instance.len() + domain.len(),
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
    }
}

/// Each live scope owns at most two local/generic sets. All written words in
/// its complete function bound their keys, even when the resolver clones them.
fn scopes(statements: &[ast::Statement]) -> usize {
    statements
        .iter()
        .map(|statement| match statement {
            ast::Statement::ForEach(f) => 1 + expression_scopes(&f.input) + scopes(&f.statements),
            ast::Statement::Let { value, .. }
            | ast::Statement::Return(value)
            | ast::Statement::Yield(value)
            | ast::Statement::Perform(value)
            | ast::Statement::Match(value)
            | ast::Statement::CoreExit { value, .. } => expression_scopes(value),
            ast::Statement::LoopExit { value, .. } => value.as_ref().map_or(0, expression_scopes),
            ast::Statement::CoreTrap(_) => 0,
        })
        .sum()
}
fn expression_scopes(value: &ast::Expr) -> usize {
    use ast::ExprKind as E;
    match &value.kind {
        E::Lambda(f) => 2 + scopes(&f.statements),
        E::Repeat(r) => 1 + expression_scopes(&r.initial) + scopes(&r.statements),
        E::Match { subject, arms } => {
            expression_scopes(subject)
                + arms
                    .iter()
                    .map(|arm| {
                        1 + arm.guard.as_ref().map_or(0, expression_scopes)
                            + scopes(&arm.statements)
                            + match &arm.pattern.kind {
                                ast::PatternKind::Literal(value) => expression_scopes(value),
                                _ => 0,
                            }
                    })
                    .sum::<usize>()
        }
        E::Narrative(n) => match n.as_ref() {
            ast::NarrativeExpr::Text(_) => 0,
            ast::NarrativeExpr::Set { values, .. } => expression_scopes(values),
            ast::NarrativeExpr::Dictionary { entries, .. } => entries
                .iter()
                .map(|(a, b)| expression_scopes(a) + expression_scopes(b))
                .sum(),
            ast::NarrativeExpr::Check { value, .. } => expression_scopes(value),
            ast::NarrativeExpr::ExtractValue { key, input } => {
                expression_scopes(key) + expression_scopes(input)
            }
            ast::NarrativeExpr::ExtractPath { input, .. } => expression_scopes(input),
            ast::NarrativeExpr::Quantifier(q) => {
                1 + expression_scopes(&q.input)
                    + expression_scopes(&q.predicate)
                    + match &q.mode {
                        ast::QuantifierMode::Count(_, v) => expression_scopes(v),
                        _ => 0,
                    }
            }
            ast::NarrativeExpr::Query(q) => {
                1 + expression_scopes(&q.input)
                    + q.stages
                        .iter()
                        .map(|stage| match stage {
                            ast::QueryStage::Filter(v)
                            | ast::QueryStage::Sort(v, _)
                            | ast::QueryStage::Take(v)
                            | ast::QueryStage::Unique(v)
                            | ast::QueryStage::Map(v, _)
                            | ast::QueryStage::Group(v, _) => expression_scopes(v),
                            ast::QueryStage::Aggregate(_, v, _) => {
                                v.as_ref().map_or(0, expression_scopes)
                            }
                            ast::QueryStage::Join {
                                right, condition, ..
                            } => 1 + expression_scopes(right) + expression_scopes(condition),
                        })
                        .sum::<usize>()
            }
        },
        E::List(values) => values.iter().map(expression_scopes).sum(),
        E::Pair(a, b) | E::Binary(_, a, b) => expression_scopes(a) + expression_scopes(b),
        E::Propagate(v) | E::Unary(_, v) => expression_scopes(v),
        E::Extract(x) => {
            expression_scopes(&x.input) + x.index.as_ref().map_or(0, expression_scopes)
        }
        E::Constructor(c) => c.payload.as_ref().map_or(0, expression_scopes),
        E::Record(r) => r.fields.iter().map(|a| expression_scopes(&a.value)).sum(),
        E::Projection(p) => expression_scopes(&p.value),
        E::Pipeline {
            initial,
            stages,
            result,
        } => {
            expression_scopes(initial)
                + expression_scopes(result)
                + stages.iter().map(expression_scopes).sum::<usize>()
        }
        E::Call { arguments, .. } => arguments.iter().map(|a| expression_scopes(&a.value)).sum(),
        E::Conditional { condition, yes, no } => {
            expression_scopes(condition) + expression_scopes(yes) + expression_scopes(no)
        }
        E::CoreBlock { statements, result } => scopes(statements) + expression_scopes(result),
        E::CoreList(_)
        | E::Intrinsic(_)
        | E::Missing(_)
        | E::Deferred(_)
        | E::FunctionRef { .. }
        | E::String(_)
        | E::Integer(_)
        | E::Number(_)
        | E::Bool(_)
        | E::Unit
        | E::Name(_) => 0,
    }
}
pub(super) fn scope_bound(module: &ast::Module) -> usize {
    let bound = |span: Span, count: usize| {
        let written = || {
            module.tokens.iter().filter(|token| {
                token.span.range().start >= span.range().start
                    && token.span.range().end <= span.range().end
            })
        };
        let words = written()
            .filter(|token| matches!(token.kind, ast::Kind::Word(_) | ast::Kind::Phrase(_)))
            .count();
        let text = written()
            .map(|token| match &token.kind {
                ast::Kind::Word(v) | ast::Kind::Phrase(v) => v.len(),
                _ => 0,
            })
            .sum::<usize>();
        // Old/new clones and the temporary generic union coexist at scope entry.
        (count + 4).saturating_mul(2 * (tree::<String, ()>(words) + text))
    };
    module
        .functions
        .iter()
        .map(|f| bound(f.span, scopes(&f.statements)))
        .max()
        .unwrap_or(0)
        .max(
            module
                .rules
                .iter()
                .map(|r| {
                    bound(
                        r.span,
                        match &r.body {
                            ast::RuleBody::Predicate { expression, .. } => {
                                expression_scopes(expression)
                            }
                            ast::RuleBody::Sentence {
                                mode: ast::QuantifierMode::Count(_, count),
                                ..
                            } => expression_scopes(count),
                            ast::RuleBody::Sentence { .. } => 0,
                        },
                    )
                })
                .max()
                .unwrap_or(0),
        )
        .max(
            module
                .constants
                .iter()
                .map(|c| bound(c.span(), scopes(std::slice::from_ref(c))))
                .max()
                .unwrap_or(0),
        )
}

/// Every local namespace lookup and copied word is charged before its constructor.
pub(super) fn local_namespace_work(module: &ast::Module) -> usize {
    let count = module.records.len()
        + module.variants.len()
        + module.aliases.len()
        + module.functions.len()
        + module.rules.len()
        + module.constants.len()
        + module.variants.iter().map(|v| v.cases.len()).sum::<usize>()
        + 1;
    let depth = count.checked_ilog2().unwrap_or(0) as usize + 2;
    let names = module
        .records
        .iter()
        .map(|d| d.name.len())
        .chain(module.variants.iter().map(|d| d.name.len()))
        .chain(module.aliases.iter().map(|d| d.name.len()))
        .chain(module.functions.iter().map(|d| d.name.len()))
        .chain(module.rules.iter().map(|d| d.name.len()))
        .chain(module.constants.iter().filter_map(|d| match d {
            ast::Statement::Let { name, .. } => Some(name.len()),
            _ => None,
        }));
    let declarations = names
        .map(|bytes| (bytes + 16).saturating_mul(4 * 11 * depth))
        .sum::<usize>();
    declarations
        .saturating_add(
            module
                .public
                .iter()
                .map(|name| name.len() + 1)
                .sum::<usize>(),
        )
        .saturating_add(
            module
                .imports
                .iter()
                .map(|i| (i.alias.len() + 8).saturating_mul(2 * 11 * depth))
                .sum::<usize>(),
        )
        .saturating_add(
            module
                .variants
                .iter()
                .flat_map(|v| {
                    v.cases
                        .iter()
                        .map(move |c| (v.name.len() + c.name.len() + 4).saturating_mul(11 * depth))
                })
                .sum::<usize>(),
        )
}

pub(super) fn calls_bound(
    count: usize,
    owner: &ModuleIdentity,
    authored_bytes: usize,
    spelling_bytes: usize,
) -> usize {
    tree::<String, crate::standard_intrinsics::DeclarationOrigin>(count)
        + tree::<
            (rava_source::identity::SymbolKind, String),
            crate::standard_intrinsics::DeclarationOrigin,
        >(count)
        + count.saturating_mul(identity_bytes(owner) + spelling_bytes + size_of::<String>() + 32)
        + authored_bytes
}
