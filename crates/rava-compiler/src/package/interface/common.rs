//! Compiler-owned contracts shared by every declared source alternative.
#[cfg(test)]
use super::admission::MAXIMUM;
use super::{
    admission::Budget,
    resolved::Closure,
    views::{Key, Row, Shape, ShapeView},
};
use crate::{
    elaboration::interface_concepts::{self, InterfaceConcept, InterfaceConstant, InterfaceRule},
    standard_intrinsics::Calls,
};
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind},
};
use rava_syntax as ast;
use serde::{Serialize, Serializer, ser::SerializeSeq};
use serde_json::Value;
use std::collections::BTreeMap;

pub(crate) struct CommonSource<'a> {
    pub owner: &'a ModuleIdentity,
    pub source: &'a SourceSnapshot,
    pub declarations: &'a ast::Module,
}

pub(crate) struct CommonContracts {
    modules: Vec<CommonModuleContract>,
    metadata_bytes: usize,
    peak_metadata_bytes: usize,
}
pub(crate) struct CommonModuleContract {
    owner: ModuleIdentity,
    bytes: Vec<u8>,
    digest: String,
    span: Span,
    entries: Vec<Entry>,
}
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Group {
    Public,
    Nominal,
    Alias,
}
struct Entry {
    group: Group,
    key: SymbolKey,
    sort_key: Vec<u8>,
    value: Value,
    span: Span,
}
impl CommonModuleContract {
    /// Existing common public, nominal and reachable-alias identities. A key
    /// may occur in more than one contract group; consumers deduplicate it.
    pub(crate) fn declarations(&self) -> impl ExactSizeIterator<Item = &SymbolKey> {
        self.entries.iter().map(|entry| &entry.key)
    }
    pub(crate) fn owner(&self) -> &ModuleIdentity {
        &self.owner
    }
    pub(crate) fn canonical_bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }
}
impl CommonContracts {
    pub(crate) fn modules(&self) -> &[CommonModuleContract] {
        &self.modules
    }
    pub(crate) fn set_receipt(&mut self, retained: usize, peak: usize) {
        self.metadata_bytes = retained;
        self.peak_metadata_bytes = peak;
    }
    pub(crate) fn module(&self, owner: &ModuleIdentity) -> Option<&CommonModuleContract> {
        self.modules
            .binary_search_by(|m| m.owner.cmp(owner))
            .ok()
            .map(|i| &self.modules[i])
    }
    #[cfg(test)]
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    #[cfg(test)]
    pub(crate) fn peak_metadata_bytes(&self) -> usize {
        self.peak_metadata_bytes
    }
}
fn invalid(detail: &str, span: Span) -> Diagnostic {
    interface_concepts::reference_failure("conditional source contract", detail, span)
}

