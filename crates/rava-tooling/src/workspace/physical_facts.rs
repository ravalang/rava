//! Project checked facts onto every admitted original, preserving caller routes.
use super::*;
use rava_compiler::package::local::{CheckedSourceGraph, PhysicalModuleSource, PhysicalSourceId};
use rava_core::{MAX_SEMANTIC_FACTS, SemanticArgument, SemanticFact};
use serde::{
    Serialize,
    ser::{SerializeMap, SerializeSeq},
};
use std::{mem::size_of, ops::Range};

const MAX_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

fn invalid() -> WorkspaceError {
    WorkspaceError::requirement(
        Reason::WorkspaceLocation,
        "semantic source",
        "locate a checked fact",
        "Every semantic range must belong to the exact checked original and its equivalent representative.",
    )
}
fn admit(used: &mut usize, bytes: usize, maximum: usize) -> Result<(), WorkspaceError> {
    let observed = used.saturating_add(bytes);
    if observed > maximum {
        return Err(WorkspaceError::limit(
            "editor physical facts",
            maximum,
            observed,
        ));
    }
    *used = observed;
    Ok(())
}
fn vector<T>(count: usize) -> Result<Vec<T>, WorkspaceError> {
    let mut result = Vec::new();
    result.try_reserve_exact(count).map_err(|_| {
        WorkspaceError::limit(
            "editor physical fact allocation",
            MAX_BYTES,
            count.saturating_mul(size_of::<T>()),
        )
    })?;
    Ok(result)
}
fn text(value: &str) -> Result<String, WorkspaceError> {
    let mut result = String::new();
    result.try_reserve_exact(value.len()).map_err(|_| {
        WorkspaceError::limit("editor physical fact allocation", MAX_BYTES, value.len())
    })?;
    result.push_str(value);
    Ok(result)
}
fn texts(values: &[String]) -> Result<Vec<String>, WorkspaceError> {
    let mut result = vector(values.len())?;
    for value in values {
        result.push(text(value)?);
    }
    Ok(result)
}
fn original(span: Span) -> PhysicalSourceId {
    PhysicalSourceId {
        file: span.file(),
        revision: span.revision(),
    }
}
fn span_key(span: Span) -> (PhysicalSourceId, usize, usize) {
    (original(span), span.range().start, span.range().end)
}

fn parameter_label(
    analysis: &Analysis,
    fact: &SemanticFact,
    source: Source<'_>,
    parameters: &[Span],
) -> bool {
    if !matches!(&fact.details, Details::Reference { role } if role == "argument_label") {
        return false;
    }
    let Some(definition) = fact.definition else {
        return false;
    };
    if original(definition) != original(fact.span)
        || source.id != original(fact.span)
        || source.snapshot.slice(fact.span).is_err()
        || source.snapshot.slice(definition).is_err()
        || fact.span.range().end > definition.range().start
    {
        return false;
    }
    let Some(module) = analysis.modules.get(source.uri) else {
        return false;
    };
    if source.snapshot.slice(fact.span).ok() != Some(fact.identity.as_str()) {
        return false;
    }
    // Checked bodies retain parameter targets, including nested functions. The
    // exact adjacent parser tokens establish which label declared that target.
    // Uninstantiated generic signatures retain the exact pair in their syntax.
    if module.functions.iter().any(|function| {
        function.parameters.iter().any(|parameter| {
            parameter.span == fact.span
                && parameter.name_span == definition
                && parameter.label == fact.identity
        })
    }) {
        return true;
    }
    if parameters
        .binary_search_by_key(&span_key(definition), |span| span_key(*span))
        .is_err()
    {
        return false;
    }
    let Ok(index) = module
        .tokens
        .binary_search_by_key(&span_key(fact.span), |token| span_key(token.span))
    else {
        return false;
    };
    matches!(&module.tokens[index].kind, rava_syntax::Kind::Word(label) if label == &fact.identity)
        && module.tokens[index + 1..]
            .iter()
            .find(|token| {
                !matches!(
                    token.kind,
                    rava_syntax::Kind::Space | rava_syntax::Kind::Comment
                )
            })
            .is_some_and(|token| token.span == definition)
}

