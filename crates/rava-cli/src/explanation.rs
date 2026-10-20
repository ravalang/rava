//! Stable presentation of compiler-owned semantic facts for `rava explain`.
use rava_core::{SemanticFact, SemanticFactDetails, SemanticFactKind, VerifiedProgram};
use rava_source::{SourceSnapshot, Span};
use serde_json::{Value, json};

fn source<'a>(
    program: &'a VerifiedProgram,
    fallback: &'a SourceSnapshot,
    span: Span,
) -> &'a SourceSnapshot {
    program.source(span).unwrap_or(fallback)
}

fn location(program: &VerifiedProgram, fallback: &SourceSnapshot, span: Span) -> Value {
    let source = source(program, fallback, span);
    json!({
        "source": source.name(),
        "revision": span.revision().number(),
        "source_start": span.range().start,
        "source_end": span.range().end,
    })
}

fn details(program: &VerifiedProgram, fallback: &SourceSnapshot, value: &SemanticFact) -> Value {
    match &value.details {
        SemanticFactDetails::Declaration { role } => json!({"role":role}),
        SemanticFactDetails::Reference { role } => json!({"role":role}),
        SemanticFactDetails::Call {
            arguments,
            type_arguments,
        } => json!({
            "type_arguments": type_arguments.iter().map(|(name,ty)|json!({"name":name,"type":ty})).collect::<Vec<_>>(),
            "arguments": arguments.iter().map(|argument| {
                let mut value = location(program, fallback, argument.span);
                value["label"] = json!(argument.label);
                value["parameter"] = json!(argument.parameter);
                value["type"] = json!(argument.ty);
                value
            }).collect::<Vec<_>>(),
        }),
        SemanticFactDetails::Projection { owner_type, field } => {
            json!({"owner_type":owner_type,"field":field})
        }
        SemanticFactDetails::QueryStage {
            row_binding,
            row_type,
            input_type,
            output_type,
            parallel_requested,
            execution_schedule,
        } => json!({
            "row_binding":row_binding,
            "row_type":row_type,
            "input_type":input_type,
            "output_type":output_type,
            "parallel_requested":parallel_requested,
            "execution_schedule":execution_schedule.name(),
            "schedule_reason":execution_schedule.reason(*parallel_requested),
        }),
        SemanticFactDetails::Vocabulary {
            selector,
            counting_policy,
            threshold,
            fingerprint,
            dependencies,
        } => json!({
            "selector":selector,
            "counting_policy":counting_policy,
            "threshold":threshold,
            "fingerprint":fingerprint,
            "dependencies":dependencies,
        }),
        SemanticFactDetails::Exit {
            target_kind,
            target,
        } => json!({"target_kind":target_kind,"target":target}),
    }
}

pub(super) fn fact_json(
    program: &VerifiedProgram,
    fallback: &SourceSnapshot,
    fact: &SemanticFact,
) -> Value {
    let mut value = location(program, fallback, fact.span);
    value["kind"] = json!(fact.kind.name());
    value["identity"] = json!(fact.identity);
    value["type"] = json!(fact.display_type);
    value["effects"] = json!(fact.effects);
    value["definition"] = fact
        .definition
        .map(|span| location(program, fallback, span))
        .unwrap_or(Value::Null);
    value["details"] = details(program, fallback, fact);
    value
}

#[derive(Debug)]
pub(super) struct SemanticJson {
    pub sources: Vec<Value>,
    pub facts: Vec<Value>,
    pub calls: Vec<Value>,
    pub queries: Vec<Value>,
    pub exits: Vec<Value>,
}

pub(super) fn semantic_json(program: &VerifiedProgram, fallback: &SourceSnapshot) -> SemanticJson {
    let sources = if program.sources().is_empty() {
        vec![json!({
            "source":fallback.name(),
            "revision":fallback.revision().number(),
            "bytes":fallback.text().len(),
        })]
    } else {
        program
            .sources()
            .iter()
            .map(|source| {
                json!({
                    "source":source.name(),
                    "revision":source.revision().number(),
                    "bytes":source.text().len(),
                })
            })
            .collect()
    };
    let facts = program
        .semantic_facts()
        .iter()
        .map(|fact| fact_json(program, fallback, fact))
        .collect::<Vec<_>>();
    let select = |kind| {
        program
            .semantic_facts()
            .iter()
            .filter(|fact| fact.kind == kind)
            .map(|fact| fact_json(program, fallback, fact))
            .collect::<Vec<_>>()
    };
    SemanticJson {
        sources,
        facts,
        calls: select(SemanticFactKind::Call),
        queries: select(SemanticFactKind::QueryStage),
        exits: select(SemanticFactKind::Exit),
    }
}

