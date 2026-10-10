//! Source-free reference preparation under one retained metadata allowance.
use super::*;
use rava_compiler::package::{
    CheckedExampleEvidenceContext,
    captured::{Capture2, RestoredCapture},
};
use rava_diagnostics::test_sources::SourceMap;
use rava_source::configuration::CheckedConfiguration;
use std::{mem::size_of, sync::Arc};
pub(super) mod native;

fn capsule_failure(error: capsule::Error) -> Vec<Diagnostic> {
    match error {
        capsule::Error::Limit(_) | capsule::Error::Allocation => {
            limit(capsule::MAX_RESOLVED_METADATA + 1)
        }
        capsule::Error::Io(error) => {
            vec![rava_host::HostError::io("prepare test capsule", None, &error).diagnostic("E_IO")]
        }
        capsule::Error::Invalid(detail) => vec![fault(detail)],
    }
}

#[derive(Clone, Copy)]
enum Selection {
    Test(usize),
    Example(usize),
}
struct Admitted {
    _capture: Capture2,
    restored: RestoredCapture,
    export: export::AdmittedExport,
    selection: Selection,
    alias_growth: usize,
    retained: usize,
    extra: usize,
}
impl Admitted {
    fn example(&self) -> Option<usize> {
        match self.selection {
            Selection::Test(_) => None,
            Selection::Example(index) => Some(index),
        }
    }
    fn evidence<'a>(
        &'a self,
        context: &'a Option<CheckedExampleEvidenceContext>,
    ) -> Result<Option<evidence::ExampleEvidence<'a>>, Vec<Diagnostic>> {
        context
            .as_ref()
            .zip(self.example())
            .map(|(context, index)| {
                evidence::ExampleEvidence::new(
                    context,
                    self.export.export(),
                    &self.export.export().examples()[index],
                )
            })
            .transpose()
    }
    fn evidence_checked<'a>(
        &'a self,
        context: &'a Option<CheckedExampleEvidenceContext>,
    ) -> Result<Option<evidence::ExampleEvidence<'a>>, rava_diagnostics::wire::WireError> {
        match (self.selection, context) {
            (Selection::Test(_), None) => Ok(None),
            (Selection::Example(index), Some(context)) => evidence::ExampleEvidence::new_checked(
                context,
                self.export.export(),
                &self.export.export().examples()[index],
            )
            .map(Some),
            _ => Err(rava_diagnostics::wire::WireError::Invalid(
                "The selected test needs its matching checked example evidence.",
            )),
        }
    }
}
pub(super) struct Prepared {
    // These owners keep the receipt's inputs live until result projection ends.
    admitted: Admitted,
    pub(super) program: rava_core::VerifiedProgram,
    context: Option<CheckedExampleEvidenceContext>,
    pub(super) additional_metadata: usize,
}
impl Prepared {
    pub(super) fn evidence(
        &self,
    ) -> Result<Option<evidence::ExampleEvidence<'_>>, Vec<Diagnostic>> {
        self.admitted.evidence(&self.context)
    }
}
pub(crate) struct ReferencePrepared {
    admitted: Admitted,
    context: Option<CheckedExampleEvidenceContext>,
    capsule: capsule::Capsule2,
    capsule_metadata: usize,
    additional_metadata: usize,
}
impl ReferencePrepared {
    pub(crate) fn capsule(&self) -> &capsule::Capsule2 {
        &self.capsule
    }
    pub(crate) fn capsule_metadata_bytes(&self) -> usize {
        self.capsule_metadata
    }
    pub(crate) fn additional_metadata_bytes(&self) -> usize {
        self.additional_metadata
    }
    pub(in crate::testing_worker) fn terminal_evidence(
        &self,
    ) -> Result<Option<evidence::ExampleEvidence<'_>>, rava_diagnostics::wire::WireError> {
        self.admitted.evidence_checked(&self.context)
    }
}
pub(crate) fn prepare_reference_with_configuration_provider(
    binding: capsule::Binding2,
    sources: &mut SourceMap,
    caller: usize,
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<Arc<CheckedConfiguration>, Vec<Diagnostic>>,
) -> Result<ReferencePrepared, Vec<Diagnostic>> {
    if binding.engine != capsule::Engine::Reference {
        return Err(vec![fault(
            "Reference preparation needs a reference test binding.",
        )]);
    }
    let original_map = sources.resolved_metadata_bytes().ok_or_else(|| {
        vec![fault(
            "Reference preparation needs its admitted original source map.",
        )]
    })?;
    if caller < original_map {
        return Err(vec![fault(
            "The reference caller receipt must include its source map.",
        )]);
    }
    let result = (|| {
        let external = total(&[
            caller,
            size_of::<ReferencePrepared>() - size_of::<capsule::Capsule2>(),
        ])?;
        let full = binding
            .admit(external)
            .map_err(capsule_failure)?
            .metadata_bytes;
        let binding_bytes = full - external;
        let admitted = admit(&binding, sources, full, 0, provider)?;
        let (program, context, shared) = native::compile(&admitted)?;
        let context_bytes = context
            .as_ref()
            .map_or(0, |value| value.additional_metadata_bytes());
        resolved_join::descriptor(
            &binding,
            program.program(),
            total(&[
                admitted.retained.checked_sub(shared).ok_or_else(|| {
                    vec![fault(
                        "The generated-source transfer exceeds its retained export receipt.",
                    )]
                })?,
                program.additional_metadata_bytes(),
                context_bytes,
            ])?,
        )?;
        drop(program);
        let external = total(&[admitted.retained - binding_bytes, context_bytes])?;
        let capsule = capsule::Capsule2::new(binding, None, external).map_err(capsule_failure)?;
        let complete = capsule
            .validate(external)
            .map_err(capsule_failure)?
            .metadata_bytes;
        let capsule_metadata = complete - external;
        let current_map = sources
            .resolved_metadata_bytes()
            .expect("admitted source map");
        sources
            .set_resolved_retained_metadata(complete - current_map)
            .map_err(|error| {
                source_failure(
                    error,
                    "The reference receipt exceeds its source-map allowance.",
                )
            })?;
        let additional_metadata = complete - caller - admitted.alias_growth;
        Ok(ReferencePrepared {
            admitted,
            context,
            capsule,
            capsule_metadata,
            additional_metadata,
        })
    })();
    if result.is_err() {
        // Private failed preparation owners have dropped; aliases retain only
        // checked identities and belong to the still-live source map.
        let _ = sources.set_resolved_retained_metadata(caller - original_map);
    }
    result
}
pub(super) fn limit(observed: usize) -> Vec<Diagnostic> {
    vec![
        rava_runtime::RuntimeError::budget(
            "test preparation metadata bytes",
            capsule::MAX_RESOLVED_METADATA as u64,
            Some(observed.min(u64::MAX as usize) as u64),
        )
        .diagnostic("E_LIMIT", "prepare isolated test"),
    ]
}
fn source_failure(error: rava_diagnostics::wire::WireError, detail: &str) -> Vec<Diagnostic> {
    match error {
        rava_diagnostics::wire::WireError::Limit => limit(capsule::MAX_RESOLVED_METADATA + 1),
        _ => vec![fault(detail)],
    }
}
fn total(parts: &[usize]) -> Result<usize, Vec<Diagnostic>> {
    parts.iter().try_fold(0usize, |sum, value| {
        sum.checked_add(*value)
            .filter(|sum| *sum <= capsule::MAX_RESOLVED_METADATA)
            .ok_or_else(|| limit(sum.saturating_add(*value)))
    })
}
/// Keep failures attached to the captured originals before export aliases exist.
pub(super) fn remap_errors(
    mut errors: Vec<Diagnostic>,
    restored: &RestoredCapture,
    sources: &SourceMap,
) -> Vec<Diagnostic> {
    let translate = |span: rava_source::Span| {
        let source = restored.sources().iter().find(|source| {
            source.snapshot().file() == span.file()
                && source.snapshot().revision() == span.revision()
        })?;
        source.snapshot().slice(span).ok()?;
        let original = source.original();
        sources
            .resolved_original(original.0, original.1)?
            .snapshot
            .span(span.range())
            .ok()
    };
    let mapped = (|| -> Option<()> {
        for apply in [false, true] {
            let replace = |span: &mut rava_source::Span| -> Option<()> {
                let mapped = translate(*span)?;
                if apply {
                    *span = mapped;
                }
                Some(())
            };
            for error in &mut errors {
                for label in &mut error.labels {
                    replace(&mut label.span)?;
                }
                if let Some(explanation) = &mut error.explanation {
                    for fact in &mut explanation.facts {
                        if let Some(span) = &mut fact.origin {
                            replace(span)?;
                        }
                    }
                    for proposal in &mut explanation.proposals {
                        for edit in &mut proposal.edits {
                            replace(&mut edit.span)?;
                        }
                    }
                    for span in &mut explanation.validation_sources {
                        replace(span)?;
                    }
                }
            }
        }
        Some(())
    })();
    if mapped.is_some() {
        errors
    } else {
        let mut error = fault("A preparation diagnostic refers to an uncaptured source revision.");
        if let Some(span) = restored.sources().first().and_then(|source| {
            let original = source.original();
            sources
                .resolved_original(original.0, original.1)?
                .snapshot
                .span(0..0)
                .ok()
        }) {
            error.labels.push(rava_source::Label {
                span,
                message: String::new(),
                primary: true,
            });
        }
        vec![error]
    }
}
fn program_metadata(program: &rava_core::VerifiedProgram) -> usize {
    program.concepts().map_or(0, |concepts| {
        concepts.ownership().metadata_bytes() + 2 * size_of::<usize>()
    }) + program
        .example_evidence()
        .map_or(0, |evidence| evidence.metadata_bytes())
}

