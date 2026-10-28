//! Retained typed bodies reuse the checker's existing semantic representation.
use super::super::*;
use super::{
    calls_storage,
    storage::{Pending, RetainedSize},
    syntax_storage,
};

fn visit_add_type<'a>(
    value: &'a Ty,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    match value {
        Ty::Int | Ty::Number | Ty::String | Ty::Bool | Ty::Unit | Ty::Never | Ty::Var(_) => Ok(()),
        Ty::Rigid { id: _, name } => size.shared(name, |_, _| Ok(())),
        Ty::Named(name, arguments) => {
            size.text(name)?;
            size.vector(arguments)?;
            for value in arguments {
                pending.push(Work::Type(value), size, true)?;
            }
            Ok(())
        }
        Ty::Function(parameters, result, _) => {
            size.vector(parameters)?;
            for (label, value) in parameters {
                size.text(label)?;
                pending.push(Work::Type(value), size, true)?;
            }
            size.boxed(result.as_ref())?;
            pending.push(Work::Type(result), size, true)
        }
    }
}
fn visit_add_binding<'a>(
    value: &'a Binding,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    let Binding {
        id: _,
        name,
        ty,
        span: _,
        parameter,
        incomplete: _,
    } = value;
    size.text(name)?;
    pending.push(Work::Type(ty), size, true)?;
    if let Some(parameter) = parameter {
        size.shared(parameter, |size, (function, label)| {
            size.text(function)?;
            size.text(label)
        })?;
    }
    Ok(())
}
fn visit_add_signature<'a>(
    value: &'a Signature,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    let Signature {
        origins,
        parameters,
        result,
        effects: _,
        rigids,
        generic_names,
        constraints,
    } = value;
    size.shared(origins, |size, value| {
        let SignatureOrigins {
            name,
            parameters,
            result: _,
            constraints,
            effects: _,
            defaults,
        } = value;
        size.text(name)?;
        size.map(defaults)?;
        for (label, value) in defaults {
            size.text(label)?;
            super::syntax_storage::add_expr(value, size)?;
        }
        size.map(parameters)?;
        for name in parameters.keys() {
            size.text(name)?;
        }
        size.vector(constraints)
    })?;
    size.vector(parameters)?;
    for (name, value) in parameters {
        size.text(name)?;
        pending.push(Work::Type(value), size, true)?;
    }
    pending.push(Work::Type(result), size, true)?;
    size.vector(rigids)?;
    size.vector(generic_names)?;
    for name in generic_names {
        size.text(name)?;
    }
    size.vector(constraints)?;
    for (value, _) in constraints {
        pending.push(Work::Type(value), size, true)?;
    }
    Ok(())
}
pub(super) fn add_origin(
    value: &source_origins::CheckedOrigin,
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    let source_origins::CheckedOrigin {
        declaration,
        source,
        declaration_span: _,
        derivation: _,
        rigids,
    } = value;
    let rava_core::source_ownership::SnapshotRef {
        file: _,
        revision: _,
        content_digest,
    } = source;
    calls_storage::add_key(declaration, size)?;
    size.text(content_digest)?;
    size.vector(rigids)
}
fn visit_add_function<'a>(
    value: &'a Function,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    let Function {
        source_origin,
        name,
        span: _,
        signature,
        parameters,
        captures,
        body,
        lambda: _,
    } = value;
    if let Some(origin) = source_origin {
        add_origin(origin, size)?;
    }
    size.text(name)?;
    pending.push(Work::Signature(signature), size, false)?;
    size.vector(parameters)?;
    for Parameter { label, binding } in parameters {
        size.text(label)?;
        pending.push(Work::Binding(binding), size, false)?;
    }
    size.vector(captures)?;
    for binding in captures {
        pending.push(Work::Binding(binding), size, false)?;
    }
    pending.push(Work::Statements(body), size, false)
}
fn visit_add_boxed<'a>(
    value: &'a Expr,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    size.boxed(value)?;
    pending.push(Work::Expr(value), size, true)
}
fn visit_add_expr<'a>(
    value: &'a Expr,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    let Expr {
        ty,
        kind,
        span: _,
        exits,
    } = value;
    pending.push(Work::Type(ty), size, true)?;
    size.set(exits)?;
    match kind {
        Kind::Missing(_) => Ok(()),
        Kind::Literal(value) => syntax_storage::add_kind(value, size),
        Kind::Binding(value) => pending.push(Work::Binding(value), size, false),
        Kind::Construct { case: _, payload } => {
            if let Some(value) = payload {
                pending.push(Work::Boxed(value), size, false)?;
            }
            Ok(())
        }
        Kind::Record(fields) => {
            size.vector(fields)?;
            for (name, value) in fields {
                size.text(name)?;
                pending.push(Work::Expr(value), size, true)?;
            }
            Ok(())
        }
        Kind::Project(value, field, _) => {
            pending.push(Work::Boxed(value), size, false)?;
            size.text(field)
        }
        Kind::List(values) => {
            size.vector(values)?;
            for value in values {
                pending.push(Work::Expr(value), size, true)?;
            }
            Ok(())
        }
        Kind::Pair(left, right) | Kind::Binary(_, left, right) => {
            pending.push(Work::Boxed(left), size, false)?;
            pending.push(Work::Boxed(right), size, false)
        }
        Kind::Unary(_, value) | Kind::Coerce(value) => {
            pending.push(Work::Boxed(value), size, false)
        }
        Kind::Call { target, arguments } => {
            pending.push(Work::Target(target), size, false)?;
            size.vector(arguments)?;
            for (name, value) in arguments {
                size.text(name)?;
                pending.push(Work::Expr(value), size, true)?;
            }
            Ok(())
        }
        Kind::Function { target, captures } => {
            pending.push(Work::Target(target), size, false)?;
            size.vector(captures)?;
            for value in captures {
                pending.push(Work::Binding(value), size, false)?;
            }
            Ok(())
        }
        Kind::Conditional(condition, left, right) => {
            pending.push(Work::Boxed(condition), size, false)?;
            pending.push(Work::Boxed(left), size, false)?;
            pending.push(Work::Boxed(right), size, false)
        }
        Kind::Match {
            subject,
            arms,
            target: _,
        } => {
            pending.push(Work::Boxed(subject), size, false)?;
            size.vector(arms)?;
            for Arm {
                pattern,
                guard,
                body,
                span: _,
            } in arms
            {
                pending.push(Work::Pattern(pattern), size, false)?;
                if let Some(value) = guard {
                    pending.push(Work::Expr(value), size, true)?;
                }
                pending.push(Work::Statements(body), size, false)?;
            }
            Ok(())
        }
        Kind::Pipeline {
            initial,
            stages,
            subject,
            result,
        } => {
            pending.push(Work::Boxed(initial), size, false)?;
            size.vector(stages)?;
            for (binding, value) in stages {
                pending.push(Work::Binding(binding), size, false)?;
                pending.push(Work::Expr(value), size, true)?;
            }
            pending.push(Work::Binding(subject), size, false)?;
            pending.push(Work::Boxed(result), size, false)
        }
        Kind::Repeat {
            state,
            initial,
            body,
            target: _,
        } => {
            pending.push(Work::Binding(state), size, false)?;
            pending.push(Work::Boxed(initial), size, false)?;
            pending.push(Work::Statements(body), size, false)
        }
        Kind::Propagate(value, ty) => {
            pending.push(Work::Boxed(value), size, false)?;
            pending.push(Work::Type(ty), size, true)
        }
        Kind::Extract(value, alternative) => {
            pending.push(Work::Boxed(value), size, false)?;
            if let Some(value) = alternative {
                pending.push(Work::Boxed(value), size, false)?;
            }
            Ok(())
        }
    }
}
fn visit_add_target<'a>(
    value: &'a Target,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    match value {
        Target::Named(_, types) => {
            size.vector(types)?;
            for value in types {
                pending.push(Work::Type(value), size, true)?;
            }
            Ok(())
        }
        Target::Local(value) => pending.push(Work::Boxed(value), size, false),
        Target::Primitive(name, signature) => {
            size.text(name)?;
            pending.push(Work::Signature(signature), size, false)
        }
        Target::Standard(intrinsic, signature) => {
            calls_storage::add_intrinsic(intrinsic, size)?;
            pending.push(Work::Signature(signature), size, false)
        }
        Target::Adapter(bridge, signature) => {
            calls_storage::add_bridge(bridge, size)?;
            pending.push(Work::Signature(signature), size, false)
        }
    }
}
fn visit_add_statements<'a>(
    values: &'a Vec<Statement>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    size.vector(values)?;
    for value in values {
        pending.push(Work::Statement(value), size, true)?;
    }
    Ok(())
}
fn visit_add_pattern<'a>(
    value: &'a Pattern,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    match value {
        Pattern::Any(_) => Ok(()),
        Pattern::Literal(value) => syntax_storage::add_expr(value, size),
        Pattern::Bind(value) => pending.push(Work::Binding(value), size, false),
        Pattern::Case {
            case: _,
            payload,
            span: _,
        } => {
            if let Some(value) = payload {
                pending.push(Work::Pattern(value), size, true)?;
            }
            Ok(())
        }
        Pattern::Fields(fields, _) => {
            size.vector(fields)?;
            for (name, value) in fields {
                size.text(name)?;
                pending.push(Work::Binding(value), size, false)?;
            }
            Ok(())
        }
        Pattern::Cons {
            head: left,
            tail: right,
            span: _,
        } => {
            pending.push(Work::Binding(left), size, false)?;
            pending.push(Work::Binding(right), size, false)
        }
        Pattern::Pair {
            left,
            right,
            span: _,
        } => {
            pending.push(Work::Pattern(left), size, true)?;
            pending.push(Work::Pattern(right), size, true)
        }
    }
}
pub(super) fn add_concept(
    value: &concepts::CheckedConcept,
    size: &mut RetainedSize<'_>,
) -> Result<(), Diagnostic> {
    use concepts::*;
    let CheckedConcept {
        declaration,
        declaration_span: _,
        representation: _,
        parameters,
        members,
        construction: _,
        comparison,
        comparison_safe,
    } = value;
    calls_storage::add_key(declaration, size)?;
    size.vector(parameters)?;
    match members {
        CheckedMembers::Record(fields) => {
            size.vector(fields)?;
            for CheckedField {
                name,
                ty,
                access: _,
                source: _,
                modifier: _,
            } in fields
            {
                size.text(name)?;
                add_type(ty, size)?;
            }
        }
        CheckedMembers::Variant(cases) => {
            size.vector(cases)?;
            for (name, ty, _) in cases {
                size.text(name)?;
                if let Some(ty) = ty {
                    add_type(ty, size)?;
                }
            }
        }
    }
    match comparison {
        CheckedComparison::Structural | CheckedComparison::None => {}
        CheckedComparison::Selected(selection) => {
            size.boxed(selection.as_ref())?;
            let CheckedSelection {
                capability: _,
                function,
                function_index: _,
                generic_to_owner,
                result,
                requirements,
                target_span: _,
                key_span: _,
                clause_span: _,
            } = selection.as_ref();
            calls_storage::add_key(function, size)?;
            size.vector(generic_to_owner)?;
            add_type(result, size)?;
            size.vector(requirements)?;
            for (ty, _) in requirements {
                add_type(ty, size)?;
            }
        }
    }
    let DerivedPrerequisites {
        impossible: _,
        arguments,
    } = comparison_safe;
    size.set(arguments)
}
fn add_rule(value: &narrative::RuleInfo, size: &mut RetainedSize<'_>) -> Result<(), Diagnostic> {
    let narrative::RuleInfo {
        function: _,
        explanation: _,
        evidence: _,
        subject,
        declaration,
        predicate,
        selector,
        members_phrase,
        policy,
        threshold,
        fingerprint,
        dependencies,
    } = value;
    add_type(subject, size)?;
    syntax_storage::add_rule(declaration, size)?;
    syntax_storage::add_expr(predicate, size)?;
    for value in [selector, members_phrase, policy, threshold]
        .into_iter()
        .flatten()
    {
        size.text(value)?;
    }
    size.text(fingerprint)?;
    size.vector(dependencies)?;
    for value in dependencies {
        size.text(value)?;
    }
    Ok(())
}

