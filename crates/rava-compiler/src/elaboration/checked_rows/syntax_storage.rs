//! Heap storage owned by a retained syntax tree; containing headers belong to its owner.
//! Deferred source fragments share the separately admitted original snapshots.
use super::storage::{Pending, RetainedSize};
use rava_source::Diagnostic;
use rava_syntax as ast;

type Result = std::result::Result<(), Diagnostic>;

fn visit_add_module<'a>(
    value: &'a ast::Module,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::Module {
        imports,
        public,
        constants,
        rules,
        nouns,
        members,
        aliases,
        domain,
        domain_span: _,
        variants,
        records,
        comparisons,
        functions,
        tokens,
    } = value;
    size.vector(imports)?;
    for ast::Import {
        domain,
        alias,
        domain_span: _,
        alias_span: _,
        span: _,
    } in imports
    {
        size.text(domain)?;
        size.text(alias)?;
    }
    size.set(public)?;
    for name in public {
        size.text(name)?;
    }
    pending.push(Work::Statements(constants), size, false)?;
    size.vector(rules)?;
    for rule in rules {
        pending.push(Work::Rule(rule), size, false)?;
    }
    size.vector(nouns)?;
    for ast::NounDeclaration {
        name,
        name_span: _,
        ty,
        span: _,
    } in nouns
    {
        size.text(name)?;
        pending.push(Work::Type(ty), size, true)?;
    }
    size.vector(members)?;
    for ast::MembersDeclaration {
        name,
        name_span: _,
        ty,
        selector,
        selector_span: _,
        span: _,
    } in members
    {
        size.text(name)?;
        let (ast::MembersSelector::Function(name) | ast::MembersSelector::Field(name)) = selector;
        size.text(name)?;
        pending.push(Work::Type(ty), size, true)?;
    }
    size.vector(aliases)?;
    for value in aliases {
        pending.push(Work::Alias(value), size, false)?;
    }
    if let Some(domain) = domain {
        size.text(domain)?;
    }
    size.vector(variants)?;
    for value in variants {
        pending.push(Work::Variant(value), size, false)?;
    }
    size.vector(records)?;
    for value in records {
        pending.push(Work::Record(value), size, false)?;
    }
    size.vector(comparisons)?;
    for ast::TypeComparison {
        target,
        target_span: _,
        capability: _,
        capability_span: _,
        key,
        key_span: _,
        clause_span: _,
        span: _,
        placement,
    } in comparisons
    {
        size.text(target)?;
        size.text(key)?;
        match placement {
            ast::ComparisonPlacement::Inline
            | ast::ComparisonPlacement::Standalone
            | ast::ComparisonPlacement::Grouped {
                header_span: _,
                block_span: _,
            } => {}
        }
    }
    size.vector(functions)?;
    for value in functions {
        pending.push(Work::Function(value), size, false)?;
    }
    token_storage(tokens, size)
}

fn visit_add_alias<'a>(
    value: &'a ast::AliasDeclaration,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::AliasDeclaration {
        name,
        name_span: _,
        target,
    } = value;
    size.text(name)?;
    pending.push(Work::Type(target), size, true)?;
    Ok(())
}

fn visit_add_variant<'a>(
    value: &'a ast::VariantDeclaration,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::VariantDeclaration {
        closed_span: _,
        generics,
        name,
        name_span: _,
        span: _,
        cases,
    } = value;
    generics_storage(generics, size)?;
    size.text(name)?;
    size.vector(cases)?;
    for ast::VariantCase {
        name,
        span: _,
        payload,
    } in cases
    {
        size.text(name)?;
        if let Some(ty) = payload {
            pending.push(Work::Type(ty), size, true)?;
        }
    }
    Ok(())
}

fn visit_add_record<'a>(
    value: &'a ast::RecordDeclaration,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::RecordDeclaration {
        closed_span: _,
        generics,
        name,
        name_span: _,
        span: _,
        fields,
    } = value;
    generics_storage(generics, size)?;
    size.text(name)?;
    size.vector(fields)?;
    for ast::RecordField {
        private_span: _,
        name,
        span: _,
        ty,
    } in fields
    {
        size.text(name)?;
        pending.push(Work::Type(ty), size, true)?;
    }
    Ok(())
}