#[cfg(test)]
pub(crate) fn check_common_contracts(
    module: ast::Module,
    calls: &Calls,
    sources: &[CommonSource<'_>],
    retained_metadata: usize,
) -> Result<CommonContracts, Vec<Diagnostic>> {
    let Some(first) = sources.first() else {
        use rava_source::diagnostic::{Explanation, FactValue, Reason};
        let mut explanation = Explanation::new(Reason::MetadataReference);
        explanation.fact(
            FactValue::Source {
                name: "conditional source contract".into(),
                byte_offset: None,
                byte_length: None,
            },
            None,
        );
        explanation.fact(
            FactValue::Requirement {
                rule: "R065".into(),
                detail: "Common contracts need at least one admitted original source owner.".into(),
            },
            None,
        );
        return Err(vec![
            Diagnostic::error(
                "E_METADATA",
                "Common contracts need an original source owner.",
            )
            .explained(explanation),
        ]);
    };
    let at = first.source.span(0..0).expect("empty original span");
    let mut budget = Budget::package(MAXIMUM, at, "common interface metadata bytes");
    budget.reserve(retained_metadata).map_err(|e| vec![e])?;
    if let Some(presentation) = &calls.presentation {
        budget.attach_presentation(presentation);
    }
    validate_sources(calls, sources, &mut budget).map_err(|e| vec![e])?;
    validate_linked(&module, sources, &mut budget).map_err(|e| vec![e])?;
    let mut result = interface_concepts::checked_common(module, calls, sources, &mut budget)?;
    result.metadata_bytes = budget.used() - retained_metadata;
    result.peak_metadata_bytes = budget.peak() - retained_metadata;
    Ok(result)
}

fn owned_key(key: Key<'_>, budget: &mut Budget) -> Result<SymbolKey, Diagnostic> {
    budget.reserve(budget.measure(&key)?.storage)?;
    Ok(match key {
        Key::Existing(key) => key.clone(),
        Key::Vocabulary { owner, kind, name } => SymbolKey {
            module: owner.clone(),
            kind,
            name: vec![name.into()],
        },
    })
}
pub(crate) fn validate_sources(
    calls: &Calls,
    sources: &[CommonSource<'_>],
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let at = sources[0].source.span(0..0).expect("original span");
    let table = calls.source_ownership()?.ok_or_else(|| {
        invalid(
            "Common contracts need checked original source ownership.",
            at,
        )
    })?;
    let before = budget.used();
    let mut owners = budget.vector(sources.len())?;
    owners.extend(sources.iter().map(|s| s.owner));
    owners.sort_unstable();
    if owners.windows(2).any(|w| w[0] == w[1]) {
        return Err(invalid(
            "Each common contract needs one representative original source.",
            at,
        ));
    }
    for row in sources {
        let at = row.source.span(0..0).expect("original span");
        let admitted = table.snapshot(row.source.file(), row.source.revision());
        if table.owner(row.source.file(), row.source.revision()) != Some(row.owner)
            || admitted
                .is_none_or(|s| s.text() != row.source.text() || s.name() != row.source.name())
        {
            return Err(invalid(
                "This source must match its admitted original owner and snapshot.",
                at,
            ));
        }
        let mut declaration = |kind, name: &str, span: Span| -> Result<(), Diagnostic> {
            let start = budget.used();
            let key = owned_key(
                Key::Vocabulary {
                    owner: row.owner,
                    kind,
                    name,
                },
                budget,
            )?;
            let found = table
                .declaration_at(&key, row.source.file(), row.source.revision())
                .ok_or_else(|| {
                    invalid(
                        "The original declaration needs its checked source identity.",
                        span,
                    )
                })?;
            let original = found.declaration_span();
            if original.file() != span.file()
                || original.revision() != span.revision()
                || original.range().start > span.range().start
                || original.range().end < span.range().end
            {
                return Err(invalid(
                    "The declaration must retain its admitted original byte range.",
                    span,
                ));
            }
            drop(key);
            budget.release(budget.used() - start);
            Ok(())
        };
        for f in &row.declarations.functions {
            declaration(SymbolKind::Function, &f.name, f.name_span)?;
        }
        for r in &row.declarations.records {
            declaration(SymbolKind::Record, &r.name, r.name_span)?;
        }
        for v in &row.declarations.variants {
            declaration(SymbolKind::Variant, &v.name, v.name_span)?;
        }
        for a in &row.declarations.aliases {
            declaration(SymbolKind::Alias, &a.name, a.name_span)?;
        }
        for r in &row.declarations.rules {
            declaration(SymbolKind::Rule, &r.name, r.name_span)?;
        }
        for n in &row.declarations.nouns {
            declaration(SymbolKind::Noun, &n.name, n.name_span)?;
        }
        for m in &row.declarations.members {
            declaration(SymbolKind::Members, &m.name, m.name_span)?;
        }
        for c in &row.declarations.constants {
            if let ast::Statement::Let { name, span, .. } = c {
                declaration(SymbolKind::Constant, name, *span)?;
            }
        }
    }
    drop(owners);
    budget.release(budget.used() - before);
    Ok(())
}

type Original = (
    SymbolKind,
    rava_source::FileId,
    rava_source::RevisionId,
    usize,
    usize,
);
fn visit_declarations(module: &ast::Module, mut visit: impl FnMut(SymbolKind, Span)) {
    for f in &module.functions {
        visit(SymbolKind::Function, f.name_span);
    }
    for r in &module.records {
        visit(SymbolKind::Record, r.name_span);
    }
    for v in &module.variants {
        visit(SymbolKind::Variant, v.name_span);
    }
    for a in &module.aliases {
        visit(SymbolKind::Alias, a.name_span);
    }
    for r in &module.rules {
        visit(SymbolKind::Rule, r.name_span);
    }
    for n in &module.nouns {
        visit(SymbolKind::Noun, n.name_span);
    }
    for m in &module.members {
        visit(SymbolKind::Members, m.name_span);
    }
    for c in &module.constants {
        visit(SymbolKind::Constant, c.span());
    }
}
fn original(kind: SymbolKind, span: Span) -> Original {
    (
        kind,
        span.file(),
        span.revision(),
        span.range().start,
        span.range().end,
    )
}
pub(crate) fn validate_linked(
    module: &ast::Module,
    sources: &[CommonSource<'_>],
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let before = budget.used();
    let mut selected = budget.vector(sources.len())?;
    selected.extend(
        sources
            .iter()
            .map(|s| (s.source.file(), s.source.revision())),
    );
    selected.sort_unstable();
    let owns = |span: Span| {
        selected
            .binary_search(&(span.file(), span.revision()))
            .is_ok()
    };
    let mut expected_count = 0;
    for source in sources {
        visit_declarations(source.declarations, |_, _| expected_count += 1);
    }
    let mut observed_count = 0;
    visit_declarations(module, |_, span| observed_count += usize::from(owns(span)));
    let mut expected = budget.vector(expected_count)?;
    let mut observed = budget.vector(observed_count)?;
    for source in sources {
        visit_declarations(source.declarations, |kind, span| {
            expected.push(original(kind, span))
        });
    }
    visit_declarations(module, |kind, span| {
        if owns(span) {
            observed.push(original(kind, span))
        }
    });
    expected.sort_unstable();
    observed.sort_unstable();
    if expected != observed {
        return Err(invalid(
            "The linked input must contain every original declaration with its original name span.",
            sources[0].source.span(0..0).expect("original span"),
        ));
    }
    drop(expected);
    drop(observed);
    drop(selected);
    budget.release(budget.used() - before);
    Ok(())
}

#[derive(Clone, Copy)]
struct Declaration<'a> {
    row: Row<'a>,
    public: bool,
}
#[derive(Serialize)]
struct Public<'a, T: Serialize> {
    identity: Key<'a>,
    contract: T,
}
#[derive(Serialize)]
struct Nominal<'a> {
    identity: Key<'a>,
    public: bool,
    layout: ShapeView<'a>,
    concept: &'a Value,
}
#[derive(Serialize)]
struct Alias<'a> {
    identity: Key<'a>,
    public: bool,
    target: super::views::Type<'a>,
}
#[derive(Serialize)]
struct Constant<'a> {
    kind: &'static str,
    #[serde(rename = "type")]
    ty: &'a InlineType,
}
struct Entries<'a>(&'a [Entry], Group);
impl Serialize for Entries<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut rows =
            serializer.serialize_seq(Some(self.0.iter().filter(|e| e.group == self.1).count()))?;
        for entry in self.0.iter().filter(|e| e.group == self.1) {
            rows.serialize_element(&entry.value)?;
        }
        rows.end()
    }
}
#[derive(Serialize)]
struct Contract<'a> {
    schema: &'static str,
    version: u8,
    module: &'a ModuleIdentity,
    public: Entries<'a>,
    nominals: Entries<'a>,
    reachable_aliases: Entries<'a>,
}