#[derive(Clone, Copy)]
struct Source<'a> {
    id: PhysicalSourceId,
    uri: &'a str,
    snapshot: &'a SourceSnapshot,
}
#[derive(Clone)]
struct Located<'a> {
    uri: &'a str,
    start: Position,
    end: Position,
    bytes: Range<usize>,
}
impl Located<'_> {
    fn owned(&self) -> Result<Location, WorkspaceError> {
        Ok(Location {
            uri: text(self.uri)?,
            start: self.start,
            end: self.end,
            bytes: self.bytes.clone(),
        })
    }
}
impl Serialize for Located<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Point(Position);
        impl Serialize for Point {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut m = serializer.serialize_map(Some(2))?;
                m.serialize_entry("line", &self.0.line)?;
                m.serialize_entry("character", &self.0.character)?;
                m.end()
            }
        }
        struct Positions<'a>(&'a Located<'a>);
        impl Serialize for Positions<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut m = serializer.serialize_map(Some(2))?;
                m.serialize_entry("start", &Point(self.0.start))?;
                m.serialize_entry("end", &Point(self.0.end))?;
                m.end()
            }
        }
        let mut m = serializer.serialize_map(Some(2))?;
        m.serialize_entry("uri", self.uri)?;
        m.serialize_entry("range", &Positions(self))?;
        m.end()
    }
}
fn locate<'a>(source: Source<'a>, span: Span) -> Result<Located<'a>, WorkspaceError> {
    source.snapshot.slice(span).map_err(|_| invalid())?;
    let start = source
        .snapshot
        .position(span.range().start)
        .map_err(|_| invalid())?;
    let end = source
        .snapshot
        .position(span.range().end)
        .map_err(|_| invalid())?;
    Ok(Located {
        uri: source.uri,
        start: Position {
            line: start.line - 1,
            character: start.utf16_column - 1,
        },
        end: Position {
            line: end.line - 1,
            character: end.utf16_column - 1,
        },
        bytes: span.range(),
    })
}
fn source_for<'a>(
    sources: &[Source<'a>],
    id: PhysicalSourceId,
) -> Result<Source<'a>, WorkspaceError> {
    sources
        .binary_search_by_key(&id, |row| row.id)
        .map(|index| sources[index])
        .map_err(|_| invalid())
}

