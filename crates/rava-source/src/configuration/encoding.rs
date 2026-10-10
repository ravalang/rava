//! Borrowed canonical records; exact field order is part of each schema.
use super::records::*;
use crate::{
    canonical::Error,
    package_identity::{
        Digest, InputError,
        encoding::{self, Record, Writer},
    },
};

impl Record for Digest {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.string(self.as_str())
    }
}
macro_rules! word {
    ($($ty:ty),+ $(,)?) => {$(
        impl Record for $ty {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                writer.string(self.as_str())
            }
        }
    )+};
}
word!(
    BuildProfile,
    ObjectKind,
    ArtifactRole,
    ToolDataRole,
    AliasKind,
    DirectoryRole,
    PathSlot,
    DriverStage,
    PrivateDirectory
);

macro_rules! record {
    ($ty:ty, $value:ident, $fields:expr) => {
        impl Record for $ty {
            fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
                let $value = self;
                writer.object($fields)
            }
        }
        impl $ty {
            /// Encode these fields with the canonical schema ordering and final LF.
            /// Catalog admission validates the record's semantic relationships.
            pub fn canonical_bytes(&self, maximum: usize) -> Result<Vec<u8>, InputError> {
                encoding::bytes(self, maximum.min(super::MAX_INVENTORY_BYTES))
            }
        }
    };
}
struct Object<'a>(&'a [(&'a str, &'a dyn Record)]);
impl Record for Object<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(self.0)
    }
}
struct Empty;
impl Record for Empty {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.bytes(b"[]")
    }
}
record!(
    NativeToolIdentity,
    v,
    &[("digest", &v.digest), ("key", &v.key)]
);
record!(
    Toolchain,
    v,
    &[
        ("compiler", &v.compiler),
        ("core_catalog", &v.core_catalog),
        ("native_sdk", &v.native_sdk),
        ("native_tools", &v.native_tools),
        ("private_bridge", &v.private_bridge),
        ("profile_settings", &v.profile_settings),
        ("reference_runner", &v.reference_runner),
        ("release_version", &v.release_version),
        ("runtime", &v.runtime),
        ("rust_toolchain", &v.rust_toolchain),
        ("target_image", &v.target_image),
    ]
);
record!(
    Configuration,
    v,
    &[
        ("engines", &&["native", "reference"][..]),
        (
            "expected_standard_bundle_digest",
            &v.expected_standard_bundle_digest
        ),
        ("host_build_profile", &"native-host-v1"),
        ("language_profile", &v.language_profile),
        ("profile", &v.profile),
        ("root_configuration", &v.root_configuration),
        ("root_features", &v.root_features),
        ("schema", &"rava.build-configuration"),
        ("target", &v.target),
        ("toolchain", &v.toolchain),
        ("version", &1u64),
    ]
);
record!(
    ObjectIndex,
    v,
    &[
        ("digest", &v.digest),
        ("kind", &v.kind),
        ("length", &v.length)
    ]
);
record!(
    ReleaseAssociation,
    v,
    &[
        ("compiler_artifact", &v.compiler_artifact),
        ("target", &v.target)
    ]
);
record!(
    CatalogRow,
    v,
    &[
        ("profile", &v.profile),
        ("qualification", &v.qualification),
        ("target", &v.target),
        ("toolchain", &v.toolchain),
    ]
);
record!(
    Catalog,
    v,
    &[
        ("compiler", &v.compiler),
        ("core_catalog", &v.core_catalog),
        (
            "expected_standard_bundle_digest",
            &v.expected_standard_bundle_digest
        ),
        ("language_profile", &v.language_profile),
        ("objects", &v.objects),
        ("private_bridge", &v.private_bridge),
        ("release_version", &v.release_version),
        ("releases", &v.releases),
        ("rows", &v.rows),
        ("schema", &"rava.toolchain-catalog"),
        ("version", &1u64),
    ]
);
record!(
    InventoryFile,
    v,
    &[
        ("digest", &v.digest),
        ("executable", &v.executable),
        ("length", &v.length),
        ("path", &v.path),
    ]
);
record!(ArtifactEntry, v, &[("mode", &v.mode), ("path", &v.path)]);
record!(
    ArtifactInventory,
    v,
    &[
        ("compiler", &v.compiler),
        ("core_catalog", &v.core_catalog),
        ("entry", &v.entry),
        (
            "expected_standard_bundle_digest",
            &v.expected_standard_bundle_digest
        ),
        ("files", &v.files),
        ("private_bridge", &v.private_bridge),
        ("release_version", &v.release_version),
        ("role", &v.role),
        ("schema", &"rava.base-artifact-inventory"),
        ("target", &v.target),
        ("version", &1u64),
    ]
);
record!(
    QualificationCheck,
    v,
    &[("evidence_digest", &v.evidence_digest), ("key", &v.key)]
);
record!(
    CatalogQualification,
    v,
    &[
        ("checks", &v.checks),
        ("compiler_artifact", &v.compiler_artifact),
        ("maintainer", &v.maintainer),
        ("profile", &v.profile),
        ("reviewer", &v.reviewer),
        ("schema", &"rava.toolchain-qualification"),
        ("target", &v.target),
        ("toolchain_digest", &v.toolchain_digest),
        ("version", &1u64),
    ]
);
record!(
    InventoryAlias,
    v,
    &[("kind", &v.kind), ("path", &v.path), ("target", &v.target)]
);
impl Record for SearchQuery {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::File(v) => writer.object(&[("file", v)]),
            Self::Framework(v) => writer.object(&[("framework", v)]),
            Self::Library(v) => writer.object(&[("library", v)]),
        }
    }
}
record!(
    InventorySearch,
    v,
    &[
        ("candidates", &v.candidates),
        ("directory", &v.directory),
        ("query", &v.query)
    ]
);
record!(
    ToolData,
    v,
    &[
        ("aliases", &v.aliases),
        ("files", &v.files),
        ("role", &v.role),
        ("schema", &"rava.tool-data-inventory"),
        ("searches", &v.searches),
        ("target", &v.target),
        ("version", &1u64),
    ]
);
record!(
    NamedInventory,
    v,
    &[("inventory", &v.inventory), ("key", &v.key)]
);
record!(
    NativeTool,
    v,
    &[
        ("data", &v.data),
        ("entry", &v.entry),
        ("files", &v.files),
        ("key", &v.key),
        ("schema", &"rava.native-tool-inventory"),
        ("target", &v.target),
        ("version", &1u64),
    ]
);
record!(
    OperatingSystem,
    v,
    &[
        ("build", &v.build),
        ("name", &v.name),
        ("version", &v.version)
    ]
);
record!(Abi, v, &[("family", &v.family), ("version", &v.version)]);
record!(
    Prerequisite,
    v,
    &[
        ("inventory", &v.inventory),
        ("key", &v.key),
        ("kind", &v.kind),
        ("names", &v.names),
        ("version", &v.version),
    ]
);
struct Image<'a>(&'a Digest);
impl Record for Image<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[("digest", self.0), ("kind", &"oci")])
    }
}
record!(
    TargetImage,
    v,
    &[
        ("abi", &v.abi),
        ("architecture", &v.architecture),
        ("image", &v.image.as_ref().map(Image)),
        ("os", &v.os),
        ("prerequisites", &v.prerequisites),
        ("schema", &"rava.target-image"),
        ("sysroot", &v.sysroot),
        ("target", &v.target),
        ("version", &1u64),
    ]
);
record!(
    InventoryPath,
    v,
    &[("inventory", &v.inventory), ("path", &v.path)]
);
record!(
    InventoryDirectory,
    v,
    &[
        ("inventory", &v.inventory),
        ("path", &v.path),
        ("role", &v.role)
    ]
);
impl Record for Argument {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::Literal(value) => writer.object(&[("literal", value)]),
            Self::Slot(value) => writer.object(&[("slot", value)]),
            Self::InventoryPath(value) => writer.object(&[("inventory_path", value)]),
            Self::InventoryDirectory(value) => writer.object(&[("inventory_directory", value)]),
            Self::PrefixedDirectory { prefix, directory } => writer.object(&[(
                "prefixed_directory",
                &Object(&[
                    ("inventory", &directory.inventory),
                    ("path", &directory.path),
                    ("prefix", prefix),
                    ("role", &directory.role),
                ]),
            )]),
            Self::PrefixedPath {
                prefix,
                inventory,
                path,
            } => writer.object(&[(
                "prefixed_path",
                &Object(&[("inventory", inventory), ("path", path), ("prefix", prefix)]),
            )]),
        }
    }
}
record!(
    DriverCommand,
    v,
    &[("arguments", &v.arguments), ("executable", &v.executable)]
);
record!(
    ExpandedDriverStage,
    v,
    &[("commands", &v.commands), ("stage", &v.stage)]
);
record!(
    ToolInvocation,
    v,
    &[("arguments", &v.arguments), ("tool", &v.tool)]
);
impl Record for EnvironmentValue {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::Literal(value) => writer.object(&[("literal", value)]),
            Self::PrivateDirectory(value) => writer.object(&[("private_directory", value)]),
            Self::InventoryPath(value) => writer.object(&[("inventory_path", value)]),
        }
    }
}
record!(
    EnvironmentEntry,
    v,
    &[("name", &v.name), ("value", &v.value)]
);
record!(
    ProfileSettings,
    v,
    &[
        ("compile", &v.compile),
        ("driver_commands", &v.driver_commands),
        ("environment", &v.environment),
        ("link", &v.link),
        (
            "llvm",
            &Object(&[("debug", &"none"), ("source_filename", &"rava")])
        ),
        ("native_abi", &1u64),
        ("path_remapping", &Empty),
        ("profile", &v.profile),
        ("schema", &"rava.profile-settings"),
        ("target", &v.target),
        ("version", &1u64),
    ]
);
