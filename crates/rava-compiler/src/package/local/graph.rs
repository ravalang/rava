//! Leaf-first local content identities over the complete captured graph.
use super::{
    identity::{
        Envelope, IdentityFiles, Record, Writer, admitted_hash, canonical, copy_digest,
        copy_string, invalid, preflight, push, reserve_next, storage, vector,
    },
    inputs::{
        CapturedLocalNode, LocalDiscovery, LocalMetadataBudget, LocalNode, canonical_string_bytes,
    },
};
use crate::package::{
    diagnostics as d,
    external::{
        Digest, InputError, Instance, InstanceDependency, MAX_DEPTH, MAX_INSTANCES, MAX_MODULES,
        ModuleId, ModuleOwner, SemanticContext,
    },
};
use rava_source::{Diagnostic, Span, canonical::Error};
use std::mem::size_of;

#[derive(Clone, Debug)]
pub struct LocalIdentityContext {
    language_profile: String,
    expected_standard_bundle_digest: Digest,
}
impl LocalIdentityContext {
    pub fn new(
        language_profile: &str,
        expected_standard_bundle_digest: Digest,
    ) -> Result<Self, InputError> {
        if language_profile.is_empty() || language_profile.len() > 4096 {
            return Err(InputError("invalid language profile"));
        }
        Ok(Self {
            language_profile: language_profile.into(),
            expected_standard_bundle_digest,
        })
    }
}

#[derive(Debug)]
pub struct NormalizedLocalNode {
    pub(super) node: LocalNode,
    pub(super) original_input: Digest,
    pub(super) manifest_bytes: Vec<u8>,
    pub(super) manifest_digest: Digest,
    pub(super) content_bytes: Vec<u8>,
    pub(super) content_digest: Digest,
    pub(super) instance: Instance,
    pub(super) instance_digest: Digest,
}
impl NormalizedLocalNode {
    pub fn node(&self) -> LocalNode {
        self.node
    }
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest_bytes
    }
    pub fn manifest_digest(&self) -> &Digest {
        &self.manifest_digest
    }
    pub fn content_bytes(&self) -> &[u8] {
        &self.content_bytes
    }
    pub fn content_digest(&self) -> &Digest {
        &self.content_digest
    }
    pub fn instance(&self) -> &Instance {
        &self.instance
    }
    pub fn instance_digest(&self) -> &Digest {
        &self.instance_digest
    }
}

#[derive(Debug)]
pub struct LocalIdentityGraph {
    pub(super) nodes: Vec<NormalizedLocalNode>,
    pub(super) instances: Vec<(Digest, Instance)>,
    pub(super) physical_nodes: Vec<(Digest, Vec<LocalNode>)>,
    pub(super) modules: Vec<ModuleId>,
    pub(super) semantic_context: SemanticContext,
    pub(super) standard_requirements: Vec<String>,
    pub(super) metadata_bytes: usize,
}
impl LocalIdentityGraph {
    pub fn nodes(&self) -> &[NormalizedLocalNode] {
        &self.nodes
    }
    pub fn instances(&self) -> &[(Digest, Instance)] {
        &self.instances
    }
    pub fn physical_groups(&self) -> &[(Digest, Vec<LocalNode>)] {
        &self.physical_nodes
    }
    pub fn physical_nodes(&self, instance: &Digest) -> Option<&[LocalNode]> {
        self.physical_nodes
            .binary_search_by(|(key, _)| key.cmp(instance))
            .ok()
            .map(|index| self.physical_nodes[index].1.as_slice())
    }
    pub fn instance(&self, digest: &Digest) -> Option<&Instance> {
        self.instances
            .binary_search_by(|(key, _)| key.cmp(digest))
            .ok()
            .map(|index| &self.instances[index].1)
    }
    pub fn modules(&self) -> &[ModuleId] {
        &self.modules
    }
    pub fn semantic_context(&self) -> &SemanticContext {
        &self.semantic_context
    }
    pub fn standard_requirements(&self) -> &[String] {
        &self.standard_requirements
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn root(&self) -> &Digest {
        &self.nodes[0].instance_digest
    }
}

pub fn identify_local(
    discovery: &LocalDiscovery,
    context: &LocalIdentityContext,
) -> Result<LocalIdentityGraph, Vec<Diagnostic>> {
    identify(discovery, context).map_err(|diagnostic| vec![diagnostic])
}

/// Capture stores edges by owner and then alias. Index that existing storage in
/// one pass, retaining one offset per node and an exclusive final offset.
pub(super) fn edge_offsets<'a>(
    count: usize,
    edges: impl Iterator<Item = &'a super::CapturedLocalEdge>,
    budget: &mut LocalMetadataBudget,
    anchor: Option<Span>,
) -> Result<Vec<usize>, Diagnostic> {
    let mut offsets = vector(count + 1, budget, anchor)?;
    let mut previous: Option<&super::CapturedLocalEdge> = None;
    let mut length = 0;
    for edge in edges {
        let owner = edge.from().number() as usize;
        if owner >= count || edge.to().number() as usize >= count {
            return Err(invalid(
                "A local dependency needs its captured owner and child manifests.",
                Some(edge.origin().span()),
            ));
        }
        if previous.is_some_and(|previous| {
            (previous.from(), previous.alias()) >= (edge.from(), edge.alias())
        }) {
            return Err(invalid(
                "Captured local dependencies must retain owner and alias order.",
                Some(edge.origin().span()),
            ));
        }
        while offsets.len() <= owner {
            offsets.push(length);
        }
        previous = Some(edge);
        length += 1;
    }
    while offsets.len() <= count {
        offsets.push(length);
    }
    Ok(offsets)
}

