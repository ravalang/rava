//! Immutable package inputs for isolated tools. Restoring a capture performs
//! bounded parsing and admission without reopening project or Standard files.
use super::*;
use serde::{Deserialize, Serialize};

mod resolved;
pub use resolved::{Capture2, CapturedSourceKind, RestoredCapture, RestoredSource};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub text: String,
    pub digest: String,
}
impl Source {
    fn capture(value: &SourceSnapshot) -> Self {
        Self {
            name: value.name().into(),
            text: value.text().into(),
            digest: hash(value.text().as_bytes()),
        }
    }
    fn restore(
        &self,
        store: &mut SourceStore,
        maximum: usize,
    ) -> Result<Arc<SourceSnapshot>, Diagnostic> {
        if self.text.len() > maximum
            || hash(self.text.as_bytes()) != self.digest
            || self.name.len() > 16_384
        {
            return Err(invalid(
                "The captured source identity or byte limit differs.",
            ));
        }
        store
            .add(
                self.name.clone(),
                self.text.as_bytes(),
                SourceLimit { max_bytes: maximum },
            )
            .map_err(|e| e.diagnostic(&self.name))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub domain: String,
    pub path: String,
    pub standard: bool,
    pub source: Source,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub version: u32,
    /// Lossless OS bytes on the qualified Unix targets.
    pub root: Vec<u8>,
    pub manifest: Source,
    pub standalone: Option<String>,
    pub modules: Vec<Module>,
    pub bundle_digest: String,
    pub compiler_digest: String,
}
fn invalid(message: &str) -> Diagnostic {
    let mut explanation = Explanation::new(Reason::MetadataStaleSource);
    explanation.fact(
        FactValue::Source {
            name: "captured compiler input".into(),
            byte_offset: None,
            byte_length: None,
        },
        None,
    );
    explanation.fact(
        FactValue::Requirement {
            rule: "R068".into(),
            detail: message.into(),
        },
        None,
    );
    Diagnostic::error("E_METADATA", message).explained(explanation)
}
impl Package {
    #[cfg(unix)]
    pub fn capture(&self) -> Capture {
        use std::os::unix::ffi::OsStrExt;
        let mut modules: Vec<_> = self
            .modules
            .values()
            .map(|m| Module {
                domain: m.domain.clone(),
                path: m.path.clone(),
                standard: matches!(m.origin(), ModuleOrigin::Standard { .. }),
                source: Source::capture(&m.source),
            })
            .collect();
        // Capture 1 preserves its historical domain order independently of the
        // compiler table's canonical-owner order.
        modules.sort_unstable_by(|a, b| a.domain.cmp(&b.domain));
        Capture {
            version: 1,
            root: self.root.as_os_str().as_bytes().into(),
            manifest: Source::capture(&self.manifest_source),
            standalone: self.standalone_root.clone(),
            modules,
            bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
            compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
        }
    }
    /// Add one public-consumer example to the retained dependency graph. The
    /// existing graph and manifest remain unchanged; no file is created.
    pub fn with_example(&self, source: Arc<SourceSnapshot>) -> Result<Self, Vec<Diagnostic>> {
        let project_count = if self.standalone_root.is_some() {
            1
        } else {
            self.project_modules().count().saturating_add(1)
        };
        let project_bytes = self
            .project_modules()
            .map(|m| m.source.text().len())
            .sum::<usize>();
        let total = project_bytes
            .saturating_add(source.text().len())
            .saturating_add(if self.standalone_root.is_some() {
                0
            } else {
                self.manifest_source.text().len()
            });
        if source.text().len() > 65_536 || project_count > MAX_MODULES || total > MAX_PACKAGE_BYTES
        {
            return Err(vec![invalid(
                "The example exceeds the captured project source limit.",
            )]);
        }
        let parsed = ast::parse_recovering(&source);
        if !parsed.diagnostics.is_empty() {
            return Err(parsed.diagnostics);
        }
        let domain = parsed.module.domain.clone().ok_or_else(|| {
            vec![invalid(
                "An executable documentation example needs an explicit domain.",
            )]
        })?;
        if self.modules.values().any(|unit| unit.domain == domain) {
            return Err(vec![invalid(
                "The example domain already belongs to a selected module.",
            )]);
        }
        if parsed
            .module
            .functions
            .iter()
            .filter(|f| f.name == "main")
            .count()
            != 1
        {
            return Err(vec![invalid(
                "An executable documentation example needs exactly one main function.",
            )]);
        }
        // Resolved examples use the checked graph extension supplied with the
        // version-2 capture path. Legacy reconstruction is domain keyed.
        if self.resolved_sources.is_some() {
            return Err(vec![invalid(
                "A resolved package example needs the checked graph extension.",
            )]);
        }
        let mut package = self.clone();
        // A standalone example retains Standard-only import admission.
        if self.standalone_root.is_some()
            && parsed
                .module
                .imports
                .iter()
                .any(|i| !crate::standard::is_catalog_domain(&i.domain))
        {
            return Err(vec![invalid(
                "A standalone example can import admitted Standard modules; project imports need a manifest.",
            )]);
        }
        let mut modules: BTreeMap<_, _> = package
            .modules
            .into_units()
            .into_iter()
            .map(|unit| (unit.domain.clone(), unit))
            .collect();
        if self.standalone_root.is_some() {
            modules.retain(|_, module| !module.is_project());
            package.standalone_root = Some(domain.clone());
            package.manifest_source = source.clone();
        }
        let path = format!("<example:{domain}>");
        modules.insert(
            domain.clone(),
            ModuleUnit {
                domain: domain.clone(),
                path,
                source,
                complete: parsed.complete().cloned(),
                ast: parsed.module,
                owner: if self.standalone_root.is_some() {
                    ModuleIdentity::Standalone {
                        domain: Some(domain.clone()),
                    }
                } else {
                    ModuleIdentity::Project {
                        domain: domain.clone(),
                    }
                },
                role: SourceRole::Application,
                origin: ModuleOrigin::Project {
                    domain,
                    project_root: self.root.clone(),
                },
            },
        );
        let order = Self::module_order(&modules).map_err(|e| vec![e])?;
        (package.modules, package.order) =
            ModuleTable::from_legacy(modules, order).map_err(|e| vec![e])?;
        Ok(package)
    }
}
impl Capture {
    #[cfg(unix)]
    pub fn restore(&self) -> Result<Package, Vec<Diagnostic>> {
        use std::os::unix::ffi::OsStringExt;
        let build = || -> Result<Package, Diagnostic> {
            if self.version != 1
                || self.bundle_digest != rava_stdlib::BUNDLE_DIGEST
                || self.compiler_digest != rava_stdlib::COMPILER_DIGEST
                || self.root.len() > 16_384
                || self.root.contains(&0)
                || self.modules.len() > MAX_MODULES + crate::standard::MAX_MODULES
            {
                return Err(invalid(
                    "The captured compiler input does not match this toolchain.",
                ));
            }
            let root = PathBuf::from(std::ffi::OsString::from_vec(self.root.clone()));
            let mut store = SourceStore::default();
            let manifest_source = self.manifest.restore(&mut store, MAX_PACKAGE_BYTES)?;
            let mut manifest = if self.standalone.is_some() {
                manifest::Manifest::standalone()
            } else {
                manifest::Manifest::parse(&manifest_source)?
            };
            manifest.require_project_graph(&manifest_source)?;
            let mut modules = BTreeMap::new();
            let mut names = BTreeSet::new();
            let mut paths = BTreeSet::new();
            let mut project_bytes = if self.standalone.is_some() {
                0
            } else {
                manifest_source.text().len()
            };
            let mut standard_bytes = 0usize;
            let mut syntax_diagnostics = Vec::new();
            let mut project_count = 0usize;
            for module in &self.modules {
                if module.domain.len() > 16_384
                    || module.path.len() > 16_384
                    || !names.insert(module.domain.to_lowercase())
                {
                    return Err(invalid("Captured module names must be bounded and unique."));
                }
                let allowance = if module.standard {
                    crate::standard::MAX_SOURCE_BYTES
                } else {
                    MAX_PACKAGE_BYTES
                };
                let total = if module.standard {
                    &mut standard_bytes
                } else {
                    &mut project_bytes
                };
                *total = total
                    .checked_add(module.source.text.len())
                    .filter(|n| *n <= allowance)
                    .ok_or_else(|| {
                        invalid("The captured source graph exceeds its aggregate byte limit.")
                    })?;
                let source = if self.standalone.as_deref() == Some(&module.domain) {
                    if self.manifest.digest != module.source.digest
                        || self.manifest.text != module.source.text
                    {
                        return Err(invalid(
                            "The standalone root differs from its captured source.",
                        ));
                    }
                    manifest_source.clone()
                } else {
                    module.source.restore(&mut store, allowance)?
                };
                let parsed = ast::parse_recovering(&source);
                if parsed.module.domain.as_deref().unwrap_or("$standalone") != module.domain {
                    return Err(invalid(
                        "A captured module domain differs from its source declaration.",
                    ));
                }
                if module.standard {
                    if !crate::standard::admits_captured(
                        &module.domain,
                        &module.path,
                        source.text().as_bytes(),
                    ) {
                        return Err(invalid(
                            "The captured Standard source differs from the compiled catalog.",
                        ));
                    }
                } else {
                    project_count += 1;
                    if project_count > MAX_MODULES
                        || crate::standard::is_catalog_domain(&module.domain)
                    {
                        return Err(invalid("The captured project module admission is invalid."));
                    }
                    if self.standalone.as_deref() != Some(&module.domain)
                        && (!paths.insert(module.path.to_lowercase())
                            || manifest.modules.get(&module.domain) != Some(&module.path))
                    {
                        return Err(invalid(
                            "A captured project source differs from its manifest mapping.",
                        ));
                    }
                }
                if self.standalone.as_deref() == Some(&module.domain) {
                    for import in &parsed.module.imports {
                        if !crate::standard::is_catalog_domain(&import.domain) {
                            return Err(invalid(
                                "A standalone capture imports an unmapped project module.",
                            ));
                        }
                        manifest.standard.push(import.domain.clone());
                    }
                    manifest.standard.sort();
                    manifest.standard.dedup();
                }
                let origin = if module.standard {
                    ModuleOrigin::Standard {
                        domain: module.domain.clone(),
                        bundle_digest: self.bundle_digest.clone(),
                        source_digest: module.source.digest.clone(),
                    }
                } else {
                    ModuleOrigin::Project {
                        domain: module.domain.clone(),
                        project_root: root.clone(),
                    }
                };
                let complete = parsed.complete().cloned();
                syntax_diagnostics.extend(parsed.diagnostics);
                modules.insert(
                    module.domain.clone(),
                    ModuleUnit {
                        domain: module.domain.clone(),
                        path: module.path.clone(),
                        source,
                        complete,
                        origin,
                        owner: if module.standard {
                            ModuleIdentity::Standard {
                                bundle_digest: self.bundle_digest.clone(),
                                domain: module.domain.clone(),
                            }
                        } else if self.standalone.as_deref() == Some(&module.domain) {
                            ModuleIdentity::Standalone {
                                domain: parsed.module.domain.clone(),
                            }
                        } else {
                            ModuleIdentity::Project {
                                domain: module.domain.clone(),
                            }
                        },
                        role: if module.standard {
                            SourceRole::Standard
                        } else {
                            SourceRole::Application
                        },
                        ast: parsed.module,
                    },
                );
            }
            if self
                .standalone
                .as_ref()
                .is_some_and(|d| !modules.contains_key(d))
                || (self.standalone.is_none()
                    && manifest.modules.keys().any(|d| !modules.contains_key(d)))
            {
                return Err(invalid("The capture is missing a selected project source."));
            }
            // Closure membership is checked from the existing admitted catalog.
            let allowed = crate::standard::captured_closure(&manifest.standard)?;
            if modules
                .values()
                .filter(|m| !m.is_project())
                .map(|m| m.domain.clone())
                .collect::<BTreeSet<_>>()
                != allowed
            {
                return Err(invalid(
                    "The captured Standard closure differs from manifest admission.",
                ));
            }
            let order = Package::module_order(&modules)?;
            let (modules, order) = ModuleTable::from_legacy(modules, order)?;
            Ok(Package {
                root,
                manifest_source,
                manifest,
                modules,
                order,
                syntax_diagnostics,
                standard_context: StandardContext::from_root(PathBuf::from("<captured Standard>")),
                standalone_root: self.standalone.clone(),
                resolved_sources: None,
                configuration: None,
                immutable_metadata_bytes: 0,
                bridges: Default::default(),
                locked_native: None,
            })
        };
        build().map_err(|e| vec![e])
    }
}
