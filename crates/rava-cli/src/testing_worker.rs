//! Reference worker entry: reconstruct the captured graph before READY.
use super::*;
use rava_compiler::{
    metadata::{self, View},
    package::captured::Capture,
};
use rava_host::test_capsule::{self as capsule, TestIdentity};
use rava_runtime::test_worker::{Worker, fault};
use rava_tooling::metadata::export::{self, Export};
mod evidence;
pub(crate) mod parent;
mod resolved;
mod resolved_join;
pub(crate) mod terminal;
pub(crate) use resolved::native::{NativePrepared, build_native_with_configuration_provider};
pub(crate) use resolved::{ReferencePrepared, prepare_reference_with_configuration_provider};

pub(super) fn selected_name(key: &rava_source::identity::SymbolKey) -> String {
    use rava_source::identity::ModuleIdentity;
    let name = key.name.join(" ");
    match &key.module {
        ModuleIdentity::Project { domain }
        | ModuleIdentity::Local { domain, .. }
        | ModuleIdentity::Published { domain, .. }
        | ModuleIdentity::Standard { domain, .. }
        | ModuleIdentity::Standalone {
            domain: Some(domain),
        } => format!("{domain}.{name}"),
        ModuleIdentity::Standalone { domain: None } => name,
        ModuleIdentity::Core { .. } => name,
    }
}
pub(super) fn example_entry(
    package: &rava_compiler::package::Package,
    source: &SourceSnapshot,
) -> Result<rava_source::identity::SymbolKey, Vec<Diagnostic>> {
    use rava_source::identity::{SymbolKey, SymbolKind};
    let unit = package
        .modules
        .values()
        .find(|unit| {
            unit.source.file() == source.file() && unit.source.revision() == source.revision()
        })
        .ok_or_else(|| {
            vec![fault(
                "The example module was not admitted in this source revision.",
            )]
        })?;
    Ok(SymbolKey {
        module: unit.owner().clone(),
        kind: SymbolKind::Function,
        name: vec!["main".into()],
    })
}
fn assertion(assertion: rava_core::entry::Assertion) -> capsule::Assertion {
    match assertion {
        rava_core::entry::Assertion::Bool => capsule::Assertion::Bool,
        rava_core::entry::Assertion::Rule => capsule::Assertion::Rule,
        rava_core::entry::Assertion::Assessment => capsule::Assertion::Assessment,
    }
}
fn prepare(worker: &mut Worker) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
    let invalid = |detail: &str| vec![fault(detail)];
    let binding = worker.capsule.binding();
    if worker.capsule.version() != 1 {
        return Err(invalid(
            "Resolved test inputs require the selected host Configuration before restore.",
        ));
    }
    let captured: Capture = serde_json::from_str(&binding.compiler_input.text)
        .map_err(|_| invalid("The captured compiler input has an invalid schema."))?;
    if captured.root != binding.root.path
        || captured.manifest.text != binding.manifest.unwrap_or("")
    {
        return Err(invalid("The captured authority root or manifest differs."));
    }
    let package = captured.restore()?;
    for source in package.sources() {
        worker
            .sources
            .bind_source(&source)
            .map_err(|_| invalid("An input source is absent from the capsule map."))?;
    }
    let checked = metadata::checked_package(&package, View::Local)?;
    let export = export::assemble(&checked, View::Local)?;
    if export.digest() != binding.export_digest || export.snapshot() != binding.snapshot {
        return Err(invalid(
            "The worker's checked export differs from its prepared identity.",
        ));
    }
    let (program, declaration) = match binding.test {
        TestIdentity::Symbol(symbol) => {
            let selected = export
                .tests()
                .iter()
                .find(|t| t.key == symbol.key)
                .ok_or_else(|| invalid("The selected function is not an annotated test."))?;
            (
                package.compile_entry(&selected.key)?,
                selected
                    .declaration
                    .and_then(|span| export.sources.span(span)),
            )
        }
        TestIdentity::Example(example) => {
            let input = export
                .examples()
                .iter()
                .find(|e| {
                    e.selected
                        && e.owner == example.owner.key
                        && e.example.id == example.example
                        && e.example.mode == rava_tooling::metadata::parser::ExampleMode::Test
                })
                .ok_or_else(|| invalid("The selected documentation example is not runnable."))?;
            if binding.example_input.map(|p| p.text.as_str()) != Some(input.generated.text()) {
                return Err(invalid(
                    "The captured example differs from its attached source.",
                ));
            }
            worker
                .sources
                .bind_source(&input.generated)
                .map_err(|_| invalid("The generated example has no source identity."))?;
            let graph = package.with_example(input.generated.clone())?;
            let entry = example_entry(&graph, &input.generated)?;
            (
                graph.compile_entry(&entry)?,
                export.sources.span(input.example.origin),
            )
        }
    };
    let expected = declaration.map(|d| capsule::Declaration {
        source: d["source"].as_str().unwrap().into(),
        digest: d["digest"].as_str().unwrap().into(),
        start: d["start"].as_u64().unwrap(),
        end: d["end"].as_u64().unwrap(),
    });
    let expected = expected
        .as_ref()
        .map(|d| (d.source.as_str(), d.digest.as_str(), d.start, d.end));
    let declared = binding
        .declaration
        .map(|d| (d.source, d.digest, d.start, d.end));
    if expected != declared {
        return Err(invalid(
            "The selected declaration anchor differs from the captured test.",
        ));
    }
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
            _ => Err(invalid(
                "A test entry cannot receive application arguments.",
            )),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if parameters != binding.parameters || assertion(descriptor.assertion) != binding.assertion {
        return Err(invalid(
            "The checked test descriptor differs from the prepared capsule.",
        ));
    }
    Ok(program)
}
pub(super) fn execute() -> u8 {
    let Ok(mut worker) = Worker::inherit(capsule::Engine::Reference, None) else {
        return 70;
    };
    let program = match prepare(&mut worker) {
        Ok(program) => program,
        Err(mut errors) => {
            return if worker.preparation_failure(&mut errors).is_ok() {
                0
            } else {
                70
            };
        }
    };
    execute_program(&mut worker, &program, None)
}

