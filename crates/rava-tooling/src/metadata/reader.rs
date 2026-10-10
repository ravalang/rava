//! Strict schema admission for persisted metadata and consumer handoffs.
use super::{export::SourceMap, *};
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind, valid_digest};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadError {
    Encoding,
    Version,
    Field,
    Reference,
    Source,
    Limit,
}
type Result<T> = std::result::Result<T, ReadError>;
mod identity;
mod retention;
use super::retention::Memory;

// Value's ordinary decoder accepts duplicate keys. Preserve strictness at every
// nesting level before typed validation, including otherwise unknown records.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON with unique object keys")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> std::result::Result<Unique, E> {
                Err(E::custom("integer JSON required"))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<Unique, E> {
                Ok(Unique(v.into()))
            }
            fn visit_unit<E: de::Error>(self) -> std::result::Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut v = Vec::new();
                while let Some(Unique(item)) = a.next_element()? {
                    v.push(item);
                }
                Ok(Unique(Value::Array(v)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut a: A,
            ) -> std::result::Result<Unique, A::Error> {
                let mut v = Map::new();
                while let Some(key) = a.next_key::<String>()? {
                    if v.contains_key(&key) {
                        return Err(de::Error::custom("duplicate object key"));
                    }
                    let Unique(item) = a.next_value()?;
                    v.insert(key, item);
                }
                Ok(Unique(Value::Object(v)))
            }
        }
        d.deserialize_any(V)
    }
}
fn object(v: &Value, fields: &[&str]) -> Result<()> {
    let m = v.as_object().ok_or(ReadError::Field)?;
    if m.len() != fields.len() || fields.iter().any(|k| !m.contains_key(*k)) {
        return Err(ReadError::Field);
    }
    Ok(())
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().ok_or(ReadError::Field)
}
fn nonempty(v: &Value) -> Result<&str> {
    let s = text(v)?;
    if s.trim().is_empty() {
        Err(ReadError::Field)
    } else {
        Ok(s)
    }
}
fn count(v: &Value) -> Result<usize> {
    v.as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(ReadError::Field)
}
fn digest(v: &Value) -> Result<&str> {
    let s = text(v)?;
    valid_digest(s).then_some(s).ok_or(ReadError::Reference)
}
fn array(v: &Value, max: usize) -> Result<&Vec<Value>> {
    let a = v.as_array().ok_or(ReadError::Field)?;
    if a.len() > max {
        Err(ReadError::Limit)
    } else {
        Ok(a)
    }
}
fn spelling(v: &Value, permitted: &[&str]) -> Result<()> {
    let s = text(v)?;
    permitted.contains(&s).then_some(()).ok_or(ReadError::Field)
}
fn ordered_strings(v: &Value) -> Result<()> {
    let a = array(v, MAX_SYMBOLS)?;
    let mut previous = None;
    for item in a {
        let value = nonempty(item)?;
        if previous.is_some_and(|p| p >= value) {
            return Err(ReadError::Reference);
        }
        previous = Some(value);
    }
    Ok(())
}
fn span(v: &Value, sources: &SourceMap) -> Result<()> {
    object(v, &["source", "digest", "start", "end"])?;
    sources.resolve(v).ok_or(ReadError::Source)?;
    Ok(())
}
fn optional_span(v: &Value, sources: &SourceMap) -> Result<()> {
    if !v.is_null() {
        span(v, sources)?;
    }
    Ok(())
}
fn reference(
    v: &Value,
    snapshot: &str,
    symbols: &BTreeMap<SymbolKey, &Value>,
    identity: &identity::Context,
    memory: &mut Memory,
) -> Result<SymbolKey> {
    object(v, &["snapshot", "key"])?;
    if text(&v["snapshot"])? != snapshot {
        return Err(ReadError::Reference);
    }
    let k = retention::key(identity, &v["key"], memory)?;
    if !symbols.contains_key(&k) {
        return Err(ReadError::Reference);
    }
    Ok(k)
}
fn type_id(v: &Value, total: usize) -> Result<usize> {
    let id = count(v)?;
    if id >= total {
        Err(ReadError::Reference)
    } else {
        Ok(id)
    }
}
fn effects(v: &Value) -> Result<()> {
    ordered_strings(v)?;
    for e in array(v, 10)? {
        spelling(
            e,
            &[
                "FileRead",
                "FileWrite",
                "Network",
                "Clock",
                "Random",
                "Console",
                "State",
                "Task",
                "Environment",
                "Secret",
            ],
        )?;
    }
    Ok(())
}

