//! Closed capture transport admission before owned record construction.
use super::*;
mod document;
use document::{Document, Value};

#[cfg(test)]
pub(super) fn version(bytes: &[u8]) -> Result<u32, Diagnostic> {
    document::version(bytes, MAX_ENCODED)
}
impl Capture2 {
    /// Read the closed transport using the exact host-admitted Configuration.
    /// `retained_metadata_bytes` covers caller metadata other than Configuration.
    pub fn decode(
        bytes: &[u8],
        configuration: &CheckedConfiguration,
        retained_metadata_bytes: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        decode(bytes, configuration, retained_metadata_bytes).map_err(|error| vec![error])
    }
}
fn index(value: Value<'_>) -> Result<usize, Diagnostic> {
    usize::try_from(value.number()?).map_err(|_| invalid("A captured source index exceeds usize."))
}
fn integer(value: Value<'_>) -> Result<u32, Diagnostic> {
    u32::try_from(value.number()?).map_err(|_| invalid("A captured node index exceeds u32."))
}
fn mark(
    classes: &mut [SourceClass],
    value: Value<'_>,
    class: SourceClass,
) -> Result<(), Diagnostic> {
    let class_at = classes
        .get_mut(index(value)?)
        .ok_or_else(|| invalid("A captured source reference is outside its source table."))?;
    require(
        *class_at == SourceClass::Unused,
        "A captured physical source has exactly one role.",
    )?;
    *class_at = class;
    Ok(())
}
fn classify(root: Value<'_>, budget: &mut Budget) -> Result<Vec<SourceClass>, Diagnostic> {
    let sources = root.field("sources")?.array(MAX_SOURCES)?;
    let mut classes = budget.vector(sources.len())?;
    classes.resize(sources.len(), SourceClass::Unused);
    let project = root.field("project")?;
    let standalone = root.field("standalone")?;
    require(
        project.is_null() != standalone.is_null(),
        "A capture has exactly one project or standalone source.",
    )?;
    if !project.is_null() {
        project.fields(&["root", "nodes", "edges", "graph"])?;
        require(
            project.field("root")?.number()? == 0,
            "The captured Application node is zero.",
        )?;
        let nodes = project.field("nodes")?.array(MAX_NODES)?;
        require(
            nodes.len() > 0,
            "A captured project needs its Application node.",
        )?;
        for (at, node) in nodes.enumerate() {
            node.fields(&["id", "manifest", "files", "input_digest", "instance"])?;
            require(
                index(node.field("id")?)? == at,
                "Captured node IDs must be dense.",
            )?;
            mark(&mut classes, node.field("manifest")?, SourceClass::Manifest)?;
            for file in node.field("files")?.array(256)? {
                file.fields(&["path", "source"])?;
                mark(&mut classes, file.field("source")?, SourceClass::Project)?;
            }
        }
        for edge in project.field("edges")?.array(4096)? {
            edge.fields(&["from", "alias", "to"])?;
        }
    } else {
        standalone.fields(&["source", "domain"])?;
        mark(
            &mut classes,
            standalone.field("source")?,
            SourceClass::Project,
        )?;
    }
    for standard in root.field("standard")?.array(64)? {
        standard.fields(&["domain", "path", "source"])?;
        mark(
            &mut classes,
            standard.field("source")?,
            SourceClass::Standard,
        )?;
    }
    let mut project_bytes = 0usize;
    let mut standard_bytes = 0usize;
    let mut manifest_bytes = 0usize;
    for (source, class) in root.field("sources")?.array(MAX_SOURCES)?.zip(&classes) {
        source.fields(&["id", "original", "name", "text", "digest"])?;
        source.field("original")?.fields(&["file", "revision"])?;
        let length = source.field("text")?.text_len()?;
        match class {
            SourceClass::Unused => return Err(invalid("Every captured source must have a role.")),
            SourceClass::Manifest => manifest_bytes = manifest_bytes.saturating_add(length),
            SourceClass::Project => project_bytes = project_bytes.saturating_add(length),
            SourceClass::Standard => standard_bytes = standard_bytes.saturating_add(length),
        }
    }
    require(
        project_bytes <= MAX_PROJECT
            && standard_bytes <= MAX_STANDARD
            && manifest_bytes <= MAX_METADATA - budget.used,
        "The captured source arenas exceed their byte limits.",
    )?;
    Ok(classes)
}
fn decode(
    bytes: &[u8],
    configuration: &CheckedConfiguration,
    retained: usize,
) -> Result<Capture2, Diagnostic> {
    require(
        bytes.len() <= MAX_ENCODED,
        "The captured JSON exceeds its transport limit.",
    )?;
    let retained = retained
        .saturating_add(configuration.metadata_bytes())
        .saturating_add(2 * size_of::<usize>());
    let mut budget = Budget::new(retained)?;
    let document = Document::parse(bytes, &mut budget)?;
    let root = document.root();
    root.fields(&[
        "schema",
        "version",
        "identity_profile",
        "root",
        "configuration",
        "sources",
        "project",
        "standalone",
        "standard",
        "bundle_digest",
        "compiler_digest",
    ])?;
    require(
        root.field("schema")?.matches("rava.compiler-input")?
            && root.field("version")?.number()? == 2
            && root.field("identity_profile")?.matches("resolved-v2")?,
        "The capture schema or identity profile differs.",
    )?;
    require(
        root.field("compiler_digest")?
            .matches(rava_stdlib::COMPILER_DIGEST)?
            && root
                .field("bundle_digest")?
                .matches(rava_stdlib::BUNDLE_DIGEST)?,
        "The capture belongs to a different compiler or Standard bundle.",
    )?;
    let configured = root.field("configuration")?;
    configured.fields(&["canonical", "digest", "catalog_digest"])?;
    let canonical = std::str::from_utf8(configuration.canonical_bytes())
        .map_err(|_| invalid("The retained Configuration document must be UTF-8."))?;
    require(
        configured.field("canonical")?.matches(canonical)?
            && configured
                .field("digest")?
                .matches(configuration.digest().as_str())?
            && configured
                .field("catalog_digest")?
                .matches(configuration.catalog().digest().as_str())?,
        "The capture requires its exact retained Configuration and catalog.",
    )?;
    let classes = classify(root, &mut budget)?;
    budget.add(size_of::<Capture2>())?;
    let pathname = root.field("root")?.array(MAX_NAME)?;
    let mut root_bytes = budget.vector(pathname.len())?;
    for byte in pathname {
        let byte = u8::try_from(byte.number()?)
            .map_err(|_| invalid("The captured root pathname needs bytes."))?;
        require(
            byte != 0,
            "The captured root pathname contains a null byte.",
        )?;
        root_bytes.push(byte);
    }
    let sources = originals(root.field("sources")?, &classes, &mut budget)?;
    let project = project(root.field("project")?, &mut budget)?;
    let standalone = standalone(root.field("standalone")?, &mut budget)?;
    let values = root.field("standard")?.array(64)?;
    let mut standard = budget.vector(values.len())?;
    for value in values {
        standard.push(Standard {
            domain: value.field("domain")?.text(MAX_NAME, Some(&mut budget))?,
            path: value.field("path")?.text(MAX_NAME, Some(&mut budget))?,
            source: index(value.field("source")?)?,
        });
    }
    let capture = Capture2 {
        schema: root.field("schema")?.text(19, Some(&mut budget))?,
        version: 2,
        identity_profile: root
            .field("identity_profile")?
            .text(11, Some(&mut budget))?,
        root: root_bytes,
        configuration: Configuration {
            canonical: configured
                .field("canonical")?
                .text(MAX_METADATA, Some(&mut budget))?,
            digest: configured.field("digest")?.text(64, Some(&mut budget))?,
            catalog_digest: configured
                .field("catalog_digest")?
                .text(64, Some(&mut budget))?,
        },
        sources,
        project,
        standalone,
        standard,
        bundle_digest: root.field("bundle_digest")?.text(64, Some(&mut budget))?,
        compiler_digest: root.field("compiler_digest")?.text(64, Some(&mut budget))?,
    };
    drop(classes);
    drop(document);
    capture.admit(configuration, retained)?;
    Ok(capture)
}
fn originals(
    value: Value<'_>,
    classes: &[SourceClass],
    budget: &mut Budget,
) -> Result<Vec<Original>, Diagnostic> {
    let values = value.array(MAX_SOURCES)?;
    let mut sources = budget.vector(values.len())?;
    let mut project_bytes = 0usize;
    let mut standard_bytes = 0usize;
    for (value, class) in values.zip(classes) {
        let original = value.field("original")?;
        let text = match class {
            SourceClass::Manifest => value.field("text")?.text(MAX_METADATA, Some(budget))?,
            SourceClass::Project | SourceClass::Standard => {
                let (total, limit) = if *class == SourceClass::Project {
                    (&mut project_bytes, MAX_PROJECT)
                } else {
                    (&mut standard_bytes, MAX_STANDARD)
                };
                let text = value
                    .field("text")?
                    .text(limit.saturating_sub(*total), None)?;
                *total = total.saturating_add(text.capacity());
                require(
                    *total <= limit,
                    "The captured source allocation exceeds its arena.",
                )?;
                text
            }
            SourceClass::Unused => return Err(invalid("Every captured source must have a role.")),
        };
        sources.push(Original {
            id: index(value.field("id")?)?,
            original: OriginalId {
                file: original.field("file")?.number()?,
                revision: original.field("revision")?.number()?,
            },
            name: value.field("name")?.text(MAX_NAME, Some(budget))?,
            text,
            digest: value.field("digest")?.text(64, Some(budget))?,
        });
    }
    Ok(sources)
}
fn project(value: Value<'_>, budget: &mut Budget) -> Result<Option<Project>, Diagnostic> {
    if value.is_null() {
        return Ok(None);
    }
    let values = value.field("nodes")?.array(MAX_NODES)?;
    let mut nodes = budget.vector(values.len())?;
    for node in values {
        let values = node.field("files")?.array(256)?;
        let mut files = budget.vector(values.len())?;
        for file in values {
            files.push(File {
                path: file.field("path")?.text(MAX_NAME, Some(budget))?,
                source: index(file.field("source")?)?,
            });
        }
        nodes.push(Node {
            id: integer(node.field("id")?)?,
            manifest: index(node.field("manifest")?)?,
            files,
            input_digest: node.field("input_digest")?.text(64, Some(budget))?,
            instance: node.field("instance")?.text(64, Some(budget))?,
        });
    }
    let values = value.field("edges")?.array(4096)?;
    let mut edges = budget.vector(values.len())?;
    for edge in values {
        edges.push(Edge {
            from: integer(edge.field("from")?)?,
            alias: edge.field("alias")?.text(4096, Some(budget))?,
            to: integer(edge.field("to")?)?,
        });
    }
    Ok(Some(Project {
        root: integer(value.field("root")?)?,
        nodes,
        edges,
        graph: value.field("graph")?.text(MAX_METADATA, Some(budget))?,
    }))
}
fn standalone(value: Value<'_>, budget: &mut Budget) -> Result<Option<Standalone>, Diagnostic> {
    if value.is_null() {
        return Ok(None);
    }
    let domain = value.field("domain")?;
    Ok(Some(Standalone {
        source: index(value.field("source")?)?,
        domain: if domain.is_null() {
            None
        } else {
            Some(domain.text(MAX_NAME, Some(budget))?)
        },
    }))
}
#[cfg(test)]
mod tests;