fn push<T: Serialize>(
    entries: &mut Vec<Entry>,
    group: Group,
    key: Key<'_>,
    value: &T,
    source: &CommonSource<'_>,
    calls: &Calls,
    budget: &mut Budget,
) -> Result<(), Diagnostic> {
    let key = owned_key(key, budget)?;
    let at = source.source.span(0..0).expect("original span");
    let span = calls
        .source_ownership()?
        .and_then(|table| {
            table.declaration_at(&key, source.source.file(), source.source.revision())
        })
        .ok_or_else(|| {
            invalid(
                "The projected declaration needs its admitted original source.",
                at,
            )
        })?
        .declaration_span();
    let sort_key = budget.key(&key)?;
    let value = budget.value(value)?;
    entries.push(Entry {
        group,
        key,
        sort_key,
        value,
        span,
    });
    Ok(())
}

fn add_shape<'a>(
    shapes: &mut Vec<(&'a str, Row<'a>)>,
    declarations: &mut Vec<Declaration<'a>>,
    name: &'a str,
    shape: Shape<'a>,
    calls: &'a Calls,
    at: Span,
) -> Result<(), Diagnostic> {
    let origin = calls
        .declarations
        .get(name)
        .ok_or_else(|| invalid("A type needs its checked declaration identity.", at))?;
    let row = Row {
        key: Key::Existing(&origin.key),
        shape,
        calls,
        origin: None,
    };
    shapes.push((name, row));
    declarations.push(Declaration {
        row,
        public: origin.public,
    });
    Ok(())
}

