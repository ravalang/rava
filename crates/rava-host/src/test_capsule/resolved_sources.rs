//! Closed physical source rows for the resolved compiler-input capsule.
use super::{Error, MAX_EXAMPLE_BYTES, MAX_NAME_BYTES, MAX_PROJECT_BYTES, MAX_STANDARD_BYTES};
use rava_source::identity::valid_digest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::mem::size_of;

const MAX_METADATA: usize = 32 * 1024 * 1024;
const MAX_ROWS: usize = 4097 * (256 + 1) + 64 + 1;
const MAX_MODULE_BYTES: usize = MAX_PROJECT_BYTES + MAX_STANDARD_BYTES;
const MAX_ENCODED: usize = 6 * (MAX_METADATA + MAX_MODULE_BYTES + MAX_EXAMPLE_BYTES);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OriginalSource2 {
    pub file: u64,
    pub revision: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind2 {
    Module,
    Manifest,
    Example,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceInput2 {
    pub kind: SourceKind2,
    pub key: String,
    pub digest: String,
    pub original: OriginalSource2,
    pub name: String,
    pub text: String,
}
/// Owned wire rows awaiting the checked capture/export join. Deserialization is
/// preceded by the capsule reader's decoded-allocation admission.
#[derive(Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourceInputs2(Vec<SourceInput2>);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedSourceAdmission {
    /// Retained metadata, including the caller's already-live metadata.
    pub metadata_bytes: usize,
    /// Retained metadata plus the temporary logical-key index.
    pub peak_metadata_bytes: usize,
    pub module_bytes: usize,
    pub example_bytes: usize,
    pub encoded_bytes: usize,
}
fn limit() -> Error {
    Error::Limit("resolved source metadata")
}
fn require(condition: bool, name: &'static str) -> Result<(), Error> {
    if condition {
        Ok(())
    } else {
        Err(Error::Invalid(name))
    }
}
fn add(used: &mut usize, bytes: usize, maximum: usize) -> Result<(), Error> {
    *used = used.checked_add(bytes).ok_or_else(limit)?;
    if *used > maximum {
        return Err(limit());
    }
    Ok(())
}
pub(super) fn hex(digest: impl AsRef<[u8]>) -> [u8; 64] {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = [0; 64];
    for (index, byte) in digest.as_ref().iter().enumerate() {
        output[2 * index] = HEX[(byte >> 4) as usize];
        output[2 * index + 1] = HEX[(byte & 15) as usize];
    }
    output
}
fn manifest_key(digest: &str) -> [u8; 64] {
    // Canonical field order and final LF match the shared JSON contract. The
    // digest is validated lowercase ASCII before entering this writer.
    let mut hash = Sha256::new();
    hash.update(b"{\"digest\":\"");
    hash.update(digest.as_bytes());
    hash.update(b"\",\"kind\":\"manifest\"}\n");
    hex(hash.finalize())
}
pub fn resolved_manifest_key(digest: &str) -> Result<String, Error> {
    require(valid_digest(digest), "manifest source digest")?;
    let key = manifest_key(digest);
    let mut result = String::new();
    result
        .try_reserve_exact(key.len())
        .map_err(|_| Error::Allocation)?;
    for byte in key {
        result.push(char::from(byte));
    }
    Ok(result)
}
impl SourceInputs2 {
    pub fn from_rows(rows: Vec<SourceInput2>) -> Self {
        Self(rows)
    }
    pub fn rows(&self) -> &[SourceInput2] {
        &self.0
    }
    pub fn into_rows(self) -> Vec<SourceInput2> {
        self.0
    }
    pub fn admit(&self, retained_metadata_bytes: usize) -> Result<ResolvedSourceAdmission, Error> {
        self.admit_with_limit(retained_metadata_bytes, MAX_METADATA)
    }
    fn admit_with_limit(
        &self,
        retained: usize,
        maximum: usize,
    ) -> Result<ResolvedSourceAdmission, Error> {
        if self.0.len() > MAX_ROWS {
            return Err(Error::Limit("resolved source count"));
        }
        let maximum = maximum.min(MAX_METADATA);
        let mut metadata = retained;
        add(&mut metadata, size_of::<Self>(), maximum)?;
        add(
            &mut metadata,
            self.0
                .capacity()
                .checked_mul(size_of::<SourceInput2>())
                .ok_or_else(limit)?,
            maximum,
        )?;
        let mut modules = 0usize;
        let mut examples = 0usize;
        let mut example_count = 0usize;
        let mut previous = None;
        // Count every owned capacity before allocating the index or hashing text.
        for row in &self.0 {
            require(
                row.original.file != 0 && previous.is_none_or(|p| p < row.original),
                "ordered unique original source identities",
            )?;
            previous = Some(row.original);
            require(
                valid_digest(&row.key) && valid_digest(&row.digest),
                "resolved source digest",
            )?;
            if row.name.len() > MAX_NAME_BYTES {
                return Err(Error::Limit("resolved source name"));
            }
            for bytes in [
                row.key.capacity(),
                row.digest.capacity(),
                row.name.capacity(),
            ] {
                add(&mut metadata, bytes, maximum)?;
            }
            match row.kind {
                SourceKind2::Manifest => add(&mut metadata, row.text.capacity(), maximum)?,
                SourceKind2::Module => add(&mut modules, row.text.capacity(), MAX_MODULE_BYTES)
                    .map_err(|_| Error::Limit("resolved module source bytes"))?,
                SourceKind2::Example => {
                    example_count += 1;
                    require(example_count <= 1, "one generated example source")?;
                    add(&mut examples, row.text.capacity(), MAX_EXAMPLE_BYTES)
                        .map_err(|_| Error::Limit("resolved example source bytes"))?;
                }
            }
        }
        let mut peak = metadata;
        add(&mut peak, size_of::<Vec<usize>>(), maximum)?;
        add(
            &mut peak,
            self.0
                .len()
                .checked_mul(size_of::<usize>())
                .ok_or_else(limit)?,
            maximum,
        )?;
        let mut order = Vec::new();
        order
            .try_reserve_exact(self.0.len())
            .map_err(|_| Error::Allocation)?;
        let actual_index =
            size_of::<Vec<usize>>() + order.capacity().saturating_mul(size_of::<usize>());
        peak = metadata;
        add(&mut peak, actual_index, maximum)?;
        for (index, row) in self.0.iter().enumerate() {
            require(
                row.digest.as_bytes() == hex(Sha256::digest(row.text.as_bytes())),
                "resolved source body digest",
            )?;
            if row.kind == SourceKind2::Manifest {
                require(
                    row.key.as_bytes() == manifest_key(&row.digest),
                    "manifest source key",
                )?;
            }
            order.push(index);
        }
        order.sort_unstable_by(|&a, &b| self.0[a].key.cmp(&self.0[b].key));
        for pair in order.windows(2) {
            let left = &self.0[pair[0]];
            let right = &self.0[pair[1]];
            if left.key == right.key {
                require(
                    left.kind == right.kind
                        && left.digest == right.digest
                        && left.text == right.text,
                    "equivalent logical source bytes and kind",
                )?;
            }
        }
        drop(order);
        let encoded_bytes = encoded_len(self)?;
        Ok(ResolvedSourceAdmission {
            metadata_bytes: metadata,
            peak_metadata_bytes: peak,
            module_bytes: modules,
            example_bytes: examples,
            encoded_bytes,
        })
    }
}
fn encoded_len(rows: &SourceInputs2) -> Result<usize, Error> {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            if self.0 > MAX_ENCODED {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Count(0);
    serde_json::to_writer(&mut output, rows)
        .map_err(|_| Error::Limit("resolved source transport"))?;
    Ok(output.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(file: u64, kind: SourceKind2, text: &str) -> SourceInput2 {
        let digest = super::super::digest(text.as_bytes());
        SourceInput2 {
            kind,
            key: if kind == SourceKind2::Manifest {
                resolved_manifest_key(&digest).unwrap()
            } else {
                "a".repeat(64)
            },
            digest,
            original: OriginalSource2 { file, revision: 0 },
            name: format!("source-{file}"),
            text: text.to_owned(),
        }
    }
    #[test]
    fn manifest_key_matches_shared_canonical_record() {
        let digest = super::super::digest(b"[package]\r\nname=\"cafe\"\n");
        let bytes = rava_source::canonical::encode(
            &serde_json::json!({"kind":"manifest", "digest":digest}),
            512,
        )
        .unwrap();
        assert_eq!(
            resolved_manifest_key(&digest).unwrap(),
            super::super::digest(&bytes)
        );
        assert!(resolved_manifest_key(&digest.to_uppercase()).is_err());
    }
    #[test]
    fn equal_logical_sources_retain_distinct_originals_and_manifest_namespace() {
        let rows = SourceInputs2::from_rows(vec![
            row(1, SourceKind2::Module, "café\r\n"),
            row(2, SourceKind2::Module, "café\r\n"),
            row(3, SourceKind2::Manifest, "café\r\n"),
            row(4, SourceKind2::Manifest, "café\r\n"),
        ]);
        rows.admit(0).unwrap();
        assert_eq!(rows.rows().len(), 4);
        assert_eq!(rows.rows()[0].key, rows.rows()[1].key);
        assert_ne!(rows.rows()[0].key, rows.rows()[2].key);
        assert_eq!(rows.rows()[2].key, rows.rows()[3].key);
        let mut values = rows.into_rows();
        values[1].original = values[0].original;
        assert!(SourceInputs2::from_rows(values).admit(0).is_err());
    }
    #[test]
    fn logical_equality_checks_kind_and_full_original_bytes() {
        let a = row(1, SourceKind2::Module, "first");
        let b = row(2, SourceKind2::Module, "second");
        assert!(SourceInputs2::from_rows(vec![a, b]).admit(0).is_err());
        let a = row(1, SourceKind2::Module, "same");
        let b = row(2, SourceKind2::Example, "same");
        assert!(SourceInputs2::from_rows(vec![a, b]).admit(0).is_err());
    }
    #[test]
    fn peak_admission_counts_spare_capacity_and_manifest_text() {
        let mut values = Vec::with_capacity(10);
        let mut manifest = row(1, SourceKind2::Manifest, "content");
        manifest.name.reserve_exact(2048);
        manifest.text.reserve_exact(4096);
        values.push(manifest);
        let rows = SourceInputs2::from_rows(values);
        let admitted = rows.admit(127).unwrap();
        rows.admit_with_limit(127, admitted.peak_metadata_bytes)
            .unwrap();
        assert!(
            rows.admit_with_limit(127, admitted.peak_metadata_bytes - 1)
                .is_err()
        );
        assert!(admitted.metadata_bytes > 127 + 4096 + 2048 + 10 * size_of::<SourceInput2>());
        assert_eq!(admitted.module_bytes, 0);
    }
    #[test]
    fn source_transport_is_bounded_separately_from_decoded_metadata() {
        let source = row(1, SourceKind2::Module, &"\u{0}".repeat(1024));
        let rows = SourceInputs2::from_rows(vec![source]);
        let admitted = rows.admit(0).unwrap();
        assert_eq!(admitted.module_bytes, 1024);
        assert!(admitted.encoded_bytes >= 6 * 1024);
        assert!(admitted.metadata_bytes < admitted.encoded_bytes);
        assert_eq!(
            admitted.encoded_bytes,
            serde_json::to_vec(&rows).unwrap().len()
        );
    }
    #[test]
    fn source_rows_have_closed_required_shape() {
        let mut value = serde_json::to_value(row(1, SourceKind2::Module, "x")).unwrap();
        value.as_object_mut().unwrap().remove("original");
        assert!(serde_json::from_value::<SourceInput2>(value).is_err());
        let mut value = serde_json::to_value(row(1, SourceKind2::Module, "x")).unwrap();
        value["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<SourceInput2>(value).is_err());
        let mut value = serde_json::to_value(row(1, SourceKind2::Module, "x")).unwrap();
        value["original"]["extra"] = serde_json::json!(0);
        assert!(serde_json::from_value::<SourceInput2>(value).is_err());
    }
    #[test]
    fn body_arenas_enforce_module_and_example_boundaries() {
        let rows = SourceInputs2::from_rows(vec![row(
            1,
            SourceKind2::Module,
            &"x".repeat(MAX_MODULE_BYTES),
        )]);
        assert_eq!(rows.admit(0).unwrap().module_bytes, MAX_MODULE_BYTES);
        let mut values = rows.into_rows();
        let mut extra = row(2, SourceKind2::Module, "y");
        extra.key = "b".repeat(64);
        values.push(extra);
        assert!(SourceInputs2::from_rows(values).admit(0).is_err());
        let rows = SourceInputs2::from_rows(vec![row(
            1,
            SourceKind2::Example,
            &"x".repeat(MAX_EXAMPLE_BYTES),
        )]);
        assert_eq!(rows.admit(0).unwrap().example_bytes, MAX_EXAMPLE_BYTES);
        let mut values = rows.into_rows();
        values.push(row(2, SourceKind2::Example, ""));
        assert!(SourceInputs2::from_rows(values).admit(0).is_err());
    }
    #[test]
    fn manifest_key_and_body_digest_are_verified_independently() {
        let mut source = row(1, SourceKind2::Manifest, "content");
        source.key = "b".repeat(64);
        assert!(SourceInputs2::from_rows(vec![source]).admit(0).is_err());
        let mut source = row(1, SourceKind2::Module, "content");
        source.text = "changed".to_owned();
        assert!(SourceInputs2::from_rows(vec![source]).admit(0).is_err());
    }
}
