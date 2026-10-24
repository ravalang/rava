//! Reference execution uses the same source diagnostics and explicit budgets.
use super::{report, write_stdout};
use rava_core::VerifiedProgram;
use rava_reference::{Config, Failure};
use rava_source::SourceSnapshot;
use rava_source::diagnostic::configuration::{ConfigurationError, positive, size};
use serde_json::json;

pub(super) fn config() -> Result<Config, ConfigurationError> {
    let mut c = Config::default();
    c.runtime.values = size("RAVA_MAX_VALUES", c.runtime.values)?;
    c.runtime.frames = size("RAVA_MAX_FRAMES", c.runtime.frames)?;
    c.runtime.bits = positive("RAVA_MAX_BITS", c.runtime.bits)?;
    if std::env::var_os("RAVA_MAX_STEPS").is_some() {
        c.runtime.steps = Some(positive("RAVA_MAX_STEPS", u64::MAX)?);
    }
    c.audio = rava_reference::AudioLimits::from_lookup(positive)?;
    c.images = rava_reference::ImageLimits::from_lookup(positive)?;
    c.tasks = rava_reference::TaskLimits::from_lookup(positive)?;
    c.services = rava_reference::ServiceLimits::from_lookup(positive)?;
    c.budgets = rava_reference::Budgets::from_lookup(positive)?;
    c.heap_bytes = size("RAVA_MAX_HEAP_BYTES", c.heap_bytes)?;
    c.instructions = positive("RAVA_REFERENCE_MAX_INSTRUCTIONS", c.instructions)?;
    c.live_registers = size("RAVA_REFERENCE_MAX_REGISTERS", c.live_registers)?;
    Ok(c)
}
pub(super) fn execute(
    program: &VerifiedProgram,
    source: &SourceSnapshot,
    json_output: bool,
    selected: rava_host::LaunchSelections,
    input: &[std::ffi::OsString],
) -> u8 {
    if json_output
        && program.selected_entry().is_ok_and(|e| {
            e.parameters.iter().any(
                |p| matches!(&p.source, rava_core::entry::Input::Grant(kind) if kind == "Console"),
            )
        })
    {
        let error = rava_host::HostError::request(
            "Console",
            "reference --json",
            "Use plain reference execution or a native executable for raw console streams.",
        );
        report(Some(source), &[error.diagnostic("E_LAUNCH")], true);
        return 1;
    }
    let config = match config() {
        Ok(c) => c,
        Err(error) => {
            report(Some(source), &[error.diagnostic("E_CONFIG")], json_output);
            return 2;
        }
    };
    let input = match rava_runtime::arguments::capture_os_arguments(input.iter().cloned()) {
        Ok(input) => input,
        Err(error) => {
            report(
                Some(source),
                &[error.diagnostic("E_LAUNCH", "program launch")],
                json_output,
            );
            return 1;
        }
    };
    match rava_reference::execute_with_selections_and_arguments(program, config, selected, &input) {
        Ok(result) => {
            let text = if json_output {
                let s = &result.statistics;
                format!(
                    "{}\n",
                    json!({"success":true,"profile":"M06-04-tasks","engine":"reference","output":result.output,"exit_status":result.exit_status,"statistics":{"instructions":s.instructions,"maximum_call_frames":s.maximum_call_frames,"maximum_allocation_frames":s.maximum_allocation_frames,"maximum_live_values":s.maximum_live_values,"maximum_heap_bytes":s.maximum_heap_bytes,"maximum_live_registers":s.maximum_live_registers}})
                )
            } else {
                result.output
            };
            if write_stdout(&text).is_ok() {
                result.exit_status
            } else {
                74
            }
        }
        Err(error) => {
            let status = if matches!(&error.failure,Failure::Runtime(error) if matches!(error.underlying(),rava_runtime::RuntimeError::Launch(_)))
            {
                1
            } else if matches!(error.failure, Failure::Entry(_)) {
                2
            } else {
                70
            };
            let diagnostic = error.diagnostic(program);
            let span = diagnostic.labels.first().map(|l| l.span);
            report(
                span.and_then(|s| program.source(s)).or(Some(source)),
                &[diagnostic],
                json_output,
            );
            status
        }
    }
}
