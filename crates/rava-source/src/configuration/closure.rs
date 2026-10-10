//! Closed role/target relationships over an already digest-checked object table.
use super::{
    admission::*,
    catalog::{ObjectRecord, hash},
    *,
};
use crate::package_identity::Digest;

mod directories;
pub(super) mod loader;
mod settings;

struct Closure<'a> {
    catalog: &'a CheckedToolchainCatalog,
    visited: Vec<bool>,
    row_objects: Vec<bool>,
}
impl<'a> Closure<'a> {
    fn object(
        &mut self,
        digest: &Digest,
        kind: ObjectKind,
    ) -> Result<&'a ObjectRecord, ConfigurationError> {
        let i = self.catalog.object(digest).ok_or_else(|| {
            fail(
                ConfigurationErrorKind::Missing,
                "object",
                "a referenced inventory object is missing",
            )
        })?;
        require(
            self.catalog.record.objects[i].kind == kind,
            "object kind",
            "referenced inventory has the required kind",
        )?;
        self.visited[i] = true;
        self.row_objects[i] = true;
        Ok(&self.catalog.records[i])
    }
    fn artifact(
        &mut self,
        digest: &Digest,
        role: ArtifactRole,
        target: &str,
    ) -> Result<&'a ArtifactInventory, ConfigurationError> {
        let ObjectRecord::Artifact(record) = self.object(digest, ObjectKind::Artifact)? else {
            unreachable!()
        };
        let catalog = &self.catalog.record;
        require(
            record.role == role
                && record.target == target
                && record.release_version == catalog.release_version
                && record.compiler == catalog.compiler
                && record.core_catalog == catalog.core_catalog
                && record.private_bridge == catalog.private_bridge
                && record.expected_standard_bundle_digest
                    == catalog.expected_standard_bundle_digest,
            "artifact identity",
            "base artifact agrees with its target, role and compiler semantic inputs",
        )?;
        let (path, executable) = if role == ArtifactRole::Runtime {
            ("bin/librava_runtime.a", false)
        } else {
            ("bin/rava", true)
        };
        require(
            record.files.len() == 1
                && record.files[0].path == path
                && record.files[0].executable == executable,
            "artifact files",
            "base artifact retains exactly its role-specific payload file",
        )?;
        require(
            if role == ArtifactRole::Runtime {
                record.entry.is_none()
            } else {
                record
                    .entry
                    .as_ref()
                    .is_some_and(|e| e.mode == role && e.path == path)
            },
            "artifact entry",
            "base artifact entry agrees with its role",
        )?;
        Ok(record)
    }
    fn data(
        &mut self,
        digest: &Digest,
        target: &str,
        role: Option<ToolDataRole>,
    ) -> Result<&'a ToolData, ConfigurationError> {
        let ObjectRecord::ToolData(data) = self.object(digest, ObjectKind::ToolData)? else {
            unreachable!()
        };
        require(
            data.target == target && role.is_none_or(|r| r == data.role),
            "tool data",
            "tool data has the required target and role",
        )?;
        Ok(data)
    }
    fn row(&mut self, row: &CatalogRow, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
        self.row_objects.fill(false);
        let catalog = &self.catalog.record;
        let chain = &row.toolchain;
        require(
            chain.release_version == catalog.release_version
                && chain.compiler == catalog.compiler
                && chain.core_catalog == catalog.core_catalog
                && chain.private_bridge == catalog.private_bridge,
            "toolchain identity",
            "each row uses the catalog's compiler semantic identities",
        )?;
        let release = catalog
            .releases
            .iter()
            .find(|r| r.target == row.target)
            .ok_or_else(|| {
                fail(
                    ConfigurationErrorKind::Missing,
                    "release",
                    "target row has no compiler artifact association",
                )
            })?;
        let compiler = self.artifact(
            &release.compiler_artifact,
            ArtifactRole::Compiler,
            &row.target,
        )?;
        let reference = self.artifact(
            &chain.reference_runner,
            ArtifactRole::Reference,
            &row.target,
        )?;
        self.artifact(&chain.runtime, ArtifactRole::Runtime, &row.target)?;
        require(
            reference.files[0].length == compiler.files[0].length
                && reference.files[0].digest == compiler.files[0].digest,
            "reference artifact",
            "reference entry uses the exact compiler executable bytes",
        )?;
        let ObjectRecord::NativeTool(tool) =
            self.object(&chain.native_tools[0].digest, ObjectKind::NativeTool)?
        else {
            unreachable!()
        };
        require(
            tool.target == row.target && tool.key == chain.native_tools[0].key,
            "native tool",
            "native tool agrees with row target and key",
        )?;
        for data in &tool.data {
            self.data(&data.inventory, &row.target, None)?;
        }
        let loader = tool
            .data
            .iter()
            .find(|data| data.key == "loader")
            .ok_or_else(|| {
                fail(
                    ConfigurationErrorKind::Missing,
                    "loader namespace",
                    "selected native tools retain their loader namespace inventory",
                )
            })?;
        let namespace = self.data(&loader.inventory, &row.target, Some(ToolDataRole::Loader))?;
        require(
            namespace.files == tool.files,
            "loader namespace",
            "loader namespace mirrors the selected tool input identities",
        )?;
        let ObjectRecord::TargetImage(image) =
            self.object(&chain.target_image, ObjectKind::TargetImage)?
        else {
            unreachable!()
        };
        require(
            image.target == row.target,
            "target_image",
            "target image agrees with selected row",
        )?;
        loader::policy(namespace, image, &loader.inventory, ledger)?;
        self.data(&image.sysroot, &row.target, Some(ToolDataRole::Sysroot))?;
        for prerequisite in &image.prerequisites {
            let data = self.data(
                &prerequisite.inventory,
                &row.target,
                Some(prerequisite.kind),
            )?;
            require(
                !data.files.is_empty(),
                "prerequisite files",
                "required image prerequisites retain actual files",
            )?;
        }
        if row.target == "aarch64-apple-darwin" {
            require(
                image
                    .prerequisites
                    .iter()
                    .find(|p| p.key == "loader")
                    .is_some_and(|p| {
                        p.kind == ToolDataRole::Loader
                            && p.inventory == loader.inventory
                            && p.names.iter().all(|name| name.starts_with('/'))
                    }),
                "loader prerequisite",
                "macOS target cache members bind the selected tool loader inventory",
            )?;
        }
        let ObjectRecord::ProfileSettings(settings) =
            self.object(&chain.profile_settings, ObjectKind::ProfileSettings)?
        else {
            unreachable!()
        };
        require(
            settings.target == row.target && settings.profile == row.profile,
            "profile_settings",
            "settings agree with selected target/profile",
        )?;
        self.settings(settings, row, tool, image, ledger)?;
        let ObjectRecord::Qualification(qualification) =
            self.object(&row.qualification, ObjectKind::Qualification)?
        else {
            unreachable!()
        };
        let before = ledger.used();
        let bytes = ledger.encode(chain)?;
        let digest = hash(&bytes, ledger)?;
        require(
            qualification.target == row.target
                && qualification.profile == row.profile
                && qualification.toolchain_digest == digest
                && qualification.compiler_artifact == release.compiler_artifact,
            "qualification",
            "qualification binds this exact Toolchain and compiler artifact",
        )?;
        drop(bytes);
        drop(digest);
        ledger.release(ledger.used() - before);
        for check in &qualification.checks {
            self.object(&check.evidence_digest, ObjectKind::Evidence)?;
        }
        Ok(())
    }
    fn permitted(&self, digest: &Digest) -> bool {
        self.catalog
            .object(digest)
            .is_some_and(|i| self.row_objects[i])
    }
    fn path(
        &mut self,
        path: &InventoryPath,
        executable: bool,
        root: bool,
        row: &CatalogRow,
        _tool: &NativeTool,
        image: &TargetImage,
    ) -> Result<(), ConfigurationError> {
        require(
            self.permitted(&path.inventory),
            "inventory path",
            "path belongs to the selected row's declared tool/data closure",
        )?;
        let index = self.catalog.object(&path.inventory).ok_or_else(|| {
            fail(
                ConfigurationErrorKind::Missing,
                "inventory path",
                "path inventory is missing",
            )
        })?;
        let files = match self.catalog.record.objects[index].kind {
            ObjectKind::NativeTool => {
                let ObjectRecord::NativeTool(t) =
                    self.object(&path.inventory, ObjectKind::NativeTool)?
                else {
                    unreachable!()
                };
                require(
                    t.target == row.target,
                    "inventory path",
                    "tool path uses the row target",
                )?;
                &t.files
            }
            ObjectKind::ToolData if !executable => {
                let data = self.data(&path.inventory, &row.target, None)?;
                if root && path.path.is_empty() {
                    require(
                        path.inventory == image.sysroot,
                        "SDKROOT",
                        "SDKROOT names the selected sysroot",
                    )?;
                    return Ok(());
                }
                return require(
                    namespace::input_file(data, &path.path),
                    "inventory path",
                    "path names an admitted canonical file or file alias",
                );
            }
            _ => {
                return Err(fail(
                    ConfigurationErrorKind::Shape,
                    "inventory path",
                    "executable paths use NativeTool and inputs use NativeTool or ToolData",
                ));
            }
        };
        require(
            files
                .binary_search_by(|f| f.path.cmp(&path.path))
                .ok()
                .is_some_and(|i| !executable || files[i].executable),
            "inventory path",
            "path names the admitted file with the required executable role",
        )
    }
    fn argument(
        &mut self,
        arg: &Argument,
        row: &CatalogRow,
        tool: &NativeTool,
        image: &TargetImage,
        previous: Option<&Argument>,
    ) -> Result<(), ConfigurationError> {
        match arg {
            Argument::Literal(text) => require(
                !text.contains('\0'),
                "argument",
                "argument text contains no NUL",
            ),
            Argument::Slot(_) => Ok(()),
            Argument::InventoryDirectory(directory) => {
                self.directory(directory, None, previous, row, image)
            }
            Argument::PrefixedDirectory { prefix, directory } => {
                self.directory(directory, Some(prefix), previous, row, image)
            }
            Argument::InventoryPath(path) => self.path(path, false, false, row, tool, image),
            Argument::PrefixedPath {
                prefix,
                inventory,
                path,
            } => {
                require(
                    !prefix.contains('\0') && !directories::directory_prefix(prefix),
                    "prefix",
                    "file argument prefixes contain no NUL or directory option",
                )?;
                // Borrow the owned fields without allocating another path record.
                require(
                    self.permitted(inventory),
                    "inventory path",
                    "joined path belongs to the row's declared closure",
                )?;
                let i = self.catalog.object(inventory).ok_or_else(|| {
                    fail(
                        ConfigurationErrorKind::Missing,
                        "inventory path",
                        "joined path inventory is missing",
                    )
                })?;
                self.visited[i] = true;
                let (target, files) = match &self.catalog.records[i] {
                    ObjectRecord::NativeTool(v) => (&v.target, &v.files),
                    ObjectRecord::ToolData(v) => {
                        return require(
                            v.target == row.target && namespace::input_file(v, path),
                            "inventory path",
                            "joined path names an admitted canonical file or file alias",
                        );
                    }
                    _ => {
                        return Err(fail(
                            ConfigurationErrorKind::Shape,
                            "inventory path",
                            "joined input path names tool or data inventory",
                        ));
                    }
                };
                require(
                    *target == row.target && files.binary_search_by(|f| f.path.cmp(path)).is_ok(),
                    "inventory path",
                    "joined path names an admitted target file",
                )
            }
        }
    }
    fn settings(
        &mut self,
        s: &ProfileSettings,
        row: &CatalogRow,
        tool: &NativeTool,
        image: &TargetImage,
        ledger: &mut Ledger,
    ) -> Result<(), ConfigurationError> {
        settings::configured(s, row, image)?;
        for invocation in [&s.compile, &s.link] {
            for (index, argument) in invocation.arguments.iter().enumerate() {
                self.argument(
                    argument,
                    row,
                    tool,
                    image,
                    index.checked_sub(1).map(|i| &invocation.arguments[i]),
                )?;
            }
        }
        for stage in &s.driver_commands {
            for command in &stage.commands {
                self.path(&command.executable, true, false, row, tool, image)?;
                for (index, argument) in command.arguments.iter().enumerate() {
                    if let Argument::Literal(text) = argument {
                        if matches!(
                            text.as_str(),
                            "-resource-dir"
                                | "-syslibroot"
                                | "-isysroot"
                                | "--sysroot"
                                | "-L"
                                | "-F"
                        ) {
                            require(
                                matches!(
                                    command.arguments.get(index + 1),
                                    Some(Argument::InventoryDirectory(_))
                                ),
                                "directory flag",
                                "directory flags require a typed inventory directory operand",
                            )?;
                        } else {
                            require(
                                !directories::directory_prefix(text),
                                "directory flag",
                                "joined directory flags use a typed prefixed directory",
                            )?;
                        }
                    }
                    self.argument(
                        argument,
                        row,
                        tool,
                        image,
                        index.checked_sub(1).map(|i| &command.arguments[i]),
                    )?;
                }
            }
        }
        self.search_authority(s, tool, ledger)?;
        settings::expanded(s, row, image)?;
        let keys: &[&str] = if row.target == "aarch64-apple-darwin" {
            &["HOME", "LANG", "LC_ALL", "PATH", "SDKROOT", "TMPDIR", "TZ"]
        } else {
            &["HOME", "LANG", "LC_ALL", "PATH", "TMPDIR", "TZ"]
        };
        require(
            s.environment.len() == keys.len()
                && s.environment.iter().zip(keys).all(|(v, k)| v.name == *k),
            "environment",
            "profile carries the exact cleared environment contract",
        )?;
        for entry in &s.environment {
            let accepted = match (&*entry.name, &entry.value) {
                ("HOME", EnvironmentValue::PrivateDirectory(PrivateDirectory::Home))
                | ("TMPDIR", EnvironmentValue::PrivateDirectory(PrivateDirectory::Temporary))
                | ("PATH", EnvironmentValue::PrivateDirectory(PrivateDirectory::Tools)) => true,
                ("LANG" | "LC_ALL", EnvironmentValue::Literal(v)) => v == "C",
                ("TZ", EnvironmentValue::Literal(v)) => v == "UTC",
                ("SDKROOT", EnvironmentValue::InventoryPath(v))
                    if v.path.is_empty() && v.inventory == image.sysroot =>
                {
                    self.path(v, false, true, row, tool, image)?;
                    true
                }
                _ => false,
            };
            require(
                accepted,
                "environment",
                "environment value agrees with the selected profile policy",
            )?;
        }
        Ok(())
    }
}
pub(super) fn check(
    catalog: &CheckedToolchainCatalog,
    ledger: &mut Ledger,
) -> Result<(), ConfigurationError> {
    semantic_links(catalog, ledger)?;
    let before = ledger.used();
    let mut visited = ledger.vector(catalog.records.len())?;
    visited.resize(catalog.records.len(), false);
    let mut row_objects = ledger.vector(catalog.records.len())?;
    row_objects.resize(catalog.records.len(), false);
    let mut closure = Closure {
        catalog,
        visited,
        row_objects,
    };
    for digest in [&catalog.record.compiler, &catalog.record.core_catalog] {
        closure.object(digest, ObjectKind::SemanticSources)?;
    }
    closure.object(&catalog.record.private_bridge, ObjectKind::PrivateBridge)?;
    closure.object(
        &catalog.record.expected_standard_bundle_digest,
        ObjectKind::StandardCatalog,
    )?;
    require(
        catalog
            .record
            .releases
            .iter()
            .all(|r| catalog.record.rows.iter().any(|row| row.target == r.target)),
        "releases",
        "each release association serves a catalog row",
    )?;
    for row in &catalog.record.rows {
        closure.row(row, ledger)?;
    }
    require(
        closure.visited.iter().all(|v| *v),
        "objects",
        "all indexed objects belong to the catalog's typed closure",
    )?;
    drop(closure);
    ledger.release(ledger.used() - before);
    Ok(())
}

