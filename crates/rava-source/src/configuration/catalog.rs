//! Consumed inventory records and explicit host-selected qualification authority.
use super::{admission::*, parser::Parser, *};
use crate::package_identity::{Digest, document::Document};
use sha2::{Digest as _, Sha256};
use std::{mem::size_of, sync::Arc};

#[derive(Debug)]
pub struct InventoryInput {
    pub digest: Digest,
    pub kind: ObjectKind,
    pub bytes: Arc<[u8]>,
}
#[derive(Debug)]
pub struct CatalogInput {
    pub catalog: Arc<[u8]>,
    pub objects: Vec<InventoryInput>,
}
#[derive(Clone, Copy, Debug)]
pub struct CatalogAllowance {
    pub inventory: usize,
    pub evidence: usize,
}
impl Default for CatalogAllowance {
    fn default() -> Self {
        Self {
            inventory: MAX_INVENTORY_BYTES,
            evidence: MAX_EVIDENCE_BYTES,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct CompilerIdentity<'a> {
    pub release_version: &'a str,
    pub language_profile: &'a str,
    pub compiler: &'a str,
    pub core_catalog: &'a str,
    pub private_bridge: &'a str,
    pub standard_bundle: &'a str,
}
#[derive(Debug)]
pub struct ApprovedCatalogRow {
    pub target: String,
    pub profile: BuildProfile,
    pub qualification: Digest,
}
#[derive(Debug)]
pub struct HostCatalogSelection {
    pub(super) catalog: Digest,
    pub(super) approved: Vec<ApprovedCatalogRow>,
    metadata_bytes: usize,
}
impl HostCatalogSelection {
    /// Admit rows supplied by the host's explicit approval policy.
    pub fn new(
        catalog: Digest,
        approved: Vec<ApprovedCatalogRow>,
        maximum: usize,
    ) -> Result<Self, ConfigurationError> {
        bound("host-approved rows", 4, approved.len())?;
        require(
            !approved.is_empty(),
            "approved rows",
            "host selection names at least one approved row",
        )?;
        let mut ledger = Ledger::new("host selection bytes", maximum, MAX_CATALOG_BYTES);
        ledger.reserve(
            size_of::<Self>()
                + catalog.storage_bytes()
                + approved
                    .capacity()
                    .saturating_mul(size_of::<ApprovedCatalogRow>()),
        )?;
        for row in &approved {
            require(
                parser::valid_target(&row.target),
                "target",
                "unsupported approved target",
            )?;
            ledger.reserve(
                row.target
                    .capacity()
                    .saturating_add(row.qualification.storage_bytes()),
            )?;
        }
        require(
            approved
                .windows(2)
                .all(|p| (&p[0].target, p[0].profile) < (&p[1].target, p[1].profile)),
            "approved rows",
            "host rows have distinct ordered target/profile keys",
        )?;
        Ok(Self {
            catalog,
            approved,
            metadata_bytes: ledger.used(),
        })
    }
    pub fn catalog_digest(&self) -> &Digest {
        &self.catalog
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
#[derive(Debug)]
pub(super) enum ObjectRecord {
    SemanticSources,
    PrivateBridge,
    StandardCatalog,
    Artifact(ArtifactInventory),
    NativeTool(NativeTool),
    ToolData(ToolData),
    TargetImage(TargetImage),
    ProfileSettings(ProfileSettings),
    Qualification(CatalogQualification),
    Evidence,
}
#[derive(Debug)]
pub struct CheckedToolchainCatalog {
    pub(super) input: CatalogInput,
    pub(super) record: Catalog,
    pub(super) records: Vec<ObjectRecord>,
    pub(super) approved: Vec<bool>,
    pub(super) digest: Digest,
    inventory_bytes: usize,
    evidence_bytes: usize,
}
pub(super) fn hash(bytes: &[u8], ledger: &mut Ledger) -> Result<Digest, ConfigurationError> {
    let digest = Sha256::digest(bytes);
    ledger.reserve(64)?;
    let mut text = String::new();
    text.try_reserve_exact(64).map_err(|_| {
        fail(
            ConfigurationErrorKind::Limit,
            "digest",
            "digest storage could not be reserved",
        )
    })?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in digest {
        text.push(HEX[(byte >> 4) as usize] as char);
        text.push(HEX[(byte & 15) as usize] as char);
    }
    Digest::try_from(text).map_err(|e| fail(ConfigurationErrorKind::Identity, "digest", e.0))
}
pub(super) fn check_hash(bytes: &[u8], expected: &Digest) -> Result<(), ConfigurationError> {
    let actual = Sha256::digest(bytes);
    let hex = expected.as_str().as_bytes();
    const HEX: &[u8; 16] = b"0123456789abcdef";
    require(
        actual.iter().enumerate().all(|(i, b)| {
            hex[i * 2] == HEX[(b >> 4) as usize] && hex[i * 2 + 1] == HEX[(b & 15) as usize]
        }),
        "digest",
        "canonical bytes disagree with their expected digest",
    )
}
fn parse<T>(
    bytes: &[u8],
    ledger: &mut Ledger,
    files: &mut usize,
    f: impl FnOnce(
        &mut Parser<'_>,
        crate::package_identity::document::Value<'_>,
    ) -> Result<T, ConfigurationError>,
) -> Result<T, ConfigurationError> {
    let parsed = Document::parse_with_depth_limit(bytes, ledger, 64);
    let document = ledger.input(parsed, "canonical record")?;
    let charge = document.charge();
    let result = f(
        &mut Parser {
            ledger,
            file_count: files,
        },
        document.root(),
    )?;
    drop(document);
    ledger.release(charge);
    Ok(result)
}
/// Expected catalog framing for a bounded host read. Complete object admission
/// remains with `CheckedToolchainCatalog` after the listed bytes are available.
#[derive(Debug)]
pub struct CatalogObjectIndex {
    record: Catalog,
    metadata_bytes: usize,
}
impl CatalogObjectIndex {
    /// `maximum` is the remaining inventory allowance after the caller has
    /// charged the borrowed canonical bytes and its other live inputs.
    pub fn read(
        bytes: &[u8],
        expected: &Digest,
        maximum: usize,
    ) -> Result<Self, ConfigurationError> {
        bound("catalog bytes", MAX_CATALOG_BYTES, bytes.len())?;
        check_hash(bytes, expected)?;
        let mut ledger = Ledger::new("catalog index bytes", maximum, MAX_INVENTORY_BYTES);
        ledger.reserve(size_of::<Self>())?;
        let record = parse(bytes, &mut ledger, &mut 0, |p, v| p.catalog(v))?;
        Ok(Self {
            record,
            metadata_bytes: ledger.used(),
        })
    }
    pub fn objects(&self) -> &[ObjectIndex] {
        &self.record.objects
    }
    /// Retained parsed storage; the caller continues to own the raw bytes.
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
}
impl CheckedToolchainCatalog {
    pub fn admit(
        mut input: CatalogInput,
        selected: &HostCatalogSelection,
        compiler: CompilerIdentity<'_>,
        allowance: CatalogAllowance,
    ) -> Result<Self, ConfigurationError> {
        bound("catalog bytes", MAX_CATALOG_BYTES, input.catalog.len())?;
        bound("catalog objects", MAX_OBJECTS, input.objects.len())?;
        let mut inventory = Ledger::new(
            "toolchain inventory bytes",
            allowance.inventory,
            MAX_INVENTORY_BYTES,
        );
        let mut evidence = Ledger::new(
            "qualification evidence bytes",
            allowance.evidence,
            MAX_EVIDENCE_BYTES,
        );
        inventory.reserve(
            size_of::<Self>()
                + input.catalog.len()
                + 2 * size_of::<usize>()
                + input
                    .objects
                    .capacity()
                    .saturating_mul(size_of::<InventoryInput>()),
        )?;
        for object in &input.objects {
            inventory.reserve(object.digest.storage_bytes())?;
            let arena = if object.kind == ObjectKind::Evidence {
                &mut evidence
            } else {
                &mut inventory
            };
            arena.reserve(object.bytes.len().saturating_add(2 * size_of::<usize>()))?;
        }
        check_hash(&input.catalog, &selected.catalog)?;
        input
            .objects
            .sort_unstable_by(|a, b| a.digest.cmp(&b.digest));
        require(
            input.objects.windows(2).all(|p| p[0].digest < p[1].digest),
            "objects",
            "supplied object digests are unique",
        )?;
        let mut file_count = 0;
        let record = parse(&input.catalog, &mut inventory, &mut file_count, |p, v| {
            p.catalog(v)
        })?;
        require(
            record.release_version == compiler.release_version
                && record.language_profile == compiler.language_profile
                && record.compiler.as_str() == compiler.compiler
                && record.core_catalog.as_str() == compiler.core_catalog
                && record.private_bridge.as_str() == compiler.private_bridge
                && record.expected_standard_bundle_digest.as_str() == compiler.standard_bundle,
            "compiler identity",
            "catalog semantic inputs match the running compiler",
        )?;
        require(
            record.objects.len() == input.objects.len(),
            "objects",
            "catalog and supplied object inventory have equal membership",
        )?;
        let mut records = inventory.vector(input.objects.len())?;
        for (index, object) in record.objects.iter().zip(&input.objects) {
            require(
                index.digest == object.digest
                    && index.kind == object.kind
                    && index.length == object.bytes.len() as u64,
                "objects",
                "supplied framing matches canonical digest, kind and length",
            )?;
            check_hash(&object.bytes, &object.digest)?;
            let parsed = if object.kind == ObjectKind::Evidence {
                ObjectRecord::Evidence
            } else {
                parse(&object.bytes, &mut inventory, &mut file_count, |p, v| {
                    Ok(match object.kind {
                        ObjectKind::SemanticSources => {
                            super::semantic::sources(v, p.ledger)?;
                            ObjectRecord::SemanticSources
                        }
                        ObjectKind::PrivateBridge => {
                            super::semantic::bridge(v, p.ledger)?;
                            ObjectRecord::PrivateBridge
                        }
                        ObjectKind::StandardCatalog => {
                            super::semantic::standard(v, p.ledger)?;
                            ObjectRecord::StandardCatalog
                        }
                        ObjectKind::Artifact => ObjectRecord::Artifact(p.artifact(v)?),
                        ObjectKind::NativeTool => ObjectRecord::NativeTool(p.native_tool(v)?),
                        ObjectKind::ToolData => ObjectRecord::ToolData(p.tool_data(v)?),
                        ObjectKind::TargetImage => ObjectRecord::TargetImage(p.target_image(v)?),
                        ObjectKind::ProfileSettings => {
                            ObjectRecord::ProfileSettings(p.settings(v)?)
                        }
                        ObjectKind::Qualification => {
                            ObjectRecord::Qualification(p.qualification(v)?)
                        }
                        ObjectKind::Evidence => unreachable!(),
                    })
                })?
            };
            records.push(parsed);
        }
        let mut approved = inventory.vector(record.rows.len())?;
        for row in &record.rows {
            approved.push(selected.approved.iter().any(|a| {
                a.target == row.target
                    && a.profile == row.profile
                    && a.qualification == row.qualification
            }));
        }
        require(
            selected.approved.iter().all(|a| {
                record.rows.iter().any(|r| {
                    r.target == a.target
                        && r.profile == a.profile
                        && r.qualification == a.qualification
                })
            }),
            "approved rows",
            "every host-approved row occurs in the expected catalog",
        )?;
        let digest = hash(&input.catalog, &mut inventory)?;
        let mut checked = Self {
            input,
            record,
            records,
            approved,
            digest,
            inventory_bytes: 0,
            evidence_bytes: evidence.used(),
        };
        super::closure::check(&checked, &mut inventory)?;
        checked.inventory_bytes = inventory.used();
        Ok(checked)
    }
    pub fn inventory_bytes(&self) -> usize {
        self.inventory_bytes
    }
    pub fn evidence_bytes(&self) -> usize {
        self.evidence_bytes
    }
    pub fn digest(&self) -> &Digest {
        &self.digest
    }
    pub fn record(&self) -> &Catalog {
        &self.record
    }
    pub fn canonical_bytes(&self) -> &[u8] {
        &self.input.catalog
    }
    pub fn object_bytes(&self, digest: &Digest) -> Option<&[u8]> {
        self.object(digest)
            .map(|i| self.input.objects[i].bytes.as_ref())
    }
    /// Borrow the exact typed object admitted with this catalog.
    pub fn artifact(&self, digest: &Digest) -> Option<&ArtifactInventory> {
        match &self.records[self.object(digest)?] {
            ObjectRecord::Artifact(record) => Some(record),
            _ => None,
        }
    }
    pub fn native_tool(&self, digest: &Digest) -> Option<&NativeTool> {
        match &self.records[self.object(digest)?] {
            ObjectRecord::NativeTool(record) => Some(record),
            _ => None,
        }
    }
    pub fn tool_data(&self, digest: &Digest) -> Option<&ToolData> {
        match &self.records[self.object(digest)?] {
            ObjectRecord::ToolData(record) => Some(record),
            _ => None,
        }
    }
    pub fn target_image(&self, digest: &Digest) -> Option<&TargetImage> {
        match &self.records[self.object(digest)?] {
            ObjectRecord::TargetImage(record) => Some(record),
            _ => None,
        }
    }
    pub fn profile_settings(&self, digest: &Digest) -> Option<&ProfileSettings> {
        match &self.records[self.object(digest)?] {
            ObjectRecord::ProfileSettings(record) => Some(record),
            _ => None,
        }
    }
    pub(super) fn object(&self, digest: &Digest) -> Option<usize> {
        self.record
            .objects
            .binary_search_by(|o| o.digest.cmp(digest))
            .ok()
    }
}
