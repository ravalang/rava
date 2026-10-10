//! Strict normalized build records and complete path/domain ownership.
use super::*;

pub(super) fn package(
    admission: &LocalAdmission<'_>,
    manifest: Value<'_>,
    files_value: Value<'_>,
    modules: &[ModuleId],
    sources: &mut Vec<ContentModule>,
    total_bytes: &mut u64,
    budget: &mut Budget,
) -> Result<PackageContent, InputError> {
    let declarations = manifest.field("modules")?;
    require(
        declarations.count() <= MAX_MODULES,
        "content exceeds 256 modules",
    )?;
    let native = super::super::native_inputs(manifest.field("native")?, budget)?;
    require(
        files_value.count().saturating_sub(native.len())
            <= MAX_MODULES.saturating_sub(sources.len()),
        "complete content exceeds 256 source files",
    )?;
    let temporary = budget.used();
    let mut files = temporary_vector::<File<'_>>(budget, files_value.count())?;
    let mut native_seen = 0usize;
    let mut previous_path = String::new();
    for value in files_value.array()? {
        value.fields(&["digest", "length", "path"])?;
        let path = value.field("path")?.text(budget)?;
        let length = value.field("length")?.number()?;
        let digest = value.field("digest")?.ascii()?;
        require(
            previous_path.is_empty() || previous_path < path,
            "complete paths must be sorted",
        )?;
        previous_path.clone_from(&path);
        if native.binary_search(&path).is_ok() {
            require(
                relative_path(&path) && crate::identity::valid_digest(digest),
                "invalid native input path or digest",
            )?;
            native_seen += 1;
            continue;
        }
        require(
            relative_path(&path)
                && path.ends_with(".rava")
                && crate::identity::valid_digest(digest),
            "invalid complete source path or digest",
        )?;
        require(
            files.last().is_none_or(|previous| previous.path < path)
                && files
                    .iter()
                    .all(|previous| !same_case(&previous.path, &path)),
            "complete source paths must be unique and sorted without case collisions",
        )?;
        *total_bytes = total_bytes
            .checked_add(length)
            .filter(|sum| *sum <= 16 * 1024 * 1024)
            .ok_or(InputError("content source inventory exceeds 16 MiB"))?;
        files.push(File {
            path,
            length,
            digest,
        });
    }
    require(
        native_seen == native.len(),
        "every native input needs one content file",
    )?;
    drop(native);
    let mut claims = temporary_vector::<Option<usize>>(budget, files.len())?;
    claims.resize(files.len(), None);
    let temporary_charge = budget.used() - temporary;
    let build = manifest.field("build")?;
    let (rows, feature_count) = rows(build, budget)?;
    let mut choices = vector(budget, declarations.count())?;
    let mut previous = "";
    for declaration in declarations.array()? {
        declaration.fields(&["domain", "path"])?;
        let domain_name = declaration.field("domain")?.ascii()?;
        require(
            domain(domain_name) && domain_name > previous,
            "local modules must be sorted unique domains",
        )?;
        require(
            choices.iter().all(|choice: &Choice| {
                !modules[choice.module]
                    .domain
                    .eq_ignore_ascii_case(domain_name)
            }),
            "module domains collide by case",
        )?;
        previous = domain_name;
        let module = modules.iter().position(|module| module.domain == domain_name && matches!(&module.owner, ModuleOwner::Local {instance} if instance == admission.owner)).ok_or(InputError("content module inventory differs from the admitted graph"))?;
        let ordinary = claim(
            declaration.field("path")?,
            module,
            modules,
            &files,
            &mut claims,
            sources,
            budget,
        )?;
        choices.push(Choice {
            module,
            ordinary,
            alternatives: Vec::new(),
        });
    }
    if !build.null() {
        let alternatives = build.field("modules")?;
        require(
            alternatives.count() <= choices.len(),
            "build modules exceed ordinary module count",
        )?;
        let mut previous = "";
        for value in alternatives.array()? {
            value.fields(&["alternatives", "domain"])?;
            let name = value.field("domain")?.ascii()?;
            require(
                name > previous,
                "build module domains must be sorted and unique",
            )?;
            previous = name;
            let choice = choices
                .iter_mut()
                .find(|choice| modules[choice.module].domain == name)
                .ok_or(InputError("build module is absent from ordinary modules"))?;
            let values = value.field("alternatives")?;
            require(
                values.count() == rows.len(),
                "build alternatives must cover every configuration",
            )?;
            choice.alternatives = vector(budget, rows.len())?;
            for (value, row) in values.array()?.zip(&rows) {
                value.fields(&["configuration", "path"])?;
                require(
                    value.field("configuration")?.ascii()? == row.name,
                    "build alternatives must follow the complete sorted row names",
                )?;
                let source = claim(
                    value.field("path")?,
                    choice.module,
                    modules,
                    &files,
                    &mut claims,
                    sources,
                    budget,
                )?;
                choice.alternatives.push(source);
            }
            require(
                choice.alternatives.contains(&choice.ordinary),
                "build alternatives must include the ordinary module path",
            )?;
        }
    }
    require(
        claims.iter().all(Option::is_some),
        "complete source inventory contains an unclaimed file",
    )?;
    package_metadata(manifest.field("package")?, admission, &choices, modules)?;
    // Choice order is the same canonical module order used by the selection.
    choices.sort_unstable_by_key(|choice| choice.module);
    drop(files);
    drop(claims);
    budget.release(temporary_charge);
    Ok(PackageContent {
        instance: digest(budget, admission.owner)?,
        rows,
        choices,
        feature_count,
    })
}
fn claim(
    path: Value<'_>,
    module: usize,
    modules: &[ModuleId],
    files: &[File<'_>],
    claims: &mut [Option<usize>],
    sources: &mut Vec<ContentModule>,
    budget: &mut Budget,
) -> Result<usize, InputError> {
    let path = path.text(budget)?;
    let file_index = files
        .binary_search_by(|file| file.path.cmp(&path))
        .map_err(|_| InputError("mapped module has no complete content file"))?;
    if let Some(index) = claims[file_index] {
        require(
            sources[index].module == modules[module],
            "two domains claim the same complete source path",
        )?;
        let charge = path.capacity();
        drop(path);
        budget.release(charge);
        return Ok(index);
    }
    require(
        sources.len() < MAX_MODULES,
        "complete content exceeds 256 source files",
    )?;
    let file = &files[file_index];
    let index = sources.len();
    sources.push(ContentModule {
        module: copy_module(budget, &modules[module])?,
        path,
        length: file.length,
        digest: Digest::try_from(text(budget, file.digest)?)?,
    });
    claims[file_index] = Some(index);
    Ok(index)
}
fn same_case(a: &str, b: &str) -> bool {
    a.chars()
        .flat_map(char::to_lowercase)
        .eq(b.chars().flat_map(char::to_lowercase))
}
fn named(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn features(value: Value<'_>, declared: Option<Value<'_>>) -> Result<(), InputError> {
    require(value.count() <= 6, "build exceeds six features")?;
    let mut previous = "";
    for name in value.array()? {
        let name = name.ascii()?;
        require(
            named(name) && name > previous,
            "build features must be sorted unique lowercase names",
        )?;
        previous = name;
        if let Some(declared) = declared {
            require(
                declared.array()?.any(|value| value.ascii() == Ok(name)),
                "configuration uses an undeclared feature",
            )?;
        }
    }
    Ok(())
}
fn rows(build: Value<'_>, budget: &mut Budget) -> Result<(Vec<Row>, usize), InputError> {
    if build.null() {
        return Ok((Vec::new(), 0));
    }
    build.fields(&["configurations", "features", "modules", "schema"])?;
    require(
        build.field("schema")?.number()? == 1,
        "unsupported normalized build schema",
    )?;
    let declared = build.field("features")?;
    features(declared, None)?;
    let values = build.field("configurations")?;
    require(values.count() <= 64, "build exceeds 64 configuration rows")?;
    require(
        values.count() > 0,
        "build needs at least one configuration row",
    )?;
    let mut rows = vector::<Row>(budget, values.count())?;
    for value in values.array()? {
        value.fields(&["features", "name", "profile", "target"])?;
        let name = value.field("name")?.ascii()?;
        require(
            named(name) && rows.last().is_none_or(|row| row.name.as_str() < name),
            "configuration names must be sorted unique lowercase names",
        )?;
        let target = value.field("target")?.ascii()?;
        require(
            matches!(target, "aarch64-apple-darwin" | "aarch64-unknown-linux-gnu"),
            "unsupported build target",
        )?;
        let profile = match value.field("profile")?.ascii()? {
            "development" => BuildProfile::Development,
            "release" => BuildProfile::Release,
            _ => return Err(InputError("unsupported build profile")),
        };
        let supplied = value.field("features")?;
        features(supplied, Some(declared))?;
        require(
            !rows.iter().any(|row| {
                row.target == target
                    && row.profile == profile
                    && row.features.len() == supplied.count()
                    && supplied.array().is_ok_and(|mut values| {
                        row.features.iter().all(|feature| {
                            values
                                .next()
                                .is_some_and(|value| value.ascii() == Ok(feature.as_str()))
                        })
                    })
            }),
            "configuration target/profile/features tuples must be distinct",
        )?;
        let mut supplied_features = vector(budget, supplied.count())?;
        for feature in supplied.array()? {
            supplied_features.push(text(budget, feature.ascii()?)?);
        }
        rows.push(Row {
            name: text(budget, name)?,
            target: text(budget, target)?,
            profile,
            features: supplied_features,
        });
    }
    Ok((rows, declared.count()))
}
fn package_metadata(
    value: Value<'_>,
    admission: &LocalAdmission<'_>,
    choices: &[Choice],
    modules: &[ModuleId],
) -> Result<(), InputError> {
    if value.null() {
        return require(
            admission.owner == admission.graph.root(),
            "a dependency needs package metadata",
        );
    }
    value.fields(&["exports", "name", "version"])?;
    require(
        super::super::super::records::package_name(value.field("name")?.ascii()?),
        "invalid local package name",
    )?;
    super::super::super::Version::validate(value.field("version")?.ascii()?)?;
    let mut previous = "";
    for export in value.field("exports")?.array()? {
        let export = export.ascii()?;
        require(
            export > previous
                && choices
                    .iter()
                    .any(|choice| modules[choice.module].domain == export),
            "package exports must name sorted unique mapped domains",
        )?;
        previous = export;
    }
    Ok(())
}
