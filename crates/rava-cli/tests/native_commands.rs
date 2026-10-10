#![cfg(target_os = "macos")]
//! `rava native plan | qualify | admit` on a configured package whose
//! recipe archives a prebuilt object with this Mac's `ar`.

mod native_support;

use native_support::*;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

impl Fixture {
    /// The fixture with the adder package below.
    fn adder() -> Self {
        let fixture = Self::new(Some(&adapter_sdk()));
        fixture.package();
        fixture
    }
    /// A configured package with one adapter: a Rava wrapper calls its bridge
    /// binding, its adapter crate is declared, and its recipe archives a
    /// prebuilt object.
    fn package(&self) {
        let project = &self.root;
        let object = project.join("native/add.o");
        fs::create_dir_all(object.parent().unwrap()).unwrap();
        fs::write(
            project.join("add.c"),
            "int rava_add(int a, int b) { return a + b; }\n",
        )
        .unwrap();
        let compiled = Command::new(Path::new(XCODE).join("usr/bin/clang"))
            .env("SDKROOT", SDK)
            .args(["-c", "-O2"])
            .arg(project.join("add.c"))
            .arg("-o")
            .arg(&object)
            .status()
            .unwrap();
        assert!(compiled.success());
        write(&project.join("native/notices.json"), b"{}\n");
        write(
            &project.join("native/Cargo.toml"),
            b"[package]\nname = \"adder-adapter\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nrava-adapter-sdk = \"1\"\nrava-adapter-bindings-adder = \"1\"\n",
        );
        write(&project.join("native/Cargo.lock"), b"version = 4\n");
        write(
            &project.join("native/src/lib.rs"),
            b"// The adder adapter.\n",
        );
        self.declaration(&self.operation("_rava_adapter_add_one", "Int", "Int"));
        write(
            &project.join("native/build-plan.json"),
            &canonical(&json!({
            "schema": "rava.native.recipe", "version": 1, "key": "adder", "target": "aarch64-apple-darwin",
            "engines": ["native", "reference"],
            "steps": [{"key": "archive", "after": [], "tool": "ar", "cwd": ".", "environment": [], "cargo": null,
                       "inputs": [{"own": "native/add.o"}], "outputs": ["lib/libadd.a"],
                       "arguments": [{"literal": "rcs"}, {"output": "lib/libadd.a"}, {"input": {"own": "native/add.o"}}]}],
            "outputs": [{"path": "lib/libadd.a", "kind": "static-archive", "max_bytes": 1 << 20}],
            "limits": {"steps": 4, "processes": 16, "concurrent_processes": 2, "cpu_seconds": 60,
                       "elapsed_seconds": 120, "memory_bytes": 1u64 << 30, "staging_bytes": 1u64 << 28,
                       "log_bytes": 1u64 << 20, "output_bytes": 1u64 << 20}})),
        );
        self.wrapper(
            "domain App\ndef add one(to value of Int) ret Int =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return call add one(to: 41)\n",
        );
        self.manifest("");
    }
    /// One authored operation with an Int-like signature.
    fn operation(&self, binding: &str, parameter: &str, result: &str) -> Value {
        json!({"key": "add-one", "bridge_binding": binding,
               "signature": {"parameters": [{"label": "value", "type": parameter}], "result": result},
               "effects": [], "grants": [], "resource_uses": [], "callback_policy": "none",
               "limits": {"input_bytes": 1024, "output_bytes": 1024, "scratch_bytes": 0, "foreign_bytes": 0,
                          "value_nodes": 8, "value_depth": 2, "work_units": 0, "callback_calls": 0,
                          "callback_depth": 0, "checkpoint_work_gap": 0},
               "contract_symbol": ["add one"]})
    }
    fn declaration(&self, operation: &Value) {
        let input = |key: &str, kind: &str, path: &str| {
            json!({"key": key, "kind": kind, "location": {"kind": "own", "path": path},
                   "dependency_keys": [], "target": "aarch64-apple-darwin", "license_record": "adder"})
        };
        write(
            &self.root.join("native/adapter.json"),
            &canonical(&json!({
            "schema": "rava.native.declaration", "version": 1, "adapter_key": "adder", "profile": "value-v1",
            "sdk_contract": 1, "owner_module": "App", "operations": [operation],
            "native_inputs": [input("crate", "rust-source", "native/Cargo.toml"),
                              input("lock", "rust-source", "native/Cargo.lock"),
                              input("object", "static-payload", "native/add.o"),
                              input("source", "rust-source", "native/src/lib.rs")],
            "prerequisites": [], "recipe_paths": ["native/build-plan.json"],
            "license_inventory_path": "native/notices.json"})),
        );
    }
    fn wrapper(&self, source: &str) {
        fs::write(self.root.join("app.rava"), source).unwrap();
    }
    /// The manifest, with extra module mappings.
    fn manifest(&self, modules: &str) {
        fs::write(self.root.join("rava.toml"), format!(
            "{PROJECT}[modules]\nApp='app.rava'\n{modules}[native]\ndeclarations=['native/adapter.json']\ninputs=['native/Cargo.lock','native/Cargo.toml','native/adapter.json','native/add.o','native/build-plan.json','native/notices.json','native/src/lib.rs']\n"
        )).unwrap();
    }
}

