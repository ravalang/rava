//! Editor-owned documents and compiler-backed, immutable analysis results.
mod module_table;
mod ownership;
mod physical_bindings;
mod physical_facts;
pub use module_table::ModuleTable;
mod configured;
mod scope;
use crate::failure::WorkspaceError;
use rava_compiler::package::{ModuleOrigin, Package, PackageError, hash};
use rava_compiler::standard::StandardContext;
use rava_core::{SemanticFactDetails as Details, VerifiedProgram};
use rava_source::{Diagnostic, Severity, SourceLimit, SourceSnapshot, SourceStore, Span};
use rava_source::{diagnostic::Reason, identity::ModuleIdentity};
pub use scope::{MAX_PROJECT_PATH_BYTES, MAX_PROJECT_ROOTS};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub const MAX_OPEN_DOCUMENTS: usize = 256;
pub const PROFILE: &str = "rava-0.1-m07";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}
impl Position {
    pub fn json(self) -> Value {
        json!({"line":self.line,"character":self.character})
    }
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            line: usize::try_from(value.get("line")?.as_u64()?).ok()?,
            character: usize::try_from(value.get("character")?.as_u64()?).ok()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub uri: String,
    pub start: Position,
    pub end: Position,
    pub bytes: std::ops::Range<usize>,
}
impl Location {
    pub fn range(&self) -> Value {
        json!({"start":self.start.json(),"end":self.end.json()})
    }
    pub fn json(&self) -> Value {
        json!({"uri":self.uri,"range":self.range()})
    }
    pub fn contains(&self, uri: &str, byte: usize) -> bool {
        self.uri == uri && self.bytes.start <= byte && byte < self.bytes.end
    }
}

pub fn path_from_uri(uri: &str) -> Result<PathBuf, WorkspaceError> {
    let url = url::Url::parse(uri).map_err(|_| {
        WorkspaceError::requirement(
            Reason::WorkspaceUri,
            uri,
            "resolve this document URI",
            "A document URI must be a valid local file URI.",
        )
    })?;
    if url.query().is_some() || url.fragment().is_some() {
        return Err(WorkspaceError::requirement(
            Reason::WorkspaceUri,
            uri,
            "resolve this document URI",
            "Document URIs identify a file without query or fragment components.",
        ));
    }
    let path = url.to_file_path().map_err(|_| {
        WorkspaceError::requirement(
            Reason::WorkspaceUri,
            uri,
            "resolve this document URI",
            "Only local file URIs are supported.",
        )
    })?;
    Ok(path)
}
pub fn uri_from_path(path: &Path) -> Result<String, WorkspaceError> {
    url::Url::from_file_path(path)
        .map(String::from)
        .map_err(|_| {
            WorkspaceError::requirement(
                Reason::WorkspaceUri,
                &path.display().to_string(),
                "create a document URI",
                "A document URI requires an absolute local file path.",
            )
        })
}
pub fn location(source: &SourceSnapshot, span: Span) -> Option<Location> {
    source.slice(span).ok()?;
    let a = source.position(span.range().start).ok()?;
    let b = source.position(span.range().end).ok()?;
    Some(Location {
        uri: uri_from_path(Path::new(source.name())).ok()?,
        start: Position {
            line: a.line - 1,
            character: a.utf16_column - 1,
        },
        end: Position {
            line: b.line - 1,
            character: b.utf16_column - 1,
        },
        bytes: span.range(),
    })
}
pub fn byte_offset(source: &SourceSnapshot, pos: Position) -> Option<usize> {
    source
        .byte_offset_utf16(pos.line.checked_add(1)?, pos.character.checked_add(1)?)
        .ok()
}

