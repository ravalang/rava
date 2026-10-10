use super::*;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;

fn index(
    sources: &[(SourceClass, &SourceSnapshot)],
    source: &SourceSnapshot,
) -> Result<usize, Diagnostic> {
    sources
        .binary_search_by_key(&identity(source), |source| identity(source.1))
        .map_err(|_| invalid("The captured source is absent from the physical original inventory."))
}
impl Package {
    /// Retain one configured source snapshot for transport to an isolated worker.
    #[cfg(unix)]
    pub fn capture_resolved(&self) -> Result<Capture2, Vec<Diagnostic>> {
        self.capture_resolved_with_retained(0)
    }
    /// `extra` includes every other live caller metadata owner.
    #[cfg(unix)]
    pub fn capture_resolved_with_retained(
        &self,
        extra: usize,
    ) -> Result<Capture2, Vec<Diagnostic>> {
        produce(self, extra).map_err(|error| vec![error])
    }
}
#[cfg(unix)]
fn produce(package: &Package, extra: usize) -> Result<Capture2, Diagnostic> {
    package.require_saved_configuration("capture configured build evidence")?;
    let configuration = package
        .configuration()
        .ok_or_else(|| invalid("Resolved capture requires the package's checked Configuration."))?;
    let graph = package.resolved_sources();
    require(
        graph.is_some() || package.metadata_standalone().is_some(),
        "A resolved project capture requires its checked physical source graph.",
    )?;
    let retained = package.immutable_metadata_bytes.max(
        graph.map_or(configuration.metadata_bytes(), |graph| {
            graph.metadata_bytes()
        }),
    );
    let mut budget = Budget::new(retained.saturating_add(extra))?;
    let count = if let Some(graph) = graph {
        graph
            .discovery()
            .nodes()
            .iter()
            .map(|node| 1 + node.files().len())
            .sum::<usize>()
            + graph
                .sources()
                .iter()
                .filter(|row| row.role() == local::SourceRole::Standard)
                .count()
    } else {
        package.modules.values().count()
    };
    require(
        count <= MAX_SOURCES,
        "The captured physical source count exceeds its limit.",
    )?;
    let mut originals = budget.vector(count)?;
    if let Some(graph) = graph {
        for node in graph.discovery().nodes() {
            originals.push((SourceClass::Manifest, node.manifest_source()));
            originals.extend(
                node.files()
                    .iter()
                    .map(|file| (SourceClass::Project, file.source())),
            );
        }
        originals.extend(
            graph
                .sources()
                .iter()
                .filter(|row| row.role() == local::SourceRole::Standard)
                .map(|row| (SourceClass::Standard, row.snapshot().as_ref())),
        );
    } else {
        originals.extend(package.modules.values().map(|module| {
            (
                if module.role() == local::SourceRole::Standard {
                    SourceClass::Standard
                } else {
                    SourceClass::Project
                },
                module.source.as_ref(),
            )
        }));
    }
    originals.sort_unstable_by_key(|source| identity(source.1));
    require(
        originals
            .windows(2)
            .all(|rows| identity(rows[0].1) != identity(rows[1].1)),
        "Each captured physical source needs a distinct original revision.",
    )?;
    budget.add(size_of::<Capture2>())?;
    let mut sources = budget.vector(originals.len())?;
    // The checked producer has already admitted each source body arena. Owned
    // transport strings are its separately bounded decoded-source copy arena.
    for (id, (class, source)) in originals.iter().enumerate() {
        let name = budget.text(source.name())?;
        budget.add(64)?;
        let digest = hash(source.text().as_bytes());
        if *class == SourceClass::Manifest {
            budget.add(source.text().len())?;
        }
        sources.push(Original {
            id,
            original: identity(source),
            name,
            text: source_text(source.text())?,
            digest,
        });
    }
    let project = if let Some(graph) = graph {
        let discovery = graph.discovery();
        let mut nodes = budget.vector(discovery.nodes().len())?;
        for node in discovery.nodes() {
            let (input, instance) = graph
                .node_identity(node.id())
                .ok_or_else(|| invalid("The physical node has no checked input identity."))?;
            let mut files = budget.vector(node.files().len())?;
            for file in node.files() {
                files.push(File {
                    path: budget.text(file.path().as_str())?,
                    source: index(&originals, file.source())?,
                });
            }
            files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            nodes.push(Node {
                id: node.id().number(),
                manifest: index(&originals, node.manifest_source())?,
                files,
                input_digest: budget.text(input.as_str())?,
                instance: budget.text(instance.as_str())?,
            });
        }
        let mut edges = budget.vector(discovery.edges().len())?;
        for edge in discovery.edges() {
            edges.push(Edge {
                from: edge.from().number(),
                alias: budget.text(edge.alias().as_str())?,
                to: edge.to().number(),
            });
        }
        edges.sort_unstable_by(|a, b| (a.from, &a.alias).cmp(&(b.from, &b.alias)));
        let length = graph
            .instances()
            .wire_len(MAX_METADATA - budget.used)
            .map_err(|_| invalid("The captured graph exceeds its remaining metadata allowance."))?;
        budget.add(length)?;
        let bytes = graph
            .instances()
            .wire_bytes(length)
            .map_err(|_| invalid("The captured graph could not be encoded."))?;
        let graph = String::from_utf8(bytes)
            .map_err(|_| invalid("The captured graph needs canonical UTF-8."))?;
        Some(Project {
            root: 0,
            nodes,
            edges,
            graph,
        })
    } else {
        None
    };
    let standalone = if graph.is_none() {
        let module = package
            .modules
            .values()
            .find(|m| m.is_project())
            .ok_or_else(|| invalid("The standalone capture has no application source."))?;
        let domain = match module.owner() {
            rava_source::identity::ModuleIdentity::Standalone { domain } => {
                domain.as_deref().map(|s| budget.text(s)).transpose()?
            }
            _ => {
                return Err(invalid(
                    "The standalone capture needs a standalone source owner.",
                ));
            }
        };
        Some(Standalone {
            source: index(&originals, &module.source)?,
            domain,
        })
    } else {
        None
    };
    let standard_count = package
        .modules
        .values()
        .filter(|m| matches!(m.role(), local::SourceRole::Standard))
        .count();
    let mut standard = budget.vector(standard_count)?;
    for module in package
        .modules
        .values()
        .filter(|m| matches!(m.role(), local::SourceRole::Standard))
    {
        standard.push(Standard {
            domain: budget.text(&module.domain)?,
            path: budget.text(&module.path)?,
            source: index(&originals, &module.source)?,
        });
    }
    standard.sort_unstable_by(|a, b| a.domain.cmp(&b.domain));
    let root = package.root.as_os_str().as_bytes();
    require(
        root.len() <= MAX_NAME,
        "The captured root pathname is too large.",
    )?;
    let mut root_copy = budget.vector(root.len())?;
    root_copy.extend_from_slice(root);
    let capture = Capture2 {
        schema: budget.text("rava.compiler-input")?,
        version: 2,
        identity_profile: budget.text("resolved-v2")?,
        root: root_copy,
        configuration: Configuration {
            canonical: budget.text(
                std::str::from_utf8(configuration.canonical_bytes())
                    .map_err(|_| invalid("Configuration needs canonical UTF-8."))?,
            )?,
            digest: budget.text(configuration.digest().as_str())?,
            catalog_digest: budget.text(configuration.catalog().digest().as_str())?,
        },
        sources,
        project,
        standalone,
        standard,
        bundle_digest: budget.text(rava_stdlib::BUNDLE_DIGEST)?,
        compiler_digest: budget.text(rava_stdlib::COMPILER_DIGEST)?,
    };
    drop(originals);
    let admitted = capture.admit(configuration, retained)?;
    require(
        retained.saturating_add(admitted.peak_metadata) <= MAX_METADATA,
        "The capture and retained package exceed the metadata allowance.",
    )?;
    Ok(capture)
}