/// Decode a bounded document and validate every source against retained bytes.
/// Successful decoding grants no compiler authority to an external document.
pub fn read(bytes: &[u8], sources: &SourceMap) -> Result<Value> {
    if bytes.len() > MAX_EXPORT_BYTES {
        return Err(ReadError::Limit);
    }
    let Unique(value) = serde_json::from_slice(bytes).map_err(|_| ReadError::Encoding)?;
    validate(&value, sources)?;
    Ok(value)
}
fn contract(
    row: &Value,
    key: &SymbolKey,
    symbols: &BTreeMap<SymbolKey, &Value>,
    types: &[Value],
    public: bool,
    memory: &mut Memory,
) -> Result<()> {
    let before = memory.used();
    let result = contract_inner(row, key, symbols, types, public, memory);
    memory.release(memory.used() - before);
    result
}
fn contract_inner(
    row: &Value,
    key: &SymbolKey,
    symbols: &BTreeMap<SymbolKey, &Value>,
    types: &[Value],
    public: bool,
    memory: &mut Memory,
) -> Result<()> {
    use rava_compiler::metadata::{
        ComparisonMode, Construction, Eligibility, LayoutVisibility, NamedTypeContract, Property,
        Representation,
    };
    retention::projected(memory, &row["contract"])?;
    retention::projected(memory, &row["contract"])?;
    let c: NamedTypeContract =
        serde_json::from_value(row["contract"].clone()).map_err(|_| ReadError::Field)?;
    let arguments = array(&row["form"]["arguments"], 256)?;
    for (property, value) in [
        (Property::Equality, &c.comparison.equality),
        (Property::Order, &c.comparison.order),
        (Property::Copyable, &c.safety.copyable),
        (Property::ComparisonSafe, &c.safety.comparison_safe),
        (Property::Transferable, &c.safety.transferable),
    ] {
        if let Eligibility::Dependent {
            arguments: requirements,
            value_dependent,
        } = value
        {
            if requirements.len() > 256 * 5 {
                return Err(ReadError::Limit);
            }
            if requirements.is_empty() && !value_dependent
                || *value_dependent && property != Property::Transferable
                || requirements.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err(ReadError::Reference);
            }
            for requirement in requirements {
                let argument = arguments
                    .get(requirement.ordinal)
                    .ok_or(ReadError::Reference)?;
                let target = &types[type_id(argument, types.len())?];
                // Resolved concrete prerequisites are collapsed by the compiler.
                // Parameter and dependent named forms retain their exact argument.
                match target["form"]["kind"].as_str() {
                    Some("parameter") => {}
                    Some("named") => {
                        let (group, name) = match requirement.property {
                            Property::Equality => ("comparison", "equality"),
                            Property::Order => ("comparison", "order"),
                            Property::Copyable => ("safety", "copyable"),
                            Property::ComparisonSafe => ("safety", "comparison_safe"),
                            Property::Transferable => ("safety", "transferable"),
                        };
                        if target["contract"][group][name]["state"] != "dependent" {
                            return Err(ReadError::Reference);
                        }
                    }
                    // Validated retains the property's unresolved underlying value.
                    Some("validated") => {}
                    _ => return Err(ReadError::Reference),
                }
            }
        }
    }
    let opaque = row["form"]["opaque"].as_bool().ok_or(ReadError::Field)?;
    let symbol = symbols.get(key);
    let layout = symbol.map(|s| &s["layout"]);
    // A bundled carrier's public alias, such as `Rava.IO.Deadline`, is
    // builtin as its kernel is; every carrier comes from one table (Design 112).
    let builtin = matches!(key.module, ModuleIdentity::Core { .. })
        || matches!(&key.module, ModuleIdentity::Standard { domain, .. }
        if key.kind == SymbolKind::Alias
            && rava_core::standard::CARRIERS.iter().any(|carrier| {
                carrier.domain == domain && key.name.len() == 1 && key.name[0] == carrier.alias
            }));
    if (c.representation == Representation::Builtin) != builtin {
        return Err(ReadError::Reference);
    }
    if c.representation == Representation::Closed
        && (c.construction != Construction::Owner || public && !opaque)
        || c.representation != Representation::Builtin && c.construction == Construction::Runtime
        || c.representation == Representation::Builtin
            && c.comparison.mode != ComparisonMode::Builtin
        || c.representation == Representation::Ordinary
            && c.comparison.mode != ComparisonMode::Structural
        || c.representation == Representation::Closed
            && !matches!(
                c.comparison.mode,
                ComparisonMode::None | ComparisonMode::EqualityKey | ComparisonMode::OrderedKey
            )
        || matches!(c.comparison.mode, ComparisonMode::None)
            && (c.comparison.equality != Eligibility::No || c.comparison.order != Eligibility::No)
        || c.comparison.mode == ComparisonMode::EqualityKey && c.comparison.order != Eligibility::No
    {
        return Err(ReadError::Reference);
    }
    match c.layout_visibility {
        LayoutVisibility::Hidden => {
            if !opaque || layout.is_some_and(|l| !l.is_null()) {
                return Err(ReadError::Reference);
            }
        }
        LayoutVisibility::Inapplicable => {
            if opaque || !builtin || layout.is_some_and(|l| !l.is_null()) {
                return Err(ReadError::Reference);
            }
        }
        LayoutVisibility::Complete => {
            if opaque || layout.is_none_or(|l| l.is_null()) {
                return Err(ReadError::Reference);
            }
        }
        LayoutVisibility::Partial => {
            if opaque
                || c.representation != Representation::Ordinary
                || c.construction != Construction::Owner
                || layout.is_none_or(|l| l["kind"] != "record")
            {
                return Err(ReadError::Reference);
            }
        }
    }
    if let Some(layout) = layout
        && layout["kind"] == "record"
    {
        let fields = array(&layout["fields"], MAX_SYMBOLS)?;
        let any_owner = fields.iter().any(|f| f["access"] == "owner");
        if !builtin && any_owner && c.construction != Construction::Owner
            || c.representation == Representation::Closed
                && fields.iter().any(|f| f["access"] != "owner")
            || c.layout_visibility == LayoutVisibility::Partial && any_owner
        {
            return Err(ReadError::Reference);
        }
    }
    if !builtin
        && (opaque || symbol.is_some_and(|s| s["visibility"] == "private"))
        && c.construction != Construction::Owner
    {
        return Err(ReadError::Reference);
    }
    Ok(())
}
pub fn validate(v: &Value, sources: &SourceMap) -> Result<()> {
    validate_with_memory(v, sources, &mut Memory::legacy_optional(None))
}
pub(super) fn validate_with_memory(
    v: &Value,
    sources: &SourceMap,
    memory: &mut Memory,
) -> Result<()> {
    let before = memory.used();
    let result = validate_inner(v, sources, memory);
    memory.release(memory.used() - before);
    result
}
fn validate_inner(v: &Value, sources: &SourceMap, memory: &mut Memory) -> Result<()> {
    object(
        v,
        &[
            "schema",
            "version",
            "snapshot",
            "inputs",
            "sources",
            "types",
            "symbols",
            "operations",
            "examples",
            "tests",
        ],
    )?;
    let version = count(&v["version"])?;
    if v["schema"] != "rava.tooling" || !matches!(version, 1 | 3) {
        return Err(ReadError::Version);
    }
    let snapshot = digest(&v["snapshot"])?;
    let inputs: &Value = &v["inputs"];
    retention::reserve(memory, 16 * std::mem::size_of::<&str>())?;
    let mut input_fields = vec![
        "toolchain",
        "language_profile",
        "configuration_digest",
        "modules",
    ];
    if version == 3 {
        input_fields.extend(["identity_profile", "package_graph"]);
    }
    object(inputs, &input_fields)?;
    let identity = identity::Context::admit_with_memory(inputs, version, memory)?;
    object(
        &inputs["toolchain"],
        &["version", "compiler_digest", "catalog_digest"],
    )?;
    nonempty(&inputs["toolchain"]["version"])?;
    digest(&inputs["toolchain"]["compiler_digest"])?;
    digest(&inputs["toolchain"]["catalog_digest"])?;
    nonempty(&inputs["language_profile"])?;
    digest(&inputs["configuration_digest"])?;
    let mut module_rows = BTreeMap::new();
    let mut previous = None;
    for row in array(&inputs["modules"], MAX_SYMBOLS)? {
        object(row, &["module", "source_digest", "interface_digest"])?;
        let m = retention::module(&identity, &row["module"], memory)?;
        let encoded = retention::encoded(&row["module"], memory)?;
        if previous.as_ref().is_some_and(|p| p >= &encoded) {
            return Err(ReadError::Reference);
        }
        if let Some(old) = previous.replace(encoded) {
            retention::release_encoded(old, memory);
        }
        digest(&row["source_digest"])?;
        digest(&row["interface_digest"])?;
        retention::entry::<ModuleIdentity, &Value>(memory, module_rows.len())?;
        if module_rows.insert(m, row).is_some() {
            return Err(ReadError::Reference);
        }
    }
    retention::temporary(memory, |memory| {
        if rava_compiler::metadata::digest(&retention::encoded(inputs, memory)?) != snapshot {
            return Err(ReadError::Reference);
        }
        Ok(())
    })?;
    if let Some(old) = previous.take() {
        retention::release_encoded(old, memory);
    }
    let mut seen = BTreeSet::new();
    let mut previous = None;
    for row in array(&v["sources"], MAX_SYMBOLS)? {
        object(row, &["key", "module", "path", "digest", "byte_length"])?;
        let owner_start = memory.used();
        let m = retention::module(&identity, &row["module"], memory)?;
        let owner_storage = memory.used() - owner_start;
        retention::temporary(memory, |memory| {
            retention::projected(memory, row)?;
            let logical = serde_json::json!({"module":row["module"],"path":row["path"]});
            if digest(&row["key"])?
                != rava_compiler::metadata::digest(&retention::encoded(&logical, memory)?)
            {
                return Err(ReadError::Reference);
            }
            Ok(())
        })?;
        let path = if row["path"].is_null() {
            None
        } else {
            Some(text(&row["path"])?)
        };
        if matches!(m, ModuleIdentity::Standalone { .. }) && path.is_some()
            || path.is_some_and(|p| {
                p.is_empty()
                    || p.contains(['\\', '\0'])
                    || p.split('/').any(|s| matches!(s, "" | "." | ".."))
            })
        {
            return Err(ReadError::Source);
        }
        let order = (retention::encoded(&row["module"], memory)?, path);
        if previous.as_ref().is_some_and(|p| p >= &order) {
            return Err(ReadError::Reference);
        }
        if let Some((old, _)) = previous.replace(order) {
            retention::release_encoded(old, memory);
        }
        let retained = sources
            .source(text(&row["key"])?, digest(&row["digest"])?)
            .ok_or(ReadError::Source)?;
        if count(&row["byte_length"])? != retained.text().len() {
            return Err(ReadError::Source);
        }
        let input = module_rows.get(&m).ok_or(ReadError::Reference)?;
        retention::entry::<&str, ()>(memory, seen.len())?;
        if input["source_digest"] != row["digest"] || !seen.insert(text(&row["key"])?) {
            return Err(ReadError::Reference);
        }
        drop(m);
        memory.release(owner_storage);
    }
    if let Some((old, _)) = previous.take() {
        retention::release_encoded(old, memory);
    }
    let types = array(&v["types"], MAX_TYPES)?;
    let mut symbols = BTreeMap::new();
    let mut previous = None;
    for row in array(&v["symbols"], MAX_SYMBOLS)? {
        object(
            row,
            &[
                "key",
                "visibility",
                "declaration",
                "type",
                "availability",
                "availability_reason",
                "documentation",
                "layout",
            ],
        )?;
        let k = retention::key(&identity, &row["key"], memory)?;
        let encoded = retention::encoded(&row["key"], memory)?;
        if previous.as_ref().is_some_and(|p| p >= &encoded) {
            return Err(ReadError::Reference);
        }
        if let Some(old) = previous.replace(encoded) {
            retention::release_encoded(old, memory);
        }
        spelling(&row["visibility"], &["public", "private"])?;
        if v["tests"].is_null() && row["visibility"] != "public" {
            return Err(ReadError::Reference);
        }
        match &k.module {
            ModuleIdentity::Core { catalog_digest } => {
                if inputs["toolchain"]["catalog_digest"] != *catalog_digest {
                    return Err(ReadError::Reference);
                }
            }
            module if !module_rows.contains_key(module) => return Err(ReadError::Reference),
            _ => {}
        }
        type_id(&row["type"], types.len())?;
        spelling(&row["availability"], &["available", "unavailable"])?;
        if row["availability"] == "available" {
            if !row["availability_reason"].is_null() {
                return Err(ReadError::Field);
            }
        } else {
            nonempty(&row["availability_reason"])?;
        }
        optional_span(&row["declaration"], sources)?;
        let documentation = &row["documentation"];
        if !documentation.is_null() {
            object(documentation, &["markdown", "origin"])?;
            nonempty(&documentation["markdown"])?;
            span(&documentation["origin"], sources)?;
        }
        retention::temporary(memory, |memory| {
            let layout = &row["layout"];
            if !layout.is_null() {
                if !(matches!(
                    (k.kind, layout["kind"].as_str()),
                    (SymbolKind::Record, Some("record")) | (SymbolKind::Variant, Some("variant"))
                ) || (k.kind == SymbolKind::Builtin
                    && matches!(k.module, ModuleIdentity::Core { .. })))
                {
                    return Err(ReadError::Reference);
                }
                let (label, entry, ty) = match text(&layout["kind"])? {
                    "record" => ("fields", "type", false),
                    "variant" => ("cases", "payload", true),
                    _ => return Err(ReadError::Field),
                };
                object(layout, &["kind", label])?;
                let mut names = BTreeSet::new();
                for field in array(&layout[label], MAX_SYMBOLS)? {
                    if version == 3 && !ty {
                        object(field, &["name", entry, "access"])?;
                        spelling(&field["access"], &["public", "owner"])?;
                        if (v["tests"].is_null()
                            || matches!(k.module, ModuleIdentity::Standard { .. }))
                            && field["access"] != "public"
                        {
                            return Err(ReadError::Reference);
                        }
                    } else {
                        object(field, &["name", entry])?;
                    }
                    retention::entry::<&str, ()>(memory, names.len())?;
                    if !names.insert(nonempty(&field["name"])?) {
                        return Err(ReadError::Reference);
                    }
                    if !ty || !field[entry].is_null() {
                        type_id(&field[entry], types.len())?;
                    }
                }
            }
            Ok(())
        })?;
        retention::entry::<SymbolKey, &Value>(memory, symbols.len())?;
        if symbols.insert(k, row).is_some() {
            return Err(ReadError::Reference);
        }
    }
    if let Some(old) = previous.take() {
        retention::release_encoded(old, memory);
    }
    for (id, row) in types.iter().enumerate() {
        if version == 3 && row["form"]["kind"] == "named" {
            object(row, &["id", "form", "contract"])?;
        } else {
            object(row, &["id", "form"])?;
        }
        if count(&row["id"])? != id {
            return Err(ReadError::Reference);
        }
        retention::temporary(memory, |memory| {
            let f = &row["form"];
            match text(&f["kind"])? {
                "named" => {
                    object(f, &["kind", "declaration", "arguments", "opaque"])?;
                    let k = retention::key(&identity, &f["declaration"], memory)?;
                    if !matches!(
                        k.kind,
                        SymbolKind::Record
                            | SymbolKind::Variant
                            | SymbolKind::Alias
                            | SymbolKind::Builtin
                    ) {
                        return Err(ReadError::Reference);
                    }
                    let opaque = f["opaque"].as_bool().ok_or(ReadError::Field)?;
                    if !symbols.contains_key(&k)
                        && (!opaque || !module_rows.contains_key(&k.module))
                    {
                        return Err(ReadError::Reference);
                    }
                    for arg in array(&f["arguments"], 256)? {
                        type_id(arg, types.len())?;
                    }
                    if opaque && symbols.get(&k).is_some_and(|s| !s["layout"].is_null()) {
                        return Err(ReadError::Reference);
                    }
                    if version == 3 {
                        contract(row, &k, &symbols, types, v["tests"].is_null(), memory)?;
                    }
                }
                "parameter" => {
                    object(f, &["kind", "owner", "ordinal"])?;
                    let owner = retention::key(&identity, &f["owner"], memory)?;
                    if !symbols.contains_key(&owner) || count(&f["ordinal"])? >= 256 {
                        return Err(ReadError::Reference);
                    }
                }
                "function" => {
                    object(f, &["kind", "parameters", "result", "effects"])?;
                    for p in array(&f["parameters"], 256)? {
                        object(p, &["label", "type"])?;
                        nonempty(&p["label"])?;
                        type_id(&p["type"], types.len())?;
                    }
                    type_id(&f["result"], types.len())?;
                    effects(&f["effects"])?;
                }
                "validated" => {
                    object(f, &["kind", "value", "rule", "fingerprint"])?;
                    type_id(&f["value"], types.len())?;
                    let k = retention::key(&identity, &f["rule"], memory)?;
                    // A public Validated form may retain a private rule identity
                    // and fingerprint without exporting the private declaration.
                    if k.kind != SymbolKind::Rule
                        || !symbols.contains_key(&k)
                            && ((!v["tests"].is_null()
                                && !matches!(k.module, ModuleIdentity::Standard { .. }))
                                || !module_rows.contains_key(&k.module))
                    {
                        return Err(ReadError::Reference);
                    }
                    digest(&f["fingerprint"])?;
                }
                _ => return Err(ReadError::Field),
            }
            Ok(())
        })?;
    }
    let mut previous = None;
    let mut operated = BTreeSet::new();
    for operation in array(&v["operations"], MAX_SYMBOLS)? {
        object(
            operation,
            &[
                "symbol",
                "signature",
                "author_origin",
                "capabilities",
                "since",
                "profiles",
                "sections",
                "completeness",
            ],
        )?;
        let owner_start = memory.used();
        let owner = reference(&operation["symbol"], snapshot, &symbols, &identity, memory)?;
        let owner_storage = memory.used() - owner_start;
        let order = retention::encoded(&operation["symbol"]["key"], memory)?;
        if owner.kind != SymbolKind::Function || previous.as_ref().is_some_and(|p| p >= &order) {
            return Err(ReadError::Reference);
        }
        if let Some(old) = previous.replace(order) {
            retention::release_encoded(old, memory);
        }
        retention::entry::<SymbolKey, ()>(memory, operated.len())?;
        operated.insert(retention::copied(&owner, memory)?);
        retention::temporary(memory, |memory| {
            let sig = &operation["signature"];
            object(sig, &["generics", "parameters", "result", "effects"])?;
            let mut generic_names = BTreeSet::new();
            for (ordinal, g) in array(&sig["generics"], 256)?.iter().enumerate() {
                object(g, &["name", "type", "constraints"])?;
                retention::entry::<&str, ()>(memory, generic_names.len())?;
                if !generic_names.insert(nonempty(&g["name"])?) {
                    return Err(ReadError::Reference);
                }
                let form = &types[type_id(&g["type"], types.len())?]["form"];
                retention::temporary(memory, |memory| {
                    if form["kind"] != "parameter"
                        || retention::key(&identity, &form["owner"], memory)? != owner
                        || count(&form["ordinal"])? != ordinal
                    {
                        return Err(ReadError::Reference);
                    }
                    Ok(())
                })?;
                ordered_strings(&g["constraints"])?;
                for c in array(&g["constraints"], 2)? {
                    spelling(c, &["equality", "order"])?;
                }
            }
            for p in array(&sig["parameters"], 256)? {
                object(p, &["label", "binding", "type"])?;
                nonempty(&p["label"])?;
                nonempty(&p["binding"])?;
                type_id(&p["type"], types.len())?;
            }
            type_id(&sig["result"], types.len())?;
            effects(&sig["effects"])?;
            optional_span(&operation["author_origin"], sources)?;
            for label in ["capabilities", "profiles"] {
                if !operation[label].is_null() {
                    ordered_strings(&operation[label])?;
                }
            }
            if !operation["since"].is_null() {
                nonempty(&operation["since"])?;
            }
            spelling(&operation["completeness"], &["complete", "incomplete"])?;
            object(&operation["sections"], &SECTIONS)?;
            for name in SECTIONS {
                let section = &operation["sections"][name];
                match text(&section["state"])? {
                    "missing" => object(section, &["state"])?,
                    state @ ("documented" | "inapplicable") => {
                        let label = if state == "documented" {
                            "text"
                        } else {
                            "reason"
                        };
                        object(section, &["state", label, "origin"])?;
                        nonempty(&section[label])?;
                        if state == "inapplicable"
                            && !["authority", "cancellation", "interoperability"].contains(&name)
                        {
                            return Err(ReadError::Field);
                        }
                        if section["origin"].is_null() {
                            if !matches!(owner.module, ModuleIdentity::Core { .. }) {
                                return Err(ReadError::Source);
                            }
                        } else {
                            span(&section["origin"], sources)?;
                        }
                    }
                    _ => return Err(ReadError::Field),
                }
            }
            Ok(())
        })?;
        drop(owner);
        memory.release(owner_storage);
    }
    if let Some(old) = previous.take() {
        retention::release_encoded(old, memory);
    }
    for (key, row) in &symbols {
        if key.kind == SymbolKind::Function && !operated.contains(key)
            || key.kind != SymbolKind::Function
                && types[type_id(&row["type"], types.len())?]["form"]["kind"] == "function"
                && row["layout"].is_object()
        {
            return Err(ReadError::Reference);
        }
    }
    let mut previous = None;
    let mut total = 0usize;
    let mut example_counts = BTreeMap::new();
    for example in array(&v["examples"], MAX_EXAMPLES)? {
        object(
            example,
            &["owner", "id", "mode", "text", "content_digest", "segments"],
        )?;
        let owner = reference(&example["owner"], snapshot, &symbols, &identity, memory)?;
        let id = text(&example["id"])?;
        if id.is_empty()
            || id.len() > 64
            || !id.as_bytes()[0].is_ascii_lowercase()
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(ReadError::Field);
        }
        let order = (retention::encoded(&example["owner"]["key"], memory)?, id);
        if previous.as_ref().is_some_and(|p| p >= &order) {
            return Err(ReadError::Reference);
        }
        if let Some((old, _)) = previous.replace(order) {
            retention::release_encoded(old, memory);
        }
        retention::entry::<SymbolKey, usize>(memory, example_counts.len())?;
        let count = example_counts.entry(owner).or_insert(0usize);
        *count += 1;
        if *count > MAX_EXAMPLES_PER_DECLARATION {
            return Err(ReadError::Limit);
        }
        spelling(&example["mode"], &["check", "test", "illustrative"])?;
        let source = text(&example["text"])?;
        total = total.checked_add(source.len()).ok_or(ReadError::Limit)?;
        if source.len() > MAX_EXAMPLE_BYTES || total > MAX_EXAMPLE_TOTAL_BYTES {
            return Err(ReadError::Limit);
        }
        if digest(&example["content_digest"])? != rava_compiler::metadata::digest(source.as_bytes())
        {
            return Err(ReadError::Source);
        }
        let mut offset = 0;
        for segment in array(&example["segments"], MAX_EXAMPLE_BYTES)? {
            object(segment, &["generated_start", "generated_end", "original"])?;
            let start = self::count(&segment["generated_start"])?;
            let end = self::count(&segment["generated_end"])?;
            if start != offset || start > end {
                return Err(ReadError::Source);
            }
            let extracted = source.get(start..end).ok_or(ReadError::Source)?;
            span(&segment["original"], sources)?;
            let original = sources
                .resolve(&segment["original"])
                .ok_or(ReadError::Source)?;
            let retained = sources
                .source(
                    text(&segment["original"]["source"])?,
                    text(&segment["original"]["digest"])?,
                )
                .ok_or(ReadError::Source)?;
            if retained.slice(original).map_err(|_| ReadError::Source)? != extracted {
                return Err(ReadError::Source);
            }
            offset = end;
        }
        if offset != source.len() {
            return Err(ReadError::Source);
        }
    }
    if let Some((old, _)) = previous.take() {
        retention::release_encoded(old, memory);
    }
    if !v["tests"].is_null() {
        let mut previous = None;
        for test in array(&v["tests"], MAX_TESTS)? {
            object(test, &["symbol", "result", "parameters", "effects"])?;
            let owner_start = memory.used();
            let owner = reference(&test["symbol"], snapshot, &symbols, &identity, memory)?;
            let owner_storage = memory.used() - owner_start;
            let order = retention::encoded(&test["symbol"]["key"], memory)?;
            if owner.kind != SymbolKind::Function || previous.as_ref().is_some_and(|p| p >= &order)
            {
                return Err(ReadError::Reference);
            }
            if let Some(old) = previous.replace(order) {
                retention::release_encoded(old, memory);
            }
            spelling(&test["result"], &["bool", "rule", "assessment"])?;
            effects(&test["effects"])?;
            for p in array(&test["parameters"], 256)? {
                object(p, &["label", "capability_type"])?;
                nonempty(&p["label"])?;
                type_id(&p["capability_type"], types.len())?;
            }
            drop(owner);
            memory.release(owner_storage);
        }
        if let Some(old) = previous.take() {
            retention::release_encoded(old, memory);
        }
    } else if symbols.values().any(|s| s["visibility"] != "public") {
        return Err(ReadError::Reference);
    }
    graph(v, types, &symbols, &seen, &identity, memory)
}

