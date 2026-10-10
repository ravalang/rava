//! Reconstruct one retained request from pinned original objects.
use super::*;
use crate::package::{
    MAX_PACKAGE_BYTES, Package,
    external::{MAX_DIRECT_EDGES, MAX_EDGES, MAX_MANIFEST_BYTES, MAX_MODULES},
    local::{
        configured_capture::ConfiguredLocalCapture,
        immutable::{CapturedStandardInput, admit_configuration_identity},
        inputs::{MAX_PHYSICAL_NODES, canonical_string_bytes, snapshot_metadata},
        materialized::CapturedStandard,
        snapshots::{NativeIdentity, SnapshotNodeInput},
    },
};
use rava_host::source_files::store::{InputPin, InputStore, ObjectClass, PinnedInput, StoreError};
use rava_source::{SourceLimit, SourceSnapshot, SourceStore, canonical_input::Value};
use std::sync::Arc;

pub(crate) struct StoredLocalRequest {
    input: PinnedInput,
    digest: Digest,
    configuration: Digest,
    metadata_bytes: usize,
}
pub(crate) struct RestoredLocalInputs {
    package: Package,
    _request: StoredLocalRequest,
    _pins: Vec<InputPin>,
}
/// Borrowed syntax indexes; the owning request keeps its cache object pinned.
pub(crate) struct StoredRequestView<'a> {
    document: Document<'a>,
    metadata_bytes: usize,
}
impl StoredRequestView<'_> {
    pub(crate) fn previous(&self) -> Value<'_> {
        self.document
            .root()
            .field("value")
            .and_then(|v| v.field("previous"))
            .expect("admitted request shape")
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}

