//! Strict borrowed decoding before checked catalog relationship admission.
use super::{admission::*, *};
use crate::package_identity::{Digest, InputError, document::Value};

mod namespace;

fn input<T>(value: Result<T, InputError>, field: &'static str) -> Result<T, ConfigurationError> {
    value.map_err(|e| fail(ConfigurationErrorKind::Shape, field, e.0))
}
fn field<'a>(value: Value<'a>, name: &'static str) -> Result<Value<'a>, ConfigurationError> {
    input(value.field(name), name)
}
fn fields(value: Value<'_>, names: &[&str]) -> Result<(), ConfigurationError> {
    input(value.fields(names), "record fields")
}
fn word(value: Value<'_>) -> Result<&str, ConfigurationError> {
    input(value.ascii(), "enumeration")
}
fn schema(value: Value<'_>, expected: &str) -> Result<(), ConfigurationError> {
    require(
        word(field(value, "schema")?)? == expected,
        "schema",
        "unsupported record schema",
    )?;
    require(
        input(field(value, "version")?.number(), "version")? == 1,
        "version",
        "unsupported record version",
    )
}
fn profile(value: Value<'_>) -> Result<BuildProfile, ConfigurationError> {
    match word(value)? {
        "development" => Ok(BuildProfile::Development),
        "release" => Ok(BuildProfile::Release),
        _ => Err(fail(
            ConfigurationErrorKind::Unsupported,
            "profile",
            "unsupported build profile",
        )),
    }
}
pub(super) fn valid_target(target: &str) -> bool {
    matches!(target, "aarch64-apple-darwin" | "aarch64-unknown-linux-gnu")
}
pub(super) fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn path(value: &str, root: bool) -> Result<(), ConfigurationError> {
    require(
        (root && value.is_empty())
            || (!value.is_empty()
                && !value.contains(['\\', '\0'])
                && value.split('/').all(|p| !matches!(p, "" | "." | ".."))),
        "path",
        "expected a relative POSIX inventory path",
    )
}
fn role(value: Value<'_>) -> Result<ArtifactRole, ConfigurationError> {
    match word(value)? {
        "compiler" => Ok(ArtifactRole::Compiler),
        "runtime" => Ok(ArtifactRole::Runtime),
        "reference" => Ok(ArtifactRole::Reference),
        _ => Err(fail(
            ConfigurationErrorKind::Shape,
            "role",
            "unsupported artifact role",
        )),
    }
}
fn data_role(value: Value<'_>) -> Result<ToolDataRole, ConfigurationError> {
    match word(value)? {
        "sysroot" => Ok(ToolDataRole::Sysroot),
        "resource" => Ok(ToolDataRole::Resource),
        "library" => Ok(ToolDataRole::Library),
        "framework" => Ok(ToolDataRole::Framework),
        "loader" => Ok(ToolDataRole::Loader),
        "startup" => Ok(ToolDataRole::Startup),
        _ => Err(fail(
            ConfigurationErrorKind::Shape,
            "role",
            "unsupported tool-data role",
        )),
    }
}
fn kind(value: Value<'_>) -> Result<ObjectKind, ConfigurationError> {
    match word(value)? {
        "semantic-sources" => Ok(ObjectKind::SemanticSources),
        "private-bridge" => Ok(ObjectKind::PrivateBridge),
        "standard-catalog" => Ok(ObjectKind::StandardCatalog),
        "artifact" => Ok(ObjectKind::Artifact),
        "native-tool" => Ok(ObjectKind::NativeTool),
        "tool-data" => Ok(ObjectKind::ToolData),
        "target-image" => Ok(ObjectKind::TargetImage),
        "profile-settings" => Ok(ObjectKind::ProfileSettings),
        "qualification" => Ok(ObjectKind::Qualification),
        "evidence" => Ok(ObjectKind::Evidence),
        _ => Err(fail(
            ConfigurationErrorKind::Shape,
            "kind",
            "unsupported catalog object kind",
        )),
    }
}
fn ordered<T, K: Ord + ?Sized>(
    values: &[T],
    key: impl Fn(&T) -> &K,
) -> Result<(), ConfigurationError> {
    require(
        values.windows(2).all(|pair| key(&pair[0]) < key(&pair[1])),
        "record order",
        "rows must have distinct keys in canonical order",
    )
}
pub(super) struct Parser<'a> {
    pub ledger: &'a mut Ledger,
    pub file_count: &'a mut usize,
}
impl Parser<'_> {
    fn text(&mut self, v: Value<'_>, k: &'static str) -> Result<String, ConfigurationError> {
        self.ledger.text(field(v, k)?, k)
    }
    fn digest(&mut self, v: Value<'_>, k: &'static str) -> Result<Digest, ConfigurationError> {
        self.ledger.digest(field(v, k)?, k)
    }
    fn optional_digest(
        &mut self,
        v: Value<'_>,
        k: &'static str,
    ) -> Result<Option<Digest>, ConfigurationError> {
        let value = field(v, k)?;
        if value.null() {
            Ok(None)
        } else {
            self.ledger.digest(value, k).map(Some)
        }
    }
    fn target(&mut self, v: Value<'_>) -> Result<String, ConfigurationError> {
        let target = self.text(v, "target")?;
        require(
            valid_target(&target),
            "target",
            "unsupported configured target",
        )?;
        Ok(target)
    }
    fn key(&mut self, v: Value<'_>) -> Result<String, ConfigurationError> {
        let key = self.text(v, "key")?;
        require(
            valid_name(&key),
            "key",
            "expected a lowercase inventory key",
        )?;
        Ok(key)
    }
    fn array<T>(
        &mut self,
        v: Value<'_>,
        maximum: usize,
        mut parse: impl FnMut(&mut Self, Value<'_>) -> Result<T, ConfigurationError>,
    ) -> Result<Vec<T>, ConfigurationError> {
        let values = input(v.array(), "array")?;
        bound("configured array rows", maximum, v.count())?;
        let mut result = self.ledger.vector(v.count())?;
        for value in values {
            result.push(parse(self, value)?);
        }
        Ok(result)
    }
    fn strings(&mut self, v: Value<'_>, maximum: usize) -> Result<Vec<String>, ConfigurationError> {
        let result = self.array(v, maximum, |p, v| p.ledger.text(v, "string array"))?;
        ordered(&result, String::as_str)?;
        Ok(result)
    }
    pub(super) fn toolchain(&mut self, v: Value<'_>) -> Result<Toolchain, ConfigurationError> {
        fields(
            v,
            &[
                "compiler",
                "core_catalog",
                "native_sdk",
                "native_tools",
                "private_bridge",
                "profile_settings",
                "reference_runner",
                "release_version",
                "runtime",
                "rust_toolchain",
                "target_image",
            ],
        )?;
        let native_tools = self.array(field(v, "native_tools")?, 1, |p, v| {
            fields(v, &["digest", "key"])?;
            Ok(NativeToolIdentity {
                digest: p.digest(v, "digest")?,
                key: p.key(v)?,
            })
        })?;
        require(
            native_tools.len() == 1 && native_tools[0].key == "cc",
            "native_tools",
            "native-host-v1 selects exactly the cc tool",
        )?;
        let native_sdk = self.optional_digest(v, "native_sdk")?;
        let rust_toolchain = self.optional_digest(v, "rust_toolchain")?;
        require(
            native_sdk.is_none() && rust_toolchain.is_none(),
            "toolchain",
            "pure Rava uses null native SDK and Rust composition identities",
        )?;
        Ok(Toolchain {
            release_version: self.text(v, "release_version")?,
            compiler: self.digest(v, "compiler")?,
            core_catalog: self.digest(v, "core_catalog")?,
            runtime: self.digest(v, "runtime")?,
            reference_runner: self.digest(v, "reference_runner")?,
            private_bridge: self.digest(v, "private_bridge")?,
            native_sdk,
            rust_toolchain,
            native_tools,
            target_image: self.digest(v, "target_image")?,
            profile_settings: self.digest(v, "profile_settings")?,
        })
    }
    pub(super) fn catalog(&mut self, v: Value<'_>) -> Result<Catalog, ConfigurationError> {
        fields(
            v,
            &[
                "compiler",
                "core_catalog",
                "expected_standard_bundle_digest",
                "language_profile",
                "objects",
                "private_bridge",
                "release_version",
                "releases",
                "rows",
                "schema",
                "version",
            ],
        )?;
        schema(v, "rava.toolchain-catalog")?;
        let releases = self.array(field(v, "releases")?, 2, |p, v| {
            fields(v, &["compiler_artifact", "target"])?;
            Ok(ReleaseAssociation {
                target: p.target(v)?,
                compiler_artifact: p.digest(v, "compiler_artifact")?,
            })
        })?;
        ordered(&releases, |r| r.target.as_str())?;
        let rows = self.array(field(v, "rows")?, 4, |p, v| {
            fields(v, &["profile", "qualification", "target", "toolchain"])?;
            Ok(CatalogRow {
                target: p.target(v)?,
                profile: profile(field(v, "profile")?)?,
                toolchain: p.toolchain(field(v, "toolchain")?)?,
                qualification: p.digest(v, "qualification")?,
            })
        })?;
        require(
            !rows.is_empty()
                && rows
                    .windows(2)
                    .all(|p| (&p[0].target, p[0].profile) < (&p[1].target, p[1].profile)),
            "rows",
            "catalog rows must be nonempty and sorted by distinct target/profile",
        )?;
        let objects = self.array(field(v, "objects")?, MAX_OBJECTS, |p, v| {
            fields(v, &["digest", "kind", "length"])?;
            Ok(ObjectIndex {
                digest: p.digest(v, "digest")?,
                kind: kind(field(v, "kind")?)?,
                length: input(field(v, "length")?.number(), "length")?,
            })
        })?;
        ordered(&objects, |r| &r.digest)?;
        Ok(Catalog {
            release_version: self.text(v, "release_version")?,
            language_profile: self.text(v, "language_profile")?,
            compiler: self.digest(v, "compiler")?,
            core_catalog: self.digest(v, "core_catalog")?,
            private_bridge: self.digest(v, "private_bridge")?,
            expected_standard_bundle_digest: self.digest(v, "expected_standard_bundle_digest")?,
            releases,
            rows,
            objects,
        })
    }
    fn files(&mut self, v: Value<'_>) -> Result<Vec<InventoryFile>, ConfigurationError> {
        *self.file_count = self.file_count.saturating_add(v.count());
        bound("inventory files", MAX_FILES, *self.file_count)?;
        let files = self.array(v, MAX_FILES, |p, v| {
            fields(v, &["digest", "executable", "length", "path"])?;
            let name = p.text(v, "path")?;
            path(&name, false)?;
            Ok(InventoryFile {
                path: name,
                length: input(field(v, "length")?.number(), "length")?,
                digest: p.digest(v, "digest")?,
                executable: input(field(v, "executable")?.boolean(), "executable")?,
            })
        })?;
        ordered(&files, |r| r.path.as_str())?;
        Ok(files)
    }
    pub(super) fn artifact(
        &mut self,
        v: Value<'_>,
    ) -> Result<ArtifactInventory, ConfigurationError> {
        fields(
            v,
            &[
                "compiler",
                "core_catalog",
                "entry",
                "expected_standard_bundle_digest",
                "files",
                "private_bridge",
                "release_version",
                "role",
                "schema",
                "target",
                "version",
            ],
        )?;
        schema(v, "rava.base-artifact-inventory")?;
        let entry = field(v, "entry")?;
        let entry = if entry.null() {
            None
        } else {
            fields(entry, &["mode", "path"])?;
            let name = self.text(entry, "path")?;
            path(&name, false)?;
            let mode = role(field(entry, "mode")?)?;
            require(
                mode != ArtifactRole::Runtime,
                "entry.mode",
                "runtime inventory has no executable entry",
            )?;
            Some(ArtifactEntry { path: name, mode })
        };
        Ok(ArtifactInventory {
            role: role(field(v, "role")?)?,
            release_version: self.text(v, "release_version")?,
            target: self.target(v)?,
            compiler: self.digest(v, "compiler")?,
            core_catalog: self.digest(v, "core_catalog")?,
            private_bridge: self.digest(v, "private_bridge")?,
            expected_standard_bundle_digest: self.digest(v, "expected_standard_bundle_digest")?,
            entry,
            files: self.files(field(v, "files")?)?,
        })
    }
    pub(super) fn qualification(
        &mut self,
        v: Value<'_>,
    ) -> Result<CatalogQualification, ConfigurationError> {
        fields(
            v,
            &[
                "checks",
                "compiler_artifact",
                "maintainer",
                "profile",
                "reviewer",
                "schema",
                "target",
                "toolchain_digest",
                "version",
            ],
        )?;
        schema(v, "rava.toolchain-qualification")?;
        let checks = self.array(field(v, "checks")?, 7, |p, v| {
            fields(v, &["evidence_digest", "key"])?;
            Ok(QualificationCheck {
                key: p.key(v)?,
                evidence_digest: p.digest(v, "evidence_digest")?,
            })
        })?;
        const KEYS: [&str; 7] = [
            "compiler-identity",
            "environment",
            "native",
            "reference",
            "relocation",
            "standard",
            "tool-closure",
        ];
        require(
            checks.len() == KEYS.len() && checks.iter().zip(KEYS).all(|(c, k)| c.key == k),
            "checks",
            "qualification needs each required check in canonical order",
        )?;
        let maintainer = self.text(v, "maintainer")?;
        let reviewer = self.text(v, "reviewer")?;
        require(
            !maintainer.is_empty() && !reviewer.is_empty(),
            "reviewer",
            "qualification names its maintainer and reviewer",
        )?;
        Ok(CatalogQualification {
            target: self.target(v)?,
            profile: profile(field(v, "profile")?)?,
            toolchain_digest: self.digest(v, "toolchain_digest")?,
            compiler_artifact: self.digest(v, "compiler_artifact")?,
            checks,
            maintainer,
            reviewer,
        })
    }
    pub(super) fn tool_data(&mut self, v: Value<'_>) -> Result<ToolData, ConfigurationError> {
        fields(
            v,
            &[
                "aliases", "files", "role", "schema", "searches", "target", "version",
            ],
        )?;
        schema(v, "rava.tool-data-inventory")?;
        let data = ToolData {
            target: self.target(v)?,
            role: data_role(field(v, "role")?)?,
            files: self.files(field(v, "files")?)?,
            aliases: self.aliases(field(v, "aliases")?)?,
            searches: self.searches(field(v, "searches")?)?,
        };
        super::namespace::validate(&data, self.ledger)?;
        Ok(data)
    }
    pub(super) fn native_tool(&mut self, v: Value<'_>) -> Result<NativeTool, ConfigurationError> {
        fields(
            v,
            &[
                "data", "entry", "files", "key", "schema", "target", "version",
            ],
        )?;
        schema(v, "rava.native-tool-inventory")?;
        let key = self.key(v)?;
        require(key == "cc", "key", "native-host-v1 selects cc")?;
        let entry = self.text(v, "entry")?;
        path(&entry, false)?;
        let files = self.files(field(v, "files")?)?;
        require(
            files.iter().any(|f| f.path == entry && f.executable),
            "entry",
            "tool entry names an executable inventory file",
        )?;
        let data = self.array(field(v, "data")?, MAX_OBJECTS, |p, v| {
            fields(v, &["inventory", "key"])?;
            Ok(NamedInventory {
                key: p.key(v)?,
                inventory: p.digest(v, "inventory")?,
            })
        })?;
        ordered(&data, |r| r.key.as_str())?;
        Ok(NativeTool {
            key,
            target: self.target(v)?,
            entry,
            files,
            data,
        })
    }
    pub(super) fn target_image(&mut self, v: Value<'_>) -> Result<TargetImage, ConfigurationError> {
        fields(
            v,
            &[
                "abi",
                "architecture",
                "image",
                "os",
                "prerequisites",
                "schema",
                "sysroot",
                "target",
                "version",
            ],
        )?;
        schema(v, "rava.target-image")?;
        let target = self.target(v)?;
        let architecture = self.text(v, "architecture")?;
        require(
            architecture == "aarch64",
            "architecture",
            "expected the selected target architecture",
        )?;
        let os = field(v, "os")?;
        fields(os, &["build", "name", "version"])?;
        let os = OperatingSystem {
            name: self.text(os, "name")?,
            version: self.text(os, "version")?,
            build: self.text(os, "build")?,
        };
        let abi = field(v, "abi")?;
        fields(abi, &["family", "version"])?;
        let abi = Abi {
            family: self.text(abi, "family")?,
            version: self.text(abi, "version")?,
        };
        require(
            if target == "aarch64-apple-darwin" {
                os.name == "macos" && abi.family == "darwin"
            } else {
                os.name == "linux" && abi.family == "gnu"
            },
            "target image",
            "OS and ABI agree with target",
        )?;
        let prerequisites = self.array(field(v, "prerequisites")?, MAX_OBJECTS, |p, v| {
            fields(v, &["inventory", "key", "kind", "names", "version"])?;
            let kind = data_role(field(v, "kind")?)?;
            require(
                matches!(
                    kind,
                    ToolDataRole::Library
                        | ToolDataRole::Framework
                        | ToolDataRole::Loader
                        | ToolDataRole::Startup
                ),
                "prerequisite kind",
                "expected a platform prerequisite role",
            )?;
            let version = field(v, "version")?;
            let version = if version.null() {
                None
            } else {
                Some(p.ledger.text(version, "prerequisite version")?)
            };
            let names = p.strings(field(v, "names")?, MAX_FILES)?;
            require(
                !names.is_empty() && names.iter().all(|n| !n.is_empty()),
                "names",
                "prerequisite names identify logical members",
            )?;
            Ok(Prerequisite {
                key: p.key(v)?,
                kind,
                names,
                version,
                inventory: p.digest(v, "inventory")?,
            })
        })?;
        ordered(&prerequisites, |r| r.key.as_str())?;
        let image = field(v, "image")?;
        let image = if image.null() {
            None
        } else {
            fields(image, &["digest", "kind"])?;
            require(
                word(field(image, "kind")?)? == "oci",
                "image.kind",
                "expected OCI image identity",
            )?;
            Some(self.digest(image, "digest")?)
        };
        Ok(TargetImage {
            target,
            architecture,
            os,
            abi,
            sysroot: self.digest(v, "sysroot")?,
            prerequisites,
            image,
        })
    }
    fn inventory_path(
        &mut self,
        v: Value<'_>,
        root: bool,
    ) -> Result<InventoryPath, ConfigurationError> {
        fields(v, &["inventory", "path"])?;
        let name = self.text(v, "path")?;
        path(&name, root)?;
        Ok(InventoryPath {
            inventory: self.digest(v, "inventory")?,
            path: name,
        })
    }
    fn argument(&mut self, v: Value<'_>) -> Result<Argument, ConfigurationError> {
        require(v.count() == 1, "argument", "argument has one tagged field")?;
        if let Ok(value) = v.field("literal") {
            return self
                .ledger
                .text(value, "argument literal")
                .map(Argument::Literal);
        }
        if let Ok(value) = v.field("slot") {
            return Ok(Argument::Slot(match word(value)? {
                "source" => PathSlot::Source,
                "object" => PathSlot::Object,
                "runtime" => PathSlot::Runtime,
                "output" => PathSlot::Output,
                _ => {
                    return Err(fail(
                        ConfigurationErrorKind::Shape,
                        "slot",
                        "unknown stage slot",
                    ));
                }
            }));
        }
        if let Ok(value) = v.field("inventory_path") {
            return self
                .inventory_path(value, false)
                .map(Argument::InventoryPath);
        }
        if let Ok(value) = v.field("inventory_directory") {
            fields(value, &["inventory", "path", "role"])?;
            return self
                .inventory_directory(value)
                .map(Argument::InventoryDirectory);
        }
        if let Ok(value) = v.field("prefixed_directory") {
            fields(value, &["inventory", "path", "prefix", "role"])?;
            let prefix = self.text(value, "prefix")?;
            require(
                !prefix.is_empty() && !prefix.contains('\0'),
                "prefix",
                "directory prefix is nonempty and contains no NUL",
            )?;
            return Ok(Argument::PrefixedDirectory {
                prefix,
                directory: self.inventory_directory(value)?,
            });
        }
        let value = field(v, "prefixed_path")?;
        fields(value, &["inventory", "path", "prefix"])?;
        let name = self.text(value, "path")?;
        path(&name, false)?;
        let prefix = self.text(value, "prefix")?;
        require(
            !prefix.is_empty(),
            "prefix",
            "joined inventory path retains a nonempty prefix",
        )?;
        Ok(Argument::PrefixedPath {
            prefix,
            inventory: self.digest(value, "inventory")?,
            path: name,
        })
    }
    fn arguments(&mut self, v: Value<'_>) -> Result<Vec<Argument>, ConfigurationError> {
        self.array(v, MAX_ARGUMENTS, Self::argument)
    }
    fn invocation(&mut self, v: Value<'_>) -> Result<ToolInvocation, ConfigurationError> {
        fields(v, &["arguments", "tool"])?;
        Ok(ToolInvocation {
            tool: self.text(v, "tool")?,
            arguments: self.arguments(field(v, "arguments")?)?,
        })
    }
    pub(super) fn settings(&mut self, v: Value<'_>) -> Result<ProfileSettings, ConfigurationError> {
        fields(
            v,
            &[
                "compile",
                "driver_commands",
                "environment",
                "link",
                "llvm",
                "native_abi",
                "path_remapping",
                "profile",
                "schema",
                "target",
                "version",
            ],
        )?;
        schema(v, "rava.profile-settings")?;
        require(
            input(field(v, "native_abi")?.number(), "native_abi")? == 1,
            "native_abi",
            "unsupported native ABI",
        )?;
        let llvm = field(v, "llvm")?;
        fields(llvm, &["debug", "source_filename"])?;
        require(
            word(field(llvm, "debug")?)? == "none"
                && word(field(llvm, "source_filename")?)? == "rava",
            "llvm",
            "profile uses the admitted LLVM identity",
        )?;
        let remapping = field(v, "path_remapping")?;
        input(remapping.array(), "path_remapping")?;
        require(
            remapping.count() == 0,
            "path_remapping",
            "initial profiles retain empty remapping",
        )?;
        let driver_commands = self.array(field(v, "driver_commands")?, 2, |p, v| {
            fields(v, &["commands", "stage"])?;
            let stage = match word(field(v, "stage")?)? {
                "compile" => DriverStage::Compile,
                "link" => DriverStage::Link,
                _ => {
                    return Err(fail(
                        ConfigurationErrorKind::Shape,
                        "stage",
                        "unknown driver stage",
                    ));
                }
            };
            let commands = p.array(field(v, "commands")?, MAX_COMMANDS, |p, v| {
                fields(v, &["arguments", "executable"])?;
                Ok(DriverCommand {
                    executable: p.inventory_path(field(v, "executable")?, false)?,
                    arguments: p.arguments(field(v, "arguments")?)?,
                })
            })?;
            require(
                !commands.is_empty(),
                "commands",
                "expanded driver stage retains at least one command",
            )?;
            Ok(ExpandedDriverStage { stage, commands })
        })?;
        require(
            driver_commands.len() == 2
                && driver_commands[0].stage == DriverStage::Compile
                && driver_commands[1].stage == DriverStage::Link,
            "driver_commands",
            "expanded stages occur in compile/link order",
        )?;
        let environment = self.array(field(v, "environment")?, 128, |p, v| {
            fields(v, &["name", "value"])?;
            let name = p.text(v, "name")?;
            let value = field(v, "value")?;
            require(
                value.count() == 1,
                "environment value",
                "environment value has one tagged field",
            )?;
            let value = if let Ok(v) = value.field("literal") {
                EnvironmentValue::Literal(p.ledger.text(v, "environment literal")?)
            } else if let Ok(v) = value.field("private_directory") {
                EnvironmentValue::PrivateDirectory(match word(v)? {
                    "home" => PrivateDirectory::Home,
                    "temporary" => PrivateDirectory::Temporary,
                    "tools" => PrivateDirectory::Tools,
                    _ => {
                        return Err(fail(
                            ConfigurationErrorKind::Shape,
                            "private_directory",
                            "unknown private directory",
                        ));
                    }
                })
            } else {
                EnvironmentValue::InventoryPath(
                    p.inventory_path(field(value, "inventory_path")?, name == "SDKROOT")?,
                )
            };
            Ok(EnvironmentEntry { name, value })
        })?;
        ordered(&environment, |r| r.name.as_str())?;
        let environment_bytes = environment.iter().fold(0usize, |n, e| {
            n.saturating_add(e.name.len())
                .saturating_add(match &e.value {
                    EnvironmentValue::Literal(s) => s.len(),
                    EnvironmentValue::InventoryPath(p) => p.path.len(),
                    EnvironmentValue::PrivateDirectory(_) => 0,
                })
        });
        bound("environment bytes", 64 * 1024, environment_bytes)?;
        Ok(ProfileSettings {
            target: self.target(v)?,
            profile: profile(field(v, "profile")?)?,
            compile: self.invocation(field(v, "compile")?)?,
            link: self.invocation(field(v, "link")?)?,
            driver_commands,
            environment,
        })
    }
}
