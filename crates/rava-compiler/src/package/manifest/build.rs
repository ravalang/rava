//! Checked Design 65 rows and the complete source union, before activation.
use super::{Invalid, Manifest, Section, child, kind};
use crate::package::{
    external::{MAX_MANIFEST_BYTES, MAX_MODULES},
    local::{LocalRole, admit_manifest, inputs::LocalMetadataBudget},
};
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    configuration::{BuildProfile, CheckedConfiguration},
};
use std::{cell::RefCell, mem::size_of, ops::Deref};
use toml::Value;

mod schema;
mod selection;
#[cfg(test)]
mod tests;

const MAX_FEATURES: usize = 6;
const MAX_CONFIGURATIONS: usize = 64;
const TARGETS: [&str; 2] = ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu"];

#[derive(Debug)]
pub(crate) struct BuildManifest {
    manifest: Manifest,
    build: Option<BuildTable>,
    sources: Vec<BuildSource>,
    metadata_bytes: usize,
}
#[derive(Debug)]
pub(crate) struct BuildTable {
    features: Vec<String>,
    configurations: Vec<BuildConfiguration>,
    modules: Vec<BuildModule>,
}
#[derive(Debug)]
pub(crate) struct BuildConfiguration {
    name: String,
    target: String,
    features: Vec<String>,
    profile: BuildProfile,
}
#[derive(Debug)]
pub(crate) struct BuildModule {
    domain: String,
    alternatives: Vec<BuildAlternative>,
}
#[derive(Debug)]
pub(crate) struct BuildAlternative {
    configuration: usize,
    path: String,
    span: Option<Span>,
    index: usize,
}
#[derive(Debug)]
pub(crate) struct BuildSource {
    domain: String,
    path: String,
    span: Option<Span>,
}
#[derive(Debug)]
pub(crate) struct BuildSelection<'a> {
    _manifest: &'a BuildManifest,
    _row: Option<usize>,
}

impl BuildManifest {
    pub(crate) fn parse(
        source: &SourceSnapshot,
        retained_metadata_bytes: usize,
    ) -> Result<Self, Diagnostic> {
        let at = source.span(0..0).ok();
        let memory = Memory::new(retained_metadata_bytes, at)?;
        if source.text().len() > MAX_MANIFEST_BYTES {
            return Err(crate::package::diagnostics::limit(
                "manifest bytes",
                MAX_MANIFEST_BYTES as u64,
                source.text().len() as u64,
                at,
            ));
        }
        // TOML parsing and its selected location index retain the existing
        // bounded parser working-state policy. Admit the result before copying.
        let manifest = Manifest::parse_with_build(source, true)?;
        admit_manifest(&manifest, &mut memory.budget.borrow_mut(), at)?;
        memory.reserve(size_of::<Self>().saturating_sub(size_of::<Manifest>()))?;
        let build = schema::table(&manifest, source, &memory)?;
        let sources = schema::sources(&manifest, build.as_ref(), source, &memory)?;
        Ok(Self {
            manifest,
            build,
            sources,
            metadata_bytes: memory.budget.borrow().used() - retained_metadata_bytes,
        })
    }
    pub(crate) fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub(crate) fn build(&self) -> Option<&BuildTable> {
        self.build.as_ref()
    }
    pub(crate) fn sources(&self) -> &[BuildSource] {
        &self.sources
    }
    pub(crate) fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    fn source(&self) -> &SourceSnapshot {
        self.manifest
            .snapshot
            .as_ref()
            .expect("parsed manifest source")
    }
}
impl BuildTable {
    pub(crate) fn modules(&self) -> &[BuildModule] {
        &self.modules
    }
    pub(crate) fn features(&self) -> &[String] {
        &self.features
    }
    pub(crate) fn configurations(&self) -> &[BuildConfiguration] {
        &self.configurations
    }
}
impl BuildModule {
    pub(crate) fn domain(&self) -> &str {
        &self.domain
    }
    pub(crate) fn alternatives(&self) -> &[BuildAlternative] {
        &self.alternatives
    }
}
impl BuildAlternative {
    pub(crate) fn configuration(&self) -> usize {
        self.configuration
    }
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
}
impl BuildConfiguration {
    pub(crate) fn name(&self) -> &str {
        &self.name
    }
    pub(crate) fn target(&self) -> &str {
        &self.target
    }
    pub(crate) fn features(&self) -> &[String] {
        &self.features
    }
    pub(crate) fn profile(&self) -> BuildProfile {
        self.profile
    }
}
impl BuildSource {
    pub(crate) fn domain(&self) -> &str {
        &self.domain
    }
    pub(crate) fn path(&self) -> &str {
        &self.path
    }
    pub(crate) fn span(&self) -> Option<Span> {
        self.span
    }
}

