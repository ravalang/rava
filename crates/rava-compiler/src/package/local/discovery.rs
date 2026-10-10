//! Breadth-first capture of explicitly selected local manifests and source files.
use super::{
    captured_manifest::{CaptureMode, SourceRow},
    diagnostics as d, filesystem as fs,
    inputs::*,
};
use crate::package::{
    MAX_PACKAGE_BYTES, PackageError, diagnostics as package_d,
    external::{self, SourceOrigin},
    manifest::Dependency,
};
use rava_source::{Diagnostic, SourceSnapshot, Span};
use std::{path::Path, sync::Arc};

/// Design 65 section 7: at most 1 GiB of native inputs in one build.
const MAX_NATIVE_BYTES: u64 = 1024 * 1024 * 1024;

/// The span of the `index`th `[native].inputs` entry, or the manifest start.
fn node_span(manifest_source: &SourceSnapshot, _index: usize) -> Option<Span> {
    manifest_source.span(0..0).ok()
}

struct Capture<'a> {
    mode: CaptureMode<'a>,
    nodes: Vec<CapturedLocalNode>,
    maps: Vec<Vec<(String, u32)>>,
    locators: Vec<PhysicalLocator>,
    opened: Vec<((u64, u64), LocalNode)>,
    sources: Vec<Arc<SourceSnapshot>>,
    budget: LocalMetadataBudget,
    source_bytes: usize,
    native_bytes: u64,
    edge_count: usize,
    auxiliary_bytes: usize,
}
impl<'a> Capture<'a> {
    fn new(retained: usize, mode: CaptureMode<'a>) -> Result<Self, Diagnostic> {
        let headers = std::mem::size_of::<Vec<Vec<(String, u32)>>>()
            + std::mem::size_of::<Vec<((u64, u64), LocalNode)>>()
            + std::mem::size_of::<Vec<Arc<SourceSnapshot>>>();
        let mut budget = LocalMetadataBudget::from_retained(retained, None)?;
        budget.reserve(headers, None)?;
        Ok(Self {
            mode,
            nodes: Vec::new(),
            maps: Vec::new(),
            locators: Vec::new(),
            opened: Vec::new(),
            sources: Vec::new(),
            native_bytes: 0,
            budget,
            source_bytes: 0,
            edge_count: 0,
            auxiliary_bytes: headers,
        })
    }
    fn reserve_auxiliary(
        &mut self,
        bytes: usize,
        at: Option<rava_source::Span>,
    ) -> Result<(), Diagnostic> {
        self.budget.reserve(bytes, at)?;
        self.auxiliary_bytes += bytes;
        Ok(())
    }
    fn retain_source(&mut self, source: Arc<SourceSnapshot>) -> Result<(), Diagnostic> {
        self.reserve_auxiliary(
            std::mem::size_of::<Arc<SourceSnapshot>>(),
            source.span(0..0).ok(),
        )?;
        self.sources.try_reserve_exact(1).map_err(|_| {
            d::input(
                Some(&source),
                source.span(0..0).ok(),
                "retain original source evidence",
                "The host could not reserve source evidence storage.",
            )
        })?;
        self.sources.push(source);
        Ok(())
    }
    fn open(&mut self, path: &Path, origin: Option<SourceOrigin>) -> Result<LocalNode, Diagnostic> {
        let before = self.budget.used();
        let opened = fs::open_locator(path, origin.as_ref(), &mut self.budget)?;
        let opened_key = fs::identity(&opened.node.manifest.metadata);
        if let Some((_, id)) = self.opened.iter().find(|(key, _)| *key == opened_key) {
            let id = *id;
            let node = &self.nodes[id.0 as usize];
            fs::verify_file(
                &opened.node.manifest.file,
                &opened.node.manifest.metadata,
                &node.manifest_source,
                path,
                origin.as_ref(),
                &mut self.budget,
            )?;
            let charge = fs::path_charge(&opened.path)
                .saturating_add(std::mem::size_of::<PhysicalLocator>())
                .saturating_add(fs::observation_bytes(
                    &opened.node.root_metadata,
                    self.budget.remaining(),
                    origin.as_ref().map(SourceOrigin::span),
                )?)
                .saturating_add(fs::observation_bytes(
                    &opened.node.manifest.metadata,
                    self.budget.remaining(),
                    origin.as_ref().map(SourceOrigin::span),
                )?);
            let locator = PhysicalLocator {
                node: id,
                path: opened.path,
                root_metadata: opened.node.root_metadata,
                manifest_metadata: opened.node.manifest.metadata,
                origin,
            };
            self.budget.release(self.budget.used() - before);
            self.budget
                .reserve(charge, locator.origin.as_ref().map(SourceOrigin::span))?;
            self.locators.try_reserve_exact(1).map_err(|_| {
                d::input(
                    Some(&node.manifest_source),
                    node.manifest_source.span(0..0).ok(),
                    "retain dependency locator",
                    "The host could not reserve local locator storage.",
                )
            })?;
            self.locators.push(locator);
            return Ok(id);
        }
        if self.nodes.len() >= MAX_PHYSICAL_NODES {
            return Err(d::limit(
                "physical local manifests",
                MAX_PHYSICAL_NODES,
                self.nodes.len() + 1,
                origin.as_ref().map(SourceOrigin::span),
            ));
        }
        let (manifest_source, mut pending_charge) = fs::read_snapshot(
            &opened.node.manifest.file,
            &opened.node.manifest.metadata,
            path,
            external::MAX_MANIFEST_BYTES,
            &mut self.budget,
            origin.as_ref(),
        )?;
        self.retain_source(manifest_source.clone())?;
        let id = LocalNode(self.nodes.len() as u32);
        let manifest = self.mode.parse(id, &manifest_source, &mut self.budget)?;
        validate_mappings(&manifest, &manifest_source)?;
        let at = manifest_source.span(0..0).ok();
        let file_count = manifest.source_count();
        let scratch = file_count
            .saturating_mul(
                std::mem::size_of::<(String, SourceSnapshot)>()
                    + std::mem::size_of::<SourceRow<'_>>()
                    + std::mem::size_of::<PhysicalFile>(),
            )
            .saturating_add(
                std::mem::size_of::<Vec<(String, SourceSnapshot)>>()
                    + std::mem::size_of::<Vec<SourceRow<'_>>>()
                    + std::mem::size_of::<Vec<PhysicalFile>>(),
            );
        self.budget.reserve(scratch, at)?;
        let mut inputs = allocated_vec(file_count, Some(&manifest_source), at)?;
        let mut physical_files: Vec<PhysicalFile> =
            allocated_vec(file_count, Some(&manifest_source), at)?;
        let mut pending_bytes = 0usize;
        let mut pending_paths = 0usize;
        let mut ordered_files = allocated_vec(file_count, Some(&manifest_source), at)?;
        ordered_files.extend(manifest.sources(&manifest_source));
        ordered_files
            .sort_unstable_by(|left, right| left.path.as_bytes().cmp(right.path.as_bytes()));
        for row in ordered_files {
            let relative = row.path;
            let at = row
                .span
                .or_else(|| manifest_source.span(0..0).ok())
                .expect("original manifest anchor");
            let path_storage = canonical_string_bytes(relative);
            let path_scratch = fs::path_charge(&opened.node.root)
                .saturating_add(fs::path_charge(Path::new(relative)));
            self.budget
                .reserve(path_storage.saturating_add(path_scratch), Some(at))?;
            pending_paths += path_storage;
            let source_origin = SourceOrigin::new(manifest_source.as_ref().clone(), at)
                .expect("original module mapping");
            let full_path = fs::joined_path(&opened.node.root, Path::new(relative), Some(at))?;
            let file = opened
                .node
                .directory
                .open_regular(Path::new(relative))
                .map_err(|error| {
                    package_d::io(
                        "E_IO",
                        "open mapped local source without following links",
                        &full_path,
                        error,
                        Some(at),
                    )
                })?;
            let metadata = file.metadata().map_err(|error| {
                package_d::io(
                    "E_IO",
                    "inspect mapped local source",
                    &full_path,
                    error,
                    Some(at),
                )
            })?;
            fs::regular(&metadata, &full_path, Some(&source_origin))?;
            self.budget.reserve(
                fs::observation_bytes(&metadata, self.budget.remaining(), Some(at))?,
                Some(at),
            )?;
            if physical_files
                .iter()
                .any(|existing| fs::identity(&existing.metadata) == fs::identity(&metadata))
            {
                return Err(package_d::path(
                    "E_MODULE_PATH",
                    row.domain,
                    Path::new(relative),
                    "Different mapped source paths must identify different filesystem objects.",
                    Some(at),
                    None,
                ));
            }
            let remaining = MAX_PACKAGE_BYTES
                .saturating_sub(self.source_bytes)
                .saturating_sub(pending_bytes);
            let (source, charge) = fs::read_snapshot(
                &file,
                &metadata,
                &full_path,
                remaining,
                &mut self.budget,
                Some(&source_origin),
            )?;
            pending_charge += charge;
            pending_bytes += source.text().len();
            self.retain_source(source.clone())?;
            inputs.push((
                copy_text(relative, Some(&manifest_source), Some(at))?,
                source.as_ref().clone(),
            ));
            physical_files.push(PhysicalFile { file, metadata });
            drop(full_path);
            self.budget.release(path_scratch);
        }
        // Ownership moves into the checked records, transferring their pending
        // source reservations. Exact original bytes are reused through Arcs.
        let mut node = checked_node_with_manifest(
            id,
            manifest_source.as_ref().clone(),
            manifest,
            inputs,
            &mut self.budget,
            &mut self.source_bytes,
            pending_charge.saturating_add(pending_paths),
        )?;
        for (source, physical) in node.files.iter_mut().zip(physical_files) {
            source.physical = Some(physical);
        }
        if let Some(table) = node.manifest().native.clone() {
            let native = self.capture_native(
                &opened.node,
                &table.inputs,
                &table.declarations,
                &manifest_source,
            )?;
            node.attach_native(native, &mut self.budget)?;
        }
        self.budget.release(scratch);
        self.locators.try_reserve_exact(1).map_err(|_| {
            d::input(
                Some(&manifest_source),
                manifest_source.span(0..0).ok(),
                "retain local locator",
                "The host could not reserve local locator storage.",
            )
        })?;
        self.locators.push(PhysicalLocator {
            node: id,
            path: opened.path,
            root_metadata: opened.node.root_metadata.clone(),
            manifest_metadata: opened.node.manifest.metadata.clone(),
            origin,
        });
        node.physical = Some(opened.node);
        self.reserve_auxiliary(
            std::mem::size_of::<((u64, u64), LocalNode)>()
                + std::mem::size_of::<Vec<(String, u32)>>(),
            at,
        )?;
        self.opened.try_reserve_exact(1).map_err(|_| {
            d::input(
                Some(&manifest_source),
                at,
                "retain opened input identity",
                "The host could not reserve opened identity storage.",
            )
        })?;
        self.maps.try_reserve_exact(1).map_err(|_| {
            d::input(
                Some(&manifest_source),
                at,
                "retain local edge map",
                "The host could not reserve local edge map storage.",
            )
        })?;
        self.opened.push((opened_key, id));
        self.nodes.try_reserve_exact(1).map_err(|_| {
            d::input(
                Some(&manifest_source),
                manifest_source.span(0..0).ok(),
                "retain local node",
                "The host could not reserve local node storage.",
            )
        })?;
        self.nodes.push(node);
        self.maps.push(Vec::new());
        Ok(id)
    }
    /// Capture each declared native input (Design 61 `[native].inputs`) without
    /// following links: its length, SHA-256 and physical identity. Native
    /// bytes are hashed as they are read and are not retained.
    fn capture_native(
        &mut self,
        node: &PhysicalNode,
        inputs: &[String],
        declarations: &[String],
        manifest_source: &SourceSnapshot,
    ) -> Result<Vec<CapturedNativeFile>, Diagnostic> {
        use sha2::{Digest as _, Sha256};
        use std::io::Read;
        let mut captured = allocated_vec(
            inputs.len(),
            Some(manifest_source),
            manifest_source.span(0..0).ok(),
        )?;
        for (index, relative) in inputs.iter().enumerate() {
            let at = node_span(manifest_source, index);
            RelativeInputPath::validate(relative, manifest_source, at)?;
            let full_path = fs::joined_path(&node.root, Path::new(relative), at)?;
            let file = node
                .directory
                .open_regular(Path::new(relative))
                .map_err(|error| {
                    package_d::io(
                        "E_IO",
                        "open a native input without following links",
                        &full_path,
                        error,
                        at,
                    )
                })?;
            let metadata = file.metadata().map_err(|error| {
                package_d::io("E_IO", "inspect a native input", &full_path, error, at)
            })?;
            fs::regular(&metadata, &full_path, None)?;
            self.budget.reserve(
                canonical_string_bytes(relative)
                    .saturating_add(66)
                    .saturating_add(std::mem::size_of::<CapturedNativeFile>())
                    .saturating_add(fs::observation_bytes(
                        &metadata,
                        self.budget.remaining(),
                        at,
                    )?),
                at,
            )?;
            self.native_bytes = self.native_bytes.saturating_add(metadata.len());
            if self.native_bytes > MAX_NATIVE_BYTES {
                return Err(d::limit(
                    "native input bytes",
                    MAX_NATIVE_BYTES as usize,
                    self.native_bytes as usize,
                    at,
                ));
            }
            let declaration = declarations.iter().any(|path| path == relative);
            if declaration && metadata.len() > rava_source::native::MAX_DECLARATION_BYTES as u64 {
                return Err(d::limit(
                    "native declaration bytes",
                    rava_source::native::MAX_DECLARATION_BYTES,
                    metadata.len() as usize,
                    at,
                ));
            }
            let mut retained = Vec::new();
            if declaration {
                self.budget.reserve(metadata.len() as usize, at)?;
                retained
                    .try_reserve_exact(metadata.len() as usize)
                    .map_err(|_| d::limit("native declaration bytes", 0, 1, at))?;
            }
            let mut hasher = Sha256::new();
            let mut length = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            let mut reader = (&file).take(metadata.len().saturating_add(1));
            loop {
                let count = reader.read(&mut buffer).map_err(|error| {
                    package_d::io("E_IO", "read a native input", &full_path, error, at)
                })?;
                if count == 0 {
                    break;
                }
                length += count as u64;
                hasher.update(&buffer[..count]);
                if declaration && retained.len() + count <= metadata.len() as usize {
                    retained.extend_from_slice(&buffer[..count]);
                }
            }
            if length != metadata.len() {
                return Err(d::input(
                    Some(manifest_source),
                    at,
                    "capture a native input",
                    "A native input changed size while it was read.",
                ));
            }
            let digest =
                crate::package::external::Digest::parse(&format!("{:x}", hasher.finalize()))
                    .expect("SHA-256 hexadecimal digest");
            let source = if declaration {
                Some(
                    rava_source::SourceStore::default()
                        .add(
                            full_path.display().to_string(),
                            &retained,
                            rava_source::SourceLimit {
                                max_bytes: rava_source::native::MAX_DECLARATION_BYTES,
                            },
                        )
                        .map_err(|error| {
                            d::input(
                                Some(manifest_source),
                                at,
                                "capture a native declaration",
                                &format!("A native declaration must be UTF-8 JSON: {error}"),
                            )
                        })?
                        .as_ref()
                        .clone(),
                )
            } else {
                None
            };
            captured.push(CapturedNativeFile {
                path: RelativeInputPath::checked(copy_text(relative, Some(manifest_source), at)?),
                length,
                digest,
                physical: Some(PhysicalFile { file, metadata }),
                source,
            });
        }
        Ok(captured)
    }
    fn discover(&mut self, path: &Path) -> Result<(), Diagnostic> {
        self.open(path, None)?;
        let mut next = 0;
        while next < self.nodes.len() {
            let manifest = &self.nodes[next].manifest;
            let pending_bytes = manifest.dependencies.iter().fold(
                std::mem::size_of::<Vec<(String, String, SourceOrigin)>>(),
                |bytes, (alias, dependency)| {
                    let Dependency::Local { path } = dependency else {
                        unreachable!("local capture")
                    };
                    bytes
                        .saturating_add(std::mem::size_of::<(String, String, SourceOrigin)>())
                        .saturating_add(canonical_string_bytes(alias))
                        .saturating_add(canonical_string_bytes(path))
                },
            );
            self.budget.reserve(
                pending_bytes,
                self.nodes[next].manifest_source.span(0..0).ok(),
            )?;
            let mut pending = allocated_vec(
                manifest.dependencies.len(),
                Some(&self.nodes[next].manifest_source),
                self.nodes[next].manifest_source.span(0..0).ok(),
            )?;
            for (alias, dependency) in &manifest.dependencies {
                let Dependency::Local { path } = dependency else {
                    unreachable!("capture rejects published inputs");
                };
                let source = &self.nodes[next].manifest_source;
                let span = manifest
                    .dependency_span(source, alias)
                    .or_else(|| source.span(0..0).ok())
                    .expect("original dependency span");
                pending.push((
                    copy_text(alias, Some(source), Some(span))?,
                    copy_text(path, Some(source), Some(span))?,
                    SourceOrigin::new(source.clone(), span).expect("original dependency span"),
                ));
            }
            for (alias, locator, origin) in pending {
                self.edge_count += 1;
                if self.edge_count > external::MAX_EDGES {
                    return Err(d::limit(
                        "physical local dependency edges",
                        external::MAX_EDGES,
                        self.edge_count,
                        Some(origin.span()),
                    ));
                }
                let root = &self.nodes[next]
                    .physical
                    .as_ref()
                    .expect("captured node has pinned root")
                    .root;
                let at = Some(origin.span());
                let path_bytes = fs::path_charge(root)
                    .saturating_add(canonical_string_bytes(&locator))
                    .saturating_add(std::mem::size_of::<std::path::PathBuf>());
                self.budget.reserve(path_bytes, at)?;
                let path = fs::joined_path(root, Path::new(&locator), at)?;
                let child = self.open(&path, Some(origin))?;
                self.budget.release(path_bytes);
                self.reserve_auxiliary(
                    std::mem::size_of::<(String, u32)>()
                        .saturating_add(canonical_string_bytes(&alias)),
                    at,
                )?;
                self.maps[next].try_reserve_exact(1).map_err(|_| {
                    d::input(
                        None,
                        at,
                        "retain local binding",
                        "The host could not reserve the admitted local binding storage.",
                    )
                })?;
                self.maps[next].push((alias, child.0));
            }
            self.budget.release(pending_bytes);
            next += 1;
        }
        Ok(())
    }
}