fn semantic_links(
    catalog: &CheckedToolchainCatalog,
    ledger: &mut Ledger,
) -> Result<(), ConfigurationError> {
    use crate::package_identity::document::Document;
    let before = ledger.used();
    let bridge = catalog
        .object_bytes(&catalog.record.private_bridge)
        .ok_or_else(|| {
            fail(
                ConfigurationErrorKind::Missing,
                "private bridge",
                "the referenced bridge object is missing",
            )
        })?;
    let standard = catalog
        .object_bytes(&catalog.record.expected_standard_bundle_digest)
        .ok_or_else(|| {
            fail(
                ConfigurationErrorKind::Missing,
                "standard catalog",
                "the referenced Standard object is missing",
            )
        })?;
    let bridge = Document::parse_with_depth_limit(bridge, ledger, 64);
    let bridge = ledger.input(bridge, "private bridge")?;
    let standard = Document::parse_with_depth_limit(standard, ledger, 64);
    let standard = ledger.input(standard, "standard catalog")?;
    let bridge_root = bridge.root();
    let standard_root = standard.root();
    for (key, expected) in [
        ("bridge_digest", catalog.record.private_bridge.as_str()),
        ("language_profile", catalog.record.language_profile.as_str()),
        ("toolchain_version", catalog.record.release_version.as_str()),
    ] {
        let value = ledger.input(standard_root.field(key), "standard catalog")?;
        let text = ledger.text(value, "standard catalog")?;
        require(
            text == expected,
            "standard identity",
            "Standard catalog agrees with the selected bridge and language/release",
        )?;
        ledger.release(text.capacity());
    }
    let bridge_unicode = ledger.input(
        bridge_root.field("unicode_data_manifest_digest"),
        "private bridge",
    )?;
    let standard_unicode = ledger.input(
        standard_root.field("unicode_data_manifest_digest"),
        "standard catalog",
    )?;
    let bridge_unicode = ledger.input(bridge_unicode.ascii(), "Unicode identity")?;
    let standard_unicode = ledger.input(standard_unicode.ascii(), "Unicode identity")?;
    require(
        bridge_unicode == standard_unicode,
        "Unicode identity",
        "private bridge and Standard retain the same Unicode inputs",
    )?;
    drop((bridge, standard));
    ledger.release(ledger.used() - before);
    Ok(())
}
