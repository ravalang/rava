//! Suite preparation, owned workers and parent-certified test receipts.
use super::*;
use rava_compiler::{
    metadata::{self, CheckedMetadata, View},
    package::Package,
};
use rava_host::{test_capsule as capsule, test_process as process};
use rava_tooling::metadata::{
    export::{self, Export},
    parser::ExampleMode,
};
use serde_json::Value;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tooling_command::Options;
mod configured;

const REPORT_LIMIT: usize = 256 * process::STATE_LIMIT + metadata::MAX_EXPORT_BYTES;

fn truncation() -> Value {
    use rava_source::{diagnostic::FactValue, evidence::OmissionCause};
    let mut diagnostic =
        rava_runtime::RuntimeError::budget("test report bytes", REPORT_LIMIT as u64, None)
            .diagnostic("E_LIMIT", "retain test report");
    diagnostic
        .explanation
        .as_mut()
        .expect("budget evidence")
        .fact(
            FactValue::EvidenceOmitted {
                cause: OmissionCause::Limit,
                amount: None,
            },
            None,
        );
    rava_diagnostics::diagnostic_json(&Sources::default(), &diagnostic)
}

struct ReportBudget {
    used: usize,
    limit: usize,
    reserve: usize,
}
impl ReportBudget {
    fn remaining(&self, report: &Value, field: &str) -> Result<usize, ()> {
        let comma = usize::from(!report[field].as_array().ok_or(())?.is_empty());
        Ok(self
            .limit
            .saturating_sub(self.reserve)
            .saturating_sub(self.used)
            .saturating_sub(comma))
    }
    fn new(report: &Value, limit: usize) -> Result<Self, ()> {
        let used = rava_source::canonical::encoded_len(report, limit).map_err(|_| ())?;
        // Retain one complete truncation diagnostic and the longest final status.
        let reserve =
            rava_source::canonical::encoded_len(&truncation(), limit).map_err(|_| ())? + 16;
        if used.checked_add(reserve).is_none_or(|n| n > limit) {
            return Err(());
        }
        Ok(Self {
            used,
            limit,
            reserve,
        })
    }
    fn admit(&mut self, report: &Value, field: &str, value: &Value) -> Result<(), ()> {
        let comma = usize::from(!report[field].as_array().ok_or(())?.is_empty());
        let remaining = self.remaining(report, field)?;
        let size = rava_source::canonical::encoded_len(value, remaining.saturating_add(1))
            .map_err(|_| ())?
            - 1;
        self.used += size + comma;
        Ok(())
    }
    fn push(&mut self, report: &mut Value, field: &str, value: Value) -> Result<(), ()> {
        self.admit(report, field, &value)?;
        report[field].as_array_mut().ok_or(())?.push(value);
        Ok(())
    }
}
fn mark_truncated(report: &mut Value) {
    report["status"] = if report["receipts"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
    {
        "failed"
    } else {
        "invalid"
    }
    .into();
    report["diagnostics"]
        .as_array_mut()
        .expect("report diagnostics")
        .push(truncation());
}
// Selection failures have no export or receipts, but share the suite's output
// budget. Convert and admit each diagnostic before retaining the next one.
fn failure_report(
    options: &Options,
    sources: &[Arc<SourceSnapshot>],
    errors: &[Diagnostic],
) -> Value {
    let mode = if options.list {
        "list"
    } else if options.doc_tests {
        "documentation"
    } else {
        "functions"
    };
    let mut report = json!({"schema":"rava.test-report","version":1,"export_digest":null,
        "mode":mode,"status":"invalid","discovered":[],"examples":[],"receipts":[],"diagnostics":[]});
    let Ok(mut budget) = ReportBudget::new(&report, REPORT_LIMIT) else {
        mark_truncated(&mut report);
        return report;
    };
    let sources = Sources::new(sources.iter().map(Arc::as_ref));
    for diagnostic in errors {
        let value = rava_diagnostics::diagnostic_json(&sources, diagnostic);
        if budget.push(&mut report, "diagnostics", value).is_err() {
            mark_truncated(&mut report);
            break;
        }
    }
    report
}

pub(super) fn failed_json(
    options: &Options,
    sources: &[Arc<SourceSnapshot>],
    errors: &[Diagnostic],
) -> u8 {
    let report = failure_report(options, sources, errors);
    finish_json(&report, 1, &mut io::stdout().lock())
}

fn interrupted(cancellation: &AtomicBool) -> Result<(), Vec<Diagnostic>> {
    if cancellation.load(Ordering::Acquire) {
        Err(vec![tooling::test_error(
            rava_source::diagnostic::Reason::TestInterrupted,
            "Test preparation was interrupted before application execution.",
            None,
        )])
    } else {
        Ok(())
    }
}

struct Prepared {
    capsule: PathBuf,
    executable: Option<PathBuf>,
    identity: process::ControlIdentity,
    test: Value,
    example: Option<usize>,
    blocked: Vec<Diagnostic>,
}
fn error(message: impl Into<String>) -> Diagnostic {
    rava_runtime::test_worker::fault(message)
}
fn source_map(
    export: &Export,
    manifest: &Arc<SourceSnapshot>,
) -> Result<rava_diagnostics::test_sources::SourceMap, Diagnostic> {
    let mut sources = rava_diagnostics::test_sources::SourceMap::new(export.snapshot().into())
        .map_err(|e| error(format!("{e:?}")))?;
    for source in export.sources.sources() {
        sources
            .insert(
                source.key.clone(),
                source.digest.clone(),
                source.snapshot.clone(),
            )
            .map_err(|e| error(format!("{e:?}")))?;
    }
    for original in export.sources.physical_sources() {
        let representative = export
            .sources
            .source(&original.key, &original.digest)
            .ok_or_else(|| error("An exported original has no logical source."))?;
        if representative.file() != original.snapshot.file()
            || representative.revision() != original.snapshot.revision()
        {
            sources
                .bind_equivalent(&original.key, original.snapshot.clone())
                .map_err(|e| error(format!("{e:?}")))?;
        }
    }
    let digest = metadata::digest(manifest.text().as_bytes());
    if !export
        .sources
        .sources()
        .any(|s| s.snapshot.name() == manifest.name() && s.digest == digest)
    {
        sources
            .insert(
                metadata::digest(b"rava.test.manifest"),
                digest,
                manifest.clone(),
            )
            .map_err(|e| error(format!("{e:?}")))?;
    }
    Ok(sources)
}
fn declaration(value: Option<Value>) -> Option<capsule::Declaration> {
    value.map(|value| capsule::Declaration {
        source: value["source"].as_str().unwrap().into(),
        digest: value["digest"].as_str().unwrap().into(),
        start: value["start"].as_u64().unwrap(),
        end: value["end"].as_u64().unwrap(),
    })
}
fn symbol(export: &Export, key: &rava_source::identity::SymbolKey) -> capsule::SymbolRef {
    capsule::SymbolRef {
        snapshot: export.snapshot().into(),
        key: key.clone(),
    }
}
fn source_input(key: String, snapshot: &SourceSnapshot) -> capsule::SourceInput {
    capsule::SourceInput {
        key,
        digest: metadata::digest(snapshot.text().as_bytes()),
        name: snapshot.name().into(),
        text: snapshot.text().into(),
    }
}
fn prepare(
    options: &Options,
    package: &Package,
    export: &Export,
    temporary: &TemporaryDirectory,
    selected: &[usize],
    examples: &[usize],
    cancellation: &AtomicBool,
) -> Result<Vec<Prepared>, Vec<Diagnostic>> {
    interrupted(cancellation)?;
    let root =
        capsule::RootIdentity::capture(&package.root).map_err(|e| vec![error(e.to_string())])?;
    let mut captured = package.capture();
    // Canonicalize the authority directory once in the parent. Retain source
    // names/bytes unchanged; workers never reopen a source path to resolve it.
    captured.root = root.path.clone();
    let compiler_input = capsule::Payload::new(
        serde_json::to_string(&captured).map_err(|e| vec![error(e.to_string())])?,
    );
    let mut base_sources = export
        .sources
        .sources()
        .map(|s| source_input(s.key.clone(), &s.snapshot))
        .collect::<Vec<_>>();
    if !base_sources.iter().any(|s| {
        s.name == package.manifest_source.name()
            && s.digest == metadata::digest(package.manifest_source.text().as_bytes())
    }) {
        base_sources.push(source_input(
            metadata::digest(b"rava.test.manifest"),
            &package.manifest_source,
        ));
    }
    let engine = if options.reference {
        capsule::Engine::Reference
    } else {
        capsule::Engine::Native
    };
    let toolchain = if options.reference {
        None
    } else {
        Some(Toolchain::discover().map_err(|e| vec![e.diagnostic()])?)
    };
    let mut result = Vec::new();
    for (ordinal, selection) in selected
        .iter()
        .map(|i| (false, *i))
        .chain(examples.iter().map(|i| (true, *i)))
        .enumerate()
    {
        interrupted(cancellation)?;
        let (is_example, index) = selection;
        let mut sources = base_sources.clone();
        let (program, test, declaration, example_input) = if is_example {
            let input = &export.examples()[index];
            let graph = package.with_example(input.generated.clone())?;
            let entry = testing_worker::example_entry(&graph, &input.generated)?;
            sources.push(source_input(
                testing_worker::example_key(export, input),
                &input.generated,
            ));
            (
                graph.compile_entry(&entry)?,
                capsule::TestIdentity::Example(capsule::ExampleRef {
                    owner: symbol(export, &input.owner),
                    example: input.example.id.clone(),
                }),
                declaration(export.sources.span(input.example.origin)),
                Some(capsule::Payload::new(input.generated.text().into())),
            )
        } else {
            let selected = &export.tests()[index];
            (
                package.compile_entry(&selected.key)?,
                capsule::TestIdentity::Symbol(symbol(export, &selected.key)),
                declaration(selected.declaration.and_then(|s| export.sources.span(s))),
                None,
            )
        };
        let descriptor = program.selected_test_entry().map_err(|e| vec![e])?;
        let parameters = descriptor
            .entry
            .parameters
            .iter()
            .map(|p| match &p.source {
                rava_core::entry::Input::Grant(kind) => Ok(capsule::Parameter {
                    label: p.label.clone(),
                    kind: kind.clone(),
                }),
                _ => Err(vec![error(
                    "A test entry cannot receive application arguments.",
                )]),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let grant_parameters = descriptor
            .entry
            .parameters
            .iter()
            .filter_map(|p| match &p.source {
                rava_core::entry::Input::Grant(kind) => Some((p.label.clone(), kind.clone())),
                _ => None,
            })
            .collect::<Vec<_>>();
        let blocked = if grant_parameters.is_empty() && options.grants.is_empty() {
            Vec::new()
        } else {
            rava_host::selections(
                package.manifest_source.text(),
                &package.root,
                &options.grants,
                &grant_parameters,
            )
            .err()
            .map(|e| vec![e.diagnostic("E_GRANT")])
            .unwrap_or_default()
        };
        let assertion = match descriptor.assertion {
            rava_core::entry::Assertion::Bool => capsule::Assertion::Bool,
            rava_core::entry::Assertion::Rule => capsule::Assertion::Rule,
            rava_core::entry::Assertion::Assessment => capsule::Assertion::Assessment,
        };
        let binding = capsule::Binding {
            test,
            assertion,
            export_digest: export.digest().into(),
            snapshot: export.snapshot().into(),
            toolchain: rava_runtime::test_worker::toolchain_identity(),
            engine,
            target: rava_stdlib::TARGET.into(),
            compiler_input: compiler_input.clone(),
            example_input,
            root: root.clone(),
            manifest: capsule::Payload::new(package.manifest_source.text().into()),
            mappings: options.grants.clone(),
            parameters,
            declaration,
            sources,
        };
        let digest = binding.digest().map_err(|e| vec![error(e.to_string())])?;
        let executable = toolchain
            .as_ref()
            .map(|_| temporary.path().join(format!("test-{ordinal}")));
        let artifact = if let (Some(toolchain), Some(path)) = (&toolchain, &executable) {
            rava_codegen::build_test(&program, path, toolchain, &digest, cancellation)
                .map_err(|e| vec![e.diagnostic()])?;
            Some(
                capsule::hash_file(&File::open(path).map_err(|e| vec![error(e.to_string())])?)
                    .map_err(|e| vec![error(e.to_string())])?,
            )
        } else {
            None
        };
        let capsule =
            capsule::Capsule::new(binding, artifact).map_err(|e| vec![error(e.to_string())])?;
        let path = temporary.path().join(format!("input-{ordinal}.json"));
        let bytes = capsule.encode().map_err(|e| vec![error(e.to_string())])?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| vec![error(e.to_string())])?;
        file.write_all(&bytes)
            .map_err(|e| vec![error(e.to_string())])?;
        drop(file);
        result.push(Prepared {
            capsule: path,
            executable,
            identity: process::ControlIdentity {
                prepared_digest: capsule.prepared_digest,
                export_digest: export.digest().into(),
            },
            test: serde_json::to_value(&capsule.binding.test).expect("test identity"),
            example: is_example.then_some(index),
            blocked,
        });
        interrupted(cancellation)?;
    }
    Ok(result)
}

pub(super) fn execute(
    options: Options,
    package: &Package,
    checked: &CheckedMetadata,
    session: Option<&rava_compiler::package::HostSession>,
    launch: Option<&process::launch::LaunchContext>,
    checked_metadata: usize,
) -> u8 {
    let admitted = if session.is_some() {
        match export::assemble_with_retained(
            checked,
            View::Local,
            package.metadata_bytes() + checked_metadata,
        ) {
            Ok(export) => Some(export),
            Err(errors) => return tooling::failed(&options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let ordinary = if admitted.is_none() {
        match export::assemble(checked, View::Local) {
            Ok(export) => Some(export),
            Err(errors) => return tooling::failed(&options, &package.sources(), &errors),
        }
    } else {
        None
    };
    let export = admitted
        .as_ref()
        .map(|value| value.export())
        .or(ordinary.as_ref())
        .expect("one export owner");
    let mode = if options.list {
        "list"
    } else if options.doc_tests {
        "documentation"
    } else {
        "functions"
    };
    let mut report = json!({"schema":"rava.test-report","version":1,"export_digest":export.digest(),
        "mode":mode,"status":"invalid","discovered":[],"examples":[],"receipts":[],"diagnostics":[]});
    if let Some(configuration) = package.configuration() {
        report["version"] = 2.into();
        report["identity_profile"] = "resolved-v2".into();
        report["snapshot"] = export.snapshot().into();
        report["configuration_digest"] = configuration.digest().as_str().into();
        report["configuration"] = json!(configuration.record().root_configuration);
        report["target"] = configuration.record().target.clone().into();
    }
    let mut budget = ReportBudget::new(&report, REPORT_LIMIT).expect("bounded report envelope");
    let (mut retained, retained_metadata) = if let Some(admitted) = &admitted {
        match configured::diagnostic_sources(
            package,
            export,
            package.metadata_bytes()
                + checked_metadata
                + admitted.metadata_bytes()
                + std::mem::size_of::<ReportBudget>(),
        ) {
            Ok(sources) => sources,
            Err(errors) => return tooling::failed(&options, &package.sources(), &errors),
        }
    } else {
        let mut retained = export
            .sources
            .physical_sources()
            .map(|source| source.snapshot.clone())
            .collect::<Vec<_>>();
        retained.push(package.manifest_source.clone());
        (retained, 0)
    };
    let mut selected = if options.doc_tests {
        vec![]
    } else {
        (0..export.tests().len()).collect::<Vec<_>>()
    };
    if let Some(entry) = &options.entry {
        selected.retain(|i| testing_worker::selected_name(&export.tests()[*i].key) == *entry);
        if selected.len() != 1 {
            return invalid(
                &options,
                &mut report,
                &retained,
                &[tooling::test_error(
                    rava_source::diagnostic::Reason::TestEntry,
                    "Select one exact annotated test function.",
                    None,
                )],
            );
        }
    }
    for index in &selected {
        let row = &export.document()["tests"][*index];
        if budget.admit(&report, "discovered", row).is_err() {
            mark_truncated(&mut report);
            return finish(&options, &report, &retained, 1);
        }
        report["discovered"]
            .as_array_mut()
            .unwrap()
            .push(row.clone());
    }
    let mut examples = Vec::new();
    if options.doc_tests {
        let checks = if let Some(admitted) = &admitted {
            export.check_examples(&mut tooling::ConfiguredExamples {
                package,
                extra: checked_metadata + admitted.metadata_bytes(),
            })
        } else {
            export.check_examples(&mut rava_tooling::metadata::examples::PackageExamples::new(
                package,
            ))
        };
        for c in &checks {
            let mut row = json!({"owner":symbol(export,&c.owner),"id":c.id,
            "status":match c.status {export::ExampleStatus::Checked=>"checked",export::ExampleStatus::Failed=>"failed",export::ExampleStatus::Illustrative=>"illustrative"},
            "diagnostics":[]});
            let remaining = budget.remaining(&report, "examples").unwrap();
            let admitted = (|| {
                let used =
                    rava_source::canonical::encoded_len(&row, remaining + 1).map_err(|_| ())?;
                let mut row_budget = ReportBudget {
                    used,
                    limit: remaining + 1,
                    reserve: 0,
                };
                for diagnostic in &c.diagnostics {
                    let value = rava_diagnostics::diagnostic_json(
                        &Sources::new(retained.iter().map(Arc::as_ref)),
                        diagnostic,
                    );
                    row_budget.push(&mut row, "diagnostics", value)?;
                }
                Ok::<_, ()>(())
            })();
            if admitted.is_err() {
                mark_truncated(&mut report);
                return finish(&options, &report, &retained, 1);
            }
            if budget.push(&mut report, "examples", row).is_err() {
                mark_truncated(&mut report);
                return finish(&options, &report, &retained, 1);
            }
        }
        if checks
            .iter()
            .any(|c| c.status == export::ExampleStatus::Failed)
        {
            return finish(&options, &report, &retained, 1);
        }
        examples = export
            .examples()
            .iter()
            .enumerate()
            .filter(|(_, e)| e.selected && e.example.mode == ExampleMode::Test)
            .map(|(i, _)| i)
            .collect();
    }
    if selected.is_empty() && examples.is_empty() {
        report["status"] = "no_tests".into();
        report["diagnostics"] = vec![rava_diagnostics::diagnostic_json(
            &Sources::default(),
            &tooling::test_error(
                rava_source::diagnostic::Reason::TestNoTests,
                "This selection contains no runnable tests.",
                None,
            ),
        )]
        .into();
        return finish(&options, &report, &retained, 1);
    }
    if options.list {
        report["status"] = "listed".into();
        return finish(&options, &report, &retained, 0);
    }
    let signals = match process::SignalCancellation::install() {
        Ok(signals) => signals,
        Err(e) => return invalid(&options, &mut report, &retained, &[error(e.to_string())]),
    };
    let temporary = match TemporaryDirectory::create(&std::env::temp_dir()) {
        Ok(dir) => dir,
        Err(e) => return invalid(&options, &mut report, &retained, &[e.diagnostic()]),
    };
    let cancellation = signals.cancellation();
    if let Some(session) = session {
        let launch = launch.expect("configured launch context checked before project loading");
        // Published report JSON keeps the existing ReportBudget output arena.
        // Its control and these live execution owners share the metadata cursor.
        let fixed = std::mem::size_of::<ReportBudget>()
            + std::mem::size_of::<process::SignalCancellation>()
            + 2 * std::mem::size_of::<Vec<usize>>()
            + selected.capacity() * std::mem::size_of::<usize>()
            + examples.capacity() * std::mem::size_of::<usize>()
            + retained_metadata
            + temporary.metadata_bytes();
        let caller = package
            .metadata_bytes()
            .saturating_add(checked_metadata)
            .saturating_add(
                admitted
                    .as_ref()
                    .expect("configured export receipt")
                    .metadata_bytes(),
            )
            .saturating_add(fixed);
        let inputs = configured::Inputs {
            options: &options,
            package,
            export,
            session,
            launch,
            retained: caller,
        };
        let mut success = true;
        for (ordinal, selection) in selected
            .iter()
            .map(|index| configured::Selection::Test(*index))
            .chain(
                examples
                    .iter()
                    .map(|index| configured::Selection::Example(*index)),
            )
            .enumerate()
        {
            let receipt =
                match configured::run(&inputs, selection, ordinal, &temporary, cancellation) {
                    Ok(receipt) => receipt,
                    Err(errors) => return invalid(&options, &mut report, &retained, &errors),
                };
            success &= receipt["status"] == "passed";
            if budget.push(&mut report, "receipts", receipt).is_err() {
                mark_truncated(&mut report);
                return finish(&options, &report, &retained, 1);
            }
        }
        report["status"] = if success { "passed" } else { "failed" }.into();
        return finish(&options, &report, &retained, u8::from(!success));
    }
    let prepared = match prepare(
        &options,
        package,
        export,
        &temporary,
        &selected,
        &examples,
        cancellation,
    ) {
        Ok(prepared) => prepared,
        Err(errors) => return invalid(&options, &mut report, &retained, &errors),
    };
    for &index in &examples {
        retained.push(export.examples()[index].generated.clone());
    }
    let mut success = true;
    for prepared in prepared {
        let receipt = run(
            &options,
            export,
            &prepared,
            cancellation,
            &retained,
            &package.manifest_source,
        );
        success &= receipt["status"] == "passed";
        if budget.push(&mut report, "receipts", receipt).is_err() {
            mark_truncated(&mut report);
            return finish(&options, &report, &retained, 1);
        }
    }
    report["status"] = if success { "passed" } else { "failed" }.into();
    finish(&options, &report, &retained, u8::from(!success))
}

fn invalid(
    options: &Options,
    report: &mut Value,
    sources: &[Arc<SourceSnapshot>],
    errors: &[Diagnostic],
) -> u8 {
    report["status"] = "invalid".into();
    if let Ok(mut budget) = ReportBudget::new(report, REPORT_LIMIT) {
        for diagnostic in errors {
            let value = rava_diagnostics::diagnostic_json(
                &Sources::new(sources.iter().map(Arc::as_ref)),
                diagnostic,
            );
            if budget.push(report, "diagnostics", value).is_err() {
                mark_truncated(report);
                break;
            }
        }
    } else {
        mark_truncated(report);
    }
    finish(options, report, sources, 1)
}
/// Join a worker frame to the exact retained export before reading diagnostics.
pub(super) fn frame_identity(
    export: &Export,
    test: &Value,
    kind: process::FrameKind,
    value: &Value,
) -> Result<(), &'static str> {
    let resolved = export.document()["inputs"]["identity_profile"] == "resolved-v2";
    if value["version"].as_u64() != Some(if resolved { 2 } else { 1 })
        || value["export_digest"].as_str() != Some(export.digest())
        || (resolved
            && (value["identity_profile"] != "resolved-v2"
                || value["snapshot"].as_str() != Some(export.snapshot())))
        || (!resolved
            && (value.get("identity_profile").is_some() || value.get("snapshot").is_some()))
    {
        return Err("worker frame differs from the selected export profile or snapshot");
    }
    if kind == process::FrameKind::Result && &value["test"] != test {
        return Err("wrong selected test");
    }
    Ok(())
}
fn run(
    options: &Options,
    export: &Export,
    prepared: &Prepared,
    cancellation: &AtomicBool,
    retained: &[Arc<SourceSnapshot>],
    manifest: &Arc<SourceSnapshot>,
) -> Value {
    let mut receipt = json!({"schema":"rava.tests","version":1,"export_digest":export.digest(),
        "test":prepared.test,"engine":if options.reference {"reference"} else {"native"},"target":rava_stdlib::TARGET,
        "status":"faulted","assertion":"not_observed","settlement":"unknown","diagnostics":[],"duration_ms":0});
    let local = Sources::new(retained.iter().map(Arc::as_ref));
    if !prepared.blocked.is_empty() {
        receipt["status"] = "blocked".into();
        receipt["settlement"] = "completed".into();
        receipt["diagnostics"] = prepared
            .blocked
            .iter()
            .map(|d| rava_diagnostics::diagnostic_json(&local, d))
            .collect::<Vec<_>>()
            .into();
        return receipt;
    }
    let mut sources = match source_map(export, manifest) {
        Ok(s) => s,
        Err(e) => {
            receipt["diagnostics"] = vec![rava_diagnostics::diagnostic_json(&local, &e)].into();
            return receipt;
        }
    };
    if let Some(index) = prepared.example {
        let input = &export.examples()[index];
        if let Err(e) = sources.insert(
            testing_worker::example_key(export, input),
            metadata::digest(input.generated.text().as_bytes()),
            input.generated.clone(),
        ) {
            receipt["diagnostics"] = vec![rava_diagnostics::diagnostic_json(
                &local,
                &error(format!("{e:?}")),
            )]
            .into();
            return receipt;
        }
    }
    let execution = || -> Result<process::ProcessReport, String> {
        let command = if let Some(executable) = &prepared.executable {
            Process::new(executable)
        } else {
            let mut command = Process::new(std::env::current_exe().map_err(|e| e.to_string())?);
            command.arg("__rava_test_worker_v1");
            command
        };
        let input = File::open(&prepared.capsule).map_err(|e| e.to_string())?;
        process::run(
            command,
            &input,
            &prepared.identity,
            Duration::from_millis(options.timeout_ms),
            cancellation,
            |kind, bytes| {
                let mut value = rava_diagnostics::wire::decode_value(bytes, process::STATE_LIMIT)
                    .map_err(|_| "invalid test JSON")?;
                frame_identity(export, &prepared.test, kind, &value)?;
                for diagnostic in value["diagnostics"]
                    .as_array_mut()
                    .ok_or("missing diagnostic array")?
                {
                    sources
                        .into_local(diagnostic)
                        .map_err(|_| "unmapped test diagnostic")?;
                    let bytes = rava_source::canonical::encode(diagnostic, process::STATE_LIMIT)
                        .map_err(|_| "diagnostic encoding")?;
                    rava_diagnostics::wire::decode_diagnostic(&bytes)
                        .map_err(|_| "invalid schema-4 diagnostic")?;
                    testing_render::restore_local(diagnostic, &local)
                        .map_err(|_| "invalid local diagnostic identity")?;
                }
                Ok(())
            },
        )
        .map_err(|e| e.to_string())
    };
    let outcome = match execution() {
        Ok(outcome) => outcome,
        Err(e) => {
            receipt["diagnostics"] =
                vec![rava_diagnostics::diagnostic_json(&local, &error(e))].into();
            return receipt;
        }
    };
    receipt["duration_ms"] = outcome
        .duration
        .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64)
        .into();
    let mut diagnostics = Vec::new();
    if let Some(bytes) = outcome
        .result
        .as_ref()
        .or(outcome.preparation_failure.as_ref())
        && let Ok(mut value) = rava_diagnostics::wire::decode_value(bytes, process::STATE_LIMIT)
    {
        if value["schema"] == "rava.test-result" {
            receipt["assertion"] = value["assertion"].clone();
        }
        for diagnostic in value["diagnostics"].as_array_mut().into_iter().flatten() {
            if sources.into_local(diagnostic).is_ok() {
                diagnostics.push(diagnostic.clone());
            }
        }
    }
    let settled = outcome.settlement.leader_reaped && outcome.settlement.group_absent;
    receipt["settlement"] = settlement(&outcome.settlement).into();
    if let Some(fault) = &outcome.fault {
        let d = match fault {
            process::Fault::OutputLimit(stream) => rava_runtime::RuntimeError::budget(
                if *stream == process::Stream::Stdout {
                    "test stdout bytes"
                } else {
                    "test stderr bytes"
                },
                process::OUTPUT_LIMIT as u64,
                Some(if *stream == process::Stream::Stdout {
                    outcome.stdout.observed_bytes
                } else {
                    outcome.stderr.observed_bytes
                }),
            )
            .diagnostic("E_LIMIT", "test output"),
            process::Fault::Timeout | process::Fault::Cancelled => tooling::test_error(
                rava_source::diagnostic::Reason::TestInterrupted,
                "The test was interrupted before complete settlement.",
                None,
            ),
            other => error(format!("The isolated test did not complete: {other:?}.")),
        };
        diagnostics.push(rava_diagnostics::diagnostic_json(&local, &d));
        if matches!(fault, process::Fault::Timeout | process::Fault::Cancelled) {
            receipt["status"] = "interrupted".into();
        }
    } else if outcome.preparation_failure.is_none() && settled {
        let assertion_only = diagnostics.iter().all(|d| {
            matches!(
                d["explanation"]["reason"].as_str(),
                Some("test.assertion_false" | "test.rule_violation" | "test.concerns")
            )
        });
        receipt["status"] = if receipt["assertion"] == "passed" && diagnostics.is_empty() {
            "passed"
        } else if receipt["assertion"] == "failed" && assertion_only {
            "failed"
        } else {
            "faulted"
        }
        .into();
        if receipt["status"] == "faulted" {
            receipt["settlement"] = "failed".into();
        }
    }
    // Generated-example spans are restored before this exact source segment map.
    if let Some(index) = prepared.example {
        for value in &mut diagnostics {
            match testing_render::restore_local(value, &local) {
                Ok(d) => {
                    let mapped = export.map_example_diagnostic(&export.examples()[index], d);
                    *value = rava_diagnostics::diagnostic_json(&local, &mapped);
                }
                Err(_) => {
                    receipt["status"] = "faulted".into();
                    *value = rava_diagnostics::diagnostic_json(
                        &local,
                        &error("The example diagnostic could not be restored to its source."),
                    );
                }
            }
        }
    }
    receipt["diagnostics"] = diagnostics.into();
    receipt
}
fn finish_json(report: &Value, status: u8, output: &mut dyn Write) -> u8 {
    // Prepare the small failure envelope before allocating the full output.
    let fallback = rava_source::canonical::encode(&truncated_fallback(report), 4096)
        .expect("bounded truncation report");
    let (bytes, status) = match rava_source::canonical::encode(report, REPORT_LIMIT) {
        Ok(bytes) => (bytes, status),
        Err(_) => (fallback, 1),
    };
    if output.write_all(&bytes).is_err() {
        74
    } else {
        status
    }
}
fn finish(options: &Options, report: &Value, sources: &[Arc<SourceSnapshot>], status: u8) -> u8 {
    if options.json {
        finish_json(report, status, &mut io::stdout().lock())
    } else if testing_render::human(report, sources, REPORT_COLOR.get()).is_err() {
        74
    } else {
        status
    }
}

fn settlement(value: &process::Settlement) -> &'static str {
    if value.kill_requested || !value.leader_reaped || !value.group_absent {
        "unknown"
    } else if value.term_requested {
        "failed"
    } else {
        "completed"
    }
}
fn truncated_fallback(report: &Value) -> Value {
    json!({"schema":"rava.test-report","version":1,"export_digest":report["export_digest"],
        "mode":report["mode"],"status":if report["receipts"].as_array().is_some_and(|rows| !rows.is_empty()) {"failed"} else {"invalid"},
        "discovered":[],"examples":[],"receipts":[],"diagnostics":[truncation()]})
}

#[cfg(test)]
#[path = "testing_report_tests.rs"]
mod report_tests;
