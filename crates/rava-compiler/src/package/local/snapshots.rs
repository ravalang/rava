//! Immutable original-input admission shared by captures and diagnostic trials.
use super::{
    captured_manifest::CaptureMode,
    diagnostics as d,
    identity::{storage, vector},
    inputs::{
        CapturedLocalNode, LocalDiscovery, LocalMetadataBudget, LocalNode, MAX_PHYSICAL_NODES,
        checked_edges, checked_node_with_manifest, snapshot_metadata,
    },
};
use crate::package::external::{MAX_DIRECT_EDGES, MAX_MODULES};
use rava_source::{Diagnostic, SourceSnapshot, Span};

pub(crate) struct SnapshotNodeInput {
    pub manifest: SourceSnapshot,
    pub files: Vec<(String, SourceSnapshot)>,
    pub local_edges: Vec<(String, u32)>,
}
/// One retained native input: its path, length and SHA-256 as captured, and
/// a declaration's JSON. Restoring a request attaches these identities; other
/// native bytes are not kept.
pub(crate) struct NativeIdentity {
    pub path: String,
    pub length: u64,
    pub digest: rava_source::package_identity::Digest,
    pub source: Option<SourceSnapshot>,
}
fn failure(at: Option<Span>, detail: &str) -> Diagnostic {
    d::input(None, at, "restore captured inputs", detail)
}
fn file_storage(input: &SnapshotNodeInput) -> usize {
    input.files.iter().fold(
        input
            .manifest
            .text()
            .len()
            .saturating_add(snapshot_metadata(&input.manifest))
            .saturating_add(storage::<(String, SourceSnapshot)>(input.files.capacity())),
        |n, (path, source)| {
            n.saturating_add(path.capacity())
                .saturating_add(snapshot_metadata(source))
        },
    )
}
fn edge_storage(input: &SnapshotNodeInput) -> usize {
    input.local_edges.iter().fold(
        storage::<(String, u32)>(input.local_edges.capacity()),
        |n, (name, _)| n.saturating_add(name.capacity()),
    )
}
/// Existing owned transport rows stay live while Configuration/context admission runs.
pub(super) fn pending_storage(input: &[SnapshotNodeInput], capacity: usize) -> usize {
    input
        .iter()
        .fold(storage::<SnapshotNodeInput>(capacity), |n, node| {
            n.saturating_add(file_storage(node))
                .saturating_add(edge_storage(node))
        })
}

pub(crate) fn admit_snapshots(
    input: Vec<SnapshotNodeInput>,
    retained_bytes: usize,
) -> Result<LocalDiscovery, Diagnostic> {
    admit_snapshots_mode(input, retained_bytes, CaptureMode::Ordinary)
}
pub(super) fn admit_snapshots_mode(
    input: Vec<SnapshotNodeInput>,
    retained_bytes: usize,
    mode: CaptureMode<'_>,
) -> Result<LocalDiscovery, Diagnostic> {
    let at = input.first().and_then(|node| node.manifest.span(0..0).ok());
    if input.is_empty() || input.len() > MAX_PHYSICAL_NODES {
        return Err(failure(
            at,
            "A capture needs one root and a bounded complete set of nodes.",
        ));
    }
    let mut budget = LocalMetadataBudget::from_retained(retained_bytes, at)?;
    let input_headers = storage::<SnapshotNodeInput>(input.capacity());
    budget.reserve(input_headers, at)?;
    for node in &input {
        if node.files.len() > MAX_MODULES || node.local_edges.len() > MAX_DIRECT_EDGES {
            return Err(failure(
                at,
                "A captured node exceeds its module or dependency bound.",
            ));
        }
        if node.manifest.name().len() > 16_384
            || node
                .files
                .iter()
                .any(|(path, source)| path.len() > 16_384 || source.name().len() > 16_384)
            || node.local_edges.iter().any(|(name, _)| name.len() > 4096)
        {
            return Err(failure(
                at,
                "Captured source names, paths and aliases must fit their limits.",
            ));
        }
        budget.reserve(file_storage(node).saturating_add(edge_storage(node)), at)?;
    }
    let mut nodes = vector::<CapturedLocalNode>(input.len(), &mut budget, at)?;
    let mut maps = vector::<Vec<(String, u32)>>(input.len(), &mut budget, at)?;
    let map_headers = storage::<Vec<(String, u32)>>(maps.capacity());
    let mut map_bytes = map_headers;
    let mut source_bytes = 0;
    for (index, input) in input.into_iter().enumerate() {
        let files = file_storage(&input);
        let edges = edge_storage(&input);
        let id = LocalNode(index as u32);
        let manifest = mode.parse(id, &input.manifest, &mut budget)?;
        let node = checked_node_with_manifest(
            id,
            input.manifest,
            manifest,
            input.files,
            &mut budget,
            &mut source_bytes,
            0,
        )?;
        // Input file buffers have now been consumed. The returned node's slot
        // replaces its already reserved output-vector slot.
        budget.release(files.saturating_add(std::mem::size_of::<CapturedLocalNode>()));
        // Unique edge names are checked before lookup can hide a duplicate row.
        let mut local_edges = input.local_edges;
        local_edges.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if local_edges.windows(2).any(|rows| rows[0].0 == rows[1].0) {
            return Err(failure(
                at,
                "Each captured dependency alias must occur exactly once.",
            ));
        }
        map_bytes = map_bytes.saturating_add(edges);
        maps.push(local_edges);
        nodes.push(node);
    }
    budget.release(input_headers);
    let originals = nodes.iter().fold(0usize, |count, node| {
        count.saturating_add(1 + node.files().len())
    });
    let mut identities = vector(originals, &mut budget, at)?;
    let identity_storage =
        storage::<(rava_source::FileId, rava_source::RevisionId)>(identities.capacity());
    for node in &nodes {
        identities.push((
            node.manifest_source().file(),
            node.manifest_source().revision(),
        ));
        identities.extend(
            node.files()
                .iter()
                .map(|file| (file.source().file(), file.source().revision())),
        );
    }
    identities.sort_unstable();
    if identities.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(failure(
            at,
            "Each captured manifest or module needs its own original source identity.",
        ));
    }
    drop(identities);
    budget.release(identity_storage);
    let edges = checked_edges(&nodes, &maps, &mut budget)?;
    drop(maps);
    budget.release(map_bytes);
    Ok(LocalDiscovery {
        nodes,
        edges,
        locators: Vec::new(),
        metadata_bytes: budget.used(),
        source_bytes,
    })
}

