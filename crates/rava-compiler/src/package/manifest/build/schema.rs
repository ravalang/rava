//! Borrowed schema checks precede retained typed projection.
use super::*;

enum CheckError {
    Invalid(Box<Invalid>),
    Admission(Diagnostic),
}
impl From<Box<Invalid>> for CheckError {
    fn from(error: Box<Invalid>) -> Self {
        Self::Invalid(error)
    }
}
impl From<Diagnostic> for CheckError {
    fn from(error: Diagnostic) -> Self {
        Self::Admission(error)
    }
}
impl CheckError {
    fn diagnostic(self, source: &SourceSnapshot) -> Diagnostic {
        match self {
            Self::Invalid(error) => (*error).diagnostic(source),
            Self::Admission(error) => error,
        }
    }
}
fn bad<T>(error: Box<Invalid>) -> Result<T, CheckError> {
    Err(error.into())
}

fn array<'a>(
    section: &Section<'a>,
    field: &str,
    expected: &str,
) -> Result<&'a [Value], Box<Invalid>> {
    section
        .table
        .get(field)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| section.invalid(field, expected, kind(section.table.get(field))))
}
fn fields(section: &Section<'_>, required: &[&str], optional: &[&str]) -> Result<(), CheckError> {
    for name in required {
        if !section.table.contains_key(*name) {
            let expected = match *name {
                "schema" => "integer build schema 1",
                "features" => "an array of up to six feature names",
                "configurations" => "an array of 1–64 configuration rows",
                "alternatives" => "one alternative for every configuration row",
                _ => "a nonempty String",
            };
            let mut error = section.invalid(name, expected, "no field");
            error.reason = rava_source::diagnostic::Reason::ManifestMissing;
            return bad(error);
        }
    }
    for name in section.table.keys() {
        if !required.iter().chain(optional).any(|field| *field == name) {
            let mut error = section.invalid(name, "a recognized field name", name);
            error.reason = rava_source::diagnostic::Reason::ManifestUnknown;
            error.key = true;
            error.alternatives = required
                .iter()
                .chain(optional)
                .map(|name| (*name).into())
                .collect();
            return bad(error);
        }
    }
    Ok(())
}
fn profile(value: &str) -> Option<BuildProfile> {
    match value {
        "development" => Some(BuildProfile::Development),
        "release" => Some(BuildProfile::Release),
        _ => None,
    }
}
fn features(
    section: &Section<'_>,
    declared: Option<&[Value]>,
    memory: &Memory,
) -> Result<(), CheckError> {
    let values = array(section, "features", "an array of up to six feature names")?;
    if values.len() > MAX_FEATURES {
        return bad(section.invalid(
            "features",
            "at most six feature names",
            values.len().to_string(),
        ));
    }
    for (i, value) in values.iter().enumerate() {
        let index = Index::new(i);
        let path = memory.path(
            section
                .path
                .iter()
                .map(String::as_str)
                .chain(["features", index.text()]),
        )?;
        let name = value.as_str().filter(|name| named(name)).ok_or_else(|| {
            Invalid::value(
                &path,
                "a lowercase ASCII feature name of 1–64 bytes",
                kind(Some(value)),
            )
        })?;
        if let Some(j) = values[..i].iter().position(|v| v.as_str() == Some(name)) {
            let mut error = Invalid::value(&path, "a unique feature name", name);
            error.previous = Some(child(&child(&section.path, "features"), &j.to_string()));
            return bad(error);
        }
        if let Some(declared) = declared {
            if !declared.iter().any(|v| v.as_str() == Some(name)) {
                return bad(Invalid::value(
                    &path,
                    "a feature declared in build.features",
                    name,
                ));
            }
            if i > 0 && values[i - 1].as_str().unwrap() > name {
                return bad(Invalid::value(
                    &path,
                    "feature names in ascending order",
                    name,
                ));
            }
        }
    }
    Ok(())
}
fn validate(
    manifest: &Manifest,
    source: &SourceSnapshot,
    memory: &Memory,
) -> Result<(), CheckError> {
    let Some(value) = manifest.data.get("build") else {
        return Ok(());
    };
    let build = memory.section(source, value, ["build"])?;
    fields(
        &build,
        &["schema", "features", "configurations"],
        &["modules"],
    )?;
    if build.table["schema"].as_integer() != Some(1) {
        return bad(build.invalid(
            "schema",
            "build schema 1",
            build.table["schema"].to_string(),
        ));
    }
    features(&build, None, memory)?;
    let declared = build.table["features"].as_array().unwrap();
    let rows = array(
        &build,
        "configurations",
        "an array of 1–64 configuration rows",
    )?;
    if !(1..=MAX_CONFIGURATIONS).contains(&rows.len()) {
        return bad(build.invalid(
            "configurations",
            "1–64 configuration rows",
            rows.len().to_string(),
        ));
    }
    for (i, value) in rows.iter().enumerate() {
        let index = Index::new(i);
        let row = memory.section(source, value, ["build", "configurations", index.text()])?;
        fields(&row, &["name", "target", "features", "profile"], &[])?;
        let name = row.string("name")?;
        if !named(name) {
            return bad(row.invalid(
                "name",
                "a lowercase ASCII configuration name of 1–64 bytes",
                name,
            ));
        }
        if let Some(j) = rows[..i]
            .iter()
            .position(|v| v["name"].as_str() == Some(name))
        {
            let mut error = row.invalid("name", "a unique configuration name", name);
            error.previous = Some(row_path(j, "name"));
            return bad(error);
        }
        let target = row.string("target")?;
        if !TARGETS.contains(&target) {
            return bad(row
                .invalid("target", "a supported target", target)
                .choices(&TARGETS));
        }
        let selected_profile = row.string("profile")?;
        if profile(selected_profile).is_none() {
            return bad(row
                .invalid("profile", "a supported profile", selected_profile)
                .choices(&["development", "release"]));
        }
        features(&row, Some(declared), memory)?;
        if let Some(j) = rows[..i].iter().position(|v| {
            v["target"] == row.table["target"]
                && v["profile"] == row.table["profile"]
                && v["features"] == row.table["features"]
        }) {
            let mut error = row.invalid("name", "a distinct target, feature set and profile", name);
            error.previous = Some(row_path(j, "name"));
            return bad(error);
        }
    }
    if let Some(value) = build.table.get("modules") {
        let modules = memory.section(source, value, ["build", "modules"])?;
        for (domain, value) in modules.table {
            if !manifest.modules.contains_key(domain) {
                let mut error = modules.invalid(domain, "a domain declared in modules", domain);
                error.key = true;
                return bad(error);
            }
            let module = memory.section(source, value, ["build", "modules", domain])?;
            fields(&module, &["alternatives"], &[])?;
            let alternatives = array(
                &module,
                "alternatives",
                "one alternative for each configuration",
            )?;
            if alternatives.len() != rows.len() {
                return bad(module.invalid(
                    "alternatives",
                    "exactly one alternative for each configuration",
                    alternatives.len().to_string(),
                ));
            }
            for (i, value) in alternatives.iter().enumerate() {
                let index = Index::new(i);
                let alternative = memory.section(
                    source,
                    value,
                    ["build", "modules", domain, "alternatives", index.text()],
                )?;
                fields(&alternative, &["configuration", "path"], &[])?;
                let name = alternative.string("configuration")?;
                if !rows.iter().any(|row| row["name"].as_str() == Some(name)) {
                    let mut error =
                        alternative.invalid("configuration", "a declared configuration name", name);
                    error.alternatives = rows
                        .iter()
                        .map(|v| v["name"].as_str().unwrap().into())
                        .collect();
                    return bad(error);
                }
                if let Some(j) = alternatives[..i]
                    .iter()
                    .position(|v| v["configuration"].as_str() == Some(name))
                {
                    let mut error = alternative.invalid(
                        "configuration",
                        "one path for this configuration",
                        name,
                    );
                    error.previous = Some(alternative_path(domain, j, "configuration"));
                    return bad(error);
                }
                let field = memory.path([
                    "build",
                    "modules",
                    domain,
                    "alternatives",
                    index.text(),
                    "path",
                ])?;
                source_path(alternative.string("path")?, &field)?;
            }
            if !alternatives
                .iter()
                .any(|v| v["path"].as_str() == Some(manifest.modules[domain].as_str()))
            {
                return bad(module.invalid(
                    "alternatives",
                    "an alternative containing the ordinary modules path",
                    &manifest.modules[domain],
                ));
            }
        }
    }
    Ok(())
}
fn source_path(path: &str, field: &[String]) -> Result<(), Box<Invalid>> {
    if !path.ends_with(".rava")
        || path.contains(['\\', '\0'])
        || path.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(Invalid::value(
            field,
            "a contained relative .rava path with ordinary POSIX components",
            path,
        ));
    }
    Ok(())
}

