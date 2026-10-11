use std::{
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Source {
    root: PathBuf,
    path: PathBuf,
}
impl Source {
    fn new(text: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rava-reference-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("input.rava");
        std::fs::write(&path, text).unwrap();
        Self { root, path }
    }
    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rava"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RAVA_") {
                command.env_remove(key);
            }
        }
        command.arg("reference").arg(&self.path);
        command
    }
}
impl Drop for Source {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
fn json_error(output: Output, code: &str, status: i32) -> serde_json::Value {
    assert_eq!(
        output.status.code(),
        Some(status),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(value["success"], false);
    assert_eq!(value["profile"], "M06-04-tasks");
    assert_eq!(value["diagnostics"][0]["code"], code);
    value
}
#[test]
fn reference_command_uses_checked_core_without_native_tools() {
    let source = Source::new("def main() ret Int =\n  return 6 times 7\n");
    let output = source
        .command()
        .env("RAVA_CLANG", "/missing/clang")
        .env("RAVA_RUNTIME_LIB", "/missing/runtime.a")
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"42\n");
    assert!(output.stderr.is_empty());
}
#[test]
fn reference_json_returns_output_and_execution_statistics() {
    let source = Source::new("def main() ret Option of Int =\n  return present with 42\n");
    let output = source.command().arg("--json").output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["output"], "present(42)\n");
    assert_eq!(value["engine"], "reference");
    assert_eq!(value["profile"], "M06-04-tasks");
    assert!(value["statistics"]["instructions"].as_u64().unwrap() > 0);
    assert_eq!(value["statistics"]["maximum_call_frames"], 1);
}
#[test]
fn canonical_higher_order_and_generic_programs_run_in_reference_mode() {
    for (filename, expected) in [
        ("05-higher-order-search.rava", "present(14)\n"),
        ("06-recursive-tree.rava", "7\n"),
        ("13-closure-subject.rava", "12\n"),
    ] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/spec/v0.1/examples")
            .join(filename);
        let source = Source::new(&std::fs::read_to_string(path).unwrap());
        let output = source.command().output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, expected.as_bytes());
    }
}
#[test]
fn malformed_reference_limits_produce_configuration_diagnostics() {
    let source = Source::new("def main() ret Int =\n  return 42\n");
    for name in [
        "RAVA_MAX_VALUES",
        "RAVA_MAX_FRAMES",
        "RAVA_MAX_BITS",
        "RAVA_MAX_STEPS",
        "RAVA_MAX_HEAP_BYTES",
        "RAVA_REFERENCE_MAX_INSTRUCTIONS",
        "RAVA_REFERENCE_MAX_REGISTERS",
    ] {
        for value in ["0", "-1", "letters", "18446744073709551616"] {
            let diagnostic = json_error(
                source
                    .command()
                    .arg("--json")
                    .env(name, value)
                    .output()
                    .unwrap(),
                "E_CONFIG",
                2,
            );
            assert!(
                diagnostic["diagnostics"][0]["message"]
                    .as_str()
                    .unwrap()
                    .contains(name)
            );
        }
    }
}
#[cfg(unix)]
#[test]
fn non_unicode_reference_limits_are_reported() {
    use std::os::unix::ffi::OsStringExt;
    let source = Source::new("def main() ret Int =\n  return 42\n");
    json_error(
        source
            .command()
            .arg("--json")
            .env("RAVA_MAX_STEPS", std::ffi::OsString::from_vec(vec![0xff]))
            .output()
            .unwrap(),
        "E_CONFIG",
        2,
    );
}
#[test]
fn reference_instruction_limit_reports_source_location() {
    let source = Source::new("def main() ret Int =\n  return call main()\n");
    let value = json_error(
        source
            .command()
            .arg("--json")
            .env("RAVA_REFERENCE_MAX_INSTRUCTIONS", "20")
            .output()
            .unwrap(),
        "E_LIMIT",
        70,
    );
    assert!(
        value["diagnostics"][0]["labels"][0]["line"]
            .as_u64()
            .unwrap()
            >= 1
    );
}
#[test]
fn reference_runtime_limit_preserves_structured_diagnostics() {
    let source = Source::new("def main() ret Int =\n  return 42\n");
    let value = json_error(
        source
            .command()
            .arg("--json")
            .env("RAVA_MAX_BITS", "4")
            .output()
            .unwrap(),
        "E_RUNTIME",
        70,
    );
    assert!(
        value["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("limit")
    );
}
#[test]
fn reference_source_errors_use_the_shared_static_diagnostics() {
    let source = Source::new("def main() ret Int =\n  return true\n");
    let value = json_error(
        source.command().arg("--json").output().unwrap(),
        "E_TYPE",
        1,
    );
    assert_eq!(value["diagnostics"][0]["labels"][0]["line"], 2);
}
#[test]
fn reference_requires_an_entry_point() {
    let source = Source::new("def calculate() ret Int =\n  return 42\n");
    json_error(
        source.command().arg("--json").output().unwrap(),
        "E_ENTRY",
        2,
    );
}
#[test]
fn reference_accepts_literal_dash_paths_and_rejects_build_options() {
    use rava_cli::{Command as Parsed, parse_args};
    let parse = |args: &[&str]| parse_args(args.iter().map(std::ffi::OsString::from));
    assert_eq!(
        parse(&["reference", "--json", "--", "-example.rava"]).unwrap(),
        Parsed::Reference {
            file: PathBuf::from("-example.rava"),
            json: true,
            launch: Default::default(),
        }
    );
    for args in [
        vec!["reference"],
        vec!["reference", "file", "-o", "output"],
        vec!["reference", "file", "--json", "--json"],
    ] {
        assert!(parse(&args).is_err());
    }
}
#[test]
fn explanations_publish_functional_roles_and_display_types() {
    let source = Source::new(
        "def main() ret List of (Option of Int) =\n  return [present with 42, absent]\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("explain")
        .arg(&source.path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let types = value["types"].as_array().unwrap();
    assert!(types.iter().any(|t| t["role"] == "List"));
    assert!(types.iter().any(|t| t["role"] == "Option"));
    assert!(
        types
            .iter()
            .any(|t| t["type"].as_str().unwrap().contains("Option"))
    );
}
