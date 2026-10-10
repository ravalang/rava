//! Borrow canonical owners and physical routes from the checked compiler input.
use super::*;
use rava_compiler::package::local::{PhysicalSourceId, SourceRole};
use std::mem::size_of;

const MAX_OWNERSHIP_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;

/// Preserve the interface's existing compact-JSON digest without retaining a
/// second serialized copy beside its admitted Value tree.
pub(super) fn json_hash(
    value: &(impl serde::Serialize + ?Sized),
) -> Result<String, WorkspaceError> {
    use sha2::{Digest, Sha256};
    use std::io::{self, Write};
    struct Writer {
        digest: Sha256,
        bytes: usize,
    }
    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.bytes = self.bytes.saturating_add(bytes.len());
            if self.bytes > MAX_OWNERSHIP_BYTES {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            self.digest.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer {
        digest: Sha256::new(),
        bytes: 0,
    };
    serde_json::to_writer(&mut writer, value).map_err(|_| {
        WorkspaceError::limit(
            "editor identity serialization",
            MAX_OWNERSHIP_BYTES,
            writer.bytes,
        )
    })?;
    Ok(format!("{:x}", writer.digest.finalize()))
}

pub(super) fn physical_analysis_key(
    base: &str,
    scope_revision: u64,
    documents: &BTreeMap<String, Document>,
) -> Result<String, WorkspaceError> {
    use serde::ser::SerializeSeq;
    struct Originals<'a>(&'a BTreeMap<String, Document>);
    impl serde::Serialize for Originals<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut rows = serializer.serialize_seq(Some(self.0.len()))?;
            for (uri, document) in self.0 {
                rows.serialize_element(&(
                    uri,
                    document.source.file().number(),
                    document.source.revision().number(),
                    document.version,
                ))?;
            }
            rows.end()
        }
    }
    json_hash(&("resolved-v2", base, scope_revision, Originals(documents)))
}

fn owner_bytes(owner: &ModuleIdentity) -> usize {
    size_of::<ModuleIdentity>().saturating_add(match owner {
        ModuleIdentity::Core { catalog_digest } => catalog_digest.len(),
        ModuleIdentity::Standalone { domain } => domain.as_ref().map_or(0, String::len),
        ModuleIdentity::Project { domain } => domain.len(),
        ModuleIdentity::Standard {
            domain,
            bundle_digest,
        } => domain.len().saturating_add(bundle_digest.len()),
        ModuleIdentity::Local { domain, instance }
        | ModuleIdentity::Published { domain, instance } => {
            domain.len().saturating_add(instance.len())
        }
    })
}

fn require_budget(observed: usize, maximum: usize) -> Result<usize, WorkspaceError> {
    if observed > maximum {
        Err(WorkspaceError::limit(
            "editor ownership bytes",
            maximum,
            observed,
        ))
    } else {
        Ok(observed)
    }
}

/// Both flat owner tables, their target vectors/hashes, and diagnostic cache
/// labels coexist with the checked graph. Interface construction receives the
/// remaining allowance separately from the compiler's admitted producer.
pub(super) fn interface_allowance(
    retained: usize,
    program: &VerifiedProgram,
) -> Result<usize, WorkspaceError> {
    let used = retained.saturating_add(physical_facts::program_storage(program));
    require_budget(used, MAX_OWNERSHIP_BYTES)?;
    Ok(MAX_OWNERSHIP_BYTES - used)
}

