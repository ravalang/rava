use super::*;
use crate::package_identity::{Digest, ModuleId, ModuleOwner};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn bytes(value: &Value) -> Vec<u8> {
    crate::canonical::encode(value, usize::MAX).unwrap()
}
fn digest(seed: &str) -> Digest {
    digest_bytes(seed.as_bytes())
}
fn limits() -> Value {
    json!({"steps": 8, "processes": 64, "concurrent_processes": 4, "cpu_seconds": 600,
           "elapsed_seconds": 600, "memory_bytes": 1u64 << 30, "staging_bytes": 1u64 << 30,
           "log_bytes": 1u64 << 20, "output_bytes": 1u64 << 24})
}
fn step(key: &str, tool: &str, after: &[&str]) -> Value {
    json!({"key": key, "after": after, "tool": tool, "arguments": [], "cwd": ".",
           "inputs": [], "outputs": [], "environment": [], "cargo": null})
}
/// A C archive recipe: compile with cc, archive with ar, index with ranlib.
fn archive_recipe() -> Value {
    let mut compile = step("compile", "cc", &[]);
    compile["inputs"] = json!([{"own": "native/add.c"}]);
    compile["outputs"] = json!(["add.o"]);
    compile["arguments"] = json!([{"literal": "-c"}, {"input": {"own": "native/add.c"}},
                                  {"literal": "-o"}, {"output": "add.o"}]);
    let mut archive = step("archive", "ar", &["compile"]);
    archive["inputs"] = json!([{"step": "compile", "path": "add.o"}]);
    archive["outputs"] = json!(["libadd.a"]);
    archive["arguments"] = json!([{"literal": "rc"}, {"output": "libadd.a"},
                                  {"input": {"step": "compile", "path": "add.o"}}]);
    let mut index = step("index", "ranlib", &["archive"]);
    index["inputs"] = json!([{"step": "archive", "path": "libadd.a"}]);
    index["outputs"] = json!(["lib/libadd.a"]);
    index["arguments"] = json!([{"input": {"step": "archive", "path": "libadd.a"}}]);
    json!({"schema": "rava.native.recipe", "version": 1, "key": "add", "target": "aarch64-apple-darwin",
           "engines": ["native", "reference"], "steps": [compile, archive, index],
           "outputs": [{"path": "lib/libadd.a", "kind": "static-archive", "max_bytes": 1 << 20}],
           "limits": limits()})
}
fn refused(value: &Value) -> NativeError {
    Recipe::read(&bytes(value)).unwrap_err()
}

#[test]
fn a_checked_recipe_reads_and_orders_steps_by_dependency_then_key() {
    let (recipe, recipe_digest) = Recipe::read(&bytes(&archive_recipe())).unwrap();
    assert_eq!(recipe_digest, digest_bytes(&bytes(&archive_recipe())));
    let order: Vec<&str> = recipe
        .execution_order()
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(order, ["compile", "archive", "index"]);
    let mut independent = archive_recipe();
    independent["steps"] = json!([step("b", "cc", &[]), step("a", "cc", &[])]);
    independent["steps"][0]["outputs"] = json!(["lib/libadd.a"]);
    let (recipe, _) = Recipe::read(&bytes(&independent)).unwrap();
    let order: Vec<&str> = recipe
        .execution_order()
        .iter()
        .map(|s| s.key.as_str())
        .collect();
    assert_eq!(order, ["a", "b"]);
}

#[test]
fn recipe_records_are_canonical_with_exact_fields() {
    let mut text = String::from_utf8(bytes(&archive_recipe())).unwrap();
    text = text.replacen('{', "{ ", 1);
    let error = Recipe::read(text.as_bytes()).unwrap_err();
    assert_eq!(error.reason, NativeReason::Integrity);
    let mut extra = archive_recipe();
    extra["unexpected"] = json!(true);
    assert_eq!(refused(&extra).reason, NativeReason::UnsupportedSchema);
    let mut missing = archive_recipe();
    missing["steps"][0].as_object_mut().unwrap().remove("cargo");
    assert_eq!(refused(&missing).reason, NativeReason::UnsupportedSchema);
    let mut schema = archive_recipe();
    schema["version"] = json!(2);
    assert_eq!(refused(&schema).reason, NativeReason::UnsupportedSchema);
    let oversized = vec![b' '; MAX_RECIPE_BYTES + 1];
    assert_eq!(
        Recipe::read(&oversized).unwrap_err().reason,
        NativeReason::BuildLimit
    );
}

