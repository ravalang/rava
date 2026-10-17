//! Verified, relocatable standard-library inputs shared by compiler consumers.
use crate::package::{diagnostics as d, hash};
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore, Span};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub const MAX_MODULES: usize = 64;
pub const MAX_CATALOG_BYTES: usize = 256 * 1024;
pub const MAX_SOURCE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct StandardContext {
    selected_root: Result<PathBuf, String>,
    profile: rava_core::LanguageProfile,
    test_registration: bool,
}
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub domain: String,
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
    pub dependencies: Vec<String>,
}
#[derive(Debug)]
pub struct StandardSource {
    pub domain: String,
    pub path: String,
    pub source_digest: String,
    pub dependencies: Vec<String>,
    pub source: Arc<SourceSnapshot>,
}
#[derive(Debug)]
pub struct StandardLibrary {
    pub root: PathBuf,
    pub modules: BTreeMap<String, StandardSource>,
}

fn catalog() -> Result<&'static BTreeMap<String, Entry>, &'static str> {
    static CATALOG: OnceLock<Result<BTreeMap<String, Entry>, String>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let value: Value =
                serde_json::from_slice(rava_stdlib::CATALOG_BYTES).map_err(|e| e.to_string())?;
            let object = value.as_object().ok_or("catalog must be an object")?;
            let fields = [
                "catalog_schema",
                "toolchain_version",
                "language_profile",
                "unicode_profile",
                "unicode_data_manifest_digest",
                "bridge_digest",
                "modules",
            ];
            if object.len() != fields.len()
                || fields.iter().any(|key| !object.contains_key(*key))
                || value["catalog_schema"] != rava_stdlib::CATALOG_SCHEMA
                || value["unicode_profile"] != rava_stdlib::UNICODE_VERSION
                || value["language_profile"] != rava_stdlib::LANGUAGE_PROFILE
                || value["bridge_digest"] != rava_stdlib::BRIDGE_DIGEST
                || hash(rava_stdlib::CATALOG_BYTES) != rava_stdlib::BUNDLE_DIGEST
                || rava_stdlib::CATALOG_BYTES.len() > MAX_CATALOG_BYTES
            {
                return Err("compiled standard catalog identity is inconsistent".into());
            }
            let modules = value["modules"]
                .as_array()
                .ok_or("catalog modules must be an array")?;
            if modules.len() > MAX_MODULES {
                return Err("standard catalog exceeds its module limit".into());
            }
            let mut entries = BTreeMap::new();
            let mut names = BTreeSet::new();
            let mut paths = BTreeSet::new();
            let mut total = 0usize;
            for value in modules {
                let object = value.as_object().ok_or("module entry must be an object")?;
                let fields = ["domain", "path", "bytes", "sha256", "dependencies"];
                if object.len() != fields.len()
                    || fields.iter().any(|key| !object.contains_key(*key))
                {
                    return Err("unknown or missing catalog module fields".into());
                }
                let domain = value["domain"]
                    .as_str()
                    .ok_or("missing module domain")?
                    .to_string();
                let path = value["path"]
                    .as_str()
                    .ok_or("missing module path")?
                    .to_string();
                if !domain.starts_with("Rava.")
                    || !crate::package::manifest::domain_name(&domain)
                    || path.contains('\\')
                    || !path.ends_with(".rava")
                    || path.split('/').any(|part| matches!(part, "" | "." | ".."))
                    || !names.insert(domain.to_ascii_lowercase())
                    || !paths.insert(path.to_ascii_lowercase())
                {
                    return Err("invalid or colliding standard module identity".into());
                }
                let bytes = value["bytes"]
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("invalid source byte count")?;
                total = total
                    .checked_add(bytes)
                    .filter(|n| *n <= MAX_SOURCE_BYTES)
                    .ok_or("standard source byte limit exceeded")?;
                let sha256 = value["sha256"]
                    .as_str()
                    .ok_or("missing source digest")?
                    .to_string();
                if sha256.len() != 64
                    || !sha256
                        .bytes()
                        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
                {
                    return Err("invalid source digest".into());
                }
                let dependencies = value["dependencies"]
                    .as_array()
                    .ok_or("missing dependencies")?
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .map(String::from)
                            .ok_or("invalid dependency".to_string())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if dependencies.windows(2).any(|w| w[0] >= w[1]) {
                    return Err("dependencies must be sorted and unique".into());
                }
                entries.insert(
                    domain.clone(),
                    Entry {
                        domain,
                        path,
                        bytes,
                        sha256,
                        dependencies,
                    },
                );
            }
            if entries
                .values()
                .flat_map(|entry| &entry.dependencies)
                .any(|name| !entries.contains_key(name))
            {
                return Err("unknown standard dependency".into());
            }
            Ok(entries)
        })
        .as_ref()
        .map_err(String::as_str)
}

