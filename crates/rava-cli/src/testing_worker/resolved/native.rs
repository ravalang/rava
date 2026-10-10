//! Configured native tests share reference preparation and retain one artifact.
use super::*;
use rava_compiler::package::ConfiguredProgram;
use rava_host::{
    configuration_inputs::native_plan::NativeLocations,
    source_files::test_artifact::{self, Destination, StagedArtifact},
};
use std::{
    ffi::OsString,
    fs::File,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

// Capturing Destination reserves its full copy/hash scratch. These later native
// build temporaries have a separate fixed reservation beside that receipt.
const TEMPORARY: usize = 4096 + 64 + size_of::<PathBuf>() + size_of::<String>() + size_of::<File>();

pub(crate) struct NativePrepared {
    admitted: Admitted,
    context: Option<CheckedExampleEvidenceContext>,
    artifact: StagedArtifact,
    capsule: capsule::Capsule2,
    capsule_metadata: usize,
    additional_metadata: usize,
}
impl NativePrepared {
    pub(crate) fn capsule_directory(&self) -> &File {
        self.artifact.directory()
    }
    pub(crate) fn capsule(&self) -> &capsule::Capsule2 {
        &self.capsule
    }
    /// Exact capsule owner excluded when Capsule2 encoding admits it itself.
    pub(crate) fn capsule_metadata_bytes(&self) -> usize {
        self.capsule_metadata
    }
    #[cfg(test)]
    pub(crate) fn artifact_identity(&self) -> &capsule::ArtifactIdentity {
        self.artifact.identity()
    }
    pub(crate) fn path(&self) -> &Path {
        self.artifact.path()
    }
    #[cfg(test)]
    pub(crate) fn file(&self) -> &File {
        self.artifact.file()
    }
    /// Add to the current SourceMap, other caller owners and NativeLocations.
    pub(crate) fn additional_metadata_bytes(&self) -> usize {
        self.additional_metadata
    }
    #[cfg(test)]
    pub(crate) fn evidence(
        &self,
    ) -> Result<Option<evidence::ExampleEvidence<'_>>, Vec<Diagnostic>> {
        self.admitted.evidence(&self.context)
    }
    #[cfg(test)]
    pub(crate) fn revalidate(&self, cancellation: &AtomicBool) -> Result<(), Vec<Diagnostic>> {
        self.artifact
            .revalidate(cancellation)
            .map_err(artifact_failure)
    }
    pub(in crate::testing_worker) fn terminal_evidence(
        &self,
    ) -> Result<Option<evidence::ExampleEvidence<'_>>, rava_diagnostics::wire::WireError> {
        self.admitted.evidence_checked(&self.context)
    }
    pub(in crate::testing_worker) fn revalidate_for_launch(
        &self,
        cancellation: &AtomicBool,
    ) -> Result<(), test_artifact::Error> {
        self.artifact.revalidate(cancellation)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_native_with_configuration_provider(
    binding: capsule::Binding2,
    sources: &mut SourceMap,
    caller_metadata: usize,
    locations: &NativeLocations,
    destination: &Path,
    cancellation: &AtomicBool,
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<Arc<CheckedConfiguration>, Vec<Diagnostic>>,
) -> Result<NativePrepared, Vec<Diagnostic>> {
    build_with(
        binding,
        sources,
        caller_metadata,
        locations,
        destination,
        cancellation,
        provider,
        rava_codegen::build_configured_test_artifact,
    )
}

#[allow(clippy::too_many_arguments)]
pub(in crate::testing_worker) fn build_with(
    binding: capsule::Binding2,
    sources: &mut SourceMap,
    caller_metadata: usize,
    locations: &NativeLocations,
    destination: &Path,
    cancellation: &AtomicBool,
    provider: impl FnOnce(
        &capsule::Configuration2,
        usize,
    ) -> Result<Arc<CheckedConfiguration>, Vec<Diagnostic>>,
    build: impl FnOnce(
        &ConfiguredProgram<'_>,
        &NativeLocations,
        &Path,
        &str,
        &AtomicBool,
        usize,
    ) -> Result<File, rava_codegen::BuildError>,
) -> Result<NativePrepared, Vec<Diagnostic>> {
    let original_map = sources.resolved_metadata_bytes().ok_or_else(|| {
        vec![fault(
            "Native preparation needs its admitted original source map.",
        )]
    })?;
    if caller_metadata < original_map {
        return Err(vec![fault(
            "The native caller receipt must include its source map.",
        )]);
    }
    let result = (|| {
        active(cancellation)?;
        if binding.engine != capsule::Engine::Native {
            return Err(vec![fault(
                "Native preparation needs a native test binding.",
            )]);
        }
        let locations_bytes = locations.metadata_bytes();
        let header = size_of::<NativePrepared>()
            - size_of::<capsule::Capsule2>()
            - size_of::<StagedArtifact>();
        let external = total(&[caller_metadata, locations_bytes, header])?;
        let full = binding
            .admit(external)
            .map_err(capsule_failure)?
            .metadata_bytes;
        let binding_bytes = full - external;
        let admitted = admit(&binding, sources, full, 0, provider)?;
        let (program, context, shared_source) = compile(&admitted)?;
        let context_bytes = context
            .as_ref()
            .map_or(0, |c| c.additional_metadata_bytes());
        let retained = total(&[
            admitted
                .retained
                .checked_sub(shared_source)
                .ok_or_else(|| {
                    vec![fault(
                        "The generated-source transfer exceeds its export receipt.",
                    )]
                })?,
            program.additional_metadata_bytes(),
            context_bytes,
        ])?;
        resolved_join::descriptor(&binding, program.program(), retained)?;
        active(cancellation)?;

        // The returned guard's allowance stays valid while the fixed build
        // temporaries appear, because their complete peak is reserved first.
        let prepared_peak = total(&[retained, TEMPORARY])?;
        let destination =
            Destination::capture(destination, capsule::MAX_RESOLVED_METADATA - prepared_peak)
                .map_err(artifact_failure)?;
        let build_retained = total(&[prepared_peak, destination.metadata_bytes()])?;
        let output = compiled_path(destination.path())?;
        // digest() admits this exact binding itself; all other owners remain.
        let digest = binding
            .digest(build_retained - binding_bytes - 64)
            .map_err(capsule_failure)?;
        if digest.capacity() > 64 {
            return Err(limit(build_retained.saturating_add(digest.capacity() - 64)));
        }
        let file = build(
            &program,
            locations,
            &output,
            &digest,
            cancellation,
            build_retained - locations_bytes,
        )
        .map_err(|error| vec![error.diagnostic()])?;
        let artifact = destination
            .copy_from(&file, cancellation)
            .map_err(artifact_failure)?;
        total(&[prepared_peak, artifact.metadata_bytes()])?;
        drop(file);
        drop(output);
        drop(digest);
        drop(program);
        // The export again owns the shared generated snapshot after the wrapper
        // drops; context retains only its additional evidence table and header.
        let external = total(&[
            admitted.retained - binding_bytes,
            context_bytes,
            artifact.metadata_bytes(),
        ])?;
        let capsule = finish_capsule(binding, artifact.identity(), external)?;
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
                    "The native test receipt exceeds its source-map allowance.",
                )
            })?;
        let additional_metadata =
            complete - caller_metadata - locations_bytes - admitted.alias_growth;
        Ok(NativePrepared {
            admitted,
            context,
            artifact,
            capsule,
            capsule_metadata,
            additional_metadata,
        })
    })();
    if result.is_err() {
        // Aliases belong to SourceMap. All failed preparation owners have dropped.
        let _ = sources.set_resolved_retained_metadata(caller_metadata - original_map);
    }
    result
}

