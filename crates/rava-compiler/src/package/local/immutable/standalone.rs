//! Captured standalone input retains its source owner and genuine Configuration.
use super::*;
use crate::package::{ModuleOrigin, ModuleTable, ModuleUnit, manifest::Manifest};
use rava_source::identity::ModuleIdentity;
use std::collections::BTreeMap;

impl Package {
    pub(crate) fn from_immutable_standalone(
        source: Arc<SourceSnapshot>,
        expected_domain: Option<&str>,
        standard: Vec<CapturedStandardInput>,
        configuration: Arc<CheckedConfiguration>,
        retained_metadata_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        let at = source.span(0..0).ok();
        if source.text().len() > crate::package::MAX_PACKAGE_BYTES || source.name().len() > 16_384 {
            return Err(invalid(
                at,
                "The captured standalone source exceeds its input limit.",
            ));
        }
        let mut budget = admit_configuration(&configuration, retained_metadata_bytes, at)?;
        admit_standard_inputs(&standard, standard.capacity(), &mut budget, at)?;
        if standard.iter().any(|row| {
            (row.source.file(), row.source.revision()) == (source.file(), source.revision())
        }) {
            return Err(invalid(
                at,
                "The standalone source and Standard sources need distinct originals.",
            ));
        }
        budget.reserve(
            snapshot_metadata(&source).saturating_add(2 * size_of::<usize>()),
            at,
        )?;
        let parsed = rava_syntax::parse_recovering(&source);
        if parsed.module.domain.as_deref() != expected_domain {
            return Err(invalid(
                at,
                "The standalone domain differs from its captured source.",
            ));
        }
        let domain = parsed.module.domain.as_deref().unwrap_or("$standalone");
        if crate::standard::is_catalog_domain(domain) {
            return Err(invalid(
                at,
                "The standalone domain belongs to the Standard library.",
            ));
        }
        let mut selected =
            super::super::identity::vector(parsed.module.imports.len(), &mut budget, at)?;
        for import in &parsed.module.imports {
            if !crate::standard::is_catalog_domain(&import.domain) {
                return Err(invalid(
                    Some(import.span),
                    "A standalone source can import selected Standard modules.",
                ));
            }
            selected.push(super::super::identity::copy_string(
                &import.domain,
                &mut budget,
                at,
            )?);
        }
        selected.sort_unstable();
        selected.dedup();
        let sources = super::super::materialized::captured_standard(
            standard
                .iter()
                .map(|row| (row.domain.as_str(), row.path.as_str(), &row.source)),
            &selected,
            &mut budget,
            at,
        )?;
        // Reserve the coexisting map, output table, order and copied names before
        // constructing those legacy-owner rows. The fixed table has at most65 rows.
        let mut rows = size_of::<Package>()
            .saturating_add(4096)
            .saturating_add((sources.len() + 1).saturating_mul(
                2 * size_of::<ModuleUnit>() + 4 * size_of::<ModuleIdentity>() + 512,
            ))
            .saturating_add(source.name().len().saturating_mul(3))
            .saturating_add(domain.len().saturating_mul(8));
        for item in &sources {
            rows = rows
                .saturating_add(item.domain.len().saturating_mul(8))
                .saturating_add(item.path.len().saturating_mul(2))
                .saturating_add(512);
        }
        budget.reserve(rows, at)?;
        let root = std::path::Path::new(source.name())
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .to_path_buf();
        let domain = domain.to_owned();
        let mut modules = BTreeMap::new();
        let mut diagnostics = parsed.diagnostics.clone();
        modules.insert(
            domain.clone(),
            ModuleUnit {
                domain: domain.clone(),
                path: source.name().into(),
                source: source.clone(),
                complete: parsed.complete().cloned(),
                owner: ModuleIdentity::Standalone {
                    domain: parsed.module.domain.clone(),
                },
                origin: ModuleOrigin::Project {
                    domain: domain.clone(),
                    project_root: root.clone(),
                },
                role: super::super::SourceRole::Application,
                ast: parsed.module,
            },
        );
        for item in sources {
            let parsed = rava_syntax::parse_recovering(&item.source);
            if !parsed.diagnostics.is_empty()
                || parsed.module.domain.as_deref() != Some(item.domain.as_str())
                || parsed.module.imports.len() != item.dependencies.len()
                || parsed
                    .module
                    .imports
                    .iter()
                    .any(|import| !item.dependencies.contains(&import.domain))
            {
                return Err(invalid(
                    item.source.span(0..0).ok(),
                    "The captured Standard declarations differ from their catalog.",
                ));
            }
            diagnostics.extend(parsed.diagnostics.iter().cloned());
            modules.insert(
                item.domain.clone(),
                ModuleUnit {
                    domain: item.domain.clone(),
                    path: item.path,
                    source: item.source,
                    complete: parsed.complete().cloned(),
                    owner: ModuleIdentity::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: item.domain.clone(),
                    },
                    origin: ModuleOrigin::Standard {
                        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                        domain: item.domain,
                        source_digest: item.source_digest,
                    },
                    role: super::super::SourceRole::Standard,
                    ast: parsed.module,
                },
            );
        }
        let order = Self::module_order(&modules)?;
        let (modules, order) = ModuleTable::from_legacy(modules, order)?;
        let mut manifest = Manifest::standalone();
        manifest.standard = selected;
        Ok(Self {
            root,
            manifest_source: source,
            manifest,
            modules,
            order,
            resolved_sources: None,
            configuration: Some(configuration),
            immutable_metadata_bytes: budget.used(),
            bridges: Default::default(),
            locked_native: None,
            syntax_diagnostics: diagnostics,
            standard_context: StandardContext::from_root("<captured Standard>"),
            standalone_root: Some(domain),
        })
    }
}
