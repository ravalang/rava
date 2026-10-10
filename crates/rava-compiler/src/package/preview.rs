//! Editor previews borrow the locked inventory and replace Application originals.
use super::{HostSession, Package, PackageError, local};
use crate::standard::StandardContext;
use local::{
    CapturedStandardInput, LocalRole, SourceRole,
    identity::{copy_string, vector},
    inputs::{LocalMetadataBudget, snapshot_metadata},
    snapshots::SnapshotNodeInput,
};
use rava_source::{Diagnostic, SourceSnapshot};
use std::{mem::size_of, path::Path, sync::Arc};

impl HostSession {
    /// Admit a locked editor baseline while all previous editor owners remain
    /// live. The returned receipt belongs only to the new Package.
    pub fn load_editor_baseline(
        &self,
        manifest: &Path,
        row: Option<&str>,
        standard: &StandardContext,
        retained: usize,
    ) -> Result<Package, PackageError> {
        let mut package = self.load_package(manifest, row, standard, retained)?;
        let external = retained.checked_add(self.metadata_bytes()).ok_or_else(|| {
            failure(
                &package,
                "The complete editor baseline receipt must fit its metadata bound.",
            )
        })?;
        package.release_resolved_baseline(external);
        Ok(package)
    }
}

fn failure(package: &Package, detail: &str) -> PackageError {
    PackageError {
        diagnostics: vec![local::editor_input(
            Some(&package.manifest_source),
            package.manifest_source.span(0..0).ok(),
            "preview the configured application",
            detail,
        )],
        sources: vec![package.manifest_source.clone()],
    }
}

