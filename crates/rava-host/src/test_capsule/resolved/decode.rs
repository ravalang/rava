//! Closed borrowed admission before constructing resolved worker records.
use super::*;
use rava_source::json_input::{Document, DocumentBudget, InputError, Value};
impl DocumentBudget for Budget {
    fn remaining(&self) -> usize {
        MAX_RESOLVED_METADATA - self.used
    }
    fn reserve(&mut self, bytes: usize) -> Result<(), InputError> {
        self.add(bytes)
            .map_err(|_| InputError("resolved capsule metadata"))
    }
}
fn error(value: InputError) -> Error {
    Error::Invalid(value.0)
}
fn field<'a>(value: Value<'a>, name: &str) -> Result<Value<'a>, Error> {
    value.field(name).map_err(error)
}
fn fields(value: Value<'_>, names: &[&str]) -> Result<(), Error> {
    value.fields(names).map_err(error)
}
fn string(value: Value<'_>, maximum: usize, budget: &mut Budget) -> Result<String, Error> {
    value.text(maximum, Some(budget)).map_err(error)
}
fn number(value: Value<'_>) -> Result<u64, Error> {
    value.number().map_err(error)
}
fn equals(value: Value<'_>, expected: &str) -> Result<bool, Error> {
    value.matches(expected).map_err(error)
}
fn vector<T>(count: usize, budget: &mut Budget) -> Result<Vec<T>, Error> {
    budget.vector::<T>(count)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(count)
        .map_err(|_| Error::Allocation)?;
    budget.vector::<T>(output.capacity().saturating_sub(count))?;
    Ok(output)
}
fn original(value: Value<'_>) -> Result<OriginalSource2, Error> {
    fields(value, &["file", "revision"])?;
    Ok(OriginalSource2 {
        file: number(field(value, "file")?)?,
        revision: number(field(value, "revision")?)?,
    })
}
fn kind(value: Value<'_>) -> Result<SourceKind2, Error> {
    if equals(value, "module")? {
        Ok(SourceKind2::Module)
    } else if equals(value, "manifest")? {
        Ok(SourceKind2::Manifest)
    } else if equals(value, "example")? {
        Ok(SourceKind2::Example)
    } else {
        Err(Error::Invalid("resolved source kind"))
    }
}
fn module_shape(value: Value<'_>) -> Result<(), Error> {
    let origin = field(value, "origin")?;
    if equals(origin, "project")? || equals(origin, "standalone")? {
        fields(value, &["origin", "domain"])
    } else if equals(origin, "local")? || equals(origin, "published")? {
        fields(value, &["origin", "instance", "domain"])
    } else if equals(origin, "standard")? {
        fields(value, &["origin", "bundle_digest", "domain"])
    } else if equals(origin, "core")? {
        fields(value, &["origin", "catalog_digest"])
    } else {
        Err(Error::Invalid("symbol module origin"))
    }
}
fn symbol_shape(value: Value<'_>) -> Result<(), Error> {
    fields(value, &["key", "snapshot"])?;
    let key = field(value, "key")?;
    fields(key, &["module", "kind", "name"])?;
    module_shape(field(key, "module")?)
}
fn preflight(root: Value<'_>, budget: &Budget) -> Result<(), Error> {
    fields(
        root,
        &[
            "schema",
            "version",
            "binding",
            "binding_digest",
            "artifact",
            "prepared_digest",
        ],
    )?;
    require(
        equals(field(root, "schema")?, "rava.test-capsule")?
            && number(field(root, "version")?)? == 2,
        "resolved capsule schema/version",
    )?;
    let binding = field(root, "binding")?;
    fields(
        binding,
        &[
            "identity_profile",
            "test",
            "assertion",
            "export_digest",
            "snapshot",
            "toolchain",
            "engine",
            "target",
            "configuration",
            "compiler_input",
            "example_input",
            "root",
            "root_manifest",
            "mappings",
            "parameters",
            "declaration",
            "sources",
        ],
    )?;
    require(
        equals(field(binding, "identity_profile")?, "resolved-v2")?,
        "resolved identity profile",
    )?;
    fields(
        field(binding, "configuration")?,
        &["canonical", "digest", "catalog_digest"],
    )?;
    fields(
        field(binding, "toolchain")?,
        &[
            "compiler_digest",
            "catalog_digest",
            "bundle_digest",
            "bridge_digest",
        ],
    )?;
    fields(field(binding, "root")?, &["path", "device", "inode"])?;
    fields(field(binding, "compiler_input")?, &["text", "sha256"])?;
    bounded(
        field(field(binding, "compiler_input")?, "text")?
            .text_len()
            .map_err(error)?,
        MAX_CAPTURE2_BYTES,
        "resolved compiler input",
    )?;
    let example = field(binding, "example_input")?;
    if !example.is_null() {
        fields(example, &["text", "sha256"])?;
        bounded(
            field(example, "text")?.text_len().map_err(error)?,
            MAX_EXAMPLE_BYTES,
            "example bytes",
        )?;
    }
    let manifest = field(binding, "root_manifest")?;
    if !manifest.is_null() {
        original(manifest)?;
    }
    let declaration = field(binding, "declaration")?;
    if !declaration.is_null() {
        fields(
            declaration,
            &["source", "digest", "original", "start", "end"],
        )?;
        original(field(declaration, "original")?)?;
    }
    let artifact = field(root, "artifact")?;
    if !artifact.is_null() {
        fields(artifact, &["sha256", "byte_length"])?;
    }
    let test = field(binding, "test")?;
    if let Ok(owner) = field(test, "owner") {
        fields(test, &["owner", "example"])?;
        symbol_shape(owner)?;
    } else {
        symbol_shape(test)?;
    }
    for parameter in field(binding, "parameters")?
        .array(MAX_RESOLVED_METADATA / size_of::<Parameter>())
        .map_err(error)?
    {
        fields(parameter, &["label", "kind"])?;
    }
    let mut modules = 0usize;
    let mut manifests = 0usize;
    let mut examples = 0usize;
    let mut example_count = 0usize;
    for source in field(binding, "sources")?
        .array(4097 * 257 + 64 + 1)
        .map_err(error)?
    {
        fields(
            source,
            &["kind", "key", "digest", "original", "name", "text"],
        )?;
        original(field(source, "original")?)?;
        let length = field(source, "text")?.text_len().map_err(error)?;
        match kind(field(source, "kind")?)? {
            SourceKind2::Module => {
                modules = modules
                    .checked_add(length)
                    .ok_or(Error::Limit("resolved source bytes"))?
            }
            SourceKind2::Manifest => {
                manifests = manifests
                    .checked_add(length)
                    .ok_or(Error::Limit("manifest metadata"))?
            }
            SourceKind2::Example => {
                example_count += 1;
                examples = examples
                    .checked_add(length)
                    .ok_or(Error::Limit("example bytes"))?;
            }
        }
    }
    bounded(
        modules,
        MAX_PROJECT_BYTES + MAX_STANDARD_BYTES,
        "resolved source bytes",
    )?;
    bounded(manifests, budget.remaining(), "manifest metadata")?;
    bounded(examples, MAX_EXAMPLE_BYTES, "example bytes")?;
    require(example_count <= 1, "one generated example source")
}
fn module(value: Value<'_>, budget: &mut Budget) -> Result<ModuleIdentity, Error> {
    let origin = field(value, "origin")?;
    if equals(origin, "project")? {
        Ok(ModuleIdentity::Project {
            domain: string(field(value, "domain")?, MAX_NAME_BYTES, budget)?,
        })
    } else if equals(origin, "local")? || equals(origin, "published")? {
        let instance = string(field(value, "instance")?, 64, budget)?;
        let domain = string(field(value, "domain")?, MAX_NAME_BYTES, budget)?;
        Ok(if equals(origin, "local")? {
            ModuleIdentity::Local { instance, domain }
        } else {
            ModuleIdentity::Published { instance, domain }
        })
    } else if equals(origin, "standard")? {
        Ok(ModuleIdentity::Standard {
            bundle_digest: string(field(value, "bundle_digest")?, 64, budget)?,
            domain: string(field(value, "domain")?, MAX_NAME_BYTES, budget)?,
        })
    } else if equals(origin, "core")? {
        Ok(ModuleIdentity::Core {
            catalog_digest: string(field(value, "catalog_digest")?, 64, budget)?,
        })
    } else if equals(origin, "standalone")? {
        let domain = field(value, "domain")?;
        Ok(ModuleIdentity::Standalone {
            domain: if domain.is_null() {
                None
            } else {
                Some(string(domain, MAX_NAME_BYTES, budget)?)
            },
        })
    } else {
        Err(Error::Invalid("symbol module origin"))
    }
}
fn symbol(value: Value<'_>, budget: &mut Budget) -> Result<SymbolRef, Error> {
    let key = field(value, "key")?;
    let form = field(key, "kind")?;
    let mut selected = None;
    for (name, kind) in [
        ("function", SymbolKind::Function),
        ("record", SymbolKind::Record),
        ("variant", SymbolKind::Variant),
        ("alias", SymbolKind::Alias),
        ("noun", SymbolKind::Noun),
        ("members", SymbolKind::Members),
        ("rule", SymbolKind::Rule),
        ("constant", SymbolKind::Constant),
        ("field", SymbolKind::Field),
        ("case", SymbolKind::Case),
        ("builtin", SymbolKind::Builtin),
    ] {
        if equals(form, name)? {
            selected = Some(kind);
            break;
        }
    }
    let kind = selected.ok_or(Error::Invalid("symbol kind"))?;
    let values = field(key, "name")?.array(256).map_err(error)?;
    let mut name = vector(values.len(), budget)?;
    for part in values {
        name.push(string(part, MAX_NAME_BYTES, budget)?);
    }
    Ok(SymbolRef {
        snapshot: string(field(value, "snapshot")?, 64, budget)?,
        key: SymbolKey {
            module: module(field(key, "module")?, budget)?,
            kind,
            name,
        },
    })
}
fn payload(value: Value<'_>, maximum: usize, budget: &mut Budget) -> Result<Payload, Error> {
    let text = field(value, "text")?.text(maximum, None).map_err(error)?;
    bounded(text.capacity(), maximum, "payload capacity")?;
    Ok(Payload {
        text,
        sha256: string(field(value, "sha256")?, 64, budget)?,
    })
}
fn sources(value: Value<'_>, budget: &mut Budget) -> Result<SourceInputs2, Error> {
    let values = value.array(4097 * 257 + 64 + 1).map_err(error)?;
    let mut sources = vector(values.len(), budget)?;
    let mut module_bytes = 0usize;
    let mut example_bytes = 0usize;
    for value in values {
        let kind = kind(field(value, "kind")?)?;
        let text = match kind {
            SourceKind2::Manifest => string(field(value, "text")?, MAX_RESOLVED_METADATA, budget)?,
            SourceKind2::Module | SourceKind2::Example => {
                let (used, maximum) = if kind == SourceKind2::Module {
                    (&mut module_bytes, MAX_PROJECT_BYTES + MAX_STANDARD_BYTES)
                } else {
                    (&mut example_bytes, MAX_EXAMPLE_BYTES)
                };
                let text = field(value, "text")?
                    .text(maximum - *used, None)
                    .map_err(error)?;
                *used = used
                    .checked_add(text.capacity())
                    .ok_or(Error::Limit("resolved source capacity"))?;
                bounded(*used, maximum, "resolved source capacity")?;
                text
            }
        };
        sources.push(SourceInput2 {
            kind,
            key: string(field(value, "key")?, 64, budget)?,
            digest: string(field(value, "digest")?, 64, budget)?,
            original: original(field(value, "original")?)?,
            name: string(field(value, "name")?, MAX_NAME_BYTES, budget)?,
            text,
        });
    }
    Ok(SourceInputs2::from_rows(sources))
}
impl Capsule2 {
    /// The caller retains the transport buffer while the admitted record is built.
    pub fn decode(bytes: &[u8], retained_metadata_bytes: usize) -> Result<Self, Error> {
        bounded(bytes.len(), MAX_CAPSULE2_BYTES, "encoded resolved capsule")?;
        let mut budget = Budget::new(retained_metadata_bytes)?;
        let document = Document::parse(bytes, MAX_CAPSULE2_BYTES, &mut budget).map_err(error)?;
        let root = document.root();
        preflight(root, &budget)?;
        budget.add(size_of::<Self>())?;
        let binding = field(root, "binding")?;
        let test = field(binding, "test")?;
        let test = if let Ok(owner) = field(test, "owner") {
            TestIdentity::Example(ExampleRef {
                owner: symbol(owner, &mut budget)?,
                example: string(field(test, "example")?, MAX_NAME_BYTES, &mut budget)?,
            })
        } else {
            TestIdentity::Symbol(symbol(test, &mut budget)?)
        };
        let assertion = field(binding, "assertion")?;
        let assertion = if equals(assertion, "bool")? {
            Assertion::Bool
        } else if equals(assertion, "rule")? {
            Assertion::Rule
        } else if equals(assertion, "assessment")? {
            Assertion::Assessment
        } else {
            return Err(Error::Invalid("test assertion"));
        };
        let engine = field(binding, "engine")?;
        let engine = if equals(engine, "native")? {
            Engine::Native
        } else if equals(engine, "reference")? {
            Engine::Reference
        } else {
            return Err(Error::Invalid("test engine"));
        };
        let toolchain = field(binding, "toolchain")?;
        let configuration = field(binding, "configuration")?;
        let root_identity = field(binding, "root")?;
        let path = field(root_identity, "path")?
            .array(MAX_NAME_BYTES)
            .map_err(error)?;
        let mut root_path = vector(path.len(), &mut budget)?;
        for byte in path {
            root_path.push(
                u8::try_from(number(byte)?).map_err(|_| Error::Invalid("root pathname byte"))?,
            );
        }
        let parameters = field(binding, "parameters")?
            .array(MAX_RESOLVED_METADATA / size_of::<Parameter>())
            .map_err(error)?;
        let mut params = vector(parameters.len(), &mut budget)?;
        for p in parameters {
            params.push(Parameter {
                label: string(field(p, "label")?, MAX_NAME_BYTES, &mut budget)?,
                kind: string(field(p, "kind")?, MAX_NAME_BYTES, &mut budget)?,
            });
        }
        let mappings = field(binding, "mappings")?
            .array(MAX_RESOLVED_METADATA / size_of::<String>())
            .map_err(error)?;
        let mut maps = vector(mappings.len(), &mut budget)?;
        for mapping in mappings {
            maps.push(string(mapping, MAX_NAME_BYTES, &mut budget)?);
        }
        let declaration = field(binding, "declaration")?;
        let declaration = if declaration.is_null() {
            None
        } else {
            Some(Declaration2 {
                source: string(field(declaration, "source")?, 64, &mut budget)?,
                digest: string(field(declaration, "digest")?, 64, &mut budget)?,
                original: original(field(declaration, "original")?)?,
                start: number(field(declaration, "start")?)?,
                end: number(field(declaration, "end")?)?,
            })
        };
        let root_manifest = field(binding, "root_manifest")?;
        let example = field(binding, "example_input")?;
        let artifact = field(root, "artifact")?;
        let value = Self {
            schema: string(field(root, "schema")?, 64, &mut budget)?,
            version: 2,
            binding: Binding2 {
                identity_profile: string(field(binding, "identity_profile")?, 11, &mut budget)?,
                test,
                assertion,
                export_digest: string(field(binding, "export_digest")?, 64, &mut budget)?,
                snapshot: string(field(binding, "snapshot")?, 64, &mut budget)?,
                toolchain: ToolchainIdentity {
                    compiler_digest: string(field(toolchain, "compiler_digest")?, 64, &mut budget)?,
                    catalog_digest: string(field(toolchain, "catalog_digest")?, 64, &mut budget)?,
                    bundle_digest: string(field(toolchain, "bundle_digest")?, 64, &mut budget)?,
                    bridge_digest: string(field(toolchain, "bridge_digest")?, 64, &mut budget)?,
                },
                engine,
                target: string(field(binding, "target")?, MAX_NAME_BYTES, &mut budget)?,
                configuration: Configuration2 {
                    canonical: string(
                        field(configuration, "canonical")?,
                        MAX_RESOLVED_METADATA,
                        &mut budget,
                    )?,
                    digest: string(field(configuration, "digest")?, 64, &mut budget)?,
                    catalog_digest: string(
                        field(configuration, "catalog_digest")?,
                        64,
                        &mut budget,
                    )?,
                },
                compiler_input: payload(
                    field(binding, "compiler_input")?,
                    MAX_CAPTURE2_BYTES,
                    &mut budget,
                )?,
                example_input: if example.is_null() {
                    None
                } else {
                    Some(payload(example, MAX_EXAMPLE_BYTES, &mut budget)?)
                },
                root: RootIdentity {
                    path: root_path,
                    device: number(field(root_identity, "device")?)?,
                    inode: number(field(root_identity, "inode")?)?,
                },
                root_manifest: if root_manifest.is_null() {
                    None
                } else {
                    Some(original(root_manifest)?)
                },
                mappings: maps,
                parameters: params,
                declaration,
                sources: sources(field(binding, "sources")?, &mut budget)?,
            },
            binding_digest: string(field(root, "binding_digest")?, 64, &mut budget)?,
            artifact: if artifact.is_null() {
                None
            } else {
                Some(ArtifactIdentity {
                    sha256: string(field(artifact, "sha256")?, 64, &mut budget)?,
                    byte_length: number(field(artifact, "byte_length")?)?,
                })
            },
            prepared_digest: string(field(root, "prepared_digest")?, 64, &mut budget)?,
        };
        drop(document);
        value.validate(retained_metadata_bytes)?;
        Ok(value)
    }
}