#[test]
fn a_native_package_plans_without_touching_ordinary_commands() {
    if !available() {
        return;
    }
    let fixture = Fixture::adder();
    // Plan: one recipe, one archive step, no process started.
    let output = fixture.native("plan", &[]);
    let planned = json_of(&output);
    assert_eq!(
        planned["success"],
        true,
        "{planned}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let adapters = planned["adapters"].as_array().unwrap();
    assert_eq!(adapters.len(), 1, "{planned}");
    assert_eq!(adapters[0]["adapter"], "adder");
    assert_eq!(
        adapters[0]["operations"][0]["bridge_binding"],
        "_rava_adapter_add_one"
    );
    let plans = planned["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0]["steps"][0]["tool"], "ar");
    // Native builds need no authorization: the command no longer exists.
    let authorize = fixture.native("authorize", &[]);
    assert!(!authorize.status.success());
    // Admission cites passing qualification evidence of exactly these
    // adapters; without it nothing is admitted (N24).
    let unqualified_root = fixture.output_root("unqualified");
    private_directory(&unqualified_root.join("evidence"));
    let unqualified = json_of(&fixture.native(
        "admit",
        &[
            "--evidence",
            unqualified_root.to_str().unwrap(),
            "--maintainer",
            OWNER,
            "--reviewer",
            OWNER,
        ],
    ));
    assert_eq!(unqualified["success"], false, "{unqualified}");
    assert!(
        unqualified["error"]
            .as_str()
            .unwrap()
            .contains("no passing qualification evidence"),
        "{unqualified}"
    );
    // Without --native-policy an ordinary lock refuses native code (Design 111).
    let mut lock = Command::new(env!("CARGO_BIN_EXE_rava"));
    let locked = lock
        .args(["lock", "--json", "--manifest"])
        .arg(fixture.root.join("rava.toml"))
        .arg("--toolchain")
        .arg(&fixture.selection)
        .env("RAVA_STANDARD_LIBRARY", &fixture.standard)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&locked.stdout),
        String::from_utf8_lossy(&locked.stderr)
    );
    assert!(!locked.status.success(), "{text}");
    assert!(text.contains("native"), "{text}");
    assert!(!fixture.root.join("rava.lock").exists());
}

/// The plan's error text: stderr carries the rendered diagnostics.
fn refusal(fixture: &Fixture) -> String {
    let output = fixture.native("plan", &[]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "{text}");
    text
}

