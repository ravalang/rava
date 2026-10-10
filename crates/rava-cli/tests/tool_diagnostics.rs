use serde_json::Value;
use std::process::{Command, Stdio};
fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_rava"))
}
#[test]
fn usage_reasons_cover_option_relationships_and_keep_requested_style() {
    for (args, reason) in [
        (vec!["unknown"], "tools.usage_command"),
        (vec!["check", "x", "--unknown"], "tools.usage_option"),
        (
            vec!["check", "x", "--json", "--json"],
            "tools.usage_duplicate",
        ),
        (vec!["run", "--manifest"], "tools.usage_value"),
        (vec!["check", "x", "--stdout"], "tools.usage_relationship"),
        (vec!["check"], "tools.usage_input"),
    ] {
        let output = binary()
            .arg(args[0])
            .args(["--json", "--color=always"])
            .args(&args[1..])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let data: Value = serde_json::from_slice(&output.stderr).unwrap();
        // --json is also an option: duplicate tests already carry it.
        assert_eq!(
            data["diagnostics"][0]["explanation"]["reason"], reason,
            "{args:?}: {data}"
        );
        assert!(!output.stderr.contains(&27));
    }
    let output = binary()
        .args(["unknown", "--color=always"])
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(output.stderr.windows(4).any(|s| s == b"\x1b[1m"));
    let plain = binary()
        .args(["unknown", "--color=never"])
        .output()
        .unwrap();
    assert!(!plain.stderr.contains(&27));
}
#[cfg(unix)]
#[test]
fn failed_standard_output_reports_json_and_exit_74_for_every_early_success_path() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/native");
    let source = root.join("variant-lookup.rava");
    for args in [
        vec!["primitives"],
        vec!["parse", source.to_str().unwrap()],
        vec!["check", source.to_str().unwrap()],
    ] {
        let (receiver, writer) = std::os::unix::net::UnixStream::pair().unwrap();
        drop(receiver);
        let writer: std::os::fd::OwnedFd = writer.into();
        let output = binary()
            .args(args)
            .arg("--json")
            .stdout(Stdio::from(writer))
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(74),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let data: Value = serde_json::from_slice(&output.stderr).unwrap();
        let d = &data["diagnostics"][0];
        assert_eq!(d["code"], "E_OUTPUT");
        assert_eq!(d["explanation"]["reason"], "tools.output_failure");
        assert!(
            d["explanation"]["facts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["value"]["kind"] == "output" && f["value"]["written_bytes"] == 0)
        );
    }
}
#[test]
fn reference_configuration_has_the_shared_setting_evidence() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/native/variant-lookup.rava");
    let output = binary()
        .arg("reference")
        .arg(path)
        .arg("--json")
        .env("RAVA_MAX_BITS", "0")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let data: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(
        data["diagnostics"][0]["explanation"]["reason"],
        "tools.configuration_number"
    );
    assert!(
        data["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("RAVA_MAX_BITS")
    );
}

#[cfg(unix)]
#[test]
fn cleanup_warnings_and_build_failure_use_the_same_json_report_framing() {
    use std::{fs, os::unix::fs::PermissionsExt};
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let fixture = Fixture(std::env::temp_dir().join(format!(
            "rava-cleanup-evidence-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    fs::create_dir(&fixture.0).unwrap();
    let source = fixture.0.join("main.rava");
    let clang = fixture.0.join("clang-fixture");
    let archive = fixture.0.join("runtime.a");
    let target = fixture.0.join("program");
    fs::write(&source, "def main() ret Int =\n  return 42\n").unwrap();
    fs::write(&archive, b"").unwrap();
    fs::write(
        &clang,
        r#"#!/bin/sh
for arg do
  case "$arg" in
    */module.ll)
      dir=${arg%/*}
      rm "$arg" || exit 90
      rmdir "$dir" || exit 91
      : > "$dir"
      exit 7
      ;;
  esac
done
exit 92
"#,
    )
    .unwrap();
    fs::set_permissions(&clang, fs::Permissions::from_mode(0o700)).unwrap();
    let output = binary()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&target)
        .args(["--json", "--color=always"])
        .env("RAVA_CLANG", &clang)
        .env("RAVA_RUNTIME_LIB", &archive)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!target.exists());
    assert!(!output.stderr.contains(&27));
    let reports: Vec<Value> = String::from_utf8(output.stderr)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(reports.len(), 2, "{reports:?}");
    for report in &reports {
        assert_eq!(report["profile"], "M06-04-tasks");
        assert!(report["success"].is_boolean());
    }
    assert!(reports.iter().any(|r| r["success"] == true
        && r["diagnostics"][0]["explanation"]["reason"] == "tools.cleanup_failure"));
    assert!(reports.iter().any(|r| r["success"] == false
        && r["diagnostics"][0]["explanation"]["reason"] == "backend.tool_failure"));
}
