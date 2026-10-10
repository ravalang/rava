//! Descriptor-bound reads and revalidation beneath explicitly selected local roots.
use super::{diagnostics as d, inputs::*};
use crate::package::{diagnostics as package_d, external::SourceOrigin};
use rava_host::source_files::SourceDirectory;
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore};
use std::{
    fs::{File, Metadata},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) struct OpenedLocator {
    pub path: PathBuf,
    pub node: PhysicalNode,
}

pub(super) fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}
fn same_revision(left: &Metadata, right: &Metadata) -> bool {
    identity(left) == identity(right)
        && left.len() == right.len()
        && left.mtime() == right.mtime()
        && left.mtime_nsec() == right.mtime_nsec()
        && left.ctime() == right.ctime()
        && left.ctime_nsec() == right.ctime_nsec()
        && left.nlink() == right.nlink()
        && left.mode() == right.mode()
}
fn origin_source(origin: Option<&SourceOrigin>) -> Option<&SourceSnapshot> {
    origin.map(SourceOrigin::snapshot)
}
fn input(path: &Path, origin: Option<&SourceOrigin>, requirement: &str) -> Diagnostic {
    let mut error = d::input(
        origin_source(origin),
        origin.map(SourceOrigin::span),
        "capture a local input",
        requirement,
    );
    if let Some(explanation) = error.explanation.as_mut() {
        for fact in &mut explanation.facts {
            if let rava_source::diagnostic::FactValue::Source { name, .. } = &mut fact.value {
                *name = path.display().to_string();
            }
        }
    }
    error
}
fn io(
    operation: &str,
    path: &Path,
    error: std::io::Error,
    origin: Option<&SourceOrigin>,
) -> Diagnostic {
    package_d::io(
        "E_IO",
        operation,
        path,
        error,
        origin.map(SourceOrigin::span),
    )
}

pub(super) fn observation_bytes(
    metadata: &Metadata,
    maximum: usize,
    at: Option<rava_source::Span>,
) -> Result<usize, Diagnostic> {
    #[derive(serde::Serialize)]
    struct Observation {
        device: u64,
        inode: u64,
        length: u64,
        links: u64,
        mode: u32,
        modified_seconds: i64,
        modified_nanoseconds: i64,
        changed_seconds: i64,
        changed_nanoseconds: i64,
    }
    super::identity::serialized_len(
        &Observation {
            device: metadata.dev(),
            inode: metadata.ino(),
            length: metadata.len(),
            links: metadata.nlink(),
            mode: metadata.mode(),
            modified_seconds: metadata.mtime(),
            modified_nanoseconds: metadata.mtime_nsec(),
            changed_seconds: metadata.ctime(),
            changed_nanoseconds: metadata.ctime_nsec(),
        },
        maximum,
        at,
    )
}

pub(super) fn path_charge(path: &Path) -> usize {
    // Exact locator bytes are measured as hexadecimal without allocating it.
    path.as_os_str()
        .as_bytes()
        .len()
        .saturating_mul(2)
        .saturating_add(std::mem::size_of::<PathBuf>() + 2)
}

pub(super) fn joined_path(
    root: &Path,
    child: &Path,
    at: Option<rava_source::Span>,
) -> Result<PathBuf, Diagnostic> {
    let bytes = root
        .as_os_str()
        .as_bytes()
        .len()
        .saturating_add(child.as_os_str().as_bytes().len())
        .saturating_add(1);
    let mut path = PathBuf::new();
    path.try_reserve_exact(bytes).map_err(|_| {
        d::input(
            None,
            at,
            "retain local pathname",
            "The host could not reserve the admitted local pathname storage.",
        )
    })?;
    path.push(root);
    path.push(child);
    Ok(path)
}