pub fn capture(path: &Path) -> Result<LocalDiscovery, PackageError> {
    capture_with_retained(path, 0)
}

pub(crate) fn capture_with_retained(
    path: &Path,
    retained: usize,
) -> Result<LocalDiscovery, PackageError> {
    capture_mode(path, retained, CaptureMode::Ordinary)
}
pub(super) fn capture_mode(
    path: &Path,
    retained: usize,
    mode: CaptureMode<'_>,
) -> Result<LocalDiscovery, PackageError> {
    let mut capture = Capture::new(retained, mode).map_err(|error| PackageError {
        diagnostics: vec![error],
        sources: vec![],
    })?;
    let result = (|| {
        let root_scratch = fs::path_charge(path).saturating_add(4096);
        capture.budget.reserve(root_scratch, None)?;
        let path = if path.is_absolute() {
            fs::joined_path(Path::new(""), path, None)?
        } else {
            let directory = std::env::current_dir().map_err(|error| {
                package_d::io("E_IO", "capture the current directory", path, error, None)
            })?;
            fs::joined_path(&directory, path, None)?
        };
        capture.discover(&path)?;
        let edges = checked_edges(&capture.nodes, &capture.maps, &mut capture.budget)?;
        drop(path);
        capture.budget.release(root_scratch);
        Ok(edges)
    })();
    match result {
        Err(error) => Err(PackageError {
            diagnostics: vec![error],
            sources: capture.sources,
        }),
        Ok(edges) => {
            let mut graph = LocalDiscovery {
                nodes: capture.nodes,
                edges,
                locators: capture.locators,
                metadata_bytes: capture.budget.used(),
                source_bytes: capture.source_bytes,
            };
            fs::revalidate(&graph, 0).map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: capture.sources,
            })?;
            drop((capture.maps, capture.opened));
            // Failure evidence Arcs are dropped with the successful map_err
            // closure. Nodes and edge origins retain their shared snapshots.
            capture.budget.release(capture.auxiliary_bytes);
            graph.metadata_bytes = capture.budget.used();
            Ok(graph)
        }
    }
}
pub fn revalidate(discovery: &LocalDiscovery) -> Result<(), Vec<Diagnostic>> {
    revalidate_with_retained(discovery, 0)
}
pub(crate) fn revalidate_with_retained(
    discovery: &LocalDiscovery,
    retained: usize,
) -> Result<(), Vec<Diagnostic>> {
    fs::revalidate(discovery, retained).map_err(|error| vec![error])
}

#[cfg(test)]
pub(super) fn capture_accounting(path: &Path) -> (usize, usize) {
    let mut capture = Capture::new(0, CaptureMode::Ordinary).unwrap();
    capture.discover(path).unwrap();
    checked_edges(&capture.nodes, &capture.maps, &mut capture.budget).unwrap();
    (capture.budget.used(), capture.auxiliary_bytes)
}