fn visit_add_type<'a>(
    value: &'a ast::Type,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    match value {
        ast::Type::Applied(value) => {
            size.boxed(value.as_ref())?;
            let ast::TypeApplication {
                name,
                arguments,
                span: _,
            } = value.as_ref();
            size.text(name)?;
            size.vector(arguments)?;
            for argument in arguments {
                pending.push(Work::Type(argument), size, true)?;
            }
            Ok(())
        }
        ast::Type::Function(value) => {
            size.boxed(value.as_ref())?;
            let ast::FunctionType {
                parameters,
                parameter_spans,
                result,
                effects,
                effect_spans,
                effects_span: _,
                span: _,
            } = value.as_ref();
            size.vector(parameters)?;
            for (name, ty) in parameters {
                size.text(name)?;
                pending.push(Work::Type(ty), size, true)?;
            }
            size.vector(parameter_spans)?;
            pending.push(Work::Type(result), size, true)?;
            strings(effects, size)?;
            size.vector(effect_spans)
        }
        ast::Type::Named(value) => {
            size.boxed(value.as_ref())?;
            let ast::NamedType { name, span: _ } = value.as_ref();
            size.text(name)
        }
        ast::Type::String
        | ast::Type::Int
        | ast::Type::Number
        | ast::Type::Bool
        | ast::Type::Unit => Ok(()),
    }
}

fn visit_add_rule<'a>(
    value: &'a ast::RuleDeclaration,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::RuleDeclaration {
        name,
        name_span: _,
        body,
        span: _,
    } = value;
    size.text(name)?;
    match body {
        ast::RuleBody::Predicate {
            subject,
            expression,
        } => {
            pending.push(Work::Type(subject), size, true)?;
            pending.push(Work::Expr(expression), size, false)
        }
        ast::RuleBody::Sentence {
            mode,
            members,
            members_span: _,
        } => {
            size.text(members)?;
            match mode {
                ast::QuantifierMode::Count(_, count) => {
                    pending.push(Work::Expr(count), size, false)
                }
                ast::QuantifierMode::Percent(_, raw, _) => size.text(raw),
                _ => Ok(()),
            }
        }
    }
}

fn strings(values: &Vec<String>, size: &mut RetainedSize) -> Result {
    size.vector(values)?;
    for value in values {
        size.text(value)?;
    }
    Ok(())
}
fn generics_storage(values: &Vec<ast::TypeParameter>, size: &mut RetainedSize) -> Result {
    size.vector(values)?;
    for ast::TypeParameter { name, span: _ } in values {
        size.text(name)?;
    }
    Ok(())
}
fn visit_function<'a>(
    value: &'a ast::Function,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::Function {
        name_span: _,
        generics,
        constraints,
        name,
        span: _,
        parameters,
        result,
        result_span: _,
        effects,
        effect_spans,
        effects_span: _,
        statements: body,
    } = value;
    generics_storage(generics, size)?;
    size.vector(constraints)?;
    for ast::TypeConstraint {
        name,
        order: _,
        span: _,
    } in constraints
    {
        size.text(name)?;
    }
    size.text(name)?;
    size.vector(parameters)?;
    for ast::Parameter {
        label,
        name,
        ty,
        ty_span: _,
        span: _,
        name_span: _,
        default,
    } in parameters
    {
        size.text(label)?;
        size.text(name)?;
        pending.push(Work::Type(ty), size, true)?;
        if let Some(value) = default {
            pending.push(Work::Expr(value), size, false)?;
        }
    }
    pending.push(Work::Type(result), size, true)?;
    strings(effects, size)?;
    size.vector(effect_spans)?;
    pending.push(Work::Statements(body), size, false)
}
fn visit_statements<'a>(
    values: &'a Vec<ast::Statement>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    size.vector(values)?;
    for value in values {
        // Statement nesting without an intervening expression (nested for-each)
        // is bounded independently by the same structural walk.
        pending.push(Work::Statement(value), size, true)?;
    }
    Ok(())
}
fn visit_arguments<'a>(
    values: &'a Vec<ast::Argument>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    size.vector(values)?;
    for ast::Argument {
        label,
        span: _,
        value,
    } in values
    {
        size.text(label)?;
        pending.push(Work::Expr(value), size, false)?;
    }
    Ok(())
}
fn visit_expressions<'a>(
    values: &'a Vec<ast::Expr>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    size.vector(values)?;
    for value in values {
        pending.push(Work::Expr(value), size, false)?;
    }
    Ok(())
}
fn visit_boxed_expr<'a>(
    value: &'a ast::Expr,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    size.boxed(value)?;
    pending.push(Work::Expr(value), size, false)
}
fn deferred(value: &ast::DeferredLiteral, size: &mut RetainedSize) -> Result {
    let ast::DeferredLiteral {
        origin,
        bindings,
        milestone: _,
        kind,
        value,
    } = value;
    size.fragment(origin)?;
    size.vector(bindings)?;
    for (from, to, _) in bindings {
        size.text(from)?;
        size.text(to)?;
    }
    size.text(kind)?;
    size.text(value)
}
fn token_storage(values: &Vec<ast::Token>, size: &mut RetainedSize) -> Result {
    size.vector(values)?;
    for ast::Token { kind, span: _ } in values {
        match kind {
            ast::Kind::Deferred(value) => {
                size.boxed(value.as_ref())?;
                deferred(value, size)?;
            }
            ast::Kind::Word(value)
            | ast::Kind::Phrase(value)
            | ast::Kind::Integer(value)
            | ast::Kind::Number(value)
            | ast::Kind::String(value) => size.text(value)?,
            ast::Kind::Template(parts) => {
                size.vector(parts)?;
                for part in parts {
                    match part {
                        ast::TemplatePart::Text(value) | ast::TemplatePart::Hole(value, _) => {
                            size.text(value)?
                        }
                    }
                }
            }
            ast::Kind::Symbol(_)
            | ast::Kind::Possessive
            | ast::Kind::Compare(_)
            | ast::Kind::Space
            | ast::Kind::Comment
            | ast::Kind::Newline
            | ast::Kind::Indent
            | ast::Kind::Dedent
            | ast::Kind::Eof => {}
        }
    }
    Ok(())
}