fn type_suffix(value: &SemanticFact) -> String {
    value
        .display_type
        .as_ref()
        .map_or_else(String::new, |ty| format!(" : {ty}"))
}

fn effects_suffix(value: &SemanticFact) -> String {
    if value.effects.is_empty() {
        String::new()
    } else {
        format!(" requires [{}]", value.effects.join(", "))
    }
}

fn human_location(
    program: &VerifiedProgram,
    fallback: &SourceSnapshot,
    span: Span,
    include_source: bool,
) -> String {
    let source = source(program, fallback, span);
    let prefix = if include_source {
        format!("{}:", source.name())
    } else {
        String::new()
    };
    match source.position(span.range().start) {
        Ok(position) => format!("{prefix}{}:{}", position.line, position.scalar_column),
        Err(_) => format!("{prefix}{}", span.range().start),
    }
}

fn summary(value: &SemanticFact) -> String {
    match &value.details {
        SemanticFactDetails::Declaration { role } => {
            format!(
                "{role} {}{}{}",
                value.identity,
                type_suffix(value),
                effects_suffix(value)
            )
        }
        SemanticFactDetails::Reference { role } => {
            format!("{role} {}{}", value.identity, type_suffix(value))
        }
        SemanticFactDetails::Call { arguments, .. } => {
            let arguments = arguments
                .iter()
                .map(|argument| {
                    if argument.label == argument.parameter {
                        format!("{}: {}", argument.label, argument.ty)
                    } else {
                        format!(
                            "{} -> {}: {}",
                            argument.label, argument.parameter, argument.ty
                        )
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "call {}({arguments}) -> {}{}",
                value.identity,
                value.display_type.as_deref().unwrap_or("?"),
                effects_suffix(value)
            )
        }
        SemanticFactDetails::Projection { owner_type, field } => {
            format!("field {owner_type}.{field}{}", type_suffix(value))
        }
        SemanticFactDetails::QueryStage {
            row_binding,
            input_type,
            output_type,
            parallel_requested,
            execution_schedule,
            ..
        } => format!(
            "query {} as {row_binding}: {input_type} -> {output_type}; {}{}",
            value.identity,
            execution_schedule.name(),
            if *parallel_requested {
                "; parallel requested, using reference order to preserve termination"
            } else {
                ""
            }
        ),
        SemanticFactDetails::Vocabulary {
            selector,
            counting_policy,
            threshold,
            ..
        } => {
            // `rule valid team : Team, counting distinct values from `administrator ids`, threshold 2`
            let mut detail = format!("rule {}{}", value.identity, type_suffix(value));
            if let Some(policy) = counting_policy {
                detail.push_str(&format!(", counting {policy}"));
            }
            if let Some(selector) = selector {
                detail.push_str(&format!(" from `{selector}`"));
            }
            if let Some(threshold) = threshold {
                detail.push_str(&format!(", threshold {threshold}"));
            }
            detail
        }
        SemanticFactDetails::Exit {
            target_kind,
            target,
        } => format!("{} -> {target_kind} {target}", value.identity),
    }
}

fn visible_in_human(
    program: &VerifiedProgram,
    fallback: &SourceSnapshot,
    fact: &SemanticFact,
) -> bool {
    let origin = source(program, fallback, fact.span);
    let source_text = origin.slice(fact.span).unwrap_or("").trim_start();
    match &fact.details {
        SemanticFactDetails::Call { .. } => source_text.starts_with("call "),
        SemanticFactDetails::Declaration { role } if role == "lambda" => {
            source_text.starts_with("function")
        }
        SemanticFactDetails::Exit { target, .. } if target == "collection callback" => false,
        // A requirement sentence counts its members through stages the compiler wrote; the
        // machine-readable explanation keeps them.
        SemanticFactDetails::QueryStage { row_binding, .. } if row_binding == "_member" => false,
        _ => true,
    }
}

pub(super) fn human(program: &VerifiedProgram, fallback: &SourceSnapshot) -> String {
    let mut out = String::from("Rava semantic explanation\n");
    let mut current_source: Option<&str> = None;
    let mut count = 0usize;

    for fact in program.semantic_facts().iter().filter(|fact| {
        fact.kind != SemanticFactKind::Reference && visible_in_human(program, fallback, fact)
    }) {
        let origin = source(program, fallback, fact.span);
        if current_source != Some(origin.name()) {
            if count != 0 {
                out.push('\n');
            }
            out.push_str(origin.name());
            out.push('\n');
            current_source = Some(origin.name());
        }

        let position = human_location(program, fallback, fact.span, false);
        out.push_str(&format!("  {position:<8} {}", summary(fact)));

        if let Some(definition) = fact.definition
            && definition != fact.span
        {
            let definition_source = source(program, fallback, definition);
            let include_source = definition_source.name() != origin.name();
            out.push_str(&format!(
                "  — defined at {}",
                human_location(program, fallback, definition, include_source)
            ));
        }
        out.push('\n');
        count += 1;
    }

    if count == 0 {
        out.push_str("  (no semantic facts)\n");
    }
    out
}

/// Preserve the ordinary explain envelope when adding optional tooling data.
pub(super) fn json_response(program: &VerifiedProgram, source: &SourceSnapshot) -> Value {
    let functions:Vec<_>=program.functions().iter().map(|f|json!({"name":f.name,"result_type":program.type_name(f.result_type),"effects":f.effects,"parameters":f.parameters.iter().map(|p|json!({"label":p.label,"register":p.register.0,"type":program.type_name(p.ty)})).collect::<Vec<_>>(),"blocks":f.blocks.iter().enumerate().map(|(id,b)|json!({"id":id,"parameters":b.parameters.iter().map(|r|r.0).collect::<Vec<_>>(),"instructions":b.instructions.iter().map(|i|json!({"register":i.destination.0,"type":program.type_name(f.registers[i.destination.0].ty),"operation":format!("{:?}",i.operation),"source":program.source(i.span).map_or(source.name(),|s|s.name()),"revision":i.span.revision().number(),"source_start":i.span.range().start,"source_end":i.span.range().end})).collect::<Vec<_>>(),"terminator":format!("{:?}",b.terminator)})).collect::<Vec<_>>() })).collect();
    let semantic = semantic_json(program, source);
    json!({
        "profile":"M06-04-tasks",
        "schema_version":1,
        "verified":true,
        "sources":semantic.sources,
        "facts":semantic.facts,
        "calls":semantic.calls,
        "queries":semantic.queries,
        "exits":semantic.exits,
        "narrative":program.explanations().iter().map(|e|json!({"operation":e.operation,"name":e.name,"input_type":e.input_type,"output_type":e.output_type,"source":program.source(e.span).map_or(source.name(),|s|s.name()),"revision":e.span.revision().number(),"source_start":e.span.range().start,"source_end":e.span.range().end,"selector":e.selector,"counting_policy":e.counting_policy,"threshold":e.threshold,"fingerprint":e.fingerprint,"dependencies":e.dependencies})).collect::<Vec<_>>(),
        "types":program.metadata().iter().map(|metadata|json!({"type":program.type_name(metadata.ty),"role":format!("{:?}",metadata.role)})).collect::<Vec<_>>(),
        "variants":program.variants().iter().enumerate().map(|(id,v)|json!({"id":id,"name":program.type_name(rava_core::Type::Variant(rava_core::VariantId(id))),"layout_name":v.name,"cases":v.cases.iter().enumerate().map(|(tag,c)|json!({"tag":tag,"name":c.name,"payload":c.payload.map(|t|program.type_name(t))})).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        "records":program.records().iter().enumerate().map(|(id,r)|json!({"id":id,"name":program.type_name(rava_core::Type::Record(rava_core::RecordId(id))),"layout_name":r.name,"fields":r.fields.iter().enumerate().map(|(id,f)|json!({"index":id,"name":f.name,"type":program.type_name(f.ty)})).collect::<Vec<_>>() })).collect::<Vec<_>>(),
        "functions":functions
    })
}