fn admit(
    binding: &capsule::Binding2,
    sources: &mut SourceMap,
    worker_metadata: usize,
    result_header: usize,
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<Arc<CheckedConfiguration>, Vec<Diagnostic>>,
) -> Result<Admitted, Vec<Diagnostic>> {
    let original_map = sources.resolved_metadata_bytes().ok_or_else(|| {
        vec![fault(
            "Resolved preparation needs its admitted original source map.",
        )]
    })?;
    let base = total(&[worker_metadata, result_header])?;
    let selected = provider(
        &binding.configuration,
        capsule::MAX_RESOLVED_METADATA - base,
    )?;
    let capture = Capture2::decode(binding.compiler_input.text.as_bytes(), &selected, base)?;
    resolved_join::capture(binding, &capture, &selected)?;
    let restored = capture.restore_with_retained(selected, base)?;
    resolved_join::originals(binding, &restored)?;
    let package = restored.package();
    let checked = metadata::checked_package_with_retained(package, View::Local, 0)
        .map_err(|errors| remap_errors(errors, &restored, sources))?;
    let retained = total(&[restored.metadata_bytes(), checked.metadata_bytes()])?;
    let export = export::assemble_with_retained(checked.checked(), View::Local, retained)
        .map_err(|errors| remap_errors(errors, &restored, sources))?;
    // The export owns its records and source references. Release the producer
    // before example analysis creates its own checked metadata.
    drop(checked);
    let retained = total(&[restored.metadata_bytes(), export.metadata_bytes()])?;
    resolved_join::sources(binding, &restored, export.export())?;
    let invalid = |detail| vec![fault(detail)];
    let selection = match &binding.test {
        TestIdentity::Symbol(symbol) => {
            let index = export
                .export()
                .tests()
                .iter()
                .position(|test| test.key == symbol.key)
                .ok_or_else(|| invalid("The selected function is not an annotated test."))?;
            let selected = &export.export().tests()[index];
            resolved_join::declaration(binding, &restored, export.export(), selected.declaration)?;
            Selection::Test(index)
        }
        TestIdentity::Example(example) => {
            let index = export
                .export()
                .examples()
                .iter()
                .position(|input| {
                    input.selected
                        && input.owner == example.owner.key
                        && input.example.id == example.example
                        && input.example.mode == rava_tooling::metadata::parser::ExampleMode::Test
                })
                .ok_or_else(|| invalid("The selected documentation example is not runnable."))?;
            let input = &export.export().examples()[index];
            resolved_join::declaration(
                binding,
                &restored,
                export.export(),
                Some(input.example.origin),
            )?;
            // The caller's selected identity is already bounded by the export.
            // This preflight covers its temporary JSON projection and encoding.
            let owner = metadata::projected_json_storage(
                &input.owner,
                capsule::MAX_RESOLVED_METADATA - retained,
            )
            .map_err(|observed| limit(retained.saturating_add(observed)))?;
            total(&[retained, owner.saturating_mul(5), 4096])?;
            let key = example_key(export.export(), input);
            resolved_join::example(binding, input, &key)?;
            Selection::Example(index)
        }
    };
    // Identity joins precede aliases; their transaction admits its copy peak
    // alongside the complete restored and exported metadata.
    sources
        .set_resolved_retained_metadata(retained - original_map)
        .map_err(|_| limit(retained.saturating_add(1)))?;
    sources
        .bind_resolved_originals(
            restored
                .sources()
                .iter()
                .map(|source| (source.original(), source.snapshot().as_ref())),
        )
        .map_err(|error| {
            source_failure(
                error,
                "A restored original cannot be joined to its captured source map.",
            )
        })?;
    if let Selection::Example(index) = selection {
        let input = &export.export().examples()[index];
        let row = binding
            .sources
            .rows()
            .iter()
            .find(|row| row.kind == capsule::SourceKind2::Example)
            .expect("joined generated original");
        sources
            .bind_resolved_originals(std::iter::once((
                (row.original.file, row.original.revision),
                input.generated.as_ref(),
            )))
            .map_err(|error| {
                source_failure(
                    error,
                    "The generated example cannot be joined to its captured original.",
                )
            })?;
    }
    let alias_growth = sources
        .resolved_metadata_bytes()
        .unwrap()
        .saturating_sub(original_map);
    let extra = total(&[export.metadata_bytes(), alias_growth])?;
    Ok(Admitted {
        _capture: capture,
        restored,
        export,
        selection,
        alias_growth,
        retained: total(&[retained, alias_growth])?,
        extra,
    })
}