pub(super) fn admit_import_copies(package: &Package) -> Result<usize, WorkspaceError> {
    require_budget(import_copy_bytes(package), MAX_OWNERSHIP_BYTES)
}
fn import_copy_bytes(package: &Package) -> usize {
    let mut bytes = package
        .resolved_sources()
        .map_or(0, |graph| graph.metadata_bytes());
    for (owner, unit) in &package.modules {
        // Two owner keys: imports and hashed interfaces. Values are one Vec and
        // one String; the interface hash contains exactly 64 ASCII bytes.
        bytes = bytes
            .saturating_add(owner_bytes(owner).saturating_mul(2))
            .saturating_add(size_of::<Vec<ModuleIdentity>>() + size_of::<String>() + 64);
        // The cache's human-readable invalidation identity can JSON-escape every
        // source byte; allow the enum object punctuation as a fixed 128 bytes.
        bytes = bytes
            .saturating_add(owner_bytes(owner).saturating_mul(6))
            .saturating_add(128 + size_of::<String>());
        bytes = bytes.saturating_add(
            unit.ast
                .imports
                .len()
                .saturating_mul(size_of::<ModuleIdentity>()),
        );
        if let Some(graph) = package.resolved_sources() {
            let physical = PhysicalSourceId::of(&unit.source);
            let imports = graph.imports();
            let start = imports.partition_point(|row| row.physical_source() < physical);
            let end = imports.partition_point(|row| row.physical_source() <= physical);
            for import in &imports[start..end] {
                bytes = bytes.saturating_add(
                    owner_bytes(import.target()).saturating_sub(size_of::<ModuleIdentity>()),
                );
            }
        } else {
            for import in &unit.ast.imports {
                if let Some(target) = package.import_target(unit, &import.alias) {
                    bytes = bytes.saturating_add(
                        owner_bytes(target).saturating_sub(size_of::<ModuleIdentity>()),
                    );
                }
            }
        }
    }
    bytes
}
fn string(value: &str) -> Result<String, WorkspaceError> {
    let mut result = String::new();
    result.try_reserve_exact(value.len()).map_err(|_| {
        WorkspaceError::limit(
            "editor identity allocation",
            MAX_OWNERSHIP_BYTES,
            value.len(),
        )
    })?;
    result.push_str(value);
    Ok(result)
}
pub(super) fn copy_owner(owner: &ModuleIdentity) -> Result<ModuleIdentity, WorkspaceError> {
    Ok(match owner {
        ModuleIdentity::Project { domain } => ModuleIdentity::Project {
            domain: string(domain)?,
        },
        ModuleIdentity::Standalone { domain } => ModuleIdentity::Standalone {
            domain: domain.as_deref().map(string).transpose()?,
        },
        ModuleIdentity::Core { catalog_digest } => ModuleIdentity::Core {
            catalog_digest: string(catalog_digest)?,
        },
        ModuleIdentity::Standard {
            bundle_digest,
            domain,
        } => ModuleIdentity::Standard {
            bundle_digest: string(bundle_digest)?,
            domain: string(domain)?,
        },
        ModuleIdentity::Local { instance, domain } => ModuleIdentity::Local {
            instance: string(instance)?,
            domain: string(domain)?,
        },
        ModuleIdentity::Published { instance, domain } => ModuleIdentity::Published {
            instance: string(instance)?,
            domain: string(domain)?,
        },
    })
}

