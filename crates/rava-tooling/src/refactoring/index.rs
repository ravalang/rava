//! Declaration identity and exact written-name occurrences from checked facts.
use super::*;
use rava_source::identity::SymbolKey;
use rava_syntax::{Kind, Token};
use std::cell::Cell;

const MAX_NAME_WORK: usize = rava_core::MAX_SEMANTIC_FACTS * 16;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct Definition {
    pub namespace: &'static str,
    pub uri: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Debug)]
pub(super) struct Occurrence {
    pub at: Location,
    pub definition: Definition,
    pub canonical: Option<SymbolKey>,
    pub name: String,
    pub declaration: bool,
    pub function: bool,
}
impl Occurrence {
    /// References share checked semantic identity; rename separately retains
    /// `definition` to select the actual physical declaration and its routes.
    pub fn same_identity(&self, other: &Self, analysis: &Analysis) -> bool {
        if self.definition.namespace != other.definition.namespace {
            return false;
        }
        match (&self.canonical, &other.canonical) {
            (Some(left), Some(right)) => left == right,
            (None, None) => {
                let left = analysis.representative_range(
                    &self.definition.uri,
                    self.definition.start..self.definition.end,
                );
                let right = analysis.representative_range(
                    &other.definition.uri,
                    other.definition.start..other.definition.end,
                );
                left.is_some() && left == right
            }
            _ => false,
        }
    }
}
pub(super) struct Index {
    pub occurrences: Vec<Occurrence>,
    pub incomplete: BTreeSet<Definition>,
}
fn namespace(fact: &crate::workspace::Fact) -> Option<&'static str> {
    Some(match (fact.kind.as_str(), fact.role()) {
        ("declaration" | "reference", "record" | "variant" | "alias" | "type") => "type",
        ("declaration" | "reference", "type_parameter") => "type_parameter",
        ("declaration" | "reference", "constructor") => "constructor",
        ("declaration" | "reference", "field") | ("projection", _) => "field",
        (
            "declaration" | "reference",
            "lambda" | "capture" | "query_subject" | "subject" | "record_constructor",
        ) => return None,
        ("declaration" | "reference", "argument_label" | "callable_label") => "label",
        ("vocabulary", _) | ("declaration" | "reference", "rule" | "noun" | "members") => {
            "vocabulary"
        }
        ("declaration" | "reference" | "call", _) => "value",
        _ => return None,
    })
}
fn local_name(identity: &str) -> &str {
    identity.rsplit('.').next().unwrap_or(identity)
}

