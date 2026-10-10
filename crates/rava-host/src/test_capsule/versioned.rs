//! Versioned private transport keeps each binding's exact digest representation.
use super::*;

#[derive(Debug)]
pub enum WorkerCapsule {
    Project(Capsule),
    Resolved(Capsule2),
}
#[derive(Clone, Copy)]
pub struct DeclarationView<'a> {
    pub source: &'a str,
    pub digest: &'a str,
    pub original: Option<OriginalSource2>,
    pub start: u64,
    pub end: u64,
}
pub struct BindingView<'a> {
    pub test: &'a TestIdentity,
    pub assertion: Assertion,
    pub export_digest: &'a str,
    pub snapshot: &'a str,
    pub toolchain: &'a ToolchainIdentity,
    pub engine: Engine,
    pub target: &'a str,
    pub configuration: Option<&'a Configuration2>,
    pub compiler_input: &'a Payload,
    pub example_input: Option<&'a Payload>,
    pub root: &'a RootIdentity,
    pub manifest: Option<&'a str>,
    pub root_manifest: Option<OriginalSource2>,
    pub mappings: &'a [String],
    pub parameters: &'a [Parameter],
    pub declaration: Option<DeclarationView<'a>>,
    pub sources: SourceRows<'a>,
}
#[derive(Clone, Copy)]
pub struct SourceView<'a> {
    pub kind: Option<SourceKind2>,
    pub key: &'a str,
    pub digest: &'a str,
    pub original: Option<OriginalSource2>,
    pub name: &'a str,
    pub text: &'a str,
}
#[derive(Clone)]
pub enum SourceRows<'a> {
    Project(std::slice::Iter<'a, SourceInput>),
    Resolved(std::slice::Iter<'a, SourceInput2>),
}
impl<'a> Iterator for SourceRows<'a> {
    type Item = SourceView<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Project(rows) => rows.next().map(|row| SourceView {
                kind: None,
                key: &row.key,
                digest: &row.digest,
                original: None,
                name: &row.name,
                text: &row.text,
            }),
            Self::Resolved(rows) => rows.next().map(|row| SourceView {
                kind: Some(row.kind),
                key: &row.key,
                digest: &row.digest,
                original: Some(row.original),
                name: &row.name,
                text: &row.text,
            }),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let length = match self {
            Self::Project(rows) => rows.len(),
            Self::Resolved(rows) => rows.len(),
        };
        (length, Some(length))
    }
}
impl ExactSizeIterator for SourceRows<'_> {}
impl WorkerCapsule {
    pub fn version(&self) -> u32 {
        match self {
            Self::Project(_) => 1,
            Self::Resolved(_) => 2,
        }
    }
    pub fn identity_profile(&self) -> &'static str {
        match self {
            Self::Project(_) => "project-v1",
            Self::Resolved(_) => "resolved-v2",
        }
    }
    pub fn binding_digest(&self) -> &str {
        match self {
            Self::Project(value) => &value.binding_digest,
            Self::Resolved(value) => &value.binding_digest,
        }
    }
    pub fn prepared_digest(&self) -> &str {
        match self {
            Self::Project(value) => &value.prepared_digest,
            Self::Resolved(value) => &value.prepared_digest,
        }
    }
    pub fn artifact(&self) -> Option<&ArtifactIdentity> {
        match self {
            Self::Project(value) => value.artifact.as_ref(),
            Self::Resolved(value) => value.artifact.as_ref(),
        }
    }
    pub fn binding(&self) -> BindingView<'_> {
        match self {
            Self::Project(value) => {
                let v = &value.binding;
                BindingView {
                    test: &v.test,
                    assertion: v.assertion,
                    export_digest: &v.export_digest,
                    snapshot: &v.snapshot,
                    toolchain: &v.toolchain,
                    engine: v.engine,
                    target: &v.target,
                    configuration: None,
                    compiler_input: &v.compiler_input,
                    example_input: v.example_input.as_ref(),
                    root: &v.root,
                    manifest: Some(&v.manifest.text),
                    root_manifest: None,
                    mappings: &v.mappings,
                    parameters: &v.parameters,
                    declaration: v.declaration.as_ref().map(|d| DeclarationView {
                        source: &d.source,
                        digest: &d.digest,
                        original: None,
                        start: d.start,
                        end: d.end,
                    }),
                    sources: SourceRows::Project(v.sources.iter()),
                }
            }
            Self::Resolved(value) => {
                let v = &value.binding;
                BindingView {
                    test: &v.test,
                    assertion: v.assertion,
                    export_digest: &v.export_digest,
                    snapshot: &v.snapshot,
                    toolchain: &v.toolchain,
                    engine: v.engine,
                    target: &v.target,
                    configuration: Some(&v.configuration),
                    compiler_input: &v.compiler_input,
                    example_input: v.example_input.as_ref(),
                    root: &v.root,
                    manifest: v.root_manifest().map(|row| row.text.as_str()),
                    root_manifest: v.root_manifest,
                    mappings: &v.mappings,
                    parameters: &v.parameters,
                    declaration: v.declaration.as_ref().map(|d| DeclarationView {
                        source: &d.source,
                        digest: &d.digest,
                        original: Some(d.original),
                        start: d.start,
                        end: d.end,
                    }),
                    sources: SourceRows::Resolved(v.sources.rows().iter()),
                }
            }
        }
    }
    pub fn validate_worker(
        &self,
        toolchain: &ToolchainIdentity,
        target: &str,
        engine: Engine,
        embedded_binding: Option<&str>,
        executable: Option<&File>,
        retained_metadata_bytes: usize,
    ) -> Result<(RootPin, Option<Admission2>), Error> {
        match self {
            Self::Project(value) => value
                .validate_worker(toolchain, target, engine, embedded_binding, executable)
                .map(|pin| (pin, None)),
            Self::Resolved(value) => value
                .validate_worker(
                    toolchain,
                    target,
                    engine,
                    embedded_binding,
                    executable,
                    retained_metadata_bytes,
                )
                .map(|(pin, admission)| (pin, Some(admission))),
        }
    }
    pub fn recheck_root(&self, pin: &RootPin, retained_metadata_bytes: usize) -> Result<(), Error> {
        match self {
            Self::Project(value) => value.binding.root.recheck(pin),
            Self::Resolved(value) => value.recheck_root(pin, retained_metadata_bytes),
        }
    }
    pub fn encode(&self, retained_metadata_bytes: usize) -> Result<Vec<u8>, Error> {
        match self {
            Self::Project(value) => value.encode(),
            Self::Resolved(value) => value.encode(retained_metadata_bytes),
        }
    }
    pub fn decode(bytes: &[u8], retained_metadata_bytes: usize) -> Result<Self, Error> {
        const MAXIMUM: usize = if MAX_CAPSULE_BYTES > MAX_CAPSULE2_BYTES {
            MAX_CAPSULE_BYTES
        } else {
            MAX_CAPSULE2_BYTES
        };
        match rava_source::json_input::version(bytes, MAXIMUM)
            .map_err(|_| Error::Invalid("capsule transport version"))?
        {
            1 => {
                bounded(bytes.len(), MAX_CAPSULE_BYTES, "encoded capsule")?;
                unique_json(bytes)?;
                let value: Capsule = serde_json::from_slice(bytes)
                    .map_err(|_| Error::Invalid("capsule JSON schema"))?;
                value.validate()?;
                Ok(Self::Project(value))
            }
            2 => Capsule2::decode(bytes, retained_metadata_bytes).map(Self::Resolved),
            _ => Err(Error::Invalid("capsule transport version")),
        }
    }
    pub fn read(file: &mut File, retained_metadata_bytes: usize) -> Result<Self, Error> {
        let metadata = file.metadata()?;
        require(metadata.is_file(), "capsule must be a regular file")?;
        let length =
            usize::try_from(metadata.len()).map_err(|_| Error::Limit("encoded capsule"))?;
        let maximum = MAX_CAPSULE_BYTES.max(MAX_CAPSULE2_BYTES);
        bounded(length, maximum, "encoded capsule")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| Error::Allocation)?;
        bounded(bytes.capacity(), maximum, "capsule buffer capacity")?;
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
            require(total <= length, "capsule length changed while reading")?;
            bytes.extend_from_slice(&chunk[..count]);
        }
        require(
            bytes.len() == length && file.metadata()?.len() == metadata.len(),
            "capsule length changed while reading",
        )?;
        Self::decode(&bytes, retained_metadata_bytes)
    }
}
