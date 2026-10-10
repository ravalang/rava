//! Project-v1 ownership reconstructed from one admitted physical source capture.
use super::*;
use crate::package::{ModuleIdentity, ModuleOrigin, ModuleTable, ModuleUnit, SourceRole};
use rava_syntax as ast;
use std::collections::BTreeMap;

pub(in crate::package::lock::v3::session) struct Legacy {
    pub(in crate::package::lock::v3::session) package: Package,
    discovery: local::LocalDiscovery,
}

fn failed(discovery: &local::LocalDiscovery, error: Diagnostic) -> PackageError {
    PackageError {
        diagnostics: vec![error],
        sources: discovery
            .nodes()
            .iter()
            .flat_map(|node| {
                std::iter::once(Arc::new(node.manifest_source().clone())).chain(
                    node.files()
                        .iter()
                        .map(|file| Arc::new(file.source().clone())),
                )
            })
            .collect(),
    }
}

fn row_bytes(domain: &str, path: &str, root: &Path) -> usize {
    // Original map, final ModuleTable, ordering controls and copied owner/origin
    // names coexist. AST parsing retains its ordinary semantic arena.
    2 * size_of::<ModuleUnit>()
        + 8 * size_of::<ModuleIdentity>()
        + 8 * 192
        + 768
        + 8 * domain.len()
        + 4 * path.len()
        + 4 * root.as_os_str().len()
        + size_of::<SourceSnapshot>()
        + 2 * size_of::<usize>()
}

pub(super) fn capture(
    path: &Path,
    standard: &StandardContext,
    retained: usize,
) -> Result<Legacy, PackageError> {
    let discovery = local::capture_with_retained(path, retained)?;
    let make = || -> Result<Package, Diagnostic> {
        let node = &discovery.nodes()[0];
        let source = node.manifest_source();
        let at = source.span(0..0).ok();
        node.manifest().require_project_graph(source)?;
        let mut budget = LocalMetadataBudget::from_retained(discovery.metadata_bytes(), at)?;
        budget.reserve(size_of::<Legacy>() + 4096 + 8 * size_of::<Vec<usize>>(), at)?;
        local::admit_manifest(node.manifest(), &mut budget, at)?;
        let root = Path::new(source.name())
            .parent()
            .expect("captured manifest parent");
        budget.reserve(
            2 * root.as_os_str().len() + size_of::<SourceSnapshot>() + 2 * size_of::<usize>(),
            at,
        )?;
        for (domain, path) in &node.manifest().modules {
            budget.reserve(row_bytes(domain, path, root), at)?;
        }
        // The compiled catalog has at most 64 modules and 256 KiB of names/rows.
        // Reserve its borrowed closure controls before constructing the set.
        let standard_controls = if node.manifest().standard.is_empty() {
            0
        } else {
            2 * crate::standard::MAX_CATALOG_BYTES
                + crate::standard::MAX_MODULES * (192 + size_of::<String>())
                + 2 * 4096
        };
        budget.reserve(standard_controls, at)?;
        let closure = crate::standard::captured_closure(&node.manifest().standard)?;
        for domain in &closure {
            let entry = crate::standard::captured_entry(domain).expect("checked catalog closure");
            // Source bytes use Standard's 4 MiB arena. Line-index capacity and
            // all path/map owners are admitted here before Standard loads them.
            budget.reserve(
                row_bytes(domain, &entry.path, root)
                    + 8 * 4096
                    + 4096
                    + 2 * (entry.bytes + 1) * size_of::<usize>()
                    + 8 * (entry.domain.len() + entry.path.len() + entry.sha256.len())
                    + entry
                        .dependencies
                        .iter()
                        .map(|name| 192 + 4 * name.len())
                        .sum::<usize>(),
                at,
            )?;
        }
        let manifest_source = Arc::new(source.clone());
        let manifest = node.manifest().clone();
        let mut modules = BTreeMap::new();
        let mut diagnostics = Vec::new();
        let mut sources = Vec::new();
        for (domain, relative) in &manifest.modules {
            let input = node
                .files()
                .iter()
                .find(|file| file.path().as_str() == relative)
                .expect("complete captured mapping");
            let source = Arc::new(input.source().clone());
            let parsed = ast::parse_recovering(&source);
            if parsed.module.domain.as_deref() != Some(domain) {
                return Err(invalid(
                    source.span(0..0).ok(),
                    "A module domain differs from its recorded project mapping.",
                ));
            }
            let complete = parsed.complete().cloned();
            diagnostics.extend(parsed.diagnostics);
            diagnostics.truncate(ast::MAX_DIAGNOSTICS);
            modules.insert(
                domain.clone(),
                ModuleUnit {
                    domain: domain.clone(),
                    path: relative.clone(),
                    source,
                    ast: parsed.module,
                    complete,
                    owner: ModuleIdentity::Project {
                        domain: domain.clone(),
                    },
                    role: SourceRole::Application,
                    origin: ModuleOrigin::Project {
                        domain: domain.clone(),
                        project_root: root.to_path_buf(),
                    },
                },
            );
        }
        Package::admit_standard(
            &manifest,
            &manifest_source,
            standard,
            &mut modules,
            &mut sources,
            &mut diagnostics,
            &mut |source| {
                let parsed = ast::parse_recovering(&source);
                (source, parsed)
            },
        )?;
        let order = Package::module_order(&modules)?;
        let (modules, order) = ModuleTable::from_legacy(modules, order)?;
        drop(closure);
        budget.release(standard_controls);
        Ok(Package {
            root: root.to_path_buf(),
            manifest_source,
            manifest,
            modules,
            order,
            syntax_diagnostics: diagnostics,
            resolved_sources: None,
            configuration: None,
            immutable_metadata_bytes: budget.used(),
            bridges: Default::default(),
            locked_native: None,
            standard_context: standard.clone(),
            standalone_root: None,
        })
    };
    let package = make().map_err(|error| failed(&discovery, error))?;
    Ok(Legacy { package, discovery })
}

#[cfg(test)]
mod tests;

impl Legacy {
    pub(in crate::package::lock::v3::session) fn revalidate(
        &self,
        extra: usize,
    ) -> Result<(), Diagnostic> {
        local::revalidate_with_retained(
            &self.discovery,
            self.package
                .metadata_bytes()
                .saturating_sub(self.discovery.metadata_bytes())
                .saturating_add(extra),
        )
        .map_err(|mut errors| errors.remove(0))
    }
}