#[derive(Clone, Debug)]
pub struct Document {
    pub uri: String,
    pub version: i64,
    pub source: Arc<SourceSnapshot>,
    pub hash: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub kind: String,
    pub identity: String,
    pub ty: Option<String>,
    pub effects: Vec<String>,
    pub location: Location,
    pub definition: Option<Location>,
    pub details: Value,
}
impl Fact {
    pub fn presentation(&self, source: &SourceSnapshot) -> Location {
        let range = self.location.bytes.clone();
        let text = &source.text()[range.clone()];
        let mut selected = range.clone();
        if self.kind == "declaration" {
            let name = self.identity.rsplit('.').next().unwrap_or(&self.identity);
            if let Some(offset) = text.find(name) {
                selected = range.start + offset..range.start + offset + name.len();
            } else {
                selected = range.start..range.start;
            }
        }
        if self.kind == "query_stage"
            || (self.kind == "exit" && matches!(self.identity.as_str(), "return" | "yield"))
        {
            let line = source.text()[..range.start]
                .rfind(['\n', '\r'])
                .map_or(0, |i| i + 1);
            let prefix = &source.text()[line..range.start];
            let trimmed = prefix.trim_start();
            if (self.kind == "query_stage"
                && (trimmed.starts_with("then ") || trimmed.starts_with("keep ")))
                || (self.kind == "exit" && trimmed.starts_with(&format!("{} ", self.identity)))
            {
                selected.start = line + prefix.len() - trimmed.len();
            }
        }
        source
            .span(selected)
            .ok()
            .and_then(|s| location(source, s))
            .unwrap_or_else(|| self.location.clone())
    }
    pub fn json(&self) -> Value {
        json!({"kind":self.kind,"identity":self.identity,"type":self.ty,"effects":self.effects,
            "location":self.location.json(),"bytes":[self.location.bytes.start,self.location.bytes.end],
            "definition":self.definition.as_ref().map(Location::json),"details":self.details})
    }
    pub fn role(&self) -> &str {
        self.details["role"].as_str().unwrap_or("")
    }
    pub fn description(&self) -> String {
        let ty = self.ty.as_deref().unwrap_or("");
        let mut text = match self.kind.as_str() {
            "projection" => format!(
                "field {} of {ty} on {}",
                self.details["field"].as_str().unwrap_or(&self.identity),
                self.details["owner_type"].as_str().unwrap_or("?")
            ),
            "query_stage" => format!(
                "{}: {} → {}\nrow {} of {}",
                self.identity,
                self.details["input_type"].as_str().unwrap_or("?"),
                self.details["output_type"].as_str().unwrap_or("?"),
                self.details["row_binding"].as_str().unwrap_or("it"),
                self.details["row_type"].as_str().unwrap_or("?")
            ),
            "call" => format!(
                "{}\n({})\n→ {ty}",
                self.identity,
                self.details["arguments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| format!(
                        "{}: {}",
                        a["label"].as_str().unwrap_or("?"),
                        a["type"].as_str().unwrap_or("?")
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "exit" => format!(
                "{} → {}",
                self.identity,
                self.details["target_kind"].as_str().unwrap_or("scope")
            ),
            "vocabulary" => format!("rule {} on {ty}", self.identity),
            _ => format!(
                "{}{}{}",
                self.identity,
                if ty.is_empty() { "" } else { " of " },
                ty
            ),
        };
        if !self.effects.is_empty() {
            text.push_str(&format!("\nrequires [{}]", self.effects.join(", ")));
        }
        if self.kind == "vocabulary" {
            for key in ["selector", "counting_policy", "threshold"] {
                if let Some(value) = self.details[key].as_str() {
                    text.push_str(&format!("\n{}: {value}", key.replace('_', " ")));
                }
            }
        }
        text
    }
}

#[derive(Clone, Debug, Default)]
pub struct Analysis {
    pub origins: BTreeMap<String, ModuleOrigin>,
    pub sources: BTreeMap<String, Arc<SourceSnapshot>>,
    pub facts: Vec<Arc<Fact>>,
    pub diagnostics: BTreeMap<String, Vec<Value>>,
    pub modules: BTreeMap<String, Arc<rava_syntax::Module>>,
    pub source_hashes: BTreeMap<String, String>,
    pub configuration: String,
    pub interfaces: ModuleTable<String>,
    pub imports: ModuleTable<Vec<ModuleIdentity>>,
    pub domains: BTreeMap<String, String>,
    pub completion_types: BTreeMap<String, BTreeMap<usize, String>>,
    pub(crate) physical_completion_types: Option<physical_bindings::Types>,
    pub successful: bool,
    pub(crate) scope_revision: u64,
    pub(crate) ownership_bytes: usize,
    pub(crate) configured_external: usize,
    pub(crate) configured_registry: Option<configured::Shared>,
    pub(crate) checked_metadata_bytes: OnceLock<usize>,
    pub(crate) export_metadata_bytes: OnceLock<usize>,
    pub(crate) receiver_context: OnceLock<Option<rava_compiler::editor::ReceiverContext>>,
    pub(crate) metadata_input: Option<crate::metadata::editor::Input>,
    pub(crate) checked_metadata_cache:
        OnceLock<Result<rava_compiler::metadata::CheckedMetadata, Vec<Diagnostic>>>,
    pub(crate) metadata_cache: OnceLock<Result<crate::metadata::export::Export, Vec<Diagnostic>>>,
}
impl Analysis {
    pub fn input_state(&self) -> &'static str {
        self.package().map_or("ordinary", Package::input_state)
    }
    pub(crate) fn receiver_fields(
        &self,
        uri: &str,
        binding: Span,
        path: &[String],
        access: Span,
    ) -> Vec<(String, String)> {
        self.receiver_context(uri)
            .map_or_else(Vec::new, |context| context.fields(binding, path, access))
    }

    pub(crate) fn receiver_context(
        &self,
        uri: &str,
    ) -> Option<&rava_compiler::editor::ReceiverContext> {
        self.receiver_context
            .get_or_init(|| match &self.metadata_input {
                Some(crate::metadata::editor::Input::Package(package)) => {
                    rava_compiler::editor::ReceiverContext::from_package(package)
                }
                Some(crate::metadata::editor::Input::Standalone { source, .. }) => {
                    self.modules.get(uri).and_then(|module| {
                        rava_compiler::editor::ReceiverContext::from_source(
                            (**module).clone(),
                            source,
                        )
                    })
                }
                None => None,
            })
            .as_ref()
    }

    pub(crate) fn checked_metadata(
        &self,
    ) -> Result<&rava_compiler::metadata::CheckedMetadata, &[Diagnostic]> {
        self.checked_metadata_cache
            .get_or_init(|| {
                if let Some(registry) = &self.configured_registry
                    && let Some(package) = self.package()
                {
                    let mut live = configured::lock(registry).map_err(|error| error.diagnostics)?;
                    let external = live
                        .used()
                        .checked_sub(package.metadata_bytes())
                        .expect("registered configured Package");
                    let admitted = rava_compiler::metadata::checked_package_with_retained(
                        package,
                        rava_compiler::metadata::View::Local,
                        external,
                    )?;
                    let _ = self.checked_metadata_bytes.set(admitted.metadata_bytes());
                    return Ok(admitted.into_checked());
                }
                self.metadata_input
                    .as_ref()
                    .map_or_else(|| Err(Vec::new()), crate::metadata::editor::Input::checked)
            })
            .as_ref()
            .map_err(Vec::as_slice)
    }
    pub fn metadata(&self) -> Result<&crate::metadata::export::Export, &[Diagnostic]> {
        self.metadata_cache
            .get_or_init(|| {
                if let Some(registry) = &self.configured_registry {
                    let checked = self.checked_metadata().map_err(<[Diagnostic]>::to_vec)?;
                    let mut live = configured::lock(registry).map_err(|error| error.diagnostics)?;
                    let admitted = crate::metadata::export::assemble_with_retained(
                        checked,
                        rava_compiler::metadata::View::Local,
                        live.used(),
                    )?;
                    let (export, bytes) = admitted.into_parts();
                    let _ = self.export_metadata_bytes.set(bytes);
                    return Ok(export);
                }
                crate::metadata::export::assemble(
                    self.checked_metadata().map_err(<[Diagnostic]>::to_vec)?,
                    rava_compiler::metadata::View::Local,
                )
            })
            .as_ref()
            .map_err(Vec::as_slice)
    }
    pub(crate) fn add_source(&mut self, source: Arc<SourceSnapshot>) {
        if let Ok(uri) = uri_from_path(Path::new(source.name())) {
            self.source_hashes
                .insert(uri.clone(), hash(source.text().as_bytes()));
            self.diagnostics.entry(uri.clone()).or_default();
            self.sources.insert(uri, source);
        }
    }
    fn locate(&self, span: Span) -> Option<Location> {
        self.sources
            .values()
            .find_map(|source| location(source, span))
    }
    pub(crate) fn add_diagnostics(&mut self, diagnostics: &[Diagnostic], fallback: &str) {
        for diagnostic in diagnostics {
            let primary = diagnostic
                .labels
                .iter()
                .find(|l| l.primary)
                .or(diagnostic.labels.first());
            let at = primary.and_then(|l| self.locate(l.span));
            let uri = at.as_ref().map_or(fallback, |l| &l.uri).to_owned();
            let range = at.as_ref().map_or_else(
                || json!({"start":{"line":0,"character":0},"end":{"line":0,"character":0}}),
                Location::range,
            );
            // The error's own place and labels without words are not repeated as related
            // information, so an editor shows each place once.
            let related = diagnostic
                .labels
                .iter()
                .filter(|label| !label.primary && !label.message.is_empty())
                .filter_map(|label| {
                    Some(
                        json!({"location":self.locate(label.span)?.json(),"message":label.message}),
                    )
                })
                .collect::<Vec<_>>();
            self.diagnostics.entry(uri).or_default().push(json!({"range":range,
                "severity":match diagnostic.severity { Severity::Error=>1, Severity::Warning=>2 },
                "code":diagnostic.code,"source":"rava","message":rava_diagnostics::message(diagnostic),
                "relatedInformation":related,"data":{"rule":diagnostic.rule,"notes":diagnostic.notes,
                    "explanation": diagnostic.explanation.as_ref().map(|e| rava_diagnostics::machine::explanation_json(
                        &rava_diagnostics::Sources::new(self.sources.values().map(Arc::as_ref)), e))}}));
        }
    }
    fn index(&mut self, program: &VerifiedProgram) -> Result<(), WorkspaceError> {
        if let Some(graph) = self.package().and_then(Package::resolved_sources) {
            let (facts, bytes) = physical_facts::project(self, program, graph)?;
            self.facts = facts;
            self.ownership_bytes = bytes;
            return Ok(());
        }
        for fact in program.semantic_facts() {
            let Some(at) = self.locate(fact.span) else {
                continue;
            };
            let details = match &fact.details {
                Details::Declaration { role } | Details::Reference { role } => json!({"role":role}),
                Details::Call {
                    arguments,
                    type_arguments,
                } => {
                    json!({"type_arguments":type_arguments.iter().map(|(name,ty)|json!({"name":name,"type":ty})).collect::<Vec<_>>(),"arguments":arguments.iter().filter_map(|arg| Some(json!({"label":arg.label,"parameter":arg.parameter,"type":arg.ty,"location":self.locate(arg.span)?.json(),"bytes":[arg.span.range().start,arg.span.range().end]}))).collect::<Vec<_>>()})
                }
                Details::Projection { owner_type, field } => {
                    json!({"owner_type":owner_type,"field":field})
                }
                Details::QueryStage {
                    row_binding,
                    row_type,
                    input_type,
                    output_type,
                    parallel_requested,
                    execution_schedule,
                } => {
                    json!({"row_binding":row_binding,"row_type":row_type,"input_type":input_type,"output_type":output_type,"parallel_requested":parallel_requested,"execution_schedule":execution_schedule.name(),"schedule_reason":execution_schedule.reason(*parallel_requested)})
                }
                Details::Vocabulary {
                    selector,
                    counting_policy,
                    threshold,
                    fingerprint,
                    dependencies,
                } => {
                    json!({"selector":selector,"counting_policy":counting_policy,"threshold":threshold,"fingerprint":fingerprint,"dependencies":dependencies})
                }
                Details::Exit {
                    target_kind,
                    target,
                } => json!({"target_kind":target_kind,"target":target}),
            };
            self.facts.push(Arc::new(Fact {
                kind: fact.kind.name().into(),
                identity: fact.identity.clone(),
                ty: fact.display_type.clone(),
                effects: fact.effects.clone(),
                location: at,
                definition: fact.definition.and_then(|s| self.locate(s)),
                details,
            }));
        }
        self.facts.sort_by(|a, b| {
            (
                &a.location.uri,
                a.location.bytes.start,
                a.location.bytes.end,
                &a.kind,
                &a.identity,
            )
                .cmp(&(
                    &b.location.uri,
                    b.location.bytes.start,
                    b.location.bytes.end,
                    &b.kind,
                    &b.identity,
                ))
        });
        self.facts.dedup_by(|a, b| a.json() == b.json());
        Ok(())
    }
    fn index_completion_types(&mut self, bindings: Vec<(Span, String)>) {
        for (span, ty) in bindings {
            if let Some(at) = self.locate(span) {
                self.completion_types
                    .entry(at.uri)
                    .or_default()
                    .insert(at.bytes.start, ty);
            }
        }
    }
    pub(crate) fn completion_type(&self, uri: &str, byte: usize) -> Option<&String> {
        match &self.physical_completion_types {
            Some(values) => values.get(uri, byte),
            None => self.completion_types.get(uri)?.get(&byte),
        }
    }
    fn completion_types_view(&self) -> physical_bindings::View<'_> {
        match &self.physical_completion_types {
            Some(values) => physical_bindings::View::Resolved(values),
            None => physical_bindings::View::Legacy(&self.completion_types),
        }
    }
    fn index_inferred_types(
        &mut self,
        context: &rava_compiler::editor::ReceiverContext,
    ) -> Result<(), WorkspaceError> {
        if let Some(graph) = self.package().and_then(Package::resolved_sources) {
            let (types, bytes) = physical_bindings::project(self, context, graph)?;
            self.physical_completion_types = Some(types);
            self.ownership_bytes = bytes;
        } else {
            self.index_completion_types(context.inferred_bindings());
        }
        Ok(())
    }
    /// Internal cache-comparison view. Public tooling uses `metadata()` and its
    /// checked identity wire profile.
    pub fn semantic_json(&self) -> Value {
        json!({"facts":self.facts.iter().map(|f| f.json()).collect::<Vec<_>>(),"diagnostics":self.diagnostics,"interfaces":self.interface_json(),"imports":self.import_json(),"completion_types":self.completion_types_view()})
    }
    pub fn fact_at(&self, uri: &str, position: Position) -> Option<&Fact> {
        let byte = byte_offset(self.sources.get(uri)?, position)?;
        let written = crate::refactoring::WrittenNames::new(self);
        if let Some(fact) = self
            .facts
            .iter()
            .filter(|fact| fact.location.uri == uri)
            .filter_map(|fact| {
                let at = written.selection(fact)?;
                at.bytes.contains(&byte).then_some((at.bytes.len(), fact))
            })
            .min_by_key(|(length, fact)| {
                (
                    *length,
                    match fact.kind.as_str() {
                        "reference" | "projection" => 0,
                        "call" => 1,
                        _ => 2,
                    },
                )
            })
            .map(|(_, fact)| fact.as_ref())
        {
            return Some(fact);
        }
        self.facts
            .iter()
            .filter(|f| {
                f.location.uri == uri
                    && self
                        .sources
                        .get(uri)
                        .is_some_and(|source| f.presentation(source).contains(uri, byte))
            })
            .min_by_key(|f| {
                (
                    f.location.bytes.len(),
                    match f.kind.as_str() {
                        "reference" | "projection" => 0,
                        "call" => 1,
                        _ => 2,
                    },
                )
            })
            .map(AsRef::as_ref)
    }
    pub fn hover(&self, uri: &str, position: Position) -> Value {
        self.fact_at(uri, position).map_or(Value::Null, |fact| {
            let mut text=fact.description();
            if let Some(contract)=crate::metadata::editor::hover_contract(self,fact) { text.push_str("\n\n"); text.push_str(&contract); }
            if let Some(prose)=crate::metadata::editor::hover_documentation(self,fact) { text.push_str("\n\n"); text.push_str(&prose); }
            json!({"contents":{"kind":"plaintext","value":text},"range":fact.presentation(&self.sources[uri]).range()})
        })
    }
    /// Hover as Markdown for a writer: the signature in a `rava` block, the
    /// summary, when it fails and its first example.
    pub fn hover_markdown(&self, uri: &str, position: Position) -> Value {
        self.fact_at(uri, position).map_or(Value::Null, |fact| {
            let mut text = format!("```rava\n{}\n```", fact.description());
            if let Some(contract) = crate::metadata::editor::hover_contract(self, fact) {
                text.push_str("\n\n");
                text.push_str(&contract);
            }
            if let Some(docs) = crate::metadata::editor::hover_writer(self, fact) {
                if let Some(summary) = docs.summary {
                    text.push_str("\n\n");
                    text.push_str(&summary);
                }
                if let Some(failure) = docs.failure {
                    text.push_str("\n\n**When it fails:** ");
                    text.push_str(&failure);
                }
                if let Some(example) = docs.example {
                    // A test-shaped example, `return (call …) == (value)`, is shown as the call
                    // and what it gives.
                    let shown = example.lines().find_map(|line| test_shaped(line.trim()));
                    match shown {
                        Some((call, value)) => {
                            text.push_str("\n\n**Example**\n\n```rava\n");
                            text.push_str(&call);
                            text.push_str("\n```\ngives `");
                            text.push_str(&value);
                            text.push('`');
                        }
                        None => {
                            text.push_str("\n\n**Example**\n\n```rava\n");
                            text.push_str(&example);
                            text.push_str("\n```");
                        }
                    }
                }
            }
            json!({"contents":{"kind":"markdown","value":text},"range":fact.presentation(&self.sources[uri]).range()})
        })
    }
    pub fn definition(&self, uri: &str, position: Position) -> Value {
        self.fact_at(uri, position)
            .and_then(|f| f.definition.as_ref())
            .map_or(Value::Null, Location::json)
    }
    /// A definition link whose origin covers the whole name under the pointer, so that an
    /// editor underlines `read file` or `Strings.trim whitespace` whole.
    pub fn definition_link(&self, uri: &str, position: Position) -> Value {
        let Some(fact) = self.fact_at(uri, position) else {
            return Value::Null;
        };
        let Some(target) = fact.definition.as_ref() else {
            return Value::Null;
        };
        let range = target.json()["range"].clone();
        let source = &self.sources[uri];
        let mut origin = fact.presentation(source);
        // A call's origin is its name, `Strings.trim whitespace`, not the whole call.
        if fact.kind == "call" {
            let text = &source.text()[origin.bytes.clone()];
            let start = text
                .strip_prefix("call")
                .map_or(0, |rest| text.len() - rest.trim_start().len());
            let end = text[start..].find('(').map_or(text.len(), |at| start + at);
            let name = text[start..end].trim_end();
            if let Some(narrowed) = source
                .span(origin.bytes.start + start..origin.bytes.start + start + name.len())
                .ok()
                .and_then(|span| location(source, span))
            {
                origin = narrowed;
            }
        }
        json!([{
            "originSelectionRange": origin.range(),
            "targetUri": target.uri,
            "targetRange": range,
            "targetSelectionRange": range,
        }])
    }
}

