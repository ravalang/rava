//! Bounded, deterministic caches. Every entry is tied to immutable source bytes.
use crate::failure::WorkspaceError;
use crate::workspace::{Analysis, Fact, PROFILE};
use rava_compiler::package::hash;
use rava_source::SourceSnapshot;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

pub const MAX_CACHED_SOURCES: usize = 1024;
pub const MAX_CACHED_ANALYSES: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheStatistics {
    pub sources: usize,
    pub analyses: usize,
    pub parses: u64,
    pub parse_hits: u64,
    pub formats: u64,
    pub format_hits: u64,
    pub checks: u64,
    pub analysis_hits: u64,
    pub source_evictions: u64,
    pub analysis_evictions: u64,
    pub reused_facts: u64,
    pub refreshed_locations: u64,
    pub invalidated_modules: Vec<String>,
}

struct Lru<T> {
    entries: BTreeMap<String, T>,
    order: VecDeque<String>,
    limit: usize,
}
impl<T> Lru<T> {
    fn new(limit: usize) -> Self {
        Self {
            entries: BTreeMap::new(),
            order: VecDeque::new(),
            limit,
        }
    }
    fn get(&mut self, key: &str) -> Option<&T> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_owned());
        self.entries.get(key)
    }
    fn insert(&mut self, key: String, value: T) -> Option<String> {
        if self.limit == 0 {
            return None;
        }
        self.order.retain(|k| k != &key);
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
        if self.order.len() > self.limit {
            let key = self.order.pop_front().unwrap();
            self.entries.remove(&key);
            Some(key)
        } else {
            None
        }
    }
}