struct Memory {
    budget: RefCell<LocalMetadataBudget>,
    at: Option<Span>,
}
impl Memory {
    fn new(retained: usize, at: Option<Span>) -> Result<Self, Diagnostic> {
        Ok(Self {
            budget: RefCell::new(LocalMetadataBudget::from_retained(retained, at)?),
            at,
        })
    }
    fn reserve(&self, bytes: usize) -> Result<(), Diagnostic> {
        self.budget.borrow_mut().reserve(bytes, self.at)
    }
    fn allocation_failure(&self) -> Diagnostic {
        let remaining = self.budget.borrow().remaining();
        self.budget
            .borrow_mut()
            .reserve(remaining.saturating_add(1), self.at)
            .expect_err("allocation failure exceeds admitted allowance")
    }
    fn path<'a, I>(&self, parts: I) -> Result<FieldPath<'_>, Diagnostic>
    where
        I: IntoIterator<Item = &'a str>,
        I::IntoIter: Clone,
    {
        let parts = parts.into_iter();
        let before = self.budget.borrow().used();
        self.reserve(size_of::<Vec<String>>())?;
        let mut values = self.vector(parts.clone().count())?;
        for part in parts {
            values.push(self.text(part)?);
        }
        let bytes = self.budget.borrow().used() - before;
        Ok(FieldPath {
            values,
            _scratch: Scratch {
                memory: self,
                bytes,
            },
        })
    }
    fn section<'a, 'b, I>(
        &self,
        source: &SourceSnapshot,
        value: &'a Value,
        parts: I,
    ) -> Result<ScopedSection<'a, '_>, Diagnostic>
    where
        I: IntoIterator<Item = &'b str>,
        I::IntoIter: Clone,
    {
        let mut path = self.path(parts)?;
        let section = Section::new(value, std::mem::take(&mut path.values))
            .map_err(|error| (*error).diagnostic(source))?;
        Ok(ScopedSection {
            section,
            _path: path,
        })
    }
    fn text(&self, value: &str) -> Result<String, Diagnostic> {
        self.reserve(value.len())?;
        let mut text = String::new();
        text.try_reserve_exact(value.len())
            .map_err(|_| self.allocation_failure())?;
        self.reserve(text.capacity().saturating_sub(value.len()))?;
        text.push_str(value);
        Ok(text)
    }
    fn vector<T>(&self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| self.allocation_failure())?;
        self.reserve(
            values
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(values)
    }
    fn slot<T>(&self, values: &mut Vec<T>) -> Result<(), Diagnostic> {
        if values.len() == values.capacity() {
            let old = values.capacity();
            let next = old.saturating_add(1);
            // Reallocation may temporarily retain both vector buffers.
            self.reserve(next.saturating_mul(size_of::<T>()))?;
            values
                .try_reserve_exact(1)
                .map_err(|_| self.allocation_failure())?;
            self.reserve(
                values
                    .capacity()
                    .saturating_sub(next)
                    .saturating_mul(size_of::<T>()),
            )?;
            self.budget
                .borrow_mut()
                .release(old.saturating_mul(size_of::<T>()));
        }
        Ok(())
    }
}

