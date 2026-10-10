#[allow(dead_code)]
use crate::configuration_fixture;
use crate::package::local::{
    configured_capture::ConfiguredLocalCapture, configured_modules::ConfiguredModuleSet,
    materialized::CapturedStandard, snapshots::SnapshotNodeInput,
};
use crate::standard::StandardContext;
use rava_source::{
    Diagnostic, SourceLimit, SourceSnapshot, SourceStore,
    configuration::{
        BuildProfile, CheckedConfiguration, ConfigurationSelection, MAX_CONFIGURATION_BYTES,
    },
};
use std::sync::Arc;
pub(super) const PROJECT: &str = "[project]\nname='rows'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
pub(super) const SOURCE: &str = "domain App\npublic def answer() ret Int =\n  return 42\n";
pub(super) fn snapshot(name: &str, text: &str) -> SourceSnapshot {
    SourceStore::default()
        .add(name, text.as_bytes(), SourceLimit::default())
        .unwrap()
        .as_ref()
        .clone()
}
pub(super) fn node(
    name: &str,
    manifest: &str,
    files: &[(&str, &str)],
    edges: &[(&str, u32)],
) -> SnapshotNodeInput {
    SnapshotNodeInput {
        manifest: snapshot(&format!("/retained/{name}/rava.toml"), manifest),
        files: files
            .iter()
            .map(|(path, text)| {
                (
                    path.to_string(),
                    snapshot(&format!("/retained/{name}/{path}"), text),
                )
            })
            .collect(),
        local_edges: edges
            .iter()
            .map(|(name, index)| (name.to_string(), *index))
            .collect(),
    }
}
pub(super) fn configuration(row: Option<&str>) -> Arc<CheckedConfiguration> {
    Arc::new(
        configuration_fixture::catalog(crate::package::hash)
            .select(
                ConfigurationSelection {
                    root_configuration: row,
                    root_features: &[],
                    target: semantic_target(),
                    profile: BuildProfile::Development,
                },
                MAX_CONFIGURATION_BYTES,
            )
            .unwrap(),
    )
}
pub(super) fn materialize(input: Vec<SnapshotNodeInput>, row: Option<&str>) -> ConfiguredModuleSet {
    ConfiguredLocalCapture::from_snapshots(input, configuration(row), 2048)
        .unwrap()
        .materialize_selected(
            &StandardContext::from_root("/absent-row-schedule-standard"),
            CapturedStandard::Inputs(&[]),
            512,
        )
        .unwrap()
}
pub(super) fn alternatives() -> ConfiguredModuleSet {
    let other = if semantic_target() == "aarch64-apple-darwin" {
        "aarch64-unknown-linux-gnu"
    } else {
        "aarch64-apple-darwin"
    };
    let manifest = format!(
        "{PROJECT}[modules]\nApp='main.rava'\n[build]\nschema=1\nfeatures=[]\n[[build.configurations]]\nname='selected'\ntarget='{}'\nfeatures=[]\nprofile='development'\n[[build.configurations]]\nname='foreign'\ntarget='{other}'\nfeatures=[]\nprofile='development'\n[build.modules.App]\nalternatives=[{{configuration='selected',path='main.rava'}},{{configuration='foreign',path='other.rava'}}]\n",
        semantic_target()
    );
    materialize(
        vec![node(
            "app",
            &manifest,
            &[("main.rava", SOURCE), ("other.rava", SOURCE)],
            &[],
        )],
        Some("selected"),
    )
}
pub(super) fn validate(error: &Diagnostic, modules: &ConfiguredModuleSet) {
    error.explanation.as_ref().unwrap().validate().unwrap();
    assert!(!error.labels.is_empty());
    for label in &error.labels {
        assert!(modules.discovery().nodes().iter().any(|node| {
            std::iter::once(node.manifest_source())
                .chain(node.files().iter().map(|file| file.source()))
                .any(|source| source.slice(label.span).is_ok())
        }));
    }
}

/// Pure compiler fixture selection; does not change native target admission.
pub(crate) fn semantic_target() -> &'static str {
    semantic_target_for(rava_stdlib::TARGET)
}
fn semantic_target_for(host: &str) -> &str {
    match host {
        "x86_64-unknown-linux-gnu" => "aarch64-unknown-linux-gnu",
        _ => host,
    }
}
#[test]
fn semantic_fixture_target_preserves_supported_hosts_and_limits_fallback() {
    for host in [
        "aarch64-apple-darwin",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "unknown",
    ] {
        assert_eq!(semantic_target_for(host), host);
    }
    assert_eq!(
        semantic_target_for("x86_64-unknown-linux-gnu"),
        "aarch64-unknown-linux-gnu"
    );
}
