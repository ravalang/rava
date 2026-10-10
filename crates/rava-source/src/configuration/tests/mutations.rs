//! Mutations keep all byte digests and host approvals coherent, so rejection
//! exercises semantic admission after the normal canonical input checks.
use super::*;
use serde_json::{Value, json};
use sha2::Sha256;
use std::sync::Arc;

struct Object {
    digest: String,
    kind: ObjectKind,
    value: Option<Value>,
    bytes: Vec<u8>,
}
struct Fixture {
    catalog: Value,
    objects: Vec<Object>,
}
fn encoded(value: &Value) -> Vec<u8> {
    crate::canonical::encode(value, MAX_INVENTORY_BYTES).unwrap()
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn replace(value: &mut Value, old: &str, new: &str) {
    match value {
        Value::String(text) if text == old => *text = new.into(),
        Value::Array(values) => {
            for value in values {
                replace(value, old, new);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                replace(value, old, new);
            }
        }
        _ => {}
    }
}
impl Fixture {
    fn new() -> Self {
        let (input, _) = fixture();
        Self {
            catalog: serde_json::from_slice(&input.catalog).unwrap(),
            objects: input
                .objects
                .into_iter()
                .map(|object| Object {
                    digest: object.digest.as_str().into(),
                    kind: object.kind,
                    value: serde_json::from_slice(&object.bytes).ok(),
                    bytes: object.bytes.to_vec(),
                })
                .collect(),
        }
    }
    fn object(&mut self, id: &str) -> &mut Value {
        self.objects
            .iter_mut()
            .find(|object| object.digest == id)
            .unwrap()
            .value
            .as_mut()
            .unwrap()
    }
    fn row_object(&mut self, field: &str) -> &mut Value {
        let id = self.catalog["rows"][0]["toolchain"][field]
            .as_str()
            .unwrap()
            .to_owned();
        self.object(&id)
    }
    fn finish(mut self) -> (CatalogInput, HostCatalogSelection) {
        // Rehash the acyclic record graph, including the Toolchain preimage
        // recorded by qualification. Each iteration moves updated child hashes
        // into parent records; the small independent fixture has < 12 levels.
        let mut settled = false;
        for _ in 0..64 {
            for row in self.catalog["rows"].as_array().unwrap().clone() {
                let toolchain_digest = hash(&encoded(&row["toolchain"]));
                self.object(row["qualification"].as_str().unwrap())["toolchain_digest"] =
                    toolchain_digest.into();
            }
            let mut changed = false;
            for index in 0..self.objects.len() {
                let Some(value) = &self.objects[index].value else {
                    continue;
                };
                let bytes = encoded(value);
                let next = hash(&bytes);
                if next == self.objects[index].digest {
                    continue;
                }
                changed = true;
                let previous = std::mem::replace(&mut self.objects[index].digest, next.clone());
                self.objects[index].bytes = bytes;
                replace(&mut self.catalog, &previous, &next);
                for object in &mut self.objects {
                    if let Some(value) = &mut object.value {
                        replace(value, &previous, &next);
                    }
                }
            }
            if !changed {
                settled = true;
                break;
            }
        }
        assert!(settled, "fixture dependency hashes must converge");
        self.objects
            .sort_unstable_by(|a, b| a.digest.cmp(&b.digest));
        self.catalog["objects"] = self
            .objects
            .iter()
            .map(|object| {
                json!({"digest":object.digest,"kind":object.kind.as_str(),"length":object.bytes.len()})
            })
            .collect();
        let catalog = encoded(&self.catalog);
        let approved = self.catalog["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| ApprovedCatalogRow {
                target: row["target"].as_str().unwrap().into(),
                profile: if row["profile"] == "development" {
                    BuildProfile::Development
                } else {
                    BuildProfile::Release
                },
                qualification: Digest::parse(row["qualification"].as_str().unwrap()).unwrap(),
            })
            .collect();
        let selected = HostCatalogSelection::new(
            Digest::parse(&hash(&catalog)).unwrap(),
            approved,
            MAX_CATALOG_BYTES,
        )
        .unwrap();
        let input = CatalogInput {
            catalog: Arc::from(catalog),
            objects: self
                .objects
                .into_iter()
                .map(|object| InventoryInput {
                    digest: Digest::parse(&object.digest).unwrap(),
                    kind: object.kind,
                    bytes: Arc::from(object.bytes),
                })
                .collect(),
        };
        (input, selected)
    }
    fn reject(self, field: &str) {
        let (input, selected) = self.finish();
        let error = admit_input(input, &selected, CatalogAllowance::default()).unwrap_err();
        assert_eq!(error.field, field, "{error:?}");
    }
}

