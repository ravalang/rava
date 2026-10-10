//! Native delivery of a compiler-owned program and its selected Configuration.
use crate::{BuildError, Reporting, emit, emit_test};
use rava_compiler::package::ConfiguredProgram;
use rava_host::configuration_inputs::{
    composed_runtime::ComposedRuntime,
    native_files::ObservedNativeNamespaces,
    native_plan::{BoundNativePlan, NativeLocations},
    native_preparation::PreparedNative,
};
use rava_source::configuration::PathSlot;
use std::{
    fs::File,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

mod errors;
mod metadata;
mod staging;

/// Build the selected verified program with its admitted native toolchain.
/// `retained_metadata_bytes` includes every live caller-owned metadata receipt,
/// including the Package and ConfiguredProgram. NativeLocations is counted here.
pub fn build_configured(
    program: &ConfiguredProgram<'_>,
    locations: &NativeLocations,
    output: &Path,
    reporting: Reporting,
    cancellation: &AtomicBool,
    retained_metadata_bytes: usize,
) -> Result<(), BuildError> {
    build_configured_with_runtime(
        program,
        locations,
        output,
        reporting,
        cancellation,
        retained_metadata_bytes,
        None,
    )
}

/// Build a program with adapters: its composed runtime archive replaces the
/// catalog runtime in the link (Design 111). The archive must match its
/// BuildRecord identity before the link and be unchanged after it.
pub fn build_configured_with_runtime(
    program: &ConfiguredProgram<'_>,
    locations: &NativeLocations,
    output: &Path,
    reporting: Reporting,
    cancellation: &AtomicBool,
    retained_metadata_bytes: usize,
    runtime: Option<&ComposedRuntime>,
) -> Result<(), BuildError> {
    build(
        program,
        locations,
        output,
        reporting,
        None,
        cancellation,
        retained_metadata_bytes,
        runtime,
    )
    .map(drop)
}

/// Build the paired native test artifact from the same admitted program.
pub fn build_configured_test(
    program: &ConfiguredProgram<'_>,
    locations: &NativeLocations,
    output: &Path,
    binding_digest: &str,
    cancellation: &AtomicBool,
    retained_metadata_bytes: usize,
) -> Result<(), BuildError> {
    build_configured_test_artifact(
        program,
        locations,
        output,
        binding_digest,
        cancellation,
        retained_metadata_bytes,
    )
    .map(drop)
}

/// Build a configured test and retain its exact opened published executable.
/// The caller adds `size_of::<File>()` to its retained metadata after return.
pub fn build_configured_test_artifact(
    program: &ConfiguredProgram<'_>,
    locations: &NativeLocations,
    output: &Path,
    binding_digest: &str,
    cancellation: &AtomicBool,
    retained_metadata_bytes: usize,
) -> Result<File, BuildError> {
    build(
        program,
        locations,
        output,
        Reporting::default(),
        Some(binding_digest),
        cancellation,
        retained_metadata_bytes,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn build(
    program: &ConfiguredProgram<'_>,
    locations: &NativeLocations,
    output: &Path,
    reporting: Reporting,
    binding: Option<&str>,
    cancellation: &AtomicBool,
    retained: usize,
    runtime: Option<&ComposedRuntime>,
) -> Result<File, BuildError> {
    let configuration = program.configuration();
    let input = |error| errors::input(configuration, error);
    let preparation = |error| errors::preparation(configuration, error);
    let active = || {
        if cancellation.load(Ordering::Acquire) {
            Err(errors::cancelled(configuration))
        } else {
            Ok(())
        }
    };
    let mut budget = metadata::Budget::new(retained)?;
    budget.reserve(locations.metadata_bytes())?;
    active()?;
    let staging = staging::Staging::create(output, reporting, budget.used())?;
    budget.reserve(staging.metadata_bytes())?;
    let ir = if let Some(binding) = binding {
        emit_test(program.program(), binding)?
    } else {
        emit(program.program())?
    };
    staging.write_ir(&ir, budget.remaining())?;
    drop(ir);
    active()?;

    // Transfer the existing location/stage owners into the first plan receipt.
    budget.release(locations.metadata_bytes());
    budget.release(staging.metadata_bytes() - staging.metadata_without_plan_path());
    let logical = BoundNativePlan::bind_with_runtime(
        configuration,
        locations,
        staging.path(),
        budget.remaining(),
        runtime.map(|runtime| runtime.path.as_path()),
    )
    .map_err(input)?;
    budget.reserve(logical.metadata_bytes())?;
    let placeholder = staging.placeholder(logical.slot(PathSlot::Object), budget.remaining())?;
    budget.reserve(placeholder.metadata_bytes())?;
    let mut observations =
        ObservedNativeNamespaces::observe(&logical, budget.remaining()).map_err(input)?;
    budget.reserve(observations.metadata_bytes())?;
    let canonical_locations = observations
        .canonical_locations(budget.remaining())
        .map_err(input)?;
    // Canonical binding admits this already-owned locations value and credits
    // the original plan's shared stage path rather than copying that owner.
    let canonical =
        BoundNativePlan::bind_canonical(&observations, &canonical_locations, budget.remaining())
            .map_err(input)?;
    budget.reserve(canonical.metadata_bytes())?;
    budget.reserve(std::mem::size_of::<
        Option<rava_host::configuration_inputs::composed_runtime::ObservedRuntime<'_>>,
    >())?;
    let observed_runtime = runtime
        .map(ComposedRuntime::observe)
        .transpose()
        .map_err(input)?;
    let mut prepared = PreparedNative::prepare(
        &canonical,
        &mut observations,
        cancellation,
        budget.remaining(),
    )
    .map_err(preparation)?;
    budget.reserve(prepared.metadata_bytes())?;
    placeholder.remove(
        canonical.slot(PathSlot::Object),
        staging.output(),
        budget.remaining(),
    )?;
    // Keep the unlinked placeholder handle and its small receipt alive while
    // the preparation retains its originally admitted remaining allowance.
    prepared.run_compile().map_err(preparation)?;
    staging.regular_output(canonical.slot(PathSlot::Object), false, budget.remaining())?;
    prepared.run_link().map_err(preparation)?;
    staging.regular_output(canonical.slot(PathSlot::Output), true, budget.remaining())?;
    prepared.revalidate().map_err(preparation)?;
    if let Some(observed) = &observed_runtime {
        observed.revalidate().map_err(input)?;
    }
    active()?;
    staging.publish_opened(canonical.slot(PathSlot::Output))
}

#[cfg(test)]
mod tests;
