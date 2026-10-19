//! Semantic facts copied from the fully checked surface tree before normalization.
use super::*;
use rava_core::{
    SemanticArgument, SemanticFact, SemanticFactDetails as Details, SemanticFactKind as FactKind,
};

type TargetMap = BTreeMap<usize, (String, Span)>;
pub(super) type Origins = BTreeMap<
    (
        rava_source::FileId,
        rava_source::RevisionId,
        usize,
        usize,
        String,
    ),
    SemanticFact,
>;

impl Checker<'_> {
    /// Record an occurrence at the point where ordinary checking resolves it.
    /// Repeated instantiation retains the original declaration's identity.
    pub(super) fn name_origin(
        &self,
        name: &str,
        role: &str,
        span: Span,
        definition: Option<Span>,
        is_declaration: bool,
    ) -> Result<(), Diagnostic> {
        let key = (
            span.file(),
            span.revision(),
            span.range().start,
            span.range().end,
            role.into(),
        );
        let mut origins = self.semantic_origins.borrow_mut();
        if origins.contains_key(&key) {
            return Ok(());
        }
        if origins.len() >= rava_core::MAX_SEMANTIC_FACTS {
            return Err(type_diagnostics::limit(
                "semantic facts",
                rava_core::MAX_SEMANTIC_FACTS,
                origins.len() + 1,
                "R072",
                span,
            ));
        }
        origins.insert(
            key,
            SemanticFact {
                kind: if is_declaration {
                    FactKind::Declaration
                } else {
                    FactKind::Reference
                },
                span,
                definition,
                identity: name.into(),
                display_type: None,
                effects: Vec::new(),
                details: if is_declaration {
                    Details::Declaration { role: role.into() }
                } else {
                    Details::Reference { role: role.into() }
                },
            },
        );
        Ok(())
    }

    pub(super) fn type_origin(
        &self,
        name: &str,
        span: Span,
        parameters: &BTreeMap<String, Ty>,
    ) -> Result<(), Diagnostic> {
        let name = name.strip_prefix("Core.").unwrap_or(name);
        if name.starts_with('$')
            && self
                .standard_intrinsics
                .linked_symbols
                .as_ref()
                .is_none_or(|symbols| symbols.key(name).is_none())
        {
            return Ok(());
        }
        let (role, definition) = if let Some(parameter) = parameters.get(name) {
            let Ty::Rigid { id, .. } = parameter else {
                return Ok(());
            };
            ("type_parameter", self.generic_origins.get(id).copied())
        } else if let Some(alias) = self.aliases.get(name) {
            ("type", Some(alias.name_span))
        } else {
            ("type", self.declarations.get(name).map(Declaration::span))
        };
        self.name_origin(name, role, span, definition, false)
    }

    pub(super) fn field_origin(&self, ty: &Ty, name: &str, span: Span) -> Result<(), Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        if let Ty::Named(owner, _) = ty {
            let definition = match self.declarations.get(&owner) {
                Some(Declaration::Record(record)) => record
                    .fields
                    .iter()
                    .find(|f| f.name == name)
                    .map(|f| f.span),
                _ => None,
            };
            self.name_origin(&format!("{owner}.{name}"), "field", span, definition, false)?;
        }
        Ok(())
    }

    pub(super) fn constructor_origin(
        &self,
        ty: &Ty,
        case: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        let ty = self.solver.resolve_checked(ty, span)?;
        if let Ty::Named(owner, _) = &ty {
            self.type_origin(owner, span, &BTreeMap::new())?;
            if let Some((name, _)) = self.cases(&ty, span)?.get(case) {
                let definition = match self.declarations.get(owner) {
                    Some(Declaration::Variant(variant)) => variant.cases.get(case).map(|c| c.span),
                    _ => None,
                };
                self.name_origin(
                    &format!("{owner}.{name}"),
                    "constructor",
                    span,
                    definition,
                    false,
                )?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct TargetInfo {
    identity: String,
    definition: Option<Span>,
    parameters: Vec<String>,
    parameter_definitions: Vec<(String, Span)>,
    effects: Vec<String>,
    type_arguments: Vec<(String, String)>,
}

fn resolved(checker: &Checker<'_>, ty: &Ty, span: Span) -> Result<String, Diagnostic> {
    checker.display_type(&checker.solver.resolve_checked(ty, span)?, span)
}

fn declaration(
    facts: &mut Vec<SemanticFact>,
    identity: impl Into<String>,
    role: impl Into<String>,
    span: Span,
    display_type: Option<String>,
    effects: Vec<String>,
) {
    let identity = identity.into();
    // A requirement sentence's member binding is generated, not written.
    if identity == "_member" {
        return;
    }
    facts.push(SemanticFact {
        kind: FactKind::Declaration,
        span,
        definition: Some(span),
        identity,
        display_type,
        effects,
        details: Details::Declaration { role: role.into() },
    });
}

fn reference(
    facts: &mut Vec<SemanticFact>,
    identity: impl Into<String>,
    role: impl Into<String>,
    span: Span,
    definition: Option<Span>,
    display_type: Option<String>,
) {
    facts.push(SemanticFact {
        kind: FactKind::Reference,
        span,
        definition,
        identity: identity.into(),
        display_type,
        effects: Vec::new(),
        details: Details::Reference { role: role.into() },
    });
}

fn target_info(
    checker: &Checker<'_>,
    target: &Target,
    span: Span,
) -> Result<TargetInfo, Diagnostic> {
    match target {
        Target::Named(index, arguments) => {
            let function = checker
                .functions
                .get(*index)
                .and_then(Option::as_ref)
                .ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::SemanticCallTargetIsAbsent,
                        "R068",
                        span,
                    )
                })?;
            let signature = checker
                .signatures
                .get(*index)
                .and_then(|s| s.as_ref().ok())
                .ok_or_else(|| {
                    crate::failures::internal(
                        crate::failures::Check::SemanticCallSignatureIsAbsent,
                        "R068",
                        span,
                    )
                })?;
            Ok(TargetInfo {
                identity: function.name.clone(),
                definition: Some(function.span),
                parameters: signature
                    .parameters
                    .iter()
                    .map(|(label, _)| label.clone())
                    .collect(),
                parameter_definitions: function
                    .parameters
                    .iter()
                    .map(|p| (p.label.clone(), p.binding.span))
                    .collect(),
                effects: effect_strings(signature.effects),
                type_arguments: signature
                    .generic_names
                    .iter()
                    .zip(arguments)
                    .map(|(name, ty)| Ok((name.clone(), resolved(checker, ty, span)?)))
                    .collect::<Result<Vec<_>, Diagnostic>>()?,
            })
        }
        Target::Primitive(name, signature) => Ok(TargetInfo {
            identity: name.clone(),
            definition: None,
            parameter_definitions: Vec::new(),
            parameters: signature
                .parameters
                .iter()
                .map(|(label, _)| label.clone())
                .collect(),
            effects: effect_strings(signature.effects),
            type_arguments: Vec::new(),
        }),
        Target::Standard(_, signature) | Target::Adapter(_, signature) => Ok(TargetInfo {
            identity: signature.origins.name.clone(),
            definition: None,
            parameter_definitions: Vec::new(),
            parameters: signature
                .parameters
                .iter()
                .map(|(label, _)| label.clone())
                .collect(),
            effects: effect_strings(signature.effects),
            type_arguments: Vec::new(),
        }),
        Target::Local(value) => {
            let ty = checker.solver.resolve_checked(&value.ty, span)?;
            let (parameters, effects) = match &ty {
                Ty::Function(parameters, _, effects) => (
                    parameters.iter().map(|(label, _)| label.clone()).collect(),
                    effect_strings(*effects),
                ),
                _ => (Vec::new(), Vec::new()),
            };
            if let Kind::Binding(binding) = &value.kind {
                Ok(TargetInfo {
                    identity: binding.name.clone(),
                    definition: Some(binding.span),
                    parameter_definitions: Vec::new(),
                    parameters,
                    effects,
                    type_arguments: Vec::new(),
                })
            } else {
                Ok(TargetInfo {
                    identity: "local callable".into(),
                    definition: Some(value.span),
                    parameter_definitions: Vec::new(),
                    parameters,
                    effects,
                    type_arguments: Vec::new(),
                })
            }
        }
    }
}

