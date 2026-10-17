//! Session selection is independent of opened documents and navigation.
use super::*;
use std::mem::size_of;

pub const MAX_PROJECT_ROOTS: usize = 32;
pub const MAX_PROJECT_PATH_BYTES: usize = 16_384;
const MAX_SELECTION_BYTES: usize = 1024 * 1024;
const MEMBERSHIP_PATH_SCRATCH: usize = size_of::<PathBuf>() + MAX_PROJECT_PATH_BYTES;

#[derive(Clone, Debug)]
pub(super) struct SelectedRoot {
    pub path: PathBuf,
    pub observed_manifest: bool,
    /// A project found above an opened document inside a selected folder, kept
    /// while a selected folder contains it.
    pub found: bool,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Selection {
    pub roots: Vec<SelectedRoot>,
    pub(super) authority: Vec<Arc<str>>,
}

fn limit(name: &str, maximum: usize, observed: usize) -> WorkspaceError {
    WorkspaceError::limit(name, maximum, observed)
}
fn admit_selection(observed: usize, maximum: usize) -> Result<(), WorkspaceError> {
    if observed > maximum {
        return Err(limit("project selection bytes", maximum, observed));
    }
    Ok(())
}
fn copy_path(path: &Path) -> Result<PathBuf, WorkspaceError> {
    let mut result = PathBuf::new();
    result
        .try_reserve_exact(path.as_os_str().as_encoded_bytes().len())
        .map_err(|_| {
            limit(
                "project selection allocation",
                MAX_SELECTION_BYTES,
                path.as_os_str().as_encoded_bytes().len(),
            )
        })?;
    result.push(path);
    Ok(result)
}
pub(super) fn manifest_path(path: &Path) -> Result<PathBuf, WorkspaceError> {
    let bytes = path.as_os_str().as_encoded_bytes().len().saturating_add(10);
    let mut result = PathBuf::new();
    result
        .try_reserve_exact(bytes)
        .map_err(|_| limit("project selection allocation", MAX_SELECTION_BYTES, bytes))?;
    result.push(path);
    result.push("rava.toml");
    Ok(result)
}
fn require(path: &Path, detail: &str) -> WorkspaceError {
    WorkspaceError::requirement(
        Reason::WorkspaceState,
        &path.to_string_lossy(),
        "select this editor project",
        detail,
    )
}
fn canonical(path: &Path) -> Result<PathBuf, WorkspaceError> {
    let bytes = path.as_os_str().as_encoded_bytes().len();
    if bytes > MAX_PROJECT_PATH_BYTES {
        return Err(limit(
            "project directory path bytes",
            MAX_PROJECT_PATH_BYTES,
            bytes,
        ));
    }
    if !path.is_absolute() {
        return Err(require(path, "Select an absolute local project directory."));
    }
    let canonical = path.canonicalize().map_err(|error| {
        require(
            path,
            &format!("The project directory must be accessible: {error}"),
        )
    })?;
    let bytes = canonical.as_os_str().as_encoded_bytes().len();
    if bytes > MAX_PROJECT_PATH_BYTES {
        return Err(limit(
            "project directory path bytes",
            MAX_PROJECT_PATH_BYTES,
            bytes,
        ));
    }
    if !canonical.is_dir() {
        return Err(require(
            path,
            "Select a directory containing the project's rava.toml or standalone Rava sources.",
        ));
    }
    Ok(canonical)
}
impl Selection {
    pub(super) fn copy_for_configured(&self) -> Result<Self, WorkspaceError> {
        let mut result = self.copy_for_update(0, 0, 0)?;
        result.authority.clear();
        Ok(result)
    }
    pub(super) fn bytes(&self) -> usize {
        (size_of::<Self>() + 2 * size_of::<usize>())
            .saturating_add(
                self.roots
                    .capacity()
                    .saturating_mul(size_of::<SelectedRoot>()),
            )
            .saturating_add(
                self.roots
                    .iter()
                    .map(|root| root.path.capacity())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.authority
                    .capacity()
                    .saturating_mul(size_of::<Arc<str>>()),
            )
            .saturating_add(
                self.authority
                    .iter()
                    .map(|uri| uri.len() + 2 * size_of::<usize>() + 7)
                    .sum::<usize>(),
            )
    }
    pub(super) fn capture(paths: &[PathBuf], live_bytes: usize) -> Result<Self, WorkspaceError> {
        if paths.len() > MAX_PROJECT_ROOTS {
            return Err(limit(
                "selected project directories",
                MAX_PROJECT_ROOTS,
                paths.len(),
            ));
        }
        let mut retained = (size_of::<Self>() + 2 * size_of::<usize>())
            .saturating_add(paths.len().saturating_mul(size_of::<SelectedRoot>()));
        admit_selection(live_bytes.saturating_add(retained), MAX_SELECTION_BYTES)?;
        let mut roots = Vec::new();
        roots.try_reserve_exact(paths.len()).map_err(|_| {
            limit(
                "project selection allocation",
                MAX_SELECTION_BYTES,
                retained,
            )
        })?;
        for path in paths {
            admit_selection(
                live_bytes
                    .saturating_add(retained)
                    .saturating_add(2 * MAX_PROJECT_PATH_BYTES + 10),
                MAX_SELECTION_BYTES,
            )?;
            let path = canonical(path)?;
            if roots.iter().any(|root: &SelectedRoot| root.path == path) {
                continue;
            }
            retained = retained.saturating_add(path.capacity());
            admit_selection(live_bytes.saturating_add(retained), MAX_SELECTION_BYTES)?;
            let observed_manifest = manifest_path(&path)?.exists();
            roots.push(SelectedRoot {
                path,
                observed_manifest,
                found: false,
            });
        }
        roots.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(Self {
            roots,
            authority: Vec::new(),
        })
    }
    fn copy_peak(&self, extra_records: usize, extra_payload: usize, scratch: usize) -> usize {
        let copied = (size_of::<Self>() + 2 * size_of::<usize>())
            .saturating_add(self.roots.len().saturating_mul(size_of::<SelectedRoot>()))
            .saturating_add(
                self.roots
                    .iter()
                    .map(|root| root.path.as_os_str().as_encoded_bytes().len())
                    .sum::<usize>(),
            )
            .saturating_add(
                (self.authority.len().saturating_add(extra_records))
                    .saturating_mul(size_of::<Arc<str>>()),
            )
            // Existing Arc payloads remain shared between the two snapshots.
            .saturating_add(extra_payload);
        self.bytes().saturating_add(copied).saturating_add(scratch)
    }
    fn copy_for_update(
        &self,
        extra_records: usize,
        extra_payload: usize,
        scratch: usize,
    ) -> Result<Self, WorkspaceError> {
        let observed = self.copy_peak(extra_records, extra_payload, scratch);
        admit_selection(observed, MAX_SELECTION_BYTES)?;
        let mut roots = Vec::new();
        roots.try_reserve_exact(self.roots.len()).map_err(|_| {
            limit(
                "project selection allocation",
                MAX_SELECTION_BYTES,
                observed,
            )
        })?;
        for root in &self.roots {
            roots.push(SelectedRoot {
                path: copy_path(&root.path)?,
                observed_manifest: root.observed_manifest,
                found: root.found,
            });
        }
        let mut authority = Vec::new();
        authority
            .try_reserve_exact(self.authority.len().saturating_add(extra_records))
            .map_err(|_| {
                limit(
                    "project selection allocation",
                    MAX_SELECTION_BYTES,
                    observed,
                )
            })?;
        authority.extend(self.authority.iter().cloned());
        Ok(Self { roots, authority })
    }
}
impl ToolingWorkspace {
    pub(super) fn live_selection_bytes(&self) -> usize {
        self.selection
            .bytes()
            .saturating_add(self.selection_parent_bytes)
    }
    /// Replace selected projects atomically, retaining all open source buffers.
    pub fn set_project_roots(&mut self, paths: &[PathBuf]) -> Result<(), WorkspaceError> {
        let selection = Selection::capture(paths, self.live_selection_bytes())?;
        self.replace_selection(selection)
    }
    fn replace_selection(&mut self, selection: Selection) -> Result<(), WorkspaceError> {
        if self.configured.is_some() {
            return self.configure_scope(selection);
        }
        self.publish_selection(selection)
    }
    pub(super) fn publish_selection(
        &mut self,
        mut selection: Selection,
    ) -> Result<(), WorkspaceError> {
        let next = self
            .scope_revision
            .checked_add(1)
            .ok_or_else(|| limit("project scope revisions", usize::MAX, usize::MAX))?;
        for root in &mut selection.roots {
            root.observed_manifest |= self
                .selection
                .roots
                .iter()
                .any(|old| old.path == root.path && old.observed_manifest);
        }
        // URI payloads remain shared; old and new root paths and both vectors
        // coexist until this atomic replacement is published.
        let observed = self
            .live_selection_bytes()
            .saturating_add(selection.bytes())
            .saturating_add(
                self.selection
                    .authority
                    .len()
                    .saturating_mul(size_of::<Arc<str>>()),
            );
        admit_selection(observed, MAX_SELECTION_BYTES)?;
        selection
            .authority
            .try_reserve_exact(self.selection.authority.len())
            .map_err(|_| {
                limit(
                    "project selection allocation",
                    MAX_SELECTION_BYTES,
                    observed,
                )
            })?;
        selection
            .authority
            .extend(self.selection.authority.iter().cloned());
        self.selection = Arc::new(selection);
        self.scope_revision = next;
        self.cache.clear_analyses();
        Ok(())
    }
    pub fn selected_project_roots(&self) -> impl Iterator<Item = &Path> {
        self.selection
            .roots
            .iter()
            .filter(|root| !root.found)
            .map(|root| root.path.as_path())
    }
    /// A folder event is one transaction, including validation of removed paths.
    pub fn change_project_roots(
        &mut self,
        added: &[PathBuf],
        removed: &[PathBuf],
    ) -> Result<(), WorkspaceError> {
        let added = Selection::capture(added, self.live_selection_bytes())?;
        if removed.len() > MAX_PROJECT_ROOTS {
            return Err(limit(
                "removed project directories",
                MAX_PROJECT_ROOTS,
                removed.len(),
            ));
        }
        let live = self.live_selection_bytes().saturating_add(added.bytes());
        let mut removed_bytes = removed.len().saturating_mul(size_of::<PathBuf>());
        admit_selection(live.saturating_add(removed_bytes), MAX_SELECTION_BYTES)?;
        let mut removed_paths = Vec::new();
        removed_paths
            .try_reserve_exact(removed.len())
            .map_err(|_| {
                limit(
                    "project selection allocation",
                    MAX_SELECTION_BYTES,
                    removed.len().saturating_mul(size_of::<PathBuf>()),
                )
            })?;
        for path in removed {
            admit_selection(
                live.saturating_add(removed_bytes)
                    .saturating_add(MAX_PROJECT_PATH_BYTES),
                MAX_SELECTION_BYTES,
            )?;
            if path.as_os_str().as_encoded_bytes().len() > MAX_PROJECT_PATH_BYTES {
                return Err(limit(
                    "project directory path bytes",
                    MAX_PROJECT_PATH_BYTES,
                    path.as_os_str().as_encoded_bytes().len(),
                ));
            }
            // A deleted project directory can still be removed by its retained
            // canonical path. Existing aliases use the same canonical lookup.
            let path = if self.selection.roots.iter().any(|root| root.path == *path) {
                copy_path(path)?
            } else {
                canonical(path)?
            };
            removed_bytes = removed_bytes.saturating_add(path.capacity());
            admit_selection(live.saturating_add(removed_bytes), MAX_SELECTION_BYTES)?;
            removed_paths.push(path);
        }
        let mut roots = Vec::new();
        let capacity = self.selection.roots.len().saturating_add(added.roots.len());
        let copied_paths = self
            .selection
            .roots
            .iter()
            .filter(|root| !removed_paths.contains(&root.path))
            .map(|root| root.path.as_os_str().as_encoded_bytes().len())
            .sum::<usize>();
        admit_selection(
            live.saturating_add(removed_bytes)
                .saturating_add(capacity.saturating_mul(size_of::<SelectedRoot>()))
                .saturating_add(copied_paths),
            MAX_SELECTION_BYTES,
        )?;
        roots.try_reserve_exact(capacity).map_err(|_| {
            limit(
                "project selection allocation",
                MAX_SELECTION_BYTES,
                capacity.saturating_mul(size_of::<SelectedRoot>()),
            )
        })?;
        for root in self
            .selection
            .roots
            .iter()
            .filter(|root| !removed_paths.contains(&root.path))
        {
            roots.push(SelectedRoot {
                path: copy_path(&root.path)?,
                observed_manifest: root.observed_manifest,
                found: root.found,
            });
        }
        for root in added.roots {
            if !roots.iter().any(|old| old.path == root.path) {
                roots.push(root);
            }
        }
        drop(removed_paths);
        // A found project goes with the last selected folder containing it.
        let mut index = 0;
        while index < roots.len() {
            let root = &roots[index];
            if root.found
                && !roots
                    .iter()
                    .any(|folder| !folder.found && root.path.starts_with(&folder.path))
            {
                roots.remove(index);
            } else {
                index += 1;
            }
        }
        if roots.len() > MAX_PROJECT_ROOTS {
            return Err(limit(
                "selected project directories",
                MAX_PROJECT_ROOTS,
                roots.len(),
            ));
        }
        roots.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        self.replace_selection(Selection {
            roots,
            authority: Vec::new(),
        })
    }
}

impl ToolingWorkspace {
    pub(super) fn require_package_selection(
        &self,
        package: &Package,
    ) -> Result<(), WorkspaceError> {
        if package.resolved_sources().is_some() && self.selection.roots.is_empty() {
            return Err(require(
                &package.root,
                "Select this package's project directory before requesting resolved package analysis or edits.",
            ));
        }
        Ok(())
    }
    pub(super) fn load_editor_package(
        &mut self,
        manifest: &Path,
    ) -> Result<Arc<Package>, PackageError> {
        if self.configured.is_some() {
            return self
                .configured_package(manifest)
                .map_err(|error| self.configured_syntax_error(error));
        }
        let overlays = self
            .documents
            .values()
            .filter_map(|document| {
                path_from_uri(&document.uri).ok().map(|path| {
                    (
                        rava_compiler::package::editor_path(&path),
                        document.source.clone(),
                    )
                })
            })
            .collect::<BTreeMap<_, _>>();
        let context = self.standard_context.clone();
        Package::load_for_editor_with_parser_and_context(
            manifest,
            &overlays,
            &context,
            &mut |source| {
                let parsed = self.cache.parse(source);
                (parsed.source.clone(), parsed.syntax.clone())
            },
        )
        .map(Arc::new)
    }
    /// Capture selected candidates sequentially. Membership always comes from
    /// the checked physical sources; the selected directory supplies authority.
    pub(super) fn selected_manifest(
        &mut self,
        uri: &str,
    ) -> Result<Option<PathBuf>, WorkspaceError> {
        use rava_compiler::package::local::SourceRole;
        let path = rava_compiler::package::editor_path(&path_from_uri(uri)?);
        if self.selection.roots.is_empty() {
            if self.remembered_authority(uri) {
                return Err(require(
                    &path,
                    "Select this document's project again before requesting edits or project analysis.",
                ));
            }
            return Ok(self.manifest_for(uri));
        }
        let root_count = self.selection.roots.len();
        // Two routing vectors, each possible manifest path, and one root path
        // retained while a graph is captured. Capture may update authority, so
        // the same scratch is included in every Selection copy below.
        let routing_bytes = root_count
            .saturating_mul(2 * size_of::<PathBuf>())
            .saturating_add(
                self.selection
                    .roots
                    .iter()
                    .map(|root| {
                        root.path
                            .as_os_str()
                            .as_encoded_bytes()
                            .len()
                            .saturating_add(10)
                    })
                    .sum::<usize>(),
            )
            .saturating_add(2 * MAX_PROJECT_PATH_BYTES + 20)
            .saturating_add(MEMBERSHIP_PATH_SCRATCH);
        admit_selection(
            self.live_selection_bytes().saturating_add(routing_bytes),
            MAX_SELECTION_BYTES,
        )?;
        let mut application = Vec::new();
        let mut dependencies = Vec::new();
        for list in [&mut application, &mut dependencies] {
            list.try_reserve_exact(root_count)
                .map_err(|_| limit("project routing rows", MAX_PROJECT_ROOTS, root_count))?;
        }
        let mut failed = None;
        // A loaded project whose folder holds the document but whose sources do not list it.
        let mut unlisted = None;
        for index in 0..root_count {
            let root = copy_path(&self.selection.roots[index].path)?;
            let manifest = manifest_path(&root)?;
            if !self.selection.roots[index].observed_manifest && !manifest.exists() {
                continue;
            }
            self.observe_manifest(&root, routing_bytes)?;
            match self.load_editor_package(&manifest) {
                Ok(package) => {
                    let role = membership(&package, &path, &root)?;
                    self.remember_package_with_scratch(&package, routing_bytes)?;
                    match role {
                        Some(SourceRole::Application) => application.push(manifest),
                        Some(_) => dependencies.push(manifest),
                        None if path.starts_with(&root) && unlisted.is_none() => {
                            unlisted = Some(manifest)
                        }
                        None => {}
                    }
                }
                Err(_) => {
                    if failed.is_none() {
                        failed = Some(manifest);
                    }
                }
            }
        }
        if application.len() > 1 {
            return Err(self.ambiguous_selection(&path, &application, routing_bytes));
        }
        if let Some(manifest) = application.pop() {
            return Ok(Some(manifest));
        }
        if let Some(manifest) = failed {
            return match self.load_editor_package(&manifest) {
                Err(error) => Err(WorkspaceError::new(error.diagnostics, error.sources)),
                Ok(_) => Err(require(
                    &manifest,
                    "Project membership changed during analysis. Request analysis again on the current project.",
                )),
            };
        }
        if dependencies.len() > 1 {
            return Err(self.ambiguous_selection(&path, &dependencies, routing_bytes));
        }
        if let Some(manifest) = dependencies.pop() {
            return Ok(Some(manifest));
        }
        if let Some(manifest) = self.nearest_project(&path, routing_bytes)? {
            return Ok(Some(manifest));
        }
        // An unclaimed document is checked as a standalone file; one this session edited with
        // a project still cannot be edited until a project lists it again.
        if self.remembered_authority(uri)
            && let Some(manifest) = unlisted
        {
            return Err(require(
                &path,
                &format!(
                    "{} no longer lists this document. Add it to [modules] there before editing.",
                    manifest.display()
                ),
            ));
        }
        Ok(None)
    }
    /// The nearest `rava.toml` above `path` inside a selected folder, below the folder itself,
    /// whose project lists `path`. That project is kept as a found root. A manifest
    /// that does not load is reported when no nearer project lists the document.
    fn nearest_project(
        &mut self,
        path: &Path,
        scratch: usize,
    ) -> Result<Option<PathBuf>, WorkspaceError> {
        admit_selection(
            self.live_selection_bytes()
                .saturating_add(scratch)
                .saturating_add(3 * MAX_PROJECT_PATH_BYTES + 30),
            MAX_SELECTION_BYTES,
        )?;
        let Some(folder) = self
            .selection
            .roots
            .iter()
            .filter(|root| !root.found && path.starts_with(&root.path))
            .max_by_key(|root| root.path.as_os_str().len())
            .map(|root| copy_path(&root.path))
            .transpose()?
        else {
            return Ok(None);
        };
        let mut failed = None;
        let mut directory = path.parent();
        while let Some(current) = directory.filter(|current| *current != folder) {
            directory = current.parent();
            let manifest = manifest_path(current)?;
            if !manifest.exists() || self.selection.roots.iter().any(|root| root.path == current) {
                continue;
            }
            let package = match self.load_editor_package(&manifest) {
                Ok(package) => package,
                Err(_) => {
                    failed.get_or_insert(manifest);
                    continue;
                }
            };
            if membership(&package, path, current)?.is_none() {
                continue;
            }
            if self.selection.roots.len() >= MAX_PROJECT_ROOTS {
                return Err(limit(
                    "selected and found projects",
                    MAX_PROJECT_ROOTS,
                    self.selection.roots.len() + 1,
                ));
            }
            let root = copy_path(current)?;
            let mut selection = self.selection.copy_for_update(
                0,
                0,
                scratch
                    .saturating_add(self.selection_parent_bytes)
                    .saturating_add(size_of::<SelectedRoot>())
                    .saturating_add(root.capacity()),
            )?;
            selection.roots.try_reserve_exact(1).map_err(|_| {
                limit(
                    "project selection allocation",
                    MAX_SELECTION_BYTES,
                    size_of::<SelectedRoot>(),
                )
            })?;
            selection.roots.push(SelectedRoot {
                path: root,
                observed_manifest: true,
                found: true,
            });
            selection.roots.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            self.selection = Arc::new(selection);
            self.remember_package_with_scratch(&package, scratch)?;
            return Ok(Some(manifest));
        }
        match failed {
            Some(manifest) => match self.load_editor_package(&manifest) {
                Err(error) => Err(WorkspaceError::new(error.diagnostics, error.sources)),
                Ok(_) => Err(require(
                    &manifest,
                    "Project membership changed during analysis. Request analysis again on the current project.",
                )),
            },
            None => Ok(None),
        }
    }
    fn ambiguous_selection(
        &self,
        path: &Path,
        manifests: &[PathBuf],
        scratch: usize,
    ) -> WorkspaceError {
        use std::fmt::Write;
        const PREFIX: &str = "This document belongs to several selected projects: ";
        const SUFFIX: &str = ". Select the intended project explicitly.";
        // Lossy path rendering expands an invalid byte to at most three UTF-8
        // bytes. The completed detail then lives in the requirement and note.
        let detail_bytes = manifests
            .iter()
            .fold(PREFIX.len() + SUFFIX.len(), |bytes, manifest| {
                bytes
                    .saturating_add(
                        manifest
                            .as_os_str()
                            .as_encoded_bytes()
                            .len()
                            .saturating_mul(3),
                    )
                    .saturating_add(2)
            });
        let observed = self
            .live_selection_bytes()
            .saturating_add(scratch)
            .saturating_add(detail_bytes.saturating_mul(3))
            .saturating_add(path.as_os_str().as_encoded_bytes().len().saturating_mul(9));
        if let Err(error) = admit_selection(observed, MAX_SELECTION_BYTES) {
            return error;
        }
        let mut detail = String::new();
        if detail.try_reserve_exact(detail_bytes).is_err() {
            return limit(
                "project selection allocation",
                MAX_SELECTION_BYTES,
                observed,
            );
        }
        detail.push_str(PREFIX);
        for (index, manifest) in manifests.iter().enumerate() {
            if index != 0 {
                detail.push_str(", ");
            }
            write!(&mut detail, "{}", manifest.display()).expect("reserved String formatter");
        }
        detail.push_str(SUFFIX);
        require(path, &detail)
    }
    fn observe_manifest(&mut self, root: &Path, scratch: usize) -> Result<(), WorkspaceError> {
        if self
            .selection
            .roots
            .iter()
            .any(|entry| entry.path == root && !entry.observed_manifest)
        {
            let mut selection = self.selection.copy_for_update(
                0,
                0,
                scratch.saturating_add(self.selection_parent_bytes),
            )?;
            if let Some(entry) = selection.roots.iter_mut().find(|entry| entry.path == root) {
                entry.observed_manifest = true;
            }
            self.selection = Arc::new(selection);
        }
        Ok(())
    }
    fn remembered_authority(&self, uri: &str) -> bool {
        self.selection
            .authority
            .binary_search_by(|record| record.as_ref().cmp(uri))
            .is_ok()
    }
    pub(super) fn remember_package(&mut self, package: &Package) -> Result<(), WorkspaceError> {
        self.remember_package_with_scratch(package, 0)
    }
    fn remember_package_with_scratch(
        &mut self,
        package: &Package,
        scratch: usize,
    ) -> Result<(), WorkspaceError> {
        if self.selection.roots.is_empty() {
            return Ok(());
        }
        let scratch =
            scratch.saturating_add(self.documents.len().saturating_mul(size_of::<&str>()));
        admit_selection(
            self.live_selection_bytes().saturating_add(scratch),
            MAX_SELECTION_BYTES,
        )?;
        let mut additions = Vec::new();
        additions
            .try_reserve_exact(self.documents.len())
            .map_err(|_| {
                limit(
                    "editor authority records",
                    MAX_OPEN_DOCUMENTS,
                    self.documents.len(),
                )
            })?;
        let mut extra = 0usize;
        for document in self.documents.values() {
            admit_selection(
                self.live_selection_bytes()
                    .saturating_add(scratch)
                    .saturating_add(document.uri.len().saturating_mul(2))
                    .saturating_add(MAX_PROJECT_PATH_BYTES)
                    .saturating_add(MEMBERSHIP_PATH_SCRATCH),
                MAX_SELECTION_BYTES,
            )?;
            let path = rava_compiler::package::editor_path(&path_from_uri(&document.uri)?);
            if !self.remembered_authority(&document.uri)
                && membership(package, &path, &package.root)?.is_some()
            {
                extra = extra
                    .saturating_add(document.uri.len())
                    .saturating_add(2 * size_of::<usize>() + 7);
                additions.push(document.uri.as_str());
            }
        }
        if additions.is_empty() {
            return Ok(());
        }
        let mut selection = self.selection.copy_for_update(
            additions.len(),
            extra,
            scratch.saturating_add(self.selection_parent_bytes),
        )?;
        selection
            .authority
            .extend(additions.into_iter().map(Arc::<str>::from));
        selection.authority.sort_unstable();
        self.selection = Arc::new(selection);
        Ok(())
    }
    pub(super) fn forget_authority(&mut self, uri: &str) -> Result<(), WorkspaceError> {
        if let Ok(at) = self
            .selection
            .authority
            .binary_search_by(|record| record.as_ref().cmp(uri))
        {
            let mut selection =
                self.selection
                    .copy_for_update(0, 0, self.selection_parent_bytes)?;
            selection.authority.remove(at);
            self.selection = Arc::new(selection);
        }
        Ok(())
    }
    pub(super) fn validate_selected_package(
        &self,
        package: &Package,
        uri: &str,
    ) -> Result<(), WorkspaceError> {
        if self.selection.roots.is_empty() {
            return Ok(());
        }
        admit_selection(
            self.live_selection_bytes()
                .saturating_add(uri.len().saturating_mul(2))
                .saturating_add(MAX_PROJECT_PATH_BYTES)
                .saturating_add(MEMBERSHIP_PATH_SCRATCH),
            MAX_SELECTION_BYTES,
        )?;
        let path = rava_compiler::package::editor_path(&path_from_uri(uri)?);
        if !self
            .selection
            .roots
            .iter()
            .any(|root| root.path == package.root)
            || membership(package, &path, &package.root)?.is_none()
        {
            return Err(require(
                &path,
                "The selected project's membership changed during analysis. Request analysis again on the current project.",
            ));
        }
        Ok(())
    }
    pub(crate) fn check_edit_authority(
        &self,
        analysis: &Analysis,
        uri: &str,
    ) -> Result<(), WorkspaceError> {
        use rava_compiler::package::local::SourceRole;
        if analysis.scope_revision != self.scope_revision {
            return Err(WorkspaceError::requirement(
                Reason::WorkspaceState,
                uri,
                "edit this source",
                "The selected projects changed after this analysis. Request the edit again.",
            ));
        }
        match analysis.source_role(uri) {
            Some(SourceRole::Application) => Ok(()),
            Some(_) => Err(WorkspaceError::requirement(
                Reason::WorkspaceState,
                uri,
                "edit this source",
                "This source is read-only in the selected project. Select its own project directory to edit an owned local dependency.",
            )),
            None if self.remembered_authority(uri) => Err(WorkspaceError::requirement(
                Reason::WorkspaceState,
                uri,
                "edit this source",
                "This open document needs a current Application membership before editing.",
            )),
            None => Ok(()),
        }
    }
}

fn membership(
    package: &Package,
    path: &Path,
    root: &Path,
) -> Result<Option<rava_compiler::package::local::SourceRole>, WorkspaceError> {
    use rava_compiler::package::local::SourceRole;
    let allowed =
        |role| (role != SourceRole::Application || path.starts_with(root)).then_some(role);
    if let Some(graph) = package.resolved_sources() {
        for source in graph.sources() {
            if source_path_matches(source.snapshot().name(), path)? {
                return Ok(allowed(source.role()));
            }
        }
    } else {
        for unit in package.modules.values() {
            if source_path_matches(unit.source.name(), path)? {
                return Ok(allowed(unit.role()));
            }
        }
    }
    Ok(None)
}

fn source_path_matches(name: &str, path: &Path) -> Result<bool, WorkspaceError> {
    let original = Path::new(name);
    if original == path {
        return Ok(true);
    }
    if name.len() > MAX_PROJECT_PATH_BYTES {
        return Err(limit(
            "project source path bytes",
            MAX_PROJECT_PATH_BYTES,
            name.len(),
        ));
    }
    // Overlays retain their opened URI and original snapshot. Compare physical
    // paths only for membership, using one bounded temporary candidate at a time.
    let resolved = rava_compiler::package::editor_path(original);
    if resolved.capacity() > MAX_PROJECT_PATH_BYTES {
        return Err(limit(
            "project source path bytes",
            MAX_PROJECT_PATH_BYTES,
            resolved.capacity(),
        ));
    }
    Ok(resolved == path)
}

#[cfg(test)]
mod selection_storage_tests {
    use super::*;