fn graph(
    document: &Value,
    types: &[Value],
    symbols: &BTreeMap<SymbolKey, &Value>,
    declared_sources: &BTreeSet<&str>,
    identity: &identity::Context,
    memory: &mut Memory,
) -> Result<()> {
    // TypeId edges form a finite DAG. Nominal recursion lives in SymbolKey/layout
    // references and therefore never needs to expand a recursive value shape.
    fn visit(
        id: usize,
        types: &[Value],
        state: &mut [u8],
        heights: &mut [usize],
        depth: usize,
    ) -> Result<usize> {
        if depth > 128 {
            return Err(ReadError::Limit);
        }
        if state[id] == 1 {
            return Err(ReadError::Reference);
        }
        if state[id] == 2 {
            return Ok(heights[id]);
        }
        state[id] = 1;
        let form = &types[id]["form"];
        let mut height = 0;
        let mut child = |value: &Value| -> Result<()> {
            let depth = visit(
                type_id(value, types.len())?,
                types,
                state,
                heights,
                depth + 1,
            )? + 1;
            if depth > 128 {
                return Err(ReadError::Limit);
            }
            height = height.max(depth);
            Ok(())
        };
        match text(&form["kind"])? {
            "named" => {
                for value in array(&form["arguments"], 256)? {
                    child(value)?;
                }
            }
            "function" => {
                for p in array(&form["parameters"], 256)? {
                    child(&p["type"])?;
                }
                child(&form["result"])?;
            }
            "validated" => child(&form["value"])?,
            _ => {}
        }
        state[id] = 2;
        heights[id] = height;
        Ok(height)
    }
    retention::temporary(memory, |memory| {
        retention::vectors(memory, types.len())?;
        let mut state = vec![0; types.len()];
        let mut heights = vec![0; types.len()];
        let mut forms = BTreeSet::new();
        for id in 0..types.len() {
            visit(id, types, &mut state, &mut heights, 0)?;
            retention::entry::<Vec<u8>, ()>(memory, forms.len())?;
            if !forms.insert(retention::encoded(&types[id]["form"], memory)?) {
                return Err(ReadError::Reference);
            }
        }
        // Compare the recursively normalized canonical expressions without expanding
        // a shared DAG into copied trees. Object keys below follow canonical ASCII
        // order; parameter objects and type expressions both start with `{`, so a
        // proper array prefix sorts before its extension (`]` precedes `{`).
        fn normalized_order(
            a: usize,
            b: usize,
            types: &[Value],
            memo: &mut BTreeMap<(usize, usize), std::cmp::Ordering>,
            memory: &mut Memory,
        ) -> Result<std::cmp::Ordering> {
            use std::cmp::Ordering;
            if a == b {
                return Ok(Ordering::Equal);
            }
            if let Some(order) = memo.get(&(a, b)) {
                return Ok(*order);
            }
            let left = &types[a]["form"];
            let right = &types[b]["form"];
            let rank = |form: &Value| match form["kind"].as_str() {
                Some("named") => 0,
                Some("function") => 1,
                Some("validated") => 2,
                _ => 3,
            };
            let prefix_order = |l: usize, r: usize| {
                if l == 0 || r == 0 {
                    l.cmp(&r)
                } else {
                    r.cmp(&l)
                }
            };
            let mut order = rank(left).cmp(&rank(right));
            let scalar = |l: &Value, r: &Value, memory: &mut Memory| {
                let before = memory.used();
                let order = (|| {
                    Ok::<_, ReadError>(
                        retention::encoded(l, memory)?.cmp(&retention::encoded(r, memory)?),
                    )
                })();
                memory.release(memory.used() - before);
                order
            };
            if order == Ordering::Equal {
                match text(&left["kind"])? {
                    "named" => {
                        let l = array(&left["arguments"], 256)?;
                        let r = array(&right["arguments"], 256)?;
                        for (l, r) in l.iter().zip(r) {
                            order = normalized_order(
                                type_id(l, types.len())?,
                                type_id(r, types.len())?,
                                types,
                                memo,
                                memory,
                            )?;
                            if order != Ordering::Equal {
                                break;
                            }
                        }
                        if order == Ordering::Equal {
                            order = prefix_order(l.len(), r.len());
                        }
                        if order == Ordering::Equal {
                            order = scalar(&left["declaration"], &right["declaration"], memory)?;
                        }
                        if order == Ordering::Equal {
                            order = scalar(&left["opaque"], &right["opaque"], memory)?;
                        }
                    }
                    "function" => {
                        order = scalar(&left["effects"], &right["effects"], memory)?;
                        if order == Ordering::Equal {
                            let l = array(&left["parameters"], 256)?;
                            let r = array(&right["parameters"], 256)?;
                            for (l, r) in l.iter().zip(r) {
                                order = scalar(&l["label"], &r["label"], memory)?;
                                if order == Ordering::Equal {
                                    order = normalized_order(
                                        type_id(&l["type"], types.len())?,
                                        type_id(&r["type"], types.len())?,
                                        types,
                                        memo,
                                        memory,
                                    )?;
                                }
                                if order != Ordering::Equal {
                                    break;
                                }
                            }
                            if order == Ordering::Equal {
                                order = prefix_order(l.len(), r.len());
                            }
                        }
                        if order == Ordering::Equal {
                            order = normalized_order(
                                type_id(&left["result"], types.len())?,
                                type_id(&right["result"], types.len())?,
                                types,
                                memo,
                                memory,
                            )?;
                        }
                    }
                    "validated" => {
                        order = scalar(&left["fingerprint"], &right["fingerprint"], memory)?;
                        if order == Ordering::Equal {
                            order = scalar(&left["rule"], &right["rule"], memory)?;
                        }
                        if order == Ordering::Equal {
                            order = normalized_order(
                                type_id(&left["value"], types.len())?,
                                type_id(&right["value"], types.len())?,
                                types,
                                memo,
                                memory,
                            )?;
                        }
                    }
                    "parameter" => {
                        order = scalar(&left["ordinal"], &right["ordinal"], memory)?;
                        if order == Ordering::Equal {
                            order = scalar(&left["owner"], &right["owner"], memory)?;
                        }
                    }
                    _ => return Err(ReadError::Field),
                }
            }
            retention::entry::<(usize, usize), Ordering>(memory, memo.len())?;
            memo.insert((a, b), order);
            Ok(order)
        }
        let mut comparisons = BTreeMap::new();
        for id in 1..types.len() {
            if normalized_order(id - 1, id, types, &mut comparisons, memory)?
                != std::cmp::Ordering::Less
            {
                return Err(ReadError::Reference);
            }
        }
        Ok(())
    })?;
    let operation_rows = document["operations"].as_array().ok_or(ReadError::Field)?;
    let mut operation_owners = BTreeMap::new();
    for op in operation_rows {
        retention::entry::<SymbolKey, &Value>(memory, operation_owners.len())?;
        operation_owners.insert(retention::key(identity, &op["symbol"]["key"], memory)?, op);
    }
    if let Some(tests) = document["tests"].as_array() {
        let core_name = |form: &Value, name: &str| {
            form["kind"] == "named"
                && form["declaration"]["module"]["origin"] == "core"
                && form["declaration"]["name"]
                    .as_array()
                    .is_some_and(|parts| parts.len() == 1 && parts[0].as_str() == Some(name))
        };
        for test in tests {
            retention::temporary(memory, |memory| {
                let owner = retention::key(identity, &test["symbol"]["key"], memory)?;
                let signature =
                    &operation_owners.get(&owner).ok_or(ReadError::Reference)?["signature"];
                let params = array(&signature["parameters"], 256)?;
                let selected = array(&test["parameters"], 256)?;
                if !array(&signature["generics"], 256)?.is_empty()
                    || signature["effects"] != test["effects"]
                    || params.len() != selected.len()
                    || params
                        .iter()
                        .zip(selected)
                        .any(|(p, t)| p["label"] != t["label"] || p["type"] != t["capability_type"])
                {
                    return Err(ReadError::Reference);
                }
                for parameter in selected {
                    let form = &types[type_id(&parameter["capability_type"], types.len())?]["form"];
                    if ![
                        "FileRead",
                        "FileWrite",
                        "State",
                        "Clock",
                        "ApplicationUrls",
                        "ProviderGrant",
                        "TaskAuthority",
                    ]
                    .iter()
                    .any(|name| core_name(form, name))
                        || !array(&form["arguments"], 256)?.is_empty()
                    {
                        return Err(ReadError::Reference);
                    }
                }
                let result = &types[type_id(&signature["result"], types.len())?]["form"];
                let matches = match text(&test["result"])? {
                    "bool" => {
                        core_name(result, "Bool") && array(&result["arguments"], 256)?.is_empty()
                    }
                    "assessment" => {
                        core_name(result, "Assessment")
                            && array(&result["arguments"], 256)?.len() == 1
                    }
                    "rule" if core_name(result, "Outcome") => {
                        let args = array(&result["arguments"], 256)?;
                        if args.len() != 2 {
                            false
                        } else {
                            let value = &types[type_id(&args[0], types.len())?]["form"];
                            let reason = &types[type_id(&args[1], types.len())?]["form"];
                            value["kind"] == "validated"
                                && core_name(reason, "RuleViolation")
                                && reason["arguments"] == serde_json::json!([value["value"]])
                        }
                    }
                    _ => false,
                };
                if !matches {
                    return Err(ReadError::Reference);
                }
                Ok(())
            })?;
        }
    }
    let mut executable_examples = BTreeSet::new();
    for example in document["examples"]
        .as_array()
        .ok_or(ReadError::Field)?
        .iter()
        .filter(|e| e["mode"] != "illustrative")
    {
        retention::entry::<SymbolKey, ()>(memory, executable_examples.len())?;
        executable_examples.insert(retention::key(identity, &example["owner"]["key"], memory)?);
    }
    for row in types {
        retention::temporary(memory, |memory| {
            let f = &row["form"];
            if f["kind"] == "named" {
                let k = retention::key(identity, &f["declaration"], memory)?;
                if let Some(owner) = symbols.get(&k) {
                    let definition = &types[type_id(&owner["type"], types.len())?]["form"];
                    if definition["kind"] == "named"
                        && definition["declaration"] == f["declaration"]
                        && array(&definition["arguments"], 256)?.len()
                            != array(&f["arguments"], 256)?.len()
                    {
                        return Err(ReadError::Reference);
                    }
                } else if matches!(k.module, ModuleIdentity::Core { .. }) {
                    return Err(ReadError::Reference);
                }
            }
            if f["kind"] == "parameter" {
                let owner = retention::key(identity, &f["owner"], memory)?;
                let ordinal = count(&f["ordinal"])?;
                let row = symbols.get(&owner).ok_or(ReadError::Reference)?;
                let definition = &types[type_id(&row["type"], types.len())?]["form"];
                let arity = if owner.kind == SymbolKind::Function {
                    operation_owners
                        .get(&owner)
                        .and_then(|o| o["signature"]["generics"].as_array())
                        .map(Vec::len)
                        .ok_or(ReadError::Reference)?
                } else {
                    array(&definition["arguments"], 256)?.len()
                };
                if ordinal >= arity {
                    return Err(ReadError::Reference);
                }
            }
            Ok(())
        })?;
    }
    for (key, symbol) in symbols {
        let layout = &symbol["layout"];
        if layout.is_null() {
            continue;
        }
        let (entries, kind, ty) = if layout["kind"] == "record" {
            ("fields", SymbolKind::Field, "type")
        } else {
            ("cases", SymbolKind::Case, "payload")
        };
        for field in layout[entries].as_array().ok_or(ReadError::Field)? {
            retention::temporary(memory, |memory| {
                let mut nested = retention::copied(key, memory)?;
                nested.kind = kind;
                let name = memory
                    .text(text(&field["name"])?)
                    .map_err(|_| ReadError::Limit)?;
                memory
                    .push(&mut nested.name, name)
                    .map_err(|_| ReadError::Limit)?;
                let actual = symbols.get(&nested).ok_or(ReadError::Reference)?;
                let expected = if kind == SymbolKind::Field {
                    &field[ty]
                } else {
                    &symbol["type"]
                };
                retention::reserve(memory, 7)?;
                let expected_visibility = if document["version"] == 3
                    && kind == SymbolKind::Field
                    && field["access"] == "owner"
                {
                    Value::String("private".into())
                } else {
                    symbol["visibility"].clone()
                };
                if actual["type"] != *expected || actual["visibility"] != expected_visibility {
                    return Err(ReadError::Reference);
                }
                Ok(())
            })?;
        }
    }
    if document["version"] == 3 {
        for (key, symbol) in symbols {
            let (entries, parent_kinds) = match key.kind {
                SymbolKind::Field => ("fields", &[SymbolKind::Record, SymbolKind::Builtin][..]),
                SymbolKind::Case => ("cases", &[SymbolKind::Variant, SymbolKind::Builtin][..]),
                _ => continue,
            };
            retention::temporary(memory, |memory| {
                let mut parent = retention::copied(key, memory)?;
                let name = parent.name.pop().ok_or(ReadError::Reference)?;
                let found = parent_kinds.iter().any(|kind| {
                    parent.kind = *kind;
                    symbols.get(&parent).is_some_and(|s| {
                        s["layout"][entries]
                            .as_array()
                            .is_some_and(|fields| fields.iter().any(|f| f["name"] == name))
                    })
                });
                if !found || symbol["layout"] != Value::Null {
                    return Err(ReadError::Reference);
                }
                Ok(())
            })?;
        }
    }
    for operation in document["operations"].as_array().ok_or(ReadError::Field)? {
        retention::temporary(memory, |memory| {
            let owner = retention::key(identity, &operation["symbol"]["key"], memory)?;
            let symbol = symbols.get(&owner).ok_or(ReadError::Reference)?;
            let form = &types[type_id(&symbol["type"], types.len())?]["form"];
            let sig = &operation["signature"];
            if form["kind"] != "function"
                || form["result"] != sig["result"]
                || form["effects"] != sig["effects"]
            {
                return Err(ReadError::Reference);
            }
            let parameters = array(&sig["parameters"], 256)?;
            let actual = array(&form["parameters"], 256)?;
            if parameters.len() != actual.len()
                || parameters
                    .iter()
                    .zip(actual)
                    .any(|(p, a)| p["label"] != a["label"] || p["type"] != a["type"])
            {
                return Err(ReadError::Reference);
            }
            let complete = !operation["since"].is_null()
                && !operation["capabilities"].is_null()
                && operation["profiles"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
                && SECTIONS
                    .iter()
                    .all(|section| operation["sections"][section]["state"] != "missing")
                && executable_examples.contains(&owner);
            if (operation["completeness"] == "complete") != complete {
                return Err(ReadError::Reference);
            }
            Ok(())
        })?;
    }
    fn anchors(value: &Value, declared: &BTreeSet<&str>, depth: usize) -> Result<()> {
        if depth > 512 {
            return Err(ReadError::Limit);
        }
        match value {
            Value::Object(map) => {
                if map.contains_key("source")
                    && map.contains_key("start")
                    && map.contains_key("end")
                    && !declared.contains(text(&map["source"])?)
                {
                    return Err(ReadError::Source);
                }
                for v in map.values() {
                    anchors(v, declared, depth + 1)?;
                }
            }
            Value::Array(values) => {
                for v in values {
                    anchors(v, declared, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    anchors(document, declared_sources, 0)
}

#[cfg(test)]
mod lifetime_tests;

#[cfg(test)]
mod scratch_tests {
    use super::*;

    #[test]
    fn named_contract_copies_release_before_the_next_type_and_keep_exact_peak() {
        let document: Value = serde_json::from_slice(include_bytes!(
            "../../../../fixtures/package-metadata/retained-export-v3.json"
        ))
        .unwrap();
        let types = document["types"].as_array().unwrap();
        let row = types
            .iter()
            .find(|row| {
                row["form"]["kind"] == "named"
                    && row["form"]["declaration"]["name"] == serde_json::json!(["Int"])
            })
            .unwrap();
        let key = serde_json::from_value(row["form"]["declaration"].clone()).unwrap();
        let symbols = BTreeMap::new();
        let baseline =
            rava_compiler::metadata::projected_json_storage(&document, usize::MAX).unwrap();
        let mut memory = Memory::new_optional(baseline, None).unwrap();
        contract(row, &key, &symbols, types, false, &mut memory).unwrap();
        let scratch = memory.peak() - baseline;
        assert!(scratch > 0);
        assert_eq!(memory.used(), baseline);
        for _ in 0..512 {
            contract(row, &key, &symbols, types, false, &mut memory).unwrap();
            assert_eq!(memory.used(), baseline);
            assert_eq!(memory.peak(), baseline + scratch);
        }
        let maximum = crate::metadata::retention::MAXIMUM;
        let mut exact = Memory::new_optional(maximum - scratch, None).unwrap();
        contract(row, &key, &symbols, types, false, &mut exact).unwrap();
        assert_eq!(exact.used(), maximum - scratch);
        assert_eq!(exact.peak(), maximum);
        let mut short = Memory::new_optional(maximum - scratch + 1, None).unwrap();
        assert_eq!(
            contract(row, &key, &symbols, types, false, &mut short),
            Err(ReadError::Limit)
        );
        assert_eq!(short.used(), maximum - scratch + 1);
    }
}
