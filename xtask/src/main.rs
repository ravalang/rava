use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};
mod bench;

type TaskResult<T = ()> = Result<T, Box<dyn Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("xtask: {error}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Task {
    Help,
    Verify,
    NativeSmoke,
    ToolchainSmoke,
    Bench(PathBuf),
    Dist(PathBuf),
    BenchWorker {
        phase: String,
        source: PathBuf,
        iterations: usize,
    },
}

fn parse(args: &[OsString]) -> TaskResult<Task> {
    match args {
        [] => Ok(Task::Help),
        [arg] if arg == "help" || arg == "--help" => Ok(Task::Help),
        [arg] if arg == "verify" => Ok(Task::Verify),
        [arg] if arg == "native-smoke" => Ok(Task::NativeSmoke),
        [arg] if arg == "toolchain-smoke" => Ok(Task::ToolchainSmoke),
        [arg, flag, output] if arg == "dist" && flag == "--output" => {
            Ok(Task::Dist(PathBuf::from(output)))
        }
        [arg, flag, output] if arg == "bench" && flag == "--output" => {
            Ok(Task::Bench(PathBuf::from(output)))
        }
        [arg, phase, source, iterations] if arg == "bench-worker" => {
            let phase = phase.to_str().ok_or("phase must be UTF-8")?.to_owned();
            let iterations = iterations.to_str().ok_or("iterations must be digits")?.parse()?;
            bench::validate(&phase, iterations)?;
            Ok(Task::BenchWorker { phase, source: PathBuf::from(source), iterations })
        }
        _ => {
            Err("expected verify, native-smoke, toolchain-smoke, bench --output DIR, or dist --output DIR; see cargo xtask --help".into())
        }
    }
}

fn root() -> TaskResult<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "workspace root is missing".into())
}

fn run() -> TaskResult {
    let task = parse(&env::args_os().skip(1).collect::<Vec<_>>())?;
    let root = root()?;
    match task {
        Task::Help => println!(
            "Usage: cargo xtask <verify|native-smoke|toolchain-smoke|bench --output DIR|dist --output DIR>\n\nverify           Run Rust, Python, specification, and native source checks\nnative-smoke     Build Rava and execute source-to-native regression cases\ntoolchain-smoke  Compile, link, and run the platform C toolchain probe\nbench            Measure the release toolchain and eight maintained programs\ndist             Package and qualify a local release candidate"
        ),
        Task::Verify => verify(&root)?,
        Task::NativeSmoke => {
            checked(
                Command::new("cargo")
                    .args(["build", "--workspace", "--frozen"])
                    .current_dir(&root),
            )?;
            native_source_smoke(&root)?;
        }
        Task::ToolchainSmoke => native_smoke(&root)?,
        Task::Dist(output) => checked(
            Command::new(env::var_os("PYTHON").unwrap_or_else(|| "python3".into()))
                .args(["-B", "tools/release.py", "--output"])
                .arg(output)
                .arg(format!(
                    "--native-optimization={}",
                    rava_codegen::NATIVE_OPTIMIZATION
                ))
                .current_dir(&root),
        )?,
        Task::Bench(output) => checked(
            Command::new(env::var_os("PYTHON").unwrap_or_else(|| "python3".into()))
                .args(["-B", "tools/benchmark.py", "--output"])
                .arg(output)
                .current_dir(&root),
        )?,
        Task::BenchWorker {
            phase,
            source,
            iterations,
        } => {
            bench::run(&phase, &source, iterations)?;
        }
    }
    Ok(())
}

fn checked(command: &mut Command) -> TaskResult {
    println!("+ {command:?}");
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("command exited with {status}").into())
    }
}

fn verify(root: &Path) -> TaskResult {
    let python = env::var_os("PYTHON").unwrap_or_else(|| OsString::from("python3"));
    checked(Command::new(&python).args([
        "-B", "-c",
        "import sys; sys.version_info >= (3, 11) or sys.exit('Rava verification requires Python 3.11 or newer; set PYTHON to that interpreter')",
    ]).current_dir(root))?;
    checked(
        Command::new(&python)
            .args([
                "-B",
                "tools/verify_zed.py",
                "--report",
                "target/qualification/editor.json",
            ])
            .current_dir(root),
    )?;

    for args in [
        vec!["build", "--workspace", "--frozen"],
        vec!["fmt", "--all", "--", "--check"],
        vec![
            "clippy",
            "--workspace",
            "--all-targets",
            "--frozen",
            "--",
            "-D",
            "warnings",
        ],
        vec!["test", "--workspace", "--all-targets", "--frozen"],
        vec!["test", "--workspace", "--doc", "--frozen"],
    ] {
        checked(Command::new("cargo").args(args).current_dir(root))?;
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    checked(
        Command::new("cargo")
            .args([
                "run",
                "--offline",
                "--locked",
                "-p",
                "rava-host",
                "--example",
                "launch_capture",
                "--",
                "--self-test",
            ])
            .current_dir(root),
    )?;
    let python = env::var_os("PYTHON").unwrap_or_else(|| OsString::from("python3"));
    checked(
        Command::new(&python)
            .args([
                "-B",
                "-m",
                "unittest",
                "discover",
                "-s",
                "tools",
                "-p",
                "test_*.py",
            ])
            .current_dir(root),
    )?;
    for script in [
        "tools/check_registry.py",
        "tools/check_diagnostics.py",
        "docs/spec/v0.1/tools/check_spec.py",
    ] {
        checked(Command::new(&python).args(["-B", script]).current_dir(root))?;
    }
    let artifacts = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|path| {
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        })
        .unwrap_or_else(|| root.join("target"))
        .join("debug");
    for (script, report) in [
        ("tools/check_stdlib.py", "stdlib.json"),
        ("tools/check_e02.py", "e02.json"),
    ] {
        checked(
            Command::new(&python)
                .args(["-B", script, "--workspace"])
                .arg(root)
                .arg("--payload-tool")
                .arg(artifacts.join("rava-stdlib-payload"))
                .arg("--compiler")
                .arg(artifacts.join("rava"))
                .arg("--runtime")
                .arg(artifacts.join("librava_runtime.a"))
                .arg("--report")
                .arg(root.join("target/qualification").join(report))
                .current_dir(root),
        )?;
    }
    native_smoke(root)?;
    native_source_smoke(root)?;
    checked(
        Command::new(&python)
            .args([
                "-B",
                "tools/property_campaign.py",
                "--cases",
                "24",
                "--report",
                "target/qualification/typed-properties.json",
            ])
            .current_dir(root),
    )?;
    checked(
        Command::new(&python)
            .args([
                "-B",
                "tools/query_schedules.py",
                "--report",
                "target/qualification/m08-query-schedules.json",
            ])
            .current_dir(root),
    )?;
    checked(
        Command::new(&python)
            .args(["-B", "tools/package_smoke.py", "--workspace"])
            .arg(root)
            .arg("--report")
            .arg(root.join("target/qualification/package-smoke.json"))
            .current_dir(root),
    )?;
    checked(
        Command::new(&python)
            .args(["-B", "tools/m05_smoke.py", "--workspace"])
            .arg(root)
            .arg("--report")
            .arg(root.join("target/qualification/m05-smoke.json"))
            .current_dir(root),
    )?;
    checked(
        Command::new(&python)
            .args(["-B", "tools/complete_programs.py", "--workspace"])
            .arg(root)
            .arg("--report")
            .arg(root.join("target/qualification/m07-complete-programs.json"))
            .current_dir(root),
    )?;
    println!("Rust, Python, specification, and native source verification completed.");
    Ok(())
}

