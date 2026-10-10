//! Configured suites publish the existing resolved capsule and parent receipt.
use super::*;
use rava_compiler::{
    metadata::CheckedTest,
    package::{HostSession, local::SourceRole},
};
use rava_diagnostics::test_sources::{ResolvedSourceInput, ResolvedSourceKind, SourceMap};
use rava_host::{source_files::SourceDirectory, test_process::launch::LaunchContext};
use rava_source::Span;
use rava_source::identity::{InlineType, ModuleIdentity, SymbolKey};
use std::{
    mem::size_of,
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
};
use testing_worker::parent::{self, NativeReport, ParentError, ReceiptSettlement, ReceiptStatus};

pub(super) struct Inputs<'a> {
    pub options: &'a Options,
    pub package: &'a Package,
    pub export: &'a Export,
    pub session: &'a HostSession,
    pub launch: &'a LaunchContext,
    pub retained: usize,
}
#[derive(Clone, Copy)]
pub(super) enum Selection {
    Test(usize),
    Example(usize),
}

struct Budget {
    used: usize,
}
impl Budget {
    fn new(retained: usize) -> Result<Self, Vec<Diagnostic>> {
        let mut budget = Self { used: 0 };
        budget.add(retained)?;
        Ok(budget)
    }
    fn add(&mut self, bytes: usize) -> Result<(), Vec<Diagnostic>> {
        let observed = self.used.saturating_add(bytes);
        if observed > capsule::MAX_RESOLVED_METADATA {
            return Err(limit(observed));
        }
        self.used = observed;
        Ok(())
    }
    fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted configured test owner");
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Vec<Diagnostic>> {
        self.add(count.saturating_mul(size_of::<T>()))?;
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(|_| allocation())?;
        self.add(
            values
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(values)
    }
    fn text(&mut self, value: &str) -> Result<String, Vec<Diagnostic>> {
        self.add(value.len())?;
        let mut text = String::new();
        text.try_reserve_exact(value.len())
            .map_err(|_| allocation())?;
        self.add(text.capacity().saturating_sub(value.len()))?;
        text.push_str(value);
        Ok(text)
    }
    fn digest(&mut self, bytes: &[u8]) -> Result<String, Vec<Diagnostic>> {
        self.add(64)?;
        let digest = metadata::digest(bytes);
        self.add(digest.capacity().saturating_sub(64))?;
        Ok(digest)
    }
    // Module/example bodies retain their established source arenas. Manifests
    // additionally enter graph metadata, as they do in Capture2/SourceInputs2.
    fn body(&mut self, value: &str, kind: capsule::SourceKind2) -> Result<String, Vec<Diagnostic>> {
        let maximum = match kind {
            capsule::SourceKind2::Example => capsule::MAX_EXAMPLE_BYTES,
            capsule::SourceKind2::Module => {
                capsule::MAX_PROJECT_BYTES + capsule::MAX_STANDARD_BYTES
            }
            capsule::SourceKind2::Manifest => capsule::MAX_RESOLVED_METADATA,
        };
        if value.len() > maximum {
            return Err(limit(value.len()));
        }
        if kind == capsule::SourceKind2::Manifest {
            self.add(value.len())?;
        }
        let mut text = String::new();
        text.try_reserve_exact(value.len())
            .map_err(|_| allocation())?;
        if text.capacity() > maximum {
            return Err(limit(text.capacity()));
        }
        if kind == capsule::SourceKind2::Manifest {
            self.add(text.capacity().saturating_sub(value.len()))?;
        }
        text.push_str(value);
        Ok(text)
    }
    fn key(&mut self, key: &SymbolKey) -> Result<SymbolKey, Vec<Diagnostic>> {
        let module = match &key.module {
            ModuleIdentity::Project { domain } => ModuleIdentity::Project {
                domain: self.text(domain)?,
            },
            ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
                instance: self.text(instance)?,
                domain: self.text(domain)?,
            },
            ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
                domain: domain.as_ref().map(|value| self.text(value)).transpose()?,
            },
            ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
                catalog_digest: self.text(catalog_digest)?,
            },
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => ModuleIdentity::Standard {
                bundle_digest: self.text(bundle_digest)?,
                domain: self.text(domain)?,
            },
        };
        let mut name = self.vector(key.name.len())?;
        for part in &key.name {
            name.push(self.text(part)?);
        }
        Ok(SymbolKey {
            module,
            kind: key.kind,
            name,
        })
    }
}
fn limit(observed: usize) -> Vec<Diagnostic> {
    vec![
        rava_runtime::RuntimeError::budget(
            "test preparation metadata bytes",
            capsule::MAX_RESOLVED_METADATA as u64,
            Some(observed.min(u64::MAX as usize) as u64),
        )
        .diagnostic("E_LIMIT", "prepare isolated test"),
    ]
}
fn allocation() -> Vec<Diagnostic> {
    vec![
        rava_runtime::RuntimeError::allocation("test preparation metadata bytes", None)
            .diagnostic("E_LIMIT", "prepare isolated test"),
    ]
}
fn capsule_error(error: capsule::Error) -> Vec<Diagnostic> {
    match error {
        capsule::Error::Limit(_) => limit(capsule::MAX_RESOLVED_METADATA + 1),
        capsule::Error::Allocation => allocation(),
        other => vec![error_diagnostic(other.to_string())],
    }
}
fn error_diagnostic(detail: impl Into<String>) -> Diagnostic {
    rava_runtime::test_worker::fault(detail)
}
fn map_error(error: rava_diagnostics::wire::WireError) -> Vec<Diagnostic> {
    match error {
        rava_diagnostics::wire::WireError::Limit => limit(capsule::MAX_RESOLVED_METADATA + 1),
        other => vec![error_diagnostic(format!(
            "The configured test source inventory could not be joined: {other:?}."
        ))],
    }
}
fn original(source: &SourceSnapshot) -> capsule::OriginalSource2 {
    capsule::OriginalSource2 {
        file: source.file().number(),
        revision: source.revision().number(),
    }
}
pub(super) fn diagnostic_sources(
    package: &Package,
    export: &Export,
    retained: usize,
) -> Result<(Vec<Arc<SourceSnapshot>>, usize), Vec<Diagnostic>> {
    let graph = package.resolved_sources().expect("configured source graph");
    let mut budget = Budget::new(retained)?;
    budget.add(size_of::<Vec<Arc<SourceSnapshot>>>() + 2 * size_of::<usize>())?;
    let count = export.sources.physical_sources().count()
        + graph.discovery().nodes().len()
        + export.examples().len();
    let mut sources = budget.vector(count)?;
    sources.extend(
        export
            .sources
            .physical_sources()
            .map(|source| source.snapshot.clone()),
    );
    for node in graph.discovery().nodes() {
        // The immutable bytes and line table are shared. Each manifest retains
        // a new Arc header and snapshot wrapper beside the captured graph.
        budget.add(size_of::<SourceSnapshot>() + 2 * size_of::<usize>())?;
        sources.push(Arc::new(node.manifest_source().clone()));
    }
    sources.extend(
        export
            .examples()
            .iter()
            .map(|input| input.generated.clone()),
    );
    Ok((sources, budget.used - retained))
}
fn parameters(
    test: &CheckedTest,
    catalog: &str,
    budget: &mut Budget,
) -> Result<(capsule::Assertion, Vec<capsule::Parameter>), Vec<Diagnostic>> {
    let assertion = match test.result {
        metadata::TestResult::Bool => capsule::Assertion::Bool,
        metadata::TestResult::Rule => capsule::Assertion::Rule,
        metadata::TestResult::Assessment => capsule::Assertion::Assessment,
    };
    let mut parameters = budget.vector(test.parameters.len())?;
    for parameter in &test.parameters {
        let InlineType::Named {
            declaration,
            arguments,
            ..
        } = &parameter.capability_type
        else {
            return Err(vec![error_diagnostic(
                "A checked test parameter needs its exact Core capability.",
            )]);
        };
        // A Core grant, or a bundled grant carrier's public alias such as
        // `Rava.Environment.EnvironmentGrant`, as entry parameters admit them.
        let kind = match &declaration.module {
            ModuleIdentity::Core { catalog_digest }
                if catalog_digest == catalog
                    && declaration.name.len() == 1
                    && rava_core::entry::GRANTS.contains(&declaration.name[0].as_str()) =>
            {
                Some(declaration.name[0].as_str())
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } if bundle_digest == rava_stdlib::BUNDLE_DIGEST => rava_core::standard::CARRIERS
                .iter()
                .find(|carrier| {
                    carrier.domain == domain
                        && declaration.name.len() == 1
                        && declaration.name[0] == carrier.alias
                        && rava_source::extensions::grant_kind(carrier.public).is_some()
                })
                .map(|carrier| carrier.public),
            _ => None,
        };
        let Some(kind) = kind.filter(|_| arguments.is_empty()) else {
            return Err(vec![error_diagnostic(
                "A checked test parameter differs from the selected Core capability catalog.",
            )]);
        };
        parameters.push(capsule::Parameter {
            label: budget.text(&parameter.label)?,
            kind: budget.text(kind)?,
        });
    }
    Ok((assertion, parameters))
}