fn identify(
    discovery: &LocalDiscovery,
    context: &LocalIdentityContext,
) -> Result<LocalIdentityGraph, Diagnostic> {
    let root = discovery
        .nodes()
        .first()
        .ok_or_else(|| invalid("The captured graph needs an application root.", None))?;
    let anchor = origin(root);
    let mut budget = LocalMetadataBudget::from_retained(discovery.metadata_bytes(), anchor)?;
    budget.reserve(size_of::<LocalIdentityGraph>(), anchor)?;
    let scratch_start = budget.used();
    let count = discovery.nodes().len();
    let edges = discovery.edges();
    let offsets = edge_offsets(count, edges.iter(), &mut budget, anchor)?;
    #[derive(Clone, Copy)]
    enum State {
        Unvisited,
        Active,
        Complete { height: usize },
    }
    let mut states = vector(count, &mut budget, anchor)?;
    states.resize(count, State::Unvisited);
    let mut order = vector(count, &mut budget, anchor)?;
    fn visit(
        index: usize,
        depth: usize,
        offsets: &[usize],
        edges: &[super::CapturedLocalEdge],
        states: &mut [State],
        order: &mut Vec<usize>,
        anchor: Option<Span>,
    ) -> Result<usize, Diagnostic> {
        let observed = match states[index] {
            State::Complete { height } => depth + height - 1,
            _ => depth,
        };
        if observed > MAX_DEPTH {
            return Err(d::limit(
                "local dependency depth",
                MAX_DEPTH as u64,
                observed as u64,
                anchor,
            ));
        }
        match states[index] {
            State::Complete { height } => return Ok(height),
            State::Active => return Err(invalid("These local dependencies form a cycle.", anchor)),
            State::Unvisited => {}
        }
        states[index] = State::Active;
        let mut height = 1;
        for edge in &edges[offsets[index]..offsets[index + 1]] {
            let child_height = visit(
                edge.to().number() as usize,
                depth + 1,
                offsets,
                edges,
                states,
                order,
                Some(edge.origin().span()),
            )?;
            height = height.max(child_height + 1);
        }
        states[index] = State::Complete { height };
        order.push(index);
        Ok(height)
    }
    visit(0, 1, &offsets, edges, &mut states, &mut order, anchor)?;
    if order.len() != count {
        return Err(invalid(
            "Every captured package must be reachable from the application root.",
            anchor,
        ));
    }
    let mut indices = vector(count, &mut budget, anchor)?;
    indices.resize(count, usize::MAX);
    let standard_count = discovery
        .nodes()
        .iter()
        .map(|node| node.manifest().standard.len())
        .sum();
    let mut standard = vector(standard_count, &mut budget, anchor)?;
    standard.extend(
        discovery
            .nodes()
            .iter()
            .flat_map(|node| node.manifest().standard.iter().map(String::as_str)),
    );
    standard.sort_unstable();
    standard.dedup();
    let scratch = budget.used() - scratch_start;

    preflight(
        standard
            .iter()
            .fold(storage::<String>(standard.len()), |total, name| {
                total.saturating_add(canonical_string_bytes(name))
            }),
        &mut budget,
        anchor,
    )?;
    let mut standard_requirements = vector(standard.len(), &mut budget, anchor)?;
    for name in &standard {
        standard_requirements.push(copy_string(name, &mut budget, anchor)?);
    }
    preflight(
        canonical_string_bytes(&context.language_profile).saturating_add(if standard.is_empty() {
            0
        } else {
            canonical_string_bytes(context.expected_standard_bundle_digest.as_str())
        }),
        &mut budget,
        anchor,
    )?;
    let semantic_context = SemanticContext {
        language_profile: copy_string(&context.language_profile, &mut budget, anchor)?,
        standard_bundle_digest: if standard.is_empty() {
            None
        } else {
            Some(copy_digest(
                &context.expected_standard_bundle_digest,
                &mut budget,
                anchor,
            )?)
        },
    };
    let mut normalized: Vec<NormalizedLocalNode> = vector(count, &mut budget, anchor)?;
    let mut instances: Vec<(Digest, Instance)> = vector(0, &mut budget, anchor)?;
    let mut physical_nodes: Vec<(Digest, Vec<LocalNode>)> = vector(0, &mut budget, anchor)?;
    let mut modules: Vec<(Vec<u8>, ModuleId)> = vector(0, &mut budget, anchor)?;
    let mut source_count = 0usize;
    for &index in &order {
        let node = &discovery.nodes()[index];
        let children = &edges[offsets[index]..offsets[index + 1]];
        let before = budget.used();
        preflight(
            children.iter().fold(
                storage::<InstanceDependency>(children.len()),
                |total, edge| {
                    total
                        .saturating_add(canonical_string_bytes(edge.alias().as_str()))
                        .saturating_add(canonical_string_bytes(
                            normalized[indices[edge.to().number() as usize]]
                                .instance_digest
                                .as_str(),
                        ))
                },
            ),
            &mut budget,
            origin(node),
        )?;
        let mut dependencies = vector(children.len(), &mut budget, origin(node))?;
        for edge in children {
            let child = &normalized[indices[edge.to().number() as usize]];
            dependencies.push(copy_dependency(
                edge.alias().as_str(),
                &child.instance_digest,
                &mut budget,
                origin(node),
            )?);
        }
        let dependency_storage = budget.used() - before;
        let result = normalize(node, &dependencies, &semantic_context, &mut budget);
        drop(dependencies);
        budget.release(dependency_storage);
        let current = result?;
        match instances.binary_search_by(|(key, _)| key.cmp(&current.instance_digest)) {
            Ok(_) => {}
            Err(slot) => {
                if instances.len() == MAX_INSTANCES {
                    return Err(d::limit(
                        "selected package instances",
                        MAX_INSTANCES as u64,
                        (instances.len() + 1) as u64,
                        origin(node),
                    ));
                }
                // Grow before copying the owned entry; a failed growth leaves no
                // newly cloned fields outside the metadata ledger.
                reserve_next(&mut instances, &mut budget, origin(node))?;
                preflight(
                    canonical_string_bytes(current.instance_digest.as_str())
                        .saturating_add(instance_storage(&current.instance)),
                    &mut budget,
                    origin(node),
                )?;
                let key = copy_digest(&current.instance_digest, &mut budget, origin(node))?;
                let value = copy_instance(&current.instance, &mut budget, origin(node))?;
                push(&mut instances, (key, value), &mut budget, origin(node))?;
                instances[slot..].rotate_right(1);
                for domain in node.manifest().modules.keys() {
                    if modules.len() == MAX_MODULES {
                        return Err(d::limit(
                            "selected nonstandard modules",
                            MAX_MODULES as u64,
                            (modules.len() + 1) as u64,
                            origin(node),
                        ));
                    }
                    reserve_next(&mut modules, &mut budget, origin(node))?;
                    let bytes = canonical(
                        &ModuleRecord {
                            domain,
                            instance: &current.instance_digest,
                        },
                        &mut budget,
                        origin(node),
                    )?;
                    preflight(
                        canonical_string_bytes(current.instance_digest.as_str())
                            .saturating_add(canonical_string_bytes(domain)),
                        &mut budget,
                        origin(node),
                    )?;
                    let module = ModuleId {
                        owner: ModuleOwner::Local {
                            instance: copy_digest(
                                &current.instance_digest,
                                &mut budget,
                                origin(node),
                            )?,
                        },
                        domain: copy_string(domain, &mut budget, origin(node))?,
                    };
                    push(&mut modules, (bytes, module), &mut budget, origin(node))?;
                }
                source_count = source_count.saturating_add(node.files().len());
                if source_count > MAX_MODULES {
                    return Err(d::limit(
                        "complete nonstandard source files",
                        MAX_MODULES as u64,
                        source_count as u64,
                        origin(node),
                    ));
                }
            }
        }
        let slot =
            match physical_nodes.binary_search_by(|(key, _)| key.cmp(&current.instance_digest)) {
                Ok(slot) => slot,
                Err(slot) => {
                    reserve_next(&mut physical_nodes, &mut budget, origin(node))?;
                    preflight(
                        canonical_string_bytes(current.instance_digest.as_str())
                            .saturating_add(storage::<LocalNode>(0)),
                        &mut budget,
                        origin(node),
                    )?;
                    let key = copy_digest(&current.instance_digest, &mut budget, origin(node))?;
                    let values = vector(0, &mut budget, origin(node))?;
                    push(
                        &mut physical_nodes,
                        (key, values),
                        &mut budget,
                        origin(node),
                    )?;
                    physical_nodes[slot..].rotate_right(1);
                    slot
                }
            };
        push(
            &mut physical_nodes[slot].1,
            node.id(),
            &mut budget,
            origin(node),
        )?;
        indices[index] = normalized.len();
        normalized.push(current);
    }
    for (_, nodes) in &mut physical_nodes {
        nodes.sort_unstable();
    }
    normalized.sort_unstable_by_key(|node| node.node);
    modules.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    let mut final_modules = vector(modules.len(), &mut budget, anchor)?;
    let module_scratch = storage::<(Vec<u8>, ModuleId)>(modules.capacity());
    for (bytes, module) in modules {
        let encoded_storage = storage::<u8>(bytes.capacity());
        drop(bytes);
        budget.release(encoded_storage);
        final_modules.push(module);
    }
    budget.release(module_scratch);
    drop((offsets, states, order, indices, standard));
    budget.release(scratch);
    Ok(LocalIdentityGraph {
        nodes: normalized,
        instances,
        physical_nodes,
        modules: final_modules,
        semantic_context,
        standard_requirements,
        metadata_bytes: budget.used(),
    })
}

