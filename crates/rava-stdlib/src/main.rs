//! Explicit payload staging for repository and release tooling.
use std::{ffi::OsString, path::Path, process::ExitCode};

fn run(arguments: &[OsString]) -> Result<(), String> {
    match arguments {
        [flag] if flag == "--json" => print!("{}", rava_stdlib::IDENTITY_JSON),
        [flag, path] if flag == "--write" => {
            rava_stdlib::write_payload(Path::new(path)).map_err(|e| e.to_string())?
        }
        [flag, path] if flag == "--check" => {
            rava_stdlib::check_payload(Path::new(path)).map_err(|e| e.to_string())?
        }
        _ => {
            return Err(
                "usage: rava-stdlib-payload --json | --write NEW_DIRECTORY | --check DIRECTORY"
                    .into(),
            );
        }
    }
    Ok(())
}
fn main() -> ExitCode {
    match run(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rava-stdlib-payload: {error}");
            ExitCode::FAILURE
        }
    }
}