fn visit_add_expr<'a>(
    value: &'a ast::Expr,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    pending.push(Work::Kind(&value.kind), size, true)
}

fn visit_add_kind<'a>(
    value: &'a ast::ExprKind,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    match value {
        ast::ExprKind::Missing(value) => {
            size.boxed(value.as_ref())?;
            let ast::MissingExpr {
                hole: _,
                role,
                anchor: _,
                related_tokens,
            } = value.as_ref();
            size.text(role)?;
            token_storage(related_tokens, size)
        }
        ast::ExprKind::Deferred(value) => {
            size.boxed(value.as_ref())?;
            deferred(value, size)
        }
        ast::ExprKind::Narrative(value) => {
            size.boxed(value.as_ref())?;
            pending.push(Work::Narrative(value), size, false)
        }
        ast::ExprKind::Lambda(value) => {
            size.boxed(value.as_ref())?;
            pending.push(Work::Function(value), size, false)
        }
        ast::ExprKind::FunctionRef { name, name_span: _ } => size.text(name),
        ast::ExprKind::List(values) => pending.push(Work::Expressions(values), size, false),
        ast::ExprKind::Pair(left, right) | ast::ExprKind::Binary(_, left, right) => {
            pending.push(Work::BoxedExpr(left), size, false)?;
            pending.push(Work::BoxedExpr(right), size, false)
        }
        ast::ExprKind::Propagate(value) | ast::ExprKind::Unary(_, value) => {
            pending.push(Work::BoxedExpr(value), size, false)
        }
        ast::ExprKind::Extract(value) => {
            size.boxed(value.as_ref())?;
            let ast::ExtractExpr { input, index } = value.as_ref();
            pending.push(Work::Expr(input), size, false)?;
            if let Some(value) = index {
                pending.push(Work::Expr(value), size, false)?;
            }
            Ok(())
        }
        ast::ExprKind::CoreBlock {
            statements: body,
            result,
        } => {
            pending.push(Work::Statements(body), size, false)?;
            pending.push(Work::BoxedExpr(result), size, false)
        }
        ast::ExprKind::CoreList(value) => {
            size.boxed(value.as_ref())?;
            let ast::CoreListExpr {
                list,
                link,
                elements,
            } = value.as_ref();
            size.text(list)?;
            size.text(link)?;
            pending.push(Work::Expressions(elements), size, false)
        }
        ast::ExprKind::Intrinsic(value) => {
            size.boxed(value.as_ref())?;
            let ast::IntrinsicExpr {
                operation,
                arguments,
                result,
            } = value.as_ref();
            match operation {
                ast::Intrinsic::Tasks {
                    dispatcher,
                    until_imperfect: _,
                }
                | ast::Intrinsic::HttpServe { dispatcher }
                | ast::Intrinsic::Workers { dispatcher } => size.text(dispatcher)?,
                ast::Intrinsic::Adapter { callbacks, .. } => {
                    size.vector(callbacks)?;
                    for (_, dispatch) in callbacks {
                        size.text(dispatch)?;
                    }
                }
                ast::Intrinsic::Collection(_) | ast::Intrinsic::Divide => {}
            }
            pending.push(Work::Expressions(arguments), size, false)?;
            pending.push(Work::Type(result), size, true)
        }
        ast::ExprKind::Constructor(value) => {
            size.boxed(value.as_ref())?;
            let ast::ConstructorExpr {
                name,
                name_span: _,
                payload,
            } = value.as_ref();
            size.text(name)?;
            if let Some(value) = payload {
                pending.push(Work::Expr(value), size, false)?;
            }
            Ok(())
        }
        ast::ExprKind::Record(value) => {
            size.boxed(value.as_ref())?;
            let ast::RecordExpr {
                name,
                name_span: _,
                fields,
            } = value.as_ref();
            size.text(name)?;
            pending.push(Work::Arguments(fields), size, false)
        }
        ast::ExprKind::Projection(value) => {
            size.boxed(value.as_ref())?;
            let ast::ProjectionExpr {
                value,
                field,
                field_span: _,
            } = value.as_ref();
            size.text(field)?;
            pending.push(Work::Expr(value), size, false)
        }
        ast::ExprKind::Repeat(value) => {
            size.boxed(value.as_ref())?;
            let ast::RepeatExpr {
                state,
                state_span: _,
                initial,
                statements: body,
            } = value.as_ref();
            size.text(state)?;
            pending.push(Work::BoxedExpr(initial), size, false)?;
            pending.push(Work::Statements(body), size, false)
        }
        ast::ExprKind::Match { subject, arms } => {
            pending.push(Work::BoxedExpr(subject), size, false)?;
            size.vector(arms)?;
            for ast::MatchArm {
                pattern: pat,
                guard,
                statements: body,
                span: _,
            } in arms
            {
                pending.push(Work::Pattern(pat), size, false)?;
                if let Some(value) = guard {
                    pending.push(Work::Expr(value), size, false)?;
                }
                pending.push(Work::Statements(body), size, false)?;
            }
            Ok(())
        }
        ast::ExprKind::Pipeline {
            initial,
            stages,
            result,
        } => {
            pending.push(Work::BoxedExpr(initial), size, false)?;
            pending.push(Work::Expressions(stages), size, false)?;
            pending.push(Work::BoxedExpr(result), size, false)
        }
        ast::ExprKind::String(value)
        | ast::ExprKind::Integer(value)
        | ast::ExprKind::Number(value)
        | ast::ExprKind::Name(value) => size.text(value),
        ast::ExprKind::Bool(_) | ast::ExprKind::Unit => Ok(()),
        ast::ExprKind::Call {
            name,
            name_span,
            arguments: values,
        } => {
            size.text(name)?;
            size.boxed(name_span.as_ref())?;
            pending.push(Work::Arguments(values), size, false)
        }
        ast::ExprKind::Conditional { condition, yes, no } => {
            pending.push(Work::BoxedExpr(condition), size, false)?;
            pending.push(Work::BoxedExpr(yes), size, false)?;
            pending.push(Work::BoxedExpr(no), size, false)
        }
    }
}