fn pattern(
    checker: &Checker<'_>,
    pattern: &Pattern,
    facts: &mut Vec<SemanticFact>,
) -> Result<(), Diagnostic> {
    let mut binding = |binding: &Binding| -> Result<(), Diagnostic> {
        declaration(
            facts,
            &binding.name,
            "pattern",
            binding.span,
            Some(resolved(checker, &binding.ty, binding.span)?),
            Vec::new(),
        );
        Ok(())
    };
    for value in pattern.bindings() {
        binding(value)?;
    }
    Ok(())
}

fn expr(
    checker: &Checker<'_>,
    value: &Expr,
    function: &str,
    facts: &mut Vec<SemanticFact>,
    targets: &mut TargetMap,
) -> Result<(), Diagnostic> {
    match &value.kind {
        Kind::Missing(_) | Kind::Literal(_) => {}
        Kind::Binding(binding) => {
            reference(
                facts,
                &binding.name,
                if binding.name == "it" {
                    "subject"
                } else {
                    "binding"
                },
                value.span,
                Some(binding.span),
                Some(resolved(checker, &binding.ty, value.span)?),
            );
        }
        Kind::Construct { case, payload } => {
            let ty = checker.solver.resolve_checked(&value.ty, value.span)?;
            if let Ty::Named(name, _) = &ty {
                let cases = checker.cases(&ty, value.span)?;
                if let Some((case_name, _)) = cases.get(*case) {
                    let definition = match checker.declarations.get(name) {
                        Some(Declaration::Variant(variant)) => {
                            variant.cases.get(*case).map(|case| case.span)
                        }
                        _ => None,
                    };
                    reference(
                        facts,
                        format!("{name}.{case_name}"),
                        "constructor",
                        value.span,
                        definition,
                        Some(checker.display_type(&ty, value.span)?),
                    );
                }
            }
            if let Some(payload) = payload {
                expr(checker, payload, function, facts, targets)?;
            }
        }
        Kind::Record(fields) => {
            let ty = checker.solver.resolve_checked(&value.ty, value.span)?;
            let definition = match &ty {
                Ty::Named(name, _) => checker.declarations.get(name).map(Declaration::span),
                _ => None,
            };
            reference(
                facts,
                ty.display(),
                "record_constructor",
                value.span,
                definition,
                Some(checker.display_type(&ty, value.span)?),
            );
            for (_, field) in fields {
                expr(checker, field, function, facts, targets)?;
            }
        }
        Kind::Project(source, field, field_span) => {
            expr(checker, source, function, facts, targets)?;
            let owner_type = resolved(checker, &source.ty, *field_span)?;
            checker.field_origin(&source.ty, field, *field_span)?;
            let definition = match checker.solver.resolve_checked(&source.ty, *field_span)? {
                Ty::Named(name, _) => match checker.declarations.get(&name) {
                    Some(Declaration::Record(record)) => record
                        .fields
                        .iter()
                        .find(|f| f.name == *field)
                        .map(|f| f.span),
                    _ => None,
                },
                _ => None,
            };
            facts.push(SemanticFact {
                kind: FactKind::Projection,
                span: *field_span,
                definition,
                identity: field.clone(),
                display_type: Some(resolved(checker, &value.ty, value.span)?),
                effects: Vec::new(),
                details: Details::Projection {
                    owner_type,
                    field: field.clone(),
                },
            });
        }
        Kind::List(values) => {
            for item in values {
                expr(checker, item, function, facts, targets)?;
            }
        }
        Kind::Pair(left, right) | Kind::Binary(_, left, right) => {
            expr(checker, left, function, facts, targets)?;
            expr(checker, right, function, facts, targets)?;
        }
        Kind::Unary(_, inner) | Kind::Coerce(inner) => {
            expr(checker, inner, function, facts, targets)?;
        }
        Kind::Call { target, arguments } => {
            let target_info = target_info(checker, target, value.span)?;
            for (call_span, label, span) in &checker.argument_origins {
                if *call_span == value.span {
                    if let Some((_, definition)) = target_info
                        .parameter_definitions
                        .iter()
                        .find(|(name, _)| name == label)
                    {
                        reference(
                            facts,
                            label,
                            "argument_label",
                            *span,
                            Some(*definition),
                            None,
                        );
                    } else {
                        reference(
                            facts,
                            format!("{}.{}", target_info.identity, label),
                            "callable_label",
                            *span,
                            target_info.definition,
                            None,
                        );
                    }
                }
            }
            let semantic_arguments = arguments
                .iter()
                .map(|(label, argument)| {
                    let span = checker
                        .argument_origins
                        .iter()
                        .find(|(call_span, source_label, _)| {
                            *call_span == value.span && source_label == label
                        })
                        .map_or(argument.span, |(_, _, span)| *span);
                    Ok(SemanticArgument {
                        label: label.clone(),
                        parameter: target_info
                            .parameters
                            .iter()
                            .find(|parameter| *parameter == label)
                            .cloned()
                            .unwrap_or_else(|| label.clone()),
                        ty: resolved(checker, &argument.ty, argument.span)?,
                        span,
                    })
                })
                .collect::<Result<Vec<_>, Diagnostic>>()?;
            facts.push(SemanticFact {
                kind: FactKind::Call,
                span: value.span,
                definition: target_info.definition,
                identity: target_info.identity,
                display_type: Some(resolved(checker, &value.ty, value.span)?),
                effects: target_info.effects,
                details: Details::Call {
                    arguments: semantic_arguments,
                    type_arguments: target_info.type_arguments,
                },
            });
            if let Target::Local(target) = target {
                expr(checker, target, function, facts, targets)?;
            }
            for (_, argument) in arguments {
                expr(checker, argument, function, facts, targets)?;
            }
        }
        Kind::Function { target, captures } => {
            let target_info = target_info(checker, target, value.span)?;
            reference(
                facts,
                target_info.identity,
                "function",
                value.span,
                target_info.definition,
                Some(resolved(checker, &value.ty, value.span)?),
            );
            if let Some(last) = facts.last_mut() {
                last.effects = target_info.effects;
            }
            for capture in captures {
                reference(
                    facts,
                    &capture.name,
                    "capture",
                    value.span,
                    Some(capture.span),
                    Some(resolved(checker, &capture.ty, capture.span)?),
                );
            }
        }
        Kind::Conditional(condition, yes, no) => {
            expr(checker, condition, function, facts, targets)?;
            expr(checker, yes, function, facts, targets)?;
            expr(checker, no, function, facts, targets)?;
        }
        Kind::Match {
            subject,
            arms,
            target,
        } => {
            expr(checker, subject, function, facts, targets)?;
            targets.insert(*target, ("match".into(), value.span));
            for arm in arms {
                pattern(checker, &arm.pattern, facts)?;
                if let Some(guard) = &arm.guard {
                    expr(checker, guard, function, facts, targets)?;
                }
                statements(checker, &arm.body, function, facts, targets)?;
            }
            targets.remove(target);
        }
        Kind::Pipeline {
            initial,
            stages,
            subject,
            result,
        } => {
            expr(checker, initial, function, facts, targets)?;
            for (binding, stage) in stages {
                declaration(
                    facts,
                    &binding.name,
                    "query_subject",
                    binding.span,
                    Some(resolved(checker, &binding.ty, binding.span)?),
                    Vec::new(),
                );
                expr(checker, stage, function, facts, targets)?;
            }
            declaration(
                facts,
                &subject.name,
                "query_subject",
                subject.span,
                Some(resolved(checker, &subject.ty, subject.span)?),
                Vec::new(),
            );
            expr(checker, result, function, facts, targets)?;
        }
        Kind::Repeat {
            state,
            initial,
            body,
            target,
        } => {
            declaration(
                facts,
                &state.name,
                "repeat_state",
                state.span,
                Some(resolved(checker, &state.ty, state.span)?),
                Vec::new(),
            );
            expr(checker, initial, function, facts, targets)?;
            targets.insert(*target, ("repeat".into(), value.span));
            statements(checker, body, function, facts, targets)?;
            targets.remove(target);
        }
        Kind::Propagate(inner, _) => {
            expr(checker, inner, function, facts, targets)?;
            facts.push(SemanticFact {
                kind: FactKind::Exit,
                span: value.span,
                definition: None,
                identity: "propagate".into(),
                display_type: Some(resolved(checker, &value.ty, value.span)?),
                effects: Vec::new(),
                details: Details::Exit {
                    target_kind: "function".into(),
                    target: function.into(),
                },
            });
        }
        Kind::Extract(input, index) => {
            expr(checker, input, function, facts, targets)?;
            if let Some(index) = index {
                expr(checker, index, function, facts, targets)?;
            }
        }
    }
    Ok(())
}

