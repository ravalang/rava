//! Deterministic schema assembly from compiler-owned declarations.
use super::*;
mod borrowed;
mod identity;
#[cfg(test)]
mod owned_tests;
use super::retention::Memory;
use borrowed::{Sequence, fields, object};
use parser::{Attachment, AttachmentTarget};
use rava_compiler::{
    metadata::{CheckedLayout, CheckedMetadata, CheckedTest, View, Visibility},
    package::hash,
};
use rava_source::{
    Label, SourceLimit, SourceStore,
    identity::{InlineType, ModuleIdentity, SymbolKey, SymbolKind},
};
use serde_json::{Value, json};
use std::mem::size_of;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct RetainedSource {
    pub key: String,
    pub digest: String,
    pub snapshot: Arc<SourceSnapshot>,
}
#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    pub(crate) sources: BTreeMap<String, RetainedSource>,
    physical: rava_diagnostics::test_sources::PhysicalSources,
}
impl SourceMap {
    pub fn sources(&self) -> impl Iterator<Item = &RetainedSource> {
        self.sources.values()
    }
    pub fn source(&self, key: &str, digest: &str) -> Option<&SourceSnapshot> {
        let source = self.sources.get(key)?;
        (source.digest == digest).then_some(source.snapshot.as_ref())
    }
    pub fn span(&self, span: Span) -> Option<Value> {
        let retained = self.physical.get((span.file(), span.revision()))?;
        retained.snapshot.slice(span).ok()?;
        Some(
            json!({"source":retained.key,"digest":retained.digest,"start":span.range().start,"end":span.range().end}),
        )
    }
    pub fn bind_equivalent(
        &mut self,
        key: &str,
        source: Arc<SourceSnapshot>,
    ) -> Result<(), rava_diagnostics::wire::WireError> {
        self.physical.bind_equivalent(key, source)
    }
    pub fn physical_sources(
        &self,
    ) -> impl Iterator<Item = &rava_diagnostics::test_sources::PhysicalSource> {
        self.physical.sources()
    }
    /// Borrow the exact original retained by this checked export.
    pub fn physical_source(
        &self,
        id: rava_diagnostics::test_sources::PhysicalId,
    ) -> Option<&rava_diagnostics::test_sources::PhysicalSource> {
        self.physical.get(id)
    }
    /// Resolve a portable range against the explicitly selected original.
    pub fn resolve_at(
        &self,
        value: &Value,
        id: rava_diagnostics::test_sources::PhysicalId,
    ) -> Option<Span> {
        let retained = self.physical.get(id)?;
        if value["source"].as_str()? != retained.key || value["digest"].as_str()? != retained.digest
        {
            return None;
        }
        retained
            .snapshot
            .span(
                usize::try_from(value["start"].as_u64()?).ok()?
                    ..usize::try_from(value["end"].as_u64()?).ok()?,
            )
            .ok()
    }
    pub fn resolve(&self, value: &Value) -> Option<Span> {
        let source = self.source(value["source"].as_str()?, value["digest"].as_str()?)?;
        source
            .span(
                usize::try_from(value["start"].as_u64()?).ok()?
                    ..usize::try_from(value["end"].as_u64()?).ok()?,
            )
            .ok()
    }
}

/// One generated input and its original comment segments. It is never written
/// into the project or added to a manifest/lock by the metadata consumer.
#[derive(Clone, Debug)]
pub struct ExampleInput {
    pub owner: SymbolKey,
    pub example: parser::Example,
    pub generated: Arc<SourceSnapshot>,
    pub original: Arc<SourceSnapshot>,
    pub selected: bool,
}
/// The caller supplies the already-selected immutable checked graph. Implementors
/// check every declaration as a public consumer; Test mode additionally verifies
/// the zero-parameter pure monomorphic accepted assertion entry. No execution is
/// performed by this callback.
pub trait ExampleChecker {
    fn check(&mut self, input: &ExampleInput) -> Result<(), Vec<Diagnostic>>;
}

#[derive(Clone, Debug)]
pub struct SelectedTest {
    pub key: SymbolKey,
    pub entry: CheckedTest,
    pub declaration: Option<Span>,
}

#[derive(Clone, Debug)]
pub struct Export {
    document: Value,
    canonical: Vec<u8>,
    digest: String,
    pub sources: SourceMap,
    examples: Vec<ExampleInput>,
    tests: Vec<SelectedTest>,
}
impl Export {
    pub fn document(&self) -> &Value {
        &self.document
    }
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.canonical
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn snapshot(&self) -> &str {
        self.document["snapshot"]
            .as_str()
            .expect("assembled snapshot")
    }

    pub fn examples(&self) -> &[ExampleInput] {
        &self.examples
    }
    pub fn tests(&self) -> &[SelectedTest] {
        &self.tests
    }

    /// Join a checked example diagnostic to the retained author comment. The
    /// caller first restores portable child anchors to this input's snapshots.
    pub fn map_example_diagnostic(
        &self,
        input: &ExampleInput,
        diagnostic: Diagnostic,
    ) -> Diagnostic {
        map_example_diagnostic(input, &self.sources, diagnostic)
    }