pub(super) fn compile(
    admitted: &Admitted,
) -> Result<
    (
        ConfiguredProgram<'_>,
        Option<CheckedExampleEvidenceContext>,
        usize,
    ),
    Vec<Diagnostic>,
> {
    let package = admitted.restored.package();
    let extra = admitted.extra;
    if let Selection::Test(index) = admitted.selection {
        return package
            .compile_configured_entry_with_retained(
                &admitted.export.export().tests()[index].key,
                extra,
            )
            .map(|program| (program, None, 0));
    }
    let input = &admitted.export.export().examples()[admitted.example().expect("selected example")];
    let prepared = package.prepare_example_with_retained(input.generated.clone(), extra)?;
    let analysis = package
        .checked_analysis_binding_with_retained(3, total(&[extra, prepared.metadata_bytes()])?)?;
    let checked = prepared.check_with_retained(total(&[extra, analysis.metadata_bytes()])?)?;
    let context = prepared
        .evidence_context_with_retained(&analysis, &checked, extra)
        .map_err(|error| vec![error])?;
    let program = prepared.compile_configured_with_evidence_retained(
        &analysis,
        &checked,
        total(&[extra, context.additional_metadata_bytes()])?,
    )?;
    let shared = program
        .shared_generated_source_metadata_bytes(&input.generated)
        .ok_or_else(|| {
            vec![fault(
                "The compiled example must retain its admitted generated source.",
            )]
        })?;
    if shared > admitted.export.metadata_bytes() {
        return Err(vec![fault(
            "The generated-source receipt must belong to its live export.",
        )]);
    }
    drop(checked);
    drop(analysis);
    drop(prepared);
    Ok((program, Some(context), shared))
}

