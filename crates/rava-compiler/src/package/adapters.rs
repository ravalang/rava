//! Derived adapter records (Design 61 section 2, Design 111 decision 2).
//!
//! In a native configuration the compiler derives one Descriptor per native
//! declaration from the checked wrapper source: each operation's closed
//! signature and representation closure, its contract symbol's identity, the
//! declared native inputs with their verified digests, and the recipes for
//! the configuration's target. Nothing here runs native code, and nothing
//! here depends on an admission, a build or the package's own content digest.
use super::{
    Package,
    native::{self, NativeDeclaration, native_error, native_error_at},
};
use rava_core::adapters::AdapterLayout;
use rava_source::{
    Diagnostic,
    identity::{ModuleIdentity, SymbolKey, SymbolKind},
    native::*,
    package_identity::Digest,
};
use serde::Serialize;
use sha2::{Digest as _, Sha256};
use std::path::PathBuf;

/// One adapter's derived records.
#[derive(Clone, Debug)]
pub struct AdapterDerivation {
    pub descriptor: Descriptor,
    pub digest: Digest,
    /// Each operation's representation closure, in operation order.
    pub representations: Vec<Representation>,
    /// The declaration's path and its package root.
    pub path: String,
    pub root: PathBuf,
}

fn file_digest(bytes: &[u8]) -> Digest {
    Digest::parse(&format!("{:x}", Sha256::digest(bytes))).expect("SHA-256 hex")
}

fn record_digest<T: Serialize>(record: &T) -> Result<Digest, Diagnostic> {
    encode_with_digest(record, MAX_DESCRIPTOR_BYTES)
        .map(|(_, digest)| digest)
        .map_err(|error| native_error(error.detail, error.reason))
}

#[derive(Serialize)]
struct SourceManifest<'a> {
    schema: &'static str,
    version: u64,
    files: &'a [InventoryRow],
}

#[derive(Serialize)]
struct PairedToolchain<'a> {
    schema: &'static str,
    version: u64,
    release_version: &'a str,
    compiler: &'a Digest,
    core_catalog: &'a Digest,
    runtime: &'a Digest,
    reference_runner: &'a Digest,
    private_bridge: &'a Digest,
}

#[derive(Serialize)]
struct ContractIdentity {
    schema: &'static str,
    version: u64,
    symbol: SymbolKey,
    source: Digest,
}

impl Package {
    /// The adapter table layout a compiled program binds: each adapter's
    /// canonical owner and key, and each operation's key and labels.
    pub fn adapter_layouts(&self) -> Result<Vec<AdapterLayout>, Diagnostic> {
        let Some(table) = self.bridge_table()? else {
            return Ok(Vec::new());
        };
        table
            .adapters
            .iter()
            .map(|adapter| {
                let owner = encode_record(&adapter.owner, 64 * 1024)
                    .map_err(|error| native_error(error.detail, error.reason))?;
                Ok(AdapterLayout {
                    owner: String::from_utf8(owner)
                        .expect("canonical JSON is ASCII")
                        .trim_end()
                        .to_string(),
                    key: adapter.adapter_key.clone(),
                    operations: adapter
                        .bridges
                        .iter()
                        .map(|bridge| {
                            (
                                bridge.key.clone(),
                                bridge
                                    .parameters
                                    .iter()
                                    .map(|(label, _)| label.clone())
                                    .collect(),
                            )
                        })
                        .collect(),
                })
            })
            .collect()
    }

