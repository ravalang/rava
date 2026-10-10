//! Resolved worker records retain physical originals and selected Configuration.
use super::*;
use rava_source::{canonical::records, identity::ModuleIdentity};
use std::mem::size_of;
mod decode;
mod encoding;

pub const MAX_RESOLVED_METADATA: usize = 32 * 1024 * 1024;
pub const MAX_CAPTURE2_BYTES: usize =
    6 * (MAX_RESOLVED_METADATA + MAX_PROJECT_BYTES + MAX_STANDARD_BYTES + MAX_EXAMPLE_BYTES);
pub const MAX_CAPSULE2_BYTES: usize = 2 * MAX_CAPTURE2_BYTES
    + 6 * (MAX_RESOLVED_METADATA + MAX_PROJECT_BYTES + MAX_STANDARD_BYTES + MAX_EXAMPLE_BYTES);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration2 {
    pub canonical: String,
    pub digest: String,
    pub catalog_digest: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration2 {
    pub source: String,
    pub digest: String,
    pub original: OriginalSource2,
    pub start: u64,
    pub end: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding2 {
    pub identity_profile: String,
    pub test: TestIdentity,
    pub assertion: Assertion,
    pub export_digest: String,
    pub snapshot: String,
    pub toolchain: ToolchainIdentity,
    pub engine: Engine,
    pub target: String,
    pub configuration: Configuration2,
    pub compiler_input: Payload,
    #[serde(deserialize_with = "required_option")]
    pub example_input: Option<Payload>,
    pub root: RootIdentity,
    #[serde(deserialize_with = "required_option")]
    pub root_manifest: Option<OriginalSource2>,
    pub mappings: Vec<String>,
    pub parameters: Vec<Parameter>,
    #[serde(deserialize_with = "required_option")]
    pub declaration: Option<Declaration2>,
    pub sources: SourceInputs2,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capsule2 {
    pub schema: String,
    pub version: u32,
    pub binding: Binding2,
    pub binding_digest: String,
    #[serde(deserialize_with = "required_option")]
    pub artifact: Option<ArtifactIdentity>,
    pub prepared_digest: String,
}
#[derive(Clone, Copy, Debug)]
pub struct Admission2 {
    pub metadata_bytes: usize,
    pub peak_metadata_bytes: usize,
    pub compiler_input_bytes: usize,
    pub module_bytes: usize,
    pub example_bytes: usize,
}
struct Budget {
    used: usize,
}
impl Budget {
    fn new(retained: usize) -> Result<Self, Error> {
        let mut result = Self { used: 0 };
        result.add(retained)?;
        Ok(result)
    }
    fn add(&mut self, bytes: usize) -> Result<(), Error> {
        self.used = self
            .used
            .checked_add(bytes)
            .filter(|n| *n <= MAX_RESOLVED_METADATA)
            .ok_or(Error::Limit("resolved capsule metadata"))?;
        Ok(())
    }
    fn vector<T>(&mut self, capacity: usize) -> Result<(), Error> {
        self.add(
            capacity
                .checked_mul(size_of::<T>())
                .ok_or(Error::Limit("resolved capsule metadata"))?,
        )
    }
    fn string(&mut self, value: &String) -> Result<(), Error> {
        self.add(value.capacity())
    }
    fn key(&mut self, key: &SymbolKey) -> Result<(), Error> {
        key.field_bytes(MAX_NAME_BYTES)
            .map_err(|_| Error::Invalid("resolved symbol identity"))?;
        self.vector::<String>(key.name.capacity())?;
        for name in &key.name {
            self.string(name)?;
        }
        match &key.module {
            ModuleIdentity::Project { domain } => self.string(domain),
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => {
                self.string(instance)?;
                self.string(domain)
            }
            ModuleIdentity::Standalone { domain } => {
                if let Some(domain) = domain {
                    self.string(domain)?;
                }
                Ok(())
            }
            ModuleIdentity::Core { catalog_digest } => self.string(catalog_digest),
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => {
                self.string(bundle_digest)?;
                self.string(domain)
            }
        }
    }
}
fn matches_digest(text: &str, expected: &str) -> bool {
    valid_digest(expected)
        && expected.as_bytes() == resolved_sources::hex(Sha256::digest(text.as_bytes()))
}
fn payload(value: &Payload, maximum: usize, label: &'static str) -> Result<(), Error> {
    bounded(value.text.capacity(), maximum, label)?;
    require(
        matches_digest(&value.text, &value.sha256),
        "resolved payload digest",
    )
}
fn output_digest(value: [u8; 64], budget: &mut Budget) -> Result<String, Error> {
    budget.add(value.len())?;
    let mut output = String::new();
    output
        .try_reserve_exact(value.len())
        .map_err(|_| Error::Allocation)?;
    budget.add(output.capacity().saturating_sub(value.len()))?;
    for byte in value {
        output.push(char::from(byte));
    }
    Ok(output)
}
fn canonical_error(error: records::InputError) -> Error {
    Error::Invalid(error.0)
}
/// Canonical key for an already-admitted selected documentation example.
/// Returns fixed ASCII digest bytes without an owned intermediate document.
pub fn resolved_example_key(
    snapshot: &str,
    owner: &SymbolKey,
    example: &str,
) -> Result<[u8; 64], Error> {
    records::hash(
        &encoding::ExampleSource {
            snapshot,
            owner,
            example,
        },
        MAX_METADATA_BYTES,
    )
    .map_err(canonical_error)
}
impl Binding2 {
    pub fn original(&self, original: OriginalSource2) -> Option<&SourceInput2> {
        self.sources
            .rows()
            .binary_search_by_key(&original, |row| row.original)
            .ok()
            .map(|at| &self.sources.rows()[at])
    }
    pub fn root_manifest(&self) -> Option<&SourceInput2> {
        self.root_manifest.and_then(|id| self.original(id))
    }
    /// Admit complete retained capacities before body hashing or temporary indexes.
    pub fn admit(&self, retained_metadata_bytes: usize) -> Result<Admission2, Error> {
        bounded(
            self.compiler_input.text.capacity(),
            MAX_CAPTURE2_BYTES,
            "resolved compiler input",
        )?;
        if let Some(example) = &self.example_input {
            bounded(example.text.capacity(), MAX_EXAMPLE_BYTES, "example bytes")?;
        }
        let mut budget = Budget::new(retained_metadata_bytes)?;
        budget.add(size_of::<Self>() - size_of::<SourceInputs2>())?;
        for text in [
            &self.identity_profile,
            &self.export_digest,
            &self.snapshot,
            &self.toolchain.compiler_digest,
            &self.toolchain.catalog_digest,
            &self.toolchain.bundle_digest,
            &self.toolchain.bridge_digest,
            &self.target,
            &self.configuration.canonical,
            &self.configuration.digest,
            &self.configuration.catalog_digest,
            &self.compiler_input.sha256,
        ] {
            budget.string(text)?;
        }
        budget.add(self.root.path.capacity())?;
        budget.vector::<String>(self.mappings.capacity())?;
        for mapping in &self.mappings {
            budget.string(mapping)?;
        }
        budget.vector::<Parameter>(self.parameters.capacity())?;
        for parameter in &self.parameters {
            budget.string(&parameter.label)?;
            budget.string(&parameter.kind)?;
        }
        if let Some(example) = &self.example_input {
            budget.string(&example.sha256)?;
        }
        if let Some(declaration) = &self.declaration {
            budget.string(&declaration.source)?;
            budget.string(&declaration.digest)?;
        }
        let symbol = match &self.test {
            TestIdentity::Symbol(symbol) => {
                require(symbol.key.kind == SymbolKind::Function, "test symbol kind")?;
                symbol
            }
            TestIdentity::Example(example) => {
                bounded(example.example.len(), MAX_NAME_BYTES, "example identity")?;
                require(!example.example.is_empty(), "example identity")?;
                budget.string(&example.example)?;
                &example.owner
            }
        };
        budget.string(&symbol.snapshot)?;
        budget.key(&symbol.key)?;
        let sources = self.sources.admit(budget.used)?;
        require(
            self.identity_profile == "resolved-v2",
            "resolved identity profile",
        )?;
        for digest in [
            &self.export_digest,
            &self.snapshot,
            &self.toolchain.compiler_digest,
            &self.toolchain.catalog_digest,
            &self.toolchain.bundle_digest,
            &self.toolchain.bridge_digest,
            &self.configuration.digest,
            &self.configuration.catalog_digest,
        ] {
            require(valid_digest(digest), "resolved identity digest")?;
        }
        require(symbol.snapshot == self.snapshot, "test snapshot")?;
        require(
            matches_digest(&self.configuration.canonical, &self.configuration.digest),
            "selected Configuration digest",
        )?;
        bounded(self.target.len(), MAX_NAME_BYTES, "target name")?;
        require(
            !self.target.is_empty()
                && self.target.is_ascii()
                && !self.target.contains(char::is_whitespace),
            "target triple",
        )?;
        self.root.validate_shape()?;
        payload(
            &self.compiler_input,
            MAX_CAPTURE2_BYTES,
            "resolved compiler input",
        )?;
        require(
            rava_source::json_input::version(
                self.compiler_input.text.as_bytes(),
                MAX_CAPTURE2_BYTES,
            )
            .map_err(|_| Error::Invalid("compiler capture version"))?
                == 2,
            "resolved compiler capture version",
        )?;
        require(
            matches!(self.test, TestIdentity::Example(_)) == self.example_input.is_some(),
            "example input identity",
        )?;
        let mut examples = self
            .sources
            .rows()
            .iter()
            .filter(|source| source.kind == SourceKind2::Example);
        if let Some(example) = &self.example_input {
            payload(example, MAX_EXAMPLE_BYTES, "example bytes")?;
            let source = examples
                .next()
                .ok_or(Error::Invalid("generated example source"))?;
            require(
                source.digest == example.sha256 && source.text == example.text,
                "generated example payload",
            )?;
        } else {
            require(
                examples.next().is_none(),
                "unexpected generated example source",
            )?;
        }
        if let Some(original) = self.root_manifest {
            require(
                self.original(original)
                    .is_some_and(|source| source.kind == SourceKind2::Manifest),
                "root manifest original",
            )?;
        }
        if let Some(declaration) = &self.declaration {
            let source = self
                .original(declaration.original)
                .ok_or(Error::Invalid("declaration original"))?;
            let start = usize::try_from(declaration.start)
                .map_err(|_| Error::Invalid("declaration range"))?;
            let end = usize::try_from(declaration.end)
                .map_err(|_| Error::Invalid("declaration range"))?;
            require(
                source.key == declaration.source
                    && source.digest == declaration.digest
                    && source.kind != SourceKind2::Manifest
                    && start <= end
                    && end <= source.text.len()
                    && source.text.is_char_boundary(start)
                    && source.text.is_char_boundary(end),
                "declaration range or identity",
            )?;
            require(
                source.kind == SourceKind2::Module,
                "declaration source kind",
            )?;
        }
        // The sorted index is temporary and shares the same metadata allowance.
        let mut check = Budget::new(sources.metadata_bytes)?;
        check.vector::<usize>(self.parameters.len())?;
        check.add(size_of::<Vec<usize>>())?;
        let mut labels = Vec::new();
        labels
            .try_reserve_exact(self.parameters.len())
            .map_err(|_| Error::Allocation)?;
        check.vector::<usize>(labels.capacity().saturating_sub(self.parameters.len()))?;
        for (at, parameter) in self.parameters.iter().enumerate() {
            require(!parameter.label.is_empty(), "test parameter label")?;
            require(
                matches!(
                    parameter.kind.as_str(),
                    "FileRead"
                        | "FileWrite"
                        | "State"
                        | "Clock"
                        | "ApplicationUrls"
                        | "ProviderGrant"
                        | "TaskAuthority"
                ),
                "test capability kind",
            )?;
            labels.push(at);
        }
        labels.sort_unstable_by(|a, b| self.parameters[*a].label.cmp(&self.parameters[*b].label));
        require(
            labels
                .windows(2)
                .all(|pair| self.parameters[pair[0]].label != self.parameters[pair[1]].label),
            "duplicate parameter label",
        )?;
        Ok(Admission2 {
            metadata_bytes: sources.metadata_bytes,
            peak_metadata_bytes: sources.peak_metadata_bytes.max(check.used),
            compiler_input_bytes: self.compiler_input.text.capacity(),
            module_bytes: sources.module_bytes,
            example_bytes: sources.example_bytes
                + self
                    .example_input
                    .as_ref()
                    .map_or(0, |value| value.text.capacity()),
        })
    }
    pub fn digest(&self, retained_metadata_bytes: usize) -> Result<String, Error> {
        let admission = self.admit(retained_metadata_bytes)?;
        let mut budget = Budget::new(admission.metadata_bytes)?;
        let hash =
            records::hash(&encoding::Binding(self), MAX_CAPSULE2_BYTES).map_err(canonical_error)?;
        output_digest(hash, &mut budget)
    }
}
impl Capsule2 {
    fn admission(&self, retained: usize) -> Result<Admission2, Error> {
        let mut budget = Budget::new(retained)?;
        budget.add(size_of::<Self>() - size_of::<Binding2>())?;
        for text in [&self.schema, &self.binding_digest, &self.prepared_digest] {
            budget.string(text)?;
        }
        if let Some(artifact) = &self.artifact {
            budget.string(&artifact.sha256)?;
        }
        self.binding.admit(budget.used)
    }
    pub fn new(
        binding: Binding2,
        artifact: Option<ArtifactIdentity>,
        retained_metadata_bytes: usize,
    ) -> Result<Self, Error> {
        let mut value = Self {
            schema: String::new(),
            version: 2,
            binding,
            binding_digest: String::new(),
            artifact,
            prepared_digest: String::new(),
        };
        let admission = value.admission(retained_metadata_bytes)?;
        let mut budget = Budget::new(admission.metadata_bytes)?;
        let schema = "rava.test-capsule";
        budget.add(schema.len())?;
        value
            .schema
            .try_reserve_exact(schema.len())
            .map_err(|_| Error::Allocation)?;
        budget.add(value.schema.capacity().saturating_sub(schema.len()))?;
        value.schema.push_str(schema);
        value.binding_digest = output_digest(
            records::hash(&encoding::Binding(&value.binding), MAX_CAPSULE2_BYTES)
                .map_err(canonical_error)?,
            &mut budget,
        )?;
        value.prepared_digest = output_digest(
            records::hash(
                &encoding::Prepared(&value.binding_digest, &value.artifact),
                MAX_RESOLVED_METADATA,
            )
            .map_err(canonical_error)?,
            &mut budget,
        )?;
        value.validate(retained_metadata_bytes)?;
        Ok(value)
    }
    pub fn validate(&self, retained_metadata_bytes: usize) -> Result<Admission2, Error> {
        let admission = self.admission(retained_metadata_bytes)?;
        require(
            self.schema == "rava.test-capsule" && self.version == 2,
            "resolved capsule schema/version",
        )?;
        require(
            valid_digest(&self.binding_digest)
                && self.binding_digest.as_bytes()
                    == records::hash(&encoding::Binding(&self.binding), MAX_CAPSULE2_BYTES)
                        .map_err(canonical_error)?,
            "resolved binding digest",
        )?;
        require(
            matches!(self.binding.engine, Engine::Native) == self.artifact.is_some(),
            "engine artifact identity",
        )?;
        if let Some(artifact) = &self.artifact {
            require(
                valid_digest(&artifact.sha256) && artifact.byte_length > 0,
                "artifact identity",
            )?;
        }
        require(
            valid_digest(&self.prepared_digest)
                && self.prepared_digest.as_bytes()
                    == records::hash(
                        &encoding::Prepared(&self.binding_digest, &self.artifact),
                        MAX_RESOLVED_METADATA,
                    )
                    .map_err(canonical_error)?,
            "resolved prepared digest",
        )?;
        Ok(admission)
    }
    pub fn validate_worker(
        &self,
        toolchain: &ToolchainIdentity,
        target: &str,
        engine: Engine,
        embedded_binding: Option<&str>,
        executable: Option<&File>,
        retained_metadata_bytes: usize,
    ) -> Result<(RootPin, Admission2), Error> {
        let mut admission = self.validate(retained_metadata_bytes)?;
        let mut budget = Budget::new(admission.metadata_bytes)?;
        require(
            self.binding.toolchain == *toolchain
                && self.binding.target == target
                && self.binding.engine == engine,
            "worker toolchain/target/engine",
        )?;
        require(self.binding.declaration.is_some(), "runnable declaration")?;
        match engine {
            Engine::Native => {
                require(
                    embedded_binding == Some(self.binding_digest.as_str()),
                    "embedded native binding",
                )?;
                let executable =
                    executable.ok_or(Error::Invalid("native executable descriptor"))?;
                // hash_file returns one fixed-size hexadecimal String; its retained
                // object and temporary allocation coexist with the capsule here.
                let before = budget.used;
                budget.add(size_of::<ArtifactIdentity>() + 64)?;
                let actual = hash_file(executable)?;
                budget.add(actual.sha256.capacity().saturating_sub(64))?;
                require(
                    Some(&actual) == self.artifact.as_ref(),
                    "native executable identity",
                )?;
                admission.peak_metadata_bytes = admission.peak_metadata_bytes.max(budget.used);
                drop(actual);
                budget.used = before;
            }
            Engine::Reference => require(
                embedded_binding.is_none() && executable.is_none(),
                "reference artifact identity",
            )?,
        }
        let pin = pin(&self.binding.root, &mut budget)?;
        admission.metadata_bytes = budget.used;
        admission.peak_metadata_bytes = admission.peak_metadata_bytes.max(budget.used);
        Ok((pin, admission))
    }
    /// The encoded transport has its separate admitted arena alongside the records.
    pub fn encode(&self, retained_metadata_bytes: usize) -> Result<Vec<u8>, Error> {
        self.validate(retained_metadata_bytes)?;
        let mut count = Encode {
            bytes: None,
            length: 0,
        };
        serde_json::to_writer(&mut count, self)
            .map_err(|_| Error::Limit("encoded resolved capsule"))?;
        count.write_all(b"\n")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(count.length)
            .map_err(|_| Error::Allocation)?;
        bounded(
            bytes.capacity(),
            MAX_CAPSULE2_BYTES,
            "encoded resolved capsule",
        )?;
        let mut output = Encode {
            bytes: Some(&mut bytes),
            length: 0,
        };
        serde_json::to_writer(&mut output, self)
            .map_err(|_| Error::Invalid("resolved capsule serialization"))?;
        output.write_all(b"\n")?;
        require(
            output.length == count.length,
            "resolved capsule encoding length",
        )?;
        Ok(bytes)
    }
}
#[cfg(unix)]
fn pin(root: &RootIdentity, budget: &mut Budget) -> Result<RootPin, Error> {
    use std::os::unix::{ffi::OsStringExt, fs::MetadataExt};
    root.validate_shape()?;
    budget.add(size_of::<RootPin>())?;
    budget.add(root.path.len())?;
    let mut path = Vec::new();
    path.try_reserve_exact(root.path.len())
        .map_err(|_| Error::Allocation)?;
    budget.add(path.capacity().saturating_sub(root.path.len()))?;
    path.extend_from_slice(&root.path);
    let path = PathBuf::from(std::ffi::OsString::from_vec(path));
    let directory = open_root(&path)?;
    let metadata = directory.metadata()?;
    require(
        (metadata.dev(), metadata.ino()) == (root.device, root.inode),
        "original root directory changed",
    )?;
    Ok(RootPin { directory, path })
}
impl Capsule2 {
    /// Recheck the retained root while admitting the temporary pathname copy.
    #[cfg(unix)]
    pub fn recheck_root(
        &self,
        retained: &RootPin,
        retained_metadata_bytes: usize,
    ) -> Result<(), Error> {
        use std::os::unix::fs::MetadataExt;
        let metadata = retained.directory.metadata()?;
        require(
            (metadata.dev(), metadata.ino()) == (self.binding.root.device, self.binding.root.inode),
            "pinned root identity",
        )?;
        let mut budget = Budget::new(retained_metadata_bytes)?;
        let current = pin(&self.binding.root, &mut budget)?;
        require(current.path == retained.path, "pinned root path")
    }
}

struct Encode<'a> {
    bytes: Option<&'a mut Vec<u8>>,
    length: usize,
}
impl Write for Encode<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.length = self
            .length
            .checked_add(bytes.len())
            .filter(|n| *n <= MAX_CAPSULE2_BYTES)
            .ok_or_else(|| io::Error::other("resolved capsule transport limit"))?;
        if let Some(output) = self.bytes.as_mut() {
            if bytes.len() > output.capacity() - output.len() {
                return Err(io::Error::other("resolved capsule capacity"));
            }
            output.extend_from_slice(bytes);
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[cfg(test)]
mod tests;
