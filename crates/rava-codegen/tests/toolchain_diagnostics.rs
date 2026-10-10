#![cfg(unix)]
use rava_codegen::{TemporaryDirectory, Toolchain};
use rava_source::{
    SourceLimit, SourceStore,
    diagnostic::{FactValue, Reason},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path};
fn compile(text: &str) -> rava_core::VerifiedProgram {
    let source = SourceStore::default()
        .add("program.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    rava_compiler::compile(&source).unwrap()
}
fn program() -> rava_core::VerifiedProgram {
    compile("def main() ret Int =\n  return 42\n")
}
fn fake(directory: &Path, script: &str) -> Toolchain {
    let clang = directory.join("fake clang");
    fs::write(&clang, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&clang, fs::Permissions::from_mode(0o700)).unwrap();
    let runtime = directory.join("librava_runtime.a");
    fs::write(&runtime, "fixture").unwrap();
    Toolchain {
        clang: clang.into_os_string(),
        runtime,
    }
}
fn fact(d: &rava_source::Diagnostic) -> &FactValue {
    let explanation = d.explanation.as_ref().unwrap();
    explanation.validate().unwrap();
    assert_eq!(explanation.reason, Reason::BackendTool);
    &explanation
        .facts
        .iter()
        .find(|f| matches!(f.value, FactValue::Process { .. }))
        .unwrap()
        .value
}
#[test]
fn missing_executable_and_nonzero_exit_are_different_process_facts() {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let mut toolchain = fake(dir.path(), "exit 23");
    let error = rava_codegen::build(&program(), &dir.path().join("out"), &toolchain).unwrap_err();
    let d = error.diagnostic();
    assert!(
        matches!(fact(&d), FactValue::Process { launched: true, exit_code: Some(23), failure, stage, .. } if failure == "exit" && stage == "compile native code")
    );
    assert!(!dir.path().join("out").exists());
    toolchain.clang = dir.path().join("missing compiler").into_os_string();
    let d = rava_codegen::build(&program(), &dir.path().join("out"), &toolchain)
        .unwrap_err()
        .diagnostic();
    assert!(
        matches!(fact(&d), FactValue::Process { launched: false, exit_code: None, failure, .. } if failure == "start")
    );
}
#[test]
fn linker_failure_preserves_stage_and_status() {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let toolchain = fake(
        dir.path(),
        "for arg in \"$@\"; do if [ \"$arg\" = -c ]; then exit 0; fi; done\nprintf 'link fixture failed\\n' >&2\nexit 19",
    );
    let d = rava_codegen::build(&program(), &dir.path().join("out"), &toolchain)
        .unwrap_err()
        .diagnostic();
    assert!(
        matches!(fact(&d), FactValue::Process { stage, exit_code: Some(19), .. } if stage == "link native executable")
    );
    assert!(d.notes.iter().any(|s| s.contains("RAVA_RUNTIME_LIB")));
}
#[test]
fn large_foreign_output_is_drained_bounded_and_escaped_in_plain_reports() {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let script = "printf '\\033[31mforeign failure\\033[0m\\n' >&2\ni=0\nwhile [ \"$i\" -lt 5000 ]; do printf 'detail detail detail detail detail\\n' >&2; i=$((i + 1)); done\nexit 9";
    let toolchain = fake(dir.path(), script);
    let d = rava_codegen::build(&program(), &dir.path().join("out"), &toolchain)
        .unwrap_err()
        .diagnostic();
    assert!(matches!(
        fact(&d),
        FactValue::Process {
            detail_truncated: true,
            exit_code: Some(9),
            ..
        }
    ));
    let e = d.explanation.as_ref().unwrap();
    assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::External { detail, .. } if detail.chars().count() <= rava_diagnostics::MAX_FIELD)));
    let plain = rava_diagnostics::human(&d, &rava_diagnostics::Sources::default(), false);
    assert!(
        plain.contains("Tool output:\n\n    \\u{1b}[31mforeign failure"),
        "{plain}"
    );
    assert!(!plain.contains('\x1b'));
    assert!(plain.len() < 2000);
    assert!(fs::read_dir(dir.path()).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".rava-build-")
    }));
}
#[test]
fn signal_is_reported_without_fabricating_an_exit_code() {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let toolchain = fake(dir.path(), "kill -TERM $$");
    let d = rava_codegen::build(&program(), &dir.path().join("out"), &toolchain)
        .unwrap_err()
        .diagnostic();
    assert!(matches!(
        fact(&d),
        FactValue::Process {
            exit_code: None,
            signal: Some(15),
            ..
        }
    ));
}
#[test]
fn existing_outputs_are_preserved_with_the_affected_path() {
    let dir = TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let out = dir.path().join("keep me");
    fs::write(&out, "original").unwrap();
    let toolchain = fake(dir.path(), "exit 99");
    let d = rava_codegen::build(&program(), &out, &toolchain)
        .unwrap_err()
        .diagnostic();
    let e = d.explanation.as_ref().unwrap();
    e.validate().unwrap();
    assert_eq!(e.reason, Reason::BackendOutput);
    assert!(e.facts.iter().any(
        |f| matches!(&f.value, FactValue::Source { name, .. } if name == &out.display().to_string())
    ));
    assert_eq!(fs::read_to_string(out).unwrap(), "original");
}
#[test]
fn native_and_reference_entry_contracts_share_evidence_and_parameter_spans() {
    for code in [
        "def helper() ret Int =\n  return 1\n",
        "def main(amount of Int) ret Int =\n  return amount\n",
    ] {
        let p = compile(code);
        let native = rava_codegen::emit(&p).unwrap_err().diagnostic();
        let reference = rava_reference::execute(&p, rava_reference::Config::default())
            .unwrap_err()
            .diagnostic(&p);
        assert_eq!(native, reference);
        native.explanation.as_ref().unwrap().validate().unwrap();
        if code.contains("amount") {
            assert_eq!(
                p.source(native.labels[0].span)
                    .unwrap()
                    .slice(native.labels[0].span)
                    .unwrap(),
                "amount"
            );
        }
    }
}
