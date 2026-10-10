//! One canonical module with every admitted original physical source retained.
use super::{
    activation::{Content, SourceContent},
    graph::{LocalIdentityGraph, instance_storage},
    identity::{copy_digest, copy_string, invalid, storage, vector},
    imports::{CheckedImport, check_imports},
    inputs::{LocalDiscovery, LocalMetadataBudget, LocalNode, canonical_string_bytes},
    linked_symbols::copy_owner,
};
#[cfg(test)]
use crate::package::PackageError;
use crate::{
    package::{ModuleOrigin, ModuleTable, ModuleUnit},
    standard::StandardContext,
};
use rava_source::{
    Diagnostic, FileId, RevisionId, SourceSnapshot, Span,
    identity::ModuleIdentity,
    package_identity::{
        CheckedContentGraph, CheckedInstanceGraph, InstanceContent, ModuleId, ModuleOwner,
    },
};
use std::{mem::size_of, sync::Arc};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceRole {
    Application,
    LocalDependency,
    Published,
    Standard,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PhysicalSourceId {
    pub file: FileId,
    pub revision: RevisionId,
}
impl PhysicalSourceId {
    pub fn of(source: &SourceSnapshot) -> Self {
        Self {
            file: source.file(),
            revision: source.revision(),
        }
    }
}
#[derive(Debug)]
pub struct PhysicalModuleSource {
    pub(super) module: ModuleIdentity,
    pub(super) role: SourceRole,
    pub(super) node: Option<LocalNode>,
    pub(super) relative_path: String,
    pub(super) snapshot: Arc<SourceSnapshot>,
    pub(super) representative: PhysicalSourceId,
}
impl PhysicalModuleSource {
    pub fn module(&self) -> &ModuleIdentity {
        &self.module
    }
    pub fn role(&self) -> SourceRole {
        self.role
    }
    pub fn node(&self) -> Option<LocalNode> {
        self.node
    }
    pub fn relative_path(&self) -> &str {
        &self.relative_path
    }
    pub fn snapshot(&self) -> &Arc<SourceSnapshot> {
        &self.snapshot
    }
    pub fn representative(&self) -> PhysicalSourceId {
        self.representative
    }
}
#[derive(Debug)]
pub(crate) struct MaterializedModule {
    pub owner: ModuleIdentity,
    pub physical: usize,
    pub parsed: rava_syntax::Parsed,
}
#[derive(Debug)]
pub struct CheckedSourceGraph {
    pub(super) discovery: Arc<LocalDiscovery>,
    pub(super) normalized: LocalIdentityGraph,
    pub(super) instances: CheckedInstanceGraph,
    pub(super) content: SourceContent,
    pub(super) physical: Vec<PhysicalModuleSource>,
    pub(super) physical_index: Vec<usize>,
    pub(super) modules: Vec<MaterializedModule>,
    pub(super) imports: Vec<CheckedImport>,
    pub(super) metadata_bytes: usize,
}
impl CheckedSourceGraph {
    pub(super) fn release_capture_baseline(&mut self, bytes: usize) {
        self.release_consumed_metadata(bytes);
        let discovery =
            Arc::get_mut(&mut self.discovery).expect("returned configured discovery has one owner");
        discovery.metadata_bytes = discovery
            .metadata_bytes
            .checked_sub(bytes)
            .expect("caller storage was reserved before discovery");
        self.normalized.metadata_bytes = self
            .normalized
            .metadata_bytes
            .checked_sub(bytes)
            .expect("caller storage was reserved before normalization");
    }
    pub(super) fn release_consumed_metadata(&mut self, bytes: usize) {
        self.metadata_bytes = self
            .metadata_bytes
            .checked_sub(bytes)
            .expect("consumed input storage was reserved");
    }
    pub(crate) fn into_package(
        mut self,
        standard: &StandardContext,
    ) -> Result<crate::package::Package, Diagnostic> {
        let syntax_diagnostics = self
            .modules
            .iter()
            .flat_map(|m| m.parsed.diagnostics.iter())
            .take(rava_syntax::MAX_DIAGNOSTICS)
            .cloned()
            .collect();
        let modules = self.take_units()?;
        let application = &self.discovery.nodes()[0];
        let at = application.manifest_source().span(0..0).ok();
        let mut budget = LocalMetadataBudget::from_retained(self.metadata_bytes, at)?;
        budget.reserve(
            size_of::<crate::package::Package>()
                + size_of::<SourceSnapshot>()
                + 4 * size_of::<usize>(),
            at,
        )?;
        let manifest = if self.content.configuration().is_some() {
            super::accounting::admit_manifest(application.manifest(), &mut budget, at)?;
            application.manifest().clone()
        } else {
            super::accounting::manifest(
                application.id(),
                application.manifest_source(),
                &mut budget,
            )?
        };
        let manifest_source = Arc::new(application.manifest_source().clone());
        let parent = std::path::Path::new(manifest_source.name())
            .parent()
            .unwrap_or(std::path::Path::new("."));
        let root = std::path::PathBuf::from(copy_string(
            parent.to_str().expect("snapshot path UTF-8"),
            &mut budget,
            at,
        )?);
        let order = super::order::module_order(&self, &modules, &mut budget, at)?;
        let configuration = self.content.configuration().cloned();
        self.metadata_bytes = budget.used();
        Ok(crate::package::Package {
            root,
            manifest_source,
            manifest,
            modules,
            order,
            syntax_diagnostics,
            standard_context: standard.clone(),
            standalone_root: None,
            resolved_sources: Some(Arc::new(self)),
            configuration,
            immutable_metadata_bytes: 0,
            bridges: Default::default(),
            locked_native: None,
        })
    }
    pub(crate) fn take_units(&mut self) -> Result<ModuleTable, Diagnostic> {
        let at = self
            .discovery
            .nodes()
            .first()
            .and_then(|n| n.manifest_source().span(0..0).ok());
        let mut budget = LocalMetadataBudget::from_retained(self.metadata_bytes, at)?;
        let mut units = vector(self.modules.len(), &mut budget, at)?;
        let old_storage = storage::<MaterializedModule>(self.modules.capacity());
        for module in std::mem::take(&mut self.modules) {
            let physical = &self.physical[module.physical];
            let domain = copy_string(
                module.owner.domain().expect("source module domain"),
                &mut budget,
                at,
            )?;
            let origin = match &module.owner {
                ModuleIdentity::Standard { bundle_digest, .. } => {
                    budget.reserve(66, at)?;
                    ModuleOrigin::Standard {
                        bundle_digest: copy_string(bundle_digest, &mut budget, at)?,
                        domain: copy_string(&domain, &mut budget, at)?,
                        source_digest: crate::package::hash(physical.snapshot.text().as_bytes()),
                    }
                }
                _ => ModuleOrigin::Resolved,
            };
            units.push(ModuleUnit {
                domain,
                path: copy_string(&physical.relative_path, &mut budget, at)?,
                source: physical.snapshot.clone(),
                complete: module.parsed.complete().cloned(),
                ast: module.parsed.module,
                origin,
                owner: module.owner,
                role: physical.role,
            });
        }
        budget.release(old_storage);
        self.metadata_bytes = budget.used();
        Ok(ModuleTable::from_admitted_units(units))
    }
    pub fn discovery(&self) -> &Arc<LocalDiscovery> {
        &self.discovery
    }
    pub(crate) fn normalized_nodes(&self) -> &[super::NormalizedLocalNode] {
        self.normalized.nodes()
    }
    pub(crate) fn standard_requirements(&self) -> &[String] {
        self.normalized.standard_requirements()
    }
    pub fn instances(&self) -> &CheckedInstanceGraph {
        &self.instances
    }
    pub fn content(&self) -> &SourceContent {
        &self.content
    }
    pub fn sources(&self) -> &[PhysicalModuleSource] {
        &self.physical
    }
    pub fn source(&self, id: PhysicalSourceId) -> Option<&PhysicalModuleSource> {
        self.physical_index
            .binary_search_by_key(&id, |&i| PhysicalSourceId::of(&self.physical[i].snapshot))
            .ok()
            .map(|i| &self.physical[self.physical_index[i]])
    }
    pub fn representative(&self, id: PhysicalSourceId) -> Option<&PhysicalModuleSource> {
        self.source(self.source(id)?.representative)
    }
    pub fn imports(&self) -> &[CheckedImport] {
        &self.imports
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub(super) fn modules(&self) -> &[MaterializedModule] {
        &self.modules
    }
    /// Borrow the original input and normalized instance identities for one
    /// captured physical node. Dense indices keep this query allocation-free.
    pub fn node_identity(
        &self,
        node: LocalNode,
    ) -> Option<(
        &rava_source::package_identity::Digest,
        &rava_source::package_identity::Digest,
    )> {
        let captured = self.discovery.nodes().get(node.number() as usize)?;
        let normalized = self.normalized.nodes.get(node.number() as usize)?;
        if captured.id() != node
            || normalized.node != node
            || &normalized.original_input != captured.input_digest()
        {
            return None;
        }
        Some((&normalized.original_input, &normalized.instance_digest))
    }
}

#[cfg(test)]
pub(crate) fn materialize_local(
    discovery: Arc<LocalDiscovery>,
    identities: LocalIdentityGraph,
    standard: &StandardContext,
) -> Result<CheckedSourceGraph, PackageError> {
    materialize(
        discovery.clone(),
        identities,
        standard,
        CapturedStandard::Live,
    )
    .map_err(|diagnostic| PackageError {
        diagnostics: vec![diagnostic],
        sources: discovery
            .nodes()
            .iter()
            .flat_map(|node| {
                std::iter::once(Arc::new(node.manifest_source().clone())).chain(
                    node.files()
                        .iter()
                        .map(|file| Arc::new(file.source().clone())),
                )
            })
            .collect(),
    })
}
#[derive(Clone, Copy)]
pub(crate) enum CapturedStandard<'a> {
    Live,
    Graph(&'a CheckedSourceGraph),
    Inputs(&'a [super::immutable::CapturedStandardInput]),
}

pub(super) fn validate_capture(
    discovery: &LocalDiscovery,
    identities: &LocalIdentityGraph,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    if identities.nodes.len() != discovery.nodes().len() || identities.nodes.is_empty() {
        return Err(invalid(
            "Materialization needs the complete captured package graph.",
            at,
        ));
    }
    let mut edges = discovery.edges().iter().peekable();
    for (normalized, captured) in identities.nodes.iter().zip(discovery.nodes()) {
        if normalized.node != captured.id() || normalized.original_input != *captured.input_digest()
        {
            return Err(invalid(
                "The package identities belong to a different original capture.",
                captured.manifest_source().span(0..0).ok(),
            ));
        }
        // Original input digests bind node bytes. Bind the supplied physical
        // routes separately to the complete canonical dependency inventory.
        for expected in normalized.instance.dependencies() {
            let edge = edges
                .next_if(|edge| edge.from() == captured.id())
                .ok_or_else(|| {
                    invalid(
                        "The original capture must retain every identified dependency binding.",
                        captured.manifest_source().span(0..0).ok(),
                    )
                })?;
            let target = identities.nodes.get(edge.to().number() as usize);
            if expected.alias != *edge.alias()
                || target.is_none_or(|target| {
                    target.node != edge.to() || expected.instance != target.instance_digest
                })
            {
                return Err(invalid(
                    "The original dependency route differs from its identified instance binding.",
                    Some(edge.origin().span()),
                ));
            }
        }
        if let Some(edge) = edges.peek().filter(|edge| edge.from() == captured.id()) {
            return Err(invalid(
                "The original capture contains an additional dependency binding.",
                Some(edge.origin().span()),
            ));
        }
    }
    if let Some(edge) = edges.next() {
        return Err(invalid(
            "Each original dependency binding must belong to an identified node.",
            Some(edge.origin().span()),
        ));
    }
    Ok(())
}

pub(super) fn transfer_instances(
    identities: &mut LocalIdentityGraph,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
    admission_error: impl FnOnce(rava_source::package_identity::InputError) -> Diagnostic,
) -> Result<CheckedInstanceGraph, Diagnostic> {
    let root = copy_digest(identities.root(), budget, at)?;
    let inputs = std::mem::take(&mut identities.instances);
    let module_ids = std::mem::take(&mut identities.modules);
    // Transfer retained allocations into the shared reader's admission ledger.
    // Empty Vec headers remain charged to the normalized record.
    let moved = inputs
        .iter()
        .fold(
            inputs.capacity().saturating_mul(size_of::<(
                super::super::external::Digest,
                super::super::external::Instance,
            )>())
                + 66,
            |n, (digest, instance)| {
                n.saturating_add(canonical_string_bytes(digest.as_str()))
                    .saturating_add(instance_storage(instance))
            },
        )
        .saturating_add(module_ids.iter().fold(
            module_ids.capacity().saturating_mul(size_of::<ModuleId>()),
            |n, module| {
                let instance = match &module.owner {
                    ModuleOwner::Local { instance } | ModuleOwner::Published { instance } => {
                        instance
                    }
                    ModuleOwner::Standard { bundle_digest } => bundle_digest,
                };
                n.saturating_add(canonical_string_bytes(instance.as_str()))
                    .saturating_add(canonical_string_bytes(&module.domain))
            },
        ));
    budget.release(moved);
    let instances = CheckedInstanceGraph::admit_with_metadata_limit(
        root,
        inputs,
        module_ids,
        budget.remaining(),
    )
    .map_err(admission_error)?;
    budget.reserve(instances.metadata_bytes(), at)?;
    Ok(instances)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn append_standard(
    requirements: &[String],
    standard: &StandardContext,
    retained_standard: CapturedStandard<'_>,
    physical: &mut Vec<PhysicalModuleSource>,
    modules: &mut Vec<MaterializedModule>,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    if !requirements.is_empty() || matches!(retained_standard, CapturedStandard::Inputs(_)) {
        let before_standard = budget.used();
        let sources = match retained_standard {
            CapturedStandard::Graph(graph) => captured_standard(
                graph
                    .sources()
                    .iter()
                    .filter(|row| row.role() == SourceRole::Standard)
                    .map(|row| {
                        (
                            row.module().domain().expect("Standard domain"),
                            row.relative_path(),
                            row.snapshot(),
                        )
                    }),
                requirements,
                budget,
                at,
            )?,
            CapturedStandard::Inputs(inputs) => captured_standard(
                inputs
                    .iter()
                    .map(|row| (row.domain.as_str(), row.path.as_str(), &row.source)),
                requirements,
                budget,
                at,
            )?,
            CapturedStandard::Live => {
                let library = standard.load(requirements, at)?;
                let mut rows = vector(library.modules.len(), budget, at)?;
                rows.extend(library.modules.into_values());
                rows
            }
        };
        let temporary_standard = budget.used() - before_standard;
        for source in sources {
            let domain = &source.domain;
            let owner = ModuleIdentity::Standard {
                bundle_digest: copy_string(rava_stdlib::BUNDLE_DIGEST, budget, at)?,
                domain: copy_string(domain, budget, at)?,
            };
            let parsed = rava_syntax::parse_recovering(&source.source);
            if !parsed.diagnostics.is_empty()
                || parsed.module.domain.as_deref() != Some(domain.as_str())
            {
                return Err(invalid(
                    "The verified Standard source needs its catalog domain and complete syntax.",
                    source.source.span(0..0).ok(),
                ));
            }
            if parsed.module.imports.len() != source.dependencies.len()
                || parsed
                    .module
                    .imports
                    .iter()
                    .any(|import| !source.dependencies.contains(&import.domain))
            {
                return Err(invalid(
                    "The Standard module imports must match its catalog dependencies.",
                    source.source.span(0..0).ok(),
                ));
            }
            modules.push(MaterializedModule {
                owner: copy_owner(&owner, budget, at)?,
                physical: physical.len(),
                parsed,
            });
            physical.push(PhysicalModuleSource {
                module: owner,
                role: SourceRole::Standard,
                node: None,
                relative_path: copy_string(&source.path, budget, at)?,
                representative: PhysicalSourceId::of(&source.source),
                snapshot: source.source,
            });
        }
        budget.release(temporary_standard);
    }
    Ok(())
}

/// Transfer the canonical buffers directly into the next shared content reader.
/// The returned storage is uncharged here and must be admitted by that reader.
pub(super) fn transfer_contents(
    identities: &mut LocalIdentityGraph,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<Vec<InstanceContent>, Diagnostic> {
    let content_start = budget.used();
    let mut contents = vector(identities.physical_nodes.len(), budget, at)?;
    let mut transferred_bytes = 0usize;
    for (digest, nodes) in &identities.physical_nodes {
        let representative = nodes
            .first()
            .ok_or_else(|| invalid("An instance needs an original source representative.", at))?;
        let normalized = &mut identities.nodes[representative.number() as usize];
        let instance = copy_digest(digest, budget, at)?;
        let canonical_content = std::mem::take(&mut normalized.content_bytes);
        transferred_bytes = transferred_bytes.saturating_add(canonical_content.capacity());
        contents.push(InstanceContent::Local {
            instance,
            canonical_content,
        });
    }
    let content_charge = (budget.used() - content_start).saturating_add(transferred_bytes);
    budget.release(content_charge);
    Ok(contents)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn append_original(
    normalized: &super::NormalizedLocalNode,
    captured: &super::CapturedLocalNode,
    file: &super::CapturedLocalFile,
    domain: &str,
    row: &rava_source::package_identity::ContentModule,
    physical: &mut Vec<PhysicalModuleSource>,
    modules: &mut Vec<MaterializedModule>,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    let owner = ModuleIdentity::Local {
        instance: copy_string(normalized.instance_digest.as_str(), budget, at)?,
        domain: copy_string(domain, budget, at)?,
    };
    if row.path() != file.path().as_str()
        || row.length() != file.length()
        || row.digest() != file.digest()
    {
        return Err(invalid(
            "The source bytes differ from the admitted package content.",
            file.source().span(0..0).ok(),
        ));
    }
    budget.reserve(size_of::<SourceSnapshot>() + 2 * size_of::<usize>(), at)?;
    let snapshot = Arc::new(file.source().clone());
    let original = PhysicalSourceId::of(&snapshot);
    let representative = modules
        .iter()
        .find(|module: &&MaterializedModule| module.owner == owner)
        .map(|module| PhysicalSourceId::of(&physical[module.physical].snapshot));
    let representative = match representative {
        Some(representative) => {
            let previous = physical
                .iter()
                .find(|row| PhysicalSourceId::of(&row.snapshot) == representative)
                .ok_or_else(|| {
                    invalid("An equivalent source needs its direct representative.", at)
                })?;
            if previous.relative_path != file.path().as_str()
                || previous.snapshot.text().as_bytes() != snapshot.text().as_bytes()
            {
                return Err(invalid(
                    "Equivalent module copies must retain equal original bytes.",
                    snapshot.span(0..0).ok(),
                ));
            }
            representative
        }
        None => {
            let mut parsed = rava_syntax::parse_recovering(&snapshot);
            if !parsed.diagnostics.is_empty() {
                // A lexical failure can leave the ordinary Module empty.
                // Keep editor headers/holes on the same original snapshot;
                // ordinary diagnostics and CompleteModule admission remain.
                parsed.module = rava_syntax::parse_for_editor(&snapshot).module;
            }
            if parsed
                .module
                .domain
                .as_deref()
                .is_some_and(|actual| actual != domain)
                || (parsed.diagnostics.is_empty() && parsed.module.domain.is_none())
            {
                return Err(invalid(
                    "The source domain must match its original manifest mapping.",
                    parsed.module.domain_span.or(at),
                ));
            }
            modules.push(MaterializedModule {
                owner: copy_owner(&owner, budget, at)?,
                physical: physical.len(),
                parsed,
            });
            original
        }
    };
    physical.push(PhysicalModuleSource {
        module: owner,
        role: if captured.id().number() == 0 {
            SourceRole::Application
        } else {
            SourceRole::LocalDependency
        },
        node: Some(captured.id()),
        relative_path: copy_string(file.path().as_str(), budget, at)?,
        snapshot,
        representative,
    });
    Ok(())
}

pub(super) fn materialize(
    discovery: Arc<LocalDiscovery>,
    mut identities: LocalIdentityGraph,
    standard: &StandardContext,
    retained_standard: CapturedStandard<'_>,
) -> Result<CheckedSourceGraph, Diagnostic> {
    let at = discovery
        .nodes()
        .first()
        .and_then(|node| node.manifest_source().span(0..0).ok());
    validate_capture(&discovery, &identities, at)?;
    let mut budget = LocalMetadataBudget::from_retained(identities.metadata_bytes, at)?;
    budget.reserve(size_of::<CheckedSourceGraph>(), at)?;
    let instances = transfer_instances(&mut identities, &mut budget, at, |_| {
        invalid("The captured instance graph failed shared admission.", at)
    })?;
    let contents = transfer_contents(&mut identities, &mut budget, at)?;
    let content = CheckedContentGraph::admit_with_metadata_limit(
        &instances,
        contents,
        budget
            .remaining()
            .saturating_add(instances.metadata_bytes()),
    )
    .map_err(|_| {
        invalid(
            "The captured content preimages failed shared admission.",
            at,
        )
    })?;
    budget.reserve(content.metadata_bytes(), at)?;
    let physical_count = discovery
        .nodes()
        .iter()
        .try_fold(0usize, |n, node| n.checked_add(node.files().len()))
        .ok_or_else(|| invalid("The physical module count exceeds its admitted bound.", at))?;
    let mut physical = vector::<PhysicalModuleSource>(
        physical_count + crate::standard::MAX_MODULES,
        &mut budget,
        at,
    )?;
    let mut modules = vector::<MaterializedModule>(
        instances.modules().len() + crate::standard::MAX_MODULES,
        &mut budget,
        at,
    )?;
    for (normalized, captured) in identities.nodes.iter().zip(discovery.nodes()) {
        for file in captured.files() {
            let domain = captured
                .manifest()
                .modules
                .iter()
                .find(|(_, path)| *path == file.path().as_str())
                .map(|(domain, _)| domain)
                .ok_or_else(|| {
                    invalid(
                        "The original source must retain its manifest module mapping.",
                        at,
                    )
                })?;
            let row = content.modules().iter().find(|row| row.module().domain == *domain && matches!(&row.module().owner, ModuleOwner::Local {instance} if instance == &normalized.instance_digest))
                .ok_or_else(|| invalid("The source module is absent from its admitted content.", at))?;
            append_original(
                normalized,
                captured,
                file,
                domain,
                row,
                &mut physical,
                &mut modules,
                &mut budget,
                at,
            )?;
        }
    }
    append_standard(
        &identities.standard_requirements,
        standard,
        retained_standard,
        &mut physical,
        &mut modules,
        &mut budget,
        at,
    )?;
    modules.sort_unstable_by(|a, b| a.owner.cmp(&b.owner));
    let mut physical_index = vector(physical.len(), &mut budget, at)?;
    physical_index.extend(0..physical.len());
    physical_index.sort_unstable_by_key(|&i| PhysicalSourceId::of(&physical[i].snapshot));
    if physical_index.windows(2).any(|pair| {
        PhysicalSourceId::of(&physical[pair[0]].snapshot)
            == PhysicalSourceId::of(&physical[pair[1]].snapshot)
    }) {
        return Err(invalid(
            "Every physical source needs its own original snapshot identity.",
            at,
        ));
    }
    let mut graph = CheckedSourceGraph {
        discovery,
        normalized: identities,
        instances,
        content: SourceContent(Content::Ordinary(content)),
        physical,
        physical_index,
        modules,
        imports: Vec::new(),
        metadata_bytes: budget.used(),
    };
    graph.imports = check_imports(&graph, &mut budget)?;
    graph.metadata_bytes = budget.used();
    Ok(graph)
}

/// Recompute the semantic graph after one original-source edit.
pub(crate) fn replay_source(
    graph: &CheckedSourceGraph,
    original: &rava_source::SourceSnapshot,
    replacement: &rava_source::SourceSnapshot,
    standard: &StandardContext,
) -> Result<crate::package::Package, Diagnostic> {
    let discovery = Arc::new(super::snapshots::replace_source(
        graph.discovery(),
        original,
        replacement,
        graph.metadata_bytes(),
    )?);
    let context = super::LocalIdentityContext::new(
        rava_stdlib::LANGUAGE_PROFILE,
        crate::package::external::Digest::parse(rava_stdlib::BUNDLE_DIGEST).map_err(|_| {
            invalid(
                "The compiled Standard identity is invalid.",
                original.span(0..0).ok(),
            )
        })?,
    )
    .map_err(|_| invalid("The compiler profile is invalid.", original.span(0..0).ok()))?;
    let identities = super::identify_local(&discovery, &context).map_err(|errors| {
        errors.into_iter().next().unwrap_or_else(|| {
            invalid(
                "The captured graph could not be identified.",
                original.span(0..0).ok(),
            )
        })
    })?;
    materialize(
        discovery,
        identities,
        standard,
        CapturedStandard::Graph(graph),
    )?
    .into_package(standard)
}

pub(super) fn captured_standard<'a>(
    inputs: impl Clone + Iterator<Item = (&'a str, &'a str, &'a Arc<SourceSnapshot>)>,
    selected: &[String],
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<Vec<crate::standard::StandardSource>, Diagnostic> {
    // The static catalog bounds all closure names and tree headers before collection.
    let closure_charge = rava_stdlib::CATALOG_BYTES
        .len()
        .saturating_mul(4)
        .saturating_add(crate::standard::MAX_MODULES * 256);
    budget.reserve(closure_charge, at)?;
    let closure = crate::standard::captured_closure(selected)?;
    let available = inputs.clone().count();
    if available != closure.len() {
        return Err(invalid(
            "The retained Standard sources differ from the selected complete closure.",
            at,
        ));
    }
    let mut rows = vector(closure.len(), budget, at)?;
    for domain in &closure {
        let (_, path, source) = inputs
            .clone()
            .find(|(name, _, _)| *name == domain.as_str())
            .ok_or_else(|| invalid("A selected Standard source is absent from the capture.", at))?;
        if !crate::standard::admits_captured(domain, path, source.text().as_bytes()) {
            return Err(invalid(
                "The retained Standard source differs from this compiler's catalog.",
                source.span(0..0).ok(),
            ));
        }
        let entry = crate::standard::captured_entry(domain).ok_or_else(|| {
            invalid(
                "The Standard declaration is absent from the compiled catalog.",
                at,
            )
        })?;
        let mut dependencies = vector(entry.dependencies.len(), budget, at)?;
        for dependency in &entry.dependencies {
            dependencies.push(copy_string(dependency, budget, at)?);
        }
        rows.push(crate::standard::StandardSource {
            domain: copy_string(domain, budget, at)?,
            path: copy_string(path, budget, at)?,
            source_digest: copy_string(&entry.sha256, budget, at)?,
            dependencies,
            source: source.clone(),
        });
    }
    drop(closure);
    budget.release(closure_charge);
    Ok(rows)
}

#[cfg(test)]
mod immutable_standard_tests {
    use super::super::snapshots::{SnapshotNodeInput, admit_snapshots};
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
        SourceStore::default()
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
    }

    #[test]
    fn replay_uses_captured_standard_after_removal_and_rejects_changed_bytes() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        struct Bundle(std::path::PathBuf);
        impl Drop for Bundle {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let bundle = Bundle(std::env::temp_dir().join(format!(
            "rava-immutable-standard-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        rava_stdlib::write_payload(&bundle.0).unwrap();
        let standard = StandardContext::from_root(&bundle.0);
        let text = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é\")\n";
        let original = source("/unavailable/main.rava", text);
        let discovery = Arc::new(admit_snapshots(vec![SnapshotNodeInput {
            manifest: source("/unavailable/rava.toml", "[project]\nname='captured standard'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n[standard]\nmodules=['Rava.String']\n").as_ref().clone(),
            files: vec![("main.rava".into(), original.as_ref().clone())],
            local_edges: vec![],
        }], 0).unwrap());
        let context = super::super::LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            crate::package::external::Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap();
        let identities = super::super::identify_local(&discovery, &context).unwrap();
        let mut graph = materialize_local(discovery, identities, &standard).unwrap();
        std::fs::remove_dir_all(&bundle.0).unwrap();
        let replacement = source(original.name(), &text.replace("é", "é🌱"));
        let trial = replay_source(&graph, &original, &replacement, &standard).unwrap();
        let compiled = trial.compile(None).unwrap();
        assert_eq!(
            rava_reference::execute(&compiled, Default::default())
                .unwrap()
                .output,
            "2\n"
        );
        let retained = graph
            .physical
            .iter_mut()
            .find(|row| row.role == SourceRole::Standard)
            .unwrap();
        retained.snapshot = source(
            retained.snapshot.name(),
            &(retained.snapshot.text().to_owned() + "\n# changed\n"),
        );
        assert!(replay_source(&graph, &original, &replacement, &standard).is_err());
    }
}