    #[test]
    fn copy_peak_counts_live_roots_new_rows_payload_and_scratch_before_allocation() {
        let roots = vec![SelectedRoot {
            path: PathBuf::from("/selected/project"),
            observed_manifest: true,
            found: false,
        }];
        let authority = vec![Arc::<str>::from("file:///selected/project/main.rava")];
        let selection = Selection { roots, authority };
        let extra_payload = 73;
        let scratch = 2 * size_of::<&str>() + 51;
        let expected = selection.bytes()
            + size_of::<Selection>()
            + 2 * size_of::<usize>()
            + size_of::<SelectedRoot>()
            + "/selected/project".len()
            + 2 * size_of::<Arc<str>>()
            + extra_payload
            + scratch;
        let measured = selection.copy_peak(1, extra_payload, scratch);
        assert_eq!(measured, expected);
        assert!(admit_selection(measured, expected).is_ok());
        assert!(admit_selection(measured, expected - 1).is_err());
        let copied = selection
            .copy_for_update(1, extra_payload, scratch)
            .unwrap();
        assert!(Arc::ptr_eq(&selection.authority[0], &copied.authority[0]));
        assert_eq!(copied.roots[0].path, selection.roots[0].path);
        assert_ne!(
            copied.roots[0].path.as_os_str().as_encoded_bytes().as_ptr(),
            selection.roots[0]
                .path
                .as_os_str()
                .as_encoded_bytes()
                .as_ptr()
        );
    }