fn origin(node: &CapturedLocalNode) -> Option<Span> {
    node.manifest_source().span(0..0).ok()
}

fn copy_dependency(
    alias: &str,
    digest: &Digest,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<InstanceDependency, Diagnostic> {
    preflight(
        canonical_string_bytes(alias).saturating_add(canonical_string_bytes(digest.as_str())),
        budget,
        origin,
    )?;
    Ok(InstanceDependency {
        alias: crate::package::external::Alias::try_from(copy_string(alias, budget, origin)?)
            .map_err(|_| invalid("The retained dependency alias must be valid.", origin))?,
        instance: copy_digest(digest, budget, origin)?,
    })
}
fn copy_context(
    context: &SemanticContext,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<SemanticContext, Diagnostic> {
    preflight(context_storage(context), budget, origin)?;
    Ok(SemanticContext {
        language_profile: copy_string(&context.language_profile, budget, origin)?,
        standard_bundle_digest: context
            .standard_bundle_digest
            .as_ref()
            .map(|digest| copy_digest(digest, budget, origin))
            .transpose()?,
    })
}
fn context_storage(context: &SemanticContext) -> usize {
    canonical_string_bytes(&context.language_profile).saturating_add(
        context
            .standard_bundle_digest
            .as_ref()
            .map_or(0, |digest| canonical_string_bytes(digest.as_str())),
    )
}
fn local_instance_storage(
    content: &Digest,
    context: &SemanticContext,
    dependencies: &[InstanceDependency],
) -> usize {
    dependencies.iter().fold(
        storage::<InstanceDependency>(dependencies.len())
            .saturating_add(canonical_string_bytes(content.as_str()))
            .saturating_add(context_storage(context)),
        |total, dependency| {
            total
                .saturating_add(canonical_string_bytes(dependency.alias.as_str()))
                .saturating_add(canonical_string_bytes(dependency.instance.as_str()))
        },
    )
}
pub(super) fn instance_storage(instance: &Instance) -> usize {
    match instance {
        Instance::Local {
            local_content_digest,
            semantic_context,
            dependencies,
        } => local_instance_storage(local_content_digest, semantic_context, dependencies),
        Instance::Published { .. } => usize::MAX,
    }
}
fn copy_instance(
    instance: &Instance,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<Instance, Diagnostic> {
    let Instance::Local {
        local_content_digest,
        semantic_context,
        dependencies,
    } = instance
    else {
        return Err(invalid(
            "A captured local node needs a local instance.",
            origin,
        ));
    };
    preflight(instance_storage(instance), budget, origin)?;
    let mut copied = vector(dependencies.len(), budget, origin)?;
    for dependency in dependencies {
        copied.push(copy_dependency(
            dependency.alias.as_str(),
            &dependency.instance,
            budget,
            origin,
        )?);
    }
    Ok(Instance::Local {
        local_content_digest: copy_digest(local_content_digest, budget, origin)?,
        semantic_context: copy_context(semantic_context, budget, origin)?,
        dependencies: copied,
    })
}

struct ContextRecord<'a>(&'a SemanticContext);
impl Record for ContextRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("language_profile", &self.0.language_profile),
            (
                "standard_bundle_digest",
                &self.0.standard_bundle_digest.as_ref().map(Digest::as_str),
            ),
        ])
    }
}
struct DependencyRecord<'a> {
    value: &'a InstanceDependency,
    kind: bool,
}
impl Record for DependencyRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        if self.kind {
            writer.object(&[
                ("alias", &self.value.alias.as_str()),
                ("instance", &self.value.instance.as_str()),
                ("kind", &"local"),
            ])
        } else {
            writer.object(&[
                ("alias", &self.value.alias.as_str()),
                ("instance", &self.value.instance.as_str()),
            ])
        }
    }
}
struct Dependencies<'a> {
    values: &'a [InstanceDependency],
    kind: bool,
}
impl Record for Dependencies<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self.values.iter().map(|value| DependencyRecord {
            value,
            kind: self.kind,
        }))
    }
}
struct ModuleRecord<'a> {
    domain: &'a str,
    instance: &'a Digest,
}
impl Record for ModuleRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        struct Owner<'a>(&'a Digest);
        impl Record for Owner<'_> {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                writer.object(&[("instance", &self.0.as_str()), ("kind", &"local")])
            }
        }
        writer.object(&[("domain", &self.domain), ("owner", &Owner(self.instance))])
    }
}
struct InstanceRecord<'a> {
    content: &'a Digest,
    context: &'a SemanticContext,
    dependencies: &'a [InstanceDependency],
}
impl Record for InstanceRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            (
                "dependencies",
                &Dependencies {
                    values: self.dependencies,
                    kind: false,
                },
            ),
            ("kind", &"local"),
            ("local_content_digest", &self.content.as_str()),
            ("semantic_context", &ContextRecord(self.context)),
        ])
    }
}