fn statements(
    checker: &Checker<'_>,
    values: &[Statement],
    function: &str,
    facts: &mut Vec<SemanticFact>,
    targets: &mut TargetMap,
) -> Result<(), Diagnostic> {
    for value in values {
        match value {
            Statement::Let(binding, expression) => {
                expr(checker, expression, function, facts, targets)?;
                declaration(
                    facts,
                    &binding.name,
                    "local",
                    binding.span,
                    Some(resolved(checker, &binding.ty, binding.span)?),
                    Vec::new(),
                );
            }
            Statement::Return(expression) => {
                expr(checker, expression, function, facts, targets)?;
                facts.push(SemanticFact {
                    kind: FactKind::Exit,
                    span: expression.span,
                    definition: None,
                    identity: "return".into(),
                    display_type: Some(resolved(checker, &expression.ty, expression.span)?),
                    effects: Vec::new(),
                    details: Details::Exit {
                        target_kind: "function".into(),
                        target: function.into(),
                    },
                });
            }
            Statement::Yield(expression, target) => {
                expr(checker, expression, function, facts, targets)?;
                let (target_kind, target_span) = targets
                    .get(target)
                    .cloned()
                    .unwrap_or_else(|| ("yield".into(), expression.span));
                facts.push(SemanticFact {
                    kind: FactKind::Exit,
                    span: expression.span,
                    definition: Some(target_span),
                    identity: "yield".into(),
                    display_type: Some(resolved(checker, &expression.ty, expression.span)?),
                    effects: Vec::new(),
                    details: Details::Exit {
                        target_kind,
                        target: target.to_string(),
                    },
                });
            }
            Statement::Perform(expression) => {
                expr(checker, expression, function, facts, targets)?;
            }
            Statement::Exit {
                kind,
                target,
                value,
                span,
            } => {
                if let Some(value) = value {
                    expr(checker, value, function, facts, targets)?;
                }
                let name = match kind {
                    ast::LoopExit::Next => "next",
                    ast::LoopExit::Finish => "finish",
                    ast::LoopExit::Skip => "skip",
                    ast::LoopExit::Stop => "stop",
                };
                let (target_kind, target_span) = targets
                    .get(target)
                    .cloned()
                    .unwrap_or_else(|| ("loop".into(), *span));
                facts.push(SemanticFact {
                    kind: FactKind::Exit,
                    span: *span,
                    definition: Some(target_span),
                    identity: name.into(),
                    display_type: value
                        .as_ref()
                        .map(|value| resolved(checker, &value.ty, value.span))
                        .transpose()?,
                    effects: Vec::new(),
                    details: Details::Exit {
                        target_kind,
                        target: target.to_string(),
                    },
                });
            }
            Statement::ForEach {
                item,
                index,
                input,
                body,
                target,
                span,
            } => {
                expr(checker, input, function, facts, targets)?;
                declaration(
                    facts,
                    &item.name,
                    "for_item",
                    item.span,
                    Some(resolved(checker, &item.ty, item.span)?),
                    Vec::new(),
                );
                if let Some((index, _)) = index {
                    declaration(
                        facts,
                        &index.name,
                        "for_index",
                        index.span,
                        Some(resolved(checker, &index.ty, index.span)?),
                        Vec::new(),
                    );
                }
                targets.insert(*target, ("for_each".into(), *span));
                statements(checker, body, function, facts, targets)?;
                targets.remove(target);
            }
        }
    }
    Ok(())
}

