//! Retain exact checked preimages before the caller publishes a configured lock.
use super::*;
use rava_host::source_files::store::{InputStore, ObjectClass, StoreError, StoreFailure};
use rava_source::{
    configuration::{MAX_EVIDENCE_BYTES, MAX_INVENTORY_BYTES, ObjectKind},
    diagnostic::{Explanation, FactValue, Reason},
    package_identity::{Instance, InstanceContent},
};
use sha2::{Digest as _, Sha256};

struct Retainer<'a> {
    store: &'a InputStore,
    at: Option<Span>,
}
impl Retainer<'_> {
    fn put(
        &self,
        class: ObjectClass,
        digest: &str,
        bytes: &[u8],
        maximum: usize,
    ) -> Result<(), Diagnostic> {
        self.store
            .put(class, digest, bytes, maximum)
            .map(|_| ())
            .map_err(|error| self.error(digest, error))
    }
    fn original(&self, bytes: &[u8], maximum: usize) -> Result<(), Diagnostic> {
        let digest = Sha256::digest(bytes);
        let mut hex = [0; 64];
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for (i, b) in digest.iter().enumerate() {
            hex[2 * i] = HEX[(b >> 4) as usize];
            hex[2 * i + 1] = HEX[(b & 15) as usize];
        }
        self.put(
            ObjectClass::Object,
            std::str::from_utf8(&hex).expect("hexadecimal"),
            bytes,
            maximum,
        )
    }
    fn error(&self, digest: &str, error: StoreError) -> Diagnostic {
        let detail = match error.failure {
            StoreFailure::Missing => {
                "The selected input cache is missing a required directory or file.".into()
            }
            StoreFailure::Invalid => {
                "The selected input cache requires private, owned regular files and directories."
                    .into()
            }
            StoreFailure::Changed => {
                "The selected cache entry changed during this operation.".into()
            }
            StoreFailure::Integrity => {
                "Existing cached bytes differ from this checked input.".into()
            }
            StoreFailure::Limit => {
                "This input exceeds the available storage admission allowance.".into()
            }
            StoreFailure::Io(error) => error.to_string(),
        };
        let mut explanation = Explanation::new(Reason::LockPublication);
        explanation.fact(
            FactValue::Publication {
                target: digest.into(),
                stage: error.stage.into(),
                published: error.published,
            },
            self.at,
        );
        explanation.fact(
            FactValue::External {
                operation: "retain configured input".into(),
                detail: detail.clone(),
            },
            self.at,
        );
        let mut diagnostic = crate::package::diagnostics::finish(
            "E_LOCK",
            "R066",
            "Rava could not retain a checked package input.",
            self.at,
            explanation,
            format!("{detail} Review the selected input cache, then repeat the lock operation."),
        );
        if let Some(cleanup) = error.cleanup {
            diagnostic
                .notes
                .push(format!("Temporary input cleanup: {cleanup}"));
        }
        diagnostic
    }
}

