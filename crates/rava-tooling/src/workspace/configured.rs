//! Locked host authority and admitted immutable Application previews.
use super::*;
use rava_compiler::package::{HostSession, local::SourceRole};
use std::{
    mem::{align_of, size_of},
    sync::{Mutex, MutexGuard, Weak},
};

/// The configured editor registry, which holds the retained metadata above.
const MAX_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

pub(super) struct Configured {
    path: PathBuf,
    row: Option<String>,
    session: Arc<HostSession>,
    baselines: Vec<Baseline>,
    bytes: usize,
}
struct Baseline {
    manifest: PathBuf,
    package: Arc<Package>,
}
struct Owner<T> {
    value: Weak<T>,
    bytes: usize,
}
#[derive(Default)]
pub(crate) struct Registry {
    states: Vec<Owner<Configured>>,
    sessions: Vec<Owner<HostSession>>,
    packages: Vec<Owner<Package>>,
    analyses: Vec<Weak<Analysis>>,
}
impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfiguredInputs")
            .field("packages", &self.packages.len())
            .field("analyses", &self.analyses.len())
            .finish()
    }
}
pub(crate) type Shared = Arc<Mutex<Registry>>;

fn limit(observed: usize) -> WorkspaceError {
    WorkspaceError::limit("configured editor metadata bytes", MAX_BYTES, observed)
}
fn admit(observed: usize) -> Result<usize, WorkspaceError> {
    if observed > MAX_BYTES {
        Err(limit(observed))
    } else {
        Ok(observed)
    }
}
pub(super) fn admit_analysis(observed: usize) -> Result<(), WorkspaceError> {
    admit(observed).map(|_| ())
}
fn require(input: &Path, detail: &str) -> WorkspaceError {
    WorkspaceError::requirement(
        Reason::WorkspaceState,
        &input.to_string_lossy(),
        "select configured editor inputs",
        detail,
    )
}
pub(super) fn lock(shared: &Shared) -> Result<MutexGuard<'_, Registry>, WorkspaceError> {
    shared.lock().map_err(|_| {
        require(
            Path::new("toolchain"),
            "Refresh the configured editor session after an interrupted metadata operation.",
        )
    })
}
fn rows<T>(values: &Vec<T>) -> usize {
    values.capacity().saturating_mul(size_of::<T>())
}
fn owner_sum<T>(values: &[Owner<T>]) -> usize {
    values
        .iter()
        .filter(|entry| entry.value.strong_count() != 0)
        .map(|entry| entry.bytes)
        .sum()
}
impl Registry {
    pub(super) fn used(&mut self) -> usize {
        self.states.retain(|entry| entry.value.strong_count() != 0);
        self.sessions
            .retain(|entry| entry.value.strong_count() != 0);
        self.packages
            .retain(|entry| entry.value.strong_count() != 0);
        self.analyses.retain(|entry| entry.strong_count() != 0);
        size_of::<Mutex<Self>>()
            + 2 * size_of::<usize>()
            + rows(&self.states)
            + rows(&self.sessions)
            + rows(&self.packages)
            + rows(&self.analyses)
            + owner_sum(&self.states)
            + owner_sum(&self.sessions)
            + owner_sum(&self.packages)
            + self
                .analyses
                .iter()
                .filter_map(Weak::upgrade)
                .map(|analysis| analysis_bytes(&analysis))
                .sum::<usize>()
    }
    fn session(&mut self, value: &Arc<HostSession>, extra: usize) -> Result<(), WorkspaceError> {
        let bytes = value.metadata_bytes() + 2 * size_of::<usize>();
        let used = self.used();
        retain_owner(&mut self.sessions, value, bytes, used, extra)
    }
    fn package(&mut self, value: &Arc<Package>, extra: usize) -> Result<(), WorkspaceError> {
        let bytes = value.metadata_bytes() + size_of::<Package>() + 2 * size_of::<usize>();
        let used = self.used();
        retain_owner(&mut self.packages, value, bytes, used, extra)
    }
    fn state(&mut self, value: &Arc<Configured>, extra: usize) -> Result<(), WorkspaceError> {
        let used = self.used();
        retain_owner(&mut self.states, value, value.bytes, used, extra)
    }
    pub(super) fn analysis(&mut self, value: &Arc<Analysis>) -> Result<(), WorkspaceError> {
        if self
            .analyses
            .iter()
            .any(|entry| entry.as_ptr() == Arc::as_ptr(value))
        {
            return Ok(());
        }
        let used = self.used().saturating_add(analysis_bytes(value));
        grow(&mut self.analyses, used)?;
        self.analyses.push(Arc::downgrade(value));
        Ok(())
    }
    pub(super) fn prepare_analysis(&mut self, value: &Analysis) -> Result<(), WorkspaceError> {
        let used = self.used().saturating_add(analysis_bytes(value));
        grow(&mut self.analyses, used)
    }
}
fn grow<T>(values: &mut Vec<T>, baseline: usize) -> Result<(), WorkspaceError> {
    if values.len() == values.capacity() {
        let old = rows(values);
        admit(baseline.saturating_add(old).saturating_add(size_of::<T>()))?;
        values
            .try_reserve_exact(1)
            .map_err(|_| limit(MAX_BYTES + 1))?;
        admit(baseline.saturating_add(rows(values).saturating_sub(old)))?;
    } else {
        admit(baseline)?;
    }
    Ok(())
}
fn retain_owner<T>(
    values: &mut Vec<Owner<T>>,
    value: &Arc<T>,
    bytes: usize,
    used: usize,
    extra: usize,
) -> Result<(), WorkspaceError> {
    if values
        .iter()
        .any(|entry| entry.value.as_ptr() == Arc::as_ptr(value))
    {
        return Ok(());
    }
    grow(values, used.saturating_add(extra).saturating_add(bytes))?;
    values.push(Owner {
        value: Arc::downgrade(value),
        bytes,
    });
    Ok(())
}
fn analysis_bytes(value: &Analysis) -> usize {
    value
        .ownership_bytes
        .saturating_sub(value.configured_external)
        .saturating_sub(value.package().map_or(0, Package::metadata_bytes))
        .saturating_add(*value.checked_metadata_bytes.get().unwrap_or(&0))
        .saturating_add(*value.export_metadata_bytes.get().unwrap_or(&0))
}
fn vector<T>(count: usize, used: &mut usize) -> Result<Vec<T>, WorkspaceError> {
    *used = admit(used.saturating_add(count.saturating_mul(size_of::<T>())))?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| limit(MAX_BYTES + 1))?;
    *used = admit(
        used.saturating_add(
            values
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        ),
    )?;
    Ok(values)
}
fn path(value: &Path, used: &mut usize) -> Result<PathBuf, WorkspaceError> {
    let len = value.as_os_str().as_encoded_bytes().len();
    *used = admit(used.saturating_add(len))?;
    let mut result = PathBuf::new();
    result
        .try_reserve_exact(len)
        .map_err(|_| limit(MAX_BYTES + 1))?;
    *used = admit(used.saturating_add(result.capacity().saturating_sub(len)))?;
    result.push(value);
    Ok(result)
}

