mod support;
use rava_compiler::standard::StandardContext;
use rava_source::{SourceLimit, SourceStore};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Library(PathBuf);
impl Library {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "rava-string-bridge-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        rava_stdlib::write_payload(&path).unwrap();
        Self(path)
    }
    fn compile(
        &self,
        text: &str,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add(
                "string-program.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        rava_compiler::compile_with_context(&source, &StandardContext::from_root(&self.0))
    }
    /// Compiles under language 0.0.2, which Rava.Files, Rava.Console and Rava.Time need because
    /// they are built on Rava.IO (Design 129).
    fn compile_0_0_2(
        &self,
        text: &str,
    ) -> Result<rava_core::VerifiedProgram, rava_compiler::package::PackageError> {
        let source = SourceStore::default()
            .add(
                "string-program.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        rava_compiler::compile_with_context(
            &source,
            &StandardContext::from_root(&self.0).with_profile(rava_core::LanguageProfile::V0_2),
        )
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn every_public_string_operation_executes_its_contract() {
    let library = Library::new();
    let matrix: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-string.json")).unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for row in matrix["cases"].as_array().unwrap() {
        let text = row["source"].as_str().unwrap();
        let program = library
            .compile(text)
            .unwrap_or_else(|e| panic!("{}: {text}\n{e:?}", row["name"]));
        let result = rava_reference::execute(&program, Default::default())
            .unwrap_or_else(|e| panic!("{}: {e:?}", row["name"]));
        assert_eq!(
            result.output,
            row["output"].as_str().unwrap(),
            "{}",
            row["name"]
        );
        covered.insert(row["operation"].as_str().unwrap());
    }
    assert_eq!(
        covered,
        rava_core::strings::OPERATIONS
            .iter()
            .map(|op| op.name)
            .collect()
    );
}

#[test]
fn private_bridge_is_unavailable_through_every_project_name_route() {
    let library = Library::new();
    for prefix in ["", "Core.", "Strings.", "Rava.String."] {
        for value in [false, true] {
            let body = if value {
                format!(
                    "let selected be function {prefix}_rava_string_grapheme_count\n  return call selected(of: \"x\")"
                )
            } else {
                format!("return call {prefix}_rava_string_grapheme_count(of: \"x\")")
            };
            let source =
                format!("import Rava.String as Strings\n\ndef main() ret Nat =\n  {body}\n");
            let error = library.compile(&source).unwrap_err();
            assert!(
                error
                    .diagnostics
                    .iter()
                    .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
                "{source}: {error:?}"
            );
        }
    }
    let copied = include_str!("../../../stdlib/Rava/String.rava").to_owned()
        + "\ndef main() ret Nat =\n  return call grapheme count(of: \"x\")\n";
    let errors = library.compile(&copied).unwrap_err();
    assert!(
        errors
            .diagnostics
            .iter()
            .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
        "{errors:?}"
    );
    for target in [
        "Strings._rava_string_grapheme_count",
        "Rava.String._rava_string_grapheme_count",
    ] {
        let text = format!(
            "import Rava.String as Strings\npublic def expose() ret Function (of of String) ret (Nat) requires [] =\n  return function {target}\ndef main() ret Nat =\n  let selected be call expose()\n  return call selected(of: \"x\")\n"
        );
        let errors = library.compile(&text).unwrap_err();
        assert!(
            errors
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
            "{text}: {errors:?}"
        );
    }
}

#[test]
fn similarly_named_project_function_remains_an_ordinary_function() {
    let library = Library::new();
    let source = "def _rava_string_grapheme_count(of value of String) ret Int =\n  return 42\ndef main() ret Int =\n  return call _rava_string_grapheme_count(of: \"x\")\n";
    let program = library.compile(source).unwrap();
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "42\n"
    );
}

#[test]
fn signatures_reject_wrong_labels_types_and_nominal_carriers() {
    let library = Library::new();
    for (result, expression) in [
        ("Nat", "call Strings.grapheme count(from: \"x\")"),
        ("Nat", "call Strings.grapheme count(of: text\"x\")"),
        (
            "Option of String",
            "call Strings.grapheme at(in: \"x\", at: 0)",
        ),
        (
            "Outcome of String because Strings.StringRangeIssue",
            "call Strings.slice scalars(from: \"x\", range: Strings.GraphemeRange {start: call index(value: 0), until: call index(value: 1)})",
        ),
        (
            "String",
            "call Strings.normalize string(from: \"x\", form: \"NFC\")",
        ),
    ] {
        let source = format!(
            "import Rava.String as Strings\ndef main() ret {result} =\n  return {expression}\n"
        );
        let errors = library.compile(&source).unwrap_err();
        assert!(
            errors
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, "E_TYPE" | "E_LABEL")),
            "{source}: {errors:?}"
        );
    }
}

#[test]
fn core_verification_rejects_fabricated_string_operation_rows() {
    let library = Library::new();
    let matrix: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-string.json")).unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for row in matrix["cases"].as_array().unwrap() {
        if !covered.insert(row["operation"].as_str().unwrap()) {
            continue;
        }
        let program = library.compile(row["source"].as_str().unwrap()).unwrap();
        let code = rava_core::strings::OPERATIONS
            .iter()
            .find(|op| op.name == row["operation"].as_str().unwrap())
            .unwrap()
            .code;
        let mut functions = program.functions().to_vec();
        let mut changed = false;
        for function in &mut functions {
            for block in &mut function.blocks {
                for instruction in &mut block.instructions {
                    if let rava_core::Operation::Collection {
                        operation,
                        arguments,
                    } = &mut instruction.operation
                        && *operation as u32 == code
                    {
                        let kinds: Vec<_> = arguments
                            .iter()
                            .map(|argument| function.registers[argument.0].ty.native_kind())
                            .collect();
                        let output = function.registers[instruction.destination.0]
                            .ty
                            .native_kind();
                        rava_core::strings::validate_operation(&program, code, &kinds, output)
                            .unwrap();
                        let mut wrong_input = kinds.clone();
                        wrong_input[0] = rava_core::Type::Bool.native_kind();
                        // A kernel that answers a Bool is refused an Int result.
                        let wrong_output = if output == rava_core::Type::Bool.native_kind() {
                            rava_core::Type::Int.native_kind()
                        } else {
                            rava_core::Type::Bool.native_kind()
                        };
                        for error in [
                            rava_core::strings::validate_operation(
                                &program,
                                code,
                                &wrong_input,
                                output,
                            )
                            .unwrap_err(),
                            rava_core::strings::validate_operation(
                                &program,
                                code,
                                &kinds,
                                wrong_output,
                            )
                            .unwrap_err(),
                        ] {
                            assert_eq!(error.1.check, rava_core::verification::Check::CollectionElementOrResultTypeMismatch);
                        }
                        arguments.pop();
                        changed = true;
                    }
                }
            }
        }
        assert!(changed, "missing core operation {code}");
        let error = support::reverify(
            &program,
            functions,
            program.records().to_vec(),
            program.variants().to_vec(),
            program.metadata().to_vec(),
        )
        .unwrap_err();
        assert_eq!(
            error.1.check,
            rava_core::verification::Check::CollectionArgumentCountMismatch,
            "operation {code}"
        );
    }
}

