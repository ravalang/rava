//! Original manifest ownership and complete source membership for both capture modes.
use super::{
    accounting,
    inputs::{LocalMetadataBudget, LocalNode, LocalRole},
};
use crate::package::manifest::{
    Manifest,
    build::{BuildManifest, BuildSource},
};
use rava_source::{Diagnostic, SourceSnapshot, Span, configuration::CheckedConfiguration};
use std::{collections::btree_map, mem::size_of, ops::Deref, slice};

#[derive(Clone, Copy)]
pub(super) enum CaptureMode<'a> {
    Ordinary,
    Configured(&'a CheckedConfiguration),
}
#[derive(Debug)]
pub(super) enum CapturedManifest {
    Ordinary(Manifest),
    Configured(BuildManifest),
}
#[derive(Clone, Copy)]
pub(super) struct SourceRow<'a> {
    pub domain: &'a str,
    pub path: &'a str,
    pub span: Option<Span>,
}
pub(super) enum SourceRows<'a> {
    Ordinary {
        manifest: &'a Manifest,
        source: &'a SourceSnapshot,
        rows: btree_map::Iter<'a, String, String>,
    },
    Configured(slice::Iter<'a, BuildSource>),
}
impl<'a> Iterator for SourceRows<'a> {
    type Item = SourceRow<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Ordinary {
                manifest,
                source,
                rows,
            } => rows.next().map(|(domain, path)| SourceRow {
                domain,
                path,
                span: manifest.span(source, &["modules", domain], false),
            }),
            Self::Configured(rows) => rows.next().map(|row| SourceRow {
                domain: row.domain(),
                path: row.path(),
                span: row.span(),
            }),
        }
    }
}
impl CaptureMode<'_> {
    pub(super) fn parse(
        self,
        id: LocalNode,
        source: &SourceSnapshot,
        budget: &mut LocalMetadataBudget,
    ) -> Result<CapturedManifest, Diagnostic> {
        match self {
            Self::Ordinary => {
                accounting::manifest(id, source, budget).map(CapturedManifest::Ordinary)
            }
            Self::Configured(configuration) => {
                let manifest = BuildManifest::parse(source, budget.used())?;
                budget.reserve(manifest.metadata_bytes(), source.span(0..0).ok())?;
                accounting::validate_local_manifest(id, source, manifest.manifest())?;
                let role = if id.number() == 0 {
                    LocalRole::Application
                } else {
                    LocalRole::Dependency
                };
                manifest.select(configuration, role)?;
                Ok(CapturedManifest::Configured(manifest))
            }
        }
    }
}
impl Deref for CapturedManifest {
    type Target = Manifest;
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Ordinary(m) => m,
            Self::Configured(m) => m.manifest(),
        }
    }
}
impl CapturedManifest {
    pub(super) fn build_manifest(&self) -> Option<&BuildManifest> {
        match self {
            Self::Ordinary(_) => None,
            Self::Configured(m) => Some(m),
        }
    }
    pub(super) fn embedded_header(&self) -> usize {
        match self {
            Self::Ordinary(_) => size_of::<Manifest>(),
            Self::Configured(_) => size_of::<BuildManifest>(),
        }
    }
    pub(super) fn source_count(&self) -> usize {
        match self {
            Self::Ordinary(m) => m.modules.len(),
            Self::Configured(m) => m.sources().len(),
        }
    }
    pub(super) fn sources<'a>(&'a self, source: &'a SourceSnapshot) -> SourceRows<'a> {
        match self {
            Self::Ordinary(manifest) => SourceRows::Ordinary {
                manifest,
                source,
                rows: manifest.modules.iter(),
            },
            Self::Configured(manifest) => SourceRows::Configured(manifest.sources().iter()),
        }
    }
    pub(super) fn source<'a>(
        &'a self,
        source: &'a SourceSnapshot,
        path: &str,
    ) -> Option<SourceRow<'a>> {
        self.sources(source).find(|row| row.path == path)
    }
}