#[test]
fn recipe_steps_wait_only_for_known_earlier_steps_without_cycles() {
    let mut unknown = archive_recipe();
    unknown["steps"][1]["after"] = json!(["missing"]);
    assert!(refused(&unknown).detail.contains("unknown step"));
    let mut cycle = archive_recipe();
    cycle["steps"][0]["after"] = json!(["index"]);
    assert!(refused(&cycle).detail.contains("cycle"));
    let mut own = archive_recipe();
    own["steps"][0]["after"] = json!(["compile"]);
    assert!(refused(&own).detail.contains("itself"));
    let mut unsorted = archive_recipe();
    unsorted["steps"][2]["after"] = json!(["compile", "archive"]);
    assert!(refused(&unsorted).detail.contains("sorted"));
    let mut early = archive_recipe();
    early["steps"][2]["after"] = json!([]);
    early["steps"][2]["inputs"] = json!([{"step": "archive", "path": "libadd.a"}]);
    assert!(refused(&early).detail.contains("without waiting"));
}

#[test]
fn recipe_outputs_have_one_writer_and_fit_their_limits() {
    let mut twice = archive_recipe();
    twice["steps"][1]["outputs"] = json!(["add.o"]);
    twice["steps"][1]["arguments"] = json!([]);
    assert!(refused(&twice).detail.contains("more than one writer"));
    let mut unwritten = archive_recipe();
    unwritten["outputs"][0]["path"] = json!("lib/other.a");
    assert!(refused(&unwritten).detail.contains("not written"));
    let mut large = archive_recipe();
    large["outputs"][0]["max_bytes"] = json!(1u64 << 25);
    assert!(refused(&large).detail.contains("max_bytes"));
    let mut escape = archive_recipe();
    escape["steps"][0]["outputs"] = json!(["../add.o"]);
    assert!(refused(&escape).detail.contains("contained"));
}

#[test]
fn recipes_use_registered_tools_and_cannot_set_reserved_environment() {
    let mut tool = archive_recipe();
    tool["steps"][0]["tool"] = json!("sh");
    assert!(refused(&tool).detail.contains("unregistered tool"));
    for name in [
        "PATH",
        "HOME",
        "CARGO_HOME",
        "CARGO_BUILD_RUSTFLAGS",
        "RUSTFLAGS",
        "DYLD_INSERT_LIBRARIES",
        "TZ",
    ] {
        let mut environment = archive_recipe();
        environment["steps"][0]["environment"] = json!([{"name": name, "value": "x"}]);
        assert!(refused(&environment).detail.contains("reserves"), "{name}");
    }
    let mut allowed = archive_recipe();
    allowed["steps"][0]["environment"] = json!([{"name": "OPTIMIZE", "value": ""}]);
    Recipe::read(&bytes(&allowed)).unwrap();
    let mut nul = archive_recipe();
    nul["steps"][0]["arguments"][0] = json!({"literal": "a\u{0}b"});
    assert!(refused(&nul).detail.contains("NUL"));
    let mut bindings = archive_recipe();
    bindings["steps"][0]["arguments"] = json!([{"generated_bindings": "c"}]);
    assert!(refused(&bindings).detail.contains("generated bindings"));
}

fn cargo_recipe() -> Value {
    let mut build = step("build", "cargo", &[]);
    let inputs = json!([{"own": "native/Cargo.lock"}, {"own": "native/Cargo.toml"},
                        {"own": "native/src/lib.rs"}, {"own": "native/vendor/index.json"}]);
    build["inputs"] = inputs;
    build["outputs"] = json!(["target/aarch64-apple-darwin/release/libadder.a"]);
    build["cargo"] = json!({"manifest": {"own": "native/Cargo.toml"}, "lock": {"own": "native/Cargo.lock"},
        "vendor_index": {"own": "native/vendor/index.json"}, "packages": [], "features": [],
        "default_features": true, "selected_packages": []});
    json!({"schema": "rava.native.recipe", "version": 1, "key": "adder", "target": "aarch64-apple-darwin",
           "engines": ["native", "reference"], "steps": [build],
           "outputs": [{"path": "target/aarch64-apple-darwin/release/libadder.a", "kind": "static-archive",
                        "max_bytes": 1 << 22}], "limits": limits()})
}