struct ArgumentView<'a> {
    value: &'a SemanticArgument,
    location: Located<'a>,
}
impl Serialize for ArgumentView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut m = serializer.serialize_map(Some(5))?;
        m.serialize_entry("label", &self.value.label)?;
        m.serialize_entry("parameter", &self.value.parameter)?;
        m.serialize_entry("type", &self.value.ty)?;
        m.serialize_entry("location", &self.location)?;
        m.serialize_entry(
            "bytes",
            &[self.location.bytes.start, self.location.bytes.end],
        )?;
        m.end()
    }
}
struct Arguments<'a> {
    values: &'a [SemanticArgument],
    source: Source<'a>,
    representative: PhysicalSourceId,
}
impl Serialize for Arguments<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows = serializer.serialize_seq(Some(self.values.len()))?;
        for value in self.values {
            if original(value.span) != self.representative {
                return Err(serde::ser::Error::custom(
                    "argument source differs from its checked call",
                ));
            }
            let span = self
                .source
                .snapshot
                .span(value.span.range())
                .map_err(serde::ser::Error::custom)?;
            let location = locate(self.source, span)
                .map_err(|_| serde::ser::Error::custom("invalid argument position"))?;
            rows.serialize_element(&ArgumentView { value, location })?;
        }
        rows.end()
    }
}
struct TypeArguments<'a>(&'a [(String, String)]);
impl Serialize for TypeArguments<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        struct Row<'a>(&'a str, &'a str);
        impl Serialize for Row<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut m = serializer.serialize_map(Some(2))?;
                m.serialize_entry("name", self.0)?;
                m.serialize_entry("type", self.1)?;
                m.end()
            }
        }
        let mut rows = serializer.serialize_seq(Some(self.0.len()))?;
        for (name, ty) in self.0 {
            rows.serialize_element(&Row(name, ty))?;
        }
        rows.end()
    }
}
struct DetailView<'a> {
    details: &'a Details,
    source: Source<'a>,
    representative: PhysicalSourceId,
}
impl Serialize for DetailView<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut m = serializer.serialize_map(None)?;
        match self.details {
            Details::Declaration { role } | Details::Reference { role } => {
                m.serialize_entry("role", role)?
            }
            Details::Call {
                arguments,
                type_arguments,
            } => {
                m.serialize_entry("type_arguments", &TypeArguments(type_arguments))?;
                m.serialize_entry(
                    "arguments",
                    &Arguments {
                        values: arguments,
                        source: self.source,
                        representative: self.representative,
                    },
                )?;
            }
            Details::Projection { owner_type, field } => {
                m.serialize_entry("owner_type", owner_type)?;
                m.serialize_entry("field", field)?;
            }
            Details::QueryStage {
                row_binding,
                row_type,
                input_type,
                output_type,
                parallel_requested,
                execution_schedule,
            } => {
                m.serialize_entry("row_binding", row_binding)?;
                m.serialize_entry("row_type", row_type)?;
                m.serialize_entry("input_type", input_type)?;
                m.serialize_entry("output_type", output_type)?;
                m.serialize_entry("parallel_requested", parallel_requested)?;
                m.serialize_entry("execution_schedule", execution_schedule.name())?;
                m.serialize_entry(
                    "schedule_reason",
                    execution_schedule.reason(*parallel_requested),
                )?;
            }
            Details::Vocabulary {
                selector,
                counting_policy,
                threshold,
                fingerprint,
                dependencies,
            } => {
                m.serialize_entry("selector", selector)?;
                m.serialize_entry("counting_policy", counting_policy)?;
                m.serialize_entry("threshold", threshold)?;
                m.serialize_entry("fingerprint", fingerprint)?;
                m.serialize_entry("dependencies", dependencies)?;
            }
            Details::Exit {
                target_kind,
                target,
            } => {
                m.serialize_entry("target_kind", target_kind)?;
                m.serialize_entry("target", target)?;
            }
        }
        m.end()
    }
}

struct Plan<'a> {
    fact: &'a SemanticFact,
    source: Source<'a>,
    location: Located<'a>,
    definition: Option<Located<'a>>,
}
impl Plan<'_> {
    fn details(&self) -> DetailView<'_> {
        DetailView {
            details: &self.fact.details,
            source: self.source,
            representative: original(self.fact.span),
        }
    }
    fn storage(&self) -> usize {
        size_of::<Arc<Fact>>()
            + size_of::<Fact>()
            + 2 * size_of::<usize>()
            + self.fact.kind.name().len()
            + self.fact.identity.len()
            + self.fact.display_type.as_ref().map_or(0, String::len)
            + self
                .fact
                .effects
                .iter()
                .map(|s| size_of::<String>() + s.len())
                .sum::<usize>()
            + self.location.uri.len()
            + self.definition.as_ref().map_or(0, |at| at.uri.len())
    }
    fn build(&self) -> Result<Arc<Fact>, WorkspaceError> {
        let details = serde_json::to_value(self.details()).map_err(|_| invalid())?;
        Ok(Arc::new(Fact {
            kind: text(self.fact.kind.name())?,
            identity: text(&self.fact.identity)?,
            ty: self.fact.display_type.as_deref().map(text).transpose()?,
            effects: texts(&self.fact.effects)?,
            location: self.location.owned()?,
            definition: self.definition.as_ref().map(Located::owned).transpose()?,
            details,
        }))
    }
}

