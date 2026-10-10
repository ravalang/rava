//! End-to-end composition of the accepted Arguments and isolated-test contracts.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

struct Fixture {
    root: PathBuf,
    bundle: PathBuf,
}
impl Fixture {
    fn new(source: &str, grants: &str, standard: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "e02-boundary-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("checks.rava"), source).unwrap();
        fs::write(
            root.join("rava.toml"),
            format!(
                "[project]\nname='boundary'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n{grants}\n{}[modules]\nChecks='checks.rava'\n",
                if standard {
                    "[standard]\nmodules=['Rava.Arguments']\n"
                } else {
                    ""
                }
            ),
        )
        .unwrap();
        Self { root, bundle }
    }
    fn process(&self, executable: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(executable);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .current_dir(&self.root)
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
    fn command(&self, action: &str) -> Command {
        let mut command = self.process(env!("CARGO_BIN_EXE_rava"));
        command
            .arg(action)
            .arg("--manifest")
            .arg(self.root.join("rava.toml"));
        command
    }
    fn test(&self, reference: bool, options: &[&str]) -> Output {
        let mut command = self.command("test");
        command.arg("--json").args(options);
        if reference {
            command.arg("--reference");
        }
        command.output().unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn success(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
fn report(output: Output, expected: &str) -> Value {
    assert_eq!(
        output.status.code(),
        Some(u8::from(expected != "passed" && expected != "listed") as i32)
    );
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&output.stdout)));
    assert_eq!(value["schema"], "rava.test-report");
    assert_eq!(value["status"], expected, "{value}");
    value
}
fn named<'a>(value: &'a Value, name: &str) -> &'a Value {
    value["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|receipt| receipt["test"]["key"]["name"] == json!([name]))
        .unwrap_or_else(|| panic!("missing receipt {name}: {value}"))
}