pub(super) fn open_locator(
    path: &Path,
    origin: Option<&SourceOrigin>,
    budget: &mut LocalMetadataBudget,
) -> Result<OpenedLocator, Diagnostic> {
    let span = origin.map(SourceOrigin::span);
    let parent = path
        .parent()
        .filter(|value| !value.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| {
            input(
                path,
                origin,
                "Select the pathname of a local manifest file.",
            )
        })?;
    // canonicalize creates at most the qualified Unix path bound. Each retained
    // path is charged independently before cloning it into the capture record.
    let scratch = 4096usize;
    budget.reserve(scratch, span)?;
    let root = std::fs::canonicalize(parent)
        .map_err(|error| io("resolve selected local root", parent, error, origin))?;
    let directory = SourceDirectory::open(&root)
        .map_err(|error| io("open selected local root", &root, error, origin))?;
    let root_metadata = directory
        .metadata()
        .map_err(|error| io("inspect opened local root", &root, error, origin))?;
    let located = std::fs::metadata(parent)
        .map_err(|error| io("recheck selected root binding", parent, error, origin))?;
    if identity(&located) != identity(&root_metadata) {
        return Err(input(
            path,
            origin,
            "The selected local root changed while its manifest was being opened.",
        ));
    }
    let file = directory.open_regular(Path::new(name)).map_err(|error| {
        io(
            "open local manifest without following links",
            path,
            error,
            origin,
        )
    })?;
    let metadata = file
        .metadata()
        .map_err(|error| io("inspect local manifest", path, error, origin))?;
    regular(&metadata, path, origin)?;
    let observations = observation_bytes(&root_metadata, budget.remaining(), span)?
        .saturating_add(observation_bytes(&metadata, budget.remaining(), span)?);
    // The node and locator each retain their own original root/file observation.
    let retained = observations
        .saturating_mul(2)
        .saturating_add(path_charge(path))
        .saturating_add(path_charge(&root))
        .saturating_add(
            std::mem::size_of::<PhysicalNode>() + std::mem::size_of::<PhysicalLocator>(),
        );
    budget.reserve(retained, span)?;
    budget.release(scratch);
    Ok(OpenedLocator {
        path: joined_path(Path::new(""), path, span)?,
        node: PhysicalNode {
            directory,
            root,
            root_metadata,
            manifest: PhysicalFile { file, metadata },
        },
    })
}

pub(super) fn regular(
    metadata: &Metadata,
    path: &Path,
    origin: Option<&SourceOrigin>,
) -> Result<(), Diagnostic> {
    if !metadata.is_file() || metadata.nlink() != 1 || metadata.mode() & 0o111 != 0 {
        return Err(input(
            path,
            origin,
            "Local source inputs must be single-link, non-executable regular files.",
        ));
    }
    Ok(())
}

pub(super) fn read_snapshot(
    file: &File,
    metadata: &Metadata,
    path: &Path,
    maximum: usize,
    budget: &mut LocalMetadataBudget,
    origin: Option<&SourceOrigin>,
) -> Result<(Arc<SourceSnapshot>, usize), Diagnostic> {
    use std::os::unix::fs::FileExt;
    regular(metadata, path, origin)?;
    let span = origin.map(SourceOrigin::span);
    if metadata.len() > maximum as u64 {
        return Err(d::limit(
            "local input bytes",
            maximum,
            usize::try_from(metadata.len()).unwrap_or(usize::MAX),
            span,
        ));
    }
    let length = usize::try_from(metadata.len())
        .map_err(|_| d::limit("local input bytes", maximum, usize::MAX, span))?;
    let storage = length.saturating_add(1);
    budget.reserve(storage, span)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(storage).map_err(|error| {
        input(
            path,
            origin,
            &format!("The host could not reserve source input storage: {error}."),
        )
    })?;
    bytes.resize(storage, 0);
    let mut count = 0;
    while count < storage {
        let got = file
            .read_at(&mut bytes[count..], count as u64)
            .map_err(|error| io("read local input", path, error, origin))?;
        if got == 0 {
            break;
        }
        count += got;
    }
    if count != length
        || !same_revision(
            metadata,
            &file
                .metadata()
                .map_err(|error| io("recheck opened input", path, error, origin))?,
        )
    {
        return Err(input(
            path,
            origin,
            "The local input changed while its original bytes were being captured.",
        ));
    }
    bytes.truncate(count);
    let lines = bytes
        .iter()
        .filter(|&&byte| matches!(byte, b'\n' | b'\r'))
        .count()
        .saturating_add(1);
    let copied = count
        .saturating_add(lines.saturating_mul(std::mem::size_of::<usize>()))
        .saturating_add(path_charge(path))
        .saturating_add(std::mem::size_of::<SourceSnapshot>());
    budget.reserve(copied, span)?;
    let source = SourceStore::default()
        .add(
            path.display().to_string(),
            &bytes,
            SourceLimit { max_bytes: maximum },
        )
        .map_err(|error| error.diagnostic(&path.display().to_string()))?;
    drop(bytes);
    budget.release(storage);
    // Transfer this reservation to checked_node after all source records are
    // present. The pending snapshots remain charged while they coexist.
    Ok((source, copied))
}