pub(super) fn table(
    manifest: &Manifest,
    source: &SourceSnapshot,
    memory: &Memory,
) -> Result<Option<BuildTable>, Diagnostic> {
    validate(manifest, source, memory).map_err(|e| e.diagnostic(source))?;
    let Some(value) = manifest.data.get("build") else {
        return Ok(None);
    };
    let rows = value["configurations"].as_array().unwrap();
    let features = copy_features(&value["features"], memory)?;
    let mut configurations = memory.vector(rows.len())?;
    for row in rows {
        configurations.push(BuildConfiguration {
            name: memory.text(row["name"].as_str().unwrap())?,
            target: memory.text(row["target"].as_str().unwrap())?,
            features: copy_features(&row["features"], memory)?,
            profile: profile(row["profile"].as_str().unwrap()).unwrap(),
        });
    }
    let values = value.get("modules").and_then(Value::as_table);
    let mut modules = memory.vector(values.map_or(0, |v| v.len()))?;
    if let Some(values) = values {
        for (domain, value) in values {
            let entries = value["alternatives"].as_array().unwrap();
            let mut alternatives = memory.vector(entries.len())?;
            for (index, entry) in entries.iter().enumerate() {
                let name = entry["configuration"].as_str().unwrap();
                let span = {
                    let i = Index::new(index);
                    let field = memory.path([
                        "build",
                        "modules",
                        domain,
                        "alternatives",
                        i.text(),
                        "path",
                    ])?;
                    manifest.locations.span(source, &field, false)
                };
                alternatives.push(BuildAlternative {
                    configuration: configurations
                        .iter()
                        .position(|row| row.name == name)
                        .unwrap(),
                    path: memory.text(entry["path"].as_str().unwrap())?,
                    span,
                    index,
                });
            }
            modules.push(BuildModule {
                domain: memory.text(domain)?,
                alternatives,
            });
        }
    }
    Ok(Some(BuildTable {
        features,
        configurations,
        modules,
    }))
}
fn copy_features(value: &Value, memory: &Memory) -> Result<Vec<String>, Diagnostic> {
    let values = value.as_array().unwrap();
    let mut result = memory.vector(values.len())?;
    for value in values {
        result.push(memory.text(value.as_str().unwrap())?);
    }
    Ok(result)
}

