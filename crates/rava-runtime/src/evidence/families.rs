//! Closed declaration and shape inventory for registered managed evidence adapters.
//! The caller resolves concrete fields from its sealed schema. Static type text
//! here describes that contract; runtime display labels never select an adapter.
use rava_source::identity::{ModuleIdentity, SymbolKey, SymbolKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Declaration {
    Core {
        name: &'static str,
        kind: SymbolKind,
    },
    Standard {
        domain: &'static str,
        name: &'static str,
        kind: SymbolKind,
    },
}
impl Declaration {
    pub(super) fn matches(self, key: &SymbolKey) -> bool {
        let (name, kind, origin) = match self {
            Self::Core { name, kind } => (
                name,
                kind,
                matches!(&key.module,ModuleIdentity::Core {catalog_digest} if catalog_digest==rava_stdlib::CORE_CATALOG_DIGEST),
            ),
            Self::Standard { domain, name, kind } => (
                name,
                kind,
                matches!(&key.module,ModuleIdentity::Standard {bundle_digest,domain:actual} if bundle_digest==rava_stdlib::BUNDLE_DIGEST && actual==domain),
            ),
        };
        origin && key.kind == kind && key.name.len() == 1 && key.name[0] == name
    }
    #[cfg(test)]
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Core { name, .. } | Self::Standard { name, .. } => name,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Case {
    pub(super) name: &'static str,
    pub(super) payload: Option<&'static str>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) name: &'static str,
    pub(super) ty: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Variant(&'static [Case]),
    Record(&'static [Field]),
    Scalar,
}
impl Shape {
    pub(super) fn case(self, index: usize) -> Option<&'static Case> {
        match self {
            Self::Variant(cases) => cases.get(index),
            _ => None,
        }
    }
}

const fn case(name: &'static str, payload: Option<&'static str>) -> Case {
    Case { name, payload }
}
const fn field(name: &'static str, ty: &'static str) -> Field {
    Field { name, ty }
}
const fn core(name: &'static str, kind: SymbolKind) -> Declaration {
    Declaration::Core { name, kind }
}
const fn standard(domain: &'static str, name: &'static str, kind: SymbolKind) -> Declaration {
    Declaration::Standard { domain, name, kind }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    ArithmeticIssue,
    AssessmentIssue,
    AudioIssue,
    BatchIssues,
    CalendarIssue,
    ClockIssue,
    CloseIssue,
    Concern,
    ConfidenceIssue,
    DecodeIssue,
    DuplicateKey,
    FileReadIssue,
    FileWriteIssue,
    FloatIssue,
    FormatIssue,
    InitializationIssue,
    JsonIssue,
    MailIssue,
    OpenIssue,
    PathIssue,
    PendingSpeechIssue,
    RangeIssue,
    StringRangeIssue,
    StringSearchIssue,
    RuleViolation,
    SchemaIssue,
    SelectionIssue,
    SelectorIssue,
    SeriesIssue,
    SpeechIssue,
    StreamIssue,
    TaskIssue,
    TextIssue,
    TextServiceIssue,
    TimeIssue,
    ArgumentIssue,
    FieldIssue,
    String,
}
pub(super) struct FamilyDescriptor {
    pub(super) family: Family,
    pub(super) declaration: Declaration,
    pub(super) parameters: &'static [&'static str],
    pub(super) shape: Shape,
}
impl FamilyDescriptor {
    pub(super) fn case(&self, index: usize) -> Option<&'static Case> {
        self.shape.case(index)
    }
}
pub(super) const FAMILIES: &[FamilyDescriptor] = &[
    FamilyDescriptor {
        family: Family::ArithmeticIssue,
        declaration: core("ArithmeticIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[case("DivisionByZero", None)]),
    },
    FamilyDescriptor {
        family: Family::AssessmentIssue,
        declaration: core("AssessmentIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[case("DifferentSubjects", None)]),
    },
    FamilyDescriptor {
        family: Family::AudioIssue,
        declaration: core("AudioIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("UnsupportedContainer", None),
            case("UnsupportedCodec", None),
            case("MalformedMedia", None),
            case("LimitExceeded", None),
            case("AmbiguousTracks", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::BatchIssues,
        declaration: core("BatchIssues", SymbolKind::Record),
        parameters: &["E"],
        shape: Shape::Record(&[field("issues", "List<Indexed<E>>")]),
    },
    FamilyDescriptor {
        family: Family::CalendarIssue,
        declaration: core("CalendarIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("InvalidCivilTime", None),
            case("UnknownVersion", None),
            case("UnknownZone", None),
            case("Gap", None),
            case("Overlap", None),
            case("MonthEnd", None),
            case("OutOfRange", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::ClockIssue,
        declaration: core("ClockIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("Unavailable", None)]),
    },
    FamilyDescriptor {
        family: Family::CloseIssue,
        declaration: core("CloseIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("Failed", None)]),
    },
    FamilyDescriptor {
        family: Family::Concern,
        declaration: core("Concern", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Record(&[
            field("rule_name", "String"),
            field("rule_fingerprint", "String"),
            field("explanation", "Text"),
            field("evidence", "RuleEvidence"),
        ]),
    },
    FamilyDescriptor {
        family: Family::ConfidenceIssue,
        declaration: core("ConfidenceIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("OutOfRange", None)]),
    },
    FamilyDescriptor {
        family: Family::DecodeIssue,
        declaration: core("DecodeIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("MalformedUtf8", None)]),
    },
    FamilyDescriptor {
        family: Family::DuplicateKey,
        declaration: core("DuplicateKey", SymbolKind::Builtin),
        parameters: &["K"],
        shape: Shape::Record(&[field("key", "K")]),
    },
    FamilyDescriptor {
        family: Family::FileReadIssue,
        declaration: core("FileReadIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Missing", None),
            case("Denied", None),
            case("TooLarge", None),
            case("InvalidPath", None),
            case("Interrupted", Some("PartialRead")),
            case("Other", Some("SafeDiagnostic")),
        ]),
    },
    FamilyDescriptor {
        family: Family::FileWriteIssue,
        declaration: core("FileWriteIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Denied", None),
            case("AlreadyExists", None),
            case("Conflict", None),
            case("TooLarge", None),
            case("UnsupportedGuarantee", None),
            case("Interrupted", Some("WriteState")),
            case("Other", Some("SafeDiagnostic")),
        ]),
    },
    FamilyDescriptor {
        family: Family::FloatIssue,
        declaration: core("FloatIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("Overflow", None)]),
    },
    FamilyDescriptor {
        family: Family::FormatIssue,
        declaration: core("FormatIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("MalformedSyntax", None),
            case("UnsupportedContent", None),
            case("UnsafeUrl", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::InitializationIssue,
        declaration: core("InitializationIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("AdapterUnavailable", None),
            case("MissingCredential", None),
            case("IncompatibleVersion", None),
            case("InvalidConfiguration", None),
            case("Denied", None),
            case("UnsupportedFeature", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::JsonIssue,
        declaration: core("JsonIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[
            case("NonTerminatingNumber", None),
            case("MalformedSyntax", None),
            case("DuplicateKey", None),
            case("UnsupportedValue", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::MailIssue,
        declaration: core("MailIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("InvalidRecipient", None),
            case("InvalidDocument", None),
            case("InvalidCredential", None),
            case("Denied", None),
            case("RateLimited", Some("RetryAdvice")),
            case("Unavailable", None),
            case("DeadlineExceeded", Some("CommitState")),
            case("Cancelled", Some("CommitState")),
            case("Incomplete", Some("PartialDelivery")),
            case("InvalidResponse", None),
            case("Other", Some("SafeDiagnostic")),
            case("UnsupportedFeature", None),
            case("IdempotencyConflict", None),
            case("QuotaExhausted", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::OpenIssue,
        declaration: core("OpenIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("Denied", None), case("TooLarge", None)]),
    },
    FamilyDescriptor {
        family: Family::PathIssue,
        declaration: core("PathIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("InvalidPath", None)]),
    },
    FamilyDescriptor {
        family: Family::PendingSpeechIssue,
        declaration: core("PendingSpeechIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("RateLimited", Some("RetryAdvice")),
            case("Unavailable", None),
            case("InvalidResponse", None),
            case("Other", Some("SafeDiagnostic")),
            case("QuotaExhausted", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::RangeIssue,
        declaration: core("RangeIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Negative", None),
            case("ZeroPosition", None),
            case("OutOfRange", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::StringRangeIssue,
        declaration: standard("Rava.String", "StringRangeIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("ReversedRange", Some("Rava.String.ReversedStringRange")),
            case("OutsideString", Some("Rava.String.OutsideStringRange")),
        ]),
    },
    FamilyDescriptor {
        family: Family::StringSearchIssue,
        declaration: standard("Rava.String", "StringSearchIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case(
            "SearchStartOutsideString",
            Some("Rava.String.OutsideStringSearch"),
        )]),
    },
    FamilyDescriptor {
        family: Family::RuleViolation,
        declaration: core("RuleViolation", SymbolKind::Builtin),
        parameters: &["T"],
        shape: Shape::Record(&[
            field("subject", "T"),
            field("rule_name", "String"),
            field("rule_fingerprint", "String"),
            field("explanation", "Text"),
            field("evidence", "RuleEvidence"),
        ]),
    },
    FamilyDescriptor {
        family: Family::SchemaIssue,
        declaration: core("SchemaIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[case("Mismatch", Some("SchemaDiagnostic"))]),
    },
    FamilyDescriptor {
        family: Family::SelectionIssue,
        declaration: core("SelectionIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Missing", None),
            case("Ambiguous", Some("SelectionAmbiguity")),
        ]),
    },
    FamilyDescriptor {
        family: Family::SelectorIssue,
        declaration: core("SelectorIssue", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Variant(&[case("Invalid", Some("SelectorError"))]),
    },
    FamilyDescriptor {
        family: Family::SeriesIssue,
        declaration: core("SeriesIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("DuplicateEventKey", None)]),
    },
    FamilyDescriptor {
        family: Family::SpeechIssue,
        declaration: core("SpeechIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("UnsupportedFeature", None),
            case("UnsupportedLanguage", None),
            case("InvalidCredential", None),
            case("Denied", None),
            case("RateLimited", Some("RetryAdvice")),
            case("Unavailable", None),
            case("DeadlineExceeded", Some("CommitState")),
            case("Cancelled", Some("CommitState")),
            case("Incomplete", Some("PartialTranscript")),
            case("InvalidResponse", None),
            case("Other", Some("SafeDiagnostic")),
            case("Pending", Some("PendingTranscription")),
            case("QuotaExhausted", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::StreamIssue,
        declaration: core("StreamIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Closed", None),
            case("Interrupted", None),
            case("Denied", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::TaskIssue,
        declaration: core("TaskIssue", SymbolKind::Variant),
        parameters: &["T", "E"],
        shape: Shape::Variant(&[
            case("InvalidLimit", None),
            case("AdmissionDenied", None),
            case("Cancelled", Some("PartialBatch<T,E>")),
            case("HostInterruption", Some("InterruptedBatch<T,E>")),
        ]),
    },
    FamilyDescriptor {
        family: Family::TextIssue,
        declaration: core("TextIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("InvalidLanguage", None),
            case("InvalidAnnotation", None),
            case("InvalidProvenance", None),
            case("LanguageConflict", Some("Pair<String,String>")),
        ]),
    },
    FamilyDescriptor {
        family: Family::TextServiceIssue,
        declaration: core("TextServiceIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("UnsupportedFeature", None),
            case("UnsupportedLanguage", None),
            case("InvalidCredential", None),
            case("Denied", None),
            case("RateLimited", Some("RetryAdvice")),
            case("Unavailable", None),
            case("DeadlineExceeded", Some("CommitState")),
            case("Cancelled", Some("CommitState")),
            case("Incomplete", Some("PartialSummary")),
            case("Refused", None),
            case("InvalidResponse", None),
            case("Other", Some("SafeDiagnostic")),
            case("QuotaExhausted", None),
        ]),
    },
    FamilyDescriptor {
        family: Family::TimeIssue,
        declaration: core("TimeIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("NegativeDuration", None), case("ReversedBounds", None)]),
    },
    FamilyDescriptor {
        family: Family::ArgumentIssue,
        declaration: standard("Rava.Arguments", "ArgumentIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("TooMany", None),
            case("TooLarge", None),
            case("ContainsNul", Some("Index")),
            case("InvalidEncoding", Some("Index")),
        ]),
    },
    FamilyDescriptor {
        family: Family::FieldIssue,
        declaration: standard("Rava.Codec", "FieldIssue", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Required", None),
            case("NullDisallowed", None),
            case("UnknownField", None),
            case("WrongKind", Some("Rava.Codec.NodeMismatch")),
            case("DuplicateFields", Some("DuplicateKey<String>")),
            case("FractionalNumber", None),
            case("NegativeNumber", None),
            case("LimitExceeded", Some("Rava.Codec.TreeLimit")),
        ]),
    },
    FamilyDescriptor {
        family: Family::String,
        declaration: core("String", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Scalar,
    },
];
pub(super) fn lookup(key: &SymbolKey) -> Option<&'static FamilyDescriptor> {
    FAMILIES
        .iter()
        .find(|descriptor| descriptor.declaration.matches(key))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Carrier {
    WriteState,
    CommitState,
    Persistence,
    SafeDiagnostic,
    PartialRead,
    WriteReceipt,
    PartialWrite,
    ServiceReceipt,
    PendingTranscription,
    TaskInterruption,
    PartialBatch,
    InterruptedBatch,
    TaskReport,
    TaskStop,
    TaskEventKind,
    TaskEvent,
    Indexed,
    SequentialReport,
    PartitionedOutcomes,
    PartialTranscript,
    PartialSummary,
    PartialDelivery,
    RecipientReport,
    DeliveryReport,
    TerminationReason,
    RetryAdvice,
    MailObservation,
    MailScope,
    SelectorError,
    SelectionAmbiguity,
    SchemaDiagnostic,
    ReversedStringRange,
    OutsideStringRange,
    OutsideStringSearch,
    CodecPathSegment,
    CodecContext,
    NodeKind,
    NodeMismatch,
    TreeLimitKind,
    TreeLimit,
    Failure,
}
pub(super) struct CarrierDescriptor {
    pub(super) carrier: Carrier,
    pub(super) declaration: Declaration,
    pub(super) parameters: &'static [&'static str],
    pub(super) shape: Shape,
}
impl CarrierDescriptor {
    pub(super) fn case(&self, index: usize) -> Option<&'static Case> {
        self.shape.case(index)
    }
}
pub(super) const CARRIERS: &[CarrierDescriptor] = &[
    CarrierDescriptor {
        carrier: Carrier::WriteState,
        declaration: core("WriteState", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("NoWrite", None),
            case("PartialWrite", Some("PartialWrite")),
            case("CommitUnknown", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::CommitState,
        declaration: core("CommitState", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("NotSubmitted", None),
            case("Rejected", None),
            case("Acknowledged", Some("ServiceReceipt")),
            case("Unknown", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::Persistence,
        declaration: core("Persistence", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Accepted", None),
            case("Written", None),
            case("Durable", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::SafeDiagnostic,
        declaration: core("SafeDiagnostic", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("code", "String")]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialRead,
        declaration: core("PartialRead", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("content", "Bytes"), field("bytes_read", "Nat")]),
    },
    CarrierDescriptor {
        carrier: Carrier::WriteReceipt,
        declaration: core("WriteReceipt", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("path", "RelativePath"),
            field("byte_count", "Nat"),
            field("content_hash", "String"),
            field("persistence", "Persistence"),
            field("atomic", "Bool"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialWrite,
        declaration: core("PartialWrite", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("bytes", "Nat"), field("sha256", "String")]),
    },
    CarrierDescriptor {
        carrier: Carrier::ServiceReceipt,
        declaration: core("ServiceReceipt", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("identity", "String")]),
    },
    CarrierDescriptor {
        carrier: Carrier::PendingTranscription,
        declaration: core("PendingTranscription", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("receipt", "ServiceReceipt"),
            field("issue", "PendingSpeechIssue"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TaskInterruption,
        declaration: core("TaskInterruption", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("index", "Index"),
            field("diagnostic", "SafeDiagnostic"),
            field("commitment", "CommitState"),
            field("cancellation_acknowledged", "Bool"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialBatch,
        declaration: core("PartialBatch", SymbolKind::Record),
        parameters: &["T", "E"],
        shape: Shape::Record(&[
            field("total", "Nat"),
            field("settled", "List<Indexed<Outcome<T,E>>>"),
            field("unstarted", "List<Index>"),
            field("interrupted", "List<TaskInterruption>"),
            field("events", "List<TaskEvent>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::InterruptedBatch,
        declaration: core("InterruptedBatch", SymbolKind::Record),
        parameters: &["T", "E"],
        shape: Shape::Record(&[
            field("diagnostic", "SafeDiagnostic"),
            field("progress", "PartialBatch<T,E>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TaskReport,
        declaration: core("TaskReport", SymbolKind::Record),
        parameters: &["T", "E"],
        shape: Shape::Record(&[
            field("state", "TaskStop"),
            field("progress", "PartialBatch<T,E>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TaskStop,
        declaration: core("TaskStop", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Completed", None),
            case("Imperfect", Some("Index")),
            case("InvalidLimit", None),
            case("AdmissionDenied", None),
            case("Cancelled", None),
            case("HostInterruption", Some("SafeDiagnostic")),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TaskEventKind,
        declaration: core("TaskEventKind", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Admitted", None),
            case("Settled", None),
            case("CancellationRequested", None),
            case("CancellationAcknowledged", None),
            case("Interrupted", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TaskEvent,
        declaration: core("TaskEvent", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("sequence", "Nat"),
            field("index", "Index"),
            field("kind", "TaskEventKind"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::Indexed,
        declaration: core("Indexed", SymbolKind::Record),
        parameters: &["T"],
        shape: Shape::Record(&[field("index", "Index"), field("value", "T")]),
    },
    CarrierDescriptor {
        carrier: Carrier::SequentialReport,
        declaration: core("SequentialReport", SymbolKind::Record),
        parameters: &["A", "B", "E"],
        shape: Shape::Record(&[
            field("completed", "List<B>"),
            field("failure", "Option<Indexed<E>>"),
            field("remaining", "List<A>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartitionedOutcomes,
        declaration: core("PartitionedOutcomes", SymbolKind::Record),
        parameters: &["T", "E"],
        shape: Shape::Record(&[
            field("perfect", "List<Indexed<T>>"),
            field("imperfect", "List<Indexed<E>>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialTranscript,
        declaration: core("PartialTranscript", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("content", "Transcript"),
            field("coverage", "InputCoverage"),
            field("reason", "TerminationReason"),
            field("commitment", "CommitState"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialSummary,
        declaration: core("PartialSummary", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("content", "Summary"),
            field("coverage", "InputCoverage"),
            field("reason", "TerminationReason"),
            field("commitment", "CommitState"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::PartialDelivery,
        declaration: core("PartialDelivery", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("report", "DeliveryReport"),
            field("reason", "TerminationReason"),
            field("commitment", "CommitState"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::RecipientReport,
        declaration: core("RecipientReport", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("recipient", "String"),
            field("state", "MailObservation"),
            field("scope", "MailScope"),
            field("receipt", "Option<String>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::DeliveryReport,
        declaration: core("DeliveryReport", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("identity", "Option<String>"),
            field("recipients", "List<RecipientReport>"),
            field("commitment", "CommitState"),
            field("provenance", "ServiceProvenance"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TerminationReason,
        declaration: core("TerminationReason", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Cancelled", None),
            case("DeadlineExceeded", None),
            case("Truncated", None),
            case("ProviderStopped", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::RetryAdvice,
        declaration: core("RetryAdvice", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("after", "Option<Duration>"),
            field("at", "Option<Instant>"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::MailObservation,
        declaration: core("MailObservation", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Accepted", None),
            case("Delivered", None),
            case("Rejected", None),
            case("Unknown", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::MailScope,
        declaration: core("MailScope", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[case("Submission", None), case("RecipientServer", None)]),
    },
    CarrierDescriptor {
        carrier: Carrier::SelectorError,
        declaration: core("SelectorError", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Record(&[field("offset", "Nat"), field("explanation", "Text")]),
    },
    CarrierDescriptor {
        carrier: Carrier::SelectionAmbiguity,
        declaration: core("SelectionAmbiguity", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Record(&[field("count", "Nat"), field("locations", "List<String>")]),
    },
    CarrierDescriptor {
        carrier: Carrier::SchemaDiagnostic,
        declaration: core("SchemaDiagnostic", SymbolKind::Builtin),
        parameters: &[],
        shape: Shape::Record(&[
            field("location", "String"),
            field("expected", "String"),
            field("actual", "String"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::ReversedStringRange,
        declaration: standard("Rava.String", "ReversedStringRange", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("start", "Index"), field("until", "Index")]),
    },
    CarrierDescriptor {
        carrier: Carrier::OutsideStringRange,
        declaration: standard("Rava.String", "OutsideStringRange", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("start", "Index"),
            field("until", "Index"),
            field("length", "Nat"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::OutsideStringSearch,
        declaration: standard("Rava.String", "OutsideStringSearch", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("start", "Index"), field("length", "Nat")]),
    },
    CarrierDescriptor {
        carrier: Carrier::CodecPathSegment,
        declaration: standard("Rava.Codec", "CodecPathSegment", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Field", Some("String")),
            case("Element", Some("Index")),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::CodecContext,
        declaration: standard("Rava.Codec", "CodecContext", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[field("path", "List<Rava.Codec.CodecPathSegment>")]),
    },
    CarrierDescriptor {
        carrier: Carrier::NodeKind,
        declaration: standard("Rava.Codec", "NodeKind", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Null", None),
            case("Boolean", None),
            case("Number", None),
            case("String", None),
            case("List", None),
            case("Object", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::NodeMismatch,
        declaration: standard("Rava.Codec", "NodeMismatch", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("expected", "Rava.Codec.NodeKind"),
            field("actual", "Rava.Codec.NodeKind"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TreeLimitKind,
        declaration: standard("Rava.Codec", "TreeLimitKind", SymbolKind::Variant),
        parameters: &[],
        shape: Shape::Variant(&[
            case("Nodes", None),
            case("Depth", None),
            case("StringBytes", None),
            case("NumberBits", None),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::TreeLimit,
        declaration: standard("Rava.Codec", "TreeLimit", SymbolKind::Record),
        parameters: &[],
        shape: Shape::Record(&[
            field("kind", "Rava.Codec.TreeLimitKind"),
            field("maximum", "Nat"),
            field("observed", "Nat"),
        ]),
    },
    CarrierDescriptor {
        carrier: Carrier::Failure,
        declaration: standard("Rava.Failure", "Failure", SymbolKind::Record),
        parameters: &["E", "C"],
        shape: Shape::Record(&[field("reason", "E"), field("context", "C")]),
    },
];
pub(super) fn lookup_carrier(key: &SymbolKey) -> Option<&'static CarrierDescriptor> {
    CARRIERS
        .iter()
        .find(|descriptor| descriptor.declaration.matches(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::collections::BTreeSet;
    fn key(declaration: Declaration) -> SymbolKey {
        let (module, name, kind) = match declaration {
            Declaration::Core { name, kind } => (
                ModuleIdentity::Core {
                    catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
                },
                name,
                kind,
            ),
            Declaration::Standard { domain, name, kind } => (
                ModuleIdentity::Standard {
                    bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
                    domain: domain.into(),
                },
                name,
                kind,
            ),
        };
        SymbolKey {
            module,
            kind,
            name: vec![name.into()],
        }
    }
    fn qualified(declaration: Declaration) -> String {
        match declaration {
            Declaration::Core { name, .. } => name.into(),
            Declaration::Standard { domain, name, .. } => format!("{domain}.{name}"),
        }
    }
    fn shape(value: Shape) -> Value {
        match value {
            Shape::Variant(cases) => {
                json!({"kind":"variant","cases":cases.iter().map(|c|json!({"name":c.name,"payload":c.payload})).collect::<Vec<_>>()})
            }
            Shape::Record(fields) => {
                json!({"kind":"record","fields":fields.iter().map(|f|json!({"name":f.name,"type":f.ty})).collect::<Vec<_>>()})
            }
            Shape::Scalar => json!({"kind":"scalar"}),
        }
    }
    fn inventory() -> Value {
        serde_json::from_str(include_str!(
            "../../../../fixtures/evidence/reason-families.json"
        ))
        .unwrap()
    }
    #[test]
    fn every_pinned_reason_family_and_case_is_preserved() {
        let inventory = inventory();
        assert_eq!(
            inventory["source_commit"],
            "db3264b6db52526c93687da05cfbf2516eb85771"
        );
        let rows = inventory["reason_families"].as_array().unwrap();
        assert_eq!(rows.len(), 35);
        let mut variants = 0;
        let mut cases = 0;
        let mut records = 0;
        for row in rows {
            let name = row["name"].as_str().unwrap().split('<').next().unwrap();
            let descriptor = FAMILIES
                .iter()
                .find(|d| qualified(d.declaration) == name)
                .unwrap_or_else(|| panic!("missing {name}"));
            let actual = shape(descriptor.shape);
            assert_eq!(actual["kind"], row["kind"], "{name}");
            if row["kind"] == "variant" {
                variants += 1;
                cases += row["cases"].as_array().unwrap().len();
                assert_eq!(actual["cases"], row["cases"], "{name}");
            } else {
                records += 1;
                assert_eq!(actual["fields"], row["fields"], "{name}");
            }
        }
        assert_eq!((variants, cases, records), (31, 113, 4));
        assert_eq!(
            FAMILIES
                .iter()
                .filter(|d| matches!(d.shape, Shape::Variant(_)))
                .count(),
            33
        );
        assert_eq!(
            FAMILIES
                .iter()
                .map(|d| if let Shape::Variant(c) = d.shape {
                    c.len()
                } else {
                    0
                })
                .sum::<usize>(),
            125
        );
        assert_eq!(
            FAMILIES
                .iter()
                .filter(|d| matches!(d.shape, Shape::Scalar))
                .count(),
            1
        );
        assert_eq!(FAMILIES.len(), 38);
    }
    #[test]
    fn supporting_carriers_remain_separate_from_reason_registration() {
        for row in inventory()["supporting_resource_shapes"]
            .as_array()
            .unwrap()
        {
            let descriptor = CARRIERS
                .iter()
                .find(|d| d.declaration.name() == row["name"].as_str().unwrap())
                .unwrap();
            assert!(lookup(&key(descriptor.declaration)).is_none());
            assert_eq!(
                lookup_carrier(&key(descriptor.declaration))
                    .unwrap()
                    .carrier,
                descriptor.carrier
            );
            let actual = match descriptor.shape {
                Shape::Record(fields) => fields
                    .iter()
                    .map(|f| json!([f.name, f.ty]))
                    .collect::<Vec<_>>(),
                Shape::Variant(cases) => cases
                    .iter()
                    .map(|c| json!([c.name, c.payload.unwrap_or("")]))
                    .collect(),
                _ => panic!("carrier must have a registered shape"),
            };
            assert_eq!(json!(actual), row["fields"], "{}", row["name"]);
        }
        let failure = CARRIERS
            .iter()
            .find(|d| d.carrier == Carrier::Failure)
            .unwrap();
        assert_eq!(failure.parameters, ["E", "C"]);
        assert_eq!(
            shape(failure.shape)["fields"],
            json!([{"name":"reason","type":"E"},{"name":"context","type":"C"}])
        );
    }
    #[test]
    fn registrations_match_current_core_shapes_and_standard_bridge_rows() {
        let bridge: Value =
            serde_json::from_str(include_str!("../../../../stdlib/bridge-signatures.json"))
                .unwrap();
        let descriptors = FAMILIES
            .iter()
            .map(|d| (d.declaration, d.parameters, d.shape))
            .chain(
                CARRIERS
                    .iter()
                    .map(|d| (d.declaration, d.parameters, d.shape)),
            );
        for (declaration, parameters, registered) in descriptors {
            match declaration {
                Declaration::Core { name, kind } => {
                    if let Some(current) = rava_core::resources::shape(name) {
                        assert_eq!(parameters, current.generics, "{name}");
                        assert_eq!(
                            kind,
                            if current.kind == "variant" {
                                SymbolKind::Variant
                            } else {
                                SymbolKind::Record
                            },
                            "{name}"
                        );
                        let actual = match registered {
                            Shape::Record(fields) => {
                                fields.iter().map(|f| (f.name, f.ty)).collect::<Vec<_>>()
                            }
                            Shape::Variant(cases) => cases
                                .iter()
                                .map(|c| (c.name, c.payload.unwrap_or("")))
                                .collect(),
                            _ => panic!("registered core shape"),
                        };
                        assert_eq!(actual, current.fields, "{name}");
                    } else {
                        assert_eq!(kind, SymbolKind::Builtin, "{name}");
                    }
                }
                Declaration::Standard { domain, name, .. } => {
                    let module = bridge["modules"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|m| m["module"] == domain)
                        .unwrap();
                    let qualified = format!("{domain}.{name}");
                    let row = module["types"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|t| {
                            t["name"].as_str().unwrap().split('<').next()
                                == Some(qualified.as_str())
                        })
                        .unwrap();
                    let mut actual = shape(registered);
                    if name == "Failure" {
                        actual["fields"][0]["type"] = "Rava.Codec.FieldIssue".into();
                        actual["fields"][1]["type"] = "Rava.Codec.CodecContext".into();
                    }
                    assert_eq!(actual["kind"], row["kind"], "{qualified}");
                    for field in ["fields", "cases"] {
                        assert_eq!(actual[field], row[field], "{qualified}");
                    }
                }
            }
        }
    }
    #[test]
    fn declaration_origin_digest_kind_and_owner_path_are_exact() {
        let mut unique = BTreeSet::new();
        for descriptor in FAMILIES {
            let expected = key(descriptor.declaration);
            assert!(unique.insert(expected.clone()));
            assert_eq!(lookup(&expected).unwrap().family, descriptor.family);
            if let Shape::Variant(cases) = descriptor.shape {
                assert!(descriptor.case(cases.len()).is_none());
                assert_eq!(
                    cases.iter().map(|c| c.name).collect::<BTreeSet<_>>().len(),
                    cases.len()
                );
            }
            let mut changed = expected.clone();
            changed.module = ModuleIdentity::Project {
                domain: "Rava.Codec".into(),
            };
            assert!(lookup(&changed).is_none());
            changed = expected.clone();
            changed.kind = SymbolKind::Alias;
            assert!(lookup(&changed).is_none());
            changed = expected.clone();
            changed.name.insert(0, "owner".into());
            assert!(lookup(&changed).is_none());
            changed = expected.clone();
            match &mut changed.module {
                ModuleIdentity::Core { catalog_digest } => *catalog_digest = "0".repeat(64),
                ModuleIdentity::Standard { bundle_digest, .. } => *bundle_digest = "0".repeat(64),
                _ => unreachable!(),
            };
            assert!(lookup(&changed).is_none());
            changed = expected.clone();
            if let ModuleIdentity::Standard { domain, .. } = &mut changed.module {
                *domain = "Rava.Forged".into();
                assert!(lookup(&changed).is_none());
            }
        }
        for descriptor in CARRIERS {
            assert!(unique.insert(key(descriptor.declaration)));
            if let Shape::Variant(cases) = descriptor.shape {
                assert!(descriptor.case(cases.len()).is_none());
            }
        }
    }
}