/// Configured command activation supplies its explicit host catalog provider.
pub(super) fn execute_with_configuration_provider(
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<
        std::sync::Arc<rava_source::configuration::CheckedConfiguration>,
        Vec<Diagnostic>,
    >,
) -> u8 {
    let Ok(mut worker) = Worker::inherit(capsule::Engine::Reference, None) else {
        return 70;
    };
    let retained = capsule::MAX_RESOLVED_METADATA - worker.remaining_metadata_bytes();
    let original_map = worker.sources.resolved_metadata_bytes().unwrap_or(0);
    let capsule::WorkerCapsule::Resolved(capsule) = &worker.capsule else {
        return preparation_failure(
            &mut worker,
            vec![fault(
                "Configured execution requires a resolved test capsule.",
            )],
        );
    };
    let prepared =
        match resolved::prepare(&capsule.binding, &mut worker.sources, retained, provider) {
            Ok(prepared) => prepared,
            Err(errors) => {
                let _ = worker
                    .sources
                    .set_resolved_retained_metadata(retained - original_map);
                return preparation_failure(&mut worker, errors);
            }
        };
    if worker
        .retain_example_metadata(prepared.additional_metadata)
        .is_err()
    {
        return preparation_failure(
            &mut worker,
            resolved::limit(capsule::MAX_RESOLVED_METADATA.saturating_add(1)),
        );
    }
    let evidence = match prepared.evidence() {
        Ok(evidence) => evidence,
        Err(errors) => return preparation_failure(&mut worker, errors),
    };
    execute_program(
        &mut worker,
        &prepared.program,
        evidence
            .as_ref()
            .map(|context| context as &dyn rava_diagnostics::test_sources::EvidenceIdentityContext),
    )
}
fn preparation_failure(worker: &mut Worker, mut errors: Vec<Diagnostic>) -> u8 {
    if worker.preparation_failure(&mut errors).is_ok() {
        0
    } else {
        70
    }
}
fn execute_program(
    worker: &mut Worker,
    program: &rava_core::VerifiedProgram,
    evidence: Option<&dyn rava_diagnostics::test_sources::EvidenceIdentityContext>,
) -> u8 {
    let config = match reference::config() {
        Ok(config) => config,
        Err(error) => {
            return if worker
                .preparation_failure(&mut [error.diagnostic("E_CONFIG")])
                .is_ok()
            {
                0
            } else {
                70
            };
        }
    };
    match worker.start() {
        Ok(true) => {}
        Ok(false) => return 1,
        Err(_) => return 70,
    }
    let selected = match worker.selections() {
        Ok(selected) => selected,
        Err(error) => {
            return if worker.result("not_observed", &mut [error]).is_ok() {
                0
            } else {
                70
            };
        }
    };
    let context = rava_runtime::evidence::ProjectionContext {
        snapshot: Some(program.example_evidence().map_or_else(
            || worker.base_snapshot(),
            |context| context.analysis_snapshot(),
        )),
        declaration: worker.declaration(),
        operation: None,
    };
    let result = rava_reference::test_execution::execute_test_with_selections(
        program,
        config,
        selected,
        &context,
        worker.cancellation.clone(),
    );
    let mut diagnostics = Vec::new();
    let assertion = match result.assertion {
        Some(rava_runtime::evidence::TestAssertion::Passed) => "passed",
        Some(rava_runtime::evidence::TestAssertion::Failed(error)) => {
            diagnostics.push(*error);
            "failed"
        }
        None => "not_observed",
    };
    if let Some(error) = result.failure {
        diagnostics.push(error.diagnostic(program));
    }
    let delivered = match evidence {
        Some(context) => worker.result_with_evidence(assertion, &mut diagnostics, context),
        None => worker.result(assertion, &mut diagnostics),
    };
    if delivered.is_ok() { 0 } else { 70 }
}

pub(super) fn example_key(export: &Export, input: &export::ExampleInput) -> String {
    metadata::digest(
        &rava_source::canonical::encode(
            &json!({"snapshot":export.snapshot(),
        "owner":input.owner,"example":input.example.id}),
            metadata::MAX_EXPORT_BYTES,
        )
        .expect("admitted example identity"),
    )
}