#[test]
fn cargo_steps_take_no_arguments_and_exact_selectors() {
    Recipe::read(&bytes(&cargo_recipe())).unwrap();
    let mut arguments = cargo_recipe();
    arguments["steps"][0]["arguments"] = json!([{"literal": "--release"}]);
    assert!(refused(&arguments).detail.contains("no arguments"));
    let mut glob = cargo_recipe();
    glob["steps"][0]["cargo"]["packages"] = json!(["adder*"]);
    assert!(refused(&glob).detail.contains("invalid selector"));
    let mut unsorted = cargo_recipe();
    unsorted["steps"][0]["cargo"]["features"] = json!(["b", "a"]);
    assert!(refused(&unsorted).detail.contains("sorted"));
    let mut unlisted = cargo_recipe();
    unlisted["steps"][0]["inputs"] = json!([{"own": "native/Cargo.toml"}]);
    assert!(
        refused(&unlisted)
            .detail
            .contains("manifest, lock and vendor index")
    );
    let mut closure = archive_recipe();
    closure["steps"][0]["cargo"] = cargo_recipe()["steps"][0]["cargo"].clone();
    assert!(refused(&closure).detail.contains("not a cargo step"));
    let mut none = cargo_recipe();
    none["steps"][0]["cargo"] = Value::Null;
    assert!(refused(&none).detail.contains("needs its cargo closure"));
}

#[test]
fn recipe_limits_stay_within_design_65_and_cover_the_steps() {
    let mut zero = archive_recipe();
    zero["limits"]["log_bytes"] = json!(0);
    assert!(refused(&zero).detail.contains("positive"));
    let mut above = archive_recipe();
    above["limits"]["processes"] = json!(1025);
    assert!(refused(&above).detail.contains("Design 65"));
    let mut steps = archive_recipe();
    steps["limits"]["steps"] = json!(2);
    assert!(refused(&steps).detail.contains("limit allows 2"));
    let mut concurrent = archive_recipe();
    concurrent["limits"]["concurrent_processes"] = json!(65);
    assert!(refused(&concurrent).detail.contains("Design 65"));
}

fn owner() -> ModuleId {
    ModuleId {
        owner: ModuleOwner::Local {
            instance: digest("instance"),
        },
        domain: "Adder".into(),
    }
}
fn host_tools() -> BTreeMap<String, Digest> {
    ["ar", "cargo", "cc", "cxx", "ranlib", "rustc"]
        .into_iter()
        .map(|key| {
            (
                key.to_string(),
                digest(if matches!(key, "cargo" | "rustc") {
                    "rust"
                } else {
                    key
                }),
            )
        })
        .collect()
}
fn plan_for(
    recipe: &Recipe,
    own: &BTreeMap<String, FileIdentity>,
    tools: &BTreeMap<String, Digest>,
) -> Result<ExecutablePlan, NativeError> {
    let recipe_digest = encode_with_digest(recipe, usize::MAX).unwrap().1;
    expand(&PlanInputs {
        recipe,
        recipe_digest: &recipe_digest,
        configuration_digest: &digest("configuration"),
        target: "aarch64-apple-darwin",
        owner: &owner(),
        own,
        dependencies: &BTreeMap::new(),
        tools,
        generated_bindings: &[],
    })
}
fn own_inputs() -> BTreeMap<String, FileIdentity> {
    BTreeMap::from([(
        "native/add.c".to_string(),
        FileIdentity {
            length: 40,
            digest: digest("add.c"),
        },
    )])
}