pub(super) fn verify_file(
    file: &File,
    expected_metadata: &Metadata,
    expected: &SourceSnapshot,
    path: &Path,
    origin: Option<&SourceOrigin>,
    budget: &mut LocalMetadataBudget,
) -> Result<(), Diagnostic> {
    use std::os::unix::fs::FileExt;
    let before = file
        .metadata()
        .map_err(|error| io("inspect retained local input", path, error, origin))?;
    regular(&before, path, origin)?;
    if !same_revision(expected_metadata, &before) {
        return Err(input(
            path,
            origin,
            "The selected local input has changed since capture.",
        ));
    }
    budget.reserve(4096, origin.map(SourceOrigin::span))?;
    let mut bytes = [0u8; 4096];
    let mut offset: usize = 0;
    loop {
        let length = file
            .read_at(&mut bytes, offset as u64)
            .map_err(|error| io("revalidate local input", path, error, origin))?;
        if length == 0 {
            break;
        }
        if expected
            .text()
            .as_bytes()
            .get(offset..offset.saturating_add(length))
            != Some(&bytes[..length])
        {
            return Err(input(
                path,
                origin,
                "The selected local input has changed since capture.",
            ));
        }
        offset += length;
    }
    let after = file
        .metadata()
        .map_err(|error| io("recheck local input identity", path, error, origin))?;
    if offset != expected.text().len() || !same_revision(&before, &after) {
        return Err(input(
            path,
            origin,
            "The selected local input changed during revalidation.",
        ));
    }
    budget.release(bytes.len());
    Ok(())
}

pub(super) fn revalidate(discovery: &LocalDiscovery, retained: usize) -> Result<(), Diagnostic> {
    revalidate_mode(discovery, retained, false)
}
pub(super) fn revalidate_editor(
    discovery: &LocalDiscovery,
    retained: usize,
) -> Result<(), Diagnostic> {
    revalidate_mode(discovery, retained, true)
}
fn revalidate_mode(
    discovery: &LocalDiscovery,
    retained: usize,
    application_preview: bool,
) -> Result<(), Diagnostic> {
    let mut budget = LocalMetadataBudget::from_retained(
        discovery.metadata_bytes.saturating_add(retained),
        None,
    )?;
    for locator in &discovery.locators {
        let before = budget.used();
        let opened = open_locator(&locator.path, locator.origin.as_ref(), &mut budget)?;
        if identity(&opened.node.root_metadata) != identity(&locator.root_metadata)
            || identity(&opened.node.manifest.metadata) != identity(&locator.manifest_metadata)
        {
            return Err(input(
                &locator.path,
                locator.origin.as_ref(),
                "This dependency locator now selects a different local root or manifest.",
            ));
        }
        let node = &discovery.nodes[locator.node.0 as usize];
        verify_file(
            &opened.node.manifest.file,
            &locator.manifest_metadata,
            &node.manifest_source,
            &locator.path,
            locator.origin.as_ref(),
            &mut budget,
        )?;
        drop(opened);
        budget.release(budget.used() - before);
    }
    for node in &discovery.nodes {
        if application_preview && node.role() == LocalRole::Application {
            continue;
        }
        let physical = node.physical.as_ref().ok_or_else(|| {
            d::input(
                Some(&node.manifest_source),
                node.manifest_source.span(0..0).ok(),
                "revalidate local sources",
                "Physical revalidation requires the original opened source handles.",
            )
        })?;
        for source in &node.files {
            let span = node
                .manifest
                .source(&node.manifest_source, source.path.as_str())
                .and_then(|row| row.span)
                .or_else(|| node.manifest_source.span(0..0).ok())
                .expect("original manifest anchor");
            let origin = SourceOrigin::new(node.manifest_source.clone(), span)
                .expect("original manifest span");
            let file = physical
                .directory
                .open_regular(Path::new(source.path.as_str()))
                .map_err(|error| {
                    io(
                        "reopen captured local source",
                        Path::new(source.path.as_str()),
                        error,
                        Some(&origin),
                    )
                })?;
            let expected = source.physical.as_ref().ok_or_else(|| {
                input(
                    Path::new(source.path.as_str()),
                    Some(&origin),
                    "Physical source identity is absent from this capture.",
                )
            })?;
            let retained_metadata = expected.file.metadata().map_err(|error| {
                io(
                    "inspect retained source handle",
                    Path::new(source.path.as_str()),
                    error,
                    Some(&origin),
                )
            })?;
            if !same_revision(&expected.metadata, &retained_metadata) {
                return Err(input(
                    Path::new(source.path.as_str()),
                    Some(&origin),
                    "The retained source handle changed since capture.",
                ));
            }
            verify_file(
                &file,
                &expected.metadata,
                &source.source,
                Path::new(source.path.as_str()),
                Some(&origin),
                &mut budget,
            )?;
        }
        // Native inputs keep their captured filesystem identity; a build
        // re-hashes each staged copy against the plan.
        for native in &node.native {
            let path = Path::new(native.path.as_str());
            let file = physical
                .directory
                .open_regular(path)
                .map_err(|error| io("reopen captured native input", path, error, None))?;
            let observed = file
                .metadata()
                .map_err(|error| io("inspect captured native input", path, error, None))?;
            let expected = native.physical.as_ref().ok_or_else(|| {
                input(
                    path,
                    None,
                    "Physical native input identity is absent from this capture.",
                )
            })?;
            if !same_revision(&expected.metadata, &observed) || observed.len() != native.length {
                return Err(input(
                    path,
                    None,
                    "This native input changed since capture.",
                ));
            }
        }
    }
    Ok(())
}
