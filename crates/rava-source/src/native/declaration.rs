//! Design 61 section 2: the authored native declaration a package stores.
//! WP05c reads its inputs, prerequisites and recipe references; deriving the
//! checked Descriptor from the declaration and wrapper source is WP05d's.
use super::*;
use crate::package_identity::Alias;
use std::collections::{BTreeMap, BTreeSet};

pub const DECLARATION_SCHEMA: &str = "rava.native.declaration";
pub const MAX_DECLARATION_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_OPERATIONS: usize = 1024;
pub const MAX_NATIVE_INPUTS: usize = 4096;
pub const MAX_PREREQUISITES: usize = 256;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub schema: String,
    pub version: u64,
    pub adapter_key: String,
    pub profile: AdapterProfile,
    pub sdk_contract: u64,
    pub owner_module: String,
    pub operations: Vec<AuthoredOperation>,
    pub native_inputs: Vec<AuthoredInput>,
    pub prerequisites: Vec<PrerequisiteRequirement>,
    pub recipe_paths: Vec<String>,
    pub license_inventory_path: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AdapterProfile {
    #[serde(rename = "value-v1")]
    ValueV1,
    #[serde(rename = "domain-v1")]
    DomainV1,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredOperation {
    pub key: String,
    pub bridge_binding: String,
    pub signature: AuthoredSignature,
    pub effects: Vec<String>,
    pub grants: Vec<AuthoredGrantUse>,
    pub resource_uses: Vec<AuthoredResourceUse>,
    pub callback_policy: CallbackPolicy,
    pub limits: OperationLimits,
    pub contract_symbol: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredSignature {
    pub parameters: Vec<AuthoredParameter>,
    pub result: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredParameter {
    pub label: String,
    #[serde(rename = "type")]
    pub source_type: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredGrantUse {
    pub parameter: u64,
    pub nominal_kind: String,
    pub host_operation: String,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredResourceUse {
    pub parameter: u64,
    pub nominal_kind: String,
    #[serde(rename = "use")]
    pub resource_use: ResourceUseKind,
    pub host_operation: String,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResourceUseKind {
    BorrowForCall,
    Consume,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CallbackPolicy {
    None,
    ScopedPure,
}

/// Design 61 `Limits` of one operation; zero permits no such work.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationLimits {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub scratch_bytes: u64,
    pub foreign_bytes: u64,
    pub value_nodes: u64,
    pub value_depth: u64,
    pub work_units: u64,
    pub callback_calls: u64,
    pub callback_depth: u64,
    pub checkpoint_work_gap: u64,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NativeInputKind {
    RustSource,
    NativeSource,
    StaticPayload,
    Data,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputLocation {
    Own { path: String },
    Dependency { alias: String, path: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthoredInput {
    pub key: String,
    pub kind: NativeInputKind,
    pub location: InputLocation,
    pub dependency_keys: Vec<String>,
    #[serde(deserialize_with = "present")]
    pub target: Option<String>,
    pub license_record: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PrerequisiteKind {
    SystemLibrary,
    Framework,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Detection {
    DeclaredSystemImage,
    VersionSymbol,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrerequisiteRequirement {
    pub key: String,
    pub target: String,
    pub kind: PrerequisiteKind,
    pub linkage_name: String,
    pub abi: String,
    pub qualified_versions: Vec<String>,
    pub detection: Detection,
}

impl Declaration {
    pub fn read(bytes: &[u8]) -> Result<(Self, crate::package_identity::Digest), NativeError> {
        let (declaration, digest): (Self, _) =
            read_record(bytes, MAX_DECLARATION_BYTES, DECLARATION_SCHEMA)?;
        declaration.check()?;
        Ok((declaration, digest))
    }

    /// The rules WP05c needs to build: keys, counts, paths and the input graph.
    pub fn check(&self) -> Result<(), NativeError> {
        check(record_key(&self.adapter_key), || {
            "adapter_key is invalid".into()
        })?;
        check(self.sdk_contract == 1, || {
            "this toolchain supports SDK contract 1".into()
        })?;
        check(
            !self.owner_module.is_empty() && public_text(&self.owner_module),
            || "owner_module is invalid".into(),
        )?;
        check(self.operations.len() <= MAX_OPERATIONS, || {
            format!("a declaration has at most {MAX_OPERATIONS} operations")
        })?;
        let mut keys = BTreeSet::new();
        for operation in &self.operations {
            check(
                record_key(&operation.key) && keys.insert(operation.key.as_str()),
                || format!("operation key {:?} is invalid or repeated", operation.key),
            )?;
        }
        check(self.native_inputs.len() <= MAX_NATIVE_INPUTS, || {
            format!("a declaration has at most {MAX_NATIVE_INPUTS} native inputs")
        })?;
        let mut inputs: BTreeMap<&str, &AuthoredInput> = BTreeMap::new();
        for input in &self.native_inputs {
            check(
                record_key(&input.key) && inputs.insert(&input.key, input).is_none(),
                || format!("native input key {:?} is invalid or repeated", input.key),
            )?;
            match &input.location {
                InputLocation::Own { path } => check(relative_path(path), || {
                    format!("native input {:?} path is not contained", input.key)
                })?,
                InputLocation::Dependency { alias, path } => {
                    check(Alias::parse(alias).is_ok() && relative_path(path), || {
                        format!(
                            "native input {:?} dependency location is invalid",
                            input.key
                        )
                    })?
                }
            }
            check(sorted_unique(&input.dependency_keys), || {
                format!(
                    "native input {:?} dependency_keys must be sorted and unique",
                    input.key
                )
            })?;
        }
        for input in &self.native_inputs {
            for key in &input.dependency_keys {
                check(
                    inputs.contains_key(key.as_str()) && key != &input.key,
                    || {
                        format!(
                            "native input {:?} depends on unknown input {key:?}",
                            input.key
                        )
                    },
                )?;
            }
        }
        check(acyclic(&inputs), || {
            "native inputs depend on each other in a cycle".into()
        })?;
        check(self.prerequisites.len() <= MAX_PREREQUISITES, || {
            format!("a declaration has at most {MAX_PREREQUISITES} prerequisites")
        })?;
        let mut prerequisites = BTreeSet::new();
        for prerequisite in &self.prerequisites {
            check(
                record_key(&prerequisite.key) && prerequisites.insert(prerequisite.key.as_str()),
                || {
                    format!(
                        "prerequisite key {:?} is invalid or repeated",
                        prerequisite.key
                    )
                },
            )?;
        }
        // A pure-Rust adapter declares no recipes: its crate builds in the
        // composition (Design 111, implementation notes).
        check(sorted_unique(&self.recipe_paths), || {
            "recipe_paths must be sorted and unique".into()
        })?;
        check(
            self.recipe_paths.iter().all(|path| relative_path(path)),
            || "recipe paths must be contained relative paths".into(),
        )?;
        check(relative_path(&self.license_inventory_path), || {
            "license_inventory_path must be a contained relative path".into()
        })
    }
}

fn acyclic(inputs: &BTreeMap<&str, &AuthoredInput>) -> bool {
    fn visit<'a>(
        key: &'a str,
        inputs: &BTreeMap<&str, &'a AuthoredInput>,
        state: &mut BTreeMap<&'a str, bool>,
    ) -> bool {
        match state.get(key) {
            Some(true) => return true,
            Some(false) => return false,
            None => {}
        }
        state.insert(key, false);
        for next in &inputs[key].dependency_keys {
            if !visit(next, inputs, state) {
                return false;
            }
        }
        state.insert(key, true);
        true
    }
    let mut state = BTreeMap::new();
    inputs.keys().all(|key| visit(key, inputs, &mut state))
}