pub(super) fn add_checker(
    value: &Checker<'_>,
    size: &mut RetainedSize<'_>,
    presentation_inputs: &dyn Fn(&presentation::NamePresentation) -> Result<(), Diagnostic>,
) -> Result<(), Diagnostic> {
    // Exhaustive destructuring keeps every retained field in this receipt.
    let Checker {
        source_ordinals,
        standard_intrinsics,
        assistance_enabled: _,
        assistance_work: _,
        contextual_numbers: _,
        analyzing: _,
        diagnostics,
        holes,
        globals,
        checking_constants,
        initialization,
        rules,
        checked_headers,
        imported_functions,
        imported_headers,
        narrative_type_requests,
        query_origins,
        argument_origins,
        semantic_origins,
        generic_origins,
        rigid_names,
        editor_bindings,
        editor_calls,
        incomplete_reads: _,
        module: _,
        solver,
        signatures,
        invalid_types,
        invalid_vocabulary,
        failed_globals,
        functions,
        borrowed_parameters,
        names,
        declarations,
        aliases,
        constructors,
        rigid_requirements,
        requirements,
        concepts,
        comparison_safety,
        generic_instances,
        next_rigid: _,
        next_binding: _,
        next_target: _,
    } = value;
    // The successful freeze drops inference/editor working state before measuring.
    debug_assert!(diagnostics.is_empty() && holes.is_empty() && checking_constants.is_empty());
    debug_assert!(
        narrative_type_requests.borrow().is_empty()
            && query_origins.is_empty()
            && argument_origins.is_empty()
    );
    debug_assert!(editor_bindings.is_none() && editor_calls.is_none());
    debug_assert!(
        invalid_types.is_empty()
            && invalid_vocabulary.is_empty()
            && failed_globals.is_empty()
            && requirements.is_empty()
    );
    super::semantic_storage::add_origins(&semantic_origins.borrow(), size)?;
    size.map(source_ordinals)?;
    for key in source_ordinals.keys() {
        calls_storage::add_key(key, size)?;
    }
    calls_storage::add_calls(standard_intrinsics, size, presentation_inputs)?;
    size.map(globals)?;
    for (name, value) in globals {
        size.text(name)?;
        add_binding(value, size)?;
    }
    size.vector(initialization)?;
    for name in initialization {
        size.text(name)?;
    }
    size.map(rules)?;
    for (name, value) in rules {
        size.text(name)?;
        add_rule(value, size)?;
    }
    let super::headers::CheckedHeaderTypes {
        aliases: header_aliases,
        nouns,
        members,
    } = checked_headers;
    imported_functions.validate(value, size.span())?;
    imported_functions.add_storage(size)?;
    imported_headers.add_storage(size)?;
    size.map(header_aliases)?;
    for (name, ty) in header_aliases {
        size.text(name)?;
        add_type(ty, size)?;
    }
    size.map(nouns)?;
    for ((_, name), value) in nouns {
        let super::headers::CheckedNoun {
            subject,
            name_span: _,
            declaration_span: _,
        } = value;
        size.text(name)?;
        add_type(subject, size)?;
    }
    size.map(members)?;
    for ((_, name), value) in members {
        let super::headers::CheckedMembersHeader {
            subject,
            selector,
            name_span: _,
            declaration_span: _,
        } = value;
        size.text(name)?;
        add_type(subject, size)?;
        selector.add_storage(size)?;
    }
    size.map(generic_origins)?;
    size.map(rigid_names)?;
    for name in rigid_names.values() {
        size.shared(name, |_, _| Ok(()))?;
    }
    size.vector(solver.retained_variables())?;
    for value in solver.retained_variables().iter().flatten() {
        add_type(value, size)?;
    }
    if let Some(presentation) = &solver.presentation
        && !standard_intrinsics
            .presentation
            .as_ref()
            .is_some_and(|expected| std::sync::Arc::ptr_eq(expected, presentation))
    {
        return Err(interface_concepts::reference_failure(
            "checked row solver",
            "The retained solver must share the row's admitted name presentation.",
            size.span(),
        ));
    }
    size.vector(signatures)?;
    for signature in signatures {
        match signature {
            Ok(value) => add_signature(value, size)?,
            Err(_) => {
                return Err(interface_concepts::reference_failure(
                    "checked row signature",
                    "Every retained function signature must have passed checking.",
                    value
                        .module
                        .functions
                        .first()
                        .map_or(size.span(), |f| f.span),
                ));
            }
        }
    }
    size.vector(functions)?;
    for function in functions.iter().flatten() {
        add_function(function, size)?;
    }
    size.map(borrowed_parameters)?;
    for (name, parameters) in borrowed_parameters {
        size.text(name)?;
        size.set(parameters)?;
        for name in parameters {
            size.text(name)?;
        }
    }
    size.map(names)?;
    for name in names.keys() {
        size.text(name)?;
    }
    size.map(declarations)?;
    for (name, declaration) in declarations {
        size.text(name)?;
        match declaration {
            Declaration::Record(value) => syntax_storage::add_record(value, size)?,
            Declaration::Variant(value) => syntax_storage::add_variant(value, size)?,
        }
    }
    size.map(aliases)?;
    for (name, alias) in aliases {
        size.text(name)?;
        syntax_storage::add_alias(alias, size)?;
    }
    size.map(constructors)?;
    for (name, constructors) in constructors {
        size.text(name)?;
        size.vector(constructors)?;
        for (name, _) in constructors {
            size.text(name)?;
        }
    }
    size.map(rigid_requirements)?;
    size.map(concepts)?;
    for (name, concept) in concepts {
        size.text(name)?;
        add_concept(concept, size)?;
    }
    size.set(&comparison_safety.borrow())?;
    size.vector(generic_instances)?;
    for (_, types, _) in generic_instances {
        size.vector(types)?;
        for value in types {
            add_type(value, size)?;
        }
    }
    Ok(())
}

