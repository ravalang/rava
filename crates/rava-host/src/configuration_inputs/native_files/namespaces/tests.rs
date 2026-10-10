use super::super::tests::{catalog, configuration, payloads};
use super::*;
use crate::configuration_inputs::tests::Fixture;
use rava_source::configuration::CatalogAllowance;
use serde_json::{Value, json};
use std::os::unix::fs::symlink;

fn with_fixture(
    target: &str,
    change: impl FnMut(&mut Value),
    run: impl FnOnce(&Path, &BoundNativePlan<'_>),
) {
    let mut fixture = Fixture::new();
    catalog::rewrite(&mut fixture, change);
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let selected = configuration(&catalog, target);
    let locations = payloads(&fixture, &catalog, true);
    let root = locations.rows()[0].root.clone();
    for object in &catalog.record().objects {
        if let Some(data) = catalog.tool_data(&object.digest) {
            for alias in &data.aliases {
                let path = root.join(&alias.path);
                if path.symlink_metadata().is_ok() {
                    continue;
                }
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                symlink(root.join(&alias.target), &path).unwrap();
            }
        }
    }
    let stage = fixture.root.join("unused-stage");
    let plan =
        BoundNativePlan::bind(&selected, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    run(&root, &plan);
    assert!(!stage.exists());
}
const LINUX: &str = "aarch64-unknown-linux-gnu";
const MAC: &str = "aarch64-apple-darwin";
fn change_sysroot(value: &mut Value) -> bool {
    value["schema"] == "rava.tool-data-inventory"
        && value["role"] == "sysroot"
        && value["target"] == LINUX
}

#[test]
fn namespaces_observe_both_admitted_profiles_and_revalidate_without_execution() {
    for target in [LINUX, MAC] {
        with_fixture(
            target,
            |_| {},
            |_, plan| {
                let mut state =
                    ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
                assert!(std::ptr::eq(state.plan(), plan));
                assert!(state.observation_count() > 1);
                state.revalidate().unwrap();
            },
        );
    }
}

#[test]
fn file_aliases_resolve_in_filesystem_order_and_retain_intermediate_links() {
    for mode in 0..4 {
        with_fixture(
            LINUX,
            |_| {},
            |root, plan| {
                fs::remove_file(root.join("current-sysroot")).unwrap();
                fs::create_dir_all(root.join("lib/deeper")).unwrap();
                symlink("lib/deeper", root.join("hop")).unwrap();
                let target = match mode {
                    0 => "hop/../sysroot".to_owned(),
                    1 => root.join("lib/sysroot").to_str().unwrap().to_owned(),
                    2 => "lib/./sysroot".to_owned(),
                    _ => {
                        symlink("lib", root.join("middle")).unwrap();
                        "middle/sysroot".to_owned()
                    }
                };
                symlink(target, root.join("current-sysroot")).unwrap();
                let mut state =
                    ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
                state.revalidate().unwrap();
                if mode == 0 {
                    fs::remove_file(root.join("hop")).unwrap();
                    symlink("lib/./deeper", root.join("hop")).unwrap();
                } else {
                    fs::remove_file(root.join("current-sysroot")).unwrap();
                    symlink("lib/sysroot", root.join("current-sysroot")).unwrap();
                }
                assert!(state.revalidate().is_err(), "alias mode {mode}");
            },
        );
    }
}

#[test]
fn alias_cycles_escape_missing_special_targets_and_changed_kinds_reject() {
    for target in [
        "current-sysroot",
        "../outside",
        "/outside",
        "missing",
        "lib",
        "lib/sysroot/..",
        "pipe",
        "back/lib/sysroot",
    ] {
        with_fixture(
            LINUX,
            |_| {},
            |root, plan| {
                fs::remove_file(root.join("current-sysroot")).unwrap();
                if target == "back/lib/sysroot" {
                    symlink(".", root.join("back")).unwrap();
                }
                if target == "pipe" {
                    assert!(
                        std::process::Command::new("mkfifo")
                            .arg(root.join("pipe"))
                            .status()
                            .unwrap()
                            .success()
                    );
                }
                symlink(target, root.join("current-sysroot")).unwrap();
                assert!(
                    ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).is_err(),
                    "{target}"
                );
            },
        );
    }
}

#[test]
fn directory_aliases_preserve_identity_and_support_framework_queries() {
    with_fixture(
        LINUX,
        |v| {
            if change_sysroot(v) {
                v["aliases"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"kind":"directory","path":"links/Kit.framework","target":"lib"}));
                v["searches"] = json!([{"directory":"links","query":{"framework":"Kit"},"candidates":["links/Kit.framework"]}]);
            }
        },
        |root, plan| {
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            fs::write(root.join("links/unrelated"), b"ok").unwrap();
            state.revalidate().unwrap();
            fs::rename(root.join("links"), root.join("old-links")).unwrap();
            fs::create_dir(root.join("links")).unwrap();
            symlink(root.join("lib"), root.join("links/Kit.framework")).unwrap();
            assert!(state.revalidate().is_err());
        },
    );
}

