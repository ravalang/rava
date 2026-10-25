//! M05 public shapes and native operation identities.
use crate::verification::Check as V;
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub name: &'static str,
    pub generics: &'static [&'static str],
    pub kind: &'static str,
    pub constructible: bool,
    pub fields: &'static [(&'static str, &'static str)],
}
pub const SHAPES: &[Shape] = &[
    Shape {
        name: "Console",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "TaskAuthority",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "TaskStop",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Completed", ""),
            ("Imperfect", "Index"),
            ("InvalidLimit", ""),
            ("AdmissionDenied", ""),
            ("Cancelled", ""),
            ("HostInterruption", "SafeDiagnostic"),
        ],
    },
    Shape {
        name: "TaskEventKind",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Admitted", ""),
            ("Settled", ""),
            ("CancellationRequested", ""),
            ("CancellationAcknowledged", ""),
            ("Interrupted", ""),
        ],
    },
    Shape {
        name: "TaskEvent",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("sequence", "Nat"),
            ("index", "Index"),
            ("kind", "TaskEventKind"),
        ],
    },
    Shape {
        name: "TaskInterruption",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("index", "Index"),
            ("diagnostic", "SafeDiagnostic"),
            ("commitment", "CommitState"),
            ("cancellation_acknowledged", "Bool"),
        ],
    },
    Shape {
        name: "PartialBatch",
        generics: &["T", "E"],
        kind: "record",
        constructible: true,
        fields: &[
            ("total", "Nat"),
            ("settled", "List<Indexed<Outcome<T,E>>>"),
            ("unstarted", "List<Index>"),
            ("interrupted", "List<TaskInterruption>"),
            ("events", "List<TaskEvent>"),
        ],
    },
    Shape {
        name: "InterruptedBatch",
        generics: &["T", "E"],
        kind: "record",
        constructible: true,
        fields: &[
            ("diagnostic", "SafeDiagnostic"),
            ("progress", "PartialBatch<T,E>"),
        ],
    },
    Shape {
        name: "TaskIssue",
        generics: &["T", "E"],
        kind: "variant",
        constructible: true,
        fields: &[
            ("InvalidLimit", ""),
            ("AdmissionDenied", ""),
            ("Cancelled", "PartialBatch<T,E>"),
            ("HostInterruption", "InterruptedBatch<T,E>"),
        ],
    },
    Shape {
        name: "TaskReport",
        generics: &["T", "E"],
        kind: "record",
        constructible: true,
        fields: &[("state", "TaskStop"), ("progress", "PartialBatch<T,E>")],
    },
    Shape {
        name: "ProviderGrant",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "SpeechProvider",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_grant", "ProviderGrant")],
    },
    Shape {
        name: "TextProvider",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_grant", "ProviderGrant")],
    },
    Shape {
        name: "MailProvider",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_grant", "ProviderGrant")],
    },
    Shape {
        name: "Audio",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_bytes", "Bytes")],
    },
    Shape {
        name: "Confidence",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_value", "Number")],
    },
    Shape {
        name: "AudioInfo",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("container", "AudioContainer"),
            ("codec", "AudioCodec"),
            ("frames", "Nat"),
            ("rate", "Nat"),
            ("channels", "Nat"),
            ("selected_track", "Nat"),
            ("duration", "Duration"),
            ("encoded_identity", "String"),
        ],
    },
    Shape {
        name: "AudioContainer",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Wav", ""), ("Flac", ""), ("Mp3", ""), ("Mp4", "")],
    },
    Shape {
        name: "AudioCodec",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Pcm", ""), ("Flac", ""), ("Mp3", ""), ("AacLc", "")],
    },
    Shape {
        name: "AudioIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("UnsupportedContainer", ""),
            ("UnsupportedCodec", ""),
            ("MalformedMedia", ""),
            ("LimitExceeded", ""),
            ("AmbiguousTracks", ""),
        ],
    },
    Shape {
        name: "ConfidenceIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("OutOfRange", "")],
    },
    Shape {
        name: "TerminationReason",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Cancelled", ""),
            ("DeadlineExceeded", ""),
            ("Truncated", ""),
            ("ProviderStopped", ""),
        ],
    },
    Shape {
        name: "InitializationIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("AdapterUnavailable", ""),
            ("MissingCredential", ""),
            ("IncompatibleVersion", ""),
            ("InvalidConfiguration", ""),
            ("Denied", ""),
            ("UnsupportedFeature", ""),
        ],
    },
    Shape {
        name: "MailObservation",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Accepted", ""),
            ("Delivered", ""),
            ("Rejected", ""),
            ("Unknown", ""),
        ],
    },
    Shape {
        name: "MailScope",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Submission", ""), ("RecipientServer", "")],
    },
    Shape {
        name: "SpeechSegment",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("start", "Duration"),
            ("end", "Duration"),
            ("text", "Text"),
            ("speaker", "Option<String>"),
        ],
    },
    Shape {
        name: "Transcript",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("content", "Text"),
            ("segments", "List<SpeechSegment>"),
            ("language", "String"),
            ("confidence", "Option<Confidence>"),
            ("provenance", "ServiceProvenance"),
        ],
    },
    Shape {
        name: "InputCoverage",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("input_identity", "String"),
            ("references", "List<String>"),
            ("complete", "Bool"),
        ],
    },
    Shape {
        name: "SummaryStyle",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Focused", ""), ("Detailed", "")],
    },
    Shape {
        name: "SummaryLength",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Brief", ""), ("Words", "Nat"), ("Automatic", "")],
    },
    Shape {
        name: "Summary",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("content", "Text"),
            ("coverage", "InputCoverage"),
            ("confidence", "Option<Confidence>"),
            ("provenance", "ServiceProvenance"),
        ],
    },
    Shape {
        name: "ServiceProvenance",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("adapter", "String"),
            ("adapter_version", "String"),
            ("provider", "String"),
            ("requested_model", "String"),
            ("reported_model", "Option<String>"),
            ("request_identity", "Option<String>"),
            ("configuration_fingerprint", "String"),
            ("input_identity", "String"),
            ("requested_features", "List<String>"),
            ("transformations", "List<String>"),
        ],
    },
    Shape {
        name: "ServiceReceipt",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("identity", "String")],
    },
    Shape {
        name: "CommitState",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("NotSubmitted", ""),
            ("Rejected", ""),
            ("Acknowledged", "ServiceReceipt"),
            ("Unknown", ""),
        ],
    },
    Shape {
        name: "RetryAdvice",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("after", "Option<Duration>"), ("at", "Option<Instant>")],
    },
    Shape {
        name: "PartialTranscript",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("content", "Transcript"),
            ("coverage", "InputCoverage"),
            ("reason", "TerminationReason"),
            ("commitment", "CommitState"),
        ],
    },
    Shape {
        name: "PartialSummary",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("content", "Summary"),
            ("coverage", "InputCoverage"),
            ("reason", "TerminationReason"),
            ("commitment", "CommitState"),
        ],
    },
    Shape {
        name: "PendingTranscription",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("receipt", "ServiceReceipt"),
            ("issue", "PendingSpeechIssue"),
        ],
    },
    Shape {
        name: "PendingSpeechIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("RateLimited", "RetryAdvice"),
            ("Unavailable", ""),
            ("InvalidResponse", ""),
            ("Other", "SafeDiagnostic"),
            ("QuotaExhausted", ""),
        ],
    },
    Shape {
        name: "SpeechIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("UnsupportedFeature", ""),
            ("UnsupportedLanguage", ""),
            ("InvalidCredential", ""),
            ("Denied", ""),
            ("RateLimited", "RetryAdvice"),
            ("Unavailable", ""),
            ("DeadlineExceeded", "CommitState"),
            ("Cancelled", "CommitState"),
            ("Incomplete", "PartialTranscript"),
            ("InvalidResponse", ""),
            ("Other", "SafeDiagnostic"),
            ("Pending", "PendingTranscription"),
            ("QuotaExhausted", ""),
        ],
    },
    Shape {
        name: "TextServiceIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("UnsupportedFeature", ""),
            ("UnsupportedLanguage", ""),
            ("InvalidCredential", ""),
            ("Denied", ""),
            ("RateLimited", "RetryAdvice"),
            ("Unavailable", ""),
            ("DeadlineExceeded", "CommitState"),
            ("Cancelled", "CommitState"),
            ("Incomplete", "PartialSummary"),
            ("Refused", ""),
            ("InvalidResponse", ""),
            ("Other", "SafeDiagnostic"),
            ("QuotaExhausted", ""),
        ],
    },
    Shape {
        name: "MailIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("InvalidRecipient", ""),
            ("InvalidDocument", ""),
            ("InvalidCredential", ""),
            ("Denied", ""),
            ("RateLimited", "RetryAdvice"),
            ("Unavailable", ""),
            ("DeadlineExceeded", "CommitState"),
            ("Cancelled", "CommitState"),
            ("Incomplete", "PartialDelivery"),
            ("InvalidResponse", ""),
            ("Other", "SafeDiagnostic"),
            ("UnsupportedFeature", ""),
            ("IdempotencyConflict", ""),
            ("QuotaExhausted", ""),
        ],
    },
    Shape {
        name: "Recipient",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_address", "String")],
    },
    Shape {
        name: "MailAttachment",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[
            ("_name", "String"),
            ("_content", "Bytes"),
            ("_type", "String"),
        ],
    },
    Shape {
        name: "EmailDocument",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[
            ("_subject", "String"),
            ("_body", "Text"),
            ("_html", "Option<Html>"),
            ("_attachments", "List<MailAttachment>"),
        ],
    },
    Shape {
        name: "DeliveryKey",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_value", "String")],
    },
    Shape {
        name: "RecipientReport",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("recipient", "String"),
            ("state", "MailObservation"),
            ("scope", "MailScope"),
            ("receipt", "Option<String>"),
        ],
    },
    Shape {
        name: "DeliveryReport",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("identity", "Option<String>"),
            ("recipients", "List<RecipientReport>"),
            ("commitment", "CommitState"),
            ("provenance", "ServiceProvenance"),
        ],
    },
    Shape {
        name: "PartialDelivery",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("report", "DeliveryReport"),
            ("reason", "TerminationReason"),
            ("commitment", "CommitState"),
        ],
    },
    Shape {
        name: "Html",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_root", "DataNode")],
    },
    Shape {
        name: "Markdown",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_root", "DataNode")],
    },
    Shape {
        name: "Ui",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_root", "DataNode")],
    },
    Shape {
        name: "SafeUrl",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_root", "DataNode")],
    },
    Shape {
        name: "MarkupAttribute",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_root", "DataNode")],
    },
    Shape {
        name: "ApplicationUrls",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "FormatIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("MalformedSyntax", ""),
            ("UnsupportedContent", ""),
            ("UnsafeUrl", ""),
        ],
    },
    Shape {
        name: "Text",
        generics: &[],
        kind: "record",
        constructible: false,
        fields: &[
            ("content", "List<TextBlock>"),
            ("language", "String"),
            ("annotations", "List<TextAnnotation>"),
            ("provenance", "List<TextProvenance>"),
        ],
    },
    Shape {
        name: "TextBlock",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Paragraph", "List<TextInline>"),
            ("Section", "Text"),
            ("Joined", "List<Text>"),
        ],
    },
    Shape {
        name: "TextInline",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Literal", "String"),
            ("Span", "TextSpan"),
            ("LineBreak", ""),
        ],
    },
    Shape {
        name: "TextSpan",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("children", "List<TextInline>"),
            ("annotations", "List<TextAnnotation>"),
        ],
    },
    Shape {
        name: "TextAnnotation",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("name", "String"), ("value", "String")],
    },
    Shape {
        name: "TextProvenance",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("source", "String"),
            ("operation", "String"),
            ("reference", "Option<String>"),
        ],
    },
    Shape {
        name: "TextLanguagePolicy",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("RequireSame", ""), ("PreserveEach", "")],
    },
    Shape {
        name: "TextIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("InvalidLanguage", ""),
            ("InvalidAnnotation", ""),
            ("InvalidProvenance", ""),
            ("LanguageConflict", "Pair<String,String>"),
        ],
    },
    Shape {
        name: "Bytes",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Unit")],
    },
    Shape {
        name: "RelativePath",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "String")],
    },
    Shape {
        name: "Duration",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "Instant",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "Float64",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "CivilTime",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "String")],
    },
    Shape {
        name: "FileRead",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "FileWrite",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "State",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "Clock",
        generics: &[],
        kind: "opaque",
        constructible: false,
        fields: &[("_storage", "Int")],
    },
    Shape {
        name: "Cell",
        generics: &["T"],
        kind: "opaque",
        constructible: false,
        fields: &[("_task", "Int"), ("_grant", "Int"), ("_value", "T")],
    },
    Shape {
        name: "Stream",
        generics: &["T", "E"],
        kind: "opaque",
        constructible: false,
        fields: &[
            ("_task", "Int"),
            ("_items", "List<T>"),
            ("_closed", "Bool"),
            ("_grant", "Int"),
            ("_failure", "Option<E>"),
        ],
    },
    Shape {
        name: "SourceAdapter",
        generics: &["T"],
        kind: "record",
        constructible: true,
        fields: &[("items", "List<T>")],
    },
    Shape {
        name: "RoundingReceipt",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("original", "Number"), ("rounded", "Number")],
    },
    Shape {
        name: "Event",
        generics: &["T"],
        kind: "record",
        constructible: true,
        fields: &[("at", "Instant"), ("sequence", "Nat"), ("value", "T")],
    },
    Shape {
        name: "Series",
        generics: &["T"],
        kind: "record",
        constructible: false,
        fields: &[("events", "List<Event<T>>")],
    },
    Shape {
        name: "Indexed",
        generics: &["T"],
        kind: "record",
        constructible: true,
        fields: &[("index", "Index"), ("value", "T")],
    },
    Shape {
        name: "BatchIssues",
        generics: &["E"],
        kind: "record",
        constructible: true,
        fields: &[("issues", "List<Indexed<E>>")],
    },
    Shape {
        name: "PartitionedOutcomes",
        generics: &["T", "E"],
        kind: "record",
        constructible: true,
        fields: &[
            ("perfect", "List<Indexed<T>>"),
            ("imperfect", "List<Indexed<E>>"),
        ],
    },
    Shape {
        name: "SequentialReport",
        generics: &["A", "B", "E"],
        kind: "record",
        constructible: true,
        fields: &[
            ("completed", "List<B>"),
            ("failure", "Option<Indexed<E>>"),
            ("remaining", "List<A>"),
        ],
    },
    Shape {
        name: "CalendarContext",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("version", "String"),
            ("calendar", "Calendar"),
            ("zone", "String"),
            ("gap", "GapPolicy"),
            ("overlap", "OverlapPolicy"),
            ("month_end", "MonthEndPolicy"),
        ],
    },
    Shape {
        name: "CalendarPeriod",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("months", "Int"), ("days", "Int"), ("nanoseconds", "Int")],
    },
    Shape {
        name: "SafeDiagnostic",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("code", "String")],
    },
    Shape {
        name: "PartialRead",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("content", "Bytes"), ("bytes_read", "Nat")],
    },
    Shape {
        name: "WriteReceipt",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[
            ("path", "RelativePath"),
            ("byte_count", "Nat"),
            ("content_hash", "String"),
            ("persistence", "Persistence"),
            ("atomic", "Bool"),
        ],
    },
    Shape {
        name: "PartialWrite",
        generics: &[],
        kind: "record",
        constructible: true,
        fields: &[("bytes", "Nat"), ("sha256", "String")],
    },
    Shape {
        name: "RoundingMode",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("TowardZero", ""),
            ("Floor", ""),
            ("Ceiling", ""),
            ("NearestTiesEven", ""),
        ],
    },
    Shape {
        name: "FloatIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Overflow", "")],
    },
    Shape {
        name: "DecodeIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("MalformedUtf8", "")],
    },
    Shape {
        name: "TimeIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("NegativeDuration", ""), ("ReversedBounds", "")],
    },
    Shape {
        name: "SeriesIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("DuplicateEventKey", "")],
    },
    Shape {
        name: "PathIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("InvalidPath", "")],
    },
    Shape {
        name: "ClockIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Unavailable", "")],
    },
    Shape {
        name: "Calendar",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Gregorian", "")],
    },
    Shape {
        name: "GapPolicy",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Reject", ""), ("Earlier", ""), ("Later", "")],
    },
    Shape {
        name: "OverlapPolicy",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Reject", ""), ("Earlier", ""), ("Later", "")],
    },
    Shape {
        name: "MonthEndPolicy",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Reject", ""), ("Constrain", "")],
    },
    Shape {
        name: "CalendarIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("InvalidCivilTime", ""),
            ("UnknownVersion", ""),
            ("UnknownZone", ""),
            ("Gap", ""),
            ("Overlap", ""),
            ("MonthEnd", ""),
            ("OutOfRange", ""),
        ],
    },
    Shape {
        name: "Persistence",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Accepted", ""), ("Written", ""), ("Durable", "")],
    },
    Shape {
        name: "FileReadIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Missing", ""),
            ("Denied", ""),
            ("TooLarge", ""),
            ("InvalidPath", ""),
            ("Interrupted", "PartialRead"),
            ("Other", "SafeDiagnostic"),
        ],
    },
    Shape {
        name: "WriteState",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("NoWrite", ""),
            ("PartialWrite", "PartialWrite"),
            ("CommitUnknown", ""),
        ],
    },
    Shape {
        name: "FileWriteIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[
            ("Denied", ""),
            ("AlreadyExists", ""),
            ("Conflict", ""),
            ("TooLarge", ""),
            ("UnsupportedGuarantee", ""),
            ("Interrupted", "WriteState"),
            ("Other", "SafeDiagnostic"),
        ],
    },
    Shape {
        name: "StreamIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Closed", ""), ("Interrupted", ""), ("Denied", "")],
    },
    Shape {
        name: "OpenIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Denied", ""), ("TooLarge", "")],
    },
    Shape {
        name: "CloseIssue",
        generics: &[],
        kind: "variant",
        constructible: true,
        fields: &[("Failed", "")],
    },
];
pub fn shape(name: &str) -> Option<&'static Shape> {
    SHAPES.iter().find(|s| s.name == name)
}
#[derive(Clone, Copy, Debug)]
pub struct Operation {
    pub code: u32,
    pub name: &'static str,
    pub parameters: &'static [(&'static str, &'static str)],
    pub result: &'static str,
    pub effects: u16,
}
pub const OPERATIONS: &[Operation] = &[
    Operation {
        code: 106,
        name: "recipient",
        parameters: &[("from", "String")],
        result: "Outcome<Recipient,MailIssue>",
        effects: 0,
    },
    Operation {
        code: 107,
        name: "recipient address",
        parameters: &[("from", "Recipient")],
        result: "String",
        effects: 0,
    },
    Operation {
        code: 108,
        name: "mail attachment",
        parameters: &[("name", "String"), ("content", "Bytes"), ("type", "String")],
        result: "Outcome<MailAttachment,MailIssue>",
        effects: 0,
    },
    Operation {
        code: 109,
        name: "make email",
        parameters: &[
            ("subject", "String"),
            ("body", "Text"),
            ("html", "Option<Html>"),
            ("attachments", "List<MailAttachment>"),
        ],
        result: "Outcome<EmailDocument,MailIssue>",
        effects: 0,
    },
    Operation {
        code: 110,
        name: "email subject",
        parameters: &[("from", "EmailDocument")],
        result: "String",
        effects: 0,
    },
    Operation {
        code: 111,
        name: "email text",
        parameters: &[("from", "EmailDocument")],
        result: "Text",
        effects: 0,
    },
    Operation {
        code: 112,
        name: "email html",
        parameters: &[("from", "EmailDocument")],
        result: "Option<Html>",
        effects: 0,
    },
    Operation {
        code: 113,
        name: "email attachments",
        parameters: &[("from", "EmailDocument")],
        result: "List<MailAttachment>",
        effects: 0,
    },
    Operation {
        code: 114,
        name: "delivery key",
        parameters: &[("from", "String")],
        result: "Outcome<DeliveryKey,MailIssue>",
        effects: 0,
    },
    Operation {
        code: 115,
        name: "send message",
        parameters: &[
            ("to", "List<Recipient>"),
            ("content", "EmailDocument"),
            ("using", "MailProvider"),
        ],
        result: "Outcome<DeliveryReport,MailIssue>",
        effects: 4,
    },
    Operation {
        code: 116,
        name: "send keyed message",
        parameters: &[
            ("to", "List<Recipient>"),
            ("content", "EmailDocument"),
            ("key", "DeliveryKey"),
            ("using", "MailProvider"),
        ],
        result: "Outcome<DeliveryReport,MailIssue>",
        effects: 4,
    },
    Operation {
        code: 104,
        name: "transcribe audio",
        parameters: &[("from", "Audio"), ("using", "SpeechProvider")],
        result: "Outcome<Transcript,SpeechIssue>",
        effects: 4,
    },
    Operation {
        code: 105,
        name: "summarize text",
        parameters: &[("from", "Text"), ("using", "TextProvider")],
        result: "Outcome<Summary,TextServiceIssue>",
        effects: 4,
    },
    Operation {
        code: 101,
        name: "configure speech",
        parameters: &[("using", "ProviderGrant")],
        result: "Outcome<SpeechProvider,InitializationIssue>",
        effects: 0,
    },
    Operation {
        code: 102,
        name: "configure text",
        parameters: &[("using", "ProviderGrant")],
        result: "Outcome<TextProvider,InitializationIssue>",
        effects: 0,
    },
    Operation {
        code: 103,
        name: "configure mail",
        parameters: &[("using", "ProviderGrant")],
        result: "Outcome<MailProvider,InitializationIssue>",
        effects: 0,
    },
    Operation {
        code: 96,
        name: "decode audio",
        parameters: &[("from", "Bytes")],
        result: "Outcome<Audio,AudioIssue>",
        effects: 0,
    },
    Operation {
        code: 97,
        name: "audio info",
        parameters: &[("from", "Audio")],
        result: "AudioInfo",
        effects: 0,
    },
    Operation {
        code: 98,
        name: "audio bytes",
        parameters: &[("from", "Audio")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        code: 99,
        name: "confidence",
        parameters: &[("from", "Number")],
        result: "Outcome<Confidence,ConfidenceIssue>",
        effects: 0,
    },
    Operation {
        code: 100,
        name: "confidence value",
        parameters: &[("from", "Confidence")],
        result: "Number",
        effects: 0,
    },
    Operation {
        name: "safe url",
        code: 73,
        parameters: &[("from", "String")],
        result: "Outcome<SafeUrl,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "safe application url",
        code: 74,
        parameters: &[("from", "String"), ("using", "ApplicationUrls")],
        result: "Outcome<SafeUrl,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "url text",
        code: 75,
        parameters: &[("value", "SafeUrl")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "parse html",
        code: 76,
        parameters: &[("from", "String")],
        result: "Outcome<Html,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "parse application html",
        code: 77,
        parameters: &[("from", "String"), ("using", "ApplicationUrls")],
        result: "Outcome<Html,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "render html",
        code: 78,
        parameters: &[("value", "Html")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "parse markdown",
        code: 79,
        parameters: &[("from", "String")],
        result: "Outcome<Markdown,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "render markdown",
        code: 80,
        parameters: &[("value", "Markdown")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "markdown to html",
        code: 81,
        parameters: &[("value", "Markdown")],
        result: "Outcome<Html,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "markdown to application html",
        code: 82,
        parameters: &[("value", "Markdown"), ("using", "ApplicationUrls")],
        result: "Outcome<Html,FormatIssue>",
        effects: 0,
    },
    Operation {
        name: "ui text",
        code: 83,
        parameters: &[("from", "String")],
        result: "Ui",
        effects: 0,
    },
    Operation {
        name: "ui fragment",
        code: 84,
        parameters: &[("children", "List<Ui>")],
        result: "Ui",
        effects: 0,
    },
    Operation {
        name: "ui from html",
        code: 85,
        parameters: &[("value", "Html")],
        result: "Ui",
        effects: 0,
    },
    Operation {
        name: "ui to html",
        code: 86,
        parameters: &[("value", "Ui")],
        result: "Html",
        effects: 0,
    },
    Operation {
        name: "render ui",
        code: 87,
        parameters: &[("value", "Ui")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "_html_text",
        code: 88,
        parameters: &[("from", "String")],
        result: "Html",
        effects: 0,
    },
    Operation {
        name: "_html_element",
        code: 89,
        parameters: &[
            ("name", "String"),
            ("attributes", "List<MarkupAttribute>"),
            ("children", "List<Html>"),
        ],
        result: "Html",
        effects: 0,
    },
    Operation {
        name: "_html_fragment",
        code: 90,
        parameters: &[("children", "List<Html>")],
        result: "Html",
        effects: 0,
    },
    Operation {
        name: "_markup_text_attribute",
        code: 91,
        parameters: &[("name", "String"), ("value", "String")],
        result: "MarkupAttribute",
        effects: 0,
    },
    Operation {
        name: "_markup_url_attribute",
        code: 92,
        parameters: &[("name", "String"), ("value", "SafeUrl")],
        result: "MarkupAttribute",
        effects: 0,
    },
    Operation {
        name: "_markdown_from_node",
        code: 93,
        parameters: &[("root", "List<DataNode>")],
        result: "Markdown",
        effects: 0,
    },
    Operation {
        name: "_markdown_root",
        code: 94,
        parameters: &[("value", "Markdown")],
        result: "List<DataNode>",
        effects: 0,
    },
    Operation {
        name: "_markdown_join",
        code: 470,
        parameters: &[("children", "List<Markdown>")],
        result: "Markdown",
        effects: 0,
    },
    Operation {
        name: "_url_literal",
        code: 95,
        parameters: &[("from", "String")],
        result: "SafeUrl",
        effects: 0,
    },
    Operation {
        name: "_count_text",
        code: 400,
        parameters: &[("value", "Nat")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "_held_positions",
        code: 402,
        parameters: &[("held", "List<Bool>"), ("deciding", "Bool")],
        result: "List<Position>",
        effects: 0,
    },
    Operation {
        name: "_number_text",
        code: 441,
        parameters: &[("value", "Number")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "_quantity_text",
        code: 401,
        parameters: &[("held", "List<Bool>"), ("deciding", "Bool")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "make plain text",
        code: 69,
        parameters: &[("from", "String")],
        result: "Text",
        effects: 0,
    },
    Operation {
        name: "make text",
        code: 70,
        parameters: &[
            ("content", "List<TextBlock>"),
            ("language", "String"),
            ("annotations", "List<TextAnnotation>"),
            ("provenance", "List<TextProvenance>"),
        ],
        result: "Outcome<Text,TextIssue>",
        effects: 0,
    },
    Operation {
        name: "plain text",
        code: 71,
        parameters: &[("from", "Text")],
        result: "String",
        effects: 0,
    },
    Operation {
        name: "compose text",
        code: 72,
        parameters: &[
            ("first", "Text"),
            ("second", "Text"),
            ("policy", "TextLanguagePolicy"),
        ],
        result: "Outcome<Text,TextIssue>",
        effects: 0,
    },
    Operation {
        code: 33,
        name: "encode utf8",
        parameters: &[("from", "String")],
        result: "Bytes",
        effects: 0,
    },
    Operation {
        code: 34,
        name: "decode utf8",
        parameters: &[("from", "Bytes")],
        result: "Outcome<String,DecodeIssue>",
        effects: 0,
    },
    Operation {
        code: 35,
        name: "path",
        parameters: &[("value", "String")],
        result: "Outcome<RelativePath,PathIssue>",
        effects: 0,
    },
    Operation {
        code: 36,
        name: "round number",
        parameters: &[
            ("value", "Number"),
            ("places", "Nat"),
            ("mode", "RoundingMode"),
        ],
        result: "Number",
        effects: 0,
    },
    Operation {
        code: 37,
        name: "round with receipt",
        parameters: &[
            ("value", "Number"),
            ("places", "Nat"),
            ("mode", "RoundingMode"),
        ],
        result: "RoundingReceipt",
        effects: 0,
    },
    Operation {
        code: 38,
        name: "approximate",
        parameters: &[("value", "Number")],
        result: "Outcome<Float64,FloatIssue>",
        effects: 0,
    },
    Operation {
        code: 39,
        name: "approximate add",
        parameters: &[("left", "Float64"), ("right", "Float64")],
        result: "Float64",
        effects: 0,
    },
    Operation {
        code: 40,
        name: "approximately equal",
        parameters: &[
            ("left", "Float64"),
            ("right", "Float64"),
            ("tolerance", "Float64"),
        ],
        result: "Bool",
        effects: 0,
    },
    Operation {
        code: 41,
        name: "instant",
        parameters: &[("nanoseconds", "Int")],
        result: "Instant",
        effects: 0,
    },
    Operation {
        code: 42,
        name: "duration",
        parameters: &[("nanoseconds", "Nat")],
        result: "Duration",
        effects: 0,
    },
    Operation {
        code: 43,
        name: "elapsed",
        parameters: &[("from", "Instant"), ("to", "Instant")],
        result: "Outcome<Duration,TimeIssue>",
        effects: 0,
    },
    Operation {
        code: 44,
        name: "add duration",
        parameters: &[("to", "Instant"), ("duration", "Duration")],
        result: "Instant",
        effects: 0,
    },
    Operation {
        code: 45,
        name: "make series",
        parameters: &[("events", "List<Event<T>>")],
        result: "Outcome<Series<T>,SeriesIssue>",
        effects: 0,
    },
    Operation {
        code: 46,
        name: "window events",
        parameters: &[
            ("in", "Series<T>"),
            ("from", "Instant"),
            ("until", "Instant"),
        ],
        result: "Outcome<Series<T>,TimeIssue>",
        effects: 0,
    },
    Operation {
        code: 47,
        name: "recent events",
        parameters: &[
            ("in", "Series<T>"),
            ("duration", "Duration"),
            ("reference", "Instant"),
        ],
        result: "Outcome<Series<T>,TimeIssue>",
        effects: 0,
    },
    Operation {
        code: 48,
        name: "civil time",
        parameters: &[("value", "String")],
        result: "Outcome<CivilTime,CalendarIssue>",
        effects: 0,
    },
    Operation {
        code: 49,
        name: "calendar advance",
        parameters: &[
            ("from", "CivilTime"),
            ("by", "CalendarPeriod"),
            ("using", "CalendarContext"),
        ],
        result: "Outcome<CivilTime,CalendarIssue>",
        effects: 0,
    },
    Operation {
        code: 50,
        name: "collect perfect",
        parameters: &[("in", "List<Outcome<T,E>>")],
        result: "Outcome<List<T>,BatchIssues<E>>",
        effects: 0,
    },
    Operation {
        code: 51,
        name: "partition outcomes",
        parameters: &[("in", "List<Outcome<T,E>>")],
        result: "PartitionedOutcomes<T,E>",
        effects: 0,
    },
    Operation {
        code: 52,
        name: "new cell",
        parameters: &[("value", "T"), ("using", "State")],
        result: "Cell<T>",
        effects: 64,
    },
    Operation {
        code: 53,
        name: "read cell",
        parameters: &[("from", "Cell<T>")],
        result: "T",
        effects: 64,
    },
    Operation {
        code: 54,
        name: "write cell",
        parameters: &[("to", "Cell<T>"), ("value", "T")],
        result: "Unit",
        effects: 64,
    },
    Operation {
        code: 55,
        name: "now",
        parameters: &[("using", "Clock")],
        result: "Outcome<Instant,ClockIssue>",
        effects: 8,
    },
    Operation {
        code: 56,
        name: "read file",
        parameters: &[("from", "RelativePath"), ("using", "FileRead")],
        result: "Outcome<Bytes,FileReadIssue>",
        effects: 1,
    },
    Operation {
        code: 57,
        name: "save file",
        parameters: &[
            ("content", "Bytes"),
            ("to", "RelativePath"),
            ("using", "FileWrite"),
        ],
        result: "Outcome<WriteReceipt,FileWriteIssue>",
        effects: 2,
    },
    Operation {
        code: 58,
        name: "replace file",
        parameters: &[
            ("content", "Bytes"),
            ("to", "RelativePath"),
            ("expected", "String"),
            ("using", "FileWrite"),
        ],
        result: "Outcome<WriteReceipt,FileWriteIssue>",
        effects: 2,
    },
    Operation {
        code: 59,
        name: "open stream",
        parameters: &[("using", "SourceAdapter<T>")],
        result: "Outcome<Stream<T,StreamIssue>,OpenIssue>",
        effects: 64,
    },
    Operation {
        code: 60,
        name: "next item",
        parameters: &[("from", "Stream<T,E>")],
        result: "Outcome<Option<T>,E>",
        effects: 65,
    },
    Operation {
        code: 61,
        name: "close stream",
        parameters: &[("stream", "Stream<T,E>")],
        result: "Outcome<Unit,CloseIssue>",
        effects: 65,
    },
    Operation {
        code: 62,
        name: "open file stream",
        parameters: &[("from", "RelativePath"), ("using", "FileRead")],
        result: "Outcome<Stream<Bytes,StreamIssue>,FileReadIssue>",
        effects: 65,
    },
];
pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|o| o.name == name)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pattern {
    pub name: String,
    pub arguments: Vec<Pattern>,
}
impl Pattern {
    /// Whether this names a type variable: one capital letter without arguments.
    pub fn is_variable(&self) -> bool {
        self.arguments.is_empty()
            && self.name.len() == 1
            && self.name.as_bytes()[0].is_ascii_uppercase()
    }
    /// Collect the type variables this pattern names.
    pub fn variables(&self, names: &mut std::collections::BTreeSet<String>) {
        if self.is_variable() {
            names.insert(self.name.clone());
        }
        for argument in &self.arguments {
            argument.variables(names);
        }
    }
    /// Parse an externally supplied descriptor without panics or unbounded recursion.
    pub fn try_parse(text: &str) -> Result<Self, super::VerificationError> {
        fn parse(text: &str, depth: usize) -> Result<Pattern, super::VerificationError> {
            if depth > 128 || text.is_empty() {
                return Err(super::err(V::InvalidTypePattern));
            }
            let (name, body) = match text.split_once('<') {
                Some((name, tail)) => (
                    name,
                    Some(
                        tail.strip_suffix('>')
                            .ok_or_else(|| super::err(V::UnclosedTypePattern))?,
                    ),
                ),
                None => (text, None),
            };
            if name.split('.').any(|part| {
                part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) {
                return Err(super::err(V::InvalidTypeName));
            }
            let mut arguments = Vec::new();
            if let Some(body) = body {
                let mut nesting = 0usize;
                let mut start = 0;
                for (i, ch) in body.char_indices() {
                    match ch {
                        '<' => nesting += 1,
                        '>' => {
                            nesting = nesting
                                .checked_sub(1)
                                .ok_or_else(|| super::err(V::UnexpectedClosingDelimiter))?
                        }
                        ',' if nesting == 0 => {
                            arguments.push(parse(&body[start..i], depth + 1)?);
                            start = i + 1;
                        }
                        _ => {}
                    }
                }
                if nesting != 0 {
                    return Err(super::err(V::UnclosedTypeArgument));
                }
                arguments.push(parse(&body[start..], depth + 1)?);
            }
            Ok(Pattern {
                name: name.into(),
                arguments,
            })
        }
        if text.len() > 16384 {
            return Err(super::err(V::TypePatternBudgetExceeded).budget(
                "type pattern bytes",
                16384,
                text.len(),
            ));
        }
        parse(text, 0)
    }
    /// Internal schema literals are owned by the compiler, never source input.
    pub fn parse(text: &'static str) -> Self {
        Self::try_parse(text).expect("static type contract")
    }
    pub(crate) fn substitute(&self, env: &std::collections::BTreeMap<String, Pattern>) -> Self {
        env.get(&self.name).cloned().unwrap_or_else(|| Self {
            name: self.name.clone(),
            arguments: self.arguments.iter().map(|a| a.substitute(env)).collect(),
        })
    }
}
/// Schema view shared by core verification and runtime dispatch. Kinds never carry authority.
pub trait Schema {
    fn rule_public(&self, _kind: u32) -> Option<bool> {
        None
    }
    fn nominal_ref(&self, _kind: u32) -> Option<&crate::NominalIdentity> {
        None
    }
    fn type_form(&self, _kind: u32) -> Option<&rava_source::identity::InlineType> {
        None
    }
    fn form_kind(&self, _form: &rava_source::identity::InlineType) -> Option<u32> {
        None
    }
    fn nominal(&self, _kind: u32) -> Option<crate::NominalIdentity> {
        None
    }
    fn name(&self, kind: u32) -> String;
    fn role(&self, kind: u32) -> u8;
    fn fields(&self, kind: u32) -> Option<Vec<(String, u32)>>;
    fn cases(&self, kind: u32) -> Option<Vec<(String, Option<u32>)>>;
}
/// Bounded transitive type-graph property, including aggregate and closure layouts.
fn contains_resource<S: Schema>(
    schema: &S,
    kind: u32,
    names: &[&str],
) -> Result<bool, super::VerificationError> {
    let mut seen = std::collections::BTreeSet::new();
    let mut pending = vec![kind];
    while let Some(kind) = pending.pop() {
        if !seen.insert(kind) {
            continue;
        }
        if seen.len() + pending.len() > 16384 {
            return Err(super::err(V::ResourceGraphBudgetExceeded).budget(
                "resource graph nodes",
                16384,
                seen.len() + pending.len(),
            ));
        }
        let name = schema.name(kind);
        if names.contains(&name.split(" of ").next().unwrap_or(&name))
            || registered_affine(schema.nominal(kind).as_ref())
        {
            return Ok(true);
        }
        if kind <= 4 {
            continue;
        }
        match (schema.fields(kind), schema.cases(kind)) {
            (Some(fields), None) => pending.extend(fields.into_iter().map(|(_, k)| k)),
            (None, Some(cases)) => pending.extend(cases.into_iter().filter_map(|(_, k)| k)),
            _ => return Err(super::err(V::UnknownOrAmbiguousResourceGraphKind)),
        }
    }
    Ok(false)
}
/// Whether a nominal identity names a registered task-local exclusive resource
/// kind of a bundled module, such as `Rava.Work.Ports` (Design 112,
/// increment 4). Such kinds are affine and never cross a task boundary.
pub fn registered_affine(nominal: Option<&crate::NominalIdentity>) -> bool {
    nominal.is_some_and(|nominal| {
        match (&nominal.declaration.module, &nominal.declaration.name[..]) {
            (
                rava_source::identity::ModuleIdentity::Standard {
                    bundle_digest,
                    domain,
                },
                [name],
            ) => {
                bundle_digest == rava_stdlib::BUNDLE_DIGEST
                    && rava_source::extensions::affine(&format!("{domain}.{name}"))
            }
            _ => false,
        }
    })
}
pub fn contains_affine<S: Schema>(schema: &S, kind: u32) -> Result<bool, super::VerificationError> {
    contains_resource(schema, kind, &["Stream"])
}
pub fn transferable<S: Schema>(schema: &S, kind: u32) -> Result<bool, super::VerificationError> {
    contains_resource(schema, kind, &["Stream", "Cell"]).map(|contains| !contains)
}
fn check<S: Schema>(
    s: &S,
    p: &Pattern,
    k: u32,
    vars: &mut std::collections::BTreeMap<String, u32>,
    seen: &mut std::collections::BTreeSet<(Pattern, u32)>,
    depth: usize,
) -> Result<(), super::VerificationError> {
    if depth > 128 {
        return Err(super::err(V::ResourceTypeBudgetExceeded).budget(
            "resource type depth",
            128,
            depth,
        ));
    }
    if seen.len() > 16384 {
        return Err(super::err(V::ResourceTypeBudgetExceeded).budget(
            "resource type nodes",
            16384,
            seen.len(),
        ));
    }
    if s.name(k) == "unknown" || k > 4 && s.fields(k).is_none() && s.cases(k).is_none() {
        return Err(super::err(V::UnknownResourceKind));
    }
    if p.name.len() == 1 && p.name.as_bytes()[0].is_ascii_uppercase() {
        if let Some(old) = vars.insert(p.name.clone(), k)
            && old != k
        {
            return Err(super::err(V::ResourceGenericTypeMismatch));
        }
        return Ok(());
    }
    if !seen.insert((p.clone(), k)) {
        return Ok(());
    }
    let base = s.name(k);
    let base = base.split(" of ").next().unwrap_or(&base);
    if base != p.name {
        return Err(super::err(V::ResourceType)
            .detail(format!(
                "resource operation expected {}, found {base}",
                p.name
            ))
            .types(&p.name, base));
    }
    if let Some(primitive) = ["Int", "Bool", "Unit", "Number", "String"]
        .iter()
        .position(|n| *n == p.name)
        && (k != primitive as u32
            || !p.arguments.is_empty()
            || s.fields(k).is_some()
            || s.cases(k).is_some())
    {
        return Err(super::err(V::InvalidPrimitiveResourceKind));
    }
    if ["Cell", "SourceAdapter"].contains(&p.name.as_str()) && contains_affine(s, k)? {
        return Err(super::err(V::ReusableResourceCannotContainAnAffineOwner));
    }
    if p.name == "DataNode" && s.role(k) != 18 {
        return Err(super::err(V::DataNodeRequiresItsNominalRole));
    }
    let members = match p.name.as_str() {
        "List" => {
            let cases = s.cases(k).ok_or_else(|| super::err(V::ExpectedList))?;
            let link = cases
                .get(1)
                .and_then(|c| c.1)
                .ok_or_else(|| super::err(V::ExpectedListLink))?;
            let f = s
                .fields(link)
                .ok_or_else(|| super::err(V::ExpectedListLinkFields))?;
            if cases.len() != 2
                || cases[0].0 != "Empty"
                || cases[0].1.is_some()
                || cases[1].0 != "Cons"
                || s.role(k) != 4
                || cases.len() != 2
                || s.role(link) != 3
                || f.len() != 2
                || f[0].0 != "left"
                || f[1].0 != "right"
                || f[1].1 != k
                || p.arguments.len() != 1
            {
                return Err(super::err(V::InvalidListLayout));
            }
            vec![(p.arguments[0].clone(), f[0].1)]
        }
        "Option" | "Outcome" => {
            let cases = s
                .cases(k)
                .ok_or_else(|| super::err(V::ExpectedTaggedType))?;
            let option = p.name == "Option";
            let names = if option {
                ["Present", "Absent"]
            } else {
                ["Perfect", "Imperfect"]
            };
            if cases.len() != 2
                || s.role(k) != if option { 1 } else { 2 }
                || p.arguments.len() != if option { 1 } else { 2 }
                || cases[0].0 != names[0]
                || cases[1].0 != names[1]
                || cases[0].1.is_none()
                || cases[1].1.is_none() != option
            {
                return Err(super::err(V::InvalidTaggedLayout));
            }
            p.arguments
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    Ok((
                        p.clone(),
                        cases[i].1.ok_or_else(|| super::err(V::ExpectedPayload))?,
                    ))
                })
                .collect::<Result<Vec<_>, super::VerificationError>>()?
        }
        "Pair" => {
            let f = s.fields(k).ok_or_else(|| super::err(V::ExpectedPair))?;
            if f.len() != 2
                || p.arguments.len() != 2
                || s.role(k) != 3
                || f[0].0 != "left"
                || f[1].0 != "right"
            {
                return Err(super::err(V::InvalidPairLayout));
            }
            p.arguments
                .iter()
                .zip(f)
                .map(|(p, (_, k))| (p.clone(), k))
                .collect()
        }
        _ => {
            if let Some(shape) = shape(&p.name) {
                let expected_role = if shape.name == "Text" {
                    16
                } else {
                    match shape.kind {
                        "opaque" => 33,
                        "record" => 34,
                        _ => 35,
                    }
                };
                if s.role(k) != expected_role || p.arguments.len() != shape.generics.len() {
                    return Err(super::err(V::ResourceRoleOrArityMismatch));
                }
                let env = shape
                    .generics
                    .iter()
                    .map(|n| n.to_string())
                    .zip(p.arguments.iter().cloned())
                    .collect();
                if shape.kind == "variant" {
                    let cases = s
                        .cases(k)
                        .ok_or_else(|| super::err(V::ExpectedResourceVariant))?;
                    if cases.len() != shape.fields.len() {
                        return Err(super::err(V::ResourceCaseCountMismatch));
                    }
                    let mut members = vec![];
                    for ((name, kind), (want, ty)) in cases.into_iter().zip(shape.fields) {
                        if name != *want || kind.is_none() != ty.is_empty() {
                            return Err(super::err(V::ResourceCaseMismatch));
                        }
                        if let Some(kind) = kind {
                            members.push((Pattern::parse(ty).substitute(&env), kind));
                        }
                    }
                    members
                } else {
                    let fields = s
                        .fields(k)
                        .ok_or_else(|| super::err(V::ExpectedResourceRecord))?;
                    if fields.len() != shape.fields.len() {
                        return Err(super::err(V::ResourceFieldCountMismatch));
                    }
                    let mut members = vec![];
                    for ((name, kind), (want, ty)) in fields.into_iter().zip(shape.fields) {
                        if name != *want {
                            return Err(super::err(V::ResourceFieldMismatch));
                        }
                        members.push((Pattern::parse(ty).substitute(&env), kind));
                    }
                    members
                }
            } else {
                vec![]
            }
        }
    };
    for (p, k) in members {
        check(s, &p, k, vars, seen, depth + 1)?;
    }
    Ok(())
}
/// These kernels can discard input payloads without an ownership-returning outcome.
pub fn discards_affine(code: u32) -> bool {
    matches!(code, 1..=7 | 12 | 16 | 17 | 45..=47 | 50)
}
pub fn validate_affine_operation<S: Schema>(
    s: &S,
    code: u32,
    args: &[u32],
) -> Result<(), super::VerificationError> {
    if discards_affine(code) {
        for kind in args {
            if contains_affine(s, *kind)? {
                return Err(super::err(
                    V::LossyResourceOperationCannotDiscardAffineContents,
                ));
            }
        }
    }
    Ok(())
}
pub fn validate_operation<S: Schema>(
    s: &S,
    code: u32,
    args: &[u32],
    out: u32,
) -> Result<(), super::VerificationError> {
    if code == 63 {
        return if args.len() == 1
            && out == 0
            && s.role(args[0]) == 33
            && ["Instant", "Duration"].contains(&s.name(args[0]).as_str())
        {
            Ok(())
        } else {
            Err(super::err(V::TemporalProjectionRequiresDurationOrInstant))
        };
    }
    let op = OPERATIONS
        .iter()
        .find(|o| o.code == code)
        .ok_or_else(|| super::err(V::UnknownResourceOperation))?;
    if args.len() != op.parameters.len() {
        return Err(super::err(V::ResourceArityMismatch));
    }
    validate_affine_operation(s, code, args)?;
    let mut vars = std::collections::BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    for ((_, p), k) in op.parameters.iter().zip(args) {
        check(s, &Pattern::parse(p), *k, &mut vars, &mut seen, 0)
            .map_err(|e| e.subject(op.name))?;
    }
    check(s, &Pattern::parse(op.result), out, &mut vars, &mut seen, 0)
        .map_err(|e| e.subject(op.name))
}
impl Schema for super::VerifiedProgram {
    fn rule_public(&self, kind: u32) -> Option<bool> {
        self.metadata()
            .iter()
            .find(|m| m.ty.native_kind() == kind)
            .and_then(|m| m.rule_public)
    }
    fn nominal_ref(&self, kind: u32) -> Option<&crate::NominalIdentity> {
        self.metadata()
            .iter()
            .find(|m| m.ty.native_kind() == kind)
            .and_then(|m| m.nominal.as_ref())
    }
    fn type_form(&self, kind: u32) -> Option<&rava_source::identity::InlineType> {
        self.metadata()
            .iter()
            .find(|m| m.ty.native_kind() == kind)
            .and_then(|m| m.form.as_ref())
    }
    fn form_kind(&self, form: &rava_source::identity::InlineType) -> Option<u32> {
        self.metadata()
            .iter()
            .find(|m| m.form.as_ref() == Some(form))
            .map(|m| m.ty.native_kind())
    }
    fn nominal(&self, kind: u32) -> Option<crate::NominalIdentity> {
        self.metadata()
            .iter()
            .find(|m| m.ty.native_kind() == kind)
            .and_then(|m| m.nominal.clone())
    }
    fn name(&self, k: u32) -> String {
        match k {
            0 => "Int".into(),
            1 => "Bool".into(),
            2 => "Unit".into(),
            3 => "Number".into(),
            4 => "String".into(),
            _ => self
                .metadata()
                .iter()
                .find(|m| m.ty.native_kind() == k)
                .map_or_else(|| "unknown".into(), |m| m.display_name.clone()),
        }
    }
    fn role(&self, k: u32) -> u8 {
        self.metadata()
            .iter()
            .find(|m| m.ty.native_kind() == k)
            .map_or(0, |m| m.role as u8)
    }
    fn fields(&self, k: u32) -> Option<Vec<(String, u32)>> {
        self.records()
            .iter()
            .enumerate()
            .find(|(i, _)| super::Type::Record(super::RecordId(*i)).native_kind() == k)
            .map(|(_, r)| {
                r.fields
                    .iter()
                    .map(|f| (f.name.clone(), f.ty.native_kind()))
                    .collect()
            })
    }
    fn cases(&self, k: u32) -> Option<Vec<(String, Option<u32>)>> {
        self.variants()
            .iter()
            .enumerate()
            .find(|(i, _)| super::Type::Variant(super::VariantId(*i)).native_kind() == k)
            .map(|(_, v)| {
                v.cases
                    .iter()
                    .map(|c| (c.name.clone(), c.payload.map(|t| t.native_kind())))
                    .collect()
            })
    }
}
pub(super) fn verify_signature(
    p: &super::VerifiedProgram,
    code: u32,
    args: &[super::Type],
    out: super::Type,
) -> Result<(), super::VerificationError> {
    validate_operation(
        p,
        code,
        &args.iter().map(|t| t.native_kind()).collect::<Vec<_>>(),
        out.native_kind(),
    )
}
pub(super) fn verify_shape(
    p: &super::VerifiedProgram,
    t: super::Type,
) -> Result<(), super::VerificationError> {
    let name = p.name(t.native_kind());
    let name = name.split(" of ").next().unwrap_or(&name);
    let shape = shape(name).ok_or_else(|| super::err(V::UnknownResourceType))?;
    let pattern = Pattern {
        name: name.into(),
        arguments: shape.generics.iter().map(|s| Pattern::parse(s)).collect(),
    };
    check(
        p,
        &pattern,
        t.native_kind(),
        &mut Default::default(),
        &mut Default::default(),
        0,
    )
}
pub fn validate_shape<S: Schema>(s: &S, k: u32) -> Result<(), super::VerificationError> {
    let name = s.name(k);
    let name = name.split(" of ").next().unwrap_or(&name);
    let shape = shape(name).ok_or_else(|| super::err(V::UnknownResourceType))?;
    let pattern = Pattern {
        name: name.into(),
        arguments: shape.generics.iter().map(|s| Pattern::parse(s)).collect(),
    };
    check(
        s,
        &pattern,
        k,
        &mut Default::default(),
        &mut Default::default(),
        0,
    )
}

/// Both engines validate the same callable, authority and indexed result layouts.
pub fn validate_task_signature<S: Schema>(
    s: &S,
    args: &[u32],
    out: u32,
    callback: u32,
    result: u32,
    until: bool,
) -> Result<(), super::VerificationError> {
    if args.len() != 3 {
        return Err(super::err(V::TaskBatchRequiresThreeArguments));
    }
    let mut vars = std::collections::BTreeMap::new();
    let mut seen = std::collections::BTreeSet::new();
    check(
        s,
        &Pattern::parse("List<A>"),
        args[0],
        &mut vars,
        &mut seen,
        0,
    )?;
    if vars.get("A") != Some(&callback) || s.role(callback) != 5 {
        return Err(super::err(V::TaskListAndCallableDispatcherDiffer));
    }
    check(s, &Pattern::parse("Nat"), args[1], &mut vars, &mut seen, 0)?;
    check(
        s,
        &Pattern::parse("TaskAuthority"),
        args[2],
        &mut vars,
        &mut seen,
        0,
    )?;
    check(
        s,
        &Pattern::parse("Outcome<T,E>"),
        result,
        &mut vars,
        &mut seen,
        0,
    )?;
    if !task_result_transferable(s, result)? {
        return Err(super::err(V::TaskResultContainsATaskLocalResource));
    }
    check(
        s,
        &Pattern::parse(if until {
            "TaskReport<T,E>"
        } else {
            "Outcome<List<Outcome<T,E>>,TaskIssue<T,E>>"
        }),
        out,
        &mut vars,
        &mut seen,
        0,
    )?;
    Ok(())
}

fn task_result_transferable<S: Schema>(s: &S, kind: u32) -> Result<bool, super::VerificationError> {
    let mut pending = vec![kind];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(k) = pending.pop() {
        if !seen.insert(k) {
            continue;
        }
        if seen.len() + pending.len() > 16384 {
            return Err(super::err(V::TaskResultTypeBudgetExceeded).budget(
                "task result graph nodes",
                16384,
                seen.len() + pending.len(),
            ));
        }
        if ["Cell", "Stream"].contains(&s.name(k).split(" of ").next().unwrap_or("")) {
            return Ok(false);
        }
        if k <= 4 || s.role(k) == 5 {
            continue;
        }
        match (s.fields(k), s.cases(k)) {
            (Some(fields), None) => pending.extend(fields.into_iter().map(|(_, k)| k)),
            (None, Some(cases)) => pending.extend(cases.into_iter().filter_map(|(_, k)| k)),
            _ => return Err(super::err(V::InvalidTaskResultGraphType)),
        }
    }
    Ok(true)
}
