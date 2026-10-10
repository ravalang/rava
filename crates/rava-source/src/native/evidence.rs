//! Design 65 section 6: qualification inputs and build records.
use super::*;
use crate::package_identity::{Digest, ModuleId};

pub const QUALIFICATION_INPUTS_SCHEMA: &str = "rava.qualification-inputs";
pub const BUILD_RECORD_SCHEMA: &str = "rava.build-record";
pub const MAX_QUALIFICATION_INPUTS_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_BUILD_RECORD_BYTES: usize = 1024 * 1024;

/// One native entry of a qualification inputs record: NativeSelection's
/// fields without `admission`, which does not exist yet.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualificationNative {
    pub owner: ModuleId,
    pub descriptor: Digest,
    pub recipe: Digest,
    pub executable_plan: Digest,
    pub closure: Digest,
    pub prerequisites: Digest,
}

/// Exactly Lock's configuration, graph, sources, selected modules, Standard
/// inputs, observations and interface evidence, plus native. The Lock fields
/// keep their own schemas, which the compiler checks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualificationInputs {
    pub schema: String,
    pub version: u64,
    pub configuration: serde_json::Value,
    pub configuration_digest: Digest,
    pub graph: serde_json::Value,
    pub sources: serde_json::Value,
    pub selected_modules: serde_json::Value,
    pub standard: serde_json::Value,
    pub observations: serde_json::Value,
    pub interface_evidence: serde_json::Value,
    pub native: Vec<QualificationNative>,
}
impl QualificationInputs {
    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        encode_with_digest(self, MAX_QUALIFICATION_INPUTS_BYTES)
    }
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) = read_record(
            bytes,
            MAX_QUALIFICATION_INPUTS_BYTES,
            QUALIFICATION_INPUTS_SCHEMA,
        )?;
        check(
            !record.native.is_empty() && sorted_unique(&record.native),
            || "qualification inputs name sorted, unique native entries".into(),
        )?;
        Ok((record, digest))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildInputsKind {
    Locked,
    Qualification,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildInputs {
    pub kind: BuildInputsKind,
    pub digest: Digest,
}
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputIdentity {
    pub path: String,
    pub length: u64,
    pub digest: Digest,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReproducibilityState {
    Unqualified,
    ByteIdentical,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reproducibility {
    pub state: ReproducibilityState,
    #[serde(deserialize_with = "present")]
    pub evidence_digest: Option<Digest>,
}

/// Design 65 `BuildRecord`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildRecord {
    pub schema: String,
    pub version: u64,
    pub inputs: BuildInputs,
    pub execution_plans: Vec<Digest>,
    pub outputs: Vec<OutputIdentity>,
    pub mode: Mode,
    pub target: String,
    pub engines: Vec<String>,
    pub reproducibility: Reproducibility,
}
impl BuildRecord {
    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        encode_with_digest(self, MAX_BUILD_RECORD_BYTES)
    }
    /// Read a build record. A qualification record must use qualification
    /// inputs and mode; an admitted record must use a locked input.
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_BUILD_RECORD_BYTES, BUILD_RECORD_SCHEMA)?;
        let consistent = matches!(
            (record.mode, record.inputs.kind),
            (Mode::Qualification, BuildInputsKind::Qualification)
                | (Mode::Admitted, BuildInputsKind::Locked)
        );
        check(consistent, || {
            "build record mode and input kind disagree".into()
        })?;
        check(record.engines == ["native", "reference"], || {
            "a build record covers both engines".into()
        })?;
        Ok((record, digest))
    }
}

pub const QUALIFICATION_EVIDENCE_SCHEMA: &str = "rava.native.qualification-evidence";
pub const MAX_QUALIFICATION_EVIDENCE_BYTES: usize = 4 * 1024 * 1024;
/// One conformance output keeps at most this many bytes.
pub const MAX_CONFORMANCE_OUTPUT_BYTES: usize = 4096;

/// One adapter a qualification campaign covered (Design 111, implementation
/// notes): what an Admission must bind.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceAdapter {
    pub owner: ModuleId,
    pub descriptor: Digest,
    pub native_closure: Digest,
    pub prerequisites: Digest,
}

/// One conformance test's output on each engine; `true\n` on both passes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConformanceResult {
    pub test: String,
    pub reference: String,
    pub native: String,
}
impl ConformanceResult {
    pub fn passed(&self) -> bool {
        self.reference == "true\n" && self.native == "true\n"
    }
}