#[test]
fn searches_reject_new_candidates_and_new_missing_parents_but_allow_unrelated_names() {
    for mutation in 0..5 {
        with_fixture(
            MAC,
            |_| {},
            |root, plan| {
                let mut state =
                    ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
                fs::write(root.join("usr/lib/unrelated"), b"ok").unwrap();
                state.revalidate().unwrap();
                match mutation {
                    0 => {
                        fs::write(root.join("usr/lib/libSystem.dylib"), b"new").unwrap();
                    }
                    1 => {
                        fs::write(
                            root.join(MACOS_CACHE_DIRECTORY)
                                .join("dyld_shared_cache_arm64e.100"),
                            b"unknown-family",
                        )
                        .unwrap();
                    }
                    2 => {
                        fs::write(
                            root.join(MACOS_CACHE_DIRECTORY)
                                .join("dyld_shared_cache_arm64e.01"),
                            b"new-member",
                        )
                        .unwrap();
                    }
                    3 => {
                        #[cfg(target_os = "linux")]
                        {
                            let name = OsStr::from_bytes(b"libSystem.\xff");
                            fs::write(root.join("usr/lib").join(name), b"invalid-name").unwrap();
                        }
                        #[cfg(not(target_os = "linux"))]
                        {
                            assert!(search::matches(
                                &SearchQuery::Library("System".into()),
                                b"libSystem.\xff"
                            ));
                            return;
                        }
                    }
                    _ => {
                        fs::remove_file(root.join("current-sysroot")).unwrap();
                        fs::write(root.join("current-sysroot"), b"ordinary").unwrap();
                    }
                }
                assert!(state.revalidate().is_err(), "mutation {mutation}");
            },
        );
    }
    with_fixture(
        LINUX,
        |_| {},
        |root, plan| {
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            fs::create_dir(root.join("etc")).unwrap();
            assert!(state.revalidate().is_err());
        },
    );
}

#[test]
fn empty_search_directory_keeps_its_identity_and_absent_file_membership() {
    with_fixture(
        LINUX,
        |_| {},
        |root, plan| {
            fs::create_dir(root.join("etc")).unwrap();
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            fs::write(root.join("etc/unrelated"), b"ok").unwrap();
            state.revalidate().unwrap();
            fs::write(root.join("etc/ld.so.preload"), b"added").unwrap();
            assert!(state.revalidate().is_err());
        },
    );
}

#[test]
fn namespace_receipts_and_work_admit_exact_bounds() {
    with_fixture(
        LINUX,
        |_| {},
        |_, plan| {
            let mut low = 0;
            let mut high = MAX_CONFIGURATION_BYTES;
            while low < high {
                let mid = low + (high - low) / 2;
                if ObservedNativeNamespaces::observe(plan, mid).is_ok() {
                    high = mid
                } else {
                    low = mid + 1
                }
            }
            let mut exact = ObservedNativeNamespaces::observe(plan, low).unwrap();
            exact.revalidate().unwrap();
            assert!(ObservedNativeNamespaces::observe(plan, low - 1).is_err());
            let mut low = 0;
            let mut high = MAX_WORK;
            while low < high {
                let mid = low + (high - low) / 2;
                if ObservedNativeNamespaces::observe_with(plan, MAX_CONFIGURATION_BYTES, mid)
                    .is_ok()
                {
                    high = mid
                } else {
                    low = mid + 1
                }
            }
            ObservedNativeNamespaces::observe_with(plan, MAX_CONFIGURATION_BYTES, low).unwrap();
            assert!(
                matches!(ObservedNativeNamespaces::observe_with(plan, MAX_CONFIGURATION_BYTES, low - 1), Err(LoadError::Configuration(error)) if error.kind == rava_source::configuration::ConfigurationErrorKind::Limit)
            );
        },
    );
}