type Workspace<'a> = (
    Budget,
    [usize; 16],
    [Option<&'a str>; 8],
    Vec<(capsule::SourceKind2, &'a SourceSnapshot)>,
    [Option<&'a SourceSnapshot>; 5],
    File,
    std::fs::Metadata,
    Option<rava_compiler::package::captured::Capture2>,
    [Option<capsule::Binding2>; 2],
    [Option<capsule::TestIdentity>; 2],
    [Option<capsule::Payload>; 2],
    Option<capsule::RootIdentity>,
    Option<capsule::Declaration2>,
    Vec<capsule::SourceInput2>,
    [String; 6],
);
fn binding(
    inputs: &Inputs<'_>,
    selection: Selection,
    retained: usize,
) -> Result<capsule::Binding2, Vec<Diagnostic>> {
    let configuration = inputs
        .package
        .configuration()
        .expect("selected configured package");
    let mut budget = Budget::new(retained)?;
    budget.add(size_of::<Workspace<'_>>())?;
    let extra = budget
        .used
        .checked_sub(inputs.package.metadata_bytes())
        .expect("complete package baseline");
    let capture = inputs.package.capture_resolved_with_retained(extra)?;
    let capture_bytes = capture.metadata_bytes(configuration)?;
    budget.add(capture_bytes)?;
    let root_manifest = capture
        .root_manifest_original()
        .map(|(file, revision)| capsule::OriginalSource2 { file, revision });
    // SourceDirectory borrows the admitted absolute spelling and refuses symlinks.
    // Its path/control scratch coexists with the complete capture and recipe.
    const ROOT_SCRATCH: usize =
        4096 + size_of::<SourceDirectory>() + 2 * size_of::<std::fs::Metadata>();
    budget.add(ROOT_SCRATCH)?;
    let root = {
        let directory = SourceDirectory::open(&inputs.package.root)
            .map_err(|error| vec![error_diagnostic(error.to_string())])?;
        let root_metadata = directory
            .metadata()
            .map_err(|error| vec![error_diagnostic(error.to_string())])?;
        let mut root_path = budget.vector(capture.root_path_bytes().len())?;
        root_path.extend_from_slice(capture.root_path_bytes());
        capsule::RootIdentity {
            path: root_path,
            device: root_metadata.dev(),
            inode: root_metadata.ino(),
        }
    };
    budget.release(ROOT_SCRATCH);
    // The encoder admits its capture/configuration itself. Other live recipe
    // owners and the later payload digest stay in its external baseline.
    budget.add(64)?;
    let configuration_bytes = configuration.metadata_bytes() + 2 * size_of::<usize>();
    let encoded = capture.encode_with_retained(
        configuration,
        budget.used - capture_bytes - configuration_bytes,
    )?;
    drop(capture);
    budget.release(capture_bytes);
    let compiler_text = String::from_utf8(encoded).map_err(|_| {
        vec![error_diagnostic(
            "The admitted compiler capture needs UTF-8 transport.",
        )]
    })?;
    if compiler_text.capacity() > capsule::MAX_CAPTURE2_BYTES {
        return Err(capsule_error(capsule::Error::Limit(
            "resolved compiler input",
        )));
    }
    let compiler_digest = metadata::digest(compiler_text.as_bytes());
    budget.add(compiler_digest.capacity().saturating_sub(64))?;
    let compiler_input = capsule::Payload {
        text: compiler_text,
        sha256: compiler_digest,
    };
    let graph = inputs.package.resolved_sources().ok_or_else(|| {
        vec![error_diagnostic(
            "A configured manifest test needs its complete physical source graph.",
        )]
    })?;
    let count = graph
        .discovery()
        .nodes()
        .iter()
        .map(|node| 1 + node.files().len())
        .sum::<usize>()
        + graph
            .sources()
            .iter()
            .filter(|row| row.role() == SourceRole::Standard)
            .count();
    let mut originals = budget.vector(count)?;
    for node in graph.discovery().nodes() {
        originals.push((capsule::SourceKind2::Manifest, node.manifest_source()));
        originals.extend(
            node.files()
                .iter()
                .map(|file| (capsule::SourceKind2::Module, file.source())),
        );
    }
    originals.extend(
        graph
            .sources()
            .iter()
            .filter(|row| row.role() == SourceRole::Standard)
            .map(|row| (capsule::SourceKind2::Module, row.snapshot().as_ref())),
    );
    let example = match selection {
        Selection::Example(index) => Some(&inputs.export.examples()[index]),
        Selection::Test(_) => None,
    };
    let mut sources = budget.vector(count + usize::from(example.is_some()))?;
    for (kind, source) in &originals {
        let (key, digest) = if *kind == capsule::SourceKind2::Manifest {
            let digest = budget.digest(source.text().as_bytes())?;
            budget.add(64)?;
            let key = capsule::resolved_manifest_key(&digest).map_err(capsule_error)?;
            budget.add(key.capacity().saturating_sub(64))?;
            (key, digest)
        } else {
            let checked = inputs
                .export
                .sources
                .physical_source((source.file(), source.revision()))
                .ok_or_else(|| {
                    vec![error_diagnostic(
                        "A captured module needs its exact admitted export original.",
                    )]
                })?;
            (budget.text(&checked.key)?, budget.text(&checked.digest)?)
        };
        sources.push(capsule::SourceInput2 {
            kind: *kind,
            key,
            digest,
            original: original(source),
            name: budget.text(source.name())?,
            text: budget.body(source.text(), *kind)?,
        });
    }
    let original_backing =
        originals.capacity() * size_of::<(capsule::SourceKind2, &SourceSnapshot)>();
    drop(originals);
    // Temporary source references are gone; source-row owners keep their own
    // exact capacities. Releasing only the borrowed inventory backing is safe.
    budget.release(original_backing);
    let (test, assertion, parameters, declaration_span, example_input) = match selection {
        Selection::Test(index) => {
            let selected = &inputs.export.tests()[index];
            let (assertion, parameters) = parameters(
                &selected.entry,
                configuration.catalog().record().core_catalog.as_str(),
                &mut budget,
            )?;
            (
                capsule::TestIdentity::Symbol(capsule::SymbolRef {
                    snapshot: budget.text(inputs.export.snapshot())?,
                    key: budget.key(&selected.key)?,
                }),
                assertion,
                parameters,
                selected.declaration,
                None,
            )
        }
        Selection::Example(index) => {
            let input = &inputs.export.examples()[index];
            let extra = budget.used - inputs.package.metadata_bytes();
            let prepared = inputs
                .package
                .prepare_example_with_retained(input.generated.clone(), extra)?;
            budget.add(prepared.metadata_bytes())?;
            let checked = prepared.check_with_retained(
                budget.used - inputs.package.metadata_bytes() - prepared.metadata_bytes(),
            )?;
            budget.add(checked.metadata_bytes())?;
            let (assertion, parameters) = parameters(
                checked
                    .test()
                    .as_ref()
                    .map_err(|error| vec![error.clone()])?,
                configuration.catalog().record().core_catalog.as_str(),
                &mut budget,
            )?;
            let checked_bytes = checked.metadata_bytes();
            drop(checked);
            budget.release(checked_bytes);
            let prepared_bytes = prepared.metadata_bytes();
            drop(prepared);
            budget.release(prepared_bytes);
            let key = capsule::resolved_example_key(
                inputs.export.snapshot(),
                &input.owner,
                &input.example.id,
            )
            .map_err(capsule_error)?;
            let key =
                budget.text(std::str::from_utf8(&key).expect("fixed ASCII example digest"))?;
            let digest = budget.digest(input.generated.text().as_bytes())?;
            sources.push(capsule::SourceInput2 {
                kind: capsule::SourceKind2::Example,
                key,
                digest: budget.text(&digest)?,
                original: original(&input.generated),
                name: budget.text(input.generated.name())?,
                text: budget.body(input.generated.text(), capsule::SourceKind2::Example)?,
            });
            let payload = capsule::Payload {
                text: budget.body(input.generated.text(), capsule::SourceKind2::Example)?,
                sha256: digest,
            };
            (
                capsule::TestIdentity::Example(capsule::ExampleRef {
                    owner: capsule::SymbolRef {
                        snapshot: budget.text(inputs.export.snapshot())?,
                        key: budget.key(&input.owner)?,
                    },
                    example: budget.text(&input.example.id)?,
                }),
                assertion,
                parameters,
                Some(input.example.origin),
                Some(payload),
            )
        }
    };
    sources.sort_unstable_by_key(|source| source.original);
    let declaration = declaration_span
        .map(|span| {
            let source = inputs
                .export
                .sources
                .physical_source((span.file(), span.revision()))
                .ok_or_else(|| {
                    vec![error_diagnostic(
                        "The selected test declaration needs its admitted physical original.",
                    )]
                })?;
            source
                .snapshot
                .slice(span)
                .map_err(|_| vec![error_diagnostic("The selected declaration range is stale.")])?;
            Ok::<_, Vec<Diagnostic>>(capsule::Declaration2 {
                source: budget.text(&source.key)?,
                digest: budget.text(&source.digest)?,
                original: original(&source.snapshot),
                start: span.range().start as u64,
                end: span.range().end as u64,
            })
        })
        .transpose()?;
    let mut mappings = budget.vector(inputs.options.grants.len())?;
    for grant in &inputs.options.grants {
        mappings.push(budget.text(grant)?);
    }
    let binding = capsule::Binding2 {
        identity_profile: budget.text("resolved-v2")?,
        test,
        assertion,
        export_digest: budget.text(inputs.export.digest())?,
        snapshot: budget.text(inputs.export.snapshot())?,
        toolchain: capsule::ToolchainIdentity {
            compiler_digest: budget.text(rava_stdlib::COMPILER_DIGEST)?,
            catalog_digest: budget.text(rava_stdlib::CORE_CATALOG_DIGEST)?,
            bundle_digest: budget.text(rava_stdlib::BUNDLE_DIGEST)?,
            bridge_digest: budget.text(rava_stdlib::BRIDGE_DIGEST)?,
        },
        engine: if inputs.options.reference {
            capsule::Engine::Reference
        } else {
            capsule::Engine::Native
        },
        target: budget.text(&configuration.record().target)?,
        configuration: capsule::Configuration2 {
            canonical: budget.text(
                std::str::from_utf8(configuration.canonical_bytes())
                    .expect("canonical configuration UTF-8"),
            )?,
            digest: budget.text(configuration.digest().as_str())?,
            catalog_digest: budget.text(configuration.catalog().digest().as_str())?,
        },
        compiler_input,
        example_input,
        root,
        root_manifest,
        mappings,
        parameters,
        declaration,
        sources: capsule::SourceInputs2::from_rows(sources),
    };
    binding.admit(retained).map_err(capsule_error)?;
    Ok(binding)
}

fn source_map(binding: &capsule::Binding2, retained: usize) -> Result<SourceMap, Vec<Diagnostic>> {
    SourceMap::from_resolved(
        &binding.snapshot,
        binding
            .sources
            .rows()
            .iter()
            .map(|row| ResolvedSourceInput {
                kind: match row.kind {
                    capsule::SourceKind2::Module => ResolvedSourceKind::Module,
                    capsule::SourceKind2::Manifest => ResolvedSourceKind::Manifest,
                    capsule::SourceKind2::Example => ResolvedSourceKind::Example,
                },
                key: &row.key,
                digest: &row.digest,
                original: (row.original.file, row.original.revision),
                name: &row.name,
                text: &row.text,
            }),
        retained,
    )
    .map_err(map_error)
}
fn provider<'a>(
    session: &'a HostSession,
) -> impl FnOnce(
    &capsule::Configuration2,
    usize,
) -> Result<Arc<rava_source::configuration::CheckedConfiguration>, Vec<Diagnostic>>
+ 'a {
    move |configuration, remaining| {
        session
            .restore_configuration(&configuration.digest, remaining)
            .map_err(|error| vec![error])
    }
}
fn parent_error(error: ParentError) -> Vec<Diagnostic> {
    match error {
        ParentError::Limit(limit) => vec![
            rava_runtime::RuntimeError::budget(
                limit.resource,
                limit.maximum as u64,
                Some(limit.observed as u64),
            )
            .diagnostic("E_LIMIT", "supervise configured test"),
        ],
        other => vec![error_diagnostic(format!(
            "The configured test could not be supervised: {other:?}."
        ))],
    }
}
struct OriginalMapping {
    checked: (u64, u64),
    original: capsule::OriginalSource2,
}

fn retained_original<'a>(
    inputs: &'a Inputs<'_>,
    id: capsule::OriginalSource2,
) -> Option<&'a SourceSnapshot> {
    let same = |source: &SourceSnapshot| original(source) == id;
    let graph = inputs.package.resolved_sources()?;
    for node in graph.discovery().nodes() {
        if same(node.manifest_source()) {
            return Some(node.manifest_source());
        }
        for file in node.files() {
            if same(file.source()) {
                return Some(file.source());
            }
        }
    }
    graph
        .sources()
        .iter()
        .map(|source| source.snapshot().as_ref())
        .chain(
            inputs
                .export
                .examples()
                .iter()
                .map(|input| input.generated.as_ref()),
        )
        .find(|source| same(source))
}