/// `return (call …) == value` or `return (call …) is value`, the shape most library examples
/// take, read as the call and the value it gives.
fn test_shaped(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("return (call ")?;
    let mut depth = 1usize;
    let mut end = None;
    for (at, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let call = format!("call {}", &rest[..end]);
    let tail = rest[end + 1..].trim_start();
    let value = tail
        .strip_prefix("==")
        .or_else(|| tail.strip_prefix("is "))?
        .trim();
    let value = value
        .strip_prefix('(')
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(value);
    Some((call, value.to_owned()))
}

pub struct ToolingWorkspace {
    documents: BTreeMap<String, Document>,
    cache: crate::cache::ToolingCache,
    standard_context: StandardContext,
    selection: Arc<scope::Selection>,
    selection_parent_bytes: usize,
    scope_revision: u64,
    configured: Option<Arc<configured::Configured>>,
    configured_registry: Option<configured::Shared>,
}
impl Default for ToolingWorkspace {
    /// A file without a manifest is checked as the language under development, as the CLI does.
    fn default() -> Self {
        Self::with_standard_context(
            StandardContext::capture().with_profile(rava_core::LanguageProfile::CURRENT),
        )
    }
}
impl ToolingWorkspace {
    pub fn with_standard_context(standard_context: StandardContext) -> Self {
        Self {
            documents: BTreeMap::new(),
            cache: Default::default(),
            standard_context,
            selection: Default::default(),
            selection_parent_bytes: 0,
            scope_revision: 0,
            configured: None,
            configured_registry: None,
        }
    }
    pub fn with_cache_limits(sources: usize, analyses: usize) -> Result<Self, WorkspaceError> {
        Ok(Self {
            documents: BTreeMap::new(),
            cache: crate::cache::ToolingCache::with_limits(sources, analyses)?,
            standard_context: StandardContext::capture()
                .with_profile(rava_core::LanguageProfile::CURRENT),
            selection: Default::default(),
            selection_parent_bytes: 0,
            scope_revision: 0,
            configured: None,
            configured_registry: None,
        })
    }
    pub fn cache_statistics(&self) -> crate::cache::CacheStatistics {
        self.cache.statistics()
    }
    pub(crate) fn refactoring_copy(&self) -> Self {
        Self {
            documents: self.documents.clone(),
            cache: Default::default(),
            standard_context: self.standard_context.clone(),
            selection: self.selection.clone(),
            selection_parent_bytes: self
                .selection_parent_bytes
                .saturating_add(self.selection.bytes()),
            scope_revision: self.scope_revision,
            configured: self.configured.clone(),
            configured_registry: self.configured_registry.clone(),
        }
    }
    pub fn documents(&self) -> &BTreeMap<String, Document> {
        &self.documents
    }
    pub fn canonical_uri(uri: &str) -> Result<String, WorkspaceError> {
        uri_from_path(&path_from_uri(uri)?)
    }
    pub fn open(&mut self, uri: &str, version: i64, text: &str) -> Result<(), WorkspaceError> {
        let uri = Self::canonical_uri(uri)?;
        if self.documents.contains_key(&uri) {
            return Err(WorkspaceError::requirement(
                Reason::WorkspaceState,
                &uri,
                "open this document",
                "The document is already open. Send a document change to replace its contents.",
            ));
        }
        if self.documents.len() >= MAX_OPEN_DOCUMENTS {
            return Err(WorkspaceError::limit(
                "open documents",
                MAX_OPEN_DOCUMENTS,
                self.documents.len().saturating_add(1),
            ));
        }
        self.replace(uri, version, text)
    }
    fn replace(&mut self, uri: String, version: i64, text: &str) -> Result<(), WorkspaceError> {
        let path = path_from_uri(&uri)?;
        let source = if let Some(source) = self
            .standard_context
            .source_for_path(&path)
            .map_err(WorkspaceError::single)?
        {
            if source.text() != text {
                return Err(WorkspaceError::single(
                    self.standard_context.readonly_error(&path),
                ));
            }
            source
        } else if let Some(previous) = self.documents.get(&uri) {
            previous
                .source
                .revised(text.as_bytes(), SourceLimit::default())
                .map_err(|e| WorkspaceError::single(e.diagnostic(previous.source.name())))?
        } else {
            SourceStore::default()
                .add(
                    path.to_string_lossy(),
                    text.as_bytes(),
                    SourceLimit::default(),
                )
                .map_err(|e| WorkspaceError::single(e.diagnostic(&path.to_string_lossy())))?
        };
        let document = Document {
            uri: uri.clone(),
            version,
            source,
            hash: hash(text.as_bytes()),
        };
        self.documents.insert(uri, document);
        Ok(())
    }
    pub fn change(&mut self, uri: &str, version: i64, text: &str) -> Result<(), WorkspaceError> {
        let uri = Self::canonical_uri(uri)?;
        let path = path_from_uri(&uri)?;
        if self
            .standard_context
            .source_for_path(&path)
            .map_err(WorkspaceError::single)?
            .is_some()
        {
            return Err(WorkspaceError::single(
                self.standard_context.readonly_error(&path),
            ));
        }
        let document = self.documents.get(&uri).ok_or_else(|| {
            WorkspaceError::requirement(
                Reason::WorkspaceState,
                &uri,
                "change this document",
                "Open the document before applying changes.",
            )
        })?;
        if version <= document.version {
            return Err(WorkspaceError::version(&uri, document.version, version));
        }
        self.replace(uri, version, text)
    }
    pub fn close(&mut self, uri: &str) -> Result<(), WorkspaceError> {
        let uri = Self::canonical_uri(uri)?;
        self.documents.get(&uri).ok_or_else(|| {
            WorkspaceError::requirement(
                Reason::WorkspaceState,
                &uri,
                "close this document",
                "Only an open document can be closed.",
            )
        })?;
        self.forget_authority(&uri)?;
        self.documents.remove(&uri);
        Ok(())
    }
    pub fn source(&self, uri: &str) -> Result<Arc<SourceSnapshot>, WorkspaceError> {
        let uri = Self::canonical_uri(uri)?;
        let path = path_from_uri(&uri)?;
        if let Some(source) = self
            .standard_context
            .source_for_path(&path)
            .map_err(WorkspaceError::single)?
        {
            return Ok(source);
        }
        if let Some(document) = self.documents.get(&uri) {
            return Ok(document.source.clone());
        }
        let path = path_from_uri(&uri)?;
        rava_compiler::package::read_source(&path).map_err(WorkspaceError::single)
    }
    pub fn format(&mut self, uri: &str) -> Result<Value, WorkspaceError> {
        let path = path_from_uri(uri)?;
        if self
            .standard_context
            .source_for_path(&path)
            .map_err(WorkspaceError::single)?
            .is_some()
        {
            return Err(WorkspaceError::single(
                self.standard_context.readonly_error(&path),
            ));
        }
        if !self.selection.roots.is_empty() || !self.selection.authority.is_empty() {
            let analysis = self.analyze(uri)?;
            self.check_edit_authority(&analysis, uri)?;
        }
        let source = self.source(uri)?;
        let result = self.cache.format(source.clone())?;
        if !result.changed {
            return Ok(json!([]));
        }
        let range = location(
            &source,
            source
                .span(0..source.text().len())
                .map_err(|e| WorkspaceError::single(e.diagnostic(source.name())))?,
        )
        .ok_or_else(|| {
            WorkspaceError::requirement(
                Reason::WorkspaceLocation,
                uri,
                "locate the formatting replacement",
                "The replacement must belong to the current immutable source snapshot.",
            )
        })?;
        Ok(json!([{"range":range.range(),"newText":result.text}]))
    }
    pub fn manifest_for(&self, uri: &str) -> Option<PathBuf> {
        let path = path_from_uri(uri).ok()?;
        for parent in path.parent()?.ancestors() {
            let manifest = parent.join("rava.toml");
            if manifest.is_file() {
                return Some(manifest);
            }
        }
        None
    }
    fn complete_sources(&mut self, result: &mut Analysis, uri: &str) -> Result<(), WorkspaceError> {
        if !result.sources.contains_key(uri) {
            let source = self.source(uri)?;
            let source_uri = uri_from_path(Path::new(source.name()))?;
            let source = result.sources.get(&source_uri).cloned().unwrap_or(source);
            result.add_source(source.clone());
            // Aliases inspect the same verified snapshot. Definitions retain its
            // real source URI, while edit checks retain its Standard ownership.
            if source_uri != uri {
                if let Some(origin) = result.origins.get(&source_uri).cloned() {
                    result.origins.insert(uri.to_owned(), origin);
                }
                if let Some(module) = result.modules.get(&source_uri).cloned() {
                    result.modules.insert(uri.to_owned(), module);
                }
                result
                    .source_hashes
                    .insert(uri.to_owned(), hash(source.text().as_bytes()));
                result.sources.insert(uri.to_owned(), source);
            }
        }
        for (uri, source) in result.sources.clone() {
            if uri.ends_with(".rava") && !result.modules.contains_key(&uri) {
                if result
                    .package()
                    .is_some_and(|package| package.resolved_sources().is_some())
                {
                    // Physical aliases retain the graph's original revision even
                    // when an older cache entry contains the same text and path.
                    let mut parsed = rava_syntax::parse_recovering(&source);
                    if !parsed.diagnostics.is_empty() {
                        parsed.module = rava_syntax::parse_for_editor(&source).module;
                    }
                    result.modules.insert(uri, Arc::new(parsed.module));
                } else {
                    let parsed = self.cache.parse(source);
                    result.add_source(parsed.source.clone());
                    result.modules.insert(uri, parsed.module.clone());
                }
            }
        }
        Ok(())
    }
    fn analysis_key(
        &self,
        result: &Analysis,
        target: &str,
        uri: &str,
    ) -> Result<String, WorkspaceError> {
        let base = ownership::json_hash(&(
            target,
            uri,
            PROFILE,
            rava_source::diagnostic::ANALYSIS_SCHEMA_VERSION,
            &result.source_hashes,
            &result.configuration,
            result.input_state(),
        ))?;
        if result
            .package()
            .is_some_and(|package| package.resolved_sources().is_some())
        {
            ownership::physical_analysis_key(&base, self.scope_revision, &self.documents)
        } else {
            Ok(base)
        }
    }
    fn analyze_package(
        &mut self,
        uri: &str,
        loaded: Result<Arc<Package>, PackageError>,
    ) -> Result<Arc<Analysis>, WorkspaceError> {
        let mut result = Analysis {
            scope_revision: self.scope_revision,
            ..Analysis::default()
        };
        match loaded {
            Ok(package) => {
                self.require_package_selection(&package)?;
                self.remember_package(&package)?;
                let shared = package
                    .configuration()
                    .and_then(|_| self.configured_registry.clone());
                let mut registry = shared.as_ref().map(configured::lock).transpose()?;
                let mut result = Analysis {
                    metadata_input: Some(crate::metadata::editor::Input::Package(package.clone())),
                    ..result
                };
                result.ownership_bytes = ownership::admit_import_copies(&package)?;
                if let Some(live) = registry.as_mut() {
                    let retained = live.used().saturating_add(self.live_selection_bytes());
                    let controls = configured::analysis_controls(&package, retained)?;
                    let external = retained
                        .checked_sub(package.metadata_bytes())
                        .expect("registered Package");
                    result.ownership_bytes = result
                        .ownership_bytes
                        .saturating_add(external)
                        .saturating_add(controls);
                    configured::admit_analysis(result.ownership_bytes)?;
                    result.configured_external = external;
                    result.configured_registry = shared.clone();
                }
                result.imports = ModuleTable::with_capacity(package.modules.len())?;
                if registry.is_some() {
                    let graph = package.resolved_sources().expect("configured graph");
                    for node in graph.discovery().nodes() {
                        result.add_source(Arc::new(node.manifest_source().clone()));
                    }
                    for source in graph.sources() {
                        result.add_source(source.snapshot().clone());
                    }
                } else {
                    for source in package.sources() {
                        result.add_source(source);
                    }
                }
                result.configuration = if let Some(configuration) = package.configuration() {
                    configuration.digest().as_str().to_owned()
                } else {
                    hash(
                        json!([
                            package.manifest.data.get("project"),
                            package.manifest.data.get("grants"),
                            package.manifest.data.get("adapters"),
                            package.manifest.adapter_identities,
                            package.standard_identity(),
                        ])
                        .to_string()
                        .as_bytes(),
                    )
                };
                for (owner, unit) in &package.modules {
                    let module_uri = uri_from_path(Path::new(unit.source.name()))?;
                    result
                        .origins
                        .insert(module_uri.clone(), unit.origin().clone());
                    result
                        .domains
                        .insert(module_uri.clone(), unit.domain.clone());
                    let mut imports = Vec::new();
                    imports
                        .try_reserve_exact(unit.ast.imports.len())
                        .map_err(|_| {
                            WorkspaceError::limit(
                                "editor module imports",
                                4096,
                                unit.ast.imports.len(),
                            )
                        })?;
                    if let Some(graph) = package.resolved_sources() {
                        let physical =
                            rava_compiler::package::local::PhysicalSourceId::of(&unit.source);
                        let rows = graph.imports();
                        let start = rows.partition_point(|row| row.physical_source() < physical);
                        let end = rows.partition_point(|row| row.physical_source() <= physical);
                        for row in &rows[start..end] {
                            imports.push(ownership::copy_owner(row.target())?);
                        }
                    } else {
                        for import in &unit.ast.imports {
                            if let Some(target) = package.import_target(unit, &import.alias) {
                                imports.push(ownership::copy_owner(target)?);
                            }
                        }
                    }
                    result
                        .imports
                        .push_sorted(ownership::copy_owner(owner)?, imports);
                    // The unit's AST and source have matching revision identities;
                    // an independently cached parse may have identical bytes but
                    // spans belonging to another immutable source snapshot.
                    result
                        .modules
                        .insert(module_uri, Arc::new(unit.ast.clone()));
                }
                self.complete_sources(&mut result, uri)?;
                let target = package.manifest_source.name().to_owned();
                let key = self.analysis_key(&result, &target, uri)?;
                // Loading above revalidates the selected bundle before cache reuse.
                if let Some(cached) = self.cache.analysis(&key) {
                    return Ok(cached);
                }
                let compiled = if registry.is_some() {
                    package.compile_with_retained(
                        None,
                        result
                            .ownership_bytes
                            .checked_sub(package.metadata_bytes())
                            .expect("Package baseline admitted"),
                    )
                } else {
                    package.compile(None)
                };
                match compiled {
                    Ok(program) => {
                        let interfaces = if package.resolved_sources().is_some() {
                            let available =
                                ownership::interface_allowance(result.ownership_bytes, &program)?;
                            Some(
                                package
                                    .interfaces_with_metadata_limit(&program, available)
                                    .map_err(WorkspaceError::single)?,
                            )
                        } else {
                            package.interfaces(&program).ok()
                        };
                        if let Some(interfaces) = interfaces {
                            result.interfaces = ModuleTable::with_capacity(interfaces.len())?;
                            for (owner, value) in interfaces {
                                result
                                    .interfaces
                                    .push_sorted(owner, ownership::json_hash(&value)?);
                            }
                        }
                        result.index(&program)?;
                        result.successful = true;
                    }
                    Err(diagnostics) => {
                        result.add_diagnostics(&diagnostics, uri);
                        let context =
                            rava_compiler::editor::ReceiverContext::from_package(&package);
                        if let Some(context) = &context {
                            result.index_inferred_types(context)?;
                        }
                        let _ = result.receiver_context.set(context);
                    }
                }
                if let Some(live) = registry.as_mut() {
                    live.prepare_analysis(&result)?;
                }
                let value = self.cache.finish(target, key, result);
                if let Some(live) = registry.as_mut() {
                    live.analysis(&value)?;
                }
                Ok(value)
            }
            Err(error) => {
                for source in error.sources {
                    result.add_source(source);
                }
                result.add_diagnostics(&error.diagnostics, uri);
                self.complete_sources(&mut result, uri)?;
                Ok(Arc::new(result))
            }
        }
    }
    pub fn analyze(&mut self, uri: &str) -> Result<Arc<Analysis>, WorkspaceError> {
        let uri = Self::canonical_uri(uri)?;
        if self.configured.is_some() {
            return self.analyze_configured(&uri);
        }
        let context = self.standard_context.clone();
        if let Some(source) = context
            .source_for_path(&path_from_uri(&uri)?)
            .map_err(WorkspaceError::single)?
        {
            let package = Package::standard_for_editor_with_context(source, &context);
            return self.analyze_package(&uri, package.map(Arc::new));
        }
        if let Some(manifest) = self.selected_manifest(&uri)? {
            let loaded = self.load_editor_package(&manifest);
            if !self.selection.roots.is_empty() {
                match &loaded {
                    Ok(package) => self.validate_selected_package(package, &uri)?,
                    Err(error) => {
                        return Err(WorkspaceError::new(
                            error.diagnostics.clone(),
                            error.sources.clone(),
                        ));
                    }
                }
            }
            return self.analyze_package(&uri, loaded);
        }
        let parsed = self.cache.parse(self.source(&uri)?);
        if !parsed.module.imports.is_empty() {
            let loaded = Package::standalone_with_parser_and_context(
                parsed.source.clone(),
                &context,
                &mut |source| {
                    let parsed = self.cache.parse(source);
                    (parsed.source.clone(), parsed.syntax.clone())
                },
            );
            return self.analyze_package(&uri, loaded.map(Arc::new));
        }
        let mut result = Analysis {
            scope_revision: self.scope_revision,
            metadata_input: Some(crate::metadata::editor::Input::Standalone {
                source: parsed.source.clone(),
                context,
            }),
            ..Analysis::default()
        };
        result.add_source(parsed.source.clone());
        result.modules.insert(uri.clone(), parsed.module.clone());
        let key = self.analysis_key(&result, &uri, &uri)?;
        if let Some(cached) = self.cache.analysis(&key) {
            return Ok(cached);
        }
        let checked = if let Some(complete) = parsed.syntax.complete() {
            rava_compiler::compile_parsed(&parsed.source, complete.clone())
        } else {
            Err(rava_compiler::analyze(&parsed.source).diagnostics)
        };
        match checked {
            Ok(program) => {
                result.index(&program)?;
                result.successful = true;
            }
            Err(diagnostics) => {
                result.add_diagnostics(&diagnostics, &uri);
                let context = rava_compiler::editor::ReceiverContext::from_source(
                    (*parsed.module).clone(),
                    &parsed.source,
                );
                if let Some(context) = &context {
                    result.index_completion_types(context.inferred_bindings());
                }
                let _ = result.receiver_context.set(context);
            }
        }
        Ok(self.cache.finish(uri, key, result))
    }
}

#[cfg(test)]
mod example_tests {
    #[test]
    fn test_shaped_examples_read_as_a_call_and_its_value() {
        assert_eq!(
            super::test_shaped(r#"return (call Strings.trim whitespace(from: " a ")) == ("a")"#),
            Some((
                r#"call Strings.trim whitespace(from: " a ")"#.into(),
                r#""a""#.into()
            ))
        );
        assert_eq!(
            super::test_shaped(r#"return (call Binary.encode hex(from: call encode utf8(from: ""), lettercase: Binary.HexCase.Lower)) == """#),
            Some((r#"call Binary.encode hex(from: call encode utf8(from: ""), lettercase: Binary.HexCase.Lower)"#.into(), r#""""#.into()))
        );
        assert_eq!(super::test_shaped("return true"), None);
    }
}