#[test]
fn active_link_depth_is_distinct_from_sequential_link_count() {
    for count in [64, 65] {
        with_fixture(
            LINUX,
            |_| {},
            |root, plan| {
                fs::remove_file(root.join("current-sysroot")).unwrap();
                symlink("chain0", root.join("current-sysroot")).unwrap();
                // The declared link is the first active resolution.
                for index in 0..count - 1 {
                    let target = if index == count - 2 {
                        "lib/sysroot".to_owned()
                    } else {
                        format!("chain{}", index + 1)
                    };
                    symlink(target, root.join(format!("chain{index}"))).unwrap();
                }
                let result = ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES);
                assert_eq!(result.is_ok(), count == 64, "active depth {count}");
            },
        );
    }
    let canonical = format!("{}/value", vec!["real"; 65].join("/"));
    with_fixture(
        LINUX,
        |v| {
            if change_sysroot(v) {
                let bytes = format!("fixture payload for {canonical}");
                v["files"].as_array_mut().unwrap().push(json!({"path":canonical,"digest":crate::hash(bytes.as_bytes()),"length":bytes.len(),"executable":false}));
                v["files"]
                    .as_array_mut()
                    .unwrap()
                    .sort_unstable_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
                v["aliases"][0]["target"] = canonical.clone().into();
            }
        },
        |root, plan| {
            fs::remove_file(root.join("current-sysroot")).unwrap();
            let mut parent = root.to_path_buf();
            for _ in 0..65 {
                symlink("real", parent.join("hop")).unwrap();
                parent.push("real");
            }
            symlink(
                format!("{}/value", vec!["hop"; 65].join("/")),
                root.join("current-sysroot"),
            )
            .unwrap();
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            state.revalidate().unwrap();
        },
    );
}

#[test]
fn deep_missing_parent_appearance_and_dangling_search_directory_reject() {
    with_fixture(
        LINUX,
        |v| {
            if change_sysroot(v) {
                v["searches"] =
                    json!([{"directory":"new/deep","query":{"file":"optional"},"candidates":[]}]);
            }
        },
        |root, plan| {
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            fs::create_dir(root.join("new")).unwrap();
            assert!(state.revalidate().is_err());
            fs::remove_dir(root.join("new")).unwrap();
            symlink("missing", root.join("new")).unwrap();
            assert!(ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).is_err());
        },
    );
}

#[test]
fn selected_root_alias_uses_both_logical_and_canonical_absolute_targets() {
    let fixture = Fixture::new();
    let catalog = fixture.load(CatalogAllowance::default()).unwrap();
    let selected = configuration(&catalog, LINUX);
    let ordinary = payloads(&fixture, &catalog, true);
    let physical = ordinary.rows()[0].root.clone();
    let alias = fixture.root.join("logical root 🌱");
    symlink(&physical, &alias).unwrap();
    let locations = crate::configuration_inputs::native_plan::NativeLocations::from_rows(
        ordinary
            .rows()
            .iter()
            .map(
                |row| crate::configuration_inputs::native_plan::NativeLocation {
                    inventory: row.inventory.clone(),
                    root: alias.clone(),
                },
            )
            .collect(),
    );
    let stage = fixture.root.join("stage");
    let plan =
        BoundNativePlan::bind(&selected, &locations, &stage, MAX_CONFIGURATION_BYTES).unwrap();
    for root in [&physical, &alias] {
        let _ = fs::remove_file(physical.join("current-sysroot"));
        symlink(root.join("lib/sysroot"), physical.join("current-sysroot")).unwrap();
        let mut observed =
            ObservedNativeNamespaces::observe(&plan, MAX_CONFIGURATION_BYTES).unwrap();
        observed.revalidate().unwrap();
    }
}

