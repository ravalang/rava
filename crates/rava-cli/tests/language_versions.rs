//! Language versions through the CLI (Design 112, the 0.0.2-rc-1 activation; 0.0.3 adds
//! optional grant entry parameters).
//! A manifest selects `language = "0.0.2"` to use Rava.Environment, Rava.IO
//! and Rava.Work; 0.0.1, also spelled `0.1`, keeps its eight effects and
//! cannot import them; any other version is refused with the supported ones.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

/// One producer sends 40, one consumer adds 2; the program also reads a
/// selected environment variable.
const PROGRAM: &str = "domain App
import Rava.Environment as Environment
import Rava.IO as IO
import Rava.Work as Work
def produce(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  let sent be call Work.send item(value: 40, to: \"numbers\", using: ports, wait: IO.Wait.Unbounded)
  let receipt be call Work.close ports(ports: ports)
  return when sent
    is perfect with _ then
      yield perfect with 1
    is imperfect with issue then
      yield imperfect with issue
def consume(ports of Work.Ports of (Int)) ret Outcome of Int because Work.ChannelIssue requires [Task] =
  let received be call Work.receive item(from: \"numbers\", using: ports, wait: IO.Wait.Unbounded)
  let receipt be call Work.close ports(ports: ports)
  return when received
    is perfect with found then
      yield when found
        is present with value then
          yield perfect with value + 2
        is absent then
          yield perfect with 0
    is imperfect with issue then
      yield imperfect with issue
def outcome(of state of Work.WorkerState of (Int, Work.ChannelIssue)) ret Int =
  return when state
    is Work.WorkerState.Settled with result then
      yield when result
        is perfect with value then
          yield value
        is imperfect with _ then
          yield -1
    otherwise
      yield -2
def outcomes(of states of List of (Work.WorkerState of (Int, Work.ChannelIssue))) ret List of Int =
  return from states as state
    then transform each to call outcome(of: state) as value
def mode(using settings of Environment.EnvironmentGrant) ret String requires [Environment] =
  return when call Environment.environment value(named: \"APP_MODE\", using: settings)
    is perfect with found then
      yield when found
        is present with value then
          yield value
        is absent then
          yield \"unset\"
    is imperfect with _ then
      yield \"denied\"
def main(settings of Environment.EnvironmentGrant, authority of TaskAuthority) ret Pair of String and (List of Int) requires [FileRead, FileWrite, Network, Clock, Random, Console, State, Task, Environment, Secret] =
  let producer be Work.WorkerPlan {sends: [\"numbers\"], receives: [], work: function produce}
  let consumer be Work.WorkerPlan {sends: [], receives: [\"numbers\"], work: function consume}
  let numbers be Work.ChannelPlan {name: \"numbers\", maximum_items: 1, maximum_bytes: 4096}
  return when call Work.run workers(in: [producer, consumer], channels: [numbers], maximum: 2, wait: IO.Wait.Unbounded, using: authority)
    is perfect with report then
      yield (call mode(using: settings), call outcomes(of: report.workers))
    is imperfect with _ then
      yield (call mode(using: settings), [])
";

const ENVIRONMENT: &str =
    "[grants.settings]\nkind = \"environment\"\nnames = [\"APP_MODE\"]\nmaximum_bytes = 64\n\n";
const TASKS: &str = "[grants.workers]\nkind = \"task\"\nmaximum_tasks = 4\n";

struct Fixture(PathBuf);
impl Fixture {
    fn new(language: &str, source: &str, grants: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-language-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        rava_stdlib::write_payload(&path.join("standard")).unwrap();
        fs::write(path.join("main.rava"), source).unwrap();
        fs::write(
            path.join("rava.toml"),
            format!(
                "[project]\nname = \"versions\"\nlanguage = \"{language}\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n{grants}\n[modules]\nApp = \"main.rava\"\n\n[standard]\nmodules = [\"Rava.Environment\", \"Rava.IO\", \"Rava.Work\"]\n"
            ),
        )
        .unwrap();
        Self(path)
    }
    fn command(&self, action: &str, extra: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        command
            .arg(action)
            .arg("--manifest")
            .arg(self.0.join("rava.toml"))
            .args(extra)
            .env("APP_MODE", "production")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_CLANG" {
                command.env_remove(key);
            }
        }
        command
            .env("RAVA_STANDARD_LIBRARY", self.0.join("standard"))
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_0_0_2_or_0_0_3_package_reads_its_environment_and_runs_workers_on_both_engines() {
    for language in ["0.0.2", "0.0.3"] {
        a_package_reads_its_environment_and_runs_workers(language);
    }
}

fn a_package_reads_its_environment_and_runs_workers(language: &str) {
    let fixture = Fixture::new(language, PROGRAM, &format!("{ENVIRONMENT}{TASKS}"));
    let check = fixture.command("check", &[]);
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let grants = [
        "--grant",
        "settings=settings",
        "--grant",
        "authority=workers",
    ];
    for action in ["reference", "run"] {
        let output = fixture.command(action, &grants);
        assert!(
            output.status.success(),
            "{action}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "(\"production\", [1, 42])\n",
            "{language} {action}"
        );
    }
}

#[test]
fn language_0_0_1_and_its_earlier_spelling_cannot_import_0_0_2_modules() {
    for language in ["0.0.1", "0.1"] {
        let fixture = Fixture::new(language, PROGRAM, TASKS);
        let output = fixture.command("check", &[]);
        assert!(!output.status.success(), "{language}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            errors.contains("`Rava.Environment` needs language 0.0.2."),
            "{language}: {errors}"
        );
        // Environment grants are a 0.0.2 kind.
        let fixture = Fixture::new(language, PROGRAM, &format!("{ENVIRONMENT}{TASKS}"));
        let errors = String::from_utf8(fixture.command("check", &[]).stderr).unwrap();
        assert!(
            errors.contains("needs a supported grant kind") && !errors.contains("`environment`"),
            "{language}: {errors}"
        );
    }
}

/// Design 129: Files, Console and Time are built on Rava.IO, so they need 0.0.2 too, and so do
/// the HTTP client and databases.
#[test]
fn modules_built_on_io_need_language_0_0_2() {
    for module in [
        "Rava.Files",
        "Rava.Console",
        "Rava.Time",
        "Rava.HttpClient",
        "Rava.Database",
    ] {
        for language in ["0.0.1", "0.1", "0.0.2"] {
            let fixture = Fixture::new(
                language,
                &format!(
                    "domain App\nimport {module} as Module\ndef main() ret Int =\n  return 1\n"
                ),
                "",
            );
            fs::write(
                fixture.0.join("rava.toml"),
                format!(
                    "[project]\nname = \"layered\"\nlanguage = \"{language}\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\nApp = \"main.rava\"\n\n[standard]\nmodules = [\"{module}\"]\n"
                ),
            )
            .unwrap();
            let output = fixture.command("check", &[]);
            let errors = String::from_utf8_lossy(&output.stderr);
            if language == "0.0.2" {
                assert!(output.status.success(), "{module} {language}: {errors}");
            } else {
                assert!(!output.status.success(), "{module} {language}");
                assert!(
                    errors.contains(&format!("`{module}` needs language 0.0.2.")),
                    "{module} {language}: {errors}"
                );
            }
        }
    }
}

/// Design 129: no module may need an earlier language than one of its dependencies.
#[test]
fn every_module_needs_at_least_the_language_of_its_dependencies() {
    let catalog: serde_json::Value =
        serde_json::from_str(include_str!("../../../stdlib/modules.json")).unwrap();
    let rows = catalog["modules"].as_array().unwrap();
    for row in rows {
        let module = row["domain"].as_str().unwrap();
        for dependency in row["dependencies"].as_array().unwrap() {
            let dependency = dependency.as_str().unwrap();
            assert!(
                rava_core::standard::module_profile(module)
                    >= rava_core::standard::module_profile(dependency),
                "{module} needs language {} but depends on {dependency}, which needs {}",
                rava_core::standard::module_profile(module).language(),
                rava_core::standard::module_profile(dependency).language()
            );
        }
    }
}

#[test]
fn other_language_versions_are_refused_with_the_supported_ones() {
    for language in ["0.2", "0.0.4", "1.0.0"] {
        let fixture = Fixture::new(language, PROGRAM, TASKS);
        let output = fixture.command("check", &[]);
        assert!(!output.status.success(), "{language}");
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            errors.contains("0.0.1") && errors.contains("0.0.2") && errors.contains("0.0.3"),
            "{language}: {errors}"
        );
    }
}

#[test]
fn the_toolchain_reports_its_semantic_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(output.status.success());
    let version = String::from_utf8(output.stdout).unwrap();
    assert!(version.starts_with("rava 0.0.3-rc-1 "), "{version}");
}

/// F5 (feedback on 0.0.2-rc-1): documentation, documentation tests and
/// metadata succeed for a package that selects any bundled module, including
/// the carriers of Rava.Random, Rava.Environment, Rava.IO and Rava.Security.
#[test]
fn every_bundled_module_documents_and_exports_its_metadata() {
    let catalog: serde_json::Value =
        serde_json::from_str(include_str!("../../../stdlib/modules.json")).unwrap();
    let modules = catalog["modules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["domain"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(modules.len(), 26);
    for module in modules {
        let fixture = Fixture::new(
            "0.0.2",
            &format!("domain App\nimport {module} as Module\ndef main() ret Int =\n  return 1\n"),
            "",
        );
        fs::write(
            fixture.0.join("rava.toml"),
            format!(
                "[project]\nname = \"documented\"\nlanguage = \"0.0.2\"\nunicode = \"16.0.0\"\nmarkdown = \"commonmark-0.31.2-safe\"\n\n[grants]\n\n[modules]\nApp = \"main.rava\"\n\n[standard]\nmodules = [\"{module}\"]\n"
            ),
        )
        .unwrap();
        for (action, extra) in [
            ("doc", &["--json"][..]),
            ("explain", &["--json", "--metadata"][..]),
        ] {
            let output = fixture.command(action, extra);
            assert!(
                output.status.success(),
                "{module} {action}: {}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        // The package has no documented examples, so documentation tests stop
        // only because there is nothing to run, after the metadata is checked.
        let output = fixture.command("test", &["--doc", "--json"]);
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(
            report.contains("\"reason\":\"test.no_tests\"") && !report.contains("E_METADATA"),
            "{module} test --doc: {report}"
        );
    }
}
