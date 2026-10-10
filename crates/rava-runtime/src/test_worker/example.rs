//! Native example identity authority joined to a checked capsule and original.
use super::Worker;
use rava_core::example_evidence::NativeExampleEvidence;
use rava_diagnostics::{native::Table, test_sources::EvidenceIdentityContext};
use rava_source::{
    SourceSnapshot,
    identity::{IdentityError, PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity},
};
use std::{mem::size_of, sync::Arc};

pub(super) struct NativeExampleContext {
    table: NativeExampleEvidence,
    source: Arc<SourceSnapshot>,
    wire_bytes: usize,
}
struct PreparedInputs<'a> {
    base: &'a str,
    binding: &'a str,
    catalog: &'a str,
    payload: &'a str,
    payload_digest: &'a str,
    source: &'a Arc<SourceSnapshot>,
    native: &'a Table,
    wire_bytes: usize,
}
impl Worker {
    pub fn analysis_snapshot(&self) -> &str {
        self.native_example.as_ref().map_or_else(
            || self.base_snapshot(),
            NativeExampleContext::analysis_snapshot,
        )
    }
    pub(crate) fn prepare_native_example(
        &mut self,
        bytes: &[u8],
        native: &Table,
    ) -> Result<(), String> {
        if self.native_example.is_some() {
            return Err("The native example identity context is already prepared.".into());
        }
        let context = NativeExampleContext::prepare(self, bytes, native)?;
        self.native_example = Some(context);
        Ok(())
    }
}
impl NativeExampleContext {
    pub(super) fn prepare(
        worker: &mut Worker,
        bytes: &[u8],
        native: &Table,
    ) -> Result<Self, String> {
        if !worker.requires_example_evidence() {
            return Err("The selected test has no resolved generated example.".into());
        }
        let maximum = worker
            .remaining_metadata_bytes()
            .checked_sub(bytes.len().saturating_add(Self::additional_header_bytes()))
            .ok_or("The native example metadata exceeds its allowance.")?;
        let rava_host::test_capsule::TestIdentity::Example(example) = worker.capsule.binding().test
        else {
            return Err("The selected test has no generated example owner.".into());
        };
        let table = NativeExampleEvidence::decode_for_example(bytes, maximum, &example.owner.key)
            .map_err(
            |_| "The native example evidence table is invalid or exceeds its allowance.",
        )?;
        let payload = worker
            .example_payload()
            .ok_or("The generated example payload is absent.")?;
        let source = worker
            .generated_source(table.source_name(), table.source_digest())
            .ok_or("The generated example original source is absent.")?;
        let context = Self::bind(
            table,
            PreparedInputs {
                base: worker.base_snapshot(),
                binding: worker.binding_digest(),
                catalog: worker.catalog_digest(),
                payload: &payload.text,
                payload_digest: &payload.sha256,
                source,
                native,
                wire_bytes: bytes.len(),
            },
        )?;
        worker
            .sources
            .with_evidence(&context)
            .map_err(|_| "The generated example source is not bound to the retained source map.")?;
        worker.retain_example_metadata(context.metadata_bytes())?;
        Ok(context)
    }
    fn bind(table: NativeExampleEvidence, inputs: PreparedInputs<'_>) -> Result<Self, String> {
        let PreparedInputs {
            base,
            binding,
            catalog,
            payload,
            payload_digest,
            source,
            native,
            wire_bytes,
        } = inputs;
        if table.base_snapshot() != base
            || table.binding_digest() != binding
            || table.catalog_digest() != catalog
            || catalog != rava_stdlib::CORE_CATALOG_DIGEST
        {
            return Err("The native example evidence belongs to different prepared inputs.".into());
        }
        if table.source_digest() != payload_digest
            || table.source_length() != payload.len()
            || source.name() != table.source_name()
            || source.text() != payload
        {
            return Err("The native example evidence differs from its generated original.".into());
        }
        let mut rows = native.sources.iter().filter(|row| {
            row.file_id == table.source_file() && row.revision == table.source_revision()
        });
        let row = rows
            .next()
            .ok_or("The compiled generated source is absent from the native table.")?;
        if rows.next().is_some()
            || row.name != table.source_name()
            || row.hash != table.source_digest()
            || row.bytes != table.source_length()
        {
            return Err(
                "The compiled generated source descriptor differs from its evidence table.".into(),
            );
        }
        Ok(Self {
            table,
            source: Arc::clone(source),
            wire_bytes,
        })
    }
    pub(super) fn analysis_snapshot(&self) -> &str {
        self.table.analysis_snapshot()
    }
    fn additional_header_bytes() -> usize {
        size_of::<Self>() - size_of::<NativeExampleEvidence>()
    }
    pub(super) fn metadata_bytes(&self) -> usize {
        self.table.metadata_bytes() + Self::additional_header_bytes() + self.wire_bytes
    }
}
impl EvidenceIdentityContext for NativeExampleContext {
    fn base_snapshot(&self) -> &str {
        self.table.base_snapshot()
    }
    fn generated_source(&self) -> &SourceSnapshot {
        &self.source
    }
    fn check_type(&self, value: &PublicTypeIdentity) -> Result<(), IdentityError> {
        self.table.check_type(value)
    }
    fn check_case(&self, value: &PublicCaseIdentity) -> Result<(), IdentityError> {
        self.table.check_case(value)
    }
    fn check_operation(&self, value: &PublicOperationIdentity) -> Result<(), IdentityError> {
        self.table.check_operation(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    use serde_json::{Value, json};
    fn fixture(body: &str) -> (Arc<SourceSnapshot>, Vec<u8>, Table) {
        let source = SourceStore::default()
            .add("<example>", body.as_bytes(), SourceLimit::default())
            .unwrap();
        let base = "a".repeat(64);
        let digest = rava_host::test_capsule::digest(body.as_bytes());
        let analysis = rava_host::test_capsule::digest(
            &rava_source::canonical::encode(
                &json!({"schema":"rava.documentation-example-analysis","version":1,
            "value":{"base_snapshot":base,"source_digest":digest}}),
                1024,
            )
            .unwrap(),
        );
        let owner = json!({"origin":"standalone","domain":"Documentation"});
        let entry = json!({"kind":"function","module":owner,"name":["main"]});
        let record = json!({"schema":"rava.test-example-evidence","version":1,"base_snapshot":base,"analysis_snapshot":analysis,
            "binding_digest":"b".repeat(64),"catalog_digest":rava_stdlib::CORE_CATALOG_DIGEST,
            "generated_owner":owner,"entry":entry,"declarations":[entry],
            "generated_source":{"name":"<example>","file":987,"revision":3,"digest":digest,"byte_length":body.len()}});
        let bytes = rava_source::canonical::encode(&record, 65536).unwrap();
        let native = Table {
            version: 1,
            sources: vec![rava_diagnostics::native::Source {
                name: "<example>".into(),
                file_id: 987,
                revision: 3,
                hash: digest,
                bytes: body.len(),
            }],
            sites: vec![],
        };
        (source, bytes, native)
    }
    fn bind(
        source: &Arc<SourceSnapshot>,
        bytes: &[u8],
        native: &Table,
        base: &str,
        binding: &str,
        payload: &str,
    ) -> Result<NativeExampleContext, String> {
        NativeExampleContext::bind(
            NativeExampleEvidence::decode(bytes, 32 * 1024 * 1024).unwrap(),
            PreparedInputs {
                base,
                binding,
                catalog: rava_stdlib::CORE_CATALOG_DIGEST,
                payload,
                payload_digest: &rava_host::test_capsule::digest(payload.as_bytes()),
                source,
                native,
                wire_bytes: bytes.len(),
            },
        )
    }
    #[test]
    fn native_context_requires_exact_body_base_binding_and_source_descriptor() {
        let body = "domain Documentation\ndef main() ret Bool =\n  return true\n";
        let (source, bytes, native) = fixture(body);
        let base = "a".repeat(64);
        let binding = "b".repeat(64);
        let context = bind(&source, &bytes, &native, &base, &binding, body).unwrap();
        assert_ne!(context.analysis_snapshot(), base);
        assert!(bind(&source, &bytes, &native, &"0".repeat(64), &binding, body).is_err());
        assert!(bind(&source, &bytes, &native, &base, &"0".repeat(64), body).is_err());
        let changed = body.replace("true", "false");
        let (other, _, _) = fixture(&changed);
        assert!(bind(&other, &bytes, &native, &base, &binding, &changed).is_err());
        for case in 0..5 {
            let mut altered = native.clone();
            match case {
                0 => altered.sources[0].name = "different".into(),
                1 => altered.sources[0].hash = "0".repeat(64),
                2 => altered.sources[0].bytes += 1,
                3 => altered.sources[0].revision += 1,
                4 => altered.sources.push(altered.sources[0].clone()),
                _ => unreachable!(),
            }
            assert!(bind(&source, &bytes, &altered, &base, &binding, body).is_err());
        }
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value["catalog_digest"] = "0".repeat(64).into();
        let altered = rava_source::canonical::encode(&value, 65536).unwrap();
        assert!(bind(&source, &altered, &native, &base, &binding, body).is_err());
    }
}