fn raw_storage(fact: &SemanticFact) -> usize {
    let mut bytes = size_of::<SemanticFact>()
        + fact.identity.capacity()
        + fact.display_type.as_ref().map_or(0, String::capacity)
        + fact.effects.capacity() * size_of::<String>();
    for value in &fact.effects {
        bytes = bytes.saturating_add(value.capacity());
    }
    let mut string = |s: &String| {
        bytes = bytes.saturating_add(s.capacity());
    };
    match &fact.details {
        Details::Declaration { role } | Details::Reference { role } => string(role),
        Details::Call {
            arguments,
            type_arguments,
        } => {
            for value in arguments {
                string(&value.label);
                string(&value.parameter);
                string(&value.ty);
            }
            for (name, ty) in type_arguments {
                string(name);
                string(ty);
            }
            bytes = bytes
                .saturating_add(arguments.capacity() * size_of::<SemanticArgument>())
                .saturating_add(type_arguments.capacity() * size_of::<(String, String)>());
        }
        Details::Projection { owner_type, field } => {
            string(owner_type);
            string(field);
        }
        Details::QueryStage {
            row_binding,
            row_type,
            input_type,
            output_type,
            ..
        } => {
            string(row_binding);
            string(row_type);
            string(input_type);
            string(output_type);
        }
        Details::Vocabulary {
            selector,
            counting_policy,
            threshold,
            fingerprint,
            dependencies,
        } => {
            for value in [selector, counting_policy, threshold, fingerprint]
                .into_iter()
                .flatten()
            {
                string(value);
            }
            for value in dependencies {
                string(value);
            }
            bytes = bytes.saturating_add(dependencies.capacity() * size_of::<String>());
        }
        Details::Exit {
            target_kind,
            target,
        } => {
            string(target_kind);
            string(target);
        }
    }
    bytes
}

pub(super) fn program_storage(program: &VerifiedProgram) -> usize {
    program
        .semantic_facts()
        .iter()
        .fold(0usize, |bytes, fact| {
            bytes.saturating_add(raw_storage(fact))
        })
        .saturating_add(
            program
                .semantic_facts_capacity()
                .saturating_sub(program.semantic_facts().len())
                .saturating_mul(size_of::<SemanticFact>()),
        )
        .saturating_add(program.concepts().map_or(0, |concepts| {
            concepts
                .ownership()
                .metadata_bytes()
                .saturating_add(2 * size_of::<usize>())
        }))
}

