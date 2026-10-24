//! TOML 1.0 validation retains the field path, expectation and original value.
use super::diagnostics as d;
use rava_host::toml_locations::Locations;
use rava_source::{
    Diagnostic, SourceSnapshot, Span,
    diagnostic::{Explanation, FactValue, Reason, SourceEdit},
};
use std::{collections::BTreeMap, sync::Arc};
use toml::{Table, Value};

pub(crate) mod build;
mod dependencies;
use super::external::SourceId;
pub use dependencies::{Dependency, PackageMetadata};

#[derive(Clone, Debug)]
pub struct Manifest {
    pub data: Value,
    pub modules: BTreeMap<String, String>,
    pub standard: Vec<String>,
    pub adapter_identities: BTreeMap<String, serde_json::Value>,
    pub package: Option<PackageMetadata>,
    pub sources: BTreeMap<String, SourceId>,
    pub dependencies: BTreeMap<String, Dependency>,
    /// Design 61's `[native]` table: declaration files and every native input.
    pub native: Option<NativeTable>,
    snapshot: Option<SourceSnapshot>,
    locations: Arc<Locations>,
}
/// Design 61 section 2: the package's native declarations and the complete
/// explicit list of native inputs, with no globs or directory discovery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeTable {
    pub declarations: Vec<String>,
    pub inputs: Vec<String>,
}
pub const MAX_NATIVE_DECLARATIONS: usize = 256;
pub const MAX_NATIVE_INPUTS: usize = 4096;
#[derive(Debug)]
struct Invalid {
    path: Vec<String>,
    reason: Reason,
    expected: String,
    observed: String,
    alternatives: Vec<String>,
    external: Option<String>,
    service: Option<rava_services::configuration::ConfigError>,
    previous: Option<Vec<String>>,
    key: bool,
}
impl Invalid {
    fn value(
        path: &[String],
        expected: impl Into<String>,
        observed: impl Into<String>,
    ) -> Box<Self> {
        Box::new(Self {
            path: path.to_vec(),
            reason: Reason::ManifestValue,
            expected: expected.into(),
            observed: observed.into(),
            alternatives: vec![],
            external: None,
            service: None,
            previous: None,
            key: false,
        })
    }
    fn choices(mut self: Box<Self>, choices: &[&str]) -> Box<Self> {
        self.alternatives = choices.iter().map(|s| (*s).into()).collect();
        self
    }
    fn external(path: &[String], operation: &str, detail: String) -> Box<Self> {
        let mut e = Self::value(path, operation, "configuration rejected");
        e.reason = Reason::ManifestAdapter;
        e.external = Some(detail);
        e
    }
    fn service(error: rava_services::configuration::ConfigError) -> Box<Self> {
        let mut invalid = Self::value(
            &error.path,
            "provider configuration",
            "invalid configuration",
        );
        invalid.service = Some(error);
        invalid
    }
    fn diagnostic(self, source: &SourceSnapshot) -> Diagnostic {
        let mut paths = vec![self.path.clone()];
        paths.extend(self.previous.iter().cloned());
        let locations = Locations::parse(source.text(), &paths);
        let span = locations.span(source, &self.path, self.key);
        if let Some(error) = self.service {
            let mut diagnostic = error.diagnostic("E_MANIFEST");
            if let Some(span) = span {
                diagnostic.labels.push(rava_source::Label {
                    span,
                    message: "This configuration field needs attention.".into(),
                    primary: true,
                });
                if let Some(e) = &mut diagnostic.explanation {
                    for fact in &mut e.facts {
                        fact.origin = Some(span);
                    }
                }
            }
            return diagnostic;
        }
        let display = if self.path.is_empty() {
            "manifest".into()
        } else {
            self.path.join(" → ")
        };
        let mut e = Explanation::new(self.reason);
        e.fact(
            FactValue::Selection {
                path: display.clone(),
                segment: self.path.len().saturating_sub(1),
                owner: "manifest".into(),
                traversed: self.path.clone(),
            },
            span,
        );
        d::requirement(&mut e, "R065", &self.expected, span);
        e.fact(
            FactValue::Syntax {
                expected: vec![self.expected.clone()],
                found: self.observed.clone(),
            },
            span,
        );
        if !self.alternatives.is_empty() {
            e.fact(
                FactValue::Alternatives {
                    namespace: "manifest field or value".into(),
                    owner: Some(display.clone()),
                    names: self.alternatives.clone(),
                },
                span,
            );
        }
        let missing = self.reason == Reason::ManifestMissing;
        // The nearest accepted name, for a name that is close to one: `grant` → `grants`.
        let nearest = self.path.last().filter(|_| !missing).and_then(|written| {
            self.alternatives
                .iter()
                .map(|name| (edit_distance(written, name), name))
                .filter(|(distance, _)| *distance > 0 && *distance <= (written.len() / 3).max(1))
                .min()
                .map(|(_, name)| name.clone())
        });
        let help = if missing {
            format!(
                "Add `{}` to this section as {}.",
                self.path.last().map(String::as_str).unwrap_or("field"),
                self.expected
            )
        } else if let Some(detail) = self.external {
            e.fact(
                FactValue::External {
                    operation: self.expected.clone(),
                    detail: detail.clone(),
                },
                span,
            );
            detail
        } else if !self.alternatives.is_empty() {
            format!(
                "{}Accepted here: {}.",
                nearest
                    .as_ref()
                    .map_or_else(String::new, |name| format!("Did you mean `{name}`? ")),
                self.alternatives
                    .iter()
                    .map(|s| format!("`{s}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            format!(
                "Found {}. Update this manifest entry to satisfy the requirement.",
                self.observed
            )
        };
        let mut diagnostic = d::finish(
            "E_MANIFEST",
            "R065",
            if missing {
                format!("The manifest is missing `{display}`.")
            } else if let Some(name) = &nearest {
                format!(
                    "`{display}` is not a name this manifest accepts here; did you mean `{name}`?"
                )
            } else {
                format!("`{display}` needs {}.", self.expected)
            },
            span,
            e,
            help,
        );
        if let Some(previous) = self.previous
            && let Some(previous) = locations.span(source, &previous, self.key)
        {
            d::related(&mut diagnostic, previous, "The earlier value is here.");
        }
        if let Some(detail) = locations.unavailable {
            diagnostic
                .notes
                .push(format!("Exact manifest location is unavailable: {detail}"));
        }
        diagnostic
    }
}
/// The number of single-character insertions, deletions and substitutions between two names.
fn edit_distance(a: &str, b: &str) -> usize {
    let b = b.chars().collect::<Vec<_>>();
    let mut row = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.chars().enumerate() {
        let mut previous = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let substitution = previous + usize::from(x != *y);
            previous = row[j + 1];
            row[j + 1] = substitution.min(row[j] + 1).min(row[j + 1] + 1);
        }
    }
    row[b.len()]
}
fn child(path: &[String], key: &str) -> Vec<String> {
    let mut p = path.to_vec();
    p.push(key.into());
    p
}
fn kind(value: Option<&Value>) -> String {
    value
        .map_or("no value", |v| match v {
            Value::String(s) if s.is_empty() => "an empty String",
            Value::String(_) => "a String",
            Value::Integer(_) => "an Int",
            Value::Float(_) => "a floating-point value",
            Value::Boolean(_) => "a Bool",
            Value::Datetime(_) => "a date/time",
            Value::Array(_) => "an array",
            Value::Table(_) => "a table",
        })
        .into()
}
struct Section<'a> {
    table: &'a Table,
    path: Vec<String>,
}
impl<'a> Section<'a> {
    fn new(value: &'a Value, path: Vec<String>) -> Result<Self, Box<Invalid>> {
        Ok(Self {
            table: value
                .as_table()
                .ok_or_else(|| Invalid::value(&path, "a table", kind(Some(value))))?,
            path,
        })
    }
    fn nested(&self, key: &str) -> Result<Self, Box<Invalid>> {
        Self::new(&self.table[key], child(&self.path, key))
    }
    fn fields(&self, required: &[&str], optional: &[&str]) -> Result<(), Box<Invalid>> {
        let accepted = required.iter().chain(optional).copied().collect::<Vec<_>>();
        for key in required {
            if !self.table.contains_key(*key) {
                let mut e = Invalid::value(
                    &child(&self.path, key),
                    match *key {
                        "project" | "grants" => "a table",
                        "maximum_bytes"
                        | "maximum_tasks"
                        | "maximum_cells"
                        | "timeout_nanoseconds" => "a positive integer",
                        "operations" | "endpoints" => "a nonempty String array",
                        "exports" => "an array of mapped module domains",
                        _ => "a nonempty String",
                    },
                    "no field",
                );
                e.reason = Reason::ManifestMissing;
                return Err(e);
            }
        }
        for key in self.table.keys() {
            if !accepted.contains(&key.as_str()) {
                let mut e = Invalid::value(&child(&self.path, key), "a recognized field name", key)
                    .choices(&accepted);
                e.reason = Reason::ManifestUnknown;
                e.key = true;
                return Err(e);
            }
        }
        Ok(())
    }
    fn invalid(&self, key: &str, expected: &str, observed: impl Into<String>) -> Box<Invalid> {
        Invalid::value(&child(&self.path, key), expected, observed)
    }
    fn string(&self, key: &str) -> Result<&'a str, Box<Invalid>> {
        self.table
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && !s.contains('\0'))
            .ok_or_else(|| {
                self.invalid(
                    key,
                    "a nonempty String without a zero byte",
                    kind(self.table.get(key)),
                )
            })
    }
    fn positive(&self, key: &str) -> Result<i64, Box<Invalid>> {
        self.table
            .get(key)
            .and_then(Value::as_integer)
            .filter(|n| *n > 0)
            .ok_or_else(|| {
                self.invalid(
                    key,
                    "a positive integer",
                    self.table
                        .get(key)
                        .and_then(Value::as_integer)
                        .map_or_else(|| kind(self.table.get(key)), |n| n.to_string()),
                )
            })
    }
    fn strings(&self, key: &str) -> Result<Vec<&'a str>, Box<Invalid>> {
        let path = child(&self.path, key);
        let values = self
            .table
            .get(key)
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                self.invalid(key, "a nonempty String array", kind(self.table.get(key)))
            })?;
        let mut result = Vec::new();
        for (i, v) in values.iter().enumerate() {
            let p = child(&path, &i.to_string());
            let s = v
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| Invalid::value(&p, "a nonempty String", kind(Some(v))))?;
            if let Some(previous) = result.iter().position(|v| *v == s) {
                let mut e = Invalid::value(&p, "a value listed only once", "a repeated value");
                e.previous = Some(child(&path, &previous.to_string()));
                return Err(e);
            }
            result.push(s);
        }
        Ok(result)
    }
}
pub fn domain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 1024
        && name.split('.').all(|part| {
            part.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}
impl Manifest {
    pub(super) fn span(&self, source: &SourceSnapshot, path: &[&str], key: bool) -> Option<Span> {
        self.locations.span(
            source,
            &path.iter().map(|s| (*s).into()).collect::<Vec<_>>(),
            key,
        )
    }
    pub(in crate::package) fn location_accounting(&self) -> (&impl serde::Serialize, usize) {
        (&*self.locations, self.locations.storage_headers())
    }
    /// The language the package selects with `[project] language`, which
    /// validation admitted.
    pub fn language(&self) -> rava_core::LanguageProfile {
        self.data
            .get("project")
            .and_then(|project| project.get("language"))
            .and_then(|language| language.as_str())
            .and_then(rava_core::LanguageProfile::from_language)
            .unwrap_or_default()
    }
    pub fn parse(source: &SourceSnapshot) -> Result<Self, Diagnostic> {
        Self::parse_with_build(source, false)
    }
    fn parse_with_build(source: &SourceSnapshot, allow_build: bool) -> Result<Self, Diagnostic> {
        let data: Value = source.text().parse().map_err(|error: toml::de::Error| {
            let span = source
                .span(error.span().unwrap_or(0..0))
                .unwrap_or_else(|_| source.span(0..0).unwrap());
            let mut e = Explanation::new(Reason::ManifestSyntax);
            e.fact(
                FactValue::Document {
                    format: "TOML 1.0".into(),
                    context: "package manifest".into(),
                },
                Some(span),
            );
            e.fact(
                FactValue::External {
                    operation: "parse manifest".into(),
                    detail: error.message().into(),
                },
                Some(span),
            );
            d::finish(
                "E_MANIFEST",
                "R065",
                "This manifest entry is not valid TOML.",
                Some(span),
                e,
                error.message(),
            )
        })?;
        let modules = Self::validate(&data, allow_build).map_err(|e| (*e).diagnostic(source))?;
        let standard = Self::standard(&data).map_err(|e| (*e).diagnostic(source))?;
        let adapter_identities = Self::adapters(&data).map_err(|e| (*e).diagnostic(source))?;
        let native = Self::native(&data).map_err(|e| (*e).diagnostic(source))?;
        let (package, sources, dependencies) =
            dependencies::parse(&data, &modules).map_err(|e| (*e).diagnostic(source))?;
        let mut paths = vec![vec!["modules".into()]];
        paths.extend(
            modules
                .keys()
                .take(super::MAX_MODULES)
                .map(|name| vec!["modules".into(), name.clone()]),
        );
        paths.push(vec!["standard".into(), "modules".into()]);
        paths.extend(
            (0..standard.len())
                .map(|index| vec!["standard".into(), "modules".into(), index.to_string()]),
        );
        dependencies::locations(&data, &mut paths);
        if allow_build {
            build::locations(&data, &mut paths);
        }
        if let Some(table) = &native {
            for (key, values) in [
                ("declarations", &table.declarations),
                ("inputs", &table.inputs),
            ] {
                paths.push(vec!["native".into(), key.into()]);
                paths.extend(
                    (0..values.len())
                        .map(|index| vec!["native".into(), key.into(), index.to_string()]),
                );
            }
        }
        let locations = Arc::new(Locations::parse(source.text(), &paths));
        Ok(Self {
            data,
            modules,
            standard,
            adapter_identities,
            package,
            sources,
            dependencies,
            native,
            snapshot: Some(source.clone()),
            locations,
        })
    }
    pub(super) fn standalone() -> Self {
        Self {
            data: Value::Table(Table::new()),
            modules: BTreeMap::new(),
            standard: vec![],
            adapter_identities: BTreeMap::new(),
            package: None,
            sources: BTreeMap::new(),
            dependencies: BTreeMap::new(),
            native: None,
            snapshot: None,
            locations: Arc::new(Locations::parse("", &[])),
        }
    }
    /// Design 61's `[native]` table: contained relative paths, no globs, no
    /// repeats, every declaration also an input, within the table's bounds.
    fn native(data: &Value) -> Result<Option<NativeTable>, Box<Invalid>> {
        let Some(value) = data.get("native") else {
            return Ok(None);
        };
        let section = Section::new(value, vec!["native".into()])?;
        section.fields(&["declarations", "inputs"], &[])?;
        let mut lists = Vec::new();
        for (key, maximum) in [
            ("declarations", MAX_NATIVE_DECLARATIONS),
            ("inputs", MAX_NATIVE_INPUTS),
        ] {
            let values = section.strings(key)?;
            if values.len() > maximum {
                return Err(section.invalid(
                    key,
                    &format!("at most {maximum} paths"),
                    format!("{} paths", values.len()),
                ));
            }
            for (index, path) in values.iter().enumerate() {
                let contained = path.len() <= 4096
                    && !path.starts_with('/')
                    && !path.contains(['\\', '\0', '*', '?', '['])
                    && path.split('/').all(|part| !matches!(part, "" | "." | ".."));
                if !contained {
                    return Err(Invalid::value(
                        &["native".into(), key.into(), index.to_string()],
                        "a contained relative path without globs",
                        *path,
                    ));
                }
            }
            lists.push(values.into_iter().map(str::to_string).collect::<Vec<_>>());
        }
        let inputs = lists.pop().expect("inputs");
        let declarations = lists.pop().expect("declarations");
        for (index, declaration) in declarations.iter().enumerate() {
            if !inputs.contains(declaration) {
                return Err(Invalid::value(
                    &["native".into(), "declarations".into(), index.to_string()],
                    "a declaration path that is also listed in native.inputs",
                    declaration.as_str(),
                ));
            }
        }
        Ok(Some(NativeTable {
            declarations,
            inputs,
        }))
    }
    fn standard(data: &Value) -> Result<Vec<String>, Box<Invalid>> {
        let Some(value) = data.get("standard") else {
            return Ok(vec![]);
        };
        let section = Section::new(value, vec!["standard".into()])?;
        section.fields(&["modules"], &[])?;
        let value = section.table.get("modules");
        let values = value.and_then(Value::as_array).ok_or_else(|| {
            section.invalid(
                "modules",
                "an array of standard catalog domain names",
                kind(value),
            )
        })?;
        if values.len() > crate::standard::MAX_MODULES {
            return Err(section.invalid(
                "modules",
                "at most 64 standard module names",
                "too many standard modules",
            ));
        }
        let mut selected = BTreeMap::new();
        let mut result = Vec::new();
        for (index, value) in values.iter().enumerate() {
            let path = vec!["standard".into(), "modules".into(), index.to_string()];
            let domain = value.as_str().ok_or_else(|| {
                Invalid::value(
                    &path,
                    "a standard catalog domain name String",
                    kind(Some(value)),
                )
            })?;
            if !crate::standard::is_catalog_domain(domain) {
                return Err(Invalid::value(
                    &path,
                    "a domain in this toolchain's standard catalog",
                    domain,
                ));
            }
            if let Some(previous) = selected.insert(domain, index) {
                let mut error = Invalid::value(&path, "a unique standard module name", domain);
                error.previous = Some(vec![
                    "standard".into(),
                    "modules".into(),
                    previous.to_string(),
                ]);
                return Err(error);
            }
            result.push(domain.to_string());
        }
        result.sort();
        Ok(result)
    }
    /// The edit to this manifest, whose text is `source`, that admits the bundled module `domain`,
    /// with the TOML to show for it. An existing `[standard]` list gains the name after its last
    /// entry; without the table, one is appended to the file.
    pub(super) fn standard_admission(
        &self,
        source: &SourceSnapshot,
        domain: &str,
    ) -> Option<(String, SourceEdit)> {
        let quoted = |name: &str| format!("\"{name}\"");
        let Some(listed) = self
            .data
            .get("standard")
            .and_then(|standard| standard.get("modules"))
            .and_then(Value::as_array)
        else {
            let text = source.text();
            let end = text.len();
            let gap = if text.is_empty() || text.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let table = format!("[standard]\nmodules = [{}]", quoted(domain));
            return Some((
                table.clone(),
                SourceEdit {
                    span: source.span(end..end).ok()?,
                    replacement: format!("{gap}{table}\n"),
                },
            ));
        };
        let names = listed
            .iter()
            .filter_map(Value::as_str)
            .chain([domain])
            .map(quoted)
            .collect::<Vec<_>>();
        let shown = format!("modules = [{}]", names.join(", "));
        let edit = match listed.len() {
            0 => SourceEdit {
                span: self.span(source, &["standard", "modules"], false)?,
                replacement: format!("[{}]", quoted(domain)),
            },
            n => {
                let last = self.span(
                    source,
                    &["standard", "modules", &(n - 1).to_string()],
                    false,
                )?;
                let end = last.range().end;
                SourceEdit {
                    span: source.span(end..end).ok()?,
                    replacement: format!(", {}", quoted(domain)),
                }
            }
        };
        Some((shown, edit))
    }
    pub(super) fn standard_span(&self, source: &SourceSnapshot, domain: &str) -> Option<Span> {
        let index = self
            .data
            .get("standard")?
            .get("modules")?
            .as_array()?
            .iter()
            .position(|value| value.as_str() == Some(domain))?;
        self.span(source, &["standard", "modules", &index.to_string()], false)
    }
    fn adapters(data: &Value) -> Result<BTreeMap<String, serde_json::Value>, Box<Invalid>> {
        let json = serde_json::to_value(data).map_err(|e| {
            Invalid::external(&[], "serialize manifest configuration", e.to_string())
        })?;
        if let Some(grants) = data.get("grants").and_then(Value::as_table) {
            for (name, value) in grants {
                if value.get("kind").and_then(Value::as_str) == Some("provider") {
                    rava_services::provider::ProviderRequest::from_manifest(&json, name)
                        .map_err(Invalid::service)?;
                }
            }
        }
        let mut identities = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        if let Some(adapters) = data.get("adapters").and_then(Value::as_table) {
            for (name, value) in adapters {
                let t = Section::new(value, vec!["adapters".into(), name.clone()])?;
                let grant = t.string("grant")?;
                if let Some(previous) = bindings.insert(grant, name) {
                    let mut e = t.invalid(
                        "grant",
                        "a provider grant with one adapter configuration",
                        format!("`{grant}` is also used by `{previous}`"),
                    );
                    e.reason = Reason::ManifestReference;
                    e.previous = Some(vec!["adapters".into(), previous.clone(), "grant".into()]);
                    return Err(e);
                }
                let implementation = t.string("implementation")?;
                let version = t.string("version")?;
                let config = t
                    .table
                    .get("config")
                    .map(serde_json::to_value)
                    .transpose()
                    .map_err(|e| {
                        Invalid::external(&t.path, "serialize adapter configuration", e.to_string())
                    })?;
                let ops =
                    Section::new(&data["grants"][grant], vec!["grants".into(), grant.into()])?
                        .strings("operations")?;
                let checked =
                    rava_services::configure(implementation, version, config.as_ref(), &ops)
                        .map_err(|e| Invalid::service(e.at(&t.path)))?;
                identities.insert(name.clone(), serde_json::json!({"implementation":implementation,"version":version,"grant":grant,"schema":checked.descriptor.map(|d|d.schema),"availability":checked.descriptor.map_or("unavailable",|d|d.availability.name()),"configuration_fingerprint":checked.fingerprint}));
            }
        }
        Ok(identities)
    }
    fn validate(data: &Value, allow_build: bool) -> Result<BTreeMap<String, String>, Box<Invalid>> {
        let root = Section::new(data, vec![])?;
        let ordinary = [
            "modules",
            "adapters",
            "standard",
            "package",
            "sources",
            "dependencies",
        ];
        let configured = [
            "modules",
            "adapters",
            "standard",
            "package",
            "sources",
            "dependencies",
            "build",
            "native",
        ];
        root.fields(
            &["project", "grants"],
            if allow_build { &configured } else { &ordinary },
        )?;
        let project = root.nested("project")?;
        project.fields(&["name", "language", "unicode", "markdown"], &[])?;
        project.string("name")?;
        let language = project.string("language")?;
        let Some(profile) = rava_core::LanguageProfile::from_language(language) else {
            return Err(project
                .invalid("language", "a supported language version", language)
                .choices(&["0.0.1", "0.0.2", "0.0.3"]));
        };
        for (key, expected) in [
            ("unicode", "16.0.0"),
            ("markdown", "commonmark-0.31.2-safe"),
        ] {
            let value = project.string(key)?;
            if value != expected {
                return Err(project
                    .invalid(key, "a supported profile", value)
                    .choices(&[expected]));
            }
        }
        let grants = root.nested("grants")?;
        for (name, value) in grants.table {
            if name.trim().is_empty() {
                let mut e = grants.invalid(name, "a nonempty grant name", "an empty name");
                e.key = true;
                return Err(e);
            }
            let t = Section::new(value, child(&grants.path, name))?;
            match t.string("kind")? {
                kind @ ("file-read" | "file-write") => {
                    let required = if kind == "file-read" {
                        vec!["kind", "root", "maximum_bytes"]
                    } else {
                        vec!["kind", "root", "maximum_bytes", "persistence"]
                    };
                    let optional = if kind == "file-write" {
                        &["maximum_entries", "remove"][..]
                    } else {
                        &["maximum_entries"][..]
                    };
                    t.fields(&required, optional)?;
                    t.string("root")?;
                    t.positive("maximum_bytes")?;
                    if t.table.contains_key("maximum_entries") {
                        t.positive("maximum_entries")?;
                    }
                    if let Some(v) = t.table.get("remove")
                        && v.as_bool().is_none()
                    {
                        return Err(t.invalid("remove", "a Boolean", v.to_string()));
                    }
                    if kind == "file-write"
                        && !["accepted", "written", "durable"].contains(&t.string("persistence")?)
                    {
                        return Err(t
                            .invalid(
                                "persistence",
                                "a supported persistence mode",
                                t.string("persistence")?,
                            )
                            .choices(&["accepted", "written", "durable"]));
                    }
                }
                "application_urls" => {
                    t.fields(&["kind", "root", "maximum_bytes"], &[])?;
                    rava_format::markup::namespace(t.string("root")?).map_err(|_| {
                        t.invalid(
                            "root",
                            "an application URL namespace",
                            "an invalid namespace",
                        )
                    })?;
                    let maximum = t.positive("maximum_bytes")?;
                    if maximum > 4096 {
                        return Err(t.invalid(
                            "maximum_bytes",
                            "at most 4096 bytes",
                            maximum.to_string(),
                        ));
                    }
                }
                "task" => {
                    t.fields(&["kind", "maximum_tasks"], &[])?;
                    t.positive("maximum_tasks")?;
                }
                "state" => {
                    t.fields(&["kind", "maximum_cells"], &[])?;
                    t.positive("maximum_cells")?;
                }
                "clock" => t.fields(&["kind"], &[])?,
                "console" if profile >= rava_core::LanguageProfile::V0_2 => {
                    t.fields(&["kind", "maximum_bytes"], &[])?;
                    t.positive("maximum_bytes")?;
                }
                // Design 54: selected environment variables, from 0.0.2.
                "environment" if profile >= rava_core::LanguageProfile::V0_2 => {
                    t.fields(&["kind", "names", "maximum_bytes"], &[])?;
                    for name in t.strings("names")? {
                        if name.is_empty()
                            || !name.bytes().enumerate().all(|(i, b)| {
                                b.is_ascii_alphabetic() || b == b'_' || i > 0 && b.is_ascii_digit()
                            })
                        {
                            return Err(t.invalid(
                                "names",
                                "environment variable names",
                                "an invalid variable name",
                            ));
                        }
                    }
                    t.positive("maximum_bytes")?;
                }
                "provider" => {
                    t.fields(
                        &[
                            "kind",
                            "operations",
                            "endpoints",
                            "credential_env",
                            "maximum_bytes",
                            "timeout_nanoseconds",
                        ],
                        &[],
                    )?;
                    t.strings("operations")?;
                    let env = t.string("credential_env")?;
                    if !env.bytes().enumerate().all(|(i, b)| {
                        b.is_ascii_alphabetic() || b == b'_' || i > 0 && b.is_ascii_digit()
                    }) {
                        return Err(t.invalid(
                            "credential_env",
                            "an environment variable name",
                            "an invalid variable name",
                        ));
                    }
                    t.positive("maximum_bytes")?;
                    t.positive("timeout_nanoseconds")?;
                    for (i, endpoint) in t.strings("endpoints")?.into_iter().enumerate() {
                        rava_services::provider::origin(endpoint).map_err(|e| {
                            Invalid::service(
                                e.with_path(child(&child(&t.path, "endpoints"), &i.to_string())),
                            )
                        })?;
                    }
                }
                other => {
                    let mut kinds = vec![
                        "file-read",
                        "file-write",
                        "application_urls",
                        "task",
                        "state",
                        "clock",
                        "provider",
                    ];
                    if profile >= rava_core::LanguageProfile::V0_2 {
                        kinds.push("environment");
                        kinds.push("console");
                    }
                    return Err(t
                        .invalid("kind", "a supported grant kind", other)
                        .choices(&kinds));
                }
            }
        }
        if let Some(value) = root.table.get("adapters") {
            for (name, value) in Section::new(value, vec!["adapters".into()])?.table {
                let t = Section::new(value, vec!["adapters".into(), name.clone()])?;
                t.fields(&["implementation", "version", "grant"], &["config"])?;
                t.string("implementation")?;
                let version = t.string("version")?;
                if version == "latest" || version.contains(['*', '^', '~', '>', '<']) {
                    return Err(t.invalid("version", "one pinned adapter version", version));
                }
                let grant = t.string("grant")?;
                if grants
                    .table
                    .get(grant)
                    .and_then(Value::as_table)
                    .and_then(|t| t.get("kind"))
                    .and_then(Value::as_str)
                    != Some("provider")
                {
                    let mut e = t.invalid(
                        "grant",
                        "an existing provider grant",
                        format!("`{grant}` is not a provider grant"),
                    );
                    e.reason = Reason::ManifestReference;
                    e.alternatives = grants
                        .table
                        .iter()
                        .filter(|(_, v)| v.get("kind").and_then(Value::as_str) == Some("provider"))
                        .map(|(k, _)| k.clone())
                        .collect();
                    return Err(e);
                }
            }
        }
        let mut modules = BTreeMap::new();
        if let Some(value) = root.table.get("modules") {
            let section = Section::new(value, vec!["modules".into()])?;
            for (name, value) in section.table {
                if !domain_name(name) {
                    let mut e = section.invalid(name, "a domain path of at most 1024 bytes whose dot-separated parts start with an ASCII capital and contain only letters, digits or underscores", name);
                    e.key = true;
                    return Err(e);
                }
                let path = value.as_str().filter(|s| !s.is_empty()).ok_or_else(|| {
                    section.invalid(name, "a nonempty module path String", kind(Some(value)))
                })?;
                modules.insert(name.clone(), path.into());
            }
        }
        Ok(modules)
    }
}

#[cfg(test)]
mod evidence_tests {
    use super::*;
    #[test]
    fn foreign_adapter_failure_keeps_the_operation_and_selected_field() {
        let source = rava_source::SourceStore::default()
            .add(
                "rava.toml",
                b"[adapters.main]\nconfig = 1\n",
                rava_source::SourceLimit::default(),
            )
            .unwrap();
        let d = Invalid::external(
            &["adapters".into(), "main".into(), "config".into()],
            "serialize adapter configuration",
            "unsupported configuration value".into(),
        )
        .diagnostic(&source);
        let e = d.explanation.as_ref().unwrap();
        assert_eq!(e.reason, Reason::ManifestAdapter);
        e.validate().unwrap();
        assert_eq!(source.slice(d.labels[0].span).unwrap(), "1");
        assert!(e.facts.iter().any(|f| matches!(&f.value, FactValue::External { operation, detail } if operation == "serialize adapter configuration" && detail == "unsupported configuration value")));
    }
}