pub(crate) struct ParsedSource {
    pub syntax: rava_syntax::Parsed,
    pub source: Arc<SourceSnapshot>,
    pub module: Arc<rava_syntax::Module>,
}
struct SourceEntry {
    source: Arc<SourceSnapshot>,
    parsed: Option<Arc<ParsedSource>>,
    formatted: Option<Result<crate::FormatResult, WorkspaceError>>,
}
pub struct ToolingCache {
    sources: Lru<SourceEntry>,
    analyses: Lru<Arc<Analysis>>,
    last_success: BTreeMap<String, String>,
    statistics: CacheStatistics,
}
impl Default for ToolingCache {
    fn default() -> Self {
        Self::with_limits(MAX_CACHED_SOURCES, MAX_CACHED_ANALYSES).unwrap()
    }
}
impl ToolingCache {
    /// Smaller limits support constrained hosts and eviction qualification.
    pub fn with_limits(sources: usize, analyses: usize) -> Result<Self, WorkspaceError> {
        if sources > MAX_CACHED_SOURCES {
            return Err(WorkspaceError::limit(
                "cached sources",
                MAX_CACHED_SOURCES,
                sources,
            ));
        }
        if analyses > MAX_CACHED_ANALYSES {
            return Err(WorkspaceError::limit(
                "cached analyses",
                MAX_CACHED_ANALYSES,
                analyses,
            ));
        }
        Ok(Self {
            sources: Lru::new(sources),
            analyses: Lru::new(analyses),
            last_success: BTreeMap::new(),
            statistics: CacheStatistics::default(),
        })
    }
    pub(crate) fn clear_analyses(&mut self) {
        self.analyses.entries.clear();
        self.analyses.order.clear();
        self.last_success.clear();
    }
    pub fn statistics(&self) -> CacheStatistics {
        CacheStatistics {
            sources: self.sources.entries.len(),
            analyses: self.analyses.entries.len(),
            ..self.statistics.clone()
        }
    }
    fn source_key(source: &SourceSnapshot) -> String {
        hash(
            serde_json::json!([
                source.name(),
                hash(source.text().as_bytes()),
                PROFILE,
                rava_source::diagnostic::ANALYSIS_SCHEMA_VERSION
            ])
            .to_string()
            .as_bytes(),
        )
    }
    fn intern(&mut self, source: Arc<SourceSnapshot>) -> (String, Arc<SourceSnapshot>) {
        let key = Self::source_key(&source);
        if let Some(entry) = self.sources.get(&key) {
            return (key, entry.source.clone());
        }
        if self
            .sources
            .insert(
                key.clone(),
                SourceEntry {
                    source: source.clone(),
                    parsed: None,
                    formatted: None,
                },
            )
            .is_some()
        {
            self.statistics.source_evictions += 1;
        }
        (key, source)
    }
    pub(crate) fn parse(&mut self, source: Arc<SourceSnapshot>) -> Arc<ParsedSource> {
        let (key, source) = self.intern(source);
        if let Some(parsed) = self
            .sources
            .entries
            .get(&key)
            .and_then(|e| e.parsed.clone())
        {
            self.statistics.parse_hits += 1;
            return parsed;
        }
        self.statistics.parses += 1;
        let mut parsed = rava_syntax::parse_recovering(&source);
        if !parsed.diagnostics.is_empty() {
            parsed.module = rava_syntax::parse_for_editor(&source).module;
        }
        let parsed = Arc::new(ParsedSource {
            syntax: parsed.clone(),
            source,
            module: Arc::new(parsed.module),
        });
        if let Some(entry) = self.sources.entries.get_mut(&key) {
            entry.parsed = Some(parsed.clone());
        }
        parsed
    }
    pub(crate) fn format(
        &mut self,
        source: Arc<SourceSnapshot>,
    ) -> Result<crate::FormatResult, WorkspaceError> {
        let (key, source) = self.intern(source);
        if let Some(formatted) = self
            .sources
            .entries
            .get(&key)
            .and_then(|e| e.formatted.clone())
        {
            self.statistics.format_hits += 1;
            return formatted;
        }
        self.statistics.formats += 1;
        let result = crate::format(&source, crate::FormatOptions::canonical())
            .map_err(|d| WorkspaceError::new(d, vec![source]));
        if let Some(entry) = self.sources.entries.get_mut(&key) {
            entry.formatted = Some(result.clone());
        }
        result
    }
    pub(crate) fn analysis(&mut self, key: &str) -> Option<Arc<Analysis>> {
        let value = self.analyses.get(key)?.clone();
        self.statistics.analysis_hits += 1;
        Some(value)
    }
    pub(crate) fn finish(
        &mut self,
        target: String,
        key: String,
        mut current: Analysis,
    ) -> Arc<Analysis> {
        self.statistics.checks += 1;
        self.statistics.invalidated_modules.clear();
        if current.successful {
            if let Some(previous) = self
                .last_success
                .get(&target)
                .cloned()
                .and_then(|k| self.analyses.get(&k).cloned())
            {
                self.reconcile(&previous, &mut current);
            } else {
                self.statistics.invalidated_modules = current
                    .interfaces
                    .keys()
                    .map(Analysis::module_label)
                    .collect();
            }
        }
        let successful = current.successful;
        if successful {
            self.release_superseded_configured(&current);
        }
        let value = Arc::new(current);
        if let Some(evicted) = self.analyses.insert(key.clone(), value.clone()) {
            self.statistics.analysis_evictions += 1;
            self.last_success.retain(|_, k| k != &evicted);
        }
        if successful && self.analyses.limit != 0 {
            self.last_success.insert(target, key);
        }
        value
    }
    fn release_superseded_configured(&mut self, current: &Analysis) {
        let Some(registry) = &current.configured_registry else {
            return;
        };
        let Some(package) = current.package() else {
            return;
        };
        let Some(graph) = package.resolved_sources() else {
            return;
        };
        let before = self.analyses.entries.len();
        self.analyses.entries.retain(|_, previous| {
            let same_authority = previous
                .configured_registry
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, registry))
                && previous.scope_revision == current.scope_revision
                && previous.configuration == current.configuration;
            if !same_authority {
                return true;
            }
            let Some(old_package) = previous.package() else {
                return true;
            };
            if old_package.manifest_source.name() != package.manifest_source.name() {
                return true;
            }
            let Some(old_graph) = old_package.resolved_sources() else {
                return true;
            };
            old_graph.sources().len() == graph.sources().len()
                && old_graph
                    .sources()
                    .iter()
                    .zip(graph.sources())
                    .all(|(old, new)| {
                        let old = old.snapshot();
                        let new = new.snapshot();
                        old.name() == new.name()
                            && old.file() == new.file()
                            && old.revision() == new.revision()
                    })
        });
        let removed = before - self.analyses.entries.len();
        if removed == 0 {
            return;
        }
        // External Arcs retain their exact old snapshots and lazy metadata.
        // The registry releases an owner only after its final Arc drops.
        self.statistics.analysis_evictions += removed as u64;
        self.analyses
            .order
            .retain(|key| self.analyses.entries.contains_key(key));
        self.last_success
            .retain(|_, key| self.analyses.entries.contains_key(key));
    }
    fn reconcile(&mut self, old: &Analysis, new: &mut Analysis) {
        use rava_source::identity::ModuleIdentity;
        #[derive(Clone, Copy)]
        struct State {
            changed: bool,
            propagate: bool,
        }
        let mut owners = Vec::<&ModuleIdentity>::new();
        let mut states = Vec::<State>::new();
        let count = old.interfaces.len().saturating_add(new.interfaces.len());
        let scratch = count
            .saturating_mul(std::mem::size_of::<&ModuleIdentity>() + std::mem::size_of::<State>())
            .saturating_add(
                old.source_hashes
                    .len()
                    .saturating_add(new.source_hashes.len())
                    .saturating_mul(std::mem::size_of::<(&ModuleIdentity, &str, &str)>()),
            );
        if old
            .ownership_bytes
            .saturating_add(new.ownership_bytes)
            .saturating_add(scratch)
            > rava_source::package_identity::PACKAGE_METADATA_BYTES
        {
            return;
        }
        if owners.try_reserve_exact(count).is_err() || states.try_reserve_exact(count).is_err() {
            // Reuse is optional; the freshly checked analysis remains authoritative.
            return;
        }
        owners.extend(old.interfaces.keys().chain(new.interfaces.keys()));
        owners.sort_unstable();
        owners.dedup();
        fn sources(analysis: &Analysis) -> Option<Vec<(&ModuleIdentity, &str, &str)>> {
            let mut rows = Vec::new();
            rows.try_reserve_exact(analysis.source_hashes.len()).ok()?;
            for (uri, hash) in &analysis.source_hashes {
                if let Some(owner) = analysis.source_owner(uri) {
                    rows.push((owner, uri.as_str(), hash.as_str()));
                }
            }
            rows.sort_unstable();
            Some(rows)
        }
        let (Some(old_sources), Some(new_sources)) = (sources(old), sources(new)) else {
            return;
        };
        for owner in &owners {
            let old_start = old_sources.partition_point(|row| row.0 < *owner);
            let old_end = old_sources.partition_point(|row| row.0 <= *owner);
            let new_start = new_sources.partition_point(|row| row.0 < *owner);
            let new_end = new_sources.partition_point(|row| row.0 <= *owner);
            states.push(State {
                changed: old_sources[old_start..old_end] != new_sources[new_start..new_end],
                propagate: old.configuration != new.configuration
                    || old.interfaces.get(owner) != new.interfaces.get(owner)
                    || old.imports.get(owner) != new.imports.get(owner),
            });
        }
        drop(old_sources);
        drop(new_sources);
        loop {
            let mut changed = false;
            for (owner, imports) in old.imports.iter().chain(new.imports.iter()) {
                let Ok(index) = owners.binary_search(&owner) else {
                    continue;
                };
                if !states[index].propagate
                    && imports.iter().any(|import| {
                        owners
                            .binary_search(&import)
                            .is_ok_and(|at| states[at].propagate)
                    })
                {
                    states[index].propagate = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.statistics.invalidated_modules = owners
            .iter()
            .zip(&states)
            .filter(|(_, state)| state.changed || state.propagate)
            .map(|(owner, _)| Analysis::module_label(owner))
            .collect();
        fn key(fact: &Fact) -> (&str, usize, usize, &str, &str) {
            (
                &fact.location.uri,
                fact.location.bytes.start,
                fact.location.bytes.end,
                &fact.kind,
                &fact.identity,
            )
        }
        for index in 0..new.facts.len() {
            let fact = &new.facts[index];
            let stable = new
                .source_owner(&fact.location.uri)
                .and_then(|owner| owners.binary_search(&owner).ok())
                .is_some_and(|at| !states[at].changed && !states[at].propagate);
            if !stable {
                continue;
            }
            if let Ok(previous) = old
                .facts
                .binary_search_by(|previous| key(previous).cmp(&key(fact)))
            {
                let previous = &old.facts[previous];
                if previous.as_ref() == fact.as_ref() {
                    new.facts[index] = previous.clone();
                    self.statistics.reused_facts += 1;
                } else if previous.definition != fact.definition {
                    self.statistics.refreshed_locations += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    use rava_source::identity::ModuleIdentity;

    fn owner(instance: char, domain: &str) -> ModuleIdentity {
        ModuleIdentity::Local {
            instance: instance.to_string().repeat(64),
            domain: domain.into(),
        }
    }

    #[test]
    fn interface_invalidation_distinguishes_same_domain_instances() {
        let left = owner('a', "Library");
        let right = owner('b', "Library");
        let app = owner('c', "Application");
        let first = Analysis {
            successful: true,
            interfaces: crate::workspace::ModuleTable::test_rows([
                (left.clone(), "left".into()),
                (right.clone(), "right".into()),
                (app.clone(), "app".into()),
            ]),
            imports: crate::workspace::ModuleTable::test_rows([(app.clone(), vec![left.clone()])]),
            ..Analysis::default()
        };
        let mut changed = first.clone();
        changed.interfaces.test_replace(&left, "changed".into());
        let mut cache = ToolingCache::default();
        cache.reconcile(&first, &mut changed);
        let invalidated = cache.statistics().invalidated_modules;
        assert!(invalidated.contains(&Analysis::module_label(&left)));
        assert!(invalidated.contains(&Analysis::module_label(&app)));
        assert!(!invalidated.contains(&Analysis::module_label(&right)));

        let mut rerouted = first.clone();
        rerouted.imports.test_replace(&app, vec![right.clone()]);
        cache.reconcile(&first, &mut rerouted);
        assert_eq!(
            cache.statistics().invalidated_modules,
            [Analysis::module_label(&app)]
        );
    }
}