    /// Check the package and derive every adapter's Descriptor, in adapter
    /// table order.
    pub fn adapter_derivations(&self) -> Result<Vec<AdapterDerivation>, Vec<Diagnostic>> {
        let Some(table) = self.bridge_table().map_err(|d| vec![d])? else {
            return Ok(Vec::new());
        };
        let configuration = self.configuration().ok_or_else(|| {
            vec![native_error(
                "deriving adapter descriptors needs a native configuration",
                NativeReason::UnsupportedContext,
            )]
        })?;
        let toolchain = &configuration.record().toolchain;
        let target = configuration.record().target.as_str();
        let (module, calls) = self
            .linked_with_standard(true, None)
            .map_err(|d| self.finish_errors(vec![d]))?;
        let projections = crate::elaboration::export::adapter_projections(module, &calls)
            .map_err(|d| self.finish_errors(d))?;
        let declarations = native::declarations(self).map_err(|d| vec![d])?;
        let paired = record_digest(&PairedToolchain {
            schema: "rava.native.paired-toolchain",
            version: 1,
            release_version: &toolchain.release_version,
            compiler: &toolchain.compiler,
            core_catalog: &toolchain.core_catalog,
            runtime: &toolchain.runtime,
            reference_runner: &toolchain.reference_runner,
            private_bridge: &toolchain.private_bridge,
        })
        .map_err(|d| vec![d])?;
        let unavailable = |what: &str| {
            vec![native_error(
                format!(
                    "this configuration has no {what}; select native composition with --native-policy"
                ),
                NativeReason::UnsupportedContext,
            )]
        };
        let sdk_source = toolchain
            .native_sdk
            .clone()
            .ok_or_else(|| unavailable("adapter SDK"))?;
        let rust_toolchain = toolchain
            .rust_toolchain
            .clone()
            .ok_or_else(|| unavailable("Rust toolchain"))?;
        let native_toolchain = toolchain
            .native_tools
            .iter()
            .find(|tool| tool.key == "cc")
            .map(|tool| tool.digest.clone())
            .ok_or_else(|| unavailable("C compiler"))?;
        let mut result = Vec::with_capacity(table.adapters.len());
        for adapter in &table.adapters {
            let declaration = &declarations[adapter.declaration];
            let at = |detail: String| {
                let snapshot = &table.snapshots[adapter.declaration];
                vec![native_error_at(
                    detail,
                    NativeReason::InvalidConfiguration,
                    &declaration.path,
                    snapshot
                        .span(0..snapshot.text().len())
                        .expect("whole declaration"),
                )]
            };
            if !declaration.declaration.prerequisites.is_empty() {
                return Err(at(format!(
                    "adapter {} declares system prerequisites, and this toolchain has no target evidence to qualify them",
                    adapter.adapter_key
                )));
            }
            let mut operations = Vec::with_capacity(adapter.bridges.len());
            let mut representations = Vec::with_capacity(adapter.bridges.len());
            for bridge in &adapter.bridges {
                let projection = projections
                    .iter()
                    .find(|p| p.adapter == bridge.adapter && p.operation == bridge.operation)
                    .expect("every bridge is projected");
                let authored = declaration
                    .declaration
                    .operations
                    .iter()
                    .find(|operation| operation.key == bridge.key)
                    .expect("bridge from its declaration");
                let (_, representation) = projection
                    .representation
                    .encode()
                    .map_err(|error| at(error.detail))?;
                let contract = self
                    .contract_identity(&adapter.module, &authored.contract_symbol)
                    .ok_or_else(|| {
                        at(format!(
                            "operation {}'s contract_symbol {:?} names no declaration in module {}",
                            authored.key, authored.contract_symbol, adapter.owner.domain
                        ))
                    })?;
                operations.push(Operation {
                    key: bridge.key.clone(),
                    module: adapter.owner.domain.clone(),
                    bridge_binding: bridge.binding.clone(),
                    signature: projection.representation.signature.clone(),
                    representation,
                    effects: Vec::new(),
                    grants: Vec::new(),
                    resource_uses: Vec::new(),
                    callback_policy: authored.callback_policy,
                    limits: authored.limits,
                    contract_metadata: record_digest(&contract).map_err(|d| vec![d])?,
                });
                representations.push(projection.representation.clone());
            }
            let descriptor = Descriptor {
                schema: DESCRIPTOR_SCHEMA.into(),
                version: 1,
                owner: adapter.owner.clone(),
                adapter_key: adapter.adapter_key.clone(),
                profile: declaration.declaration.profile,
                sdk: Sdk {
                    contract: 1,
                    toolchain_digest: paired.clone(),
                    source_digest: sdk_source.clone(),
                },
                source_manifest: source_manifest(declaration).map_err(|d| vec![d])?,
                rust_lock: rust_lock(declaration).map_err(at)?,
                operations,
                native_inputs: native_inputs(declaration).map_err(at)?,
                prerequisites: Vec::new(),
                recipes: declaration
                    .recipes
                    .iter()
                    .filter(|recipe| recipe.recipe.target == target)
                    .map(|recipe| {
                        Ok(DescriptorRecipe {
                            target: target.into(),
                            engines: vec!["native".into(), "reference".into()],
                            rust_toolchain: rust_toolchain.clone(),
                            native_toolchain: native_toolchain.clone(),
                            build_plan: recipe.digest.clone(),
                            output_contract: record_digest(&recipe.recipe.outputs)?,
                        })
                    })
                    .collect::<Result<_, Diagnostic>>()
                    .map_err(|d| vec![d])?,
                license_inventory: declaration
                    .own
                    .get(&declaration.declaration.license_inventory_path)
                    .map(|file| file.digest.clone())
                    .ok_or_else(|| at("the license inventory is not a declared input".into()))?,
            };
            let (_, digest) = descriptor.encode().map_err(|error| at(error.detail))?;
            result.push(AdapterDerivation {
                descriptor,
                digest,
                representations,
                path: declaration.path.clone(),
                root: declaration.root.clone(),
            });
        }
        Ok(result)
    }