impl ToolingWorkspace {
    /// Refresh the selected host and every locked project atomically. Identical
    /// values deliberately re-read their complete original authority.
    pub fn set_toolchain(
        &mut self,
        selection: Option<&Path>,
        row: Option<&str>,
    ) -> Result<(), WorkspaceError> {
        let projects = self.selection.copy_for_configured()?;
        self.configure_selection(projects, selection, row, false)
    }
    /// Initialize project folders and configured host settings as one transaction.
    pub fn configure_projects(
        &mut self,
        roots: &[PathBuf],
        selection: Option<&Path>,
        row: Option<&str>,
    ) -> Result<(), WorkspaceError> {
        let projects = scope::Selection::capture(roots, self.live_selection_bytes())?;
        self.configure_selection(projects, selection, row, false)
    }
    pub fn toolchain_selection(&self) -> Option<(&Path, Option<&str>)> {
        self.configured
            .as_ref()
            .map(|state| (state.path.as_path(), state.row.as_deref()))
    }
    pub(super) fn configure_scope(
        &mut self,
        projects: scope::Selection,
    ) -> Result<(), WorkspaceError> {
        let state = self.configured.as_ref().expect("configured scope").clone();
        self.configure_selection(projects, Some(&state.path), state.row.as_deref(), true)
    }
    fn registry(&mut self) -> Result<Shared, WorkspaceError> {
        if let Some(shared) = &self.configured_registry {
            return Ok(shared.clone());
        }
        admit(
            self.live_selection_bytes()
                .saturating_add(size_of::<Mutex<Registry>>() + 2 * size_of::<usize>()),
        )?;
        let shared = Arc::new(Mutex::new(Registry::default()));
        self.configured_registry = Some(shared.clone());
        Ok(shared)
    }
    fn configure_selection(
        &mut self,
        projects: scope::Selection,
        selection: Option<&Path>,
        row: Option<&str>,
        reuse: bool,
    ) -> Result<(), WorkspaceError> {
        let Some(selection) = selection else {
            if row.is_some() {
                return Err(require(
                    Path::new("configuration"),
                    "Select an explicit toolchain record alongside the configuration name.",
                ));
            }
            self.publish_selection(projects)?;
            self.configured = None;
            return Ok(());
        };
        if !selection.is_absolute()
            || selection.as_os_str().as_encoded_bytes().len() > MAX_PROJECT_PATH_BYTES
        {
            return Err(require(
                selection,
                "The toolchain selection is one bounded absolute local path.",
            ));
        }
        if row.is_some_and(|name| name.is_empty() || name.len() > 4096) {
            return Err(require(
                selection,
                "The manifest configuration name must be nonempty and fit 4096 bytes.",
            ));
        }
        let shared = self.registry()?;
        let mut registry = lock(&shared)?;
        let external = self.live_selection_bytes().saturating_add(projects.bytes());
        let mut own = size_of::<Configured>() + 2 * size_of::<usize>() + size_of::<[usize; 8]>();
        admit(registry.used().saturating_add(external).saturating_add(own))?;
        let mut staged = registry.used().saturating_add(external).saturating_add(own);
        let selected_path = path(selection, &mut staged)?;
        own += selected_path.capacity();
        let selected_row = if let Some(row) = row {
            admit(staged.saturating_add(row.len()))?;
            let mut value = String::new();
            value
                .try_reserve_exact(row.len())
                .map_err(|_| limit(MAX_BYTES + 1))?;
            admit(staged.saturating_add(value.capacity()))?;
            value.push_str(row);
            own += value.capacity();
            Some(value)
        } else {
            None
        };
        let session = if reuse {
            self.configured
                .as_ref()
                .expect("scope reuses selected session")
                .session
                .clone()
        } else {
            let value = HostSession::open(
                selection,
                registry.used().saturating_add(external).saturating_add(own),
            )
            .map_err(WorkspaceError::single)?;
            admit(
                registry
                    .used()
                    .saturating_add(external)
                    .saturating_add(own)
                    .saturating_add(value.metadata_bytes())
                    .saturating_add(2 * size_of::<usize>()),
            )?;
            Arc::new(value)
        };
        registry.session(&session, external + own)?;
        let mut baseline_rows = registry.used().saturating_add(external).saturating_add(own);
        let mut baselines = vector::<Baseline>(projects.roots.len(), &mut baseline_rows)?;
        own += rows(&baselines);
        for root in &projects.roots {
            let path_bytes = root.path.as_os_str().as_encoded_bytes().len() + 10;
            admit(registry.used().saturating_add(external + own + path_bytes))?;
            let manifest = scope::manifest_path(&root.path)?;
            own += manifest.capacity();
            let existing = reuse
                .then(|| {
                    self.configured
                        .as_ref()
                        .unwrap()
                        .baselines
                        .iter()
                        .find(|old| old.manifest == manifest)
                })
                .flatten();
            let package = if let Some(old) = existing {
                old.package.clone()
            } else {
                let retained = registry
                    .used()
                    .saturating_add(external + own)
                    .checked_sub(session.metadata_bytes())
                    .expect("registry retains exact session");
                let package = session
                    .load_editor_baseline(
                        &manifest,
                        selected_row.as_deref(),
                        &self.standard_context,
                        retained,
                    )
                    .map_err(|error| WorkspaceError::new(error.diagnostics, error.sources))?;
                admit(registry.used().saturating_add(
                    external
                        + own
                        + package.metadata_bytes()
                        + size_of::<Package>()
                        + 2 * size_of::<usize>(),
                ))?;
                Arc::new(package)
            };
            registry.package(&package, external + own)?;
            baselines.push(Baseline { manifest, package });
        }
        own -= size_of::<[usize; 8]>();
        let state = Arc::new(Configured {
            path: selected_path,
            row: selected_row,
            session,
            baselines,
            bytes: own,
        });
        registry.state(&state, external)?;
        self.publish_selection(projects)?;
        self.configured = Some(state);
        Ok(())
    }
    pub(super) fn configured_package(
        &mut self,
        manifest: &Path,
    ) -> Result<Arc<Package>, PackageError> {
        let state = self
            .configured
            .as_ref()
            .expect("configured workspace")
            .clone();
        let shared = self
            .configured_registry
            .as_ref()
            .expect("retained registry")
            .clone();
        let failed = |error: WorkspaceError| PackageError {
            diagnostics: error.diagnostics,
            sources: error.sources,
        };
        let baseline = state
            .baselines
            .iter()
            .find(|row| row.manifest == manifest)
            .ok_or_else(|| {
                failed(require(
                    manifest,
                    "Refresh the selected projects before analyzing a new configured manifest.",
                ))
            })?;
        let mut registry = lock(&shared).map_err(failed)?;
        let mut used = registry.used().saturating_add(self.live_selection_bytes());
        state
            .session
            .revalidate(
                used.checked_sub(state.session.metadata_bytes())
                    .expect("session retained"),
            )
            .map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: vec![baseline.package.manifest_source.clone()],
            })?;
        let graph = baseline.package.resolved_sources().expect("locked graph");
        let source_count = graph.sources().len() + graph.discovery().nodes().len();
        let mut overlays =
            vector::<Arc<SourceSnapshot>>(source_count, &mut used).map_err(failed)?;
        for document in self.documents.values() {
            if let Some(source) = graph
                .sources()
                .iter()
                .find(|source| source.snapshot().name() == document.source.name())
            {
                if source.role() == SourceRole::Application {
                    overlays.push(document.source.clone());
                } else if source.snapshot().text() != document.source.text() {
                    return Err(PackageError { diagnostics: vec![require(Path::new(document.source.name()), "Dependency and Standard edits require explicit refresh of saved configured inputs.").diagnostics.remove(0)], sources: vec![source.snapshot().clone(), document.source.clone()] });
                }
            } else if let Some(node) = graph
                .discovery()
                .nodes()
                .iter()
                .find(|node| node.manifest_source().name() == document.source.name())
                && node.manifest_source().text() != document.source.text()
            {
                return Err(PackageError { diagnostics: require(Path::new(document.source.name()), "Save the manifest and explicitly refresh its matching configured lock before analyzing its new selection.").diagnostics, sources: vec![Arc::new(node.manifest_source().clone()), document.source.clone()] });
            } else {
                // Ordinary routing recognizes physical aliases. A configured
                // overlay must still name the exact retained original, so a
                // known alias cannot silently fall through as an unrelated file.
                let input = Path::new(document.source.name());
                let input_bytes = input.as_os_str().as_encoded_bytes().len();
                if input_bytes > MAX_PROJECT_PATH_BYTES {
                    return Err(failed(WorkspaceError::limit(
                        "configured source path bytes",
                        MAX_PROJECT_PATH_BYTES,
                        input_bytes,
                    )));
                }
                admit(used.saturating_add(size_of::<PathBuf>() + 2 * MAX_PROJECT_PATH_BYTES))
                    .map_err(failed)?;
                let physical = rava_compiler::package::editor_path(input);
                admit(used.saturating_add(size_of::<PathBuf>() + physical.capacity()))
                    .map_err(failed)?;
                if physical == input {
                    continue;
                }
                if let Some(original) = graph
                    .sources()
                    .iter()
                    .find(|source| Path::new(source.snapshot().name()) == physical)
                {
                    return Err(alias_refusal(original.snapshot().clone(), document));
                }
                if let Some(original) = graph
                    .discovery()
                    .nodes()
                    .iter()
                    .find(|node| Path::new(node.manifest_source().name()) == physical)
                {
                    admit(
                        used.saturating_add(size_of::<SourceSnapshot>() + 2 * size_of::<usize>()),
                    )
                    .map_err(failed)?;
                    return Err(alias_refusal(
                        Arc::new(original.manifest_source().clone()),
                        document,
                    ));
                }
            }
        }
        let retained = used
            .checked_sub(baseline.package.metadata_bytes())
            .expect("baseline retained");
        let package = baseline
            .package
            .preview_configuration(&overlays, retained)?;
        admit(used.saturating_add(
            package.metadata_bytes() + size_of::<Package>() + 2 * size_of::<usize>(),
        ))
        .map_err(failed)?;
        let value = Arc::new(package);
        registry
            .package(&value, self.live_selection_bytes() + rows(&overlays))
            .map_err(failed)?;
        Ok(value)
    }
    pub(super) fn analyze_configured(
        &mut self,
        uri: &str,
    ) -> Result<Arc<Analysis>, WorkspaceError> {
        let manifest = self.selected_manifest(uri)?.ok_or_else(|| {
            WorkspaceError::requirement(
                Reason::WorkspaceState,
                uri,
                "analyze configured sources",
                "Select this source's locked manifest project before configured analysis.",
            )
        })?;
        let loaded = self.load_editor_package(&manifest);
        match &loaded {
            Ok(package) => self.validate_selected_package(package, uri)?,
            Err(error) => {
                return Err(WorkspaceError::new(
                    error.diagnostics.clone(),
                    error.sources.clone(),
                ));
            }
        }
        self.analyze_package(uri, loaded)
    }
    pub(super) fn configured_syntax_error(&mut self, mut error: PackageError) -> PackageError {
        for document in self
            .documents
            .values()
            .filter(|document| document.uri.ends_with(".rava"))
        {
            let parsed = rava_syntax::parse_recovering(&document.source);
            error.diagnostics.extend(parsed.diagnostics);
            error.sources.push(document.source.clone());
        }
        error
    }
}