// Preparation reads fresh SourceMap snapshots. Public errors return to the
// caller's retained revisions, just as terminal receipt locations do below.
fn restore_preparation_spans<'a>(
    mut errors: Vec<Diagnostic>,
    originals: &[OriginalMapping],
    source: impl Fn(capsule::OriginalSource2) -> Option<&'a SourceSnapshot>,
    fallback: Span,
) -> Vec<Diagnostic> {
    let translate = |at: Span| {
        let checked = (at.file().number(), at.revision().number());
        let id = originals
            .binary_search_by_key(&checked, |row| row.checked)
            .ok()
            .map_or(
                capsule::OriginalSource2 {
                    file: checked.0,
                    revision: checked.1,
                },
                |index| originals[index].original,
            );
        source(id)?.span(at.range()).ok()
    };
    let translated = (|| -> Option<()> {
        for apply in [false, true] {
            let replace = |at: &mut Span| -> Option<()> {
                let mapped = translate(*at)?;
                if apply {
                    *at = mapped;
                }
                Some(())
            };
            for error in &mut errors {
                for label in &mut error.labels {
                    replace(&mut label.span)?;
                }
                if let Some(explanation) = &mut error.explanation {
                    for fact in &mut explanation.facts {
                        if let Some(at) = &mut fact.origin {
                            replace(at)?;
                        }
                    }
                    for proposal in &mut explanation.proposals {
                        for edit in &mut proposal.edits {
                            replace(&mut edit.span)?;
                        }
                    }
                    for at in &mut explanation.validation_sources {
                        replace(at)?;
                    }
                }
            }
        }
        Some(())
    })();
    if translated.is_some() {
        return errors;
    }
    let mut failure =
        error_diagnostic("A preparation diagnostic needs its retained original source revision.");
    failure.labels.push(rava_source::Label {
        span: fallback,
        message: String::new(),
        primary: true,
    });
    vec![failure]
}
fn original_mappings(
    rows: &[capsule::SourceInput2],
    sources: &SourceMap,
    retained: usize,
    binding_metadata: usize,
) -> Result<(Vec<OriginalMapping>, Budget), Vec<Diagnostic>> {
    let source_metadata = sources
        .resolved_metadata_bytes()
        .expect("admitted resolved originals");
    let mut budget = Budget::new(
        retained
            .saturating_add(binding_metadata)
            .saturating_add(source_metadata),
    )?;
    budget.add(size_of::<Vec<OriginalMapping>>())?;
    let mut originals = budget.vector(rows.len())?;
    for row in rows {
        let source = sources
            .resolved_original(row.original.file, row.original.revision)
            .expect("checked original inventory");
        originals.push(OriginalMapping {
            checked: (
                source.snapshot.file().number(),
                source.snapshot.revision().number(),
            ),
            original: row.original,
        });
    }
    originals.sort_unstable_by_key(|source| source.checked);
    Ok((originals, budget))
}
fn restore_original_ids(
    value: &mut Value,
    originals: &[OriginalMapping],
) -> Result<(), Vec<Diagnostic>> {
    let replace = |location: &mut Value| -> Result<(), Vec<Diagnostic>> {
        let current = (location["file_id"].as_u64(), location["revision"].as_u64());
        let (Some(file), Some(revision)) = current else {
            return Err(vec![error_diagnostic(
                "A retained test location needs its exact source revision.",
            )]);
        };
        let at = originals
            .binary_search_by_key(&(file, revision), |source| source.checked)
            .map_err(|_| {
                vec![error_diagnostic(
                    "A test diagnostic refers to an uncaptured original revision.",
                )]
            })?;
        location["file_id"] = originals[at].original.file.into();
        location["revision"] = originals[at].original.revision.into();
        Ok(())
    };
    for label in value["labels"]
        .as_array_mut()
        .expect("retained diagnostic labels")
    {
        replace(label)?;
    }
    if !value["explanation"].is_null() {
        for fact in value["explanation"]["facts"]
            .as_array_mut()
            .expect("retained diagnostic facts")
        {
            if !fact["origin"].is_null() {
                replace(&mut fact["origin"])?;
            }
        }
        for proposal in value["explanation"]["proposals"]
            .as_array_mut()
            .expect("retained diagnostic proposals")
        {
            for edit in proposal["edits"]
                .as_array_mut()
                .expect("retained diagnostic edits")
            {
                replace(&mut edit["location"])?;
            }
            if !proposal["validation"].is_null() {
                for revision in proposal["validation"]["source_revisions"]
                    .as_array_mut()
                    .expect("retained diagnostic revisions")
                {
                    replace(revision)?;
                }
            }
        }
    }
    Ok(())
}
fn render(
    report: &NativeReport<'_>,
    originals: &[OriginalMapping],
) -> Result<Value, Vec<Diagnostic>> {
    let capsule = report.capsule();
    let process = report.worker().process();
    let sources = report.sources().sources();
    let mut diagnostics = report
        .terminal()
        .into_iter()
        .flat_map(|terminal| terminal.diagnostics())
        .map(|diagnostic| rava_diagnostics::diagnostic_json(&sources, diagnostic.diagnostic()))
        .collect::<Vec<_>>();
    if let Some(limit) = report.metadata_limit() {
        diagnostics.push(rava_diagnostics::diagnostic_json(
            &sources,
            &rava_runtime::RuntimeError::budget(
                limit.resource,
                limit.maximum as u64,
                Some(limit.observed as u64),
            )
            .diagnostic("E_LIMIT", "retain configured test result"),
        ));
    } else if let Some(error) = report.terminal_failure() {
        diagnostics.push(rava_diagnostics::diagnostic_json(
            &sources,
            &error_diagnostic(format!(
                "The test terminal evidence could not be retained: {error:?}."
            )),
        ));
    }
    if let Some(fault) = &process.fault {
        let diagnostic = match fault {
            process::Fault::OutputLimit(stream) => rava_runtime::RuntimeError::budget(
                if *stream == process::Stream::Stdout {
                    "test stdout bytes"
                } else {
                    "test stderr bytes"
                },
                process::OUTPUT_LIMIT as u64,
                Some(if *stream == process::Stream::Stdout {
                    process.stdout.observed_bytes
                } else {
                    process.stderr.observed_bytes
                }),
            )
            .diagnostic("E_LIMIT", "test output"),
            process::Fault::Timeout | process::Fault::Cancelled => tooling::test_error(
                rava_source::diagnostic::Reason::TestInterrupted,
                "The test was interrupted before complete settlement.",
                None,
            ),
            other => error_diagnostic(format!("The isolated test did not complete: {other:?}.")),
        };
        diagnostics.push(rava_diagnostics::diagnostic_json(&sources, &diagnostic));
    }
    for diagnostic in &mut diagnostics {
        restore_original_ids(diagnostic, originals)?;
    }
    Ok(
        json!({"schema":"rava.tests","version":2,"identity_profile":"resolved-v2","export_digest":capsule.binding.export_digest,"snapshot":capsule.binding.snapshot,
        "configuration_digest":capsule.binding.configuration.digest,"test":capsule.binding.test,"engine":capsule.binding.engine,"target":capsule.binding.target,
        "status":match report.status() { ReceiptStatus::Passed=>"passed",ReceiptStatus::Failed=>"failed",ReceiptStatus::Faulted=>"faulted",ReceiptStatus::Interrupted=>"interrupted" },
        "assertion":match report.terminal().and_then(|terminal| terminal.assertion()) { Some(testing_worker::terminal::TerminalAssertion::Passed)=>"passed",Some(testing_worker::terminal::TerminalAssertion::Failed)=>"failed",_=>"not_observed" },
        "settlement":match report.settlement() { ReceiptSettlement::Completed=>"completed",ReceiptSettlement::Failed=>"failed",ReceiptSettlement::Unknown=>"unknown" },
        "diagnostics":diagnostics,"duration_ms":process.duration.map_or(0,|duration|duration.as_millis().min(u64::MAX as u128) as u64)}),
    )
}
pub(super) fn run(
    inputs: &Inputs<'_>,
    selection: Selection,
    ordinal: usize,
    temporary: &TemporaryDirectory,
    cancellation: &AtomicBool,
) -> Result<Value, Vec<Diagnostic>> {
    interrupted(cancellation)?;
    let retained = inputs
        .retained
        .saturating_add(size_of::<Inputs<'_>>() + size_of::<SourceMap>() + size_of::<[usize; 8]>());
    let binding = binding(inputs, selection, retained)?;
    let binding_metadata = binding
        .admit(retained)
        .map_err(capsule_error)?
        .metadata_bytes
        - retained;
    let mut sources = source_map(&binding, retained.saturating_add(binding_metadata))?;
    let original_map = sources
        .resolved_metadata_bytes()
        .expect("admitted resolved originals");
    let (originals, shared) =
        original_mappings(binding.sources.rows(), &sources, retained, binding_metadata)?;
    let caller = shared.used;
    let timeout = Duration::from_millis(inputs.options.timeout_ms);
    let result = (|| {
        if inputs.options.reference {
            const CONTROLS: usize = size_of::<File>()
                + size_of::<PathBuf>()
                + size_of::<Vec<OsString>>()
                + size_of::<[&std::ffi::OsStr; 3]>()
                + size_of::<[usize; 8]>();
            let mut budget = Budget::new(caller)?;
            budget.add(CONTROLS + 4096)?;
            let executable = std::env::current_exe()
                .map_err(|error| vec![error_diagnostic(error.to_string())])?;
            if executable.capacity() > 4096 {
                return Err(limit(executable.capacity()));
            }
            budget.release(4096 - executable.capacity());
            let mut arguments = budget.vector(3)?;
            for value in [
                std::ffi::OsStr::new("__rava_test_worker_v1"),
                std::ffi::OsStr::new("--toolchain"),
                inputs
                    .options
                    .toolchain
                    .as_ref()
                    .expect("explicit reference host selection")
                    .as_os_str(),
            ] {
                let mut bytes = budget.vector(value.as_bytes().len())?;
                bytes.extend_from_slice(value.as_bytes());
                arguments.push(OsString::from_vec(bytes));
            }
            let directory = File::open(temporary.path())
                .map_err(|error| vec![error_diagnostic(error.to_string())])?;
            let views = [
                arguments[0].as_os_str(),
                arguments[1].as_os_str(),
                arguments[2].as_os_str(),
            ];
            // Preparation takes ownership of the same binding and admits it beside
            // the complete caller; its current receipt transfers at this handoff.
            let caller = budget
                .used
                .checked_sub(binding_metadata)
                .expect("live binding receipt");
            let prepared = testing_worker::prepare_reference_with_configuration_provider(
                binding,
                &mut sources,
                caller,
                provider(inputs.session),
            )?;
            let complete = caller
                + sources
                    .resolved_metadata_bytes()
                    .expect("prepared resolved originals")
                - original_map
                + prepared.additional_metadata_bytes();
            let report = parent::run_reference(
                &prepared,
                &directory,
                &executable,
                &views,
                &sources,
                inputs.launch,
                complete,
                timeout,
                cancellation,
            )
            .map_err(parent_error)?;
            render(&report, &originals)
        } else {
            let mut budget = Budget::new(caller)?;
            budget.add(size_of::<PathBuf>() + size_of::<String>() + 64)?;
            let name = format!("test-{ordinal}");
            budget.add(name.capacity().saturating_sub(64))?;
            budget.release(64usize.saturating_sub(name.capacity()));
            let mut path =
                budget.vector(temporary.path().as_os_str().as_bytes().len() + 1 + name.len())?;
            path.extend_from_slice(temporary.path().as_os_str().as_bytes());
            path.push(b'/');
            path.extend_from_slice(name.as_bytes());
            let destination = PathBuf::from(OsString::from_vec(path));
            let name_bytes = name.capacity();
            drop(name);
            budget.release(size_of::<String>() + name_bytes);
            let caller = budget
                .used
                .checked_sub(binding_metadata)
                .expect("live binding receipt");
            let prepared = testing_worker::build_native_with_configuration_provider(
                binding,
                &mut sources,
                caller
                    .checked_sub(inputs.session.native_locations().metadata_bytes())
                    .expect("package baseline includes native locations"),
                inputs.session.native_locations(),
                &destination,
                cancellation,
                provider(inputs.session),
            )?;
            let complete = caller
                + sources
                    .resolved_metadata_bytes()
                    .expect("prepared resolved originals")
                - original_map
                + prepared.additional_metadata_bytes();
            let report = parent::run_native(
                &prepared,
                &sources,
                inputs.launch,
                &[],
                complete,
                timeout,
                cancellation,
            )
            .map_err(parent_error)?;
            render(&report, &originals)
        }
    })();
    result.map_err(|errors| {
        restore_preparation_spans(
            errors,
            &originals,
            |id| retained_original(inputs, id),
            inputs
                .package
                .manifest_source
                .span(0..0)
                .expect("original manifest start"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_errors_return_every_span_to_the_callers_original_revision() {
        use rava_source::{SourceLimit, SourceStore, diagnostic::*};
        let text = "# café 🌱\r\nreturn false\r\n";
        let mut store = SourceStore::default();
        let authored = store
            .add(
                "/original/app.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let authored = store
            .revise(authored.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        let checked = store
            .add(
                "/original/app.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let start = text.find("false").unwrap();
        let at = checked.span(start..start + 5).unwrap();
        let expected = authored.span(at.range()).unwrap();
        let mut error = error_diagnostic("The selected test could not be prepared.");
        error.labels.push(rava_source::Label {
            span: at,
            message: "test expression".into(),
            primary: true,
        });
        let explanation = error.explanation.as_mut().unwrap();
        explanation.fact(FactValue::Operation("prepare test".into()), Some(at));
        explanation.validation_sources.push(at);
        explanation.proposals.push(Proposal {
            kind: ProposalKind::Hint,
            preferred: false,
            needs_ownership_check: false,
            message: "Review this expression.".into(),
            preview: String::new(),
            preview_changes: vec![],
            assumption: None,
            edits: vec![SourceEdit {
                span: at,
                replacement: "true".into(),
            }],
            evidence: vec![],
            validation: None,
        });
        let mappings = [OriginalMapping {
            checked: (checked.file().number(), checked.revision().number()),
            original: original(&authored),
        }];
        let restored = restore_preparation_spans(
            vec![error],
            &mappings,
            |id| (id == original(&authored)).then_some(authored.as_ref()),
            authored.span(0..0).unwrap(),
        );
        assert_eq!(restored[0].labels[0].span, expected);
        let explanation = restored[0].explanation.as_ref().unwrap();
        assert_eq!(explanation.facts.last().unwrap().origin, Some(expected));
        assert_eq!(explanation.validation_sources, vec![expected]);
        assert_eq!(explanation.proposals[0].edits[0].span, expected);
        let rendered =
            rava_diagnostics::diagnostic_json(&Sources::new([authored.as_ref()]), &restored[0]);
        assert_eq!(rendered["labels"][0]["line"], 2);
        assert_eq!(rendered["labels"][0]["column"], 8);
    }

    #[test]
    fn preparation_errors_refuse_foreign_and_stale_revisions() {
        use rava_source::{SourceLimit, SourceStore};
        let mut store = SourceStore::default();
        let authored = store
            .add("/original/app.rava", b"return 42\n", SourceLimit::default())
            .unwrap();
        let stale = store
            .revise(authored.file(), b"return 41\n", SourceLimit::default())
            .unwrap();
        let foreign = store
            .add(
                "/foreign/app.rava",
                authored.text().as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        for snapshot in [stale, foreign] {
            let mut error = error_diagnostic("An unjoined source was retained.");
            error.labels.push(rava_source::Label {
                span: snapshot.span(7..9).unwrap(),
                message: String::new(),
                primary: true,
            });
            let fallback = authored.span(0..0).unwrap();
            let restored = restore_preparation_spans(
                vec![error],
                &[],
                |id| (id == original(&authored)).then_some(authored.as_ref()),
                fallback,
            );
            assert_eq!(restored[0].labels[0].span, fallback);
            let mut expected = error_diagnostic(
                "A preparation diagnostic needs its retained original source revision.",
            );
            expected.labels.push(rava_source::Label {
                span: fallback,
                message: String::new(),
                primary: true,
            });
            assert_eq!(restored, vec![expected]);
        }
    }

    #[test]
    fn mapping_allocation_keeps_live_source_binding_through_exact_and_short_baselines() {
        let text = "domain App\r\n# café 🌱\r\ndef main() ret Int =\r\n  return 42\r\n";
        let digest = metadata::digest(text.as_bytes());
        let inputs = capsule::SourceInputs2::from_rows(vec![capsule::SourceInput2 {
            kind: capsule::SourceKind2::Module,
            key: metadata::digest(b"configured-mapping-source"),
            digest: digest.clone(),
            original: capsule::OriginalSource2 {
                file: 909,
                revision: 7,
            },
            name: "/original/app.rava".into(),
            text: text.into(),
        }]);
        let binding_bytes = inputs.admit(0).unwrap().metadata_bytes;
        let row = &inputs.rows()[0];
        let sources = SourceMap::from_resolved(
            &digest,
            [ResolvedSourceInput {
                kind: ResolvedSourceKind::Module,
                key: &row.key,
                digest: &row.digest,
                original: (row.original.file, row.original.revision),
                name: &row.name,
                text: &row.text,
            }]
            .into_iter(),
            binding_bytes,
        )
        .unwrap();
        let snapshot = sources.resolved_original(909, 7).unwrap().snapshot.clone();
        let pointer = Arc::as_ptr(&snapshot);
        let (probe, measured) =
            original_mappings(inputs.rows(), &sources, 0, binding_bytes).unwrap();
        let own = binding_bytes
            + sources.resolved_metadata_bytes().unwrap()
            + size_of::<Vec<OriginalMapping>>()
            + probe.capacity() * size_of::<OriginalMapping>();
        assert_eq!(measured.used, own);
        drop(probe);
        let exact = capsule::MAX_RESOLVED_METADATA - own;
        let (mapping, budget) =
            original_mappings(inputs.rows(), &sources, exact, binding_bytes).unwrap();
        assert_eq!(budget.used, capsule::MAX_RESOLVED_METADATA);
        assert_eq!(mapping[0].original.file, 909);
        assert_eq!(mapping[0].checked.0, snapshot.file().number());
        let refusal = original_mappings(inputs.rows(), &sources, exact + 1, binding_bytes)
            .err()
            .unwrap();
        assert_eq!(refusal[0].code, "E_LIMIT");
        assert_eq!(
            Arc::as_ptr(&sources.resolved_original(909, 7).unwrap().snapshot),
            pointer
        );
        assert_eq!(snapshot.text(), text);
        assert_eq!(inputs.rows()[0].text, text);
    }
}
