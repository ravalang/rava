use rava_source::configuration::*;
use rava_source::package_identity::Digest;

fn fixture_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/configuration")
}
fn fixture() -> (CatalogInput, HostCatalogSelection) {
    use std::sync::Arc;
    let root = fixture_root();
    let catalog = std::fs::read(root.join("catalog.json")).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&catalog).unwrap();
    let index: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("index.json")).unwrap()).unwrap();
    let objects = value["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let id = Digest::parse(row["digest"].as_str().unwrap()).unwrap();
            let kind = match row["kind"].as_str().unwrap() {
                "semantic-sources" => ObjectKind::SemanticSources,
                "private-bridge" => ObjectKind::PrivateBridge,
                "standard-catalog" => ObjectKind::StandardCatalog,
                "artifact" => ObjectKind::Artifact,
                "native-tool" => ObjectKind::NativeTool,
                "tool-data" => ObjectKind::ToolData,
                "target-image" => ObjectKind::TargetImage,
                "profile-settings" => ObjectKind::ProfileSettings,
                "qualification" => ObjectKind::Qualification,
                "evidence" => ObjectKind::Evidence,
                _ => panic!("fixture kind"),
            };
            InventoryInput {
                bytes: Arc::from(std::fs::read(root.join("objects").join(id.as_str())).unwrap()),
                digest: id,
                kind,
            }
        })
        .collect();
    let approved = value["rows"]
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
        Digest::parse(index["catalog_digest"].as_str().unwrap()).unwrap(),
        approved,
        MAX_CATALOG_BYTES,
    )
    .unwrap();
    (
        CatalogInput {
            catalog: Arc::from(catalog),
            objects,
        },
        selected,
    )
}
pub(super) fn admitted(
    allowance: CatalogAllowance,
) -> Result<CheckedToolchainCatalog, ConfigurationError> {
    let (input, selected) = fixture();
    admit_input(input, &selected, allowance)
}
fn admit_input(
    input: CatalogInput,
    selected: &HostCatalogSelection,
    allowance: CatalogAllowance,
) -> Result<CheckedToolchainCatalog, ConfigurationError> {
    let header: serde_json::Value = serde_json::from_slice(&input.catalog).unwrap();
    let identity = CompilerIdentity {
        release_version: header["release_version"].as_str().unwrap(),
        language_profile: header["language_profile"].as_str().unwrap(),
        compiler: header["compiler"].as_str().unwrap(),
        core_catalog: header["core_catalog"].as_str().unwrap(),
        private_bridge: header["private_bridge"].as_str().unwrap(),
        standard_bundle: header["expected_standard_bundle_digest"].as_str().unwrap(),
    };
    CheckedToolchainCatalog::admit(input, selected, identity, allowance)
}