#[test]
fn plans_replace_inputs_and_tools_with_verified_identities() {
    let (recipe, _) = Recipe::read(&bytes(&archive_recipe())).unwrap();
    let plan = plan_for(&recipe, &own_inputs(), &host_tools()).unwrap();
    assert_eq!(
        plan.steps[0].tool,
        ToolRef {
            key: "cc".into(),
            digest: digest("cc")
        }
    );
    assert_eq!(plan.steps[0].cwd, "work");
    assert_eq!(plan.steps[0].outputs, ["work/add.o"]);
    assert_eq!(
        plan.steps[0].argv[1],
        ExpandedArgument::Input(StagedInput::Object(StagedObject {
            path: "inputs/own/native/add.c".into(),
            digest: digest("add.c"),
        }))
    );
    assert_eq!(
        plan.steps[1].inputs[0],
        StagedInput::Intermediate(StagedIntermediate {
            path: "work/add.o".into(),
            step: "compile".into()
        })
    );
    assert_eq!(plan.objects().len(), 1);
    let (encoded, plan_digest) = plan.encode().unwrap();
    assert_eq!(
        ExecutablePlan::read(&encoded).unwrap(),
        (plan.clone(), plan_digest.clone())
    );
    assert!(!String::from_utf8(encoded).unwrap().contains("/Users/"));
    // Changing an input, a tool, an argument or a limit changes the plan.
    let mut changed_input = own_inputs();
    changed_input.get_mut("native/add.c").unwrap().digest = digest("other");
    let mut changed_tools = host_tools();
    changed_tools.insert("ar".into(), digest("other ar"));
    let mut argument = archive_recipe();
    argument["steps"][0]["arguments"][0] = json!({"literal": "-O2"});
    let mut limit = archive_recipe();
    limit["limits"]["cpu_seconds"] = json!(601);
    let digests = [
        plan_for(&recipe, &changed_input, &host_tools())
            .unwrap()
            .encode()
            .unwrap()
            .1,
        plan_for(&recipe, &own_inputs(), &changed_tools)
            .unwrap()
            .encode()
            .unwrap()
            .1,
        plan_for(
            &Recipe::read(&bytes(&argument)).unwrap().0,
            &own_inputs(),
            &host_tools(),
        )
        .unwrap()
        .encode()
        .unwrap()
        .1,
        plan_for(
            &Recipe::read(&bytes(&limit)).unwrap().0,
            &own_inputs(),
            &host_tools(),
        )
        .unwrap()
        .encode()
        .unwrap()
        .1,
    ];
    assert!(digests.iter().all(|other| other != &plan_digest));
}

#[test]
fn plan_expansion_refuses_missing_inputs_tools_bindings_and_other_targets() {
    let (recipe, _) = Recipe::read(&bytes(&archive_recipe())).unwrap();
    let error = plan_for(&recipe, &BTreeMap::new(), &host_tools()).unwrap_err();
    assert_eq!(error.reason, NativeReason::InputsMissing);
    let mut tools = host_tools();
    tools.remove("ranlib");
    assert_eq!(
        plan_for(&recipe, &own_inputs(), &tools).unwrap_err().reason,
        NativeReason::InputsMissing
    );
    let mut bindings = archive_recipe();
    bindings["steps"][0]["arguments"] = json!([{"generated_bindings": "rust"}]);
    let (bindings, _) = Recipe::read(&bytes(&bindings)).unwrap();
    let error = plan_for(&bindings, &own_inputs(), &host_tools()).unwrap_err();
    assert!(error.reason == NativeReason::InputsMissing && error.detail.contains("WP05d"));
    let mut linux = archive_recipe();
    linux["target"] = json!("aarch64-unknown-linux-gnu");
    let (linux, _) = Recipe::read(&bytes(&linux)).unwrap();
    assert_eq!(
        plan_for(&linux, &own_inputs(), &host_tools())
            .unwrap_err()
            .reason,
        NativeReason::UnsupportedContext
    );
}

#[test]
fn cargo_plans_include_the_compiler_and_linker_they_start() {
    let (recipe, _) = Recipe::read(&bytes(&cargo_recipe())).unwrap();
    let own: BTreeMap<String, FileIdentity> = [
        "native/Cargo.lock",
        "native/Cargo.toml",
        "native/src/lib.rs",
        "native/vendor/index.json",
    ]
    .into_iter()
    .map(|path| {
        (
            path.to_string(),
            FileIdentity {
                length: 1,
                digest: digest(path),
            },
        )
    })
    .collect();
    let plan = plan_for(&recipe, &own, &host_tools()).unwrap();
    assert!(plan.steps[0].cargo.is_some());
    // A Cargo step also needs `ar`: build scripts such as ring's archive
    // their C objects with it.
    for missing in ["cc", "ar"] {
        let mut tools = host_tools();
        tools.remove(missing);
        assert_eq!(
            plan_for(&recipe, &own, &tools).unwrap_err().reason,
            NativeReason::InputsMissing
        );
    }
    assert_eq!(
        step_tools(&recipe.steps[0]).into_iter().collect::<Vec<_>>(),
        ["ar", "cargo", "cc", "rustc"]
    );
}

