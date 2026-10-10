//! Design 65 fields; physical provisioning paths belong to the host adapter.
use crate::package_identity::Digest;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum BuildProfile {
    Development,
    Release,
}
impl BuildProfile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Release => "release",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct NativeToolIdentity {
    pub key: String,
    pub digest: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Toolchain {
    pub release_version: String,
    pub compiler: Digest,
    pub core_catalog: Digest,
    pub runtime: Digest,
    pub reference_runner: Digest,
    pub private_bridge: Digest,
    pub native_sdk: Option<Digest>,
    pub rust_toolchain: Option<Digest>,
    pub native_tools: Vec<NativeToolIdentity>,
    pub target_image: Digest,
    pub profile_settings: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Configuration {
    pub root_configuration: Option<String>,
    pub root_features: Vec<String>,
    pub target: String,
    pub profile: BuildProfile,
    pub language_profile: String,
    pub toolchain: Toolchain,
    pub expected_standard_bundle_digest: Digest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectKind {
    SemanticSources,
    PrivateBridge,
    StandardCatalog,
    Artifact,
    NativeTool,
    ToolData,
    TargetImage,
    ProfileSettings,
    Qualification,
    Evidence,
}
impl ObjectKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SemanticSources => "semantic-sources",
            Self::PrivateBridge => "private-bridge",
            Self::StandardCatalog => "standard-catalog",
            Self::Artifact => "artifact",
            Self::NativeTool => "native-tool",
            Self::ToolData => "tool-data",
            Self::TargetImage => "target-image",
            Self::ProfileSettings => "profile-settings",
            Self::Qualification => "qualification",
            Self::Evidence => "evidence",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct ObjectIndex {
    pub digest: Digest,
    pub kind: ObjectKind,
    pub length: u64,
}
#[derive(Debug, Eq, PartialEq)]
pub struct ReleaseAssociation {
    pub target: String,
    pub compiler_artifact: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct CatalogRow {
    pub target: String,
    pub profile: BuildProfile,
    pub toolchain: Toolchain,
    pub qualification: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Catalog {
    pub release_version: String,
    pub language_profile: String,
    pub compiler: Digest,
    pub core_catalog: Digest,
    pub private_bridge: Digest,
    pub expected_standard_bundle_digest: Digest,
    pub releases: Vec<ReleaseAssociation>,
    pub rows: Vec<CatalogRow>,
    pub objects: Vec<ObjectIndex>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct InventoryFile {
    pub path: String,
    pub length: u64,
    pub digest: Digest,
    pub executable: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtifactRole {
    Compiler,
    Runtime,
    Reference,
}
impl ArtifactRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compiler => "compiler",
            Self::Runtime => "runtime",
            Self::Reference => "reference",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct ArtifactEntry {
    pub path: String,
    pub mode: ArtifactRole,
}
#[derive(Debug, Eq, PartialEq)]
pub struct ArtifactInventory {
    pub role: ArtifactRole,
    pub release_version: String,
    pub target: String,
    pub compiler: Digest,
    pub core_catalog: Digest,
    pub private_bridge: Digest,
    pub expected_standard_bundle_digest: Digest,
    pub entry: Option<ArtifactEntry>,
    pub files: Vec<InventoryFile>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct QualificationCheck {
    pub key: String,
    pub evidence_digest: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct CatalogQualification {
    pub target: String,
    pub profile: BuildProfile,
    pub toolchain_digest: Digest,
    pub compiler_artifact: Digest,
    pub checks: Vec<QualificationCheck>,
    pub maintainer: String,
    pub reviewer: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolDataRole {
    Sysroot,
    Resource,
    Library,
    Framework,
    Loader,
    Startup,
}
impl ToolDataRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sysroot => "sysroot",
            Self::Resource => "resource",
            Self::Library => "library",
            Self::Framework => "framework",
            Self::Loader => "loader",
            Self::Startup => "startup",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AliasKind {
    File,
    Directory,
}
impl AliasKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct InventoryAlias {
    pub path: String,
    pub target: String,
    pub kind: AliasKind,
}
#[derive(Debug, Eq, PartialEq)]
pub enum SearchQuery {
    File(String),
    Framework(String),
    Library(String),
}
#[derive(Debug, Eq, PartialEq)]
pub struct InventorySearch {
    pub directory: String,
    pub query: SearchQuery,
    pub candidates: Vec<String>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct ToolData {
    pub target: String,
    pub role: ToolDataRole,
    pub files: Vec<InventoryFile>,
    pub aliases: Vec<InventoryAlias>,
    pub searches: Vec<InventorySearch>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct NamedInventory {
    pub key: String,
    pub inventory: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct NativeTool {
    pub key: String,
    pub target: String,
    pub entry: String,
    pub files: Vec<InventoryFile>,
    pub data: Vec<NamedInventory>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct OperatingSystem {
    pub name: String,
    pub version: String,
    pub build: String,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Abi {
    pub family: String,
    pub version: String,
}
#[derive(Debug, Eq, PartialEq)]
pub struct Prerequisite {
    pub key: String,
    pub kind: ToolDataRole,
    pub names: Vec<String>,
    pub version: Option<String>,
    pub inventory: Digest,
}
#[derive(Debug, Eq, PartialEq)]
pub struct TargetImage {
    pub target: String,
    pub architecture: String,
    pub os: OperatingSystem,
    pub abi: Abi,
    pub sysroot: Digest,
    pub prerequisites: Vec<Prerequisite>,
    /// The containing OCI image identity, when this row was qualified in one.
    pub image: Option<Digest>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathSlot {
    Source,
    Object,
    Runtime,
    Output,
}
impl PathSlot {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Object => "object",
            Self::Runtime => "runtime",
            Self::Output => "output",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct InventoryPath {
    pub inventory: Digest,
    pub path: String,
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DirectoryRole {
    Resource,
    Sysroot,
    LibrarySearch,
    FrameworkSearch,
}
impl DirectoryRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Resource => "resource",
            Self::Sysroot => "sysroot",
            Self::LibrarySearch => "library-search",
            Self::FrameworkSearch => "framework-search",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct InventoryDirectory {
    pub inventory: Digest,
    pub path: String,
    pub role: DirectoryRole,
}
#[derive(Debug, Eq, PartialEq)]
pub enum Argument {
    Literal(String),
    Slot(PathSlot),
    InventoryPath(InventoryPath),
    InventoryDirectory(InventoryDirectory),
    PrefixedDirectory {
        prefix: String,
        directory: InventoryDirectory,
    },
    PrefixedPath {
        prefix: String,
        inventory: Digest,
        path: String,
    },
}
#[derive(Debug, Eq, PartialEq)]
pub struct DriverCommand {
    pub executable: InventoryPath,
    pub arguments: Vec<Argument>,
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DriverStage {
    Compile,
    Link,
}
impl DriverStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compile => "compile",
            Self::Link => "link",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub struct ExpandedDriverStage {
    pub stage: DriverStage,
    pub commands: Vec<DriverCommand>,
}
#[derive(Debug, Eq, PartialEq)]
pub struct ToolInvocation {
    pub tool: String,
    pub arguments: Vec<Argument>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrivateDirectory {
    Home,
    Temporary,
    Tools,
}
impl PrivateDirectory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Temporary => "temporary",
            Self::Tools => "tools",
        }
    }
}
#[derive(Debug, Eq, PartialEq)]
pub enum EnvironmentValue {
    Literal(String),
    PrivateDirectory(PrivateDirectory),
    InventoryPath(InventoryPath),
}
#[derive(Debug, Eq, PartialEq)]
pub struct EnvironmentEntry {
    pub name: String,
    pub value: EnvironmentValue,
}
#[derive(Debug, Eq, PartialEq)]
pub struct ProfileSettings {
    pub target: String,
    pub profile: BuildProfile,
    pub compile: ToolInvocation,
    pub link: ToolInvocation,
    pub driver_commands: Vec<ExpandedDriverStage>,
    pub environment: Vec<EnvironmentEntry>,
}