fn spelling(
    source: &SourceSnapshot,
    range: std::ops::Range<usize>,
    name: &str,
) -> Option<(std::ops::Range<usize>, bool)> {
    let text = source.text().get(range.clone())?;
    let (content, quoted) = if text.starts_with('`') && text.ends_with('`') && text.len() >= 2 {
        (&text[1..text.len() - 1], true)
    } else {
        (text, false)
    };
    if !content.split_whitespace().eq(name.split(' ')) {
        return None;
    }
    if quoted {
        Some((range.start + 1..range.end - 1, true))
    } else {
        Some((range, false))
    }
}
fn skip_spaces(tokens: &[Token], mut index: usize) -> usize {
    while tokens
        .get(index)
        .is_some_and(|token| matches!(token.kind, Kind::Space))
    {
        index += 1;
    }
    index
}
fn matches_at(
    source: &SourceSnapshot,
    tokens: &[Token],
    index: usize,
    name: &str,
) -> Option<(std::ops::Range<usize>, bool, usize)> {
    let token = tokens.get(index)?;
    if let Kind::Phrase(value) = &token.kind {
        if value != name {
            return None;
        }
        let (range, quoted) = spelling(source, token.span.range(), name)?;
        return Some((range, quoted, index + 1));
    }
    let mut words = name.split(' ');
    if !matches!(&token.kind,Kind::Word(value) if Some(value.as_str())==words.next()) {
        return None;
    }
    let start = token.span.range().start;
    let mut end = token.span.range().end;
    let mut next = index + 1;
    for word in words {
        next = skip_spaces(tokens, next);
        let token = tokens.get(next)?;
        if !matches!(&token.kind,Kind::Word(value) if value==word) {
            return None;
        }
        end = token.span.range().end;
        next += 1;
    }
    Some((start..end, false, next))
}
fn written(
    source: &SourceSnapshot,
    tokens: &[Token],
    range: std::ops::Range<usize>,
    name: &str,
    before_case: bool,
    work: &Cell<usize>,
) -> Option<(std::ops::Range<usize>, bool)> {
    if !before_case && let Some(exact) = spelling(source, range.clone(), name) {
        return Some(exact);
    }
    let start = tokens.partition_point(|token| token.span.range().end <= range.start);
    for index in start..tokens.len() {
        work.set(work.get().saturating_add(1 + name.len()));
        if work.get() > MAX_NAME_WORK {
            return None;
        }
        let at = tokens[index].span.range();
        if at.start >= range.end {
            break;
        }
        if at.start < range.start {
            continue;
        }
        let Some((at, quoted, next)) = matches_at(source, tokens, index, name) else {
            continue;
        };
        if at.end > range.end {
            continue;
        }
        let next = skip_spaces(tokens, next);
        let dot = tokens.get(next).is_some_and(|t| {
            matches!(t.kind, Kind::Symbol('.')) && t.span.range().end <= range.end
        });
        if before_case {
            if !dot {
                continue;
            }
            let case = skip_spaces(tokens, next + 1);
            if !tokens
                .get(case)
                .is_some_and(|t| matches!(t.kind, Kind::Word(_)) && t.span.range().end <= range.end)
            {
                continue;
            }
            let after = skip_spaces(tokens, case + 1);
            if tokens.get(after).is_some_and(|t| {
                matches!(t.kind, Kind::Symbol('.')) && t.span.range().end <= range.end
            }) {
                continue;
            }
        } else if dot {
            continue;
        }
        return Some((at, quoted));
    }
    None
}

/// One bounded name selector shared by references, highlighting and tokens.
/// Constructor type names and cases retain separate positions in a qualified path.
pub(crate) struct WrittenNames<'a> {
    analysis: &'a Analysis,
    constructors: BTreeSet<(String, usize, usize)>,
    declarations: BTreeMap<(String, usize, usize), std::ops::Range<usize>>,
    work: Cell<usize>,
}
impl<'a> WrittenNames<'a> {
    pub(crate) fn new(analysis: &'a Analysis) -> Self {
        let constructors = analysis
            .facts
            .iter()
            .filter(|f| f.kind == "reference" && f.role() == "constructor")
            .map(|f| {
                (
                    f.location.uri.clone(),
                    f.location.bytes.start,
                    f.location.bytes.end,
                )
            })
            .collect();
        let mut declarations = BTreeMap::new();
        for (uri, module) in &analysis.modules {
            for (span, name) in module
                .functions
                .iter()
                .map(|f| (f.span, f.name_span))
                .chain(module.records.iter().map(|r| (r.span, r.name_span)))
                .chain(module.variants.iter().map(|v| (v.span, v.name_span)))
            {
                declarations.insert(
                    (uri.clone(), span.range().start, span.range().end),
                    name.range(),
                );
            }
        }
        Self {
            analysis,
            constructors,
            declarations,
            work: Cell::new(0),
        }
    }
    fn details(&self, fact: &crate::workspace::Fact) -> Option<(Location, bool)> {
        let source = self.analysis.sources.get(&fact.location.uri)?;
        let module = self.analysis.modules.get(&fact.location.uri)?;
        let key = (
            fact.location.uri.clone(),
            fact.location.bytes.start,
            fact.location.bytes.end,
        );
        let range = if fact.kind == "declaration" {
            self.declarations
                .get(&key)
                .cloned()
                .unwrap_or_else(|| fact.location.bytes.clone())
        } else {
            fact.location.bytes.clone()
        };
        let before_case = namespace(fact) == Some("type") && self.constructors.contains(&key);
        let (range, quoted) = written(
            source,
            &module.tokens,
            range,
            local_name(&fact.identity),
            before_case,
            &self.work,
        )?;
        let at = location(source, source.span(range).ok()?)?;
        Some((at, quoted))
    }
    pub(crate) fn selection(&self, fact: &crate::workspace::Fact) -> Option<Location> {
        self.details(fact).map(|(at, _)| at)
    }
}