fn visit_pattern<'a>(
    value: &'a ast::Pattern,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    let ast::Pattern { kind, span: _ } = value;
    match kind {
        ast::PatternKind::Empty | ast::PatternKind::Anything => Ok(()),
        ast::PatternKind::Cons {
            head: left,
            tail: right,
        } => {
            size.text(&left.0)?;
            size.text(&right.0)
        }
        ast::PatternKind::Pair { left, right } => {
            pending.push(Work::Pattern(left), size, true)?;
            pending.push(Work::Pattern(right), size, true)
        }
        ast::PatternKind::Name(name) => size.text(name),
        ast::PatternKind::Constructor(ast::ConstructorPattern {
            name,
            name_span: _,
            payload,
        }) => {
            size.text(name)?;
            if let Some(payload) = payload {
                pending.push(Work::Pattern(payload), size, true)?;
            }
            Ok(())
        }
        ast::PatternKind::Fields(values) => {
            size.vector(values)?;
            for ast::FieldPattern {
                field,
                field_span: _,
                local,
                local_span: _,
            } in values
            {
                size.text(field)?;
                size.text(local)?;
            }
            Ok(())
        }
        ast::PatternKind::Literal(value) => pending.push(Work::Expr(value), size, false),
    }
}
fn visit_narrative<'a>(
    value: &'a ast::NarrativeExpr,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    match value {
        ast::NarrativeExpr::Text(value) => size.text(value),
        ast::NarrativeExpr::Set { element, values } => {
            pending.push(Work::Type(element), size, true)?;
            pending.push(Work::Expr(values), size, false)
        }
        ast::NarrativeExpr::Dictionary {
            key,
            value,
            entries,
        } => {
            pending.push(Work::Type(key), size, true)?;
            pending.push(Work::Type(value), size, true)?;
            size.vector(entries)?;
            for (key, value) in entries {
                pending.push(Work::Expr(key), size, false)?;
                pending.push(Work::Expr(value), size, false)?;
            }
            Ok(())
        }
        ast::NarrativeExpr::Check {
            value,
            rule,
            rule_span: _,
            mode: _,
        } => {
            size.text(rule)?;
            pending.push(Work::Expr(value), size, false)
        }
        ast::NarrativeExpr::Quantifier(ast::QuantifierExpr {
            mode,
            input,
            binding,
            predicate,
        }) => {
            match mode {
                ast::QuantifierMode::All
                | ast::QuantifierMode::Any
                | ast::QuantifierMode::None
                | ast::QuantifierMode::Most => {}
                ast::QuantifierMode::Count(_, value) => {
                    pending.push(Work::Expr(value), size, false)?
                }
                ast::QuantifierMode::Percent(_, value, _) => size.text(value)?,
            }
            size.text(&binding.0)?;
            pending.push(Work::Expr(input), size, false)?;
            pending.push(Work::Expr(predicate), size, false)
        }
        ast::NarrativeExpr::Query(ast::QueryExpr {
            input,
            binding,
            parallel: _,
            stages,
        }) => {
            size.text(&binding.0)?;
            pending.push(Work::Expr(input), size, false)?;
            size.vector(stages)?;
            for stage in stages {
                match stage {
                    ast::QueryStage::Filter(value)
                    | ast::QueryStage::Sort(value, _)
                    | ast::QueryStage::Take(value)
                    | ast::QueryStage::Unique(value) => {
                        pending.push(Work::Expr(value), size, false)?
                    }
                    ast::QueryStage::Map(value, binding)
                    | ast::QueryStage::Group(value, binding) => {
                        size.text(&binding.0)?;
                        pending.push(Work::Expr(value), size, false)?;
                    }
                    ast::QueryStage::Join {
                        right,
                        binding,
                        condition,
                        output,
                        left: _,
                    } => {
                        size.text(&binding.0)?;
                        size.text(&output.0)?;
                        pending.push(Work::Expr(right), size, false)?;
                        pending.push(Work::Expr(condition), size, false)?;
                    }
                    ast::QueryStage::Aggregate(_, value, _) => {
                        if let Some(value) = value {
                            pending.push(Work::Expr(value), size, false)?;
                        }
                    }
                }
            }
            Ok(())
        }
        ast::NarrativeExpr::ExtractValue { key, input } => {
            pending.push(Work::Expr(key), size, false)?;
            pending.push(Work::Expr(input), size, false)
        }
        ast::NarrativeExpr::ExtractPath {
            path,
            path_span: _,
            input,
        } => {
            size.text(path)?;
            pending.push(Work::Expr(input), size, false)
        }
    }
}

