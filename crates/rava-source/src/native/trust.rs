//! Host trust records: the policy that selects admissions, the admissions
//! themselves, the qualification campaigns their evidence names, and the
//! host's composition tools.
use super::*;
use crate::package_identity::{Digest, ModuleId};
use std::collections::BTreeMap;

pub const POLICY_SCHEMA: &str = "rava.native.policy";
pub const ADMISSION_SCHEMA: &str = "rava.native.admission";
pub const QUALIFICATION_CAMPAIGN_SCHEMA: &str = "rava.native.qualification-campaign";
pub const HOST_TOOLS_SCHEMA: &str = "rava.native.host-tools";

/// Design 61 bounds: one policy and each admission fit 1 MiB.
pub const MAX_TRUST_RECORD_BYTES: usize = 1024 * 1024;
pub const MAX_TRUST_RECORDS: usize = 256;
pub const EXECUTION_PROFILE: &str = "native-host-v1";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Admitted,
    Qualification,
}
impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::Qualification => "qualification",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedAdmission {
    pub authority: String,
    pub digest: Digest,
}

/// Design 61 `Policy`: the host's selected admission authorities and records.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema: String,
    pub version: u64,
    pub authority: String,
    pub revision: String,
    pub trusted_admissions: Vec<TrustedAdmission>,
    pub launch: String,
}
impl Policy {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (policy, digest): (Self, Digest) =
            read_record(bytes, MAX_TRUST_RECORD_BYTES, POLICY_SCHEMA)?;
        check(
            record_key(&policy.authority) && record_key(&policy.revision),
            || "policy authority and revision must be nonempty keys".into(),
        )?;
        check(policy.launch == "frozen-build-snapshot", || {
            "policy launch must be \"frozen-build-snapshot\"".into()
        })?;
        check(policy.trusted_admissions.len() <= MAX_TRUST_RECORDS, || {
            "a policy selects at most 256 admissions".into()
        })?;
        let mut digests: Vec<&Digest> = policy
            .trusted_admissions
            .iter()
            .map(|row| &row.digest)
            .collect();
        digests.sort();
        check(sorted_unique(&digests), || {
            "a policy selects each admission once".into()
        })?;
        Ok((policy, digest))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdmissionState {
    Proposed,
    Admitted,
    Suspended,
    Retired,
}

/// Design 61 `Admission`. Read here; WP05d issues and checks them.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Admission {
    pub schema: String,
    pub version: u64,
    pub authority: String,
    pub policy_revision: String,
    pub descriptor_digest: Digest,
    pub owner: ModuleId,
    pub native_closure_digest: Digest,
    pub toolchain_digest: Digest,
    pub target: String,
    pub engines: Vec<String>,
    pub prerequisites_digest: Digest,
    pub evidence: Vec<Digest>,
    pub maintainer: String,
    pub reviewer: String,
    pub reviewed_at: Timestamp,
    pub next_review: Timestamp,
    pub state: AdmissionState,
}
impl Admission {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (admission, digest): (Self, Digest) =
            read_record(bytes, MAX_TRUST_RECORD_BYTES, ADMISSION_SCHEMA)?;
        admission.check()?;
        Ok((admission, digest))
    }
    pub fn check(&self) -> Result<(), NativeError> {
        check(self.engines == ["native", "reference"], || {
            "an admission covers both engines".into()
        })?;
        check(
            record_key(&self.maintainer) && record_key(&self.reviewer),
            || "an admission names its maintainer and reviewer".into(),
        )?;
        check(self.next_review > self.reviewed_at, || {
            "next_review must follow reviewed_at".into()
        })?;
        check(
            self.next_review.seconds() - self.reviewed_at.seconds() <= 90 * 86_400,
            || "next_review is at most 90 days after review".into(),
        )?;
        check(sorted_unique(&self.evidence), || {
            "admission evidence must be sorted and unique".into()
        })
    }
}

/// One qualification campaign: exactly what `rava native qualify` built and
/// tested for one adapter. The evidence lists its campaigns, and an admission
/// cites that evidence.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualificationCampaign {
    pub schema: String,
    pub version: u64,
    pub descriptor_digest: Digest,
    pub native_closure_digest: Digest,
    pub targets: Vec<String>,
    pub engines: Vec<String>,
    pub toolchain_digest: Digest,
    pub build_plan: Digest,
    pub harness_digest: Digest,
}
impl QualificationCampaign {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_TRUST_RECORD_BYTES, QUALIFICATION_CAMPAIGN_SCHEMA)?;
        check(record.engines == ["native", "reference"], || {
            "a qualification campaign covers both engines".into()
        })?;
        check(
            !record.targets.is_empty() && sorted_unique(&record.targets),
            || "qualification targets must be sorted, unique and nonempty".into(),
        )?;
        Ok((record, digest))
    }
}

/// One host tool: its inventory digest and the absolute root its inventory
/// paths are relative to. Roots are host bookkeeping, never identity.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostTool {
    pub key: String,
    pub inventory: Digest,
    pub root: String,
}

/// The host's composition tools: the Rust toolchain, the four native tools a
/// configuration with native code names, the SDK the C tools compile against
/// (the target image's sysroot), and the adapter SDK source closure
/// compositions build from.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostTools {
    pub schema: String,
    pub version: u64,
    pub target: String,
    pub rust_toolchain: HostTool,
    pub tools: Vec<HostTool>,
    pub sysroot: HostTool,
    pub sdk: HostTool,
}
pub const COMPOSITION_TOOLS: [&str; 4] = ["ar", "cc", "cxx", "ranlib"];
impl HostTools {
    pub fn read(bytes: &[u8]) -> Result<(Self, Digest), NativeError> {
        let (record, digest): (Self, Digest) =
            read_record(bytes, MAX_TRUST_RECORD_BYTES, HOST_TOOLS_SCHEMA)?;
        check(record.rust_toolchain.key == "rust", || {
            "the Rust toolchain entry has key \"rust\"".into()
        })?;
        check(record.sysroot.key == "sysroot", || {
            "the sysroot entry has key \"sysroot\"".into()
        })?;
        check(record.sdk.key == "sdk", || {
            "the adapter SDK entry has key \"sdk\"".into()
        })?;
        let keys: Vec<&str> = record.tools.iter().map(|tool| tool.key.as_str()).collect();
        check(keys == COMPOSITION_TOOLS, || {
            "host tools are exactly ar, cc, cxx and ranlib, in that order".into()
        })?;
        for tool in
            record
                .tools
                .iter()
                .chain([&record.rust_toolchain, &record.sysroot, &record.sdk])
        {
            check(
                tool.root.starts_with('/') && public_text(&tool.root),
                || format!("host tool {} needs an absolute root", tool.key),
            )?;
        }
        Ok((record, digest))
    }
    /// Tool kind to inventory digest, as plan expansion reads it.
    pub fn plan_tools(&self) -> BTreeMap<String, Digest> {
        let mut tools: BTreeMap<String, Digest> = self
            .tools
            .iter()
            .map(|tool| (tool.key.clone(), tool.inventory.clone()))
            .collect();
        for key in ["cargo", "rustc"] {
            tools.insert(key.into(), self.rust_toolchain.inventory.clone());
        }
        tools
    }
}
