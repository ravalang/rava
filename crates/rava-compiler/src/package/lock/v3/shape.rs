use super::*;

pub(super) fn lock(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    value.fields(&[
        "configuration",
        "configuration_digest",
        "graph",
        "interface_evidence",
        "native",
        "observations",
        "schema",
        "selected_modules",
        "sources",
        "standard",
        "version",
    ])?;
    need(
        value.field("schema")?.ascii()? == "rava.lock" && value.field("version")?.number()? == 3,
        "unsupported lock schema or version",
    )?;
    configuration(value.field("configuration")?, budget)?;
    let configuration_digest = digest(value.field("configuration_digest")?)?;
    let graph = value.field("graph")?;
    graph_shape(graph, budget)?;
    need(
        digest(graph.field("selected_build_configuration_digest")?)? == configuration_digest,
        "lock and graph select different configurations",
    )?;
    native_rows(value.field("native")?, budget)?;
    observation_rows(value.field("observations")?, budget)?;
    let sources = value.field("sources")?;
    ordered_digest_rows(sources, "instance", 256)?;
    need(
        sources.count() > 0,
        "lock needs its application source index",
    )?;
    for source in sources.array()? {
        source.fields(&["files", "generated", "instance", "manifest_digest"])?;
        digest(source.field("manifest_digest")?)?;
        empty(source.field("generated")?)?;
        let files = source.field("files")?;
        // At most 256 mapped modules plus 4,096 native inputs (Design 61).
        ordered_text_rows(files, Some("path"), 256 + 4096, path, budget)?;
        for file in files.array()? {
            file.fields(&["digest", "length", "path"])?;
            digest(file.field("digest")?)?;
            need(
                file.field("length")?.number()? <= MAXIMUM as u64,
                "lock source exceeds source byte bound",
            )?;
        }
    }
    let modules = value.field("selected_modules")?;
    array(modules, 256)?;
    let mut previous = None;
    for row in modules.array()? {
        row.fields(&["module", "path", "source_digest"])?;
        let module = row.field("module")?;
        local_module(module, budget)?;
        let key = module.canonical_bytes();
        need(
            previous.is_none_or(|previous| previous < key),
            "selected modules are duplicated or unordered",
        )?;
        previous = Some(key);
        digest(row.field("source_digest")?)?;
        checked_text(row.field("path")?, 4096, path, budget)?;
    }
    let evidence = value.field("interface_evidence")?;
    ordered_digest_rows(evidence, "instance", 256)?;
    for row in evidence.array()? {
        row.fields(&[
            "all_sources_digest",
            "checked_contexts",
            "common_interface_digest",
            "compiler_digest",
            "configuration_family_digest",
            "instance",
        ])?;
        for name in [
            "all_sources_digest",
            "common_interface_digest",
            "compiler_digest",
            "configuration_family_digest",
        ] {
            digest(row.field(name)?)?;
        }
        let contexts = row.field("checked_contexts")?;
        array(contexts, 64)?;
        need(
            contexts.count() > 0,
            "interface evidence needs a checked context",
        )?;
        let mut previous = None;
        for context in contexts.array()? {
            let current = digest(context)?;
            need(
                previous.is_none_or(|previous| previous < current),
                "interface contexts are duplicated or unordered",
            )?;
            previous = Some(current);
        }
    }
    standard(value.field("standard")?, budget)
}
fn configuration(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    value.fields(&[
        "engines",
        "expected_standard_bundle_digest",
        "host_build_profile",
        "language_profile",
        "profile",
        "root_configuration",
        "root_features",
        "schema",
        "target",
        "toolchain",
        "version",
    ])?;
    need(
        value.field("schema")?.ascii()? == "rava.build-configuration"
            && value.field("version")?.number()? == 1
            && value.field("host_build_profile")?.ascii()? == "native-host-v1"
            && value.field("engines")?.canonical_bytes() == br#"["native","reference"]"#,
        "unsupported build configuration schema or profile",
    )?;
    digest(value.field("expected_standard_bundle_digest")?)?;
    for name in ["language_profile", "target"] {
        checked_text(
            value.field(name)?,
            4096,
            |current| need(!current.is_empty(), "configuration text is empty"),
            budget,
        )?;
    }
    need(
        matches!(value.field("profile")?.ascii()?, "development" | "release"),
        "unknown build profile",
    )?;
    let name = value.field("root_configuration")?;
    if !name.null() {
        checked_text(
            name,
            64,
            |current| need(!current.is_empty(), "configuration name is empty"),
            budget,
        )?;
    }
    let features = value.field("root_features")?;
    ordered_text_rows(
        features,
        None,
        6,
        |v| need(!v.is_empty(), "empty configuration feature"),
        budget,
    )?;
    need(
        !name.null() || features.count() == 0,
        "features require a named configuration",
    )?;
    let tools = value.field("toolchain")?;
    tools.fields(&[
        "compiler",
        "core_catalog",
        "native_sdk",
        "native_tools",
        "private_bridge",
        "profile_settings",
        "reference_runner",
        "release_version",
        "runtime",
        "rust_toolchain",
        "target_image",
    ])?;
    for name in [
        "compiler",
        "core_catalog",
        "private_bridge",
        "profile_settings",
        "reference_runner",
        "runtime",
        "target_image",
    ] {
        digest(tools.field(name)?)?;
    }
    // A pure toolchain has null Rust and SDK identities and only cc; a native
    // composition (Design 110) names the Rust toolchain and ar, cc, cxx, ranlib.
    let rust = tools.field("rust_toolchain")?;
    let sdk = tools.field("native_sdk")?;
    if rust.null() {
        need(
            sdk.null(),
            "local pure-Rava lock needs its pure toolchain selection",
        )?;
    } else {
        digest(rust)?;
        if !sdk.null() {
            digest(sdk)?;
        }
    }
    checked_text(
        tools.field("release_version")?,
        4096,
        |version| need(!version.is_empty(), "toolchain release version is empty"),
        budget,
    )?;
    let native = tools.field("native_tools")?;
    ordered_text_rows(
        native,
        Some("key"),
        256,
        |v| need(!v.is_empty(), "empty tool key"),
        budget,
    )?;
    let mut keys = Vec::with_capacity(native.count());
    for tool in native.array()? {
        tool.fields(&["digest", "key"])?;
        digest(tool.field("digest")?)?;
        keys.push(tool.field("key")?.ascii()?);
    }
    need(
        if rust.null() {
            keys == ["cc"]
        } else {
            keys == ["ar", "cc", "cxx", "ranlib"]
        },
        "toolchain native tools differ from the pure or native composition selection",
    )?;
    Ok(())
}
/// Design 65 `NativeSelection` rows, one per adapter declaration, ordered by
/// canonical owner and descriptor.
fn native_rows(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    array(value, 256)?;
    let mut previous: Option<(&[u8], &str)> = None;
    for row in value.array()? {
        row.fields(&[
            "admission",
            "closure",
            "descriptor",
            "executable_plan",
            "owner",
            "prerequisites",
            "recipe",
        ])?;
        for name in [
            "admission",
            "closure",
            "executable_plan",
            "prerequisites",
            "recipe",
        ] {
            digest(row.field(name)?)?;
        }
        let owner = row.field("owner")?;
        local_module(owner, budget)?;
        let key = (owner.canonical_bytes(), digest(row.field("descriptor")?)?);
        need(
            previous.is_none_or(|previous| previous < key),
            "native selections are duplicated or unordered",
        )?;
        previous = Some(key);
    }
    Ok(())
}
/// Design 65 `TrustObservation` rows of kind native, ordered by authority and
/// record digest.
fn observation_rows(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    array(value, 256)?;
    let mut previous: Option<(String, &str)> = None;
    for row in value.array()? {
        row.fields(&[
            "authority",
            "kind",
            "next_review",
            "observed_at",
            "record_digest",
        ])?;
        need(
            row.field("kind")?.ascii()? == "native",
            "only native trust observations are supported",
        )?;
        for name in ["next_review", "observed_at"] {
            need(
                rava_source::native::Timestamp::parse(row.field(name)?.ascii()?).is_some(),
                "trust observation times are UTC timestamps",
            )?;
        }
        let authority = text(row.field("authority")?, 128, budget)?;
        need(
            !authority.is_empty(),
            "a trust observation names its authority",
        )?;
        let record = digest(row.field("record_digest")?)?;
        need(
            previous
                .as_ref()
                .is_none_or(|(a, d)| (a.as_str(), *d) < (authority.as_str(), record)),
            "trust observations are duplicated or unordered",
        )?;
        if let Some((old, _)) = previous.replace((authority, record)) {
            budget.used -= old.capacity();
        }
    }
    if let Some((old, _)) = previous {
        budget.used -= old.capacity();
    }
    Ok(())
}
fn local_module(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    value.fields(&["domain", "owner"])?;
    let owner = value.field("owner")?;
    owner.fields(&["instance", "kind"])?;
    need(
        owner.field("kind")?.ascii()? == "local",
        "local lock contains an unsupported module owner",
    )?;
    digest(owner.field("instance")?)?;
    checked_text(
        value.field("domain")?,
        1024,
        |domain| need(!domain.is_empty(), "module domain is empty"),
        budget,
    )?;
    Ok(())
}
pub(super) fn graph_shape(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    value.fields(&[
        "instances",
        "modules",
        "publications",
        "request_digest",
        "root",
        "schema",
        "selected_build_configuration_digest",
        "source_observations",
        "standard_requirements",
        "version",
    ])?;
    need(
        value.field("schema")?.ascii()? == "rava.resolved-graph"
            && value.field("version")?.number()? == 1,
        "unsupported resolved graph schema or version",
    )?;
    for name in [
        "request_digest",
        "root",
        "selected_build_configuration_digest",
    ] {
        digest(value.field(name)?)?;
    }
    empty(value.field("publications")?)?;
    empty(value.field("source_observations")?)?;
    ordered_text_rows(
        value.field("standard_requirements")?,
        None,
        256,
        |v| need(!v.is_empty(), "empty Standard requirement"),
        budget,
    )?;
    let instances = value.field("instances")?;
    // Instance record order is canonical identity order, checked by graph admission.
    array(instances, 256)?;
    need(
        instances.count() > 0,
        "resolved graph needs an application instance",
    )?;
    let mut edges = 0;
    for instance in instances.array()? {
        instance.fields(&[
            "dependencies",
            "digest",
            "kind",
            "local_content_digest",
            "semantic_context",
        ])?;
        need(
            instance.field("kind")?.ascii()? == "local",
            "local lock contains an unsupported instance",
        )?;
        digest(instance.field("digest")?)?;
        digest(instance.field("local_content_digest")?)?;
        let context = instance.field("semantic_context")?;
        context.fields(&["language_profile", "standard_bundle_digest"])?;
        checked_text(
            context.field("language_profile")?,
            4096,
            |profile| need(!profile.is_empty(), "empty semantic profile"),
            budget,
        )?;
        let standard = context.field("standard_bundle_digest")?;
        if !standard.null() {
            digest(standard)?;
        }
        let dependencies = instance.field("dependencies")?;
        ordered_text_rows(
            dependencies,
            Some("alias"),
            64,
            |v| need(!v.is_empty(), "empty dependency alias"),
            budget,
        )?;
        edges += dependencies.count();
        need(edges <= 4096, "resolved graph exceeds its dependency bound")?;
        for edge in dependencies.array()? {
            edge.fields(&["alias", "instance"])?;
            digest(edge.field("instance")?)?;
        }
    }
    let modules = value.field("modules")?;
    array(modules, 256)?;
    let mut previous = None;
    for module in modules.array()? {
        local_module(module, budget)?;
        let key = module.canonical_bytes();
        need(
            previous.is_none_or(|previous| previous < key),
            "graph modules are duplicated or unordered",
        )?;
        previous = Some(key);
    }
    Ok(())
}
fn standard(value: Value<'_>, budget: &mut Budget) -> Result<(), InputError> {
    if value.null() {
        return Ok(());
    }
    value.fields(&[
        "bundle_digest",
        "modules",
        "private_bridge",
        "unicode_profile",
    ])?;
    digest(value.field("bundle_digest")?)?;
    digest(value.field("private_bridge")?)?;
    checked_text(
        value.field("unicode_profile")?,
        4096,
        |profile| need(!profile.is_empty(), "empty Unicode profile"),
        budget,
    )?;
    let modules = value.field("modules")?;
    ordered_text_rows(
        modules,
        Some("domain"),
        256,
        |v| need(!v.is_empty(), "empty Standard domain"),
        budget,
    )?;
    need(
        modules.count() > 0,
        "Standard inputs require their selected closure",
    )?;
    for module in modules.array()? {
        module.fields(&[
            "dependencies",
            "domain",
            "interface_digest",
            "path",
            "source_digest",
        ])?;
        for name in ["interface_digest", "source_digest"] {
            digest(module.field(name)?)?;
        }
        checked_text(module.field("path")?, 4096, path, budget)?;
        ordered_text_rows(
            module.field("dependencies")?,
            None,
            256,
            |v| need(!v.is_empty(), "empty Standard dependency"),
            budget,
        )?;
    }
    Ok(())
}