fn native_source_smoke(root: &Path) -> TaskResult {
    let python = env::var_os("PYTHON").unwrap_or_else(|| OsString::from("python3"));
    checked(
        Command::new(python)
            .args(["-B", "tools/native_smoke.py", "--workspace"])
            .arg(root)
            .arg("--report")
            .arg(root.join("target/qualification/native-smoke.json"))
            .current_dir(root),
    )
}

struct ProbeDirectory(PathBuf);

impl ProbeDirectory {
    fn create(root: &Path) -> TaskResult<Self> {
        let parent = root.join("target").join("native-smoke");
        fs::create_dir_all(&parent)?;
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        for attempt in 0..100 {
            let path = parent.join(format!(
                "probe {}-{timestamp}-{attempt}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err("could not allocate a native probe directory".into())
    }
}

impl Drop for ProbeDirectory {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            eprintln!(
                "xtask: probe cleanup failed at {}: {error}",
                self.0.display()
            );
        }
    }
}

fn native_smoke(root: &Path) -> TaskResult {
    let dir = ProbeDirectory::create(root)?;
    fs::write(
        dir.0.join("entry.c"),
        "#include <stdio.h>\nextern int rava_link_probe(void);\nint main(void) { printf(\"%d\\n\", rava_link_probe()); return 0; }\n",
    )?;
    fs::write(
        dir.0.join("probe.c"),
        "int rava_link_probe(void) { return 6 * 7; }\n",
    )?;
    let cc = env::var_os("CC").unwrap_or_else(|| OsString::from("cc"));
    for stem in ["entry", "probe"] {
        checked(
            Command::new(&cc)
                .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-c"])
                .arg(dir.0.join(format!("{stem}.c")))
                .arg("-o")
                .arg(dir.0.join(format!("{stem}.o"))),
        )?;
    }
    let executable = dir.0.join("probe-app");
    checked(
        Command::new(&cc)
            .arg(dir.0.join("entry.o"))
            .arg(dir.0.join("probe.o"))
            .arg("-o")
            .arg(&executable),
    )?;
    let output = Command::new(&executable).output()?;
    if !output.status.success() || output.stdout != b"42\n" || !output.stderr.is_empty() {
        return Err(format!(
            "native probe failed: status={}, stdout={:?}, stderr={:?}",
            output.status, output.stdout, output.stderr
        )
        .into());
    }
    println!("Native object compile/link/run passed: 42");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_dispatch() {
        assert_eq!(parse(&[]).unwrap(), Task::Help);
        assert_eq!(parse(&["verify".into()]).unwrap(), Task::Verify);
        assert_eq!(parse(&["native-smoke".into()]).unwrap(), Task::NativeSmoke);
        assert_eq!(
            parse(&["toolchain-smoke".into()]).unwrap(),
            Task::ToolchainSmoke
        );
        assert!(parse(&["unknown".into()]).is_err());
        assert!(parse(&["verify".into(), "extra".into()]).is_err());
    }
    #[test]
    fn missing_program_is_a_task_error() {
        assert!(
            checked(&mut Command::new(
                root().unwrap().join("target/rava-missing-program-fixture")
            ))
            .is_err()
        );
    }
    #[test]
    fn failing_subprocess_is_a_task_error() {
        assert!(checked(Command::new("rustc").arg("--rava-invalid-flag-fixture")).is_err());
    }
    #[test]
    fn probe_directory_is_owned_and_cleaned() {
        let path;
        {
            let directory = ProbeDirectory::create(&root().unwrap()).unwrap();
            path = directory.0.clone();
            assert!(path.is_dir());
            fs::write(path.join("fixture.txt"), "owned").unwrap();
        }
        assert!(!path.exists());
    }
}