#[test]
fn serialized_signatures_exactly_match_the_closed_core_bridge() {
    let signatures: serde_json::Value =
        serde_json::from_str(include_str!("../../../stdlib/bridge-signatures.json")).unwrap();
    let operations = signatures["modules"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|module| {
            module["operations"]
                .as_array()
                .unwrap()
                .iter()
                .map(move |row| (module["module"].as_str().unwrap(), row))
        })
        .collect::<Vec<_>>();
    let core = rava_core::strings::OPERATIONS
        .iter()
        .chain(rava_core::arguments::OPERATIONS)
        .chain(rava_core::random::OPERATIONS)
        .chain(rava_core::environment::OPERATIONS)
        .chain(rava_core::io::OPERATIONS)
        .chain(rava_core::work::OPERATIONS)
        .chain(rava_core::security::OPERATIONS)
        .chain(rava_core::codec::OPERATIONS)
        .chain(rava_core::bytes::OPERATIONS)
        .chain(rava_core::binary::OPERATIONS)
        .chain(rava_core::patterns::OPERATIONS)
        .chain(rava_core::protocols::OPERATIONS)
        .chain(rava_core::csv::OPERATIONS)
        .chain(rava_core::toml::OPERATIONS)
        .chain(rava_core::files::OPERATIONS)
        .chain(rava_core::console::OPERATIONS)
        .chain(rava_core::httpclient::OPERATIONS)
        .chain(rava_core::httpserver::OPERATIONS)
        .chain(std::iter::once(&rava_core::httpserver::SERVE))
        .chain(rava_core::database::OPERATIONS)
        .chain(rava_core::time::OPERATIONS)
        .chain(rava_core::summaries::OPERATIONS)
        .chain(rava_core::texts::OPERATIONS)
        .chain(rava_core::lists::OPERATIONS)
        .chain(rava_core::statistics::OPERATIONS)
        .chain(rava_core::mathematics::OPERATIONS)
        .chain(rava_core::decisions::OPERATIONS)
        .collect::<Vec<_>>();
    assert_eq!(operations.len(), core.len());
    assert_eq!(operations.len(), 346);
    let mut seen = std::collections::BTreeSet::new();
    for (module, row) in operations {
        let operation = core
            .iter()
            .find(|op| row["code"].as_u64() == Some(op.code as u64))
            .unwrap();
        assert!(seen.insert(operation.code));
        assert_eq!(row["name"], operation.name);
        assert_eq!(row["result"], operation.result);
        // The serialized effects name the core operation's effect bits.
        let effects = rava_core::EFFECT_NAMES
            .iter()
            .enumerate()
            .filter(|(bit, _)| operation.effects & (1 << bit) != 0)
            .map(|(_, name)| *name)
            .collect::<Vec<_>>();
        assert_eq!(row["effects"], serde_json::json!(effects));
        let owner = module.strip_prefix("Rava.").unwrap().to_ascii_lowercase();
        assert_eq!(
            row["intrinsic"],
            format!("_rava_{owner}_{}", operation.name.replace(' ', "_"))
        );
        let parameters = row["parameters"].as_array().unwrap();
        assert_eq!(parameters.len(), operation.parameters.len());
        for (parameter, (label, kind)) in parameters.iter().zip(operation.parameters) {
            assert_eq!(parameter["label"], *label);
            assert_eq!(parameter["type"], *kind);
        }
    }
}

