//! The original lock contract with admitted JSON projection and streaming hashes.
use super::{
    admission::{Budget, MAXIMUM},
    *,
};
use serde::Serialize;
use sha2::Sha256;
use std::io::{self, Write};
use std::mem::size_of;

struct Hasher(Sha256);
impl Write for Hasher {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn json_hash(value: &impl Serialize) -> String {
    let mut writer = Hasher(Sha256::new());
    serde_json::to_writer(&mut writer, value).expect("admitted legacy serialization");
    format!("{:x}", writer.0.finalize())
}
fn display_hash(value: &impl std::fmt::Display) -> String {
    struct DisplayHash(Sha256);
    impl std::fmt::Write for DisplayHash {
        fn write_str(&mut self, value: &str) -> std::fmt::Result {
            self.0.update(value.as_bytes());
            Ok(())
        }
    }
    let mut writer = DisplayHash(Sha256::new());
    std::fmt::write(&mut writer, format_args!("{value}")).expect("admitted manifest display");
    format!("{:x}", writer.0.finalize())
}
#[derive(Serialize)]
struct Identity<'a> {
    source: &'a str,
    interface: &'a str,
    imports: &'a BTreeMap<&'a str, &'a str>,
    inputs: &'a BTreeMap<&'a str, &'a String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    standard_bundle: Option<&'a str>,
}
#[derive(Serialize)]
struct Module<'a> {
    path: &'a str,
    source_hash: &'a str,
    interface_hash: &'a str,
    dependency_hash: &'a str,
    imports: &'a BTreeMap<&'a str, &'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: Option<&'static str>,
}

impl Package {
    pub(crate) fn legacy_lock_data_with_retained(
        &self,
        program: &rava_core::VerifiedProgram,
        extra: usize,
    ) -> Result<(Value, usize), Diagnostic> {
        self.manifest.require_project_graph(&self.manifest_source)?;
        let at = self.manifest_source.span(0..0).expect("original manifest");
        let retained = self.metadata_bytes().saturating_add(extra).saturating_add(
            program.concepts().map_or(0, |value| {
                value.ownership().metadata_bytes() + 2 * size_of::<usize>()
            }),
        );
        let mut budget = Budget::package(MAXIMUM, at, "legacy lock metadata bytes");
        budget.reserve(retained)?;
        // Static lock/profile fields and the serializer's bounded nested frames.
        let controls = 129
            * (4 * size_of::<&Value>()
                + size_of::<[usize; 8]>()
                + size_of::<serde_json::Serializer<Hasher>>())
            + 2 * 768
            + 40 * 192
            + 2048;
        budget.reserve(controls)?;
        let interfaces = self.interfaces_with_metadata_limit(program, budget.remaining())?;
        for (owner, value) in &interfaces {
            budget
                .reserve(budget.measure(owner)?.storage + budget.measure(value)?.storage + 192)?;
        }
        budget.reserve(2 * 768 + self.order.len() * (4 * 192 + 4 * size_of::<String>()))?;
        let mut modules = BTreeMap::<&str, Value>::new();
        let mut dependencies = BTreeMap::<String, String>::new();
        for owner in &self.order {
            let unit = &self.modules[owner];
            let domain = unit.domain.as_str();
            let before = budget.used();
            // Three hashes plus their encoder controls, map nodes and borrowed
            // import/input entries are live through the identity projection.
            budget.reserve(
                512 + 2 * 768 + unit.ast.imports.len() * (4 * 192 + 4 * size_of::<usize>()),
            )?;
            let source = hash(unit.source.text().as_bytes());
            let interface = json_hash(&interfaces[owner]);
            let imports = unit
                .ast
                .imports
                .iter()
                .map(|row| (row.alias.as_str(), row.domain.as_str()))
                .collect();
            let inputs = unit
                .ast
                .imports
                .iter()
                .map(|row| (row.domain.as_str(), &dependencies[&row.domain]))
                .collect();
            let identity = budget.value(&Identity {
                source: &source,
                interface: &interface,
                imports: &imports,
                inputs: &inputs,
                standard_bundle: match &unit.origin {
                    ModuleOrigin::Standard { bundle_digest, .. } => Some(bundle_digest),
                    _ => None,
                },
            })?;
            let dependency = json_hash(&identity);
            drop(identity);
            drop(inputs);
            let projected = budget.value(&Module {
                path: &unit.path,
                source_hash: &source,
                interface_hash: &interface,
                dependency_hash: &dependency,
                imports: &imports,
                origin: (!unit.is_project()).then_some("standard"),
            })?;
            let owned = budget.measure(&projected)?.storage + domain.len() + 64;
            budget.reserve(owned)?;
            modules.insert(domain, projected);
            dependencies.insert(domain.to_owned(), dependency);
            budget.release(budget.used() - before - owned);
        }
        let adapters = self.manifest.data.get("adapters");
        let adapters = budget.value(&adapters)?;
        let profiles = json!({"unicode":"16.0.0","markdown":"commonmark-0.31.2-safe","json":"rfc8259-rava-exact-1","html":"rava-safe-0.1-m06-02","jsx":"rava-safe-0.1-m06-02","entities":"web_atoms-0.2.6","markdown_parser":"pulldown-cmark-0.13.4","markdown_serializer":"pulldown-cmark-to-cmark-22.0.0","url":"url-2.5.8","time_data":"jiff-tzdb-0.1.8/2026c","concepts":"rava.concepts/1"});
        #[derive(Serialize)]
        struct Lock<'a> {
            lock_version: u8,
            language: &'static str,
            compiler_profile: &'static str,
            manifest_hash: String,
            profiles: &'a Value,
            adapters: &'a Value,
            modules: &'a BTreeMap<&'a str, Value>,
            graph_hash: String,
        }
        let standard = !self.manifest.standard.is_empty();
        let mut output = budget.value(&Lock {
            lock_version: if standard { 2 } else { 1 },
            language: self.manifest.language().language(),
            compiler_profile: "M06-04-tasks",
            manifest_hash: display_hash(&self.manifest.data),
            profiles: &profiles,
            adapters: &adapters,
            modules: &modules,
            graph_hash: json_hash(&dependencies),
        })?;
        if standard {
            #[derive(Serialize)]
            struct Standard<'a> {
                bundle_digest: &'static str,
                unicode_profile: &'static str,
                bridge_digest: &'static str,
                selected: &'a [String],
            }
            let value = budget.value(&Standard {
                bundle_digest: rava_stdlib::BUNDLE_DIGEST,
                unicode_profile: rava_stdlib::UNICODE_VERSION,
                bridge_digest: rava_stdlib::BRIDGE_DIGEST,
                selected: &self.manifest.standard,
            })?;
            output["standard"] = value;
        }
        if !self.manifest.adapter_identities.is_empty() {
            output["adapter_identities"] = budget.value(&self.manifest.adapter_identities)?;
        }
        let retained_output = budget.measure(&output)?.storage;
        Ok((output, retained_output))
    }
}
