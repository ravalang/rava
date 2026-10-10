//! Immutable inputs for the private test worker. Only verified body digests enter
//! binding metadata; the capsule retains the corresponding bytes for restoration.
use rava_source::identity::{SymbolKey, SymbolKind, valid_digest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

mod resolved;
mod resolved_sources;
mod versioned;
pub use resolved::{
    Admission2, Binding2, Capsule2, Configuration2, Declaration2, MAX_CAPSULE2_BYTES,
    MAX_CAPTURE2_BYTES, MAX_RESOLVED_METADATA, resolved_example_key,
};
pub use resolved_sources::{
    OriginalSource2, ResolvedSourceAdmission, SourceInput2, SourceInputs2, SourceKind2,
    resolved_manifest_key,
};
pub use versioned::{BindingView, DeclarationView, SourceRows, SourceView, WorkerCapsule};

pub const MAX_PROJECT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_STANDARD_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_EXAMPLE_BYTES: usize = 65_536;
pub const MAX_NAME_BYTES: usize = 16_384;
pub const MAX_SOURCES: usize = 256 + 64 + 1;
pub const MAX_METADATA_BYTES: usize = 16 * 1024 * 1024;
// Capture can repeat its standalone source as the manifest. Each module has
// three bounded names (domain/path/source name), plus fixed JSON/hash overhead.
// Six bytes per UTF-8 input byte cover JSON's largest scalar escape expansion.
pub const MAX_COMPILER_INPUT_BYTES: usize = 6
    * (2 * MAX_PROJECT_BYTES
        + MAX_STANDARD_BYTES
        + MAX_SOURCES * (3 * MAX_NAME_BYTES + 512)
        + 4 * MAX_NAME_BYTES);
// Valid compiler JSON has at most two-fold expansion when carried as one JSON
// string (escaped quotes/backslashes or JSON whitespace). Retained source and
// manifest bodies have the ordinary six-fold JSON escape upper bound.
pub const MAX_CAPSULE_BYTES: usize = 2 * MAX_COMPILER_INPUT_BYTES
    + 6 * (2 * MAX_PROJECT_BYTES + MAX_STANDARD_BYTES + MAX_EXAMPLE_BYTES)
    + MAX_METADATA_BYTES;

#[derive(Debug)]
pub enum Error {
    Invalid(&'static str),
    Limit(&'static str),
    Allocation,
    Io(io::Error),
}
impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) => write!(f, "invalid test capsule: {message}"),
            Self::Limit(name) => write!(f, "test capsule exceeds {name}"),
            Self::Allocation => f.write_str("test capsule allocation failed"),
            Self::Io(error) => write!(f, "test capsule I/O: {error}"),
        }
    }
}
impl std::error::Error for Error {}
fn require(condition: bool, message: &'static str) -> Result<(), Error> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(message))
    }
}
fn bounded(value: usize, maximum: usize, name: &'static str) -> Result<(), Error> {
    if value <= maximum {
        Ok(())
    } else {
        Err(Error::Limit(name))
    }
}
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn canonical(value: &serde_json::Value) -> Result<Vec<u8>, Error> {
    rava_source::canonical::encode(value, MAX_METADATA_BYTES).map_err(|error| match error {
        rava_source::canonical::Error::Allocation => Error::Allocation,
        rava_source::canonical::Error::Limit => Error::Limit("binding metadata"),
        _ => Error::Invalid("canonical binding metadata"),
    })
}