impl Package {
    /// The source authority used by this package's current analysis.
    pub fn input_state(&self) -> &'static str {
        if self
            .resolved_sources()
            .is_some_and(|graph| graph.content().is_preview())
        {
            "local-preview"
        } else if self.configuration().is_some() {
            "locked"
        } else {
            "ordinary"
        }
    }
    pub(crate) fn require_saved_configuration(&self, operation: &str) -> Result<(), Diagnostic> {
        if self.input_state() != "local-preview" {
            return Ok(());
        }
        Err(local::editor_input(
            Some(&self.manifest_source),
            self.manifest_source.span(0..0).ok(),
            operation,
            "Save the Application sources and update their matching lock before using this preview as configured build evidence.",
        ))
    }

    /// Rebuild only Application snapshots from this exact locked source inventory.
    /// `retained` includes all other live editor owners, excluding this Package.
    /// The returned receipt belongs only to the new Package after the admitted
    /// old-package and staging overlap has ended.
    pub fn preview_configuration(
        &self,
        overlays: &[Arc<SourceSnapshot>],
        retained: usize,
    ) -> Result<Package, PackageError> {
        self.require_saved_configuration("select the locked preview baseline")
            .map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: vec![self.manifest_source.clone()],
            })?;
        let configuration = self.configuration().ok_or_else(|| {
            failure(
                self,
                "Select a host toolchain and admit this project's matching lock before preview.",
            )
        })?;
        let graph = self.resolved_sources().ok_or_else(|| {
            failure(
                self,
                "A configured project preview needs its complete original source inventory.",
            )
        })?;
        let at = self.manifest_source.span(0..0).ok();
        let baseline = self.metadata_bytes().checked_add(retained).ok_or_else(|| {
            failure(
                self,
                "The complete editor baseline receipt must fit its metadata bound.",
            )
        })?;
        let external = baseline
            .checked_sub(configuration.metadata_bytes())
            .ok_or_else(|| {
                failure(
                    self,
                    "The locked baseline retains its exact shared Configuration receipt.",
                )
            })?;
        let mut budget =
            LocalMetadataBudget::from_retained(baseline, at).map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: vec![self.manifest_source.clone()],
            })?;
        let controls = size_of::<Self>()
            + size_of::<LocalMetadataBudget>()
            + 3 * size_of::<Vec<usize>>()
            + size_of::<[usize; 8]>()
            + size_of::<PackageError>()
            + 2 * size_of::<Diagnostic>();
        budget.reserve(controls, at).map_err(|error| PackageError {
            diagnostics: vec![error],
            sources: vec![self.manifest_source.clone()],
        })?;
        let discovery = graph.discovery();
        let root = discovery
            .nodes()
            .first()
            .filter(|node| node.role() == LocalRole::Application)
            .ok_or_else(|| {
                failure(
                    self,
                    "The locked preview retains its original Application root.",
                )
            })?;
        if overlays.len() > root.files().len() {
            return Err(failure(
                self,
                "Each editor overlay selects one original Application source.",
            ));
        }
        for (index, source) in overlays.iter().enumerate() {
            if !root
                .files()
                .iter()
                .any(|file| file.source().name() == source.name())
                || overlays[..index].iter().any(|prior| {
                    prior.name() == source.name()
                        || (prior.file(), prior.revision()) == (source.file(), source.revision())
                })
            {
                return Err(failure(
                    self,
                    "Editor overlays replace only distinct original Application Rava sources; refresh manifest and dependency inputs explicitly.",
                ));
            }
        }
        local::revalidate_editor_with_retained(
            discovery,
            budget
                .used()
                .checked_sub(discovery.metadata_bytes())
                .expect("locked graph includes its discovery receipt"),
        )
        .map_err(|diagnostics| PackageError {
            diagnostics,
            sources: vec![self.manifest_source.clone()],
        })?;
        let mut changed = false;
        let mut nodes =
            vector(discovery.nodes().len(), &mut budget, at).map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: vec![self.manifest_source.clone()],
            })?;
        for node in discovery.nodes() {
            let mut files =
                vector(node.files().len(), &mut budget, at).map_err(|error| PackageError {
                    diagnostics: vec![error],
                    sources: vec![self.manifest_source.clone()],
                })?;
            for file in node.files() {
                let source = if node.id() == root.id() {
                    overlays
                        .iter()
                        .find(|source| source.name() == file.source().name())
                        .map(Arc::as_ref)
                        .unwrap_or_else(|| file.source())
                } else {
                    file.source()
                };
                changed |= source.text().as_bytes() != file.source().text().as_bytes();
                budget
                    .reserve(snapshot_metadata(source), at)
                    .map_err(|error| PackageError {
                        diagnostics: vec![error],
                        sources: vec![self.manifest_source.clone()],
                    })?;
                files.push((
                    copy_string(file.path().as_str(), &mut budget, at).map_err(|error| {
                        PackageError {
                            diagnostics: vec![error],
                            sources: vec![self.manifest_source.clone()],
                        }
                    })?,
                    source.clone(),
                ));
            }
            let mut edges = vector(
                discovery
                    .edges()
                    .iter()
                    .filter(|edge| edge.from() == node.id())
                    .count(),
                &mut budget,
                at,
            )
            .map_err(|error| PackageError {
                diagnostics: vec![error],
                sources: vec![self.manifest_source.clone()],
            })?;
            for edge in discovery
                .edges()
                .iter()
                .filter(|edge| edge.from() == node.id())
            {
                edges.push((
                    copy_string(edge.alias().as_str(), &mut budget, at).map_err(|error| {
                        PackageError {
                            diagnostics: vec![error],
                            sources: vec![self.manifest_source.clone()],
                        }
                    })?,
                    edge.to().number(),
                ));
            }
            budget
                .reserve(snapshot_metadata(node.manifest_source()), at)
                .map_err(|error| PackageError {
                    diagnostics: vec![error],
                    sources: vec![self.manifest_source.clone()],
                })?;
            nodes.push(SnapshotNodeInput {
                manifest: node.manifest_source().clone(),
                files,
                local_edges: edges,
            });
        }
        let count = graph
            .sources()
            .iter()
            .filter(|source| source.role() == SourceRole::Standard)
            .count();
        let mut standard = vector(count, &mut budget, at).map_err(|error| PackageError {
            diagnostics: vec![error],
            sources: vec![self.manifest_source.clone()],
        })?;
        for source in graph
            .sources()
            .iter()
            .filter(|source| source.role() == SourceRole::Standard)
        {
            let rava_source::identity::ModuleIdentity::Standard { domain, .. } = source.module()
            else {
                return Err(failure(
                    self,
                    "Captured Standard sources retain their exact original module owner.",
                ));
            };
            standard.push(CapturedStandardInput {
                domain: copy_string(domain, &mut budget, at).map_err(|error| PackageError {
                    diagnostics: vec![error],
                    sources: vec![self.manifest_source.clone()],
                })?,
                path: copy_string(source.relative_path(), &mut budget, at).map_err(|error| {
                    PackageError {
                        diagnostics: vec![error],
                        sources: vec![self.manifest_source.clone()],
                    }
                })?,
                source: source.snapshot().clone(),
            });
        }
        let source_count = discovery.nodes().len() + graph.sources().len() + overlays.len();
        let mut sources = vector(source_count, &mut budget, at).map_err(|error| PackageError {
            diagnostics: vec![error],
            sources: vec![self.manifest_source.clone()],
        })?;
        for node in discovery.nodes() {
            budget
                .reserve(size_of::<SourceSnapshot>() + 2 * size_of::<usize>(), at)
                .map_err(|error| PackageError {
                    diagnostics: vec![error],
                    sources: vec![self.manifest_source.clone()],
                })?;
            sources.push(Arc::new(node.manifest_source().clone()));
        }
        sources.extend(
            graph
                .sources()
                .iter()
                .map(|source| source.snapshot().clone()),
        );
        sources.extend(overlays.iter().cloned());
        let evidence = sources.capacity() * size_of::<Arc<SourceSnapshot>>()
            + discovery.nodes().len() * (size_of::<SourceSnapshot>() + 2 * size_of::<usize>());
        let outside = external
            .checked_add(controls)
            .and_then(|sum| sum.checked_add(evidence))
            .ok_or_else(|| {
                failure(
                    self,
                    "The complete preview staging receipt must fit its metadata bound.",
                )
            })?;
        let mut package =
            Self::from_immutable_inputs(nodes, standard, configuration.clone(), outside).map_err(
                |error| PackageError {
                    diagnostics: vec![error],
                    sources,
                },
            )?;
        // The error projection is no longer needed; these exact external
        // receipts covered every producer phase and transfer out together.
        package.release_resolved_baseline(outside);
        if changed {
            Arc::get_mut(
                package
                    .resolved_sources
                    .as_mut()
                    .expect("new configured graph"),
            )
            .expect("preview owns its new graph")
            .mark_preview();
        }
        Ok(package)
    }
}

#[cfg(test)]
mod tests;