fn need(valid: bool, detail: &'static str) -> Result<(), InputError> {
    valid.then_some(()).ok_or(InputError(detail))
}
fn digest(value: Value<'_>) -> Result<&str, InputError> {
    let text = value.ascii()?;
    need(
        rava_source::identity::valid_digest(text),
        "A retained input digest is invalid.",
    )?;
    Ok(text)
}
fn array(value: Value<'_>, maximum: usize) -> Result<(), InputError> {
    value.array()?;
    need(
        value.count() <= maximum,
        "A retained input array exceeds its record limit.",
    )
}
fn shape(value: Value<'_>, budget: &mut Budget) -> Result<(), Diagnostic> {
    let read = |budget: &mut Budget| -> Result<(), InputError> {
        value.fields(&["schema", "value", "version"])?;
        need(
            value.field("schema")?.ascii()? == "rava.resolve-request"
                && value.field("version")?.number()? == 1,
            "This retained object requires the local request schema.",
        )?;
        let value = value.field("value")?;
        value.fields(&[
            "compatibility",
            "context",
            "local_snapshots",
            "previous",
            "root_manifest_digest",
            "selected_build_configuration_digest",
            "selection",
            "sources",
        ])?;
        array(value.field("compatibility")?, 0)?;
        array(value.field("sources")?, 0)?;
        digest(value.field("root_manifest_digest")?)?;
        digest(value.field("selected_build_configuration_digest")?)?;
        let context = value.field("context")?;
        context.fields(&["expected_standard_bundle_digest", "language_profile"])?;
        digest(context.field("expected_standard_bundle_digest")?)?;
        need(
            context.field("language_profile")?.text_len()? <= 4096,
            "The retained language profile exceeds its bound.",
        )?;
        let selection = value.field("selection")?;
        selection.fields(&["kind"])?;
        let previous = value.field("previous")?;
        need(
            selection.field("kind")?.ascii()? == if previous.null() { "fresh" } else { "retain" },
            "Retained selection must agree with its previous graph.",
        )?;
        if !previous.null() {
            use crate::package::lock::v3::GraphShapeError;
            crate::package::lock::v3::admit_graph_shape(previous, budget.inner.used()).map_err(
                |error| match error {
                    GraphShapeError::Input(error) => error,
                    GraphShapeError::Metadata(observed) => {
                        budget.failure = Some(super::super::diagnostics::limit(
                            "local input metadata bytes",
                            MAX_METADATA_BYTES,
                            observed,
                            budget.at,
                        ));
                        InputError("Retained graph metadata exceeds its allowance.")
                    }
                },
            )?;
        }
        let nodes = value.field("local_snapshots")?;
        array(nodes, MAX_PHYSICAL_NODES)?;
        need(
            nodes.count() > 0,
            "The retained request needs its root node.",
        )?;
        let (mut edges, mut bytes) = (0usize, 0usize);
        for (index, node) in nodes.array()?.enumerate() {
            // A node with native inputs lists them after its manifest.
            let native = node
                .fields(&[
                    "files",
                    "input_digest",
                    "local_edges",
                    "manifest",
                    "native",
                    "node",
                ])
                .is_ok();
            if !native {
                node.fields(&["files", "input_digest", "local_edges", "manifest", "node"])?;
            } else {
                let rows = node.field("native")?;
                array(rows, crate::package::manifest::MAX_NATIVE_INPUTS)?;
                need(
                    rows.count() > 0,
                    "A retained native input list is present only when nonempty.",
                )?;
                let mut previous: Option<String> = None;
                for row in rows.array()? {
                    row.fields(&["declaration", "digest", "length", "path"])?;
                    row.field("declaration")?.boolean()?;
                    digest(row.field("digest")?)?;
                    let path = row.field("path")?;
                    need(
                        path.text_len()? <= 16_384,
                        "A retained native input path exceeds its bound.",
                    )?;
                    let path = path.ascii().unwrap_or_default().to_string();
                    need(
                        previous.as_ref().is_none_or(|previous| *previous < path),
                        "Retained native inputs must be sorted and unique.",
                    )?;
                    previous = Some(path);
                    let length = row.field("length")?.number()?;
                    need(
                        !row.field("declaration")?.boolean()?
                            || length <= rava_source::native::MAX_DECLARATION_BYTES as u64,
                        "A retained native declaration exceeds its byte limit.",
                    )?;
                }
            }
            need(
                node.field("node")?.number()? == index as u64,
                "Retained physical nodes must use consecutive identifiers.",
            )?;
            digest(node.field("input_digest")?)?;
            need(
                node.field("manifest")?.text_len()? <= MAX_MANIFEST_BYTES,
                "The retained manifest exceeds its byte limit.",
            )?;
            let files = node.field("files")?;
            array(files, MAX_MODULES)?;
            for file in files.array()? {
                file.fields(&["digest", "length", "path"])?;
                digest(file.field("digest")?)?;
                need(
                    file.field("path")?.text_len()? <= 16_384,
                    "A retained source path exceeds its bound.",
                )?;
                let length = usize::try_from(file.field("length")?.number()?)
                    .map_err(|_| InputError("A retained source length exceeds the host range."))?;
                bytes = bytes.saturating_add(length);
                need(
                    bytes <= MAX_PACKAGE_BYTES,
                    "Retained project sources exceed their byte limit.",
                )?;
            }
            let local = node.field("local_edges")?;
            array(local, MAX_DIRECT_EDGES)?;
            edges = edges.saturating_add(local.count());
            need(
                edges <= MAX_EDGES,
                "Retained local edges exceed their count limit.",
            )?;
            for edge in local.array()? {
                edge.fields(&["alias", "node"])?;
                need(
                    edge.field("alias")?.text_len()? <= 4096
                        && edge.field("node")?.number()? < nodes.count() as u64,
                    "A retained local edge needs a bounded alias and existing physical target.",
                )?;
            }
        }
        Ok(())
    };
    read(budget).map_err(|error| {
        budget
            .failure
            .take()
            .unwrap_or_else(|| invalid(budget.at, error.0))
    })
}
fn cached(at: Option<Span>, error: StoreError) -> Diagnostic {
    use rava_host::source_files::store::StoreFailure;
    let detail = match error.failure {
        StoreFailure::Missing => "A required retained input is missing from the selected cache.",
        StoreFailure::Invalid => {
            "Retained inputs require private owned regular files and directories."
        }
        StoreFailure::Changed => "A retained input changed while Rava was reading it.",
        StoreFailure::Integrity => {
            "A retained input differs from its recorded digest or byte length."
        }
        StoreFailure::Limit => "A retained input exceeds its admitted byte allowance.",
        StoreFailure::Io(_) => "The host could not read a required retained input.",
    };
    invalid(at, detail)
}
fn decoded(value: Value<'_>, budget: &mut Budget) -> Result<String, Diagnostic> {
    value.text(budget).map_err(|e| {
        budget
            .failure
            .take()
            .unwrap_or_else(|| invalid(budget.at, e.0))
    })
}
impl StoredLocalRequest {
    /// `retained` excludes this request and the store's temporary read allowance.
    pub(crate) fn open(
        store: &InputStore,
        key: &str,
        retained: usize,
        at: Option<Span>,
    ) -> Result<Self, Diagnostic> {
        let mut budget = Budget::new(MAX_METADATA_BYTES.saturating_sub(retained), at)?;
        if retained > MAX_METADATA_BYTES {
            return Err(invalid(at, "Retained metadata exceeds its allowance."));
        }
        let fixed = store.publication_metadata_bytes();
        budget.reserve(size_of::<Self>().saturating_add(fixed))?;
        let limit = MAX_WIRE.min(budget.inner.remaining());
        let input = store
            .read_bounded(ObjectClass::Object, key, limit)
            .map_err(|e| cached(at, e))?;
        budget.reserve(input.capacity())?;
        let document = budget.parse(input.bytes())?;
        shape(document.root(), &mut budget)?;
        let configuration = digest(
            document
                .root()
                .field("value")
                .and_then(|v| v.field("selected_build_configuration_digest"))
                .map_err(|e| invalid(at, e.0))?,
        )
        .map_err(|e| invalid(at, e.0))?;
        let configuration =
            Digest::try_from(identity::copy_string(configuration, &mut budget.inner, at)?)
                .map_err(|e| invalid(at, e.0))?;
        let digest = Digest::try_from(identity::copy_string(key, &mut budget.inner, at)?)
            .map_err(|e| invalid(at, e.0))?;
        budget.release_document(document);
        budget.inner.release(fixed);
        Ok(Self {
            input,
            digest,
            configuration,
            metadata_bytes: budget.used(),
        })
    }
    pub(crate) fn configuration_digest(&self) -> &Digest {
        &self.configuration
    }
    #[cfg(test)]
    pub(crate) fn request_digest(&self) -> &Digest {
        &self.digest
    }
    pub(crate) fn bytes(&self) -> &[u8] {
        self.input.bytes()
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }

    /// `retained` already includes the pinned request's receipt.
    pub(crate) fn inspect(
        &self,
        retained: usize,
        at: Option<Span>,
    ) -> Result<StoredRequestView<'_>, Diagnostic> {
        let mut budget = Budget::new(MAX_METADATA_BYTES.saturating_sub(retained), at)?;
        if retained > MAX_METADATA_BYTES {
            return Err(super::super::diagnostics::limit(
                "local input metadata bytes",
                MAX_METADATA_BYTES,
                retained,
                at,
            ));
        }
        budget.reserve(size_of::<StoredRequestView<'_>>())?;
        let document = budget.parse(self.bytes())?;
        Ok(StoredRequestView {
            document,
            metadata_bytes: budget.used(),
        })
    }

    /// Caller metadata excludes this request and the supplied Configuration.
    pub(crate) fn restore(
        self,
        store: &InputStore,
        configuration: Arc<CheckedConfiguration>,
        retained: usize,
        at: Option<Span>,
    ) -> Result<RestoredLocalInputs, Diagnostic> {
        if configuration.digest() != &self.configuration {
            return Err(invalid(
                at,
                "The retained request selects a different Configuration.",
            ));
        }
        let fixed = store.publication_metadata_bytes();
        let initial = retained
            .saturating_add(self.metadata_bytes)
            .saturating_add(fixed)
            .saturating_add(size_of::<RestoredLocalInputs>());
        let admitted = admit_configuration_identity(&configuration, initial, at)?;
        let mut budget = Budget::new(MAX_METADATA_BYTES.saturating_sub(admitted.used()), at)?;
        let document = budget.parse(self.input.bytes())?;
        shape(document.root(), &mut budget)?;
        let value = document
            .root()
            .field("value")
            .map_err(|e| invalid(at, e.0))?;
        let nodes = value
            .field("local_snapshots")
            .map_err(|e| invalid(at, e.0))?;
        let pin_count = nodes
            .array()
            .map_err(|e| invalid(at, e.0))?
            .try_fold(0usize, |count, row| {
                let native = row.field("native").map_or(0, |rows| rows.count());
                row.field("files")
                    .map(|files| count.saturating_add(1 + files.count() + native))
            })
            .map_err(|e| invalid(at, e.0))?
            .saturating_add(crate::standard::MAX_MODULES);
        let mut pins = identity::vector(pin_count, &mut budget.inner, at)?;
        let base = budget.inner.used();
        let mut inputs = identity::vector(nodes.count(), &mut budget.inner, at)?;
        let mut native = identity::vector(nodes.count(), &mut budget.inner, at)?;
        for (index, row) in nodes.array().map_err(|e| invalid(at, e.0))?.enumerate() {
            let manifest = decoded(
                row.field("manifest").map_err(|e| invalid(at, e.0))?,
                &mut budget,
            )?;
            let manifest_digest = budget.hash(manifest.as_bytes())?;
            let manifest_source = read_source(
                store,
                manifest_digest.as_str(),
                manifest.len(),
                &self.digest,
                index,
                "rava.toml",
                true,
                &mut pins,
                &mut budget,
            )?;
            if manifest_source.text() != manifest {
                return Err(invalid(
                    at,
                    "The retained manifest differs from its request bytes.",
                ));
            }
            let temporary = manifest.capacity() + 66;
            drop((manifest, manifest_digest));
            budget.inner.release(temporary);
            let rows = row.field("files").map_err(|e| invalid(at, e.0))?;
            let mut files = identity::vector(rows.count(), &mut budget.inner, at)?;
            for file in rows.array().map_err(|e| invalid(at, e.0))? {
                let path = decoded(
                    file.field("path").map_err(|e| invalid(at, e.0))?,
                    &mut budget,
                )?;
                let key = digest(file.field("digest").map_err(|e| invalid(at, e.0))?)
                    .map_err(|e| invalid(at, e.0))?;
                let length = file
                    .field("length")
                    .and_then(Value::number)
                    .map_err(|e| invalid(at, e.0))? as usize;
                let source = read_source(
                    store,
                    key,
                    length,
                    &self.digest,
                    index,
                    &path,
                    false,
                    &mut pins,
                    &mut budget,
                )?;
                files.push((path, source));
            }
            let mut native_rows = Vec::new();
            if let Ok(rows) = row.field("native") {
                native_rows = identity::vector(rows.count(), &mut budget.inner, at)?;
                for file in rows.array().map_err(|e| invalid(at, e.0))? {
                    let path = decoded(
                        file.field("path").map_err(|e| invalid(at, e.0))?,
                        &mut budget,
                    )?;
                    let key = digest(file.field("digest").map_err(|e| invalid(at, e.0))?)
                        .map_err(|e| invalid(at, e.0))?;
                    let length = file
                        .field("length")
                        .and_then(Value::number)
                        .map_err(|e| invalid(at, e.0))?;
                    let declaration = file
                        .field("declaration")
                        .and_then(Value::boolean)
                        .map_err(|e| invalid(at, e.0))?;
                    // A declaration's JSON is retained like a module source,
                    // so derivation of the previous graph sees its bytes.
                    let source = if declaration {
                        Some(read_source(
                            store,
                            key,
                            length as usize,
                            &self.digest,
                            index,
                            &path,
                            false,
                            &mut pins,
                            &mut budget,
                        )?)
                    } else {
                        None
                    };
                    native_rows.push(NativeIdentity {
                        path,
                        length,
                        digest: Digest::parse(key).map_err(|e| invalid(at, e.0))?,
                        source,
                    });
                }
            }
            native.push(native_rows);
            let rows = row.field("local_edges").map_err(|e| invalid(at, e.0))?;
            let mut local_edges = identity::vector(rows.count(), &mut budget.inner, at)?;
            for edge in rows.array().map_err(|e| invalid(at, e.0))? {
                let alias = decoded(
                    edge.field("alias").map_err(|e| invalid(at, e.0))?,
                    &mut budget,
                )?;
                let node = edge
                    .field("node")
                    .and_then(Value::number)
                    .map_err(|e| invalid(at, e.0))? as u32;
                local_edges.push((alias, node));
            }
            inputs.push(SnapshotNodeInput {
                manifest: manifest_source,
                files,
                local_edges,
            });
        }
        // Snapshot admission takes ownership of input vectors and counts their
        // actual live storage while retaining the parser, request and all pins.
        let failure = |error: crate::package::PackageError| {
            error.diagnostics.into_iter().next().unwrap_or_else(|| {
                invalid(
                    at,
                    "Restoring configured sources requires a located diagnostic.",
                )
            })
        };
        // The selected Configuration is shared with the caller. Transfer its
        // receipt into the complete configured capture once.
        let baseline = base
            .checked_sub(configuration.metadata_bytes() + 2 * size_of::<usize>())
            .expect("admitted retained Configuration");
        let capture = ConfiguredLocalCapture::from_snapshots_with_native(
            inputs,
            native,
            configuration,
            baseline,
        )
        .map_err(failure)?;
        budget = Budget::new(
            MAX_METADATA_BYTES.saturating_sub(capture.metadata_bytes()),
            at,
        )?;
        let closure_bytes =
            rava_stdlib::CATALOG_BYTES.len().saturating_mul(4) + crate::standard::MAX_MODULES * 256;
        budget.reserve(closure_bytes)?;
        let selected =
            crate::standard::captured_closure(capture.identities().standard_requirements())
                .map_err(|_| {
                    invalid(
                        at,
                        "The retained graph names an unavailable Standard module.",
                    )
                })?;
        let mut standard = identity::vector(selected.len(), &mut budget.inner, at)?;
        let mut standard_bytes = 0usize;
        let mut standard_temporary = storage::<CapturedStandardInput>(standard.capacity());
        for domain in &selected {
            let entry = crate::standard::captured_entry(domain)
                .ok_or_else(|| invalid(at, "A selected Standard module is unavailable."))?;
            standard_bytes = standard_bytes.saturating_add(entry.bytes);
            if standard_bytes > crate::standard::MAX_SOURCE_BYTES {
                return Err(invalid(
                    at,
                    "Retained Standard sources exceed their byte limit.",
                ));
            }
            let domain = identity::copy_string(domain, &mut budget.inner, at)?;
            let path = identity::copy_string(&entry.path, &mut budget.inner, at)?;
            standard_temporary += domain.capacity() + path.capacity();
            let source = read_source(
                store,
                &entry.sha256,
                entry.bytes,
                &self.digest,
                MAX_PHYSICAL_NODES,
                &path,
                false,
                &mut pins,
                &mut budget,
            )?;
            budget.reserve(2 * size_of::<usize>())?;
            standard.push(CapturedStandardInput {
                domain,
                path,
                source: Arc::new(source),
            });
        }
        drop(selected);
        budget.inner.release(closure_bytes);
        let additional = budget
            .inner
            .used()
            .checked_sub(capture.metadata_bytes())
            .expect("admitted retained Standard inputs");
        let marker = crate::standard::StandardContext::from_root("<retained Standard>");
        let mut package = capture
            .materialize_selected(&marker, CapturedStandard::Inputs(&standard), additional)
            .map_err(failure)?
            .into_checked_package(&marker)
            .map_err(failure)?;
        let graph = package
            .resolved_sources()
            .expect("restored configured graph");
        let configuration = package.configuration().expect("restored Configuration");
        context_check(graph, configuration, value, &self, at)?;
        let mut checked = Budget::new(
            MAX_METADATA_BYTES.saturating_sub(graph.metadata_bytes()),
            at,
        )?;
        let previous = value.field("previous").map_err(|e| invalid(at, e.0))?;
        let expected = super::request_bytes_raw(
            graph,
            configuration,
            (!previous.null()).then(|| previous.canonical_bytes()),
            &mut checked,
        )?;
        if expected != self.input.bytes() {
            return Err(invalid(
                at,
                "The restored sources differ from the complete retained request.",
            ));
        }
        drop(expected);
        let parser_bytes = document.charge();
        drop(document);
        drop(standard);
        package.release_resolved_baseline(parser_bytes + standard_temporary + fixed);
        Ok(RestoredLocalInputs {
            package,
            _request: self,
            _pins: pins,
        })
    }
}
fn context_check(
    graph: &CheckedSourceGraph,
    configuration: &CheckedConfiguration,
    value: Value<'_>,
    request: &StoredLocalRequest,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    super::context(graph, configuration)?;
    for (row, node) in value
        .field("local_snapshots")
        .and_then(Value::array)
        .map_err(|e| invalid(at, e.0))?
        .zip(graph.discovery().nodes())
    {
        if digest(row.field("input_digest").map_err(|e| invalid(at, e.0))?)
            .map_err(|e| invalid(at, e.0))?
            != node.input_digest().as_str()
        {
            return Err(invalid(
                at,
                "An original input digest differs from its retained request.",
            ));
        }
    }
    if request.configuration != *configuration.digest() {
        return Err(invalid(
            at,
            "The selected Configuration changed during restoration.",
        ));
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn read_source(
    store: &InputStore,
    digest: &str,
    length: usize,
    request: &Digest,
    node: usize,
    path: &str,
    manifest: bool,
    pins: &mut Vec<InputPin>,
    budget: &mut Budget,
) -> Result<SourceSnapshot, Diagnostic> {
    let at = budget.at;
    let raw_metadata = if manifest { length } else { 0 };
    budget.reserve(raw_metadata + size_of::<PinnedInput>())?;
    let input = store
        .read(ObjectClass::Object, digest, length, length)
        .map_err(|e| cached(at, e))?;
    // Source bytes live in the bounded project/Standard arena. This one-object
    // raw buffer is the admitted read-to-snapshot overlap, released below.
    let display_path = if request.as_str().len() + path.len() + 64 > 16_384 {
        digest
    } else {
        path
    };
    let name_bound = request.as_str().len() + display_path.len() + 64;
    budget.reserve(name_bound)?;
    let name = format!("retained/{}/node-{node}/{display_path}", request.as_str());
    let lines = input
        .bytes()
        .iter()
        .enumerate()
        .filter(|&(index, &b)| {
            b == b'\n' || (b == b'\r' && input.bytes().get(index + 1) != Some(&b'\n'))
        })
        .count()
        .saturating_add(1);
    let snapshot_charge =
        size_of::<SourceSnapshot>() + canonical_string_bytes(&name) + lines * size_of::<usize>();
    budget.reserve(snapshot_charge + if manifest { length } else { 0 })?;
    let scratch = lines
        .saturating_mul(3 * size_of::<usize>())
        .saturating_add(1024);
    budget.reserve(scratch)?;
    let source = SourceStore::default()
        .add(name, input.bytes(), SourceLimit { max_bytes: length })
        .map_err(|_| {
            invalid(
                at,
                "A retained source requires valid UTF-8 within its admitted byte limit.",
            )
        })?;
    let result = source.as_ref().clone();
    drop(source);
    debug_assert_eq!(snapshot_charge, snapshot_metadata(&result));
    if pins.len() == pins.capacity() {
        return Err(invalid(
            at,
            "Retained object pins exceed their admitted count.",
        ));
    }
    pins.push(input.into_pin());
    budget
        .inner
        .release(raw_metadata + size_of::<PinnedInput>() + name_bound + scratch);
    Ok(result)
}
impl RestoredLocalInputs {
    pub(crate) fn package(&self) -> &Package {
        &self.package
    }
    #[cfg(test)]
    pub(crate) fn request(&self) -> &StoredLocalRequest {
        &self._request
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.package
            .resolved_sources()
            .expect("restored local graph")
            .metadata_bytes()
    }
}