pub fn available_domains() -> Vec<String> {
    catalog()
        .map(|entries| entries.keys().cloned().collect())
        .unwrap_or_default()
}
pub fn is_catalog_domain(domain: &str) -> bool {
    catalog().is_ok_and(|entries| entries.contains_key(domain))
}

/// Re-admit immutable source bytes without reopening an installation pathname.
/// Used only when restoring an already selected compiler input capsule.
pub(crate) fn admits_captured(domain: &str, path: &str, bytes: &[u8]) -> bool {
    catalog()
        .ok()
        .and_then(|c| c.get(domain))
        .is_some_and(|entry| {
            entry.path == path && entry.bytes == bytes.len() && entry.sha256 == hash(bytes)
        })
}
pub(crate) fn captured_entry(domain: &str) -> Option<&'static Entry> {
    catalog().ok()?.get(domain)
}
pub(crate) fn captured_closure(selected: &[String]) -> Result<BTreeSet<String>, Diagnostic> {
    captured_closure_from(selected, catalog())
}
/// Test one package's declared catalog closure without allocating a second map.
pub(crate) fn admits_catalog_domain(selected: &[String], domain: &str) -> Result<bool, Diagnostic> {
    if selected.is_empty() {
        return Ok(false);
    }
    let entries = catalog().map_err(|detail| {
        d::path(
            "E_STANDARD_LIBRARY",
            "standard library",
            Path::new("<compiled standard catalog>"),
            detail,
            None,
            None,
        )
    })?;
    let mut visited = [false; MAX_MODULES];
    fn visit(
        name: &str,
        target: &str,
        entries: &BTreeMap<String, Entry>,
        visited: &mut [bool; MAX_MODULES],
    ) -> bool {
        let Some((index, (_, entry))) = entries
            .iter()
            .enumerate()
            .find(|(_, (domain, _))| domain.as_str() == name)
        else {
            return false;
        };
        if visited[index] {
            return false;
        }
        visited[index] = true;
        name == target
            || entry
                .dependencies
                .iter()
                .any(|dependency| visit(dependency, target, entries, visited))
    }
    Ok(selected
        .iter()
        .any(|name| visit(name, domain, entries, &mut visited)))
}
fn captured_closure_from(
    selected: &[String],
    entries: Result<&BTreeMap<String, Entry>, &str>,
) -> Result<BTreeSet<String>, Diagnostic> {
    let failure = |detail: &str| {
        d::path(
            "E_STANDARD_LIBRARY",
            "standard library",
            Path::new("<captured standard catalog>"),
            detail,
            None,
            None,
        )
    };
    let catalog = entries.map_err(failure)?;
    let mut result = BTreeSet::new();
    let mut pending = selected.to_vec();
    while let Some(domain) = pending.pop() {
        if result.insert(domain.clone()) {
            let entry = catalog.get(&domain).ok_or_else(|| {
                failure("The captured admission names an unknown Standard module.")
            })?;
            pending.extend(entry.dependencies.iter().cloned());
        }
    }
    Ok(result)
}

