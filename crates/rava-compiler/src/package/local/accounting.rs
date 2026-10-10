//! Logical retained storage, measured by borrowing the checked manifest.
use super::{diagnostics as d, identity, inputs::*};
use crate::package::{
    external,
    manifest::{Dependency, Manifest},
};
use rava_source::{Diagnostic, SourceSnapshot, Span};
use std::{fmt::Write, mem::size_of};

fn toml_headers(value: &toml::Value) -> usize {
    size_of::<toml::Value>().saturating_add(match value {
        toml::Value::Array(values) => values
            .iter()
            .fold(0usize, |n, v| n.saturating_add(toml_headers(v))),
        toml::Value::Table(values) => values.iter().fold(0usize, |n, (_, v)| {
            n.saturating_add(size_of::<String>())
                .saturating_add(toml_headers(v))
        }),
        _ => 0,
    })
}
fn json_headers(value: &serde_json::Value) -> usize {
    size_of::<serde_json::Value>().saturating_add(match value {
        serde_json::Value::Array(values) => values
            .iter()
            .fold(0usize, |n, v| n.saturating_add(json_headers(v))),
        serde_json::Value::Object(values) => values.iter().fold(0usize, |n, (_, v)| {
            n.saturating_add(size_of::<String>())
                .saturating_add(json_headers(v))
        }),
        _ => 0,
    })
}
fn displayed_bytes(value: &impl std::fmt::Display) -> usize {
    struct Count(usize);
    impl Write for Count {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 = self
                .0
                .saturating_add(canonical_string_bytes(text).saturating_sub(2));
            Ok(())
        }
    }
    let mut count = Count(2);
    let _ = write!(count, "{value}");
    count.0
}
fn admit<T: serde::Serialize>(
    value: &T,
    headers: usize,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    // Counting writes no JSON tree and borrows each variable-length field.
    let bytes = identity::serialized_len(value, budget.remaining(), at)?;
    budget.reserve(headers.saturating_add(bytes), at)
}

pub(super) fn manifest(
    id: LocalNode,
    source: &SourceSnapshot,
    budget: &mut LocalMetadataBudget,
) -> Result<Manifest, Diagnostic> {
    let at = source.span(0..0).ok();
    if source.text().len() > external::MAX_MANIFEST_BYTES {
        return Err(d::limit(
            "manifest bytes",
            external::MAX_MANIFEST_BYTES,
            source.text().len(),
            at,
        ));
    }
    // The shared pinned TOML parser has its own input/depth boundary. Its result
    // enters the capture ledger before any source discovery or owned projection.
    let parsed = Manifest::parse(source)?;
    validate_local_manifest(id, source, &parsed)?;
    admit_manifest(&parsed, budget, at)?;
    Ok(parsed)
}

pub(super) fn validate_local_manifest(
    id: LocalNode,
    source: &SourceSnapshot,
    parsed: &Manifest,
) -> Result<(), Diagnostic> {
    let at = source.span(0..0).ok();
    if id.0 != 0 {
        parsed.validate_dependency(source, false)?;
    }
    if parsed.modules.len() > external::MAX_MODULES {
        return Err(d::limit(
            "manifest modules",
            external::MAX_MODULES,
            parsed.modules.len(),
            at,
        ));
    }
    for (alias, value) in &parsed.dependencies {
        if matches!(value, Dependency::Published { .. }) {
            return Err(d::input(
                Some(source),
                parsed.dependency_span(source, alias),
                "capture a published dependency",
                "This dependency needs admitted published metadata and payload inputs before materialization.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn admit_manifest(
    parsed: &Manifest,
    budget: &mut LocalMetadataBudget,
    at: Option<Span>,
) -> Result<(), Diagnostic> {
    budget.reserve(size_of::<Manifest>(), at)?;
    admit(&parsed.data, toml_headers(&parsed.data), budget, at)?;
    admit(
        &parsed.modules,
        parsed
            .modules
            .len()
            .saturating_mul(size_of::<(String, String)>()),
        budget,
        at,
    )?;
    admit(
        &parsed.standard,
        parsed.standard.len().saturating_mul(size_of::<String>()),
        budget,
        at,
    )?;
    let (locations, headers) = parsed.location_accounting();
    admit(locations, headers, budget, at)?;
    for (alias, value) in &parsed.adapter_identities {
        budget.reserve(
            size_of::<String>().saturating_add(canonical_string_bytes(alias)),
            at,
        )?;
        admit(value, json_headers(value), budget, at)?;
    }
    for (alias, source) in &parsed.sources {
        budget.reserve(
            size_of::<(String, external::SourceId)>()
                .saturating_add(canonical_string_bytes(alias))
                .saturating_add(canonical_string_bytes(source.as_str())),
            at,
        )?;
    }
    for (alias, dependency) in &parsed.dependencies {
        let fields = match dependency {
            Dependency::Local { path } => canonical_string_bytes(path),
            Dependency::Published {
                source_alias,
                package,
                name,
                version,
            } => canonical_string_bytes(source_alias)
                .saturating_add(canonical_string_bytes(package.source_id.as_str()))
                .saturating_add(canonical_string_bytes(package.package_key.as_str()))
                .saturating_add(canonical_string_bytes(name.as_str()))
                .saturating_add(displayed_bytes(version)),
        };
        budget.reserve(
            size_of::<(String, Dependency)>()
                .saturating_add(canonical_string_bytes(alias))
                .saturating_add(fields),
            at,
        )?;
    }
    if let Some(package) = &parsed.package {
        budget.reserve(
            size_of::<crate::package::manifest::PackageMetadata>()
                .saturating_add(canonical_string_bytes(package.name.as_str()))
                .saturating_add(displayed_bytes(&package.version)),
            at,
        )?;
        admit(
            &package.exports,
            package.exports.len().saturating_mul(size_of::<String>()),
            budget,
            at,
        )?;
    }
    Ok(())
}