#[cfg(test)]
mod tests;

fn visit_statement<'a>(
    value: &'a ast::Statement,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    match value {
        ast::Statement::ForEach(value) => {
            size.boxed(value.as_ref())?;
            let ast::ForEach {
                item,
                index,
                input,
                statements: body,
                span: _,
            } = value.as_ref();
            size.text(&item.0)?;
            if let Some((name, _, _)) = index {
                size.text(name)?;
            }
            pending.push(Work::Expr(input), size, false)?;
            pending.push(Work::Statements(body), size, false)
        }
        ast::Statement::Let {
            name,
            span: _,
            annotation,
            value,
        } => {
            size.text(name)?;
            if let Some(ty) = annotation {
                pending.push(Work::Type(ty), size, true)?;
            }
            pending.push(Work::Expr(value), size, false)
        }
        ast::Statement::CoreExit {
            kind: _,
            value,
            depth: _,
            span: _,
        }
        | ast::Statement::Return(value)
        | ast::Statement::Yield(value)
        | ast::Statement::Perform(value)
        | ast::Statement::Match(value) => pending.push(Work::Expr(value), size, false),
        ast::Statement::LoopExit {
            kind: _,
            value,
            span: _,
        } => {
            if let Some(value) = value {
                pending.push(Work::Expr(value), size, false)?;
            }
            Ok(())
        }
        ast::Statement::CoreTrap(_) => Ok(()),
    }
}

