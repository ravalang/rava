//! Checked external-package tables and their original manifest locations.
use super::{Invalid, Manifest, Section, child, kind};
use crate::package::external::{
    Alias, PackageId, PackageKey, PackageName, Requirement, SourceId, Version,
};
use rava_source::{Diagnostic, SourceSnapshot, Span};
use std::{collections::BTreeMap, path::Path};
use toml::Value;

#[derive(Clone, Debug)]
pub struct PackageMetadata {
    pub name: PackageName,
    pub version: Version,
    pub exports: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Dependency {
    Local {
        path: String,
    },
    Published {
        source_alias: String,
        package: PackageId,
        name: PackageName,
        version: Requirement,
    },
}

type Tables = (
    Option<PackageMetadata>,
    BTreeMap<String, SourceId>,
    BTreeMap<String, Dependency>,
);

pub(super) fn parse(
    data: &Value,
    modules: &BTreeMap<String, String>,
) -> Result<Tables, Box<Invalid>> {
    let package = data
        .get("package")
        .map(|value| {
            let section = Section::new(value, vec!["package".into()])?;
            section.fields(&["name", "version", "exports"], &[])?;
            let name = PackageName::parse(section.string("name")?).map_err(|_| {
                section.invalid(
                    "name",
                    "a lowercase package name such as prices or exchange-rates (1–64 bytes)",
                    "an invalid package name",
                )
            })?;
            let version = Version::parse(section.string("version")?).map_err(|_| {
                section.invalid(
                    "version",
                    "a complete version such as 1.4.0 or 1.4.0-preview.1",
                    "an invalid version",
                )
            })?;
            let exports_value = &section.table["exports"];
            let exports = exports_value.as_array().ok_or_else(|| {
                section.invalid(
                    "exports",
                    "an array of mapped module domains",
                    kind(Some(exports_value)),
                )
            })?;
            if exports.len() > crate::package::MAX_MODULES {
                return Err(section.invalid(
                    "exports",
                    "at most 256 exported domains",
                    "too many exported domains",
                ));
            }
            let mut selected = BTreeMap::new();
            for (index, value) in exports.iter().enumerate() {
                let path = vec!["package".into(), "exports".into(), index.to_string()];
                let domain = value.as_str().ok_or_else(|| {
                    Invalid::value(&path, "a mapped module domain String", kind(Some(value)))
                })?;
                if !modules.contains_key(domain) {
                    return Err(Invalid::value(
                        &path,
                        "a domain declared in this manifest's modules table",
                        domain,
                    ));
                }
                if let Some(previous) = selected.insert(domain.to_string(), index) {
                    let mut error =
                        Invalid::value(&path, "a unique exported module domain", domain);
                    error.previous = Some(vec![
                        "package".into(),
                        "exports".into(),
                        previous.to_string(),
                    ]);
                    return Err(error);
                }
            }
            Ok(PackageMetadata {
                name,
                version,
                exports: selected.into_keys().collect(),
            })
        })
        .transpose()?;

    let mut sources = BTreeMap::new();
    if let Some(value) = data.get("sources") {
        let section = Section::new(value, vec!["sources".into()])?;
        for (alias, value) in section.table {
            if !source_alias(alias) {
                let mut error =
                    section.invalid(alias, "a lowercase ASCII source alias of 1–64 bytes", alias);
                error.key = true;
                return Err(error);
            }
            let source = Section::new(value, child(&section.path, alias))?;
            source.fields(&["id"], &[])?;
            let id = SourceId::parse(source.string("id")?).map_err(|_| {
                source.invalid(
                    "id",
                    "source: followed by 32 lowercase hexadecimal characters",
                    "an invalid source ID",
                )
            })?;
            sources.insert(alias.clone(), id);
        }
    }

    let mut dependencies = BTreeMap::new();
    if let Some(value) = data.get("dependencies") {
        let section = Section::new(value, vec!["dependencies".into()])?;
        if section.table.len() > 64 {
            return Err(Invalid::value(
                &section.path,
                "at most 64 direct dependencies",
                "too many dependencies",
            ));
        }
        let mut aliases = BTreeMap::new();
        for (alias, value) in section.table {
            Alias::parse(alias).map_err(|_| {
                let mut error = section.invalid(
                    alias,
                    "one capitalized ASCII domain segment of 1–64 bytes, excluding Core",
                    alias,
                );
                error.key = true;
                error
            })?;
            if let Some(previous) = aliases.insert(alias.to_ascii_lowercase(), alias) {
                let mut error = section.invalid(
                    alias,
                    "a dependency alias distinct under case comparison",
                    alias,
                );
                error.previous = Some(child(&section.path, previous));
                error.key = true;
                return Err(error);
            }
            let dependency = Section::new(value, child(&section.path, alias))?;
            let entry = if dependency.table.contains_key("path") {
                dependency.fields(&["path"], &[])?;
                let path = dependency.string("path")?;
                if !local_path(path) {
                    return Err(dependency.invalid(
                        "path",
                        "a relative path to a manifest, such as ../rules/rava.toml",
                        "an absolute path or network locator",
                    ));
                }
                Dependency::Local { path: path.into() }
            } else {
                dependency.fields(&["source", "package", "name", "version"], &[])?;
                let source_alias = dependency.string("source")?;
                let source_id = sources.get(source_alias).cloned().ok_or_else(|| {
                    dependency.invalid(
                        "source",
                        "an alias declared in this manifest's sources table",
                        source_alias,
                    )
                })?;
                let package_key =
                    PackageKey::parse(dependency.string("package")?).map_err(|_| {
                        dependency.invalid(
                            "package",
                            "package: followed by 32 lowercase hexadecimal characters",
                            "an invalid package key",
                        )
                    })?;
                let name = PackageName::parse(dependency.string("name")?).map_err(|_| {
                    dependency.invalid(
                        "name",
                        "a lowercase package name of 1–64 bytes",
                        "an invalid package name",
                    )
                })?;
                let version = Requirement::parse(dependency.string("version")?).map_err(|_| {
                    dependency.invalid(
                        "version",
                        "an exact version or a stable half-open range such as >=1.4.0 <2.0.0",
                        "an invalid version requirement",
                    )
                })?;
                Dependency::Published {
                    source_alias: source_alias.into(),
                    package: PackageId {
                        source_id,
                        package_key,
                    },
                    name,
                    version,
                }
            };
            dependencies.insert(alias.clone(), entry);
        }
    }
    Ok((package, sources, dependencies))
}

fn source_alias(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn local_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    let windows_absolute = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    !(Path::new(value).is_absolute()
        || value.starts_with('\\')
        || windows_absolute
        || value.contains("://")
        || value.contains('\0'))
}

pub(super) fn locations(data: &Value, paths: &mut Vec<Vec<String>>) {
    for key in ["package", "sources", "dependencies", "grants", "adapters"] {
        paths.push(vec![key.into()]);
    }
    for key in ["name", "version", "exports"] {
        paths.push(vec!["package".into(), key.into()]);
    }
    if let Some(exports) = data
        .get("package")
        .and_then(|v| v.get("exports"))
        .and_then(Value::as_array)
    {
        paths.extend(
            (0..exports.len()).map(|i| vec!["package".into(), "exports".into(), i.to_string()]),
        );
    }
    for section in ["sources", "dependencies"] {
        if let Some(table) = data.get(section).and_then(Value::as_table) {
            for (alias, value) in table {
                paths.push(vec![section.into(), alias.clone()]);
                if let Some(fields) = value.as_table() {
                    paths.extend(
                        fields
                            .keys()
                            .map(|field| vec![section.into(), alias.clone(), field.clone()]),
                    );
                }
            }
        }
    }
}

impl Manifest {
    fn check_snapshot(&self, source: &SourceSnapshot) -> Result<(), Diagnostic> {
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.file() == source.file() && s.revision() == source.revision())
        {
            Ok(())
        } else {
            Err((*Invalid::value(
                &[],
                "the original manifest source snapshot",
                "a different source snapshot",
            ))
            .diagnostic(source))
        }
    }