#[test]
fn string_call_arguments_keep_written_label_order() {
    let library = Library::new();
    let source = "import Rava.String as Strings\ndef main() ret Bool =\n  return (call Strings.find substring(matching: \"needle\", in: \"haystack\", starting: call index(value: 0))) == (perfect with absent)\n";
    let program = library.compile(source).unwrap();
    let entry = &program.functions()[program.entry().unwrap().0];
    let literals: Vec<_> = entry
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| match &instruction.operation {
            rava_core::Operation::String(value) => Some(value.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(literals, ["needle", "haystack"]);
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "true\n"
    );
}

#[test]
fn string_runtime_limit_keeps_the_verified_wrapper_source_span() {
    let library = Library::new();
    let text = format!(
        "import Rava.String as Strings\ndef main() ret List of String =\n  return call Strings.graphemes(of: \"{}\")\n",
        "x".repeat(256)
    );
    let program = library.compile(&text).unwrap();
    rava_reference::execute(&program, Default::default()).unwrap();
    let config = rava_reference::Config {
        heap_bytes: 32768,
        ..Default::default()
    };
    let error = rava_reference::execute(&program, config).unwrap_err();
    let diagnostic = error.diagnostic(&program);
    let primary = diagnostic
        .labels
        .iter()
        .find(|label| label.primary)
        .unwrap();
    let original = program.source(primary.span).unwrap();
    assert!(
        original.name().ends_with("Rava/String.rava"),
        "{diagnostic:?}"
    );
    assert_eq!(
        &original.text()[primary.span.range()],
        "call _rava_string_graphemes(of: value)"
    );
    assert!(diagnostic.message.contains("graphemes"), "{diagnostic:?}");
    assert!(!diagnostic.message.contains(&"x".repeat(256)));
}

#[test]
fn private_bytes_and_text_bridges_are_unavailable_through_every_project_name_route() {
    // Design 72 test 1: the kernels of Rava.Bytes and Rava.Text are reached
    // only through their modules' public functions.
    let library = Library::new();
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../stdlib/Rava/");
    for (module, alias, intrinsic, argument, input, result, public) in [
        (
            "Rava.Bytes",
            "Bytes",
            "_rava_bytes_byte_count",
            "call encode utf8(from: \"x\")",
            "Bytes",
            "Nat",
            "byte count",
        ),
        (
            "Rava.Text",
            "Texts",
            "_rava_text_paragraph_strings",
            "call make plain text(from: \"x\")",
            "Text",
            "List of String",
            "paragraph strings",
        ),
    ] {
        let refused = |source: &str| {
            let error = library.compile(source).unwrap_err();
            assert!(
                error
                    .diagnostics
                    .iter()
                    .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
                "{source}: {error:?}"
            );
        };
        for prefix in [
            String::new(),
            "Core.".into(),
            format!("{alias}."),
            format!("{module}."),
        ] {
            for value in [false, true] {
                let body = if value {
                    format!(
                        "let selected be function {prefix}{intrinsic}\n  return call selected(of: {argument})"
                    )
                } else {
                    format!("return call {prefix}{intrinsic}(of: {argument})")
                };
                refused(&format!(
                    "import {module} as {alias}\n\ndef main() ret {result} =\n  {body}\n"
                ));
            }
        }
        // A copied module source naming its own kernel is refused.
        let file = module.strip_prefix("Rava.").unwrap();
        let copied = fs::read_to_string(format!("{root}{file}.rava")).unwrap()
            + &format!("\ndef main() ret {result} =\n  return call {public}(of: {argument})\n");
        refused(&copied);
        // So is a function value exported under the module's names.
        for target in [
            format!("{alias}.{intrinsic}"),
            format!("{module}.{intrinsic}"),
        ] {
            refused(&format!(
                "import {module} as {alias}\npublic def expose() ret Function (of of {input}) ret ({result}) requires [] =\n  return function {target}\ndef main() ret {result} =\n  let selected be call expose()\n  return call selected(of: {argument})\n"
            ));
        }
        // The public function itself works without a manifest.
        let program = library
            .compile(&format!(
                "import {module} as {alias}\n\ndef main() ret {result} =\n  return call {alias}.{public}(of: {argument})\n"
            ))
            .unwrap();
        rava_reference::execute(&program, Default::default()).unwrap();
    }
}

#[test]
fn bundled_list_values_boundaries_and_shapes() {
    let library = Library::new();
    let cases = [
        (
            "List of Int",
            "call Lists.prepend(value: 0, to: [1, 2])",
            "[0, 1, 2]",
        ),
        (
            "List of Int",
            "call Lists.reverse(in: [1, 2, 3])",
            "[3, 2, 1]",
        ),
        ("List of Int", "call Lists.reverse(in: [])", "[]"),
        (
            "List of Int",
            "call Lists.first items(count: 2, in: [0, 1, 2])",
            "[0, 1]",
        ),
        (
            "List of Int",
            "call Lists.first items(count: 0, in: [0, 1, 2])",
            "[]",
        ),
        (
            "List of Int",
            "call Lists.first items(count: 18446744073709551616, in: [0, 1, 2])",
            "[0, 1, 2]",
        ),
        (
            "List of Int",
            "call Lists.items after first(count: 2, in: [0, 1, 2])",
            "[2]",
        ),
        (
            "List of Int",
            "call Lists.items after first(count: 18446744073709551616, in: [0, 1, 2])",
            "[]",
        ),
        (
            "List of Int",
            "call Lists.flatten(in: [[], [1, 2], [], [3]])",
            "[1, 2, 3]",
        ),
        (
            "List of Int",
            "call Lists.integers(starting: -2, until: 2)",
            "[-2, -1, 0, 1]",
        ),
        (
            "List of Int",
            "call Lists.integers(starting: 2, until: -2)",
            "[]",
        ),
        (
            "Option of Int",
            "call Lists.first item(in: [4, 5])",
            "present(4)",
        ),
        ("Option of Int", "call Lists.first item(in: [])", "absent"),
        (
            "Option of Int",
            "call Lists.last item(in: [4, 5])",
            "present(5)",
        ),
        ("Option of Int", "call Lists.last item(in: [])", "absent"),
        (
            "Outcome of (List of (List of Int)) because Lists.ListShapeIssue",
            "call Lists.chunks(in: [1, 2, 3], size: 2)",
            "perfect([[1, 2], [3]])",
        ),
        (
            "Outcome of (List of (List of Int)) because Lists.ListShapeIssue",
            "call Lists.chunks(in: [], size: 0)",
            "imperfect(Rava.List.ListShapeIssue.ZeroChunk)",
        ),
        (
            "Outcome of (List of (List of Int)) because Lists.ListShapeIssue",
            "call Lists.chunks(in: [], size: 2)",
            "perfect([])",
        ),
        (
            "Outcome of (List of (Pair of Int and String)) because Lists.ListShapeIssue",
            "call Lists.paired items(left: [1, 2], right: [\"a\", \"b\"])",
            "perfect([(1, \"a\"), (2, \"b\")])",
        ),
        (
            "Outcome of (List of (Pair of Int and String)) because Lists.ListShapeIssue",
            "call Lists.paired items(left: [1, 2, 3], right: [\"a\"])",
            "imperfect(Rava.List.ListShapeIssue.SizeMismatch(Rava.List.ListSizes { left: 3, right: 1 }))",
        ),
        (
            "Outcome of (List of (Pair of Int and String)) because Lists.ListShapeIssue",
            "call Lists.paired items(left: [1], right: [\"a\", \"b\", \"c\"])",
            "imperfect(Rava.List.ListShapeIssue.SizeMismatch(Rava.List.ListSizes { left: 1, right: 3 }))",
        ),
        (
            "Pair of (List of Int) and (List of String)",
            "call Lists.separated pairs(in: [(1, \"a\"), (2, \"b\")])",
            "([1, 2], [\"a\", \"b\"])",
        ),
    ];
    for (ty, expression, expected) in cases {
        let source =
            format!("import Rava.List as Lists\n\ndef main() ret {ty} =\n  return {expression}\n");
        let program = library
            .compile(&source)
            .unwrap_or_else(|e| panic!("{source}\n{e:?}"));
        let result = rava_reference::execute(&program, Default::default()).unwrap();
        assert_eq!(result.output, format!("{expected}\n"), "{source}");
    }
}

#[test]
fn bundled_list_callbacks_keep_order_and_stop_at_the_first_match() {
    let library = Library::new();
    let helpers = r#"import Rava.List as Lists

def append digit(state of Int, item of Int) ret Int =
  return state * 10 + item

def first positive(item of Int) ret Bool =
  when item < 0
    is true then
      return call first positive(item: item)
    is false then
      return item > 0
"#;
    for (ty, expression, expected) in [
        (
            "Int",
            "call Lists.accumulate(over: [1, 2, 3], initial: 0, using: function append digit)",
            "123",
        ),
        (
            "Int",
            "call Lists.accumulate(over: [], initial: 7, using: function append digit)",
            "7",
        ),
        (
            "List of Int",
            "call Lists.accumulated states(over: [1, 2, 3], initial: 0, using: function append digit)",
            "[0, 1, 12, 123]",
        ),
        (
            "List of Int",
            "call Lists.accumulated states(over: [], initial: 7, using: function append digit)",
            "[7]",
        ),
        (
            "Option of Int",
            "call Lists.first matching(in: [0, 2, -1], where: function first positive)",
            "present(2)",
        ),
        (
            "Option of Int",
            "call Lists.first matching(in: [], where: function first positive)",
            "absent",
        ),
        (
            "Option of Index",
            "call Lists.first index(in: [0, 2, -1], where: function first positive)",
            "present(index(1))",
        ),
        (
            "Option of Index",
            "call Lists.first index(in: [0, 0], where: function first positive)",
            "absent",
        ),
    ] {
        let source = format!("{helpers}\ndef main() ret {ty} =\n  return {expression}\n");
        let program = library
            .compile(&source)
            .unwrap_or_else(|e| panic!("{source}\n{e:?}"));
        assert_eq!(
            rava_reference::execute(&program, Default::default())
                .unwrap()
                .output,
            format!("{expected}\n")
        );
    }
}

#[test]
fn list_compiler_intrinsics_remain_private() {
    let library = Library::new();
    for call in [
        "_rava_list_prepend(value: 0, to: [1])",
        "Lists._rava_list_reverse(in: [1])",
    ] {
        let source = format!(
            "import Rava.List as Lists\ndef main() ret List of Int =\n  return call {call}\n"
        );
        let failure = library.compile(&source).unwrap_err();
        assert!(
            failure
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
            "{failure:?}"
        );
    }
}

#[test]
fn bundled_list_affine_transfer_and_rejection() {
    let library = Library::new();
    let stream = "Stream of (Int, StreamIssue)";
    for body in [
        format!(
            "def scenario(value of {stream}, items of List of ({stream})) ret List of ({stream}) =\n  return call Lists.prepend(value: value, to: items)"
        ),
        format!(
            "def scenario(items of List of ({stream})) ret List of ({stream}) =\n  return call Lists.reverse(in: items)"
        ),
        format!(
            "def scenario(items of List of (List of ({stream}))) ret List of ({stream}) =\n  return call Lists.flatten(in: items)"
        ),
        format!(
            "def scenario(items of List of (Pair of ({stream}) and ({stream}))) ret Pair of (List of ({stream})) and (List of ({stream})) =\n  return call Lists.separated pairs(in: items)"
        ),
    ] {
        let source =
            format!("import Rava.List as Lists\n{body}\ndef main() ret Int =\n  return 0\n");
        library
            .compile(&source)
            .unwrap_or_else(|e| panic!("{source}\n{:?}", e.diagnostics));
    }
    for (ty, call) in [
        (
            format!("List of ({stream})"),
            "Lists.first items(count: 1, in: items)",
        ),
        (
            format!("List of ({stream})"),
            "Lists.items after first(count: 1, in: items)",
        ),
        (
            format!("Option of ({stream})"),
            "Lists.first item(in: items)",
        ),
        (
            format!("Option of ({stream})"),
            "Lists.last item(in: items)",
        ),
        (
            format!("Outcome of (List of (List of ({stream}))) because Lists.ListShapeIssue"),
            "Lists.chunks(in: items, size: count)",
        ),
    ] {
        let source = format!(
            "import Rava.List as Lists\ndef scenario(items of List of ({stream}), count of Nat) ret {ty} =\n  return call {call}\ndef main() ret Int =\n  return 0\n"
        );
        let failure = library.compile(&source).expect_err(&source);
        let diagnostic = failure
            .diagnostics
            .iter()
            .find(|d| d.code == "E_RESOURCE")
            .unwrap_or_else(|| panic!("{source}\n{:?}", failure.diagnostics));
        let span = diagnostic.labels.iter().find(|l| l.primary).unwrap().span;
        assert_eq!(&source[span.range()], "items", "{diagnostic:?}");
        assert!(
            format!("{:?}", diagnostic.explanation).contains("Rava.List."),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn bundled_list_delivery_composition() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-list.json")).unwrap();
    let program = library
        .compile(case["source"].as_str().unwrap())
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        case["output"].as_str().unwrap()
    );
    let chunking = program
        .metadata()
        .iter()
        .find(|m| {
            m.nominal
                .as_ref()
                .is_some_and(|n| n.declaration.name == ["Chunking"])
        })
        .expect("private generic runtime layout");
    let nominal = chunking.nominal.as_ref().unwrap();
    assert!(!nominal.public);
    assert_eq!(nominal.arguments, [rava_core::Type::Int.native_kind()]);
    let Some(rava_source::identity::InlineType::Named {
        declaration,
        opaque: false,
        arguments,
    }) = &chunking.form
    else {
        panic!("ordinary runtime form")
    };
    assert_eq!(declaration, &nominal.declaration);
    assert_eq!(arguments.len(), 1);
    assert!(
        matches!(&arguments[0], rava_source::identity::InlineType::Named {declaration, arguments, ..} if declaration.name == ["Int"] && matches!(declaration.module, rava_source::identity::ModuleIdentity::Core {..}) && arguments.is_empty())
    );
    for f in program.functions() {
        for b in &f.blocks {
            for i in &b.instructions {
                assert!(!matches!(
                    &i.operation,
                    rava_core::Operation::Collection {
                        operation: rava_core::CollectionOp::ListPrepend
                            | rava_core::CollectionOp::ListReverse,
                        ..
                    }
                ));
            }
        }
    }
}

#[test]
fn bundled_list_large_traversals_use_bounded_frames_and_host_limits() {
    let library = Library::new();
    let source = "import Rava.List as Lists\ndef main() ret Int =\n  let items be call Lists.integers(starting: 0, until: 10000)\n  return call as integer(value: call size(of: call Lists.reverse(in: items)))\n";
    let program = library.compile(source).unwrap_or_else(|e| panic!("{e:?}"));
    let execution = rava_reference::execute(&program, Default::default()).unwrap();
    assert_eq!(execution.output, "10000\n");
    assert!(
        execution.statistics.maximum_call_frames < 32,
        "{:?}",
        execution.statistics
    );
    let mut config = rava_reference::Config::default();
    config.runtime.values = 100;
    let failure = rava_reference::execute(&program, config).unwrap_err();
    let rava_reference::Failure::Runtime(error) = &failure.failure else {
        panic!("{failure:?}")
    };
    let mut error = error;
    while let rava_runtime::RuntimeError::Located { error: inner, .. } = error {
        error = inner;
    }
    let rava_runtime::RuntimeError::Limit(limit) = error else {
        panic!("{failure:?}")
    };
    assert_eq!(limit.resource, "live managed values");
    assert_eq!(limit.maximum, Some(100));
    assert_eq!(limit.kind, rava_runtime::LimitKind::Budget);
}

#[test]
fn bundled_list_prepend_cost_is_independent_of_tail_length() {
    let library = Library::new();
    let mut deltas = Vec::new();
    for length in [64, 128, 256, 512] {
        let mut steps = Vec::new();
        for expression in ["items", "call Lists.prepend(value: -1, to: items)"] {
            let source = format!(
                "import Rava.List as Lists\ndef main() ret List of Int =\n  let items be call Lists.integers(starting: 0, until: {length})\n  return {expression}\n"
            );
            let program = library.compile(&source).unwrap();
            let start = std::time::Instant::now();
            let execution = rava_reference::execute(&program, Default::default()).unwrap();
            println!(
                "list-cost n={length} expression={expression} elapsed_us={} statistics={:?}",
                start.elapsed().as_micros(),
                execution.statistics
            );
            steps.push(execution.statistics.instructions);
        }
        deltas.push(steps[1] - steps[0]);
    }
    assert_eq!(
        deltas,
        vec![deltas[0]; 4],
        "prepend must not traverse or copy its tail"
    );
}

#[test]
fn bundled_list_ownership_contract_survives_function_values_and_callbacks() {
    let library = Library::new();
    let stream = "Stream of (Int, StreamIssue)";
    let valid = format!(
        "import Rava.List as Lists\ndef step(state of List of ({stream}), item of {stream}) ret List of ({stream}) =\n  return call Lists.prepend(value: item, to: state)\ndef scenario(items of List of ({stream}), initial of List of ({stream})) ret List of ({stream}) =\n  return call Lists.accumulate(over: items, initial: initial, using: function step)\ndef main() ret Int =\n  return 0\n"
    );
    library.compile(&valid).unwrap_or_else(|e| panic!("{e:?}"));
    let invalid = [
        format!(
            "def selected() ret Function (in of (List of ({stream}))) ret (Option of ({stream})) requires [] =\n  return function Lists.first item"
        ),
        format!(
            "def step(state of {stream}, item of Int) ret {stream} =\n  return state\ndef scenario(initial of {stream}) ret List of ({stream}) =\n  return call Lists.accumulated states(over: [1], initial: initial, using: function step)"
        ),
        format!(
            "def scenario(left of List of ({stream}), right of List of Int) ret Outcome of (List of (Pair of ({stream}) and Int)) because Lists.ListShapeIssue =\n  return call Lists.paired items(left: left, right: right)"
        ),
    ];
    for body in invalid {
        let source =
            format!("import Rava.List as Lists\n{body}\ndef main() ret Int =\n  return 0\n");
        let error = library.compile(&source).expect_err(&source);
        let diagnostic = error
            .diagnostics
            .iter()
            .find(|d| d.code == "E_RESOURCE")
            .unwrap_or_else(|| panic!("{source}\n{error:?}"));
        assert!(
            format!("{:?}", diagnostic.explanation).contains("Rava.List."),
            "{diagnostic:?}"
        );
    }
}

#[test]
fn bundled_list_spines_share_tails_and_allocate_one_cell_per_element() {
    use rava_core::{Operation, TypeRole};
    let library = Library::new();
    let source = "import Rava.List as Lists\ndef main() ret List of Int =\n  return call Lists.reverse(in: call Lists.prepend(value: 1, to: [2, 3]))\n";
    let program = library.compile(source).unwrap();
    let list = program
        .metadata()
        .iter()
        .find(|m| m.role == TypeRole::List && m.display_name == "List of Int")
        .unwrap()
        .ty;
    let rava_core::Type::Variant(list_id) = list else {
        panic!("list variant")
    };
    let link = program.variants()[list_id.0].cases[1].payload.unwrap();
    let prepend = program
        .functions()
        .iter()
        .find(|f| {
            f.parameters
                .iter()
                .map(|p| p.label.as_str())
                .collect::<Vec<_>>()
                == ["value", "to"]
        })
        .unwrap();
    let reverse = program
        .functions()
        .iter()
        .find(|f| {
            f.parameters
                .iter()
                .map(|p| p.label.as_str())
                .collect::<Vec<_>>()
                == ["input", "onto"]
        })
        .unwrap();
    for function in [prepend, reverse] {
        let instructions = function
            .blocks
            .iter()
            .flat_map(|b| &b.instructions)
            .collect::<Vec<_>>();
        let records = instructions
            .iter()
            .filter(|i| {
                matches!(i.operation, Operation::ConstructRecord { .. })
                    && function.registers[i.destination.0].ty == link
            })
            .collect::<Vec<_>>();
        let variants = instructions
            .iter()
            .filter(|i| {
                matches!(i.operation, Operation::ConstructVariant { case: 1, .. })
                    && function.registers[i.destination.0].ty == list
            })
            .collect::<Vec<_>>();
        assert_eq!(
            (records.len(), variants.len()),
            (1, 1),
            "one link and Cons per construction, excluding loop-state records"
        );
        if std::ptr::eq(function, prepend) {
            let Operation::ConstructRecord { fields, .. } = &records[0].operation else {
                unreachable!()
            };
            assert_eq!(
                fields[1], prepend.parameters[1].register,
                "the tail uses the original handle"
            );
        }
    }
}

#[test]
fn list_prepend_arguments_evaluate_once_in_written_order() {
    let library = Library::new();
    let program = library.compile("import Rava.List as Lists\ndef main() ret List of String =\n  return call Lists.prepend(to: [\"tail\"], value: \"head\")\n").unwrap();
    let entry = &program.functions()[program.entry().unwrap().0];
    let strings = entry
        .blocks
        .iter()
        .flat_map(|b| &b.instructions)
        .filter_map(|i| match &i.operation {
            rava_core::Operation::String(s) => Some(s.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(strings, ["tail", "head"]);
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "[\"head\", \"tail\"]\n"
    );
}

#[test]
fn list_public_guards_cover_both_sides_predicates_and_generic_wrappers() {
    let library = Library::new();
    let stream = "Stream of (Int, StreamIssue)";
    let common = format!(
        "import Rava.List as Lists\ndef predicate(item of {stream}) ret Bool =\n  return true\ndef step(state of Int, item of {stream}) ret Int =\n  return state\n"
    );
    for (result, expression, helpers) in [
        (format!("Option of ({stream})"), "call Lists.first matching(in: items, where: function predicate)", String::new()),
        ("Option of Index".into(), "call Lists.first index(in: items, where: function predicate)", String::new()),
        ("List of Int".into(), "call Lists.accumulated states(over: items, initial: 0, using: function step)", String::new()),
        (format!("Outcome of (List of (Pair of Int and ({stream}))) because Lists.ListShapeIssue"), "call Lists.paired items(left: [1], right: items)", String::new()),
        (format!("List of ({stream})"), "call front(in: items)", "def front with any Item(in items of List of Item) ret List of Item =\n  return call Lists.first items(count: 1, in: items)\n".into()),
    ] {
        let source = format!("{common}{helpers}def scenario(items of List of ({stream})) ret {result} =\n  return {expression}\ndef main() ret Int =\n  return 0\n");
        let error = library.compile(&source).expect_err(&source);
        let diagnostic = error.diagnostics.iter().find(|d| d.code == "E_RESOURCE").unwrap_or_else(|| panic!("{source}\n{error:?}"));
        let name = expression.strip_prefix("call Lists.").map(|s| s.split('(').next().unwrap()).unwrap_or("first items");
        let expected = format!("Rava.List.{name}");
        assert!(diagnostic.explanation.as_ref().unwrap().facts.iter().any(|f| matches!(&f.value, rava_source::diagnostic::FactValue::Operation(op) if op == &expected)), "{diagnostic:?}");
        let span = diagnostic.labels.iter().find(|l| l.primary).unwrap().span;
        assert_eq!(&source[span.range()], "items", "{diagnostic:?}");
    }
    let source = "import Rava.List as Lists\ndef selected() ret Function (in of (List of Int)) ret (Option of Int) requires [] =\n  return function Lists.first item\ndef main() ret Option of Int =\n  let first be call selected()\n  return call first(in: [7, 8])\n";
    let program = library.compile(source).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        "present(7)\n"
    );
}

#[test]
fn numeric_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-mathematics.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(238..=278).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                if rava_core::mathematics::is_operation(code) {
                    rava_core::mathematics::validate_operation(&program, code, args, result)
                } else {
                    rava_core::statistics::validate_operation(&program, code, args, result)
                }
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Bool.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (238..=278).collect());
}

#[test]
fn numeric_bridge_rejects_forged_policy_layouts_and_arithmetic_issue_identity() {
    use rava_core::resources::{Pattern, Schema};
    use rava_source::identity::{InlineType, ModuleIdentity, SymbolKind};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-mathematics.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    for (pattern, name) in [
        ("ArithmeticIssue", "ArithmeticIssue"),
        ("RoundingMode", "RoundingMode"),
        ("Rava.Mathematics.DivisionPolicy", "DivisionPolicy"),
        ("Rava.Mathematics.IntegerDivision", "IntegerDivision"),
    ] {
        let entry = program.metadata().iter().find(|m| matches!(m.form.as_ref(), Some(InlineType::Named { declaration, .. }) if declaration.name == [name])).unwrap();
        let kind = entry.ty.native_kind();
        let pattern = Pattern::parse(pattern);
        rava_core::standard::validate_pattern(&program, &pattern, kind).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::standard::validate_pattern(&changed, &pattern, kind)
                    .unwrap_err()
                    .1
                    .check,
                if name == "RoundingMode" {
                    rava_core::verification::Check::ResourceCaseMismatch
                } else {
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch
                },
                "{name}"
            )
        };
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            cases[0].0 = "Forged".into();
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
        }
        if name == "DivisionPolicy" {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = ModuleIdentity::Project {
                domain: "Rava.Mathematics".into(),
            };
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if name == "ArithmeticIssue" {
            for mutation in 0..7 {
                let mut form = entry.form.clone().unwrap();
                let InlineType::Named {
                    declaration,
                    arguments,
                    opaque,
                } = &mut form
                else {
                    unreachable!()
                };
                match mutation {
                    0 => {
                        declaration.module = ModuleIdentity::Core {
                            catalog_digest: "0".repeat(64),
                        }
                    }
                    1 => {
                        declaration.module = ModuleIdentity::Project {
                            domain: "Core".into(),
                        }
                    }
                    2 => declaration.kind = SymbolKind::Variant,
                    3 => arguments.push(InlineType::Opaque { token: 0 }),
                    4 => *opaque = true,
                    5 => declaration.name = vec!["OtherIssue".into()],
                    6 => form = InlineType::Opaque { token: 0 },
                    _ => unreachable!(),
                }
                let mut changed = base();
                changed.form = Some(form);
                refused(changed);
            }
            let mut changed = base();
            changed.role = Some(35);
            refused(changed);
        }
    }
}

