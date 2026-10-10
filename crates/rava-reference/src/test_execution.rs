use super::*;
/// Retain assertion observation independently of later runtime settlement.
#[derive(Debug)]
pub struct TestExecution {
    pub assertion: Option<rava_runtime::evidence::TestAssertion>,
    pub failure: Option<ReferenceError>,
}
pub fn execute_test_with_requests(
    program: &VerifiedProgram,
    config: Config,
    requests: Vec<rava_host::Request>,
    context: &rava_runtime::evidence::ProjectionContext<'_>,
    cancellation: rava_host::transport::Cancellation,
) -> TestExecution {
    execute_test_with_selections(program, config, requests.into(), context, cancellation)
}
pub fn execute_test_with_selections(
    program: &VerifiedProgram,
    config: Config,
    launch: rava_host::LaunchSelections,
    context: &rava_runtime::evidence::ProjectionContext<'_>,
    cancellation: rava_host::transport::Cancellation,
) -> TestExecution {
    let mut observed = None;
    let execute = || -> Result<(), ReferenceError> {
        let selected = program.selected_test_entry().map_err(|d| ReferenceError {
            failure: Failure::Entry(Box::new(d)),
            location: None,
        })?;
        let mut host = rava_runtime::program_host(program).map_err(|e| ReferenceError {
            failure: Failure::Runtime(e),
            location: None,
        })?;
        let grants = host
            .install_selections(launch)
            .map_err(|e| ReferenceError {
                failure: Failure::Runtime(RuntimeError::Host(e)),
                location: None,
            })?;
        let mut machine = prepare_machine(program, config, host, grants, &[])?;
        machine
            .runtime
            .set_execution_cancellation(cancellation)
            .map_err(|error| ReferenceError {
                failure: Failure::Runtime(error),
                location: None,
            })?;
        let outcome = (|| -> Result<(), Failure> {
            let (value, kind) = machine.evaluate_entry()?;
            observed = Some(machine.runtime.observe_test_result(
                value,
                kind,
                selected.assertion,
                context,
            )?);
            machine.runtime.finish_test(value, kind)?;
            Ok(())
        })();
        outcome.map_err(|failure| ReferenceError {
            failure,
            location: machine.location,
        })
    };
    let failure = execute().err();
    TestExecution {
        assertion: observed,
        failure,
    }
}