    /// Project checked declarations after the loader assigns local discovery nodes.
    pub fn resolution_projection(
        &self,
        source: &SourceSnapshot,
        local_nodes: &BTreeMap<String, u32>,
    ) -> Result<crate::package::external::ManifestProjection, Diagnostic> {
        use crate::package::external::{
            Dependency as Edge, DependencyTarget, ManifestProjection, SourceOrigin,
        };
        self.check_snapshot(source)?;
        let mut dependencies = Vec::with_capacity(self.dependencies.len());
        for (alias, declaration) in &self.dependencies {
            let (target, field) = match declaration {
                Dependency::Local { .. } => {
                    let node = local_nodes.get(alias).ok_or_else(|| {
                        (*Invalid::value(
                            &["dependencies".into(), alias.clone(), "path".into()],
                            "a captured local dependency snapshot",
                            "a locator whose package has not been opened",
                        ))
                        .diagnostic(source)
                    })?;
                    (DependencyTarget::Local { node: *node }, "path")
                }
                Dependency::Published {
                    package,
                    name,
                    version,
                    ..
                } => (
                    DependencyTarget::Published {
                        package: package.clone(),
                        name: name.clone(),
                        requirement: version.clone(),
                    },
                    "version",
                ),
            };
            let origin = self
                .span(source, &["dependencies", alias, field], false)
                .and_then(|span| SourceOrigin::new(source.clone(), span).ok());
            dependencies.push(Edge {
                alias: Alias::parse(alias).map_err(|_| {
                    (*Invalid::value(
                        &["dependencies".into(), alias.clone()],
                        "a checked capitalized dependency alias",
                        "an invalid dependency alias",
                    ))
                    .diagnostic(source)
                })?,
                target,
                origin,
            });
        }
        for alias in local_nodes.keys() {
            if !matches!(self.dependencies.get(alias), Some(Dependency::Local { .. })) {
                return Err((*Invalid::value(
                    &["dependencies".into()],
                    "local discovery nodes for declared local dependencies only",
                    "an unrelated local discovery binding",
                ))
                .diagnostic(source));
            }
        }
        Ok(ManifestProjection {
            name: self.package.as_ref().map(|p| p.name.clone()),
            version: self.package.as_ref().map(|p| p.version.clone()),
            dependencies,
            modules: self.modules.keys().cloned().collect(),
            exports: self
                .package
                .as_ref()
                .map_or_else(Vec::new, |p| p.exports.clone()),
            standard: self.standard.clone(),
            admitted_bytes: source.text().len(),
        })
    }