#[test]
fn timestamps_are_utc_seconds_and_round_trip() {
    for text in [
        "1970-01-01T00:00:00Z",
        "2024-02-29T23:59:59Z",
        "2026-10-04T12:30:00Z",
        "9999-12-31T23:59:59Z",
    ] {
        let time = Timestamp::parse(text).unwrap();
        assert_eq!(time.to_string(), text);
    }
    assert_eq!(
        Timestamp::parse("1970-01-02T00:00:01Z").unwrap().seconds(),
        86_401
    );
    for text in [
        "2026-02-29T00:00:00Z",
        "2026-10-04T24:00:00Z",
        "2026-10-04 12:00:00Z",
        "2026-10-04T12:00:00+01:00",
        "1969-12-31T23:59:59Z",
    ] {
        assert!(Timestamp::parse(text).is_none(), "{text}");
    }
}

fn now() -> Timestamp {
    Timestamp::parse("2026-10-04T12:00:00Z").unwrap()
}
fn later(days: u64) -> Timestamp {
    Timestamp::from_seconds(now().seconds() + days * 86_400)
}
fn admission() -> Admission {
    Admission {
        schema: ADMISSION_SCHEMA.into(),
        version: 1,
        authority: "ravalang".into(),
        policy_revision: "1".into(),
        descriptor_digest: digest("descriptor"),
        owner: owner(),
        native_closure_digest: digest("closure"),
        toolchain_digest: digest("toolchain"),
        target: "aarch64-apple-darwin".into(),
        engines: vec!["native".into(), "reference".into()],
        prerequisites_digest: digest("prerequisites"),
        evidence: vec![digest("evidence")],
        maintainer: "ravalang".into(),
        reviewer: "ravalang".into(),
        reviewed_at: now(),
        next_review: later(90),
        state: AdmissionState::Admitted,
    }
}

#[test]
fn one_identity_may_maintain_and_review_an_admission() {
    let record = admission();
    let (bytes, digest) = encode_with_digest(&record, usize::MAX).unwrap();
    assert_eq!(Admission::read(&bytes).unwrap(), (record.clone(), digest));
    let mut late = record.clone();
    late.next_review = later(91);
    assert!(Admission::read(&encode_record(&late, usize::MAX).unwrap()).is_err());
    let mut unnamed = record;
    unnamed.reviewer = String::new();
    assert!(Admission::read(&encode_record(&unnamed, usize::MAX).unwrap()).is_err());
}

#[test]
fn trust_records_are_canonical_and_checked() {
    let campaign = QualificationCampaign {
        schema: QUALIFICATION_CAMPAIGN_SCHEMA.into(),
        version: 1,
        descriptor_digest: digest("descriptor"),
        native_closure_digest: digest("closure"),
        targets: vec!["aarch64-apple-darwin".into()],
        engines: vec!["native".into(), "reference".into()],
        toolchain_digest: digest("toolchain"),
        build_plan: digest("plans"),
        harness_digest: digest("harness"),
    };
    let (bytes, campaign_digest) = encode_with_digest(&campaign, usize::MAX).unwrap();
    assert_eq!(
        QualificationCampaign::read(&bytes).unwrap(),
        (campaign.clone(), campaign_digest)
    );
    let mut one_engine = campaign;
    one_engine.engines.pop();
    assert!(QualificationCampaign::read(&encode_record(&one_engine, usize::MAX).unwrap()).is_err());
    let tools = HostTools {
        schema: HOST_TOOLS_SCHEMA.into(),
        version: 1,
        target: "aarch64-apple-darwin".into(),
        rust_toolchain: HostTool {
            key: "rust".into(),
            inventory: digest("rust"),
            root: "/rust".into(),
        },
        tools: COMPOSITION_TOOLS
            .iter()
            .map(|key| HostTool {
                key: (*key).into(),
                inventory: digest(key),
                root: "/xcode".into(),
            })
            .collect(),
        sysroot: HostTool {
            key: "sysroot".into(),
            inventory: digest("sdk"),
            root: "/sdk".into(),
        },
        sdk: HostTool {
            key: "sdk".into(),
            inventory: digest("adapter-sdk"),
            root: "/adapter-sdk".into(),
        },
    };
    let bytes = encode_record(&tools, usize::MAX).unwrap();
    let (read, _) = HostTools::read(&bytes).unwrap();
    assert_eq!(read.plan_tools(), host_tools());
    let mut relative = tools.clone();
    relative.tools[0].root = "xcode".into();
    assert!(HostTools::read(&encode_record(&relative, usize::MAX).unwrap()).is_err());
    let mut missing = tools;
    missing.tools.pop();
    assert!(HostTools::read(&encode_record(&missing, usize::MAX).unwrap()).is_err());
}

