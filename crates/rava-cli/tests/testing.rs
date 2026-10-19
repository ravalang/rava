use serde_json::Value;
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
    fn new(source: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-tests-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let bundle = root.join("standard");
        rava_stdlib::write_payload(&bundle).unwrap();
        fs::write(root.join("checks.rava"), source).unwrap();
        Self { root, bundle }
    }
    fn command(&self, action: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .arg(action)
            .arg(self.root.join("checks.rava"))
            .env("RAVA_STANDARD_LIBRARY", &self.bundle);
        command
    }
    fn test(&self, reference: bool, extra: &[&str]) -> Output {
        let mut command = self.command("test");
        command.arg("--json").args(extra);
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
fn report(output: &Output, status: &str) -> Value {
    let value: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert_eq!(value["schema"], "rava.test-report");
    assert_eq!(value["status"], status, "{value}");
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    value
}
const TWO: &str = "domain Checks\n## @rava 1\n## @test\ndef succeeds() ret Bool =\n  return 6 times 7 is 42\n## @rava 1\n## @test\ndef fails() ret Bool =\n  return false\n";

#[test]
fn annotated_test_discovery_is_sorted_and_execution_uses_typed_assertions() {
    let fixture = Fixture::new(TWO);
    let listed = report(&fixture.test(false, &["--list"]), "listed");
    assert_eq!(listed["discovered"].as_array().unwrap().len(), 2);
    assert_eq!(
        listed["discovered"][0]["symbol"]["key"]["name"],
        serde_json::json!(["fails"])
    );
    assert!(listed["receipts"].as_array().unwrap().is_empty());
    for reference in [true, false] {
        let output = fixture.test(reference, &[]);
        assert_eq!(output.status.code(), Some(1));
        let result = report(&output, "failed");
        assert_eq!(result["receipts"].as_array().unwrap().len(), 2);
        assert_eq!(result["receipts"][0]["assertion"], "failed");
        assert_eq!(result["receipts"][0]["status"], "failed");
        assert_eq!(result["receipts"][0]["settlement"], "completed");
        assert_eq!(
            result["receipts"][0]["diagnostics"][0]["explanation"]["reason"],
            "test.assertion_false"
        );
        assert_eq!(
            result["receipts"][0]["diagnostics"][0]["labels"][0]["line"],
            8
        );
        assert_eq!(result["receipts"][1]["status"], "passed");
        assert!(
            result["receipts"][1]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
#[test]
fn selection_errors_and_empty_suites_never_execute_or_pass() {
    let empty = Fixture::new("def main() ret Int =\n  return 42\n");
    for options in [&[][..], &["--list"][..]] {
        let output = empty.test(false, options);
        assert_eq!(output.status.code(), Some(1));
        let result = report(&output, "no_tests");
        assert!(result["receipts"].as_array().unwrap().is_empty());
    }
    let fixture = Fixture::new(TWO);
    let invalid = report(
        &fixture.test(true, &["--entry", "Checks.missing"]),
        "invalid",
    );
    assert!(invalid["receipts"].as_array().unwrap().is_empty());
    let output = fixture.test(true, &["--entry", "Checks.succeeds"]);
    assert!(output.status.success());
    assert_eq!(
        report(&output, "passed")["receipts"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let invalid = Fixture::new("## @rava 1\n## @test\ndef wrong() ret Int =\n  return 42\n");
    assert!(
        report(&invalid.test(true, &[]), "invalid")["receipts"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn explicit_deadline_starts_after_reference_and_native_preparation() {
    let fixture = Fixture::new(
        "domain Checks\n## @rava 1\n## @test\ndef forever() ret Bool =\n  return call forever()\n",
    );
    for reference in [true, false] {
        let result = report(&fixture.test(reference, &["--timeout-ms", "10"]), "failed");
        assert_eq!(result["receipts"][0]["status"], "interrupted", "{result}");
        assert_eq!(result["receipts"][0]["assertion"], "not_observed");
        assert!(result["receipts"][0]["duration_ms"].as_u64().unwrap() >= 10);
    }
}
#[test]
fn documentation_checks_examples_without_execution_and_tests_map_original_comment_bytes() {
    let fixture = Fixture::new(
        "domain Examples\n## @rava 1\n## A documented answer.\n## @example result test\n## ```rava\n## domain Example\n## def main() ret Bool =\n##   return false\n## ```\npublic def answer() ret Int =\n  return 42\n",
    );
    let doc = fixture.command("doc").arg("--json").output().unwrap();
    assert!(
        doc.status.success(),
        "{}",
        String::from_utf8_lossy(&doc.stderr)
    );
    let public: Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert!(public["tests"].is_null());
    for reference in [true, false] {
        let result = report(&fixture.test(reference, &["--doc"]), "failed");
        assert_eq!(result["examples"][0]["status"], "checked");
        assert_eq!(result["receipts"][0]["status"], "failed", "{result}");
        let location = &result["receipts"][0]["diagnostics"][0]["labels"][0];
        assert_eq!(
            location["source"],
            fixture.root.join("checks.rava").to_string_lossy().as_ref()
        );
        assert!((4..=9).contains(&location["line"].as_u64().unwrap()));
    }
}
#[test]
fn metadata_explanation_uses_local_view_and_keeps_ordinary_explain_compatible() {
    let fixture = Fixture::new(TWO);
    let result = fixture
        .command("explain")
        .args(["--json", "--metadata"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let value: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(
        value["tooling_metadata"]["tests"].as_array().unwrap().len(),
        2
    );
    let ordinary = fixture.command("explain").arg("--json").output().unwrap();
    assert!(ordinary.status.success());
    let ordinary: Value = serde_json::from_slice(&ordinary.stdout).unwrap();
    assert!(ordinary.get("functions").is_some());
    assert!(ordinary.get("tests").is_none());
}
#[test]
fn hidden_worker_rejects_unpaired_invocation_without_creating_runtime_output() {
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("__rava_test_worker_v1")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

/// A file named without its folder is tested from the current folder on both engines.
#[test]
fn a_file_named_without_its_folder_is_tested_from_the_current_folder() {
    let fixture = Fixture::new(TWO);
    for reference in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") && key != "RAVA_RUNTIME_LIB" {
                command.env_remove(key);
            }
        }
        command
            .args(["test", "checks.rava", "--json"])
            .current_dir(&fixture.root)
            .env("RAVA_STANDARD_LIBRARY", &fixture.bundle);
        if reference {
            command.arg("--reference");
        }
        let output = command.output().unwrap();
        let result = report(&output, "failed");
        assert_eq!(
            result["receipts"].as_array().unwrap().len(),
            2,
            "{reference}"
        );
        assert_eq!(result["receipts"][1]["status"], "passed", "{reference}");
    }
}