    /// The contract symbol's declaration identity and the digest of its
    /// original source text.
    fn contract_identity(
        &self,
        module: &ModuleIdentity,
        symbol: &[String],
    ) -> Option<ContractIdentity> {
        let [name] = symbol else {
            return None;
        };
        let unit = self.modules.get(module)?;
        let syntax = &unit.ast;
        let found = syntax
            .functions
            .iter()
            .find(|f| &f.name == name)
            .map(|f| (SymbolKind::Function, f.span))
            .or_else(|| {
                syntax
                    .records
                    .iter()
                    .find(|r| &r.name == name)
                    .map(|r| (SymbolKind::Record, r.span))
            })
            .or_else(|| {
                syntax
                    .variants
                    .iter()
                    .find(|v| &v.name == name)
                    .map(|v| (SymbolKind::Variant, v.span))
            })?;
        let text = unit.source.slice(found.1).ok()?;
        Some(ContractIdentity {
            schema: "rava.native.contract-symbol",
            version: 1,
            symbol: SymbolKey {
                module: module.clone(),
                kind: found.0,
                name: symbol.to_vec(),
            },
            source: file_digest(text.as_bytes()),
        })
    }
}

/// Design 61: the sorted path/length/digest inventory of the package's
/// declared native inputs, the declaration itself included.
fn source_manifest(declaration: &NativeDeclaration) -> Result<Digest, Diagnostic> {
    let files: Vec<InventoryRow> = declaration
        .own
        .iter()
        .map(|(path, file)| InventoryRow {
            path: path.clone(),
            length: file.length,
            digest: file.digest.clone(),
        })
        .collect();
    record_digest(&SourceManifest {
        schema: "rava.native.source-manifest",
        version: 1,
        files: &files,
    })
}

/// The adapter crate is the one declared rust-source input named Cargo.toml;
/// its Cargo.lock beside it is required.
pub fn adapter_crate(declaration: &NativeDeclaration) -> Result<String, String> {
    let manifests: Vec<&str> = declaration
        .declaration
        .native_inputs
        .iter()
        .filter(|input| input.kind == NativeInputKind::RustSource)
        .filter_map(|input| match &input.location {
            InputLocation::Own { path } if path.rsplit('/').next() == Some("Cargo.toml") => {
                Some(path.as_str())
            }
            _ => None,
        })
        .collect();
    match manifests.as_slice() {
        [manifest] => Ok(manifest
            .strip_suffix("Cargo.toml")
            .unwrap_or_default()
            .trim_end_matches('/')
            .to_string()),
        [] => Err(
            "a value-v1 adapter needs one rust-source input named Cargo.toml for its adapter crate"
                .into(),
        ),
        _ => Err("an adapter declares exactly one adapter crate Cargo.toml".into()),
    }
}

fn rust_lock(declaration: &NativeDeclaration) -> Result<Digest, String> {
    let directory = adapter_crate(declaration)?;
    let lock = if directory.is_empty() {
        "Cargo.lock".to_string()
    } else {
        format!("{directory}/Cargo.lock")
    };
    declaration
        .own
        .get(&lock)
        .map(|file| file.digest.clone())
        .ok_or_else(|| format!("the adapter crate's {lock} is not a declared native input"))
}

fn native_inputs(declaration: &NativeDeclaration) -> Result<Vec<NativeInput>, String> {
    let mut inputs = declaration
        .declaration
        .native_inputs
        .iter()
        .map(|input| {
            let identity = match &input.location {
                InputLocation::Own { path } => declaration.own.get(path),
                InputLocation::Dependency { alias, path } => {
                    declaration.dependencies.get(&(alias.clone(), path.clone()))
                }
            }
            .ok_or_else(|| format!("native input {} is not a declared input", input.key))?;
            Ok(NativeInput {
                key: input.key.clone(),
                kind: input.kind,
                digest: identity.digest.clone(),
                dependency_keys: input.dependency_keys.clone(),
                target: input.target.clone(),
                license_record: input.license_record.clone(),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    inputs.sort_by(|left, right| left.key.cmp(&right.key));
    Ok(inputs)
}
