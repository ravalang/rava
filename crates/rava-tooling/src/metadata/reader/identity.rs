//! Admit the complete module inventory before decoding public identity keys.
use super::{Memory, retention};
use super::{ReadError, Result, array, digest, object, text};
#[cfg(test)]
use crate::metadata::{MAX_EXPORT_BYTES, admission, canonical_json};
#[cfg(test)]
use rava_source::identity::SymbolKey;
use rava_source::{
    identity::{IdentityError, IdentityWireContext, ModuleIdentity},
    package_identity::{CheckedInstanceGraph, Digest, ModuleId, ModuleOwner},
};
use serde_json::Value;
use std::mem::size_of;

const MAX_IDENTITY_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

pub(super) struct Context {
    resolved: bool,
    graph: Option<CheckedInstanceGraph>,
}
impl Context {
    #[cfg(test)]
    pub(super) fn admit(inputs: &Value, version: usize) -> Result<Self> {
        Self::admit_with_memory(inputs, version, &mut Memory::legacy_optional(None))
    }
    pub(super) fn admit_with_memory(
        inputs: &Value,
        version: usize,
        memory: &mut Memory,
    ) -> Result<Self> {
        let resolved = match (version, inputs["identity_profile"].as_str()) {
            (1, None) | (3, Some("project-v1")) => false,
            (3, Some("resolved-v2")) => true,
            _ => return Err(ReadError::Version),
        };
        if !resolved && !inputs["package_graph"].is_null() {
            return Err(ReadError::Version);
        }
        let graph = if resolved && !inputs["package_graph"].is_null() {
            let rows = array(&inputs["modules"], 320)?;
            // At most 256 nonstandard modules. Preflight every owned domain and
            // digest before constructing the independently supplied inventory.
            let mut count = 0usize;
            let mut owned = size_of::<Vec<ModuleId>>();
            for row in rows {
                object(row, &["module", "source_digest", "interface_digest"])?;
                let module = &row["module"];
                match text(&module["origin"])? {
                    "project" | "local" | "published" => {
                        object(module, &["domain", "instance", "origin"])?;
                        let domain = text(&module["domain"])?;
                        if domain.len() > 1024 {
                            return Err(ReadError::Limit);
                        }
                        digest(&module["instance"])?;
                        count += 1;
                        owned = owned
                            .checked_add(size_of::<ModuleId>() + domain.len() + 64)
                            .ok_or(ReadError::Limit)?;
                    }
                    "standard" => {
                        object(module, &["bundle_digest", "domain", "origin"])?;
                        digest(&module["bundle_digest"])?;
                    }
                    _ => return Err(ReadError::Reference),
                }
            }
            if count > 256 {
                return Err(ReadError::Limit);
            }
            retention::reserve(memory, owned)?;
            let mut modules = Vec::new();
            modules
                .try_reserve_exact(count)
                .map_err(|_| ReadError::Limit)?;
            retention::reserve(
                memory,
                modules.capacity().saturating_sub(count) * size_of::<ModuleId>(),
            )?;
            for row in rows {
                let value = &row["module"];
                let origin = text(&value["origin"])?;
                if origin == "standard" {
                    continue;
                }
                let instance = Digest::try_from(copied(digest(&value["instance"])?)?)
                    .map_err(|_| ReadError::Reference)?;
                let owner = if origin == "published" {
                    ModuleOwner::Published { instance }
                } else {
                    ModuleOwner::Local { instance }
                };
                modules.push(ModuleId {
                    owner,
                    domain: copied(text(&value["domain"])?)?,
                });
            }
            modules.sort_unstable_by(|a, b| parts(a).cmp(&parts(b)));
            let bytes = retention::encoded(&inputs["package_graph"], memory)?;
            // Module ownership transfers to the graph reader, whose own ledger
            // includes these allocations throughout graph admission.
            memory.release(owned);
            let graph = CheckedInstanceGraph::read_wire(
                &bytes,
                modules,
                memory.remaining().min(MAX_IDENTITY_BYTES),
            )
            .map_err(|error| {
                if error.is_limit() {
                    ReadError::Limit
                } else {
                    ReadError::Reference
                }
            })?;
            retention::reserve(memory, graph.metadata_bytes())?;
            let encoded_storage = bytes.capacity();
            drop(bytes);
            memory.release(encoded_storage);
            Some(graph)
        } else {
            None
        };
        let result = Self { resolved, graph };
        // This second walk checks root role, module membership and the explicit
        // null-graph standalone case through the shared wire adapter.
        let context = result.wire()?;
        let mut standard = 0;
        for row in array(&inputs["modules"], 320)? {
            retention::temporary(memory, |memory| {
                let module = retention::module(&result, &row["module"], memory)?;
                if matches!(module, ModuleIdentity::Standard { .. }) {
                    standard += 1;
                }
                context.check_module(&module).map_err(failure)
            })?;
        }
        if standard > 64 {
            return Err(ReadError::Limit);
        }
        if let Some(graph) = &result.graph
            && inputs["language_profile"].as_str()
                != Some(graph.semantic_context().language_profile.as_str())
        {
            return Err(ReadError::Reference);
        }
        Ok(result)
    }
    pub(super) fn wire(&self) -> Result<IdentityWireContext<'_>> {
        if self.resolved {
            IdentityWireContext::resolved_v2(self.graph.as_ref()).map_err(failure)
        } else {
            Ok(IdentityWireContext::project_v1())
        }
    }
    #[cfg(test)]
    fn allowance(&self, encoded: usize) -> Result<usize> {
        MAX_IDENTITY_BYTES
            .checked_sub(encoded)
            .and_then(|available| {
                available.checked_sub(
                    self.graph
                        .as_ref()
                        .map_or(0, CheckedInstanceGraph::metadata_bytes),
                )
            })
            .ok_or(ReadError::Limit)
    }
    #[cfg(test)]
    pub(super) fn key(&self, value: &Value) -> Result<SymbolKey> {
        let length =
            admission::encoded_len(value, MAX_EXPORT_BYTES).map_err(|_| ReadError::Limit)?;
        let allowance = self.allowance(length)?;
        let bytes = canonical_json(value, length).map_err(|_| ReadError::Limit)?;
        self.wire()?.decode_key(&bytes, allowance).map_err(failure)
    }
    #[cfg(test)]
    pub(super) fn module(&self, value: &Value) -> Result<ModuleIdentity> {
        let length =
            admission::encoded_len(value, MAX_EXPORT_BYTES).map_err(|_| ReadError::Limit)?;
        let allowance = self.allowance(length)?;
        let bytes = canonical_json(value, length).map_err(|_| ReadError::Limit)?;
        self.wire()?
            .decode_module(&bytes, allowance)
            .map_err(failure)
    }
}
fn copied(value: &str) -> Result<String> {
    let mut result = String::new();
    result
        .try_reserve_exact(value.len())
        .map_err(|_| ReadError::Limit)?;
    result.push_str(value);
    Ok(result)
}
pub(super) fn failure(error: IdentityError) -> ReadError {
    match error {
        IdentityError::Limit => ReadError::Limit,
        _ => ReadError::Reference,
    }
}

