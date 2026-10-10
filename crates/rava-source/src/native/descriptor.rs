//! Design 61 section 2: the derived adapter Descriptor. The compiler derives
//! it from an authored Declaration and the checked wrapper source; admission
//! and build records refer to its digest. It never feeds back into the
//! package's own content identity.
use super::*;
use crate::package_identity::{Digest, ModuleId, NominalId};
use std::collections::BTreeSet;

pub const DESCRIPTOR_SCHEMA: &str = "rava.native.adapter";
pub const MAX_DESCRIPTOR_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_VALUE_DEPTH: u64 = 256;
pub const MAX_CALLBACK_DEPTH: u64 = 64;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TypeKey {
    Declared {
        nominal: NominalId,
    },
    Core {
        catalog_digest: Digest,
        name: String,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClosedType {
    Value {
        declaration: TypeKey,
        arguments: Vec<ClosedType>,
    },
    Callback {
        parameters: Vec<LabelledType>,
        result: Box<ClosedType>,
        effects: Vec<String>,
    },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelledType {
    pub label: String,
    #[serde(rename = "type")]
    pub value_type: ClosedType,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub parameters: Vec<LabelledType>,
    pub result: ClosedType,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantUse {
    pub parameter: u64,
    pub nominal_kind: TypeKey,
    pub host_operation: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceUse {
    pub parameter: u64,
    pub nominal_kind: TypeKey,
    #[serde(rename = "use")]
    pub resource_use: ResourceUseKind,
    pub host_operation: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub key: String,
    pub module: String,
    pub bridge_binding: String,
    pub signature: Signature,
    pub representation: Digest,
    pub effects: Vec<String>,
    pub grants: Vec<GrantUse>,
    pub resource_uses: Vec<ResourceUse>,
    pub callback_policy: CallbackPolicy,
    pub limits: OperationLimits,
    pub contract_metadata: Digest,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeInput {
    pub key: String,
    pub kind: NativeInputKind,
    pub digest: Digest,
    pub dependency_keys: Vec<String>,
    #[serde(deserialize_with = "present")]
    pub target: Option<String>,
    pub license_record: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prerequisite {
    pub key: String,
    pub target: String,
    pub kind: PrerequisiteKind,
    pub linkage_name: String,
    pub abi: String,
    pub qualified_versions: Vec<String>,
    pub detection: Detection,
    pub qualification: Digest,
}

/// Design 61's descriptor recipe row. `build_plan` is the authored recipe's
/// digest (Design 65 section 5).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DescriptorRecipe {
    pub target: String,
    pub engines: Vec<String>,
    pub rust_toolchain: Digest,
    pub native_toolchain: Digest,
    pub build_plan: Digest,
    pub output_contract: Digest,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sdk {
    pub contract: u64,
    pub toolchain_digest: Digest,
    pub source_digest: Digest,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Descriptor {
    pub schema: String,
    pub version: u64,
    pub owner: ModuleId,
    pub adapter_key: String,
    pub profile: AdapterProfile,
    pub sdk: Sdk,
    pub source_manifest: Digest,
    pub rust_lock: Digest,
    pub operations: Vec<Operation>,
    pub native_inputs: Vec<NativeInput>,
    pub prerequisites: Vec<Prerequisite>,
    pub recipes: Vec<DescriptorRecipe>,
    pub license_inventory: Digest,
}

impl OperationLimits {
    /// Design 61: zero permits no such work; callback-free operations have
    /// zero callback counts; nonzero work needs a checkpoint gap no larger
    /// than the work allowance; depths stay within their ceilings.
    pub fn check(&self, policy: CallbackPolicy) -> Result<(), NativeError> {
        check(self.value_depth <= MAX_VALUE_DEPTH, || {
            "value_depth is at most 256".into()
        })?;
        check(self.callback_depth <= MAX_CALLBACK_DEPTH, || {
            "callback_depth is at most 64".into()
        })?;
        if policy == CallbackPolicy::None {
            check(self.callback_calls == 0 && self.callback_depth == 0, || {
                "a callback-free operation has zero callback calls and depth".into()
            })?;
        }
        if self.work_units > 0 {
            check(
                self.checkpoint_work_gap > 0 && self.checkpoint_work_gap <= self.work_units,
                || "nonzero work needs a checkpoint gap no larger than work_units".into(),
            )?;
        }
        Ok(())
    }
}

impl Descriptor {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (descriptor, digest): (Self, Digest) =
            read_record(bytes, MAX_DESCRIPTOR_BYTES, DESCRIPTOR_SCHEMA)?;
        descriptor.check()?;
        Ok((descriptor, digest))
    }

    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        self.check()?;
        encode_with_digest(self, MAX_DESCRIPTOR_BYTES)
    }

    /// Design 61's descriptor rules, with the value-v1 restrictions.
    pub fn check(&self) -> Result<(), NativeError> {
        check(record_key(&self.adapter_key), || {
            "adapter_key is invalid".into()
        })?;
        check(self.sdk.contract == 1, || {
            "this toolchain supports SDK contract 1".into()
        })?;
        check(self.operations.len() <= MAX_OPERATIONS, || {
            "a descriptor has at most 1,024 operations".into()
        })?;
        check(self.native_inputs.len() <= MAX_NATIVE_INPUTS, || {
            "a descriptor has at most 4,096 inputs".into()
        })?;
        check(self.prerequisites.len() <= MAX_PREREQUISITES, || {
            "a descriptor has at most 256 prerequisites".into()
        })?;
        let keys: Vec<&str> = self
            .operations
            .iter()
            .map(|operation| operation.key.as_str())
            .collect();
        check(sorted_unique(&keys), || {
            "operations must be sorted by key and unique".into()
        })?;
        let mut bindings = BTreeSet::new();
        for operation in &self.operations {
            check(record_key(&operation.key), || {
                format!("operation key {:?} is invalid", operation.key)
            })?;
            check(operation.module == self.owner.domain, || {
                format!(
                    "operation {} belongs to another module than its owner",
                    operation.key
                )
            })?;
            check(bindings.insert(operation.bridge_binding.as_str()), || {
                format!("bridge binding {} is used twice", operation.bridge_binding)
            })?;
            operation.limits.check(operation.callback_policy)?;
            if self.profile == AdapterProfile::ValueV1 {
                check(
                    operation.effects.is_empty()
                        && operation.grants.is_empty()
                        && operation.resource_uses.is_empty(),
                    || {
                        format!(
                            "value-v1 operation {} has effects, grants or resources",
                            operation.key
                        )
                    },
                )?;
                for parameter in &operation.signature.parameters {
                    check_value_v1(&parameter.value_type, operation.callback_policy)?;
                }
                check_value_v1(&operation.signature.result, CallbackPolicy::None)?;
            }
        }
        let inputs: Vec<&str> = self
            .native_inputs
            .iter()
            .map(|input| input.key.as_str())
            .collect();
        check(sorted_unique(&inputs), || {
            "native inputs must be sorted by key and unique".into()
        })?;
        for recipe in &self.recipes {
            check(recipe.engines == ["native", "reference"], || {
                "a recipe serves both engines".into()
            })?;
        }
        Ok(())
    }
}

/// value-v1: callbacks only where the operation allows scoped-pure ones, never
/// nested in results, and with no effects.
fn check_value_v1(value: &ClosedType, policy: CallbackPolicy) -> Result<(), NativeError> {
    match value {
        ClosedType::Value { arguments, .. } => {
            for argument in arguments {
                check_value_v1(argument, CallbackPolicy::None)?;
            }
            Ok(())
        }
        ClosedType::Callback {
            parameters,
            result,
            effects,
        } => {
            check(policy == CallbackPolicy::ScopedPure, || {
                "a value-v1 callback needs callback_policy scoped-pure and may only be a parameter"
                    .into()
            })?;
            check(effects.is_empty(), || "value-v1 callbacks are pure".into())?;
            for parameter in parameters {
                check_value_v1(&parameter.value_type, CallbackPolicy::None)?;
            }
            check_value_v1(result, CallbackPolicy::None)
        }
    }
}
