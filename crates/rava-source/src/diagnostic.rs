//! Structured diagnostic evidence shared by every presentation adapter.
pub mod configuration;
pub mod entry;
pub mod output;
use crate::Span;
use crate::evidence::{
    FailureRelation, Natural, ObservationOrigin, OmissionCause, PersistenceProgress,
    PopulationExtent, ServiceProgress, WriteProgress,
};
use crate::identity::{PublicCaseIdentity, PublicOperationIdentity, PublicTypeIdentity};

/// Increment when the shape or meaning of current analysis evidence changes.
pub const ANALYSIS_SCHEMA_VERSION: u32 = 4;

/// Every reason declares the evidence its producer must retain.
#[derive(Clone, Copy, Debug)]
pub struct ReasonDefinition {
    pub reason: Reason,
    pub id: &'static str,
    pub family: Family,
    pub required: &'static [FactKind],
}
macro_rules! reasons {
    ($($variant:ident => ($id:literal, $family:ident, [$($fact:ident),*])),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Reason { $($variant),* }
        impl Reason {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];
            pub fn definition(self) -> &'static ReasonDefinition {
                match self { $(Self::$variant => &ReasonDefinition {
                    reason: Self::$variant, id: $id, family: Family::$family,
                    required: &[$(FactKind::$fact),*],
                }),* }
            }
            pub fn id(self) -> &'static str { self.definition().id }
            pub fn family(self) -> Family { self.definition().family }
        }
    }
}
reasons! {
    MetadataVersion => ("metadata.version", Tools, [Source, Requirement]),
    MetadataAttachment => ("metadata.attachment", Tools, [Source, Requirement]),
    MetadataDirective => ("metadata.directive", Tools, [Source, Requirement]),
    MetadataReference => ("metadata.reference", Tools, [Source, Requirement]),
    MetadataLimit => ("metadata.limit", Tools, [Source, Budget]),
    MetadataStaleSource => ("metadata.stale_source", Tools, [Source, Requirement]),
    InitTarget => ("init.target", Tools, [Source, Publication, Requirement]),
    InitConflict => ("init.conflict", Tools, [Source, Publication, Requirement]),
    InitIo => ("init.io", Tools, [Source, Publication, External]),
    InitValidation => ("init.validation", Tools, [Source, Publication, Requirement]),
    LibraryFailure => ("library.failure", Outcomes, []),
    TestEntry => ("test.entry", Tools, [Requirement]),
    TestNoTests => ("test.no_tests", Tools, [Requirement]),
    TestInterrupted => ("test.interrupted", Tools, [Requirement]),
    TestAssertionFalse => ("test.assertion_false", Tools, []),
    TestRuleViolation => ("test.rule_violation", Rules, []),
    TestConcerns => ("test.concerns", Rules, []),
    SourceRead => ("source.read_failure", Source, [Source, External]),
    SourceEncoding => ("source.encoding", Source, [Source, Requirement]),
    SourceLocation => ("source.location", Source, [Source, Requirement]),
    SourceString => ("source.string_boundary", Source, [Syntax]),
    SourceEscape => ("source.string_escape", Source, [Syntax]),
    SourceIndentation => ("source.indentation", Source, [Syntax]),
    SourceTab => ("source.tab", Source, [Syntax]),
    SourceNumber => ("source.number_spelling", Source, [Syntax]),
    SourceNativeLiteral => ("source.native_literal_boundary", Source, [Syntax]),
    SourcePhrase => ("source.escaped_phrase", Source, [Syntax]),
    SourceDelimiter => ("source.delimiter", Source, [Syntax]),
    SourceCharacter => ("source.character", Source, [Syntax]),
    SourceLimit => ("source.limit", Source, [Operation, Budget]),
    ExpectedSyntax => ("syntax.expected_token", Syntax, [Syntax]),
    MissingExpression => ("syntax.missing_expression", Syntax, [Insertion, ExpectedType]),
    UnknownBinding => ("names.unknown_binding", Names, [Name]),
    UnknownFunction => ("names.unknown_function", Names, [Name, Alternatives]),
    UnknownType => ("names.unknown_type", Names, [Name, Alternatives]),
    UnknownConstructor => ("names.unknown_constructor", Names, [Name, Alternatives]),
    AmbiguousConstructor => ("names.ambiguous_constructor", Names, [Name, Alternatives]),
    AnalysisLimit => ("types.analysis_limit", Types, [Operation, Budget]),
    UndeterminedType => ("types.undetermined", Types, [ActualType, Requirement, TypePath]),
    RecursiveType => ("types.recursive_inference", Types, [ActualType, Requirement]),
    DuplicateDeclaration => ("names.duplicate_declaration", Names, [Name, Requirement]),
    ReservedDeclaration => ("names.reserved_declaration", Names, [Name, Requirement]),
    GenericConstraint => ("types.generic_constraint", Types, [Name, Alternatives, Requirement]),
    AliasCycle => ("types.alias_cycle", Types, [Cycle, Requirement]),
    TypeConstraint => ("types.constraint", Types, [ActualType, Requirement, Operation]),
    ArithmeticOperands => ("arithmetic.operands", Arithmetic, [ActualType, Requirement, Operation]),
    MissingReturn => ("control.missing_completion", Control, [Control, ExpectedType]),
    ExitTarget => ("control.missing_destination", Control, [Control, Requirement]),
    UnreachableStatement => ("control.unreachable_statement", Control, [Control, Requirement]),
    UnreachableArm => ("matching.unreachable_arm", Matching, [ActualType, Cases, Requirement]),
    PropagationTarget => ("outcomes.propagation_destination", Outcomes, [Control, ActualType, Requirement]),
    GuardTransfer => ("control.guard_transfer", Control, [Control, Requirement]),
    UnconsumedResult => ("outcomes.unconsumed", Outcomes, [Binding, Control, Requirement]),
    FunctionSignature => ("calls.function_signature", Calls, [ExpectedType, ActualType, Labels, Effects]),
    RequiredEffects => ("authority.required_effects", Authority, [Operation, Effects]),
    UnknownEffect => ("authority.unknown_effect", Authority, [Name, Alternatives]),
    DuplicateEffect => ("authority.duplicate_effect", Authority, [Name, Effects]),
    VariantRequired => ("matching.variant_required", Matching, [ActualType, Requirement]),
    RecordRequired => ("data.record_required", Data, [Name, Requirement]),
    PrivateCarrier => ("data.private_carrier", Data, [Name, ActualType, Requirement]),
    TypeMismatch => ("types.mismatch", Types, [ExpectedType, ActualType]),
    TypeArity => ("types.argument_count", Types, [Name, Arity]),
    MissingCases => ("matching.missing_cases", Matching, [Cases, ExpectedType]),
    UnknownArgument => ("calls.unknown_label", Calls, [Name, Labels, Signature]),
    DuplicateArgument => ("calls.duplicate_label", Calls, [Name, Labels, Signature]),
    MissingArguments => ("calls.missing_labels", Calls, [Labels, Signature]),
    NotCallable => ("calls.not_callable", Calls, [Name, ActualType]),
    UnknownField => ("data.unknown_field", Data, [Name, Shape]),
    MissingFields => ("data.missing_fields", Data, [Shape, Labels]),
    DuplicateField => ("data.duplicate_field", Data, [Name, Shape]),
    PayloadArity => ("data.payload_arity", Data, [Name, Arity, ActualType]),
    NoFields => ("data.no_fields", Data, [ActualType]),
    NoSubject => ("subjects.unavailable", Subjects, [Name, Requirement]),
    VocabularyNominal => ("rules.nominal_subject", Rules, [Name, ActualType, Requirement]),
    VocabularySelector => ("rules.members_selector", Rules, [Signature, Requirement]),
    UnknownNoun => ("rules.unknown_noun", Rules, [Name, Alternatives]),
    UnknownMembers => ("rules.unknown_members", Rules, [Name, Alternatives]),
    UnknownRule => ("rules.unknown_rule", Rules, [Name, Alternatives]),
    UnknownSelector => ("rules.unknown_selector", Rules, [Name, Alternatives]),
    SentenceQualifier => ("rules.sentence_qualifier", Rules, [Name, Syntax]),
    SentenceThreshold => ("rules.sentence_threshold", Rules, [Syntax, Requirement]),
    RuleSubject => ("rules.subject_type", Rules, [Rule, ExpectedType, ActualType]),
    RulePredicate => ("rules.predicate_type", Rules, [Rule, ExpectedType, ActualType]),
    QuantifierPercentage => ("quantifiers.percentage", Quantifiers, [Bounds]),
    QuantifierInput => ("quantifiers.input", Quantifiers, [ActualType, Requirement]),
    QuantifierPredicate => ("quantifiers.predicate", Quantifiers, [Population, ExpectedType, ActualType]),
    QuantifierCount => ("quantifiers.count", Quantifiers, [Operation, ExpectedType, ActualType]),
    QueryInput => ("queries.input", Queries, [ActualType, Requirement]),
    QueryTerminal => ("queries.terminal_stage", Queries, [QueryStage, Requirement]),
    QueryType => ("queries.stage_type", Queries, [QueryStage, ExpectedType, ActualType]),
    PathSyntax => ("selection.path_syntax", Selection, [Selection, Shape]),
    PathOpaque => ("selection.opaque_path", Selection, [Selection, Shape]),
    PathField => ("selection.unknown_path_field", Selection, [Selection, Shape]),
    DocumentSyntax => ("documents.syntax", Documents, [Document, Syntax]),
    DocumentDuplicateKey => ("documents.duplicate_key", Documents, [Document, Name]),
    DocumentLimit => ("documents.limit", Documents, [Document, Budget]),
    DocumentNumber => ("documents.number", Documents, [Document, Requirement]),
    DocumentValue => ("documents.value", Documents, [Document, Requirement]),
    InterpolationType => ("documents.insertion_type", Documents, [Document, ActualType, Alternatives]),
    MarkupProfile => ("documents.markup_profile", Documents, [Document, Name, Alternatives]),
    MarkupUrl => ("documents.url", Documents, [Document, Requirement]),
    DocumentDuplicateAttribute => ("documents.duplicate_attribute", Documents, [Document, Name]),
    UnknownComponent => ("documents.unknown_component", Documents, [Name, Alternatives]),
    ComponentVisibility => ("documents.component_visibility", Documents, [Name, Requirement]),
    ComponentContract => ("documents.component_contract", Documents, [Name, Signature, Requirement]),
    InterpolationPlacement => ("documents.insertion_placement", Documents, [Document, Requirement]),
    OwnershipUse => ("ownership.unavailable", Ownership, [Binding, Transfer, Requirement]),
    OwnershipScope => ("ownership.unsettled_exit", Ownership, [Binding, Control, Requirement]),
    OwnershipBorrowTemporary => ("ownership.borrow_temporary", Ownership, [ActualType, Operation, Requirement]),
    OwnershipDiscard => ("ownership.discard", Ownership, [ActualType, Operation, Requirement]),
    OwnershipCapture => ("ownership.reusable_capture", Ownership, [Binding, Operation, Requirement]),
    OwnershipGuard => ("ownership.guard_transfer", Ownership, [ActualType, Operation, Requirement]),
    OwnershipIteration => ("ownership.iteration_transfer", Ownership, [Binding, Control, Requirement]),
    OwnershipRemainder => ("ownership.iteration_remainder", Ownership, [ActualType, Control, Requirement]),
    OwnershipExtraction => ("ownership.optional_extraction", Ownership, [ActualType, Operation, Requirement]),
    OwnershipShared => ("ownership.shared_container", Ownership, [ActualType, Operation, Requirement]),
    TaskCapture => ("tasks.local_capture", Tasks, [ActualType, Operation, Requirement]),
    TaskResult => ("tasks.local_result", Tasks, [ActualType, Operation, Requirement]),
    ServiceConfigMissing => ("services.missing_field", Services, [Selection, Requirement]),
    ServiceConfigUnknown => ("services.unknown_field", Services, [Selection, Requirement, Alternatives]),
    ServiceConfigType => ("services.field_type", Services, [Selection, Requirement, Syntax]),
    ServiceConfigValue => ("services.field_value", Services, [Selection, Requirement, Name]),
    ServiceConfigChoice => ("services.field_choice", Services, [Selection, Requirement, Alternatives]),
    ServiceConfigBounds => ("services.field_bounds", Services, [Selection, Requirement, Bounds]),
    ServiceConfigDuplicate => ("services.duplicate_value", Services, [Selection, Requirement]),
    ServiceConfigRelationship => ("services.field_relationship", Services, [Selection, Requirement, Labels]),
    ServiceConfigSecret => ("services.secret_field", Services, [Selection, Requirement]),
    BackendAvailability => ("backend.profile_availability", Backend, [Name, Requirement]),
    RuntimeAllocation => ("runtime.allocation", Runtime, [Operation, Budget]),
    RuntimeLimit => ("runtime.limit", Runtime, [Operation, Budget]),
    RuntimeInvariant => ("runtime.invariant", Runtime, [Operation, External, Invariant]),
    RuntimeCancellation => ("tasks.cancellation", Tasks, [Operation, Requirement]),
    RuntimeInvalidFunction => ("runtime.uninitialized_function", Runtime, [Operation]),
    ConfigurationNumber => ("tools.configuration_number", Tools, [Name, Requirement, Bounds]),
    ConfigurationEncoding => ("tools.configuration_encoding", Tools, [Name, Requirement, Syntax]),
    ConfigurationChoice => ("tools.configuration_choice", Tools, [Name, Requirement, Alternatives]),
    UsageCommand => ("tools.usage_command", Tools, [Name, Requirement, Alternatives]),
    UsageOption => ("tools.usage_option", Tools, [Name, Requirement]),
    UsageDuplicate => ("tools.usage_duplicate", Tools, [Name, Requirement]),
    UsageValue => ("tools.usage_value", Tools, [Name, Requirement]),
    UsageRelationship => ("tools.usage_relationship", Tools, [Name, Requirement]),
    UsageInput => ("tools.usage_input", Tools, [Name, Requirement]),
    LaunchFailure => ("tools.launch_failure", Tools, [Process, External]),
    FormatIo => ("tools.format_io", Tools, [Source, Publication, External]),
    FormatConflict => ("tools.format_conflict", Tools, [Source, Publication, Requirement]),
    FormatTarget => ("tools.format_target", Tools, [Source, Publication, Requirement]),
    FormatRequired => ("tools.format_required", Tools, [Source, Requirement]),
    FormatOutput => ("tools.format_output", Tools, [Source, Operation, Requirement, External]),
    OutputFailure => ("tools.output_failure", Tools, [Operation, Output, External]),
    GrantValidity => ("authority.grant_validity", Authority, [Operation, Authority, Requirement]),
    GrantSelection => ("authority.grant_selection", Authority, [Operation, Name, Alternatives, Requirement]),
    GrantRequest => ("authority.grant_request", Authority, [Operation, Requirement]),
    GrantAttenuation => ("authority.grant_attenuation", Authority, [Operation, Authority, Bounds, Requirement]),
    HostState => ("runtime.host_state", Runtime, [Operation, Name, Requirement]),
    HostLimit => ("authority.host_limit", Authority, [Operation, Budget, Requirement]),
    HostIo => ("runtime.host_io", Runtime, [Operation, External, Requirement]),
    HostInvariant => ("runtime.host_invariant", Runtime, [Operation, External, Requirement]),
    HostOwnership => ("ownership.host_resource", Ownership, [Operation, Requirement]),
    LaunchArguments => ("tools.native_arguments", Tools, [Operation, Requirement]),
    ClockUnavailable => ("time.clock_unavailable", Time, [Operation, Requirement]),
    EntryRequirement => ("backend.entry_requirement", Backend, [Operation, Requirement]),
    BackendLimit => ("backend.limit", Backend, [Operation, Budget]),
    BackendTool => ("backend.tool_failure", Backend, [Process, External]),
    BackendIo => ("backend.file_operation", Backend, [Operation, Source, External]),
    BackendOutput => ("backend.output_requirement", Backend, [Operation, Source, Requirement]),
    BackendToolchain => ("backend.toolchain_requirement", Backend, [Name, Requirement]),
    CleanupFailure => ("tools.cleanup_failure", Tools, [Operation, Source, External]),
    ManifestSyntax => ("packages.manifest_syntax", Packages, [Document, External]),
    ManifestMissing => ("packages.manifest_missing_field", Packages, [Selection, Requirement, Syntax]),
    ManifestUnknown => ("packages.manifest_unknown_field", Packages, [Selection, Requirement, Syntax]),
    ManifestValue => ("packages.manifest_value", Packages, [Selection, Requirement, Syntax]),
    ManifestReference => ("packages.manifest_reference", Packages, [Selection, Requirement, Syntax]),
    ManifestAdapter => ("packages.manifest_adapter", Packages, [Selection, Requirement, External]),
    PackageIo => ("packages.file_operation", Packages, [Operation, Source, External]),
    PackageInput => ("packages.input_identity", Packages, [Operation, Source, Requirement]),
    PackageInterfaceMismatch => ("packages.interface_mismatch", Packages, [Name, Invariant, Requirement]),
    PackageLimit => ("packages.limit", Packages, [Operation, Budget]),
    ModulePath => ("packages.module_path", Packages, [Name, Source, Requirement]),
    ModuleCollision => ("packages.module_collision", Packages, [Name, Source, Requirement]),
    ModuleDomain => ("packages.module_domain", Packages, [Name, Syntax, Requirement]),
    ImportAlias => ("packages.import_alias", Packages, [Name, Requirement]),
    ImportMissing => ("packages.import_missing", Packages, [Name, Alternatives, Requirement]),
    ImportContext => ("packages.import_context", Packages, [Name, Requirement]),
    InitializationCycle => ("packages.initialization_cycle", Packages, [Cycle, Requirement]),
    ImportCycle => ("packages.import_cycle", Packages, [Cycle, Requirement]),
    PackageName => ("packages.unknown_name", Packages, [Name, Alternatives]),
    PackagePrivate => ("packages.private_name", Packages, [Name, Requirement]),
    PackageEntry => ("packages.entry", Packages, [Name, Alternatives, Requirement]),
    LockSyntax => ("packages.lock_syntax", Packages, [Source, External]),
    LockFile => ("packages.lock_file", Packages, [Source, Requirement]),
    LockMissing => ("packages.lock_missing", Packages, [Source, Requirement]),
    LockStale => ("packages.lock_stale", Packages, [Source, Alternatives, Requirement]),
    LockConflict => ("packages.lock_conflict", Packages, [Source, Publication, Requirement]),
    LockPublication => ("packages.lock_publication", Packages, [Source, Publication, External]),
    WorkspaceUri => ("tools.workspace_uri", Tools, [Source, Operation, Requirement]),
    WorkspaceState => ("tools.workspace_state", Tools, [Source, Operation, Requirement]),
    WorkspaceVersion => ("tools.workspace_version", Tools, [Source, Operation, Requirement, Bounds]),
    WorkspaceLocation => ("tools.workspace_location", Tools, [Source, Operation, Requirement]),
    WorkspaceLimit => ("tools.workspace_limit", Tools, [Operation, Budget]),
    ProtocolRequest => ("tools.protocol_request", Tools, [Operation, Name, Requirement]),
    TransportState => ("tools.transport_state", Tools, [Operation, Requirement]),
    TransportIo => ("tools.transport_io", Tools, [Operation, External]),
    TransportSyntax => ("tools.transport_syntax", Tools, [Operation, Syntax]),
    TransportTruncated => ("tools.transport_truncated", Tools, [Operation, Bounds]),
    TransportLimit => ("tools.transport_limit", Tools, [Operation, Budget]),
    CoreVerification => ("backend.core_verification", Backend, [Operation, Invariant, Requirement]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Source,
    Syntax,
    Names,
    Types,
    Calls,
    Data,
    Subjects,
    Control,
    Matching,
    Outcomes,
    Rules,
    Quantifiers,
    Queries,
    Selection,
    Arithmetic,
    Documents,
    Time,
    Authority,
    Ownership,
    Tasks,
    Services,
    Packages,
    Backend,
    Runtime,
    Tools,
}
impl Family {
    pub const ALL: [Self; 25] = [
        Self::Source,
        Self::Syntax,
        Self::Names,
        Self::Types,
        Self::Calls,
        Self::Data,
        Self::Subjects,
        Self::Control,
        Self::Matching,
        Self::Outcomes,
        Self::Rules,
        Self::Quantifiers,
        Self::Queries,
        Self::Selection,
        Self::Arithmetic,
        Self::Documents,
        Self::Time,
        Self::Authority,
        Self::Ownership,
        Self::Tasks,
        Self::Services,
        Self::Packages,
        Self::Backend,
        Self::Runtime,
        Self::Tools,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Syntax => "syntax",
            Self::Names => "names",
            Self::Types => "types",
            Self::Calls => "calls",
            Self::Data => "data",
            Self::Subjects => "subjects",
            Self::Control => "control",
            Self::Matching => "matching",
            Self::Outcomes => "outcomes",
            Self::Rules => "rules",
            Self::Quantifiers => "quantifiers",
            Self::Queries => "queries",
            Self::Selection => "selection",
            Self::Arithmetic => "arithmetic",
            Self::Documents => "documents",
            Self::Time => "time",
            Self::Authority => "authority",
            Self::Ownership => "ownership",
            Self::Tasks => "tasks",
            Self::Services => "services",
            Self::Packages => "packages",
            Self::Backend => "backend",
            Self::Runtime => "runtime",
            Self::Tools => "tools",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knowledge {
    Established,
    Incomplete,
    Conflicting,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactValue {
    FailureReason {
        type_identity: PublicTypeIdentity,
        case_identity: Option<PublicCaseIdentity>,
    },
    FailureContext {
        operation: Option<PublicOperationIdentity>,
        origin: ObservationOrigin,
        context_type: PublicTypeIdentity,
    },
    WriteProgress {
        state: WriteProgress,
    },
    ServiceProgress {
        state: ServiceProgress,
        receipt_present: bool,
    },
    PersistenceProgress {
        completed: PersistenceProgress,
    },
    RuleResult {
        name: String,
        fingerprint: String,
        passed: bool,
    },
    PopulationObservation {
        visited: Natural,
        satisfied: Natural,
        failed: Natural,
        extent: PopulationExtent,
        total: Option<Natural>,
    },
    RelatedFailure {
        relation: FailureRelation,
        root_fact: usize,
    },
    EvidenceOmitted {
        cause: OmissionCause,
        amount: Option<Natural>,
    },
    Invariant {
        phase: String,
        check: String,
        subject: Option<String>,
        expected: Option<String>,
        observed: Option<String>,
    },
    Authority {
        grant: Option<String>,
        required: String,
        available: Option<String>,
        state: String,
    },
    Output {
        stage: String,
        stream: String,
        requested_bytes: u64,
        written_bytes: u64,
    },
    Publication {
        target: String,
        stage: String,
        published: bool,
    },
    Process {
        stage: String,
        failure: String,
        executable: String,
        launched: bool,
        exit_code: Option<i32>,
        signal: Option<i32>,
        detail_truncated: bool,
    },
    Document {
        format: String,
        context: String,
    },
    Bounds {
        domain: String,
        minimum: Option<String>,
        maximum: Option<String>,
        observed: String,
    },
    QueryStage {
        operation: String,
        input: String,
        output: Option<String>,
        row: Option<(String, String)>,
    },
    Selection {
        path: String,
        segment: usize,
        owner: String,
        traversed: Vec<String>,
    },
    Rule {
        name: String,
        subject: String,
    },
    Population {
        carrier: String,
        element: String,
        counting: String,
    },
    Control {
        operation: String,
        enclosing: Option<String>,
        required_exits: Vec<String>,
    },
    TypePath(Vec<String>),
    Cycle {
        kind: String,
        nodes: Vec<String>,
    },
    Effects {
        required: Vec<String>,
        available: Vec<String>,
    },
    Source {
        name: String,
        byte_offset: Option<usize>,
        byte_length: Option<usize>,
    },
    Syntax {
        expected: Vec<String>,
        found: String,
    },
    Insertion {
        expected: Option<String>,
    },
    ExpectedType {
        value: String,
        requirement: String,
    },
    ActualType(String),
    Binding {
        name: String,
        value_type: String,
        label: Option<String>,
    },
    Name {
        spelling: String,
        namespace: String,
    },
    /// Resolver-visible names within one namespace and optional owner.
    Alternatives {
        namespace: String,
        owner: Option<String>,
        names: Vec<String>,
    },
    Symbol {
        name: String,
        namespace: String,
        value_type: Option<String>,
    },
    Signature {
        name: String,
        parameters: Vec<(String, String)>,
        result: String,
        effects: Vec<String>,
    },
    Shape {
        owner: String,
        members: Vec<(String, String)>,
    },
    Arity {
        role: String,
        expected: usize,
        actual: usize,
    },
    Operation(String),
    Cases {
        owner: String,
        covered: Vec<String>,
        missing: Vec<String>,
    },
    Case {
        name: String,
        payload: Option<String>,
        covered: bool,
    },
    Labels {
        accepted: Vec<String>,
        supplied: Vec<String>,
    },
    Transfer {
        name: String,
        path: String,
        operation: String,
        action: OwnershipAction,
        conditional: bool,
    },
    Budget {
        name: String,
        maximum: Option<u64>,
        observed: Option<u64>,
    },
    Requirement {
        rule: String,
        detail: String,
    },
    External {
        operation: String,
        detail: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnershipAction {
    Transfer,
    Close,
}
impl OwnershipAction {
    pub fn name(self) -> &'static str {
        match self {
            Self::Transfer => "transfer",
            Self::Close => "close",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactKind {
    FailureReason,
    FailureContext,
    WriteProgress,
    ServiceProgress,
    PersistenceProgress,
    RuleResult,
    PopulationObservation,
    RelatedFailure,
    EvidenceOmitted,
    Invariant,
    Authority,
    Output,
    Publication,
    Process,
    Document,
    Bounds,
    QueryStage,
    Selection,
    Rule,
    Population,
    Control,
    TypePath,
    Cycle,
    Effects,
    Source,
    Syntax,
    Insertion,
    ExpectedType,
    ActualType,
    Binding,
    Name,
    Alternatives,
    Symbol,
    Signature,
    Shape,
    Arity,
    Operation,
    Cases,
    Case,
    Labels,
    Transfer,
    Budget,
    Requirement,
    External,
}
impl FactValue {
    pub fn kind(&self) -> FactKind {
        match self {
            Self::FailureReason { .. } => FactKind::FailureReason,
            Self::FailureContext { .. } => FactKind::FailureContext,
            Self::WriteProgress { .. } => FactKind::WriteProgress,
            Self::ServiceProgress { .. } => FactKind::ServiceProgress,
            Self::PersistenceProgress { .. } => FactKind::PersistenceProgress,
            Self::RuleResult { .. } => FactKind::RuleResult,
            Self::PopulationObservation { .. } => FactKind::PopulationObservation,
            Self::RelatedFailure { .. } => FactKind::RelatedFailure,
            Self::EvidenceOmitted { .. } => FactKind::EvidenceOmitted,
            Self::Invariant { .. } => FactKind::Invariant,
            Self::Authority { .. } => FactKind::Authority,
            Self::Publication { .. } => FactKind::Publication,
            Self::Output { .. } => FactKind::Output,
            Self::Process { .. } => FactKind::Process,
            Self::Document { .. } => FactKind::Document,
            Self::Bounds { .. } => FactKind::Bounds,
            Self::QueryStage { .. } => FactKind::QueryStage,
            Self::Selection { .. } => FactKind::Selection,
            Self::Rule { .. } => FactKind::Rule,
            Self::Population { .. } => FactKind::Population,
            Self::Control { .. } => FactKind::Control,
            Self::TypePath(..) => FactKind::TypePath,
            Self::Cycle { .. } => FactKind::Cycle,
            Self::Effects { .. } => FactKind::Effects,
            Self::Source { .. } => FactKind::Source,
            Self::Syntax { .. } => FactKind::Syntax,
            Self::Insertion { .. } => FactKind::Insertion,
            Self::ExpectedType { .. } => FactKind::ExpectedType,
            Self::ActualType(..) => FactKind::ActualType,
            Self::Binding { .. } => FactKind::Binding,
            Self::Name { .. } => FactKind::Name,
            Self::Alternatives { .. } => FactKind::Alternatives,
            Self::Symbol { .. } => FactKind::Symbol,
            Self::Signature { .. } => FactKind::Signature,
            Self::Shape { .. } => FactKind::Shape,
            Self::Arity { .. } => FactKind::Arity,
            Self::Operation(..) => FactKind::Operation,
            Self::Cases { .. } => FactKind::Cases,
            Self::Case { .. } => FactKind::Case,
            Self::Labels { .. } => FactKind::Labels,
            Self::Transfer { .. } => FactKind::Transfer,
            Self::Budget { .. } => FactKind::Budget,
            Self::Requirement { .. } => FactKind::Requirement,
            Self::External { .. } => FactKind::External,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    /// JSON pointers to retained free-text fields clipped by their producer.
    pub clipped_fields: Vec<String>,
    pub value: FactValue,
    pub origin: Option<Span>,
    pub knowledge: Knowledge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalKind {
    Hint,
    Example,
    Template,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationScope {
    Constraint,
    EnclosingBody,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationResult {
    Checked,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceEdit {
    pub span: Span,
    pub replacement: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub kind: ProposalKind,
    pub preferred: bool,
    pub needs_ownership_check: bool,
    pub message: String,
    pub preview: String,
    pub preview_changes: Vec<std::ops::Range<usize>>,
    /// An Example always explains its program-level assumption.
    pub assumption: Option<String>,
    pub edits: Vec<SourceEdit>,
    pub evidence: Vec<usize>,
    pub validation: Option<(ValidationScope, ValidationResult)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    pub reason: Reason,
    pub family: Family,
    pub facts: Vec<Fact>,
    /// Configuration and credential-bearing sources retain coordinates without
    /// copying their values into terminal or editor explanations.
    pub source_presentation: SourcePresentation,
    /// Original snapshots used when validating proposals, including imported modules.
    pub validation_sources: Vec<Span>,
    /// (fact, cause) indices in this explanation's immutable fact list.
    pub causes: Vec<(usize, usize)>,
    pub proposals: Vec<Proposal>,
    pub assistance_truncated: bool,
    /// Speculative checker steps already spent producing this explanation.
    pub assistance_work: usize,
}
impl Explanation {
    pub fn new(reason: Reason) -> Self {
        Self {
            reason,
            family: reason.family(),
            facts: Vec::new(),
            source_presentation: SourcePresentation::Excerpt,
            validation_sources: Vec::new(),
            causes: Vec::new(),
            proposals: Vec::new(),
            assistance_truncated: false,
            assistance_work: 0,
        }
    }
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.family != self.reason.family() {
            return Err("reason and family differ");
        }
        for kind in self.reason.definition().required {
            if !self.facts.iter().any(|f| f.value.kind() == *kind) {
                return Err("required evidence is absent");
            }
        }
        for (index, fact) in self.facts.iter().enumerate() {
            crate::evidence::validate_fact(fact, index)?;
        }
        if self.causes.iter().any(|(fact, cause)| {
            *fact >= self.facts.len() || *cause >= self.facts.len() || fact == cause
        }) {
            return Err("invalid causal reference");
        }
        let mut parents = vec![Vec::new(); self.facts.len()];
        for &(fact, cause) in &self.causes {
            if parents[fact].contains(&cause) {
                return Err("duplicate causal reference");
            }
            parents[fact].push(cause);
            if parents[fact].len() > 4 {
                return Err("a fact has more than four causal parents");
            }
        }
        let mut colors = vec![0u8; self.facts.len()];
        for start in 0..self.facts.len() {
            if colors[start] != 0 {
                continue;
            }
            let mut pending = vec![(start, false)];
            while let Some((node, leaving)) = pending.pop() {
                if leaving {
                    colors[node] = 2;
                    continue;
                }
                if colors[node] == 2 {
                    continue;
                }
                if colors[node] == 1 {
                    return Err("causal references contain a cycle");
                }
                colors[node] = 1;
                pending.push((node, true));
                for &parent in &parents[node] {
                    pending.push((parent, false));
                }
            }
        }
        for proposal in &self.proposals {
            if proposal.kind == ProposalKind::Example
                && proposal.assumption.as_ref().is_none_or(|s| s.is_empty())
            {
                return Err("an example requires an explicit assumption");
            }
            if proposal
                .evidence
                .iter()
                .any(|index| *index >= self.facts.len())
            {
                return Err("invalid proposal evidence reference");
            }
        }
        Ok(())
    }
    pub fn fact(&mut self, value: FactValue, origin: Option<Span>) -> usize {
        let index = self.facts.len();
        self.facts.push(Fact {
            clipped_fields: Vec::new(),
            value,
            origin,
            knowledge: Knowledge::Established,
        });
        index
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePresentation {
    Excerpt,
    LocationOnly,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evidence() -> Explanation {
        let mut e = Explanation::new(Reason::CoreVerification);
        for _ in 0..6 {
            e.fact(
                FactValue::External {
                    operation: "verify".into(),
                    detail: "invariant".into(),
                },
                None,
            );
        }
        e.fact(FactValue::Operation("verify".into()), None);
        e.fact(
            FactValue::Invariant {
                phase: "core".into(),
                check: "test".into(),
                subject: None,
                expected: None,
                observed: None,
            },
            None,
        );
        e.fact(
            FactValue::Requirement {
                rule: "R068".into(),
                detail: "valid core".into(),
            },
            None,
        );
        e
    }
    #[test]
    fn causal_evidence_is_bounded_and_acyclic() {
        let mut e = evidence();
        e.causes = vec![(0, 1), (0, 2), (1, 3), (2, 3)];
        e.validate().unwrap();
        e.causes.push((3, 0));
        assert_eq!(e.validate(), Err("causal references contain a cycle"));
        e.causes = (1..6).map(|parent| (0, parent)).collect();
        assert_eq!(
            e.validate(),
            Err("a fact has more than four causal parents")
        );
        e.causes = vec![(0, 1), (0, 1)];
        assert_eq!(e.validate(), Err("duplicate causal reference"));
    }
}