impl Index {
    pub fn new(analysis: &Analysis) -> Result<Self, WorkspaceError> {
        if analysis.facts.len() > rava_core::MAX_SEMANTIC_FACTS {
            return Err(WorkspaceError::limit(
                "refactoring facts",
                rava_core::MAX_SEMANTIC_FACTS,
                analysis.facts.len(),
            ));
        }
        let mut canonical = BTreeMap::new();
        if let Ok(checked) = analysis.checked_metadata() {
            for declaration in &checked.declarations {
                if let Some(span) = declaration.declaration {
                    canonical.insert(
                        (
                            span.file(),
                            span.revision(),
                            span.range().start,
                            span.range().end,
                        ),
                        &declaration.key,
                    );
                }
            }
        }
        let written = super::WrittenNames::new(analysis);
        let mut occurrences = Vec::new();
        let mut incomplete = BTreeSet::new();
        for fact in &analysis.facts {
            let Some(namespace) = namespace(fact) else {
                continue;
            };
            let Some(definition) = &fact.definition else {
                continue;
            };
            let representative = analysis.representative_span(definition);
            if fact.location.bytes.is_empty()
                || definition.bytes.is_empty()
                || fact.identity.starts_with('$')
            {
                continue;
            }
            let definition = Definition {
                namespace,
                uri: definition.uri.clone(),
                start: definition.bytes.start,
                end: definition.bytes.end,
            };
            let name = local_name(&fact.identity);
            let Some(at) = written.selection(fact) else {
                incomplete.insert(definition);
                continue;
            };
            let canonical = representative.and_then(|span| {
                canonical
                    .get(&(
                        span.file(),
                        span.revision(),
                        span.range().start,
                        span.range().end,
                    ))
                    .map(|key| (*key).clone())
            });
            occurrences.push(Occurrence {
                at,
                definition,
                canonical,
                name: name.into(),
                declaration: fact.kind == "declaration" || fact.kind == "vocabulary",
                function: fact.kind == "call" || fact.role() == "function",
            });
        }
        if written.work.get() > MAX_NAME_WORK {
            return Err(WorkspaceError::limit(
                "source name selection work",
                MAX_NAME_WORK,
                written.work.get(),
            ));
        }
        // A parameter's shorthand label is its written binding. An explicitly
        // different argument label keeps its own identity and spelling.
        let parameter_names = occurrences
            .iter()
            .filter(|o| o.declaration && o.definition.namespace == "value")
            .map(|o| {
                (
                    (
                        o.definition.uri.clone(),
                        o.definition.start,
                        o.definition.end,
                    ),
                    o.name.clone(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        for occurrence in &mut occurrences {
            if occurrence.definition.namespace == "label"
                && parameter_names.get(&(
                    occurrence.definition.uri.clone(),
                    occurrence.definition.start,
                    occurrence.definition.end,
                )) == Some(&occurrence.name)
            {
                occurrence.definition.namespace = "value";
            }
        }
        occurrences.sort_by(|a, b| {
            (&a.at.uri, a.at.bytes.start, a.at.bytes.end, &a.definition).cmp(&(
                &b.at.uri,
                b.at.bytes.start,
                b.at.bytes.end,
                &b.definition,
            ))
        });
        occurrences.dedup_by(|a, b| {
            if a.at == b.at && a.definition == b.definition {
                b.declaration |= a.declaration;
                b.function |= a.function;
                true
            } else {
                false
            }
        });
        Ok(Self {
            occurrences,
            incomplete,
        })
    }
    pub fn selected(
        &self,
        analysis: &Analysis,
        uri: &str,
        position: Position,
    ) -> Option<&Occurrence> {
        let source = analysis.sources.get(uri)?;
        let byte = byte_offset(source, position)?;
        let canonical = crate::workspace::uri_from_path(Path::new(source.name())).ok()?;
        let uri = canonical.as_str();
        self.occurrences
            .iter()
            .filter(|o| o.at.uri == uri && o.at.bytes.contains(&byte))
            .min_by_key(|o| (o.at.bytes.len(), !o.declaration))
            .or_else(|| {
                self.occurrences
                    .iter()
                    .filter(|o| o.at.uri == uri && o.at.bytes.end == byte)
                    .min_by_key(|o| (o.at.bytes.len(), !o.declaration))
            })
    }
    pub fn coverage(
        &self,
        analysis: &Analysis,
        selected: &Occurrence,
    ) -> Result<(), WorkspaceError> {
        if self.incomplete.contains(&selected.definition) {
            return Err(unavailable(
                &selected.at.uri,
                "This declaration has a checked occurrence whose written name is unavailable.",
            ));
        }
        if !self
            .occurrences
            .iter()
            .any(|o| o.definition == selected.definition && o.declaration)
        {
            return Err(unavailable(
                &selected.at.uri,
                "The declaration must be present in the checked editable workspace.",
            ));
        }
        let mut work = 0usize;
        for (uri, module) in &analysis.modules {
            if matches!(
                analysis.origins.get(uri),
                Some(ModuleOrigin::Standard { .. })
            ) {
                continue;
            }
            let source = analysis.sources.get(uri).ok_or_else(|| {
                unavailable(
                    uri,
                    "Every checked module must retain its original source for rename.",
                )
            })?;
            let mut end = 0;
            let covered = self
                .occurrences
                .iter()
                .filter(|o| o.at.uri == *uri)
                .map(|o| {
                    end = end.max(o.at.bytes.end);
                    (o.at.bytes.start, end)
                })
                .collect::<Vec<_>>();
            for token_index in 0..module.tokens.len() {
                work = work.saturating_add(1);
                if work > rava_core::MAX_SEMANTIC_FACTS {
                    return Err(WorkspaceError::limit(
                        "rename coverage tokens",
                        rava_core::MAX_SEMANTIC_FACTS,
                        work,
                    ));
                }
                let Some((at, _, _)) =
                    matches_at(source, &module.tokens, token_index, &selected.name)
                else {
                    continue;
                };
                if module.imports.iter().any(|import| {
                    let alias = import.alias_span.range();
                    let domain = import.domain_span.range();
                    alias.start <= at.start && alias.end >= at.end
                        || domain.start <= at.start && domain.end >= at.end
                }) || module
                    .domain_span
                    .is_some_and(|s| s.range().start <= at.start && s.range().end >= at.end)
                {
                    continue;
                }
                let before = covered.partition_point(|(start, _)| *start <= at.start);
                if before > 0 && covered[before - 1].1 >= at.end {
                    continue;
                }
                // Qualifier words identify imports, not the renamed declaration.
                if module
                    .imports
                    .iter()
                    .any(|import| import.alias == selected.name)
                    && source
                        .text()
                        .get(at.end..)
                        .is_some_and(|tail| tail.starts_with('.'))
                {
                    continue;
                }
                return Err(unavailable(
                    uri,
                    "A written use of this name has no complete checked declaration identity. Rename is unavailable for this source snapshot.",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod semantic_identity_tests {
    use super::*;
    use rava_source::identity::{ModuleIdentity, SymbolKind};

    fn occurrence(uri: &str, instance: char) -> Occurrence {
        Occurrence {
            at: Location {
                uri: uri.into(),
                start: Position {
                    line: 0,
                    character: 0,
                },
                end: Position {
                    line: 0,
                    character: 6,
                },
                bytes: 0..6,
            },
            definition: Definition {
                namespace: "value",
                uri: uri.into(),
                start: 0,
                end: 6,
            },
            canonical: Some(SymbolKey {
                module: ModuleIdentity::Local {
                    instance: instance.to_string().repeat(64),
                    domain: "Shared".into(),
                },
                kind: SymbolKind::Function,
                name: vec!["answer".into()],
            }),
            name: "answer".into(),
            declaration: false,
            function: true,
        }
    }

    #[test]
    fn reference_identity_joins_equal_copies_and_separates_instances_and_namespaces() {
        let analysis = Analysis::default();
        let left = occurrence("file:///copy-one.rava", 'a');
        let right = occurrence("file:///copy-two.rava", 'a');
        assert_ne!(left.definition, right.definition);
        assert!(left.same_identity(&right, &analysis));
        assert!(!left.same_identity(&occurrence("file:///copy-two.rava", 'b'), &analysis));
        let mut label = right;
        label.definition.namespace = "label";
        assert!(!left.same_identity(&label, &analysis));
        label.definition.namespace = "value";
        label.canonical = None;
        assert!(!left.same_identity(&label, &analysis));
    }
}