impl Analysis {
    /// Select the compiler's representative only after validating the original
    /// source revision and byte range. Physical locations remain available to
    /// navigation and edits; declaration joins use this canonical snapshot.
    pub(crate) fn representative_span(&self, at: &Location) -> Option<Span> {
        self.representative_range(&at.uri, at.bytes.clone())
    }
    pub(crate) fn representative_range(
        &self,
        uri: &str,
        range: std::ops::Range<usize>,
    ) -> Option<Span> {
        let source = self.sources.get(uri)?;
        let span = source.span(range).ok()?;
        let Some(graph) = self.package().and_then(Package::resolved_sources) else {
            return Some(span);
        };
        let original = graph.source(PhysicalSourceId::of(source))?;
        original.snapshot().slice(span).ok()?;
        graph
            .representative(PhysicalSourceId::of(source))?
            .snapshot()
            .span(span.range())
            .ok()
    }
    pub(crate) fn package(&self) -> Option<&Package> {
        match &self.metadata_input {
            Some(crate::metadata::editor::Input::Package(package)) => Some(package),
            _ => None,
        }
    }
    pub(crate) fn source_owner(&self, uri: &str) -> Option<&ModuleIdentity> {
        let package = self.package()?;
        let source = self.sources.get(uri)?;
        if let Some(graph) = package.resolved_sources() {
            return Some(graph.source(PhysicalSourceId::of(source))?.module());
        }
        package
            .modules
            .values()
            .find(|unit| {
                unit.source.file() == source.file() && unit.source.revision() == source.revision()
            })
            .map(|unit| unit.owner())
    }
    pub(crate) fn source_role(&self, uri: &str) -> Option<SourceRole> {
        let package = self.package()?;
        let source = self.sources.get(uri)?;
        if let Some(graph) = package.resolved_sources() {
            return Some(graph.source(PhysicalSourceId::of(source))?.role());
        }
        package
            .modules
            .values()
            .find(|unit| {
                unit.source.file() == source.file() && unit.source.revision() == source.revision()
            })
            .map(|unit| unit.role())
    }
    pub(crate) fn imported_uri(&self, uri: &str, alias: &str, at: Span) -> Option<String> {
        let package = self.package()?;
        let source = self.sources.get(uri)?;
        let target = if let Some(graph) = package.resolved_sources() {
            let original = PhysicalSourceId::of(source);
            if at.file() != original.file || at.revision() != original.revision {
                return None;
            }
            let imports = graph.imports();
            let index = imports
                .binary_search_by_key(&(original, at.range().start), |row| {
                    (row.physical_source(), row.span().range().start)
                })
                .ok()?;
            let import = &imports[index];
            if import.alias() != alias {
                return None;
            }
            graph.source(import.physical_target())?.snapshot()
        } else {
            let owner = self.source_owner(uri)?;
            let unit = package.modules.get(owner)?;
            let target = package.import_target(unit, alias)?;
            &package.modules.get(target)?.source
        };
        uri_from_path(Path::new(target.name())).ok()
    }
    pub(crate) fn module_label(owner: &ModuleIdentity) -> String {
        match owner {
            ModuleIdentity::Local { .. } | ModuleIdentity::Published { .. } => {
                serde_json::to_string(owner).expect("internal module identity")
            }
            _ => owner.domain().unwrap_or("Core").to_owned(),
        }
    }
    pub(super) fn interface_json(&self) -> Value {
        if self
            .package()
            .is_some_and(|package| package.resolved_sources().is_some())
        {
            json!(
                self.interfaces
                    .iter()
                    .map(|(owner, hash)| json!({"module":owner,"hash":hash}))
                    .collect::<Vec<_>>()
            )
        } else {
            Value::Object(
                self.interfaces
                    .iter()
                    .map(|(owner, hash)| (Self::module_label(owner), json!(hash)))
                    .collect(),
            )
        }
    }
    pub(super) fn import_json(&self) -> Value {
        if self
            .package()
            .is_some_and(|package| package.resolved_sources().is_some())
        {
            json!(
                self.imports
                    .iter()
                    .map(|(owner, targets)| json!({"module":owner,"targets":targets}))
                    .collect::<Vec<_>>()
            )
        } else {
            Value::Object(
                self.imports
                    .iter()
                    .map(|(owner, targets)| {
                        (
                            Self::module_label(owner),
                            json!(targets.iter().map(Self::module_label).collect::<Vec<_>>()),
                        )
                    })
                    .collect(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    #[test]
    fn streamed_interface_hash_preserves_compact_json_bytes() {
        let value = json!({"z":["Café", "😀\r\n\"\\", null, 42], "a":{"second":true,"first":[]}});
        assert_eq!(
            json_hash(&value).unwrap(),
            hash(value.to_string().as_bytes())
        );
        let borrowed = ("scope", &value, Some("original"));
        assert_eq!(
            json_hash(&borrowed).unwrap(),
            hash(&serde_json::to_vec(&borrowed).unwrap())
        );
    }

    #[test]
    fn resolved_analysis_key_retains_exact_open_snapshot_and_authority() {
        let mut sources = SourceStore::default();
        let text = "# Café 😀\r\ndef main() ret Int =\r\n  return 42\r\n";
        let first = sources
            .add(
                "/tmp/physical-key.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let revised = sources
            .revise(first.file(), text.as_bytes(), SourceLimit::default())
            .unwrap();
        let separate = sources
            .add(
                "/tmp/physical-key.rava",
                text.as_bytes(),
                SourceLimit::default(),
            )
            .unwrap();
        let uri = uri_from_path(Path::new(first.name())).unwrap();
        let document = |source| Document {
            uri: uri.clone(),
            version: 1,
            source,
            hash: hash(text.as_bytes()),
        };
        let mut documents = BTreeMap::from([(uri.clone(), document(first))]);
        let original = physical_analysis_key("same-logical-input", 7, &documents).unwrap();
        assert_eq!(
            original,
            physical_analysis_key("same-logical-input", 7, &documents).unwrap()
        );
        assert_ne!(
            original,
            physical_analysis_key("same-logical-input", 8, &documents).unwrap()
        );
        documents.get_mut(&uri).unwrap().version = 2;
        assert_ne!(
            original,
            physical_analysis_key("same-logical-input", 7, &documents).unwrap()
        );
        documents.insert(uri.clone(), document(revised));
        assert_ne!(
            original,
            physical_analysis_key("same-logical-input", 7, &documents).unwrap()
        );
        documents.insert(uri.clone(), document(separate));
        assert_ne!(
            original,
            physical_analysis_key("same-logical-input", 7, &documents).unwrap()
        );
        documents.clear();
        assert_ne!(
            original,
            physical_analysis_key("same-logical-input", 7, &documents).unwrap()
        );
    }

    #[test]
    fn ownership_tables_include_both_keys_hashes_and_exact_rejection_boundary() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rava-editor-owner-budget-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        fs::write(root.join("rava.toml"), "[project]\nname='owners'\nlanguage='0.0.1'\nunicode='16.0.0'\nmarkdown='commonmark-0.31.2-safe'\n[grants]\n[modules]\nApp='app.rava'\nLibrary='library.rava'\n").unwrap();
        fs::write(
            root.join("app.rava"),
            "domain App\nimport Library as L\ndef main() ret Int =\n  return call L.answer()\n",
        )
        .unwrap();
        fs::write(
            root.join("library.rava"),
            "domain Library\npublic def answer() ret Int =\n  return 42\n",
        )
        .unwrap();
        let package = Package::load_for_editor(&root.join("rava.toml"), &BTreeMap::new()).unwrap();
        let owner_size = size_of::<ModuleIdentity>();
        let values = size_of::<Vec<ModuleIdentity>>() + size_of::<String>() + 64;
        let labels = 128 + size_of::<String>();
        let expected = (owner_size + 3) * 8
            + values
            + labels
            + (owner_size + 7) * 8
            + values
            + labels
            + owner_size
            + 7;
        assert_eq!(import_copy_bytes(&package), expected);
        assert_eq!(require_budget(expected, expected).unwrap(), expected);
        let error = require_budget(expected, expected - 1).unwrap_err();
        assert_eq!(error.diagnostics[0].code, "E_LIMIT");
        for (owner, _) in &package.modules {
            assert_eq!(&copy_owner(owner).unwrap(), owner);
        }
    }
}
