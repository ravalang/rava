use rava_source::{SourceLimit, SourceStore};

const TOKEN: &str = "closed type Token has\n  rank of Int\n  and serial of Int\n  supports order using function token key\ndef token key(from token of Token) ret Int =\n  return token.rank\n";

#[test]
fn default_arguments_match_in_both_engines() {
    engines(
        include_str!("../../rava-compiler/tests/fixtures/concepts/default-arguments.rava"),
        &format!("[{}]\n", ["true"; 9].join(", ")),
        65536,
    );
}

#[test]
fn literal_strings_match_in_both_engines() {
    engines(
        "def main() ret String =\n  return literal\"\"\"\n    Olá 🌱 ${missing}\n    $$5\n    \"\"\"\n",
        "Olá 🌱 ${missing}\n$$5\n",
        65536,
    );
}

#[test]
fn joined_text_matches_in_both_engines() {
    engines(
        include_str!("../../rava-compiler/tests/fixtures/concepts/text-joining.rava"),
        "perfect(true)\n",
        262144,
    );
}

#[test]
fn joined_markup_matches_in_both_engines() {
    engines(
        include_str!("../../rava-compiler/tests/fixtures/concepts/markup-joining.rava"),
        "true\n",
        524288,
    );
}

fn engines(text: &str, expected: &str, heap_bytes: usize) {
    let source = SourceStore::default()
        .add("concepts.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program =
        rava_compiler::compile(&source).unwrap_or_else(|errors| panic!("{text}\n{errors:#?}"));
    assert!(program.concepts().is_some());
    let config = rava_reference::Config {
        heap_bytes,
        ..Default::default()
    };
    assert_eq!(
        rava_reference::execute(&program, config).unwrap().output,
        expected
    );
    let heap = heap_bytes.to_string();
    let output = native_output(&program, &[("RAVA_MAX_HEAP_BYTES", &heap)]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

fn native_output(
    program: &rava_core::VerifiedProgram,
    environment: &[(&str, &str)],
) -> std::process::Output {
    native_output_with_manifest(program, environment, None)
}

fn native_output_with_manifest(
    program: &rava_core::VerifiedProgram,
    environment: &[(&str, &str)],
    manifest: Option<&str>,
) -> std::process::Output {
    let directory = rava_codegen::TemporaryDirectory::create(&std::env::temp_dir()).unwrap();
    let profile = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let executable = directory.path().join("concept-program");
    rava_codegen::build(
        program,
        &executable,
        &rava_codegen::Toolchain {
            clang: std::env::var_os("RAVA_CLANG").unwrap_or_else(|| "clang".into()),
            runtime: profile.join("librava_runtime.a"),
        },
    )
    .unwrap();
    let mut command = std::process::Command::new(executable);
    command.envs(environment.iter().copied());
    if let Some(text) = manifest {
        let path = directory.path().join("rava.toml");
        std::fs::write(&path, text).unwrap();
        command
            .arg("--manifest")
            .arg(path)
            .args(["--grant", "using=workers"]);
    }
    command.output().unwrap()
}

#[test]
fn native_selected_comparison_composes_through_nested_values() {
    engines(
        &format!(
            "{TOKEN}type Box has\n  token of Token\ntype Choice is either\n  Some with Box\n  or Empty\ndef main() ret Bool =\n  let a be Token {{rank: 1, serial: 10}}\n  let b be Token {{rank: 1, serial: 20}}\n  let c be Token {{rank: 2, serial: 0}}\n  let first be Choice.Some with Box {{token: a}}\n  let second be Choice.Some with Box {{token: b}}\n  return a is b and a is not c and a < c and a <= b and c > b and b >= a and [first, first] is [second, second]\n"
        ),
        "true\n",
        65536,
    );
}

#[test]
fn native_selected_collections_preserve_stability_and_replacement() {
    engines(
        &format!(
            "{TOKEN}def main() ret List of Int =\n  let a be Token {{rank: 2, serial: 1}}\n  let b be Token {{rank: 1, serial: 2}}\n  let c be Token {{rank: 2, serial: 3}}\n  let d be Token {{rank: 1, serial: 4}}\n  let sorted be from [a, b, c, d] as token\n    then sort by token ascending\n    then transform each to token.serial as serial\n  let unique be from call ordered values(in: call unique values(in: [a, b, c])) as token\n    then transform each to token.serial as serial\n  let dictionary be a dictionary of Token to Int with {{a: 10, b: 20, c: 30}}\n  let values be from call ordered entries(in: dictionary) as entry\n    then transform each to entry.right as amount\n  return call concatenate lists(left: sorted, right: call concatenate lists(left: unique, right: values))\n"
        ),
        "[2, 4, 1, 3, 2, 1, 20, 30]\n",
        131072,
    );
}

#[test]
fn native_selected_string_keys_keep_operand_and_result_roots_in_long_loops() {
    let padding = "a".repeat(256);
    let source = format!(
        "closed type Label has\n  name of String\n  and serial of Int\n  supports equality using function label key\ndef label key(from label of Label) ret String =\n  let padded be call concatenate(left: \"{padding}\", right: label.name)\n  return call concatenate(left: padded, right: padded)\ndef main() ret Bool =\n  let left be Label {{name: \"same\", serial: 1}}\n  let right be Label {{name: \"same\", serial: 2}}\n  return repeat with remaining be 2000\n    when remaining\n      is 0 then\n        finish with true\n      otherwise\n        when left is right\n          is false then\n            finish with false\n          is true then\n            next with remaining minus 1\n"
    );
    engines(&source, "true\n", 32768);
}

#[test]
fn shared_complete_collection_and_generic_programs_match_in_both_engines() {
    for (source, expected) in [
        (
            include_str!("../../rava-compiler/tests/fixtures/concepts/collections.rava"),
            format!("[{}]\n", vec!["true"; 20].join(", ")),
        ),
        (
            include_str!("../../rava-compiler/tests/fixtures/concepts/generic-recursion.rava"),
            "true\n".into(),
        ),
        (
            include_str!("../../rava-compiler/tests/fixtures/concepts/validated-storage.rava"),
            "true\n".into(),
        ),
        (
            include_str!("../../rava-compiler/tests/fixtures/concepts/operand-order.rava"),
            "true\n".into(),
        ),
    ] {
        engines(source, &expected, 1024 * 1024);
    }
}

#[test]
fn immutable_concept_and_closure_capture_transfer_in_both_engines() {
    let text = include_str!("../../rava-compiler/tests/fixtures/concepts/immutable-transfer.rava");
    let source = SourceStore::default()
        .add("transfer.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let reference = rava_reference::execute_with_requests(
        &program,
        Default::default(),
        vec![rava_host::Request {
            file_policy: None,
            provider: None,
            name: "workers".into(),
            kind: rava_host::Kind::TaskAuthority,
            root: None,
            maximum: 1,
            persistence: rava_host::Persistence::Accepted,
        }],
    )
    .unwrap();
    assert_eq!(reference.output, "42\n");
    let native = native_output_with_manifest(
        &program,
        &[],
        Some("[grants.workers]\nkind='task'\nmaximum_tasks=1\n"),
    );
    assert!(
        native.status.success(),
        "{}",
        String::from_utf8_lossy(&native.stderr)
    );
    assert_eq!(native.stdout, reference.output.as_bytes());
}

#[test]
fn admitted_closure_construction_preserves_one_frame_tail_calls_and_captures() {
    let indirect = "def invoke(value of Int, using callback of Function(value of Int) ret (Int) requires []) ret Int =\n  return call callback(value: value)\ndef down(value of Int) ret Int =\n  return when value is 0 then 42 otherwise (call invoke(value: value-1, using: function down))\ndef main() ret Int =\n  return call down(value: 10000)\n";
    let captured = "def main() ret Int =\n  let seed be 35\n  let callback be function(value of Int) ret Int =\n    return seed plus value\n  return call callback(value: 7)\n";
    for text in [indirect, captured] {
        let source = SourceStore::default()
            .add("closure.rava", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let program = rava_compiler::compile(&source).unwrap();
        let mut config = rava_reference::Config {
            heap_bytes: 16384,
            ..Default::default()
        };
        config.runtime.frames = 1;
        config.runtime.values = 48;
        let result = rava_reference::execute(&program, config).unwrap();
        assert_eq!(result.output, "42\n");
        assert_eq!(result.statistics.maximum_call_frames, 1);
        assert_eq!(result.statistics.maximum_allocation_frames, 1);
        assert!(program.functions().iter().enumerate().any(|(i, _)| {
            program
                .closure_construction(rava_core::FunctionId(i))
                .is_some()
        }));
        assert!(
            program
                .closure_construction(program.entry().unwrap())
                .is_none()
        );
        let native = native_output(
            &program,
            &[
                ("RAVA_MAX_FRAMES", "1"),
                ("RAVA_MAX_VALUES", "48"),
                ("RAVA_MAX_HEAP_BYTES", "16384"),
            ],
        );
        assert!(
            native.status.success(),
            "{}",
            String::from_utf8_lossy(&native.stderr)
        );
        assert_eq!(native.stdout, b"42\n");
    }
}

#[test]
fn selected_key_failure_preserves_exact_source_and_stops_before_the_right_key() {
    let text = include_str!("../../rava-compiler/tests/fixtures/concepts/key-fault-order.rava");
    let source = SourceStore::default()
        .add("key-fault.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let mut config = rava_reference::Config {
        instructions: 1000,
        ..Default::default()
    };
    config.runtime.bits = 32;
    let error = rava_reference::execute(&program, config).unwrap_err();
    let reference = rava_diagnostics::diagnostic_json(
        &rava_diagnostics::Sources::new([source.as_ref()]),
        &error.diagnostic(&program),
    );
    let native = native_output(
        &program,
        &[
            ("RAVA_MAX_BITS", "32"),
            ("RAVA_MAX_STEPS", "1000"),
            ("RAVA_DIAGNOSTICS_FORMAT", "json"),
        ],
    );
    assert_eq!(native.status.code(), Some(70));
    let response: serde_json::Value = serde_json::from_slice(&native.stderr).unwrap();
    let actual = &response["diagnostics"][0];
    assert_eq!(actual["code"], "E_HOST_RUNTIME");
    assert_eq!(reference["code"], "E_RUNTIME");
    assert_eq!(actual["message"], reference["message"]);
    assert_eq!(
        actual["explanation"]["reason"],
        reference["explanation"]["reason"]
    );
    for field in ["start", "end", "line", "column"] {
        assert_eq!(
            actual["labels"][0][field], reference["labels"][0][field],
            "{field}: {actual}"
        );
    }
    assert!(
        actual["message"]
            .as_str()
            .unwrap()
            .contains("multiplication")
    );
}

#[test]
fn native_same_handle_comparison_still_calls_the_selected_key() {
    let text = include_str!("../../rava-compiler/tests/fixtures/concepts/same-handle-key.rava");
    let source = SourceStore::default()
        .add("same-handle.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile(&source).unwrap();
    let native = native_output(
        &program,
        &[
            ("RAVA_MAX_STEPS", "200"),
            ("RAVA_DIAGNOSTICS_FORMAT", "json"),
        ],
    );
    assert_eq!(native.status.code(), Some(70));
    let response: serde_json::Value = serde_json::from_slice(&native.stderr).unwrap();
    let label = &response["diagnostics"][0]["labels"][0];
    let start = label["start"].as_u64().unwrap() as usize;
    let end = label["end"].as_u64().unwrap() as usize;
    assert!(text[start..end].contains("token key"), "{response}");
}

#[test]
fn linked_closed_values_and_comparison_carriers_execute_in_both_engines() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rava-compiler/tests/fixtures/concepts/day-planning/rava.toml");
    let package = rava_compiler::package::Package::load(&manifest).unwrap();
    let program = package.compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
    let output = native_output(&program, &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"true\n");
}

#[test]
fn members_fields_match_in_both_engines() {
    engines(
        include_str!("../../rava-compiler/tests/fixtures/concepts/members-fields.rava"),
        &format!("[{}]\n", ["true"; 10].join(", ")),
        65536,
    );
}