    /// Results remain separate from deterministic metadata and its digest.
    pub fn check_examples(&self, checker: &mut dyn ExampleChecker) -> Vec<ExampleCheck> {
        self.examples
            .iter()
            .map(|input| {
                if input.example.mode == parser::ExampleMode::Illustrative {
                    return ExampleCheck {
                        owner: input.owner.clone(),
                        id: input.example.id.clone(),
                        status: ExampleStatus::Illustrative,
                        diagnostics: vec![],
                    };
                }
                match checker.check(input) {
                    Ok(()) => ExampleCheck {
                        owner: input.owner.clone(),
                        id: input.example.id.clone(),
                        status: ExampleStatus::Checked,
                        diagnostics: vec![],
                    },
                    Err(diagnostics) => ExampleCheck {
                        owner: input.owner.clone(),
                        id: input.example.id.clone(),
                        status: ExampleStatus::Failed,
                        diagnostics: diagnostics
                            .into_iter()
                            .map(|d| map_example_diagnostic(input, &self.sources, d))
                            .collect(),
                    },
                }
            })
            .collect()
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExampleStatus {
    Checked,
    Failed,
    Illustrative,
}
#[derive(Clone, Debug)]
pub struct ExampleCheck {
    pub owner: SymbolKey,
    pub id: String,
    pub status: ExampleStatus,
    pub diagnostics: Vec<Diagnostic>,
}

fn error(checked: &CheckedMetadata, reason: Reason, detail: &str) -> Diagnostic {
    if let Some(source) = checked.sources.first() {
        return diagnostic(
            &source.snapshot,
            source.snapshot.span(0..0).expect("source start"),
            reason,
            detail,
        );
    }
    let mut explanation = Explanation::new(reason);
    explanation.fact(
        FactValue::Source {
            name: "metadata input".into(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "Design 59".into(),
            detail: detail.into(),
        },
        None,
    );
    Diagnostic::error("E_METADATA", detail).explained(explanation)
}
fn budget_error(
    checked: &CheckedMetadata,
    name: &str,
    maximum: usize,
    observed: usize,
) -> Diagnostic {
    if let Some(source) = checked.sources.first() {
        return limit(
            &source.snapshot,
            source.snapshot.span(0..0).expect("source start"),
            name,
            maximum,
            observed,
        );
    }
    let mut explanation = Explanation::new(Reason::MetadataLimit);
    explanation.fact(
        FactValue::Source {
            name: "metadata input".into(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    explanation.fact(
        FactValue::Budget {
            name: name.into(),
            maximum: Some(maximum as u64),
            observed: Some(observed as u64),
        },
        None,
    );
    Diagnostic::error("E_METADATA", "Metadata exceeds its admitted output bound.")
        .explained(explanation)
}

fn key(
    checked: &CheckedMetadata,
    value: &impl identity::WireIdentity,
) -> Result<Vec<u8>, Diagnostic> {
    identity::bytes(checked, value)
}
fn path_is_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', '\0'])
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

fn admit_row(
    checked: &CheckedMetadata,
    budget: &mut admission::Budget,
    value: &Value,
    has_previous: bool,
) -> Result<(), Diagnostic> {
    budget.row(value, has_previous).map_err(|_| {
        budget_error(
            checked,
            "canonical export bytes",
            MAX_EXPORT_BYTES,
            MAX_EXPORT_BYTES + 1,
        )
    })
}
fn identity_bytes(
    checked: &CheckedMetadata,
    value: &impl identity::WireIdentity,
    memory: &mut Memory,
) -> Result<Vec<u8>, Diagnostic> {
    let length = identity::length(checked, value, MAX_EXPORT_BYTES)?;
    // Identity writers reserve their measured output capacity before encoding.
    let admitted = length.saturating_mul(2).max(8);
    memory.reserve(admitted)?;
    let bytes = key(checked, value)?;
    if bytes.capacity() > admitted {
        memory.reserve(bytes.capacity() - admitted)?;
    } else {
        memory.release(admitted - bytes.capacity());
    }
    Ok(bytes)
}
fn identity_value(
    checked: &CheckedMetadata,
    value: &impl identity::WireIdentity,
    memory: &mut Memory,
) -> Result<Value, Diagnostic> {
    let bytes = identity_bytes(checked, value, memory)?;
    let result = memory.decoded(&bytes)?;
    memory.release(bytes.capacity());
    Ok(result)
}
#[derive(serde::Serialize)]
struct PortableSpan<'a> {
    source: &'a str,
    digest: &'a str,
    start: usize,
    end: usize,
}
fn portable_span<'a>(
    map: &'a SourceMap,
    checked: &CheckedMetadata,
    at: Span,
) -> Result<PortableSpan<'a>, Diagnostic> {
    let retained = map
        .physical
        .get((at.file(), at.revision()))
        .filter(|row| row.snapshot.slice(at).is_ok())
        .ok_or_else(|| {
            error(
                checked,
                Reason::MetadataStaleSource,
                "A metadata span must match its retained source and UTF-8 byte boundaries.",
            )
        })?;
    Ok(PortableSpan {
        source: &retained.key,
        digest: &retained.digest,
        start: at.range().start,
        end: at.range().end,
    })
}
fn physical_storage(source: &SourceSnapshot) -> usize {
    use rava_diagnostics::test_sources::{PhysicalId, PhysicalSource};
    source.name().len()
        + 3 * 64
        + 8 * (size_of::<PhysicalSource>()
            + size_of::<(PhysicalId, usize)>()
            + size_of::<(String, usize)>())
}
fn bounded_encoded(
    checked: &CheckedMetadata,
    value: &Value,
    memory: &mut Memory,
) -> Result<Vec<u8>, Diagnostic> {
    let length = admission::encoded_len(value, MAX_EXPORT_BYTES).map_err(|_| {
        budget_error(
            checked,
            "canonical export bytes",
            MAX_EXPORT_BYTES,
            MAX_EXPORT_BYTES + 1,
        )
    })?;
    let mut prepared = rava_source::canonical::Prepared::new(value, length, memory.remaining())
        .map_err(|_| memory.exceeded())?;
    let scratch = prepared.metadata_bytes();
    memory.reserve(scratch)?;
    // Growth can keep the previous allocation live beside its replacement.
    let output = length.max(8).saturating_mul(3);
    memory.reserve(output)?;
    let bytes = prepared.encode().map_err(|_| memory.exceeded())?;
    drop(prepared);
    memory.release(scratch);
    if bytes.capacity() > output {
        memory.reserve(bytes.capacity() - output)?;
    } else {
        memory.release(output - bytes.capacity());
    }
    Ok(bytes)
}
struct Types<'a> {
    checked: &'a CheckedMetadata,
    by_key: BTreeMap<Vec<u8>, &'a InlineType>,
    ids: BTreeMap<&'a InlineType, usize>,
    key_bytes: usize,
    key_limit: usize,
}
impl<'a> Types<'a> {
    fn new(checked: &'a CheckedMetadata) -> Self {
        Self {
            checked,
            by_key: BTreeMap::new(),
            ids: BTreeMap::new(),
            key_bytes: 0,
            key_limit: MAX_EXPORT_BYTES,
        }
    }
    fn collect(
        &mut self,
        ty: &'a InlineType,
        depth: usize,
        memory: &mut Memory,
    ) -> Result<(), Diagnostic> {
        if depth > 128 {
            return Err(budget_error(self.checked, "type depth", 128, depth));
        }
        if matches!(ty, InlineType::Opaque { .. }) {
            return Err(error(
                self.checked,
                Reason::MetadataReference,
                "Evidence-only opaque tokens are not metadata type forms.",
            ));
        }
        match ty {
            InlineType::Named { arguments, .. } => {
                for t in arguments {
                    self.collect(t, depth + 1, memory)?;
                }
            }
            InlineType::Function {
                parameters,
                result,
                effects,
            } => {
                if !sorted_unique(effects) {
                    return Err(error(
                        self.checked,
                        Reason::MetadataReference,
                        "Checked function effects must be sorted and unique.",
                    ));
                }
                for parameter in parameters {
                    self.collect(&parameter.ty, depth + 1, memory)?;
                }
                self.collect(result, depth + 1, memory)?;
            }
            InlineType::Validated { value, .. } => self.collect(value, depth + 1, memory)?,
            _ => {}
        }
        if self.ids.contains_key(ty) {
            return Ok(());
        }
        if self.by_key.len() >= MAX_TYPES {
            return Err(budget_error(
                self.checked,
                "type rows",
                MAX_TYPES,
                self.by_key.len() + 1,
            ));
        }
        let length = identity::length(self.checked, ty, self.key_limit - self.key_bytes)?;
        memory.map_entry::<Vec<u8>, &InlineType>(self.by_key.len())?;
        memory.map_entry::<&InlineType, usize>(self.ids.len())?;
        let key = identity_bytes(self.checked, ty, memory)?;
        self.key_bytes += length;
        self.by_key.insert(key, ty);
        self.ids.insert(ty, 0);
        Ok(())
    }
    fn finish(&mut self) {
        for (id, ty) in self.by_key.values().enumerate() {
            *self.ids.get_mut(*ty).expect("collected type") = id;
        }
    }
    fn id(&self, ty: &InlineType) -> usize {
        self.ids[ty]
    }
    fn form(&self, ty: &InlineType, memory: &mut Memory) -> Result<Value, Diagnostic> {
        match ty {
            InlineType::Named { declaration, arguments, opaque } => {
                let declaration = identity_value(self.checked, declaration, memory)?;
                memory.value(&object!("kind": "named", "declaration": &declaration, "arguments": Sequence(arguments.iter().map(|t| self.id(t))), "opaque": opaque))
            }
            InlineType::Parameter { owner, ordinal } => {
                let owner = identity_value(self.checked, owner, memory)?;
                memory.value(&object!("kind": "parameter", "owner": &owner, "ordinal": ordinal))
            }
            InlineType::Function { parameters, result, effects } => {
                memory.value(&object!("kind": "function", "parameters": Sequence(parameters.iter().map(|p| object!("label": &p.label, "type": self.id(&p.ty)))), "result": self.id(result), "effects": effects))
            }
            InlineType::Validated { value, rule, fingerprint } => {
                let rule = identity_value(self.checked, rule, memory)?;
                memory.value(&object!("kind": "validated", "value": self.id(value), "rule": &rule, "fingerprint": fingerprint))
            }
            InlineType::Opaque { .. } => unreachable!("collection rejects evidence tokens"),
        }
    }
    fn rows(
        &self,
        budget: &mut admission::Budget,
        version: u64,
        memory: &mut Memory,
    ) -> Result<Vec<Value>, Diagnostic> {
        let mut rows = memory.vector(self.by_key.len())?;
        for (id, ty) in self.by_key.values().enumerate() {
            let start = memory.used();
            let form = self.form(ty, memory)?;
            let row = if version == 3 && matches!(ty, InlineType::Named { .. }) {
                let contract = self.checked.named_contracts.get(*ty).ok_or_else(|| {
                    error(
                        self.checked,
                        Reason::MetadataReference,
                        "A named type is missing its checked contract.",
                    )
                })?;
                memory.value(&object!("id": id, "form": &form, "contract": contract))?
            } else {
                memory.value(&object!("id": id, "form": &form))?
            };
            drop(form);
            let retained = rava_compiler::metadata::projected_json_storage(&row, usize::MAX)
                .expect("admitted row");
            memory.replace_since(start, retained)?;
            admit_row(self.checked, budget, &row, !rows.is_empty())?;
            rows.push(row);
        }
        Ok(rows)
    }
}

fn sorted_unique(values: &[String]) -> bool {
    values.windows(2).all(|pair| pair[0] < pair[1])
}

/// Assemble an immutable export. Every selected annotation is validated before
/// public filtering, including annotations owned by private declarations.
pub fn assemble(checked: &CheckedMetadata, view: View) -> Result<Export, Vec<Diagnostic>> {
    assemble_version(checked, view, 3)
}
/// Explicit compatibility path. Concept-bearing models require schema 3.
pub fn assemble_version(
    checked: &CheckedMetadata,
    view: View,
    version: u64,
) -> Result<Export, Vec<Diagnostic>> {
    let at = checked
        .sources
        .first()
        .and_then(|source| source.snapshot.span(0..0).ok());
    let mut memory = Memory::legacy_optional(at);
    assemble_inner(checked, view, version, &mut memory).map_err(|diagnostic| vec![diagnostic])
}
/// Export storage retained alongside the caller's checked inputs and graph.
pub struct AdmittedExport {
    export: Export,
    metadata_bytes: usize,
}
impl AdmittedExport {
    pub fn export(&self) -> &Export {
        &self.export
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    pub fn into_parts(self) -> (Export, usize) {
        (self.export, self.metadata_bytes)
    }
}
pub fn assemble_with_retained(
    checked: &CheckedMetadata,
    view: View,
    retained_metadata_bytes: usize,
) -> Result<AdmittedExport, Vec<Diagnostic>> {
    let at = checked
        .sources
        .first()
        .and_then(|source| source.snapshot.span(0..0).ok());
    let mut memory =
        Memory::new_optional(retained_metadata_bytes, at).map_err(|error| vec![error])?;
    let export = assemble_inner(checked, view, 3, &mut memory).map_err(|error| vec![error])?;
    Ok(AdmittedExport {
        export,
        metadata_bytes: memory.used() - retained_metadata_bytes,
    })
}

fn assemble_inner(
    checked: &CheckedMetadata,
    view: View,
    version: u64,
    memory: &mut Memory,
) -> Result<Export, Diagnostic> {
    let initially_retained = memory.used();
    if !matches!(version, 1 | 3)
        || version == 1
            && (checked.requires_schema3 || identity::context(checked)?.profile() != "project-v1")
    {
        return Err(error(
            checked,
            Reason::MetadataVersion,
            "This checked model requires an available metadata schema; source concepts use version 3.",
        ));
    }
    if checked.view != view {
        return Err(error(
            checked,
            Reason::MetadataReference,
            "The requested export view differs from its checked visibility projection.",
        ));
    }
    if checked.declarations.len() > MAX_SYMBOLS {
        return Err(budget_error(
            checked,
            "exported symbols",
            MAX_SYMBOLS,
            checked.declarations.len(),
        ));
    }
    memory.reserve(size_of::<AdmittedExport>())?;
    let (inputs, snapshot) = if memory.bounded() {
        let inputs = rava_compiler::metadata::canonical_inputs_with_retained(
            checked,
            version,
            memory.used(),
        )?;
        let (document, snapshot, retained) = inputs.into_document_parts();
        memory.reserve(retained)?;
        (document, snapshot)
    } else {
        let (document, snapshot) =
            rava_compiler::metadata::canonical_inputs(checked, version)?.into_document();
        memory.reserve(
            memory
                .projection(&document)?
                .saturating_add(snapshot.capacity()),
        )?;
        (document, snapshot)
    };
    let mut document = memory.value(&object!("schema": "rava.tooling", "version": version, "snapshot": &snapshot, "inputs": &inputs,
        "sources": [();0], "types": [();0], "symbols": [();0], "operations": [();0], "examples": [();0], "tests": (view == View::Local).then_some([();0])))?;
    // The document now owns its Inputs tree; the original projection is dropped.
    let input_storage = rava_compiler::metadata::projected_json_storage(&inputs, usize::MAX)
        .expect("admitted Inputs");
    drop(inputs);
    memory.release(input_storage);
    let mut output_budget = admission::Budget::new(&document, MAX_EXPORT_BYTES).map_err(|_| {
        budget_error(
            checked,
            "canonical export bytes",
            MAX_EXPORT_BYTES,
            MAX_EXPORT_BYTES + 1,
        )
    })?;
    let mut map = SourceMap::default();
    let mut source_rows = memory.vector(checked.sources.len())?;
    let mut attachments = BTreeMap::new();
    let mut budget = RequestBudget::default();
    let mut owner_sources = BTreeMap::new();
    let mut local_files = BTreeSet::new();
    for source in &checked.sources {
        if source
            .path
            .as_ref()
            .is_some_and(|path| !path_is_relative(path))
            || matches!(source.module, ModuleIdentity::Standalone { .. }) && source.path.is_some()
        {
            return Err(error(
                checked,
                Reason::MetadataReference,
                "Portable source paths must be relative, and standalone paths must be null.",
            ));
        }
        memory.map_entry::<(u64, u64), ()>(local_files.len())?;
        if !local_files.insert((
            source.snapshot.file().number(),
            source.snapshot.revision().number(),
        )) {
            return Err(error(
                checked,
                Reason::MetadataReference,
                "A retained source has more than one logical source owner.",
            ));
        }
        let module_value = identity_value(checked, &source.module, memory)?;
        let source_key =
            identity::source_key(checked, &source.module, source.path.as_deref(), memory)?;
        memory.reserve(64)?;
        let digest = hash(source.snapshot.text().as_bytes());
        memory.reserve(physical_storage(&source.snapshot))?;
        map.physical
            .insert(&source_key, &digest, source.snapshot.clone())
            .map_err(|_| {
                error(
                    checked,
                    Reason::MetadataReference,
                    "Physical source identities or their bounds differ.",
                )
            })?;
        memory.map_entry::<String, RetainedSource>(map.sources.len())?;
        memory.reserve(3 * 64)?;
        if map
            .sources
            .insert(
                source_key.clone(),
                RetainedSource {
                    key: source_key.clone(),
                    digest: digest.clone(),
                    snapshot: source.snapshot.clone(),
                },
            )
            .is_some()
        {
            return Err(error(
                checked,
                Reason::MetadataReference,
                "Sources contain duplicate logical source keys.",
            ));
        }
        let row = memory.value(&object!("key": &source_key, "module": &module_value, "path": &source.path, "digest": &digest, "byte_length": source.snapshot.text().len()))?;
        memory.release(
            rava_compiler::metadata::projected_json_storage(&module_value, usize::MAX)
                .expect("admitted module")
                + source_key.capacity()
                + digest.capacity(),
        );
        drop(module_value);
        drop(source_key);
        drop(digest);
        admit_row(checked, &mut output_budget, &row, !source_rows.is_empty())?;
        let source_path = source
            .path
            .as_deref()
            .map(|path| memory.text(path))
            .transpose()?;
        source_rows.push((
            identity_bytes(checked, &source.module, memory)?,
            source_path,
            row,
        ));
        let source_start = memory.used();
        let mut targets = Vec::new();
        for declaration in checked.declarations.iter().filter(|d| d.top_level) {
            if let Some(at) = declaration.attachment
                && at.file() == source.snapshot.file()
                && at.revision() == source.snapshot.revision()
            {
                let key = memory.copy(&declaration.key)?;
                memory.push(
                    &mut targets,
                    AttachmentTarget {
                        key,
                        declaration: at,
                        function: declaration.signature.is_some(),
                    },
                )?;
            }
        }
        let target_storage = memory.used() - source_start;
        let parsed = parser::parse_with_memory(
            &source.snapshot,
            &source.comments,
            &targets,
            &mut budget,
            memory,
        )?;
        memory.release(target_storage);
        drop(targets);
        let parsed_storage = parsed.capacity() * size_of::<Attachment>();
        for attachment in parsed {
            memory.map_entry::<SymbolKey, &rava_compiler::metadata::MetadataSource>(
                owner_sources.len(),
            )?;
            memory.map_entry::<SymbolKey, Attachment>(attachments.len())?;
            owner_sources.insert(memory.copy(&attachment.owner)?, source);
            if attachments
                .insert(memory.copy(&attachment.owner)?, attachment)
                .is_some()
            {
                return Err(error(
                    checked,
                    Reason::MetadataReference,
                    "A declaration has more than one metadata owner.",
                ));
            }
        }
        memory.release(parsed_storage);
    }

    if let rava_compiler::metadata::MetadataIdentity::ResolvedV2(Some(graph)) = &checked.identity {
        for original in graph.sources() {
            let representative = original.representative();
            let source = graph.source(representative).ok_or_else(|| {
                error(
                    checked,
                    Reason::MetadataStaleSource,
                    "A physical source is missing its checked representative.",
                )
            })?;
            let logical = checked.sources.iter().find(|logical| {
                logical.snapshot.file() == representative.file
                    && logical.snapshot.revision() == representative.revision
            }).ok_or_else(|| {
                error(checked, Reason::MetadataStaleSource, "The metadata source inventory is missing a checked physical representative.")
            })?;
            if logical.module != *original.module()
                || logical.path.as_deref() != Some(original.relative_path())
                || logical.selected
                    != (source.role() == rava_compiler::package::local::SourceRole::Application)
                || logical.snapshot.text() != source.snapshot().text()
            {
                return Err(error(
                    checked,
                    Reason::MetadataReference,
                    "A metadata source differs from its checked owner, path, role or representative bytes.",
                ));
            }
            if original.snapshot().file() == representative.file
                && original.snapshot().revision() == representative.revision
            {
                continue;
            }
            memory.reserve(64 + physical_storage(original.snapshot()))?;
            let key = map
                .physical
                .get((representative.file, representative.revision))
                .ok_or_else(|| {
                    error(
                        checked,
                        Reason::MetadataStaleSource,
                        "The physical source map is missing its representative.",
                    )
                })?
                .key
                .clone();
            memory.reserve(64)?;
            map.bind_equivalent(&key, original.snapshot().clone())
                .map_err(|_| {
                    error(
                        checked,
                        Reason::MetadataStaleSource,
                        "An original physical source differs from its checked equivalent source.",
                    )
                })?;
            memory.release(key.capacity() + 64);
        }
    }
    source_rows.sort_unstable_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    let mut declarations = memory.vector(checked.declarations.len())?;
    for declaration in &checked.declarations {
        declarations.push((
            identity_bytes(checked, &declaration.key, memory)?,
            declaration,
        ));
    }
    declarations.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    if declarations.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err(error(
            checked,
            Reason::MetadataReference,
            "Metadata contains duplicate declaration keys.",
        ));
    }
    // Validate annotated test eligibility before public filtering.
    for (_, declaration) in &declarations {
        if attachments.get(&declaration.key).is_some_and(|a| a.test)
            && owner_sources
                .get(&declaration.key)
                .is_some_and(|source| source.selected)
        {
            match &declaration.test {
                Some(Ok(_)) => {}
                Some(Err(d)) => return Err(d.clone()),
                None => {
                    return Err(error(
                        checked,
                        Reason::MetadataReference,
                        "An annotated test needs a compiler-checked function entry.",
                    ));
                }
            }
        }
    }
    let mut selected_modules = BTreeSet::new();
    for source in checked.sources.iter().filter(|source| source.selected) {
        if !selected_modules.contains(&source.module) {
            memory.map_entry::<&ModuleIdentity, ()>(selected_modules.len())?;
            selected_modules.insert(&source.module);
        }
    }
    declarations.retain(|(_, d)| {
        d.visibility == Visibility::Public
            || view == View::Local && selected_modules.contains(&d.key.module)
    });
    let mut types = Types::new(checked);
    for (_, d) in &declarations {
        types.collect(&d.ty, 0, memory)?;
        if matches!(d.ty, InlineType::Named { opaque: true, .. }) && d.layout.is_some() {
            return Err(error(
                checked,
                Reason::MetadataReference,
                "An opaque public type must not expose a layout.",
            ));
        }
        if let Some(layout) = &d.layout {
            match layout {
                CheckedLayout::Record { fields } => {
                    for field in fields {
                        types.collect(&field.ty, 0, memory)?;
                    }
                }
                CheckedLayout::Variant { cases } => {
                    for case in cases {
                        if let Some(ty) = &case.payload {
                            types.collect(ty, 0, memory)?;
                        }
                    }
                }
            }
        }
        if let Some(signature) = &d.signature {
            if !sorted_unique(&signature.effects) {
                return Err(error(
                    checked,
                    Reason::MetadataReference,
                    "Signature effects must be sorted and unique.",
                ));
            }
            for generic in &signature.generics {
                if !sorted_unique(&generic.constraints)
                    || generic
                        .constraints
                        .iter()
                        .any(|c| !matches!(c.as_str(), "equality" | "order"))
                {
                    return Err(error(
                        checked,
                        Reason::MetadataReference,
                        "Generic constraints must use the checked equality/order vocabulary.",
                    ));
                }
                types.collect(&generic.ty, 0, memory)?;
            }
            for parameter in &signature.parameters {
                types.collect(&parameter.ty, 0, memory)?;
            }
            types.collect(&signature.result, 0, memory)?;
        }
        if view == View::Local
            && attachments.get(&d.key).is_some_and(|a| a.test)
            && owner_sources
                .get(&d.key)
                .is_some_and(|source| source.selected)
            && let Some(Ok(test)) = &d.test
        {
            for parameter in &test.parameters {
                types.collect(&parameter.capability_type, 0, memory)?;
            }
        }
    }
    types.finish();
    let mut symbols = Vec::new();
    let mut operations = Vec::new();
    let mut examples = Vec::new();
    let mut example_inputs = Vec::new();
    let mut tests = Vec::new();
    let mut selected_tests = Vec::new();
    let declaration_storage = declarations.capacity()
        * size_of::<(Vec<u8>, &rava_compiler::metadata::CheckedDeclaration)>();
    for (key_bytes, declaration) in declarations {
        memory.release(key_bytes.capacity());
        drop(key_bytes);
        let start = memory.used();
        let previous_vectors = vector_storage(
            &symbols,
            &operations,
            &examples,
            &example_inputs,
            &tests,
            &selected_tests,
        );
        let mut retained = 0usize;
        let author = attachments.get(&declaration.key);
        let declaration_key = identity_value(checked, &declaration.key, memory)?;
        let reference = object!("snapshot": &snapshot, "key": &declaration_key);
        let documentation = author
            .and_then(|a| a.documentation.as_ref())
            .map(|p| {
                Ok::<_, Diagnostic>(
                    object!("markdown": &p.text, "origin": portable_span(&map, checked, p.origin)?),
                )
            })
            .transpose()?;
        let layout = match &declaration.layout {
            Some(CheckedLayout::Record { fields }) if version == 3 => {
                let rows = Sequence(fields.iter().map(|field| object!("name": &field.name, "type": types.id(&field.ty), "access": &field.access)));
                memory.value(&object!("kind": "record", "fields": rows))?
            }
            Some(CheckedLayout::Record { fields }) => {
                let rows = Sequence(
                    fields
                        .iter()
                        .map(|field| object!("name": &field.name, "type": types.id(&field.ty))),
                );
                memory.value(&object!("kind": "record", "fields": rows))?
            }
            Some(CheckedLayout::Variant { cases }) => {
                let rows = Sequence(cases.iter().map(|case| object!("name": &case.name, "payload": case.payload.as_ref().map(|ty| types.id(ty)))));
                memory.value(&object!("kind": "variant", "cases": rows))?
            }
            None => Value::Null,
        };
        let row = memory.value(&object!("key": &declaration_key, "visibility": &declaration.visibility,
            "declaration": declaration.declaration.map(|at| portable_span(&map, checked, at)).transpose()?,
            "type": types.id(&declaration.ty), "availability": &declaration.availability,
            "availability_reason": &declaration.availability_reason, "documentation": &documentation, "layout": &layout))?;
        retain_row(
            checked,
            &mut output_budget,
            &row,
            !symbols.is_empty(),
            &mut retained,
        )?;
        memory.push(&mut symbols, row)?;
        if let Some(signature) = &declaration.signature {
            let mut sections = serde_json::Map::new();
            for section in SECTIONS {
                let value = match author.and_then(|a| a.sections.get(section)) {
                    Some(parser::Section::Documented(p)) => memory.value(&object!("state": "documented", "text": &p.text, "origin": portable_span(&map, checked, p.origin)?))?,
                    Some(parser::Section::Inapplicable(p)) => memory.value(&object!("state": "inapplicable", "reason": &p.text, "origin": portable_span(&map, checked, p.origin)?))?,
                    None => if let Some(text) = catalog_section(&declaration.key, section) {
                        memory.value(&object!("state": "documented", "text": text, "origin": ()))?
                    } else { memory.value(&object!("state": "missing"))? },
                };
                memory.map_entry::<String, Value>(sections.len())?;
                sections.insert(memory.text(section)?, value);
            }
            let signature = object!(
                "generics": Sequence(signature.generics.iter().map(|g| object!("name": &g.name, "type": types.id(&g.ty), "constraints": &g.constraints))),
                "parameters": Sequence(signature.parameters.iter().map(|p| object!("label": &p.label, "binding": &p.binding, "type": types.id(&p.ty)))),
                "result": types.id(&signature.result), "effects": &signature.effects);
            let row = memory.value(&object!("symbol": &reference, "signature": signature,
                "author_origin": author.map(|a| portable_span(&map, checked, a.origin)).transpose()?,
                "capabilities": author.and_then(|a| a.capabilities.as_ref()), "since": author.and_then(|a| a.since.as_ref()), "profiles": author.and_then(|a| a.profiles.as_ref()),
                "sections": &sections, "completeness": if author.is_some_and(Attachment::complete) { "complete" } else { "incomplete" }))?;
            retain_row(
                checked,
                &mut output_budget,
                &row,
                !operations.is_empty(),
                &mut retained,
            )?;
            memory.push(&mut operations, row)?;
        }
        if let Some(author) = author {
            let source = owner_sources[&declaration.key];
            let mut ordered = memory.vector(author.examples.len())?;
            ordered.extend(author.examples.iter());
            ordered.sort_unstable_by(|a, b| a.id.cmp(&b.id));
            for example in ordered {
                let mut segments = memory.vector(example.segments.len())?;
                for segment in &example.segments {
                    let value = memory.value(&object!("generated_start": segment.generated.start, "generated_end": segment.generated.end, "original": portable_span(&map, checked, segment.original)?))?;
                    segments.push(value);
                }
                memory.reserve(64)?;
                let content_digest = hash(example.text.as_bytes());
                let row = memory.value(&object!("owner": &reference, "id": &example.id, "mode": example.mode.as_str(), "text": &example.text, "content_digest": &content_digest, "segments": &segments))?;
                retain_row(
                    checked,
                    &mut output_budget,
                    &row,
                    !examples.is_empty(),
                    &mut retained,
                )?;
                memory.push(&mut examples, row)?;
                let name_length = "documentation/.rava".len() + example.id.len();
                let generated_metadata = generated_storage(name_length, &example.text);
                memory.reserve(generated_metadata)?;
                let generated = SourceStore::default()
                    .add(
                        format!("documentation/{}.rava", example.id),
                        example.text.as_bytes(),
                        SourceLimit {
                            max_bytes: MAX_EXAMPLE_BYTES,
                        },
                    )
                    .map_err(|_| {
                        budget_error(
                            checked,
                            "example bytes",
                            MAX_EXAMPLE_BYTES,
                            example.text.len(),
                        )
                    })?;
                let owner = memory.copy(&declaration.key)?;
                let owner_storage = memory.typed_storage(&owner)?;
                let cloned = copy_example(example, memory)?;
                retained += generated_metadata + owner_storage + example_storage(&cloned);
                memory.push(
                    &mut example_inputs,
                    ExampleInput {
                        owner,
                        example: cloned,
                        generated,
                        original: source.snapshot.clone(),
                        selected: source.selected,
                    },
                )?;
            }
            if view == View::Local
                && author.test
                && source.selected
                && let Some(Ok(test)) = &declaration.test
            {
                if tests.len() >= MAX_TESTS {
                    return Err(budget_error(
                        checked,
                        "selected tests",
                        MAX_TESTS,
                        tests.len() + 1,
                    ));
                }
                let key = memory.copy(&declaration.key)?;
                let entry = copy_test(test, memory)?;
                retained +=
                    memory.finished_storage(|| Ok(typed_storage(&key) + test_storage(&entry)))?;
                memory.push(
                    &mut selected_tests,
                    SelectedTest {
                        key,
                        entry,
                        declaration: declaration.declaration,
                    },
                )?;
                let row = memory.value(&object!("symbol": &reference, "result": &test.result, "parameters": Sequence(test.parameters.iter().map(|p| object!("label": &p.label, "capability_type": types.id(&p.capability_type)))), "effects": &test.effects))?;
                retain_row(
                    checked,
                    &mut output_budget,
                    &row,
                    !tests.is_empty(),
                    &mut retained,
                )?;
                memory.push(&mut tests, row)?;
            }
        }
        drop(layout);
        drop(declaration_key);
        retained += vector_storage(
            &symbols,
            &operations,
            &examples,
            &example_inputs,
            &tests,
            &selected_tests,
        ) - previous_vectors;
        memory.replace_since(start, retained)?;
    }
    memory.release(declaration_storage);
    let source_index_storage =
        source_rows.capacity() * size_of::<(Vec<u8>, Option<String>, Value)>();
    let mut sources = memory.vector(source_rows.len())?;
    for (key, path, row) in source_rows {
        memory.release(key.capacity() + path.as_ref().map_or(0, String::capacity));
        sources.push(row);
    }
    memory.release(source_index_storage);
    document["sources"] = Value::Array(sources);
    document["types"] = Value::Array(types.rows(&mut output_budget, version, memory)?);
    document["symbols"] = Value::Array(symbols);
    document["operations"] = Value::Array(operations);
    document["examples"] = Value::Array(examples);
    document["tests"] = if view == View::Local {
        Value::Array(tests)
    } else {
        Value::Null
    };
    drop(types);
    drop(attachments);
    drop(owner_sources);
    drop(selected_modules);
    drop(local_files);
    drop(snapshot);
    let retained = memory.finished_storage(|| {
        owned_export_storage(&document, &map, &example_inputs, &selected_tests)
    })?;
    memory.replace_since(initially_retained, retained)?;
    super::reader::validate_with_memory(&document, &map, memory).map_err(|failure| {
        if failure == super::reader::ReadError::Limit {
            return memory.exceeded();
        }
        error(
            checked,
            Reason::MetadataReference,
            "The checked metadata contains an inconsistent schema or reference.",
        )
    })?;
    let canonical = bounded_encoded(checked, &document, memory)?;
    memory.reserve(64)?;
    let digest = hash(&canonical);
    Ok(Export {
        document,
        canonical,
        digest,
        sources: map,
        examples: example_inputs,
        tests: selected_tests,
    })
}

fn typed_storage(value: &impl rava_compiler::metadata::TypedMetadata) -> usize {
    rava_compiler::metadata::typed_metadata_heap_storage(value, usize::MAX)
        .expect("admitted typed metadata")
}
fn owned_export_storage(
    document: &Value,
    sources: &SourceMap,
    examples: &Vec<ExampleInput>,
    tests: &Vec<SelectedTest>,
) -> Result<usize, usize> {
    let source_storage = Memory::map_storage::<String, RetainedSource>(sources.sources.len())
        + sources
            .sources
            .iter()
            .map(|(key, row)| key.capacity() + row.key.capacity() + row.digest.capacity())
            .sum::<usize>()
        + sources
            .physical
            .sources()
            .map(|row| physical_storage(&row.snapshot))
            .sum::<usize>();
    let examples_storage = examples.capacity() * size_of::<ExampleInput>()
        + examples
            .iter()
            .map(|input| {
                typed_storage(&input.owner)
                    + example_storage(&input.example)
                    + generated_storage(input.generated.name().len(), input.generated.text())
            })
            .sum::<usize>();
    let tests_storage = tests.capacity() * size_of::<SelectedTest>()
        + tests
            .iter()
            .map(|test| typed_storage(&test.key) + test_storage(&test.entry))
            .sum::<usize>();
    Ok(size_of::<AdmittedExport>()
        + super::retention::json_heap_storage(document, usize::MAX)?
        + source_storage
        + examples_storage
        + tests_storage)
}
fn retain_row(
    checked: &CheckedMetadata,
    budget: &mut admission::Budget,
    row: &Value,
    previous: bool,
    retained: &mut usize,
) -> Result<(), Diagnostic> {
    admit_row(checked, budget, row, previous)?;
    *retained +=
        rava_compiler::metadata::projected_json_storage(row, usize::MAX).expect("admitted row");
    Ok(())
}
fn vector_storage(
    symbols: &Vec<Value>,
    operations: &Vec<Value>,
    examples: &Vec<Value>,
    inputs: &Vec<ExampleInput>,
    tests: &Vec<Value>,
    selected: &Vec<SelectedTest>,
) -> usize {
    (symbols.capacity() + operations.capacity() + examples.capacity() + tests.capacity())
        * size_of::<Value>()
        + inputs.capacity() * size_of::<ExampleInput>()
        + selected.capacity() * size_of::<SelectedTest>()
}
fn generated_storage(name: usize, text: &str) -> usize {
    // SourceStore's temporary owner map, snapshot Arc, name, and line-index
    // growth coexist while the generated source snapshot is installed.
    size_of::<SourceSnapshot>()
        + 16 * size_of::<usize>()
        + name * 2
        + 4 * (1 + text
            .bytes()
            .filter(|byte| matches!(*byte, b'\n' | b'\r'))
            .count())
            * size_of::<usize>()
}
fn example_storage(example: &parser::Example) -> usize {
    example.id.capacity()
        + example.text.capacity()
        + example.segments.capacity() * size_of::<source_map::Segment>()
}
fn copy_example(
    example: &parser::Example,
    memory: &mut Memory,
) -> Result<parser::Example, Diagnostic> {
    let id = memory.text(&example.id)?;
    let text = memory.text(&example.text)?;
    let mut segments = memory.vector(example.segments.len())?;
    segments.extend(example.segments.iter().cloned());
    Ok(parser::Example {
        id,
        text,
        segments,
        mode: example.mode,
        origin: example.origin,
    })
}

fn test_storage(test: &CheckedTest) -> usize {
    test.parameters.capacity() * size_of::<rava_compiler::metadata::CheckedTestParameter>()
        + test
            .parameters
            .iter()
            .map(|p| p.label.capacity() + typed_storage(&p.capability_type))
            .sum::<usize>()
        + test.effects.capacity() * size_of::<String>()
        + test.effects.iter().map(String::capacity).sum::<usize>()
}
fn copy_test(test: &CheckedTest, memory: &mut Memory) -> Result<CheckedTest, Diagnostic> {
    let mut parameters = memory.vector(test.parameters.len())?;
    for p in &test.parameters {
        parameters.push(rava_compiler::metadata::CheckedTestParameter {
            label: memory.text(&p.label)?,
            capability_type: memory.copy(&p.capability_type)?,
        });
    }
    let mut effects = memory.vector(test.effects.len())?;
    for effect in &test.effects {
        effects.push(memory.text(effect)?);
    }
    Ok(CheckedTest {
        result: test.result,
        parameters,
        effects,
    })
}
fn catalog_section(key: &SymbolKey, section: &str) -> Option<&'static str> {
    if !matches!(key.module, ModuleIdentity::Core { .. })
        || key.kind != SymbolKind::Function
        || key.name.len() != 1
    {
        return None;
    }
    let primitive = rava_compiler::catalog::primitive(&key.name[0])?;
    let value = match section {
        "meaning" => primitive.signature_details,
        "lifecycle" => primitive.ownership,
        "authority" => primitive.authority,
        _ => return None,
    };
    (!value.is_empty()).then_some(value)
}

fn map_example_diagnostic(
    input: &ExampleInput,
    sources: &SourceMap,
    mut diagnostic: Diagnostic,
) -> Diagnostic {
    let map = |at: Span| {
        if at.file() == input.generated.file() && at.revision() == input.generated.revision() {
            source_map::original_spans(
                &input.original,
                &input.example.text,
                &input.example.segments,
                at.range(),
            )
        } else {
            sources.span(at).map(|_| vec![at])
        }
    };
    let mut labels = Vec::new();
    let mut needs_context = false;
    for label in diagnostic.labels {
        match map(label.span) {
            Some(spans) if !spans.is_empty() => {
                for span in spans {
                    labels.push(Label {
                        span,
                        message: label.message.clone(),
                        primary: label.primary,
                    });
                }
            }
            _ => needs_context = true,
        }
    }
    if needs_context || labels.is_empty() {
        labels.push(Label {
            span: input.example.origin,
            message: "This diagnostic belongs to the extracted documentation example.".into(),
            primary: labels.is_empty(),
        });
    }
    diagnostic.labels = labels;
    if let Some(explanation) = diagnostic.explanation.as_mut() {
        for fact in &mut explanation.facts {
            if let Some(at) = fact.origin {
                fact.origin = map(at).and_then(|spans| (spans.len() == 1).then(|| spans[0]));
                if at.file() == input.generated.file()
                    && at.revision() == input.generated.revision()
                    && let FactValue::Source {
                        name,
                        byte_offset,
                        byte_length,
                    } = &mut fact.value
                {
                    *name = input.original.name().into();
                    *byte_offset = fact.origin.map(|span| span.range().start);
                    *byte_length = fact.origin.map(|span| span.range().len());
                }
            }
        }
        explanation.validation_sources = explanation
            .validation_sources
            .iter()
            .filter_map(|at| map(*at))
            .flatten()
            .collect();
        // Edits to generated modules need a comment-prefix-aware editing command.
        // Diagnostic navigation remains exact; generated edit proposals do not
        // become direct edits of the author's source.
        if !explanation.proposals.is_empty() {
            explanation.proposals.clear();
            explanation.assistance_truncated = true;
        }
    }
    diagnostic
}

#[cfg(test)]
mod inventory_tests {
    use super::*;
    #[test]
    fn canonical_output_admits_geometric_overlap_before_escaped_unicode_encoding() {
        let source = SourceStore::default()
            .add(
                "encoding.rava",
                b"public def answer() ret Int =\n  return 42\n",
                SourceLimit::default(),
            )
            .unwrap();
        let checked = rava_compiler::metadata::checked_source(
            source.clone(),
            &rava_compiler::standard::StandardContext::from_root("/unused-standard"),
            View::Public,
        )
        .unwrap();
        let value = json!({"text":"😀".repeat(1366)});
        let length = admission::encoded_len(&value, MAX_EXPORT_BYTES).unwrap();
        let scratch = rava_source::canonical::Prepared::new(&value, length, usize::MAX)
            .unwrap()
            .metadata_bytes();
        let required = scratch + length.max(8) * 3;
        let mut exact = Memory::new(
            crate::metadata::retention::MAXIMUM - required,
            source.span(0..0).unwrap(),
        )
        .unwrap();
        let bytes = bounded_encoded(&checked, &value, &mut exact).unwrap();
        assert_eq!(bytes.len(), length);
        assert_eq!(
            exact.used(),
            crate::metadata::retention::MAXIMUM - required + bytes.capacity()
        );
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), value);
        let mut short = Memory::new(
            crate::metadata::retention::MAXIMUM - required + 1,
            source.span(0..0).unwrap(),
        )
        .unwrap();
        let error = bounded_encoded(&checked, &value, &mut short).unwrap_err();
        assert_eq!(error.code, "E_LIMIT");
    }

    #[test]
    fn metadata_type_sort_inventory_borrows_forms_and_admits_aggregate_before_copying() {
        let source = SourceStore::default()
            .add(
                "types.rava",
                b"public def value() ret Int =\n  return 1\n",
                SourceLimit::default(),
            )
            .unwrap();
        let checked = rava_compiler::metadata::checked_source(
            source,
            &rava_compiler::standard::StandardContext::from_root("/unused-standard"),
            View::Public,
        )
        .unwrap();
        let form = |name: &str| InlineType::Named {
            declaration: SymbolKey {
                module: ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                kind: SymbolKind::Builtin,
                name: vec![name.into()],
            },
            arguments: vec![],
            opaque: false,
        };
        let first = form("Int");
        let second = form("String");
        let a = admission::encoded_len(&first, MAX_EXPORT_BYTES).unwrap();
        let b = admission::encoded_len(&second, MAX_EXPORT_BYTES).unwrap();
        let mut memory = Memory::legacy(checked.sources[0].snapshot.span(0..0).unwrap());
        let mut exact = Types::new(&checked);
        exact.key_limit = a + b;
        exact.collect(&first, 0, &mut memory).unwrap();
        exact.collect(&second, 0, &mut memory).unwrap();
        exact.finish();
        assert_eq!(exact.key_bytes, a + b);
        assert!(
            exact
                .by_key
                .values()
                .any(|value| std::ptr::eq(*value, &first))
        );
        // Reusing an existing type succeeds even with no remaining inventory.
        exact.collect(&first, 0, &mut memory).unwrap();
        assert_eq!(exact.key_bytes, a + b);
        let mut bounded = Types::new(&checked);
        bounded.key_limit = a + b - 1;
        bounded.collect(&first, 0, &mut memory).unwrap();
        let error = bounded.collect(&second, 0, &mut memory).unwrap_err();
        assert_eq!(error.explanation.unwrap().reason, Reason::MetadataLimit);
        assert_eq!(bounded.by_key.len(), 1);
        assert_eq!(bounded.key_bytes, a);
    }
}
