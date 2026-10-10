#![cfg(unix)]
use rava_codegen::{TemporaryDirectory, Toolchain};
use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

fn fixture(script: &str) -> (TemporaryDirectory, Toolchain, rava_core::VerifiedProgram) {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let clang = dir.path().join("clang");
    fs::write(&clang, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&clang, fs::Permissions::from_mode(0o700)).unwrap();
    let runtime = dir.path().join("runtime.a");
    fs::write(&runtime, b"fixture").unwrap();
    let source = SourceStore::default()
        .add(
            "test.rava",
            b"def main() ret Bool =\n  return true\n",
            SourceLimit::default(),
        )
        .unwrap();
    (
        dir,
        Toolchain {
            clang: clang.into_os_string(),
            runtime,
        },
        rava_compiler::compile(&source).unwrap(),
    )
}
#[test]
fn cancelled_preparation_never_starts_the_tool_or_publishes_an_artifact() {
    let (dir, toolchain, program) = fixture("touch \"$0.started\"\nexit 0");
    let error = rava_codegen::build_test(
        &program,
        &dir.path().join("out"),
        &toolchain,
        &"a".repeat(64),
        &AtomicBool::new(true),
    )
    .unwrap_err();
    let diagnostic = error.diagnostic();
    let explanation = diagnostic.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert_eq!(explanation.reason, Reason::TestInterrupted);
    assert!(!dir.path().join("clang.started").exists());
    assert!(!dir.path().join("out").exists());
}
#[test]
fn cancellation_settles_a_running_compiler_and_removes_staging_files() {
    // The shell can exit before its sleep child, so repeat the real process
    // race and require the final settlement to have no transient fault.
    for _ in 0..24 {
        let (dir, toolchain, program) =
            fixture("trap '' TERM\ntouch \"$0.started\"\nwhile :; do sleep 1; done");
        let started = dir.path().join("clang.started");
        let cancellation = Arc::new(AtomicBool::new(false));
        let flag = cancellation.clone();
        let owner = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !started.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            let observed = started.exists();
            flag.store(true, Ordering::Release);
            observed
        });
        let error = rava_codegen::build_test(
            &program,
            &dir.path().join("out"),
            &toolchain,
            &"b".repeat(64),
            &cancellation,
        )
        .unwrap_err();
        assert!(owner.join().unwrap(), "compiler did not start");
        let diagnostic = error.diagnostic();
        let explanation = diagnostic.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert_eq!(explanation.reason, Reason::TestInterrupted);
        assert!(explanation.facts.iter().any(|fact| matches!(
            fact.value,
            FactValue::Process {
                launched: true,
                signal: Some(9),
                exit_code: None,
                ..
            }
        )));
        assert!(!dir.path().join("out").exists());
        assert!(diagnostic.notes.is_empty(), "{:?}", diagnostic.notes);
        assert!(fs::read_dir(dir.path()).unwrap().all(|p| {
            !p.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".rava-build-")
        }));
    }
}
#[test]
fn preparation_failure_retains_real_exit_and_signal_without_inventing_status() {
    for (script, code, signal) in [
        ("exit 23", Some(23), None),
        ("kill -TERM $$", None, Some(15)),
    ] {
        let (dir, toolchain, program) = fixture(script);
        let error = rava_codegen::build_test(
            &program,
            &dir.path().join("out"),
            &toolchain,
            &"c".repeat(64),
            &AtomicBool::new(false),
        )
        .unwrap_err();
        let diagnostic = error.diagnostic();
        let explanation = diagnostic.explanation.as_ref().unwrap();
        explanation.validate().unwrap();
        assert_eq!(explanation.reason, Reason::BackendTool);
        assert!(explanation.facts.iter().any(|fact| matches!(fact.value, FactValue::Process { launched: true, exit_code, signal: actual, .. } if exit_code==code && actual==signal)));
        assert!(!dir.path().join("out").exists());
    }
}
