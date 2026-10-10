use rava_source::{SourceLimit, SourceStore};

#[test]
fn split_blocks_preserve_loop_phi_edges_values_and_native_execution() {
    let mut text = String::from("def main() ret Int =\n  return repeat with state be 0\n");
    for i in 0..400 {
        text.push_str(&format!("    let value{i} be state plus {i}\n"));
    }
    text.push_str("    when state\n      is 3 then\n        finish with value399\n      otherwise\n        next with state plus 1\n");
    let source = SourceStore::default()
        .add("large-block.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let ir = rava_codegen::emit(&program).unwrap();
    assert!(ir.contains("_part"));
    let reference = rava_reference::execute(&program, Default::default()).unwrap();
    assert_eq!(reference.output, "402\n");
    let temporary = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let executable = temporary.path().join("native");
    let test = std::env::current_exe().unwrap();
    rava_codegen::build(
        &program,
        &executable,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: test
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("librava_runtime.a"),
        },
    )
    .unwrap();
    let output = std::process::Command::new(executable).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, reference.output.as_bytes());
}