// Optional wire fields are present with explicit null, rather than absent.
fn required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SymbolRef {
    pub snapshot: String,
    pub key: SymbolKey,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExampleRef {
    pub owner: SymbolRef,
    pub example: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TestIdentity {
    Symbol(SymbolRef),
    Example(ExampleRef),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Assertion {
    Bool,
    Rule,
    Assessment,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    Reference,
    Native,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolchainIdentity {
    pub compiler_digest: String,
    pub catalog_digest: String,
    pub bundle_digest: String,
    pub bridge_digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub text: String,
    pub sha256: String,
}
impl Payload {
    pub fn new(text: String) -> Self {
        Self {
            sha256: digest(text.as_bytes()),
            text,
        }
    }
    fn validate(&self, maximum: usize, name: &'static str) -> Result<(), Error> {
        bounded(self.text.len(), maximum, name)?;
        require(
            valid_digest(&self.sha256) && digest(self.text.as_bytes()) == self.sha256,
            "payload digest",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootIdentity {
    pub path: Vec<u8>,
    pub device: u64,
    pub inode: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceInput {
    pub key: String,
    pub digest: String,
    pub name: String,
    pub text: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub source: String,
    pub digest: String,
    pub start: u64,
    pub end: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    pub label: String,
    pub kind: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub test: TestIdentity,
    pub assertion: Assertion,
    pub export_digest: String,
    pub snapshot: String,
    pub toolchain: ToolchainIdentity,
    pub engine: Engine,
    pub target: String,
    pub compiler_input: Payload,
    #[serde(deserialize_with = "required_option")]
    pub example_input: Option<Payload>,
    pub root: RootIdentity,
    pub manifest: Payload,
    pub mappings: Vec<String>,
    pub parameters: Vec<Parameter>,
    #[serde(deserialize_with = "required_option")]
    pub declaration: Option<Declaration>,
    pub sources: Vec<SourceInput>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactIdentity {
    pub sha256: String,
    pub byte_length: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capsule {
    pub schema: String,
    pub version: u32,
    pub binding: Binding,
    pub binding_digest: String,
    #[serde(deserialize_with = "required_option")]
    pub artifact: Option<ArtifactIdentity>,
    pub prepared_digest: String,
}
/// A local directory descriptor retained while checking the selected root again
/// before START and immediately before ordinary host resource acquisition.
#[derive(Debug)]
pub struct RootPin {
    pub directory: File,
    pub path: PathBuf,
}

impl Binding {
    pub fn validate(&self) -> Result<(), Error> {
        for value in [
            &self.export_digest,
            &self.snapshot,
            &self.toolchain.compiler_digest,
            &self.toolchain.catalog_digest,
            &self.toolchain.bundle_digest,
            &self.toolchain.bridge_digest,
        ] {
            require(valid_digest(value), "identity digest")?;
        }
        bounded(self.target.len(), MAX_NAME_BYTES, "target name")?;
        require(
            !self.target.is_empty()
                && self.target.is_ascii()
                && !self.target.contains(char::is_whitespace),
            "target triple",
        )?;
        self.root.validate_shape()?;
        let symbol = match &self.test {
            TestIdentity::Symbol(symbol) => {
                require(symbol.key.kind == SymbolKind::Function, "test symbol kind")?;
                symbol
            }
            TestIdentity::Example(example) => {
                bounded(example.example.len(), MAX_NAME_BYTES, "example identity")?;
                require(!example.example.is_empty(), "example identity")?;
                &example.owner
            }
        };
        require(symbol.snapshot == self.snapshot, "test snapshot")?;
        symbol
            .key
            .field_bytes(MAX_METADATA_BYTES)
            .map_err(|_| Error::Invalid("test symbol key"))?;
        self.compiler_input
            .validate(MAX_COMPILER_INPUT_BYTES, "compiler input")?;
        // A streaming ignored-value parser checks JSON syntax/duplicates without
        // building a second captured graph. The compiler owns its closed schema.
        unique_json(self.compiler_input.text.as_bytes())?;
        self.manifest
            .validate(MAX_PROJECT_BYTES, "manifest bytes")?;
        if let Some(example) = &self.example_input {
            example.validate(MAX_EXAMPLE_BYTES, "example bytes")?;
        }
        require(
            matches!(self.test, TestIdentity::Example(_)) == self.example_input.is_some(),
            "example input identity",
        )?;
        bounded(self.sources.len(), MAX_SOURCES, "source count")?;
        let mut keys = BTreeSet::new();
        let mut source_bytes = 0usize;
        for source in &self.sources {
            require(
                valid_digest(&source.key) && valid_digest(&source.digest),
                "source identity",
            )?;
            require(keys.insert(&source.key), "duplicate source key")?;
            bounded(source.name.len(), MAX_NAME_BYTES, "source name")?;
            source_bytes = source_bytes
                .checked_add(source.text.len())
                .ok_or(Error::Limit("source bytes"))?;
            bounded(
                source_bytes,
                MAX_PROJECT_BYTES + MAX_STANDARD_BYTES + MAX_EXAMPLE_BYTES,
                "source bytes",
            )?;
            require(
                digest(source.text.as_bytes()) == source.digest,
                "source digest",
            )?;
        }
        if let Some(declaration) = &self.declaration {
            let source = self
                .sources
                .iter()
                .find(|s| s.key == declaration.source)
                .ok_or(Error::Invalid("declaration source"))?;
            let start = usize::try_from(declaration.start)
                .map_err(|_| Error::Invalid("declaration range"))?;
            let end = usize::try_from(declaration.end)
                .map_err(|_| Error::Invalid("declaration range"))?;
            require(
                declaration.digest == source.digest
                    && start <= end
                    && end <= source.text.len()
                    && source.text.is_char_boundary(start)
                    && source.text.is_char_boundary(end),
                "declaration range or digest",
            )?;
        }
        // These are selection inputs only. No grant is acquired here.
        let mut labels = BTreeSet::new();
        let mut metadata_bytes = 0usize;
        for parameter in &self.parameters {
            require(
                !parameter.label.is_empty() && labels.insert(&parameter.label),
                "test parameter labels",
            )?;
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
            metadata_bytes = metadata_bytes
                .checked_add(parameter.label.len())
                .ok_or(Error::Limit("selection metadata"))?;
        }
        for mapping in &self.mappings {
            metadata_bytes = metadata_bytes
                .checked_add(mapping.len())
                .ok_or(Error::Limit("selection metadata"))?;
        }
        bounded(metadata_bytes, MAX_METADATA_BYTES, "selection metadata")?;
        Ok(())
    }
    /// Every body is verified before the digest metadata can omit its bytes.
    pub fn digest(&self) -> Result<String, Error> {
        self.validate()?;
        let view = BindingMetadata::new(self);
        admit_metadata(&view, MAX_METADATA_BYTES)?;
        let metadata = serde_json::to_value(&view)
            .map_err(|_| Error::Invalid("binding metadata serialization"))?;
        Ok(digest(&canonical(&metadata)?))
    }
}
#[derive(Serialize)]
struct BodyMetadata<'a> {
    sha256: &'a str,
    byte_length: usize,
}
impl<'a> From<&'a Payload> for BodyMetadata<'a> {
    fn from(value: &'a Payload) -> Self {
        Self {
            sha256: &value.sha256,
            byte_length: value.text.len(),
        }
    }
}
#[derive(Serialize)]
struct SourceMetadata<'a> {
    key: &'a str,
    digest: &'a str,
    name: &'a str,
    byte_length: usize,
}
struct SourceMetadataList<'a>(&'a [SourceInput]);
impl Serialize for SourceMetadataList<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for source in self.0 {
            sequence.serialize_element(&SourceMetadata {
                key: &source.key,
                digest: &source.digest,
                name: &source.name,
                byte_length: source.text.len(),
            })?;
        }
        sequence.end()
    }
}
#[derive(Serialize)]
struct BindingMetadata<'a> {
    schema: &'static str,
    version: u32,
    test: &'a TestIdentity,
    assertion: Assertion,
    export_digest: &'a str,
    snapshot: &'a str,
    toolchain: &'a ToolchainIdentity,
    engine: Engine,
    target: &'a str,
    compiler_input: BodyMetadata<'a>,
    example_input: Option<BodyMetadata<'a>>,
    root: &'a RootIdentity,
    manifest: BodyMetadata<'a>,
    mappings: &'a [String],
    parameters: &'a [Parameter],
    declaration: &'a Option<Declaration>,
    sources: SourceMetadataList<'a>,
}
impl<'a> BindingMetadata<'a> {
    fn new(value: &'a Binding) -> Self {
        Self {
            schema: "rava.test-binding",
            version: 1,
            test: &value.test,
            assertion: value.assertion,
            export_digest: &value.export_digest,
            snapshot: &value.snapshot,
            toolchain: &value.toolchain,
            engine: value.engine,
            target: &value.target,
            compiler_input: (&value.compiler_input).into(),
            example_input: value.example_input.as_ref().map(Into::into),
            root: &value.root,
            manifest: (&value.manifest).into(),
            mappings: &value.mappings,
            parameters: &value.parameters,
            declaration: &value.declaration,
            sources: SourceMetadataList(&value.sources),
        }
    }
}
struct CanonicalCounter {
    bytes: usize,
    maximum: usize,
}
impl Write for CanonicalCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // serde_json emits minimal ASCII escaping and valid UTF-8. Canonical
        // encoding keeps each ASCII byte; a UTF-8 scalar expands to one or two
        // six-byte UTF-16 escapes. Continuations add nothing, even across writes.
        for &byte in bytes {
            let amount = match byte {
                0..=0x7f => 1,
                0x80..=0xbf => 0,
                0xc0..=0xef => 6,
                _ => 12,
            };
            self.bytes = self
                .bytes
                .checked_add(amount)
                .filter(|&n| n <= self.maximum)
                .ok_or_else(|| io::Error::other("canonical metadata limit"))?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn admit_metadata(value: &impl Serialize, maximum: usize) -> Result<usize, Error> {
    let mut counter = CanonicalCounter { bytes: 0, maximum };
    serde_json::to_writer(&mut counter, value).map_err(|_| Error::Limit("binding metadata"))?;
    counter
        .write_all(b"\n")
        .map_err(|_| Error::Limit("binding metadata"))?;
    Ok(counter.bytes)
}

fn prepared(binding_digest: &str, artifact: &Option<ArtifactIdentity>) -> Result<String, Error> {
    Ok(digest(&canonical(
        &serde_json::json!({"binding_digest":binding_digest,"artifact":artifact}),
    )?))
}
impl Capsule {
    pub fn new(binding: Binding, artifact: Option<ArtifactIdentity>) -> Result<Self, Error> {
        let binding_digest = binding.digest()?;
        let prepared_digest = prepared(&binding_digest, &artifact)?;
        let value = Self {
            schema: "rava.test-capsule".into(),
            version: 1,
            binding,
            binding_digest,
            artifact,
            prepared_digest,
        };
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<(), Error> {
        require(
            self.schema == "rava.test-capsule" && self.version == 1,
            "schema/version",
        )?;
        require(
            valid_digest(&self.binding_digest) && self.binding.digest()? == self.binding_digest,
            "binding digest",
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
                && prepared(&self.binding_digest, &self.artifact)? == self.prepared_digest,
            "prepared digest",
        )
    }
    pub fn validate_worker(
        &self,
        toolchain: &ToolchainIdentity,
        target: &str,
        engine: Engine,
        embedded_binding: Option<&str>,
        executable: Option<&File>,
    ) -> Result<RootPin, Error> {
        self.validate()?;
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
                require(
                    Some(hash_file(executable)?) == self.artifact,
                    "native executable identity",
                )?;
            }
            Engine::Reference => require(
                embedded_binding.is_none() && executable.is_none(),
                "reference artifact identity",
            )?,
        }
        self.binding.root.pin()
    }
    /// The reader checks its regular-file byte bound before reserving input.
    pub fn read(file: &mut File) -> Result<Self, Error> {
        let metadata = file.metadata()?;
        require(metadata.is_file(), "capsule must be a regular file")?;
        let length =
            usize::try_from(metadata.len()).map_err(|_| Error::Limit("encoded capsule"))?;
        bounded(length, MAX_CAPSULE_BYTES, "encoded capsule")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| Error::Allocation)?;
        let mut chunk = [0u8; 65_536];
        loop {
            let count = file.read(&mut chunk)?;
            if count == 0 {
                break;
            }
            let total = bytes
                .len()
                .checked_add(count)
                .ok_or(Error::Limit("encoded capsule"))?;
            bounded(total, MAX_CAPSULE_BYTES, "encoded capsule")?;
            bytes.try_reserve(count).map_err(|_| Error::Allocation)?;
            bytes.extend_from_slice(&chunk[..count]);
        }
        require(
            bytes.len() == length && file.metadata()?.len() == metadata.len(),
            "capsule length changed while reading",
        )?;
        unique_json(&bytes)?;
        let value: Self =
            serde_json::from_slice(&bytes).map_err(|_| Error::Invalid("capsule JSON schema"))?;
        value.validate()?;
        Ok(value)
    }
    /// Encode through a bounded writer; no partial document is returned.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        self.validate()?;
        let mut writer = BoundedWriter {
            bytes: Vec::new(),
            failure: None,
        };
        serde_json::to_writer(&mut writer, self).map_err(|_| {
            writer
                .failure
                .take()
                .unwrap_or(Error::Invalid("capsule serialization"))
        })?;
        writer.write_all(b"\n").map_err(Error::Io)?;
        Ok(writer.bytes)
    }
}
struct BoundedWriter {
    bytes: Vec<u8>,
    failure: Option<Error>,
}
impl Write for BoundedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self
            .bytes
            .len()
            .checked_add(bytes.len())
            .is_none_or(|n| n > MAX_CAPSULE_BYTES)
        {
            self.failure = Some(Error::Limit("encoded capsule"));
            return Err(io::Error::other("capsule encoded-byte limit"));
        }
        if self.bytes.try_reserve(bytes.len()).is_err() {
            self.failure = Some(Error::Allocation);
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Validate syntax and unique members recursively without retaining body values.
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Unique;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("unique-key JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_string<E: serde::de::Error>(self, _: String) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut input: A,
            ) -> Result<Unique, A::Error> {
                while input.next_element::<Unique>()?.is_some() {}
                Ok(Unique)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut input: A,
            ) -> Result<Unique, A::Error> {
                use serde::de::Error;
                let mut keys = BTreeSet::new();
                while let Some(key) = input.next_key::<String>()? {
                    if !keys.insert(key) {
                        return Err(A::Error::custom("duplicate JSON key"));
                    }
                    input.next_value::<Unique>()?;
                }
                Ok(Unique)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}
fn unique_json(bytes: &[u8]) -> Result<(), Error> {
    serde_json::from_slice::<Unique>(bytes)
        .map(|_| ())
        .map_err(|_| Error::Invalid("JSON syntax or duplicate fields"))
}

#[cfg(unix)]
impl RootIdentity {
    fn validate_shape(&self) -> Result<(), Error> {
        use std::os::unix::ffi::OsStrExt;
        bounded(self.path.len(), MAX_NAME_BYTES, "root path")?;
        require(
            !self.path.contains(&0)
                && Path::new(std::ffi::OsStr::from_bytes(&self.path)).is_absolute(),
            "absolute root path",
        )
    }
    pub fn capture(path: &Path) -> Result<Self, Error> {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
        let path = path.canonicalize()?;
        let directory = open_root(&path)?;
        let metadata = directory.metadata()?;
        let value = Self {
            path: path.as_os_str().as_bytes().to_vec(),
            device: metadata.dev(),
            inode: metadata.ino(),
        };
        value.validate_shape()?;
        Ok(value)
    }
    pub fn pin(&self) -> Result<RootPin, Error> {
        use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
        self.validate_shape()?;
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(&self.path));
        let directory = open_root(&path)?;
        let metadata = directory.metadata()?;
        require(
            (metadata.dev(), metadata.ino()) == (self.device, self.inode),
            "original root directory changed",
        )?;
        Ok(RootPin { directory, path })
    }
    pub fn recheck(&self, pin: &RootPin) -> Result<(), Error> {
        use std::os::unix::fs::MetadataExt;
        let metadata = pin.directory.metadata()?;
        require(
            (metadata.dev(), metadata.ino()) == (self.device, self.inode),
            "pinned root identity",
        )?;
        let current = self.pin()?;
        require(current.path == pin.path, "pinned root path")
    }
}
#[cfg(unix)]
fn open_root(path: &Path) -> Result<File, Error> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    require(file.metadata()?.is_dir(), "root must be a directory")?;
    Ok(file)
}
#[cfg(unix)]
pub fn hash_file(file: &File) -> Result<ArtifactIdentity, Error> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let before = file.metadata()?;
    require(before.is_file(), "artifact must be a regular file")?;
    let mut hash = Sha256::new();
    let mut offset = 0u64;
    let mut bytes = [0u8; 65_536];
    loop {
        let count = file.read_at(&mut bytes, offset)?;
        if count == 0 {
            break;
        }
        offset = offset
            .checked_add(count as u64)
            .ok_or(Error::Limit("artifact size"))?;
        require(offset <= before.len(), "artifact grew while hashing")?;
        hash.update(&bytes[..count]);
    }
    let after = file.metadata()?;
    require(
        offset == before.len()
            && before.len() == after.len()
            && before.mtime() == after.mtime()
            && before.mtime_nsec() == after.mtime_nsec()
            && before.ctime() == after.ctime()
            && before.ctime_nsec() == after.ctime_nsec(),
        "artifact changed while hashing",
    )?;
    Ok(ArtifactIdentity {
        sha256: format!("{:x}", hash.finalize()),
        byte_length: offset,
    })
}

#[cfg(test)]
#[path = "test_capsule/tests.rs"]
mod tests;
