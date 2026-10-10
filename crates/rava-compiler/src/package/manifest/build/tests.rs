use super::*;
use crate::package::external::MAX_METADATA_BYTES;
use rava_source::{
    SourceLimit, SourceStore,
    configuration::{ConfigurationSelection, MAX_CONFIGURATION_BYTES},
};
use std::sync::Arc;

use crate::configuration_fixture;

const PROJECT: &str = "# café 🌱\n[project]\nname='Builds'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
const LAYOUT: &str = "[modules]\nApplication='src/main.rava'\n'Application.Layout'='src/layout.rava'\n[standard]\nmodules=['Rava.String']\n[build]\nschema=1\nfeatures=['compact']\n[[build.configurations]]\nname='mac-standard'\ntarget='aarch64-apple-darwin'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='mac-compact'\ntarget='aarch64-apple-darwin'\nfeatures=['compact']\nprofile='development'\n[build.modules.'Application.Layout']\nalternatives=[{configuration='mac-standard',path='src/layout.rava'},{configuration='mac-compact',path='src/layout_compact.rava'}]\n";
fn snapshot(text: &str) -> Arc<SourceSnapshot> {
    let mut store = SourceStore::default();
    store
        .add("other", b"unrelated", SourceLimit::default())
        .unwrap();
    store
        .add("rava.toml", text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn source(extra: &str) -> Arc<SourceSnapshot> {
    snapshot(&format!("{PROJECT}{extra}"))
}
fn checked(extra: &str) -> BuildManifest {
    BuildManifest::parse(&source(extra), 0).unwrap()
}
fn selected(
    name: Option<&str>,
    features: &[&str],
    target: &str,
    profile: BuildProfile,
) -> CheckedConfiguration {
    configuration_fixture::catalog(crate::package::hash)
        .select(
            ConfigurationSelection {
                root_configuration: name,
                root_features: features,
                target,
                profile,
            },
            MAX_CONFIGURATION_BYTES,
        )
        .unwrap()
}
fn selection(name: Option<&str>, features: &[&str]) -> CheckedConfiguration {
    selected(name, features, TARGETS[0], BuildProfile::Development)
}
fn reject(extra: &str) -> Diagnostic {
    let source = source(extra);
    let error = BuildManifest::parse(&source, 0).unwrap_err();
    assert!(!error.labels.is_empty(), "{error:?}");
    for label in &error.labels {
        source.slice(label.span).unwrap();
    }
    error.explanation.as_ref().unwrap().validate().unwrap();
    error
}
fn mutate(action: impl FnOnce(&mut Value)) -> String {
    let mut value: Value = LAYOUT.parse().unwrap();
    action(&mut value);
    toml::to_string(&value).unwrap()
}
#[test]
fn ordinary_manifest_stays_guarded_and_explicit_selection_has_no_default() {
    let plain = checked("[modules]\nApp='app.rava'\n");
    assert!(plain.build().is_none());
    let c = configuration_fixture::configuration(crate::package::hash);
    assert_eq!(
        plain
            .select(&c, LocalRole::Application)
            .unwrap()
            .modules()
            .collect::<Vec<_>>(),
        [("App", "app.rava")]
    );
    assert!(
        plain
            .select(
                &selection(Some("mac-standard"), &[]),
                LocalRole::Application
            )
            .is_err()
    );
    assert!(
        plain
            .select(
                &selection(Some("feature-row"), &["compact"]),
                LocalRole::Application
            )
            .is_err()
    );
    assert!(
        plain
            .select(
                &selection(Some("root-row"), &["compact"]),
                LocalRole::Dependency
            )
            .is_ok()
    );
    let source = source(LAYOUT);
    assert_eq!(Manifest::parse(&source).unwrap_err().code, "E_MANIFEST");
    let built = BuildManifest::parse(&source, 0).unwrap();
    assert!(built.select(&c, LocalRole::Application).is_err());
    assert!(
        built
            .select(&selection(Some("unknown"), &[]), LocalRole::Application)
            .is_err()
    );
}
#[test]
fn layout_selects_borrowed_rows_and_keeps_all_sources_and_standard_admission() {
    let manifest = checked(LAYOUT);
    assert_eq!(manifest.manifest().standard, ["Rava.String"]);
    assert_eq!(manifest.build().unwrap().features(), ["compact"]);
    assert_eq!(manifest.build().unwrap().configurations().len(), 2);
    assert_eq!(
        manifest
            .sources()
            .iter()
            .map(|s| (s.domain(), s.path()))
            .collect::<Vec<_>>(),
        [
            ("Application.Layout", "src/layout.rava"),
            ("Application.Layout", "src/layout_compact.rava"),
            ("Application", "src/main.rava"),
        ]
    );
    for (name, features, path) in [
        ("mac-standard", &[][..], "src/layout.rava"),
        ("mac-compact", &["compact"][..], "src/layout_compact.rava"),
    ] {
        let c = selection(Some(name), features);
        let selected = manifest.select(&c, LocalRole::Application).unwrap();
        let row = selected.configuration().unwrap();
        assert_eq!(row.name(), name);
        assert_eq!(row.target(), TARGETS[0]);
        assert_eq!(row.profile(), BuildProfile::Development);
        assert_eq!(row.features(), features);
        assert_eq!(
            selected.modules().collect::<Vec<_>>(),
            [
                ("Application", "src/main.rava"),
                ("Application.Layout", path)
            ]
        );
        assert_eq!(manifest.sources().len(), 3);
    }
    for entry in manifest.sources() {
        assert!(
            manifest
                .source()
                .slice(entry.span().unwrap())
                .unwrap()
                .contains(entry.path())
        );
    }
}
#[test]
fn application_row_target_profile_and_features_must_match_exactly() {
    let manifest = checked(LAYOUT);
    for configuration in [
        selected(
            Some("mac-standard"),
            &[],
            TARGETS[1],
            BuildProfile::Development,
        ),
        selected(Some("mac-standard"), &[], TARGETS[0], BuildProfile::Release),
        selection(Some("mac-standard"), &["compact"]),
        selection(Some("mac-compact"), &[]),
    ] {
        assert!(
            manifest
                .select(&configuration, LocalRole::Application)
                .is_err()
        );
    }
}
#[test]
fn dependency_selection_is_feature_free_and_uses_target_profile() {
    let manifest = checked(LAYOUT);
    assert!(
        manifest
            .select(&selection(Some("root-row"), &[]), LocalRole::Dependency)
            .is_err()
    );
    let plain = mutate(|value| {
        value["build"]["features"] = Value::Array(vec![]);
        value["build"]["configurations"][1]["features"] = Value::Array(vec![]);
        value["build"]["configurations"][1]["target"] = TARGETS[1].into();
    });
    let manifest = checked(&plain);
    for (target, name) in [(TARGETS[0], "mac-standard"), (TARGETS[1], "mac-compact")] {
        let c = selected(
            Some("another-root-row"),
            &["root-only"],
            target,
            BuildProfile::Development,
        );
        assert_eq!(
            manifest
                .select(&c, LocalRole::Dependency)
                .unwrap()
                .configuration()
                .unwrap()
                .name(),
            name
        );
    }
    assert!(
        manifest
            .select(
                &selected(None, &[], TARGETS[0], BuildProfile::Release),
                LocalRole::Dependency
            )
            .is_err()
    );
}
#[test]
fn schema_fields_names_targets_and_profiles_are_closed() {
    for bad in ["0", "2", "'1'", "true"] {
        reject(&LAYOUT.replace("schema=1", &format!("schema={bad}")));
    }
    for field in ["schema", "features", "configurations"] {
        reject(&mutate(|v| {
            v["build"].as_table_mut().unwrap().remove(field);
        }));
    }
    reject(&mutate(|v| {
        v["build"]
            .as_table_mut()
            .unwrap()
            .insert("unknown".into(), true.into());
    }));
    for field in ["name", "target", "features", "profile"] {
        reject(&mutate(|v| {
            v["build"]["configurations"][0]
                .as_table_mut()
                .unwrap()
                .remove(field);
        }));
    }
    reject(&mutate(|v| {
        v["build"]["configurations"][0]
            .as_table_mut()
            .unwrap()
            .insert("unknown".into(), true.into());
    }));
    for name in [
        "",
        "Upper",
        "with_under",
        "café",
        "-first",
        "1first",
        &"a".repeat(65),
    ] {
        reject(&mutate(|v| {
            v["build"]["configurations"][0]["name"] = name.into();
        }));
        reject(&mutate(|v| {
            v["build"]["features"][0] = name.into();
        }));
    }
    for target in ["x86_64-unknown-linux-gnu", "linux"] {
        reject(&mutate(|v| {
            v["build"]["configurations"][0]["target"] = target.into()
        }));
    }
    reject(&mutate(|v| {
        v["build"]["configurations"][0]["profile"] = "debug".into()
    }));
    reject(&mutate(|v| v["build"]["configurations"][0] = true.into()));
    reject(&mutate(|v| v["build"]["features"] = "compact".into()));
}
#[test]
fn feature_rows_enforce_subset_order_uniqueness_and_tuple_identity() {
    for features in [
        vec!["compact", "compact"],
        vec!["other"],
        vec!["z", "compact"],
    ] {
        reject(&mutate(|v| {
            v["build"]["configurations"][1]["features"] =
                Value::Array(features.into_iter().map(Value::from).collect())
        }));
    }
    reject(&mutate(|v| {
        v["build"]["features"] = Value::Array(vec!["compact".into(), "compact".into()])
    }));
    reject(&mutate(|v| {
        v["build"]["features"] = Value::Array(vec!["compact".into(), "z".into()]);
        v["build"]["configurations"][1]["features"] =
            Value::Array(vec!["z".into(), "compact".into()]);
    }));
    reject(&mutate(|v| {
        v["build"]["configurations"][1]["name"] = "mac-standard".into()
    }));
    reject(&mutate(|v| {
        v["build"]["configurations"][1]["features"] = Value::Array(vec![])
    }));
    reject(&mutate(|v| {
        v["build"]["configurations"] = Value::Array(vec![])
    }));
}
#[test]
fn six_features_and_sixty_four_distinct_rows_are_the_exact_bounds() {
    let mut value: Value = LAYOUT.parse().unwrap();
    value["build"].as_table_mut().unwrap().remove("modules");
    let features = (b'a'..=b'f')
        .map(|b| char::from(b).to_string())
        .collect::<Vec<_>>();
    value["build"]["features"] =
        Value::Array(features.iter().cloned().map(Value::String).collect());
    let template = value["build"]["configurations"][0].clone();
    let rows = (0..64)
        .map(|mask| {
            let mut row = template.clone();
            row["name"] = format!("row-{mask}").into();
            row["features"] = Value::Array(
                features
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| mask & (1 << i) != 0)
                    .map(|(_, f)| Value::String(f.clone()))
                    .collect(),
            );
            row
        })
        .collect::<Vec<_>>();
    value["build"]["configurations"] = Value::Array(rows);
    let admitted = checked(&toml::to_string(&value).unwrap());
    assert_eq!(admitted.build().unwrap().configurations().len(), 64);
    let mut extra = value.clone();
    extra["build"]["features"]
        .as_array_mut()
        .unwrap()
        .push("g".into());
    reject(&toml::to_string(&extra).unwrap());
    let row = value["build"]["configurations"][0].clone();
    value["build"]["configurations"]
        .as_array_mut()
        .unwrap()
        .push(row);
    reject(&toml::to_string(&value).unwrap());
}
#[test]
fn alternatives_cover_every_row_and_contain_the_ordinary_path() {
    for change in 0..8 {
        reject(&mutate(|v| {
            let module = &mut v["build"]["modules"]["Application.Layout"];
            match change {
                0 => {
                    module.as_table_mut().unwrap().remove("alternatives");
                }
                1 => {
                    module
                        .as_table_mut()
                        .unwrap()
                        .insert("extra".into(), true.into());
                }
                2 => {
                    module["alternatives"].as_array_mut().unwrap().pop();
                }
                3 => {
                    module["alternatives"][1]["configuration"] = "mac-standard".into();
                }
                4 => {
                    module["alternatives"][1]["configuration"] = "unknown".into();
                }
                5 => {
                    module["alternatives"][0]["path"] = "src/elsewhere.rava".into();
                }
                6 => {
                    module["alternatives"][0]
                        .as_table_mut()
                        .unwrap()
                        .insert("extra".into(), true.into());
                }
                _ => {
                    module["alternatives"][0]
                        .as_table_mut()
                        .unwrap()
                        .remove("path");
                }
            }
        }));
    }
    reject(&mutate(|v| {
        let module = v["build"]["modules"]["Application.Layout"].clone();
        v["build"]["modules"]
            .as_table_mut()
            .unwrap()
            .insert("Unknown".into(), module);
    }));
    let shared = checked(&LAYOUT.replace("src/layout_compact.rava", "src/layout.rava"));
    assert_eq!(shared.sources().len(), 2);
}
#[test]
fn all_paths_are_contained_and_the_union_rejects_domain_and_case_aliases() {
    for path in [
        "/abs.rava",
        "../above.rava",
        "src/../above.rava",
        "./main.rava",
        "src//main.rava",
        "src\\main.rava",
        "main.txt",
        "",
    ] {
        reject(&mutate(|v| {
            v["build"]["modules"]["Application.Layout"]["alternatives"][1]["path"] = path.into()
        }));
        reject(&mutate(|v| v["modules"]["Application"] = path.into()));
    }
    for path in ["src/main.rava", "src/MAIN.rava", "src/LAYOUT.rava"] {
        let error = reject(&LAYOUT.replace("src/layout_compact.rava", path));
        assert!(error.labels.iter().any(|label| !label.primary));
    }
    reject(&mutate(|v| {
        v["modules"]
            .as_table_mut()
            .unwrap()
            .insert("APPLICATION".into(), "different.rava".into());
    }));
}
#[test]
fn source_union_counts_unselected_files_at_the_exact_limit() {
    let mut value: Value = LAYOUT.parse().unwrap();
    for i in 0..253 {
        value["modules"]
            .as_table_mut()
            .unwrap()
            .insert(format!("Module{i}"), format!("src/extra{i}.rava").into());
    }
    let manifest = checked(&toml::to_string(&value).unwrap());
    assert_eq!(manifest.sources().len(), 256);
    value["modules"]
        .as_table_mut()
        .unwrap()
        .insert("Another".into(), "src/another.rava".into());
    assert_eq!(reject(&toml::to_string(&value).unwrap()).code, "E_LIMIT");
}
#[test]
fn exact_shared_allowance_admits_complete_overlap_and_one_byte_short_refuses() {
    let source = source(LAYOUT);
    let initial = BuildManifest::parse(&source, 0).unwrap();
    let mut low = initial.metadata_bytes();
    let mut high = MAX_METADATA_BYTES;
    while low < high {
        let middle = low + (high - low) / 2;
        if BuildManifest::parse(&source, MAX_METADATA_BYTES - middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    let exact = BuildManifest::parse(&source, MAX_METADATA_BYTES - low).unwrap();
    assert_eq!(exact.metadata_bytes(), initial.metadata_bytes());
    let error = BuildManifest::parse(&source, MAX_METADATA_BYTES - low + 1).unwrap_err();
    assert_eq!(error.code, "E_LIMIT");
    assert_eq!(error.labels[0].span.file(), source.file());
    assert!(BuildManifest::parse(&source, MAX_METADATA_BYTES).is_err());
    assert!(BuildManifest::parse(&source, usize::MAX).is_err());
}
#[test]
fn manifest_byte_limit_preserves_original_source() {
    let mut text = format!("{PROJECT}{LAYOUT}#");
    text.extend(std::iter::repeat_n('x', MAX_MANIFEST_BYTES - text.len()));
    BuildManifest::parse(&snapshot(&text), 0).unwrap();
    text.push('x');
    assert_eq!(
        BuildManifest::parse(&snapshot(&text), 0).unwrap_err().code,
        "E_LIMIT"
    );
}
#[test]
fn inline_alternatives_and_duplicate_rows_keep_unicode_crlf_byte_spans() {
    let text = format!("{PROJECT}{LAYOUT}").replace('\n', "\r\n");
    let source = snapshot(&text);
    let manifest = BuildManifest::parse(&source, 0).unwrap();
    let alternate = manifest
        .sources()
        .iter()
        .find(|s| s.path.ends_with("compact.rava"))
        .unwrap();
    assert_eq!(
        source.slice(alternate.span().unwrap()).unwrap(),
        "'src/layout_compact.rava'"
    );
    let text = text.replace("name='mac-compact'", "name='mac-standard'");
    let source = snapshot(&text);
    let error = BuildManifest::parse(&source, 0).unwrap_err();
    assert_eq!(error.labels.len(), 2);
    for label in &error.labels {
        assert_eq!(source.slice(label.span).unwrap(), "'mac-standard'");
    }
    assert_ne!(error.labels[0].span, error.labels[1].span);
}
#[test]
fn published_dependency_storage_is_admitted_without_physical_loading() {
    let declaration = "[sources.central]\nid='source:11111111111111111111111111111111'\n[dependencies.Library]\nsource='central'\npackage='package:22222222222222222222222222222222'\nname='library'\nversion='>=1.0.0 <2.0.0'\n";
    let source = source(&format!("{LAYOUT}{declaration}"));
    let manifest = BuildManifest::parse(&source, 0).unwrap();
    assert_eq!(manifest.manifest().dependencies.len(), 1);
    assert!(manifest.metadata_bytes() > checked(LAYOUT).metadata_bytes());
}

#[test]
fn ordinary_domain_overflow_uses_the_shared_limit_classification() {
    let mut modules = String::from("[modules]\n");
    for i in 0..257 {
        modules.push_str(&format!("Module{i}='module{i}.rava'\n"));
    }
    assert_eq!(reject(&modules).code, "E_LIMIT");
}

#[test]
fn large_field_paths_are_admitted_and_released_at_their_actual_overlap() {
    let domain = format!("A{}", "a".repeat(1023));
    let component = "p".repeat(4000);
    let path = format!("{component}/one.rava");
    let alternate = format!("{component}/two.rava");
    let text = LAYOUT
        .replace("Application.Layout", &domain)
        .replace("src/layout.rava", &path)
        .replace("src/layout_compact.rava", &alternate);
    let source = source(&text);
    let initial = BuildManifest::parse(&source, 0).unwrap();
    let mut low = initial.metadata_bytes();
    let mut high = MAX_METADATA_BYTES;
    while low < high {
        let middle = low + (high - low) / 2;
        if BuildManifest::parse(&source, MAX_METADATA_BYTES - middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(
        low > initial.metadata_bytes(),
        "live field scratch exceeds returned storage"
    );
    let exact = BuildManifest::parse(&source, MAX_METADATA_BYTES - low).unwrap();
    assert_eq!(exact.metadata_bytes(), initial.metadata_bytes());
    assert_eq!(exact.sources().len(), 3);
    let error = BuildManifest::parse(&source, MAX_METADATA_BYTES - low + 1).unwrap_err();
    assert_eq!(error.code, "E_LIMIT");
    assert_eq!(error.labels[0].span.file(), source.file());
    let memory = Memory::new(4096, source.span(0..0).ok()).unwrap();
    {
        let field = memory
            .path([
                "build",
                "modules",
                domain.as_str(),
                "alternatives",
                "1",
                "path",
            ])
            .unwrap();
        assert!(memory.budget.borrow().used() >= 4096 + domain.len());
        assert_eq!(field[2], domain);
    }
    assert_eq!(memory.budget.borrow().used(), 4096);
}