fn parts(module: &ModuleId) -> (&str, &str, &str) {
    match &module.owner {
        ModuleOwner::Local { instance } => (module.domain.as_str(), instance.as_str(), "local"),
        ModuleOwner::Published { instance } => {
            (module.domain.as_str(), instance.as_str(), "published")
        }
        ModuleOwner::Standard { .. } => unreachable!("nonstandard inventory"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const ROOT: &[u8] =
        include_bytes!("../../../../../fixtures/package-metadata/parent-instance.json");
    const LEAF: &[u8] =
        include_bytes!("../../../../../fixtures/package-metadata/leaf-instance.json");
    fn inputs() -> Value {
        let root = rava_compiler::metadata::digest(ROOT);
        let leaf = rava_compiler::metadata::digest(LEAF);
        let mut entries = Vec::new();
        for (bytes, digest) in [(ROOT, &root), (LEAF, &leaf)] {
            let mut value = serde_json::from_slice::<Value>(bytes).unwrap()["value"].clone();
            value["digest"] = json!(digest);
            entries.push(value);
        }
        entries.sort_by(|a, b| a["digest"].as_str().cmp(&b["digest"].as_str()));
        json!({
            "identity_profile":"resolved-v2",
            "package_graph":{"root":root,"instances":entries},
            "language_profile":entries[0]["semantic_context"]["language_profile"],
            "modules":[
                {"module":{"origin":"project","instance":root,"domain":"Application"},"source_digest":"a".repeat(64),"interface_digest":"b".repeat(64)},
                {"module":{"origin":"local","instance":leaf,"domain":"Values"},"source_digest":"a".repeat(64),"interface_digest":"b".repeat(64)}
            ]
        })
    }
    fn key(module: &Value) -> Value {
        json!({"kind":"function","name":["answer"],"module":module})
    }
    #[test]
    fn full_graph_precedes_root_and_dependency_identity_decoding() {
        let inputs = inputs();
        let context = Context::admit(&inputs, 3).unwrap();
        let root = context.module(&inputs["modules"][0]["module"]).unwrap();
        assert!(
            matches!(root, ModuleIdentity::Local { instance, domain } if instance.as_str() == inputs["package_graph"]["root"].as_str().unwrap() && domain == "Application")
        );
        let child = context.key(&key(&inputs["modules"][1]["module"])).unwrap();
        assert!(matches!(child.module, ModuleIdentity::Local { domain, .. } if domain == "Values"));
        let mut missing = key(&inputs["modules"][1]["module"]);
        missing["module"]["domain"] = "Missing".into();
        assert!(context.key(&missing).is_err());
    }
    #[test]
    fn rejects_role_kind_digest_profile_and_duplicate_module_substitutions() {
        let original = inputs();
        for mutation in 0..8 {
            let mut value = original.clone();
            match mutation {
                0 => value["modules"][0]["module"]["origin"] = "local".into(),
                1 => value["modules"][1]["module"]["origin"] = "project".into(),
                2 => value["modules"][1]["module"]["origin"] = "published".into(),
                3 => value["package_graph"]["root"] = "0".repeat(64).into(),
                4 => {
                    value["package_graph"]["instances"][0]["local_content_digest"] =
                        "0".repeat(64).into()
                }
                5 => value["identity_profile"] = "project-v1".into(),
                6 => value["language_profile"] = "different".into(),
                _ => {
                    let duplicate = value["modules"][0].clone();
                    value["modules"].as_array_mut().unwrap().push(duplicate);
                }
            }
            assert!(Context::admit(&value, 3).is_err(), "mutation {mutation}");
        }
        assert!(Context::admit(&original, 1).is_err());
    }
    #[test]
    fn graph_null_and_legacy_profiles_have_explicit_owner_sets() {
        let standalone = json!({"origin":"standalone","domain":"Application"});
        let mut input = json!({"identity_profile":"resolved-v2","package_graph":null,"modules":[{"module":standalone}]});
        let context = Context::admit(&input, 3).unwrap();
        assert_eq!(
            context.module(&standalone).unwrap(),
            ModuleIdentity::Standalone {
                domain: Some("Application".into())
            }
        );
        input["modules"][0]["module"] = inputs()["modules"][0]["module"].clone();
        assert!(Context::admit(&input, 3).is_err());
        input["identity_profile"] = "project-v1".into();
        input["modules"][0]["module"] = json!({"origin":"project","domain":"Application"});
        let context = Context::admit(&input, 3).unwrap();
        assert_eq!(
            context.module(&input["modules"][0]["module"]).unwrap(),
            ModuleIdentity::Project {
                domain: "Application".into()
            }
        );
        assert!(context.module(&inputs()["modules"][0]["module"]).is_err());
        let bytes = canonical_json(&key(&standalone), MAX_EXPORT_BYTES).unwrap();
        assert_eq!(
            context
                .wire()
                .unwrap()
                .encode_key(&context.key(&key(&standalone)).unwrap(), MAX_EXPORT_BYTES)
                .unwrap(),
            bytes
        );
    }
    #[test]
    fn graph_reader_preserves_limit_classification_at_shared_headroom_boundary() {
        let input = inputs();
        let mut low = 0;
        let mut high = crate::metadata::retention::MAXIMUM;
        while low < high {
            let middle = low + (high - low) / 2;
            let mut memory =
                Memory::new_optional(crate::metadata::retention::MAXIMUM - middle, None).unwrap();
            match Context::admit_with_memory(&input, 3, &mut memory) {
                Ok(_) => high = middle,
                Err(ReadError::Limit) => low = middle + 1,
                Err(error) => panic!("valid graph headroom failed as {error:?}"),
            }
        }
        let mut exact =
            Memory::new_optional(crate::metadata::retention::MAXIMUM - low, None).unwrap();
        Context::admit_with_memory(&input, 3, &mut exact).unwrap();
        let mut short =
            Memory::new_optional(crate::metadata::retention::MAXIMUM - low + 1, None).unwrap();
        assert!(matches!(
            Context::admit_with_memory(&input, 3, &mut short),
            Err(ReadError::Limit)
        ));
    }
    #[test]
    fn module_inventory_bounds_precede_owned_domain_copies() {
        let mut input = inputs();
        input["modules"][0]["module"]["domain"] = "A".repeat(1025).into();
        assert!(matches!(Context::admit(&input, 3), Err(ReadError::Limit)));
    }
}
