use super::*;
use rava_source::{SourceSnapshot as OriginalSnapshot, Span};
use std::collections::BTreeSet;

pub const MAX_INSTANCES: usize = 256;
pub const MAX_DIRECT_EDGES: usize = 64;
pub const MAX_EDGES: usize = 4096;
/// Physical local inputs precede content-identity grouping.
pub const MAX_LOCAL_SNAPSHOTS: usize = MAX_EDGES + 1;
pub const MAX_PACKAGE_IDS: usize = 4096;
pub const MAX_CANDIDATES_PER_PACKAGE: usize = 256;
pub const MAX_CANDIDATES: usize = 16_384;
pub const MAX_ATTEMPTS: usize = 100_000;
pub const MAX_METADATA_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_DEPTH: usize = 64;
pub const MAX_ORIGINS: usize = 64;
pub const MAX_MODULES: usize = 256;

/// A source location admitted against its immutable original bytes.
#[derive(Clone, Debug)]
pub struct SourceOrigin {
    snapshot: OriginalSnapshot,
    span: Span,
}
impl SourceOrigin {
    pub fn new(snapshot: OriginalSnapshot, span: Span) -> Result<Self, InputError> {
        snapshot
            .slice(span)
            .map_err(|_| InputError("span does not belong to the original source snapshot"))?;
        Ok(Self { snapshot, span })
    }
    pub fn snapshot(&self) -> &OriginalSnapshot {
        &self.snapshot
    }
    pub fn span(&self) -> Span {
        self.span
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum DependencyTarget {
    Published {
        package: PackageId,
        name: PackageName,
        requirement: Requirement,
    },
    Local {
        node: u32,
    },
}
#[derive(Clone, Debug)]
pub struct Dependency {
    pub alias: Alias,
    pub target: DependencyTarget,
    pub origin: Option<SourceOrigin>,
}
/// Checked parser/loader projection. `admitted_bytes` counts the complete retained
/// manifest, including fields outside this selection projection.
#[derive(Clone, Debug)]
pub struct ManifestProjection {
    pub name: Option<PackageName>,
    pub version: Option<Version>,
    pub dependencies: Vec<Dependency>,
    pub modules: Vec<String>,
    pub exports: Vec<String>,
    pub standard: Vec<String>,
    pub admitted_bytes: usize,
}
#[derive(Clone, Debug)]
pub struct LocalSnapshot {
    pub node: u32,
    pub input_digest: Digest,
    pub manifest: ManifestProjection,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CandidateState {
    Available,
    Yanked,
    Blocked,
    Withheld,
}
#[derive(Clone, Debug)]
pub struct Candidate {
    pub release: ReleaseId,
    pub manifest_digest: Digest,
    pub manifest: ManifestProjection,
    pub publication: Publication,
    pub state: CandidateState,
    pub state_reason: Option<String>,
}
#[derive(Clone, Debug)]
pub struct PackageCandidates {
    pub package: PackageId,
    pub names: Vec<PackageName>,
    pub complete: bool,
    pub candidates: Vec<Candidate>,
}
#[derive(Clone, Debug)]
pub struct SourceSnapshot {
    pub source_id: SourceId,
    pub snapshot_digest: Digest,
    pub observed_at: String,
    pub trust_observation_digest: Digest,
    /// Set only by the source admission boundary after validating source authority
    /// and snapshot completeness. This record is internal, not a wire reader.
    pub admitted: bool,
    pub packages: Vec<PackageCandidates>,
    pub admitted_metadata_bytes: usize,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CompatibilityState {
    Supported,
    Unsupported,
}
#[derive(Clone, Debug)]
pub struct CandidateCompatibility {
    pub release: ReleaseId,
    pub selected_build_configuration_digest: Digest,
    pub state: CompatibilityState,
    pub reason: Option<String>,
}
/// D15 verifies the retained graph and its identity before projecting these pins.
#[derive(Clone, Debug)]
pub struct PreviousSelection {
    pub release: ReleaseId,
    /// Unique direct published package identities; aliases sharing one package
    /// collapse to one entry when D15 projects the retained instance graph.
    pub dependencies: Vec<PackageId>,
}
#[derive(Clone, Debug)]
pub enum Selection {
    Fresh,
    Retain,
    Update { packages: Vec<PackageId> },
}
#[derive(Clone, Debug)]
pub struct ResolveRequest {
    pub root_manifest_digest: Digest,
    pub language_profile: String,
    pub expected_standard_bundle_digest: Digest,
    pub local_snapshots: Vec<LocalSnapshot>,
    pub sources: Vec<SourceSnapshot>,
    pub compatibility: Vec<CandidateCompatibility>,
    pub previous: Option<Vec<PreviousSelection>>,
    pub selection: Selection,
    pub selected_build_configuration_digest: Digest,
    /// Exact releases whose withheld payload availability D15 has verified.
    pub verified_available: BTreeSet<ReleaseId>,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum NodeId {
    Local(u32),
    Published(PackageId),
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct SelectedEdge {
    pub from: NodeId,
    pub alias: Alias,
    pub to: NodeId,
}
#[derive(Clone, Debug)]
pub struct Constraint {
    pub package: PackageId,
    pub name: PackageName,
    pub requirement: Requirement,
    pub path: Vec<Alias>,
    pub origin: Option<SourceOrigin>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceObservation {
    pub source_id: SourceId,
    pub snapshot_digest: Digest,
    pub trust_observation_digest: Digest,
    pub observed_at: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectedRelease {
    pub release: ReleaseId,
    pub publication: Publication,
    pub yank_reason: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Resolution {
    pub selected: Vec<SelectedRelease>,
    pub edges: Vec<SelectedEdge>,
    pub constraints: Vec<Constraint>,
    pub standard_requirements: Vec<String>,
    pub semantic_context: SemanticContext,
    pub source_observations: Vec<SourceObservation>,
    pub candidate_attempts: usize,
    pub selected_build_configuration_digest: Digest,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FailureKind {
    InvalidInput,
    SourceNotAdmitted,
    InputsMissing,
    Conflict,
    Cycle,
    UnsupportedContext,
    Limit,
    Integrity,
    ModuleNotExported,
    NameCollision,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExhaustedBudget {
    pub name: &'static str,
    pub maximum: usize,
    pub observed: usize,
}
#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: &'static str,
    pub package: Option<PackageId>,
    pub node: Option<NodeId>,
    pub release: Option<ReleaseId>,
    pub origins: Vec<Constraint>,
    pub source_origins: Vec<SourceOrigin>,
    pub origin_count: usize,
    /// Cycle or depth witness bounded by the admitted package graph.
    pub path: Vec<NodeId>,
    pub budget: Option<ExhaustedBudget>,
    /// An outside pin that the user must include to widen an update.
    pub additional_update: Option<PackageId>,
    pub safe_reason: Option<String>,
    pub candidate_state: Option<CandidateState>,
}
impl Failure {
    pub(crate) fn new(kind: FailureKind, message: &'static str) -> Box<Self> {
        Box::new(Self {
            kind,
            message,
            package: None,
            node: None,
            release: None,
            origins: Vec::new(),
            source_origins: Vec::new(),
            origin_count: 0,
            path: Vec::new(),
            budget: None,
            additional_update: None,
            safe_reason: None,
            candidate_state: None,
        })
    }
    pub(crate) fn at(mut self: Box<Self>, package: &PackageId) -> Box<Self> {
        self.package = Some(package.clone());
        self.node = Some(NodeId::Published(package.clone()));
        self
    }
    pub(crate) fn at_node(mut self: Box<Self>, node: NodeId) -> Box<Self> {
        if let NodeId::Published(package) = &node {
            self.package = Some(package.clone());
        }
        self.node = Some(node);
        self
    }
    pub(crate) fn with_path(mut self: Box<Self>, path: Vec<NodeId>) -> Box<Self> {
        self.path = path;
        self
    }
    pub(crate) fn source_evidence(&mut self, origin: &SourceOrigin) {
        if self
            .source_origins
            .iter()
            .any(|prior| prior.span() == origin.span())
            || self.origins.iter().any(|prior| {
                prior
                    .origin
                    .as_ref()
                    .is_some_and(|prior| prior.span() == origin.span())
            })
        {
            return;
        }
        self.origin_count += 1;
        if self.source_origins.len() + self.origins.len() < MAX_ORIGINS {
            self.source_origins.push(origin.clone());
        }
    }
    pub(crate) fn evidence(
        mut self: Box<Self>,
        origins: impl Iterator<Item = Constraint>,
    ) -> Box<Self> {
        for origin in origins {
            self.origin_count += 1;
            if self.origins.len() + self.source_origins.len() < MAX_ORIGINS {
                self.origins.push(origin);
            }
        }
        self
    }
}
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}
impl std::error::Error for Failure {}
