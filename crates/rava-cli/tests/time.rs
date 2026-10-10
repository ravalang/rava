#![cfg(unix)]
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;
use std::{fs, process::Command};
#[test]
fn time_values_agree_between_reference_and_native() {
    let f = strings::Fixture::new();
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "../../rava-compiler/tests/fixtures/standard-time.json"
    ))
    .unwrap();
    for result in f.both(v["source"].as_str().unwrap(), Default::default(), &[]) {
        assert_eq!(result.unwrap(), v["output"].as_str().unwrap());
    }
}
#[test]
fn time_waits_and_schedules_run_with_explicit_clock_on_both_engines() {
    let root = std::env::temp_dir().join(format!("rava-time-host-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let library = root.join("stdlib");
    rava_stdlib::write_payload(&library).unwrap();
    let source = root.join("time.rava");
    fs::write(
        &source,
        include_str!("../../rava-compiler/tests/fixtures/standard-time-host.rava"),
    )
    .unwrap();
    let manifest = root.join("rava.toml");
    fs::write(&manifest,"[project]\nname='time-check'\nlanguage='0.0.2'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[standard]\nmodules=['Rava.Time','Rava.IO']\n[modules]\nTimeHost='time.rava'\n[grants.clock]\nkind='clock'\n").unwrap();
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let compiler = env!("CARGO_BIN_EXE_rava");
    let executable = root.join("time");
    let configure = |cmd: &mut Command| {
        cmd.env_remove("RAVA_STANDARD_LIBRARY")
            .env("RAVA_STANDARD_LIBRARY", &library)
            .env("RAVA_RUNTIME_LIB", profile.join("librava_runtime.a"));
    };
    let mut reference = Command::new(compiler);
    configure(&mut reference);
    let out = reference
        .arg("reference")
        .arg("--manifest")
        .arg(&manifest)
        .args(["--grant", "using=clock"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"true\n");
    let mut build = Command::new(compiler);
    configure(&mut build);
    let out = build
        .arg("build")
        .arg("--manifest")
        .arg(&manifest)
        .arg("-o")
        .arg(&executable)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    fs::remove_dir_all(&library).unwrap();
    fs::remove_file(&source).unwrap();
    let out = Command::new(&executable)
        .arg("--manifest")
        .arg(&manifest)
        .args(["--grant", "using=clock"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.stdout, b"true\n");
    fs::remove_dir_all(&root).unwrap();
}
