use std::process::Command;

#[test]
fn binary_help_and_version() {
    for flag in ["--help", "--version"] {
        let output = Command::new(env!("CARGO_BIN_EXE_rava"))
            .arg(flag)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("native AOT"));
        if flag == "--version" {
            assert!(text.starts_with(concat!("rava ", env!("CARGO_PKG_VERSION"), " ")));
        }
    }
    let readme = include_str!("../../../README.md");
    assert!(readme.contains("cargo xtask verify"));
    assert!(!readme.contains("upcoming LSP"));
}

#[test]
fn binary_usage_error_has_exit_two() {
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("unknown")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8(output.stderr).unwrap().contains("--help"));
}

#[cfg(unix)]
#[test]
fn non_utf8_arguments_report_usage() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg(OsString::from_vec(vec![0xff]))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn variant_explanations_include_nominal_cases_and_payload_types() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/native/variant-lookup.rava");
    let output = Command::new(env!("CARGO_BIN_EXE_rava"))
        .arg("explain")
        .arg(path)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let explanation: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(explanation["profile"], "M06-04-tasks");
    assert_eq!(explanation["variants"][0]["name"], "Lookup");
    assert_eq!(explanation["variants"][0]["cases"][0]["name"], "Found");
    assert_eq!(
        explanation["variants"][0]["cases"][0]["payload"],
        "Customer"
    );
    assert!(explanation["variants"][0]["cases"][1]["payload"].is_null());
    assert_eq!(explanation["variants"][0]["cases"][2]["payload"], "String");
    assert_eq!(explanation["records"][0]["name"], "Customer");
}