fn declaration() -> Value {
    json!({"schema": "rava.native.declaration", "version": 1, "adapter_key": "adder", "profile": "value-v1",
        "sdk_contract": 1, "owner_module": "Adder", "operations": [],
        "native_inputs": [
            {"key": "lib", "kind": "rust-source", "location": {"kind": "own", "path": "native/src/lib.rs"},
             "dependency_keys": ["manifest"], "target": null, "license_record": "adder"},
            {"key": "manifest", "kind": "data", "location": {"kind": "own", "path": "native/Cargo.toml"},
             "dependency_keys": [], "target": null, "license_record": "adder"}],
        "prerequisites": [], "recipe_paths": ["native/build-plan.json"],
        "license_inventory_path": "native/notices.json"})
}

#[test]
fn declarations_name_contained_inputs_without_cycles() {
    let (read, _) = Declaration::read(&bytes(&declaration())).unwrap();
    assert_eq!(read.recipe_paths, ["native/build-plan.json"]);
    let mut cycle = declaration();
    cycle["native_inputs"][1]["dependency_keys"] = json!(["lib"]);
    assert!(
        Declaration::read(&bytes(&cycle))
            .unwrap_err()
            .detail
            .contains("cycle")
    );
    let mut unknown = declaration();
    unknown["native_inputs"][0]["dependency_keys"] = json!(["missing"]);
    assert!(Declaration::read(&bytes(&unknown)).is_err());
    let mut contract = declaration();
    contract["sdk_contract"] = json!(2);
    assert!(
        Declaration::read(&bytes(&contract))
            .unwrap_err()
            .detail
            .contains("SDK contract 1")
    );
    let mut escape = declaration();
    escape["recipe_paths"] = json!(["../plan.json"]);
    assert!(Declaration::read(&bytes(&escape)).is_err());
}

fn limits_v1(callbacks: bool) -> Value {
    json!({"input_bytes": 1024, "output_bytes": 1024, "scratch_bytes": 0, "foreign_bytes": 0,
           "value_nodes": 64, "value_depth": 8, "work_units": 16,
           "callback_calls": if callbacks { 4 } else { 0 },
           "callback_depth": if callbacks { 1 } else { 0 }, "checkpoint_work_gap": 16})
}
fn core_type(name: &str) -> Value {
    json!({"kind": "value", "declaration": {"kind": "core", "catalog_digest": digest("catalog").as_str(),
           "name": name}, "arguments": []})
}
fn operation_v1(key: &str, binding: &str) -> Value {
    json!({"key": key, "module": "Adder", "bridge_binding": binding,
           "signature": {"parameters": [{"label": "value", "type": core_type("Int")}],
                         "result": core_type("Int")},
           "representation": digest("layout").as_str(), "effects": [], "grants": [],
           "resource_uses": [], "callback_policy": "none", "limits": limits_v1(false),
           "contract_metadata": digest("contract").as_str()})
}
fn descriptor() -> Value {
    json!({"schema": "rava.native.adapter", "version": 1,
           "owner": serde_json::to_value(owner()).unwrap(), "adapter_key": "adder",
           "profile": "value-v1",
           "sdk": {"contract": 1, "toolchain_digest": digest("toolchain").as_str(),
                   "source_digest": digest("sdk").as_str()},
           "source_manifest": digest("manifest").as_str(), "rust_lock": digest("lock").as_str(),
           "operations": [operation_v1("add", "_rava_adapter_add"),
                          operation_v1("double", "_rava_adapter_double")],
           "native_inputs": [], "prerequisites": [],
           "recipes": [{"target": "aarch64-apple-darwin", "engines": ["native", "reference"],
                        "rust_toolchain": digest("rust").as_str(),
                        "native_toolchain": digest("cc").as_str(),
                        "build_plan": digest("plan").as_str(),
                        "output_contract": digest("outputs").as_str()}],
           "license_inventory": digest("licenses").as_str()})
}
fn descriptor_refused(value: &Value) -> String {
    Descriptor::read(&bytes(value)).unwrap_err().detail
}