fn present_name(checker: &Checker<'_>, name: &mut String, at: Span) -> Result<(), Diagnostic> {
    let Some(symbols) = &checker.standard_intrinsics.linked_symbols else {
        return Ok(());
    };
    let (base, member) = if symbols.key(name).is_some() {
        (name.as_str(), None)
    } else if let Some((base, member)) = name.split_once('.')
        && symbols.key(base).is_some()
    {
        (base, Some(member))
    } else {
        return Ok(());
    };
    let presentation = checker.presentation(at, &[], &[base])?;
    let displayed = presentation.name(base)?;
    *name = match member {
        Some(member) => presentation.text(format_args!("{displayed}.{member}"))?,
        None => displayed,
    };
    Ok(())
}

pub(super) fn collect(checker: &Checker<'_>) -> Result<Vec<SemanticFact>, Diagnostic> {
    let mut facts = Vec::new();

    for (name, declaration_) in &checker.declarations {
        declaration(
            &mut facts,
            name,
            match declaration_ {
                Declaration::Record(_) => "record",
                Declaration::Variant(_) => "variant",
            },
            declaration_.span(),
            Some(name.clone()),
            Vec::new(),
        );
        match declaration_ {
            Declaration::Record(record) => {
                for field in &record.fields {
                    declaration(
                        &mut facts,
                        format!("{name}.{}", field.name),
                        "field",
                        field.span,
                        None,
                        Vec::new(),
                    );
                }
            }
            Declaration::Variant(variant) => {
                for case in &variant.cases {
                    declaration(
                        &mut facts,
                        format!("{name}.{}", case.name),
                        "constructor",
                        case.span,
                        None,
                        Vec::new(),
                    );
                }
            }
        }
    }
    for (name, alias) in &checker.aliases {
        declaration(
            &mut facts,
            name,
            "alias",
            alias.name_span,
            Some(name.clone()),
            Vec::new(),
        );
    }
    for binding in checker.globals.values() {
        declaration(
            &mut facts,
            &binding.name,
            "constant",
            binding.span,
            Some(resolved(checker, &binding.ty, binding.span)?),
            Vec::new(),
        );
    }

    for function in checker.functions.iter().flatten() {
        // A rule reads in the writer's words: its subject is `it`, and the parameter, the return
        // and a sentence's member binding that the compiler made are not facts the writer wrote.
        // A rule's explanation is generated code and is not listed at all.
        let rule = function.lambda && function.name.starts_with("rule ");
        if rule && (function.name.ends_with(" explanation") || function.name.ends_with(" evidence"))
        {
            continue;
        }
        let function_ty = Ty::Function(
            function.signature.parameters.clone(),
            Box::new(function.signature.result.clone()),
            function.signature.effects,
        );
        declaration(
            &mut facts,
            &function.name,
            if function.lambda {
                "lambda"
            } else {
                "function"
            },
            function.span,
            Some(resolved(checker, &function_ty, function.span)?),
            effect_strings(function.signature.effects),
        );
        for parameter in &function.parameters {
            declaration(
                &mut facts,
                if rule { "it" } else { &parameter.binding.name },
                if rule { "subject" } else { "parameter" },
                parameter.binding.span,
                Some(resolved(
                    checker,
                    &parameter.binding.ty,
                    parameter.binding.span,
                )?),
                Vec::new(),
            );
        }
        let mut targets = TargetMap::new();
        if rule {
            let start = facts.len();
            for statement in &function.body {
                match statement {
                    Statement::Return(expression) => expr(
                        checker,
                        expression,
                        &function.name,
                        &mut facts,
                        &mut targets,
                    )?,
                    other => statements(
                        checker,
                        std::slice::from_ref(other),
                        &function.name,
                        &mut facts,
                        &mut targets,
                    )?,
                }
            }
            let mut index = start;
            while index < facts.len() {
                if facts[index].identity == "_member"
                    && matches!(facts[index].kind, FactKind::Declaration)
                {
                    facts.remove(index);
                } else {
                    index += 1;
                }
            }
        } else {
            statements(
                checker,
                &function.body,
                &function.name,
                &mut facts,
                &mut targets,
            )?;
        }
    }

    for (operation, span, row, row_type, input, output, parallel_requested) in
        &checker.query_origins
    {
        facts.push(SemanticFact {
            kind: FactKind::QueryStage,
            span: *span,
            definition: None,
            identity: operation.clone(),
            display_type: Some(resolved(checker, output, *span)?),
            effects: Vec::new(),
            details: Details::QueryStage {
                row_binding: row.clone(),
                row_type: resolved(checker, row_type, *span)?,
                input_type: resolved(checker, input, *span)?,
                output_type: resolved(checker, output, *span)?,
                parallel_requested: *parallel_requested,
                execution_schedule: rava_core::QuerySchedule::Sequential,
            },
        });
    }

    for (name, rule) in &checker.rules {
        let identity = checker
            .module
            .domain
            .as_ref()
            .map_or_else(|| name.clone(), |domain| format!("{domain}.{name}"));
        facts.push(SemanticFact {
            kind: FactKind::Vocabulary,
            span: rule.declaration.span,
            definition: Some(rule.declaration.span),
            identity,
            display_type: Some(checker.display_type(&rule.subject, rule.declaration.span)?),
            effects: Vec::new(),
            details: Details::Vocabulary {
                selector: rule
                    .selector
                    .as_deref()
                    .map(|name| {
                        checker
                            .presentation(rule.declaration.span, &[], &[name])?
                            .name(name)
                    })
                    .transpose()?,
                counting_policy: rule.policy.clone(),
                threshold: rule.threshold.clone(),
                fingerprint: Some(rule.fingerprint.clone()),
                dependencies: rule.dependencies.clone(),
            },
        });
    }

    facts.extend(checker.semantic_origins.borrow().values().cloned());
    for fact in &mut facts {
        present_name(checker, &mut fact.identity, fact.span)?;
        if let Some(ty) = &mut fact.display_type {
            present_name(checker, ty, fact.span)?;
        }
        match &mut fact.details {
            Details::Exit { target, .. } => present_name(checker, target, fact.span)?,
            Details::Vocabulary { dependencies, .. } => {
                for dependency in dependencies {
                    present_name(checker, dependency, fact.span)?;
                }
            }
            _ => {}
        }
    }
    facts.sort_by(|a, b| {
        (
            a.span.file(),
            a.span.revision(),
            a.span.range().start,
            a.span.range().end,
            a.kind.name(),
            &a.identity,
        )
            .cmp(&(
                b.span.file(),
                b.span.revision(),
                b.span.range().start,
                b.span.range().end,
                b.kind.name(),
                &b.identity,
            ))
    });
    facts.dedup();
    if facts.len() > rava_core::MAX_SEMANTIC_FACTS {
        let span = facts
            .first()
            .expect("semantic fact limit implies a nonempty fact set")
            .span;
        return Err(type_diagnostics::limit(
            "semantic facts",
            rava_core::MAX_SEMANTIC_FACTS,
            facts.len(),
            "R072",
            span,
        ));
    }
    Ok(facts)
}