enum Work<'a> {
    Module(&'a ast::Module),
    Alias(&'a ast::AliasDeclaration),
    Variant(&'a ast::VariantDeclaration),
    Record(&'a ast::RecordDeclaration),
    Type(&'a ast::Type),
    Rule(&'a ast::RuleDeclaration),
    Function(&'a ast::Function),
    Statements(&'a Vec<ast::Statement>),
    Statement(&'a ast::Statement),
    Arguments(&'a Vec<ast::Argument>),
    Expressions(&'a Vec<ast::Expr>),
    BoxedExpr(&'a ast::Expr),
    Expr(&'a ast::Expr),
    Kind(&'a ast::ExprKind),
    Pattern(&'a ast::Pattern),
    Narrative(&'a ast::NarrativeExpr),
}
fn visit<'a>(
    value: Work<'a>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result {
    match value {
        Work::Module(value) => visit_add_module(value, size, pending),
        Work::Alias(value) => visit_add_alias(value, size, pending),
        Work::Variant(value) => visit_add_variant(value, size, pending),
        Work::Record(value) => visit_add_record(value, size, pending),
        Work::Type(value) => visit_add_type(value, size, pending),
        Work::Rule(value) => visit_add_rule(value, size, pending),
        Work::Function(value) => visit_function(value, size, pending),
        Work::Statements(value) => visit_statements(value, size, pending),
        Work::Statement(value) => visit_statement(value, size, pending),
        Work::Arguments(value) => visit_arguments(value, size, pending),
        Work::Expressions(value) => visit_expressions(value, size, pending),
        Work::BoxedExpr(value) => visit_boxed_expr(value, size, pending),
        Work::Expr(value) => visit_add_expr(value, size, pending),
        Work::Kind(value) => visit_add_kind(value, size, pending),
        Work::Pattern(value) => visit_pattern(value, size, pending),
        Work::Narrative(value) => visit_narrative(value, size, pending),
    }
}

pub(super) fn add_module(value: &ast::Module, size: &mut RetainedSize) -> Result {
    size.walk(Work::Module(value), false, visit)
}

pub(super) fn add_alias(value: &ast::AliasDeclaration, size: &mut RetainedSize) -> Result {
    size.walk(Work::Alias(value), false, visit)
}

pub(super) fn add_variant(value: &ast::VariantDeclaration, size: &mut RetainedSize) -> Result {
    size.walk(Work::Variant(value), false, visit)
}

pub(super) fn add_record(value: &ast::RecordDeclaration, size: &mut RetainedSize) -> Result {
    size.walk(Work::Record(value), false, visit)
}

pub(super) fn add_type(value: &ast::Type, size: &mut RetainedSize) -> Result {
    size.walk(Work::Type(value), true, visit)
}

pub(super) fn add_rule(value: &ast::RuleDeclaration, size: &mut RetainedSize) -> Result {
    size.walk(Work::Rule(value), false, visit)
}

pub(super) fn add_expr(value: &ast::Expr, size: &mut RetainedSize) -> Result {
    size.walk(Work::Expr(value), false, visit)
}

pub(super) fn add_kind(value: &ast::ExprKind, size: &mut RetainedSize) -> Result {
    size.walk(Work::Kind(value), true, visit)
}