struct Scratch<'a> {
    memory: &'a Memory,
    bytes: usize,
}
impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        self.memory.budget.borrow_mut().release(self.bytes);
    }
}
struct FieldPath<'a> {
    values: Vec<String>,
    _scratch: Scratch<'a>,
}
impl Deref for FieldPath<'_> {
    type Target = [String];
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}
struct ScopedSection<'a, 'm> {
    section: Section<'a>,
    _path: FieldPath<'m>,
}
impl<'a> Deref for ScopedSection<'a, '_> {
    type Target = Section<'a>;
    fn deref(&self) -> &Self::Target {
        &self.section
    }
}
/// Decimal indices stay on the stack until the admitted path copies them.
struct Index {
    bytes: [u8; 20],
    start: usize,
}
impl Index {
    fn new(mut value: usize) -> Self {
        let mut result = Self {
            bytes: [0; 20],
            start: 20,
        };
        loop {
            result.start -= 1;
            result.bytes[result.start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        result
    }
    fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes[self.start..]).expect("decimal digits")
    }
}

fn invalid(
    source: &SourceSnapshot,
    path: &[String],
    expected: &str,
    observed: impl Into<String>,
) -> Diagnostic {
    (*Invalid::value(path, expected, observed)).diagnostic(source)
}
fn duplicate(
    source: &SourceSnapshot,
    path: &[String],
    previous: Vec<String>,
    expected: &str,
    observed: &str,
) -> Diagnostic {
    let mut error = Invalid::value(path, expected, observed);
    error.previous = Some(previous);
    (*error).diagnostic(source)
}
fn row_path(index: usize, field: &str) -> Vec<String> {
    vec![
        "build".into(),
        "configurations".into(),
        index.to_string(),
        field.into(),
    ]
}
fn alternative_path(domain: &str, index: usize, field: &str) -> Vec<String> {
    vec![
        "build".into(),
        "modules".into(),
        domain.into(),
        "alternatives".into(),
        index.to_string(),
        field.into(),
    ]
}
fn named(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn same_case(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}

/// The location adapter stays part of the bounded parser phase. Excess rows are
/// diagnosed at their enclosing array without retaining an unbounded path index.
pub(super) fn locations(data: &Value, paths: &mut Vec<Vec<String>>) {
    for field in ["schema", "features", "configurations", "modules"] {
        paths.push(vec!["build".into(), field.into()]);
    }
    if let Some(build) = data.get("build") {
        if let Some(features) = build.get("features").and_then(Value::as_array) {
            paths.extend(
                (0..features.len().min(MAX_FEATURES))
                    .map(|i| vec!["build".into(), "features".into(), i.to_string()]),
            );
        }
        if let Some(rows) = build.get("configurations").and_then(Value::as_array) {
            for (i, row) in rows.iter().take(MAX_CONFIGURATIONS).enumerate() {
                for field in ["name", "target", "profile", "features"] {
                    paths.push(row_path(i, field));
                }
                if let Some(features) = row.get("features").and_then(Value::as_array) {
                    for j in 0..features.len().min(MAX_FEATURES) {
                        paths.push(child(&row_path(i, "features"), &j.to_string()));
                    }
                }
            }
        }
        if let Some(modules) = build.get("modules").and_then(Value::as_table) {
            for (domain, module) in modules.iter().take(MAX_MODULES) {
                paths.push(vec![
                    "build".into(),
                    "modules".into(),
                    domain.clone(),
                    "alternatives".into(),
                ]);
                if let Some(rows) = module.get("alternatives").and_then(Value::as_array) {
                    for i in 0..rows.len().min(MAX_CONFIGURATIONS) {
                        for field in ["configuration", "path"] {
                            paths.push(alternative_path(domain, i, field));
                        }
                    }
                }
            }
        }
    }
}