    /// The project loader needs a materialized graph before opening dependencies.
    pub(in crate::package) fn require_project_graph(
        &self,
        source: &SourceSnapshot,
    ) -> Result<(), Diagnostic> {
        if let Some((alias, _)) = self.dependencies.first_key_value() {
            return Err((*Invalid::value(
                &["dependencies".into(), alias.clone()],
                "a resolved and materialized package graph before compilation",
                "a dependency requirement without its selected graph",
            ))
            .diagnostic(source));
        }
        Ok(())
    }

    /// Check authority and publication rules at the dependency admission boundary.
    pub fn validate_dependency(
        &self,
        source: &SourceSnapshot,
        published: bool,
    ) -> Result<(), Diagnostic> {
        self.check_snapshot(source)?;
        let reject = |path: &[&str], expected: &str| {
            (*Invalid::value(
                &path.iter().map(|v| (*v).into()).collect::<Vec<_>>(),
                expected,
                "a dependency manifest that does not satisfy this requirement",
            ))
            .diagnostic(source)
        };
        if self.package.is_none() {
            return Err(reject(
                &["package"],
                "a package table declaring name, version and exports",
            ));
        }
        if self
            .data
            .get("grants")
            .and_then(Value::as_table)
            .is_some_and(|grants| !grants.is_empty())
        {
            return Err(reject(
                &["grants"],
                "an empty grants table; the root application supplies authority",
            ));
        }
        if self.data.get("adapters").is_some() {
            return Err(reject(
                &["adapters"],
                "adapter configuration in the root application manifest",
            ));
        }
        if published {
            for (alias, dependency) in &self.dependencies {
                if matches!(dependency, Dependency::Local { .. }) {
                    return Err(reject(
                        &["dependencies", alias, "path"],
                        "an immutable published dependency requirement",
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn dependency_span(&self, source: &SourceSnapshot, alias: &str) -> Option<Span> {
        self.check_snapshot(source).ok()?;
        self.span(source, &["dependencies", alias], false)
    }
}