pub(crate) fn build(
    module: &ast::Module,
    calls: &Calls,
    sources: &[CommonSource<'_>],
    concepts: &BTreeMap<String, InterfaceConcept>,
    rules: &[InterfaceRule],
    constants: &[InterfaceConstant],
    budget: &mut Budget,
) -> Result<CommonContracts, Diagnostic> {
    let at = sources[0].source.span(0..0).expect("original span");
    let scratch_start = budget.used();
    let mut symbols = budget.vector(calls.symbols.len())?;
    symbols.extend(
        calls
            .symbols
            .iter()
            .map(|((kind, name), origin)| (*kind, name.as_str(), origin)),
    );
    symbols.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(b.1)));
    let symbol = |kind: SymbolKind, name: &str| {
        symbols
            .binary_search_by(|(k, n, _)| k.cmp(&kind).then(n.cmp(&name)))
            .ok()
            .map(|i| symbols[i].2)
    };
    let shape_count = module.records.len() + module.variants.len() + module.aliases.len();
    let mut shapes = budget.vector(shape_count)?;
    let count = shape_count
        + module.functions.len()
        + module.rules.len()
        + module.nouns.len()
        + module.members.len();
    let mut declarations = budget.vector(count)?;
    for r in &module.records {
        add_shape(
            &mut shapes,
            &mut declarations,
            &r.name,
            Shape::Record(r),
            calls,
            at,
        )?;
    }
    for v in &module.variants {
        add_shape(
            &mut shapes,
            &mut declarations,
            &v.name,
            Shape::Variant(v),
            calls,
            at,
        )?;
    }
    for a in &module.aliases {
        add_shape(
            &mut shapes,
            &mut declarations,
            &a.name,
            Shape::Alias(a),
            calls,
            at,
        )?;
    }
    shapes.sort_unstable_by_key(|(n, _)| *n);
    for f in &module.functions {
        if let Some(origin) = symbol(SymbolKind::Function, &f.name) {
            declarations.push(Declaration {
                row: Row {
                    key: Key::Existing(&origin.key),
                    shape: Shape::Function(f),
                    calls,
                    origin: None,
                },
                public: origin.public,
            });
        }
    }
    for rule in rules {
        declarations.push(Declaration {
            row: Row {
                key: Key::Existing(&rule.key),
                shape: Shape::Rule {
                    subject: &rule.subject,
                    fingerprint: &rule.fingerprint,
                },
                calls,
                origin: None,
            },
            public: true,
        });
    }
    for n in &module.nouns {
        if let Some(source) = sources
            .iter()
            .find(|s| s.source.file() == n.span.file() && s.source.revision() == n.span.revision())
        {
            let public = source
                .declarations
                .public
                .iter()
                .any(|p| p.strip_prefix("noun:") == Some(n.name.as_str()));
            declarations.push(Declaration {
                row: Row {
                    key: Key::Vocabulary {
                        owner: source.owner,
                        kind: SymbolKind::Noun,
                        name: &n.name,
                    },
                    shape: Shape::Noun(n),
                    calls,
                    origin: None,
                },
                public,
            });
        }
    }
    for m in &module.members {
        if let Some(source) = sources
            .iter()
            .find(|s| s.source.file() == m.span.file() && s.source.revision() == m.span.revision())
        {
            let public = source
                .declarations
                .public
                .iter()
                .any(|p| p.strip_prefix("members:") == Some(m.name.as_str()));
            let origin = match &m.selector {
                ast::MembersSelector::Function(name) => {
                    Some(symbol(SymbolKind::Function, name).ok_or_else(|| {
                        invalid("Members need their checked function identity.", m.span)
                    })?)
                }
                ast::MembersSelector::Field(_) => None,
            };
            declarations.push(Declaration {
                row: Row {
                    key: Key::Vocabulary {
                        owner: source.owner,
                        kind: SymbolKind::Members,
                        name: &m.name,
                    },
                    shape: Shape::Members {
                        declaration: m,
                        function: origin.map(|origin| &origin.key),
                    },
                    calls,
                    origin: None,
                },
                public,
            });
        }
    }
    let scratch_bytes = budget.used() - scratch_start;
    budget.reserve(std::mem::size_of::<CommonContracts>())?;
    let mut result = budget.vector(sources.len())?;
    for source in sources {
        let belongs = |key: Key<'_>| match key {
            Key::Existing(k) => &k.module == source.owner,
            Key::Vocabulary { owner, .. } => owner == source.owner,
        };
        let count = declarations
            .iter()
            .filter(|d| belongs(d.row.key))
            .map(|d| {
                usize::from(d.public)
                    + usize::from(matches!(
                        d.row.shape,
                        Shape::Record(_) | Shape::Variant(_) | Shape::Alias(_)
                    ))
            })
            .sum::<usize>()
            + constants
                .iter()
                .filter(|c| &c.key.module == source.owner)
                .count();
        let mut entries = budget.vector(count)?;
        let closure_start = budget.used();
        let mut closure = Closure::new(&shapes, budget)?;
        let closure_bytes = budget.used() - closure_start;
        for d in declarations.iter().filter(|d| belongs(d.row.key)) {
            if d.public {
                closure.row(d.row, budget)?;
                push(
                    &mut entries,
                    Group::Public,
                    d.row.key,
                    &Public {
                        identity: d.row.key,
                        contract: ShapeView(d.row),
                    },
                    source,
                    calls,
                    budget,
                )?;
            }
            let name = match d.row.shape {
                Shape::Record(r) => Some(r.name.as_str()),
                Shape::Variant(v) => Some(v.name.as_str()),
                _ => None,
            };
            if let Some(name) = name {
                closure.name(name);
                let concept = concepts.get(name).ok_or_else(|| {
                    invalid(
                        "A nominal declaration needs its complete checked concept.",
                        at,
                    )
                })?;
                push(
                    &mut entries,
                    Group::Nominal,
                    d.row.key,
                    &Nominal {
                        identity: d.row.key,
                        public: d.public,
                        layout: ShapeView(d.row),
                        concept: &concept.value,
                    },
                    source,
                    calls,
                    budget,
                )?;
            }
        }
        for c in constants.iter().filter(|c| &c.key.module == source.owner) {
            closure.inline(&c.ty, calls, 0, budget)?;
            push(
                &mut entries,
                Group::Public,
                Key::Existing(&c.key),
                &Public {
                    identity: Key::Existing(&c.key),
                    contract: Constant {
                        kind: "constant",
                        ty: &c.ty,
                    },
                },
                source,
                calls,
                budget,
            )?;
        }
        let mut next = 0;
        while next < closure.queue.len() {
            let i = closure.queue[next];
            next += 1;
            closure.row(shapes[i].1, budget)?;
            if let Some(concept) = concepts.get(shapes[i].0) {
                for dependency in &concept.dependencies {
                    closure.name(dependency);
                }
            }
        }
        for i in &closure.queue {
            let row = shapes[*i].1;
            if let Shape::Alias(a) = row.shape
                && belongs(row.key)
            {
                let public = calls
                    .declarations
                    .get(&a.name)
                    .expect("admitted alias")
                    .public;
                push(
                    &mut entries,
                    Group::Alias,
                    row.key,
                    &Alias {
                        identity: row.key,
                        public,
                        target: super::views::Type {
                            ty: &a.target,
                            calls,
                            generics: &[],
                        },
                    },
                    source,
                    calls,
                    budget,
                )?;
            }
        }
        drop(closure);
        budget.release(closure_bytes);
        entries.sort_unstable_by(|a, b| a.group.cmp(&b.group).then(a.sort_key.cmp(&b.sort_key)));
        if entries
            .windows(2)
            .any(|w| w[0].group == w[1].group && w[0].sort_key == w[1].sort_key)
        {
            return Err(invalid(
                "A common contract contains a repeated declaration identity.",
                at,
            ));
        }
        let bytes = budget.key(&Contract {
            schema: "rava.common-interface",
            version: 1,
            module: source.owner,
            public: Entries(&entries, Group::Public),
            nominals: Entries(&entries, Group::Nominal),
            reachable_aliases: Entries(&entries, Group::Alias),
        })?;
        budget.reserve(64)?;
        let digest = crate::package::hash(&bytes);
        budget.reserve(digest.capacity().saturating_sub(64))?;
        let owner = budget.owner(source.owner)?;
        let span = source
            .declarations
            .domain_span
            .unwrap_or(source.source.span(0..0).expect("original span"));
        result.push(CommonModuleContract {
            owner,
            bytes,
            digest,
            span,
            entries,
        });
    }
    result.sort_unstable_by(|a, b| a.owner.cmp(&b.owner));
    drop(declarations);
    drop(shapes);
    drop(symbols);
    budget.release(scratch_bytes);
    Ok(CommonContracts {
        modules: result,
        metadata_bytes: 0,
        peak_metadata_bytes: 0,
    })
}

