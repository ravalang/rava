//! Exact local selection inputs and Design 62 resolved graph envelopes.
use super::{
    CheckedSourceGraph,
    graph::edge_offsets,
    identity::{self, Envelope, Files, Record, Writer, admitted_hash, canonical, storage},
    inputs::LocalMetadataBudget,
};
use crate::package::external::{Digest, InputError, Instance, MAX_METADATA_BYTES};
use rava_source::{
    Diagnostic, Span,
    canonical::Error,
    canonical_input::{Document, DocumentBudget},
    configuration::CheckedConfiguration,
};
use std::{borrow::Cow, mem::size_of};
mod records;
pub(crate) mod restored;
use records::{Graph, Request};
const MAX_WIRE: usize = 16 * 1024 * 1024;

pub(crate) struct CheckedPriorLocalGraph<'a> {
    _graph: &'a CheckedSourceGraph,
    _configuration: &'a CheckedConfiguration,
    bytes: &'a [u8],
}
pub(crate) struct LocalSelection<'a> {
    configuration: &'a CheckedConfiguration,
    previous: Option<&'a CheckedPriorLocalGraph<'a>>,
}
pub(crate) struct CheckedLocalEnvelope<'a> {
    graph: &'a CheckedSourceGraph,
    configuration: &'a CheckedConfiguration,
    request: Cow<'a, [u8]>,
    request_digest: Digest,
    wire: Cow<'a, [u8]>,
    identity: Vec<u8>,
    digest: Digest,
    metadata_bytes: usize,
}
struct Budget {
    inner: LocalMetadataBudget,
    baseline: usize,
    at: Option<Span>,
    failure: Option<Diagnostic>,
}
impl Budget {
    fn new(remaining: usize, at: Option<Span>) -> Result<Self, Diagnostic> {
        let baseline = MAX_METADATA_BYTES - remaining.min(MAX_METADATA_BYTES);
        Ok(Self {
            inner: LocalMetadataBudget::from_retained(baseline, at)?,
            baseline,
            at,
            failure: None,
        })
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        self.inner.reserve(bytes, self.at)
    }
    fn parse<'a>(&mut self, bytes: &'a [u8]) -> Result<Document<'a>, Diagnostic> {
        if bytes.len() > MAX_WIRE {
            return Err(super::diagnostics::limit(
                "local envelope bytes",
                MAX_WIRE,
                bytes.len(),
                self.at,
            ));
        }
        let result = Document::parse(bytes, self);
        result.map_err(|error| {
            self.failure
                .take()
                .unwrap_or_else(|| invalid(self.at, error.0))
        })
    }
    fn release_document(&mut self, document: Document<'_>) {
        let charge = document.charge();
        drop(document);
        self.inner.release(charge);
    }
    fn emit(&mut self, record: &impl Record) -> Result<Vec<u8>, Diagnostic> {
        identity::measured_len(record, MAX_WIRE.min(self.inner.remaining()), self.at)?;
        canonical(record, &mut self.inner, self.at)
    }
    fn release(&mut self, bytes: Vec<u8>) {
        let charge = storage::<u8>(bytes.capacity());
        drop(bytes);
        self.inner.release(charge);
    }
    fn hash(&mut self, bytes: &[u8]) -> Result<Digest, Diagnostic> {
        admitted_hash(bytes, &mut self.inner, self.at)
    }
    fn used(&self) -> usize {
        self.inner.used() - self.baseline
    }
}
impl DocumentBudget for Budget {
    fn reserve_document(&mut self, bytes: usize) -> Result<(), InputError> {
        self.reserve(bytes).map_err(|e| {
            self.failure = Some(e);
            InputError("local envelope parser exceeds metadata allowance")
        })
    }
}
fn invalid(at: Option<Span>, detail: &str) -> Diagnostic {
    super::diagnostics::input(None, at, "admit the local resolution inputs", detail)
}
fn anchor(graph: &CheckedSourceGraph) -> Option<Span> {
    graph
        .discovery()
        .nodes()
        .first()
        .and_then(|n| n.manifest_source().span(0..0).ok())
}
fn context(
    graph: &CheckedSourceGraph,
    configuration: &CheckedConfiguration,
) -> Result<(), Diagnostic> {
    let at = anchor(graph);
    let actual = graph.instances().semantic_context();
    let expected = configuration.record();
    let standard = if graph.standard_requirements().is_empty() {
        None
    } else {
        Some(&expected.expected_standard_bundle_digest)
    };
    if graph.discovery().nodes().is_empty()
        || actual.language_profile != expected.language_profile
        || actual.standard_bundle_digest.as_ref() != standard
        || graph
            .instances()
            .instances()
            .iter()
            .any(|(_, i)| !matches!(i, Instance::Local { .. }))
    {
        return Err(invalid(
            at,
            "The original local graph and selected Configuration must agree on language, Standard and local ownership.",
        ));
    }
    Ok(())
}
fn graph_request<'a>(document: &'a Document<'a>, at: Option<Span>) -> Result<&'a str, Diagnostic> {
    let read = || -> Result<&str, InputError> {
        let root = document.root();
        root.fields(&[
            "instances",
            "modules",
            "publications",
            "request_digest",
            "root",
            "schema",
            "selected_build_configuration_digest",
            "source_observations",
            "standard_requirements",
            "version",
        ])?;
        if root.field("schema")?.ascii()? != "rava.resolved-graph"
            || root.field("version")?.number()? != 1
        {
            return Err(InputError("unsupported resolved graph schema"));
        }
        let digest = root.field("request_digest")?.ascii()?;
        if !rava_source::identity::valid_digest(digest) {
            return Err(InputError("invalid retained request digest"));
        }
        Ok(digest)
    };
    read().map_err(|e| invalid(at, e.0))
}
fn changed_input(document: &Document<'_>, graph: &CheckedSourceGraph) -> Option<Span> {
    let value = document.root().field("value").ok()?;
    let rows = value.field("local_snapshots").ok()?.array().ok()?;
    for (row, captured) in rows.zip(graph.discovery().nodes()) {
        let files = row.field("files").ok()?.array().ok()?;
        for (file, original) in files.zip(captured.files()) {
            if file.field("digest").ok()?.ascii().ok()? != original.digest().as_str() {
                return original.source().span(0..0).ok();
            }
        }
        if row.field("input_digest").ok()?.ascii().ok()? != captured.input_digest().as_str() {
            return captured.manifest_source().span(0..0).ok();
        }
    }
    None
}
impl<'a> CheckedPriorLocalGraph<'a> {
    pub(crate) fn admit(
        graph: &'a CheckedSourceGraph,
        configuration: &'a CheckedConfiguration,
        bytes: &'a [u8],
        remaining_metadata_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        context(graph, configuration)?;
        let mut budget = Budget::new(remaining_metadata_bytes, anchor(graph))?;
        budget.reserve(size_of::<Self>())?;
        let document = budget.parse(bytes)?;
        let request = graph_request(&document, anchor(graph))?;
        let expected = budget.emit(&Graph {
            graph,
            configuration,
            request,
            flat: true,
        })?;
        if expected != bytes {
            return Err(invalid(
                anchor(graph),
                "The retained previous graph differs from its restored source objects or Configuration.",
            ));
        }
        Ok(Self {
            _graph: graph,
            _configuration: configuration,
            bytes,
        })
    }
    #[cfg(test)]
    pub(crate) fn graph_bytes(&self) -> &[u8] {
        self.bytes
    }
    #[cfg(test)]
    pub(crate) fn source_graph(&self) -> &CheckedSourceGraph {
        self._graph
    }
    #[cfg(test)]
    pub(crate) fn configuration(&self) -> &CheckedConfiguration {
        self._configuration
    }
}
impl<'a> LocalSelection<'a> {
    pub(crate) fn begin(
        configuration: &'a CheckedConfiguration,
        previous: Option<&'a CheckedPriorLocalGraph<'a>>,
    ) -> Result<Self, Diagnostic> {
        Ok(Self {
            configuration,
            previous,
        })
    }
    pub(crate) fn finish(
        self,
        graph: &'a CheckedSourceGraph,
        remaining_metadata_bytes: usize,
    ) -> Result<CheckedLocalEnvelope<'a>, Diagnostic> {
        context(graph, self.configuration)?;
        let at = anchor(graph);
        let mut budget = Budget::new(remaining_metadata_bytes, at)?;
        budget.reserve(size_of::<CheckedLocalEnvelope<'_>>())?;
        let request = request_bytes(graph, self.configuration, self.previous, &mut budget)?;
        let request_digest = budget.hash(&request)?;
        let wire = budget.emit(&Graph {
            graph,
            configuration: self.configuration,
            request: request_digest.as_str(),
            flat: true,
        })?;
        let identity = budget.emit(&Envelope::new(
            "rava.resolved-graph",
            Graph {
                graph,
                configuration: self.configuration,
                request: request_digest.as_str(),
                flat: false,
            },
        ))?;
        let digest = budget.hash(&identity)?;
        Ok(CheckedLocalEnvelope {
            graph,
            configuration: self.configuration,
            request: Cow::Owned(request),
            request_digest,
            wire: Cow::Owned(wire),
            identity,
            digest,
            metadata_bytes: budget.used(),
        })
    }
}
fn request_bytes(
    graph: &CheckedSourceGraph,
    configuration: &CheckedConfiguration,
    previous: Option<&CheckedPriorLocalGraph<'_>>,
    budget: &mut Budget,
) -> Result<Vec<u8>, Diagnostic> {
    request_bytes_raw(
        graph,
        configuration,
        previous.map(|p| &p.bytes[..p.bytes.len() - 1]),
        budget,
    )
}
fn request_bytes_raw(
    graph: &CheckedSourceGraph,
    configuration: &CheckedConfiguration,
    previous: Option<&[u8]>,
    budget: &mut Budget,
) -> Result<Vec<u8>, Diagnostic> {
    let at = anchor(graph);
    let discovery = graph.discovery();
    let offsets = edge_offsets(
        discovery.nodes().len(),
        discovery.edges().iter(),
        &mut budget.inner,
        at,
    )?;
    let digest = budget.hash(discovery.nodes()[0].manifest_source().text().as_bytes())?;
    let bytes = budget.emit(&Envelope::new(
        "rava.resolve-request",
        Request {
            graph,
            configuration,
            previous,
            root_manifest: digest.as_str(),
            offsets: &offsets,
        },
    ))?;
    let offset_bytes = storage::<usize>(offsets.capacity());
    drop(offsets);
    budget.inner.release(offset_bytes);
    drop(digest);
    budget.inner.release(66);
    Ok(bytes)
}
impl<'a> CheckedLocalEnvelope<'a> {
    pub(crate) fn verify_stored(
        graph: &'a CheckedSourceGraph,
        configuration: &'a CheckedConfiguration,
        request: &'a [u8],
        resolved_graph: &'a [u8],
        previous: Option<&'a CheckedPriorLocalGraph<'a>>,
        remaining_metadata_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        context(graph, configuration)?;
        let at = anchor(graph);
        let mut budget = Budget::new(remaining_metadata_bytes, at)?;
        budget.reserve(size_of::<Self>())?;
        let document = budget.parse(request)?;
        // Comparing the complete canonical record checks every closed field and
        // original manifest byte, retaining the previously recorded selection.
        let expected = request_bytes(graph, configuration, previous, &mut budget)?;
        if expected != request {
            return Err(invalid(
                changed_input(&document, graph).or(at),
                "The retained request differs from the original local inputs, selected Configuration or previous graph.",
            ));
        }
        budget.release(expected);
        budget.release_document(document);
        let request_digest = budget.hash(request)?;
        let document = budget.parse(resolved_graph)?;
        if graph_request(&document, at)? != request_digest.as_str() {
            return Err(invalid(
                at,
                "The resolved graph must bind the exact retained request object.",
            ));
        }
        let expected = budget.emit(&Graph {
            graph,
            configuration,
            request: request_digest.as_str(),
            flat: true,
        })?;
        if expected != resolved_graph {
            return Err(invalid(
                at,
                "The resolved graph differs from the independently checked local source graph.",
            ));
        }
        budget.release(expected);
        budget.release_document(document);
        let identity = budget.emit(&Envelope::new(
            "rava.resolved-graph",
            Graph {
                graph,
                configuration,
                request: request_digest.as_str(),
                flat: false,
            },
        ))?;
        let digest = budget.hash(&identity)?;
        Ok(Self {
            graph,
            configuration,
            request: Cow::Borrowed(request),
            request_digest,
            wire: Cow::Borrowed(resolved_graph),
            identity,
            digest,
            metadata_bytes: budget.used(),
        })
    }
    pub(crate) fn request_bytes(&self) -> &[u8] {
        &self.request
    }
    pub(crate) fn request_digest(&self) -> &Digest {
        &self.request_digest
    }
    pub(crate) fn graph_bytes(&self) -> &[u8] {
        &self.wire
    }
    pub(crate) fn graph_identity_bytes(&self) -> &[u8] {
        &self.identity
    }
    pub(crate) fn graph_digest(&self) -> &Digest {
        &self.digest
    }
    pub(crate) fn source_graph(&self) -> &CheckedSourceGraph {
        self.graph
    }
    pub(crate) fn configuration(&self) -> &CheckedConfiguration {
        self.configuration
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
#[cfg(test)]
mod tests;
