//! Explicit packages retain a separate immutable source snapshot for every module.
use crate::standard::StandardContext;
use diagnostics as d;
use local::{CheckedSourceGraph, SourceRole};
use rava_source::identity::ModuleIdentity;
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore};
use rava_source::{
    Span,
    diagnostic::{Explanation, FactValue, Proposal, ProposalKind, Reason},
};
use rava_syntax as ast;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
pub mod adapters;
pub(crate) mod bridges;
pub mod captured;
mod configured_program;
mod preview;
pub use configured_program::ConfiguredProgram;
mod host_session;
pub use host_session::HostSession;
mod example;
pub use example::{
    CheckedAnalysisBinding, CheckedExample, CheckedExampleEvidenceContext, PreparedExample,
};
pub(crate) mod diagnostics;
pub mod external;
pub(crate) mod interface;
pub mod local;
mod lock;
pub mod manifest;
mod modules;
pub mod native;
pub use modules::ModuleTable;
pub(crate) mod resolve;
pub const MAX_MODULES: usize = 256;
pub const MAX_PACKAGE_BYTES: usize = 16 * 1024 * 1024;
pub fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(64);
    write!(&mut output, "{:x}", Sha256::digest(bytes)).expect("writing into admitted digest");
    output
}
// Safe std::fs wrapper around Unix open flags. Nonblocking mode prevents a
// regular-file-to-FIFO race from blocking before handle metadata can be checked.
#[derive(Debug)]
enum InputFailure {
    NotRegular,
    Changed,
    Io(std::io::Error),
}
impl From<std::io::Error> for InputFailure {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}
fn open_regular(path: &Path, expected: &fs::Metadata) -> Result<fs::File, InputFailure> {
    if !expected.is_file() || expected.file_type().is_symlink() {
        return Err(InputFailure::NotRegular);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Err(InputFailure::NotRegular);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (opened.dev(), opened.ino()) != (expected.dev(), expected.ino()) {
            return Err(InputFailure::Changed);
        }
    }
    Ok(file)
}
/// Read one bounded source using the same regular-file checks as package loading.
pub fn read_source(path: &Path) -> Result<Arc<SourceSnapshot>, Diagnostic> {
    let resolved =
        fs::canonicalize(path).map_err(|e| d::io("E_IO", "resolve source path", path, e, None))?;
    let metadata =
        fs::metadata(&resolved).map_err(|e| d::io("E_IO", "inspect source", &resolved, e, None))?;
    let file = open_regular(&resolved, &metadata)
        .map_err(|e| d::input("E_IO", "open source", &resolved, e, None))?;
    SourceStore::default()
        .add_reader(path.to_string_lossy(), file, SourceLimit::default())
        .map_err(|e| {
            let mut d = e.diagnostic(&path.to_string_lossy());
            d.code = "E_IO";
            d
        })
}