/// Rebuild one checked capture with a replacement original. All other sources
/// retain their original handles; physical authority remains with the caller.
pub(crate) fn replace_source(
    discovery: &LocalDiscovery,
    original: &SourceSnapshot,
    replacement: &SourceSnapshot,
    retained: usize,
) -> Result<LocalDiscovery, Diagnostic> {
    use super::identity::copy_string;
    let at = original.span(0..0).ok();
    let mut budget = LocalMetadataBudget::from_retained(retained, at)?;
    let mut input = vector(discovery.nodes().len(), &mut budget, at)?;
    let mut matches = 0usize;
    let mut edges = discovery.edges().iter().peekable();
    for node in discovery.nodes() {
        budget.reserve(
            node.manifest_source()
                .text()
                .len()
                .saturating_add(snapshot_metadata(node.manifest_source())),
            at,
        )?;
        let mut files = vector(node.files().len(), &mut budget, at)?;
        for file in node.files() {
            let source = if file.source().file() == original.file()
                && file.source().revision() == original.revision()
            {
                if file.source().text() != original.text() {
                    return Err(failure(
                        at,
                        "The edited source differs from its captured original.",
                    ));
                }
                matches += 1;
                replacement
            } else {
                file.source()
            };
            budget.reserve(snapshot_metadata(source), at)?;
            files.push((
                copy_string(file.path().as_str(), &mut budget, at)?,
                source.clone(),
            ));
        }
        let mut local_edges = vector(node.manifest().dependencies.len(), &mut budget, at)?;
        while let Some(edge) = edges.next_if(|edge| edge.from() == node.id()) {
            local_edges.push((
                copy_string(edge.alias().as_str(), &mut budget, at)?,
                edge.to().number(),
            ));
        }
        input.push(SnapshotNodeInput {
            manifest: node.manifest_source().clone(),
            files,
            local_edges,
        });
    }
    if matches != 1 {
        return Err(failure(
            at,
            "The edit must select exactly one captured original source.",
        ));
    }
    admit_snapshots(input, retained)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::external::{Digest, MAX_METADATA_BYTES};
    use crate::package::local::{LocalIdentityContext, identify_local};
    use rava_source::{SourceLimit, SourceStore};
    const PROJECT: &str = "[project]\nname='captured'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
    fn source(name: &str, text: &str) -> SourceSnapshot {
        SourceStore::default()
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
            .as_ref()
            .clone()
    }
    fn single() -> Vec<SnapshotNodeInput> {
        vec![SnapshotNodeInput {
            manifest: source(
                "/unavailable/app/rava.toml",
                &format!("{PROJECT}[modules]\nApp='main.rava'\n"),
            ),
            files: vec![(
                "main.rava".into(),
                source(
                    "/unavailable/app/main.rava",
                    "domain App\ndef main() ret Int =\n  return 42\n",
                ),
            )],
            local_edges: vec![],
        }]
    }
    fn copies() -> Vec<SnapshotNodeInput> {
        let mut inputs = single();
        inputs[0].manifest = source(
            "/unavailable/app/rava.toml",
            &format!(
                "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Left]\npath='../left/rava.toml'\n[dependencies.Right]\npath='../right/rava.toml'\n"
            ),
        );
        inputs[0].local_edges = vec![("Left".into(), 1), ("Right".into(), 2)];
        for name in ["left", "right"] {
            inputs.push(SnapshotNodeInput {
                manifest:source(&format!("/unavailable/{name}/rava.toml"), &format!("{PROJECT}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n")),
                files: vec![("main.rava".into(),source(&format!("/unavailable/{name}/main.rava"),"domain Library\npublic def answer() ret Int =\n  return 21\n"))],
                local_edges:vec![],
            });
        }
        inputs
    }
    fn context() -> LocalIdentityContext {
        LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn immutable_inputs_rebuild_without_paths_and_refuse_physical_authority() {
        let input = admit_snapshots(single(), 0).unwrap();
        assert!(super::super::revalidate(&input).is_err());
        let identities = identify_local(&input, &context()).unwrap();
        let package = crate::package::Package::from_local_capture(
            std::sync::Arc::new(input),
            identities,
            &crate::standard::StandardContext::from_root("/unavailable/standard"),
        )
        .unwrap();
        let compiled = package.compile(None).unwrap();
        assert_eq!(
            rava_reference::execute(&compiled, Default::default())
                .unwrap()
                .output,
            "42\n"
        );
    }
    #[test]
    fn replacing_one_equal_copy_recomputes_only_its_original_bytes_and_ancestors() {
        let input = admit_snapshots(copies(), 0).unwrap();
        let before = identify_local(&input, &context()).unwrap();
        assert_eq!(
            before.nodes()[1].instance_digest(),
            before.nodes()[2].instance_digest()
        );
        let original = input.nodes()[2].files()[0].source();
        let replacement = source(
            original.name(),
            "# café\r\ndomain Library\r\npublic def answer() ret Int =\r\n  return 22\r\n",
        );
        let revised =
            replace_source(&input, original, &replacement, input.metadata_bytes()).unwrap();
        let after = identify_local(&revised, &context()).unwrap();
        assert_eq!(
            before.nodes()[1].instance_digest(),
            after.nodes()[1].instance_digest()
        );
        assert_ne!(
            before.nodes()[2].instance_digest(),
            after.nodes()[2].instance_digest()
        );
        assert_ne!(before.root(), after.root());
        assert_eq!(
            revised.nodes()[2].files()[0].source().file(),
            replacement.file()
        );
        assert_eq!(
            revised.nodes()[1].files()[0].source().file(),
            input.nodes()[1].files()[0].source().file()
        );
        assert_eq!(input.nodes()[2].files()[0].source().text(), original.text());
    }
    #[test]
    fn immutable_membership_and_live_budget_boundaries_reject_before_publication() {
        assert!(admit_snapshots(vec![], 0).is_err());
        let mut missing = single();
        missing[0].files.clear();
        assert!(admit_snapshots(missing, 0).is_err());
        let mut extra = single();
        extra[0]
            .files
            .push(("other.rava".into(), source("other", "domain Other\n")));
        assert!(admit_snapshots(extra, 0).is_err());
        let mut same_original = copies();
        same_original[2].files[0].1 = same_original[1].files[0].1.clone();
        assert!(admit_snapshots(same_original, 0).is_err());
        let mut same_manifest = copies();
        same_manifest[2].manifest = same_manifest[1].manifest.clone();
        assert!(admit_snapshots(same_manifest, 0).is_err());
        let mut manifest_as_module = single();
        manifest_as_module[0].files[0].1 = manifest_as_module[0].manifest.clone();
        assert!(admit_snapshots(manifest_as_module, 0).is_err());
        let mut duplicate = copies();
        duplicate[0].local_edges[1].0 = "Left".into();
        assert!(admit_snapshots(duplicate, 0).is_err());
        let mut unreachable = copies();
        unreachable[0].local_edges[1].1 = 1;
        assert!(admit_snapshots(unreachable, 0).is_err());
        let mut low = 0;
        let mut high = MAX_METADATA_BYTES;
        while low + 1 < high {
            let middle = low + (high - low) / 2;
            if admit_snapshots(single(), middle).is_ok() {
                low = middle
            } else {
                high = middle
            }
        }
        assert!(admit_snapshots(single(), low).is_ok());
        assert!(admit_snapshots(single(), low + 1).is_err());
    }
}