#[test]
fn arguments_between_distinct_grants_preserve_parameter_and_suffix_order() {
    let fixture = Fixture::new(
        r#"domain Checks
import Rava.Arguments as Args
alias Input to Args.Arguments
def main(before first of State, input received of Input, after second of State) ret Bool requires [State] =
  let one be call new cell(value: 10, using: first)
  let two be call new cell(value: 20, using: second)
  let three be call new cell(value: 12, using: second)
  let sum be call read cell(from: one) + call read cell(from: two) + call read cell(from: three)
  return when call Args.argument strings(from: received)
    is perfect with values then
      yield sum is 42 and values == ["", "--", "--grant", "same", "same"]
    is imperfect with _ then
      yield false
"#,
        "[grants.small]\nkind='state'\nmaximum_cells=1\n[grants.large]\nkind='state'\nmaximum_cells=2\n",
        true,
    );
    let mappings = ["--grant", "after=large", "--grant", "before=small"];
    let suffix = ["--", "", "--", "--grant", "same", "same"];
    for action in ["reference", "run"] {
        let output = success(
            fixture
                .command(action)
                .args(mappings)
                .args(suffix)
                .output()
                .unwrap(),
        );
        assert_eq!(output.stdout, b"true\n");
        assert!(output.stderr.is_empty());
        let rejected = fixture
            .command(action)
            .args(mappings)
            .args(["--grant", "input=small", "--json"])
            .output()
            .unwrap();
        assert_eq!(rejected.status.code(), Some(1));
        let value: Value = serde_json::from_slice(&rejected.stderr)
            .or_else(|_| serde_json::from_slice(&rejected.stdout))
            .unwrap();
        assert_eq!(value["diagnostics"][0]["code"], "E_GRANT", "{value}");
    }
    let executable = fixture.root.join("mixed-entry");
    success(
        fixture
            .command("build")
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    let output = success(
        fixture
            .process(&executable)
            .arg("--manifest")
            .arg(fixture.root.join("rava.toml"))
            .args(mappings)
            .args(suffix)
            .output()
            .unwrap(),
    );
    assert_eq!(output.stdout, b"true\n");
    assert!(output.stderr.is_empty());
}

const ASSERTIONS: &str = r#"domain Checks
public rule positive for Int =
  it > 0
rule hidden positive for Int =
  it > 0
## @rava 1
## @test
def bool pass() ret Bool =
  return true
## @rava 1
## @test
def bool fail() ret Bool =
  return false
## @rava 1
## @test
def rule pass() ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =
  return 1 must satisfy positive
## @rava 1
## @test
def rule fail() ret Outcome of (Validated of Int by positive) because RuleViolation of (Int) =
  return -8675309 must satisfy positive
## @rava 1
## @test
def private rule fail() ret Outcome of (Validated of Int by hidden positive) because RuleViolation of (Int) =
  return -8675309 must satisfy hidden positive
## @rava 1
## @test
def assessment pass() ret Assessment of (Int) =
  return 1 should satisfy positive
## @rava 1
## @test
def assessment fail() ret Assessment of (Int) =
  return -8675309 should satisfy positive
## @rava 1
## @test
def private assessment fail() ret Assessment of (Int) =
  return -8675309 should satisfy hidden positive
"#;

#[test]
fn all_three_assertion_shapes_keep_public_rule_evidence_and_protect_private_rules() {
    let fixture = Fixture::new(ASSERTIONS, "[grants]", false);
    for reference in [true, false] {
        let value = report(fixture.test(reference, &[]), "failed");
        assert_eq!(value["discovered"].as_array().unwrap().len(), 8);
        assert_eq!(value["receipts"].as_array().unwrap().len(), 8);
        for name in ["bool pass", "rule pass", "assessment pass"] {
            let receipt = named(&value, name);
            assert_eq!(receipt["status"], "passed", "{receipt}");
            assert_eq!(receipt["assertion"], "passed");
            assert_eq!(receipt["settlement"], "completed");
            assert_eq!(receipt["diagnostics"], json!([]));
        }
        for (name, reason, private) in [
            ("bool fail", "test.assertion_false", false),
            ("rule fail", "test.rule_violation", false),
            ("private rule fail", "test.rule_violation", true),
            ("assessment fail", "test.concerns", false),
            ("private assessment fail", "test.concerns", true),
        ] {
            let receipt = named(&value, name);
            assert_eq!(receipt["status"], "failed", "{receipt}");
            assert_eq!(receipt["assertion"], "failed");
            assert_eq!(receipt["settlement"], "completed");
            let diagnostics = receipt["diagnostics"].as_array().unwrap();
            assert_eq!(diagnostics.len(), 1, "{receipt}");
            let diagnostic = &diagnostics[0];
            assert_eq!(diagnostic["code"], "E_TEST");
            assert_eq!(diagnostic["explanation"]["reason"], reason);
            let expected_line = ASSERTIONS
                .lines()
                .position(|line| line.starts_with(&format!("def {name}()")))
                .unwrap()
                + 1;
            assert_eq!(diagnostic["labels"][0]["line"], expected_line);
            assert_eq!(
                diagnostic["labels"][0]["source"],
                fixture.root.join("checks.rava").to_string_lossy().as_ref()
            );
            let facts = diagnostic["explanation"]["facts"].as_array().unwrap();
            let encoded = serde_json::to_string(diagnostic).unwrap();
            assert!(!encoded.contains("8675309"), "subject leaked: {encoded}");
            if private {
                assert!(!encoded.contains("hidden positive"), "{encoded}");
                assert!(!facts.iter().any(|f| f["value"]["kind"] == "rule_result"));
                assert!(
                    facts
                        .iter()
                        .any(|f| f["value"]["kind"] == "evidence_omitted"
                            && f["value"]["cause"] == "protected"),
                    "{encoded}"
                );
            } else if name != "bool fail" {
                let rule = facts
                    .iter()
                    .find(|f| f["value"]["kind"] == "rule_result")
                    .unwrap();
                assert_eq!(rule["value"]["name"], "Checks.positive");
                assert_eq!(rule["value"]["passed"], false);
                assert!(rava_source::identity::valid_digest(
                    rule["value"]["fingerprint"].as_str().unwrap()
                ));
            }
        }
    }
}

const STATE: &str = r#"domain Checks
## @rava 1
## @test
def first(using state of State) ret Bool requires [State] =
  let cell be call new cell(value: 0, using: state)
  let before be call read cell(from: cell)
  perform call write cell(to: cell, value: 41)
  return before is 0 and call read cell(from: cell) is 41
## @rava 1
## @test
def second(using state of State) ret Bool requires [State] =
  let cell be call new cell(value: 0, using: state)
  let before be call read cell(from: cell)
  perform call write cell(to: cell, value: 42)
  return before is 0 and call read cell(from: cell) is 42
## @rava 1
## @test
def pure() ret Bool =
  return true
"#;
const STATE_GRANT: &str = "[grants.state]\nkind='state'\nmaximum_cells=1\n";

#[test]
fn missing_grants_block_only_effectful_tests_and_list_runs_no_bodies() {
    let fixture = Fixture::new(STATE, STATE_GRANT, false);
    let listed = report(fixture.test(false, &["--list"]), "listed");
    assert_eq!(listed["discovered"].as_array().unwrap().len(), 3);
    assert!(listed["receipts"].as_array().unwrap().is_empty());
    for reference in [true, false] {
        let value = report(fixture.test(reference, &[]), "failed");
        assert_eq!(value["receipts"].as_array().unwrap().len(), 3);
        assert_eq!(named(&value, "pure")["status"], "passed");
        for name in ["first", "second"] {
            let receipt = named(&value, name);
            assert_eq!(receipt["status"], "blocked", "{receipt}");
            assert_eq!(receipt["assertion"], "not_observed");
            assert_eq!(receipt["settlement"], "completed");
            assert_eq!(receipt["duration_ms"], 0);
            assert_eq!(receipt["diagnostics"][0]["code"], "E_GRANT");
        }
    }
    assert_eq!(
        fixture
            .test(true, &["--grant", "using=state"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn each_selected_test_receives_fresh_state_with_a_one_cell_allowance() {
    let fixture = Fixture::new(STATE, STATE_GRANT, false);
    for reference in [true, false] {
        for name in ["first", "second", "first"] {
            let selected = format!("Checks.{name}");
            let value = report(
                fixture.test(reference, &["--entry", &selected, "--grant", "using=state"]),
                "passed",
            );
            assert_eq!(value["receipts"].as_array().unwrap().len(), 1);
            let receipt = named(&value, name);
            assert_eq!(receipt["assertion"], "passed");
            assert_eq!(receipt["settlement"], "completed");
            assert_eq!(receipt["diagnostics"], json!([]));
        }
    }
}

#[test]
fn arguments_remain_an_application_input_and_cannot_be_a_test_parameter() {
    let fixture = Fixture::new(
        "domain Checks\nimport Rava.Arguments as Args\n## @rava 1\n## @test\ndef unsupported(input of Args.Arguments) ret Bool =\n  return true\n## @rava 1\n## @test\ndef another valid() ret Bool =\n  return true\n",
        "[grants]",
        true,
    );
    for reference in [true, false] {
        let value = report(fixture.test(reference, &[]), "invalid");
        assert!(value["receipts"].as_array().unwrap().is_empty());
        assert!(!value["diagnostics"].as_array().unwrap().is_empty());
    }
}