fn alias_refusal(original: Arc<SourceSnapshot>, document: &Document) -> PackageError {
    let mut error = require(
        Path::new(document.source.name()),
        "Open this configured source by its exact retained original file name before editing or analyzing it.",
    );
    let diagnostic = &mut error.diagnostics[0];
    diagnostic.labels.push(rava_source::Label {
        span: document.source.span(0..0).expect("document start"),
        primary: true,
        message: "This source name aliases a retained configured original.".into(),
    });
    diagnostic.labels.push(rava_source::Label {
        span: original.span(0..0).expect("original start"),
        primary: false,
        message: original.name().into(),
    });
    PackageError {
        diagnostics: error.diagnostics,
        sources: vec![original, document.source.clone()],
    }
}

fn tree<K, V>(count: usize) -> usize {
    let alignment = align_of::<K>()
        .max(align_of::<V>())
        .max(align_of::<usize>());
    let node = 13 * size_of::<usize>() + 4 + 11 * (size_of::<K>() + size_of::<V>()) + 6 * alignment;
    (1 + count.saturating_sub(1) / 5).saturating_mul(node)
}
pub(super) fn analysis_controls(package: &Package, live: usize) -> Result<usize, WorkspaceError> {
    let count = package.modules.len();
    let graph = package.resolved_sources().expect("configured graph");
    let source_count = graph.sources().len() + graph.discovery().nodes().len();
    let mut used = admit(live.saturating_add(size_of::<Analysis>() + 2 * size_of::<usize>()))?;
    let before = live;
    used = admit(used.saturating_add(
        tree::<String, ModuleOrigin>(count)
            + tree::<String, String>(count)
            + tree::<String, Arc<rava_syntax::Module>>(count)
            + tree::<String, Arc<SourceSnapshot>>(source_count)
            + tree::<String, String>(source_count)
            + tree::<String, Vec<Value>>(source_count),
    ))?;
    for source in graph
        .discovery()
        .nodes()
        .iter()
        .map(|node| node.manifest_source())
        .chain(
            graph
                .sources()
                .iter()
                .map(|source| source.snapshot().as_ref()),
        )
    {
        // A local file URI can percent-encode every pathname byte. The route,
        // hash and diagnostic maps each retain their own key and Arc control.
        used = admit(used.saturating_add(3 * (source.name().len() * 3 + 16) + 64))?;
    }
    // Manifest snapshots share their immutable byte/line/name bodies; this
    // analysis owns one new Arc header and inline snapshot for each original.
    used = admit(used.saturating_add(
        graph.discovery().nodes().len() * (size_of::<SourceSnapshot>() + 2 * size_of::<usize>()),
    ))?;
    for unit in package.modules.values() {
        let uri = unit.source.name().len() * 3 + 16;
        used = admit(used.saturating_add(uri * 3 + unit.domain.len()))?;
        let syntax =
            rava_compiler::editor::syntax_metadata_bytes(&unit.ast, &unit.source, MAX_BYTES - used)
                .map_err(WorkspaceError::single)?;
        used = admit(used.saturating_add(syntax))?;
        let origin = match unit.origin() {
            ModuleOrigin::Resolved => 0,
            ModuleOrigin::Project {
                domain,
                project_root,
            } => domain.len() + project_root.capacity(),
            ModuleOrigin::Standard {
                bundle_digest,
                domain,
                source_digest,
            } => bundle_digest.len() + domain.len() + source_digest.len(),
        };
        used = admit(used.saturating_add(origin))?;
    }
    Ok(used - before)
}

#[cfg(test)]
mod tests;