    #[test]
    fn observed_manifest_and_close_updates_preserve_retained_selection() {
        let mut workspace = ToolingWorkspace {
            selection: Arc::new(Selection {
                roots: vec![SelectedRoot {
                    path: PathBuf::from("/selected"),
                    observed_manifest: false,
                    found: false,
                }],
                authority: vec![Arc::from("file:///selected/main.rava")],
            }),
            ..Default::default()
        };
        let original = workspace.selection.clone();
        workspace
            .observe_manifest(Path::new("/selected"), 128)
            .unwrap();
        assert!(!original.roots[0].observed_manifest);
        assert!(workspace.selection.roots[0].observed_manifest);
        let observed = workspace.selection.clone();
        workspace
            .forget_authority("file:///selected/main.rava")
            .unwrap();
        assert_eq!(original.authority.len(), 1);
        assert_eq!(observed.authority.len(), 1);
        assert!(workspace.selection.authority.is_empty());
    }

    #[test]
    fn mutation_peak_rejection_preserves_the_active_selection() {
        let mut workspace = ToolingWorkspace {
            selection: Arc::new(Selection {
                roots: vec![SelectedRoot {
                    path: PathBuf::from("/selected"),
                    observed_manifest: false,
                    found: false,
                }],
                authority: Vec::new(),
            }),
            ..Default::default()
        };
        let before = workspace.selection.clone();
        assert!(
            workspace
                .observe_manifest(Path::new("/selected"), MAX_SELECTION_BYTES)
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, &workspace.selection));
        assert!(!workspace.selection.roots[0].observed_manifest);
    }

