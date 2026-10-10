//! The Design 62 graph view: complete flat Instance records plus their digest.
use super::{
    Alias, CheckedInstanceGraph, Digest, InputError, Instance, InstanceDependency, ModuleId,
    ModuleOwner, PackageId, PackageKey, ReleaseId, SemanticContext, SourceId, Version,
    document::{Document, Value},
    encoding::{self, Record, Writer},
    graph::{Budget, MAX_INSTANCES, MAX_METADATA_BYTES, require},
};
use crate::canonical::Error;
use std::mem::size_of;

struct Graph<'a>(&'a CheckedInstanceGraph);
struct Instances<'a>(&'a [(Digest, Instance)]);
struct Entry<'a>(&'a Digest, &'a Instance);
impl Record for Graph<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("instances", &Instances(self.0.instances())),
            ("root", &self.0.root().as_str()),
        ])
    }
}
impl Record for Instances<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self.0.iter().map(|(digest, record)| Entry(digest, record)))
    }
}
impl Record for Entry<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self.1 {
            Instance::Local {
                local_content_digest,
                semantic_context,
                dependencies,
            } => writer.object(&[
                ("dependencies", dependencies),
                ("digest", &self.0.as_str()),
                ("kind", &"local"),
                ("local_content_digest", &local_content_digest.as_str()),
                ("semantic_context", semantic_context),
            ]),
            Instance::Published {
                release,
                semantic_context,
                dependencies,
            } => writer.object(&[
                ("dependencies", dependencies),
                ("digest", &self.0.as_str()),
                ("kind", &"published"),
                ("release", release),
                ("semantic_context", semantic_context),
            ]),
        }
    }
}
impl CheckedInstanceGraph {
    pub fn wire_len(&self, maximum: usize) -> Result<usize, InputError> {
        encoding::measured_len(&Graph(self), maximum)
    }
    pub fn wire_bytes(&self, maximum: usize) -> Result<Vec<u8>, InputError> {
        encoding::bytes(&Graph(self), maximum)
    }
    /// Read canonical graph bytes using the complete independently supplied module inventory.
    /// The allowance covers retained graph records and the temporary borrowed node index.
    pub fn read_wire(
        bytes: &[u8],
        modules: Vec<ModuleId>,
        maximum: usize,
    ) -> Result<Self, InputError> {
        require(
            bytes.len() <= maximum.min(MAX_METADATA_BYTES),
            "graph wire bytes exceed the metadata allowance",
        )?;
        let module_bytes = modules.iter().fold(
            modules.capacity().saturating_mul(size_of::<ModuleId>()),
            |total, module| {
                total
                    .saturating_add(module.domain.capacity())
                    .saturating_add(match &module.owner {
                        ModuleOwner::Local { instance } | ModuleOwner::Published { instance } => {
                            instance.storage_bytes()
                        }
                        ModuleOwner::Standard { bundle_digest } => bundle_digest.storage_bytes(),
                    })
            },
        );
        let mut budget =
            Budget::with_limit(size_of::<Self>().saturating_add(module_bytes), maximum)?;
        let document = Document::parse(bytes, &mut budget)?;
        let value = document.root();
        value.fields(&["instances", "root"])?;
        let root = digest(value.field("root")?, &mut budget)?;
        let entries = value.field("instances")?;
        require(
            entries.count() > 0 && entries.count() <= MAX_INSTANCES,
            "resolved graph needs 1–256 instances",
        )?;
        let mut instances = budget.vector(entries.count())?;
        for value in entries.array()? {
            let kind = value.field("kind")?.ascii()?;
            value.fields(match kind {
                "local" => &[
                    "dependencies",
                    "digest",
                    "kind",
                    "local_content_digest",
                    "semantic_context",
                ],
                "published" => &[
                    "dependencies",
                    "digest",
                    "kind",
                    "release",
                    "semantic_context",
                ],
                _ => return Err(InputError("unknown instance kind")),
            })?;
            let digest = digest(value.field("digest")?, &mut budget)?;
            let semantic_context = context(value.field("semantic_context")?, &mut budget)?;
            let dependencies = dependencies(value.field("dependencies")?, &mut budget)?;
            let instance = match kind {
                "local" => Instance::Local {
                    local_content_digest: self::digest(
                        value.field("local_content_digest")?,
                        &mut budget,
                    )?,
                    semantic_context,
                    dependencies,
                },
                _ => Instance::Published {
                    release: release(value.field("release")?, &mut budget)?,
                    semantic_context,
                    dependencies,
                },
            };
            instances.push((digest, instance));
        }
        drop(document);
        Self::admit_with_metadata_limit(root, instances, modules, maximum)
    }
}
fn digest(value: Value<'_>, budget: &mut Budget) -> Result<Digest, InputError> {
    require(
        crate::identity::valid_digest(value.ascii()?),
        "invalid package digest",
    )?;
    Digest::try_from(value.text(budget)?)
}
fn context(value: Value<'_>, budget: &mut Budget) -> Result<SemanticContext, InputError> {
    value.fields(&["language_profile", "standard_bundle_digest"])?;
    let profile = value.field("language_profile")?;
    let language_profile = profile.text(budget)?;
    require(
        !language_profile.is_empty() && language_profile.len() <= 4096,
        "invalid language profile",
    )?;
    let standard = value.field("standard_bundle_digest")?;
    Ok(SemanticContext {
        language_profile,
        standard_bundle_digest: if standard.null() {
            None
        } else {
            Some(digest(standard, budget)?)
        },
    })
}
fn dependencies(
    value: Value<'_>,
    budget: &mut Budget,
) -> Result<Vec<InstanceDependency>, InputError> {
    require(
        value.count() <= super::MAX_DIRECT_EDGES,
        "instance exceeds 64 dependencies",
    )?;
    let mut output = budget.vector(value.count())?;
    for edge in value.array()? {
        edge.fields(&["alias", "instance"])?;
        output.push(InstanceDependency {
            alias: Alias::try_from(edge.field("alias")?.text(budget)?)?,
            instance: digest(edge.field("instance")?, budget)?,
        });
    }
    Ok(output)
}
fn release(value: Value<'_>, budget: &mut Budget) -> Result<ReleaseId, InputError> {
    value.fields(&["content_digest", "package", "version"])?;
    let package = value.field("package")?;
    package.fields(&["package_key", "source_id"])?;
    let version = value.field("version")?.ascii()?;
    let (_, prerelease) = Version::validate(version)?;
    budget.reserve(prerelease.map_or(0, str::len))?;
    Ok(ReleaseId {
        package: PackageId {
            package_key: PackageKey::try_from(package.field("package_key")?.text(budget)?)?,
            source_id: SourceId::try_from(package.field("source_id")?.text(budget)?)?,
        },
        version: Version::parse(version)?,
        content_digest: digest(value.field("content_digest")?, budget)?,
    })
}
