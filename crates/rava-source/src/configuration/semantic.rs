//! Existing compiler/core, bridge and Standard preimages retain their schemas.
use super::admission::*;
use crate::package_identity::{InputError, document::Value};
fn read<T>(v: Result<T, InputError>) -> Result<T, ConfigurationError> {
    v.map_err(|e| fail(ConfigurationErrorKind::Shape, "semantic inventory", e.0))
}
fn field<'a>(v: Value<'a>, key: &str) -> Result<Value<'a>, ConfigurationError> {
    read(v.field(key))
}
fn number(v: Value<'_>, key: &str, expected: u64) -> Result<(), ConfigurationError> {
    require(
        read(field(v, key)?.number())? == expected,
        "semantic schema",
        "unsupported semantic inventory schema",
    )
}
fn text(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    let n = ledger.used();
    ledger.text(v, "semantic text")?;
    ledger.release(ledger.used() - n);
    Ok(())
}
fn digest(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    let n = ledger.used();
    ledger.digest(v, "semantic digest")?;
    ledger.release(ledger.used() - n);
    Ok(())
}
fn source_rows(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    let rows = read(v.array())?;
    bound("semantic source rows", super::MAX_FILES, v.count())?;
    require(
        v.count() != 0,
        "sources",
        "semantic input retains its source inventory",
    )?;
    let mut previous: Option<String> = None;
    for row in rows {
        read(row.fields(&["bytes", "path", "sha256"]))?;
        read(field(row, "bytes")?.number())?;
        digest(field(row, "sha256")?, ledger)?;
        let path = ledger.text(field(row, "path")?, "semantic path")?;
        require(
            !path.is_empty()
                && !path.contains(['\\', '\0'])
                && path.split('/').all(|p| !matches!(p, "" | "." | "..")),
            "path",
            "semantic path is relative POSIX",
        )?;
        require(
            previous.as_ref().is_none_or(|last| last < &path),
            "sources",
            "semantic paths have distinct canonical order",
        )?;
        if let Some(last) = previous.take() {
            ledger.release(last.capacity());
        }
        previous = Some(path);
    }
    if let Some(last) = previous {
        ledger.release(last.capacity());
    }
    Ok(())
}
pub(super) fn sources(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    read(v.fields(&["schema", "sources"]))?;
    number(v, "schema", 1)?;
    source_rows(field(v, "sources")?, ledger)
}
pub(super) fn bridge(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    let legacy_fields = [
        "bridge_schema",
        "dependencies",
        "signature_table",
        "sources",
        "unicode_data_manifest_digest",
    ];
    let profile_fields = [
        "bridge_schema",
        "dependencies",
        "profiles",
        "signature_table",
        "sources",
        "unicode_data_manifest_digest",
    ];
    // Both exact schema-2 preimages remain readable. The selected compiler's
    // bridge digest still binds the complete bytes, including every profile.
    let has_profiles = v.count() != legacy_fields.len();
    read(v.fields(if has_profiles {
        &profile_fields
    } else {
        &legacy_fields
    }))?;
    number(v, "bridge_schema", 2)?;
    if has_profiles {
        let profiles = field(v, "profiles")?;
        bound("bridge profiles", 256, profiles.count())?;
        for profile in read(profiles.array())? {
            read(profile.fields(&["engines", "module", "profile", "unicode"]))?;
            for key in ["module", "profile", "unicode"] {
                text(field(profile, key)?, ledger)?;
            }
            let engines = field(profile, "engines")?;
            bound(
                "bridge profile engines",
                super::MAX_OBJECTS,
                engines.count(),
            )?;
            for engine in read(engines.array())? {
                read(engine.fields(&["name", "version"]))?;
                text(field(engine, "name")?, ledger)?;
                text(field(engine, "version")?, ledger)?;
            }
        }
    }
    digest(field(v, "unicode_data_manifest_digest")?, ledger)?;
    source_rows(field(v, "sources")?, ledger)?;
    let deps = field(v, "dependencies")?;
    bound("bridge dependencies", super::MAX_OBJECTS, deps.count())?;
    for row in read(deps.array())? {
        read(row.fields(&["bytes", "name", "sha256", "url", "version"]))?;
        read(field(row, "bytes")?.number())?;
        for k in ["name", "url", "version"] {
            text(field(row, k)?, ledger)?;
        }
        digest(field(row, "sha256")?, ledger)?;
    }
    let table = field(v, "signature_table")?;
    read(table.fields(&["bridge_schema", "modules"]))?;
    number(table, "bridge_schema", 2)?;
    let modules = field(table, "modules")?;
    bound("bridge modules", 256, modules.count())?;
    for module in read(modules.array())? {
        read(module.fields(&["module", "operations", "types"]))?;
        text(field(module, "module")?, ledger)?;
        let operations = field(module, "operations")?;
        bound("bridge operations", super::MAX_OBJECTS, operations.count())?;
        for operation in read(operations.array())? {
            read(operation.fields(&[
                "code",
                "effects",
                "intrinsic",
                "name",
                "parameters",
                "result",
            ]))?;
            read(field(operation, "code")?.number())?;
            for k in ["intrinsic", "name", "result"] {
                text(field(operation, k)?, ledger)?;
            }
            for effect in read(field(operation, "effects")?.array())? {
                text(effect, ledger)?;
            }
            for parameter in read(field(operation, "parameters")?.array())? {
                read(parameter.fields(&["label", "type"]))?;
                text(field(parameter, "label")?, ledger)?;
                text(field(parameter, "type")?, ledger)?;
            }
        }
        for ty in read(field(module, "types")?.array())? {
            let kind = read(field(ty, "kind")?.ascii())?;
            let member = match kind {
                "record" => "fields",
                "variant" => "cases",
                "opaque" => "binding",
                _ => {
                    return Err(fail(
                        ConfigurationErrorKind::Shape,
                        "bridge type",
                        "unsupported bridge type kind",
                    ));
                }
            };
            let keys = match member {
                "fields" => ["fields", "kind", "name"],
                "cases" => ["cases", "kind", "name"],
                _ => ["binding", "kind", "name"],
            };
            read(ty.fields(&keys))?;
            text(field(ty, "name")?, ledger)?;
            if kind == "opaque" {
                text(field(ty, "binding")?, ledger)?;
            } else {
                for item in read(field(ty, member)?.array())? {
                    let key = if kind == "record" { "type" } else { "payload" };
                    read(item.fields(&["name", key]))?;
                    text(field(item, "name")?, ledger)?;
                    let value = field(item, key)?;
                    if !value.null() {
                        text(value, ledger)?;
                    }
                }
            }
        }
    }
    Ok(())
}
pub(super) fn standard(v: Value<'_>, ledger: &mut Ledger) -> Result<(), ConfigurationError> {
    read(v.fields(&[
        "bridge_digest",
        "catalog_schema",
        "language_profile",
        "modules",
        "toolchain_version",
        "unicode_data_manifest_digest",
        "unicode_profile",
    ]))?;
    number(v, "catalog_schema", 1)?;
    for k in ["bridge_digest", "unicode_data_manifest_digest"] {
        digest(field(v, k)?, ledger)?;
    }
    for k in ["language_profile", "toolchain_version", "unicode_profile"] {
        text(field(v, k)?, ledger)?;
    }
    let modules = field(v, "modules")?;
    bound("standard modules", 256, modules.count())?;
    for module in read(modules.array())? {
        read(module.fields(&["bytes", "dependencies", "domain", "path", "sha256"]))?;
        read(field(module, "bytes")?.number())?;
        for k in ["domain", "path"] {
            text(field(module, k)?, ledger)?;
        }
        digest(field(module, "sha256")?, ledger)?;
        for dependency in read(field(module, "dependencies")?.array())? {
            text(dependency, ledger)?;
        }
    }
    Ok(())
}