fn visit_add_statement<'a>(
    value: &'a Statement,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    match value {
        Statement::Let(binding, value) => {
            pending.push(Work::Binding(binding), size, false)?;
            pending.push(Work::Expr(value), size, true)
        }
        Statement::Return(value) | Statement::Yield(value, _) | Statement::Perform(value) => {
            pending.push(Work::Expr(value), size, true)
        }
        Statement::Exit {
            kind: _,
            target: _,
            value,
            span: _,
        } => {
            if let Some(value) = value {
                pending.push(Work::Expr(value), size, true)?;
            }
            Ok(())
        }
        Statement::ForEach {
            item,
            index,
            input,
            body,
            target: _,
            span: _,
        } => {
            pending.push(Work::Binding(item), size, false)?;
            if let Some((index, _)) = index {
                pending.push(Work::Binding(index), size, false)?;
            }
            pending.push(Work::Expr(input), size, true)?;
            pending.push(Work::Statements(body), size, false)
        }
    }
}

enum Work<'a> {
    Type(&'a Ty),
    Binding(&'a Binding),
    Signature(&'a Signature),
    Function(&'a Function),
    Boxed(&'a Expr),
    Expr(&'a Expr),
    Target(&'a Target),
    Statements(&'a Vec<Statement>),
    Statement(&'a Statement),
    Pattern(&'a Pattern),
}
fn visit<'a>(
    value: Work<'a>,
    size: &mut RetainedSize<'_>,
    pending: &mut Pending<Work<'a>>,
) -> Result<(), Diagnostic> {
    match value {
        Work::Type(value) => visit_add_type(value, size, pending),
        Work::Binding(value) => visit_add_binding(value, size, pending),
        Work::Signature(value) => visit_add_signature(value, size, pending),
        Work::Function(value) => visit_add_function(value, size, pending),
        Work::Boxed(value) => visit_add_boxed(value, size, pending),
        Work::Expr(value) => visit_add_expr(value, size, pending),
        Work::Target(value) => visit_add_target(value, size, pending),
        Work::Statements(value) => visit_add_statements(value, size, pending),
        Work::Statement(value) => visit_add_statement(value, size, pending),
        Work::Pattern(value) => visit_add_pattern(value, size, pending),
    }
}

pub(super) fn add_type(value: &Ty, size: &mut RetainedSize) -> Result<(), Diagnostic> {
    size.walk(Work::Type(value), true, visit)
}

fn add_binding(value: &Binding, size: &mut RetainedSize) -> Result<(), Diagnostic> {
    size.walk(Work::Binding(value), false, visit)
}

pub(super) fn add_signature(value: &Signature, size: &mut RetainedSize) -> Result<(), Diagnostic> {
    size.walk(Work::Signature(value), false, visit)
}

fn add_function(value: &Function, size: &mut RetainedSize) -> Result<(), Diagnostic> {
    size.walk(Work::Function(value), false, visit)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deep_types_and_bodies_use_the_bounded_work_stack() {
        let source = rava_source::SourceStore::default()
            .add("typed.rava", b"value", rava_source::SourceLimit::default())
            .unwrap();
        let span = source.span(0..5).unwrap();
        let mut ty = Ty::Int;
        for _ in 0..511 {
            ty = Ty::Named("List".into(), vec![ty]);
        }
        let mut size = RetainedSize::new(1 << 25, span, &|_| false);
        add_type(&ty, &mut size).unwrap();
        ty = Ty::Named("List".into(), vec![ty]);
        assert_eq!(add_type(&ty, &mut size).unwrap_err().code, "E_LIMIT");
        add_type(&Ty::Int, &mut size).unwrap();

        let mut expression = Expr {
            ty: Ty::Unit,
            kind: Kind::Missing(0),
            span,
            exits: BTreeSet::new(),
        };
        for _ in 0..510 {
            expression = Expr {
                ty: Ty::Unit,
                kind: Kind::Coerce(Box::new(expression)),
                span,
                exits: BTreeSet::new(),
            };
        }
        let mut size = RetainedSize::new(1 << 25, span, &|_| false);
        size.walk(Work::Expr(&expression), true, visit).unwrap();
        for _ in 0..2 {
            expression = Expr {
                ty: Ty::Unit,
                kind: Kind::Coerce(Box::new(expression)),
                span,
                exits: BTreeSet::new(),
            };
        }
        let error = size.walk(Work::Expr(&expression), true, visit).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
        error.explanation.as_ref().unwrap().validate().unwrap();
    }
}