pub(super) fn project(
    analysis: &Analysis,
    program: &VerifiedProgram,
    graph: &CheckedSourceGraph,
) -> Result<(Vec<Arc<Fact>>, usize), WorkspaceError> {
    project_with_limit(
        analysis,
        program.semantic_facts(),
        graph,
        program_storage(program),
        MAX_BYTES,
    )
}
fn project_with_limit(
    analysis: &Analysis,
    facts: &[SemanticFact],
    graph: &CheckedSourceGraph,
    program_bytes: usize,
    maximum: usize,
) -> Result<(Vec<Arc<Fact>>, usize), WorkspaceError> {
    let maximum = maximum.min(MAX_BYTES);
    let mut used = analysis.ownership_bytes;
    admit(&mut used, 0, maximum)?;
    admit(&mut used, program_bytes, maximum)?;
    let arguments = facts.iter().try_fold(0usize, |count, fact| {
        let added = match &fact.details {
            Details::Call { arguments, .. } => arguments.len(),
            _ => 0,
        };
        let next = count.saturating_add(added);
        if next > MAX_SEMANTIC_FACTS {
            Err(WorkspaceError::limit(
                "editor argument origins",
                MAX_SEMANTIC_FACTS,
                next,
            ))
        } else {
            Ok(next)
        }
    })?;
    let parameter_count = facts
        .iter()
        .filter(
            |fact| matches!(&fact.details, Details::Declaration { role } if role == "parameter"),
        )
        .count();
    let scratch = analysis
        .sources
        .len()
        .saturating_mul(size_of::<Source<'_>>())
        .saturating_add(
            graph
                .sources()
                .len()
                .saturating_mul(size_of::<&PhysicalModuleSource>()),
        )
        .saturating_add(arguments.saturating_mul(size_of::<(Span, Span)>()))
        .saturating_add(size_of::<Vec<Span>>())
        .saturating_add(parameter_count.saturating_mul(size_of::<Span>()));
    admit(&mut used, scratch, maximum)?;
    let mut sources = vector(analysis.sources.len())?;
    for (uri, source) in &analysis.sources {
        sources.push(Source {
            id: PhysicalSourceId::of(source),
            uri,
            snapshot: source,
        });
    }
    sources.sort_unstable_by_key(|row| row.id);
    let mut copies: Vec<&PhysicalModuleSource> = vector(graph.sources().len())?;
    copies.extend(graph.sources());
    copies.sort_unstable_by_key(|row| (row.representative(), PhysicalSourceId::of(row.snapshot())));
    let mut origins = vector(arguments)?;
    for fact in facts {
        if let Details::Call { arguments, .. } = &fact.details {
            for argument in arguments {
                if original(argument.span) != original(fact.span) {
                    return Err(invalid());
                }
                origins.push((argument.span, fact.span));
            }
        }
    }
    origins.sort_unstable_by_key(|(argument, call)| (span_key(*argument), span_key(*call)));
    let mut parameters = vector(parameter_count)?;
    parameters.extend(facts.iter().filter_map(|fact| {
        matches!(&fact.details, Details::Declaration { role } if role == "parameter")
            .then_some(fact.span)
    }));
    parameters.sort_unstable_by_key(|span| span_key(*span));
    let mut count = 0usize;
    for fact in facts {
        let first = copies.partition_point(|source| source.representative() < original(fact.span));
        let last = copies.partition_point(|source| source.representative() <= original(fact.span));
        if first == last {
            return Err(invalid());
        }
        count = count.saturating_add(last - first);
        if count > MAX_SEMANTIC_FACTS {
            return Err(WorkspaceError::limit(
                "editor physical facts",
                MAX_SEMANTIC_FACTS,
                count,
            ));
        }
    }
    admit(
        &mut used,
        count.saturating_mul(size_of::<Plan<'_>>()),
        maximum,
    )?;
    let mut plans = vector(count)?;
    for fact in facts {
        let representative = graph.source(original(fact.span)).ok_or_else(invalid)?;
        representative
            .snapshot()
            .slice(fact.span)
            .map_err(|_| invalid())?;
        let label = matches!(&fact.details, Details::Reference { role } if matches!(role.as_str(), "argument_label" | "callable_label"));
        let route = if label {
            let first =
                origins.partition_point(|(argument, _)| span_key(*argument) < span_key(fact.span));
            let last =
                origins.partition_point(|(argument, _)| span_key(*argument) <= span_key(fact.span));
            if first == last {
                let source = source_for(&sources, original(fact.span))?;
                if !parameter_label(analysis, fact, source, &parameters) {
                    return Err(invalid());
                }
                fact.span
            } else {
                let call = origins[first].1;
                if origins[first..last].iter().any(|(_, other)| *other != call) {
                    return Err(invalid());
                }
                call
            }
        } else {
            fact.span
        };
        let first = copies.partition_point(|source| source.representative() < original(fact.span));
        let last = copies.partition_point(|source| source.representative() <= original(fact.span));
        for copy in &copies[first..last] {
            let source = source_for(&sources, PhysicalSourceId::of(copy.snapshot()))?;
            let at = source
                .snapshot
                .span(fact.span.range())
                .map_err(|_| invalid())?;
            let occurrence = source.snapshot.span(route.range()).map_err(|_| invalid())?;
            let definition = fact
                .definition
                .map(|definition| {
                    let mapped = graph
                        .project_definition(occurrence, definition)
                        .ok_or_else(invalid)?;
                    locate(source_for(&sources, original(mapped))?, mapped)
                })
                .transpose()?;
            plans.push(Plan {
                fact,
                source,
                location: locate(source, at)?,
                definition,
            });
        }
    }
    let (result, retained) = build_plans(&plans, used, maximum)?;
    Ok((result, analysis.ownership_bytes.saturating_add(retained)))
}

#[cfg(test)]
#[path = "physical_facts/labels_tests.rs"]
mod labels_tests;

fn build_plans(
    plans: &[Plan<'_>],
    mut used: usize,
    maximum: usize,
) -> Result<(Vec<Arc<Fact>>, usize), WorkspaceError> {
    admit(&mut used, 0, maximum)?;
    let retained_before = used;
    for plan in plans {
        admit(&mut used, plan.storage(), maximum)?;
        let detail_bytes =
            rava_compiler::metadata::projected_json_storage(&plan.details(), maximum - used)
                .map_err(|observed| {
                    WorkspaceError::limit(
                        "editor physical facts",
                        maximum,
                        used.saturating_add(observed),
                    )
                })?;
        admit(&mut used, detail_bytes, maximum)?;
    }
    let admitted = used - retained_before;
    let mut result = vector(plans.len())?;
    for plan in plans {
        result.push(plan.build()?);
    }
    result.sort_unstable_by(|a, b| {
        (
            &a.location.uri,
            a.location.bytes.start,
            a.location.bytes.end,
            &a.kind,
            &a.identity,
        )
            .cmp(&(
                &b.location.uri,
                b.location.bytes.start,
                b.location.bytes.end,
                &b.kind,
                &b.identity,
            ))
    });
    result.dedup_by(|a, b| a == b);
    let mut retained = result.capacity().saturating_mul(size_of::<Arc<Fact>>());
    for fact in &result {
        let payload = size_of::<Fact>()
            + 2 * size_of::<usize>()
            + fact.kind.capacity()
            + fact.identity.capacity()
            + fact.ty.as_ref().map_or(0, String::capacity)
            + fact.effects.capacity() * size_of::<String>()
            + fact.effects.iter().map(String::capacity).sum::<usize>()
            + fact.location.uri.capacity()
            + fact.definition.as_ref().map_or(0, |at| at.uri.capacity());
        admit(&mut retained, payload, admitted)?;
        let details =
            rava_compiler::metadata::projected_json_storage(&fact.details, admitted - retained)
                .map_err(|observed| {
                    WorkspaceError::limit(
                        "editor physical facts",
                        admitted,
                        retained.saturating_add(observed),
                    )
                })?;
        admit(&mut retained, details, admitted)?;
    }
    Ok((result, retained))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_core::{QuerySchedule, SemanticFactKind};

    fn view<'a>(source: &'a SourceSnapshot, uri: &'a str) -> Source<'a> {
        Source {
            id: PhysicalSourceId::of(source),
            uri,
            snapshot: source,
        }
    }

    #[test]
    fn physical_call_details_keep_original_unicode_crlf_locations() {
        let mut store = SourceStore::default();
        let input = "# Café 😀\r\ndef answer(value of Int) ret Int =\r\n  return value\r\ndef main() ret Int =\r\n  return call answer(value: 42)\r\n";
        let first = store
            .add(
                "/tmp/representative.rava",
                input.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let copy = store
            .add(
                "/tmp/original.rava",
                input.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let program = rava_compiler::compile(&first).unwrap();
        let call = program
            .semantic_facts()
            .iter()
            .find(|fact| matches!(fact.details, Details::Call { .. }))
            .unwrap();
        let first_uri = uri_from_path(Path::new(first.name())).unwrap();
        let copy_uri = uri_from_path(Path::new(copy.name())).unwrap();
        let source = view(&copy, &copy_uri);
        let definition = call.definition.unwrap();
        let plan = Plan {
            fact: call,
            source,
            location: locate(source, copy.span(call.span.range()).unwrap()).unwrap(),
            definition: Some(locate(source, copy.span(definition.range()).unwrap()).unwrap()),
        };
        let (facts, _) = build_plans(&[plan], raw_storage(call), MAX_BYTES).unwrap();
        let projected = &facts[0];
        assert_eq!(projected.location.uri, copy_uri);
        assert_eq!(projected.definition.as_ref().unwrap().uri, copy_uri);
        let mut legacy = Analysis::default();
        legacy.add_source(first.clone());
        legacy.index(&program).unwrap();
        let original = legacy
            .facts
            .iter()
            .find(|fact| fact.kind == "call")
            .unwrap();
        let mut expected = original.details.clone();
        for argument in expected["arguments"].as_array_mut().unwrap() {
            assert_eq!(argument["location"]["uri"], first_uri);
            argument["location"]["uri"] = json!(copy_uri);
        }
        assert_eq!(projected.details, expected);
        assert_eq!(projected.location.bytes, original.location.bytes);
        assert_eq!(projected.location.start, original.location.start);
        let changed = store
            .revise(copy.file(), input.as_bytes(), SourceLimit::default())
            .unwrap();
        assert!(
            locate(
                view(&changed, &copy_uri),
                copy.span(call.span.range()).unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn physical_projection_admits_combined_storage_at_exact_boundary() {
        let mut store = SourceStore::default();
        let source = store
            .add("/tmp/budget.rava", b"name", SourceLimit::default())
            .unwrap();
        let span = source.span(0..4).unwrap();
        let fact = SemanticFact {
            kind: SemanticFactKind::Reference,
            span,
            definition: Some(span),
            identity: "name".into(),
            display_type: Some("String".into()),
            effects: vec!["Console".into()],
            details: Details::Reference {
                role: "local".into(),
            },
        };
        let source = view(&source, "file:///tmp/budget.rava");
        let at = locate(source, span).unwrap();
        let plans = [Plan {
            fact: &fact,
            source,
            location: at.clone(),
            definition: Some(at),
        }];
        let already_retained = 5000 + raw_storage(&fact) + size_of::<Plan<'_>>();
        let (_, charge) = build_plans(&plans, already_retained, MAX_BYTES).unwrap();
        let maximum = already_retained + charge;
        assert!(build_plans(&plans, already_retained, maximum).is_ok());
        let error = build_plans(&plans, already_retained, maximum - 1).unwrap_err();
        assert_eq!(error.diagnostics[0].code, "E_LIMIT");
        assert!(build_plans(&plans, already_retained, already_retained).is_err());
    }

    #[test]
    fn duplicate_facts_release_payloads_and_keep_output_vector_storage() {
        let mut store = SourceStore::default();
        let snapshot = store
            .add("/tmp/repeated.rava", b"value", SourceLimit::default())
            .unwrap();
        let span = snapshot.span(0..5).unwrap();
        let source = view(&snapshot, "file:///tmp/repeated.rava");
        let fact = SemanticFact {
            kind: SemanticFactKind::Reference,
            span,
            definition: None,
            identity: "value".into(),
            display_type: Some("Int".into()),
            effects: vec![],
            details: Details::Reference {
                role: "local".into(),
            },
        };
        let one = || Plan {
            fact: &fact,
            source,
            location: locate(source, span).unwrap(),
            definition: None,
        };
        let (single, single_charge) = build_plans(&[one()], 0, MAX_BYTES).unwrap();
        let (repeated, repeated_charge) =
            build_plans(&[one(), one(), one()], 0, MAX_BYTES).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(repeated.len(), 1);
        assert_eq!(single[0], repeated[0]);
        assert_eq!(
            repeated_charge - single_charge,
            (repeated.capacity() - single.capacity()) * size_of::<Arc<Fact>>()
        );
    }

    #[test]
    fn program_storage_accounts_for_unused_semantic_fact_slots() {
        let mut store = SourceStore::default();
        let source = store
            .add(
                "/tmp/capacity.rava",
                b"def main() ret Int =\n  return 42\n",
                SourceLimit::default(),
            )
            .unwrap();
        let program = rava_compiler::compile(&source).unwrap();
        let compact = program.semantic_facts().to_vec();
        let program = program.with_semantic_facts(compact).unwrap();
        let mut facts = Vec::with_capacity(program.semantic_facts_capacity() + 100);
        facts.extend_from_slice(program.semantic_facts());
        let before = program_storage(&program);
        let old_capacity = program.semantic_facts_capacity();
        let program = program.with_semantic_facts(facts).unwrap();
        assert!(program.semantic_facts_capacity() > old_capacity);
        assert_eq!(
            program_storage(&program) - before,
            (program.semantic_facts_capacity() - old_capacity) * size_of::<SemanticFact>()
        );
    }

    #[test]
    fn every_detail_family_matches_existing_editor_shape() {
        let mut store = SourceStore::default();
        let source = store
            .add("/tmp/details.rava", b"name", SourceLimit::default())
            .unwrap();
        let span = source.span(0..4).unwrap();
        let source = view(&source, "file:///tmp/details.rava");
        let cases = vec![
            (
                Details::Declaration {
                    role: "record".into(),
                },
                json!({"role":"record"}),
            ),
            (
                Details::Projection {
                    owner_type: "Sale".into(),
                    field: "amount".into(),
                },
                json!({"owner_type":"Sale","field":"amount"}),
            ),
            (
                Details::QueryStage {
                    row_binding: "it".into(),
                    row_type: "Sale".into(),
                    input_type: "List of Sale".into(),
                    output_type: "List of Int".into(),
                    parallel_requested: true,
                    execution_schedule: QuerySchedule::Sequential,
                },
                json!({"row_binding":"it","row_type":"Sale","input_type":"List of Sale","output_type":"List of Int","parallel_requested":true,"execution_schedule":"sequential","schedule_reason":QuerySchedule::Sequential.reason(true)}),
            ),
            (
                Details::Vocabulary {
                    selector: Some("all".into()),
                    counting_policy: None,
                    threshold: Some("3".into()),
                    fingerprint: Some("abc".into()),
                    dependencies: vec!["Sale.active".into()],
                },
                json!({"selector":"all","counting_policy":null,"threshold":"3","fingerprint":"abc","dependencies":["Sale.active"]}),
            ),
            (
                Details::Exit {
                    target_kind: "function".into(),
                    target: "answer".into(),
                },
                json!({"target_kind":"function","target":"answer"}),
            ),
        ];
        for (details, expected) in cases {
            let view = DetailView {
                details: &details,
                source,
                representative: original(span),
            };
            assert_eq!(serde_json::to_value(view).unwrap(), expected);
        }
        let call = Details::Call {
            arguments: vec![SemanticArgument {
                label: "value".into(),
                parameter: "value".into(),
                ty: "Int".into(),
                span,
            }],
            type_arguments: vec![("T".into(), "Int".into())],
        };
        let view = DetailView {
            details: &call,
            source,
            representative: original(span),
        };
        let json = serde_json::to_value(view).unwrap();
        assert_eq!(json["type_arguments"], json!([{"name":"T","type":"Int"}]));
        assert_eq!(json["arguments"][0]["bytes"], json!([0, 4]));
    }
}