#[test]
fn binary_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-binary.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(279..=286).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::binary::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Bool.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (279..=286).collect());
}

#[test]
fn binary_bridge_rejects_forged_policy_and_failure_schemas() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-binary.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (279..=286).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("HexCase", 279),
        ("HexIssue", 280),
        ("Base64Alphabet", 281),
        ("Base64Padding", 281),
        ("Base64Issue", 282),
        ("IntegerWidth", 284),
        ("Signedness", 284),
        ("ByteOrder", 284),
        ("IntegerEncodingIssue", 283),
        ("BinarySize", 284),
        ("BinarySizeIssue", 284),
    ] {
        let entry = program.metadata().iter().find(|m| matches!(m.form.as_ref(), Some(InlineType::Named {declaration,..}) if declaration.name == [name])).unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::binary::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::binary::validate_operation(&changed, code, args, *output)
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "{name}"
            )
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Binary".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Binary".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            fields.swap(0, 1);
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
        }
    }
}

#[test]
fn bounded_pattern_carriers_preserve_eliminated_capture_groups() {
    let library = Library::new();
    let source = r#"import Rava.Pattern as Patterns

def main() ret Bool =
  when call Patterns.compile pattern(from: "(?<gone>a){0}(?<live>b)")
    is imperfect with reason then
      return false
    is perfect with pattern then
      let names be call Patterns.group names(of: pattern)
      let count be call Patterns.group count(of: pattern)
      let matches be call Patterns.all matches(in: "b", using: pattern)
      when call Patterns.replacement(for: pattern, template: "$${gone}:$${live}")
        is imperfect with reason then
          return false
        is perfect with rewrite then
          return names == [absent, present with "gone", present with "live"] and count == 3 and (call size(of: matches)) == 1 and (call Patterns.replace all matches(in: "b", using: rewrite)) == ":b"
"#;
    let program = library.compile(source).unwrap_or_else(|e| {
        panic!(
            "{:?}",
            e.diagnostics
                .iter()
                .map(|d| (&d.code, &d.message, &d.notes, &d.explanation))
                .collect::<Vec<_>>()
        )
    });
    let result = rava_reference::execute(&program, Default::default()).unwrap();
    assert_eq!(result.output, "true\n");
}

