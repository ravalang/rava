use super::*;
use rava_source::{
    canonical_input::{Document, DocumentBudget, Value},
    package_identity::InputError,
};

struct Admission {
    budget: Budget,
    failure: Option<Error>,
}
impl DocumentBudget for Admission {
    fn reserve_document(&mut self, bytes: usize) -> std::result::Result<(), InputError> {
        self.budget.reserve(bytes).map_err(|error| {
            self.failure = Some(error);
            InputError("example evidence metadata allowance")
        })
    }
}
fn invalid(error: InputError) -> Error {
    Error::Invalid(error.0)
}
fn field<'a>(value: Value<'a>, name: &str) -> Result<Value<'a>> {
    value.field(name).map_err(invalid)
}
fn text(value: Value<'_>, maximum: usize, budget: &mut Admission) -> Result<String> {
    bound(value.text_len().map_err(invalid)?, maximum)?;
    value
        .text(budget)
        .map_err(|error| budget.failure.take().unwrap_or_else(|| invalid(error)))
}
fn owner(value: Value<'_>, budget: &mut Admission) -> Result<ModuleIdentity> {
    let origin = field(value, "origin")?.ascii().map_err(invalid)?;
    Ok(match origin {
        "project" => {
            value.fields(&["domain", "origin"]).map_err(invalid)?;
            ModuleIdentity::Project {
                domain: text(field(value, "domain")?, FIELD_BYTES, budget)?,
            }
        }
        "standalone" => {
            value.fields(&["domain", "origin"]).map_err(invalid)?;
            let domain = field(value, "domain")?;
            ModuleIdentity::Standalone {
                domain: if domain.null() {
                    None
                } else {
                    Some(text(domain, FIELD_BYTES, budget)?)
                },
            }
        }
        "local" | "published" => {
            value
                .fields(&["domain", "instance", "origin"])
                .map_err(invalid)?;
            let domain = text(field(value, "domain")?, FIELD_BYTES, budget)?;
            let instance = text(field(value, "instance")?, 64, budget)?;
            if origin == "local" {
                ModuleIdentity::Local { instance, domain }
            } else {
                ModuleIdentity::Published { instance, domain }
            }
        }
        "core" => {
            value
                .fields(&["catalog_digest", "origin"])
                .map_err(invalid)?;
            ModuleIdentity::Core {
                catalog_digest: text(field(value, "catalog_digest")?, 64, budget)?,
            }
        }
        "standard" => {
            value
                .fields(&["bundle_digest", "domain", "origin"])
                .map_err(invalid)?;
            ModuleIdentity::Standard {
                bundle_digest: text(field(value, "bundle_digest")?, 64, budget)?,
                domain: text(field(value, "domain")?, FIELD_BYTES, budget)?,
            }
        }
        _ => return Err(Error::Invalid("The example evidence owner is invalid.")),
    })
}
fn key(value: Value<'_>, budget: &mut Admission) -> Result<SymbolKey> {
    value.fields(&["kind", "module", "name"]).map_err(invalid)?;
    let kind = match field(value, "kind")?.ascii().map_err(invalid)? {
        "function" => SymbolKind::Function,
        "record" => SymbolKind::Record,
        "variant" => SymbolKind::Variant,
        "alias" => SymbolKind::Alias,
        "noun" => SymbolKind::Noun,
        "members" => SymbolKind::Members,
        "rule" => SymbolKind::Rule,
        "constant" => SymbolKind::Constant,
        "field" => SymbolKind::Field,
        "case" => SymbolKind::Case,
        "builtin" => SymbolKind::Builtin,
        _ => {
            return Err(Error::Invalid(
                "The example evidence declaration kind is invalid.",
            ));
        }
    };
    let module = owner(field(value, "module")?, budget)?;
    let names = field(value, "name")?;
    bound(names.count(), FIELD_BYTES)?;
    let mut name = budget.budget.vector(names.count())?;
    for part in names.array().map_err(invalid)? {
        name.push(text(part, FIELD_BYTES, budget)?);
    }
    let result = SymbolKey { module, kind, name };
    result
        .field_bytes(FIELD_BYTES)
        .map_err(|_| Error::Invalid("The example evidence declaration is invalid."))?;
    Ok(result)
}
pub(super) fn decode(
    bytes: &[u8],
    maximum: usize,
    expected_owner_declaration: Option<&SymbolKey>,
) -> Result<NativeExampleEvidence> {
    bound(bytes.len(), MAX_BYTES)?;
    let mut budget = Admission {
        budget: Budget::new(maximum),
        failure: None,
    };
    budget.budget.reserve(size_of::<NativeExampleEvidence>())?;
    let document = Document::parse(bytes, &mut budget)
        .map_err(|error| budget.failure.take().unwrap_or_else(|| invalid(error)))?;
    let root = document.root();
    root.fields(&[
        "analysis_snapshot",
        "base_snapshot",
        "binding_digest",
        "catalog_digest",
        "declarations",
        "entry",
        "generated_owner",
        "generated_source",
        "schema",
        "version",
    ])
    .map_err(invalid)?;
    require(
        field(root, "schema")?.ascii().map_err(invalid)? == SCHEMA
            && field(root, "version")?.number().map_err(invalid)? == 1,
        "The native example evidence schema is unsupported.",
    )?;
    let analysis = text(field(root, "analysis_snapshot")?, 64, &mut budget)?;
    let base = text(field(root, "base_snapshot")?, 64, &mut budget)?;
    let binding = text(field(root, "binding_digest")?, 64, &mut budget)?;
    let catalog = text(field(root, "catalog_digest")?, 64, &mut budget)?;
    require(
        [&analysis, &base, &binding, &catalog]
            .into_iter()
            .all(|s| valid_digest(s)),
        "The native example evidence digest is invalid.",
    )?;
    let source = field(root, "generated_source")?;
    source
        .fields(&["byte_length", "digest", "file", "name", "revision"])
        .map_err(invalid)?;
    let length = usize::try_from(field(source, "byte_length")?.number().map_err(invalid)?)
        .map_err(|_| Error::Invalid("The generated source length is invalid."))?;
    bound(length, EXAMPLE_BYTES)?;
    let digest = text(field(source, "digest")?, 64, &mut budget)?;
    let file = field(source, "file")?.number().map_err(invalid)?;
    let name = text(field(source, "name")?, FIELD_BYTES, &mut budget)?;
    let revision = field(source, "revision")?.number().map_err(invalid)?;
    require(
        file != 0
            && !name.is_empty()
            && !name.contains('\0')
            && analysis_matches(&base, &digest, &analysis),
        "The generated source descriptor or analysis identity is invalid.",
    )?;
    let generated_owner = owner(field(root, "generated_owner")?, &mut budget)?;
    let entry = key(field(root, "entry")?, &mut budget)?;
    require(
        matches!(
            &generated_owner,
            ModuleIdentity::Standalone { domain: Some(_) }
        ) && entry.module == generated_owner
            && entry.kind == SymbolKind::Function
            && entry.name == ["main"],
        "The generated example entry is invalid.",
    )?;
    require(
        expected_owner_declaration.is_none_or(|key| key.module != generated_owner),
        "The original example owner must differ from its generated owner.",
    )?;
    let standalone_owner = expected_owner_declaration
        .filter(|key| matches!(key.module, ModuleIdentity::Standalone { .. }))
        .map(|key| &key.module);
    let rows = field(root, "declarations")?;
    bound(rows.count(), MAX_KEYS)?;
    let mut declarations: Vec<SymbolKey> = budget.budget.vector(rows.count())?;
    for row in rows.array().map_err(invalid)? {
        let value = key(row, &mut budget)?;
        require(
            declarations.last().is_none_or(|previous| previous < &value),
            "The generated example declaration inventory is duplicated or unsorted.",
        )?;
        require(
            match &value.module {
                ModuleIdentity::Project { .. } => false,
                ModuleIdentity::Standalone { .. } => {
                    value.module == generated_owner || standalone_owner == Some(&value.module)
                }
                ModuleIdentity::Local { .. } | ModuleIdentity::Published { .. } => {
                    standalone_owner.is_none()
                }
                ModuleIdentity::Core { catalog_digest } => catalog_digest == &catalog,
                _ => true,
            },
            "The example evidence declaration has an invalid owner.",
        )?;
        declarations.push(value);
    }
    require(
        declarations.binary_search(&entry).is_ok(),
        "The example evidence entry is absent from its declaration inventory.",
    )?;
    require(
        expected_owner_declaration.is_none_or(|key| declarations.binary_search(key).is_ok()),
        "The selected example owner is absent from its declaration inventory.",
    )?;
    let charge = document.charge();
    drop(document);
    budget.budget.used -= charge;
    Ok(NativeExampleEvidence {
        base,
        analysis,
        binding,
        catalog,
        name,
        file,
        revision,
        digest,
        length,
        owner: generated_owner,
        entry,
        declarations,
        metadata_bytes: budget.budget.used,
    })
}