pub fn editor_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent)
            .map(|p| p.join(name))
            .unwrap_or_else(|_| path.to_path_buf()),
        _ => path.to_path_buf(),
    })
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleOrigin {
    Resolved,
    Project {
        domain: String,
        project_root: PathBuf,
    },
    Standard {
        bundle_digest: String,
        domain: String,
        source_digest: String,
    },
}
#[derive(Clone, Debug)]
pub struct ModuleUnit {
    pub domain: String,
    pub path: String,
    pub source: Arc<SourceSnapshot>,
    pub ast: ast::Module,
    complete: Option<ast::CompleteModule>,
    origin: ModuleOrigin,
    owner: ModuleIdentity,
    role: SourceRole,
}
impl ModuleUnit {
    pub fn owner(&self) -> &ModuleIdentity {
        &self.owner
    }
    pub fn role(&self) -> SourceRole {
        self.role
    }
    pub fn origin(&self) -> &ModuleOrigin {
        &self.origin
    }
    pub fn is_project(&self) -> bool {
        self.role == SourceRole::Application
    }
    fn syntax(&self, complete: bool) -> Result<&ast::Module, Diagnostic> {
        if !complete {
            return Ok(&self.ast);
        }
        self.complete
            .as_ref()
            .filter(|c| c.belongs_to(&self.source))
            .map(ast::CompleteModule::module)
            .ok_or_else(|| {
                let mut e = Explanation::new(Reason::ExpectedSyntax);
                e.fact(
                    FactValue::Syntax {
                        expected: vec!["complete module syntax".into()],
                        found: "unfinished or invalid syntax".into(),
                    },
                    Some(self.source.span(0..0).unwrap()),
                );
                d::finish(
                    "E_PARSE",
                    "R007",
                    "This module has unfinished or invalid syntax.",
                    Some(self.source.span(0..0).unwrap()),
                    e,
                    "Resolve the syntax errors in this module before building the package.",
                )
            })
    }
}
#[derive(Clone, Debug)]
pub struct Package {
    pub root: PathBuf,
    pub manifest_source: Arc<SourceSnapshot>,
    pub manifest: manifest::Manifest,
    pub modules: ModuleTable,
    pub order: Vec<ModuleIdentity>,
    resolved_sources: Option<Arc<CheckedSourceGraph>>,
    configuration: Option<Arc<rava_source::configuration::CheckedConfiguration>>,
    immutable_metadata_bytes: usize,
    syntax_diagnostics: Vec<Diagnostic>,
    standard_context: StandardContext,
    standalone_root: Option<String>,
    /// The bridge bindings of a native configuration, read once so their
    /// declaration snapshots keep one identity for diagnostics.
    bridges: std::sync::OnceLock<Result<Option<Arc<bridges::BridgeTable>>, Diagnostic>>,
    /// The validated lock's digest and its native selections and
    /// observations (Design 111).
    locked_native: Option<(
        rava_source::package_identity::Digest,
        rava_source::native::LockedNative,
    )>,
}
#[derive(Debug)]
pub struct PackageError {
    pub diagnostics: Vec<Diagnostic>,
    pub sources: Vec<Arc<SourceSnapshot>>,
}
impl Package {
    #[cfg(test)]
    pub(crate) fn from_local_capture(
        discovery: Arc<local::LocalDiscovery>,
        identities: local::LocalIdentityGraph,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        let graph = local::materialize_local(discovery.clone(), identities, context)?;
        graph
            .into_package(context)
            .map_err(|diagnostic| PackageError {
                diagnostics: vec![diagnostic],
                sources: discovery
                    .nodes()
                    .iter()
                    .map(|n| Arc::new(n.manifest_source().clone()))
                    .collect(),
            })
    }
    /// The adapter bridge table of a native configuration (Design 111).
    pub(crate) fn bridge_table(&self) -> Result<Option<Arc<bridges::BridgeTable>>, Diagnostic> {
        self.bridges
            .get_or_init(|| bridges::table(self).map(|table| table.map(Arc::new)))
            .clone()
    }
    pub(crate) fn resolved_sources_arc(&self) -> Option<Arc<CheckedSourceGraph>> {
        self.resolved_sources.clone()
    }
    /// Retained package identity metadata; shared source bodies use their source arenas.
    pub fn metadata_bytes(&self) -> usize {
        self.resolved_sources
            .as_ref()
            .map_or(self.immutable_metadata_bytes, |graph| {
                graph.metadata_bytes()
            })
    }
    /// The digest and native selections of the lock this package was
    /// validated against or published.
    pub fn locked_native(
        &self,
    ) -> Option<(
        &rava_source::package_identity::Digest,
        &rava_source::native::LockedNative,
    )> {
        self.locked_native
            .as_ref()
            .map(|(digest, native)| (digest, native))
    }
    pub fn configuration(&self) -> Option<&Arc<rava_source::configuration::CheckedConfiguration>> {
        self.configuration.as_ref()
    }
    pub fn resolved_sources(&self) -> Option<&CheckedSourceGraph> {
        self.resolved_sources.as_deref()
    }
    pub(crate) fn metadata_standalone(&self) -> Option<&str> {
        self.standalone_root.as_deref()
    }
    pub fn load(path: &Path) -> Result<Self, PackageError> {
        Self::load_with_context(path, &StandardContext::capture())
    }
    pub fn load_with_context(path: &Path, context: &StandardContext) -> Result<Self, PackageError> {
        Self::load_with_overlays_and_context(path, &BTreeMap::new(), context)
    }
    pub fn standard_context(&self) -> &StandardContext {
        &self.standard_context
    }
    pub fn standard_identity(&self) -> Option<serde_json::Value> {
        (!self.manifest.standard.is_empty()).then(|| self.standard_context.identity())
    }
    pub fn project_modules(&self) -> impl Iterator<Item = &ModuleUnit> {
        self.modules.values().filter(|unit| unit.is_project())
    }
    /// Load the ordinary package graph with editor snapshots replacing disk text.
    /// This path never checks or writes a lock: unsaved text is analysis input.
    pub fn load_with_overlays(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
    ) -> Result<Self, PackageError> {
        Self::load_with_overlays_and_context(path, overlays, &StandardContext::capture())
    }
    pub fn load_with_overlays_and_context(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        Self::load_mode(path, overlays, false, context)
    }
    /// Keep current declarations from incomplete modules for editor suggestions.
    /// `compile` still returns the strict parser diagnostics for these revisions.
    pub fn load_for_editor(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
    ) -> Result<Self, PackageError> {
        Self::load_for_editor_with_context(path, overlays, &StandardContext::capture())
    }
    pub fn load_for_editor_with_context(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        Self::load_mode(path, overlays, true, context)
    }
    fn load_mode(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        editor: bool,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        Self::load_with_parser(path, overlays, editor, context, &mut |source| {
            let mut parsed = ast::parse_recovering(&source);
            if !parsed.diagnostics.is_empty() {
                parsed.module = ast::parse_for_editor(&source).module;
            }
            (source, parsed)
        })
    }
    /// Reuse editor parser results together with their original source snapshot.
    pub fn load_for_editor_with(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<Self, PackageError> {
        Self::load_for_editor_with_parser_and_context(
            path,
            overlays,
            &StandardContext::capture(),
            parse,
        )
    }
    pub fn load_for_editor_with_parser_and_context(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        context: &StandardContext,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<Self, PackageError> {
        Self::load_with_parser(path, overlays, true, context, parse)
    }
    fn load_with_parser(
        path: &Path,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        editor: bool,
        context: &StandardContext,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<Self, PackageError> {
        let mut sources = Vec::new();
        Self::load_inner(path, &mut sources, overlays, editor, context, parse).map_err(
            |diagnostic| PackageError {
                diagnostics: vec![diagnostic],
                sources,
            },
        )
    }
    fn load_inner(
        path: &Path,
        sources: &mut Vec<Arc<SourceSnapshot>>,
        overlays: &BTreeMap<PathBuf, Arc<SourceSnapshot>>,
        _editor: bool,
        context: &StandardContext,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<Self, Diagnostic> {
        let path = fs::canonicalize(path)
            .map_err(|e| d::io("E_IO", "resolve manifest path", path, e, None))?;
        let root = path
            .parent()
            .ok_or_else(|| {
                d::path(
                    "E_MANIFEST",
                    "manifest",
                    &path,
                    "The manifest needs a parent directory to serve as its package root.",
                    None,
                    None,
                )
            })?
            .to_path_buf();
        let manifest_metadata =
            fs::metadata(&path).map_err(|e| d::io("E_IO", "inspect manifest", &path, e, None))?;
        if !manifest_metadata.is_file() {
            return Err(d::path(
                "E_MANIFEST",
                "manifest",
                &path,
                "The manifest must be a regular file.",
                None,
                None,
            ));
        }
        let mut store = SourceStore::default();
        let mut read = |path: &Path,
                        expected: Option<&fs::Metadata>|
         -> Result<Arc<SourceSnapshot>, Diagnostic> {
            if let Some(source) = overlays.get(path) {
                return Ok(source.clone());
            }
            let expected = expected.ok_or_else(|| {
                d::path(
                    "E_MODULE_PATH",
                    "source",
                    path,
                    "The mapped module file is absent.",
                    None,
                    None,
                )
            })?;
            let file = open_regular(path, expected)
                .map_err(|e| d::input("E_MODULE_PATH", "open package source", path, e, None))?;

            let source = store
                .add_reader(
                    path.to_string_lossy(),
                    file,
                    SourceLimit {
                        max_bytes: MAX_PACKAGE_BYTES,
                    },
                )
                .map_err(|e| e.diagnostic(&path.to_string_lossy()))?;
            Ok(source)
        };
        let manifest_source = read(&path, Some(&manifest_metadata))?;
        sources.push(manifest_source.clone());
        let manifest = manifest::Manifest::parse(&manifest_source)?;
        manifest.require_project_graph(&manifest_source)?;
        // A package is checked under the language its manifest selects.
        let profiled = context.clone().with_profile(manifest.language());
        let context = &profiled;
        if manifest.modules.len() > MAX_MODULES {
            return Err(d::limit(
                "modules",
                MAX_MODULES as u64,
                manifest.modules.len() as u64,
                manifest.span(&manifest_source, &["modules"], false),
            ));
        }
        let mut modules = BTreeMap::new();
        let mut names = BTreeMap::new();
        let mut paths = BTreeMap::new();
        let mut identities = BTreeMap::<(u64, u64), Option<Span>>::new();
        let mut bytes = manifest_source.text().len();
        let mut syntax_diagnostics = Vec::new();
        for (domain, relative) in &manifest.modules {
            let mapping = manifest.span(&manifest_source, &["modules", domain], false);
            let relative_path = Path::new(relative);
            if relative.contains('\\')
                || relative_path.is_absolute()
                || relative_path.components().any(|c| {
                    !matches!(
                        c,
                        Component::Normal(_) | Component::CurDir | Component::ParentDir
                    )
                })
                || relative_path.extension().is_none_or(|e| e != "rava")
            {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    relative_path,
                    "A module path must be a package-relative .rava file path.",
                    mapping,
                    None,
                ));
            }
            let candidate = editor_path(&root.join(relative));
            let resolved = if overlays.contains_key(&candidate) {
                candidate
            } else {
                fs::canonicalize(root.join(relative)).map_err(|e| {
                    d::io(
                        "E_MODULE_PATH",
                        "resolve mapped module",
                        relative_path,
                        e,
                        mapping,
                    )
                })?
            };
            if !resolved.starts_with(&root) {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    relative_path,
                    "The resolved module path escapes the package root.",
                    mapping,
                    None,
                ));
            }
            if context.source_for_path(&resolved)?.is_some() {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    &resolved,
                    "Installed standard-library sources cannot be mapped or overlaid as project modules. Admit their catalog domains in [standard].",
                    mapping,
                    None,
                ));
            }
            let metadata = match fs::metadata(&resolved) {
                Ok(m) => Some(m),
                Err(e)
                    if e.kind() == std::io::ErrorKind::NotFound
                        && overlays.contains_key(&resolved) =>
                {
                    None
                }
                Err(e) => {
                    return Err(d::io(
                        "E_IO",
                        "inspect mapped module",
                        &resolved,
                        e,
                        mapping,
                    ));
                }
            };
            if metadata.as_ref().is_some_and(|m| !m.is_file()) {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    relative_path,
                    "A mapped module must be a regular file.",
                    mapping,
                    None,
                ));
            }
            if let Some(previous) = names.insert(domain.to_lowercase(), mapping) {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    relative_path,
                    "Module names must remain distinct when case is ignored.",
                    mapping,
                    previous,
                ));
            }
            if let Some(previous) = paths.insert(resolved.to_string_lossy().to_lowercase(), mapping)
            {
                return Err(d::path(
                    "E_MODULE_PATH",
                    domain,
                    relative_path,
                    "Each mapped module must have its own path, including when case is ignored.",
                    mapping,
                    previous,
                ));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if let Some(metadata) = &metadata
                    && let Some(previous) =
                        identities.insert((metadata.dev(), metadata.ino()), mapping)
                {
                    return Err(d::path(
                        "E_MODULE_PATH",
                        domain,
                        relative_path,
                        "These module paths refer to the same filesystem object.",
                        mapping,
                        previous,
                    ));
                }
            }
            #[cfg(not(unix))]
            let _ = &mut identities;
            let input_size = overlays
                .get(&resolved)
                .map_or(metadata.as_ref().map_or(0, fs::Metadata::len), |source| {
                    source.text().len() as u64
                });
            if input_size > (MAX_PACKAGE_BYTES - bytes) as u64 {
                return Err(d::limit(
                    "source bytes",
                    MAX_PACKAGE_BYTES as u64,
                    (bytes as u64).saturating_add(input_size),
                    mapping,
                ));
            }
            let source = read(&resolved, metadata.as_ref())?;
            let (source, parsed) = parse(source);
            let complete = parsed.complete().cloned();
            sources.push(source.clone());
            bytes = bytes
                .checked_add(source.text().len())
                .filter(|b| *b <= MAX_PACKAGE_BYTES)
                .ok_or_else(|| {
                    d::limit(
                        "source bytes",
                        MAX_PACKAGE_BYTES as u64,
                        (bytes as u64).saturating_add(source.text().len() as u64),
                        mapping,
                    )
                })?;
            let syntax_valid = parsed.diagnostics.is_empty();
            let ast = if syntax_valid {
                parsed.module
            } else {
                syntax_diagnostics.extend(parsed.diagnostics);
                syntax_diagnostics.truncate(ast::MAX_DIAGNOSTICS);
                parsed.module
            };
            if syntax_valid && ast.domain.as_deref() != Some(domain) {
                let at = ast.domain_span;
                let mut e = Explanation::new(Reason::ModuleDomain);
                d::name(&mut e, domain, "mapped domain", mapping);
                e.fact(
                    FactValue::Syntax {
                        expected: vec![format!("domain {domain}")],
                        found: ast
                            .domain
                            .clone()
                            .unwrap_or_else(|| "no domain header".into()),
                    },
                    at,
                );
                d::requirement(
                    &mut e,
                    "R065",
                    "A module's domain must match its manifest mapping.",
                    mapping,
                );
                let mut error = d::finish(
                    "E_MODULE_DOMAIN",
                    "R065",
                    if at.is_some() {
                        format!(
                            "This file is mapped as `{domain}`, but its domain header does not match."
                        )
                    } else {
                        format!("`{relative}` needs the domain header `domain {domain}`.")
                    },
                    at,
                    e,
                    format!(
                        "Declare `domain {domain}` here, or update the module's manifest mapping."
                    ),
                );
                if let Some(mapping) = mapping {
                    d::related(
                        &mut error,
                        mapping,
                        "The manifest assigns this domain to the file.",
                    );
                }
                return Err(error);
            }
            modules.insert(
                domain.clone(),
                ModuleUnit {
                    domain: domain.clone(),
                    path: relative_path
                        .components()
                        .filter_map(|c| match c {
                            Component::Normal(p) => Some(p.to_string_lossy()),
                            Component::ParentDir => Some("..".into()),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("/"),
                    source,
                    ast,
                    complete,
                    owner: ModuleIdentity::Project {
                        domain: domain.clone(),
                    },
                    role: SourceRole::Application,
                    origin: ModuleOrigin::Project {
                        domain: domain.clone(),
                        project_root: root.clone(),
                    },
                },
            );
        }
        Self::admit_standard(
            &manifest,
            &manifest_source,
            context,
            &mut modules,
            sources,
            &mut syntax_diagnostics,
            parse,
        )?;
        let order = Self::module_order_for(&modules, Some((&manifest, &manifest_source)))?;
        let (modules, order) = ModuleTable::from_legacy(modules, order)?;
        Ok(Self {
            root,
            manifest_source,
            manifest,
            modules,
            order,
            syntax_diagnostics,
            resolved_sources: None,
            configuration: None,
            immutable_metadata_bytes: 0,
            bridges: Default::default(),
            locked_native: None,
            standard_context: context.clone(),
            standalone_root: None,
        })
    }
    fn admit_standard(
        manifest: &manifest::Manifest,
        manifest_source: &Arc<SourceSnapshot>,
        context: &StandardContext,
        modules: &mut BTreeMap<String, ModuleUnit>,
        sources: &mut Vec<Arc<SourceSnapshot>>,
        syntax_diagnostics: &mut Vec<Diagnostic>,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<(), Diagnostic> {
        if manifest.standard.is_empty() {
            return Ok(());
        }
        let at = manifest
            .data
            .get("standard")
            .and_then(|_| manifest.span(manifest_source, &["standard", "modules"], false))
            .or_else(|| {
                modules
                    .values()
                    .flat_map(|unit| &unit.ast.imports)
                    .find(|import| manifest.standard.contains(&import.domain))
                    .map(|import| import.domain_span)
            });
        // A module of a later language profile is refused before it loads.
        if let Some(domain) = manifest
            .standard
            .iter()
            .find(|domain| rava_core::standard::module_profile(domain) > context.profile())
        {
            let needed = rava_core::standard::module_profile(domain);
            return Err(d::path(
                "E_MODULE_PATH",
                domain,
                Path::new(domain),
                &format!("`{domain}` needs language {}.", needed.language()),
                manifest.standard_span(manifest_source, domain).or(at),
                None,
            ));
        }
        let library = context.load(&manifest.standard, at)?;
        for (domain, standard) in library.modules {
            if let Some((project_domain, project)) = modules
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&domain))
            {
                let at = manifest.standard_span(manifest_source, &domain).or(at);
                let previous = manifest
                    .span(manifest_source, &["modules", project_domain], true)
                    .or(project.ast.domain_span);
                return Err(d::path(
                    "E_MODULE_PATH",
                    &domain,
                    Path::new(standard.source.name()),
                    "An admitted standard module and a project module need distinct domains, including when case is ignored.",
                    at,
                    previous,
                ));
            }
            let expected_name = standard.source.name().to_owned();
            let (source, parsed) = parse(standard.source);
            if source.name() != expected_name
                || hash(source.text().as_bytes()) != standard.source_digest
            {
                return Err(d::path(
                    "E_STANDARD_LIBRARY",
                    &domain,
                    Path::new(&expected_name),
                    "The parser cache returned a different standard source snapshot.",
                    at,
                    None,
                ));
            }
            sources.push(source.clone());
            let complete = parsed.complete().cloned();
            if parsed.module.domain.as_deref() != Some(&domain) {
                return Err(d::path(
                    "E_STANDARD_LIBRARY",
                    &domain,
                    Path::new(source.name()),
                    "The standard module's domain differs from its catalog identity.",
                    at,
                    None,
                ));
            }
            let imports = parsed
                .module
                .imports
                .iter()
                .map(|import| import.domain.clone())
                .collect::<BTreeSet<_>>();
            if imports != standard.dependencies.into_iter().collect() {
                return Err(d::path(
                    "E_STANDARD_LIBRARY",
                    &domain,
                    Path::new(source.name()),
                    "The standard module's imports differ from its catalog dependencies.",
                    at,
                    None,
                ));
            }
            syntax_diagnostics.extend(parsed.diagnostics);
            syntax_diagnostics.truncate(ast::MAX_DIAGNOSTICS);
            modules.insert(
                domain.clone(),
                ModuleUnit {
                    domain: domain.clone(),
                    path: standard.path,
                    source,
                    ast: parsed.module,
                    complete,
                    owner: ModuleIdentity::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: domain.clone(),
                    },
                    role: SourceRole::Standard,
                    origin: ModuleOrigin::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain,
                        source_digest: standard.source_digest,
                    },
                },
            );
        }
        Ok(())
    }
    /// Compile a standalone source with standard-only imports, retaining every
    /// original source snapshot for diagnostics and editor navigation.
    pub fn standalone_with_context(
        source: Arc<SourceSnapshot>,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        Self::standalone_with_parser_and_context(source, context, &mut |source| {
            let mut parsed = ast::parse_recovering(&source);
            if parsed.complete().is_none() {
                parsed.module = ast::parse_for_editor(&source).module;
            }
            (source, parsed)
        })
    }
    pub fn standard_for_editor_with_context(
        source: Arc<SourceSnapshot>,
        context: &StandardContext,
    ) -> Result<Self, PackageError> {
        let mut sources = vec![source.clone()];
        let build = (|| {
            let verified = context
                .source_for_path(Path::new(source.name()))?
                .ok_or_else(|| {
                    d::path(
                        "E_STANDARD_LIBRARY",
                        "standard library",
                        Path::new(source.name()),
                        "This source is not a verified installed standard module.",
                        None,
                        None,
                    )
                })?;
            let parsed = ast::parse_recovering(&verified);
            let domain = parsed.module.domain.ok_or_else(|| {
                d::path(
                    "E_STANDARD_LIBRARY",
                    "standard library",
                    Path::new(verified.name()),
                    "A standard module needs its catalog domain header.",
                    None,
                    None,
                )
            })?;
            let mut manifest = manifest::Manifest::standalone();
            manifest.standard.push(domain);
            let mut modules = BTreeMap::new();
            let mut syntax_diagnostics = vec![];
            Self::admit_standard(
                &manifest,
                &verified,
                context,
                &mut modules,
                &mut sources,
                &mut syntax_diagnostics,
                &mut |source| {
                    let parsed = ast::parse_recovering(&source);
                    (source, parsed)
                },
            )?;
            let order = Self::module_order(&modules)?;
            let (modules, order) = ModuleTable::from_legacy(modules, order)?;
            Ok(Self {
                root: Path::new(verified.name()).parent().unwrap().to_path_buf(),
                manifest_source: verified,
                manifest,
                modules,
                order,
                syntax_diagnostics,
                resolved_sources: None,
                configuration: None,
                immutable_metadata_bytes: 0,
                bridges: Default::default(),
                locked_native: None,
                standard_context: context.clone(),
                standalone_root: Some("$library".into()),
            })
        })();
        build.map_err(|diagnostic| PackageError {
            diagnostics: vec![diagnostic],
            sources,
        })
    }
    pub fn standalone_with_parser_and_context(
        source: Arc<SourceSnapshot>,
        context: &StandardContext,
        parse: &mut impl FnMut(Arc<SourceSnapshot>) -> (Arc<SourceSnapshot>, ast::Parsed),
    ) -> Result<Self, PackageError> {
        let mut sources = vec![source.clone()];
        let build = (|| {
            let (source, parsed) = parse(source);
            let complete = parsed.complete().cloned();
            let mut syntax_diagnostics = parsed.diagnostics;
            let mut manifest = manifest::Manifest::standalone();
            for import in &parsed.module.imports {
                if !crate::standard::is_catalog_domain(&import.domain) {
                    return Err(d::import_context(&import.domain, import.domain_span));
                }
                manifest.standard.push(import.domain.clone());
            }
            manifest.standard.sort();
            manifest.standard.dedup();
            let domain = parsed
                .module
                .domain
                .clone()
                .unwrap_or_else(|| "$standalone".into());
            // A file named without a folder (`two.rava`) has the empty path as its parent; its
            // root is the current folder.
            let root = Path::new(source.name())
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            let mut modules = BTreeMap::from([(
                domain.clone(),
                ModuleUnit {
                    domain: domain.clone(),
                    path: source.name().into(),
                    source: source.clone(),
                    owner: ModuleIdentity::Standalone {
                        domain: parsed.module.domain.clone(),
                    },
                    ast: parsed.module,
                    complete,
                    role: SourceRole::Application,
                    origin: ModuleOrigin::Project {
                        domain: domain.clone(),
                        project_root: root.clone(),
                    },
                },
            )]);
            Self::admit_standard(
                &manifest,
                &source,
                context,
                &mut modules,
                &mut sources,
                &mut syntax_diagnostics,
                parse,
            )?;
            let order = Self::module_order(&modules)?;
            let (modules, order) = ModuleTable::from_legacy(modules, order)?;
            Ok(Self {
                root,
                manifest_source: source,
                manifest,
                modules,
                order,
                syntax_diagnostics,
                resolved_sources: None,
                configuration: None,
                immutable_metadata_bytes: 0,
                bridges: Default::default(),
                locked_native: None,
                standard_context: context.clone(),
                standalone_root: Some(domain),
            })
        })();
        build.map_err(|diagnostic| PackageError {
            diagnostics: vec![diagnostic],
            sources,
        })
    }
    fn module_order(modules: &BTreeMap<String, ModuleUnit>) -> Result<Vec<String>, Diagnostic> {
        Self::module_order_for(modules, None)
    }
    /// `module_order`, whose diagnostic for a bundled module missing from `[standard]` shows and
    /// proposes the edit to `manifest`, when the package has one.
    fn module_order_for(
        modules: &BTreeMap<String, ModuleUnit>,
        manifest: Option<(&manifest::Manifest, &SourceSnapshot)>,
    ) -> Result<Vec<String>, Diagnostic> {
        let mut order = Vec::new();
        let mut state = BTreeMap::new();
        fn visit(
            name: &str,
            modules: &BTreeMap<String, ModuleUnit>,
            manifest: Option<(&manifest::Manifest, &SourceSnapshot)>,
            state: &mut BTreeMap<String, u8>,
            order: &mut Vec<String>,
            chain: &mut Vec<String>,
            edges: &mut Vec<Span>,
        ) -> Result<(), Diagnostic> {
            if state.get(name) == Some(&2) {
                return Ok(());
            }
            state.insert(name.into(), 1);
            chain.push(name.into());
            let unit = &modules[name];
            let mut aliases = BTreeMap::new();
            for import in &unit.ast.imports {
                if import.alias == "Core" {
                    return Err(d::alias(
                        &import.alias,
                        import.alias_span,
                        None,
                        "Core is reserved for built-in names. Choose another alias for this import.",
                    ));
                }
                if let Some(previous) = aliases.insert(&import.alias, import.alias_span) {
                    return Err(d::alias(
                        &import.alias,
                        import.alias_span,
                        Some(previous),
                        "Each import in a module needs a distinct alias.",
                    ));
                }
            }
            let mut imports = unit.ast.imports.iter().collect::<Vec<_>>();
            imports.sort_by_key(|i| (&i.domain, &i.alias));
            for import in imports {
                if !modules.contains_key(&import.domain) {
                    let mut e = Explanation::new(Reason::ImportMissing);
                    d::name(
                        &mut e,
                        &import.domain,
                        "imported domain",
                        Some(import.domain_span),
                    );
                    e.fact(
                        FactValue::Alternatives {
                            namespace: "mapped domain".into(),
                            owner: Some("package".into()),
                            names: modules.keys().cloned().collect(),
                        },
                        None,
                    );
                    let standard = crate::standard::is_catalog_domain(&import.domain);
                    d::requirement(
                        &mut e,
                        "R065",
                        if standard {
                            "A bundled module must be admitted in [standard]."
                        } else {
                            "An imported domain must be mapped in [modules]."
                        },
                        Some(import.domain_span),
                    );
                    let admission = manifest
                        .filter(|_| standard)
                        .and_then(|(manifest, source)| {
                            manifest.standard_admission(source, &import.domain)
                        });
                    if let Some((shown, edit)) = &admission {
                        e.proposals.push(Proposal {
                            kind: ProposalKind::Hint,
                            preferred: true,
                            needs_ownership_check: false,
                            message: format!("Add {} to [standard] in rava.toml:", import.domain),
                            preview: shown.clone(),
                            preview_changes: vec![],
                            assumption: None,
                            edits: vec![edit.clone()],
                            evidence: vec![],
                            validation: None,
                        });
                    }
                    return Err(d::finish(
                        "E_IMPORT",
                        "R065",
                        if standard {
                            format!(
                                "`{}` is imported here but has not been admitted as a standard module.",
                                import.domain
                            )
                        } else {
                            format!(
                                "`{}` is imported here but has no module mapping.",
                                import.domain
                            )
                        },
                        Some(import.domain_span),
                        e,
                        if admission.is_some() {
                            // The proposal shows the edit.
                            String::new()
                        } else if standard {
                            format!(
                                "Add `{}` to the modules array in [standard] in rava.toml.",
                                import.domain
                            )
                        } else {
                            format!(
                                "Add its file to [modules] in rava.toml, or use a mapped domain: {}.",
                                modules
                                    .keys()
                                    .take(8)
                                    .map(|n| format!("`{n}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            )
                        },
                    ));
                }
                if state.get(&import.domain) == Some(&1) {
                    let start = chain.iter().position(|n| n == &import.domain).unwrap();
                    let nodes = chain[start..]
                        .iter()
                        .cloned()
                        .chain(std::iter::once(import.domain.clone()))
                        .collect::<Vec<_>>();
                    let mut e = Explanation::new(Reason::ImportCycle);
                    e.fact(
                        FactValue::Cycle {
                            kind: "module imports".into(),
                            nodes: nodes.clone(),
                        },
                        Some(import.domain_span),
                    );
                    d::requirement(
                        &mut e,
                        "R066",
                        "Module dependencies must have an acyclic initialization order.",
                        Some(import.domain_span),
                    );
                    let mut error = d::finish(
                        "E_MODULE_CYCLE",
                        "R066",
                        format!(
                            "These imports lead back to `{}`: {}.",
                            import.domain,
                            nodes.join(" → ")
                        ),
                        Some(import.domain_span),
                        e,
                        "Move the shared declarations into a module both sides can import, or remove the dependency that closes this cycle.",
                    );
                    for at in edges[start..].iter().take(8) {
                        d::related(&mut error, *at, "This import is part of the cycle.");
                    }
                    return Err(error);
                }
                edges.push(import.domain_span);
                visit(
                    &import.domain,
                    modules,
                    manifest,
                    state,
                    order,
                    chain,
                    edges,
                )?;
                edges.pop();
            }
            chain.pop();
            state.insert(name.into(), 2);
            order.push(name.into());
            Ok(())
        }
        for name in modules.keys() {
            visit(
                name,
                modules,
                manifest,
                &mut state,
                &mut order,
                &mut Vec::new(),
                &mut Vec::new(),
            )?;
        }
        Ok(order)
    }
    pub fn sources(&self) -> Vec<Arc<SourceSnapshot>> {
        if let Some(graph) = &self.resolved_sources {
            let declarations = match self.bridges.get() {
                Some(Ok(Some(table))) => table.snapshots.clone(),
                _ => Vec::new(),
            };
            return graph
                .discovery()
                .nodes()
                .iter()
                .map(|n| Arc::new(n.manifest_source().clone()))
                .chain(
                    graph
                        .sources()
                        .iter()
                        .map(|source| source.snapshot().clone()),
                )
                .chain(declarations)
                .collect();
        }
        std::iter::once(self.manifest_source.clone())
            .filter(|_| self.standalone_root.is_none())
            .chain(self.modules.values().map(|u| u.source.clone()))
            .collect()
    }
    /// Syntax diagnostics collected while loading the mapped modules.
    /// `compile` reports them together with any semantic diagnostics.
    pub fn syntax_diagnostics(&self) -> &[Diagnostic] {
        &self.syntax_diagnostics
    }
}
impl Package {
    /// Admit immutable reconstruction before copying or parsing its inputs.
    /// Resolved trials revisit original manifests and every physical module,
    /// including copies that share one canonical module in the current package.
    fn charge_trial_inputs(&self, remaining: &mut usize) -> bool {
        let work = match &self.resolved_sources {
            None => self.modules.values().fold(0usize, |n, unit| {
                n.saturating_add(unit.source.text().len().saturating_mul(3))
            }),
            Some(graph) => {
                // Six byte visits cover input hashing/canonicalization and the
                // recovery parsing/linking preparation. Source names and paths
                // are copied and revisited independently of the source bytes.
                let source_work = |source: &SourceSnapshot, path: &str| {
                    source
                        .text()
                        .len()
                        .saturating_mul(6)
                        .saturating_add(source.name().len().saturating_mul(3))
                        .saturating_add(path.len().saturating_mul(3))
                        .saturating_add(1)
                };
                let original_work = graph.discovery().nodes().iter().fold(0usize, |n, node| {
                    node.files().iter().fold(
                        n.saturating_add(source_work(node.manifest_source(), "")),
                        |n, file| {
                            n.saturating_add(source_work(file.source(), file.path().as_str()))
                        },
                    )
                });
                let edge_work = graph.discovery().edges().iter().fold(0usize, |n, edge| {
                    n.saturating_add(1 + edge.alias().as_str().len().saturating_mul(3))
                });
                graph
                    .sources()
                    .iter()
                    .filter(|source| source.role() == SourceRole::Standard)
                    .fold(original_work.saturating_add(edge_work), |n, source| {
                        n.saturating_add(source_work(source.snapshot(), source.relative_path()))
                    })
            }
        };
        if work >= *remaining {
            *remaining = 0;
            false
        } else {
            *remaining -= work;
            true
        }
    }
    fn finish_errors(&self, diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
        let sources = self.sources();
        crate::finish_diagnostics_using(
            &sources.iter().map(Arc::as_ref).collect::<Vec<_>>(),
            diagnostics,
            |original, patched, module, syntax, changed, remaining| {
                if !self.charge_trial_inputs(remaining) {
                    return crate::elaboration::diagnostics::Trial::Incomplete;
                }
                let trial;
                let linked = if let Some(graph) = &self.resolved_sources {
                    trial = match local::replay_source(
                        graph,
                        original,
                        patched,
                        &self.standard_context,
                    ) {
                        Ok(mut package) => {
                            package.configuration = self.configuration.clone();
                            package
                        }
                        Err(_) => return crate::elaboration::diagnostics::Trial::Incomplete,
                    };
                    trial.linked_with_standard(false, None)
                } else {
                    self.linked_with_standard(false, Some((original.file(), patched, &module)))
                };
                let Ok((linked, calls)) = linked else {
                    return crate::elaboration::diagnostics::Trial::Incomplete;
                };
                crate::elaboration::diagnostics::trial_with_standard(
                    linked, syntax, changed, remaining, &calls,
                )
            },
        )
    }
    pub fn editor_binding_types(&self) -> Vec<(rava_source::Span, String)> {
        self.linked_with_standard(false, None)
            .map(|(module, calls)| crate::editor::inferred_bindings_with_standard(module, &calls))
            .unwrap_or_default()
    }
    pub fn compile(
        &self,
        entry: Option<&str>,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_selected(entry, None)
    }
    /// Select one original declaration for a checked test or example worker.
    pub fn compile_entry(
        &self,
        entry: &rava_source::identity::SymbolKey,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_entry_with_retained(entry, 0)
    }
    /// Compile an admitted Application entry while retaining caller metadata.
    /// The extra amount excludes this Package's own metadata baseline.
    pub fn compile_entry_with_retained(
        &self,
        entry: &rava_source::identity::SymbolKey,
        extra_retained_bytes: usize,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        if entry.kind != rava_source::identity::SymbolKind::Function
            || entry.field_bytes(32 * 1024 * 1024).is_err()
            || !self
                .modules
                .get(&entry.module)
                .is_some_and(ModuleUnit::is_project)
        {
            return Err(vec![d::entry(
                "selected function",
                vec![],
                "The entry must identify a function in one of this application's selected modules.",
                self.manifest_source.span(0..0).ok(),
            )]);
        }
        self.compile_selected_with_example_retained(None, Some(entry), None, extra_retained_bytes)
    }
    fn compile_selected(
        &self,
        entry: Option<&str>,
        canonical: Option<&rava_source::identity::SymbolKey>,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_selected_with_example(entry, canonical, None)
    }
    /// Compile beside caller-owned metadata under the shared package allowance.
    pub fn compile_with_retained(
        &self,
        entry: Option<&str>,
        extra_retained_bytes: usize,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_selected_with_example_retained(entry, None, None, extra_retained_bytes)
    }
    fn compile_selected_with_example(
        &self,
        entry: Option<&str>,
        canonical: Option<&rava_source::identity::SymbolKey>,
        example: Option<&PreparedExample<'_>>,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        self.compile_selected_with_example_retained(entry, canonical, example, 0)
    }
    fn compile_selected_with_example_retained(
        &self,
        entry: Option<&str>,
        canonical: Option<&rava_source::identity::SymbolKey>,
        example: Option<&PreparedExample<'_>>,
        extra_retained_bytes: usize,
    ) -> Result<rava_core::VerifiedProgram, Vec<Diagnostic>> {
        if !self.syntax_diagnostics.is_empty() {
            let mut errors = self.syntax_diagnostics.clone();
            match self.linked_with_retained(false, None, false, extra_retained_bytes) {
                Ok((module, calls)) => {
                    let (mut semantic, _) =
                        crate::elaboration::diagnostics::analyze_with_standard(module, &calls);
                    crate::drop_missing_returns_beside_syntax(&mut semantic, &errors);
                    errors.retain(|d| {
                        !semantic.iter().any(|s| {
                            s.explanation.is_some()
                                && d.labels.first().map(|l| l.span)
                                    == s.labels.first().map(|l| l.span)
                        })
                    });
                    errors.extend(semantic);
                }
                Err(error) if extra_retained_bytes != 0 && error.code == "E_LIMIT" => {
                    errors.push(error)
                }
                Err(_) => {}
            }
            return Err(self.finish_errors(errors));
        }
        let qualify_standalone =
            (entry.is_some() || canonical.is_some()) && self.standalone_root.is_some();
        let (mut module, mut calls) = match example {
            Some(example) => self.linked_with_example_retained(example, extra_retained_bytes),
            None if canonical.is_some() && self.standalone_root.is_some() => {
                self.linked_canonical_standalone(extra_retained_bytes)
            }
            None => self.linked_with_retained(true, None, qualify_standalone, extra_retained_bytes),
        }
        .map_err(|e| self.finish_errors(vec![e]))?;
        let mains = module
            .functions
            .iter()
            .filter(|f| {
                let is_main = if self.resolved_sources.is_some() {
                    calls
                        .symbols
                        .get(&(rava_source::identity::SymbolKind::Function, f.name.clone()))
                        .is_some_and(|origin| {
                            origin.key.name == ["main"]
                                && self
                                    .modules
                                    .get(&origin.key.module)
                                    .is_some_and(ModuleUnit::is_project)
                        })
                } else {
                    f.name.ends_with(".main")
                        || (self.standalone_root.is_some() && f.name == "main")
                };
                is_main && f.generics.is_empty()
            })
            .map(|f| f.name.clone())
            .collect::<Vec<_>>();
        let selected = if let Some(key) = canonical {
            let name = calls.symbols.iter().find_map(|((kind, name), origin)| {
                (*kind == rava_source::identity::SymbolKind::Function && &origin.key == key)
                    .then(|| name.clone())
            }).ok_or_else(|| vec![d::entry(
                "selected function", vec![],
                "This declaration is absent from the captured application. Select the test or example from the current source snapshot.",
                self.manifest_source.span(0..0).ok(),
            )])?;
            Some(name)
        } else {
            entry
                .map(|name| {
                    if self.resolved_sources.is_some() {
                        calls
                            .symbols
                            .iter()
                            .find_map(|((kind, linked), origin)| {
                                (*kind == rava_source::identity::SymbolKind::Function
                                    && self
                                        .modules
                                        .get(&origin.key.module)
                                        .is_some_and(ModuleUnit::is_project)
                                    && format!(
                                        "{}.{}",
                                        origin.key.module.domain().unwrap_or(""),
                                        origin.key.name.join(".")
                                    ) == name)
                                    .then(|| linked.clone())
                            })
                            .unwrap_or_else(|| name.into())
                    } else if let Some(domain) = self.standalone_root.as_deref()
                        && !name.starts_with(&format!("{domain}."))
                    {
                        format!("{domain}.{name}")
                    } else {
                        name.into()
                    }
                })
                .or_else(|| {
                    if mains.len() == 1 {
                        Some(mains[0].clone())
                    } else {
                        None
                    }
                })
        };
        if let Some(name) = selected.filter(|name| {
            !(self.standalone_root.is_some() && !qualify_standalone && name == "main")
        }) {
            let display_entry = |linked: &str| {
                if calls.linked_symbols.is_some() {
                    calls
                        .symbols
                        .get(&(rava_source::identity::SymbolKind::Function, linked.into()))
                        .map(|origin| {
                            format!(
                                "{}.{}",
                                origin.key.module.domain().unwrap_or(""),
                                origin.key.name.join(".")
                            )
                        })
                        .unwrap_or_else(|| linked.into())
                } else {
                    linked.into()
                }
            };
            let application_entry = |linked: &str| {
                example.is_some_and(|example| {
                    calls
                        .symbols
                        .get(&(rava_source::identity::SymbolKind::Function, linked.into()))
                        .is_some_and(|origin| &origin.key == example.entry())
                }) || self.resolved_sources.is_none()
                    || calls
                        .symbols
                        .get(&(rava_source::identity::SymbolKind::Function, linked.into()))
                        .is_some_and(|origin| {
                            self.modules
                                .get(&origin.key.module)
                                .is_some_and(ModuleUnit::is_project)
                        })
            };
            let f = module
                .functions
                .iter()
                .find(|f| f.name == name && application_entry(&f.name))
                .ok_or_else(|| {
                    vec![d::entry(
                        &display_entry(&name),
                        module
                            .functions
                            .iter()
                            .filter(|f| f.generics.is_empty() && application_entry(&f.name))
                            .map(|f| display_entry(&f.name))
                            .collect(),
                        "The selected entry must name a function in this package.",
                        None,
                    )]
                })?;
            if !f.generics.is_empty() {
                return Err(vec![d::entry(
                    &display_entry(&name),
                    mains.iter().map(|name| display_entry(name)).collect(),
                    "The entry function must have no generic type parameters. Call a generic function from a concrete entry instead.",
                    Some(f.name_span),
                )]);
            }
            let span = f.span;
            let origin = calls
                .symbols
                .get(&(rava_source::identity::SymbolKind::Function, name.clone()))
                .cloned()
                .ok_or_else(|| {
                    vec![
                        rava_core::VerificationError::new(
                            rava_core::verification::Check::SourceFunctionDeclarationMissing,
                        )
                        .at(span)
                        .diagnostic(),
                    ]
                })?;
            calls.entry_origins.insert("main".into(), origin);
            module.functions.push(ast::Function {
                name_span: f.name_span,
                result_span: f.result_span,
                name: "main".into(),
                span,
                generics: vec![],
                constraints: vec![],
                parameters: f.parameters.clone(),
                result: f.result.clone(),
                effects: f.effects.clone(),
                effect_spans: f.effect_spans.clone(),
                effects_span: f.effects_span,
                statements: vec![ast::Statement::Return(ast::Expr::new(
                    ast::ExprKind::Call {
                        name,
                        name_span: Box::new(span),
                        arguments: f
                            .parameters
                            .iter()
                            .map(|p| ast::Argument {
                                label: p.label.clone(),
                                span: p.span,
                                value: ast::Expr::new(ast::ExprKind::Name(p.name.clone()), p.span),
                            })
                            .collect(),
                    },
                    span,
                ))],
            });
        }
        // Core source ownership is attached to executable Rava modules. Package
        // diagnostics retain the manifest separately through Package::sources.
        let mut sources = match &self.resolved_sources {
            Some(graph) => graph
                .sources()
                .iter()
                .map(|source| source.snapshot().clone())
                .collect::<Vec<_>>(),
            None => self
                .modules
                .values()
                .map(|unit| unit.source.clone())
                .collect(),
        };
        if let Some(example) = example {
            sources.push(example.source().clone());
        }
        let bundled = self
            .modules
            .values()
            .filter(|unit| unit.role == SourceRole::Standard)
            .map(|unit| unit.source.file())
            .chain(self.resolved_sources.iter().flat_map(|graph| {
                graph
                    .sources()
                    .iter()
                    .filter(|source| source.role() == SourceRole::Standard)
                    .map(|source| source.snapshot().file())
            }))
            .collect::<Vec<_>>();
        super::compile_module_with_standard(
            &self.manifest_source,
            module,
            &sources,
            &calls,
            &bundled,
        )
        .map(|program| program.with_bundled_files(bundled))
        .map_err(|d| self.finish_errors(d))
    }
}

#[cfg(all(test, unix))]
mod input_race_tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::process::Command;
    #[test]
    fn swapped_regular_inputs_are_rejected_before_reading() {
        let root = std::env::temp_dir().join(format!("rava-input-race-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("source");
        fs::write(&path, "original").unwrap();
        let metadata = fs::metadata(&path).unwrap();
        fs::rename(&path, root.join("original")).unwrap();
        // Keep the original inode alive to make replacement identity deterministic.
        fs::write(&path, "replacement").unwrap();
        assert!(open_regular(&path, &metadata).is_err());
        fs::remove_file(&path).unwrap();
        symlink(root.join("original"), &path).unwrap();
        assert!(open_regular(&path, &metadata).is_err());
        fs::remove_file(&path).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        assert!(open_regular(&path, &metadata).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod trial_input_work_tests {
    use super::*;
    use local::{
        LocalIdentityContext, identify_local,
        snapshots::{SnapshotNodeInput, admit_snapshots},
    };
    use rava_source::package_identity::Digest;

    fn source(name: &str, text: &str) -> SourceSnapshot {
        SourceStore::default()
            .add(name, text.as_bytes(), SourceLimit::default())
            .unwrap()
            .as_ref()
            .clone()
    }
    fn package(copies: usize, manifest_padding: usize) -> Package {
        let project = "[project]\nname='trial inputs'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n";
        let mut manifest = format!(
            "# {}\n{project}[modules]\nApp='main.rava'\n",
            "x".repeat(manifest_padding)
        );
        for n in 0..copies {
            manifest.push_str(&format!(
                "[dependencies.Copy{n:03}]\npath='../copy{n:03}/rava.toml'\n"
            ));
        }
        let mut input = vec![SnapshotNodeInput {
            manifest: source("/retained/app/rava.toml", &manifest),
            files: vec![(
                "main.rava".into(),
                source(
                    "/retained/app/main.rava",
                    "domain App\ndef main() ret Int =\n  return 42\n",
                ),
            )],
            local_edges: (0..copies)
                .map(|n| (format!("Copy{n:03}"), n as u32 + 1))
                .collect(),
        }];
        for n in 0..copies {
            input.push(SnapshotNodeInput {
                manifest: source(&format!("/retained/copy{n:03}/rava.toml"), &format!("{project}[package]\nname='library'\nversion='1.0.0'\nexports=['Library']\n[modules]\nLibrary='main.rava'\n")),
                files: vec![("main.rava".into(), source(&format!("/retained/copy{n:03}/main.rava"), "domain Library\npublic def answer() ret Int =\n  return 21\n"))],
                local_edges: vec![],
            });
        }
        let inputs = Arc::new(admit_snapshots(input, 0).unwrap());
        let context = LocalIdentityContext::new(
            rava_stdlib::LANGUAGE_PROFILE,
            Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
        )
        .unwrap();
        let identities = identify_local(&inputs, &context).unwrap();
        Package::from_local_capture(
            inputs,
            identities,
            &StandardContext::from_root("/absent-trial-standard"),
        )
        .unwrap()
    }
    fn work(package: &Package) -> usize {
        let mut remaining = usize::MAX;
        assert!(package.charge_trial_inputs(&mut remaining));
        usize::MAX - remaining
    }
    #[test]
    fn replay_work_counts_equivalent_physical_copies_before_reconstruction() {
        let small = package(1, 0);
        let many = package(32, 0);
        assert_eq!(small.modules.len(), 2);
        assert_eq!(many.modules.len(), 2);
        let canonical = many
            .modules
            .values()
            .map(|unit| unit.source.text().len() * 3)
            .sum::<usize>();
        assert!(canonical < 50_000);
        assert!(work(&small) < 50_000);
        assert!(work(&many) > 50_000);
        let mut remaining = 50_000;
        assert!(!many.charge_trial_inputs(&mut remaining));
        assert_eq!(remaining, 0);
    }
    #[test]
    fn replay_work_counts_original_manifest_bytes_at_the_remaining_boundary() {
        let small = package(0, 0);
        let padded = package(0, 9_000);
        assert_eq!(
            small.resolved_sources().unwrap().instances().root(),
            padded.resolved_sources().unwrap().instances().root()
        );
        assert!(work(&small) < 50_000);
        let needed = work(&padded);
        assert!(needed > 50_000);
        let mut remaining = needed + 1;
        assert!(padded.charge_trial_inputs(&mut remaining));
        assert_eq!(remaining, 1);
        let mut remaining = needed;
        assert!(!padded.charge_trial_inputs(&mut remaining));
        assert_eq!(remaining, 0);
    }
}

/// A failure's origin is the nearest call outside the bundled library: a local dependency's
/// source is the program's own, and its tail call into the library keeps its place.
#[cfg(test)]
mod origin_tests {
    use crate::package::local::{LocalIdentityContext, capture, identify_local, materialize_local};
    use crate::standard::StandardContext;
    use rava_core::{Operation, Terminator};
    use rava_source::package_identity::Digest;
    use std::{fs, sync::Arc};

    const PROJECT: &str = "[project]\nname='origins'\nlanguage='0.0.3'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[standard]\nmodules=['Rava.List']\n[grants]\n";

    #[test]
    fn a_dependency_is_the_programs_own_and_its_call_into_the_library_keeps_its_place() {
        let root = std::env::temp_dir().join(format!("rava-origin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for directory in ["app", "lib"] {
            fs::create_dir_all(root.join(directory)).unwrap();
        }
        fs::write(
            root.join("app/rava.toml"),
            format!(
                "{PROJECT}[modules]\nApp='main.rava'\n[dependencies.Lib]\npath='../lib/rava.toml'\n"
            ),
        )
        .unwrap();
        fs::write(
            root.join("app/main.rava"),
            "domain App\nimport Lib.Helper as Helper\ndef main() ret List of Int =\n  return call Helper.added(to: [])\n",
        )
        .unwrap();
        fs::write(root.join("lib/rava.toml"), format!("{PROJECT}[package]\nname='helper'\nversion='1.0.0'\nexports=['Helper']\n[modules]\nHelper='helper.rava'\n")).unwrap();
        fs::write(
            root.join("lib/helper.rava"),
            "domain Helper\nimport Rava.List as Lists\npublic def added(to items of List of Int) ret List of Int =\n  return call Lists.prepend(value: 1, to: items)\n",
        )
        .unwrap();
        let standard = root.join("standard");
        rava_stdlib::write_payload(&standard).unwrap();
        let discovery = Arc::new(capture(&root.join("app/rava.toml")).unwrap());
        let identities = identify_local(
            &discovery,
            &LocalIdentityContext::new(
                "0.1/M06-04-tasks",
                Digest::parse(rava_stdlib::BUNDLE_DIGEST).unwrap(),
            )
            .unwrap(),
        )
        .unwrap();
        let context = StandardContext::from_root(&standard);
        let package = materialize_local(discovery, identities, &context)
            .unwrap()
            .into_package(&context)
            .unwrap();
        let program = package.compile(None).unwrap();
        // Resolved packages give functions linked names; their sources tell them apart.
        let from = |file: &str| {
            program
                .functions()
                .iter()
                .find(|function| {
                    program
                        .source(function.span)
                        .is_some_and(|source| source.name().ends_with(file))
                })
                .unwrap_or_else(|| panic!("{file}"))
        };
        let helper = from("helper.rava");
        let prepend = from("List.rava");
        assert!(!program.is_bundled(from("main.rava").span));
        assert!(!program.is_bundled(helper.span));
        assert!(program.is_bundled(prepend.span));
        // The helper's `return call` into the library is a call with its own place, then a return.
        assert!(
            helper
                .blocks
                .iter()
                .all(|block| !matches!(block.terminator, Terminator::TailCall { .. }))
        );
        assert!(
            helper
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .any(|instruction| {
                    matches!(instruction.operation, Operation::Call { .. })
                        && program
                            .source(instruction.span)
                            .is_some_and(|source| source.name().ends_with("helper.rava"))
                })
        );
        let _ = fs::remove_dir_all(&root);
    }
}
