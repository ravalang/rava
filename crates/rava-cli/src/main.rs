use std::process::ExitCode;
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let json = args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| a == "--json");
    match rava_cli::parse_args(args) {
        Ok(command) => {
            if let Some(remaining) = command.test_launch_allowance() {
                // Main is still single-threaded. No signal observer or worker has
                // started, and no foreign library mutates the process environment.
                #[allow(unsafe_code)]
                // Documented startup OS boundary; P03-D-RUNTIME-LAUNCH-CONTEXT.
                let launch = unsafe {
                    rava_host::test_process::launch::LaunchContext::capture_at_startup(remaining)
                };
                match launch {
                    Ok(launch) => {
                        ExitCode::from(rava_cli::execute_with_launch_context(command, &launch))
                    }
                    Err(error) => {
                        rava_cli::report_launch_error(&error, json);
                        ExitCode::from(1)
                    }
                }
            } else {
                ExitCode::from(rava_cli::execute(command))
            }
        }
        Err(error) => {
            rava_cli::report_usage(&error, json);
            ExitCode::from(2)
        }
    }
}