#[test]
fn bridge_bindings_exist_only_in_their_owner_module_and_only_as_calls() {
    if !available() {
        return;
    }
    let fixture = Fixture::adder();
    // Design 61 N01: a copied wrapper in another module cannot reach the bridge.
    fs::write(
        fixture.root.join("other.rava"),
        "domain Other\ndef copied(value of Int) ret Int =\n  return call _rava_adapter_add_one(value: value)\n",
    )
    .unwrap();
    fixture.manifest("Other='other.rava'\n");
    let text = refusal(&fixture);
    assert!(text.contains("_rava_adapter_add_one"), "{text}");
    // Nor can an import alias of the owner module.
    fs::write(
        fixture.root.join("other.rava"),
        "domain Other\nimport App as A\ndef copied(value of Int) ret Int =\n  return call A._rava_adapter_add_one(value: value)\n",
    )
    .unwrap();
    let text = refusal(&fixture);
    assert!(text.contains("_rava_adapter_add_one"), "{text}");
    // A same-spelled function outside the owner module stays ordinary source.
    fs::write(
        fixture.root.join("other.rava"),
        "domain Other\ndef _rava_adapter_add_one(value of Int) ret Int =\n  return value\n",
    )
    .unwrap();
    let planned = json_of(&fixture.native("plan", &[]));
    assert_eq!(planned["success"], true, "{planned}");
    assert_eq!(
        planned["adapters"][0]["operations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    fixture.manifest("");
    // Metadata naming a binding does not reserve it: only a declaration does.
    fixture.wrapper(
        "domain App\n## @rava 1\n## Bridges to _rava_adapter_add_two.\ndef add two(to value of Int) ret Int =\n  return call _rava_adapter_add_two(value: value)\ndef main() ret Int =\n  return 1\n",
    );
    let text = refusal(&fixture);
    assert!(text.contains("_rava_adapter_add_two"), "{text}");
    // A declaration's owner is a module of its own package: naming any other
    // module reserves nothing in it and is refused.
    let path = fixture.root.join("native/adapter.json");
    let mut forged: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    forged["owner_module"] = json!("Elsewhere");
    write(&path, &canonical(&forged));
    fixture.wrapper("domain App\ndef main() ret Int =\n  return 1\n");
    let text = refusal(&fixture);
    assert!(
        text.contains("names owner module Elsewhere, which this package does not map"),
        "{text}"
    );
    fixture.declaration(&fixture.operation("_rava_adapter_add_one", "Int", "Int"));
    // A declaration of the same name in the owner module collides.
    fixture.wrapper(
        "domain App\ndef _rava_adapter_add_one(value of Int) ret Int =\n  return value\ndef main() ret Int =\n  return 1\n",
    );
    let text = refusal(&fixture);
    assert!(text.contains("reserves as a bridge binding"), "{text}");
    // The binding has no function value.
    fixture.wrapper(
        "domain App\ndef add one(to value of Int) ret Int =\n  return value\ndef main() ret Int =\n  let f be function _rava_adapter_add_one\n  return 1\n",
    );
    let text = refusal(&fixture);
    assert!(text.contains("can only be called"), "{text}");
    // Labels and types follow the declaration.
    fixture.wrapper(
        "domain App\ndef add one(to value of Int) ret Int =\n  return call _rava_adapter_add_one(number: value)\ndef main() ret Int =\n  return 1\n",
    );
    let text = refusal(&fixture);
    assert!(text.contains("number"), "{text}");
    // A declaration's source type that is not one type points at its JSON bytes.
    fixture.wrapper(
        "domain App\ndef add one(to value of Int) ret Int =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return 1\n",
    );
    fixture.declaration(&fixture.operation("_rava_adapter_add_one", "Int Int", "Int"));
    let text = refusal(&fixture);
    assert!(text.contains("is not one Rava type"), "{text}");
    assert!(text.contains("adapter.json"), "{text}");
    // A type without a value-v1 representation is refused.
    fixture.wrapper(
        "domain App\ndef add one(to value of Int) ret Set of Int =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return 1\n",
    );
    fixture.declaration(&fixture.operation("_rava_adapter_add_one", "Int", "Set of Int"));
    let text = refusal(&fixture);
    assert!(text.contains("no value-v1 representation"), "{text}");
    // N19: a value-v1 operation that requests an effect, a grant kind or a
    // resource kind is refused before any code runs, at that field.
    fixture.wrapper(
        "domain App\ndef add one(to value of Int) ret Int =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return 1\n",
    );
    for (field, value, role) in [
        ("effects", json!(["Network"]), "effect `Network`"),
        (
            "grants",
            json!([{"parameter": 0, "nominal_kind": "FileWrite", "host_operation": "write"}]),
            "grant kind `FileWrite`",
        ),
        (
            "resource_uses",
            json!([{"parameter": 0, "nominal_kind": "Stream", "use": "borrow-for-call", "host_operation": "read"}]),
            "resource kind `Stream`",
        ),
    ] {
        let mut operation = fixture.operation("_rava_adapter_add_one", "Int", "Int");
        operation[field] = value;
        fixture.declaration(&operation);
        let text = refusal(&fixture);
        assert!(text.contains(&format!("requests {role}")), "{text}");
        assert!(text.contains("adapter.json"), "{text}");
    }
}

#[test]
fn protected_and_unrepresented_layouts_stay_out_of_bridges() {
    if !available() {
        return;
    }
    let fixture = Fixture::adder();
    let bridge = |declarations: &str, result: &str| {
        fixture.wrapper(&format!(
            "domain App\n{declarations}def add one(to value of Int) ret {result} =\n  return call _rava_adapter_add_one(value: value)\ndef main() ret Int =\n  return 1\n"
        ));
        fixture.declaration(&fixture.operation("_rava_adapter_add_one", "Int", result));
    };
    // N09: the owner module's own private record keeps its layout.
    bridge("type Secret has\n  value of Int\n", "Secret");
    let planned = json_of(&fixture.native("plan", &[]));
    assert_eq!(planned["success"], true, "{planned}");
    // Another module's private record, even inside its public one, Validated
    // evidence and built-in opaque kinds cannot cross; neither can types
    // without a value-v1 layout (N10).
    fs::write(
        fixture.root.join("other.rava"),
        "domain Other\ntype Secret has\n  value of Int\npublic type Wrapper has\n  inner of Secret\n",
    )
    .unwrap();
    fixture.manifest("Other='other.rava'\n");
    for (declarations, result, expected) in [
        (
            "import Other as O\n",
            "O.Wrapper",
            "private to another module or opaque",
        ),
        (
            "rule positive for Int =\n  it > 0\n",
            "Validated of Int by positive",
            "Validated evidence cannot cross a bridge",
        ),
        ("", "Duration", "private to another module or opaque"),
        (
            "",
            "Dictionary of String to Int",
            "no value-v1 representation",
        ),
        ("", "Json", "no value-v1 representation"),
        ("", "FiniteDecimal", "no value-v1 representation"),
    ] {
        bridge(declarations, result);
        let text = refusal(&fixture);
        assert!(text.contains(expected), "{result}: {text}");
        assert!(text.contains("adapter.json"), "{result}: {text}");
    }
    // N18: a system prerequisite needs target evidence that this toolchain
    // does not have, so it is refused before anything builds.
    bridge("", "Int");
    let path = fixture.root.join("native/adapter.json");
    let mut declaration: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    declaration["prerequisites"] = json!([{"key": "zlib", "target": "aarch64-apple-darwin",
        "kind": "system-library", "linkage_name": "z", "abi": "c",
        "qualified_versions": ["1.2.12"], "detection": "declared-system-image"}]);
    write(&path, &canonical(&declaration));
    let text = refusal(&fixture);
    assert!(text.contains("declares system prerequisites"), "{text}");
}

#[test]
fn implementation_bytes_change_the_admitted_identity_but_not_the_bindings() {
    if !available() {
        return;
    }
    let fixture = Fixture::adder();
    let planned = |name: &str| {
        let directory = fixture.root.join(name);
        let planned = json_of(&fixture.native("plan", &["--output", directory.to_str().unwrap()]));
        assert_eq!(planned["success"], true, "{planned}");
        let bindings =
            String::from_utf8(fs::read(directory.join("bindings/adder/src/lib.rs")).unwrap())
                .unwrap();
        (planned["adapters"][0].clone(), bindings)
    };
    let (before, bindings) = planned("before");
    // N02: only the adapter's Rust bytes change.
    write(
        &fixture.root.join("native/src/lib.rs"),
        b"// The adder adapter, revised.\n",
    );
    let (after, revised) = planned("after");
    // The generated public roles and types and each operation's
    // representation stay; the native input digests, and with them the
    // descriptor that an admission names, change.
    assert_eq!(revised, bindings);
    assert_eq!(after["operations"], before["operations"]);
    assert_ne!(after["descriptor_digest"], before["descriptor_digest"]);
    // The adapter source an author writes against names no digest of itself.
    for digest in [&before["descriptor_digest"], &after["descriptor_digest"]] {
        assert!(!bindings.contains(digest.as_str().unwrap()));
    }
}