impl StandardContext {
    /// Capture selection once. Validation and I/O wait until a library is used.
    pub fn capture() -> Self {
        let selected_root = match std::env::var_os("RAVA_STANDARD_LIBRARY") {
            Some(root) => Ok(PathBuf::from(root)),
            None => std::env::current_exe()
                .and_then(fs::canonicalize)
                .map_err(|e| e.to_string())
                .and_then(|executable| {
                    executable
                        .parent()
                        .and_then(Path::parent)
                        .map(|root| root.join("share/rava/stdlib"))
                        .ok_or_else(|| "compiler executable has no installation root".into())
                }),
        };
        Self {
            selected_root,
            profile: rava_core::LanguageProfile::V0_1,
            test_registration: false,
        }
    }
    /// An embedding host's explicit root never consults process environment.
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        Self {
            selected_root: Ok(root.into()),
            profile: rava_core::LanguageProfile::V0_1,
            test_registration: false,
        }
    }
    /// The same selection checked under `profile`. A package's manifest
    /// selects its language; a context is 0.0.1 unless its embedding selects
    /// another, and the CLI and the editor check a file without a manifest as
    /// `LanguageProfile::CURRENT`.
    pub fn with_profile(mut self, profile: rava_core::LanguageProfile) -> Self {
        self.profile = profile;
        self
    }
    pub fn profile(&self) -> rava_core::LanguageProfile {
        self.profile
    }
    /// The same selection with the I/O test registration's operations
    /// (`_rava_test_memory_reader`, `_rava_test_memory_pipe` and
    /// `_rava_test_revoke_memory_adapters`) callable from the compiled
    /// modules. Only embedding tests enable it; the CLI and manifests never
    /// do (Design 112, increment 5).
    pub fn with_test_registration(mut self) -> Self {
        self.test_registration = true;
        self
    }
    pub fn test_registration(&self) -> bool {
        self.test_registration
    }
    pub fn selected_root(&self) -> Option<&Path> {
        self.selected_root.as_ref().ok().map(PathBuf::as_path)
    }
    fn diagnostic(&self, detail: impl AsRef<str>, at: Option<Span>) -> Diagnostic {
        let root = self
            .selected_root()
            .unwrap_or_else(|| Path::new("<standard library>"));
        d::path(
            "E_STANDARD_LIBRARY",
            "standard library",
            root,
            detail.as_ref(),
            at,
            None,
        )
    }
    pub fn identity(&self) -> Value {
        json!({"bundle_digest":rava_stdlib::BUNDLE_DIGEST,"unicode_profile":rava_stdlib::UNICODE_VERSION,"bridge_digest":rava_stdlib::BRIDGE_DIGEST})
    }
    /// Locate installation sources, including aliases to the same file object.
    /// Unrelated project documents do not require a working library installation.
    pub fn source_for_path(&self, path: &Path) -> Result<Option<Arc<SourceSnapshot>>, Diagnostic> {
        let Some(selected) = self.selected_root().filter(|p| p.is_absolute()) else {
            return Ok(None);
        };
        let canonical_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let root = match fs::canonicalize(selected) {
            Ok(root) => root,
            Err(error) if path.starts_with(selected) => {
                return Err(self.diagnostic(
                    format!("The standard-library directory cannot be inspected: {error}"),
                    None,
                ));
            }
            Err(_) => return Ok(None),
        };
        let requested_metadata = fs::metadata(path).ok();
        for entry in catalog()
            .map_err(|error| self.diagnostic(error, None))?
            .values()
        {
            let candidate = root.join(&entry.path);
            let candidate_canonical =
                fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
            #[cfg(unix)]
            let alias = {
                use std::os::unix::fs::MetadataExt;
                requested_metadata
                    .as_ref()
                    .zip(fs::metadata(&candidate).ok())
                    .is_some_and(|(left, right)| {
                        (left.dev(), left.ino()) == (right.dev(), right.ino())
                    })
            };
            #[cfg(not(unix))]
            let alias = false;
            if canonical_path == candidate_canonical || path == candidate || alias {
                let library = self.load(std::slice::from_ref(&entry.domain), None)?;
                return Ok(Some(library.modules[&entry.domain].source.clone()));
            }
        }
        if canonical_path.starts_with(&root) || path.starts_with(selected) {
            return Err(self.diagnostic("This path belongs to the selected standard-library installation but is absent from its source catalog.", None));
        }
        Ok(None)
    }
    pub fn readonly_error(&self, path: &Path) -> Diagnostic {
        readonly_error(path)
    }
    pub fn load(
        &self,
        selected: &[String],
        at: Option<Span>,
    ) -> Result<StandardLibrary, Diagnostic> {
        let requested = self
            .selected_root
            .as_ref()
            .map_err(|e| self.diagnostic(e, at))?;
        if requested.as_os_str().is_empty() || !requested.is_absolute() {
            return Err(self.diagnostic(
                "RAVA_STANDARD_LIBRARY must name an absolute nonempty standard-library directory.",
                at,
            ));
        }
        let root = fs::canonicalize(requested).map_err(|e| {
            self.diagnostic(
                format!("The selected standard-library directory cannot be opened: {e}"),
                at,
            )
        })?;
        let directory = rava_host::source_files::SourceDirectory::open(&root).map_err(|e| {
            self.diagnostic(
                format!("The selected standard-library directory cannot be pinned: {e}"),
                at,
            )
        })?;
        let mut bytes = Vec::new();
        directory
            .open_regular(Path::new("catalog.json"))
            .and_then(|f| f.take(MAX_CATALOG_BYTES as u64 + 1).read_to_end(&mut bytes))
            .map_err(|e| {
                self.diagnostic(
                    format!("The standard-library catalog cannot be read: {e}"),
                    at,
                )
            })?;
        if bytes.len() > MAX_CATALOG_BYTES
            || hash(&bytes) != rava_stdlib::BUNDLE_DIGEST
            || bytes != rava_stdlib::CATALOG_BYTES
        {
            return Err(self.diagnostic("The standard-library catalog does not match this compiler. Select the library shipped with this toolchain.", at));
        }
        let entries = catalog().map_err(|e| self.diagnostic(e, at))?;
        let mut closure = BTreeSet::new();
        let mut pending = selected.to_vec();
        while let Some(domain) = pending.pop() {
            let entry = entries.get(&domain).ok_or_else(|| {
                self.diagnostic(
                    format!("`{domain}` is absent from this compiler's standard catalog."),
                    at,
                )
            })?;
            if closure.insert(domain) {
                pending.extend(entry.dependencies.iter().cloned());
            }
        }
        let mut modules = BTreeMap::new();
        let mut store = SourceStore::default();
        for domain in closure {
            let entry = &entries[&domain];
            let path = root.join(&entry.path);
            let mut bytes = Vec::new();
            directory
                .open_regular(Path::new(&entry.path))
                .and_then(|f| f.take(entry.bytes as u64 + 1).read_to_end(&mut bytes))
                .map_err(|e| {
                    self.diagnostic(
                        format!("Standard module `{domain}` cannot be read: {e}"),
                        at,
                    )
                })?;
            if bytes.len() != entry.bytes || hash(&bytes) != entry.sha256 {
                return Err(self.diagnostic(format!("Standard module `{domain}` does not match the toolchain catalog. Restore the matching library installation."), at));
            }
            let source = store
                .add(
                    path.to_string_lossy(),
                    &bytes,
                    SourceLimit {
                        max_bytes: MAX_SOURCE_BYTES,
                    },
                )
                .map_err(|e| e.diagnostic(&path.to_string_lossy()))?;
            modules.insert(
                domain,
                StandardSource {
                    domain: entry.domain.clone(),
                    path: entry.path.clone(),
                    source_digest: entry.sha256.clone(),
                    dependencies: entry.dependencies.clone(),
                    source,
                },
            );
        }
        Ok(StandardLibrary { root, modules })
    }
}