#[test]
fn bounded_pattern_public_values_and_failures() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-pattern.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap_or_else(|e| panic!("{e:?}"));
    let result = rava_reference::execute(&program, Default::default()).unwrap();
    let actual: Vec<bool> = serde_json::from_str(result.output.trim()).unwrap();
    for (row, pass) in fixture["cases"].as_array().unwrap().iter().zip(&actual) {
        assert!(
            pass,
            "{} {}: {}",
            row["name"], row["operation"], row["body"]
        );
    }
    assert_eq!(result.output, fixture["output"].as_str().unwrap());
}

#[test]
fn pattern_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-pattern.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(287..=299).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::patterns::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (287..=299).collect());
}

#[test]
fn pattern_bridge_rejects_forged_carriers_and_failure_schemas() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-pattern.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (287..=299).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("KernelPattern", 287),
        ("KernelReplacement", 294),
        ("PatternIssue", 287),
        ("UnsupportedPattern", 287),
        ("UnsupportedConstruct", 287),
        ("MalformedPattern", 287),
        ("PatternPart", 287),
        ("NestingExceeded", 287),
        ("GroupsExceeded", 287),
        ("SourceLimit", 287),
        ("ProgramBound", 287),
        ("BoundExceeded", 287),
        ("ReplacementIssue", 294),
        ("Match", 291),
        ("Capture", 291),
    ] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::patterns::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::patterns::validate_operation(&changed, code, args, *output)
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "{name}"
            )
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Pattern".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Pattern".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}

#[test]
fn pattern_private_bridges_and_carriers_are_unavailable_to_project_code() {
    let library = Library::new();
    for prefix in ["", "Patterns.", "Rava.Pattern."] {
        let source = format!(
            "import Rava.Pattern as Patterns\ndef main() ret Bool =\n  let result be call {prefix}_rava_pattern_compile_pattern(from: \"a\")\n  return true\n"
        );
        let error = library.compile(&source).unwrap_err();
        assert!(
            error
                .diagnostics
                .iter()
                .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
            "{error:?}"
        );
    }
    let source = include_str!("../../../stdlib/Rava/Pattern.rava").to_string()
        + "\ndef main() ret Bool =\n  return true\n";
    assert!(library.compile(&source).is_err());
    for carrier in ["KernelPattern", "KernelReplacement"] {
        let source = format!(
            "import Rava.Pattern as Patterns\ndef identity(value of Patterns.{carrier}) ret Patterns.{carrier} =\n  return value\ndef main() ret Bool =\n  return true\n"
        );
        assert!(library.compile(&source).is_err());
    }
}