impl CheckedLock {
    #[cfg(test)]
    pub(crate) fn build_and_retain(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        store: &InputStore,
        remaining: usize,
    ) -> Result<Self, Vec<Diagnostic>> {
        Self::build_and_retain_with_native(
            package,
            envelope,
            store,
            remaining,
            &rava_source::native::LockedNative::default(),
        )
    }
    pub(crate) fn build_and_retain_with_native(
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        store: &InputStore,
        remaining: usize,
        native: &rava_source::native::LockedNative,
    ) -> Result<Self, Vec<Diagnostic>> {
        let fixed = store.publication_metadata_bytes();
        let retained = envelope
            .source_graph()
            .metadata_bytes()
            .saturating_add(envelope.metadata_bytes());
        let available = remaining
            .min(super::super::METADATA.saturating_sub(retained))
            .checked_sub(fixed)
            .ok_or_else(|| {
                vec![invalid(
                    package.manifest_source.span(0..0).ok(),
                    "Input storage exceeds the remaining lock metadata allowance.",
                )]
            })?;
        // Construction checks that Package, graph and Configuration are one
        // retained selection. Publication only borrows those checked inputs.
        let lock = Self::build_with_native(package, envelope, available, native)?;
        lock.retain(package, envelope, store)
            .map_err(|error| vec![error])?;
        Ok(lock)
    }
    fn retain(
        &self,
        package: &Package,
        envelope: &CheckedLocalEnvelope<'_>,
        store: &InputStore,
    ) -> Result<(), Diagnostic> {
        let retain = Retainer {
            store,
            at: package.manifest_source.span(0..0).ok(),
        };
        let graph = envelope.source_graph();
        for node in graph.discovery().nodes() {
            retain.original(
                node.manifest_source().text().as_bytes(),
                super::super::METADATA,
            )?;
            for file in node.files() {
                retain.put(
                    ObjectClass::Object,
                    file.digest().as_str(),
                    file.source().text().as_bytes(),
                    20 * 1024 * 1024,
                )?;
            }
            // A native declaration's JSON, which restoring this lock's
            // request needs to derive its descriptors again.
            for file in node.native() {
                if let Some(source) = file.source() {
                    retain.put(
                        ObjectClass::Object,
                        file.digest().as_str(),
                        source.text().as_bytes(),
                        rava_source::native::MAX_DECLARATION_BYTES,
                    )?;
                }
            }
        }
        for node in graph.normalized_nodes() {
            retain.put(
                ObjectClass::Object,
                node.manifest_digest().as_str(),
                node.manifest_bytes(),
                super::super::METADATA,
            )?;
        }
        for content in graph.content().contents() {
            let InstanceContent::Local {
                instance,
                canonical_content,
            } = content
            else {
                return Err(invalid(
                    retain.at,
                    "The local input closure requires local content records.",
                ));
            };
            let Instance::Local {
                local_content_digest,
                ..
            } = graph
                .instances()
                .instances()
                .binary_search_by(|(key, _)| key.cmp(instance))
                .ok()
                .map(|index| &graph.instances().instances()[index].1)
                .ok_or_else(|| {
                    invalid(
                        retain.at,
                        "A retained content record requires its checked instance.",
                    )
                })?
            else {
                return Err(invalid(
                    retain.at,
                    "A local content record requires its local instance.",
                ));
            };
            retain.put(
                ObjectClass::Object,
                local_content_digest.as_str(),
                canonical_content,
                super::super::METADATA,
            )?;
        }
        retain.put(
            ObjectClass::Object,
            envelope.request_digest().as_str(),
            envelope.request_bytes(),
            super::super::MAXIMUM,
        )?;
        retain.put(
            ObjectClass::Object,
            envelope.graph_digest().as_str(),
            envelope.graph_identity_bytes(),
            super::super::MAXIMUM,
        )?;
        retain.put(
            ObjectClass::Index,
            envelope.graph_digest().as_str(),
            envelope.graph_identity_bytes(),
            super::super::MAXIMUM,
        )?;
        let configuration = envelope.configuration();
        retain.put(
            ObjectClass::Object,
            configuration.digest().as_str(),
            configuration.canonical_bytes(),
            super::super::METADATA,
        )?;
        let catalog = configuration.catalog();
        retain.put(
            ObjectClass::Object,
            catalog.digest().as_str(),
            catalog.canonical_bytes(),
            MAX_INVENTORY_BYTES,
        )?;
        for object in &catalog.record().objects {
            let bytes = catalog.object_bytes(&object.digest).ok_or_else(|| {
                invalid(
                    retain.at,
                    "An admitted catalog object needs its retained bytes.",
                )
            })?;
            let maximum = if object.kind == ObjectKind::Evidence {
                MAX_EVIDENCE_BYTES
            } else {
                MAX_INVENTORY_BYTES
            };
            retain.put(ObjectClass::Object, object.digest.as_str(), bytes, maximum)?;
        }
        for unit in package
            .modules
            .values()
            .filter(|unit| matches!(unit.owner(), ModuleIdentity::Standard { .. }))
        {
            retain.original(unit.source.text().as_bytes(), 20 * 1024 * 1024)?;
        }
        for evidence in &self.evidence {
            retain.put(
                ObjectClass::Index,
                evidence.source_digest.as_str(),
                &evidence.source,
                super::super::METADATA,
            )?;
        }
        for (digest, bytes) in self.evidence_objects() {
            retain.put(ObjectClass::Object, digest, bytes, super::super::METADATA)?;
        }
        retain.original(self.bytes(), super::super::MAXIMUM)
    }
}
