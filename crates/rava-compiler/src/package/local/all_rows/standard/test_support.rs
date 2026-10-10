use super::super::test_support::{PROJECT, configuration, node, snapshot};
use crate::{
    package::{
        Package,
        local::{
            configured_capture::ConfiguredLocalCapture, configured_modules::ConfiguredModuleSet,
            immutable::CapturedStandardInput, materialized::CapturedStandard,
            snapshots::SnapshotNodeInput,
        },
    },
    standard::StandardContext,
};
use std::sync::Arc;

pub(crate) const LOCAL: &str = "domain App\npublic def answer() ret Int =\n  return 42\n";
pub(crate) fn inputs(domains: &[&str]) -> Vec<CapturedStandardInput> {
    let selected: Vec<_> = domains.iter().map(|domain| (*domain).to_owned()).collect();
    crate::standard::captured_closure(&selected)
        .unwrap()
        .into_iter()
        .map(|domain| {
            let entry = crate::standard::captured_entry(&domain).unwrap();
            let bytes = rava_stdlib::PAYLOAD_FILES
                .iter()
                .find(|file| file.path == entry.path)
                .unwrap()
                .bytes;
            CapturedStandardInput {
                domain,
                path: entry.path.clone(),
                source: Arc::new(snapshot(
                    &format!("/captured-owner/{}", entry.path),
                    std::str::from_utf8(bytes).unwrap(),
                )),
            }
        })
        .collect()
}
pub(crate) fn nodes(domains: &[&str], local: &str) -> Vec<SnapshotNodeInput> {
    let selected = domains
        .iter()
        .map(|domain| format!("'{domain}'"))
        .collect::<Vec<_>>()
        .join(",");
    let manifest =
        format!("{PROJECT}[modules]\nApp='main.rava'\n[standard]\nmodules=[{selected}]\n");
    vec![node(
        "captured-standard-owner",
        &manifest,
        &[("main.rava", local)],
        &[],
    )]
}
pub(crate) fn modules(domains: &[&str], context: &StandardContext) -> ConfiguredModuleSet {
    capture(nodes(domains, LOCAL), inputs(domains), context).unwrap()
}
pub(crate) fn capture(
    nodes: Vec<SnapshotNodeInput>,
    inputs: Vec<CapturedStandardInput>,
    context: &StandardContext,
) -> Result<ConfiguredModuleSet, crate::package::PackageError> {
    ConfiguredLocalCapture::from_snapshots(nodes, configuration(None), 2048)
        .unwrap()
        .materialize_selected(context, CapturedStandard::Inputs(&inputs), 512)
}
pub(crate) fn ordinary(domains: &[&str]) -> Package {
    ordinary_with_inputs(domains, inputs(domains))
}
pub(crate) fn ordinary_with_inputs(
    domains: &[&str],
    standard: Vec<CapturedStandardInput>,
) -> Package {
    let imports = domains
        .iter()
        .enumerate()
        .map(|(i, domain)| format!("import {domain} as Standard{i}\n"))
        .collect::<String>();
    let text = format!("domain App\n{imports}public def answer() ret Int =\n  return 42\n");
    Package::from_immutable_standalone(
        Arc::new(snapshot("/captured-owner/application.rava", &text)),
        Some("App"),
        standard,
        configuration(None),
        2048,
    )
    .unwrap()
}