#[test]
fn protocol_public_values_and_failures() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-protocols.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap_or_else(|e| panic!("{e:?}"));
    let result = rava_reference::execute(&program, Default::default()).unwrap();
    let actual: Vec<bool> = serde_json::from_str(result.output.trim()).unwrap();
    for (row, pass) in fixture["cases"].as_array().unwrap().iter().zip(&actual) {
        assert!(
            pass,
            "{} {}: {}",
            row["name"], row["operation"], row["body"]
        );
    }
    assert_eq!(result.output, fixture["output"].as_str().unwrap());
}

#[test]
fn protocol_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-protocols.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(300..=323).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::protocols::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (300..=323).collect());
}

#[test]
fn protocol_bridge_rejects_forged_carriers_and_failure_schemas() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-protocols.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (300..=323).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("KernelUrl", 300),
        ("UrlIssue", 300),
        ("ParseUrlIssue", 300),
        ("ResolveUrlIssue", 301),
        ("UrlComponents", 303),
        ("Host", 303),
        ("SegmentIssue", 304),
        ("EncodeSet", 309),
        ("PercentIssue", 310),
        ("EscapedTextIssue", 311),
        ("QueryIssue", 314),
        ("KernelHeaderName", 315),
        ("HeaderNameIssue", 315),
        ("KernelHeaderValue", 317),
        ("HeaderValueIssue", 317),
        ("KernelCookie", 319),
        ("CookieIssue", 319),
        ("CookieHeaderIssue", 323),
    ] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::protocols::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::protocols::validate_operation(&changed, code, args, *output)
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "{name}"
            )
        };
        for module in [
            ModuleIdentity::Project {
                domain: if code < 315 { "Rava.Url" } else { "Rava.Http" }.into(),
            },
            ModuleIdentity::Standard {
                domain: if code < 315 { "Rava.Url" } else { "Rava.Http" }.into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}

#[test]
fn protocol_private_intrinsics_and_carriers_stay_private() {
    let library = Library::new();
    for (module, alias, intrinsic, carrier) in [
        ("Url", "Urls", "parse_url", "KernelUrl"),
        ("Http", "Http", "header_name", "KernelHeaderName"),
        ("Http", "Http", "header_value", "KernelHeaderValue"),
        ("Http", "Http", "cookie", "KernelCookie"),
    ] {
        for prefix in [
            String::new(),
            format!("{alias}."),
            format!("Rava.{module}."),
        ] {
            let source = format!(
                "import Rava.{module} as {alias}\ndef main() ret Bool =\n  let result be call {prefix}_rava_{}_{intrinsic}(from: \"a\")\n  return true\n",
                module.to_lowercase()
            );
            let error = library.compile(&source).unwrap_err();
            assert!(
                error
                    .diagnostics
                    .iter()
                    .any(|d| matches!(d.code, "E_SCOPE" | "E_IMPORT")),
                "{error:?}"
            );
        }
        let source = format!(
            "import Rava.{module} as {alias}\ndef identity(value of {alias}.{carrier}) ret {alias}.{carrier} =\n  return value\ndef main() ret Bool =\n  return true\n"
        );
        assert!(library.compile(&source).is_err());
    }
    for module in [
        include_str!("../../../stdlib/Rava/Url.rava"),
        include_str!("../../../stdlib/Rava/Http.rava"),
    ] {
        assert!(
            library
                .compile(&format!("{module}\ndef main() ret Bool =\n  return true\n"))
                .is_err()
        );
    }
}

#[test]
fn protocol_examples_keep_local_constructor_identity_with_standard_imports() {
    let library = Library::new();
    for domain in ["", "domain LocalExample\n"] {
        let text = format!(
            "{domain}import Rava.String as Strings\ntype Choice is either\n  Yes with String\n  or No\ndef main() ret String =\n  let value as Choice be Yes with call Strings.join strings(in: [\"ok\"], separator: \"\")\n  return when value\n    is Yes with text then\n      yield text\n    is No then\n      yield \"bad\"\n"
        );
        let program = library.compile(&text).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            rava_reference::execute(&program, Default::default())
                .unwrap()
                .output,
            "ok\n"
        );
    }
}

#[test]
fn csv_public_profile_round_trips_locations_and_codec_composition() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-csv.json")).unwrap();
    let program = library
        .compile(case["source"].as_str().unwrap())
        .unwrap_or_else(|e| panic!("{:?}", e.diagnostics));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        case["output"].as_str().unwrap()
    );
}

#[test]
fn csv_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-csv.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(324..=325).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::csv::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (324..=325).collect());
}

#[test]
fn csv_bridge_rejects_forged_failure_locations() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-csv.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (324..=325).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [("CsvIssue", 324), ("CsvLocation", 324)] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::csv::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::csv::validate_operation(&changed, code, args, *output)
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "{name}"
            )
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Csv".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Csv".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}

#[test]
fn csv_private_intrinsics_require_the_bundled_module() {
    let library = Library::new();
    for prefix in ["", "Csv.", "Rava.Csv."] {
        let text = format!(
            "import Rava.Csv as Csv\ndef main() ret Bool =\n  let value be call {prefix}_rava_csv_parse_csv(from: \"a\")\n  return true\n"
        );
        assert!(library.compile(&text).is_err());
    }
    let text = format!(
        "{}\ndef main() ret Bool =\n  return true\n",
        include_str!("../../../stdlib/Rava/Csv.rava")
    );
    assert!(library.compile(&text).is_err());
}

#[test]
fn toml_public_profile_round_trips_locations_and_codec_composition() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-toml.json")).unwrap();
    let program = library
        .compile(case["source"].as_str().unwrap())
        .unwrap_or_else(|e| panic!("{:?}", e.diagnostics));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        case["output"].as_str().unwrap()
    );
}

#[test]
fn toml_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-toml.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(326..=327).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::toml::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (326..=327).collect());
}

#[test]
fn toml_bridge_rejects_forged_failure_locations() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-toml.json")).unwrap();
    let program = library
        .compile(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (326..=327).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("TomlDocument", 326),
        ("TomlValue", 326),
        ("TomlTemporal", 326),
        ("TomlIssue", 326),
        ("TomlValueProblem", 326),
        ("TomlValueIssue", 326),
    ] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::toml::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            assert_eq!(
                rava_core::toml::validate_operation(&changed, code, args, *output)
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "{name}"
            )
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Toml".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Toml".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = rava_core::Type::Bool.native_kind();
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}

#[test]
fn toml_private_intrinsics_require_the_bundled_module() {
    let library = Library::new();
    for prefix in ["", "Toml.", "Rava.Toml."] {
        let text = format!(
            "import Rava.Toml as Toml\ndef main() ret Bool =\n  let value be call {prefix}_rava_toml_parse_toml(from: \"a\")\n  return true\n"
        );
        assert!(library.compile(&text).is_err());
    }
    let text = format!(
        "{}\ndef main() ret Bool =\n  return true\n",
        include_str!("../../../stdlib/Rava/Toml.rava")
    );
    assert!(library.compile(&text).is_err());
}