fn normalize(
    node: &CapturedLocalNode,
    dependencies: &[InstanceDependency],
    context: &SemanticContext,
    budget: &mut LocalMetadataBudget,
) -> Result<NormalizedLocalNode, Diagnostic> {
    struct Project<'a> {
        language: &'a str,
        unicode: &'a str,
        markdown: &'a str,
    }
    impl Record for Project<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[
                ("language", &self.language),
                ("markdown", &self.markdown),
                ("unicode", &self.unicode),
            ])
        }
    }
    struct Package<'a> {
        name: &'a str,
        version: &'a str,
        exports: &'a [&'a str],
    }
    impl Record for Package<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[
                ("exports", &self.exports),
                ("name", &self.name),
                ("version", &self.version),
            ])
        }
    }
    struct Modules<'a>(&'a std::collections::BTreeMap<String, String>);
    impl Record for Modules<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            struct Module<'a>(&'a str, &'a str);
            impl Record for Module<'_> {
                fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                    writer.object(&[("domain", &self.0), ("path", &self.1)])
                }
            }
            writer.array(self.0.iter().map(|(domain, path)| Module(domain, path)))
        }
    }
    /// Design 61's `[native]` table, normalized with both lists sorted.
    struct Native<'a> {
        declarations: Vec<&'a str>,
        inputs: Vec<&'a str>,
    }
    impl Record for Native<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[
                ("declarations", &self.declarations.as_slice()),
                ("inputs", &self.inputs.as_slice()),
            ])
        }
    }
    struct Manifest<'a> {
        build: Option<super::configured_capture::records::Build<'a>>,
        project: Project<'a>,
        package: Option<Package<'a>>,
        modules: Modules<'a>,
        native: Option<Native<'a>>,
        standard: &'a [&'a str],
        dependencies: &'a [InstanceDependency],
    }
    impl Record for Manifest<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[
                ("build", &self.build),
                (
                    "dependencies",
                    &Dependencies {
                        values: self.dependencies,
                        kind: true,
                    },
                ),
                ("modules", &self.modules),
                ("native", &self.native),
                ("package", &self.package),
                ("project", &self.project),
                ("standard", &self.standard),
            ])
        }
    }
    struct Content<'a, 'b> {
        manifest: &'b Manifest<'a>,
        files: IdentityFiles<'a>,
    }
    impl Record for Content<'_, '_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[("files", &self.files), ("manifest", &self.manifest)])
        }
    }
    let manifest = node.manifest();
    let profile = |section: &str, name: &str| {
        manifest
            .data
            .get(section)
            .and_then(|p| p.get(name))
            .and_then(toml::Value::as_str)
            .ok_or_else(|| {
                invalid(
                    "A local manifest is missing its validated profile or version.",
                    origin(node),
                )
            })
    };
    let before = budget.used();
    let mut exports = vector(
        manifest
            .package
            .as_ref()
            .map_or(0, |package| package.exports.len()),
        budget,
        origin(node),
    )?;
    if let Some(package) = &manifest.package {
        exports.extend(package.exports.iter().map(String::as_str));
    }
    exports.sort_unstable();
    let mut standard = vector(manifest.standard.len(), budget, origin(node))?;
    standard.extend(manifest.standard.iter().map(String::as_str));
    standard.sort_unstable();
    let build = node
        .manifest
        .build_manifest()
        .and_then(|manifest| manifest.build())
        .map(|build| {
            super::configured_capture::records::Build::prepare(build, budget, origin(node))
        })
        .transpose()?;
    let native = match &manifest.native {
        None => None,
        Some(table) => {
            let mut declarations = vector(table.declarations.len(), budget, origin(node))?;
            declarations.extend(table.declarations.iter().map(String::as_str));
            declarations.sort_unstable();
            let mut inputs = vector(table.inputs.len(), budget, origin(node))?;
            inputs.extend(table.inputs.iter().map(String::as_str));
            inputs.sort_unstable();
            Some(Native {
                declarations,
                inputs,
            })
        }
    };
    let scratch = budget.used() - before;
    let value = Manifest {
        build,
        project: Project {
            language: profile("project", "language")?,
            unicode: profile("project", "unicode")?,
            markdown: profile("project", "markdown")?,
        },
        package: manifest
            .package
            .as_ref()
            .map(|package| {
                Ok::<_, Diagnostic>(Package {
                    name: package.name.as_str(),
                    version: profile("package", "version")?,
                    exports: &exports,
                })
            })
            .transpose()?,
        modules: Modules(&manifest.modules),
        native,
        standard: &standard,
        dependencies,
    };
    let manifest_bytes = canonical(
        &Envelope::new("rava.local-manifest", &value),
        budget,
        origin(node),
    )?;
    let manifest_digest = admitted_hash(&manifest_bytes, budget, origin(node))?;
    let content_bytes = canonical(
        &Envelope::new(
            "rava.local-content",
            Content {
                manifest: &value,
                files: IdentityFiles {
                    modules: node.files(),
                    native: node.native(),
                },
            },
        ),
        budget,
        origin(node),
    )?;
    let content_digest = admitted_hash(&content_bytes, budget, origin(node))?;
    let bytes = canonical(
        &Envelope::new(
            "rava.package-instance",
            InstanceRecord {
                content: &content_digest,
                context,
                dependencies,
            },
        ),
        budget,
        origin(node),
    )?;
    let instance_digest = admitted_hash(&bytes, budget, origin(node))?;
    let encoded_storage = storage::<u8>(bytes.capacity());
    drop(bytes);
    budget.release(encoded_storage);
    preflight(
        local_instance_storage(&content_digest, context, dependencies),
        budget,
        origin(node),
    )?;
    let mut copied_dependencies = vector(dependencies.len(), budget, origin(node))?;
    for dependency in dependencies {
        copied_dependencies.push(copy_dependency(
            dependency.alias.as_str(),
            &dependency.instance,
            budget,
            origin(node),
        )?);
    }
    let instance = Instance::Local {
        local_content_digest: copy_digest(&content_digest, budget, origin(node))?,
        semantic_context: copy_context(context, budget, origin(node))?,
        dependencies: copied_dependencies,
    };
    drop(value);
    drop((exports, standard));
    budget.release(scratch);
    Ok(NormalizedLocalNode {
        node: node.id(),
        original_input: copy_digest(node.input_digest(), budget, origin(node))?,
        manifest_bytes,
        manifest_digest,
        content_bytes,
        content_digest,
        instance,
        instance_digest,
    })
}