pub(super) fn prepare(
    binding: &capsule::Binding2,
    sources: &mut SourceMap,
    worker_metadata: usize,
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<Arc<CheckedConfiguration>, Vec<Diagnostic>>,
) -> Result<Prepared, Vec<Diagnostic>> {
    let admitted = admit(
        binding,
        sources,
        worker_metadata,
        size_of::<Prepared>(),
        provider,
    )?;
    let package = admitted.restored.package();
    let export = &admitted.export;
    let extra = admitted.extra;
    let (program, context) = if let Selection::Test(index) = admitted.selection {
        let entry = &export.export().tests()[index].key;
        (package.compile_entry_with_retained(entry, extra)?, None)
    } else {
        let input = &export.export().examples()[admitted.example().expect("selected example")];
        let prepared = package.prepare_example_with_retained(input.generated.clone(), extra)?;
        let analysis = package.checked_analysis_binding_with_retained(
            3,
            total(&[extra, prepared.metadata_bytes()])?,
        )?;
        let checked_example =
            prepared.check_with_retained(total(&[extra, analysis.metadata_bytes()])?)?;
        let program =
            prepared.compile_with_evidence_retained(&analysis, &checked_example, extra)?;
        let context = prepared
            .evidence_context_with_retained(
                &analysis,
                &checked_example,
                total(&[extra, program_metadata(&program)])?,
            )
            .map_err(|error| vec![error])?;
        evidence::ExampleEvidence::new(&context, export.export(), input)?;
        (program, Some(context))
    };
    let retained = total(&[
        admitted.retained,
        program_metadata(&program),
        context
            .as_ref()
            .map_or(0, |context| context.additional_metadata_bytes()),
    ])?;
    resolved_join::descriptor(binding, &program, retained)?;
    let additional_metadata = retained - worker_metadata - admitted.alias_growth;
    Ok(Prepared {
        admitted,
        program,
        context,
        additional_metadata,
    })
}