#[test]
fn files_pure_values_execute_their_contract() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-files.json")).unwrap();
    let source = SourceStore::default()
        .add(
            "files.rava",
            case["source"].as_str().unwrap().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let program = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    assert_eq!(
        rava_reference::execute(&program, Default::default())
            .unwrap()
            .output,
        case["output"].as_str().unwrap()
    );
}
#[test]
fn files_temporary_owners_are_closed_affine_and_private() {
    let library = Library::new();
    for body in [
        "def main() ret Files.TemporaryDirectory =\n  return Files.TemporaryDirectory {handle: 1}\n",
        "def main(using writes of FileWrite) ret Outcome of Unit because Files.FilesIssue requires [FileWrite] =\n  let temp be call Files.make temporary directory(inside: call Files.root path(), using: writes)?\n  return perfect with ()\n",
        "def main(using writes of FileWrite) ret Outcome of RelativePath because Files.FilesIssue requires [FileWrite] =\n  let temp be call Files.make temporary directory(inside: call Files.root path(), using: writes)?\n  let finished be call Files.finish temporary directory(directory: temp, using: writes)?\n  return perfect with call Files.temporary path(of: temp)\n",
        "def main() ret RelativePath =\n  return call Files._rava_files_root_path()\n",
    ] {
        let text = format!("import Rava.Files as Files\n{body}");
        let source = SourceStore::default()
            .add(
                "files-invalid.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        assert!(
            rava_compiler::compile_with_context(
                &source,
                &StandardContext::from_root(&library.0)
                    .with_profile(rava_core::LanguageProfile::V0_2)
            )
            .is_err(),
            "{text}"
        );
    }
}

#[test]
fn files_effects_are_checked_in_core_at_each_operation_span() {
    let library = Library::new();
    let source = SourceStore::default()
        .add(
            "files-effects.rava",
            include_bytes!("fixtures/standard-files-host.rava"),
            SourceLimit::default(),
        )
        .unwrap();
    let p = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for (index, f) in p.functions().iter().enumerate() {
        for instruction in f.blocks.iter().flat_map(|b| &b.instructions) {
            let rava_core::Operation::Collection { operation, .. } = &instruction.operation else {
                continue;
            };
            let code = *operation as u32;
            if !rava_core::files::OPERATIONS
                .iter()
                .any(|o| o.code == code && o.effects != 0)
            {
                continue;
            }
            let mut functions = p.functions().to_vec();
            functions[index].effects = 0;
            let e = support::reverify(
                &p,
                functions,
                p.records().to_vec(),
                p.variants().to_vec(),
                p.metadata().to_vec(),
            )
            .unwrap_err();
            assert_eq!(
                e.1.check,
                rava_core::verification::Check::ResourceOperationExceedsFunctionEffects,
                "{code}: {e:?}"
            );
            assert_eq!(e.1.span, Some(instruction.span));
            covered.insert(code);
        }
    }
    assert_eq!(
        covered,
        rava_core::files::OPERATIONS
            .iter()
            .filter(|o| o.effects != 0)
            .map(|o| o.code)
            .collect()
    );
}
#[test]
fn files_temporary_path_borrows_when_stream_ownership_verification_is_active() {
    let library = Library::new();
    let text = r#"import Rava.Files as Files
def main(using writes of FileWrite) ret Outcome of Bool because Files.FilesIssue requires [FileWrite, FileRead, State] =
  let temp be call Files.make temporary directory(inside: call Files.root path(), using: writes)?
  let path be call Files.temporary path(of: temp)
  let opened be call open stream(using: SourceAdapter { items: [1] })
  let settled be when opened
    is perfect with stream then
      yield when call close stream(stream: stream)
        is perfect with _ then
          yield true
        is anything then
          yield false
    is anything then
      yield false
  let finished be call Files.finish temporary directory(directory: temp, using: writes)?
  return perfect with settled
"#;
    let p = library
        .compile_0_0_2(text)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let mut h = rava_host::Host::memory();
    let g = h
        .grant(rava_host::Request {
            name: "writes".into(),
            kind: rava_host::Kind::FileWrite,
            root: Some(std::env::temp_dir()),
            maximum: 64,
            persistence: rava_host::Persistence::Written,
            provider: None,
            file_policy: Some(rava_host::files::Policy::legacy(1024, true)),
        })
        .unwrap();
    assert_eq!(
        rava_reference::execute_with_host(&p, Default::default(), h, vec![g])
            .unwrap()
            .output,
        "perfect(true)\n"
    );
    let duplicate = text.replace("  return perfect with settled", "  let again be call Files.finish temporary directory(directory: temp, using: writes)?\n  return perfect with settled");
    assert!(library.compile_0_0_2(&duplicate).is_err());
}

#[test]
fn console_values_escape_measure_and_construct_explicit_statuses() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-console.json")).unwrap();
    let source = SourceStore::default()
        .add(
            "console.rava",
            case["source"].as_str().unwrap().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let p = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        rava_reference::execute(&p, Default::default())
            .unwrap()
            .output,
        case["output"].as_str().unwrap()
    );
}
#[test]
fn console_explicit_exit_keeps_legacy_main_and_rejects_forged_status() {
    let library = Library::new();
    for (body, expected, output) in [
        ("return call Terminal.success()", 0, ""),
        ("return call Terminal.failure()", 1, ""),
        (
            "return when call Terminal.exit status(code: 37)\n    is perfect with value then\n      yield value\n    is anything then\n      yield call Terminal.failure()",
            37,
            "",
        ),
    ] {
        let text = format!(
            "import Rava.Console as Terminal\ndef main() ret Terminal.ExitStatus =\n  {body}\n"
        );
        let p = library
            .compile_0_0_2(&text)
            .unwrap_or_else(|e| panic!("{e:?}"));
        let result = rava_reference::execute(&p, Default::default()).unwrap();
        assert_eq!(
            (result.exit_status, result.output.as_str()),
            (expected, output)
        );
    }
    let legacy = library
        .compile_0_0_2("def main() ret Int =\n  return 37\n")
        .unwrap();
    let result = rava_reference::execute(&legacy, Default::default()).unwrap();
    assert_eq!((result.exit_status, result.output.as_str()), (0, "37\n"));
    assert!(library.compile_0_0_2("import Rava.Console as Terminal\ndef main() ret Terminal.ExitStatus =\n  return Terminal.ExitStatus {code: 37}\n").is_err());
}

#[test]
fn console_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-console.json")).unwrap();
    let program = library
        .compile_0_0_2(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(352..=357).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::console::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (352..=357).collect());
}

#[test]
fn console_bridge_rejects_forged_grants_and_result_schemas() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-console.json")).unwrap();
    let program = library
        .compile_0_0_2(fixture["source"].as_str().unwrap())
        .unwrap();
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (352..=357).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("Console", 352),
        ("ConsoleIssue", 352),
        ("ConsoleReceipt", 353),
        ("TerminalInfo", 355),
        ("RenderedLine", 356),
        ("ExitStatus", 357),
        ("Channel", 355),
        ("Style", 356),
        ("Presentation", 356),
        ("TerminalProfile", 356),
    ] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::console::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            let check = rava_core::console::validate_operation(&changed, code, args, *output)
                .expect_err(name)
                .1
                .check;
            use rava_core::verification::Check;
            assert!(
                check == Check::CollectionElementOrResultTypeMismatch
                    || name == "Console" && check == Check::ResourceType,
                "{name}: {check:?}"
            );
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Console".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Console".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = if fields[0].1 == rava_core::Type::Bool.native_kind() {
                rava_core::Type::Int.native_kind()
            } else {
                rava_core::Type::Bool.native_kind()
            };
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}

#[test]
fn time_values_cover_calendar_text_and_exact_arithmetic() {
    let library = Library::new();
    let case: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-time.json")).unwrap();
    let source = SourceStore::default()
        .add(
            "time.rava",
            case["source"].as_str().unwrap().as_bytes(),
            SourceLimit::default(),
        )
        .unwrap();
    let program = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let result = rava_reference::execute(&program, Default::default()).unwrap();
    assert_eq!(
        result.output,
        case["output"].as_str().unwrap(),
        "{:?}",
        case["labels"]
    );
}