fn compiled_path(destination: &Path) -> Result<PathBuf, Vec<Diagnostic>> {
    let bytes = destination.as_os_str().as_bytes();
    let length = bytes.len().saturating_add(".compiled".len());
    if length > 4096 {
        return Err(vec![fault(
            "The native test output path exceeds 4096 bytes.",
        )]);
    }
    let mut output = OsString::new();
    output
        .try_reserve_exact(length)
        .map_err(|_| limit(capsule::MAX_RESOLVED_METADATA + 1))?;
    if output.capacity() > 4096 {
        return Err(limit(
            capsule::MAX_RESOLVED_METADATA.saturating_add(output.capacity() - 4096),
        ));
    }
    output.push(destination.as_os_str());
    output.push(".compiled");
    Ok(output.into())
}

pub(in crate::testing_worker) fn finish_capsule(
    binding: capsule::Binding2,
    identity: &capsule::ArtifactIdentity,
    external: usize,
) -> Result<capsule::Capsule2, Vec<Diagnostic>> {
    let binding_bytes = binding
        .admit(external)
        .map_err(capsule_failure)?
        .metadata_bytes;
    total(&[
        binding_bytes,
        size_of::<capsule::Capsule2>() - size_of::<capsule::Binding2>(),
        identity.sha256.len(),
    ])?;
    let mut digest = String::new();
    digest
        .try_reserve_exact(identity.sha256.len())
        .map_err(|_| limit(capsule::MAX_RESOLVED_METADATA + 1))?;
    total(&[
        binding_bytes,
        size_of::<capsule::Capsule2>() - size_of::<capsule::Binding2>(),
        digest.capacity(),
    ])?;
    digest.push_str(&identity.sha256);
    capsule::Capsule2::new(
        binding,
        Some(capsule::ArtifactIdentity {
            sha256: digest,
            byte_length: identity.byte_length,
        }),
        external,
    )
    .map_err(capsule_failure)
}
fn active(cancellation: &AtomicBool) -> Result<(), Vec<Diagnostic>> {
    if cancellation.load(Ordering::Acquire) {
        Err(vec![fault("Native test preparation was cancelled.")])
    } else {
        Ok(())
    }
}
fn artifact_failure(error: test_artifact::Error) -> Vec<Diagnostic> {
    let mut errors = match error.failure {
        test_artifact::Failure::Limit { maximum, observed } => vec![
            rava_runtime::RuntimeError::budget(
                "native test artifact metadata bytes",
                maximum as u64,
                Some(observed as u64),
            )
            .diagnostic("E_LIMIT", error.stage),
        ],
        test_artifact::Failure::Allocation => limit(capsule::MAX_RESOLVED_METADATA + 1),
        test_artifact::Failure::Io(error) => vec![
            rava_host::HostError::io("stage native test artifact", None, &error).diagnostic("E_IO"),
        ],
        test_artifact::Failure::Invalid(detail) => vec![fault(detail)],
        test_artifact::Failure::Changed => vec![fault(
            "The native test artifact or its directory changed during preparation.",
        )],
        test_artifact::Failure::Cancelled => vec![fault("Native test preparation was cancelled.")],
    };
    if let Some(explanation) = &mut errors[0].explanation {
        explanation.fact(
            rava_source::diagnostic::FactValue::Name {
                spelling: error.stage.into(),
                namespace: "native preparation stage".into(),
            },
            None,
        );
    }
    if error.partial_retained {
        errors[0]
            .notes
            .push("The changed partial artifact remains in the private test directory.".into());
    }
    errors
}

#[cfg(test)]
#[path = "native/unit_tests.rs"]
mod unit_tests;