/// The review evidence of one qualification campaign. It names no admission,
/// so the admitted record can cite it without a cycle (Design 61 N25).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualificationEvidence {
    pub schema: String,
    pub version: u64,
    pub adapter_set: Digest,
    pub qualification_inputs: Digest,
    pub qualifications: Vec<Digest>,
    pub adapters: Vec<EvidenceAdapter>,
    pub builds: Vec<Digest>,
    pub conformance: Vec<ConformanceResult>,
    pub passed: bool,
    pub target: String,
    pub toolchain_digest: Digest,
    pub engines: Vec<String>,
    pub recorded_at: Timestamp,
}
impl QualificationEvidence {
    pub fn encode(&self) -> Result<(Vec<u8>, Digest), NativeError> {
        self.check()?;
        encode_with_digest(self, MAX_QUALIFICATION_EVIDENCE_BYTES)
    }
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) = read_record(
            bytes,
            MAX_QUALIFICATION_EVIDENCE_BYTES,
            QUALIFICATION_EVIDENCE_SCHEMA,
        )?;
        record.check()?;
        Ok((record, digest))
    }
    fn check(&self) -> Result<(), NativeError> {
        check(self.engines == ["native", "reference"], || {
            "qualification evidence covers both engines".into()
        })?;
        check(
            !self.adapters.is_empty() && sorted_unique(&self.adapters),
            || "evidence names sorted, unique adapters".into(),
        )?;
        check(
            sorted_unique(&self.qualifications) && sorted_unique(&self.builds),
            || "evidence campaigns and builds must be sorted and unique".into(),
        )?;
        check(
            self.conformance.iter().all(|result| {
                public_text(&result.test)
                    && result.reference.len() <= MAX_CONFORMANCE_OUTPUT_BYTES
                    && result.native.len() <= MAX_CONFORMANCE_OUTPUT_BYTES
            }),
            || "conformance results must be bounded public text".into(),
        )?;
        let passed =
            !self.conformance.is_empty() && self.conformance.iter().all(ConformanceResult::passed);
        check(self.passed == passed, || {
            "evidence passes exactly when every conformance test passes on both engines".into()
        })
    }
}

/// Keep at most `MAX_CONFORMANCE_OUTPUT_BYTES` of an output, on a character
/// boundary.
pub fn bounded_output(text: &str) -> String {
    let mut text = text.replace('\0', "\u{fffd}");
    if text.len() > MAX_CONFORMANCE_OUTPUT_BYTES {
        let mut end = MAX_CONFORMANCE_OUTPUT_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Design 65 `NativeSelection`: one per adapter declaration (Design 111,
/// implementation notes). `recipe` is the declaration's build plan digest and
/// `executable_plan` the admitted composition's plan digest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeSelection {
    pub owner: ModuleId,
    pub descriptor: Digest,
    pub recipe: Digest,
    pub executable_plan: Digest,
    pub admission: Digest,
    pub closure: Digest,
    pub prerequisites: Digest,
}

/// Design 65 `TrustObservation` of one selected admission (`kind: native`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeObservation {
    pub authority: String,
    pub record_digest: Digest,
    pub observed_at: Timestamp,
    pub next_review: Timestamp,
}

/// A lock's `native` and `observations` arrays. The compiler checks what it
/// derives (owner, descriptor, closure, prerequisites, build plan); the host
/// checks admissions and plans against its current policy.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LockedNative {
    pub selections: Vec<NativeSelection>,
    pub observations: Vec<NativeObservation>,
}
impl LockedNative {
    pub fn is_empty(&self) -> bool {
        self.selections.is_empty() && self.observations.is_empty()
    }
    /// Put both arrays in Design 65 order: selections by canonical owner and
    /// descriptor, observations by authority and record digest.
    pub fn sort(&mut self) {
        self.selections.sort_by(|a, b| {
            (owner_key(&a.owner), a.descriptor.as_str())
                .cmp(&(owner_key(&b.owner), b.descriptor.as_str()))
        });
        self.observations.sort_by(|a, b| {
            (a.authority.as_str(), a.record_digest.as_str())
                .cmp(&(b.authority.as_str(), b.record_digest.as_str()))
        });
    }
}

/// The canonical bytes of a module identity, its lock sort key.
pub fn owner_key(owner: &ModuleId) -> Vec<u8> {
    serde_json::to_value(owner)
        .ok()
        .and_then(|value| crate::canonical::encode(&value, 64 * 1024).ok())
        .unwrap_or_default()
}