#[test]
fn time_bridges_reject_wrong_arity_argument_and_result_kinds() {
    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-time.json")).unwrap();
    let host = include_str!("fixtures/standard-time-host.rava")
        .replace("domain TimeHost\n", "")
        .replace("import Rava.Time as Times\n", "")
        .replace("def main(", "def clock example(");
    let text = format!(
        "{}\n{}",
        fixture["source"].as_str().unwrap(),
        host.replace("import Rava.IO as IO\n", "")
    );
    let text = text.replace(
        "domain TimeValues\n",
        "domain TimeValues\nimport Rava.IO as IO\n",
    );
    let source = SourceStore::default()
        .add("time.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let mut covered = std::collections::BTreeSet::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|block| &block.instructions) {
            let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            else {
                continue;
            };
            let code = *operation as u32;
            if !(358..=380).contains(&code) || !covered.insert(code) {
                continue;
            }
            let kinds: Vec<_> = arguments
                .iter()
                .map(|a| function.registers[a.0].ty.native_kind())
                .collect();
            let output = function.registers[instruction.destination.0]
                .ty
                .native_kind();
            let validate = |args: &[u32], result| {
                rava_core::time::validate_operation(&program, code, args, result)
            };
            validate(&kinds, output).unwrap();
            let mut extra = kinds.clone();
            extra.push(rava_core::Type::Bool.native_kind());
            assert_eq!(
                validate(&extra, output).unwrap_err().1.check,
                rava_core::verification::Check::CollectionArgumentCountMismatch,
                "code {code}"
            );
            if !kinds.is_empty() {
                assert_eq!(
                    validate(&kinds[..kinds.len() - 1], output)
                        .unwrap_err()
                        .1
                        .check,
                    rava_core::verification::Check::CollectionArgumentCountMismatch,
                    "code {code}"
                );
            }
            for index in 0..kinds.len() {
                let mut wrong = kinds.clone();
                wrong[index] = rava_core::Type::Bool.native_kind();
                assert_eq!(
                    validate(&wrong, output).unwrap_err().1.check,
                    rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                    "code {code}, argument {index}"
                );
            }
            assert_eq!(
                validate(&kinds, rava_core::Type::Unit.native_kind())
                    .unwrap_err()
                    .1
                    .check,
                rava_core::verification::Check::CollectionElementOrResultTypeMismatch,
                "code {code}"
            );
        }
    }
    assert_eq!(covered, (358..=380).collect());
}

#[test]
fn time_private_values_and_effects_cannot_be_forged() {
    let library = Library::new();
    for body in [
        "return Times.CivilDate {ordinal: 0}",
        "return Times.Stopwatch {domain: 1, instant: 0}",
        "return Times.Schedule {domain: 1, next: 0, interval: 1, missed: Times.MissedTicks.Skip}",
    ] {
        let ty = if body.contains("CivilDate") {
            "CivilDate"
        } else if body.contains("Stopwatch") {
            "Stopwatch"
        } else {
            "Schedule"
        };
        let text = format!("import Rava.Time as Times\ndef main() ret Times.{ty} =\n  {body}\n");
        assert!(library.compile(&text).is_err(), "{text}");
    }
    assert!(library.compile("import Rava.Time as Times\ndef main(using clock of Clock) ret Outcome of Unit because Times.TimerIssue =\n  return call Times.wait(for: 0 seconds, using: clock)\n").is_err());
}

#[test]
fn time_bridge_rejects_forged_grants_and_result_schemas() {
    use rava_core::resources::Schema;
    use rava_source::identity::{InlineType, ModuleIdentity};
    struct Changed<'a> {
        program: &'a rava_core::VerifiedProgram,
        target: u32,
        form: Option<InlineType>,
        nominal: Option<rava_core::NominalIdentity>,
        cases: Option<Vec<(String, Option<u32>)>>,
        fields: Option<Vec<(String, u32)>>,
        role: Option<u8>,
    }
    impl Schema for Changed<'_> {
        fn nominal(&self, k: u32) -> Option<rava_core::NominalIdentity> {
            if k == self.target && self.nominal.is_some() {
                self.nominal.clone()
            } else {
                self.program.nominal(k)
            }
        }
        fn type_form(&self, k: u32) -> Option<&InlineType> {
            if k == self.target && self.form.is_some() {
                self.form.as_ref()
            } else {
                self.program.type_form(k)
            }
        }
        fn form_kind(&self, f: &InlineType) -> Option<u32> {
            self.program.form_kind(f)
        }
        fn name(&self, k: u32) -> String {
            self.program.name(k)
        }
        fn role(&self, k: u32) -> u8 {
            if k == self.target {
                self.role.unwrap_or_else(|| self.program.role(k))
            } else {
                self.program.role(k)
            }
        }
        fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
            if k == self.target && self.fields.is_some() {
                self.fields.clone()
            } else {
                self.program.fields(k)
            }
        }
        fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
            if k == self.target && self.cases.is_some() {
                self.cases.clone()
            } else {
                self.program.cases(k)
            }
        }
    }

    let library = Library::new();
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/standard-time.json")).unwrap();
    let host = include_str!("fixtures/standard-time-host.rava")
        .replace("domain TimeHost\n", "")
        .replace("import Rava.Time as Times\n", "")
        .replace("def main(", "def clock example(");
    let text = format!(
        "{}\n{}",
        fixture["source"].as_str().unwrap(),
        host.replace("import Rava.IO as IO\n", "")
    );
    let text = text.replace(
        "domain TimeValues\n",
        "domain TimeValues\nimport Rava.IO as IO\n",
    );
    let source = SourceStore::default()
        .add("time.rava", text.as_bytes(), SourceLimit::default())
        .unwrap();
    let program = rava_compiler::compile_with_context(
        &source,
        &StandardContext::from_root(&library.0).with_profile(rava_core::LanguageProfile::V0_2),
    )
    .unwrap_or_else(|e| panic!("{e:#?}"));
    let mut signatures = std::collections::BTreeMap::new();
    for function in program.functions() {
        for instruction in function.blocks.iter().flat_map(|b| &b.instructions) {
            if let rava_core::Operation::Collection {
                operation,
                arguments,
            } = &instruction.operation
            {
                let code = *operation as u32;
                if (358..=380).contains(&code) {
                    signatures.insert(
                        code,
                        (
                            arguments
                                .iter()
                                .map(|a| function.registers[a.0].ty.native_kind())
                                .collect::<Vec<_>>(),
                            function.registers[instruction.destination.0]
                                .ty
                                .native_kind(),
                        ),
                    );
                }
            }
        }
    }
    for (name, code) in [
        ("Clock", 358),
        ("TimerIssue", 358),
        ("Stopwatch", 358),
        ("Schedule", 362),
        ("Tick", 363),
        ("MissedTicks", 362),
        ("CivilDate", 367),
        ("CivilParts", 370),
        ("DateParts", 371),
        ("Weekday", 372),
        ("TimeTextIssue", 376),
    ] {
        let entry = program
            .metadata()
            .iter()
            .find(|m| {
                m.nominal
                    .as_ref()
                    .is_some_and(|n| n.declaration.name == [name])
            })
            .unwrap();
        let kind = entry.ty.native_kind();
        let (args, output) = &signatures[&code];
        rava_core::time::validate_operation(&program, code, args, *output).unwrap();
        let base = || Changed {
            program: &program,
            target: kind,
            form: None,
            nominal: None,
            cases: None,
            fields: None,
            role: None,
        };
        let refused = |changed: Changed<'_>| {
            let check = rava_core::time::validate_operation(&changed, code, args, *output)
                .expect_err(name)
                .1
                .check;
            use rava_core::verification::Check;
            assert!(
                check == Check::CollectionElementOrResultTypeMismatch
                    || name == "Clock" && check == Check::ResourceType,
                "{name}: {check:?}"
            );
        };
        for module in [
            ModuleIdentity::Project {
                domain: "Rava.Time".into(),
            },
            ModuleIdentity::Standard {
                domain: "Rava.Time".into(),
                bundle_digest: "0".repeat(64),
            },
        ] {
            let mut nominal = program.nominal(kind).unwrap();
            nominal.declaration.module = module;
            let mut changed = base();
            changed.nominal = Some(nominal);
            refused(changed);
        }
        if let Some(mut cases) = program.cases(kind) {
            cases[0].1 = Some(rava_core::Type::Bool.native_kind());
            let mut changed = base();
            changed.cases = Some(cases);
            refused(changed);
            let mut cases = program.cases(kind).unwrap();
            if cases.len() > 1 {
                cases.swap(0, 1);
                let mut changed = base();
                changed.cases = Some(cases);
                refused(changed);
            }
        }
        if let Some(mut fields) = program.fields(kind) {
            fields[0].1 = if fields[0].1 == rava_core::Type::Bool.native_kind() {
                rava_core::Type::Int.native_kind()
            } else {
                rava_core::Type::Bool.native_kind()
            };
            let mut changed = base();
            changed.fields = Some(fields);
            refused(changed);
            let mut fields = program.fields(kind).unwrap();
            if fields.len() > 1 {
                fields.swap(0, 1);
                let mut changed = base();
                changed.fields = Some(fields);
                refused(changed);
            }
        }
    }
}
