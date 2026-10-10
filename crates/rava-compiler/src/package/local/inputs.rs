//! Shared immutable records for local physical capture and pure content identity.
use super::{captured_manifest::CapturedManifest, diagnostics as d};
use crate::package::{
    external::{Alias, Digest, MAX_EDGES, MAX_METADATA_BYTES, SourceOrigin},
    manifest::Manifest,
};
use rava_host::source_files::SourceDirectory;
use rava_source::{Diagnostic, SourceSnapshot, Span};
use std::{
    fs::{File, Metadata},
    path::PathBuf,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct LocalNode(pub(super) u32);
impl LocalNode {
    pub fn number(self) -> u32 {
        self.0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalRole {
    Application,
    Dependency,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RelativeInputPath(String);
impl RelativeInputPath {
    pub(super) fn validate(
        text: &str,
        source: &SourceSnapshot,
        span: Option<Span>,
    ) -> Result<(), Diagnostic> {
        if text.is_empty()
            || text.contains(['\\', '\0'])
            || text.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(d::input(
                Some(source),
                span,
                "admit a local source path",
                "Each source path must contain ordinary relative POSIX components.",
            ));
        }
        Ok(())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// A path already checked with `validate`.
    pub(super) fn checked(text: String) -> Self {
        Self(text)
    }
}

#[derive(Debug)]
pub struct CapturedLocalFile {
    pub(super) path: RelativeInputPath,
    pub(super) source: SourceSnapshot,
    pub(super) length: u64,
    pub(super) digest: Digest,
    pub(super) physical: Option<PhysicalFile>,
}
impl CapturedLocalFile {
    pub fn path(&self) -> &RelativeInputPath {
        &self.path
    }
    pub fn source(&self) -> &SourceSnapshot {
        &self.source
    }
    pub fn length(&self) -> u64 {
        self.length
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
}

/// One declared native input (Design 61 `[native].inputs`): its contained
/// path, length and SHA-256. Native inputs are bytes, not Rava sources; they
/// join the package's content identity beside its mapped modules.
#[derive(Debug)]
pub struct CapturedNativeFile {
    pub(super) path: RelativeInputPath,
    pub(super) length: u64,
    pub(super) digest: Digest,
    pub(super) physical: Option<PhysicalFile>,
    /// A declaration's original JSON, captured with its digest so every
    /// diagnostic about it points at these bytes (Design 61 section 2).
    pub(super) source: Option<SourceSnapshot>,
}
impl CapturedNativeFile {
    pub fn source(&self) -> Option<&SourceSnapshot> {
        self.source.as_ref()
    }
    pub fn path(&self) -> &RelativeInputPath {
        &self.path
    }
    pub fn length(&self) -> u64 {
        self.length
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
}

#[derive(Debug)]
pub struct CapturedLocalNode {
    pub(super) id: LocalNode,
    pub(super) role: LocalRole,
    pub(super) manifest: CapturedManifest,
    pub(super) manifest_source: SourceSnapshot,
    pub(super) files: Vec<CapturedLocalFile>,
    pub(super) native: Vec<CapturedNativeFile>,
    pub(super) input_digest: Digest,
    pub(super) physical: Option<PhysicalNode>,
}
impl CapturedLocalNode {
    pub fn id(&self) -> LocalNode {
        self.id
    }
    pub fn role(&self) -> LocalRole {
        self.role
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn manifest_source(&self) -> &SourceSnapshot {
        &self.manifest_source
    }
    pub fn files(&self) -> &[CapturedLocalFile] {
        &self.files
    }
    /// Declared native inputs, sorted by path. Empty without `[native]`.
    pub fn native(&self) -> &[CapturedNativeFile] {
        &self.native
    }
    pub fn input_digest(&self) -> &Digest {
        &self.input_digest
    }
    /// Read one captured native input again through the pinned package root,
    /// refusing bytes that differ from the captured digest.
    pub fn read_native(&self, path: &str, maximum: usize) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let record = self
            .native
            .iter()
            .find(|file| file.path.as_str() == path)
            .ok_or_else(|| format!("{path} is not a declared native input"))?;
        if record.length > maximum as u64 {
            return Err(format!(
                "{path} has {} bytes; the limit is {maximum}",
                record.length
            ));
        }
        let physical = self
            .physical
            .as_ref()
            .ok_or_else(|| "this package was not captured from a directory".to_string())?;
        let mut bytes = Vec::with_capacity(record.length as usize);
        physical
            .directory
            .open_regular(std::path::Path::new(path))
            .and_then(|file| file.take(record.length + 1).read_to_end(&mut bytes))
            .map_err(|error| format!("cannot read {path}: {error}"))?;
        use sha2::{Digest as _, Sha256};
        if format!("{:x}", Sha256::digest(&bytes)) != record.digest.as_str() {
            return Err(format!("{path} changed after the package was captured"));
        }
        Ok(bytes)
    }
    /// The package root this node was captured from, when it was physical.
    pub fn root(&self) -> Option<&std::path::Path> {
        self.physical
            .as_ref()
            .map(|physical| physical.root.as_path())
    }
    /// Attach the captured native inputs and recompute the original input
    /// digest over modules and native inputs together.
    pub(super) fn attach_native(
        &mut self,
        mut native: Vec<CapturedNativeFile>,
        budget: &mut LocalMetadataBudget,
    ) -> Result<(), Diagnostic> {
        let origin = self.manifest_source.span(0..0).ok();
        native.sort_unstable_by(|left, right| left.path.cmp(&right.path));
        let repeated = native.windows(2).any(|pair| pair[0].path == pair[1].path);
        let shared = native
            .iter()
            .any(|file| self.files.iter().any(|module| module.path == file.path));
        if repeated || shared {
            return Err(d::input(
                Some(&self.manifest_source),
                origin,
                "validate native inputs",
                "Each native input path is listed once and is not also a mapped module.",
            ));
        }
        self.native = native;
        self.input_digest = super::identity::original_input(
            &self.manifest_source,
            &self.files,
            &self.native,
            budget,
        )?;
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct CapturedLocalEdge {
    pub(super) from: LocalNode,
    pub(super) alias: Alias,
    pub(super) to: LocalNode,
    pub(super) origin: SourceOrigin,
}
impl CapturedLocalEdge {
    pub fn from(&self) -> LocalNode {
        self.from
    }
    pub fn alias(&self) -> &Alias {
        &self.alias
    }
    pub fn to(&self) -> LocalNode {
        self.to
    }
    pub fn origin(&self) -> &SourceOrigin {
        &self.origin
    }
}

#[derive(Debug)]
pub struct LocalDiscovery {
    pub(super) nodes: Vec<CapturedLocalNode>,
    pub(super) edges: Vec<CapturedLocalEdge>,
    pub(super) locators: Vec<PhysicalLocator>,
    pub(super) metadata_bytes: usize,
    pub(super) source_bytes: usize,
}
impl LocalDiscovery {
    pub fn nodes(&self) -> &[CapturedLocalNode] {
        &self.nodes
    }
    pub fn edges(&self) -> &[CapturedLocalEdge] {
        &self.edges
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn source_bytes(&self) -> usize {
        self.source_bytes
    }
}

/// Inputs for the checked module-test constructor. Original snapshots supply all
/// byte identity; callers cannot supply a claimed content digest.
#[cfg(test)]
pub(super) struct LocalNodeInput {
    pub manifest: SourceSnapshot,
    pub files: Vec<(String, SourceSnapshot)>,
    pub local_edges: std::collections::BTreeMap<String, u32>,
}

/// The package metadata allowance covers retained records and current temporary storage.
#[derive(Clone, Debug)]
pub(crate) struct LocalMetadataBudget {
    used: usize,
}
impl LocalMetadataBudget {
    pub(super) fn new() -> Self {
        Self { used: 0 }
    }
    pub(crate) fn from_retained(used: usize, origin: Option<Span>) -> Result<Self, Diagnostic> {
        let mut budget = Self::new();
        budget.reserve(used, origin)?;
        Ok(budget)
    }
    pub(crate) fn remaining(&self) -> usize {
        MAX_METADATA_BYTES - self.used
    }
    pub(crate) fn used(&self) -> usize {
        self.used
    }
    pub(crate) fn reserve(&mut self, bytes: usize, origin: Option<Span>) -> Result<(), Diagnostic> {
        let observed = self.used.saturating_add(bytes);
        if bytes > self.remaining() {
            return Err(d::limit(
                "local input metadata bytes",
                MAX_METADATA_BYTES,
                observed,
                origin,
            ));
        }
        self.used += bytes;
        Ok(())
    }
    pub(super) fn transfer(
        &mut self,
        previous: usize,
        retained: usize,
        at: Option<Span>,
    ) -> Result<(), Diagnostic> {
        let baseline = self
            .used
            .checked_sub(previous)
            .expect("transferred storage was reserved");
        let observed = baseline.saturating_add(retained);
        if observed > MAX_METADATA_BYTES {
            return Err(d::limit(
                "local input metadata bytes",
                MAX_METADATA_BYTES,
                observed,
                at,
            ));
        }
        self.used = observed;
        Ok(())
    }
    pub(crate) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("released metadata was reserved");
    }
}

pub(super) const MAX_PHYSICAL_NODES: usize = MAX_EDGES + 1;
#[derive(Debug)]
pub(super) struct PhysicalFile {
    pub file: File,
    pub metadata: Metadata,
}
#[derive(Debug)]
pub(super) struct PhysicalNode {
    pub directory: SourceDirectory,
    pub root: PathBuf,
    pub root_metadata: Metadata,
    pub manifest: PhysicalFile,
}
#[derive(Debug)]
pub(super) struct PhysicalLocator {
    pub node: LocalNode,
    pub path: PathBuf,
    pub root_metadata: Metadata,
    pub manifest_metadata: Metadata,
    pub origin: Option<SourceOrigin>,
}

pub(super) fn canonical_string_bytes(text: &str) -> usize {
    text.chars().fold(2usize, |total, character| {
        total.saturating_add(match character {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            ' '..='\u{7f}' => 1,
            _ => character.len_utf16() * 6,
        })
    })
}

pub(crate) fn snapshot_metadata(source: &SourceSnapshot) -> usize {
    std::mem::size_of::<SourceSnapshot>()
        .saturating_add(canonical_string_bytes(source.name()))
        .saturating_add(
            source
                .line_count()
                .saturating_mul(std::mem::size_of::<usize>()),
        )
}

/// Validate one whole original-input record before giving it to identity code.
/// Physical capture adds its opened handles after this common validation.
#[cfg(test)]
pub(super) fn checked_node(
    id: LocalNode,
    source: SourceSnapshot,
    files: Vec<(String, SourceSnapshot)>,
    budget: &mut LocalMetadataBudget,
    source_bytes: &mut usize,
) -> Result<CapturedLocalNode, Diagnostic> {
    let manifest = super::accounting::manifest(id, &source, budget)?;
    checked_node_with_manifest(
        id,
        source,
        CapturedManifest::Ordinary(manifest),
        files,
        budget,
        source_bytes,
        0,
    )
}

pub(super) fn checked_node_with_manifest(
    id: LocalNode,
    source: SourceSnapshot,
    manifest: CapturedManifest,
    files: Vec<(String, SourceSnapshot)>,
    budget: &mut LocalMetadataBudget,
    source_bytes: &mut usize,
    pending_storage: usize,
) -> Result<CapturedLocalNode, Diagnostic> {
    use crate::package::MAX_PACKAGE_BYTES;
    let origin = source.span(0..0).ok();
    let role = if id.0 == 0 {
        LocalRole::Application
    } else {
        LocalRole::Dependency
    };
    let retained = files.iter().fold(
        source
            .text()
            .len()
            .saturating_add(snapshot_metadata(&source))
            .saturating_add(std::mem::size_of::<CapturedLocalNode>())
            .saturating_add(std::mem::size_of::<Vec<CapturedLocalFile>>())
            .saturating_add(
                files
                    .len()
                    .saturating_mul(std::mem::size_of::<CapturedLocalFile>()),
            )
            .saturating_add(66),
        |bytes, (path, file)| {
            bytes
                .saturating_add(canonical_string_bytes(path))
                .saturating_add(snapshot_metadata(file))
                .saturating_add(66)
        },
    );
    // Snapshot/path ownership moves without creating an uncharged interval.
    budget.transfer(pending_storage, retained, origin)?;
    // The node now owns the previously admitted parsed-manifest header.
    budget.release(manifest.embedded_header());
    if files.len() != manifest.source_count() {
        return Err(d::input(
            Some(&source),
            origin,
            "validate explicit source membership",
            "Every declared ordinary or alternative source path needs one captured file.",
        ));
    }
    validate_mappings(&manifest, &source)?;
    let mut captured = Vec::new();
    captured.try_reserve_exact(files.len()).map_err(|_| {
        d::input(
            Some(&source),
            origin,
            "retain local source records",
            "The host could not reserve storage for the captured source records.",
        )
    })?;
    for (path, file) in files {
        RelativeInputPath::validate(&path, &source, origin)?;
        let path = RelativeInputPath(path);
        if manifest.source(&source, path.as_str()).is_none()
            || captured
                .iter()
                .any(|existing: &CapturedLocalFile| existing.path == path)
        {
            return Err(d::input(
                Some(&source),
                origin,
                "validate explicit source membership",
                "Captured files must match the manifest's unique mapped source paths.",
            ));
        }
        if captured.iter().any(|existing| {
            existing.source.file() == file.file() && existing.source.revision() == file.revision()
        }) {
            return Err(d::input(
                Some(&source),
                origin,
                "validate original source identities",
                "Different mapped paths must retain different original source snapshots.",
            ));
        }
        let observed = source_bytes.saturating_add(file.text().len());
        if file.text().len() > MAX_PACKAGE_BYTES.saturating_sub(*source_bytes) {
            return Err(d::limit(
                "physical source bytes",
                MAX_PACKAGE_BYTES,
                observed,
                origin,
            ));
        }
        *source_bytes = observed;
        captured.push(CapturedLocalFile {
            path,
            length: file.text().len() as u64,
            digest: super::identity::hash_into_reserved(file.text().as_bytes(), origin)?,
            source: file,
            physical: None,
        });
    }
    captured.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    let input_digest = super::identity::original_input(&source, &captured, &[], budget)?;
    Ok(CapturedLocalNode {
        id,
        role,
        manifest,
        manifest_source: source,
        files: captured,
        native: Vec::new(),
        input_digest,
        physical: None,
    })
}

pub(super) fn validate_mappings(
    manifest: &Manifest,
    source: &SourceSnapshot,
) -> Result<(), Diagnostic> {
    for (index, (domain, path)) in manifest.modules.iter().enumerate() {
        let at = manifest.span(source, &["modules", domain], false);
        RelativeInputPath::validate(path, source, at)?;
        let same_case = |a: &str, b: &str| {
            a.chars()
                .flat_map(char::to_lowercase)
                .eq(b.chars().flat_map(char::to_lowercase))
        };
        if manifest
            .modules
            .iter()
            .take(index)
            .any(|(earlier_domain, earlier_path)| {
                same_case(domain, earlier_domain) || same_case(path, earlier_path)
            })
        {
            return Err(d::input(
                Some(source),
                at,
                "validate module mappings",
                "Mapped domains and source paths must be unique, including when case is ignored.",
            ));
        }
    }
    Ok(())
}
pub(super) fn copy_text(
    text: &str,
    source: Option<&SourceSnapshot>,
    at: Option<Span>,
) -> Result<String, Diagnostic> {
    let mut copy = String::new();
    copy.try_reserve_exact(text.len()).map_err(|_| {
        d::input(
            source,
            at,
            "retain local text",
            "The host could not reserve the admitted local text storage.",
        )
    })?;
    copy.push_str(text);
    Ok(copy)
}

pub(super) fn allocated_vec<T>(
    capacity: usize,
    source: Option<&SourceSnapshot>,
    at: Option<Span>,
) -> Result<Vec<T>, Diagnostic> {
    let mut values = Vec::new();
    values.try_reserve_exact(capacity).map_err(|_| {
        d::input(
            source,
            at,
            "reserve local input records",
            "The host could not reserve the admitted local input storage.",
        )
    })?;
    Ok(values)
}

pub(super) fn checked_edges(
    nodes: &[CapturedLocalNode],
    maps: &[Vec<(String, u32)>],
    budget: &mut LocalMetadataBudget,
) -> Result<Vec<CapturedLocalEdge>, Diagnostic> {
    use crate::package::{external, manifest::Dependency};
    use std::mem::size_of;
    let root_source = nodes.first().map(|node| &node.manifest_source);
    let at = root_source.and_then(|source| source.span(0..0).ok());
    if nodes.is_empty() || nodes.len() != maps.len() || nodes.len() > MAX_PHYSICAL_NODES {
        return Err(d::input(
            root_source,
            at,
            "validate local discovery nodes",
            "A local discovery has one root and a complete bounded set of node edge maps.",
        ));
    }
    let edge_count = nodes.iter().try_fold(0usize, |count, node| {
        let count = count.saturating_add(node.manifest.dependencies.len());
        if count > MAX_EDGES {
            Err(d::limit(
                "physical local dependency edges",
                MAX_EDGES,
                count,
                at,
            ))
        } else {
            Ok(count)
        }
    })?;
    // Offsets index the result vector directly. Traversal owns four flat node
    // vectors: discovered bits, one reusable queue, indegree and longest depth.
    let scratch = (nodes.len() + 1)
        .saturating_mul(size_of::<usize>())
        .saturating_add(
            nodes
                .len()
                .saturating_mul(3 * size_of::<usize>() + size_of::<bool>()),
        )
        .saturating_add(4 * size_of::<Vec<usize>>() + size_of::<Vec<bool>>());
    budget.reserve(scratch, at)?;
    let mut offsets = allocated_vec(nodes.len() + 1, root_source, at)?;
    let mut discovered = allocated_vec(nodes.len(), root_source, at)?;
    let mut queue = allocated_vec(nodes.len(), root_source, at)?;
    let mut indegree = allocated_vec(nodes.len(), root_source, at)?;
    let mut depth = allocated_vec(nodes.len(), root_source, at)?;
    discovered.resize(nodes.len(), false);
    indegree.resize(nodes.len(), 0usize);
    depth.resize(nodes.len(), 1usize);
    budget.reserve(
        size_of::<Vec<CapturedLocalEdge>>()
            .saturating_add(edge_count.saturating_mul(size_of::<CapturedLocalEdge>())),
        at,
    )?;
    let mut result = allocated_vec(edge_count, root_source, at)?;
    for (index, (node, map)) in nodes.iter().zip(maps).enumerate() {
        if node.id.0 as usize != index || map.len() != node.manifest.dependencies.len() {
            return Err(d::input(
                root_source,
                at,
                "validate local edge membership",
                "Every node must retain exactly its declared local dependency bindings.",
            ));
        }
        offsets.push(result.len());
        for (alias, declaration) in &node.manifest.dependencies {
            let span = node
                .manifest
                .dependency_span(&node.manifest_source, alias)
                .or_else(|| node.manifest_source.span(0..0).ok())
                .expect("original dependency anchor");
            if !matches!(declaration, Dependency::Local { .. }) {
                return Err(d::input(
                    Some(&node.manifest_source),
                    Some(span),
                    "capture published inputs",
                    "Published dependencies require their admitted metadata provider.",
                ));
            }
            let child = map
                .iter()
                .find(|(name, _)| name == alias)
                .map(|(_, child)| *child)
                .filter(|child| (*child as usize) < nodes.len())
                .ok_or_else(|| {
                    d::input(
                        Some(&node.manifest_source),
                        Some(span),
                        "validate local dependency target",
                        "Each declared dependency must identify a captured local manifest.",
                    )
                })?;
            budget.reserve(canonical_string_bytes(alias), Some(span))?;
            let alias = Alias::try_from(copy_text(alias, Some(&node.manifest_source), Some(span))?)
                .map_err(|_| {
                    d::input(
                        Some(&node.manifest_source),
                        Some(span),
                        "validate dependency alias",
                        "Each dependency must have a checked alias.",
                    )
                })?;
            result.push(CapturedLocalEdge {
                from: node.id,
                alias,
                to: LocalNode(child),
                origin: SourceOrigin::new(node.manifest_source.clone(), span)
                    .expect("original dependency span"),
            });
            indegree[child as usize] += 1;
        }
    }
    offsets.push(result.len());
    discovered[0] = true;
    queue.push(0usize);
    let mut next = 0;
    while next < queue.len() {
        let node = queue[next];
        for edge in &result[offsets[node]..offsets[node + 1]] {
            let child = edge.to.0 as usize;
            if !discovered[child] {
                if child != queue.len() {
                    return Err(d::input(
                        root_source,
                        at,
                        "validate local discovery ordering",
                        "Local nodes must retain breadth-first numbering in dependency alias order.",
                    ));
                }
                discovered[child] = true;
                queue.push(child);
            }
        }
        next += 1;
    }
    if queue.len() != nodes.len() {
        return Err(d::input(
            root_source,
            at,
            "validate local discovery reachability",
            "Every captured node must be reachable from the root's declared dependencies.",
        ));
    }
    queue.clear();
    if indegree[0] == 0 {
        queue.push(0);
    }
    next = 0;
    while next < queue.len() {
        let node = queue[next];
        for edge in &result[offsets[node]..offsets[node + 1]] {
            let child = edge.to.0 as usize;
            depth[child] = depth[child].max(depth[node] + 1);
            if depth[child] > external::MAX_DEPTH {
                return Err(d::limit(
                    "package dependency depth",
                    external::MAX_DEPTH,
                    depth[child],
                    Some(edge.origin.span()),
                ));
            }
            indegree[child] -= 1;
            if indegree[child] == 0 {
                queue.push(child);
            }
        }
        next += 1;
    }
    if queue.len() != nodes.len() {
        return Err(d::input(
            root_source,
            at,
            "validate local dependency cycles",
            "Local package dependencies must form an acyclic graph.",
        ));
    }
    drop((offsets, discovered, queue, indegree, depth));
    budget.release(scratch);
    Ok(result)
}

#[cfg(test)]
impl LocalDiscovery {
    pub(super) fn from_snapshots(
        input: Vec<LocalNodeInput>,
    ) -> Result<Self, crate::package::PackageError> {
        use std::sync::Arc;
        let sources: Vec<_> = input
            .iter()
            .flat_map(|node| {
                std::iter::once(&node.manifest).chain(node.files.iter().map(|(_, source)| source))
            })
            .map(|source| Arc::new(source.clone()))
            .collect();
        let build = || -> Result<Self, Diagnostic> {
            let mut budget = LocalMetadataBudget::new();
            if input.len() > MAX_PHYSICAL_NODES {
                return Err(d::limit(
                    "physical local manifests",
                    MAX_PHYSICAL_NODES,
                    input.len(),
                    None,
                ));
            }
            let mut nodes = Vec::new();
            let mut maps = Vec::new();
            let mut map_bytes = std::mem::size_of::<Vec<Vec<(String, u32)>>>();
            budget.reserve(map_bytes, None)?;
            let mut source_bytes = 0;
            for (index, input) in input.into_iter().enumerate() {
                let node = checked_node(
                    LocalNode(index as u32),
                    input.manifest,
                    input.files,
                    &mut budget,
                    &mut source_bytes,
                )?;
                let charge = input.local_edges.iter().fold(
                    std::mem::size_of::<Vec<(String, u32)>>(),
                    |n, (name, _)| {
                        n.saturating_add(std::mem::size_of::<(String, u32)>())
                            .saturating_add(canonical_string_bytes(name))
                    },
                );
                budget.reserve(charge, node.manifest_source.span(0..0).ok())?;
                map_bytes += charge;
                let mut map = allocated_vec(
                    input.local_edges.len(),
                    Some(&node.manifest_source),
                    node.manifest_source.span(0..0).ok(),
                )?;
                map.extend(input.local_edges);
                maps.try_reserve_exact(1).map_err(|_| {
                    d::input(
                        None,
                        None,
                        "retain fixture maps",
                        "Could not reserve admitted maps.",
                    )
                })?;
                nodes.try_reserve_exact(1).map_err(|_| {
                    d::input(
                        None,
                        None,
                        "retain fixture nodes",
                        "Could not reserve admitted nodes.",
                    )
                })?;
                maps.push(map);
                nodes.push(node);
            }
            let edges = checked_edges(&nodes, &maps, &mut budget)?;
            drop(maps);
            budget.release(map_bytes);
            Ok(Self {
                nodes,
                edges,
                locators: Vec::new(),
                metadata_bytes: budget.used(),
                source_bytes,
            })
        };
        build().map_err(|diagnostic| crate::package::PackageError {
            diagnostics: vec![diagnostic],
            sources,
        })
    }
}