pub fn readonly_error(path: &Path) -> Diagnostic {
    d::path(
        "E_IO",
        "standard library",
        path,
        "Installed standard-library sources are read-only. Edit the owning toolchain checkout and rebuild its verified bundle.",
        None,
        None,
    )
}

#[cfg(test)]
mod captured_diagnostic_tests {
    use super::*;
    use rava_source::diagnostic::{FactValue, Reason};
    #[test]
    fn captured_catalog_failures_keep_the_existing_standard_library_reason_and_facts() {
        let unknown = captured_closure(&["Rava.UnknownModule".into()]).unwrap_err();
        let corrupt =
            captured_closure_from(&[], Err("compiled catalog identity differs")).unwrap_err();
        for error in [unknown, corrupt] {
            assert_eq!(error.code, "E_STANDARD_LIBRARY");
            let explanation = error.explanation.unwrap();
            explanation.validate().unwrap();
            assert_eq!(explanation.reason, Reason::ModulePath);
            assert!(explanation.facts.iter().any(|fact| matches!(&fact.value, FactValue::Source { name, .. } if name == "<captured standard catalog>")));
            assert!(error.labels.is_empty());
        }
        assert!(
            captured_closure(&["Rava.Arguments".into()])
                .unwrap()
                .contains("Rava.Arguments")
        );
    }
}