#[test]
fn mutation_builder_preserves_the_admitted_catalog() {
    let (input, selected) = Fixture::new().finish();
    let (original, _) = fixture();
    assert_eq!(input.catalog, original.catalog);
    admit_input(input, &selected, CatalogAllowance::default()).unwrap();
}

#[test]
fn artifact_role_entry_mode_and_reference_bytes_are_bound() {
    let mut fixture = Fixture::new();
    fixture.row_object("runtime")["role"] = "compiler".into();
    fixture.reject("artifact identity");

    let mut fixture = Fixture::new();
    fixture.row_object("reference_runner")["entry"]["mode"] = "compiler".into();
    fixture.reject("artifact entry");

    let mut fixture = Fixture::new();
    fixture.row_object("reference_runner")["files"][0]["executable"] = false.into();
    fixture.reject("artifact files");

    let mut fixture = Fixture::new();
    fixture.row_object("reference_runner")["files"][0]["length"] = 999.into();
    fixture.reject("reference artifact");
}

#[test]
fn native_tool_image_and_data_targets_are_checked_against_each_row() {
    let mut fixture = Fixture::new();
    let id = fixture.catalog["rows"][0]["toolchain"]["native_tools"][0]["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.object(&id)["target"] = "aarch64-unknown-linux-gnu".into();
    fixture.reject("native tool");

    let mut fixture = Fixture::new();
    fixture.row_object("target_image")["target"] = "aarch64-unknown-linux-gnu".into();
    fixture.row_object("target_image")["os"]["name"] = "linux".into();
    fixture.row_object("target_image")["abi"]["family"] = "gnu".into();
    fixture.reject("target_image");

    let mut fixture = Fixture::new();
    let id = fixture.row_object("target_image")["sysroot"]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.object(&id)["target"] = "aarch64-unknown-linux-gnu".into();
    // Keep this malformed target row distinct from the fixture's valid Linux
    // sysroot while preserving the existing file/alias namespace.
    fixture.object(&id)["files"][0]["digest"] = "e".repeat(64).into();
    fixture.reject("tool data");
}

#[test]
fn driver_paths_stay_within_the_selected_row_and_require_existing_executables() {
    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["executable"]["path"] =
        "bin/missing".into();
    fixture.reject("inventory path");

    let mut fixture = Fixture::new();
    let other_tool = fixture.catalog["rows"][2]["toolchain"]["native_tools"][0]["digest"].clone();
    fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["executable"]["inventory"] =
        other_tool;
    fixture.reject("inventory path");

    let mut fixture = Fixture::new();
    let (tool, loader) = selected_loader(&mut fixture, 0);
    for identity in [&tool, &loader] {
        let file = fixture.object(identity)["files"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|file| file["path"] == "bin/ld")
            .unwrap();
        file["executable"] = false.into();
    }
    fixture.reject("inventory path");

    for (stage, argument, tag) in [(0, 3, "prefixed_path"), (1, 2, "inventory_path")] {
        let mut fixture = Fixture::new();
        fixture.row_object("profile_settings")["driver_commands"][stage]["commands"][0]["arguments"]
            [argument][tag]["path"] = "lib/missing".into();
        fixture.reject("inventory path");
    }
}

#[test]
fn configuration_policy_and_catalog_closure_are_enforced() {
    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["compile"]["arguments"][1]["literal"] = "-O3".into();
    fixture.reject("compile");

    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["environment"][4]["value"]["inventory_path"]["path"] =
        "lib/sysroot".into();
    fixture.reject("environment");

    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["profile"] = "release".into();
    fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["arguments"][1]["literal"] =
        "--output".into();
    fixture.reject("profile_settings");

    let mut fixture = Fixture::new();
    let bytes = b"extra unreachable qualification evidence\n".to_vec();
    fixture.objects.push(Object {
        digest: hash(&bytes),
        kind: ObjectKind::Evidence,
        value: None,
        bytes,
    });
    fixture.reject("objects");
}

#[test]
fn exact_record_fields_tags_and_canonical_scalars_are_required() {
    let mut fixture = Fixture::new();
    fixture.row_object("runtime")["unexpected"] = true.into();
    fixture.reject("record fields");

    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["arguments"][0]["literal"] =
        "extra tag".into();
    fixture.reject("argument");

    let mut fixture = Fixture::new();
    fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["arguments"][0]["slot"] =
        "unknown-slot".into();
    fixture.reject("slot");
}

#[test]
fn typed_directories_require_exact_flags_role_membership_and_namespace_authority() {
    for (case, field) in [
        (0, "directory flag"),
        (1, "directory role"),
        (2, "directory membership"),
        (3, "directory flag"),
        (4, "link search"),
        (5, "directory flag"),
    ] {
        let mut fixture = Fixture::new();
        let settings = fixture.row_object("profile_settings");
        match case {
            0 => {
                settings["driver_commands"][0]["commands"][0]["arguments"][4] =
                    json!({"literal":"--other"})
            }
            1 => {
                settings["driver_commands"][0]["commands"][0]["arguments"][5]["inventory_directory"]
                    ["role"] = "resource".into()
            }
            2 => {
                settings["driver_commands"][1]["commands"][0]["arguments"][5]["prefixed_directory"]
                    ["path"] = "li".into()
            }
            3 => {
                settings["driver_commands"][1]["commands"][0]["arguments"][5]["prefixed_directory"]
                    ["prefix"] = "-Lunexpected".into()
            }
            4 => {
                settings["driver_commands"][1]["commands"][0]["arguments"]
                    .as_array_mut()
                    .unwrap()
                    .remove(5);
            }
            5 => {
                settings["driver_commands"][1]["commands"][0]["arguments"][5] =
                    json!({"literal":"-L/usr/local/lib"})
            }
            _ => unreachable!(),
        }
        // A changed role still carries its matching flag, so it reaches role admission.
        if case == 1 {
            settings["driver_commands"][0]["commands"][0]["arguments"][4] =
                json!({"literal":"-resource-dir"});
        }
        fixture.reject(field);
    }
}

#[test]
fn required_image_prerequisite_cannot_use_an_empty_search_only_inventory() {
    let mut fixture = Fixture::new();
    let id = fixture.row_object("target_image")["prerequisites"][1]["inventory"]
        .as_str()
        .unwrap()
        .to_owned();
    let data = fixture.object(&id);
    data["files"] = json!([]);
    data["searches"] = json!([{ "directory":"lib", "query":{"file":"library"}, "candidates":[]}]);
    fixture.reject("prerequisite files");
}

#[test]
fn file_prefixes_cannot_supply_directory_authority() {
    for prefix in [
        "-L",
        "-F",
        "--sysroot=",
        "-isysroot",
        "-syslibroot",
        "-resource-dir=",
    ] {
        let mut fixture = Fixture::new();
        fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["arguments"]
            [3]["prefixed_path"]["prefix"] = prefix.into();
        fixture.reject("prefix");
    }
}

#[test]
fn all_joined_directory_literals_require_typed_operands() {
    for literal in [
        "-L/tmp/lib",
        "-F/tmp/frameworks",
        "-isysroot/tmp/sdk",
        "-syslibroot/tmp/sdk",
        "--sysroot=/tmp/sdk",
        "-resource-dir=/tmp/clang",
    ] {
        let mut fixture = Fixture::new();
        fixture.row_object("profile_settings")["driver_commands"][0]["commands"][0]["arguments"]
            [0] = json!({"literal":literal});
        fixture.reject("directory flag");
    }
}

#[test]
fn selected_configured_driver_flags_are_exact_for_both_stages() {
    for stage in ["compile", "link"] {
        for case in 0..4 {
            let mut fixture = Fixture::new();
            let args = fixture.row_object("profile_settings")[stage]["arguments"]
                .as_array_mut()
                .unwrap();
            match case {
                0 => {
                    args.remove(0);
                }
                1 => args[1] = json!({"literal":"--target=aarch64-unknown-linux-gnu"}),
                2 => args.insert(0, json!({"literal":"--no-default-config"})),
                3 => args[0] = json!({"literal":"--no-default-config-file"}),
                _ => unreachable!(),
            }
            fixture.reject(stage);
        }
    }
}

#[test]
fn linux_linker_selection_and_search_suppression_are_exact() {
    for case in 0..7 {
        let mut fixture = Fixture::new();
        let id = fixture.catalog["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["target"] == "aarch64-unknown-linux-gnu")
            .unwrap()["toolchain"]["profile_settings"]
            .as_str()
            .unwrap()
            .to_owned();
        let settings = fixture.object(&id);
        match case {
            0 => settings["link"]["arguments"][11]["prefixed_path"]["path"] = "bin/cc".into(),
            1 => settings["link"]["arguments"][12] = json!({"literal":"-nostdlib"}),
            2 => {
                settings["link"]["arguments"].as_array_mut().unwrap().pop();
            }
            3 | 4 => {
                let args = settings["driver_commands"][1]["commands"][0]["arguments"]
                    .as_array_mut()
                    .unwrap();
                if case == 3 {
                    args.pop();
                } else {
                    args.push(json!({"literal":"-nostdlib"}));
                }
            }
            5 => {
                settings["driver_commands"][1]["commands"][0]["arguments"]
                    .as_array_mut()
                    .unwrap()
                    .remove(5);
            }
            6 => settings["driver_commands"][1]["commands"][0]["arguments"]
                .as_array_mut()
                .unwrap()
                .extend([json!({"literal":"-framework"}), json!({"literal":"AppKit"})]),
            _ => unreachable!(),
        }
        fixture.reject(match case {
            0..=2 => "link",
            3..=4 => "driver target",
            // Removing the only -L operand first leaves its retained search
            // inventory without a matching directory authority.
            5 => "search authority",
            _ => "link search",
        });
    }
}

#[test]
fn expanded_driver_selectors_reject_missing_repeated_and_wrong_targets() {
    for (stage, flag, wrong) in [
        (0, "-triple", "x86_64-apple-macosx27"),
        (1, "-arch", "x86_64"),
        (1, "-platform_version", "ios"),
    ] {
        for case in 0..3 {
            let mut fixture = Fixture::new();
            let args = fixture.row_object("profile_settings")["driver_commands"][stage]["commands"]
                [0]["arguments"]
                .as_array_mut()
                .unwrap();
            let i = args.iter().position(|v| v["literal"] == flag).unwrap();
            match case {
                0 => {
                    args.remove(i);
                }
                1 => args[i + 1] = json!({"literal":wrong}),
                2 => args.extend([json!({"literal":flag}), args[i + 1].clone()]),
                _ => unreachable!(),
            }
            fixture.reject("driver target");
        }
    }
    let mut fixture = Fixture::new();
    let commands = fixture.row_object("profile_settings")["driver_commands"][0]["commands"]
        .as_array_mut()
        .unwrap();
    commands.push(commands[0].clone());
    fixture.reject("driver_commands");
}

#[test]
fn configured_and_expanded_searches_have_exact_order_and_suppression() {
    for case in 0..4 {
        let mut fixture = Fixture::new();
        let settings = fixture.row_object("profile_settings");
        match case {
            0 => settings["link"]["arguments"]
                .as_array_mut()
                .unwrap()
                .swap(8, 9),
            1 => settings["link"]["arguments"][7] = json!({"literal":"-Wl,-other"}),
            2 => settings["driver_commands"][1]["commands"][0]["arguments"]
                .as_array_mut()
                .unwrap()
                .swap(5, 6),
            3 => {
                let args = settings["driver_commands"][1]["commands"][0]["arguments"]
                    .as_array_mut()
                    .unwrap();
                let at = args.iter().position(|v| v["literal"] == "-Z").unwrap();
                args.remove(at);
            }
            _ => unreachable!(),
        }
        fixture.reject(match case {
            0 | 1 => "link",
            2 => "link search",
            _ => "driver target",
        });
    }
}

#[test]
fn framework_searches_are_required_precisely_for_expanded_requests() {
    for complete in [false, true] {
        let mut fixture = Fixture::new();
        let sdk = fixture.row_object("target_image")["sysroot"]
            .as_str()
            .unwrap()
            .to_owned();
        let data = fixture.object(&sdk);
        let mut file = data["files"][0].clone();
        file["path"] = "System/Library/Frameworks/AppKit.framework/AppKit.tbd".into();
        data["files"].as_array_mut().unwrap().push(file);
        data["files"]
            .as_array_mut()
            .unwrap()
            .sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        let searches = data["searches"].as_array_mut().unwrap();
        searches.extend([
            json!({"directory":"Library/Frameworks","query":{"framework":"AppKit"},"candidates":[]}),
            json!({"directory":"System/Library/Frameworks","query":{"framework":"AppKit"},"candidates":["System/Library/Frameworks/AppKit.framework"]}),
        ]);
        searches.sort_by(|a, b| {
            a["directory"]
                .as_str()
                .cmp(&b["directory"].as_str())
                .then_with(|| encoded(&a["query"]).cmp(&encoded(&b["query"])))
        });
        let directories=["Library/Frameworks","System/Library/Frameworks"].map(|path|
            json!({"prefixed_directory":{"prefix":"-F","inventory":sdk,"path":path,"role":"framework-search"}}));
        let settings = fixture.row_object("profile_settings");
        settings["driver_commands"][1]["commands"][0]["arguments"]
            .as_array_mut()
            .unwrap()
            .extend([json!({"literal":"-framework"}), json!({"literal":"AppKit"})]);
        if complete {
            settings["link"]["arguments"]
                .as_array_mut()
                .unwrap()
                .extend(directories.clone());
            settings["driver_commands"][1]["commands"][0]["arguments"]
                .as_array_mut()
                .unwrap()
                .extend(directories);
            let (input, selection) = fixture.finish();
            admit_input(input, &selection, CatalogAllowance::default()).unwrap();
        } else {
            fixture.reject("link");
        }
    }
}

#[test]
fn linux_loader_namespace_binds_role_and_exact_tool_files() {
    for mutation in 0..3 {
        let mut fixture = Fixture::new();
        let tool = fixture.catalog["rows"][2]["toolchain"]["native_tools"][0]["digest"]
            .as_str()
            .unwrap()
            .to_owned();
        let loader = fixture.object(&tool)["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["key"] == "loader")
            .unwrap()["inventory"]
            .as_str()
            .unwrap()
            .to_owned();
        match mutation {
            0 => {
                fixture.object(&loader)["role"] = "library".into();
            }
            1 => {
                fixture.object(&loader)["files"][0]["digest"] = "d".repeat(64).into();
            }
            _ => {
                fixture.object(&tool)["data"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|row| row["key"] != "loader");
            }
        }
        fixture.reject(if mutation == 0 {
            "tool data"
        } else {
            "loader namespace"
        });
    }
}

fn linux_loader(fixture: &mut Fixture) -> (String, String) {
    selected_loader(fixture, 2)
}

fn selected_loader(fixture: &mut Fixture, row: usize) -> (String, String) {
    let tool = fixture.catalog["rows"][row]["toolchain"]["native_tools"][0]["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let loader = fixture.object(&tool)["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["key"] == "loader")
        .unwrap()["inventory"]
        .as_str()
        .unwrap()
        .to_owned();
    (tool, loader)
}

fn loader_file(fixture: &mut Fixture, tool: &str, loader: &str, path: &str) {
    let file = json!({"path":path,"length":3,"digest":"a".repeat(64),"executable":false});
    for identity in [tool, loader] {
        let files = fixture.object(identity)["files"].as_array_mut().unwrap();
        files.push(file.clone());
        files.sort_unstable_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    }
}

#[test]
fn linux_loader_policy_accepts_cache_presence_and_absence() {
    for present in [false, true] {
        let mut fixture = Fixture::new();
        let (tool, loader) = linux_loader(&mut fixture);
        if present {
            loader_file(&mut fixture, &tool, &loader, "etc/ld.so.cache");
            fixture.object(&loader)["searches"][0]["candidates"] = json!(["etc/ld.so.cache"]);
        }
        let (input, selected) = fixture.finish();
        admit_input(input, &selected, CatalogAllowance::default()).unwrap();
    }
}

#[test]
fn linux_loader_policy_requires_the_exact_pair_and_absent_preload() {
    for mutation in 0..6 {
        let mut fixture = Fixture::new();
        let (tool, loader) = linux_loader(&mut fixture);
        match mutation {
            0 => fixture.object(&loader)["searches"] = json!([]),
            1 => {
                fixture.object(&loader)["searches"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            2 => fixture.object(&loader)["searches"][0]["query"] = json!({"file":"ld.so.cachf"}),
            3 => {
                for search in fixture.object(&loader)["searches"].as_array_mut().unwrap() {
                    search["directory"] = "etc2".into();
                }
            }
            4 => {
                fixture.object(&loader)["searches"][1]["query"] = json!({"library":"ld.so.preload"})
            }
            _ => {
                loader_file(&mut fixture, &tool, &loader, "etc/ld.so.preload");
                fixture.object(&loader)["searches"][1]["candidates"] = json!(["etc/ld.so.preload"]);
            }
        }
        fixture.reject(if mutation == 4 {
            "search role"
        } else {
            "loader policy"
        });
    }
}

#[test]
fn a_target_prerequisite_cannot_grant_loader_policy_search_authority() {
    let mut fixture = Fixture::new();
    let (_, loader) = linux_loader(&mut fixture);
    let mut value = fixture.object(&loader).clone();
    value["aliases"] = json!([{"path":"cached-cc","target":"bin/cc","kind":"file"}]);
    let bytes = encoded(&value);
    let identity = hash(&bytes);
    fixture.objects.push(Object {
        digest: identity.clone(),
        kind: ObjectKind::ToolData,
        value: Some(value),
        bytes,
    });
    let image = fixture.catalog["rows"][2]["toolchain"]["target_image"]
        .as_str()
        .unwrap()
        .to_owned();
    let loader = fixture.object(&image)["prerequisites"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|entry| entry["key"] == "loader")
        .unwrap();
    loader["inventory"] = identity.into();
    fixture.reject("search authority");
}

#[test]
fn macos_cache_policy_retains_every_absent_query_and_regular_present_member() {
    let mut fixture = Fixture::new();
    let (tool, loader) = selected_loader(&mut fixture, 0);
    let data = fixture.object(&loader);
    assert_eq!(data["searches"].as_array().unwrap().len(), 400);
    let directory = data["searches"][0]["directory"]
        .as_str()
        .unwrap()
        .to_owned();
    let member = format!("{directory}/dyld_shared_cache_arm64e.01");
    loader_file(&mut fixture, &tool, &loader, &member);
    fixture.object(&loader)["searches"][1]["candidates"] = json!([member]);
    let (input, selected) = fixture.finish();
    admit_input(input, &selected, CatalogAllowance::default()).unwrap();
}

#[test]
fn macos_cache_policy_rejects_missing_changed_and_unsupported_family_queries() {
    for mutation in 0..5 {
        let mut fixture = Fixture::new();
        let (tool, loader) = selected_loader(&mut fixture, 0);
        let directory = fixture.object(&loader)["searches"][0]["directory"]
            .as_str()
            .unwrap()
            .to_owned();
        match mutation {
            0 => {
                fixture.object(&loader)["searches"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            1 => {
                fixture.object(&loader)["searches"][398]["query"] =
                    json!({"file":"dyld_shared_cache_arm64e.mapx"})
            }
            2 => {
                // Move every query together, preserving its canonical order.
                for search in fixture.object(&loader)["searches"].as_array_mut().unwrap() {
                    search["directory"] = format!("{directory}/other").into();
                    search["candidates"] = json!([]);
                }
            }
            3 => {
                let base = format!("{directory}/dyld_shared_cache_arm64e");
                for identity in [&tool, &loader] {
                    fixture.object(identity)["files"]
                        .as_array_mut()
                        .unwrap()
                        .retain(|file| file["path"] != base);
                }
                fixture.object(&loader)["searches"][0]["candidates"] = json!([]);
            }
            _ => loader_file(
                &mut fixture,
                &tool,
                &loader,
                &format!("{directory}/dyld_shared_cache_arm64e.100"),
            ),
        }
        fixture.reject("loader policy");
    }
}

#[test]
fn macos_cache_prerequisite_names_and_inventory_are_joined_to_the_selected_loader() {
    for mutation in 0..2 {
        let mut fixture = Fixture::new();
        let (_, loader) = selected_loader(&mut fixture, 0);
        let replacement = if mutation == 0 {
            let mut value = fixture.object(&loader).clone();
            value["aliases"] = json!([{"path":"cached-cc","target":"bin/cc","kind":"file"}]);
            let bytes = encoded(&value);
            let digest = hash(&bytes);
            fixture.objects.push(Object {
                digest: digest.clone(),
                kind: ObjectKind::ToolData,
                value: Some(value),
                bytes,
            });
            Some(digest)
        } else {
            None
        };
        let data = fixture.row_object("target_image")["prerequisites"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["key"] == "loader")
            .unwrap();
        if let Some(digest) = replacement {
            data["inventory"] = digest.into();
        } else {
            data["names"] = json!(["logical-loader"]);
        }
        fixture.reject("loader prerequisite");
    }
}

#[test]
fn macos_loader_absence_names_and_queries_are_one_to_one() {
    for mutation in 0..8 {
        let mut fixture = Fixture::new();
        let (tool, loader) = selected_loader(&mut fixture, 0);
        let image = fixture.catalog["rows"][0]["toolchain"]["target_image"]
            .as_str()
            .unwrap()
            .to_owned();
        match mutation {
            0 => {
                fixture.object(&image)["prerequisites"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|p| p["key"] != "loader-absence");
            }
            1 => {
                fixture.object(&loader)["searches"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            2 => {
                fixture.object(&loader)["searches"][399]["query"] = json!({"file":"other.dylib"});
            }
            3 => {
                loader_file(&mut fixture, &tool, &loader, "usr/lib/optional.dylib");
                fixture.object(&loader)["searches"][399]["candidates"] =
                    json!(["usr/lib/optional.dylib"]);
            }
            4..=6 => {
                let p = fixture.object(&image)["prerequisites"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|p| p["key"] == "loader-absence")
                    .unwrap();
                p["names"] = json!([match mutation {
                    4 => "usr/lib/optional.dylib",
                    5 => "/usr/lib/../optional.dylib",
                    _ => "/usr/lib/optional\u{0001}.dylib",
                }]);
            }
            _ => {
                let mut value = fixture.object(&loader).clone();
                value["aliases"] = json!([{"path":"cached-cc","target":"bin/cc","kind":"file"}]);
                let bytes = encoded(&value);
                let identity = hash(&bytes);
                fixture.objects.push(Object {
                    digest: identity.clone(),
                    kind: ObjectKind::ToolData,
                    value: Some(value),
                    bytes,
                });
                fixture.object(&image)["prerequisites"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|p| p["key"] == "loader-absence")
                    .unwrap()["inventory"] = identity.into();
            }
        }
        fixture.reject(if mutation >= 4 {
            "loader absence"
        } else {
            "loader policy"
        });
    }
}

#[test]
fn macos_loader_accepts_absence_at_root_and_an_empty_absence_set() {
    for at_root in [false, true] {
        let mut fixture = Fixture::new();
        let (_, loader) = selected_loader(&mut fixture, 0);
        if at_root {
            let searches = fixture.object(&loader)["searches"].as_array_mut().unwrap();
            searches.pop();
            searches.insert(
                0,
                json!({"directory":"","query":{"file":"optional.dylib"},"candidates":[]}),
            );
            fixture.row_object("target_image")["prerequisites"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|p| p["key"] == "loader-absence")
                .unwrap()["names"] = json!(["/optional.dylib"]);
        } else {
            fixture.object(&loader)["searches"]
                .as_array_mut()
                .unwrap()
                .pop();
            fixture.row_object("target_image")["prerequisites"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p["key"] != "loader-absence");
        }
        let (input, selected) = fixture.finish();
        admit_input(input, &selected, CatalogAllowance::default()).unwrap();
    }
}

fn profiled_bridge_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(fixture_root().join("../../stdlib/bridge-dependencies.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest["profiles"].as_array().unwrap().len(), 3);
    fixture.row_object("private_bridge")["profiles"] = manifest["profiles"].clone();
    fixture
}

#[test]
fn bridge_profiles_keep_legacy_admission_and_exact_profile_bytes() {
    let (input, selected) = Fixture::new().finish();
    admit_input(input, &selected, CatalogAllowance::default()).unwrap();
    let (input, selected) = profiled_bridge_fixture().finish();
    let bridge = input
        .objects
        .iter()
        .find(|o| o.kind == ObjectKind::PrivateBridge)
        .unwrap();
    let original = bridge.bytes.clone();
    let value: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(value["profiles"][0]["module"], "Rava.Pattern");
    assert_eq!(value["profiles"][1]["module"], "Rava.Url");
    assert_eq!(value["profiles"][2]["module"], "Rava.Console");
    let admitted = admit_input(input, &selected, CatalogAllowance::default()).unwrap();
    let retained = admitted
        .record()
        .objects
        .iter()
        .find(|o| o.kind == ObjectKind::PrivateBridge)
        .unwrap();
    assert_eq!(retained.digest.as_str(), hash(&original));
}

#[test]
fn bridge_profiles_reject_malformed_present_metadata() {
    let profiles = profiled_bridge_fixture().row_object("private_bridge")["profiles"].clone();
    let mut bad = vec![Value::Null, json!({}), json!([null])];
    for key in ["module", "profile", "unicode", "engines"] {
        let mut value = profiles.clone();
        value[0].as_object_mut().unwrap().remove(key);
        bad.push(value);
        let mut value = profiles.clone();
        value[0][key] = Value::Null;
        bad.push(value);
    }
    let mut value = profiles.clone();
    value[0]["extra"] = true.into();
    bad.push(value);
    for key in ["name", "version"] {
        let mut value = profiles.clone();
        value[0]["engines"][0].as_object_mut().unwrap().remove(key);
        bad.push(value);
        let mut value = profiles.clone();
        value[0]["engines"][0][key] = 1.into();
        bad.push(value);
    }
    let mut value = profiles.clone();
    value[0]["engines"][0]["extra"] = true.into();
    bad.push(value);
    let mut value = profiles;
    value[0]["engines"] = json!([null]);
    bad.push(value);
    for profiles in bad {
        let mut fixture = profiled_bridge_fixture();
        fixture.row_object("private_bridge")["profiles"] = profiles;
        let (input, selected) = fixture.finish();
        assert_eq!(
            admit_input(input, &selected, CatalogAllowance::default())
                .unwrap_err()
                .kind,
            ConfigurationErrorKind::Shape
        );
    }
}

#[test]
fn bridge_profiles_enforce_counts_utf8_bytes_and_original_identity() {
    let profiles = profiled_bridge_fixture().row_object("private_bridge")["profiles"].clone();
    let mut oversized = vec![json!(vec![profiles[0].clone(); 257])];
    let mut value = profiles.clone();
    value[0]["engines"] = json!(vec![profiles[0]["engines"][0].clone(); MAX_OBJECTS + 1]);
    oversized.push(value);
    for key in ["module", "profile", "unicode"] {
        let mut value = profiles.clone();
        value[0][key] = "é".repeat(MAX_STRING_BYTES / 2 + 1).into();
        oversized.push(value);
    }
    for key in ["name", "version"] {
        let mut value = profiles.clone();
        value[0]["engines"][0][key] = "é".repeat(MAX_STRING_BYTES / 2 + 1).into();
        oversized.push(value);
    }
    for profiles in oversized {
        let mut fixture = profiled_bridge_fixture();
        fixture.row_object("private_bridge")["profiles"] = profiles;
        let (input, selected) = fixture.finish();
        assert_eq!(
            admit_input(input, &selected, CatalogAllowance::default())
                .unwrap_err()
                .kind,
            ConfigurationErrorKind::Limit
        );
    }
    let (original, _) = profiled_bridge_fixture().finish();
    let header: Value = serde_json::from_slice(&original.catalog).unwrap();
    for remove in [false, true] {
        let mut fixture = profiled_bridge_fixture();
        if remove {
            fixture
                .row_object("private_bridge")
                .as_object_mut()
                .unwrap()
                .remove("profiles");
        } else {
            fixture.row_object("private_bridge")["profiles"][0]["unicode"] = "changed".into();
        }
        let (input, selected) = fixture.finish();
        let identity = CompilerIdentity {
            release_version: header["release_version"].as_str().unwrap(),
            language_profile: header["language_profile"].as_str().unwrap(),
            compiler: header["compiler"].as_str().unwrap(),
            core_catalog: header["core_catalog"].as_str().unwrap(),
            private_bridge: header["private_bridge"].as_str().unwrap(),
            standard_bundle: header["expected_standard_bundle_digest"].as_str().unwrap(),
        };
        assert!(
            CheckedToolchainCatalog::admit(input, &selected, identity, CatalogAllowance::default())
                .is_err()
        );
    }
}