pub(super) fn sources(
    manifest: &Manifest,
    build: Option<&BuildTable>,
    source: &SourceSnapshot,
    memory: &Memory,
) -> Result<Vec<BuildSource>, Diagnostic> {
    if manifest.modules.len() > MAX_MODULES {
        return Err(crate::package::diagnostics::limit(
            "manifest modules",
            MAX_MODULES as u64,
            manifest.modules.len() as u64,
            manifest.span(source, &["modules"], false),
        ));
    }
    for (index, (domain, path)) in manifest.modules.iter().enumerate() {
        let field = memory.path(["modules", domain])?;
        source_path(path, &field).map_err(|e| (*e).diagnostic(source))?;
        if let Some((earlier, _)) = manifest
            .modules
            .iter()
            .take(index)
            .find(|(previous, _)| same_case(previous, domain))
        {
            return Err(duplicate(
                source,
                &["modules".into(), domain.clone()],
                vec!["modules".into(), earlier.clone()],
                "domains distinct under case comparison",
                domain,
            ));
        }
    }
    let mut sources = Vec::new();
    for (domain, path) in &manifest.modules {
        let field = memory.path(["modules", domain])?;
        let at = manifest.locations.span(source, &field, false);
        add_source(&mut sources, domain, path, at, &field, source, memory)?;
    }
    if let Some(build) = build {
        for module in &build.modules {
            for alternative in &module.alternatives {
                let i = Index::new(alternative.index);
                let field = memory.path([
                    "build",
                    "modules",
                    &module.domain,
                    "alternatives",
                    i.text(),
                    "path",
                ])?;
                add_source(
                    &mut sources,
                    &module.domain,
                    &alternative.path,
                    alternative.span,
                    &field,
                    source,
                    memory,
                )?;
            }
        }
    }
    sources.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(sources)
}
fn add_source(
    sources: &mut Vec<BuildSource>,
    domain: &str,
    path: &str,
    at: Option<Span>,
    field: &[String],
    source: &SourceSnapshot,
    memory: &Memory,
) -> Result<(), Diagnostic> {
    if let Some(previous) = sources
        .iter()
        .find(|previous| same_case(&previous.path, path))
    {
        if previous.path == path && previous.domain == domain {
            return Ok(());
        }
        let mut error = invalid(
            source,
            field,
            "source paths with one domain and one spelling under case comparison",
            path,
        );
        if let Some(previous) = previous.span {
            crate::package::diagnostics::related(
                &mut error,
                previous,
                "The earlier source path is here.",
            );
        }
        return Err(error);
    }
    if sources.len() == MAX_MODULES {
        return Err(crate::package::diagnostics::limit(
            "manifest source files",
            MAX_MODULES as u64,
            (sources.len() + 1) as u64,
            at,
        ));
    }
    memory.slot(sources)?;
    sources.push(BuildSource {
        domain: memory.text(domain)?,
        path: memory.text(path)?,
        span: at,
    });
    Ok(())
}
