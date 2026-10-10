use super::*;
use crate::package::external::MAX_METADATA_BYTES;
use rava_source::{SourceLimit, SourceStore};

use crate::configuration_fixture;

fn source(name: &str, text: &str) -> Arc<SourceSnapshot> {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
}
fn configuration() -> Arc<CheckedConfiguration> {
    Arc::new(configuration_fixture::configuration(crate::package::hash))
}
fn standards(domain: &str) -> Vec<CapturedStandardInput> {
    let catalog: serde_json::Value = serde_json::from_slice(rava_stdlib::CATALOG_BYTES).unwrap();
    let rows = catalog["modules"].as_array().unwrap();
    let mut selected = std::collections::BTreeSet::new();
    let mut pending = vec![domain.to_owned()];
    while let Some(domain) = pending.pop() {
        if !selected.insert(domain.clone()) {
            continue;
        }
        let row = rows.iter().find(|r| r["domain"] == domain).unwrap();
        pending.extend(
            row["dependencies"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned()),
        );
    }
    rows.iter()
        .filter(|r| selected.contains(r["domain"].as_str().unwrap()))
        .map(|r| {
            let path = r["path"].as_str().unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|f| f.path == path)
                .unwrap()
                .bytes;
            CapturedStandardInput {
                domain: r["domain"].as_str().unwrap().into(),
                path: path.into(),
                source: source(
                    &format!("/captured-standard/{path}"),
                    std::str::from_utf8(bytes).unwrap(),
                ),
            }
        })
        .collect()
}
fn project(text: &str, standard: bool) -> Vec<SnapshotNodeInput> {
    let manifest = format!(
        "[project]\nname='captured'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='main.rava'\n{}",
        if standard {
            "[standard]\nmodules=['Rava.String']\n"
        } else {
            ""
        }
    );
    vec![SnapshotNodeInput {
        manifest: source("/unavailable/app/rava.toml", &manifest)
            .as_ref()
            .clone(),
        files: vec![(
            "main.rava".into(),
            source("/unavailable/app/main.rava", text).as_ref().clone(),
        )],
        local_edges: vec![],
    }]
}
const STRING_PROGRAM: &str = "domain App\nimport Rava.String as Strings\ndef main() ret Nat =\n  return call Strings.grapheme count(of: \"é🌱\")\n";
const SIMPLE: &str = "domain App\ndef main() ret Int =\n  return 42\n";

#[test]
fn configured_originals_compile_with_captured_standard_and_preserve_selection() {
    let selected = configuration();
    let nodes = project(STRING_PROGRAM, true);
    let original = nodes[0].files[0].1.clone();
    let package =
        Package::from_immutable_inputs(nodes, standards("Rava.String"), selected.clone(), 0)
            .unwrap();
    assert!(Arc::ptr_eq(package.configuration().unwrap(), &selected));
    assert!(
        package
            .resolved_sources()
            .unwrap()
            .sources()
            .iter()
            .any(|s| s.snapshot().file() == original.file())
    );
    let compiled = package.compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&compiled, Default::default())
            .unwrap()
            .output,
        "2\n"
    );
    let standalone = Package::from_immutable_standalone(
        source("/unavailable/solo.rava", STRING_PROGRAM),
        Some("App"),
        standards("Rava.String"),
        selected.clone(),
        0,
    )
    .unwrap();
    assert!(Arc::ptr_eq(standalone.configuration().unwrap(), &selected));
    assert!(standalone.resolved_sources().is_none());
    let compiled = standalone.compile(None).unwrap();
    assert_eq!(
        rava_reference::execute(&compiled, Default::default())
            .unwrap()
            .output,
        "2\n"
    );
}
#[test]
fn configured_inputs_reject_missing_extra_and_changed_standard_originals() {
    let selected = configuration();
    assert!(
        Package::from_immutable_inputs(project(STRING_PROGRAM, true), vec![], selected.clone(), 0)
            .is_err()
    );
    assert!(
        Package::from_immutable_inputs(
            project(SIMPLE, false),
            standards("Rava.String"),
            selected.clone(),
            0
        )
        .is_err()
    );
    let mut changed = standards("Rava.String");
    changed[0].source = source(
        "changed.rava",
        &(changed[0].source.text().to_owned() + "\n# changed\n"),
    );
    assert!(
        Package::from_immutable_inputs(project(STRING_PROGRAM, true), changed, selected.clone(), 0)
            .is_err()
    );
    assert!(
        Package::from_immutable_standalone(
            source("solo.rava", SIMPLE),
            Some("Wrong"),
            vec![],
            selected.clone(),
            0
        )
        .is_err()
    );
    assert!(
        Package::from_immutable_standalone(
            source("solo.rava", SIMPLE),
            Some("App"),
            standards("Rava.String"),
            selected,
            0
        )
        .is_err()
    );
}
#[test]
fn configuration_control_block_is_included_at_the_exact_metadata_boundary() {
    let selected = configuration();
    let needed = selected.metadata_bytes() + 2 * size_of::<usize>();
    assert_eq!(
        admit_configuration(&selected, MAX_METADATA_BYTES - needed, None)
            .unwrap()
            .used(),
        MAX_METADATA_BYTES
    );
    assert!(admit_configuration(&selected, MAX_METADATA_BYTES - needed + 1, None).is_err());
}
#[test]
fn original_input_storage_capacity_is_released_after_project_materialization() {
    let selected = configuration();
    let exact = standards("Rava.String");
    let mut spare = standards("Rava.String");
    spare.reserve_exact(100);
    for row in &mut spare {
        row.domain.reserve_exact(1000);
        row.path.reserve_exact(1000);
    }
    let a =
        Package::from_immutable_inputs(project(STRING_PROGRAM, true), exact, selected.clone(), 0)
            .unwrap();
    let b =
        Package::from_immutable_inputs(project(STRING_PROGRAM, true), spare, selected, 0).unwrap();
    assert_eq!(
        a.resolved_sources().unwrap().metadata_bytes(),
        b.resolved_sources().unwrap().metadata_bytes()
    );
}