    #[test]
    fn refactoring_retains_the_parent_selection_in_later_mutation_peaks() {
        let workspace = ToolingWorkspace {
            selection: Arc::new(Selection {
                roots: vec![SelectedRoot {
                    path: PathBuf::from("/selected"),
                    observed_manifest: false,
                    found: false,
                }],
                authority: vec![Arc::from("file:///selected/main.rava")],
            }),
            ..Default::default()
        };
        let mut copied = workspace.refactoring_copy();
        assert_eq!(copied.selection_parent_bytes, workspace.selection.bytes());
        copied.observe_manifest(Path::new("/selected"), 0).unwrap();
        assert!(!workspace.selection.roots[0].observed_manifest);
        assert!(copied.selection.roots[0].observed_manifest);
        let before = copied.selection.clone();
        copied.selection_parent_bytes = MAX_SELECTION_BYTES;
        assert!(
            copied
                .forget_authority("file:///selected/main.rava")
                .is_err()
        );
        assert!(Arc::ptr_eq(&before, &copied.selection));
    }

    #[test]
    fn ambiguous_diagnostics_admit_generated_paths_and_copies() {
        let mut workspace = ToolingWorkspace::default();
        let manifests = [
            PathBuf::from("/one/rava.toml"),
            PathBuf::from("/café/two/rava.toml"),
        ];
        let error = workspace.ambiguous_selection(Path::new("/main.rava"), &manifests, 64);
        let detail = &error.diagnostics[0].notes[0];
        assert!(detail.contains("/one/rava.toml, /café/two/rava.toml"));
        workspace.selection_parent_bytes = MAX_SELECTION_BYTES;
        let before = workspace.selection.clone();
        let error = workspace.ambiguous_selection(Path::new("/main.rava"), &manifests, 64);
        assert_eq!(error.diagnostics[0].code, "E_LIMIT");
        assert!(Arc::ptr_eq(&before, &workspace.selection));
    }
}
