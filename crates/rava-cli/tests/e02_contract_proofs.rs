//! Imported contracts run through the paired CLI and standalone native artifact.
#![cfg(unix)]
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

const CASES: &[(&str, &str)] = &[
    (
        "composition",
        include_str!("../../rava-compiler/tests/codec_fixtures/composition.rava"),
    ),
    (
        "configuration-row",
        include_str!("../../rava-compiler/tests/codec_fixtures/configuration-row.rava"),
    ),
    (
        "field-order",
        include_str!("../../rava-compiler/tests/codec_fixtures/field-order.rava"),
    ),
    (
        "json-baseline",
        include_str!("../../rava-compiler/tests/codec_fixtures/json-baseline.rava"),
    ),
    (
        "json-values",
        include_str!("../../rava-compiler/tests/codec_fixtures/json-values.rava"),
    ),
    (
        "legacy",
        include_str!("../../rava-compiler/tests/codec_fixtures/legacy.rava"),
    ),
    (
        "presence",
        include_str!("../../rava-compiler/tests/codec_fixtures/presence.rava"),
    ),
    (
        "text-float-policy",
        include_str!("../../rava-compiler/tests/codec_fixtures/text-float-policy.rava"),
    ),
    (
        "variants",
        include_str!("../../rava-compiler/tests/codec_fixtures/variants.rava"),
    ),
];

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
    next_command: AtomicU64,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-e02-contracts-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        Self {
            root,
            bundle,
            next_command: AtomicU64::new(0),
        }
    }
    fn package(&self, name: &str, source: &str) -> PathBuf {
        let root = self.root.join(name);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("app.rava"), source).unwrap();
        let owner = if source.contains("import Owner as Owner") {
            fs::write(
                root.join("owner.rava"),
                include_str!("../../rava-compiler/tests/codec_fixtures/private-owner.rava"),
            )
            .unwrap();
            "Owner='owner.rava'\n"
        } else {
            ""
        };
        let modules = source
            .lines()
            .filter_map(|line| line.strip_prefix("import Rava."))
            .map(|line| format!("'Rava.{}'", line.split_whitespace().next().unwrap()))
            .collect::<Vec<_>>()
            .join(",");
        let domain = source
            .lines()
            .find_map(|line| line.strip_prefix("domain "))
            .unwrap();
        fs::write(root.join("rava.toml"), format!(
            "[project]\nname='e02-contract'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[standard]\nmodules=[{modules}]\n[modules]\n'{domain}'='app.rava'\n{owner}"
        )).unwrap();
        root
    }
    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_")
                && key != "RAVA_RUNTIME_LIB"
                && key != "RAVA_CLANG"
            {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
    fn cli(&self, action: &str, package: &Path) -> Command {
        let mut command = self.command(env!("CARGO_BIN_EXE_rava"));
        command
            .arg(action)
            .arg("--manifest")
            .arg(package.join("rava.toml"));
        command
    }
    fn output(&self, command: Command) -> Vec<u8> {
        let output = self.root.join(format!(
            "output-{}",
            self.next_command.fetch_add(1, Ordering::Relaxed)
        ));
        // Positional parameters preserve every argument byte. The existing tool
        // owner controls this shell and the exec'd compiler/native process group.
        let mut wrapper = Command::new("/bin/sh");
        wrapper
            .args([
                "-c",
                "output=$1; shift; exec \"$@\" > \"$output\"",
                "e02-contract",
            ])
            .arg(&output)
            .arg(command.get_program())
            .args(command.get_args());
        if let Some(directory) = command.get_current_dir() {
            wrapper.current_dir(directory);
        }
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => {
                    wrapper.env(key, value);
                }
                None => {
                    wrapper.env_remove(key);
                }
            }
        }
        let cancellation = Arc::new(AtomicBool::new(false));
        let timeout = cancellation.clone();
        let (finished, wait) = mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if wait.recv_timeout(Duration::from_secs(180)).is_err() {
                timeout.store(true, Ordering::Release);
            }
        });
        let result = rava_host::test_process::run_tool(wrapper, &cancellation, 1024 * 1024);
        let _ = finished.send(());
        watchdog.join().unwrap();
        let report = result.unwrap();
        assert!(
            report.spawned
                && !report.cancelled
                && report.fault.is_none()
                && report.exit_code == Some(0)
                && report.signal.is_none()
                && report.settlement.leader_reaped
                && report.settlement.group_absent
                && !report.stderr.exceeded
                && report.stderr.prefix.is_empty(),
            "{command:?}: {report:?}"
        );
        assert!(
            fs::metadata(&output).unwrap().len() <= 1024 * 1024,
            "{command:?}: output exceeds fixture bound"
        );
        fs::read(output).unwrap()
    }
    fn both(&self, name: &str, source: &str, arguments: &[&str]) {
        let package = self.package(name, source);
        if name == "type-only" {
            let context = rava_compiler::standard::StandardContext::from_root(self.bundle.clone());
            let program = rava_compiler::package::Package::load_with_context(
                &package.join("rava.toml"),
                &context,
            )
            .unwrap()
            .compile(None)
            .unwrap();
            assert!(
                program
                    .metadata()
                    .iter()
                    .any(|row| row.role == rava_core::TypeRole::Arguments)
            );
            let entry = &program.functions()[program.entry().unwrap().0];
            let body = match &entry.blocks[0].terminator {
                rava_core::Terminator::TailCall { function, .. } => {
                    &program.functions()[function.0]
                }
                other => panic!("package entry did not delegate to the selected main: {other:?}"),
            };
            assert_eq!(body.name, "TypeOnly.main");
            assert!(
                !body
                    .blocks
                    .iter()
                    .flat_map(|block| &block.instructions)
                    .any(|instruction| matches!(
                        &instruction.operation,
                        rava_core::Operation::Collection { .. }
                            | rava_core::Operation::Call { .. }
                            | rava_core::Operation::Tasks { .. }
                    )),
                "type-only entry unexpectedly calls an operation"
            );
            assert!(
                !body.blocks.iter().any(|block| matches!(
                    block.terminator,
                    rava_core::Terminator::TailCall { .. }
                ))
            );
        }
        let mut reference = self.cli("reference", &package);
        reference.arg("--").args(arguments);
        assert_eq!(self.output(reference), b"true\n", "{name}: reference");
        let binary = self.root.join(format!("{name}-native"));
        let mut build = self.cli("build", &package);
        build.arg("-o").arg(&binary).arg("--json");
        let receipt: serde_json::Value = serde_json::from_slice(&self.output(build)).unwrap();
        assert_eq!(receipt["success"], true, "{name}: {receipt}");
        fs::remove_dir_all(package).unwrap();
        let mut native = self.command(binary);
        native
            .env_remove("RAVA_STANDARD_LIBRARY")
            .arg("--")
            .args(arguments);
        assert_eq!(
            self.output(native),
            b"true\n",
            "{name}: native after removing project sources"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn all_nine_imported_codec_profiles_match_reference_and_standalone_native() {
    let fixture = Fixture::new();
    assert_eq!(CASES.len(), 9);
    for &(name, source) in CASES {
        fixture.both(name, source, &[]);
    }
}

#[test]
fn type_only_arguments_entry_links_without_a_library_operation() {
    Fixture::new().both("type-only", "domain TypeOnly\nimport Rava.Arguments as Args\nalias Input to Args.Arguments\ndef main(received of Input) ret Bool =\n  return true\n", &["", "--json", "same", "same"]);
}

#[test]
fn imported_failure_keeps_explicit_situation_conversion_and_exact_fields() {
    Fixture::new().both(
        "failure-conversion",
        r#"domain FailureConversion
import Rava.Failure as Failures
type Issue is either
  Rejected
type Context has
  completed of Int
def original() ret Outcome of Int because Issue =
  return imperfect with Issue.Rejected
def located() ret Outcome of Int because Failures.Failure of (Issue, Context) =
  return when call original()
    is perfect with value then
      yield perfect with value
    is imperfect with reason then
      yield imperfect with Failures.Failure {reason: reason, context: Context {completed: 42}}
def propagated() ret Outcome of Int because Failures.Failure of (Issue, Context) =
  let value be call located()?
  return perfect with value
def main() ret Bool =
  return when call propagated()
    is perfect with _ then
      yield false
    is imperfect with failure then
      yield failure.reason is Issue.Rejected and failure.context.completed is 42
"#,
        &[],
    );
}