pub(crate) struct CommonRows<'a> {
    pub expected: Option<&'a str>,
    pub observed: Option<&'a str>,
}
impl CommonContracts {
    pub(crate) fn compare_module(
        &self,
        other: &Self,
        owner: &ModuleIdentity,
        rows: CommonRows<'_>,
        remaining_metadata: usize,
    ) -> Result<(), Diagnostic> {
        let left = self.module(owner);
        let right = other.module(owner);
        let anchor = right
            .or(left)
            .or_else(|| self.modules.first())
            .or_else(|| other.modules.first())
            .expect("checked contracts retain at least one source")
            .span;
        let (Some(left), Some(right)) = (left, right) else {
            return Err(invalid(
                "Both checked alternatives must retain this module's common contract.",
                anchor,
            ));
        };
        if left.bytes == right.bytes {
            return Ok(());
        }
        let mut budget = Budget::package(
            remaining_metadata,
            anchor,
            "common interface comparison bytes",
        );
        // Bounded messages, two 512-byte JSON excerpts and their serialized facts.
        budget.reserve(32 * 1024)?;
        let mut a = left.entries.iter().peekable();
        let mut b = right.entries.iter().peekable();
        while a.peek().is_some() || b.peek().is_some() {
            let x = a.peek().copied();
            let y = b.peek().copied();
            let order = match (x, y) {
                (Some(x), Some(y)) => x.group.cmp(&y.group).then(x.sort_key.cmp(&y.sort_key)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => unreachable!(),
            };
            let (x, y) = match order {
                std::cmp::Ordering::Less => (a.next(), None),
                std::cmp::Ordering::Greater => (None, b.next()),
                std::cmp::Ordering::Equal => (a.next(), b.next()),
            };
            if x.zip(y).is_some_and(|(x, y)| x.value == y.value) {
                continue;
            }
            let entry = x.or(y).expect("different entry");
            let name = entry
                .key
                .name
                .last()
                .map(String::as_str)
                .unwrap_or("declaration");
            let default = match entry.group {
                Group::Public => "public declaration",
                Group::Nominal => "nominal layout",
                Group::Alias => "reachable alias",
            };
            let difference = match (x, y) {
                (Some(x), Some(y)) => {
                    difference(&x.value, &y.value, default, 0).unwrap_or(Difference {
                        component: default,
                        expected: Some(&x.value),
                        observed: Some(&y.value),
                    })
                }
                _ => Difference {
                    component: default,
                    expected: x.map(|e| &e.value),
                    observed: y.map(|e| &e.value),
                },
            };
            let expected = preview(difference.expected);
            let observed = preview(difference.observed);
            return Err(crate::package::diagnostics::interface_mismatch(
                clipped(name, 512),
                clipped(rows.expected.unwrap_or("fixed source"), 128),
                clipped(rows.observed.unwrap_or("fixed source"), 128),
                clipped(difference.component, 128),
                &expected,
                &observed,
                x.map_or(left.span, |e| e.span),
                y.map_or(right.span, |e| e.span),
            ));
        }
        Err(invalid(
            "The module identity must agree across common contracts.",
            anchor,
        ))
    }
}
struct Difference<'a> {
    component: &'a str,
    expected: Option<&'a Value>,
    observed: Option<&'a Value>,
}
fn difference<'a>(
    a: &'a Value,
    b: &'a Value,
    component: &'a str,
    depth: usize,
) -> Option<Difference<'a>> {
    if a == b {
        return None;
    }
    // Name the authored type position, retaining both complete type values.
    // Nested identity fields describe its representation rather than the
    // declaration component the author needs to reconcile.
    if matches!(component, "result" | "subject" | "type" | "target") {
        return Some(Difference {
            component,
            expected: Some(a),
            observed: Some(b),
        });
    }
    if depth < 128
        && let (Value::Object(a), Value::Object(b)) = (a, b)
    {
        let mut left = a.iter().peekable();
        let mut right = b.iter().peekable();
        while left.peek().is_some() || right.peek().is_some() {
            let (name, x, y) = match (left.peek(), right.peek()) {
                (Some((x, _)), Some((y, _))) if x == y => {
                    let (name, a) = left.next().unwrap();
                    let (_, b) = right.next().unwrap();
                    (name, Some(a), Some(b))
                }
                (Some((x, _)), Some((y, _))) if x > y => {
                    let (name, b) = right.next().unwrap();
                    (name, None, Some(b))
                }
                (Some(_), _) => {
                    let (name, a) = left.next().unwrap();
                    (name, Some(a), None)
                }
                (_, Some(_)) => {
                    let (name, b) = right.next().unwrap();
                    (name, None, Some(b))
                }
                _ => break,
            };
            match (x, y) {
                (Some(x), Some(y)) => {
                    if let Some(d) = difference(x, y, name, depth + 1) {
                        return Some(d);
                    }
                }
                _ => {
                    return Some(Difference {
                        component: name,
                        expected: x,
                        observed: y,
                    });
                }
            }
        }
    }
    Some(Difference {
        component,
        expected: Some(a),
        observed: Some(b),
    })
}
fn clipped(text: &str, maximum: usize) -> &str {
    let mut end = text.len().min(maximum);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
fn preview(value: Option<&Value>) -> String {
    use std::io::{self, Write};
    struct Preview {
        bytes: [u8; 512],
        len: usize,
    }
    impl Write for Preview {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let count = bytes.len().min(512 - self.len);
            self.bytes[self.len..self.len + count].copy_from_slice(&bytes[..count]);
            self.len += count;
            if count < bytes.len() {
                Err(io::Error::other("bounded interface excerpt"))
            } else {
                Ok(count)
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let Some(value) = value else {
        return "absent".into();
    };
    let mut writer = Preview {
        bytes: [0; 512],
        len: 0,
    };
    let complete = serde_json::to_writer(&mut writer, value).is_ok();
    let mut end = writer.len;
    while std::str::from_utf8(&writer.bytes[..end]).is_err() {
        end -= 1;
    }
    let mut result = String::with_capacity(516);
    result.push_str(std::str::from_utf8(&writer.bytes[..end]).expect("UTF-8 prefix"));
    if !complete {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests;