#[test]
fn hard_linked_relative_aliases_in_different_parents_are_not_cycles() {
    with_fixture(
        LINUX,
        |_| {},
        |root, plan| {
            fs::create_dir(root.join("a")).unwrap();
            fs::create_dir(root.join("b")).unwrap();
            symlink("next", root.join("a/start")).unwrap();
            fs::hard_link(root.join("a/start"), root.join("b/start")).unwrap();
            symlink("../b/start", root.join("a/next")).unwrap();
            symlink("../lib/sysroot", root.join("b/next")).unwrap();
            fs::remove_file(root.join("current-sysroot")).unwrap();
            symlink("a/start", root.join("current-sysroot")).unwrap();
            let mut state =
                ObservedNativeNamespaces::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
            state.revalidate().unwrap();
        },
    );
}

#[test]
fn directory_revision_and_reopen_detect_changes_after_enumeration() {
    for replace in [false, true] {
        with_fixture(
            LINUX,
            |_| {},
            |root, plan| {
                let files = ObservedNativeFiles::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
                let (index, pinned, data) = files
                    .roots
                    .iter()
                    .enumerate()
                    .find_map(|(i, root)| {
                        let data = plan.configuration().catalog().tool_data(root.inventory)?;
                        (data.role == ToolDataRole::Library).then_some((i, root, data))
                    })
                    .unwrap();
                let mut store = Store::default();
                let mut ledger = Ledger {
                    used: files.metadata_bytes(),
                    maximum: MAX_CONFIGURATION_BYTES,
                    resource: "test",
                };
                let mut work = Work {
                    used: 0,
                    maximum: MAX_WORK,
                };
                let mut pass = Pass {
                    root: pinned,
                    index,
                    store: &mut store,
                    ledger: &mut ledger,
                    work: &mut work,
                };
                let result = pass.search_group(data, &data.searches, &mut || {
                    if replace {
                        fs::rename(root.join("lib"), root.join("old-lib")).unwrap();
                        fs::create_dir(root.join("lib")).unwrap();
                    } else {
                        fs::write(root.join("lib/unrelated"), b"changed").unwrap();
                    }
                });
                assert!(matches!(result, Err(LoadError::Changed)));
            },
        );
    }
}

#[test]
fn namespace_observation_count_and_path_bounds_are_explicit() {
    let mut store = Store::default();
    let mut ledger = Ledger {
        used: 0,
        maximum: MAX_CONFIGURATION_BYTES,
        resource: "test",
    };
    let mut work = Work {
        used: 0,
        maximum: MAX_WORK,
    };
    for i in 0..MAX_OBSERVATIONS {
        store
            .record(
                0,
                &format!("entry{i:05}"),
                state::Value::Directory((1, 1)),
                &mut ledger,
                &mut work,
            )
            .unwrap();
    }
    assert!(
        matches!(store.record(0, "extra", state::Value::Directory((1,1)), &mut ledger, &mut work), Err(LoadError::Configuration(error)) if error.limit.unwrap().resource == "native namespace observation count")
    );
    with_fixture(
        LINUX,
        |_| {},
        |_, plan| {
            for input in ["x".repeat(MAX_PATH + 1), vec!["x"; 129].join("/")] {
                let files = ObservedNativeFiles::observe(plan, MAX_CONFIGURATION_BYTES).unwrap();
                let mut store = Store::default();
                let mut ledger = Ledger {
                    used: files.metadata_bytes(),
                    maximum: MAX_CONFIGURATION_BYTES,
                    resource: "test",
                };
                let mut work = Work {
                    used: 0,
                    maximum: MAX_WORK,
                };
                let mut pass = Pass {
                    root: &files.roots[0],
                    index: 0,
                    store: &mut store,
                    ledger: &mut ledger,
                    work: &mut work,
                };
                assert!(
                    matches!(pass.resolve(&input), Err(LoadError::Configuration(error)) if error.kind == rava_source::configuration::ConfigurationErrorKind::Limit)
                );
            }
        },
    );
}
