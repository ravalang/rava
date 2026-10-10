use super::*;
use local::{CapturedStandardInput, snapshots::SnapshotNodeInput};
use rava_source::{SourceLimit, SourceStore};
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedSourceKind {
    Manifest,
    Project,
    Standard,
}
#[derive(Debug)]
pub struct RestoredSource {
    id: usize,
    original: OriginalId,
    kind: CapturedSourceKind,
    snapshot: Arc<SourceSnapshot>,
}
impl RestoredSource {
    pub fn id(&self) -> usize {
        self.id
    }
    pub fn original(&self) -> (u64, u64) {
        (self.original.file, self.original.revision)
    }
    pub fn kind(&self) -> CapturedSourceKind {
        self.kind
    }
    pub fn snapshot(&self) -> &Arc<SourceSnapshot> {
        &self.snapshot
    }
}
pub struct RestoredCapture {
    package: Package,
    sources: Vec<RestoredSource>,
}
impl RestoredCapture {
    pub fn package(&self) -> &Package {
        &self.package
    }
    pub fn sources(&self) -> &[RestoredSource] {
        &self.sources
    }
    /// Total live metadata ledger retained through the immutable producer,
    /// including the caller, capture records and physical restoration map.
    pub fn metadata_bytes(&self) -> usize {
        self.package
            .resolved_sources()
            .map_or(self.package.immutable_metadata_bytes, |graph| {
                graph.metadata_bytes()
            })
    }
    pub fn into_parts(self) -> (Package, Vec<RestoredSource>) {
        (self.package, self.sources)
    }
}
impl Capture2 {
    pub fn root_path_bytes(&self) -> &[u8] {
        &self.root
    }
    pub fn root_manifest_original(&self) -> Option<(u64, u64)> {
        let project = self.project.as_ref()?;
        let source = self.sources.get(project.nodes.first()?.manifest)?;
        Some((source.original.file, source.original.revision))
    }
    #[cfg(unix)]
    pub fn restore(
        &self,
        configuration: Arc<CheckedConfiguration>,
    ) -> Result<RestoredCapture, Vec<Diagnostic>> {
        self.restore_with_retained(configuration, 0)
    }
    /// Restore under the metadata already retained by a worker or parent.
    /// Configuration is charged separately by this constructor.
    #[cfg(unix)]
    pub fn restore_with_retained(
        &self,
        configuration: Arc<CheckedConfiguration>,
        caller_metadata_bytes: usize,
    ) -> Result<RestoredCapture, Vec<Diagnostic>> {
        restore(self, configuration, caller_metadata_bytes).map_err(|error| vec![error])
    }
}
#[cfg(unix)]
fn restore(
    capture: &Capture2,
    configuration: Arc<CheckedConfiguration>,
    caller_metadata_bytes: usize,
) -> Result<RestoredCapture, Diagnostic> {
    let configuration_bytes = configuration
        .metadata_bytes()
        .saturating_add(2 * size_of::<usize>());
    let retained_base = caller_metadata_bytes.saturating_add(configuration_bytes);
    let admission = capture.admit(&configuration, retained_base)?;
    let mut budget = Budget::new(admission.peak_metadata.saturating_add(retained_base))?;
    let mut sources: Vec<RestoredSource> = budget.vector(capture.sources.len())?;
    let mapping_bytes = sources
        .capacity()
        .saturating_mul(size_of::<RestoredSource>());
    // Pre-admit immutable snapshot metadata and the largest transient line-index
    // construction. Module bytes use one separately bounded restoration arena.
    let mut snapshot_bytes = 0usize;
    let mut largest_scratch = 0usize;
    for (source, class) in capture.sources.iter().zip(&admission.classes) {
        let lines = snapshot_lines(&source.text);
        let line_bytes = lines.saturating_mul(size_of::<usize>());
        let bytes = size_of::<SourceSnapshot>()
            .saturating_add(size_of::<[usize; 8]>())
            .saturating_add(source.name.len())
            .saturating_add(line_bytes)
            .saturating_add(if *class == SourceClass::Manifest {
                source.text.len()
            } else {
                0
            });
        snapshot_bytes = snapshot_bytes.saturating_add(bytes);
        // Vec growth plus final Arc slice coexist while SourceStore constructs
        // the snapshot. Its one-file map has bounded fixed node overhead.
        largest_scratch = largest_scratch.max(3 * line_bytes + source.name.len() + 1024);
    }
    budget.add(snapshot_bytes)?;
    budget.add(largest_scratch)?;
    for (source, class) in capture.sources.iter().zip(&admission.classes) {
        let kind = match class {
            SourceClass::Manifest => CapturedSourceKind::Manifest,
            SourceClass::Project => CapturedSourceKind::Project,
            SourceClass::Standard => CapturedSourceKind::Standard,
            SourceClass::Unused => {
                return Err(invalid("The capture contains an unreferenced source."));
            }
        };
        let snapshot = SourceStore::default()
            .add(
                source.name.as_str(),
                source.text.as_bytes(),
                SourceLimit {
                    max_bytes: match class {
                        SourceClass::Manifest => MAX_METADATA,
                        SourceClass::Standard => MAX_STANDARD,
                        _ => MAX_PROJECT,
                    },
                },
            )
            .map_err(|error| error.diagnostic(&source.name))?;
        sources.push(RestoredSource {
            id: source.id,
            original: source.original,
            kind,
            snapshot,
        });
    }
    budget.used = budget.used.saturating_sub(largest_scratch);
    let mut standard = budget.vector(capture.standard.len())?;
    for row in &capture.standard {
        standard.push(CapturedStandardInput {
            domain: budget.text(&row.domain)?,
            path: budget.text(&row.path)?,
            source: sources[row.source].snapshot.clone(),
        });
    }
    let retained = admission
        .metadata
        .saturating_add(caller_metadata_bytes)
        .saturating_add(mapping_bytes)
        .saturating_add(
            sources
                .len()
                .saturating_mul(size_of::<SourceSnapshot>() + 2 * size_of::<usize>()),
        );
    let package = if let Some(project) = &capture.project {
        let mut nodes = budget.vector(project.nodes.len())?;
        let mut edges = project.edges.iter().peekable();
        for row in &project.nodes {
            let mut files = budget.vector(row.files.len())?;
            for file in &row.files {
                files.push((
                    budget.text(&file.path)?,
                    sources[file.source].snapshot.as_ref().clone(),
                ));
            }
            let count = project.edges.partition_point(|edge| edge.from <= row.id)
                - project.edges.partition_point(|edge| edge.from < row.id);
            let mut local_edges = budget.vector(count)?;
            while edges.peek().is_some_and(|edge| edge.from == row.id) {
                let edge = edges.next().unwrap();
                local_edges.push((budget.text(&edge.alias)?, edge.to));
            }
            nodes.push(SnapshotNodeInput {
                manifest: sources[row.manifest].snapshot.as_ref().clone(),
                files,
                local_edges,
            });
        }
        drop(admission.classes);
        // Snapshot payloads and input vectors transfer to the immutable producer;
        // the consumer retains its raw capture, map buffer and each outer
        // Arc<SourceSnapshot> allocation held by that map.
        let package = Package::from_immutable_inputs(nodes, standard, configuration, retained)?;
        let graph = package
            .resolved_sources()
            .ok_or_else(|| invalid("Restored project lacks its checked graph."))?;
        require(
            graph.discovery().nodes().len() == project.nodes.len(),
            "The restored node inventory differs from its capture.",
        )?;
        for (expected, node) in project.nodes.iter().zip(graph.discovery().nodes()) {
            let (input, instance) = graph
                .node_identity(node.id())
                .ok_or_else(|| invalid("A restored node lacks its checked identity."))?;
            require(
                expected.input_digest == input.as_str() && expected.instance == instance.as_str(),
                "A restored node's input or instance identity differs from its capture.",
            )?;
        }
        let available = MAX_METADATA.saturating_sub(graph.metadata_bytes());
        let bytes = graph.instances().wire_bytes(available).map_err(|_| {
            invalid("The restored graph comparison exceeds its metadata allowance.")
        })?;
        require(
            bytes == project.graph.as_bytes(),
            "The restored canonical graph differs from its capture.",
        )?;
        package
    } else {
        let standalone = capture
            .standalone
            .as_ref()
            .ok_or_else(|| invalid("The capture lacks a standalone input."))?;
        drop(admission.classes);
        Package::from_immutable_standalone(
            sources[standalone.source].snapshot.clone(),
            standalone.domain.as_deref(),
            standard,
            configuration,
            retained,
        )?
    };
    require(
        package.root.as_os_str().as_bytes() == capture.root,
        "The restored root pathname differs from its capture.",
    )?;
    Ok(RestoredCapture { package, sources })
}

// Match SourceSnapshot's original-byte line index, including bare CR.
fn snapshot_lines(text: &str) -> usize {
    text.bytes()
        .enumerate()
        .filter(|&(index, byte)| {
            byte == b'\n' || (byte == b'\r' && text.as_bytes().get(index + 1) != Some(&b'\n'))
        })
        .count()
        .saturating_add(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restored_line_index_preflight_counts_lf_crlf_and_bare_cr() {
        for text in ["", "a\nb\r\nc\rd", "\r", "\r\n", "\r\r\r"] {
            let snapshot = SourceStore::default()
                .add("sample", text.as_bytes(), SourceLimit::default())
                .unwrap();
            assert_eq!(snapshot_lines(text), snapshot.line_count());
        }
        let text = "\r".repeat(4096);
        let index_bytes = snapshot_lines(&text) * size_of::<usize>();
        assert_eq!(index_bytes, 4097 * size_of::<usize>());
        assert!(
            Budget::new(MAX_METADATA - index_bytes)
                .unwrap()
                .add(index_bytes)
                .is_ok()
        );
        assert!(
            Budget::new(MAX_METADATA - index_bytes + 1)
                .unwrap()
                .add(index_bytes)
                .is_err()
        );
    }
}