#[test]
fn a_descriptor_round_trips_with_its_canonical_digest() {
    let (read, read_digest) = Descriptor::read(&bytes(&descriptor())).unwrap();
    assert_eq!(read_digest, digest_bytes(&bytes(&descriptor())));
    let (encoded, encoded_digest) = read.encode().unwrap();
    assert_eq!(encoded, bytes(&descriptor()));
    assert_eq!(encoded_digest, read_digest);
    let mut unknown = descriptor();
    unknown["availability"] = json!("current");
    assert!(
        Descriptor::read(&bytes(&unknown)).is_err(),
        "availability never enters a descriptor"
    );
}

#[test]
fn descriptors_refuse_unordered_operations_shared_bindings_and_foreign_modules() {
    let mut unordered = descriptor();
    unordered["operations"] = json!([operation_v1("double", "_a"), operation_v1("add", "_b")]);
    assert!(descriptor_refused(&unordered).contains("sorted by key"));
    let mut shared = descriptor();
    shared["operations"][1]["bridge_binding"] = json!("_rava_adapter_add");
    assert!(descriptor_refused(&shared).contains("used twice"));
    let mut foreign = descriptor();
    foreign["operations"][0]["module"] = json!("Other");
    assert!(descriptor_refused(&foreign).contains("another module"));
    let mut engines = descriptor();
    engines["recipes"][0]["engines"] = json!(["native"]);
    assert!(descriptor_refused(&engines).contains("both engines"));
    let mut contract = descriptor();
    contract["sdk"]["contract"] = json!(2);
    assert!(descriptor_refused(&contract).contains("SDK contract 1"));
}

#[test]
fn value_v1_operations_are_pure_and_take_callbacks_only_as_scoped_parameters() {
    let mut effects = descriptor();
    effects["operations"][0]["effects"] = json!(["Console"]);
    assert!(descriptor_refused(&effects).contains("effects, grants or resources"));
    let callback = json!({"kind": "callback", "parameters": [{"label": "value", "type": core_type("Int")}],
                          "result": core_type("Int"), "effects": []});
    let mut unscoped = descriptor();
    unscoped["operations"][0]["signature"]["parameters"][0]["type"] = callback.clone();
    assert!(descriptor_refused(&unscoped).contains("scoped-pure"));
    let mut scoped = descriptor();
    scoped["operations"][0]["signature"]["parameters"][0]["type"] = callback.clone();
    scoped["operations"][0]["callback_policy"] = json!("scoped-pure");
    scoped["operations"][0]["limits"] = limits_v1(true);
    Descriptor::read(&bytes(&scoped)).unwrap();
    let mut returned = scoped.clone();
    returned["operations"][0]["signature"]["result"] = callback.clone();
    assert!(descriptor_refused(&returned).contains("only be a parameter"));
    let mut impure = scoped.clone();
    impure["operations"][0]["signature"]["parameters"][0]["type"]["effects"] = json!(["State"]);
    assert!(descriptor_refused(&impure).contains("pure"));
}

#[test]
fn operation_limits_follow_design_61() {
    let mut depth = descriptor();
    depth["operations"][0]["limits"]["value_depth"] = json!(257);
    assert!(descriptor_refused(&depth).contains("at most 256"));
    let mut callbacks = descriptor();
    callbacks["operations"][0]["limits"]["callback_calls"] = json!(1);
    assert!(descriptor_refused(&callbacks).contains("callback-free"));
    let mut gap = descriptor();
    gap["operations"][0]["limits"]["checkpoint_work_gap"] = json!(0);
    assert!(descriptor_refused(&gap).contains("checkpoint gap"));
    let mut wide = descriptor();
    wide["operations"][0]["limits"]["checkpoint_work_gap"] = json!(17);
    assert!(descriptor_refused(&wide).contains("checkpoint gap"));
    let mut idle = descriptor();
    idle["operations"][0]["limits"]["work_units"] = json!(0);
    idle["operations"][0]["limits"]["checkpoint_work_gap"] = json!(0);
    Descriptor::read(&bytes(&idle)).unwrap();
}
